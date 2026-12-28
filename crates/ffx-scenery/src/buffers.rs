//! Conversion of a `Map` into modern GPU buffers (duplicated vertices + indices + draw batches).
//!
//! Role: provide a backend (Vulkan/GLES) with buffers directly loadable: an indexed vertex
//! buffer (position, uv, colour), a u32 index buffer and a list of draws (one per batch,
//! with its texture state) sorted in the file's order (= the game's drawing order).
//! Inputs: `Map`. Outputs: `BuffersGpu`.
//! Origin: vertex layout of the k2a0 batches (`map.rs`), UV = s/4096 (hle.rs::calcule).
use crate::map::{Map, Tex0, TEXCOORD_SCALE};
use std::collections::HashMap;

/// GPU vertex (28 bytes): world position of the map (before the place matrix), normalized uv, RGBA.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GpuVertex {
    pub position: [f32; 3],
    pub uv: [f32; 2],
    pub color_value: [u8; 4],
}

/// One draw call: a range of indices (triangles) with a single texture state.
#[derive(Clone, Copy, Debug)]
pub struct DrawingBatch {
    pub first_index: u32,
    pub indices_count: u32,
    pub tex0: Tex0,
    pub prim: u16,
    pub object: u32,
}

#[derive(Debug, Default)]
pub struct BuffersGpu {
    pub vertices: Vec<GpuVertex>,
    pub indices: Vec<u32>,
    pub drawings: Vec<DrawingBatch>,
    /// Number of vertices before deduplication (3 per triangle).
    pub raw_vertices: usize,
}

/// Builds the buffers. Two identical vertices (position, uv, colour identical bit for bit) are merged.
pub fn build_value(map_value: &Map) -> BuffersGpu {
    let mut t = BuffersGpu::default();
    let mut index: HashMap<[u32; 6], u32> = HashMap::new();
    for batch_value in &map_value.batches {
        let first_value = t.indices.len() as u32;
        for i in 0..batch_value.positions.len() {
            let p = batch_value.positions[i];
            let uv = batch_value.texcoords[i];
            let c = batch_value.colors[i];
            let key_value = [p[0].to_bits(), p[1].to_bits(), p[2].to_bits(), uv[0] as u16 as u32 | (uv[1] as u16 as u32) << 16, u32::from_le_bytes(c), 0];
            let id = *index.entry(key_value).or_insert_with(|| {
                t.vertices.push(GpuVertex {
                    position: p,
                    uv: [uv[0] as f32 / TEXCOORD_SCALE, uv[1] as f32 / TEXCOORD_SCALE],
                    color_value: c,
                });
                (t.vertices.len() - 1) as u32
            });
            t.indices.push(id);
            t.raw_vertices += 1;
        }
        t.drawings.push(DrawingBatch {
            first_index: first_value,
            indices_count: t.indices.len() as u32 - first_value,
            tex0: batch_value.tex0,
            prim: batch_value.prim,
            object: batch_value.object,
        });
    }
    t
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::map::{analyse, tests::batch_synthetic};

    #[test]
    fn deduplication_and_spans() {
        let mut f = b"MAP1".to_vec();
        f.extend(vec![0u8; 12]);
        f.extend(batch_synthetic(2, 0));
        f.extend(batch_synthetic(2, 0)); // same vertices: merged
        let c = analyse(&f).unwrap();
        let t = build_value(&c);
        assert_eq!(t.raw_vertices, 12);
        assert_eq!(t.vertices.len(), 6);
        assert_eq!(t.indices.len(), 12);
        assert_eq!(t.drawings.len(), 2);
        assert_eq!((t.drawings[1].first_index, t.drawings[1].indices_count), (6, 6));
        assert_eq!(t.vertices[3].uv, [3.0 / 4096.0, 6.0 / 4096.0]);
        assert!(t.indices.iter().all(|&i| (i as usize) < t.vertices.len()));
    }
}
