//! Evaluation of compressed GPU formats (BC1 for PC, ETC1/ETC2-RGB for GLES): simple encoder
//! + reference decoder + PSNR, to measure the visual gap and the size.
//!
//! Role: decide which storage formats to keep for resident textures. NOT used in the game path:
//! it is a measurement tool (`ffx-resident`). The encoders are deliberately simple (no exhaustive search):
//! the PSNRs are LOW BOUNDS of what a tool encoder (etcpak, bc7enc) would give. The validity of ETC1 streams
//! against a hardware decoder is not checked here (HYPOTHESIS: pixel order by columns, modifier table).
//! Inputs: RGBA8 `w x h` (w, h multiples of 4). Outputs: 8-byte blocks per 4x4.

/// ETC1 modifiers (one row per 3-bit table), pixel index order 0..3 = (+a, +b, -a, -b).
const MODIFIERS_ETC: [[i32; 4]; 8] = [[2, 8, -2, -8], [5, 17, -5, -17], [9, 29, -9, -29], [13, 42, -13, -42], [18, 60, -18, -60], [24, 80, -24, -80], [33, 106, -33, -106], [47, 183, -47, -183]];

pub const BYTES_PER_BLOCK: usize = 8;

fn block_4x4(rgba: &[u8], w: usize, bx: usize, by: usize) -> [[u8; 4]; 16] {
    let mut b = [[0u8; 4]; 16];
    for y in 0..4 {
        for x in 0..4 {
            let o = ((by * 4 + y) * w + bx * 4 + x) * 4;
            b[y * 4 + x] = [rgba[o], rgba[o + 1], rgba[o + 2], rgba[o + 3]];
        }
    }
    b
}

fn gap2(a: [i32; 3], b: [i32; 3]) -> i64 {
    (0..3).map(|i| ((a[i] - b[i]) as i64).pow(2)).sum()
}

fn to565(c: [i32; 3]) -> u16 {
    let q = |v: i32, bits: u32| ((v * ((1 << bits) - 1) + 127) / 255) as u16;
    q(c[0], 5) << 11 | q(c[1], 6) << 5 | q(c[2], 5)
}
fn from565(v: u16) -> [i32; 3] {
    let e = |x: u16, bits: u32| {
        let m = (1u32 << bits) - 1;
        ((x as u32 * 255 + m / 2) / m) as i32
    };
    [e(v >> 11, 5), e((v >> 5) & 63, 6), e(v & 31, 5)]
}

/// BC1 (DXT1), 4-colour mode: extremes from the bounding box along the axis of largest variance.
pub fn encode_bc1(rgba: &[u8], w: usize, h: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(w / 4 * (h / 4) * 8);
    for by in 0..h / 4 {
        for bx in 0..w / 4 {
            let b = block_4x4(rgba, w, bx, by);
            let px: Vec<[i32; 3]> = b.iter().map(|p| [p[0] as i32, p[1] as i32, p[2] as i32]).collect();
            let moy: [f64; 3] = std::array::from_fn(|c| px.iter().map(|p| p[c] as f64).sum::<f64>() / 16.0);
            // principal axis by 4 power iterations on the covariance
            let mut axis_value = [1.0f64, 1.0, 1.0];
            for _ in 0..4 {
                let mut n = [0.0f64; 3];
                for p in &px {
                    let d: [f64; 3] = std::array::from_fn(|c| p[c] as f64 - moy[c]);
                    let s = d[0] * axis_value[0] + d[1] * axis_value[1] + d[2] * axis_value[2];
                    for c in 0..3 {
                        n[c] += d[c] * s;
                    }
                }
                let l = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt().max(1e-9);
                axis_value = [n[0] / l, n[1] / l, n[2] / l];
            }
            let proj = |p: &[i32; 3]| (0..3).map(|c| (p[c] as f64 - moy[c]) * axis_value[c]).sum::<f64>();
            let (mut lo, mut hi) = (px[0], px[0]);
            let (mut plo, mut phi) = (f64::MAX, f64::MIN);
            for p in &px {
                let v = proj(p);
                if v < plo {
                    plo = v;
                    lo = *p;
                }
                if v > phi {
                    phi = v;
                    hi = *p;
                }
            }
            let (mut c0, mut c1) = (to565(hi), to565(lo));
            if c0 < c1 {
                std::mem::swap(&mut c0, &mut c1);
            }
            let (e0, e1) = (from565(c0), from565(c1));
            let palette: [[i32; 3]; 4] = if c0 > c1 {
                [e0, e1, std::array::from_fn(|c| (2 * e0[c] + e1[c]) / 3), std::array::from_fn(|c| (e0[c] + 2 * e1[c]) / 3)]
            } else {
                [e0, e1, std::array::from_fn(|c| (e0[c] + e1[c]) / 2), [0, 0, 0]]
            };
            let mut bits = 0u32;
            for (i, p) in px.iter().enumerate() {
                let k = (0..4).min_by_key(|&k| gap2(*p, palette[k])).unwrap();
                bits |= (k as u32) << (2 * i);
            }
            out.extend_from_slice(&c0.to_le_bytes());
            out.extend_from_slice(&c1.to_le_bytes());
            out.extend_from_slice(&bits.to_le_bytes());
        }
    }
    out
}

