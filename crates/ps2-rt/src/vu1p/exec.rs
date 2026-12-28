//! VU1: execution loop, clock and stop of the microprogram.
//!
//! Origin: ran-j/PS2Recomp, commit e563698 (GPL-3.0)
//!   ps2xRuntime/src/lib/vu/ps2_vu1_core.cpp
//!       reset (:94-102), resetScheduler (:67-92), normalizeOperand (:109-124),
//!       normalizeResult (:126-152), microAddressMask (:154-157),
//!       readBranchVi (:159-169), recordViWriteForBranch (:171-178),
//!       reportReservedInstruction (:1575-1585),
//!       execute (:1587-1609), resume (:1611-1621), run (:1623-1838)
//!
//! Line-by-line translation. No heuristic is added: the order
//! fetch -> decode -> wait for the ready cycle -> upper -> lower -> queueing
//! -> delay slot -> E/D/T bits -> advance one cycle -> stop is that of
//! `run()`.
//!
//! The stages are delegated:
//!   `super::decode`   reading/decoding + pair cache,
//!   `super::pipeline` write queues, commit, clock, ready cycle,
//!   `super::upper`    FMAC stage,
//!   `super::lower`    integer/memory/branch/XGKICK stage.
//!
//! This module owns no state: `Vu1State` (architectural) and
//! `Vu1InterpreterFields` (scheduler/cache) are always passed explicitly,
//! with the code memory (`&[u8]`), the VU data memory (`&mut [u8]`) and
//! the host (`Vu1Host`: GIF PATH1, code generation).

use super::model::{
    Pipeline, Unit, Vu1Host, Vu1InterpreterFields, Vu1State, K_ACC_FORWARD_LATENCY,
};
use super::{decode, lower, pipeline, upper};

// ---------------------------------------------------------------------------
// Rounding mode: the VU computes by truncation (towards zero).
// upstream: ps2_vu1_core.cpp:1632-1633 and :1836-1837
// ---------------------------------------------------------------------------

/// `std::fegetround` / `std::fesetround(FE_TOWARDZERO)`: the libc is already linked
/// by `std`, so we declare the two symbols directly to avoid adding a dependency.
/// The constant `FE_TOWARDZERO` is 0xC00 on Linux libc (glibc and musl), the only
/// target platform of this runtime.
#[cfg(target_os = "linux")]
pub(crate) mod rounding {
    const FE_TOWARDZERO: i32 = 0x0C00;

    extern "C" {
        fn fegetround() -> i32;
        fn fesetround(mode: i32) -> i32;
    }

    /// upstream: ps2_vu1_core.cpp:1632 — `std::fegetround()`.
    pub fn get() -> i32 {
        unsafe { fegetround() }
    }

    /// upstream: ps2_vu1_core.cpp:1633 — `std::fesetround(FE_TOWARDZERO) == 0`.
    pub fn set_toward_zero() -> bool {
        unsafe { fesetround(FE_TOWARDZERO) == 0 }
    }

    /// upstream: ps2_vu1_core.cpp:1836-1837 — restoration if it succeeded.
    pub fn restore(mode: i32) {
        if mode != -1 {
            unsafe {
                fesetround(mode);
            }
        }
    }
}

/// Windows: there is no `fesetround` in the CRT linked by rustc
/// (msvcrt/ucrt depending on the target). We act directly on the MXCSR register,
/// which holds the rounding mode of all the scalar floating-point computations of
/// rustc on x86-64 (no dependency, no C function call):
///   bits 13-14: 00 = nearest, 01 = towards -inf, 10 = towards +inf, 11 = towards zero.
/// We keep the `FE_*` encoding of the Linux libc in `get()` so that the caller
/// compares and restores in the same way on both platforms.
#[cfg(target_os = "windows")]
pub(crate) mod rounding {
    use core::arch::asm;

    const FE_TOWARDZERO: i32 = 0x0C00;

    #[inline]
    fn read_mxcsr() -> u32 {
        let mut v: u32 = 0;
        unsafe {
            asm!("stmxcsr [{0}]", in(reg) &mut v as *mut u32, options(nostack, preserves_flags))
        };
        v
    }

    #[inline]
    fn write_mxcsr(v: u32) {
        unsafe { asm!("ldmxcsr [{0}]", in(reg) &v as *const u32, options(nostack, preserves_flags)) };
    }

    /// upstream: ps2_vu1_core.cpp:1632 — `std::fegetround()`.
    pub fn get() -> i32 {
        (((read_mxcsr() >> 13) & 3) as i32) << 10
    }

    /// upstream: ps2_vu1_core.cpp:1633 — `std::fesetround(FE_TOWARDZERO) == 0`.
    pub fn set_toward_zero() -> bool {
        let v = read_mxcsr();
        write_mxcsr((v & !0x6000) | ((FE_TOWARDZERO >> 10) as u32) << 13);
        true
    }

    /// upstream: ps2_vu1_core.cpp:1836-1837 — restoration if it succeeded.
    pub fn restore(mode: i32) {
        if mode != -1 {
            let cur = read_mxcsr();
            write_mxcsr((cur & !0x6000) | (((mode >> 10) as u32) & 3) << 13);
        }
    }
}

#[cfg(not(any(target_os = "linux", target_os = "windows")))]
pub(crate) mod rounding {
    pub fn get() -> i32 {
        -1
    }
    pub fn set_toward_zero() -> bool {
        false
    }
    pub fn restore(_mode: i32) {}
}

// ---------------------------------------------------------------------------
// Arithmetic helpers (core.cpp, outside the loop)
// ---------------------------------------------------------------------------

/// upstream: ps2_vu1_core.cpp:109-124 — `normalizeOperand`.
///
/// Denormals brought back to signed zero, NaN/Inf brought back to +/- FLT_MAX (0x7F7FFFFF).
/// Used by `broadcast` (upper) and by the immediate of the I bit.
pub fn normalize_operand(value: f32) -> f32 {
    let mut bits = value.to_bits();
    let exponent = (bits >> 23) & 0xFF;
    if exponent == 0 {
        bits &= 0x8000_0000;
    } else if exponent == 0xFF {
        bits = (bits & 0x8000_0000) | 0x7F7F_FFFF;
    }
    f32::from_bits(bits)
}

