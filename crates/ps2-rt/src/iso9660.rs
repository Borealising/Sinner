//! Minimal ISO 9660 reader, enough to start the game from its original
//! disc image (no manual extraction).
//!
//! What the module reads:
//!   * the primary volume descriptor (sector 16, identifier "CD001");
//!   * the directory records (a whole sector, with the records that do not
//!     cross the sector boundary);
//!   * the files of the root and of the subfolders, with the names of the
//!     disc ("SCES_504.91;1", "SYSTEM.CNF;1", ...).
//!
//! What it does not read (not needed here): Joliet/Rock Ridge, multi-session
//! images, multi-extent records, UDF. The FFX ISO (PAL FR) is a simple
//! ISO 9660 image: one primary descriptor, a single root without
//! subfolder.
//!
//! Block size: that of the descriptor (2048 on all PS2 images); the
//! address of a record is a logical sector number.

use ffx_assets::disc_image::DiscValue;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

/// Size of a logical sector when the descriptor does not give it.
const SECTOR_DEFAULT: u32 = 2048;
/// Sector of the primary volume descriptor (ISO 9660 standard).
const SECTOR_PVD: u64 = 16;

/// Disc image read error.
#[derive(Debug)]
pub enum IsoError {
    /// Opening/reading the image file is impossible.
    Io(String),
    /// Sector 16 is not an ISO 9660 primary volume descriptor.
    IsoStep(String),
    /// The requested path does not exist in the image.
    NotFound(String),
    /// A directory record is inconsistent (zero length in a non-empty
    /// sector, size outside the image...).
    Format(String),
}

impl std::fmt::Display for IsoError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            IsoError::Io(m) => write!(f, "disc image I/O: {m}"),
            IsoError::IsoStep(m) => write!(f, "disc image is not ISO 9660: {m}"),
            IsoError::NotFound(m) => write!(f, "path not in the image: {m}"),
            IsoError::Format(m) => write!(f, "invalid directory record: {m}"),
        }
    }
}

impl std::error::Error for IsoError {}

impl From<std::io::Error> for IsoError {
    fn from(e: std::io::Error) -> Self {
        IsoError::Io(e.to_string())
    }
}

/// Directory entry (file or folder).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    /// Name as on the disc, without the version suffix (";1").
    pub name: String,
    /// Number of the first logical sector of the data.
    pub extent: u32,
    /// Size in bytes (0 for a folder if the image does not give it).
    pub size: u32,
    /// True for a folder.
    pub is_dir: bool,
}

/// Open image: file + geometry read from the primary descriptor.
pub struct Iso {
    file: DiscValue,
    path: PathBuf,
    block: u32,
    root_extent: u32,
    root_size: u32,
}

fn u16le(b: &[u8], o: usize) -> u16 {
    u16::from_le_bytes([b[o], b[o + 1]])
}

fn u32le(b: &[u8], o: usize) -> u32 {
    u32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]])
}

impl Iso {
    /// Opens the image and reads the primary volume descriptor.
    pub fn open<P: AsRef<Path>>(iso_path: P) -> Result<Self, IsoError> {
        let path = iso_path.as_ref().to_path_buf();
        let mut file = DiscValue::open_data(&path).map_err(|e| IsoError::Io(format!("{}: {e}", path.display())))?;
        let mut buf = vec![0u8; SECTOR_DEFAULT as usize];
        file.seek(SeekFrom::Start(SECTOR_PVD * SECTOR_DEFAULT as u64))?;
        file.read_exact(&mut buf)?;
        if &buf[1..6] != b"CD001" {
            return Err(IsoError::IsoStep(format!(
                "sector 16: identifier {:?} instead of CD001",
                String::from_utf8_lossy(&buf[1..6])
            )));
        }
        if buf[0] != 1 {
            return Err(IsoError::IsoStep(format!(
                "sector 16: descriptor type {} instead of 1 (primary)",
                buf[0]
            )));
        }
        let block = u16le(&buf, 128) as u32;
        if !(512..=4096).contains(&block) {
            return Err(IsoError::Format(format!("invalid block size: {block}")));
        }
        // Record of the root directory, at offset 156.
        let root = &buf[156..];
        let root_extent = u32le(root, 2);
        let root_size = u32le(root, 10);
        Ok(Iso { file, path, block, root_extent, root_size })
    }

    /// Path of the open image.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Reads `len` bytes starting at sector `extent`.
    fn read_at(&mut self, extent: u32, offset: u64, len: usize) -> Result<Vec<u8>, IsoError> {
        let start = extent as u64 * self.block as u64 + offset;
        self.file.seek(SeekFrom::Start(start))?;
        let mut out = vec![0u8; len];
        self.file.read_exact(&mut out)?;
        Ok(out)
    }

    /// Reads the raw content of a directory (its size is that of the entry).
    fn read_dir(&mut self, extent: u32, size: u32) -> Result<Vec<u8>, IsoError> {
        if size == 0 {
            return Ok(Vec::new());
        }
        self.read_at(extent, 0, size as usize)
    }

