//! Streams: voices read continuously (disc or memory, ADPCM "VS") and movie sound
//! (looped PCM, "ADMA"). func_00C8B0 to 00EF44.
//! Disc and instant transfers: the end-of-DMA callbacks are called right away.

use crate::state::*;
use crate::driver::Driver;

/// Base of a stream's sound buffers: core 1 offset.
const BUFFERS: [u32; 2] = [0, 0x1AF00];
/// Silent loop set at initialization.
const MUTE: u32 = 0x5030;

#[derive(Clone, Copy, Debug, Default)]
pub struct Video {
    /// D_018F80, 018F90, 018F94.
    pub state_value: i32,
    pub active: bool,
    pub mode: i32,
    /// D_019300: resume positions (IOP addresses, high byte = half).
    pub resume_value: [u32; 2],
    /// D_06D2A0.
    pub volume: Ramp,
    /// D_01934C.
    pub size_value: u32,
}
crate::reader::state_fields!(Video: state_value, active, mode, resume_value, volume, size_value);

impl Driver {
    pub(crate) fn voice_stream(&self, k: usize) -> usize {
        k * 24 + (self.stream_value[k].voice_value as usize % 24)
    }

    fn track_voice(&self, k: usize) -> usize {
        self.stream_value[k].track.map_or(0, |p| usize::from(self.tracks[usize::from(p)].voice_value) % VOICE_COUNT)
    }

    fn vol_base(f: &Stream) -> i32 {
        let v = if f.vol_voice != 0 { f.vol_voice } else { 128 };
        v.wrapping_mul(f.vol.val >> 12) >> 7
    }

    /// Volumes (left, right) of a stream voice; `side_value` 1 left only, 2 right only, 0 pan.
    fn stream_volumes(&mut self, k: usize, v: usize, side_value: u8) {
        let f = self.stream_value[k];
        let vol = Self::vol_base(&f);
        let table = |i: usize| (vol.wrapping_mul(i32::from(self.tables.pan[i & 255])) >> 8) as u16;
        let g = if self.mode_output & 4 != 0 {
            [table(128); 2]
        } else {
            match side_value {
                1 => [vol as u16, 0],
                2 => [0, vol as u16],
                _ => {
                    let p = (f.pan.val >> 12) as usize & 0xFF;
                    [table(p), table(p ^ 0xFF)]
                }
            }
        };
        self.spu.voice_mut(v).vol = g;
    }

    /// func_00E0A4: volume of the two voices of a stream.
    pub(crate) fn stream_volume(&mut self, k: usize) {
        if self.stream_value[k].mask_value == 0 {
            return;
        }
        let v = self.voice_stream(k);
        let stereo = self.stream_value[k].flags_value & 1 != 0;
        self.stream_volumes(k, v, if stereo { 1 } else { 0 });
        self.stream_volumes(k, v + 1, if stereo { 2 } else { 0 });
    }

    /// Change of the output mode (func_0107CC, via 00CCCC).
    pub(crate) fn stream_mode_output(&mut self) {
        for k in 0..2 {
            if self.stream_value[k].mask_value != 0 {
                let v = self.voice_stream(k);
                self.stream_volumes(k, v, 1);
                if self.stream_value[k].flags_value & 1 != 0 {
                    self.stream_volumes(k, v + 1, 2);
                }
            }
        }
    }

    /// func_00CDFC.
    fn stream_voice_rule(&mut self, k: usize, v: usize, side_value: u8, start_data: u32) {
        self.stream_volumes(k, v, side_value);
        let f = self.stream_value[k];
        let s = self.spu.voice_mut(v);
        s.height_value = f.height_value;
        s.ssa = start_data;
        s.lsax = if f.initial_blocks >= 2 { start_data } else { MUTE };
        (s.adsr1, s.adsr2) = (0x00FF, 0x1FC8);
    }

    /// Transfer of a piece of the stream's data to the sound memory.
    fn stream_send(&mut self, de: u32, to_value: u32, n: u32) {
        let a = (de as usize).min(self.memory.len());
        let b = (a + n as usize).min(self.memory.len());
        self.spu.write_value(to_value, &self.memory[a..b]);
    }

    fn stream_count(&mut self, k: usize) {
        let f = &mut self.stream_value[k];
        let step = if f.flags_value & 1 != 0 { 2 } else { 1 };
        f.word48 = f.word48.wrapping_add(step as i32);
        f.slice_value = f.slice_value.wrapping_add(step);
        if f.slice_value > f.slices.wrapping_sub(1) {
            f.slice_value = 0;
        }
    }

