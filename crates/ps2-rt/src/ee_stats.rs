//! EE runtime counters (`FFX_EE_STATS=1`): executed basic blocks and
//! executed MIPS instructions, to settle perf12 H1 (EE recompilation
//! quality: short blocks / spills reported by SubQ, threshold
//! `instr/block_value < 15`).
//!
//! perf14 partition (decision `ds/debats/perf_ee_ordre/decision.md`, 1-day
//! metrology step): the same counters are tagged by category:
//! `CAT_RECOMP` (game code: `tick_front` of the recompiled `FUN_*` fns_* and
//! `tick` of readable code), `CAT_FRONT` (GIF/native front run inline in the
//! EE thread), `CAT_DISPATCH` (resolution of `ffx-dispatch::call`: table
//! lookup, index cache, readable/recompiled choice), plus the host time
//! settled between two ticks per category (`NS_CAT_*`), the front sites of
//! this crate (`frontend::live_feed`, VU1 `hle::kernel`, self-timestamped),
//! the number of dispatch segments (`Ctx::calls`) and the EE->GS wait already
//! measured by `mtgs` (syncs/barriers of the GS thread, read as they are; no
//! new timing at this point). The GIF front outside this crate
//! (`NatifFull::packet`/`Player::live_feed_lot` of ps2-gs-front, which does
//! not depend on ps2-rt) has its own counter and its `FRONT_STATS` line
//! (see `gpu/ps2-gs-front/src/diag.rs`); the integration script adds both
//! families together and documents it.
//! Residual biases of the partition: see the "Bias" section below and the
//! perf14 report.
//!
//! perf17 dispatch counters (same variable, ADDITIVE fields at the end of the
//! `EE_STATS` line, perf13/perf14 parsing unchanged): loop turns of the
//! resolution in `ffx-dispatch::call` and exits classified per turn
//! (`jal_dyn`, `tails_dyn`, `rentrees`, `retours_ra`, `autres_trans`,
//! `fins_sans_saut`); sum of the six classes = turns (one exit per turn).
//! Purpose: replace the perf16 extrapolation (34 939 static sites, estimated
//! 11-22k jal/frame) by the real number of `jal` executed per frame (revision
//! threshold of the superblock NO-GO: 50 000 jal/frame). Chosen site: `call`
//! sees the executed `pc`, the exit `jump`, the `ra` after the body and the
//! FUNCS range of the executed function; `tick_front` (boundaries inside the
//! arms, no exit target) cannot classify an exit. Class details and biases
//! (the `tick_front` guard inseparable from `jr ra`, recursive tails,
//! readable/overlay exits without range): see `class_output_turn` below and
//! the working notes.
//!
//! Role: count, without modifying the generated code (`fns_*` are not part of
//! the delivery), at the same points where the `steps_left` budget is already
//! debited: `Ctx::tick_front` for recompiled code (n = blocks traversed since
//! the previous front, emitted by `ps2-emit`) and `Ctx::tick` for readable code
//! (1 block per call). The instruction count of a block does not exist at
//! runtime: it is decoded from RAM (`block_length`, crate `r5900` — same
//! splitting as `ps2-emit::split_blocks`: end at the first control flow + delay
//! slot, or at the `Trap`).
//!
//! Inputs: `FFX_EE_STATS` (present and != "0" -> active; read once by
//! `init()`, called from `Ctx::new`, like `prof::init`).
//! Outputs: atomic counters `BLOCKS_EXECUTES` / `INSTRUCTIONS_MIPS`, line
//! `EE_STATS blocks=.. instr_mips=.. ratio=..` printed every 600 vblanks since the first.
//!
//! Default (variable absent): `active_value()` is false; the counting points only do
//! an atomic boolean test at the fronts — no counter, no functional effect.
//!
//! Partition: mechanism and residual biases (perf14).
//! - Blocks/instructions: only the EE has MIPS blocks; the native front and the
//!   dispatch execute none by construction. Their share in blocks is therefore
//!   0, and it is the HOST TIME (`NS_CAT_*`, front sites) that measures them;
//!   comparing % of front/dispatch blocks with % of time would be a nonsense
//!   (this is the trap flagged by the perf_ee_ordre debate).
//! - Time per category: the interval between two `tick`/`tick_front` is settled
//!   into the category carried by the `Ctx` (`ee_stats_category`), with a
//!   forced settlement at each tag switch (`pose_category`, called by the
//!   dispatch around its resolution and by the inline front sites). The interval
//!   after the last tick of a slice (end of function without front, return to
//!   the dispatch) falls into the category of the arrival tick: the time between
//!   slices (in `FFX_RENDER_THREAD=0`, the synchronous `frame()` front between two
//!   slices) is thus charged to the current category at arrival; it is also
//!   counted at the front sites themselves, hence a possible double count,
//!   bounded and documented instead of being corrected by a global timing that
//!   is impossible from this crate.
//! - `CAT_FRONT` by tag only sees the front sites of ps2-rt traversed with a
//!   `&mut Ctx` (in practice `gs_feed` directly when MTGS is off); the bulk of
//!   the front (`NatifFull::packet`) is timed in ps2-gs-front (`FRONT_STATS`
//!   line), on the EE thread only with `FFX_RENDER_THREAD=0` (perf13/perf14 recipe),
//!   on `ffx-rendering` otherwise.
//! - Wait: existing mtgs counters (barriers/syncs), active even without
//!   `FFX_EE_STATS`; if `FFX_MTGS=0`, there is no EE->GS queue and the wait read
//!   is 0 by construction. It does not cover the wait of the `ffx-rendering` thread
//!   (bounded queue `FFX_RENDER_THREAD=1`, outside this crate).
//!
//! Known biases (diagnostic counting, not an exact measure):
//! - tail blocks: the blocks traversed after the last front of a function before
//!   its exit are never loaded at `tick_front` (local `__nb` lost at exit,
//!   `ps2-emit` lib.rs:439-465); blocks AND instructions are lost together, the
//!   ratio is little affected;
//! - block ending on a target boundary without flow control: `block_length`
//!   overflows into the next block (bounded over-count);
//! - "likely" branch not taken: the delay slot is counted but not executed
//!   (+1 per concerned block, rare);
//! - `n > 1` with backward jump (loop): the intermediate blocks are estimated at
//!   `INSTR_PER_BLOCK_DEFAULT` each (static average measured: 4.78 instr/block on
//!   the arms of `fns_00`, perf13 task).

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::OnceLock;
use std::time::Instant;

