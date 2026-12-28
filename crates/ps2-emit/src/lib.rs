//! Emission of Rust code from the static analysis of a PS2 ELF.
//!
//! Each MIPS function becomes a Rust function `fn(&mut Ctx)`. The control
//! flow is represented by a `pc` variable and a `match` on the
//! block addresses: multiple jumps (jump tables included) stay
//! exact without turning the code into spaghetti.
//!
//! Arithmetic and memory operations are emitted instruction by
//! instruction. MMI instructions are delegated to the runtime (`Ctx::mmi`)
//! which interprets them from the raw word. VU0 macros are decoded here,
//! at generation time, into specialised calls `Ctx::vu_<opcode>::<DEST>(fd, fs, ft)`
//! (constant destination mask); the rare opcodes not covered fall back
//! to `Ctx::vu_macro(word)`. `FFX_VU0_NATIVE=0` restores the old emission.

use std::collections::{BTreeSet, HashMap};
use std::fmt::Write as _;

use ps2_analyze::{Analysis, Function, Resolution};
use r5900::{Class, Flow, Insn};

mod code_patches;
pub mod driver;

/// Source emitted at the end of `dispatch.rs`: direct cache in `Ctx`, without
/// `thread_local!` or `RefCell` (the old one cost 2.2% of the game thread).
const CACHE_DISPATCH_EMITTED: &str = r#"
/// Size of the direct address -> index cache (64 KiB).
const CACHE_INDICES: usize = 1 << 13;

/// Role: resolve `pc` to an index into `FUNCS` without binary search.
/// Inputs: `c` (runtime state, holds `dispatch_cache`) and `pc` (EE address).
/// Output: index of the function containing `pc`.
/// Origin: former per-thread cache of this file (moved into `Ctx`).
#[inline]
fn function_index(c: &mut Ctx, pc: u32) -> usize {
    let key_value = ((pc >> 2) as usize) & (CACHE_INDICES - 1);
    let (address_value, index_value) = c.dispatch_cache[key_value];
    if address_value == pc {
        return index_value as usize;
    }
    let index_value = FUNCS.partition_point(|e| e.0 <= pc);
    c.dispatch_cache[key_value] = (pc, index_value as u32);
    index_value
}
"#;

/// Switch to regenerate the VU0 macro instructions (isolation rule:
/// any difference is immediately attributable). Default = 1; `0` emits the
/// old generic call `c.vu_macro(word)`.
fn seen_native_active() -> bool {
    static ACTIVE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ACTIVE.get_or_init(|| {
        std::env::var("FFX_VU0_NATIVE")
            .map(|v| v != "0")
            .unwrap_or(true)
    })
}

/// Switch to regenerate the 16:9 patches (isolation rule:
/// `FFX_169_PATCHES=0` restores the original emission without touch-up).
/// Default = 1: the generator output contains the 3 patches and stays
/// identical to the reference `ws/fns_*` files.
/// emit_p1 point 2: `FFX_EMIT_FRONTS=0` restores the original emission (one tick
/// per block). Default = 1: tick at the boundaries only.
fn fronts_active() -> bool {
    static ACTIVE_VALUE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ACTIVE_VALUE.get_or_init(|| {
        std::env::var("FFX_EMIT_FRONTS")
            .map(|v| v != "0")
            .unwrap_or(true)
    })
}

/// Functions cut too early by the map whose continuation was checked in the game (address following the last
/// instruction): they continue into the next function. The other ends without a jump are almost all padding
/// (`nop`) never reached.
const FOLLOW_UPS_CHECKED: &[u32] = &[
    0x0013_2c90, 0x0016_0f70, 0x0016_1cd4, 0x001c_423c, 0x0022_45d0, 0x0025_0944, 0x0026_4848, 0x0029_e120, 0x002d_c5f8,
];

/// `FFX_EMIT_STRICT=1`: strict MIPS semantics everywhere. Any function end without a jump continues at the next address, and
/// the delay instruction is emitted even when it is also the target of another jump (it is lost by default).
/// By default, the code produced is byte for byte the code with which the game was played and compared to the reference.
fn strict_active() -> bool {
    static A: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *A.get_or_init(|| std::env::var("FFX_EMIT_STRICT").map(|v| v == "1").unwrap_or(false))
}

fn active_patches() -> bool {
    static ACTIVE_VALUE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ACTIVE_VALUE.get_or_init(|| {
        std::env::var("FFX_169_PATCHES")
            .map(|v| v != "0")
            .unwrap_or(true)
    })
}

/// Generated file: path relative to the crate, and content.
#[derive(Debug, Clone)]
pub struct GenFile {
    pub path: String,
    pub text: String,
}

/// Emission options.
#[derive(Debug, Clone)]
pub struct Options {
    /// Number of functions per Rust file.
    pub chunk: usize,
    /// Name of the generated package.
    pub package: String,
    /// Path (relative to the generated crate) to the `ps2-rt` crate.
    pub rt_dep: String,
    /// Path (relative to the generated crate) to the `ps2-elf` crate.
    pub elf_dep: String,
    /// Linker to use (empty = the system default link).
    pub linker: String,
    /// Secondary entry points: addresses in the middle of a function where
    /// execution can resume (game coroutines). Each becomes a block
    /// entry, which lets the dispatcher start the containing function at this `pc`.
    pub extra_entries: Vec<u32>,
}

impl Default for Options {
    fn default() -> Self {
        Options {
            chunk: 500,
            package: "ffx-recomp".to_string(),
            rt_dep: "../../ps2recomp-rs/crates/ps2-rt".to_string(),
            elf_dep: "../../ps2recomp-rs/crates/ps2-elf".to_string(),
            linker: String::new(),
            extra_entries: Vec::new(),
        }
    }
}

/// Emission statistics, to validate the result.
#[derive(Debug, Default, Clone)]
pub struct EmitStats {
    pub functions: usize,
    pub blocks: usize,
    pub instructions: usize,
    /// Direct calls resolved to a known function.
    pub calls: usize,
    /// Direct calls whose target is not a known function.
    pub unresolved_calls: usize,
    /// Instructions non traduites (deleguees a `Ctx::unimplemented`).
    pub unimplemented: usize,
    /// Detail of the untranslated instructions, by mnemonic.
    pub unimplemented_mnemonics: Vec<(&'static str, usize)>,
    /// Jumps out of the function, handled as tail calls.
    pub tail_jumps: usize,
    /// Rust files produced (excluding annexes).
    pub modules: usize,
    /// MIPS instructions replaced by a 16:9 patch (or absorbed by it).
    pub patches: usize,
}

/// Mapping from start address to Rust identifier.
#[derive(Debug, Clone)]
pub struct Names {
    map: HashMap<u32, String>,
}

impl Names {
    /// Builds the table from the seeds of the analysis.
    pub fn from_analysis(analysis: &Analysis) -> Self {
        Self::from_pairs(
            analysis
                .functions
                .iter()
                .map(|f| (f.start, f.name.as_str())),
        )
    }

