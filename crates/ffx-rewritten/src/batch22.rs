//! BATCH 22 — functions rewritten in the zone 0x00230000–0x002fffff.
//!
//! Each function carries a "role / inputs / outputs / origin" comment.
//! The actual register values are reproduced as they are (including those
//! the caller can observe: v0, s0..s7, gp, sp, fp, ra). Calls to other
//! game functions go through `regs::call` (equivalent of `jal`).

use crate::regs::*;
use crate::{Ctx, Rewritten};

/// Table indexed by the argument (32-bit word): base 0x0078_b160.
const INPUTS_78B160: u32 = 0x0078_b160;
/// Table indexed by the argument, bounded to 10 entries: base 0x0056_6250.
const INPUTS_566250: u32 = 0x0056_6250;
/// Shared counter incremented/decremented before processing (0x0078_b0e0).
const COUNTER_78B0E0: u32 = 0x0078_b0e0;
/// Address of the "process one element" function called by the wrappers.
const FN_PROCESS_ELEMENT: u32 = 0x002d_3f08;
/// Address of the initialization function called with a1 = 0.
const FN_INITIALISE: u32 = 0x0029_8438;
/// Address of the structure copy function (wrapper 0x002ec198).
const FN_COPY_STRUCTURE: u32 = 0x002e_b8d0;
/// Address of the structure finalization function (wrapper 0x002ec198).
const FN_FINALIZE_STRUCTURE: u32 = 0x002e_c080;

/// Prologue of the wrappers: allocates `size_value` bytes, saves `ra` in the frame.
fn prologue(c: &mut Ctx, size_value: u32) -> u32 {
    let sp = c.u32(SP).wrapping_sub(size_value);
    c.set32(SP, sp);
    c.wd(sp, c.u64(RA));
    sp
}

/// Matching epilogue: restores `ra`, frees the frame, returns to the caller.
fn epilogue(c: &mut Ctx, sp: u32, size_value: u32) {
    c.set64(RA, c.ld(sp));
    c.set32(SP, sp.wrapping_add(size_value));
    return_value(c);
}

pub static TABLE: &[Rewritten] = &[
    Rewritten { address_value: 0x002d_41f8, name_value: "read_input_78b160", f: read_input_78b160 },
    Rewritten { address_value: 0x0029_84d8, name_value: "initialise_with_argument_null", f: initialise_with_argument_null },
    Rewritten { address_value: 0x002d_b6d8, name_value: "read_input_bounded_566250", f: read_input_bounded_566250 },
    Rewritten { address_value: 0x002d_3f80, name_value: "increment_counter_and_process", f: increment_counter_and_process },
    Rewritten { address_value: 0x002d_3fb0, name_value: "decrement_counter_and_process", f: decrement_counter_and_process },
    Rewritten { address_value: 0x0026_a450, name_value: "clear_two_counters", f: clear_two_counters },
    Rewritten { address_value: 0x002d_7948, name_value: "add_flags", f: add_flags },
    Rewritten { address_value: 0x002e_fd78, name_value: "random_count_next", f: random_count_next },
    Rewritten { address_value: 0x002e_7e60, name_value: "compare_signes", f: compare_signes },
    Rewritten { address_value: 0x002d_0750, name_value: "count_inputs_non_zeros", f: count_inputs_non_zeros },
    Rewritten { address_value: 0x0026_8c08, name_value: "size_total_blocks", f: size_total_blocks },
    Rewritten { address_value: 0x0025_1a20, name_value: "read_input_69bf80", f: read_input_69bf80 },
    Rewritten { address_value: 0x002d_9730, name_value: "test_flags_extended", f: test_flags_extended },
    Rewritten { address_value: 0x002d_6be0, name_value: "clear_four_counters", f: clear_four_counters },
    Rewritten { address_value: 0x002d_6c08, name_value: "initialise_four_counters", f: initialise_four_counters },
    Rewritten { address_value: 0x002d_6350, name_value: "fill_sixteen_words_less", f: fill_sixteen_words_less },
    Rewritten { address_value: 0x002d_62b8, name_value: "replace_input_equal_per_less", f: replace_input_equal_per_less },
    Rewritten { address_value: 0x002d_85f0, name_value: "process_if_arg_is_grand", f: process_if_arg_is_grand },
    Rewritten { address_value: 0x002d_7ce8, name_value: "calls_process_7ca8", f: calls_process_7ca8 },
    Rewritten { address_value: 0x002d_87a0, name_value: "calls_read_input_69bf80", f: calls_read_input_69bf80 },
    Rewritten { address_value: 0x002d_7d68, name_value: "calls_then_position_bit", f: calls_then_position_bit },
    Rewritten { address_value: 0x002d_63b8, name_value: "calls_count_inputs", f: calls_count_inputs },
    Rewritten { address_value: 0x002e_7c68, name_value: "test_part_high", f: test_part_high },
    Rewritten { address_value: 0x002b_2c50, name_value: "increment_counter_byte", f: increment_counter_byte },
    Rewritten { address_value: 0x002a_75b0, name_value: "clear_eight_words", f: clear_eight_words },
    Rewritten { address_value: 0x002e_7c30, name_value: "recombine_words", f: recombine_words },
    Rewritten { address_value: 0x002e_c410, name_value: "calls_with_four_arguments", f: calls_with_four_arguments },
    Rewritten { address_value: 0x002e_d008, name_value: "calls_with_five_arguments", f: calls_with_five_arguments },
    Rewritten { address_value: 0x002e_7e98, name_value: "copy_from_field", f: copy_from_field },
];

