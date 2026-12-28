//! Track opcode bytes (table 0x17500: func_0031D8 to func_0054EC) and advance
//! of the ramps of a track (func_0057A0, func_005BFC).

use crate::state::*;
use crate::notes::step_to;
use crate::driver::Driver;

impl Driver {
    pub(crate) fn byte(&mut self, p: RefTrack) -> u8 {
        let a = self.tracks[usize::from(p)].pos;
        self.tracks[usize::from(p)].pos = a.wrapping_add(1);
        self.m8(a)
    }

    /// func_006118: variable length.
    pub(crate) fn variable(&mut self, p: RefTrack) -> u32 {
        let mut v = 0u32;
        for _ in 0..5 {
            let o = self.byte(p);
            v = (v << 7) | u32::from(o & 0x7F);
            if o & 0x80 == 0 {
                break;
            }
        }
        v
    }

    fn track_mut(&mut self, p: RefTrack) -> &mut Track {
        &mut self.tracks[usize::from(p)]
    }

    /// Ramp started by an opcode: variable duration then a signed value on one byte.
    fn slide(&mut self, p: RefTrack, which: fn(&mut Track) -> &mut Ramp, target_value: fn(i8) -> i32) {
        let mut n = self.variable(p).max(1) as i32;
        let c = target_value(self.byte(p) as i8);
        let r = which(self.track_mut(p));
        r.step = step_to(r.val, c, &mut n);
        r.rest = n;
    }

    /// Overload `k` of the envelope, applied to the voices of the track.
    fn adsr_voice(&mut self, p: RefTrack, mask_value: u32, bits: u32, reg2: bool) {
        for i in 0..VOICE_COUNT {
            if self.voice_value[i].track == Some(p) {
                let a = (self.voice_value[i].adsr & !mask_value) | bits;
                self.voice_value[i].adsr = a;
                let s = self.spu.voice_mut(i);
                if reg2 {
                    s.adsr2 = (a >> 16) as u16;
                } else {
                    s.adsr1 = a as u16;
                }
            }
        }
    }

    /// Pitch of the voices of the track after a bend change (func_0051DC).
    fn maj_bend(&mut self, p: RefTrack) {
        let t = self.tracks[usize::from(p)];
        for i in 0..VOICE_COUNT {
            let v = self.voice_value[i];
            if v.track == Some(p) {
                let base = v.note.wrapping_add(if v.state_value & 3 != 0 { t.transp.val } else { self.transp.val });
                let end_value = i32::from(t.mismatch) + i32::from(t.bend);
                let e = self.ton(v.ton).height_value;
                self.voice_value[i].height_value = self.height_value(base, end_value, e, t.height_end);
                self.voice_value[i].dirty |= 1;
            }
        }
    }

    /// Full setting of an LFO: depth, period, shape; empties the ramps.
    fn lfo_pose(&mut self, p: RefTrack, k: usize) {
        let prof = i32::from(self.byte(p)) << 12;
        let per = match self.byte(p) {
            0 => 256,
            x => i32::from(x),
        };
        let wave = Wave::number_value(self.byte(p));
        let l = &mut self.track_mut(p).lfo[k];
        l.prof = prof;
        l.speed = 0x10_0000 / per;
        l.wave = wave;
        l.depth_rest = 0;
        l.rest_speed = 0;
        if k == 2 {
            l.output = 0;
            l.phase = 0;
            return;
        }
        let l = *l;
        let per_tic = l.speed >> 12;
        let period = if per_tic != 0 { 256 / per_tic } else { 256 };
        for v in self.voice_value.iter_mut().filter(|v| v.track == Some(p)) {
            let f = if k == 0 { &mut v.vib } else { &mut v.trm };
            f.delay_value = l.delay_value;
            f.fade = if l.fade != 0 { period.wrapping_mul(i32::from(l.fade) << 2) } else { 0 };
            f.count_item = 0;
            f.phase = 0;
        }
    }

