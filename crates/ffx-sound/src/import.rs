//! Resume from a state of the emulation: the 2 MB of the IOP (driver structures at the
//! offsets of the binary) and the SPU2 block of the `.ffxsnap` files.
//! `D_xxxxxx` = link address; in IOP memory: BASE + xxxxxx.

use crate::state::*;
use crate::notes::NoteEnFile;
use crate::driver::*;
use crate::spu::voice::Phase;
use crate::tables::BASE;
use crate::heap::Heap;

const VOICE_BYTES: u32 = 0x74;
const TRACK_BYTES: u32 = 0x13C;
const SEQ_BYTES: u32 = 0x390;

/// Little-endian sequential reader of a snapshot block.
struct Stream8<'a>(&'a [u8]);
impl<'a> Stream8<'a> {
    fn taken(&mut self, n: usize) -> Option<&'a [u8]> {
        if self.0.len() < n {
            return None;
        }
        let (a, b) = self.0.split_at(n);
        self.0 = b;
        Some(a)
    }
    fn u8(&mut self) -> Option<u8> {
        Some(self.taken(1)?[0])
    }
    fn u16(&mut self) -> Option<u16> {
        Some(u16::from_le_bytes(self.taken(2)?.try_into().ok()?))
    }
    fn u32(&mut self) -> Option<u32> {
        Some(u32::from_le_bytes(self.taken(4)?.try_into().ok()?))
    }
    fn u64(&mut self) -> Option<u64> {
        Some(u64::from_le_bytes(self.taken(8)?.try_into().ok()?))
    }
}

/// Native number of a track from its address; `arrays`: (address, count, first track).
fn find_track(arrays: &[(u32, u32, usize)], p: u32) -> Option<RefTrack> {
    arrays.iter().find_map(|&(a, n, first_data)| {
        let d = p.wrapping_sub(a);
        (p != 0 && d % TRACK_BYTES == 0 && d / TRACK_BYTES < n)
            .then(|| (first_data + (d / TRACK_BYTES) as usize) as RefTrack)
    })
}

/// Blocks of a `.ffxsnap`: (label, content).
pub fn blocks_ffxsnap(d: &[u8]) -> Vec<([u8; 4], &[u8])> {
    let mut v = Vec::new();
    if d.get(..8) != Some(b"FFXSNAP\0") {
        return v;
    }
    let mut r = Stream8(d.get(48..).unwrap_or(&[]));
    while let (Some(t), Some(n)) = (r.taken(4), r.u64()) {
        let Some(c) = r.taken(n as usize) else { break };
        v.push(([t[0], t[1], t[2], t[3]], c));
    }
    v
}

/// PCSX2 state: the panning table (512 bytes) of the module, at 0x18D70 from its start, gives its load address.
const PANORAMA: u32 = 0x1_8D70;

impl Driver {
    /// Resumes the sound of a PCSX2 2.x state: `iopMemory.bin` and `SPU2.bin` as they are.
    pub fn import_pcsx2(&mut self, iop: &[u8], spu: &[u8]) -> bool {
        let pattern: Vec<u8> = self.tables.pan.iter().flat_map(|v| v.to_le_bytes()).collect();
        let Some(o) = iop.windows(pattern.len()).position(|w| w == pattern.as_slice()) else { return false };
        let Some(base) = (o as u32).checked_sub(PANORAMA) else { return false };
        self.import_memory_a(iop, base) && self.read_spu2_pcsx2(spu).is_some()
    }

