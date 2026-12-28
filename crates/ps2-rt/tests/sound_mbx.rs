//! Tests of the IOP -> EE mailbox 0x69BF94 / 0x69BF98 (fix for the
//! « Listen to my story » freeze). The flags set to 1 by the game are only reset to 0 after
//! `life` vbl; a flag at 0 is never touched.
//!
//! The dating state is global (static): each test starts with `serial()`.

use std::sync::{Mutex, MutexGuard};

use ps2_rt::sound::{mailbox_step, Mem, MBX_FLAG0, MBX_FLAG1};
use ps2_rt::Ctx;

static SERIAL: Mutex<()> = Mutex::new(());

fn serial() -> MutexGuard<'static, ()> {
    SERIAL.lock().unwrap_or_else(|e| e.into_inner())
}

fn w32(m: &mut dyn Mem, a: u32, v: u32) {
    m.snd_wr(a, &v.to_le_bytes());
}

fn r32(m: &dyn Mem, a: u32) -> u32 {
    let b = m.snd_rd(a, 4);
    u32::from_le_bytes([b[0], b[1], b[2], b[3]])
}

#[test]
fn flag_put_back_a_zero_after_duration() {
    let _g = serial();
    let mut ctx = Ctx::new();
    // Both flags are first seen at 0 (reset of the dating).
    mailbox_step(&mut ctx, 100, 30);
    w32(&mut ctx, MBX_FLAG1, 1);
    assert_eq!(mailbox_step(&mut ctx, 1000, 30), 0, "first observation: only the date is recorded");
    assert_eq!(r32(&ctx, MBX_FLAG1), 1);
    assert_eq!(mailbox_step(&mut ctx, 1029, 30), 0, "29 vbl: too early");
    assert_eq!(r32(&ctx, MBX_FLAG1), 1);
    assert_eq!(mailbox_step(&mut ctx, 1030, 30), 1, "30 vbl: reset to zero");
    assert_eq!(r32(&ctx, MBX_FLAG1), 0);
    assert_eq!(r32(&ctx, MBX_FLAG0), 0, "the other flag is not touched");
}

#[test]
fn flag_rest_is_redate() {
    let _g = serial();
    let mut ctx = Ctx::new();
    mailbox_step(&mut ctx, 10, 20);
    w32(&mut ctx, MBX_FLAG0, 1);
    mailbox_step(&mut ctx, 50, 20);
    assert_eq!(mailbox_step(&mut ctx, 70, 20), 1);
    assert_eq!(r32(&ctx, MBX_FLAG0), 0);
    // The game sets the flag again later: new dating, no immediate erasure.
    w32(&mut ctx, MBX_FLAG0, 1);
    assert_eq!(mailbox_step(&mut ctx, 71, 20), 0);
    assert_eq!(r32(&ctx, MBX_FLAG0), 1);
    assert_eq!(mailbox_step(&mut ctx, 91, 20), 1);
    assert_eq!(r32(&ctx, MBX_FLAG0), 0);
}

#[test]
fn flag_a_zero_never_button() {
    let _g = serial();
    let mut ctx = Ctx::new();
    for now in [1u64, 100, 10_000] {
        assert_eq!(mailbox_step(&mut ctx, now, 1), 0);
    }
    assert_eq!(r32(&ctx, MBX_FLAG0), 0);
    assert_eq!(r32(&ctx, MBX_FLAG1), 0);
}
