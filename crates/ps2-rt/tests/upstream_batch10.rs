//! VU0 macro-mode stubs: clip guard-band, ViewScreenMatrix, DropShadowMatrix.
//!
//! Origin: ran-j/PS2Recomp, commit e563698 (GPL-3.0)
//!   ps2xTest/src/ps2_vu_tests.cpp:894-1043 (cases #77 to #84)
//!   ps2xRuntime/src/lib/Kernel/Stubs/VU.cpp
//!       173-186   (kScreenClipGuard, screenClipCode)
//!       302-333   (sceVu0ClipAll)
//!       347-367   (sceVu0ClipScreen3)
//!       444-503   (sceVu0DropShadowMatrix)
//!       1050-1102 (sceVu0ViewScreenMatrix)
//! Licence: GPL-3.0 (identical to this crate, see Cargo.toml).
//!
//! These upstream cases do not exercise the VU1 microcode: they test the layer of
//! *macro-mode* `sceVu0*` stubs, called by the EE with arguments in the
//! GPRs (a0..a3) and the float registers f12..f19 (+ 0(sp) for the 9th float).
//! This layer does not yet exist in ps2-rt: the port therefore faithfully follows
//! the reference algorithm on top of a 32 MB buffer and a minimal
//! EE register bank.
//!
//! Accepted consequence: these tests freeze the expected semantics (asymmetric guard-band,
//! homogeneous factor `tw`, matrix formulas), but they
//! do not run `vu1p` and will therefore not detect a regression of
//! the interpreter. They will become regression tests the day the
//! `sceVu0*` layer is ported.

/// Size of the PS2 RDRAM (`PS2_RAM_SIZE` upstream).
const RAM_SIZE: usize = 32 * 1024 * 1024;

/// Upstream tolerances: kEps for the vectors, 1e-2 for the view matrix.
const K_EPS: f32 = 1e-4;

// Working addresses, identical to upstream (ps2_vu_tests.cpp:21-30).
const K_DST: u32 = 0x1000;
const K_A: u32 = 0x1100;
const K_B: u32 = 0x1200;
const K_C: u32 = 0x1300;
const K_ARR: u32 = 0x1600;
const K_SP: u32 = 0x1900;

/// Minimal environment: RDRAM + EE register bank (32-bit GPRs, f32).
struct VuEnv {
    rdram: Vec<u8>,
    gpr: [u32; 32],
    f: [f32; 32],
}

impl VuEnv {
    fn new() -> Self {
        Self {
            rdram: vec![0u8; RAM_SIZE],
            gpr: [0; 32],
            f: [0.0; 32],
        }
    }

    /// `SET_GPR_U32` upstream.
    fn set_gpr_u32(&mut self, reg: usize, value: u32) {
        self.gpr[reg] = value;
    }

    /// `getRegU32` upstream.
    fn gpr_u32(&self, reg: usize) -> u32 {
        self.gpr[reg]
    }
}

fn nearly_equal(a: f32, b: f32) -> bool {
    (a - b).abs() <= K_EPS
}

fn write_f32(env: &mut VuEnv, addr: u32, value: f32) {
    let a = addr as usize;
    env.rdram[a..a + 4].copy_from_slice(&value.to_le_bytes());
}

fn read_f32(env: &VuEnv, addr: u32) -> f32 {
    let a = addr as usize;
    f32::from_le_bytes([
        env.rdram[a],
        env.rdram[a + 1],
        env.rdram[a + 2],
        env.rdram[a + 3],
    ])
}

fn write_vec4(env: &mut VuEnv, addr: u32, v: [f32; 4]) {
    let a = addr as usize;
    for (i, lane) in v.iter().enumerate() {
        env.rdram[a + i * 4..a + i * 4 + 4].copy_from_slice(&lane.to_le_bytes());
    }
}

fn read_vec4f(env: &VuEnv, addr: u32) -> [f32; 4] {
    let mut out = [0.0f32; 4];
    let a = addr as usize;
    for (i, lane) in out.iter_mut().enumerate() {
        let o = a + i * 4;
        *lane = f32::from_le_bytes([
            env.rdram[o],
            env.rdram[o + 1],
            env.rdram[o + 2],
            env.rdram[o + 3],
        ]);
    }
    out
}

