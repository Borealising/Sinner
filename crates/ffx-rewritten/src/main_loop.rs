//! Frame loop and game speed (NOTES.md, section 29.71).
//!
//! Overview:
//! - `logical_of_count_step` (FUN_00116068) gives how many times the game
//!   logic is updated during the current frame. The debug speed setting
//!   (byte 0x003038ec) is changed by the controller in
//!   `read_pad_and_setting_speed` (FUN_001160c0).
//! - `counter_performance` (FUN_0011ad00) accumulates the EE cycle counter T0
//!   by category, then resets T0 to zero.
//! - `process_loading_in_wait` (FUN_0011b0d0) watches for a pending
//!   loading request (`launch_loading`, FUN_0011b0a8).
//!
//! Common rule: each call to another game function goes through
//! `regs::call` (equivalent of `jal`). The residual return values
//! (v0) of the functions without explicit return are reproduced path by
//! path, because the verification bench compares v0.

use crate::regs::*;
use crate::{Ctx, Rewritten};

// --- Game speed and controller -------------------------------------------------

/// Debug speed setting: number of logic steps per frame.
/// Byte read as a signed integer (`lb`): becomes negative -> reset to 0 and
/// `FLAG_STEP_UNIQUE` set to 1.
const SETTING_SPEED_DEBUG: u32 = 0x0030_38ec;
/// Button word (current value, 32 bits): written by `FUN_002d28e8`.
const CURRENT_BUTTONS: u32 = 0x0030_38f4;
/// Rising edges: bits of the buttons pressed during this frame.
const BUTTONS_FRONTS: u32 = 0x0030_38f8;
/// Four bytes read by `FUN_002d29b8` (index 0..3, bytes 0x003038fc..0x003038ff).
const READS_PAD: u32 = 0x0030_38fc;
/// Button word of the previous frame.
const PREVIOUS_BUTTONS: u32 = 0x0030_3900;
/// Flag set to 1 when the mask-4 button is held without the mask-8 one
/// (reset to 0 at the start of each frame). Read by `FUN_001160b0` (not rewritten).
const FLAG_303904: u32 = 0x0030_3904;
/// "Single step requested" flag: set to 1 when the speed drops below zero.
/// Cleared at the start of each frame of `read_pad_and_setting_speed`.
const FLAG_STEP_UNIQUE: u32 = 0x0057_f683;
/// Forced mode: 1 if the mask-1 button is held, the forced value then replaces
/// the debug speed setting.
const FLAG_MODE_FORCE: u32 = 0x0057_f681;
/// Logic step value used in forced mode.
const FORCED_VALUE: u32 = 0x0057_f682;
/// Debug flag (non-zero = the debug speed mechanism is active).
/// Exact role unknown.
const DEBUG_FLAG: u32 = 0x0056_61f0;

// --- Performance counters --------------------------------------------------

/// EE cycle counter T0 (hardware register).
const COUNTER_T0: u32 = 0x1000_0800;
/// Totals of T0 per category: word i = 0x00580838 + 4 * i.
const TOTALS_PERFORMANCE: u32 = 0x0058_0838;

// --- Pending loading -----------------------------------------------------

/// Pending loading request (identifier), -1 = none.
const REQUEST_LOADING: u32 = 0x0058_08b8;
/// Result of the last pass of `FUN_0021fe08`; -1 = no result yet.
const RESULT_LOADING: u32 = 0x0058_08bc;
/// Copy of the frame counter at the time of the last completed loading.
const COUNTER_LOADING: u32 = 0x0058_08b0;
/// Frame/loading counter (incremented when a loading completes).
const COUNTER_IMAGES: u32 = 0x0030_7f30;

/// Addresses of the called functions (equivalent of the `jal`s).
const FN_READ_FLAG_STEP_UNIQUE: u32 = 0x0011_6058;
const FN_READ_PAD_BUTTONS: u32 = 0x002d_28e8;
const FN_READ_PAD_BYTE: u32 = 0x002d_29b8;
const FN_PAD_ANALOG: u32 = 0x0011_9a10;
const FN_LOCK_DEBUG: u32 = 0x0011_5ff0;
const FN_LOADING_PASS: u32 = 0x0021_fe08;
const FN_LAUNCH_LOADING: u32 = 0x0011_b0a8;

/// Is the scene still playing by itself, with nothing to press? Given by the program.
pub static SCENE_GOES_ON: std::sync::OnceLock<fn() -> bool> = std::sync::OnceLock::new();
/// Logic steps for each picture of a skipped scene (`FFX_SKIP_STEPS`, tests only).
static SKIP_STEPS: std::sync::LazyLock<u32> = std::sync::LazyLock::new(|| std::env::var("FFX_SKIP_STEPS").ok().and_then(|v| v.parse().ok()).unwrap_or(16).clamp(1, 100));

