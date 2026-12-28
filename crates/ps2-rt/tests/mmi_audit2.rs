//! MMI audit, second batch: PMULTW, PDIVW, PMULTH.
//!
//! Scope: opcodes actually emitted in the game's recompiled code
//! (measured: PMULTW 2, PDIVW 17, PMULTH 46). The variants with no occurrence
//! (PMULTUW, PMADDW/PMADDUW/PMSUBW, PDIVUW, PDIVBW, PMADDH/PMSUBH, PHMADH/PHMSBH,
//! PMFHL.*) are not handled here.
//!
//! Vectors computed by hand from the EE manual. Convention: LO/HI are
//! sign-extended 64-bit values; low half = lo/hi, high half =
//! lo1/hi1.

use ps2_rt::Ctx;

// MMI2 sub-table (funct field = 0x09).
const MMI2: u32 = 0x09;

/// MMI instruction (opcode 0x1c): funct / sa / rs / rt / rd.
fn op(funct: u32, sa: u32, rs: u32, rt: u32, rd: u32) -> u32 {
    0x7000_0000 | (rs << 21) | (rt << 16) | (rd << 11) | (sa << 6) | funct
}

fn q_w(x: [u32; 4]) -> u128 {
    (x[0] as u128) | ((x[1] as u128) << 32) | ((x[2] as u128) << 64) | ((x[3] as u128) << 96)
}

fn w(v: u128) -> [u32; 4] {
    [v as u32, (v >> 32) as u32, (v >> 64) as u32, (v >> 96) as u32]
}

fn q_h(x: [u16; 8]) -> u128 {
    let mut v = 0u128;
    for (i, s) in x.iter().enumerate() {
        v |= (*s as u128) << (16 * i);
    }
    v
}

// ------------------------------------------------------------ PMULTW

#[test]
fn pmultw_write_rd_and_lo_hi_sign_extended_for_two_lanes() {
    let mut c = Ctx::new();
    // w0 : -2 * 0x7fffffff = 0xFFFF_FFFF_0000_0002 ; w2 : 0x7fffffff^2 = 0x3FFF_FFFF_0000_0001.
    c.set128(1, q_w([0xFFFF_FFFE, 0, 0x7FFF_FFFF, 0]));
    c.set128(2, q_w([0x7FFF_FFFF, 0, 0x7FFF_FFFF, 0]));
    c.mmi(op(MMI2, 0x0c, 1, 2, 3)); // pmultw r3, r1, r2
    assert_eq!(
        c.vec(3),
        ((0x3FFF_FFFF_0000_0001u64 as u128) << 64) | 0xFFFF_FFFF_0000_0002u128,
        "rd = {{prod0, prod1}} in 64 bits"
    );
    assert_eq!(c.lo as u64, 2, "LO.d0 = signext(low32(prod0))");
    assert_eq!(c.hi as u64, u64::MAX, "HI.d0 = signext(high32(prod0)) = -1");
    assert_eq!(c.lo1 as u64, 1, "LO.d1 (lo1) = signext(low32(prod1))");
    assert_eq!(c.hi1 as u64, 0x3FFF_FFFF, "HI.d1 (hi1) = signext(high32(prod1))");
}

#[test]
fn pmultw_extend_bit_word_31_lo_bottom() {
    let mut c = Ctx::new();
    // 0x10000 * 0x8000 = 2^31: low32 = 0x80000000 -> LO sign-extended, HI = 0.
    c.set128(1, q_w([0x10000, 0, 0x10000, 0]));
    c.set128(2, q_w([0x8000, 0, 0x8000, 0]));
    c.mmi(op(MMI2, 0x0c, 1, 2, 3)); // pmultw
    assert_eq!(c.vec(3), ((0x8000_0000u64 as u128) << 64) | 0x8000_0000u128);
    assert_eq!(c.lo as u64, 0xFFFF_FFFF_8000_0000, "LO.d0 sign-extended from bit 31");
    assert_eq!(c.hi as u64, 0, "HI.d0 = high32(prod0) = 0");
    assert_eq!(c.lo1 as u64, 0xFFFF_FFFF_8000_0000, "LO.d1 sign-extended from bit 31");
    assert_eq!(c.hi1 as u64, 0, "HI.d1 = high32(prod1) = 0");
}