fn write_mat4(env: &mut VuEnv, addr: u32, m: [f32; 16]) {
    let a = addr as usize;
    for (i, v) in m.iter().enumerate() {
        env.rdram[a + i * 4..a + i * 4 + 4].copy_from_slice(&v.to_le_bytes());
    }
}

fn read_mat4(env: &VuEnv, addr: u32) -> [f32; 16] {
    let mut out = [0.0f32; 16];
    let a = addr as usize;
    for (i, v) in out.iter_mut().enumerate() {
        let o = a + i * 4;
        *v = f32::from_le_bytes([
            env.rdram[o],
            env.rdram[o + 1],
            env.rdram[o + 2],
            env.rdram[o + 3],
        ]);
    }
    out
}

fn make_identity() -> [f32; 16] {
    let mut m = [0.0f32; 16];
    m[0] = 1.0;
    m[5] = 1.0;
    m[10] = 1.0;
    m[15] = 1.0;
    m
}

/// Row-major product upstream: out = lhs * rhs (lhs the left factor).
///
/// upstream: ps2xRuntime/src/lib/Kernel/Stubs/VU.cpp:76-89
fn mul_vu_matrix(lhs: &[f32; 16], rhs: &[f32; 16]) -> [f32; 16] {
    let mut out = [0.0f32; 16];
    for i in 0..4 {
        for j in 0..4 {
            for k in 0..4 {
                out[4 * i + j] += rhs[4 * k + j] * lhs[4 * i + k];
            }
        }
    }
    out
}

/// Guard-band proxy of the CLIP flags: non-zero => vertex off screen.
/// The per-plane layout of the hardware is NOT reproduced (upstream accepts this).
///
/// upstream: ps2xRuntime/src/lib/Kernel/Stubs/VU.cpp:173-186
const K_SCREEN_CLIP_GUARD: f32 = 4096.0;

fn screen_clip_code(v: &[f32; 4]) -> i32 {
    let mut code = 0;
    if v[0] > K_SCREEN_CLIP_GUARD {
        code |= 0x1;
    }
    if v[0] < -K_SCREEN_CLIP_GUARD {
        code |= 0x2;
    }
    if v[1] > K_SCREEN_CLIP_GUARD {
        code |= 0x4;
    }
    if v[1] < -K_SCREEN_CLIP_GUARD {
        code |= 0x8;
    }
    code
}

/// upstream: ps2xRuntime/src/lib/Kernel/Stubs/VU.cpp:347-367
fn sce_vu0_clip_screen3(env: &mut VuEnv) {
    let v0_addr = env.gpr[4];
    let v1_addr = env.gpr[5];
    let v2_addr = env.gpr[6];
    let mut code = 0;
    code |= screen_clip_code(&read_vec4f(env, v0_addr));
    code |= screen_clip_code(&read_vec4f(env, v1_addr));
    code |= screen_clip_code(&read_vec4f(env, v2_addr));
    env.gpr[2] = code as u32;
}

/// upstream: ps2xRuntime/src/lib/Kernel/Stubs/VU.cpp:302-333
fn sce_vu0_clip_all(env: &mut VuEnv) {
    let lo_addr = env.gpr[4];
    let hi_addr = env.gpr[5];
    let mat_addr = env.gpr[6];
    let mut v_addr = env.gpr[7];
    let count = env.gpr[8] as i32;

    let lo = read_vec4f(env, lo_addr);
    let hi = read_vec4f(env, hi_addr);
    let m = read_mat4(env, mat_addr);

    let mut result = 1i32;
    for _ in 0..count {
        let v = read_vec4f(env, v_addr);
        let tx = (m[0] * v[0]) + (m[4] * v[1]) + (m[8] * v[2]) + (m[12] * v[3]);
        let ty = (m[1] * v[0]) + (m[5] * v[1]) + (m[9] * v[2]) + (m[13] * v[3]);
        let tw = (m[3] * v[0]) + (m[7] * v[1]) + (m[11] * v[2]) + (m[15] * v[3]);
        let outside_x = (tx < lo[0] * tw) || (tx > hi[0] * tw);
        let outside_y = (ty < lo[1] * tw) || (ty > hi[1] * tw);
        if !outside_x && !outside_y {
            result = 0;
            break;
        }
        v_addr = v_addr.wrapping_add(16);
    }
    env.gpr[2] = result as u32;
}

