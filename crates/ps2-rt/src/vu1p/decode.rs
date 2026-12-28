//! VU1: decoding of instruction pairs and resource usage.
//!
//! Origin: ran-j/PS2Recomp, commit e563698 (GPL-3.0)
//!   ps2xRuntime/src/lib/vu/ps2_vu1_core.cpp:
//!     laneForComponent (:19), addVfRead (:25), addVfWrite (:41),
//!     vfReadLanes (:51), decodeUpperUsage (:1078), decodeLowerUsage (:1159),
//!     decodeInstructionPair (:1510), rebuildDecodedCodeCache (:1534),
//!     getDecodedInstructionPairForPc (:1548)
//!
//! This file ONLY does static decoding: it fills `InstructionUsage` records
//! (VF, VI, ACC, CLIP reads/writes, latencies, pipeline, Q/P waits) and stores the
//! decoded pairs. No execution, and no architectural state is touched.
//!
//! Deliberate differences from upstream (Rust):
//!   - `m_unit` is passed as a parameter (`Unit`) instead of being a field: the
//!     decoding functions are thus free of any instance.
//!   - `const uint8_t *vuCode + codeSize` becomes `&[u8]`: `codeSize` is
//!     therefore `code.len()`, and an out-of-bounds read returns `None` instead
//!     of an unchecked memcpy.
//!   - The identity of the code pointer (`m_cachedVuCode`) and that of the
//!     memory (`m_cachedMemory`) have no equivalent: the cache is
//!     invalidated by (generation, buffer length). See below.
//!
//! Latency table (upstream: ps2_vu1_core.cpp:1185-1502):
//!
//! | low opcode             | pipeline | latency | note                          |
//! |------------------------|----------|---------|-------------------------------|
//! | 0x00 LQ                | Lsu      | 4       | reads viS                     |
//! | 0x01 SQ                | Lsu      | 1       | reads viT                     |
//! | 0x04 ILW               | Lsu      | 4       | viS -> viT                    |
//! | 0x05 ISW               | Lsu      | 1       | viS, viT read                 |
//! | 0x08/0x09 IADDIU/IADDI | Ialu     | 1       | delays the branch read        |
//! | 0x10/0x12/0x13         | Ialu     | 1       | reads CLIP, writes vi1        |
//! | 0x11                   | Fmac     | 4       | writes CLIP                   |
//! | 0x14/0x16/0x17         | Ialu     | 1       | writes viT                    |
//! | 0x15                   | Fmac     | 4       | -                             |
//! | 0x18/0x1A/0x1B         | Ialu     | 1       | viS -> viT                    |
//! | 0x1C                   | Ialu     | 1       | reads CLIP                    |
//! | 0x20 B                 | Branch   | 0       | -                             |
//! | 0x21 BAL               | Branch   | 1       | writes viT                    |
//! | 0x24 JR                | Branch   | 0       | reads viS                     |
//! | 0x25 JALR              | Branch   | 1       | reads viS, writes viT         |
//! | 0x28/0x29 IBEQ/IBNE    | Branch   | 0       | reads viS, viT                |
//! | 0x2C..0x2F             | Branch   | 0       | reads viS                     |
//! | 0x40 + 0x30/31/34/35   | Ialu     | 1       | delays the branch read        |
//! | 0x40 + 0x32            | Ialu     | 1       | delays the branch read        |
//! | special 0x30/0x31      | Fmac     | 4       | MULA(x/y/z/w)                 |
//! | special 0x34/0x36      | Lsu      | 4       | viLatency = 1                 |
//! | special 0x35/0x37      | Lsu      | 1       | -                             |
//! | special 0x38           | Fdiv     | 7       | launches viS and viT          |
//! | special 0x39           | Fdiv     | 7       | launches viT                  |
//! | special 0x3A           | Fdiv     | 13      | launches viS and viT          |
//! | special 0x3B           | Fdiv     | 0       | waitQ                         |
//! | special 0x3C           | Ialu     | 1       | delays the branch read        |
//! | special 0x3D           | Fmac     | 4       | -                             |
//! | special 0x3E           | Lsu      | 4       | -                             |
//! | special 0x3F           | Lsu      | 1       | -                             |
//! | special 0x40/0x41      | Fmac     | 4       | -                             |
//! | special 0x42/0x43      | Ialu     | 1       | -                             |
//! | special 0x64           | Fmac     | 4       | VU1 only                      |
//! | special 0x68/0x69      | Ialu     | 1       | XTOP/XITOP                    |
//! | special 0x6C           | Xgkick   | 2       | VU1 only                      |
//! | special 0x70           | Efu      | 11      | reads vfS [xyzw]              |
//! | special 0x71/0x72/0x77 | Efu      | 18      | reads vfS [xyzw]              |
//! | special 0x73           | Efu      | 24      | reads vfS [xyzw]              |
//! | special 0x74           | Efu      | 54      | reads vfS [xy]                |
//! | special 0x75           | Efu      | 54      | reads vfS [x]                 |
//! | special 0x76           | Efu      | 12      | reads vfS [w]                 |
//! | special 0x78/0x7A      | Efu      | 12      | reads vfS (component)         |
//! | special 0x79           | Efu      | 29      | reads vfS (component)         |
//! | special 0x7B           | Efu      | 0       | waitP                         |
//! | special 0x7C           | Efu      | 54      | reads vfS (component)         |
//! | special 0x7D           | Efu      | 44      | reads vfS (component)         |
//!
//! Any other value: `reserved = true` (upstream: :1289, :1315, :1504).

