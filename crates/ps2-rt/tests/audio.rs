//! Audio module tests: PS2 ADPCM decoder (VAG), mixer, WAV output.
//!
//! The expected values of the "known" blocks are computed by hand from the
//! SPU2 formula:
//!   sample = signed_nibble << (12 - shift), then predictive filter
//!   f1: + (60*s1 + 32) / 64 ... (see audio.rs, port of ps2_audio_vag.cpp)

use ps2_rt::audio::{self, AudioOut, Mixer, VagState, FLAG_LOOP_END, FLAG_LOOP_START, NATIVE_PITCH, OUT_RATE};

fn sine(n: usize, freq: f32, rate: f32, amp: f32) -> Vec<i16> {
    (0..n)
        .map(|i| (amp * (2.0 * std::f32::consts::PI * freq * i as f32 / rate).sin()) as i16)
        .collect()
}

fn rms_error(a: &[i16], b: &[i16]) -> f64 {
    let n = a.len().min(b.len());
    if n == 0 {
        return f64::INFINITY;
    }
    let sum: f64 = (0..n).map(|i| {
        let d = a[i] as f64 - b[i] as f64;
        d * d
    }).sum();
    (sum / n as f64).sqrt()
}

#[test]
fn silence_block() {
    let block = [0u8; 16];
    let mut st = VagState::default();
    let mut out = [0i16; 28];
    let info = audio::decode_block(&block, &mut st, &mut out);
    assert_eq!(info.filter, 0);
    assert_eq!(info.flags, 0);
    assert!(out.iter().all(|&s| s == 0), "null block -> 28 zeros");
    assert_eq!(st, VagState::default());
}

#[test]
fn block_known_filter0() {
    // shift 4 (=> 12-4 = 8), filter 0.
    // bytes 2..: 0x87 -> low nibble 7 then high nibble 8 (sign = -8)
    //              0x10 -> low nibble 0 then high nibble 1
    let mut block = [0u8; 16];
    block[0] = 0x04;
    block[2] = 0x87;
    block[3] = 0x10;
    let mut st = VagState::default();
    let mut out = [0i16; 28];
    let info = audio::decode_block(&block, &mut st, &mut out);
    assert_eq!(info.shift, 4);
    assert_eq!(info.filter, 0);
    // 7 << 8 = 1792 ; -8 << 8 = -2048 ; 0 ; 1 << 8 = 256
    assert_eq!(&out[..4], &[1792, -2048, 0, 256]);
    assert!(out[4..].iter().all(|&s| s == 0));
    assert_eq!(st.s1, 0);
    assert_eq!(st.s2, 0);
}

#[test]
fn block_known_filter1() {
    // filter 1, shift 0: s = 0 + (60*s1 + 32)/64, with s1 = 1000 then 938.
    let mut block = [0u8; 16];
    block[0] = 0x10; // filter 1, shift 0
    let mut st = VagState { s1: 1000, s2: 0 };
    let mut out = [0i16; 28];
    audio::decode_block(&block, &mut st, &mut out);
    assert_eq!(out[0], 938); // (60000 + 32) / 64 = 938.0
    assert_eq!(out[1], 879); // (60*938 + 32) / 64 = 879.875 -> 879
    assert_eq!(out[2], 824); // (60*879 + 32) / 64 = 824.5 -> 824
}

#[test]
fn decoding_stop_end_flag() {
    // 3 data blocks but the 2nd carries FLAG_LOOP_END: we must stop there.
    let mut data = vec![0u8; 48];
    data[BLOCK_FLAGS] = FLAG_LOOP_END;
    let pcm = audio::decode_vag(&data).expect("valid stream");
    assert_eq!(pcm.samples.len(), 56, "2 blocks decoded, then stop");
    assert_eq!(pcm.loop_end, Some(56));
    assert_eq!(pcm.loop_start, None);
    assert!(!pcm.has_header);
}

const BLOCK_FLAGS: usize = 16 + 1; // byte 1 of the 2nd block

#[test]
fn flag_loop_give_return_value_point() {
    let mut data = vec![0u8; 48];
    data[1] = FLAG_LOOP_START; // block 0: loop start
    data[16 + 1] = FLAG_LOOP_END; // block 1: loop end
    let pcm = audio::decode_vag(&data).expect("valid stream");
    assert_eq!(pcm.loop_start, Some(0));
    assert_eq!(pcm.loop_end, Some(56));
}

