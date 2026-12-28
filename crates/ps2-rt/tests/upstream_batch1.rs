//! VU1 tests ported as they are from upstream (cases #1 to #8).
//!
//! Origin: ran-j/PS2Recomp, commit e563698
//!   ps2xTest/src/ps2_vu1_tests.cpp:220-478 (GPL-3.0)
//!
//! Faithful port: same names, same values, same logic. Only the
//! signatures change to fit the `ps2_rt::vu1p` module (no GS, no
//! PS2Memory, no top/itop parameters on `execute`).
//!
//! Note: `Vu1State.pc` carries the progress, so upstream's `resume()` translates
//! to `execute(..., current_pc, n)` (see `resume` below).
//! Cases 1 to 5 depend on stages not yet ported (FMAC/LQ writeback,
//! LOI, ITOF, MTIR): they fail cleanly on their dedicated assertions.

use ps2_rt::vu1p::core::{VU_CODE_SIZE, VU_DATA_SIZE};
use ps2_rt::vu1p::Vu1;

// upstream: ps2_vu1_tests.cpp:16
const K_VU_UPPER_NOP: u32 = 0x0000_02FF;

/// upstream: ps2_vu1_tests.cpp:18-36 (`Vu1Fixture`)
struct Vu1Fixture {
    vu1: Vu1,
    code: Vec<u8>,
    data: Vec<u8>,
}

impl Vu1Fixture {
    fn new() -> Self {
        Self {
            vu1: Vu1::new(),
            code: Vec::new(),
            data: Vec::new(),
        }
    }

    /// upstream: `mem.initialize()` + `memset(code/data, 0, ...)`.
    fn initialize(&mut self) -> bool {
        self.code = vec![0u8; VU_CODE_SIZE];
        self.data = vec![0u8; VU_DATA_SIZE];
        !self.code.is_empty() && !self.data.is_empty()
    }
}

/// upstream: ps2_vu1_tests.cpp:77-84 — (dest << 21) | (ft << 16) | (fs << 11)
/// | (fd << 6) | op.
fn make_vu_upper(op: u8, dest: u8, ft: u8, fs: u8, fd: u8) -> u32 {
    ((dest as u32 & 0xf) << 21)
        | ((ft as u32 & 0x1f) << 16)
        | ((fs as u32 & 0x1f) << 11)
        | ((fd as u32 & 0x1f) << 6)
        | (op as u32 & 0x3f)
}

/// upstream: ps2_vu1_tests.cpp:86-94 — special operator of the upper stage
/// (0x3C in the 6 low bits).
fn make_vu_upper_special(special_op: u8, dest: u8, ft: u8, fs: u8) -> u32 {
    ((dest as u32 & 0xf) << 21)
        | ((ft as u32 & 0x1f) << 16)
        | ((fs as u32 & 0x1f) << 11)
        | ((special_op as u32 & 0x7c) << 4)
        | (special_op as u32 & 0x3)
        | 0x3c
}

/// upstream: ps2_vu1_tests.cpp:55-65 — special operator of the lower stage.
fn make_vu_lower_special(special_op: u8, is: u8, it: u8, id: u8, dest: u8) -> u32 {
    (0x40 << 25)
        | ((dest as u32 & 0xf) << 21)
        | ((it as u32 & 0x1f) << 16)
        | ((is as u32 & 0x1f) << 11)
        | ((id as u32 & 0x1f) << 6)
        | ((special_op as u32 & 0x7c) << 4)
        | (special_op as u32 & 0x3)
        | 0x3c
}

/// upstream: ps2_vu1_tests.cpp:67-75 — direct operator of the lower stage.
fn make_vu_lower_direct(funct: u8, is: u8, it: u8, id: u8, dest: u8) -> u32 {
    (0x40 << 25)
        | ((dest as u32 & 0xf) << 21)
        | ((it as u32 & 0x1f) << 16)
        | ((is as u32 & 0x1f) << 11)
        | ((id as u32 & 0x1f) << 6)
        | (funct as u32 & 0x3f)
}

