//! VU1: decode consistency and PATH1 emission (upstream cases 25 to 32).
//!
//! Origin: ran-j/PS2Recomp, commit e563698 (GPL-3.0)
//! Licence: GPL-3.0 (identical to this crate, see Cargo.toml).
//!   ps2xTest/src/ps2_vu1_tests.cpp, lines 1093-1469, cases:
//!     25 "MPG upload invalidates cached VU1 decode before MSCAL"       (l.1093)
//!     26 "direct VU1 code writes invalidate cached decode"             (l.1124)
//!     27 "XGKICK sends a VU memory GIF packet through PATH1"            (l.1139)
//!     28 "XGKICK observes stores committed before a future PATH1 qword" (l.1205)
//!     29 "a second XGKICK stalls until the active PATH1 transfer completes" (l.1259)
//!     30 "synthetic Code Veronica text packet preserves black-frame PATH1 data" (l.1314)
//!     31 "MSCAL can start a VU1 XGKICK program and update GS VRAM"       (l.1375)
//!     32 "standalone VU1 code honors the nullable PS2Memory API"         (l.1454)
//!
//! Fidelity and limits:
//!   - Cases 25, 26 and 32 concern what `vu1p::Vu1` can do (microcode memory,
//!     restart at an entry, pc wrap-around). They run as they are.
//!   - Cases 27 to 31 rely on the PATH1 chain of `vu1p`: XGKICK
//!     (0x6C) is decoded and scheduled in the port, `Vu1::execute` captures
//!     the packets into a queue (`take_gif_packets`) and `Vu1::exec_with_gs` /
//!     `GsHost` transcode them into quadwords for `Gs::feed(qwords, 1)`.
//!     The upstream GIF arbiter is replaced by a direct send: the packets
//!     reach the GS in emission order, without modelling the priorities
//!     between paths.
//!
//! Upstream, same values: immediates are masked to 11 bits, register fields to 4 bits
//! (`& u32`) as in upstream.

use ps2_rt::gs::Gs;
use ps2_rt::gs_mem;
use ps2_rt::vu1p::core::{VU_CODE_SIZE, VU_DATA_SIZE};
use ps2_rt::vu1p::{GsHost, Vu1};

/// upstream: ps2_vu1_tests.cpp:19 — `kVuUpperNop`.
const VU_UPPER_NOP: u32 = 0x0000_02FF;

/// upstream: ps2_memory.h — base of the VU1 micro-memory in PS2 RAM.
const VU1_CODE_BASE: u32 = 0x0000_0000;

/// upstream: ps2_gif.h — `GIF_FMT_IMAGE` (address register, no A+D list).
/// upstream: gs_types.h:38-41 — PACKED = 0, REGLIST = 1, IMAGE = 2, DISABLED = 3.
const GIF_FMT_IMAGE: u8 = 2;

// ---------------------------------------------------------------------------
// Upstream helpers, translated locally
// ---------------------------------------------------------------------------

/// upstream: ps2_vu1_tests.cpp:37-42 — `makeVifCmd`.
fn make_vif_cmd(opcode: u8, num: u8, imm: u16) -> u32 {
    ((opcode as u32) << 24) | ((num as u32) << 16) | (imm as u32)
}

/// upstream: ps2_vu1_tests.cpp:44-53 — `makeGifTag`.
fn make_gif_tag(nloop: u16, flg: u8, nreg: u8, eop: bool) -> u64 {
    let mut tag = (nloop & 0x7fff) as u64;
    if eop {
        tag |= 1u64 << 15;
    }
    tag |= ((flg & 0x3) as u64) << 58;
    tag |= ((nreg & 0xf) as u64) << 60;
    tag
}

/// upstream: ps2_vu1_tests.cpp:55-65 — `makeVuLowerSpecial`.
///
/// Real encoding: bits 0-1 = op & 3, bits 4-8 = (op & 0x7C) >> 2, 0x3C fixed.
/// Upstream decodes it this way (`ps2_vu1_lower.cpp:425`,
/// `(instr & 3) | ((instr >> 4) & 0x7C)`). Note: `vu1p/core.rs:207` today decodes
/// `(lower & 0x3f) | 0x40`, which does not restore 0x68/0x69/0x6C;
/// cases 27 to 31 therefore remain blocked by this decoding as well.
fn make_vu_lower_special(special_op: u8, is: u8) -> u32 {
    (0x40u32 << 25)
        | ((is as u32 & 0x1f) << 11)
        | ((special_op as u32 & 0x7c) << 4)
        | (special_op as u32 & 0x3)
        | 0x3c
}

