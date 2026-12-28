//! Batch 7: primitives of the game's graphics command list and service routines
//! reached by the frame loop `FUN_0011b2b8` (depth 2 to 4).
//!
//! Overview of the groups:
//! - `emets_*` (0x0011d998..0x0011e308): emitters of 16-byte graphics commands
//!   into the buffer `0x00580928`, indexed by the counter `0x00580920`;
//! - `class_node_per_category` (0x0011c838): registration of a node in
//!   the sorted lists of 0x005808c8;
//! - linear allocation (`allocate_block_64_multiple`), pseudo-random generator,
//!   object tables (0x001a/0x001b/0x001c/0x001e/0x001f);
//! - variable-length entry lists, display flags and device
//!   (0x0014/0x001d/0x0020/0x0021/0x002d).
//!
//! A graphics command is a quadword: header, word count, then
//! the command words. The counter `INDEX_PACKET` is incremented in the delay slot of the
//! original `jr ra`, that is to say the memory write takes place in all cases
//! (reproduced).
//!
//! Common rule: each call to another game function goes through
//! `regs::call` (equivalent of `jal`). Residual values of v0 are
//! reproduced path by path, because the verification bench compares v0.

use crate::regs::*;
use crate::{Ctx, Rewritten};

/// Number of commands already written to the buffer (32-bit word).
const INDEX_PACKET: u32 = 0x0058_0920;
/// Base address of the command buffer (32-bit word).
const PACKET_BUFFER: u32 = 0x0058_0928;
/// Size of a command quadword.
const COMMAND_SIZE: u32 = 16;
/// Table of eight categories of 24 bytes (0x005808c8) used by
/// `class_node_per_category`.
const TABLE_CATEGORIES: u32 = 0x0058_08c8;
/// Size of an entry of `TABLE_CATEGORIES`.
const CATEGORY_SIZE: u32 = 24;
/// Start of the two screen dimension words (0x00307f40, 0x00307f44),
/// used by `emit_rectangle_center`: the centre is (4096 - dimension) / 2.
const DIMENSIONS_SCREEN: u32 = 0x0030_7f40;
/// Pointer to the object table (32-bit word): each entry is 80 bytes,
/// followed by a second area at `+2480`.
const TABLE_OBJECTS: u32 = 0x0066_2578;
/// Size of an entry of `TABLE_OBJECTS`.
const OBJECT_SIZE: u32 = 80;
/// Offset of the second area of an entry.
const SECOND_ZONE_OBJECT: u32 = 2480;
/// Head of the pseudo-random generator: state (word) per index.
const RANDOM_STATES: u32 = 0x0065_fe30;
/// Generator multipliers (word per index).
const RANDOM_MULTIPLIERS: u32 = 0x0031_7138;
/// Generator shuffle masks (half-word per index).
const RANDOM_MASKS: u32 = 0x0031_7248;
/// Current write pointer of the graphics commands (32-bit word): variant
/// of `PACKET_BUFFER` used by the functions 0x001f.....
const OBJECTS_COMMANDS_CURSOR: u32 = 0x0066_32c0;
/// Table of 8-byte graphics entries (0x00661890) and its counter
/// (0x00661888, maximum 16 entries).
const QUADRUPLES_HALF_WORDS: u32 = 0x0066_1890;
const COUNTER_QUADRUPLES: u32 = 0x0066_1888;
/// Maximum number of entries of `QUADRUPLES_HALF_WORDS`.
const MAX_QUADRUPLES: u32 = 16;
/// Table of two-byte state pointers: 0x0067ab00 + row*128 + column*4.
const TABLE_POINTERS_STATE: u32 = 0x0066_ab00;
/// Four state words tested by `four_active_inputs`.
const INPUTS_ACTIVES_BASE: u32 = 0x0078_ba08;
/// Addresses of the called functions.
const FN_A_1B4278: u32 = 0x001b_4278;
const FN_A_1B4288: u32 = 0x001b_4288;
const FN_A_1B66E0: u32 = 0x001b_66e0;
const FN_A_1BB140: u32 = 0x001b_b140;
const FN_A_14D718: u32 = 0x0014_d718;
const FN_A_1FDDD8: u32 = 0x001f_ddd8;
const FN_A_1EFA30: u32 = 0x001e_fa30;
/// Allocation cursor of a buffer (32-bit word): each request is rounded
/// up to a multiple of 64 bytes and the cursor advances by as much.
const ALLOCATION_CURSOR: u32 = 0x0066_2fe0;
const FN_A_252038: u32 = 0x0025_2038;
const FN_A_2521A0: u32 = 0x0025_21a0;
const FN_A_2D62B8: u32 = 0x002d_62b8;
const FN_A_2D70A0: u32 = 0x002d_70a0;
const FN_A_2D7090: u32 = 0x002d_7090;
const FN_A_2527F8: u32 = 0x0025_27f8;
const FN_A_252830: u32 = 0x0025_2830;
const FN_A_1F41C0: u32 = 0x001f_41c0;
/// Object table 0x0068f440: 8 entries of 32 bytes (256 bytes per page,
/// page index = a0 of `reset_eight_inputs`).
const TABLE_EIGHT_INPUTS: u32 = 0x0068_f440;
/// Table of 16-byte entries at 0x00692458 (index = a0).
const TABLE_INPUTS_692458: u32 = 0x0069_2458;
/// Structure of the secondary device at 0x00692658.
const INPUT_692658: u32 = 0x0069_2658;
/// Two delay / counter bytes at 0x003193f1 and 0x003193f2.
const DELAY_3193F1: u32 = 0x0031_93f1;
/// Flag word at 0x0058f91c (half-word).
const flags_58f91c: u32 = 0x0058_f91c;
const FN_A_1105E0: u32 = 0x0011_05e0;
const FN_A_1B3418: u32 = 0x001b_3418;
const FN_A_216FA0: u32 = 0x0021_6fa0;
const FN_A_205FB8: u32 = 0x0020_5fb8;
const FN_A_20E178: u32 = 0x0020_e178;
const FN_A_2D7BE0: u32 = 0x002d_7be0;
const FN_A_2D8640: u32 = 0x002d_8640;
const FN_A_2171F8: u32 = 0x0021_71f8;
const FN_A_2F05E8: u32 = 0x002f_05e8;

