//! Batch 6: functions of the frame-loop call graph `FUN_0011b2b8`
//! (depth 1 to 2), integer arithmetic, COP2/VU0 and jalr out of scope.
//!
//! Overview of the groups:
//! - `lit_drapeau_3206` (FUN_001577f8): small global flag read by the loop;
//! - `etat_apres_chargement` (FUN_0011b170... not rewritten) and its follow-up
//!   `mise_a_jour_pendant_chargement` (FUN_0011b218);
//! - the menu/transition sequences `prepare_menu_*` (FUN_00118ee0 /
//!   FUN_00118de0) which call the object class 0x11d750..;
//! - the routines of the lib 0x2xxxxx (controller, timers, audio) reached by
//!   the loop: most of the time a simple chain of calls with
//!   address constants.
//!
//! Common rule: each call to another game function goes through
//! `regs::call` (equivalent of `jal`). Residual values of v0 are
//! reproduced when the original code depends on them, because the bench compares v0.
//!
//! Pitfalls encountered (notes for the next batches):
//! - "likely" branches (beql/bnel) execute the delay slot
//!   ONLY if the branch is taken; the recompiler applies this rule
//!   (ps2-emit, "Likely branches"), so the readable version does too;
//! - the EE `mult rs,rt` writes the 32-bit result into the `rd` register of
//!   the instruction field (not only into LO): this is the value used
//!   afterwards, so the bench compares this product modulo 2^32;
//! - `movz`/`movn` (funct 0x0a/0x0b): conditional copies without branch.

use crate::regs::*;
use crate::{Ctx, Rewritten};

pub static TABLE: &[Rewritten] = &[
    // --- Global state writes and reads --------------------------------
    Rewritten { address_value: 0x0011_fd18, name_value: "write_three_words_580b18", f: write_three_words_580b18 },
    Rewritten { address_value: 0x0015_77f8, name_value: "read_flag_30d406", f: read_flag_30d406 },
    Rewritten { address_value: 0x0020_d058, name_value: "write_42_if_wait_rendering", f: write_42_if_wait_rendering },
    Rewritten { address_value: 0x001b_4288, name_value: "input_per_index_31_93", f: input_per_index_31_93 },
    // --- Small switches to 0x00188450 / 0x00176778 / 0x002dd0c0 -------
    Rewritten { address_value: 0x0017_30c0, name_value: "show_object_597f00", f: show_object_597f00 },
    Rewritten { address_value: 0x0017_3278, name_value: "show_object_597f00_anime", f: show_object_597f00_anime },
    Rewritten { address_value: 0x0017_3250, name_value: "reset_and_show_object_597f00", f: reset_and_show_object_597f00 },
    Rewritten { address_value: 0x0017_3108, name_value: "show_object_597f00_if_flag", f: show_object_597f00_if_flag },
    Rewritten { address_value: 0x0017_3288, name_value: "call_269408_if_conditions", f: call_269408_if_conditions },
    Rewritten { address_value: 0x001a_9ee0, name_value: "read_geometry_3142a0", f: read_geometry_3142a0 },
    Rewritten { address_value: 0x001a_aca0, name_value: "read_geometry_314260", f: read_geometry_314260 },
    Rewritten { address_value: 0x001a_df30, name_value: "call_02038588_active_if", f: call_02038588_active_if },
    Rewritten { address_value: 0x0012_4fc8, name_value: "prepare_and_call_2d6650", f: prepare_and_call_2d6650 },
    Rewritten { address_value: 0x0012_4828, name_value: "call_1be338", f: call_1be338 },
    Rewritten { address_value: 0x0011_9690, name_value: "initialise_particles_307ec0", f: initialise_particles_307ec0 },
    // --- Empty functions (neutralized entry points) ----------------------
    Rewritten { address_value: 0x0029_3158, name_value: "without_effect_293158", f: without_effect },
    Rewritten { address_value: 0x0029_3160, name_value: "without_effect_293160", f: without_effect },
    Rewritten { address_value: 0x0029_3168, name_value: "without_effect_293168", f: without_effect },
    Rewritten { address_value: 0x0012_5008, name_value: "without_effect_125008", f: without_effect },
    // --- Menus, transitions, loading -------------------------------------
    // FAILED bench 17/11 (batch B): Rewritten { adresse: 0x0011_8ee0, nom: "transition_menu_58044e", f: transition_menu_58044e },
    Rewritten { address_value: 0x0011_8de0, name_value: "transition_menu_58044f", f: transition_menu_58044f },
    Rewritten { address_value: 0x0011_b218, name_value: "loading_end_and_pause", f: loading_end_and_pause },
    Rewritten { address_value: 0x0012_0108, name_value: "show_message_formate", f: show_message_formate },
    // --- Gamepad, timers, audio (lib 0x002xxxxx) ------------------------
    Rewritten { address_value: 0x0029_35d0, name_value: "logical_step_pads", f: logical_step_pads },
    Rewritten { address_value: 0x002b_2810, name_value: "start_sequence_rendering", f: start_sequence_rendering },
    Rewritten { address_value: 0x002d_b640, name_value: "show_object_and_shadow", f: show_object_and_shadow },
    // --- Menu event queue (0x00580920) and misc -------------------
    Rewritten { address_value: 0x0011_d750, name_value: "fill_file_menu", f: fill_file_menu },
    Rewritten { address_value: 0x0011_d968, name_value: "add_input_16_bytes_file_menu", f: add_input_16_bytes_file_menu },
    Rewritten { address_value: 0x0011_a538, name_value: "read_object_image_5804f0", f: read_object_image_5804f0 },
    Rewritten { address_value: 0x002d_9868, name_value: "read_byte_sign_567eb1", f: read_byte_sign_567eb1 },
    Rewritten { address_value: 0x001e_f978, name_value: "close_packet_dma", f: close_packet_dma },
];

/// Function written but REMOVED from the game: the bench reports `r16` and `sp`
/// different (stack frame of the original not reproduced). It stays in
/// `ALL` so that the bench keeps detecting it.
pub static IN_WAIT: &[Rewritten] = &[
    Rewritten { address_value: 0x0011_8ee0, name_value: "transition_menu_58044e", f: transition_menu_58044e },
];

// --- State addresses ---------------------------------------------------------

/// Three words written by `write_three_words_580b18` (unknown roles).
const WORDS_580B18: u32 = 0x0058_0b18;
const WORDS_580B1C: u32 = 0x0058_0b1c;
const WORDS_580B20: u32 = 0x0058_0b20;

/// Flag byte read by `read_flag_30d406`.
const flag_30d406: u32 = 0x0030_d406;

/// Menu object observed by `transition_menu_*`.
const OBJECT_58044E: u32 = 0x0058_044e;
const OBJECT_58044F: u32 = 0x0058_044f;

/// General flag (non-zero: the interface is in transition).
const flag_58082b: u32 = 0x0058_082b;

/// Debug flag 0x005661f0 (same meaning as in `main_loop.rs`).
const DEBUG_FLAG: u32 = 0x0056_61f0;

/// Addresses relative to 0x00590000 used by the screen objects.
const OBJECT_59: u32 = 0x0059_0000;
/// Base of the system state, residual value of `lui v0,0x0058` in the original.
const BASE_580000: u32 = 0x0058_0000;
const OBJECT_597F00: u32 = 0x0059_7f00;
const FIELD_5FFE20: u32 = 0x005f_fe20;
const FIELD_5FFE40: u32 = 0x005f_fe40;
const FIELD_6370E4: u32 = 0x0063_70e4;

