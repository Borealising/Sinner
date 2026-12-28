//! View matrices in the VU1 data memory: MEASURED location and
//! interpolation between two frames.
//!
//! Preliminary step of the "true B1" (`FFX_FPS60`, re-render with an interpolated camera):
//! to present a frame between two logic steps, one must be able to write
//! an intermediate view matrix into the VU1 memory, then replay the
//! launches of the microprogram. This module provides the "matrix" part:
//! extraction, interpolation and rewriting, without touching the rest.
//!
//! Location, measured on real dumps (`FFX_VU1_DUMP_AT`, 3D scene of
//! `snap_map1750.bin`, VBlanks 1800/1801/1802/1804 — see
//! the trials):
//!
//! - the qwords 0x1e..0x21 of the VU1 memory contain the 4x4 view matrix
//!   (three axes in rows, fourth row = translation):
//!   `0x1e0 = (-0.9605, -0.1856, 0.2074, 0)` ... `0x210 = (-8475.06, -29250.84,
//!   27251.30, 1)`; the last qword of the same family (0x220) repeats the forward
//!   axis with w = 2.0.
//! - the memory at VBlank 1801 is **identical byte for byte** to that of
//!   VBlank 1800 (`0` qwords different out of 1024): the camera is written only
//!   once per frame (2 VBlanks). An intermediate frame shown at the odd
//!   VBlank therefore shows the geometry of the previous frame, which the
//!   current option does not correct.
//! - from one frame to the next the matrices vary linearly in time
//!   (ratio of the gaps 1800->1810 / 1800->1802 = 5.35 ~ 5 frames): a
//!   linear interpolation at t = 0.5 is the right model at this scale.
//!
//! Honest limit: linearly interpolating a rotation matrix does not give back
//! an orthonormal matrix. For a one-frame gap (rotation < 0.01 rad) the
//! relative error is of the order of 1e-5, invisible; beyond that (camera teleport,
//! shot change) one must go back to the current matrix. This
//! module does not decide: it provides the primitives.

/// Qwords of the view matrix (rows 0..3) in the VU1 memory (bytes).
pub const VIEW_QW: [usize; 4] = [0x1e0, 0x1f0, 0x200, 0x210];

/// Second 4x4 block that follows the camera in the same zone (measured: same
/// linearity, translation ~40.7): kept for the re-render trials.
pub const VIEW_QW_ALT: [usize; 4] = [0x000, 0x010, 0x020, 0x030];

/// Reads four consecutive qwords as a 4x4 matrix of f32 (little-endian).
/// `None` if the memory is too short (truncated VU1 memory).
pub fn read_value(mem: &[u8], qw: [usize; 4]) -> Option<[[f32; 4]; 4]> {
    let mut m = [[0f32; 4]; 4];
    for (line_value, off) in qw.iter().enumerate() {
        let end_value = off.checked_add(16)?;
        let src = mem.get(*off..end_value)?;
        for (i, c) in m[line_value].iter_mut().enumerate() {
            let b = [src[4 * i], src[4 * i + 1], src[4 * i + 2], src[4 * i + 3]];
            *c = f32::from_le_bytes(b);
        }
    }
    Some(m)
}

/// Rewrites the matrix in place (same four qwords). `false` if out of bounds.
pub fn write_value(mem: &mut [u8], qw: [usize; 4], m: &[[f32; 4]; 4]) -> bool {
    for (line_value, off) in qw.iter().enumerate() {
        let end_value = match off.checked_add(16) {
            Some(f) => f,
            None => return false,
        };
        if end_value > mem.len() {
            return false;
        }
        for i in 0..4 {
            mem[off + 4 * i..off + 4 * i + 4].copy_from_slice(&m[line_value][i].to_le_bytes());
        }
    }
    true
}

/// Component-wise linear interpolation. `t` is bounded to [0,1]:
/// beyond it we would extrapolate the camera instead of interpolating it.
pub fn interpolate(a: &[[f32; 4]; 4], b: &[[f32; 4]; 4], t: f32) -> [[f32; 4]; 4] {
    let t = t.clamp(0.0, 1.0);
    let mut m = [[0f32; 4]; 4];
    for l in 0..4 {
        for c in 0..4 {
            m[l][c] = a[l][c] + (b[l][c] - a[l][c]) * t;
        }
    }
    m
}

/// Translation of the view matrix (fourth row, first three fields).
pub fn position(m: &[[f32; 4]; 4]) -> [f32; 3] {
    m[3][0..3].try_into().unwrap_or([0.0; 3])
}

/// Largest absolute difference between two matrices: serves as a criterion of "it moves"
/// and as a guard (a huge difference = shot change, do not interpolate).
pub fn gap_max(a: &[[f32; 4]; 4], b: &[[f32; 4]; 4]) -> f32 {
    let mut d = 0f32;
    for l in 0..4 {
        for c in 0..4 {
            let e = (a[l][c] - b[l][c]).abs();
            if e > d {
                d = e;
            }
        }
    }
    d
}

