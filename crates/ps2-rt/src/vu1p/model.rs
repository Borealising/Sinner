//! VU1: COMMON CONTRACT (declarations only).
//!
//! Origin: ran-j/PS2Recomp, commit e563698 (GPL-3.0)
//!   ps2xRuntime/include/runtime/ps2_vu1.h            (VU1State, API, internal types)
//!   ps2xRuntime/src/lib/vu/ps2_vu1_detail.h          (field extraction)
//!   ps2xRuntime/src/lib/vu/ps2_vu1_core.cpp          (queue types, private fields)
//!
//! This file contains NO logic: only the declarations, with the
//! same names as upstream (snake_case). The five translation modules (upper, lower, core x3)
//! rely on it; lib.rs implements `Vu1Host` for the external dependencies (EE memory, GIF/GS, VIF).

use std::collections::VecDeque;

// ---------------------------------------------------------------------------
// detail.h — field extraction
// ---------------------------------------------------------------------------

/// upstream: ps2_vu1_detail.h:DEST
#[inline]
pub fn dest(i: u32) -> u8 {
    ((i >> 21) & 0xf) as u8
}
/// upstream: ps2_vu1_detail.h:FT
#[inline]
pub fn ft(i: u32) -> u8 {
    ((i >> 16) & 0x1f) as u8
}
/// upstream: ps2_vu1_detail.h:FS
#[inline]
pub fn fs(i: u32) -> u8 {
    ((i >> 11) & 0x1f) as u8
}
/// upstream: ps2_vu1_detail.h:FD
#[inline]
pub fn fd(i: u32) -> u8 {
    ((i >> 6) & 0x1f) as u8
}
/// upstream: ps2_vu1_detail.h:BC
#[inline]
pub fn bc(i: u32) -> u8 {
    (i & 0x3) as u8
}
/// upstream: ps2_vu1_detail.h:LIT
#[inline]
pub fn read_data(i: u32) -> u8 {
    ((i >> 16) & 0x1f) as u8
}
/// upstream: ps2_vu1_detail.h:LIS
#[inline]
pub fn read_value(i: u32) -> u8 {
    ((i >> 11) & 0x1f) as u8
}
/// upstream: ps2_vu1_detail.h:LID
#[inline]
pub fn lid(i: u32) -> u8 {
    ((i >> 6) & 0x1f) as u8
}
/// upstream: ps2_vu1_detail.h:VIT
#[inline]
pub fn lives(i: u32) -> u8 {
    ((i >> 16) & 0xf) as u8
}
/// upstream: ps2_vu1_detail.h:VIS
#[inline]
pub fn vis(i: u32) -> u8 {
    ((i >> 11) & 0xf) as u8
}
/// upstream: ps2_vu1_detail.h:VID
#[inline]
pub fn vid(i: u32) -> u8 {
    ((i >> 6) & 0xf) as u8
}
/// upstream: ps2_vu1_detail.h:IMM11
#[inline]
pub fn imm11(i: u32) -> i16 {
    ((i << 21) as i32 >> 21) as i16
}
/// upstream: ps2_vu1_detail.h:IMM15 (unsigned in IADDIU/ISUBIU)
#[inline]
pub fn imm15(i: u32) -> u16 {
    ((((i >> 21) & 0xf) << 11) | (i & 0x7ff)) as u16
}

// ---------------------------------------------------------------------------
// Latency constants (upstream: ps2_vu1_core.cpp:179-198)
// ---------------------------------------------------------------------------

pub const K_FMAC_LATENCY: u32 = 4;
pub const K_ACC_FORWARD_LATENCY: u32 = 1;
pub const K_MAX_FLAG_ENTRIES: usize = 8;
pub const K_MAX_QUEUED_SCALARS: usize = 8;
pub const K_MAX_PENDING_STORES: usize = 8;
pub const K_MAX_PENDING_VF_WRITES: usize = 16;
pub const K_MAX_PENDING_VI_WRITES: usize = 8;
pub const K_MAX_PENDING_ACC_WRITES: usize = 8;
pub const K_MAX_DECODED_PAIRS: usize = 0x4000 / 8;

// ---------------------------------------------------------------------------
// ps2_vu1.h — VU1State
// ---------------------------------------------------------------------------

/// upstream: ps2_vu1.h:9 — VU1State
#[derive(Clone, Debug)]
pub struct Vu1State {
    pub vf: [[f32; 4]; 32],
    pub vi: [i32; 16],
    pub acc: [f32; 4],
    pub q: f32,
    pub p: f32,
    pub i: f32,
    pub r: u32,
    pub pc: u32,
    pub mac: u32,
    pub clip: u32,
    pub status: u32,
    pub cycles: u64,
    pub ebit: bool,
    pub halt_after_delay_slot: bool,
    pub dbit_enabled: bool,
    pub tbit_enabled: bool,
    pub stopped_by_d: bool,
    pub stopped_by_t: bool,
    /// TOP visible through XTOP.
    pub top: u32,
    /// ITOP visible through XITOP.
    pub itop: u32,
    pub branch_pending: bool,
    pub branch_target: u32,
    pub branch_delay: u32,
}