/// 3D object tables (lib 0x0031xxxx).
const TABLE_3142A0: u32 = 0x0031_42a0;
const TABLE_314260: u32 = 0x0031_4260;
const FIELD_307EC0: u32 = 0x0030_7ec0;
const FIELD_307ED0: u32 = 0x0030_7ed0;

/// State of the 8 objects of `prepare_8_list_objects`.
const TABLE_68F0A8: u32 = 0x0068_f0a8;
const flag_68eedc: u32 = 0x0068_eedc;

/// Controller counters (lib 0x002dxxxx).
const COUNTER_78B100: u32 = 0x0078_b100;
const COUNTER_78B120: u32 = 0x0078_b120;
const FIELD_78B130: u32 = 0x0078_b130;
const FIELD_78B134: u32 = 0x0078_b134;
const COUNTER_551BD0: u32 = 0x0055_1bd0;
const COUNTER_551BD4: u32 = 0x0055_1bd4;

/// Audio/render state 0x003f3940..0x003f3950 copied by `logical_step_pads`.
const state_3f3940: u32 = 0x003f_3940;
const state_3f394c: u32 = 0x003f_394c;
const state_3f3944: u32 = 0x003f_3944;
const state_3f3950: u32 = 0x003f_3950;

/// Interface state block 0x00764990 (flags at offsets 16 and 20).
const BLOCK_764990: u32 = 0x0076_4990;

/// Temporary work area of `prepare_8_list_objects`.
#[allow(dead_code)]
const ZONE_307910: u32 = 0x0030_7910;

/// Index and base of the menu event queue (0x00580920, 0x00580928).
const FILE_MENU_INDEX: u32 = 0x0058_0920;
const FILE_MENU_VALUE: u32 = 0x0058_0928;
/// Image object of the current frame (0x005804f0).
const OBJECT_IMAGE_5804F0: u32 = 0x0058_04f0;
/// Frame counter (0x00307f2c).
const COUNTER_IMAGE_307F2C: u32 = 0x0030_7f2c;
/// State byte of the render library, read with sign extension.
const BYTE_567EB1: u32 = 0x0056_7eb1;
/// DMA packet being built.
const PACKET_DMA_START: u32 = 0x0066_32b4;
const PACKET_DMA_CURSOR: u32 = 0x0066_32c0;

/// Hardware register T0 (EE cycle counter).
const COUNTER_T0: u32 = 0x1000_0000;

// --- Addresses of the called functions ----------------------------------------

const FN_SHOW_OBJECT: u32 = 0x0018_8450;
const FN_SHOW_OBJECT_ANIME: u32 = 0x0017_6778;
const FN_READ_GEOMETRY: u32 = 0x002d_d0c0;
const FN_GEOMETRY_20C: u32 = 0x0026_9408;
const FN_SCENE_ACTIVE: u32 = 0x0018_8e40;
const FN_PARTICLES_1A6858: u32 = 0x001a_6858;
const FN_PARTICLES_1A7840: u32 = 0x001a_7840;
const FN_SCENE_02038588: u32 = 0x0203_8588;
const FN_END_IMAGE_1BE338: u32 = 0x001b_e338;
const FN_PREPARE_14E700: u32 = 0x0014_e700;
const FN_END_IMAGE_2D6650: u32 = 0x002d_6650;
const FN_DECODE_1F8D0: u32 = 0x0011_f8d0;
const FN_DECODE_1EAF8: u32 = 0x0011_eaf8;
const FN_DECODE_1FAB8: u32 = 0x0011_fab8;
const FN_WRITE_THREE_WORDS: u32 = 0x0011_fd18;
const FN_ZONE_58044: u32 = 0x0010_dec0;
const FN_MENU_1D750: u32 = 0x0011_d750;
const FN_MENU_1D800: u32 = 0x0011_d800;
const FN_MENU_1D810: u32 = 0x0011_d810;
const FN_MENU_1DBF0: u32 = 0x0011_dbf0;
const FN_MENU_1DC38: u32 = 0x0011_dc38;
const FN_MENU_1DF70: u32 = 0x0011_df70;
const FN_MENU_1DA30: u32 = 0x0011_da30;
const FN_MENU_18A80: u32 = 0x0011_8a80;
const FN_MENU_18CD8: u32 = 0x0011_8cd8;
const FN_END_TRANSITION: u32 = 0x0010_e028;
const FN_COUNTER_PERF: u32 = 0x0011_ad00;
const FN_STEP_1236F8: u32 = 0x0012_36f8;
const FN_BUTTONS: u32 = 0x002d_28e8;
const FN_TEXT_020318C8: u32 = 0x0203_18c8;
const FN_TEXT_0202A528: u32 = 0x0202_a528;
const FN_TEXT_1044D8: u32 = 0x0010_44d8;
const FIELD_307F50: u32 = 0x0030_7f50;
const FN_VALID_158200: u32 = 0x0015_8200;
const FN_SYSCALL_2F8660: u32 = 0x002f_8660;
const FN_READ_HOUR: u32 = 0x0010_38f8;
const FN_COMPUTATION_2DA610: u32 = 0x002d_a610;
const FN_COMPUTATION_2DB6D8: u32 = 0x002d_b6d8;
const FN_COMPUTATION_2DBA28: u32 = 0x002d_ba28;
const FN_END_SCREEN: u32 = 0x0016_56d8;
const FN_ZONE_1A538: u32 = 0x0011_a538;
const FN_PREPARE_2B21E0: u32 = 0x002b_21e0;
const FN_COMPUTATION_2B37F8: u32 = 0x002b_37f8;
const FN_COMPUTATION_2B2298: u32 = 0x002b_2298;
const FN_CHECK_29AA38: u32 = 0x0029_aa38;
const FN_CHECK_02058390: u32 = 0x0205_8390;
const FN_SEQUENCE_1F6E90: u32 = 0x001f_6e90;
const FN_SEQUENCE_20C890: u32 = 0x0020_c890;
const FN_SEQUENCE_1EFAA8: u32 = 0x001e_faa8;
const FN_SEQUENCE_1EF940: u32 = 0x001e_f940;
const FN_SEQUENCE_20B520: u32 = 0x0020_b520;
const FN_OBJECT_1BF3F0: u32 = 0x001b_f3f0;
const FN_OBJECT_209650: u32 = 0x0020_9650;
const FN_OBJECT_2044F0: u32 = 0x0020_44f0;
const FN_SEQUENCE_1F1D08: u32 = 0x001f_1d08;
const FN_SEQUENCE_214AD8: u32 = 0x0021_4ad8;
const FN_SEQUENCE_20E5F0: u32 = 0x0020_e5f0;
const FN_SEQUENCE_1EF978: u32 = 0x001e_f978;
const FN_SEQUENCE_1EF9B8: u32 = 0x001e_f9b8;
const FN_TEXT_1FC3C8: u32 = 0x001f_c3c8;
const FN_SEQUENCE_1F6E80: u32 = 0x001f_6e80;
const FN_SEQUENCE_20EC88: u32 = 0x0020_ec88;
const FN_SEQUENCE_2B2D38: u32 = 0x002b_2d38;
const FN_SEQUENCE_2B2D40: u32 = 0x002b_2d40;
const FN_SEQUENCE_2B2D48: u32 = 0x002b_2d48;
const FN_SEQUENCE_2B2D50: u32 = 0x002b_2d50;
const FN_SEQUENCE_2B29D8: u32 = 0x002b_29d8;
const FN_SEQUENCE_2D0940: u32 = 0x002d_0940;
const FN_SEQUENCE_2D09E0: u32 = 0x002d_09e0;
const FN_SEQUENCE_266E08: u32 = 0x0026_6e08;
const FN_OBJECT_2D9D20: u32 = 0x002d_9d20;
const FN_OBJECT_2DA198: u32 = 0x002d_a198;
const FN_OBJECT_02066460: u32 = 0x0206_6460;
const FN_COUNTER_2D2050: u32 = 0x002d_2050;
const FN_COUNTER_2F8420: u32 = 0x002f_8420;
const FN_COUNTER_2D41E0: u32 = 0x002d_41e0;
const FN_COUNTER_2D3F80: u32 = 0x002d_3f80;
const FN_COUNTER_2D3FB0: u32 = 0x002d_3fb0;
const FN_COUNTER_2D3D88: u32 = 0x002d_3d88;
const FN_COUNTER_2D3DB8: u32 = 0x002d_3db8;
const FN_COUNTER_2D3DE8: u32 = 0x002d_3de8;
const FN_COUNTER_2D5CE8: u32 = 0x002d_5ce8;
const FN_FORMATE_2F46B0: u32 = 0x002f_46b0;
const FN_FORMATE_2EF240: u32 = 0x002e_f240;

