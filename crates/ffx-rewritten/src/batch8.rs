//! Batch 8: GIF packet emission, menu linked lists and small functions
//! of the frame loop (NOTES.md, section 29.71).
//!
//! Three groups:
//! 1. **GIF packets** (0x0011da30 .. 0x0011e3c8): each function writes a
//!    16-byte packet into a linear buffer (`0x00580928`) at the index
//!    `0x00580920`, then advances the index. One packet = one GIF *tag* (qword at
//!    bytes 0..7) + 8 bytes of data (register/address/parameters). The
//!    second qword most often contains the primitive number (`NLOOP`).
//! 2. **Menu linked lists** (0x0011cc18, 0x0011cd30, 0x001062f0): the
//!    nodes are blocks whose header (sixteen bytes before the pointer returned to
//!    the caller) contains `[0]` = next pointer, `[1]` = previous pointer and
//!    `[12]` = state (non-zero low 4 bits = block in use).
//! 3. **State update**: performance counters, controllers, transitions.
//!
//! The residual values of `v0` (and of `v1` when the caller can read it)
//! are reproduced: the verification bench compares them.

use crate::regs::*;
use crate::{Ctx, Rewritten};

// --- GIF packet buffer -----------------------------------------------------

/// GIF packet buffer (16 bytes per packet).
const PACKETS_BUFFER: u32 = 0x0058_0928;
/// Index of the next free packet in [`PACKETS_BUFFER`].
const PACKETS_CURSOR: u32 = 0x0058_0920;
/// Size of a packet: tag (8 bytes) + data (8 bytes).
const PACKET_SIZE: u32 = 16;

/// Screen width in pixels (0x00307f44).
const SCREEN_WIDTH: u32 = 0x0030_7f44;
/// Screen height in pixels (0x00307f40).
const SCREEN_HEIGHT: u32 = 0x0030_7f40;
/// Middle of the signed coordinate range (-0x8000..0x8000).
const SCREEN_CENTER: u32 = 0x8000;

// --- System state -----------------------------------------------------------

/// EE cycle counter T0 (hardware register).
const COUNTER_T0: u32 = 0x1000_0800;
/// Performance totals (56 bytes: 0x00580838..0x0058086f).
const TOTALS: u32 = 0x0058_0838;
/// Backup copy of the totals (same size).
const SAVE_TOTALS: u32 = 0x0058_0870;
/// Size of the totals area.
const TOTALS_SIZE: u32 = 56;

/// Table of the eight controllers (4 bytes per entry: descriptor pointer).
const TABLE_PADS: u32 = 0x0068_f0a8;
/// Number of entries of [`TABLE_PADS`].
const PADS_COUNT: i32 = 8;

/// Debug byte that neutralizes the buttons when it is 0 (0x02008258).
const BYTE_DEBUG_PAD: u32 = 0x0200_8258;
/// Flag: this controller-handling path is active (0x007649a0).
const ANALOG_PAD_FLAG: u32 = 0x0076_49a0;
/// State per controller channel (20 bytes per entry).
const PADS_STATE: u32 = 0x0055_1ca8;
/// Size of an entry of [`PADS_STATE`].
const PAD_STATE_SIZE: u32 = 20;
/// Initial delay before automatic repetition of a button.
const REPETITION_INITIAL: u32 = 12;

// --- Menu linked list -----------------------------------------------------

/// Head of the menu linked list.
const MENU_LIST: u32 = 0x0058_08d8;
/// Table of the 50 menu entries (12 bytes each).
const TABLE_MENU: u32 = 0x0057_e2b0;
/// Number of entries of [`TABLE_MENU`].
const INPUTS_MENU_COUNT: i32 = 50;
/// Size of an entry of [`TABLE_MENU`].
const SIZE_INPUT_MENU: u32 = 12;
/// Entry type searched by `scannetablemenu` (field `+4`, signed 16 bits).
const TYPE_ACTIVE_INPUT: u32 = 1;

// --- Global objects ------------------------------------------------------------

/// Base of the table of animated objects (2112 bytes per object).
const TABLE_OBJECTS: u32 = 0x0030_0664;
/// Number of objects of the previous table.
const OBJECTS_COUNT: u32 = 0x0030_0668;
/// Size of an object.
const OBJECT_SIZE: u32 = 2112;

/// First object whose packets are built by `construitquatrepaquets`.
const OBJECT_DRAWING_A: u32 = 0x0057_f6d0;
/// Second object.
const OBJECT_DRAWING_B: u32 = 0x0057_f740;
/// Field +96 of an object: pointer (+0x8000) to its vertex area.
const FIELD_VERTICES: u32 = 96;
/// Base of the vertex area in the VU1 local memory.
const BIAS_VERTICES: u32 = 0x8000;
/// Word 0x7ff0 of the vertex area: number of vertices used.
const USED_VERTICES: u32 = 0x7ff0;
/// Word 0x7fec of the vertex area: low 16 bits of the address tag.
const TAG_VERTEX: u32 = 0x7fec;
/// High bits of the vertex address tag (VU1 address).
const TAG_VERTEX_ADDRESS: u32 = 0x5100_0000;
/// High bits of the vertex size tag.
const TAG_VERTEX_SIZE: u32 = 0x3000_0000;

// --- Divers --------------------------------------------------------------------

