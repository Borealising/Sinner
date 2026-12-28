//! Upstream tests #59 to #67: rigid inverse matrix, camera, lights.
//!
//! Origin: ran-j/PS2Recomp, commit e563698 (GPL-3.0)
//!   ps2xTest/src/ps2_vu_tests.cpp (case "PS2VU0Math")
//!   ps2xRuntime/src/lib/Kernel/Stubs/VU.cpp (rigidInverse, mulVuMatrix,
//!       sceVu0InversMatrix / CameraMatrix / NormalLightMatrix /
//!       LightColorMatrix / RotMatrixZ / MulMatrix / ApplyMatrix)
//!
//! This file carries cases #59 to #67 of port_82_tests.txt. They exercise the EE
//! vector computation stubs (VU0 macro), not the VU1 interpreter: the ps2-rt crate
//! exposes no vecmath module, so the stubs are translated here,
//! locally, identically to VU.cpp (same formulas, same row-major convention,
//! translation in row 3, ApplyMatrix = v*M).
//!
//! This file is distributed under GPL-3.0, like the upstream.

// The test names are those of upstream (CamelCase) to stay comparable.
#![allow(non_snake_case)]

const K_EPS: f32 = 1e-4;

// Working addresses, identical to ps2_vu_tests.cpp:21-30.
const K_DST: u32 = 0x1000;
const K_A: u32 = 0x1100;
const K_B: u32 = 0x1200;
const K_C: u32 = 0x1300;
const K_D: u32 = 0x1400;
const K_DST2: u32 = 0x1500;
const K_OUT: u32 = 0x1700;

/// Size of the emulated RDRAM.
///
/// Upstream allocates PS2_RAM_SIZE (32 MiB) per VuEnv; the cases ported here
/// only address 0x0000..0x1910, so we keep an 8 KiB buffer to avoid
/// allocating 32 MiB per test. No case in this file depends on the size.
const RDRAM_SIZE: usize = 0x2000;

fn nearly_equal(a: f32, b: f32, eps: f32) -> bool {
    (a - b).abs() <= eps
}

/// Upstream `VuEnv`, reduced to memory (the stubs are called directly).
struct VuEnv {
    rdram: Vec<u8>,
}

impl VuEnv {
    fn new() -> Self {
        VuEnv {
            rdram: vec![0u8; RDRAM_SIZE],
        }
    }

    // upstream: ps2_vu_tests.cpp:44 — writeVec4.
    fn write_vec4(&mut self, addr: u32, x: f32, y: f32, z: f32, w: f32) {
        let v = [x, y, z, w];
        self.write_f32s(addr, &v);
    }

    // upstream: ps2_vu_tests.cpp:50 — readVec4f.
    fn read_vec4f(&self, addr: u32) -> [f32; 4] {
        let mut out = [0f32; 4];
        for (i, o) in out.iter_mut().enumerate() {
            *o = self.read_f32(addr + 4 * i as u32);
        }
        out
    }

    // upstream: ps2_vu_tests.cpp:60 — writeMat4.
    fn write_mat4(&mut self, addr: u32, m: &[f32; 16]) {
        self.write_f32s(addr, m);
    }

    // upstream: ps2_vu_tests.cpp:65 — readMat4.
    fn read_mat4(&self, addr: u32) -> [f32; 16] {
        let mut out = [0f32; 16];
        for (i, o) in out.iter_mut().enumerate() {
            *o = self.read_f32(addr + 4 * i as u32);
        }
        out
    }

    fn write_f32s(&mut self, addr: u32, values: &[f32]) {
        for (i, v) in values.iter().enumerate() {
            let a = addr as usize + 4 * i;
            self.rdram[a..a + 4].copy_from_slice(&v.to_le_bytes());
        }
    }

    fn read_f32(&self, addr: u32) -> f32 {
        let a = addr as usize;
        f32::from_le_bytes([
            self.rdram[a],
            self.rdram[a + 1],
            self.rdram[a + 2],
            self.rdram[a + 3],
        ])
    }
}

// upstream: ps2_vu_tests.cpp:70 — makeIdentity.
fn make_identity() -> [f32; 16] {
    let mut m = [0f32; 16];
    m[0] = 1.0;
    m[5] = 1.0;
    m[10] = 1.0;
    m[15] = 1.0;
    m
}

