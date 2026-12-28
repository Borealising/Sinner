//! VU1: upper stage (FMAC pipeline).
//!
//! Origin: ran-j/PS2Recomp, commit e563698 (GPL-3.0)
//!   ps2xRuntime/src/lib/vu/ps2_vu1_upper.cpp   (execUpper: ADD..MINI,
//!       i/q/acc variants, OPMULA/OPMSUB, ITOF/FTOI, ABS, CLIP)
//!   ps2xRuntime/src/lib/vu/ps2_vu1_core.cpp    (broadcast, normalizeOperand,
//!       normalizeResult, normalizeFmacResult, normalizeFmacExactResult,
//!       calculateFmacExactResult, calculateFmacProductSticky, updateFmacFlags,
//!       applyFmacDest, applyFmacDestAcc, applyDest, queueClip, vuFloatToInt)
//!
//! Entry point: `Vu1::exec_upper_fmac`, called by the execution loop
//! (`core.rs`). The name carries the `_fmac` suffix because `core.rs` still declares
//! an empty `exec_upper`: two methods of the same name in two inherent impls
//! of the same type do not compile (E0592). As soon as the stub of
//! `core.rs:98` is replaced by a call, this method can take back the name
//! `exec_upper`.
//!
//! Deliberate differences, for lack of matching fields in `Vu1` (see below):
//!   - `queueClip` writes `m_workingClip` via `pipeline::queue_clip` (the queue entry
//!     carries the working clip and is only validated after `kFmacLatency`);
//!   - `long double` (80 bits) does not exist in Rust: the exact results are
//!     computed in `f64`;
//!   - `reportReservedInstruction` has no `m_stopRequested` to write to: the
//!     case is reported on stderr under `VU_DBG` and the instruction is ignored.

use super::apply_dest;
use super::model::{FlagPipelineEntry, Vu1InterpreterFields, Vu1State, K_FMAC_LATENCY};
use super::pipeline;
use crate::{ps2_fadd, ps2_fmul, ps2_fsub};

// ---------------------------------------------------------------------------
// Field extraction (upstream: ps2_vu1_detail.h; already inlined in core.rs)
// ---------------------------------------------------------------------------

/// upstream: ps2_vu1_detail.h:DEST
#[inline]
fn dest(i: u32) -> u8 {
    ((i >> 21) & 0xf) as u8
}
/// upstream: ps2_vu1_detail.h:FT
#[inline]
fn ft(i: u32) -> u8 {
    ((i >> 16) & 0x1f) as u8
}
/// upstream: ps2_vu1_detail.h:FS
#[inline]
fn fs(i: u32) -> u8 {
    ((i >> 11) & 0x1f) as u8
}
/// upstream: ps2_vu1_detail.h:FD
#[inline]
fn fd(i: u32) -> u8 {
    ((i >> 6) & 0x1f) as u8
}

/// upstream: ps2_vu1_core.cpp:19 — field mask: x = 0x8, y = 0x4,
/// z = 0x2, w = 0x1.
#[inline]
fn lane_for_component(component: usize) -> u8 {
    1u8 << (3 - component)
}

/// upstream: ps2_vu1_upper.cpp:10 — vuFloatToInt: float -> integer conversion
/// with saturation at the int32 bounds (the VU raises no exception).
fn vu_float_to_int(value: f32, scale: f32) -> i32 {
    let scaled = value as f64 * scale as f64;
    if scaled >= i32::MAX as f64 {
        return i32::MAX;
    }
    if scaled <= i32::MIN as f64 {
        return i32::MIN;
    }
    scaled as i32
}

/// upstream: ps2_vu1_core.cpp:109 — normalizeOperand: denormals are
/// brought back to signed zero, NaN/Inf to the signed maximum.
fn fast_flags() -> bool {
    static F: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *F.get_or_init(|| std::env::var("FFX_VU_FASTFLAGS").map(|v| v != "0").unwrap_or(true))
}

fn normalize_operand(value: f32) -> f32 {
    let bits = value.to_bits();
    let exponent = (bits >> 23) & 0xFF;
    let bits = if exponent == 0 {
        bits & 0x8000_0000
    } else if exponent == 0xFF {
        (bits & 0x8000_0000) | 0x7F7F_FFFF
    } else {
        bits
    };
    f32::from_bits(bits)
}

/// upstream: ps2_vu1_core.cpp:126 — normalizeResult: returns (value, field flags).
/// The flags are Z=0x1, S=0x2, U=0x4, O=0x8.
fn normalize_result(value: f32) -> (f32, u32) {
    let bits = value.to_bits();
    let sign = bits & 0x8000_0000;
    let magnitude = bits & 0x7FFF_FFFF;
    let exponent = (bits >> 23) & 0xFF;

    let mut lane_flags: u32 = if sign != 0 { 0x2 } else { 0 };
    let mut bits = bits;
    if magnitude == 0 {
        lane_flags |= 0x1;
    } else if exponent == 0 {
        lane_flags |= 0x5;
        bits = sign;
    } else if exponent == 0xFF {
        lane_flags |= 0x8;
        bits = sign | 0x7F7F_FFFF;
    }
    (f32::from_bits(bits), lane_flags)
}

