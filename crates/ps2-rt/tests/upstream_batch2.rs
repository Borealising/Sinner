//! VU1: port of upstream cases #9 to #16 (upper/lower pairs, dependencies,
//! FDIV/SQRT).
//!
//! Origin: ran-j/PS2Recomp, commit e563698 (GPL-3.0)
//!   ps2xTest/src/ps2_vu1_tests.cpp:439..691
//!   ps2xRuntime/src/lib/vu/ps2_vu1_lower.cpp, ps2_vu1_upper.cpp,
//!   ps2_vu1_core.cpp (execute / resume, budget in cycles)
//!
//! Licence: GPL-3.0 (identical to this crate, see Cargo.toml).
//!
//! Rules carried by these cases:
//!   - the lower and the upper of the same pair both read the VF state from BEFORE
//!     the pair; an upper write is only visible after its FMAC writeback
//!     (four cycles), so an SQ/LQI of the same pair sees the old value;
//!   - when lower and upper write the same register, only the colliding lower
//!     write is suppressed; the rest of the lower instruction (LQI post-increment,
//!     VI write) is committed;
//!   - an FMAC dependency only stalls the lanes actually read (the stall and
//!     the dependency writeback both count in cycles);
//!   - ACC is passed to the next upper without a dependency stall;
//!   - ILW is only visible after four cycles, the next IALU waits;
//!   - DIV/SQRT write Q after seven cycles, WAITQ exposes it; the FDIV unit
//!     is shared and serialises two back-to-back scalar operations.
//!
//! Prerequisites on the port side: upper stage (FMAC, ADDA/MADD, LQI/MOVE), FDIV/SQRT,
//! WAITQ and the execution budget in CYCLES. While they are missing, the assertions
//! that depend on them fail: this is intended, they describe the expected behaviour
//! of the port.

use ps2_rt::vu1p::core::{VU_CODE_SIZE, VU_DATA_SIZE};
use ps2_rt::vu1p::Vu1;

/// upstream: ps2xTest/src/ps2_vu1_tests.cpp:16 (kVuUpperNop).
const VU_UPPER_NOP: u32 = 0x0000_02FF;

// ---------------------------------------------------------------------------
// Helpers translated from upstream (ps2xTest/src/ps2_vu1_tests.cpp:55..213).
// ---------------------------------------------------------------------------

/// upstream: makeVuLowerSpecial (line 55).
fn make_vu_lower_special(special_op: u8, is: u8, it: u8, id: u8, dest: u8) -> u32 {
    (0x40u32 << 25)
        | ((dest as u32 & 0xF) << 21)
        | ((it as u32 & 0x1F) << 16)
        | ((is as u32 & 0x1F) << 11)
        | ((id as u32 & 0x1F) << 6)
        | ((special_op as u32 & 0x7C) << 4)
        | (special_op as u32 & 0x3)
        | 0x3C
}

/// upstream: makeVuUpper (line 77).
fn make_vu_upper(op: u8, dest: u8, ft: u8, fs: u8, fd: u8) -> u32 {
    ((dest as u32 & 0xF) << 21)
        | ((ft as u32 & 0x1F) << 16)
        | ((fs as u32 & 0x1F) << 11)
        | ((fd as u32 & 0x1F) << 6)
        | (op as u32 & 0x3F)
}

/// upstream: makeVuUpperSpecial (line 86).
fn make_vu_upper_special(special_op: u8, dest: u8, ft: u8, fs: u8) -> u32 {
    ((dest as u32 & 0xF) << 21)
        | ((ft as u32 & 0x1F) << 16)
        | ((fs as u32 & 0x1F) << 11)
        | ((special_op as u32 & 0x7C) << 4)
        | (special_op as u32 & 0x3)
        | 0x3C
}

/// upstream: makeVuSq (line 119).
fn make_vu_sq(dest: u8, source_vf: u8, base_vi: u8, imm: i16) -> u32 {
    (0x01u32 << 25)
        | ((dest as u32 & 0xF) << 21)
        | ((base_vi as u32 & 0xF) << 16)
        | ((source_vf as u32 & 0x1F) << 11)
        | (imm as u32 & 0x7FF)
}