/// `FUN_002d41f8` — reads an entry of table 0x0078b160 (word).
///
/// - Inputs: a0 = index (multiplied by 4).
/// - Output: v0 = word read at `0x0078b160 + 4*a0`.
/// - Origin: 0x002d41f8..0x002d4210 (6 instructions).
pub fn read_input_78b160(c: &mut Ctx) {
    let index = c.u32(A0);
    let address_value = INPUTS_78B160.wrapping_add(index << 2);
    return_value_value(c, c.lw(address_value));
}

/// `FUN_002984d8` — initializes an object with the second argument set to zero.
///
/// - Inputs: a0 passed as is to `FUN_00298438`, a1 (= t1) set to 0.
/// - Output: v0 = value left by the initializer.
/// - Origin: 0x002984d8..0x002984f4 (7 instructions, 1 call).
pub fn initialise_with_argument_null(c: &mut Ctx) {
    let sp = prologue(c, 16);
    c.set64(A1, 0);
    call(c, FN_INITIALISE);
    epilogue(c, sp, 16);
}

/// `FUN_002db6d8` — reads an entry of table 0x00566250 if the index
/// is strictly less than 10 (unsigned 64-bit comparison), otherwise 0.
///
/// - Inputs: a0 = index.
/// - Output: v0 = word read or 0.
/// - Origin: 0x002db6d8..0x002db700 (10 instructions).
pub fn read_input_bounded_566250(c: &mut Ctx) {
    if c.u64(A0) < 10 {
        let index = c.u32(A0);
        let address_value = INPUTS_566250.wrapping_add(index << 2);
        c.set32(V1, address_value);
        return_value_value(c, c.lw(address_value));
    } else {
        return_value_value(c, 0);
    }
}

/// `FUN_002d3f80` — increments counter 0x0078b0e0 then calls the element
/// processing with a1 = 0.
///
/// - Inputs: none in an observable register (a0 unused here).
/// - Output: v0 = value left by `FUN_002d3f08`.
/// - Origin: 0x002d3f80..0x002d3fac (11 instructions, 1 call).
pub fn increment_counter_and_process(c: &mut Ctx) {
    let sp = prologue(c, 16);
    let counter = c.lw(COUNTER_78B0E0).wrapping_add(1);
    c.set32(V0, counter);
    c.ww(COUNTER_78B0E0, counter);
    c.set64(A0, 0);
    call(c, FN_PROCESS_ELEMENT);
    epilogue(c, sp, 16);
}