    /// `SPU2.bin`: identifier, 64 KB unused, 2 MB of sound memory, version, then two cores of 8128 bytes
    /// (24 voices of 264 bytes at 484, registers at 7168). Addresses in 16-bit words. Layout noted on 15 states 2.8.
    fn read_spu2_pcsx2(&mut self, d: &[u8]) -> Option<()> {
        const CORE: usize = 8128;
        const VOICE: usize = 264;
        let u32s = |o: usize| Some(u32::from_le_bytes(d.get(o..o + 4)?.try_into().ok()?));
        let u16s = |o: usize| Some(u16::from_le_bytes(d.get(o..o + 2)?.try_into().ok()?));
        const RAM: usize = 0x1_0004;
        const END: usize = RAM + 0x20_0000;
        if u32s(0)? != 0x0122_7521 || u32s(END)? != 0xE || d.len() < END + 4 + 2 * CORE {
            return None;
        }
        self.spu.reset();
        self.spu.write_value(0, &d[RAM..END]);
        for ci in 0..2 {
            let c0 = END + 4 + ci * CORE;
            if u32s(c0)? != ci as u32 {
                return None;
            }
            for i in 0..24 {
                let o = c0 + 484 + i * VOICE;
                let v = self.spu.voice_mut(ci * 24 + i);
                v.vol = [u16s(o + 4)?, u16s(o + 16)?];
                (v.adsr1, v.adsr2) = (u16s(o + 28)?, u16s(o + 30)?);
                v.env = (u32s(o + 76)? as i32).clamp(0, 0x7FFF);
                v.phase = Phase::de_code(u32s(o + 80)? as u8);
                v.active = v.phase != Phase::Stop;
                v.height_value = u16s(o + 84)?;
                v.lsax = u32s(o + 88)?.wrapping_mul(2) & 0x1F_FFF0;
                v.ssa = u32s(o + 92)?.wrapping_mul(2) & 0x1F_FFF0;
                // The 16-byte block in progress is re-read from its start: at worst half a thousandth of a second is replayed.
                let block_value = u32s(o + 96)?.wrapping_mul(2) & 0x1F_FFF0;
                v.nax = block_value.wrapping_sub(16) & 0x1F_FFF0;
                v.flags_value = 0;
                v.idx = v.buffer_value.len();
                v.hist = [u32s(o + 100)? as i16, u32s(o + 104)? as i16];
            }
            let r = c0 + 484 + 24 * VOICE + 0x4BC;
            let c = &mut self.spu.cores[ci];
            c.mvol = [u16s(c0 + 436)?, u16s(c0 + 448)?];
            c.avol = [u16s(c0 + 460)?, u16s(c0 + 464)?];
            c.bvol = [u16s(c0 + 468)?, u16s(c0 + 472)?];
            c.evol = [u16s(c0 + 476)?, u16s(c0 + 480)?];
            (c.pmon, c.non) = (u32s(r)?, u32s(r + 4)?);
            (c.vmixl, c.vmixr, c.vmixel, c.vmixer) = (u32s(r + 8)?, u32s(r + 12)?, u32s(r + 16)?, u32s(r + 20)?);
            c.endx = u32s(r + 24)?;
            c.mmix = u16s(r + 28)?;
            c.active_effects = u16s(r + 32)? & 0x80 != 0;
        }
        self.spu.reverb_resume(&self.presets_reverb, self.mode_reverb);
        Some(())
    }

    /// Resumes the sound of a snapshot. `false` if the snapshot does not contain the driver.
    pub fn import_ffxsnap(&mut self, d: &[u8]) -> bool {
        let blocks = blocks_ffxsnap(d);
        let block_value = |t: &[u8; 4]| blocks.iter().find(|b| &b.0 == t).map(|b| b.1);
        let (Some(iope), Some(spu2)) = (block_value(b"IOPE"), block_value(b"SPU2")) else { return false };
        // the IOP memory is the first 2 MB block of the IOPE content
        let mark = (IOP_SIZE as u64).to_le_bytes();
        let Some(i) = iope.windows(8).position(|w| w == mark) else { return false };
        let Some(ram) = iope.get(i + 8..i + 8 + IOP_SIZE) else { return false };
        self.import_memory(ram) && self.import_spu2(spu2)
    }

    /// "SPU2" block: sound memory then the registers of the two cores.
    pub fn import_spu2(&mut self, block_value: &[u8]) -> bool {
        self.read_spu2(block_value).is_some()
    }

