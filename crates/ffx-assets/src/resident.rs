//! Native RESIDENT textures: `resolve(tex0, clut) -> TextureHandle`, without emulated VRAM.
//!
//! Role: this is the piece the native engine calls instead of "reread the texture from the emulated VRAM".
//! The game loads a file from the ISO (container of blocks [descriptor][image]); `active(file_value)` finds its
//! blocks (GS key of a block = dbp + psm + size). When a draw uses a TEX0, `resolve` finds the ISO block,
//! decodes it ONCE (8/4-bit indices or RGBA8), applies the palette (CLUT) on demand and returns a stable
//! `TextureHandle`. The small patches the EE writes afterwards into the texture area are applied by
//! `write_zone` (copy-on-write on the resident texture), never by a VRAM.
//!
//! Inputs: opened `Iso`, `Tex0` (decoded GS register TEX0), CLUT bytes (those the game sends to the GS,
//! storage order CSM1: 1024 bytes for 8 bits, 64 bytes for 4 bits, or a full 1024-byte block with `csa`
//! for 4 bits); output: handle + RGBA8 (`rgba`).
//! Origin of the formats: working notes (blocks, T4 as CT32 stream, palettes), working notes (association, patches).

use std::collections::HashMap;
use std::sync::Arc;

use crate::cache::TexId;
use crate::unfold::t4_from_stream_ct32;
use crate::iso::Iso;
use crate::scan::{descriptors, Descriptor};
use crate::texture::{decode_rgba, palette_from_bytes_fmt};
use crate::vram::{bits_stream, is_indexed, PSM_CT16, PSM_CT16S, PSM_CT32, PSM_T4, PSM_T4HH, PSM_T4HL, PSM_T8, PSM_T8H};

/// Useful fields of the GS register TEX0 (bits: TBP0 0-13, TBW 14-19, PSM 20-25, TW 26-29, TH 30-33,
/// CBP 37-50, CPSM 51-54, CSM 55, CSA 56-60).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Tex0 {
    pub tbp: u32,
    pub tbw: u32,
    pub psm: u8,
    pub width_value: usize,
    pub height_value: usize,
    pub cbp: u32,
    pub cpsm: u8,
    pub csm2: bool,
    pub csa: u32,
}

impl Tex0 {
    pub fn from_u64(v: u64) -> Tex0 {
        Tex0 {
            tbp: (v & 0x3fff) as u32,
            tbw: ((v >> 14) & 63) as u32,
            psm: ((v >> 20) & 63) as u8,
            width_value: 1 << ((v >> 26) & 15),
            height_value: 1 << ((v >> 30) & 15),
            cbp: ((v >> 37) & 0x3fff) as u32,
            cpsm: ((v >> 51) & 15) as u8,
            csm2: (v >> 55) & 1 != 0,
            csa: ((v >> 56) & 31) as u32,
        }
    }
}

/// Opaque identifier of a resident texture (index in the handle table).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct TextureHandle(pub u32);

/// Why `resolve` could not return a handle.
#[derive(Debug, PartialEq, Eq)]
pub enum Failure {
    /// Unsupported pixel format.
    Format,
    /// No block of the ISO (among the active files, or the catalogue) carries this GS key.
    Unknown,
    /// Several blocks carry the same GS key: a context (active files) or `resolve_id` is needed.
    Ambiguous(Vec<TexId>),
    /// Indexed texture without a known CLUT (neither given bytes, nor a note for this CBP).
    ClutMissing,
    Es(String),
}

/// GS key of an ISO texture block: (dbp, psm, width, height).
type BlockKey = (u32, u8, u32, u32);

#[derive(Clone, Copy, Debug)]
struct Block {
    id: TexId,
    dbw: u32,
}

