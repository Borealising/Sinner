//! Decoder for the PlayStation 2 Emotion Engine (MIPS R5900).
//!
//! The decoder is endian-agnostic: it takes an already-fetched 32-bit word and
//! separates the three concerns a recompiler needs:
//!
//! * the encoding fields (`rs`, `rt`, `rd`, `sa`, `imm`, `funct`),
//! * the semantic class (`Core`, `Mmi`, `Fpu`, `VuMacro`, `Cop0`, `Lq`, `Sq`),
//! * the control-flow effect (`Flow`), which is what function discovery uses.
//!
//! MMI/SPECIAL2 encodings follow the R5900 manual as mirrored by
//! `ps2recomp/include/ps2recomp/instructions.h` (group selector in `funct`,
//! sub-operation in `sa`).

use std::fmt;

pub const NUM_GPR: usize = 32;

/// Named general register, for disassembly.
pub const GPR_NAMES: [&str; 32] = [
    "zero", "at", "v0", "v1", "a0", "a1", "a2", "a3", "t0", "t1", "t2", "t3", "t4", "t5", "t6",
    "t7", "s0", "s1", "s2", "s3", "s4", "s5", "s6", "s7", "t8", "t9", "k0", "k1", "gp", "sp", "fp",
    "ra",
];

/// Named float register (single-precision FPU only on the R5900).
pub const FPR_NAMES: [&str; 32] = [
    "f0", "f1", "f2", "f3", "f4", "f5", "f6", "f7", "f8", "f9", "f10", "f11", "f12", "f13",
    "f14", "f15", "f16", "f17", "f18", "f19", "f20", "f21", "f22", "f23", "f24", "f25", "f26",
    "f27", "f28", "f29", "f30", "f31",
];

#[inline]
pub fn gpr(i: u8) -> &'static str {
    GPR_NAMES[(i & 31) as usize]
}

#[inline]
pub fn fpr(i: u8) -> &'static str {
    FPR_NAMES[(i & 31) as usize]
}

/// VU0 vector register (macro mode).
pub const VF_NAMES: [&str; 32] = [
    "vf0", "vf1", "vf2", "vf3", "vf4", "vf5", "vf6", "vf7", "vf8", "vf9", "vf10", "vf11", "vf12",
    "vf13", "vf14", "vf15", "vf16", "vf17", "vf18", "vf19", "vf20", "vf21", "vf22", "vf23",
    "vf24", "vf25", "vf26", "vf27", "vf28", "vf29", "vf30", "vf31",
];

/// VU0 integer register (VI0..VI15).
pub const VI_NAMES: [&str; 16] = [
    "vi0", "vi1", "vi2", "vi3", "vi4", "vi5", "vi6", "vi7", "vi8", "vi9", "vi10", "vi11",
    "vi12", "vi13", "vi14", "vi15",
];

#[inline]
pub fn vf(i: u8) -> &'static str {
    VF_NAMES[(i & 31) as usize]
}

#[inline]
pub fn vi(i: u8) -> &'static str {
    VI_NAMES[(i & 15) as usize]
}

/// Encoding class, useful to route to the right translator.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Class {
    /// 32-bit MIPS III integer (including the 64-bit instructions DADD/LD/SD...).
    Core,
    /// Coprocesseur 1, FPU simple precision.
    Fpu,
    /// Coprocessor 0 (system).
    Cop0,
    /// Coprocessor 2 in macro mode (VU0).
    VuMacro,
    /// MMI / SPECIAL2 group (opcode 0x1C).
    Mmi,
    /// Load Quadword (128 bits).
    Lq,
    /// Store Quadword (128 bits).
    Sq,
    /// Mot non decodable.
    Invalid,
}

impl Class {
    pub fn name(self) -> &'static str {
        match self {
            Class::Core => "core",
            Class::Fpu => "fpu",
            Class::Cop0 => "cop0",
            Class::VuMacro => "vu",
            Class::Mmi => "mmi",
            Class::Lq => "lq",
            Class::Sq => "sq",
            Class::Invalid => "invalid",
        }
    }
}

/// Effect on the control flow. All R5900 branches and jumps have a
/// delay slot, except `Trap`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Flow {
    Next,
    /// Conditional branch: target `Insn::target`, falls back to the next instruction.
    Branch { likely: bool, link: bool },
    /// `j` / `jal`: direct unconditional jump.
    Jump { link: bool },
    /// `jr` / `jalr`: computed target.
    Indirect { link: bool },
    /// `jr $ra`: function return.
    Return,
    /// `syscall` / `break`: no delay slot.
    Trap,
}

/// Layout of the operands, for disassembly and tests.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fmt {
    None,
    RdRsRt,
    RtRsImm,
    RtImm,
    Mem,
    RdRtSa,
    RdRtRs,
    Branch,
    BranchRs,
    Target,
    Rs,
    RdRs,
    Rd,
    RsRt,
    RdRt,
    RtRd,
    /// GPR `rt`, coprocessor register in `rd` (MFC1, QMFC2, ...).
    RtFd,
    /// GPR `rt`, VU register index `rd` (CFC2, CTC2).
    RtVi,
    /// Numeric CO0 register (MFC0, MTC0).
    C0,
    /// FPU comparison: `fs, ft` (no destination).
    FsFt,
    /// `vf[sa], vf[rd], vf[rt]` (three-operand VU macro).
    VdVsVt,
    /// `vi[sa], vi[rd], vi[rt]`.
    VidVisLives,
    /// `vi[rt], vi[rd], imm5` signed.
    LivesVisImm,
    RtFs,
    Trap,
    FtFsFd,
    FtFs,
    Ft,
    FtFsFdSa,
    Raw,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Insn {
    pub addr: u32,
    pub word: u32,
    /// Opcode primaire (bits 31..26).
    pub opcode: u8,
    /// funct field (bits 5..0), or `rt` field for REGIMM/COP1/COP2.
    pub funct: u8,
    pub rs: u8,
    pub rt: u8,
    pub rd: u8,
    pub sa: u8,
    /// Signed 16-bit immediate.
    pub imm: i32,
    /// Absolute target for `Branch`/`Jump`, 0 otherwise.
    pub target: u32,
    pub mnemonic: &'static str,
    pub class: Class,
    pub flow: Flow,
    pub fmt: Fmt,
}

