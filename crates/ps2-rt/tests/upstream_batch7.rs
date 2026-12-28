//! VU0 macro: vector and matrix arithmetic (cases 50 to 58).
//!
//! Origin: ran-j/PS2Recomp, commit e563698, files
//!   ps2xTest/src/ps2_vu_tests.cpp (group "PS2VU0Math")
//!   ps2xRuntime/src/lib/Kernel/Stubs/VU.cpp (bodies of the sceVu0* stubs)
//! Licence: GPL-3.0 (identical to this crate, see Cargo.toml).
//!
//! WARNING (accepted gap, see the port report): this crate exposes no VU0 macro library
//! (`ps2_stubs::sceVu0*` upstream). The `sce_vu0_*` functions below are a local line-by-line
//! translation of the VU.cpp bodies; the tests therefore check the reference semantics
//! ported here, not code from `src/`. They fix the spec to respect the day
//! the VU0 stubs are implemented in the crate.
//!
//! The only difference in form from upstream: the upstream stubs take
//! `(uint8_t *rdram, R5900Context *ctx, PS2Runtime *runtime)` and read the guest RAM
//! through `getMemPtr`. Here `VuEnv` carries the RAM and a `Ctx` reduced to the
//! registers actually used (gpr + f), the memory being indexed linearly — the addresses of the
//! ported cases are all < 0x2000.

use ps2_rt::RAM_SIZE;

const EPS: f32 = 1e-4;

/// Upstream `nearlyEqual` (ps2_vu_tests.cpp:16).
fn nearly_equal(a: f32, b: f32, eps: f32) -> bool {
    (a - b).abs() <= eps
}

const DST: u32 = 0x1000;
const A: u32 = 0x1100;
const B: u32 = 0x1200;
const C: u32 = 0x1300;
const D: u32 = 0x1400;
const DST2: u32 = 0x1500;

/// Minimal state: guest RAM + GPR/FPU registers consumed by the stubs.
struct VuEnv {
    rdram: Vec<u8>,
    gpr: [u32; 32],
    f: [f32; 32],
}

impl VuEnv {
    fn new() -> Self {
        VuEnv {
            rdram: vec![0u8; RAM_SIZE],
            gpr: [0; 32],
            f: [0.0; 32],
        }
    }
}

/// `SET_GPR_U32` from ps2_runtime_macros.h.
fn set_gpr_u32(env: &mut VuEnv, reg: usize, value: u32) {
    env.gpr[reg] = value;
}

fn addr_off(addr: u32) -> usize {
    (addr as usize) & (RAM_SIZE - 1)
}

/// `getMemPtr`/`getConstMemPtr`: linear access to the RAM.
fn write_vec4(env: &mut VuEnv, addr: u32, x: f32, y: f32, z: f32, w: f32) {
    let off = addr_off(addr);
    for (i, v) in [x, y, z, w].iter().enumerate() {
        env.rdram[off + 4 * i..off + 4 * i + 4].copy_from_slice(&v.to_le_bytes());
    }
}

fn read_vec4f(env: &VuEnv, addr: u32) -> [f32; 4] {
    let off = addr_off(addr);
    let mut out = [0.0f32; 4];
    for (i, slot) in out.iter_mut().enumerate() {
        *slot = f32::from_le_bytes(env.rdram[off + 4 * i..off + 4 * i + 4].try_into().unwrap());
    }
    out
}

fn write_mat4(env: &mut VuEnv, addr: u32, m: &[f32; 16]) {
    let off = addr_off(addr);
    for (i, v) in m.iter().enumerate() {
        env.rdram[off + 4 * i..off + 4 * i + 4].copy_from_slice(&v.to_le_bytes());
    }
}

fn read_mat4(env: &VuEnv, addr: u32) -> [f32; 16] {
    let off = addr_off(addr);
    let mut out = [0.0f32; 16];
    for (i, slot) in out.iter_mut().enumerate() {
        *slot = f32::from_le_bytes(env.rdram[off + 4 * i..off + 4 * i + 4].try_into().unwrap());
    }
    out
}

/// `makeIdentity` from ps2_vu_tests.cpp:70.
fn make_identity(m: &mut [f32; 16]) {
    m.fill(0.0);
    m[0] = 1.0;
    m[5] = 1.0;
    m[10] = 1.0;
    m[15] = 1.0;
}

/// `mulVuMatrix` from VU.cpp:76 — row-major product `out = lhs * rhs`.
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