/// upstream: ps2_vu1_tests.cpp:77-84 — `makeVuUpper`.
fn make_vu_upper(op: u8, dest: u8, ft: u8, fs: u8, fd: u8) -> u32 {
    ((dest as u32 & 0xf) << 21)
        | ((ft as u32 & 0x1f) << 16)
        | ((fs as u32 & 0x1f) << 11)
        | ((fd as u32 & 0x1f) << 6)
        | (op as u32 & 0x3f)
}

/// upstream: ps2_vu1_tests.cpp:119-126 — `makeVuSq`.
fn make_vu_sq(dest: u8, source_vf: u8, base_vi: u8, imm: i16) -> u32 {
    (0x01u32 << 25)
        | ((dest as u32 & 0xf) << 21)
        | ((base_vi as u32 & 0xf) << 16)
        | ((source_vf as u32 & 0x1f) << 11)
        | (imm as u32 & 0x7ff)
}

/// upstream: ps2_vu1_tests.cpp:128-134 — `makeVuIaddiu`.
fn make_vu_iaddiu(it: u8, is: u8, imm: i16) -> u32 {
    (0x08u32 << 25)
        | ((it as u32 & 0xf) << 16)
        | ((is as u32 & 0xf) << 11)
        | (imm as u32 & 0x7ff)
}

/// upstream: ps2_vu1_tests.cpp — `packVuInstructionPair`.
fn pack_vu_instruction_pair(lower: u32, upper: u32) -> u64 {
    (lower as u64) | ((upper as u64) << 32)
}

/// upstream: ps2_vu1_tests.cpp — `writeVuInstructionPair`.
fn write_vu_instruction_pair(code: &mut [u8], pc: usize, lower: u32, upper: u32) {
    code[pc..pc + 4].copy_from_slice(&lower.to_le_bytes());
    code[pc + 4..pc + 8].copy_from_slice(&upper.to_le_bytes());
}

/// upstream: ps2_vu1_tests.cpp — `uploadVu1Mpg` writes the pair into the
/// VU1 micro-memory (two 32-bit words at `addr`). This is exactly
/// what MPG does after VIF1 decoding: we therefore write the pair directly.
fn upload_vu1_mpg(code: &mut [u8], addr: usize, lower: u32, upper: u32) {
    write_vu_instruction_pair(code, addr, lower, upper);
}

/// upstream: `mem.processVIF1Data` + `setVu1MscalCallback` — only the MSCAL case
/// (opcode 0x14, entry = IMM * 8) is reproduced here; `vu1p` has no
/// VIF1 decoder. The VU executes `maxSteps` instructions like the upstream callback.
fn process_vif1_mscal(vu1: &mut Vu1, code: &[u8], data: &mut [u8], cmd: u32, max_steps: u64) -> u64 {
    let opcode = ((cmd >> 24) & 0x7f) as u8;
    let imm = (cmd & 0xffff) as u32;
    if opcode != 0x14 {
        return 0;
    }
    vu1.execute(code, data, (imm * 8) & 0x1ff8, max_steps)
}

fn make_vu() -> (Vu1, Vec<u8>, Vec<u8>) {
    (Vu1::new(), vec![0u8; VU_CODE_SIZE], vec![0u8; VU_DATA_SIZE])
}

// ---------------------------------------------------------------------------
// Case 25 — MPG upload invalidates cached VU1 decode before MSCAL
// ---------------------------------------------------------------------------

#[test]
fn mpg_upload_invalidates_cached_vu1_decode_before_mscal() {
    let (mut vu1, mut code, mut data) = make_vu();

    // upstream: l.1113-1116 — MPG at address 0 then MSCAL (IMM=0 -> entry 0).
    upload_vu1_mpg(&mut code, 0, make_vu_iaddiu(1, 0, 1), VU_UPPER_NOP);
    let first_mscal = make_vif_cmd(0x14, 0, 0);
    process_vif1_mscal(&mut vu1, &code, &mut data, first_mscal, 1);
    assert_eq!(
        vu1.state().vi[1],
        1,
        "first MSCAL should execute the first uploaded program"
    );

    // upstream: l.1118-1121 — same address, new instruction: the previous decode
    // must not survive the MPG.
    upload_vu1_mpg(&mut code, 0, make_vu_iaddiu(1, 0, 2), VU_UPPER_NOP);
    let second_mscal = make_vif_cmd(0x14, 0, 0);
    process_vif1_mscal(&mut vu1, &code, &mut data, second_mscal, 1);
    assert_eq!(
        vu1.state().vi[1],
        2,
        "second MSCAL should see the MPG-updated instruction"
    );
}