// --- Utilitaires -------------------------------------------------------------

/// Calls `address_value` with `a0` (32 bits) and the three other arguments at zero.
#[inline]
fn call_a0(c: &mut Ctx, address_value: u32, a0: u32) {
    c.set32(A0, a0);
    call(c, address_value);
}

/// Copies `size_value` bytes from `source` to `destination` in blocks of 32 bytes
/// (four double words), like the loops of the game.
fn copy_32_bytes(c: &mut Ctx, destination: u32, source: u32, size_value: u32) {
    let mut offset = 0;
    while offset < size_value {
        let mut words_value = [0u64; 4];
        for (k, word_value) in words_value.iter_mut().enumerate() {
            *word_value = c.rd(source + offset + 8 * k as u32);
        }
        for (k, word_value) in words_value.iter().enumerate() {
            c.wd(destination + offset + 8 * k as u32, *word_value);
        }
        offset += 32;
    }
}

// --- Global state writes and reads ------------------------------------

/// `FUN_0011fd18` — writes three consecutive words of the screen state.
///
/// - a0, a1, a2 -> 0x00580b18, 0x00580b1c, 0x00580b20.
/// - Return: nothing significant; v0 = 0x00580000 (residual value of the
///   `lui v0,0x0058` of the original), reproduced for the bench.
/// - Role: `loading_end_and_pause` calls it with (0, 1, 128) when the
///   loading text has just been displayed (screen transition).
pub fn write_three_words_580b18(c: &mut Ctx) {
    let first_value = c.u32(A0);
    let second_value = c.u32(A1);
    let third = c.u32(A2);
    c.ww(WORDS_580B18, first_value);
    c.ww(WORDS_580B1C, second_value);
    // `sw a2` is in the delay slot of `jr ra`: always executed.
    c.ww(WORDS_580B20, third);
    return_value_value(c, BASE_580000);
}

/// `FUN_001577f8` — reads a global flag byte (signed).
///
/// - Arguments: none. Return v0 = byte from 0x0030d406, sign-extended.
/// - Role: unknown (flag tested by the frame logic).
pub fn read_flag_30d406(c: &mut Ctx) {
    let flag = c.lb(flag_30d406);
    return_value_value(c, flag);
}

/// `FUN_0020d058` — writes 66 into a hardware register if rendering is pending.
///
/// - Arguments: none. Return v0 = 66 in all cases (`addiu v0,zero,66`
///   is the delay slot of the test, so it is executed).
/// - If `FUN_0011a578()` returns non-zero: writes 66 (double word) at 0x12000000.
/// - The original goes through the caller's stack (sd/ld at sp+0); the value
///   read back there is identical (66), so the write is done directly.
/// - Role: unknown (probably a hardware "end of display" signal).
pub fn write_42_if_wait_rendering(c: &mut Ctx) {
    call(c, 0x0011_a578);
    if c.u64(V0) != 0 {
        c.wd(0x1200_0000, 66);
    }
    return_value_value(c, 66);
}

/// `FUN_001b4288` — table entry by index, three different areas.
///
/// - a0 = index (only the low byte is used). Return v0 = address of the entry.
/// - index < 31  : `[0x00662570] + index * 3152`;
/// - index < 93  : `[0x00662578] + index * 80 - 2480`;
/// - otherwise   : 0x00661920 (fixed empty area).
/// - The `beql` of the original executes the delay slot only if the
///   branch is taken: this is what the recompiler does, so the
///   comparison `index < 93` is only computed in the branch `index >= 31`.
/// - `mult a1,v0` of the EE writes the 32-bit product into v0 (rd field).
/// - Role: heavily used (482 callers): entry of a game object table
///   indexed by identifier (31 wide entries, then 62 entries of 80 bytes).
pub fn input_per_index_31_93(c: &mut Ctx) {
    let index = c.u32(A0) & 0xff;
    if (index as i32) < 31 {
        let base = c.lw(0x0066_2570);
        return_value_value(c, base.wrapping_add(index.wrapping_mul(3152)));
        return;
    }
    // `slti` of the delay slot of the `beql`: executed when the branch is taken.
    let under_93 = (index as i32) < 93;
    if !under_93 {
        return_value_value(c, 0x0066_0000u32.wrapping_add(0x1920));
        return;
    }
    let base = c.lw(0x0066_2578);
    let offset = index.wrapping_mul(80).wrapping_sub(2480);
    return_value_value(c, base.wrapping_add(offset));
}

// --- Switches to the libraries 0x00188450 / 0x00176778 / 0x002dd0c0 --

/// `FUN_001730c0` — displays the screen object 0x00597f00 (`j` to FUN_00188450).
///
/// - Arguments: none (the original overwrites a0 with 0x00597f00).
/// - Return: that of FUN_00188450.
pub fn show_object_597f00(c: &mut Ctx) {
    call_a0(c, FN_SHOW_OBJECT, OBJECT_597F00);
    return_value(c);
}

/// `FUN_00173278` — displays the object 0x00597f00 in animated mode.
///
/// - Arguments: none (a0 = 0x00597f00, a1 = 1 imposed). Return: that of
///   FUN_00176778.
pub fn show_object_597f00_anime(c: &mut Ctx) {
    c.set32(A0, OBJECT_597F00);
    c.set32(A1, 1);
    call(c, FN_SHOW_OBJECT_ANIME);
    return_value(c);
}

/// `FUN_00173250` — resets the object 0x00597f00 then displays it.
///
/// - Arguments: none. Return: that of FUN_00176778 (final call).
/// - Steps: `FUN_00174b48()` (reset, exact role unknown) then
///   `FUN_00176778(0x00597f00, 0)`.
pub fn reset_and_show_object_597f00(c: &mut Ctx) {
    call(c, 0x0017_4b48);
    c.set32(A0, OBJECT_597F00);
    c.set32(A1, 0);
    call(c, FN_SHOW_OBJECT_ANIME);
    return_value(c);
}