/// `FUN_002d3fb0` — decrements counter 0x0078b0e0 (floor 0) then
/// calls the element processing with a1 = 1.
///
/// - Inputs: none in an observable register.
/// - Output: v0 = value left by `FUN_002d3f08`.
/// - Origin: 0x002d3fb0..0x002d3ff0 (16 instructions, 1 call).
pub fn decrement_counter_and_process(c: &mut Ctx) {
    let sp = prologue(c, 16);
    let counter = c.lw(COUNTER_78B0E0);
    c.set32(V0, counter);
    if (counter as i32) <= 0 {
        c.ww(COUNTER_78B0E0, 0);
    } else {
        let new_value = counter.wrapping_sub(1);
        c.set32(V0, new_value);
        c.ww(COUNTER_78B0E0, new_value);
    }
    c.set32(A0, 1);
    call(c, FN_PROCESS_ELEMENT);
    epilogue(c, sp, 16);
}

/// `FUN_002ec198` — copies two structures then finalizes the result.
///
/// - Inputs: a4/a5 (= t0/t1) source pointers; s0 used as a temporary
///   (saved then restored, as in the original).
/// - Output: v0 = value left by the finalization.
/// - Origin: 0x002ec198..0x002ec1e4 (19 instructions, 3 calls).
pub fn copy_then_finalize_structure(c: &mut Ctx) {
    const FRAME_SIZE: u32 = 0x70;
    const ARGUMENTS: u32 = 0x40;
    const SAVE_S0: u32 = 0x50;
    const SAVE_RA: u32 = 0x60;

    let sp = c.u32(SP).wrapping_sub(FRAME_SIZE);
    c.set32(SP, sp);
    c.wd(sp.wrapping_add(ARGUMENTS), c.u64(A0));
    c.wd(sp.wrapping_add(ARGUMENTS + 8), c.u64(A1));
    c.wd(sp.wrapping_add(SAVE_S0), c.u64(S0));
    c.wd(sp.wrapping_add(SAVE_RA), c.u64(RA));

    c.set32(A0, sp.wrapping_add(ARGUMENTS));
    c.set64(A1, c.u64(SP));
    call(c, FN_COPY_STRUCTURE);

    c.set32(S0, sp.wrapping_add(0x20));
    c.set32(A0, sp.wrapping_add(ARGUMENTS + 8));
    c.set64(A1, c.u64(S0));
    call(c, FN_COPY_STRUCTURE);

    c.set64(A1, c.u64(S0));
    c.set64(A0, c.u64(SP));
    call(c, FN_FINALIZE_STRUCTURE);

    c.set64(S0, c.ld(sp.wrapping_add(SAVE_S0)));
    c.set64(RA, c.ld(sp.wrapping_add(SAVE_RA)));
    c.set32(SP, sp.wrapping_add(FRAME_SIZE));
    return_value(c);
}

/// `FUN_0026a450` — resets two counters of page 0x00370000.
///
/// - Inputs: none. Output: v0 = 0x00370000, v1 = 0x00370000.
/// - Origin: 0x0026a450..0x0026a464 (5 instructions).
pub fn clear_two_counters(c: &mut Ctx) {
    const PAGE: u32 = 0x0037_0000;
    c.set32(V0, PAGE);
    c.set32(V1, PAGE);
    c.ww(PAGE.wrapping_add(0x08bc), 0);
    c.ww(PAGE.wrapping_add(0x08c4), 0);
    return_value(c);
}

/// `FUN_002d7948` — merges two flag words by bitwise OR, stores the
/// result in the second and returns it.
///
/// - Inputs: no observable register. Output: v0/v1 = the OR of both words.
/// - Origin: 0x002d7948..0x002d796c (9 instructions).
pub fn add_flags(c: &mut Ctx) {
    const FIRST: u32 = 0x0078_ba0c;
    const SECOND: u32 = 0x0078_ba08;
    let a = c.lw(FIRST);
    let b = c.lw(SECOND);
    let fusion = (a as u64) | (b as u64);
    c.ww(SECOND, fusion as u32);
    c.set64(V1, fusion);
    c.set64(V0, fusion);
    return_value(c);
}

