//! Texture matching: data sent to the GS -> file of the ISO, by content.
//!
//! Role: find, for linear bytes (image or palette) seen in an IMAGE transfer or reread from VRAM, the file
//! and the ISO offset that contain them as they are. Principle: the textures are stored in the ISO as linear
//! bytes (no swizzle) at an offset that is a multiple of 16 (DMA quadword alignment, measured: 552 of the
//! first 554 results). So each decompressed file is scanned only at offsets that are multiples of 16,
//! a key of 8 bytes (a non-uniform pattern of the request) is searched in a table, then all the bytes are
//! verified. A single pass over the ISO handles all the requests.

use std::collections::HashMap;

use crate::iso::Iso;

/// One request: linear bytes to find.
pub struct Request {
    pub bytes_value: Vec<u8>,
    /// Index (multiple of 16) of the key pattern in `bytes_value`, `None` if the image is uniform.
    pub pos_key: Option<usize>,
}

/// Result for one request.
#[derive(Clone, Debug, Default)]
pub struct ResultValue {
    /// Exact occurrences (file, offset).
    pub exact: Vec<(u32, usize)>,
    /// Best partial candidate: (file, start offset, number of identical bytes from the start).
    pub partial: Option<(u32, usize, usize)>,
}

const OCCURRENCES_MAX: usize = 64;
/// Maximum size of a scanned file (videos and sounds are far larger).
pub const SIZE_FILE_MAX: u64 = 64 << 20;

impl Request {
    pub fn new_data(bytes_value: Vec<u8>) -> Request {
        let pos_key = (0..bytes_value.len().saturating_sub(15)).step_by(16).find(|&p| {
            let m = &bytes_value[p..p + 8];
            let mut seen_value = [false; 256];
            m.iter().filter(|&&b| !std::mem::replace(&mut seen_value[b as usize], true)).count() >= 3
        });
        Request { bytes_value, pos_key }
    }
    fn key_value(&self) -> Option<u64> {
        self.pos_key.map(|p| u64::from_le_bytes(self.bytes_value[p..p + 8].try_into().unwrap()))
    }
}

/// Scans the ISO and returns one result per request. `progress` is called with the file index.
pub fn find_value(iso: &mut Iso, requests: &[Request], mut progress: impl FnMut(u32)) -> Vec<ResultValue> {
    let mut table: HashMap<u64, Vec<usize>> = HashMap::new();
    for (i, r) in requests.iter().enumerate() {
        if let Some(c) = r.key_value() {
            table.entry(c).or_default().push(i);
        }
    }
    let mut res = vec![ResultValue::default(); requests.len()];
    // FFX_FILE_MAP="12,13,..." : scan only these files (fast iterations)
    let restrict: Option<std::collections::HashSet<u32>> = std::env::var("FFX_FILE_MAP")
        .ok()
        .map(|v| v.split(',').filter_map(|x| x.trim().parse().ok()).collect());
    for f in 0..iso.inputs.len() as u32 {
        if restrict.as_ref().is_some_and(|r| !r.contains(&f)) {
            continue;
        }
        let e = iso.inputs[f as usize];
        if e.separator || e.disc_size == 0 || e.disc_size > SIZE_FILE_MAX {
            continue;
        }
        let Ok(d) = iso.read_data(f) else { continue };
        progress(f);
        let mut p = 0;
        while p + 8 <= d.len() {
            let k = u64::from_le_bytes(d[p..p + 8].try_into().unwrap());
            if let Some(list_value) = table.get(&k) {
                for &i in list_value {
                    let rq = &requests[i];
                    let Some(pc) = rq.pos_key else { continue };
                    if p < pc {
                        continue;
                    }
                    let start_data = p - pc;
                    let src = &d[start_data..];
                    let common_data = src.iter().zip(rq.bytes_value.iter()).take_while(|(a, b)| a == b).count();
                    if common_data == rq.bytes_value.len() {
                        if res[i].exact.len() < OCCURRENCES_MAX {
                            res[i].exact.push((f, start_data));
                        }
                    } else if res[i].partial.map_or(true, |(_, _, n)| common_data > n) {
                        res[i].partial = Some((f, start_data, common_data));
                    }
                }
            }
            p += 16;
        }
    }
    res
}

/// Size of the line chunks searched separately: an offset that is a multiple of 16 inside the texture
/// stays a multiple of 16 in the file.
pub const SEGMENT: usize = 64;

/// Splits an image of lines of `bytes_per_line` bytes into segments (offset, length)
/// of at most `SEGMENT` bytes; segments shorter than 16 bytes are ignored.
pub fn segments(total: usize, bytes_per_line: usize) -> Vec<(usize, usize)> {
    let mut v = vec![];
    if bytes_per_line == 0 {
        return v;
    }
    for line_value in 0..total / bytes_per_line {
        for s in (0..bytes_per_line).step_by(SEGMENT) {
            let len = SEGMENT.min(bytes_per_line - s);
            if len >= 16 {
                v.push((line_value * bytes_per_line + s, len));
            }
        }
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn segments_per_line() {
        let v = segments(256 * 2, 256);
        assert_eq!(v.len(), 8);
        assert_eq!(v[1], (64, 64));
        assert_eq!(v[4], (256, 64));
        assert_eq!(segments(32, 8).len(), 0);
    }

    #[test]
    fn key_ignore_patterns_uniforms() {
        let mut o = vec![0u8; 64];
        o[32..40].copy_from_slice(&[1, 2, 3, 4, 5, 6, 7, 8]);
        let r = Request::new_data(o);
        assert_eq!(r.pos_key, Some(32));
        assert!(Request::new_data(vec![7u8; 64]).pos_key.is_none());
    }
}