/// Variable present and != "0": counters armed.
static ACTIVE: AtomicBool = AtomicBool::new(false);
/// Single initialization guard (tests may force `ACTIVE` afterwards).
static INIT_DONE: AtomicBool = AtomicBool::new(false);

/// Basic blocks loaded since the start of the run (atomic: the EE thread is
/// unique, but `Ctx` may be read by the probes of other threads).
pub static BLOCKS_EXECUTES: AtomicU64 = AtomicU64::new(0);
/// MIPS instructions of the loaded blocks (decoded, see the module header).
pub static INSTRUCTIONS_MIPS: AtomicU64 = AtomicU64::new(0);
/// VBlank counter at the first observation (0 = not seen yet): used as the
/// reference for the print rhythm (every 600 vblanks).
static FIRST_VBLANK: AtomicU64 = AtomicU64::new(0);

/// Origin of the monotonic clock for time deltas (once per process).
static ORIGIN_TIME: OnceLock<Instant> = OnceLock::new();

/// Monotonic clock of the crate in nanoseconds since the first call.
/// Role: provide the settled deltas to the ticks/switches (no `SystemTime`,
/// insensitive to the system clock settings). Cost: one `clock_gettime`.
pub fn now_ns() -> u64 {
    ORIGIN_TIME.get_or_init(Instant::now).elapsed().as_nanos() as u64
}

// ---- perf14 partition: categories (recompiled / GIF front / dispatch) ----

/// "Game code" category: bodies of the recompiled `FUN_*` (`tick_front`,
/// fns_*) and of the substituted readable functions (`tick`): same EE nature,
/// the readable code replaces the recompiled one at the exact address (dispatch).
pub const CAT_RECOMP: u32 = 0;
/// "GIF/native front inline" category: packet-to-drawing translation work
/// executed in the EE thread (sites of this crate tagged explicitly;
/// `NatifFull::packet` is timed in ps2-gs-front).
pub const CAT_FRONT: u32 = 1;
/// "Dispatch" category: resolution of `ffx-dispatch::call` outside a function
/// body (index cache, FUNCS/overlay tables, readable choice).
pub const CAT_DISPATCH: u32 = 2;
/// Number of categories (dimension of the counter arrays).
pub const CATEGORIES_COUNT: usize = 3;

/// Blocks loaded per category (same rate as `BLOCKS_EXECUTES` in total).
pub static BLOCKS_CAT: [AtomicU64; CATEGORIES_COUNT] =
    [const { AtomicU64::new(0) }; CATEGORIES_COUNT];
/// MIPS instructions decoded per category (total = `INSTRUCTIONS_MIPS`).
pub static INSTR_CAT: [AtomicU64; CATEGORIES_COUNT] =
    [const { AtomicU64::new(0) }; CATEGORIES_COUNT];
/// Host time (ns) settled between ticks/switches per category, EE thread.
/// Sum of the three = time elapsed between the first and the last settled tick
/// (time outside the EE slices falls into the arrival category — bias
/// documented at the top of the module).
pub static NS_CAT: [AtomicU64; CATEGORIES_COUNT] =
    [const { AtomicU64::new(0) }; CATEGORIES_COUNT];

/// Time of the front sites of THIS crate, outside any `Ctx` (free functions
/// with no possible tag): copy/enqueue `frontend::live_feed` (called by
/// `Gs::feed`, so mostly on the MTGS GS worker thread) and the VU1 HLE engine
/// `vu1p::hle::kernel` (GS worker thread when MTVU is active, EE thread otherwise).
/// These two counters are FRONT time but not necessarily EE-thread time: they
/// are printed separately, never added to the EE-thread `NS_CAT[CAT_FRONT]`
/// (risk of double count / thread mismatch).
pub static SITES_LIVEFEED_NS: AtomicU64 = AtomicU64::new(0);
pub static SITES_VU1_NS: AtomicU64 = AtomicU64::new(0);

/// Last number of dispatch segments seen (`Ctx::calls`, cumulated since process
/// start): dispatch volume, to convert into segments per frame with
/// `vbl_elapsed` (the dispatch time is `NS_CAT[CAT_DISPATCH]`).
static SEGMENTS_DISPATCH: AtomicU64 = AtomicU64::new(0);

// ---- perf17 dispatch counters (turns + classified exits) ----