    /// Opcodes common to the three LFOs: `op` 1 stop, 2 depth, 3 depth glide,
    /// 4 period, 5 period glide, 6 shape.
    fn lfo_code(&mut self, p: RefTrack, k: usize, op: u8) {
        match op {
            1 => self.track_mut(p).lfo[k].wave = Wave::NoneValue,
            2 => {
                let x = i32::from(self.byte(p));
                let l = &mut self.track_mut(p).lfo[k];
                l.depth_rest = 0;
                l.prof = x << 12;
            }
            3 => {
                let mut n = self.variable(p).max(1) as i32;
                let c = i32::from(self.byte(p));
                let l = &mut self.track_mut(p).lfo[k];
                l.depth_step = step_to(l.prof, c, &mut n);
                l.depth_rest = n as i16;
            }
            4 => {
                let x = match self.byte(p) {
                    0 => 256,
                    x => i32::from(x),
                };
                let l = &mut self.track_mut(p).lfo[k];
                l.rest_speed = 0;
                l.speed = 0x10_0000 / x;
            }
            5 => {
                let mut n = self.variable(p).max(1) as i32;
                let x = match self.byte(p) {
                    0 => 256,
                    x => i32::from(x),
                };
                let l = &mut self.track_mut(p).lfo[k];
                l.step_speed = step_to(l.speed, 256 / x, &mut n);
                l.rest_speed = n as i16;
            }
            _ => {
                let o = Wave::number_value(self.byte(p));
                self.track_mut(p).lfo[k].wave = o;
            }
        }
    }