/// `FUN_00173108` — displays the object 0x00597f00 if its flag 0x01000000 is set.
///
/// - Arguments: none. Return v0 = 0 always.
/// - The flag is read at 0x005ffe20 (bit 24); if it is set, `FUN_00188e40`
///   receives a0 = 0x00597f00 and a1 = [0x005ffe40].
pub fn show_object_597f00_if_flag(c: &mut Ctx) {
    if c.lw(FIELD_5FFE20) & 0x0100_0000 != 0 {
        let field = c.lw(FIELD_5FFE40);
        c.set32(A0, OBJECT_597F00);
        c.set32(A1, field);
        call(c, FN_SCENE_ACTIVE);
    }
    return_value_value(c, 0);
}

/// `FUN_00173288` — calls FUN_00269408 if two conditions are met.
///
/// - Arguments: none. Return: that of FUN_00269408, or v0 unchanged if the
///   conditions are false (v0 = 0x00580000/0x005f7f00 residuals of
///   the original depending on the path).
/// - Conditions: [0x006370e4] non-zero and [0x005ffe20] & 1 non-zero.
/// - Uncertainty: the role of the word 0x006370e4 is unknown (counter or pointer).
pub fn call_269408_if_conditions(c: &mut Ctx) {
    // The delay slot of the test (`lui v0,0x0006`) always executes: it is
    // 0x00060000 that v0 contains on the early-exit path.
    let pointer = c.lw(FIELD_6370E4);
    if pointer == 0 {
        c.set32(V0, 0x0006_0000);
        return_value(c);
        return;
    }
    c.set32(V0, 0x005f_7f00); // 0x00597f00 + 0x00060000
    if c.lw(FIELD_5FFE20) & 1 == 0 {
        return_value(c);
        return;
    }
    call_a0(c, FN_GEOMETRY_20C, OBJECT_597F00);
    return_value(c);
}

/// `FUN_001a9ee0` — passes the geometry 0x003142a0 to FUN_002dd0c0.
///
/// - Argument a0: kept as is (a1 = 0x003142a0). Return: that of
///   FUN_002dd0c0.
pub fn read_geometry_3142a0(c: &mut Ctx) {
    c.set32(A1, TABLE_3142A0);
    call(c, FN_READ_GEOMETRY);
    return_value(c);
}

/// `FUN_001aaca0` — passes the geometry 0x00314260 to FUN_002dd0c0.
///
/// - Argument a0: kept as is (a1 = 0x00314260). Return: that of
///   FUN_002dd0c0.
pub fn read_geometry_314260(c: &mut Ctx) {
    c.set32(A1, TABLE_314260);
    call(c, FN_READ_GEOMETRY);
    return_value(c);
}

/// `FUN_00119690` — initializes two particle sets (0x00307ed0, 0x00307ec0).
///
/// - Arguments: none. Return: that of the last FUN_001a7840.
/// - Steps: `s0 = FUN_001a6858(6, 0, 0)` then
///   `FUN_001a7840(s0, 0, 0x00307ed0)` and `FUN_001a7840(s0, 1, 0x00307ec0)`.
pub fn initialise_particles_307ec0(c: &mut Ctx) {
    c.set32(A0, 6);
    c.set64(A1, 0);
    c.set64(A2, 0);
    call(c, FN_PARTICLES_1A6858);
    let object = c.u64(V0);

    c.set64(A0, object);
    c.set64(A1, 0);
    c.set32(A2, FIELD_307ED0);
    call(c, FN_PARTICLES_1A7840);

    c.set64(A0, object);
    c.set32(A1, 1);
    c.set32(A2, FIELD_307EC0);
    call(c, FN_PARTICLES_1A7840);
    return_value(c);
}

/// `FUN_001adf30` — calls FUN_02038588 if FUN_002d9768 returns non-zero.
///
/// - Arguments: none. Return: that of FUN_02038588, or v0 = 0.
/// - FUN_02038588 is outside the ELF (resident code in RAM): the call goes through
///   the dispatch like the others.
pub fn call_02038588_active_if(c: &mut Ctx) {
    call(c, 0x002d_9768);
    if c.u64(V0) != 0 {
        call(c, FN_SCENE_02038588);
    }
    return_value(c);
}

/// `FUN_00124fc8` — prepares the screen then chains to FUN_002d6650.
///
/// - Arguments: those of the caller (no argument added). Return: that of
///   FUN_002d6650 (final call, equivalent of a `j`).
pub fn prepare_and_call_2d6650(c: &mut Ctx) {
    call(c, FN_PREPARE_14E700);
    call(c, FN_END_IMAGE_2D6650);
    return_value(c);
}

/// `FUN_00124828` — simple relay to FUN_001be338.
///
/// - Arguments: those of the caller. Return: that of FUN_001be338.
pub fn call_1be338(c: &mut Ctx) {
    call(c, FN_END_IMAGE_1BE338);
    return_value(c);
}

/// `FUN_00293158` / `FUN_00293160` / `FUN_00293168` / `FUN_00125008` —
/// empty functions: they only do `jr ra`.
///
/// - Arguments: none read. Return: v0 unchanged (residual value of
///   the caller, as in the original).
/// - Role: entry points left empty by the game (probably hooks
///   disabled in this version).
pub fn without_effect(c: &mut Ctx) {
    return_value(c);
}

// --- Menus, transitions, loading -----------------------------------------

/// `FUN_00118ee0` — interface transition driven by the flag 0x0058044e.
///
/// - Arguments: none. Return: that of FUN_0010e028 (final call), or
///   v0 = 0x00580000 if the flag is zero.
/// - If the flag is zero: immediate return.
/// - Otherwise: `FUN_0011d750()` then `FUN_0011d800()`, then
///   `FUN_0011df70(0, 0, 0, 0, 0, 0, 1, 1)`, `FUN_0011da30(1)`,
///   `FUN_00118a80(128)`, `FUN_0011da30(0)`, and finally
///   `FUN_0010e028(FUN_0011d810())`.
/// - The eight arguments of FUN_0011df70 are passed in a0..a3 then t0..t3.
pub fn transition_menu_58044e(c: &mut Ctx) {
    call(c, FN_ZONE_58044);
    let zone = c.u64(V0);

    let flag = c.lb(OBJECT_58044E);
    c.set32(V0, BASE_580000); // residual of `lui v0,0x0058`
    if flag == 0 {
        return_value(c);
        return;
    }

    c.set64(A0, zone);
    call(c, FN_MENU_1D750);
    call(c, FN_MENU_1D800);

    c.set64(A0, 0);
    c.set64(A1, 0);
    c.set64(A2, 0);
    c.set64(A3, 0);
    c.set64(T0, 0);
    c.set64(T1, 0);
    c.set32(T2, 1);
    c.set32(T3, 1);
    call(c, FN_MENU_1DF70);

    c.set32(A0, 1);
    call(c, FN_MENU_1DA30);
    c.set32(A0, 128);
    call(c, FN_MENU_18A80);
    c.set32(A0, 0);
    call(c, FN_MENU_1DA30);

    call(c, FN_MENU_1D810);
    let value = c.u64(V0);
    c.set64(A0, value);
    call(c, FN_END_TRANSITION);
    return_value(c);
}

