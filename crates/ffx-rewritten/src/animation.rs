//! Character animation (modules `ch_10AD70.c` / `ch_111B50.c`) in native Rust.
//!
//! Bit-for-bit contract with the recompiled version (`fns_*`): same bytes written, same observable registers,
//! same `fcr31` and calls. Memory accesses are done in the order of the original (the zones may overlap).

use crate::matrices::{apply, write_value, identity, read_matrix, product, rotation_x, rotation_y, rotation_z, special_value, transform};
use crate::regs::*;
use crate::{Ctx, Rewritten};
use ps2_rt::{ps2_fadd, ps2_fdiv, ps2_fmul, ps2_fsub};

pub static TABLE: &[Rewritten] = &[
    Rewritten { address_value: 0x0010_8290, name_value: "Ch_CalcElement", f: compute_element },
    Rewritten { address_value: 0x0011_2100, name_value: "SG_StepChannels", f: advance_curves },
    Rewritten { address_value: 0x0011_2490, name_value: "Ch_MotionCalcHokan", f: interpole_movement },
    Rewritten { address_value: 0x0011_28f0, name_value: "Ch_MotionApply", f: apply_movement },
    Rewritten { address_value: 0x0011_2b60, name_value: "Ch_AnimCopy2", f: copy_animation },
    Rewritten { address_value: 0x0026_bf18, name_value: "pppGetRotMatrixXYZ", f: rotation_xyz },
];

/// `c.lt.s` comparison (a < b): updates the condition bit of `fcr31` as the original does.
/// Uses f0 / f1, temporaries not observed by the caller.
#[inline(always)]
fn lower_value(c: &mut Ctx, a: f32, b: f32) -> bool {
    c.set_fbits(0, a.to_bits());
    c.set_fbits(1, b.to_bits());
    c.fcmp_s(0x34, 0, 1)
}

/// Float read from memory (`lwc1`).
#[inline(always)]
fn float(c: &Ctx, address_value: u32) -> f32 {
    f32::from_bits(c.lw(address_value))
}

// ------------------------------------------------------------------ Ch_AnimCopy2

/// Fields of the character structure (`Chr`).
const CHR_HEADER_ANIM: u32 = 0x1cc;
const CHR_ANIM: u32 = 0x1d0;
const CHR_OS: u32 = 0x320;
const CHR_CHANNELS: u32 = 0x754;
const CHR_TABLE_OS: u32 = 0x764;
/// Size of an output bone (`CHR_OS`) and of a block of nine animated channels (`CHR_CHANNELS`).
const OS_SIZE: u32 = 0x140;
const CHANNELS_SIZE: u32 = 0x168;
/// One channel: 16-bit integer value and, 6 bytes further, a "to copy" flag.
const CHANNEL_STEP: u32 = 0x28;
const FIRST_VALUE: u32 = 0x1e;
const FIRST_FLAG: u32 = 0x24;
/// Entry of `CHR_TABLE_OS`: bone ignored.
const OS_ABSENT: u32 = 0xffff;

/// Constants (relative to gp) that bring the angle of an axis back into its interval.
struct Fallback {
    /// High bound, also the scale factor of the integer value (pi).
    top_value: u32,
    /// Subtracts as long as the angle exceeds `top_value`.
    less_step: u32,
    /// Lower bound (-pi).
    bottom: u32,
    /// Adds as long as the angle is below `bottom`.
    plus_step: u32,
    /// PS2 addresses of the two fallback loops (instruction budget).
    loop_less: u32,
    loop_plus: u32,
}

/// The three rotations: channels 0 to 2, outputs os+0xf0 / 0xf4 / 0xf8.
const ROTATIONS: [Fallback; 3] = [
    Fallback { top_value: 0xffff_824c, less_step: 0xffff_8250, bottom: 0xffff_8254, plus_step: 0xffff_8258, loop_less: 0x0011_2c18, loop_plus: 0x0011_2c58 },
    Fallback { top_value: 0xffff_825c, less_step: 0xffff_8260, bottom: 0xffff_8264, plus_step: 0xffff_8268, loop_less: 0x0011_2cc0, loop_plus: 0x0011_2cf8 },
    Fallback { top_value: 0xffff_826c, less_step: 0xffff_8270, bottom: 0xffff_8274, plus_step: 0xffff_8278, loop_less: 0x0011_2d58, loop_plus: 0x0011_2d90 },
];
const ROTATION_OUTPUT: u32 = 0xf0;
/// Channels 3 to 5: translations (scale specific to the animation).
const TRANSLATION_OUTPUT: u32 = 0x100;
/// Channels 6 to 8: scales (1/4096).
const SCALE_OUTPUT: u32 = 0x110;
const ON_2048: f32 = 1.0 / 2048.0;
const ON_4096: f32 = 1.0 / 4096.0;

/// Role: one bone rotation (integer value -> radians folded into [-pi, pi]).
/// Inputs: addresses of the value, of the flag (already non-zero) and of the output. Output: false if the instruction budget
/// is used up in a fallback loop (the original then abandons the function).
fn copy_rotation(c: &mut Ctx, value: u32, flag: u32, output: u32, fallback: &Fallback) -> bool {
    let gp = c.u32(GP);
    let integer = c.lh(value) as i32 as f32;
    let top_value = float(c, gp.wrapping_add(fallback.top_value));
    let mut angle = ps2_fmul(ps2_fmul(integer, top_value), ON_2048);
    let mut exceeds = lower_value(c, top_value, angle);
    c.wb(flag, 0);
    while exceeds {
        if !c.tick_front(fallback.loop_less, 1) {
            return false;
        }
        angle = ps2_fsub(angle, float(c, gp.wrapping_add(fallback.less_step)));
        exceeds = lower_value(c, top_value, angle);
    }
    let bottom = float(c, gp.wrapping_add(fallback.bottom));
    let mut under_value = lower_value(c, angle, bottom);
    if under_value {
        let step = float(c, gp.wrapping_add(fallback.plus_step));
        while under_value {
            if !c.tick_front(fallback.loop_plus, 1) {
                return false;
            }
            angle = ps2_fadd(angle, step);
            under_value = lower_value(c, angle, bottom);
        }
    }
    c.ww(output, angle.to_bits());
    true
}

