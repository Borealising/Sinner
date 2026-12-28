//! VU0 macro instructions (COP2).
//!
//! In macro mode, VU0 is used as a vector extension of the CPU:
//! `vf` holds 32 registers of 4 floats, `vi` 16 integer registers,
//! plus the accumulator, Q and the I register.
//!
//! Conventions (aligned with `vu_translator.cpp` / `vu_translation_helpers.cpp`
//! and with the VU1 interpreter `ps2_vu1_upper.cpp` / `ps2_vu1_lower.cpp`):
//! - destination mask = bits 21..24 of the word: bit 24 (0x8) = x, 23 = y,
//!   22 = z, 21 (0x1) = w;
//! - VF0 is wired to (0,0,0,1): constant reads, writes ignored;
//! - VI0 is wired to 0: writes ignored;
//! - VMOVE, VMR32, VABS, VITOF/VFTOI, VMFIR, VMTIR, VRGET, VRNEXT write
//!   into `ft`; binary operations write into `fd` (bits 6..10);
//! - the `...a` forms and VOPMULA write the accumulator, with the same
//!   mask; VMADD/VMSUB (and their Q/I variants) do not touch it.
//!
//! The computations go through the runtime's `ps2_f*` primitives: the PS2
//! float format is not IEEE-754 (no infinity nor denormals).

use crate::Ctx;
use r5900::decode_at;

/// VF0: fixed components (0, 0, 0, 1).
const VF0: [f32; 4] = [0.0, 0.0, 0.0, 1.0];

/// Bases accepting a component suffix (`vaddx`, `vmaddaw`, ...).
const COMPONENT_BASES: [&str; 12] = [
    "vadd", "vsub", "vmul", "vmax", "vmini", "vmadd", "vmsub", "vadda", "vsuba", "vmula",
    "vmadda", "vmsuba",
];

#[inline]
fn dest_mask(word: u32) -> u8 {
    ((word >> 21) & 0xf) as u8
}

/// Component `i` (0 = x) written if the mask selects it:
/// x = bit 3, y = bit 2, z = bit 1, w = bit 0.
#[inline]
fn m(mask: u8, i: usize) -> bool {
    mask & (8 >> i) != 0
}

/// True if a component goes out of range where the host arithmetic differs from the PS2's (same test as
/// `crate::fspecial`, branch-free: the compiler does it once on the four components, SSE or NEON).
#[inline(always)]
pub fn special(v: &[f32; 4]) -> bool {
    let mut s = [0u32; 4];
    for i in 0..4 {
        let t = v[i].to_bits() & 0x7fff_ffff;
        s[i] = ((t != 0) & (t.wrapping_sub(0x0080_0000) >= 0x7f00_0000)) as u32;
    }
    (s[0] | s[1] | s[2] | s[3]) != 0
}

/// 4-float SIMD register (SSE2, the x86-64 baseline). Written by hand: from arrays, the compiler
/// mixed components and vectors (about fifty instructions per `vmul` just for the range test).
#[cfg(target_arch = "x86_64")]
pub(crate) mod simd {
    use core::arch::x86_64::*;

    // SAFETY (whole module): SSE2 is always present on x86-64; the pointers come from 16-byte references.
    #[derive(Clone, Copy)]
    pub struct V(__m128);

    /// DEST components (x = bit 3 .. w = bit 0) in the order of `movmskps` (x = bit 0 .. w = bit 3).
    const fn lanes(dest: u8) -> i32 {
        let d = dest as i32;
        ((d >> 3) & 1) | ((d >> 1) & 2) | ((d << 1) & 4) | ((d << 3) & 8)
    }

    impl V {
        #[inline(always)]
        pub fn de(t: [f32; 4]) -> V { V(unsafe { _mm_loadu_ps(t.as_ptr()) }) }
        #[inline(always)]
        pub fn tab(self) -> [f32; 4] {
            let mut t = [0f32; 4];
            unsafe { _mm_storeu_ps(t.as_mut_ptr(), self.0) };
            t
        }
        #[inline(always)]
        pub fn range(self, t: &mut [f32; 4]) { unsafe { _mm_storeu_ps(t.as_mut_ptr(), self.0) } }
        #[inline(always)]
        pub fn de_bytes(o: &[u8; 16]) -> V { V(unsafe { _mm_loadu_ps(o.as_ptr() as *const f32) }) }
        #[inline(always)]
        pub fn range_bytes(self, o: &mut [u8; 16]) { unsafe { _mm_storeu_ps(o.as_mut_ptr() as *mut f32, self.0) } }
        #[inline(always)]
        pub fn all_value(x: f32) -> V { V(unsafe { _mm_set1_ps(x) }) }
        #[inline(always)]
        pub fn plus(self, b: V) -> V { V(unsafe { _mm_add_ps(self.0, b.0) }) }
        #[inline(always)]
        pub fn less(self, b: V) -> V { V(unsafe { _mm_sub_ps(self.0, b.0) }) }
        #[inline(always)]
        pub fn times(self, b: V) -> V { V(unsafe { _mm_mul_ps(self.0, b.0) }) }
        /// `a > b ? a : b` (exact definition of `maxps`, NaN and signed zeros included).
        #[inline(always)]
        pub fn max(self, b: V) -> V { V(unsafe { _mm_max_ps(self.0, b.0) }) }
        /// `a < b ? a : b`.
        #[inline(always)]
        pub fn min(self, b: V) -> V { V(unsafe { _mm_min_ps(self.0, b.0) }) }

        /// Mask of the out-of-range components: `crate::fspecial`. SSE2 only compares on sign: everything is shifted by 2^31.
        #[inline(always)]
        fn outside_value(self) -> __m128i {
            unsafe {
                let t = _mm_and_si128(_mm_castps_si128(self.0), _mm_set1_epi32(0x7fff_ffff));
                let far = _mm_cmpgt_epi32(_mm_add_epi32(t, _mm_set1_epi32(0x7f80_0000)), _mm_set1_epi32(0xfeff_ffff_u32 as i32));
                _mm_andnot_si128(_mm_cmpeq_epi32(t, _mm_setzero_si128()), far)
            }
        }
        /// True if a WRITTEN component (DEST) of `a`, `b` or `r` is out of range.
        #[inline(always)]
        pub fn special_value<const DEST: u8>(a: V, b: V, r: V) -> bool {
            unsafe {
                let m = _mm_or_si128(_mm_or_si128(a.outside_value(), b.outside_value()), r.outside_value());
                _mm_movemask_ps(_mm_castsi128_ps(m)) & lanes(DEST) != 0
            }
        }
        /// DEST components taken from `new_value` (new), the others from `old_data` (old).
        #[inline(always)]
        pub fn blend_value<const DEST: u8>(old_data: V, new_value: V) -> V {
            unsafe {
                let d = DEST as i32;
                let m = _mm_castsi128_ps(_mm_set_epi32(-(d & 1), -((d >> 1) & 1), -((d >> 2) & 1), -((d >> 3) & 1)));
                V(_mm_or_ps(_mm_and_ps(m, new_value.0), _mm_andnot_ps(m, old_data.0)))
            }
        }
        /// Integer -> float, times `inverse` (power of 2: exact product, one rounding as with the f64 route).
        #[inline(always)]
        pub fn itof(self, inverse: f32) -> V {
            V(unsafe { _mm_mul_ps(_mm_cvtepi32_ps(_mm_castps_si128(self.0)), _mm_set1_ps(inverse)) })
        }
        /// Float times `scale_value` (scale) -> integer truncated and saturated. `cvttps` returns 0x80000000 out of range: fine only for
        /// negatives, to invert for positives (exponent 255 included, recognised by « not below 2^31 »).
        #[inline(always)]
        pub fn ftoi(self, scale_value: f32) -> V {
            unsafe {
                let f = _mm_mul_ps(self.0, _mm_set1_ps(scale_value));
                let negative_value = _mm_srai_epi32::<31>(_mm_castps_si128(self.0));
                let grand = _mm_castps_si128(_mm_cmpnlt_ps(f, _mm_set1_ps(2_147_483_648.0)));
                V(_mm_castsi128_ps(_mm_xor_si128(_mm_cvttps_epi32(f), _mm_andnot_si128(negative_value, grand))))
            }
        }
    }
}

/// 4-float SIMD register (NEON, the AArch64 baseline): same operations as the SSE2 version.
#[cfg(target_arch = "aarch64")]
pub(crate) mod simd {
    use core::arch::aarch64::*;

    // SAFETY (whole module): NEON is always present on AArch64; the pointers come from 16-byte references.
    #[derive(Clone, Copy)]
    pub struct V(float32x4_t);

    #[inline(always)]
    fn mask_value<const DEST: u8>() -> uint32x4_t {
        let v = |bit: u8| if DEST & bit != 0 { u32::MAX } else { 0 };
        let t = [v(8), v(4), v(2), v(1)];
        unsafe { vld1q_u32(t.as_ptr()) }
    }

    impl V {
        #[inline(always)]
        pub fn de(t: [f32; 4]) -> V { V(unsafe { vld1q_f32(t.as_ptr()) }) }
        #[inline(always)]
        pub fn tab(self) -> [f32; 4] {
            let mut t = [0f32; 4];
            unsafe { vst1q_f32(t.as_mut_ptr(), self.0) };
            t
        }
        #[inline(always)]
        pub fn range(self, t: &mut [f32; 4]) { unsafe { vst1q_f32(t.as_mut_ptr(), self.0) } }
        #[inline(always)]
        pub fn de_bytes(o: &[u8; 16]) -> V { V(unsafe { vreinterpretq_f32_u8(vld1q_u8(o.as_ptr())) }) }
        #[inline(always)]
        pub fn range_bytes(self, o: &mut [u8; 16]) { unsafe { vst1q_u8(o.as_mut_ptr(), vreinterpretq_u8_f32(self.0)) } }
        #[inline(always)]
        pub fn all_value(x: f32) -> V { V(unsafe { vdupq_n_f32(x) }) }
        #[inline(always)]
        pub fn plus(self, b: V) -> V { V(unsafe { vaddq_f32(self.0, b.0) }) }
        #[inline(always)]
        pub fn less(self, b: V) -> V { V(unsafe { vsubq_f32(self.0, b.0) }) }
        #[inline(always)]
        pub fn times(self, b: V) -> V { V(unsafe { vmulq_f32(self.0, b.0) }) }
        /// `a > b ? a : b` (and not `fmax`, which treats NaN and signed zeros differently).
        #[inline(always)]
        pub fn max(self, b: V) -> V { V(unsafe { vbslq_f32(vcgtq_f32(self.0, b.0), self.0, b.0) }) }
        /// `a < b ? a : b`.
        #[inline(always)]
        pub fn min(self, b: V) -> V { V(unsafe { vbslq_f32(vcltq_f32(self.0, b.0), self.0, b.0) }) }

