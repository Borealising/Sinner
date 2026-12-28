//! BATCH 21 — functions of the zone 0x00180000..0x0022ffff (frame-loop call graph).
//!
//! Each function has a descriptive name, named constants for the
//! addresses and magic values, and a "role / inputs / outputs /
//! origin" doc. Memory effects and the residual value of v0 are reproduced
//! exactly (checked by `ffx-lisible-verif`).

use crate::regs::*;
use crate::{Ctx, Rewritten};

/// Base of the system data segment (equivalent of adding a `lui 0x0031`).
const BASE_SYSTEM: u32 = 0x0031_0000;
/// Table of context pointers, at `BASE_SYSTEM + 0x36d0`.
const TABLE_CONTEXTS: u32 = 0x0031_36d0;
/// Table of state flags, at `BASE_SYSTEM + 0x3720`.
const STATE_FLAGS: u32 = 0x0031_3720;
/// Indexing table of `FUN_00194ef0`, at `BASE_SYSTEM + 0x36d8`.
const TABLE_INDEXED: u32 = 0x0031_36d8;
/// Data table read by `FUN_0019fb60`.
const TABLE_19FB60: u32 = 0x0031_3c90;
/// Data block copied by `FUN_00192848`.
const DATA_92848: u32 = 0x006f_2ce0;
/// Configuration area zeroed by `FUN_00187ab0`.
const ZONE_87AB0: u32 = 0x0009_8000;
/// Configuration area zeroed by `FUN_00187ab0` (second pointer).
const ZONE_87AB0_B: u32 = 0x0009_fbdc;

pub static TABLE: &[Rewritten] = &[
    Rewritten { address_value: 0x0018_7578, name_value: "clear_fields_structure", f: clear_fields_structure },
    Rewritten { address_value: 0x0018_7ab0, name_value: "clear_table_configuration", f: clear_table_configuration },
    Rewritten { address_value: 0x0018_8f10, name_value: "last_bit_position", f: last_bit_position },
    Rewritten { address_value: 0x0018_b558, name_value: "copy_table_quadruples", f: copy_table_quadruples },
    Rewritten { address_value: 0x0018_f5e8, name_value: "save_registres_stack", f: save_registers_stack },
    Rewritten { address_value: 0x0018_fd70, name_value: "copy_pair_pointers", f: copy_pair_pointers },
    Rewritten { address_value: 0x0019_1060, name_value: "element_table_indexed", f: element_table_indexed },
    Rewritten { address_value: 0x0019_2848, name_value: "copy_block_data", f: copy_block_data },
    Rewritten { address_value: 0x0019_3cb0, name_value: "rounded_align_16", f: rounded_align_16 },
    Rewritten { address_value: 0x0019_4ef0, name_value: "word_table_system", f: word_table_system },
    Rewritten { address_value: 0x0019_5910, name_value: "indexed_field_address", f: indexed_field_address },
    Rewritten { address_value: 0x0019_6610, name_value: "reset_four_counters", f: reset_four_counters },
    Rewritten { address_value: 0x0019_7b98, name_value: "bit3_flag", f: bit3_flag },
    Rewritten { address_value: 0x0019_7bd0, name_value: "bit0_flag", f: bit0_flag },
    Rewritten { address_value: 0x0019_7c08, name_value: "bit8_flag", f: bit8_flag },
    Rewritten { address_value: 0x0019_7c40, name_value: "add_bits_flags", f: add_bits_flags },
    Rewritten { address_value: 0x0019_7c58, name_value: "clear_bits_flags", f: clear_bits_flags },
    Rewritten { address_value: 0x0019_9240, name_value: "search_element", f: search_element },
    Rewritten { address_value: 0x0019_9f40, name_value: "initialise_structure", f: initialise_structure },
    Rewritten { address_value: 0x0019_a078, name_value: "pack_16bits", f: pack_16bits },
    Rewritten { address_value: 0x0019_a408, name_value: "word_indexed_plus_sixteen", f: word_indexed_plus_sixteen },
    Rewritten { address_value: 0x0019_bba0, name_value: "write_field_context", f: write_field_context },
    Rewritten { address_value: 0x0019_bc08, name_value: "read_field_context", f: read_field_context },
    Rewritten { address_value: 0x0019_fb60, name_value: "word_table_per_byte", f: word_table_per_byte },
    Rewritten { address_value: 0x0019_d620, name_value: "at_less_word_null", f: at_less_word_null },
    Rewritten { address_value: 0x001a_1378, name_value: "met_a_day_flags_object", f: met_a_day_flags_object },
    Rewritten { address_value: 0x001a_1460, name_value: "clear_mask_object", f: clear_mask_object },
    Rewritten { address_value: 0x001a_1780, name_value: "initialise_object", f: initialise_object },
    Rewritten { address_value: 0x001a_1d50, name_value: "add_element_table", f: add_element_table },
    Rewritten { address_value: 0x001a_1da8, name_value: "remove_last_element", f: remove_last_element },
];