/// Skipped scene: ends the film being played, through the flag with which the game itself stops one. True while the film
/// is loading, playing or stopping; a film that is ready but held back lets the scene go on.
fn stop_film(c: &mut Ctx) -> bool {
    // g_MovieMode (1: read from the disc), g_MovieReady, g_MovieWork; then fields of the work area.
    const MODE: u32 = 0x0030_d410;
    const READY: u32 = 0x0030_d3ec;
    const WORK: u32 = 0x0058_fe54;
    const FRAME: u32 = 0x5_0528;
    const FLAGS: u32 = 0x5_05c0;
    const TOTAL: u32 = 0x5_0708;
    const LAST_FRAME: u32 = 0x5_052c;
    const SAME_FRAME: u32 = 0x5_0530;
    const PLAYING: u32 = 4;
    const STOP: u32 = 8;
    const HELD: u32 = 0x100;
    const ENDED: u32 = 0x8000;
    let work = c.lw(WORK);
    if c.lw(MODE) != 1 || c.lw(READY) == 0 || work == 0 { return false; }
    let flags = c.lw(work + FLAGS);
    if flags & ENDED != 0 {
        // The script may wait for a given picture of the film: they all went by.
        let total = c.lw(work + TOTAL);
        c.ww(work + FRAME, total);
        // A film that stays on the same picture is released by the game after 601 turns (`MovieMainUpdate`): this one is over.
        c.ww(work + LAST_FRAME, total);
        c.ww(work + SAME_FRAME, 0x258);
        return false;
    }
    if flags & HELD != 0 { return false; }
    if flags & (PLAYING | STOP) == PLAYING { c.ww(work + FLAGS, flags | STOP); }
    true
}

/// Advance past speech in a skipped scene. Return true while the game still needs
/// to keep the voice and its delayed caption on the same timeline.
fn wait_for_caption(c: &mut Ctx) -> bool {
    // g_SndStreamBusyFlags, g_SndShoutStreamBusy, then SndStopStream.
    const BUSY: [u32; 2] = [0x0078_ba08, 0x0078_ba0c];
    const STOP: u32 = 0x002d_7908;
    // The sound processor needs a few pictures to answer: no need to ask each time.
    static TURN: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    // Ending a voice before a delayed field caption appears can run the close event
    // before the open event, leaving the caption visible after the next battle.
    let speaking = BUSY.iter().any(|&a| c.lw(a) != 0);
    if !speaking || !ffx_engine::interface_text::dialogue_page_ready(&c.ram) {
        TURN.store(0, std::sync::atomic::Ordering::Relaxed);
        return speaking;
    }
    if TURN.fetch_add(1, std::sync::atomic::Ordering::Relaxed) % 8 == 0 { call(c, STOP); }
    false
}

// At field handoff g_AtelCtrlWorks clears bit 7 before the current effect
// finishes. The game advances its teardown between pictures. Another batch
// here can reach the effect sync check before that work has run.
fn effect_needs_frame(c: &Ctx) -> bool {
    const FIELD_FLAGS: u32 = 0x0058_d450;
    const EFFECT_STATE: u32 = 0x0066_2618;
    c.lw(FIELD_FLAGS) & 0x80 == 0 && c.lw(EFFECT_STATE) != 0
}

#[cfg(test)]
#[test]
fn skip_yields_only_during_an_effect_handoff() {
    let mut c = Ctx::new();
    c.ww(0x0058_d450, 0x89);
    c.ww(0x0066_2618, 5);
    assert!(!effect_needs_frame(&c));
    c.ww(0x0058_d450, 0x09);
    assert!(effect_needs_frame(&c));
    c.ww(0x0066_2618, 6);
    assert!(effect_needs_frame(&c));
    c.ww(0x0066_2618, 0);
    assert!(!effect_needs_frame(&c));
}

/// `FFX_SKIP_LOG` (tests): what the game is doing, each time it changes, with the time and the number of steps.
static SKIP_LOG: std::sync::LazyLock<bool> = std::sync::LazyLock::new(|| std::env::var_os("FFX_SKIP_LOG").is_some());
fn log_skip(c: &mut Ctx, goes_on: bool, film: bool) {
    static LAST: std::sync::Mutex<Option<([u32; 7], std::time::Instant, u32)>> = std::sync::Mutex::new(None);
    let work = c.lw(0x0058_fe54);
    let now = [c.lw(0x0031_94d0), goes_on as u32, film as u32, if work != 0 && c.lw(0x0030_d410) == 1 { c.lw(work + 0x5_05c0) } else { 0 }, c.lw(0x0078_ba08) | c.lw(0x0078_ba0c), c.lw(0x0058_d450), c.cd_read_done as u32];
    // Time spent in the steps, and in the rest of the picture (from its last step to the first one of the next).
    static PARTS: std::sync::Mutex<Option<(std::time::Instant, u32, f64, f64, u32)>> = std::sync::Mutex::new(None);
    let picture = c.lw(COUNTER_IMAGE_307F2C);
    let mut parts = PARTS.lock().unwrap();
    let q = parts.get_or_insert((std::time::Instant::now(), picture, 0.0, 0.0, 0));
    let t = q.0.elapsed().as_secs_f64() * 1e3;
    if q.1 == picture { q.2 += t } else { q.3 += t; q.4 += 1; if q.4 % 50 == 0 { eprintln!("SKIPPARTS {} pictures: steps {:.0} ms, rest {:.0} ms", q.4, q.2, q.3); } }
    (q.0, q.1) = (std::time::Instant::now(), picture);
    drop(parts);
    let Ok(mut last) = LAST.lock() else { return };
    match last.as_mut() {
        Some(l) if l.0 == now => l.2 += 1,
        l => {
            if let Some(l) = l { eprintln!("SKIP {:7.1} ms {:4} steps: place {:08x} goes_on {} film {} {:x} voice {:x} control {:08x} cd {} waits {:x?}", l.1.elapsed().as_secs_f64() * 1e3, l.2, l.0[0], l.0[1], l.0[2], l.0[3], l.0[4], l.0[5], l.0[6], std::mem::take(&mut *WAITS.lock().unwrap())); }
            *last = Some((now, std::time::Instant::now(), 1));
        }
    }
}