pub static TABLE: &[Rewritten] = &[
    Rewritten { address_value: 0x0011_c838, name_value: "class_node_per_category", f: class_node_per_category },
    Rewritten { address_value: 0x0011_d998, name_value: "emit_command_bytes", f: emit_command_bytes },
    Rewritten { address_value: 0x0011_dbf0, name_value: "emit_rectangle_color", f: emit_rectangle_color },
    Rewritten { address_value: 0x0011_e100, name_value: "emit_rectangle_center", f: emit_rectangle_center },
    Rewritten { address_value: 0x0011_e2c8, name_value: "emit_square_uniform", f: emit_square_uniform },
    Rewritten { address_value: 0x0011_e308, name_value: "emit_square_gradient", f: emit_square_gradient },
    Rewritten { address_value: 0x001c_cb80, name_value: "zero_fill", f: zero_fill },
    Rewritten { address_value: 0x001b_6790, name_value: "apply_input_if_present", f: apply_input_if_present },
    Rewritten { address_value: 0x001b_4300, name_value: "variant_per_object_input", f: variant_per_object_input },
    Rewritten { address_value: 0x001a_cf68, name_value: "advance_generator_pseudo_random", f: advance_generator_pseudo_random },
    Rewritten { address_value: 0x001b_b320, name_value: "bit_2_de_l_byte_592", f: bit_2_de_l_byte_592 },
    Rewritten { address_value: 0x001b_b190, name_value: "zone_object_per_state", f: zone_object_per_state },
    Rewritten { address_value: 0x001f_1d08, name_value: "emit_command_texture_uv", f: emit_command_texture_uv },
    Rewritten { address_value: 0x001b_1b78, name_value: "add_quadruple_half_words", f: add_quadruple_half_words },
    Rewritten { address_value: 0x0020_68b0, name_value: "write_two_bytes_in_input", f: write_two_bytes_in_input },
    Rewritten { address_value: 0x002d_6730, name_value: "four_active_inputs", f: four_active_inputs },
    Rewritten { address_value: 0x001e_0ee8, name_value: "allocate_block_64_multiple", f: allocate_block_64_multiple },
    Rewritten { address_value: 0x001f_1db8, name_value: "emit_command_texture_corner", f: emit_command_texture_corner },
    Rewritten { address_value: 0x001f_3808, name_value: "met_a_day_and_relaunch_1efa30_again", f: met_a_day_and_relaunch_1efa30_again },
    Rewritten { address_value: 0x002d_8518, name_value: "lock_pad_valid_if", f: lock_pad_valid_if },
    Rewritten { address_value: 0x002d_8560, name_value: "unlock_pad_valid_if", f: unlock_pad_valid_if },
    Rewritten { address_value: 0x001b_3448, name_value: "list_input_per_index", f: list_input_per_index },
    Rewritten { address_value: 0x0014_ced0, name_value: "pose_bit_in_58f91c", f: pose_bit_in_58f91c },
    Rewritten { address_value: 0x001d_c708, name_value: "adjust_delay_3193f1", f: adjust_delay_3193f1 },
    Rewritten { address_value: 0x0021_70f8, name_value: "initialise_input_692458", f: initialise_input_692458 },
    Rewritten { address_value: 0x0020_db18, name_value: "reset_eight_inputs", f: reset_eight_inputs },
    Rewritten { address_value: 0x001a_6738, name_value: "field_input_31", f: field_input_31 },
    Rewritten { address_value: 0x001b_d2d8, name_value: "result_equal_or_less", f: result_equal_or_less },
];

/// `FUN_0011c838` — registers a node in the category table.
///
/// - Argument: a0 = address of a 16-byte node.
/// - Return: v0 = 1.
/// - Effects, in the original order:
///   1. the category of the node is `(word[+12] >> 27) & 3` (bits 27-28);
///   2. the flags of `word[+12]` are cleaned (bits 0-3, 24-30 cleared,
///      bit 26 cleared) then rewritten;
///   3. the half-word `[+8]` is read, rewritten as a word at `[+8]` (high part
///      reset to zero), then the half-word `[+8]` is reset to zero: the word
///      `[+8]` therefore ends at 0 (reproduced as is, three writes);
///   4. in the category entry (`TABLE_CATEGORIES + category * 24`), if
///      the node has an address smaller than the current pointer `+20`,
///      this pointer is replaced by a0 (unsigned comparison);
///   5. byte 0 of the entry is set to 1 (in the delay slot of the
///      return): the category is marked "not empty".
/// - Uncertainty: the exact meaning of the category (0..3) and of the stored pointer
///   (traversal order) is not named by the game; the three writes to
///   `[+8]` are kept as they are.
/// - Called by: many list-management functions (18 callers).
pub fn class_node_per_category(c: &mut Ctx) {
    let node_value = c.u32(A0);

    // Node flags: isolate the category before clearing the bits.
    let flags_value = c.lw(node_value.wrapping_add(12));
    let category = (flags_value >> 27) & 3;
    let clean = flags_value
        & 0xffff_fff0 // ~0xF
        & 0xfc00_000f
        & 0xfbff_ffff
        & 0x1fff_ffff;

    // Half-word 8 becomes a full word, then the half-word is reset to zero.
    let half_word = c.lhu(node_value.wrapping_add(8));
    c.ww(node_value.wrapping_add(8), half_word);
    c.ww(node_value.wrapping_add(12), clean);
    c.wh(node_value.wrapping_add(8), 0);

    let input = TABLE_CATEGORIES.wrapping_add(category.wrapping_mul(CATEGORY_SIZE));
    let plus_small = c.lw(input.wrapping_add(20));
    if node_value < plus_small {
        c.ww(input.wrapping_add(20), node_value);
    }
    c.wb(input, 1);

    return_value_value(c, 1);
}

/// `FUN_0011d998` — emits a four-byte command (a0, a1, a2, a3).
///
/// - Arguments: a0, a1, a2, a3 = four bytes, placed respectively at
///   position 0, 8, 16 and 24 of the first word of the command.
/// - Return: v0 = 1.
/// - Effect: command [word, 1] written at `PACKET_BUFFER + INDEX_PACKET * 16`,
///   then `INDEX_PACKET` incremented.
/// - Uncertainty: the shifts are 64-bit shifts (`dsll`): the
///   high bits of the arguments end up in the word, so they are not
///   masked (reproduced with 64-bit values).
pub fn emit_command_bytes(c: &mut Ctx) {
    let index = c.lw(INDEX_PACKET);
    let base = c.lw(PACKET_BUFFER);
    let address_value = base.wrapping_add(index << 4);

    let word_value = (c.u64(A0) | (c.u64(A3) << 24)) | ((c.u64(A2) << 16) | (c.u64(A1) << 8));

    c.wd(address_value.wrapping_add(8), 1);
    c.wd(address_value, word_value);
    c.ww(INDEX_PACKET, index.wrapping_add(1));

    return_value_value(c, 1);
}