impl Insn {
    #[inline]
    pub fn is_valid(&self) -> bool {
        self.class != Class::Invalid
    }

    /// True for any instruction that modifies the PC (except the fallback).
    #[inline]
    pub fn is_control_flow(&self) -> bool {
        !matches!(self.flow, Flow::Next)
    }

    /// True if the instruction ends a basic block (after its delay slot).
    #[inline]
    pub fn ends_block(&self) -> bool {
        matches!(
            self.flow,
            Flow::Jump { .. } | Flow::Indirect { .. } | Flow::Return | Flow::Trap
        )
    }

    /// True if the next instruction is a delay slot.
    #[inline]
    pub fn has_delay_slot(&self) -> bool {
        matches!(
            self.flow,
            Flow::Branch { .. } | Flow::Jump { .. } | Flow::Indirect { .. } | Flow::Return
        )
    }

    /// Fallback target (next address) for the conditional branches.
    #[inline]
    pub fn fallthrough(&self) -> u32 {
        self.addr.wrapping_add(8)
    }

    pub fn operands(&self) -> String {
        match self.fmt {
            Fmt::None => String::new(),
            Fmt::RdRsRt => format!("{}, {}, {}", gpr(self.rd), gpr(self.rs), gpr(self.rt)),
            Fmt::RtRsImm => format!("{}, {}, {}", gpr(self.rt), gpr(self.rs), self.imm),
            Fmt::RtImm => format!("{}, 0x{:04x}", gpr(self.rt), self.imm as u32 & 0xffff),
            Fmt::Mem => format!("{}, {}({})", gpr(self.rt), self.imm, gpr(self.rs)),
            Fmt::RdRtSa => format!("{}, {}, {}", gpr(self.rd), gpr(self.rt), self.sa),
            Fmt::RdRtRs => format!("{}, {}, {}", gpr(self.rd), gpr(self.rt), gpr(self.rs)),
            Fmt::Branch => format!(
                "{}, {}, 0x{:08x}",
                gpr(self.rs),
                gpr(self.rt),
                self.target
            ),
            Fmt::BranchRs => format!("{}, 0x{:08x}", gpr(self.rs), self.target),
            Fmt::Target => format!("0x{:08x}", self.target),
            Fmt::Rs => gpr(self.rs).to_string(),
            Fmt::RdRs => format!("{}, {}", gpr(self.rd), gpr(self.rs)),
            Fmt::Rd => gpr(self.rd).to_string(),
            Fmt::RsRt => format!("{}, {}", gpr(self.rs), gpr(self.rt)),
            Fmt::RdRt => format!("{}, {}", gpr(self.rd), gpr(self.rt)),
            Fmt::RtRd => format!("{}, {}", gpr(self.rt), gpr(self.rd)),
            Fmt::RtFd => {
                let src = if self.class == Class::VuMacro {
                    vf(self.rd).to_string()
                } else {
                    fpr(self.rd).to_string()
                };
                format!("{}, {}", gpr(self.rt), src)
            }
            Fmt::RtVi => {
                let src = if self.rd < 16 {
                    vi(self.rd).to_string()
                } else {
                    format!("$cr{}", self.rd)
                };
                format!("{}, {}", gpr(self.rt), src)
            }
            Fmt::C0 => format!("{}, ${}", gpr(self.rt), self.rd),
            Fmt::FsFt => format!("{}, {}", fpr(self.rs), fpr(self.rt)),
            Fmt::VdVsVt => format!("{}, {}, {}", vf(self.sa), vf(self.rd), vf(self.rt)),
            Fmt::VidVisLives => format!("{}, {}, {}", vi(self.sa), vi(self.rd), vi(self.rt)),
            Fmt::LivesVisImm => {
                let imm5 = if self.sa & 0x10 != 0 {
                    self.sa as i32 | !0x1f
                } else {
                    self.sa as i32
                };
                format!("{}, {}, {}", vi(self.rt), vi(self.rd), imm5)
            }
            Fmt::RtFs => format!("{}, {}", gpr(self.rt), fpr(self.rs)),
            Fmt::Trap => format!("0x{:05x}", (self.word >> 6) & 0xfffff),
            Fmt::FtFsFd => format!("{}, {}, {}", fpr(self.rd), fpr(self.rs), fpr(self.rt)),
            Fmt::FtFs => format!("{}, {}", fpr(self.rd), fpr(self.rs)),
            Fmt::Ft => fpr(self.rd).to_string(),
            Fmt::FtFsFdSa => format!(
                "{}, {}, {}, {}",
                fpr(self.rd),
                fpr(self.rs),
                fpr(self.rt),
                self.sa
            ),
            Fmt::Raw => format!("word=0x{:08x}", self.word),
        }
    }
}

impl fmt::Display for Insn {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let ops = self.operands();
        if ops.is_empty() {
            write!(f, "{}", self.mnemonic)
        } else {
            write!(f, "{} {}", self.mnemonic, ops)
        }
    }
}

#[inline]
pub fn branch_target(addr: u32, imm: i32) -> u32 {
    addr.wrapping_add(4).wrapping_add((imm as u32) << 2)
}

