//! VU1: flag opcodes, four-cycle flag pipeline, FMAC normalisation and
//! reserved opcodes.
//!
//! Origin: ran-j/PS2Recomp, commit e563698 (GPL-3.0)
//!   ps2xTest/src/ps2_vu1_tests.cpp:1471-1714
//!     - "VU1 status-immediate ops decode IMM12 and their target VI"
//!     - "VU1 FSSET enters the four-cycle flag pipeline"
//!     - "VU1 has one flag pipeline and FSSET wins a same-pair conflict"
//!     - "VU1 FMAC flags respect destination lanes and become visible after four cycles"
//!     - "VU1 CLIP and FCGET share the four-cycle flag timeline"
//!     - "VU1 FMAC normalizes overflow and underflow before writing results"
//!     - "FMAC product contributes Z/S/U/O sticky flags"
//!     - "reserved opcodes stop before executing or corrupting state"
//!
//! These cases describe the contract of the flag pipeline: FSEQ/FSSET/FSAND/FSOR
//! (12-bit immediate), FMEQ/FMAND/FCGET (register), CLIP, and the delayed
//! visibility of four cycles. They are the specification to reach: the current port of
//! `src/vu1p/core.rs` has neither the upper stage (FMAC), nor flag opcodes, nor
//! `resume`, nor a stop on a reserved opcode, so these eight tests
//! fail until these capabilities are ported (see the report).
//!
//! Port mapping:
//!   - upstream `Vu1Fixture` -> local `Vu1Fixture` (code + 16 KB data).
//!   - `PS2_VU1_CODE_SIZE` / `PS2_VU1_DATA_SIZE` -> `VU_CODE_SIZE` / `VU_DATA_SIZE`.
//!   - `vu1.execute(..., gs, &mem, 0, 0, 0, n)` -> `execute(&code, &mut data, 0, n)`.
//!     Upstream passes `GS` and `PS2Memory` for memory tracking; these cases do not
//!     depend on them, and our API does not expose them.
//!   - `vu1.resume(..., gs, &mem, 0, 0, n)` has no equivalent: the local helper
//!     `resume` restarts `execute` from the current PC for `n` cycles.

use ps2_rt::vu1p::core::{VU_CODE_SIZE, VU_DATA_SIZE};
use ps2_rt::vu1p::Vu1;

/// Upper NOP (`kVuUpperNop` upstream).
const UPPER_NOP: u32 = 0x0000_02FF;

/// Writes an instruction pair (low, then high) at address `pc`.
///
/// upstream: ps2xTest/src/ps2_vu1_tests.cpp:174 (writeVuInstructionPair)
fn write_pair(code: &mut [u8], pc: usize, lower: u32, upper: u32) {
    code[pc..pc + 4].copy_from_slice(&lower.to_le_bytes());
    code[pc + 4..pc + 8].copy_from_slice(&upper.to_le_bytes());
}

/// Flag opcode with a 12-bit immediate (FSEQ/FSSET/FSAND/FSOR).
///
/// upstream: ps2xTest/src/ps2_vu1_tests.cpp:96 (makeVuFlagImmediate)
fn make_vu_flag_immediate(opcode: u8, target_vi: u8, immediate: u16) -> u32 {
    ((opcode & 0x7f) as u32) << 25
        | (((immediate >> 11) & 0x1) as u32) << 21
        | ((target_vi & 0xf) as u32) << 16
        | (immediate & 0x7ff) as u32
}

/// Register flag opcode (FMEQ/FMAND/FCGET...).
///
/// upstream: ps2xTest/src/ps2_vu1_tests.cpp:104 (makeVuFlagRegister)
fn make_vu_flag_register(opcode: u8, target_vi: u8, source_vi: u8) -> u32 {
    ((opcode & 0x7f) as u32) << 25
        | ((target_vi & 0xf) as u32) << 16
        | ((source_vi & 0xf) as u32) << 11
}