/// `AtelPollNative` (0x0014b9e0): asks a script operation whether its wait is over. a0: operation, a1: actor, a2: its data.
/// Returns 5 (done, go on) for an operation without a wait of its own.
fn poll_native(c: &mut Ctx) {
    const TABLES: u32 = 0x0058_e9a8; // g_AtelNativeTables
    let id = c.u32(A0);
    let table = c.lw(TABLES + (id >> 12) * 4);
    let poll = c.lw(table + (id & 0xfff) * 16 + 4);
    if poll == 0 { return return_value_value(c, 5); }
    let (actor, data) = (c.u32(A1), c.u32(A2));
    c.set32(A0, actor);
    c.set32(A1, data);
    call(c, poll);
    if *SKIP_LOG && ps2_rt::frame_pacing::PASS.load(std::sync::atomic::Ordering::Relaxed) && c.u32(V0) & 1 == 0 {
        *WAITS.lock().unwrap().entry(id).or_insert(0) += 1;
    }
    return_value(c);
}
static WAITS: std::sync::Mutex<std::collections::BTreeMap<u32, u32>> = std::sync::Mutex::new(std::collections::BTreeMap::new());

/// Trails and particles of the effects: these functions only build the picture, from a state that others move on. The game
/// calls them at each logic step, so a skipped scene, whose pictures nobody sees, does without them.
macro_rules! not_while_skipping {
    ($($name:ident $address:literal),* $(,)?) => { $(
        fn $name(c: &mut Ctx) {
            if ps2_rt::frame_pacing::PASS.load(std::sync::atomic::Ordering::Relaxed) { return return_value(c); }
            crate::engine_hooks::original(c, $address);
        }
    )* };
}
/// Called in their original version too: never kept by the dispatcher.
pub const EFFECT_DRAWS: [u32; 9] = [0x0028_89f0, 0x0028_9160, 0x0028_9b68, 0x0027_1988, 0x0027_6008, 0x0027_73a0, 0x0027_ae48, 0x0027_cab0, 0x0027_e080];
not_while_skipping!(
    trail_draw 0x0028_89f0, trail_grad_draw 0x0028_9160, ribbon_draw 0x0028_9b68, field_render 0x0027_1988, field_camera_render 0x0027_6008,
    camera_dis_pos_render 0x0027_73a0, field_rev_render 0x0027_ae48, field_spd_render 0x0027_cab0, field_global_render 0x0027_e080,
);

pub static TABLE: &[Rewritten] = &[
    Rewritten { address_value: 0x0028_89f0, name_value: "KeShpTrail_Draw", f: trail_draw },
    Rewritten { address_value: 0x0028_9160, name_value: "KeShpTrailGrad_Draw", f: trail_grad_draw },
    Rewritten { address_value: 0x0028_9b68, name_value: "KeShpRibbon_Draw", f: ribbon_draw },
    Rewritten { address_value: 0x0027_1988, name_value: "pppDrawShapeFieldRender", f: field_render },
    Rewritten { address_value: 0x0027_6008, name_value: "pppDrawShapeFieldCameraRender", f: field_camera_render },
    Rewritten { address_value: 0x0027_73a0, name_value: "pppDrawShapeCameraDisPosRender", f: camera_dis_pos_render },
    Rewritten { address_value: 0x0027_ae48, name_value: "pppDrawShapeFieldRevRender", f: field_rev_render },
    Rewritten { address_value: 0x0027_cab0, name_value: "pppDrawShapeFieldSpdRender", f: field_spd_render },
    Rewritten { address_value: 0x0027_e080, name_value: "pppDrawShapeFieldGlobalRender", f: field_global_render },
    Rewritten { address_value: 0x0014_b9e0, name_value: "poll_native", f: poll_native },
    Rewritten { address_value: 0x0011_6058, name_value: "read_flag_step_unique", f: read_flag_step_unique },
    Rewritten { address_value: 0x0011_6068, name_value: "logical_of_count_step", f: logical_of_count_step },
    Rewritten { address_value: 0x0011_ad00, name_value: "counter_performance", f: counter_performance },
    Rewritten { address_value: 0x0011_b0a8, name_value: "launch_loading", f: launch_loading },
    // 0x0011_b0d0 (`process_loading_in_wait`, the game's Sg_MainCheckMenu) stays translated: it opens the menus and only
    // hands control back when they close. In the native version, an F5 state taken inside a menu could not be resumed.
    Rewritten { address_value: 0x0011_60c0, name_value: "read_pad_and_setting_speed", f: read_pad_and_setting_speed },
];

