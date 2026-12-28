//! EE 128-bit MMI instructions: transfers pcpyld / pcpyud and
//! interleaves pextlw / pextuw.
//!
//! Reference: ps2xRecomp/src/lib/mmi_translation_helpers.cpp
//! (translatePCPYUD: rd.lo = rs.hi, rd.hi = rt.hi; translatePCPYLD:
//! rd.lo = rt.lo, rd.hi = rs.lo).

use ps2_rt::Ctx;

// funct field (bits 5..0) and MMI sub-table (sa field).
const MMI0: u32 = 0x08;
const MMI1: u32 = 0x28;
const MMI2: u32 = 0x09;
const MMI3: u32 = 0x29;
const SA_PEXTW: u32 = 0x12;
const SA_PCPY: u32 = 0x0e;

/// Instruction MMI (opcode 0x1c) : rd = op(rs, rt).
fn mmi(funct: u32, sa: u32, rs: u32, rt: u32, rd: u32) -> u32 {
    0x7000_0000 | (rs << 21) | (rt << 16) | (rd << 11) | (sa << 6) | funct
}

/// Quadword from its four 32-bit words (word 0 = bits 0..31).
fn q(w: [u32; 4]) -> u128 {
    (w[0] as u128) | ((w[1] as u128) << 32) | ((w[2] as u128) << 64) | ((w[3] as u128) << 96)
}

/// Four 32-bit words of a quadword.
fn words(v: u128) -> [u32; 4] {
    [v as u32, (v >> 32) as u32, (v >> 64) as u32, (v >> 96) as u32]
}

#[test]
fn pcpyud_copy_rs_top_in_bottom_and_rt_top_in_top() {
    let mut c = Ctx::new();
    let rs: u128 = 0xAAAA_AAAA_AAAA_AAAA_BBBB_BBBB_BBBB_BBBB;
    let rt: u128 = 0xCCCC_CCCC_CCCC_CCCC_DDDD_DDDD_DDDD_DDDD;
    c.set128(1, rs);
    c.set128(2, rt);
    c.mmi(mmi(MMI3, SA_PCPY, 1, 2, 3));
    // rd.lo = rs.hi (0xAAAA...), rd.hi = rt.hi (0xCCCC...).
    assert_eq!(c.vec(3), 0xCCCC_CCCC_CCCC_CCCC_AAAA_AAAA_AAAA_AAAA);
}

#[test]
fn pcpyld_copy_rs_bottom_in_top_and_rt_bottom_in_bottom() {
    let mut c = Ctx::new();
    let rs: u128 = 0xAAAA_AAAA_AAAA_AAAA_BBBB_BBBB_BBBB_BBBB;
    let rt: u128 = 0xCCCC_CCCC_CCCC_CCCC_DDDD_DDDD_DDDD_DDDD;
    c.set128(1, rs);
    c.set128(2, rt);
    c.mmi(mmi(MMI2, SA_PCPY, 1, 2, 3));
    // rd.hi = rs.lo (0xBBBB...), rd.lo = rt.lo (0xDDDD...).
    assert_eq!(c.vec(3), 0xBBBB_BBBB_BBBB_BBBB_DDDD_DDDD_DDDD_DDDD);
}

#[test]
fn pextlw_and_pextuw_interlace_words_bottom_and_top() {
    let mut c = Ctx::new();
    c.set128(1, q([0xa0, 0xa1, 0xa2, 0xa3])); // rs
    c.set128(2, q([0xb0, 0xb1, 0xb2, 0xb3])); // rt
    c.mmi(mmi(MMI0, SA_PEXTW, 1, 2, 3)); // pextlw : [rt0, rs0, rt1, rs1]
    assert_eq!(words(c.vec(3)), [0xb0, 0xa0, 0xb1, 0xa1]);
    c.mmi(mmi(MMI1, SA_PEXTW, 1, 2, 4)); // pextuw : [rt2, rs2, rt3, rs3]
    assert_eq!(words(c.vec(4)), [0xb2, 0xa2, 0xb3, 0xa3]);
}

/// Transposition sequence of FUN_002dcf00 (fns_d/src/f26.rs): rows
/// a (r8), b (r9), c (r10), d (r11) -> columns 0..3 in r8..r11. Before
/// the fix, pcpyud swapped the 64-bit halves: r9 and r11 came out as
/// [c1,d1,a1,b1] and [c3,d3,a3,b3] instead of [a1,b1,c1,d1] and [a3,b3,c3,d3].
#[test]
fn sequence_transposition_quadwords_game_matrix() {
    let mut c = Ctx::new();
    let a = [0x10, 0x11, 0x12, 0x13];
    let b = [0x20, 0x21, 0x22, 0x23];
    let cc = [0x30, 0x31, 0x32, 0x33];
    let d = [0x40, 0x41, 0x42, 0x43];
    c.set128(8, q(a));
    c.set128(9, q(b));
    c.set128(10, q(cc));
    c.set128(11, q(d));

    c.mmi(mmi(MMI0, SA_PEXTW, 9, 8, 12)); // pextlw r12 = [a0, b0, a1, b1]
    c.mmi(mmi(MMI1, SA_PEXTW, 9, 8, 13)); // pextuw r13 = [a2, b2, a3, b3]
    c.mmi(mmi(MMI0, SA_PEXTW, 11, 10, 14)); // pextlw r14 = [c0, d0, c1, d1]
    c.mmi(mmi(MMI1, SA_PEXTW, 11, 10, 15)); // pextuw r15 = [c2, d2, c3, d3]
    c.mmi(mmi(MMI2, SA_PCPY, 14, 12, 8)); // pcpyld r8 = [a0, b0, c0, d0]
    c.mmi(mmi(MMI3, SA_PCPY, 12, 14, 9)); // pcpyud r9 = [a1, b1, c1, d1]
    c.mmi(mmi(MMI2, SA_PCPY, 15, 13, 10)); // pcpyld r10 = [a2, b2, c2, d2]
    c.mmi(mmi(MMI3, SA_PCPY, 13, 15, 11)); // pcpyud r11 = [a3, b3, c3, d3]

    assert_eq!(words(c.vec(8)), [0x10, 0x20, 0x30, 0x40]);
    assert_eq!(words(c.vec(9)), [0x11, 0x21, 0x31, 0x41]);
    assert_eq!(words(c.vec(10)), [0x12, 0x22, 0x32, 0x42]);
    assert_eq!(words(c.vec(11)), [0x13, 0x23, 0x33, 0x43]);
}