/// Flag "previous frame still in progress" (0x00307fe0).
const FLAG_IMAGE_READY: u32 = 0x0030_7fe0;
/// Counter of loading frames remaining (0x00580b08).
const COUNTER_LOADING: u32 = 0x0058_0b08;
/// End-of-transition flag (0x00580e40).
const FLAG_END_TRANSITION: u32 = 0x0058_0e40;
/// Transition state: 1 = in progress.
const TRANSITION_ACTIVE: u32 = 0x0058_0e4c;
/// Two counters reset when a transition starts.
const TRANSITION_COUNTER_A: u32 = 0x0058_0e44;
const TRANSITION_COUNTER_B: u32 = 0x0058_0e48;
/// Result of the transition calculation (0x00580e60).
const TRANSITION_RESULT: u32 = 0x0058_0e60;
/// Two buffers passed to `FUN_00179078`.
const BUFFER_TRANSITION_A: u32 = 0x0057_9530;
const BUFFER_TRANSITION_B: u32 = 0x0057_9540;

// --- Game functions called (equivalent of the `jal`s) --------------------------

const FN_0011_8FF8: u32 = 0x0011_8ff8;
const FN_002E_EFCC: u32 = 0x002e_efcc;
const FN_0011_C838: u32 = 0x0011_c838;
const FN_0011_CDE8: u32 = 0x0011_cde8;
const FN_0010_6198: u32 = 0x0010_6198;
const FN_002F_0008: u32 = 0x002f_0008;
const FN_001A_5710: u32 = 0x001a_5710;
const FN_0020_AE18: u32 = 0x0020_ae18;
const FN_0020_A7B8: u32 = 0x0020_a7b8;
const FN_0012_4DA0: u32 = 0x0012_4da0;
const FN_0014_E848: u32 = 0x0014_e848;
const FN_001B_E4F0: u32 = 0x001b_e4f0;
const FN_0014_E6F8: u32 = 0x0014_e6f8;
const FN_0010_5760: u32 = 0x0010_5760;
const FN_0011_27F8: u32 = 0x0011_27f8;
const FN_0017_9078: u32 = 0x0017_9078;

pub static TABLE: &[Rewritten] = &[
    Rewritten { address_value: 0x0011_da30, name_value: "emetimage0x4e", f: emit_image_0x4e },
    Rewritten { address_value: 0x0011_daa8, name_value: "emetimage0x4f", f: emit_image_0x4f },
    Rewritten { address_value: 0x0011_db20, name_value: "emetrectangle0x4c", f: emit_rectangle_0x4c },
    Rewritten { address_value: 0x0011_db88, name_value: "emetrectangle0x4d", f: emit_rectangle_0x4d },
    Rewritten { address_value: 0x0011_dc38, name_value: "emetpoint0x4d", f: emit_point_0x4d },
    Rewritten { address_value: 0x0011_dc80, name_value: "emetrectangle0x41", f: emit_rectangle_0x41 },
    Rewritten { address_value: 0x0011_dd18, name_value: "emetrectangle0x40", f: emit_rectangle_0x40 },
    Rewritten { address_value: 0x0011_ddb0, name_value: "emetrectanglecentre0x19", f: emit_centred_rectangle_0x19 },
    Rewritten { address_value: 0x0011_de30, name_value: "emetrectanglecentre0x18", f: emit_centred_rectangle_0x18 },
    Rewritten { address_value: 0x0011_df08, name_value: "emetpaquet0x45", f: emit_packet_0x45 },
    Rewritten { address_value: 0x0011_df38, name_value: "emetpaquet0x44", f: emit_packet_0x44 },
    Rewritten { address_value: 0x0011_df70, name_value: "emetpaquet0x47", f: emit_packet_0x47 },
    Rewritten { address_value: 0x0011_dfd8, name_value: "emetpaquet0x48", f: emit_packet_0x48 },
    Rewritten { address_value: 0x0011_e0a8, name_value: "emetpaquet0x25", f: emit_packet_0x25 },
    Rewritten { address_value: 0x0011_e350, name_value: "ecritnombresommets0x3f", f: write_vertex_count_0x3f },
    Rewritten { address_value: 0x0011_e3a8, name_value: "adresseprochainpaquet", f: next_packet_address },
    Rewritten { address_value: 0x0011_e3c8, name_value: "avancepointeurpaquet", f: advance_packet_pointer },
    Rewritten { address_value: 0x0010_5b48, name_value: "machineaetatdescripteur", f: descriptor_state_machine },
    Rewritten { address_value: 0x0010_62f0, name_value: "scannetablemenu", f: scan_menu_table },
    Rewritten { address_value: 0x0010_ad70, name_value: "traiteobjetsvers2f0008", f: process_objects_to_2f0008 },
    Rewritten { address_value: 0x0011_7700, name_value: "construitquatrepaquets", f: build_four_packets },
    Rewritten { address_value: 0x0011_abc8, name_value: "cumuleetsauvegardecompteurs", f: add_up_and_save_counters },
    Rewritten { address_value: 0x0011_cc18, name_value: "cherchepointinsertionliste", f: find_list_insertion_point },
    Rewritten { address_value: 0x0011_cd30, name_value: "inseredansliste", f: insert_in_list },
    Rewritten { address_value: 0x0011_f8d0, name_value: "chargementencoreafaire", f: loading_left_to_do },
    Rewritten { address_value: 0x0012_4e00, name_value: "demarretransitionecran", f: start_screen_transition },
    Rewritten { address_value: 0x0012_4e70, name_value: "marquefindetransition", f: mark_transition_end },
    Rewritten { address_value: 0x0020_ae58, name_value: "reinitialiseleshuitmanettes", f: reset_the_eight_pads },
    Rewritten { address_value: 0x002b_37f8, name_value: "majetatmanetteanalogique", f: update_analog_pad_state },
 ];

