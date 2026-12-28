//! Tables read from the IRX of the user's disc (no game data in the crate).

/// Load address of the module in IOP memory.
pub const BASE: u32 = 0x1_0000;

pub struct Tables {
    /// D_016CC0: quarter wave of the vibratos.
    pub sinus: [i32; 512],
    /// D_018790: the twelve semitones.
    pub scale_notes: [u32; 12],
    /// D_0187C0: 256 fractions of a semitone.
    pub end_value: [u32; 256],
    /// D_018D70: pan law.
    pub pan: [u16; 256],
    /// D_018C70: pseudo-random sequence.
    pub random_value: [u8; 256],
    /// D_018FD4: silent ADPCM block looped, copied to 0x5010 of the sound memory.
    pub mute: [u8; 64],
    /// D_018768: size of the reverb zone per mode.
    pub zones_reverb: [u32; 10],
}

impl Tables {
    /// `irx`: content of IOPSOUND.IRX (141 425 bytes). `None` if it is not the known version.
    pub fn from_irx(irx: &[u8]) -> Option<Tables> {
        if irx.len() != 141_425 || irx.get(..4) != Some(b"\x7fELF") {
            return None;
        }
        let off = |a: usize| match a {
            0..0x16080 => 0xa0 + a,
            0x16080..0x16cb0 => 0x16120 + a - 0x16080,
            _ => 0x16d50 + a - 0x16cb0,
        };
        let w = |a: usize| u32::from_le_bytes(irx[off(a)..off(a) + 4].try_into().unwrap());
        Some(Tables {
            sinus: std::array::from_fn(|i| w(0x16CC0 + 4 * i) as i32),
            scale_notes: std::array::from_fn(|i| w(0x18790 + 4 * i)),
            end_value: std::array::from_fn(|i| w(0x187C0 + 4 * i)),
            pan: std::array::from_fn(|i| w(0x18D70 + 2 * i) as u16),
            random_value: std::array::from_fn(|i| irx[off(0x18C70 + i)]),
            mute: std::array::from_fn(|i| irx[off(0x18FD4 + i)]),
            zones_reverb: std::array::from_fn(|i| w(0x18768 + 4 * i)),
        })
    }

    /// Replacement tables for the tests without disc (computed scale, linear pan).
    pub fn synthetic() -> Tables {
        let mut mute = [0u8; 64];
        (mute[16], mute[17]) = (0x0C, 3);
        Tables {
            sinus: std::array::from_fn(|i| (65536.0 * (i as f64 * std::f64::consts::PI / 1024.0).sin()) as i32),
            scale_notes: std::array::from_fn(|i| (131072.0 * 2f64.powf(i as f64 / 12.0)) as u32),
            end_value: std::array::from_fn(|i| (65536.0 * 2f64.powf(i as f64 / 3072.0)) as u32),
            pan: std::array::from_fn(|i| (255 - i) as u16),
            random_value: std::array::from_fn(|i| (i * 151 + 7) as u8),
            mute,
            zones_reverb: [0x80, 0x26c0, 0x1f40, 0x4840, 0x6fe0, 0xade0, 0xf6c0, 0x18040, 0x18040, 0x3c00],
        }
    }
}