/// upstream: ps2xRuntime/src/lib/Kernel/Stubs/VU.cpp:1050-1102
///
/// Off-line call convention of libvu0 (n32/EABI): eight floats in
/// f12..f19 (p0..p7) then the ninth (p8) is passed on the stack at 0(sp), hence the
/// reading via `vi[29]`.
fn sce_vu0_view_screen_matrix(env: &mut VuEnv) {
    let dst_addr = env.gpr[4];
    let p = [
        env.f[12], env.f[13], env.f[14], env.f[15], env.f[16], env.f[17], env.f[18], env.f[19],
    ];
    let p8 = read_f32(env, env.gpr[29]);

    let denom = p8 - p[7];
    let (z_scale, z_offset) = if denom != 0.0 {
        (
            (p8 * p[7] * (p[6] - p[5])) / denom,
            ((p[5] * p8) - (p[6] * p[7])) / denom,
        )
    } else {
        (0.0, 0.0)
    };

    let mut scale = make_identity();
    scale[0] = p[0];
    scale[5] = p[0];
    scale[10] = 0.0;
    scale[11] = 1.0;
    scale[14] = 1.0;
    scale[15] = 0.0;

    let mut proj = make_identity();
    proj[0] = p[1];
    proj[5] = p[2];
    proj[10] = z_scale;
    proj[12] = p[3];
    proj[13] = p[4];
    proj[14] = z_offset;

    let out = mul_vu_matrix(&scale, &proj);
    write_mat4(env, dst_addr, out);
    env.gpr[2] = 0;
}

/// upstream: ps2xRuntime/src/lib/Kernel/Stubs/VU.cpp:444-503
fn sce_vu0_drop_shadow_matrix(env: &mut VuEnv) {
    let dst_addr = env.gpr[4];
    let n_addr = env.gpr[5];
    let mode = env.gpr[6];
    let lx = env.f[12];
    let ly = env.f[13];
    let lz = env.f[14];

    let n = read_vec4f(env, n_addr);
    let (nx, ny, nz) = (n[0], n[1], n[2]);
    let d = (lx * nx) + (ly * ny) + (lz * nz);

    let mut out = [0.0f32; 16];
    if mode != 0 {
        let k = 1.0 - d;
        out[0] = (lx * nx) + k;
        out[1] = lx * ny;
        out[2] = lx * nz;
        out[3] = lx;
        out[4] = ly * nx;
        out[5] = (ly * ny) + k;
        out[6] = ly * nz;
        out[7] = ly;
        out[8] = lz * nx;
        out[9] = lz * ny;
        out[10] = (lz * nz) + k;
        out[11] = lz;
        out[12] = -nx;
        out[13] = -ny;
        out[14] = -nz;
        out[15] = -d;
    } else {
        let k = if d != 0.0 { -1.0 / d } else { 0.0 };
        out[0] = k * ((lx * nx) - d);
        out[1] = k * (lx * ny);
        out[2] = k * (lx * nz);
        out[3] = 0.0;
        out[4] = k * (ly * nx);
        out[5] = k * ((ly * ny) - d);
        out[6] = k * (ly * nz);
        out[7] = 0.0;
        out[8] = k * (lz * nx);
        out[9] = k * (lz * ny);
        out[10] = k * ((lz * nz) - d);
        out[11] = 0.0;
        out[12] = k * -nx;
        out[13] = k * -ny;
        out[14] = k * -nz;
        out[15] = 1.0;
    }
    write_mat4(env, dst_addr, out);
    env.gpr[2] = 0;
}

// ---------------------------------------------------------------------------
// #77
// ---------------------------------------------------------------------------