/// upstream: ps2_vu1_core.cpp:126-152 — `normalizeResult`.
///
/// Returns `(value, laneFlags)` in place of the C++ output parameter.
/// laneFlags: 0x1 = zero, 0x2 = sign, 0x4 = denormal (with 0x1),
/// 0x8 = NaN/Inf (with saturation to FLT_MAX).
pub fn normalize_result(value: f32) -> (f32, u32) {
    let mut bits = value.to_bits();
    let sign = bits & 0x8000_0000;
    let magnitude = bits & 0x7FFF_FFFF;
    let exponent = (bits >> 23) & 0xFF;

    let mut lane_flags: u32 = if sign != 0 { 0x2 } else { 0 };
    if magnitude == 0 {
        lane_flags |= 0x1;
    } else if exponent == 0 {
        lane_flags |= 0x5;
        bits = sign;
    } else if exponent == 0xFF {
        lane_flags |= 0x8;
        bits = sign | 0x7F7F_FFFF;
    }

    (f32::from_bits(bits), lane_flags)
}

/// upstream: ps2_vu1_core.cpp:154-157 — `microAddressMask`.
///
/// VU1: 0x3FFF (16 KiB of micro-memory); VU0: 0x0FFF.
pub fn micro_address_mask(f: &Vu1InterpreterFields) -> u32 {
    if f.unit == Unit::Vu1 {
        0x3FFF
    } else {
        0x0FFF
    }
}

/// upstream: ps2_vu1_core.cpp:159-169 — `readBranchVi`.
///
/// A VI written by the previous instruction is not yet visible to the
/// branch: we serve the saved value.
pub fn read_branch_vi(st: &Vu1State, f: &Vu1InterpreterFields, reg: u8) -> i32 {
    if reg == 0 {
        return 0;
    }
    if f.vi_branch_backup_valid && f.vi_branch_backup_reg == reg {
        return f.vi_branch_backup_value;
    }
    st.vi[reg as usize]
}

/// upstream: ps2_vu1_core.cpp:171-178 — `recordViWriteForBranch`.
pub fn record_vi_write_for_branch(f: &mut Vu1InterpreterFields, reg: u8, old_value: i32) {
    if reg == 0 {
        return;
    }
    f.vi_branch_backup_value = old_value;
    f.vi_branch_backup_reg = reg;
    f.vi_branch_backup_valid = true;
}

/// upstream: ps2_vu1_core.cpp:1575-1585 — `reportReservedInstruction`.
///
/// Upstream logs via `RUNTIME_ERROR` then sets `m_stopRequested`; the
/// `model.rs` contract provides no log, so we keep the same text on
/// stderr and the same effect (stop at the end of the loop turn).
pub fn report_reserved_instruction(
    st: &Vu1State,
    f: &mut Vu1InterpreterFields,
    upper: bool,
    instruction: u32,
) {
    eprintln!(
        "[VU{} reserved {}] cycle={} pc=0x{:x} instruction=0x{:x}",
        if f.unit == Unit::Vu1 { "1" } else { "0" },
        if upper { "upper" } else { "lower" },
        f.cycle,
        st.pc,
        instruction
    );
    f.stop_requested = true;
    kickdbg::bump(&kickdbg::RESERVED);
}

// ---------------------------------------------------------------------------
// Initialisation
// ---------------------------------------------------------------------------

/// upstream: ps2_vu1_core.cpp:67-92 — `resetScheduler`.
///
/// Empties all the queues and the scheduler clock. Does NOT touch the decode
/// cache (upstream does not invalidate it here either).
pub fn reset_scheduler(st: &mut Vu1State, f: &mut Vu1InterpreterFields) {
    f.flag_pipeline = Default::default();
    f.fdiv = Default::default();
    f.efu = Default::default();
    f.store_pipeline = Default::default();
    f.vf_write_pipeline = Default::default();
    f.vi_write_pipeline = Default::default();
    f.acc_write_pipeline = Default::default();
    pipeline::xgkick_reset(&mut f.xgkick);
    f.next_ready = u64::MAX;
    f.vf_ready = [[0u64; 4]; 32];
    f.vi_ready = [0u64; 16];
    f.acc_ready = [0u64; 4];
    f.vf_latest_write = [[0u64; 4]; 32];
    f.vi_latest_write = [0u64; 16];
    f.acc_latest_write = [0u64; 4];
    f.next_write_sequence = 0;
    f.efu_resource_ready = 0;
    f.working_clip = st.clip;
    f.vi_branch_backup_value = 0;
    f.vi_branch_backup_reg = 0;
    f.vi_branch_backup_valid = false;
    f.stop_requested = false;
    f.pending_halt_d = false;
    f.pending_halt_t = false;
}

/// upstream: ps2_vu1_core.cpp:94-102 — `reset`.
///
/// `std::memset(&m_state, 0, sizeof(m_state))`: everything is set back to zero,
/// including `dbit_enabled` / `tbit_enabled` (upstream does not re-enable them here).
pub fn reset(st: &mut Vu1State, f: &mut Vu1InterpreterFields) {
    *st = Vu1State {
        vf: [[0.0; 4]; 32],
        vi: [0; 16],
        acc: [0.0; 4],
        q: 0.0,
        p: 0.0,
        i: 0.0,
        r: 0,
        pc: 0,
        mac: 0,
        clip: 0,
        status: 0,
        cycles: 0,
        ebit: false,
        halt_after_delay_slot: false,
        dbit_enabled: false,
        tbit_enabled: false,
        stopped_by_d: false,
        stopped_by_t: false,
        top: 0,
        itop: 0,
        branch_pending: false,
        branch_target: 0,
        branch_delay: 0,
    };
    // upstream: ps2_vu1_core.cpp:97-99
    st.vf[0][3] = 1.0;
    st.q = 1.0;
    st.r = 0x3F80_0000;
    f.cycle = 0;
    reset_scheduler(st, f);
}

// ---------------------------------------------------------------------------
// API : execute / resume / run
// ---------------------------------------------------------------------------