/// Decodes a word at address `addr` (needed for the relative targets).
pub fn decode_at(word: u32, addr: u32) -> Insn {
    let opcode = (word >> 26) as u8;
    let rs = ((word >> 21) & 0x1f) as u8;
    let rt = ((word >> 16) & 0x1f) as u8;
    let rd = ((word >> 11) & 0x1f) as u8;
    let sa = ((word >> 6) & 0x1f) as u8;
    let funct = (word & 0x3f) as u8;
    let imm = word as i16 as i32;

    let mut i = Insn {
        addr,
        word,
        opcode,
        funct,
        rs,
        rt,
        rd,
        sa,
        imm,
        target: 0,
        mnemonic: "",
        class: Class::Invalid,
        flow: Flow::Next,
        fmt: Fmt::None,
    };

    match opcode {
        // ---------------------------------------------------------------- SPECIAL
        0x00 => decode_special(&mut i),
        // --------------------------------------------------------------- REGIMM
        0x01 => decode_regimm(&mut i),
        0x02 => {
            i.mnemonic = "j";
            i.class = Class::Core;
            i.fmt = Fmt::Target;
            i.target = (addr & 0xf000_0000) | ((word & 0x03ff_ffff) << 2);
            i.flow = Flow::Jump { link: false };
        }
        0x03 => {
            i.mnemonic = "jal";
            i.class = Class::Core;
            i.fmt = Fmt::Target;
            i.target = (addr & 0xf000_0000) | ((word & 0x03ff_ffff) << 2);
            i.flow = Flow::Jump { link: true };
        }
        0x04 | 0x05 | 0x14 | 0x15 => {
            i.mnemonic = match opcode {
                0x04 => "beq",
                0x05 => "bne",
                0x14 => "beql",
                _ => "bnel",
            };
            i.class = Class::Core;
            i.fmt = Fmt::Branch;
            i.target = branch_target(addr, imm);
            i.flow = Flow::Branch { likely: opcode >= 0x14, link: false };
        }
        0x06 | 0x07 | 0x16 | 0x17 => {
            i.mnemonic = match opcode {
                0x06 => "blez",
                0x07 => "bgtz",
                0x16 => "blezl",
                _ => "bgtzl",
            };
            i.class = Class::Core;
            i.fmt = Fmt::BranchRs;
            i.target = branch_target(addr, imm);
            i.flow = Flow::Branch { likely: opcode >= 0x16, link: false };
        }
        0x08 | 0x09 => {
            i.mnemonic = if opcode == 0x08 { "addi" } else { "addiu" };
            i.class = Class::Core;
            i.fmt = Fmt::RtRsImm;
        }
        0x0a | 0x0b => {
            i.mnemonic = if opcode == 0x0a { "slti" } else { "sltiu" };
            i.class = Class::Core;
            i.fmt = Fmt::RtRsImm;
        }
        0x0c | 0x0d | 0x0e => {
            i.mnemonic = match opcode {
                0x0c => "andi",
                0x0d => "ori",
                _ => "xori",
            };
            i.class = Class::Core;
            i.fmt = Fmt::RtRsImm;
        }
        0x0f => {
            i.mnemonic = "lui";
            i.class = Class::Core;
            i.fmt = Fmt::RtImm;
        }
        0x10 => decode_cop0(&mut i),
        0x11 => decode_cop1(&mut i),
        0x12 => decode_cop2(&mut i),
        0x18 | 0x19 => {
            i.mnemonic = if opcode == 0x18 { "daddi" } else { "daddiu" };
            i.class = Class::Core;
            i.fmt = Fmt::RtRsImm;
        }
        0x1a | 0x1b | 0x2c | 0x2d => {
            i.mnemonic = match opcode {
                0x1a => "ldl",
                0x1b => "ldr",
                0x2c => "sdl",
                _ => "sdr",
            };
            i.class = Class::Core;
            i.fmt = Fmt::Mem;
        }
        0x1c => decode_mmi(&mut i),
        0x1e => {
            i.mnemonic = "lq";
            i.class = Class::Lq;
            i.fmt = Fmt::Mem;
        }
        0x1f => {
            i.mnemonic = "sq";
            i.class = Class::Sq;
            i.fmt = Fmt::Mem;
        }
        0x20..=0x27 | 0x30..=0x37 => {
            i.mnemonic = match opcode {
                0x20 => "lb",
                0x21 => "lh",
                0x22 => "lwl",
                0x23 => "lw",
                0x24 => "lbu",
                0x25 => "lhu",
                0x26 => "lwr",
                0x27 => "lwu",
                0x30 => "ll",
                0x31 => "lwc1",
                0x32 => "lwc2",
                0x33 => "pref",
                0x34 => "lld",
                0x35 => "ldc1",
                0x36 => "lqc2",
                _ => "ld",
            };
            i.class = match opcode {
                0x31 | 0x35 => Class::Fpu,
                0x32 | 0x36 => Class::VuMacro,
                _ => Class::Core,
            };
            i.fmt = Fmt::Mem;
        }
        0x28..=0x2f | 0x38..=0x3f => {
            i.mnemonic = match opcode {
                0x28 => "sb",
                0x29 => "sh",
                0x2a => "swl",
                0x2b => "sw",
                0x2e => "swr",
                0x2f => "cache",
                0x38 => "sc",
                0x39 => "swc1",
                0x3a => "swc2",
                0x3e => "sqc2",
                0x3c => "scd",
                0x3d => "sdc1",
                _ => "sd",
            };
            // 0x3B (SDC3) does not exist on the R5900: it is data.
            if opcode == 0x3b {
                i.class = Class::Invalid;
                return i;
            }
            i.class = match opcode {
                0x39 | 0x3d => Class::Fpu,
                0x3a | 0x3e => Class::VuMacro,
                _ => Class::Core,
            };
            i.fmt = Fmt::Mem;
        }
        _ => {}
    }

    i
}

