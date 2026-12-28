//! Tests of the VIF1 UNPACK decoding in STCYCL mode (CL/WL).
//!
//! Reference semantics: ps2xRuntime/ps2_vif1_interpreter.cpp (UNPACK write loop)
//! and PCSX2 (Vif_Unpack.cpp, VIFunpack).
//! - CL < WL : fill. Only the first CL writes of a WL cycle
//!   read the source; the others copy ROW (or COL/MASK if M).
//! - CL >= WL: skip. Each write reads the source, and we skip CL-WL
//!   quadwords at each new cycle.
//! - num == 0: 256 vectors written.

use ps2_rt::vif::Vif1;

const BASE: usize = 0x100;

fn hdr(cmd: u32, num: u32, imm: u32) -> u32 {
    (cmd << 24) | (num << 16) | (imm & 0xffff)
}

fn stcycl(v: &mut Vif1, cl: u32, wl: u32) {
    v.push(&[hdr(0x01, 0, cl | (wl << 8))]);
}

fn set_row(v: &mut Vif1, row: [u32; 4]) {
    v.push(&[hdr(0x30, 0, 0), row[0], row[1], row[2], row[3]]);
}

fn set_col(v: &mut Vif1, col: [u32; 4]) {
    v.push(&[hdr(0x31, 0, 0), col[0], col[1], col[2], col[3]]);
}

fn set_mask(v: &mut Vif1, mask: u32) {
    v.push(&[hdr(0x20, 0, 0), mask]);
}

/// Reads quadword `slot` of the VU1 memory.
fn qw(v: &Vif1, slot: usize) -> [u32; 4] {
    let b = &v.mem[slot * 16..slot * 16 + 16];
    [
        u32::from_le_bytes([b[0], b[1], b[2], b[3]]),
        u32::from_le_bytes([b[4], b[5], b[6], b[7]]),
        u32::from_le_bytes([b[8], b[9], b[10], b[11]]),
        u32::from_le_bytes([b[12], b[13], b[14], b[15]]),
    ]
}

/// Numbered V4-32 source vectors: component k of vector i = 0x1000+i*4+k.
fn src_v4(n: usize) -> Vec<u32> {
    (0..n * 4).map(|i| 0x1000 + i as u32).collect()
}

fn vec_val(i: usize, k: usize) -> u32 {
    0x1000 + (i * 4 + k) as u32
}

// CMD UNPACK : 0x60 | (VN << 2) | VL. V4-32 = 0x6c, bit M = 0x10.
const UNPACK_V4_32: u32 = 0x6c;
const UNPACK_V4_32_M: u32 = 0x7c;

#[test]
fn normal_cl_equal_wl() {
    // CL = WL = 4: strictly consecutive writes, one source per vector.
    let mut v = Vif1::new();
    stcycl(&mut v, 4, 4);
    let data = src_v4(4);
    v.push(&[hdr(UNPACK_V4_32, 4, BASE as u32), data[0], data[1]]);
    // Incomplete payload: nothing is written yet (the queue keeps the header).
    assert_eq!(v.queued(), 3, "the queue must keep the words waiting");
    v.push(&data[2..]);
    assert_eq!(v.queued(), 0, "16 payload words must all be consumed");
    for i in 0..4 {
        assert_eq!(qw(&v, BASE + i), [vec_val(i, 0), vec_val(i, 1), vec_val(i, 2), vec_val(i, 3)]);
    }
}

#[test]
fn jump_cl_4_wl_2() {
    // CL=4, WL=2: 2 writes then a skip of 2 quadwords. Source = 4 vectors.
    let mut v = Vif1::new();
    stcycl(&mut v, 4, 2);
    let data = src_v4(4);
    let mut w = vec![hdr(UNPACK_V4_32, 4, BASE as u32)];
    w.extend_from_slice(&data);
    v.push(&w);
    assert_eq!(v.queued(), 0);
    // Written: base+0, base+1, base+4, base+5; base+2/3 untouched.
    for (n, slot) in [BASE, BASE + 1, BASE + 4, BASE + 5].iter().enumerate() {
        assert_eq!(qw(&v, *slot), [vec_val(n, 0), vec_val(n, 1), vec_val(n, 2), vec_val(n, 3)], "slot {slot:#x}");
    }
    assert_eq!(qw(&v, BASE + 2), [0; 4], "slot skipped");
    assert_eq!(qw(&v, BASE + 3), [0; 4], "slot skipped");
}