use super::model::{
    dest, fd, fs, ft, vid, vis, lives, DecodedInstructionPair, InstructionUsage, Pipeline, Unit,
    Vu1Host, Vu1InterpreterFields, VfAccess, K_FMAC_LATENCY, K_MAX_DECODED_PAIRS,
};

// ---------------------------------------------------------------------------
// Mask helpers (upstream: ps2_vu1_core.cpp:19-59)
// ---------------------------------------------------------------------------

/// `laneForComponent`: component 0 = x = 0x8 ... 3 = w = 0x1.
///
/// upstream: ps2_vu1_core.cpp:19-23
#[inline]
pub fn lane_for_component(component: u32) -> u8 {
    1u8 << (3 - (component & 3))
}

/// Adds a VF read, merging the masks of the same register.
///
/// upstream: ps2_vu1_core.cpp:25-39
pub fn add_vf_read(usage: &mut InstructionUsage, reg: u8, lanes: u8) {
    if lanes == 0 {
        return;
    }
    for index in 0..usage.vf_read_count as usize {
        if usage.vf_read[index].reg == reg {
            usage.vf_read[index].lanes |= lanes;
            return;
        }
    }
    if (usage.vf_read_count as usize) < usage.vf_read.len() {
        usage.vf_read[usage.vf_read_count as usize] = VfAccess { reg, lanes };
        usage.vf_read_count += 1;
    }
}

/// Adds a VF write. vf0 is never written; only one destination is
/// kept (the first), the masks of the same register are merged.
///
/// upstream: ps2_vu1_core.cpp:41-49
pub fn add_vf_write(usage: &mut InstructionUsage, reg: u8, lanes: u8) {
    if reg == 0 || lanes == 0 {
        return;
    }
    if usage.vf_write.reg == 0 {
        usage.vf_write = VfAccess { reg, lanes };
    } else if usage.vf_write.reg == reg {
        usage.vf_write.lanes |= lanes;
    }
}

/// Masks read for a given VF register (0 if it is not read).
///
/// upstream: ps2_vu1_core.cpp:51-59
pub fn vf_read_lanes(usage: &InstructionUsage, reg: u8) -> u8 {
    for index in 0..usage.vf_read_count as usize {
        if usage.vf_read[index].reg == reg {
            return usage.vf_read[index].lanes;
        }
    }
    0
}

// ---------------------------------------------------------------------------
// Etage superieur (FMAC / special)
// ---------------------------------------------------------------------------