#[test]
fn clipscreen3_ors_three() {
    // upstream: ps2xTest/src/ps2_vu_tests.cpp:894
    // The two off-screen vertices trigger the y clauses (not x), so as
    // not to overlap the x mutation of ClipScreen_offscreen_nonzero.
    let mut env = VuEnv::new();
    write_vec4(&mut env, K_A, [0.0, 5000.0, 0.0, 0.0]);
    write_vec4(&mut env, K_B, [0.0, 0.0, 0.0, 0.0]);
    write_vec4(&mut env, K_C, [0.0, -5000.0, 0.0, 0.0]);
    env.set_gpr_u32(4, K_A);
    env.set_gpr_u32(5, K_B);
    env.set_gpr_u32(6, K_C);
    sce_vu0_clip_screen3(&mut env);
    assert_eq!(
        env.gpr_u32(2),
        0xC,
        "ClipScreen3 should OR the guard-band codes across all 3 vertices"
    );
}

// ---------------------------------------------------------------------------
// #78
// ---------------------------------------------------------------------------

#[test]
fn clipall_all_out_returns_1() {
    // upstream: ps2xTest/src/ps2_vu_tests.cpp:909
    let mut env = VuEnv::new();
    let ident = make_identity();
    write_vec4(&mut env, K_A, [-1.0, -1.0, 0.0, 0.0]); // lo
    write_vec4(&mut env, K_B, [1.0, 1.0, 0.0, 0.0]); // hi
    write_mat4(&mut env, K_C, ident);
    write_vec4(&mut env, K_ARR, [5.0, 5.0, 0.0, 1.0]);
    write_vec4(&mut env, K_ARR + 16, [-5.0, -5.0, 0.0, 1.0]);
    env.set_gpr_u32(4, K_A);
    env.set_gpr_u32(5, K_B);
    env.set_gpr_u32(6, K_C);
    env.set_gpr_u32(7, K_ARR);
    env.set_gpr_u32(8, 2);
    sce_vu0_clip_all(&mut env);
    assert_eq!(
        env.gpr_u32(2) as i32,
        1,
        "ClipAll should return 1 (cull) when every vertex is outside"
    );
}

// ---------------------------------------------------------------------------
// #79
// ---------------------------------------------------------------------------

#[test]
fn clipall_one_in_returns_0() {
    // upstream: ps2xTest/src/ps2_vu_tests.cpp:928
    let mut env = VuEnv::new();
    let ident = make_identity();
    write_vec4(&mut env, K_A, [-1.0, -1.0, 0.0, 0.0]); // lo
    write_vec4(&mut env, K_B, [1.0, 1.0, 0.0, 0.0]); // hi
    write_mat4(&mut env, K_C, ident);
    write_vec4(&mut env, K_ARR, [5.0, 5.0, 0.0, 1.0]);
    write_vec4(&mut env, K_ARR + 16, [0.0, 0.0, 0.0, 1.0]);
    env.set_gpr_u32(4, K_A);
    env.set_gpr_u32(5, K_B);
    env.set_gpr_u32(6, K_C);
    env.set_gpr_u32(7, K_ARR);
    env.set_gpr_u32(8, 2);
    sce_vu0_clip_all(&mut env);
    assert_eq!(
        env.gpr_u32(2) as i32,
        0,
        "ClipAll should return 0 as soon as one vertex is inside"
    );
}

// ---------------------------------------------------------------------------
// #80
// ---------------------------------------------------------------------------

#[test]
fn clipall_w_scaling_homogeneous() {
    // upstream: ps2xTest/src/ps2_vu_tests.cpp:947
    //
    // Vertex x=2 is OUTSIDE the raw band [-1,1] but INSIDE the
    // homogeneous band [-w,w] = [-4,4] once scaled by w=4. With the
    // factor `tw` it is judged inside -> ClipAll returns 0; without it, outside
    // -> ClipAll would return 1.
    let mut env = VuEnv::new();
    let ident = make_identity();
    write_vec4(&mut env, K_A, [-1.0, -1.0, 0.0, 0.0]); // lo
    write_vec4(&mut env, K_B, [1.0, 1.0, 0.0, 0.0]); // hi
    write_mat4(&mut env, K_C, ident);
    write_vec4(&mut env, K_ARR, [2.0, 0.0, 0.0, 4.0]);
    env.set_gpr_u32(4, K_A);
    env.set_gpr_u32(5, K_B);
    env.set_gpr_u32(6, K_C);
    env.set_gpr_u32(7, K_ARR);
    env.set_gpr_u32(8, 1);
    sce_vu0_clip_all(&mut env);
    assert_eq!(
        env.gpr_u32(2) as i32,
        0,
        "ClipAll must scale the lo/hi bounds by the vertex w (homogeneous guard planes)"
    );
}

