//! Tests of the sound driver model (phase 0): batch ring 0x69C940, statuses
//! fno 8 / 0x0E, fallback of the other functions, mixer trigger (FFX_SND_BEEP).
//!
//! The batches and cursors are written into the RAM of a real `Ctx` (as the game does
//! in its ring), then `ps2_rt::sound::pump` / `rpc_call` are called
//! exactly as lib.rs does in the block of client 0x69BF20.
//!
//! All the tests share the driver's global state (`sound::global`): each one
//! starts with `serial()` so as not to trample on each other (otherwise the reset
//! of one test would erase another's voices, cf. statut_voix_est_non_nul...).

use std::sync::{Mutex, MutexGuard};

use ps2_rt::audio;
use ps2_rt::sound::{
    batch_size, pump, rpc_call, reset, set_beep, with_mixer, Mem, RING_END, RING_RD, RING_START,
    RING_WR,
};
use ps2_rt::Ctx;

const RECV: u32 = 0x0069_c400;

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

/// Writes a batch of 0x20 bytes (code, a0, a1, a2, t0..t3) at `addr`.
fn batch20(m: &mut dyn Mem, addr: u32, code: u32, a0: u32, a1: u32, a2: u32) {
    w32(m, addr, code);
    w32(m, addr + 4, a0);
    w32(m, addr + 8, a1);
    w32(m, addr + 12, a2);
    for k in 4..8 {
        w32(m, addr + 4 * k, 0);
    }
}

fn cursors(m: &mut dyn Mem, rd: u32, wr: u32) {
    w32(m, RING_RD, rd);
    w32(m, RING_WR, wr);
}

#[test]
fn batches_size() {
    assert_eq!(batch_size(0x0e), 0x40, "code 0x0E = batch of 0x40 bytes");
    assert_eq!(batch_size(0x34), 0x80, "code 0x34 = batch of 0x80 bytes");
    assert_eq!(batch_size(0x15), 0x20, "ordinary code = batch of 0x20 bytes");
    assert_eq!(batch_size(0x00), 0x20);
}

#[test]
fn ring_consume_three_batches_sizes() {
    let _g = serial();
    let mut c = Ctx::new();
    reset();
    let base = RING_START;
    // batch 0x20 at base, batch 0x40 at base+0x20, batch 0x80 at base+0x60
    batch20(&mut c, base, 0x15, 3, 0, 0);
    w32(&mut c, base + 0x20, 0x0e);
    for k in 1..16 {
        w32(&mut c, base + 0x20 + 4 * k, 0x1111_0000 + k);
    }
    w32(&mut c, base + 0x60, 0x34);
    w32(&mut c, base + 0x64, 0xaa);
    w32(&mut c, base + 0x68, 0xbb);
    cursors(&mut c, base, base + 0xE0);

    let n = pump(&mut c, 1000);
    assert_eq!(n, 3, "three batches consumed");
    assert_eq!(r32(&c, RING_RD), base + 0xE0, "read cursor advanced");
    assert_eq!(r32(&c, RING_WR), base + 0xE0, "write cursor realigned");
    // The empty ring returns nothing any more.
    assert_eq!(pump(&mut c, 1001), 0);
}

#[test]
fn status_voice_is_non_null_then_fall_back_a_zero() {
    let _g = serial();
    let mut c = Ctx::new();
    reset();
    let life = *ps2_rt::sound::FAKE_VBL;
    // A "play a sound" command on voice 3 (a0 = 3).
    batch20(&mut c, RING_START, 0x15, 3, 0, 0);
    cursors(&mut c, RING_START, RING_START + 0x20);
    assert_eq!(pump(&mut c, 500), 1);

    // During the simulated duration: the status must announce voice 3.
    let v = rpc_call(&mut c, 8, 0, 0, RECV, 500 + life / 2);
    assert_eq!(v, 1 << 3, "bit 3 = voice 3 running");
    assert_eq!(r32(&c, RECV), 1 << 3, "recv[0] = mask");
    assert_eq!(r32(&c, RECV + 4), 1, "recv[4] = number of active voices");

    // After the simulated duration: nothing any more, and especially not 2 (old fallback).
    let v = rpc_call(&mut c, 8, 0, 0, RECV, 500 + life + 1);
    assert_eq!(v, 0, "sound finished");
    assert_eq!(r32(&c, RECV), 0);
    assert_eq!(r32(&c, RECV + 4), 0);
}

