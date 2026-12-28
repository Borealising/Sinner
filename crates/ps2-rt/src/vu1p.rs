//! VU1: module root.
//!
//! Origin: ran-j/PS2Recomp, commit e563698 (GPL-3.0)
//!   ps2xRuntime/include/runtime/ps2_vu1.h
//!   ps2xRuntime/src/lib/vu/ps2_vu1_core.cpp
//!
//! Two generations coexist here:
//!   - the historic `Vu1` interface (`core.rs`), used by the tests and by
//!     `lib.rs`: it exposes `execute`, `state`, `state_mut`, `reset`;
//!   - the full port from upstream (`model`, `decode`, `pipeline`,
//!     `upper`, `lower`, `exec`), of which `model::Vu1State` /
//!     `model::Vu1InterpreterFields` are the contract.
//!
//! `Vu1State` is no longer defined here: it is the one from `model.rs`, re-exported as is
//! so that `super::Vu1State` and `model::Vu1State` are the same type.
//! `Vu1` remains a facade: its architectural state is a `Vu1State` and its
//! scheduling state a `Vu1InterpreterFields`.

pub mod model;
pub mod decode;
pub mod pipeline;
pub mod upper;
pub mod lower;
pub mod exec;
/// T5a: coverage counters per VU1 launch (diagnostic, inert by default).
pub mod dl_stats;

/// Historic execution loop (`Vu1` facade).
pub mod core;

pub use model::{Vu1InterpreterFields, Vu1State};

/// Neutral host for the historic `Vu1::execute` API: the tests do not route
/// XGKICK to the GS. Code generation is carried by the facade: it
/// changes as soon as the microcode content changes, which invalidates the decode
/// cache of `decode` (behaviour of `ps2_vu1_core.cpp`, where MPG and the
/// direct micro-memory writes invalidate the decode).
pub struct NoopHost {
    generation: u64,
}

impl NoopHost {
    fn new(generation: u64) -> Self {
        NoopHost { generation }
    }
}

impl model::Vu1Host for NoopHost {
    fn submit_gif_path1(&mut self, _packet: &[u8]) {}
    fn code_generation(&self) -> u64 {
        self.generation
    }
}

/// Host that keeps the PATH1 packets instead of discarding them.
///
/// This is the observable version of `NoopHost`: `Vu1::execute` uses it to
/// fill `Vu1::gif_packets`, which the caller collects with
/// `Vu1::take_gif_packets`.
pub(crate) struct CaptureHost<'a> {
    generation: u64,
    packets: &'a mut Vec<Vec<u8>>,
}

impl<'a> CaptureHost<'a> {
    pub(crate) fn new(generation: u64, packets: &'a mut Vec<Vec<u8>>) -> Self {
        CaptureHost {
            generation,
            packets,
        }
    }
}

impl<'a> model::Vu1Host for CaptureHost<'a> {
    /// upstream: ps2_vu1_core.cpp:922 — the packet goes out on PATH1 as is; here we
    /// keep it byte for byte (GIF tags included).
    fn submit_gif_path1(&mut self, packet: &[u8]) {
        self.packets.push(packet.to_vec());
    }

    fn code_generation(&self) -> u64 {
        self.generation
    }
}

/// Host that routes PATH1 to a GS.
///
/// `submit_gif_path1` receives BYTES (contract of `Vu1Host`): the conversion
/// bytes -> `u128` quadwords (little endian, one quadword per 16 bytes) and
/// the sending to `Gs::feed(qwords, 1)` are done here, as `lib.rs` does for the
/// full port. Leftover bytes (packet not a multiple of 16) are
/// ignored: `finish_xgkick` only produces multiples of 16.
pub struct GsHost<'a> {
    pub gs: &'a mut crate::gs::Gs,
    /// Code generation seen by the interpreter. It must reflect that of
    /// `Vu1` so that the decode cache stays coherent: `Vu1::exec_with_gs`
    /// sets it; `GsHost::new` leaves it at 0, which forces a
    /// re-decode at each call (correct but slower).
    pub generation: u64,
}

impl<'a> GsHost<'a> {
    pub fn new(gs: &'a mut crate::gs::Gs) -> Self {
        GsHost { gs, generation: 0 }
    }

    pub fn with_generation(gs: &'a mut crate::gs::Gs, generation: u64) -> Self {
        GsHost { gs, generation }
    }

    /// Sends `packet` (GIF bytes) to the GS on PATH1.
    pub fn feed_path1(&mut self, packet: &[u8]) {
        let qwords: Vec<u128> = packet
            .chunks_exact(16)
            .map(|c| u128::from_le_bytes(c.try_into().expect("16 bytes")))
            .collect();
        if !qwords.is_empty() {
            self.gs.feed(&qwords, 1);
        }
    }