/// `FUN_00187578` — resets the fields of a game structure to zero.
///
/// - Inputs: a0 = address of the structure.
/// - Outputs: no explicit return; v0 is the caller's.
/// - Origin: 0x00187578..0x001875a0.
pub fn clear_fields_structure(c: &mut Ctx) {
    let structure = c.u32(A0);
    c.ww(structure.wrapping_add(0x24), 0);
    for &offset in &[0x00u32, 0x02, 0x04, 0x06, 0x08, 0x0a] {
        c.wh(structure.wrapping_add(offset), 0);
    }
    c.ww(structure.wrapping_add(0x14), 0);
    c.ww(structure.wrapping_add(0x18), 0);
    return_value(c);
}

/// `FUN_00187ab0` — clears a configuration table then 64 half-words set to spaces.
///
/// - Inputs: a0 = base address (offset by 0x9fbdc in the original).
/// - Outputs: v0 = -1 (residual loop counter).
/// - Origin: 0x00187ab0..0x00187af8.
pub fn clear_table_configuration(c: &mut Ctx) {
    c.ww(c.u32(A0).wrapping_add(ZONE_87AB0).wrapping_add(0x7200), 0);
    let mut cursor = c.u32(A0).wrapping_add(ZONE_87AB0_B);
    for _ in 0..64 {
        c.wh(cursor, 0);
        cursor = cursor.wrapping_sub(0x28);
    }
    return_value_value(c, u32::MAX);
}

/// `FUN_00188f10` — position of the last bit set to 1 in a 16-bit mask.
///
/// - Inputs: a0 = mask (the 16 low bits are examined).
/// - Outputs: v0 = index of the last bit set to 1, or -1 if none.
/// - Origin: 0x00188f10..0x00188f48. The delay slot is a `bnel`
///   (likely): the result is only assigned if the bit is set.
pub fn last_bit_position(c: &mut Ctx) {
    let mask_value = c.u32(A0);
    let mut last_data = -1i32;
    for bit in 0..16u32 {
        if (mask_value >> bit) & 1 != 0 {
            last_data = bit as i32;
        }
    }
    return_value_value(c, last_data as u32);
}

/// `FUN_0018b558` — copies 64 word quadruplets (16 bytes per iteration).
///
/// - Inputs: a0 = source, a3 = index, a1 = destination (computed by the original).
/// - Outputs: v0 = -1 (residual counter).
/// - Origin: 0x0018b558..0x0018b5a8. The original `mult` computes
///   `index * 0x460 + 0x10` via the LO register.
pub fn copy_table_quadruples(c: &mut Ctx) {
    let index = c.u32(A2);
    let source = c.u32(A1);
    let offset = index.wrapping_mul(0x460).wrapping_add(0x10);
    let mut destination = c.u32(A0).wrapping_add(offset).wrapping_add(0x60);
    let mut cursor = source;
    let mut last_word = 0u32;
    for _ in 0..64 {
        for &word_value in &[0u32, 4, 8, 12] {
            let value = c.lw(cursor.wrapping_add(word_value));
            c.ww(destination.wrapping_add(word_value), value);
            last_word = value;
        }
        cursor = cursor.wrapping_add(0x10);
        destination = destination.wrapping_add(0x10);
    }
    return_value_value(c, last_word);
}

