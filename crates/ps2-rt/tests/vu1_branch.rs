//! VU1 branch mechanics: delayed VI read.
//!
//! Origin: ran-j/PS2Recomp, commit e563698 (GPL-3.0)
//!   ps2xTest/src/ps2_vu1_tests.cpp
//!     - "conditional branch sees the previous VI value for one instruction"
//!     - "lower branch commits after one delay-slot instruction"
//!   ps2xRuntime/src/lib/vu/ps2_vu1_core.cpp (readBranchVi / recordViWriteForBranch)
//!
//! These tests validate the mechanics before the interpreter uses it: it is
//! exactly what was missing, and which made FFX's kernel read a loop counter
//! already incremented (120 and 575 iterations instead of 3).

use ps2_rt::vu1p::{apply_dest, Vu1};

#[test]
fn branch_reads_previous_vi_value_for_one_instruction() {
    let mut vu1 = Vu1::new();
    // The program writes vi5, then the following branch must see the old
    // value (the one from before the write).
    vu1.write_vi(5, 100);
    vu1.record_vi_write_for_branch(5, 100);
    vu1.write_vi(5, 200);

    assert_eq!(vu1.state().vi[5], 200, "the register holds the new value");
    assert_eq!(
        vu1.read_branch_vi(5),
        100,
        "a branch right after the write must see the old value"
    );

    // Next instruction: the save is invalidated, we read the real value.
    vu1.clear_branch_backup();
    assert_eq!(vu1.read_branch_vi(5), 200);
}

#[test]
fn backup_only_applies_to_the_written_register() {
    let mut vu1 = Vu1::new();
    vu1.write_vi(2, 7);
    vu1.write_vi(3, 42);
    vu1.record_vi_write_for_branch(2, 7);
    vu1.write_vi(2, 9);

    assert_eq!(vu1.read_branch_vi(2), 7, "vi2: old value");
    assert_eq!(vu1.read_branch_vi(3), 42, "vi3: current value");
}

#[test]
fn vi0_is_wired_to_zero() {
    let mut vu1 = Vu1::new();
    vu1.write_vi(0, 12345);
    assert_eq!(vu1.state().vi[0], 0, "vi0 stays at zero");
    assert_eq!(vu1.read_branch_vi(0), 0);
    vu1.record_vi_write_for_branch(0, 99);
    assert_eq!(vu1.read_branch_vi(1), 0, "no save leaks into vi1");
}

#[test]
fn vi_writes_truncate_to_16_bits() {
    let mut vu1 = Vu1::new();
    vu1.write_vi(4, 0x0001_0007);
    assert_eq!(vu1.state().vi[4], 7, "troncature 16 bits");
    vu1.write_vi(4, 0x0000_8000);
    assert_eq!(vu1.state().vi[4], -32768, "sign extension");
    vu1.write_vi(4, -1);
    assert_eq!(vu1.state().vi[4], -1);
}

#[test]
fn dest_mask_uses_x_as_bit3() {
    let mut dst = [1.0f32, 2.0, 3.0, 4.0];
    let res = [10.0f32, 20.0, 30.0, 40.0];

    apply_dest(&mut dst, &res, 0x8); // .x
    assert_eq!(dst, [10.0, 2.0, 3.0, 4.0]);

    let mut dst = [1.0f32, 2.0, 3.0, 4.0];
    apply_dest(&mut dst, &res, 0x1); // .w
    assert_eq!(dst, [1.0, 2.0, 3.0, 40.0]);

    let mut dst = [1.0f32, 2.0, 3.0, 4.0];
    apply_dest(&mut dst, &res, 0x9); // .xw  (x = 0x8, w = 0x1)
    assert_eq!(dst, [10.0, 2.0, 3.0, 40.0]);

    let mut dst = [1.0f32, 2.0, 3.0, 4.0];
    apply_dest(&mut dst, &res, 0x5); // .yw  (y = 0x4, w = 0x1)
    assert_eq!(dst, [1.0, 20.0, 3.0, 40.0]);

    let mut dst = [1.0f32, 2.0, 3.0, 4.0];
    apply_dest(&mut dst, &res, 0xF);
    assert_eq!(dst, res);
}
