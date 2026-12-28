//! VU0 (macro mode): `sceVu0*` math library, upstream cases #41-#49.
//!
//! Origin: ran-j/PS2Recomp, commit e563698 (GPL-3.0)
//!   ps2xTest/src/ps2_vu_tests.cpp:84-212 (group "PS2VU0Math")
//!   ps2xRuntime/src/lib/Kernel/Stubs/VU.cpp (sceVu0MulVector:711,
//!       sceVu0ScaleVectorXYZ:955, sceVu0ClampVector:281,
//!       sceVu0DivVector:408, sceVu0DivVectorXYZ:426,
//!       sceVu0InterVector:568)
//!
//! SCOPE WARNING: these nine cases do NOT touch the VU1. They are functions of the
//! VU0 library in macro mode (SOCLIB/sceVu0), which work on vectors in
//! RDRAM and read their arguments from the GPRs (a0..a2) and the R5900's float
//! registers (f12, f13). The crate does not implement any of these stubs yet (no `sceVu0*` in src/),
//! so the functions are translated **locally** here, identically to VU.cpp, and the
//! assertions check the expected values: the file documents the upstream
//! behaviour and will serve as the reference when the stubs are ported.
//!
//! Memory convention: `getMemPtr` resolves a guest address to an RDRAM offset;
//! all the addresses used here (< 0x2000_0000, outside the scratchpad)
//! reduce to their direct offset.

const K_EPS: f32 = 1e-4;

const K_DST: u32 = 0x1000;
const K_A: u32 = 0x1100;
const K_B: u32 = 0x1200;

/// Size of the guest RDRAM (upstream: ps2_memory.h:26, PS2_RAM_SIZE).
const PS2_RAM_SIZE: usize = 32 * 1024 * 1024;

/// Upstream `nearlyEqual` (ps2_vu_tests.cpp:16).
fn nearly_equal(a: f32, b: f32) -> bool {
    (a - b).abs() <= K_EPS
}

/// Minimal R5900 context: GPRs + float registers (f12/f13 serve as
/// scalar arguments to the stubs, as on the real ABI).
struct R5900Ctx {
    gpr: [u32; 32],
    f: [f32; 32],
}

impl R5900Ctx {
    fn new() -> Self {
        R5900Ctx {
            gpr: [0; 32],
            f: [0.0; 32],
        }
    }

    /// `SET_GPR_U32(ctx, reg, value)`.
    fn set_gpr_u32(&mut self, reg: usize, value: u32) {
        self.gpr[reg & 31] = value;
    }

    /// `getRegU32(ctx, reg)`.
    fn get_reg_u32(&self, reg: usize) -> u32 {
        self.gpr[reg & 31]
    }
}

struct VuEnv {
    rdram: Vec<u8>,
    ctx: R5900Ctx,
}

impl VuEnv {
    fn new() -> Self {
        VuEnv {
            rdram: vec![0u8; PS2_RAM_SIZE],
            ctx: R5900Ctx::new(),
        }
    }
}

/// `getMemPtr` / `getConstMemPtr`: guest address -> host offset.
fn mem_offset(addr: u32) -> Option<usize> {
    // Low physical RDRAM addresses only; the scratchpad is not
    // used by these cases.
    let off = (addr & 0x1fff_ffff) as usize;
    if off + 16 <= PS2_RAM_SIZE {
        Some(off)
    } else {
        None
    }
}

/// `writeVec4` (ps2_vu_tests.cpp:44).
fn write_vec4(env: &mut VuEnv, addr: u32, x: f32, y: f32, z: f32, w: f32) {
    let off = mem_offset(addr).expect("valid RDRAM address");
    for (k, v) in [x, y, z, w].iter().enumerate() {
        env.rdram[off + k * 4..off + k * 4 + 4].copy_from_slice(&v.to_le_bytes());
    }
}

/// `readVec4f` (ps2_vu_tests.cpp:50).
fn read_vec4f(env: &VuEnv, addr: u32) -> [f32; 4] {
    let off = mem_offset(addr).expect("valid RDRAM address");
    let mut out = [0f32; 4];
    for (k, slot) in out.iter_mut().enumerate() {
        *slot = f32::from_le_bytes([
            env.rdram[off + k * 4],
            env.rdram[off + k * 4 + 1],
            env.rdram[off + k * 4 + 2],
            env.rdram[off + k * 4 + 3],
        ]);
    }
    out
}