/// upstream: ps2_vu1_core.cpp:1587-1609 — `execute`.
///
/// `top` / `itop` come from the VIF; `max_cycles` is the budget of the turn.
pub fn execute<H: Vu1Host>(
    st: &mut Vu1State,
    f: &mut Vu1InterpreterFields,
    code: &[u8],
    data: &mut [u8],
    host: &mut H,
    start_pc: u32,
    top: u32,
    itop: u32,
    max_cycles: u32,
) {
    // The served unit is VU1: we state it here rather than rely on the
    // `Default` of `Vu1InterpreterFields`. On VU0, `decode` marks XGKICK
    // and the EFUs as reserved and `start_xgkick` exits immediately: VU1 then
    // no longer emits ANY PATH1 packet (xgkick=0) while letting the game
    // run, which is exactly the symptom observed.
    f.unit = Unit::Vu1;
    reset_scheduler(st, f);
    st.pc = start_pc & micro_address_mask(f);
    st.ebit = false;
    st.halt_after_delay_slot = false;
    st.stopped_by_d = false;
    st.stopped_by_t = false;
    st.top = top;
    st.itop = itop;
    st.branch_pending = false;
    st.branch_target = 0;
    st.branch_delay = 0;
    st.vf[0] = [0.0, 0.0, 0.0, 1.0];
    corpus::emit(0, 0, st.pc, st, f, data, code);
    run(st, f, code, data, host, max_cycles);
    corpus::emit(1, 0, start_pc, st, f, data, code);
}

/// upstream: ps2_vu1_core.cpp:1611-1621 — `resume`.
///
/// Restarts from the current `pc`, without reinitialising the scheduler or the cache; only
/// TOP/ITOP and the D/T stop flags are refreshed.
pub fn resume<H: Vu1Host>(
    st: &mut Vu1State,
    f: &mut Vu1InterpreterFields,
    code: &[u8],
    data: &mut [u8],
    host: &mut H,
    top: u32,
    itop: u32,
    max_cycles: u32,
) {
    f.unit = Unit::Vu1;
    st.top = top;
    st.itop = itop;
    st.stopped_by_d = false;
    st.stopped_by_t = false;
    corpus::emit(0, 1, st.pc, st, f, data, code);
    run(st, f, code, data, host, max_cycles);
    corpus::emit(1, 1, st.pc, st, f, data, code);
}

// ---------------------------------------------------------------------------
// Temporary diagnostic FFX_VU1_KICKDBG: where has the XGKICK got to?
// ---------------------------------------------------------------------------

pub mod kickdbg {
    use std::sync::atomic::AtomicU64;

    pub static INSTR: AtomicU64 = AtomicU64::new(0);
    pub static LOWER_CALLS: AtomicU64 = AtomicU64::new(0);
    pub static OP40: AtomicU64 = AtomicU64::new(0);
    pub static FUNCT2_6C: AtomicU64 = AtomicU64::new(0);
    pub static START_CALLS: AtomicU64 = AtomicU64::new(0);
    pub static START_ACTIVE: AtomicU64 = AtomicU64::new(0);
    pub static FINISH: AtomicU64 = AtomicU64::new(0);
    pub static PROGRESS_TICKS: AtomicU64 = AtomicU64::new(0);
    pub static RESERVED: AtomicU64 = AtomicU64::new(0);
    pub static BUDGET_HITS: AtomicU64 = AtomicU64::new(0);
    pub static RUNS: AtomicU64 = AtomicU64::new(0);
    pub static LOADED: AtomicU64 = AtomicU64::new(0);
    /// Histogram of the high opcodes (instr >> 25) and of the Dobie "special2".
    pub static OP_HI: [AtomicU64; 128] = [const { AtomicU64::new(0) }; 128];
    pub static FUNCT2: [AtomicU64; 128] = [const { AtomicU64::new(0) }; 128];
    /// Histogram of the pcs (unit of 8 bytes), 16 KiB of micro-memory.
    pub static PC: [AtomicU64; 2048] = [const { AtomicU64::new(0) }; 2048];

    pub fn enabled() -> bool {
        static ON: std::sync::LazyLock<bool> =
            std::sync::LazyLock::new(|| std::env::var_os("FFX_VU1_KICKDBG").is_some());
        *ON
    }

    pub fn bump(c: &AtomicU64) {
        if enabled() {
            c.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }
    }

    pub fn note_op_hi(op: u32) {
        if enabled() {
            OP_HI[(op & 0x7f) as usize].fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }
    }

    pub fn note_funct2(f: u32) {
        if enabled() {
            FUNCT2[(f & 0x7f) as usize].fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }
    }

    pub fn note_pc(pc: u32) {
        if enabled() {
            let i = ((pc >> 3) as usize) & 2047;
            PC[i].fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }
    }

    fn get(c: &AtomicU64) -> u64 {
        c.load(std::sync::atomic::Ordering::Relaxed)
    }

    pub fn report(entry_pc: u32, cycles: u64, ended: bool) {
        if !enabled() {
            return;
        }
        let n = get(&RUNS);
        if n % 500 != 0 {
            return;
        }
        eprintln!(
            "VU1-KICKDBG run={n} entry=0x{entry_pc:04x} cycles={cycles} ended={ended} \
             instr={} lower={} op40={} funct2_6c={} start={} active={} finish={} \
             prog_ticks={} reserved={} budget={}",
            get(&INSTR),
            get(&LOWER_CALLS),
            get(&OP40),
            get(&FUNCT2_6C),
            get(&START_CALLS),
            get(&START_ACTIVE),
            get(&FINISH),
            get(&PROGRESS_TICKS),
            get(&RESERVED),
            get(&BUDGET_HITS)
        );
        let mut top: Vec<(u64, usize)> =
            (0..128).map(|i| (get(&OP_HI[i]), i)).filter(|(n, _)| *n > 0).collect();
        top.sort_unstable_by(|a, b| b.0.cmp(&a.0));
        top.truncate(12);
        if !top.is_empty() {
            eprintln!("VU1-KICKDBG op_hi: {:?}", top);
        }
        let mut topf: Vec<(u64, usize)> =
            (0..128).map(|i| (get(&FUNCT2[i]), i)).filter(|(n, _)| *n > 0).collect();
        topf.sort_unstable_by(|a, b| b.0.cmp(&a.0));
        topf.truncate(16);
        if !topf.is_empty() {
            eprintln!("VU1-KICKDBG funct2: {:?}", topf);
        }
        let mut topp: Vec<(u64, usize)> =
            (0..2048).map(|i| (get(&PC[i]), i)).filter(|(n, _)| *n > 0).collect();
        topp.sort_unstable_by(|a, b| b.0.cmp(&a.0));
        topp.truncate(12);
        if !topp.is_empty() {
            let pretty: Vec<(u64, String)> = topp
                .iter()
                .map(|(n, i)| (*n, format!("0x{:04x}", *i << 3)))
                .collect();
            eprintln!("VU1-KICKDBG top_pc: {pretty:?}");
        }
    }
}

