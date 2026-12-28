//! Structures of the driver (the offsets in square brackets are those of the binary, useful for the import).

use crate::reader::{state_fields, State, Reader};

/// Number of a track in `Driver::tracks`.
pub type RefTrack = u16;

pub const VOICE_COUNT: usize = 48;
/// Tracks 0..24: sound effects; 24, 25: streams; then 8 blocks of 128 music tracks.
pub const TRACK_STREAM: usize = 24;
pub const TRACK_MUSIC: usize = 26;
pub const PER_MUSIC: usize = 128;
pub const BLOCKS_COUNT: usize = 8;
pub const TRACKS_COUNT: usize = TRACK_MUSIC + BLOCKS_COUNT * PER_MUSIC;

#[derive(Clone, Copy, Debug, Default)]
pub struct Ramp {
    pub val: i32,
    pub step: i32,
    pub rest: i32,
}
state_fields!(Ramp: val, step, rest);

impl Ramp {
    /// Advances by `dt` ticks; `true` if the value changed.
    pub fn advance_value(&mut self, dt: i32) -> bool {
        if self.rest == 0 {
            return false;
        }
        let n = if dt < self.rest { dt } else { self.rest };
        self.rest -= n;
        self.val = self.val.wrapping_add(self.step.wrapping_mul(n));
        true
    }
    pub fn fixed(&mut self, val: i32) {
        *self = Ramp { val, step: 0, rest: 0 };
    }
}

/// Waveform of an LFO (table 0x174C0).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(u8)]
pub enum Wave {
    #[default]
    NoneValue,
    Sinus,
    Triangle,
    Saw,
    Square,
    Random,
    SinusDec,
    TriangleDec,
    SawInv,
    SquareDec,
    RandomDec,
}

impl Wave {
    pub const ALL: [Wave; 11] = [
        Wave::NoneValue, Wave::Sinus, Wave::Triangle, Wave::Saw, Wave::Square, Wave::Random,
        Wave::SinusDec, Wave::TriangleDec, Wave::SawInv, Wave::SquareDec, Wave::RandomDec,
    ];
    /// Table 0x174C0: shape number of the opcode bytes.
    pub fn number_value(i: u8) -> Wave {
        use Wave::*;
        [Sinus, Triangle, Saw, Square, Random, Square, Square, Square, SinusDec, TriangleDec, SawInv,
         SquareDec, RandomDec, SquareDec, SquareDec, SquareDec][usize::from(i & 15)]
    }
    /// From the function's address (linkage, without the module base).
    pub fn address_value(a: u32) -> Wave {
        use Wave::*;
        match a {
            0x2fec => Sinus,
            0x3018 => Triangle,
            0x3080 => Saw,
            0x3090 => Square,
            0x30a8 => Random,
            0x30c4 => SinusDec,
            0x30f4 => TriangleDec,
            0x317c => SawInv,
            0x3160 => SquareDec,
            0x3190 => RandomDec,
            _ => NoneValue,
        }
    }
}

impl State for Wave {
    fn write_value(&self, w: &mut Vec<u8>) {
        (*self as u8).write_value(w);
    }
    fn read_value(&mut self, r: &mut Reader) {
        let mut c = 0u8;
        c.read_value(r);
        *self = Wave::ALL.get(usize::from(c)).copied().unwrap_or_default();
    }
}

/// LFO of a track: 0 vibrato [0x64], 1 tremolo [0x84], 2 pan [0xA4].
#[derive(Clone, Copy, Debug, Default)]
pub struct Lfo {
    pub wave: Wave,
    pub speed: i32,
    pub step_speed: i32,
    pub rest_speed: i16,
    pub prof: i32,
    pub depth_step: i32,
    pub depth_rest: i16,
    pub delay_value: u16,
    pub fade: i16,
    /// Pan only [0xB8, 0xBC].
    pub phase: u32,
    pub output: i32,
}
state_fields!(Lfo: wave, speed, step_speed, rest_speed, prof, depth_step, depth_rest, delay_value, fade, phase, output);

impl Lfo {
    pub fn advance_value(&mut self, dt: i32) {
        if self.wave == Wave::NoneValue {
            return;
        }
        for (v, step, rest) in [
            (&mut self.speed, self.step_speed, &mut self.rest_speed),
            (&mut self.prof, self.depth_step, &mut self.depth_rest),
        ] {
            if *rest != 0 {
                let n = dt.min(i32::from(*rest));
                *rest = rest.wrapping_sub(n as i16);
                *v = v.wrapping_add(step.wrapping_mul(n));
            }
        }
    }
}

