//! PS2 floating-point semantics: tests ported from upstream.
//!
//! Origin: ran-j/PS2Recomp, commit e563698, files
//!   ps2xTest/src/ps2_float_semantics_tests.cpp
//!   ps2xTest/src/ps2_float_hw_vectors.inc
//! Licence: GPL-3.0 (identical to this crate, see Cargo.toml).
//!
//! The hardware vectors come from ps2autotests (results printed by a real
//! PS2). Upstream rules kept as they are:
//!   known == 0: exact equality required
//!   known == 1: the hardware does not round to nearest, a one-unit difference
//!                on the last bit is tolerated
//!   known == 2: unverified case (non-zero exponent-0 operand), ignored
//!
//! Port: the upstream FPU_* macros correspond to ps2_fadd, ps2_fsub,
//! ps2_fmul, ps2_fdiv, ps2_fsqrt, ps2_frsqrt of this crate.

use ps2_rt::{ps2_fadd, ps2_fdiv, ps2_fmul, ps2_frsqrt, ps2_fsqrt, ps2_fsub};

// Origin: ps2xTest/src/ps2_float_hw_vectors.inc, ran-j/PS2Recomp @ e563698 (GPL-3.0).
// Results printed by a real PS2 (ps2autotests).
pub const HW_VECTORS: &[(&str, u32, u32, u32, u8)] = &[
    ("add", 0x00000000, 0x00000000, 0x00000000, 0),
    ("add", 0x00000000, 0x80000000, 0x00000000, 0),
    ("add", 0x80000000, 0x00000000, 0x00000000, 0),
    ("add", 0x80000000, 0x80000000, 0x80000000, 0),
    ("add", 0x00000000, 0x3F800000, 0x3F800000, 0),
    ("add", 0x3F800000, 0x3F800000, 0x40000000, 0),
    ("add", 0x3F800000, 0x00000000, 0x3F800000, 0),
    ("add", 0x40000000, 0x40000000, 0x40800000, 0),
    ("add", 0x40400000, 0x3F800000, 0x40800000, 0),
    ("add", 0x40400000, 0x40400000, 0x40C00000, 0),
    ("add", 0x7FFFFFFF, 0x7FFFFFFF, 0x7FFFFFFF, 0),
    ("add", 0x7FFFFFFF, 0xFFFFFFFF, 0x00000000, 0),
    ("add", 0xFFFFFFFF, 0x7FFFFFFF, 0x00000000, 0),
    ("add", 0xFFFFFFFF, 0xFFFFFFFF, 0xFFFFFFFF, 0),
    ("add", 0x7FFFFFFF, 0x00000000, 0x7FFFFFFF, 0),
    ("add", 0x00000000, 0x7FFFFFFF, 0x7FFFFFFF, 0),
    ("add", 0x00000000, 0x7F800000, 0x7F800000, 0),
    ("add", 0x7F800000, 0x7F800000, 0x7FFFFFFF, 0),
    ("add", 0xFF800000, 0x7F800000, 0x00000000, 0),
    ("add", 0x3F800000, 0xBF800000, 0x00000000, 0),
    ("add", 0x3FFFFFFF, 0x3F800000, 0x403FFFFF, 1),
    ("add", 0x7F800001, 0x3F800000, 0x7F800001, 0),
    ("add", 0x00000001, 0x3F800000, 0x3F800000, 0),
    ("add", 0x3F800000, 0x3FFFFFFF, 0x403FFFFF, 1),
    ("add", 0x3F800000, 0x7F800001, 0x7F800001, 0),
    ("add", 0x3F800000, 0x00000001, 0x3F800000, 0),
    ("add", 0x7FFFFFFF, 0x3F800000, 0x7FFFFFFF, 0),
    ("add", 0xFFFFFFFF, 0x3F800000, 0xFFFFFFFF, 0),
    ("add", 0x3F800000, 0x7FFFFFFF, 0x7FFFFFFF, 0),
    ("add", 0x3F800000, 0xFFFFFFFF, 0xFFFFFFFF, 0),
    ("add", 0x00001337, 0xDEADBEEF, 0xDEADBEEF, 0),
    ("sub", 0x00000000, 0x00000000, 0x00000000, 0),
    ("sub", 0x00000000, 0x80000000, 0x00000000, 0),
    ("sub", 0x80000000, 0x00000000, 0x80000000, 0),
    ("sub", 0x80000000, 0x80000000, 0x00000000, 0),
    ("sub", 0x00000000, 0x3F800000, 0xBF800000, 0),
    ("sub", 0x3F800000, 0x3F800000, 0x00000000, 0),
    ("sub", 0x3F800000, 0x00000000, 0x3F800000, 0),
    ("sub", 0x40000000, 0x40000000, 0x00000000, 0),
    ("sub", 0x40400000, 0x3F800000, 0x40000000, 0),
    ("sub", 0x40400000, 0x40400000, 0x00000000, 0),
    ("sub", 0x7FFFFFFF, 0x7FFFFFFF, 0x00000000, 0),
    ("sub", 0x7FFFFFFF, 0xFFFFFFFF, 0x7FFFFFFF, 0),
    ("sub", 0xFFFFFFFF, 0x7FFFFFFF, 0xFFFFFFFF, 0),
    ("sub", 0xFFFFFFFF, 0xFFFFFFFF, 0x00000000, 0),
    ("sub", 0x7FFFFFFF, 0x00000000, 0x7FFFFFFF, 0),
    ("sub", 0x00000000, 0x7FFFFFFF, 0xFFFFFFFF, 0),
    ("sub", 0x00000000, 0x7F800000, 0xFF800000, 0),
    ("sub", 0x7F800000, 0x7F800000, 0x00000000, 0),
    ("sub", 0xFF800000, 0x7F800000, 0xFFFFFFFF, 0),
    ("sub", 0x3F800000, 0xBF800000, 0x40000000, 0),
    ("sub", 0x3FFFFFFF, 0x3F800000, 0x3F7FFFFE, 0),
    ("sub", 0x7F800001, 0x3F800000, 0x7F800001, 0),
    ("sub", 0x00000001, 0x3F800000, 0xBF800000, 0),
    ("sub", 0x3F800000, 0x3FFFFFFF, 0xBF7FFFFE, 0),
    ("sub", 0x3F800000, 0x7F800001, 0xFF800001, 0),
    ("sub", 0x3F800000, 0x00000001, 0x3F800000, 0),
    ("sub", 0x7FFFFFFF, 0x3F800000, 0x7FFFFFFF, 0),
    ("sub", 0xFFFFFFFF, 0x3F800000, 0xFFFFFFFF, 0),
    ("sub", 0x3F800000, 0x7FFFFFFF, 0xFFFFFFFF, 0),
    ("sub", 0x3F800000, 0xFFFFFFFF, 0x7FFFFFFF, 0),
    ("sub", 0x00001337, 0xDEADBEEF, 0x5EADBEEF, 0),
    ("mul", 0x00000000, 0x00000000, 0x00000000, 0),
    ("mul", 0x00000000, 0x80000000, 0x80000000, 0),
    ("mul", 0x80000000, 0x00000000, 0x80000000, 0),
    ("mul", 0x80000000, 0x80000000, 0x00000000, 0),
    ("mul", 0x00000000, 0x3F800000, 0x00000000, 0),
    ("mul", 0x3F800000, 0x3F800000, 0x3F800000, 0),
    ("mul", 0x3F800000, 0x00000000, 0x00000000, 0),
    ("mul", 0x40000000, 0x40000000, 0x40800000, 0),
    ("mul", 0x40400000, 0x3F800000, 0x40400000, 0),
    ("mul", 0x40400000, 0x40400000, 0x41100000, 0),
    ("mul", 0x7FFFFFFF, 0x7FFFFFFF, 0x7FFFFFFF, 0),
    ("mul", 0x7FFFFFFF, 0xFFFFFFFF, 0xFFFFFFFF, 0),
    ("mul", 0xFFFFFFFF, 0x7FFFFFFF, 0xFFFFFFFF, 0),
    ("mul", 0xFFFFFFFF, 0xFFFFFFFF, 0x7FFFFFFF, 0),
    ("mul", 0x7FFFFFFF, 0x00000000, 0x00000000, 0),
    ("mul", 0x00000000, 0x7FFFFFFF, 0x00000000, 0),
    ("mul", 0x00000000, 0x7F800000, 0x00000000, 0),
    ("mul", 0x7F800000, 0x7F800000, 0x7FFFFFFF, 0),
    ("mul", 0xFF800000, 0x7F800000, 0xFFFFFFFF, 0),
    ("mul", 0x3F800000, 0xBF800000, 0xBF800000, 0),
    ("mul", 0x3FFFFFFF, 0x3F800000, 0x3FFFFFFF, 0),
    ("mul", 0x7F800001, 0x3F800000, 0x7F800001, 0),
    ("mul", 0x00000001, 0x3F800000, 0x00000000, 0),
    ("mul", 0x3F800000, 0x3FFFFFFF, 0x3FFFFFFE, 1),
    ("mul", 0x3F800000, 0x7F800001, 0x7F800001, 0),
    ("mul", 0x3F800000, 0x00000001, 0x00000000, 0),
    ("mul", 0x7FFFFFFF, 0x3F800000, 0x7FFFFFFF, 0),
    ("mul", 0xFFFFFFFF, 0x3F800000, 0xFFFFFFFF, 0),
    ("mul", 0x3F800000, 0x7FFFFFFF, 0x7FFFFFFE, 1),
    ("mul", 0x3F800000, 0xFFFFFFFF, 0xFFFFFFFE, 1),
    ("mul", 0x00001337, 0xDEADBEEF, 0x80000000, 2),
    ("div", 0x00000000, 0x00000000, 0x7FFFFFFF, 0),
    ("div", 0x00000000, 0x80000000, 0xFFFFFFFF, 0),
    ("div", 0x80000000, 0x00000000, 0xFFFFFFFF, 0),
    ("div", 0x80000000, 0x80000000, 0x7FFFFFFF, 0),
    ("div", 0x00000000, 0x3F800000, 0x00000000, 0),
    ("div", 0x3F800000, 0x3F800000, 0x3F800000, 0),
    ("div", 0x3F800000, 0x00000000, 0x7FFFFFFF, 0),
    ("div", 0x40000000, 0x40000000, 0x3F800000, 0),
    ("div", 0x40400000, 0x3F800000, 0x40400000, 0),
    ("div", 0x40400000, 0x40400000, 0x3F800000, 0),
    ("div", 0x7FFFFFFF, 0x7FFFFFFF, 0x3F800000, 0),
    ("div", 0x7FFFFFFF, 0xFFFFFFFF, 0xBF800000, 0),
    ("div", 0xFFFFFFFF, 0x7FFFFFFF, 0xBF800000, 0),
    ("div", 0xFFFFFFFF, 0xFFFFFFFF, 0x3F800000, 0),
    ("div", 0x7FFFFFFF, 0x00000000, 0x7FFFFFFF, 0),
    ("div", 0x00000000, 0x7FFFFFFF, 0x00000000, 0),
    ("div", 0x00000000, 0x7F800000, 0x00000000, 0),
    ("div", 0x7F800000, 0x7F800000, 0x3F800000, 0),
    ("div", 0xFF800000, 0x7F800000, 0xBF800000, 0),
    ("div", 0x3F800000, 0xBF800000, 0xBF800000, 0),
    ("div", 0x3FFFFFFF, 0x3F800000, 0x3FFFFFFF, 0),
    ("div", 0x7F800001, 0x3F800000, 0x7F800001, 0),
    ("div", 0x00000001, 0x3F800000, 0x00000000, 0),
    ("div", 0x3F800000, 0x3FFFFFFF, 0x3F000001, 0),
    ("div", 0x3F800000, 0x7F800001, 0x00000000, 0),
    ("div", 0x3F800000, 0x00000001, 0x7FFFFFFF, 0),
    ("div", 0x7FFFFFFF, 0x3F800000, 0x7FFFFFFF, 0),
    ("div", 0xFFFFFFFF, 0x3F800000, 0xFFFFFFFF, 0),
    ("div", 0x3F800000, 0x7FFFFFFF, 0x00000000, 0),
    ("div", 0x3F800000, 0xFFFFFFFF, 0x80000000, 0),
    ("div", 0x00001337, 0xDEADBEEF, 0x80000000, 0),
    ("sqrt", 0x00000000, 0x00000000, 0x00000000, 0),
    ("sqrt", 0x80000000, 0x00000000, 0x00000000, 0),
    ("sqrt", 0x3F800000, 0x00000000, 0x3F800000, 0),
    ("sqrt", 0x40000000, 0x00000000, 0x3FB504F3, 0),
    ("sqrt", 0x40400000, 0x00000000, 0x3FDDB3D7, 0),
    ("sqrt", 0x7FFFFFFF, 0x00000000, 0x5FB504F3, 0),
    ("sqrt", 0xFFFFFFFF, 0x00000000, 0x5FB504F3, 0),
    ("sqrt", 0x7F800000, 0x00000000, 0x5F800000, 0),
    ("sqrt", 0xFF800000, 0x00000000, 0x5F800000, 0),
    ("sqrt", 0x41C80000, 0x00000000, 0x40A00000, 0),
    ("sqrt", 0xBF800000, 0x00000000, 0x3F800000, 0),
    ("sqrt", 0x3FFFFFFF, 0x00000000, 0x3FB504F3, 0),
    ("sqrt", 0x7F800001, 0x00000000, 0x5F800000, 0),
    ("sqrt", 0x00000001, 0x00000000, 0x00000000, 0),
    ("sqrt", 0x00001337, 0x00000000, 0x00000000, 0),
    ("sqrt", 0xDEADBEEF, 0x00000000, 0x4F152108, 0),
    ("rsqrt", 0x00000000, 0x00000000, 0x7FFFFFFF, 0),
    ("rsqrt", 0x00000000, 0x80000000, 0x7FFFFFFF, 0),
    ("rsqrt", 0x80000000, 0x00000000, 0xFFFFFFFF, 0),
    ("rsqrt", 0x80000000, 0x80000000, 0xFFFFFFFF, 0),
    ("rsqrt", 0x00000000, 0x3F800000, 0x00000000, 0),
    ("rsqrt", 0x3F800000, 0x3F800000, 0x3F800000, 0),
    ("rsqrt", 0x3F800000, 0x00000000, 0x7FFFFFFF, 0),
    ("rsqrt", 0x40000000, 0x40000000, 0x3FB504F3, 0),
    ("rsqrt", 0x40400000, 0x3F800000, 0x40400000, 0),
    ("rsqrt", 0x40400000, 0x40400000, 0x3FDDB3D7, 1),
    ("rsqrt", 0x7FFFFFFF, 0x7FFFFFFF, 0x5FB504F2, 1),
    ("rsqrt", 0x7FFFFFFF, 0xFFFFFFFF, 0x5FB504F2, 1),
    ("rsqrt", 0xFFFFFFFF, 0x7FFFFFFF, 0xDFB504F2, 1),
    ("rsqrt", 0xFFFFFFFF, 0xFFFFFFFF, 0xDFB504F2, 1),
    ("rsqrt", 0x7FFFFFFF, 0x00000000, 0x7FFFFFFF, 0),
    ("rsqrt", 0x00000000, 0x7FFFFFFF, 0x00000000, 0),
    ("rsqrt", 0x00000000, 0x7F800000, 0x00000000, 0),
    ("rsqrt", 0x7F800000, 0x7F800000, 0x5F800000, 0),
    ("rsqrt", 0xFF800000, 0x7F800000, 0xDF800000, 0),
    ("rsqrt", 0x3F800000, 0x41C80000, 0x3E4CCCCD, 0),
    ("rsqrt", 0x40A00000, 0x41C80000, 0x3F800000, 0),
    ("rsqrt", 0x41C80000, 0x41C80000, 0x40A00000, 0),
    ("rsqrt", 0x3F800000, 0xBF800000, 0x3F800000, 0),
    ("rsqrt", 0x3FFFFFFF, 0x3F800000, 0x3FFFFFFF, 0),
    ("rsqrt", 0x7F800001, 0x3F800000, 0x7F800001, 0),
    ("rsqrt", 0x00000001, 0x3F800000, 0x00000000, 0),
    ("rsqrt", 0x3F800000, 0x3FFFFFFF, 0x3F3504F3, 0),
    ("rsqrt", 0x3F800000, 0x7F800001, 0x1F800000, 0),
    ("rsqrt", 0x3F800000, 0x00000001, 0x7FFFFFFF, 0),
    ("rsqrt", 0x7FFFFFFF, 0x3F800000, 0x7FFFFFFF, 0),
    ("rsqrt", 0xFFFFFFFF, 0x3F800000, 0xFFFFFFFF, 0),
    ("rsqrt", 0x3F800000, 0x7FFFFFFF, 0x1F3504F3, 0),
    ("rsqrt", 0x3F800000, 0xFFFFFFFF, 0x1F3504F3, 0),
    ("rsqrt", 0x00001337, 0xDEADBEEF, 0x00000000, 0),
];

