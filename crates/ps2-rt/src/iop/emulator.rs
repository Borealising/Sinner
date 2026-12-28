//! `IopEmulator`: CPU + memory + kernel + HLE imports + loaded modules.
//!
//! Port of `ps2xIOP/src/emulator/iop_emulator.cpp` (ps2recomp,
//! GPL-3.0-or-later). Rust architecture: the state lives in `IopEmulator`; for each
//! call it is associated with the host (`&mut dyn IopHost`) in an `IopRun`,
//! which implements `IopSystem` (view given to the import handlers). The
//! import sub-modules are taken out of the emulator (`mem::take`) for the time of
//! their handler so as to be able to receive `&mut IopRun` without crossed borrows.

use std::collections::{BTreeMap, HashSet};

use super::cpu::{IopCpuCore, IopCpuState};
use super::imports::cdvd::IopCdvd;
use super::imports::heaplib::IopHeaplib;
use super::imports::intrman::IopIntrman;
use super::imports::ioman::IopIoman;
use super::imports::loadcore::IopLoadcore;
use super::imports::registry::{IopImportCall, IopImportRegistry};
use super::imports::stdio::IopStdio;
use super::imports::sysclib::IopSysclib;
use super::imports::sysmem::IopSysmem;
use super::imports::timrman::IopTimrman;
use super::imports::vblank::IopVblank;
use super::kernel::IopKernel;
use super::libsd::LibSd;
use super::memory::IopMemory;
use super::module_loader;
use super::rpc::IopRpcBridge;
use super::spu2::Spu2;
use super::{
    IopHost, IopSystem, LogLevel, ModuleLoadResult, RpcRequest, RpcResult, K_CALL_RETURN_SENTINEL, K_DEFAULT_SLICE, K_IOP_CLOCK_HZ,
    K_MAX_CALL_INSTRUCTIONS, K_MODULE_LOAD_BASE, K_STACK_GUARD_BYTES, K_THREAD_RETURN_SENTINEL,
};

const CALL_STACK_BASE: u32 = IopMemory::HEAP_LIMIT;
const CALL_STACK_LIMIT: u32 = 0x001F_FF00;
const CALL_STACK_SIZE: u32 = 0x2000;
const CALL_STACK_CAPACITY: u32 = (CALL_STACK_LIMIT - CALL_STACK_BASE) / CALL_STACK_SIZE;
const CDVD_COMPLETION_CYCLES: u64 = 128;
/// Maximum nesting of the off-thread waits (a callback that waits in
/// a handler that waits...).
const OFFTHREAD_MAX_DEPTH: u32 = 4;
/// Instructions granted beyond the slice to a code that cut the interrupts (safety bound).
const SECTION_CRITICAL_MAX: u64 = 4096;
/// Off-thread WaitSema: no advance (1 ms) and maximum wait (2 s IOP).
const OFFTHREAD_SEMA_QUANTUM: u64 = K_IOP_CLOCK_HZ / 1000;
const OFFTHREAD_SEMA_MAX_CYCLES: u64 = 2 * K_IOP_CLOCK_HZ;
/// Internal marker (bit of `RpcRequest::mode`): `server_buffer` carries the size
/// of the data already placed in the server's buffer (deferred call).
pub const RPC_MODE_PRESENT_SIZE: u32 = 0x8000_0000;
/// Maximum IOP duration executed during the waits of a same RPC call (2 s).
const OFFTHREAD_RPC_MAX_CYCLES: u64 = 2 * K_IOP_CLOCK_HZ;

#[derive(Clone, Debug, Default)]
pub struct Module {
    pub id: i32,
    pub path: String,
    pub name: String,
    pub base: u32,
    pub size: u32,
    pub entry: u32,
    pub gp: u32,
    pub resident: bool,
}

#[derive(Clone, Copy, Debug, Default)]
struct ScheduledCallback {
    function: u32,
    gp: u32,
    a0: u32,
    a1: u32,
}

#[derive(Default)]
pub struct IopEmulator {
    pub mem: IopMemory,
    pub kernel: IopKernel,
    pub imports: IopImportRegistry,
    pub spu2: Spu2,
    pub rpc: IopRpcBridge,
    sysmem: IopSysmem,
    cdvd: IopCdvd,
    vblank: IopVblank,
    sysclib: IopSysclib,
    stdio: IopStdio,
    heaplib: IopHeaplib,
    intrman: IopIntrman,
    timrman: IopTimrman,
    ioman: IopIoman,
    loadcore: IopLoadcore,
    libsd: LibSd,
    cpu_core: IopCpuCore,
    pub modules: BTreeMap<i32, Module>,
    pending_dma: BTreeMap<i32, u64>,
    pending_cb: BTreeMap<(u64, u64), ScheduledCallback>,
    cb_seq: u64,
    next_module_id: i32,
    module_cursor: u32,
    pub total_cycles: u64,
    pub total_instructions: u64,
    ee_cycle_carry: u64,
    active_sp: u32,
    servicing_dma: bool,
    servicing_cb: bool,
    call_depth: u32,
    /// Depth of the nested off-thread waits (see `offthread_wait`).
    offthread_depth: u32,
    /// Instructions executed by the other threads during the off-thread waits:
    /// excluded from the budget of the synchronous call that waits.
    nested_instructions: u64,
    /// Off-thread waits served (DelayThread / WaitSema in an RPC handler).
    pub stat_offthread_waits: u64,
    /// Off-thread waits abandoned (depth or maximum duration reached).
    pub stat_offthread_giveups: u64,
    /// The last `call_function` was cut before the function returned: its returned value means nothing.
    call_cut: bool,
    /// Longest timer callback, in instructions, and number of callbacks cut (diagnostic).
    pub stat_callback_max: u64,
    pub stat_callbacks_cuts: u64,
    /// Deadline (IOP cycles) of the off-thread waits of the current RPC call:
    /// beyond it, the wait no longer runs the IOP (bounds the cost of a
    /// handler that waits for a condition that will never happen).
    offthread_deadline: u64,
    /// Active recompiled (AOT) modules.
    aot: super::aot::ActiveAot,
    /// Instructions executed by the AOT blocks (statistic).
    pub stat_aot_instructions: u64,
    warned: HashSet<(String, u16)>,
    pub trace_imports: bool,
    secr_mc_command: (u32, u32),
    secr_mc_devid: (u32, u32),
    check_kelf_path: (u32, u32),
}