/// upstream: ps2_vu1_core.cpp:402 — normalizeFmacExactResult: normalises from the
/// exact value (0x1 Z, 0x2 S, 0x4 U, 0x8 O). `value` is only replaced in
/// the saturation / flush cases.
pub(crate) fn normalize_fmac_exact_result(value: f32, exact_result: f64) -> (f32, u8) {
    let negative = exact_result.is_sign_negative();
    let magnitude = exact_result.abs();
    let maximum = f32::MAX as f64;
    let minimum = f32::MIN_POSITIVE as f64;
    let mut flags: u8 = if negative { 0x2 } else { 0 };
    let bits: u32 = if negative { 0x8000_0000 } else { 0 };

    if magnitude == 0.0 {
        flags |= 0x1;
        (f32::from_bits(bits), flags)
    } else if magnitude > maximum {
        flags |= 0x8;
        (f32::from_bits(bits | 0x7F7F_FFFF), flags)
    } else if magnitude < minimum {
        // upstream: :423-427 — subnormal: flushed to signed zero (U+S flags).
        flags |= 0x5;
        (f32::from_bits(bits), flags)
    } else {
        (value, flags)
    }
}

impl Vu1State {
    // -----------------------------------------------------------------------
    // Etage FMAC
    // -----------------------------------------------------------------------

