//! VU1: lower stage (`execLower`).
//!
//! Origin: ran-j/PS2Recomp, commit e563698 (GPL-3.0)
//!   ps2xRuntime/src/lib/vu/ps2_vu1_lower.cpp (789 lines)
//!
//! Line-by-line translation, without reinterpretation. The quirks of upstream are
//! kept as they are and flagged:
//!   - `IADDIU`/`ISUBIU` compute their immediate by `(instr & 0x7FF) |
//!     ((instr >> 10) & 0x7800)` rather than by `IMM15` (same value, other path);
//!   - `IAND`/`IOR` do not write an explicit 16-bit truncation whereas
//!     `IADD`/`ISUB`/`IADDI` do;
//!   - `FCEQ`/`FCAND`/`FCOR` hard-write `vi[1]` without a `it != 0` test;
//!   - `FSAND`/`FSOR` write a FLAG WORD, not a boolean;
//!   - `MTIR`/`RINIT`/`RXOR`/`ERSQRT`/`ESQRT`/`ESIN`/`ERCPR`/`EATAN`/`EEXP`
//!     take their component from bits 22:21 (`dest` is not a lane mask
//!     for these opcodes);
//!   - `DIV`/`RSQRT` normalise the result THEN `queueQ` renormalises it.
//!
//! Split: this module contains only the lower stage. The pipeline primitives (`applyDest`, `queueStore`,
//! `queueQ`, `queueP`, `queueFcset`, `queueFsset`, `startXgkick`, `normalizeOperand`, `normalizeResult`,
//! `microAddressMask`, `readBranchVi`, `reportReservedInstruction`) come from
//! `core.cpp`: they are imported from `super::core` and are not reimplemented
//! here.

use super::apply_dest;
use super::exec::{
    micro_address_mask, normalize_operand, normalize_result, read_branch_vi,
    report_reserved_instruction,
};
use super::model::{dest, fs, ft, imm11, vis, lives, vid, Vu1Host, Vu1InterpreterFields, Vu1State};
use super::pipeline::{
    queue_fcset, queue_fsset, queue_p, queue_q, queue_store, start_xgkick,
};

// ---------------------------------------------------------------------------
// EFU: polynomial approximations (upstream: ps2_vu1_lower.cpp:13-66)
// ---------------------------------------------------------------------------

/// upstream: ps2_vu1_lower.cpp:13 — `vuEatan`
fn vu_eatan(value: f32) -> f32 {
    const COEFFICIENTS: [f32; 8] = [
        0.999_999_34,
        -0.333_298_56,
        0.199_465_36,
        -0.130_853_38,
        0.096_420_04,
        -0.055_909_887,
        0.021_861_23,
        -0.004_054_058,
    ];
    const QUARTER_PI: f32 = 0.785_398_2;

    let squared = value * value;
    let mut polynomial = COEFFICIENTS[7];
    let mut index = 6i32;
    while index >= 0 {
        polynomial = COEFFICIENTS[index as usize] + squared * polynomial;
        index -= 1;
    }
    QUARTER_PI + value * polynomial
}

/// upstream: ps2_vu1_lower.cpp:33 — `vuEsin`
fn vu_esin(value: f32) -> f32 {
    const COEFFICIENTS: [f32; 5] = [
        1.0,
        -0.166_666_57,
        0.008_333_025_5,
        -0.000_198_074_14,
        0.000_002_601_887,
    ];

    let squared = value * value;
    let mut polynomial = COEFFICIENTS[4];
    let mut index = 3i32;
    while index >= 0 {
        polynomial = COEFFICIENTS[index as usize] + squared * polynomial;
        index -= 1;
    }
    value * polynomial
}

/// upstream: ps2_vu1_lower.cpp:49 — `vuEexp`
fn vu_eexp(value: f32) -> f32 {
    const COEFFICIENTS: [f32; 6] = [
        0.249_998_69,
        0.031_257_585,
        0.002_591_371_3,
        0.000_171_562,
        0.000_005_430_2,
        0.000_000_690_6,
    ];

    let mut polynomial = COEFFICIENTS[5];
    let mut index = 4i32;
    while index >= 0 {
        polynomial = COEFFICIENTS[index as usize] + value * polynomial;
        index -= 1;
    }
    polynomial = 1.0 + value * polynomial;
    polynomial *= polynomial;
    polynomial *= polynomial;
    if polynomial != 0.0 {
        1.0 / polynomial
    } else {
        f32::MAX
    }
}

// ---------------------------------------------------------------------------
// Small memory reads (same semantics as upstream's std::memcpy)
// ---------------------------------------------------------------------------