// ------------------------------------------------------------ PDIVW

#[test]
fn pdivw_quotient_and_rest_sign_extended_for_two_lanes() {
    let mut c = Ctx::new();
    // Lane 0: -7 / 2 = -3 remainder -1; lane 2: 100 / 7 = 14 remainder 2.
    c.set128(1, q_w([(-7i32) as u32, 0, 100, 0]));
    c.set128(2, q_w([2, 0, 7, 0]));
    c.mmi(op(MMI2, 0x0d, 1, 2, 0)); // pdivw
    assert_eq!(c.lo as u64, (-3i64) as u64, "LO.d0 = signext(rs.w0 / rt.w0)");
    assert_eq!(c.hi as u64, (-1i64) as u64, "HI.d0 = signext(rs.w0 % rt.w0)");
    assert_eq!(c.lo1 as u64, 14, "LO.d1 = rs.w2 / rt.w2");
    assert_eq!(c.hi1 as u64, 2, "HI.d1 = rs.w2 % rt.w2");
}

#[test]
fn pdivw_division_per_zero_suit_r5900_for_two_lanes() {
    let mut c = Ctx::new();
    // Lane 0: rs >= 0 -> LO = -1, HI = rs. Lane 2: rs < 0 -> LO = 1, HI = rs.
    c.set128(1, q_w([5, 0, (-5i32) as u32, 0]));
    c.set128(2, 0);
    c.mmi(op(MMI2, 0x0d, 1, 2, 0)); // pdivw
    assert_eq!(c.lo as u64, u64::MAX, "rs.w0 >= 0 -> LO = -1");
    assert_eq!(c.hi as u64, 5, "HI.d0 = rs.w0");
    assert_eq!(c.lo1 as u64, 1, "rs.w2 < 0 -> LO.d1 = 1");
    assert_eq!(c.hi1 as u64, (-5i64) as u64, "HI.d1 = rs.w2 sign-extended");
}

#[test]
fn pdivw_min_divide_per_less_overflows_not() {
    let mut c = Ctx::new();
    c.set128(1, q_w([0x8000_0000, 0, 0, 0]));
    c.set128(2, q_w([0xFFFF_FFFF, 0, 0, 0]));
    c.mmi(op(MMI2, 0x0d, 1, 2, 0)); // pdivw : i32::MIN / -1
    assert_eq!(c.lo as u64, 0xFFFF_FFFF_8000_0000, "quotient i32::MIN sign-extended");
    assert_eq!(c.hi as u64, 0, "zero remainder");
}

// ------------------------------------------------------------ PMULTH

#[test]
fn pmulth_8_half_product_words_spread_out_between_lo_hi_and_rd() {
    let mut c = Ctx::new();
    // h0 = -1 (0xFFFF) * 3 = -3; h1..h7 * 1 = 2..8. So p0=-3, p1=2, p2=3,
    // p3=4, p4=5, p5=6, p6=7, p7=8.
    c.set128(1, q_h([0xFFFF, 2, 3, 4, 5, 6, 7, 8]));
    c.set128(2, q_h([3, 1, 1, 1, 1, 1, 1, 1]));
    c.mmi(op(MMI2, 0x1c, 1, 2, 3)); // pmulth r3, r1, r2
    // rd = {p0, p2, p4, p6}.
    assert_eq!(w(c.vec(3)), [0xFFFF_FFFD, 3, 5, 7], "rd = {{p0,p2,p4,p6}}");
    // LO = {p0, p1, p4, p5}: low half = (w0,w1), high half = (w2,w3).
    assert_eq!(c.lo as u64, 0x0000_0002_FFFF_FFFD, "low LO = {{p0,p1}}");
    assert_eq!(c.lo1 as u64, 0x0000_0006_0000_0005, "upper LO = {{p4,p5}}");
    // HI = {p2, p3, p6, p7}.
    assert_eq!(c.hi as u64, 0x0000_0004_0000_0003, "low HI = {{p2,p3}}");
    assert_eq!(c.hi1 as u64, 0x0000_0008_0000_0007, "upper HI = {{p6,p7}}");
}