/// `FUN_00116058` — reads the "single step requested" flag (signed byte of 0x0057f683).
///
/// - Arguments: none. Return v0 = byte read (0 or 1 in practice).
/// - Role: the information is produced by `read_pad_and_setting_speed`
///   (set to 1 when the debug speed drops below zero, reset to 0 each frame).
pub fn read_flag_step_unique(c: &mut Ctx) {
    let flag = c.lb(FLAG_STEP_UNIQUE);
    return_value_value(c, flag);
}

/// `FUN_00116068` — number of logic steps to execute during this frame.
///
/// - Arguments: none. Return v0 = number of steps (byte).
/// - Calculation: (forced value if forced mode is active, otherwise the debug
///   speed setting) OR the "single step" flag.
/// - With the setting at 0 and no flag, no step: the game is paused.
/// - Uncertainty: the result is a byte; it is written as is into v0.
///
/// While a cutscene is being skipped, the game takes many steps between two pictures that nobody sees. It asks again after
/// each step: the answer 1 stops there, on the very step that gives control back.
pub fn logical_of_count_step(c: &mut Ctx) {
    if ps2_rt::frame_pacing::PASS.load(std::sync::atomic::Ordering::Relaxed) {
        let goes_on = SCENE_GOES_ON.get().is_some_and(|f| f());
        let film = stop_film(c);
        let waiting = goes_on && wait_for_caption(c);
        if *SKIP_LOG { log_skip(c, goes_on, film); }
        // The script asked for a menu (g_SgMenuPendingId): the game only opens it between two pictures, before the steps.
        let menu = c.lw(0x0058_08b8) != u32::MAX;
        return return_value_value(c, if goes_on && !film && !menu && !waiting && !effect_needs_frame(c) { *SKIP_STEPS } else { 1 });
    }
    call(c, FN_READ_FLAG_STEP_UNIQUE);
    let unique_step = c.u32(V0);
    let step = if c.lb(FLAG_MODE_FORCE) != 0 {
        c.lb(FORCED_VALUE)
    } else {
        c.lb(SETTING_SPEED_DEBUG)
    };
    return_value_value(c, step | unique_step);
}

/// `FUN_0011ad00` — adds the T0 counter to the category `a0`, then resets T0 to zero.
///
/// - Argument: a0 = category (64-bit integer; -1 = no category).
/// - Effects, in the original order:
///   1. `total[0] += T0` (word 0x00580838 is incremented on each call);
///   2. if the category is not -1: `total[category] += T0`. For category
///      0 both words are the same: T0 is then counted twice
///      (original behaviour, kept);
///   3. T0 (0x10000800) is reset to zero.
/// - Return v0 = 0.
/// - Role in the game: performance measurement. Our RCNT counters do not count
///   (they read 0), so this measurement changes nothing in the course of play.
pub fn counter_performance(c: &mut Ctx) {
    let category = c.i64(A0);
    let cycles = c.lw(COUNTER_T0);

    let total = c.lw(TOTALS_PERFORMANCE).wrapping_add(cycles);
    c.ww(TOTALS_PERFORMANCE, total);

    if category != -1 {
        let address_value = TOTALS_PERFORMANCE.wrapping_add((category as u32) << 2);
        let total_value = c.lw(address_value).wrapping_add(cycles);
        c.ww(address_value, total_value);
    }

    c.ww(COUNTER_T0, 0);
    return_value_value(c, 0);
}

/// `FUN_0011b0a8` — records a loading request and marks the result "pending".
///
/// - Argument: a0 = identifier of the request (written to 0x005808b8).
/// - Effect: 0x005808bc = -1 (no result).
/// - Return: none. v0 = 0x00580000, residual value of the original (loading
///   the base address of the system state), reproduced for the bench.
/// - Called by `process_loading_in_wait` with 0 when the mask button
///   0x10 has just been pressed.
pub fn launch_loading(c: &mut Ctx) {
    let request_value = c.u32(A0);
    c.ww(REQUEST_LOADING, request_value);
    c.ww(RESULT_LOADING, u32::MAX);
    return_value_value(c, 0x0058_0000);
}

/// `FUN_0011b0d0` — handles a pending loading request, once per frame.
///
/// - Arguments: none. Return v0 = 1 if a loading has just finished
///   during this frame, 0 otherwise.
/// - Steps:
///   1. if a request is pending (0x005808b8 != -1): calls
///      `FUN_0021fe08(request)` (role: loading processing, unknown);
///      stores its result; if the result is 0, increments the frame
///      counter and the copy 0x005808b0 and returns 1; clears the request;
///   2. if the mask button 0x10 has just been pressed (rising edge),
///      calls `launch_loading(0)`.
/// - Uncertainty: the meaning of the result value 0 is assumed (success),
///   not verified in the game.
pub fn process_loading_in_wait(c: &mut Ctx) {
    let mut finish_value: u32 = 0;

    let request_value = c.lw(REQUEST_LOADING);
    if request_value != u32::MAX {
        let counter = c.lw(COUNTER_IMAGES);
        c.set32(A0, request_value);
        call(c, FN_LOADING_PASS);

        let result = c.u64(V0);
        c.ww(RESULT_LOADING, result as u32);
        if result == 0 {
            c.ww(COUNTER_LOADING, counter.wrapping_add(1));
            c.ww(COUNTER_IMAGES, counter.wrapping_add(1));
            finish_value = 1;
        }
        c.ww(REQUEST_LOADING, u32::MAX);
    }

    if c.lw(BUTTONS_FRONTS) & 0x10 != 0 {
        c.set64(A0, 0);
        call(c, FN_LAUNCH_LOADING);
    }

    return_value_value(c, finish_value);
}