/// Usage of the upper instruction.
///
/// upstream: ps2_vu1_core.cpp:1078-1157
pub fn decode_upper_usage(upper: u32) -> InstructionUsage {
    let mut usage = InstructionUsage {
        pipeline: Pipeline::Fmac,
        latency: K_FMAC_LATENCY as u8,
        ..InstructionUsage::default()
    };

    let op = (upper & 0x3f) as u8;
    let dest = dest(upper);
    let fs = fs(upper);
    let ft = ft(upper);
    let fd = fd(upper);

    // upstream: :1090 — normal FMAC.
    if op <= 0x2f {
        add_vf_read(&mut usage, fs, dest);
        add_vf_write(&mut usage, fd, dest);
        if op <= 0x1b {
            // Field operand: a single component of vf[ft].
            add_vf_read(&mut usage, ft, lane_for_component((op & 3) as u32));
        } else if op >= 0x28 {
            // Broadcast (x/y/z/w) or whole vf[ft] (op 0x2E = MADDq).
            add_vf_read(&mut usage, ft, if op == 0x2e { 0x0e } else { dest });
        }
        // upstream: :1098-1104 — operations that accumulate into ACC.
        if matches!(
            op,
            0x08..=0x0f | 0x21 | 0x23 | 0x25 | 0x27 | 0x29 | 0x2d | 0x2e
        ) {
            usage.acc_read = dest;
        }
        return usage;
    }

    // upstream: :1108 — "special" instructions (the 6 low bits are a sparse code:
    // bits 0-1 then bits 4-6).
    if op >= 0x3c {
        let special = ((upper & 3) | ((upper >> 4) & 0x7c)) as u8;
        let writes_acc = special <= 0x0f
            || (0x18..=0x1c).contains(&special)
            || special == 0x1e
            || (0x20..=0x2a).contains(&special)
            || (0x2c..=0x2e).contains(&special);

        if writes_acc {
            // upstream: :1117-1131
            add_vf_read(&mut usage, fs, dest);
            if special <= 0x1b {
                add_vf_read(&mut usage, ft, lane_for_component((special & 3) as u32));
            } else if (0x28..=0x2e).contains(&special) {
                add_vf_read(&mut usage, ft, if special == 0x2e { 0x0e } else { dest });
            }
            usage.acc_write = dest;
            if (0x08..=0x0f).contains(&special)
                || special == 0x21
                || special == 0x23
                || special == 0x25
                || special == 0x27
                || special == 0x29
                || special == 0x2d
            {
                usage.acc_read = dest;
            }
        } else if (0x10..=0x17).contains(&special) {
            // upstream: :1132-1136 — OPMULA / OPMSUB: vf[ft] = fs x ft.
            add_vf_read(&mut usage, fs, dest);
            add_vf_write(&mut usage, ft, dest);
        } else if special == 0x1d {
            // upstream: :1137-1141 — ABS / also works as a write.
            add_vf_read(&mut usage, fs, dest);
            add_vf_write(&mut usage, ft, dest);
        } else if special == 0x1f {
            // upstream: :1142-1147 — CLIP: reads xyz of vf[fs] and w of vf[ft].
            add_vf_read(&mut usage, fs, 0x0e);
            add_vf_read(&mut usage, ft, 0x01);
            usage.writes_clip = true;
        } else if special != 0x2f && special != 0x30 {
            // upstream: :1148-1151 — NOP (0x2F) and 0x30 are not reserved.
            usage.reserved = true;
        }
        return usage;
    }

    // upstream: :1155-1156 — 0x30..0x3B: unimplemented gap.
    usage.reserved = true;
    usage
}

// ---------------------------------------------------------------------------
// Lower stage (LSU / IALU / branches / EFU / special)
// ---------------------------------------------------------------------------

/// Marks the read of a VI (vi0 is wired, never tracked).
///
/// upstream: ps2_vu1_core.cpp:1172-1176 (`readVi`)
#[inline]
fn mark_vi_read(usage: &mut InstructionUsage, reg: u8) {
    if reg != 0 {
        usage.vi_read |= 1u16 << reg;
    }
}

/// Marks the write of a VI.
///
/// upstream: ps2_vu1_core.cpp:1177-1181 (`writeVi`)
#[inline]
fn mark_vi_write(usage: &mut InstructionUsage, reg: u8) {
    if reg != 0 {
        usage.vi_write |= 1u16 << reg;
    }
}

