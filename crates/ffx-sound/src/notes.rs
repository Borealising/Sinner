//! Logical voices: allocation, volumes, vibrato, start and stop of notes
//! (func_0012D8 to func_002E70 of the driver).

use crate::state::*;
use crate::driver::Driver;

/// Entry of the note queue (table @0x19314: 0..48 fixed voices, 48..96, 96..144).
#[derive(Clone, Copy, Debug, Default)]
pub struct NoteEnFile {
    pub track: Option<RefTrack>,
    pub word_value: [u8; 4],
}
crate::reader::state_fields!(NoteEnFile: track, word_value);

/// Pitch of a WD bank (32 bytes).
#[derive(Clone, Copy, Debug, Default)]
pub struct Ton {
    pub flags_value: u32,
    pub ssa: u32,
    pub lsa: u32,
    pub adsr: u32,
    pub height_value: i32,
    pub key_max: i8,
    pub vel_max: u8,
    pub vol: u8,
    pub pan: u8,
    pub reverb: i8,
}

/// func_002CC0: step of a ramp from `cur` (20.12) towards `target_value` in `n` ticks; `n` = 0 if useless.
pub fn step_to(cur: i32, target_value: i32, n: &mut i32) -> i32 {
    let c = cur >> 12;
    if target_value != c && *n != 0 {
        (target_value.wrapping_sub(c).wrapping_shl(12) | 0x800) / *n
    } else {
        *n = 0;
        0
    }
}

impl Driver {
    pub(crate) fn ton(&self, a: u32) -> Ton {
        Ton {
            flags_value: self.m32(a),
            ssa: self.m32(a + 4),
            lsa: self.m32(a + 8),
            adsr: self.m32(a + 12),
            height_value: self.m32(a + 16) as i32,
            key_max: self.m8(a + 20) as i8,
            vel_max: self.m8(a + 21),
            vol: self.m8(a + 22),
            pan: self.m8(a + 23),
            reverb: self.m8(a + 24) as i8,
        }
    }

    /// func_009330: pseudo-random sequence of the table 0x18C70.
    pub(crate) fn random_value(&mut self) -> u8 {
        let v = self.tables.random_value[usize::from(self.random_no)];
        self.random_no = self.random_no.wrapping_add(1);
        v
    }

    /// LFO waveforms (func_002FEC to func_003190), from -0x10000 to 0x10000.
    pub(crate) fn wave(&self, o: Wave, x: i32) -> i32 {
        let sinus = |x: i32| {
            let v = self.tables.sinus[(x & 0x1FF) as usize];
            if x & 0x200 != 0 { -v } else { v }
        };
        let triangle = |x: i32| {
            let v = (x & 0xFF) << 8;
            match (x >> 8) & 3 {
                3 => v - 0x10000,
                2 => -v,
                1 => 0x10000 - v,
                _ => v,
            }
        };
        let square = |x: i32| if x & 0x200 != 0 { -0x10000 } else { 0x10000 };
        let random = |i: i32| i32::from(self.tables.random_value[(i & 0xFF) as usize] as i8) << 8;
        match o {
            Wave::NoneValue => 0,
            Wave::Sinus => sinus(x),
            Wave::Triangle => triangle(x),
            Wave::Saw => ((x << 22) >> 24) << 8,
            Wave::Square => square(x),
            Wave::Random => random(x >> 8),
            Wave::SinusDec => sinus(x ^ 0x200),
            Wave::TriangleDec => triangle(x ^ 0x200),
            Wave::SawInv => (((!x) << 22) >> 24) << 8,
            Wave::SquareDec => square(x ^ 0x200),
            Wave::RandomDec => random((x >> 8) ^ 0x40),
        }
    }

    /// func_001140: voice for a track (fixed voice, free, otherwise the weakest).
    pub(crate) fn allocate_voice(&mut self, p: RefTrack) -> Option<usize> {
        let t = &self.tracks[usize::from(p)];
        let v = if t.state_value & 0x11 != 0 {
            let i = usize::from(t.voice_value) % VOICE_COUNT;
            (t.state_value & 1 != 0 || self.voice_value[i].track.is_none_or(|q| q == p)).then_some(i)
        } else {
            let depart = if t.state_value & 0x20 != 0 { 0 } else { usize::from(self.seq[self.seq_short].reserved) };
            let mut best = None;
            let mut mini = 0x7FFF;
            let mut free_data = None;
            for i in depart.min(VOICE_COUNT - 1)..VOICE_COUNT {
                let env = i32::from(self.voice_value[i].env);
                if env <= 0 {
                    free_data = Some(i);
                    break;
                }
                if env < mini {
                    best = Some(i);
                    mini = env;
                }
            }
            free_data.or_else(|| {
                self.seq[self.seq_short].errors_value |= 2;
                best
            })
        };
        if let Some(i) = v {
            self.voice_value[i].env = 0x7FFF;
        }
        v
    }