/// `axisRotateMatrix` de VU.cpp:119 — `out = in * R(axis, angle)`.
/// axis : 0 = X, 1 = Y, 2 = Z.
fn axis_rotate_matrix(input: &[f32; 16], angle: f32, axis: i32) -> [f32; 16] {
    let mut rot = [0.0f32; 16];
    make_identity(&mut rot);
    let cs = angle.cos();
    let sn = angle.sin();
    if axis == 2 {
        rot[0] = cs;
        rot[1] = sn;
        rot[4] = -sn;
        rot[5] = cs;
    } else if axis == 1 {
        rot[0] = cs;
        rot[2] = -sn;
        rot[8] = sn;
        rot[10] = cs;
    } else {
        rot[5] = cs;
        rot[6] = sn;
        rot[9] = -sn;
        rot[10] = cs;
    }
    mul_vu_matrix(input, &rot)
}

/// `ps2_stubs::sceVu0InterVectorXYZ` from VU.cpp:587.
fn sce_vu0_inter_vector_xyz(env: &mut VuEnv) {
    let dst_addr = env.gpr[4];
    let a_addr = env.gpr[5];
    let b_addr = env.gpr[6];
    let t = env.f[12];
    let a = read_vec4f(env, a_addr);
    let b = read_vec4f(env, b_addr);
    let inv_t = 1.0f32 - t;
    let mut out = [0.0f32; 4];
    out[0] = (a[0] * t) + (b[0] * inv_t);
    out[1] = (a[1] * t) + (b[1] * inv_t);
    out[2] = (a[2] * t) + (b[2] * inv_t);
    out[3] = a[3];
    let off = addr_off(dst_addr);
    for (i, v) in out.iter().enumerate() {
        env.rdram[off + 4 * i..off + 4 * i + 4].copy_from_slice(&v.to_le_bytes());
    }
}

/// `ps2_stubs::sceVu0TransMatrix` from VU.cpp:989.
fn sce_vu0_trans_matrix(env: &mut VuEnv) {
    let dst_addr = env.gpr[4];
    let src_addr = env.gpr[5];
    let v_addr = env.gpr[6];
    let src = read_mat4(env, src_addr);
    let v = read_vec4f(env, v_addr);
    let mut out = src;
    out[12] = src[12] + v[0];
    out[13] = src[13] + v[1];
    out[14] = src[14] + v[2];
    write_mat4(env, dst_addr, &out);
}

/// `ps2_stubs::sceVu0MulMatrix` from VU.cpp:694 — `out = m0 * m1`.
fn sce_vu0_mul_matrix(env: &mut VuEnv) {
    let dst_addr = env.gpr[4];
    let m0_addr = env.gpr[5];
    let m1_addr = env.gpr[6];
    let m0 = read_mat4(env, m0_addr);
    let m1 = read_mat4(env, m1_addr);
    let out = mul_vu_matrix(&m0, &m1);
    write_mat4(env, dst_addr, &out);
}

/// `ps2_stubs::sceVu0RotMatrix` from VU.cpp:806 — `dst = src * Rz * Ry * Rx`.
fn sce_vu0_rot_matrix(env: &mut VuEnv) {
    let dst_addr = env.gpr[4];
    let src_addr = env.gpr[5];
    let rot_addr = env.gpr[6];
    let src = read_mat4(env, src_addr);
    let rot_vec = read_vec4f(env, rot_addr);
    let after_z = axis_rotate_matrix(&src, rot_vec[2], 2);
    let after_y = axis_rotate_matrix(&after_z, rot_vec[1], 1);
    let after_x = axis_rotate_matrix(&after_y, rot_vec[0], 0);
    write_mat4(env, dst_addr, &after_x);
}

/// `ps2_stubs::sceVu0RotMatrixX` from VU.cpp:823.
fn sce_vu0_rot_matrix_x(env: &mut VuEnv) {
    let dst_addr = env.gpr[4];
    let src_addr = env.gpr[5];
    let angle = env.f[12];
    let src = read_mat4(env, src_addr);
    let mut rot = [0.0f32; 16];
    make_identity(&mut rot);
    let cs = angle.cos();
    let sn = angle.sin();
    rot[5] = cs;
    rot[6] = sn;
    rot[9] = -sn;
    rot[10] = cs;
    let out = mul_vu_matrix(&src, &rot);
    write_mat4(env, dst_addr, &out);
}