/// `FUN_0011dbf0` — emits a "rectangle + colour" command.
///
/// - Arguments: a0 = geometry (9 low bits kept),
///   a1 = colour (32-bit word).
/// - Return: v0 = 0x0a000000 (residual value of the header, reproduced).
/// - Effect: command
///   `[ (a0 & 0x1ff) | 0x00080000 | 0x0a000000, 76, a1, 0 ]`
///   written at `PACKET_BUFFER + INDEX_PACKET * 16`, then `INDEX_PACKET`
///   incremented.
pub fn emit_rectangle_color(c: &mut Ctx) {
    let index = c.lw(INDEX_PACKET);
    let base = c.lw(PACKET_BUFFER);
    let address_value = base.wrapping_add(index << 4);

    let header = (c.u32(A0) & 0x01ff) | 0x0008_0000 | 0x0a00_0000;

    c.wd(address_value, header as u64);
    c.wd(address_value.wrapping_add(8), 76);
    c.ww(address_value.wrapping_add(4), c.u32(A1));
    c.ww(INDEX_PACKET, index.wrapping_add(1));

    return_value_value(c, 0x0a00_0000);
}

/// `FUN_0011e100` — emits a centred rectangle: position += (4096 - dimension) / 2.
///
/// - Arguments: a0 = x (units of 1/16), a1 = y (units of 1/16).
/// - Return: v0 = 4.
/// - Calculation: each coordinate is offset by half of the remaining space
///   (`(4096 - dimension) / 2`, signed integer division rounded toward zero,
///   reproduced as in the original code), then multiplied by 16.
/// - Effect: command `[ [x', y'] , 0, 4 ]` (half-words x' and y', word 0,
///   word 4) written at `PACKET_BUFFER + INDEX_PACKET * 16`, then `INDEX_PACKET`
///   incremented.
pub fn emit_rectangle_center(c: &mut Ctx) {
    let width_value = c.lw(DIMENSIONS_SCREEN);
    let height_value = c.lw(DIMENSIONS_SCREEN.wrapping_add(4));
    let index = c.lw(INDEX_PACKET);
    let base = c.lw(PACKET_BUFFER);

    // (4096 - dimension) / 2 rounded toward zero (two srl/addu instructions to
    // correct the sign, as in the original).
    let rest_width = 4096u32.wrapping_sub(width_value);
    let rest_height = 4096u32.wrapping_sub(height_value);
    let half_width = (rest_width.wrapping_add(rest_width >> 31) as i32) >> 1;
    let half_height = (rest_height.wrapping_add(rest_height >> 31) as i32) >> 1;

    let y = c.u32(A1).wrapping_add(half_height as u32) << 4;
    let x = c.u32(A0).wrapping_add(half_width as u32) << 4;

    let address_value = base.wrapping_add(index << 4);
    c.wh(address_value, x as u16);
    c.wh(address_value.wrapping_add(2), y as u16);
    c.ww(address_value.wrapping_add(4), 0);
    c.wd(address_value.wrapping_add(8), 4);
    c.ww(INDEX_PACKET, index.wrapping_add(1));

    return_value_value(c, 4);
}

/// `FUN_0011e2c8` — emits a uniform square (x and y multiplied by 16).
///
/// - Arguments: a0 = x, a1 = y (units of 1/16).
/// - Return: v0 = address of the written command (residual value of the address
///   computation, reproduced).
/// - Effect: command `[ [x*16, y*16], 0, 3 ]` written at
///   `PACKET_BUFFER + INDEX_PACKET * 16`, then `INDEX_PACKET` incremented.
pub fn emit_square_uniform(c: &mut Ctx) {
    let index = c.lw(INDEX_PACKET);
    let x = c.u32(A0) << 4;
    let base = c.lw(PACKET_BUFFER);
    let y = c.u32(A1) << 4;

    let address_value = base.wrapping_add(index << 4);
    c.wd(address_value.wrapping_add(8), 3);
    c.wh(address_value, x as u16);
    c.wh(address_value.wrapping_add(2), y as u16);
    c.ww(address_value.wrapping_add(4), 0);
    c.ww(INDEX_PACKET, index.wrapping_add(1));

    return_value_value(c, address_value);
}

/// `FUN_0011e308` — emits a square offset by 15/16 (right / bottom edge).
///
/// - Arguments: a0 = x, a1 = y (units of 1/16).
/// - Return: v0 = address of the written command (residual value).
/// - Effect: command `[ [x*16+15, y*16+15], 0, 3 ]` written at
///   `PACKET_BUFFER + INDEX_PACKET * 16`, then `INDEX_PACKET` incremented.
/// - Role: variant of `emit_square_uniform` to close a rectangle by
///   including the last point (difference of +15 on each axis).
pub fn emit_square_gradient(c: &mut Ctx) {
    let index = c.lw(INDEX_PACKET);
    let x = (c.u32(A0) << 4).wrapping_add(15);
    let base = c.lw(PACKET_BUFFER);
    let y = (c.u32(A1) << 4).wrapping_add(15);

    let address_value = base.wrapping_add(index << 4);
    c.wh(address_value, x as u16);
    c.wd(address_value.wrapping_add(8), 3);
    c.wh(address_value.wrapping_add(2), y as u16);
    c.ww(address_value.wrapping_add(4), 0);
    c.ww(INDEX_PACKET, index.wrapping_add(1));

    return_value_value(c, address_value);
}

/// `FUN_001ccb80` — sets `a1` bytes to zero starting at `a0`.
///
/// - Arguments: a0 = destination address, a1 = number of bytes (signed:
///   a zero or negative value does nothing).
/// - Return: none (v0 is not touched).
/// - Role: zone clearing (equivalent of `memset(ptr, 0, n)`).
/// - Called by: 13 functions (including the neighbouring `FUN_001ccbf0`).
pub fn zero_fill(c: &mut Ctx) {
    let mut rest = c.i64(A1);
    if rest <= 0 {
        return_value(c);
        return;
    }
    let mut address_value = c.u32(A0);
    while rest != 0 {
        c.wb(address_value, 0);
        rest -= 1;
        address_value = address_value.wrapping_add(1);
    }
    return_value(c);
}