    /// func_0012D8: reading of the envelopes, loops in stream (pitch 0x10).
    pub(crate) fn reading_envelopes(&mut self) {
        for i in 0..VOICE_COUNT {
            let v = &self.voice_value[i];
            if v.state_value & 0x13 != 0 {
                self.voice_value[i].env = 0x7FFF;
            } else if v.env > 0 {
                let env = self.spu.voice_value(i).env as i16;
                self.voice_value[i].env = env;
                if env <= 0 {
                    self.voice_value[i].track = None;
                } else if self.ton(self.voice_value[i].ton).flags_value & 0x10 != 0 {
                    let s = self.spu.voice_mut(i);
                    let next_here = s.lsax + 0x2000;
                    if s.nax >= s.lsax && s.nax < next_here {
                        s.lsax = next_here;
                    }
                }
            }
        }
    }

    /// func_0013E4: SPU pitch of a note (note 20.12 >> 12 in 1/256 of a semitone).
    pub(crate) fn height_value(&self, note: i32, end_value: i32, gap_tone: i32, bend: i8) -> i32 {
        let mut x = (note >> 12).wrapping_add(end_value).wrapping_add(gap_tone >> 16);
        let mut octave = 0i32;
        while x < 0 {
            x += 3072;
            octave -= 1;
        }
        let half_value = (x >> 8) & 0x7F;
        let frac = (x & 0xFF) as usize;
        octave += half_value / 12;
        let g = self.tables.scale_notes[(half_value % 12) as usize];
        // MIPS shift: 5 low bits
        let mut h = ((g >> ((10 - octave) as u32 & 31)).wrapping_mul(self.tables.end_value[frac]) >> 16) as i32;
        if bend > 0 {
            h += h.wrapping_mul(i32::from(bend) + 1) >> 7;
        } else if bend < 0 {
            h = h.wrapping_mul(i32::from(bend as u8)) >> 8;
        }
        h
    }

    /// func_0014B4: left and right volumes of a voice.
    pub(crate) fn write_volume(&mut self, i: usize, mvol: i32) {
        let v = self.voice_value[i];
        let Some(p) = v.track else { return };
        let s = self.tracks[usize::from(v.source)];
        let t = self.tracks[usize::from(p)];
        let ton = self.ton(v.ton);
        let un_de_plus = |x: i32| if x != 0 { x + 1 } else { 0 };
        let mut vol = un_de_plus(mvol);
        vol = vol.wrapping_mul((s.expr.val as u32 >> 12) as i32 + 1) >> 9;
        if v.velocity != 0 {
            vol = vol.wrapping_mul(i32::from(v.velocity) + 1) >> 7;
        }
        vol = vol.wrapping_mul(un_de_plus(t.general.val >> 12)) >> 7;
        vol = vol.wrapping_mul(s.vol.val >> 12) >> 14;
        vol = vol.wrapping_mul(un_de_plus(i32::from(ton.vol & 0x7F))) >> 7;
        let trm = t.lfo[1];
        if trm.wave != Wave::NoneValue && v.trm.delay_value == 0 {
            let prof = vol.wrapping_mul(un_de_plus(trm.prof >> 12));
            let mut d = (prof >> 8).wrapping_mul(self.wave(trm.wave, (v.trm.phase >> 12) as i32)) >> 16;
            let f = &mut self.voice_value[i].trm;
            if f.fade != 0 {
                d = d.wrapping_mul(f.count_item) / f.fade;
                f.count_item += 1;
                if f.count_item >= f.fade {
                    f.fade = 0;
                }
            }
            f.phase = f.phase.wrapping_add(trm.speed as u32);
            vol = vol.wrapping_add(d).clamp(-0x4000, 0x3FFF);
        }
        let pan = if self.mode_output & 4 != 0 {
            128
        } else if v.dv & 0xC0 != 0 {
            if v.dv & 0x40 != 0 { 64 } else { 191 }
        } else {
            let mut pan = if ton.pan & 0x80 != 0 {
                let p = i32::from(ton.pan & 0x7F) + 64;
                if p == 0 { 128 } else { p }
            } else {
                (s.pan.val as u32 >> 12) as i32
            };
            if v.random_pan != 0 {
                pan = pan.wrapping_add(pan.wrapping_mul(v.random_pan) >> 7);
            }
            pan.wrapping_add(t.lfo[2].output).clamp(0, 255)
        };
        if v.random_vol != 0 {
            vol = vol.wrapping_add(vol.wrapping_mul(v.random_vol) >> 7).clamp(-0x4000, 0x3FFF);
        }
        let reg = |g: u16| {
            let x = (vol.wrapping_mul(i32::from(g)) >> 8) & 0x7FFF;
            ((x >> 1) | (x & 0x4000)) as u16
        };
        let registers = [reg(self.tables.pan[pan as usize & 255]), reg(self.tables.pan[!pan as usize & 255])];
        self.spu.voice_mut(i).vol = registers;
    }