/// `FUN_002efd78` — linear congruential generator: seed = seed *
/// 0x41c64e6d + 12345, result = seed & 0x7fffffff.
///
/// - Inputs: none. Output: v0 = positive number, seed updated in RAM.
/// - Origin: 0x002efd78..0x002efda8 (12 instructions).
pub fn random_count_next(c: &mut Ctx) {
    const STATE_POINTER: u32 = 0x0056_81a4;
    const MULTIPLIER: u32 = 0x41c6_4e6d;
    const INCREMENT: u32 = 0x0000_3039;
    const FIELD_SEED: u32 = 0x58;
    let state_value = c.lw(STATE_POINTER);
    let seed_value = c.lw(state_value.wrapping_add(FIELD_SEED));
    let next = seed_value.wrapping_mul(MULTIPLIER).wrapping_add(INCREMENT);
    c.ww(state_value.wrapping_add(FIELD_SEED), next);
    c.set32(V1, next);
    c.set64(V0, (next as u64) & 0x7fff_ffff);
    return_value(c);
}

/// `FUN_002e7e60` — combines the signs of a0 (seen as 32 bits then as
/// 64 bits) in two bit tests; result 0 or 1 in v0.
///
/// - Inputs: a0 = value to classify. Output: v0 = 0 or 1.
/// - Origin: 0x002e7e60..0x002e7e98 (14 instructions, integer only).
pub fn compare_signes(c: &mut Ctx) {
    c.set64(V0, c.u64(A0) << 32);
    c.set64(V0, (c.i64(V0) >> 32) as u64);
    c.set64(A0, (c.i64(A0) >> 32) as u64);
    c.set32(V1, 0x7fff_0000);
    c.set32(A1, c.u32(ZERO).wrapping_sub(c.u32(V0)));
    c.set64(V1, 0x7fff_ffff);
    c.set64(V0, c.u64(V0) | c.u64(A1));
    c.set64(A0, c.u64(A0) & c.u64(V1));
    c.set32(V0, c.u32(V0) >> 31);
    c.set32(V1, 0x7ff0_0000);
    c.set64(A0, c.u64(A0) | c.u64(V0));
    c.set32(V0, c.u32(V1).wrapping_sub(c.u32(A0)));
    c.set32(V0, c.u32(V0) >> 31);
    return_value(c);
}

/// `FUN_002d0750` — walks 64 words of table 0x00764750: stores the first
/// index whose word (masked by a0) is zero, resets the others to zero.
///
/// - Inputs: a0 = mask. Output: v0 = index+1, written at 0x00764740 (16 bits).
/// - Origin: 0x002d0750..0x002d079c (19 instructions, 64 iterations).
pub fn count_inputs_non_zeros(c: &mut Ctx) {
    const PAGE: u32 = 0x0076_0000;
    const START_VALUE: u32 = 0x0076_4740;
    const COUNT: u64 = 64;
    c.set32(V0, PAGE);
    let mask_value = c.u64(A0);
    c.set32(A2, c.u32(ZERO).wrapping_sub(1));
    c.set64(A1, 0);
    let mut address_value = START_VALUE.wrapping_add(0x10);
    loop {
        if !c.tick(0x002d_0768) { return_value(c); return; }
        c.set32(V0, c.lw(address_value));
        let was_null = c.u64(V0) == 0;
        c.set64(V0, c.u64(V0) & mask_value);
        if was_null {
            // Nothing to clear: the word is already zero.
        } else if c.u64(V0) == 0 {
            c.set64(A2, c.u64(A1));
        } else {
            c.ww(address_value, 0);
        }
        c.set32(A1, c.u32(A1).wrapping_add(1));
        c.set64(V0, (c.i64(A1) < COUNT as i64) as u64);
        address_value = address_value.wrapping_add(4);
        if c.u64(V0) == 0 { break; }
    }
    if !c.tick(0x002d_0790) { return_value(c); return; }
    c.set32(V1, address_value);
    c.set32(V0, c.u32(A2).wrapping_add(1));
    c.wh(START_VALUE, c.u32(V0) as u16);
    return_value(c);
}

