//! MMI instruction audit: one test per fix, with vectors
//! computed by hand from the EE manual (words w0..w3, halfwords h0..h7,
//! index 0 = low bits).

use ps2_rt::Ctx;

// MMI sub-tables (funct field) and sa field.
const MMI0: u32 = 0x08;
const MMI1: u32 = 0x28;
const MMI2: u32 = 0x09;
const MMI3: u32 = 0x29;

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

fn h(v: u128) -> [u16; 8] {
    let mut x = [0u16; 8];
    for (i, s) in x.iter_mut().enumerate() {
        *s = (v >> (16 * i)) as u16;
    }
    x
}

// ------------------------------------------------------------ LQ / SQ

#[test]
fn lq_and_sq_ignore_4_bits_bottom_address() {
    let mut c = Ctx::new();
    let q = 0x0011_2233_4455_6677_8899_aabb_ccdd_eeff_u128;
    c.wq(0x200, q);
    // lq at 0x208: the R5900 reads the quadword aligned at 0x200.
    assert_eq!(c.rq(0x208), q);
    assert_eq!(c.rq(0x20f), q);
    // sq at 0x218: writes the quadword aligned at 0x210.
    let q2 = 0x1234_5678_9abc_def0_0fed_cba9_8765_4321_u128;
    c.wq(0x218, q2);
    assert_eq!(c.rq(0x210), q2);
    assert_eq!(c.rq(0x200), q, "the write must not overflow into the previous quadword");
}

// ------------------------------------------------------------ PCPYH

#[test]
fn pcpyh_repeat_rt_h0_and_rt_h4_and_ignore_rs() {
    let mut c = Ctx::new();
    c.set128(1, 0xAAAA_AAAA_AAAA_AAAA_AAAA_AAAA_AAAA_AAAA);
    c.set128(2, q_h([0x1234, 0x0001, 0x0002, 0x0003, 0x5678, 0x0005, 0x0006, 0x0007]));
    c.mmi(op(0x29, 0x1b, 1, 2, 3)); // pcpyh r3, r2
    assert_eq!(h(c.vec(3)), [0x1234, 0x1234, 0x1234, 0x1234, 0x5678, 0x5678, 0x5678, 0x5678]);
}

// ------------------------------------------------------------ unary operations on rt

#[test]
fn prevh_inverse_half_words_in_each_half_64_bits() {
    let mut c = Ctx::new();
    c.set128(1, u128::MAX); // rs doit etre ignore
    c.set128(2, q_h([0, 1, 2, 3, 4, 5, 6, 7]));
    c.mmi(op(0x09, 0x1b, 1, 2, 3)); // prevh
    assert_eq!(h(c.vec(3)), [3, 2, 1, 0, 7, 6, 5, 4]);
}

#[test]
fn prot3w_done_turn_3_words_bottom_and_guard_w3() {
    let mut c = Ctx::new();
    c.set128(1, u128::MAX);
    c.set128(2, q_w([0xA0, 0xA1, 0xA2, 0xA3]));
    c.mmi(op(0x09, 0x1f, 1, 2, 3)); // prot3w
    assert_eq!(w(c.vec(3)), [0xA1, 0xA2, 0xA0, 0xA3]);
}

#[test]
fn pexcw_exchange_middle_words() {
    let mut c = Ctx::new();
    c.set128(1, u128::MAX);
    c.set128(2, q_w([0xA0, 0xA1, 0xA2, 0xA3]));
    c.mmi(op(0x29, 0x1e, 1, 2, 3)); // pexcw
    assert_eq!(w(c.vec(3)), [0xA0, 0xA2, 0xA1, 0xA3]);
}

#[test]
fn pexew_exchange_w0_and_w2() {
    let mut c = Ctx::new();
    c.set128(1, u128::MAX);
    c.set128(2, q_w([0xA0, 0xA1, 0xA2, 0xA3]));
    c.mmi(op(0x09, 0x1e, 1, 2, 3)); // pexew
    assert_eq!(w(c.vec(3)), [0xA2, 0xA1, 0xA0, 0xA3]);
}

#[test]
fn pexch_half_exchange_words_each_half_central() {
    let mut c = Ctx::new();
    c.set128(1, u128::MAX);
    c.set128(2, q_h([0, 1, 2, 3, 4, 5, 6, 7]));
    c.mmi(op(0x29, 0x1a, 1, 2, 3)); // pexch
    assert_eq!(h(c.vec(3)), [0, 2, 1, 3, 4, 6, 5, 7]);
}

#[test]
fn pexeh_exchange_h0_h2_and_h4_h6() {
    let mut c = Ctx::new();
    c.set128(1, u128::MAX);
    c.set128(2, q_h([0, 1, 2, 3, 4, 5, 6, 7]));
    c.mmi(op(0x09, 0x1a, 1, 2, 3)); // pexeh
    assert_eq!(h(c.vec(3)), [2, 1, 0, 3, 6, 5, 4, 7]);
}

// ------------------------------------------------------------ PINTH / PINTEH

#[test]
fn pinth_interlace_rt_bottom_and_rs_top() {
    let mut c = Ctx::new();
    c.set128(1, q_h([0x10, 0x11, 0x12, 0x13, 0x14, 0x15, 0x16, 0x17]));
    c.set128(2, q_h([0x20, 0x21, 0x22, 0x23, 0x24, 0x25, 0x26, 0x27]));
    c.mmi(op(0x09, 0x0a, 1, 2, 3)); // pinth
    assert_eq!(h(c.vec(3)), [0x20, 0x14, 0x21, 0x15, 0x22, 0x16, 0x23, 0x17]);
}