    /// upstream: ps2_vu1_upper.cpp:24 — execUpper. `op` = bits 5:0 of the high word.
    pub(crate) fn exec_upper_fmac(&mut self, fields: &mut Vu1InterpreterFields, upper: u32) {
        // upstream: :26 — m_currentUpperInstruction: upstream stores it, then
        // `calculateFmacExactResult` / `calculateFmacProductSticky` re-read it.
        // Here the word is passed as a parameter (same value, without mutable state).
        let dest = dest(upper);
        let ft = ft(upper);
        let fs = fs(upper);
        let fd = fd(upper);
        let op = (upper & 0x3F) as u8;

        // upstream: :37-42 — normalisation of the three sources, component by component,
        // BEFORE any computation.
        let mut vs = [0f32; 4];
        let mut vt = [0f32; 4];
        let mut acc = [0f32; 4];
        for component in 0..4usize {
            vs[component] = normalize_operand(self.vf[fs as usize][component]);
            vt[component] = normalize_operand(self.vf[ft as usize][component]);
            acc[component] = normalize_operand(self.acc[component]);
        }
        // upstream: :46-47
        let q = normalize_operand(self.q);
        let i = normalize_operand(self.i);
        let mut result = [0f32; 4];

        // upstream: :51 — decoding by bits 5:0.
        match op {
            // upstream: :53-63 — ADDbc
            0x00..=0x03 => {
                let bc = self.broadcast_lane(&vt, op & 3);
                for component in 0..4usize {
                    result[component] = ps2_fadd(vs[component], bc);
                }
                self.apply_fmac_dest(fields, upper, fd, &mut result, dest);
            }
            // upstream: :64-74 — SUBbc
            0x04..=0x07 => {
                let bc = self.broadcast_lane(&vt, op & 3);
                for component in 0..4usize {
                    result[component] = ps2_fsub(vs[component], bc);
                }
                self.apply_fmac_dest(fields, upper, fd, &mut result, dest);
            }
            // upstream: :75-85 — MADDbc
            0x08..=0x0B => {
                let bc = self.broadcast_lane(&vt, op & 3);
                for component in 0..4usize {
                    result[component] = ps2_fadd(acc[component], ps2_fmul(vs[component], bc));
                }
                self.apply_fmac_dest(fields, upper, fd, &mut result, dest);
            }
            // upstream: :86-96 — MSUBbc
            0x0C..=0x0F => {
                let bc = self.broadcast_lane(&vt, op & 3);
                for component in 0..4usize {
                    result[component] = ps2_fsub(acc[component], ps2_fmul(vs[component], bc));
                }
                self.apply_fmac_dest(fields, upper, fd, &mut result, dest);
            }
            // upstream: :97-107 — MAXbc (applyDest: no flags)
            0x10..=0x13 => {
                let bc = self.broadcast_lane(&vt, op & 3);
                for component in 0..4usize {
                    result[component] = if vs[component] > bc { vs[component] } else { bc };
                }
                apply_dest(&mut self.vf[fd as usize], &result, dest);
            }
            // upstream: :108-118 — MINIbc
            0x14..=0x17 => {
                let bc = self.broadcast_lane(&vt, op & 3);
                for component in 0..4usize {
                    result[component] = if vs[component] < bc { vs[component] } else { bc };
                }
                apply_dest(&mut self.vf[fd as usize], &result, dest);
            }
            // upstream: :119-129 — MULbc
            0x18..=0x1B => {
                let bc = self.broadcast_lane(&vt, op & 3);
                for component in 0..4usize {
                    result[component] = ps2_fmul(vs[component], bc);
                }
                self.apply_fmac_dest(fields, upper, fd, &mut result, dest);
            }
            // upstream: :130-134 — MULq
            0x1C => {
                for component in 0..4usize {
                    result[component] = ps2_fmul(vs[component], q);
                }
                self.apply_fmac_dest(fields, upper, fd, &mut result, dest);
            }
            // upstream: :135-139 — MAXi
            0x1D => {
                for component in 0..4usize {
                    result[component] = if vs[component] > i { vs[component] } else { i };
                }
                apply_dest(&mut self.vf[fd as usize], &result, dest);
            }
            // upstream: :140-144 — MULi
            0x1E => {
                for component in 0..4usize {
                    result[component] = ps2_fmul(vs[component], i);
                }
                self.apply_fmac_dest(fields, upper, fd, &mut result, dest);
            }
            // upstream: :145-149 — MINIi
            0x1F => {
                for component in 0..4usize {
                    result[component] = if vs[component] < i { vs[component] } else { i };
                }
                apply_dest(&mut self.vf[fd as usize], &result, dest);
            }
            // upstream: :150-154 — ADDq
            0x20 => {
                for component in 0..4usize {
                    result[component] = ps2_fadd(vs[component], q);
                }
                self.apply_fmac_dest(fields, upper, fd, &mut result, dest);
            }
            // upstream: :155-159 — MADDq
            0x21 => {
                for component in 0..4usize {
                    result[component] = ps2_fadd(acc[component], ps2_fmul(vs[component], q));
                }
                self.apply_fmac_dest(fields, upper, fd, &mut result, dest);
            }
            // upstream: :160-164 — ADDi
            0x22 => {
                for component in 0..4usize {
                    result[component] = ps2_fadd(vs[component], i);
                }
                self.apply_fmac_dest(fields, upper, fd, &mut result, dest);
            }
            // upstream: :165-169 — MADDi
            0x23 => {
                for component in 0..4usize {
                    result[component] = ps2_fadd(acc[component], ps2_fmul(vs[component], i));
                }
                self.apply_fmac_dest(fields, upper, fd, &mut result, dest);
            }
            // upstream: :170-174 — SUBq
            0x24 => {
                for component in 0..4usize {
                    result[component] = ps2_fsub(vs[component], q);
                }
                self.apply_fmac_dest(fields, upper, fd, &mut result, dest);
            }
            // upstream: :175-179 — MSUBq
            0x25 => {
                for component in 0..4usize {
                    result[component] = ps2_fsub(acc[component], ps2_fmul(vs[component], q));
                }
                self.apply_fmac_dest(fields, upper, fd, &mut result, dest);
            }
            // upstream: :180-184 — SUBi
            0x26 => {
                for component in 0..4usize {
                    result[component] = ps2_fsub(vs[component], i);
                }
                self.apply_fmac_dest(fields, upper, fd, &mut result, dest);
            }
            // upstream: :185-189 — MSUBi
            0x27 => {
                for component in 0..4usize {
                    result[component] = ps2_fsub(acc[component], ps2_fmul(vs[component], i));
                }
                self.apply_fmac_dest(fields, upper, fd, &mut result, dest);
            }
            // upstream: :190-194 — ADD
            0x28 => {
                for component in 0..4usize {
                    result[component] = ps2_fadd(vs[component], vt[component]);
                }
                self.apply_fmac_dest(fields, upper, fd, &mut result, dest);
            }
            // upstream: :195-199 — MADD
            0x29 => {
                for component in 0..4usize {
                    result[component] = ps2_fadd(acc[component], ps2_fmul(vs[component], vt[component]));
                }
                self.apply_fmac_dest(fields, upper, fd, &mut result, dest);
            }
            // upstream: :200-204 — MUL
            0x2A => {
                for component in 0..4usize {
                    result[component] = ps2_fmul(vs[component], vt[component]);
                }
                self.apply_fmac_dest(fields, upper, fd, &mut result, dest);
            }
            // upstream: :205-209 — MAX
            0x2B => {
                for component in 0..4usize {
                    result[component] = if vs[component] > vt[component] {
                        vs[component]
                    } else {
                        vt[component]
                    };
                }
                apply_dest(&mut self.vf[fd as usize], &result, dest);
            }
            // upstream: :210-214 — SUB
            0x2C => {
                for component in 0..4usize {
                    result[component] = ps2_fsub(vs[component], vt[component]);
                }
                self.apply_fmac_dest(fields, upper, fd, &mut result, dest);
            }
            // upstream: :215-219 — MSUB
            0x2D => {
                for component in 0..4usize {
                    result[component] = ps2_fsub(acc[component], ps2_fmul(vs[component], vt[component]));
                }
                self.apply_fmac_dest(fields, upper, fd, &mut result, dest);
            }
            // upstream: :220-226 — OPMSUB: cross product, w component = 0.
            0x2E => {
                result[0] = ps2_fsub(acc[0], ps2_fmul(vs[1], vt[2]));
                result[1] = ps2_fsub(acc[1], ps2_fmul(vs[2], vt[0]));
                result[2] = ps2_fsub(acc[2], ps2_fmul(vs[0], vt[1]));
                result[3] = 0.0;
                self.apply_fmac_dest(fields, upper, fd, &mut result, dest);
            }
            // upstream: :227-231 — MINI
            0x2F => {
                for component in 0..4usize {
                    result[component] = if vs[component] < vt[component] {
                        vs[component]
                    } else {
                        vt[component]
                    };
                }
                apply_dest(&mut self.vf[fd as usize], &result, dest);
            }
            // upstream: :237-496 — high "special" group (low op 0x3C..0x3F).
            // The real selector is not bits 5:0 alone (cf. :234-236):
            //   specialOp = (instr & 0x3) | ((instr >> 4) & 0x7C)
            // Several instructions of this group write into FT, not FD.
            0x3C..=0x3F => {
                let special_op = ((upper & 0x3) | ((upper >> 4) & 0x7C)) as u8;
                // upstream: :243
                let vt_dest = ft as usize;

                match special_op {
                    // upstream: :247-257 — ADDAbc
                    0x00..=0x03 => {
                        let bc = self.broadcast_lane(&vt, special_op & 3);
                        for component in 0..4usize {
                            result[component] = ps2_fadd(vs[component], bc);
                        }
                        self.apply_fmac_dest_acc(fields, upper, &mut result, dest);
                    }
                    // upstream: :258-268 — SUBAbc
                    0x04..=0x07 => {
                        let bc = self.broadcast_lane(&vt, special_op & 3);
                        for component in 0..4usize {
                            result[component] = ps2_fsub(vs[component], bc);
                        }
                        self.apply_fmac_dest_acc(fields, upper, &mut result, dest);
                    }
                    // upstream: :269-279 — MADDAbc
                    0x08..=0x0B => {
                        let bc = self.broadcast_lane(&vt, special_op & 3);
                        for component in 0..4usize {
                            result[component] = ps2_fadd(acc[component], ps2_fmul(vs[component], bc));
                        }
                        self.apply_fmac_dest_acc(fields, upper, &mut result, dest);
                    }
                    // upstream: :280-290 — MSUBAbc
                    0x0C..=0x0F => {
                        let bc = self.broadcast_lane(&vt, special_op & 3);
                        for component in 0..4usize {
                            result[component] = ps2_fsub(acc[component], ps2_fmul(vs[component], bc));
                        }
                        self.apply_fmac_dest_acc(fields, upper, &mut result, dest);
                    }
                    // upstream: :291-299 — ITOF0: the bits of vf[fs] are an integer.
                    0x10 => {
                        for component in 0..4usize {
                            let iv = self.vf[fs as usize][component].to_bits() as i32;
                            result[component] = iv as f32;
                        }
                        apply_dest(&mut self.vf[vt_dest], &result, dest);
                    }
                    // upstream: :300-308 — ITOF4
                    0x11 => {
                        for component in 0..4usize {
                            let iv = self.vf[fs as usize][component].to_bits() as i32;
                            result[component] = iv as f32 / 16.0;
                        }
                        apply_dest(&mut self.vf[vt_dest], &result, dest);
                    }
                    // upstream: :309-317 — ITOF12
                    0x12 => {
                        for component in 0..4usize {
                            let iv = self.vf[fs as usize][component].to_bits() as i32;
                            result[component] = iv as f32 / 4096.0;
                        }
                        apply_dest(&mut self.vf[vt_dest], &result, dest);
                    }
                    // upstream: :318-326 — ITOF15
                    0x13 => {
                        for component in 0..4usize {
                            let iv = self.vf[fs as usize][component].to_bits() as i32;
                            result[component] = iv as f32 / 32768.0;
                        }
                        apply_dest(&mut self.vf[vt_dest], &result, dest);
                    }
                    // upstream: :327-334 — FTOI0: the integer is REINTERPRETED as a
                    // float in the destination register (memcpy).
                    0x14 => {
                        for component in 0..4usize {
                            let iv = vu_float_to_int(vs[component], 1.0);
                            result[component] = f32::from_bits(iv as u32);
                        }
                        apply_dest(&mut self.vf[vt_dest], &result, dest);
                    }
                    // upstream: :335-342 — FTOI4
                    0x15 => {
                        for component in 0..4usize {
                            let iv = vu_float_to_int(vs[component], 16.0);
                            result[component] = f32::from_bits(iv as u32);
                        }
                        apply_dest(&mut self.vf[vt_dest], &result, dest);
                    }
                    // upstream: :343-350 — FTOI12
                    0x16 => {
                        for component in 0..4usize {
                            let iv = vu_float_to_int(vs[component], 4096.0);
                            result[component] = f32::from_bits(iv as u32);
                        }
                        apply_dest(&mut self.vf[vt_dest], &result, dest);
                    }
                    // upstream: :351-358 — FTOI15
                    0x17 => {
                        for component in 0..4usize {
                            let iv = vu_float_to_int(vs[component], 32768.0);
                            result[component] = f32::from_bits(iv as u32);
                        }
                        apply_dest(&mut self.vf[vt_dest], &result, dest);
                    }
                    // upstream: :359-369 — MULAbc
                    0x18..=0x1B => {
                        let bc = self.broadcast_lane(&vt, special_op & 3);
                        for component in 0..4usize {
                            result[component] = ps2_fmul(vs[component], bc);
                        }
                        self.apply_fmac_dest_acc(fields, upper, &mut result, dest);
                    }
                    // upstream: :370-374 — MULAq
                    0x1C => {
                        for component in 0..4usize {
                            result[component] = ps2_fmul(vs[component], q);
                        }
                        self.apply_fmac_dest_acc(fields, upper, &mut result, dest);
                    }
                    // upstream: :375-379 — ABS
                    0x1D => {
                        for component in 0..4usize {
                            result[component] = vs[component].abs();
                        }
                        apply_dest(&mut self.vf[vt_dest], &result, dest);
                    }
                    // upstream: :380-384 — MULAi
                    0x1E => {
                        for component in 0..4usize {
                            result[component] = ps2_fmul(vs[component], i);
                        }
                        self.apply_fmac_dest_acc(fields, upper, &mut result, dest);
                    }
                    // upstream: :385-416 — CLIP: six clipping planes, the limit
                    // comes from the w field of vf[ft]. Touches no destination register,
                    // only the CLIP queue.
                    0x1F => {
                        // upstream: :388 — raw bits of w (not normalised).
                        let w_bits = self.vf[ft as usize][3].to_bits();
                        let limit = if (w_bits & 0x7F80_0000) != 0 {
                            (w_bits & 0x7FFF_FFFF) as i32
                        } else {
                            0x007F_FFFF
                        };

                        // upstream: :391-399
                        let exceeds_clip_plane = |value: f32, sign_mask: u32| -> bool {
                            let bits = value.to_bits() ^ sign_mask;
                            (bits as i32) > limit
                        };

                        let mut flags = 0u32;
                        if exceeds_clip_plane(self.vf[fs as usize][0], 0x0000_0000) {
                            flags |= 0x01;
                        }
                        if exceeds_clip_plane(self.vf[fs as usize][0], 0x8000_0000) {
                            flags |= 0x02;
                        }
                        if exceeds_clip_plane(self.vf[fs as usize][1], 0x0000_0000) {
                            flags |= 0x04;
                        }
                        if exceeds_clip_plane(self.vf[fs as usize][1], 0x8000_0000) {
                            flags |= 0x08;
                        }
                        if exceeds_clip_plane(self.vf[fs as usize][2], 0x0000_0000) {
                            flags |= 0x10;
                        }
                        if exceeds_clip_plane(self.vf[fs as usize][2], 0x8000_0000) {
                            flags |= 0x20;
                        }
                        // upstream: :414 — queueClip(flags)
                        pipeline::queue_clip(fields, self, flags);
                    }
                    // upstream: :417-421 — ADDAq
                    0x20 => {
                        for component in 0..4usize {
                            result[component] = ps2_fadd(vs[component], q);
                        }
                        self.apply_fmac_dest_acc(fields, upper, &mut result, dest);
                    }
                    // upstream: :422-426 — MADDAq
                    0x21 => {
                        for component in 0..4usize {
                            result[component] = ps2_fadd(acc[component], ps2_fmul(vs[component], q));
                        }
                        self.apply_fmac_dest_acc(fields, upper, &mut result, dest);
                    }
                    // upstream: :427-431 — ADDAi
                    0x22 => {
                        for component in 0..4usize {
                            result[component] = ps2_fadd(vs[component], i);
                        }
                        self.apply_fmac_dest_acc(fields, upper, &mut result, dest);
                    }
                    // upstream: :432-436 — MADDAi
                    0x23 => {
                        for component in 0..4usize {
                            result[component] = ps2_fadd(acc[component], ps2_fmul(vs[component], i));
                        }
                        self.apply_fmac_dest_acc(fields, upper, &mut result, dest);
                    }
                    // upstream: :437-441 — SUBAq
                    0x24 => {
                        for component in 0..4usize {
                            result[component] = ps2_fsub(vs[component], q);
                        }
                        self.apply_fmac_dest_acc(fields, upper, &mut result, dest);
                    }
                    // upstream: :442-446 — MSUBAq
                    0x25 => {
                        for component in 0..4usize {
                            result[component] = ps2_fsub(acc[component], ps2_fmul(vs[component], q));
                        }
                        self.apply_fmac_dest_acc(fields, upper, &mut result, dest);
                    }
                    // upstream: :447-451 — SUBAi
                    0x26 => {
                        for component in 0..4usize {
                            result[component] = ps2_fsub(vs[component], i);
                        }
                        self.apply_fmac_dest_acc(fields, upper, &mut result, dest);
                    }
                    // upstream: :452-456 — MSUBAi
                    0x27 => {
                        for component in 0..4usize {
                            result[component] = ps2_fsub(acc[component], ps2_fmul(vs[component], i));
                        }
                        self.apply_fmac_dest_acc(fields, upper, &mut result, dest);
                    }
                    // upstream: :457-461 — ADDA
                    0x28 => {
                        for component in 0..4usize {
                            result[component] = ps2_fadd(vs[component], vt[component]);
                        }
                        self.apply_fmac_dest_acc(fields, upper, &mut result, dest);
                    }
                    // upstream: :462-466 — MADDA
                    0x29 => {
                        for component in 0..4usize {
                            result[component] =
                                ps2_fadd(acc[component], ps2_fmul(vs[component], vt[component]));
                        }
                        self.apply_fmac_dest_acc(fields, upper, &mut result, dest);
                    }
                    // upstream: :467-471 — MULA
                    0x2A => {
                        for component in 0..4usize {
                            result[component] = ps2_fmul(vs[component], vt[component]);
                        }
                        self.apply_fmac_dest_acc(fields, upper, &mut result, dest);
                    }
                    // upstream: :472-476 — SUBA
                    0x2C => {
                        for component in 0..4usize {
                            result[component] = ps2_fsub(vs[component], vt[component]);
                        }
                        self.apply_fmac_dest_acc(fields, upper, &mut result, dest);
                    }
                    // upstream: :477-481 — MSUBA
                    0x2D => {
                        for component in 0..4usize {
                            result[component] =
                                ps2_fsub(acc[component], ps2_fmul(vs[component], vt[component]));
                        }
                        self.apply_fmac_dest_acc(fields, upper, &mut result, dest);
                    }
                    // upstream: :482-488 — OPMULA: without the accumulator.
                    0x2E => {
                        result[0] = ps2_fmul(vs[1], vt[2]);
                        result[1] = ps2_fmul(vs[2], vt[0]);
                        result[2] = ps2_fmul(vs[0], vt[1]);
                        result[3] = 0.0;
                        self.apply_fmac_dest_acc(fields, upper, &mut result, dest);
                    }
                    // upstream: :489-491 — 0x2F and 0x30: NOP.
                    0x2F | 0x30 => {}
                    // upstream: :492-494 — reserved instruction.
                    _ => self.report_reserved_instruction(upper),
                }
            }
            // upstream: :498-505 — 0x30..0x3B (and everything else): reserved.
            _ => self.report_reserved_instruction(upper),
        }
    }