/// `FUN_00268c08` — computes the sum of the useful sizes of two blocks of
/// structure 0x006e7bd0 (each useful size = end - start + 16).
///
/// - Inputs: none. Output: v0 = sum, v1 = last size read.
/// - Origin: 0x00268c08..0x00268c58 (20 instructions).
pub fn size_total_blocks(c: &mut Ctx) {
    const BLOCK: u32 = 0x006e_7bd0;
    let size1 = c.lw(BLOCK.wrapping_add(0x08));
    let start1 = c.lw(BLOCK.wrapping_add(0x04));
    let mut total: u32 = 0;
    if size1 != 0 && start1 != 0 {
        total = size1.wrapping_sub(start1).wrapping_add(0x10);
    }
    let size2 = c.lw(BLOCK.wrapping_add(0x18));
    let start2 = c.lw(BLOCK.wrapping_add(0x14));
    let last_size;
    if size2 != 0 {
        let delta = size2.wrapping_sub(start2);
        last_size = delta;
        if start2 != 0 {
            total = total.wrapping_add(0x10).wrapping_add(delta);
        }
    } else {
        last_size = BLOCK;
    }
    c.set32(A1, total);
    c.set64(V0, c.u64(A1));
    c.set32(V1, last_size);
    return_value(c);
}

/// `FUN_00251a20` — reads an entry of table 0x0069bf80 (word).
///
/// - Inputs: a0 = index. Output: v0 = word read.
/// - Origin: 0x00251a20..0x00251a38 (6 instructions).
pub fn read_input_69bf80(c: &mut Ctx) {
    const INPUTS: u32 = 0x0069_bf80;
    let address_value = INPUTS.wrapping_add(c.u32(A0) << 2);
    return_value_value(c, c.lw(address_value));
}

/// `FUN_002d9730` — tests two flag bytes: true if the first is non-zero
/// and the second, signed, is strictly positive (64-bit comparison).
///
/// - Inputs: none. Output: v0 = 0 or 1.
/// - Origin: 0x002d9730..0x002d9754 (9 instructions).
pub fn test_flags_extended(c: &mut Ctx) {
    const FLAG_1: u32 = 0x0057_6479;
    const FLAG_2: u32 = 0x0056_61f0;
    c.set32(V0, c.lb(FLAG_1));
    let first_null = c.u64(V0) == 0;
    c.set64(A0, 0);
    if !first_null {
        c.set32(V1, c.lb(FLAG_2));
        c.set64(A0, (c.u64(ZERO) < c.u64(V1)) as u64);
    }
    c.set64(V0, c.u64(A0));
    return_value(c);
}

/// `FUN_002d6be0` — clears four counters of page 0x00790000.
///
/// - Inputs: none. Output: v0 = 0x00790000.
/// - Origin: 0x002d6be0..0x002d6c04 (9 instructions).
pub fn clear_four_counters(c: &mut Ctx) {
    const PAGE: u32 = 0x0079_0000;
    c.set32(V0, PAGE);
    c.set32(V1, PAGE);
    c.set32(A0, PAGE);
    c.set32(A1, PAGE);
    for offset in [0xffff_ba28u32, 0xffff_ba30, 0xffff_ba38, 0xffff_ba40] {
        c.ww(PAGE.wrapping_add(offset), 0);
    }
    return_value(c);
}

/// `FUN_002d6c08` — initializes four counters: 0xffffffff except the second at 0.
///
/// - Inputs: none. Output: v0 = 0x00790000, v1 = 0xffffffff.
/// - Origin: 0x002d6c08..0x002d6c34 (11 instructions).
pub fn initialise_four_counters(c: &mut Ctx) {
    const PAGE: u32 = 0x0079_0000;
    c.set32(V1, 0xffff_0000);
    c.set64(V1, c.u64(V1) | 0xffff);
    c.set32(V0, PAGE);
    c.ww(PAGE.wrapping_add(0xffff_ba40), c.u32(V1));
    c.ww(PAGE.wrapping_add(0xffff_ba28), 0);
    c.ww(PAGE.wrapping_add(0xffff_ba30), c.u32(V1));
    c.ww(PAGE.wrapping_add(0xffff_ba38), c.u32(V1));
    return_value(c);
}

