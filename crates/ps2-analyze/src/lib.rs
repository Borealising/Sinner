//! Static analysis of a PlayStation 2 executable.
//!
//! For each known function, the crate builds a graph of basic blocks
//! and resolves indirect jumps (`jr`) by propagating constants through
//! the setup code. The main target is the jump-table pattern
//! produced by MIPS compilers:
//!
//! ```text
//! sltiu $at, $a0, N
//! beq   $at, $zero, defaut
//! sll   $at, $a0, 2
//! lui   $v1, %hi(table)
//! addu  $v1, $v1, $at
//! lw    $v1, %lo(table)($v1)
//! jr    $v1
//! ```
//!
//! The addresses read are checked against the executable ranges of the ELF:
//! an entry that does not fall in code is never accepted as a target.

use ps2_elf::Elf;
use r5900::{decode_at, Fmt, Flow, Insn};

/// Function boundary coming from an external map (e.g. Ghidra export).
#[derive(Debug, Clone)]
pub struct Seed {
    pub name: String,
    pub start: u32,
    pub end: u32,
}

/// Abstract value of a general register during propagation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Val {
    Unknown,
    Const(u32),
    /// Index register already shifted (`sll at, a0, 2`).
    Index { reg: u8, shift: u8 },
    /// Base address + index: `lui` then `addu base, base, index`.
    Sym {
        base: u32,
        index: u8,
        shift: u8,
    },
    /// Word loaded from an indexed table: `lw v, off(base + index)`.
    Table {
        base: u32,
        index: u8,
        shift: u8,
        addend: u32,
    },
}

/// Resolved jump table.
#[derive(Debug, Clone)]
pub struct TableJump {
    /// Address of the first entry.
    pub base: u32,
    /// Number of entries read.
    pub count: u32,
    /// Offset between two entries (1 << shift bytes).
    pub shift: u8,
    /// GPR register used as the index into the table.
    pub index: u8,
    /// Value added to each entry (tables of relative offsets).
    pub addend: u32,
    /// True if the number of entries comes from a `sltiu` and not from a heuristic.
    pub bounded: bool,
    /// Raw values read from the table.
    pub entries: Vec<u32>,
    /// Executable targets, sorted and de-duplicated.
    pub targets: Vec<u32>,
}

#[derive(Debug, Clone)]
pub enum Resolution {
    /// `jr $ra`
    Return,
    /// Address computed entirely from constants.
    Constant(u32),
    Table(TableJump),
    Unresolved(&'static str),
}

#[derive(Debug, Clone)]
pub struct IndirectJump {
    pub addr: u32,
    pub reg: u8,
    /// `true` for `jalr` (call), `false` for `jr` (jump).
    pub link: bool,
    pub resolution: Resolution,
}

#[derive(Debug, Clone)]
pub struct Function {
    pub name: String,
    pub start: u32,
    pub end: u32,
    pub insns: Vec<Insn>,
    /// Basic blocks as ranges [start, end) in `insns`.
    pub blocks: Vec<(usize, usize)>,
    pub jumps: Vec<IndirectJump>,
}

#[derive(Debug, Default, Clone, Copy)]
pub struct Stats {
    pub functions: usize,
    pub blocks: usize,
    pub insns: usize,
    pub direct_calls: usize,
    pub returns: usize,
    pub constant_jumps: usize,
    pub tables: usize,
    pub bounded_tables: usize,
    pub table_entries: usize,
    pub table_targets: usize,
    /// `jr` whose target could not be determined.
    pub unresolved_jumps: usize,
    /// `jalr` (indirect calls) in total.
    pub indirect_calls: usize,
    /// `jalr` resolved (constant or table target).
    pub resolved_calls: usize,
    /// `jalr` dynamic (function pointers).
    pub unresolved_calls: usize,
}

#[derive(Debug, Clone)]
pub struct Analysis {
    pub functions: Vec<Function>,
}

impl Analysis {
    /// Analyses all the seeds given. The functions must not
    /// overlap (the case for a map coming from a disassembler).
    pub fn run(elf: &Elf, seeds: &[Seed]) -> Self {
        let mut functions = Vec::with_capacity(seeds.len());
        for seed in seeds {
            functions.push(build_function(elf, seed));
        }
        Analysis { functions }
    }