    /// func_00CBB4: two consecutive sound effect tracks for stream 1.
    fn stream_tracks(&mut self) -> bool {
        let Some(k) = self.tracks_for_stream(2) else { return false };
        self.stream_value[1].track = Some(k as RefTrack);
        let base = usize::from(self.seq[2].base);
        for j in 0..2 {
            let i = usize::from(self.tracks[k + j].voice_value) % VOICE_COUNT;
            self.tracks[k + j].state_value |= 2;
            let v = &mut self.voice_value[i];
            v.track = None;
            v.state_value = 2;
            v.dv &= !13;
            v.adsr = (v.adsr & !0x1F_0000) | 4;
        }
        self.stream_value[1].voice_value = (k - base) as i32;
        true
    }

    /// func_00D014: `source` 0 disc, 1 game buffer, 2 voice bank in memory.
    fn stream_start(&mut self, source: i32, h: u32) {
        let k = usize::from(source < 2);
        self.clear_busy(20);
        self.pose_busy(if k == 0 { 21 } else { 22 });
        if k == 1 {
            if !self.stream_tracks() {
                return;
            }
        } else {
            self.stream_value[0].track = Some(TRACK_STREAM as RefTrack);
            for i in [22, 23] {
                let v = &mut self.voice_value[i];
                v.track = None;
                v.state_value = 2;
                v.dv &= !0xD;
                v.adsr = (v.adsr & !0x1F_0000) | 4;
            }
            self.stream_value[0].voice_value = 22;
        }
        let voice_value = self.stream_value[k].voice_value as u32;
        let mask_value = (1u32 << voice_value) | (1 << (voice_value + 1));
        for j in 0..2 {
            let s = self.spu.voice_mut(k * 24 + voice_value as usize + j);
            s.adsr2 = (s.adsr2 & 0xFFE0) | 4;
        }
        self.spu.key_off(k, mask_value);
        self.video_stop(false);
        self.spu.adma_stop(k);
        self.transfers[k] = Default::default();
        let flags_value = self.m32(h + 4) | if self.reverb_stream { 0x100 } else { 0 };
        let blocks = self.m32(h + 0xC);
        let vol = self.m32(h + 0x14) & 0x7F;
        let height_value = self.m16(h + 0x10);
        let f = &mut self.stream_value[k];
        f.source = source;
        f.flags_value = flags_value;
        f.data_value = h;
        f.initial_blocks = blocks;
        f.blocks = blocks;
        f.vol_voice = if vol != 0 { vol as i32 + 1 } else { 128 };
        f.mask_value = mask_value;
        f.slice_value = 0;
        f.height_value = height_value;
        self.spu.key_off(k, mask_value);
        let base = BUFFERS[k];
        let stereo = flags_value & 1 != 0;
        self.half[k] = if stereo { 1 } else { 17 };
        self.stream_send(h, base + 0x5100, if stereo { 0x1000 } else { 0x800 });
        self.stream_count(k);
        // end-of-transfer callback (func_00D5EC / 00D6B4)
        let v = k * 24 + voice_value as usize;
        if stereo {
            self.stream_voice_rule(k, v, 1, base + 0x5120);
            self.stream_voice_rule(k, v + 1, 2, base + 0x5920);
            self.stream_launch(k, 0x1000);
        } else {
            self.stream_voice_rule(k, v, 0, base + 0x5120);
            self.stream_voice_rule(k, v + 1, 0, base + 0x5120);
            self.stream_launch(k, 0x800);
        }
    }

    /// func_00D3A0: switches then key-on of the voices of the stream.
    fn stream_launch(&mut self, k: usize, advance_value: u32) {
        let f = self.stream_value[k];
        if f.mask_value == 0 {
            return;
        }
        self.stream_value[k].data_value = f.data_value.wrapping_add(advance_value);
        let t = &mut self.transfers[k];
        t.action = 1;
        if f.initial_blocks < 2 {
            t.end_value = 1;
        }
        let c = &mut self.spu.cores[k];
        c.vmixl |= f.mask_value;
        c.vmixr |= f.mask_value;
        let dv = if f.flags_value & 0x100 != 0 {
            c.vmixel |= f.mask_value;
            c.vmixer |= f.mask_value;
            0x3C00
        } else {
            c.vmixel &= !f.mask_value;
            c.vmixer &= !f.mask_value;
            0x0C00
        };
        c.pmon &= !f.mask_value;
        c.non &= !f.mask_value;
        let i = self.track_voice(k);
        for j in [i, (i + 1) % VOICE_COUNT] {
            self.voice_value[j].dv = dv;
        }
        self.spu.key_on(k, f.mask_value);
    }