    /// Writes a GS register (A+D) through the GIF parser of path 1.
    ///
    /// `Gs::gs_write` is private; the A+D packet below takes the same path
    /// as the hardware (PACKED tag, NREG=1, register 0xE) and allows
    /// configuring BITBLTBUF/TRXPOS/TRXREG/TRXDIR without a new GS API.
    pub fn write_register(&mut self, addr: u8, data: u64) {
        let tag_lo: u64 = 1 // NLOOP = 1
            | (1 << 15) // EOP
            | (1 << 60); // NREG = 1 (FLG = 0, PACKED)
        let tag = (tag_lo as u128) | ((0x0Eu128) << 64); // A+D register
        let payload = (data as u128) | ((addr as u128) << 64);
        self.gs.feed(&[tag, payload], 1);
    }
}

impl<'a> model::Vu1Host for GsHost<'a> {
    fn submit_gif_path1(&mut self, packet: &[u8]) {
        self.feed_path1(packet);
    }

    fn code_generation(&self) -> u64 {
        self.generation
    }
}

/// Execution of a burst on the state of the facade, with an explicit host.
///
/// Free function so that the caller can borrow `st`, `interp`
/// and the packet destination separately (capture queue or `GsHost`).
fn run_ported<H: model::Vu1Host>(
    st: &mut Vu1State,
    interp: &mut Vu1InterpreterFields,
    interp_started: &mut bool,
    micro: &[u8],
    mem: &mut [u8],
    host: &mut H,
    entry: u32,
    max_steps: u64,
) -> u64 {
    let budget = max_steps.min(u32::MAX as u64) as u32;
    let start_cycle = st.cycles;
    let top = st.top;
    let itop = st.itop;
    if !*interp_started {
        *interp_started = true;
        exec::execute(st, interp, micro, mem, host, entry, top, itop, budget);
    } else {
        st.pc = entry & exec::micro_address_mask(interp);
        exec::resume(st, interp, micro, mem, host, top, itop, budget);
    }
    st.cycles - start_cycle
}