/// Functions written but NOT active: no bench verdict at the time of the review.
/// The bench tests them (they are in `ALL`), the game does not use them.
pub static IN_WAIT: &[Rewritten] = &[
    Rewritten { address_value: 0x0011_cc78, name_value: "retireblocdelaliste", f: remove_block_from_list },
];

// ---------------------------------------------------------------------------
// GIF packets
// ---------------------------------------------------------------------------

/// Reserves the next packet and returns its address (the index is advanced).
#[inline]
fn reserve_packet(c: &mut Ctx) -> u32 {
    let index_value = c.lw(PACKETS_CURSOR);
    let base = c.lw(PACKETS_BUFFER);
    c.ww(PACKETS_CURSOR, index_value.wrapping_add(1));
    base.wrapping_add(index_value.wrapping_mul(PACKET_SIZE))
}

/// Sign-extends a 32-bit word the way `set32` does (value of a register).
#[inline]
fn sign(v: u32) -> u64 {
    (v as i32 as i64) as u64
}

/// `FUN_0011da30` — records an image transfer in the GIF queue.
///
/// - Argument: a0 = size of the transfer (also read by `FUN_00118ff8`).
/// - Tag = `0x31000000 | (v0 / 2048)` where `v0` is the result of
///   `FUN_00118ff8` and the division rounds toward zero (idiom
///   `(v + (v < 0 ? 2047 : 0)) >> 11`); the size occupies the high 32 bits.
///   Second qword = 0x4e.
/// - Return v0 = address of the written packet (residual).
/// - Uncertainty: the role of `FUN_00118ff8` and the identifier 0x4e are not
///   documented; "image" comes from the form of the tag (0x31 = image transfer).
pub fn emit_image_0x4e(c: &mut Ctx) {
    let size_value = c.u64(A0);
    call(c, FN_0011_8FF8);
    let address_value = emit_image(c, size_value, 0x4e);
    c.set32(V0, address_value);
    // `jr ra`: without this `c.jump` stays None and the dispatch stops (the EE
    // "hands back control" in the game). The bench did not see it before the return probe.
    return_value(c);
}

/// `FUN_0011daa8` — identical to [`emetimage0x4e`], second qword 0x4f.
pub fn emit_image_0x4f(c: &mut Ctx) {
    let size_value = c.u64(A0);
    call(c, FN_0011_8FF8);
    let address_value = emit_image(c, size_value, 0x4f);
    c.set32(V0, address_value);
    return_value(c);
}

/// Common body of [`emetimage0x4e`] and [`emetimage0x4f`].
fn emit_image(c: &mut Ctx, size_value: u64, command_value: u64) -> u32 {
    let v0 = c.u32(V0);
    let rounded = if (v0 as i32) >= 0 { v0 } else { v0.wrapping_add(2047) };
    let blocks = ((rounded as i32) >> 11) as u32;
    let tag = 0x3100_0000u64 | (blocks as u64) | (size_value << 32);
    let address_value = reserve_packet(c);
    c.wd(address_value, tag);
    c.wd(address_value.wrapping_add(8), command_value);
    address_value
}

/// `FUN_0011db20` — rectangle packet 0x4c.
///
/// - Arguments: a0 = low 9 bits of the tag, a1 = value written into the second word
///   of the packet (the 4 high bytes of the second qword keep their content).
/// - Tag = `(a0 & 0x1ff) | (pages_count << 16) | 0x01000000` with
///   `pages_count = (screen_height + (negative ? 63 : 0)) >> 6 & 0x3f` (division
///   by 64 rounded toward zero).
/// - Return v0 = tag (residual value of its construction).
pub fn emit_rectangle_0x4c(c: &mut Ctx) {
    emit_rectangle_page(c, 0x4c);
}

/// `FUN_0011db88` — rectangle packet 0x4d (same form as `emetrectangle0x4c`).
pub fn emit_rectangle_0x4d(c: &mut Ctx) {
    emit_rectangle_page(c, 0x4d);
}

/// Common body of [`emetrectangle0x4c`] and [`emetrectangle0x4d`].
fn emit_rectangle_page(c: &mut Ctx, command_value: u64) {
    let height_value = c.lw(SCREEN_HEIGHT);
    let rounded = if (height_value as i32) >= 0 { height_value } else { height_value.wrapping_add(63) };
    let pages = (((rounded as i32) >> 6) as u32) & 0x3f;
    let tag = (c.u32(A0) & 0x1ff) | (pages << 16) | 0x0100_0000;
    let value = c.u32(A1);
    let address_value = reserve_packet(c);
    c.wd(address_value, sign(tag));
    c.ww(address_value.wrapping_add(4), value);
    c.wd(address_value.wrapping_add(8), command_value);
    c.set32(V0, tag);
    return_value(c);
}

/// `FUN_0011dc38` — point packet 0x4d with two fixed mode bits.
///
/// - Arguments: a0 = low 9 bits of the tag, a1 = value written to the 2nd word.
/// - Tag = `(a0 & 0x1ff) | 0x00080000 | 0x0a000000`, second qword = 0x4d.
/// - Return v0 = 0x0a000000 (residual).
pub fn emit_point_0x4d(c: &mut Ctx) {
    let tag = (c.u32(A0) & 0x1ff) | 0x0008_0000 | 0x0a00_0000;
    let value = c.u32(A1);
    let address_value = reserve_packet(c);
    c.wd(address_value, sign(tag));
    c.ww(address_value.wrapping_add(4), value);
    c.wd(address_value.wrapping_add(8), 0x4d);
    c.set32(V0, 0x0a00_0000);
    return_value(c);
}