fn decode_special(i: &mut Insn) {
    i.class = Class::Core;
    match i.funct {
        0x00 => {
            i.mnemonic = "sll";
            i.fmt = Fmt::RdRtSa;
        }
        0x01 => {
            i.mnemonic = if i.rt == 1 { "movt" } else { "movf" };
            i.fmt = Fmt::RdRs;
        }
        0x02 => {
            i.mnemonic = "srl";
            i.fmt = Fmt::RdRtSa;
        }
        0x03 => {
            i.mnemonic = "sra";
            i.fmt = Fmt::RdRtSa;
        }
        0x04 => {
            i.mnemonic = "sllv";
            i.fmt = Fmt::RdRtRs;
        }
        0x06 => {
            i.mnemonic = "srlv";
            i.fmt = Fmt::RdRtRs;
        }
        0x07 => {
            i.mnemonic = "srav";
            i.fmt = Fmt::RdRtRs;
        }
        0x08 => {
            i.mnemonic = "jr";
            i.fmt = Fmt::Rs;
            i.flow = if i.rs == 31 {
                Flow::Return
            } else {
                Flow::Indirect { link: false }
            };
        }
        0x09 => {
            i.mnemonic = "jalr";
            i.fmt = Fmt::RdRs;
            i.flow = Flow::Indirect { link: true };
        }
        0x0a => {
            i.mnemonic = "movz";
            i.fmt = Fmt::RdRsRt;
        }
        0x0b => {
            i.mnemonic = "movn";
            i.fmt = Fmt::RdRsRt;
        }
        0x0c => {
            i.mnemonic = "syscall";
            i.fmt = Fmt::Trap;
            i.flow = Flow::Trap;
        }
        0x0d => {
            i.mnemonic = "break";
            i.fmt = Fmt::Trap;
            i.flow = Flow::Trap;
        }
        0x0f => {
            i.mnemonic = "sync";
            i.fmt = Fmt::None;
        }
        0x10 | 0x12 => {
            i.mnemonic = if i.funct == 0x10 { "mfhi" } else { "mflo" };
            i.fmt = Fmt::Rd;
        }
        0x11 | 0x13 => {
            i.mnemonic = if i.funct == 0x11 { "mthi" } else { "mtlo" };
            i.fmt = Fmt::Rs;
        }
        0x14 => {
            i.mnemonic = "dsllv";
            i.fmt = Fmt::RdRtRs;
        }
        0x16 => {
            i.mnemonic = "dsrlv";
            i.fmt = Fmt::RdRtRs;
        }
        0x17 => {
            i.mnemonic = "dsrav";
            i.fmt = Fmt::RdRtRs;
        }
        0x18 | 0x19 | 0x1a | 0x1b | 0x1c | 0x1d | 0x1e | 0x1f => {
            i.mnemonic = match i.funct {
                0x18 => "mult",
                0x19 => "multu",
                0x1a => "div",
                0x1b => "divu",
                0x1c => "madd",
                0x1d => "maddu",
                0x1e => "msub",
                _ => "msubu",
            };
            i.fmt = Fmt::RsRt;
        }
        0x20..=0x27 | 0x2a | 0x2b | 0x2c..=0x2f => {
            i.mnemonic = match i.funct {
                0x20 => "add",
                0x21 => "addu",
                0x22 => "sub",
                0x23 => "subu",
                0x24 => "and",
                0x25 => "or",
                0x26 => "xor",
                0x27 => "nor",
                0x2a => "slt",
                0x2b => "sltu",
                0x2c => "dadd",
                0x2d => "daddu",
                0x2e => "dsub",
                _ => "dsubu",
            };
            i.fmt = Fmt::RdRsRt;
        }
        0x30..=0x36 => {
            i.mnemonic = match i.funct {
                0x30 => "tge",
                0x31 => "tgeu",
                0x32 => "tlt",
                0x33 => "tltu",
                0x34 => "teq",
                0x36 => "tne",
                _ => "trap",
            };
            i.fmt = Fmt::RsRt;
        }
        0x38 | 0x3a | 0x3b | 0x3c | 0x3e | 0x3f => {
            i.mnemonic = match i.funct {
                0x38 => "dsll",
                0x3a => "dsrl",
                0x3b => "dsra",
                0x3c => "dsll32",
                0x3e => "dsrl32",
                _ => "dsra32",
            };
            i.fmt = Fmt::RdRtSa;
        }
        _ => {}
    }
}

fn decode_regimm(i: &mut Insn) {
    i.class = Class::Core;
    match i.rt {
        0x00 | 0x01 | 0x02 | 0x03 => {
            i.mnemonic = match i.rt {
                0x00 => "bltz",
                0x01 => "bgez",
                0x02 => "bltzl",
                _ => "bgezl",
            };
            i.fmt = Fmt::BranchRs;
            i.target = branch_target(i.addr, i.imm);
            i.flow = Flow::Branch { likely: i.rt >= 0x02, link: false };
        }
        0x10 | 0x11 | 0x12 | 0x13 => {
            i.mnemonic = match i.rt {
                0x10 => "bltzal",
                0x11 => "bgezal",
                0x12 => "bltzall",
                _ => "bgezall",
            };
            i.fmt = Fmt::BranchRs;
            i.target = branch_target(i.addr, i.imm);
            i.flow = Flow::Branch { likely: i.rt >= 0x12, link: true };
        }
        0x08 | 0x09 | 0x0a | 0x0b | 0x0c | 0x0e => {
            i.mnemonic = match i.rt {
                0x08 => "tgei",
                0x09 => "tgeiu",
                0x0a => "tlti",
                0x0b => "tltiu",
                0x0c => "teqi",
                _ => "tnei",
            };
            i.fmt = Fmt::BranchRs;
        }
        // R5900: move to shift-amount register. NOT a branch: mistaking these
        // for branches corrupts every function that uses unaligned accesses.
        0x18 | 0x19 => {
            i.mnemonic = if i.rt == 0x18 { "mtsab" } else { "mtsah" };
            i.fmt = Fmt::BranchRs;
        }
        _ => {}
    }
}

