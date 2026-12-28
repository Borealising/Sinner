//! Unfolding of the 4-bit textures of the ISO stored "as a CT32 stream".
//!
//! Role: in `MAP1` containers, the [descriptor][image] blocks of PSMT4 format (psm 20) do NOT contain
//! the pixels in reading order: their bytes are those of a PSMCT32 transfer of `width/2` x `height/4`
//! words (measured: texture dbp 12544 of file 10293, 32,768 bytes written as CT32 128x64 then reread as
//! T4 256x256 = the 32,768 bytes of the VRAM, 0 difference; tool `ffx-hyp`). In other words the file is the
//! memory image of the texture, stored in the order of a CT32 send (fast for the DMA), whereas the
//! PSMT8 / PSMT8H / PSMT4HL / PSMT4HH blocks are in reading order.
//!
//! Inputs: `stream_value` (block bytes in the decompressed file), `width_value`, `height_value` of the T4 texture,
//! `tbw` (buffer width in units of 64 pixels, dbw field of the descriptor).
//! Output: the `width*height/2` image bytes in reading order, 2 pixels per byte (even pixel = low nibble),
//! directly usable by `texture::decode_rgba(PSM_T4)`.
//! No VRAM is allocated: for each T4 pixel we only compute which byte of the stream the GS would have
//! found it in (GS address of the nibble -> CT32 word -> rank in the stream).

use crate::swizzle::elem_index;
use crate::vram::{PSM_CT32, PSM_T4};

/// Buffer width (in units of 64 words) of the CT32 transfer equivalent to a T4 texture of buffer width
/// `tbw`: one T4 page (128 pixels) occupies one CT32 page (64 words).
pub fn dbw_ct32(tbw: u32) -> u32 {
    (tbw / 2).max(1)
}

/// Unfolding of a T4 texture stored as a CT32 stream (see the module header).
/// Returns `None` if `stream_value` is too short for `width_value` x `height_value`.
pub fn t4_from_stream_ct32(stream_value: &[u8], width_value: usize, height_value: usize, tbw: u32) -> Option<Vec<u8>> {
    let words_per_line = width_value / 2;
    let lines_value = height_value / 4;
    if stream_value.len() < words_per_line * lines_value * 4 || width_value % 8 != 0 || height_value % 4 != 0 {
        return None;
    }
    let table = table_unfolding(width_value, height_value, tbw)?;
    let mut image = vec![0u8; width_value * height_value / 2];
    for (output, pair) in image.iter_mut().zip(table.chunks_exact(2)) {
        let nibble = |q: u32| (stream_value[(q >> 1) as usize] >> ((q & 1) * 4)) & 15;
        *output = nibble(pair[0]) | nibble(pair[1]) << 4;
    }
    Some(image)
}

/// For each T4 pixel (in reading order): rank of the nibble in the stream.
type Table = std::sync::Arc<[u32]>;
/// The same few dimensions come back in all the files: the table is computed only once.
static TABLES: std::sync::Mutex<Vec<((usize, usize, u32), Table)>> = std::sync::Mutex::new(Vec::new());

fn table_unfolding(width_value: usize, height_value: usize, tbw: u32) -> Option<Table> {
    let key_value = (width_value, height_value, tbw);
    let mut tables = TABLES.lock().unwrap();
    if let Some((_, t)) = tables.iter().find(|(c, _)| *c == key_value) {
        return Some(t.clone());
    }
    let words_per_line = width_value / 2;
    let lines_value = height_value / 4;
    let dbw = dbw_ct32(tbw);
    // rank of the CT32 word in the stream, indexed by the GS word address (base 0); u32::MAX = never written
    let mut word_rank = vec![u32::MAX; words_per_line * lines_value * 2 + 4096];
    for line_value in 0..lines_value {
        for column in 0..words_per_line {
            let word_address = elem_index(PSM_CT32, 0, dbw, column, line_value)?;
            if word_address >= word_rank.len() {
                word_rank.resize(word_address + 1, u32::MAX);
            }
            word_rank[word_address] = (line_value * words_per_line + column) as u32;
        }
    }
    let mut table = Vec::with_capacity(width_value * height_value);
    for y in 0..height_value {
        for x in 0..width_value {
            let nibble = elem_index(PSM_T4, 0, tbw, x, y)?;
            let byte_memory = nibble >> 1;
            let rank = *word_rank.get(byte_memory >> 2)?;
            if rank == u32::MAX {
                return None;
            }
            table.push((rank * 4 + (byte_memory & 3) as u32) * 2 + (nibble & 1) as u32);
        }
    }
    let table: Table = table.into();
    tables.push((key_value, table.clone()));
    Some(table)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vram::{Vram, VRAM_BYTES};

    /// Reference: write the stream as CT32 into a blank VRAM then reread as T4 (what the GS does).
    fn per_vram(stream_value: &[u8], l: usize, h: usize, tbw: u32) -> Vec<u8> {
        let mut v = Vram::from_value(&vec![0u8; VRAM_BYTES]);
        v.transfer(PSM_CT32, 0, dbw_ct32(tbw), 0, 0, l / 2, h / 4, stream_value);
        v.bytes_linear(PSM_T4, 0, tbw, l, h)
    }

    #[test]
    fn unfolding_t4_equal_a_vram() {
        for &(l, h, tbw) in &[(256usize, 256usize, 4u32), (128, 128, 2), (256, 128, 4), (64, 64, 1)] {
            let stream_value: Vec<u8> = (0..l * h / 2).map(|i| (i.wrapping_mul(2654435761usize) >> 7) as u8).collect();
            assert_eq!(t4_from_stream_ct32(&stream_value, l, h, tbw).unwrap(), per_vram(&stream_value, l, h, tbw), "{l}x{h} tbw{tbw}");
        }
    }
}
