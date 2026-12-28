//! The names PCSX2 gives to textures: `<texture>-<palette>-<format>` in hexadecimal. The player provides the pack; none is
//! included. 64-bit XXH3 hashes of the texture as laid out in graphics memory (256-byte blocks, left to right, then top to
//! bottom) and of its RGBA8 palette. Everything is computed from the disc's data, without any graphics memory.
use ffx_assets::tables::{COLUMN_TABLE_4, COLUMN_TABLE_8};
use twox_hash::xxhash3_64::Hasher;

pub const PSM_T8: u8 = 0x13;
pub const PSM_T4: u8 = 0x14;

/// Palette texture: `indices` = one byte per texel, line by line.
pub struct Texture<'a> { pub psm: u8, pub width_value: usize, pub height_value: usize, pub indices: &'a [u8], pub palette: &'a [[u8; 4]] }

/// Fingerprint of the texels. Formats that only fill part of each word (8H, 4HL, 4HH) and textures smaller than a block: indices
/// line by line, one byte each.
pub fn fingerprint_texels(t: &Texture) -> u64 {
    let (bl, bh) = match t.psm { PSM_T8 => (16, 16), PSM_T4 => (32, 16), _ => (usize::MAX, 0) };
    if t.width_value < bl || t.height_value < bh { return Hasher::oneshot(t.indices); }
    let mut range = Vec::with_capacity(t.width_value * t.height_value * if bl == 32 { 1 } else { 2 } / 2);
    for by in (0..t.height_value).step_by(bh) {
        for bx in (0..t.width_value).step_by(bl) {
            let mut block_value = [0u8; 256];
            for y in 0..bh {
                let line_value = &t.indices[(by + y) * t.width_value + bx..][..bl];
                for (x, &i) in line_value.iter().enumerate() {
                    if bl == 16 { block_value[COLUMN_TABLE_8[y][x] as usize] = i; } else { let n = COLUMN_TABLE_4[y][x] as usize; block_value[n / 2] |= (i & 15) << (4 * (n & 1)); }
                }
            }
            range.extend_from_slice(&block_value);
        }
    }
    Hasher::oneshot(&range)
}

pub fn fingerprint_palette(palette: &[[u8; 4]]) -> u64 { Hasher::oneshot(palette.as_flattened()) }

/// Name format: PSM, then log2 of the width and height. Bit 14 (texture alpha used) varies according to the drawing.
pub fn format(t: &Texture) -> u32 { t.psm as u32 | t.width_value.ilog2() << 6 | t.height_value.ilog2() << 10 }

/// Name of a texture: fingerprints of the texels and of the palette.
pub type Name = (u64, u64);

/// Name of a zone (x, y, width, height) of a sheet: PCSX2 then reads the indices line by line, one byte each.
pub fn name_value(t: &Texture, zone: [usize; 4]) -> Name {
    let [x, y, l, h] = zone;
    let texels = if (x, y, l, h) == (0, 0, t.width_value, t.height_value) { fingerprint_texels(t) } else {
        let z: Vec<u8> = (y..y + h).flat_map(|v| t.indices[v * t.width_value + x..][..l].iter().copied()).collect();
        Hasher::oneshot(&z)
    };
    (texels, fingerprint_palette(t.palette))
}

mod images;
pub use images::*;