/// `FUN_0011dc80` — rectangle with four coordinates (command 0x41).
///
/// - Arguments: a0 = x, a1 = y, a2 = width, a3 = height.
/// - Each value is bounded (`movn`): x and the width to >= 0, y receives
///   `min(y, screen_height - 1)`, the height `min(height, screen_width - 1)`.
///   The comparisons are signed (64 bits) on the registers.
/// - Tag = `x | (y << 16) | (width << 32) | (height << 48)`.
/// - Return v0 = address of the packet.
pub fn emit_rectangle_0x41(c: &mut Ctx) {
    emit_rectangle_four(c, 0x41);
}

/// `FUN_0011dd18` — rectangle with four coordinates (command 0x40).
pub fn emit_rectangle_0x40(c: &mut Ctx) {
    emit_rectangle_four(c, 0x40);
}

/// Common body of [`emetrectangle0x41`] and [`emetrectangle0x40`].
fn emit_rectangle_four(c: &mut Ctx, command_value: u64) {
    // Register values (sign-extended by `set32`).
    let x = c.u64(A0);
    let y = c.u64(A1);
    let width_value = c.u64(A2);
    let mut height_value = c.u64(A3);

    let limit_x = sign(c.lw(SCREEN_WIDTH).wrapping_sub(1));
    let limit_y = sign(c.lw(SCREEN_HEIGHT).wrapping_sub(1));

    // movn height, limit_x, (limit_x < height)
    if (limit_x as i64) < (height_value as i64) {
        height_value = limit_x;
    }
    // movn y, limit_y, (limit_y < y)
    let mut y_clamp = y;
    if (limit_y as i64) < (y as i64) {
        y_clamp = limit_y;
    }
    // movn width, 0, (width >= 0)  ->  width = max(width, 0)
    let mut clamp_width = 0u64;
    if (width_value as i64) >= 0 {
        clamp_width = width_value;
    }
    // movn x, 0, (x >= 0)  ->  x = max(x, 0)
    let mut x_clamp = 0u64;
    if (x as i64) >= 0 {
        x_clamp = x;
    }

    let tag = x_clamp | (y_clamp << 16) | (clamp_width << 32) | (height_value << 48);
    let address_value = reserve_packet(c);
    c.wd(address_value, tag);
    c.wd(address_value.wrapping_add(8), command_value);
    c.set32(V0, address_value);
    return_value(c);
}

/// `FUN_0011ddb0` — centred rectangle, command 0x19.
///
/// - Arguments: a0 = ordinate, a1 = abscissa (pixels, relative to the centre).
/// - Tag: high 32 bits = `0x8000 - (width/2 + a1) * 16` (X), low 32 bits =
///   `0x8000 - (height/2 + a0) * 16` (Y): GS coordinates centred in 1/16 of
///   a pixel. The division by two rounds toward zero.
/// - Return v0 = 0x19 (residual).
pub fn emit_centred_rectangle_0x19(c: &mut Ctx) {
    emit_rectangle_center(c, 0x19);
}

/// `FUN_0011de30` — rectangle centre, command 0x18.
pub fn emit_centred_rectangle_0x18(c: &mut Ctx) {
    emit_rectangle_center(c, 0x18);
}

/// Common body of [`emetrectanglecentre0x19`] and [`emetrectanglecentre0x18`].
fn emit_rectangle_center(c: &mut Ctx, command_value: u32) {
    let width_value = c.lw(SCREEN_WIDTH);
    let height_value = c.lw(SCREEN_HEIGHT);
    // Division by two rounded toward zero: (v + (v >> 31 logical)) >> 1.
    let half_width = ((width_value.wrapping_add(width_value >> 31)) as i32 >> 1) as u32;
    let half_height = ((height_value.wrapping_add(height_value >> 31)) as i32 >> 1) as u32;

    let x = SCREEN_CENTER.wrapping_sub(half_width.wrapping_add(c.u32(A1)) << 4);
    let y = SCREEN_CENTER.wrapping_sub(half_height.wrapping_add(c.u32(A0)) << 4);
    let tag = sign(x) << 32 | sign(y);
    let address_value = reserve_packet(c);
    c.wd(address_value, tag);
    c.wd(address_value.wrapping_add(8), command_value as u64);
    c.set32(V0, command_value);
    return_value(c);
}

/// `FUN_0011df08` — packet 0x45 whose tag is the argument a0 (already formed).
pub fn emit_packet_0x45(c: &mut Ctx) {
    let tag = c.u64(A0);
    let address_value = reserve_packet(c);
    c.wd(address_value, tag);
    c.wd(address_value.wrapping_add(8), 0x45);
    c.set32(V0, address_value);
    return_value(c);
}

/// `FUN_0011df38` — packet 0x44 with constant tag 0xfffffffffffffffc.
///
/// No argument. Return v0 = address of the packet.
pub fn emit_packet_0x44(c: &mut Ctx) {
    let address_value = reserve_packet(c);
    c.wd(address_value, 0xffff_ffff_ffff_fffc);
    c.wd(address_value.wrapping_add(8), 0x44);
    c.set32(V0, address_value);
    return_value(c);
}

/// `FUN_0011df70` — packet 0x47: eight interleaved fields (a0..a3, t0..t3).
///
/// Tag fields (bits): a0 at 0, a1 shifted by 1, a2 by 4, a3 by 12, t0 by 14,
/// t1 by 15, t2 by 16, t3 by 17. The fields overlap: this is the encoding
/// wanted by the original, kept as is. Return v0 = 0x47.
pub fn emit_packet_0x47(c: &mut Ctx) {
    emit_packet_eight_fields(c, 0x47);
}

/// `FUN_0011dfd8` — packet 0x48 (same encoding as `emetpaquet0x47`).
pub fn emit_packet_0x48(c: &mut Ctx) {
    emit_packet_eight_fields(c, 0x48);
}

