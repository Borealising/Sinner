//! GS swizzle copied EXACTLY from `ps2-gs-front/src/vram.rs` (itself copied from
//! `ps2-rt/src/gs_mem.rs`) and from `ps2-gs-front/src/tex.rs`.
//! Only change: the reads are made in the SOURCE BYTES of a transfer (via an inverse table
//! element -> rank), never in a VRAM of pixels.
//! `src/tables.rs` is a byte-for-byte copy of `gstables.rs`.

use crate::tables::*;

pub const VM_BYTES: usize = 4 * 1024 * 1024;

/// (storage bpp, page width, page height)
pub fn psm_info(psm: u8) -> Option<(u32, usize, usize)> {
    match psm {
        0 | 1 | 27 | 36 | 44 | 48 | 49 => Some((32, 64, 32)),
        2 | 10 | 50 | 58 => Some((16, 64, 64)),
        19 => Some((8, 128, 64)),
        20 => Some((4, 128, 128)),
        _ => None,
    }
}

/// Transferred bits per pixel (IMAGE) for a destination format.
pub fn trx_bpp(psm: u8) -> Option<u32> {
    match psm {
        27 => Some(8),
        36 | 44 => Some(4),
        1 => Some(24),
        _ => psm_info(psm).map(|i| i.0),
    }
}

/// Identical to `vram.rs::elem_index`.
#[inline]
pub fn elem_index(psm: u8, bp: u32, tbw: u32, x: usize, y: usize) -> Option<usize> {
    let (bpp, pw, ph) = psm_info(psm)?;
    let ep_block = 2048 / bpp as usize;
    let ep_page = ep_block * 32;
    let bwpg = (if pw == 64 { tbw as usize } else { (tbw as usize) >> 1 }).max(1);
    let (pwl, phl) = (pw.trailing_zeros() as usize, ph.trailing_zeros() as usize);
    let page = (y >> phl) * bwpg + (x >> pwl);
    let xp = x & (pw - 1);
    let yp = y & (ph - 1);
    let (mut block, col) = match psm {
        0 | 1 | 27 | 36 | 44 | 48 | 49 => {
            (BLOCK_TABLE_32[yp >> 3][xp >> 3] as usize, COLUMN_TABLE_32[yp & 7][xp & 7] as usize)
        }
        2 | 50 => {
            (BLOCK_TABLE_16[yp >> 3][xp >> 4] as usize, COLUMN_TABLE_16[yp & 7][xp & 15] as usize)
        }
        10 | 58 => {
            (BLOCK_TABLE_16S[yp >> 3][xp >> 4] as usize, COLUMN_TABLE_16[yp & 7][xp & 15] as usize)
        }
        19 => {
            (BLOCK_TABLE_8[yp >> 4][xp >> 4] as usize, COLUMN_TABLE_8[yp & 15][xp & 15] as usize)
        }
        _ => {
            (BLOCK_TABLE_4[yp >> 4][xp >> 5] as usize, COLUMN_TABLE_4[yp & 15][xp & 31] as usize)
        }
    };
    if psm >= 48 {
        block ^= 0x18;
    }
    let e = bp as usize * ep_block + page * ep_page + block * ep_block + col;
    Some(e & (VM_BYTES * 8 / bpp as usize - 1))
}

/// Byte address of element `e` in the VRAM (no extra swizzle).
#[inline]
pub fn elem_byte(psm: u8, e: usize) -> usize {
    let bpp = psm_info(psm).map(|i| i.0).unwrap_or(32);
    match bpp {
        32 => (e * 4) & (VM_BYTES - 1),
        16 => (e * 2) & (VM_BYTES - 1),
        8 => e & (VM_BYTES - 1),
        _ => (e >> 1) & (VM_BYTES - 1),
    }
}

/// Identical to `vram.rs::c16_to_rgba`.
#[inline]
pub fn c16_to_rgba(c: u32, texa: u64) -> [u8; 4] {
    let r = ((c & 0x1f) << 3) as u8;
    let g = (((c >> 5) & 0x1f) << 3) as u8;
    let b = (((c >> 10) & 0x1f) << 3) as u8;
    let ta0 = (texa & 0xff) as u8;
    let ta1 = ((texa >> 32) & 0xff) as u8;
    let aem = texa & (1 << 15) != 0;
    let a = if c & 0x8000 != 0 {
        ta1
    } else if aem && c & 0x7fff == 0 {
        0
    } else {
        ta0
    };
    [r, g, b, a]
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn identity_swizzle_known_positions() {
        // Reproduces the assertions of `vram.rs::swizzle_psmct32_known_positions`.
        let e = elem_index(0, 0, 1, 0, 0).unwrap();
        assert_eq!(e, 0);
        let e8 = elem_index(0, 0, 1, 8, 0).unwrap();
        assert_eq!(e8, 64); // block 1 (64 elements of 32 bits per 256-byte block)
        let e32 = elem_index(0, 0, 1, 0, 8).unwrap();
        assert_eq!(e32, 128); // block 2
        assert_eq!(elem_index(19, 0, 2, 0, 0).unwrap(), 0);
    }
}