    /// Executes an opcode of track `p` of sequence `s`; `temp`: queue of the measure jump.
    pub(crate) fn code(&mut self, op: u8, s: usize, p: RefTrack, temp: bool) {
        let pi = usize::from(p);
        match op {
            1 => {
                if self.seq[s].flags_value & 0x200 != 0 {
                    self.tracks[pi].dec |= 0x100;
                    let base = usize::from(self.seq[s].base);
                    self.tracks[base].wait_value += 1;
                }
            }
            2 => self.pose_frame_of_reference(s, p),
            3 => self.seq[s].flags_value |= 2,
            4 => {
                let t = self.track_mut(p);
                t.loop_value = (t.loop_value + 1) & 3;
                let k = t.loop_value as usize & 3;
                t.loop_pos[k] = t.pos;
                t.loop_codes[k] = t.codes_count as i16;
                t.loop_cnt[k] = 0;
            }
            5 => {
                let max = match self.byte(p) {
                    0 => 256,
                    x => i16::from(x),
                };
                let t = self.track_mut(p);
                let k = t.loop_value as usize & 3;
                t.loop_cnt[k] = t.loop_cnt[k].wrapping_add(1);
                if t.loop_cnt[k] != max {
                    t.pos = t.loop_pos[k];
                    t.codes_count = t.loop_codes[k] as u16;
                } else {
                    t.loop_value = (t.loop_value - 1) & 3;
                }
            }
            6 => {
                let t = self.track_mut(p);
                let k = t.loop_value as usize & 3;
                t.pos = t.loop_pos[k];
                t.codes_count = t.loop_codes[k] as u16;
            }
            8 => {
                let x = i32::from(self.byte(p));
                self.seq[s].tempo.fixed(x << 12);
            }
            9 | 11 => {
                let mut n = match self.byte(p) {
                    0 => 256,
                    x => i32::from(x),
                };
                let c = self.byte(p);
                let q = &mut self.seq[s];
                let (r, c) = if op == 9 { (&mut q.tempo, i32::from(c)) } else { (&mut q.reverb, i32::from(c as i8)) };
                r.step = step_to(r.val, c, &mut n);
                r.rest = n;
            }
            10 => {
                let x = i32::from(self.byte(p) as i8);
                self.seq[s].reverb.fixed(x << 12);
                self.flags_value |= 4;
            }
            12 => {
                let num = i32::from(self.byte(p));
                let den = i32::from(self.byte(p)).max(1);
                let q = &mut self.seq[s];
                q.position[2] = (192 / den) * num;
                q.position[3] = num | (den << 16);
            }
            13 => self.seq[s].word380 = i32::from(self.byte(p) & 0x1F),
            16 => self.note_en_file(p, temp),
            17..=19 => {
                if op != 19 {
                    let x = self.byte(p);
                    self.track_mut(p).note = x;
                }
                if op != 18 {
                    let x = self.byte(p);
                    self.track_mut(p).velocity = x;
                }
                self.note_en_file(p, temp);
            }
            24..=27 => {
                if op == 25 || op == 26 {
                    let x = self.byte(p);
                    self.track_mut(p).note = x;
                }
                if op == 25 || op == 27 {
                    self.byte(p);
                }
                self.note_end(p, temp);
            }
            32 => {
                let prog = self.byte(p);
                let t = self.tracks[pi];
                if t.bank != 0 {
                    if u32::from(prog) < self.m32(t.bank + 8) {
                        let ton = t.bank.wrapping_add(self.m32(t.bank + 0x20 + 4 * u32::from(prog)));
                        let spu = self.m32(t.bank + 0x10);
                        let t = self.track_mut(p);
                        (t.ton, t.spu_bank, t.adsr) = (ton, spu, [0xFF; 8]);
                    } else {
                        self.track_mut(p).ton = 0;
                        self.seq[s].errors_value |= 1;
                    }
                } else {
                    self.track_mut(p).spu_bank = 0;
                }
                let t = self.track_mut(p);
                (t.no_bank, t.prog) = (16, prog);
            }
            33 => {
                let case = self.byte(p);
                let prog = self.byte(p);
                let b = self.banks.get(usize::from(case)).copied().unwrap_or_default();
                if b.size_value != 0 && b.header != 0 {
                    let ton = b.header.wrapping_add(self.m32(b.header + 0x20 + 4 * u32::from(prog)));
                    let spu = self.m32(b.header + 0x10);
                    let t = self.track_mut(p);
                    (t.ton, t.spu_bank, t.adsr) = (ton, spu, [0xFF; 8]);
                } else {
                    self.track_mut(p).spu_bank = 0;
                }
                let t = self.track_mut(p);
                (t.no_bank, t.prog) = (case, prog);
            }
            34 | 36 => {
                let mut v = i32::from(self.byte(p) as i8) << 19;
                if v > 0 {
                    v += 0x80000 - 0x1000;
                }
                let t = self.track_mut(p);
                if op == 34 { t.vol.fixed(v) } else { t.expr.fixed(v) }
                self.dirty |= 2;
            }
            35 | 37 => {
                let which: fn(&mut Track) -> &mut Ramp =
                    if op == 35 { |t| &mut t.vol } else { |t| &mut t.expr };
                self.slide(p, which, |x| {
                    let v = i32::from(x) << 7;
                    if v > 0 { v + 127 } else { v }
                });
            }
            38 => {
                let v = i32::from(self.byte(p) as i8);
                let t = self.track_mut(p);
                t.pan.fixed((v + 64) << 12);
                if t.lfo[2].wave == Wave::NoneValue {
                    t.lfo[2].output = 0;
                }
                self.dirty |= 2;
            }
            39 => {
                let mut n = self.variable(p).max(1) as i32;
                let v = i32::from(self.byte(p) as i8) + 64;
                let t = self.track_mut(p);
                if t.lfo[2].wave == Wave::NoneValue {
                    t.pan.val = t.pan.val.wrapping_add(t.lfo[2].output << 12);
                    t.lfo[2].output = 0;
                }
                t.pan.step = step_to(t.pan.val, v, &mut n);
                t.pan.rest = n;
            }
            40 => {
                let n = self.variable(p) as i32;
                self.track_mut(p).porta_duration = n;
            }
            41 => {
                let t = self.track_mut(p);
                t.porta_duration = 0;
                t.last_note = -1;
            }
            42 => {
                let t = self.track_mut(p);
                t.dp = (t.dp | 0x80000) & !0x100000;
            }
            43 => self.track_mut(p).dp &= !0x80000,
            44 => {
                let mut n = self.variable(p).max(1) as i32;
                let v = i32::from(self.byte(p) as i8) << 8;
                let t = self.track_mut(p);
                t.porta_step = step_to(0, v, &mut n);
                t.porta_rest = n;
                t.last_note &= !0xFFF;
                self.voice_value.iter_mut().filter(|v| v.track == Some(p)).for_each(|v| v.note &= !0xFFF);
            }
            46 => self.track_mut(p).dp |= 0x200000,
            47 => self.track_mut(p).dp &= !0x200000,
            48 => {
                self.track_mut(p).adsr = [0xFF; 8];
                for i in 0..VOICE_COUNT {
                    if self.voice_value[i].track == Some(p) {
                        let a = self.ton(self.voice_value[i].ton).adsr;
                        self.voice_value[i].adsr = a;
                        self.write_adsr(i, a);
                    }
                }
            }
            49..=56 => {
                let v = self.byte(p);
                let k = usize::from(op - 49);
                self.track_mut(p).adsr[k] = v;
                let v = u32::from(v);
                let (mask_value, bits, reg2) = match k {
                    0 => (0x7F00, v << 8, false),
                    1 => (0xF0, v << 4, false),
                    2 => (0xF, v, false),
                    3 => (0x1FC0_0000, v << 22, true),
                    4 => (0x001F_0000, v << 16, true),
                    5 => (0x8000, (v & 4) << 13, false),
                    6 => (0xE000_0000, (v & 6) << 29, true),
                    _ => (0x0020_0000, (v & 4) << 19, true),
                };
                self.adsr_voice(p, mask_value, bits, reg2);
            }
            57 => {
                let a = u32::from(self.byte(p));
                let b = u32::from(self.byte(p));
                let t = self.track_mut(p);
                (t.adsr[1], t.adsr[2]) = (a as u8, b as u8);
                self.adsr_voice(p, 0xF0, a << 4, false);
                self.adsr_voice(p, 0x0F, b, false);
            }
            60 => {
                let on = self.byte(p) != 0;
                let t = self.track_mut(p);
                t.dv = if on { t.dv | 4 } else { t.dv & !4 };
                for v in self.voice_value.iter_mut().filter(|v| v.track == Some(p)) {
                    v.dv = if on { v.dv | 4 } else { v.dv & !4 };
                }
            }
            61 => self.seq[s].reserved = self.byte(p),
            62 | 63 => {
                let bit = if op == 62 { 0x20 } else { 0x10 };
                let on = self.byte(p) != 0;
                let t = self.track_mut(p);
                t.state_value = if on { t.state_value | bit } else { t.state_value & !bit };
            }
            64 => self.lfo_pose(p, 0),
            65..=70 => self.lfo_code(p, 0, op - 64),
            71 | 79 => {
                let d = self.byte(p);
                let f = self.byte(p);
                let l = &mut self.track_mut(p).lfo[usize::from(op == 79)];
                (l.delay_value, l.fade) = (u16::from(d), i16::from(f));
            }
            72 => self.lfo_pose(p, 1),
            73..=78 => self.lfo_code(p, 1, op - 72),
            80 => self.lfo_pose(p, 2),
            81..=86 => self.lfo_code(p, 2, op - 80),
            88 => {
                let v = self.byte(p) as i8;
                self.track_mut(p).height_end = v;
                self.dirty |= 1;
            }
            89 => {
                let v = self.byte(p) as i8;
                let t = self.track_mut(p);
                t.height_end = t.height_end.wrapping_add(v);
                self.dirty |= 1;
            }
            90 => {
                let v = self.byte(p);
                self.track_mut(p).mismatch = (u16::from(v) << 8) as i16;
            }
            91 => {
                let v = i16::from(self.byte(p) as i8) << 8;
                let t = self.track_mut(p);
                t.mismatch = t.mismatch.wrapping_add(v);
            }
            92 | 93 => {
                if op == 92 {
                    let a = i32::from(self.byte(p));
                    let b = i32::from(self.byte(p));
                    self.track_mut(p).bend_raw = (a + (b << 7) - 8192) as i16;
                } else {
                    let v = self.byte(p);
                    self.track_mut(p).bend_span = v;
                }
                let t = self.track_mut(p);
                t.bend = ((i32::from(t.bend_raw) * i32::from(t.bend_span)) >> 5) as i16;
                self.maj_bend(p);
            }
            96 | 97 | 98 => {
                let (a, b) = if op == 98 { (self.byte(p), self.byte(p)) } else { (0, 0) };
                let t = self.track_mut(p);
                match op {
                    96 => t.dv |= 0x3C00,
                    97 => t.dv = (t.dv & !0x3000) | 0x0C00,
                    _ => {
                        let sending = |x: u8, direct: u32, effect: u32| match x {
                            1 => effect,
                            2 => effect | direct,
                            _ => direct,
                        };
                        t.dv = (t.dv & !0x3C00) | sending(a, 0x400, 0x1000) | sending(b, 0x800, 0x2000);
                    }
                }
                self.maj_dv = true;
            }
            100 | 101 | 104 | 105 => {
                let bit = if op < 104 { 0x200 } else { 0x100 };
                let t = self.track_mut(p);
                t.dv = if op & 1 == 0 { t.dv | bit } else { t.dv & !bit };
                self.maj_dv = true;
            }
            108 => {
                let b = self.byte(p);
                let q = &mut self.seq[s];
                q.noise = match b {
                    0..64 => b,
                    64..96 => (q.noise + (b & 0x1F) + 1) & 0x3F,
                    _ => q.noise.wrapping_add(b & 0x1F).wrapping_sub(32) & 0x3F,
                };
                self.flags_value |= 2;
            }
            // all the other numbers of the table point to the end of the track
            112 => {
                let b = i16::from(self.byte(p) as i8);
                let t = self.track_mut(p);
                t.gap_duration = if b != 0 { t.gap_duration.wrapping_add(b).clamp(-9999, 9999) } else { 0 };
                t.gap_duration2 = 0;
            }
            113 => {
                let b = i16::from(self.byte(p));
                let t = self.track_mut(p);
                t.gap_duration = 0;
                t.gap_duration2 = if b != 0 { t.gap_duration2.wrapping_add(b).clamp(-9999, 9999) } else { 0 };
            }
            120 => {
                let what_value = self.byte(p);
                let v = match self.byte(p) {
                    0 => 256,
                    x => i32::from(x) + 1,
                };
                let t = self.track_mut(p);
                match what_value {
                    1 => (t.random_vol, t.dv) = (v, t.dv | 0x8000),
                    2 => (t.random_pan, t.dv) = (v, t.dv | 0x10000),
                    3 => (t.random_duration, t.dv) = (v, t.dv | 0x20000),
                    4 => (t.random_attack, t.dv) = (v, t.dv | 0x40000),
                    _ => (t.random_height, t.dv) = (v, t.dv | 0x4000),
                }
            }
            121 => {
                let what_value = self.byte(p);
                self.track_mut(p).dv &= !match what_value {
                    1 => 0x8000,
                    2 => 0x10000,
                    3 => 0x20000,
                    4 => 0x40000,
                    _ => 0x4000,
                };
            }
            127 => {}
            _ => self.track_end(s, p, temp),
        }
    }