// upstream: VU.cpp:76 — mulVuMatrix, row-major product out = lhs * rhs.
fn mul_vu_matrix(lhs: &[f32; 16], rhs: &[f32; 16]) -> [f32; 16] {
    let mut out = [0f32; 16];
    for i in 0..4 {
        for j in 0..4 {
            for k in 0..4 {
                out[4 * i + j] += rhs[4 * k + j] * lhs[4 * i + k];
            }
        }
    }
    out
}

// upstream: VU.cpp:105 — rigidInverse. Upstream row-vector convention
// (translation in row 3, ApplyMatrix computes v*M): transposes the 3x3 block,
// cancels its 4th column, and sets the translation row to -t*R^T.
fn rigid_inverse(input: &[f32; 16]) -> [f32; 16] {
    let mut out = [0f32; 16];
    for row in 0..3 {
        for col in 0..3 {
            out[4 * row + col] = input[4 * col + row];
        }
        out[4 * row + 3] = 0.0;
    }
    let (tx, ty, tz) = (input[12], input[13], input[14]);
    for col in 0..3 {
        out[12 + col] = -((tx * input[4 * col])
            + (ty * input[4 * col + 1])
            + (tz * input[4 * col + 2]));
    }
    out[15] = input[15];
    out
}

// upstream: VU.cpp:606 — sceVu0InversMatrix (a0=dst, a1=src).
fn sce_vu0_invers_matrix(env: &mut VuEnv, dst: u32, src: u32) {
    let input = env.read_mat4(src);
    let out = rigid_inverse(&input);
    env.write_mat4(dst, &out);
}

// upstream: VU.cpp:232 — sceVu0CameraMatrix (a0=dst, a1=eye, a2=fwd, a3=up).
fn sce_vu0_camera_matrix(env: &mut VuEnv, dst: u32, eye_addr: u32, fwd_addr: u32, up_addr: u32) {
    let eye = env.read_vec4f(eye_addr);
    let fwd = env.read_vec4f(fwd_addr);
    let up = env.read_vec4f(up_addr);

    fn cross(l: &[f32; 4], r: &[f32; 4]) -> [f32; 4] {
        [
            (l[1] * r[2]) - (l[2] * r[1]),
            (l[2] * r[0]) - (l[0] * r[2]),
            (l[0] * r[1]) - (l[1] * r[0]),
            0.0,
        ]
    }
    fn normalize(s: &[f32; 4]) -> [f32; 4] {
        let len = ((s[0] * s[0]) + (s[1] * s[1]) + (s[2] * s[2]) + (s[3] * s[3])).sqrt();
        let inv = if len > 1.0e-6 { 1.0 / len } else { 0.0 };
        [s[0] * inv, s[1] * inv, s[2] * inv, s[3] * inv]
    }

    let raw_cross = cross(&up, &fwd);
    let row0 = normalize(&raw_cross);
    let row2 = normalize(&fwd);
    let row1 = cross(&row2, &row0);

    let mut m = [0f32; 16];
    for i in 0..4 {
        m[i] = row0[i];
        m[4 + i] = row1[i];
        m[8 + i] = row2[i];
    }
    m[12] = eye[0];
    m[13] = eye[1];
    m[14] = eye[2];
    m[15] = 1.0;

    let out = rigid_inverse(&m);
    env.write_mat4(dst, &out);
}

// upstream: VU.cpp:749 — sceVu0NormalLightMatrix: rows = normalize(-light),
// then transposition (the directions occupy the columns).
fn sce_vu0_normal_light_matrix(env: &mut VuEnv, dst: u32, l0_addr: u32, l1_addr: u32, l2_addr: u32) {
    let l0 = env.read_vec4f(l0_addr);
    let l1 = env.read_vec4f(l1_addr);
    let l2 = env.read_vec4f(l2_addr);

    fn neg_normalize(s: &[f32; 4]) -> [f32; 4] {
        let len = ((s[0] * s[0]) + (s[1] * s[1]) + (s[2] * s[2]) + (s[3] * s[3])).sqrt();
        let inv = if len > 1.0e-6 { 1.0 / len } else { 0.0 };
        [-s[0] * inv, -s[1] * inv, -s[2] * inv, -s[3] * inv]
    }

    let r0 = neg_normalize(&l0);
    let r1 = neg_normalize(&l1);
    let r2 = neg_normalize(&l2);
    let mut m = [0f32; 16];
    for i in 0..4 {
        m[i] = r0[i];
        m[4 + i] = r1[i];
        m[8 + i] = r2[i];
        m[12 + i] = 0.0;
    }
    m[15] = 1.0;

    let mut out = [0f32; 16];
    for row in 0..4 {
        for col in 0..4 {
            out[4 * row + col] = m[4 * col + row];
        }
    }
    env.write_mat4(dst, &out);
}