/// Usage of the lower instruction.
///
/// `unit` replaces upstream's `m_unit` (some instructions exist only
/// on VU1 and are reserved on VU0).
///
/// upstream: ps2_vu1_core.cpp:1159-1508
pub fn decode_lower_usage(lower: u32, unit: Unit) -> InstructionUsage {
    let mut usage = InstructionUsage::default();

    // upstream: :1162 — nop and "vnop" (0x8000033C) have no usage.
    if lower == 0 || lower == 0x8000_033c {
        return usage;
    }

    let op_hi = ((lower >> 25) & 0x7f) as u8;
    let vf_t = ft(lower);
    let vf_s = fs(lower);
    let vi_t = lives(lower);
    let vi_s = vis(lower);
    let vi_d = vid(lower);
    let dest = dest(lower);

    // upstream: :1183-1291 — first dispatch on the 7 high bits.
    match op_hi {
        // LQ: vf[ft] (masked) <- memory[vi[is] + imm]
        0x00 => {
            usage.pipeline = Pipeline::Lsu;
            usage.latency = 4;
            mark_vi_read(&mut usage, vi_s);
            add_vf_write(&mut usage, vf_t, dest);
            return usage;
        }
        // SQ: memory[vi[it] + imm] <- vf[fs] (masked)
        0x01 => {
            usage.pipeline = Pipeline::Lsu;
            usage.latency = 1;
            mark_vi_read(&mut usage, vi_t);
            add_vf_read(&mut usage, vf_s, dest);
            return usage;
        }
        // ILW
        0x04 => {
            usage.pipeline = Pipeline::Lsu;
            usage.latency = 4;
            mark_vi_read(&mut usage, vi_s);
            mark_vi_write(&mut usage, vi_t);
            return usage;
        }
        // ISW
        0x05 => {
            usage.pipeline = Pipeline::Lsu;
            usage.latency = 1;
            mark_vi_read(&mut usage, vi_s);
            mark_vi_read(&mut usage, vi_t);
            return usage;
        }
        // IADDIU / ISUBIU: the VI write is not visible to the next branch.
        0x08 | 0x09 => {
            usage.pipeline = Pipeline::Ialu;
            usage.latency = 1;
            usage.delays_next_branch_read = true;
            mark_vi_read(&mut usage, vi_s);
            mark_vi_write(&mut usage, vi_t);
            return usage;
        }
        // FCEQ / FCGT / FCGE: read CLIP, write vi1.
        0x10 | 0x12 | 0x13 => {
            usage.pipeline = Pipeline::Ialu;
            usage.latency = 1;
            usage.reads_clip = true;
            mark_vi_write(&mut usage, 1);
            return usage;
        }
        // FCSET: writes CLIP via the FMAC stage.
        0x11 => {
            usage.pipeline = Pipeline::Fmac;
            usage.latency = K_FMAC_LATENCY as u8;
            usage.writes_clip = true;
            return usage;
        }
        // FCAND / FCOR / FSEQ ...
        0x14 | 0x16 | 0x17 => {
            usage.pipeline = Pipeline::Ialu;
            usage.latency = 1;
            mark_vi_write(&mut usage, vi_t);
            return usage;
        }
        // FSEQ (0x15): FMAC, no tracked VI write.
        0x15 => {
            usage.pipeline = Pipeline::Fmac;
            usage.latency = K_FMAC_LATENCY as u8;
            return usage;
        }
        // FSAND / FSSET / FSOR
        0x18 | 0x1a | 0x1b => {
            usage.pipeline = Pipeline::Ialu;
            usage.latency = 1;
            mark_vi_read(&mut usage, vi_s);
            mark_vi_write(&mut usage, vi_t);
            return usage;
        }
        // FMAND: reads CLIP and EC.
        0x1c => {
            usage.pipeline = Pipeline::Ialu;
            usage.latency = 1;
            usage.reads_clip = true;
            mark_vi_write(&mut usage, vi_t);
            return usage;
        }
        // B
        0x20 => {
            usage.pipeline = Pipeline::Branch;
            return usage;
        }
        // BAL: the link goes into a VI.
        0x21 => {
            usage.pipeline = Pipeline::Branch;
            usage.latency = 1;
            mark_vi_write(&mut usage, vi_t);
            return usage;
        }
        // JR
        0x24 => {
            usage.pipeline = Pipeline::Branch;
            mark_vi_read(&mut usage, vi_s);
            return usage;
        }
        // JALR
        0x25 => {
            usage.pipeline = Pipeline::Branch;
            usage.latency = 1;
            mark_vi_read(&mut usage, vi_s);
            mark_vi_write(&mut usage, vi_t);
            return usage;
        }
        // IBEQ / IBNE
        0x28 | 0x29 => {
            usage.pipeline = Pipeline::Branch;
            mark_vi_read(&mut usage, vi_s);
            mark_vi_read(&mut usage, vi_t);
            return usage;
        }
        // IBLTZ / IBGTZ / IBLEZ / IBGEZ
        0x2c | 0x2d | 0x2e | 0x2f => {
            usage.pipeline = Pipeline::Branch;
            mark_vi_read(&mut usage, vi_s);
            return usage;
        }
        // upstream: :1286-1287 — 0x40 falls into the "special" decoding.
        0x40 => {}
        // upstream: :1288-1290
        _ => {
            usage.reserved = true;
            return usage;
        }
    }

    // upstream: :1293-1317 — direct forms of the 0x40 group (sparse codes).
    let direct = (lower & 0x3f) as u8;
    if direct == 0x30 || direct == 0x31 || direct == 0x34 || direct == 0x35 {
        usage.pipeline = Pipeline::Ialu;
        usage.latency = 1;
        usage.delays_next_branch_read = true;
        mark_vi_read(&mut usage, vi_s);
        mark_vi_read(&mut usage, vi_t);
        mark_vi_write(&mut usage, vi_d);
        return usage;
    }
    if direct == 0x32 {
        usage.pipeline = Pipeline::Ialu;
        usage.latency = 1;
        usage.delays_next_branch_read = true;
        mark_vi_read(&mut usage, vi_s);
        mark_vi_write(&mut usage, vi_t);
        return usage;
    }
    if direct < 0x3c {
        usage.reserved = true;
        return usage;
    }

    // upstream: :1319-1506 — the actual "special" codes.
    let special = ((lower & 3) | ((lower >> 4) & 0x7c)) as u8;
    match special {
        // MULA x/y/z/w
        0x30 | 0x31 => {
            usage.pipeline = Pipeline::Fmac;
            usage.latency = 4;
            add_vf_read(&mut usage, vf_s, if special == 0x31 { 0x0f } else { dest });
            add_vf_write(&mut usage, vf_t, dest);
        }
        // MFP (0x34) / MFP with wait (0x36): the VI read is delayed.
        0x34 | 0x36 => {
            usage.pipeline = Pipeline::Lsu;
            usage.latency = 4;
            usage.vi_latency = 1;
            usage.delays_next_branch_read = true;
            mark_vi_read(&mut usage, vi_s);
            mark_vi_write(&mut usage, vi_s);
            add_vf_write(&mut usage, vf_t, dest);
        }
        // MTIR (0x35) / MTIR with wait (0x37)
        0x35 | 0x37 => {
            usage.pipeline = Pipeline::Lsu;
            usage.latency = 1;
            usage.delays_next_branch_read = true;
            mark_vi_read(&mut usage, vi_t);
            mark_vi_write(&mut usage, vi_t);
            add_vf_read(&mut usage, vf_s, dest);
        }
        // DIV
        0x38 => {
            usage.pipeline = Pipeline::Fdiv;
            usage.latency = 7;
            add_vf_read(&mut usage, vf_s, lane_for_component((lower >> 21) & 3));
            add_vf_read(&mut usage, vf_t, lane_for_component((lower >> 23) & 3));
        }
        // SQRT
        0x39 => {
            usage.pipeline = Pipeline::Fdiv;
            usage.latency = 7;
            add_vf_read(&mut usage, vf_t, lane_for_component((lower >> 23) & 3));
        }
        // RSQRT
        0x3a => {
            usage.pipeline = Pipeline::Fdiv;
            usage.latency = 13;
            add_vf_read(&mut usage, vf_s, lane_for_component((lower >> 21) & 3));
            add_vf_read(&mut usage, vf_t, lane_for_component((lower >> 23) & 3));
        }
        // WAITQ
        0x3b => {
            usage.pipeline = Pipeline::Fdiv;
            usage.wait_q = true;
        }
        // ITOF / ITOF0 / ITOF4 / ITOF12 / ITOF15: conversion to vf, VI read.
        0x3c => {
            usage.pipeline = Pipeline::Ialu;
            usage.latency = 1;
            usage.delays_next_branch_read = true;
            add_vf_read(&mut usage, vf_s, lane_for_component((lower >> 21) & 3));
            mark_vi_write(&mut usage, vi_t);
        }
        // FTOI0 / FTOI4 / FTOI12 / FTOI15
        0x3d => {
            usage.pipeline = Pipeline::Fmac;
            usage.latency = 4;
            mark_vi_read(&mut usage, vi_s);
            add_vf_write(&mut usage, vf_t, dest);
        }
        // LQI
        0x3e => {
            usage.pipeline = Pipeline::Lsu;
            usage.latency = 4;
            mark_vi_read(&mut usage, vi_s);
            mark_vi_write(&mut usage, vi_t);
        }
        // SQI
        0x3f => {
            usage.pipeline = Pipeline::Lsu;
            usage.latency = 1;
            mark_vi_read(&mut usage, vi_s);
            mark_vi_read(&mut usage, vi_t);
        }
        // MADD / MSUB
        0x40 | 0x41 => {
            usage.pipeline = Pipeline::Fmac;
            usage.latency = 4;
            add_vf_write(&mut usage, vf_t, dest);
        }
        // MAX / MINI
        0x42 | 0x43 => {
            usage.pipeline = Pipeline::Ialu;
            usage.latency = 1;
            add_vf_read(&mut usage, vf_s, lane_for_component((lower >> 21) & 3));
        }
        // UNPACK (0x64): absent from VU0.
        0x64 => {
            if unit == Unit::Vu0 {
                usage.reserved = true;
            } else {
                usage.pipeline = Pipeline::Fmac;
                usage.latency = 4;
                add_vf_write(&mut usage, vf_t, dest);
            }
        }
        // XTOP / XITOP
        0x68 | 0x69 => {
            usage.pipeline = Pipeline::Ialu;
            usage.latency = 1;
            mark_vi_write(&mut usage, vi_t);
        }
        // XGKICK: VU1 only.
        0x6c => {
            if unit == Unit::Vu0 {
                usage.reserved = true;
            } else {
                usage.pipeline = Pipeline::Xgkick;
                usage.latency = 2;
                mark_vi_read(&mut usage, vi_s);
            }
        }
        // EFU (ESADD, ERSADD, ERLENG, ESUM, ...): VU1 only.
        0x70..=0x7a | 0x7c | 0x7d => {
            if unit == Unit::Vu0 {
                usage.reserved = true;
            } else {
                usage.pipeline = Pipeline::Efu;
                // upstream: :1451-1482
                usage.latency = match special {
                    0x70 => 11,
                    0x71 | 0x72 | 0x77 => 18,
                    0x73 => 24,
                    0x74 | 0x75 | 0x7c => 54,
                    0x76 | 0x78 | 0x7a => 12,
                    0x79 => 29,
                    0x7d => 44,
                    _ => 0,
                };
                // upstream: :1483-1492 — components read from vf[fs].
                if (0x70..=0x73).contains(&special) {
                    add_vf_read(&mut usage, vf_s, 0x0e);
                } else if special == 0x74 {
                    add_vf_read(&mut usage, vf_s, 0x0c);
                } else if special == 0x75 {
                    add_vf_read(&mut usage, vf_s, 0x0a);
                } else if special == 0x76 {
                    add_vf_read(&mut usage, vf_s, 0x0f);
                } else {
                    add_vf_read(&mut usage, vf_s, lane_for_component((lower >> 21) & 3));
                }
            }
        }
        // WAITP
        0x7b => {
            if unit == Unit::Vu0 {
                usage.reserved = true;
            } else {
                usage.pipeline = Pipeline::Efu;
                usage.wait_p = true;
            }
        }
        // upstream: :1503-1505
        _ => usage.reserved = true,
    }
    usage
}