pub fn decode_bc1(data: &[u8], w: usize, h: usize) -> Vec<u8> {
    let mut out = vec![255u8; w * h * 4];
    for by in 0..h / 4 {
        for bx in 0..w / 4 {
            let o = (by * (w / 4) + bx) * 8;
            let c0 = u16::from_le_bytes([data[o], data[o + 1]]);
            let c1 = u16::from_le_bytes([data[o + 2], data[o + 3]]);
            let bits = u32::from_le_bytes([data[o + 4], data[o + 5], data[o + 6], data[o + 7]]);
            let (e0, e1) = (from565(c0), from565(c1));
            let pal: [[i32; 3]; 4] = if c0 > c1 {
                [e0, e1, std::array::from_fn(|c| (2 * e0[c] + e1[c]) / 3), std::array::from_fn(|c| (e0[c] + 2 * e1[c]) / 3)]
            } else {
                [e0, e1, std::array::from_fn(|c| (e0[c] + e1[c]) / 2), [0, 0, 0]]
            };
            for i in 0..16 {
                let k = ((bits >> (2 * i)) & 3) as usize;
                let (x, y) = (bx * 4 + i % 4, by * 4 + i / 4);
                for c in 0..3 {
                    out[(y * w + x) * 4 + c] = pal[k][c] as u8;
                }
            }
        }
    }
    out
}

/// ETC1 sub-block: quantized base colour (`bits` bits per channel), best table and indices.
/// Returns (error, quantized base, table, per-pixel indices of the sub-block).
fn best_under_block(px: &[[i32; 3]], base: [i32; 3]) -> (i64, usize, Vec<usize>) {
    let mut best = (i64::MAX, 0usize, vec![0usize; px.len()]);
    for (t, mods) in MODIFIERS_ETC.iter().enumerate() {
        let mut err = 0i64;
        let mut idx = Vec::with_capacity(px.len());
        for p in px {
            let (k, e) = (0..4)
                .map(|k| {
                    let c: [i32; 3] = std::array::from_fn(|i| (base[i] + mods[k]).clamp(0, 255));
                    (k, gap2(*p, c))
                })
                .min_by_key(|&(_, e)| e)
                .unwrap();
            err += e;
            idx.push(k);
        }
        if err < best.0 {
            best = (err, t, idx);
        }
    }
    best
}

fn extend_value(v: i32, bits: u32) -> i32 {
    if bits == 4 { v << 4 | v } else { v << 3 | v >> 2 }
}

/// ETC1 (valid as ETC2 RGB8): individual 444 or differential 555+delta, both orientations.
pub fn encode_etc1(rgba: &[u8], w: usize, h: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(w / 4 * (h / 4) * 8);
    for by in 0..h / 4 {
        for bx in 0..w / 4 {
            let b = block_4x4(rgba, w, bx, by);
            // pixel p = column*4 + row (ETC1 order)
            let pix = |x: usize, y: usize| -> [i32; 3] { let p = b[y * 4 + x]; [p[0] as i32, p[1] as i32, p[2] as i32] };
            let mut best: Option<(i64, [u8; 8])> = None;
            for flip in [false, true] {
                // sub-blocks: without flip = left/right (2x4 columns), with flip = top/bottom
                let zone = |s: usize| -> Vec<(usize, usize)> {
                    (0..16).map(|p| (p / 4, p % 4)).filter(|&(x, y)| if flip { (y / 2) == s } else { (x / 2) == s }).collect()
                };
                let (z0, z1) = (zone(0), zone(1));
                let average = |z: &[(usize, usize)]| -> [i32; 3] { std::array::from_fn(|c| z.iter().map(|&(x, y)| pix(x, y)[c]).sum::<i32>() / z.len() as i32) };
                let (m0, m1) = (average(&z0), average(&z1));
                for differential in [false, true] {
                    let (q0, q1): ([i32; 3], [i32; 3]) = if differential {
                        let b5 = |m: [i32; 3]| -> [i32; 3] { std::array::from_fn(|c| ((m[c] * 31 + 127) / 255).clamp(0, 31)) };
                        let a = b5(m0);
                        let mut c = b5(m1);
                        for k in 0..3 {
                            c[k] = c[k].clamp(a[k] - 4, a[k] + 3);
                        }
                        (a, c)
                    } else {
                        let b4 = |m: [i32; 3]| -> [i32; 3] { std::array::from_fn(|c| ((m[c] * 15 + 127) / 255).clamp(0, 15)) };
                        (b4(m0), b4(m1))
                    };
                    let bits = if differential { 5 } else { 4 };
                    let base0: [i32; 3] = std::array::from_fn(|c| extend_value(q0[c], bits));
                    let base1: [i32; 3] = std::array::from_fn(|c| extend_value(q1[c], bits));
                    let p0: Vec<[i32; 3]> = z0.iter().map(|&(x, y)| pix(x, y)).collect();
                    let p1: Vec<[i32; 3]> = z1.iter().map(|&(x, y)| pix(x, y)).collect();
                    let (e0, t0, i0) = best_under_block(&p0, base0);
                    let (e1, t1, i1) = best_under_block(&p1, base1);
                    let err = e0 + e1;
                    if best.as_ref().is_some_and(|m| m.0 <= err) {
                        continue;
                    }
                    let mut o = [0u8; 8];
                    for c in 0..3 {
                        o[c] = if differential { (q0[c] as u8) << 3 | ((q1[c] - q0[c]) & 7) as u8 } else { (q0[c] as u8) << 4 | q1[c] as u8 };
                    }
                    o[3] = (t0 as u8) << 5 | (t1 as u8) << 2 | (differential as u8) << 1 | flip as u8;
                    let mut words_value = 0u32;
                    for (z, idx) in [(&z0, &i0), (&z1, &i1)] {
                        for (&(x, y), &k) in z.iter().zip(idx.iter()) {
                            let p = x * 4 + y;
                            words_value |= ((k as u32 >> 1) & 1) << (16 + p) | (k as u32 & 1) << p;
                        }
                    }
                    o[4..8].copy_from_slice(&words_value.to_be_bytes());
                    best = Some((err, o));
                }
            }
            out.extend_from_slice(&best.unwrap().1);
        }
    }
    out
}

