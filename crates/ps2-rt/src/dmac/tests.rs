//! Tests of the MFIFO ring, of the chain walk and of the "bit i" stop.
//!
//! Each test builds a bare `Ctx` (threads cut) and drives the DMAC through its
//! registers, exactly as the game does: `dma2_write` of CHCR/MADR/QWC/TADR.

use super::*;

/// Series: the tests touch `Ctx` and the environment variables read once
/// (`OnceLock`); they are run one after the other.
static SERIES: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn ctx() -> std::sync::MutexGuard<'static, ()> {
    let g = SERIES.lock().unwrap_or_else(|e| e.into_inner());
    // No GS thread nor VU1: the VIF1 is run here, directly.
    std::env::set_var("FFX_MTGS", "0");
    std::env::set_var("FFX_VU1", "0");
    // dma1b: actif() is disabled by default (dmac.rs:49); the tests must
    // force it, otherwise io_write(FBRST.STC) and the INTC reads see nothing.
    std::env::set_var("FFX_DMAC2", "1");
    g
}

/// 128-bit DMA tag: word 0 (QWC/ID/IRQ), address, TTE words.
fn tag(qwc: u32, id: u32, irq: bool, addr: u32) -> u128 {
    let lo = (qwc as u128) | ((id as u128) << 28) | if irq { 1 << 31 } else { 0 };
    lo | ((addr as u128) << 32)
}

#[test]
fn ring_mask_and_clamp() {
    let _g = ctx();
    let mut c = Ctx::new();
    c.dma2_write(0x1000_e050, 0x0010_0000); // RBOR
    c.dma2_write(0x1000_e040, 0x0000_0ff0); // RBSR: ring of 0x1000 bytes
    assert_eq!(c.ring(0x0010_0000), 0x0010_0000);
    assert_eq!(c.ring(0x0010_0ff0), 0x0010_0ff0);
    // Beyond the end: falls back to the start of the ring.
    assert_eq!(c.ring(0x0010_1000), 0x0010_0000);
    assert_eq!(c.ring(0x0010_1000 + 0x20), 0x0010_0020);
    // RBOR imposes the top of the address: the bits outside RBSR are ignored.
    c.dma2_write(0x1000_e050, 0x0010_2000);
    assert_eq!(c.ring(0x0000_0010), 0x0010_2010);
}

#[test]
fn mfifo_wait_writer_then_resume() {
    let _g = ctx();
    let mut c = Ctx::new();
    let rbor = 0x0010_0000u32;
    let rbsr = 0x0000_0ff0u32;
    c.dma2_write(0x1000_e000, 2 << 2); // D_CTRL.MFD = 2 (VIF1)
    c.dma2_write(0x1000_e050, rbor);
    c.dma2_write(0x1000_e040, rbsr);
    assert!(c.mfifo());

    // The ring contains a CNT tag (ID=1, QWC=1) without useful data.
    c.wq(rbor, tag(1, 1, false, 0));
    c.wq(rbor + 16, 0);

    // Channel 1: chain in the ring; its TADR is at the head of the ring, where
    // the MADR of channel 8 is → it must stop without consuming anything.
    c.dma2_write(0x1000_9010, 0); // MADR ch1
    c.dma2_write(0x1000_9030, rbor); // TADR = head of the ring
    c.dma2_write(0x1000_9000, 0x100 | 1 << 2); // STR | MODE=chain
    assert!(c.dma.mfifo_waiting, "channel 1 must wait for the ring");
    assert_eq!(c.dreg(1, 0) & 0x100, 0x100, "STR stays armed during the wait");
    assert_eq!(c.dreg(1, 0x30), rbor, "TADR does not advance");

    // Channel 8 has written 32 bytes: we advance its MADR by the same amount and
    // start a transfer of 0 qwords (immediate end → channel 1 resumes).
    c.dma2_write(0x1000_d010, rbor + 32);
    c.dma2_write(0x1000_d020, 0);
    c.dma2_write(0x1000_d080, 0);
    c.dma2_write(0x1000_d000, 0x100); // STR, mode normal, QWC = 0
    // The CNT tag has been consumed: TADR has moved to the next byte.
    assert_eq!(c.dreg(1, 0x30), rbor + 32);
    // ...and it waits again for the writer (TADR == MADR ch8).
    assert!(c.dma.mfifo_waiting);

    // The game writes an END tag at the next position and advances channel 8.
    c.wq(rbor + 32, tag(0, 7, false, 0));
    c.dma2_write(0x1000_d010, rbor + 48);
    c.dma2_write(0x1000_d000, 0x100);
    // END: the chain is finished, STR drops, D_STAT carries bit 1.
    assert_eq!(c.dreg(1, 0) & 0x100, 0, "STR drops at the end of the chain");
    assert_eq!(c.dreg(1, 0x20), 0, "QWC reset to zero");
    assert_eq!(c.io.get(&0x1000_e010).copied().unwrap_or(0) & 2, 2, "D_STAT bit 1");
    assert!(!c.dma.mfifo_waiting);
}