    /// Opcode 2 (func_0033BC): loop marker, set by track 1.
    fn pose_frame_of_reference(&mut self, s: usize, p: RefTrack) {
        let base = usize::from(self.seq[s].base);
        if usize::from(p) != base + 1 {
            return;
        }
        let tics = if s == 3 { self.tics_jump } else { self.tics_music };
        let delta = 1i32.wrapping_sub(self.tracks[base + 1].wait_value);
        self.seq[s].flags_value |= 1;
        let count_value = usize::from(self.seq[s].count_value);
        let mut markers = vec![FrameOfReference::default(); count_value];
        for (i, r) in markers.iter_mut().enumerate() {
            let t = self.tracks[base + i];
            *r = FrameOfReference { pos: t.pos, wait_value: t.wait_value.wrapping_add(delta), dp: t.dp, note: t.word_note() };
            if i == 1 {
                // the track of the marker resumes after its delay
                let guard_value = self.tracks[base + 1].pos;
                let d = self.variable((base + 1) as RefTrack);
                r.pos = self.tracks[base + 1].pos;
                r.wait_value = r.wait_value.wrapping_add(d as i32);
                self.tracks[base + 1].pos = guard_value;
            } else if i > 1 {
                r.wait_value = t.wait_value.wrapping_sub(tics).wrapping_add(delta);
            }
        }
        let q = &mut self.seq[s];
        q.markers = markers;
        q.rep_actives = i32::from(q.actives);
        q.rep_position = q.position;
        q.rep_position[1] = q.rep_position[1].wrapping_sub(delta);
        q.rep_tempo = q.tempo;
    }