// upstream: VU.cpp:670 — sceVu0LightColorMatrix: 4 colour vectors copied
// as they are into the 4 rows.
fn sce_vu0_light_color_matrix(
    env: &mut VuEnv,
    dst: u32,
    c0_addr: u32,
    c1_addr: u32,
    c2_addr: u32,
    c3_addr: u32,
) {
    let c0 = env.read_vec4f(c0_addr);
    let c1 = env.read_vec4f(c1_addr);
    let c2 = env.read_vec4f(c2_addr);
    let c3 = env.read_vec4f(c3_addr);
    let mut out = [0f32; 16];
    for i in 0..4 {
        out[i] = c0[i];
        out[4 + i] = c1[i];
        out[8 + i] = c2[i];
        out[12 + i] = c3[i];
    }
    env.write_mat4(dst, &out);
}

// upstream: VU.cpp:694 — sceVu0MulMatrix: out = m0 * m1 (first operand on the
// left).
fn sce_vu0_mul_matrix(env: &mut VuEnv, dst: u32, m0_addr: u32, m1_addr: u32) {
    let m0 = env.read_mat4(m0_addr);
    let m1 = env.read_mat4(m1_addr);
    let out = mul_vu_matrix(&m0, &m1);
    env.write_mat4(dst, &out);
}

// upstream: VU.cpp:865 — sceVu0RotMatrixZ (angle in f12).
fn sce_vu0_rot_matrix_z(env: &mut VuEnv, dst: u32, src: u32, angle: f32) {
    let src_m = env.read_mat4(src);
    let mut rot = make_identity();
    let cs = angle.cos();
    let sn = angle.sin();
    rot[0] = cs;
    rot[1] = sn;
    rot[4] = -sn;
    rot[5] = cs;
    let out = mul_vu_matrix(&src_m, &rot);
    env.write_mat4(dst, &out);
}

// upstream: VU.cpp:211 — sceVu0ApplyMatrix: out = src * matrix.
fn sce_vu0_apply_matrix(env: &mut VuEnv, dst: u32, matrix_addr: u32, src_addr: u32) {
    let m = env.read_mat4(matrix_addr);
    let s = env.read_vec4f(src_addr);
    let mut out = [0f32; 4];
    for j in 0..4 {
        out[j] = (m[j] * s[0]) + (m[4 + j] * s[1]) + (m[8 + j] * s[2]) + (m[12 + j] * s[3]);
    }
    env.write_f32s(dst, &out);
}

#[test]
// upstream: ps2xTest/src/ps2_vu_tests.cpp:501
fn InversMatrix_transposes_rotation() {
    let mut env = VuEnv::new();
    let input: [f32; 16] = [
        1.0, 2.0, 3.0, 0.0, //
        4.0, 5.0, 6.0, 0.0, //
        7.0, 8.0, 9.0, 0.0, //
        100.0, 200.0, 300.0, 1.0,
    ];
    env.write_mat4(K_A, &input);
    sce_vu0_invers_matrix(&mut env, K_DST, K_A);
    let out = env.read_mat4(K_DST);
    assert!(
        nearly_equal(out[1], 4.0, K_EPS),
        "InversMatrix should transpose the 3x3 rotation block"
    );
}