#[test]
fn mfifo_cnt_wait_its_charge_useful_complete() {
    let _g = ctx();
    let mut c = Ctx::new();
    let rbor = 0x0010_0000u32;
    let rbsr = 0x0000_0ff0u32;
    c.dma2_write(0x1000_e000, 2 << 2);
    c.dma2_write(0x1000_e050, rbor);
    c.dma2_write(0x1000_e040, rbsr);
    // CNT tag of 3 qwords; channel 8 has only copied the tag + 1 qword so far.
    c.wq(rbor, tag(3, 1, false, 0));
    c.dma2_write(0x1000_d010, rbor + 32);
    c.dma2_write(0x1000_9030, rbor);
    c.dma2_write(0x1000_9000, 0x100 | 1 << 2);
    assert!(c.dma.mfifo_waiting, "incomplete payload: waiting");
    assert_eq!(c.dreg(1, 0x30), rbor, "the tag is not consumed");
    // Channel 8 completes the data: the tag passes in full.
    c.dma2_write(0x1000_d010, rbor + 64);
    c.dma2_write(0x1000_d020, 0);
    c.dma2_write(0x1000_d000, 0x100);
    assert_eq!(c.dreg(1, 0x30), rbor + 64, "CNT tag consumed after completion");
    assert!(c.dma.mfifo_waiting);
}

#[test]
fn bit_i_stop_vif_and_stc_relaunch_dma() {
    let _g = ctx();
    let mut c = Ctx::new();
    let chain = 0x0020_0000u32;
    // CNT tag (ID=1) of 1 qword: the payload is a NOP with bit i (bit 31).
    c.wq(chain, tag(1, 1, false, 0));
    c.wq(chain + 16, 0x8000_0000);
    // END tag next (must NOT be reached before the STC).
    c.wq(chain + 32, tag(0, 7, false, 0));

    c.dma2_write(0x1000_9030, chain);
    c.dma2_write(0x1000_9000, 0x100 | 1 << 2);
    // The shadow VIF saw a command with bit 31: STAT |= 0xC00, stop.
    assert_eq!(c.vif1_stat() & 0xC00, 0xC00);
    assert!(c.dma.shadow.stalled);
    assert!(c.dma.paused[1]);
    assert_eq!(c.dreg(1, 0) & 0x100, 0x100, "the DMA is paused, STR armed");
    assert_eq!(c.dreg(1, 0x30), chain + 32, "TADR is after the consumed tag");
    assert_eq!(c.dma.intc & (1 << 5), 1 << 5, "VIF1 interrupt (INTC 5) raised");
    // INTC_STAT read back by the game carries the bit of cause 5.
    assert_eq!(c.rw(0x1000_f000) & (1 << 5), 1 << 5);

    // FBRST.STC (bit 3): the stop is lifted, the DMA restarts and ends on END.
    c.io_write(0x1000_3c10, 8);
    assert!(!c.dma.shadow.stalled);
    assert_eq!(c.vif1_stat() & 0xC00, 0, "STAT cleared by STC");
    assert_eq!(c.dreg(1, 0) & 0x100, 0, "chain finished after resume");

    // The VIF1 (GS thread or direct) has indeed run the resume: its stop
    // state is lifted too.
    assert!(!c.vu.vif1.stalled);
}

#[test]
fn chain_linear_finish_and_advance_madr_tadr() {
    let _g = ctx();
    let mut c = Ctx::new();
    let chain = 0x0030_0000u32;
    // CNT (2 qwords in line), then REF (data elsewhere), then END.
    c.wq(chain, tag(2, 1, false, 0));
    c.wq(chain + 16, 0);
    c.wq(chain + 32, 0);
    c.wq(chain + 48, tag(1, 3, false, 0x0038_0000));
    c.wq(0x0038_0000, 0x1111_2222_3333_4444_5555_6666_7777_8888);
    c.wq(chain + 64, tag(0, 7, false, 0));

    c.dma2_write(0x1000_9000, 0x100 | 1 << 2);
    c.dma2_write(0x1000_9030, chain);
    // (CHCR was written before TADR: we restart cleanly)
    c.dma2_write(0x1000_9000, 0);
    c.dma2_write(0x1000_9010, 0);
    c.dma2_write(0x1000_9030, chain);
    c.dma2_write(0x1000_9000, 0x100 | 1 << 2);

    assert_eq!(c.dreg(1, 0) & 0x100, 0, "STR drops");
    assert_eq!(c.dreg(1, 0x20), 0, "QWC at zero");
    // TADR stays on the END tag (dmac.cpp); MADR = end of the data of the END tag.
    assert_eq!(c.dreg(1, 0x30), chain + 64);
    assert_eq!(c.dreg(1, 0x10), chain + 80);
    assert_eq!(c.io.get(&0x1000_e010).copied().unwrap_or(0) & 2, 2, "D_STAT bit 1");
}