#[test]
fn status_stream_suit_big_batches() {
    let _g = serial();
    let mut c = Ctx::new();
    reset();
    let life = *ps2_rt::sound::FAKE_VBL;
    // Transfer batch 0x34 (0x80 bytes): "INIT WAVE / MUSIC INFO".
    w32(&mut c, RING_START, 0x34);
    w32(&mut c, RING_START + 4, 0x0077_0001);
    w32(&mut c, RING_START + 8, 2);
    cursors(&mut c, RING_START, RING_START + 0x80);
    assert_eq!(pump(&mut c, 100), 1);

    let v = rpc_call(&mut c, 0x0e, 0, 0, RECV, 100 + life / 2);
    assert_eq!(v & 1, 1, "stream 0 running during the duration");
    assert_eq!(r32(&c, RECV + 4), 0x0077_0001, "stream identifier returned in recv[4]");
    let v = rpc_call(&mut c, 0x0e, 0, 0, RECV, 100 + life + 1);
    assert_eq!(v, 0, "stream finished");
}

#[test]
fn others_functions_not_return_it_plus_fallback() {
    let _g = serial();
    let mut c = Ctx::new();
    reset();
    for fno in [1u32, 2, 3, 9, 0x0b, 0x0c, 0x0d, 0x0f, 0x15, 0x16, 0x17, 0x19, 0x20, 0x22] {
        let v = rpc_call(&mut c, fno, 0, 0, RECV, 10);
        assert_eq!(v, 0, "fno 0x{fno:02x}: success (0), not 2");
        assert_eq!(r32(&c, RECV), 0, "recv[0] written");
    }
}

#[test]
fn rpc0_consume_ring_and_render_sequencer() {
    let _g = serial();
    let mut c = Ctx::new();
    reset();
    batch20(&mut c, RING_START, 0x16, 1, 0, 0);
    batch20(&mut c, RING_START + 0x20, 0x17, 2, 0, 0);
    cursors(&mut c, RING_START, RING_START + 0x40);
    w32(&mut c, 0x0032_7010, 108); // batch counter sent by the game
    let v = rpc_call(&mut c, 0, 0, 0, RECV, 700);
    assert_eq!(r32(&c, RING_RD), RING_START + 0x40, "empty ring");
    assert_eq!(v, 108, "rpc 0 returns the batch number (0x327010)");
    assert_eq!(r32(&c, RECV), 108, "value written to recv[0]");
}

#[test]
fn size_fixed_sending_without_cursor_is_decode() {
    // Measured on a real run: the game sends 0x40 bytes to 0x69C940 with
    // equal cursors (0x327028 == 0x32702C == 0x69C940). The batches must
    // still be consumed from the send buffer.
    let _g = serial();
    let mut c = Ctx::new();
    reset();
    cursors(&mut c, RING_START, RING_START);
    batch20(&mut c, RING_START, 0x19, 5, 0, 0);
    batch20(&mut c, RING_START + 0x20, 0x15, 6, 0, 0);
    let v = rpc_call(&mut c, 0, RING_START, 0x40, RECV, 400);
    assert_eq!(v, 0, "rpc 0 returns the current batch number (0 here)");
    let life = *ps2_rt::sound::FAKE_VBL;
    let m = rpc_call(&mut c, 8, 0, 0, RECV, 400 + life / 2);
    assert_eq!(m, (1 << 5) | (1 << 6), "voices 5 and 6 started since the send");
    // A second send of the same buffer starts nothing more (same voices).
    let m2 = rpc_call(&mut c, 8, 0, 0, RECV, 400 + life + 1);
    assert_eq!(m2, 0, "finished after the simulated duration");
}

#[test]
fn cursors_absurd_are_realigned() {
    let _g = serial();
    let mut c = Ctx::new();
    reset();
    cursors(&mut c, RING_END + 0x80, RING_END + 0x100);
    assert_eq!(pump(&mut c, 1), 0);
    assert_eq!(r32(&c, RING_RD), RING_START);
    assert_eq!(r32(&c, RING_WR), RING_START);
}

#[test]
fn batch_not_exceeds_never_end_ring() {
    let _g = serial();
    let mut c = Ctx::new();
    reset();
    // A 0x80-byte batch stuck at the end: it must not be read past the end.
    w32(&mut c, RING_END - 0x20, 0x34);
    cursors(&mut c, RING_END - 0x20, RING_END);
    let n = pump(&mut c, 1);
    assert_eq!(n, 0, "truncated batch ignored");
}

