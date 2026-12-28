//! Sound effects: 24 fixed-voice tracks (voices 24..47), priorities, groups,
//! start from a SEB block or a SEP packet, commands (func_006CC0 to 00810C).

use crate::state::*;
use crate::driver::Driver;

impl Driver {
    fn tracks_sound_effect(&self) -> std::ops::Range<usize> {
        let b = usize::from(self.seq[2].base);
        b..b + 24
    }

    /// Active sound effect tracks whose identifier matches (-1 = all).
    fn aimed(&self, ident: i32) -> Vec<usize> {
        self.tracks_sound_effect()
            .filter(|&k| self.tracks[k].pos != 0 && (ident == -1 || self.tracks[k].ident == ident))
            .collect()
    }

    /// func_006CC0: bank loaded with identifier `id` (address of its header, 0 = absent).
    pub(crate) fn header_bank(&self, id: i32) -> u32 {
        self.banks.iter().find(|b| b.ident == id).map_or(0, |b| b.header)
    }

    /// Immediate stop of a sound effect track; returns the identifier of its bank.
    fn cut_track(&mut self, k: usize) -> i32 {
        Driver::file_remove(&mut self.file, k as RefTrack);
        let t = &mut self.tracks[k];
        t.dp = 0;
        t.pos = 0;
        let i = usize::from(t.voice_value) % VOICE_COUNT;
        let bank = t.bank;
        // func_006D2C: a silent voice recovers its envelope
        if self.voice_value[i].dv & 8 != 0 {
            let a = self.voice_value[i].adsr;
            self.write_adsr(i, a);
        }
        let v = &mut self.voice_value[i];
        v.state_value &= !0x11;
        v.dv = (v.dv | 2) & !9;
        if bank != 0 { i32::from(self.m16(bank + 2) as i16) } else { -1 }
    }

    fn cut_tracks(&mut self, k: &[usize]) {
        let ids: Vec<i32> = k.iter().map(|&k| self.cut_track(k)).collect();
        for id in ids {
            self.lru_bank(1, id);
        }
    }

    /// func_006D80: stops the sound effects of the lower or equal priority group.
    fn cut_group(&mut self, prio: i32, group: u8) {
        let k: Vec<usize> = self
            .tracks_sound_effect()
            .filter(|&k| {
                let t = &self.tracks[k];
                t.pos != 0 && prio >= i32::from(t.priority) && t.group & group != 0
            })
            .collect();
        self.cut_tracks(&k);
    }

    /// func_006F54: frees the oldest sound effect without group; returns the number of tracks.
    fn vole_plus_old(&mut self, prio: i32) -> usize {
        let candidate = |p: &Driver, k: usize| {
            let t = &p.tracks[k];
            t.pos != 0 && t.group == 0 && prio >= i32::from(t.priority)
        };
        let (mut age, mut owner) = (0, 0);
        for k in self.tracks_sound_effect() {
            if candidate(self, k) && age < self.tracks[k].age {
                age = self.tracks[k].age;
                owner = self.tracks[k].owner;
            }
        }
        let k: Vec<usize> =
            self.tracks_sound_effect().filter(|&k| candidate(self, k) && self.tracks[k].owner == owner).collect();
        self.cut_tracks(&k);
        k.len()
    }

    /// func_0071C8: `need` consecutive free tracks, searched from the last one.
    pub(crate) fn tracks_for_stream(&mut self, n: usize) -> Option<usize> {
        self.free_tracks(n, 255, 0)
    }

    fn free_tracks(&mut self, need: usize, prio: i32, group: u8) -> Option<usize> {
        if group != 0 {
            self.cut_group(prio, group);
        }
        let base = self.tracks_sound_effect().start;
        let mut level_value = 0;
        for _ in 0..64 {
            let mut next_here = 0;
            for i in (0..24).rev() {
                let t = &self.tracks[base + i];
                if t.pos != 0 || t.state_value & 2 != 0 {
                    next_here = 0;
                } else {
                    next_here += 1;
                    if next_here >= need.max(1) {
                        return Some(base + i);
                    }
                }
            }
            while self.vole_plus_old(level_value) == 0 {
                if level_value >= prio {
                    return None;
                }
                level_value += 1;
            }
        }
        None
    }

