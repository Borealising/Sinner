//! VU1: pipeline scheduler (queues, latencies, commit, flush, XGKICK).
//!
//! Origin: ran-j/PS2Recomp, commit e563698 (GPL-3.0)
//!   ps2xRuntime/src/lib/vu/ps2_vu1_core.cpp
//!       resetScheduler (67), queueFsset (559), queueClip (583), queueFcset (602),
//!       queueQ (626), queueP (636), queueStore (655), queueVfWrite (672),
//!       queueViWrite (699), queueAccWrite (720), commitReadyPipelines (745),
//!       progressXgkick (843), finishXgkick (917), advanceOneCycle (942),
//!       advanceTo (952), pipelinesPending (958), flushPipelines (983),
//!       calculatePairReadyCycle (989), markPairWrites (1037)
//!
//! Line-by-line translation. The upstream is a class (`VU1Interpreter`) whose
//! state is split between two structures of the contract:
//!   - `Vu1InterpreterFields`: the queues and the counters (ex-`m_flagPipeline`,
//!     `m_fdiv`, `m_efu`, `m_storePipeline`, `m_vfWritePipeline`,
//!     `m_viWritePipeline`, `m_accWritePipeline`, `m_xgkick`, `m_vfReady`,
//!     `m_viReady`, `m_accReady`, `m_vfLatestWrite`, `m_viLatestWrite`,
//!     `m_accLatestWrite`, `m_cycle`, `m_nextWriteSequence`,
//!     `m_efuResourceReady`, `m_workingClip`, `m_stopRequested`);
//!   - `Vu1State`: the architectural state written at commit (`m_state.*`).
//! What stays outside the contract and comes in as a parameter:
//!   - `vu_data`: the active VU data memory (`m_activeVuData` /
//!     `m_activeVuDataSize`);
//!   - `host`: `m_activeMemory` / `m_activeGs` (sending the XGKICK packet).
//!
//! No latency is invented: the only constants used are
//! `K_FMAC_LATENCY` and `K_ACC_FORWARD_LATENCY` of the contract (+1 hard cycle of the LSU
//! in `queue_store`, as upstream :662).

use super::model::{
    DecodedInstructionPair, FlagPipelineEntry, InstructionUsage, PendingAccWrite, PendingStore,
    PendingVfWrite, PendingViWrite, Pipeline, ScalarPipelineEntry, Unit, Vu1Host,
    Vu1InterpreterFields, Vu1State, K_ACC_FORWARD_LATENCY, K_FMAC_LATENCY,
};

// ---------------------------------------------------------------------------
// Local helpers (upstream: ps2_vu1_core.cpp:19 and :1575)
// ---------------------------------------------------------------------------

/// upstream: ps2_vu1_core.cpp:19 — `laneForComponent`
#[inline]
fn lane_for_component(component: u32) -> u8 {
    1u8 << (3u32 - component)
}

/// upstream: ps2_vu1_core.cpp:1575 — `reportReservedInstruction`: upstream logs
/// then sets `m_stopRequested`. The message is reproduced identically.
fn report_reserved_instruction(
    fields: &mut Vu1InterpreterFields,
    state: &Vu1State,
    upper: bool,
    instruction: u32,
) {
    eprintln!(
        "[VU{} reserved {}] cycle={} pc=0x{:x} instruction=0x{:x}",
        if fields.unit == Unit::Vu1 { "1" } else { "0" },
        if upper { "upper" } else { "lower" },
        fields.cycle,
        state.pc,
        instruction
    );
    fields.stop_requested = true;
}

/// upstream: ps2_vu1_core.cpp:126 — `normalizeResult`, reduced to the value (the
/// `laneFlags` are ignored by `queueQ`/`queueP`, cf. :628 and :638).
fn normalize_result(value: f32) -> f32 {
    let mut bits = value.to_bits();
    let exponent = (bits >> 23) & 0xFF;
    if exponent == 0 {
        bits &= 0x8000_0000;
    } else if exponent == 0xFF {
        bits = (bits & 0x8000_0000) | 0x7F7F_FFFF;
    }
    f32::from_bits(bits)
}

// ---------------------------------------------------------------------------
// resetScheduler
// ---------------------------------------------------------------------------

/// upstream: ps2_vu1_core.cpp:67 — `resetScheduler`.
///
/// Does not touch `m_cycle` (upstream does not reset it here).
pub fn reset_scheduler(fields: &mut Vu1InterpreterFields, state: &Vu1State) {
    // upstream: :69-82
    fields.flag_pipeline = Default::default();
    fields.fdiv = Default::default();
    fields.efu = Default::default();
    fields.store_pipeline = Default::default();
    fields.vf_write_pipeline = Default::default();
    fields.vi_write_pipeline = Default::default();
    fields.acc_write_pipeline = Default::default();
    fields.xgkick = Default::default();
    fields.vf_ready = Default::default();
    fields.vi_ready = Default::default();
    fields.acc_ready = Default::default();
    fields.vf_latest_write = Default::default();
    fields.vi_latest_write = Default::default();
    fields.acc_latest_write = Default::default();
    fields.next_write_sequence = 0;
    fields.efu_resource_ready = 0;
    // upstream: :85
    fields.working_clip = state.clip;
    // upstream: :86-88
    fields.vi_branch_backup_value = 0;
    fields.vi_branch_backup_reg = 0;
    fields.vi_branch_backup_valid = false;
    // upstream: :89-91
    fields.stop_requested = false;
    fields.pending_halt_d = false;
    fields.pending_halt_t = false;
}

