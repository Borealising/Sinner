//! Matrices of the libvu0 library (rotations, product, application) in native computation.
//!
//! The game goes through it for each bone of each character. The recompiled version executes one vector instruction at a
//! time through the VU0 state; here the four rows are computed directly (SSE or NEON), bit for bit: same
//! operations in the same order, and fallback to PS2 arithmetic as soon as a value leaves the common domain.

use crate::regs::*;
use crate::{Ctx, Rewritten};
use ps2_rt::{ps2_fadd, ps2_fmul, ps2_fsqrt, ps2_fsub, vu};

pub(crate) type Vector = [f32; 4];

pub static TABLE: &[Rewritten] = &[
    Rewritten { address_value: 0x002d_ce08, name_value: "sceVu0ApplyMatrix", f: apply },
    Rewritten { address_value: 0x002d_ce38, name_value: "sceVu0MulMatrix", f: product },
    Rewritten { address_value: 0x002d_d128, name_value: "sceVu0UnitMatrix", f: identity },
    Rewritten { address_value: 0x002d_d1c8, name_value: "sceVu0RotMatrixZ", f: rotation_z },
    Rewritten { address_value: 0x002d_d270, name_value: "sceVu0RotMatrixX", f: rotation_x },
    Rewritten { address_value: 0x002d_d318, name_value: "sceVu0RotMatrixY", f: rotation_y },
];

#[inline(always)]
fn read_data(c: &Ctx, a: u32) -> Vector {
    let q = c.rq(a);
    std::array::from_fn(|i| f32::from_bits((q >> (32 * i)) as u32))
}

#[inline(always)]
pub(crate) fn write_value(c: &mut Ctx, a: u32, v: Vector) {
    c.wq(a, (0..4).fold(0u128, |q, i| q | (v[i].to_bits() as u128) << (32 * i)))
}

/// v.x l0 + v.y l1 + v.z l2 + v.w l3, in the order of VMULAx / VMADDAy / VMADDAz / VMADDw.
#[inline(always)]
pub(crate) fn transform(l: &[Vector; 4], v: Vector, lines_special: bool) -> Vector {
    let p: [Vector; 4] = std::array::from_fn(|k| std::array::from_fn(|i| l[k][i] * v[k]));
    let s1: Vector = std::array::from_fn(|i| p[0][i] + p[1][i]);
    let s2: Vector = std::array::from_fn(|i| s1[i] + p[2][i]);
    let r: Vector = std::array::from_fn(|i| s2[i] + p[3][i]);
    if lines_special | vu::special(&v) | vu::special(&p[0]) | vu::special(&p[1]) | vu::special(&p[2]) | vu::special(&p[3])
        | vu::special(&s1) | vu::special(&s2) | vu::special(&r)
    {
        return transform_ps2(l, v);
    }
    r
}

#[cold]
#[inline(never)]
fn transform_ps2(l: &[Vector; 4], v: Vector) -> Vector {
    let mut acc = vu::mul(l[0], [v[0]; 4]);
    for k in 1..4 {
        acc = vu::add(acc, vu::mul(l[k], [v[k]; 4]));
    }
    acc
}

#[inline(always)]
pub(crate) fn special_value(l: &[Vector; 4]) -> bool {
    vu::special(&l[0]) | vu::special(&l[1]) | vu::special(&l[2]) | vu::special(&l[3])
}

/// Four rows of `input` transformed by `l` into `output`, one by one: the two zones may overlap.
#[inline(always)]
fn lines_value(c: &mut Ctx, l: &[Vector; 4], input: u32, output: u32) {
    let s = special_value(l);
    for k in 0..4 {
        let v = read_data(c, input.wrapping_add(16 * k));
        let r = transform(l, v, s);
        write_value(c, output.wrapping_add(16 * k), r);
    }
}

pub(crate) fn read_matrix(c: &Ctx, a: u32) -> [Vector; 4] {
    std::array::from_fn(|k| read_data(c, a.wrapping_add(16 * k as u32)))
}

/// `sceVu0ApplyMatrix(output, matrix, vector)`.
pub(crate) fn apply(c: &mut Ctx) {
    let l = read_matrix(c, c.u32(A1));
    let v = read_data(c, c.u32(A2));
    let r = transform(&l, v, special_value(&l));
    write_value(c, c.u32(A0), r);
    return_value(c)
}

/// `sceVu0MulMatrix(output, a, b)`.
pub(crate) fn product(c: &mut Ctx) {
    let l = read_matrix(c, c.u32(A1));
    let (output, b) = (c.u32(A0), c.u32(A2));
    lines_value(c, &l, b, output);
    return_value(c)
}