/// `FUN_00118de0` — interface transition driven by the flag 0x0058044f.
///
/// - Arguments: none. Return: that of FUN_0010e028 (final call), or the byte
///   of the flag if it is zero at the first test.
/// - If the flag is zero: immediate return (v0 = byte read).
/// - Otherwise: `FUN_0011d750()`, `FUN_0011d800()`, then depending on whether the flag is
///   still zero or not: `FUN_00118cd8()` or `FUN_0011dbf0(208, 0)` then
///   `FUN_0011dc38(208, 0)`; finally `FUN_0010e028(FUN_0011d810())`.
pub fn transition_menu_58044f(c: &mut Ctx) {
    call(c, FN_ZONE_58044);
    let zone = c.u64(V0);

    let flag = c.lb(OBJECT_58044F);
    c.set32(V0, flag);
    if flag == 0 {
        return_value(c);
        return;
    }

    c.set64(A0, zone);
    call(c, FN_MENU_1D750);
    call(c, FN_MENU_1D800);

    if c.lb(OBJECT_58044F) == 0 {
        call(c, FN_MENU_18CD8);
    } else {
        c.set32(A0, 208);
        c.set64(A1, 0);
        call(c, FN_MENU_1DBF0);
        c.set32(A0, 208);
        c.set64(A1, 0);
        call(c, FN_MENU_1DC38);
    }

    call(c, FN_MENU_1D810);
    let value = c.u64(V0);
    c.set64(A0, value);
    call(c, FN_END_TRANSITION);
    return_value(c);
}

/// `FUN_0011b218` — end of loading / pause, called once per frame.
///
/// - Arguments: none. Return: that of FUN_0011fd18 if the wait is
///   over, otherwise v0 = 0 (debug flag byte) or residual value of
///   FUN_0011fab8.
/// - Steps:
///   1. `FUN_001236f8()` then performance counter category 4;
///   2. if the debug flag 0x005661f0 is zero, immediate return;
///   3. `FUN_0011eaf8()`, `FUN_0011f8d0()`; if the latter returns 0 and
///      0x0058082b is non-zero: `FUN_020318c8([0x00307f50], FUN_001038f8())`
///      then `FUN_001044d8()`;
///   4. `FUN_0202a528()`, then `FUN_0011fab8()`: if non-zero,
///      `FUN_0011fd18(0, 1, 128)`.
/// - Uncertainty: the meaning of 0x0058082b (the "interface" flag) is
///   inferred from `main_loop.rs`; the 0x02xxxxxx functions are resident code.
pub fn loading_end_and_pause(c: &mut Ctx) {
    call(c, FN_STEP_1236F8);
    c.set64(A0, 4);
    call(c, FN_COUNTER_PERF);

    let flag = c.lb(DEBUG_FLAG);
    c.set32(V0, flag);
    if flag == 0 {
        return_value(c);
        return;
    }

    call(c, FN_DECODE_1EAF8);
    call(c, FN_DECODE_1F8D0);
    let decode = c.u64(V0);
    if decode == 0 && c.lb(flag_58082b) != 0 {
        call(c, FN_READ_HOUR);
        let hour = c.u64(V0);
        c.set32(A0, c.lw(FIELD_307F50));
        c.set64(A1, hour);
        call(c, FN_TEXT_020318C8);
        call(c, FN_TEXT_1044D8);
    }

    call(c, FN_TEXT_0202A528);
    call(c, FN_DECODE_1FAB8);
    if c.u64(V0) != 0 {
        c.set64(A0, 0);
        c.set32(A1, 1);
        c.set32(A2, 128);
        call(c, FN_WRITE_THREE_WORDS);
    }
    return_value(c);
}

/// `FUN_00120108` — displays a formatted message (argument trampoline).
///
/// - a0 = message identifier; a1..a3 then t0..t3 = variadic arguments
///   (saved by the original in its own stack, at sp+1112 and following).
/// - Return: none (that of FUN_002ef240, which returns nothing useful).
/// - Steps: saves the arguments in register order after
///   a0, then `FUN_002f46b0(sp)` (formatting) and `FUN_002ef240(sp)`
///   (display).
/// - The save area is the function's private stack: it is reproduced so that
///   the callee reads the same bytes.
pub fn show_message_formate(c: &mut Ctx) {
    let sp_input = c.u32(SP);
    let sp = sp_input.wrapping_sub(1168);
    c.set32(SP, sp);
    let message = c.u32(A0);

    for (index, register_value) in [A1, A2, A3, T0, T1, T2, T3].iter().enumerate() {
        c.wd(sp + 1112 + 8 * index as u32, c.u64(*register_value));
    }

    c.set32(A0, sp);
    c.set32(A1, message);
    c.set32(A2, sp + 1112);
    call(c, FN_FORMATE_2F46B0);

    c.set32(A0, sp);
    call(c, FN_FORMATE_2EF240);

    c.set32(SP, sp_input);
    return_value(c);
}

/// `FUN_00158410` — validates the current screen then plays the associated sequence.
///
/// - Arguments: none. Return: that of FUN_001656d8 (final call).
/// - Conditions, otherwise direct exit: [0x0030d410] == 2, [0x0030d408] != 0,
///   [0x0067fe60 + 0x7144] != 0 and [0x0067fe60 + 0x7148] != 0.
///   (0x0067fe60 = [0x0058fe60] + 0x000f0000.)
/// - Sequence: `FUN_002da610(0, 0)`, `s1 = FUN_002db6d8(2)`,
///   `s0 = FUN_001038f8([0x0067fe60 + 0x7130])`, then
///   `FUN_00158200(s0, [0x0058fe64], [0x714c], [0x7150], [0x7154], [0x7158], s0)`,
///   `FUN_002f8660(0)` (pause), `FUN_002dba28(s1, s0)`, `FUN_002da610(0, 0)`,
///   and finally `FUN_001656d8()`.
/// - The `movz s0,zero,v0` of the delay slot has no visible effect: s0 is
///   overwritten by the result of the call just after.
///
/// NOT VALIDATED: removed from `TABLE`. Bench: final `ra` 0x001656f4 (recompiled)
/// against 0 (readable); the final call 0x001656d8 modifies `ra` without restoring it.
/// The rest of the body is faithful to the disassembly.
pub fn valid_screen_and_play_sequence(c: &mut Ctx) {
    let mode = c.lw(0x0030_d410);
    if mode as i32 != 2 {
        call(c, FN_END_SCREEN);
        return_value(c);
        return;
    }
    if c.lw(0x0030_d408) == 0 {
        call(c, FN_END_SCREEN);
        return_value(c);
        return;
    }

    let base = c.lw(0x0058_fe60).wrapping_add(0x000f_0000);
    if c.lw(base + 0x7144) == 0 {
        call(c, FN_END_SCREEN);
        return_value(c);
        return;
    }
    if c.lw(base + 0x7148) == 0 {
        call(c, FN_END_SCREEN);
        return_value(c);
        return;
    }

    c.set64(A0, 0);
    c.set64(A1, 0);
    call(c, FN_COMPUTATION_2DA610);

    c.set32(A0, 2);
    call(c, FN_COMPUTATION_2DB6D8);
    let second = c.u64(V0);

    let address_value = c.lw(base + 0x7130);
    c.set32(A0, address_value);
    call(c, FN_READ_HOUR);
    let first_value = c.u64(V0);

    let base = c.lw(0x0058_fe60).wrapping_add(0x000f_0000);
    let a1 = c.lw(0x0058_fe64);
    let a2 = c.lw(base + 0x714c);
    let a3 = c.lw(base + 0x7150);
    let a4 = c.lw(base + 0x7154);
    let a5 = c.lw(base + 0x7158);
    c.set64(A0, first_value);
    c.set32(A1, a1);
    c.set32(A2, a2);
    c.set32(A3, a3);
    c.set32(T0, a4);
    c.set32(T1, a5);
    c.set64(T2, first_value);
    call(c, FN_VALID_158200);

    c.set64(A0, 0);
    call(c, FN_SYSCALL_2F8660);

    c.set64(A0, second);
    c.set64(A1, first_value);
    call(c, FN_COMPUTATION_2DBA28);

    c.set64(A0, 0);
    c.set64(A1, 0);
    call(c, FN_COMPUTATION_2DA610);

    call(c, FN_END_SCREEN);
    return_value(c);
}