/// Common body of [`emetpaquet0x47`] and [`emetpaquet0x48`].
fn emit_packet_eight_fields(c: &mut Ctx, command_value: u32) {
    let tag = (((c.u64(T3) << 17) | c.u64(A0))
        | (c.u64(A3) << 12)
        | (c.u64(T1) << 15))
        | (((c.u64(A1) << 1) | (c.u64(A2) << 4)) | ((c.u64(T0) << 14) | (c.u64(T2) << 16)));
    let address_value = reserve_packet(c);
    c.wd(address_value, tag);
    c.wd(address_value.wrapping_add(8), command_value as u64);
    c.set32(V0, command_value);
    return_value(c);
}

/// `FUN_0011e0a8` — packet 0x25 (or 0x05 if the argument is zero).
///
/// - Argument: a0 = 0 -> first qword 0x05, otherwise 0x25.
/// - Second qword = 0x14 (20). Return v0 = address of the packet.
pub fn emit_packet_0x25(c: &mut Ctx) {
    let command_value: u64 = if c.u64(A0) != 0 { 0x25 } else { 0x05 };
    let address_value = reserve_packet(c);
    c.wd(address_value, command_value);
    c.wd(address_value.wrapping_add(8), 0x14);
    c.set32(V0, address_value);
    return_value(c);
}

/// `FUN_0011e350` — writes 0x3f as the command of the reserved packet.
///
/// No argument. Only the second qword is written: the packet tag keeps its
/// previous content (original behaviour). Return v0 = address of the packet.
pub fn write_vertex_count_0x3f(c: &mut Ctx) {
    let address_value = reserve_packet(c);
    c.wd(address_value.wrapping_add(8), 0x3f);
    c.set32(V0, address_value);
    return_value(c);
}

/// `FUN_0011e3a8` — address of the next free packet, without reserving it.
pub fn next_packet_address(c: &mut Ctx) {
    let index_value = c.lw(PACKETS_CURSOR);
    let base = c.lw(PACKETS_BUFFER);
    return_value_value(c, base.wrapping_add(index_value.wrapping_mul(PACKET_SIZE)));
}

/// `FUN_0011e3c8` — advances the packet index by 1 (packet filled by hand).
///
/// Return v0 = new value of the index.
pub fn advance_packet_pointer(c: &mut Ctx) {
    let index_value = c.lw(PACKETS_CURSOR).wrapping_add(1);
    c.ww(PACKETS_CURSOR, index_value);
    return_value_value(c, index_value);
}

// ---------------------------------------------------------------------------
// Menu linked lists
// ---------------------------------------------------------------------------

/// `FUN_0011cc18` — searches for or inserts a node in the menu linked list.
///
/// - Argument: a0 = pointer of the node to insert (16-byte header before it).
/// - Walk from `0x005808d8` following the chain `[4]`. A node whose state
///   (`[12] & 0xf`) is non-zero is skipped; for the others, the distances
///   between the current node and its successor are compared with the same
///   distances for the node to insert (unsigned comparison).
/// - Return v0 = successor of the node found (node + 16), or 0 if the list is
///   empty or loops back to the original node.
pub fn find_list_insertion_point(c: &mut Ctx) {
    let target_value = c.u32(A0).wrapping_sub(16);
    let mut current = c.lw(MENU_LIST);

    if current == target_value {
        return_value_value(c, 0);
        return;
    }
    loop {
        if c.lw(current.wrapping_add(12)) & 0xf == 0 {
            let distance_next = c.lw(current).wrapping_sub(current).wrapping_sub(16);
            let distance_target = c.lw(target_value).wrapping_sub(target_value).wrapping_sub(16);
            if distance_target < distance_next {
                return_value_value(c, current.wrapping_add(16));
                return;
            }
        }
        current = c.lw(current.wrapping_add(4));
        if current == target_value {
            return_value_value(c, 0);
            return;
        }
    }
}

/// `FUN_0011cd30` — inserts a block into the menu linked list.
///
/// - Arguments: a0 = destination block (16-byte header before it), a1 = source
///   block.
/// - The original calls `FUN_002eefcc(shifted destination, source, length)`
///   then `FUN_0011c838(source)` (marking), and links the two chains.
/// - Return v0 = a0 + 16 (address of the new node).
pub fn insert_in_list(c: &mut Ctx) {
    let source = c.u32(A1).wrapping_sub(16);
    let destination = c.u32(A0).wrapping_sub(16);
    let length_value = c.lw(c.u32(A1).wrapping_sub(16)).wrapping_sub(source);
    let gap = c.lw(destination).wrapping_sub(destination);

    let move_value = c.u32(A0).wrapping_add(gap.wrapping_sub(length_value).wrapping_sub(16));

    c.set64(A0, move_value as u64);
    c.set64(A1, source as u64);
    c.set64(A2, length_value as u64);
    call(c, FN_002E_EFCC);

    c.set64(A0, source as u64);
    call(c, FN_0011_C838);

    let link_value = c.lw(destination);
    c.ww(move_value, link_value);
    let previous = c.lw(destination);
    c.ww(previous.wrapping_add(4), move_value);
    c.ww(destination, move_value);
    c.ww(move_value.wrapping_add(4), destination);
    return_value_value(c, move_value.wrapping_add(16));
}

