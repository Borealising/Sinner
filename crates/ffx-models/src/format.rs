//! Decoding of FFX's model file (character / monster), as stored in the ISO.
//!
//! Origin: compared reading of the EE RAM of the campfire (snap_adv5970) and of the ISO files
//! 11654, 11659, 11664, 11669, 11674, 11679, 11684 (identical bytes, constant offset:
//! the game loads the file as it is, then adds the load base to the pointers).
//! Pointers, microcode tasks: `FUN_0010c278`, `FUN_00107ec8`, `FUN_00123ec4`,
//! `FUN_00124260`, `FUN_0010f9f0`, `FUN_001238c8` (working notes).
//!
//! Layout (offsets in the file; all the "rel" pointers are relative to the model
//! header M):
//! ```text
//! file+0x10          u32  offset of M in the file (0x8d0 on the 7 verified models)
//! M+0x06   u16  number of parts          M+0x08  u16  number of skin groups
//! M+0x10   u32  rel -> table of part headers (0x28 bytes each)
//! M+0x14   u32  rel -> skin groups of the POSITIONS (12 bytes each)
//! M+0x20   u16  number of skin groups of the NORMALS (= M+0x08 on the verified models)
//! M+0x24   u32  rel -> skin groups of the NORMALS (12 bytes each)
//! part header: +0 u16 bone, +4 u16 nb vertices, +6 u16 nb sub-meshes,
//!   +8 rel -> rest positions (s16 x,y,z), +0x10 rel -> sub-mesh entries (12 b),
//!   +0x16 u16 nb of normals (size of the normal bank)
//! skin group: u16 bone, u16 part, u16 ref_bone, u16 flag, u32 rel -> data (see `SkinGroup`)
//! sub-mesh entry: u8 flags, u8 b1, u8 b2, u8 b3, u16 nb clusters, u16 ?, u32 rel -> clusters
//! cluster: u8 size (x16 bytes), u8 offset of the sources, u8 nb of strips, u8 ?,
//!   then 1 byte per strip (nb of vertices), then at `offset` the sources of 8 bytes
//!   (u16 position index, u16 normal index, u16 u, u16 v); bit 15 of an index = reference
//!   to a vertex already emitted by the cluster (see `resolve_indices`).
//! ```

use std::fmt;

/// Offset, in the file, of the word that gives the position of the model header M.
pub const MODEL_POINTER_OFFSET: usize = 0x10;
/// Size of a part header.
pub const PART_HEADER_SIZE: usize = 0x28;
/// Step of the part table depending on the model version (M+4): no cloth before 0x1314 (`Ch_ModelGetData` 0x100178).
pub fn part_header_step(version: u16) -> usize {
    if version < 0x1314 { 0x18 } else { PART_HEADER_SIZE }
}
/// Size of a skin group (bone, part, ref_bone, flag, data pointer).
pub const GROUP_SIZE: usize = 12;
/// Size of a sub-mesh entry.
pub const SIZE_INPUT_UNDER_MESH: usize = 12;
/// Flag of a sub-mesh in clusters/strips (the only format decoded here).
pub const CLUSTERS_FLAG: u8 = 1;
/// Scale of the skin weights (sum of the weights of a vertex = 9999..10000): 1e-4.
pub const WEIGHT_SCALE: f32 = 1e-4;

#[derive(Debug)]
pub struct ErrorModel(pub String);

impl fmt::Display for ErrorModel {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "invalid model: {}", self.0)
    }
}
impl std::error::Error for ErrorModel {}

type Res<T> = Result<T, ErrorModel>;

fn error_value<T>(text_value: impl Into<String>) -> Res<T> {
    Err(ErrorModel(text_value.into()))
}

/// Byte reader with bounds checking (an arbitrary file of the ISO must never panic).
#[derive(Clone, Copy)]
pub struct Reader<'a> {
    /// True: the bytes are the EE RAM, where the game has replaced the relative pointers by addresses.
    pub en_ram: bool,
    pub bytes_value: &'a [u8],
}