/// upstream: makeVuIaddiu (line 128).
fn make_vu_iaddiu(it: u8, is: u8, imm: i16) -> u32 {
    (0x08u32 << 25)
        | ((it as u32 & 0xF) << 16)
        | ((is as u32 & 0xF) << 11)
        | (imm as u32 & 0x7FF)
}

/// upstream: makeVuIlw (line 155).
fn make_vu_ilw(dest: u8, target_vi: u8, base_vi: u8, imm: i16) -> u32 {
    (0x04u32 << 25)
        | ((dest as u32 & 0xF) << 21)
        | ((target_vi as u32 & 0xF) << 16)
        | ((base_vi as u32 & 0xF) << 11)
        | (imm as u32 & 0x7FF)
}

/// upstream: makeVuDiv (line 164) — Q = vf[fs][fsf] / vf[ft][ftf].
fn make_vu_div(fs: u8, ft: u8, fsf: u8, ftf: u8) -> u32 {
    make_vu_lower_special(0x38, fs, ft, 0, ((ftf & 0x3) << 2) | (fsf & 0x3))
}

/// upstream: makeVuSqrt (line 169) — Q = sqrt(abs(vf[ft][ftf])).
fn make_vu_sqrt(ft: u8, ftf: u8) -> u32 {
    make_vu_lower_special(0x39, 0, ft, 0, (ftf & 0x3) << 2)
}

/// upstream: writeVuInstructionPair (line 174).
fn write_vu_instruction_pair(code: &mut [u8], pc: usize, lower: u32, upper: u32) {
    code[pc..pc + 4].copy_from_slice(&lower.to_le_bytes());
    code[pc + 4..pc + 8].copy_from_slice(&upper.to_le_bytes());
}

/// upstream: writeVuQword (line 205).
fn write_vu_qword(data: &mut [u8], qword_index: usize, values: [f32; 4]) {
    for (k, v) in values.iter().enumerate() {
        data[qword_index * 16 + k * 4..qword_index * 16 + k * 4 + 4]
            .copy_from_slice(&v.to_bits().to_le_bytes());
    }
}

/// upstream: readVuQword (line 210).
fn read_vu_qword(data: &[u8], qword_index: usize, values: &mut [f32; 4]) {
    for k in 0..4 {
        let base = qword_index * 16 + k * 4;
        values[k] = f32::from_bits(u32::from_le_bytes([
            data[base],
            data[base + 1],
            data[base + 2],
            data[base + 3],
        ]));
    }
}

fn make_vu() -> (Vu1, Vec<u8>, Vec<u8>) {
    (
        Vu1::new(),
        vec![0u8; VU_CODE_SIZE],
        vec![0u8; VU_DATA_SIZE],
    )
}

// ---------------------------------------------------------------------------
// Adaptation of the execution API.
//
// Upstream (ps2x_vu1.h:51..60) exposes `execute(..., maxCycles)` then
// `resume(..., maxCycles)` which resumes at the saved pc with a new budget
// of CYCLES. The port only has `execute(code, data, entry, max_steps)`: the budget
// is a number of instruction PAIRS and `execute` resets the pc to
// `entry`. These two adapters keep the shape of the upstream cases:
//   - budget: 1 pair = 1 base cycle (stalls are not yet counted on the port side,
//     hence the `cycles` differences to expect);
//   - resume: restart from the current pc, which reproduces the resumption for
//     linear code (none of these cases contains a branch, so no
//     delay slot in flight is lost).
//
// MISSING API: `resume(...)` and the budget in cycles are not ported.
// ---------------------------------------------------------------------------
fn execute_cycles(vu: &mut Vu1, code: &[u8], data: &mut [u8], max_cycles: u64) -> u64 {
    vu.execute(code, data, 0, max_cycles)
}

fn resume_cycles(vu: &mut Vu1, code: &[u8], data: &mut [u8], max_cycles: u64) -> u64 {
    let pc = vu.state().pc;
    vu.execute(code, data, pc, max_cycles)
}