// ---------------------------------------------------------------------------
// Write queues (queue*)
// ---------------------------------------------------------------------------

/// upstream: ps2_vu1_core.cpp:559 — `queueFsset`: writes the sticky flags (bits 6..11).
pub fn queue_fsset(fields: &mut Vu1InterpreterFields, state: &Vu1State, immediate: u16) {
    let cycle = fields.cycle;

    // upstream: :561-565 — an FSSET cancels the status in flight issued this cycle.
    for entry in fields.flag_pipeline.iter_mut() {
        if entry.valid && entry.issue_cycle == cycle {
            entry.writes_status = false;
        }
    }

    // upstream: :567-579
    for entry in fields.flag_pipeline.iter_mut() {
        if !entry.valid {
            *entry = FlagPipelineEntry::default();
            entry.valid = true;
            entry.issue_cycle = cycle;
            entry.ready_cycle = cycle + K_FMAC_LATENCY as u64;
            fields.next_ready = fields.next_ready.min(entry.ready_cycle);
            fields.nr[0] = fields.nr[0].min(entry.ready_cycle);
            entry.status = (immediate as u32) & 0xFC0;
            entry.writes_sticky = true;
            return;
        }
    }
    // upstream: :580
    report_reserved_instruction(fields, state, false, 0xFFFF_FFFE);
}

/// upstream: ps2_vu1_core.cpp:583 — `queueClip`: shifts the working clip and pushes.
pub fn queue_clip(fields: &mut Vu1InterpreterFields, state: &Vu1State, clip: u32) {
    let cycle = fields.cycle;

    // upstream: :585
    fields.working_clip = ((fields.working_clip << 6) | (clip & 0x3F)) & 0xFF_FFFF;

    // upstream: :586-598
    for entry in fields.flag_pipeline.iter_mut() {
        if !entry.valid {
            *entry = FlagPipelineEntry::default();
            entry.valid = true;
            entry.issue_cycle = cycle;
            entry.ready_cycle = cycle + K_FMAC_LATENCY as u64;
            fields.next_ready = fields.next_ready.min(entry.ready_cycle);
            fields.nr[0] = fields.nr[0].min(entry.ready_cycle);
            entry.clip = fields.working_clip;
            entry.writes_clip = true;
            return;
        }
    }
    // upstream: :599
    report_reserved_instruction(fields, state, true, 0xFFFF_FFFD);
}

/// upstream: ps2_vu1_core.cpp:602 — `queueFcset`: absolute clip.
pub fn queue_fcset(fields: &mut Vu1InterpreterFields, state: &Vu1State, clip: u32) {
    let cycle = fields.cycle;

    // upstream: :604
    fields.working_clip = clip & 0xFF_FFFF;

    // upstream: :605-609
    for entry in fields.flag_pipeline.iter_mut() {
        if entry.valid && entry.issue_cycle == cycle {
            entry.writes_clip = false;
        }
    }

    // upstream: :610-622
    for entry in fields.flag_pipeline.iter_mut() {
        if !entry.valid {
            *entry = FlagPipelineEntry::default();
            entry.valid = true;
            entry.issue_cycle = cycle;
            entry.ready_cycle = cycle + K_FMAC_LATENCY as u64;
            fields.next_ready = fields.next_ready.min(entry.ready_cycle);
            fields.nr[0] = fields.nr[0].min(entry.ready_cycle);
            entry.clip = fields.working_clip;
            entry.writes_clip = true;
            return;
        }
    }
    // upstream: :623
    report_reserved_instruction(fields, state, false, 0xFFFF_FFFA);
}

/// upstream: ps2_vu1_core.cpp:626 — `queueQ`: a single FDIV entry (no queue).
pub fn queue_q(fields: &mut Vu1InterpreterFields, value: f32, latency: u32, status_di: u32) {
    // upstream: :628-629
    let value = normalize_result(value);
    // upstream: :630-633
    fields.fdiv.valid = true;
    fields.fdiv.ready_cycle = fields.cycle + latency as u64;
    fields.next_ready = fields.next_ready.min(fields.fdiv.ready_cycle);
    fields.fdiv.value = value;
    fields.fdiv.status_di = status_di & 0x30;
}