/// Role: `Ch_AnimCopy2(chr)` — copies the marked animation channels to the bones, and clears their mark.
/// Inputs: a0 = chr. Outputs: bones (`chr+0x320`), channel flags; v0 as in the original (0, or 2 x the
/// number of bones walked when the index table is exhausted). Origin: 0x00112b60.
fn copy_animation(c: &mut Ctx) {
    let chr = c.u32(A0);
    let anim = c.lw(chr.wrapping_add(CHR_ANIM));
    let mut table = c.lw(chr.wrapping_add(CHR_TABLE_OS));
    let translation_scale = float(c, anim.wrapping_add(0x38));
    let mut channels = c.lw(chr.wrapping_add(CHR_CHANNELS));
    let inputs_table_count = if table != 0 { c.lhu(table.wrapping_add(2)) } else { 0 };
    let mut header = c.lw(chr.wrapping_add(CHR_HEADER_ANIM));
    if c.lhu(header.wrapping_add(0xa)) == 0 || (table != 0 && inputs_table_count == 0) {
        return return_value_value(c, 0);
    }
    let mut i = 0u32;
    loop {
        // Target bone: direct, or through the index table.
        let os = if table != 0 { c.lhu(table.wrapping_add(i << 1).wrapping_add(8)) } else { i };
        if table == 0 || os != OS_ABSENT {
            let output = c.lw(chr.wrapping_add(CHR_OS)).wrapping_add(os.wrapping_mul(OS_SIZE));
            let value = |k: u32| channels.wrapping_add(FIRST_VALUE + CHANNEL_STEP * k);
            let flag = |k: u32| channels.wrapping_add(FIRST_FLAG + CHANNEL_STEP * k);

            for k in 0..3u32 {
                if c.lb(flag(k)) != 0 {
                    let dest = output.wrapping_add(ROTATION_OUTPUT + 4 * k);
                    if !copy_rotation(c, value(k), flag(k), dest, &ROTATIONS[k as usize]) {
                        return return_value(c);
                    }
                }
            }
            for k in 3..6u32 {
                if c.lb(flag(k)) != 0 {
                    let integer = c.lh(value(k)) as i32 as f32;
                    c.wb(flag(k), 0);
                    let v = ps2_fmul(integer, translation_scale);
                    c.ww(output.wrapping_add(TRANSLATION_OUTPUT + 4 * (k - 3)), v.to_bits());
                }
            }
            for k in 6..8u32 {
                if c.lb(flag(k)) != 0 {
                    let integer = c.lh(value(k)) as i32 as f32;
                    c.wb(flag(k), 0);
                    let v = ps2_fmul(integer, ON_4096);
                    c.ww(output.wrapping_add(SCALE_OUTPUT + 4 * (k - 6)), v.to_bits());
                }
            }
            // Last channel: the header is read again BEFORE the output is written.
            if c.lb(flag(8)) != 0 {
                let integer = c.lh(value(8)) as i32 as f32;
                c.wb(flag(8), 0);
                header = c.lw(chr.wrapping_add(CHR_HEADER_ANIM));
                let v = ps2_fmul(integer, ON_4096);
                c.ww(output.wrapping_add(SCALE_OUTPUT + 8), v.to_bits());
            } else {
                header = c.lw(chr.wrapping_add(CHR_HEADER_ANIM));
            }
        }
        channels = channels.wrapping_add(CHANNELS_SIZE);
        let os_count = c.lhu(header.wrapping_add(0xa));
        i += 1;
        if i >= os_count {
            return return_value_value(c, 0);
        }
        table = c.lw(chr.wrapping_add(CHR_TABLE_OS));
        if table != 0 && i >= inputs_table_count {
            return return_value_value(c, i << 1);
        }
    }
}

// ------------------------------------------------------------------ SG_StepChannels

/// Head of the list of active curves in `Chr`.
const CHR_CURVES: u32 = 0x758;
/// Fields of a curve (`ChrFcurve`).
const NEXT_CURVE: u32 = 0x0;
const CURVE_REPETITIONS: u32 = 0x6;
const CURVE_CURSOR: u32 = 0xc;
const CURVE_DELTA: u32 = 0x14;
const CURVE_VALUE: u32 = 0x16;
const PREVIOUS_CURVE: u32 = 0x18;
/// Command byte: bit 7 = command (otherwise signed delta on 7 bits), bit 6 = long delta, bits 0-5 = value.
const COMMAND: u32 = 0x80;
const COMMAND_DELTA_LONG: u32 = 0x40;
const COMMAND_VALUE: u32 = 0x3f;

/// Role: decode one compressed step of a curve, then integrate the value.
/// Inputs: address of the curve. Output: new 32-bit value (untruncated sum, left in v0).
#[inline]
fn advance_step(c: &mut Ctx, curve: u32) -> u32 {
    let repetitions = c.lhu(curve.wrapping_add(CURVE_REPETITIONS));
    if repetitions != 0 {
        c.wh(curve.wrapping_add(CURVE_REPETITIONS), (repetitions - 1) as u16);
    } else {
        let cursor = c.lw(curve.wrapping_add(CURVE_CURSOR));
        let byte = c.lb(cursor);
        let next_here = cursor.wrapping_add(1);
        c.ww(curve.wrapping_add(CURVE_CURSOR), next_here);
        if byte & COMMAND == 0 {
            // Signed delta on 7 bits.
            let delta = ((byte << 25) as i32) >> 25;
            c.wh(curve.wrapping_add(CURVE_DELTA), delta as u16);
        } else if byte & COMMAND_DELTA_LONG == 0 {
            // The current delta repeats.
            c.wh(curve.wrapping_add(CURVE_REPETITIONS), (byte & COMMAND_VALUE) as u16);
        } else {
            let strong = c.lb(next_here);
            c.ww(curve.wrapping_add(CURVE_CURSOR), next_here.wrapping_add(1));
            let delta = (byte & COMMAND_VALUE) | (strong << 6);
            c.wh(curve.wrapping_add(CURVE_DELTA), delta as u16);
        }
    }
    let previous = c.lhu(curve.wrapping_add(CURVE_VALUE));
    let delta = c.lhu(curve.wrapping_add(CURVE_DELTA));
    c.wh(curve.wrapping_add(PREVIOUS_CURVE), previous as u16);
    let value = previous.wrapping_add(delta);
    c.wh(curve.wrapping_add(CURVE_VALUE), value as u16);
    value
}