    pub fn from_pairs<'a, I>(pairs: I) -> Self
    where
        I: IntoIterator<Item = (u32, &'a str)>,
    {
        let mut map: HashMap<u32, String> = HashMap::new();
        let mut used: HashMap<String, u32> = HashMap::new();
        for (addr, raw) in pairs {
            if map.contains_key(&addr) {
                continue;
            }
            let mut name = sanitize(raw);
            while let Some(other) = used.get(&name) {
                if *other == addr {
                    break;
                }
                name.push('_');
            }
            used.insert(name.clone(), addr);
            map.insert(addr, name);
        }
        Names { map }
    }

    pub fn get(&self, addr: u32) -> Option<&str> {
        self.map.get(&addr).map(String::as_str)
    }

    pub fn len(&self) -> usize {
        self.map.len()
    }

    pub fn is_empty(&self) -> bool {
        self.map.is_empty()
    }
}

/// Complete result of an emission.
#[derive(Debug, Clone)]
pub struct Generated {
    pub files: Vec<GenFile>,
    pub stats: EmitStats,
}

impl Generated {
    pub fn file(&self, path: &str) -> Option<&str> {
        self.files
            .iter()
            .find(|f| f.path == path)
            .map(|f| f.text.as_str())
    }
}

/// Emits a complete Rust crate for all the analysed functions.
pub fn emit_crate(analysis: &Analysis, names: &Names, opts: &Options) -> Generated {
    // Safety: if the ELF no longer contains the expected words, fail loudly
    // rather than silently patching another instruction.
    if active_patches() {
        if let Err(error_value) = code_patches::check_words(analysis) {
            panic!("16:9 patch table obsolete: {error_value}");
        }
    }

    // Deterministic order: by start address.
    let mut funcs: Vec<&Function> = analysis
        .functions
        .iter()
        .filter(|f| !f.insns.is_empty())
        .collect();
    funcs.sort_by_key(|f| f.start);

    let chunk = opts.chunk.max(1);
    let modules = funcs.len().div_ceil(chunk);
    let width = ((modules.max(1) - 1).to_string()).len().max(1);

    let mut chunk_of: HashMap<u32, usize> = HashMap::new();
    for (i, f) in funcs.iter().enumerate() {
        chunk_of.insert(f.start, i / chunk);
    }

    let mut emitter = Emitter {
        names,
        chunk_of: &chunk_of,
        width,
        extra_entries: &opts.extra_entries,
        stats: EmitStats {
            functions: funcs.len(),
            modules,
            ..EmitStats::default()
        },
        unimplemented: HashMap::new(),
    };

    let mut files = Vec::with_capacity(modules + 4);

    // Function modules.
    for (m, group) in funcs.chunks(chunk).enumerate() {
        let mut text = String::new();
        let _ = writeln!(
            text,
            "//! Recompiled functions, block {m} ({} functions).\n//!\n//! Generated by `ps2-emit`: do not edit by hand.\n\nuse ps2_rt::Ctx;\n",
            group.len()
        );
        for f in group {
            emitter.emit_function(&mut text, f);
            text.push('\n');
        }
        files.push(GenFile {
            path: format!("src/{}.rs", module_name(m, width)),
            text,
        });
    }

    files.push(GenFile {
        path: "src/dispatch.rs".to_string(),
        text: emitter.emit_dispatch(&funcs),
    });
    files.push(GenFile {
        path: "src/lib.rs".to_string(),
        text: emitter.emit_lib(&funcs, opts),
    });
    files.push(GenFile {
        path: "src/bin/ffx-run.rs".to_string(),
        text: emit_runner(opts),
    });
    files.push(GenFile {
        path: "Cargo.toml".to_string(),
        text: emit_manifest(opts),
    });
    if !opts.linker.is_empty() {
        files.push(GenFile {
            path: ".cargo/config.toml".to_string(),
            text: format!(
                "# Project linker (no system gcc on this machine).\n[target.x86_64-unknown-linux-gnu]\nlinker = \"{}\"\n",
                opts.linker
            ),
        });
    }

    let mut stats = emitter.stats;
    stats.unimplemented_mnemonics = emitter
        .unimplemented
        .into_iter()
        .collect::<Vec<_>>();
    stats
        .unimplemented_mnemonics
        .sort_unstable_by_key(|(_, n)| std::cmp::Reverse(*n));

    Generated { files, stats }
}

fn module_name(i: usize, width: usize) -> String {
    format!("f{i:0width$}")
}

/// Safe Rust identifier.
fn sanitize(raw: &str) -> String {
    let mut s: String = raw
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    if s.is_empty() {
        s.push('f');
    }
    if s.as_bytes()[0].is_ascii_digit() {
        s.insert_str(0, "f_");
    }
    if is_keyword(&s) {
        s.push('_');
    }
    s
}

fn is_keyword(s: &str) -> bool {
    matches!(
        s,
        "as" | "async"
            | "await"
            | "break"
            | "const"
            | "continue"
            | "crate"
            | "dyn"
            | "else"
            | "enum"
            | "extern"
            | "false"
            | "fn"
            | "for"
            | "if"
            | "impl"
            | "in"
            | "let"
            | "loop"
            | "match"
            | "mod"
            | "move"
            | "mut"
            | "pub"
            | "ref"
            | "return"
            | "self"
            | "Self"
            | "static"
            | "struct"
            | "super"
            | "trait"
            | "true"
            | "type"
            | "unsafe"
            | "use"
            | "where"
            | "while"
            | "yield"
    )
}

struct Emitter<'a> {
    names: &'a Names,
    chunk_of: &'a HashMap<u32, usize>,
    width: usize,
    extra_entries: &'a [u32],
    stats: EmitStats,
    unimplemented: HashMap<&'static str, usize>,
}

impl Emitter<'_> {
    fn module(&self, chunk: usize) -> String {
        module_name(chunk, self.width)
    }

    fn emit_function(&mut self, out: &mut String, f: &Function) {
        let name = self.names.get(f.start).unwrap_or(f.name.as_str());
        let blocks = split_blocks(f, self.extra_entries);
        self.stats.blocks += blocks.len();
        self.stats.instructions += f.insns.len();

        // emit_p1 point 2: `tick` only at the function entries and at the
        // backward arcs. A backward arc is a branch (or a resolved indirect jump)
        // whose target is lower than its source address.
        let mut back_targets: BTreeSet<u32> = BTreeSet::new();
        for insn in &f.insns {
            if matches!(insn.flow, Flow::Branch { .. } | Flow::Jump { .. }) && insn.target < insn.addr {
                back_targets.insert(insn.target);
            }
        }
        for j in &f.jumps {
            match &j.resolution {
                Resolution::Constant(t) if *t < j.addr => { back_targets.insert(*t); }
                Resolution::Table(t) => {
                    for target in &t.targets {
                        if *target < j.addr { back_targets.insert(*target); }
                    }
                }
                _ => {}
            }
        }
        // PC where the runtime must be able to pre-empt (HLE/libcdvd/copies).
        const HOOK_PCS: [u32; 4] = [0x002d_f8f0, 0x002d_ded8, 0x0016_3710, 0x0010_e028];

        let _ = writeln!(
            out,
            "/// `{}` @ 0x{:08x}..0x{:08x}",
            name, f.start, f.end
        );
        let _ = writeln!(out, "pub fn {name}(c: &mut Ctx) {{");
        // `entry_pc` allows resuming in the middle of the function (return
        // of a coroutine); otherwise we start at the beginning.
        let _ = writeln!(
            out,
            "    let mut pc: u32 = c.entry_pc.take().unwrap_or(0x{:08x});",
            f.start
        );
        // `__nb` = number of blocks executed since the last tick; it is
        // passed to `tick_front` to keep the semantics of the `steps_left` budget
        // (1 unit per block, as before).
        let _ = writeln!(out, "    let mut __count: u32 = 0;");
        let _ = writeln!(out, "    loop {{");
        let _ = writeln!(out, "        match pc {{");

        for (bi, &(bs, be)) in blocks.iter().enumerate() {
            let addr = f.insns[bs].addr;
            let _ = writeln!(out, "            0x{addr:08x} => {{");
            let front = fronts_active()
                && (bi == 0
                    || back_targets.contains(&addr)
                    || HOOK_PCS.contains(&addr)
                    || self.extra_entries.contains(&addr));
            if front {
                // `tick` false = voluntary end (HLE pad) or budget exhausted:
                // without `c.jump`, the root loop would stop instead of
                // returning to the caller (like `jr ra`).
                let _ = writeln!(
                    out,
                    "                if !c.tick_front(0x{addr:08x}, __count + 1) {{ c.jump = Some(c.u32(31)); return; }}"
                );
                let _ = writeln!(out, "                __count = 0;");
            } else {
                let _ = writeln!(out, "                __count += 1;");
            }
            self.emit_block(out, f, bs, be, &blocks, bi);
            let _ = writeln!(out, "            }}");
        }

        // `pc` leaves the known body: control transfer that the root
        // loop resolves. Case of an inner `pc` not started (dynamic target
        // in the middle of a block): impossible to execute, we treat it
        // as a return to the caller.
        let _ = writeln!(
            out,
            "            _ => {{ if pc >= 0x{:08x} && pc < 0x{:08x} {{ c.unimplemented_jump(pc); c.jump = Some(c.u32(31)); }} else {{ c.jump = Some(pc); }} return; }}",
            f.start, f.end
        );
        let _ = writeln!(out, "        }}");
        let _ = writeln!(out, "    }}");
        let _ = writeln!(out, "}}");
    }