/// `FUN_001160c0` — reads the controller, detects the button edges, and sets the
/// game's debug speed. Called once per frame, at the start of
/// `FUN_0011b2b8`.
///
/// - Arguments: none. Return: none; v0 reproduces the residual value of
///   the original (0 if debug is disabled, the value read if the lock
///   is active, otherwise the speed setting after update, or 1 if the setting
///   has just been reset to zero).
/// - Steps:
///   1. reads the button word (`FUN_002d28e8`) and four controller bytes
///      (`FUN_002d29b8`);
///   2. computes the rising edges (`(current ^ previous) & current`) and
///      stores the current word as previous;
///   3. calls `FUN_00119a10` (role: analog processing, unknown);
///   4. clears the "single step" flag and the flag 0x303904;
///   5. if the debug flag 0x005661f0 is zero, or if `FUN_00115ff0` returns
///      a non-zero value, stops;
///   6. forced mode: bit 0x1 held sets 0x0057f681 to 1;
///   7. debug speed (0x003038ec): +1 if 0x8 and 0x4 are held and 0x4
///      has just been pressed; otherwise -1 if 0x4 and 0x8 are held and
///      0x8 has just been pressed; 0x303904 = 1 if 0x4 is held without 0x8;
///   8. if the speed is negative: it goes back to 0 and the "single step"
///      flag 0x0057f683 is set to 1 (only one logic step will be executed).
/// - Uncertainty: the role of the bits (0x1, 0x4, 0x8, 0x10) is not named
///   (no information on the associated buttons in the code read).
pub fn read_pad_and_setting_speed(c: &mut Ctx) {
    // 1. Button word (FUN_002d28e8, arguments a0..a2 zero, a3 unused).
    c.set64(A0, 0);
    c.set64(A1, 0);
    c.set64(A2, 0);
    call(c, FN_READ_PAD_BUTTONS);
    c.ww(CURRENT_BUTTONS, c.u32(V0));

    // 2. Four controller bytes, index 0..3 (FUN_002d29b8, a3 = 0).
    for index in 0..4u32 {
        c.set64(A0, 0);
        c.set64(A1, 0);
        c.set64(A2, index as u64);
        c.set64(A3, 0);
        call(c, FN_READ_PAD_BYTE);
        c.wb(READS_PAD + index, c.u32(V0) as u8);
    }

    // 3. Rising edges: bits that go from 0 to 1 compared with the previous frame.
    let current = c.lw(CURRENT_BUTTONS);
    let previous = c.lw(PREVIOUS_BUTTONS);
    c.ww(PREVIOUS_BUTTONS, current);
    c.ww(BUTTONS_FRONTS, (current ^ previous) & current);

    // Analog processing (arguments not read by the called function).
    c.set32(A0, 0x0030_0000);
    c.set32(A1, current);
    c.set32(A2, 0x0030_0000);
    call(c, FN_PAD_ANALOG);

    // 4. Reset of the frame flags.
    c.wb(FLAG_STEP_UNIQUE, 0);
    c.ww(FLAG_303904, 0);

    // 5. Guards: debug disabled or lock active.
    let debug = c.lb(DEBUG_FLAG);
    c.set32(V0, debug);
    if debug == 0 {
        return_value(c);
        return;
    }
    call(c, FN_LOCK_DEBUG);
    if c.u64(V0) != 0 {
        return_value(c);
        return;
    }

    // 6. Force mode: bit 0x1 kept.
    let held = c.lw(CURRENT_BUTTONS);
    let fronts = c.lw(BUTTONS_FRONTS);
    c.wb(FLAG_MODE_FORCE, if held & 0x1 != 0 { 1 } else { 0 });

    // 7. Debug speed setting.
    if held & 0x8 != 0 && held & 0x4 != 0 && fronts & 0x4 != 0 {
        c.wb(SETTING_SPEED_DEBUG, c.rb(SETTING_SPEED_DEBUG).wrapping_add(1));
    }
    if held & 0x4 != 0 {
        if held & 0x8 == 0 {
            c.ww(FLAG_303904, 1);
        } else if fronts & 0x8 != 0 {
            c.wb(SETTING_SPEED_DEBUG, c.rb(SETTING_SPEED_DEBUG).wrapping_sub(1));
        }
    }

    // 8. Negative speed: reset to zero and request for a single step.
    let speed = c.lb(SETTING_SPEED_DEBUG);
    if (speed as i32) < 0 {
        c.wb(SETTING_SPEED_DEBUG, 0);
        c.wb(FLAG_STEP_UNIQUE, 1);
        c.set32(V0, 1);
    } else {
        c.set32(V0, speed);
    }
    return_value(c);
}

// --- One complete frame (NOT ACTIVE: to be validated in the game) -----------------------