/// High instruction (FMAC / special).
///
/// upstream: ps2xTest/src/ps2_vu1_tests.cpp:77 (makeVuUpper)
fn make_vu_upper(op: u8, dest: u8, ft: u8, fs: u8, fd: u8) -> u32 {
    ((dest & 0xf) as u32) << 21
        | ((ft & 0x1f) as u32) << 16
        | ((fs & 0x1f) as u32) << 11
        | ((fd & 0x1f) as u32) << 6
        | (op & 0x3f) as u32
}

/// High special instruction (CLIP 0x1F...).
///
/// upstream: ps2xTest/src/ps2_vu1_tests.cpp:86 (makeVuUpperSpecial)
fn make_vu_upper_special(special_op: u8, dest: u8, ft: u8, fs: u8) -> u32 {
    ((dest & 0xf) as u32) << 21
        | ((ft & 0x1f) as u32) << 16
        | ((fs & 0x1f) as u32) << 11
        | ((special_op & 0x7c) as u32) << 4
        | (special_op & 0x3) as u32
        | 0x3c
}

/// IADDIU (0x08): vi[it] = vi[is] + imm11.
///
/// upstream: ps2xTest/src/ps2_vu1_tests.cpp:128 (makeVuIaddiu)
fn make_vu_iaddiu(it: u8, is: u8, imm: i16) -> u32 {
    (0x08u32 << 25)
        | ((it & 0xf) as u32) << 16
        | ((is & 0xf) as u32) << 11
        | (imm as u32 & 0x7ff)
}

/// Upstream fixture: micro-memory and VU1 data memory set to zero.
struct Vu1Fixture {
    vu1: Vu1,
    code: Vec<u8>,
    data: Vec<u8>,
}

impl Vu1Fixture {
    fn new() -> Self {
        Self {
            vu1: Vu1::new(),
            code: vec![0u8; VU_CODE_SIZE],
            data: vec![0u8; VU_DATA_SIZE],
        }
    }

    fn write_pair(&mut self, pc: usize, lower: u32, upper: u32) {
        write_pair(&mut self.code, pc, lower, upper);
    }

    /// Upstream `execute`: `entry` in bytes, `steps` = number of cycles.
    fn run(&mut self, steps: u64) -> u64 {
        self.vu1.execute(&self.code, &mut self.data, 0, steps)
    }

    /// Upstream `resume`: resumes at the current PC for `cycles` cycles.
    ///
    /// The `vu1p` API does not expose `resume`; `execute` forces `pc = entry`, so we pass
    /// it the current PC back. The in-flight pipeline state (delay slot,
    /// pending flags) is not kept by this detour: to be replaced by a real
    /// `resume` on the src side.
    fn resume(&mut self, cycles: u64) -> u64 {
        let pc = self.vu1.state().pc;
        self.vu1.execute(&self.code, &mut self.data, pc, cycles)
    }
}

/// upstream: ps2xTest/src/ps2_vu1_tests.cpp:1471
#[test]
fn vu1_status_immediate_ops_decode_imm12_and_their_target_vi() {
    let mut fx = Vu1Fixture::new();

    fx.write_pair(0, make_vu_flag_immediate(0x14, 5, 0x812), UPPER_NOP);
    fx.write_pair(8, make_vu_flag_immediate(0x16, 6, 0x810), UPPER_NOP);
    fx.write_pair(16, make_vu_flag_immediate(0x17, 7, 0x040), UPPER_NOP);

    fx.vu1.state_mut().status = 0x812;
    fx.run(3);

    assert_eq!(
        fx.vu1.state().vi[5],
        1,
        "FSEQ must compare the 12 bits of the immediate and write IT"
    );
    assert_eq!(
        fx.vu1.state().vi[6],
        0x810,
        "FSAND must return the 12-bit masked status in IT"
    );
    assert_eq!(
        fx.vu1.state().vi[7],
        0x852,
        "FSOR must return the 12-bit OR value, not a boolean"
    );
    assert_eq!(
        fx.vu1.state().vi[1],
        0,
        "status-immediate opcodes must not hardcode VI1"
    );
}