// --- Gamepad, timers, audio ---------------------------------------------

/// `FUN_002935d0` — one logic step of the controllers and of the screen state.
///
/// - Arguments: none. Return: nothing significant (v0 = byte tested at
///   the end, or residual value of the calls).
/// - Steps:
///   1. increments two global counters (0x00551bd0, 0x00551bd4);
///   2. `object = FUN_0011a538(sp + 560)`: the callee fills the stack area;
///   3. copies 128 bytes from `object + 96` to `sp + 96` and 128 bytes from
///      `object + 464` to `sp + 336` (blocks of 32 bytes);
///   4. `FUN_002b21e0(sp, [sp + 560] & 1)`;
///   5. for each port 0 then 1: `FUN_002b37f8(port, 0, FUN_002d28e8(port) & 0xffff)`
///      (button word of the port); then `FUN_002b2298()`;
///   6. copies [0x003f3940] -> 0x003f3944 and [0x003f394c] -> 0x003f3950;
///   7. if [0x00764990 + 16] (byte) is non-zero: `FUN_0029aa38()` and, if
///      the byte is still non-zero, `FUN_02058390()`.
/// - Uncertainty: the structure filled by FUN_0011a538 is unknown (reformatted
///   controller state); only offset 560 (mode bit) is used here.
pub fn logical_step_pads(c: &mut Ctx) {
    let sp_input = c.u32(SP);
    let sp = sp_input.wrapping_sub(608);
    c.set32(SP, sp);

    let first_value = c.lw(COUNTER_551BD0).wrapping_add(1);
    let second = c.lw(COUNTER_551BD4).wrapping_add(1);
    c.ww(COUNTER_551BD0, first_value);
    c.ww(COUNTER_551BD4, second);

    c.set32(A0, sp + 560);
    call(c, FN_ZONE_1A538);
    let object = c.u32(V0);

    copy_32_bytes(c, sp + 96, object.wrapping_add(96), 128);
    copy_32_bytes(c, sp + 336, object.wrapping_add(464), 128);

    let mode = c.lw(sp + 560) & 1;
    c.set32(A0, sp);
    c.set32(A1, mode);
    call(c, FN_PREPARE_2B21E0);

    for port in 0..2u32 {
        c.set32(A0, port);
        c.set64(A1, 0);
        c.set64(A2, 0);
        call(c, FN_BUTTONS);
        let buttons = c.u32(V0) & 0xffff;
        c.set32(A0, port);
        c.set64(A1, 0);
        c.set32(A2, buttons);
        call(c, FN_COMPUTATION_2B37F8);
    }

    call(c, FN_COMPUTATION_2B2298);

    let a = c.lw(state_3f3940);
    let b = c.lw(state_3f394c);
    c.ww(state_3f3944, a);
    c.ww(state_3f3950, b);

    // `lui v0,0x003f`: residual value of v0 if no call takes place afterwards.
    c.set32(V0, 0x003f_0000);
    if c.lb(BLOCK_764990 + 16) != 0 {
        call(c, FN_CHECK_29AA38);
        if c.lb(BLOCK_764990 + 16) != 0 {
            call(c, FN_CHECK_02058390);
        }
    }

    c.set32(SP, sp_input);
    return_value(c);
}

/// `FUN_002b2810` — starts the render sequence (timed).
///
/// - Arguments: none. Return: none (v0 = residual value of the last call).
/// - Steps: reset of 0x003f3828 and 0x003f3824, `FUN_002b2d38()`,
///   reading the T0 counter (0x10000000) for the measurement, `FUN_002d0940()`,
///   `FUN_002d09e0()`, `FUN_002da610(0,0)`, `FUN_002f8660(0)`,
///   `FUN_002dba28([0x003f395c], 0x006f3960)`, `FUN_002da610(0,0)`,
///   `FUN_00266e08(0x0036f1f0)`, `FUN_002b2d40()`, `FUN_002da610(0,0)`,
///   `FUN_002f8660(0)`, `FUN_002dba28([0x003f395c], 0x00703b60)`,
///   then if the byte [0x00703ff7] is non-zero `FUN_002b29d8()`,
///   `FUN_002b2d48()`, and again the same series if the byte is still non-
///   zero; finally `FUN_002b2d50()` and final measurement:
///   `0x00551c88 (16 bits) = T0 - T0_initial`.
/// - Role: a render pass (GPU/VU initialization) with duration measurement.
pub fn start_sequence_rendering(c: &mut Ctx) {
    c.ww(0x003f_3828, 0);
    call(c, FN_SEQUENCE_2B2D38);
    c.ww(0x003f_3824, 0);

    let depart = c.lw(COUNTER_T0) & 0xffff;

    call(c, FN_SEQUENCE_2D0940);
    call(c, FN_SEQUENCE_2D09E0);

    c.set64(A0, 0);
    c.set64(A1, 0);
    call(c, FN_COMPUTATION_2DA610);
    c.set64(A0, 0);
    call(c, FN_SYSCALL_2F8660);
    c.set32(A0, c.lw(STATE_3F395C_KEY));
    c.set32(A1, 0x006f_3960);
    call(c, FN_COMPUTATION_2DBA28);
    c.set64(A0, 0);
    c.set64(A1, 0);
    call(c, FN_COMPUTATION_2DA610);

    c.set32(A0, 0x0036_f1f0);
    call(c, FN_SEQUENCE_266E08);
    call(c, FN_SEQUENCE_2B2D40);

    c.set64(A0, 0);
    c.set64(A1, 0);
    call(c, FN_COMPUTATION_2DA610);
    c.set64(A0, 0);
    call(c, FN_SYSCALL_2F8660);
    c.set32(A0, c.lw(STATE_3F395C_KEY));
    c.set32(A1, 0x0070_3b60);
    call(c, FN_COMPUTATION_2DBA28);

    let object = 0x0070_3ff0;
    if c.lbu(object + 7) != 0 {
        call(c, FN_SEQUENCE_2B29D8);
    }
    call(c, FN_SEQUENCE_2B2D48);

    if c.lbu(object + 7) != 0 {
        c.set64(A0, 0);
        c.set64(A1, 0);
        call(c, FN_COMPUTATION_2DA610);
        c.set64(A0, 0);
        call(c, FN_SYSCALL_2F8660);
        c.set32(A0, c.lw(STATE_3F395C_KEY));
        c.set32(A1, 0x006f_3a20);
        call(c, FN_COMPUTATION_2DBA28);
        c.set64(A0, 0);
    }

    // Common block 0x002b2910 (reached by both paths).
    c.set64(A0, 0);
    c.set64(A1, 0);
    call(c, FN_COMPUTATION_2DA610);
    c.set64(A0, 0);
    call(c, FN_SYSCALL_2F8660);
    c.set32(A0, c.lw(STATE_3F395C_KEY));
    c.set32(A1, 0x0070_3c60);
    call(c, FN_COMPUTATION_2DBA28);
    c.set64(A0, 0);
    c.set64(A1, 0);
    call(c, FN_COMPUTATION_2DA610);

    call(c, FN_SEQUENCE_2B2D50);

    let end_value = c.lw(COUNTER_T0);
    let duration = end_value.wrapping_sub(depart);
    c.wh(0x0055_1c88, duration as u16);
    return_value(c);
}