/// `FUN_002d6350` — writes -1 into sixteen consecutive words (from 0x0078ba98
/// to 0x0078bad4, from highest to lowest).
///
/// - Inputs: none. Output: v0 = 0x00790000, v1 = -1.
/// - Origin: 0x002d6350..0x002d638c (15 instructions).
pub fn fill_sixteen_words_less(c: &mut Ctx) {
    const PAGE: u32 = 0x0079_0000;
    c.set32(V0, PAGE);
    c.set32(A0, c.u32(ZERO).wrapping_sub(1));
    c.set32(V0, c.u32(V0).wrapping_add(0xffff_ba98));
    c.set32(V1, 15);
    c.set32(V0, c.u32(V0).wrapping_add(0x3c));
    loop {
        if !c.tick(0x002d_6368) { return_value(c); return; }
        c.ww(c.u32(V0), c.u32(A0));
        c.set32(V1, c.u32(V1).wrapping_sub(1));
        c.set32(V0, c.u32(V0).wrapping_sub(4));
        if c.i64(V1) < 0 { break; }
    }
    return_value(c);
}

/// `FUN_002d62b8` — replaces by -1 the entry of table 0x0078bad8 equal to a0.
/// Only one entry is examined (counter initialized to 0).
///
/// - Inputs: a0 = value to search. Output: v0 = value read.
/// - Origin: 0x002d62b8..0x002d62e8 (12 instructions).
pub fn replace_input_equal_per_less(c: &mut Ctx) {
    const INPUT: u32 = 0x0078_bad8;
    c.set32(V0, 0x0079_0000);
    c.set32(A2, c.u32(ZERO).wrapping_sub(1));
    c.set32(V0, c.lw(INPUT));
    let different = c.u64(V0) != c.u64(A0);
    if !different {
        c.ww(INPUT, c.u32(A2));
    }
    c.set32(V1, 0xffff_ffff);
    return_value(c);
}

/// `FUN_002d85f0` — if a0 >= 0x100, jumps (tail call) to `FUN_00252360`.
/// When the flag 0x0078bb9c is non-zero, it forces a2 = 0.
///
/// - Inputs: a0 = value. Output: v0 = value of the call, or 0.
/// - Origin: 0x002d85f0..0x002d8614 (9 instructions, 1 conditional call).
pub fn process_if_arg_is_grand(c: &mut Ctx) {
    const FLAG: u32 = 0x0078_bb9c;
    const FN_PROCESS: u32 = 0x0025_2360;
    c.set32(V0, 0x0079_0000);
    c.set32(V1, c.lbu(FLAG));
    c.set64(V0, (c.u64(A0) < 0x100) as u64);
    let small = c.u64(V0) == 0;
    if c.u64(V1) != 0 { c.set64(A2, 0); }
    if small {
        return_value(c);
    } else {
        call(c, FN_PROCESS);
        return_value(c);
    }
}

/// `FUN_002d7ce8` — simple call of `FUN_002d7ca8` without arguments.
///
/// - Inputs: none. Output: v0 = value left by the callee.
/// - Origin: 0x002d7ce8..0x002d7d04 (7 instructions, 1 call).
pub fn calls_process_7ca8(c: &mut Ctx) {
    let sp = prologue(c, 16);
    call(c, 0x002d_7ca8);
    epilogue(c, sp, 16);
}

/// `FUN_002d87a0` — simple call of the table reader 0x0069bf80.
///
/// - Inputs: a0 = index (passed on). Output: v0 = read result of the callee.
/// - Origin: 0x002d87a0..0x002d87bc (7 instructions, 1 call).
pub fn calls_read_input_69bf80(c: &mut Ctx) {
    let sp = prologue(c, 16);
    call(c, 0x0025_1a00);
    epilogue(c, sp, 16);
}

