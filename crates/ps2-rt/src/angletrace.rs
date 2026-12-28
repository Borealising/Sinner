//! Original probe for aberrant angles (`FFX_ANGLE_TRACE=1`).
//!
//! Role: when the normalisation `FUN_002d4338` receives an out-of-range angle,
//! print ONCE per object address (register s1/r17) the inputs of the two
//! producer functions `FUN_002d45c0` (0x002d45c0) and `FUN_002d46b0`
//! (0x002d46b0), as well as the memory addresses most read just before.
//!
//! Inputs: `note_tick(ctx, pc)` called from `Ctx::tick` with the current block.
//! Outputs: lines `ANGLE-TRACE-45`, `ANGLE-TRACE-46`, `ANGLE-TRACE-LECT`.
//!
//! Origin: `ws/fns_26/src/f26.rs:2061-2153` (FUN_002d45c0 writes [sp+0x20]),
//! `ws/fns_26/src/f26.rs:2185-2268` (FUN_002d46b0 calls the normaliser at
//! 0x002d471c), working notes § analysis of pass K.
//!
//! Without `FFX_ANGLE_TRACE`, no hook is active (default path intact).

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::Relaxed};
use std::sync::{LazyLock, Mutex, OnceLock};
use std::time::Instant;

use crate::Ctx;

/// Entry of `FUN_002d46b0`: call to the normaliser at 0x002d471c.
const PC_INPUT_46: u32 = 0x002d_46b0;
/// Entry of `FUN_002d45c0`: computes the two output floats.
const PC_INPUT_45: u32 = 0x002d_45c0;
/// Sub-function that computes f22, then writes it to [sp+0x20].
const PC_INPUT_4520: u32 = 0x002d_4520;
/// Final call to `FUN_002d4338` (ra = 0x002d4724 in the frozen run): the tick
/// precedes `fmov.s f12,f21`, so it is f21 that holds the angle at this point.
const PC_NORMALISE_FINAL: u32 = 0x002d_471c;
/// 2pi addition loop: f0 is the aberrant angle there after corrections.
const PC_LOOP_ADD: u32 = 0x002d_4360;
/// Threshold above which an angle is considered aberrant.
const ANGLE_THRESHOLD: f64 = 1.0e6;
/// Maximum number of different object addresses logged.
const MAX_OBJECTS: usize = 64;
/// Maximum number of writes logged on the faulty field.
const MAX_WRITES: u64 = 12;

static ACTIVE: AtomicBool = AtomicBool::new(false);
static START: OnceLock<()> = OnceLock::new();
/// Captures of the inputs, indexed by (entry block, object address r17).
static CAPTURES: LazyLock<Mutex<HashMap<(u32, u32), Capture>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));
/// Addresses already printed.
static PRINTED: LazyLock<Mutex<HashSet<u32>>> = LazyLock::new(|| Mutex::new(HashSet::new()));
/// Start of the run, to timestamp the lines without depending on the game clock.
static START_VALUE: OnceLock<Instant> = OnceLock::new();
/// Address of the object field to watch once the aberrant angle is detected.
static WATCH: AtomicU32 = AtomicU32::new(0);
/// Number of writes already logged for this address.
static WRITES: AtomicU64 = AtomicU64::new(0);
/// Last r17 seen at a function entry, to link an angle to its object.
static LAST_R17: AtomicU32 = AtomicU32::new(0);

/// Entry of a function, at the block 0x002d46b0 / 0x002d45c0.
#[derive(Clone, Copy)]
struct Capture {
    vbl: u64,
    seconds: f64,
    ra: u32,
    /// f12..f15, as seen by the generated code.
    f: [u32; 4],
    /// a0..a3.
    a: [u32; 4],
    /// first sixteen words of the object pointed to by r17.
    object: [u32; 16],
}

impl Default for Capture {
    fn default() -> Self {
        Capture {
            vbl: 0,
            seconds: 0.0,
            ra: 0,
            f: [0; 4],
            a: [0; 4],
            object: [0; 16],
        }
    }
}

/// Starts the probe only once. Without `FFX_ANGLE_TRACE=1`, does nothing.
pub fn init() {
    START.get_or_init(|| {
        if std::env::var("FFX_ANGLE_TRACE").map(|v| v == "1").unwrap_or(false) {
            ACTIVE.store(true, Relaxed);
            START_VALUE.get_or_init(Instant::now);
            eprintln!("ANGLE-TRACE active: inputs 0x{PC_INPUT_45:08x}/0x{PC_INPUT_46:08x} threshold=1e6");
        }
    });
}

/// True if the probe is requested (tested in `Ctx::tick`).
#[inline(always)]
pub fn active_value() -> bool {
    ACTIVE.load(Relaxed)
}

/// Captures the inputs of the producers, then prints if the angle is aberrant.
/// Inputs: `ctx` EE context, `pc` current block. Output: log lines.
#[inline]
pub fn note_tick(ctx: &Ctx, pc: u32) {
    if !active_value() {
        return;
    }
    match pc {
        PC_INPUT_45 | PC_INPUT_4520 | PC_INPUT_46 => capture(ctx, pc),
        PC_NORMALISE_FINAL => check_value(ctx, ctx.fbits(21)),
        PC_LOOP_ADD => check_value(ctx, ctx.fbits(0)),
        _ => {}
    }
}