/// `readVec4i` (ps2_vu_tests.cpp:55) — ported for the following upstream cases of the file
/// (RotTransPers/ftoi), unused by cases #41-#49.
#[allow(dead_code)]
fn read_vec4i(env: &VuEnv, addr: u32) -> [i32; 4] {
    let off = mem_offset(addr).expect("valid RDRAM address");
    let mut out = [0i32; 4];
    for (k, slot) in out.iter_mut().enumerate() {
        *slot = i32::from_le_bytes([
            env.rdram[off + k * 4],
            env.rdram[off + k * 4 + 1],
            env.rdram[off + k * 4 + 2],
            env.rdram[off + k * 4 + 3],
        ]);
    }
    out
}

/// `readVuVec4f` (VU.cpp:9): reads 4 floats if the address is valid.
fn read_vu_vec4f(env: &VuEnv, addr: u32) -> Option<[f32; 4]> {
    mem_offset(addr).map(|_| read_vec4f(env, addr))
}

/// `writeVuVec4f` (VU.cpp:20).
fn write_vu_vec4f(env: &mut VuEnv, addr: u32, v: &[f32; 4]) -> bool {
    match mem_offset(addr) {
        Some(off) => {
            for (k, val) in v.iter().enumerate() {
                env.rdram[off + k * 4..off + k * 4 + 4].copy_from_slice(&val.to_le_bytes());
            }
            true
        }
        None => false,
    }
}

// --- VU0 stubs, translated from VU.cpp -----------------------------------------

/// upstream: VU.cpp:711 — `sceVu0MulVector(dst = a0, lhs = a1, rhs = a2)`.
fn sce_vu0_mul_vector(env: &mut VuEnv) -> i32 {
    let dst = env.ctx.get_reg_u32(4);
    let lhs_addr = env.ctx.get_reg_u32(5);
    let rhs_addr = env.ctx.get_reg_u32(6);
    if let (Some(lhs), Some(rhs)) = (read_vu_vec4f(env, lhs_addr), read_vu_vec4f(env, rhs_addr)) {
        let mut out = [0f32; 4];
        for i in 0..4 {
            out[i] = lhs[i] * rhs[i];
        }
        write_vu_vec4f(env, dst, &out);
    }
    0
}

/// upstream: VU.cpp:955 — `sceVu0ScaleVectorXYZ(dst = a0, src = a1, scale = f12)`.
fn sce_vu0_scale_vector_xyz(env: &mut VuEnv) -> i32 {
    let dst = env.ctx.get_reg_u32(4);
    let src_addr = env.ctx.get_reg_u32(5);
    let scale = env.ctx.f[12];
    if let Some(src) = read_vu_vec4f(env, src_addr) {
        let out = [src[0] * scale, src[1] * scale, src[2] * scale, src[3]];
        write_vu_vec4f(env, dst, &out);
    }
    0
}

/// upstream: VU.cpp:281 — `sceVu0ClampVector(dst = a0, src = a1, lo = f12, hi = f13)`.
fn sce_vu0_clamp_vector(env: &mut VuEnv) -> i32 {
    let dst = env.ctx.get_reg_u32(4);
    let src_addr = env.ctx.get_reg_u32(5);
    let lo = env.ctx.f[12];
    let hi = env.ctx.f[13];
    if let Some(src) = read_vu_vec4f(env, src_addr) {
        let mut out = [0f32; 4];
        for i in 0..4 {
            let mut v = src[i];
            v = if v < lo { lo } else { v };
            v = if v > hi { hi } else { v };
            out[i] = v;
        }
        write_vu_vec4f(env, dst, &out);
    }
    0
}

/// upstream: VU.cpp:408 — `sceVu0DivVector(dst = a0, src = a1, divisor = f12)`.
/// A zero divisor gives a finite zero (no Inf/NaN), upstream side.
fn sce_vu0_div_vector(env: &mut VuEnv) -> i32 {
    let dst = env.ctx.get_reg_u32(4);
    let src_addr = env.ctx.get_reg_u32(5);
    let divisor = env.ctx.f[12];
    if let Some(src) = read_vu_vec4f(env, src_addr) {
        let q = if divisor != 0.0 { 1.0 / divisor } else { 0.0 };
        let mut out = [0f32; 4];
        for i in 0..4 {
            out[i] = src[i] * q;
        }
        write_vu_vec4f(env, dst, &out);
    }
    0
}

