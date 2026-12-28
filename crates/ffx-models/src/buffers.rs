//! GPU buffers of a model: vertices (rest position, texcoord, bone influences), triangle
//! indices, group palette. A GPU vertex = a unique quadruplet (position, normal, u, v)
//! of a sub-mesh; the shader computes `position = sum_i weight_i x (local_i, 1) x Mg[group_i]`
//! with `Mg` the palette supplied by `skin::palette` (bone x inverse(ref bone), updated per image).

use crate::format::{Model, UnderMesh};
use crate::skin::{influences, Influence};
use std::collections::HashMap;

/// Maximum number of influences kept per vertex (the rest is truncated then renormalised).
pub const MAX_INFLUENCES: usize = 4;
/// Dummy group of a vertex without skin: identity matrix (rigid models).
pub const GROUP_AT_REPOS: u16 = u16::MAX;
/// Divisor of the raw texture coordinates (HYPOTHESIS: 12 fraction bits, like the VU1's ITOF12).
pub const TEXCOORD_SCALE: f32 = 4096.0;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct InfluenceGpu {
    pub group: u16,
    pub weight: f32,
    pub local: [f32; 3],
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct GpuVertex {
    /// Rest position (`positions_repos` bank of the file, before skin).
    pub position_repos: [f32; 3],
    /// Index in the position bank of the part (vertices simulated in RAM: cloth).
    pub position_index: u16,
    pub texcoord: [f32; 2],
    /// Position influences (zero weight = free slot).
    pub positions: [InfluenceGpu; MAX_INFLUENCES],
    /// Normal influences (`local` = raw local normal, to normalise after skin).
    pub normals: [InfluenceGpu; MAX_INFLUENCES],
}

#[derive(Clone, Debug, Default)]
pub struct MeshGpu {
    pub part: usize,
    pub under_mesh: usize,
    pub vertices: Vec<GpuVertex>,
    /// Triangles (3 indices); uniform orientation, degenerate triangles removed.
    pub indices: Vec<u32>,
    /// Number of vertices that had more than `MAX_INFLUENCES` influences (weights truncated).
    pub truncated_count: usize,
}

/// Role: keep the `MAX_INFLUENCES` largest weights and renormalise to sum 1 if truncated.
/// Outputs: (array, truncated?).
fn compact(list_value: &[Influence], normals: bool) -> ([InfluenceGpu; MAX_INFLUENCES], bool) {
    let mut sorting: Vec<Influence> = list_value.to_vec();
    sorting.sort_by(|a, b| b.weight.partial_cmp(&a.weight).unwrap_or(std::cmp::Ordering::Equal));
    let truncate_value = sorting.len() > MAX_INFLUENCES;
    sorting.truncate(MAX_INFLUENCES);
    let sum_value: f32 = sorting.iter().map(|i| i.weight).sum();
    // Normals are normalised after skin by the game: their raw weights are kept.
    let factor = if truncate_value && !normals && sum_value > 0.0 { 1.0 / sum_value } else { 1.0 };
    let mut output = [InfluenceGpu::default(); MAX_INFLUENCES];
    for (k, i) in sorting.iter().enumerate() {
        output[k] = InfluenceGpu { group: i.group, weight: i.weight * factor, local: i.local };
    }
    (output, truncate_value)
}

impl Model {
    /// Role: build the GPU buffers of all the sub-meshes in clusters of the model.
    /// Outputs: one `MeshGpu` per non-empty sub-mesh.
    pub fn buffers_gpu(&self) -> Vec<MeshGpu> {
        let infl_pos = influences(self, false);
        let infl_nor = influences(self, true);
        let mut output = Vec::new();
        for (ip, part) in self.parts_value.iter().enumerate() {
            for (is, sm) in part.under_meshes.iter().enumerate() {
                if sm.strips.is_empty() {
                    continue;
                }
                output.push(mesh(ip, is, part.positions_repos.as_slice(), part.normals_repos.as_slice(), sm, &infl_pos[ip], &infl_nor[ip]));
            }
        }
        output
    }
}

fn mesh(
    ip: usize,
    is: usize,
    repos: &[[i16; 3]],
    normals_repos: &[[i16; 3]],
    sm: &UnderMesh,
    infl_pos: &[Vec<Influence>],
    infl_nor: &[Vec<Influence>],
) -> MeshGpu {
    let mut m = MeshGpu { part: ip, under_mesh: is, ..Default::default() };
    let mut known_value: HashMap<(u16, u16, u16, u16), u32> = HashMap::new();
    for strip_value in &sm.strips {
        let mut local_value = Vec::with_capacity(strip_value.vertices.len());
        for s in &strip_value.vertices {
            let key_value = (s.position_index, s.normal_index, s.u, s.v);
            let index_value = *known_value.entry(key_value).or_insert_with(|| {
                let r = repos[s.position_index as usize];
                let (mut positions, t1) = compact(&infl_pos[s.position_index as usize], false);
                let (mut normals, t2) = compact(&infl_nor[s.normal_index as usize], true);
                // Vertex that no group writes: rest position/normal, bound to the part's bone.
                let floats = |l: [i16; 3]| [l[0] as f32, l[1] as f32, l[2] as f32];
                if infl_pos[s.position_index as usize].is_empty() {
                    positions[0] = InfluenceGpu { group: GROUP_AT_REPOS, weight: 1.0, local: floats(r) };
                }
                if infl_nor[s.normal_index as usize].is_empty() {
                    if let Some(&n) = normals_repos.get(s.normal_index as usize) {
                        normals[0] = InfluenceGpu { group: GROUP_AT_REPOS, weight: 1.0, local: floats(n) };
                    }
                }
                m.truncated_count += (t1 || t2) as usize;
                m.vertices.push(GpuVertex {
                    position_repos: [r[0] as f32, r[1] as f32, r[2] as f32],
                    position_index: s.position_index,
                    texcoord: [s.u as f32 / TEXCOORD_SCALE, s.v as f32 / TEXCOORD_SCALE],
                    positions,
                    normals,
                });
                (m.vertices.len() - 1) as u32
            });
            local_value.push(index_value);
        }
        // The strip's indices are already deduplicated: the triangles are emitted on these indices.
        for j in 0..local_value.len().saturating_sub(2) {
            let (a, b, c) = (local_value[j], local_value[j + 1], local_value[j + 2]);
            if a == b || b == c || a == c {
                continue;
            }
            m.indices.extend_from_slice(&if j % 2 == 0 { [a, b, c] } else { [a, c, b] });
        }
    }
    m
}
