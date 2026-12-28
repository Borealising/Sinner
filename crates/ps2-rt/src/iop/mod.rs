//! Emulated IOP (LLE): runs the game's real IRX modules (IOPSOUND.IRX)
//! on a software R3000A processor, with a minimal IOP kernel in HLE
//! (threads, semaphores, event flags, SIF RPC, CDVD, timers...).
//!
//! Rust port of `ps2xIOP` (ps2recomp, GPL-3.0-or-later):
//! `src/emulator/{core,imports,services}/*`, `iop_emulator.cpp`. The C++
//! camelCase names become snake_case names; the structure is kept.
//! Attribution: ps2recomp / ps2xIOP, https://github.com/ran-j/PS2Recomp .
//!
//! Enabled only by `FFX_IOP_LLE=1` (see `lle.rs`); without this variable
//! nothing in this module is executed.
//!
//! # CONTRACT BETWEEN THE FILES (to be respected by all the ports)
//!
//! Files:
//! - `cpu.rs`        : `IopCpuState`, `IopCpuCore` (iop_cpu.cpp)
//! - `memory.rs`     : `IopMemory` (iop_memory.cpp)
//! - `kernel.rs`     : `IopKernel` threads/semaphores/event flags (iop_kernel.cpp)
//! - `imports/*.rs`  : one file per HLE import module (see `imports/mod.rs`)
//! - `module_loader.rs` : ELF/IRX loader (iop_module_loader.cpp)
//! - `rpc.rs`        : SIF RPC bridge (iop_rpc.cpp)
//! - `emulator.rs`   : `IopEmulator` + `IopRun` (iop_emulator.cpp)
//! - `spu2.rs`       : SPU2 model; `libsd.rs`: HLE of LIBSD
//! - `lle.rs`        : integration into the EE runtime
//!
//! Common rules:
//! 1. Every emulator sub-structure (`IopSysmem`, `IopIntrman`, ...)
//!    implements `Default`, has a `pub fn new() -> Self` and a
//!    `pub fn reset(&mut self)` (if it has state). It does NOT hold a reference
//!    to the memory, the kernel or the host: everything goes through the
//!    parameter `sys: &mut dyn IopSystem`.
//! 2. Uniform signature of an HLE import handler:
//!    `pub fn dispatch_import(&mut self, ordinal: u16, cpu: &mut IopCpuState,
//!                            sys: &mut dyn IopSystem) -> bool`
//!    `true` = import handled (the v0 register is set by the handler),
//!    `false` = ordinal not handled by this module.
//! 3. Integers are `u32` as in C++; the "int32_t" returned in v0 are
//!    written `cpu.gpr[2] = value as u32`.
//! 4. The methods `IopMemory::read8/16/32` take `&self`, the writes
//!    `&mut self`. Addresses: any segment (KSEG0/1 accepted), the
//!    translation is `IopMemory::physical_address(addr) = addr & 0x1FFF_FFFF`.

pub mod aot;
pub mod cpu;
pub mod emulator;
pub mod imports;
pub mod kernel;
pub mod libsd;
pub mod lle;
pub mod memory;
pub mod module_loader;
pub mod rpc;
pub mod native_sound;
pub mod spu2;

pub use cpu::{IopCpuCore, IopCpuState};
pub use emulator::{IopEmulator, IopRun};
pub use kernel::{IopKernel, IopThread, IopThreadState};
pub use memory::IopMemory;

// ---------------------------------------------------------------------------
// Constants (iop_emulator_const.h)
// ---------------------------------------------------------------------------

pub const K_THREAD_RETURN_SENTINEL: u32 = 0x1FFF_FF00;
pub const K_CALL_RETURN_SENTINEL: u32 = 0x1FFF_FF04;
pub const K_IOP_CLOCK_HZ: u64 = 36_864_000;
/// Frame rate (~59.94 Hz NTSC). The PAL game runs at 50 Hz, but the
/// IOP VBlank waits are scheduler waits: we keep the
/// reference value for the imports; the step per EE VBlank is given by
/// `lle.rs` (`IOP_CYCLES_PER_VBL`).
pub const K_VBLANK_PERIOD_CYCLES: u64 = (K_IOP_CLOCK_HZ * 1001 + 30_000) / 60_000;
pub const K_VBLANK_END_PHASE_CYCLES: u64 = K_VBLANK_PERIOD_CYCLES / 16;
pub const K_DEFAULT_SLICE: u32 = 256;
pub const K_MAX_CALL_INSTRUCTIONS: u32 = 2_000_000;
pub const K_MODULE_LOAD_BASE: u32 = 0x0001_0000;
pub const K_STACK_GUARD_BYTES: u32 = 64;