/// upstream: ps2_vu1_core.cpp:636 — `queueP`: two EFU entries.
pub fn queue_p(fields: &mut Vu1InterpreterFields, state: &Vu1State, value: f32, latency: u32) {
    // upstream: :638-639
    let value = normalize_result(value);
    let cycle = fields.cycle;

    // upstream: :640-652
    for entry in fields.efu.iter_mut() {
        if !entry.valid {
            entry.valid = true;
            entry.ready_cycle = cycle + latency as u64;
            fields.next_ready = fields.next_ready.min(entry.ready_cycle);
            entry.value = value;
            // upstream: :647 — the EFU throughput is one cycle shorter than
            // the visibility of the result.
            fields.efu_resource_ready = cycle + (if latency > 0 { latency - 1 } else { 0 }) as u64;
            return;
        }
    }
    // upstream: :652
    report_reserved_instruction(fields, state, false, 0xFFFF_FFF9);
}

/// upstream: ps2_vu1_core.cpp:655 — `queueStore`: LSU, always +1 cycle.
pub fn queue_store(
    fields: &mut Vu1InterpreterFields,
    state: &Vu1State,
    address: u32,
    words: [u32; 4],
    lane_mask: u8,
) {
    let cycle = fields.cycle;

    // FFX_MATTRACE: VU1 write (SQ/SQI/SQD/ISW/ISWR) into quadwords 0x04..0x37.
    if crate::mattrace::active() && crate::mattrace::watched(address as usize / 16) && crate::mattrace::line() {
        let qw = address as usize / 16;
        let ws: Vec<String> = (0..4u32)
            .map(|c| {
                if lane_mask & lane_for_component(c) != 0 {
                    crate::mattrace::word(words[c as usize])
                } else {
                    "-".to_string()
                }
            })
            .collect();
        eprintln!(
            "MATTRACE VU1-STORE vbl={} entry={} pc=0x{:04x} cycle={cycle} qw=0x{qw:02x} lanes=0x{lane_mask:x} words=[{}]",
            crate::mattrace::VBL.load(std::sync::atomic::Ordering::Relaxed),
            crate::mattrace::entry(),
            state.pc,
            ws.join(" ")
        );
    }

    // upstream: :657-668
    for store in fields.store_pipeline.iter_mut() {
        if !store.valid {
            store.valid = true;
            store.ready_cycle = cycle + 1u64;
            fields.next_ready = fields.next_ready.min(store.ready_cycle);
            fields.nr[1] = fields.nr[1].min(store.ready_cycle);
            store.address = address;
            store.lane_mask = lane_mask;
            store.words = words;
            return;
        }
    }
    // upstream: :669
    report_reserved_instruction(fields, state, false, 0xFFFF_FFFC);
}

/// upstream: ps2_vu1_core.cpp:672 — `queueVfWrite`.
pub fn queue_vf_write(
    fields: &mut Vu1InterpreterFields,
    state: &Vu1State,
    reg: u8,
    lane_mask: u8,
    value: [f32; 4],
    latency: u32,
) {
    // upstream: :675-676
    if reg == 0 || lane_mask == 0 {
        return;
    }
    let cycle = fields.cycle;

    // upstream: :677-695
    for index in 0..fields.vf_write_pipeline.len() {
        if !fields.vf_write_pipeline[index].valid {
            // upstream: :681-687
            fields.next_write_sequence += 1;
            let sequence = fields.next_write_sequence;
            {
                let write = &mut fields.vf_write_pipeline[index];
                *write = PendingVfWrite::default();
                write.valid = true;
                write.ready_cycle = cycle + latency as u64;
                fields.next_ready = fields.next_ready.min(write.ready_cycle);
                fields.nr[2] = fields.nr[2].min(write.ready_cycle);
                write.sequence = sequence;
                write.reg = reg;
                write.lane_mask = lane_mask;
                write.value = value;
            }
            // upstream: :688-692
            for component in 0..4u32 {
                if (lane_mask & lane_for_component(component)) != 0 {
                    fields.vf_latest_write[reg as usize][component as usize] = sequence;
                }
            }
            return;
        }
    }
    // upstream: :696
    report_reserved_instruction(fields, state, false, 0xFFFF_FFF7);
}

/// upstream: ps2_vu1_core.cpp:699 — `queueViWrite`.
pub fn queue_vi_write(
    fields: &mut Vu1InterpreterFields,
    state: &Vu1State,
    reg: u8,
    value: i32,
    latency: u32,
) {
    // upstream: :701-702
    if reg == 0 {
        return;
    }
    let cycle = fields.cycle;

    // upstream: :703-716
    for index in 0..fields.vi_write_pipeline.len() {
        if !fields.vi_write_pipeline[index].valid {
            fields.next_write_sequence += 1;
            let sequence = fields.next_write_sequence;
            {
                let write = &mut fields.vi_write_pipeline[index];
                *write = PendingViWrite::default();
                write.valid = true;
                write.ready_cycle = cycle + latency as u64;
                fields.next_ready = fields.next_ready.min(write.ready_cycle);
                fields.nr[3] = fields.nr[3].min(write.ready_cycle);
                write.sequence = sequence;
                write.reg = reg;
                write.value = value;
            }
            // upstream: :713
            fields.vi_latest_write[reg as usize] = sequence;
            return;
        }
    }
    // upstream: :717
    report_reserved_instruction(fields, state, false, 0xFFFF_FFF6);
}