        /// Mask of the out-of-range components: `crate::fspecial`.
        #[inline(always)]
        fn outside_value(self) -> uint32x4_t {
            unsafe {
                let t = vandq_u32(vreinterpretq_u32_f32(self.0), vdupq_n_u32(0x7fff_ffff));
                let far = vcgeq_u32(vsubq_u32(t, vdupq_n_u32(0x0080_0000)), vdupq_n_u32(0x7f00_0000));
                vandq_u32(far, vtstq_u32(t, t))
            }
        }
        /// True if a WRITTEN component (DEST) of `a`, `b` or `r` is out of range.
        #[inline(always)]
        pub fn special_value<const DEST: u8>(a: V, b: V, r: V) -> bool {
            unsafe {
                let m = vorrq_u32(vorrq_u32(a.outside_value(), b.outside_value()), r.outside_value());
                vmaxvq_u32(vandq_u32(m, mask_value::<DEST>())) != 0
            }
        }
        /// DEST components taken from `new_value` (new), the others from `old_data` (old).
        #[inline(always)]
        pub fn blend_value<const DEST: u8>(old_data: V, new_value: V) -> V {
            V(unsafe { vbslq_f32(mask_value::<DEST>(), new_value.0, old_data.0) })
        }
        /// Integer -> float, times `inverse` (power of 2: exact product, one rounding).
        #[inline(always)]
        pub fn itof(self, inverse: f32) -> V {
            V(unsafe { vmulq_f32(vcvtq_f32_s32(vreinterpretq_s32_f32(self.0)), vdupq_n_f32(inverse)) })
        }
        /// Float times `scale_value` -> integer truncated and saturated (`fcvtzs`). The host's NaN patterns (exponent 255, very
        /// large on PS2) first become infinities, which `fcvtzs` saturates; a NaN would give 0.
        #[inline(always)]
        pub fn ftoi(self, scale_value: f32) -> V {
            unsafe {
                let x = vreinterpretq_u32_f32(self.0);
                let max = vcgtq_u32(vandq_u32(x, vdupq_n_u32(0x7fff_ffff)), vdupq_n_u32(0x7f80_0000));
                let x = vbicq_u32(x, vandq_u32(max, vdupq_n_u32(0x007f_ffff)));
                let f = vmulq_f32(vreinterpretq_f32_u32(x), vdupq_n_f32(scale_value));
                V(vreinterpretq_f32_s32(vcvtq_s32_f32(f)))
            }
        }
    }
}

use simd::V;

/// `$name_value`: operation on arrays; `$native`: the same on SIMD registers, where only the written components (DEST)
/// can take the slow path (the others are discarded: any `w` now costs nothing).
macro_rules! operation_vector {
    ($name_value:ident, $native:ident, $slow:ident, $simd:ident, $scalar:path) => {
        #[inline(always)]
        pub fn $name_value(a: [f32; 4], b: [f32; 4]) -> [f32; 4] {
            $native::<0xf>(V::de(a), V::de(b)).tab()
        }
        #[inline(always)]
        fn $native<const DEST: u8>(a: V, b: V) -> V {
            let r = a.$simd(b);
            if V::special_value::<DEST>(a, b, r) {
                return $slow(a, b);
            }
            r
        }
        #[cold]
        #[inline(never)]
        fn $slow(a: V, b: V) -> V {
            let (a, b) = (a.tab(), b.tab());
            V::de([$scalar(a[0], b[0]), $scalar(a[1], b[1]), $scalar(a[2], b[2]), $scalar(a[3], b[3])])
        }
    };
}
operation_vector!(add, add_native, add_slow, plus, crate::ps2_fadd);
operation_vector!(sub, sub_native, sub_slow, less, crate::ps2_fsub);
operation_vector!(mul, mul_native, mul_slow, times, crate::ps2_fmul);

#[inline]
fn vmax(a: [f32; 4], b: [f32; 4]) -> [f32; 4] {
    [
        if a[0] > b[0] { a[0] } else { b[0] },
        if a[1] > b[1] { a[1] } else { b[1] },
        if a[2] > b[2] { a[2] } else { b[2] },
        if a[3] > b[3] { a[3] } else { b[3] },
    ]
}

#[inline]
fn vmin(a: [f32; 4], b: [f32; 4]) -> [f32; 4] {
    [
        if a[0] < b[0] { a[0] } else { b[0] },
        if a[1] < b[1] { a[1] } else { b[1] },
        if a[2] < b[2] { a[2] } else { b[2] },
        if a[3] < b[3] { a[3] } else { b[3] },
    ]
}

/// Partial cross product of VOPMULA/VOPMSUB:
/// `[fs.y*ft.z, fs.z*ft.x, fs.x*ft.y, fs.w*ft.w]`.
#[inline]
fn cross_terms(fs: [f32; 4], ft: [f32; 4]) -> [f32; 4] {
    [
        crate::ps2_fmul(fs[1], ft[2]),
        crate::ps2_fmul(fs[2], ft[0]),
        crate::ps2_fmul(fs[0], ft[1]),
        crate::ps2_fmul(fs[3], ft[3]),
    ]
}

/// Operands of VOPMULA/VOPMSUB arranged for a single product: `(fs.yzxw, ft.zxyw)`, components of `cross_terms`.
#[inline(always)]
fn cross(fs: V, ft: V) -> (V, V) {
    let (a, b) = (fs.tab(), ft.tab());
    (V::de([a[1], a[2], a[0], a[3]]), V::de([b[2], b[0], b[1], b[3]]))
}

/// Reads VF, VF0 included.
#[inline]
fn read(ctx: &Ctx, i: usize) -> [f32; 4] {
    if i & 31 == 0 {
        VF0
    } else {
        ctx.vf[i & 31]
    }
}

/// Writes `v` into `vf[reg]` according to the mask; VF0 ignores writes.
fn put(ctx: &mut Ctx, reg: usize, v: [f32; 4], mask: u8) {
    if reg & 31 == 0 {
        return;
    }
    for i in 0..4 {
        if m(mask, i) {
            ctx.vf[reg & 31][i] = v[i];
        }
    }
}

/// Writes `v` into the accumulator according to the destination mask.
fn put_acc(ctx: &mut Ctx, v: [f32; 4], mask: u8) {
    for i in 0..4 {
        if m(mask, i) {
            ctx.acc[i] = v[i];
        }
    }
}

/// Writes an integer register; VI0 is wired to 0.
fn set_vi(ctx: &mut Ctx, idx: usize, v: u16) {
    if idx & 15 != 0 {
        ctx.vi[idx & 15] = v;
    }
}

/// Suffix component (`vaddx` -> 0, ..., `vaddw` -> 3).
#[inline]
fn component_suffix(mnemonic: &str) -> Option<usize> {
    match mnemonic.as_bytes().last()? {
        b'x' => Some(0),
        b'y' => Some(1),
        b'z' => Some(2),
        b'w' => Some(3),
        _ => None,
    }
}

/// Scale factor of the conversions: `vitof4` -> 16, `vftoi12` -> 4096...
fn fixed_scale(mnemonic: &str) -> f64 {
    match &mnemonic[5..] {
        "4" => 16.0,
        "12" => 4096.0,
        "15" => 32768.0,
        _ => 1.0,
    }
}

/// Reduces an instruction to a base and its second operand:
/// broadcast component (`vaddx` -> `vadd`, `ft.x`), Q operand (`vaddq`) or I
/// (`vaddi`). The other mnemonics are returned as they are.
fn resolve(mnemonic: &'static str, b: [f32; 4], q: f32, i: f32) -> (&'static str, [f32; 4]) {
    if let Some(c) = component_suffix(mnemonic) {
        let base = &mnemonic[..mnemonic.len() - 1];
        if COMPONENT_BASES.contains(&base) {
            return (base, [b[c]; 4]);
        }
    }
    match mnemonic {
        "vaddq" => ("vadd", [q; 4]),
        "vsubq" => ("vsub", [q; 4]),
        "vmulq" => ("vmul", [q; 4]),
        "vmaddq" => ("vmadd", [q; 4]),
        "vmsubq" => ("vmsub", [q; 4]),
        "vaddaq" => ("vadda", [q; 4]),
        "vsubaq" => ("vsuba", [q; 4]),
        "vmulaq" => ("vmula", [q; 4]),
        "vmaddaq" => ("vmadda", [q; 4]),
        "vmsubaq" => ("vmsuba", [q; 4]),
        "vaddi" => ("vadd", [i; 4]),
        "vsubi" => ("vsub", [i; 4]),
        "vmuli" => ("vmul", [i; 4]),
        "vmaddi" => ("vmadd", [i; 4]),
        "vmsubi" => ("vmsub", [i; 4]),
        "vaddai" => ("vadda", [i; 4]),
        "vsubai" => ("vsuba", [i; 4]),
        "vmulai" => ("vmula", [i; 4]),
        "vmaddai" => ("vmadda", [i; 4]),
        "vmsubai" => ("vmsuba", [i; 4]),
        "vmaxi" => ("vmax", [i; 4]),
        "vminii" => ("vmini", [i; 4]),
        _ => (mnemonic, b),
    }
}