/// Turns of the `ffx-dispatch::call` resolution loop (nested invocations
/// included): one increment per iteration that resolved a body.
/// Matches `segments` (`Ctx::calls`) except for the `unimplemented_call` double
/// count (lib.rs:6183); printed as `tours_dispatch` for the cross-check.
pub static TURNS_DISPATCH: AtomicU64 = AtomicU64::new(0);
/// Dynamic `jal` exits: recompiled body exiting with `ra` = resume address in its
/// own range and target out of range (or its entry, recursive call) —
/// generated form `set32(31, RET) ; jump=Some(CIBLE)`.
pub static JAL_DYNAMIC: AtomicU64 = AtomicU64::new(0);
/// Tail exits: `ra` out of range of the executed function, target out of range
/// and != `ra` (const tail, `jr reg`, dynamic default arm).
pub static TAILS_DYNAMIC: AtomicU64 = AtomicU64::new(0);
/// Re-entries in the middle of the executed function (`next` in its range, not
/// its entry): internal jumps passed through the dispatch instead of a local `pc=`.
pub static REENTRIES_MIDDLE: AtomicU64 = AtomicU64::new(0);
/// Exits with `next == ra`: real `jr ra` AND `tick_front` guard exhausted
/// (`jump = Some(u32(31))` in both generated forms, indistinguishable from the
/// dispatch) — inflates this class, does not touch jal/tails.
pub static RETURNS_RA: AtomicU64 = AtomicU64::new(0);
/// Transitions not classifiable without a function range: readable/overlay exits
/// (`next != ra`, nested readable jal counts in the internal turns of the nested
/// invocation) and impossible resolutions of the dispatch itself.
pub static OTHERS_TRANSITIONS: AtomicU64 = AtomicU64::new(0);
/// Turn ends without continuation (`jump` zero or absent): return to the calling
/// Rust code (invoke, handler, end of thread slice).
pub static ENDS_WITHOUT_JUMP: AtomicU64 = AtomicU64::new(0);

/// Exit class of a dispatch turn (see `class_output_turn`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClassOutputTurn {
    /// Dynamic `jal` (recompiled).
    Jal,
    /// Tail jump / external transfer without `ra` being set by the body.
    Tail,
    /// Re-entry in the middle of the same recompiled function.
    ReentryMiddle,
    /// `next == ra` (`jr ra` or `tick_front` budget guard).
    ReturnValueRa,
    /// Without known range (readable/overlay) or impossible resolution.
    OtherTransition,
    /// No continuation (return to Rust).
    EndWithoutJump,
}

/// Classifies the exit of a dispatch turn from what the dispatch sees.
/// Role: dynamic equivalent of the static perf16 classifier (jal = setting of
/// `ra` in the block with resume inside its own range), on the state after the
/// body. Inputs: range `[function_start, function_end)` of the executed function
/// (0,0 = unknown: readable/overlay), `ra_after_body` (r31 read after the body)
/// and `next_value` (`c.jump` after the body, before `take` by the dispatch).
/// Outputs: class of the transition (see each variant; sum of classes
/// = turns, one exit per turn). Origin: generated forms fns_* (jal =
/// `set32(31,RET)` in range + `jump=Some(target_value)`; tail = `jump` without setting
/// 31; `jr ra`/guard = `jump=Some(u32(31))`).
/// Accepted biases: recursive tail (ra inherited in its own range) classified Jal
/// (same limit as perf16); budget guard classified RetourRa; `jr reg` and
/// default arms classified Tail.
pub fn class_output_turn(
    function_start: u32,
    function_end: u32,
    ra_after_body: u32,
    next_value: Option<u32>,
) -> ClassOutputTurn {
    let Some(target_value) = next_value.filter(|&n| n != 0) else {
        return ClassOutputTurn::EndWithoutJump;
    };
    if ra_after_body != 0 && target_value == ra_after_body {
        return ClassOutputTurn::ReturnValueRa;
    }
    if function_start < function_end {
        let ra_in_function = function_start <= ra_after_body && ra_after_body < function_end;
        let target_in_function = function_start <= target_value && target_value < function_end;
        if ra_in_function && (!target_in_function || target_value == function_start) {
            return ClassOutputTurn::Jal;
        }
        if target_in_function {
            return ClassOutputTurn::ReentryMiddle;
        }
        return ClassOutputTurn::Tail;
    }
    ClassOutputTurn::OtherTransition
}

/// Counts one turn of the dispatch resolution loop (perf17).
/// Role: real turns/jal denominator. Called by `ffx-dispatch::call` under its own
/// `active_value()` test; re-tested here (same pattern as `pose_category`).
/// Without the variable: no effect.
#[inline(always)]
pub fn note_turn_dispatch() {
    if active_value() {
        TURNS_DISPATCH.fetch_add(1, Relaxed);
    }
}

/// Loads the exit class of a turn into its counter (perf17).
/// Role: single accumulation of the six classes (sum = `TURNS_DISPATCH`).
/// Inputs: class computed by `class_output_turn` (or forced to
/// `OtherTransition` by the dispatch on impossible resolution).
/// Without the variable: no effect.
#[inline(always)]
pub fn note_output_turn(class: ClassOutputTurn) {
    if !active_value() {
        return;
    }
    let counter = match class {
        ClassOutputTurn::Jal => &JAL_DYNAMIC,
        ClassOutputTurn::Tail => &TAILS_DYNAMIC,
        ClassOutputTurn::ReentryMiddle => &REENTRIES_MIDDLE,
        ClassOutputTurn::ReturnValueRa => &RETURNS_RA,
        ClassOutputTurn::OtherTransition => &OTHERS_TRANSITIONS,
        ClassOutputTurn::EndWithoutJump => &ENDS_WITHOUT_JUMP,
    };
    counter.fetch_add(1, Relaxed);
}

