//! Command line of `ps2-emit` (moved out of `main.rs` so that other programs can call it in-process).

use std::io::Write;
use std::path::{Component, Path, PathBuf};

use crate::{emit_crate, Names, Options};
use ps2_analyze::{Analysis, Seed};
use ps2_elf::Elf;

/// The whole `ps2-emit` program, usable in-process. `args` is the command line (program name first), progress
/// lines go to `log`, and a failure gives the exit status with its message.
pub fn run(args: &[String], log: &mut dyn Write) -> Result<(), (u8, String)> {
    if args.len() < 4 {
        return Err((2, "usage: ps2-emit <elf> <map.csv> <output> [--chunk N] [--package NAME]".to_string()));
    }

    let mut opts = Options::default();
    let mut i = 4;
    while i < args.len() {
        match args[i].as_str() {
            "--chunk" => {
                let Some(v) = args.get(i + 1) else {
                    return Err((2, "--chunk expects a number".to_string()));
                };
                opts.chunk = match v.parse() {
                    Ok(n) => n,
                    Err(_) => {
                        return Err((2, format!("invalid --chunk: {v}")));
                    }
                };
                i += 2;
            }
            "--package" => {
                let Some(v) = args.get(i + 1) else {
                    return Err((2, "--package expects a name".to_string()));
                };
                opts.package = v.clone();
                i += 2;
            }
            "--entry" => {
                let Some(v) = args.get(i + 1) else {
                    return Err((2, "--entry expects an address".to_string()));
                };
                let Some(a) = parse_hex(v) else {
                    return Err((2, format!("invalid --entry: {v}")));
                };
                opts.extra_entries.push(a);
                i += 2;
            }
            other => {
                return Err((2, format!("unknown option: {other}")));
            }
        }
    }

    let bytes = match std::fs::read(&args[1]) {
        Ok(b) => b,
        Err(e) => {
            return Err((1, format!("cannot read {}: {e}", args[1])));
        }
    };
    let elf = match Elf::parse(&bytes) {
        Ok(e) => e,
        Err(e) => {
            return Err((1, format!("invalid ELF: {e}")));
        }
    };
    let mut seeds = match load_seeds(Path::new(&args[2])) {
        Ok(s) => s,
        Err(e) => {
            return Err((1, format!("unreadable map {}: {e}", args[2])));
        }
    };
    let (added, mid) = add_call_targets(&elf, &mut seeds);
    let gaps = add_gap_functions(&elf, &mut seeds);
    extend_seeds(&elf, &mut seeds);
    let mut cross = add_cross_branch_targets(&elf, &seeds);
    let known = add_all_known_targets(&elf, &seeds);
    let _ = writeln!(log, "targets      : {} jump/branch targets or data pointers inside a function (outside delay slot)", known.len());
    cross.extend(known);
    let _ = writeln!(log, "branches    : {} local targets in a default block (internal entries added)", cross.len());
    let mut mid = mid;
    let hidden = add_hidden_prologues(&elf, &seeds);
    let _ = writeln!(log, "prologues   : {} hidden function starts inside a map range (internal entries)", hidden.len());
    for t in hidden {
        if !mid.contains(&t) {
            mid.push(t);
        }
    }
    for t in cross {
        if !mid.contains(&t) {
            mid.push(t);
        }
    }
    for a in &mid {
        if !opts.extra_entries.contains(a) {
            opts.extra_entries.push(*a);
        }
    }

    let outdir = PathBuf::from(&args[3]);
    if let Err(e) = std::fs::create_dir_all(&outdir) {
        return Err((1, format!("cannot create {}: {e}", outdir.display())));
    }
    let outdir_abs = match outdir.canonicalize() {
        Ok(p) => p,
        Err(e) => {
            return Err((1, format!("invalid path {}: {e}", outdir.display())));
        }
    };
    // Paths resolved at run time (not at compile time): the project can be moved.
    // Priority: variable PS2RECOMP_CRATES, otherwise search for `crates/ps2-rt` going up
    // from the current folder, otherwise CARGO_MANIFEST_DIR (fallback).
    let crates_dir = resolve_crates_dir();
    opts.rt_dep = display_relative(&outdir_abs, &crates_dir.join("ps2-rt"));
    opts.elf_dep = display_relative(&outdir_abs, &crates_dir.join("ps2-elf"));
    if let Some(workspace) = crates_dir.parent().and_then(Path::parent) {
        let linker = workspace.join("toolchain/zig-cc");
        if linker.exists() {
            opts.linker = display_relative(&outdir_abs, &linker);
        }
    }

    let _ = writeln!(log, "ELF         : {} ({:?})", args[1], elf.endian);
    let _ = writeln!(log, "functions   : {} (+{added} jal targets outside map, +{gaps} gaps, +{} internal entries)", seeds.len(), mid.len());
    let _ = writeln!(log, "generation  : {} ...", outdir.display());

    let analysis = Analysis::run(&elf, &seeds);
    let names = Names::from_analysis(&analysis);
    let generated = emit_crate(&analysis, &names, &opts);
    let stats = generated.stats;

    for file in &generated.files {
        let path = outdir_abs.join(&file.path);
        if let Some(parent) = path.parent() {
            if let Err(e) = std::fs::create_dir_all(parent) {
                return Err((1, format!("cannot create {}: {e}", parent.display())));
            }
        }
        if let Err(e) = std::fs::write(&path, &file.text) {
            return Err((1, format!("cannot write {}: {e}", path.display())));
        }
    }

    let _ = writeln!(log, "modules     : {}", stats.modules);
    let _ = writeln!(log, "blocks       : {}", stats.blocks);
    let _ = writeln!(log, "instructions: {}", stats.instructions);
    let _ = writeln!(log, "resolved calls     : {}", stats.calls);
    let _ = writeln!(log, "unresolved calls   : {}", stats.unresolved_calls);
    let _ = writeln!(log, "tail calls         : {}", stats.tail_jumps);
    let _ = writeln!(log, "patches 16:9    : {}", stats.patches);
    let _ = writeln!(log, "non traduites      : {}", stats.unimplemented);
    for (m, n) in stats.unimplemented_mnemonics.iter().take(12) {
        let _ = writeln!(log, "  {n:6}  {m}");
    }
    let _ = writeln!(log, "crate       : {}", opts.package);
    let _ = writeln!(
        log,
        "dependances : ps2-rt = {}\n              ps2-elf = {}",
        opts.rt_dep, opts.elf_dep
    );
    Ok(())
}