/// Sequence track (0x13C bytes).
#[derive(Clone, Copy, Debug, Default)]
pub struct Track {
    /// [0x00] IOP address of the next opcode; 0 = track stopped.
    pub pos: u32,
    pub loop_pos: [u32; 4],
    pub loop_cnt: [i16; 4],
    pub loop_codes: [i16; 4],
    pub loop_value: i16,
    /// [0x18] WD bank header, [0x1C] current pitch (IOP addresses).
    pub bank: u32,
    pub ton: u32,
    /// [0x24] note, velocity, state (0x11 fixed voice, 0x20), free byte.
    pub note: u8,
    pub velocity: u8,
    pub state_value: u8,
    pub note3: u8,
    pub vol: Ramp,
    pub expr: Ramp,
    pub pan: Ramp,
    pub general: Ramp,
    pub transp: Ramp,
    pub lfo: [Lfo; 3],
    /// [0xC4] envelope overloads (bit 7 = absent).
    pub adsr: [u8; 8],
    pub random_height: i32,
    pub random_vol: i32,
    pub random_pan: i32,
    pub random_duration: i32,
    pub random_attack: i32,
    /// [0xE0] identifier of the sound effect, [0xE4] owner.
    pub ident: i32,
    pub owner: i32,
    /// [0xE8] voice flags, [0xEC], [0xF0].
    pub dv: u32,
    pub dec: u32,
    pub dp: u32,
    /// [0xF4] ticks before the next opcode, [0xF8] age.
    pub wait_value: i32,
    pub age: i32,
    pub porta_rest: i32,
    pub porta_step: i32,
    pub porta_duration: i32,
    /// [0x108] sound address of the bank.
    pub spu_bank: u32,
    pub last_note: i32,
    pub gap_duration: i16,
    pub gap_duration2: i16,
    pub loop_no: i16,
    pub bend: i16,
    pub bend_raw: i16,
    pub mismatch: i16,
    pub codes_count: u16,
    pub acc_tic: i16,
    pub height_end: i8,
    pub bend_span: u8,
    pub no_bank: u8,
    pub prog: u8,
    pub voice_value: u8,
    pub priority: u8,
    pub group: u8,
}
state_fields!(Track: pos, loop_pos, loop_cnt, loop_codes, loop_value, bank, ton, note, velocity, state_value, note3,
    vol, expr, pan, general, transp, lfo, adsr, random_height, random_vol, random_pan, random_duration, random_attack,
    ident, owner, dv, dec, dp, wait_value, age, porta_rest, porta_step, porta_duration, spu_bank, last_note,
    gap_duration, gap_duration2, loop_no, bend, bend_raw, mismatch, codes_count, acc_tic, height_end,
    bend_span, no_bank, prog, voice_value, priority, group);

impl Track {
    pub fn word_note(&self) -> [u8; 4] {
        [self.note, self.velocity, self.state_value, self.note3]
    }
}

/// LFO of a voice (vibrato [0x18], tremolo [0x28]).
#[derive(Clone, Copy, Debug, Default)]
pub struct LfoVoice {
    pub phase: u32,
    pub fade: i32,
    pub count_item: i32,
    pub delay_value: u16,
}
state_fields!(LfoVoice: phase, fade, count_item, delay_value);

/// Logical voice (0x74 bytes), one per voice of the chip.
#[derive(Clone, Copy, Debug, Default)]
pub struct Voice {
    pub track: Option<RefTrack>,
    /// Track whose voice follows volume, expression and pan [0x08..0x10].
    pub source: RefTrack,
    pub ton: u32,
    pub note_on: u8,
    pub velocity: i8,
    pub state_value: u8,
    pub vib: LfoVoice,
    pub trm: LfoVoice,
    pub random_height: i32,
    pub random_vol: i32,
    pub random_pan: i32,
    /// [0x4C] 2 = key-off to do, 4 = hold, 8 = muted, 0x40/0x80 = stereo, 0x100 noise,
    /// 0x200 modulation, 0x400..0x2000 bus, 0x4000.. random.
    pub dv: u32,
    pub height_value: i32,
    pub note: i32,
    pub adsr: u32,
    pub word64: u32,
    /// [0x68] 1 = pitch to write, 2 = volume to write.
    pub dirty: u32,
    pub env: i16,
}
state_fields!(Voice: track, source, ton, note_on, velocity, state_value, vib, trm, random_height, random_vol, random_pan, dv,
    height_value, note, adsr, word64, dirty, env);

