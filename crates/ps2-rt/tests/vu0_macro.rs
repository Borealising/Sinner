//! VU0 macro (COP2): destination mask, VF0/VI0 caches, conversions,
//! accumulator, CPU/VU transfers.
//!
//! Reference: ps2xRecomp/src/lib/vu_translator.cpp, vu_translation_helpers.cpp
//! and ps2xRuntime/src/lib/vu/ps2_vu1_upper.cpp, ps2_vu1_lower.cpp.

use ps2_rt::Ctx;

/// COP2 (0x12) with bit 25 set (macro instruction).
const MACRO: u32 = 0x4A00_0000;

const X: u32 = 0x8;
const Y: u32 = 0x4;
const Z: u32 = 0x2;
const W: u32 = 0x1;
const XY: u32 = X | Y;
const XYZ: u32 = X | Y | Z;
const XYZW: u32 = 0xf;

// Index "special1" (funct < 0x3c).
const VADDX: u32 = 0x00;
const VMADDX: u32 = 0x08;
const VMUL: u32 = 0x2a;
const VADD: u32 = 0x28;
const VMADD: u32 = 0x29;
const VMADDQ: u32 = 0x21;
const VIADD: u32 = 0x30;
const VIADDI: u32 = 0x32;

// "special2" index (idx = sa << 2 | funct & 3, funct >= 0x3c).
const VMADDAX: u32 = 0x08;
const VITOF4: u32 = 0x11;
const VFTOI4: u32 = 0x15;
const VCLIPW: u32 = 0x1f;
const VADDA: u32 = 0x28;
const VOPMULA: u32 = 0x2e;
const VMOVE: u32 = 0x30;
const VMTIR: u32 = 0x3c;
const VMFIR: u32 = 0x3d;

/// special1 instruction: `fd` in sa, `fs` in rd, `ft` in rt.
fn s1(funct: u32, mask: u32, fd: u32, fs: u32, ft: u32) -> u32 {
    MACRO | (mask << 21) | (ft << 16) | (fs << 11) | (fd << 6) | funct
}

/// special2 instruction: the index replaces the sa field and the funct.
fn s2(idx: u32, mask: u32, fs: u32, ft: u32) -> u32 {
    MACRO | (mask << 21) | (ft << 16) | (fs << 11) | ((idx >> 2) << 6) | (0x3c | (idx & 3))
}

fn bits(v: [f32; 4]) -> [u32; 4] {
    v.map(|x| x.to_bits())
}

#[test]
fn vadd_x_broadcasts_ft_x_and_writes_only_x() {
    let mut c = Ctx::new();
    c.vf[1] = [1.0, 2.0, 3.0, 4.0];
    c.vf[2] = [10.0, 20.0, 30.0, 40.0];
    c.vf[3] = [9.0; 4];
    c.vu_macro(s1(VADDX, X, 3, 1, 2));
    assert_eq!(c.vf[3], [11.0, 9.0, 9.0, 9.0]);
}

#[test]
fn vmul_xyz_keeps_w() {
    let mut c = Ctx::new();
    c.vf[1] = [2.0, 3.0, 4.0, 5.0];
    c.vf[2] = [10.0; 4];
    c.vf[6] = [7.0; 4];
    c.vu_macro(s1(VMUL, XYZ, 6, 1, 2));
    assert_eq!(c.vf[6], [20.0, 30.0, 40.0, 7.0]);
}

#[test]
fn vmove_w_copies_only_w() {
    // VMOVE : destination ft, source fs.
    let mut c = Ctx::new();
    c.vf[4] = [1.0, 2.0, 3.0, 4.0];
    c.vf[5] = [5.0, 6.0, 7.0, 8.0];
    c.vu_macro(s2(VMOVE, W, 5, 4));
    assert_eq!(c.vf[4], [1.0, 2.0, 3.0, 8.0]);
    assert_eq!(c.vf[5], [5.0, 6.0, 7.0, 8.0]);
}

#[test]
fn vitof4_divides_by_16() {
    let mut c = Ctx::new();
    c.vf[8] = [
        f32::from_bits(16),
        f32::from_bits((-32i32) as u32),
        f32::from_bits(1),
        f32::from_bits(0),
    ];
    c.vu_macro(s2(VITOF4, XYZW, 8, 7));
    assert_eq!(c.vf[7], [1.0, -2.0, 0.0625, 0.0]);
}

#[test]
fn vftoi4_multiplies_by_16_and_truncates() {
    let mut c = Ctx::new();
    c.vf[8] = [1.5, -0.25, 3.0, 0.0];
    c.vu_macro(s2(VFTOI4, XYZW, 8, 7));
    let ints = c.vf[7].map(|x| x.to_bits() as i32);
    assert_eq!(ints, [24, -4, 48, 0]);
}

#[test]
fn vmfir_writes_sign_extended_binary_pattern() {
    let mut c = Ctx::new();
    c.vi[5] = 0xfffe; // -2 on 16 bits
    c.vu_macro(s2(VMFIR, XYZW, 5, 9));
    assert_eq!(bits(c.vf[9]), [0xffff_fffe; 4]);

    c.vi[5] = 7;
    c.vu_macro(s2(VMFIR, XYZW, 5, 9));
    assert_eq!(bits(c.vf[9]), [7; 4]);
}