    /// func_0031D8: end of a track, and of the sequence at the last one.
    fn track_end(&mut self, s: usize, p: RefTrack, temp: bool) {
        let pi = usize::from(p);
        self.tracks[pi].dp = 0;
        self.note_end(p, temp);
        self.voice_value.iter_mut().filter(|v| v.track == Some(p)).for_each(|v| v.state_value &= !0x11);
        self.tracks[pi].pos = 0;
        if s == 2 {
            let b = self.tracks[pi].bank;
            if b != 0 {
                let id = self.m16(b + 2) as i16;
                self.lru_bank(1, i32::from(id));
            }
            return;
        }
        self.seq[s].actives = self.seq[s].actives.wrapping_sub(1);
        if self.seq[s].actives == 0 && self.seq[s].flags_value & 1 == 0 {
            self.release_voice(s, false);
            let (ident, bank, heap_value) = (self.seq[s].ident, self.seq[s].bank, self.seq[s].heap_value);
            self.music_lru(1, ident);
            self.lru_bank(4, bank);
            self.seq[s].ident = -1;
            self.seq[s].errors_value = 0;
            self.free_heap(heap_value);
            self.seq[s].heap_value = 0;
            self.seq[s].count_value = 0;
        }
    }

    /// Detaches the voices of the tracks of the sequence; `fast`: short release (stop).
    pub(crate) fn release_voice(&mut self, s: usize, fast: bool) {
        let base = usize::from(self.seq[s].base);
        let end_value = base + usize::from(self.seq[s].count_value);
        for i in 0..VOICE_COUNT {
            let v = &mut self.voice_value[i];
            if v.track.is_some_and(|p| (base..end_value).contains(&usize::from(p))) {
                if fast {
                    let a1 = v.adsr as u16;
                    let a2 = ((v.adsr >> 16) as u16 & !0x1F) | 8;
                    v.state_value &= !0x10;
                    let s = self.spu.voice_mut(i);
                    (s.adsr1, s.adsr2) = (a1, a2);
                }
                v.dv = (v.dv & !0xD) | 2;
                v.track = None;
            }
        }
    }