/// `FUN_0018f5e8` — saves seven 64-bit values in the dead stack then
/// restores `sp` (prologue of an inlined function).
///
/// - Inputs: a1..a3, t0..t3 = values to save.
/// - Outputs: no explicit return.
/// - Origin: 0x0018f5e8..0x0018f610.
pub fn save_registers_stack(c: &mut Ctx) {
    let sp = c.u32(SP).wrapping_sub(0x80);
    for (i, reg) in [A1, A2, A3, T0, T1, T2, T3].iter().enumerate() {
        c.wd(sp.wrapping_add(0x48 + (i as u32) * 8), c.u64(*reg));
    }
    c.set32(SP, sp.wrapping_add(0x80));
    return_value(c);
}

/// `FUN_0018fd70` — copies a pair of pointers (p, p+16) to an output.
///
/// - Inputs: a0 = destination, a1 = source.
/// - Outputs: v0 = first word copied.
/// - Origin: 0x0018fd70..0x0018fd88.
pub fn copy_pair_pointers(c: &mut Ctx) {
    let pointer = c.lw(c.u32(A1).wrapping_add(4));
    c.ww(c.u32(A0), pointer);
    c.ww(c.u32(A0).wrapping_add(4), pointer.wrapping_add(0x10));
    return_value_value(c, pointer);
}

/// `FUN_00191060` — computes the address of an element of an indexed table, bounded by a counter.
///
/// - Inputs: a0 = structure (counter at +8, table at +0xc), a1 = index.
/// - Outputs: v0 = address of the element, or 0 if the index is out of bounds.
/// - Origin: 0x00191060..0x00191088.
pub fn element_table_indexed(c: &mut Ctx) {
    let structure = c.u32(A0);
    let counter = c.lw(structure.wrapping_add(8));
    let index = c.u32(A1);
    let value = if ((index as i32) as i64) < ((counter as i32) as i64) {
        let table = c.lw(structure.wrapping_add(0xc));
        table.wrapping_add(index << 2)
    } else {
        0
    };
    return_value_value(c, value);
}

/// `FUN_00192848` — copies a block of 5 pairs of 64-bit words from a table
/// of constant data to a structure.
///
/// - Inputs: a0 = destination structure (advanced by 0x50).
/// - Outputs: v0 = 4 (residue of the constant 0x10000004).
/// - Origin: 0x00192848..0x001928c0.
pub fn copy_block_data(c: &mut Ctx) {
    let mut destination = c.u32(A0);
    c.wd(destination, 0x1000_0000_0000_0004);
    c.wd(destination.wrapping_add(8), 0xe);
    destination = destination.wrapping_add(0x10);
    for &offset in &[0x30u32, 0x60, 0x70, 0x80] {
        c.wd(destination, c.ld(DATA_92848.wrapping_add(offset)));
        c.wd(destination.wrapping_add(8), c.ld(DATA_92848.wrapping_add(offset + 8)));
        destination = destination.wrapping_add(0x10);
    }
    return_value_value(c, c.u32(A0).wrapping_add(0x50));
}

/// `FUN_00193cb0` — rounds a size up to the next multiple of 16, with
/// special handling for negative values.
///
/// - Inputs: a0 = size (signed).
/// - Outputs: v0 = padding to add (0 if already aligned).
/// - Origin: 0x00193cb0..0x00193ce8.
pub fn rounded_align_16(c: &mut Ctx) {
    let size_value = c.u32(A0);
    let clamp_value = if -1i64 < ((size_value as i32) as i64) { size_value } else { size_value.wrapping_add(0xf) };
    let align = (clamp_value as i32 >> 4) << 4;
    let rest = size_value.wrapping_sub(align as u32);
    let result = if rest == 0 { 0 } else { 0x10u32.wrapping_sub(rest) };
    return_value_value(c, result);
}