/// Clipping test of one plane (`+v` if `negative` is false, `-v` otherwise),
/// compared in integers as the VU1 interpreter does: the limit is |w|.
#[inline]
fn clip_exceeds(v: f32, negative: bool, limit: i32) -> bool {
    let mut bits = v.to_bits();
    if negative {
        bits ^= 0x8000_0000;
    }
    (bits as i32) > limit
}

/// Instruction names followed by FFX_VOPROBE (None = instruction not traced).
pub fn trace_name(word: u32) -> Option<&'static str> {
    let m = decode_at(word, 0).mnemonic;
    match m {
        "vclipw" | "vitof0" | "vitof4" | "vdiv" | "vmulax" | "vmulx" | "qmtc2" | "vmadday"
        | "vmaddaz" | "vmaddw" => Some(m),
        _ => {
            // QMTC2/QMFC2: the decoder does not always give them a name -> detection by the rs field.
            if (word >> 26) == 0x12 {
                let rs = (word >> 21) & 0x1f;
                if rs == 0x04 {
                    return Some("qmtc2");
                }
                if rs == 0x03 {
                    return Some("qmfc2");
                }
            }
            None
        }
    }
}


// ---------------------------------------------------------------------------
// Hot path: integer decoding.
//
// Measurement (working notes § 1.c): `vu::exec` = 20% of the main thread.
// The old code built a complete `Insn` (`r5900::decode_at`) then
// compared mnemonic strings, for each
// VU0 macro instruction. Here we read the fields of the machine word directly:
// `funct` (special1) or `(sa << 2) | (funct & 3)` (special2) give a compact
// integer code `(operation << 3) | operand selection`, and execution is a
// `match` on these codes. Same table as `vu_special1`/`vu_special2` of
// r5900; the equivalence is checked by the test `decode_fast_equivalent`,
// which runs both implementations on all the encodings and compares the
// Ctx state (vf, vi, acc, q, flags, unimplemented counter).
// ---------------------------------------------------------------------------

/// Selection of the secondary operand `t` (cf. `resolve` of the text path).
const S_X: u8 = 0; // composante b[x] diffusee
const S_Y: u8 = 1;
const S_Z: u8 = 2;
const S_W: u8 = 3;
const S_Q: u8 = 4; // Q diffusee
const S_I: u8 = 5; // I diffusee
const S_VEC: u8 = 6; // full ft vector

const O_NONE: u16 = 0; // not covered -> text path
const O_ADD: u16 = 1;
const O_SUB: u16 = 2;
const O_MADD: u16 = 3;
const O_MSUB: u16 = 4;
const O_MAX: u16 = 5;
const O_MINI: u16 = 6;
const O_MUL: u16 = 7;
const O_ADDA: u16 = 8;
const O_SUBA: u16 = 9;
const O_MADDA: u16 = 10;
const O_MSUBA: u16 = 11;
const O_MULA: u16 = 12;
const O_VOPMULA: u16 = 13;
const O_VOPMSUB: u16 = 14;
const O_NOP: u16 = 15;
const O_MOVE: u16 = 16;
const O_MR32: u16 = 17;
const O_ABS: u16 = 18;
const O_ITOF: u16 = 19; // sel = 0/1/2/3 -> /1, /16, /4096, /32768
const O_FTOI: u16 = 20;
const O_VMTIR: u16 = 21;
const O_VMFIR: u16 = 22;
const O_VDIV: u16 = 23;
const O_VSQRT: u16 = 24;
const O_VRSQRT: u16 = 25;
const O_VCLIPW: u16 = 26;
const O_VIADD: u16 = 27;
const O_VISUB: u16 = 28;
const O_VIADDI: u16 = 29;
const O_VIAND: u16 = 30;
const O_VIOR: u16 = 31;
const O_VRINIT: u16 = 32;
const O_VRXOR: u16 = 33;
const O_VRNEXT: u16 = 34;
const O_VRGET: u16 = 35;

#[inline(always)]
const fn enc(op: u16, sel: u8) -> u16 {
    (op << 3) | sel as u16
}

/// SPECIAL1 (`funct`), table identical to `r5900::vu_special1`.
#[inline(always)]
fn decode_special1(funct: u32) -> u16 {
    match funct {
        // 0x00..0x1b : vadd/vsub/vmadd/vmsub/vmax/vmini/vmul + composante x..w
        0x00..=0x1b => enc(O_ADD + (funct >> 2) as u16, (funct & 3) as u8),
        0x1c => enc(O_MUL, S_Q),
        0x1d => enc(O_MAX, S_I),
        0x1e => enc(O_MUL, S_I),
        0x1f => enc(O_MINI, S_I),
        0x20 => enc(O_ADD, S_Q),
        0x21 => enc(O_MADD, S_Q),
        0x22 => enc(O_ADD, S_I),
        0x23 => enc(O_MADD, S_I),
        0x24 => enc(O_SUB, S_Q),
        0x25 => enc(O_MSUB, S_Q),
        0x26 => enc(O_SUB, S_I),
        0x27 => enc(O_MSUB, S_I),
        0x28 => enc(O_ADD, S_VEC),
        0x29 => enc(O_MADD, S_VEC),
        0x2a => enc(O_MUL, S_VEC),
        0x2b => enc(O_MAX, S_VEC),
        0x2c => enc(O_SUB, S_VEC),
        0x2d => enc(O_MSUB, S_VEC),
        0x2e => enc(O_VOPMSUB, S_VEC),
        0x2f => enc(O_MINI, S_VEC),
        0x30 => enc(O_VIADD, 0),
        0x31 => enc(O_VISUB, 0),
        0x32 => enc(O_VIADDI, 0),
        0x34 => enc(O_VIAND, 0),
        0x35 => enc(O_VIOR, 0),
        // 0x33, 0x36..0x3b (dont vcallms/vcallmsr) : non couvertes.
        _ => O_NONE,
    }
}

/// SPECIAL2 (`(sa << 2) | (funct & 3)`), table identical to `r5900::vu_special2`.
#[inline(always)]
fn decode_special2(idx: u32) -> u16 {
    match idx {
        0x00..=0x0f => enc(O_ADDA + (idx >> 2) as u16, (idx & 3) as u8),
        0x10..=0x13 => enc(O_ITOF, (idx & 3) as u8),
        0x14..=0x17 => enc(O_FTOI, (idx & 3) as u8),
        0x18..=0x1b => enc(O_MULA, (idx & 3) as u8),
        0x1c => enc(O_MULA, S_Q),
        0x1d => enc(O_ABS, 0),
        0x1e => enc(O_MULA, S_I),
        0x1f => enc(O_VCLIPW, S_VEC),
        0x20 => enc(O_ADDA, S_Q),
        0x21 => enc(O_MADDA, S_Q),
        0x22 => enc(O_ADDA, S_I),
        0x23 => enc(O_MADDA, S_I),
        0x24 => enc(O_SUBA, S_Q),
        0x25 => enc(O_MSUBA, S_Q),
        0x26 => enc(O_SUBA, S_I),
        0x27 => enc(O_MSUBA, S_I),
        0x28 => enc(O_ADDA, S_VEC),
        0x29 => enc(O_MADDA, S_VEC),
        0x2a => enc(O_MULA, S_VEC),
        0x2c => enc(O_SUBA, S_VEC),
        0x2d => enc(O_MSUBA, S_VEC),
        0x2e => enc(O_VOPMULA, S_VEC),
        0x2f => enc(O_NOP, 0),
        0x30 => enc(O_MOVE, 0),
        0x31 => enc(O_MR32, 0),
        0x38 => enc(O_VDIV, S_VEC),
        0x39 => enc(O_VSQRT, S_VEC),
        0x3a => enc(O_VRSQRT, S_VEC),
        0x3b => enc(O_NOP, 0), // vwaitq
        0x3c => enc(O_VMTIR, 0),
        0x3d => enc(O_VMFIR, 0),
        0x40 => enc(O_VRNEXT, 0),
        0x41 => enc(O_VRGET, 0),
        0x42 => enc(O_VRINIT, 0),
        0x43 => enc(O_VRXOR, 0),
        // 0x32, 0x33, 0x34..0x37 (VU0 memory), 0x3e/0x3f, > 0x43.
        _ => O_NONE,
    }
}

/// Executes a VU0 macro instruction.
#[inline]
pub fn exec(ctx: &mut Ctx, word: u32) {
    // Switch (isolation rule): FFX_OPT_VU=0 returns to the old
    // text decoder, identically, for a back-to-back run in game.
    if !ctx.opt_vu {
        return exec_text(ctx, word);
    }
    if (word >> 26) != 0x12 {
        return exec_text(ctx, word);
    }
    let funct = word & 0x3f;
    // The text decoder only recognises a macro instruction for rs >= 0x10.
    if ((word >> 21) & 0x1f) < 0x10 {
        return exec_text(ctx, word);
    }
    let code = if funct >= 0x3c {
        decode_special2(((word >> 6) & 0x1f) * 4 + (funct & 3))
    } else {
        decode_special1(funct)
    };
    if code == 0 {
        return exec_text(ctx, word);
    }
    apply(ctx, word, code)
}

