//! R5900 MMI (Multi Media Instructions).
//!
//! The R5900 adds to the MIPS III instructions a set of 128-bit
//! vector operations. The unfolding is done here, in the runtime: this is code generated
//! once, not an operation we want copied 2 559 times.
//!
//! The following conventions are those of the EE manual:
//!
//! * the "words" are the four 32-bit lanes, lane 0 = bits 0..31;
//! * `LO`/`HI` are 128-bit registers: low half = `lo`/`hi`, high
//!   half = `lo1`/`hi1` (also written by MULT1/DIV1/MADD1). The 32-bit operations of MMI0..MMI3 (PMULTW, PMADDW...) write only the low half;
//! * signed operations work on `i32`/`i16`/`i8`, the "u" operations on the same
//!   unsigned widths.

use crate::Ctx;
use r5900::decode_at;

#[inline]
fn w(v: u128) -> [u32; 4] {
    [
        v as u32,
        (v >> 32) as u32,
        (v >> 64) as u32,
        (v >> 96) as u32,
    ]
}

#[inline]
fn from_w(x: [u32; 4]) -> u128 {
    (x[0] as u128) | ((x[1] as u128) << 32) | ((x[2] as u128) << 64) | ((x[3] as u128) << 96)
}

#[inline]
fn h(v: u128) -> [u16; 8] {
    let mut x = [0u16; 8];
    for (i, s) in x.iter_mut().enumerate() {
        *s = (v >> (16 * i)) as u16;
    }
    x
}

#[inline]
fn from_h(x: [u16; 8]) -> u128 {
    let mut v = 0u128;
    for (i, s) in x.iter().enumerate() {
        v |= (*s as u128) << (16 * i);
    }
    v
}

#[inline]
fn b(v: u128) -> [u8; 16] {
    v.to_le_bytes()
}

#[inline]
fn from_b(x: [u8; 16]) -> u128 {
    u128::from_le_bytes(x)
}

fn sat16(v: i32) -> i16 {
    v.clamp(i16::MIN as i32, i16::MAX as i32) as i16
}

fn sat8(v: i32) -> u8 {
    v.clamp(i8::MIN as i32, i8::MAX as i32) as i8 as u8
}

fn satu16(v: i32) -> u16 {
    v.clamp(0, u16::MAX as i32) as u16
}

fn satu8(v: i32) -> u8 {
    v.clamp(0, u8::MAX as i32) as u8
}

fn sat32(v: i64) -> u32 {
    v.clamp(i32::MIN as i64, i32::MAX as i64) as i32 as u32
}

fn satu32(v: u64) -> u32 {
    v.min(u32::MAX as u64) as u32
}

/// Signed 32x32 product of lane `lane` (0 or 2) of two quadwords.
#[inline]
fn prod_s(a: u128, b: u128, lane: usize) -> i64 {
    let (x, y) = (w(a), w(b));
    (x[lane] as i32 as i64).wrapping_mul(y[lane] as i32 as i64)
}

/// Unsigned 32x32 product of lane `lane` (0 or 2) of two quadwords.
#[inline]
fn prod_u(a: u128, b: u128, lane: usize) -> u64 {
    let (x, y) = (w(a), w(b));
    (x[lane] as u64).wrapping_mul(y[lane] as u64)
}

/// Signed 32-bit division of PDIVW: (quotient, remainder) sign-extended to 64 bits.
/// Division by zero: LO = -1 if x >= 0, LO = 1 otherwise; HI = x (as DIV).
#[inline]
fn pdiv_s(x: i32, y: i32) -> (i64, i64) {
    if y == 0 {
        (if x >= 0 { -1 } else { 1 }, x as i64)
    } else {
        (x.wrapping_div(y) as i64, x.wrapping_rem(y) as i64)
    }
}

/// 128-bit LO register: low half = `lo`, high half = `lo1` (written
/// also by MULT1/DIV1/MADD1). Same for HI.
#[inline]
fn lo128(ctx: &Ctx) -> u128 {
    ((ctx.lo1 as u64 as u128) << 64) | (ctx.lo as u64 as u128)
}

#[inline]
fn hi128(ctx: &Ctx) -> u128 {
    ((ctx.hi1 as u64 as u128) << 64) | (ctx.hi as u64 as u128)
}

#[inline]
fn set_lo128(ctx: &mut Ctx, v: u128) {
    ctx.lo = v as u64 as u128;
    ctx.lo1 = (v >> 64) as u64 as u128;
}

#[inline]
fn set_hi128(ctx: &mut Ctx, v: u128) {
    ctx.hi = v as u64 as u128;
    ctx.hi1 = (v >> 64) as u64 as u128;
}

/// Executes an MMI instruction encoded in `word`.
/// MMI names followed by FFX_MMIPROBE (None = instruction not traced).
pub fn trace_name(word: u32) -> Option<&'static str> {
    let m = decode_at(word, 0).mnemonic;
    match m {
        "pextlb" | "pextlh" | "pextlw" | "pextub" | "pextuw" => Some(m),
        _ => None,
    }
}

/// Instructions rewritten from the EE manual (04/12): the two historical decoders
/// computed them wrongly (wrong source register, LO/HI not written or misplaced). Single pass,
/// before the two paths. Returns `false` for the other instructions.
fn exec_fix(ctx: &mut Ctx, word: u32) -> bool {
    let funct = word & 0x3f;
    let sa = (word >> 6) & 0x1f;
    let rs = ((word >> 21) & 31) as usize;
    let rt = ((word >> 16) & 31) as usize;
    let rd = ((word >> 11) & 31) as usize;
    let a = ctx.vec(rs);
    let b = ctx.vec(rt);
    let (x, y) = (h(a), h(b));
    let prod = |k: usize| ((x[k] as i16 as i32) * (y[k] as i16 as i32)) as u32;
    let sx = |v: u32| v as i32 as i64 as u64;
    let pair = |lo: u64, hi: u64| (lo as u128) | ((hi as u128) << 64);
    match (funct, sa) {
        // PMFHL.UW / SLW / LH / SH (LW stays in the decoders).
        (0x30, 1..=4) => {
            let (l, m) = (w(lo128(ctx)), w(hi128(ctx)));
            let s16 = |v: u32| sat16(v as i32) as u16;
            let v = match sa {
                1 => from_w([l[1], m[1], l[3], m[3]]),
                2 => {
                    let d = |i: usize| (((m[i] as u64) << 32 | l[i] as u64) as i64).clamp(i32::MIN as i64, i32::MAX as i64) as u64;
                    pair(d(0), d(2))
                }
                3 => {
                    let (l, m) = (h(lo128(ctx)), h(hi128(ctx)));
                    from_h([l[0], l[2], m[0], m[2], l[4], l[6], m[4], m[6]])
                }
                _ => from_h([s16(l[0]), s16(l[1]), s16(m[0]), s16(m[1]), s16(l[2]), s16(l[3]), s16(m[2]), s16(m[3])]),
            };
            ctx.set128(rd, v);
        }
        // PABSW / PABSH: operand rt, saturation.
        (0x28, 0x01) => ctx.set128(rd, from_w(w(b).map(|v| (v as i32).saturating_abs() as u32))),
        (0x28, 0x05) => ctx.set128(rd, from_h(y.map(|v| (v as i16).saturating_abs() as u16))),
        // PEXT5 / PPAC5.
        (0x08, 0x1e) => ctx.set128(rd, from_w(w(b).map(|v| ((v & 0x1f) << 3) | ((v >> 5 & 0x1f) << 11) | ((v >> 10 & 0x1f) << 19) | ((v >> 15 & 1) << 31)))),
        (0x08, 0x1f) => ctx.set128(rd, from_w(w(b).map(|v| (v >> 3 & 0x1f) | ((v >> 11 & 0x1f) << 5) | ((v >> 19 & 0x1f) << 10) | ((v >> 31) << 15)))),
        // PMADDW / PMSUBW (MMI2), PMADDUW (MMI3): HI:LO accumulators of lanes 0 and 2.
        (0x09, 0x00) | (0x09, 0x04) | (0x29, 0x00) => {
            let (l, m) = (w(lo128(ctx)), w(hi128(ctx)));
            let mut acc = [0u64; 2];
            for (k, i) in [0usize, 2].into_iter().enumerate() {
                let p = if funct == 0x29 { prod_u(a, b, i) } else { prod_s(a, b, i) as u64 };
                let c = (m[i] as u64) << 32 | l[i] as u64;
                acc[k] = if funct == 0x09 && sa == 0x04 { c.wrapping_sub(p) } else { c.wrapping_add(p) };
            }
            set_lo128(ctx, pair(sx(acc[0] as u32), sx(acc[1] as u32)));
            set_hi128(ctx, pair(sx((acc[0] >> 32) as u32), sx((acc[1] >> 32) as u32)));
            ctx.set128(rd, pair(acc[0], acc[1]));
        }
        // PMULTUW.
        (0x29, 0x0c) => {
            let (p0, p2) = (prod_u(a, b, 0), prod_u(a, b, 2));
            set_lo128(ctx, pair(sx(p0 as u32), sx(p2 as u32)));
            set_hi128(ctx, pair(sx((p0 >> 32) as u32), sx((p2 >> 32) as u32)));
            ctx.set128(rd, pair(p0, p2));
        }
        // PDIVUW.
        (0x29, 0x0d) => {
            let (n, d) = (w(a), w(b));
            let div = |i: usize| if d[i] == 0 { (u32::MAX, n[i]) } else { (n[i] / d[i], n[i] % d[i]) };
            let ((q0, r0), (q2, r2)) = (div(0), div(2));
            set_lo128(ctx, pair(sx(q0), sx(q2)));
            set_hi128(ctx, pair(sx(r0), sx(r2)));
        }
        // PDIVBW: the four words of rs divided by rt.h0.
        (0x09, 0x1d) => {
            let n = w(a);
            let d = y[0] as i16 as i32;
            let (mut q, mut r) = ([0u32; 4], [0u32; 4]);
            for i in 0..4 {
                let v = n[i] as i32;
                if d == 0 {
                    q[i] = if v >= 0 { u32::MAX } else { 1 };
                    r[i] = v as u32;
                } else {
                    q[i] = v.wrapping_div(d) as u32;
                    r[i] = v.wrapping_rem(d) as u32;
                }
            }
            set_lo128(ctx, from_w(q));
            set_hi128(ctx, from_w(r));
        }
        // PMADDH / PMSUBH: accumulation into LO/HI.
        (0x09, 0x10) | (0x09, 0x14) => {
            let (mut l, mut m) = (w(lo128(ctx)), w(hi128(ctx)));
            let f = |c: u32, p: u32| if sa == 0x14 { c.wrapping_sub(p) } else { c.wrapping_add(p) };
            for (i, k) in [0usize, 1, 4, 5].into_iter().enumerate() {
                l[i] = f(l[i], prod(k));
                m[i] = f(m[i], prod(k + 2));
            }
            set_lo128(ctx, from_w(l));
            set_hi128(ctx, from_w(m));
            ctx.set128(rd, from_w([l[0], m[0], l[2], m[2]]));
        }
        // PHMADH / PHMSBH: odd +/- even; LO/HI written too.
        (0x09, 0x11) | (0x09, 0x15) => {
            let s: [u32; 4] = std::array::from_fn(|i| {
                if sa == 0x15 { prod(2 * i + 1).wrapping_sub(prod(2 * i)) } else { prod(2 * i + 1).wrapping_add(prod(2 * i)) }
            });
            let o = |k: usize| if sa == 0x15 { !prod(k) } else { prod(k) };
            set_lo128(ctx, from_w([s[0], o(1), s[2], o(5)]));
            set_hi128(ctx, from_w([s[1], o(3), s[3], o(7)]));
            ctx.set128(rd, from_w(s));
        }
        _ => return false,
    }
    true
}

