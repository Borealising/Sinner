//! Scenery VALIDATION tools against the real rendering (they are not used by the game).
//!
//! * `Snapshot::open_data` reads the EE RAM of a FFXSNAP snapshot (`ps2-rt/src/snapshot.rs`);
//! * `read_corpus` reads a VU1 corpus T9V2 (`vu1p/exec.rs::corpus::emit`): state of the VU1 at each
//!   launch (data memory, registers) and GIF packet produced;
//! * `valid` compares, for each scenery batch launched in the corpus, the projection computed here
//!   (positions READ IN THE ISO x matrix read in RAM) with the XYZF2 really emitted by the VU1.
//! Origin: working-notes method (deviation <= 0.5 px).
use crate::map::Map;
use crate::projection::{screen_12_4, product, Matrix};
use std::collections::HashMap;

/// EE addresses (game RAM) of the camera and of the placement matrix of the map.
/// `DAT_0057ea10` = View x Projection; the map matrix (scale 10) is at 0x5ffcb0
/// (HYPOTHESIS: found by searching for diag(10,10,10,1); confirmed by the numerical result).
pub const CAMERA_ADDRESS: u32 = 0x0057_ea10;
pub const MAP_MATRIX_ADDRESS: u32 = 0x005f_fcb0;

pub struct Snapshot {
    pub ram: Vec<u8>,
    /// GS registers (A+D mirror, 256 qwords) read from the `GS  ` section of the
    /// snapshot (decor2: XYOFFSET and frame state for the DrawList).
    /// Section header (ps2-rt `gs.rs::snap_write_front`): 1 byte path,
    /// 8 bytes active path, 1 byte prim, 4 bytes colour, 5 f32 (20 bytes), 8 bytes tag =
    /// 42 bytes, then the 256 registers as u64.
    pub gs_regs: [u64; 256],
}

impl Snapshot {
    pub fn open_data(path_value: &std::path::Path) -> std::io::Result<Snapshot> {
        let d = std::fs::read(path_value)?;
        let err = |m: &str| std::io::Error::new(std::io::ErrorKind::InvalidData, m.to_string());
        // Raw 32 MB memory (engine log).
        if d.len() >= 0x0200_0000 && !d.starts_with(b"FFXSNAP") { return Ok(Snapshot { ram: d[..0x0200_0000].to_vec(), gs_regs: [0; 256] }); }
        if d.len() < 48 || &d[..7] != b"FFXSNAP" {
            return Err(err("not an FFXSNAP"));
        }
        let ram_size = u32::from_le_bytes(d[24..28].try_into().unwrap()) as usize;
        let mut ram = None;
        let mut gs_regs = [0u64; 256];
        let mut o = 48usize;
        loop {
            if o + 12 > d.len() {
                break;
            }
            let tag = &d[o..o + 4];
            let ln = u64::from_le_bytes(d[o + 4..o + 12].try_into().unwrap()) as usize;
            if tag == b"RAM " {
                let start_data = o + 12;
                ram = Some(d[start_data..start_data + ram_size].to_vec());
            } else if tag == b"GS  " {
                let start_data = o + 12 + 42;
                if start_data + 8 * 256 <= d.len() {
                    for (i, r) in gs_regs.iter_mut().enumerate() {
                        *r = u64::from_le_bytes(d[start_data + 8 * i..start_data + 8 * i + 8].try_into().unwrap());
                    }
                }
            } else if tag == b"END " {
                break;
            }
            o += 12 + ln;
        }
        let ram = ram.ok_or_else(|| err("RAM section missing"))?;
        Ok(Snapshot { ram, gs_regs })
    }
    /// GS XYOFFSET of the context (0/1) in 1/16 of a pixel: register 0x18+context,
    /// OFX bits 0..16, OFY bits 32..48 (same reading as
    /// `rendu_natif::xyoffset_jeu` in ffx-rewritten).
    pub fn xyoffset(&self, context: u8) -> (i32, i32) {
        let v = self.gs_regs[(0x18 + context as usize) & 0xff];
        ((v & 0xffff) as u16 as i16 as i32, ((v >> 32) & 0xffff) as u16 as i16 as i32)
    }
    pub fn f32(&self, address_value: u32) -> f32 {
        let o = (address_value & 0x01ff_ffff) as usize;
        f32::from_le_bytes(self.ram[o..o + 4].try_into().unwrap())
    }
    pub fn matrix(&self, address_value: u32) -> Matrix {
        let mut m = [[0f32; 4]; 4];
        for i in 0..4 {
            for j in 0..4 {
                m[i][j] = self.f32(address_value + 16 * i as u32 + 4 * j as u32);
            }
        }
        m
    }
    /// Scenery matrix: (map matrix) x (camera), row-vector convention.
    pub fn scenery_matrix(&self) -> Matrix {
        product(&self.matrix(MAP_MATRIX_ADDRESS), &self.matrix(CAMERA_ADDRESS))
    }
}