/// Bounds a category value read from a `Ctx` (defense: a wrong tag must never
/// index outside the array). Inputs: raw tag.
fn category_bounded(category: u32) -> usize {
    (category as usize).min(CATEGORIES_COUNT - 1)
}

/// Adds settled host time to a category.
/// Role: single accumulation point for the time deltas.
/// Inputs: category, duration in ns. Outputs: none.
#[inline(always)]
pub fn note_time(category: u32, ns_duration: u64) {
    if ns_duration > 0 {
        NS_CAT[category_bounded(category)].fetch_add(ns_duration, Relaxed);
    }
}

/// Settles the time elapsed since `last_data` into `category`, then restarts
/// from now. Role: charging of the intervals between ticks and at each tag
/// switch (the current tag only receives the time spent under this tag).
/// Inputs: previous timestamp and current category (fields of the `Ctx`).
/// Outputs: `last_data` updated. No counting effect if `last_data == 0` (first tick:
/// nothing to settle).
#[inline(always)]
pub fn balance_time(last_data: &mut u64, category: u32) {
    let now_value = now_ns();
    if *last_data != 0 && now_value > *last_data {
        note_time(category, now_value - *last_data);
    }
    *last_data = now_value;
}

/// Switches the category tag of the `Ctx`, settling first the time spent under
/// the old tag. Role: the switch sites (dispatch resolution, inline front sites)
/// call this instead of touching the time themselves. Inputs: `Ctx` fields (last
/// settled timestamp, current category) and the new category.
pub fn pose_category(last_data: &mut u64, category: &mut u32, new_data: u32) {
    if !active_value() {
        return;
    }
    balance_time(last_data, *category);
    *category = new_data.min(CATEGORIES_COUNT as u32 - 1);
}

/// EE->GS wait already measured by the GS thread (`mtgs`): syncs (catch-ups)
/// + VBlank barriers, in ns. Role: reuse the existing timing of the identified
/// wait point (`Mtgs::sync` / `barrier_impl`, `ps2-rt/src/mtgs.rs`) instead of
/// adding a second one. Outputs: (wait_ns, barriers_with_wait, syncs_with_wait,
/// messages_in_flight_at_barrier). With `FFX_MTGS=0` there is no queue and these
/// counters stay at 0 by construction.
pub fn wait_reading() -> (u64, u64, u64, u64) {
    (
        crate::mtgs::BARRIERS_NS.load(Relaxed) + crate::mtgs::SYNCS_NS.load(Relaxed),
        crate::mtgs::BARRIERS_WAIT.load(Relaxed),
        crate::mtgs::SYNCS_WAIT.load(Relaxed),
        crate::mtgs::BAR_TAKEOFF_MSGS.load(Relaxed),
    )
}

/// Length (in instructions) of a typical block when it cannot be deduced
/// (backward jump with invisible intermediate blocks, `pc` outside RAM).
/// Origin: perf13 measurement on the match arms of `ws/fns_00/src/f00.rs`
/// (3480 arms, average 4.78, median 3 — rounded to 5).
pub const INSTR_PER_BLOCK_DEFAULT: u64 = 5;
/// Block decoding ceiling (safeguard: a real block exceptionally has more than a
/// few dozen instructions; 1024 bounds a wrong `pc`).
const LENGTH_BLOCK_MAX: u64 = 1024;
/// Maximum distance (in instructions) accepted to assume a contiguous path of
/// intermediate blocks between two fronts.
const PORTÉE_MAX_INSTRUCTIONS: u64 = 2048;
/// Print rhythm of the `EE_STATS` line (vblanks between two lines).
const VBLANK_BETWEEN_LINES: u64 = 600;

/// Reads `FFX_EE_STATS` once (called by `Ctx::new`, like `prof::init`).
/// Role: arm the counters. Inputs: environment variable.
/// Outputs: none (effect on `ACTIVE`). Idempotent.
pub fn init() {
    if INIT_DONE.swap(true, Relaxed) {
        return;
    }
    let active_value = std::env::var("FFX_EE_STATS").map(|v| v != "0").unwrap_or(false);
    ACTIVE.store(active_value, Relaxed);
}

/// True if `FFX_EE_STATS` is armed (atomic boolean read).
/// Perf regression (13/12): without the `ee_stats` feature, this is a constant
/// `false` — no test or counter in the hot paths (dispatch::call, tick,
/// tick_front), behavior identical to the code before perf13.
#[cfg(feature = "ee_stats")]
#[inline(always)]
pub fn active_value() -> bool {
    ACTIVE.load(Relaxed)
}

/// Without the `ee_stats` feature: constant, the branches are eliminated.
#[cfg(not(feature = "ee_stats"))]
#[inline(always)]
pub const fn active_value() -> bool {
    false
}

/// Adds `blocks_count` blocks and `instructions_count` instructions to the counters,
/// in the category `category` as well as in the total.
/// Role: single accumulation point (called at the fronts only, so in bursts of `n`,
/// never per instruction). Inputs: deltas already computed by the caller and the
/// tag carried by the `Ctx`. Outputs: none.
#[inline(always)]
pub fn note(blocks_count: u64, instructions_count: u64, category: u32) {
    BLOCKS_EXECUTES.fetch_add(blocks_count, Relaxed);
    INSTRUCTIONS_MIPS.fetch_add(instructions_count, Relaxed);
    let i = category_bounded(category);
    BLOCKS_CAT[i].fetch_add(blocks_count, Relaxed);
    INSTR_CAT[i].fetch_add(instructions_count, Relaxed);
}