/// upstream: ps2_vu1_core.cpp:1623-1838 — `run`.
///
/// Order of one turn, identical to upstream:
///   1. `commitReadyPipelines()` (before any read, :1638)
///   2. code bound (`pc + 8 > codeSize`, :1639)
///   3. pair decoding (:1642) and rejection of reserved opcodes (:1643-1647)
///   4. wait for the ready cycle, advancing the clock (:1649-1661)
///   5. VI written by the low half + old value (:1663-1673)
///   6. snapshot of the VF/ACC about to be written (:1675-1691)
///   7. upper then lower execution, with I-bit and VF shadow register
///      (:1693-1723)
///   8. clear the VI save for branching (:1725)
///   9. queue the VF/ACC/VI writes, latency `vfLatency|latency`
///      (:1727-1764)
///  10. mark availability (:1766), then save VI for the next branch if
///      `delaysNextBranchRead` (:1767-1768)
///  11. vf0 / vi0 wired (:1770-1774)
///  12. pc+8 (wraps to 0 at the end of micro-memory, :1776-1779)
///  13. branch delay slot (:1781-1792)
///  14. E/D/T bits and stop decision (:1794-1820)
///  15. `advanceOneCycle()` then exit if the program has finished (:1822-1824)
fn run<H: Vu1Host>(
    st: &mut Vu1State,
    f: &mut Vu1InterpreterFields,
    code: &[u8],
    data: &mut [u8],
    host: &mut H,
    max_cycles: u32,
) {
    // Diagnostic FFX_VU1_LOOPWATCH=1: counts the passes at 0x3a8 in THIS turn
    // (the old interpreter printed the same measure in VU-DESTRUCT).
    static LOOPWATCH: std::sync::LazyLock<bool> =
        std::sync::LazyLock::new(|| std::env::var_os("FFX_VU1_LOOPWATCH").is_some());
    let watch = *LOOPWATCH;
    let run_entry = st.pc;
    let mut loop3a8: u32 = 0;

    // upstream: ps2_vu1_core.cpp:1632-1633
    let previous_rounding_mode = rounding::get();
    let use_vu_rounding = rounding::set_toward_zero();

    // upstream: ps2_vu1_core.cpp:1634
    let budget_end = f.cycle + max_cycles as u64;
    let start_cycle = f.cycle;
    let mut program_ended = false;

    let dbg = kickdbg::enabled();
    let mut dbg_instr: u64 = 0;

    // upstream: ps2_vu1_core.cpp:1636
    while f.cycle < budget_end && !f.stop_requested {
        if dbg {
            dbg_instr += 1;
            kickdbg::note_pc(st.pc);
        }
        if watch && st.pc == 0x3a8 {
            loop3a8 += 1;
        }
        let mut samp = crate::prof::vu_begin();
        // upstream: ps2_vu1_core.cpp:1638
        pipeline::commit_ready_pipelines(f, st, data);
        crate::prof::vu_mark(&mut samp, 0);

        // upstream: ps2_vu1_core.cpp:1639-1640
        if st.pc + 8 > code.len() as u32 {
            break;
        }

        // upstream: ps2_vu1_core.cpp:1642
        let decoded = match decode::get_decoded_instruction_pair_for_pc(f, code, host, st.pc) {
            Some(decoded) => decoded,
            // The code bound above guarantees a readable pair; upstream
            // reads without checking, so we stop rather than decode empty space.
            None => break,
        };
        crate::prof::vu_mark(&mut samp, 1);

        // upstream: ps2_vu1_core.cpp:1643-1647 — the upstream `upper` boolean
        // is `decoded.upperUsage.reserved`, not "the faulty instruction".
        if decoded.upper_usage.reserved || decoded.lower_usage.reserved {
            let instruction = if decoded.upper_usage.reserved {
                decoded.upper
            } else {
                decoded.lower
            };
            report_reserved_instruction(st, f, decoded.upper_usage.reserved, instruction);
            break;
        }

        // upstream: ps2_vu1_core.cpp:1649-1661 — wait for the ready cycle, recomputing
        // after each jump (dependencies can still push
        // the deadline back).
        let mut ready_cycle = pipeline::calculate_pair_ready_cycle(f, &decoded);
        // A waiting pair gives the previous VI write time to become visible:
        // its branch then no longer reads the old value.
        if ready_cycle > f.cycle {
            f.vi_branch_backup_valid = false;
        }
        while ready_cycle > f.cycle {
            if ready_cycle >= budget_end {
                pipeline::advance_to(f, st, data, host, budget_end);
                break;
            }
            pipeline::advance_to(f, st, data, host, ready_cycle);
            ready_cycle = pipeline::calculate_pair_ready_cycle(f, &decoded);
        }
        if f.cycle >= budget_end {
            break;
        }
        crate::prof::vu_mark(&mut samp, 2);

        // upstream: ps2_vu1_core.cpp:1663-1673 — only one VI is tracked: the
        // first non-zero register marked by `viWrite`.
        let mut written_vi: u8 = 0;
        let mut old_vi: i32 = 0;
        for reg in 1..16u8 {
            if decoded.lower_usage.vi_write & (1u16 << reg) != 0 {
                written_vi = reg;
                old_vi = st.vi[reg as usize];
                break;
            }
        }

        // upstream: ps2_vu1_core.cpp:1675-1691 — snapshot of the destinations.
        let upper_write = decoded.upper_usage.vf_write;
        let lower_write = decoded.lower_usage.vf_write;
        let has_upper_write = upper_write.reg != 0;
        let has_lower_write =
            lower_write.reg != 0 && decoded.suppressed_lower_vf != lower_write.reg;
        let has_distinct_lower_write =
            has_lower_write && (!has_upper_write || lower_write.reg != upper_write.reg);

        let mut old_upper_vf = [0.0f32; 4];
        let mut old_lower_vf = [0.0f32; 4];
        let mut old_acc = [0.0f32; 4];
        if has_upper_write {
            old_upper_vf = st.vf[upper_write.reg as usize];
        }
        if has_distinct_lower_write {
            old_lower_vf = st.vf[lower_write.reg as usize];
        }
        if decoded.upper_usage.acc_write != 0 {
            old_acc = st.acc;
        }

        // upstream: ps2_vu1_core.cpp:1693-1723
        if decoded.i_bit {
            // I bit: the low half is a 32-bit immediate placed in I.
            upper::exec_upper(st, f, decoded.upper);
            let immediate = f32::from_bits(decoded.lower);
            st.i = normalize_operand(immediate);
        } else if decoded.upper_vf_shadow_reg != 0 {
            // Shadow: the lower stage must read the OLD value of the VF that
            // the upper stage has just written. We write it, return the old
            // content, execute the lower, then put back the upper result.
            let reg = decoded.upper_vf_shadow_reg as usize;
            let old_vf = st.vf[reg];
            upper::exec_upper(st, f, decoded.upper);
            let upper_vf = st.vf[reg];
            st.vf[reg] = old_vf;
            lower::exec_lower(st, f, data, host, decoded.lower, decoded.upper);
            st.vf[reg] = upper_vf;
        } else {
            upper::exec_upper(st, f, decoded.upper);
            lower::exec_lower(st, f, data, host, decoded.lower, decoded.upper);
        }

        crate::prof::vu_mark(&mut samp, 3);
        // upstream: ps2_vu1_core.cpp:1725 — cleared at EVERY instruction.
        f.vi_branch_backup_valid = false;

        // upstream: ps2_vu1_core.cpp:1727-1736 — the upper VF write: we take the
        // result back, restore the old value in the state, and it is the queue that
        // will make the new value visible at `ready_cycle`.
        if has_upper_write {
            let new_upper_vf = st.vf[upper_write.reg as usize];
            st.vf[upper_write.reg as usize] = old_upper_vf;
            let latency = if decoded.upper_usage.vf_latency != 0 {
                decoded.upper_usage.vf_latency as u32
            } else {
                decoded.upper_usage.latency as u32
            };
            pipeline::queue_vf_write(f, st, upper_write.reg, upper_write.lanes, new_upper_vf, latency);
        }

        // upstream: ps2_vu1_core.cpp:1737-1745
        if has_distinct_lower_write {
            let new_lower_vf = st.vf[lower_write.reg as usize];
            st.vf[lower_write.reg as usize] = old_lower_vf;
            let latency = if decoded.lower_usage.vf_latency != 0 {
                decoded.lower_usage.vf_latency as u32
            } else {
                decoded.lower_usage.latency as u32
            };
            pipeline::queue_vf_write(f, st, lower_write.reg, lower_write.lanes, new_lower_vf, latency);
        }

        // upstream: ps2_vu1_core.cpp:1746-1754 — ACC is passed to the next upper
        // instruction (1 cycle), its flags keep the FMAC latency.
        if decoded.upper_usage.acc_write != 0 {
            let new_acc = st.acc;
            st.acc = old_acc;
            pipeline::queue_acc_write(f, st, decoded.upper_usage.acc_write, new_acc, K_ACC_FORWARD_LATENCY);
        }

        // upstream: ps2_vu1_core.cpp:1755-1764
        if written_vi != 0 {
            let new_vi = st.vi[written_vi as usize];
            st.vi[written_vi as usize] = old_vi;
            let latency = if decoded.lower_usage.vi_latency != 0 {
                decoded.lower_usage.vi_latency as u32
            } else {
                decoded.lower_usage.latency as u32
            };
            pipeline::queue_vi_write(f, st, written_vi, new_vi, latency);
        }

        // upstream: ps2_vu1_core.cpp:1766-1768
        pipeline::mark_pair_writes(f, &decoded);
        if written_vi != 0 && decoded.lower_usage.delays_next_branch_read {
            record_vi_write_for_branch(f, written_vi, old_vi);
        }

        crate::prof::vu_mark(&mut samp, 4);
        // upstream: ps2_vu1_core.cpp:1770-1774 — vf0 and vi0 are wired.
        st.vf[0] = [0.0, 0.0, 0.0, 1.0];
        st.vi[0] = 0;

        // upstream: ps2_vu1_core.cpp:1776-1779 — advance, wrap at the end of
        // micro-memory.
        let mut next_pc = st.pc + 8;
        if next_pc >= code.len() as u32 {
            next_pc = 0;
        }
        st.pc = next_pc;

        // upstream: ps2_vu1_core.cpp:1781-1792 — branch delay slot: the target
        // is only taken one instruction after the branch.
        if st.branch_pending {
            if st.branch_delay == 0 {
                st.pc = st.branch_target & micro_address_mask(f);
                st.branch_pending = false;
            } else {
                st.branch_delay -= 1;
            }
        }

        // upstream: ps2_vu1_core.cpp:1794-1797
        let d_halt = decoded.d_bit && st.dbit_enabled;
        let t_halt = decoded.t_bit && st.tbit_enabled;
        let halt_bit = d_halt || t_halt;
        let halt_branch = halt_bit && decoded.lower_usage.pipeline == Pipeline::Branch;

        // upstream: ps2_vu1_core.cpp:1799-1820 — exact priority: armed delay
        // slot > E already seen > D/T stop (not branch) > E bit of
        // this instruction > deferred D/T stop (branch).
        if st.halt_after_delay_slot {
            st.stopped_by_d = f.pending_halt_d;
            st.stopped_by_t = f.pending_halt_t;
            program_ended = true;
        } else if st.ebit {
            program_ended = true;
        } else if halt_bit && !halt_branch {
            st.stopped_by_d = d_halt;
            st.stopped_by_t = t_halt;
            program_ended = true;
        } else if decoded.e_bit {
            st.ebit = true;
        } else if halt_branch {
            st.halt_after_delay_slot = true;
            f.pending_halt_d = d_halt;
            f.pending_halt_t = t_halt;
        }

        // upstream: ps2_vu1_core.cpp:1822-1824
        crate::prof::vu_mark(&mut samp, 5);
        pipeline::advance_one_cycle(f, st, data, host);
        crate::prof::vu_mark(&mut samp, 6);
        if program_ended {
            break;
        }
    }

    // upstream: ps2_vu1_core.cpp:1827-1834 — in-flight writes are purged
    // before handing back control, and the deferred stop flags are reset
    // (E and the delay slot, not stoppedByD/T).
    if program_ended {
        pipeline::flush_pipelines(f, st, data, host);
        st.ebit = false;
        st.halt_after_delay_slot = false;
        f.pending_halt_d = false;
        f.pending_halt_t = false;
    }

    if dbg {
        kickdbg::INSTR.fetch_add(dbg_instr, std::sync::atomic::Ordering::Relaxed);
        if f.cycle >= budget_end {
            kickdbg::BUDGET_HITS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }
        kickdbg::RUNS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        kickdbg::report(run_entry, f.cycle.saturating_sub(start_cycle), program_ended);
    }

    // upstream: ps2_vu1_core.cpp:1835
    st.cycles = f.cycle;

    if watch {
        use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
        static RUNS: AtomicU64 = AtomicU64::new(0);
        let n = RUNS.fetch_add(1, Relaxed);
        if loop3a8 >= 8 || n < 25 {
            eprintln!(
                "VU1-LOOP3A8 run={n} entry=0x{run_entry:04x} loops={loop3a8} cycles={}",
                f.cycle.saturating_sub(start_cycle)
            );
        }
    }

    // upstream: ps2_vu1_core.cpp:1836-1837
    if use_vu_rounding {
        rounding::restore(previous_rounding_mode);
    }
}