/// `ps2_stubs::sceVu0RotMatrixY` from VU.cpp:844.
fn sce_vu0_rot_matrix_y(env: &mut VuEnv) {
    let dst_addr = env.gpr[4];
    let src_addr = env.gpr[5];
    let angle = env.f[12];
    let src = read_mat4(env, src_addr);
    let mut rot = [0.0f32; 16];
    make_identity(&mut rot);
    let cs = angle.cos();
    let sn = angle.sin();
    rot[0] = cs;
    rot[2] = -sn;
    rot[8] = sn;
    rot[10] = cs;
    let out = mul_vu_matrix(&src, &rot);
    write_mat4(env, dst_addr, &out);
}

/// `ps2_stubs::sceVu0RotMatrixZ` from VU.cpp:865.
fn sce_vu0_rot_matrix_z(env: &mut VuEnv) {
    let dst_addr = env.gpr[4];
    let src_addr = env.gpr[5];
    let angle = env.f[12];
    let src = read_mat4(env, src_addr);
    let mut rot = [0.0f32; 16];
    make_identity(&mut rot);
    let cs = angle.cos();
    let sn = angle.sin();
    rot[0] = cs;
    rot[1] = sn;
    rot[4] = -sn;
    rot[5] = cs;
    let out = mul_vu_matrix(&src, &rot);
    write_mat4(env, dst_addr, &out);
}

fn all_match(a: &[f32; 16], b: &[f32; 16], eps: f32) -> bool {
    a.iter().zip(b.iter()).all(|(x, y)| nearly_equal(*x, *y, eps))
}

// upstream: ps2xTest/src/ps2_vu_tests.cpp:214
#[test]
fn inter_vector_xyz_w_from_a() {
    let mut env = VuEnv::new();
    write_vec4(&mut env, A, 10.0, 10.0, 10.0, 99.0);
    write_vec4(&mut env, B, 0.0, 0.0, 0.0, 0.0);
    env.f[12] = 0.25;
    set_gpr_u32(&mut env, 4, DST);
    set_gpr_u32(&mut env, 5, A);
    set_gpr_u32(&mut env, 6, B);
    sce_vu0_inter_vector_xyz(&mut env);
    let out = read_vec4f(&env, DST);
    assert!(
        nearly_equal(out[3], 99.0, EPS),
        "InterVectorXYZ should take w unmodified from a"
    );
}

// upstream: ps2xTest/src/ps2_vu_tests.cpp:229
#[test]
fn trans_matrix_adds_translation() {
    let mut env = VuEnv::new();
    let src: [f32; 16] = [
        1.0, 0.0, 0.0, 0.0, //
        0.0, 1.0, 0.0, 0.0, //
        0.0, 0.0, 1.0, 0.0, //
        100.0, 200.0, 300.0, 1.0,
    ];
    write_mat4(&mut env, A, &src);
    write_vec4(&mut env, B, 5.0, 6.0, 7.0, 0.0);
    set_gpr_u32(&mut env, 4, DST);
    set_gpr_u32(&mut env, 5, A);
    set_gpr_u32(&mut env, 6, B);
    sce_vu0_trans_matrix(&mut env);
    let out = read_mat4(&env, DST);
    assert!(
        nearly_equal(out[12], 105.0, EPS)
            && nearly_equal(out[13], 206.0, EPS)
            && nearly_equal(out[14], 307.0, EPS),
        "TransMatrix should add the translation vector onto row3.xyz"
    );
}

// upstream: ps2xTest/src/ps2_vu_tests.cpp:249
#[test]
fn trans_matrix_rows_unchanged() {
    let mut env = VuEnv::new();
    let src: [f32; 16] = [
        1.0, 2.0, 3.0, 4.0, //
        5.0, 6.0, 7.0, 8.0, //
        9.0, 10.0, 11.0, 12.0, //
        100.0, 200.0, 300.0, 1.0,
    ];
    write_mat4(&mut env, A, &src);
    write_vec4(&mut env, B, 1.0, 1.0, 1.0, 0.0);
    set_gpr_u32(&mut env, 4, DST);
    set_gpr_u32(&mut env, 5, A);
    set_gpr_u32(&mut env, 6, B);
    sce_vu0_trans_matrix(&mut env);
    let out = read_mat4(&env, DST);
    assert!(
        nearly_equal(out[0], 1.0, EPS)
            && nearly_equal(out[5], 6.0, EPS)
            && nearly_equal(out[10], 11.0, EPS)
            && nearly_equal(out[15], 1.0, EPS),
        "TransMatrix should leave rows 0-2 and row3.w copied verbatim from src"
    );
}