/// Common body of the decoded operations: same semantics as the `match` of the
/// text path, arm by arm.
#[inline]
fn apply(ctx: &mut Ctx, word: u32, code: u16) {
    let op = code >> 3;
    let sel = (code & 7) as u8;
    let fd = ((word >> 6) & 0x1f) as usize;
    let fs = ((word >> 11) & 0x1f) as usize;
    let ft = ((word >> 16) & 0x1f) as usize;
    let mask = dest_mask(word);

    if op == O_NOP {
        return;
    }
    let a = read(ctx, fs);
    let b = read(ctx, ft);
    let acc = ctx.acc;
    let t = match sel {
        S_Q => [ctx.q; 4],
        S_I => [ctx.vu_i; 4],
        S_VEC => b,
        c => [b[c as usize]; 4],
    };

    match op {
        O_ADD => put(ctx, fd, add(a, t), mask),
        O_SUB => put(ctx, fd, sub(a, t), mask),
        O_MUL => put(ctx, fd, mul(a, t), mask),
        O_MAX => put(ctx, fd, vmax(a, t), mask),
        O_MINI => put(ctx, fd, vmin(a, t), mask),
        O_MADD => put(ctx, fd, add(acc, mul(a, t)), mask),
        O_MSUB => put(ctx, fd, sub(acc, mul(a, t)), mask),

        O_ADDA => put_acc(ctx, add(a, t), mask),
        O_SUBA => put_acc(ctx, sub(a, t), mask),
        O_MULA => put_acc(ctx, mul(a, t), mask),
        O_MADDA => put_acc(ctx, add(acc, mul(a, t)), mask),
        O_MSUBA => put_acc(ctx, sub(acc, mul(a, t)), mask),

        O_VOPMULA => {
            let p = cross_terms(a, b);
            for i in 0..3 {
                if m(mask, i) {
                    ctx.acc[i] = p[i];
                }
            }
        }
        O_VOPMSUB => put(ctx, fd, sub(acc, cross_terms(a, b)), mask),

        O_MOVE => put(ctx, ft, a, mask),
        O_MR32 => put(ctx, ft, [a[1], a[2], a[3], a[0]], mask),
        O_ABS => put(ctx, ft, [a[0].abs(), a[1].abs(), a[2].abs(), a[3].abs()], mask),

        O_ITOF => {
            let div = SCALES[sel as usize];
            let r = a.map(|x| crate::ps2_from_double(x.to_bits() as i32 as f64 / div));
            put(ctx, ft, r, mask);
        }
        O_FTOI => {
            let scale = SCALES[sel as usize];
            let r = a.map(|x| {
                let v = (crate::ps2_to_double(x) * scale).clamp(i32::MIN as f64, i32::MAX as f64);
                f32::from_bits(v as i32 as u32)
            });
            put(ctx, ft, r, mask);
        }

        O_VMTIR => {
            let c = ((word >> 21) & 3) as usize;
            set_vi(ctx, ft, (a[c].to_bits() & 0xffff) as u16);
        }
        O_VMFIR => {
            let bits = ctx.vi[fs & 15] as i16 as i32 as u32;
            put(ctx, ft, [f32::from_bits(bits); 4], mask);
        }

        O_VDIV => {
            let l = ((word >> 21) & 3) as usize;
            let r = ((word >> 23) & 3) as usize;
            ctx.q = crate::ps2_fdiv(a[l], b[r]);
        }
        O_VSQRT => {
            let r = ((word >> 23) & 3) as usize;
            ctx.q = crate::ps2_fsqrt(b[r]);
        }
        O_VRSQRT => {
            let l = ((word >> 21) & 3) as usize;
            let r = ((word >> 23) & 3) as usize;
            ctx.q = crate::ps2_frsqrt(a[l], b[r]);
        }

        O_VCLIPW => {
            let wb = b[3].to_bits();
            let limit: i32 = if wb & 0x7f80_0000 != 0 {
                (wb & 0x7fff_ffff) as i32
            } else {
                0x007f_ffff
            };
            let mut flags = 0u32;
            for i in 0..3 {
                if clip_exceeds(a[i], false, limit) {
                    flags |= 1 << (2 * i);
                }
                if clip_exceeds(a[i], true, limit) {
                    flags |= 2 << (2 * i);
                }
            }
            ctx.vu_clip = ((ctx.vu_clip << 6) | flags) & 0x00ff_ffff;
        }

        O_VIADD => {
            let v = ctx.vi[fs & 15].wrapping_add(ctx.vi[ft & 15]);
            set_vi(ctx, fd, v);
        }
        O_VISUB => {
            let v = ctx.vi[fs & 15].wrapping_sub(ctx.vi[ft & 15]);
            set_vi(ctx, fd, v);
        }
        O_VIADDI => {
            let imm = ((word >> 6) & 0x1f) as u16;
            let imm = if imm & 0x10 != 0 { imm | 0xffe0 } else { imm };
            let v = ctx.vi[fs & 15].wrapping_add(imm);
            set_vi(ctx, ft, v);
        }
        O_VIAND => {
            let v = ctx.vi[fs & 15] & ctx.vi[ft & 15];
            set_vi(ctx, fd, v);
        }
        O_VIOR => {
            let v = ctx.vi[fs & 15] | ctx.vi[ft & 15];
            set_vi(ctx, fd, v);
        }

        O_VRINIT => {
            let c = ((word >> 21) & 3) as usize;
            ctx.vu_r = 0x3f80_0000 | (a[c].to_bits() & 0x007f_ffff);
        }
        O_VRXOR => {
            let c = ((word >> 21) & 3) as usize;
            ctx.vu_r = 0x3f80_0000 | ((ctx.vu_r ^ a[c].to_bits()) & 0x007f_ffff);
        }
        O_VRNEXT => {
            let r = ctx.vu_r;
            let x = (r >> 4) & 1;
            let y = (r >> 22) & 1;
            ctx.vu_r = (((r << 1) ^ x ^ y) & 0x007f_ffff) | 0x3f80_0000;
            put(ctx, ft, [f32::from_bits(ctx.vu_r); 4], mask);
        }
        O_VRGET => put(ctx, ft, [f32::from_bits(ctx.vu_r); 4], mask),

        // O_NONE never arrives here (executed by exec_text).
        _ => exec_text(ctx, word),
    }
}

/// Scale factors of the VITOF/VFTOI conversions (`fixed_scale` of the text path).
static SCALES: [f64; 4] = [1.0, 16.0, 4096.0, 32768.0];
/// The same and their inverses in f32 (powers of 2, hence exact) for the SIMD path.
const SCALES_F32: [f32; 4] = [1.0, 16.0, 4096.0, 32768.0];
const INVERSES_F32: [f32; 4] = [1.0, 1.0 / 16.0, 1.0 / 4096.0, 1.0 / 32768.0];

// ---------------------------------------------------------------------------
// SPECIALISED NATIVE path, emitted inline by ps2-emit.
//
// Role: execute a VU0 macro instruction (COP2) WITHOUT decoding at run time.
// Inputs: the destination mask (bits 21..24 of the COP2 word) is a const generic
//   parameter `DEST`; the registers fd/fs/ft are immediate arguments
//   (respectively the sa/rd/rt fields of the word). The operation and the second-operand selector
//   are also const generics, fixed by the emitted method
//   (`vu_vadd`, `vu_vmulq`, ...).
// Outputs: VU0 state (`vf`, `vi`, `acc`, `q`, `vu_i`, `vu_r`, `vu_clip`) identical
//   bit for bit to that of `vu_macro` / `exec` / `exec_text`.
// Origin: same tables as `decode_special1`/`decode_special2` above
//   and as `r5900::vu_special1`/`vu_special2` (COP2 opcodes `0x12xxxxxx`); same
//   `ps2_f*` primitives as the interpreter (`vu_translation_helpers.cpp`).
//
// Switch: `ps2-emit` reads `FFX_VU0_NATIVE` (default 1); at 0 it re-emits
//   the generic call `ctx.vu_macro(word)`. The body of the methods below does not
//   depend on any environment variable: once emitted, they always run.
//   The identity is proven by the test `native_equivalent_interpreter`.
// ---------------------------------------------------------------------------

/// Writes a vector into `vf[reg]` with a CONSTANT mask. Always a 16-byte write: per-component writes
/// would force the next vector read to wait for them to reach memory.
#[inline(always)]
fn put_native<const DEST: u8>(ctx: &mut Ctx, reg: usize, v: V) {
    if reg & 31 == 0 {
        return; // VF0: writes ignored.
    }
    let dest = &mut ctx.vf[reg & 31];
    V::blend_value::<DEST>(V::de(*dest), v).range(dest);
}

/// Writes a vector into ACC with a CONSTANT mask.
#[inline(always)]
fn put_acc_native<const DEST: u8>(ctx: &mut Ctx, v: V) {
    V::blend_value::<DEST>(V::de(ctx.acc), v).range(&mut ctx.acc);
}