/// `FUN_001b6790` — applies an object entry if it exists.
///
/// - Arguments: a0 = identifier (low 8 bits), a1 = value passed
///   as is to the third function.
/// - Return: v0 = 0 (always).
/// - Flow: if `FUN_001b4278(identifier)` is true, the identifier is
///   converted to a pointer by `FUN_001b4288`, then `FUN_001b66e0(pointer, a1)`
///   is called. Otherwise, nothing is done.
/// - Called by: 12 game-logic functions.
pub fn apply_input_if_present(c: &mut Ctx) {
    let identifier = c.u32(A0) & 0xff;
    let value = c.u32(A1);

    c.set32(A0, identifier);
    call(c, FN_A_1B4278);
    if c.u64(V0) != 0 {
        c.set32(A0, identifier);
        call(c, FN_A_1B4288);
        let pointer = c.u32(V0);
        c.set32(A0, pointer);
        c.set32(A1, value);
        call(c, FN_A_1B66E0);
    }

    return_value_value(c, 0);
}

/// `FUN_001fe1e8` — updates the object command cursor then ends in
/// `FUN_001efa30` (terminal call, `j` after restoring the stack).
///
/// - Arguments: a0, a1, a2 = three values passed to `FUN_001fddd8`.
/// - Return: that of `FUN_001efa30` (v0 unchanged after the call).
/// - Detail: `FUN_001fddd8` receives (cursor 0x006632c0, a0, a1, a2, 0, 0,
///   0x80808080, 0x80808080); its result becomes the new cursor;
///   `FUN_001efa30` is then called with the registers left by the
///   first call (no useful argument).
/// - Uncertainty: the role of the two constants 0x80808080 (byte mask) and
///   of the cursor is not named by the game.
pub fn met_a_day_and_relaunch_1efa30(c: &mut Ctx) {
    // The stack is reproduced (32 bytes): the callee `FUN_001fddd8` writes
    // structures relative to sp, they must land at the same addresses.
    let sp = c.u32(SP);
    c.set32(SP, sp.wrapping_sub(32));

    let third = c.u32(A2);
    let second_value = c.u32(A1);
    let first_value = c.u32(A0);
    let cursor = c.lw(OBJECTS_COMMANDS_CURSOR);

    c.set32(A0, cursor);
    c.set32(A1, first_value);
    c.set32(A2, second_value);
    c.set32(A3, third);
    c.set64(T0, 0);
    c.set64(T1, 0);
    c.set64(T2, 0x8080_8080);
    c.set64(T3, 0x8080_8080);
    call(c, FN_A_1FDDD8);

    let new_value = c.u32(V0);
    c.ww(OBJECTS_COMMANDS_CURSOR, new_value);

    // `j FUN_001efa30`: terminal call, stack restored, result returned as is.
    c.set32(SP, sp);
    call(c, FN_A_1EFA30);
    return_value(c);
}

/// `FUN_001b4300` — address of the entry `a2` of the object table.
///
/// - Arguments: a0 = object number (low 8 bits), a1 = 0 for the
///   first area, non-zero for the second.
/// - Return: v0 = `TABLE_OBJECTS + number_value * 80` (+ 2480 if a1 is non-zero),
///   or 0 if numero >= 31.
/// - Uncertainty: the test `number_value < 31` is signed (`slti`): a negative number
///   would pass the test; original behaviour kept.
/// - Role: pointer calculation, called by 9 game-logic functions.
pub fn variant_per_object_input(c: &mut Ctx) {
    let number_value = c.u32(A0) & 0xff;

    if (number_value as i32) >= 31 {
        return_value_value(c, 0);
        return;
    }

    // The EE `mult` writes the 32-bit product into the destination register.
    let offset = number_value.wrapping_mul(OBJECT_SIZE);
    let base = c.lw(TABLE_OBJECTS);
    let v0 = if c.u64(A1) != 0 {
        base.wrapping_add(offset).wrapping_add(SECOND_ZONE_OBJECT)
    } else {
        base.wrapping_add(offset)
    };
    return_value_value(c, v0);
}

/// `FUN_001acf68` — advances the state of the pseudo-random generator of index `a0`.
///
/// - Argument: a0 = index (0..N).
/// - Return: v0 = new state & 0x7fffffff (unsigned value).
/// - Calculation, in the original order (32-bit arithmetic, truncated product):
///   `x = state * multiplier[index]`;
///   `x = x ^ mask[index]` (half-word read unsigned);
///   `x = (x >> 16 arithmetic) + (x << 16)`; the state is rewritten, and
///   `v0 = x & 0x7fffffff`.
/// - Uncertainty: the multiplier tables (0x00317138) and masks
///   (0x00317248) are not named by the game.
/// - Called by: 8 functions (game logic, effects).
pub fn advance_generator_pseudo_random(c: &mut Ctx) {
    let index_value = c.u32(A0);
    let word_offset = index_value << 2;
    let half_offset = index_value << 1;

    let slot_state = RANDOM_STATES.wrapping_add(word_offset);
    let multiplier = c.lw(RANDOM_MULTIPLIERS.wrapping_add(word_offset));
    let state_value = c.lw(slot_state);
    let mask_value = c.lhu(RANDOM_MASKS.wrapping_add(half_offset));

    let product = state_value.wrapping_mul(multiplier);
    let blend_value = product ^ mask_value;
    let top_value = ((blend_value as i32) >> 16) as u32;
    let new_value = top_value.wrapping_add(blend_value << 16);

    c.ww(slot_state, new_value);
    return_value_value(c, new_value & 0x7fff_ffff);
}

/// `FUN_001bb320` — bit 2 of byte 592 of the entry transformed by
/// `FUN_001b4288`.
///
/// - Argument: a0 = identifier passed to `FUN_001b4288`.
/// - Return: v0 = (byte[+592] >> 2) & 1.
/// - Role: tests a state flag of an object (value 0 or 1).
pub fn bit_2_de_l_byte_592(c: &mut Ctx) {
    call(c, FN_A_1B4288);
    let object = c.u32(V0);
    let byte = c.lbu(object.wrapping_add(592));
    return_value_value(c, (byte >> 2) & 1);
}