// ---------------------------------------------------------------------------
// Diagnostic probe FFX_VU1FRAME=<vbl>: log of each VU1 launch
// during the frame [vbl ; vbl+1[. Statics only, no saved field.
// ---------------------------------------------------------------------------

// ---------------------------------------------------------------------------
// AOT T9 corpus probe: FFX_VU1_CORPUS=<folder>,<max> writes the full state
// (VF/VI/ACC/Q/P/I/flags, 16KiB data memory, micro-memory, pc, cycle,
// XGKICK packets) at the ENTRY and EXIT of each launch. Binary format
// T9V1, see crates/vu1-aot/src/corpus.rs for the reader.
// ---------------------------------------------------------------------------

pub mod corpus {
    use super::super::model::{Vu1InterpreterFields, Vu1State};
    use std::io::Write;
    use std::sync::Mutex;
    static SINK: Mutex<Option<(std::fs::File, usize, usize)>> = Mutex::new(None);
    static PKTS: Mutex<Vec<Vec<u8>>> = Mutex::new(Vec::new());
    pub fn on() -> bool {
        static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        *ON.get_or_init(|| std::env::var_os("FFX_VU1_CORPUS").is_some())
    }
    pub fn packet(p: &[u8]) {
        if on() {
            PKTS.lock().unwrap().push(p.to_vec());
        }
    }