/// Single body of the native path: `apply` with `op`, `sel` and `DEST` constant.
/// The fields extracted from the word at run time (`l`, `r`, `c`, `imm`) are recomputed
/// from `DEST` (which IS the rs field of the word) and from `fd` (which IS the sa field).
#[inline(always)]
fn apply_native<const DEST: u8, const OP: u16, const SEL: u8>(
    ctx: &mut Ctx,
    fd: usize,
    fs: usize,
    ft: usize,
) {
    let a = read(ctx, fs);
    let b = read(ctx, ft);
    let (va, acc) = (V::de(a), V::de(ctx.acc));
    let t = match SEL {
        S_Q => V::all_value(ctx.q),
        S_I => V::all_value(ctx.vu_i),
        S_VEC => V::de(b),
        c => V::all_value(b[c as usize]),
    };

    match OP {
        O_ADD => put_native::<DEST>(ctx, fd, add_native::<DEST>(va, t)),
        O_SUB => put_native::<DEST>(ctx, fd, sub_native::<DEST>(va, t)),
        O_MUL => put_native::<DEST>(ctx, fd, mul_native::<DEST>(va, t)),
        O_MAX => put_native::<DEST>(ctx, fd, va.max(t)),
        O_MINI => put_native::<DEST>(ctx, fd, va.min(t)),
        O_MADD => put_native::<DEST>(ctx, fd, add_native::<DEST>(acc, mul_native::<DEST>(va, t))),
        O_MSUB => put_native::<DEST>(ctx, fd, sub_native::<DEST>(acc, mul_native::<DEST>(va, t))),

        O_ADDA => put_acc_native::<DEST>(ctx, add_native::<DEST>(va, t)),
        O_SUBA => put_acc_native::<DEST>(ctx, sub_native::<DEST>(va, t)),
        O_MULA => put_acc_native::<DEST>(ctx, mul_native::<DEST>(va, t)),
        O_MADDA => put_acc_native::<DEST>(ctx, add_native::<DEST>(acc, mul_native::<DEST>(va, t))),
        O_MSUBA => put_acc_native::<DEST>(ctx, sub_native::<DEST>(acc, mul_native::<DEST>(va, t))),

        // VOPMULA: ACC.w is kept; only x, y, z are written.
        O_VOPMULA => {
            let (x, y) = cross(va, V::de(b));
            let p = V::blend_value::<DEST>(acc, mul_native::<DEST>(x, y));
            put_acc_native::<0xe>(ctx, p);
        }
        O_VOPMSUB => {
            let (x, y) = cross(va, V::de(b));
            put_native::<DEST>(ctx, fd, sub_native::<DEST>(acc, mul_native::<DEST>(x, y)));
        }

        O_MOVE => put_native::<DEST>(ctx, ft, va),
        O_MR32 => put_native::<DEST>(ctx, ft, V::de([a[1], a[2], a[3], a[0]])),
        O_ABS => put_native::<DEST>(ctx, ft, V::de([a[0].abs(), a[1].abs(), a[2].abs(), a[3].abs()])),

        // SEL = 0..3 is the scale index (vitof4 -> 16, vftoi12 -> 4096...).
        O_ITOF => put_native::<DEST>(ctx, ft, va.itof(INVERSES_F32[SEL as usize & 3])),
        O_FTOI => put_native::<DEST>(ctx, ft, va.ftoi(SCALES_F32[SEL as usize & 3])),

        O_VMTIR => {
            let c = (DEST & 3) as usize;
            set_vi(ctx, ft, (a[c].to_bits() & 0xffff) as u16);
        }
        O_VMFIR => {
            let bits = ctx.vi[fs & 15] as i16 as i32 as u32;
            put_native::<DEST>(ctx, ft, V::all_value(f32::from_bits(bits)));
        }

        // DIV/SQRT: l = bits 21-22 of rs, r = bits 23-24 of rs = DEST.
        O_VDIV => {
            let l = (DEST & 3) as usize;
            let r = ((DEST >> 2) & 3) as usize;
            ctx.q = crate::ps2_fdiv(a[l], b[r]);
        }
        O_VSQRT => {
            let r = ((DEST >> 2) & 3) as usize;
            ctx.q = crate::ps2_fsqrt(b[r]);
        }
        O_VRSQRT => {
            let l = (DEST & 3) as usize;
            let r = ((DEST >> 2) & 3) as usize;
            ctx.q = crate::ps2_frsqrt(a[l], b[r]);
        }

        O_VCLIPW => {
            let wb = b[3].to_bits();
            let limit: i32 = if wb & 0x7f80_0000 != 0 {
                (wb & 0x7fff_ffff) as i32
            } else {
                0x007f_ffff
            };
            let mut flags = 0u32;
            for i in 0..3 {
                if clip_exceeds(a[i], false, limit) { flags |= 1 << (2 * i); }
                if clip_exceeds(a[i], true, limit) { flags |= 2 << (2 * i); }
            }
            ctx.vu_clip = ((ctx.vu_clip << 6) | flags) & 0x00ff_ffff;
        }

        O_VIADD => {
            let v = ctx.vi[fs & 15].wrapping_add(ctx.vi[ft & 15]);
            set_vi(ctx, fd, v);
        }
        O_VISUB => {
            let v = ctx.vi[fs & 15].wrapping_sub(ctx.vi[ft & 15]);
            set_vi(ctx, fd, v);
        }
        O_VIADDI => {
            let imm = fd as u16; // fd = sa field = 5-bit signed immediate.
            let imm = if imm & 0x10 != 0 { imm | 0xffe0 } else { imm };
            let v = ctx.vi[fs & 15].wrapping_add(imm);
            set_vi(ctx, ft, v);
        }
        O_VIAND => {
            let v = ctx.vi[fs & 15] & ctx.vi[ft & 15];
            set_vi(ctx, fd, v);
        }
        O_VIOR => {
            let v = ctx.vi[fs & 15] | ctx.vi[ft & 15];
            set_vi(ctx, fd, v);
        }

        O_VRINIT => {
            let c = (DEST & 3) as usize;
            ctx.vu_r = 0x3f80_0000 | (a[c].to_bits() & 0x007f_ffff);
        }
        O_VRXOR => {
            let c = (DEST & 3) as usize;
            ctx.vu_r = 0x3f80_0000 | ((ctx.vu_r ^ a[c].to_bits()) & 0x007f_ffff);
        }
        O_VRNEXT => {
            let r = ctx.vu_r;
            let x = (r >> 4) & 1;
            let y = (r >> 22) & 1;
            ctx.vu_r = (((r << 1) ^ x ^ y) & 0x007f_ffff) | 0x3f80_0000;
            put_native::<DEST>(ctx, ft, V::all_value(f32::from_bits(ctx.vu_r)));
        }
        O_VRGET => put_native::<DEST>(ctx, ft, V::all_value(f32::from_bits(ctx.vu_r))),

        O_NOP => {}
        _ => unreachable!("VU0 operation not covered by the native path"),
    }
}

/// Generates, for each VU0 mnemonic covered, a specialised method `Ctx::vu_<mnemonic>`,
/// plus the test dispatch that allows comparing each method
/// with the interpreter for any `DEST` (0..15).
///
/// The generator `ps2-emit` emits exactly `c.vu_<mnemonic>::<DEST>(fd, fs, ft)`,
/// so the table below is the single source of truth for both sides.
macro_rules! seen_native_methods {
    ($( $mn:literal => $meth:ident : ($op:expr, $sel:expr) ; )*) => {
        impl Ctx {
            $(
                #[doc = concat!("VU0 native `", $mn, "` : ", stringify!($op), "/", stringify!($sel), ".")]
                #[doc = "Role: COP2 macro instruction decoded at generation time."]
                #[doc = "Inputs: DEST = mask bits 21..24; fd/fs/ft = sa/rd/rt fields."]
                #[doc = "Outputs: VU0 state identical to the bit at `vu_macro`."]
                #[doc = "Origin: r5900::vu_special1/vu_special2, vu::apply."]
                #[inline(always)]
                pub fn $meth<const DEST: u8>(&mut self, fd: usize, fs: usize, ft: usize) {
                    apply_native::<DEST, $op, $sel>(self, fd, fs, ft)
                }
            )*
        }

        /// Test dispatch: applies the native method matching the mnemonic.
        #[cfg(test)]
        fn native_per_mnemonic<const DEST: u8>(
            ctx: &mut Ctx,
            mnemonic: &str,
            fd: usize,
            fs: usize,
            ft: usize,
        ) {
            match mnemonic {
                $( $mn => ctx.$meth::<DEST>(fd, fs, ft), )*
                _ => panic!("VU0 mnemonic without a native method: {mnemonic}"),
            }
        }
    };
}

