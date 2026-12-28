//! VU: COP2 macro helpers (`sceVu0*`) ported from upstream (cases #68 to #76).
//!
//! Origin: ran-j/PS2Recomp, commit e563698 (GPL-3.0)
//!   ps2xTest/src/ps2_vu_tests.cpp
//!       RotTransPers_apply_persp_ftoi4 :742
//!       RotTransPers_ftoi0_z_when_flag0 :760
//!       RotTransPers_persp_wzero_zero :778
//!       RotTransPers_nonidentity_matrix_apply :796
//!       RotTransPersN_iterates :829
//!       ecossin_cos_sin :850
//!       ClipScreen_inside_zero :864
//!       ClipScreen_offscreen_nonzero :873
//!       ClipScreen_negx_nonzero :882
//!   ps2xRuntime/src/lib/Kernel/Stubs/VU.cpp (rotTransPersOne :154,
//!       screenClipCode :174, sceVu0RotTransPers :886,
//!       sceVu0RotTransPersN :902, sceVu0ecossin :505,
//!       sceVu0ClipScreen :335)
//! Licence: GPL-3.0 (identical to this crate, see Cargo.toml).
//!
//! Port: these cases do not exercise the VU1 interpreter but the COP2 macro
//! `sceVu0*` stubs (VU0 on the CPU side), which this crate does not port yet. The helpers
//! are therefore translated **locally and identically**: same memory layout
//! (32 MiB of RDRAM, physical addresses), same context reading (`gpr[4..8]`
//! as arguments, `f[12]` as float scalar, `gpr[2]` as return value) and
//! same formulas, including the `static_cast<int32_t>` truncations (FTOI0) and
//! the `* 16.0f` (FTOI4). The assertions are those of upstream, exact values.
//!
//! Upstream computes in raw IEEE `float` (not the normalised `ps2_f*` primitives
//! of the VU): so we keep the native f32 operations, otherwise the results
//! differ at the edges.
//!
//! Only simplification: the upstream `readVuVec4f` / `readVuMatrix4f` return
//! `false` on an unmapped pointer; the addresses of these cases
//! (`0x1000`-`0x1610`) are all mapped, so the local read always succeeds
//! and the failure branches are not reproduced.

const PS2_RAM_SIZE: usize = 32 * 1024 * 1024; // upstream: ps2_memory.h:26
const PS2_RAM_MASK: u32 = PS2_RAM_SIZE as u32 - 1; // upstream: ps2_memory.h:27

const K_EPS: f32 = 1e-4;

// Working addresses, identical to upstream (ps2_vu_tests.cpp:21-30).
const K_DST: u32 = 0x1000;
const K_A: u32 = 0x1100;
const K_B: u32 = 0x1200;
const K_ARR: u32 = 0x1600;

/// `R5900Context` reduced to what the stubs read: GPRs (arguments 4..8 and
/// return 2) and FPU registers (`f[12]` carries the scalar of the stubs).
struct Ctx {
    r: [u32; 32],
    f: [f32; 32],
}

impl Ctx {
    fn new() -> Self {
        Ctx {
            r: [0; 32],
            f: [0.0; 32],
        }
    }
}

/// `VuEnv` upstream: a 32 MiB RDRAM and a CPU context.
struct VuEnv {
    rdram: Vec<u8>,
    ctx: Ctx,
}

impl VuEnv {
    fn new() -> Self {
        VuEnv {
            rdram: vec![0u8; PS2_RAM_SIZE],
            ctx: Ctx::new(),
        }
    }
}

/// `ps2ResolveGuestPointer` (ps2_memory.h:126-144), without the scratchpad branch
/// (no address used by these cases falls in 0x7000_0000-0x7000_3FFF).
fn vu_offset(addr: u32) -> usize {
    let phys = if addr < 0x2000_0000 {
        addr
    } else if (0x2000_0000..0x4000_0000).contains(&addr) || (0x8000_0000..0xC000_0000).contains(&addr)
    {
        addr & 0x1FFF_FFFF
    } else {
        0
    };
    let phys = if phys >= PS2_RAM_SIZE as u32 {
        phys & PS2_RAM_MASK
    } else {
        phys
    };
    phys as usize
}