fn decode_mmi(i: &mut Insn) {
    i.class = Class::Mmi;
    i.fmt = Fmt::RdRsRt;
    let m = match i.funct {
        0x00 => "madd",
        0x01 => "maddu",
        0x02 => "msub",
        0x03 => "msubu",
        0x04 => "plzcw",
        0x08 => mmi0(i.sa),
        0x09 => mmi2(i.sa),
        0x10 => {
            i.fmt = Fmt::Rd;
            "mfhi1"
        }
        0x11 => {
            i.fmt = Fmt::Rs;
            "mthi1"
        }
        0x12 => {
            i.fmt = Fmt::Rd;
            "mflo1"
        }
        0x13 => {
            i.fmt = Fmt::Rs;
            "mtlo1"
        }
        0x18 => {
            i.fmt = Fmt::RsRt;
            "mult1"
        }
        0x19 => {
            i.fmt = Fmt::RsRt;
            "multu1"
        }
        0x1a => {
            i.fmt = Fmt::RsRt;
            "div1"
        }
        0x1b => {
            i.fmt = Fmt::RsRt;
            "divu1"
        }
        0x20 => {
            i.fmt = Fmt::RsRt;
            "madd1"
        }
        0x21 => {
            i.fmt = Fmt::RsRt;
            "maddu1"
        }
        0x28 => mmi1(i.sa),
        0x29 => mmi3(i.sa),
        0x30 => {
            i.fmt = Fmt::Rd;
            "pmfhl"
        }
        0x31 => {
            i.fmt = Fmt::Rd;
            "pmthl"
        }
        0x34 => {
            i.fmt = Fmt::RdRtSa;
            "psllh"
        }
        0x36 => {
            i.fmt = Fmt::RdRtSa;
            "psrlh"
        }
        0x37 => {
            i.fmt = Fmt::RdRtSa;
            "psrah"
        }
        0x3c => {
            i.fmt = Fmt::RdRtSa;
            "psllw"
        }
        0x3e => {
            i.fmt = Fmt::RdRtSa;
            "psrlw"
        }
        0x3f => {
            i.fmt = Fmt::RdRtSa;
            "psraw"
        }
        _ => "",
    };
    if m.is_empty() {
        i.class = Class::Invalid;
    } else {
        i.mnemonic = m;
    }
    // pmfhi/pmflo/pmthi/pmtlo use a single register operand.
    if matches!(i.funct, 0x09 | 0x29) {
        i.fmt = match i.sa {
            0x08 => Fmt::Rd,
            0x09 => Fmt::Rs,
            _ => i.fmt,
        };
    }
}

fn mmi0(sa: u8) -> &'static str {
    match sa {
        0x00 => "paddw",
        0x01 => "psubw",
        0x02 => "pcgtw",
        0x03 => "pmaxw",
        0x04 => "paddh",
        0x05 => "psubh",
        0x06 => "pcgth",
        0x07 => "pmaxh",
        0x08 => "paddb",
        0x09 => "psubb",
        0x0a => "pcgtb",
        0x10 => "paddsw",
        0x11 => "psubsw",
        0x12 => "pextlw",
        0x13 => "ppacw",
        0x14 => "paddsh",
        0x15 => "psubsh",
        0x16 => "pextlh",
        0x17 => "ppach",
        0x18 => "paddsb",
        0x19 => "psubsb",
        0x1a => "pextlb",
        0x1b => "ppacb",
        0x1e => "pext5",
        0x1f => "ppac5",
        _ => "",
    }
}

fn mmi1(sa: u8) -> &'static str {
    match sa {
        0x01 => "pabsw",
        0x02 => "pceqw",
        0x03 => "pminw",
        0x04 => "padsbh",
        0x05 => "pabsh",
        0x06 => "pceqh",
        0x07 => "pminh",
        0x0a => "pceqb",
        0x10 => "padduw",
        0x11 => "psubuw",
        0x12 => "pextuw",
        0x14 => "padduh",
        0x15 => "psubuh",
        0x16 => "pextuh",
        0x18 => "paddub",
        0x19 => "psubub",
        0x1a => "pextub",
        0x1b => "qfsrv",
        _ => "",
    }
}

fn mmi2(sa: u8) -> &'static str {
    match sa {
        0x00 => "pmaddw",
        0x02 => "psllvw",
        0x03 => "psrlvw",
        0x04 => "pmsubw",
        0x08 => "pmfhi",
        0x09 => "pmflo",
        0x0a => "pinth",
        0x0c => "pmultw",
        0x0d => "pdivw",
        0x0e => "pcpyld",
        0x10 => "pmaddh",
        0x11 => "phmadh",
        0x12 => "pand",
        0x13 => "pxor",
        0x14 => "pmsubh",
        0x15 => "phmsbh",
        0x1a => "pexeh",
        0x1b => "prevh",
        0x1c => "pmulth",
        0x1d => "pdivbw",
        0x1e => "pexew",
        0x1f => "prot3w",
        _ => "",
    }
}

fn mmi3(sa: u8) -> &'static str {
    match sa {
        0x00 => "pmadduw",
        0x03 => "psravw",
        0x08 => "pmthi",
        0x09 => "pmtlo",
        0x0a => "pinteh",
        0x0c => "pmultuw",
        0x0d => "pdivuw",
        0x0e => "pcpyud",
        0x12 => "por",
        0x13 => "pnor",
        0x1a => "pexch",
        0x1b => "pcpyh",
        0x1e => "pexcw",
        _ => "",
    }
}

fn decode_cop0(i: &mut Insn) {
    i.class = Class::Cop0;
    match i.rs {
        0x00 => {
            i.mnemonic = "mfc0";
            i.fmt = Fmt::C0;
        }
        0x04 => {
            i.mnemonic = "mtc0";
            i.fmt = Fmt::C0;
        }
        0x08 => {
            let (m, likely) = match i.rt {
                0x00 => ("bc0f", false),
                0x01 => ("bc0t", false),
                0x02 => ("bc0fl", true),
                0x03 => ("bc0tl", true),
                _ => ("", false),
            };
            if m.is_empty() {
                i.class = Class::Invalid;
                return;
            }
            i.mnemonic = m;
            i.fmt = Fmt::BranchRs;
            i.target = branch_target(i.addr, i.imm);
            i.flow = Flow::Branch { likely, link: false };
        }
        0x10 => {
            i.mnemonic = match i.funct {
                0x01 => "tlbr",
                0x02 => "tlbwi",
                0x06 => "tlbwr",
                0x08 => "tlbp",
                0x18 => "eret",
                0x38 => "ei",
                0x39 => "di",
                _ => "",
            };
            if i.mnemonic.is_empty() {
                i.class = Class::Invalid;
                return;
            }
            i.fmt = Fmt::None;
            // `eret` ends the block without a delay slot, like a trap.
            if i.funct == 0x18 {
                i.flow = Flow::Trap;
            }
        }
        _ => {
            i.class = Class::Invalid;
        }
    }
}