/// upstream: ps2_vu1_core.cpp:720 — `queueAccWrite`.
pub fn queue_acc_write(
    fields: &mut Vu1InterpreterFields,
    state: &Vu1State,
    lane_mask: u8,
    value: [f32; 4],
    latency: u32,
) {
    // upstream: :722-723
    if lane_mask == 0 {
        return;
    }
    let cycle = fields.cycle;

    // upstream: :724-741
    for index in 0..fields.acc_write_pipeline.len() {
        if !fields.acc_write_pipeline[index].valid {
            fields.next_write_sequence += 1;
            let sequence = fields.next_write_sequence;
            {
                let write = &mut fields.acc_write_pipeline[index];
                *write = PendingAccWrite::default();
                write.valid = true;
                write.ready_cycle = cycle + latency as u64;
                fields.next_ready = fields.next_ready.min(write.ready_cycle);
                fields.nr[4] = fields.nr[4].min(write.ready_cycle);
                write.sequence = sequence;
                write.lane_mask = lane_mask;
                write.value = value;
            }
            // upstream: :734-738
            for component in 0..4u32 {
                if (lane_mask & lane_for_component(component)) != 0 {
                    fields.acc_latest_write[component as usize] = sequence;
                }
            }
            return;
        }
    }
    // upstream: :742
    report_reserved_instruction(fields, state, true, 0xFFFF_FFF5);
}

// ---------------------------------------------------------------------------
// Commit
// ---------------------------------------------------------------------------