    fn emit_block(
        &mut self,
        out: &mut String,
        f: &Function,
        bs: usize,
        be: usize,
        blocks: &[(usize, usize)],
        bi: usize,
    ) {
        // Last control instruction of the block (the delay slot follows it).
        // A delay slot (e.g. `beql ..., break`) cannot be the terminator:
        // otherwise the branch becomes `unimplemented` and runs
        // unconditionally by mistake. So we look for the last control flow
        // that is not the slot of its predecessor.
        let mut term = None;
        for k in (bs..be).rev() {
            if f.insns[k].is_control_flow()
                && (k == bs || !f.insns[k - 1].has_delay_slot())
            {
                term = Some(k);
                break;
            }
        }

        let Some(k) = term else {
            for j in bs..be {
                self.emit_insn(out, &f.insns[j]);
            }
            if bi + 1 < blocks.len() {
                let next = f.insns[blocks[bi + 1].0].addr;
                let _ = writeln!(out, "                pc = 0x{next:08x};");
            } else {
                // No jump at the end of the function: the code continues at the next address (function cut too early).
                // A return to `$ra` here caused infinite loops and unrestored stacks.
                let next_here = f.insns[be - 1].addr + 4;
                if strict_active() || FOLLOW_UPS_CHECKED.contains(&next_here) {
                    let _ = writeln!(out, "                c.jump = Some(0x{next_here:08x});");
                } else {
                    let _ = writeln!(out, "                c.jump = Some(c.u32(31));");
                }
                let _ = writeln!(out, "                return;");
            }
            return;
        };

        // Instructions before the terminator.
        for j in bs..k {
            self.emit_insn(out, &f.insns[j]);
        }

        let insn = f.insns[k];

        // On the hardware, the branch condition (and the address of a
        // `jr`/`jalr`) is evaluated with the register state BEFORE the delay
        // slot: the delay slot runs after, but its writes are not seen by
        // the comparison. Evaluating the condition afterwards reverses the
        // result when the delay slot writes the tested register
        // (e.g. `beq $v0,$zero ; move $v0,$zero` strips the test instead
        // of the immediate andi, looping forever). Captured before emitting
        // the delay slot.
        let snap = self.emit_delay_snapshot(out, f, &insn);

        // "Likely" branches (beql/bnel/blezl/...): the delay slot runs ONLY
        // if the branch is taken. Fixing it here: running it unconditionally
        // decremented loop counters by mistake (e.g. memcpy: `bnel; addiu a2,-1`
        // made a2 = 30 instead of 32, then the quad loop made a2 negative and
        // ran about 4 billion times).
        let likely = matches!(insn.flow, Flow::Branch { likely: true, .. });
        if likely {
            let _ = writeln!(out, "                if __ds_cond {{");
            if insn.has_delay_slot() {
                if k + 1 < if strict_active() { f.insns.len() } else { be } {
                    self.emit_insn(out, &f.insns[k + 1]);
                }
                for j in (k + 2)..be {
                    self.emit_insn(out, &f.insns[j]);
                }
            } else {
                for j in (k + 1)..be {
                    self.emit_insn(out, &f.insns[j]);
                }
            }
            let _ = writeln!(out, "                    pc = 0x{:08x};", insn.target);
            let _ = writeln!(out, "                }} else {{");
            let _ = writeln!(out, "                    pc = 0x{:08x};", insn.fallthrough());
            let _ = writeln!(out, "                }}");
            return;
        }

        // The delay slot runs before the effect of the jump.
        if insn.has_delay_slot() {
            if k + 1 < if strict_active() { f.insns.len() } else { be } {
                self.emit_insn(out, &f.insns[k + 1]);
            }
            for j in (k + 2)..be {
                self.emit_insn(out, &f.insns[j]);
            }
        } else {
            for j in (k + 1)..be {
                self.emit_insn(out, &f.insns[j]);
            }
        }

        self.emit_terminator(out, f, &insn, snap);
    }

    /// Emits the capture of the block's control effect BEFORE the delay slot
    /// (R5900 MIPS semantics: the branch compares the values from before the
    /// delay slot). Returns the variant to use for `emit_terminator`.
    fn emit_delay_snapshot(&mut self, out: &mut String, f: &Function, insn: &Insn) -> Snap {
        match insn.flow {
            Flow::Branch { .. } => {
                // The condition must be read BEFORE `$ra` is written (BLTZAL/BGEZAL
                // with rs = 31 read `$ra` as an operand).
                let cond = branch_cond(insn.mnemonic, insn.rs as usize, insn.rt as usize);
                let _ = writeln!(out, "                let __ds_cond: bool = {cond};");
                if is_link_branch(insn.mnemonic) {
                    // `$ra` written by the branch: the delay slot sees it.
                    let _ = writeln!(out, "                c.set32(31, 0x{:08x});", insn.addr + 8);
                }
                Snap::Cond
            }
            Flow::Jump { link: true } => {
                // `$ra` written by the `jal`: the delay slot sees it.
                let ret = insn.addr + 8;
                let _ = writeln!(out, "                c.set32(31, 0x{ret:08x});");
                Snap::None
            }
            Flow::Indirect { link: true } => {
                let _ = writeln!(out, "                let __ds_tgt: u32 = c.u32({});", insn.rs);
                let ret = insn.addr + 8;
                let _ = writeln!(out, "                c.set32({}, 0x{ret:08x});", insn.rd);
                Snap::Target
            }
            Flow::Indirect { link: false } => match self.find_jump(f, insn) {
                // Statically resolved target: no register read.
                Some(Resolution::Constant(_)) => Snap::None,
                _ => {
                    // Dynamic target: the register read before the delay slot.
                    let _ = writeln!(out, "                let __ds_tgt: u32 = c.u32({});", insn.rs);
                    Snap::Target
                }
            },
            _ => Snap::None,
        }
    }

    fn emit_terminator(&mut self, out: &mut String, f: &Function, insn: &Insn, snap: Snap) {
        match insn.flow {
            Flow::Branch { .. } => {
                let cond = match snap {
                    Snap::Cond => "__ds_cond".to_string(),
                    Snap::None => branch_cond(insn.mnemonic, insn.rs as usize, insn.rt as usize),
                    Snap::Target => unreachable!(),
                };
                let _ = writeln!(out, "                if {cond} {{");
                let _ = writeln!(out, "                    pc = 0x{:08x};", insn.target);
                let _ = writeln!(out, "                }} else {{");
                let _ = writeln!(
                    out,
                    "                    pc = 0x{:08x};",
                    insn.fallthrough()
                );
                let _ = writeln!(out, "                }}");
            }
            Flow::Jump { link: true } => {
                // Direct call: the target is passed to the root dispatcher.
                // `$ra` has already been set before the delay slot.
                // A target in the middle of a known function is a real entry point (the switch enters there through `entry_pc`).
                if self.names.get(insn.target).is_some() || (0x10_0000..0x30_0000).contains(&insn.target) {
                    let _ = writeln!(out, "                c.jump = Some(0x{:08x});", insn.target);
                    self.stats.calls += 1;
                } else {
                    let _ = writeln!(
                        out,
                        "                c.unimplemented_call(0x{:08x});",
                        insn.target
                    );
                    self.stats.unresolved_calls += 1;
                    let ret = insn.addr + 8;
                    let _ = writeln!(out, "                c.jump = Some(0x{ret:08x});");
                }
                let _ = writeln!(out, "                return;");
            }
            Flow::Jump { link: false } => {
                if in_function(f, insn.target) {
                    let _ = writeln!(out, "                pc = 0x{:08x};", insn.target);
                } else if self.names.get(insn.target).is_some() {
                    // Tail call: `$ra` stays that of the caller.
                    let _ = writeln!(out, "                c.jump = Some(0x{:08x});", insn.target);
                    let _ = writeln!(out, "                return;");
                    self.stats.tail_jumps += 1;
                } else {
                    // Jump to an inner point of another function
                    // (coroutine tails: `j 0x17142c`). The dispatcher
                    // re-enters the containing function at `entry_pc`, and
                    // treats unmapped addresses as a return to the
                    // caller, counting the failure.
                    let _ = writeln!(out, "                c.jump = Some(0x{:08x});", insn.target);
                    let _ = writeln!(out, "                return;");
                    self.stats.tail_jumps += 1;
                }
            }
            Flow::Indirect { link: false } => match self.find_jump(f, insn) {
                Some(Resolution::Constant(t)) => {
                    if in_function(f, *t) {
                        let _ = writeln!(out, "                pc = 0x{t:08x};");
                    } else if self.names.get(*t).is_some() {
                        let _ = writeln!(out, "                c.jump = Some(0x{t:08x});");
                        let _ = writeln!(out, "                return;");
                        self.stats.tail_jumps += 1;
                    } else {
                        // Constant target: generic transfer (inner point
                        // of a coroutine or unmapped address,
                        // resolved by the root loop).
                        let _ = writeln!(out, "                c.jump = Some(0x{t:08x});");
                        let _ = writeln!(out, "                return;");
                        self.stats.tail_jumps += 1;
                    }
                }
                // Dynamic target: the register holds the final address
                // (captured before the delay slot).
                _ => match snap {
                    Snap::Target => {
                        let _ = writeln!(out, "                pc = __ds_tgt;");
                    }
                    Snap::None => {
                        let _ = writeln!(out, "                pc = c.u32({});", insn.rs);
                    }
                    Snap::Cond => unreachable!(),
                },
            },
            Flow::Indirect { link: true } => {
                // `$ra` (or `rd`) has already been set before the delay slot.
                let _ = writeln!(out, "                c.jump = Some(__ds_tgt);");
                let _ = writeln!(out, "                return;");
            }
            Flow::Return => {
                // MIPS return: in the flat model, this is a transfer to
                // `$ra` that the dispatcher resolves. It is also the resume mechanism
                // of the game's coroutines (context restored).
                let _ = writeln!(out, "                c.jump = Some(c.u32(31));");
                let _ = writeln!(out, "                return;");
            }
            Flow::Trap => {
                self.emit_trap(out, insn);
            }
            Flow::Next => {
                // Should not happen: the block has no terminator.
                let _ = writeln!(out, "                c.jump = Some(c.u32(31));");
                let _ = writeln!(out, "                return;");
            }
        }
    }