/// Role: `SG_StepChannels(chr, step)` — advances all the active curves of the character by `step` images.
/// Inputs: a0 = chr, a1 = step. Outputs: curves updated; v0 = last sum (unchanged if nothing
/// is advanced). Origin: 0x00112100.
fn advance_curves(c: &mut Ctx) {
    let step = c.i64(A1);
    let mut curve = c.lw(c.u32(A0).wrapping_add(CHR_CURVES));
    while curve != 0 {
        if !c.tick_front(0x0011_2110, 1) {
            break;
        }
        // The next one is read BEFORE the writes to the curve.
        let next = c.lw(curve.wrapping_add(NEXT_CURVE));
        if step > 0 {
            let mut done_value = 0i32;
            loop {
                if !c.tick_front(0x0011_2120, 1) {
                    return return_value(c);
                }
                let value = advance_step(c, curve);
                c.set32(V0, value);
                done_value = done_value.wrapping_add(1);
                if done_value as i64 >= step {
                    break;
                }
            }
        }
        curve = next;
    }
    return_value(c)
}

// ------------------------------------------------------------------ Ch_MotionCalcHokan

/// 64-bit flags of the character.
const CHR_FLAGS: u32 = 0x1a0;
/// Bit 16: the transition applies to the active curves (otherwise to the channels of all the bones).
const FLAG_HOKAN_CURVES: u64 = 1 << 16;
/// In a curve: type (non-zero = angle); target value and start value of the transition; mark.
const CURVE_IS_ANGLE: u32 = 0x5;
const CURVE_HOKAN_DEPART: u32 = 0x1c;
const CURVE_HOKAN_TARGET: u32 = 0x1e;
const CURVE_MARK: u32 = 0x24;
/// Same pair in a channel block (channel 0), and the channel's flag.
const CHANNEL_DEPART: u32 = 0x1c;
const CHANNEL_TARGET: u32 = 0x1e;
/// One turn = 4096 angle units.
const TURN: u32 = 0x1000;
const HALF_TURN: u32 = 0x800;

/// Role: signed integer quotient by the number of remaining images (a1), like `div` + `mflo` of the R5900
/// (`break` if the divisor is zero). Input: dividend. Output: LO 32 bits.
#[inline]
fn divide_per_images(c: &mut Ctx, dividend: u32) -> u32 {
    if c.u64(A1) == 0 {
        c.breakpoint();
    }
    let images = c.i32(A1);
    let dividend = dividend as i32;
    if images == 0 {
        if dividend >= 0 { u32::MAX } else { 1 }
    } else {
        dividend.wrapping_div(images) as u32
    }
}

/// Role: one transition step of an angle, by the shortest path.
/// Inputs: target angle and start angle (sign-extended 16 bits). Outputs: (new target value,
/// value left in v0 by the original).
#[inline]
fn angle_step(c: &mut Ctx, target_value: u32, depart: u32) -> (u32, u32) {
    let target_value = target_value & (TURN - 1);
    let gap = target_value.wrapping_sub(depart) & (TURN - 1);
    if gap == 0 {
        (target_value, 1)
    } else if gap < HALF_TURN {
        let q = divide_per_images(c, gap);
        (target_value.wrapping_sub(q), q)
    } else {
        let q = divide_per_images(c, TURN - gap);
        (target_value.wrapping_add(q), q)
    }
}

/// Role: transition of the active curves (the "curves" branch). Inputs: first curve.
/// Outputs: target values brought closer to the start, marks set; v0 as in the original.
fn interpole_curves(c: &mut Ctx, mut curve: u32) {
    while curve != 0 {
        if !c.tick_front(0x0011_24c0, 1) {
            return;
        }
        let target_value = curve.wrapping_add(CURVE_HOKAN_TARGET);
        if c.lb(curve.wrapping_add(CURVE_IS_ANGLE)) != 0 {
            let aimed = c.lh(target_value);
            let depart = c.lh(curve.wrapping_add(CURVE_HOKAN_DEPART));
            let (value, v0) = angle_step(c, aimed, depart);
            c.set32(V0, v0);
            c.wh(target_value, value as u16);
        } else {
            let depart = c.lh(curve.wrapping_add(CURVE_HOKAN_DEPART));
            let gap = depart.wrapping_sub(c.lh(target_value));
            let aimed = c.lhu(target_value);
            if gap != 0 {
                let value = aimed.wrapping_add(divide_per_images(c, gap));
                c.set32(V0, value);
                c.wh(target_value, value as u16);
            } else {
                c.set32(V0, 0);
            }
        }
        c.wb(curve.wrapping_add(CURVE_MARK), 1);
        curve = c.lw(curve);
    }
}