fn load_seeds(path: &Path) -> std::io::Result<Vec<Seed>> {
    let text = std::fs::read_to_string(path)?;
    let mut seeds = Vec::new();
    for line in text.lines().skip(1) {
        let mut cols = line.split(',');
        let (Some(name), Some(start), Some(end)) = (cols.next(), cols.next(), cols.next()) else {
            continue;
        };
        let (Some(start), Some(end)) = (parse_hex(start), parse_hex(end)) else {
            continue;
        };
        seeds.push(Seed {
            name: name.to_string(),
            start,
            end,
        });
    }
    seeds.sort_unstable_by_key(|s| s.start);
    Ok(seeds)
}

/// Extends a function up to the start of the next one when its flow can
/// still continue after `end` (no final unconditional jump). Ghidra
/// sometimes cuts a function just before an instruction it did not
/// attach (typically after `ei`), which left orphan code ranges and made
/// the dispatch fall on an unknown address.
fn extend_seeds(elf: &Elf, seeds: &mut [Seed]) {
    if seeds.is_empty() {
        return;
    }
    let last = seeds.len() - 1;
    for i in 0..last {
        let next = seeds[i + 1].start;
        let end = seeds[i].end;
        if end < next && !ends_unconditionally(elf, end) {
            seeds[i].end = next;
        }
    }
}

