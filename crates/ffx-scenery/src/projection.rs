//! Exact projection of the VU1 kernel `k2a0`: local position -> GS screen coordinates (12.4).
//!
//! Role: reproduce `hle.rs::compute` for a vertex: h = (x, y, z, 1) x M (row vector,
//! M = vf5..vf8), q = 1/h.w, XYZF2.xy = ftoi4(h.xy * q) (x16, rounded toward zero).
//! Inputs: 4x4 matrix (4 rows of 4 f32), position. Outputs: (x, y) in 1/16 of a pixel.
//! Origin: `ps2-rt/src/vu1p/hle.rs` (calcule, l.1482-1516), working notes §3.1.

pub type Matrix = [[f32; 4]; 4];

/// Product of matrices in row-vector convention: (a x b) applies a then b (FUN_002dce38(dst, A, B): dst = B x A).
pub fn product(a: &Matrix, b: &Matrix) -> Matrix {
    let mut r = [[0f32; 4]; 4];
    for i in 0..4 {
        for j in 0..4 {
            r[i][j] = a[i][0] * b[0][j] + a[i][1] * b[1][j] + a[i][2] * b[2][j] + a[i][3] * b[3][j];
        }
    }
    r
}

/// Homogeneous vector h = (x, y, z, 1) x M.
pub fn homogeneous(m: &Matrix, p: [f32; 3]) -> [f32; 4] {
    let v = [p[0], p[1], p[2], 1.0];
    let mut h = [0f32; 4];
    for c in 0..4 {
        h[c] = m[0][c] * v[0] + m[1][c] * v[1] + m[2][c] * v[2] + m[3][c] * v[3];
    }
    h
}

/// Screen projection in 1/16 of a pixel (XYZF2); `None` if w <= 0 (behind the camera).
pub fn screen_12_4(m: &Matrix, p: [f32; 3]) -> Option<(f32, f32, f32)> {
    let h = homogeneous(m, p);
    if h[3] <= 0.0 {
        return None;
    }
    let q = 1.0 / h[3];
    Some((h[0] * q * 16.0, h[1] * q * 16.0, h[3]))
}

#[cfg(test)]
mod tests {
    use super::*;
    const ID: Matrix = [[1., 0., 0., 0.], [0., 1., 0., 0.], [0., 0., 1., 0.], [0., 0., 0., 1.]];

    #[test]
    fn identity_and_scale() {
        let mut s = ID;
        s[0][0] = 10.0;
        s[1][1] = 10.0;
        s[2][2] = 10.0;
        let m = product(&s, &ID);
        assert_eq!(homogeneous(&m, [1.0, 2.0, 3.0]), [10.0, 20.0, 30.0, 1.0]);
    }

    #[test]
    fn projection_divide_per_w() {
        let mut m = ID;
        m[2][3] = 1.0; m[3][3] = 0.0; // w = z
        let (x, y, w) = screen_12_4(&m, [4.0, 8.0, 2.0]).unwrap();
        assert_eq!((x, y, w), (32.0, 64.0, 2.0));
        assert!(screen_12_4(&m, [1.0, 1.0, -1.0]).is_none());
    }
}
