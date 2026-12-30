//! Reading the FFX ISO: `cdrom.mdg` file table and extraction.
//!
//! Role: give access to the ~16,000 disc entries (including 7,300 game files) without going through
//! the emulated engine. The game files are NOT in ISO9660: the game reads raw sectors (`sceCdRead`, LSN,
//! sector count) according to the `cdrom.mdg` table stored at sector LSN 280 (131,072 bytes, 32,768 words).
//!
//! Format of a word (u32 little-endian), origin: reading of the PAL disc SCES-50491, checked against the
//! ISO9660 list (entries 0..12 = SCES_504.91, SYSTEM.CNF, ...) and against `FUN_001630b0` of the game
//! (size = (next sector - sector) * 2048 - value * 8):
//!   bits  0..22 : start sector (LSN)
//!   bits 22..24 : flag, 1 = compressed file (`lz.rs`), 2 = folder separator (size 0)
//!   bits 24..32 : value, number of 8-byte padding blocks at the end of the last sector
//! The end of the table is the first entry whose sector decreases.

use crate::disc_image::DiscValue;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

use crate::lz;

/// Size of a DVD data sector.
pub const SECTOR_VALUE: u64 = 2048;
/// Sector of the `cdrom.mdg` table.
pub const LSN_TABLE: u64 = 280;
/// Maximum size read from the table (64 sectors).
const SECTORS_TABLE: usize = 64;
const SECTOR_MASK: u32 = 0x3f_ffff;
const COMPRESSED_FLAG: u32 = 1;
const SEPARATOR_FLAG: u32 = 2;
const BYTES_PER_BLOCK_FILLING: u64 = 8;

/// One entry of the file table.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Input {
    /// Position in the table: STABLE identifier of the file (no name: the disc has none).
    pub index: u32,
    pub sector_value: u32,
    pub compressed: bool,
    pub separator: bool,
    /// Size in bytes on disc (compressed if `compressed`), without padding.
    pub disc_size: u64,
}

pub struct Iso {
    file_value: DiscValue,
    pub inputs: Vec<Input>,
}

impl Iso {
    /// Opens the image and reads the table (`LSN 280`).
    pub fn open_data(path_value: &Path) -> std::io::Result<Iso> {
        Self::from_disc(DiscValue::open_data(path_value)?)
    }

    /// Read the physical table for callers that use disc-specific file numbers.
    pub fn open_raw(path: &Path) -> std::io::Result<Iso> {
        Self::from_disc(DiscValue::open_raw(path)?)
    }

    fn from_disc(mut file_value: DiscValue) -> std::io::Result<Iso> {
        file_value.seek(SeekFrom::Start(LSN_TABLE * SECTOR_VALUE))?;
        let mut raw_value = vec![0u8; SECTORS_TABLE * SECTOR_VALUE as usize];
        file_value.read_exact(&mut raw_value)?;
        let words_value: Vec<u32> = raw_value.chunks_exact(4).map(|m| u32::from_le_bytes([m[0], m[1], m[2], m[3]])).collect();
        // end of table: first sector that decreases
        let mut count_value = 1;
        while count_value < words_value.len() && (words_value[count_value] & SECTOR_MASK) >= (words_value[count_value - 1] & SECTOR_MASK) {
            count_value += 1;
        }
        // the last entry (end-sector value) bounds the previous file
        let mut inputs = Vec::with_capacity(count_value);
        for i in 0..count_value - 1 {
            let word_value = words_value[i];
            let next_value = words_value[i + 1] & SECTOR_MASK;
            let sector_value = word_value & SECTOR_MASK;
            let flag = (word_value >> 22) & 3;
            let filling = (word_value >> 24) as u64 * BYTES_PER_BLOCK_FILLING;
            let raw_value = (next_value - sector_value) as u64 * SECTOR_VALUE;
            inputs.push(Input {
                index: i as u32,
                sector_value,
                compressed: flag == COMPRESSED_FLAG,
                separator: flag == SEPARATOR_FLAG,
                disc_size: raw_value.saturating_sub(filling),
            });
        }
        Ok(Iso { file_value, inputs })
    }

    /// File bytes as they are on disc (compressed if applicable).
    pub fn read_raw(&mut self, index: u32) -> std::io::Result<Vec<u8>> {
        let e = self.inputs[index as usize];
        let mut v = vec![0u8; e.disc_size as usize];
        self.file_value.seek(SeekFrom::Start(e.sector_value as u64 * SECTOR_VALUE))?;
        self.file_value.read_exact(&mut v)?;
        Ok(v)
    }

    /// Decompressed file content.
    pub fn read_data(&mut self, index: u32) -> std::io::Result<Vec<u8>> {
        let e = self.inputs[index as usize];
        let raw_value = self.read_raw(index)?;
        if e.compressed {
            lz::decompress(&raw_value).map_err(|er| std::io::Error::new(std::io::ErrorKind::InvalidData, er.0))
        } else {
            Ok(raw_value)
        }
    }
}