/// Emulator + host for the duration of a call.
pub struct IopRun<'a> {
    pub emu: &'a mut IopEmulator,
    pub host: &'a mut dyn IopHost,
}

#[derive(PartialEq, Eq, Clone, Copy)]
enum Disposition {
    Handled,
    JumpToGuest,
    Missing,
}

impl IopEmulator {
    pub fn new() -> Self {
        let mut e = IopEmulator::default();
        e.reset();
        e.trace_imports = std::env::var_os("FFX_IOP_TRACE").is_some();
        e
    }

    pub fn reset(&mut self) {
        self.mem.reset();
        self.kernel.reset();
        self.modules.clear();
        self.imports.reset();
        self.rpc.reset();
        self.cdvd.reset();
        self.intrman.reset();
        self.timrman.reset();
        self.ioman.reset();
        self.pending_dma.clear();
        self.pending_cb.clear();
        self.next_module_id = 1;
        self.module_cursor = K_MODULE_LOAD_BASE;
        self.total_cycles = 0;
        self.total_instructions = 0;
        self.ee_cycle_carry = 0;
        self.active_sp = 0;
        self.servicing_dma = false;
        self.servicing_cb = false;
        self.call_depth = 0;
        self.offthread_depth = 0;
        self.nested_instructions = 0;
    }

    pub fn cycles(&self) -> u64 {
        self.total_cycles
    }
    pub fn loaded_module_count(&self) -> usize {
        self.modules.len()
    }
    pub fn thread_count(&self) -> usize {
        self.kernel.thread_count()
    }
    pub fn rpc_server_count(&self) -> usize {
        self.rpc.server_count()
    }
    pub fn has_rpc_server(&self, sid: u32) -> bool {
        self.rpc.has_server(sid)
    }

    fn schedule_pending_dma(&mut self) {
        if let Some(d) = self.mem.take_dma_start() {
            self.pending_dma.insert(d.irq, self.total_cycles + d.delay_cycles);
        }
    }

    fn schedule_callback(&mut self, delay: u64, cb: ScheduledCallback) {
        self.cb_seq += 1;
        self.pending_cb.insert((self.total_cycles + delay, self.cb_seq), cb);
    }

    fn drain_spu_events(&mut self) {
        if self.spu2.events.is_empty() {
            return;
        }
        for ev in self.spu2.take_events() {
            self.schedule_callback(
                ev.delay_value,
                ScheduledCallback { function: ev.function, gp: ev.gp, a0: ev.a0, a1: ev.a1 },
            );
        }
    }

    // ------------------------------------------------------------ entry points

    /// Loads a module from a path of the disc image.
    pub fn load_module(
        &mut self,
        host: &mut dyn IopHost,
        path: &str,
        arguments: &[u8],
    ) -> ModuleLoadResult {
        let Some(image) = module_loader::read_whole_host_file(host, path) else {
            host.log(LogLevel::Warning, &format!("[IOP] IRX not found: '{path}'"));
            return ModuleLoadResult { handled: true, module_id: -1, start_result: -1 };
        };
        self.load_image(host, path, &image, arguments)
    }

    /// Loads a module from a buffer already read.
    pub fn load_module_image(
        &mut self,
        host: &mut dyn IopHost,
        path: &str,
        image: &[u8],
        arguments: &[u8],
    ) -> ModuleLoadResult {
        self.load_image(host, path, image, arguments)
    }

    /// Loads an ELF module located in the EE RAM.
    pub fn load_module_buffer(&mut self, host: &mut dyn IopHost, guest_address: u32, arguments: &[u8]) -> ModuleLoadResult {
        let Some(image) = module_loader::read_elf_from_guest(host, guest_address) else {
            return ModuleLoadResult { handled: true, module_id: -1, start_result: -1 };
        };
        let tag = format!("buffer@0x{guest_address:x}");
        self.load_image(host, &tag, &image, arguments)
    }