    fn read_spu2(&mut self, block_value: &[u8]) -> Option<()> {
        let mut r = Stream8(block_value);
        let n = r.u64()? as usize;
        let ram = r.taken(n)?;
        self.spu.reset();
        self.spu.write_value(0, ram);
        for ci in 0..2 {
            if r.u64()? != 24 {
                return None;
            }
            for i in 0..24 {
                let v = self.spu.voice_mut(ci * 24 + i);
                v.vol = [r.u16()?, r.u16()?];
                v.height_value = r.u16()?;
                v.adsr1 = r.u16()?;
                v.adsr2 = r.u16()?;
                v.ssa = r.u32()?;
                v.lsax = r.u32()?;
                v.nax = r.u32()?;
                v.active = r.u8()? != 0;
                v.phase = Phase::de_code(r.u8()?);
                v.env = r.u32()? as i32;
                v.env_count = r.u32()? as _;
                v.counter = r.u32()?;
                for s in &mut v.buffer_value {
                    *s = r.u16()? as i16;
                }
                v.idx = r.u64()? as usize;
                v.prec = r.u32()? as _;
                v.short_value = r.u32()? as _;
                v.hist = [r.u16()? as i16, r.u16()? as i16];
                v.flags_value = r.u8()?;
            }
            let mut m = [0u16; 7];
            for x in &mut m {
                *x = r.u16()?;
            }
            let c = &mut self.spu.cores[ci];
            c.mmix = m[0];
            c.mvol = [m[1], m[2]];
            c.avol = [m[3], m[4]];
            c.bvol = [m[5], m[6]];
            c.vmixl = r.u32()?;
            c.vmixr = r.u32()?;
            c.endx = r.u32()?;
            let attr = r.u32()?;
            c.active_effects = attr & 0x80 != 0;
            c.evol = [0x7FFF; 2];
            let _mute = r.u8()?;
            (c.adma.address_value, c.adma.size_value, c.adma.pos) = (r.u32()?, r.u32()?, r.u32()?);
            c.adma.loop_value = r.u8()? != 0;
            c.adma.active_value = r.u8()? != 0;
            c.adma.half_signaled = r.u8()? != 0;
            r.u32()?; // callback
            r.taken(16)?; // levels
            let np = r.u64()? as usize;
            r.taken(np.checked_mul(8)?)?;
        }
        Some(())
    }

    /// Driver structures read from the 2 MB of the IOP.
    pub fn import_memory(&mut self, ram: &[u8]) -> bool {
        self.import_memory_a(ram, BASE)
    }

    /// Same, module loaded at the address `base` (it depends on what the disc loaded before it).
    fn import_memory_a(&mut self, ram: &[u8], base: u32) -> bool {
        if ram.len() != IOP_SIZE {
            return false;
        }
        (self.work_buffer, self.video_buffer, self.voice_buffer) =
            (base + (WORK_BUFFER - BASE), base + (VIDEO_BUFFER - BASE), base + (VOICE_BUFFER - BASE));
        self.memory.copy_from_slice(ram);
        let g = |s: &Self, a: u32| s.m32(base + a);
        let voice_value = g(self, 0x192F0);
        let seqs = g(self, 0x1936C);
        let banks = g(self, 0x19308);
        if voice_value == 0 || seqs == 0 || banks == 0 {
            return false;
        }
        self.ready = true;
        self.counter = g(self, 0x18718);
        self.counter_tics = g(self, 0x16CB0);
        self.table_banks = g(self, 0x192F4);
        self.table_musics = g(self, 0x192F8);
        self.base_banks = g(self, 0x1875C);
        self.base_musics = g(self, 0x18760);
        self.seb = g(self, 0x1873C);
        self.tempo_base = g(self, 0x19328) as i32;
        self.acceleration = self.m32(g(self, 0x18750)) as i32;
        self.options = g(self, 0x18708);
        self.mode_output = g(self, 0x18714);
        self.reverb_stream = g(self, 0x1932C) != 0;
        self.mode_reverb = self.m32(g(self, 0x18728).wrapping_add(4)) as i32;
        self.mute_value = [g(self, 0x18740), g(self, 0x18744)];
        self.measurements_a_skip = g(self, 0x18748) as i32;
        self.random_no = g(self, 0x196D4) as u8;
        self.stream_buffer = g(self, 0x19384);
        self.stream_lsn = g(self, 0x6D2E0);
        self.read_in_course = g(self, 0x18710) != 0;
        self.status_address = g(self, 0x5A1D8);
        for i in 0..16 {
            self.words_value[i] = g(self, 0x5A158 + 4 * i as u32);
        }
        (self.word_busy, self.word_errors) = (self.words_value[0], self.words_value[1]);
        self.status_dirty = false;
        let (deb, scr, lu) = (g(self, 0x18FA8), g(self, 0x18FAC), g(self, 0x18FB0));
        self.ring_write = scr.wrapping_sub(deb) % RING_SIZE;
        self.ring_lu = lu.wrapping_sub(deb) % RING_SIZE;

        // system heap and sound memory
        self.heap_value = Heap::new(base + 0x196D8, 0x40000);
        self.sound = Heap::new(0, 0x20_0000);
        let list_value = g(self, 0x18730);
        for i in 0..256 {
            let (a, n) = (self.m32(list_value + 8 * i), self.m32(list_value + 8 * i + 4));
            if n == 0 {
                break;
            }
            self.heap_value.reserve(a, n);
        }
        let list_value = g(self, 0x19334);
        for i in 0..128 {
            let (a, n) = (self.m32(list_value + 8 * i), self.m32(list_value + 8 * i + 4));
            if n == 0 {
                break;
            }
            self.sound.reserve(a, n);
        }

        for i in 0..128u32 {
            let p = banks + 24 * i;
            self.banks[i as usize] = Bank {
                ident: self.m32(p + 4) as i32,
                lru: self.m32(p + 8) as i32,
                header: if self.m32(p + 16) != 0 { self.m32(p + 12) } else { 0 },
                size_value: self.m32(p + 16),
                spu: self.m32(p + 20),
            };
        }
        let musics = g(self, 0x19338);
        for i in 0..2u32 {
            let p = musics + 24 * i;
            self.musics[i as usize] = LoadedMusic {
                ident: self.m32(p + 4) as i32,
                lru: self.m32(p + 8) as i32,
                data_value: self.m32(p + 12),
                size_value: self.m32(p + 16),
            };
        }
        let packets = g(self, 0x1938C);
        for i in 0..192u32 {
            let p = packets + 16 * i;
            self.packets[i as usize] =
                Packet { ident: self.m32(p + 4) as i32, data_value: self.m32(p + 8), size_value: self.m32(p + 12) };
        }
        self.expected_value.clear();
        let end_value = g(self, 0x6CEF0);
        let mut p = base + 0x6CE70;
        while p < end_value && self.expected_value.len() < 32 {
            self.expected_value.push(self.m32(p) as i32);
            p += 4;
        }
        let resumes = g(self, 0x193A4);
        self.resumes = (0..256).map(|i| self.m32(resumes + 4 * i) as i32).collect();

        self.import_tracks(voice_value, seqs);
        self.import_stream();
        // notes placed at the last tick, played at the next
        let file = g(self, 0x19314);
        self.file = std::array::from_fn(|i| {
            let p = file + 8 * i as u32;
            NoteEnFile { track: self.reference_track(self.m32(p)), word_value: self.m32(p + 4).to_le_bytes() }
        });
        self.file_temp = [NoteEnFile::default(); 144];
        self.notes_en_file = g(self, 0x1874C) as i32;
        self.activity = g(self, 0x18724) as _;
        self.flags_value = g(self, 0x1931C);
        self.tasks.clear();
        self.writes.clear();
        self.before_tic = 0;
        true
    }