    /// func_00C938: stops the streams of the mask.
    pub(crate) fn stream_stop(&mut self, mask_value: u32, discret: bool) {
        for k in 0..2 {
            if mask_value & (1 << k) == 0 {
                continue;
            }
            self.transfers[k].action = 0;
            let f = self.stream_value[k];
            if f.mask_value != 0 {
                self.spu.key_off(k, f.mask_value);
                if k == 1 {
                    self.read_in_course = false;
                }
                let v = self.voice_stream(k);
                self.spu.voice_mut(v).lsax = MUTE;
                self.spu.voice_mut(v + 1).lsax = MUTE;
                let i = self.track_voice(k);
                self.voice_value[i].state_value = 0;
                self.voice_value[(i + 1) % VOICE_COUNT].state_value = 0;
                if k == 1 {
                    if let Some(p) = f.track {
                        for j in 0..2 {
                            self.tracks[usize::from(p) + j].state_value &= !2;
                        }
                    }
                }
                self.stream_value[k].mask_value = 0;
                if !discret {
                    self.status(5 + k, self.stream_value[k].mask_value as i32);
                }
            }
            self.clear_busy(21 + k as u32);
        }
    }

    /// func_00D818: fills the half of the buffer that has just been played.
    fn stream_fill(&mut self, k: usize) {
        let f = self.stream_value[k];
        if f.mask_value == 0 {
            return;
        }
        let header = f.data_value;
        if f.source == 0 {
            self.stream_count(k);
        }
        let mut t = self.transfers[k];
        self.stream_send(f.data_value, t.spu_g, t.size_value);
        if t.end_value == 0 {
            self.stream_value[k].lu = self.m32(header + 8);
        }
        t.action = 1;
        let slice_value = self.stream_value[k].slice_value;
        let f = &mut self.stream_value[k];
        f.data_value = f.data_value.wrapping_add(t.size_value);
        if f.source == 0 && slice_value == 0 {
            f.data_value = f.start_data;
        }
        t.spu_g = t.spu_g.wrapping_add(32);
        t.spu_d = t.spu_d.wrapping_add(32);
        if t.end_value != 0 {
            t.action = 2;
            (t.spu_g, t.spu_d) = (MUTE, MUTE);
        } else {
            let rest = self.m32(header + 0xC);
            if rest < 2 || rest >= self.stream_value[k].blocks {
                t.end_value = 1;
                if self.stream_value[k].source == 0 {
                    self.stream_lsn = 0;
                }
            }
            self.stream_value[k].blocks = rest;
        }
        self.transfers[k] = t;
        let v = self.voice_stream(k);
        self.spu.voice_mut(v).lsax = t.spu_g;
        self.spu.voice_mut(v + 1).lsax = t.spu_d;
        // reading of the next half of the disc buffer
        let f = self.stream_value[k];
        if t.end_value == 0 && f.source == 0 && f.slice_value & 7 == 0 && self.stream_lsn != 0 {
            let dest = self.stream_buffer.wrapping_add((f.slice_value ^ 8) << 11);
            self.read_disc(self.stream_lsn, f.pos_disc, dest, 0x4000);
            self.stream_value[k].pos_disc = f.pos_disc.wrapping_add(0x4000);
        }
    }

    /// func_00DAC4: has a stream voice just reached the start of its loop?
    pub(crate) fn stream_watch(&mut self) {
        let mut mask_value = 0;
        for k in 0..2 {
            if self.stream_value[k].mask_value != 0 {
                let s = self.spu.voice_value(self.voice_stream(k));
                let width_value = if s.lsax != MUTE { 0x7E0 } else { 0x20 };
                if s.nax >= s.lsax && s.nax < s.lsax + width_value {
                    mask_value |= 1 << k;
                }
            }
        }
        for k in 0..2 {
            if mask_value & (1 << k) != 0 && self.transfers[k].action == 1 {
                let b = BUFFERS[k];
                let m = self.half[k];
                let t = &mut self.transfers[k];
                (t.spu_g, t.spu_d, t.size_value) = match m {
                    0 => (b + 0x5100, b + 0x5900, 0x1000),
                    1 => (b + 0x6100, b + 0x6900, 0x1000),
                    16 => (b + 0x5100, b + 0x5100, 0x800),
                    _ => (b + 0x6100, b + 0x6100, 0x800),
                };
                self.half[k] ^= 1;
            }
        }
        for k in 0..2 {
            if mask_value & (1 << k) != 0 {
                match self.transfers[k].action {
                    1 => self.stream_fill(k),
                    2 => self.stream_stop(1 << k, false),
                    _ => {}
                }
            }
        }
    }