    /// upstream: ps2_vu1_core.cpp:543 — applyFmacDest: normalises the result,
    /// updates the flags, then only writes the fields of the DEST mask.
    fn apply_fmac_dest(
        &mut self,
        fields: &mut Vu1InterpreterFields,
        upper: u32,
        fd: u8,
        result: &mut [f32; 4],
        dest: u8,
    ) {
        let lane_flags = self.normalize_fmac_result(upper, result, dest);
        let extra_sticky = self.calculate_fmac_product_sticky(upper, dest);
        self.update_fmac_flags(fields, &lane_flags, dest, extra_sticky);
        apply_dest(&mut self.vf[fd as usize], result, dest);
    }

    /// upstream: ps2_vu1_core.cpp:551 — applyFmacDestAcc: same thing, but the
    /// destination is the accumulator.
    fn apply_fmac_dest_acc(
        &mut self,
        fields: &mut Vu1InterpreterFields,
        upper: u32,
        result: &mut [f32; 4],
        dest: u8,
    ) {
        let lane_flags = self.normalize_fmac_result(upper, result, dest);
        let extra_sticky = self.calculate_fmac_product_sticky(upper, dest);
        self.update_fmac_flags(fields, &lane_flags, dest, extra_sticky);
        apply_dest(&mut self.acc, result, dest);
    }