    fn ramp(&self, a: u32) -> Ramp {
        Ramp { val: self.m32(a) as i32, step: self.m32(a + 4) as i32, rest: self.m32(a + 8) as i32 }
    }

    fn import_track(&self, a: u32) -> Track {
        let s16 = |d: u32| self.m16(a + d) as i16;
        let w = |d: u32| self.m32(a + d);
        let mut t = Track {
            pos: w(0),
            bank: w(0x18),
            ton: w(0x1C),
            note: self.m8(a + 0x24),
            velocity: self.m8(a + 0x25),
            state_value: self.m8(a + 0x26),
            note3: self.m8(a + 0x27),
            vol: self.ramp(a + 0x28),
            expr: self.ramp(a + 0x34),
            pan: self.ramp(a + 0x40),
            general: self.ramp(a + 0x4C),
            transp: self.ramp(a + 0x58),
            random_height: w(0xCC) as i32,
            random_vol: w(0xD0) as i32,
            random_pan: w(0xD4) as i32,
            random_duration: w(0xD8) as i32,
            random_attack: w(0xDC) as i32,
            ident: w(0xE0) as i32,
            owner: w(0xE4) as i32,
            dv: w(0xE8),
            dec: w(0xEC),
            dp: w(0xF0),
            wait_value: w(0xF4) as i32,
            age: w(0xF8) as i32,
            porta_rest: w(0xFC) as i32,
            porta_step: w(0x100) as i32,
            porta_duration: w(0x104) as i32,
            spu_bank: w(0x108),
            last_note: w(0x10C) as i32,
            gap_duration: s16(0x120),
            gap_duration2: s16(0x122),
            loop_value: s16(0x124),
            bend: s16(0x126),
            bend_raw: s16(0x128),
            mismatch: s16(0x12A),
            codes_count: self.m16(a + 0x12C),
            acc_tic: s16(0x12E),
            height_end: self.m8(a + 0x130) as i8,
            bend_span: self.m8(a + 0x133),
            no_bank: self.m8(a + 0x135),
            prog: self.m8(a + 0x136),
            voice_value: self.m8(a + 0x137),
            priority: self.m8(a + 0x138),
            group: self.m8(a + 0x139),
            ..Track::default()
        };
        for i in 0..4u32 {
            t.loop_pos[i as usize] = w(8 + 4 * i);
            t.loop_cnt[i as usize] = s16(0x110 + 2 * i);
            t.loop_codes[i as usize] = s16(0x118 + 2 * i);
        }
        for i in 0..8u32 {
            t.adsr[i as usize] = self.m8(a + 0xC4 + i);
        }
        for (k, d) in [0x64u32, 0x84, 0xA4].into_iter().enumerate() {
            let l = &mut t.lfo[k];
            let f = w(d);
            l.wave = if f == 0 { Wave::NoneValue } else { Wave::address_value(f.wrapping_sub(self.base())) };
            l.speed = w(d + 4) as i32;
            l.step_speed = w(d + 8) as i32;
            l.prof = w(d + 12) as i32;
            l.depth_step = w(d + 16) as i32;
            if k < 2 {
                l.rest_speed = s16(d + 0x18);
                l.depth_rest = s16(d + 0x1A);
                l.delay_value = self.m16(a + d + 0x1C);
                l.fade = s16(d + 0x1E);
            } else {
                l.phase = w(d + 0x14);
                l.output = w(d + 0x18) as i32;
                l.rest_speed = s16(d + 0x1C);
                l.depth_rest = s16(d + 0x1E);
            }
        }
        t
    }