fn decode_cop1(i: &mut Insn) {
    i.class = Class::Fpu;
    match i.rs {
        // MFC1/CFC1/MTC1/CTC1: source or destination in the `rd` field.
        0x00 | 0x02 | 0x04 | 0x06 => {
            i.mnemonic = match i.rs {
                0x00 => "mfc1",
                0x02 => "cfc1",
                0x04 => "mtc1",
                _ => "ctc1",
            };
            i.fmt = Fmt::RtFd;
        }
        0x08 => {
            let (m, likely) = match i.rt {
                0x00 => ("bc1f", false),
                0x01 => ("bc1t", false),
                0x02 => ("bc1fl", true),
                0x03 => ("bc1tl", true),
                _ => ("", false),
            };
            if m.is_empty() {
                i.class = Class::Invalid;
                return;
            }
            i.mnemonic = m;
            i.fmt = Fmt::BranchRs;
            i.target = branch_target(i.addr, i.imm);
            i.flow = Flow::Branch { likely, link: false };
        }
        // S format (single precision). The R5900's FPU has no double.
        0x10 => {
            let (m, f) = match i.funct {
                0x00 => ("add.s", Fmt::FtFsFd),
                0x01 => ("sub.s", Fmt::FtFsFd),
                0x02 => ("mul.s", Fmt::FtFsFd),
                0x03 => ("div.s", Fmt::FtFsFd),
                0x04 => ("sqrt.s", Fmt::FtFs),
                0x05 => ("abs.s", Fmt::FtFs),
                0x06 => ("mov.s", Fmt::FtFs),
                0x07 => ("neg.s", Fmt::FtFs),
                0x08 => ("round.l.s", Fmt::FtFs),
                0x09 => ("trunc.l.s", Fmt::FtFs),
                0x0a => ("ceil.l.s", Fmt::FtFs),
                0x0b => ("floor.l.s", Fmt::FtFs),
                0x0c => ("round.w.s", Fmt::FtFs),
                0x0d => ("trunc.w.s", Fmt::FtFs),
                0x0e => ("ceil.w.s", Fmt::FtFs),
                0x0f => ("floor.w.s", Fmt::FtFs),
                0x16 => ("rsqrt.s", Fmt::FtFs),
                0x18 => ("adda.s", Fmt::FtFsFd),
                0x19 => ("suba.s", Fmt::FtFsFd),
                0x1a => ("mula.s", Fmt::FtFsFd),
                0x1c => ("madd.s", Fmt::FtFsFd),
                0x1d => ("msub.s", Fmt::FtFsFd),
                0x1e => ("madda.s", Fmt::FtFsFd),
                0x1f => ("msuba.s", Fmt::FtFsFd),
                0x21 => ("cvt.d.s", Fmt::FtFs),
                0x24 => ("cvt.w.s", Fmt::FtFs),
                0x25 => ("cvt.l.s", Fmt::FtFs),
                0x28 => ("max.s", Fmt::FtFsFd),
                0x29 => ("min.s", Fmt::FtFsFd),
                0x30 => ("c.f.s", Fmt::FsFt),
                0x31 => ("c.un.s", Fmt::FsFt),
                0x32 => ("c.eq.s", Fmt::FsFt),
                0x33 => ("c.ueq.s", Fmt::FsFt),
                0x34 => ("c.olt.s", Fmt::FsFt),
                0x35 => ("c.ult.s", Fmt::FsFt),
                0x36 => ("c.ole.s", Fmt::FsFt),
                0x37 => ("c.ule.s", Fmt::FsFt),
                0x38 => ("c.sf.s", Fmt::FsFt),
                0x39 => ("c.ngle.s", Fmt::FsFt),
                0x3a => ("c.seq.s", Fmt::FsFt),
                0x3b => ("c.ngl.s", Fmt::FsFt),
                0x3c => ("c.lt.s", Fmt::FsFt),
                0x3d => ("c.nge.s", Fmt::FsFt),
                0x3e => ("c.le.s", Fmt::FsFt),
                0x3f => ("c.ngt.s", Fmt::FsFt),
                _ => ("", Fmt::None),
            };
            i.mnemonic = m;
            i.fmt = f;
            if m.is_empty() {
                i.class = Class::Invalid;
            }
        }
        // W format (32-bit integer): only CVT.S.W exists on the EE.
        0x14 => {
            if i.funct == 0x20 {
                i.mnemonic = "cvt.s.w";
                i.fmt = Fmt::FtFs;
            } else {
                i.class = Class::Invalid;
            }
        }
        // D (0x11) and L (0x15) formats are not implemented by the EE.
        _ => {
            i.class = Class::Invalid;
        }
    }
}

fn decode_cop2(i: &mut Insn) {
    // Encodings specific to the Emotion Engine (not those of standard MIPS):
    // QMFC2=0x01, CFC2=0x02, QMTC2=0x05, CTC2=0x06.
    match i.rs {
        0x01 => {
            i.class = Class::VuMacro;
            i.mnemonic = "qmfc2";
            i.fmt = Fmt::RtFd;
        }
        0x02 => {
            i.class = Class::VuMacro;
            i.mnemonic = "cfc2";
            i.fmt = Fmt::RtVi;
        }
        0x05 => {
            i.class = Class::VuMacro;
            i.mnemonic = "qmtc2";
            i.fmt = Fmt::RtFd;
        }
        0x06 => {
            i.class = Class::VuMacro;
            i.mnemonic = "ctc2";
            i.fmt = Fmt::RtVi;
        }
        0x08 => {
            let (m, likely) = match i.rt {
                0x00 => ("bc2f", false),
                0x01 => ("bc2t", false),
                0x02 => ("bc2fl", true),
                0x03 => ("bc2tl", true),
                _ => ("", false),
            };
            if m.is_empty() {
                i.class = Class::Invalid;
                return;
            }
            i.class = Class::VuMacro;
            i.mnemonic = m;
            i.fmt = Fmt::BranchRs;
            i.target = branch_target(i.addr, i.imm);
            i.flow = Flow::Branch { likely, link: false };
        }
        rs if rs >= 0x10 => decode_vu_macro(i),
        _ => {
            i.class = Class::Invalid;
        }
    }
}