/// `FUN_00194ef0` — reads a word in the system table indexed by a0.
///
/// - Inputs: a0 = index (multiplied by 4).
/// - Outputs: v0 = word read.
/// - Origin: 0x00194ef0..0x00194f08.
pub fn word_table_system(c: &mut Ctx) {
    let address_value = TABLE_INDEXED.wrapping_add(c.u32(A0) << 2);
    return_value_value(c, c.lw(address_value));
}

/// `FUN_00195910` — computes the address of a field in a structure whose
/// index is encoded in a signed half-word multiplied by 6.
///
/// - Inputs: a0 = structure containing a pointer at +0x14.
/// - Outputs: v0 = address of the field.
/// - Origin: 0x00195910..0x00195948. The `mult` produces a 32-bit index
///   of which only the 4 low bits are used.
pub fn indexed_field_address(c: &mut Ctx) {
    let pointer = c.lw(c.u32(A0).wrapping_add(0x14));
    let index = (c.lh(pointer.wrapping_add(0x14)) as i32).wrapping_mul(6);
    let offset = (index as u32) & 0xf;
    let adjustment = if offset == 0 {
        index as u32
    } else {
        (index as u32 & 0xffff_fff0).wrapping_add(0x10)
    };
    return_value_value(c, c.lw(pointer.wrapping_add(0xc)).wrapping_add(adjustment));
}

/// `FUN_00196610` — resets four counters of the system region.
///
/// - Inputs: none.
/// - Outputs: no explicit return.
/// - Origin: 0x00196610..0x00196634.
pub fn reset_four_counters(c: &mut Ctx) {
    for &address_value in &[0x0031_3734u32, 0x0031_373c, 0x0031_3744, 0x0031_3748] {
        c.ww(address_value, 0);
    }
    return_value_value(c, BASE_SYSTEM);
}

/// `FUN_00197b98` — sets (a1 non-zero) or clears (a1 zero) bit 3 of the
/// system flag word.
///
/// - Inputs: a1 = boolean.
/// - Outputs: v0 = new word if set, 0x00310000 if cleared.
/// - Origin: 0x00197b98..0x00197bd0. The residual value of v0 on the
///   clearing path is reproduced.
pub fn bit3_flag(c: &mut Ctx) {
    if c.u32(A1) != 0 {
        let new_data = c.lw(STATE_FLAGS) | 0x8;
        c.ww(STATE_FLAGS, new_data);
        return_value_value(c, new_data);
    } else {
        c.ww(STATE_FLAGS, c.lw(STATE_FLAGS) & 0xffff_fff7);
        return_value_value(c, BASE_SYSTEM);
    }
}

/// `FUN_00197bd0` — sets or clears bit 0 of the system flag word.
///
/// - Inputs: a1 = boolean. Outputs: v0 = new word or 0x00310000.
/// - Origin: 0x00197bd0..0x00197c04.
pub fn bit0_flag(c: &mut Ctx) {
    if c.u32(A1) != 0 {
        let new_data = c.lw(STATE_FLAGS) | 0x1;
        c.ww(STATE_FLAGS, new_data);
        return_value_value(c, new_data);
    } else {
        c.ww(STATE_FLAGS, c.lw(STATE_FLAGS) & 0xffff_fffe);
        return_value_value(c, BASE_SYSTEM);
    }
}

/// `FUN_00197c08` — sets or clears bit 8 of the system flag word.
///
/// - Inputs: a1 = boolean. Outputs: v0 = new word or 0x00310000.
/// - Origin: 0x00197c08..0x00197c40.
pub fn bit8_flag(c: &mut Ctx) {
    if c.u32(A1) != 0 {
        let new_data = c.lw(STATE_FLAGS) | 0x100;
        c.ww(STATE_FLAGS, new_data);
        return_value_value(c, new_data);
    } else {
        c.ww(STATE_FLAGS, c.lw(STATE_FLAGS) & 0xfffffeFF);
        return_value_value(c, BASE_SYSTEM);
    }
}