/// `std::memcpy(&v, vuData + addr, 4)` in little-endian.
#[inline]
fn load_word(vu_data: &[u8], addr: usize) -> u32 {
    u32::from_le_bytes([vu_data[addr], vu_data[addr + 1], vu_data[addr + 2], vu_data[addr + 3]])
}

/// `std::memcpy(tmp, vuData + addr, 16)`.
#[inline]
fn load_quadword(vu_data: &[u8], addr: usize) -> [f32; 4] {
    [
        f32::from_bits(load_word(vu_data, addr)),
        f32::from_bits(load_word(vu_data, addr + 4)),
        f32::from_bits(load_word(vu_data, addr + 8)),
        f32::from_bits(load_word(vu_data, addr + 12)),
    ]
}

/// `std::memcpy(words, vf, sizeof(words))`.
#[inline]
fn vf_words(vf: &[f32; 4]) -> [u32; 4] {
    [vf[0].to_bits(), vf[1].to_bits(), vf[2].to_bits(), vf[3].to_bits()]
}

/// Component selection of `ILW`/`ILWR` (upstream: ps2_vu1_lower.cpp:126-134).
#[inline]
fn ilw_component(dst: u8) -> usize {
    if dst & 0x8 != 0 {
        0
    } else if dst & 0x4 != 0 {
        1
    } else if dst & 0x2 != 0 {
        2
    } else {
        3
    }
}

// ---------------------------------------------------------------------------
// execLower (upstream: ps2_vu1_lower.cpp:72)
// ---------------------------------------------------------------------------