/// upstream: ps2_vu1_tests.cpp:111-117.
fn make_vu_lq(dest: u8, target_vf: u8, base_vi: u8, imm: i16) -> u32 {
    ((dest as u32 & 0xf) << 21)
        | ((target_vf as u32 & 0x1f) << 16)
        | ((base_vi as u32 & 0xf) << 11)
        | ((imm as u32) & 0x7ff)
}

/// upstream: ps2_vu1_tests.cpp:119-126.
fn make_vu_sq(dest: u8, source_vf: u8, base_vi: u8, imm: i16) -> u32 {
    (0x01 << 25)
        | ((dest as u32 & 0xf) << 21)
        | ((base_vi as u32 & 0xf) << 16)
        | ((source_vf as u32 & 0x1f) << 11)
        | ((imm as u32) & 0x7ff)
}

/// upstream: ps2_vu1_tests.cpp:128-134.
fn make_vu_iaddiu(it: u8, is: u8, imm: i16) -> u32 {
    (0x08 << 25)
        | ((it as u32 & 0xf) << 16)
        | ((is as u32 & 0xf) << 11)
        | ((imm as u32) & 0x7ff)
}

/// upstream: ps2_vu1_tests.cpp:136-139.
fn make_vu_branch(imm: i16) -> u32 {
    (0x20 << 25) | ((imm as u32) & 0x7ff)
}

/// upstream: ps2_vu1_tests.cpp:174-178.
fn write_vu_instruction_pair(code: &mut [u8], pc: usize, lower: u32, upper: u32) {
    code[pc..pc + 4].copy_from_slice(&lower.to_le_bytes());
    code[pc + 4..pc + 8].copy_from_slice(&upper.to_le_bytes());
}

/// upstream: ps2_vu1_tests.cpp:205-208.
fn write_vu_qword(data: &mut [u8], qword_index: usize, values: &[f32; 4]) {
    for (k, v) in values.iter().enumerate() {
        data[qword_index * 16 + k * 4..qword_index * 16 + k * 4 + 4]
            .copy_from_slice(&v.to_le_bytes());
    }
}

/// upstream: ps2_vu1_tests.cpp:210-213.
fn read_vu_qword(data: &[u8], qword_index: usize, values: &mut [f32; 4]) {
    for k in 0..4 {
        let o = qword_index * 16 + k * 4;
        values[k] = f32::from_le_bytes([data[o], data[o + 1], data[o + 2], data[o + 3]]);
    }
}

/// `VU1Interpreter::resume` upstream: continues at the current instruction.
/// The port only exposes `execute`, which sets `pc` to `entry`; so we pass it
/// the current pc to resume without replaying the start of the program.
fn resume(vu1: &mut Vu1, code: &[u8], data: &mut [u8], steps: u64) -> u64 {
    let pc = vu1.state().pc;
    vu1.execute(code, data, pc, steps)
}

// upstream: ps2xTest/src/ps2_vu1_tests.cpp:220
#[test]
fn upper_add_applies_the_destination_mask() {
    let mut fx = Vu1Fixture::new();
    assert!(fx.initialize(), "the VU1 fixture must initialize");

    // ADD.xz vf3, vf1, vf2
    write_vu_instruction_pair(&mut fx.code, 0, 0, make_vu_upper(0x28, 0xA, 2, 1, 3));

    fx.vu1.state_mut().vf[1] = [1.0, 2.0, 3.0, 4.0];
    fx.vu1.state_mut().vf[2] = [10.0, 20.0, 30.0, 40.0];
    fx.vu1.state_mut().vf[3] = [-1.0, -2.0, -3.0, -4.0];

    fx.vu1.execute(&fx.code, &mut fx.data, 0, 1);

    assert_eq!(
        fx.vu1.state().vf[3][0],
        -1.0f32,
        "the FMAC destination must stay masked until its writeback at four cycles"
    );
    resume(&mut fx.vu1, &fx.code, &mut fx.data, 3);
    assert_eq!(fx.vu1.state().vf[3][0], 11.0f32, "ADD.x must write x");
    assert_eq!(fx.vu1.state().vf[3][1], -2.0f32, "ADD.xz doit preserver y");
    assert_eq!(fx.vu1.state().vf[3][2], 33.0f32, "ADD.xz must write z");
    assert_eq!(fx.vu1.state().vf[3][3], -4.0f32, "ADD.xz doit preserver w");
}