/// Current reading of the two counters: (blocks, MIPS instructions).
pub fn reading() -> (u64, u64) {
    (
        BLOCKS_EXECUTES.load(Relaxed),
        INSTRUCTIONS_MIPS.load(Relaxed),
    )
}

/// Prints the summary line `EE_STATS blocks=.. instr_mips=.. ratio=..` (ratio =
/// instructions per block, the quantity of the SubQ/perf12 criterion), extended
/// in perf14: blocks/instructions per category (recomp/front/dispatch), host time
/// settled per category (`ns_*`, EE thread), dispatch segments, EE->GS wait from
/// mtgs, front sites of this crate and vblanks elapsed since the first observation
/// (denominator of the ms/frame).
/// The first three fields are unchanged (perf13 parsing compatible).
/// No effect if the counter is inactive (the caller may call it without a test).
/// Inputs: current vblank counter of the `Ctx`.
pub fn show_value(vbl: u64) {
    if !active_value() {
        return;
    }
    let (blocks, instructions) = reading();
    let ratio = if blocks > 0 {
        instructions as f64 / blocks as f64
    } else {
        0.0
    };
    let cat = |t: &[AtomicU64; CATEGORIES_COUNT], i: usize| t[i].load(Relaxed);
    let first_value = FIRST_VBLANK.load(Relaxed);
    let vbl_elapsed = if first_value > 0 { vbl.saturating_sub(first_value) } else { 0 };
    let (wait_ns, barriers_wait, syncs_wait, en_vol) = wait_reading();
    eprintln!(
        "EE_STATS blocks={blocks} instr_mips={instructions} ratio={ratio:.3} \
         blocks_recomp={} blocks_front={} blocks_dispatch={} \
         instr_recomp={} instr_front={} instr_dispatch={} \
         ns_recomp={} ns_front={} ns_dispatch={} \
         segments={} wait_ns={wait_ns} barriers_wait={barriers_wait} \
         syncs_wait={syncs_wait} en_vol_msgs={en_vol} \
         sites_livefeed_ns={} sites_vu1_ns={} vbl={vbl} vbl_elapsed={vbl_elapsed} \
         turns_dispatch={} jal_dyn={} tails_dyn={} reentries={} returns_ra={} \
         others_trans={} ends_without_jump={}",
        cat(&BLOCKS_CAT, CAT_RECOMP as usize),
        cat(&BLOCKS_CAT, CAT_FRONT as usize),
        cat(&BLOCKS_CAT, CAT_DISPATCH as usize),
        cat(&INSTR_CAT, CAT_RECOMP as usize),
        cat(&INSTR_CAT, CAT_FRONT as usize),
        cat(&INSTR_CAT, CAT_DISPATCH as usize),
        cat(&NS_CAT, CAT_RECOMP as usize),
        cat(&NS_CAT, CAT_FRONT as usize),
        cat(&NS_CAT, CAT_DISPATCH as usize),
        SEGMENTS_DISPATCH.load(Relaxed),
        SITES_LIVEFEED_NS.load(Relaxed),
        SITES_VU1_NS.load(Relaxed),
        TURNS_DISPATCH.load(Relaxed),
        JAL_DYNAMIC.load(Relaxed),
        TAILS_DYNAMIC.load(Relaxed),
        REENTRIES_MIDDLE.load(Relaxed),
        RETURNS_RA.load(Relaxed),
        OTHERS_TRANSITIONS.load(Relaxed),
        ENDS_WITHOUT_JUMP.load(Relaxed),
    );
}

/// Length of the block starting at `pc` in `ram`, in MIPS instructions.
///
/// Role: provide the number of instructions of a block, which the runtime does not
/// know (the generated code advances by `match pc` arms).
/// Inputs: the EE RAM (the game's code is loaded there) and the block address.
/// Outputs: number of instructions of the block, `0` if `pc` is unusable
/// (unaligned or outside RAM) — the caller then falls back to the default.
/// Method (same split as `ps2-emit::split_blocks`, lib.rs:856):
/// count the words from `pc` up to and including the first flow-control
/// instruction, plus its delay slot if it has one; a `Trap`
/// (syscall/break) ends the block without a delay slot. If the block actually ends
/// on a target boundary (fallthrough into a target block without
/// flow control), the count overflows into the next block — a bias
/// documented at the top of the module.
/// Origin: `r5900::decode_at` (decoder already used by `mmi.rs`/`vu.rs`).
pub fn block_length(ram: &[u8], pc: u32) -> u64 {
    if pc % 4 != 0 {
        return 0;
    }
    let mut address_value = pc as usize;
    let mut count_item: u64 = 0;
    loop {
        let Some(window) = ram.get(address_value..address_value + 4) else {
            return if count_item == 0 { 0 } else { count_item };
        };
        let word_value = u32::from_le_bytes([window[0], window[1], window[2], window[3]]);
        let insn = r5900::decode_at(word_value, address_value as u32);
        count_item += 1;
        if insn.has_delay_slot() {
            // The delay slot is part of the block; the next block starts
            // after it (`addr + 8` rule of `split_blocks`).
            if ram.get(address_value + 4..address_value + 8).is_some() {
                count_item += 1;
            }
            return count_item;
        }
        if matches!(insn.flow, r5900::Flow::Trap) {
            return count_item;
        }
        // No block end here: we continue to the next word.
        address_value += 4;
        if count_item >= LENGTH_BLOCK_MAX {
            return count_item;
        }
    }
}