#[test]
fn call_ret_use_it_stack_asr() {
    let _g = ctx();
    let mut c = Ctx::new();
    let chain = 0x0040_0000u32;
    // CALL (ID=5) to 0x0040_1000, the continuation is at chain+16; RET (ID=6) returns
    // to the continuation; END ends.
    c.wq(chain, tag(0, 5, false, 0x0040_1000));
    c.wq(chain + 16, tag(0, 7, false, 0)); // suite : END
    c.wq(0x0040_1000, tag(0, 6, false, 0)); // sub-chain: RET
    c.dma2_write(0x1000_9030, chain);
    c.dma2_write(0x1000_9000, 0x100 | 1 << 2);
    // After CALL, ASR0 = return address (chain+16).
    assert_eq!(c.dreg(1, 0x40), chain + 16);
    assert_eq!(c.dreg(1, 0) & 0x100, 0, "chain finished after RET + END");
}

#[test]
fn ret_empty_stack_finish_chain() {
    let _g = ctx();
    let mut c = Ctx::new();
    let chain = 0x0050_0000u32;
    c.wq(chain, tag(0, 6, false, 0)); // RET without CALL
    c.dma2_write(0x1000_9030, chain);
    c.dma2_write(0x1000_9000, 0x100 | 1 << 2);
    assert_eq!(c.dreg(1, 0) & 0x100, 0, "RET with an empty stack = end of chain");
}

#[test]
fn tie_and_tag_irq_finish_chain() {
    let _g = ctx();
    let mut c = Ctx::new();
    let chain = 0x0060_0000u32;
    c.wq(chain, tag(1, 1, true, 0)); // CNT with IRQ
    c.wq(chain + 16, 0);
    c.wq(chain + 32, tag(0, 7, false, 0));
    c.dma2_write(0x1000_9030, chain);
    c.dma2_write(0x1000_9000, 0x100 | 1 << 2 | 1 << 7); // STR | chain | TIE
    assert_eq!(c.dreg(1, 0) & 0x100, 0, "TIE + IRQ tag ends the transfer");
    assert_eq!(c.dreg(1, 0x30), chain + 32, "TADR stopped after the IRQ tag");
}

#[test]
fn shadow_suit_charge_lengths_useful() {
    let _g = ctx();
    let mut s = VifShadow::default();
    // STCYCL (cl=1, wl=1), then UNPACK V4-32 of 2 vectors = 8 words.
    s.push(&[0x0100_0101]);
    s.push(&[0x6c02_0000 | 0x0000_0000]);
    assert_eq!(s.need, 8, "UNPACK V4-32 of 2 vectors = 8 words of wait");
    s.push(&[0, 0, 0, 0, 0, 0, 0, 0]);
    assert_eq!(s.need, 0);
    assert!(!s.stalled);
    // The 8 payload words are not taken for commands.
    assert_eq!(s.cmds, 2);
    // Next command with bit 31: stop after its payload.
    s.push(&[0x8000_0020, 0xdead_beef]);
    assert!(s.stalled);
    assert_eq!(s.stat & 0xC00, 0xC00);
    s.stc();
    assert!(!s.stalled);
    assert_eq!(s.stat & 0x3F00, 0);
}

// --- Resume 4: fidelity to `dmac.cpp` (CHCR from the tag, initial QWC block) ---

#[test]
fn chcr_top_mis_a_day_from_tag() {
    let _g = ctx();
    let mut c = Ctx::new();
    let chain = 0x0070_0000u32;
    // CNT (id=1) then END (id=7): the top of CHCR must end on the ID of the last
    // tag read, as `dmac.cpp:257`.
    c.wq(chain, tag(1, 1, false, 0));
    c.wq(chain + 32, tag(0, 7, false, 0));
    c.dma2_write(0x1000_9030, chain);
    c.dma2_write(0x1000_9000, 0x100 | 1 << 2); // STR | chain mode
    // Bottom of CHCR intact (STR dropped, TIE = 0), top = ID of the END tag (7).
    assert_eq!(c.dreg(1, 0) & 0x100, 0, "STR drops at the end of the chain");
    assert_eq!((c.dreg(1, 0) >> 28) & 7, 7, "CHCR[30:28] = ID of the last tag");
    assert_eq!(c.dreg(1, 0x30), chain + 32, "TADR stays on the END tag");
}