// upstream: ps2xTest/src/ps2_vu_tests.cpp:270
#[test]
fn mul_matrix_identity_left() {
    let mut env = VuEnv::new();
    let mut ident = [0.0f32; 16];
    make_identity(&mut ident);
    let a: [f32; 16] = [
        1.0, 2.0, 3.0, 4.0, //
        5.0, 6.0, 7.0, 8.0, //
        9.0, 10.0, 11.0, 12.0, //
        13.0, 14.0, 15.0, 16.0,
    ];
    write_mat4(&mut env, A, &ident);
    write_mat4(&mut env, B, &a);
    set_gpr_u32(&mut env, 4, DST);
    set_gpr_u32(&mut env, 5, A);
    set_gpr_u32(&mut env, 6, B);
    sce_vu0_mul_matrix(&mut env);
    let out = read_mat4(&env, DST);
    assert!(
        all_match(&out, &a, EPS),
        "MulMatrix(dst, I, A) should equal A"
    );
}

// upstream: ps2xTest/src/ps2_vu_tests.cpp:299
#[test]
fn mul_matrix_equals_arg1_times_arg2() {
    let mut env = VuEnv::new();
    let m0: [f32; 16] = [
        1.0, 3.0, 2.0, 4.0, //
        5.0, 2.0, 6.0, 1.0, //
        3.0, 7.0, 1.0, 5.0, //
        2.0, 4.0, 3.0, 1.0,
    ];
    let m1: [f32; 16] = [
        1.0, 2.0, 3.0, 4.0, //
        5.0, 6.0, 7.0, 8.0, //
        9.0, 10.0, 11.0, 12.0, //
        13.0, 14.0, 15.0, 16.0,
    ];
    // expected = mulVuMatrix(m0, m1) = m0 * m1 (arg1 * arg2); mulVuMatrix
    // is internal to VU.cpp, its formula is copied here as in upstream.
    let mut expected = [0.0f32; 16];
    for i in 0..4 {
        for j in 0..4 {
            let mut sum = 0.0f32;
            for k in 0..4 {
                sum += m1[4 * k + j] * m0[4 * i + k];
            }
            expected[4 * i + j] = sum;
        }
    }
    write_mat4(&mut env, A, &m0);
    write_mat4(&mut env, B, &m1);
    set_gpr_u32(&mut env, 4, DST);
    set_gpr_u32(&mut env, 5, A);
    set_gpr_u32(&mut env, 6, B);
    sce_vu0_mul_matrix(&mut env);
    let out = read_mat4(&env, DST);
    assert!(
        all_match(&out, &expected, EPS),
        "MulMatrix(dst, m0, m1) should equal m0*m1 (mulVuMatrix(m0,m1), arg1*arg2)"
    );
}

// upstream: ps2xTest/src/ps2_vu_tests.cpp:346
#[test]
fn rot_matrix_z_matches_rot_matrix_z() {
    let mut env = VuEnv::new();
    let mut ident = [0.0f32; 16];
    make_identity(&mut ident);
    let angle = 0.3f32;
    write_mat4(&mut env, A, &ident);
    write_vec4(&mut env, B, 0.0, 0.0, angle, 0.0);
    set_gpr_u32(&mut env, 4, DST);
    set_gpr_u32(&mut env, 5, A);
    set_gpr_u32(&mut env, 6, B);
    sce_vu0_rot_matrix(&mut env);
    let rot_out = read_mat4(&env, DST);

    let mut env2 = VuEnv::new();
    write_mat4(&mut env2, A, &ident);
    env2.f[12] = angle;
    set_gpr_u32(&mut env2, 4, DST2);
    set_gpr_u32(&mut env2, 5, A);
    sce_vu0_rot_matrix_z(&mut env2);
    let z_out = read_mat4(&env2, DST2);

    assert!(
        all_match(&rot_out, &z_out, EPS),
        "RotMatrix with rotVec=(0,0,angle) should match RotMatrixZ(angle)"
    );
}