/// Role: transition of the nine channels of a bone (3 angles then 6 linear values). Input: channel block.
/// Each angle is written only after reading the next channel, as in the original.
fn interpole_block(c: &mut Ctx, channels: u32) {
    let depart = |k: u32| channels.wrapping_add(CHANNEL_DEPART + CHANNEL_STEP * k);
    let target_value = |k: u32| channels.wrapping_add(CHANNEL_TARGET + CHANNEL_STEP * k);

    let mut aimed = c.lh(target_value(0));
    let mut origin = c.lh(depart(0));
    let mut value = angle_step(c, aimed, origin).0;
    for k in 1..3u32 {
        aimed = c.lh(target_value(k));
        origin = c.lh(depart(k));
        c.wh(target_value(k - 1), value as u16);
        value = angle_step(c, aimed, origin).0;
    }
    for k in 3..9u32 {
        let origin = c.lh(depart(k));
        let aimed = c.lh(target_value(k));
        if k == 3 {
            c.wh(target_value(2), value as u16);
        }
        let gap = origin.wrapping_sub(aimed);
        let raw_aimed = c.lhu(target_value(k));
        if gap != 0 {
            let q = divide_per_images(c, gap);
            c.wh(target_value(k), raw_aimed.wrapping_add(q) as u16);
        }
    }
    // Marks of the nine channels, from last to first.
    for k in (0..9u32).rev() {
        c.wb(channels.wrapping_add(FIRST_FLAG + CHANNEL_STEP * k), 1);
    }
}

/// Role: `Ch_MotionCalcHokan(chr, images)` — makes the target pose converge towards the current pose, by a
/// fraction 1/images of the gap (blend between two movements).
/// Inputs: a0 = chr, a1 = images. Outputs: curves or channels updated; when a1 == 1 on the channels,
/// sets bit 16 of the flags. Origin: 0x00112490.
fn interpole_movement(c: &mut Ctx) {
    let chr = c.u32(A0);
    if c.ld(chr.wrapping_add(CHR_FLAGS)) & FLAG_HOKAN_CURVES != 0 {
        c.set32(V0, 1);
        let curve = c.lw(chr.wrapping_add(CHR_CURVES));
        interpole_curves(c, curve);
        return return_value(c);
    }
    let mut header = c.lw(chr.wrapping_add(CHR_HEADER_ANIM));
    let count_os_initial = c.lhu(header.wrapping_add(0xa));
    let mut channels = c.lw(chr.wrapping_add(CHR_CHANNELS));
    if count_os_initial != 0 {
        let mut i = 0u32;
        loop {
            interpole_block(c, channels);
            header = c.lw(chr.wrapping_add(CHR_HEADER_ANIM));
            i += 1;
            if i >= c.lhu(header.wrapping_add(0xa)) {
                break;
            }
            channels = channels.wrapping_add(CHANNELS_SIZE);
        }
    }
    if c.u64(A1) != 1 {
        return return_value_value(c, 1);
    }
    let flags_value = c.ld(chr.wrapping_add(CHR_FLAGS)) | FLAG_HOKAN_CURVES;
    c.wd(chr.wrapping_add(CHR_FLAGS), flags_value);
    c.set64(V0, flags_value);
    return_value(c)
}

// ------------------------------------------------------------------ Ch_CalcElement

/// Scratchpad memory: the game's working matrix.
const WORK_MATRIX: u32 = 0x7000_0000;
/// Game functions called (not rewritten).
const SCEVU0_COPY_MATRIX: u32 = 0x002d_d0c0;
const CH_ANGLE_SLOPE: u32 = 0x0010_74d8;
const FLOAT_IN_DOUBLE: u32 = 0x002e_d038;
const SHOW_ERROR: u32 = 0x002f_0008;
const CH_OS_SUPPLEMENT: u32 = 0x0010_a080;
/// Strings of the error message (angle out of bounds).
const MESSAGE_ANGLE: u32 = 0x0030_8100;
const ANGLE_NAME: u32 = 0x0056_95c0;
/// Fields of `Chr`.
const CHR_POSITION: u32 = 0x10;
const CHR_SCALE: u32 = 0x60;
const CHR_OFFSET: u32 = 0x70;
const CHR_MATRIX_IMPOSED: u32 = 0x110;
const CHR_SCALE_ELEMENT: u32 = 0x114;
const CHR_CAP: u32 = 0x164;
const CHR_TILT: u32 = 0x168;
const CHR_SLOPE: u32 = 0x16c;
const CHR_SLOPE_2: u32 = 0x170;
const CHR_PARENT: u32 = 0x1a8;
const CHR_OS_PARENT: u32 = 0x1ac;
const CHR_OFFSET_PARENT: u32 = 0x1b0;
const CHR_SCALE_PARENT: u32 = 0x1c0;
const CHR_MATRIX_WORLD: u32 = 0x1f0;
const CHR_MATRIX_DRAWING: u32 = 0x230;
const CHR_MATRIX_SHADOW: u32 = 0x270;
/// Fields of a bone (`OS_SIZE` bytes).
const OS_PARENT: u32 = 0x0;
const OS_MATRIX: u32 = 0x90;
const OS_MATRIX_IMPOSED: u32 = 0xd0;
const OS_SUPPLEMENT: u32 = 0xd4;
/// Constants relative to gp: scale factor, then bounds and fallback step of the heading.
const GP_FACTOR_SCALE: u32 = 0xffff_8138;
const GP_OFFSET_CAP: u32 = 0xffff_813c;
const GP_CAP_MAX_VALID: u32 = 0xffff_8140;
const GP_CAP_MIN_VALID: u32 = 0xffff_8144;
const GP_CAP_TOP: u32 = 0xffff_8148;
const GP_CAP_STEP_LESS: u32 = 0xffff_814c;
const GP_CAP_BOTTOM: u32 = 0xffff_8150;
const GP_CAP_STEP_PLUS: u32 = 0xffff_8154;
/// Stack frame: local matrix, scale matrix, vector, saved registers.
const FRAME: u32 = 0x100;
const STACK_MATRIX: u32 = 0x00;
const STACK_SCALE: u32 = 0x40;
const STACK_VECTOR: u32 = 0x80;
const STACK_SAVED: [(usize, u32); 6] = [(RA, 0xe0), (20, 0xd0), (19, 0xc0), (18, 0xb0), (17, 0xa0), (16, 0x90)];
const STACK_F20: u32 = 0xf0;
const STACK_F21: u32 = 0xf8;