    /// upstream: ps2_vu1_core.cpp:104 — broadcast: component chosen by BC,
    /// renormalised.
    ///
    /// upstream: ps2_vu1_upper.cpp:58 — `broadcast(vt, op & 3)`.
    fn broadcast_lane(&self, vf: &[f32; 4], bc: u8) -> f32 {
        normalize_operand(vf[(bc & 3) as usize])
    }

    /// upstream: ps2_vu1_core.cpp:197 — normalizeFmacResult.
    pub(crate) fn normalize_fmac_result(&self, upper: u32, result: &mut [f32; 4], dest: u8) -> [u8; 4] {
        let mut lane_flags = [0u8; 4];
        for component in 0..4usize {
            lane_flags[component] = 0;
            if dest & lane_for_component(component) == 0 {
                continue;
            }

            // Fast path (07/12): normal result far from the edges (exponent 2..=253) =>
            // neither zero, nor subnormal, nor saturation possible: flags = sign only, value
            // unchanged, identical to normalize_fmac_exact_result / normalize_result without the
            // exact recomputation in f64. FFX_VU_FASTFLAGS=0 turns it off (A/B).
            if fast_flags() {
                let bits = result[component].to_bits();
                let e = (bits >> 23) & 0xFF;
                if (2..=253).contains(&e) {
                    lane_flags[component] = if bits >> 31 != 0 { 0x2 } else { 0 };
                    continue;
                }
            }
            if let Some(exact_result) = self.calculate_fmac_exact_result(upper, component) {
                let (value, flags) = normalize_fmac_exact_result(result[component], exact_result);
                result[component] = value;
                lane_flags[component] = flags;
                continue;
            }

            let (value, flags) = normalize_result(result[component]);
            result[component] = value;
            lane_flags[component] = flags as u8;
        }
        lane_flags
    }