#[test]
fn qwc_initial_consume_block_before_tags() {
    let _g = ctx();
    let mut c = Ctx::new();
    let data = 0x0030_0000u32;
    let chain = 0x0040_0000u32;
    // Two qwords already armed (MADR/QWC) to deliver before reading the tags
    // (`dmac.cpp:229-247`), then an END tag.
    c.wq(chain, tag(0, 7, false, 0));
    c.dma2_write(0x1000_9010, data); // MADR of the pending block
    c.dma2_write(0x1000_9020, 2); // QWC
    c.dma2_write(0x1000_9030, chain); // TADR
    c.dma2_write(0x1000_9000, 0x100 | 1 << 2);
    assert_eq!(c.dreg(1, 0x20), 0, "QWC consumed");
    assert_eq!(c.dreg(1, 0x10), data + 32, "MADR advanced by 2 qwords");
    assert_eq!(c.dreg(1, 0) & 0x100, 0, "chain finished on END");
    assert_eq!(c.io.get(&0x1000_e010).copied().unwrap_or(0) & 2, 2, "D_STAT bit 1");
}

#[test]
fn initial_block_at_bit_i_pause_then_stc_resume() {
    let _g = ctx();
    let mut c = Ctx::new();
    let data = 0x0035_0000u32;
    let chain = 0x0045_0000u32;
    // The pending block contains a command with bit i: the VIF stops, the DMA
    // is paused without ending the chain (ID of the block = CNT, so no end).
    c.wq(data, 0x8000_0000);
    c.wq(chain, tag(0, 7, false, 0));
    c.dma2_write(0x1000_9010, data);
    c.dma2_write(0x1000_9020, 1);
    c.dma2_write(0x1000_9030, chain);
    c.dma2_write(0x1000_9000, 0x100 | 1 << 2 | 1 << 28); // STR | chain | ID=1
    assert!(c.dma.shadow.stalled, "bit i executed in the initial block");
    assert!(c.dma.paused[1]);
    assert!(!c.dma.pause_end[1], "CNT does not end the chain");
    assert_eq!(c.dreg(1, 0) & 0x100, 0x100, "STR stays armed while paused");
    assert_eq!(c.dreg(1, 0x30), chain, "TADR not yet consumed");
    // STC: resume, then the END tag ends the chain.
    c.io_write(0x1000_3c10, 8);
    assert!(!c.dma.shadow.stalled);
    assert_eq!(c.dreg(1, 0) & 0x100, 0, "chain finished after resume");
    assert_eq!(c.dreg(1, 0x30), chain);
}

/// FFX_EE3: block copy fromSPR against the quadword-by-quadword loop
/// (final memory and SADR identical, on random sizes/addresses,
/// including overlaps, edges of the fast zone and wrap-around of the SPR).
#[test]
fn ee3_spr_to_ram_old_equal() {
    let _g = ctx();
    let mut state_value = 0x9e37_79b9_7f4a_7c15u64;
    let mut random = move || {
        state_value ^= state_value << 13;
        state_value ^= state_value >> 7;
        state_value ^= state_value << 17;
        state_value
    };
    for _ in 0..400 {
        let mut a = Ctx::new();
        for o in a.ram.iter_mut().take(0x20_0000) {
            *o = random() as u8;
        }
        let mut b = Ctx::new();
        b.ram.copy_from_slice(&a.ram);
        let qwc = (random() % 300) as u32;
        let sadr = ((random() as u32) & 0x3ff0) | 0;
        let madr = match random() % 4 {
            0 => (random() as u32) & 0x0001_fff0,                   // overlaps the SPR
            1 => 0x01ff_ff00 + ((random() as u32) & 0xf0),          // edge of the fast zone
            _ => 0x0010_0000 + ((random() as u32) & 0x000f_fff7),   // any RAM (unaligned)
        };
        for c in [&mut a, &mut b] {
            c.dset(8, 0x80, sadr);
            c.dset(8, 0x10, madr);
        }
        a.dma2_spr_to_ram_mode(qwc, false);
        b.dma2_spr_to_ram_mode(qwc, true);
        assert!(a.ram == b.ram, "ram qwc={qwc} sadr={sadr:#x} madr={madr:#x}");
        assert_eq!(a.dreg(8, 0x80), b.dreg(8, 0x80), "sadr final");
        assert_eq!(a.dreg(8, 0x10), b.dreg(8, 0x10), "madr");
    }
}