    fn emit_trap(&mut self, out: &mut String, insn: &Insn) {
        match insn.mnemonic {
            "eret" => {
                let _ = writeln!(out, "                pc = c.eret();");
            }
            "syscall" => {
                let _ = writeln!(out, "                c.syscall();");
                let _ = writeln!(out, "                pc = 0x{:08x};", insn.addr + 4);
            }
            "break" => {
                let _ = writeln!(out, "                c.breakpoint();");
                let _ = writeln!(out, "                pc = 0x{:08x};", insn.addr + 4);
            }
            _ => {
                let _ = writeln!(out, "                c.trap(0x{:08x});", insn.word);
                let _ = writeln!(out, "                pc = 0x{:08x};", insn.addr + 4);
            }
        }
    }

    fn find_jump<'a>(&self, f: &'a Function, insn: &Insn) -> Option<&'a Resolution> {
        f.jumps
            .iter()
            .find(|j| j.addr == insn.addr)
            .map(|j| &j.resolution)
    }

    fn emit_dispatch(&self, funcs: &[&Function]) -> String {
        let mut out = String::new();
        let _ = writeln!(
            out,
            "//! Dispatch by address (indirect calls and entry point).\n//!\n//! Generated by `ps2-emit`.\n\nuse ps2_rt::Ctx;\n"
        );
        let _ = writeln!(out, "/// Table sorted by address: (start, end, function).");
        let _ = writeln!(out, "static FUNCS: &[(u32, u32, fn(&mut Ctx))] = &[");
        for f in funcs {
            let chunk = self.chunk_of[&f.start];
            let name = self.names.get(f.start).unwrap_or(f.name.as_str());
            let _ = writeln!(
                out,
                "    (0x{:08x}, 0x{:08x}, crate::{}::{}),",
                f.start,
                f.end,
                self.module(chunk),
                name
            );
        }
        let _ = writeln!(out, "];\n");
        let _ = writeln!(out, "/// Root execution loop.");
        let _ = writeln!(out, "///");
        let _ = writeln!(out, "/// Each recompiled function stops as soon as a control transfer");
        let _ = writeln!(out, "/// leaves its body (`jr ra`, jump, call) by setting `c.jump`: the");
        let _ = writeln!(out, "/// loop resolves the target, including in the middle of another function");
        let _ = writeln!(out, "/// (`c.entry_pc`), which models coroutine returns without");
        let _ = writeln!(out, "/// pushing Rust stack frames.");
        let _ = writeln!(out, "pub fn call(c: &mut Ctx, addr: u32) {{");
        // Self-registration: lets the runtime invoke the recompiled code
        // (DMA/intc handlers, CD callback, started thread).
        let _ = writeln!(out, "    c.call_fn = Some(call);");
        let _ = writeln!(out, "    let saved_entry = c.entry_pc.take();");
        let _ = writeln!(out, "    let saved_jump = c.jump.take();");
        let _ = writeln!(out, "    let mut pc = addr;");
        let _ = writeln!(out, "    loop {{");
        let _ = writeln!(out, "        // Budget exhausted: stop now (avoids the loop");
        let _ = writeln!(out, "        // `tick -> ra` indefinie).");
        let _ = writeln!(out, "        if c.steps_left == 0 {{ break; }}");
        let _ = writeln!(out, "        c.entry_pc = Some(pc);");
        let _ = writeln!(out, "        c.calls += 1;");
        let _ = writeln!(out, "        let i = function_index(c, pc);");
        let _ = writeln!(
            out,
            "        if i == 0 || pc >= FUNCS[i - 1].1 {{"
        );
        let _ = writeln!(out, "            c.entry_pc = None;");
        let _ = writeln!(out, "            c.unimplemented_call(pc);");
        // Unmapped target: the equivalent of the recursive model (`dispatch::call`
        // returned to the caller) is to resume at `ra`. Without this, a
        // single missing function would stop the whole program.
        let _ = writeln!(out, "            let ra = c.u32(31);");
        let _ = writeln!(
            out,
            "            if ra == 0 || ra == pc {{ break; }}"
        );
        let _ = writeln!(out, "            pc = ra;");
        let _ = writeln!(out, "            continue;");
        let _ = writeln!(out, "        }}");
        let _ = writeln!(out, "        (FUNCS[i - 1].2)(c);");
        let _ = writeln!(out, "        match c.jump.take() {{");
        let _ = writeln!(out, "            Some(next) if next != 0 => pc = next,");
        let _ = writeln!(out, "            _ => break,");
        let _ = writeln!(out, "        }}");
        let _ = writeln!(out, "    }}");
        let _ = writeln!(out, "    c.entry_pc = saved_entry;");
        let _ = writeln!(out, "    c.jump = saved_jump;");
        let _ = writeln!(out, "}}");
        // Direct cache in Ctx (no more thread_local/RefCell on the path of
        // each call). The runtime provides `Ctx::dispatch_cache`.
        out.push_str(CACHE_DISPATCH_EMITTED);
        out
    }

    fn emit_lib(&self, _funcs: &[&Function], opts: &Options) -> String {
        let mut out = String::new();
        let _ = writeln!(
            out,
            "//! Code recompiled by `ps2-emit`.\n//!\n//! Generated automatically: do not edit by hand.\n\n#![allow(non_snake_case, non_camel_case_types, unused_mut, unused_assignments, unused_variables)]\n\npub use ps2_rt::Ctx;\n\npub mod dispatch;"
        );
        for m in 0..self.stats.modules {
            let _ = writeln!(out, "pub mod {};", self.module(m));
        }
        let _ = writeln!(out);
        let _ = writeln!(out, "// Packet : `{}`.", opts.package);
        out
    }
}

/// True if `addr` falls in the function.
fn in_function(f: &Function, addr: u32) -> bool {
    addr >= f.start && addr < f.end
}

/// Splits the instructions into blocks, each entry of which can be a
/// jump target: end of jump (delay slot included), branch targets, table targets.
fn split_blocks(f: &Function, extra_entries: &[u32]) -> Vec<(usize, usize)> {
    let base = f.insns[0].addr;
    let last = f.insns.last().unwrap().addr;
    let mut starts: BTreeSet<usize> = BTreeSet::new();
    starts.insert(0);

    let index = |addr: u32| -> Option<usize> {
        if addr < base || addr > last || (addr - base) % 4 != 0 {
            return None;
        }
        Some(((addr - base) / 4) as usize)
    };

    // Secondary entry points (coroutine resumes).
    for &addr in extra_entries {
        if let Some(i) = index(addr) {
            starts.insert(i);
        }
    }

    for insn in &f.insns {
        if insn.has_delay_slot() {
            if let Some(i) = index(insn.addr + 8) {
                starts.insert(i);
            }
        } else if matches!(insn.flow, Flow::Trap) {
            if let Some(i) = index(insn.addr + 4) {
                starts.insert(i);
            }
        }
        if matches!(insn.flow, Flow::Branch { .. } | Flow::Jump { .. }) {
            if let Some(i) = index(insn.target) {
                starts.insert(i);
            }
        }
    }
    for j in &f.jumps {
        match &j.resolution {
            Resolution::Constant(t) => {
                if let Some(i) = index(*t) {
                    starts.insert(i);
                }
            }
            Resolution::Table(t) => {
                for target in &t.targets {
                    if let Some(i) = index(*target) {
                        starts.insert(i);
                    }
                }
            }
            _ => {}
        }
    }

    let bounds: Vec<usize> = starts.into_iter().collect();
    let mut blocks = Vec::with_capacity(bounds.len());
    for (k, &s) in bounds.iter().enumerate() {
        let e = bounds.get(k + 1).copied().unwrap_or(f.insns.len());
        if s < e && s < f.insns.len() {
            blocks.push((s, e.min(f.insns.len())));
        }
    }
    blocks
}

