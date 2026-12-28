//! Reverb of the chip (documented SPU scheme: 4 reflections, 4 combs,
//! 2 all-pass), computed at 24 kHz. NOT ESTABLISHED by the driver's C: the
//! settings come from LIBSD.IRX and are supplied by the caller (`Preset`).
//! The current emulation ignores it.

use super::BLOCK;
use crate::reader::{state_fields, State, Reader};

/// The 32 registers of a mode, in hardware order: dAPF1, dAPF2, vIIR, vCOMB1..4, vWALL,
/// vAPF1, vAPF2, mLSAME, mRSAME, mLCOMB1, mRCOMB1, mLCOMB2, mRCOMB2, dLSAME, dRSAME, mLDIFF,
/// mRDIFF, mLCOMB3, mRCOMB3, mLCOMB4, mRCOMB4, dLDIFF, dRDIFF, mLAPF1, mRAPF1, mLAPF2,
/// mRAPF2, vLIN, vRIN. The addresses are in units of 8 bytes of 16-bit samples.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Preset {
    pub reg: [u16; 32],
    /// Size of the work area, in samples.
    pub size_value: u32,
}
state_fields!(Preset: reg, size_value);

#[derive(Clone, Debug, Default)]
pub struct Reverb {
    pub preset: Option<Preset>,
    zone: Vec<i16>,
    pos: usize,
    phase: bool,
    output: [i32; 2],
}

impl State for Reverb {
    fn write_value(&self, w: &mut Vec<u8>) {
        self.preset.write_value(w);
        self.zone.write_value(w);
        self.pos.write_value(w);
        self.phase.write_value(w);
        self.output.write_value(w);
    }
    fn read_value(&mut self, r: &mut Reader) {
        self.preset.read_value(r);
        self.zone.read_value(r);
        self.pos.read_value(r);
        self.phase.read_value(r);
        self.output.read_value(r);
    }
}

impl Reverb {
    pub fn rule(&mut self, p: Option<Preset>) {
        self.preset = p.filter(|p| p.size_value > 8);
        self.zone = vec![0; self.preset.map_or(0, |p| p.size_value as usize)];
        self.pos = 0;
        self.output = [0; 2];
    }

    fn step(&mut self, p: &Preset, input: [i32; 2]) -> [i32; 2] {
        let n = self.zone.len();
        let pos = self.pos;
        let idx = |a: u16, d: i64| ((pos as i64 + i64::from(a) * 4 + d).rem_euclid(n as i64)) as usize;
        let z = &mut self.zone;
        let v = |i: usize| i64::from(p.reg[i] as i16);
        let [d1, d2] = [p.reg[0], p.reg[1]];
        let l = (i64::from(input[0]) * v(30)) >> 15;
        let r = (i64::from(input[1]) * v(31)) >> 15;
        let sat = |x: i64| x.clamp(-32768, 32767) as i16;
        // (destination, source, input): same sides then crossed sides
        for (m, d, x) in [(10, 16, l), (11, 17, r), (18, 25, l), (19, 24, r)] {
            let before_value = i64::from(z[idx(p.reg[m], -1)]);
            let t = x + ((i64::from(z[idx(p.reg[d], 0)]) * v(7)) >> 15) - before_value;
            z[idx(p.reg[m], 0)] = sat(((t * v(2)) >> 15) + before_value);
        }
        let mut out = [0i32; 2];
        for (side_value, o) in out.iter_mut().enumerate() {
            let mut s = 0i64;
            for (c, m) in [(3, 12), (4, 14), (5, 20), (6, 22)] {
                s += (v(c) * i64::from(z[idx(p.reg[m + side_value], 0)])) >> 15;
            }
            for (vol, m, d) in [(8, 26, d1), (9, 28, d2)] {
                let a = idx(p.reg[m + side_value], -(i64::from(d) * 4));
                let lag = i64::from(z[a]);
                s -= (v(vol) * lag) >> 15;
                let s2 = sat(s);
                z[idx(p.reg[m + side_value], 0)] = s2;
                s = ((i64::from(s2) * v(vol)) >> 15) + lag;
            }
            *o = i32::from(sat(s));
        }
        self.pos = (self.pos + 1) % n;
        out
    }

    /// Input at 48 kHz, computation at 24 kHz (one sample in two, output held).
    pub(super) fn process(&mut self, e: &[[i32; BLOCK]; 2], s: &mut [[i32; BLOCK]; 2], n: usize) {
        let Some(p) = self.preset else { return };
        for k in 0..n {
            if !self.phase {
                self.output = self.step(&p, [e[0][k], e[1][k]]);
            }
            self.phase = !self.phase;
            s[0][k] = self.output[0];
            s[1][k] = self.output[1];
        }
    }
}