/// `FUN_002d7d68` — calls `FUN_00252688`, then sets bit 0 of a word
/// and merges the result into a second word.
///
/// - Inputs: none. Output: v0/v1 = updated words.
/// - Origin: 0x002d7d68..0x002d7da8 (16 instructions, 1 call).
pub fn calls_then_position_bit(c: &mut Ctx) {
    const PAGE: u32 = 0x0079_0000;
    const FIRST: u32 = 0x0078_bb74;
    const SECOND: u32 = 0x0078_ba1c;
    let sp = prologue(c, 16);
    c.set64(A2, 0);
    call(c, 0x0025_2688);
    c.set32(A0, PAGE.wrapping_add(0xffff_bb70).wrapping_add(4));
    c.set32(A1, PAGE);
    c.set32(V1, c.lw(PAGE.wrapping_add(0xffff_ba1c)));
    c.set32(V0, c.lw(FIRST.wrapping_add(4)));
    c.set64(V0, c.u64(V0) | 1);
    c.set64(V1, c.u64(V1) | c.u64(V0));
    c.ww(FIRST, c.u32(V0));
    c.ww(SECOND, c.u32(V1));
    epilogue(c, sp, 16);
}

/// `FUN_002d63b8` — simple call of the entry counter `FUN_002538c0`.
///
/// - Inputs: none. Output: v0 = value left by the callee.
/// - Origin: 0x002d63b8..0x002d63d4 (7 instructions, 1 call).
pub fn calls_count_inputs(c: &mut Ctx) {
    let sp = prologue(c, 16);
    call(c, 0x0025_38c0);
    epilogue(c, sp, 16);
}

/// `FUN_002e7c68` — tests the high half of a0 (32-bit sign) with a
/// shift of 0x80100000; returns 0 or 1.
///
/// - Inputs: a0 = value. Output: v0 = 0 or 1.
/// - Origin: 0x002e7c68..0x002e7c88 (8 instructions).
pub fn test_part_high(c: &mut Ctx) {
    c.set64(V0, (c.i64(A0) >> 32) as u64);
    c.set32(V1, 0x7fff_0000);
    c.set64(V1, c.u64(V1) | 0xffff);
    c.set32(A0, 0x8010_0000);
    c.set64(V0, c.u64(V0) & c.u64(V1));
    c.set32(V0, c.u32(V0).wrapping_add(c.u32(A0)));
    c.set32(V0, c.u32(V0) >> 31);
    return_value(c);
}

/// `FUN_002b2c50` — increments (unless a0 is 0) the byte 0x00703ff7.
///
/// - Inputs: a0 = flag. Output: v0 = 0 or 1 (new value of the byte).
/// - Origin: 0x002b2c50..0x002b2c70 (8 instructions).
pub fn increment_counter_byte(c: &mut Ctx) {
    const COUNTER: u32 = 0x0070_3ff7;
    let null = c.u64(A0) == 0;
    c.set32(V0, 0x0070_0000);
    if null {
        c.wb(COUNTER, 0);
    } else {
        c.set32(V1, 0x0070_0000);
        c.set32(V0, 1);
        c.wb(COUNTER, c.u32(V0) as u8);
    }
    return_value(c);
}

/// `FUN_002a75b0` — clears eight consecutive words starting at 0x006f37e0.
///
/// - Inputs: none. Output: v0 = final address 0x006f3860, v1 = -1.
/// - Origin: 0x002a75b0..0x002a75e4 (13 instructions).
pub fn clear_eight_words(c: &mut Ctx) {
    c.set32(V0, 0x006f_0000);
    c.set32(V1, 7);
    c.set32(V0, c.u32(V0).wrapping_add(0x37e0));
    loop {
        if !c.tick(0x002a_75c0) { return_value(c); return; }
        c.ww(c.u32(V0), 0);
        c.set32(V1, c.u32(V1).wrapping_sub(1));
        c.set32(V0, c.u32(V0).wrapping_add(0x10));
        if c.i64(V1) < 0 { break; }
    }
    return_value(c);
}