    /// Splits the content of a directory into entries.
    ///
    /// A record never crosses a sector: when the length of a record no longer
    /// fits in the current sector, the rest of the sector is padding and the next
    /// record starts in the next sector.
    fn parse_dir(&self, dir: &[u8], label: &str) -> Result<Vec<Entry>, IsoError> {
        let mut out = Vec::new();
        let bs = self.block as usize;
        let mut i = 0usize;
        while i < dir.len() {
            let len = dir[i] as usize;
            if len == 0 {
                // End of the records of the sector: we move on to the next one.
                let next = ((i / bs) + 1) * bs;
                if next <= i {
                    break;
                }
                i = next;
                continue;
            }
            if len < 34 || i + len > dir.len() {
                return Err(IsoError::Format(format!("{label}: length {len} at offset {i}")));
            }
            let rec = &dir[i..i + len];
            let name_len = rec[32] as usize;
            if 33 + name_len > len {
                return Err(IsoError::Format(format!("{label}: name of {name_len} bytes outside the record")));
            }
            let raw = &rec[33..33 + name_len];
            let extent = u32le(rec, 2);
            let size = u32le(rec, 10);
            let flags = rec[25];
            // 0x00 = "this directory", 0x01 = "parent directory".
            let special = name_len == 1 && (raw[0] == 0 || raw[0] == 1);
            if !special {
                let name = normalise_name(raw);
                if !name.is_empty() {
                    out.push(Entry { name, extent, size, is_dir: flags & 0x02 != 0 });
                }
            }
            i += len;
        }
        Ok(out)
    }

    /// Lists the root of the image.
    pub fn list_root(&mut self) -> Result<Vec<Entry>, IsoError> {
        let (e, s) = (self.root_extent, self.root_size);
        let raw = self.read_dir(e, s)?;
        self.parse_dir(&raw, "root")
    }

    /// Lists a subfolder (path relative to the root, '/' separator).
    pub fn list_dir(&mut self, dir: &str) -> Result<Vec<Entry>, IsoError> {
        let e = self.find_dir(dir)?;
        let (ext, size) = (e.extent, e.size);
        let raw = self.read_dir(ext, size)?;
        self.parse_dir(&raw, dir)
    }

    /// Finds a folder by path ("DATA" or "DATA/SUB").
    fn find_dir(&mut self, dir: &str) -> Result<Entry, IsoError> {
        let mut cur = Entry {
            name: String::new(),
            extent: self.root_extent,
            size: self.root_size,
            is_dir: true,
        };
        for part in dir.split('/').filter(|p| !p.is_empty()) {
            let raw = self.read_dir(cur.extent, cur.size)?;
            let entries = self.parse_dir(&raw, dir)?;
            cur = entries
                .into_iter()
                .find(|e| e.is_dir && e.name.eq_ignore_ascii_case(&normalise_request(part)))
                .ok_or_else(|| IsoError::NotFound(format!("folder {part} in {dir:?}")))?;
        }
        Ok(cur)
    }

    /// Finds a file by path ("SCES_504.91", "DATA/FILE.BIN").
    fn find_file(&mut self, name: &str) -> Result<Entry, IsoError> {
        let (dir, base) = match name.rsplit_once('/') {
            Some((d, b)) => (d, b),
            None => ("", name),
        };
        let parent = if dir.is_empty() {
            Entry { name: String::new(), extent: self.root_extent, size: self.root_size, is_dir: true }
        } else {
            self.find_dir(dir)?
        };
        let wanted = normalise_request(base);
        let raw = self.read_dir(parent.extent, parent.size)?;
        self.parse_dir(&raw, name)?
            .into_iter()
            .find(|e| !e.is_dir && e.name.eq_ignore_ascii_case(&wanted))
            .ok_or_else(|| IsoError::NotFound(name.to_string()))
    }

    /// Reads a whole file of the image.
    ///
    /// The reads are done in blocks of 2048 bytes: the memory used is
    /// that of the requested file, not that of the sector.
    pub fn read_file(&mut self, name: &str) -> Result<Vec<u8>, IsoError> {
        let entry = self.find_file(name)?;
        let size = entry.size as usize;
        let mut out = vec![0u8; size];
        let bs = self.block as usize;
        let mut done = 0usize;
        while done < size {
            let len = (size - done).min(bs);
            let chunk = self.read_at(entry.extent, done as u64, len)?;
            out[done..done + len].copy_from_slice(&chunk);
            done += len;
        }
        Ok(out)
    }

    /// True if the path exists (file or folder).
    pub fn exists(&mut self, name: &str) -> bool {
        self.find_file(name).is_ok() || self.find_dir(name).is_ok()
    }
}

/// Disc name -> usable name: removes the version suffix ";1" and the
/// final dot if any ("SYSTEM.CNF;1" -> "SYSTEM.CNF").
fn normalise_name(raw: &[u8]) -> String {
    let mut s: String = raw.iter().map(|&b| if b == b';' { ';' } else { b as char }).collect();
    if let Some(p) = s.find(';') {
        s.truncate(p);
    }
    if s.len() > 1 && s.ends_with('.') {
        s.pop();
    }
    s
}

/// Requested name -> disc name: both spellings are accepted (with or without
/// ";1") and the case does not matter.
fn normalise_request(name: &str) -> String {
    let mut s = name.to_string();
    if let Some(p) = s.find(';') {
        s.truncate(p);
    }
    if s.len() > 1 && s.ends_with('.') {
        s.pop();
    }
    s
}

/// Lists the root of the image `iso_path`.
pub fn list_root<P: AsRef<Path>>(iso_path: P) -> Result<Vec<Entry>, IsoError> {
    Iso::open(iso_path)?.list_root()
}

/// Reads the file `name` of the image `iso_path` and returns its content.
///
/// `name` is a path relative to the root, with '/' as separator, and
/// may include or omit the ISO 9660 version suffix (";1"):
/// `read_file(iso, "SCES_504.91")` and `read_file(iso, "SCES_504.91;1")`
/// return the same content.
pub fn read_file<P: AsRef<Path>>(iso_path: P, name: &str) -> Result<Vec<u8>, IsoError> {
    Iso::open(iso_path)?.read_file(name)
}