/// Adds as functions the targets of `jal` that the Ghidra map does not
/// cover (Ghidra leaves holes: small `jr ra` stubs, functions never
/// analysed). Without this, the call falls on `UNIMP call` at run time
/// (e.g. 0x001254e0 / 0x00125dc8 at FFX boot). The new function runs
/// up to the start of the next function. Targets located inside a known
/// function are returned so that they are declared as `--entry`.
fn add_call_targets(elf: &Elf, seeds: &mut Vec<Seed>) -> (usize, Vec<u32>) {
    let ranges = elf.executable_ranges();
    let in_exec = |a: u32| ranges.iter().any(|&(lo, hi)| a >= lo && a < hi);
    let mut targets = std::collections::BTreeSet::new();
    for &(lo, hi) in &ranges {
        let mut pc = lo & !3;
        while pc + 4 <= hi {
            if let Some(w) = elf.read_u32(pc) {
                if w >> 26 == 0x03 {
                    let t = ((pc.wrapping_add(4)) & 0xf000_0000) | ((w & 0x03ff_ffff) << 2);
                    if in_exec(t) {
                        targets.insert(t);
                    }
                }
            }
            pc += 4;
        }
    }
    let starts: Vec<u32> = seeds.iter().map(|s| s.start).collect();
    let mut new = Vec::new();
    let mut mid = Vec::new();
    for t in targets {
        let i = starts.partition_point(|&s| s <= t);
        if i > 0 && starts[i - 1] == t {
            continue;
        }
        if i > 0 && t < seeds[i - 1].end {
            mid.push(t);
        } else {
            new.push(t);
        }
    }
    let added = new.len();
    for t in new {
        seeds.push(Seed {
            name: format!("FUN_{t:08x}"),
            start: t,
            end: t,
        });
    }
    seeds.sort_unstable_by_key(|s| s.start);
    // End of the added functions: start of the next one (or end of the
    // executable range for the last one).
    for i in 0..seeds.len() {
        if seeds[i].end == seeds[i].start {
            let next = seeds.get(i + 1).map(|s| s.start);
            let lim = ranges
                .iter()
                .find(|&&(lo, hi)| seeds[i].start >= lo && seeds[i].start < hi)
                .map(|&(_, hi)| hi)
                .unwrap_or(seeds[i].start + 8);
            seeds[i].end = next.map_or(lim, |n| n.min(lim));
        }
    }
    (added, mid)
}

/// Orphan code between two functions of the map: if the previous
/// function ends with an unconditional jump, the first non-zero word of
/// the hole is the start of a function reached by pointer (`jalr`), invisible
/// to `add_call_targets` (e.g. 0x00255a08). It is added up to the next
/// function.
fn add_gap_functions(elf: &Elf, seeds: &mut Vec<Seed>) -> usize {
    let ranges = elf.executable_ranges();
    let mut new = Vec::new();
    for i in 0..seeds.len() {
        let end = seeds[i].end;
        let next = seeds.get(i + 1).map(|s| s.start).or_else(|| {
            ranges
                .iter()
                .find(|&&(lo, hi)| end >= lo && end < hi)
                .map(|&(_, hi)| hi)
        });
        let Some(next) = next else { continue };
        if end >= next || !ends_unconditionally(elf, end) {
            continue;
        }
        let mut a = end;
        while a < next && elf.read_u32(a) == Some(0) {
            a += 4;
        }
        if a + 4 <= next && elf.read_u32(a).is_some() {
            split_gap(elf, a, next, &mut new);
        }
    }
    let n = new.len();
    seeds.extend(new);
    seeds.sort_unstable_by_key(|s| s.start);
    n
}

/// Splits a hole [start, end) into functions: a hole often contains
/// several small functions reached by pointer (state tables, e.g.
/// 0x002086a8, 0x00126d18). We cut after each `jr ra` + delay slot if
/// no branch of the current function aims beyond it (otherwise it is an
/// internal early return), skipping the `nop` padding.
fn split_gap(elf: &Elf, start: u32, end: u32, out: &mut Vec<Seed>) {
    let mut cur = start;
    let mut max_target = 0u32;
    let mut p = start;
    while p + 4 <= end {
        let Some(w) = elf.read_u32(p) else { break };
        if let Some(t) = branch_target(p, w) {
            if t >= cur && t < end {
                max_target = max_target.max(t);
            }
        }
        if w == 0x03e0_0008 && p + 8 <= end && max_target < p + 8 {
            // End of function: jr ra + delay slot.
            let mut q = p + 8;
            while q < end && elf.read_u32(q) == Some(0) {
                q += 4;
            }
            if q + 4 <= end {
                out.push(Seed { name: format!("FUN_{cur:08x}"), start: cur, end: q });
                cur = q;
                max_target = 0;
                p = q;
                continue;
            } else {
                break;
            }
        }
        p += 4;
    }
    if cur + 4 <= end {
        out.push(Seed { name: format!("FUN_{cur:08x}"), start: cur, end });
    }
}

/// Target of a conditional branch or of a `j` (None otherwise).
fn branch_target(pc: u32, w: u32) -> Option<u32> {
    let op = w >> 26;
    let rel = || pc.wrapping_add(4).wrapping_add(((w & 0xffff) as i16 as i32 as u32) << 2);
    match op {
        0x04..=0x07 | 0x14..=0x17 => Some(rel()),
        0x01 => {
            let rt = (w >> 16) & 0x1f;
            matches!(rt, 0x00..=0x03 | 0x10..=0x13).then(rel)
        }
        0x11 | 0x12 if (w >> 21) & 0x1f == 0x08 => Some(rel()),
        0x02 => Some((pc & 0xf000_0000) | ((w & 0x03ff_ffff) << 2)),
        _ => None,
    }
}