/// Lower stage: branches, integers, memory, flags, FDIV, EFU, XGKICK.
///
/// upstream: ps2_vu1_lower.cpp:72 — `execLower(instr, vuData, dataSize, gs,
/// memory, upperInstr)`. `upperInstr` is ignored upstream (`(void)upperInstr`).
pub fn exec_lower<H: Vu1Host>(
    st: &mut Vu1State,
    fields: &mut Vu1InterpreterFields,
    vu_data: &mut [u8],
    _host: &mut H,
    instr: u32,
    upper_instr: u32,
) {
    // upstream: ps2_vu1_lower.cpp:74
    let _ = upper_instr;
    // upstream: ps2_vu1_lower.cpp:75-76 — NOP
    if instr == 0x0000_0000 || instr == 0x8000_033c {
        return;
    }

    // upstream: ps2_vu1_lower.cpp:78-79
    let op_hi = (instr >> 25) & 0x7f;
    super::exec::kickdbg::bump(&super::exec::kickdbg::LOWER_CALLS);
    super::exec::kickdbg::note_op_hi(op_hi);
    let pc_mask = micro_address_mask(fields);
    let data_size = vu_data.len() as u32;
    let data_mask = data_size.wrapping_sub(1);

    match op_hi {
        // upstream: ps2_vu1_lower.cpp:84-99 — LQ
        0x00 => {
            let it = ft(instr); // VF destination
            let is = vis(instr); // VI base
            let dst = dest(instr);
            let imm = imm11(instr);
            let addr = ((st.vi[is as usize].wrapping_add(imm as i32) as u32).wrapping_mul(16))
                & data_mask;
            if addr.wrapping_add(16) <= data_size {
                let tmp = load_quadword(vu_data, addr as usize);
                apply_dest(&mut st.vf[it as usize], &tmp, dst);
            }
        }
        // upstream: ps2_vu1_lower.cpp:100-115 — SQ
        0x01 => {
            let is = fs(instr); // VF source
            let it = lives(instr); // VI base
            let dst = dest(instr);
            let imm = imm11(instr);
            let addr = ((st.vi[it as usize].wrapping_add(imm as i32) as u32).wrapping_mul(16))
                & data_mask;
            if addr.wrapping_add(16) <= data_size {
                let words = vf_words(&st.vf[is as usize]);
                queue_store(fields, st, addr, words, dst);
            }
        }
        // upstream: ps2_vu1_lower.cpp:116-141 — ILW
        0x04 => {
            let it = lives(instr); // VI destination
            let is = vis(instr); // VI base
            let dst = dest(instr);
            let imm = imm11(instr);
            let addr = ((st.vi[is as usize].wrapping_add(imm as i32) as u32).wrapping_mul(16))
                & data_mask;
            if addr.wrapping_add(16) <= data_size {
                let comp = ilw_component(dst);
                let v = load_word(vu_data, (addr as usize) + comp * 4);
                if it != 0 {
                    st.vi[it as usize] = (v & 0xffff) as u16 as i16 as i32;
                }
            }
        }
        // upstream: ps2_vu1_lower.cpp:142-157 — ISW
        0x05 => {
            let it = lives(instr); // VI source
            let is = vis(instr); // VI base
            let dst = dest(instr);
            let imm = imm11(instr);
            let addr = ((st.vi[is as usize].wrapping_add(imm as i32) as u32).wrapping_mul(16))
                & data_mask;
            if addr.wrapping_add(16) <= data_size {
                let val = (st.vi[it as usize] & 0xffff) as u16 as u32;
                let words = [val, val, val, val];
                queue_store(fields, st, addr, words, dst);
            }
        }
        // upstream: ps2_vu1_lower.cpp:158-166 — IADDIU
        0x08 => {
            let it = lives(instr);
            let is = vis(instr);
            let imm = ((instr & 0x7ff) as i16) | (((instr >> 10) & 0x7800) as i16);
            if it != 0 {
                st.vi[it as usize] = st.vi[is as usize].wrapping_add(imm as i32) as i16 as i32;
            }
        }
        // upstream: ps2_vu1_lower.cpp:167-175 — ISUBIU
        0x09 => {
            let it = lives(instr);
            let is = vis(instr);
            let imm = ((instr & 0x7ff) as i16) | (((instr >> 10) & 0x7800) as i16);
            if it != 0 {
                st.vi[it as usize] = st.vi[is as usize].wrapping_sub(imm as i32) as i16 as i32;
            }
        }
        // upstream: ps2_vu1_lower.cpp:176-182 — FCEQ
        0x10 => {
            let imm24 = instr & 0xff_ffff;
            st.vi[1] = if (st.clip & 0xff_ffff) == imm24 { 1 } else { 0 };
        }
        // upstream: ps2_vu1_lower.cpp:183-187 — FCSET
        0x11 => {
            queue_fcset(fields, st, instr & 0xff_ffff);
        }
        // upstream: ps2_vu1_lower.cpp:188-194 — FCAND
        0x12 => {
            let imm24 = instr & 0xff_ffff;
            st.vi[1] = if (st.clip & imm24) != 0 { 1 } else { 0 };
        }
        // upstream: ps2_vu1_lower.cpp:195-201 — FCOR
        0x13 => {
            let imm24 = instr & 0xff_ffff;
            st.vi[1] = if (st.clip | imm24) == 0xff_ffff { 1 } else { 0 };
        }
        // upstream: ps2_vu1_lower.cpp:202-209 — FSEQ
        0x14 => {
            let it = lives(instr);
            let imm12 = ((((instr >> 21) & 0x1) << 11) | (instr & 0x7ff)) as u16;
            if it != 0 {
                st.vi[it as usize] = if (st.status & 0xfff) == imm12 as u32 { 1 } else { 0 };
            }
        }
        // upstream: ps2_vu1_lower.cpp:210-215 — FSSET
        0x15 => {
            let imm12 = ((((instr >> 21) & 0x1) << 11) | (instr & 0x7ff)) as u16;
            queue_fsset(fields, st, imm12);
        }
        // upstream: ps2_vu1_lower.cpp:216-223 — FSAND (flag word, not boolean)
        0x16 => {
            let it = lives(instr);
            let imm12 = ((((instr >> 21) & 0x1) << 11) | (instr & 0x7ff)) as u16;
            if it != 0 {
                st.vi[it as usize] = ((st.status & 0xfff) & imm12 as u32) as i32;
            }
        }
        // upstream: ps2_vu1_lower.cpp:224-231 — FSOR (flag word, not boolean)
        0x17 => {
            let it = lives(instr);
            let imm12 = ((((instr >> 21) & 0x1) << 11) | (instr & 0x7ff)) as u16;
            if it != 0 {
                st.vi[it as usize] = ((st.status & 0xfff) | imm12 as u32) as i32;
            }
        }
        // upstream: ps2_vu1_lower.cpp:232-239 — FMEQ
        0x18 => {
            let it = lives(instr);
            let is = vis(instr);
            if it != 0 {
                st.vi[it as usize] =
                    if (st.mac & 0xffff) == (st.vi[is as usize] as u16) as u32 { 1 } else { 0 };
            }
        }
        // upstream: ps2_vu1_lower.cpp:240-247 — FMAND
        0x1a => {
            let it = lives(instr);
            let is = vis(instr);
            if it != 0 {
                st.vi[it as usize] = (st.mac & (st.vi[is as usize] as u16) as u32) as i32;
            }
        }
        // upstream: ps2_vu1_lower.cpp:248-255 — FMOR
        0x1b => {
            let it = lives(instr);
            let is = vis(instr);
            if it != 0 {
                st.vi[it as usize] = (st.mac | (st.vi[is as usize] as u16) as u32) as i32;
            }
        }
        // upstream: ps2_vu1_lower.cpp:256-262 — FCGET
        0x1c => {
            let it = lives(instr);
            if it != 0 {
                st.vi[it as usize] = (st.clip & 0xfff) as i32;
            }
        }
        // upstream: ps2_vu1_lower.cpp:263-271 — B
        0x20 => {
            let imm = imm11(instr);
            let target = ((st.pc.wrapping_add(8)).wrapping_add((imm as u32).wrapping_mul(8)))
                & pc_mask;
            st.branch_pending = true;
            st.branch_target = target;
            st.branch_delay = 1;
        }
        // upstream: ps2_vu1_lower.cpp:272-283 — BAL
        0x21 => {
            let it = lives(instr);
            let imm = imm11(instr);
            let target = ((st.pc.wrapping_add(8)).wrapping_add((imm as u32).wrapping_mul(8)))
                & pc_mask;
            if it != 0 {
                st.vi[it as usize] = ((st.pc + 16) / 8) as i32;
            }
            st.branch_pending = true;
            st.branch_target = target;
            st.branch_delay = 1;
        }
        // upstream: ps2_vu1_lower.cpp:284-292 — JR
        0x24 => {
            let is = vis(instr);
            let target = ((read_branch_vi(st, fields, is) as u16) as u32).wrapping_mul(8) & pc_mask;
            st.branch_pending = true;
            st.branch_target = target;
            st.branch_delay = 1;
        }
        // upstream: ps2_vu1_lower.cpp:293-304 — JALR
        0x25 => {
            let it = lives(instr);
            let is = vis(instr);
            let target = ((read_branch_vi(st, fields, is) as u16) as u32).wrapping_mul(8) & pc_mask;
            if it != 0 {
                st.vi[it as usize] = ((st.pc + 16) / 8) as i32;
            }
            st.branch_pending = true;
            st.branch_target = target;
            st.branch_delay = 1;
        }
        // upstream: ps2_vu1_lower.cpp:305-318 — IBEQ
        0x28 => {
            let it = lives(instr);
            let is = vis(instr);
            let imm = imm11(instr);
            if read_branch_vi(st, fields, is) as i16 == read_branch_vi(st, fields, it) as i16 {
                let target = ((st.pc.wrapping_add(8)).wrapping_add((imm as u32).wrapping_mul(8)))
                    & pc_mask;
                st.branch_pending = true;
                st.branch_target = target;
                st.branch_delay = 1;
            }
        }
        // upstream: ps2_vu1_lower.cpp:319-332 — IBNE
        0x29 => {
            let it = lives(instr);
            let is = vis(instr);
            let imm = imm11(instr);
            if read_branch_vi(st, fields, is) as i16 != read_branch_vi(st, fields, it) as i16 {
                let target = ((st.pc.wrapping_add(8)).wrapping_add((imm as u32).wrapping_mul(8)))
                    & pc_mask;
                st.branch_pending = true;
                st.branch_target = target;
                st.branch_delay = 1;
            }
        }
        // upstream: ps2_vu1_lower.cpp:333-345 — IBLTZ
        0x2c => {
            let is = vis(instr);
            let imm = imm11(instr);
            if (read_branch_vi(st, fields, is) as i16) < 0 {
                let target = ((st.pc.wrapping_add(8)).wrapping_add((imm as u32).wrapping_mul(8)))
                    & pc_mask;
                st.branch_pending = true;
                st.branch_target = target;
                st.branch_delay = 1;
            }
        }
        // upstream: ps2_vu1_lower.cpp:346-358 — IBGTZ
        0x2d => {
            let is = vis(instr);
            let imm = imm11(instr);
            if (read_branch_vi(st, fields, is) as i16) > 0 {
                let target = ((st.pc.wrapping_add(8)).wrapping_add((imm as u32).wrapping_mul(8)))
                    & pc_mask;
                st.branch_pending = true;
                st.branch_target = target;
                st.branch_delay = 1;
            }
        }
        // upstream: ps2_vu1_lower.cpp:359-371 — IBLEZ
        0x2e => {
            let is = vis(instr);
            let imm = imm11(instr);
            if (read_branch_vi(st, fields, is) as i16) <= 0 {
                let target = ((st.pc.wrapping_add(8)).wrapping_add((imm as u32).wrapping_mul(8)))
                    & pc_mask;
                st.branch_pending = true;
                st.branch_target = target;
                st.branch_delay = 1;
            }
        }
        // upstream: ps2_vu1_lower.cpp:372-384 — IBGEZ
        0x2f => {
            let is = vis(instr);
            let imm = imm11(instr);
            if (read_branch_vi(st, fields, is) as i16) >= 0 {
                let target = ((st.pc.wrapping_add(8)).wrapping_add((imm as u32).wrapping_mul(8)))
                    & pc_mask;
                st.branch_pending = true;
                st.branch_target = target;
                st.branch_delay = 1;
            }
        }
        // upstream: ps2_vu1_lower.cpp:386-784 — Lower1 / special
        0x40 => {
            super::exec::kickdbg::bump(&super::exec::kickdbg::OP40);
            let funct = (instr & 0x3f) as u8;
            let vf_t = ft(instr);
            let vf_s = fs(instr);
            let vi_t = lives(instr);
            let vi_s = vis(instr);
            let vi_d = vid(instr);
            let dst = dest(instr);

            match funct {
                // upstream: ps2_vu1_lower.cpp:398-401 — IADD
                0x30 => {
                    if vi_d != 0 {
                        st.vi[vi_d as usize] = st.vi[vi_s as usize]
                            .wrapping_add(st.vi[vi_t as usize])
                            as i16 as i32;
                    }
                }
                // upstream: ps2_vu1_lower.cpp:402-405 — ISUB
                0x31 => {
                    if vi_d != 0 {
                        st.vi[vi_d as usize] = st.vi[vi_s as usize]
                            .wrapping_sub(st.vi[vi_t as usize])
                            as i16 as i32;
                    }
                }
                // upstream: ps2_vu1_lower.cpp:406-412 — IADDI
                0x32 => {
                    let imm5 = ((((instr >> 6) & 0x1f) as i32) << 27 >> 27) as i16;
                    if vi_t != 0 {
                        st.vi[vi_t as usize] =
                            st.vi[vi_s as usize].wrapping_add(imm5 as i32) as i16 as i32;
                    }
                }
                // upstream: ps2_vu1_lower.cpp:413-416 — IAND (no explicit truncation)
                0x34 => {
                    if vi_d != 0 {
                        st.vi[vi_d as usize] = st.vi[vi_s as usize] & st.vi[vi_t as usize];
                    }
                }
                // upstream: ps2_vu1_lower.cpp:417-420 — IOR (no explicit truncation)
                0x35 => {
                    if vi_d != 0 {
                        st.vi[vi_d as usize] = st.vi[vi_s as usize] | st.vi[vi_t as usize];
                    }
                }
                // upstream: ps2_vu1_lower.cpp:422-425 — Dobie special decoding:
                // (instr & 3) | ((instr >> 4) & 0x7C)
                0x3c | 0x3d | 0x3e | 0x3f => {
                    let funct2 = ((instr & 0x3) | ((instr >> 4) & 0x7c)) as u8;
                    super::exec::kickdbg::note_funct2(funct2 as u32);
                    match funct2 {
                        // upstream: ps2_vu1_lower.cpp:430-436 — MOVE
                        0x30 => {
                            let tmp = st.vf[vf_s as usize];
                            apply_dest(&mut st.vf[vf_t as usize], &tmp, dst);
                        }
                        // upstream: ps2_vu1_lower.cpp:437-442 — MR32
                        0x31 => {
                            let src = &st.vf[vf_s as usize];
                            let tmp = [src[1], src[2], src[3], src[0]];
                            apply_dest(&mut st.vf[vf_t as usize], &tmp, dst);
                        }
                        // upstream: ps2_vu1_lower.cpp:443-456 — LQI
                        0x34 => {
                            let addr = ((st.vi[vi_s as usize] as u16) as u32).wrapping_mul(16)
                                & data_mask;
                            if addr.wrapping_add(16) <= data_size {
                                let tmp = load_quadword(vu_data, addr as usize);
                                apply_dest(&mut st.vf[vf_t as usize], &tmp, dst);
                            }
                            if vi_s != 0 {
                                st.vi[vi_s as usize] =
                                    st.vi[vi_s as usize].wrapping_add(1) as i16 as i32;
                            }
                        }
                        // upstream: ps2_vu1_lower.cpp:457-470 — SQI
                        0x35 => {
                            let addr = ((st.vi[vi_t as usize] as u16) as u32).wrapping_mul(16)
                                & data_mask;
                            if addr.wrapping_add(16) <= data_size {
                                let words = vf_words(&st.vf[vf_s as usize]);
                                queue_store(fields, st, addr, words, dst);
                            }
                            if vi_t != 0 {
                                st.vi[vi_t as usize] =
                                    st.vi[vi_t as usize].wrapping_add(1) as i16 as i32;
                            }
                        }
                        // upstream: ps2_vu1_lower.cpp:471-484 — LQD (pre-decrement)
                        0x36 => {
                            if vi_s != 0 {
                                st.vi[vi_s as usize] =
                                    st.vi[vi_s as usize].wrapping_sub(1) as i16 as i32;
                            }
                            let addr = ((st.vi[vi_s as usize] as u16) as u32).wrapping_mul(16)
                                & data_mask;
                            if addr.wrapping_add(16) <= data_size {
                                let tmp = load_quadword(vu_data, addr as usize);
                                apply_dest(&mut st.vf[vf_t as usize], &tmp, dst);
                            }
                        }
                        // upstream: ps2_vu1_lower.cpp:485-498 — SQD (pre-decrement)
                        0x37 => {
                            if vi_t != 0 {
                                st.vi[vi_t as usize] =
                                    st.vi[vi_t as usize].wrapping_sub(1) as i16 as i32;
                            }
                            let addr = ((st.vi[vi_t as usize] as u16) as u32).wrapping_mul(16)
                                & data_mask;
                            if addr.wrapping_add(16) <= data_size {
                                let words = vf_words(&st.vf[vf_s as usize]);
                                queue_store(fields, st, addr, words, dst);
                            }
                        }
                        // upstream: ps2_vu1_lower.cpp:499-522 — DIV
                        0x38 => {
                            let fsf = ((instr >> 21) & 0x3) as usize;
                            let ftf = ((instr >> 23) & 0x3) as usize;
                            let num = normalize_operand(st.vf[vf_s as usize][fsf]);
                            let den = normalize_operand(st.vf[vf_t as usize][ftf]);
                            let mut status_di = 0u32;
                            let mut result = 0.0f32;
                            if den == 0.0 {
                                status_di = if num == 0.0 { 0x10 } else { 0x20 };
                                result = if num.is_sign_negative() != den.is_sign_negative() {
                                    -f32::MAX
                                } else {
                                    f32::MAX
                                };
                            } else {
                                result = num / den;
                            }
                            let (normalized, _ignored_flags) = normalize_result(result);
                            result = normalized;
                            queue_q(fields, result, 7, status_di);
                        }
                        // upstream: ps2_vu1_lower.cpp:523-530 — SQRT
                        0x39 => {
                            let ftf = ((instr >> 23) & 0x3) as usize;
                            let val = normalize_operand(st.vf[vf_t as usize][ftf]);
                            let status_di = if val < 0.0 { 0x10 } else { 0 };
                            queue_q(fields, val.abs().sqrt(), 7, status_di);
                        }
                        // upstream: ps2_vu1_lower.cpp:531-553 — RSQRT
                        0x3a => {
                            let fsf = ((instr >> 21) & 0x3) as usize;
                            let ftf = ((instr >> 23) & 0x3) as usize;
                            let num = normalize_operand(st.vf[vf_s as usize][fsf]);
                            let radicand = normalize_operand(st.vf[vf_t as usize][ftf]);
                            let den = radicand.abs().sqrt();
                            let mut status_di = if radicand < 0.0 { 0x10 } else { 0 };
                            let mut result = 0.0f32;
                            if den != 0.0 {
                                result = num / den;
                            } else {
                                status_di = if num == 0.0 { 0x10 } else { 0x20 };
                                result = if num.is_sign_negative() { -f32::MAX } else { f32::MAX };
                            }
                            let (normalized, _ignored_flags) = normalize_result(result);
                            result = normalized;
                            queue_q(fields, result, 13, status_di);
                        }
                        // upstream: ps2_vu1_lower.cpp:554-555 — WAITQ
                        0x3b => {}
                        // upstream: ps2_vu1_lower.cpp:556-566 — MTIR
                        0x3c => {
                            // The component is a 2-bit selector in 22:21, not
                            // a 4-bit destination mask.
                            let comp = ((instr >> 21) & 0x3) as usize;
                            let fval = st.vf[vf_s as usize][comp].to_bits();
                            if vi_t != 0 {
                                st.vi[vi_t as usize] = (fval & 0xffff) as u16 as i16 as i32;
                            }
                        }
                        // upstream: ps2_vu1_lower.cpp:567-577 — MFIR
                        0x3d => {
                            let val = (st.vi[vi_s as usize] & 0xffff) as u16 as i16 as i32;
                            let result = [f32::from_bits(val as u32); 4];
                            apply_dest(&mut st.vf[vf_t as usize], &result, dst);
                        }
                        // upstream: ps2_vu1_lower.cpp:578-599 — ILWR
                        0x3e => {
                            let addr = ((st.vi[vi_s as usize] as u16) as u32).wrapping_mul(16)
                                & data_mask;
                            if addr.wrapping_add(16) <= data_size {
                                let comp = ilw_component(dst);
                                let v = load_word(vu_data, (addr as usize) + comp * 4);
                                if vi_t != 0 {
                                    st.vi[vi_t as usize] = (v & 0xffff) as u16 as i16 as i32;
                                }
                            }
                        }
                        // upstream: ps2_vu1_lower.cpp:600-612 — ISWR
                        0x3f => {
                            let addr = ((st.vi[vi_s as usize] as u16) as u32).wrapping_mul(16)
                                & data_mask;
                            if addr.wrapping_add(16) <= data_size {
                                let val = (st.vi[vi_t as usize] & 0xffff) as u16 as u32;
                                let words = [val, val, val, val];
                                queue_store(fields, st, addr, words, dst);
                            }
                        }
                        // upstream: ps2_vu1_lower.cpp:613-624 — RNEXT
                        0x40 => {
                            let x = (st.r >> 4) & 1;
                            let y = (st.r >> 22) & 1;
                            st.r = ((st.r << 1) ^ x ^ y) & 0x007f_ffff;
                            st.r |= 0x3f80_0000;
                            let value = f32::from_bits(st.r);
                            let result = [value; 4];
                            apply_dest(&mut st.vf[vf_t as usize], &result, dst);
                        }
                        // upstream: ps2_vu1_lower.cpp:625-632 — RGET
                        0x41 => {
                            let value = f32::from_bits(st.r);
                            let result = [value; 4];
                            apply_dest(&mut st.vf[vf_t as usize], &result, dst);
                        }
                        // upstream: ps2_vu1_lower.cpp:633-640 — RINIT
                        0x42 => {
                            let component = ((instr >> 21) & 0x3) as usize;
                            let bits = st.vf[vf_s as usize][component].to_bits();
                            st.r = 0x3f80_0000 | (bits & 0x007f_ffff);
                        }
                        // upstream: ps2_vu1_lower.cpp:641-648 — RXOR
                        0x43 => {
                            let component = ((instr >> 21) & 0x3) as usize;
                            let bits = st.vf[vf_s as usize][component].to_bits();
                            st.r = 0x3f80_0000 | ((st.r ^ bits) & 0x007f_ffff);
                        }
                        // upstream: ps2_vu1_lower.cpp:649-654 — MFP
                        0x64 => {
                            let result = [st.p; 4];
                            apply_dest(&mut st.vf[vf_t as usize], &result, dst);
                        }
                        // upstream: ps2_vu1_lower.cpp:655-660 — XTOP
                        0x68 => {
                            if vi_t != 0 {
                                st.vi[vi_t as usize] = (st.top & 0x3ff) as i32;
                            }
                        }
                        // upstream: ps2_vu1_lower.cpp:661-666 — XITOP
                        0x69 => {
                            if vi_t != 0 {
                                st.vi[vi_t as usize] = (st.itop & 0x3ff) as i32;
                            }
                        }
                        // upstream: ps2_vu1_lower.cpp:667-669 — XGKICK
                        0x6c => {
                            super::exec::kickdbg::bump(&super::exec::kickdbg::FUNCT2_6C);
                            let qword_address = (st.vi[vi_s as usize] as u16) as u32;
                            start_xgkick(st, fields, vu_data, qword_address);
                        }
                        // upstream: ps2_vu1_lower.cpp:670-677 — ESADD
                        0x70 => {
                            let x = normalize_operand(st.vf[vf_s as usize][0]);
                            let y = normalize_operand(st.vf[vf_s as usize][1]);
                            let z = normalize_operand(st.vf[vf_s as usize][2]);
                            queue_p(fields, st, x * x + y * y + z * z, 11);
                        }
                        // upstream: ps2_vu1_lower.cpp:678-686 — ERSADD
                        0x71 => {
                            let x = normalize_operand(st.vf[vf_s as usize][0]);
                            let y = normalize_operand(st.vf[vf_s as usize][1]);
                            let z = normalize_operand(st.vf[vf_s as usize][2]);
                            let sum = x * x + y * y + z * z;
                            queue_p(fields, st, if sum != 0.0 { 1.0 / sum } else { sum }, 18);
                        }
                        // upstream: ps2_vu1_lower.cpp:687-694 — ELENG
                        0x72 => {
                            let x = normalize_operand(st.vf[vf_s as usize][0]);
                            let y = normalize_operand(st.vf[vf_s as usize][1]);
                            let z = normalize_operand(st.vf[vf_s as usize][2]);
                            queue_p(fields, st, (x * x + y * y + z * z).sqrt(), 18);
                        }
                        // upstream: ps2_vu1_lower.cpp:695-703 — ERLENG
                        0x73 => {
                            let x = normalize_operand(st.vf[vf_s as usize][0]);
                            let y = normalize_operand(st.vf[vf_s as usize][1]);
                            let z = normalize_operand(st.vf[vf_s as usize][2]);
                            let len = (x * x + y * y + z * z).sqrt();
                            queue_p(fields, st, if len != 0.0 { 1.0 / len } else { len }, 24);
                        }
                        // upstream: ps2_vu1_lower.cpp:704-710 — EATANxy
                        0x74 => {
                            let x = normalize_operand(st.vf[vf_s as usize][0]);
                            let y = normalize_operand(st.vf[vf_s as usize][1]);
                            queue_p(fields, st, if x != 0.0 { vu_eatan(y / x) } else { 0.0 }, 54);
                        }
                        // upstream: ps2_vu1_lower.cpp:711-717 — EATANxz
                        0x75 => {
                            let x = normalize_operand(st.vf[vf_s as usize][0]);
                            let z = normalize_operand(st.vf[vf_s as usize][2]);
                            queue_p(fields, st, if x != 0.0 { vu_eatan(z / x) } else { 0.0 }, 54);
                        }
                        // upstream: ps2_vu1_lower.cpp:718-725 — ESUM
                        0x76 => {
                            let mut sum = 0.0f32;
                            for component in 0..4usize {
                                sum += normalize_operand(st.vf[vf_s as usize][component]);
                            }
                            queue_p(fields, st, sum, 12);
                        }
                        // upstream: ps2_vu1_lower.cpp:726-739 — ERSQRT
                        0x77 => {
                            let component = ((instr >> 21) & 0x3) as usize;
                            let value = normalize_operand(st.vf[vf_s as usize][component]);
                            let mut result = value;
                            if result >= 0.0 {
                                result = result.sqrt();
                                if result != 0.0 {
                                    result = 1.0 / result;
                                }
                            }
                            queue_p(fields, st, result, 18);
                        }
                        // upstream: ps2_vu1_lower.cpp:740-746 — ESQRT
                        0x78 => {
                            let component = ((instr >> 21) & 0x3) as usize;
                            let value = normalize_operand(st.vf[vf_s as usize][component]);
                            queue_p(fields, st, if value >= 0.0 { value.sqrt() } else { value }, 12);
                        }
                        // upstream: ps2_vu1_lower.cpp:747-753 — ESIN
                        0x79 => {
                            let component = ((instr >> 21) & 0x3) as usize;
                            let value = normalize_operand(st.vf[vf_s as usize][component]);
                            queue_p(fields, st, vu_esin(value), 29);
                        }
                        // upstream: ps2_vu1_lower.cpp:754-760 — ERCPR
                        0x7a => {
                            let component = ((instr >> 21) & 0x3) as usize;
                            let value = normalize_operand(st.vf[vf_s as usize][component]);
                            queue_p(fields, st, if value != 0.0 { 1.0 / value } else { value }, 12);
                        }
                        // upstream: ps2_vu1_lower.cpp:761-762 — WAITP
                        0x7b => {}
                        // upstream: ps2_vu1_lower.cpp:763-768 — EATAN
                        0x7c => {
                            let component = ((instr >> 21) & 0x3) as usize;
                            let value = normalize_operand(st.vf[vf_s as usize][component]);
                            queue_p(fields, st, vu_eatan(value), 54);
                        }
                        // upstream: ps2_vu1_lower.cpp:769-774 — EEXP
                        0x7d => {
                            let component = ((instr >> 21) & 0x3) as usize;
                            let value = normalize_operand(st.vf[vf_s as usize][component]);
                            queue_p(fields, st, vu_eexp(value), 44);
                        }
                        // upstream: ps2_vu1_lower.cpp:775-777
                        _ => {
                            report_reserved_instruction(st, fields, false, instr);
                        }
                    }
                }
                // upstream: ps2_vu1_lower.cpp:780-783
                _ => {
                    report_reserved_instruction(st, fields, false, instr);
                }
            }
        }
        // upstream: ps2_vu1_lower.cpp:785-788
        _ => {
            report_reserved_instruction(st, fields, false, instr);
        }
    }
}