    /// Serialized pipeline residue (format T9V2): this is what was missing to
    /// replay an MSCNT launch, which CONTINUES a program and whose input
    /// scoreboard is therefore not empty. `base` = current cycle; the
    /// deadlines are written as gaps, like the FNV fingerprint of the vu1-aot crate.
    fn push_residue(o: &mut Vec<u8>, f: &Vu1InterpreterFields) {
        let base = f.cycle as i64;
        let rel = |c: u64| (c as i64) - base;
        let mut ents: Vec<(u8, u8, u8, u8, i64)> = Vec::new();
        // Same convention as `vu1_aot::residue_hash`: only the constraints
        // still in the future (gap > 0) are recorded.
        for (i, w) in f.vf_write_pipeline.iter().enumerate() {
            if w.valid && rel(w.ready_cycle) > 0 {
                ents.push((0, i as u8, w.reg, w.lane_mask, rel(w.ready_cycle)));
            }
        }
        for (i, w) in f.vi_write_pipeline.iter().enumerate() {
            if w.valid && rel(w.ready_cycle) > 0 {
                ents.push((1, i as u8, w.reg, 0, rel(w.ready_cycle)));
            }
        }
        for (i, w) in f.acc_write_pipeline.iter().enumerate() {
            if w.valid && rel(w.ready_cycle) > 0 {
                ents.push((2, i as u8, 0, w.lane_mask, rel(w.ready_cycle)));
            }
        }
        if f.fdiv.valid && rel(f.fdiv.ready_cycle) > 0 {
            ents.push((3, 0, 0, 0, rel(f.fdiv.ready_cycle)));
        }
        for (i, w) in f.efu.iter().enumerate() {
            if w.valid && rel(w.ready_cycle) > 0 {
                ents.push((4, i as u8, 0, 0, rel(w.ready_cycle)));
            }
        }
        o.extend_from_slice(&(ents.len() as u32).to_le_bytes());
        for (k, i, reg, lanes, r) in ents {
            o.extend_from_slice(&[k, i, reg, lanes]);
            o.extend_from_slice(&r.to_le_bytes());
        }
        // 0 = no resource occupied; otherwise the gap (always > 0).
        let er = if f.efu_resource_ready == 0 || rel(f.efu_resource_ready) <= 0 { 0 } else { rel(f.efu_resource_ready) };
        o.extend_from_slice(&er.to_le_bytes());
        o.push(f.xgkick.active as u8);
        o.extend_from_slice(&f.working_clip.to_le_bytes());
    }