/// Frame state addresses (0x0058xxxx), roles largely unknown.
/// The names only give the address; they will be renamed after validation.
const FLAG_2081_MODE_RENDERING: u32 = 0x0058_0821;
const FLAG_2083_IMAGE: u32 = 0x0058_0823;
const FLAG_2084_COPY_2083: u32 = 0x0058_0824;
const FLAG_2085: u32 = 0x0058_0825;
const FLAG_2087: u32 = 0x0058_0827;
const FLAG_2088: u32 = 0x0058_0828;
const FLAG_2089: u32 = 0x0058_0829;
const FLAG_2090: u32 = 0x0058_082a;
const FLAG_2092: u32 = 0x0058_082c;
const INDEX_2093_LAST_PASSAGE: u32 = 0x0058_082d;
const FLAG_2094: u32 = 0x0058_082e;
const FLAG_2095: u32 = 0x0058_082f;
const FLAG_2096: u32 = 0x0058_0830;
const FLAG_2097: u32 = 0x0058_0831;
const FLAG_2098: u32 = 0x0058_0832;
/// Frame counter (read as argument of `FUN_0011a5d0`, incremented at the end of the frame).
const COUNTER_IMAGE_307F2C: u32 = 0x0030_7f2c;
/// State object passed to `FUN_002f8660`, `FUN_002db640`... (s0 = 0x005804f0).
const OBJECT_5804F0: u32 = 0x0058_04f0;

/// Addresses of the functions called by the frame loop.
const FN_STEP_COUNT: u32 = 0x0011_6068;
const FN_COUNTER_PERF: u32 = 0x0011_ad00;

/// Counts the category `category` in the performance counters.
#[allow(dead_code)]
fn count_item(c: &mut Ctx, category: u64) {
    c.set64(A0, category);
    call(c, FN_COUNTER_PERF);
}

/// `FUN_0011b2b8` — one complete frame of the game.
///
/// - Arguments: none. Return: none. v0: residual value of the last
///   function called (reproduced by `image_end`).
/// - Order (disassembly):
///   1. `read_pad_and_setting_speed` then `process_loading_in_wait`;
///      if a loading has just finished, jump directly to the end of the frame;
///   2. logic and camera (`logical_step_and_camera`), loop over
///      `logical_of_count_step`;
///   3. large render block (`grand_block`), two passes, then an extra pass
///      if the flag 0x580830 is active;
///   4. end of render (`rendering_end`);
///   5. end of frame (`image_end`): frame counter, action on the object 0x5804f0.
/// - Stack: 304 bytes; buffers at sp+0 and sp+64 (64 bytes each) and
///   vector (10.0, 10.0, 10.0) at sp+128.
/// - Uncertainties: role of the called functions and of the flags 0x580821..0x580832
///   unknown; the structure of the loops and the delay-slot branches were re-read
///   in the disassembly, but nothing has been executed.
#[allow(dead_code)]
// NOT ACTIVE: to be validated in the game. Not added to TABLE.
pub fn image_complete(c: &mut Ctx) {
    let sp_input = c.u32(SP);
    let sp = sp_input.wrapping_sub(304);
    c.set32(SP, sp);
    c.fpr[0] = 0x4120_0000;
    for offset in [128u32, 132, 136] {
        c.ww(sp + offset, 0x4120_0000);
    }

    // 1. Controller, speed setting, pending loading.
    call(c, 0x0011_60c0);
    call(c, 0x0011_b0d0);
    if c.u64(V0) == 0 {
        call(c, 0x0011_b170);
        call(c, 0x0011_ac78);
        call(c, 0x0010_91c8);

        // 2. Logic and camera; returns true if the large render block must run.
        if logical_step_and_camera(c) {
            grand_block(c, sp);
        }
        // 4. End of render (leaves at once if the flag 0x580823 is active).
        rendering_end(c);
    }

    // 5. End of frame.
    image_end(c);
    c.set32(SP, sp_input);
    return_value(c);
}

/// Logic and camera of the frame: `logical_of_count_step` steps, then the
/// camera and the counters. Returns `true` if the large render block must
/// run (flag 0x580823 zero, after a possible call to `FUN_00119260`).
#[allow(dead_code)]
fn logical_step_and_camera(c: &mut Ctx) -> bool {
    // Loop: `for (i = 0; i < logical_of_count_step(); i++)`.
    let mut i: i64 = 0;
    loop {
        call(c, FN_STEP_COUNT);
        if i >= c.i64(V0) {
            break;
        }
        // Game logic (one step).
        call(c, 0x0011_64f8);
        call(c, 0x001c_8c80);
        call(c, 0x0012_4ea0);
        call(c, 0x0020_a998);
        count_item(c, 5);
        if c.lb(FLAG_2083_IMAGE) == 0 {
            call(c, 0x0029_3570);
            c.set64(A0, 0);
            call(c, 0x001c_d5e8);
            count_item(c, 11);
        }
        call(c, 0x001a_5a10);
        if c.lb(FLAG_2083_IMAGE) == 0 {
            call(c, 0x0019_bb40);
            count_item(c, 5);
        }
        if c.lb(FLAG_2087) != 0 {
            c.set64(A0, 2);
            call(c, 0x0010_9600);
        }
        count_item(c, 2);
        i += 1;
        // Camera (smoothing, see FUN_00119d00).
        call(c, 0x0011_9d00);
    }

    // After the loop: if no step was executed this turn, fallback camera and logic.
    call(c, FN_STEP_COUNT);
    if c.u64(V0) == 0 {
        c.set64(A0, 0);
        call(c, 0x001c_d5e8);
        if c.lb(FLAG_2088) != 0 {
            call(c, 0x0011_9d00);
            call(c, 0x001a_5a10);
        }
    }
    count_item(c, 5);
    if c.lb(FLAG_2087) != 0 {
        call(c, 0x0010_ab48);
        count_item(c, 2);
    }
    if c.lb(FLAG_2089) != 0 && c.lb(FLAG_2097) != 0 {
        call(c, 0x0017_30c0);
        count_item(c, 4);
    }
    // Copy of the flag 0x580823 into 0x580824, then call of FUN_00157968.
    let copy = c.rb(FLAG_2083_IMAGE);
    c.wb(FLAG_2084_COPY_2083, copy);
    call(c, 0x0015_7968);
    count_item(c, 7);
    let counter = c.lw(COUNTER_IMAGE_307F2C);
    c.set32(A0, counter);
    call(c, 0x0011_a5d0);

    // The large render block runs if the flag 0x580823 is zero;
    // otherwise we call FUN_00119260 and test again.
    if c.lb(FLAG_2083_IMAGE) == 0 {
        true
    } else {
        call(c, 0x0011_9260);
        c.lb(FLAG_2083_IMAGE) == 0
    }
}