#[test]
// upstream: ps2xTest/src/ps2_vu_tests.cpp:518
fn InversMatrix_negRt_translation() {
    let mut env = VuEnv::new();
    let input: [f32; 16] = [
        1.0, 2.0, 3.0, 0.0, //
        4.0, 5.0, 6.0, 0.0, //
        7.0, 8.0, 9.0, 0.0, //
        100.0, 200.0, 300.0, 1.0,
    ];
    env.write_mat4(K_A, &input);
    sce_vu0_invers_matrix(&mut env, K_DST, K_A);
    let out = env.read_mat4(K_DST);
    // Corrected rigid inverse: -t*R^T (t projected on the ROWS of R).
    // t=(100,200,300), rows of R (1,2,3)/(4,5,6)/(7,8,9):
    // out[12]=-(100+400+900)=-1400, out[13]=-(400+1000+1800)=-3200,
    // out[14]=-(700+1600+2700)=-5000.
    assert!(
        nearly_equal(out[12], -1400.0, K_EPS)
            && nearly_equal(out[13], -3200.0, K_EPS)
            && nearly_equal(out[14], -5000.0, K_EPS),
        "InversMatrix translation row should be -t*R^T (t dotted with rotation rows)"
    );
}

#[test]
// upstream: ps2xTest/src/ps2_vu_tests.cpp:541
fn InversMatrix_roundtrip_identity() {
    let mut env = VuEnv::new();
    let ident = make_identity();
    env.write_mat4(K_A, &ident);
    sce_vu0_rot_matrix_z(&mut env, K_DST, K_A, 0.5);
    let rot = env.read_mat4(K_DST);

    env.write_mat4(K_B, &rot);
    sce_vu0_invers_matrix(&mut env, K_DST2, K_B);
    let inv = env.read_mat4(K_DST2);

    env.write_mat4(K_C, &inv);
    env.write_mat4(K_D, &rot);
    sce_vu0_mul_matrix(&mut env, K_OUT, K_C, K_D);
    let product = env.read_mat4(K_OUT);

    let ident2 = make_identity();
    let mut all_match = true;
    for i in 0..16 {
        if !nearly_equal(product[i], ident2[i], 1e-3) {
            all_match = false;
        }
    }
    assert!(
        all_match,
        "R * InversMatrix(R) should be the identity for a pure rotation"
    );
}

#[test]
// upstream: ps2xTest/src/ps2_vu_tests.cpp:583
fn InversMatrix_roundtrip_rigid() {
    // M = rotation (Z of 0.5) with a NON-ZERO translation row. Its
    // rigid inverse must satisfy M * InversMatrix(M) == I, which exercises the
    // translation term (the pure-rotation roundtrip leaves it at zero).
    let mut env = VuEnv::new();
    let ident = make_identity();
    env.write_mat4(K_A, &ident);
    sce_vu0_rot_matrix_z(&mut env, K_DST, K_A, 0.5);
    let mut m = env.read_mat4(K_DST);
    m[12] = 3.0;
    m[13] = 7.0;
    m[14] = -2.0; // non-zero translation
    env.write_mat4(K_B, &m);

    sce_vu0_invers_matrix(&mut env, K_DST2, K_B);
    let inv = env.read_mat4(K_DST2);

    env.write_mat4(K_C, &m);
    env.write_mat4(K_D, &inv);
    sce_vu0_mul_matrix(&mut env, K_OUT, K_C, K_D);
    let product = env.read_mat4(K_OUT);

    let ident2 = make_identity();
    let mut all_match = true;
    for i in 0..16 {
        if !nearly_equal(product[i], ident2[i], 1e-3) {
            all_match = false;
        }
    }
    assert!(
        all_match,
        "M * InversMatrix(M) should be identity for a rotation+translation"
    );
}

#[test]
// upstream: ps2xTest/src/ps2_vu_tests.cpp:631
fn CameraMatrix_orthonormal_basis() {
    let mut env = VuEnv::new();
    env.write_vec4(K_A, 0.0, 0.0, 0.0, 1.0); // eye
    env.write_vec4(K_B, 0.0, 0.0, 1.0, 0.0); // fwd
    env.write_vec4(K_C, 0.0, 1.0, 0.0, 0.0); // up
    sce_vu0_camera_matrix(&mut env, K_DST, K_A, K_B, K_C);
    let out = env.read_mat4(K_DST);

    let ident = make_identity();
    let mut all_match = true;
    for i in 0..16 {
        if !nearly_equal(out[i], ident[i], 1e-3) {
            all_match = false;
        }
    }
    assert!(
        all_match,
        "CameraMatrix at the origin with a standard basis should be the identity"
    );
}