// ---------------------------------------------------------------------------
// Decoded pair and cache
// ---------------------------------------------------------------------------

/// Decodes a pair (low, high) at address `pc` of the microcode.
///
/// Returns `None` if `pc..pc+8` falls outside the buffer (upstream reads without checking).
///
/// upstream: ps2_vu1_core.cpp:1510-1532
pub fn decode_instruction_pair(code: &[u8], pc: u32, unit: Unit) -> Option<DecodedInstructionPair> {
    let start = pc as usize;
    let bytes = code.get(start..start.checked_add(8)?)?;

    let lower = u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
    let upper = u32::from_le_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]);

    let mut decoded = DecodedInstructionPair {
        lower,
        upper,
        ..DecodedInstructionPair::default()
    };
    // upstream: :1515-1519 — control bits, all in the high word.
    decoded.i_bit = upper & 0x8000_0000 != 0;
    decoded.e_bit = upper & 0x4000_0000 != 0;
    decoded.m_bit = upper & 0x2000_0000 != 0;
    decoded.d_bit = upper & 0x1000_0000 != 0;
    decoded.t_bit = upper & 0x0800_0000 != 0;

    // upstream: :1520-1522 — an active I bit suppresses the low instruction.
    decoded.upper_usage = decode_upper_usage(upper);
    if !decoded.i_bit {
        decoded.lower_usage = decode_lower_usage(lower, unit);
    }

    // upstream: :1524-1530 — if the high word writes a register that the low one reads (or
    // writes), the low one must see the old value: the write is held back
    // (shadow) and the low write to the same register is suppressed.
    let upper_write_reg = decoded.upper_usage.vf_write.reg;
    if upper_write_reg != 0
        && (vf_read_lanes(&decoded.lower_usage, upper_write_reg) != 0
            || decoded.lower_usage.vf_write.reg == upper_write_reg)
    {
        decoded.upper_vf_shadow_reg = upper_write_reg;
        if decoded.lower_usage.vf_write.reg == upper_write_reg {
            decoded.suppressed_lower_vf = upper_write_reg;
        }
    }

    Some(decoded)
}