/// `FUN_001062f0` — processes the first active entry of the menu table.
///
/// - No argument.
/// - Walk over the 50 entries of `0x0057e2b0` (12 bytes): non-zero entry and
///   field `+4` (signed 16 bits) equal to 1 -> `FUN_0011cde8(&entry, 0)` on a
///   copy of the entry placed on the stack; if the result is non-zero,
///   `FUN_00106198(entry[0], entry[0])` then stop.
/// - Return v0 = 1 if an entry was processed, 0 otherwise.
pub fn scan_menu_table(c: &mut Ctx) {
    // The original reserves 0x50 bytes of stack FROM the entry (subiu sp,0x50) and
    // places the local buffer at `sp+0`. Without this reservation, the frame of
    // `FUN_0011cde8` (0xa0 bytes) overwrites `sp-80`: it saves s5 there at
    // `new_sp+0x50` = `original_sp-80`. The local word was then replaced
    // before `FUN_00106198`, which put the game in an endless wait in
    // `FUN_0011c8b8` (stop=0x0011c8e0 at vbl 875).
    let sp_input = c.u32(SP);
    c.set32(SP, sp_input.wrapping_sub(80));
    let slot_value = c.u32(SP);
    let mut input = TABLE_MENU;
    let end_value = TABLE_MENU.wrapping_add(INPUTS_MENU_COUNT as u32 * SIZE_INPUT_MENU);

    while input < end_value {
        let identifier = c.lw(input);
        if identifier != 0 && c.lh(input.wrapping_add(4)) == TYPE_ACTIVE_INPUT {
            c.ww(slot_value, identifier);
            c.set64(A0, slot_value as u64);
            c.set64(A1, 0);
            call(c, FN_0011_CDE8);
            if c.u32(V0) != 0 {
                let first_value = c.lw(slot_value);
                let second = c.lw(input);
                c.set64(A0, first_value as u64);
                c.set64(A1, second as u64);
                call(c, FN_0010_6198);
                c.set32(SP, sp_input);
                return_value_value(c, 1);
                return;
            }
        }
        input = input.wrapping_add(SIZE_INPUT_MENU);
    }
    c.set32(SP, sp_input);
    return_value_value(c, 0);
}

// ---------------------------------------------------------------------------
// State update
// ---------------------------------------------------------------------------

/// `FUN_00105b48` — state machine of an animated descriptor.
///
/// - Argument: a0 = address of the descriptor.
/// - Loops on `FUN_00105760(a0)` until a non-zero value (0 = nothing to
///   do), then:
///   * -1: `FUN_00179078(0, 0x00579530, 0x00579540)` (initialization);
///   * 1: `FUN_001127f8(a0)`;
///   * 2: `FUN_001127f8(a0)` then byte +1858 reset to 0 if the signed word +1844
///     is zero;
///   * 3: byte +1858 reset to 0 and byte +1856 set to 1.
///   Any other value restarts the wait.
/// - Return v0 = 3 (value of the final state).
pub fn descriptor_state_machine(c: &mut Ctx) {
    let descriptor = c.u64(A0);
    loop {
        c.set64(A0, descriptor);
        call(c, FN_0010_5760);
        let event = c.u32(V0) as i32;
        if event == 0 {
            continue;
        }
        if event != 1 && event != 2 && event != 3 && event != -1 {
            continue;
        }
        if event == -1 {
            c.set64(A0, 0);
            c.set64(A1, BUFFER_TRANSITION_A as u64);
            c.set64(A2, BUFFER_TRANSITION_B as u64);
            call(c, FN_0017_9078);
        }
        if event == 1 {
            c.set64(A0, descriptor);
            call(c, FN_0011_27F8);
        }
        if event == 2 {
            c.set64(A0, descriptor);
            call(c, FN_0011_27F8);
            if c.lh(descriptor as u32 + 1844) == 0 {
                c.wb(descriptor as u32 + 1858, 0);
            }
        }
        if event == 3 {
            c.wb(descriptor as u32 + 1858, 0);
            c.wb(descriptor as u32 + 1856, 1);
        }
        return_value_value(c, 3);
        return;
    }
}

/// `FUN_0010ad70` — signals the animated objects whose substructure (`+460`)
/// is still inactive to the handler `FUN_002f0008`.
///
/// - Arguments: a0, a1 passed as is (6th and 7th arguments of the call).
/// - For each active object (`byte +2` non-zero) whose pointer `+460` exists
///   and whose 16-bit word at `+6` is zero:
///   `FUN_002f0008(0x00308100, 0x00569600, object[+4], a0, a1)`.
/// - Return v0 = end address of the object array (base + count * 2112).
pub fn process_objects_to_2f0008(c: &mut Ctx) {
    let parameter_a = c.u64(A0);
    let parameter_b = c.u64(A1);
    let mut object = c.lw(TABLE_OBJECTS);
    let mut v0 = object.wrapping_add(c.lw(OBJECTS_COUNT).wrapping_mul(OBJECT_SIZE));

    loop {
        let end_value = c.lw(TABLE_OBJECTS).wrapping_add(c.lw(OBJECTS_COUNT).wrapping_mul(OBJECT_SIZE));
        if object == end_value {
            break;
        }
        if c.lb(object.wrapping_add(2)) != 0 {
            let under_value = c.lw(object.wrapping_add(460));
            if c.lhu(under_value.wrapping_add(6)) == 0 {
                c.set64(A0, 0x0030_8100);
                c.set64(A1, 0x0056_9600);
                c.set64(A2, c.lw(object.wrapping_add(4)) as u64);
                c.set64(A3, parameter_a);
                c.set64(T0, parameter_b);
                call(c, FN_002F_0008);
            }
        }
        object = object.wrapping_add(OBJECT_SIZE);
        v0 = c.lw(TABLE_OBJECTS).wrapping_add(c.lw(OBJECTS_COUNT).wrapping_mul(OBJECT_SIZE));
    }
    c.set32(V0, v0);
    return_value(c);
}