/// `sceVu0UnitMatrix(output)`.
pub(crate) fn identity(c: &mut Ctx) {
    let a = c.u32(A0);
    for k in (0..4usize).rev() {
        let mut l = [0.0; 4];
        l[k] = 1.0;
        write_value(c, a.wrapping_add(16 * k as u32), l);
    }
    return_value(c)
}

/// `_sceVu0ecossin` preceded by its reduction: (sine, cosine) of the angle `f12`, in the game's approximation.
fn sinus_cosinus(c: &mut Ctx) -> (f32, f32) {
    const COEFFICIENTS: u32 = 0x0056_6300; // S5, S4, S3, S2
    c.set_fbits(0, 0);
    c.fcmp_s(0x34, 12, 0);
    let negative_value = c.fcr31 & (1 << 23) != 0;
    c.set_fbits(0, 0x3fc9_0fdb); // pi / 2
    if negative_value { c.fadd_s(12, 0, 12) } else { c.fsub_s(12, 0, 12) }
    let x = f32::from_bits(c.fbits(12));
    let k = read_data(c, COEFFICIENTS);
    // Terms k[i] x^(9 - 2i), by successive multiplications as the original, the four at once.
    let x2 = x * x;
    let square = [x2; 4];
    let per = |t: Vector| -> Vector { std::array::from_fn(|i| t[i] * square[i]) };
    let t0: Vector = std::array::from_fn(|i| k[i] * x);
    let t1 = per(t0);
    let t2 = per(t1);
    let t3 = per(t2);
    let t4 = per(t3);
    let s1 = x + t1[3];
    let s2 = s1 + t2[2];
    let s3 = s2 + t3[1];
    let s4 = s3 + t4[0];
    let mut cosinus = 0.0 + s4;
    if vu::special(&[x, x2, s1, s2]) | vu::special(&[s3, s4, t4[0], 0.0]) | vu::special(&k) | vu::special(&t0)
        | vu::special(&t1) | vu::special(&t2) | vu::special(&t3)
    {
        cosinus = cosinus_ps2(x, k);
    }
    let sinus = ps2_fadd(0.0, root_value(ps2_fsub(1.0, ps2_fmul(cosinus, cosinus))));
    (if negative_value { ps2_fsub(0.0, sinus) } else { ps2_fadd(0.0, sinus) }, cosinus)
}

/// `ps2_fsqrt`; the host's square root is exact on ordinary values.
#[inline(always)]
fn root_value(a: f32) -> f32 {
    if a >= f32::MIN_POSITIVE && a < f32::MAX { a.sqrt() } else { ps2_fsqrt(a) }
}

#[cold]
#[inline(never)]
fn cosinus_ps2(x: f32, k: Vector) -> f32 {
    let x2 = ps2_fmul(x, x);
    let term = |i: usize| (0..4 - i).fold(ps2_fmul(k[i], x), |t, _| ps2_fmul(t, x2));
    ps2_fadd(0.0, [3, 2, 1, 0].into_iter().fold(ps2_fadd(0.0, x), |s, i| ps2_fadd(s, term(i))))
}

fn turn(c: &mut Ctx, matrix: impl Fn(f32, f32, f32) -> [Vector; 4]) {
    let (s, co) = sinus_cosinus(c);
    let l = matrix(ps2_fadd(0.0, s), ps2_fsub(0.0, s), ps2_fadd(0.0, co));
    let (output, input) = (c.u32(A0), c.u32(A1));
    lines_value(c, &l, input, output);
    return_value(c)
}

/// `sceVu0RotMatrixX(output, input, angle)`.
pub(crate) fn rotation_x(c: &mut Ctx) {
    turn(c, |s, ms, co| [[1.0, 0.0, 0.0, 0.0], [0.0, co, s, 0.0], [0.0, ms, co, 0.0], [0.0, 0.0, 0.0, 1.0]])
}

/// `sceVu0RotMatrixY(output, input, angle)`.
pub(crate) fn rotation_y(c: &mut Ctx) {
    turn(c, |s, ms, co| [[co, 0.0, ms, 0.0], [0.0, 1.0, 0.0, 0.0], [s, 0.0, co, 0.0], [0.0, 0.0, 0.0, 1.0]])
}

/// `sceVu0RotMatrixZ(output, input, angle)`.
pub(crate) fn rotation_z(c: &mut Ctx) {
    turn(c, |s, ms, co| [[co, s, 0.0, 0.0], [ms, co, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]])
}