/// upstream: ps2xTest/src/ps2_vu1_tests.cpp:1502
#[test]
fn vu1_fsset_enters_the_four_cycle_flag_pipeline() {
    let mut fx = Vu1Fixture::new();

    fx.write_pair(0, make_vu_flag_immediate(0x15, 0, 0xA80), UPPER_NOP);

    fx.vu1.state_mut().status = 0x015;
    fx.run(3);
    assert_eq!(
        fx.vu1.state().status,
        0x015,
        "FSSET must not be visible before four cycles have elapsed"
    );

    fx.resume(1);
    assert_eq!(
        fx.vu1.state().status,
        0xA95,
        "FSSET must replace the sticky bits while preserving the current and D/I bits"
    );
}

/// upstream: ps2xTest/src/ps2_vu1_tests.cpp:1526
#[test]
fn vu1_has_one_flag_pipeline_and_fsset_wins_a_same_pair_conflict() {
    let mut fx = Vu1Fixture::new();

    fx.write_pair(
        0,
        make_vu_flag_immediate(0x15, 0, 0xA80),
        make_vu_upper(0x28, 0xA, 2, 1, 3),
    );
    for pc in (8usize..=32).step_by(8) {
        fx.write_pair(pc, 0, UPPER_NOP);
    }

    fx.vu1.state_mut().vf[1][0] = 1.0;
    fx.vu1.state_mut().vf[1][2] = -3.0;
    fx.vu1.state_mut().vf[2][0] = -1.0;
    fx.vu1.state_mut().vf[2][2] = 1.0;

    fx.run(5);

    assert_eq!(
        fx.vu1.state().mac,
        0x28,
        "an FSSET in the same pair only clears STATUS, not the upper stage MAC result"
    );
    assert_eq!(
        fx.vu1.state().status,
        0xA80,
        "the single flag pipeline must validate the FSSET sticky bits"
    );
}

/// upstream: ps2xTest/src/ps2_vu1_tests.cpp:1553
#[test]
fn vu1_fmac_flags_respect_destination_lanes_and_become_visible_after_four_cycles() {
    let mut fx = Vu1Fixture::new();

    fx.write_pair(0, 0, make_vu_upper(0x28, 0xA, 2, 1, 3));
    fx.write_pair(8, make_vu_flag_register(0x18, 6, 7), UPPER_NOP);
    fx.write_pair(16, 0, UPPER_NOP);
    fx.write_pair(24, 0, UPPER_NOP);
    fx.write_pair(32, make_vu_flag_register(0x1A, 4, 5), UPPER_NOP);

    fx.vu1.state_mut().vf[1][0] = 1.0;
    fx.vu1.state_mut().vf[1][2] = -3.0;
    fx.vu1.state_mut().vf[2][0] = -1.0;
    fx.vu1.state_mut().vf[2][2] = 1.0;
    fx.vu1.state_mut().vi[5] = 0xFFFF;
    fx.vu1.state_mut().vi[7] = 0;

    fx.run(3);

    assert_eq!(
        fx.vu1.state().mac,
        0,
        "FMAC flags must stay hidden until four cycles have elapsed"
    );
    assert_eq!(
        fx.vu1.state().vi[6],
        1,
        "FMEQ before the validation cycle must observe the old MAC flags"
    );

    fx.resume(2);

    assert_eq!(
        fx.vu1.state().mac,
        0x28,
        "ADD.xz must signal zero only on x and sign only on z"
    );
    assert_eq!(
        fx.vu1.state().status,
        0xC3,
        "FMAC validation must update the current Z/S and accumulate their sticky bits"
    );
    assert_eq!(
        fx.vu1.state().vi[4],
        0x28,
        "FMAND at the validation cycle must observe the new MAC flags"
    );
}