#[test]
fn jump_cl_4_wl_2_consumption_source() {
    // In skip mode, the source is num vectors: pushing num-1 vectors must
    // NOT be enough to trigger the UNPACK.
    let mut v = Vif1::new();
    stcycl(&mut v, 4, 2);
    let data = src_v4(3);
    let mut w = vec![hdr(UNPACK_V4_32, 4, BASE as u32)];
    w.extend_from_slice(&data);
    v.push(&w);
    assert_eq!(v.queued(), 13, "only 3 vectors: incomplete payload");
}

#[test]
fn filling_cl_1_wl_4() {
    // CL=1, WL=4: 1 source vector per cycle of 4 writes; the 3 other
    // writes copy ROW. Source = 1 vector.
    let mut v = Vif1::new();
    stcycl(&mut v, 1, 4);
    set_row(&mut v, [0xaaaa_0001, 0xaaaa_0002, 0xaaaa_0003, 0xaaaa_0004]);
    let data = src_v4(1);
    let mut w = vec![hdr(UNPACK_V4_32, 4, BASE as u32)];
    w.extend_from_slice(&data);
    v.push(&w);
    assert_eq!(v.queued(), 0, "only one source vector consumed");
    assert_eq!(qw(&v, BASE), [vec_val(0, 0), vec_val(0, 1), vec_val(0, 2), vec_val(0, 3)]);
    for i in 1..4 {
        assert_eq!(
            qw(&v, BASE + i),
            [0xaaaa_0001, 0xaaaa_0002, 0xaaaa_0003, 0xaaaa_0004],
            "slot {i} must be a ROW fill"
        );
    }
}

#[test]
fn filling_cl_2_wl_3() {
    // CL=2, WL=3, num=6: cycles [0,1,2][3,4,5] -> sources at indices 0,1,3,4
    // (4 vectors), fill at 2 and 5. Consecutive write.
    let mut v = Vif1::new();
    stcycl(&mut v, 2, 3);
    set_row(&mut v, [0xbbbb_0001, 0xbbbb_0002, 0xbbbb_0003, 0xbbbb_0004]);
    let data = src_v4(4);
    let mut w = vec![hdr(UNPACK_V4_32, 6, BASE as u32)];
    w.extend_from_slice(&data);
    v.push(&w);
    assert_eq!(v.queued(), 0);
    for (n, slot) in [0usize, 1, 3, 4].iter().enumerate() {
        let s = BASE + slot;
        assert_eq!(qw(&v, s), [vec_val(n, 0), vec_val(n, 1), vec_val(n, 2), vec_val(n, 3)], "slot {s:#x}");
    }
    let row = [0xbbbb_0001, 0xbbbb_0002, 0xbbbb_0003, 0xbbbb_0004];
    assert_eq!(qw(&v, BASE + 2), row);
    assert_eq!(qw(&v, BASE + 5), row);
}

#[test]
fn filling_last_partial_cycle() {
    // CL=2, WL=3, num=4: source = 2 + min(1,2) = 3 vectors (and not 2 nor 4).
    let mut v = Vif1::new();
    stcycl(&mut v, 2, 3);
    let data = src_v4(3);
    let mut w = vec![hdr(UNPACK_V4_32, 4, BASE as u32)];
    w.extend_from_slice(&data);
    v.push(&w);
    assert_eq!(v.queued(), 0);
}

