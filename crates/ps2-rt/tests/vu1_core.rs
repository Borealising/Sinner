//! VU1: execution loop, control flow, integers.
//!
//! Origin: ran-j/PS2Recomp, commit e563698 (GPL-3.0)
//!   ps2xTest/src/ps2_vu1_tests.cpp ("lower branch commits after one delay-slot
//!       instruction", "conditional branch sees the previous VI value")
//!   ps2xRuntime/src/lib/vu/ps2_vu1_core.cpp
//!
//! The central test reproduces the defect observed on FFX: a loop counter
//! read at the wrong moment makes the loop run 40 to 190 times too many.

use ps2_rt::vu1p::core::{VU_CODE_SIZE, VU_DATA_SIZE};
use ps2_rt::vu1p::Vu1;

const NOP_LOWER: u32 = 0x0000_0000;
const NOP_UPPER: u32 = 0x0000_02FF;

/// Writes an instruction pair (low, then high) at address `pc`.
fn write_pair(code: &mut [u8], pc: usize, lower: u32, upper: u32) {
    code[pc..pc + 4].copy_from_slice(&lower.to_le_bytes());
    code[pc + 4..pc + 8].copy_from_slice(&upper.to_le_bytes());
}

/// IADDIU (0x08) : vi[it] = vi[is] + imm15.
fn iaddiu(it: u8, is: u8, imm: i16) -> u32 {
    let imm = imm as u32 & 0x7fff;
    (0x08 << 25)
        | ((it as u32 & 0x1f) << 16)
        | ((is as u32 & 0x1f) << 11)
        | (imm & 0x7ff)
        | ((imm >> 11) << 21)
}

/// ISUBIU (0x09): vi[it] = vi[is] - imm15 (unsigned immediate).
fn isubiu(it: u8, is: u8, imm: u16) -> u32 {
    let imm = imm as u32 & 0x7fff;
    (0x09 << 25)
        | ((it as u32 & 0x1f) << 16)
        | ((is as u32 & 0x1f) << 11)
        | (imm & 0x7ff)
        | ((imm >> 11) << 21)
}

/// IBNE (0x29): branches if vi[is] != vi[it], imm11 relative to pc+8, in 8-byte words.
fn ibne(is: u8, it: u8, offset: i16) -> u32 {
    let imm = (offset as u32) & 0x7ff;
    (0x29 << 25) | ((it as u32 & 0x1f) << 16) | ((is as u32 & 0x1f) << 11) | imm
}

fn make_vu() -> (Vu1, Vec<u8>, Vec<u8>) {
    (Vu1::new(), vec![0u8; VU_CODE_SIZE], vec![0u8; VU_DATA_SIZE])
}

#[test]
fn countdown_loop_terminates() {
    let (mut vu1, mut code, mut data) = make_vu();

    // The E bit is only reached by the loop exit: it must never fall into the
    // delay slot of a branch (upstream core.cpp:1799).
    write_pair(&mut code, 0, iaddiu(1, 0, 5), NOP_UPPER); // vi1 = 5
    write_pair(&mut code, 8, isubiu(1, 1, 1), NOP_UPPER); // vi1 -= 1
    write_pair(&mut code, 16, NOP_LOWER, NOP_UPPER);
    write_pair(&mut code, 24, ibne(1, 0, -3), NOP_UPPER); // if vi1 != 0 -> pc8
    write_pair(&mut code, 32, NOP_LOWER, NOP_UPPER); // delay slot
    write_pair(&mut code, 40, NOP_LOWER, NOP_UPPER | (1 << 30)); // fin (bit E)

    let steps = vu1.execute(&code, &mut data, 0, 10_000);

    assert_eq!(vu1.state().vi[1], 0, "the counter must stop at zero");
    assert!(steps < 100, "the loop must end, {steps} instructions executed");
    // 1 (init) + 5 turns x 4 + 1 (E) + 1 (slot) = 23
    assert_eq!(steps, 23, "expected instruction count");
}

#[test]
fn adjacent_write_and_branch_sees_old_value() {
    let (mut vu1, mut code, mut data) = make_vu();

    write_pair(&mut code, 0, iaddiu(1, 0, 7), NOP_UPPER);
    // IBNE right after the write: the VU reads the old value (vi1 == 0),
    // so the branch is NOT taken.
    write_pair(&mut code, 8, ibne(1, 0, 2), NOP_UPPER);
    write_pair(&mut code, 16, iaddiu(2, 0, 1), NOP_UPPER); // delay slot
    write_pair(&mut code, 24, iaddiu(3, 0, 3), NOP_UPPER);
    write_pair(&mut code, 32, NOP_LOWER, NOP_UPPER | (1 << 30));

    vu1.execute(&code, &mut data, 0, 100);

    assert_eq!(vu1.state().vi[1], 7);
    assert_eq!(vu1.state().vi[2], 1, "the delay slot executes");
    assert_eq!(vu1.state().vi[3], 3, "the untaken branch continues in sequence");
}

#[test]
fn branch_delay_slot_executes_then_target() {
    let (mut vu1, mut code, mut data) = make_vu();

    write_pair(&mut code, 0, 0x20 << 25 | 1, NOP_UPPER); // B +1 -> pc16
    write_pair(&mut code, 8, iaddiu(2, 0, 2), NOP_UPPER); // delay slot
    write_pair(&mut code, 16, iaddiu(3, 0, 3), NOP_UPPER);
    write_pair(&mut code, 24, NOP_LOWER, NOP_UPPER | (1 << 30));

    vu1.execute(&code, &mut data, 0, 100);

    assert_eq!(vu1.state().vi[2], 2, "the delay slot executes");
    assert_eq!(vu1.state().vi[3], 3, "the target executes next");
}

#[test]
fn integer_ops_respect_16_bit_truncation() {
    let (mut vu1, mut code, mut data) = make_vu();

    write_pair(&mut code, 0, iaddiu(4, 0, 0x7fff), NOP_UPPER);
    write_pair(&mut code, 8, iaddiu(4, 4, 1), NOP_UPPER); // 0x7fff + 1 -> 0x8000
    write_pair(&mut code, 16, NOP_LOWER, NOP_UPPER | (1 << 30));

    vu1.execute(&code, &mut data, 0, 100);
    assert_eq!(vu1.state().vi[4], -32768);
}

#[test]
fn word_addr_maps_fields() {
    use ps2_rt::vu1p::core::word_addr;
    assert_eq!(word_addr(0x60, 0x8), 0x600); // x
    assert_eq!(word_addr(0x60, 0x4), 0x604); // y
    assert_eq!(word_addr(0x60, 0x2), 0x608); // z
    assert_eq!(word_addr(0x60, 0x1), 0x60c); // w
    // modulo 0x400 quadwords
    assert_eq!(word_addr(0x400, 0x8), 0x0);
}