seen_native_methods! {
    // ---- SPECIAL1 (funct < 0x3c): components x/y/z/w then Q/I/vector ----
    "vaddx" => vu_vaddx : (O_ADD, S_X);   "vaddy" => vu_vaddy : (O_ADD, S_Y);
    "vaddz" => vu_vaddz : (O_ADD, S_Z);   "vaddw" => vu_vaddw : (O_ADD, S_W);
    "vsubx" => vu_vsubx : (O_SUB, S_X);   "vsuby" => vu_vsuby : (O_SUB, S_Y);
    "vsubz" => vu_vsubz : (O_SUB, S_Z);   "vsubw" => vu_vsubw : (O_SUB, S_W);
    "vmaddx" => vu_vmaddx : (O_MADD, S_X); "vmaddy" => vu_vmaddy : (O_MADD, S_Y);
    "vmaddz" => vu_vmaddz : (O_MADD, S_Z); "vmaddw" => vu_vmaddw : (O_MADD, S_W);
    "vmsubx" => vu_vmsubx : (O_MSUB, S_X); "vmsuby" => vu_vmsuby : (O_MSUB, S_Y);
    "vmsubz" => vu_vmsubz : (O_MSUB, S_Z); "vmsubw" => vu_vmsubw : (O_MSUB, S_W);
    "vmaxx" => vu_vmaxx : (O_MAX, S_X);   "vmaxy" => vu_vmaxy : (O_MAX, S_Y);
    "vmaxz" => vu_vmaxz : (O_MAX, S_Z);   "vmaxw" => vu_vmaxw : (O_MAX, S_W);
    "vminix" => vu_vminix : (O_MINI, S_X); "vminiy" => vu_vminiy : (O_MINI, S_Y);
    "vminiz" => vu_vminiz : (O_MINI, S_Z); "vminiw" => vu_vminiw : (O_MINI, S_W);
    "vmulx" => vu_vmulx : (O_MUL, S_X);   "vmuly" => vu_vmuly : (O_MUL, S_Y);
    "vmulz" => vu_vmulz : (O_MUL, S_Z);   "vmulw" => vu_vmulw : (O_MUL, S_W);
    "vmulq" => vu_vmulq : (O_MUL, S_Q);   "vmaxi" => vu_vmaxi : (O_MAX, S_I);
    "vmuli" => vu_vmuli : (O_MUL, S_I);   "vminii" => vu_vminii : (O_MINI, S_I);
    "vaddq" => vu_vaddq : (O_ADD, S_Q);   "vmaddq" => vu_vmaddq : (O_MADD, S_Q);
    "vaddi" => vu_vaddi : (O_ADD, S_I);   "vmaddi" => vu_vmaddi : (O_MADD, S_I);
    "vsubq" => vu_vsubq : (O_SUB, S_Q);   "vmsubq" => vu_vmsubq : (O_MSUB, S_Q);
    "vsubi" => vu_vsubi : (O_SUB, S_I);   "vmsubi" => vu_vmsubi : (O_MSUB, S_I);
    "vadd" => vu_vadd : (O_ADD, S_VEC);   "vmadd" => vu_vmadd : (O_MADD, S_VEC);
    "vmul" => vu_vmul : (O_MUL, S_VEC);   "vmax" => vu_vmax : (O_MAX, S_VEC);
    "vsub" => vu_vsub : (O_SUB, S_VEC);   "vmsub" => vu_vmsub : (O_MSUB, S_VEC);
    "vopmsub" => vu_vopmsub : (O_VOPMSUB, S_VEC);
    "vmini" => vu_vmini : (O_MINI, S_VEC);
    "viadd" => vu_viadd : (O_VIADD, 0);   "visub" => vu_visub : (O_VISUB, 0);
    "viaddi" => vu_viaddi : (O_VIADDI, 0);
    "viand" => vu_viand : (O_VIAND, 0);   "vior" => vu_vior : (O_VIOR, 0);

    // ---- SPECIAL2 (funct >= 0x3c): accumulator forms, conversions, misc ----
    "vaddax" => vu_vaddax : (O_ADDA, S_X); "vadday" => vu_vadday : (O_ADDA, S_Y);
    "vaddaz" => vu_vaddaz : (O_ADDA, S_Z); "vaddaw" => vu_vaddaw : (O_ADDA, S_W);
    "vsubax" => vu_vsubax : (O_SUBA, S_X); "vsubay" => vu_vsubay : (O_SUBA, S_Y);
    "vsubaz" => vu_vsubaz : (O_SUBA, S_Z); "vsubaw" => vu_vsubaw : (O_SUBA, S_W);
    "vmaddax" => vu_vmaddax : (O_MADDA, S_X); "vmadday" => vu_vmadday : (O_MADDA, S_Y);
    "vmaddaz" => vu_vmaddaz : (O_MADDA, S_Z); "vmaddaw" => vu_vmaddaw : (O_MADDA, S_W);
    "vmsubax" => vu_vmsubax : (O_MSUBA, S_X); "vmsubay" => vu_vmsubay : (O_MSUBA, S_Y);
    "vmsubaz" => vu_vmsubaz : (O_MSUBA, S_Z); "vmsubaw" => vu_vmsubaw : (O_MSUBA, S_W);
    "vitof0" => vu_vitof0 : (O_ITOF, 0);   "vitof4" => vu_vitof4 : (O_ITOF, 1);
    "vitof12" => vu_vitof12 : (O_ITOF, 2); "vitof15" => vu_vitof15 : (O_ITOF, 3);
    "vftoi0" => vu_vftoi0 : (O_FTOI, 0);   "vftoi4" => vu_vftoi4 : (O_FTOI, 1);
    "vftoi12" => vu_vftoi12 : (O_FTOI, 2); "vftoi15" => vu_vftoi15 : (O_FTOI, 3);
    "vmulax" => vu_vmulax : (O_MULA, S_X); "vmulay" => vu_vmulay : (O_MULA, S_Y);
    "vmulaz" => vu_vmulaz : (O_MULA, S_Z); "vmulaw" => vu_vmulaw : (O_MULA, S_W);
    "vmulaq" => vu_vmulaq : (O_MULA, S_Q); "vabs" => vu_vabs : (O_ABS, 0);
    "vmulai" => vu_vmulai : (O_MULA, S_I); "vclipw" => vu_vclipw : (O_VCLIPW, S_VEC);
    "vaddaq" => vu_vaddaq : (O_ADDA, S_Q); "vmaddaq" => vu_vmaddaq : (O_MADDA, S_Q);
    "vaddai" => vu_vaddai : (O_ADDA, S_I); "vmaddai" => vu_vmaddai : (O_MADDA, S_I);
    "vsubaq" => vu_vsubaq : (O_SUBA, S_Q); "vmsubaq" => vu_vmsubaq : (O_MSUBA, S_Q);
    "vsubai" => vu_vsubai : (O_SUBA, S_I); "vmsubai" => vu_vmsubai : (O_MSUBA, S_I);
    "vadda" => vu_vadda : (O_ADDA, S_VEC); "vmadda" => vu_vmadda : (O_MADDA, S_VEC);
    "vmula" => vu_vmula : (O_MULA, S_VEC); "vsuba" => vu_vsuba : (O_SUBA, S_VEC);
    "vmsuba" => vu_vmsuba : (O_MSUBA, S_VEC);
    "vopmula" => vu_vopmula : (O_VOPMULA, S_VEC);
    "vnop" => vu_vnop : (O_NOP, 0);       "vwaitq" => vu_vwaitq : (O_NOP, 0);
    "vmove" => vu_vmove : (O_MOVE, 0);    "vmr32" => vu_vmr32 : (O_MR32, 0);
    "vdiv" => vu_vdiv : (O_VDIV, S_VEC);  "vsqrt" => vu_vsqrt : (O_VSQRT, S_VEC);
    "vrsqrt" => vu_vrsqrt : (O_VRSQRT, S_VEC);
    "vmtir" => vu_vmtir : (O_VMTIR, 0);   "vmfir" => vu_vmfir : (O_VMFIR, 0);
    "vrnext" => vu_vrnext : (O_VRNEXT, 0); "vrget" => vu_vrget : (O_VRGET, 0);
    "vrinit" => vu_vrinit : (O_VRINIT, 0); "vrxor" => vu_vrxor : (O_VRXOR, 0);
}

/// Old path: full decoding (`r5900::decode_at`) then string comparison on the
/// mnemonic. Kept as a fallback (uncovered instructions)
/// and as the reference of the differential test of `exec`.
#[inline(never)]
pub fn exec_text(ctx: &mut Ctx, word: u32) {
    let insn = decode_at(word, 0);
    // `fd`: vector destination (special1) or vid (integer). The
    // special2 instructions have no fd: their sa field serves as an index.
    let fd = insn.sa as usize;
    let fs = insn.rd as usize;
    let ft = insn.rt as usize;
    let mask = dest_mask(word);
    let mnemonic = insn.mnemonic;

    let a = read(ctx, fs);
    let b = read(ctx, ft);
    let acc = ctx.acc;
    let (op, t) = resolve(mnemonic, b, ctx.q, ctx.vu_i);

    match op {
        // Operations vectorielles vers fd.
        "vadd" => put(ctx, fd, add(a, t), mask),
        "vsub" => put(ctx, fd, sub(a, t), mask),
        "vmul" => put(ctx, fd, mul(a, t), mask),
        "vmax" => put(ctx, fd, vmax(a, t), mask),
        "vmini" => put(ctx, fd, vmin(a, t), mask),
        // fd = ACC +/- fs*ft; the accumulator is NOT modified.
        "vmadd" => put(ctx, fd, add(acc, mul(a, t)), mask),
        "vmsub" => put(ctx, fd, sub(acc, mul(a, t)), mask),

        // Accumulator forms: ACC is the destination (masked).
        "vadda" => put_acc(ctx, add(a, t), mask),
        "vsuba" => put_acc(ctx, sub(a, t), mask),
        "vmula" => put_acc(ctx, mul(a, t), mask),
        "vmadda" => put_acc(ctx, add(acc, mul(a, t)), mask),
        "vmsuba" => put_acc(ctx, sub(acc, mul(a, t)), mask),

        // Vector product: only x, y, z are computed; ACC.w is
        // kept (VOPMULA does not produce a w component).
        "vopmula" => {
            let p = cross_terms(a, b);
            for i in 0..3 {
                if m(mask, i) {
                    ctx.acc[i] = p[i];
                }
            }
        }
        "vopmsub" => {
            let p = cross_terms(a, b);
            put(ctx, fd, sub(acc, p), mask);
        }

        "vnop" | "vwaitq" => {}

        // Move and rotations: destination ft.
        "vmove" => put(ctx, ft, a, mask),
        "vmr32" => put(ctx, ft, [a[1], a[2], a[3], a[0]], mask),
        "vabs" => put(ctx, ft, [a[0].abs(), a[1].abs(), a[2].abs(), a[3].abs()], mask),

        // Conversions: 32-bit integer <-> float, divided (ITOF) or
        // multiplied (FTOI) by 2^k. Destination ft.
        "vitof0" | "vitof4" | "vitof12" | "vitof15" => {
            let div = fixed_scale(mnemonic);
            let r = a.map(|x| crate::ps2_from_double(x.to_bits() as i32 as f64 / div));
            put(ctx, ft, r, mask);
        }
        "vftoi0" | "vftoi4" | "vftoi12" | "vftoi15" => {
            let scale = fixed_scale(mnemonic);
            let r = a.map(|x| {
                let v = (crate::ps2_to_double(x) * scale).clamp(i32::MIN as f64, i32::MAX as f64);
                f32::from_bits(v as i32 as u32)
            });
            put(ctx, ft, r, mask);
        }

        // CPU/VU transfers. VMTIR: fsf (bits 21-22) = source component,
        // destination VI[ft]; VMFIR: VI[fs] sign-extended, 32-bit binary
        // pattern in ft.
        "vmtir" => {
            let c = ((word >> 21) & 3) as usize;
            set_vi(ctx, ft, (a[c].to_bits() & 0xffff) as u16);
        }
        "vmfir" => {
            let bits = ctx.vi[fs & 15] as i16 as i32 as u32;
            put(ctx, ft, [f32::from_bits(bits); 4], mask);
        }

        // Division / root: the result goes into Q.
        "vdiv" => {
            let l = ((word >> 21) & 3) as usize;
            let r = ((word >> 23) & 3) as usize;
            ctx.q = crate::ps2_fdiv(a[l], b[r]);
        }
        "vsqrt" => {
            let r = ((word >> 23) & 3) as usize;
            ctx.q = crate::ps2_fsqrt(b[r]);
        }
        "vrsqrt" => {
            let l = ((word >> 21) & 3) as usize;
            let r = ((word >> 23) & 3) as usize;
            ctx.q = crate::ps2_frsqrt(a[l], b[r]);
        }

        // Clipping: compares x, y, z with +/-w (w = w component of ft). The
        // flags are stacked on 6 bits per instruction (x+ bit 0, x- bit
        // 1, y+ bit 2, ...), as the `queueClip` of the VU1 interpreter.
        "vclipw" => {
            let wb = b[3].to_bits();
            let limit: i32 = if wb & 0x7f80_0000 != 0 {
                (wb & 0x7fff_ffff) as i32
            } else {
                0x007f_ffff
            };
            let mut flags = 0u32;
            for i in 0..3 {
                if clip_exceeds(a[i], false, limit) {
                    flags |= 1 << (2 * i);
                }
                if clip_exceeds(a[i], true, limit) {
                    flags |= 2 << (2 * i);
                }
            }
            if *crate::envflag::CLIPPROBE {
                eprintln!(
                    "CLIPPROBE before=0x{:08x} a=[{},{},{}] wbits=0x{:08x} limit=0x{:08x} flags=0x{:02x} after=0x{:08x}",
                    ctx.vu_clip, a[0], a[1], a[2], b[3].to_bits(), limit,
                    flags, ((ctx.vu_clip << 6) | flags) & 0x00ff_ffff
                );
            }
            ctx.vu_clip = ((ctx.vu_clip << 6) | flags) & 0x00ff_ffff;
        }

        // Integer operations (VI0 ignores writes).
        "viadd" => {
            let v = ctx.vi[fs & 15].wrapping_add(ctx.vi[ft & 15]);
            set_vi(ctx, fd, v);
        }
        "visub" => {
            let v = ctx.vi[fs & 15].wrapping_sub(ctx.vi[ft & 15]);
            set_vi(ctx, fd, v);
        }
        "viaddi" => {
            // 5-bit signed immediate in the sa field (bits 6..10).
            let imm = ((word >> 6) & 0x1f) as u16;
            let imm = if imm & 0x10 != 0 { imm | 0xffe0 } else { imm };
            let v = ctx.vi[fs & 15].wrapping_add(imm);
            set_vi(ctx, ft, v);
        }
        "viand" => {
            let v = ctx.vi[fs & 15] & ctx.vi[ft & 15];
            set_vi(ctx, fd, v);
        }
        "vior" => {
            let v = ctx.vi[fs & 15] | ctx.vi[ft & 15];
            set_vi(ctx, fd, v);
        }

        // Pseudo-random generator R (23 mantissa bits below 1.0),
        // same model as the VU1 interpreter (RINIT/RXOR/RNEXT/RGET).
        "vrinit" => {
            let c = ((word >> 21) & 3) as usize;
            ctx.vu_r = 0x3f80_0000 | (a[c].to_bits() & 0x007f_ffff);
        }
        "vrxor" => {
            let c = ((word >> 21) & 3) as usize;
            ctx.vu_r = 0x3f80_0000 | ((ctx.vu_r ^ a[c].to_bits()) & 0x007f_ffff);
        }
        "vrnext" => {
            // VU LFSR: bits 4 and 22.
            let r = ctx.vu_r;
            let x = (r >> 4) & 1;
            let y = (r >> 22) & 1;
            ctx.vu_r = (((r << 1) ^ x ^ y) & 0x007f_ffff) | 0x3f80_0000;
            put(ctx, ft, [f32::from_bits(ctx.vu_r); 4], mask);
        }
        "vrget" => put(ctx, ft, [f32::from_bits(ctx.vu_r); 4], mask),

        // VU0 microprograms are not recompiled: the call
        // is counted so that the harness can report it.
        "vcallms" | "vcallmsr" => ctx.unimplemented(word),

        // Not implemented: VLQI/VSQI/VLQD/VSQD and VILWR/VISWR (VU0 data
        // memory, absent from Ctx). Counted as not implemented.
        _ => ctx.unimplemented(word),
    }
}