/// One resident texture (one per pair block + palette).
pub struct Input {
    pub id: TexId,
    pub psm: u8,
    pub width_value: usize,
    pub height_value: usize,
    pub tbp: u32,
    pub tbw: u32,
    /// Indices (1 byte/pixel) of the indexed formats, copy-on-write.
    indices: Option<Arc<Vec<u8>>>,
    palette: Option<Vec<[u8; 4]>>,
    rgba: Vec<u8>,
    /// Pixels modified by `write_zone` since creation.
    pub pixels_patches: usize,
}

pub struct TexturesResident {
    iso: Iso,
    catalogue: HashMap<BlockKey, Vec<Block>>,
    active_value: Vec<u32>,
    files: HashMap<u32, Arc<Vec<u8>>>,
    /// Raw decoding (indices or RGBA8) per block, shared between palettes.
    raw_data: HashMap<TexId, Arc<Vec<u8>>>,
    inputs: Vec<Input>,
    index: HashMap<(TexId, u64), TextureHandle>,
    /// CLUTs sent by the game, per CBP (last send).
    cluts: HashMap<u32, Vec<u8>>,
    pub decodings: usize,
}

fn hash_value(bytes_value: &[u8]) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    bytes_value.hash(&mut h);
    h.finish()
}

/// Logical palette (RGBA8) from the CLUT bytes sent by the game. Returns `None` if the
/// bytes do not match the indexed format of `t`.
/// Cases: 8 bits = 1024 B (CT32) or 512 B (CT16); 4 bits = 64 B / 32 B (a single set of 16
/// entries) or a full 1024-byte block whose `csa` chooses the 16 entries (logical indices csa*16..).
pub fn palette_from_clut(t: &Tex0, clut: &[u8]) -> Option<Vec<[u8; 4]>> {
    let eight_value = matches!(t.psm, PSM_T8 | PSM_T8H);
    let format = if t.cpsm == 0 || t.cpsm == 1 { PSM_CT32 } else if t.cpsm == 10 { PSM_CT16S } else { PSM_CT16 };
    let input_size = if format == PSM_CT32 { 4 } else { 2 };
    if eight_value {
        return (clut.len() >= 256 * input_size).then(|| palette_from_bytes_fmt(clut, true, format));
    }
    if clut.len() >= 256 * input_size {
        let all_data = palette_from_bytes_fmt(clut, true, format);
        let start_data = (t.csa as usize * 16).min(240);
        return Some(all_data[start_data..start_data + 16].to_vec());
    }
    (clut.len() >= 16 * input_size).then(|| palette_from_bytes_fmt(clut, false, format))
}

impl TexturesResident {
    pub fn new_value(iso: Iso) -> TexturesResident {
        TexturesResident { iso, catalogue: HashMap::new(), active_value: vec![], files: HashMap::new(), raw_data: HashMap::new(), inputs: vec![], index: HashMap::new(), cluts: HashMap::new(), decodings: 0 }
    }

    fn file_value(&mut self, f: u32) -> Result<Arc<Vec<u8>>, Failure> {
        if let Some(d) = self.files.get(&f) {
            return Ok(d.clone());
        }
        // memory bound: at most 160 MB of decompressed files kept
        let total: usize = self.files.values().map(|v| v.len()).sum();
        if total > 160 << 20 || self.files.len() >= 24 {
            self.files.clear();
        }
        let d = Arc::new(self.iso.read_data(f).map_err(|e| Failure::Es(e.to_string()))?);
        self.files.insert(f, d.clone());
        Ok(d)
    }

    fn record(&mut self, file_value: u32, d: &Descriptor) {
        let id = TexId { file_value, offset: d.data_value() as u32 };
        let v = self.catalogue.entry((d.dbp, d.psm, d.width_value, d.height_value)).or_default();
        if !v.iter().any(|b| b.id == id) {
            v.push(Block { id, dbw: d.dbw });
        }
    }