/// `FUN_001bb190` — chooses the area of an object according to the state returned by
/// `FUN_001bb140`, and updates the second area if the object is active.
///
/// - Argument: a0 = identifier (passed to `FUN_001b4288`).
/// - Return: v0 = pointer `object + 552` if the object is active, otherwise
///   `object + 512`.
/// - Flow: the object is first resolved by `FUN_001b4288`; if
///   `FUN_001bb140(object)` is true, `FUN_0014d718(object + 512, object + 552)`
///   is called (area update) and the returned pointer is `+552`.
/// - Called by: 6 interface functions.
pub fn zone_object_per_state(c: &mut Ctx) {
    call(c, FN_A_1B4288);
    let object = c.u32(V0);
    let zone_active = object.wrapping_add(552);

    c.set32(A0, object);
    call(c, FN_A_1BB140);

    if c.u64(V0) != 0 {
        c.set32(A0, object.wrapping_add(512));
        c.set32(A1, zone_active);
        call(c, FN_A_14D718);
        return_value_value(c, zone_active);
    } else {
        return_value_value(c, object.wrapping_add(512));
    }
}

/// `FUN_001f1d08` — emits two 16-byte graphics commands and advances the
/// cursor.
///
/// - Arguments: a0, a1, a2, a3 = four fields stacked in the first word of
///   the second command.
/// - Return: v0 = cursor advanced by 32 (`old + 32`).
/// - Effect (cursor `p`, 64-bit word written by `sd`):
///   `p + 0 = 0x1000000000008001`, `p + 8 = 14`,
///   `p + 16 = a0 | (a1 << 32) | (a2 << 16) | (a3 << 48)`, `p + 24 = 64`,
///   then the cursor 0x006632c0 is `p + 32`.
/// - Uncertainty: the shifts are 64-bit shifts (`dsll`/`dsll32`),
///   the high bits of the arguments are therefore not masked (reproduced).
pub fn emit_command_texture_uv(c: &mut Ctx) {
    let cursor = c.lw(OBJECTS_COMMANDS_CURSOR);

    let word_value = c.u64(A0)
        | (c.u64(A3) << 48)
        | (c.u64(A2) << 16)
        | (c.u64(A1) << 32);

    c.wd(cursor, 0x1000_0000_0000_8001);
    c.wd(cursor.wrapping_add(8), 14);
    c.ww(OBJECTS_COMMANDS_CURSOR, cursor.wrapping_add(16));
    c.wd(cursor.wrapping_add(16), word_value);
    c.wd(cursor.wrapping_add(24), 64);
    let new_value = cursor.wrapping_add(32);
    c.ww(OBJECTS_COMMANDS_CURSOR, new_value);

    return_value_value(c, new_value);
}

/// `FUN_001b1b78` — adds a quadruple of half-words to a table of 16 entries.
///
/// - Arguments: a0, a1, a2, a3 = four half-words, written at offsets
///   0, 2, 4 and 6.
/// - Return: v0 = address of the written entry (residual value), or 0 if the
///   table is full.
/// - Effect: entry at index `COUNTER_QUADRUPLES` in `QUADRUPLES_HALF_WORDS`
///   (8 bytes per entry); the counter is incremented if the index was < 16
///   (original signed comparison).
/// - Called by: 6 interface functions.
pub fn add_quadruple_half_words(c: &mut Ctx) {
    let fields = [c.u32(A0), c.u32(A1), c.u32(A2), c.u32(A3)];
    let index_value = c.lw(COUNTER_QUADRUPLES);

    if (index_value as i32) >= MAX_QUADRUPLES as i32 {
        return_value_value(c, 0);
        return;
    }

    let input = QUADRUPLES_HALF_WORDS.wrapping_add(index_value << 3);
    c.wh(input, fields[0] as u16);
    c.wh(input.wrapping_add(2), fields[1] as u16);
    c.wh(input.wrapping_add(4), fields[2] as u16);
    c.wh(input.wrapping_add(6), fields[3] as u16);
    c.ww(COUNTER_QUADRUPLES, index_value.wrapping_add(1));

    return_value_value(c, input);
}

/// `FUN_002068b0` — writes the byte `a2` twice into the entry pointed to by the
/// state table.
///
/// - Arguments: a0 = row, a1 = column, a2 = byte to write.
/// - Return: v0 = pointer of the entry (re-read after the first write).
/// - Effect: `p = lw(TABLE_POINTERS_STATE + row*128 + column*4)`, then
///   `p[0] = a2` and `p[1] = a2`; the entry is re-read between the two writes
///   (reproduced as is).
/// - Called by: 6 game-logic functions.
pub fn write_two_bytes_in_input(c: &mut Ctx) {
    let line_value = c.u32(A0) << 7;
    let column = c.u32(A1) << 2;
    let byte = c.u32(A2);
    let slot_value = TABLE_POINTERS_STATE
        .wrapping_add(column)
        .wrapping_add(line_value);

    let input = c.lw(slot_value);
    c.wb(input, byte as u8);
    let reread = c.lw(slot_value);
    c.wb(reread.wrapping_add(1), byte as u8);

    return_value_value(c, reread);
}

/// `FUN_002d6730` — tells whether at least one of the four state entries is active.
///
/// - Arguments: none.
/// - Return: v0 = 1 if one of the words 0x0079ba08, 0x0079ba14, 0x0079ba18,
///   0x0079ba1c is non-zero, otherwise 0.
/// - Role: "a controller / a device is present" test used by the frame
///   loop.
pub fn four_active_inputs(c: &mut Ctx) {
    let a = c.lw(INPUTS_ACTIVES_BASE);
    let b = c.lw(INPUTS_ACTIVES_BASE.wrapping_add(0x10));
    let c2 = c.lw(INPUTS_ACTIVES_BASE.wrapping_add(0x0c));
    let d = c.lw(INPUTS_ACTIVES_BASE.wrapping_add(0x14));
    let all_value = (a | b) | (c2 | d);
    return_value_value(c, u32::from(all_value != 0));
}

/// `FUN_001e0ee8` — allocates a block in a buffer and returns its address.
///
/// - Argument: a1 = requested size in bytes.
/// - Return: v0 = new address of the allocation cursor.
/// - Calculation, in the original order (64-bit arithmetic):
///   `size_value = a1 + 16`; `rounded = (size_value + 63)` (or `size_value + 126` if
///   `size_value + 63 <= -1`, overflow case kept); `bytes =
///   (rounded >> 6) << 6`; `v0 = ALLOCATION_CURSOR + bytes`, cursor
///   rewritten with `v0` (in the delay slot of the return).
/// - Role: linear allocation (bump allocator) of a block aligned to 64 bytes,
///   with 16 bytes of margin. The buffer is never freed.
/// - Called by: 7 functions (allocation of temporary structures).
pub fn allocate_block_64_multiple(c: &mut Ctx) {
    let size_value = c.i64(A1).wrapping_add(16);
    let rounded = size_value.wrapping_add(63);
    let fold_back = size_value.wrapping_add(126);
    // `slt v1, -1, rounded`: signed, on 64 bits.
    let rounded = if -1i64 < rounded { rounded } else { fold_back };

    let bytes_value = (rounded >> 6) << 6;
    let cursor = c.lw(ALLOCATION_CURSOR);
    let new_value = cursor.wrapping_add(bytes_value as u32);
    c.ww(ALLOCATION_CURSOR, new_value);

    return_value_value(c, new_value);
}

