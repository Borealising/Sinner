//! GS VRAM model **for verification only** (never in the native engine).
//!
//! Role: replay the IMAGE transfers of a GS dump into a 4 MiB VRAM with the exact GS swizzle, reread textures
//! (with their CLUT) and extract their LINEAR bytes (what the game sends, without swizzle). These bytes serve as a key
//! to find the texture in the ISO (`matching.rs`), and the RGBA pixels serve as a reference to prove that the
//! direct decoding from the ISO (`texture.rs`) gives the same result.
//! Origin: `ffx-texcache/src/swizzle.rs` (copy of `ps2-gs-front/src/vram.rs`).

use crate::swizzle::{c16_to_rgba, elem_byte, elem_index, psm_info};

pub const VRAM_BYTES: usize = 4 * 1024 * 1024;

/// GS pixel formats supported (GS PSM codes).
pub const PSM_CT32: u8 = 0;
pub const PSM_CT24: u8 = 1;
pub const PSM_CT16: u8 = 2;
pub const PSM_CT16S: u8 = 10;
pub const PSM_T8: u8 = 19;
pub const PSM_T4: u8 = 20;
pub const PSM_T8H: u8 = 27;
pub const PSM_T4HL: u8 = 36;
pub const PSM_T4HH: u8 = 44;

/// Bits per pixel in the IMAGE stream (hence in the ISO) for a format.
pub fn bits_stream(psm: u8) -> Option<u32> {
    match psm {
        PSM_CT32 => Some(32),
        PSM_CT24 => Some(24),
        PSM_CT16 | PSM_CT16S => Some(16),
        PSM_T8 | PSM_T8H => Some(8),
        PSM_T4 | PSM_T4HL | PSM_T4HH => Some(4),
        _ => None,
    }
}

/// The format is indexed (requires a CLUT).
pub fn is_indexed(psm: u8) -> bool {
    matches!(psm, PSM_T8 | PSM_T4 | PSM_T8H | PSM_T4HL | PSM_T4HH)
}

pub struct Vram {
    pub bytes_value: Vec<u8>,
    /// Identifier of the writer of each 256-byte block (0 = initial VRAM of the dump;
    /// k + 1 = k-th IMAGE transfer; COPY_LOCALE_BIT | k = k-th local -> local copy).
    pub author: Vec<u32>,
    /// Identifier assigned to the writes in progress (see `author`).
    pub current: u32,
}

/// Bit of `Vram::author` marking a block written by a local -> local copy (TRXDIR 2).
pub const COPY_LOCALE_BIT: u32 = 1 << 31;

impl Vram {
    pub fn from_value(bytes_value: &[u8]) -> Vram {
        assert_eq!(bytes_value.len(), VRAM_BYTES);
        Vram { bytes_value: bytes_value.to_vec(), author: vec![0; VRAM_BYTES / 256], current: 0 }
    }

    /// Reads pixel (x, y) as stored: raw value (index or colour) according to `psm`.
    pub fn read_pixel(&self, psm: u8, tbp: u32, tbw: u32, x: usize, y: usize) -> u32 {
        let Some(e) = elem_index(psm, tbp, tbw, x, y) else { return 0 };
        let o = elem_byte(psm, e);
        let v = &self.bytes_value;
        match psm {
            PSM_CT32 => u32::from_le_bytes([v[o], v[o + 1], v[o + 2], v[o + 3]]),
            PSM_CT24 => u32::from_le_bytes([v[o], v[o + 1], v[o + 2], 0]),
            PSM_CT16 | PSM_CT16S => u16::from_le_bytes([v[o], v[o + 1]]) as u32,
            PSM_T8 => v[o] as u32,
            PSM_T4 => ((v[o] >> ((e & 1) * 4)) & 15) as u32,
            PSM_T8H => v[o + 3] as u32,
            PSM_T4HL => (v[o + 3] & 15) as u32,
            PSM_T4HH => (v[o + 3] >> 4) as u32,
            _ => 0,
        }
    }

    /// Writes pixel (x, y) (raw value).
    pub fn write_pixel(&mut self, psm: u8, tbp: u32, tbw: u32, x: usize, y: usize, val: u32) {
        let Some(e) = elem_index(psm, tbp, tbw, x, y) else { return };
        let o = elem_byte(psm, e);
        self.author[o / 256] = self.current;
        let v = &mut self.bytes_value;
        match psm {
            PSM_CT32 => v[o..o + 4].copy_from_slice(&val.to_le_bytes()),
            PSM_CT24 => v[o..o + 3].copy_from_slice(&val.to_le_bytes()[..3]),
            PSM_CT16 | PSM_CT16S => v[o..o + 2].copy_from_slice(&(val as u16).to_le_bytes()),
            PSM_T8 => v[o] = val as u8,
            PSM_T4 => {
                let dec = (e & 1) * 4;
                v[o] = (v[o] & !(15 << dec)) | (((val & 15) as u8) << dec);
            }
            PSM_T8H => v[o + 3] = val as u8,
            PSM_T4HL => v[o + 3] = (v[o + 3] & 0xf0) | (val & 15) as u8,
            PSM_T4HH => v[o + 3] = (v[o + 3] & 0x0f) | (((val & 15) as u8) << 4),
            _ => {}
        }
    }