    fn load_image(&mut self, host: &mut dyn IopHost, path: &str, image: &[u8], arguments: &[u8]) -> ModuleLoadResult {
        let mut result = ModuleLoadResult { handled: true, module_id: -1, start_result: -1 };
        let loaded = module_loader::load(image, &mut self.mem, self.module_cursor);
        self.module_cursor = loaded.next_module_cursor;
        if !loaded.ok() {
            host.log(LogLevel::Error, &format!("[IOP] IRX load failed ({:?})", loaded.error));
            return result;
        }
        if !loaded.relocations_complete {
            host.log(LogLevel::Warning, "[IOP] relocations IRX non supportees");
        }
        let name = path.rsplit(|c| c == '/' || c == '\\' || c == ':').next().unwrap_or(path).to_string();
        let mut module = Module {
            id: self.next_module_id,
            path: path.to_string(),
            name: name.clone(),
            base: loaded.base,
            size: loaded.size,
            entry: loaded.entry,
            gp: loaded.gp,
            resident: false,
        };
        self.next_module_id += 1;

        // argv as loadcore: argv[0] = module name, then the strings of `arguments`.
        let mut strings: Vec<Vec<u8>> = vec![name.into_bytes()];
        for s in arguments.split(|&b| b == 0) {
            if !s.is_empty() {
                strings.push(s.to_vec());
            }
        }
        let argc = strings.len() as u32;
        let total: usize = strings.iter().map(|s| s.len() + 1).sum::<usize>() + 4 * strings.len() + 8;
        let block = self.mem.allocate(total as u32, 16, None);
        let mut argv = 0u32;
        if block != 0 {
            argv = block;
            let mut cursor = block + (4 * strings.len() as u32 + 4);
            for (i, s) in strings.iter().enumerate() {
                self.mem.write32(block + 4 * i as u32, cursor);
                let _ = self.mem.write_ram(cursor, s);
                self.mem.write8(cursor + s.len() as u32, 0);
                cursor += s.len() as u32 + 1;
            }
            self.mem.write32(block + 4 * strings.len() as u32, 0);
        }

        let mut run = IopRun { emu: self, host };
        let start = run.call_function(module.entry, argc, argv, 0, 0, module.gp, K_MAX_CALL_INSTRUCTIONS * 8);
        if block != 0 {
            let _ = run.emu.mem.free_allocation(block);
        }
        module.resident = start == 0 || start == 2 || start == 1;
        // Recompiled code: active if the RAM contains exactly the translated code.
        for name in run.emu.aot.refresh(&run.emu.mem) {
            run.host.log(LogLevel::Info, &format!("[IOP] AOT active: {name}"));
            eprintln!("IOP-AOT active: {name}");
        }
        result.module_id = module.id;
        result.start_result = start as i32;
        let msg = format!(
            "[IOP] IRX charge id={} {} entry=0x{:x} base=0x{:x} size=0x{:x} start={}",
            module.id, module.name, module.entry, module.base, module.size, start as i32
        );
        run.host.log(LogLevel::Info, &msg);
        self.modules.insert(module.id, module);
        result
    }

    pub fn stop_module(&mut self, module_id: i32) -> bool {
        let Some(m) = self.modules.remove(&module_id) else { return false };
        self.kernel.terminate_threads_in_range(m.base, m.size);
        self.rpc.remove_servers_in_range(m.base, m.size);
        self.imports.erase_range(m.base, m.size);
        self.kernel.cleanup_dead_threads(&mut self.mem);
        true
    }

    /// Advances the IOP by `cycles` IOP cycles.
    pub fn run_cycles(&mut self, host: &mut dyn IopHost, cycles: u64) {
        let mut run = IopRun { emu: self, host };
        run.run_cycles(cycles);
    }

    /// Advances the IOP by `ee_cycles` EE cycles (8:1 ratio).
    pub fn run_ee_cycles(&mut self, host: &mut dyn IopHost, ee_cycles: u64) {
        let total = self.ee_cycle_carry + ee_cycles;
        let iop = total / 8;
        self.ee_cycle_carry = total % 8;
        if iop != 0 {
            self.run_cycles(host, iop);
        }
    }

    /// As `handle_rpc`, for a call whose sent data is already in
    /// the server's buffer: `send_size` is passed to the handler (a2) without copy.
    pub fn handle_rpc_sized(&mut self, host: &mut dyn IopHost, request: &RpcRequest, send_size: u32) -> RpcResult {
        let mut req = *request;
        req.send.size = 0;
        req.server_buffer = send_size; // read back by IopRpcBridge::handle_rpc (a2 size)
        req.mode |= RPC_MODE_PRESENT_SIZE;
        self.handle_rpc(host, &req)
    }

    /// RPC call EE -> IOP server.
    pub fn handle_rpc(&mut self, host: &mut dyn IopHost, request: &RpcRequest) -> RpcResult {
        self.offthread_deadline = self.total_cycles + OFFTHREAD_RPC_MAX_CYCLES;
        let detached = self.rpc.detached();
        let mut rpc = std::mem::replace(&mut self.rpc, detached);
        let mut run = IopRun { emu: self, host };
        let r = rpc.handle_rpc(request, &mut run);
        run.emu.offthread_deadline = 0;
        // The servers registered during the call (rare case) are lost; we
        // keep those that existed before.
        let newly = std::mem::replace(&mut run.emu.rpc, rpc);
        run.emu.rpc.absorb(newly);
        r
    }
}

/// Safety bound of a callback (timer, end of transfer, interrupt), in instructions: cutting it short leaves the
/// sound driver in a wrong state.
pub const BUDGET_CALLBACK: u32 = 4_000_000;