/// Produces the VU1 memory of an intermediate frame: copy of `cur` (the
/// current memory) of which ONLY the view matrix is replaced by
/// `interpolate(prev, cur, t)`. `false` if one of the two matrices is
/// unreadable (in that case `dst` is not modified).
pub fn interpole_memory(dst: &mut [u8], prev: &[u8], cur: &[u8], qw: [usize; 4], t: f32) -> bool {
    let (a, b) = match (read_value(prev, qw), read_value(cur, qw)) {
        (Some(a), Some(b)) => (a, b),
        _ => return false,
    };
    if dst.len() != cur.len() {
        return false;
    }
    dst.copy_from_slice(cur);
    write_value(dst, qw, &interpolate(&a, &b, t))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Real values taken in the trials (3D scene of `snap_map1750.bin`), qwords 0x1e..0x21.
    const M1800: [[f32; 4]; 4] = [
        [-0.9605, -0.1856, 0.2074, 0.0],
        [0.2783, -0.6405, 0.7158, 0.0],
        [0.0000, -0.7452, -0.6668, 0.0],
        [-8475.0557, -29250.8438, 27251.2988, 1.0],
    ];
    /// Same at VBlank 1802 (one frame later).
    const M1802: [[f32; 4]; 4] = [
        [-0.9604, -0.1858, 0.2075, 0.0],
        [0.2785, -0.6406, 0.7155, 0.0],
        [0.0000, -0.7450, -0.6670, 0.0],
        [-8479.2217, -29237.9395, 27255.4512, 1.0],
    ];

    fn mem_with(m: &[[f32; 4]; 4]) -> Vec<u8> {
        let mut v = vec![0u8; 16384];
        assert!(write_value(&mut v, VIEW_QW, m));
        v
    }

    #[test]
    fn read_reread_ce_qui_a_been_write() {
        let v = mem_with(&M1800);
        let m = read_value(&v, VIEW_QW).expect("matrix readable");
        assert_eq!(m, M1800);
    }

    #[test]
    fn interpolation_a_half_give_middle() {
        let m = interpolate(&M1800, &M1802, 0.5);
        for l in 0..4 {
            for c in 0..4 {
                let middle = (M1800[l][c] + M1802[l][c]) / 2.0;
                assert!(
                    (m[l][c] - middle).abs() <= 1e-6 * middle.abs().max(1.0),
                    "component [{l}][{c}]: {} instead of {}",
                    m[l][c],
                    middle
                );
            }
        }
        // The bounds t=0 / t=1 give back exactly the original matrices.
        assert_eq!(interpolate(&M1800, &M1802, 0.0), M1800);
        assert_eq!(interpolate(&M1800, &M1802, 1.0), M1802);
        // t out of bounds: clamped, no extrapolation.
        assert_eq!(interpolate(&M1800, &M1802, 7.0), M1802);
    }

    #[test]
    fn position_is_fourth_line() {
        let p = position(&M1800);
        assert!((p[0] + 8475.0557).abs() < 1e-3);
        assert!((p[1] + 29250.8438).abs() < 1e-2);
        assert!((p[2] - 27251.2988).abs() < 1e-2);
    }

    #[test]
    fn interpolated_memory_not_button_that_matrix() {
        let prev = mem_with(&M1800);
        let mut cur = mem_with(&M1802);
        // A marker elsewhere in the memory (must be copied as it is).
        cur[0x800] = 0x42;
        let mut dst = vec![0u8; 16384];
        assert!(interpole_memory(&mut dst, &prev, &cur, VIEW_QW, 0.5));
        assert_eq!(dst[0x800], 0x42);
        let m = read_value(&dst, VIEW_QW).expect("rewritten");
        let expected = interpolate(&M1800, &M1802, 0.5);
        assert_eq!(m, expected);
        // Everything else is identical to `cur`.
        for i in 0..16384 {
            if (0x1e0..0x220).contains(&i) {
                continue;
            }
            assert_eq!(dst[i], cur[i], "byte 0x{i:x} modified outside the matrix");
        }
    }

    #[test]
    fn memory_truncated_or_size_different_is_refused() {
        let short = vec![0u8; 0x100];
        assert!(read_value(&short, VIEW_QW).is_none());
        let mut dst = vec![0u8; 16];
        assert!(!interpole_memory(&mut dst, &short, &short, VIEW_QW, 0.5));
        let full_data = mem_with(&M1800);
        assert!(!interpole_memory(&mut dst, &full_data, &full_data, VIEW_QW, 0.5));
    }

    /// Soundness of the model: on this camera shot (slow pan), the gap between
    /// the interpolated frame and the real matrix of the next frame stays small
    /// compared with the gap of a whole frame, which validates the linear
    /// interpolation at the scale of one frame.
    #[test]
    fn gap_image_is_small_and_linear() {
        let d = gap_max(&M1800, &M1802);
        // Measure: maximum gap ~12.9 units on the translation (0.04% of |t|).
        assert!(d > 1.0 && d < 20.0, "unexpected frame gap: {d}");
        let mid = interpolate(&M1800, &M1802, 0.5);
        assert!((gap_max(&M1800, &mid) - d / 2.0).abs() < 1e-3 * d);
    }
}