const PLUS_MAX: u32 = 0x7FFF_FFFF;
const MINUS_MAX: u32 = 0xFFFF_FFFF;
/// 2^128: on the PS2 it is an ordinary number, not +Inf.
const TWO_POW_128: u32 = 0x7F80_0000;

fn f(b: u32) -> f32 {
    f32::from_bits(b)
}

fn run(op: &str, fs: u32, ft: u32) -> u32 {
    let (a, b) = (f(fs), f(ft));
    match op {
        "add" => ps2_fadd(a, b).to_bits(),
        "sub" => ps2_fsub(a, b).to_bits(),
        "mul" => ps2_fmul(a, b).to_bits(),
        "div" => ps2_fdiv(a, b).to_bits(),
        "sqrt" => ps2_fsqrt(a).to_bits(),
        _ => ps2_frsqrt(a, b).to_bits(),
    }
}

#[test]
fn fpu_results_match_ps2_hardware_vectors() {
    let mut checked = 0;
    let mut failures = Vec::new();
    for &(op, fs, ft, expect, known) in HW_VECTORS {
        if known == 2 {
            continue;
        }
        let got = run(op, fs, ft);
        checked += 1;
        if known == 1 {
            let d = got.abs_diff(expect);
            if d != 1 {
                failures.push(format!(
                    "{op} {fs:08x}, {ft:08x}: PS2={expect:08x} got={got:08x} (gap {d})"
                ));
            }
        } else if got != expect {
            failures.push(format!("{op} {fs:08x}, {ft:08x}: PS2={expect:08x} got={got:08x}"));
        }
    }
    assert!(
        failures.is_empty(),
        "{} failures on {} vectors:\n{}",
        failures.len(),
        checked,
        failures.join("\n")
    );
    assert_eq!(checked, 173);
}