fn ends_unconditionally(elf: &Elf, end: u32) -> bool {
    let word_at = |a: u32| elf.read_u32(a);
    let is_jump = |w: u32| {
        let op = w >> 26;
        op == 0x02 // j
            || (op == 0x00 && (w & 0x3f) == 0x08) // jr
            || (op == 0x10 && (w & 0x3f) == 0x18) // eret
    };
    if let Some(w) = word_at(end.wrapping_sub(4)) {
        if is_jump(w) {
            return true;
        }
    }
    // The last word is often the delay slot of a jump: look before it.
    if let Some(a) = end.checked_sub(8) {
        if let Some(w) = word_at(a) {
            if is_jump(w) {
                return true;
            }
        }
    }
    false
}

fn parse_hex(s: &str) -> Option<u32> {
    let s = s.trim();
    let s = s
        .strip_prefix("0x")
        .or_else(|| s.strip_prefix("0X"))
        .unwrap_or(s);
    u32::from_str_radix(s, 16).ok()
}

/// Path from `from` to `to`, both being absolute.
fn display_relative(from: &Path, to: &Path) -> String {
    let a: Vec<Component> = from.components().collect();
    let b: Vec<Component> = to.components().collect();
    let mut common = 0;
    while common < a.len() && common < b.len() && a[common] == b[common] {
        common += 1;
    }
    let mut out = PathBuf::new();
    for _ in common..a.len() {
        out.push("..");
    }
    for c in &b[common..] {
        out.push(c.as_os_str());
    }
    out.to_string_lossy().into_owned()
}

/// `crates/` folder containing ps2-rt and ps2-elf, resolved at run time.
fn resolve_crates_dir() -> PathBuf {
    if let Ok(p) = std::env::var("PS2RECOMP_CRATES") {
        return PathBuf::from(p);
    }
    if let Ok(cwd) = std::env::current_dir() {
        for dir in cwd.ancestors() {
            let cand = dir.join("ps2recomp-rs/crates");
            if cand.join("ps2-rt").is_dir() {
                return cand;
            }
            let cand = dir.join("crates");
            if cand.join("ps2-rt").is_dir() {
                return cand;
            }
        }
    }
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("crate parent")
        .to_path_buf()
}

/// Local branches (beq/bne/blez/bgtz, likely variants, REGIMM, bc1x, j)
/// whose target falls inside ANOTHER function of the map (not at
/// its start): the case of the `default` blocks that Ghidra detaches from a switch.
/// These targets become internal entries: the emitted code leaves the
/// current function through the dispatch (`c.jump`) and the target function has
/// an arm for this address, instead of "not implemented".
fn add_cross_branch_targets(elf: &Elf, seeds: &[Seed]) -> Vec<u32> {
    let starts: Vec<u32> = seeds.iter().map(|s| s.start).collect();
    let owner = |a: u32| -> Option<usize> {
        let i = starts.partition_point(|&s| s <= a);
        if i > 0 && a < seeds[i - 1].end { Some(i - 1) } else { None }
    };
    let mut out = std::collections::BTreeSet::new();
    for (k, sd) in seeds.iter().enumerate() {
        let mut pc = sd.start & !3;
        while pc + 4 <= sd.end {
            if let Some(w) = elf.read_u32(pc) {
                let op = w >> 26;
                let rs = (w >> 21) & 31;
                let rt = (w >> 16) & 31;
                let rel = pc.wrapping_add(4).wrapping_add(((w & 0xffff) as i16 as i32 as u32) << 2);
                let t = match op {
                    0x04..=0x07 | 0x14..=0x17 => Some(rel),
                    0x01 if matches!(rt, 0x00..=0x03) => Some(rel),
                    0x11 if rs == 0x08 => Some(rel),
                    0x02 => Some((pc.wrapping_add(4) & 0xf000_0000) | ((w & 0x03ff_ffff) << 2)),
                    _ => None,
                };
                if let Some(t) = t {
                    if t < sd.start || t >= sd.end {
                        if let Some(j) = owner(t) {
                            // Only the `default` blocks detached by Ghidra: adding these
                            // entries everywhere breaks other flows (regression frame 111).
                            if j != k && seeds[j].start != t && seeds[j].name.starts_with("default") {
                                out.insert(t);
                            }
                        }
                    }
                }
            }
            pc += 4;
        }
    }
    out.into_iter().collect()
}