/// Pose a0..a2 then calls a native matrix routine.
#[inline]
fn matrix(c: &mut Ctx, f: fn(&mut Ctx), a0: u32, a1: u32, a2: u32) {
    c.set32(A0, a0);
    c.set32(A1, a1);
    c.set32(A2, a2);
    f(c);
}

/// Pose f12 then applies a rotation to the working matrix.
#[inline]
fn turn_work(c: &mut Ctx, rotation: fn(&mut Ctx), angle: u32) {
    c.set_fbits(12, angle);
    c.set32(A0, WORK_MATRIX);
    c.set32(A1, WORK_MATRIX);
    rotation(c);
}

/// Role: matrix of a character attached to a bone of another: relative scale, position and matrix of the carrying bone.
/// Inputs: a0 = chr, sp = local frame. Output: world matrix (`chr+0x1f0`).
fn attached_matrix(c: &mut Ctx, chr: u32, sp: u32) {
    matrix(c, identity, WORK_MATRIX, 0, 0);
    let carrier = c.lw(chr.wrapping_add(CHR_PARENT));
    let anim = c.lw(carrier.wrapping_add(CHR_ANIM));
    let index_value = c.lw(chr.wrapping_add(CHR_OS_PARENT));
    let carrier_scale = float(c, anim.wrapping_add(0x30));
    let scale_value = float(c, chr.wrapping_add(CHR_SCALE_PARENT));
    let inverse = ps2_fdiv(1.0, carrier_scale);
    let os = c.lw(carrier.wrapping_add(CHR_OS)).wrapping_add(index_value.wrapping_mul(OS_SIZE));
    let scale_value = ps2_fmul(scale_value, inverse).to_bits();
    for diagonal in [0x00, 0x28, 0x14] {
        c.ww(WORK_MATRIX + diagonal, scale_value);
    }
    matrix(c, product, sp.wrapping_add(STACK_MATRIX), os.wrapping_add(OS_MATRIX), WORK_MATRIX);

    // Offset (128-bit vector) at the scale of the carrier's animation.
    let top_value = c.ld(chr.wrapping_add(CHR_OFFSET_PARENT + 8));
    let bottom = c.ld(chr.wrapping_add(CHR_OFFSET_PARENT));
    let vector = sp.wrapping_add(STACK_VECTOR);
    c.wd(vector.wrapping_add(8), top_value);
    c.wd(vector, bottom);
    let carrier = c.lw(chr.wrapping_add(CHR_PARENT));
    let x = float(c, vector);
    let anim = c.lw(carrier.wrapping_add(CHR_ANIM));
    let y = float(c, vector.wrapping_add(4));
    let mut factor = float(c, anim.wrapping_add(0x30));
    let z = float(c, vector.wrapping_add(8));
    c.ww(vector, ps2_fmul(x, factor).to_bits());
    factor = float(c, anim.wrapping_add(0x30));
    c.ww(vector.wrapping_add(4), ps2_fmul(y, factor).to_bits());
    factor = float(c, anim.wrapping_add(0x30));
    c.ww(vector.wrapping_add(8), ps2_fmul(z, factor).to_bits());
    matrix(c, apply, vector, sp.wrapping_add(STACK_MATRIX), vector);

    let carrier = c.lw(chr.wrapping_add(CHR_PARENT));
    let x = c.lw(vector);
    let y = c.lw(vector.wrapping_add(4));
    let z = c.lw(vector.wrapping_add(8));
    c.ww(sp.wrapping_add(STACK_MATRIX + 0x30), x);
    c.ww(sp.wrapping_add(STACK_MATRIX + 0x34), y);
    c.ww(sp.wrapping_add(STACK_MATRIX + 0x38), z);
    matrix(c, product, chr.wrapping_add(CHR_MATRIX_WORLD), carrier.wrapping_add(CHR_MATRIX_WORLD), sp.wrapping_add(STACK_MATRIX));
}