    /// upstream: ps2_vu1_core.cpp:219 — calculateFmacExactResult: recomputes the
    /// component at exact precision (here f64) to decide the flush and
    /// the saturation. `None` = component not covered (the caller falls back to
    /// `normalizeResult`).
    fn calculate_fmac_exact_result(&self, upper: u32, component: usize) -> Option<f64> {
        let op = (upper & 0x3F) as u8;
        let special = if op >= 0x3C {
            ((upper & 3) | ((upper >> 4) & 0x7C)) as u8
        } else {
            0xFF
        };
        let fs = fs(upper) as usize;
        let ft = ft(upper) as usize;

        // upstream: :230-248
        let operand = |value: f32| normalize_operand(value) as f64;
        let vs = |lane: usize| operand(self.vf[fs][lane]);
        let vt = |lane: usize| operand(self.vf[ft][lane]);
        let acc = |lane: usize| operand(self.acc[lane]);
        let q = operand(self.q);
        let i = operand(self.i);

        if op < 0x3C {
            if op <= 0x03 {
                return Some(vs(component) + vt((op & 3) as usize));
            } else if op <= 0x07 {
                return Some(vs(component) - vt((op & 3) as usize));
            } else if op <= 0x0B {
                return Some(acc(component) + vs(component) * vt((op & 3) as usize));
            } else if op <= 0x0F {
                return Some(acc(component) - vs(component) * vt((op & 3) as usize));
            } else if (0x18..=0x1B).contains(&op) {
                return Some(vs(component) * vt((op & 3) as usize));
            }
            return match op {
                0x1C => Some(vs(component) * q),
                0x1E => Some(vs(component) * i),
                0x20 => Some(vs(component) + q),
                0x21 => Some(acc(component) + vs(component) * q),
                0x22 => Some(vs(component) + i),
                0x23 => Some(acc(component) + vs(component) * i),
                0x24 => Some(vs(component) - q),
                0x25 => Some(acc(component) - vs(component) * q),
                0x26 => Some(vs(component) - i),
                0x27 => Some(acc(component) - vs(component) * i),
                0x28 => Some(vs(component) + vt(component)),
                0x29 => Some(acc(component) + vs(component) * vt(component)),
                0x2A => Some(vs(component) * vt(component)),
                0x2C => Some(vs(component) - vt(component)),
                0x2D => Some(acc(component) - vs(component) * vt(component)),
                // upstream: :311-319 — OPMSUB: cross product.
                0x2E => {
                    const LEFT: [usize; 4] = [1, 2, 0, 3];
                    const RIGHT: [usize; 4] = [2, 0, 1, 3];
                    if component == 3 {
                        Some(0.0)
                    } else {
                        Some(acc(component) - vs(LEFT[component]) * vt(RIGHT[component]))
                    }
                }
                // upstream: :320-321 — not covered.
                _ => None,
            };
        }

        // upstream: :327-398 — special group.
        if special <= 0x03 {
            return Some(vs(component) + vt((special & 3) as usize));
        } else if special <= 0x07 {
            return Some(vs(component) - vt((special & 3) as usize));
        } else if special <= 0x0B {
            return Some(acc(component) + vs(component) * vt((special & 3) as usize));
        } else if special <= 0x0F {
            return Some(acc(component) - vs(component) * vt((special & 3) as usize));
        } else if (0x18..=0x1B).contains(&special) {
            return Some(vs(component) * vt((special & 3) as usize));
        }
        match special {
            0x1C => Some(vs(component) * q),
            0x1E => Some(vs(component) * i),
            0x20 => Some(vs(component) + q),
            0x21 => Some(acc(component) + vs(component) * q),
            0x22 => Some(vs(component) + i),
            0x23 => Some(acc(component) + vs(component) * i),
            0x24 => Some(vs(component) - q),
            0x25 => Some(acc(component) - vs(component) * q),
            0x26 => Some(vs(component) - i),
            0x27 => Some(acc(component) - vs(component) * i),
            0x28 => Some(vs(component) + vt(component)),
            0x29 => Some(acc(component) + vs(component) * vt(component)),
            0x2A => Some(vs(component) * vt(component)),
            0x2C => Some(vs(component) - vt(component)),
            0x2D => Some(acc(component) - vs(component) * vt(component)),
            // upstream: :386-394 — OPMULA (without accumulator).
            0x2E => {
                const LEFT: [usize; 4] = [1, 2, 0, 3];
                const RIGHT: [usize; 4] = [2, 0, 1, 3];
                if component == 3 {
                    Some(0.0)
                } else {
                    Some(vs(LEFT[component]) * vt(RIGHT[component]))
                }
            }
            // upstream: :395-396 — not covered.
            _ => None,
        }
    }