/// Large render block: two passes (`pass` = 0 then 1). Each pass walks
/// the indices given by `FUN_001aa3b8` (index < 0: next; = 0: drawing).
/// Then: end of the passes, then an extra pass if 0x580830 is active.
#[allow(dead_code)]
fn grand_block(c: &mut Ctx, sp: u32) {
    call(c, 0x0011_9048);
    call(c, 0x0019_bb80);
    call(c, 0x0010_df20);
    call(c, 0x0011_9690);

    let mut pass: i64 = 0;
    let mut index_value: i64 = 0;
    loop {
        let pass_next = pass + 1;
        loop {
            c.set64(A0, index_value as u64);
            call(c, 0x001a_a3b8);
            let v = c.i64(V0);
            if v > 0 {
                break;
            }
            if v < 0 {
                index_value += 1;
                continue;
            }

            // v == 0: `FUN_001aa970(0, 0, 0, 0)` decides whether this index is drawn.
            c.set64(A0, 0);
            c.set64(A1, 0);
            c.set64(A2, 0);
            c.set64(A3, 0);
            c.set64(T0, 0);
            call(c, 0x001a_a970);
            let r = c.u64(V0);
            // Pass 0: skip if r == 0. Pass 1: skip if r == 1.
            let skip_value = (r == 0 && pass == 0) || (r == 1 && pass != 0);
            if !skip_value {
                if r == 0 {
                    c.wb(INDEX_2093_LAST_PASSAGE, index_value as u8);
                }
                draw_camera(c, sp, index_value);
            }
            index_value += 1;
        }
        pass = pass_next;
        if pass_next >= 2 {
            break;
        }
        index_value = 0;
    }

    // End of the passes: index of the last pass.
    let last_data = c.lb(INDEX_2093_LAST_PASSAGE);
    c.set32(A0, last_data);
    call(c, 0x001a_a3b8);
    c.set32(A0, last_data);
    call(c, 0x0011_9370);
    call(c, 0x0010_e2d0);
    call(c, 0x0010_e308);
    call(c, 0x0010_e338);
    count_item(c, 8);

    if c.lb(FLAG_2096) != 0 && c.lb(FLAG_2084_COPY_2083) == 0 && c.lb(FLAG_2085) == 0 {
        pass_extra(c);
    }
}

/// Drawing of a camera (index `index_value`): choice of the render mode, assembly of the
/// buffers (sp+0, sp+64, vector sp+128), then render calls according to the flags.
#[allow(dead_code)]
fn draw_camera(c: &mut Ctx, sp: u32, index_value: i64) {
    let buffer_value = sp + 64; // s1 / s0 of the original
    let vector = sp + 128;

    // Render mode (flag 0x580821).
    if c.lb(FLAG_2081_MODE_RENDERING) == 0 {
        c.set32(A0, buffer_value);
        call(c, 0x001a_9ee0);
        c.set32(A0, sp);
        call(c, 0x001a_aca0);
        c.set32(A0, buffer_value);
        c.set32(A1, sp);
        call(c, 0x0029_3160);
    } else {
        c.set32(A0, buffer_value);
        c.set32(A1, sp);
        call(c, 0x0029_3158);
    }

    // Assembly of the buffers.
    c.set32(A0, vector);
    call(c, 0x0017_3420);
    c.set32(A0, sp);
    call(c, 0x0017_32f8);
    c.set32(A0, buffer_value);
    call(c, 0x0017_3370);
    c.set32(A0, sp);
    call(c, 0x0010_6380);
    c.set32(A0, buffer_value);
    call(c, 0x0010_63d0);
    c.set64(A0, index_value as u64);
    call(c, 0x0011_9370);
    count_item(c, 3);
    call(c, 0x0011_8ee0);

    if c.lb(FLAG_2089) != 0 && c.lb(FLAG_2097) != 0 {
        call(c, 0x0011_8de0);
        call(c, 0x0017_3250);
        count_item(c, 4);
    }

    // Conditional renders, according to the flag 0x58082e.
    if c.lb(FLAG_2094) == 0 {
        if c.lb(FLAG_2090) != 0 && c.lb(FLAG_2098) != 0 {
            call(c, 0x0011_8e70);
            call(c, 0x0010_ca88);
            count_item(c, 2);
        }
        if c.lb(FLAG_2089) != 0 && c.lb(FLAG_2097) != 0 {
            call(c, 0x0011_8de0);
            call(c, 0x0017_3278);
            count_item(c, 4);
        }
    } else {
        if c.lb(FLAG_2089) != 0 && c.lb(FLAG_2097) != 0 {
            call(c, 0x0017_3278);
            count_item(c, 4);
        }
        if c.lb(FLAG_2090) != 0 && c.lb(FLAG_2098) != 0 {
            call(c, 0x0011_8e70);
            call(c, 0x0010_ca88);
            count_item(c, 2);
        }
    }
}