    /// The game has just loaded this ISO file: finds its texture blocks and marks it active.
    /// Returns the number of blocks.
    pub fn active(&mut self, file_value: u32) -> Result<usize, Failure> {
        let d = self.file_value(file_value)?;
        let blocks = descriptors(&d);
        for b in &blocks {
            self.record(file_value, b);
        }
        self.active_value.retain(|&f| f != file_value);
        self.active_value.push(file_value);
        Ok(blocks.len())
    }

    /// Forgets the active-files context (zone change).
    pub fn empty_active(&mut self) {
        self.active_value.clear();
    }

    /// Loads a TSV catalogue (`catalogue_balayage.tsv`: file, offset, psm, width, height,
    /// ..., dbp, dbw) to know the blocks of the WHOLE disc without reading the files.
    /// The TSV offset is that of the image bytes (descriptor + 0x80 already added).
    pub fn charge_catalogue_tsv(&mut self, text_value: &str) -> usize {
        let mut n = 0;
        for l in text_value.lines().skip(1) {
            let c: Vec<&str> = l.split('\t').collect();
            if c.len() < 10 {
                continue;
            }
            let p = |i: usize| c[i].parse::<u32>().ok();
            if let (Some(f), Some(o), Some(psm), Some(w), Some(h), Some(dbp), Some(dbw)) = (p(0), p(1), p(2), p(3), p(4), p(8), p(9)) {
                let id = TexId { file_value: f, offset: o };
                let v = self.catalogue.entry((dbp, psm as u8, w, h)).or_default();
                if !v.iter().any(|b| b.id == id) {
                    v.push(Block { id, dbw });
                    n += 1;
                }
            }
        }
        n
    }

    /// The game sends a CLUT to the GS (IMAGE transfer to `cbp`): its bytes are kept.
    pub fn note_clut(&mut self, cbp: u32, bytes_value: &[u8]) {
        self.cluts.insert(cbp, bytes_value.to_vec());
    }

    /// Candidate blocks for a TEX0, restricted to the active files when relevant ones exist.
    fn candidates(&self, t: &Tex0) -> Vec<Block> {
        let all_value = self.catalogue.get(&(t.tbp, t.psm, t.width_value as u32, t.height_value as u32)).cloned().unwrap_or_default();
        let active_value: Vec<Block> = all_value.iter().copied().filter(|b| self.active_value.contains(&b.id.file_value)).collect();
        if active_value.is_empty() { all_value } else { active_value }
    }

    /// Identifies the texture described by `t`. `clut`: CLUT bytes (otherwise those noted for `t.cbp`).
    pub fn resolve(&mut self, t: &Tex0, clut: Option<&[u8]>) -> Result<TextureHandle, Failure> {
        if bits_stream(t.psm).is_none() {
            return Err(Failure::Format);
        }
        let c = self.candidates(t);
        match c.len() {
            0 => Err(Failure::Unknown),
            1 => self.resolve_id(t, clut, c[0].id),
            _ => Err(Failure::Ambiguous(c.iter().map(|b| b.id).collect())),
        }
    }

    /// Same as `resolve` but the block is given (known context of the caller, or disambiguation).
    pub fn resolve_id(&mut self, t: &Tex0, clut: Option<&[u8]>, id: TexId) -> Result<TextureHandle, Failure> {
        let clut_bytes: Option<Vec<u8>> = if is_indexed(t.psm) {
            Some(clut.map(|c| c.to_vec()).or_else(|| self.cluts.get(&t.cbp).cloned()).ok_or(Failure::ClutMissing)?)
        } else {
            None
        };
        let key_value = (id, clut_bytes.as_deref().map_or(0, |c| hash_value(c) ^ (t.csa as u64) << 1 ^ t.cpsm as u64));
        if let Some(&h) = self.index.get(&key_value) {
            return Ok(h);
        }
        let palette = match &clut_bytes {
            Some(c) => Some(palette_from_clut(t, c).ok_or(Failure::ClutMissing)?),
            None => None,
        };
        let raw_value = self.raw_value(t, id)?;
        let (indices, rgba) = match &palette {
            Some(p) => (Some(raw_value.clone()), apply_palette(&raw_value, p)),
            None => (None, (*raw_value).clone()),
        };
        let h = TextureHandle(self.inputs.len() as u32);
        self.inputs.push(Input { id, psm: t.psm, width_value: t.width_value, height_value: t.height_value, tbp: t.tbp, tbw: t.tbw, indices, palette, rgba, pixels_patches: 0 });
        self.index.insert(key_value, h);
        Ok(h)
    }