impl<'a> Reader<'a> {
    /// Target of a model pointer: relative to M in the file, address relocated in RAM.
    fn pointer(&self, m: usize, v: u32) -> usize {
        let v = v as usize;
        if self.en_ram && (v & 0x01ff_ffff) >= m { v & 0x01ff_ffff } else { m + v }
    }
    pub fn u8(&self, o: usize) -> Res<u8> {
        self.bytes_value.get(o).copied().ok_or_else(|| ErrorModel(format!("u8 read outside file @{o:#x}")))
    }
    pub fn u16(&self, o: usize) -> Res<u16> {
        match self.bytes_value.get(o..o + 2) {
            Some(b) => Ok(u16::from_le_bytes([b[0], b[1]])),
            None => error_value(format!("u16 read outside file @{o:#x}")),
        }
    }
    pub fn i16(&self, o: usize) -> Res<i16> {
        Ok(self.u16(o)? as i16)
    }
    pub fn u32(&self, o: usize) -> Res<u32> {
        match self.bytes_value.get(o..o + 4) {
            Some(b) => Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]])),
            None => error_value(format!("u32 read outside file @{o:#x}")),
        }
    }
}

/// One vertex of a strip: indices into the part's banks + raw texture coordinates.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StripVertex {
    /// Index in the position bank (0..nb_vertices).
    pub position_index: u16,
    /// Index in the normal bank (0..nb_normals).
    pub normal_index: u16,
    /// Raw texture coordinates (12 useful bits; HYPOTHESIS: value/4096 = normalised coordinate).
    pub u: u16,
    pub v: u16,
}

/// One strip of triangles (tristrip): triangle j = (j, j+1, j+2), alternating orientation.
#[derive(Clone, Debug, Default)]
pub struct Strip {
    pub vertices: Vec<StripVertex>,
}

/// Sub-mesh = one "material" (texture/palette) drawn in one piece.
#[derive(Clone, Debug)]
pub struct UnderMesh {
    pub flags_value: u8,
    /// Bytes 1..3 of the entry (material/texture indices: exact role NOT ELUCIDATED).
    pub bytes_material: [u8; 3],
    /// Strips of the sub-mesh (empty if the format is not `CLUSTERS_FLAG`).
    pub strips: Vec<Strip>,
}

/// One part of the model (body, head, weapon...): bank of vertices + sub-meshes.
#[derive(Clone, Debug)]
pub struct Part {
    /// Main bone of the part (header +0).
    pub os: u16,
    pub vertices_count: u16,
    pub normals_count: u16,
    /// Rest positions (x,y,z signed 16-bit integers, same units as the game's bank).
    pub positions_repos: Vec<[i16; 3]>,
    /// Rest normals (empty if the table is outside the file).
    pub normals_repos: Vec<[i16; 3]>,
    pub under_meshes: Vec<UnderMesh>,
}

/// Rigid vertex (S1): local position at the group's bone, implicit weight 1.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rigid {
    pub local: [i16; 3],
    /// Destination index in the bank.
    pub destination: u16,
}

/// Weighted vertex (S2/S3): local position at the group's bone, raw weight (sum ~ 10000).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Weight {
    pub local: [i16; 3],
    pub destination: u16,
    pub weight: u16,
}

/// Skin group: all the vertices tied to a bone, in the game's execution order.
/// Data: `u16 n1, u16 pad, n1 x Rigid(8 b)` then `u16 n2, n2 x Weighted(10 b)` then
/// `u16 n3, n3 x Weighted(10 b)` (for the NORMALS, the order of the last two words is weight, destination). S1 overwrites the destination, S2 overwrites it too (weight), S3 ADDS.
#[derive(Clone, Debug, Default)]
pub struct SkinGroup {
    pub os: u16,
    pub part: u16,
    pub os_ref: u16,
    pub flag: u16,
    pub rigid: Vec<Rigid>,
    pub weighted: Vec<Weight>,
    pub additive: Vec<Weight>,
}

/// Complete decoded model.
#[derive(Clone, Debug)]
pub struct Model {
    /// Offset of M in the file (= load base + this offset = address of M in EE RAM).
    pub model_offset: usize,
    pub parts_value: Vec<Part>,
    pub groups_position: Vec<SkinGroup>,
    pub groups_normal: Vec<SkinGroup>,
}

