//! RGBA8 texture cache keyed by a STABLE identifier (ISO file + offset), without VRAM.
//!
//! Role: this is the piece the native engine will call instead of "decode from the emulated VRAM":
//! give it the identifier of a catalogue texture (file, offset, format, size, palette) and get its RGBA8.
//! The first request reads and decompresses the file and decodes once; the next ones cost nothing.
//! Decompressed files are kept in a small separate cache (several textures share one file).
//! Inputs: opened `Iso`, catalogue entries (`catalogue.tsv`). Output: `Arc<Vec<u8>>` RGBA8.

use std::collections::HashMap;
use std::sync::Arc;

use crate::iso::Iso;
use crate::texture::{decode_rgba, palette_from_bytes_fmt};
use crate::vram::{bits_stream, is_indexed, PSM_CT32, PSM_T8, PSM_T8H};

/// Stable identifier of a texture: ISO file (index in `cdrom.mdg`) + offset of the image bytes
/// in the decompressed file.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct TexId {
    pub file_value: u32,
    pub offset: u32,
}

/// Description of a catalogue texture.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CatalogueInput {
    pub id: TexId,
    pub psm: u8,
    pub width_value: usize,
    pub height_value: usize,
    /// Stored palette (16x16 or 8x2 block): (file, offset), `None` = greyscale.
    pub palette: Option<TexId>,
    /// Colour format of the palette (PSM_CT32 or PSM_CT16).
    pub format_palette: u8,
    /// GS buffer width of the texture (dbw field of the descriptor); used for the T4 unfolding.
    pub tbw: u32,
    /// The ISO bytes are a CT32 stream to unfold (T4 textures of MAP1 blocks, see `unfold.rs`)
    /// and not pixels in reading order.
    pub stream_ct32: bool,
}

impl CatalogueInput {
    pub fn bytes_image(&self) -> usize {
        (self.width_value * self.height_value * bits_stream(self.psm).unwrap_or(32) as usize + 7) / 8
    }
    pub fn bytes_palette(&self) -> usize {
        let eight_value = matches!(self.psm, PSM_T8 | PSM_T8H);
        let n = if eight_value { 256 } else { 16 };
        n * if self.format_palette == PSM_CT32 { 4 } else { 2 }
    }
    /// TSV line: file offset psm width height palette_file palette_offset palette_format
    pub fn tsv_line(&self) -> String {
        let (pf, po) = self.palette.map_or(("-".to_string(), "-".to_string()), |p| (p.file_value.to_string(), p.offset.to_string()));
        format!("{}\t{}\t{}\t{}\t{}\t{pf}\t{po}\t{}\t{}\t{}", self.id.file_value, self.id.offset, self.psm, self.width_value, self.height_value, self.format_palette, self.tbw, self.stream_ct32 as u8)
    }
    pub fn from_tsv(line_value: &str) -> Option<CatalogueInput> {
        let c: Vec<&str> = line_value.split('\t').collect();
        if c.len() < 8 {
            return None;
        }
        Some(CatalogueInput {
            id: TexId { file_value: c[0].parse().ok()?, offset: c[1].parse().ok()? },
            psm: c[2].parse().ok()?,
            width_value: c[3].parse().ok()?,
            height_value: c[4].parse().ok()?,
            palette: match (c[5].parse().ok(), c[6].parse().ok()) {
                (Some(file_value), Some(offset)) => Some(TexId { file_value, offset }),
                _ => None,
            },
            format_palette: c[7].parse().ok()?,
            // columns added by iso2 (absent from old catalogues: raster, buffer width)
            tbw: c.get(8).and_then(|v| v.parse().ok()).unwrap_or(((c[3].parse::<usize>().ok()? + 63) / 64) as u32),
            stream_ct32: c.get(9).is_some_and(|v| *v == "1"),
        })
    }
}

pub struct CacheTextures {
    iso: Iso,
    files: HashMap<u32, Arc<Vec<u8>>>,
    rgba: HashMap<TexId, Arc<Vec<u8>>>,
    /// Number of decodes actually performed (the other requests are cache hits).
    pub decodings: usize,
}

impl CacheTextures {
    pub fn new_value(iso: Iso) -> CacheTextures {
        CacheTextures { iso, files: HashMap::new(), rgba: HashMap::new(), decodings: 0 }
    }

    fn file_value(&mut self, f: u32) -> std::io::Result<Arc<Vec<u8>>> {
        if let Some(d) = self.files.get(&f) {
            return Ok(d.clone());
        }
        if self.files.len() >= 32 {
            self.files.clear();
        }
        let d = Arc::new(self.iso.read_data(f)?);
        self.files.insert(f, d.clone());
        Ok(d)
    }

    /// RGBA8 (width x height x 4) of the texture described by `e`.
    pub fn rgba(&mut self, e: &CatalogueInput) -> std::io::Result<Arc<Vec<u8>>> {
        if let Some(r) = self.rgba.get(&e.id) {
            return Ok(r.clone());
        }
        let err = |m: &'static str| std::io::Error::new(std::io::ErrorKind::InvalidData, m);
        let d = self.file_value(e.id.file_value)?;
        let o = e.id.offset as usize;
        let raw_value = d.get(o..o + e.bytes_image()).ok_or_else(|| err("frame outside the file"))?;
        let unfold_value;
        let image = if e.stream_ct32 {
            unfold_value = crate::unfold::t4_from_stream_ct32(raw_value, e.width_value, e.height_value, e.tbw).ok_or_else(|| err("cannot unswizzle T4"))?;
            &unfold_value[..]
        } else {
            raw_value
        };
        let palette = if is_indexed(e.psm) {
            let eight_value = matches!(e.psm, PSM_T8 | PSM_T8H);
            Some(match e.palette {
                Some(p) => {
                    let pd = self.file_value(p.file_value)?;
                    let po = p.offset as usize;
                    let st = pd.get(po..po + e.bytes_palette()).ok_or_else(|| err("palette outside the file"))?;
                    palette_from_bytes_fmt(st, eight_value, e.format_palette)
                }
                None => {
                    let n = if eight_value { 256 } else { 16 };
                    (0..n).map(|i| { let g = (i * 255 / (n - 1)) as u8; [g, g, g, 255] }).collect()
                }
            })
        } else {
            None
        };
        let px = decode_rgba(image, e.psm, e.width_value, e.height_value, palette.as_deref()).ok_or_else(|| err("format non gere"))?;
        self.decodings += 1;
        let a = Arc::new(px);
        self.rgba.insert(e.id, a.clone());
        Ok(a)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tsv_go_return_value() {
        let e = CatalogueInput { id: TexId { file_value: 10293, offset: 591552 }, psm: 19, width_value: 256, height_value: 256, palette: Some(TexId { file_value: 10293, offset: 1024 }), format_palette: 0, tbw: 4, stream_ct32: false };
        assert_eq!(CatalogueInput::from_tsv(&e.tsv_line()), Some(e.clone()));
        assert_eq!(e.bytes_image(), 65536);
        assert_eq!(e.bytes_palette(), 1024);
        let g = CatalogueInput { palette: None, ..e };
        assert_eq!(CatalogueInput::from_tsv(&g.tsv_line()), Some(g));
    }
}