    /// Raw decoding (once per block): 1 byte/pixel indices for the indexed formats, otherwise RGBA8.
    fn raw_value(&mut self, t: &Tex0, id: TexId) -> Result<Arc<Vec<u8>>, Failure> {
        if let Some(b) = self.raw_data.get(&id) {
            return Ok(b.clone());
        }
        let d = self.file_value(id.file_value)?;
        let o = id.offset as usize;
        let (w, h) = (t.width_value, t.height_value);
        let bytes_value = (w * h * bits_stream(t.psm).ok_or(Failure::Format)? as usize + 7) / 8;
        let image = d.get(o..o + bytes_value).ok_or(Failure::Unknown)?;
        let block_value = self.catalogue.get(&(t.tbp, t.psm, w as u32, h as u32)).and_then(|v| v.iter().find(|b| b.id == id)).copied();
        let tbw = block_value.map_or(t.tbw, |b| b.dbw);
        let raw_value = if is_indexed(t.psm) {
            // T4 of the blocks: CT32 stream (iso2 rule, unfold.rs); other formats: reading order.
            let linear = if t.psm == PSM_T4 { t4_from_stream_ct32(image, w, h, tbw).ok_or(Failure::Format)? } else { image.to_vec() };
            if matches!(t.psm, PSM_T4 | PSM_T4HL | PSM_T4HH) {
                (0..w * h).map(|n| (linear[n / 2] >> ((n & 1) * 4)) & 15).collect()
            } else {
                linear
            }
        } else {
            decode_rgba(image, t.psm, w, h, None).ok_or(Failure::Format)?
        };
        self.decodings += 1;
        if self.raw_data.len() >= 128 {
            self.raw_data.clear();
        }
        let a = Arc::new(raw_value);
        self.raw_data.insert(id, a.clone());
        Ok(a)
    }

    /// Marks the state of the handle table (to try candidates without keeping them).
    pub fn mark(&self) -> usize {
        self.inputs.len()
    }

    /// Forgets the handles created since `mark` (earlier handles stay valid).
    pub fn return_value(&mut self, mark: usize) {
        self.inputs.truncate(mark);
        self.index.retain(|_, h| (h.0 as usize) < mark);
    }

    pub fn input(&self, h: TextureHandle) -> &Input {
        &self.inputs[h.0 as usize]
    }

    /// Current RGBA8 (width x height x 4) of the texture (patches included).
    pub fn rgba(&self, h: TextureHandle) -> &[u8] {
        &self.inputs[h.0 as usize].rgba
    }

    pub fn count_data(&self) -> usize {
        self.inputs.len()
    }

