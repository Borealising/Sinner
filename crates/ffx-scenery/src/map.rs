//! Parsing of a `MAP1` map file: static geometry batches of the scenery.
//!
//! Role: find in the decompressed file (read from the ISO) all the scenery "batches", that is to say
//! the VIF1 packets intended for the VU1 kernel `k2a0`, and extract from each batch its vertices, colours, texture
//! coordinates and GS state (TEX0).
//! Inputs: bytes of the decompressed MAP1 file. Outputs: `Map` (batches + objects).
//! Origin: measurements on file 10294 (campfire) compared with the EE RAM of the snapshot
//! `snap_adv5970` (0 bytes of difference over 2 960 152 bytes), `ps2-rt/src/vu1p/hle.rs::compute`
//! (reading of the UNPACKs), working notes.
//!
//! Layout of a batch (VERIFIED on 2 090 batches):
//! ```text
//!  +0x00  UNPACK V4-32 NUM=10 IMM=0x8000 (0x6c0a8000)      header: 10 qwords (160 bytes)
//!  +0x04  qword 0 = {n triangles, colour delta, output delta, ...}
//!         qword 2 = GIF tag A+D (NLOOP = number of registers), qwords 3.. = {data, address}
//!                   (TEX0_2 = 7, CLAMP_2 = 9, ... ; address 0 = no effect)
//!         qword 8 = GIF tag of the geometry (NLOOP = n, PRIM in PRE/PRIM)
//!  +0xa4  UNPACK V4-8  NUM=3n : RGBA colours (4 bytes/vertex)
//!         STMASK 0x20000000 + 0x50
//!         UNPACK V2-16 NUM=3n : texcoords s16 (s, t) in 1/4096
//!         STMASK 0x20000000 + 0x40
//!         UNPACK V3-32 NUM=3n : positions f32 x,y,z
//!         (most often MSCNT 0x17000000)
//! ```
//! The vertices are listed as a triangle soup: vertices 3k, 3k+1, 3k+2 = triangle k.

/// VIF UNPACK V4-32 command of the batch headers (cmd 0x6c, NUM 10, IMM with FLG bit 0x8000).
const UNPACK_HEADER_BATCH: u32 = 0x6c;
const UNPACK_NUM_HEADER: u32 = 10;
const FLG_MASK: u32 = 0x8000;
/// UNPACK V4-8 (colours), V2-16 (texcoords), V3-32 (positions).
const UNPACK_COLORS: u32 = 0x6e;
const UNPACK_TEXCOORDS: u32 = 0x75;
const UNPACK_POSITIONS: u32 = 0x78;
/// Size of the batch header (10 qwords) and offset of the 1st UNPACK command after the word 0x6c.
const BYTES_HEADER: usize = 160;
/// Between two data blocks: STMASK (4 bytes) + mask value (4 bytes).
const BYTES_MASK: usize = 8;
/// Maximum number of triangles per batch (bound of the VU1 kernel, `hle.rs::compute`).
pub const TRIANGLES_MAX: usize = 200;
/// Scale of the texture coordinates (12 fractional bits).
pub const TEXCOORD_SCALE: f32 = 4096.0;

/// GS registers written by the batch headers (A+D numbers).
const REG_TEX0_1: u64 = 6;
const REG_TEX0_2: u64 = 7;

/// Breakdown of the GS register TEX0 (GS Manual fields).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub struct Tex0 {
    /// Base address of the texture (pages of 64 words).
    pub tbp0: u16,
    /// Width of the buffer (units of 64 pixels).
    pub tbw: u8,
    /// Pixel format (PSM).
    pub psm: u8,
    /// log2 of the width / height of the texture.
    pub tw: u8,
    pub th: u8,
    /// Texture function (TFX, bits 35-36) and handling of the texture alpha
    /// (TCC, bit 34): reference GS decode `TexState::from_tex0`
    /// (gpu/ps2-gs-front/src/vram.rs).
    pub tcc: bool,
    pub tfx: u8,
    /// Address of the palette (units of 64 words), palette format, mode, palette offset.
    pub cbp: u16,
    pub cpsm: u8,
    pub csm: u8,
    pub csa: u8,
}