/// FNV-1a fingerprint of the microcode, to detect an MPG or a direct write
/// without keeping a copy of the 16 KiB.
fn code_fingerprint(code: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in code {
        hash ^= *byte as u64;
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

/// Neutral state, without going through `Default` (avoids recursion).
impl Vu1State {
    pub fn blank() -> Self {
        Vu1State {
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
        }
    }
}

impl Default for Vu1State {
    fn default() -> Self {
        let mut st = Vu1State::blank();
        // vf0 is wired to (0, 0, 0, 1.0) and vi0 to zero.
        st.vf[0] = [0.0, 0.0, 0.0, 1.0];
        st.vi[0] = 0;
        st
    }
}

/// VU1 interpreter (legacy interface).
#[derive(Clone, Debug, Default)]
pub struct Vu1 {
    st: Vu1State,
    /// State of the scheduler of the full port (queues, scoreboard, cache).
    interp: Vu1InterpreterFields,
    /// True from the first `execute`: the following calls resume at the current
    /// pc (`resume` upstream) instead of reinitialising.
    interp_started: bool,
    /// Fingerprint of the microcode seen at the last `execute`, and associated generation
    /// (decode cache invalidation when the code changes).
    code_fingerprint: u64,
    code_generation: u64,
    /// Overwritten value of the last VI written, for the next branch read.
    vi_branch_backup_valid: bool,
    vi_branch_backup_reg: u8,
    vi_branch_backup_value: i32,
    /// (register, old value) to store at the end of the instruction.
    ///
    /// upstream: ps2_vu1_core.cpp:1725 (clearing) precedes :1767 (re-recording).
    pending_vi_record: Option<(u8, i32)>,
    /// True if the current instruction wrote a VI (its save must survive
    /// until the next instruction).
    wrote_vi_this_instr: bool,
    /// GIF packets emitted by XGKICK on PATH1, in order of emission.
    /// Fed by `execute` (capture host), emptied by `take_gif_packets`.
    gif_packets: Vec<Vec<u8>>,
}

impl Vu1 {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn state(&self) -> &Vu1State {
        &self.st
    }

    pub fn state_mut(&mut self) -> &mut Vu1State {
        &mut self.st
    }

    /// Scheduling state of the port (queues, scoreboard, decode cache).
    pub fn interp(&self) -> &Vu1InterpreterFields {
        &self.interp
    }

    pub fn interp_mut(&mut self) -> &mut Vu1InterpreterFields {
        &mut self.interp
    }

    /// Retrieves (and empties) the GIF packets emitted by XGKICK on PATH1 since the
    /// last call. Each element is the complete packet, GIF tags included.
    pub fn take_gif_packets(&mut self) -> Vec<Vec<u8>> {
        std::mem::take(&mut self.gif_packets)
    }

    /// Number of captured packets waiting (without removing them).
    pub fn gif_packets_len(&self) -> usize {
        self.gif_packets.len()
    }

    /// Decode cache invalidation: a different fingerprint of the
    /// microcode = an MPG or a direct write, hence a new generation
    /// (upstream: `m_memoryGeneration`). Returns the up-to-date generation.
    fn refresh_code_generation(&mut self, micro: &[u8]) -> u64 {
        let fingerprint = code_fingerprint(micro);
        if fingerprint != self.code_fingerprint {
            self.code_fingerprint = fingerprint;
            self.code_generation = self.code_generation.wrapping_add(1);
        }
        self.code_generation
    }

    /// Executes with a host supplied by the caller (EE memory, GS, GIF...).
    ///
    /// The decode cache follows `host.code_generation()`: if the host does not follow
    /// `Vu1` (for example `GsHost::new`, generation fixed at 0), the decoding
    /// is redone for each packet but stays correct.
    pub fn exec_with_host<H: model::Vu1Host>(
        &mut self,
        host: &mut H,
        micro: &[u8],
        mem: &mut [u8],
        entry: u32,
        max_steps: u64,
    ) -> u64 {
        self.refresh_code_generation(micro);
        let st = &mut self.st;
        let interp = &mut self.interp;
        let started = &mut self.interp_started;
        run_ported(st, interp, started, micro, mem, host, entry, max_steps)
    }

    /// Executes, routing the XGKICK packets to `gs` (PATH1).
    ///
    /// The packets are not kept in `gif_packets`: they go directly
    /// into the GIF parser of the GS (`Gs::feed(qwords, 1)`).
    pub fn exec_with_gs(
        &mut self,
        gs: &mut crate::gs::Gs,
        micro: &[u8],
        mem: &mut [u8],
        entry: u32,
        max_steps: u64,
    ) -> u64 {
        let generation = self.refresh_code_generation(micro);
        let mut host = GsHost::with_generation(gs, generation);
        let st = &mut self.st;
        let interp = &mut self.interp;
        let started = &mut self.interp_started;
        run_ported(st, interp, started, micro, mem, &mut host, entry, max_steps)
    }

    /// `reset()` upstream: sets the state to zero and wires vf0 / vi0.
    ///
    /// upstream: ps2_vu1_core.cpp:94-102 — `std::memset(&m_state, 0, ...)`: the
    /// D/T bits are therefore DISABLED after a reset (they are only armed by
    /// the EE's FBRST, cf. ps2_runtime.cpp:678-698).
    pub fn reset(&mut self) {
        self.st = Vu1State::blank();
        self.vi_branch_backup_valid = false;
        self.vi_branch_backup_reg = 0;
        self.vi_branch_backup_value = 0;
        self.st.vf[0] = [0.0, 0.0, 0.0, 1.0];
        self.st.vi[0] = 0;
        self.interp = Vu1InterpreterFields::default();
        self.interp_started = false;
        self.gif_packets.clear();
    }

    /// Reads a VI through a branch instruction: if this register has just
    /// been written, the branch still sees the old value.
    pub fn read_branch_vi(&self, reg: u8) -> i32 {
        if reg == 0 {
            return 0;
        }
        if self.vi_branch_backup_valid && self.vi_branch_backup_reg == reg {
            return self.vi_branch_backup_value;
        }
        self.st.vi[reg as usize]
    }

    /// Stores the overwritten value of a VI for the next branch.
    pub fn record_vi_write_for_branch(&mut self, reg: u8, old_value: i32) {
        if reg == 0 {
            return;
        }
        self.vi_branch_backup_value = old_value;
        self.vi_branch_backup_reg = reg;
        self.vi_branch_backup_valid = true;
    }

    /// End of instruction.
    ///
    /// upstream: ps2_vu1_core.cpp:1725 — the save is cleared at EACH
    /// instruction, unconditionally.
    /// upstream: ps2_vu1_core.cpp:1767 — it is only re-recorded if
    /// the instruction writes a VI **and** its usage carries
    /// `delaysNextBranchRead` (integer IALU operations; not ILW/ISW).
    pub fn end_instruction(&mut self) {
        self.vi_branch_backup_valid = false;
        if let Some((reg, old)) = self.pending_vi_record.take() {
            self.record_vi_write_for_branch(reg, old);
        }
        self.wrote_vi_this_instr = false;
    }

    /// End of instruction: the save is only valid for the next instruction.
    pub fn clear_branch_backup(&mut self) {
        self.vi_branch_backup_valid = false;
    }

    /// Write of a VI by an integer operation (IALU).
    ///
    /// upstream: ps2_vu1_core.cpp:1767 — this is the only case where the overwritten value is
    /// stored for the next branch (`delaysNextBranchRead`).
    pub fn write_vi_ialu(&mut self, reg: u8, value: i32) {
        if reg == 0 {
            return;
        }
        let old = self.st.vi[reg as usize];
        self.st.vi[reg as usize] = value as i16 as i32;
        self.pending_vi_record = Some((reg, old));
        self.wrote_vi_this_instr = true;
    }

    /// Write of a VI with 16-bit truncation, as the hardware does. The
    /// overwritten value is stored: the next instruction that branches will still see
    /// the old one (VU behaviour, cf. upstream's recordViWriteForBranch).
    pub fn write_vi(&mut self, reg: u8, value: i32) {
        if reg == 0 {
            return;
        }
        self.st.vi[reg as usize] = value as i16 as i32;
    }
}

/// `applyDest` upstream: x = bit 3 (0x8) ... w = bit 0 (0x1).
#[inline]
pub fn apply_dest(dst: &mut [f32; 4], result: &[f32; 4], dest: u8) {
    for k in 0..4 {
        if dest & (0x8 >> k) != 0 {
            dst[k] = result[k];
        }
    }
}