/// Save of a track at the loop marker [0x28..0x338].
#[derive(Clone, Copy, Debug, Default)]
pub struct FrameOfReference {
    pub pos: u32,
    pub wait_value: i32,
    pub dp: u32,
    pub note: [u8; 4],
}
state_fields!(FrameOfReference: pos, wait_value, dp, note);

/// Sequence (0x390 bytes): 0 music, 1 outgoing music, 2 sound effects, 3 temporary.
#[derive(Clone, Debug, Default)]
pub struct Sequence {
    /// Block of tracks: (first track, address of the array in the heap, for its release).
    pub base: RefTrack,
    pub heap_value: u32,
    pub mark: u32,
    /// [0x0C] measure, position, length of a measure, next word.
    pub position: [i32; 4],
    pub vol: Ramp,
    pub markers: Vec<FrameOfReference>,
    pub rep_tempo: Ramp,
    pub rep_actives: i32,
    pub rep_position: [i32; 4],
    pub tempo: Ramp,
    /// [0x364] reverb depth.
    pub reverb: Ramp,
    /// [0x370] 1 marker set, 2 end requested, 0x10 paused, 0x200, 0x10000 stop with fade, 0x20000, 0x40000.
    pub flags_value: u32,
    /// [0x374] identifier of the music; -1 none.
    pub ident: i32,
    pub tics: i32,
    pub bank: i32,
    pub word380: i32,
    pub errors_value: u32,
    pub acc_tempo: i16,
    pub actives: i16,
    pub reserved: u8,
    pub count_value: u8,
    pub volume: i8,
    pub noise: u8,
}
state_fields!(Sequence: base, heap_value, mark, position, vol, markers, rep_tempo, rep_actives, rep_position, tempo, reverb,
    flags_value, ident, tics, bank, word380, errors_value, acc_tempo, actives, reserved, count_value, volume, noise);

/// Voice stream (0x70 bytes); 0 = core 0, 1 = core 1.
#[derive(Clone, Copy, Debug, Default)]
pub struct Stream {
    pub track: Option<RefTrack>,
    /// [0x04] IOP address of the current data.
    pub data_value: u32,
    pub position: i32,
    /// [0x10] 0 = read from the disc in a ring, otherwise in memory.
    pub source: i32,
    pub vol_voice: i32,
    pub flags_value: u32,
    /// [0x1C] mask of the two voices; 0 = stopped.
    pub mask_value: u32,
    pub voice_value: i32,
    pub initial_blocks: u32,
    pub blocks: u32,
    pub lu: u32,
    pub start_data: u32,
    pub word40: i32,
    pub slice_value: u32,
    pub word48: i32,
    pub slices: u32,
    pub vol: Ramp,
    pub pan: Ramp,
    pub height_value: u16,
    pub pos_disc: u32,
}
state_fields!(Stream: track, data_value, position, source, vol_voice, flags_value, mask_value, voice_value, initial_blocks, blocks, lu,
    start_data, word40, slice_value, word48, slices, vol, pan, height_value, pos_disc);

/// Pending transfer of a stream (0x14 bytes, after the mask at 0x6D2B0).
#[derive(Clone, Copy, Debug, Default)]
pub struct Transfer {
    pub spu_g: u32,
    pub spu_d: u32,
    pub size_value: u32,
    pub end_value: u32,
    /// 0 nothing, 1 fill (0xDAC4), 2 stop (0xC938).
    pub action: u8,
}
state_fields!(Transfer: spu_g, spu_d, size_value, end_value, action);

/// WD bank loaded (24 bytes @0x19308).
#[derive(Clone, Copy, Debug, Default)]
pub struct Bank {
    pub ident: i32,
    pub lru: i32,
    /// Header in the heap (0 = free entry), its size, sound address.
    pub header: u32,
    pub size_value: u32,
    pub spu: u32,
}
state_fields!(Bank: ident, lru, header, size_value, spu);

/// SEP sound effects packet (16 bytes @0x1938C).
#[derive(Clone, Copy, Debug, Default)]
pub struct Packet {
    pub ident: i32,
    pub data_value: u32,
    pub size_value: u32,
}
state_fields!(Packet: ident, data_value, size_value);

/// Music in memory (24 bytes @0x19338).
#[derive(Clone, Copy, Debug, Default)]
pub struct LoadedMusic {
    pub ident: i32,
    pub lru: i32,
    pub data_value: u32,
    pub size_value: u32,
}
state_fields!(LoadedMusic: ident, lru, data_value, size_value);