#[test]
fn header_vagp_read_back_and_ignored_for_data() {
    let pcm_in = sine(28 * 4, 440.0, 44100.0, 6000.0);
    let vag = audio::encode_vag(&pcm_in, 22050);
    assert_eq!(&vag[0..4], b"VAGp");
    assert_eq!(u32::from_be_bytes([vag[0x0c], vag[0x0d], vag[0x0e], vag[0x0f]]) as usize, 64);
    let pcm = audio::decode_vag(&vag).expect("valid stream");
    assert!(pcm.has_header);
    assert_eq!(pcm.rate, 22050);
    assert_eq!(pcm.samples.len(), 28 * 4);
}

#[test]
fn encoder_decoder_sinus_error_rms_weak() {
    let src = sine(28 * 200, 1000.0, 44100.0, 8000.0);
    let vag = audio::encode_vag(&src, 44100);
    let dec = audio::decode_vag(&vag).expect("valid stream");
    assert_eq!(dec.samples.len(), src.len());
    let e = rms_error(&src, &dec.samples);
    // 4-bit ADPCM, filter 0: step of 2048 for a peak of 8000, so a uniform error
    // of +/- 1024 at worst, i.e. ~590 in RMS. We require < 12% of
    // the amplitude, which proves the waveform is faithfully restored.
    assert!(e < 0.12 * 8000.0, "RMS error {e} too high");
    let peak_src = src.iter().map(|s| (*s as i32).abs()).max().unwrap();
    let peak_dec = dec.samples.iter().map(|s| (*s as i32).abs()).max().unwrap();
    assert!((peak_src - peak_dec).abs() <= 1024, "pic {peak_src} vs {peak_dec}");
    // Correlation > 0.98: the decoded signal follows the source signal.
    let n = src.len() as f64;
    let num: f64 = src.iter().zip(dec.samples.iter()).map(|(a, b)| *a as f64 * *b as f64).sum();
    let na: f64 = src.iter().map(|a| (*a as f64).powi(2)).sum::<f64>().sqrt();
    let count_value: f64 = dec.samples.iter().map(|b| (*b as f64).powi(2)).sum::<f64>().sqrt();
    let corr = num / (na * count_value);
    assert!(corr > 0.98, "correlation {corr} (n={n})");
}

#[test]
fn voice_play_then_s_stop() {
    let src = sine(28 * 2, 1000.0, 44100.0, 4000.0);
    let vag = audio::encode_vag(&src, 44100);
    let mut mx = Mixer::new();
    assert!(mx.key_on(0, &vag, NATIVE_PITCH, (audio::VOL_MAX, audio::VOL_MAX)));
    assert!(mx.is_playing(0));
    assert_eq!(mx.position(0), 0);

    let mut out = vec![0i16; 64]; // 32 frames
    mx.mix(&mut out);
    assert_eq!(mx.position(0), 32, "native pitch = 1 source sample per frame");
    assert!(out.iter().any(|&s| s != 0), "the mix must produce a signal");

    let mut rest = vec![0i16; 4 * 2 * 28];
    mx.mix(&mut rest);
    assert!(!mx.is_playing(0), "non-looping stream: the voice stops");
    // A stopped voice adds nothing any more.
    let mut silence = vec![0i16; 16];
    mx.mix(&mut silence);
    assert!(silence.iter().all(|&s| s == 0));
}

#[test]
fn pitch_change_speed() {
    let src = sine(28 * 8, 1000.0, 44100.0, 4000.0);
    let vag = audio::encode_vag(&src, 44100);
    let mut mx = Mixer::new();
    // double pitch -> twice as fast (4096 * 2).
    assert!(mx.key_on(1, &vag, NATIVE_PITCH * 2, (audio::VOL_MAX, audio::VOL_MAX)));
    let mut out = vec![0i16; 64];
    mx.mix(&mut out);
    assert_eq!(mx.position(1), 64);
    assert_eq!(audio::pitch_to_rate(NATIVE_PITCH), OUT_RATE);
    assert_eq!(audio::pitch_to_rate(NATIVE_PITCH / 2), OUT_RATE / 2);
}