/// Records the registers and the memory of the object at a function entry.
/// Inputs: `ctx`, `pc` entry address. Output: one slot of `CAPTURES`.
fn capture(ctx: &Ctx, pc: u32) {
    let object_addr = ctx.u32(17);
    if object_addr != 0 {
        LAST_R17.store(object_addr, Relaxed);
    }
    let mut word_value = [0u32; 16];
    for (k, v) in word_value.iter_mut().enumerate() {
        *v = ctx.rw(object_addr.wrapping_add(4 * k as u32));
    }
    let cap = Capture {
        vbl: ctx.vblank_frames,
        seconds: START_VALUE.get().map(|t| t.elapsed().as_secs_f64()).unwrap_or(0.0),
        ra: ctx.u32(31),
        f: [
            ctx.fbits(12),
            ctx.fbits(13),
            ctx.fbits(14),
            ctx.fbits(15),
        ],
        a: [ctx.u32(4), ctx.u32(5), ctx.u32(6), ctx.u32(7)],
        object: word_value,
    };
    if let Ok(mut c) = CAPTURES.lock() {
        if c.len() < 2 * MAX_OBJECTS {
            c.insert((pc, object_addr), cap);
        }
    }
}

/// Logs the writes to the faulty object field, to identify WHICH function
/// writes the aberrant angle. Inputs: `ctx`, `address_value` and `value` written.
/// Output: up to `MAX_WRITES` lines `ANGLE-TRACE-WR`.
pub fn note_write(ctx: &Ctx, address_value: u32, value: u32) {
    if !active_value() {
        return;
    }
    let watch = WATCH.load(Relaxed);
    if watch == 0 || address_value != watch {
        return;
    }
    let n = WRITES.fetch_add(1, Relaxed);
    if n >= MAX_WRITES {
        return;
    }
    eprintln!(
        "ANGLE-TRACE-WR n={n} vbl={} pc=0x{:08x} ra=0x{:08x} address=0x{address_value:08x} <- 0x{value:08x}",
        ctx.vblank_frames, ctx.pc, ctx.u32(31)
    );
}

/// Checks the angle passed to the final normaliser and prints the linked captures.
/// Inputs: `ctx` (f12 holds the angle). Output: log, at most once
/// per object address.
fn check_value(ctx: &Ctx, bits_angle: u32) {
    let angle = crate::ps2_to_double(f32::from_bits(bits_angle));
    if angle.abs() <= ANGLE_THRESHOLD {
        return;
    }
    let object_addr = if ctx.u32(17) != 0 {
        ctx.u32(17)
    } else {
        LAST_R17.load(Relaxed)
    };
    if let Ok(mut printed) = PRINTED.lock() {
        if printed.contains(&object_addr) || printed.len() >= MAX_OBJECTS {
            return;
        }
        printed.insert(object_addr);
    } else {
        return;
    }
    eprintln!(
        "ANGLE-TRACE abnormal vbl={} pc=0x{:08x} r17=0x{object_addr:08x} angle=0x{bits_angle:08x}({angle:.6e}) ra=0x{:08x}",
        ctx.vblank_frames,
        ctx.pc,
        ctx.u32(31)
    );
    // f12 comes from [r17+0x20] (fns_05/src/f05.rs:10573): we watch this word
    // to know which function writes the aberrant value.
    WATCH.store(object_addr.wrapping_add(0x20), Relaxed);
    let captures = match CAPTURES.lock() {
        Ok(c) => c,
        Err(_) => return,
    };
    for (label_value, pc) in [
        ("45", PC_INPUT_45),
        ("4520", PC_INPUT_4520),
        ("46", PC_INPUT_46),
    ] {
        let Some(cap) = captures.get(&(pc, object_addr)) else { continue };
        eprintln!(
            "ANGLE-TRACE-{label_value} vbl={} t={:.3}s ra=0x{:08x} f12..f15=[{}] a0..a3=[{}] r17=0x{object_addr:08x} pc=0x{pc:08x}",
            cap.vbl,
            cap.seconds,
            cap.ra,
            cap.f.iter().map(|v| format!("0x{v:08x}")).collect::<Vec<_>>().join(" "),
            cap.a.iter().map(|v| format!("0x{v:08x}")).collect::<Vec<_>>().join(" "),
        );
        eprintln!(
            "ANGLE-TRACE-{label_value}-OBJ [{}]",
            cap.object.iter().map(|v| format!("{v:08x}")).collect::<Vec<_>>().join(" ")
        );
    }
    let top = crate::guard::read_top(8);
    for (address_value, count_item, value) in top {
        eprintln!(
            "ANGLE-TRACE-READ 0x{address_value:08x} x{count_item} = 0x{value:08x}"
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn threshold_detect_angle_absurd() {
        let a = crate::ps2_to_double(f32::from_bits(0xfec1_04fa));
        assert!(a.abs() > ANGLE_THRESHOLD);
        let b = crate::ps2_to_double(1.0f32);
        assert!(b.abs() <= ANGLE_THRESHOLD);
    }
}