/// `FUN_001f1db8` — emits two graphics commands by combining the arguments
/// pairwise (variant of `emit_command_texture_uv`).
///
/// - Arguments: a0, a1 = first fields; a2, a3 = values added to a0 and
///   a1 before stacking.
/// - Return: v0 = cursor advanced by 32.
/// - Effect (cursor `p`): `p+0 = 0x1000000000008001`, `p+8 = 14`,
///   `p+16 = a0 | ((a1+a3) << 48) | (a1 << 32) | ((a0+a2) << 16)`,
///   `p+24 = 64`, cursor = `p + 32`.
/// - Uncertainty: the intermediate sums are 32-bit sign-extended additions
///   (`addu`), the shifts are 64-bit shifts: reproduced.
pub fn emit_command_texture_corner(c: &mut Ctx) {
    let cursor = c.lw(OBJECTS_COMMANDS_CURSOR);

    // 32-bit sums, sign-extended to 64 bits then shifted.
    let high_sum = c.u32(A1).wrapping_add(c.u32(A3)) as i32 as i64 as u64;
    let low_sum = c.u32(A0).wrapping_add(c.u32(A2)) as i32 as i64 as u64;

    let word_value = (c.u64(A0) | (high_sum << 48)) | ((c.u64(A1) << 32) | (low_sum << 16));

    c.wd(cursor, 0x1000_0000_0000_8001);
    c.ww(OBJECTS_COMMANDS_CURSOR, cursor.wrapping_add(16));
    c.wd(cursor.wrapping_add(8), 14);
    c.wd(cursor.wrapping_add(16), word_value);
    c.wd(cursor.wrapping_add(24), 64);
    c.ww(OBJECTS_COMMANDS_CURSOR, cursor.wrapping_add(32));

    // v0 = 64 (the number of words of the second command), not the address.
    return_value_value(c, 64);
}

/// `FUN_001f3808` — prepares a command through `FUN_001f41c0`, advances the cursor
/// then ends in `FUN_001efa30`.
///
/// - Arguments: a0, a1, a2, a3 = four values passed to `FUN_001f41c0`.
/// - Return: that of `FUN_001efa30`.
/// - Flow: `FUN_001f41c0(cursor 0x006632c0, a0, a1, a2, a3)`; its result
///   becomes the cursor; `FUN_001efa30` is called with the
///   registers left by this call.
pub fn met_a_day_and_relaunch_1efa30_again(c: &mut Ctx) {
    let fourth = c.u32(A3);
    let third = c.u32(A2);
    let second_value = c.u32(A1);
    let first_value = c.u32(A0);
    let cursor = c.lw(OBJECTS_COMMANDS_CURSOR);

    c.set32(A0, cursor);
    c.set32(A1, first_value);
    c.set32(A2, second_value);
    c.set32(A3, third);
    c.set32(T0, fourth);
    call(c, FN_A_1F41C0);

    let new_value = c.u32(V0);
    c.ww(OBJECTS_COMMANDS_CURSOR, new_value);

    call(c, FN_A_1EFA30);
    return_value(c);
}

/// `FUN_002d8518` — locks a channel of the device if its number is valid.
///
/// - Argument: a0 = channel number.
/// - Return: v0 = 0 if the channel is invalid (>= 256, unsigned comparison),
///   otherwise the result of `FUN_002d62b8` (terminal call).
/// - Flow: if `a0 < 256`, `FUN_002521a0()` is called (preparation),
///   then the function ends in `FUN_002d62b8(a0)`.
pub fn lock_pad_valid_if(c: &mut Ctx) {
    let channel = c.u32(A0);
    if channel >= 256 {
        return_value_value(c, 0);
        return;
    }
    call(c, FN_A_2521A0);
    c.set32(A0, channel);
    call(c, FN_A_2D62B8);
    return_value(c);
}

/// `FUN_002d8560` — unlocks a channel of the device if its number is valid.
///
/// - Argument: a0 = channel number.
/// - Return: v0 = 0 if the channel is invalid (>= 256), otherwise the result of
///   `FUN_002d62b8` (terminal call).
/// - Only difference with `lock_pad_valid_if`: the preparation is
///   `FUN_00252038` instead of `FUN_002521a0`.
pub fn unlock_pad_valid_if(c: &mut Ctx) {
    let channel = c.u32(A0);
    if channel >= 256 {
        return_value_value(c, 0);
        return;
    }
    call(c, FN_A_252038);
    c.set32(A0, channel);
    call(c, FN_A_2D62B8);
    return_value(c);
}

/// `FUN_002d8640` — toggles the state of a device entry according to its type.
///
/// - Argument: a0 = device identifier.
/// - Return: v0 = result of the last call (value of the type test if the
///   function does nothing, otherwise value returned by the toggle).
/// - Flow: `cursor = FUN_002d70a0(a0)`; if `FUN_002d7090(a0)` is zero
///   then `FUN_002527f8(cursor)` otherwise `FUN_00252830(cursor)`.
pub fn toggle_peripheral_state(c: &mut Ctx) {
    let identifier = c.u32(A0);

    call(c, FN_A_2D70A0);
    let cursor = c.u32(V0);

    c.set32(A0, identifier);
    call(c, FN_A_2D7090);
    let type_non_null = c.u64(V0) != 0;

    c.set32(A0, cursor);
    if type_non_null {
        call(c, FN_A_252830);
    } else {
        call(c, FN_A_2527F8);
    }
    return_value(c);
}