/// Instructions to load for a passage to `tick_front(pc, n)`.
///
/// Role: convert the counted passage (budget of `n` blocks) into a number of
/// MIPS instructions — the current block is decoded (`block_length`), the
/// `n - 1` intermediate blocks are deduced from the distance to the previous front
/// when the path is contiguous (`fallthrough` case), otherwise estimated
/// at the measured default.
/// Inputs: RAM, `pc` of the current front, `n` passed to `tick_front`,
/// `pc_front_previous`/`len_front_previous` (state of the `Ctx`, updated here).
/// Outputs: number of instructions charged to this front (current block included).
/// Origin: semantics of `tick_front` (ps2-rt lib.rs:6240) — `n` includes the
/// current block, loaded BEFORE its execution as it is in the budget.
pub fn instructions_front(
    ram: &[u8],
    pc: u32,
    n: u32,
    pc_front_previous: &mut u32,
    len_front_previous: &mut u32,
) -> u64 {
    let len_current = block_length(ram, pc);
    let intermediate_count = (n as u64).saturating_sub(1);
    let instructions = if len_current == 0 {
        // pc unreadable: we know nothing, default for all the blocks of the batch.
        (n as u64).max(1) * INSTR_PER_BLOCK_DEFAULT
    } else if intermediate_count == 0 {
        len_current
    } else {
        // Contiguous path assumed: from the old front up to `pc` (excluded),
        // the distance in instructions covers the old block (already loaded at
        // its arrival) plus all the intermediates.
        let distance = pc
            .checked_sub(*pc_front_previous)
            .map(|d| (d / 4) as u64)
            .unwrap_or(0);
        let intermediate = if *pc_front_previous != 0
            && pc > *pc_front_previous
            && distance <= PORTÉE_MAX_INSTRUCTIONS
            && distance >= *len_front_previous as u64
        {
            distance - *len_front_previous as u64
        } else {
            // Backward jump (loop) or inconsistent distance: invisible path,
            // estimate at the measured default.
            intermediate_count * INSTR_PER_BLOCK_DEFAULT
        };
        intermediate + len_current
    };
    *pc_front_previous = pc;
    *len_front_previous = len_current.min(u32::MAX as u64) as u32;
    instructions
}

/// Call point of `Ctx::tick_front`: loads blocks + instructions into
/// the category carried by the `Ctx`.
/// Role: feed the counters at the same rate as the budget `steps_left`.
/// Inputs: those of `tick_front`, plus the helper state kept in the `Ctx`
/// (previous front and current category set by the dispatch/front).
/// Outputs: none (effects on the atomic counters and the helper state).
pub fn note_front(
    ram: &[u8],
    pc: u32,
    n: u32,
    pc_front_previous: &mut u32,
    len_front_previous: &mut u32,
    category: u32,
) {
    if !active_value() {
        return;
    }
    let instructions = instructions_front(ram, pc, n, pc_front_previous, len_front_previous);
    note(n as u64, instructions, category);
}

/// Call point of `Ctx::tick` (readable code): loads 1 decoded block.
/// Role: same counting for the functions rewritten in readable Rust, which
/// call `tick(pc)` per block (convention of `leaf_functions.rs`).
/// Inputs: RAM, `pc` and current category (same state as `note_front`).
pub fn note_tick(
    ram: &[u8],
    pc: u32,
    pc_front_previous: &mut u32,
    len_front_previous: &mut u32,
    category: u32,
) {
    note_front(ram, pc, 1, pc_front_previous, len_front_previous, category);
}