    /// func_0072F4 (-1 = all): stop by identifier.
    pub(crate) fn noise_stop(&mut self, ident: i32) {
        self.seq[2].errors_value = 0;
        for k in self.aimed(ident) {
            self.cut_tracks(&[k]);
        }
    }

    /// func_00747C: stop by owner.
    pub(crate) fn noise_stop_owner(&mut self, owner: i32) {
        self.seq[2].errors_value = 0;
        for k in self.tracks_sound_effect() {
            if self.tracks[k].pos != 0 && self.tracks[k].owner == owner {
                self.cut_tracks(&[k]);
            }
        }
    }

    /// func_0075FC: starts the entry at the address `a` (number of tracks, bank, priority, group).
    fn noise_launch(&mut self, a: u32, owner: i32, ident: i32, pan: i32, vol: i32) {
        self.seq[2].errors_value = 0;
        let mut count_value = usize::from(self.m8(a));
        let id = (i32::from(self.m8(a + 2)) << 8) + i32::from(self.m8(a + 1));
        let bank = self.header_bank(id);
        if bank != 0 {
            let id = self.m16(bank + 2) as i16;
            self.lru_bank(2, i32::from(id));
        } else {
            self.error_value(0);
        }
        let prio = self.m8(a + 3);
        let mut group = self.m8(a + 4);
        let pan = (pan + 64) << 12;
        let mut input = a + 5;
        let mut data_value = a + 5 + (count_value as u32) * 2;
        while count_value != 0 && count_value <= 255 {
            let mut bind_value = 1;
            if self.options & 0x10000 != 0 {
                bind_value = count_value;
            } else if self.m8(input + 3) & 0x80 != 0 {
                let mut q = input + 2;
                while bind_value < count_value {
                    q += 2;
                    bind_value += 1;
                    if self.m8(q + 1) & 0x80 == 0 {
                        break;
                    }
                }
            }
            let Some(mut k) = self.free_tracks(bind_value, i32::from(prio), group) else {
                self.noise_stop_owner(owner);
                return;
            };
            group = 0;
            let mut i = usize::from(self.tracks[k].voice_value) % VOICE_COUNT;
            self.tracks[k].dv = 16;
            loop {
                let length_value = u32::from(self.m16(input)) & 0x7FFF;
                let pos = data_value;
                data_value += length_value;
                {
                    let t = &mut self.tracks[k];
                    (t.bank, t.pos) = (bank, pos);
                }
                let wait_value = self.variable(k as RefTrack) as i32 + 1;
                let t = &mut self.tracks[k];
                t.wait_value = wait_value;
                (t.ident, t.owner) = (ident, owner);
                t.codes_count = 0;
                t.age = 0;
                let start_data = t.pos;
                if self.m8(start_data) != 0 {
                    let group = self.memory[a as usize + 4];
                    let t = &mut self.tracks[k];
                    (t.priority, t.group) = (prio, group);
                    t.general.fixed(vol << 12);
                    t.transp.fixed(0);
                    t.dec = 0;
                    t.vol.fixed(0x03FF_F000);
                    t.expr.fixed(0x03FF_F000);
                    t.pan.fixed(pan);
                    (t.porta_rest, t.porta_step, t.porta_duration) = (0, 0, 0);
                    t.loop_value = 0;
                    t.mismatch = 0;
                    t.bend_span = 2;
                    (t.bend, t.bend_raw, t.height_end) = (0, 0, 0);
                    t.lfo = Default::default();
                    t.ton = 0;
                    t.dp = 0;
                    t.last_note = -1;
                    (t.gap_duration, t.gap_duration2) = (0, 0);
                    (t.random_height, t.random_vol, t.random_pan, t.random_duration, t.random_attack) = (0, 0, 0, 0, 0);
                    t.acc_tic = 1;
                    t.dv |= 0xC00;
                    let v = &mut self.voice_value[i];
                    v.track = Some(k as RefTrack);
                    v.source = k as RefTrack;
                    v.state_value = 17;
                    v.dv = 2;
                    v.trm.fade = 0;
                    v.vib.fade = 0;
                    v.dirty = 0;
                    v.adsr = (v.adsr & 0xFFE0_FFFF) | 0x0004_0000;
                    let x = (v.adsr >> 16) as u16;
                    self.spu.voice_mut(i).adsr2 = x;
                }
                count_value -= 1;
                bind_value -= 1;
                input += 2;
                if bind_value == 0 || k + 1 >= self.tracks_sound_effect().end {
                    break;
                }
                k += 1;
                i = (i + 1) % VOICE_COUNT;
                self.tracks[k].dv = 0;
            }
        }
    }