    pub fn stats(&self) -> Stats {
        let mut s = Stats::default();
        s.functions = self.functions.len();
        for f in &self.functions {
            s.blocks += f.blocks.len();
            s.insns += f.insns.len();
            s.direct_calls += f
                .insns
                .iter()
                .filter(|i| matches!(i.flow, Flow::Jump { link: true }))
                .count();
            for j in &f.jumps {
                if j.link {
                    s.indirect_calls += 1;
                }
                match &j.resolution {
                    Resolution::Return => s.returns += 1,
                    Resolution::Constant(_) => {
                        s.constant_jumps += 1;
                        if j.link {
                            s.resolved_calls += 1;
                        }
                    }
                    Resolution::Table(t) => {
                        s.tables += 1;
                        if t.bounded {
                            s.bounded_tables += 1;
                        }
                        s.table_entries += t.entries.len();
                        s.table_targets += t.targets.len();
                        if j.link {
                            s.resolved_calls += 1;
                        }
                    }
                    Resolution::Unresolved(_) => {
                        if j.link {
                            s.unresolved_calls += 1;
                        } else {
                            s.unresolved_jumps += 1;
                        }
                    }
                }
            }
        }
        s
    }

    /// All the table targets, to start a recursive discovery.
    pub fn table_targets(&self) -> Vec<u32> {
        let mut v: Vec<u32> = self
            .functions
            .iter()
            .flat_map(|f| f.jumps.iter())
            .filter_map(|j| match &j.resolution {
                Resolution::Table(t) => Some(t.targets.iter().copied()),
                _ => None,
            })
            .flatten()
            .collect();
        v.sort_unstable();
        v.dedup();
        v
    }
}

fn build_function(elf: &Elf, seed: &Seed) -> Function {
    let mut insns: Vec<Insn> = Vec::new();
    let mut blocks: Vec<(usize, usize)> = Vec::new();
    let mut a = seed.start;
    let end = seed.end;

    while a + 4 <= end {
        let bstart = insns.len();
        loop {
            let Some(word) = elf.read_u32(a) else { break };
            let insn = decode_at(word, a);
            insns.push(insn);

            if insn.has_delay_slot() {
                let daddr = a + 4;
                if let Some(w) = elf.read_u32(daddr) {
                    insns.push(decode_at(w, daddr));
                }
                a = daddr + 4;
                break;
            }

            a += 4;
            if insn.ends_block() {
                break;
            }
            if a + 4 > end {
                break;
            }
        }
        blocks.push((bstart, insns.len()));
        if a + 4 > end {
            break;
        }
    }

    let mut jumps = Vec::new();
    for &(bs, be) in &blocks {
        for k in bs..be {
            let insn = insns[k];
            let link = match insn.flow {
                // `jr $ra` is recognised at decoding time.
                Flow::Return => {
                    jumps.push(IndirectJump {
                        addr: insn.addr,
                        reg: insn.rs,
                        link: false,
                        resolution: Resolution::Return,
                    });
                    continue;
                }
                Flow::Indirect { link } => link,
                _ => continue,
            };
            let resolution = resolve(elf, &insns, bs, k);
            jumps.push(IndirectJump {
                addr: insn.addr,
                reg: insn.rs,
                link,
                resolution,
            });
        }
    }

    Function {
        name: seed.name.clone(),
        start: seed.start,
        end: seed.end,
        insns,
        blocks,
        jumps,
    }
}

/// Resolves the target of a `jr` at index `jr` of `insns`.
fn resolve(elf: &Elf, insns: &[Insn], block_start: usize, jr: usize) -> Resolution {
    let target = insns[jr].rs as usize;

    // First the current block (normal case), then a wider window that
    // crosses the previous blocks when the setup is cut by a
    // branch (limited to 32 instructions to avoid false positives).
    let mut starts = [usize::MAX; 2];
    starts[0] = block_start;
    starts[1] = jr.saturating_sub(32);

    for &from in &starts {
        if from > jr || (from == starts[1] && from == starts[0]) {
            continue;
        }
        let mut regs = [Val::Unknown; 32];
        regs[0] = Val::Const(0);

        // Linear propagation. A call destroys the caller-saved registers:
        // without this, a dead value (often `v0`) would be propagated across
        // the function return and would corrupt the table address.
        let mut i = from;
        while i < jr {
            step(&mut regs, &insns[i], elf);
            if is_call(&insns[i]) {
                // The delay slot belongs to the caller.
                i += 1;
                if i < jr {
                    step(&mut regs, &insns[i], elf);
                }
                clobber_caller_saved(&mut regs);
            }
            i += 1;
        }
        match regs[target] {
            // A constant target is accepted only if it points to code.
            Val::Const(v) if is_code_target(elf, v) => return Resolution::Constant(v),
            Val::Table {
                base,
                index,
                shift,
                addend,
            } => return resolve_table(elf, insns, jr, base, index, shift, addend),
            _ => {}
        }
    }

    Resolution::Unresolved("register not constant")
}

fn resolve_table(
    elf: &Elf,
    insns: &[Insn],
    jr: usize,
    base: u32,
    index: u8,
    shift: u8,
    addend: u32,
) -> Resolution {
    let bound = find_bound(insns, jr, index);
    let shift = shift.min(3);
    let stride = 1u32 << shift;

    let limit = match bound {
        Some(n) => n.min(4096),
        None => 256,
    };

    let mut entries = Vec::new();
    let mut targets = Vec::new();
    let mut executable = 0usize;
    let mut invalid_nonzero = 0usize;

    for k in 0..limit {
        let addr = base.wrapping_add(k.wrapping_mul(stride));
        let Some(raw) = elf.read_u32(addr) else { break };
        entries.push(raw);
        let target = raw.wrapping_add(addend);
        if is_code_target(elf, target) {
            targets.push(target);
            executable += 1;
        } else if raw != 0 {
            invalid_nonzero += 1;
            // Without a bound (no `sltiu`), the first doubtful entry is enough
            // to stop: we have no idea of the real size.
            if bound.is_none() {
                break;
            }
        }
    }

    if entries.is_empty() {
        return Resolution::Unresolved("table illisible");
    }
    if bound.is_none() && executable < 2 {
        return Resolution::Unresolved("no bound");
    }
    if invalid_nonzero > 0 {
        return Resolution::Unresolved("entry not executable");
    }

    targets.sort_unstable();
    targets.dedup();

    if targets.is_empty() {
        return Resolution::Unresolved("no executable target");
    }

    Resolution::Table(TableJump {
        base,
        count: entries.len() as u32,
        shift,
        index,
        addend,
        bounded: bound.is_some(),
        entries,
        targets,
    })
}

/// Looks for the bound `sltiu $at, index, N` that protects the table.
fn find_bound(insns: &[Insn], jr: usize, index: u8) -> Option<u32> {
    let start = jr.saturating_sub(48);
    for i in (start..jr).rev() {
        let insn = &insns[i];
        // SLTIU: opcode 0x0B, format RtRsImm.
        if insn.opcode == 0x0b && insn.rs == index {
            let n = (insn.imm as u32) & 0xffff;
            if n > 0 && n <= 4096 {
                return Some(n);
            }
        }
    }
    None
}

/// A target must fall in a section really loaded and executable,
/// be aligned on 4 bytes and decode as a valid instruction.
fn is_code_target(elf: &Elf, addr: u32) -> bool {
    if addr & 3 != 0 {
        return false;
    }
    let loaded_code = elf
        .sections
        .iter()
        .any(|s| s.is_loaded() && s.is_executable() && s.contains(addr));
    if !loaded_code {
        return false;
    }
    match elf.read_u32(addr) {
        Some(word) => decode_at(word, addr).is_valid(),
        None => false,
    }
}

/// One step of abstract propagation.
fn step(regs: &mut [Val; 32], insn: &Insn, elf: &Elf) {
    let rs = insn.rs as usize;
    let rt = insn.rt as usize;
    let rd = insn.rd as usize;

    match insn.mnemonic {
        "lui" => {
            let upper = ((insn.imm as u32) & 0xffff) << 16;
            set(regs, rt, Val::Const(upper));
        }
        "addiu" | "daddiu" => {
            set(regs, rt, add_imm(regs[rs], insn.imm));
        }
        "ori" => {
            let v = match regs[rs] {
                Val::Const(c) => Val::Const(c | ((insn.imm as u32) & 0xffff)),
                _ => Val::Unknown,
            };
            set(regs, rt, v);
        }
        "addu" | "daddu" | "add" | "dadd" => {
            set(regs, rd, add_val(regs[rs], regs[rt]));
        }
        "sll" | "dsll" => {
            let sa = insn.sa;
            let v = match regs[rt] {
                Val::Const(c) => Val::Const(c << (sa as u32)),
                Val::Index { reg, shift } => Val::Index {
                    reg,
                    shift: shift.saturating_add(sa),
                },
                // `sll at, index, 2`: indexing is assumed only for the
                // shifts used by tables (2 or 3 bytes per entry).
                Val::Unknown if (2..=3).contains(&sa) => Val::Index {
                    reg: insn.rt,
                    shift: sa,
                },
                _ => Val::Unknown,
            };
            set(regs, rd, v);
        }
        "lw" | "ld" | "lwu" => {
            let v = match regs[rs] {
                Val::Const(c) => {
                    let addr = c.wrapping_add(insn.imm as u32);
                    match elf.read_u32(addr) {
                        Some(w) => Val::Const(w),
                        None => Val::Unknown,
                    }
                }
                Val::Sym {
                    base,
                    index,
                    shift,
                } => Val::Table {
                    base: base.wrapping_add(insn.imm as u32),
                    index,
                    shift,
                    addend: 0,
                },
                _ => Val::Unknown,
            };
            set(regs, rt, v);
        }
        _ => {
            if let Some(dest) = dest_reg(insn) {
                set(regs, dest, Val::Unknown);
            }
        }
    }
}

fn set(regs: &mut [Val; 32], r: usize, v: Val) {
    if r != 0 {
        regs[r] = v;
    }
}

fn is_call(insn: &Insn) -> bool {
    matches!(
        insn.flow,
        Flow::Jump { link: true } | Flow::Indirect { link: true }
    )
}

/// MIPS calling convention: $at, $v0-$v1, $a0-$a3, $t0-$t9 and $ra are
/// caller-saved. The registers $s0-$s7, $gp, $sp and $fp are preserved.
fn clobber_caller_saved(regs: &mut [Val; 32]) {
    for r in [1usize, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 24, 25, 31] {
        regs[r] = Val::Unknown;
    }
}

fn add_val(a: Val, b: Val) -> Val {
    use Val::*;
    match (a, b) {
        (Const(x), Const(y)) => Const(x.wrapping_add(y)),
        (Const(x), Index { reg, shift }) | (Index { reg, shift }, Const(x)) => {
            Sym {
                base: x,
                index: reg,
                shift,
            }
        }
        (Sym { base, index, shift }, Const(x)) | (Const(x), Sym { base, index, shift }) => {
            Sym {
                base: base.wrapping_add(x),
                index,
                shift,
            }
        }
        (
            Table {
                base,
                index,
                shift,
                addend,
            },
            Const(x),
        )
        | (
            Const(x),
            Table {
                base,
                index,
                shift,
                addend,
            },
        ) => Table {
            base,
            index,
            shift,
            addend: addend.wrapping_add(x),
        },
        _ => Unknown,
    }
}

fn add_imm(v: Val, imm: i32) -> Val {
    use Val::*;
    let delta = imm as u32;
    match v {
        Const(c) => Const(c.wrapping_add(delta)),
        Index { reg, shift } => Sym {
            base: delta,
            index: reg,
            shift,
        },
        Sym {
            base,
            index,
            shift,
        } => Sym {
            base: base.wrapping_add(delta),
            index,
            shift,
        },
        Table {
            base,
            index,
            shift,
            addend,
        } => Table {
            base,
            index,
            shift,
            addend: addend.wrapping_add(delta),
        },
        Unknown => Unknown,
    }
}

/// General register written by an instruction, if it writes one.
fn dest_reg(i: &Insn) -> Option<usize> {
    match i.fmt {
        Fmt::RdRsRt | Fmt::RdRtSa | Fmt::RdRtRs | Fmt::RdRs | Fmt::Rd => Some(i.rd as usize),
        Fmt::RtRsImm | Fmt::RtImm | Fmt::RtRd | Fmt::RtFd | Fmt::RtVi | Fmt::C0 => {
            Some(i.rt as usize)
        }
        Fmt::Mem => match i.opcode {
            // Loads (including LQ); the stores do not modify any GPR.
            0x1e | 0x20..=0x27 | 0x30..=0x37 => Some(i.rt as usize),
            _ => None,
        },
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn constant_folding_basics() {
        let mut regs = [Val::Unknown; 32];
        regs[0] = Val::Const(0);
        // lui a0, 0x0058
        step(&mut regs, &r5900::decode(0x3c04_0058), &empty_elf());
        assert_eq!(regs[4], Val::Const(0x0058_0000));
        // addiu a0, a0, 0x1234
        step(&mut regs, &r5900::decode(0x2484_1234), &empty_elf());
        assert_eq!(regs[4], Val::Const(0x0058_1234));
    }

    #[test]
    fn table_address_is_symbolic() {
        let mut regs = [Val::Unknown; 32];
        regs[0] = Val::Const(0);
        // lui v1, 0x0058
        step(&mut regs, &r5900::decode(0x3c03_0058), &empty_elf());
        // sll at, a0, 2
        step(&mut regs, &r5900::decode(0x0004_0880), &empty_elf());
        assert_eq!(regs[1], Val::Index { reg: 4, shift: 2 });
        // addu v1, v1, at
        step(&mut regs, &r5900::decode(0x0061_1821), &empty_elf());
        assert_eq!(
            regs[3],
            Val::Sym {
                base: 0x0058_0000,
                index: 4,
                shift: 2
            }
        );
        // lw v1, 0x1234(v1)
        step(&mut regs, &r5900::decode(0x8c63_1234), &empty_elf());
        assert_eq!(
            regs[3],
            Val::Table {
                base: 0x0058_1234,
                index: 4,
                shift: 2,
                addend: 0
            }
        );
    }

    fn empty_elf() -> Elf<'static> {
        Elf {
            endian: ps2_elf::Endian::Little,
            entry: 0,
            sections: Vec::new(),
            segments: Vec::new(),
        }
    }
}