#[test]
// upstream: ps2xTest/src/ps2_vu_tests.cpp:657
fn CameraMatrix_nonorigin_eye_maps_to_origin() {
    // The world->view matrix must send the eye point to the origin of the
    // view space. A diagonal fwd gives a NON-symmetric rotation (45 deg on Y),
    // so the formula of the translation row is really exercised.
    let mut env = VuEnv::new();
    env.write_vec4(K_A, 10.0, 20.0, 30.0, 1.0); // eye (w=1)
    env.write_vec4(K_B, 1.0, 0.0, 1.0, 0.0); // fwd (diagonal)
    env.write_vec4(K_C, 0.0, 1.0, 0.0, 0.0); // up
    sce_vu0_camera_matrix(&mut env, K_DST, K_A, K_B, K_C);

    // ApplyMatrix(dst, matrix, src) computes src*matrix; eye*view xyz ~ 0.
    sce_vu0_apply_matrix(&mut env, K_OUT, K_DST, K_A);
    let mapped = env.read_vec4f(K_OUT);
    assert!(
        nearly_equal(mapped[0], 0.0, 1e-3)
            && nearly_equal(mapped[1], 0.0, 1e-3)
            && nearly_equal(mapped[2], 0.0, 1e-3),
        "CameraMatrix should map the eye point to the view-space origin"
    );
}

#[test]
// upstream: ps2xTest/src/ps2_vu_tests.cpp:685
fn NormalLightMatrix_neg_normalized() {
    let mut env = VuEnv::new();
    env.write_vec4(K_A, 1.0, 0.0, 0.0, 0.0);
    env.write_vec4(K_B, 0.0, 1.0, 0.0, 0.0);
    env.write_vec4(K_C, 0.0, 0.0, 1.0, 0.0);
    sce_vu0_normal_light_matrix(&mut env, K_DST, K_A, K_B, K_C);
    let out = env.read_mat4(K_DST);
    assert!(
        nearly_equal(out[0], -1.0, K_EPS),
        "NormalLightMatrix rows should be normalize(-light)"
    );
}

#[test]
// upstream: ps2xTest/src/ps2_vu_tests.cpp:701
fn NormalLightMatrix_transposed() {
    // The magnitudes (not the signs) distinguish rows 6/9 here, so this test
    // stays independent of the sign convention of
    // NormalLightMatrix_neg_normalized: the direction of l1 has a z component
    // of magnitude 0.8, that of l2 a y component of magnitude 1.0. Only
    // a true row<->column transposition swaps out[6] and out[9].
    let mut env = VuEnv::new();
    env.write_vec4(K_A, 1.0, 0.0, 0.0, 0.0);
    env.write_vec4(K_B, 0.0, 3.0, 4.0, 0.0);
    env.write_vec4(K_C, 0.0, -1.0, 0.0, 0.0);
    sce_vu0_normal_light_matrix(&mut env, K_DST, K_A, K_B, K_C);
    let out = env.read_mat4(K_DST);
    assert!(
        nearly_equal(out[6].abs(), 1.0, K_EPS) && nearly_equal(out[9].abs(), 0.8, K_EPS),
        "NormalLightMatrix should transpose the light-direction rows into columns"
    );
}

#[test]
// upstream: ps2xTest/src/ps2_vu_tests.cpp:723
fn LightColorMatrix_verbatim_rows() {
    let mut env = VuEnv::new();
    env.write_vec4(K_A, 1.0, 2.0, 3.0, 4.0);
    env.write_vec4(K_B, 5.0, 6.0, 7.0, 8.0);
    env.write_vec4(K_C, 9.0, 10.0, 11.0, 12.0);
    env.write_vec4(K_D, 13.0, 14.0, 15.0, 16.0);
    sce_vu0_light_color_matrix(&mut env, K_DST, K_A, K_B, K_C, K_D);
    let out = env.read_mat4(K_DST);
    assert!(
        nearly_equal(out[4], 5.0, K_EPS)
            && nearly_equal(out[8], 9.0, K_EPS)
            && nearly_equal(out[12], 13.0, K_EPS),
        "LightColorMatrix should copy the 4 color vectors verbatim into the 4 rows"
    );
}