// upstream: ps2xTest/src/ps2_vu1_tests.cpp:253
#[test]
fn law_commits_the_lower_immediate_after_the_upper_instruction() {
    let mut fx = Vu1Fixture::new();
    assert!(fx.initialize(), "the VU1 fixture must initialize");

    let new_i = 7.0f32;
    let lower_immediate = new_i.to_bits();
    // ADDi.xyzw vf2, vf1 (I bit in the high instruction)
    let upper_addi_with_i_bit = make_vu_upper(0x22, 0xF, 0, 1, 2) | 0x8000_0000;
    write_vu_instruction_pair(&mut fx.code, 0, lower_immediate, upper_addi_with_i_bit);

    fx.vu1.state_mut().i = 2.0;
    fx.vu1.state_mut().vf[1] = [1.0, 2.0, 3.0, 4.0];

    fx.vu1.execute(&fx.code, &mut fx.data, 0, 1);

    assert_eq!(
        fx.vu1.state().vf[2][0],
        0.0f32,
        "the ADDi result must stay in the FMAC pipeline"
    );
    assert_eq!(
        fx.vu1.state().i,
        7.0f32,
        "LOI must become visible after the higher instruction of the same pair"
    );
    resume(&mut fx.vu1, &fx.code, &mut fx.data, 3);
    assert_eq!(fx.vu1.state().vf[2][0], 3.0f32, "ADDi must use the old I for x");
    assert_eq!(fx.vu1.state().vf[2][1], 4.0f32, "ADDi must use the old I for y");
    assert_eq!(fx.vu1.state().vf[2][2], 5.0f32, "ADDi must use the old I for z");
    assert_eq!(fx.vu1.state().vf[2][3], 6.0f32, "ADDi must use the old I for w");
    assert_eq!(
        fx.vu1.state().i,
        7.0f32,
        "LOI must latch the lower immediate in I after the higher instruction runs"
    );
}

// upstream: ps2xTest/src/ps2_vu1_tests.cpp:286
#[test]
fn itof_converts_the_raw_signed_integer_bits_without_float_normalization() {
    let mut fx = Vu1Fixture::new();
    assert!(fx.initialize(), "the VU1 fixture must initialize");

    write_vu_instruction_pair(&mut fx.code, 0, 0, make_vu_upper_special(0x10, 0xF, 2, 1));

    let raw: [i32; 4] = [1, -16, 4096, -32768];
    for k in 0..4 {
        fx.vu1.state_mut().vf[1][k] = f32::from_bits(raw[k] as u32);
    }
    fx.vu1.execute(&fx.code, &mut fx.data, 0, 4);

    assert_eq!(
        fx.vu1.state().vf[2][0],
        1.0f32,
        "ITOF0 must not overwrite a whole pattern that looks like a denormal"
    );
    assert_eq!(
        fx.vu1.state().vf[2][1],
        -16.0f32,
        "ITOF0 must preserve negative whole patterns"
    );
    assert_eq!(
        fx.vu1.state().vf[2][2],
        4096.0f32,
        "ITOF0 must convert positive source bits to fixed point"
    );
    assert_eq!(
        fx.vu1.state().vf[2][3],
        -32768.0f32,
        "ITOF0 must convert negative source bits to fixed point"
    );
}