    /// func_001810: pitch of a voice with vibrato.
    pub(crate) fn write_height(&mut self, i: usize) {
        let v = self.voice_value[i];
        let Some(p) = v.track else { return };
        let t = self.tracks[usize::from(p)];
        let vib = t.lfo[0];
        let mut addition = 0i32;
        if vib.wave != Wave::NoneValue && v.vib.delay_value == 0 {
            let prof = vib.prof >> 12;
            let ampli = if prof < 128 { (prof + 1) << 1 } else { ((prof & 0x7F) + 1) * 24 };
            let end_value = ampli + i32::from(t.mismatch) + i32::from(t.bend);
            let note = v.note.wrapping_add(if v.state_value & 3 != 0 { t.transp.val } else { self.transp.val });
            let ton = self.ton(v.ton);
            let mut x = self.height_value(note, end_value, ton.height_value, t.height_end).wrapping_sub(v.height_value);
            x = x.wrapping_mul(self.wave(vib.wave, (v.vib.phase >> 12) as i32)) >> 16;
            let f = &mut self.voice_value[i].vib;
            if f.fade != 0 {
                x = x.wrapping_mul(f.count_item) / f.fade;
                f.count_item += 1;
                if f.count_item >= f.fade {
                    f.fade = 0;
                }
            }
            addition = if x < 0 { x >> 1 } else { x };
            f.phase = f.phase.wrapping_add(vib.speed as u32);
        }
        let h = addition.wrapping_add(v.height_value).wrapping_add(v.random_height) & 0x3FFF;
        self.spu.voice_mut(i).height_value = h as u16;
    }

    /// func_0019D0: switches (noise, modulation, bus) of the two cores.
    pub(crate) fn write_switches(&mut self) {
        for c in 0..2 {
            let mut m = [0u32; 6];
            for i in 0..24 {
                let dv = self.voice_value[c * 24 + i].dv;
                let bit = 1u32 << i;
                if dv & 0x100 != 0 {
                    m[0] |= bit;
                }
                if dv & 0x200 != 0 && dv & 0x10 == 0 {
                    m[1] |= bit;
                }
                if dv & 0x28 == 0 {
                    for (k, mask_value) in [0x400, 0x800, 0x1000, 0x2000].into_iter().enumerate() {
                        if dv & mask_value != 0 {
                            m[2 + k] |= bit;
                        }
                    }
                }
            }
            let s = &mut self.spu.cores[c];
            // libsd: 0x14 = noise, 0x13 = pitch modulation (the C names the masks backwards)
            s.non = m[0];
            s.pmon = m[1];
            s.vmixl = m[2];
            s.vmixr = m[3];
            s.vmixel = m[4];
            s.vmixer = m[5];
        }
    }

    /// func_001C70: pitch of a program depending on the note and the velocity.
    pub(crate) fn choose_tone(&self, mut a: u32, note: i8, vel: i8) -> u32 {
        if self.ton(a).flags_value & 0x30000 != 0 {
            let next_value = |p: &Driver, a: u32| a + if p.ton(a).flags_value & 1 != 0 { 64 } else { 32 };
            for _ in 0..256 {
                let t = self.ton(a);
                if t.flags_value & 0x200 != 0 || note <= t.key_max {
                    break;
                }
                a = next_value(self, a);
            }
            let key_value = self.ton(a).key_max;
            for _ in 0..256 {
                let t = self.ton(a);
                if t.flags_value & 0x200 != 0 || i16::from(vel) <= i16::from(t.vel_max) || key_value != t.key_max {
                    break;
                }
                a = next_value(self, a);
            }
        }
        a
    }