/// VU0 macro instruction (COP2 format `1xxxx`).
///
/// The component selector is the low nibble of `rs`, the destination
/// is `sa`, the sources are `rd` (vf) and `rt` (vf).
fn decode_vu_macro(i: &mut Insn) {
    i.class = Class::VuMacro;
    // SPECIAL2: funct 0x3C..0x3F, extended index in `sa`.
    if i.funct >= 0x3c {
        let idx = (i.sa << 2) | (i.funct & 0x3);
        match vu_special2(idx) {
            Some(m) => {
                i.mnemonic = m;
                i.fmt = Fmt::Raw;
            }
            None => i.class = Class::Invalid,
        }
        return;
    }

    match vu_special1(i.funct) {
        Some(m) => {
            i.mnemonic = m;
            i.fmt = match i.funct {
                0x30 | 0x31 | 0x34 | 0x35 => Fmt::VidVisLives,
                0x32 => Fmt::LivesVisImm,
                0x38 | 0x39 => Fmt::Raw,
                _ => Fmt::VdVsVt,
            };
        }
        None => i.class = Class::Invalid,
    }
}

fn vu_special1(funct: u8) -> Option<&'static str> {
    Some(match funct {
        0x00 => "vaddx",
        0x01 => "vaddy",
        0x02 => "vaddz",
        0x03 => "vaddw",
        0x04 => "vsubx",
        0x05 => "vsuby",
        0x06 => "vsubz",
        0x07 => "vsubw",
        0x08 => "vmaddx",
        0x09 => "vmaddy",
        0x0a => "vmaddz",
        0x0b => "vmaddw",
        0x0c => "vmsubx",
        0x0d => "vmsuby",
        0x0e => "vmsubz",
        0x0f => "vmsubw",
        0x10 => "vmaxx",
        0x11 => "vmaxy",
        0x12 => "vmaxz",
        0x13 => "vmaxw",
        0x14 => "vminix",
        0x15 => "vminiy",
        0x16 => "vminiz",
        0x17 => "vminiw",
        0x18 => "vmulx",
        0x19 => "vmuly",
        0x1a => "vmulz",
        0x1b => "vmulw",
        0x1c => "vmulq",
        0x1d => "vmaxi",
        0x1e => "vmuli",
        0x1f => "vminii",
        0x20 => "vaddq",
        0x21 => "vmaddq",
        0x22 => "vaddi",
        0x23 => "vmaddi",
        0x24 => "vsubq",
        0x25 => "vmsubq",
        0x26 => "vsubi",
        0x27 => "vmsubi",
        0x28 => "vadd",
        0x29 => "vmadd",
        0x2a => "vmul",
        0x2b => "vmax",
        0x2c => "vsub",
        0x2d => "vmsub",
        0x2e => "vopmsub",
        0x2f => "vmini",
        0x30 => "viadd",
        0x31 => "visub",
        0x32 => "viaddi",
        0x34 => "viand",
        0x35 => "vior",
        0x38 => "vcallms",
        0x39 => "vcallmsr",
        _ => return None,
    })
}

fn vu_special2(idx: u8) -> Option<&'static str> {
    Some(match idx {
        0x00 => "vaddax",
        0x01 => "vadday",
        0x02 => "vaddaz",
        0x03 => "vaddaw",
        0x04 => "vsubax",
        0x05 => "vsubay",
        0x06 => "vsubaz",
        0x07 => "vsubaw",
        0x08 => "vmaddax",
        0x09 => "vmadday",
        0x0a => "vmaddaz",
        0x0b => "vmaddaw",
        0x0c => "vmsubax",
        0x0d => "vmsubay",
        0x0e => "vmsubaz",
        0x0f => "vmsubaw",
        0x10 => "vitof0",
        0x11 => "vitof4",
        0x12 => "vitof12",
        0x13 => "vitof15",
        0x14 => "vftoi0",
        0x15 => "vftoi4",
        0x16 => "vftoi12",
        0x17 => "vftoi15",
        0x18 => "vmulax",
        0x19 => "vmulay",
        0x1a => "vmulaz",
        0x1b => "vmulaw",
        0x1c => "vmulaq",
        0x1d => "vabs",
        0x1e => "vmulai",
        0x1f => "vclipw",
        0x20 => "vaddaq",
        0x21 => "vmaddaq",
        0x22 => "vaddai",
        0x23 => "vmaddai",
        0x24 => "vsubaq",
        0x25 => "vmsubaq",
        0x26 => "vsubai",
        0x27 => "vmsubai",
        0x28 => "vadda",
        0x29 => "vmadda",
        0x2a => "vmula",
        0x2c => "vsuba",
        0x2d => "vmsuba",
        0x2e => "vopmula",
        0x2f => "vnop",
        0x30 => "vmove",
        0x31 => "vmr32",
        0x34 => "vlqi",
        0x35 => "vsqi",
        0x36 => "vlqd",
        0x37 => "vsqd",
        0x38 => "vdiv",
        0x39 => "vsqrt",
        0x3a => "vrsqrt",
        0x3b => "vwaitq",
        0x3c => "vmtir",
        0x3d => "vmfir",
        0x3e => "vilwr",
        0x3f => "viswr",
        0x40 => "vrnext",
        0x41 => "vrget",
        0x42 => "vrinit",
        0x43 => "vrxor",
        _ => return None,
    })
}