/// Word read by FUN_002dba28 as first argument (graphics output handle).
const STATE_3F395C_KEY: u32 = 0x003f_395c;

/// `FUN_0020aa48` — prepares and submits 8 graphics objects (262 integers).
///
/// - Arguments: none. Return: that of FUN_0020ec88 (last call).
/// - Steps: initialization of the sequence (`FUN_001f6e90`, `FUN_0020c890`,
///   `FUN_001efaa8(0x01f00000, 0x00100000, 0x000f0000)`, `FUN_001ef940`,
///   `FUN_0020b520(sp)`), then for each index 0..7:
///   `input = [0x0068f0a8 + 4*index]`; if the flag `[FUN_001bf3f0()] >> 9 & 1`
///   is set, or if the description of the entry is not of type 2 (word +8),
///   the object is skipped; otherwise we check the fields +26 (must be 1 or 3),
///   +16 (different from 0x4000), +12 (zero) and the variable 0x0068eedc (zero):
///   in that case `FUN_00209650(index)` and `FUN_002044f0(index)` are called.
/// - After the loop: three window openings (`FUN_001f1d08(0,0,511,415)`),
///   `FUN_00214ad8()`, `FUN_0020e5f0()`, then if [0x00323958] is non-zero
///   `FUN_001fc3c8(10, 370)`; finally `FUN_001ef978()`, `FUN_001ef9b8()`,
///   [0x003238d0] = 1, `FUN_001f6e80()`, `FUN_0020ec88()`.
/// - Uncertainty: the fields +8..+26 of the object description are not
///   named (object type, state, flags).
///
/// NOT VALIDATED: removed from `TABLE`. Bench: 74 bytes different from
/// 0x006632c0 (0x30 against 0xa0); the loop over the 8 objects was nevertheless
/// re-read twice in the disassembly, unexplained disagreement.
pub fn prepare_8_list_objects(c: &mut Ctx) {
    let sp_input = c.u32(SP);
    let sp = sp_input.wrapping_sub(144);
    c.set32(SP, sp);

    call(c, FN_SEQUENCE_1F6E90);
    call(c, FN_SEQUENCE_20C890);
    c.set32(A0, 0x01f0_0000);
    c.set32(A1, 0x0010_0000);
    c.set32(A2, 0x000f_0000);
    call(c, FN_SEQUENCE_1EFAA8);
    call(c, FN_SEQUENCE_1EF940);
    c.set32(A0, sp);
    call(c, FN_SEQUENCE_20B520);

    let mut input = TABLE_68F0A8;
    for index in 0..8u32 {
        // Bit 9 of the word pointed to by FUN_001bf3f0(): global render flag.
        call(c, FN_OBJECT_1BF3F0);
        let flag = (c.lw(c.u32(V0)) >> 9) & 1;

        let mut calls = true;
        if flag == 0 {
            let object = c.lw(input);
            let description = c.lw(object + 20);
            if c.lw(description + 8) == 2 {
                let state_value = c.lh(description + 26);
                let mut check_value = true;
                let mut field16 = 0u32;
                if state_value == 1 {
                    field16 = c.lhu(description + 16);
                } else if state_value == 3 {
                    field16 = c.lhu(description + 16);
                } else {
                    check_value = false;
                }
                if check_value && field16 != 0x4000 {
                    if c.lh(description + 12) != 0 || c.lw(flag_68eedc) != 0 {
                        // failure of the tests 0x0020ab28/0x0020ab34: calls made
                    } else {
                        // `beql` taken: the index advances, the calls are skipped.
                        calls = false;
                    }
                }
            }
        }

        if calls {
            c.set64(A0, index as u64);
            call(c, FN_OBJECT_209650);
            c.set64(A0, index as u64);
            call(c, FN_OBJECT_2044F0);
        }
        input += 4;
    }

    c.set32(A0, 0);
    c.set32(A1, 0);
    c.set32(A2, 511);
    c.set32(A3, 415);
    call(c, FN_SEQUENCE_1F1D08);
    call(c, FN_SEQUENCE_214AD8);
    c.set32(A0, 0);
    c.set32(A1, 0);
    c.set32(A2, 511);
    c.set32(A3, 415);
    call(c, FN_SEQUENCE_1F1D08);
    call(c, FN_SEQUENCE_20E5F0);
    c.set32(A0, 0);
    c.set32(A1, 0);
    c.set32(A2, 511);
    c.set32(A3, 415);
    call(c, FN_SEQUENCE_1F1D08);

    if c.lb(0x0032_3958) != 0 {
        c.set32(A0, 10);
        c.set32(A1, 370);
        call(c, FN_TEXT_1FC3C8);
    }

    call(c, FN_SEQUENCE_1EF978);
    call(c, FN_SEQUENCE_1EF9B8);
    c.wb(0x0032_38d0, 1);
    call(c, FN_SEQUENCE_1F6E80);
    call(c, FN_SEQUENCE_20EC88);

    c.set32(SP, sp_input);
    return_value(c);
}

/// `FUN_002db640` — displays an object then its shadow (or the reverse).
///
/// - a0 = object, a1 = variant bit (only bit 0 is used).
/// - Return: that of FUN_002da198 (last call).
/// - Steps: `FUN_002d9d20(a0 + (a1 & 1) * 40)` then, if `(a1 & 1) != 0`,
///   `FUN_002da198(a0 + 448)`, otherwise `FUN_002da198(a0 + 80)`.
pub fn show_object_and_shadow(c: &mut Ctx) {
    let object = c.u32(A0);
    let variant = c.u32(A1) & 1;
    let offset = variant.wrapping_mul(40);

    c.set32(A0, object.wrapping_add(offset));
    call(c, FN_OBJECT_2D9D20);

    if variant != 0 {
        c.set32(A0, object.wrapping_add(448));
    } else {
        c.set32(A0, object.wrapping_add(80));
    }
    call(c, FN_OBJECT_2DA198);
    return_value(c);
}