#[cfg(test)]
mod tests {
    use super::*;

    /// Varied patterns: the « special » values (exponent 255, zero,
    /// pseudo-denormals) are where the two implementations could
    /// diverge.
    const PATTERNS: [u32; 8] = [
        0x0000_0000,
        0x8000_0000,
        0x3f80_0000,
        0xbf80_0000,
        0x7f80_0001,
        0x7fff_ffff,
        0x0000_0001,
        0x40a0_0000,
    ];

    /// Resets the VU0 state modified by an instruction (the 32 MB `ram` is
    /// never touched: no Ctx clone in the loop).
    fn put_back(c: &mut Ctx) {
        for (i, r) in c.vf.iter_mut().enumerate() {
            for k in 0..4 {
                r[k] = f32::from_bits(PATTERNS[(i + 3 * k) % PATTERNS.len()]);
            }
        }
        for (i, v) in c.vi.iter_mut().enumerate() {
            *v = (i as u16).wrapping_mul(0x1234).wrapping_add(0x0100);
        }
        c.acc = [1.5, -2.25, f32::from_bits(0x7f80_0005), 0.5];
        c.q = 0.75;
        c.vu_i = -0.5;
        c.vu_r = 0x3f84_5678;
        c.vu_clip = 0x0012_3456;
        c.vu_status = 0;
        c.vu_mac = 0;
        c.unimplemented = 0;
        c.last_unimplemented = 0;
    }

    /// Compares byte by byte (the `f32` are compared by `to_bits`: two NaNs
    /// with the same pattern are equal, which is the goal: we test the bit-for-bit
    /// semantics of the VU, not IEEE equality).
    fn same_state(a: &Ctx, b: &Ctx) -> Result<(), String> {
        let bits = |v: [f32; 4]| v.map(f32::to_bits);
        if a.vf.map(bits) != b.vf.map(bits) {
            return Err(format!("vf: {:?} != {:?}", a.vf, b.vf));
        }
        if a.vi != b.vi {
            return Err(format!("vi: {:?} != {:?}", a.vi, b.vi));
        }
        if bits(a.acc) != bits(b.acc) {
            return Err(format!("acc: {:?} != {:?}", a.acc, b.acc));
        }
        if a.q.to_bits() != b.q.to_bits() {
            return Err(format!("q: {} != {}", a.q, b.q));
        }
        if a.vu_i.to_bits() != b.vu_i.to_bits() {
            return Err(format!("vu_i: {}", a.vu_i));
        }
        if a.vu_r != b.vu_r {
            return Err(format!("vu_r: {:08x} != {:08x}", a.vu_r, b.vu_r));
        }
        if a.vu_clip != b.vu_clip {
            return Err(format!("vu_clip: {:08x} != {:08x}", a.vu_clip, b.vu_clip));
        }
        if a.vu_mac != b.vu_mac || a.vu_status != b.vu_status {
            return Err("flags".to_string());
        }
        if a.unimplemented != b.unimplemented {
            return Err(format!(
                "unimplemented: {} != {}",
                a.unimplemented, b.unimplemented
            ));
        }
        Ok(())
    }

    /// `exec` (integer decoding) <-> `exec_text` (strings) equivalence on
    /// all producible encodings, identical initial state.
    #[test]
    fn decode_fast_equivalent() {
        let mut fast = Ctx::new();
        let mut text_value = Ctx::new();
        let opcodes = [0x12u32, 0x00, 0x4a];
        let mut rss: Vec<u32> = vec![0x00, 0x01, 0x02, 0x05, 0x06, 0x08, 0x0c, 0x0f];
        rss.extend(0x10..=0x1f);
        let mut n = 0u64;
        for &opcode in &opcodes {
            for &rs in &rss {
                for funct in 0..0x40u32 {
                    for &sa in &[0u32, 1, 3, 7, 15, 16, 31] {
                        for &fs in &[0u32, 1, 2, 17, 31] {
                            for &ft in &[0u32, 1, 3, 5, 31] {
                                let word = (opcode << 26)
                                    | (rs << 21)
                                    | (ft << 16)
                                    | (fs << 11)
                                    | (sa << 6)
                                    | funct;
                                put_back(&mut fast);
                                put_back(&mut text_value);
                                exec(&mut fast, word);
                                exec_text(&mut text_value, word);
                                if let Err(e) = same_state(&fast, &text_value) {
                                    panic!("divergence word=0x{word:08x} : {e}");
                                }
                                n += 1;
                            }
                        }
                    }
                }
            }
        }
        assert!(n > 500_000, "coverage too low: {n}");
    }

    /// The most frequent words of the recompiled code are indeed covered by the
    /// integer path (no text fallback).
    #[test]
    fn game_words_covered() {
        for w in [
            0x4a00_02ffu32,
            0x4bff_e8be,
            0x4bff_e0bd,
            0x4bff_d9bc,
            0x4bff_f68b,
            0x4b02_113c,
            0x4a00_143f,
        ] {
            let code = if (w & 0x3f) >= 0x3c {
                decode_special2(((w >> 6) & 0x1f) * 4 + (w & 3))
            } else {
                decode_special1(w & 0x3f)
            };
            assert_ne!(code, O_NONE, "word 0x{w:08x} not covered");
        }
    }