#[test]
fn vmtir_takes_fsf_component_as_integer() {
    // fsf (bits 21-22) = 1 : composante y.
    let mut c = Ctx::new();
    c.vf[5] = [
        f32::from_bits(0),
        f32::from_bits(0x0001_1234),
        f32::from_bits(0),
        f32::from_bits(0),
    ];
    c.vu_macro(s2(VMTIR, 1, 5, 4));
    assert_eq!(c.vi[4], 0x1234);
}

#[test]
fn vf0_reads_as_0001_and_ignores_writes() {
    let mut c = Ctx::new();
    assert_eq!(c.vf[0], [0.0, 0.0, 0.0, 1.0]);

    // Read of vf0 as a source.
    c.vf[1] = [5.0; 4];
    c.vu_macro(s2(VMOVE, XYZW, 0, 12));
    assert_eq!(c.vf[12], [0.0, 0.0, 0.0, 1.0]);

    // Write to vf0 as destination fd (VADD) then ft (VMOVE): ignored.
    c.vu_macro(s1(VADD, XYZW, 0, 1, 1));
    c.vu_macro(s2(VMOVE, XYZW, 1, 0));
    assert_eq!(c.vf[0], [0.0, 0.0, 0.0, 1.0]);

    c.vu_macro(s2(VMOVE, XYZW, 0, 13));
    assert_eq!(c.vf[13], [0.0, 0.0, 0.0, 1.0]);

    // vf0 + vf0 = (0,0,0,2).
    c.vu_macro(s1(VADD, XYZW, 14, 0, 0));
    assert_eq!(c.vf[14], [0.0, 0.0, 0.0, 2.0]);
}

#[test]
fn vmadda_x_accumulates_with_broadcast_only_in_x() {
    let mut c = Ctx::new();
    c.vf[1] = [2.0, 3.0, 4.0, 5.0];
    c.vf[2] = [10.0, 0.0, 0.0, 0.0];
    c.acc = [1.0; 4];
    c.vu_macro(s2(VMADDAX, X, 1, 2));
    assert_eq!(c.acc, [21.0, 1.0, 1.0, 1.0]);
}

#[test]
fn vadda_respects_mask_on_acc() {
    let mut c = Ctx::new();
    c.vf[1] = [2.0, 3.0, 4.0, 5.0];
    c.vf[2] = [10.0; 4];
    c.acc = [1.0; 4];
    c.vu_macro(s2(VADDA, XY, 1, 2));
    assert_eq!(c.acc, [12.0, 13.0, 1.0, 1.0]);
}

#[test]
fn vmadd_writes_fd_and_keeps_acc() {
    let mut c = Ctx::new();
    c.vf[1] = [2.0, 3.0, 4.0, 5.0];
    c.vf[2] = [10.0; 4];
    c.acc = [1.0; 4];
    c.vu_macro(s1(VMADD, XYZW, 13, 1, 2));
    assert_eq!(c.vf[13], [21.0, 31.0, 41.0, 51.0]);
    assert_eq!(c.acc, [1.0; 4]);
}

#[test]
fn vmaddq_writes_fd_and_keeps_acc() {
    let mut c = Ctx::new();
    c.vf[1] = [1.0, 2.0, 3.0, 4.0];
    c.q = 2.0;
    c.acc = [1.0; 4];
    c.vu_macro(s1(VMADDQ, XYZW, 10, 1, 0));
    assert_eq!(c.vf[10], [3.0, 5.0, 7.0, 9.0]);
    assert_eq!(c.acc, [1.0; 4]);
}

#[test]
fn vopmula_writes_xyz_and_keeps_acc_w() {
    let mut c = Ctx::new();
    c.vf[1] = [1.0, 2.0, 3.0, 4.0];
    c.vf[2] = [5.0, 6.0, 7.0, 8.0];
    c.acc = [0.0, 0.0, 0.0, 99.0];
    c.vu_macro(s2(VOPMULA, XYZ, 1, 2));
    // x = fs.y*ft.z, y = fs.z*ft.x, z = fs.x*ft.y
    assert_eq!(c.acc, [14.0, 15.0, 6.0, 99.0]);
}

#[test]
fn vclipw_sets_flags_and_shifts_history() {
    let mut c = Ctx::new();
    c.vf[1] = [2.0, -2.0, 0.5, 0.0];
    c.vf[2] = [0.0, 0.0, 0.0, 1.0];
    c.vu_macro(s2(VCLIPW, 0, 1, 2));
    // x > w -> bit 0 ; y < -w -> bit 3.
    assert_eq!(c.vu_clip, 0b1001);

    c.vf[1] = [0.0; 4];
    c.vu_macro(s2(VCLIPW, 0, 1, 2));
    assert_eq!(c.vu_clip, 0b1001 << 6);
}

#[test]
fn viaddi_ignores_vi0_and_sign_extends_immediate() {
    let mut c = Ctx::new();
    c.vi[1] = 10;
    // imm = 5 vers vi0 : ignore.
    c.vu_macro(s1(VIADDI, 0, 5, 1, 0));
    assert_eq!(c.vi[0], 0);

    // imm = -1 (0x1f) vers vi3.
    c.vu_macro(s1(VIADDI, 0, 0x1f, 1, 3));
    assert_eq!(c.vi[3], 9);
}

#[test]
fn viadd_into_vi0_is_ignored() {
    let mut c = Ctx::new();
    c.vi[1] = 4;
    c.vi[2] = 6;
    c.vu_macro(s1(VIADD, 0, 0, 1, 2));
    assert_eq!(c.vi[0], 0);
    c.vu_macro(s1(VIADD, 0, 3, 1, 2));
    assert_eq!(c.vi[3], 10);
}