    /// Patch on a resident texture: the EE writes a rectangle `w` x `h` (pixels of format `psm`, IMAGE stream
    /// in reading order) at (x, y) of the buffer (`dbp`, `dbw`). Applied if the buffer is that of the texture
    /// (same dbp, dbw, psm); returns the number of pixels written.
    /// `Err(())` = write unrelated to this texture (other buffer or other format).
    #[allow(clippy::too_many_arguments)]
    pub fn write_zone(&mut self, h: TextureHandle, psm: u8, dbp: u32, dbw: u32, x: usize, y: usize, w: usize, hh: usize, bytes_value: &[u8]) -> Result<usize, ()> {
        let e = &mut self.inputs[h.0 as usize];
        if psm != e.psm || dbp != e.tbp || dbw != e.tbw {
            return Err(());
        }
        let mut written_value = 0;
        for j in 0..hh {
            for i in 0..w {
                let (px, py) = (x + i, y + j);
                if px >= e.width_value || py >= e.height_value {
                    continue;
                }
                let n = j * w + i;
                let dest = py * e.width_value + px;
                match e.psm {
                    PSM_CT32 => {
                        let Some(p) = bytes_value.get(n * 4..n * 4 + 4) else { continue };
                        e.rgba[dest * 4..dest * 4 + 4].copy_from_slice(p);
                    }
                    PSM_T8 | PSM_T8H | PSM_T4 | PSM_T4HL | PSM_T4HH => {
                        let index_value = if matches!(e.psm, PSM_T8 | PSM_T8H) {
                            let Some(&v) = bytes_value.get(n) else { continue };
                            v
                        } else {
                            let Some(&v) = bytes_value.get(n / 2) else { continue };
                            (v >> ((n & 1) * 4)) & 15
                        };
                        let ind = Arc::make_mut(e.indices.as_mut().ok_or(())?);
                        ind[dest] = index_value;
                        let color_value = e.palette.as_ref().ok_or(())?[index_value as usize];
                        e.rgba[dest * 4..dest * 4 + 4].copy_from_slice(&color_value);
                    }
                    _ => return Err(()),
                }
                written_value += 1;
            }
        }
        e.pixels_patches += written_value;
        Ok(written_value)
    }
}

/// RGBA8 of an index image (1 byte/pixel) with a palette.
pub fn apply_palette(indices: &[u8], palette: &[[u8; 4]]) -> Vec<u8> {
    let mut out = Vec::with_capacity(indices.len() * 4);
    for &i in indices {
        out.extend_from_slice(&palette[i as usize % palette.len()]);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tex0_fields() {
        // TBP 12032, TBW 4, PSM 19, 256x256, CBP 8332, CPSM 0, CSA 3
        let v: u64 = 12032 | 4 << 14 | 19 << 20 | 8 << 26 | 8 << 30 | 8332 << 37 | 3 << 56;
        let t = Tex0::from_u64(v);
        assert_eq!((t.tbp, t.tbw, t.psm, t.width_value, t.height_value, t.cbp, t.cpsm, t.csa), (12032, 4, 19, 256, 256, 8332, 0, 3));
    }

    #[test]
    fn palette_t4_with_csa() {
        // 16x16 block: stored entry j carries the colour [j,0,0,255]; T4 csa=1 -> logical entries 16..31
        let mut block_value = vec![0u8; 1024];
        for j in 0..256usize {
            block_value[j * 4..j * 4 + 4].copy_from_slice(&[j as u8, 0, 0, 255]);
        }
        let t = Tex0 { tbp: 0, tbw: 1, psm: PSM_T4, width_value: 8, height_value: 8, cbp: 0, cpsm: 0, csm2: false, csa: 1 };
        let p = palette_from_clut(&t, &block_value).unwrap();
        let logical: Vec<u8> = p.iter().map(|c| c[0]).collect();
        // logical index 16+k is stored at the permuted position (bits 3 and 4)
        for (k, v) in logical.iter().enumerate() {
            let idx = 16 + k;
            let store_value = (idx & 0xe7) | ((idx & 0x08) << 1) | ((idx & 0x10) >> 1);
            assert_eq!(*v as usize, store_value);
        }
    }

    #[test]
    fn palette_t4_64_bytes() {
        let mut c = vec![0u8; 64];
        c[4..8].copy_from_slice(&[9, 8, 7, 6]);
        let t = Tex0 { tbp: 0, tbw: 1, psm: PSM_T4, width_value: 8, height_value: 8, cbp: 0, cpsm: 0, csm2: false, csa: 0 };
        assert_eq!(palette_from_clut(&t, &c).unwrap()[1], [9, 8, 7, 6]);
    }
}