/// Observation of a vblank (called from `fire_vblank`): prints the
/// summary every `VBLANK_BETWEEN_LINES` vblanks since the first view.
/// Role: guarantee one `EE_STATS` line per run slice even if the
/// process is stopped by timeout (the reader takes the last line).
/// Inputs: vblank counter of the `Ctx` after increment and cumulative count
/// of dispatch segments (`Ctx::calls`). No output.
pub fn note_vblank(vblank: u64, segments: u64) {
    if !active_value() {
        return;
    }
    SEGMENTS_DISPATCH.store(segments, Relaxed);
    let first_value = FIRST_VBLANK.load(Relaxed);
    if first_value == 0 {
        // First observation: rate reference (compare_exchange so as not to overwrite
        // if two threads go through fire_vblank).
        let _ = FIRST_VBLANK.compare_exchange(0, vblank, Relaxed, Relaxed);
        return;
    }
    if vblank > first_value && (vblank - first_value) % VBLANK_BETWEEN_LINES == 0 {
        show_value(vblank);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Writes a MIPS word into a test RAM at address `address_value`.
    fn word_value(ram: &mut [u8], address_value: usize, value: u32) {
        ram[address_value..address_value + 4].copy_from_slice(&value.to_le_bytes());
    }

    /// Synthetic RAM: a 4-instruction block at 0x1000
    /// (`addiu v0,zero,1 ; nop ; beq zero,zero,+8 ; nop<delay>`), then a
    /// block `jr ra ; nop` (delay) at 0x1010, then a `syscall` at 0x1020.
    fn ram_synthetic() -> Vec<u8> {
        let mut ram = vec![0u8; 0x2000];
        word_value(&mut ram, 0x1000, 0x2402_0001); // addiu $v0,$zero,1
        word_value(&mut ram, 0x1004, 0x0000_0000); // nop
        word_value(&mut ram, 0x1008, 0x1000_0002); // beq $zero,$zero,+8
        word_value(&mut ram, 0x100c, 0x0000_0000); // nop (delay slot)
        word_value(&mut ram, 0x1010, 0x03e0_0008); // jr $ra
        word_value(&mut ram, 0x1014, 0x0000_0000); // nop (delay slot)
        word_value(&mut ram, 0x1020, 0x0000_000c); // syscall (Trap, no delay)
        ram
    }

    #[test]
    fn length_block_on_words_synthetic() {
        let ram = ram_synthetic();
        // beq + delay slot inclus : 4 instructions.
        assert_eq!(block_length(&ram, 0x1000), 4);
        // jr ra + delay slot : 2.
        assert_eq!(block_length(&ram, 0x1010), 2);
        // syscall ends the block without a delay slot: 1.
        assert_eq!(block_length(&ram, 0x1020), 1);
        // pc unaligned or outside RAM: 0 (the caller falls back to the default).
        assert_eq!(block_length(&ram, 0x1002), 0);
        assert_eq!(block_length(&ram, 0x9000), 0);
    }

    #[test]
    fn instructions_front_cas_contiguous_and_jump_back() {
        let ram = ram_synthetic();
        let (mut pc_prec, mut len_prec) = (0u32, 0u32);
        // n = 1: only the decoded length of the current block.
        assert_eq!(instructions_front(&ram, 0x1000, 1, &mut pc_prec, &mut len_prec), 4);
        assert_eq!((pc_prec, len_prec), (0x1000, 4));
        // n = 2, contiguous path 0x1000 -> 0x1010: distance 4 instructions,
        // minus the old block (4) = 0 intermediate, plus the current block (2).
        assert_eq!(instructions_front(&ram, 0x1010, 2, &mut pc_prec, &mut len_prec), 2);
        // n = 3, backward jump to 0x1000: intermediates at the default (2 * 5),
        // plus the current block (4) = 14.
        assert_eq!(
            instructions_front(&ram, 0x1000, 3, &mut pc_prec, &mut len_prec),
            2 * INSTR_PER_BLOCK_DEFAULT + 4
        );
        // pc outside RAM: default for the whole batch.
        let (mut p2, mut l2) = (0u32, 0u32);
        assert_eq!(
            instructions_front(&ram, 0x9000, 2, &mut p2, &mut l2),
            2 * INSTR_PER_BLOCK_DEFAULT
        );
    }

    #[test]
    fn class_output_turn_jal_tail_reentry_return_value_end() {
        // Range of a fictitious FUN [0x1000, 0x1100); RET resume at 0x1080.
        let (start_data, end_value, ret) = (0x1000u32, 0x1100u32, 0x1080u32);
        // jal: ra set in its own range, target = entry of another FUN.
        assert_eq!(class_output_turn(start_data, end_value, ret, Some(0x2000)), ClassOutputTurn::Jal);
        // recursive jal: target = entry of the same FUN.
        assert_eq!(class_output_turn(start_data, end_value, ret, Some(start_data)), ClassOutputTurn::Jal);
        // tail: ra inherited outside the range (resume of an ancestor at 0x3080), external target.
        assert_eq!(class_output_turn(start_data, end_value, 0x3080, Some(0x2000)), ClassOutputTurn::Tail);
        // middle re-entry: target inside the range, neither entry nor ra set by a jal.
        assert_eq!(
            class_output_turn(start_data, end_value, 0x3080, Some(0x1040)),
            ClassOutputTurn::ReentryMiddle
        );
        // real jr ra AND tick_front guard: next == ra, same class (indistinguishable).
        assert_eq!(class_output_turn(start_data, end_value, ret, Some(ret)), ClassOutputTurn::ReturnValueRa);
        // end: no continuation (None) or null target (ra=0 return of the niche).
        assert_eq!(class_output_turn(start_data, end_value, ret, None), ClassOutputTurn::EndWithoutJump);
        assert_eq!(class_output_turn(start_data, end_value, 0, Some(0)), ClassOutputTurn::EndWithoutJump);
        // unknown range (readable/overlay): retour_ra if next==ra, otherwise other.
        assert_eq!(class_output_turn(0, 0, ret, Some(ret)), ClassOutputTurn::ReturnValueRa);
        assert_eq!(
            class_output_turn(0, 0, ret, Some(0x2000)),
            ClassOutputTurn::OtherTransition
        );
        // Documented fixed bias: recursive tail (ra inherited inside the own range
        // of a recursive call) is classed Jal, like the static classifier perf16.
        assert_eq!(class_output_turn(start_data, end_value, ret, Some(0x2000)), ClassOutputTurn::Jal);
    }

    #[cfg(feature = "ee_stats")]
    #[test]
    fn tick_and_tick_front_load_counters() {
        // A single test touches the global counters + ACTIF (the others are pure):
        // no race with them. Reads by delta, not in absolute.
        INIT_DONE.store(true, Relaxed);
        ACTIVE.store(true, Relaxed);
        let mut c = crate::Ctx::new();
        // Synthetic block at 0x1000 in the real RAM of the `Ctx` (see the fixture).
        c.ram[0x1000..0x1004].copy_from_slice(&0x2402_0001u32.to_le_bytes());
        c.ram[0x1004..0x1008].copy_from_slice(&0x0000_0000u32.to_le_bytes());
        c.ram[0x1008..0x100c].copy_from_slice(&0x1000_0002u32.to_le_bytes());
        c.ram[0x100c..0x1010].copy_from_slice(&0x0000_0000u32.to_le_bytes());

        let (blocks_before, instr_before) = reading();
        assert!(c.tick_front(0x1000, 1));
        assert!(c.tick(0x1000));
        let (blocks_after, instr_after) = reading();
        // tick_front(n=1) then tick(1 block): 2 blocks, 2 * 4 instructions.
        assert_eq!(blocks_after - blocks_before, 2);
        assert_eq!(instr_after - instr_before, 8);

        // note_vblank: the first one sets the reference without printing; at +600
        // it must print (indirect capture: reading unchanged, no crash).
        let vb = 123_456u64;
        FIRST_VBLANK.store(0, Relaxed);
        note_vblank(vb, 0);
        assert_eq!(FIRST_VBLANK.load(Relaxed), vb);
        note_vblank(vb + VBLANK_BETWEEN_LINE_TEST, 0);

        // perf14 partition (same test: the only one touching the globals): sets
        // categories dispatch-style (resolution -> recompiled) and an inline front
        // site, with one tick under each tag. The blocks must go into the category
        // carried at the time of the tick; the time settled at the next switch must
        // feed the category left.
        let cat_before: Vec<u64> = BLOCKS_CAT.iter().map(|c| c.load(Relaxed)).collect();
        c.ee_stats_pose_category(CAT_DISPATCH);
        std::thread::sleep(std::time::Duration::from_millis(1));
        assert!(c.tick_front(0x1000, 1)); // sub-tag dispatch
        c.ee_stats_pose_category(CAT_FRONT);
        assert!(c.tick(0x1000)); // under front tag (readable tick tagged site)
        c.ee_stats_pose_category(CAT_RECOMP);
        assert!(c.tick_front(0x1000, 1)); // under recompiled tag
        let cat_after: Vec<u64> = BLOCKS_CAT.iter().map(|c| c.load(Relaxed)).collect();
        assert_eq!(cat_after[CAT_RECOMP as usize] - cat_before[CAT_RECOMP as usize], 1);
        assert_eq!(cat_after[CAT_FRONT as usize] - cat_before[CAT_FRONT as usize], 1);
        assert_eq!(cat_after[CAT_DISPATCH as usize] - cat_before[CAT_DISPATCH as usize], 1);
        // The time spent under CAT_DISPATCH (the sleep) is settled at the switch to
        // CAT_FRONT: strictly positive.
        assert!(NS_CAT[CAT_DISPATCH as usize].load(Relaxed) > 0);

        // mtgs wait: the reading adds barriers + existing syncs, without its own timing
        // (preset values then restored).
        let (b_ns, s_ns) = (
            crate::mtgs::BARRIERS_NS.load(Relaxed),
            crate::mtgs::SYNCS_NS.load(Relaxed),
        );
        crate::mtgs::BARRIERS_NS.store(1_000, Relaxed);
        crate::mtgs::SYNCS_NS.store(2_000, Relaxed);
        assert_eq!(wait_reading().0, 3_000);
        crate::mtgs::BARRIERS_NS.store(b_ns, Relaxed);
        crate::mtgs::SYNCS_NS.store(s_ns, Relaxed);

        // perf17 dispatch counters (same global test: ACTIF still armed):
        // 3 simulated turns, one per class jal/tail/end; deltas + identity
        // sum of classes == turns.
        let counters_before = [
            TURNS_DISPATCH.load(Relaxed),
            JAL_DYNAMIC.load(Relaxed),
            TAILS_DYNAMIC.load(Relaxed),
            REENTRIES_MIDDLE.load(Relaxed),
            RETURNS_RA.load(Relaxed),
            OTHERS_TRANSITIONS.load(Relaxed),
            ENDS_WITHOUT_JUMP.load(Relaxed),
        ];
        for _ in 0..3 {
            note_turn_dispatch();
        }
        note_output_turn(class_output_turn(0x1000, 0x1100, 0x1080, Some(0x2000))); // jal
        note_output_turn(class_output_turn(0x1000, 0x1100, 0x3080, Some(0x2000))); // tail
        note_output_turn(class_output_turn(0x1000, 0x1100, 0x1080, None)); // fin
        let counters_after = [
            TURNS_DISPATCH.load(Relaxed),
            JAL_DYNAMIC.load(Relaxed),
            TAILS_DYNAMIC.load(Relaxed),
            REENTRIES_MIDDLE.load(Relaxed),
            RETURNS_RA.load(Relaxed),
            OTHERS_TRANSITIONS.load(Relaxed),
            ENDS_WITHOUT_JUMP.load(Relaxed),
        ];
        let deltas: Vec<u64> = counters_before
            .iter()
            .zip(&counters_after)
            .map(|(a, b)| b - a)
            .collect();
        assert_eq!(deltas, vec![3, 1, 1, 0, 0, 0, 1]);
        assert_eq!(deltas[1..].iter().sum::<u64>(), deltas[0]);

        ACTIVE.store(false, Relaxed);
    }

    const VBLANK_BETWEEN_LINE_TEST: u64 = VBLANK_BETWEEN_LINES;
}