/// 128-bit operations of `exec_direct` as SIMD instructions: passed through arrays, they became
/// about thirty scalar shifts (PEXTLH). `x` = rs, `y` = rt, as in `exec_fast`.
#[cfg(target_arch = "x86_64")]
mod simd {
    use core::arch::x86_64::*;

    // SAFETY (whole module): SSE2 is always present on x86-64; the pointers come from `u128` references.
    #[inline(always)]
    fn read_data(v: &u128) -> __m128i { unsafe { _mm_loadu_si128(v as *const u128 as *const __m128i) } }
    /// Only one half: the register often comes from 64-bit writes, a 128-bit read would expect them.
    #[inline(always)]
    fn half(v: &u128, high: bool) -> __m128i {
        unsafe { _mm_loadl_epi64((v as *const u128 as *const u8).add(if high { 8 } else { 0 }) as *const __m128i) }
    }
    #[inline(always)]
    fn render(v: __m128i) -> u128 {
        let mut o = 0u128;
        unsafe { _mm_storeu_si128(&mut o as *mut u128 as *mut __m128i, v) };
        o
    }
    #[inline(always)]
    pub fn paddw(x: &u128, y: &u128) -> u128 { render(unsafe { _mm_add_epi32(read_data(x), read_data(y)) }) }
    #[inline(always)]
    pub fn psubw(x: &u128, y: &u128) -> u128 { render(unsafe { _mm_sub_epi32(read_data(x), read_data(y)) }) }
    #[inline(always)]
    pub fn paddh(x: &u128, y: &u128) -> u128 { render(unsafe { _mm_add_epi16(read_data(x), read_data(y)) }) }
    #[inline(always)]
    pub fn psubh(x: &u128, y: &u128) -> u128 { render(unsafe { _mm_sub_epi16(read_data(x), read_data(y)) }) }
    #[inline(always)]
    pub fn paddb(x: &u128, y: &u128) -> u128 { render(unsafe { _mm_add_epi8(read_data(x), read_data(y)) }) }
    #[inline(always)]
    pub fn psubb(x: &u128, y: &u128) -> u128 { render(unsafe { _mm_sub_epi8(read_data(x), read_data(y)) }) }
    /// PEXTLW / PEXTUW: (rt.w0, rs.w0, rt.w1, rs.w1) of the chosen half.
    #[inline(always)]
    pub fn pextw(x: &u128, y: &u128, high: bool) -> u128 { render(unsafe { _mm_unpacklo_epi32(half(y, high), half(x, high)) }) }
    #[inline(always)]
    pub fn pexth(x: &u128, y: &u128, high: bool) -> u128 { render(unsafe { _mm_unpacklo_epi16(half(y, high), half(x, high)) }) }
    #[inline(always)]
    pub fn pextb(x: &u128, y: &u128, high: bool) -> u128 { render(unsafe { _mm_unpacklo_epi8(half(y, high), half(x, high)) }) }
    /// PPACB: even bytes of rt then of rs (`packus` does not saturate: odd bytes erased).
    #[inline(always)]
    pub fn ppacb(x: &u128, y: &u128) -> u128 {
        unsafe {
            let m = _mm_set1_epi16(0x00ff);
            render(_mm_packus_epi16(_mm_and_si128(read_data(y), m), _mm_and_si128(read_data(x), m)))
        }
    }
    /// PPACH: even half-words of rt then of rs (sign-extended first: `packs` does not saturate).
    #[inline(always)]
    pub fn ppach(x: &u128, y: &u128) -> u128 {
        unsafe {
            let e = |v: __m128i| _mm_srai_epi32::<16>(_mm_slli_epi32::<16>(v));
            render(_mm_packs_epi32(e(read_data(y)), e(read_data(x))))
        }
    }
}

/// Same operations in NEON.
#[cfg(target_arch = "aarch64")]
mod simd {
    use core::arch::aarch64::*;

    // SAFETY (whole module): NEON is always present on AArch64; the pointers come from `u128` references.
    #[inline(always)]
    fn read_data(v: &u128) -> uint8x16_t { unsafe { vld1q_u8(v as *const u128 as *const u8) } }
    #[inline(always)]
    fn half(v: &u128, high: bool) -> uint8x8_t {
        unsafe { vld1_u8((v as *const u128 as *const u8).add(if high { 8 } else { 0 })) }
    }
    #[inline(always)]
    fn render(v: uint8x16_t) -> u128 {
        let mut o = 0u128;
        unsafe { vst1q_u8(&mut o as *mut u128 as *mut u8, v) };
        o
    }
    #[inline(always)]
    fn w(v: &u128) -> uint32x4_t { unsafe { vreinterpretq_u32_u8(read_data(v)) } }
    #[inline(always)]
    fn h(v: &u128) -> uint16x8_t { unsafe { vreinterpretq_u16_u8(read_data(v)) } }
    #[inline(always)]
    pub fn paddw(x: &u128, y: &u128) -> u128 { render(unsafe { vreinterpretq_u8_u32(vaddq_u32(w(x), w(y))) }) }
    #[inline(always)]
    pub fn psubw(x: &u128, y: &u128) -> u128 { render(unsafe { vreinterpretq_u8_u32(vsubq_u32(w(x), w(y))) }) }
    #[inline(always)]
    pub fn paddh(x: &u128, y: &u128) -> u128 { render(unsafe { vreinterpretq_u8_u16(vaddq_u16(h(x), h(y))) }) }
    #[inline(always)]
    pub fn psubh(x: &u128, y: &u128) -> u128 { render(unsafe { vreinterpretq_u8_u16(vsubq_u16(h(x), h(y))) }) }
    #[inline(always)]
    pub fn paddb(x: &u128, y: &u128) -> u128 { render(unsafe { vaddq_u8(read_data(x), read_data(y)) }) }
    #[inline(always)]
    pub fn psubb(x: &u128, y: &u128) -> u128 { render(unsafe { vsubq_u8(read_data(x), read_data(y)) }) }
    #[inline(always)]
    pub fn pextw(x: &u128, y: &u128, high: bool) -> u128 {
        unsafe {
            let (x, y) = (vreinterpret_u32_u8(half(x, high)), vreinterpret_u32_u8(half(y, high)));
            render(vreinterpretq_u8_u32(vcombine_u32(vzip1_u32(y, x), vzip2_u32(y, x))))
        }
    }
    #[inline(always)]
    pub fn pexth(x: &u128, y: &u128, high: bool) -> u128 {
        unsafe {
            let (x, y) = (vreinterpret_u16_u8(half(x, high)), vreinterpret_u16_u8(half(y, high)));
            render(vreinterpretq_u8_u16(vcombine_u16(vzip1_u16(y, x), vzip2_u16(y, x))))
        }
    }
    #[inline(always)]
    pub fn pextb(x: &u128, y: &u128, high: bool) -> u128 {
        unsafe {
            let (x, y) = (half(x, high), half(y, high));
            render(vcombine_u8(vzip1_u8(y, x), vzip2_u8(y, x)))
        }
    }
    #[inline(always)]
    pub fn ppacb(x: &u128, y: &u128) -> u128 { render(unsafe { vuzp1q_u8(read_data(y), read_data(x)) }) }
    #[inline(always)]
    pub fn ppach(x: &u128, y: &u128) -> u128 { render(unsafe { vreinterpretq_u8_u16(vuzp1q_u16(h(y), h(x))) }) }
}

/// FFX_EE_FAST: direct path for the frequent MMI instructions (registers only).
///
/// Role: execute without decoding at run time the most frequent MMI instructions
/// of the recompiled code (PEXTLH, PEXTLB, PCPYLD, PADDW, PEXTLW, PAND,
/// PXOR, PCPYUD, POR, PNOR, PEXTUW/UH/UB, PADDH/PSUBH, PADDB/PSUBB, PSUBW, and since 25/12
/// MULT1, MFHI1/MFLO1, PPACW/PPACH/PPACB, PSLLW/PSRLW/PSRAW: 460 sites that went through `exec`).
/// Inputs: `ctx` and the instruction word `word` (constant at the call site
/// in `fns_*`, so the `match` below reduces to a single operation
/// after inlining). Output: `true` if the instruction was executed here,
/// `false` to leave `exec` (original path) to handle it.
/// Origin: same semantics as the matching arms of `exec_fast`
/// (checked by the test `mmi_direct_old_equal`). None of these instructions
/// is in `exec_fix`, so the priority order is unchanged.
#[inline(always)]
pub fn exec_direct(ctx: &mut Ctx, word: u32) -> bool {
    if (word >> 26) != 0x1c {
        return false;
    }
    let funct = word & 0x3f;
    let under_value = (word >> 6) & 0x1f;
    let rs = ((word >> 21) & 31) as usize;
    let rt = ((word >> 16) & 31) as usize;
    let rd = ((word >> 11) & 31) as usize;
    let (x, y) = (&ctx.gpr[rs], &ctx.gpr[rt]);
    let result: u128 = match (funct, under_value) {
        // MFHI1, MFLO1, MULT1: write 64 bits of rd, not 128.
        (0x10, _) => {
            ctx.set64(rd, ctx.hi1 as u64);
            return true;
        }
        (0x12, _) => {
            ctx.set64(rd, ctx.lo1 as u64);
            return true;
        }
        (0x18, _) => {
            let p = (ctx.u32(rs) as i32 as i64).wrapping_mul(ctx.u32(rt) as i32 as i64) as u64;
            (ctx.hi1, ctx.lo1) = crate::hilo32(p);
            ctx.set64(rd, ctx.lo1 as u64);
            return true;
        }
        // MMI0 : PADDW, PSUBW, PADDH, PSUBH, PADDB, PSUBB, PEXTLW, PPACW, PEXTLH, PPACH, PEXTLB, PPACB
        (0x08, 0x00) => simd::paddw(x, y),
        (0x08, 0x01) => simd::psubw(x, y),
        (0x08, 0x04) => simd::paddh(x, y),
        (0x08, 0x05) => simd::psubh(x, y),
        (0x08, 0x08) => simd::paddb(x, y),
        (0x08, 0x09) => simd::psubb(x, y),
        (0x08, 0x12) => simd::pextw(x, y, false),
        (0x08, 0x13) => {
            let (x, y) = (w(*x), w(*y));
            from_w([y[0], y[2], x[0], x[2]])
        }
        (0x08, 0x16) => simd::pexth(x, y, false),
        (0x08, 0x17) => simd::ppach(x, y),
        (0x08, 0x1a) => simd::pextb(x, y, false),
        (0x08, 0x1b) => simd::ppacb(x, y),
        // MMI2 : PCPYLD, PAND, PXOR
        (0x09, 0x0e) => ((*x as u64 as u128) << 64) | (*y as u64 as u128),
        (0x09, 0x12) => *x & *y,
        (0x09, 0x13) => *x ^ *y,
        // MMI1 : PEXTUW, PEXTUH, PEXTUB
        (0x28, 0x12) => simd::pextw(x, y, true),
        (0x28, 0x16) => simd::pexth(x, y, true),
        (0x28, 0x1a) => simd::pextb(x, y, true),
        // MMI3 : PCPYUD, POR, PNOR
        (0x29, 0x0e) => (((*y >> 64) as u64 as u128) << 64) | ((*x >> 64) as u64 as u128),
        (0x29, 0x12) => *x | *y,
        (0x29, 0x13) => !(*x | *y),
        // PSLLW, PSRLW, PSRAW: immediate shift of rt (field sa, 0..31).
        (0x3c, _) => {
            let v = w(*y);
            from_w([v[0] << under_value, v[1] << under_value, v[2] << under_value, v[3] << under_value])
        }
        (0x3e, _) => {
            let v = w(*y);
            from_w([v[0] >> under_value, v[1] >> under_value, v[2] >> under_value, v[3] >> under_value])
        }
        (0x3f, _) => {
            let v = w(*y);
            let d = |k: usize| ((v[k] as i32) >> under_value) as u32;
            from_w([d(0), d(1), d(2), d(3)])
        }
        _ => return false,
    };
    ctx.set128(rd, result);
    true
}