    /// func_001D20: start of a note on voice `i`.
    fn depart_note(&mut self, p: RefTrack, i: usize, word_value: [u8; 4], kon: &mut [u32; 2]) {
        let pi = usize::from(p);
        let ton = self.ton(self.voice_value[i].ton);
        let note = word_value[0] as i8;
        {
            let t = &mut self.tracks[pi];
            let v = &mut self.voice_value[i];
            v.track = Some(p);
            if t.porta_duration != 0 && t.last_note >= 0 {
                t.last_note &= !0xFFF;
                v.note = t.last_note;
                t.porta_rest = t.porta_duration;
                t.porta_step = step_to(0, (i32::from(note) << 8) - (t.last_note >> 12), &mut t.porta_rest);
            } else {
                t.last_note = i32::from(note) << 20;
                v.note = if ton.flags_value & 0x20000 != 0 { i32::from(ton.key_max) << 20 } else { i32::from(note) << 20 };
            }
        }
        let t = self.tracks[pi];
        let dta = self.ton(t.ton).adsr;
        {
            let v = &mut self.voice_value[i];
            v.source = p;
            (v.note_on, v.velocity, v.state_value) = (word_value[0], word_value[1] as i8, word_value[2]);
            v.adsr = dta;
            v.dv = t.dv;
            if ton.reverb != 0 {
                v.dv &= !0x3C00;
                v.dv |= if ton.reverb == 1 { 0x3000 } else { 0x3C00 };
            }
        }
        self.flags_value |= 1;
        let end_value = i32::from(t.mismatch) + i32::from(t.bend);
        let v = self.voice_value[i];
        let n = v.note.wrapping_add(if v.state_value & 3 != 0 { t.transp.val } else { self.transp.val });
        self.voice_value[i].height_value = self.height_value(n, end_value, ton.height_value, t.height_end);
        let lfo = t.dp & 0x100000 == 0
            || if t.state_value & 0x11 != 0 { t.dp & 0x280000 == 0 } else { t.dp & 0x80000 == 0 };
        if lfo {
            for (k, l) in t.lfo[..2].iter().enumerate() {
                if l.wave == Wave::NoneValue {
                    continue;
                }
                let per_tic = l.speed >> 12;
                let period = if per_tic != 0 { 256 / per_tic } else { 256 };
                let f = if k == 0 { &mut self.voice_value[i].vib } else { &mut self.voice_value[i].trm };
                f.delay_value = l.delay_value;
                f.fade = if l.fade != 0 { period.wrapping_mul(i32::from(l.fade) << 2) } else { 0 };
                f.count_item = 0;
                f.phase = 0;
            }
        }
        let dv = self.voice_value[i].dv;
        let h = self.voice_value[i].height_value;
        self.voice_value[i].random_height = 0;
        if dv & 0x4000 != 0 {
            let r = i32::from(self.random_value());
            let x = h.wrapping_mul(t.random_height).wrapping_mul(r + 1);
            self.voice_value[i].random_height = if r & 0x80 != 0 { -(x >> 16) } else { x >> 15 };
        }
        self.voice_value[i].random_vol = 0;
        if dv & 0x8000 != 0 {
            let r = i32::from(self.random_value() as i8);
            self.voice_value[i].random_vol = t.random_vol.wrapping_mul(r) >> 8;
        }
        self.voice_value[i].random_pan = 0;
        if dv & 0x10000 != 0 {
            let r = i32::from(self.random_value() as i8);
            self.voice_value[i].random_pan = t.random_pan.wrapping_mul(r) >> 8;
        }
        let ssa = ton.ssa.wrapping_add(t.spu_bank);
        let lsa = if ton.flags_value & 0x10 == 0 { ssa.wrapping_add(ton.lsa) } else { ssa + 0x2000 };
        {
            let s = self.spu.voice_mut(i);
            s.ssa = ssa & 0x1F_FFFF;
            s.lsax = lsa & 0x1F_FFFF;
        }
        let mut a = ton.adsr;
        let override_value = |k: usize| (t.adsr[k] & 0x80 == 0).then_some(u32::from(t.adsr[k]));
        for (k, mask_value, val) in [
            (0, 0x7F00, override_value(0).map(|x| x << 8)),
            (1, 0xF0, override_value(1).map(|x| x << 4)),
            (2, 0xF, override_value(2)),
            (3, 0x1FC0_0000, override_value(3).map(|x| x << 22)),
            (4, 0x001F_0000, override_value(4).map(|x| x << 16)),
            (5, 0x8000, override_value(5).map(|x| (x & 4) << 13)),
            (6, 0xE000_0000, override_value(6).map(|x| (x & 6) << 29)),
            (7, 0x0020_0000, override_value(7).map(|x| (x & 4) << 19)),
        ] {
            let _ = k;
            if let Some(x) = val {
                a = (a & !mask_value) | x;
            }
        }
        if dv & 0x40000 != 0 {
            let ar = ((a >> 8) & 0x7F) as i32;
            let r = i32::from(self.random_value() as i8);
            let n = ((t.random_attack.wrapping_mul(r) >> 8) + ar).clamp(0, 127);
            a = (a & !0x7F00) | ((n as u32) << 8);
        }
        self.voice_value[i].adsr = a;
        self.write_adsr(i, a);
        let t = &mut self.tracks[pi];
        if t.dp & 0x180000 != 0x180000 {
            t.dp |= 0x100000;
            kon[i / 24] |= 1 << (i % 24);
        }
        self.voice_value[i].dirty |= 3;
    }