/// upstream: VU.cpp:426 — `sceVu0DivVectorXYZ`: w copied as is.
fn sce_vu0_div_vector_xyz(env: &mut VuEnv) -> i32 {
    let dst = env.ctx.get_reg_u32(4);
    let src_addr = env.ctx.get_reg_u32(5);
    let divisor = env.ctx.f[12];
    if let Some(src) = read_vu_vec4f(env, src_addr) {
        let q = if divisor != 0.0 { 1.0 / divisor } else { 0.0 };
        let out = [src[0] * q, src[1] * q, src[2] * q, src[3]];
        write_vu_vec4f(env, dst, &out);
    }
    0
}

/// upstream: VU.cpp:568 — `sceVu0InterVector(dst = a0, a = a1, b = a2, t = f12)`,
/// computes `a * t + b * (1 - t)`.
fn sce_vu0_inter_vector(env: &mut VuEnv) -> i32 {
    let dst = env.ctx.get_reg_u32(4);
    let a_addr = env.ctx.get_reg_u32(5);
    let b_addr = env.ctx.get_reg_u32(6);
    let t = env.ctx.f[12];
    if let (Some(a), Some(b)) = (read_vu_vec4f(env, a_addr), read_vu_vec4f(env, b_addr)) {
        let inv_t = 1.0 - t;
        let mut out = [0f32; 4];
        for i in 0..4 {
            out[i] = (a[i] * t) + (b[i] * inv_t);
        }
        write_vu_vec4f(env, dst, &out);
    }
    0
}

// --- Cases #41-#49 -----------------------------------------------------------

// upstream: ps2xTest/src/ps2_vu_tests.cpp:84
#[test]
fn mul_vector_componentwise() {
    let mut env = VuEnv::new();
    write_vec4(&mut env, K_A, 2.0, 3.0, 4.0, 5.0);
    write_vec4(&mut env, K_B, 10.0, 10.0, 10.0, 10.0);
    env.ctx.set_gpr_u32(4, K_DST);
    env.ctx.set_gpr_u32(5, K_A);
    env.ctx.set_gpr_u32(6, K_B);
    sce_vu0_mul_vector(&mut env);
    let out = read_vec4f(&env, K_DST);
    assert!(
        nearly_equal(out[0], 20.0)
            && nearly_equal(out[1], 30.0)
            && nearly_equal(out[2], 40.0)
            && nearly_equal(out[3], 50.0),
        "MulVector should multiply lanes component-wise: {out:?}"
    );
}

// upstream: ps2xTest/src/ps2_vu_tests.cpp:100
#[test]
fn scale_vector_xyz_scales_xyz() {
    let mut env = VuEnv::new();
    write_vec4(&mut env, K_A, 2.0, 4.0, 6.0, 9.0);
    env.ctx.f[12] = 3.0;
    env.ctx.set_gpr_u32(4, K_DST);
    env.ctx.set_gpr_u32(5, K_A);
    sce_vu0_scale_vector_xyz(&mut env);
    let out = read_vec4f(&env, K_DST);
    assert!(
        nearly_equal(out[0], 6.0) && nearly_equal(out[1], 12.0) && nearly_equal(out[2], 18.0),
        "ScaleVectorXYZ should scale xyz by f12: {out:?}"
    );
}

// upstream: ps2xTest/src/ps2_vu_tests.cpp:114
#[test]
fn scale_vector_xyz_w_passthrough() {
    let mut env = VuEnv::new();
    write_vec4(&mut env, K_A, 2.0, 4.0, 6.0, 9.0);
    env.ctx.f[12] = 3.0;
    env.ctx.set_gpr_u32(4, K_DST);
    env.ctx.set_gpr_u32(5, K_A);
    sce_vu0_scale_vector_xyz(&mut env);
    let out = read_vec4f(&env, K_DST);
    assert!(
        nearly_equal(out[3], 9.0),
        "ScaleVectorXYZ should pass w through unscaled: {out:?}"
    );
}