// upstream: ps2xTest/src/ps2_vu1_tests.cpp:312
#[test]
fn mtir_decodes_fsf_as_a_component_selector() {
    let mut fx = Vu1Fixture::new();
    assert!(fx.initialize(), "the VU1 fixture must initialize");

    for component in 0u32..4 {
        write_vu_instruction_pair(
            &mut fx.code,
            component as usize * 8,
            make_vu_lower_special(0x3C, 1, (component + 2) as u8, 0, component as u8),
            K_VU_UPPER_NOP,
        );
    }

    let raw: [u32; 4] = [0x0000_1111, 0x0000_2222, 0x0000_3333, 0x0000_4444];
    for k in 0..4 {
        fx.vu1.state_mut().vf[1][k] = f32::from_bits(raw[k]);
    }
    fx.vu1.execute(&fx.code, &mut fx.data, 0, 4);

    assert_eq!(fx.vu1.state().vi[2], 0x1111, "MTIR fsf=x must read VF.x");
    assert_eq!(fx.vu1.state().vi[3], 0x2222, "MTIR fsf=y must read VF.y");
    assert_eq!(fx.vu1.state().vi[4], 0x3333, "MTIR fsf=z must read VF.z");
    assert_eq!(fx.vu1.state().vi[5], 0x4444, "MTIR fsf=w must read VF.w");
}

// upstream: ps2xTest/src/ps2_vu1_tests.cpp:345
#[test]
fn lq_and_sq_use_vi_qword_addressing_and_destination_masks() {
    let mut fx = Vu1Fixture::new();
    assert!(fx.initialize(), "the VU1 fixture must initialize");

    let source_qw: [f32; 4] = [10.0, 20.0, 30.0, 40.0];
    let dest_qw: [f32; 4] = [-1.0, -2.0, -3.0, -4.0];
    write_vu_qword(&mut fx.data, 3, &source_qw);
    write_vu_qword(&mut fx.data, 5, &dest_qw);
    // LQ.yw vf4, 1(vi1)
    write_vu_instruction_pair(&mut fx.code, 0, make_vu_lq(0x5, 4, 1, 1), K_VU_UPPER_NOP);
    // SQ.xz vf4, 1(vi2)
    write_vu_instruction_pair(&mut fx.code, 8, make_vu_sq(0xA, 4, 2, 1), K_VU_UPPER_NOP);

    fx.vu1.state_mut().vi[1] = 2;
    fx.vu1.state_mut().vi[2] = 4;
    fx.vu1.state_mut().vf[4] = [100.0, 200.0, 300.0, 400.0];

    fx.vu1.execute(&fx.code, &mut fx.data, 0, 3);

    assert_eq!(
        fx.vu1.state().vf[4][1],
        200.0f32,
        "the LQ result must stay masked until its fourth cycle"
    );
    resume(&mut fx.vu1, &fx.code, &mut fx.data, 1);
    assert_eq!(fx.vu1.state().vf[4][0], 100.0f32, "LQ.yw doit preserver x");
    assert_eq!(fx.vu1.state().vf[4][1], 20.0f32, "LQ.yw must load y");
    assert_eq!(fx.vu1.state().vf[4][2], 300.0f32, "LQ.yw doit preserver z");
    assert_eq!(fx.vu1.state().vf[4][3], 40.0f32, "LQ.yw must load w");

    let mut stored = [0f32; 4];
    read_vu_qword(&fx.data, 5, &mut stored);
    assert_eq!(stored[0], 100.0f32, "SQ.xz doit stocker x");
    assert_eq!(stored[1], -2.0f32, "SQ.xz doit preserver y");
    assert_eq!(stored[2], 300.0f32, "SQ.xz doit stocker z");
    assert_eq!(stored[3], -4.0f32, "SQ.xz doit preserver w");
    assert_eq!(
        fx.vu1.state().cycles,
        4u64,
        "disjoint LQ/SQ lanes must issue without delaying the LQ writeback"
    );
}