impl<'a> IopSystem for IopRun<'a> {
    fn mem(&mut self) -> &mut IopMemory {
        &mut self.emu.mem
    }
    fn kernel(&mut self) -> &mut IopKernel {
        &mut self.emu.kernel
    }
    fn host(&mut self) -> &mut dyn IopHost {
        &mut *self.host
    }
    fn imports(&mut self) -> &mut IopImportRegistry {
        &mut self.emu.imports
    }
    fn spu2(&mut self) -> &mut Spu2 {
        &mut self.emu.spu2
    }
    fn cycles(&self) -> u64 {
        self.emu.total_cycles
    }
    fn execute_guest_function(&mut self, address: u32, a0: u32, a1: u32, a2: u32, a3: u32, gp: u32) -> u32 {
        self.call_function(address, a0, a1, a2, a3, gp, K_MAX_CALL_INSTRUCTIONS)
    }
    fn execute_guest_function_with_budget(
        &mut self,
        address: u32,
        a0: u32,
        a1: u32,
        a2: u32,
        a3: u32,
        gp: u32,
        instruction_budget: u32,
    ) -> u32 {
        self.call_function(address, a0, a1, a2, a3, gp, instruction_budget)
    }

    fn execute_callback_timer(&mut self, address: u32, a0: u32, gp: u32, instruction_budget: u32) -> Option<u32> {
        let (before_value, nested) = (self.emu.total_instructions, self.emu.nested_instructions);
        let v = self.call_function(address, a0, 0, 0, 0, gp, instruction_budget);
        let n = (self.emu.total_instructions - before_value).saturating_sub(self.emu.nested_instructions - nested);
        self.emu.stat_callback_max = self.emu.stat_callback_max.max(n);
        if !self.emu.call_cut {
            return Some(v);
        }
        self.emu.stat_callbacks_cuts += 1;
        if self.emu.stat_callbacks_cuts <= 20 {
            eprintln!("IOP timer: callback 0x{address:x} cut after {n} instructions (v0=0x{v:x}), cycle {}", self.emu.total_cycles);
        }
        None
    }
}

impl<'a> IopRun<'a> {
    fn log(&mut self, level: LogLevel, msg: &str) {
        self.host.log(level, msg);
    }

    fn check_interrupt(&mut self, cpu: &mut IopCpuState) -> bool {
        let status = cpu.cop0[12];
        if status & 1 == 0 {
            return false;
        }
        if status & 2 != 0 {
            return false;
        }
        let m = &self.emu.mem;
        let pending = m.interrupt_control() != 0 && (m.interrupt_status() & m.interrupt_mask()) != 0;
        if !pending {
            return false;
        }
        cpu.cop0[13] |= 0x400;
        let pc = cpu.pc;
        self.emu.cpu_core.raise_exception(cpu, 0, pc, false, None);
        true
    }