/// Executes an MMI instruction encoded in `word`.
pub fn exec(ctx: &mut Ctx, word: u32) {
    if exec_fix(ctx, word) {
        return;
    }
    // Switch: FFX_OPT_MMI=0 returns to the full decoding (old path).
    if ctx.opt_mmi && (word >> 26) == 0x1c && exec_fast(ctx, word) {
        return;
    }
    exec_text(ctx, word);
}

/// MMI fast path: WHOLE decoding instead of `r5900::decode_at` +
/// string comparison (same method as the macro VU0, see `vu.rs`).
///
/// Selection code: `funct` (bits 0..5) for the simple instructions;
/// for the four groups MMI0..MMI3, `funct` then sub-operation `sa`
/// (bits 6..10), exactly like `decode_mmi` of the `r5900` crate. The arms that matched on the
/// name (`pmaddw|pmadduw`, `mult1|multu1|madd1|maddu1`) are unfolded into one arm per name, with the same
/// frozen condition.
/// Returns `false` when the word is not covered: `exec_text` then keeps the
/// full decoding and the count of unimplemented instructions.
#[inline]
fn exec_fast(ctx: &mut Ctx, word: u32) -> bool {
    let funct = word & 0x3f;
    let under_value = (word >> 6) & 0x1f;
    let code: u16 = match funct {
        0x08 => 0x1000 | under_value as u16,
        0x09 => 0x1100 | under_value as u16,
        0x28 => 0x1200 | under_value as u16,
        0x29 => 0x1300 | under_value as u16,
        f => f as u16,
    };
    let rs = ((word >> 21) & 31) as usize;
    let rt = ((word >> 16) & 31) as usize;
    let rd = ((word >> 11) & 31) as usize;
    let sa = under_value as u8;
    let a = ctx.vec(rs);
    let bb = ctx.vec(rt);
    match code {
        // madd
        0x00 => {
ctx.madd(rd, ctx.u32(rs), ctx.u32(rt))
        }
        // maddu
        0x01 => {
ctx.maddu(rd, ctx.u32(rs), ctx.u32(rt))
        }
        // msub
        0x02 => {
ctx.msub(rd, ctx.u32(rs), ctx.u32(rt))
        }
        // msubu (PLZCW: number of bits equal to bit 31, starting from bit 30. 0 and 0xFFFFFFFF give 31; 1 gives 30; 0x7FFFFFFF gives 0.)
        0x03 => {
ctx.msubu(rd, ctx.u32(rs), ctx.u32(rt))
        }
        // plzcw
        0x04 => {
{
            let x = w(a);
            ctx.set128(
                rd,
                from_w(std::array::from_fn(|i| {
                    let v = x[i];
                    let run = if v >> 31 == 1 { v.leading_ones() } else { v.leading_zeros() };
                    run - 1
                })),
            );
        }
        }
        // mfhi1
        0x10 => {
ctx.set64(rd, ctx.hi1 as u64)
        }
        // mthi1
        0x11 => {
ctx.hi1 = ctx.u64(rs) as u128
        }
        // mflo1
        0x12 => {
ctx.set64(rd, ctx.lo1 as u64)
        }
        // mtlo1 (Pipeline 1: same semantics as scalar MULT/DIV/MADD (32 bits, HI1/LO1 sign-extended, rd <- LO1 for MULT1/MULTU1/MADD1/MADDU1).)
        0x13 => {
ctx.lo1 = ctx.u64(rs) as u128
        }
        // mult1
        0x18 => {
{
            let (x, y) = (ctx.u32(rs), ctx.u32(rt));
            let p = if true {
                (x as i32 as i64).wrapping_mul(y as i32 as i64) as u64
            } else {
                (x as u64) * (y as u64)
            };
            let v = if false {
                let acc = ((ctx.hi1 as u32 as u64) << 32) | (ctx.lo1 as u32 as u64);
                acc.wrapping_add(p)
            } else {
                p
            };
            let (hi, lo) = crate::hilo32(v);
            ctx.hi1 = hi;
            ctx.lo1 = lo;
            ctx.set64(rd, lo as u64);
        }
        }
        // multu1
        0x19 => {
{
            let (x, y) = (ctx.u32(rs), ctx.u32(rt));
            let p = if false {
                (x as i32 as i64).wrapping_mul(y as i32 as i64) as u64
            } else {
                (x as u64) * (y as u64)
            };
            let v = if false {
                let acc = ((ctx.hi1 as u32 as u64) << 32) | (ctx.lo1 as u32 as u64);
                acc.wrapping_add(p)
            } else {
                p
            };
            let (hi, lo) = crate::hilo32(v);
            ctx.hi1 = hi;
            ctx.lo1 = lo;
            ctx.set64(rd, lo as u64);
        }
        }
        // div1
        0x1a => {
{
            let x = ctx.u32(rs) as i32;
            let y = ctx.u32(rt) as i32;
            if y == 0 {
                ctx.lo1 = if x >= 0 { u64::MAX as u128 } else { 1 };
                ctx.hi1 = x as i64 as u64 as u128;
            } else {
                ctx.lo1 = x.wrapping_div(y) as i64 as u64 as u128;
                ctx.hi1 = x.wrapping_rem(y) as i64 as u64 as u128;
            }
        }
        }
        // divu1
        0x1b => {
{
            let x = ctx.u32(rs);
            let y = ctx.u32(rt);
            if y == 0 {
                ctx.lo1 = u64::MAX as u128;
                ctx.hi1 = x as i32 as i64 as u64 as u128;
            } else {
                ctx.lo1 = (x / y) as i32 as i64 as u64 as u128;
                ctx.hi1 = (x % y) as i32 as i64 as u64 as u128;
            }
        }
        }
        // madd1
        0x20 => {
{
            let (x, y) = (ctx.u32(rs), ctx.u32(rt));
            let p = if true {
                (x as i32 as i64).wrapping_mul(y as i32 as i64) as u64
            } else {
                (x as u64) * (y as u64)
            };
            let v = if true {
                let acc = ((ctx.hi1 as u32 as u64) << 32) | (ctx.lo1 as u32 as u64);
                acc.wrapping_add(p)
            } else {
                p
            };
            let (hi, lo) = crate::hilo32(v);
            ctx.hi1 = hi;
            ctx.lo1 = lo;
            ctx.set64(rd, lo as u64);
        }
        }
        // maddu1
        0x21 => {
{
            let (x, y) = (ctx.u32(rs), ctx.u32(rt));
            let p = if false {
                (x as i32 as i64).wrapping_mul(y as i32 as i64) as u64
            } else {
                (x as u64) * (y as u64)
            };
            let v = if true {
                let acc = ((ctx.hi1 as u32 as u64) << 32) | (ctx.lo1 as u32 as u64);
                acc.wrapping_add(p)
            } else {
                p
            };
            let (hi, lo) = crate::hilo32(v);
            ctx.hi1 = hi;
            ctx.lo1 = lo;
            ctx.set64(rd, lo as u64);
        }
        }
        // pmfhl (PMTHL.LW: LO.w0 = rs.w0, HI.w0 = rs.w1, LO.w2 = rs.w2, HI.w2 = rs.w3. Words 1 and 3 of LO/HI are kept.)
        0x30 => {
{
            // Lanes 2 and 3 of LO/HI: bits 64..127 (the `as u64` cast used to drop them).
            let lo = ctx.lo as u64;
            let hi = ctx.hi as u64;
            let v = match sa {
                // PMFHL.LW : {LO.W0, HI.W0, LO.W2, HI.W2}
                0x00 => from_w([
                    lo as u32,
                    hi as u32,
                    ctx.lo1 as u32,
                    ctx.hi1 as u32,
                ]),
                // PMFHL.UW
                0x01 => from_w([(lo >> 32) as u32, (hi >> 32) as u32, lo as u32, hi as u32]),
                // PMFHL.SLW
                0x02 => from_h([
                    sat16(lo as u32 as i32) as u16,
                    sat16((lo >> 32) as u32 as i32) as u16,
                    sat16(hi as u32 as i32) as u16,
                    sat16((hi >> 32) as u32 as i32) as u16,
                    0,
                    0,
                    0,
                    0,
                ]),
                // PMFHL.LH
                0x03 => from_h([
                    lo as u16,
                    (lo >> 16) as u16,
                    hi as u16,
                    (hi >> 16) as u16,
                    (lo >> 32) as u16,
                    (lo >> 48) as u16,
                    (hi >> 32) as u16,
                    (hi >> 48) as u16,
                ]),
                // PMFHL.SH
                _ => from_h([
                    sat16(lo as u32 as i32) as u16,
                    sat16((lo >> 32) as u32 as i32) as u16,
                    sat16(hi as u32 as i32) as u16,
                    sat16((hi >> 32) as u32 as i32) as u16,
                    0,
                    0,
                    0,
                    0,
                ]),
            };
            ctx.set128(rd, v);
        }
        }
        // pmthl (Shifts by packets.)
        0x31 => {
{
            const W0_W2: u128 = 0xFFFF_FFFF | (0xFFFF_FFFF << 64);
            let v = w(a);
            let lo = lo128(ctx);
            let hi = hi128(ctx);
            set_lo128(ctx, (lo & !W0_W2) | (v[0] as u128) | ((v[2] as u128) << 64));
            set_hi128(ctx, (hi & !W0_W2) | (v[1] as u128) | ((v[3] as u128) << 64));
        }
        }
        // psllh
        0x34 => {
ctx.set128(
            rd,
            from_h(std::array::from_fn(|i| {
                if sa >= 16 {
                    0
                } else {
                    ((h(bb)[i] as u32) << sa) as u16
                }
            })),
        )
        }
        // psrlh
        0x36 => {
ctx.set128(
            rd,
            from_h(std::array::from_fn(|i| {
                if sa >= 16 {
                    0
                } else {
                    (h(bb)[i] >> sa) as u16
                }
            })),
        )
        }
        // psrah
        0x37 => {
ctx.set128(
            rd,
            from_h(std::array::from_fn(|i| {
                if sa >= 16 {
                    if (h(bb)[i] as i16) < 0 {
                        0xffff
                    } else {
                        0
                    }
                } else {
                    ((h(bb)[i] as i16) >> sa) as u16
                }
            })),
        )
        }
        // psllw
        0x3c => {
ctx.set128(
            rd,
            from_w(std::array::from_fn(|i| {
                if sa >= 32 {
                    0
                } else {
                    w(bb)[i] << sa
                }
            })),
        )
        }
        // psrlw
        0x3e => {
ctx.set128(
            rd,
            from_w(std::array::from_fn(|i| {
                if sa >= 32 {
                    0
                } else {
                    w(bb)[i] >> sa
                }
            })),
        )
        }
        // psraw
        0x3f => {
ctx.set128(
            rd,
            from_w(std::array::from_fn(|i| {
                if sa >= 32 {
                    if (w(bb)[i] as i32) < 0 {
                        0xffff_ffff
                    } else {
                        0
                    }
                } else {
                    ((w(bb)[i] as i32) >> sa) as u32
                }
            })),
        )
        }
        // paddw
        0x1000 => {
ctx.set128(rd, from_w(std::array::from_fn(|i| w(a)[i].wrapping_add(w(bb)[i]))))
        }
        // psubw
        0x1001 => {
ctx.set128(rd, from_w(std::array::from_fn(|i| w(a)[i].wrapping_sub(w(bb)[i]))))
        }
        // pcgtw
        0x1002 => {
ctx.set128(
            rd,
            from_w(std::array::from_fn(|i| {
                if (w(a)[i] as i32) > (w(bb)[i] as i32) {
                    u32::MAX
                } else {
                    0
                }
            })),
        )
        }
        // pmaxw
        0x1003 => {
ctx.set128(
            rd,
            from_w(std::array::from_fn(|i| {
                if (w(a)[i] as i32) > (w(bb)[i] as i32) {
                    w(a)[i]
                } else {
                    w(bb)[i]
                }
            })),
        )
        }
        // paddh
        0x1004 => {
ctx.set128(rd, from_h(std::array::from_fn(|i| h(a)[i].wrapping_add(h(bb)[i]))))
        }
        // psubh
        0x1005 => {
ctx.set128(rd, from_h(std::array::from_fn(|i| h(a)[i].wrapping_sub(h(bb)[i]))))
        }
        // pcgth
        0x1006 => {
ctx.set128(
            rd,
            from_h(std::array::from_fn(|i| {
                if (h(a)[i] as i16) > (h(bb)[i] as i16) {
                    u16::MAX
                } else {
                    0
                }
            })),
        )
        }
        // pmaxh
        0x1007 => {
ctx.set128(
            rd,
            from_h(std::array::from_fn(|i| {
                if (h(a)[i] as i16) > (h(bb)[i] as i16) {
                    h(a)[i]
                } else {
                    h(bb)[i]
                }
            })),
        )
        }
        // paddb
        0x1008 => {
ctx.set128(rd, from_b(std::array::from_fn(|i| b(a)[i].wrapping_add(b(bb)[i]))))
        }
        // psubb
        0x1009 => {
ctx.set128(rd, from_b(std::array::from_fn(|i| b(a)[i].wrapping_sub(b(bb)[i]))))
        }
        // pcgtb  (Signed saturations.)
        0x100a => {
ctx.set128(
            rd,
            from_b(std::array::from_fn(|i| {
                if (b(a)[i] as i8) > (b(bb)[i] as i8) {
                    0xff
                } else {
                    0
                }
            })),
        )
        }
        // paddsw
        0x1010 => {
ctx.set128(
            rd,
            from_w(std::array::from_fn(|i| {
                sat32(w(a)[i] as i32 as i64 + w(bb)[i] as i32 as i64)
            })),
        )
        }
        // psubsw
        0x1011 => {
ctx.set128(
            rd,
            from_w(std::array::from_fn(|i| {
                sat32(w(a)[i] as i32 as i64 - w(bb)[i] as i32 as i64)
            })),
        )
        }
        // pextlw
        0x1012 => {
{
            let (x, y) = (w(a), w(bb));
            ctx.set128(rd, from_w([y[0], x[0], y[1], x[1]]));
        }
        }
        // ppacw
        0x1013 => {
{
            let (x, y) = (w(a), w(bb));
            ctx.set128(rd, from_w([y[0], y[2], x[0], x[2]]));
        }
        }
        // paddsh
        0x1014 => {
ctx.set128(
            rd,
            from_h(std::array::from_fn(|i| {
                sat16(h(a)[i] as i16 as i32 + h(bb)[i] as i16 as i32) as u16
            })),
        )
        }
        // psubsh
        0x1015 => {
ctx.set128(
            rd,
            from_h(std::array::from_fn(|i| {
                sat16(h(a)[i] as i16 as i32 - h(bb)[i] as i16 as i32) as u16
            })),
        )
        }
        // pextlh
        0x1016 => {
{
            let (x, y) = (h(a), h(bb));
            let mut o = [0u16; 8];
            for i in 0..4 {
                o[2 * i] = y[i];
                o[2 * i + 1] = x[i];
            }
            ctx.set128(rd, from_h(o));
        }
        }
        // ppach
        0x1017 => {
{
            let (x, y) = (h(a), h(bb));
            let mut o = [0u16; 8];
            for i in 0..4 {
                o[i] = y[2 * i];
                o[i + 4] = x[2 * i];
            }
            ctx.set128(rd, from_h(o));
        }
        }
        // paddsb
        0x1018 => {
ctx.set128(
            rd,
            from_b(std::array::from_fn(|i| {
                sat8(b(a)[i] as i8 as i32 + b(bb)[i] as i8 as i32)
            })),
        )
        }
        // psubsb  (Unsigned saturations.)
        0x1019 => {
ctx.set128(
            rd,
            from_b(std::array::from_fn(|i| {
                sat8(b(a)[i] as i8 as i32 - b(bb)[i] as i8 as i32)
            })),
        )
        }
        // pextlb
        0x101a => {
{
            let (x, y) = (b(a), b(bb));
            let mut o = [0u8; 16];
            for i in 0..8 {
                o[2 * i] = y[i];
                o[2 * i + 1] = x[i];
            }
            ctx.set128(rd, from_b(o));
        }
        }
        // ppacb  (PINTH : rd = (rt.h0, rs.h4, rt.h1, rs.h5, rt.h2, rs.h6, rt.h3, rs.h7).)
        0x101b => {
{
            let (x, y) = (b(a), b(bb));
            let mut o = [0u8; 16];
            for i in 0..8 {
                o[i] = y[2 * i];
                o[i + 8] = x[2 * i];
            }
            ctx.set128(rd, from_b(o));
        }
        }
        // pext5
        0x101e => {
{
            let src = w(bb);
            let mut o = [0u32; 4];
            for i in 0..4 {
                let v = src[i];
                let r = (v & 0x1f) << 3;
                let g = ((v >> 5) & 0x1f) << 6;
                let b5 = ((v >> 10) & 0x1f) << 9;
                let a = ((v >> 15) & 1) << 16;
                o[i] = r | g | b5 | a;
            }
            ctx.set128(rd, from_w(o));
        }
        }
        // ppac5  (------------------------------------------------------------ MMI1)
        0x101f => {
{
            let src = w(bb);
            let mut o = [0u32; 4];
            for i in 0..4 {
                let v = src[i];
                let r = (v >> 3) & 0x1f;
                let g = (v >> 6) & 0x1f;
                let b5 = (v >> 9) & 0x1f;
                let a = (v >> 16) & 1;
                o[i] = r | (g << 5) | (b5 << 10) | (a << 15);
            }
            ctx.set128(rd, from_w(o));
        }
        }
        // pmaddw
        0x1100 => {
{
            let (p0, p2) = if true {
                (prod_s(a, bb, 0) as u64, prod_s(a, bb, 2) as u64)
            } else {
                (prod_u(a, bb, 0), prod_u(a, bb, 2))
            };
            ctx.lo = (ctx.lo as u64).wrapping_add(p0) as u128;
            ctx.hi = (ctx.hi as u64).wrapping_add(p2) as u128;
            ctx.set128(rd, ctx.lo | (ctx.hi << 64));
        }
        }
        // psllvw
        0x1102 => {
{
            let (x, y) = (w(a), w(bb));
            ctx.set128(rd, from_w(std::array::from_fn(|k| { let i = k & !1; let r = y[i] << (x[i] & 31); if k & 1 == 0 { r } else { ((r as i32) >> 31) as u32 } })));
        }
        }
        // psrlvw
        0x1103 => {
{
            let (x, y) = (w(a), w(bb));
            ctx.set128(rd, from_w(std::array::from_fn(|k| { let i = k & !1; let r = y[i] >> (x[i] & 31); if k & 1 == 0 { r } else { ((r as i32) >> 31) as u32 } })));
        }
        }
        // pmsubw
        0x1104 => {
{
            let (p0, p2) = (prod_s(a, bb, 0) as u64, prod_s(a, bb, 2) as u64);
            ctx.lo = (ctx.lo as u64).wrapping_sub(p0) as u128;
            ctx.hi = (ctx.hi as u64).wrapping_sub(p2) as u128;
            ctx.set128(rd, ctx.lo | (ctx.hi << 64));
        }
        }
        // pmfhi
        0x1108 => {
{
            let v = hi128(ctx);
            ctx.set128(rd, v);
        }
        }
        // pmflo
        0x1109 => {
{
            let v = lo128(ctx);
            ctx.set128(rd, v);
        }
        }
        // pinth  (PINTEH : rd = (rt.h0, rs.h0, rt.h2, rs.h2, rt.h4, rs.h4, rt.h6, rs.h6).)
        0x110a => {
{
            let (x, y) = (h(a), h(bb));
            let mut o = [0u16; 8];
            for i in 0..4 {
                o[2 * i] = y[i];
                o[2 * i + 1] = x[i + 4];
            }
            ctx.set128(rd, from_h(o));
        }
        }
        // pmultw
        0x110c => {
{
            let p0 = prod_s(a, bb, 0);
            let p2 = prod_s(a, bb, 2);
            ctx.lo = (p0 as i32 as i64 as u64) as u128;
            ctx.hi = ((p0 >> 32) as i32 as i64 as u64) as u128;
            ctx.lo1 = (p2 as i32 as i64 as u64) as u128;
            ctx.hi1 = ((p2 >> 32) as i32 as i64 as u64) as u128;
            ctx.set128(rd, (p0 as u64 as u128) | ((p2 as u64 as u128) << 64));
        }
        }
        // pdivw
        0x110d => {
{
            let (x, y) = (w(a), w(bb));
            let (q0, r0) = pdiv_s(x[0] as i32, y[0] as i32);
            let (q2, r2) = pdiv_s(x[2] as i32, y[2] as i32);
            ctx.lo = q0 as u64 as u128;
            ctx.hi = r0 as u64 as u128;
            ctx.lo1 = q2 as u64 as u128;
            ctx.hi1 = r2 as u64 as u128;
        }
        }
        // pcpyld  (PCPYUD : rd.lo = rs.hi, rd.hi = rt.hi (ps2xRecomp : _mm_unpackhi_epi64(rs, rt)).)
        0x110e => {
ctx.set128(rd, ((a as u64 as u128) << 64) | (bb as u64 as u128))
        }
        // pmaddh (Same model as PMADDH, with subtraction: lane = even product - odd product.)
        0x1110 => {
{
            // 16x16 products accumulated in pairs into the 32 bits.
            let (x, y) = (h(a), h(bb));
            let mut o = [0u32; 4];
            for i in 0..4 {
                let lo = (x[2 * i] as i16 as i32) * (y[2 * i] as i16 as i32);
                let hi = (x[2 * i + 1] as i16 as i32) * (y[2 * i + 1] as i16 as i32);
                o[i] = (lo as u32).wrapping_add(hi as u32);
            }
            ctx.set128(rd, from_w(o));
        }
        }
        // phmadh
        0x1111 => {
{
            let (x, y) = (h(a), h(bb));
            let mut o = [0u32; 4];
            for i in 0..4 {
                let p0 = (x[2 * i] as i16 as i32) * (y[2 * i] as i16 as i32);
                let p1 = (x[2 * i + 1] as i16 as i32) * (y[2 * i + 1] as i16 as i32);
                o[i] = (p0.wrapping_add(p1)) as u32;
            }
            ctx.set128(rd, from_w(o));
        }
        }
        // pand
        0x1112 => {
ctx.set128(rd, a & bb)
        }
        // pxor
        0x1113 => {
ctx.set128(rd, a ^ bb)
        }
        // pmsubh
        0x1114 => {
{
            let (x, y) = (h(a), h(bb));
            let mut o = [0u32; 4];
            for i in 0..4 {
                let p0 = (x[2 * i] as i16 as i32) * (y[2 * i] as i16 as i32);
                let p1 = (x[2 * i + 1] as i16 as i32) * (y[2 * i + 1] as i16 as i32);
                o[i] = (p0 as u32).wrapping_sub(p1 as u32);
            }
            ctx.set128(rd, from_w(o));
        }
        }
        // phmsbh  (PMULTH: 8 products 16x16 p_k = rs.h[k]*rt.h[k] (32 bits). LO = {p0,p1,p4,p5}, HI = {p2,p3,p6,p7}; rd = {p0,p2,p4,p6}.)
        0x1115 => {
{
            let (x, y) = (h(a), h(bb));
            let mut o = [0u32; 4];
            for i in 0..4 {
                let p0 = (x[2 * i] as i16 as i32) * (y[2 * i] as i16 as i32);
                let p1 = (x[2 * i + 1] as i16 as i32) * (y[2 * i + 1] as i16 as i32);
                o[i] = (p0.wrapping_sub(p1)) as u32;
            }
            ctx.set128(rd, from_w(o));
        }
        }
        // pexeh  (PEXCH : rd.h = (h0, h2, h1, h3, h4, h6, h5, h7).)
        0x111a => {
{
            let x = h(bb);
            ctx.set128(rd, from_h([x[2], x[1], x[0], x[3], x[6], x[5], x[4], x[7]]));
        }
        }
        // prevh (PROT3W: rotation of the 3 low words, w3 unchanged.)
        0x111b => {
{
            let x = h(bb);
            ctx.set128(rd, from_h([x[3], x[2], x[1], x[0], x[7], x[6], x[5], x[4]]));
        }
        }
        // pmulth  (Integer divisions. PDIVW: lane 0 -> LO/HI (w0), lane 2 -> LO1/HI1 (w2), sign-extended.)
        0x111c => {
{
            let (x, y) = (h(a), h(bb));
            let mut p = [0u32; 8];
            for k in 0..8 {
                p[k] = ((x[k] as i16 as i32) * (y[k] as i16 as i32)) as u32;
            }
            set_lo128(ctx, from_w([p[0], p[1], p[4], p[5]]));
            set_hi128(ctx, from_w([p[2], p[3], p[6], p[7]]));
            ctx.set128(rd, from_w([p[0], p[2], p[4], p[6]]));
        }
        }
        // pdivbw  (HI/LO transfers. PMFHI/PMFLO/PMTHI/PMTLO: 128-bit transfers (high half = hi1/lo1).)
        0x111d => {
{
            let x = w(a)[0] as i32;
            let y = w(bb)[0] as i16 as i32;
            if y == 0 {
                ctx.lo = if x >= 0 { u32::MAX as u128 } else { 1 };
                ctx.hi = x as u32 as u128;
            } else {
                ctx.lo = (x / y) as u32 as u128;
                ctx.hi = (x % y) as u32 as u128;
            }
        }
        }
        // pexew  (PEXCW : rd.w = (w0, w2, w1, w3).)
        0x111e => {
{
            let x = w(bb);
            ctx.set128(rd, from_w([x[2], x[1], x[0], x[3]]));
        }
        }
        // prot3w (32-bit multiplications. Two 32x32 products: lane 0 -> LO, lane 2 -> HI; rd = {HI, LO}. PMULTW: p0 = rs.w0*rt.w0, p2 = rs.w2*rt.w2 (signed 64 bits). rd = {p0, p2}; LO/HI = low/high 32 bits of each product, sign-extended.)
        0x111f => {
{
            let x = w(bb);
            ctx.set128(rd, from_w([x[1], x[2], x[0], x[3]]));
        }
        }
        // pabsw
        0x1201 => {
ctx.set128(
            rd,
            from_w(std::array::from_fn(|i| (w(a)[i] as i32).wrapping_abs() as u32)),
        )
        }
        // pceqw
        0x1202 => {
{
            let (x, y) = (w(a), w(bb));
            ctx.set128(
                rd,
                from_w(std::array::from_fn(|i| if x[i] == y[i] { u32::MAX } else { 0 })),
            );
        }
        }
        // pminw
        0x1203 => {
ctx.set128(
            rd,
            from_w(std::array::from_fn(|i| {
                if (w(a)[i] as i32) < (w(bb)[i] as i32) {
                    w(a)[i]
                } else {
                    w(bb)[i]
                }
            })),
        )
        }
        // padsbh  (------------------------------------------------------------ MMI2)
        0x1204 => {
{
            // Low halves: subtraction; high halves: addition.
            let (x, y) = (h(a), h(bb));
            let mut o = [0u16; 8];
            o[..4].copy_from_slice(&std::array::from_fn::<u16, 4, _>(|i| {
                x[i].wrapping_sub(y[i])
            }));
            o[4..].copy_from_slice(&std::array::from_fn::<u16, 4, _>(|i| {
                x[i + 4].wrapping_add(y[i + 4])
            }));
            ctx.set128(rd, from_h(o));
        }
        }
        // pabsh
        0x1205 => {
ctx.set128(
            rd,
            from_h(std::array::from_fn(|i| (h(a)[i] as i16).wrapping_abs() as u16)),
        )
        }
        // pceqh
        0x1206 => {
{
            let (x, y) = (h(a), h(bb));
            ctx.set128(
                rd,
                from_h(std::array::from_fn(|i| if x[i] == y[i] { u16::MAX } else { 0 })),
            );
        }
        }
        // pminh
        0x1207 => {
ctx.set128(
            rd,
            from_h(std::array::from_fn(|i| {
                if (h(a)[i] as i16) < (h(bb)[i] as i16) {
                    h(a)[i]
                } else {
                    h(bb)[i]
                }
            })),
        )
        }
        // pceqb
        0x120a => {
{
            let (x, y) = (b(a), b(bb));
            ctx.set128(
                rd,
                from_b(std::array::from_fn(|i| if x[i] == y[i] { 0xff } else { 0 })),
            );
        }
        }
        // padduw  (Unsigned saturation: a - b < 0 gives 0 (1 - 2 -> 0).)
        0x1210 => {
ctx.set128(
            rd,
            from_w(std::array::from_fn(|i| {
                satu32(w(a)[i] as u64 + w(bb)[i] as u64)
            })),
        )
        }
        // psubuw
        0x1211 => {
ctx.set128(
            rd,
            from_w(std::array::from_fn(|i| w(a)[i].saturating_sub(w(bb)[i]))),
        )
        }
        // pextuw
        0x1212 => {
{
            let (x, y) = (w(a), w(bb));
            ctx.set128(rd, from_w([y[2], x[2], y[3], x[3]]));
        }
        }
        // padduh
        0x1214 => {
ctx.set128(
            rd,
            from_h(std::array::from_fn(|i| {
                satu16(h(a)[i] as i32 + h(bb)[i] as i32)
            })),
        )
        }
        // psubuh
        0x1215 => {
ctx.set128(
            rd,
            from_h(std::array::from_fn(|i| {
                satu16(h(a)[i] as i32 - h(bb)[i] as i32)
            })),
        )
        }
        // pextuh
        0x1216 => {
{
            let (x, y) = (h(a), h(bb));
            let mut o = [0u16; 8];
            for i in 0..4 {
                o[2 * i] = y[i + 4];
                o[2 * i + 1] = x[i + 4];
            }
            ctx.set128(rd, from_h(o));
        }
        }
        // paddub
        0x1218 => {
ctx.set128(
            rd,
            from_b(std::array::from_fn(|i| {
                satu8(b(a)[i] as i32 + b(bb)[i] as i32)
            })),
        )
        }
        // psubub  (Entrelacements.)
        0x1219 => {
ctx.set128(
            rd,
            from_b(std::array::from_fn(|i| {
                satu8(b(a)[i] as i32 - b(bb)[i] as i32)
            })),
        )
        }
        // pextub  (Paquetages.)
        0x121a => {
{
            let (x, y) = (b(a), b(bb));
            let mut o = [0u8; 16];
            for i in 0..8 {
                o[2 * i] = y[i + 8];
                o[2 * i + 1] = x[i + 8];
            }
            ctx.set128(rd, from_b(o));
        }
        }
        // qfsrv  (------------------------------------------------------------ MMI Accumulateurs secondaires.)
        0x121b => {
{
            // 256-bit concatenation rs:rt, right shift by SA bits.
            let shift = ctx.sa & 0x7f;
            // a (rs) occupies bits 128..255: keep the low 128 bits after the shift,
            // with rs added above rt.
            let value = if shift == 0 {
                bb
            } else if shift < 128 {
                (bb >> shift) | (a << (128 - shift))
            } else if shift < 256 {
                a >> (shift - 128)
            } else {
                0
            };
            ctx.set128(rd, value);
        }
        }
        // pmadduw
        0x1300 => {
{
            let (p0, p2) = if false {
                (prod_s(a, bb, 0) as u64, prod_s(a, bb, 2) as u64)
            } else {
                (prod_u(a, bb, 0), prod_u(a, bb, 2))
            };
            ctx.lo = (ctx.lo as u64).wrapping_add(p0) as u128;
            ctx.hi = (ctx.hi as u64).wrapping_add(p2) as u128;
            ctx.set128(rd, ctx.lo | (ctx.hi << 64));
        }
        }
        // psravw
        0x1303 => {
{
            let (x, y) = (w(a), w(bb));
            ctx.set128(
                rd,
                from_w(std::array::from_fn(|k| { let i = k & !1; let r = ((y[i] as i32) >> (x[i] & 31)) as u32; if k & 1 == 0 { r } else { ((r as i32) >> 31) as u32 } })),
            );
        }
        }
        // pmthi
        0x1308 => {
set_hi128(ctx, a)
        }
        // pmtlo
        0x1309 => {
set_lo128(ctx, a)
        }
        // pinteh  (PEXT5 / PPAC5 : conversion RGB555 <-> RGB888.)
        0x130a => {
{
            let (x, y) = (h(a), h(bb));
            let mut o = [0u16; 8];
            for i in 0..4 {
                o[2 * i] = y[2 * i];
                o[2 * i + 1] = x[2 * i];
            }
            ctx.set128(rd, from_h(o));
        }
        }
        // pmultuw
        0x130c => {
{
            let (p0, p2) = if false {
                (prod_s(a, bb, 0) as u64, prod_s(a, bb, 2) as u64)
            } else {
                (prod_u(a, bb, 0), prod_u(a, bb, 2))
            };
            ctx.lo = p0 as u128;
            ctx.hi = p2 as u128;
            ctx.set128(rd, ctx.lo | (ctx.hi << 64));
        }
        }
        // pdivuw
        0x130d => {
{
            let x = w(a)[0];
            let y = w(bb)[0];
            if y == 0 {
                ctx.lo = u32::MAX as u128;
                ctx.hi = x as u128;
            } else {
                ctx.lo = (x / y) as u128;
                ctx.hi = (x % y) as u128;
            }
        }
        }
        // pcpyud (Unary operations on rt (rs ignored), EE manual. PCPYH: low half = rt.h0 repeated, high half = rt.h4 repeated.)
        0x130e => {
ctx.set128(rd, (((bb >> 64) as u64 as u128) << 64) | ((a >> 64) as u64 as u128))
        }
        // por
        0x1312 => {
ctx.set128(rd, a | bb)
        }
        // pnor
        0x1313 => {
ctx.set128(rd, !(a | bb))
        }
        // pexch  (PEXEW : rd.w = (w2, w1, w0, w3).)
        0x131a => {
{
            let x = h(bb);
            ctx.set128(rd, from_h([x[0], x[2], x[1], x[3], x[4], x[6], x[5], x[7]]));
        }
        }
        // pcpyh  (PEXEH : rd.h = (h2, h1, h0, h3, h6, h5, h4, h7).)
        0x131b => {
{
            let y = h(bb);
            let mut o = [0u16; 8];
            for i in 0..4 {
                o[i] = y[0];
                o[i + 4] = y[4];
            }
            ctx.set128(rd, from_h(o));
        }
        }
        // pexcw (PREVH: reverses the 4 half-words of each 64-bit half.)
        0x131e => {
{
            let x = w(bb);
            ctx.set128(rd, from_w([x[0], x[2], x[1], x[3]]));
        }
        }
        _ => return false,
    }
    true
}