/// Role: read a skin group and its data. Inputs: reader, offset of the group, offset of M.
/// Outputs: `SkinGroup`. Origin: `FUN_00123ec4` (positions) / `FUN_00124260` (normals).
fn read_group(l: &Reader, o: usize, m: usize, normals: bool) -> Res<SkinGroup> {
    let mut g = SkinGroup {
        os: l.u16(o)?,
        part: l.u16(o + 2)?,
        os_ref: l.u16(o + 4)?,
        flag: l.u16(o + 6)?,
        ..Default::default()
    };
    // Group without data (normals absent, monster 0x10E6): the game skips it (`if (e->records != 0)`, Ch_CalcEnvelope).
    let data_value = l.u32(o + 8)?;
    if data_value == 0 {
        return Ok(g);
    }
    let mut q = l.pointer(m, data_value);
    let n1 = l.u16(q)? as usize;
    q += 4; // n1 + padding
    for _ in 0..n1 {
        g.rigid.push(Rigid { local: [l.i16(q)?, l.i16(q + 2)?, l.i16(q + 4)?], destination: l.u16(q + 6)? });
        q += 8;
    }
    for list_value in 0..2 {
        if g.flag == 0 {
            break;
        }
        let n = l.u16(q)? as usize;
        q += 2;
        for _ in 0..n {
            // Positions: (x, y, z, destination, weight). Normals: (x, y, z, weight, destination)
            // (checked: the destinations of the normals grow by 1, the weights sum to ~10000).
            let (word_a, word_b) = (l.u16(q + 6)?, l.u16(q + 8)?);
            let (destination, weight) = if normals { (word_b, word_a) } else { (word_a, word_b) };
            let p = Weight { local: [l.i16(q)?, l.i16(q + 2)?, l.i16(q + 4)?], destination, weight };
            q += 10;
            if list_value == 0 { g.weighted.push(p) } else { g.additive.push(p) }
        }
    }
    if g.flag == 0 {
        read_lists_8_bits(l, q, &mut g)?;
    }
    Ok(g)
}

/// Role: weighted lists with 8-bit weights (zero group flag). Two lists (overwrite then add)
/// of blocks {count, page of 256 vertices, entries x,y,z,index<<8|weight/255}, closed by 0xFFFF
/// or a zero count. Origin: `sgEnvelope8` (ffxdecomp sg_c.h), `Apply_Envelope` (ch_1074A8.c:326).
fn read_lists_8_bits(l: &Reader, mut q: usize, g: &mut SkinGroup) -> Res<()> {
    for list_value in 0..2 {
        while l.u16(q)? != 0xffff {
            let (count_data, page) = (l.u16(q)? as usize, l.u16(q + 2)?);
            q += 4;
            if count_data == 0 {
                break;
            }
            for _ in 0..count_data {
                let word_value = l.u16(q + 6)?;
                let destination = page * 256 + (word_value >> 8);
                // Weight brought back to the 1/10000 unit of the 16-bit lists.
                let weight = ((word_value & 0xff) as f32 * 10_000.0 / 255.0).round() as u16;
                let p = Weight { local: [l.i16(q)?, l.i16(q + 2)?, l.i16(q + 4)?], destination, weight };
                q += 8;
                if list_value == 0 { g.weighted.push(p) } else { g.additive.push(p) }
            }
        }
        q += 4;
    }
    Ok(())
}

/// "Vertex already placed" bit of a source index (bit 15 of the position index, bit 31 of the low word
/// for the normal): the index is then a REFERENCE to an already written vertex of the same cluster.
const BIT_REFERENCE: u32 = 0x8000;
const INDEX_MASK: u32 = 0x7fff;
/// An emitted vertex occupies 3 qwords (0x30 bytes) in the VU1's buffer; a reference index is
/// a distance in qwords: position = 3 x k, normal = 3 x k - 1 (k = number of vertices back).
const QWORDS_PER_VERTEX: u32 = 3;

/// Role: decode the two indices of a source (32-bit low word), resolving the references.
/// Inputs: low word, vertices already emitted by the cluster (position index, normal index).
/// Outputs: (position index, normal index) in the bank. Origin: `FUN_001238c8` 0x12391c..0x123968
/// (`r4 - index*16`: reading in the output buffer already written instead of the bank).
fn resolve_indices(word_bottom: u32, emitted_value: &[(u16, u16)]) -> Res<(u16, u16)> {
    let raw_position = word_bottom & 0xffff;
    let raw_normal = word_bottom >> 16;
    let position = if raw_position & BIT_REFERENCE != 0 {
        let distance = raw_position & INDEX_MASK;
        if distance % QWORDS_PER_VERTEX != 0 || distance == 0 || (distance / QWORDS_PER_VERTEX) as usize > emitted_value.len() {
            return error_value(format!("invalid position reference ({distance})"));
        }
        emitted_value[emitted_value.len() - (distance / QWORDS_PER_VERTEX) as usize].0
    } else {
        raw_position as u16
    };
    let normal = if raw_normal & BIT_REFERENCE != 0 {
        let distance = (raw_normal & INDEX_MASK) + 1;
        if distance % QWORDS_PER_VERTEX != 0 || (distance / QWORDS_PER_VERTEX) as usize > emitted_value.len() {
            return error_value(format!("invalid normal reference ({distance})"));
        }
        emitted_value[emitted_value.len() - (distance / QWORDS_PER_VERTEX) as usize].1
    } else {
        raw_normal as u16
    };
    Ok((position, normal))
}