/// Role: matrix of a free character: scale, tilt, heading and position. Output: false if the instruction budget
/// is used up in a heading fallback loop.
fn free_matrix(c: &mut Ctx, chr: u32) -> bool {
    let gp = c.u32(GP);
    matrix(c, identity, WORK_MATRIX, 0, 0);
    let anim = c.lw(chr.wrapping_add(CHR_ANIM));
    let factor = float(c, gp.wrapping_add(GP_FACTOR_SCALE));
    let base = float(c, anim.wrapping_add(0x38));
    let size_value = float(c, anim.wrapping_add(0x30));
    let x = float(c, chr.wrapping_add(CHR_SCALE));
    let report_value = ps2_fmul(ps2_fdiv(size_value, base), factor);
    c.ww(WORK_MATRIX, ps2_fmul(x, report_value).to_bits());
    let y = float(c, chr.wrapping_add(CHR_SCALE + 4));
    c.ww(WORK_MATRIX + 0x14, ps2_fmul(y, report_value).to_bits());
    let z = float(c, chr.wrapping_add(CHR_SCALE + 8));
    c.ww(WORK_MATRIX + 0x28, ps2_fmul(z, report_value).to_bits());

    // Tilt on the slope, if it is active.
    c.lwc1(13, chr.wrapping_add(CHR_SLOPE));
    c.set_fbits(4, 0);
    let plat = c.fcmp_s(0x32, 13, 4);
    c.lwc1(0, chr.wrapping_add(CHR_CAP));
    if !plat {
        c.lwc1(12, chr.wrapping_add(CHR_TILT));
        c.lwc1(14, chr.wrapping_add(CHR_SLOPE_2));
        call(c, CH_ANGLE_SLOPE);
        let tilt = c.fbits(0);
        c.set_fbits(12, tilt);
        c.ww(chr.wrapping_add(CHR_TILT), tilt);
        turn_work(c, rotation_x, tilt);
        c.lwc1(0, chr.wrapping_add(CHR_CAP));
    }

    // Heading: opposite, offset, checked, then brought back into the interval.
    let cap = f32::from_bits(c.fbits(0));
    let offset = float(c, gp.wrapping_add(GP_OFFSET_CAP));
    let max_valid = float(c, gp.wrapping_add(GP_CAP_MAX_VALID));
    let mut angle = ps2_fsub(-cap, offset);
    let initial = angle;
    let valid = lower_value(c, angle, max_valid) && {
        let min_valid = float(c, gp.wrapping_add(GP_CAP_MIN_VALID));
        lower_value(c, min_valid, angle)
    };
    if !valid {
        c.set_fbits(12, angle.to_bits());
        call(c, FLOAT_IN_DOUBLE);
        let double = c.u64(V0);
        c.set32(A0, MESSAGE_ANGLE);
        c.set32(A1, ANGLE_NAME);
        c.set64(A2, double);
        call(c, SHOW_ERROR);
    }
    let top_value = float(c, gp.wrapping_add(GP_CAP_TOP));
    if lower_value(c, top_value, initial) {
        loop {
            if !c.tick_front(0x0010_8508, 1) {
                return false;
            }
            angle = ps2_fsub(angle, float(c, gp.wrapping_add(GP_CAP_STEP_LESS)));
            if !lower_value(c, top_value, angle) {
                break;
            }
        }
    }
    let bottom = float(c, gp.wrapping_add(GP_CAP_BOTTOM));
    if lower_value(c, angle, bottom) {
        let step = float(c, gp.wrapping_add(GP_CAP_STEP_PLUS));
        loop {
            if !c.tick_front(0x0010_8550, 1) {
                return false;
            }
            angle = ps2_fadd(angle, step);
            if !lower_value(c, angle, bottom) {
                break;
            }
        }
    }
    turn_work(c, rotation_y, angle.to_bits());

    // Translation: position + offset, then copied into the world matrix.
    let d = float(c, chr.wrapping_add(CHR_OFFSET));
    let p = float(c, chr.wrapping_add(CHR_POSITION));
    c.ww(WORK_MATRIX + 0x30, ps2_fadd(p, d).to_bits());
    let d = float(c, chr.wrapping_add(CHR_OFFSET + 4));
    let p = float(c, chr.wrapping_add(CHR_POSITION + 4));
    c.ww(WORK_MATRIX + 0x34, ps2_fadd(p, d).to_bits());
    let p = float(c, chr.wrapping_add(CHR_POSITION + 8));
    let d = float(c, chr.wrapping_add(CHR_OFFSET + 8));
    c.ww(WORK_MATRIX + 0x38, ps2_fadd(p, d).to_bits());
    c.set32(A0, chr.wrapping_add(CHR_MATRIX_WORLD));
    c.set32(A1, WORK_MATRIX);
    call(c, SCEVU0_COPY_MATRIX);
    true
}

/// Role: world matrices of all the bones (XYZ rotation then translation, composed with the parent bone).
fn os_matrices(c: &mut Ctx, chr: u32) {
    let header = c.lw(chr.wrapping_add(CHR_HEADER_ANIM));
    let initial_count = c.lhu(header.wrapping_add(0xa));
    let mut os = c.lw(chr.wrapping_add(CHR_OS));
    if initial_count == 0 {
        return;
    }
    let mut i = 0u32;
    loop {
        let header;
        let imposed = c.lw(os.wrapping_add(OS_MATRIX_IMPOSED));
        if imposed != 0 {
            c.set32(A0, os.wrapping_add(OS_MATRIX));
            c.set32(A1, imposed);
            call(c, SCEVU0_COPY_MATRIX);
            c.ww(os.wrapping_add(OS_MATRIX_IMPOSED), 0);
            header = c.lw(chr.wrapping_add(CHR_HEADER_ANIM));
        } else {
            matrix(c, identity, WORK_MATRIX, 0, 0);
            for (field, diagonal) in [(0x110, 0x00), (0x114, 0x14), (0x118, 0x28)] {
                let scale_value = c.lw(os.wrapping_add(field));
                c.ww(WORK_MATRIX + diagonal, scale_value);
            }
            let angle = c.lw(os.wrapping_add(ROTATION_OUTPUT));
            turn_work(c, rotation_x, angle);
            let angle = c.lw(os.wrapping_add(ROTATION_OUTPUT + 4));
            turn_work(c, rotation_y, angle);
            let angle = c.lw(os.wrapping_add(ROTATION_OUTPUT + 8));
            turn_work(c, rotation_z, angle);
            let x = c.lw(os.wrapping_add(TRANSLATION_OUTPUT));
            let parent = c.lw(os.wrapping_add(OS_PARENT));
            c.ww(WORK_MATRIX + 0x30, x);
            let y = c.lw(os.wrapping_add(TRANSLATION_OUTPUT + 4));
            c.ww(WORK_MATRIX + 0x34, y);
            let z = c.lw(os.wrapping_add(TRANSLATION_OUTPUT + 8));
            c.ww(WORK_MATRIX + 0x38, z);
            matrix(c, product, os.wrapping_add(OS_MATRIX), parent.wrapping_add(OS_MATRIX), WORK_MATRIX);
            let supplement = c.lw(os.wrapping_add(OS_SUPPLEMENT));
            let current_header = c.lw(chr.wrapping_add(CHR_HEADER_ANIM));
            if supplement != 0 {
                c.set32(A0, os);
                call(c, CH_OS_SUPPLEMENT);
                header = c.lw(chr.wrapping_add(CHR_HEADER_ANIM));
            } else {
                header = current_header;
            }
        }
        i += 1;
        os = os.wrapping_add(OS_SIZE);
        if i >= c.lhu(header.wrapping_add(0xa)) {
            break;
        }
    }
}