    pub fn emit(kind: u8, launch: u8, pc_in: u32, st: &Vu1State, f: &Vu1InterpreterFields, data: &[u8], code: &[u8]) {
        if !on() {
            return;
        }
        let mut o: Vec<u8> = Vec::with_capacity(0x8400);
        o.extend_from_slice(b"T9V2");
        o.extend_from_slice(&[kind, launch]);
        for v in [pc_in, st.pc, st.top, st.itop, st.r, st.mac, st.clip, st.status] {
            o.extend_from_slice(&v.to_le_bytes());
        }
        o.extend_from_slice(&f.cycle.to_le_bytes());
        o.push(((st.ebit as u8) | ((st.halt_after_delay_slot as u8) << 1) | ((st.dbit_enabled as u8) << 2) | ((st.tbit_enabled as u8) << 3) | ((st.stopped_by_d as u8) << 4) | ((st.stopped_by_t as u8) << 5)) as u8);
        push_residue(&mut o, f);
        for v in st.vf.iter().flatten().chain(st.acc.iter()).chain([&st.q, &st.p, &st.i]) {
            o.extend_from_slice(&v.to_bits().to_le_bytes());
        }
        for v in st.vi {
            o.extend_from_slice(&v.to_le_bytes());
        }
        o.extend_from_slice(&(data.len() as u32).to_le_bytes());
        o.extend_from_slice(data);
        o.extend_from_slice(&(code.len() as u32).to_le_bytes());
        o.extend_from_slice(code);
        let mut pk = PKTS.lock().unwrap();
        o.extend_from_slice(&(pk.len() as u32).to_le_bytes());
        for p in pk.iter() {
            o.extend_from_slice(&(p.len() as u32).to_le_bytes());
            o.extend_from_slice(p);
        }
        pk.clear();
        o.extend_from_slice(b"END0");
        let mut g = SINK.lock().unwrap();
        if g.is_none() {
            let v = std::env::var("FFX_VU1_CORPUS").unwrap_or_default();
            let (d, n) = v.split_once(',').unwrap_or((v.as_str(), "1000000"));
            let file = std::fs::OpenOptions::new().create(true).write(true).append(true).open(format!("{}/corpus.bin", d.trim())).ok();
            *g = Some((file.unwrap_or_else(|| std::fs::File::create("/dev/null").unwrap()), 0, n.trim().parse().unwrap_or(1000000)));
        }
        if let Some((file, count, max)) = g.as_mut() {
            if *count < *max {
                let _ = file.write_all(&o);
                let _ = file.flush();
                *count += 1;
            }
        }
    }
}