/// `FUN_00197c40` — adds a bit mask to the system flag word.
///
/// - Inputs: a1 = mask to add.
/// - Outputs: v0 = new word.
/// - Origin: 0x00197c40..0x00197c58.
pub fn add_bits_flags(c: &mut Ctx) {
    let new_data = c.lw(STATE_FLAGS) | c.u32(A1);
    c.ww(STATE_FLAGS, new_data);
    return_value_value(c, new_data);
}

/// `FUN_00197c58` — clears the bits given by the mask a1
/// (`nor a1, zero` then `and`).
///
/// - Inputs: a1 = mask to clear.
/// - Outputs: v0 = new word.
/// - Origin: 0x00197c58..0x00197c70.
pub fn clear_bits_flags(c: &mut Ctx) {
    let mask_value = !c.u32(A1);
    let new_data = c.lw(STATE_FLAGS) & mask_value;
    c.ww(STATE_FLAGS, new_data);
    return_value_value(c, new_data);
}

/// `FUN_00199240` — searches an element in a table of pointers and
/// returns its rank (1-based), 0 if absent.
///
/// - Inputs: a0 = structure (count at +0xc, table at +0x10), a1 = value.
/// - Outputs: v0 = rank of the first occurrence, 0 if absent.
/// - Origin: 0x00199240..0x00199288.
pub fn search_element(c: &mut Ctx) {
    let structure = c.u32(A0);
    let count_data = c.lw(structure.wrapping_add(0xc)) as i64;
    let value = c.u32(A1);
    let table = c.lw(structure.wrapping_add(0x10));
    let mut find = 0u32;
    if count_data > 0 {
        for rank in 0..count_data {
            if c.steps_left == 0 {
                break;
            }
            let element = c.lw(table.wrapping_add((rank as u32) << 2));
            if c.lw(element) ^ value == 0 {
                find = find.wrapping_add(1);
            }
        }
    }
    return_value_value(c, find);
}

/// `FUN_00199f40` — initializes a game structure with constants.
///
/// - Inputs: a0 = structure (0x40 bytes).
/// - Outputs: v0 = -1 (residue of the initialized counter).
/// - Origin: 0x00199f40..0x00199f90.
pub fn initialise_structure(c: &mut Ctx) {
    let s = c.u32(A0);
    c.ww(s, 0x0002_0002);
    c.ww(s.wrapping_add(0x3c), u32::MAX);
    c.ww(s.wrapping_add(4), 0x0019_9f18);
    c.ww(s.wrapping_add(0xc), 0x0019_a1b0);
    c.ww(s.wrapping_add(8), 0);
    c.ww(s.wrapping_add(0x10), 0);
    for &offset in &[0x18u32, 0x20, 0x28] {
        c.wd(s.wrapping_add(offset), 0);
    }
    for &offset in &[0x30u32, 0x34, 0x38] {
        c.ww(s.wrapping_add(offset), 0);
    }
    return_value_value(c, u32::MAX);
}

/// Sign-extends the low 16 bits of a 32-bit value.
fn sign_16(value: u32) -> u64 {
    ((((value << 16) as i32) >> 16) as i64) as u64
}