/// Role: `Ch_CalcElement(chr)` — world matrix of the character (attached or free), drawing matrix, then
/// matrices of all its bones. Inputs: a0 = chr. Outputs: matrices; v0 = 0. Origin: 0x00108290.
fn compute_element(c: &mut Ctx) {
    let chr = c.u32(A0);
    let sp = c.u32(SP).wrapping_sub(FRAME);
    c.set32(SP, sp);
    for (register_value, offset) in STACK_SAVED {
        let v = c.u64(register_value);
        c.wd(sp.wrapping_add(offset), v);
    }
    c.swc1(21, sp.wrapping_add(STACK_F21));
    c.swc1(20, sp.wrapping_add(STACK_F20));

    matrix(c, identity, chr.wrapping_add(CHR_MATRIX_SHADOW), 0, 0);
    matrix(c, identity, chr.wrapping_add(CHR_MATRIX_WORLD), 0, 0);
    matrix(c, identity, chr.wrapping_add(CHR_MATRIX_DRAWING), 0, 0);

    let mut complete = true;
    if c.lw(chr.wrapping_add(CHR_PARENT)) != 0 {
        attached_matrix(c, chr, sp);
    } else {
        let imposed = c.lw(chr.wrapping_add(CHR_MATRIX_IMPOSED));
        if imposed != 0 {
            c.set32(A0, chr.wrapping_add(CHR_MATRIX_WORLD));
            c.set32(A1, imposed);
            call(c, SCEVU0_COPY_MATRIX);
        } else {
            complete = free_matrix(c, chr);
        }
    }
    if !complete {
        return return_value(c);
    }

    // Drawing matrix = world x inverse scale.
    let locale_scale = sp.wrapping_add(STACK_SCALE);
    matrix(c, identity, locale_scale, 0, 0);
    let factor = float(c, chr.wrapping_add(CHR_SCALE_ELEMENT));
    let x = float(c, chr.wrapping_add(CHR_SCALE));
    let z = float(c, chr.wrapping_add(CHR_SCALE + 8));
    let y = float(c, chr.wrapping_add(CHR_SCALE + 4));
    let x = ps2_fmul(x, factor);
    let anim = c.lw(chr.wrapping_add(CHR_ANIM));
    let z = ps2_fmul(z, factor);
    let y = ps2_fmul(y, factor);
    let unit = float(c, anim.wrapping_add(0x3c));
    let inverse_z = ps2_fdiv(unit, z);
    let inverse_x = ps2_fdiv(unit, x);
    let inverse_y = ps2_fdiv(unit, y);
    c.ww(locale_scale.wrapping_add(0x28), inverse_z.to_bits());
    c.ww(locale_scale, inverse_x.to_bits());
    c.ww(locale_scale.wrapping_add(0x14), inverse_y.to_bits());
    matrix(c, product, chr.wrapping_add(CHR_MATRIX_DRAWING), chr.wrapping_add(CHR_MATRIX_WORLD), locale_scale);

    os_matrices(c, chr);

    c.set32(V0, 0);
    for (register_value, offset) in STACK_SAVED {
        let v = c.ld(sp.wrapping_add(offset));
        c.set64(register_value, v);
    }
    c.lwc1(21, sp.wrapping_add(STACK_F21));
    c.lwc1(20, sp.wrapping_add(STACK_F20));
    c.set32(SP, sp.wrapping_add(FRAME));
    return_value(c)
}

// ------------------------------------------------------------------ Ch_MotionApply

const SG_REWIND_CHANNELS: u32 = 0x0011_21c8;
/// Fields of `Chr`: duration, loop mode and its length, current time (8.8), applied time, decoded image.
const CHR_DURATION: u32 = 0x728;
const CHR_LOOP_LENGTH: u32 = 0x72c;
const CHR_LOOP_MODE: u32 = 0x730;
const CHR_TIME: u32 = 0x74c;
const CHR_TIME_APPLY: u32 = 0x750;
const CHR_IMAGE_DECODED: u32 = 0x7e8;
/// Stack frame and saved registers, in the writing order of the original.
const FRAME_APPLY: u32 = 0x50;
const SAVED_APPLY: [(usize, u32); 5] = [(17, 0x10), (16, 0x00), (RA, 0x40), (19, 0x30), (18, 0x20)];

/// Role: interpolates between the last two decoded images of a curve (fraction on 8 bits) and writes
/// the target value. Inputs: curve, fraction. Output: value left in v0 by the original.
#[inline]
fn interpole_curve(c: &mut Ctx, curve: u32, fraction: u32) -> u32 {
    let output = curve.wrapping_add(CURVE_HOKAN_DEPART);
    if c.lb(curve.wrapping_add(CURVE_IS_ANGLE)) == 0 {
        let value = c.lh(curve.wrapping_add(CURVE_VALUE));
        let previous = c.lh(curve.wrapping_add(PREVIOUS_CURVE));
        let base = c.lhu(curve.wrapping_add(PREVIOUS_CURVE));
        let part = ((value.wrapping_sub(previous).wrapping_mul(fraction) as i32) >> 8) as u32;
        c.wh(output, base.wrapping_add(part) as u16);
        return part;
    }
    // Angle: shortest path over a turn of 4096.
    let mut previous = (c.lh(curve.wrapping_add(PREVIOUS_CURVE)) & (TURN - 1)) as i32;
    let value = (c.lh(curve.wrapping_add(CURVE_VALUE)) & (TURN - 1)) as i32;
    let mut gap = value - previous;
    if gap >= HALF_TURN as i32 {
        previous += TURN as i32;
        gap = value - previous;
    }
    if gap < -(HALF_TURN as i32 - 1) {
        gap = value + TURN as i32 - previous;
    }
    let part = (gap as u32).wrapping_mul(fraction) as i32 >> 8;
    let result = (previous as u32).wrapping_add(part as u32);
    c.wh(output, result as u16);
    result
}