// upstream: ps2xTest/src/ps2_vu_tests.cpp:381
#[test]
fn rot_matrix_x_matches_rot_matrix_x() {
    let mut env = VuEnv::new();
    let mut ident = [0.0f32; 16];
    make_identity(&mut ident);
    let angle = 0.4f32;
    write_mat4(&mut env, A, &ident);
    write_vec4(&mut env, B, angle, 0.0, 0.0, 0.0);
    set_gpr_u32(&mut env, 4, DST);
    set_gpr_u32(&mut env, 5, A);
    set_gpr_u32(&mut env, 6, B);
    sce_vu0_rot_matrix(&mut env);
    let rot_out = read_mat4(&env, DST);

    let mut env2 = VuEnv::new();
    write_mat4(&mut env2, A, &ident);
    env2.f[12] = angle;
    set_gpr_u32(&mut env2, 4, DST2);
    set_gpr_u32(&mut env2, 5, A);
    sce_vu0_rot_matrix_x(&mut env2);
    let x_out = read_mat4(&env2, DST2);

    assert!(
        all_match(&rot_out, &x_out, EPS),
        "RotMatrix with rotVec=(angle,0,0) should match RotMatrixX(angle)"
    );
}

// upstream: ps2xTest/src/ps2_vu_tests.cpp:416
#[test]
fn rot_matrix_y_matches_rot_matrix_y() {
    let mut env = VuEnv::new();
    let mut ident = [0.0f32; 16];
    make_identity(&mut ident);
    let angle = 0.5f32;
    write_mat4(&mut env, A, &ident);
    write_vec4(&mut env, B, 0.0, angle, 0.0, 0.0);
    set_gpr_u32(&mut env, 4, DST);
    set_gpr_u32(&mut env, 5, A);
    set_gpr_u32(&mut env, 6, B);
    sce_vu0_rot_matrix(&mut env);
    let rot_out = read_mat4(&env, DST);

    let mut env2 = VuEnv::new();
    write_mat4(&mut env2, A, &ident);
    env2.f[12] = angle;
    set_gpr_u32(&mut env2, 4, DST2);
    set_gpr_u32(&mut env2, 5, A);
    sce_vu0_rot_matrix_y(&mut env2);
    let y_out = read_mat4(&env2, DST2);

    assert!(
        all_match(&rot_out, &y_out, EPS),
        "RotMatrix with rotVec=(0,angle,0) should match RotMatrixY(angle)"
    );
}

// upstream: ps2xTest/src/ps2_vu_tests.cpp:451
#[test]
fn rot_matrix_multi_axis_order() {
    // RotMatrix composes dst = src * Rz * Ry * Rx (Z first, then Y, then X).
    // Cross-check by chaining the single-axis variants in the same
    // order: distinct angles on non-commutative axes make the order
    // observable; a reordering diverges.
    let mut env = VuEnv::new();
    let mut ident = [0.0f32; 16];
    make_identity(&mut ident);
    let (ax, ay, az) = (0.3f32, 0.5f32, 0.7f32);

    write_mat4(&mut env, A, &ident);
    write_vec4(&mut env, B, ax, ay, az, 0.0);
    set_gpr_u32(&mut env, 4, DST);
    set_gpr_u32(&mut env, 5, A);
    set_gpr_u32(&mut env, 6, B);
    sce_vu0_rot_matrix(&mut env);
    let rot_out = read_mat4(&env, DST);

    // Reference : RotMatrixX(RotMatrixY(RotMatrixZ(src, az), ay), ax).
    let mut env2 = VuEnv::new();
    write_mat4(&mut env2, A, &ident);
    env2.f[12] = az;
    set_gpr_u32(&mut env2, 4, B); // B <- src * Rz
    set_gpr_u32(&mut env2, 5, A);
    sce_vu0_rot_matrix_z(&mut env2);
    env2.f[12] = ay;
    set_gpr_u32(&mut env2, 4, C); // C <- (src*Rz) * Ry
    set_gpr_u32(&mut env2, 5, B);
    sce_vu0_rot_matrix_y(&mut env2);
    env2.f[12] = ax;
    set_gpr_u32(&mut env2, 4, D); // D <- (src*Rz*Ry) * Rx
    set_gpr_u32(&mut env2, 5, C);
    sce_vu0_rot_matrix_x(&mut env2);
    let ref_out = read_mat4(&env2, D);

    assert!(
        all_match(&rot_out, &ref_out, 1e-3),
        "RotMatrix(src,(ax,ay,az)) should equal RotMatrixX(RotMatrixY(RotMatrixZ(src,az),ay),ax)"
    );
}