// ---------------------------------------------------------------------------
// #9 — upstream: ps2xTest/src/ps2_vu1_tests.cpp:439
// ---------------------------------------------------------------------------
#[test]
fn lower_side_sees_old_vf_value_when_upper_writes_the_same_register() {
    let (mut vu1, mut code, mut data) = make_vu();

    write_vu_instruction_pair(
        &mut code,
        0,
        make_vu_sq(0xF, 1, 1, 0),                // SQ.xyzw vf1, 0(vi1)
        make_vu_upper(0x28, 0xF, 3, 2, 1),       // ADD.xyzw vf1, vf2, vf3
    );

    vu1.state_mut().vi[1] = 6;
    vu1.state_mut().vf[1] = [1.0, 2.0, 3.0, 4.0];
    vu1.state_mut().vf[2] = [10.0, 20.0, 30.0, 40.0];
    vu1.state_mut().vf[3] = [100.0, 200.0, 300.0, 400.0];

    execute_cycles(&mut vu1, &code, &mut data, 2);

    let mut stored = [0.0f32; 4];
    read_vu_qword(&data, 6, &mut stored);
    assert_eq!(stored[0], 1.0, "SQ should observe old VF value for x");
    assert_eq!(stored[1], 2.0, "SQ should observe old VF value for y");
    assert_eq!(stored[2], 3.0, "SQ should observe old VF value for z");
    assert_eq!(stored[3], 4.0, "SQ should observe old VF value for w");

    resume_cycles(&mut vu1, &code, &mut data, 2);
    assert_eq!(
        vu1.state().vf[1][0],
        110.0,
        "upper ADD should write x after lower read"
    );
    assert_eq!(
        vu1.state().vf[1][1],
        220.0,
        "upper ADD should write y after lower read"
    );
    assert_eq!(
        vu1.state().vf[1][2],
        330.0,
        "upper ADD should write z after lower read"
    );
    assert_eq!(
        vu1.state().vf[1][3],
        440.0,
        "upper ADD should write w after lower read"
    );
}

// ---------------------------------------------------------------------------
// #10 — upstream: ps2xTest/src/ps2_vu1_tests.cpp:480
// ---------------------------------------------------------------------------
#[test]
fn upper_suppresses_only_the_colliding_lower_vf_write() {
    let (mut vu1, mut code, mut data) = make_vu();

    write_vu_qword(&mut data, 5, [90.0, 91.0, 92.0, 93.0]);
    write_vu_instruction_pair(
        &mut code,
        0,
        make_vu_lower_special(0x34, 1, 1, 0, 0xF), // LQI.xyzw vf1, (vi1++)
        make_vu_upper(0x28, 0x8, 3, 2, 1),        // ADD.x vf1, vf2, vf3
    );

    vu1.state_mut().vi[1] = 5;
    vu1.state_mut().vf[1] = [1.0, 2.0, 3.0, 4.0];
    vu1.state_mut().vf[2][0] = 10.0;
    vu1.state_mut().vf[3][0] = 100.0;

    execute_cycles(&mut vu1, &code, &mut data, 1);

    assert_eq!(
        vu1.state().vf[1][0],
        1.0,
        "upper write should remain pending until the FMAC writeback cycle"
    );
    assert_eq!(
        vu1.state().vi[1],
        6,
        "LQI post-increment should commit after one cycle"
    );

    resume_cycles(&mut vu1, &code, &mut data, 3);
    assert_eq!(vu1.state().vf[1][0], 110.0, "upper x should be written");
    assert_eq!(
        vu1.state().vf[1][1],
        2.0,
        "discarded lower must not leak y into the upper result"
    );
    assert_eq!(
        vu1.state().vf[1][2],
        3.0,
        "discarded lower must not leak z into the upper result"
    );
    assert_eq!(
        vu1.state().vf[1][3],
        4.0,
        "discarded lower must not leak w into the upper result"
    );
    assert_eq!(
        vu1.state().vi[1],
        6,
        "LQI post-increment must survive suppression of its colliding VF write"
    );
}