/// Old path: full decoding (`r5900::decode_at`) then string
/// comparison. Serves as fallback (word not covered by `exec_fast`) and as witness
/// for the equivalence test.
pub fn exec_text(ctx: &mut Ctx, word: u32) {
    let insn = decode_at(word, 0);
    let rs = insn.rs as usize;
    let rt = insn.rt as usize;
    let rd = insn.rd as usize;
    let sa = insn.sa;
    let a = ctx.vec(rs);
    let bb = ctx.vec(rt);

    match insn.mnemonic {
        // ------------------------------------------------------------ MMI0
        "paddw" => ctx.set128(rd, from_w(std::array::from_fn(|i| w(a)[i].wrapping_add(w(bb)[i])))),
        "psubw" => ctx.set128(rd, from_w(std::array::from_fn(|i| w(a)[i].wrapping_sub(w(bb)[i])))),
        "pcgtw" => ctx.set128(
            rd,
            from_w(std::array::from_fn(|i| {
                if (w(a)[i] as i32) > (w(bb)[i] as i32) {
                    u32::MAX
                } else {
                    0
                }
            })),
        ),
        "pmaxw" => ctx.set128(
            rd,
            from_w(std::array::from_fn(|i| {
                if (w(a)[i] as i32) > (w(bb)[i] as i32) {
                    w(a)[i]
                } else {
                    w(bb)[i]
                }
            })),
        ),
        "pminw" => ctx.set128(
            rd,
            from_w(std::array::from_fn(|i| {
                if (w(a)[i] as i32) < (w(bb)[i] as i32) {
                    w(a)[i]
                } else {
                    w(bb)[i]
                }
            })),
        ),
        "paddh" => ctx.set128(rd, from_h(std::array::from_fn(|i| h(a)[i].wrapping_add(h(bb)[i])))),
        "psubh" => ctx.set128(rd, from_h(std::array::from_fn(|i| h(a)[i].wrapping_sub(h(bb)[i])))),
        "pcgth" => ctx.set128(
            rd,
            from_h(std::array::from_fn(|i| {
                if (h(a)[i] as i16) > (h(bb)[i] as i16) {
                    u16::MAX
                } else {
                    0
                }
            })),
        ),
        "pmaxh" => ctx.set128(
            rd,
            from_h(std::array::from_fn(|i| {
                if (h(a)[i] as i16) > (h(bb)[i] as i16) {
                    h(a)[i]
                } else {
                    h(bb)[i]
                }
            })),
        ),
        "pminh" => ctx.set128(
            rd,
            from_h(std::array::from_fn(|i| {
                if (h(a)[i] as i16) < (h(bb)[i] as i16) {
                    h(a)[i]
                } else {
                    h(bb)[i]
                }
            })),
        ),
        "paddb" => ctx.set128(rd, from_b(std::array::from_fn(|i| b(a)[i].wrapping_add(b(bb)[i])))),
        "psubb" => ctx.set128(rd, from_b(std::array::from_fn(|i| b(a)[i].wrapping_sub(b(bb)[i])))),
        "pcgtb" => ctx.set128(
            rd,
            from_b(std::array::from_fn(|i| {
                if (b(a)[i] as i8) > (b(bb)[i] as i8) {
                    0xff
                } else {
                    0
                }
            })),
        ),

        // Signed saturations.
        "paddsw" => ctx.set128(
            rd,
            from_w(std::array::from_fn(|i| {
                sat32(w(a)[i] as i32 as i64 + w(bb)[i] as i32 as i64)
            })),
        ),
        "psubsw" => ctx.set128(
            rd,
            from_w(std::array::from_fn(|i| {
                sat32(w(a)[i] as i32 as i64 - w(bb)[i] as i32 as i64)
            })),
        ),
        "paddsh" => ctx.set128(
            rd,
            from_h(std::array::from_fn(|i| {
                sat16(h(a)[i] as i16 as i32 + h(bb)[i] as i16 as i32) as u16
            })),
        ),
        "psubsh" => ctx.set128(
            rd,
            from_h(std::array::from_fn(|i| {
                sat16(h(a)[i] as i16 as i32 - h(bb)[i] as i16 as i32) as u16
            })),
        ),
        "paddsb" => ctx.set128(
            rd,
            from_b(std::array::from_fn(|i| {
                sat8(b(a)[i] as i8 as i32 + b(bb)[i] as i8 as i32)
            })),
        ),
        "psubsb" => ctx.set128(
            rd,
            from_b(std::array::from_fn(|i| {
                sat8(b(a)[i] as i8 as i32 - b(bb)[i] as i8 as i32)
            })),
        ),

        // Unsigned saturations.
        "padduw" => ctx.set128(
            rd,
            from_w(std::array::from_fn(|i| {
                satu32(w(a)[i] as u64 + w(bb)[i] as u64)
            })),
        ),
        // Unsigned saturation: a - b < 0 gives 0 (1 - 2 -> 0).
        "psubuw" => ctx.set128(
            rd,
            from_w(std::array::from_fn(|i| w(a)[i].saturating_sub(w(bb)[i]))),
        ),
        "padduh" => ctx.set128(
            rd,
            from_h(std::array::from_fn(|i| {
                satu16(h(a)[i] as i32 + h(bb)[i] as i32)
            })),
        ),
        "psubuh" => ctx.set128(
            rd,
            from_h(std::array::from_fn(|i| {
                satu16(h(a)[i] as i32 - h(bb)[i] as i32)
            })),
        ),
        "paddub" => ctx.set128(
            rd,
            from_b(std::array::from_fn(|i| {
                satu8(b(a)[i] as i32 + b(bb)[i] as i32)
            })),
        ),
        "psubub" => ctx.set128(
            rd,
            from_b(std::array::from_fn(|i| {
                satu8(b(a)[i] as i32 - b(bb)[i] as i32)
            })),
        ),

        // Entrelacements.
        "pextlw" => {
            let (x, y) = (w(a), w(bb));
            ctx.set128(rd, from_w([y[0], x[0], y[1], x[1]]));
        }
        "pextuw" => {
            let (x, y) = (w(a), w(bb));
            ctx.set128(rd, from_w([y[2], x[2], y[3], x[3]]));
        }
        "pextlh" => {
            let (x, y) = (h(a), h(bb));
            let mut o = [0u16; 8];
            for i in 0..4 {
                o[2 * i] = y[i];
                o[2 * i + 1] = x[i];
            }
            ctx.set128(rd, from_h(o));
        }
        "pextuh" => {
            let (x, y) = (h(a), h(bb));
            let mut o = [0u16; 8];
            for i in 0..4 {
                o[2 * i] = y[i + 4];
                o[2 * i + 1] = x[i + 4];
            }
            ctx.set128(rd, from_h(o));
        }
        "pextlb" => {
            let (x, y) = (b(a), b(bb));
            let mut o = [0u8; 16];
            for i in 0..8 {
                o[2 * i] = y[i];
                o[2 * i + 1] = x[i];
            }
            ctx.set128(rd, from_b(o));
        }
        "pextub" => {
            let (x, y) = (b(a), b(bb));
            let mut o = [0u8; 16];
            for i in 0..8 {
                o[2 * i] = y[i + 8];
                o[2 * i + 1] = x[i + 8];
            }
            ctx.set128(rd, from_b(o));
        }

        // Paquetages.
        "ppacw" => {
            let (x, y) = (w(a), w(bb));
            ctx.set128(rd, from_w([y[0], y[2], x[0], x[2]]));
        }
        "ppach" => {
            let (x, y) = (h(a), h(bb));
            let mut o = [0u16; 8];
            for i in 0..4 {
                o[i] = y[2 * i];
                o[i + 4] = x[2 * i];
            }
            ctx.set128(rd, from_h(o));
        }
        "ppacb" => {
            let (x, y) = (b(a), b(bb));
            let mut o = [0u8; 16];
            for i in 0..8 {
                o[i] = y[2 * i];
                o[i + 8] = x[2 * i];
            }
            ctx.set128(rd, from_b(o));
        }
        // PINTH : rd = (rt.h0, rs.h4, rt.h1, rs.h5, rt.h2, rs.h6, rt.h3, rs.h7).
        "pinth" => {
            let (x, y) = (h(a), h(bb));
            let mut o = [0u16; 8];
            for i in 0..4 {
                o[2 * i] = y[i];
                o[2 * i + 1] = x[i + 4];
            }
            ctx.set128(rd, from_h(o));
        }
        // PINTEH : rd = (rt.h0, rs.h0, rt.h2, rs.h2, rt.h4, rs.h4, rt.h6, rs.h6).
        "pinteh" => {
            let (x, y) = (h(a), h(bb));
            let mut o = [0u16; 8];
            for i in 0..4 {
                o[2 * i] = y[2 * i];
                o[2 * i + 1] = x[2 * i];
            }
            ctx.set128(rd, from_h(o));
        }

        // PEXT5 / PPAC5 : conversion RGB555 <-> RGB888.
        "pext5" => {
            let src = w(bb);
            let mut o = [0u32; 4];
            for i in 0..4 {
                let v = src[i];
                let r = (v & 0x1f) << 3;
                let g = ((v >> 5) & 0x1f) << 6;
                let b5 = ((v >> 10) & 0x1f) << 9;
                let a = ((v >> 15) & 1) << 16;
                o[i] = r | g | b5 | a;
            }
            ctx.set128(rd, from_w(o));
        }
        "ppac5" => {
            let src = w(bb);
            let mut o = [0u32; 4];
            for i in 0..4 {
                let v = src[i];
                let r = (v >> 3) & 0x1f;
                let g = (v >> 6) & 0x1f;
                let b5 = (v >> 9) & 0x1f;
                let a = (v >> 16) & 1;
                o[i] = r | (g << 5) | (b5 << 10) | (a << 15);
            }
            ctx.set128(rd, from_w(o));
        }

        // ------------------------------------------------------------ MMI1
        "pabsw" => ctx.set128(
            rd,
            from_w(std::array::from_fn(|i| (w(a)[i] as i32).wrapping_abs() as u32)),
        ),
        "pabsh" => ctx.set128(
            rd,
            from_h(std::array::from_fn(|i| (h(a)[i] as i16).wrapping_abs() as u16)),
        ),
        "pceqw" => {
            let (x, y) = (w(a), w(bb));
            ctx.set128(
                rd,
                from_w(std::array::from_fn(|i| if x[i] == y[i] { u32::MAX } else { 0 })),
            );
        }
        "pceqh" => {
            let (x, y) = (h(a), h(bb));
            ctx.set128(
                rd,
                from_h(std::array::from_fn(|i| if x[i] == y[i] { u16::MAX } else { 0 })),
            );
        }
        "pceqb" => {
            let (x, y) = (b(a), b(bb));
            ctx.set128(
                rd,
                from_b(std::array::from_fn(|i| if x[i] == y[i] { 0xff } else { 0 })),
            );
        }
        "padsbh" => {
            // Low halves: subtraction; high halves: addition.
            let (x, y) = (h(a), h(bb));
            let mut o = [0u16; 8];
            o[..4].copy_from_slice(&std::array::from_fn::<u16, 4, _>(|i| {
                x[i].wrapping_sub(y[i])
            }));
            o[4..].copy_from_slice(&std::array::from_fn::<u16, 4, _>(|i| {
                x[i + 4].wrapping_add(y[i + 4])
            }));
            ctx.set128(rd, from_h(o));
        }

        // ------------------------------------------------------------ MMI2
        "pand" => ctx.set128(rd, a & bb),
        "por" => ctx.set128(rd, a | bb),
        "pxor" => ctx.set128(rd, a ^ bb),
        "pnor" => ctx.set128(rd, !(a | bb)),

        "pcpyld" => ctx.set128(rd, ((a as u64 as u128) << 64) | (bb as u64 as u128)),
        // PCPYUD : rd.lo = rs.hi, rd.hi = rt.hi (ps2xRecomp : _mm_unpackhi_epi64(rs, rt)).
        "pcpyud" => ctx.set128(rd, (((bb >> 64) as u64 as u128) << 64) | ((a >> 64) as u64 as u128)),
        // Unary operations on rt (rs ignored), EE manual.
        // PCPYH: low half = rt.h0 repeated, high half = rt.h4 repeated.
        "pcpyh" => {
            let y = h(bb);
            let mut o = [0u16; 8];
            for i in 0..4 {
                o[i] = y[0];
                o[i + 4] = y[4];
            }
            ctx.set128(rd, from_h(o));
        }
        // PEXEH : rd.h = (h2, h1, h0, h3, h6, h5, h4, h7).
        "pexeh" => {
            let x = h(bb);
            ctx.set128(rd, from_h([x[2], x[1], x[0], x[3], x[6], x[5], x[4], x[7]]));
        }
        // PEXCH : rd.h = (h0, h2, h1, h3, h4, h6, h5, h7).
        "pexch" => {
            let x = h(bb);
            ctx.set128(rd, from_h([x[0], x[2], x[1], x[3], x[4], x[6], x[5], x[7]]));
        }
        // PEXEW : rd.w = (w2, w1, w0, w3).
        "pexew" => {
            let x = w(bb);
            ctx.set128(rd, from_w([x[2], x[1], x[0], x[3]]));
        }
        // PEXCW : rd.w = (w0, w2, w1, w3).
        "pexcw" => {
            let x = w(bb);
            ctx.set128(rd, from_w([x[0], x[2], x[1], x[3]]));
        }
        // PREVH: reverses the 4 half-words of each 64-bit half.
        "prevh" => {
            let x = h(bb);
            ctx.set128(rd, from_h([x[3], x[2], x[1], x[0], x[7], x[6], x[5], x[4]]));
        }
        // PROT3W: rotation of the 3 low words, w3 unchanged.
        "prot3w" => {
            let x = w(bb);
            ctx.set128(rd, from_w([x[1], x[2], x[0], x[3]]));
        }

        // 32-bit multiplications.
        // Two 32x32 products: lane 0 -> LO, lane 2 -> HI; rd = {HI, LO}.
        // PMULTW: p0 = rs.w0*rt.w0, p2 = rs.w2*rt.w2 (signed 64 bits).
        // rd = {p0, p2}; LO/HI = low/high 32 bits of each product, sign-extended.
        "pmultw" => {
            let p0 = prod_s(a, bb, 0);
            let p2 = prod_s(a, bb, 2);
            ctx.lo = (p0 as i32 as i64 as u64) as u128;
            ctx.hi = ((p0 >> 32) as i32 as i64 as u64) as u128;
            ctx.lo1 = (p2 as i32 as i64 as u64) as u128;
            ctx.hi1 = ((p2 >> 32) as i32 as i64 as u64) as u128;
            ctx.set128(rd, (p0 as u64 as u128) | ((p2 as u64 as u128) << 64));
        }
        "pmultuw" => {
            let (p0, p2) = if insn.mnemonic == "pmultw" {
                (prod_s(a, bb, 0) as u64, prod_s(a, bb, 2) as u64)
            } else {
                (prod_u(a, bb, 0), prod_u(a, bb, 2))
            };
            ctx.lo = p0 as u128;
            ctx.hi = p2 as u128;
            ctx.set128(rd, ctx.lo | (ctx.hi << 64));
        }
        "pmaddw" | "pmadduw" => {
            let (p0, p2) = if insn.mnemonic == "pmaddw" {
                (prod_s(a, bb, 0) as u64, prod_s(a, bb, 2) as u64)
            } else {
                (prod_u(a, bb, 0), prod_u(a, bb, 2))
            };
            ctx.lo = (ctx.lo as u64).wrapping_add(p0) as u128;
            ctx.hi = (ctx.hi as u64).wrapping_add(p2) as u128;
            ctx.set128(rd, ctx.lo | (ctx.hi << 64));
        }
        "pmsubw" => {
            let (p0, p2) = (prod_s(a, bb, 0) as u64, prod_s(a, bb, 2) as u64);
            ctx.lo = (ctx.lo as u64).wrapping_sub(p0) as u128;
            ctx.hi = (ctx.hi as u64).wrapping_sub(p2) as u128;
            ctx.set128(rd, ctx.lo | (ctx.hi << 64));
        }
        "pmaddh" => {
            // 16x16 products accumulated in pairs into the 32 bits.
            let (x, y) = (h(a), h(bb));
            let mut o = [0u32; 4];
            for i in 0..4 {
                let lo = (x[2 * i] as i16 as i32) * (y[2 * i] as i16 as i32);
                let hi = (x[2 * i + 1] as i16 as i32) * (y[2 * i + 1] as i16 as i32);
                o[i] = (lo as u32).wrapping_add(hi as u32);
            }
            ctx.set128(rd, from_w(o));
        }
        // Same model as PMADDH, with subtraction: lane = even product - odd product.
        "pmsubh" => {
            let (x, y) = (h(a), h(bb));
            let mut o = [0u32; 4];
            for i in 0..4 {
                let p0 = (x[2 * i] as i16 as i32) * (y[2 * i] as i16 as i32);
                let p1 = (x[2 * i + 1] as i16 as i32) * (y[2 * i + 1] as i16 as i32);
                o[i] = (p0 as u32).wrapping_sub(p1 as u32);
            }
            ctx.set128(rd, from_w(o));
        }
        "phmadh" => {
            let (x, y) = (h(a), h(bb));
            let mut o = [0u32; 4];
            for i in 0..4 {
                let p0 = (x[2 * i] as i16 as i32) * (y[2 * i] as i16 as i32);
                let p1 = (x[2 * i + 1] as i16 as i32) * (y[2 * i + 1] as i16 as i32);
                o[i] = (p0.wrapping_add(p1)) as u32;
            }
            ctx.set128(rd, from_w(o));
        }
        "phmsbh" => {
            let (x, y) = (h(a), h(bb));
            let mut o = [0u32; 4];
            for i in 0..4 {
                let p0 = (x[2 * i] as i16 as i32) * (y[2 * i] as i16 as i32);
                let p1 = (x[2 * i + 1] as i16 as i32) * (y[2 * i + 1] as i16 as i32);
                o[i] = (p0.wrapping_sub(p1)) as u32;
            }
            ctx.set128(rd, from_w(o));
        }
        // PMULTH: 8 products 16x16 p_k = rs.h[k]*rt.h[k] (32 bits).
        // LO = {p0,p1,p4,p5}, HI = {p2,p3,p6,p7}; rd = {p0,p2,p4,p6}.
        "pmulth" => {
            let (x, y) = (h(a), h(bb));
            let mut p = [0u32; 8];
            for k in 0..8 {
                p[k] = ((x[k] as i16 as i32) * (y[k] as i16 as i32)) as u32;
            }
            set_lo128(ctx, from_w([p[0], p[1], p[4], p[5]]));
            set_hi128(ctx, from_w([p[2], p[3], p[6], p[7]]));
            ctx.set128(rd, from_w([p[0], p[2], p[4], p[6]]));
        }

        // Integer divisions.
        // PDIVW: lane 0 -> LO/HI (w0), lane 2 -> LO1/HI1 (w2), sign-extended.
        "pdivw" => {
            let (x, y) = (w(a), w(bb));
            let (q0, r0) = pdiv_s(x[0] as i32, y[0] as i32);
            let (q2, r2) = pdiv_s(x[2] as i32, y[2] as i32);
            ctx.lo = q0 as u64 as u128;
            ctx.hi = r0 as u64 as u128;
            ctx.lo1 = q2 as u64 as u128;
            ctx.hi1 = r2 as u64 as u128;
        }
        "pdivuw" => {
            let x = w(a)[0];
            let y = w(bb)[0];
            if y == 0 {
                ctx.lo = u32::MAX as u128;
                ctx.hi = x as u128;
            } else {
                ctx.lo = (x / y) as u128;
                ctx.hi = (x % y) as u128;
            }
        }
        "pdivbw" => {
            let x = w(a)[0] as i32;
            let y = w(bb)[0] as i16 as i32;
            if y == 0 {
                ctx.lo = if x >= 0 { u32::MAX as u128 } else { 1 };
                ctx.hi = x as u32 as u128;
            } else {
                ctx.lo = (x / y) as u32 as u128;
                ctx.hi = (x % y) as u32 as u128;
            }
        }

        // HI/LO transfers.
        // PMFHI/PMFLO/PMTHI/PMTLO: 128-bit transfers (high half = hi1/lo1).
        "pmfhi" => {
            let v = hi128(ctx);
            ctx.set128(rd, v);
        }
        "pmflo" => {
            let v = lo128(ctx);
            ctx.set128(rd, v);
        }
        "pmthi" => set_hi128(ctx, a),
        "pmtlo" => set_lo128(ctx, a),
        "pmfhl" => {
            // Lanes 2 and 3 of LO/HI: bits 64..127 (the `as u64` cast used to drop them).
            let lo = ctx.lo as u64;
            let hi = ctx.hi as u64;
            let v = match sa {
                // PMFHL.LW : {LO.W0, HI.W0, LO.W2, HI.W2}
                0x00 => from_w([
                    lo as u32,
                    hi as u32,
                    ctx.lo1 as u32,
                    ctx.hi1 as u32,
                ]),
                // PMFHL.UW
                0x01 => from_w([(lo >> 32) as u32, (hi >> 32) as u32, lo as u32, hi as u32]),
                // PMFHL.SLW
                0x02 => from_h([
                    sat16(lo as u32 as i32) as u16,
                    sat16((lo >> 32) as u32 as i32) as u16,
                    sat16(hi as u32 as i32) as u16,
                    sat16((hi >> 32) as u32 as i32) as u16,
                    0,
                    0,
                    0,
                    0,
                ]),
                // PMFHL.LH
                0x03 => from_h([
                    lo as u16,
                    (lo >> 16) as u16,
                    hi as u16,
                    (hi >> 16) as u16,
                    (lo >> 32) as u16,
                    (lo >> 48) as u16,
                    (hi >> 32) as u16,
                    (hi >> 48) as u16,
                ]),
                // PMFHL.SH
                _ => from_h([
                    sat16(lo as u32 as i32) as u16,
                    sat16((lo >> 32) as u32 as i32) as u16,
                    sat16(hi as u32 as i32) as u16,
                    sat16((hi >> 32) as u32 as i32) as u16,
                    0,
                    0,
                    0,
                    0,
                ]),
            };
            ctx.set128(rd, v);
        }
        // PMTHL.LW: LO.w0 = rs.w0, HI.w0 = rs.w1, LO.w2 = rs.w2, HI.w2 = rs.w3.
        // Words 1 and 3 of LO/HI are preserved.
        "pmthl" => {
            const W0_W2: u128 = 0xFFFF_FFFF | (0xFFFF_FFFF << 64);
            let v = w(a);
            let lo = lo128(ctx);
            let hi = hi128(ctx);
            set_lo128(ctx, (lo & !W0_W2) | (v[0] as u128) | ((v[2] as u128) << 64));
            set_hi128(ctx, (hi & !W0_W2) | (v[1] as u128) | ((v[3] as u128) << 64));
        }

        // Shifts by packets.
        "psllh" => ctx.set128(
            rd,
            from_h(std::array::from_fn(|i| {
                if sa >= 16 {
                    0
                } else {
                    ((h(bb)[i] as u32) << sa) as u16
                }
            })),
        ),
        "psrlh" => ctx.set128(
            rd,
            from_h(std::array::from_fn(|i| {
                if sa >= 16 {
                    0
                } else {
                    (h(bb)[i] >> sa) as u16
                }
            })),
        ),
        "psrah" => ctx.set128(
            rd,
            from_h(std::array::from_fn(|i| {
                if sa >= 16 {
                    if (h(bb)[i] as i16) < 0 {
                        0xffff
                    } else {
                        0
                    }
                } else {
                    ((h(bb)[i] as i16) >> sa) as u16
                }
            })),
        ),
        "psllw" => ctx.set128(
            rd,
            from_w(std::array::from_fn(|i| {
                if sa >= 32 {
                    0
                } else {
                    w(bb)[i] << sa
                }
            })),
        ),
        "psrlw" => ctx.set128(
            rd,
            from_w(std::array::from_fn(|i| {
                if sa >= 32 {
                    0
                } else {
                    w(bb)[i] >> sa
                }
            })),
        ),
        "psraw" => ctx.set128(
            rd,
            from_w(std::array::from_fn(|i| {
                if sa >= 32 {
                    if (w(bb)[i] as i32) < 0 {
                        0xffff_ffff
                    } else {
                        0
                    }
                } else {
                    ((w(bb)[i] as i32) >> sa) as u32
                }
            })),
        ),
        "psllvw" => {
            let (x, y) = (w(a), w(bb));
            ctx.set128(rd, from_w(std::array::from_fn(|k| { let i = k & !1; let r = y[i] << (x[i] & 31); if k & 1 == 0 { r } else { ((r as i32) >> 31) as u32 } })));
        }
        "psrlvw" => {
            let (x, y) = (w(a), w(bb));
            ctx.set128(rd, from_w(std::array::from_fn(|k| { let i = k & !1; let r = y[i] >> (x[i] & 31); if k & 1 == 0 { r } else { ((r as i32) >> 31) as u32 } })));
        }
        "psravw" => {
            let (x, y) = (w(a), w(bb));
            ctx.set128(
                rd,
                from_w(std::array::from_fn(|k| { let i = k & !1; let r = ((y[i] as i32) >> (x[i] & 31)) as u32; if k & 1 == 0 { r } else { ((r as i32) >> 31) as u32 } })),
            );
        }

        "qfsrv" => {
            // 256-bit concatenation rs:rt, right shift by SA bits.
            let shift = ctx.sa & 0x7f;
            // a (rs) occupies bits 128..255: keep the low 128 bits after the shift,
            // with rs added above rt.
            let value = if shift == 0 {
                bb
            } else if shift < 128 {
                (bb >> shift) | (a << (128 - shift))
            } else if shift < 256 {
                a >> (shift - 128)
            } else {
                0
            };
            ctx.set128(rd, value);
        }

        // ------------------------------------------------------------ MMI
        // Accumulateurs secondaires.
        "madd" => ctx.madd(rd, ctx.u32(rs), ctx.u32(rt)),
        "maddu" => ctx.maddu(rd, ctx.u32(rs), ctx.u32(rt)),
        "msub" => ctx.msub(rd, ctx.u32(rs), ctx.u32(rt)),
        "msubu" => ctx.msubu(rd, ctx.u32(rs), ctx.u32(rt)),
        // PLZCW: number of bits equal to bit 31, counting from bit 30.
        // 0 and 0xFFFFFFFF give 31; 1 gives 30; 0x7FFFFFFF gives 0.
        "plzcw" => {
            let x = w(a);
            ctx.set128(
                rd,
                from_w(std::array::from_fn(|i| {
                    let v = x[i];
                    let run = if v >> 31 == 1 { v.leading_ones() } else { v.leading_zeros() };
                    run - 1
                })),
            );
        }
        "mfhi1" => ctx.set64(rd, ctx.hi1 as u64),
        "mflo1" => ctx.set64(rd, ctx.lo1 as u64),
        "mthi1" => ctx.hi1 = ctx.u64(rs) as u128,
        "mtlo1" => ctx.lo1 = ctx.u64(rs) as u128,
        // Pipeline 1: same semantics as the scalar MULT/DIV/MADD (32 bits,
        // HI1/LO1 sign-extended, rd <- LO1 for MULT1/MULTU1/MADD1/MADDU1).
        "mult1" | "multu1" | "madd1" | "maddu1" => {
            let (x, y) = (ctx.u32(rs), ctx.u32(rt));
            let p = if matches!(insn.mnemonic, "mult1" | "madd1") {
                (x as i32 as i64).wrapping_mul(y as i32 as i64) as u64
            } else {
                (x as u64) * (y as u64)
            };
            let v = if matches!(insn.mnemonic, "madd1" | "maddu1") {
                let acc = ((ctx.hi1 as u32 as u64) << 32) | (ctx.lo1 as u32 as u64);
                acc.wrapping_add(p)
            } else {
                p
            };
            let (hi, lo) = crate::hilo32(v);
            ctx.hi1 = hi;
            ctx.lo1 = lo;
            ctx.set64(rd, lo as u64);
        }
        "div1" => {
            let x = ctx.u32(rs) as i32;
            let y = ctx.u32(rt) as i32;
            if y == 0 {
                ctx.lo1 = if x >= 0 { u64::MAX as u128 } else { 1 };
                ctx.hi1 = x as i64 as u64 as u128;
            } else {
                ctx.lo1 = x.wrapping_div(y) as i64 as u64 as u128;
                ctx.hi1 = x.wrapping_rem(y) as i64 as u64 as u128;
            }
        }
        "divu1" => {
            let x = ctx.u32(rs);
            let y = ctx.u32(rt);
            if y == 0 {
                ctx.lo1 = u64::MAX as u128;
                ctx.hi1 = x as i32 as i64 as u64 as u128;
            } else {
                ctx.lo1 = (x / y) as i32 as i64 as u64 as u128;
                ctx.hi1 = (x % y) as i32 as i64 as u64 as u128;
            }
        }

        other => {
            ctx.unimplemented(word);
            let _ = other;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Rewrites following the EE manual.
    #[test]
    fn corrections_manual() {
        let mut ctx = Ctx::new();
        let word_value = |f: u32, sa: u32| 0x7000_0000 | (4 << 21) | (5 << 16) | (6 << 11) | (sa << 6) | f;
        let h8 = |v: [u16; 8]| from_h(v);
        // PABSH reads rt.
        ctx.gpr[5] = h8([0xffff, 2, 0x8000, 0, 0, 0, 0, 0]);
        exec(&mut ctx, word_value(0x28, 0x05));
        assert_eq!(ctx.gpr[6], h8([1, 2, 0x7fff, 0, 0, 0, 0, 0]));
        // PEXT5 then PPAC5: round trip.
        ctx.gpr[5] = from_w([0xffff, 0x001f, 0x8000, 0x03e0]);
        exec(&mut ctx, word_value(0x08, 0x1e));
        assert_eq!(ctx.gpr[6], from_w([0x80f8_f8f8, 0xf8, 0x8000_0000, 0xf800]));
        // PMULTH then PMADDH: the double accumulation.
        ctx.gpr[4] = h8([1, 2, 3, 4, 5, 6, 7, 8]);
        ctx.gpr[5] = h8([10; 8]);
        exec(&mut ctx, word_value(0x09, 0x1c));
        exec(&mut ctx, word_value(0x09, 0x10));
        assert_eq!(ctx.gpr[6], from_w([20, 60, 100, 140]));
        // PHMADH.
        exec(&mut ctx, word_value(0x09, 0x11));
        assert_eq!(ctx.gpr[6], from_w([30, 70, 110, 150]));
    }

    /// MMI shifts: the shifted value is rt (rs is 0 for the immediate forms).
    #[test]
    fn offsets_read_rt() {
        let mut ctx = Ctx::new();
        let word_value = |rs: u32, sa: u32, f: u32| 0x7000_0000 | (rs << 21) | (5 << 16) | (6 << 11) | (sa << 6) | f;
        for fast in [true, false] {
            ctx.opt_mmi = fast;
            ctx.gpr[0] = 0;
            ctx.gpr[4] = (4u128 << 64) | 4; // quantities of lanes 0 and 2
            ctx.gpr[5] = 0x8000_0000_0000_0100_8000_0000_0000_0100;
            exec(&mut ctx, word_value(0, 4, 0x3e)); // PSRLW
            assert_eq!(ctx.gpr[6], 0x0800_0000_0000_0010_0800_0000_0000_0010);
            exec(&mut ctx, word_value(0, 4, 0x3f)); // PSRAW
            assert_eq!(ctx.gpr[6], 0xf800_0000_0000_0010_f800_0000_0000_0010);
            exec(&mut ctx, word_value(0, 4, 0x34)); // PSLLH
            assert_eq!(ctx.gpr[6], 0x0000_0000_0000_1000_0000_0000_0000_1000);
            exec(&mut ctx, word_value(4, 2, 0x09)); // PSLLVW rd, rt, rs
            assert_eq!(ctx.gpr[6], 0x0000_0000_0000_1000_0000_0000_0000_1000);
        }
    }

    /// Bit-for-bit equivalence between the fast path (integer decoding) and
    /// the old path (`decode_at` + strings), over ALL combinations of
    /// `funct` x `sa` x a set of pseudo-random operands: 64 x 32 x 8
    /// words = 16 384 encodings. Both paths start from the same state.
    #[test]
    fn decode_fast_equivalent() {
        let mut seed_value: u64 = 0x9e37_79b9_7f4a_7c15;
        let mut next_value = move || {
            seed_value ^= seed_value << 13;
            seed_value ^= seed_value >> 7;
            seed_value ^= seed_value << 17;
            seed_value
        };
        let mut ctx = Ctx::new();
        ctx.opt_mmi = true;
        let mut seen_value = 0u32;
        for funct in 0..64u32 {
            for sa in 0..32u32 {
                for pass in 0..8u32 {
                    // Varied operands: same values on both sides.
                    let mut state_value: [u128; 32] = [0; 32];
                    for g in state_value.iter_mut() {
                        *g = ((next_value() as u128) << 64) | next_value() as u128;
                    }
                    let (rs, rt, rd) = (4usize, 5usize, 6usize);
                    // SPECIAL2: opcode 0x1c occupies bits 26..31.
                    let word = 0x7000_0000 | (((rs as u32) & 31) << 21) | (((rt as u32) & 31) << 16)
                        | (((rd as u32) & 31) << 11) | (sa << 6) | funct;
                    let _ = pass;
                    // Fast path.
                    ctx.gpr = state_value;
                    ctx.hi = 0xdead_beef_0000_0001;
                    ctx.lo = 0x0123_4567_89ab_cdef;
                    ctx.hi1 = 0x1111_2222_3333_4444;
                    ctx.lo1 = 0x5555_6666_7777_8888;
                    let fast = exec_fast(&mut ctx, word);
                    let (g1, hi1, lo1, hh1, ll1) = (ctx.gpr, ctx.hi, ctx.lo, ctx.hi1, ctx.lo1);
                    // Old path (same inputs).
                    ctx.gpr = state_value;
                    ctx.hi = 0xdead_beef_0000_0001;
                    ctx.lo = 0x0123_4567_89ab_cdef;
                    ctx.hi1 = 0x1111_2222_3333_4444;
                    ctx.lo1 = 0x5555_6666_7777_8888;
                    exec_text(&mut ctx, word);
                    assert_eq!(
                        (g1, hi1, lo1, hh1, ll1),
                        (ctx.gpr, ctx.hi, ctx.lo, ctx.hi1, ctx.lo1),
                        "divergence funct=0x{funct:02x} sa=0x{sa:02x} word=0x{word:08x} fast={fast}"
                    );
                    if fast {
                        seen_value += 1;
                    }
                }
            }
        }
        // Every case of the fast path has been exercised.
        assert!(seen_value >= 101 * 8, "only {seen_value} words processed by the fast path");
    }
}