/// upstream: ps2_vu1_core.cpp:745 — `commitReadyPipelines`.
///
/// Commit order (to be respected): flags, FDIV (Q), EFU (P), stores (memory),
/// VF, VI, ACC. Each write is only visible if its `sequence` is still
/// the last one engaged on the lane (`vf_latest_write` / `vi_latest_write` /
/// `acc_latest_write`).
pub fn commit_ready_pipelines(
    fields: &mut Vu1InterpreterFields,
    state: &mut Vu1State,
    vu_data: &mut [u8],
) {
    let cycle = fields.cycle;
    // Nothing is ready before next_ready: no entry changes state.
    if cycle < fields.next_ready {
        return;
    }
    let mut next = u64::MAX;

    if cycle >= fields.nr[0] {
    let mut mm = u64::MAX;
    // upstream: :747-766
    for index in 0..fields.flag_pipeline.len() {
        // In-place test: no copy of a non-ready entry (several times per cycle).
        if !fields.flag_pipeline[index].valid {
            continue;
        }
        if fields.flag_pipeline[index].ready_cycle > cycle {
            mm = mm.min(fields.flag_pipeline[index].ready_cycle);
            continue;
        }
        let entry = fields.flag_pipeline[index];
        // upstream: :752-753
        if entry.writes_mac {
            state.mac = entry.mac;
        }
        // upstream: :754-758
        if entry.writes_status {
            let current = entry.status & 0xF;
            state.status = (state.status & 0xFF0) | current | ((current | entry.extra_sticky) << 6);
        }
        // upstream: :759-762
        if entry.writes_sticky {
            state.status = (state.status & 0x03F) | (entry.status & 0xFC0);
        }
        // upstream: :763-764
        if entry.writes_clip {
            state.clip = entry.clip;
        }
        // upstream: :765
        fields.flag_pipeline[index] = FlagPipelineEntry::default();
    }

    fields.nr[0] = mm;
    next = next.min(mm);
    } else {
        next = next.min(fields.nr[0]);
    }
    // upstream: :768-774 — Q
    if fields.fdiv.valid && fields.fdiv.ready_cycle <= cycle {
        state.q = fields.fdiv.value;
        let current_di = fields.fdiv.status_di & 0x30;
        state.status = (state.status & 0xFCF) | current_di | (current_di << 6);
        fields.fdiv = ScalarPipelineEntry::default();
    } else if fields.fdiv.valid {
        next = next.min(fields.fdiv.ready_cycle);
    }

    // upstream: :776-783 — P
    for entry in fields.efu.iter_mut() {
        if entry.valid && entry.ready_cycle <= cycle {
            state.p = entry.value;
            *entry = ScalarPipelineEntry::default();
        } else if entry.valid {
            next = next.min(entry.ready_cycle);
        }
    }

    if cycle >= fields.nr[1] {
    let mut mm = u64::MAX;
    // upstream: :785-801 — LSU stores to VU memory
    for index in 0..fields.store_pipeline.len() {
        if !fields.store_pipeline[index].valid {
            continue;
        }
        if fields.store_pipeline[index].ready_cycle > cycle {
            mm = mm.min(fields.store_pipeline[index].ready_cycle);
            continue;
        }
        let store = fields.store_pipeline[index];
        // upstream: :789 — `m_activeVuData && address + 16 <= m_activeVuDataSize`
        let base = store.address as usize;
        if !vu_data.is_empty() && base + 16 <= vu_data.len() {
            let mut old_words = [0u32; 4];
            for (component, word) in old_words.iter_mut().enumerate() {
                let at = base + component * 4;
                *word = u32::from_le_bytes([
                    vu_data[at],
                    vu_data[at + 1],
                    vu_data[at + 2],
                    vu_data[at + 3],
                ]);
            }
            // upstream: :793-797
            for (component, word) in old_words.iter_mut().enumerate() {
                if (store.lane_mask & lane_for_component(component as u32)) != 0 {
                    *word = store.words[component];
                }
            }
            // upstream: :798
            for (component, word) in old_words.iter().enumerate() {
                let at = base + component * 4;
                vu_data[at..at + 4].copy_from_slice(&word.to_le_bytes());
            }
        }
        // upstream: :800
        fields.store_pipeline[index] = PendingStore::default();
    }

    fields.nr[1] = mm;
    next = next.min(mm);
    } else {
        next = next.min(fields.nr[1]);
    }
    if cycle >= fields.nr[2] {
    let mut mm = u64::MAX;
    // upstream: :803-816 — VF
    for index in 0..fields.vf_write_pipeline.len() {
        if !fields.vf_write_pipeline[index].valid {
            continue;
        }
        if fields.vf_write_pipeline[index].ready_cycle > cycle {
            mm = mm.min(fields.vf_write_pipeline[index].ready_cycle);
            continue;
        }
        let write = fields.vf_write_pipeline[index];
        for component in 0..4u32 {
            if (write.lane_mask & lane_for_component(component)) != 0
                && fields.vf_latest_write[write.reg as usize][component as usize] == write.sequence
            {
                state.vf[write.reg as usize][component as usize] = write.value[component as usize];
            }
        }
        fields.vf_write_pipeline[index] = PendingVfWrite::default();
    }

    fields.nr[2] = mm;
    next = next.min(mm);
    } else {
        next = next.min(fields.nr[2]);
    }
    if cycle >= fields.nr[3] {
    let mut mm = u64::MAX;
    // upstream: :818-825 — VI (truncated to 16 bits: `static_cast<int16_t>`)
    for index in 0..fields.vi_write_pipeline.len() {
        if !fields.vi_write_pipeline[index].valid {
            continue;
        }
        if fields.vi_write_pipeline[index].ready_cycle > cycle {
            mm = mm.min(fields.vi_write_pipeline[index].ready_cycle);
            continue;
        }
        let write = fields.vi_write_pipeline[index];
        if fields.vi_latest_write[write.reg as usize] == write.sequence {
            state.vi[write.reg as usize] = write.value as i16 as i32;
        }
        fields.vi_write_pipeline[index] = PendingViWrite::default();
    }

    fields.nr[3] = mm;
    next = next.min(mm);
    } else {
        next = next.min(fields.nr[3]);
    }
    if cycle >= fields.nr[4] {
    let mut mm = u64::MAX;
    // upstream: :827-840 — ACC
    for index in 0..fields.acc_write_pipeline.len() {
        if !fields.acc_write_pipeline[index].valid {
            continue;
        }
        if fields.acc_write_pipeline[index].ready_cycle > cycle {
            mm = mm.min(fields.acc_write_pipeline[index].ready_cycle);
            continue;
        }
        let write = fields.acc_write_pipeline[index];
        for component in 0..4u32 {
            if (write.lane_mask & lane_for_component(component)) != 0
                && fields.acc_latest_write[component as usize] == write.sequence
            {
                state.acc[component as usize] = write.value[component as usize];
            }
        }
        fields.acc_write_pipeline[index] = PendingAccWrite::default();
    }
    fields.nr[4] = mm;
    next = next.min(mm);
    } else {
        next = next.min(fields.nr[4]);
    }
    fields.next_ready = next;
}

// ---------------------------------------------------------------------------
// XGKICK (PATH1)
// ---------------------------------------------------------------------------

/// Resets the XGKICK pipeline WITHOUT reallocating its 64 KiB buffer
/// (`Default` allocated and filled 64 KiB at each XGKICK and at each
/// VU1 launch). The residual contents are never read: `progress_xgkick`
/// writes each quadword before reading it, and `finish_xgkick` only sends
/// `[..total_bytes]`, already entirely copied during the session.
pub fn xgkick_reset(x: &mut crate::vu1p::model::XgkickPipeline) {
    let packet = std::mem::take(&mut x.packet);
    *x = crate::vu1p::model::XgkickPipeline {
        packet,
        source_address: 0,
        total_bytes: 0,
        copied_bytes: 0,
        current_tag_end: 0,
        cycle_credit: 0,
        issue_cycle: 0,
        active: false,
        current_tag_eop: false,
    };
}