/// `FUN_001b6198` — stores a byte in a list and updates its flag.
///
/// - Arguments: a0 = structure (list head at word +0, four state bytes
///   at +46..+49, flag at +45), a1 = index 0..3, a2 = signed value.
/// - Return: v0 = list head (`word[+0]`, read from the start of the entry).
/// - Effects:
///   1. if a2 >= 0 and a1 < 4: `byte[+46+a1] = a2`;
///   2. `byte[+45] = 1` if the four bytes `+46..+49` are all non-zero,
///      otherwise 0 (original loop reproduced by a check of the four);
///   3. if the list head is non-zero, `FUN_001105e0(head)` is called
///      (display update of the list).
/// - Uncertainty: the exact role of the structure (menu choice list,
///   probably 4 entries) is not named by the game.
pub fn store_byte_list(c: &mut Ctx) {
    let structure = c.u32(A0);
    let index = c.u32(A1);
    let value = c.u32(A2);
    let head = c.lw(structure); // read in the delay slot of the test, always

    if c.i64(A2) >= 0 && c.i64(A1) < 4 {
        c.wb(structure.wrapping_add(46).wrapping_add(index), value as u8);
    }

    // Flag "the four bytes are all filled in".
    let mut complete = 1u32;
    if c.lb(structure.wrapping_add(46)) == 0 {
        complete = 0;
    } else {
        let mut i = 1u32;
        while i < 4 {
            if c.lb(structure.wrapping_add(46).wrapping_add(i)) == 0 {
                complete = 0;
                break;
            }
            i += 1;
        }
    }
    c.wb(structure.wrapping_add(45), complete as u8);

    if head != 0 {
        c.set32(A0, head);
        call(c, FN_A_1105E0);
    }

    return_value_value(c, head);
}

/// `FUN_001b3448` — address of the entry of index a1 in a list of entries
/// of variable size.
///
/// - Arguments: a0 = identifier passed to `FUN_001b3418`, a1 = signed index.
/// - Return: v0 = address of the entry (or `base + 2` if the index is out of
///   bounds).
/// - Structure: `FUN_001b3418` returns a base whose byte +1 is the number
///   of entries; the entries start at +2 and each occupies
///   `5 + 2 * byte[0]` bytes.
/// - Index rule: a negative index or one greater than the number of entries is
///   brought back to 0 (original behaviour, signed comparison).
/// - Called by: 4 interface functions.
pub fn list_input_per_index(c: &mut Ctx) {
    let index_value = c.i64(A1);

    call(c, FN_A_1B3418);
    let base = c.u32(V0);

    let mut n = index_value;
    if n < 0 || i64::from(c.lbu(base.wrapping_add(1))) <= n {
        n = 0;
    }

    let mut address_value = base.wrapping_add(2);
    let mut rest = n;
    while rest > 0 {
        let size_value = c.lbu(address_value);
        rest -= 1;
        address_value = address_value.wrapping_add(5);
        address_value = address_value.wrapping_add(size_value << 1);
    }

    return_value_value(c, address_value);
}

/// `FUN_0014ced0` — sets or clears a bit of the flag word 0x0058f91c.
///
/// - Arguments: a0 = bit number (signed), a1 = 0 to clear, non-zero to
///   set.
/// - Return: v0 = 0x00590000 (residual value of the base address), except if
///   a0 is negative with a1 non-zero: v0 = 255.
/// - Special case: a negative bit number sets the half-word to 0 (a1 zero) or
///   to 255 (a1 non-zero) instead of touching a bit.
/// - Uncertainty: the meaning of the sixteen bits of 0x0058f91c is not
///   known (display flags).
pub fn pose_bit_in_58f91c(c: &mut Ctx) {
    let bit = c.i64(A0);
    let put = c.u64(A1) != 0;

    if bit < 0 {
        if put {
            c.wh(flags_58f91c, 255);
            return_value_value(c, 255);
        } else {
            c.wh(flags_58f91c, 0);
            return_value_value(c, 0x0059_0000);
        }
        return;
    }

    let mask = 1u32 << ((bit as u64 & 31) as u32);
    let flags_value = c.lhu(flags_58f91c);
    let new_data = if put {
        flags_value | mask
    } else {
        flags_value & !mask
    };
    c.wh(flags_58f91c, new_data as u16);

    return_value_value(c, 0x0059_0000);
}

/// `FUN_001dc708` — adjusts the delay 0x003193f1 when the counter 0x003193f2 has
/// exceeded 45.
///
/// - Arguments: a0 (only tested: zero = forced reset), a1..a3
///   passed to `FUN_002171f8` during the reset.
/// - Return: if the adjustment takes place, v0 = `45 - (counter - base)` (written
///   into the byte 0x003193f1); otherwise the function ends in
///   `FUN_002171f8` (`j`, result of this function).
/// - Original detail: `byte[0x003193f2] - 45 < byte[0x003193f1]` in signed form
///   triggers the adjustment; otherwise both bytes are reset to zero (0x003193f2
///   first) and `FUN_002171f8` is called.
pub fn adjust_delay_3193f1(c: &mut Ctx) {
    let force = c.u64(A0);

    if force != 0 {
        let top_value = c.lb(DELAY_3193F1.wrapping_add(1));
        let bottom = c.lb(DELAY_3193F1);
        if (top_value.wrapping_sub(45) as i32) < (bottom as i32) {
            let top_non_sign = c.lbu(DELAY_3193F1.wrapping_add(1));
            let bottom_non_sign = c.lbu(DELAY_3193F1);
            let v0 = 45u32.wrapping_sub(top_non_sign.wrapping_sub(bottom_non_sign));
            c.wb(DELAY_3193F1, v0 as u8);
            return_value_value(c, v0);
            return;
        }
    }

    // Reset (high byte first, as in the original) then terminal call.
    c.wb(DELAY_3193F1.wrapping_add(1), 0);
    c.wb(DELAY_3193F1, 0);
    call(c, FN_A_2171F8);
    return_value(c);
}

/// `FUN_002170f8` — initializes an entry of the table 0x00692458 and registers it.
///
/// - Arguments: a0 = entry index, a1 = value stored at word +8.
/// - Return: v0 = 1.
/// - Effect: entry = `TABLE_INPUTS_692458 + index * 16`; `word[+0] = 1`,
///   `word[+4] = 7`, `word[+8] = a1`; then `FUN_00216fa0(index)` (preparation);
///   then `FUN_00205fb8(7, a1, entry+12, entry+14, 1, 0)`.
/// - Called by: 8 interface functions.
pub fn initialise_input_692458(c: &mut Ctx) {
    let index_value = c.u32(A0);
    let value = c.u32(A1);

    call(c, FN_A_216FA0);

    let input = TABLE_INPUTS_692458.wrapping_add(index_value << 4);
    c.ww(input, 1);
    c.ww(input.wrapping_add(4), 7);
    c.ww(input.wrapping_add(8), value);

    c.set32(A0, 7);
    c.set32(A1, value);
    c.set32(A2, input.wrapping_add(12));
    c.set32(A3, input.wrapping_add(14));
    c.set32(T0, 1);
    c.set32(T1, 0);
    call(c, FN_A_205FB8);

    return_value_value(c, 1);
}