fn is_link_branch(m: &str) -> bool {
    matches!(m, "bltzal" | "bltzall" | "bgezal" | "bgezall")
}

/// Control-effect capture, evaluated differently before the delay slot.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Snap {
    /// No capture needed.
    None,
    /// Branch condition captured in `__ds_cond`.
    Cond,
    /// Indirect target captured in `__ds_tgt`.
    Target,
}

fn branch_cond(m: &str, rs: usize, rt: usize) -> String {
    match m {
        "beq" | "beql" => format!("c.u64({rs}) == c.u64({rt})"),
        "bne" | "bnel" => format!("c.u64({rs}) != c.u64({rt})"),
        "blez" | "blezl" => format!("c.i64({rs}) <= 0"),
        "bgtz" | "bgtzl" => format!("c.i64({rs}) > 0"),
        "bltz" | "bltzl" | "bltzal" | "bltzall" => format!("c.i64({rs}) < 0"),
        "bgez" | "bgezl" | "bgezal" | "bgezall" => format!("c.i64({rs}) >= 0"),
        "bc1f" | "bc1fl" => "c.fcr31 & (1 << 23) == 0".to_string(),
        "bc1t" | "bc1tl" => "c.fcr31 & (1 << 23) != 0".to_string(),
        "bc2f" | "bc2fl" => "!c.vu_cond()".to_string(),
        "bc2t" | "bc2tl" => "c.vu_cond()".to_string(),
        _ => "false".to_string(),
    }
}

fn emit_manifest(opts: &Options) -> String {
    format!(
        "[package]\nname = \"{}\"\nversion = \"0.1.0\"\nedition = \"2021\"\nlicense = \"GPL-3.0-or-later\"\n\n[dependencies]\nps2-rt = {{ path = \"{}\" }}\nps2-elf = {{ path = \"{}\" }}\n",
        opts.package, opts.rt_dep, opts.elf_dep
    )
}

fn emit_runner(opts: &Options) -> String {
    let krate = opts.package.replace('-', "_");
    format!(
        r#"//! Loads a PS2 ELF into memory and calls its entry point.
//!
//! Generated by `ps2-emit`. Usage: `ffx-run <elf>`.

use ps2_elf::Elf;
use {krate}::{{dispatch, Ctx}};

fn main() {{
    let path = match std::env::args().nth(1) {{
        Some(p) => p,
        None => {{
            eprintln!("usage: ffx-run <elf>");
            std::process::exit(2);
        }}
    }};
    let bytes = std::fs::read(&path).expect("read de l'ELF");
    let elf = Elf::parse(&bytes).expect("ELF invalid");

    let mut c = Ctx::new();
    for s in &elf.sections {{
        if s.is_loaded() && !s.data.is_empty() {{
            let base = (s.addr as usize) & (ps2_rt::RAM_SIZE - 1);
            let end = base + s.data.len();
            if end <= ps2_rt::RAM_SIZE {{
                c.ram[base..end].copy_from_slice(s.data);
            }}
        }}
    }}

    // Initial stack: the PS2 loader places it high in RDRAM.
    c.set32(29, 0x01ff_0000);
    c.set32(31, 0);

    // Instruction budget (2nd argument), so it does not get stuck on a
    // hardware wait loop.
    c.trace = std::env::var_os("FFX_TRACE").is_some();
    c.steps_left = std::env::args()
        .nth(2)
        .and_then(|s| s.parse().ok())
        .unwrap_or(30_000_000);

    // Optional disc image for CD reads (2048-byte sectors).
    if let Ok(iso_path) = std::env::var("FFX_ISO") {{
        if let Ok(f) = ps2_rt::DiscValue::open_data(&iso_path) {{
            c.iso = Some(std::rc::Rc::new(std::cell::RefCell::new(f)));
            eprintln!("ISO: {{iso_path}}");
        }} else {{
            eprintln!("ISO illisible: {{iso_path}}");
        }}
    }}

    dispatch::call(&mut c, elf.entry);

    println!(
        "calls={{}} syscalls={{}} non implementes={{}} last_data=0x{{:08x}} stop=0x{{:08x}} budget={{}}",
        c.calls, c.syscalls, c.unimplemented, c.last_unimplemented, c.pc, c.steps_left
    );
    // RDRAM dump (32 MiB) for offline analysis: FFX_DUMP=<file>.
    if let Ok(path) = std::env::var("FFX_DUMP") {{
        match std::fs::write(&path, &c.ram[..]) {{
            Ok(()) => eprintln!("RAM dump -> {{path}}"),
            Err(e) => eprintln!("RAM dump impossible {{path}}: {{e}}"),
        }}
    }}
    if c.trace {{
        let mut top: Vec<(u32, u64)> = c.syscall_counts.iter().map(|(k, v)| (*k, *v)).collect();
        top.sort_unstable_by_key(|(_, n)| std::cmp::Reverse(*n));
        for (num, n) in top.iter().take(8) {{
            println!("  syscall 0x{{:03x}} : {{}}", num, n);
        }}
        // Coverage: distinct blocks hit and the busiest 64 KiB bases.
        println!("  blocks distincts : {{}}", c.pc_hist.len());
        let mut buckets: std::collections::HashMap<u32, u64> = std::collections::HashMap::new();
        for (pc, n) in c.pc_hist.iter() {{
            *buckets.entry(pc & 0xffff_0000).or_default() += n;
        }}
        let mut topb: Vec<(u32, u64)> = buckets.into_iter().collect();
        topb.sort_unstable_by_key(|(_, n)| std::cmp::Reverse(*n));
        for (base, n) in topb.iter().take(10) {{
            println!("  base 0x{{:04x}}0000 : {{}}", base >> 16, n);
        }}
        let mut topp: Vec<(u32, u64)> = c.pc_hist.iter().map(|(k, v)| (*k, *v)).collect();
        topp.sort_unstable_by_key(|(_, n)| std::cmp::Reverse(*n));
        for (pc, n) in topp.iter().take(12) {{
            println!("  pc 0x{{:08x}} : {{}}", pc, n);
        }}
        // Full dump for external analysis (coverage gaps, slots).
        if let Ok(mut f) = std::fs::File::create("/tmp/opencode/pchist.txt") {{
            use std::io::Write as _;
            let mut all: Vec<(u32, u64)> = c.pc_hist.iter().map(|(k, v)| (*k, *v)).collect();
            all.sort_unstable_by_key(|(k, _)| *k);
            for (pc, n) in all {{
                let _ = writeln!(f, "0x{{pc:08x}} {{n}}", pc = pc, n = n);
            }}
            let _ = writeln!(f, "slots (0x78e530, 56 bytes_value) : state_value a +49");
            for i in 0..64u32 {{
                let base = 0x0078e530 + i * 56;
                let b = c.ram[(base + 49) as usize];
                let w0 = c.rw(base);
                let w40 = c.rw(base + 40);
                let _ = writeln!(f, "slot {{i}} w0=0x{{w0:08x}} w40=0x{{w40:08x}} byte49={{b}}", i = i, w0 = w0, w40 = w40, b = b);
            }}
            let _ = writeln!(f, "counter78b100={{}} frame79b110={{}} ptr595f64=0x{{:08x}} ctx57cb98=0x{{:08x}} sema5663e8={{}} sema5663ec={{}} queue57cba0={{}} head57cba4=0x{{:08x}} buf57cba8=0x{{:08x}}",
                c.rw(0x0078_b100), c.rq(0x0078_b110), c.rw(0x0059_5f64), c.rw(0x0057_cb98),
                c.rw(0x0056_63e8), c.rw(0x0056_63ec), c.rw(0x0057_cba0), c.rw(0x0057_cba4), c.rw(0x0057_cba8));
            // First bytes of the areas loaded by CD reads.
            for (name, addr) in [("ovl", 0x0058_4670u32), ("cdbuf1", 0x00a0_3180u32), ("cdbuf2", 0x00a2_31c0u32)] {{
                let w: Vec<String> = (0..8).map(|j| format!("{{:08x}}", c.rw(addr + j * 4))).collect();
                let _ = writeln!(f, "{{name}}=0x{{addr:08x}} words={{w:?}}", name = name, addr = addr, w = w);
            }}
            let w: Vec<String> = (0..14).map(|j| format!("{{:08x}}", c.rw(0x0078_e568 + j * 4))).collect();
            let _ = writeln!(f, "slot1raw=0x0078e568 words={{w:?}}", w = w);
            let tgt = c.rw(0x00a0_0010);
            let w: Vec<String> = (0..8).map(|j| format!("{{:08x}}", c.rw(tgt + j * 4))).collect();
            let _ = writeln!(f, "jalrtgt=0x{{tgt:08x}} words={{w:?}}", tgt = tgt, w = w);
            let ctx0 = c.rw(0x0059_7e38);
            let w: Vec<String> = (0..8).map(|j| format!("{{:08x}}", c.rw(ctx0 + j * 4))).collect();
            let _ = writeln!(f, "ctx0=0x{{ctx0:08x}} words={{w:?}}", ctx0 = ctx0, w = w);
            let ra = c.rw(ctx0 + 176);
            let _ = writeln!(f, "ctx0 saved ra=0x{{ra:08x}}", ra = ra);
            let w: Vec<String> = (0..8).map(|j| format!("{{:08x}}", c.rw(ctx0 + 48 + j * 4))).collect();
            let _ = writeln!(f, "ctx0+48 words={{w:?}}", w = w);
            // Current node (ctx) and switch buffer.
            let ctx = c.rw(0x0057_cb98);
            for (name, off) in [("+0x00", 0u32), ("+0x20", 0x20), ("+0xb0", 0xb0), ("+0x2e0", 0x2e0), ("+0x2f0", 0x2f0), ("+0x300", 0x300), ("+0x310", 0x310), ("+0x2c0", 0x2c0)] {{
                let _ = writeln!(f, "node{{off}} 0x{{:08x}} = 0x{{:08x}}", ctx.wrapping_add(off), c.rw(ctx.wrapping_add(off)));
            }}
            let buf = c.rw(0x0057_cba8);
            let w: Vec<String> = (0..32).map(|j| format!("{{:08x}}", c.rw(buf + j * 4))).collect();
            let _ = writeln!(f, "buf=0x{{buf:08x}} words={{w:?}}", buf = buf, w = w);
            let w: Vec<String> = (0..16).map(|j| format!("{{:016x}}", c.rq(buf + j * 8))).collect();
            let _ = writeln!(f, "bufQ words={{w:?}}", w = w);
            // Node work counter (resumes at 0).
            let w: Vec<String> = (0..32).map(|j| format!("{{:08x}}", c.rw(ctx + 0x2c0 + j * 4))).collect();
            let _ = writeln!(f, "node2c0 words={{w:?}}", w = w);
        }}
    }}
}}
"#
    )
}

