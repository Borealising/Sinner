//! BATCH 14 — functions of the frame loop and of its call graph (depth 2).
//!
//! Each function keeps its original name `FUN_xxxxxxxx`, its observed role, its
//! arguments/return and the uncertainties. The addresses are named constants;
//! `return_value_value` reproduces the write of v0 by `addiu`/`lw`/`lb`,
//! `return_value` the functions without an explicit result (v0 unchanged).
//!
//! This batch only contains functions without calls, without COP1/COP2/MMI: the
//! unobservable temporary registers may therefore differ freely.

use crate::regs::*;
use crate::{Ctx, Rewritten};

/// Global word read by `FUN_001038f8` (0x00300000 + 0x3550).
const WORD_303550: u32 = 0x0030_3550;
/// Two structure addresses returned as they are, used as a table base
/// by their callers.
const BASE_TABLE_E8F0: u32 = 0x0057_e8f0;
const BASE_TABLE_E8B0: u32 = 0x0057_e8b0;
/// Signed byte at offset 0x192 of the object passed in a0.
const OBJECT_FIELD_192: u32 = 0x0000_0192;
/// Signed byte at offset 0x191 of the object passed in a0.
const OBJECT_FIELD_191: u32 = 0x0000_0191;
/// Byte counter incremented by `FUN_00107d60`.
const COUNTER_57E9DC: u32 = 0x0057_e9dc;
/// Signed byte read by `FUN_0010b9f8`.
const flag_57eae8: u32 = 0x0057_eae8;
/// Byte written by `FUN_0010f9e0`.
const flag_57eb74: u32 = 0x0057_eb74;
/// Word read by `FUN_00115ea0`.
const WORD_57F650: u32 = 0x0057_f650;
/// Signed byte read by `FUN_00115ff0` (debug flag of the frame loop).
const flag_57f680: u32 = 0x0057_f680;
/// Word exchanged by `FUN_00118058`.
const WORD_580444: u32 = 0x0058_0444;
/// Constants returned as they are.
const VALUE_118FF8: u32 = 0x0008_4000;
const VALUE_1BF3F0: u32 = 0x0031_d1dc;
/// Two display-state bytes written by the accessors 0x119028/0x119038.
const BYTE_307EB4: u32 = 0x0030_7eb4;
const BYTE_307EB5: u32 = 0x0030_7eb5;
/// Two state words written together by `FUN_0011a588`.
const WORD_307F40: u32 = 0x0030_7f40;
const WORD_307F44: u32 = 0x0030_7f44;
/// System state bytes read/written by the accessors 0x11a578..0x11ad60.
const BYTE_580823: u32 = 0x0058_0823;
const BYTE_580833: u32 = 0x0058_0833;
const BYTE_5808B4: u32 = 0x0058_08b4;
/// System state word written by `FUN_0011d800`.
const WORD_580920: u32 = 0x0058_0920;
/// Signed byte read by `FUN_001ae510`.
const BYTE_317300: u32 = 0x0031_7300;
/// Global word read by `FUN_001b4190`.
const WORD_662570: u32 = 0x0066_2570;
/// Three words written by `FUN_001efaa8` (base + 0xb4/b8/bc).
const BASE_6632B4: u32 = 0x0066_32b4;
/// Counter word written by 0x1f6e80/0x1f6e90.
const WORD_32363C: u32 = 0x0032_363c;
/// Word read by `FUN_002d2050`.
const WORD_78AC80: u32 = 0x0078_ac80;
/// Incremented counter (word): 0x00790000 + 0xffffb124.
const COUNTER_78B124: u32 = 0x0078_b124;
/// Signed byte read by the last accessor.
const BYTE_5661F0: u32 = 0x0056_61f0;