// ---------------------------------------------------------------------------
// #11 — upstream: ps2xTest/src/ps2_vu1_tests.cpp:525
// ---------------------------------------------------------------------------
#[test]
fn upper_and_lower_both_read_the_pre_pair_vf_state() {
    let (mut vu1, mut code, mut data) = make_vu();

    write_vu_instruction_pair(
        &mut code,
        0,
        make_vu_lower_special(0x30, 1, 2, 0, 0x8), // MOVE.x vf2, vf1
        make_vu_upper(0x28, 0x8, 3, 2, 1),        // ADD.x vf1, vf2, vf3
    );

    vu1.state_mut().vf[1][0] = 10.0;
    vu1.state_mut().vf[2][0] = 20.0;
    vu1.state_mut().vf[3][0] = 1.0;

    execute_cycles(&mut vu1, &code, &mut data, 1);
    resume_cycles(&mut vu1, &code, &mut data, 3);

    assert_eq!(
        vu1.state().vf[1][0],
        21.0,
        "upper must read vf2 before lower MOVE overwrites it"
    );
    assert_eq!(
        vu1.state().vf[2][0],
        10.0,
        "lower must read vf1 before upper ADD overwrites it"
    );
}

// ---------------------------------------------------------------------------
// #12 — upstream: ps2xTest/src/ps2_vu1_tests.cpp:552
// ---------------------------------------------------------------------------
#[test]
fn fmac_dependency_stalls_only_the_lanes_that_are_read() {
    let (mut vu1, mut code, mut data) = make_vu();

    write_vu_instruction_pair(
        &mut code,
        0,
        0,
        make_vu_upper(0x28, 0x8, 2, 1, 3), // ADD.x vf3, vf1, vf2
    );
    write_vu_instruction_pair(
        &mut code,
        8,
        0,
        make_vu_upper(0x28, 0x8, 2, 3, 4), // ADD.x vf4, vf3, vf2
    );

    vu1.state_mut().vf[1][0] = 1.0;
    vu1.state_mut().vf[2][0] = 2.0;

    execute_cycles(&mut vu1, &code, &mut data, 5);

    assert_eq!(
        vu1.state().vf[4][0],
        0.0,
        "the dependent result should remain pending until its own writeback"
    );

    resume_cycles(&mut vu1, &code, &mut data, 3);
    assert_eq!(
        vu1.state().vf[4][0],
        5.0,
        "dependent ADD should consume the completed x lane"
    );
    assert_eq!(
        vu1.state().cycles,
        8u64,
        "dependency stall and the dependent FMAC writeback must both consume cycles"
    );
}

// ---------------------------------------------------------------------------
// #13 — upstream: ps2xTest/src/ps2_vu1_tests.cpp:582
// ---------------------------------------------------------------------------
#[test]
fn acc_forwarding_feeds_the_next_upper_instruction_without_a_dependency_stall() {
    let (mut vu1, mut code, mut data) = make_vu();

    write_vu_instruction_pair(
        &mut code,
        0,
        0,
        make_vu_upper_special(0x28, 0x8, 2, 1), // ADDA.x acc, vf1, vf2
    );
    write_vu_instruction_pair(
        &mut code,
        8,
        0,
        make_vu_upper(0x29, 0x8, 4, 3, 5), // MADD.x vf5, vf3, vf4
    );

    vu1.state_mut().vf[1][0] = 1.0;
    vu1.state_mut().vf[2][0] = 10.0;
    vu1.state_mut().vf[3][0] = 2.0;
    vu1.state_mut().vf[4][0] = 3.0;

    execute_cycles(&mut vu1, &code, &mut data, 5);

    assert_eq!(
        vu1.state().acc[0],
        11.0,
        "ADDA should forward ACC to the following upper instruction"
    );
    assert_eq!(
        vu1.state().vf[5][0],
        17.0,
        "MADD should consume the forwarded ACC value without stalling"
    );
    assert_eq!(
        vu1.state().cycles,
        5u64,
        "ACC forwarding must not introduce a four-cycle dependency stall"
    );
}