#[test]
fn loop_replay_and_finish_not() {
    let mut vag = audio::encode_vag(&sine(28 * 2, 500.0, 44100.0, 3000.0), 44100);
    // Loop region = blocks 0..1
    vag[48 + 1] = FLAG_LOOP_START;
    vag[48 + 16 + 1] = FLAG_LOOP_END;
    let mut mx = Mixer::new();
    assert!(mx.key_on(2, &vag, NATIVE_PITCH, (audio::VOL_MAX, audio::VOL_MAX)));
    let mut out = vec![0i16; 2 * 200];
    mx.mix(&mut out);
    assert!(mx.is_playing(2), "looping stream: the voice continues");
    assert!(mx.position(2) < 56, "the position stays inside the loop");
}

#[test]
fn mixer_two_voice_write_wav() {
    let dir = std::env::var("TMPDIR").unwrap_or_else(|_| "/tmp".into());
    let path = format!("{dir}/t19_audio_mix.wav");
    let _ = std::fs::remove_file(&path);
    // No sound card on this server: FFX_AUDIO_WAV takes over.
    std::env::set_var("FFX_AUDIO_WAV", &path);
    // This test checks the bit-exact WAV path: disables the regulation
    // (the master clock is active by default, see audio.rs).
    std::env::set_var("FFX_AUDIO_CLOCK", "0");

    let left = audio::encode_vag(&sine(28 * 100, 440.0, 44100.0, 6000.0), 44100);
    let right = audio::encode_vag(&sine(28 * 100, 660.0, 44100.0, 6000.0), 44100);

    let mut mx = Mixer::new();
    assert!(mx.key_on(0, &left, NATIVE_PITCH, (audio::VOL_MAX, 0)));
    assert!(mx.key_on(1, &right, NATIVE_PITCH, (0, audio::VOL_MAX)));
    assert_eq!(mx.active(), 2);

    let mut out = AudioOut::from_env();
    assert!(out.is_active(), "FFX_AUDIO_WAV must enable the output");

    let seconds = 0.25f32;
    let frames = (OUT_RATE as f32 * seconds) as usize;
    let mut buf = vec![0i16; 512];
    let mut done = 0usize;
    while done < frames {
        let n = (frames - done).min(buf.len() / 2);
        mx.mix(&mut buf[..n * 2]);
        out.push(&buf[..n * 2]);
        done += n;
    }
    out.finish();
    assert_eq!(out.frames, frames as u64);
    drop(out);
    std::env::remove_var("FFX_AUDIO_WAV");
    std::env::remove_var("FFX_AUDIO_CLOCK");

    assert!(audio::wav_ok(&path), "invalid WAV header: {path}");
    let raw = std::fs::read(&path).expect("WAV readable");
    let data_len = u32::from_le_bytes([raw[40], raw[41], raw[42], raw[43]]) as usize;
    assert_eq!(data_len, frames * 4, "duration = {frames} 16-bit stereo frames");
    // Amplitude: left voice on the left channel, right voice on the right one.
    let vs: Vec<i16> = raw[44..]
        .chunks_exact(2)
        .map(|c| i16::from_le_bytes([c[0], c[1]]))
        .collect();
    let peak_l = vs.iter().step_by(2).map(|s| (*s as i32).abs()).max().unwrap();
    let peak_r = vs.iter().skip(1).step_by(2).map(|s| (*s as i32).abs()).max().unwrap();
    assert!(peak_l > 4000 && peak_l <= 7000, "left peak {peak_l}");
    assert!(peak_r > 4000 && peak_r <= 7000, "right peak {peak_r}");
    let duration = data_len as f32 / (OUT_RATE as f32 * 4.0);
    assert!((duration - seconds).abs() < 0.001, "duration {duration}");
    println!("WAV: {path} ({duration:.3} s, pic L={peak_l} R={peak_r})");
}

#[test]
fn sdl_absence_panics_not() {
    // On this server there is neither a sound card nor necessarily SDL: open() must
    // return a usable Err, never panic.
    match audio::SdlAudio::open() {
        Ok(_) => println!("SDL2 audio available"),
        Err(e) => println!("no SDL2 output ({e}): continuing without sound"),
    }
    let mut quiet = AudioOut::silent();
    assert!(!quiet.is_active());
    quiet.push(&[0i16; 128]); // must do nothing (128 samples = 64 frames)
    assert_eq!(quiet.frames, 64);
}