    pub(crate) fn write_adsr(&mut self, i: usize, a: u32) {
        let s = self.spu.voice_mut(i);
        s.adsr1 = a as u16;
        s.adsr2 = (a >> 16) as u16;
    }

    /// func_002468: plays an entry of the queue; `None` = no more voices.
    pub(crate) fn play_note(&mut self, p: RefTrack, word_value: [u8; 4], kon: &mut [u32; 2]) -> Option<usize> {
        let t = self.tracks[usize::from(p)];
        let resume_value = (t.dp & 0x80000 != 0).then(|| self.voice_value.iter().position(|v| v.track == Some(p))).flatten();
        let i = resume_value.or_else(|| self.allocate_voice(p))?;
        let ton = self.choose_tone(t.ton, word_value[0] as i8, word_value[1] as i8);
        self.voice_value[i].ton = ton;
        self.depart_note(p, i, word_value, kon);
        let mut last_data = Some(i);
        if self.ton(ton).flags_value & 1 != 0 && self.tracks[usize::from(p)].state_value & 0x11 == 0 {
            self.voice_value[i].dv |= 0x40;
            last_data = self.allocate_voice(p);
            if let Some(j) = last_data {
                self.voice_value[j].ton = ton + 32;
                self.voice_value[j].dv |= 0x80;
                self.depart_note(p, j, word_value, kon);
            }
        }
        self.flags_value |= 1;
        last_data
    }

    /// func_0025E8 : notes en file, panoramiques automatiques, volumes, hauteurs, key-on.
    pub(crate) fn maj_voice(&mut self) {
        self.reading_envelopes();
        let mut kon = [0u32; 2];
        if self.notes_en_file != 0 {
            for k in 0..144 {
                let n = self.file[k];
                if let Some(p) = n.track {
                    if self.tracks[usize::from(p)].ton != 0 && self.play_note(p, n.word_value, &mut kon).is_none() {
                        break;
                    }
                }
            }
        }
        for s in 0..3 {
            let seq = &self.seq[s];
            if s < 2 && (seq.actives == 0 || seq.flags_value & 0x10 != 0) {
                continue;
            }
            let (base, count_value) = (usize::from(seq.base), if s == 2 { 24 } else { usize::from(seq.count_value) });
            for k in base..base + count_value {
                let t = &self.tracks[k];
                if t.pos != 0 && t.lfo[2].wave != Wave::NoneValue {
                    let l = t.lfo[2];
                    let v = ((l.prof >> 12) + 1).wrapping_mul(self.wave(l.wave, (l.phase >> 12) as i32)) >> 16;
                    let l = &mut self.tracks[k].lfo[2];
                    l.output = v;
                    l.phase = l.phase.wrapping_add(l.speed as u32);
                }
            }
        }
        let mut n = 0;
        for i in 0..VOICE_COUNT {
            let Some(p) = self.voice_value[i].track else { continue };
            n += 1;
            let t = &self.tracks[usize::from(p)];
            if t.dv & 8 != 0 {
                continue;
            }
            let (trm, pan, vib) = (t.lfo[1].wave, t.lfo[2].wave, t.lfo[0].wave);
            if self.voice_value[i].dirty & 2 != 0 || trm != Wave::NoneValue || pan != Wave::NoneValue {
                let mvol = self.volume_music(p);
                self.write_volume(i, mvol);
            }
            if self.voice_value[i].dirty & 1 != 0 || vib != Wave::NoneValue {
                self.write_height(i);
            }
            self.voice_value[i].dirty = 0;
        }
        self.activity = n;
        if self.flags_value != 0 {
            if self.flags_value & 1 != 0 {
                self.write_switches();
            }
            if self.flags_value & 2 != 0 {
                self.spu.cores[0].clock_noise = u16::from(self.seq[0].noise);
                self.spu.cores[1].clock_noise = u16::from(self.seq[2].noise);
            }
            if self.flags_value & 4 != 0 {
                let e = (self.seq[self.seq_short].reverb.val >> 4) as u16;
                self.spu.cores[0].evol = [e; 2];
                self.spu.cores[1].evol = [e; 2];
            }
            self.flags_value = 0;
        }
        for (c, &m) in kon.iter().enumerate() {
            if m != 0 {
                self.spu.key_on(c, m);
            }
        }
    }