    /// upstream: ps2_vu1_core.cpp:432 — calculateFmacProductSticky: flags
    /// accumulated by the products of the multiply-add instructions.
    pub(crate) fn calculate_fmac_product_sticky(&self, upper: u32, dest: u8) -> u32 {
        let op = (upper & 0x3F) as u8;
        let special = if op >= 0x3C {
            ((upper & 3) | ((upper >> 4) & 0x7C)) as u8
        } else {
            0xFF
        };
        // upstream: :438-446
        let product_sum = (0x08..=0x0F).contains(&op)
            || op == 0x21
            || op == 0x23
            || op == 0x25
            || op == 0x27
            || op == 0x29
            || op == 0x2D
            || op == 0x2E
            || (0x08..=0x0F).contains(&special)
            || special == 0x21
            || special == 0x23
            || special == 0x25
            || special == 0x27
            || special == 0x29
            || special == 0x2D;
        if !product_sum {
            return 0;
        }

        let fs = fs(upper) as usize;
        let ft = ft(upper) as usize;
        let mut extra_sticky = 0u32;
        for component in 0..4usize {
            if dest & lane_for_component(component) == 0 {
                continue;
            }
            // upstream: :454-455
            const CROSS_LEFT: [usize; 4] = [1, 2, 0, 3];
            const CROSS_RIGHT: [usize; 4] = [2, 0, 1, 3];
            let left_component = if op == 0x2E {
                CROSS_LEFT[component]
            } else {
                component
            };
            let left = normalize_operand(self.vf[fs][left_component]);

            // upstream: :458-478 — selection of the second operand.
            let right = if (0x08..=0x0F).contains(&op) || (0x08..=0x0F).contains(&special) {
                let bc = if (0x08..=0x0F).contains(&op) { op } else { special };
                normalize_operand(self.vf[ft][(bc & 3) as usize])
            } else if op == 0x21 || op == 0x25 || special == 0x21 || special == 0x25 {
                normalize_operand(self.q)
            } else if op == 0x23 || op == 0x27 || special == 0x23 || special == 0x27 {
                normalize_operand(self.i)
            } else if op == 0x2E {
                normalize_operand(self.vf[ft][CROSS_RIGHT[component]])
            } else {
                normalize_operand(self.vf[ft][component])
            };

            // upstream: :480-486
            let product = ps2_fmul(left, right);
            let exact_product = left as f64 * right as f64;
            let (_, product_flags) = normalize_fmac_exact_result(product, exact_product);
            extra_sticky |= (product_flags & 0xF) as u32;
        }
        extra_sticky
    }