    fn import_tracks(&mut self, voice_value: u32, seqs: u32) {
        self.tracks = vec![Track::default(); TRACKS_COUNT];
        // (IOP address, count, first native track)
        let mut arrays: Vec<(u32, u32, usize)> = Vec::new();
        let se = self.m32(seqs + 2 * SEQ_BYTES);
        arrays.push((se, 24, 0));
        let stream_value = self.m32(self.base() + 0x19324);
        arrays.push((stream_value, 2, TRACK_STREAM));
        self.seq = Default::default();
        let mut block_value = 0;
        for s in 0..4usize {
            let a = seqs + s as u32 * SEQ_BYTES;
            let tracks = self.m32(a);
            let count_value = self.m8(a + 0x38D);
            let mut base = 0;
            let mut heap_value = 0;
            // sequence 3 (working copy) keeps tracks that voices still read
            if s != 2 && tracks != 0 && count_value != 0 && block_value < BLOCKS_COUNT && !arrays.iter().any(|t| t.0 == tracks) {
                base = (TRACK_MUSIC + block_value * PER_MUSIC) as RefTrack;
                block_value += 1;
                heap_value = tracks;
                arrays.push((tracks, u32::from(count_value).min(PER_MUSIC as u32), usize::from(base)));
            }
            let w = |d: u32| self.m32(a + d) as i32;
            let mut q = Sequence {
                base,
                heap_value,
                mark: self.m32(a + 8),
                position: std::array::from_fn(|i| w(0x0C + 4 * i as u32)),
                vol: self.ramp(a + 0x1C),
                rep_tempo: self.ramp(a + 0x338),
                rep_actives: w(0x344),
                rep_position: std::array::from_fn(|i| w(0x348 + 4 * i as u32)),
                tempo: self.ramp(a + 0x358),
                reverb: self.ramp(a + 0x364),
                flags_value: self.m32(a + 0x370),
                ident: w(0x374),
                tics: w(0x378),
                bank: w(0x37C),
                word380: w(0x380),
                errors_value: self.m32(a + 0x384),
                acc_tempo: self.m16(a + 0x388) as i16,
                actives: self.m16(a + 0x38A) as i16,
                reserved: self.m8(a + 0x38C),
                count_value: if tracks == 0 { 0 } else { count_value },
                volume: self.m8(a + 0x38E) as i8,
                noise: self.m8(a + 0x38F),
                ..Sequence::default()
            };
            if q.flags_value & 1 != 0 {
                q.markers = (0..u32::from(count_value).min(49))
                    .map(|i| FrameOfReference {
                        pos: self.m32(a + 0x28 + 4 * i),
                        wait_value: self.m32(a + 0xEC + 4 * i) as i32,
                        dp: self.m32(a + 0x1B0 + 4 * i),
                        note: self.m32(a + 0x274 + 4 * i).to_le_bytes(),
                    })
                    .collect();
            }
            if base == 0 && arrays.iter().any(|t| t.0 == tracks && t.2 >= TRACK_MUSIC) {
                (q.base, q.heap_value) = (arrays.iter().find(|t| t.0 == tracks).map_or(0, |t| t.2 as RefTrack), tracks);
            }
            if s == 2 {
                q.base = 0;
                q.count_value = 24;
            }
            self.seq[s] = q;
        }
        for &(a, n, first_data) in &arrays {
            for i in 0..n {
                self.tracks[first_data + i as usize] = self.import_track(a + i * TRACK_BYTES);
            }
        }
        self.arrays = arrays;
        let arrays = self.arrays.clone();
        let reference = |p: u32| find_track(&arrays, p);
        for i in 0..VOICE_COUNT {
            let a = voice_value + i as u32 * VOICE_BYTES;
            let w = |d: u32| self.m32(a + d);
            let lfo = |d: u32| LfoVoice {
                phase: w(d),
                fade: w(d + 4) as i32,
                count_item: w(d + 8) as i32,
                delay_value: self.m16(a + d + 12),
            };
            self.voice_value[i] = Voice {
                track: reference(w(0)),
                ton: w(4),
                source: reference(w(8).wrapping_sub(0x28)).unwrap_or(0),
                note_on: self.m8(a + 0x14),
                velocity: self.m8(a + 0x15) as i8,
                state_value: self.m8(a + 0x16),
                vib: lfo(0x18),
                trm: lfo(0x28),
                random_height: w(0x38) as i32,
                random_vol: w(0x3C) as i32,
                random_pan: w(0x40) as i32,
                dv: w(0x4C),
                height_value: w(0x50) as i32,
                note: w(0x54) as i32,
                adsr: w(0x60),
                word64: w(0x64),
                dirty: w(0x68),
                env: self.m16(a + 0x70) as i16,
            };
        }
        self.cross = self.ramp(self.base() + 0x122460);
        self.tempo = self.ramp(self.base() + 0x122450);
        self.transp = self.ramp(self.base() + 0x122440);
    }