/// `FUN_002e7c30` — recombines the two halves of a0 into a 64-bit value.
///
/// - Inputs: a0 = value. Output: v0 = result (the temporaries a0/a1
///   are also modified, as in the original).
/// - Origin: 0x002e7c30..0x002e7c64 (13 instructions).
pub fn recombine_words(c: &mut Ctx) {
    c.set64(V0, c.u64(A0));
    c.set64(V0, (c.i64(V0) >> 32) as u64);
    c.set64(A1, c.u64(A0));
    c.set32(V1, 0x7fff_0000);
    c.set32(A0, 0xffff_0000);
    c.set64(A0, c.u64(A0) >> 32);
    c.set64(V1, c.u64(V1) | 0xffff);
    c.set64(A1, c.u64(A1) & c.u64(A0));
    c.set64(V0, c.u64(V0) & c.u64(V1));
    c.set64(V0, c.u64(V0) << 32);
    c.set64(A0, c.u64(A1) | c.u64(V0));
    c.set64(V0, c.u64(A0));
    return_value(c);
}

/// `FUN_002ec410` — prepares four arguments on the stack and calls
/// `FUN_002eb7a0`.
///
/// - Inputs: a0..a3 passed on the stack to the callee. Output: v0 of the callee.
/// - Origin: 0x002ec410..0x002ec43c (11 instructions, 1 call).
pub fn calls_with_four_arguments(c: &mut Ctx) {
    const FRAME_SIZE: u32 = 0x30;
    let sp = c.u32(SP).wrapping_sub(FRAME_SIZE);
    c.set32(SP, sp);
    c.ww(sp, c.u32(A0));
    c.wd(sp.wrapping_add(0x20), c.u64(RA));
    c.set64(A0, c.u64(SP));
    c.ww(sp.wrapping_add(4), c.u32(A1));
    c.ww(sp.wrapping_add(8), c.u32(A2));
    c.wd(sp.wrapping_add(0x10), c.u64(A3));
    call(c, 0x002e_b7a0);
    c.set64(RA, c.ld(sp.wrapping_add(0x20)));
    c.set32(SP, sp.wrapping_add(FRAME_SIZE));
    return_value(c);
}

/// `FUN_002ed008` — prepares five arguments on the stack and calls
/// `FUN_002ec498`.
///
/// - Inputs: a0..a3 (the 5th is already in memory). Output: v0 of the callee.
/// - Origin: 0x002ed008..0x002ed034 (11 instructions, 1 call).
pub fn calls_with_five_arguments(c: &mut Ctx) {
    const FRAME_SIZE: u32 = 0x20;
    let sp = c.u32(SP).wrapping_sub(FRAME_SIZE);
    c.set32(SP, sp);
    c.ww(sp, c.u32(A0));
    c.wd(sp.wrapping_add(0x10), c.u64(RA));
    c.set64(A0, c.u64(SP));
    c.ww(sp.wrapping_add(4), c.u32(A1));
    c.ww(sp.wrapping_add(8), c.u32(A2));
    c.ww(sp.wrapping_add(0x0c), c.u32(A3));
    call(c, 0x002e_c498);
    c.set64(RA, c.ld(sp.wrapping_add(0x10)));
    c.set32(SP, sp.wrapping_add(FRAME_SIZE));
    return_value(c);
}

/// `FUN_002e7e98` — calls the structure copy `FUN_002ec198` with the 64-bit word
/// read at `a0 + 8`, then forces v0 to zero.
///
/// - Inputs: a0 = pointer to the structure. Output: v0 = 0.
/// - Origin: 0x002e7e98..0x002e7ebc (9 instructions, 1 call).
pub fn copy_from_field(c: &mut Ctx) {
    let sp = prologue(c, 16);
    c.set64(A0, c.ld(c.u32(A0).wrapping_add(8)));
    c.set64(A1, c.u64(A0));
    call(c, 0x002e_c198);
    c.set64(V0, 0);
    epilogue(c, sp, 16);
}