    /// func_00DDA0: opens a disc stream (sector `lsn`, resume at `sector_value`).
    pub(crate) fn open_stream(&mut self, lsn: u32, sector_value: u32) {
        self.stream_stop(2, false);
        self.read_in_course = true;
        let t = self.stream_buffer;
        self.write32(t, 0);
        self.stream_lsn = lsn;
        self.stream_value[1].pos_disc = sector_value << 11;
        self.clear_busy(20);
        self.tasks.push(crate::driver::Task::FirstRead);
    }

    /// Thread 0x14BA4: first read of the stream.
    pub(crate) fn stream_first_read(&mut self) {
        let t = self.stream_buffer;
        self.read_disc(self.stream_lsn, 0, t, 0x8000);
        self.read_in_course = false;
        self.counter = self.counter.wrapping_add(1);
        self.pose_busy(20);
    }

    fn stream_initialise(&mut self, k: usize, start_data: u32, source: i32, pan: i32, vol: i32) {
        let f = &mut self.stream_value[k];
        f.position = 10000;
        f.slice_value = u32::MAX;
        f.lu = 0;
        f.slices = 16;
        f.flags_value = 0;
        f.start_data = start_data;
        f.word40 = if source == 0 { 0x8000 } else { 0 };
        f.word48 = 0;
        f.vol.val = if vol != 0 { (((vol + 1) << 7) - 1) << 12 } else { 0 };
        f.vol.rest = 0;
        f.pan.val = (pan + 64) << 12;
        f.pan.rest = 0;
        if source == 0 {
            f.pos_disc = f.pos_disc.wrapping_add(0x8000);
        } else {
            f.pos_disc = 0;
        }
    }

    fn est_vs(&self, a: u32) -> bool {
        self.m8(a) == b'V' && self.m8(a + 1) == b'S'
    }

    /// func_00DEE4: disc voice (after `open_stream`).
    pub(crate) fn voice_disc(&mut self, pan: i32, vol: i32) {
        self.clear_error(22);
        if self.read_in_course {
            self.error_value(20);
        } else {
            self.clear_error(20);
            let t = self.stream_buffer;
            if self.est_vs(t) {
                self.clear_error(21);
                self.stream_initialise(1, t, 0, pan, vol);
                self.stream_start(0, t);
            } else {
                self.error_value(21);
            }
        }
        self.status(6, self.stream_value[1].mask_value as i32);
    }

    /// func_00E54C: voice sent by the game into the buffer 0x6D3F0.
    pub(crate) fn voice_buffer_value(&mut self, idx: i32, pan: i32, vol: i32) {
        let a = self.video_buffer + ((idx as u32 & 1) << 16);
        if self.est_vs(a) {
            self.stream_stop(2, true);
            self.stream_initialise(1, a, 1, pan, vol);
            self.stream_start(1, a);
        }
        self.status(6, self.stream_value[1].mask_value as i32);
    }

    /// func_00E6D0: voice `idx` of the voice bank of the buffer 0x9E3F0.
    pub(crate) fn voice_bank(&mut self, idx: i32, pan: i32, vol: i32) {
        let t = self.voice_buffer;
        let a = t.wrapping_add(self.m32(t.wrapping_add((idx as u32).wrapping_mul(4))));
        if self.est_vs(a) {
            self.stream_stop(1, true);
            self.stream_initialise(0, a, 2, pan, vol);
            self.stream_start(2, a);
        }
        self.status(5, self.stream_value[0].mask_value as i32);
    }

    /// func_00E394: pause or resume of a stream.
    pub(crate) fn stream_pause(&mut self, k: usize, pause: bool) {
        if self.stream_value[k].mask_value == 0 {
            return;
        }
        self.activity += 1;
        let i = self.track_voice(k);
        let height_value = self.stream_value[k].height_value;
        for j in [i, (i + 1) % VOICE_COUNT] {
            let dv = &mut self.voice_value[j].dv;
            *dv = if pause { *dv | 8 } else { *dv & !8 };
            let s = self.spu.voice_mut(j);
            (s.adsr1, s.adsr2, s.height_value) = if pause { (0x7FFF, 0x5FFF, 0) } else { (0x00FF, 0x1FC8, height_value) };
        }
    }