#[test]
fn exponent_255_is_ordinary() {
    let big = f(TWO_POW_128);
    assert_eq!(ps2_fadd(big, 0.0).to_bits(), TWO_POW_128);
    assert_eq!(ps2_fmul(big, 0.5).to_bits(), 0x7F00_0000);
    assert_eq!(ps2_fmul(f(0x7F00_0000), 2.0).to_bits(), TWO_POW_128);
    assert_eq!(ps2_fadd(f(0x7F00_0000), f(0x7F00_0000)).to_bits(), TWO_POW_128);
    assert_eq!(ps2_fsub(f(0x7FC0_0000), big).to_bits(), 0x7F00_0000);
    assert_eq!(ps2_fdiv(f(0x7FC0_0000), 3.0).to_bits(), 0x7F00_0000);
    assert_eq!(ps2_fsqrt(big).to_bits(), 0x5F80_0000);
}

#[test]
fn results_saturate_and_flush() {
    let maxf = f(PLUS_MAX);
    let minf = f(MINUS_MAX);
    assert_eq!(ps2_fadd(maxf, maxf).to_bits(), PLUS_MAX);
    assert_eq!(ps2_fadd(minf, minf).to_bits(), MINUS_MAX);
    assert_eq!(ps2_fsub(maxf, minf).to_bits(), PLUS_MAX);
    assert_eq!(ps2_fmul(maxf, 2.0).to_bits(), PLUS_MAX);
    assert_eq!(ps2_fmul(maxf, -2.0).to_bits(), MINUS_MAX);
    assert_eq!(ps2_fdiv(maxf, 0.5).to_bits(), PLUS_MAX);
    assert_eq!(ps2_fmul(f(0x0080_0000), 0.5).to_bits(), 0);
    assert_eq!(ps2_fmul(f(0x8080_0000), 0.5).to_bits(), 0x8000_0000);
    assert_eq!(ps2_fmul(f(1), 1.0).to_bits(), 0);
    assert_eq!(ps2_fadd(1.0, 2.0).to_bits(), 3.0f32.to_bits());
    assert_eq!(ps2_fmul(1.5, 4.0).to_bits(), 6.0f32.to_bits());
}