// ---------------------------------------------------------------------------
// #14 — upstream: ps2xTest/src/ps2_vu1_tests.cpp:611
// ---------------------------------------------------------------------------
#[test]
fn ilw_result_becomes_visible_after_four_cycles_before_ialu_consumes_it() {
    let (mut vu1, mut code, mut data) = make_vu();

    // upstream: const uint32_t source[4] = {0x1234, 0, 0, 0} copied to qword 2.
    let source = [0x1234u32, 0, 0, 0];
    for (k, v) in source.iter().enumerate() {
        data[2 * 16 + k * 4..2 * 16 + k * 4 + 4].copy_from_slice(&v.to_le_bytes());
    }
    write_vu_instruction_pair(&mut code, 0, make_vu_ilw(0x8, 2, 1, 0), VU_UPPER_NOP);
    write_vu_instruction_pair(&mut code, 8, make_vu_iaddiu(3, 2, 1), VU_UPPER_NOP);

    vu1.state_mut().vi[1] = 2;
    execute_cycles(&mut vu1, &code, &mut data, 5);

    assert_eq!(
        vu1.state().vi[2],
        0x1234,
        "ILW should commit the selected word after four cycles"
    );
    assert_eq!(
        vu1.state().vi[3],
        0x1235,
        "IADDIU should wait for and consume the ILW result"
    );
    assert_eq!(
        vu1.state().cycles,
        5u64,
        "ILW-to-IALU dependency should account for all stalled cycles"
    );
}

// ---------------------------------------------------------------------------
// #15 — upstream: ps2xTest/src/ps2_vu1_tests.cpp:637
// ---------------------------------------------------------------------------
#[test]
fn div_and_sqrt_update_the_q_register_from_selected_vector_components() {
    let (mut vu1, mut code, mut data) = make_vu();

    write_vu_instruction_pair(&mut code, 0, make_vu_div(1, 2, 1, 2), VU_UPPER_NOP); // Q = vf1.y / vf2.z
    write_vu_instruction_pair(&mut code, 8, make_vu_lower_special(0x3B, 0, 0, 0, 0), VU_UPPER_NOP); // WAITQ
    write_vu_instruction_pair(&mut code, 16, make_vu_sqrt(3, 3), VU_UPPER_NOP); // Q = sqrt(abs(vf3.w))
    write_vu_instruction_pair(&mut code, 24, make_vu_lower_special(0x3B, 0, 0, 0, 0), VU_UPPER_NOP); // WAITQ

    vu1.state_mut().vf[1][1] = 18.0;
    vu1.state_mut().vf[2][2] = 3.0;
    vu1.state_mut().vf[3][3] = 25.0;

    execute_cycles(&mut vu1, &code, &mut data, 8);
    assert_eq!(
        vu1.state().q,
        6.0,
        "WAITQ should expose DIV after its seven-cycle latency"
    );
    assert_eq!(
        vu1.state().cycles,
        8u64,
        "maxCycles should count FDIV stalls as elapsed VU cycles"
    );

    resume_cycles(&mut vu1, &code, &mut data, 8);
    assert_eq!(
        vu1.state().q,
        5.0,
        "WAITQ should expose SQRT after its seven-cycle latency"
    );
}

// ---------------------------------------------------------------------------
// #16 — upstream: ps2xTest/src/ps2_vu1_tests.cpp:661
// ---------------------------------------------------------------------------
#[test]
fn fdiv_resource_serializes_back_to_back_scalar_operations() {
    let (mut vu1, mut code, mut data) = make_vu();

    write_vu_instruction_pair(&mut code, 0, make_vu_div(1, 2, 0, 0), VU_UPPER_NOP); // Q = vf1.x / vf2.x
    // Must wait for the shared FDIV unit.
    write_vu_instruction_pair(&mut code, 8, make_vu_sqrt(3, 0), VU_UPPER_NOP);
    write_vu_instruction_pair(
        &mut code,
        16,
        make_vu_lower_special(0x3B, 0, 0, 0, 0), // WAITQ
        VU_UPPER_NOP,
    );

    vu1.state_mut().vf[1][0] = 18.0;
    vu1.state_mut().vf[2][0] = 3.0;
    vu1.state_mut().vf[3][0] = 25.0;

    execute_cycles(&mut vu1, &code, &mut data, 15);

    assert_eq!(
        vu1.state().q,
        5.0,
        "the second FDIV operation should commit the final Q value"
    );
    assert_eq!(
        vu1.state().cycles,
        15u64,
        "back-to-back FDIV operations should include the resource stall"
    );
}