/// Number of pairs covered by a code buffer (capped).
///
/// upstream: ps2_vu1_core.cpp:1537 (`min<u32>(codeSize / 8u, kMaxDecodedPairs)`)
#[inline]
fn pair_count_for(code: &[u8]) -> usize {
    (code.len() / 8).min(K_MAX_DECODED_PAIRS)
}

/// Rebuilds the whole decode cache.
///
/// upstream: ps2_vu1_core.cpp:1534-1546
pub fn rebuild_decoded_code_cache(fields: &mut Vu1InterpreterFields, code: &[u8], generation: u64) {
    let pair_count = pair_count_for(code);

    // LAZY decoding: the result for a pair depends only on its 8
    // bytes (and on the unit). Instead of decoding the 2048 pairs at each
    // new generation (each MPG), we move to a new epoch: a pair is
    // decoded at its first pass. Identical result, without the
    // work on the pairs the microcode does not execute.
    if fields.decoded_code_cache.len() != pair_count {
        fields.decoded_code_cache.clear();
        fields.decoded_code_cache.resize(pair_count, DecodedInstructionPair::default());
        fields.decoded_epoch.clear();
        fields.decoded_epoch.resize(pair_count, 0);
    }
    fields.cache_epoch = fields.cache_epoch.wrapping_add(1).max(1);
    fields.cached_code_generation = generation;
    fields.decoded_code_cache_valid = true;
}

