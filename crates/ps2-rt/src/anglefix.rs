//! Angle normalisation guard (ACTIVE BY DEFAULT; `FFX_ANGLE_FIX=0` turns it off).
//!
//! Role: prevent the EE normalisation loop (`FUN_002d4338`,
//! 0x002d4360 / 0x002d43a0) from running forever when the angle received is
//! out of range (|angle| >> 2pi or PS2 exponent 255). On a huge value,
//! `add.s f0,f0,2pi` no longer changes the float: the condition `f0 < -pi`
//! stays true for ever. The fix brings the angle back into [-pi,pi] after
//! a bounded number of iterations and prints the value observed.
//!
//! Inputs: `note_tick(ctx, pc)` receives the EE context and the block pc from
//! `Ctx::tick`. Outputs: modification of f0 only when the loop is
//! detected as not progressing; `ANGLE-FIX` line in the log.
//!
//! Origin: MIPS loop `0x002d4338..0x002d43c4` (game ELF), generated code
//! `ws/fns_26/src/f26.rs:1602-1685`, frozen block `0x002d4360`
//! (working notes: 64/64 pc = 0x2d4360, ra = 0x2d4724).
//!
//! `FFX_ANGLE_FIX=0` turns the guard off (original path, freeze at vbl 10 800 from snap9000).

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::OnceLock;

use crate::Ctx;

/// Block `add.s f0,f0,f2 ; c.lt.s f0,f-π` (f26.rs:1629).
const PC_ADD_2PI: u32 = 0x002d_4360;
/// Block `sub.s f0,f0,f2 ; c.lt.s fπ,f0` (f26.rs:1665).
const PC_SUBTRACT_2PI: u32 = 0x002d_43a0;
/// Block `f14 = f14 * f21 ; f20 = f20 * f21` of `FUN_0013db38`
/// (`ws/fns_05/src/f05.rs:10574`): the bounding of f21 may have been skipped
/// just before (branch `fns_05/src/f05.rs:10397` to 0x0013dc34).
const PC_F21_NON_CLAMP: u32 = 0x0013_dd0c;
/// Bound applied by the game's own code at `fns_05/src/f05.rs:10419`.
const LIMIT_F21: f32 = 8.0;
/// Number of iterations tolerated before considering the loop blocked.
/// A valid angle exits in 0 or 1 iteration (input already in [-pi,pi]).
const LIMIT_ITERATIONS: u64 = 4096;
/// pi and 2pi in PS2 float format (game constants, f26.rs:1609/1624).
const PI_BITS: u32 = 0x4049_0fdb;
const TWO_PI_BITS: u32 = 0x40c9_0fdb;
/// Beyond this magnitude, `x + 2pi == x` in f32: the loop no longer progresses.
const MAGNITUDE_MAX: f64 = 1.0e7;
/// `PS2_FLOAT_MAX`, the product of a division by zero (`lib.rs:675`, `ps2_fdiv`).
const PS2_FLOAT_MAX_F64: f64 = 3.4028234663852886e38;

static ACTIVE: AtomicBool = AtomicBool::new(false);
/// Targeted fix of the unbounded time step (`FFX_F21_FIX=1`).
static F21_ACTIVE: AtomicBool = AtomicBool::new(false);
static START: OnceLock<()> = OnceLock::new();
/// Number of consecutive iterations in the normalisation blocks.
static ITERATIONS: AtomicU64 = AtomicU64::new(0);
/// Number of interventions (must stay small; logs the corrected value).
static CORRECTIONS: AtomicU64 = AtomicU64::new(0);

/// Starts the guard only once (active unless `FFX_ANGLE_FIX=0`).
pub fn init() {
    START.get_or_init(|| {
        if std::env::var("FFX_ANGLE_FIX").map(|v| v != "0").unwrap_or(true) {
            ACTIVE.store(true, Relaxed);
            eprintln!(
                "ANGLE-FIX active: pc=0x{PC_ADD_2PI:08x}/0x{PC_SUBTRACT_2PI:08x} limit={LIMIT_ITERATIONS}"
            );
        }
        if std::env::var("FFX_F21_FIX").map(|v| v == "1").unwrap_or(false) {
            F21_ACTIVE.store(true, Relaxed);
            eprintln!("ANGLE-FIX F21 active: bound of f21 at 0x{PC_F21_NON_CLAMP:08x}");
        }
    });
}

/// True if the guard is requested (tested in `Ctx::tick`).
#[inline(always)]
pub fn active_value() -> bool {
    ACTIVE.load(Relaxed)
}

