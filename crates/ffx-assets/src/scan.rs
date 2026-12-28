//! Finding textures in the ISO files by their transfer descriptor.
//!
//! Role: the FFX containers (`MAP1` maps, combat modules, ...) store each texture as a
//! block `[descriptor 128 bytes][image bytes]` ready to be sent to the GS. This module finds these blocks
//! in a decompressed file without knowing the container, and returns for each one the original VRAM
//! destination (dbp, dbw), the format, the size and the offset of the image bytes.
//! Descriptor format (read on 23 blocks of file 10293, checked against the transfers of a GS dump:
//! the `dbp` 12032, 12288, 12672, 13056, 13440, 15360 ... match):
//!   +0x00 u32 type (always 2)        +0x04 u32 size = image bytes + 0x40
//!   +0x40 u32 = 1                    +0x44 u32 dbp (VRAM page, units of 64 words)
//!   +0x48 u32 dbw (buffer width/64)  +0x4c u32 psm   +0x50 u32 width   +0x54 u32 height
//!   +0x80 linear image bytes (`width*height*bits/8`)
//! The palette is NOT in the descriptor: it is stored elsewhere (array of 1024-byte blocks),
//! its association with the texture still has to be decoded.

use crate::vram::bits_stream;

const HEADER_SIZE: usize = 0x80;
const PARAMS_OFFSET: usize = 0x40;
const TYPE_BLOCK_TEXTURE: u32 = 2;
const WIDTH_MAX: u32 = 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Descriptor {
    /// Offset of the descriptor in the file.
    pub offset: usize,
    pub dbp: u32,
    pub dbw: u32,
    pub psm: u8,
    pub width_value: u32,
    pub height_value: u32,
}

impl Descriptor {
    /// Offset of the image bytes.
    pub fn data_value(&self) -> usize {
        self.offset + HEADER_SIZE
    }
    pub fn bytes_image(&self) -> usize {
        (self.width_value as usize * self.height_value as usize * bits_stream(self.psm).unwrap_or(32) as usize + 7) / 8
    }
}

fn u32le(d: &[u8], o: usize) -> u32 {
    u32::from_le_bytes([d[o], d[o + 1], d[o + 2], d[o + 3]])
}

fn pow2(v: u32) -> bool {
    (8..=WIDTH_MAX).contains(&v) && v.is_power_of_two()
}

/// All texture descriptors of a decompressed file (offsets multiple of 16).
pub fn descriptors(d: &[u8]) -> Vec<Descriptor> {
    let mut v = vec![];
    let mut o = 0;
    while o + HEADER_SIZE <= d.len() {
        if u32le(d, o) == TYPE_BLOCK_TEXTURE && u32le(d, o + PARAMS_OFFSET) == 1 {
            let (dbp, dbw, psm, w, h) = (u32le(d, o + 0x44), u32le(d, o + 0x48), u32le(d, o + 0x4c), u32le(d, o + 0x50), u32le(d, o + 0x54));
            if dbp < 0x4000 && (1..=16).contains(&dbw) && psm < 64 && pow2(w) && pow2(h) {
                if let Some(bits) = bits_stream(psm as u8) {
                    let size_value = (w as usize * h as usize * bits as usize + 7) / 8;
                    let ok_size = u32le(d, o + 4) as usize == size_value + PARAMS_OFFSET;
                    if ok_size && o + HEADER_SIZE + size_value <= d.len() {
                        v.push(Descriptor { offset: o, dbp, dbw, psm: psm as u8, width_value: w, height_value: h });
                        o += HEADER_SIZE + size_value;
                        o = (o + 15) & !15;
                        continue;
                    }
                }
            }
        }
        o += 16;
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn find_again_block_texture() {
        let mut d = vec![0u8; 0x80 + 16 * 8 + 32];
        d[0] = 2;
        let size_value = 16 * 8 + 0x40;
        d[4..8].copy_from_slice(&(size_value as u32).to_le_bytes());
        for (i, v) in [1u32, 0x3c00, 4, 19, 16, 8].iter().enumerate() {
            d[0x40 + 4 * i..0x44 + 4 * i].copy_from_slice(&v.to_le_bytes());
        }
        let r = descriptors(&d);
        assert_eq!(r.len(), 1);
        assert_eq!((r[0].dbp, r[0].psm, r[0].width_value, r[0].height_value, r[0].data_value(), r[0].bytes_image()), (0x3c00, 19, 16, 8, 0x80, 128));
    }
}