/// upstream: ps2_vu1_core.cpp:929 — `startXgkick` (called by execLower, :667).
///
/// The VU0 has no PATH1 and a data buffer that is too short cannot supply a
/// quadword: in both cases upstream does nothing.
pub fn start_xgkick(
    state: &Vu1State,
    fields: &mut Vu1InterpreterFields,
    vu_data: &[u8],
    qword_address: u32,
) {
    let _ = state;
    super::exec::kickdbg::bump(&super::exec::kickdbg::START_CALLS);
    if fields.unit != Unit::Vu1 || vu_data.len() < 16 {
        return;
    }
    super::exec::kickdbg::bump(&super::exec::kickdbg::START_ACTIVE);
    let source_address = qword_address.wrapping_mul(16) % vu_data.len() as u32;
    xgkick_reset(&mut fields.xgkick);
    fields.xgkick.active = true;
    fields.xgkick.source_address = source_address;
    fields.xgkick.cycle_credit = 1; // XGKICK's issue cycle counts toward PATH1.
    fields.xgkick.issue_cycle = fields.cycle;
}

/// upstream: ps2_vu1_core.cpp:843 — `progressXgkick`.
///
/// One quadword every two cycles (1 cycle per XGKICK already consumed at
/// issue: `startXgkick` sets `cycleCredit = 1`). The destination is the
/// internal buffer, then `finishXgkick` sends the complete packet.
pub fn progress_xgkick<H: Vu1Host>(
    fields: &mut Vu1InterpreterFields,
    state: &Vu1State,
    vu_data: &[u8],
    host: &mut H,
) {
    // upstream: :845-846
    if !fields.xgkick.active || vu_data.is_empty() {
        return;
    }
    super::exec::kickdbg::bump(&super::exec::kickdbg::PROGRESS_TICKS);
    // upstream: ps2_vu1.h:182 — `XgkickPipeline::kBufferSize`
    let buffer_size = fields.xgkick.packet.len() as u64;
    let data_size = vu_data.len() as u32;

    // upstream: :848
    fields.xgkick.cycle_credit += 1;

    // upstream: :849
    while fields.xgkick.active && fields.xgkick.cycle_credit >= 2 {
        fields.xgkick.cycle_credit -= 2;

        // upstream: :852-857
        if fields.xgkick.copied_bytes as u64 > buffer_size - 16 {
            report_reserved_instruction(fields, state, false, 0xFFFF_FFFB);
            fields.xgkick.active = false;
            return;
        }

        // upstream: :859-865 — copy of the quadword from VU memory (looping)
        let qword_offset = fields.xgkick.copied_bytes;
        let source_address = fields.xgkick.source_address;
        for i in 0..16u32 {
            let source = (source_address + qword_offset + i) % data_size;
            fields.xgkick.packet[(qword_offset + i) as usize] = vu_data[source as usize];
        }
        fields.xgkick.copied_bytes = qword_offset + 16;

        // upstream: :867-901 — decoding of the GIFtag if none is in progress
        if fields.xgkick.current_tag_end == 0 {
            let at = qword_offset as usize;
            let mut lo = [0u8; 8];
            lo.copy_from_slice(&fields.xgkick.packet[at..at + 8]);
            let tag_lo = u64::from_le_bytes(lo);
            let nloop = (tag_lo & 0x7FFF) as u32;
            let format = ((tag_lo >> 58) & 0x3) as u32;
            let mut nreg = ((tag_lo >> 60) & 0xF) as u32;
            if nreg == 0 {
                nreg = 16;
            }

            // upstream: :877-889
            let mut tag_bytes: u64 = 16;
            if format == 0 {
                tag_bytes += nloop as u64 * nreg as u64 * 16;
            } else if format == 1 {
                tag_bytes += ((nloop as u64 * nreg as u64 + 1) & !1u64) * 8;
            } else if format == 2 || format == 3 {
                // upstream: :882 — FLG=3 behaves exactly like IMAGE.
                tag_bytes += nloop as u64 * 16;
            } else {
                report_reserved_instruction(fields, state, false, 0xFFFF_FFF8);
                fields.xgkick.active = false;
                return;
            }

            // upstream: :891-896
            if tag_bytes > buffer_size - qword_offset as u64 {
                report_reserved_instruction(fields, state, false, 0xFFFF_FFFB);
                fields.xgkick.active = false;
                return;
            }
            // upstream: :897-900
            fields.xgkick.current_tag_end = qword_offset + tag_bytes as u32;
            fields.xgkick.current_tag_eop = ((tag_lo >> 15) & 1) != 0;
            if fields.xgkick.current_tag_eop {
                fields.xgkick.total_bytes = fields.xgkick.current_tag_end;
            }
        }

        // upstream: :903-913
        if fields.xgkick.copied_bytes >= fields.xgkick.current_tag_end {
            if fields.xgkick.current_tag_eop {
                finish_xgkick(fields, host);
            } else {
                // upstream: :909 — the next quadword is another GIFtag.
                fields.xgkick.current_tag_end = 0;
                fields.xgkick.current_tag_eop = false;
            }
        }
    }
}