// ---------------------------------------------------------------------------
// Case 26 — direct VU1 code writes invalidate cached decode
// ---------------------------------------------------------------------------

#[test]
fn direct_vu1_code_writes_invalidate_cached_decode() {
    let (mut vu1, mut code, mut data) = make_vu();

    // upstream: l.1130-1132 — write64(PS2_VU1_CODE_BASE, pair) then execution.
    let pair = pack_vu_instruction_pair(make_vu_iaddiu(1, 0, 1), VU_UPPER_NOP);
    code[VU1_CODE_BASE as usize..VU1_CODE_BASE as usize + 8]
        .copy_from_slice(&pair.to_le_bytes());
    vu1.execute(&code, &mut data, 0, 1);
    assert_eq!(
        vu1.state().vi[1],
        1,
        "first execution should use the original direct write"
    );

    // upstream: l.1134-1136 — second direct write, the decode must be rebuilt.
    let pair = pack_vu_instruction_pair(make_vu_iaddiu(1, 0, 2), VU_UPPER_NOP);
    code[VU1_CODE_BASE as usize..VU1_CODE_BASE as usize + 8]
        .copy_from_slice(&pair.to_le_bytes());
    vu1.execute(&code, &mut data, 0, 1);
    assert_eq!(
        vu1.state().vi[1],
        2,
        "second execution should rebuild decode after the direct write"
    );
}

// ---------------------------------------------------------------------------
// Case 27 — XGKICK sends a VU memory GIF packet through PATH1
// ---------------------------------------------------------------------------

#[test]
fn xgkick_sends_a_vu_memory_gif_packet_through_path1() {
    let (mut vu1, mut code, mut data) = make_vu();

    // upstream: l.1159-1168 — GIF image tag (NLoop=1, EOP) in the last quadword of
    // the VU memory, payload 0xC0..0xCF at the start.
    let last_qw = (VU_DATA_SIZE as u32 / 16) - 1;
    let tag_offset = (last_qw as usize) * 16;

    let image_tag = make_gif_tag(1, GIF_FMT_IMAGE, 0, true);
    data[tag_offset..tag_offset + 8].copy_from_slice(&image_tag.to_le_bytes());
    for i in 0..16usize {
        data[i] = 0xC0 + i as u8;
    }

    // upstream: l.1170-1173 — XGKICK vi1, high part set to zero.
    write_vu_instruction_pair(&mut code, 0, make_vu_lower_special(0x6C, 1), 0);

    vu1.state_mut().vi[1] = last_qw as i32;
    vu1.execute(&code, &mut data, 0, 3);

    // EXPECTED (upstream l.1188-1201): a single packet, 32 bytes = tag (16) +
    // quadword data[0..16], payload copied from the start of the memory.
    let packets = vu1.take_gif_packets();
    assert_eq!(
        packets.len(),
        1,
        "XGKICK should emit one wrapped GIF packet"
    );
    let packet = &packets[0];
    assert_eq!(
        packet.len(),
        32,
        "wrapped packet should include tag plus one qword payload"
    );
    for i in 0..16usize {
        assert_eq!(
            packet[16 + i],
            0xC0 + i as u8,
            "wrapped payload byte {i} should be copied from start of VU1 memory"
        );
    }
}

// ---------------------------------------------------------------------------
// Case 28 — XGKICK observes stores committed before a future PATH1 qword
// ---------------------------------------------------------------------------

#[test]
fn xgkick_observed_stores_committed_before_a_future_path1_qword() {
    let (mut vu1, mut code, mut data) = make_vu();

    // upstream: l.1223-1227 — memory filled with 0xFF, image tag at the head, the
    // transfer must read the next quadword after the SQ of pair 2.
    data.fill(0xFF);
    let image_tag = make_gif_tag(1, GIF_FMT_IMAGE, 0, true);
    data[0..16].fill(0);
    data[0..8].copy_from_slice(&image_tag.to_le_bytes());

    write_vu_instruction_pair(&mut code, 0, make_vu_lower_special(0x6C, 1), VU_UPPER_NOP);
    write_vu_instruction_pair(&mut code, 8, make_vu_sq(0xF, 4, 2, 0), VU_UPPER_NOP);
    write_vu_instruction_pair(&mut code, 16, 0, VU_UPPER_NOP);

    vu1.state_mut().vi[1] = 0;
    vu1.state_mut().vi[2] = 1;
    vu1.state_mut().vf[4] = [0.0, 0.0, 0.0, 1.0];
    vu1.execute(&code, &mut data, 0, 3);

    // EXPECTED (upstream l.1247-1256): a packet of at least 32 bytes whose bytes
    // 16..32 are {0.0, 0.0, 0.0, 1.0}: XGKICK re-reads each quadword
    // at the moment of its transfer, after the SQ.
    let packets = vu1.take_gif_packets();
    assert_eq!(
        packets.len(),
        1,
        "PATH1 should finish after consuming the updated payload"
    );
    let packet = &packets[0];
    let mut expected = [0u8; 16];
    for (k, v) in [0.0f32, 0.0, 0.0, 1.0].iter().enumerate() {
        expected[k * 4..k * 4 + 4].copy_from_slice(&v.to_bits().to_le_bytes());
    }
    assert!(
        packet.len() >= 32,
        "packet should hold the tag and the payload qword"
    );
    assert_eq!(
        &packet[16..32],
        &expected[..],
        "XGKICK must read each qword in its transfer cycle"
    );
}