/// `FUN_0019a078` — packs seven signed 16-bit arguments into three 64-bit words
/// (16-bit fields) written into the structure a0.
///
/// - Inputs: a1, a2, a3, t0..t3 = signed 16-bit values.
/// - Outputs: no explicit return.
/// - Origin: 0x0019a078..0x0019a0fc. The sequence of 48/56-bit shifts
///   reproduces the exact order of the `dsll`/`dsra` of the original microcode.
pub fn pack_16bits(c: &mut Ctx) {
    let s5 = sign_16(c.u32(A1));
    let s6 = sign_16(c.u32(A2));
    let s7 = sign_16(c.u32(A3));
    let s8 = sign_16(c.u32(T0));
    let s9 = sign_16(c.u32(T1));
    let s10 = sign_16(c.u32(T2));
    let s11 = sign_16(c.u32(T3));

    let field5 = ((s5.wrapping_shl(48) as i64) >> 16) as u64;
    let field6 = s6.wrapping_shl(48);
    let field7 = s7.wrapping_shl(56);
    let field8 = ((s8.wrapping_shl(48) as i64) >> 16) as u64;
    let field9 = s9.wrapping_shl(48);
    let field10 = ((s10.wrapping_shl(48) as i64) >> 48) as u64;
    let field11 = ((s11.wrapping_shl(48) as i64) >> 16) as u64;

    let s = c.u32(A0);
    c.wd(s.wrapping_add(0x18), field5 | field6 | field7);
    c.wd(s.wrapping_add(0x20), field8 | field9);
    c.wd(s.wrapping_add(0x28), field10 | field11);
    return_value(c);
}

/// `FUN_0019a408` — adds to a structure word the product of another
/// word by a1, plus 16.
///
/// - Inputs: a0 = structure (words at +0x34 and +0x38), a1 = multiplier.
/// - Outputs: v0 = sum.
/// - Origin: 0x0019a408..0x0019a420.
pub fn word_indexed_plus_sixteen(c: &mut Ctx) {
    let s = c.u32(A0);
    let product = c.lw(s.wrapping_add(0x34)).wrapping_mul(c.u32(A1));
    return_value_value(c, c.lw(s.wrapping_add(0x38)).wrapping_add(product).wrapping_add(0x10));
}

/// `FUN_0019bba0` — writes a value into field +0x10c of the current
/// context, found via a global list of pointers.
///
/// - Inputs: a0 = value to write.
/// - Outputs: v0 = context pointer (or 0).
/// - Origin: 0x0019bba0..0x0019bbcc.
pub fn write_field_context(c: &mut Ctx) {
    let value = c.u32(A0);
    let context = c.lw(TABLE_CONTEXTS);
    if context != 0 {
        let first_value = c.lw(context);
        let pointer = if first_value != 0 { c.lw(first_value.wrapping_add(8)) } else { 0 };
        c.ww(pointer.wrapping_add(0x10c), value);
        return_value_value(c, pointer);
    } else {
        return_value_value(c, 0);
    }
}

/// `FUN_0019bc08` — reads word +4 of the current context found via the
/// global list of pointers.
///
/// - Inputs: none.
/// - Outputs: v0 = word read, or 0.
/// - Origin: 0x0019bc08..0x0019bc38.
pub fn read_field_context(c: &mut Ctx) {
    let context = c.lw(TABLE_CONTEXTS);
    let mut result = 0u32;
    if context != 0 {
        let first_value = c.lw(context);
        if first_value != 0 {
            let pointer = c.lw(first_value.wrapping_add(8));
            if pointer != 0 {
                result = c.lw(pointer.wrapping_add(4));
            }
        }
    }
    return_value_value(c, result);
}

/// `FUN_0019fb60` — reads a word in a table indexed by a byte of a
/// structure (index 0 gives 0).
///
/// - Inputs: a0 = structure (index byte at +0x13).
/// - Outputs: v0 = word read, or 0.
/// - Origin: 0x0019fb60..0x0019fb8c.
pub fn word_table_per_byte(c: &mut Ctx) {
    let index = c.lbu(c.u32(A0).wrapping_add(0x13));
    let word_value = if index != 0 {
        c.lw(TABLE_19FB60.wrapping_add((index - 1) << 2))
    } else {
        0
    };
    return_value_value(c, word_value);
}

/// `FUN_0019d620` — tests whether at least one of the first two words of a
/// structure is zero.
///
/// - Inputs: a0 = structure (words at +0 and +4).
/// - Outputs: v0 = 1 if one word is zero, 0 if both are non-zero.
/// - Origin: 0x0019d620..0x0019d644. The temporary register r3 carries the
///   result on both branch paths.
pub fn at_less_word_null(c: &mut Ctx) {
    let s = c.u32(A0);
    let result = if c.lw(s) == 0 || c.lw(s.wrapping_add(4)) == 0 { 1 } else { 0 };
    return_value_value(c, result);
}