pub static TABLE: &[Rewritten] = &[
    Rewritten { address_value: 0x0010_38f8, name_value: "read_counter_303550", f: read_counter_303550 },
    Rewritten { address_value: 0x0010_6420, name_value: "base_table_e8f0", f: base_table_e8f0 },
    Rewritten { address_value: 0x0010_6430, name_value: "base_table_e8b0", f: base_table_e8b0 },
    Rewritten { address_value: 0x0010_7b18, name_value: "read_field_192_sign", f: read_field_192_sign },
    Rewritten { address_value: 0x0010_7d60, name_value: "increment_counter_57e9dc", f: increment_counter_57e9dc },
    Rewritten { address_value: 0x0010_b9f8, name_value: "read_flag_57eae8", f: read_flag_57eae8 },
    Rewritten { address_value: 0x0010_d6c0, name_value: "base_table_eafc", f: base_table_eafc },
    Rewritten { address_value: 0x0010_f9e0, name_value: "write_flag_57eb74", f: write_flag_57eb74 },
    Rewritten { address_value: 0x0011_0560, name_value: "read_field_191_sign", f: read_field_191_sign },
    Rewritten { address_value: 0x0011_5ea0, name_value: "read_word_57f650", f: read_word_57f650 },
    Rewritten { address_value: 0x0011_5ff0, name_value: "read_flag_57f680", f: read_flag_57f680 },
    Rewritten { address_value: 0x0011_8058, name_value: "replace_word_580444", f: replace_word_580444 },
    Rewritten { address_value: 0x0011_8ff8, name_value: "constant_84000", f: constant_84000 },
    Rewritten { address_value: 0x0011_9028, name_value: "write_byte_307eb4", f: write_byte_307eb4 },
    Rewritten { address_value: 0x0011_9038, name_value: "write_byte_307eb5", f: write_byte_307eb5 },
    Rewritten { address_value: 0x0011_a578, name_value: "read_byte_580823", f: read_byte_580823 },
    Rewritten { address_value: 0x0011_a588, name_value: "write_two_words_307f", f: write_two_words_307f },
    Rewritten { address_value: 0x0011_a5a0, name_value: "write_byte_580823", f: write_byte_580823 },
    Rewritten { address_value: 0x0011_abb8, name_value: "read_byte_580833", f: read_byte_580833 },
    Rewritten { address_value: 0x0011_ad50, name_value: "replace_byte_5808b4", f: replace_byte_5808b4 },
    Rewritten { address_value: 0x0011_ad60, name_value: "read_byte_5808b4", f: read_byte_5808b4 },
    Rewritten { address_value: 0x0011_d800, name_value: "write_word_580920", f: write_word_580920 },
    Rewritten { address_value: 0x001a_e510, name_value: "read_byte_317300", f: read_byte_317300 },
    Rewritten { address_value: 0x001b_4190, name_value: "read_word_662570", f: read_word_662570 },
    Rewritten { address_value: 0x001b_f3f0, name_value: "constant_31d1dc", f: constant_31d1dc },
    Rewritten { address_value: 0x001e_faa8, name_value: "write_three_words_6632", f: write_three_words_6632 },
    Rewritten { address_value: 0x001f_6e90, name_value: "increment_counter_32363c", f: increment_counter_32363c },
    Rewritten { address_value: 0x002d_2050, name_value: "read_word_78ac80", f: read_word_78ac80 },
    Rewritten { address_value: 0x002d_3d88, name_value: "increment_counter_78b124", f: increment_counter_78b124 },
    Rewritten { address_value: 0x002d_9768, name_value: "read_flag_5661f0", f: read_flag_5661f0 },
];

/// `FUN_001038f8` — returns the global word 0x00303550.
/// No argument; return v0 = `lw(0x00303550)`. Exact role unknown
/// (probably a system state counter read by the frame loop).
pub fn read_counter_303550(c: &mut Ctx) {
    return_value_value(c, c.lw(WORD_303550));
}

/// `FUN_00106420` — returns the base address of a table (0x0057e8f0).
/// No argument, no effect; return v0 = constant.
pub fn base_table_e8f0(c: &mut Ctx) {
    return_value_value(c, BASE_TABLE_E8F0);
}