pub fn decode_etc1(data: &[u8], w: usize, h: usize) -> Vec<u8> {
    let mut out = vec![255u8; w * h * 4];
    for by in 0..h / 4 {
        for bx in 0..w / 4 {
            let o = (by * (w / 4) + bx) * 8;
            let blk = &data[o..o + 8];
            let (flip, diff) = (blk[3] & 1 != 0, blk[3] & 2 != 0);
            let tables = [(blk[3] >> 5) as usize, ((blk[3] >> 2) & 7) as usize];
            let mut base = [[0i32; 3]; 2];
            for c in 0..3 {
                if diff {
                    let a = (blk[c] >> 3) as i32;
                    let d = (((blk[c] & 7) as i32) << 29) >> 29;
                    base[0][c] = extend_value(a, 5);
                    base[1][c] = extend_value((a + d).clamp(0, 31), 5);
                } else {
                    base[0][c] = extend_value((blk[c] >> 4) as i32, 4);
                    base[1][c] = extend_value((blk[c] & 15) as i32, 4);
                }
            }
            let words_value = u32::from_be_bytes([blk[4], blk[5], blk[6], blk[7]]);
            for p in 0..16 {
                let (x, y) = (p / 4, p % 4);
                let s = if flip { y / 2 } else { x / 2 };
                let k = (((words_value >> (16 + p)) & 1) << 1 | ((words_value >> p) & 1)) as usize;
                let m = MODIFIERS_ETC[tables[s]][k];
                for c in 0..3 {
                    out[((by * 4 + y) * w + bx * 4 + x) * 4 + c] = (base[s][c] + m).clamp(0, 255) as u8;
                }
            }
        }
    }
    out
}

/// PSNR (dB) on the RGB channels, only pixels whose original alpha is non-zero.
pub fn psnr_rgb(ref_: &[u8], test: &[u8]) -> f64 {
    let (mut s, mut n) = (0f64, 0f64);
    for (a, b) in ref_.chunks_exact(4).zip(test.chunks_exact(4)) {
        if a[3] == 0 {
            continue;
        }
        for c in 0..3 {
            s += ((a[c] as f64) - (b[c] as f64)).powi(2);
            n += 1.0;
        }
    }
    if s == 0.0 { 99.0 } else { 10.0 * (255.0f64 * 255.0 * n / s).log10() }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gradient(w: usize, h: usize) -> Vec<u8> {
        let mut v = vec![0u8; w * h * 4];
        for y in 0..h {
            for x in 0..w {
                let o = (y * w + x) * 4;
                v[o..o + 4].copy_from_slice(&[(x * 255 / w) as u8, (y * 255 / h) as u8, ((x + y) * 255 / (w + h)) as u8, 255]);
            }
        }
        v
    }

    #[test]
    fn bc1_and_etc1_on_gradient_remain_near() {
        let (w, h) = (32, 32);
        let src = gradient(w, h);
        let bc = decode_bc1(&encode_bc1(&src, w, h), w, h);
        let etc = decode_etc1(&encode_etc1(&src, w, h), w, h);
        assert!(psnr_rgb(&src, &bc) > 30.0, "bc1 {}", psnr_rgb(&src, &bc));
        assert!(psnr_rgb(&src, &etc) > 30.0, "etc1 {}", psnr_rgb(&src, &etc));
    }

    #[test]
    fn color_plain_exact_or_almost() {
        let src: Vec<u8> = (0..16 * 16).flat_map(|_| [200u8, 100, 50, 255]).collect();
        let etc = decode_etc1(&encode_etc1(&src, 16, 16), 16, 16);
        assert!(psnr_rgb(&src, &etc) > 38.0);
    }
}