// ---------------------------------------------------------------------------
// Internal types (upstream: ps2_vu1.h:78-198)
// ---------------------------------------------------------------------------

/// upstream: ps2_vu1.h:78 — VfAccess
#[derive(Clone, Copy, Debug, Default)]
pub struct VfAccess {
    pub reg: u8,
    pub lanes: u8,
}

/// upstream: ps2_vu1.h:84 — InstructionUsage
#[derive(Clone, Copy, Debug, Default)]
pub struct InstructionUsage {
    pub vf_read: [VfAccess; 2],
    pub vf_write: VfAccess,
    pub vf_read_count: u8,
    pub vi_read: u16,
    pub vi_write: u16,
    pub acc_read: u8,
    pub acc_write: u8,
    pub latency: u8,
    pub vf_latency: u8,
    pub vi_latency: u8,
    pub pipeline: Pipeline,
    pub wait_q: bool,
    pub wait_p: bool,
    pub reads_clip: bool,
    pub writes_clip: bool,
    pub delays_next_branch_read: bool,
    pub reserved: bool,
}

/// upstream: ps2_vu1.h — enum Pipeline, same order as upstream.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Pipeline {
    #[default]
    None,
    Fmac,
    Lsu,
    Fdiv,
    Efu,
    Ialu,
    Branch,
    Xgkick,
}

/// upstream: ps2_vu1.h:110 — DecodedInstructionPair
#[derive(Clone, Copy, Debug, Default)]
pub struct DecodedInstructionPair {
    pub lower: u32,
    pub upper: u32,
    pub lower_usage: InstructionUsage,
    pub upper_usage: InstructionUsage,
    pub i_bit: bool,
    pub e_bit: bool,
    pub m_bit: bool,
    pub d_bit: bool,
    pub t_bit: bool,
    pub upper_vf_shadow_reg: u8,
    pub suppressed_lower_vf: u8,
}

/// upstream: ps2_vu1.h:125 — FlagPipelineEntry
#[derive(Clone, Copy, Debug, Default)]
pub struct FlagPipelineEntry {
    pub ready_cycle: u64,
    pub issue_cycle: u64,
    pub mac: u32,
    pub status: u32,
    pub extra_sticky: u32,
    pub clip: u32,
    pub valid: bool,
    pub writes_mac: bool,
    pub writes_status: bool,
    pub writes_sticky: bool,
    pub writes_clip: bool,
}

/// upstream: ps2_vu1.h:145 — ScalarPipelineEntry (Q, P, EFU)
#[derive(Clone, Copy, Debug, Default)]
pub struct ScalarPipelineEntry {
    pub ready_cycle: u64,
    pub value: f32,
    pub status_di: u32,
    pub valid: bool,
}

/// upstream: ps2_vu1.h:143 — PendingStore
#[derive(Clone, Copy, Debug, Default)]
pub struct PendingStore {
    pub ready_cycle: u64,
    pub address: u32,
    pub words: [u32; 4],
    pub lane_mask: u8,
    pub valid: bool,
}

/// upstream: ps2_vu1.h:152 — PendingVfWrite
#[derive(Clone, Copy, Debug, Default)]
pub struct PendingVfWrite {
    pub ready_cycle: u64,
    pub sequence: u64,
    pub value: [f32; 4],
    pub reg: u8,
    pub lane_mask: u8,
    pub valid: bool,
}

/// upstream: ps2_vu1.h:162 — PendingViWrite
#[derive(Clone, Copy, Debug, Default)]
pub struct PendingViWrite {
    pub ready_cycle: u64,
    pub sequence: u64,
    pub value: i32,
    pub reg: u8,
    pub valid: bool,
}

/// upstream: ps2_vu1.h:171 — PendingAccWrite
#[derive(Clone, Copy, Debug, Default)]
pub struct PendingAccWrite {
    pub ready_cycle: u64,
    pub sequence: u64,
    pub value: [f32; 4],
    pub lane_mask: u8,
    pub valid: bool,
}

/// upstream: ps2_vu1.h:179 — XgkickPipeline (buffer 0x10000)
#[derive(Clone, Debug)]
pub struct XgkickPipeline {
    pub packet: Box<[u8]>,
    pub source_address: u32,
    pub total_bytes: u32,
    pub copied_bytes: u32,
    pub current_tag_end: u32,
    pub cycle_credit: u32,
    pub issue_cycle: u64,
    pub active: bool,
    pub current_tag_eop: bool,
}