    // ---- videos ----

    fn core_master(&self) -> usize {
        ((self.video.mode >> 1) ^ 1) as usize & 1
    }

    /// func_00E858: state of the video towards the EE.
    fn video_status(&mut self) {
        let e = self.spu.adma_state(self.core_master());
        self.status(4, self.video.state_value);
        self.status(8, self.video.volume.val >> 12);
        self.status(9, e as i32);
    }

    /// func_00E930: half buffer consumed (`crossed`: cores concerned).
    pub(crate) fn video_half_buffer(&mut self, crossed: u32) {
        if self.video.active && crossed & (1 << self.core_master()) != 0 {
            let e = self.spu.adma_state(self.core_master());
            self.video.state_value = (self.video.state_value & !1) | (e >> 24) as i32;
            self.video_status();
        }
    }

    pub(crate) fn video_state_block(&self) -> u32 {
        self.spu.adma_state(self.core_master())
    }

    /// func_00EB80.
    pub(crate) fn video_start(&mut self, mode: i32) {
        self.spu.adma_stop(0);
        self.spu.adma_stop(1);
        self.video.mode = mode;
        let t = self.video.size_value;
        for k in [0usize, 1] {
            if mode & (2 >> k) == 0 {
                continue;
            }
            let (start_data, n) = if k == 0 { (self.video_buffer + t, t * 2) } else { (self.video_buffer, t) };
            let r = self.video.resume_value[k];
            if k == 0 || mode & 2 == 0 {
                self.video.state_value = (r >> 24) as i32;
            }
            let r = r & 0x00FF_FFFF;
            self.video.resume_value[k] = r;
            self.spu.adma_start(k, start_data, n, true);
            if r > start_data && r - start_data < n {
                self.spu.cores[k].adma.pos = r - start_data;
            }
            if k == 1 {
                let v = (self.video.volume.val >> 12) as u16;
                self.spu.cores[1].bvol = [v; 2];
            }
        }
        self.video.active = true;
        self.video_status();
        self.pose_busy(23);
    }

    /// func_00E9A0: stops the sound of the video and keeps where it was.
    pub(crate) fn video_stop(&mut self, guard_value: bool) {
        if self.video.active {
            self.spu.cores[1].bvol = [0; 2];
            let t = self.video.size_value;
            let bases = [self.video_buffer + t, self.video_buffer];
            let limits_value = [t * 3, t];
            for k in 0..2 {
                let a = &self.spu.cores[k].adma;
                let pos = if a.active_value { a.address_value + a.pos } else { bases[k] };
                self.spu.adma_stop(k);
                let mut d = pos.wrapping_sub(bases[k]) & !0x3FF;
                if d >= limits_value[k] {
                    d = 0;
                }
                self.video.resume_value[k] = bases[k] + d;
            }
            self.video.state_value = (self.video.resume_value[usize::from(self.video.mode & 2 == 0)] >> 24) as i32;
            self.status(4, 0);
        }
        self.video.active = false;
        self.clear_busy(23);
        if !guard_value {
            self.video.state_value = 0;
        }
        self.video_status();
    }

    /// func_00EECC and 00EF44: volume of the video (immediate if `duration` is zero).
    pub(crate) fn video_volume(&mut self, duration: i32, vol: i32) {
        let v = if vol != 0 { ((vol + 1) << 8) - 1 } else { 0 };
        if duration == 0 {
            self.video.volume.fixed(v << 12);
            if self.video.active {
                self.spu.cores[1].bvol = [v as u16; 2];
            }
        } else {
            let target_value = (v << 12) | 0x800;
            self.video.volume.step = target_value.wrapping_sub(self.video.volume.val) / duration;
            self.video.volume.rest = duration;
        }
    }

    /// func_00EE60.
    pub(crate) fn video_fade(&mut self) {
        let v = &mut self.video.volume;
        v.rest -= 1;
        v.val = v.val.wrapping_add(v.step);
        if self.video.active {
            let g = (self.video.volume.val >> 12) as u16;
            self.spu.cores[1].bvol = [g; 2];
        }
    }
}