/// Corpus record (kind=0 entry or kind=1 output of a VU1 launch).
pub struct Record {
    pub kind: u8,
    pub launch: u8,
    pub pc_in: u32,
    pub top: u32,
    pub vf: [u32; 128],
    pub data: Vec<u8>,
    pub packets: Vec<Vec<u8>>,
}

pub fn read_corpus(path_value: &std::path::Path) -> std::io::Result<Vec<Record>> {
    let b = std::fs::read(path_value)?;
    let u32_ = |o: usize| u32::from_le_bytes(b[o..o + 4].try_into().unwrap());
    let mut o = 0usize;
    let mut v = vec![];
    while o + 6 <= b.len() {
        if &b[o..o + 4] != b"T9V2" {
            return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, format!("T9V2 expected a {o}")));
        }
        let (kind, launch) = (b[o + 4], b[o + 5]);
        o += 6;
        let pc_in = u32_(o);
        let top = u32_(o + 8);
        o += 32 + 8 + 1; // 8 u32, cycle u64, flags
        let n = u32_(o) as usize;
        o += 4 + 12 * n + 8 + 1 + 4;
        let mut vf = [0u32; 128];
        for (i, x) in vf.iter_mut().enumerate() {
            *x = u32_(o + 4 * i);
        }
        o += 512 + 16 + 12 + 64;
        let ld = u32_(o) as usize;
        o += 4;
        let data = b[o..o + ld].to_vec();
        o += ld;
        let lc = u32_(o) as usize;
        o += 4 + lc;
        let npk = u32_(o) as usize;
        o += 4;
        let mut packets = vec![];
        for _ in 0..npk {
            let l = u32_(o) as usize;
            o += 4;
            packets.push(b[o..o + l].to_vec());
            o += l;
        }
        if &b[o..o + 4] != b"END0" {
            return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "END0 expected"));
        }
        o += 4;
        v.push(Record { kind, launch, pc_in, top, vf, data, packets });
    }
    Ok(v)
}

/// Validation result.
#[derive(Debug, Default)]
pub struct Summary {
    pub launches: usize,
    pub batches_paired: usize,
    pub batches_without_mapping: usize,
    pub vertices_comparables: usize,
    pub vertices_in_0_5_px: usize,
    pub gap_max_px: f32,
    pub gap_median_px: f32,
}

impl Summary {
    pub fn ratio(&self) -> f64 {
        self.vertices_in_0_5_px as f64 / self.vertices_comparables.max(1) as f64
    }
}