#[test]
fn filling_with_bit_m() {
    // CL=1, WL=6, num=6, M=1, MASK line 0: field0 = data, field1 = ROW,
    // field2 = COL[0], field3 = protected (memory value kept).
    // Mask line = position within the WL cycle (0..5, capped at 3).
    let mut v = Vif1::new();
    stcycl(&mut v, 1, 6);
    set_row(&mut v, [0x1111_0001, 0x1111_0002, 0x1111_0003, 0x1111_0004]);
    set_col(&mut v, [0x2222_0001, 0x2222_0002, 0x2222_0003, 0x2222_0004]);
    // MASK: 2 bits per field, 8 bits per line. The 4 lines have the same
    // pattern 0,1,2,3: field0 = data, field1 = ROW, field2 = COL, field3 protected.
    set_mask(&mut v, 0xe4e4_e4e4);
    // Sentinel in memory to check the protected field.
    for s in BASE..BASE + 6 {
        for b in 0..16 {
            v.mem[s * 16 + b] = 0x5a;
        }
    }
    let data = src_v4(1);
    let mut w = vec![hdr(UNPACK_V4_32_M, 6, BASE as u32)];
    w.extend_from_slice(&data);
    v.push(&w);
    assert_eq!(v.queued(), 0, "fill: only 1 source vector");
    let q0 = qw(&v, BASE);
    assert_eq!(q0[0], vec_val(0, 0), "field 0 = source data");
    assert_eq!(q0[1], 0x1111_0002, "field 1 = ROW");
    assert_eq!(q0[2], 0x2222_0001, "field 2 = COL[row 0]");
    assert_eq!(q0[3], 0x5a5a_5a5a, "field 3 protected: memory intact");
    // Fill of the 5 other writes: ROW everywhere except field2 = COL[line],
    // field3 protected; line = cycle_pos capped at 3.
    for i in 1..6usize {
        let line = i.min(3);
        let q = qw(&v, BASE + i);
        assert_eq!(q[0], 0x1111_0001, "slot {i} field0 = ROW (no source)");
        assert_eq!(q[1], 0x1111_0002);
        assert_eq!(q[2], [0x2222_0001, 0x2222_0002, 0x2222_0003, 0x2222_0004][line], "slot {i} COL row {line}");
        assert_eq!(q[3], 0x5a5a_5a5a, "slot {i} field3 protected");
    }
}

#[test]
fn num_zero_write_256_vectors() {
    // num = 0 -> 256 writes. CL=1, WL=4: source = 64 vectors (1024 bytes).
    let mut v = Vif1::new();
    stcycl(&mut v, 1, 4);
    set_row(&mut v, [0xcccc_0001, 0xcccc_0002, 0xcccc_0003, 0xcccc_0004]);
    let data = src_v4(64);
    let mut w = vec![hdr(UNPACK_V4_32, 0, BASE as u32)];
    w.extend_from_slice(&data);
    v.push(&w);
    assert_eq!(v.queued(), 0, "64 vectors = 256 words consumed");
    // The first quadword of each cycle reads the source.
    for i in 0..256usize {
        let q = qw(&v, BASE + i);
        if i % 4 == 0 {
            let n = i / 4;
            assert_eq!(q, [vec_val(n, 0), vec_val(n, 1), vec_val(n, 2), vec_val(n, 3)], "slot {i}");
        } else {
            assert_eq!(q, [0xcccc_0001, 0xcccc_0002, 0xcccc_0003, 0xcccc_0004], "slot {i}");
        }
    }
}

#[test]
fn cl_wl_zeros_worth() {
    // CL = WL = 0 -> 1: consecutive write, source = num.
    let mut v = Vif1::new();
    stcycl(&mut v, 0, 0);
    let data = src_v4(2);
    let mut w = vec![hdr(UNPACK_V4_32, 2, BASE as u32)];
    w.extend_from_slice(&data);
    v.push(&w);
    assert_eq!(v.queued(), 0);
    assert_eq!(qw(&v, BASE), [vec_val(0, 0), vec_val(0, 1), vec_val(0, 2), vec_val(0, 3)]);
    assert_eq!(qw(&v, BASE + 1), [vec_val(1, 0), vec_val(1, 1), vec_val(1, 2), vec_val(1, 3)]);
}

#[test]
fn mode_offset_s_apply_aux_reads_source_step_at_filling() {
    // MODE=1 (+ROW): the source is offset by ROW; the fill remains ROW.
    let mut v = Vif1::new();
    stcycl(&mut v, 1, 2);
    set_row(&mut v, [0, 0, 0, 0]);
    v.push(&[hdr(0x05, 0, 1)]); // MODE = 1
    // ROW = 1.0 float per component.
    set_row(&mut v, [1.0f32.to_bits(); 4]);
    let data = src_v4(1);
    let mut w = vec![hdr(UNPACK_V4_32, 2, BASE as u32)];
    w.extend_from_slice(&data);
    v.push(&w);
    assert_eq!(v.queued(), 0);
    // Write 0: source value (integers) + 1.0 float -> non-trivial,
    // we only check that the fill (write 1) equals ROW.
    assert_eq!(qw(&v, BASE + 1), [1.0f32.to_bits(); 4]);
}