#[test]
fn div_by_zero_gives_signed_max() {
    assert_eq!(ps2_fdiv(1.0, 0.0).to_bits(), PLUS_MAX);
    assert_eq!(ps2_fdiv(-1.0, 0.0).to_bits(), MINUS_MAX);
    assert_eq!(ps2_fdiv(1.0, -0.0).to_bits(), MINUS_MAX);
    assert_eq!(ps2_fdiv(-1.0, -0.0).to_bits(), PLUS_MAX);
    assert_eq!(ps2_fdiv(0.0, 0.0).to_bits(), PLUS_MAX);
    assert_eq!(ps2_fdiv(1.0, f(1)).to_bits(), PLUS_MAX);
    assert_eq!(ps2_fdiv(6.0, 3.0).to_bits(), 2.0f32.to_bits());
}

#[test]
fn rsqrt_and_sqrt_semantics() {
    assert_eq!(ps2_frsqrt(4.0, 16.0).to_bits(), 1.0f32.to_bits());
    assert_eq!(ps2_frsqrt(1.0, 4.0).to_bits(), 0.5f32.to_bits());
    assert_eq!(ps2_frsqrt(1.0, -4.0).to_bits(), 0.5f32.to_bits());
    assert_eq!(ps2_frsqrt(2.0, 0.0).to_bits(), PLUS_MAX);
    assert_eq!(ps2_frsqrt(2.0, -0.0).to_bits(), PLUS_MAX);
    assert_eq!(ps2_frsqrt(-2.0, 0.0).to_bits(), MINUS_MAX);
    assert_eq!(ps2_frsqrt(-2.0, -0.0).to_bits(), MINUS_MAX);
    assert_eq!(ps2_fsqrt(16.0).to_bits(), 4.0f32.to_bits());
    assert_eq!(ps2_fsqrt(-16.0).to_bits(), 4.0f32.to_bits());
    assert_eq!(ps2_fsqrt(-0.0).to_bits(), 0);
}