    /// Ramps common to the music and to the sound effects.
    fn ramps(&mut self, p: RefTrack, dt: i32) {
        let t = &mut self.tracks[usize::from(p)];
        t.age = t.age.wrapping_add(dt);
        let mut dirty = 0;
        for r in [&mut t.vol, &mut t.expr, &mut t.pan] {
            if r.advance_value(dt) {
                dirty |= 2;
            }
        }
        self.dirty |= dirty;
    }

    fn delays_voice(&mut self, i: usize, dt: i32) {
        for f in [&mut self.voice_value[i].vib, &mut self.voice_value[i].trm] {
            if f.delay_value != 0 {
                let n = dt.min(i32::from(f.delay_value));
                f.delay_value = f.delay_value.wrapping_sub(n as u16);
            }
        }
    }

    /// Advance of the portamento; returns the note addition.
    fn porta(&mut self, p: RefTrack, dt: i32) -> Option<i32> {
        let t = &mut self.tracks[usize::from(p)];
        if t.porta_rest == 0 {
            return None;
        }
        let n = dt.min(t.porta_rest);
        t.porta_rest -= n;
        let addition = n.wrapping_mul(t.porta_step);
        t.last_note = t.last_note.wrapping_add(addition);
        self.dirty |= 1;
        Some(addition)
    }

    /// func_0057A0: music track.
    pub(crate) fn advance_track_music(&mut self, p: RefTrack, dt: i32) {
        self.ramps(p, dt);
        if let Some(addition) = self.porta(p, dt) {
            let t = self.tracks[usize::from(p)];
            for i in 0..VOICE_COUNT {
                let v = self.voice_value[i];
                if v.track == Some(p) {
                    let note = v.note.wrapping_add(addition);
                    self.voice_value[i].note = note;
                    let base = note.wrapping_add(if v.state_value & 3 != 0 { t.transp.val } else { self.transp.val });
                    let end_value = i32::from(t.mismatch) + i32::from(t.bend);
                    let e = self.ton(v.ton).height_value;
                    self.voice_value[i].height_value = self.height_value(base, end_value, e, t.height_end);
                }
            }
        }
        self.tracks[usize::from(p)].lfo.iter_mut().for_each(|l| l.advance_value(dt));
        for i in 0..VOICE_COUNT {
            if self.voice_value[i].track == Some(p) {
                self.delays_voice(i, dt);
            }
        }
    }

    /// func_005BFC: sound effect track (fixed voice).
    pub(crate) fn advance_track_sound_effect(&mut self, p: RefTrack, dt: i32) {
        self.ramps(p, dt);
        let i = usize::from(self.tracks[usize::from(p)].voice_value) % VOICE_COUNT;
        let t = &mut self.tracks[usize::from(p)];
        if t.general.advance_value(dt) {
            if t.general.rest == 0 && t.dec & 0x100 != 0 {
                t.pos = 0;
                t.wait_value = 1;
            }
            self.dirty |= 2;
        }
        if t.transp.advance_value(dt) {
            self.dirty |= 1;
        }
        if let Some(addition) = self.porta(p, dt) {
            self.voice_value[i].note = self.voice_value[i].note.wrapping_add(addition);
        }
        if self.dirty & 1 != 0 && self.voice_value[i].ton != 0 {
            let t = self.tracks[usize::from(p)];
            let v = self.voice_value[i];
            let e = self.ton(v.ton).height_value;
            let end_value = i32::from(t.mismatch) + i32::from(t.bend);
            self.voice_value[i].height_value = self.height_value(v.note.wrapping_add(t.transp.val), end_value, e, t.height_end);
        }
        self.tracks[usize::from(p)].lfo.iter_mut().for_each(|l| l.advance_value(dt));
        self.delays_voice(i, dt);
    }
}