/// `FUN_0021a730` — initializes the structure of the secondary device.
///
/// - Arguments: none.
/// - Return: v0 = 0 if the device is not active, otherwise the result of
///   `FUN_002d7be0` (terminal call).
/// - Effect: the words +8, +12, +16, +20, +24 then the word +0 of 0x00692658 are
///   reset to zero; `FUN_0020e178(2, 0x00570f78, 0x0069265c, 0x0069265e)` is
///   called, then `FUN_002d8640(0x8000004e)`; if this one returns 0, the function
///   returns 0, otherwise it ends in `FUN_002d7be0(0x8000004e)`.
/// - Uncertainty: 0x00570f78 is an initialization string (not read here).
pub fn initialise_peripheral_692658(c: &mut Ctx) {
    let base = INPUT_692658;

    for offset in [8u32, 12, 16, 20, 24] {
        c.ww(base.wrapping_add(offset), 0);
    }

    c.set32(A0, 2);
    c.set32(A1, 0x0057_0f78);
    c.set32(A2, base.wrapping_add(4));
    c.set32(A3, base.wrapping_add(6));
    call(c, FN_A_20E178);
    c.ww(base, 0);

    c.set64(A0, 0x0000_0000_8000_004e);
    call(c, FN_A_2D8640);

    if c.u32(V0) == 0 {
        return_value_value(c, 0);
        return;
    }

    c.set64(A0, 0x0000_0000_8000_004e);
    call(c, FN_A_2D7BE0);
    return_value(c);
}

/// `FUN_0020db18` — resets to 4 the entries to reinitialize of an object page.
///
/// - Arguments: a0 = page number (256 bytes per page), a1 = value
///   passed to `FUN_002f05e8`.
/// - Return: v0 = 1 if an entry was processed, 0 if the eight entries were
///   walked through without doing anything.
/// - Walk: eight entries of 32 bytes starting at
///   `TABLE_EIGHT_INPUTS + page * 256`. For each entry whose half-word +0
///   is 1, 2 or 3 (unsigned test `(value - 1) < 3`), `FUN_002f05e8(a1,
///   entry + 8)` is called; if it returns 0, the half-word +0 is set to 4, the
///   word +24 is reset to zero and the walk stops.
/// - Called by: 5 game-logic functions.
pub fn reset_eight_inputs(c: &mut Ctx) {
    let page = c.u32(A0) << 8;
    let value = c.u32(A1);
    let mut input = TABLE_EIGHT_INPUTS.wrapping_add(page);
    let mut neighbor = input.wrapping_add(8);
    let mut i = 0u32;

    while i < 8 {
        let state_value = c.lhu(input);
        let a_process = state_value.wrapping_sub(1) < 3;

        if a_process {
            c.set32(A0, value);
            c.set32(A1, neighbor);
            call(c, FN_A_2F05E8);
            if c.u64(V0) != 0 {
                i += 1;
            } else {
                c.wh(neighbor.wrapping_sub(8), 4);
                c.wb(input.wrapping_add(8), 0);
                break;
            }
        } else {
            i += 1;
        }

        neighbor = neighbor.wrapping_add(32);
        input = input.wrapping_add(32);
    }

    return_value_value(c, u32::from(i != 8));
}

// --- Batch complement -------------------------------------------------------

/// Base of the object table at 0x00314840: entries of 3488 bytes, indexed
/// by identifier, each entry containing a block of 8 bytes per sub-index
/// (returned by `FUN_001a65e0`).
const TABLE_OBJECTS_314840: u32 = 0x0031_4840;
/// Size of an object entry of this table.
const SIZE_OBJECT_314840: u32 = 3488;
/// Offset of the value word in the 8-byte block.
const VALUE_OBJECT_314840: u32 = 3184;
/// Offsets of the two "blocked" bytes of the 8-byte block.
const BLOCK_A_OBJECT_314840: u32 = 3188;
const BLOCK_B_OBJECT_314840: u32 = 3189;

const FN_A_1A65E0: u32 = 0x001a_65e0;
const FN_A_2D97D0: u32 = 0x002d_97d0;

/// `FUN_001a6738` — value of an object if its two "blocked" bytes are zero.
///
/// - Argument: a0 = object identifier (low 8 bits).
/// - Return: v0 = word `[block + 3184]` of the object, or 0 if one of the two
///   bytes `[block + 3188]` / `[block + 3189]` is non-zero.
/// - Block calculation: `TABLE_OBJECTS_314840 + identifier * 3488 +
///   FUN_001a65e0(identifier) * 8`.
/// - Uncertainty: the meaning of the two "blocked" bytes (lock / state) is not
///   named by the game; read as signed (`lb`), only the test against zero matters.
/// - Called by: 4 game-logic functions.
pub fn field_input_31(c: &mut Ctx) {
    let identifier = c.u32(A0) & 0xff;

    call(c, FN_A_1A65E0);
    let under_index = c.u32(V0) << 3;

    let block_value = TABLE_OBJECTS_314840
        .wrapping_add(identifier.wrapping_mul(SIZE_OBJECT_314840))
        .wrapping_add(under_index);

    if c.lb(block_value.wrapping_add(BLOCK_A_OBJECT_314840)) != 0 {
        return_value_value(c, 0);
        return;
    }
    if c.lb(block_value.wrapping_add(BLOCK_B_OBJECT_314840)) != 0 {
        return_value_value(c, 0);
        return;
    }

    return_value_value(c, c.lw(block_value.wrapping_add(VALUE_OBJECT_314840)));
}

/// `FUN_001bd2d8` — converts the result of `FUN_002d97d0` to 0 / -1.
///
/// - Arguments: none.
/// - Return: v0 = 0 if `FUN_002d97d0()` returns 1, otherwise -1 (signed 32-bit
///   value, as in the original: `xori` then `movz`).
/// - Role: tests "did the operation succeed" for the caller.
/// - Called by: 4 interface functions (availability tests).
pub fn result_equal_or_less(c: &mut Ctx) {
    call(c, FN_A_2D97D0);
    let different_de_un = c.u32(V0) ^ 1;
    let v0 = if different_de_un == 0 { 0 } else { 0xffff_ffff };
    return_value_value(c, v0);
}