// upstream: ps2xTest/src/ps2_vu_tests.cpp:127
#[test]
fn clamp_vector_low() {
    let mut env = VuEnv::new();
    write_vec4(&mut env, K_A, -5.0, -10.0, 50.0, 3.0);
    env.ctx.f[12] = 0.0;
    env.ctx.f[13] = 100.0;
    env.ctx.set_gpr_u32(4, K_DST);
    env.ctx.set_gpr_u32(5, K_A);
    sce_vu0_clamp_vector(&mut env);
    let out = read_vec4f(&env, K_DST);
    assert!(
        nearly_equal(out[0], 0.0) && nearly_equal(out[1], 0.0),
        "ClampVector should clamp below lo: {out:?}"
    );
}

// upstream: ps2xTest/src/ps2_vu_tests.cpp:141
#[test]
fn clamp_vector_high() {
    let mut env = VuEnv::new();
    write_vec4(&mut env, K_A, -5.0, 20.0, 50.0, 3.0);
    env.ctx.f[12] = -100.0;
    env.ctx.f[13] = 10.0;
    env.ctx.set_gpr_u32(4, K_DST);
    env.ctx.set_gpr_u32(5, K_A);
    sce_vu0_clamp_vector(&mut env);
    let out = read_vec4f(&env, K_DST);
    assert!(
        nearly_equal(out[1], 10.0) && nearly_equal(out[2], 10.0),
        "ClampVector should clamp above hi: {out:?}"
    );
}

// upstream: ps2xTest/src/ps2_vu_tests.cpp:155
#[test]
fn div_vector_reciprocal() {
    let mut env = VuEnv::new();
    write_vec4(&mut env, K_A, 2.0, 4.0, 6.0, 8.0);
    env.ctx.f[12] = 2.0;
    env.ctx.set_gpr_u32(4, K_DST);
    env.ctx.set_gpr_u32(5, K_A);
    sce_vu0_div_vector(&mut env);
    let out = read_vec4f(&env, K_DST);
    assert!(
        nearly_equal(out[0], 1.0)
            && nearly_equal(out[1], 2.0)
            && nearly_equal(out[2], 3.0)
            && nearly_equal(out[3], 4.0),
        "DivVector should multiply by the reciprocal of the divisor: {out:?}"
    );
}

// upstream: ps2xTest/src/ps2_vu_tests.cpp:170
#[test]
fn div_vector_divzero_zero() {
    let mut env = VuEnv::new();
    write_vec4(&mut env, K_A, 5.0, 5.0, 5.0, 5.0);
    env.ctx.f[12] = 0.0;
    env.ctx.set_gpr_u32(4, K_DST);
    env.ctx.set_gpr_u32(5, K_A);
    sce_vu0_div_vector(&mut env);
    let out = read_vec4f(&env, K_DST);
    assert!(
        nearly_equal(out[0], 0.0)
            && nearly_equal(out[1], 0.0)
            && nearly_equal(out[2], 0.0)
            && nearly_equal(out[3], 0.0),
        "DivVector should produce finite zero, not Inf/NaN, when the divisor is zero: {out:?}"
    );
}

// upstream: ps2xTest/src/ps2_vu_tests.cpp:185
#[test]
fn div_vector_xyz_w_passthrough() {
    let mut env = VuEnv::new();
    write_vec4(&mut env, K_A, 2.0, 4.0, 6.0, 9.0);
    env.ctx.f[12] = 2.0;
    env.ctx.set_gpr_u32(4, K_DST);
    env.ctx.set_gpr_u32(5, K_A);
    sce_vu0_div_vector_xyz(&mut env);
    let out = read_vec4f(&env, K_DST);
    assert!(
        nearly_equal(out[3], 9.0),
        "DivVectorXYZ should pass w through unchanged: {out:?}"
    );
}

// upstream: ps2xTest/src/ps2_vu_tests.cpp:198
#[test]
fn inter_vector_lerp() {
    let mut env = VuEnv::new();
    write_vec4(&mut env, K_A, 10.0, 10.0, 10.0, 10.0);
    write_vec4(&mut env, K_B, 0.0, 0.0, 0.0, 0.0);
    env.ctx.f[12] = 0.25;
    env.ctx.set_gpr_u32(4, K_DST);
    env.ctx.set_gpr_u32(5, K_A);
    env.ctx.set_gpr_u32(6, K_B);
    sce_vu0_inter_vector(&mut env);
    let out = read_vec4f(&env, K_DST);
    assert!(
        nearly_equal(out[0], 2.5) && nearly_equal(out[3], 2.5),
        "InterVector should lerp as a*t + b*(1-t): {out:?}"
    );
}