impl Tex0 {
    /// Decodes a 64-bit TEX0 word.
    pub fn from_u64(d: u64) -> Tex0 {
        Tex0 {
            tbp0: (d & 0x3fff) as u16,
            tbw: ((d >> 14) & 0x3f) as u8,
            psm: ((d >> 20) & 0x3f) as u8,
            tw: ((d >> 26) & 0xf) as u8,
            th: ((d >> 30) & 0xf) as u8,
            tcc: (d >> 34) & 1 != 0,
            tfx: ((d >> 35) & 3) as u8,
            cbp: ((d >> 37) & 0x3fff) as u16,
            cpsm: ((d >> 51) & 0xf) as u8,
            csm: ((d >> 55) & 1) as u8,
            csa: ((d >> 56) & 0x1f) as u8,
        }
    }
    pub fn width_value(&self) -> u32 {
        1 << self.tw
    }
    pub fn height_value(&self) -> u32 {
        1 << self.th
    }
}

/// Vertex animation modes (qword 1, x of the header; `hle.rs::pre_passe`), w and z read in 5(vi0).
pub const MODE_POSITIONS: u8 = 1;
pub const MODE_TEXCOORDS: u8 = 3;
pub const MODE_COLORS: u8 = 4;
pub const MODE_SCROLLING: u8 = 5;
/// Reflection layer (scenery kernel 0x0f50): one normal per vertex instead of the texture coordinates.
pub const MODE_REFLECTION: u8 = 6;
/// Reflection layer whose positions are animated as in `MODE_POSITIONS`.
pub const MODE_REFLECTION_POSITIONS: u8 = 7;

/// Second key of an animated batch: the VU1 kernel draws `a + (b - a) * w`, b following the positions.
#[derive(Clone, Debug, PartialEq)]
pub enum Second {
    Positions(Vec<[f32; 3]>),
    Texcoords(Vec<[i16; 2]>),
    Colors(Vec<[u8; 4]>),
}

/// A scenery batch: `triangles` triangles in a soup, a single texture state.
#[derive(Clone, Debug)]
pub struct Batch {
    /// Offset in the file of the UNPACK word 0x6c0a8000.
    pub offset: usize,
    /// Index of the map object to which the batch belongs.
    pub object: u32,
    pub triangles: u16,
    /// PRIM field of the geometry GIF tag (bit 6 = ABE, bit 4 = TME, ...). 0 if absent.
    pub prim: u16,
    /// Texture state in force for this batch (last TEX0 written in the stream, in file order).
    pub tex0: Tex0,
    /// GS registers ALPHA / TEST / ZBUF inherited from the A+D stream of the map (None = never written).
    pub alpha: Option<u64>,
    pub test: Option<u64>,
    pub zbuf: Option<u64>,
    /// Inherited CLAMP register (bits 0-1: S, 2-3: T; 0 = repeat, 1 = edge).
    pub clamp: Option<u64>,
    /// 3 x `triangles` values, same indices for the three arrays.
    pub colors: Vec<[u8; 4]>,
    /// (s, t) in 1/4096.
    pub texcoords: Vec<[i16; 2]>,
    pub positions: Vec<[f32; 3]>,
    /// Normals of a reflection layer, empty otherwise.
    pub normals: Vec<[f32; 3]>,
    /// Animation mode: 0 (still), `MODE_*`. Modes 1, 3 and 4 without a readable second key are worth 0.
    pub mode: u8,
    /// Second key of modes 1, 3 and 4.
    pub second_value: Option<Second>,
}

impl Batch {
    /// Alpha blending active (ABE bit of the PRIM).
    pub fn blend_alpha(&self) -> bool {
        self.prim & (1 << 6) != 0
    }
    /// Texture active (TME bit of the PRIM).
    pub fn texture_active(&self) -> bool {
        self.prim & (1 << 4) != 0
    }
}

