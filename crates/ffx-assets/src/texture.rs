//! Decoding a texture from its LINEAR bytes (ISO or IMAGE stream) to RGBA8.
//!
//! Role: modern format, independent of the PS2 swizzle: the ISO bytes are pixels (or indices)
//! in reading order; the palette is the one from the ISO (16x16 or 8x2 CT32 in CSM1 storage order).
//! No VRAM, no swizzle table.
//! Inputs: image bytes, palette bytes (or `None`), PSM, width, height.
//! Output: `width * height * 4` bytes of RGBA8.

use crate::vram::{bits_stream, rgba_color, position_clut, PSM_CT16, PSM_CT16S, PSM_CT24, PSM_CT32, PSM_T4, PSM_T4HH, PSM_T4HL, PSM_T8, PSM_T8H};

/// Logical palette (index order) decoded from its stored form.
/// `stored_value`: CT32 bytes in reading order of a 16x16 block (8-bit indices, 1024 bytes)
/// or of an 8x2 block (4-bit indices, 64 bytes).
pub fn palette_from_bytes(stored_value: &[u8], eight_bits: bool) -> Vec<[u8; 4]> {
    palette_from_bytes_fmt(stored_value, eight_bits, PSM_CT32)
}

/// Same as `palette_from_bytes`; `cpsm` = `PSM_CT32` (4 bytes/entry) or `PSM_CT16`/`PSM_CT16S` (2 bytes).
pub fn palette_from_bytes_fmt(stored_value: &[u8], eight_bits: bool, cpsm: u8) -> Vec<[u8; 4]> {
    let n = if eight_bits { 256 } else { 16 };
    let block_width = if eight_bits { 16 } else { 8 };
    let size_value = if cpsm == PSM_CT32 { 4 } else { 2 };
    (0..n)
        .map(|idx| {
            let (x, y) = position_clut(eight_bits, idx);
            let o = (y * block_width + x) * size_value;
            match stored_value.get(o..o + size_value) {
                Some(p) if size_value == 4 => [p[0], p[1], p[2], p[3]],
                Some(p) => rgba_color(PSM_CT16, u16::from_le_bytes([p[0], p[1]]) as u32),
                None => [0; 4],
            }
        })
        .collect()
}

/// Decodes `bytes_value` (w x h pixels in format `psm`) to RGBA8. `palette`: see `palette_from_bytes`.
pub fn decode_rgba(bytes_value: &[u8], psm: u8, w: usize, h: usize, palette: Option<&[[u8; 4]]>) -> Option<Vec<u8>> {
    bits_stream(psm)?;
    let mut out = vec![0u8; w * h * 4];
    for n in 0..w * h {
        let px: [u8; 4] = match psm {
            PSM_CT32 => {
                let o = n * 4;
                let p = bytes_value.get(o..o + 4)?;
                [p[0], p[1], p[2], p[3]]
            }
            PSM_CT24 => {
                let o = n * 3;
                let p = bytes_value.get(o..o + 3)?;
                rgba_color(PSM_CT24, p[0] as u32 | (p[1] as u32) << 8 | (p[2] as u32) << 16)
            }
            PSM_CT16 | PSM_CT16S => {
                let o = n * 2;
                let p = bytes_value.get(o..o + 2)?;
                rgba_color(PSM_CT16, u16::from_le_bytes([p[0], p[1]]) as u32)
            }
            PSM_T8 | PSM_T8H => palette?[*bytes_value.get(n)? as usize],
            PSM_T4 | PSM_T4HL | PSM_T4HH => palette?[((bytes_value.get(n / 2)? >> ((n & 1) * 4)) & 15) as usize],
            _ => return None,
        };
        out[n * 4..n * 4 + 4].copy_from_slice(&px);
    }
    Some(out)
}

/// Writes an RGBA8 image as PNG.
pub fn write_png(path_value: &std::path::Path, w: usize, h: usize, rgba: &[u8]) -> std::io::Result<()> {
    let f = std::io::BufWriter::new(std::fs::File::create(path_value)?);
    let mut enc = png::Encoder::new(f, w as u32, h as u32);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    let mut w = enc.write_header().map_err(std::io::Error::other)?;
    w.write_image_data(rgba).map_err(std::io::Error::other)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn palette_8bits_permute_bits_3_and_4() {
        // stored entry j=8 (x=8,y=0) must be logical index 16 (bits 3 and 4 swapped)
        let mut st = vec![0u8; 1024];
        st[8 * 4..8 * 4 + 4].copy_from_slice(&[1, 2, 3, 4]);
        let p = palette_from_bytes(&st, true);
        assert_eq!(p[16], [1, 2, 3, 4]);
        assert_eq!(p[8], [0, 0, 0, 0]);
    }

    #[test]
    fn decode_t4_nibbles_order() {
        let pal: Vec<[u8; 4]> = (0..16).map(|i| [i as u8 * 10, 0, 0, 255]).collect();
        let rgba = decode_rgba(&[0x21], PSM_T4, 2, 1, Some(&pal)).unwrap();
        assert_eq!(&rgba[..4], &[10, 0, 0, 255]); // nibble bas = pixel 0
        assert_eq!(&rgba[4..8], &[20, 0, 0, 255]);
    }
}