/// upstream: ps2_vu1_core.cpp:917 — `finishXgkick`.
///
/// Upstream chooses `m_activeMemory->submitGifPacket(...)` otherwise
/// `m_activeGs->processGIFPacket(...)`; here a single path, `submit_gif_path1`
/// (cf. contract, upstream :922).
pub fn finish_xgkick<H: Vu1Host>(fields: &mut Vu1InterpreterFields, host: &mut H) {
    // upstream: :919-920
    if !fields.xgkick.active {
        return;
    }

    // upstream: :922-926
    super::exec::kickdbg::bump(&super::exec::kickdbg::FINISH);
    let total = fields.xgkick.total_bytes as usize;
    host.submit_gif_path1(&fields.xgkick.packet[..total.min(fields.xgkick.packet.len())]);
    fields.xgkick.active = false;
}

// ---------------------------------------------------------------------------
// Clock
// ---------------------------------------------------------------------------

/// upstream: ps2_vu1_core.cpp:942 — `advanceOneCycle`.
pub fn advance_one_cycle<H: Vu1Host>(
    fields: &mut Vu1InterpreterFields,
    state: &mut Vu1State,
    vu_data: &mut [u8],
    host: &mut H,
) {
    // upstream: :944-945
    fields.cycle += 1;
    state.cycles = fields.cycle;
    // upstream: :946-948 — LSU commits become visible at the cycle boundary,
    // before PATH1 consumes its next quadword.
    commit_ready_pipelines(fields, state, vu_data);
    // upstream: :949
    progress_xgkick(fields, state, vu_data, host);
}

/// Advances by at least one cycle, without going past `limit`.
///
/// A cycle with no active XGKICK and no deadline (before `next_ready`) changes
/// nothing: `commit` only processes the entries whose deadline has been reached, and
/// `progress_xgkick` is inactive. We therefore jump to the next deadline (or to
/// `limit`): same final state, same commits at the same cycles. With XGKICK
/// active, step by step as before.
fn advance_step<H: Vu1Host>(
    fields: &mut Vu1InterpreterFields,
    state: &mut Vu1State,
    vu_data: &mut [u8],
    host: &mut H,
    limit: u64,
) {
    let target = fields.next_ready.min(limit);
    if fields.xgkick.active || target <= fields.cycle + 1 || target == u64::MAX {
        advance_one_cycle(fields, state, vu_data, host);
        return;
    }
    fields.cycle = target;
    state.cycles = target;
    commit_ready_pipelines(fields, state, vu_data);
}

/// upstream: ps2_vu1_core.cpp:952 — `advanceTo`.
pub fn advance_to<H: Vu1Host>(
    fields: &mut Vu1InterpreterFields,
    state: &mut Vu1State,
    vu_data: &mut [u8],
    host: &mut H,
    target_cycle: u64,
) {
    // upstream: :954-955
    while fields.cycle < target_cycle {
        advance_step(fields, state, vu_data, host, target_cycle);
    }
}

/// upstream: ps2_vu1_core.cpp:958 — `pipelinesPending`.
///
/// The order of the tests is that of the source: FDIV/XGKICK, EFU, flags, stores,
/// VF, VI, ACC.
pub fn pipelines_pending(fields: &Vu1InterpreterFields) -> bool {
    // upstream: :960-961
    if fields.fdiv.valid || fields.xgkick.active {
        return true;
    }
    // upstream: :962-964
    for entry in fields.efu.iter() {
        if entry.valid {
            return true;
        }
    }
    // upstream: :965-967
    for entry in fields.flag_pipeline.iter() {
        if entry.valid {
            return true;
        }
    }
    // upstream: :968-970
    for store in fields.store_pipeline.iter() {
        if store.valid {
            return true;
        }
    }
    // upstream: :971-973
    for write in fields.vf_write_pipeline.iter() {
        if write.valid {
            return true;
        }
    }
    // upstream: :974-976
    for write in fields.vi_write_pipeline.iter() {
        if write.valid {
            return true;
        }
    }
    // upstream: :977-979
    for write in fields.acc_write_pipeline.iter() {
        if write.valid {
            return true;
        }
    }
    false
}

/// upstream: ps2_vu1_core.cpp:983 — `flushPipelines`.
pub fn flush_pipelines<H: Vu1Host>(
    fields: &mut Vu1InterpreterFields,
    state: &mut Vu1State,
    vu_data: &mut [u8],
    host: &mut H,
) {
    // upstream: :985-986
    while pipelines_pending(fields) {
        advance_step(fields, state, vu_data, host, u64::MAX);
    }
}