/// upstream: ps2xTest/src/ps2_vu1_tests.cpp:1602
#[test]
fn vu1_clip_and_fcget_share_the_four_cycle_flag_timeline() {
    let mut fx = Vu1Fixture::new();

    fx.write_pair(0, 0, make_vu_upper_special(0x1F, 0, 2, 1));
    fx.write_pair(8, make_vu_flag_register(0x1C, 3, 0), UPPER_NOP);
    fx.write_pair(16, 0, UPPER_NOP);
    fx.write_pair(24, 0, UPPER_NOP);
    fx.write_pair(32, make_vu_flag_register(0x1C, 4, 0), UPPER_NOP);

    fx.vu1.state_mut().vf[1][0] = 2.0;
    fx.vu1.state_mut().vf[2][3] = 1.0;
    fx.run(5);

    assert_eq!(
        fx.vu1.state().vi[3],
        0,
        "FCGET before cycle four must observe the old CLIP value"
    );
    assert_eq!(
        fx.vu1.state().vi[4],
        1,
        "FCGET at cycle four must observe the valid CLIP +X bit"
    );
    assert_eq!(
        fx.vu1.state().clip,
        1,
        "CLIP must shift and validate the six new comparison bits"
    );
}

/// upstream: ps2xTest/src/ps2_vu1_tests.cpp:1636
#[test]
fn vu1_fmac_normalizes_overflow_and_underflow_before_writing_results() {
    let mut fx = Vu1Fixture::new();

    fx.write_pair(0, 0, make_vu_upper(0x2A, 0xF, 2, 1, 3));

    // Upstream's std::numeric_limits<float>::max() / ::min(): the finite max and the
    // smallest positive **normal** float (not f32::MIN, which is the most negative).
    fx.vu1.state_mut().vf[1][0] = f32::MAX;
    fx.vu1.state_mut().vf[1][1] = f32::MIN_POSITIVE;
    fx.vu1.state_mut().vf[1][2] = -2.0;
    fx.vu1.state_mut().vf[1][3] = 0.0;
    fx.vu1.state_mut().vf[2][0] = 2.0;
    fx.vu1.state_mut().vf[2][1] = 0.5;
    fx.vu1.state_mut().vf[2][2] = 1.0;
    fx.vu1.state_mut().vf[2][3] = 1.0;

    fx.run(5);

    assert_eq!(
        fx.vu1.state().mac,
        0x8425,
        "MUL must signal overflow on x, underflow + zero on y, sign on z and zero on w"
    );
    assert_eq!(
        fx.vu1.state().status,
        0x3CF,
        "the current and sticky statuses must summarize Z/S/U/O"
    );
    assert_eq!(
        fx.vu1.state().vf[3][0],
        f32::MAX,
        "overflow must saturate to the largest finite VU value"
    );
    assert_eq!(
        fx.vu1.state().vf[3][1],
        0.0,
        "underflow must be brought back to a signed zero before the write"
    );
}

/// upstream: ps2xTest/src/ps2_vu1_tests.cpp:1668
#[test]
fn fmac_product_contributes_z_s_u_o_sticky_flags() {
    let mut fx = Vu1Fixture::new();

    fx.write_pair(0, 0, make_vu_upper(0x29, 0x8, 2, 1, 3)); // MADD.x

    fx.vu1.state_mut().acc[0] = 1.0;
    fx.vu1.state_mut().vf[1][0] = f32::MIN_POSITIVE;
    fx.vu1.state_mut().vf[2][0] = 0.5;
    fx.run(5);

    assert_eq!(
        fx.vu1.state().vf[3][0],
        1.0,
        "the accumulated FMAC result must stay normal"
    );
    assert_eq!(
        fx.vu1.state().mac,
        0,
        "the MAC flags must describe the final accumulated value"
    );
    assert_eq!(
        fx.vu1.state().status,
        0x140,
        "the underflowing product must set the sticky Z and U bits"
    );
}

/// upstream: ps2xTest/src/ps2_vu1_tests.cpp:1693
#[test]
fn reserved_opcodes_stop_before_executing_or_corrupting_state() {
    let mut fx = Vu1Fixture::new();

    fx.write_pair(0, 0, 0x30);
    fx.write_pair(8, make_vu_iaddiu(1, 0, 7), UPPER_NOP);

    fx.run(8);

    assert_eq!(
        fx.vu1.state().cycles,
        0u64,
        "a reserved opcode must stop before consuming its issue cycle"
    );
    assert_eq!(
        fx.vu1.state().pc,
        0,
        "a reserved opcode must keep the diagnostic PC"
    );
    assert_eq!(
        fx.vu1.state().vi[1],
        0,
        "the instruction after a reserved opcode must not be executed"
    );
}