    /// func_0079A0: sound effect `index` of the current SEB block.
    pub(crate) fn noise_seb(&mut self, owner: i32, index: i32, pan: i32, vol: i32) {
        self.clear_error(16);
        let seb = self.seb;
        let count_value = i32::from(self.m16(seb + 0xA) as i16);
        if seb != 0 && (0..count_value).contains(&index) {
            let off = self.m32(seb + 0x10 + 4 * index as u32);
            if off != u32::MAX {
                let a = (seb + 0x10 + 4 * count_value as u32).wrapping_add(off);
                self.noise_launch(a, owner, index, pan, vol);
                return;
            }
        }
        self.error_value(16);
    }

    /// func_007A84: sound effect of a registered SEP packet.
    pub(crate) fn noise_sep(&mut self, owner: i32, ident: i32, pan: i32, vol: i32) {
        self.clear_error(16);
        let ident = ident | i32::MIN;
        match self.packets.iter().find(|p| p.ident == ident).map(|p| p.data_value) {
            Some(d) => self.noise_launch(d + 16, owner, ident, pan, vol),
            None => self.error_value(16),
        }
    }

    pub(crate) fn noise_volume(&mut self, ident: i32, vol: i32) {
        for k in self.aimed(ident) {
            let t = &mut self.tracks[k];
            t.general.val = vol << 12;
            t.general.rest = 0;
            let i = usize::from(t.voice_value) % VOICE_COUNT;
            self.voice_value[i].dirty |= 2;
        }
    }

    pub(crate) fn noise_pan(&mut self, ident: i32, pan: i32) {
        for k in self.aimed(ident) {
            let t = &mut self.tracks[k];
            t.pan.val = (pan + 64) << 12;
            t.pan.rest = 0;
            let i = usize::from(t.voice_value) % VOICE_COUNT;
            self.voice_value[i].dirty |= 2;
        }
    }

    /// Durations of the commands (in frames) converted to sequence ticks.
    pub(crate) fn en_tics(&self, mut duration: i32) -> i32 {
        if self.tempo_base != 120 {
            duration = duration.wrapping_mul(60) / 50;
        }
        duration
    }

    /// Fades: 7C30 volume (`which` 0), 7EEC pan (1), 810C pitch (2).
    pub(crate) fn noise_fade(&mut self, ident: i32, duration: i32, target_value: i32, which: u8) {
        let target_value = ((target_value + if which == 1 { 64 } else { 0 }) << 12) | 0x800;
        let duration = (self.en_tics(duration.wrapping_mul(96)) / 60).max(1);
        for k in self.aimed(ident) {
            let t = &mut self.tracks[k];
            let r = match which {
                0 => &mut t.general,
                1 => &mut t.pan,
                _ => &mut t.transp,
            };
            r.step = target_value.wrapping_sub(r.val) / duration;
            r.rest = duration;
        }
    }

    /// func_007D38: stop with a fade.
    pub(crate) fn noise_off(&mut self, ident: i32, duration: i32) {
        let tics = (self.en_tics(duration.wrapping_mul(96)) / 60).max(1);
        for k in self.aimed(ident) {
            let t = &mut self.tracks[k];
            t.general.step = 0x800i32.wrapping_sub(t.general.val) / tics;
            t.general.rest = tics;
            t.dec |= 0x100;
        }
    }

    /// func_007FF8 : transposition immediate.
    pub(crate) fn noise_height(&mut self, ident: i32, height_value: i32) {
        let h = height_value << 12;
        for k in self.aimed(ident) {
            let t = self.tracks[k];
            let i = usize::from(t.voice_value) % VOICE_COUNT;
            let v = self.voice_value[i];
            if v.ton != 0 {
                let end_value = i32::from(t.mismatch) + i32::from(t.bend);
                let e = self.ton(v.ton).height_value;
                self.voice_value[i].height_value = self.height_value(v.note.wrapping_add(h), end_value, e, t.height_end);
                self.voice_value[i].dirty |= 1;
            }
            let t = &mut self.tracks[k];
            t.transp.val = h;
            t.transp.rest = 0;
        }
    }
}