#[test]
fn without_beep_mixer_rest_mute() {
    let _g = serial();
    let mut c = Ctx::new();
    reset();
    set_beep(false);
    batch20(&mut c, RING_START, 0x15, 3, 0, 0);
    cursors(&mut c, RING_START, RING_START + 0x20);
    assert_eq!(pump(&mut c, 500), 1);
    assert_eq!(with_mixer(|m| m.active()), 0, "no FFX_SND_BEEP: no mixer voice");
}

#[test]
fn batch_play_trigger_mixer_then_wav_non_silent() {
    let _g = serial();
    let mut c = Ctx::new();
    reset();
    set_beep(true);
    // Synthetic "play" batch: voice 3 (a0 = 3).
    batch20(&mut c, RING_START, 0x15, 3, 0, 0);
    cursors(&mut c, RING_START, RING_START + 0x20);
    assert_eq!(pump(&mut c, 500), 1);

    assert!(with_mixer(|m| m.is_playing(3)), "the \"play\" batch must start mixer voice 3");
    assert_eq!(with_mixer(|m| m.active()), 1, "only one mixer voice active");

    // The beep lasts 0.1 s: we write 0.05 s into a WAV and require signal.
    let path = format!("{}/son_bip.wav", env!("CARGO_TARGET_TMPDIR"));
    let _ = std::fs::remove_file(&path);
    let frames = with_mixer(|m| audio::render_wav(m, &path, 0.05)).expect("WAV write");
    assert_eq!(frames, 2400, "0,05 s a 48 kHz");
    assert!(audio::wav_ok(&path), "valid WAV header: {path}");
    let raw = std::fs::read(&path).expect("WAV readable");
    let peak = raw[44..]
        .chunks_exact(2)
        .map(|c| (i16::from_le_bytes([c[0], c[1]]) as i32).abs())
        .max()
        .unwrap_or(0);
    assert!(peak > 1000, "WAV not silent: peak {peak}");
    set_beep(false);
}

#[test]
fn mix_vbl_write_960_frames_per_vblank_in_wav() {
    use ps2_rt::sound::{mix_into, FRAMES_PER_VBL};
    let _g = serial();
    let mut c = Ctx::new();
    reset();
    set_beep(true);
    batch20(&mut c, RING_START, 0x15, 3, 0, 0);
    cursors(&mut c, RING_START, RING_START + 0x20);
    assert_eq!(pump(&mut c, 500), 1);
    assert_eq!(FRAMES_PER_VBL, 960, "48 000 / 50");

    let path = format!("{}/son_vbl.wav", env!("CARGO_TARGET_TMPDIR"));
    let _ = std::fs::remove_file(&path);
    std::env::set_var("FFX_AUDIO_WAV", &path);
    // Test of the bit-exact WAV path: we disable the master clock (active
    // by default, see audio.rs) to count the frames written as they are.
    std::env::set_var("FFX_AUDIO_CLOCK", "0");
    let mut out = audio::AudioOut::from_env();
    std::env::remove_var("FFX_AUDIO_WAV");
    std::env::remove_var("FFX_AUDIO_CLOCK");
    assert!(out.is_active(), "FFX_AUDIO_WAV must enable the output");

    for _ in 0..3 {
        mix_into(&mut out, FRAMES_PER_VBL);
        out.sync();
    }
    // Before closing the file, the header must already announce the 3 vbl.
    let raw = std::fs::read(&path).expect("WAV readable");
    let data_len = u32::from_le_bytes([raw[40], raw[41], raw[42], raw[43]]) as usize;
    assert_eq!(data_len, 3 * FRAMES_PER_VBL * 4, "header synchronized at every vbl");
    out.finish();
    drop(out);

    assert!(audio::wav_ok(&path), "valid WAV header: {path}");
    let raw = std::fs::read(&path).expect("WAV readable");
    let peak = raw[44..]
        .chunks_exact(2)
        .map(|c| (i16::from_le_bytes([c[0], c[1]]) as i32).abs())
        .max()
        .unwrap_or(0);
    assert!(peak > 1000, "WAV not silent: peak {peak}");
    set_beep(false);
}