    fn dispatch_import(&mut self, call: &IopImportCall, cpu: &mut IopCpuState) -> Disposition {
        let ord = call.ordinal;
        let lib = call.library.to_ascii_lowercase();
        macro_rules! sub {
            ($field:ident) => {{
                let mut s = std::mem::take(&mut self.emu.$field);
                let handled = s.dispatch_import(ord, cpu, &mut *self);
                self.emu.$field = s;
                handled
            }};
        }
        let cycles = self.emu.total_cycles;
        match lib.as_str() {
            "sysmem" => {
                if sub!(sysmem) {
                    return Disposition::Handled;
                }
            }
            "cdvdman" => {
                if sub!(cdvd) {
                    if let Some(cb) = self.emu.cdvd.take_completion_callback() {
                        self.emu.schedule_callback(
                            CDVD_COMPLETION_CYCLES,
                            ScheduledCallback { function: cb.address, gp: cb.gp, a0: cb.reason, a1: 0 },
                        );
                    }
                    return Disposition::Handled;
                }
            }
            "loadcore" => {
                if sub!(loadcore) {
                    return Disposition::Handled;
                }
            }
            "thbase" | "threadman" => {
                if ord == 33 && !self.emu.kernel.has_current() {
                    // Off-thread DelayThread (synchronous RPC handler, callback): on
                    // the hardware, the server thread sleeps and the other threads run.
                    // Here the call is synchronous: we make the IOP advance during the delay.
                    // (IOPSOUND, server 0x1001 fno 0: `while (counter != target)
                    // DelayThread(1000)`, counter incremented by the sound thread.)
                    let delay = (cpu.gpr[4] as u64 * K_IOP_CLOCK_HZ + 999_999) / 1_000_000;
                    self.offthread_wait(delay.max(1));
                    cpu.gpr[2] = 0;
                    return Disposition::Handled;
                }
                let ok = self.emu.kernel.dispatch_thread_import(ord, cpu, &mut self.emu.mem, cycles);
                return if ok { Disposition::Handled } else { Disposition::Missing };
            }
            "thsemap" => {
                if ord == 8 && !self.emu.kernel.has_current() {
                    // Off-thread WaitSema: wait (by running the IOP) until the
                    // semaphore is signalled, instead of wrongly returning "acquired".
                    let id = cpu.gpr[4] as i32;
                    let mut waited = 0u64;
                    while self.emu.kernel.sema_count(id) == Some(0) && waited < OFFTHREAD_SEMA_MAX_CYCLES {
                        if !self.offthread_wait(OFFTHREAD_SEMA_QUANTUM) {
                            break;
                        }
                        waited += OFFTHREAD_SEMA_QUANTUM;
                    }
                }
                let ok = self.emu.kernel.dispatch_semaphore_import(ord, cpu, &mut self.emu.mem);
                return if ok { Disposition::Handled } else { Disposition::Missing };
            }
            "thevent" => {
                let ok = self.emu.kernel.dispatch_event_import(ord, cpu, &mut self.emu.mem);
                return if ok { Disposition::Handled } else { Disposition::Missing };
            }
            "sifcmd" => {
                let mut rpc = std::mem::take(&mut self.emu.rpc);
                let ok = rpc.dispatch_sifcmd_import(ord, cpu, &mut *self);
                // merge: a server may have registered in the empty instance
                let fresh = std::mem::replace(&mut self.emu.rpc, rpc);
                self.emu.rpc.absorb(fresh);
                return if ok { Disposition::Handled } else { Disposition::Missing };
            }
            "sifman" => {
                let mut rpc = std::mem::take(&mut self.emu.rpc);
                let ok = rpc.dispatch_sifman_import(ord, cpu, &mut *self);
                let fresh = std::mem::replace(&mut self.emu.rpc, rpc);
                self.emu.rpc.absorb(fresh);
                return if ok { Disposition::Handled } else { Disposition::Missing };
            }
            "intrman" => {
                if sub!(intrman) {
                    return Disposition::Handled;
                }
            }
            "secrman" => match ord {
                4 => {
                    self.emu.secr_mc_command = (cpu.gpr[4], cpu.gpr[28]);
                    cpu.gpr[2] = 0;
                    return Disposition::Handled;
                }
                5 => {
                    self.emu.secr_mc_devid = (cpu.gpr[4], cpu.gpr[28]);
                    cpu.gpr[2] = 0;
                    return Disposition::Handled;
                }
                _ => {}
            },
            "modload" if ord == 13 => {
                self.emu.check_kelf_path = (cpu.gpr[4], cpu.gpr[28]);
                cpu.gpr[2] = 0;
                return Disposition::Handled;
            }
            "ioman" => {
                if sub!(ioman) {
                    return Disposition::Handled;
                }
            }
            "vblank" => {
                if sub!(vblank) {
                    return Disposition::Handled;
                }
            }
            "timrman" => {
                if sub!(timrman) {
                    return Disposition::Handled;
                }
            }
            "dmacman" => {
                cpu.gpr[2] = 0;
                return Disposition::Handled;
            }
            "stdio" => {
                if sub!(stdio) {
                    return Disposition::Handled;
                }
            }
            "sysclib" => {
                return if sub!(sysclib) { Disposition::Handled } else { Disposition::Missing };
            }
            "heaplib" => {
                if sub!(heaplib) {
                    return Disposition::Handled;
                }
            }
            "libsd" => {
                // No real LIBSD.IRX: HLE (see libsd.rs).
                if sub!(libsd) {
                    return Disposition::Handled;
                }
            }
            _ => {}
        }

        let target = self.emu.imports.resolve(&call.library, ord, Some(call.version));
        if target != 0 {
            cpu.pc = target;
            cpu.branch_pending = false;
            return Disposition::JumpToGuest;
        }
        let key = (lib, ord);
        if self.emu.warned.insert(key) {
            let msg = format!("[IOP] import non gere {}:{} version=0x{:x} pc=0x{:x}", call.library, ord, call.version, cpu.pc);
            self.log(LogLevel::Warning, &msg);
        }
        cpu.gpr[2] = 0;
        Disposition::Missing
    }

    fn step(&mut self, cpu: &mut IopCpuState) -> bool {
        if cpu.stopped {
            return false;
        }
        if cpu.pc == K_THREAD_RETURN_SENTINEL || cpu.pc == K_CALL_RETURN_SENTINEL {
            cpu.stopped = true;
            return false;
        }
        if IopMemory::physical_address(cpu.pc) >= IopMemory::RAM_SIZE {
            let msg = format!("[IOP] execution outside RAM pc=0x{:x}", cpu.pc);
            self.log(LogLevel::Error, &msg);
            cpu.stopped = true;
            return false;
        }
        if self.check_interrupt(cpu) {
            return true;
        }
        if let Some(call) = self.emu.imports.decode(&self.emu.mem, cpu.pc) {
            if self.emu.trace_imports {
                eprintln!("IOP-IMPORT {}:{} a0=0x{:x} a1=0x{:x} a2=0x{:x}", call.library, call.ordinal, cpu.gpr[4], cpu.gpr[5], cpu.gpr[6]);
            }
            self.emu.active_sp = cpu.gpr[29];
            let disposition = self.dispatch_import(&call, cpu);
            self.emu.kernel.flush_pending_writes(&mut self.emu.mem);
            self.emu.schedule_pending_dma();
            self.emu.drain_spu_events();
            self.emu.total_instructions += 1;
            self.emu.total_cycles += 1;
            if disposition == Disposition::JumpToGuest {
                return true;
            }
            cpu.pc = cpu.gpr[31];
            cpu.branch_pending = false;
            return !cpu.stopped;
        }
        // Recompiled code: a whole block at once (outside the delay slot; a
        // pending deferred load is handled by the block as in cpu.rs).
        if !cpu.branch_pending && !self.emu.aot.is_empty() {
            if let Some(block) = self.emu.aot.lookup(cpu.pc) {
                cpu.exception = false;
                cpu.yielded = false;
                let n = block(cpu, &mut self.emu.mem) as u64;
                if n != 0 {
                    cpu.gpr[0] = 0;
                    self.emu.schedule_pending_dma();
                    self.emu.total_instructions += n;
                    self.emu.total_cycles += n;
                    self.emu.stat_aot_instructions += n;
                    return !cpu.stopped;
                }
            }
        }
        if interp_hist_on() {
            interp_hist_note(cpu.pc);
        }
        let running = self.emu.cpu_core.execute_instruction(cpu, &mut self.emu.mem);
        self.emu.schedule_pending_dma();
        self.emu.total_instructions += 1;
        self.emu.total_cycles += 1;
        running
    }