    /// The track belongs to one of the two musics (current, outgoing).
    pub(crate) fn is_music(&self, p: RefTrack) -> bool {
        self.seq[..2].iter().any(|s| (usize::from(s.base)..usize::from(s.base) + usize::from(s.count_value)).contains(&usize::from(p)))
    }

    /// Volume of the music to which the track belongs (511 otherwise), crossfade included.
    fn volume_music(&self, p: RefTrack) -> i32 {
        for k in 0..2 {
            let s = &self.seq[(self.seq_short + k).min(3)];
            let base = usize::from(s.base);
            if usize::from(p) >= base && usize::from(p) < base + usize::from(s.count_value) {
                let m = &self.seq[k];
                let mut v = (i32::from(m.volume) + 1).wrapping_mul(m.vol.val >> 12) >> 7;
                if self.cross.rest != 0 {
                    let x = self.cross.val >> 12;
                    v = v.wrapping_mul(if k == 0 { x } else { 512 - x }) >> 9;
                }
                return v;
            }
        }
        511
    }

    /// func_002BEC: key-off of the marked voices.
    pub(crate) fn cut_voice(&mut self) {
        let mut koff = [0u32; 2];
        for (i, v) in self.voice_value.iter_mut().enumerate() {
            if v.dv & 6 == 2 {
                v.dv &= !2;
                koff[i / 24] |= 1 << (i % 24);
            }
        }
        for (c, &m) in koff.iter().enumerate() {
            if m != 0 {
                self.spu.key_off(c, m);
            }
        }
    }

    /// func_002D20: removes a track from a queue.
    pub(crate) fn file_remove(file: &mut [NoteEnFile; 144], p: RefTrack) {
        file.iter_mut().filter(|n| n.track == Some(p)).for_each(|n| n.track = None);
    }

    /// func_002D50: puts the note of the track in the queue (`temp`: queue of the measure jump).
    pub(crate) fn note_en_file(&mut self, p: RefTrack, temp: bool) {
        let t = &self.tracks[usize::from(p)];
        let word_value = t.word_note();
        let (state_value, voice_value) = (t.state_value, usize::from(t.voice_value));
        let file = if temp { &mut self.file_temp } else { &mut self.file };
        let place = if state_value & 0x11 != 0 {
            (voice_value < 144 && file[voice_value].track.is_none_or(|q| q == p)).then_some(voice_value)
        } else {
            let de = if state_value & 0x20 != 0 { 48 } else { 96 };
            (de..de + 48).find(|&k| file[k].track.is_none())
        };
        if let Some(k) = place {
            file[k] = NoteEnFile { track: Some(p), word_value };
            self.notes_en_file += 1;
        }
        self.activity += 1;
        self.tracks[usize::from(p)].dv |= 1;
    }

    /// func_002E70: releases the current note of the track.
    pub(crate) fn note_end(&mut self, p: RefTrack, temp: bool) {
        let t = &mut self.tracks[usize::from(p)];
        if t.dp & 0x80000 != 0 {
            return;
        }
        let note = t.note;
        t.porta_rest = 0;
        t.dv &= !1;
        let file = if temp { &mut self.file_temp } else { &mut self.file };
        file.iter_mut().filter(|n| n.track == Some(p) && n.word_value[0] == note).for_each(|n| n.track = None);
        self.voice_value.iter_mut().filter(|v| v.track == Some(p) && v.note_on == note).for_each(|v| v.dv |= 2);
    }

    /// func_002FA0: marks the voices of the track to rewrite.
    pub(crate) fn dirty_voice(&mut self, p: RefTrack, bits: u32) {
        self.voice_value.iter_mut().filter(|v| v.track == Some(p)).for_each(|v| v.dirty |= bits);
    }
}