// ---------------------------------------------------------------------------
// #81
// ---------------------------------------------------------------------------

#[test]
fn viewscreenmatrix_zscale() {
    // upstream: ps2xTest/src/ps2_vu_tests.cpp:970
    let mut env = VuEnv::new();
    env.f[12] = 1.0; // p0
    env.f[13] = 1.0; // p1
    env.f[14] = 1.0; // p2
    env.f[15] = 0.0; // p3
    env.f[16] = 0.0; // p4
    env.f[17] = 1.0; // p5
    env.f[18] = 2.0; // p6
    env.f[19] = 100.0; // p7
    write_f32(&mut env, K_SP, 200.0); // p8
    env.set_gpr_u32(4, K_DST);
    env.set_gpr_u32(29, K_SP);
    sce_vu0_view_screen_matrix(&mut env);
    let out = read_mat4(&env, K_DST);
    assert!(
        (out[14] - 200.0).abs() <= 1e-2,
        "ViewScreenMatrix zScale should follow the documented formula"
    );
}

// ---------------------------------------------------------------------------
// #82
// ---------------------------------------------------------------------------

#[test]
fn viewscreenmatrix_denom_zero() {
    // upstream: ps2xTest/src/ps2_vu_tests.cpp:991
    let mut env = VuEnv::new();
    env.f[12] = 1.0;
    env.f[13] = 1.0;
    env.f[14] = 1.0;
    env.f[15] = 0.0;
    env.f[16] = 0.0;
    env.f[17] = 1.0;
    env.f[18] = 2.0;
    env.f[19] = 50.0; // p7 == p8 -> denom == 0
    write_f32(&mut env, K_SP, 50.0); // p8
    env.set_gpr_u32(4, K_DST);
    env.set_gpr_u32(29, K_SP);
    sce_vu0_view_screen_matrix(&mut env);
    let out = read_mat4(&env, K_DST);
    assert!(
        nearly_equal(out[14], 0.0) && nearly_equal(out[10] /* unused line */, 0.0),
        "ViewScreenMatrix should guard the near/far denominator against divide-by-zero"
    );
}

// ---------------------------------------------------------------------------
// #83
// ---------------------------------------------------------------------------

#[test]
fn dropshadow_directional_mode() {
    // upstream: ps2xTest/src/ps2_vu_tests.cpp:1013
    let mut env = VuEnv::new();
    write_vec4(&mut env, K_A, [0.0, 1.0, 0.0, 0.0]); // n
    env.f[12] = 1.0; // lx
    env.f[13] = 0.0; // ly
    env.f[14] = 0.0; // lz
    env.set_gpr_u32(4, K_DST);
    env.set_gpr_u32(5, K_A);
    env.set_gpr_u32(6, 1); // mode != 0
    sce_vu0_drop_shadow_matrix(&mut env);
    let out = read_mat4(&env, K_DST);
    assert!(
        nearly_equal(out[0], 1.0),
        "DropShadowMatrix directional mode should include the diagonal (1-d) term"
    );
}

// ---------------------------------------------------------------------------
// #84
// ---------------------------------------------------------------------------

#[test]
fn dropshadow_point_mode() {
    // upstream: ps2xTest/src/ps2_vu_tests.cpp:1029
    let mut env = VuEnv::new();
    write_vec4(&mut env, K_A, [1.0, 0.0, 0.0, 0.0]); // n
    env.f[12] = 1.0; // lx
    env.f[13] = 0.0; // ly
    env.f[14] = 0.0; // lz
    env.set_gpr_u32(4, K_DST);
    env.set_gpr_u32(5, K_A);
    env.set_gpr_u32(6, 0); // mode == 0
    sce_vu0_drop_shadow_matrix(&mut env);
    let out = read_mat4(&env, K_DST);
    assert!(
        nearly_equal(out[0], 0.0),
        "DropShadowMatrix point mode should subtract d before scaling by k"
    );
}