/// Decoded pair for `pc`, via the cache when the code is tracked.
///
/// `code_is_tracked` takes up the upstream test: only the VU1/VU0 microcode
/// of EE memory is cached, any other copy is decoded on the fly.
/// Invalidation is done on (generation, code length).
///
/// upstream: ps2_vu1_core.cpp:1548-1573
///
/// Adaptation to the contract: the execution loop only has the code buffer and
/// the host. The two pieces of information of the upstream test therefore come from the
/// host (`code_generation`): a buffer passed through the execution loop
/// is always considered tracked; the generation invalidates the cache when the
/// code memory changes.
pub fn get_decoded_instruction_pair_for_pc<H: Vu1Host + ?Sized>(
    fields: &mut Vu1InterpreterFields,
    code: &[u8],
    host: &H,
    pc: u32,
) -> Option<DecodedInstructionPair> {
    let code_is_tracked = true;
    let generation = host.code_generation();
    // upstream: :1551-1552 — unaligned address: direct decoding.
    if pc & 7 != 0 {
        return decode_instruction_pair(code, pc, fields.unit);
    }

    // upstream: :1554-1558 — buffer not tracked: direct decoding.
    if !code_is_tracked {
        return decode_instruction_pair(code, pc, fields.unit);
    }

    // upstream: :1560-1568 — rebuild if the cache is invalid, if the code
    // has changed generation or size.
    if !fields.decoded_code_cache_valid
        || fields.decoded_code_cache.len() != pair_count_for(code)
        || fields.cached_code_generation != generation
    {
        rebuild_decoded_code_cache(fields, code, generation);
    }

    // upstream: :1569-1572
    let pair_index = (pc / 8) as usize;
    if pair_index >= K_MAX_DECODED_PAIRS || pair_index >= fields.decoded_code_cache.len() {
        return decode_instruction_pair(code, pc, fields.unit);
    }
    // Pair not yet decoded in this epoch (see rebuild): decoded on demand.
    if fields.decoded_epoch[pair_index] != fields.cache_epoch {
        fields.decoded_code_cache[pair_index] =
            decode_instruction_pair(code, (pair_index * 8) as u32, fields.unit).unwrap_or_default();
        fields.decoded_epoch[pair_index] = fields.cache_epoch;
    }
    Some(fields.decoded_code_cache[pair_index])
}