    /// Off-thread wait: makes the IOP advance (threads, timers, DMA,
    /// callbacks) by `cycles` cycles while a synchronous call waits.
    /// Returns `false` if the wait could not be served (nesting too
    /// deep): time then advances without executing code.
    fn offthread_wait(&mut self, cycles: u64) -> bool {
        if self.emu.offthread_depth >= OFFTHREAD_MAX_DEPTH
            || (self.emu.offthread_deadline != 0 && self.emu.total_cycles >= self.emu.offthread_deadline)
        {
            self.emu.total_cycles += cycles;
            self.emu.stat_offthread_giveups += 1;
            return false;
        }
        self.emu.stat_offthread_waits += 1;
        if self.emu.stat_offthread_waits % 1000 == 1 {
            peek_log(&self.emu.mem, self.emu.stat_offthread_waits, self.emu.total_cycles);
        }
        self.emu.offthread_depth += 1;
        let saved_sp = self.emu.active_sp;
        let instr_before = self.emu.total_instructions;
        let nested_before = self.emu.nested_instructions;
        self.run_cycles(cycles);
        // Everything that ran during the wait (nestings included) is
        // outside the budget of the caller.
        self.emu.nested_instructions = nested_before + (self.emu.total_instructions - instr_before);
        self.emu.active_sp = saved_sp;
        self.emu.offthread_depth -= 1;
        true
    }

    fn run_cpu(&mut self, cpu: &mut IopCpuState, budget: u32) -> u32 {
        let saved_sp = self.emu.active_sp;
        let start = self.emu.total_instructions;
        let nested_start = self.emu.nested_instructions;
        while !cpu.stopped && !cpu.yielded {
            let done_value = (self.emu.total_instructions - start) - (self.emu.nested_instructions - nested_start);
            // CpuSuspendIntr: neither thread switch nor callback before CpuResumeIntr. The sound driver thus exchanges its
            // music pointers (0x10914), which the callback of its timer (0x10CD0) reads.
            if done_value >= budget as u64
                && (self.emu.mem.interrupt_control() != 0 || done_value >= budget as u64 + SECTION_CRITICAL_MAX)
            {
                break;
            }
            if !self.step(cpu) {
                break;
            }
            if self.emu.mem.interrupt_control() == 0 {
                continue;
            }
            if !self.emu.servicing_dma && !self.emu.pending_dma.is_empty() {
                self.service_pending_dma();
            }
            if !self.emu.servicing_cb && !self.emu.pending_cb.is_empty() {
                self.service_pending_callbacks();
            }
        }
        self.emu.active_sp = saved_sp;
        (self.emu.total_instructions - start) as u32
    }

    pub fn call_function(&mut self, address: u32, a0: u32, a1: u32, a2: u32, a3: u32, gp: u32, budget: u32) -> u32 {
        let depth = self.emu.call_depth;
        self.emu.call_depth += 1;
        let mut cpu = IopCpuState::default();
        cpu.pc = address;
        cpu.gpr[4] = a0;
        cpu.gpr[5] = a1;
        cpu.gpr[6] = a2;
        cpu.gpr[7] = a3;
        cpu.gpr[28] = gp;
        if depth < CALL_STACK_CAPACITY {
            let top = CALL_STACK_LIMIT - depth * CALL_STACK_SIZE;
            cpu.gpr[29] = top - 32;
        } else if self.emu.active_sp > CALL_STACK_BASE + K_STACK_GUARD_BYTES {
            cpu.gpr[29] = (self.emu.active_sp - K_STACK_GUARD_BYTES) & !15;
        } else {
            cpu.gpr[29] = CALL_STACK_BASE - 32;
        }
        cpu.gpr[31] = K_CALL_RETURN_SENTINEL;
        self.run_cpu(&mut cpu, budget);
        self.emu.call_depth -= 1;
        self.emu.call_cut = cpu.pc != K_CALL_RETURN_SENTINEL;
        cpu.gpr[2]
    }

    fn service_pending_dma(&mut self) {
        if self.emu.servicing_dma || self.emu.pending_dma.is_empty() {
            return;
        }
        let now = self.emu.total_cycles;
        let due: Vec<i32> = self.emu.pending_dma.iter().filter(|(_, &c)| c <= now).map(|(&i, _)| i).collect();
        if due.is_empty() {
            return;
        }
        for irq in due.iter() {
            self.emu.pending_dma.remove(irq);
        }
        self.emu.servicing_dma = true;
        for irq in due {
            let intrman = std::mem::take(&mut self.emu.intrman);
            let _ = intrman.dispatch_interrupt(irq, &mut *self);
            // A handler must not modify intrman during the interrupt;
            // otherwise merge here.
            let fresh = std::mem::replace(&mut self.emu.intrman, intrman);
            let _ = fresh;
        }
        self.emu.servicing_dma = false;
    }