/// Compares the projection of each batch of the corpus (found in `map_value` by its first 3 positions)
/// with the XYZF2 emitted. `matrix` = scenery matrix read in RAM.
pub fn valid(map_value: &Map, corpus: &[Record], matrix: &Matrix) -> Summary {
    let mut batches_key: HashMap<[u32; 9], usize> = HashMap::new();
    for (i, l) in map_value.batches.iter().enumerate() {
        let c = key_value(&l.positions[0], &l.positions[1], &l.positions[2]);
        batches_key.entry(c).or_insert(i);
    }
    let mut b = Summary::default();
    let mut gaps_value: Vec<f32> = vec![];
    for (k, r) in corpus.iter().enumerate() {
        // k2a0 launches: MSCAL 0x2a0 or MSCNT 0x670 on the scenery microprogram.
        if r.kind != 0 || r.launch != 1 || !(r.pc_in == 0x2a0 || r.pc_in == 0x670) {
            continue;
        }
        let Some(output) = corpus.get(k + 1).filter(|s| s.kind == 1 && !s.packets.is_empty()) else { continue };
        b.launches += 1;
        let q = |i: usize, w: usize| u32::from_le_bytes(r.data[(i * 16 + 4 * w)..(i * 16 + 4 * w + 4)].try_into().unwrap());
        let vi6 = (r.top & 0x3ff) as usize;
        let n = (q(vi6, 0) & 0xffff) as usize;
        if n == 0 || n > 200 {
            continue;
        }
        let vi8 = (q(vi6, 1) & 0xffff) as usize + vi6;
        let vi9 = vi8 + 3 * n;
        let vi7 = vi9 + 3 * n;
        let pos = |j: usize| [f32::from_bits(q(vi7 + j, 0)), f32::from_bits(q(vi7 + j, 1)), f32::from_bits(q(vi7 + j, 2))];
        let Some(&idx) = batches_key.get(&key_value(&pos(0), &pos(1), &pos(2))) else {
            b.batches_without_mapping += 1;
            continue;
        };
        let batch_value = &map_value.batches[idx];
        if batch_value.triangles as usize != n {
            b.batches_without_mapping += 1;
            continue;
        }
        b.batches_paired += 1;
        let pk = &output.packets[0];
        for (j, p) in batch_value.positions.iter().enumerate() {
            // Output packet: 6 qwords of header, then (ST, RGBAQ, XYZF2) per vertex.
            let o = (6 + 3 * j + 2) * 16;
            if o + 8 > pk.len() {
                break;
            }
            let ox = i32::from_le_bytes(pk[o..o + 4].try_into().unwrap()) as f32;
            let oy = i32::from_le_bytes(pk[o + 4..o + 8].try_into().unwrap()) as f32;
            let Some((x, y, _)) = screen_12_4(matrix, *p) else { continue };
            if x.abs() > 60000.0 || y.abs() > 60000.0 {
                continue;
            }
            let e = (x - ox).abs().max((y - oy).abs()) / 16.0;
            b.vertices_comparables += 1;
            if e <= 0.5 {
                b.vertices_in_0_5_px += 1;
            }
            gaps_value.push(e);
        }
    }
    gaps_value.sort_by(|a, b| a.partial_cmp(b).unwrap());
    if !gaps_value.is_empty() {
        b.gap_median_px = gaps_value[gaps_value.len() / 2];
        b.gap_max_px = *gaps_value.last().unwrap();
    }
    b
}

fn key_value(a: &[f32; 3], b: &[f32; 3], c: &[f32; 3]) -> [u32; 9] {
    [a[0].to_bits(), a[1].to_bits(), a[2].to_bits(), b[0].to_bits(), b[1].to_bits(), b[2].to_bits(), c[0].to_bits(), c[1].to_bits(), c[2].to_bits()]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::map::{analyse, tests::batch_synthetic};

    /// A synthetic corpus whose output = exact projection: 100% result.
    #[test]
    fn validation_synthetic() {
        let mut f = b"MAP1".to_vec();
        f.extend(vec![0u8; 12]);
        f.extend(batch_synthetic(1, 0));
        let c = analyse(&f).unwrap();
        let m: Matrix = [[1., 0., 0., 0.], [0., 1., 0., 0.], [0., 0., 0., 1.], [0., 0., 1., 0.]];
        // VU1 data memory: header at TOP=0 {n=1, dcol=0, ...}, positions at vi7 = 0 + 3 + 3 = ... we place directly
        let top = 0usize;
        let mut data = vec![0u8; 1024 * 16];
        data[top * 16..top * 16 + 4].copy_from_slice(&1u32.to_le_bytes());
        data[top * 16 + 4..top * 16 + 8].copy_from_slice(&10u32.to_le_bytes()); // vi8 = 10
        // vi9 = 13, vi7 = 16
        for j in 0..3 {
            for k in 0..3 {
                let v = c.batches[0].positions[j][k];
                let o = (16 + j) * 16 + 4 * k;
                data[o..o + 4].copy_from_slice(&v.to_le_bytes());
            }
        }
        let mut pk = vec![0u8; (6 + 9) * 16];
        for j in 0..3 {
            let (x, y, _) = screen_12_4(&m, c.batches[0].positions[j]).unwrap();
            let o = (6 + 3 * j + 2) * 16;
            pk[o..o + 4].copy_from_slice(&(x as i32).to_le_bytes());
            pk[o + 4..o + 8].copy_from_slice(&(y as i32).to_le_bytes());
        }
        let corpus = vec![
            Record { kind: 0, launch: 1, pc_in: 0x2a0, top: top as u32, vf: [0; 128], data, packets: vec![] },
            Record { kind: 1, launch: 1, pc_in: 0, top: 0, vf: [0; 128], data: vec![], packets: vec![pk] },
        ];
        let b = valid(&c, &corpus, &m);
        assert_eq!(b.batches_paired, 1);
        assert_eq!(b.vertices_comparables, 3);
        assert_eq!(b.vertices_in_0_5_px, 3);
    }
}