// ---------------------------------------------------------------------------
// Instructions
// ---------------------------------------------------------------------------

impl Emitter<'_> {
    fn emit_insn(&mut self, out: &mut String, i: &Insn) {
        let rs = i.rs as usize;
        let rt = i.rt as usize;
        let rd = i.rd as usize;
        let sa = i.sa;
        let imm = i.imm as u32;
        let ea = format!("c.u32({rs}).wrapping_add(0x{imm:08x})");
        let w = i.word;

        macro_rules! l {
            ($($arg:tt)*) => {{
                let _ = writeln!(out, "                {}", format!($($arg)*));
            }};
        }

        // 16:9 patches (table `code_patches.rs`). An entry can cover
        // several consecutive instructions: the first emits all the
        // replacement lines, the following ones are absorbed (the emitted block
        // already contains their equivalent, including the original `else` path).
        if active_patches() {
            if let Some((patch_value, index)) = code_patches::patch_for(i.addr) {
                if i.word == patch_value.words_originals[index] {
                    self.stats.patches += 1;
                    if index == 0 {
                        for line_value in patch_value.lines_value {
                            let _ = writeln!(out, "                {line_value}");
                        }
                    }
                    return;
                }
            }
        }

        match i.mnemonic {
            // ------------------------------------------------------ arithmetique
            "lui" => l!(
                "c.set32({rt}, 0x{:08x});",
                ((i.imm as u32) & 0xffff) << 16
            ),
            "addi" | "addiu" => l!("c.set32({rt}, c.u32({rs}).wrapping_add(0x{imm:08x}));"),
            "daddi" | "daddiu" => l!(
                "c.set64({rt}, c.u64({rs}).wrapping_add(0x{:016x}));",
                i.imm as i64 as u64
            ),
            "add" | "addu" => l!("c.set32({rd}, c.u32({rs}).wrapping_add(c.u32({rt})));"),
            "sub" | "subu" => l!("c.set32({rd}, c.u32({rs}).wrapping_sub(c.u32({rt})));"),
            "dadd" | "daddu" => l!("c.set64({rd}, c.u64({rs}).wrapping_add(c.u64({rt})));"),
            "dsub" | "dsubu" => l!("c.set64({rd}, c.u64({rs}).wrapping_sub(c.u64({rt})));"),

            // ------------------------------------------------------------ logic
            "and" => l!("c.set64({rd}, c.u64({rs}) & c.u64({rt}));"),
            "or" => l!("c.set64({rd}, c.u64({rs}) | c.u64({rt}));"),
            "xor" => l!("c.set64({rd}, c.u64({rs}) ^ c.u64({rt}));"),
            "nor" => l!("c.set64({rd}, !(c.u64({rs}) | c.u64({rt})));"),
            // Immediate logic: 64 bits, immediate zero-extended.
            "andi" => l!("c.set64({rt}, c.u64({rs}) & 0x{:04x});", imm & 0xffff),
            "ori" => l!("c.set64({rt}, c.u64({rs}) | 0x{:04x});", imm & 0xffff),
            "xori" => l!("c.set64({rt}, c.u64({rs}) ^ 0x{:04x});", imm & 0xffff),

            // --------------------------------------------------------- comparison
            "slt" => l!("c.set64({rd}, (c.i64({rs}) < c.i64({rt})) as u64);"),
            "sltu" => l!("c.set64({rd}, (c.u64({rs}) < c.u64({rt})) as u64);"),
            // `slti`/`sltiu` are I-format: the destination is `rt`, not `rd`.
            "slti" => l!("c.set64({rt}, (c.i64({rs}) < ({}i64)) as u64);", i.imm),
            // Immediate sign-extended to 64 bits, then unsigned comparison.
            "sltiu" => l!(
                "c.set64({rt}, (c.u64({rs}) < 0x{:016x}u64) as u64);",
                i.imm as i64 as u64
            ),

            // ------------------------------------------------------------- shifts
            // R5900 32-bit shifts: they operate on the low 32 bits of rt,
            // result sign-extended to 64 bits (`set32`). Emitting them in 64 bits
            // broke `lw` (sign) + `srl`: 0x9846e64a >> 24 gave
            // 0xffffff98 instead of 0x98 (wrong size in mdg FUN_001630b0).
            "sll" => l!("c.set32({rd}, c.u32({rt}) << {sa});"),
            "srl" => l!("c.set32({rd}, c.u32({rt}) >> {sa});"),
            "sra" => l!("c.set32({rd}, ((c.u32({rt}) as i32) >> {sa}) as u32);"),
            "sllv" => l!("c.set32({rd}, c.u32({rt}) << (c.u32({rs}) & 31));"),
            "srlv" => l!("c.set32({rd}, c.u32({rt}) >> (c.u32({rs}) & 31));"),
            "srav" => l!("c.set32({rd}, ((c.u32({rt}) as i32) >> (c.u32({rs}) & 31)) as u32);"),
            "dsll" => l!("c.set64({rd}, c.u64({rt}) << {sa});"),
            "dsrl" => l!("c.set64({rd}, c.u64({rt}) >> {sa});"),
            "dsra" => l!("c.set64({rd}, (c.i64({rt}) >> {sa}) as u64);"),
            "dsll32" => l!("c.set64({rd}, c.u64({rt}) << {});", sa + 32),
            "dsrl32" => l!("c.set64({rd}, c.u64({rt}) >> {});", sa + 32),
            "dsra32" => l!("c.set64({rd}, (c.i64({rt}) >> {}) as u64);", sa + 32),
            "dsllv" => l!("c.set64({rd}, c.u64({rt}) << (c.u32({rs}) & 63));"),
            "dsrlv" => l!("c.set64({rd}, c.u64({rt}) >> (c.u32({rs}) & 63));"),
            "dsrav" => l!("c.set64({rd}, (c.i64({rt}) >> (c.u32({rs}) & 63)) as u64);"),

            // ---------------------------------------------------------- conditionnel
            "movz" => l!("if c.u64({rt}) == 0 {{ c.set64({rd}, c.u64({rs})); }}"),
            "movn" => l!("if c.u64({rt}) != 0 {{ c.set64({rd}, c.u64({rs})); }}"),
            "movf" => l!(
                "if c.fcr31 & (1 << 23) == 0 {{ c.set64({rd}, c.u64({rs})); }}"
            ),
            "movt" => l!(
                "if c.fcr31 & (1 << 23) != 0 {{ c.set64({rd}, c.u64({rs})); }}"
            ),

            // ------------------------------------------------------- multiplication
            "mult" => l!("c.mult({rd}, c.u32({rs}), c.u32({rt}));"),
            "multu" => l!("c.multu({rd}, c.u32({rs}), c.u32({rt}));"),
            "div" => l!("c.div(c.i32({rs}), c.i32({rt}));"),
            "divu" => l!("c.divu(c.u32({rs}), c.u32({rt}));"),
            "madd" => l!("c.madd({rd}, c.u32({rs}), c.u32({rt}));"),
            "maddu" => l!("c.maddu({rd}, c.u32({rs}), c.u32({rt}));"),
            "msub" => l!("c.msub({rd}, c.u32({rs}), c.u32({rt}));"),
            "msubu" => l!("c.msubu({rd}, c.u32({rs}), c.u32({rt}));"),
            "mfhi" => l!("c.set64({rd}, c.hi as u64);"),
            "mflo" => l!("c.set64({rd}, c.lo as u64);"),
            "mthi" => l!("c.hi = c.i64({rs}) as i128 as u128;"),
            "mtlo" => l!("c.lo = c.i64({rs}) as i128 as u128;"),

            // ------------------------------------------------------------- memory
            "lb" => l!("c.set32({rt}, c.lb({ea}));"),
            "lbu" => l!("c.set32({rt}, c.lbu({ea}));"),
            "lh" => l!("c.set32({rt}, c.lh({ea}));"),
            "lhu" => l!("c.set32({rt}, c.lhu({ea}));"),
            "lw" => l!("c.set32({rt}, c.lw({ea}));"),
            "lwu" => l!("c.set64({rt}, c.lwu({ea}));"),
            "ld" => l!("c.set64({rt}, c.ld({ea}));"),
            "ldl" => l!("c.set64({rt}, c.ldl({ea}, c.u64({rt})));"),
            "ldr" => l!("c.set64({rt}, c.ldr({ea}, c.u64({rt})));"),
            "lwl" => l!("c.set32({rt}, c.lwl({ea}, c.u32({rt})));"),
            "lwr" => l!("c.set64({rt}, c.lwr({ea}, c.u64({rt})));"),
            "sb" => l!("c.wb({ea}, c.u32({rt}) as u8);"),
            "sh" => l!("c.wh({ea}, c.u32({rt}) as u16);"),
            "sw" => l!("c.ww({ea}, c.u32({rt}));"),
            "sd" => l!("c.wd({ea}, c.u64({rt}));"),
            "sdl" => l!("c.sdl({ea}, c.u64({rt}));"),
            "sdr" => l!("c.sdr({ea}, c.u64({rt}));"),
            "swl" => l!("c.swl({ea}, c.u64({rt}));"),
            "swr" => l!("c.swr({ea}, c.u64({rt}));"),
            "lq" => l!("c.set128({rt}, c.rq({ea}));"),
            "sq" => l!("c.wq({ea}, c.vec({rt}));"),
            "ll" => l!("c.set32({rt}, c.lw({ea}));"),
            "lld" => l!("c.set64({rt}, c.ld({ea}));"),
            "sc" => {
                l!("c.ww({ea}, c.u32({rt}));");
                l!("c.set32({rt}, 1);");
            }
            "scd" => {
                l!("c.wd({ea}, c.u64({rt}));");
                l!("c.set32({rt}, 1);");
            }

            // --------------------------------------------------- coprocessors, access
            "lwc1" => l!("c.lwc1({rt}, {ea});"),
            "swc1" => l!("c.swc1({rt}, {ea});"),
            "ldc1" => l!("c.ldc1({rt}, {ea});"),
            "sdc1" => l!("c.sdc1({rt}, {ea});"),
            "lwc2" => l!("c.lwc2({rt}, {ea});"),
            "swc2" => l!("c.swc2({rt}, {ea});"),
            "lqc2" => l!("c.lqc2({rt}, {ea});"),
            "sqc2" => l!("c.sqc2({rt}, {ea});"),
            "pref" | "cache" | "sync" => {
                l!("// {w:08x}: memory index with no visible effect");
            }

            // -------------------------------------------------------------- FPU
            // COP1 R format: fd = bits 6-10 (sa), fs = bits 11-15 (rd), ft = bits 16-20 (rt);
            // the rs field holds the format (0x10 = S, 0x14 = W), not a register.
            "add.s" => l!("c.fadd_s({sa}, {rd}, {rt});"),
            "sub.s" => l!("c.fsub_s({sa}, {rd}, {rt});"),
            "mul.s" => l!("c.fmul_s({sa}, {rd}, {rt});"),
            "div.s" => l!("c.fdiv_s({sa}, {rd}, {rt});"),
            "sqrt.s" => l!("c.fsqrt_s({sa}, {rt});"),
            "abs.s" => l!("c.fabs_s({sa}, {rd});"),
            "mov.s" => l!("c.fmov_s({sa}, {rd});"),
            "neg.s" => l!("c.fneg_s({sa}, {rd});"),
            "max.s" => l!("c.fmax_s({sa}, {rd}, {rt});"),
            "min.s" => l!("c.fmin_s({sa}, {rd}, {rt});"),
            "rsqrt.s" => l!("c.frsqrt_s({sa}, {rd}, {rt});"),
            "cvt.s.w" => l!("c.fcvt_s_w({sa}, {rd});"),
            "cvt.w.s" => l!("c.fcvt_w_s({sa}, {rd}, 0x0d);"),
            "round.w.s" => l!("c.fcvt_w_s({sa}, {rd}, 0x0c);"),
            "trunc.w.s" => l!("c.fcvt_w_s({sa}, {rd}, 0x0d);"),
            "ceil.w.s" => l!("c.fcvt_w_s({sa}, {rd}, 0x0e);"),
            "floor.w.s" => l!("c.fcvt_w_s({sa}, {rd}, 0x0f);"),
            "mfc1" => l!("c.set32({rt}, c.fbits({rd}));"),
            "mtc1" => l!("c.set_fbits({rd}, c.u32({rt}));"),
            "cfc1" => l!("c.set32({rt}, c.fcr31);"),
            "ctc1" => l!("c.fcr31 = c.u32({rt});"),

            // ------------------------------------------------------------- shuffles
            "mtsab" => l!("c.sa = ((c.u32({rs}) ^ 0x{:x}) & 0xf) << 3;", imm & 0xf),
            "mtsah" => l!("c.sa = ((c.u32({rs}) ^ 0x{:x}) & 0x7) << 4;", imm & 0x7),

            // -------------------------------------------------------------- COP0
            "mfc0" => l!("c.mfc0({rt}, {rd});"),
            "mtc0" => l!("c.mtc0({rt}, {rd});"),
            "di" => l!("c.cop0[12] &= !0x0001_0001u32;"),
            "ei" => l!("c.cop0[12] |= 0x0001_0001u32;"),

            // -------------------------------------------------------------- VU0 macro
            "qmfc2" => l!("c.set128({rt}, c.vf_bits({rd}));"),
            "qmtc2" => l!("c.set_vf_bits({rd}, c.vec({rt}));"),
            "cfc2" => l!("c.set32({rt}, c.vi_read({rd}));"),
            "ctc2" => l!("c.vi_write({rd}, c.u32({rt}));"),
            // `break` in a delay slot (e.g. `beql ..., break`): the compiler's
            // assertion test. As a terminator it goes through
            // `emit_trap`; in a slot, `emit_insn` takes it here.
            "break" => l!("c.breakpoint();"),

            // ------------------------------------------------------------- fallback
            m if m.starts_with("c.") && i.class == Class::Fpu => {
                l!("c.fcmp_s(0x{:02x}, {rd}, {rt});", i.funct);
            }
            _ => match i.class {
                Class::Mmi => l!("c.mmi(0x{w:08x});"),
                Class::VuMacro => {
                    if seen_native_active() {
                        // The COP2 word is known here: we extract the destination mask
                        // (bits 21..24) and the three registers
                        // (sa -> fd, rd -> fs, rt -> ft) once and for all.
                        // These values become immediates in the generated code;
                        // the runtime has nothing left to decode.
                        let dest = ((w >> 21) & 0xf) as u8;
                        match i.mnemonic {
                            // VU0 data memory and microprogram calls:
                            // no native method, we keep the fallback.
                            "vlqi" | "vsqi" | "vlqd" | "vsqd" | "vilwr" | "viswr"
                            | "vcallms" | "vcallmsr" => {
                                l!("c.vu_macro(0x{w:08x});")
                            }
                            // VNOP/VWAITQ change no VU0 state: not even
                            // a call to generate (the interpreter does nothing either).
                            "vnop" | "vwaitq" => {
                                l!("// {w:08x}: {} (no VU0 effect)", i.mnemonic)
                            }
                            _ => l!(
                                "c.vu_{}::<0x{dest:x}>({sa}, {rd}, {rt});",
                                i.mnemonic
                            ),
                        }
                    } else {
                        l!("c.vu_macro(0x{w:08x});")
                    }
                }
                _ => {
                    self.stats.unimplemented += 1;
                    *self.unimplemented.entry(i.mnemonic).or_default() += 1;
                    l!("c.unimplemented(0x{w:08x});");
                }
            },
        }
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use r5900::decode_at;

    fn names() -> Names {
        Names::from_pairs([
            (0x1000u32, "entry"),
            (0x2000, "FUN_002000"),
            (0x3000, "fn"),
            (0x4000, "FUN_004000"),
        ])
    }

    #[test]
    fn names_cover_all_functions() {
        let n = names();
        assert_eq!(n.len(), 4);
        assert_eq!(n.get(0x1000), Some("entry"));
        assert_eq!(n.get(0x3000), Some("fn_"));
    }

    #[test]
    fn sanitize_and_dedupe() {
        assert_eq!(sanitize("FUN_001000b8"), "FUN_001000b8");
        assert_eq!(sanitize("1abc"), "f_1abc");
        assert_eq!(sanitize("fn"), "fn_");
        assert_eq!(sanitize("a-b"), "a_b");

        let n = Names::from_pairs([(0x1000u32, "same"), (0x2000, "same")]);
        assert_ne!(n.get(0x1000), n.get(0x2000));
    }

    #[test]
    fn small_function_is_emitted() {
        // addiu $sp, $sp, -16 ; jr $ra ; addiu $sp, $sp, 16
        let words = [0x27bdfff0u32, 0x03e00008, 0x27bd0010];
        let insns: Vec<Insn> = words
            .iter()
            .enumerate()
            .map(|(k, w)| decode_at(*w, 0x1000 + 4 * k as u32))
            .collect();
        let f = Function {
            name: "FUN_001000".into(),
            start: 0x1000,
            end: 0x100c,
            insns,
            blocks: vec![(0, 3)],
            jumps: vec![ps2_analyze::IndirectJump {
                addr: 0x1004,
                reg: 31,
                link: false,
                resolution: Resolution::Return,
            }],
        };
        let analysis = Analysis { functions: vec![f] };
        let names = Names::from_analysis(&analysis);
        let gen = emit_crate(&analysis, &names, &Options::default());
        let text = gen.file("src/f0.rs").expect("module f0");
        assert!(text.contains("pub fn FUN_001000(c: &mut Ctx)"));
        assert!(text.contains("c.set32(29, c.u32(29).wrapping_add(0xfffffff0));"));
        assert!(text.contains("return;"));
        // The delay slot precedes the return (the block tick also contains a
        // `return`, so we target the exact line).
        let ret = text.rfind("\n                return;").unwrap();
        let restore = text.find("0x00000010)").unwrap();
        assert!(restore < ret);
    }

    /// The patch table must reproduce exactly the lines of the
    /// reference generated files, including the comments and the
    /// `else` that keeps the original behaviour.
    #[test]
    fn patches_169_emit_reference_lines() {
        let function = |name_value: &str, start_data: u32, words_value: &[u32]| {
            let insns: Vec<Insn> = words_value
                .iter()
                .enumerate()
                .map(|(k, w)| decode_at(*w, start_data + 4 * k as u32))
                .collect();
            let return_value = start_data + 4 * (words_value.len() - 2) as u32;
            Function {
                name: name_value.into(),
                start: start_data,
                end: start_data + 4 * words_value.len() as u32,
                insns,
                blocks: vec![(0, words_value.len())],
                jumps: vec![ps2_analyze::IndirectJump {
                    addr: return_value,
                    reg: 31,
                    link: false,
                    resolution: Resolution::Return,
                }],
            }
        };
        let analysis = Analysis {
            functions: vec![
                function("FUN_0011973C", 0x0011_973c, &[0x3c01_43fa, 0x03e0_0008, 0]),
                function("FUN_00176144", 0x0017_6144, &[0x3c01_4400, 0x03e0_0008, 0]),
                function(
                    "FUN_001A5974",
                    0x001a_5974,
                    &[0x3c01_3f4c, 0x3421_cccd, 0x03e0_0008, 0],
                ),
            ],
        };
        let names = Names::from_analysis(&analysis);
        let generate = emit_crate(&analysis, &names, &Options::default());
        let text = generate.file("src/f0.rs").expect("module f0");

        if active_patches() {
            assert_eq!(generate.stats.patches, 4, "4 instructions doivent etre remplacees");
            for line_value in code_patches::PATCHES[0].lines_value {
                assert!(text.contains(line_value), "missing line: {line_value}");
            }
            for line_value in code_patches::PATCHES[1].lines_value {
                assert!(text.contains(line_value), "missing line: {line_value}");
            }
            for line_value in code_patches::PATCHES[2].lines_value {
                assert!(text.contains(line_value), "missing line: {line_value}");
            }
            assert!(
                !text.contains("\n                c.set32(1, 0x3f4c0000);\n"),
                "the original emission of the first instruction must not remain"
            );
        } else {
            assert_eq!(generate.stats.patches, 0);
            assert!(text.contains("\n                c.set32(1, 0x43fa0000);\n"));
        }
    }

    /// The COP2 word is decoded at generation time: the emitted line carries the
    /// mnemonic, the constant destination mask and the three registers as
    /// immediates. The fallback is kept for the opcodes not covered.
    #[test]
    fn seen_macro_emission_specialized() {
        let word_value = |dest: u32, fd: u32, fs: u32, ft: u32, funct: u32| {
            (0x12u32 << 26)
                | ((0x10 | dest) << 21)
                | (ft << 16)
                | (fs << 11)
                | (fd << 6)
                | funct
        };
        // vadd (0x28), vmulq (0x1c), viaddi (0x32), then jr ra + delay slot.
        let words = [
            word_value(0xa, 3, 4, 5, 0x28),
            word_value(0xf, 1, 2, 3, 0x1c),
            word_value(0x5, 7, 6, 8, 0x32),
            0x03e0_0008,
            0x0000_0000,
        ];
        let insns: Vec<Insn> = words
            .iter()
            .enumerate()
            .map(|(k, w)| decode_at(*w, 0x1000 + 4 * k as u32))
            .collect();
        assert_eq!(insns[0].mnemonic, "vadd");
        assert_eq!(insns[1].mnemonic, "vmulq");
        let f = Function {
            name: "FUN_001000".into(),
            start: 0x1000,
            end: 0x1014,
            insns,
            blocks: vec![(0, 5)],
            jumps: vec![ps2_analyze::IndirectJump {
                addr: 0x100c,
                reg: 31,
                link: false,
                resolution: Resolution::Return,
            }],
        };
        let analysis = Analysis { functions: vec![f] };
        let names = Names::from_analysis(&analysis);
        let generate = emit_crate(&analysis, &names, &Options::default());
        let dispatch = generate.file("src/dispatch.rs").expect("dispatch");
        assert!(
            dispatch.contains("let i = function_index(c, pc);"),
            "cache call missing from the generated dispatch"
        );
        assert!(
            dispatch.contains("fn function_index(c: &mut Ctx, pc: u32) -> usize"),
            "cache definition missing from the generated dispatch"
        );
        assert!(
            !dispatch.contains("thread_local!") && !dispatch.contains("RefCell"),
            "the old thread_local cache must disappear"
        );
        let text = generate.file("src/f0.rs").expect("module f0");

        if seen_native_active() {
            assert!(
                text.contains("c.vu_vadd::<0xa>(3, 4, 5);"),
                "specialized vadd line missing from generated code"
            );
            assert!(
                text.contains("c.vu_vmulq::<0xf>(1, 2, 3);"),
                "specialized vmulq line missing from generated code"
            );
            assert!(
                text.contains("c.vu_viaddi::<0x5>(7, 6, 8);"),
                "specialized viaddi line missing from generated code"
            );
            assert!(!text.contains("c.vu_macro(0x"), "unexpected fallback");
        } else {
            assert!(text.contains("c.vu_macro(0x"), "fallback FFX_VU0_NATIVE=0 expected");
        }
    }
}