    fn service_pending_callbacks(&mut self) {
        if self.emu.servicing_cb || self.emu.pending_cb.is_empty() {
            return;
        }
        let now = self.emu.total_cycles;
        let mut due: Vec<ScheduledCallback> = Vec::new();
        loop {
            let key = match self.emu.pending_cb.keys().next() {
                Some(k) if k.0 <= now => *k,
                _ => break,
            };
            if let Some(cb) = self.emu.pending_cb.remove(&key) {
                due.push(cb);
            }
        }
        if due.is_empty() {
            return;
        }
        self.emu.servicing_cb = true;
        for cb in due {
            if cb.function != 0 {
                let _ = self.call_function(cb.function, cb.a0, cb.a1, 0, 0, cb.gp, BUDGET_CALLBACK);
            }
        }
        self.emu.servicing_cb = false;
    }

    fn run_cycles(&mut self, cycles: u64) {
        let target = self.emu.total_cycles + cycles;
        while self.emu.total_cycles < target {
            let t0 = self.emu.total_cycles;
            self.service_pending_dma();
            self.service_pending_callbacks();
            self.service_timers();
            self.emu.drain_spu_events();
            let now = self.emu.total_cycles;
            let next = self.emu.kernel.begin_next_ready(now);
            match next {
                None => {
                    let mut next_wake = self.emu.kernel.next_wake_cycle(target);
                    for (_, &c) in self.emu.pending_dma.iter() {
                        next_wake = next_wake.min(c);
                    }
                    if let Some(k) = self.emu.pending_cb.keys().next() {
                        next_wake = next_wake.min(k.0);
                    }
                    next_wake = self.emu.timrman.next_event_cycle(next_wake);
                    self.emu.total_cycles = (self.emu.total_cycles + 1).max(target.min(next_wake));
                }
                Some((id, mut cpu)) => {
                    let before = self.emu.total_cycles;
                    let slice = (K_DEFAULT_SLICE as u64).min(target - self.emu.total_cycles) as u32;
                    self.emu.active_sp = cpu.gpr[29];
                    self.run_cpu(&mut cpu, slice.max(1));
                    self.emu.kernel.end_timeslice(id, cpu, K_THREAD_RETURN_SENTINEL, &mut self.emu.mem);
                    if self.emu.total_cycles == before {
                        self.emu.total_cycles += 1;
                    }
                }
            }
            let elapsed = self.emu.total_cycles - t0;
            self.emu.spu2.advance_cycles(elapsed, &self.emu.mem);
            self.emu.drain_spu_events();
        }
    }

    fn service_timers(&mut self) {
        let now = self.emu.total_cycles;
        let mut t = std::mem::take(&mut self.emu.timrman);
        t.service_due(now, &mut *self);
        self.emu.timrman = t;
    }
}

/// FFX_IOP_PEEK=0xADDR,0xADDR,...: prints these words of the IOP RAM every
/// 1000 off-thread waits (diagnostic of a wait that never ends).
fn peek_log(mem: &IopMemory, waits: u64, cycles: u64) {
    use std::sync::OnceLock;
    static ADDRS: OnceLock<Vec<u32>> = OnceLock::new();
    let addrs = ADDRS.get_or_init(|| {
        std::env::var("FFX_IOP_PEEK")
            .map(|v| v.split(',').filter_map(|a| u32::from_str_radix(a.trim().trim_start_matches("0x"), 16).ok()).collect())
            .unwrap_or_default()
    });
    if addrs.is_empty() {
        return;
    }
    let vals: Vec<String> = addrs.iter().map(|&a| format!("[0x{a:x}]=0x{:x}", mem.read32(a))).collect();
    eprintln!("IOP-PEEK wait={waits} cycles={cycles} {}", vals.join(" "));
}

/// `FFX_IOP_INTERP_HIST=1`: histogram of the IOP PCs still executed by the
/// interpreter (non-recompiled code), printed by `interp_hist_dump`.
fn interp_hist_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("FFX_IOP_INTERP_HIST").is_some())
}

static INTERP_HIST: std::sync::Mutex<Option<std::collections::HashMap<u32, u64>>> = std::sync::Mutex::new(None);

fn interp_hist_note(pc: u32) {
    if let Ok(mut g) = INTERP_HIST.lock() {
        *g.get_or_insert_with(Default::default).entry(pc).or_insert(0) += 1;
    }
}

/// Prints the 25 most frequent PCs (zone per step of 0x100 bytes).
pub fn interp_hist_dump() {
    if !interp_hist_on() {
        return;
    }
    if let Ok(g) = INTERP_HIST.lock() {
        if let Some(h) = g.as_ref() {
            let mut zones: std::collections::HashMap<u32, u64> = Default::default();
            for (pc, n) in h {
                *zones.entry(pc & !0xff).or_insert(0) += n;
            }
            let mut v: Vec<_> = zones.into_iter().collect();
            v.sort_by(|a, b| b.1.cmp(&a.1));
            for (z, n) in v.iter().take(25) {
                eprintln!("IOP-INTERP zone=0x{z:08x} instr={n}");
            }
        }
    }
}