/// `FUN_00106430` — returns the base address of a neighbouring table (0x0057e8b0).
pub fn base_table_e8b0(c: &mut Ctx) {
    return_value_value(c, BASE_TABLE_E8B0);
}

/// `FUN_00107b18` — field 0x192 of the object `a0`, read as a SIGNED byte (`lb`).
/// Return v0 = value sign-extended to 32 bits.
pub fn read_field_192_sign(c: &mut Ctx) {
    return_value_value(c, c.lb(c.u32(A0).wrapping_add(OBJECT_FIELD_192)));
}

/// `FUN_00107d60` — increments the byte 0x0057e9dc and returns the new value.
/// The original computes `v0 = zero + 1` (not `a0 + 1`) then writes `v0`: the
/// value written is 1, whatever the arguments. Return v0 = 1.
pub fn increment_counter_57e9dc(c: &mut Ctx) {
    let next_value = 1u32;
    c.wb(COUNTER_57E9DC, next_value as u8);
    return_value_value(c, next_value);
}

/// `FUN_0010b9f8` — reads the signed byte 0x0057eae8 (system state flag).
pub fn read_flag_57eae8(c: &mut Ctx) {
    return_value_value(c, c.lb(flag_57eae8));
}

/// `FUN_0010d6c0` — returns the address 0x0057eafc (table base).
pub fn base_table_eafc(c: &mut Ctx) {
    return_value_value(c, 0x0057_eafc);
}

/// `FUN_0010f9e0` — writes `a0` into the byte 0x0057eb74.
/// Return v0 = 0x00580000: the base is loaded into v0 (`lui v0`) before being
/// used as a pointer; it remains observable on exit.
pub fn write_flag_57eb74(c: &mut Ctx) {
    c.wb(flag_57eb74, c.u32(A0) as u8);
    return_value_value(c, 0x0058_0000);
}

/// `FUN_00110560` — field 0x191 of the object `a0`, read as a SIGNED byte.
pub fn read_field_191_sign(c: &mut Ctx) {
    return_value_value(c, c.lb(c.u32(A0).wrapping_add(OBJECT_FIELD_191)));
}

/// `FUN_00115ea0` — reads the word 0x0057f650 (state pointer of the frame loop).
pub fn read_word_57f650(c: &mut Ctx) {
    return_value_value(c, c.lw(WORD_57F650));
}

/// `FUN_00115ff0` — reads the signed byte 0x0057f680 (debug flag).
pub fn read_flag_57f680(c: &mut Ctx) {
    return_value_value(c, c.lb(flag_57f680));
}

/// `FUN_00118058` — replaces the word 0x00580444 by `a0 & 1`, returns the old one.
/// The original masks a0 with 1 (`andi`) before the write (`sw`).
pub fn replace_word_580444(c: &mut Ctx) {
    let old_data = c.lw(WORD_580444);
    c.ww(WORD_580444, c.u32(A0) & 1);
    return_value_value(c, old_data);
}

/// `FUN_00118ff8` — returns the constant 0x00084000 (EE load address).
pub fn constant_84000(c: &mut Ctx) {
    return_value_value(c, VALUE_118FF8);
}

/// `FUN_00119028` — writes `a0` into the byte 0x00307eb4 (display mode).
/// Return v0 = 0x00300000 (base loaded into v0 by the original).
pub fn write_byte_307eb4(c: &mut Ctx) {
    c.wb(BYTE_307EB4, c.u32(A0) as u8);
    return_value_value(c, 0x0030_0000);
}

/// `FUN_00119038` — writes `a0` into the byte 0x00307eb5 (display mode).
/// Return v0 = 0x00300000.
pub fn write_byte_307eb5(c: &mut Ctx) {
    c.wb(BYTE_307EB5, c.u32(A0) as u8);
    return_value_value(c, 0x0030_0000);
}

/// `FUN_0011a578` — reads the signed byte 0x00580823 (game system state).
pub fn read_byte_580823(c: &mut Ctx) {
    return_value_value(c, c.lb(BYTE_580823));
}

