//! Reads a .p2s: ZIP (central directory) of raw (0) or zstd (93) members, or an already extracted folder.
//! Every index is checked and every size is bounded: a damaged file gives an error, not a crash.

use std::collections::HashMap;
use std::io::Read;
use std::path::{Path, PathBuf};

const MAX_ARCHIVE: u64 = 256 << 20;
const MAX_MEMBER: usize = 64 << 20;
const MAX_MEMBERS: usize = 256;

pub(crate) enum Archive {
    Zip { data_value: Vec<u8>, members: HashMap<String, Member> },
    FolderValue(PathBuf),
}

#[derive(Clone, Copy)]
pub(crate) struct Member {
    method: u16,
    crc: u32,
    start_data: usize,
    zip_size: usize,
    size_value: usize,
}

fn damaged_value() -> String {
    "damaged or incomplete .p2s file".into()
}

fn field<const N: usize>(d: &[u8], o: usize) -> Result<[u8; N], String> {
    o.checked_add(N).and_then(|f| d.get(o..f)).and_then(|s| s.try_into().ok()).ok_or_else(damaged_value)
}
fn u16z(d: &[u8], o: usize) -> Result<usize, String> {
    Ok(u16::from_le_bytes(field(d, o)?) as usize)
}
fn u32z(d: &[u8], o: usize) -> Result<u32, String> {
    Ok(u32::from_le_bytes(field(d, o)?))
}

/// Reads a whole file without ever exceeding `max` bytes.
fn read_clamp(path_value: &Path, max: u64) -> Result<Vec<u8>, String> {
    let f = std::fs::File::open(path_value).map_err(|e| format!("cannot read: {e}"))?;
    let meta = f.metadata().map_err(|e| format!("cannot read: {e}"))?;
    if !meta.is_file() || meta.len() > max {
        return Err("not a PCSX2 state (.p2s): file too large or special".into());
    }
    let mut d = Vec::with_capacity(meta.len() as usize);
    f.take(max).read_to_end(&mut d).map_err(|e| format!("cannot read: {e}"))?;
    Ok(d)
}

impl Archive {
    pub(crate) fn open_data(path_value: &Path) -> Result<Archive, String> {
        if path_value.is_dir() {
            return Ok(Archive::FolderValue(path_value.to_path_buf()));
        }
        let d = read_clamp(path_value, MAX_ARCHIVE)?;
        let p2s_step = || "not a PCSX2 state (.p2s), or it is incomplete".to_string();
        if !d.starts_with(b"PK\x03\x04") {
            return Err(p2s_step());
        }
        // End of the central directory: last signature within the final 64 KiB.
        let bottom = d.len().saturating_sub(22 + 0xffff);
        let end_value = (bottom..d.len().saturating_sub(21)).rev().find(|&i| d[i..].starts_with(b"PK\x05\x06")).ok_or_else(p2s_step)?;
        let count_data = u16z(&d, end_value + 10)?;
        if count_data > MAX_MEMBERS {
            return Err(damaged_value());
        }
        let mut o = u32z(&d, end_value + 16)? as usize;
        let mut members = HashMap::new();
        for _ in 0..count_data {
            if field::<4>(&d, o)? != *b"PK\x01\x02" {
                return Err(damaged_value());
            }
            let (method, crc) = (u16z(&d, o + 10)? as u16, u32z(&d, o + 16)?);
            let (zip_size, size_value) = (u32z(&d, o + 20)? as usize, u32z(&d, o + 24)? as usize);
            let (n, extra, com) = (u16z(&d, o + 28)?, u16z(&d, o + 30)?, u16z(&d, o + 32)?);
            let local = u32z(&d, o + 42)? as usize;
            let name_value = d.get(o + 46..o + 46 + n).ok_or_else(damaged_value)?;
            if field::<4>(&d, local)? != *b"PK\x03\x04" {
                return Err(damaged_value());
            }
            let start_data = local + 30 + u16z(&d, local + 26)? + u16z(&d, local + 28)?;
            if size_value > MAX_MEMBER || start_data.checked_add(zip_size).map_or(true, |f| f > d.len()) {
                return Err(damaged_value());
            }
            members.insert(String::from_utf8_lossy(name_value).into_owned(), Member { method, crc, start_data, zip_size, size_value });
            o += 46 + n + extra + com;
        }
        Ok(Archive::Zip { data_value: d, members })
    }

    pub(crate) fn contains_value(&self, name_value: &str) -> bool {
        match self {
            Archive::Zip { members, .. } => members.contains_key(name_value),
            Archive::FolderValue(d) => d.join(name_value).is_file(),
        }
    }

    /// Member decompressed and checked; `None` if it is absent.
    pub(crate) fn read_data(&self, name_value: &str) -> Result<Option<Vec<u8>>, String> {
        if !self.contains_value(name_value) {
            return Ok(None);
        }
        let (data_value, m) = match self {
            Archive::FolderValue(d) => return read_clamp(&d.join(name_value), MAX_MEMBER as u64).map(Some),
            Archive::Zip { data_value, members } => (data_value, members[name_value]),
        };
        let raw_value = &data_value[m.start_data..m.start_data + m.zip_size];
        let output = match m.method {
            0 => raw_value.to_vec(),
            93 => {
                let dec = ruzstd::decoding::StreamingDecoder::new(raw_value).map_err(|_| damaged_value())?;
                let mut s = Vec::with_capacity(m.size_value);
                dec.take(m.size_value as u64 + 1).read_to_end(&mut s).map_err(|_| damaged_value())?;
                s
            }
            x => return Err(format!("compression not supported in the .p2s (method {x})")),
        };
        if output.len() != m.size_value || crc32(&output) != m.crc {
            return Err(damaged_value());
        }
        Ok(Some(output))
    }
}

/// CRC-32 of the ZIP, four bytes at a time.
pub(crate) fn crc32(d: &[u8]) -> u32 {
    static T: std::sync::OnceLock<[[u32; 256]; 4]> = std::sync::OnceLock::new();
    let t = T.get_or_init(|| {
        let mut t = [[0u32; 256]; 4];
        for i in 0..256 {
            t[0][i] = (0..8).fold(i as u32, |c, _| if c & 1 != 0 { 0xedb8_8320 ^ (c >> 1) } else { c >> 1 });
        }
        for i in 0..256 {
            for k in 1..4 {
                t[k][i] = (t[k - 1][i] >> 8) ^ t[0][(t[k - 1][i] & 0xff) as usize];
            }
        }
        t
    });
    let mut c = !0u32;
    let mut words_value = d.chunks_exact(4);
    for m in &mut words_value {
        c ^= u32::from_le_bytes([m[0], m[1], m[2], m[3]]);
        c = t[3][(c & 0xff) as usize] ^ t[2][(c >> 8 & 0xff) as usize] ^ t[1][(c >> 16 & 0xff) as usize] ^ t[0][(c >> 24) as usize];
    }
    !words_value.remainder().iter().fold(c, |c, &b| (c >> 8) ^ t[0][((c ^ b as u32) & 0xff) as usize])
}