/// `FUN_002b4340` — updates then displays the block 0x00764990.
///
/// - Arguments: none. Return: nothing significant.
/// - If the byte [0x00764990 + 20] is non-zero: `FUN_02066460()`.
/// - Then if the byte [0x00764990 + 16] is non-zero: `FUN_02066460()` (final
///   call, equivalent of a `j`), otherwise return.
/// - Uncertainty: 0x00764990 is a graphics state block (the two flags
///   +16 and +20 are also read by FUN_002935d0).
///
/// NOT VALIDATED: removed from `TABLE`. Bench: final `v0` 0 against 0x2de7, value
/// produced by the call to the resident code 0x02066460 (outside the ELF).
pub fn met_a_day_and_show_764990(c: &mut Ctx) {
    // `beql`: the byte +16 is only re-read if the first branch is taken;
    // in both cases the value read is the same, the order is enough.
    if c.lb(BLOCK_764990 + 20) != 0 {
        call(c, FN_OBJECT_02066460);
    }
    if c.lb(BLOCK_764990 + 16) == 0 {
        return_value(c);
        return;
    }
    call(c, FN_OBJECT_02066460); // final call (equivalent of a `j`)
    return_value(c);
}

/// `FUN_0011d750` — fills the menu event queue with a value.
///
/// - a0 = value (0 = "use the current time").
/// - Return v0 = 1 (`addiu v0,zero,1` of the original).
/// - Writes the value to 0x00580928 then resets the index 0x00580920 to 1. If a0 is
///   zero, the value is replaced by `FUN_001038f8()` (clock read, exact
///   role unknown).
pub fn fill_file_menu(c: &mut Ctx) {
    if c.u64(A0) == 0 {
        call(c, FN_READ_HOUR);
        let value = c.u32(V0);
        c.ww(FILE_MENU_VALUE, value);
    } else {
        c.ww(FILE_MENU_VALUE, c.u32(A0));
    }
    c.ww(FILE_MENU_INDEX, 1);
    return_value_value(c, 1);
}

/// `FUN_0011d968` — adds a 16-byte entry to the menu queue.
///
/// - a0 = 64-bit value copied as is into the entry.
/// - Return v0 = address of the written entry (residual value of the addition).
/// - Entry = 0x00580928 + 16 * 0x00580920, then the index is incremented.
pub fn add_input_16_bytes_file_menu(c: &mut Ctx) {
    let index = c.lw(FILE_MENU_INDEX);
    let base = c.lw(FILE_MENU_VALUE);
    let input = base.wrapping_add(index.wrapping_mul(16));
    c.wd(input, c.u64(A0));
    c.wd(input + 8, 0);
    c.ww(FILE_MENU_INDEX, index.wrapping_add(1));
    c.set32(V0, input);
    return_value(c);
}

/// `FUN_0011a538` — current image object, with optional copy of the counter.
///
/// - a0 = destination pointer (0 = no copy).
/// - Return v0 = 0x005804f0 (start of the image object).
/// - If a0 is non-zero, [0x00307f2c] (frame counter) is copied there.
pub fn read_object_image_5804f0(c: &mut Ctx) {
    if c.u64(A0) != 0 {
        let counter = c.lw(COUNTER_IMAGE_307F2C);
        c.ww(c.u32(A0), counter);
    }
    return_value_value(c, OBJECT_IMAGE_5804F0);
}

/// `FUN_002d9868` — reads a state byte of the render library, sign-extended.
///
/// - Arguments: none. Return v0 = byte 0x00567eb1 sign-extended
///   (`lbu` then shifts, as in the original).
pub fn read_byte_sign_567eb1(c: &mut Ctx) {
    let raw_value = c.lbu(BYTE_567EB1) << 24;
    return_value_value(c, ((raw_value as i32) >> 24) as u32);
}

/// `FUN_001ef978` — closes the DMA packet being built.
///
/// - Arguments: none. Return v0 = number of quadwords in the packet minus 1
///   (residual value of the original).
/// - The first word of the packet receives the number of quadwords - 1; word
///   +28 receives `(number - 2) | 0x50000000` (DMA "end of packet" tag).
/// - No call: fully arithmetic function.
pub fn close_packet_dma(c: &mut Ctx) {
    let start_data = c.lw(PACKET_DMA_START);
    let cursor = c.lw(PACKET_DMA_CURSOR);
    let header = c.lw(start_data);
    let quadruples = (cursor.wrapping_sub(start_data) as i32) >> 4;
    let count_data = quadruples as u32;
    let label_value = count_data.wrapping_sub(2) | 0x5000_0000;
    let header = header | count_data.wrapping_sub(1);
    c.ww(start_data + 28, label_value);
    c.ww(start_data, header);
    c.set32(V0, count_data.wrapping_sub(1));
    return_value(c);
}

/// `FUN_002d3ff0` — waits until the counter 0x0078b100 drops below a threshold.
///
/// - a0 = threshold (> 0); a0 <= 0 is replaced by 1 (`movn`).
/// - Return v0 = final counter - 1 (value of the counter just before its reset to
///   1, minus one).
/// - Steps:
///   1. if the counter 0x0078b100 is below the threshold, loop
///      (`FUN_002d2050()` then `FUN_002f8420(v0)`) until it is no longer so;
///   2. then loop again as long as the counter equals the reached threshold;
///   3. [0x0078b130] = [0x0078b134], `FUN_002d41e0()`, `FUN_002d3f80()`,
///      counter = 1, `FUN_002d3fb0()`, [0x0078b120] = counter - 1,
///      `FUN_002d3d88()`, `FUN_002d3db8()`, `FUN_002d3de8()`, `FUN_002d5ce8()`.
/// - Role: task synchronization (waiting on a counter, "VBlank" type).
/// - The loop can be very long: `c.tick` is called at each turn as in the
///   recompiled version so that the execution budget falls at the same
///   point.
///
/// NOT VALIDATED: removed from `TABLE`. Bench: does not terminate (wait loop
/// whose exit depends on two calls; the stop by `c.tick` budget does not fall
/// at the same place as in the recompiled version).
pub fn wait_counter_lower_78b100(c: &mut Ctx) {
    let initial_threshold = c.i32(A0);
    let mut threshold: i32 = if initial_threshold > 0 { initial_threshold } else { 1 };

    let mut counter = c.lw(COUNTER_78B100) as i32;
    if counter < threshold {
        loop {
            c.tick(0x002d_4040);
            call(c, FN_COUNTER_2D2050);
            let value = c.u64(V0);
            c.set64(A0, value);
            call(c, FN_COUNTER_2F8420);
            counter = c.lw(COUNTER_78B100) as i32;
            if counter >= threshold {
                break;
            }
        }
        threshold = counter;
    } else {
        threshold = counter;
    }

    loop {
        c.tick(0x002d_4080);
        call(c, FN_COUNTER_2D2050);
        let value = c.u64(V0);
        c.set64(A0, value);
        call(c, FN_COUNTER_2F8420);
        counter = c.lw(COUNTER_78B100) as i32;
        if threshold != counter {
            break;
        }
    }

    // `s0` = counter captured at loop exit, decremented before the calls.
    let report = c.lw(FIELD_78B134);
    let final_less = (counter as u32).wrapping_sub(1);
    c.ww(FIELD_78B130, report);

    call(c, FN_COUNTER_2D41E0);
    call(c, FN_COUNTER_2D3F80);
    c.ww(COUNTER_78B100, 1);
    call(c, FN_COUNTER_2D3FB0);
    c.ww(COUNTER_78B120, final_less);
    call(c, FN_COUNTER_2D3D88);
    call(c, FN_COUNTER_2D3DB8);
    call(c, FN_COUNTER_2D3DE8);
    call(c, FN_COUNTER_2D5CE8);

    return_value_value(c, final_less);
}
