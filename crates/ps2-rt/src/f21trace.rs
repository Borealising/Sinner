//! Trace of the last write of f21 (switch `FFX_F21_TRACE=1`).
//!
//! Role: f20..f30 are callee-saved in the EE ABI. When f21 holds the R5900 pattern
//! `0x7fffffff` at block `0x0013dd0c` (pass N), the last 8 writes of f21 (pc, ra,
//! value, vbl) are printed to identify the recompiled function that does not
//! restore this register.
//!
//! Inputs: `note_write_value(ctx, registre, bits)` called from `Ctx::set_f`
//! and `Ctx::set_fbits`; `note_tick(ctx, pc)` called from `Ctx::tick`.
//! Outputs: `F21-TRACE` lines in the log, once per freeze of the value.
//!
//! Origin: `ws/fns_05/src/f05.rs:10396-10421` (skipped bounds block),
//! `ws/fns_05/src/f05.rs:10574` (use of f21), working notes, pass N section.
//! Without `FFX_F21_TRACE`, no hook is active.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::{LazyLock, Mutex, OnceLock};

use crate::Ctx;

/// FPU callee-saved register whose writes are followed.
const REGISTER_TRACKING: usize = 21;
/// Block where f21 is multiplied by the angle (`fns_05/src/f05.rs:10574`).
const PC_USE_OF: u32 = 0x0013_dd0c;
/// R5900 "MAX" word left by a division by zero.
const WORD_MAX_R5900: u32 = 0x7fff_ffff;
/// Number of writes kept.
const DEPTH: usize = 8;

static ACTIVE: AtomicBool = AtomicBool::new(false);
static START: OnceLock<()> = OnceLock::new();
static WRITES: LazyLock<Mutex<VecDeque<Input>>> =
    LazyLock::new(|| Mutex::new(VecDeque::with_capacity(DEPTH)));
/// Last printed VBlank, so as not to flood the log.
static LAST_VBL: AtomicU64 = AtomicU64::new(u64::MAX);

/// One write of f21, with the instruction context that produced it.
#[derive(Clone, Copy)]
struct Input {
    vbl: u64,
    pc: u32,
    ra: u32,
    bits: u32,
}

/// Starts the probe only once. Without `FFX_F21_TRACE=1`, does nothing.
pub fn init() {
    START.get_or_init(|| {
        if std::env::var("FFX_F21_TRACE").map(|v| v == "1").unwrap_or(false) {
            ACTIVE.store(true, Relaxed);
            eprintln!("F21-TRACE active: register f{REGISTER_TRACKING} pc=0x{PC_USE_OF:08x}");
        }
    });
}

/// True if the probe is requested (tested in the hot paths).
#[inline(always)]
pub fn active_value() -> bool {
    ACTIVE.load(Relaxed)
}

/// Records an FPR write if it concerns f21.
/// Inputs: `ctx`, `registre` FPR index, `bits` written pattern. Output: none.
#[inline]
pub fn note_write_value(ctx: &Ctx, register_value: usize, bits: u32) {
    if !active_value() || (register_value & 31) != REGISTER_TRACKING {
        return;
    }
    let input = Input {
        vbl: ctx.vblank_frames,
        pc: ctx.pc,
        ra: ctx.u32(31),
        bits,
    };
    if let Ok(mut e) = WRITES.lock() {
        if e.len() == DEPTH {
            e.pop_front();
        }
        e.push_back(input);
    }
}

/// Prints the buffer if f21 contains the MAX pattern at the point of use.
/// Inputs: `ctx`, `pc` of the current block. Outputs: `F21-TRACE` lines.
#[inline]
pub fn note_tick(ctx: &Ctx, pc: u32) {
    if !active_value() || pc != PC_USE_OF {
        return;
    }
    if ctx.fbits(REGISTER_TRACKING) != WORD_MAX_R5900 {
        return;
    }
    let vbl = ctx.vblank_frames;
    let previous = LAST_VBL.swap(vbl, Relaxed);
    if previous == vbl {
        return;
    }
    eprintln!("F21-TRACE vbl={vbl} pc=0x{pc:08x} f21=0x{:08x}: last 8 writes", ctx.fbits(REGISTER_TRACKING));
    if let Ok(e) = WRITES.lock() {
        for input in e.iter() {
            eprintln!(
                "F21-TRACE write vbl={} pc=0x{:08x} ra=0x{:08x} f21=0x{:08x}",
                input.vbl, input.pc, input.ra, input.bits
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn constant_is_word_r5900() {
        assert_eq!(WORD_MAX_R5900, 0x7fff_ffff);
        assert_eq!(REGISTER_TRACKING, 21);
    }
}