/// FFX_EE3: `slice_qw` returns exactly the bytes that `rq` reads.
#[test]
fn ee3_slice_qw_equal_rq() {
    let _g = ctx();
    let mut c = Ctx::new();
    for (i, o) in c.ram.iter_mut().enumerate().take(0x1000) {
        *o = (i * 7) as u8;
    }
    let t = c.slice_qw(0x20, 5).unwrap();
    for k in 0..5usize {
        let q = u128::from_le_bytes(<[u8; 16]>::try_from(&t[16 * k..16 * k + 16]).unwrap());
        assert_eq!(q, c.rq(0x20 + 16 * k as u32));
    }
    assert!(c.slice_qw(0x01ff_fff0, 1).is_some());
    assert!(c.slice_qw(0x01ff_fff0, 2).is_none());
    assert!(c.slice_qw(0x0200_0000, 1).is_none());
}

/// Micro-benchmark: `cargo test -p ps2-rt --lib ee3_bench -- --ignored --nocapture`
#[test]
#[ignore]
fn ee3_bench() {
    let _g = ctx();
    let mut c = Ctx::new();
    for fast in [false, true, false, true] {
        let t = std::time::Instant::now();
        for i in 0..20_000u32 {
            c.dset(8, 0x80, 0);
            c.dset(8, 0x10, 0x0010_0000 + (i & 0xff) * 0x1000);
            c.dma2_spr_to_ram_mode(128, fast);
        }
        eprintln!("EE3 bench fast={fast}: {:?}", t.elapsed());
    }
}

/// FFX_EE4: copy fromSPR to the MFIFO ring by slices against the quadword-by-quadword loop
/// (RAM, SADR, MADR identical; rings, wrap-arounds of the SPR and of the ring,
/// zone near the fast limit).
#[test]
fn ee4_spr_to_ring_old_equal() {
    let _g = ctx();
    let mut state_value = 0x1234_5678_9abc_def1u64;
    let mut random = move || {
        state_value ^= state_value << 13;
        state_value ^= state_value >> 7;
        state_value ^= state_value << 17;
        state_value
    };
    for _ in 0..600 {
        let mut a = Ctx::new();
        for o in a.ram.iter_mut().take(0x40_0000) {
            *o = random() as u8;
        }
        let mut b = Ctx::new();
        b.ram.copy_from_slice(&a.ram);
        let size_value: u32 = 0x1000 << (random() % 5); // 4 Kio .. 64 Kio
        let rbsr = size_value - 1;
        let rbor = ((random() as u32) % 0x30) * size_value + 0x0010_0000;
        let qwc = (random() % 700) as u32;
        let sadr = (random() as u32) & 0x3ff0;
        let madr = rbor + (random() as u32 & rbsr & !0xf) + if random() % 4 == 0 { 8 } else { 0 };
        for c in [&mut a, &mut b] {
            c.io.insert(0x1000_e000, 8); // MFD = 2
            c.io.insert(0x1000_e050, rbor);
            c.io.insert(0x1000_e040, rbsr & !0xf);
            c.dset(8, 0x80, sadr);
            c.dset(8, 0x10, madr);
        }
        a.dma2_spr_to_ram_mode(qwc, false);
        b.dma2_spr_to_ram_mode(qwc, true);
        assert!(a.ram == b.ram, "ram qwc={qwc} sadr={sadr:#x} madr={madr:#x} rbor={rbor:#x} rbsr={rbsr:#x}");
        assert_eq!(a.dreg(8, 0x80), b.dreg(8, 0x80), "sadr final");
        assert_eq!(a.dreg(8, 0x10), b.dreg(8, 0x10), "madr");
    }
}

/// Micro-benchmark: `cargo test -p ps2-rt --lib ee4_bench -- --ignored --nocapture`
#[test]
#[ignore]
fn ee4_bench() {
    let _g = ctx();
    let mut c = Ctx::new();
    c.io.insert(0x1000_e000, 8);
    c.io.insert(0x1000_e050, 0x0010_0000);
    c.io.insert(0x1000_e040, 0xfff0);
    for fast in [false, true, false, true] {
        let t = std::time::Instant::now();
        for i in 0..20_000u32 {
            c.dset(8, 0x80, 0);
            c.dset(8, 0x10, 0x0010_0000 + (i & 0xff) * 0x100);
            c.dma2_spr_to_ram_mode(128, fast);
        }
        eprintln!("EE4 ring bench fast={fast}: {:?}", t.elapsed());
    }
}