/// Function starts hidden inside a range of the map: after a
/// `j`/`jr` and its delay (plus any `nop` padding), a prologue
/// `addiu sp, sp, -N` (e.g. 0x0026d0b8, reached by pointer, that Ghidra
/// merged with the stub 0x0026d0a0). Added as internal entries so that
/// the dispatch can enter there.
fn add_hidden_prologues(elf: &Elf, seeds: &[Seed]) -> Vec<u32> {
    let mut out = Vec::new();
    for sd in seeds {
        let mut a = sd.start + 4;
        while a + 8 < sd.end {
            let w = elf.read_u32(a).unwrap_or(0);
            if w >> 26 == 0x02 || (w & 0xfc1f_ffff) == 0x0000_0008 {
                let mut b = a + 8;
                while b < sd.end && elf.read_u32(b) == Some(0) {
                    b += 4;
                }
                if b < sd.end {
                    let p = elf.read_u32(b).unwrap_or(0);
                    if p >> 16 == 0x27bd && p & 0x8000 != 0 {
                        out.push(b);
                    }
                }
            }
            a += 4;
        }
    }
    out.sort_unstable();
    out.dedup();
    out
}

/// True if `w` is a jump or a branch (its next word is a delay).
fn is_branch_word(w: u32) -> bool {
    let op = w >> 26;
    let rs = (w >> 21) & 31;
    let rt = (w >> 16) & 31;
    matches!(op, 0x02..=0x07 | 0x14..=0x17)
        || (op == 0x01 && matches!(rt, 0x00..=0x03 | 0x10..=0x13))
        || (op == 0x11 && rs == 0x08)
        || (op == 0x00 && matches!(w & 0x3f, 0x08 | 0x09))
}

/// All the known targets of the binary: branch and `j`/`jal` targets of
/// the whole .text segment, and data words (.data, .rodata, ...) that
/// point into .text (pointer tables, vtables, jump tables). A target
/// located inside a function of the map (not at its start) becomes an
/// internal entry, unless it is a branch delay (entering there would cut the
/// branch/delay pair). Ghidra cuts some functions badly; so every known target is emitted.
fn add_all_known_targets(elf: &Elf, seeds: &[Seed]) -> Vec<u32> {
    let text: Vec<(u32, u32)> = elf
        .executable_sections()
        .filter(|s| s.name == ".text")
        .map(|s| (s.addr, s.addr + s.size))
        .collect();
    let in_text = |a: u32| a & 3 == 0 && text.iter().any(|&(lo, hi)| a >= lo && a < hi);
    let mut targets = std::collections::BTreeSet::new();
    for &(lo, hi) in &text {
        let mut pc = lo;
        while pc + 4 <= hi {
            let w = elf.read_u32(pc).unwrap_or(0);
            let op = w >> 26;
            let rs = (w >> 21) & 31;
            let rt = (w >> 16) & 31;
            let rel = pc.wrapping_add(4).wrapping_add(((w & 0xffff) as i16 as i32 as u32) << 2);
            let t = match op {
                0x04..=0x07 | 0x14..=0x17 => Some(rel),
                0x01 if matches!(rt, 0x00..=0x03 | 0x10..=0x13) => Some(rel),
                0x11 if rs == 0x08 => Some(rel),
                0x02 | 0x03 => Some((pc.wrapping_add(4) & 0xf000_0000) | ((w & 0x03ff_ffff) << 2)),
                _ => None,
            };
            if let Some(t) = t {
                if in_text(t) {
                    targets.insert(t);
                }
            }
            pc += 4;
        }
    }
    for s in elf.sections.iter().filter(|s| s.is_loaded() && !s.is_executable()) {
        let mut k = 0usize;
        while k + 4 <= s.data.len() {
            let v = u32::from_le_bytes([s.data[k], s.data[k + 1], s.data[k + 2], s.data[k + 3]]);
            if in_text(v) {
                targets.insert(v);
            }
            k += 4;
        }
    }
    let starts: Vec<u32> = seeds.iter().map(|s| s.start).collect();
    let mut out = Vec::new();
    for t in targets {
        let i = starts.partition_point(|&s| s <= t);
        if i == 0 || t >= seeds[i - 1].end || seeds[i - 1].start == t {
            continue;
        }
        if is_branch_word(elf.read_u32(t.wrapping_sub(4)).unwrap_or(0)) {
            continue;
        }
        out.push(t);
    }
    out
}