    /// SIMD operations against their scalar definition, component by component: exponent edges and arbitrary bits.
    #[test]
    fn simd_equal_scalar() {
        let mut s = 0x9e37_79b9_7f4a_7c15u64;
        let mut pull = || {
            s ^= s << 13;
            s ^= s >> 7;
            s ^= s << 17;
            let r = (s >> 16) as u32;
            match s & 7 {
                0 => PATTERNS[(r & 7) as usize],
                1 => r & 0x807f_ffff,                                          // zeros and denormals
                2 => r | 0x7f80_0000,                                          // exponent 255
                3 => (r & 0x807f_ffff) | ((0x8c + ((r >> 23) & 0x1f)) << 23),  // around 2^31 depending on the scale
                4 => (r & 0x807f_ffff) | ((1 + ((r >> 23) & 1) * 0xfd) << 23), // exponents 1 and 254
                _ => r,
            }
        };
        let bits = |v: [f32; 4]| v.map(f32::to_bits);
        for _ in 0..300_000 {
            let a: [f32; 4] = std::array::from_fn(|_| f32::from_bits(pull()));
            let b: [f32; 4] = std::array::from_fn(|_| f32::from_bits(pull()));
            let (x, y) = (V::de(a), V::de(b));
            let per = |f: fn(f32, f32) -> f32| -> [f32; 4] { std::array::from_fn(|i| f(a[i], b[i])) };
            assert_eq!(V::special_value::<0xf>(x, y, x), special(&a) | special(&b), "{:x?} {:x?}", bits(a), bits(b));
            assert_eq!(V::special_value::<0x8>(x, x, x), special(&[a[0]; 4]));
            assert_eq!(V::special_value::<0x4>(x, x, x), special(&[a[1]; 4]));
            assert_eq!(V::special_value::<0x2>(x, x, x), special(&[a[2]; 4]));
            assert_eq!(V::special_value::<0x1>(x, x, x), special(&[a[3]; 4]));
            assert_eq!(bits(add(a, b)), bits(per(crate::ps2_fadd)));
            assert_eq!(bits(sub(a, b)), bits(per(crate::ps2_fsub)));
            assert_eq!(bits(mul(a, b)), bits(per(crate::ps2_fmul)));
            assert_eq!(bits(x.max(y).tab()), bits(vmax(a, b)));
            assert_eq!(bits(x.min(y).tab()), bits(vmin(a, b)));
            for k in 0..4 {
                let integer = a.map(|v| crate::ps2_from_double(v.to_bits() as i32 as f64 / SCALES[k]));
                assert_eq!(bits(x.itof(INVERSES_F32[k]).tab()), bits(integer), "itof {k} {:x?}", bits(a));
                let fixed = a.map(|v| {
                    let v = (crate::ps2_to_double(v) * SCALES[k]).clamp(i32::MIN as f64, i32::MAX as f64);
                    f32::from_bits(v as i32 as u32)
                });
                assert_eq!(bits(x.ftoi(SCALES_F32[k]).tab()), bits(fixed), "ftoi {k} {:x?}", bits(a));
            }
        }
    }

    /// RELATIVE micro-bench (dev profile, not representative of release speed).
    /// Compares the cost of `vu_macro` (decoding at each call) with that of the
    /// specialised native method, on the most frequent `vadd` word.
    /// Run with: `cargo test -p ps2-rt --lib microbench -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn microbench_native_vs_interpreter() {
        use std::hint::black_box;
        use std::time::Instant;
        let mut c = Ctx::new();
        let word_value = (0x12u32 << 26) | (0x1fu32 << 21) | (2u32 << 16) | (1u32 << 11)
            | (3u32 << 6) | 0x28;
        let n = 2_000_000u32;
        for _ in 0..10_000 {
            Ctx::vu_macro(&mut c, word_value);
        }
        let t0 = Instant::now();
        for _ in 0..n {
            Ctx::vu_macro(&mut c, word_value);
        }
        let interp = t0.elapsed();
        for _ in 0..10_000 {
            c.vu_vadd::<0xf>(3, 1, 2);
        }
        let t1 = Instant::now();
        for _ in 0..n {
            c.vu_vadd::<0xf>(3, 1, 2);
        }
        let native = t1.elapsed();
        black_box(c.vf[3][0]);
        eprintln!(
            "VU0-NATIVE-MICROBENCH n={n} interpreter={:.1}ns/op native={:.1}ns/op ratio={:.2}",
            interp.as_secs_f64() * 1e9 / n as f64,
            native.as_secs_f64() * 1e9 / n as f64,
            interp.as_secs_f64() / native.as_secs_f64().max(1e-9),
        );
    }

    /// Pseudo-random but reproducible VU0 state: mix of extreme patterns
    /// (pseudo-denormals, `0x7fff_ffff`, signed zeros) and arbitrary bits.
    /// The two compared Ctx receive exactly the same bits.
    fn random_state(c: &mut Ctx, seed_value: u64) {
        let mut s = seed_value ^ 0x9e37_79b9_7f4a_7c15;
        let mut pull = || {
            s = s
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            (s >> 32) as u32
        };
        for (i, r) in c.vf.iter_mut().enumerate() {
            for k in 0..4 {
                let bits = if (i + 2 * k + seed_value as usize) % 3 == 0 {
                    PATTERNS[(i * 4 + k + seed_value as usize) % PATTERNS.len()]
                } else {
                    pull()
                };
                r[k] = f32::from_bits(bits);
            }
        }
        for v in c.vi.iter_mut() {
            *v = pull() as u16;
        }
        for x in c.acc.iter_mut() {
            *x = f32::from_bits(pull());
        }
        c.q = f32::from_bits(pull());
        c.vu_i = f32::from_bits(pull());
        c.vu_r = 0x3f80_0000 | (pull() & 0x007f_ffff);
        c.vu_clip = pull() & 0x00ff_ffff;
        c.vu_status = pull();
        c.vu_mac = pull();
        c.unimplemented = 0;
        c.last_unimplemented = 0;
    }

    /// Applies the native method with a `dest` mask known only at
    /// run time: we spell out the 16 values to satisfy the const generic.
    fn native_dest(
        ctx: &mut Ctx,
        mnemonic: &str,
        dest: u32,
        fd: usize,
        fs: usize,
        ft: usize,
    ) {
        match dest {
            0x0 => native_per_mnemonic::<0>(ctx, mnemonic, fd, fs, ft),
            0x1 => native_per_mnemonic::<1>(ctx, mnemonic, fd, fs, ft),
            0x2 => native_per_mnemonic::<2>(ctx, mnemonic, fd, fs, ft),
            0x3 => native_per_mnemonic::<3>(ctx, mnemonic, fd, fs, ft),
            0x4 => native_per_mnemonic::<4>(ctx, mnemonic, fd, fs, ft),
            0x5 => native_per_mnemonic::<5>(ctx, mnemonic, fd, fs, ft),
            0x6 => native_per_mnemonic::<6>(ctx, mnemonic, fd, fs, ft),
            0x7 => native_per_mnemonic::<7>(ctx, mnemonic, fd, fs, ft),
            0x8 => native_per_mnemonic::<8>(ctx, mnemonic, fd, fs, ft),
            0x9 => native_per_mnemonic::<9>(ctx, mnemonic, fd, fs, ft),
            0xa => native_per_mnemonic::<10>(ctx, mnemonic, fd, fs, ft),
            0xb => native_per_mnemonic::<11>(ctx, mnemonic, fd, fs, ft),
            0xc => native_per_mnemonic::<12>(ctx, mnemonic, fd, fs, ft),
            0xd => native_per_mnemonic::<13>(ctx, mnemonic, fd, fs, ft),
            0xe => native_per_mnemonic::<14>(ctx, mnemonic, fd, fs, ft),
            0xf => native_per_mnemonic::<15>(ctx, mnemonic, fd, fs, ft),
            _ => unreachable!("VU0 mask on 4 bits"),
        }
    }

    /// BIT-FOR-BIT identity: `Ctx::vu_macro` (interpreter, decoding at each
    /// call) against each specialised native method, for ALL the covered
    /// opcodes, ALL the destination masks (16) and varied registers.
    /// The test runs in dev profile (tests are never run in release).
    #[test]
    fn native_equivalent_interpreter() {
        let mut interp = Ctx::new();
        let mut native = Ctx::new();
        let registers: [u32; 6] = [0, 1, 3, 17, 20, 31];
        let masks: [u32; 16] = [
            0x0, 0x1, 0x2, 0x3, 0x4, 0x5, 0x6, 0x7,
            0x8, 0x9, 0xa, 0xb, 0xc, 0xd, 0xe, 0xf,
        ];
        let mut n = 0u64;
        let mut covered = 0u64;

        for funct in 0..0x40u32 {
            for sa in registers {
                // SPECIAL2: the extended index is (sa << 2) | (funct & 3).
                let idx = (sa << 2) | (funct & 3);
                let code = if funct >= 0x3c {
                    decode_special2(idx)
                } else {
                    decode_special1(funct)
                };
                if code == O_NONE {
                    continue; // vu_macro fallback: outside the scope of this test.
                }
                covered += 1;
                let mnemonic = decode_at(
                    (0x12u32 << 26) | (0x10u32 << 21) | (sa << 6) | funct,
                    0,
                )
                .mnemonic;
                assert!(
                    !mnemonic.is_empty(),
                    "funct=0x{funct:02x} sa={sa}: no mnemonic"
                );

                for &dest in &masks {
                    for &fs in &registers {
                        for &ft in &registers {
                            // rs = 0x10 | dest: bit 0x10 forces the COP2 macro format.
                            let word = (0x12u32 << 26)
                                | ((0x10 | dest) << 21)
                                | (ft << 16)
                                | (fs << 11)
                                | (sa << 6)
                                | funct;
                            let seed_value = 0x1234_5678u64
                                .wrapping_add(n.wrapping_mul(0x9e37_79b9))
                                .wrapping_add((dest as u64) << 17);
                            random_state(&mut interp, seed_value);
                            random_state(&mut native, seed_value);

                            Ctx::vu_macro(&mut interp, word);
                            native_dest(
                                &mut native,
                                mnemonic,
                                dest,
                                sa as usize,
                                fs as usize,
                                ft as usize,
                            );
                            if let Err(e) = same_state(&interp, &native) {
                                panic!(
                                    "divergence word=0x{word:08x} {mnemonic} dest=0x{dest:x} : {e}"
                                );
                            }
                            n += 1;
                        }
                    }
                }
            }
        }
        eprintln!(
            "VU0-NATIVE-COVERAGE covered={covered} comparisons={n} (masks=16, random states)"
        );
        assert!(covered > 100, "too few opcodes covered: {covered}");
        assert!(n > 100_000, "coverage too low: {n}");
    }
}