// ---------------------------------------------------------------------------
// Cas 29 — a second XGKICK stalls until the active PATH1 transfer completes
// ---------------------------------------------------------------------------

#[test]
fn a_second_xgkick_stalls_until_the_active_path1_transfer_completes() {
    let (mut vu1, mut code, mut data) = make_vu();

    // upstream: l.1278-1292 — two independent tags (quadwords 0 and 2), payloads
    // 0x11 and 0x22, two consecutive XGKICKs.
    let image_tag = make_gif_tag(1, GIF_FMT_IMAGE, 0, true);
    data[0..8].copy_from_slice(&image_tag.to_le_bytes());
    data[32..40].copy_from_slice(&image_tag.to_le_bytes());
    data[16..32].fill(0x11);
    data[48..64].fill(0x22);

    write_vu_instruction_pair(&mut code, 0, make_vu_lower_special(0x6C, 1), VU_UPPER_NOP);
    write_vu_instruction_pair(&mut code, 8, make_vu_lower_special(0x6C, 2), VU_UPPER_NOP);
    write_vu_instruction_pair(&mut code, 16, 0, VU_UPPER_NOP);
    write_vu_instruction_pair(&mut code, 24, 0, VU_UPPER_NOP);

    vu1.state_mut().vi[1] = 0;
    vu1.state_mut().vi[2] = 2;
    vu1.execute(&code, &mut data, 0, 6);

    // EXPECTED (upstream l.1301-1311): two packets in emission order
    // (0x11 then 0x22, each with its own source address) and six cycles
    // consumed, XGKICK resource stalls included.
    let packets = vu1.take_gif_packets();
    assert_eq!(
        packets.len(),
        2,
        "both PATH1 transfers should complete in issue order"
    );
    assert!(
        packets[0].len() >= 32 && packets[0][16] == 0x11,
        "the first XGKICK payload should be delivered first"
    );
    assert!(
        packets[1].len() >= 32 && packets[1][16] == 0x22,
        "the stalled XGKICK should retain its own source address"
    );
    assert_eq!(
        vu1.state().cycles,
        6,
        "XGKICK resource stalls should consume VU cycles"
    );
}

// ---------------------------------------------------------------------------
// Case 30 — synthetic Code Veronica text packet preserves black-frame PATH1 data
// ---------------------------------------------------------------------------

#[test]
fn synthetic_code_veronica_text_packet_preserves_black_frame_path1_data() {
    let (mut vu1, mut code, mut data) = make_vu();

    // upstream: l.1334-1335 — image tag at the head of the data memory.
    let image_tag = make_gif_tag(1, GIF_FMT_IMAGE, 0, true);
    data[0..8].copy_from_slice(&image_tag.to_le_bytes());

    // upstream: l.1336-1346 — MADD vf4 = vf2 * vf3 (.xyzw), SQ of the result to
    // quadword 1 (vi2 = 1), then XGKICK vi1.
    write_vu_instruction_pair(&mut code, 0, 0, make_vu_upper(0x28, 0xF, 3, 2, 4));
    write_vu_instruction_pair(&mut code, 8, make_vu_sq(0xF, 4, 2, 0), VU_UPPER_NOP);
    write_vu_instruction_pair(&mut code, 16, make_vu_lower_special(0x6C, 1), VU_UPPER_NOP);

    vu1.state_mut().vi[1] = 0;
    vu1.state_mut().vi[2] = 1;
    vu1.state_mut().vf[2] = [0.0, 0.0, 0.0, 0.0];
    vu1.state_mut().vf[3] = [0.0, 0.0, 0.0, 1.0];
    vu1.execute(&code, &mut data, 0, 10);

    // EXPECTED (upstream l.1360-1372): a 32-byte packet whose bytes
    // 16..32 are {0.0, 0.0, 0.0, 1.0}: PATH1 must see the post-FMAC store,
    // not the stale blue/magenta data.
    let packets = vu1.take_gif_packets();
    assert_eq!(
        packets.len(),
        1,
        "the synthetic scene should emit exactly one PATH1 packet"
    );
    let packet = &packets[0];
    assert_eq!(
        packet.len(),
        32,
        "text regression packet should contain one image qword"
    );
    let mut expected = [0u8; 16];
    for (k, v) in [0.0f32, 0.0, 0.0, 1.0].iter().enumerate() {
        expected[k * 4..k * 4 + 4].copy_from_slice(&v.to_bits().to_le_bytes());
    }
    assert_eq!(
        &packet[16..32],
        &expected[..],
        "PATH1 must observe the post-FMAC store, not stale blue/magenta data"
    );
}