// ---------------------------------------------------------------------------
// Read dependencies (scoreboard)
// ---------------------------------------------------------------------------

/// upstream: ps2_vu1_core.cpp:989 — `calculatePairReadyCycle`.
///
/// Minimal cycle at which the pair can be issued: max over the read dependencies
/// (VF per lane, VI, ACC) of both halves, plus the resource conflicts
/// (FDIV, EFU, waitQ/waitP, XGKICK).
pub fn calculate_pair_ready_cycle(
    fields: &Vu1InterpreterFields,
    decoded: &DecodedInstructionPair,
) -> u64 {
    // upstream: :991
    let mut ready = fields.cycle;

    // upstream: :992-994 — upstream order: upper then lower.
    let usages: [&InstructionUsage; 2] = [&decoded.upper_usage, &decoded.lower_usage];
    for usage in usages {
        // upstream: :999-1007
        for index in 0..usage.vf_read_count as usize {
            let access = usage.vf_read[index];
            for component in 0..4u32 {
                if (access.lanes & lane_for_component(component)) != 0 {
                    ready = ready.max(fields.vf_ready[access.reg as usize][component as usize]);
                }
            }
        }
        // upstream: :1008-1012
        let mut vi_bits = usage.vi_read & !1u16;
        while vi_bits != 0 {
            let reg = vi_bits.trailing_zeros() as usize;
            ready = ready.max(fields.vi_ready[reg]);
            vi_bits &= vi_bits - 1;
        }
        // upstream: :1013-1017
        for component in 0..4u32 {
            if (usage.acc_read & lane_for_component(component)) != 0 {
                ready = ready.max(fields.acc_ready[component as usize]);
            }
        }
    }

    // upstream: :1020-1021
    if decoded.lower_usage.pipeline == Pipeline::Fdiv && fields.fdiv.valid {
        ready = ready.max(fields.fdiv.ready_cycle);
    }
    // upstream: :1022-1023
    if decoded.lower_usage.pipeline == Pipeline::Efu {
        ready = ready.max(fields.efu_resource_ready);
    }
    // upstream: :1024-1025
    if decoded.lower_usage.wait_q && fields.fdiv.valid {
        ready = ready.max(fields.fdiv.ready_cycle);
    }
    // upstream: :1026-1031
    if decoded.lower_usage.wait_p {
        for entry in fields.efu.iter() {
            if entry.valid {
                ready = ready.max(entry.ready_cycle);
            }
        }
    }
    // upstream: :1032-1033
    if decoded.lower_usage.pipeline == Pipeline::Xgkick && fields.xgkick.active {
        ready = ready.max(fields.cycle + 1);
    }
    ready
}

/// upstream: ps2_vu1_core.cpp:1037 — `markPairWrites`.
///
/// Arms the scoreboard *before* issue: the latencies come from
/// `vf_latency`/`vi_latency`, by default `latency`.
pub fn mark_pair_writes(fields: &mut Vu1InterpreterFields, decoded: &DecodedInstructionPair) {
    let cycle = fields.cycle;

    // upstream: :1039-1051 — VF written by the low half
    let lower_write = decoded.lower_usage.vf_write;
    if lower_write.reg != 0 && decoded.suppressed_lower_vf != lower_write.reg {
        let latency = if decoded.lower_usage.vf_latency != 0 {
            decoded.lower_usage.vf_latency as u32
        } else {
            decoded.lower_usage.latency as u32
        };
        for component in 0..4u32 {
            if (lower_write.lanes & lane_for_component(component)) != 0 {
                fields.vf_ready[lower_write.reg as usize][component as usize] = cycle + latency as u64;
            }
        }
    }

    // upstream: :1053-1064 — VF written by the high half
    let upper_write = decoded.upper_usage.vf_write;
    if upper_write.reg != 0 {
        let latency = if decoded.upper_usage.vf_latency != 0 {
            decoded.upper_usage.vf_latency as u32
        } else {
            decoded.upper_usage.latency as u32
        };
        for component in 0..4u32 {
            if (upper_write.lanes & lane_for_component(component)) != 0 {
                fields.vf_ready[upper_write.reg as usize][component as usize] = cycle + latency as u64;
            }
        }
    }

    // upstream: :1066-1070 — VI
    for reg in 1..fields.vi_ready.len() {
        if (decoded.lower_usage.vi_write & (1u16 << reg)) != 0 {
            let latency = if decoded.lower_usage.vi_latency != 0 {
                decoded.lower_usage.vi_latency as u32
            } else {
                decoded.lower_usage.latency as u32
            };
            fields.vi_ready[reg] = cycle + latency as u64;
        }
    }
    // upstream: :1071-1075 — ACC: one-cycle forwarding
    for component in 0..4u32 {
        if (decoded.upper_usage.acc_write & lane_for_component(component)) != 0 {
            fields.acc_ready[component as usize] = cycle + K_ACC_FORWARD_LATENCY as u64;
        }
    }
}