    fn reference_track(&self, p: u32) -> Option<RefTrack> {
        find_track(&self.arrays, p)
    }

    fn import_stream(&mut self) {
        let base = self.m32(self.base() + 0x18754);
        let tracks = self.m32(self.base() + 0x19324);
        for k in 0..2 {
            let a = base + 0x70 * k as u32;
            let w = |d: u32| self.m32(a + d);
            let track = w(0).wrapping_sub(tracks);
            self.stream_value[k] = Stream {
                track: (w(0) != 0 && tracks != 0 && track < 2 * TRACK_BYTES)
                    .then(|| (TRACK_STREAM as u32 + track / TRACK_BYTES) as RefTrack),
                data_value: w(4),
                position: w(8) as i32,
                source: w(0x10) as i32,
                vol_voice: w(0x14) as i32,
                flags_value: w(0x18),
                mask_value: w(0x1C),
                voice_value: w(0x24) as i32,
                initial_blocks: w(0x28),
                blocks: w(0x2C),
                lu: w(0x30),
                start_data: w(0x3C),
                word40: w(0x40) as i32,
                slice_value: w(0x44),
                word48: w(0x38) as i32,
                slices: w(0x4C),
                vol: self.ramp(a + 0x50),
                pan: self.ramp(a + 0x5C),
                height_value: self.m16(a + 0x68),
                pos_disc: w(0x6C),
            };
            // transfer pending: the callback function says what to do
            let t = BASE + 0x6D2B0 + 4 + 20 * k as u32;
            let callback = self.m32(t + 16).wrapping_sub(self.base());
            self.transfers[k] = Transfer {
                spu_g: self.m32(t),
                spu_d: self.m32(t + 4),
                size_value: self.m32(t + 8),
                end_value: self.m32(t + 12),
                action: match callback {
                    0xDAC4 => 1,
                    0xC938 => 2,
                    _ => 0,
                },
            };
            self.half[k] = self.m32(self.base() + 0x18F88 + 4 * k as u32);
        }
        self.video.state_value = self.m32(self.base() + 0x18F80) as i32;
        self.video.active = self.m32(self.base() + 0x18F90) != 0;
        self.video.mode = self.m32(self.base() + 0x18F94) as i32;
        self.video.resume_value = [self.m32(self.base() + 0x19300), self.m32(self.base() + 0x19304)];
        self.video.volume = self.ramp(self.base() + 0x6D2A0);
        self.video.size_value = self.m32(self.base() + 0x1934C);
    }
}