/// Extra pass (flag 0x580830): as long as the number of logic steps
/// allows, render one extra camera (`FUN_002935d0`...).
#[allow(dead_code)]
fn pass_extra(c: &mut Ctx) {
    let mut i: i64 = 0;
    loop {
        call(c, FN_STEP_COUNT);
        let n = c.i64(V0);
        if n == 0 {
            if i > 0 {
                break;
            }
        } else if n <= i {
            break;
        }

        call(c, 0x0029_35d0);
        count_item(c, 11);
        if i == 0 {
            call(c, 0x001a_df30);
            call(c, 0x0012_4fc8);
            count_item(c, 3);
            if c.lb(FLAG_2089) != 0 && c.lb(FLAG_2097) != 0 {
                call(c, 0x0019_bb60);
                call(c, 0x0010_eb38);
                if c.u64(V0) != 0 {
                    c.set64(A0, 0);
                    call(c, 0x0010_c798);
                }
                count_item(c, 4);
            }
        }
        call(c, 0x002b_21e8);
        if c.lb(FLAG_2095) != 0 {
            call(c, 0x0017_3288);
        }
        c.set64(A0, 1);
        i += 1;
        call(c, 0x001c_d5e8);
        call(c, 0x0029_3168);
        count_item(c, 11);
        call(c, 0x0010_e338);
        count_item(c, 8);
        call(c, 0x002b_2810);
        count_item(c, 12);
    }
}

/// End of render (0x11b824 to 0x11b8fc). Does nothing more if the flag 0x580823 is active.
#[allow(dead_code)]
fn rendering_end(c: &mut Ctx) {
    call(c, 0x0010_e338);
    count_item(c, 8);
    call(c, 0x0015_8410);
    count_item(c, 7);
    call(c, 0x0011_8470);
    call(c, 0x0011_8bc0);
    if c.lb(FLAG_2083_IMAGE) != 0 {
        return;
    }
    if c.lb(FLAG_2089) != 0 && c.lb(FLAG_2097) != 0 {
        call(c, 0x0017_3108);
    }
    call(c, 0x0012_5010);
    if c.lb(FLAG_2092) != 0 {
        call(c, 0x0020_aa48);
    }
    call(c, 0x0012_5008);
    count_item(c, 3);
    if c.lb(FLAG_2096) != 0 && c.lb(DEBUG_FLAG) != 0 {
        call(c, 0x002b_4340);
    }
    count_item(c, 11);
    call(c, 0x0011_b218);
    count_item(c, 1);
    call(c, 0x0029_3740);
    count_item(c, 11);
}

/// End of frame (0x11b904 to 0x11b9d0): end calls, increment of the frame
/// counter 0x307f2c and calls on the object 0x005804f0. The object flag and the
/// returns are not interpreted.
#[allow(dead_code)]
fn image_end(c: &mut Ctx) {
    c.set64(A0, 0);
    call(c, 0x002f_8660);
    c.set64(A0, 0);
    c.set64(A1, 0);
    call(c, 0x002d_a610);
    c.set64(A0, 1);
    call(c, 0x0011_1878);
    call(c, 0x0010_33a0);
    count_item(c, 3);
    call(c, 0x0011_abc8);
    c.set64(A0, 2);
    call(c, 0x002d_3ff0);

    // Increments the frame counter, then calls on the object 0x5804f0.
    c.set64(A0, OBJECT_5804F0 as u64);
    let counter = c.lw(COUNTER_IMAGE_307F2C).wrapping_add(1);
    c.ww(COUNTER_IMAGE_307F2C, counter);
    c.set32(A1, counter);
    call(c, 0x002d_b640);

    c.set64(A0, 0);
    c.set64(A1, 1);
    c.set64(A2, 128);
    call(c, 0x0011_fd18);

    // mult a0, 40: result in LO (not read afterwards by this function).
    let parity = (c.lw(COUNTER_IMAGE_307F2C) & 1) as u64;
    c.lo = (parity * 40) as u128;
    c.hi = 0;
    c.set32(A0, 0x0030_0000u32.wrapping_add(OBJECT_5804F0));
    call(c, 0x0011_fc58);

    call(c, 0x0015_77f8);
    if c.u64(V0) != 0 {
        call(c, 0x0020_d058);
    }
}