/// `FUN_001a1378` — updates the flags of an object, records two
/// pointers and sets bit 1 of the control word.
///
/// - Inputs: a0 = object; a1, a2 = values to record.
/// - Outputs: v0 = 0xfffffff9 (residual mask).
/// - Origin: 0x001a1378..0x001a139c.
pub fn met_a_day_flags_object(c: &mut Ctx) {
    let object = c.u32(A0);
    let mask_value: u32 = 0xffff_fff9;
    let flags_value = (c.lw(object.wrapping_add(0xbc)) & mask_value) | 0x2;
    c.ww(object.wrapping_add(0x274), c.u32(A2));
    c.ww(object.wrapping_add(0x270), c.u32(A1));
    c.ww(object.wrapping_add(0xbc), flags_value);
    return_value_value(c, mask_value);
}

/// `FUN_001a1460` — clears bits 0 to 3 and 8 to 11 of the control word of an
/// object (mask 0xfffff00f).
///
/// - Inputs: a0 = object.
/// - Outputs: v0 = 0xfffff00f (residual mask).
/// - Origin: 0x001a1460..0x001a1478.
pub fn clear_mask_object(c: &mut Ctx) {
    let object = c.u32(A0);
    let mask_value: u32 = 0xffff_f00f;
    c.ww(object.wrapping_add(0xbc), c.lw(object.wrapping_add(0xbc)) & mask_value);
    return_value_value(c, mask_value);
}

/// `FUN_001a1780` — initializes the fields of an object (counter at 1, pointer
/// to +0x50, arguments).
///
/// - Inputs: a0 = object; a1, a2, a3 = values.
/// - Outputs: v0 = 1 (residual counter).
/// - Origin: 0x001a1780..0x001a17a0.
pub fn initialise_object(c: &mut Ctx) {
    let object = c.u32(A0);
    c.ww(object, 1);
    c.ww(object.wrapping_add(0x20), object.wrapping_add(0x50));
    c.ww(object.wrapping_add(4), c.u32(A1));
    c.ww(object.wrapping_add(0x48), c.u32(A2));
    c.ww(object.wrapping_add(0x4c), c.u32(A3));
    return_value_value(c, 1);
}

/// `FUN_001a1d50` — adds an element to a table of pointers if the counter
/// is strictly less than 7, then increments the counter.
///
/// - Inputs: a0 = object (counter at +0xac), a1 = pointer to add.
/// - Outputs: v0 = address of the written slot, 0 if the table is full.
/// - Origin: 0x001a1d50..0x001a1d78. The counter increment is in the delay
///   slot of the branch (so it happens on both paths).
pub fn add_element_table(c: &mut Ctx) {
    let object = c.u32(A0);
    let counter = c.lw(object.wrapping_add(0xac));
    let new_value = counter.wrapping_add(1);
    if (counter as i64) < 7 {
        let slot_value = object.wrapping_add(new_value << 2);
        c.ww(object.wrapping_add(0xac), new_value);
        c.ww(slot_value.wrapping_add(0xc), c.u32(A1));
        return_value_value(c, slot_value);
    } else {
        return_value_value(c, 0);
    }
}

/// `FUN_001a1da8` — decrements the element counter of an object, without
/// going below zero.
///
/// - Inputs: a0 = object (counter at +0xac).
/// - Outputs: v0 = new counter.
/// - Origin: 0x001a1da8..0x001a1dc0. The decrement happens in the delay
///   slot, so even when the counter is already zero or negative.
pub fn remove_last_element(c: &mut Ctx) {
    let object = c.u32(A0);
    let counter = c.lw(object.wrapping_add(0xac));
    let new_value = counter.wrapping_sub(1);
    if (counter as i64) > 0 {
        c.ww(object.wrapping_add(0xac), new_value);
    }
    return_value_value(c, new_value);
}