/// Role: `Ch_MotionApply(chr)` — brings the curves to the requested image (rewinds if needed, decodes), then
/// writes the interpolated value of each active curve. Inputs: a0 = chr. Outputs: curves, decoded image,
/// applied time; v0 as in the original. Origin: 0x001128f0.
fn apply_movement(c: &mut Ctx) {
    let chr = c.u32(A0);
    let sp = c.u32(SP).wrapping_sub(FRAME_APPLY);
    c.set32(SP, sp);
    for (register_value, offset) in SAVED_APPLY {
        let v = c.u64(register_value);
        c.wd(sp.wrapping_add(offset), v);
    }
    let time_value = c.lw(chr.wrapping_add(CHR_TIME));
    let duration = c.lw(chr.wrapping_add(CHR_DURATION)).wrapping_add(1);
    let mut image = (time_value.wrapping_add(0x1ff) as i32) >> 8;
    let last_value = (duration as i32) >> 8;
    c.ww(chr.wrapping_add(CHR_TIME_APPLY), time_value);
    if last_value < image {
        // Past the end: last image, or return to the loop.
        if c.lh(chr.wrapping_add(CHR_LOOP_MODE)) == 1 {
            image = last_value;
        } else {
            let loop_value = c.lw(chr.wrapping_add(CHR_LOOP_LENGTH)) as i32;
            image = image.wrapping_sub(loop_value >> 8);
        }
    }
    let decoded = c.lw(chr.wrapping_add(CHR_IMAGE_DECODED)) as i32;
    let mut step = image.wrapping_sub(decoded);
    let mut advance = decoded < image;
    if step < 0 {
        c.set32(A0, chr);
        step = image.wrapping_sub(1);
        call(c, SG_REWIND_CHANNELS);
        advance = (c.lw(chr.wrapping_add(CHR_IMAGE_DECODED)) as i32) < image;
    }
    c.set32(V0, advance as u32);
    if advance {
        c.set32(A0, chr);
        c.set32(A1, step as u32);
        advance_curves(c);
        let decoded = c.lw(chr.wrapping_add(CHR_IMAGE_DECODED)).wrapping_add(step as u32);
        c.ww(chr.wrapping_add(CHR_IMAGE_DECODED), decoded);
        c.set32(V0, decoded);
    }
    let fraction = time_value & 0xff;
    let mut curve = c.lw(chr.wrapping_add(CHR_CURVES));
    while curve != 0 {
        if !c.tick_front(0x0011_29a8, 1) {
            return return_value(c);
        }
        if fraction != 0 {
            let v0 = interpole_curve(c, curve, fraction);
            c.set32(V0, v0);
        } else {
            let value = c.lhu(curve.wrapping_add(CURVE_VALUE));
            c.set32(V0, value);
            c.wh(curve.wrapping_add(CURVE_HOKAN_DEPART), value as u16);
        }
        curve = c.lw(curve.wrapping_add(NEXT_CURVE));
    }
    for (register_value, offset) in SAVED_APPLY {
        let v = c.ld(sp.wrapping_add(offset));
        c.set64(register_value, v);
    }
    c.set32(SP, sp.wrapping_add(FRAME_APPLY));
    return_value(c)
}

// ------------------------------------------------------------------ pppGetRotMatrixXYZ

/// Rotation matrices around an axis (game functions called).
const MATRIX_AXIS_Z: u32 = 0x0026_beb0;
const MATRIX_AXIS_Y: u32 = 0x0026_be48;
const MATRIX_AXIS_X: u32 = 0x0026_bde0;
/// Stack frame: four local matrices of 0x40 bytes then the saved registers.
const FRAME_ROTATION: u32 = 0x150;
const SAVED_ROTATION: [(usize, u32); 5] = [(19, 0x130), (18, 0x120), (17, 0x110), (16, 0x100), (RA, 0x140)];

/// Role: `output = b x a` (the four rows of `b` transformed by `a`); everything is read before writing.
fn compose(c: &mut Ctx, a: u32, b: u32, output: u32) {
    let lines_a = read_matrix(c, a);
    let lines_b = read_matrix(c, b);
    let special = special_value(&lines_a);
    let result = lines_b.map(|line_value| transform(&lines_a, line_value, special));
    for (k, line_value) in result.into_iter().enumerate() {
        write_value(c, output.wrapping_add(16 * k as u32), line_value);
    }
}

/// Role: `pppGetRotMatrixXYZ(output, angles)` — rotation matrix of the three angles (x, y, z).
/// Inputs: a0 = output matrix, a1 = three angles. Outputs: matrix; v0 left by the last call.
/// Origin: 0x0026bf18 (products as VU0 macro-instructions).
fn rotation_xyz(c: &mut Ctx) {
    let (output, angles) = (c.u32(A0), c.u32(A1));
    let sp = c.u32(SP).wrapping_sub(FRAME_ROTATION);
    c.set32(SP, sp);
    for (register_value, offset) in SAVED_ROTATION {
        let v = c.u64(register_value);
        c.wd(sp.wrapping_add(offset), v);
    }
    let (matrix_z, matrix_y) = (sp, sp.wrapping_add(0x40));
    let (product_zy, matrix_x) = (sp.wrapping_add(0x80), sp.wrapping_add(0xc0));
    for (function, destination, axis_value) in [(MATRIX_AXIS_Z, matrix_z, 8), (MATRIX_AXIS_Y, matrix_y, 4)] {
        let angle = c.lw(angles.wrapping_add(axis_value));
        c.set32(A0, destination);
        c.set32(A1, angle);
        call(c, function);
    }
    compose(c, matrix_z, matrix_y, product_zy);
    let angle = c.lw(angles);
    c.set32(A0, matrix_x);
    c.set32(A1, angle);
    call(c, MATRIX_AXIS_X);
    compose(c, product_zy, matrix_x, output);
    for (register_value, offset) in SAVED_ROTATION {
        let v = c.ld(sp.wrapping_add(offset));
        c.set64(register_value, v);
    }
    c.set32(SP, sp.wrapping_add(FRAME_ROTATION));
    return_value(c)
}