// ---------------------------------------------------------------------------
// Cas 31 — MSCAL can start a VU1 XGKICK program and update GS VRAM
// ---------------------------------------------------------------------------

#[test]
fn mscal_can_start_a_vu1_xgkick_program_and_update_gs_vram() {
    let (mut vu1, mut code, mut data) = make_vu();
    let mut gs = Gs::new();

    // upstream: l.1388-1398 — setup of the image -> VRAM transfer
    // (BITBLTBUF/TRXPOS/TRXREG/TRXDIR). The crate does not expose a public GS
    // register write: `GsHost::write_register` goes through the GIF parser
    // of path 1 (A+D packet), exactly like the hardware stream.
    let bitblt = (0u64 << 0) | (1 << 16) | (0 << 24) | (0 << 32) | (1 << 48) | (0 << 56);
    {
        let mut host = GsHost::new(&mut gs);
        host.write_register(0x50, bitblt); // BITBLTBUF : DBP=0, DBW=1, DPSM=0
        host.write_register(0x51, 0); // TRXPOS : DSAX=DSAY=0
        host.write_register(0x52, 4 | (1 << 32)); // TRXREG : RRW=4, RRH=1
        host.write_register(0x53, 0); // TRXDIR : XDIR=0 (host -> local)
    }

    // upstream: l.1405-1417 — XGKICK vi0, image tag at the head, payload 0x90..0x9F.
    write_vu_instruction_pair(&mut code, 0, make_vu_lower_special(0x6C, 0), 0);

    let gif_tag = make_gif_tag(1, GIF_FMT_IMAGE, 0, true);
    data[0..8].copy_from_slice(&gif_tag.to_le_bytes());
    data[8..16].copy_from_slice(&0u64.to_le_bytes());
    for i in 0..16usize {
        data[16 + i] = 0x90 + i as u8;
    }

    // upstream: l.1434-1435 — MSCAL (IMM=0), three instructions at most.
    let mscal_cmd = make_vif_cmd(0x14, 0, 0);
    let entry = ((mscal_cmd & 0xffff) * 8) & 0x1ff8;
    // The only difference from `process_vif1_mscal`: the same MSCAL, but the XGKICK packets
    // go directly to the GS (PATH1) instead of being captured.
    vu1.exec_with_gs(&mut gs, &code, &mut data, entry, 3);

    // EXPECTED (upstream l.1437-1451): the 4 pixels of row 0 of the VRAM
    // contain 0x90..0x9F via addrPSMCT32(0, 1, x, 0).
    let mut image_ok = true;
    for x in 0..4usize {
        let elem = gs_mem::elem_index(0, 0, 1, x, 0).expect("PSMCT32 element");
        let px = gs.local.read_elem(0, elem).to_le_bytes();
        for c in 0..4usize {
            if px[c] != (0x90 + x * 4 + c) as u8 {
                image_ok = false;
            }
        }
    }
    assert!(
        image_ok,
        "MSCAL-triggered XGKICK should route PATH1 packet into GS VRAM"
    );
}

// ---------------------------------------------------------------------------
// Cas 32 — standalone VU1 code honors the nullable PS2Memory API
// ---------------------------------------------------------------------------

#[test]
fn standalone_vu1_code_honors_the_nullable_ps2memory_api() {
    // upstream: l.1456-1460 — microcode and data outside PS2Memory (8 and 16 bytes).
    let code = vec![0u8; 8];
    let mut data = vec![0u8; 16];

    let mut vu1 = Vu1::new();
    let steps = vu1.execute(&code, &mut data, 0, 1);

    assert_eq!(steps, 1, "one instruction should execute");
    assert_eq!(
        vu1.state().pc,
        0,
        "external code should execute and wrap without dereferencing a null memory tracker"
    );
}