fn nearly_equal(a: f32, b: f32, eps: f32) -> bool {
    (a - b).abs() <= eps
}

fn set_gpr_u32(ctx: &mut Ctx, reg: usize, value: u32) {
    if reg == 0 || reg > 31 {
        return;
    }
    ctx.r[reg] = value;
}

fn get_reg_u32(ctx: &Ctx, reg: usize) -> u32 {
    if reg == 0 || reg > 31 {
        return 0;
    }
    ctx.r[reg]
}

/// `setReturnS32`: $v0 receives the value (the cases only read 32 bits).
fn set_return_s32(ctx: &mut Ctx, value: i32) {
    ctx.r[2] = value as u32;
}

fn write_vec4(env: &mut VuEnv, addr: u32, v: [f32; 4]) {
    let off = vu_offset(addr);
    for (i, lane) in v.iter().enumerate() {
        env.rdram[off + i * 4..off + i * 4 + 4].copy_from_slice(&lane.to_le_bytes());
    }
}

fn read_vec4f(env: &VuEnv, addr: u32) -> [f32; 4] {
    let off = vu_offset(addr);
    let mut out = [0.0f32; 4];
    for (i, lane) in out.iter_mut().enumerate() {
        let b = &env.rdram[off + i * 4..off + i * 4 + 4];
        *lane = f32::from_le_bytes([b[0], b[1], b[2], b[3]]);
    }
    out
}

fn read_vec4i(env: &VuEnv, addr: u32) -> [i32; 4] {
    let off = vu_offset(addr);
    let mut out = [0i32; 4];
    for (i, lane) in out.iter_mut().enumerate() {
        let b = &env.rdram[off + i * 4..off + i * 4 + 4];
        *lane = i32::from_le_bytes([b[0], b[1], b[2], b[3]]);
    }
    out
}

fn write_vec4i(env: &mut VuEnv, addr: u32, v: [i32; 4]) {
    let off = vu_offset(addr);
    for (i, lane) in v.iter().enumerate() {
        env.rdram[off + i * 4..off + i * 4 + 4].copy_from_slice(&lane.to_le_bytes());
    }
}

fn write_mat4(env: &mut VuEnv, addr: u32, m: &[f32; 16]) {
    let off = vu_offset(addr);
    for (i, lane) in m.iter().enumerate() {
        env.rdram[off + i * 4..off + i * 4 + 4].copy_from_slice(&lane.to_le_bytes());
    }
}