impl Default for XgkickPipeline {
    fn default() -> Self {
        Self {
            packet: vec![0u8; 0x10000].into_boxed_slice(),
            source_address: 0,
            total_bytes: 0,
            copied_bytes: 0,
            current_tag_end: 0,
            cycle_credit: 0,
            issue_cycle: 0,
            active: false,
            current_tag_eop: false,
        }
    }
}

// ---------------------------------------------------------------------------
// ps2_vu1.h:200-260 — private interpreter fields (m_*)
// ---------------------------------------------------------------------------

/// upstream: ps2_vu1.h:46 — Unit (the interpreter serves VU0 and VU1).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Unit {
    Vu0,
    #[default]
    Vu1,
}

/// upstream: ps2_vu1.h:200-260 — internal state of the interpreter.
#[derive(Clone, Debug, Default)]
pub struct Vu1InterpreterFields {
    /// upstream: ps2_vu1_core.cpp:62 — unit served (data mask 0x3FFF in
    /// VU1, 0x0FFF in VU0; cf. :156).
    pub unit: Unit,
    pub decoded_code_cache: Vec<DecodedInstructionPair>,
    /// Decode epoch of each pair of the cache: a pair is only decoded
    /// at its first pass in the current generation (lazy decoding).
    pub decoded_epoch: Vec<u64>,
    pub cache_epoch: u64,
    pub decoded_code_cache_valid: bool,
    pub cached_code_generation: u64,

    pub flag_pipeline: [FlagPipelineEntry; K_MAX_FLAG_ENTRIES],
    pub fdiv: ScalarPipelineEntry,
    pub efu: [ScalarPipelineEntry; 2],
    pub store_pipeline: [PendingStore; K_MAX_PENDING_STORES],
    pub vf_write_pipeline: [PendingVfWrite; K_MAX_PENDING_VF_WRITES],
    pub vi_write_pipeline: [PendingViWrite; K_MAX_PENDING_VI_WRITES],
    pub acc_write_pipeline: [PendingAccWrite; K_MAX_PENDING_ACC_WRITES],
    pub xgkick: XgkickPipeline,

    pub vf_ready: [[u64; 4]; 32],
    pub vi_ready: [u64; 16],
    pub acc_ready: [u64; 4],
    pub vf_latest_write: [[u64; 4]; 32],
    pub vi_latest_write: [u64; 16],
    pub acc_latest_write: [u64; 4],

    pub cycle: u64,
    /// Smallest deadline (ready_cycle) of the valid pipeline entries. It may
    /// be too low (we then scan for nothing), never too high.
    pub next_ready: u64,
    /// Minimum deadline per queue (0 flags, 1 stores, 2 VF, 3 VI, 4 ACC): a queue whose
    /// deadline has not been reached is not scanned. Too low = useless scan, never too high.
    pub nr: [u64; 5],
    pub next_write_sequence: u64,
    pub efu_resource_ready: u64,
    pub working_clip: u32,
    pub current_upper_instruction: u32,
    pub vi_branch_backup_value: i32,
    pub vi_branch_backup_reg: u8,
    pub vi_branch_backup_valid: bool,

    pub stop_requested: bool,
    pub pending_halt_d: bool,
    pub pending_halt_t: bool,
}

// ---------------------------------------------------------------------------
// External dependencies: trait implemented by lib.rs
// ---------------------------------------------------------------------------

/// Access to the resources outside VU1 (EE memory, GIF/GS, VIF).
///
/// upstream: ps2_vu1.h:51 — execute/resume take `GS &gs, PS2Memory *memory`.
/// In Rust, these dependencies go through this trait so that the VU1 module stays
/// testable on its own.
pub trait Vu1Host {
    /// upstream: ps2_vu1_core.cpp:922 — submitGifPacket(GifPathId::Path1,
    /// packet, totalBytes). VU1 sends BYTES; the conversion into
    /// quadwords belongs to lib.rs.
    fn submit_gif_path1(&mut self, packet: &[u8]);

    /// upstream: ps2_vu1_core.cpp — reading of a memory generation (decode cache
    /// invalidation when the VU1 code changes in RAM).
    fn code_generation(&self) -> u64;
}

// ---------------------------------------------------------------------------
// Public API (upstream: ps2_vu1.h:49-60)
// ---------------------------------------------------------------------------

/// Target signature of the interpreter, so that the 5 modules agree.
///
/// upstream: ps2_vu1.h:51 — execute(code, codeSize, data, dataSize, gs, memory,
/// startPc, top, itop, maxCycles); upstream: ps2_vu1.h:57 — resume(...).
pub struct Vu1Api;

impl Vu1Api {
    pub const CODE_SIZE: usize = 16 * 1024;
    pub const DATA_SIZE: usize = 16 * 1024;
}