// ---------------------------------------------------------------------------
// Types partages (ps2x/iop/iop_types.h, iop_host.h)
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GuestBuffer {
    pub address: u32,
    pub size: u32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ModuleLoadResult {
    pub handled: bool,
    pub module_id: i32,
    pub start_result: i32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LogLevel {
    Debug,
    Info,
    Warning,
    Error,
}

/// RPC request EE -> IOP (iop_types.h: RpcRequest).
#[derive(Clone, Copy, Debug, Default)]
pub struct RpcRequest {
    pub call_token: u64,
    pub client_address: u32,
    pub server_address: u32,
    pub server_function: u32,
    pub server_buffer: u32,
    pub sid: u32,
    pub function: u32,
    pub mode: u32,
    pub send: GuestBuffer,
    pub receive: GuestBuffer,
    pub end_function: u32,
    pub end_parameter: u32,
}

/// Result of an RPC (iop_types.h: RpcResult, reduced version: the callback
/// policy fields have no use here).
#[derive(Clone, Copy, Debug, Default)]
pub struct RpcResult {
    pub handled: bool,
    pub result_address: u32,
    pub signal_nowait_completion: bool,
    pub signal_completion: bool,
}

/// Host: access to the EE RAM, to the disc and to the log. Implemented by
/// `lle.rs` (adapter on the EE machine). Passed as a parameter to the entry
/// points of `IopEmulator`, never stored.
pub trait IopHost {
    /// Reads `dest.len()` bytes from the EE RAM; `false` if out of bounds.
    fn read_guest(&mut self, address: u32, dest: &mut [u8]) -> bool;
    /// Writes `src` into the EE RAM; `false` if out of bounds.
    fn write_guest(&mut self, address: u32, src: &[u8]) -> bool;
    /// Sets `size` bytes of the EE RAM to zero.
    fn zero_guest(&mut self, address: u32, size: usize) -> bool {
        let zeros = vec![0u8; size];
        self.write_guest(address, &zeros)
    }
    /// Reads `sectors` sectors of 2048 bytes from `lsn` in the disc image.
    /// `dest.len()` must be at least `sectors * 2048`. `false` if the read is impossible.
    fn cd_read(&mut self, lsn: u32, sectors: u32, dest: &mut [u8]) -> bool;
    /// Searches for a file of the image (ISO 9660 path, `\` or `/`, prefix
    /// `cdrom0:` accepted, optional `;1` suffix). Returns (lsn, size in bytes).
    fn cd_find_file(&mut self, path: &str) -> Option<(u32, u32)>;
    /// Reads the whole file of an ISO path (to load an IRX).
    fn cd_read_file(&mut self, path: &str) -> Option<Vec<u8>>;
    /// Journal.
    fn log(&mut self, level: LogLevel, message: &str);
    /// Sends a SIF command packet IOP -> EE (no effect by default).
    fn send_sif_command(&mut self, _command_id: u32, _packet: &[u8]) -> bool {
        false
    }
}

/// "System" view given to each import handler: everything it needs,
/// without crossed borrowing. Implemented by `IopRun` (emulator.rs). The accessors
/// return short mutable borrows: do not keep two of them at the same time.
pub trait IopSystem {
    fn mem(&mut self) -> &mut IopMemory;
    fn kernel(&mut self) -> &mut IopKernel;
    fn host(&mut self) -> &mut dyn IopHost;
    fn imports(&mut self) -> &mut imports::registry::IopImportRegistry;
    fn spu2(&mut self) -> &mut spu2::Spu2;
    /// Elapsed IOP cycles (the emulator's clock).
    fn cycles(&self) -> u64;
    /// Runs a guest function (until it returns) with the default budget
    /// `K_MAX_CALL_INSTRUCTIONS`; returns v0 (old `IopGuestExecutor`).
    fn execute_guest_function(&mut self, address: u32, a0: u32, a1: u32, a2: u32, a3: u32, gp: u32) -> u32;
    /// Same with an explicit instruction budget.
    fn execute_guest_function_with_budget(
        &mut self,
        address: u32,
        a0: u32,
        a1: u32,
        a2: u32,
        a3: u32,
        gp: u32,
        instruction_budget: u32,
    ) -> u32;
    /// Timer callback: `None` if the function did not get to its return.
    fn execute_callback_timer(&mut self, address: u32, a0: u32, gp: u32, instruction_budget: u32) -> Option<u32>;
}