/// Role: read a sub-mesh of isolated triangles (bit 0 zero), rendered as strips of 3.
/// Origin: `Sg_ExpandVtexNormTriples` 0x1239cc (ffxdecomp chr_10EA50.c, sg_c.h:28-46): same 8-byte sources
/// as the strips, bit 15 references covering the whole packet.
fn read_triangles(l: &Reader, vertices_count: usize, start_data: usize) -> Res<Vec<Strip>> {
    let mut source = start_data;
    let mut emitted_value: Vec<(u16, u16)> = Vec::with_capacity(vertices_count);
    let mut strips = Vec::with_capacity(vertices_count / 3);
    for _ in 0..vertices_count / 3 {
        let mut strip_value = Strip::default();
        for _ in 0..3 {
            let (position_index, normal_index) = resolve_indices(l.u32(source)?, &emitted_value)?;
            emitted_value.push((position_index, normal_index));
            strip_value.vertices.push(StripVertex { position_index, normal_index, u: l.u16(source + 4)?, v: l.u16(source + 6)? });
            source += 8;
        }
        // Rejection of the VU1's back faces: the sign alternates along a strip but stays fixed within
        // a list (vu1_prog1.vsm L_0610 / L_0650); the list is put back in the direction of the strips.
        strip_value.vertices.swap(1, 2);
        strips.push(strip_value);
    }
    Ok(strips)
}

/// Role: read the strips of a sub-mesh in clusters. Origin: `FUN_001238c8` (f02.rs:16396).
fn read_strips(l: &Reader, clusters_count: usize, start_data: usize) -> Res<Vec<Strip>> {
    let mut strips = Vec::new();
    let mut descriptor = start_data;
    for _ in 0..clusters_count {
        let size_in_16 = l.u8(descriptor)? as usize;
        let sources_offset = l.u8(descriptor + 1)? as usize;
        let strips_count = l.u8(descriptor + 2)? as usize;
        let mut source = descriptor + sources_offset;
        // Vertices already emitted in this cluster (references never leave the cluster).
        let mut emitted_value: Vec<(u16, u16)> = Vec::new();
        for j in 0..strips_count {
            let n = l.u8(descriptor + 4 + j)? as usize;
            let mut strip_value = Strip::default();
            for _ in 0..n {
                let (position_index, normal_index) = resolve_indices(l.u32(source)?, &emitted_value)?;
                emitted_value.push((position_index, normal_index));
                strip_value.vertices.push(StripVertex { position_index, normal_index, u: l.u16(source + 4)?, v: l.u16(source + 6)? });
                source += 8;
            }
            strips.push(strip_value);
        }
        if size_in_16 == 0 {
            return error_value("cluster of size 0");
        }
        descriptor += size_in_16 * 16;
    }
    Ok(strips)
}

impl Model {
    /// Role: decode a model file of the ISO (decompressed bytes).
    /// Inputs: file contents. Outputs: `Model` or an error (file that is not a model,
    /// pointer outside the file, index outside the bank).
    pub fn decode(file_value: &[u8]) -> Res<Model> {
        let l = Reader { bytes_value: file_value, en_ram: false };
        let m = l.u32(MODEL_POINTER_OFFSET)? as usize;
        if m < 0x20 || m + 0x30 > file_value.len() {
            return error_value("model offset outside file");
        }
        Model::decode_from(&l, m)
    }

    /// Role: decode the model already loaded in EE RAM, at the address M of its header (object+0x1cc).
    /// The file is there identically, pointers relocated.
    pub fn decode_ram(ram: &[u8], address_value: u32) -> Res<Model> {
        let m = (address_value & 0x01ff_ffff) as usize;
        if m + 0x30 > ram.len() {
            return error_value("model outside RAM");
        }
        Model::decode_from(&Reader { bytes_value: ram, en_ram: true }, m)
    }