// ------------------------------------------------------------ IOP snapshot
// "IOPE" block of the .ffxsnap: the whole state of the emulated IOP except the SPU2 (IOP RAM,
// threads/semaphores/flags, RPC servers, export tables, loaded modules,
// pending callbacks and DMA, timers, interrupts, cdvd, ioman). The
// pending SPU2 events are also here (the SPU2 block does not carry them).
impl IopEmulator {
    pub fn snap_write(&self, w: &mut crate::snapshot::W) {
        self.mem.snap_write(w);
        self.kernel.snap_write(w);
        self.imports.snap_write(w);
        self.rpc.snap_write(w);
        self.cdvd.snap_write(w);
        self.intrman.snap_write(w);
        self.timrman.snap_write(w);
        self.ioman.snap_write(w);
        w.u64(self.libsd.calls);
        w.usize(self.modules.len());
        for (k, m) in self.modules.iter() {
            w.i32(*k);
            w.i32(m.id);
            w.opt_str(Some(&m.path));
            w.opt_str(Some(&m.name));
            w.u32(m.base);
            w.u32(m.size);
            w.u32(m.entry);
            w.u32(m.gp);
            w.bool(m.resident);
        }
        w.usize(self.pending_dma.len());
        for (k, v) in self.pending_dma.iter() {
            w.i32(*k);
            w.u64(*v);
        }
        w.usize(self.pending_cb.len());
        for ((a, b), c) in self.pending_cb.iter() {
            w.u64(*a);
            w.u64(*b);
            w.u32(c.function);
            w.u32(c.gp);
            w.u32(c.a0);
            w.u32(c.a1);
        }
        w.u64(self.cb_seq);
        w.i32(self.next_module_id);
        w.u32(self.module_cursor);
        w.u64(self.total_cycles);
        w.u64(self.total_instructions);
        w.u64(self.ee_cycle_carry);
        w.u32(self.active_sp);
        w.bool(self.servicing_dma);
        w.bool(self.servicing_cb);
        w.u32(self.call_depth);
        w.u32(self.offthread_depth);
        w.u64(self.nested_instructions);
        w.u64(self.stat_offthread_waits);
        w.u64(self.stat_offthread_giveups);
        w.u64(self.offthread_deadline);
        w.u64(self.stat_aot_instructions);
        for (a, b) in [self.secr_mc_command, self.secr_mc_devid, self.check_kelf_path] {
            w.u32(a);
            w.u32(b);
        }
        w.usize(self.spu2.events.len());
        for e in self.spu2.events.iter() {
            w.u32(e.function);
            w.u32(e.gp);
            w.u32(e.a0);
            w.u32(e.a1);
        }
    }

    pub fn snap_read(&mut self, r: &mut crate::snapshot::R) -> std::io::Result<()> {
        self.mem.snap_read(r)?;
        self.kernel.snap_read(r)?;
        self.imports.snap_read(r)?;
        self.rpc.snap_read(r)?;
        self.cdvd.snap_read(r)?;
        self.intrman.snap_read(r)?;
        self.timrman.snap_read(r)?;
        self.ioman.snap_read(r)?;
        self.libsd.calls = r.u64()?;
        self.modules.clear();
        let n = r.usize()?;
        for _ in 0..n {
            let k = r.i32()?;
            let m = Module {
                id: r.i32()?,
                path: r.opt_str()?.unwrap_or_default(),
                name: r.opt_str()?.unwrap_or_default(),
                base: r.u32()?,
                size: r.u32()?,
                entry: r.u32()?,
                gp: r.u32()?,
                resident: r.bool()?,
            };
            self.modules.insert(k, m);
        }
        self.pending_dma.clear();
        let n = r.usize()?;
        for _ in 0..n {
            let k = r.i32()?;
            let v = r.u64()?;
            self.pending_dma.insert(k, v);
        }
        self.pending_cb.clear();
        let n = r.usize()?;
        for _ in 0..n {
            let a = r.u64()?;
            let b = r.u64()?;
            let c = ScheduledCallback { function: r.u32()?, gp: r.u32()?, a0: r.u32()?, a1: r.u32()? };
            self.pending_cb.insert((a, b), c);
        }
        self.cb_seq = r.u64()?;
        self.next_module_id = r.i32()?;
        self.module_cursor = r.u32()?;
        self.total_cycles = r.u64()?;
        self.total_instructions = r.u64()?;
        self.ee_cycle_carry = r.u64()?;
        self.active_sp = r.u32()?;
        self.servicing_dma = r.bool()?;
        self.servicing_cb = r.bool()?;
        self.call_depth = r.u32()?;
        self.offthread_depth = r.u32()?;
        self.nested_instructions = r.u64()?;
        self.stat_offthread_waits = r.u64()?;
        self.stat_offthread_giveups = r.u64()?;
        self.offthread_deadline = r.u64()?;
        self.stat_aot_instructions = r.u64()?;
        self.secr_mc_command = (r.u32()?, r.u32()?);
        self.secr_mc_devid = (r.u32()?, r.u32()?);
        self.check_kelf_path = (r.u32()?, r.u32()?);
        self.spu2.events.clear();
        let n = r.usize()?;
        for _ in 0..n {
            self.spu2.events.push(super::spu2::SpuEvent { function: r.u32()?, gp: r.u32()?, a0: r.u32()?, a1: r.u32()?, delay_value: 32 });
        }
        // Recompiled code: reactivated if the restored RAM contains the translated code.
        self.aot = Default::default();
        for name in self.aot.refresh(&self.mem) {
            eprintln!("IOP-AOT active (instant): {name}");
        }
        Ok(())
    }
}
