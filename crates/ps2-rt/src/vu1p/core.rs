//! VU1: execution loop and control flow.
//!
//! Origin: ran-j/PS2Recomp, commit e563698 (GPL-3.0)
//!   ps2xRuntime/src/lib/vu/ps2_vu1_core.cpp (execute/resume, branches,
//!       delay slot, cycles, recordViWriteForBranch)
//!   ps2xRuntime/src/lib/vu/ps2_vu1_lower.cpp (branches, integers, memory)
//!
//! This file carries the control flow and the integer/memory operations.
//! The FMAC stages (upper) will be ported afterwards in `upper.rs`.
//!
//! Rule carried over here, which was missing: a VI written just before a
//! conditional branch is not yet visible to that branch (the old value is read
//! via `read_branch_vi`). This is what made the FFX kernel loop 40 to 190 times too much.

use super::Vu1;

/// Size of the VU1 data memory (16-byte quadwords: 0x400).
pub const VU_DATA_SIZE: usize = 16 * 1024;
/// Size of the VU1 micro-memory.
pub const VU_CODE_SIZE: usize = 16 * 1024;

impl Vu1 {
    /// Executes the microprogram starting at `entry` (address in bytes).
    ///
    /// Facade of the historic API over the full port (`exec`):
    ///   - first call: `exec::execute` (reinitialises the scheduler);
    ///   - following calls: `exec::resume` at the current pc, so that the
    ///     writes in flight (FMAC latency, LSU) remain visible between two
    ///     partial budgets.
    ///
    /// The host is a simple collector: the XGKICK packets go into
    /// `gif_packets` and are retrieved with `take_gif_packets` (to route
    /// them to a GS, use `exec_with_gs`).
    /// Returns the number of cycles consumed.
    pub fn execute(
        &mut self,
        micro: &[u8],
        mem: &mut [u8],
        entry: u32,
        max_steps: u64,
    ) -> u64 {
        // Decode cache invalidation: a different fingerprint of the
        // microcode = an MPG or a direct write, hence a new
        // generation (upstream: `m_memoryGeneration`).
        let generation = self.refresh_code_generation(micro);
        let mut host = super::CaptureHost::new(generation, &mut self.gif_packets);
        let st = &mut self.st;
        let interp = &mut self.interp;
        let started = &mut self.interp_started;
        super::run_ported(st, interp, started, micro, mem, &mut host, entry, max_steps)
    }
}

/// Address of a 32-bit word in VU memory: quadword = (base) & 0x3ff,
/// byte = quadword * 16 + 4 * field (x = 0, y = 1, z = 2, w = 3).
#[inline]
pub fn word_addr(base: i32, mask: u8) -> usize {    let q = (base as usize) & 0x3ff;
    let field = if mask == 0 {
        0
    } else {
        3 - (mask.trailing_zeros() as usize)
    };
    q * 16 + 4 * field.min(3)
}