    fn decode_from(l: &Reader, m: usize) -> Res<Model> {
        let parts_count = l.u16(m + 6)? as usize;
        let groups_count = l.u16(m + 8)? as usize;
        let groups_normals_count = l.u16(m + 0x20)? as usize;
        // 0 groups = rigid model (accessory): the vertices stay at their rest position.
        if parts_count == 0 || parts_count > 64 || groups_count > 2048 || groups_normals_count > 2048 {
            return error_value(format!("implausible counts ({parts_count} parts, {groups_count} groups)"));
        }
        let step = part_header_step(l.u16(m + 4)?);
        let table_parts = l.pointer(m, l.u32(m + 0x10)?);
        let table_groups = l.pointer(m, l.u32(m + 0x14)?);
        let table_normals = l.pointer(m, l.u32(m + 0x24)?);

        let mut parts_value = Vec::with_capacity(parts_count);
        for i in 0..parts_count {
            let h = table_parts + i * step;
            let vertices_count = l.u16(h + 4)?;
            let count_under = l.u16(h + 6)? as usize;
            let positions = l.pointer(m, l.u32(h + 8)?);
            let inputs = l.pointer(m, l.u32(h + 0x10)?);
            let normals_count = l.u16(h + 0x16)?;
            let mut positions_repos = Vec::with_capacity(vertices_count as usize);
            for v in 0..vertices_count as usize {
                let o = positions + 6 * v;
                positions_repos.push([l.i16(o)?, l.i16(o + 2)?, l.i16(o + 4)?]);
            }
            let mut under_meshes = Vec::with_capacity(count_under);
            for s in 0..count_under {
                let e = inputs + s * SIZE_INPUT_UNDER_MESH;
                let flags_value = l.u8(e)?;
                let clusters_count = l.u16(e + 4)? as usize;
                // Byte +4: number of clusters (strips) or number of vertices (isolated triangles).
                let strips = if clusters_count == 0 {
                    Vec::new()
                } else if flags_value & CLUSTERS_FLAG != 0 {
                    read_strips(l, clusters_count, l.pointer(m, l.u32(e + 8)?))?
                } else {
                    read_triangles(l, clusters_count, l.pointer(m, l.u32(e + 8)?))?
                };
                under_meshes.push(UnderMesh { flags_value, bytes_material: [l.u8(e + 1)?, l.u8(e + 2)?, l.u8(e + 3)?], strips });
            }
            // Header +0xc: rest normals (s16 x3), useful for the vertices without a skin group.
            let normals = l.pointer(m, l.u32(h + 0xc)?);
            let normals_repos = (0..normals_count as usize)
                .map(|v| { let o = normals + 6 * v; Ok([l.i16(o)?, l.i16(o + 2)?, l.i16(o + 4)?]) })
                .collect::<Res<Vec<_>>>()
                .unwrap_or_default();
            parts_value.push(Part { os: l.u16(h)?, vertices_count, normals_count, positions_repos, normals_repos, under_meshes });
        }
        let mut groups_position = Vec::with_capacity(groups_count);
        for g in 0..groups_count {
            groups_position.push(read_group(l, table_groups + g * GROUP_SIZE, m, false)?);
        }
        let mut groups_normal = Vec::with_capacity(groups_normals_count);
        for g in 0..groups_normals_count {
            groups_normal.push(read_group(l, table_normals + g * GROUP_SIZE, m, true)?);
        }
        let model = Model { model_offset: m, parts_value, groups_position, groups_normal };
        model.check_indices()?;
        Ok(model)
    }

    /// Role: check that all the indices (strips, groups) fall within the banks of their part.
    /// An arbitrary file of the ISO very rarely passes this check: it also serves as a detector.
    fn check_indices(&self) -> Res<()> {
        for (i, p) in self.parts_value.iter().enumerate() {
            for sm in &p.under_meshes {
                for b in &sm.strips {
                    for s in &b.vertices {
                        if s.position_index >= p.vertices_count || s.normal_index >= p.normals_count {
                            return error_value(format!("part {i}: index {}/{} outside bank", s.position_index, s.normal_index));
                        }
                    }
                }
            }
        }
        for (table, normals) in [(&self.groups_position, false), (&self.groups_normal, true)] {
            for g in table {
                let Some(p) = self.parts_value.get(g.part as usize) else {
                    return error_value(format!("group: part {} does not exist", g.part));
                };
                let size_value = if normals { p.normals_count } else { p.vertices_count };
                let dest = g.rigid.iter().map(|r| r.destination).chain(g.weighted.iter().chain(&g.additive).map(|x| x.destination));
                for d in dest {
                    if d >= size_value {
                        return error_value(format!("group: destination {d} >= {size_value}"));
                    }
                }
            }
        }
        Ok(())
    }
}
