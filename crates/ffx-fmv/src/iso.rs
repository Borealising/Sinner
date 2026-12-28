//! Minimal reading of FFX's ISO: `cdrom.mdg` table (LSN 280).
//!
//! Role: find the video files (uncompressed) by their table index and read
//! their raw bytes from the image, without going through the emulator. Limited reimplementation of
//! `gpu/ffx-assets/src/iso.rs` (same measured format: u32 word, 22 bits of sector, 2 flag bits,
//! 8 bits of padding per blocks of 8 bytes), restricted to the
//! uncompressed files, which include the videos.

use ffx_assets::disc_image::DiscValue;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

/// Size of a data sector of the DVD.
pub const SECTOR_VALUE: u64 = 2048;
/// Sector of the `cdrom.mdg` table.
const LSN_TABLE: u64 = 280;
/// Maximum size read from the table (64 sectors).
const SECTORS_TABLE: usize = 64;
const SECTOR_MASK: u32 = 0x3f_ffff;
const COMPRESSED_FLAG: u32 = 1;
const SEPARATOR_FLAG: u32 = 2;

/// One entry of the disc's file table.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FileInput {
    /// Stable index in the table (no name on this disc).
    pub index: u32,
    /// Start sector (LSN).
    pub sector_value: u32,
    /// `true` if the file is compressed (LZ type 1/2, see ffx-assets).
    pub compressed: bool,
    /// `true` for a folder separator (size 0).
    pub separator: bool,
    /// Size in bytes on the disc (without the final padding).
    pub disc_size: u64,
}

/// Open ISO image, file table loaded.
pub struct IsoFmv {
    file_value: DiscValue,
    /// All the entries of the table, in disc order.
    pub inputs: Vec<FileInput>,
}

impl IsoFmv {
    /// Role: open the image and read the `cdrom.mdg` table (LSN 280).
    /// Inputs: path of the ISO. Outputs: `IsoFmv` or an I/O error.
    /// Origin: format measured in `gpu/ffx-assets/src/iso.rs:50-81`.
    pub fn open_data(path_value: &Path) -> std::io::Result<IsoFmv> {
        let mut file_value = DiscValue::open_data(path_value)?;
        file_value.seek(SeekFrom::Start(LSN_TABLE * SECTOR_VALUE))?;
        let mut raw_value = vec![0u8; SECTORS_TABLE * SECTOR_VALUE as usize];
        file_value.read_exact(&mut raw_value)?;
        let words_value: Vec<u32> = raw_value
            .chunks_exact(4)
            .map(|m| u32::from_le_bytes([m[0], m[1], m[2], m[3]]))
            .collect();
        // End of table: first entry whose sector decreases.
        let mut count_value = 1;
        while count_value < words_value.len() && (words_value[count_value] & SECTOR_MASK) >= (words_value[count_value - 1] & SECTOR_MASK) {
            count_value += 1;
        }
        let mut inputs = Vec::with_capacity(count_value);
        for i in 0..count_value - 1 {
            let word_value = words_value[i];
            let next_value = words_value[i + 1] & SECTOR_MASK;
            let sector_value = word_value & SECTOR_MASK;
            let flag = (word_value >> 22) & 3;
            let filling = (word_value >> 24) as u64 * 8;
            let raw_bytes = (next_value - sector_value) as u64 * SECTOR_VALUE;
            inputs.push(FileInput {
                index: i as u32,
                sector_value,
                compressed: flag == COMPRESSED_FLAG,
                separator: flag == SEPARATOR_FLAG,
                disc_size: raw_bytes.saturating_sub(filling),
            });
        }
        Ok(IsoFmv { file_value, inputs })
    }

    /// Role: read the raw bytes of an uncompressed file.
    /// Inputs: table index. Outputs: bytes as they are on the disc.
    /// Panics if the file is compressed (the videos are not; use
    /// `ffx-assets` for compressed files).
    pub fn read_raw(&mut self, index: u32) -> std::io::Result<Vec<u8>> {
        let e = self.inputs[index as usize];
        assert!(
            !e.compressed,
            "ffx-fmv only reads uncompressed files (index {index})"
        );
        let mut v = vec![0u8; e.disc_size as usize];
        self.file_value
            .seek(SeekFrom::Start(e.sector_value as u64 * SECTOR_VALUE))?;
        self.file_value.read_exact(&mut v)?;
        Ok(v)
    }
}

impl IsoFmv {
    /// Role: read a slice of an uncompressed file (streamed reading of the videos).
    /// Returns the number of bytes read (0 = end of file).
    pub fn read_slice(&mut self, index: u32, offset: u64, buffer_value: &mut [u8]) -> std::io::Result<usize> {
        let e = self.inputs[index as usize];
        assert!(!e.compressed, "ffx-fmv only reads uncompressed files (index {index})");
        let n = (e.disc_size.saturating_sub(offset) as usize).min(buffer_value.len());
        self.file_value.seek(SeekFrom::Start(e.sector_value as u64 * SECTOR_VALUE + offset))?;
        self.file_value.read_exact(&mut buffer_value[..n])?;
        Ok(n)
    }
}