pub mod frameprobe {
    use super::super::model::Vu1State;
    use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering::Relaxed};
    use std::sync::{Mutex, OnceLock};

    const MAX_LINES: usize = 600;

    /// FFX_VU1FRAME target (None if absent or invalid).
    static TARGET: OnceLock<Option<u64>> = OnceLock::new();
    static ARMED: AtomicBool = AtomicBool::new(false);
    static FRAME: AtomicU64 = AtomicU64::new(0);
    static SEQ: AtomicUsize = AtomicUsize::new(0);
    static LINES: AtomicUsize = AtomicUsize::new(0);
    static CUR: Mutex<Option<Launch>> = Mutex::new(None);
    static AGG: Mutex<Vec<Agg>> = Mutex::new(Vec::new());

    struct Launch {
        n: usize,
        kind: u8,
        pc_in: u32,
        top: u32,
        itop: u32,
        cyc0: u64,
        vf_in: [[f32; 4]; 4],
        mem_in: Vec<u8>,
        init: bool,
        pkts: Vec<String>,
        green: u64,
        nz: u64,
    }

    struct Agg {
        kind: u8,
        pc: u32,
        launches: u64,
        inits: u64,
        green: u64,
        nz: u64,
    }

    fn target() -> Option<u64> {
        *TARGET.get_or_init(|| std::env::var("FFX_VU1FRAME").ok().and_then(|v| v.trim().parse().ok()))
    }

    fn emit(s: String) {
        let n = LINES.fetch_add(1, Relaxed);
        if n < MAX_LINES {
            eprintln!("{s}");
        } else if n == MAX_LINES {
            eprintln!("VU1F-CAP {MAX_LINES} lines reached, output truncated");
        }
    }

    fn fv(v: [f32; 4]) -> String {
        format!("[{:?},{:?},{:?},{:?}]", v[0], v[1], v[2], v[3])
    }

    /// Called at each VBlank, after the increment of `vblank_frames`.
    pub fn on_vbl(vbl: u64) {
        let Some(t) = target() else { return };
        if vbl == t {
            AGG.lock().unwrap().clear();
            SEQ.store(0, Relaxed);
            FRAME.store(vbl, Relaxed);
            ARMED.store(true, Relaxed);
            eprintln!("VU1F-BEGIN vbl={vbl} (frame [{t};{}[)", t + 1);
        } else if vbl == t + 1 && ARMED.swap(false, Relaxed) {
            let agg = AGG.lock().unwrap();
            let (l, i, s, nz) = agg.iter().fold((0, 0, 0, 0), |a, x| {
                (a.0 + x.launches, a.1 + x.inits, a.2 + x.green, a.3 + x.nz)
            });
            eprintln!("VU1F-SUM vbl={t} launches={l} inits={i} vertices_xyzf2={s} vertices_non_zeros={nz}");
            for x in agg.iter() {
                let k = if x.kind == 0 { "MSCAL" } else { "MSCNT" };
                eprintln!(
                    "VU1F-SUM entry {k} pc_in=0x{:04x}: launches={} inits={} vertices={} nonzero={}",
                    x.pc, x.launches, x.inits, x.green, x.nz
                );
            }
            eprintln!("VU1F-END vbl={t}");
        }
    }

    /// Start of a launch (MSCAL kind=0, MSCNT kind=1): input state.
    pub fn enter(kind: u8, pc: u32, top: u32, itop: u32, st: &Vu1State, mem: &[u8]) {
        if !ARMED.load(Relaxed) {
            return;
        }
        let n = SEQ.fetch_add(1, Relaxed) + 1;
        let init = kind == 0 && pc == 0;
        // Init: qwords 0x08..0x17 (bytes 0x80..0x180) before execution.
        let mem_in = if init { mem.get(0x80..0x180).map(|s| s.to_vec()).unwrap_or_default() } else { Vec::new() };
        let vf_in = [st.vf[5], st.vf[6], st.vf[7], st.vf[8]];
        *CUR.lock().unwrap() = Some(Launch {
            n,
            kind,
            pc_in: pc,
            top,
            itop,
            cyc0: st.cycles,
            vf_in,
            mem_in,
            init,
            pkts: Vec::new(),
            green: 0,
            nz: 0,
        });
    }

    /// One PATH1 packet (XGKICK): GIF PACKED decoding, register 4 = XYZF2.
    pub fn packet(pkt: &[u8]) {
        super::corpus::packet(pkt);
        if !ARMED.load(Relaxed) {
            return;
        }
        let q: Vec<u128> = pkt
            .chunks_exact(16)
            .map(|c| u128::from_le_bytes(c.try_into().expect("16 bytes")))
            .collect();
        let (desc, green, nz) = decode(&q);
        if let Some(l) = CUR.lock().unwrap().as_mut() {
            l.pkts.push(desc);
            l.green += green;
            l.nz += nz;
        }
    }

    /// Walks ALL the GIF tags of the packet up to EOP (or the end of the packet).
    /// PACKED (FLG=0): one qword per register and per loop; reg 4 = XYZF2.
    /// REGLIST (FLG=1): two 64-bit registers per qword; IMAGE (FLG=2/3): skipped.
    fn decode(q: &[u128]) -> (String, u64, u64) {
        if q.is_empty() {
            return ("[empty]".to_string(), 0, 0);
        }
        let (mut green, mut nz) = (0u64, 0u64);
        let mut tags: Vec<String> = Vec::new();
        let mut pos = 0usize;
        while pos < q.len() && tags.len() < 64 {
            let tag = q[pos];
            pos += 1;
            let nloop = (tag & 0x7fff) as u64;
            let eop = (tag >> 15) & 1;
            let flg = (tag >> 58) & 3;
            let mut nreg = ((tag >> 60) & 0xf) as usize;
            if nreg == 0 {
                nreg = 16;
            }
            let regs: Vec<u8> = (0..nreg).map(|i| ((tag >> (64 + 4 * i)) & 0xf) as u8).collect();
            let regs_s: String = regs.iter().map(|r| format!("{r:x}")).collect();
            let (mut tv, mut tnz) = (0u64, 0u64);
            match flg {
                0 => {
                    'outer: for _ in 0..nloop {
                        for &r in &regs {
                            if pos >= q.len() {
                                break 'outer;
                            }
                            if r == 4 {
                                tv += 1;
                                let v = q[pos];
                                if (v & 0xffff) != 0 || ((v >> 32) & 0xffff) != 0 {
                                    tnz += 1;
                                }
                            }
                            pos += 1;
                        }
                    }
                }
                1 => {
                    // REGLIST: nloop*nreg 64-bit values, two per qword (without XYZF2 decoding).
                    let vals = nloop * nreg as u64;
                    pos = (pos + ((vals + 1) / 2) as usize).min(q.len());
                }
                _ => {
                    // IMAGE / output: nloop qwords of raw data.
                    pos = (pos + nloop as usize).min(q.len());
                }
            }
            tags.push(format!("<nloop={nloop} nreg={nreg} regs={regs_s} flg={flg} eop={eop} xyzf2={tv} nz={tnz}>"));
            green += tv;
            nz += tnz;
            if eop == 1 {
                break;
            }
        }
        let desc = format!("[q={} consumed={} tags={} {}]", q.len(), pos, tags.len(), tags.join(""));
        (desc, green, nz)
    }

    /// End of a launch: output state, then log line and aggregates.
    pub fn exit(st: &Vu1State) {
        if !ARMED.load(Relaxed) {
            return;
        }
        let Some(l) = CUR.lock().unwrap().take() else { return };
        let k = if l.kind == 0 { "MSCAL" } else { "MSCNT" };
        let cyc = st.cycles.wrapping_sub(l.cyc0);
        let fr = FRAME.load(Relaxed);
        let mut line = format!(
            "VU1F vbl={fr} #{} {k} pc_in=0x{:04x} pc_out=0x{:04x} top={} itop={} cyc={cyc} | vf5={} vf6={} vf7={} vf8={} | xgkick={}",
            l.n,
            l.pc_in,
            st.pc,
            l.top,
            l.itop,
            fv(l.vf_in[0]),
            fv(l.vf_in[1]),
            fv(l.vf_in[2]),
            fv(l.vf_in[3]),
            l.pkts.len()
        );
        for (i, p) in l.pkts.iter().enumerate() {
            line.push_str(&format!(" pkt{i}{p}"));
        }
        emit(line);
        if l.init {
            let mut s = format!("VU1F-INIT #{} vbl={fr} INPUT mem q08..q17:", l.n);
            if l.mem_in.len() == 0x100 {
                for q in 0..16usize {
                    let w: Vec<f32> = (0..4)
                        .map(|j| {
                            let o = q * 16 + j * 4;
                            f32::from_le_bytes(l.mem_in[o..o + 4].try_into().expect("4 bytes"))
                        })
                        .collect();
                    s.push_str(&format!(" q{:02x}=[{:?},{:?},{:?},{:?}]", 8 + q, w[0], w[1], w[2], w[3]));
                }
            } else {
                s.push_str(" absent");
            }
            s.push_str(&format!(
                " | OUTPUT vf5={} vf6={} vf7={} vf8={}",
                fv(st.vf[5]),
                fv(st.vf[6]),
                fv(st.vf[7]),
                fv(st.vf[8])
            ));
            // Init lines beyond the cap: all the frame's inits are logged.
            eprintln!("{s}");
        }
        let mut agg = AGG.lock().unwrap();
        let idx = match agg.iter().position(|a| a.kind == l.kind && a.pc == l.pc_in) {
            Some(i) => i,
            None => {
                agg.push(Agg { kind: l.kind, pc: l.pc_in, launches: 0, inits: 0, green: 0, nz: 0 });
                agg.len() - 1
            }
        };
        let a = &mut agg[idx];
        a.launches += 1;
        if l.init {
            a.inits += 1;
        }
        a.green += l.green;
        a.nz += l.nz;
    }
}