/// `FUN_0011cc78` — removes a block from the menu linked list, compacting the
/// freed space.
///
/// - Argument: a0 = pointer of the block (16-byte header before it).
/// - If the state of the next node (`[12] & 0xf`) is non-zero, the block is in use: no
///   effect, return a0.
/// - Otherwise the original unfolds the header block (`FUN_002eefcc(destination,
///   header, length)`), copies the links, then marks the old node with
///   `FUN_0011c838` (or updates its pointer if the state is free).
/// - Return v0 = position of the compacted node (new block + 16).
pub fn remove_block_from_list(c: &mut Ctx) {
    let block_value = c.u32(A0);
    let header = block_value.wrapping_sub(16);

    let mut next_value = c.lw(header);
    if c.lw(next_value.wrapping_add(12)) & 0xf != 0 {
        // Occupied block: nothing to do.
        return_value_value(c, block_value);
        return;
    }
    let length_value = next_value.wrapping_sub(header);
    next_value = c.lw(next_value);

    let place = next_value.wrapping_sub(length_value.wrapping_sub(16));
    let compact = place.wrapping_sub(16);

    c.set64(A0, compact as u64);
    c.set64(A1, header as u64);
    c.set64(A2, length_value as u64);
    call(c, FN_002E_EFCC);

    c.ww(place.wrapping_sub(16), next_value);
    c.ww(compact.wrapping_add(4), header);
    c.ww(block_value.wrapping_sub(16), compact);
    c.ww(next_value.wrapping_add(4), compact);

    let neighbor = c.lw(header.wrapping_add(4));
    if c.lw(neighbor.wrapping_add(12)) & 0xf == 0 {
        let link_value = c.lw(block_value.wrapping_sub(16));
        c.ww(neighbor, link_value);
    } else {
        c.set64(A0, header as u64);
        call(c, FN_0011_C838);
    }
    return_value_value(c, compact.wrapping_add(16));
}

/// `FUN_00117700` — builds four GIF packets for two drawing objects.
///
/// - Argument: a0 = buffer pointer (4 x 16 bytes).
/// - For each object (`0x0057f6d0`, then `0x0057f740`):
///   1. address packet: tag `0x30000006`, address of the vertex area;
///   2. size packet: tag `((used_vertices & 0x7fff) + 2) | 0x30000000`.
///   Each packet updates the word 0x7fec of the vertex area
///   (`n | 0x51000000`) and its value `+4` receives (vertex pointer - 32).
/// - Return v0 = a0 + 64 (end of the written buffer).
pub fn build_four_packets(c: &mut Ctx) {
    let base = c.u32(A0);
    let mut address_value = base;

    for object in [OBJECT_DRAWING_A, OBJECT_DRAWING_B] {
        // Packet 1: address of the vertex area.
        c.ww(address_value, 0x3000_0006);
        c.ww(address_value.wrapping_add(4), object);
        c.wd(address_value.wrapping_add(8), 0);

        // Update of the address tag in the vertex area.
        let vertices = c.lw(object.wrapping_add(FIELD_VERTICES)).wrapping_sub(BIAS_VERTICES);
        let tag = c.lhu(vertices.wrapping_add(TAG_VERTEX)) | TAG_VERTEX_ADDRESS;
        c.ww(vertices.wrapping_add(TAG_VERTEX), tag);

        // Packet 2: size (number of remaining vertices + 2).
        address_value = address_value.wrapping_add(16);
        let count_item = (c.lw(vertices.wrapping_add(USED_VERTICES)) & 0x7fff).wrapping_add(2);
        c.ww(address_value, count_item | TAG_VERTEX_SIZE);
        c.ww(address_value.wrapping_add(4), c.lw(object.wrapping_add(FIELD_VERTICES)).wrapping_sub(32));
        c.wd(address_value.wrapping_add(8), 0);
        address_value = address_value.wrapping_add(16);
    }
    c.set32(V0, base.wrapping_add(64));
    return_value(c);
}

/// `FUN_0011abc8` — adds the T0 counter to the total, then saves the
/// 56 bytes of the performance totals.
///
/// - No argument.
/// - `total[0] += T0` (word 0x00580838), then copy of 0x00580838..0x0058086f
///   to 0x00580870..0x005808a7. T0 is NOT reset to zero (unlike `counter_performance`).
/// - Return v0 = last qword copied, v1 = the one before it (residual).
pub fn add_up_and_save_counters(c: &mut Ctx) {
    let t0 = c.lw(COUNTER_T0);
    c.ww(TOTALS, c.lw(TOTALS).wrapping_add(t0));

    let mut last_data = 0u64;
    let mut before_value = 0u64;
    let mut offset = 0;
    while offset < TOTALS_SIZE {
        before_value = last_data;
        last_data = c.ld(TOTALS.wrapping_add(offset));
        c.wd(SAVE_TOTALS.wrapping_add(offset), last_data);
        offset += 8;
    }
    c.set64(V1, before_value);
    c.set64(V0, last_data);
    return_value(c);
}

/// `FUN_0011f8d0` — tells whether the current loading still has frames to go.
///
/// - No argument.
/// - If the flag 0x00307fe0 is zero: 0. Otherwise: 1 if the counter 0x00580b08
///   is non-zero, 0 otherwise.
pub fn loading_left_to_do(c: &mut Ctx) {
    let mut result = 0;
    if c.lw(FLAG_IMAGE_READY) != 0 {
        result = (c.lw(COUNTER_LOADING) != 0) as u32;
    }
    return_value_value(c, result);
}