#[test]
fn pinteh_half_interlace_words_pairs() {
    let mut c = Ctx::new();
    c.set128(1, q_h([0x10, 0x11, 0x12, 0x13, 0x14, 0x15, 0x16, 0x17]));
    c.set128(2, q_h([0x20, 0x21, 0x22, 0x23, 0x24, 0x25, 0x26, 0x27]));
    c.mmi(op(0x29, 0x0a, 1, 2, 3)); // pinteh
    assert_eq!(h(c.vec(3)), [0x20, 0x10, 0x22, 0x12, 0x24, 0x14, 0x26, 0x16]);
}

// ------------------------------------------------------------ PSUBUW

#[test]
fn psubuw_sature_a_zero_on_overrun_negative() {
    let mut c = Ctx::new();
    c.set128(1, q_w([1, 5, 0xFFFF_FFFF, 7]));
    c.set128(2, q_w([2, 3, 1, 7]));
    c.mmi(op(0x28, 0x11, 1, 2, 3)); // psubuw
    assert_eq!(w(c.vec(3)), [0, 2, 0xFFFF_FFFE, 0]);
}

// ------------------------------------------------------------ PMTHL / PMFHL / HI-LO

#[test]
fn pmthl_lw_place_words_0_and_lo_2_and_hi() {
    let mut c = Ctx::new();
    c.set128(1, q_w([0x1111_1111, 0x2222_2222, 0x3333_3333, 0x4444_4444]));
    c.mmi(op(0x31, 0, 1, 0, 0)); // pmthl.lw
    // LO = lo (bits 0..63) + lo1 (bits 64..127); same for HI.
    assert_eq!(c.lo as u32, 0x1111_1111, "LO.w0");
    assert_eq!(c.hi as u32, 0x2222_2222, "HI.w0");
    assert_eq!(c.lo1 as u32, 0x3333_3333, "LO.w2 = upper half of LO");
    assert_eq!(c.hi1 as u32, 0x4444_4444, "HI.w2 = upper half of HI");
    c.mmi(op(0x30, 0, 0, 0, 2)); // pmfhl.lw -> r2
    assert_eq!(w(c.vec(2)), [0x1111_1111, 0x2222_2222, 0x3333_3333, 0x4444_4444]);
}

#[test]
fn mult1_write_lo1_that_pmfhl_lw_reread_in_w2() {
    let mut c = Ctx::new();
    c.set128(1, 3);
    c.set128(2, 5);
    c.mmi(op(0x18, 0, 1, 2, 3)); // mult1 : LO1 = 15, HI1 = 0
    assert_eq!(c.lo1, 15);
    c.mmi(op(0x30, 0, 0, 0, 4)); // pmfhl.lw
    assert_eq!(w(c.vec(4)), [0, 0, 15, 0]);
}

#[test]
fn mult1_write_hi1_that_pmfhl_lw_reread_in_w3() {
    let mut c = Ctx::new();
    c.set128(1, 0x1_0000);
    c.set128(2, 0x1_0000);
    c.mmi(op(0x18, 0, 1, 2, 3)); // mult1: product 2^32 -> LO1 = 0, HI1 = 1
    c.mmi(op(0x30, 0, 0, 0, 4)); // pmfhl.lw
    assert_eq!(w(c.vec(4)), [0, 0, 0, 1]);
}

#[test]
fn pmflo_and_pmfhi_copy_128_lo_bits_and_hi() {
    let mut c = Ctx::new();
    c.set128(1, 3);
    c.set128(2, 5);
    c.mmi(op(0x18, 0, 1, 2, 3)); // mult1 : LO1 = 15
    c.mmi(op(0x09, 0x09, 0, 0, 4)); // pmflo (128 bits)
    assert_eq!(c.vec(4), 15u128 << 64);
    c.set128(1, 0x1_0000);
    c.set128(2, 0x1_0000);
    c.mmi(op(0x18, 0, 1, 2, 3)); // mult1 : HI1 = 1
    c.mmi(op(0x09, 0x08, 0, 0, 5)); // pmfhi (128 bits)
    assert_eq!(c.vec(5), 1u128 << 64);
}

#[test]
fn pmtlo_then_pmflo_font_go_return_value_128_bits() {
    let mut c = Ctx::new();
    let q = 0x1111_2222_3333_4444_5555_6666_7777_8888_u128;
    c.set128(1, q);
    c.mmi(op(0x29, 0x09, 1, 0, 0)); // pmtlo
    c.mmi(op(0x09, 0x09, 0, 0, 2)); // pmflo
    assert_eq!(c.vec(2), q);
}

// ------------------------------------------------------------ PMSUBH

#[test]
fn pmsubh_subtract_products_lo_pairs_hi() {
    let mut c = Ctx::new();
    // LO = HI = 0, rd = {LO0 - p0, HI0 - p2, LO2 - p4, HI2 - p6} :
    // -(3*2) = -6 ; -(1*1) = -1 ; -(0x7fff*2) = -65534 ; -((-1)*1) = 1.
    c.set128(1, q_h([3, 4, 1, 1, 0x7fff, 0, 0xffff, 0]));
    c.set128(2, q_h([2, 5, 1, 1, 2, 0, 1, 0]));
    c.mmi(op(0x09, 0x14, 1, 2, 3)); // pmsubh
    assert_eq!(w(c.vec(3)), [0xFFFF_FFFA, 0xFFFF_FFFF, 0xFFFF_0002, 1]);
}

// ------------------------------------------------------------ PLZCW

#[test]
fn plzcw_count_bits_equal_at_bit_31_a_bit_leave_30() {
    let mut c = Ctx::new();
    c.set128(1, q_w([0, 0xFFFF_FFFF, 1, 0x7FFF_FFFF]));
    c.mmi(op(0x04, 0, 1, 0, 2)); // plzcw
    assert_eq!(w(c.vec(2)), [31, 31, 30, 0]);
}