/// `FUN_0011a588` — writes two state words: 0x00307f40 = a0, 0x00307f44 = a1.
/// Return v0 = 0x00300000 (base loaded into v0 by the original).
pub fn write_two_words_307f(c: &mut Ctx) {
    c.ww(WORD_307F40, c.u32(A0));
    c.ww(WORD_307F44, c.u32(A1));
    return_value_value(c, 0x0030_0000);
}

/// `FUN_0011a5a0` — writes `a0` into the byte 0x00580823.
/// Return v0 = 0x00580000.
pub fn write_byte_580823(c: &mut Ctx) {
    c.wb(BYTE_580823, c.u32(A0) as u8);
    return_value_value(c, 0x0058_0000);
}

/// `FUN_0011abb8` — reads the signed byte 0x00580833.
pub fn read_byte_580833(c: &mut Ctx) {
    return_value_value(c, c.lb(BYTE_580833));
}

/// `FUN_0011ad50` — replaces the byte 0x005808b4 by `a0`, returns the old one (signed).
pub fn replace_byte_5808b4(c: &mut Ctx) {
    let old_data = c.lb(BYTE_5808B4);
    c.wb(BYTE_5808B4, c.u32(A0) as u8);
    return_value_value(c, old_data);
}

/// `FUN_0011ad60` — reads the signed byte 0x005808b4.
pub fn read_byte_5808b4(c: &mut Ctx) {
    return_value_value(c, c.lb(BYTE_5808B4));
}

/// `FUN_0011d800` — writes 3 into the word 0x00580920 (residual value v0 = 3).
/// No argument: the original does `addiu v0, zero, 3` then `sw v0, ...`.
pub fn write_word_580920(c: &mut Ctx) {
    let three = 3u32;
    c.ww(WORD_580920, three);
    return_value_value(c, three);
}

/// `FUN_001ae510` — reads the signed byte 0x00317300 (script flag).
pub fn read_byte_317300(c: &mut Ctx) {
    return_value_value(c, c.lb(BYTE_317300));
}

/// `FUN_001b4190` — reads the word 0x00662570 (pointer to the battle scene).
pub fn read_word_662570(c: &mut Ctx) {
    return_value_value(c, c.lw(WORD_662570));
}

/// `FUN_001bf3f0` — returns the constant 0x0031d1dc.
pub fn constant_31d1dc(c: &mut Ctx) {
    return_value_value(c, VALUE_1BF3F0);
}

/// `FUN_001efaa8` — writes three words into the battle structure 0x0066xxxx:
/// base+0xb4 = a0, base+0xb8 = a0+a1, base+0xbc = a0+a2.
/// Return v0 = 0x00660000 (residual value of the base loaded into v0).
pub fn write_three_words_6632(c: &mut Ctx) {
    let base = c.u32(A0);
    c.ww(BASE_6632B4, base);
    c.ww(BASE_6632B4.wrapping_add(4), base.wrapping_add(c.u32(A1)));
    c.ww(BASE_6632B4.wrapping_add(8), base.wrapping_add(c.u32(A2)));
    return_value_value(c, 0x0066_0000);
}

/// `FUN_001f6e90` — increments the word 0x0032363c (1 per call), return v0 = 1.
pub fn increment_counter_32363c(c: &mut Ctx) {
    let un = 1u32;
    c.ww(WORD_32363C, un);
    return_value_value(c, un);
}

/// `FUN_002d2050` — reads the word 0x0078ac80 (VBlank counter).
pub fn read_word_78ac80(c: &mut Ctx) {
    return_value_value(c, c.lw(WORD_78AC80));
}

/// `FUN_002d3d88` — increments the word 0x0078b124 (image counter), return v0 = 1.
pub fn increment_counter_78b124(c: &mut Ctx) {
    let un = 1u32;
    c.ww(COUNTER_78B124, un);
    return_value_value(c, un);
}

/// `FUN_002d9768` — reads the signed byte 0x005661f0 (debug flag).
pub fn read_flag_5661f0(c: &mut Ctx) {
    return_value_value(c, c.lb(BYTE_5661F0));
}