/// "Hot path" variant: `Ctx::tick` calls it at each block in release
/// (without the `probes` feature). It calls the full `note_tick` only
/// for the three PCs where the fix can write f0/f21; everywhere else
/// it keeps the reset of the consecutive-iteration counter, which was
/// part of the old `note_tick` called at each block.
#[inline(always)]
pub fn note_tick_hot(ctx: &mut Ctx, pc: u32) {
    if pc == PC_ADD_2PI || pc == PC_SUBTRACT_2PI || pc == PC_F21_NON_CLAMP {
        note_tick(ctx, pc);
    } else if ACTIVE.load(Relaxed) && ITERATIONS.load(Relaxed) != 0 {
        ITERATIONS.store(0, Relaxed);
    }
}

/// Recentres an out-of-range angle into [-pi,pi[. Pure function, testable.
/// Inputs: `bits` PS2 float pattern of the angle. Output: `Some(bits_corriges)`
/// if the angle is too large to be normalised by adding 2pi,
/// `None` if it is legitimate and must follow the normal code.
pub fn recenter(bits: u32) -> Option<u32> {
    let angle = crate::ps2_to_double(f32::from_bits(bits));
    if angle.abs() <= MAGNITUDE_MAX && !angle.is_nan() {
        return None;
    }
    let two_pi = f32::from_bits(TWO_PI_BITS) as f64;
    // Signature measured in pass K: f0_before = -(real_angle) x PS2_FLOAT_MAX
    // (0xfe567750 = -MAX x 12 deg, 0xfec104fa = -MAX x 21.6 deg). In this case we
    // cancel exactly the faulty multiplication instead of taking a random remainder:
    // we restore the original angle, so the rotation stays correct.
    let divide_per_max = angle / PS2_FLOAT_MAX_F64;
    if divide_per_max.abs() <= two_pi {
        return Some(crate::ps2_from_double(divide_per_max).to_bits());
    }
    let pi = f32::from_bits(PI_BITS) as f64;
    // Fallback for the other out-of-range angles: `rem_euclid` gives a remainder
    // in [0,2pi[ that we recentre on [-pi,pi[.
    let fix = angle.rem_euclid(two_pi) - pi;
    Some(crate::ps2_from_double(fix).to_bits())
}

/// Bounds the f21 time step to [-8,8], as the skipped game block does.
/// Pure function, testable. Input: `value` (f32). Output: bounded f32.
pub fn clamp_f21(value: f32) -> f32 {
    if value.is_finite() {
        value.clamp(-LIMIT_F21, LIMIT_F21)
    } else if value.is_sign_negative() {
        -LIMIT_F21
    } else {
        LIMIT_F21
    }
}