/// `FUN_00124e00` — starts a screen transition.
///
/// - Argument: a0 passed to `FUN_001a5710` and to `FUN_0014e848`.
/// - Original sequence: `FUN_001a5710`, `FUN_0020ae18`, `FUN_0020a7b8`,
///   `FUN_00124da0`, `FUN_0014e848(a0)`, then transition active
///   (0x00580e4c = 1) and counters 0x00580e44 / 0x00580e48 reset to 0, finally
///   `FUN_001be4f0(0x00580000)`.
///   The three middle calls do not set their arguments: they receive what the
///   previous call left in a0 (reproduced as is).
/// - Return v0 = result of `FUN_001be4f0`, also written to 0x00580e60.
pub fn start_screen_transition(c: &mut Ctx) {
    let argument = c.u64(A0);
    call(c, FN_001A_5710);
    call(c, FN_0020_AE18);
    call(c, FN_0020_A7B8);
    call(c, FN_0012_4DA0);
    c.set64(A0, argument);
    call(c, FN_0014_E848);

    c.ww(TRANSITION_ACTIVE, 1);
    c.ww(TRANSITION_COUNTER_A, 0);
    c.ww(TRANSITION_COUNTER_B, 0);

    c.set64(A0, 0x0058_0000);
    call(c, FN_001B_E4F0);
    let result = c.u32(V0);
    c.ww(TRANSITION_RESULT, result);
    return_value_value(c, result);
}

/// `FUN_00124e70` — marks the end of a screen transition.
///
/// - No argument. Calls `FUN_0014e6f8`, writes 1 to 0x00580e40, returns 1.
pub fn mark_transition_end(c: &mut Ctx) {
    call(c, FN_0014_E6F8);
    c.ww(FLAG_END_TRANSITION, 1);
    return_value_value(c, 1);
}

/// `FUN_0020ae58` — resets the state of the eight controllers.
///
/// - No argument.
/// - Each entry of `0x0068f0a8` points to a descriptor containing three
///   pointers (`+16`, `+20`, `+24`): the first receives 0 at `[0]` and `[8]`
///   (16 bits), the second 0 at `[0]` and `[44]` (16 bits), the third 0 at
///   `[0]` and `[1]` (bytes).
/// - Return v0 = value of the pointer of the last entry read (residual).
pub fn reset_the_eight_pads(c: &mut Ctx) {
    let mut input = TABLE_PADS;
    let mut rest = PADS_COUNT - 1;

    loop {
        let descriptor = c.lw(input);
        rest -= 1;
        let first_value = c.lw(descriptor.wrapping_add(16));
        let second = c.lw(descriptor.wrapping_add(20));
        c.wh(first_value, 0);
        let third = c.lw(descriptor.wrapping_add(24));
        c.wh(second, 0);
        c.wb(third, 0);

        // Second set of fields: the original re-reads the pointer before advancing,
        // so the two blocks target the same controller.
        let same = c.lw(input);
        input = input.wrapping_add(4);
        let first_value = c.lw(same.wrapping_add(16));
        let second = c.lw(same.wrapping_add(20));
        c.wh(first_value.wrapping_add(8), 0);
        let third = c.lw(same.wrapping_add(24));
        c.wh(second.wrapping_add(44), 0);
        c.wb(third.wrapping_add(1), 0);

        if rest < 0 {
            break;
        }
    }
    c.set32(V0, c.lw(input.wrapping_sub(4)));
    return_value(c);
}

/// `FUN_002b37f8` — updates the state of a controller: current buttons,
/// repeats and rising edges.
///
/// - Arguments: a0 = controller channel, a1 = unused value (kept
///   by the original), a2 = word of the buttons read (low 16 bits).
/// - If the debug byte `0x02008258` is zero, the buttons are forced to 0.
/// - State entry (20 bytes) at `0x00551ca8 + 20 * channel`: `[0]` current
///   buttons, `[4]` previous buttons, `[8]` rising edges, `[12]` repeated
///   buttons, `[16]` repeat counter (reloaded to 12 when the buttons
///   change, counted down otherwise; at 0 it is set to 1 and the repeated buttons).
/// - If the global flag `0x007649a0` is zero, the function does not touch
///   anything and returns a0.
/// - Return v0 = rising edges = (buttons ^ previous) & buttons.
pub fn update_analog_pad_state(c: &mut Ctx) {
    let channel = c.u32(A0);
    if c.lb(ANALOG_PAD_FLAG) == 0 {
        return_value_value(c, channel);
        return;
    }
    let mut buttons = c.u32(A2) & 0xffff;
    if c.lb(BYTE_DEBUG_PAD) == 0 {
        buttons = 0;
    }

    let state_value = PADS_STATE.wrapping_add(channel.wrapping_mul(PAD_STATE_SIZE));
    let previous_value = c.lw(state_value);
    c.ww(state_value.wrapping_add(4), previous_value);

    if buttons == previous_value {
        let rest = c.lw(state_value.wrapping_add(16)).wrapping_sub(1);
        c.ww(state_value.wrapping_add(16), rest);
        if rest == 0 {
            c.ww(state_value.wrapping_add(12), buttons);
            c.ww(state_value.wrapping_add(16), 1);
        } else {
            c.ww(state_value.wrapping_add(12), 0);
        }
    } else {
        c.ww(state_value.wrapping_add(12), buttons);
        c.ww(state_value.wrapping_add(16), REPETITION_INITIAL);
    }

    let old_value = c.lw(state_value.wrapping_add(4));
    c.ww(state_value, buttons);
    let fronts = (buttons ^ old_value) & buttons;
    c.ww(state_value.wrapping_add(8), fronts);
    return_value_value(c, fronts);
}