/// Bounding box of an object (present in some object headers, 0 otherwise).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BoxValue {
    pub min: [f32; 3],
    pub max: [f32; 3],
}

/// Group of contiguous batches (separated from the others by object header bytes).
#[derive(Clone, Debug)]
pub struct ObjectMap {
    pub first_batch: usize,
    pub batches_count: usize,
    /// Bytes read 0x78 / 0x68 before the 1st batch, read as (min, max) of a bounding box.
    /// VERIFIED on 156 objects out of 451 (box containing all the vertices); on the others these bytes have a
    /// different meaning (object header type not decoded): do not use without a test.
    pub box_value: Option<BoxValue>,
}

#[derive(Debug)]
pub enum ErrorMap {
    StepMap1,
    NoneBatch,
}

#[derive(Debug)]
pub struct Map {
    pub batches: Vec<Batch>,
    pub objects: Vec<ObjectMap>,
}

fn u32le(d: &[u8], o: usize) -> Option<u32> {
    d.get(o..o + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}
fn u64le(d: &[u8], o: usize) -> Option<u64> {
    d.get(o..o + 8).map(|b| u64::from_le_bytes(b.try_into().unwrap()))
}
fn f32le(d: &[u8], o: usize) -> Option<f32> {
    u32le(d, o).map(f32::from_bits)
}

/// Mot UNPACK : (cmd, num, imm).
fn unpack(word_value: u32) -> (u32, u32, u32) {
    (word_value >> 24, (word_value >> 16) & 0xff, word_value & 0xffff)
}

/// GS state accumulated during the walk (TEX0 of the last batch that wrote one).
#[derive(Default)]
struct GsState {
    tex0: u64,
    alpha: Option<u64>,
    test: Option<u64>,
    zbuf: Option<u64>,
    clamp: Option<u64>,
}

/// Reads the batch whose word 0x6c0a8000 is at `a`. Returns the batch (without object) and the end offset
/// of the data (after the positions).
fn read_batch(d: &[u8], a: usize, state_value: &mut GsState) -> Option<(Batch, usize)> {
    let (cmd, num, imm) = unpack(u32le(d, a)?);
    if cmd != UNPACK_HEADER_BATCH || num != UNPACK_NUM_HEADER || imm & FLG_MASK == 0 {
        return None;
    }
    let header = a + 4;
    let n = (u32le(d, header)? & 0xffff) as usize;
    if n == 0 || n > TRIANGLES_MAX {
        return None;
    }
    let v = 3 * n;
    // colours
    let c = header + BYTES_HEADER;
    let (cmd, num, _) = unpack(u32le(d, c)?);
    if cmd != UNPACK_COLORS || num as usize != v {
        return None;
    }
    let colors_o = c + 4;
    // texcoords
    let t = colors_o + 4 * v + BYTES_MASK;
    let (cmd, num, _) = unpack(u32le(d, t)?);
    // Reflection layer: normals (3 floats) in place of the texcoords, positions just behind.
    let reflection = cmd == UNPACK_POSITIONS;
    if !(cmd == UNPACK_TEXCOORDS || reflection) || num as usize != v {
        return None;
    }
    let tex_o = t + 4;
    // positions
    let p = if reflection { tex_o + 12 * v } else { tex_o + 4 * v + BYTES_MASK };
    let (cmd, num, _) = unpack(u32le(d, p)?);
    if cmd != UNPACK_POSITIONS || num as usize != v {
        return None;
    }
    let pos_o = p + 4;
    let end_value = pos_o + 12 * v;
    if end_value > d.len() {
        return None;
    }
    // Read once: the environment variable was re-read for each register of each batch.
    static READING: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    let reading = READING.get_or_init(|| std::env::var_os("FFX_SCENERY_REGS_LOG").is_some());
    // GIF tag A+D (qword 2): NLOOP registers follow at qwords 3..
    let tag_ad = u64le(d, header + 32)?;
    let regs_ad = u64le(d, header + 40)?;
    if regs_ad & 0xf == 0xe {
        let nloop = ((tag_ad & 0x7fff) as usize).min(5);
        for k in 0..nloop {
            let datum = u64le(d, header + 16 * (3 + k))?;
            let address_value = u64le(d, header + 16 * (3 + k) + 8)? & 0xff;
            if (address_value == REG_TEX0_1 || address_value == REG_TEX0_2) && datum != 0 {
                state_value.tex0 = datum;
            }
            match address_value {
                0x42 | 0x43 => state_value.alpha = Some(datum),
                0x47 | 0x48 => state_value.test = Some(datum),
                0x4e | 0x4f => state_value.zbuf = Some(datum),
                0x08 | 0x09 => state_value.clamp = Some(datum),
                _ => {}
            }
            if *reading {
                eprintln!("SCENERY_REGS batch@{a} reg=0x{address_value:02x} val=0x{datum:016x}");
            }
        }
    }
    // Geometry tag (qword 8): PRE (bit 46) + PRIM (bits 47..57) of the high word.
    let tag_geo_hi = u64le(d, header + 16 * 8 + 0)? >> 32;
    let prim = if tag_geo_hi & (1 << 14) != 0 { ((tag_geo_hi >> 15) & 0x7ff) as u16 } else { 0 };
    let colors = (0..v)
        .map(|i| {
            let o = colors_o + 4 * i;
            [d[o], d[o + 1], d[o + 2], d[o + 3]]
        })
        .collect();
    let texcoords = (0..v)
        .map(|i| {
            if reflection { return [0; 2]; }
            let o = tex_o + 4 * i;
            [i16::from_le_bytes([d[o], d[o + 1]]), i16::from_le_bytes([d[o + 2], d[o + 3]])]
        })
        .collect();
    let positions = (0..v)
        .map(|i| {
            let o = pos_o + 12 * i;
            [f32le(d, o).unwrap(), f32le(d, o + 4).unwrap(), f32le(d, o + 8).unwrap()]
        })
        .collect();
    // Animation: the second key follows the positions, 3n qwords after them in VU1 memory. File: STMASK then
    // UNPACK for modes 1 and 3, UNPACK V4-8 directly for mode 4 (all the maps of the ISO).
    let mode = u32le(d, header + 16)?;
    let mut end_value = end_value;
    let mut second_value = None;
    if matches!(mode, 1 | 3 | 4) {
        let cmd_expected = match mode { 1 => UNPACK_POSITIONS, 3 => UNPACK_TEXCOORDS, _ => UNPACK_COLORS };
        let step = if mode == 1 { 12 } else { 4 };
        let q = end_value + if mode == 4 { 0 } else { BYTES_MASK };
        let positions_address = u32le(d, p)? & 0x3ff;
        if let Some((cmd, num, imm)) = u32le(d, q).map(unpack) {
            let o = q + 4;
            if cmd == cmd_expected && num as usize == v && imm & 0x3ff == (positions_address + v as u32) & 0x3ff && o + step * v <= d.len() {
                let bytes_value = d[o..o + step * v].chunks_exact(step);
                second_value = Some(match mode {
                    1 => Second::Positions(bytes_value.map(|b| std::array::from_fn(|i| f32le(b, 4 * i).unwrap())).collect()),
                    3 => Second::Texcoords(bytes_value.map(|b| [i16::from_le_bytes([b[0], b[1]]), i16::from_le_bytes([b[2], b[3]])]).collect()),
                    _ => Second::Colors(bytes_value.map(|b| [b[0], b[1], b[2], b[3]]).collect()),
                });
                end_value = o + step * v;
            }
        }
    }
    let normals = if reflection { (0..v).map(|i| std::array::from_fn(|k| f32le(d, tex_o + 12 * i + 4 * k).unwrap())).collect() } else { Vec::new() };
    let mode = if reflection {
        if matches!(second_value, Some(Second::Positions(_))) { MODE_REFLECTION_POSITIONS } else { second_value = None; MODE_REFLECTION }
    } else if second_value.is_some() || mode == MODE_SCROLLING as u32 { mode as u8 } else { 0 };
    Some((
        Batch { offset: a, object: 0, triangles: n as u16, prim, tex0: Tex0::from_u64(state_value.tex0), alpha: state_value.alpha, test: state_value.test, zbuf: state_value.zbuf, clamp: state_value.clamp, colors, texcoords, positions, normals, mode, second_value },
        end_value,
    ))
}

/// Parses a decompressed MAP1 file.
pub fn analyse(d: &[u8]) -> Result<Map, ErrorMap> {
    if d.get(0..4) != Some(b"MAP1") {
        return Err(ErrorMap::StepMap1);
    }
    let mut batches: Vec<Batch> = vec![];
    let mut ends: Vec<usize> = vec![];
    let mut state_value = GsState::default();
    let mut a = 0usize;
    while a + 4 <= d.len() {
        match read_batch(d, a, &mut state_value) {
            Some((batch_value, end_value)) => {
                batches.push(batch_value);
                ends.push(end_value);
                a = end_value;
            }
            None => a += 4,
        }
    }
    if batches.is_empty() {
        return Err(ErrorMap::NoneBatch);
    }
    // Objects: a batch that follows the previous one by more than MSCNT (4 bytes) opens a new object.
    let mut objects: Vec<ObjectMap> = vec![];
    for i in 0..batches.len() {
        let new_value = i == 0 || batches[i].offset - ends[i - 1] > 4;
        if new_value {
            let a = batches[i].offset;
            let box_value = if a >= 0x78 {
                let read3 = |o: usize| Some([f32le(d, o)?, f32le(d, o + 4)?, f32le(d, o + 8)?]);
                match (read3(a - 0x78), read3(a - 0x68)) {
                    (Some(min), Some(max)) if min != [0.0; 3] || max != [0.0; 3] => Some(BoxValue { min, max }),
                    _ => None,
                }
            } else {
                None
            };
            objects.push(ObjectMap { first_batch: i, batches_count: 0, box_value });
        }
        let k = objects.len() - 1;
        objects[k].batches_count += 1;
        batches[i].object = k as u32;
    }
    Ok(Map { batches, objects })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// Builds a synthetic batch of `n` triangles (positions = index, colour = 0x80).
    pub fn batch_synthetic(n: usize, tex0: u64) -> Vec<u8> {
        let v = 3 * n;
        let mut o = vec![];
        let w = |o: &mut Vec<u8>, x: u32| o.extend_from_slice(&x.to_le_bytes());
        w(&mut o, 0x6c0a8000);
        let mut ent = vec![0u8; BYTES_HEADER];
        ent[0..4].copy_from_slice(&(n as u32).to_le_bytes());
        // qword 2: label A+D, NLOOP = 1; regs = 0xe
        ent[32..40].copy_from_slice(&1u64.to_le_bytes());
        ent[40..48].copy_from_slice(&0xeu64.to_le_bytes());
        // qword 3 : TEX0_2
        ent[48..56].copy_from_slice(&tex0.to_le_bytes());
        ent[56..64].copy_from_slice(&REG_TEX0_2.to_le_bytes());
        // qword 8 : PRE + PRIM 0x29b
        ent[128..136].copy_from_slice(&(((1u64 << 14) | (0x29bu64 << 15)) << 32).to_le_bytes());
        o.extend_from_slice(&ent);
        w(&mut o, 0x6e000000 | ((v as u32) << 16) | 0xc00a);
        for _ in 0..v {
            o.extend_from_slice(&[0x80, 0x80, 0x80, 0x80]);
        }
        w(&mut o, 0x20000000);
        w(&mut o, 0x50);
        w(&mut o, 0x75000000 | ((v as u32) << 16) | 0x8049);
        for i in 0..v {
            o.extend_from_slice(&(i as i16).to_le_bytes());
            o.extend_from_slice(&(2 * i as i16).to_le_bytes());
        }
        w(&mut o, 0x20000000);
        w(&mut o, 0x40);
        w(&mut o, 0x78000000 | ((v as u32) << 16) | 0x8088);
        for i in 0..v {
            for k in 0..3 {
                o.extend_from_slice(&((i * 3 + k) as f32).to_le_bytes());
            }
        }
        w(&mut o, 0x17000000);
        o
    }

    #[test]
    fn batch_synthetic_reread() {
        let mut f = b"MAP1".to_vec();
        f.extend(vec![0u8; 12]);
        let tex0 = 12032u64 | (4 << 14) | (19 << 20) | (8 << 26) | (8 << 30);
        f.extend(batch_synthetic(2, tex0));
        f.extend(batch_synthetic(3, 0));
        let c = analyse(&f).unwrap();
        assert_eq!(c.batches.len(), 2);
        assert_eq!(c.objects.len(), 1);
        let l = &c.batches[0];
        assert_eq!((l.triangles, l.positions.len()), (2, 6));
        assert_eq!(l.tex0.tbp0, 12032);
        assert_eq!(l.tex0.psm, 19);
        assert_eq!((l.tex0.width_value(), l.tex0.height_value()), (256, 256));
        assert_eq!(l.prim, 0x29b);
        assert!(l.texture_active() && !l.blend_alpha());
        assert_eq!(l.positions[4], [12.0, 13.0, 14.0]);
        assert_eq!(l.texcoords[3], [3, 6]);
        // The TEX0 persists on the next batch that does not write one.
        assert_eq!(c.batches[1].tex0.tbp0, 12032);
    }

    /// Synthetic animated batch: mode in the header, second key after the positions.
    fn batch_anime(n: usize, mode: u32) -> Vec<u8> {
        let v = 3 * n;
        let mut o = batch_synthetic(n, 0);
        o.truncate(o.len() - 4);
        o[4 + 16..4 + 20].copy_from_slice(&mode.to_le_bytes());
        let (cmd, step) = match mode { 1 => (0x78u32, 12), 3 => (0x75, 4), _ => (0x6e, 4) };
        // VU1 address of the positions in `batch_synthetic`: 0x88.
        if mode != 4 {
            for m in [0x20000000u32, 0x40] {
                o.extend_from_slice(&m.to_le_bytes());
            }
        }
        o.extend_from_slice(&(cmd << 24 | (v as u32) << 16 | (0x8088 + v as u32)).to_le_bytes());
        o.extend((0..step * v).map(|i| i as u8));
        o.extend_from_slice(&0x17000000u32.to_le_bytes());
        o
    }

    #[test]
    fn second_batches_key_animes() {
        let mut f = b"MAP1".to_vec();
        f.extend(vec![0u8; 12]);
        for mode in [1, 3, 4, 5] {
            f.extend(batch_anime(2, mode));
        }
        f.extend(batch_synthetic(2, 0));
        let c = analyse(&f).unwrap();
        // The batch in mode 5 keeps a stray second key: it must not be taken.
        assert_eq!(c.batches.iter().map(|l| l.mode).collect::<Vec<_>>(), [1, 3, 4, 5, 0]);
        let Some(Second::Positions(p)) = &c.batches[0].second_value else { panic!("positions") };
        assert_eq!((p.len(), p[1][0].to_bits()), (6, 0x0f0e0d0c));
        let Some(Second::Texcoords(t)) = &c.batches[1].second_value else { panic!("texcoords") };
        assert_eq!(t[1], [0x0504, 0x0706]);
        let Some(Second::Colors(k)) = &c.batches[2].second_value else { panic!("colors") };
        assert_eq!(k[1], [4, 5, 6, 7]);
        assert!(c.batches[3].second_value.is_none() && c.batches[4].second_value.is_none());
        // The first key remains the one read.
        assert_eq!(c.batches[0].positions[1], [3.0, 4.0, 5.0]);
    }

    #[test]
    fn refuse_non_map1() {
        assert!(matches!(analyse(b"ABCD0000"), Err(ErrorMap::StepMap1)));
    }
}