/// Decodes without an address (the relative targets start from 0).
pub fn decode(word: u32) -> Insn {
    decode_at(word, 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn one(word: u32, addr: u32) -> Insn {
        decode_at(word, addr)
    }

    #[test]
    fn core_encodings() {
        let i = one(0x3c02_0058, 0x100008);
        assert_eq!(i.mnemonic, "lui");
        assert_eq!((i.rt, i.imm), (2, 0x58));

        let i = one(0x27bd_ff80, 0x1001b8);
        assert_eq!(i.mnemonic, "addiu");
        assert_eq!((i.rs, i.rt, i.imm), (29, 29, -128));

        // sd $s2, 0x60($sp): 64-bit instruction, absent from MIPS32.
        let i = one(0xffb2_0060, 0x1001bc);
        assert_eq!(i.mnemonic, "sd");
        assert_eq!((i.rs, i.rt, i.imm), (29, 18, 0x60));
    }

    #[test]
    fn r5900_quad_ops() {
        let i = one(0x7c40_0000, 0x100020);
        assert_eq!((i.mnemonic, i.class), ("sq", Class::Sq));
        assert_eq!((i.rs, i.rt), (2, 0));

        let i = one(0x788b_0050, 0x170bc4);
        assert_eq!((i.mnemonic, i.class), ("lq", Class::Lq));
        assert_eq!((i.rs, i.rt, i.imm), (4, 11, 0x50));
    }

    #[test]
    fn mmi_groups() {
        // opcode 0x1C, funct 0x08 (MMI0), sa 0x00 -> paddw
        let i = one(0x712a_4008, 0x0);
        assert_eq!((i.mnemonic, i.class), ("paddw", Class::Mmi));

        // funct 0x09 (MMI2), sa 0x08 -> pmfhi (single operand)
        let i = one(0x7020_0209, 0x0);
        assert_eq!(i.mnemonic, "pmfhi");
        assert_eq!(i.fmt, Fmt::Rd);
    }

    #[test]
    fn control_flow() {
        // jr $ra
        let i = one(0x03e0_0008, 0x1000);
        assert_eq!(i.flow, Flow::Return);
        assert!(i.has_delay_slot());

        // jal 0x00100000 from 0x100004
        let i = one(0x0c04_0000, 0x100004);
        assert_eq!(i.target, 0x0010_0000);
        assert_eq!(i.flow, Flow::Jump { link: true });

        // beq $t0, $t1, +0x10 from 0x2000
        let i = one(0x1109_0004, 0x2000);
        assert_eq!(i.target, 0x2000 + 4 + 16);
        assert_eq!(i.flow, Flow::Branch { likely: false, link: false });

        // syscall: no delay slot
        let i = one(0x0000_000c, 0x0);
        assert_eq!(i.flow, Flow::Trap);
        assert!(!i.has_delay_slot());
    }

    #[test]
    fn ee_cop_encodings() {
        // qmtc2 $ra, $vf7: EE encoding (rs=0x05), not standard MIPS.
        let i = one(0x48bf_3800, 0x2b52c0);
        assert_eq!((i.mnemonic, i.class), ("qmtc2", Class::VuMacro));
        assert_eq!(i.operands(), "ra, vf7");

        // qmfc2 $t0, $vf3 (rs=0x01)
        let i = one(0x4828_1800, 0);
        assert_eq!(i.mnemonic, "qmfc2");
        assert_eq!(i.operands(), "t0, vf3");

        // mfc1 $a0, $f2: the source is in `rd`, not `rs`.
        let i = one(0x4404_1000, 0);
        assert_eq!((i.mnemonic, i.operands().as_str()), ("mfc1", "a0, f2"));

        // cvt.s.w $f0, $f1 : format W (rs=0x14).
        let i = one(0x4680_0820, 0);
        assert_eq!((i.mnemonic, i.class), ("cvt.s.w", Class::Fpu));

        // bc1t +8: the branch type is in `rt`.
        let i = one(0x4501_0002, 0x1000);
        assert_eq!(i.mnemonic, "bc1t");
        assert_eq!(i.target, 0x1000 + 4 + 8);
        assert_eq!(i.flow, Flow::Branch { likely: false, link: false });

        // bc2fl remains a "likely" branch.
        let i = one(0x4902_0001, 0x2000);
        assert_eq!(i.mnemonic, "bc2fl");
        assert_eq!(i.flow, Flow::Branch { likely: true, link: false });

        // sqc2 $vf2, 0x40($a0): opcode 0x3E (SDC2 in standard MIPS).
        let i = one(0xf882_0040, 0);
        assert_eq!((i.mnemonic, i.class), ("sqc2", Class::VuMacro));

        // 0x3B (SDC3) does not exist on the EE: it is data.
        let i = one(0xec00_0000, 0);
        assert!(!i.is_valid());

        // eret ends the block without a delay slot.
        let i = one(0x4200_0018, 0);
        assert_eq!(i.mnemonic, "eret");
        assert_eq!(i.flow, Flow::Trap);
    }

    #[test]
    fn vu_macro_fields() {
        // vadd.xyzw $vf1, $vf3, $vf2: dest=sa, vs=rd, vt=rt.
        let i = one(0x4a02_1868, 0);
        assert_eq!((i.mnemonic, i.class), ("vadd", Class::VuMacro));
        assert_eq!(i.operands(), "vf1, vf3, vf2");
        assert!(!i.is_control_flow());

        // viadd vi1, vi2, vi3 (funct 0x30)
        let i = one(0x4a03_1070, 0);
        assert_eq!((i.mnemonic, i.operands().as_str()), ("viadd", "vi1, vi2, vi3"));

        // vdiv: SPECIAL2 (funct 0x3c), index extended by `sa` (sa=0x0e -> 0x38).
        let i = one(0x4a00_03bc, 0);
        assert_eq!(i.mnemonic, "vdiv");
    }

    #[test]
    fn mtsab_is_not_a_branch() {
        // opcode 0x01 (REGIMM), rt=0x18 (MTSAB)
        let i = one(0x0418_0000, 0x0);
        assert_eq!(i.mnemonic, "mtsab");
        assert_eq!(i.flow, Flow::Next);
    }

    #[test]
    fn nop_is_sll_zero() {
        let i = one(0, 0x0);
        assert_eq!(i.mnemonic, "sll");
        assert!(i.is_valid());
        assert!(!i.is_control_flow());
    }
}