/// Observes a normalisation block; corrects f0 if the loop is blocked.
/// Inputs: `ctx` EE context, `pc` address of the block being executed.
/// Output: nothing (f0 may be rewritten, one log line is emitted).
#[inline]
pub fn note_tick(ctx: &mut Ctx, pc: u32) {
    // Time-step fix: f21 must stay in [-8,8]. When the branch of
    // `fns_05/src/f05.rs:10397` skips the division/bounding block,
    // f21 keeps a PS2_FLOAT_MAX from a previous frame; f14 then becomes
    // `angle x MAX` (pass N measure: 0xfec104fa = -0.377 x MAX).
    if F21_ACTIVE.load(Relaxed) && pc == PC_F21_NON_CLAMP {
        let value = ctx.f(21);
        if !value.is_finite() || value.abs() > LIMIT_F21 {
            let bounded = clamp_f21(value);
            ctx.set_f(21, bounded);
            eprintln!(
                "ANGLE-FIX-F21 vbl={} pc=0x{pc:08x} f21_before=0x{:08x} f21_after=0x{:08x}",
                ctx.vblank_frames,
                value.to_bits(),
                bounded.to_bits()
            );
        }
    }
    if !active_value() {
        return;
    }
    if pc != PC_ADD_2PI && pc != PC_SUBTRACT_2PI {
        ITERATIONS.store(0, Relaxed);
        return;
    }
    let bits_before = ctx.fbits(0);
    let n = ITERATIONS.fetch_add(1, Relaxed) + 1;
    if n < LIMIT_ITERATIONS {
        return;
    }
    ITERATIONS.store(0, Relaxed);
    let Some(bits_after) = recenter(ctx.fbits(0)) else {
        // Legitimate loop (angle simply far from [-pi,pi]): we let it run,
        // the normal code will eventually converge.
        return;
    };
    ctx.set_fbits(0, bits_after);
    let total = CORRECTIONS.fetch_add(1, Relaxed) + 1;
    // Active by default: we log the first 20 corrections, then one in 1000.
    if total > 20 && total % 1000 != 0 {
        return;
    }
    eprintln!(
        "ANGLE-FIX correction={total} vbl={} pc=0x{pc:08x} iterations={n} f0_before=0x{bits_before:08x} f0_after=0x{bits_after:08x}",
        ctx.vblank_frames
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replay_fpu_fun2d45c0_suit_semantics_r5900() {
        use crate::{ps2_fadd, ps2_fdiv, ps2_fmul, ps2_fsqrt, ps2_frsqrt, ps2_fsub};
        // Measured inputs (trace N, vbl 10825): f12=12, f13=-14.98,
        // f14=70, f15=11.8. We replay EXACTLY the ops of
        // fns_26/src/f26.rs:2078 (fsub) and 2095-2101 (fmul/fmul/fadd/sqrt).
        let dx = ps2_fsub(11.8f32, 12.0f32);
        let dy = ps2_fsub(5.0f32, 70.0f32); // f17=5.0: [r17+0x1c] from the trace
        let squares = ps2_fadd(ps2_fmul(dx, dx), ps2_fmul(dy, dy));
        let length_value = ps2_fsqrt(squares);
        let reference = ((11.8f64 - 12.0).powi(2) + (5.0f64 - 70.0).powi(2)).sqrt();
        assert!((length_value as f64 - reference).abs() < 1e-3);
        // Divisions and reciprocal roots: R5900 semantics (PCSX2 FPU.cpp:
        // checkDivideByZero -> +/-Fmax; rsqrt(0) signed by the NUMERATOR).
        assert_eq!(ps2_fdiv(1.0f32, 0.0f32).to_bits(), 0x7fff_ffff);
        assert_eq!(ps2_fdiv(-1.0f32, 0.0f32).to_bits(), 0xffff_ffff);
        assert_eq!(ps2_frsqrt(-1.0f32, 0.0f32).to_bits(), 0xffff_ffff);
        assert_eq!(ps2_fsqrt(-16.0f32).to_bits(), 4.0f32.to_bits());
    }

    #[test]
    fn f21_non_clamp_multiply_per_angle_give_step_observe() {
        use crate::ps2_fmul;
        let angle = -0.37699127f32; // 0xbec104fa, original angle (21.6 degrees)
        let product = ps2_fmul(angle, f32::from_bits(0x7f7f_ffff));
        assert!((product.to_bits() as i64 - 0xfec1_04fa_u32 as i64).abs() < 8);
        assert_eq!(clamp_f21(f32::from_bits(0x7f7f_ffff)), LIMIT_F21);
        assert_eq!(clamp_f21(-4.0), -4.0);
    }

    #[test]
    fn constants_are_game_cells() {
        assert_eq!(f32::from_bits(PI_BITS), std::f32::consts::PI);
        assert_eq!(f32::from_bits(TWO_PI_BITS), std::f32::consts::PI * 2.0);
    }

    #[test]
    fn addition_2pi_not_progress_plus_on_angle_absurd() {
        let angle = -1.0e30f32;
        let after = angle + f32::from_bits(TWO_PI_BITS);
        assert_eq!(angle.to_bits(), after.to_bits());
    }

    #[test]
    fn recenter_give_back_angle_multiply_per_max() {
        // 0xfe567750 = -PS2_FLOAT_MAX × 0.209439528 rad (12°).
        let fix = recenter(0xfe_56_77_50).expect("signature MAX");
        let v = f32::from_bits(fix);
        assert!((v - (-0.209439528f32)).abs() < 1e-6, "v=0x{fix:08x}");
        // 0xfec104fa = -PS2_FLOAT_MAX × 0.376991118 rad (21,6°).
        let fix = recenter(0xfe_c1_04_fa).expect("signature MAX");
        let v = f32::from_bits(fix);
        assert!((v - (-0.376991118f32)).abs() < 1e-6, "v=0x{fix:08x}");
    }

    #[test]
    fn recenter_fix_angle_absurd_and_respect_others() {
        let fix = recenter((-1.0e30f32).to_bits()).expect("absurd angle");
        let v = f32::from_bits(fix);
        assert!(v >= f32::from_bits(PI_BITS) * -1.0 && v < f32::from_bits(PI_BITS));
        assert_eq!(recenter(1.0f32.to_bits()), None);
    }
}