// upstream: ps2xTest/src/ps2_vu1_tests.cpp:386
#[test]
fn integer_lower_ops_keep_vi0_hardwired_to_zero() {
    let mut fx = Vu1Fixture::new();
    assert!(fx.initialize(), "the VU1 fixture must initialize");

    // IADDIU vi2, vi1, 5
    write_vu_instruction_pair(&mut fx.code, 0, make_vu_iaddiu(2, 1, 5), K_VU_UPPER_NOP);
    // IADDIU vi0, vi2, 7
    write_vu_instruction_pair(&mut fx.code, 8, make_vu_iaddiu(0, 2, 7), K_VU_UPPER_NOP);
    // IADD vi3, vi2, vi1
    write_vu_instruction_pair(
        &mut fx.code,
        16,
        make_vu_lower_direct(0x30, 2, 1, 3, 0),
        K_VU_UPPER_NOP,
    );

    fx.vu1.state_mut().vi[0] = 99;
    fx.vu1.state_mut().vi[1] = 10;

    fx.vu1.execute(&fx.code, &mut fx.data, 0, 3);

    assert_eq!(
        fx.vu1.state().vi[2],
        15,
        "IADDIU must add the sign-extended immediate to the VI source"
    );
    assert_eq!(fx.vu1.state().vi[3], 25, "IADD must add the source VI registers");
    assert_eq!(fx.vu1.state().vi[0], 0, "VI0 doit rester cable a zero");
}

// upstream: ps2xTest/src/ps2_vu1_tests.cpp:406
#[test]
fn xtop_and_xitop_expose_vif_top_values_to_vi_registers() {
    let mut fx = Vu1Fixture::new();
    assert!(fx.initialize(), "the VU1 fixture must initialize");

    // XTOP vi2
    write_vu_instruction_pair(
        &mut fx.code,
        0,
        make_vu_lower_special(0x68, 0, 2, 0, 0),
        K_VU_UPPER_NOP,
    );
    // XITOP vi3
    write_vu_instruction_pair(
        &mut fx.code,
        8,
        make_vu_lower_special(0x69, 0, 3, 0, 0),
        K_VU_UPPER_NOP,
    );

    // upstream: execute(..., top = 0x123, itop = 0x2AB, ...). The Rust API does not take
    // these parameters: they are set on the state before execution.
    fx.vu1.state_mut().top = 0x123;
    fx.vu1.state_mut().itop = 0x2AB;
    fx.vu1.execute(&fx.code, &mut fx.data, 0, 2);

    assert_eq!(
        fx.vu1.state().vi[2],
        0x123,
        "XTOP must transfer TOP into the target VI register"
    );
    assert_eq!(
        fx.vu1.state().vi[3],
        0x2AB,
        "XITOP must transfer ITOP into the target VI register"
    );
}

// upstream: ps2xTest/src/ps2_vu1_tests.cpp:421
#[test]
fn lower_branch_commits_after_one_delay_slot_instruction() {
    let mut fx = Vu1Fixture::new();
    assert!(fx.initialize(), "the VU1 fixture must initialize");

    // target: pc = 24
    write_vu_instruction_pair(&mut fx.code, 0, make_vu_branch(2), K_VU_UPPER_NOP);
    // delay slot
    write_vu_instruction_pair(&mut fx.code, 8, make_vu_iaddiu(1, 0, 1), K_VU_UPPER_NOP);
    // sautee
    write_vu_instruction_pair(&mut fx.code, 16, make_vu_iaddiu(2, 0, 99), K_VU_UPPER_NOP);
    // branch target
    write_vu_instruction_pair(&mut fx.code, 24, make_vu_iaddiu(3, 0, 7), K_VU_UPPER_NOP);

    fx.vu1.execute(&fx.code, &mut fx.data, 0, 3);

    assert_eq!(fx.vu1.state().vi[1], 1, "the delay slot must execute");
    assert_eq!(
        fx.vu1.state().vi[2],
        0,
        "the instruction between the slot and the target must be skipped"
    );
    assert_eq!(
        fx.vu1.state().vi[3],
        7,
        "the branch target must execute after the slot"
    );
}