fn read_mat4(env: &VuEnv, addr: u32) -> [f32; 16] {
    let off = vu_offset(addr);
    let mut out = [0.0f32; 16];
    for (i, lane) in out.iter_mut().enumerate() {
        let b = &env.rdram[off + i * 4..off + i * 4 + 4];
        *lane = f32::from_le_bytes([b[0], b[1], b[2], b[3]]);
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

/// `rotTransPersOne` (VU.cpp:154): computes v*M (translation in row 3),
/// perspective division guarded (`w == 0` -> q = 0, hence a finite zero and not
/// Inf/NaN), then x/y in FTOI4 (x16) always, z/w in FTOI4 if `fullFtoi4`
/// otherwise in FTOI0 (integer truncation).
fn rot_trans_char_one(m: &[f32; 16], v: &[f32; 4], full_ftoi4: bool) -> [i32; 4] {
    let mut t = [0.0f32; 4];
    t[0] = (m[0] * v[0]) + (m[4] * v[1]) + (m[8] * v[2]) + (m[12] * v[3]);
    t[1] = (m[1] * v[0]) + (m[5] * v[1]) + (m[9] * v[2]) + (m[13] * v[3]);
    t[2] = (m[2] * v[0]) + (m[6] * v[1]) + (m[10] * v[2]) + (m[14] * v[3]);
    t[3] = (m[3] * v[0]) + (m[7] * v[1]) + (m[11] * v[2]) + (m[15] * v[3]);
    let q = if t[3] != 0.0 { 1.0f32 / t[3] } else { 0.0f32 };
    t[0] *= q;
    t[1] *= q;
    t[2] *= q;
    let mut out = [0i32; 4];
    out[0] = (t[0] * 16.0) as i32;
    out[1] = (t[1] * 16.0) as i32;
    out[2] = if full_ftoi4 {
        (t[2] * 16.0) as i32
    } else {
        t[2] as i32
    };
    out[3] = if full_ftoi4 {
        (t[3] * 16.0) as i32
    } else {
        t[3] as i32
    };
    out
}

/// Guard band of the COP2 clip flags (proxy of upstream, VU.cpp:174):
/// non-zero => the vertex is off screen. Not the hardware layout.
const K_SCREEN_CLIP_GUARD: f32 = 4096.0;

fn screen_clip_code(v: &[f32; 4]) -> i32 {
    let mut code = 0i32;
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

/// `sceVu0RotTransPers` (VU.cpp:886): a0 = dst, a1 = matrix, a2 = vertex,
/// a3 = fullFtoi4 flag.
fn sce_vu0_rot_trans_char(env: &mut VuEnv) {
    let dst_addr = get_reg_u32(&env.ctx, 4);
    let mat_addr = get_reg_u32(&env.ctx, 5);
    let v_addr = get_reg_u32(&env.ctx, 6);
    let full_ftoi4 = get_reg_u32(&env.ctx, 7) != 0;
    let m = read_mat4(env, mat_addr);
    let v = read_vec4f(env, v_addr);
    let out = rot_trans_char_one(&m, &v, full_ftoi4);
    write_vec4i(env, dst_addr, out);
    set_return_s32(&mut env.ctx, 0);
}

/// `sceVu0RotTransPersN` (VU.cpp:902): advances input and output by 16 bytes
/// per vertex.
fn sce_vu0_rot_trans_char_n(env: &mut VuEnv) {
    let dst_addr = get_reg_u32(&env.ctx, 4);
    let mat_addr = get_reg_u32(&env.ctx, 5);
    let mut v_addr = get_reg_u32(&env.ctx, 6);
    let count = get_reg_u32(&env.ctx, 7) as i32;
    let full_ftoi4 = get_reg_u32(&env.ctx, 8) != 0;
    let m = read_mat4(env, mat_addr);
    let mut out_addr = dst_addr;
    for _ in 0..count {
        let v = read_vec4f(env, v_addr);
        let out = rot_trans_char_one(&m, &v, full_ftoi4);
        write_vec4i(env, out_addr, out);
        v_addr = v_addr.wrapping_add(16);
        out_addr = out_addr.wrapping_add(16);
    }
    set_return_s32(&mut env.ctx, 0);
}

/// `sceVu0ecossin` (VU.cpp:505) : `{cos(f12), sin(f12), 0, 0}`.
fn sce_vu0_ecossin(env: &mut VuEnv) {
    let dst_addr = get_reg_u32(&env.ctx, 4);
    let angle = env.ctx.f[12];
    let out = [angle.cos(), angle.sin(), 0.0, 0.0];
    write_vec4(env, dst_addr, out);
    set_return_s32(&mut env.ctx, 0);
}

/// `sceVu0ClipScreen` (VU.cpp:335): guard-band code of the vertex.
fn sce_vu0_clip_screen(env: &mut VuEnv) {
    let v_addr = get_reg_u32(&env.ctx, 4);
    let v = read_vec4f(env, v_addr);
    set_return_s32(&mut env.ctx, screen_clip_code(&v));
}

// upstream: ps2xTest/src/ps2_vu_tests.cpp:742 ("RotTransPers_apply_persp_ftoi4")
#[test]
fn rottranspers_apply_persp_ftoi4() {
    let mut env = VuEnv::new();
    let ident = make_identity();
    write_mat4(&mut env, K_A, &ident);
    write_vec4(&mut env, K_B, [32.0, 64.0, 16.0, 2.0]);
    set_gpr_u32(&mut env.ctx, 4, K_DST);
    set_gpr_u32(&mut env.ctx, 5, K_A);
    set_gpr_u32(&mut env.ctx, 6, K_B);
    set_gpr_u32(&mut env.ctx, 7, 1); // fullFtoi4 = true
    sce_vu0_rot_trans_char(&mut env);
    let out = read_vec4i(&env, K_DST);
    assert!(
        out[0] == 256 && out[1] == 512 && out[2] == 128 && out[3] == 32,
        "RotTransPers should perspective-divide x/y/z then FTOI4, with w taking the un-divided FTOI4 value"
    );
}

// upstream: ps2xTest/src/ps2_vu_tests.cpp:760 ("RotTransPers_ftoi0_z_when_flag0")
#[test]
fn rottranspers_ftoi0_z_when_flag0() {
    let mut env = VuEnv::new();
    let ident = make_identity();
    write_mat4(&mut env, K_A, &ident);
    write_vec4(&mut env, K_B, [32.0, 64.0, 16.0, 2.0]);
    set_gpr_u32(&mut env.ctx, 4, K_DST);
    set_gpr_u32(&mut env.ctx, 5, K_A);
    set_gpr_u32(&mut env.ctx, 6, K_B);
    set_gpr_u32(&mut env.ctx, 7, 0); // fullFtoi4 = false
    sce_vu0_rot_trans_char(&mut env);
    let out = read_vec4i(&env, K_DST);
    assert!(
        out[2] == 8 && out[3] == 2,
        "RotTransPers should FTOI0-truncate z/w instead of FTOI4 when fullFtoi4 is clear"
    );
}

// upstream: ps2xTest/src/ps2_vu_tests.cpp:778 ("RotTransPers_persp_wzero_zero")
#[test]
fn rottranspers_persp_wzero_zero() {
    let mut env = VuEnv::new();
    let ident = make_identity();
    write_mat4(&mut env, K_A, &ident);
    write_vec4(&mut env, K_B, [5.0, 5.0, 5.0, 0.0]);
    set_gpr_u32(&mut env.ctx, 4, K_DST);
    set_gpr_u32(&mut env.ctx, 5, K_A);
    set_gpr_u32(&mut env.ctx, 6, K_B);
    set_gpr_u32(&mut env.ctx, 7, 1);
    sce_vu0_rot_trans_char(&mut env);
    let out = read_vec4i(&env, K_DST);
    assert!(
        out[0] == 0 && out[1] == 0 && out[2] == 0,
        "RotTransPers should produce finite zero (not Inf/NaN) when w is zero"
    );
}

// upstream: ps2xTest/src/ps2_vu_tests.cpp:796 ("RotTransPers_nonidentity_matrix_apply")
#[test]
fn rottranspers_nonidentity_matrix_apply() {
    // The matrix is non-symmetric to really exercise the product
    // m[4*i+j] (v*M, translation in row 3); 4th column (0,0,0,1) so w = 1
    // and the division is exact. v = (1,2,3,1):
    //   t0 = 2 + 0 + 15 + 10 = 27, t1 = 3 + 2 + 0 + 20 = 25,
    //   t2 = 0 + 8 + 3 + 30 = 41, t3 = 1.
    // fullFtoi4=true => x16: (432, 400, 656, 16).
    let mut env = VuEnv::new();
    let m: [f32; 16] = [
        2.0, 3.0, 0.0, 0.0, //
        0.0, 1.0, 4.0, 0.0, //
        5.0, 0.0, 1.0, 0.0, //
        10.0, 20.0, 30.0, 1.0,
    ];
    write_mat4(&mut env, K_A, &m);
    write_vec4(&mut env, K_B, [1.0, 2.0, 3.0, 1.0]);
    set_gpr_u32(&mut env.ctx, 4, K_DST);
    set_gpr_u32(&mut env.ctx, 5, K_A);
    set_gpr_u32(&mut env.ctx, 6, K_B);
    set_gpr_u32(&mut env.ctx, 7, 1); // fullFtoi4 = true
    sce_vu0_rot_trans_char(&mut env);
    let out = read_vec4i(&env, K_DST);
    assert!(
        out[0] == 432 && out[1] == 400 && out[2] == 656 && out[3] == 16,
        "RotTransPers matrix-apply should dot the vertex with matrix rows (v*M, translation in row 3)"
    );
}

// upstream: ps2xTest/src/ps2_vu_tests.cpp:829 ("RotTransPersN_iterates")
#[test]
fn rottranspersn_iterates() {
    let mut env = VuEnv::new();
    let ident = make_identity();
    write_mat4(&mut env, K_A, &ident);
    write_vec4(&mut env, K_ARR, [1.0, 2.0, 3.0, 4.0]);
    write_vec4(&mut env, K_ARR + 16, [10.0, 20.0, 30.0, 40.0]);
    set_gpr_u32(&mut env.ctx, 4, K_DST);
    set_gpr_u32(&mut env.ctx, 5, K_A);
    set_gpr_u32(&mut env.ctx, 6, K_ARR);
    set_gpr_u32(&mut env.ctx, 7, 2);
    set_gpr_u32(&mut env.ctx, 8, 1);
    sce_vu0_rot_trans_char_n(&mut env);
    let out0 = read_vec4i(&env, K_DST);
    let out1 = read_vec4i(&env, K_DST + 16);
    assert!(
        out0[3] == 64,
        "RotTransPersN first vertex should use w=4"
    );
    assert!(
        out1[3] == 640,
        "RotTransPersN second vertex should advance the input/output stride by 16 bytes"
    );
}

// upstream: ps2xTest/src/ps2_vu_tests.cpp:850 ("ecossin_cos_sin")
#[test]
fn ecossin_cos_sin() {
    let mut env = VuEnv::new();
    let angle = 1.0f32;
    env.ctx.f[12] = angle;
    set_gpr_u32(&mut env.ctx, 4, K_DST);
    sce_vu0_ecossin(&mut env);
    let out = read_vec4f(&env, K_DST);
    assert!(
        nearly_equal(out[0], angle.cos(), K_EPS)
            && nearly_equal(out[1], angle.sin(), K_EPS)
            && nearly_equal(out[2], 0.0, K_EPS)
            && nearly_equal(out[3], 0.0, K_EPS),
        "ecossin should write {{cos(angle), sin(angle), 0, 0}}"
    );
}

// upstream: ps2xTest/src/ps2_vu_tests.cpp:864 ("ClipScreen_inside_zero")
#[test]
fn clipscreen_inside_zero() {
    let mut env = VuEnv::new();
    write_vec4(&mut env, K_A, [100.0, 100.0, 0.0, 0.0]);
    set_gpr_u32(&mut env.ctx, 4, K_A);
    sce_vu0_clip_screen(&mut env);
    assert_eq!(
        get_reg_u32(&env.ctx, 2),
        0,
        "ClipScreen should return 0 for an in-bounds vertex"
    );
}

// upstream: ps2xTest/src/ps2_vu_tests.cpp:873 ("ClipScreen_offscreen_nonzero")
#[test]
fn clipscreen_offscreen_nonzero() {
    let mut env = VuEnv::new();
    write_vec4(&mut env, K_A, [5000.0, 100.0, 0.0, 0.0]);
    set_gpr_u32(&mut env.ctx, 4, K_A);
    sce_vu0_clip_screen(&mut env);
    assert!(
        get_reg_u32(&env.ctx, 2) != 0,
        "ClipScreen should return nonzero when x exceeds the guard band"
    );
}

// upstream: ps2xTest/src/ps2_vu_tests.cpp:882 ("ClipScreen_negx_nonzero")
#[test]
fn clipscreen_negx_nonzero() {
    // Pins the negative x clause (`v[0] < -kScreenClipGuard` => 0x2), mirror
    // of the +x clause of the previous case: without it the suite would stay green.
    let mut env = VuEnv::new();
    write_vec4(&mut env, K_A, [-5000.0, 100.0, 0.0, 0.0]);
    set_gpr_u32(&mut env.ctx, 4, K_A);
    sce_vu0_clip_screen(&mut env);
    assert!(
        get_reg_u32(&env.ctx, 2) != 0,
        "ClipScreen should return nonzero when x is below the negative guard band"
    );
}