    /// Host -> local transfer (TRXDIR 0): `stream_value` = bytes of the IMAGE packet, rectangle
    /// (`sx`,`sy`) of size `w` x `h`, reading order line by line.
    pub fn transfer(&mut self, psm: u8, dbp: u32, dbw: u32, sx: usize, sy: usize, w: usize, h: usize, stream_value: &[u8]) {
        let Some(bits) = bits_stream(psm) else { return };
        for line_value in 0..h {
            for col in 0..w {
                let n = line_value * w + col;
                let val = match bits {
                    32 => rd(stream_value, n * 4, 4),
                    24 => rd(stream_value, n * 3, 3),
                    16 => rd(stream_value, n * 2, 2),
                    8 => rd(stream_value, n, 1),
                    _ => match stream_value.get(n / 2) {
                        Some(b) => ((b >> ((n & 1) * 4)) & 15) as u32,
                        None => return,
                    },
                };
                if n * bits as usize / 8 >= stream_value.len() {
                    return;
                }
                self.write_pixel(psm, dbp, dbw, sx + col, sy + line_value, val);
            }
        }
    }

    /// LINEAR bytes of a texture (w x h), as the game sends them by IMAGE.
    pub fn bytes_linear(&self, psm: u8, tbp: u32, tbw: u32, w: usize, h: usize) -> Vec<u8> {
        let bits = bits_stream(psm).unwrap_or(32) as usize;
        let mut out = vec![0u8; (w * h * bits + 7) / 8];
        for y in 0..h {
            for x in 0..w {
                let n = y * w + x;
                let v = self.read_pixel(psm, tbp, tbw, x, y);
                match bits {
                    32 => out[n * 4..n * 4 + 4].copy_from_slice(&v.to_le_bytes()),
                    24 => out[n * 3..n * 3 + 3].copy_from_slice(&v.to_le_bytes()[..3]),
                    16 => out[n * 2..n * 2 + 2].copy_from_slice(&(v as u16).to_le_bytes()),
                    8 => out[n] = v as u8,
                    _ => out[n / 2] |= ((v & 15) as u8) << ((n & 1) * 4),
                }
            }
        }
        out
    }

    /// CLUT (CSM1) loaded from the VRAM: 256 entries for an 8-bit index, 16 for 4 bits.
    /// Returns the raw colours (u32 CT32 or u16 CT16 extended) in the LOGICAL ORDER of the indices.
    pub fn clut(&self, psm_tex: u8, cbp: u32, cpsm: u8, csa: u32) -> Vec<u32> {
        let eight_value = matches!(psm_tex, PSM_T8 | PSM_T8H);
        let n = if eight_value { 256 } else { 16 };
        let psm = if cpsm == 0 || cpsm == 1 { PSM_CT32 } else { cpsm };
        let (_, _, _) = psm_info(psm).unwrap_or((32, 64, 32));
        let _ = csa; // csa = position in the GS CLUT buffer: no effect on the content of the entries
        (0..n)
            .map(|idx| {
                let (x, y) = position_clut(eight_value, idx);
                self.read_pixel(psm, cbp, 1, x, y)
            })
            .collect()
    }
}

/// Position (x, y) of entry `idx` of the CLUT in its block: 8 bits = 16x16 block whose
/// bits 3 and 4 of the index are swapped (CSM1 reordering); 4 bits = 8x2 block.
pub fn position_clut(eight_value: bool, idx: usize) -> (usize, usize) {
    if eight_value {
        let j = (idx & 0xe7) | ((idx & 0x08) << 1) | ((idx & 0x10) >> 1);
        (j & 15, j >> 4)
    } else {
        (idx & 7, (idx >> 3) & 1)
    }
}

fn rd(b: &[u8], o: usize, n: usize) -> u32 {
    let mut v = 0u32;
    for i in 0..n {
        v |= (*b.get(o + i).unwrap_or(&0) as u32) << (8 * i);
    }
    v
}

/// Converts a raw CLUT/pixel colour to RGBA8 (CT24: alpha 0x80 by default, as TEXA reset).
pub fn rgba_color(cpsm: u8, c: u32) -> [u8; 4] {
    match cpsm {
        PSM_CT32 => [c as u8, (c >> 8) as u8, (c >> 16) as u8, (c >> 24) as u8],
        PSM_CT24 => [c as u8, (c >> 8) as u8, (c >> 16) as u8, 0x80],
        _ => c16_to_rgba(c, TEXA_DEFAULT),
    }
}

/// Default TEXA: TA0 = TA1 = 0x80, AEM = 0.
pub const TEXA_DEFAULT: u64 = 0x80 | (0x80u64 << 32);