    /// upstream: ps2_vu1_core.cpp:491 — updateFmacFlags: builds the MAC and
    /// STATUS words, then places them in the flag queue (FMAC latency).
    ///
    /// The validation formula (current Z/S/U/O + sticky) is that of
    /// `commitReadyPipelines` (:752-758); it is applied by the commit
    /// when `ready_cycle` is reached, not here.
    fn update_fmac_flags(
        &mut self,
        fields: &mut Vu1InterpreterFields,
        lane_flags: &[u8; 4],
        dest: u8,
        extra_sticky: u32,
    ) {
        if dest == 0 {
            return;
        }

        let mut mac = 0u32;
        let mut status = 0u32;
        // upstream: :499-515
        for component in 0..4usize {
            let lane = lane_for_component(component);
            if dest & lane == 0 {
                continue;
            }
            let flags = lane_flags[component] as u32;
            if flags & 0x1 != 0 {
                mac |= lane as u32;
            }
            if flags & 0x2 != 0 {
                mac |= (lane as u32) << 4;
            }
            if flags & 0x4 != 0 {
                mac |= (lane as u32) << 8;
            }
            if flags & 0x8 != 0 {
                mac |= (lane as u32) << 12;
            }
            status |= flags;
        }

        // upstream: :517-531 — queue entry: MAC, STATUS and sticky bits, visible
        // after `kFmacLatency` cycles.
        let cycle = fields.cycle;
        for entry in fields.flag_pipeline.iter_mut() {
            if !entry.valid {
                *entry = FlagPipelineEntry::default();
                entry.valid = true;
                entry.issue_cycle = cycle;
                entry.ready_cycle = cycle + K_FMAC_LATENCY as u64;
                fields.next_ready = fields.next_ready.min(entry.ready_cycle);
            fields.nr[0] = fields.nr[0].min(entry.ready_cycle);
                entry.mac = mac;
                entry.writes_mac = true;
                // upstream: :756-757 — current Z/S/U/O in bits 3:0, and the
                // same value OR-ed into the sticky flags by the commit.
                entry.status = status & 0xF;
                entry.extra_sticky = extra_sticky;
                entry.writes_status = true;
                return;
            }
        }
        // upstream: :533 — queue full.
        self.report_reserved_instruction(0xFFFF_FFF4);
    }

    /// upstream: ps2_vu1_core.cpp:1575 — reportReservedInstruction. Upstream raises
    /// an error and sets `m_stopRequested`; `Vu1` does not have this flag, so we
    /// only report it (same trace as `core.rs`).
    fn report_reserved_instruction(&mut self, instruction: u32) {
        if std::env::var_os("VU_DBG").is_some() {
            eprintln!(
                "[VU1 reserved upper] cycle={} pc=0x{:04x} instruction=0x{instruction:08x}",
                self.cycles, self.pc
            );
        }
    }
}

/// Entry of the upper stage, signature expected by `exec::run`
/// (`ps2_vu1_core.cpp:1693`: `execUpper(m_decodedUpper)`).
///
/// The FMAC stage places its flags (MAC/STATUS) and those of CLIP in the single
/// scheduler queue: `fields` is needed for the current cycle.
pub fn exec_upper(st: &mut Vu1State, fields: &mut Vu1InterpreterFields, upper: u32) {
    st.exec_upper_fmac(fields, upper);
}
