//! Minimal IOP kernel: threads, semaphores, event flags.
//!
//! Port of `ps2xIOP/src/emulator/core/iop_kernel.cpp` (ps2recomp,
//! GPL-3.0-or-later). Architecture differences from the C++:
//! - the kernel keeps no reference to the memory: the functions that need it
//!   receive `mem: &mut IopMemory`;
//! - the CPU of the current thread is TAKEN OUT of the thread table during its
//!   execution (`begin_next_ready` returns it, `end_timeslice` puts it back);
//! - deferred memory writes (result of a WaitEventFlag woken up from
//!   `set_internal_event_flag`, which has no access to the memory) are stacked in
//!   `pending_writes` and applied by `flush_pending_writes`.

use std::collections::BTreeMap;

use super::cpu::IopCpuState;
use super::memory::IopMemory;
use super::{K_IOP_CLOCK_HZ, K_STACK_GUARD_BYTES};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IopThreadState {
    Dormant,
    Ready,
    Running,
    Sleep,
    Delay,
    Semaphore,
    EventFlag,
    Suspended,
    Dead,
}

#[derive(Clone, Debug)]
pub struct IopThread {
    pub id: i32,
    pub state: IopThreadState,
    pub cpu: IopCpuState,
    pub entry: u32,
    pub stack_base: u32,
    pub stack_size: u32,
    pub priority: u32,
    pub initial_priority: u32,
    pub option: u32,
    pub attr: u32,
    pub wake_cycle: u64,
    pub wait_id: i32,
    pub wait_bits: u32,
    pub wait_mode: u32,
    pub wait_result_address: u32,
    pub wakeup_count: i32,
}

impl Default for IopThread {
    fn default() -> Self {
        IopThread {
            id: 0,
            state: IopThreadState::Dormant,
            cpu: IopCpuState::default(),
            entry: 0,
            stack_base: 0,
            stack_size: 0,
            priority: 0x40,
            initial_priority: 0x40,
            option: 0,
            attr: 0,
            wake_cycle: 0,
            wait_id: 0,
            wait_bits: 0,
            wait_mode: 0,
            wait_result_address: 0,
            wakeup_count: 0,
        }
    }
}

#[derive(Clone, Debug, Default)]
struct Semaphore {
    id: i32,
    attr: u32,
    option: u32,
    current: i32,
    maximum: i32,
}

#[derive(Clone, Debug, Default)]
struct EventFlag {
    id: i32,
    bits: u32,
    attr: u32,
    option: u32,
}

fn align_up(value: u32, alignment: u32) -> u32 {
    if alignment <= 1 {
        return value;
    }
    let mask = alignment - 1;
    value.wrapping_add(mask) & !mask
}

fn event_satisfied(event_bits: u32, bits: u32, mode: u32) -> bool {
    if bits == 0 {
        return false;
    }
    if mode & 1 != 0 {
        event_bits & bits != 0
    } else {
        event_bits & bits == bits
    }
}

#[derive(Default)]
pub struct IopKernel {
    threads: BTreeMap<i32, IopThread>,
    semaphores: BTreeMap<i32, Semaphore>,
    event_flags: BTreeMap<i32, EventFlag>,
    next_thread_id: u32,
    next_semaphore_id: u32,
    next_event_flag_id: u32,
    /// Identifier of the thread whose CPU is currently running.
    current: Option<i32>,
    /// Memory writes to apply (address, value).
    pending_writes: Vec<(u32, u32)>,
}

impl IopKernel {
    pub fn new() -> Self {
        let mut k = IopKernel::default();
        k.reset();
        k
    }

    pub fn reset(&mut self) {
        self.threads.clear();
        self.semaphores.clear();
        self.event_flags.clear();
        self.next_thread_id = 1;
        self.next_semaphore_id = 1;
        self.next_event_flag_id = 1;
        self.current = None;
        self.pending_writes.clear();
    }

    pub fn thread_count(&self) -> usize {
        self.threads.len()
    }

    /// Identifier of the current thread (0 if there is none).
    pub fn current_thread_id(&self) -> i32 {
        self.current.unwrap_or(0)
    }

    /// Is an IOP thread currently running? False during a synchronous call
    /// outside a thread (RPC handler, callback, module start).
    pub fn has_current(&self) -> bool {
        self.current.is_some()
    }

    /// Current count of the semaphore `id` (`None` if it does not exist).
    pub fn sema_count(&self, id: i32) -> Option<i32> {
        self.semaphores.get(&id).map(|s| s.current)
    }

    /// Applies the deferred memory writes.
    pub fn flush_pending_writes(&mut self, mem: &mut IopMemory) {
        if self.pending_writes.is_empty() {
            return;
        }
        for (address, value) in self.pending_writes.drain(..) {
            mem.write32(address, value);
        }
    }

    fn current_thread_mut(&mut self) -> Option<&mut IopThread> {
        match self.current {
            Some(id) => self.threads.get_mut(&id),
            None => None,
        }
    }

    // -----------------------------------------------------------------------
    // thbase
    // -----------------------------------------------------------------------

    pub fn dispatch_thread_import(
        &mut self,
        ordinal: u16,
        cpu: &mut IopCpuState,
        mem: &mut IopMemory,
        current_cycle: u64,
    ) -> bool {
        match ordinal {
            4 => {
                // CreateThread
                let descriptor = cpu.gpr[4];
                let mut thread = IopThread::default();
                thread.id = self.next_thread_id as i32;
                self.next_thread_id += 1;
                thread.attr = mem.read32(descriptor);
                thread.option = mem.read32(descriptor.wrapping_add(4));
                thread.entry = mem.read32(descriptor.wrapping_add(8));
                thread.stack_size = mem.read32(descriptor.wrapping_add(12)).max(0x100);
                thread.priority = mem.read32(descriptor.wrapping_add(16)).clamp(1, 126);
                thread.initial_priority = thread.priority;
                thread.stack_base = mem.allocate(thread.stack_size.wrapping_add(K_STACK_GUARD_BYTES), 16, None);
                if thread.stack_base == 0 {
                    cpu.gpr[2] = (-400i32) as u32;
                    return true;
                }
                let id = thread.id;
                self.threads.insert(id, thread);
                cpu.gpr[2] = id as u32;
                true
            }
            5 => {
                // DeleteThread
                let id = cpu.gpr[4] as i32;
                match self.threads.remove(&id) {
                    None => cpu.gpr[2] = (-1i32) as u32,
                    Some(t) => {
                        if t.stack_base != 0 {
                            let _ = mem.free_allocation(t.stack_base);
                        }
                        cpu.gpr[2] = 0;
                    }
                }
                true
            }
            6 | 7 => {
                // StartThread / StartThreadArgs
                let id = cpu.gpr[4] as i32;
                match self.threads.get_mut(&id) {
                    None => cpu.gpr[2] = (-1i32) as u32,
                    Some(thread) => {
                        thread.cpu = IopCpuState::default();
                        thread.cpu.pc = thread.entry;
                        thread.cpu.gpr[4] = cpu.gpr[5];
                        thread.cpu.gpr[5] = if ordinal == 7 { cpu.gpr[6] } else { 0 };
                        thread.cpu.gpr[28] = cpu.gpr[28];
                        thread.cpu.gpr[29] =
                            align_up(thread.stack_base.wrapping_add(thread.stack_size), 16).wrapping_sub(16);
                        thread.cpu.gpr[31] = super::K_THREAD_RETURN_SENTINEL;
                        thread.state = IopThreadState::Ready;
                        cpu.gpr[2] = 0;
                    }
                }
                true
            }
            8 | 9 => {
                // ExitThread / ExitDeleteThread
                if let Some(t) = self.current_thread_mut() {
                    t.state = if ordinal == 9 { IopThreadState::Dead } else { IopThreadState::Dormant };
                    cpu.stopped = true;
                    cpu.yielded = true;
                }
                cpu.gpr[2] = 0;
                true
            }
            10 | 11 => {
                // TerminateThread
                let id = cpu.gpr[4] as i32;
                match self.threads.get_mut(&id) {
                    None => cpu.gpr[2] = (-1i32) as u32,
                    Some(t) => {
                        t.state = IopThreadState::Dormant;
                        cpu.gpr[2] = 0;
                    }
                }
                true
            }
            12 | 13 => {
                cpu.gpr[2] = 0;
                true
            }
            14 | 15 => {
                // ChangeThreadPriority
                let mut id = cpu.gpr[4] as i32;
                if id == 0 {
                    if let Some(c) = self.current {
                        id = c;
                    }
                }
                match self.threads.get_mut(&id) {
                    None => cpu.gpr[2] = (-1i32) as u32,
                    Some(t) => {
                        t.priority = cpu.gpr[5].clamp(1, 126);
                        cpu.gpr[2] = 0;
                    }
                }
                true
            }
            16 | 17 => {
                // RotateThreadReadyQueue: we simply hand back control.
                cpu.gpr[2] = 0;
                cpu.yielded = true;
                true
            }
            18 | 19 => {
                // ReleaseWaitThread
                let id = cpu.gpr[4] as i32;
                match self.threads.get_mut(&id) {
                    None => cpu.gpr[2] = (-1i32) as u32,
                    Some(t) => {
                        if matches!(
                            t.state,
                            IopThreadState::Sleep
                                | IopThreadState::Delay
                                | IopThreadState::Semaphore
                                | IopThreadState::EventFlag
                        ) {
                            t.state = IopThreadState::Ready;
                        }
                        cpu.gpr[2] = 0;
                    }
                }
                true
            }
            20 => {
                cpu.gpr[2] = self.current.unwrap_or(0) as u32;
                true
            }
            21 => {
                cpu.gpr[2] = 0x1000;
                true
            }
            22 | 23 => {
                let ok = self.refer_thread_status(cpu.gpr[4] as i32, cpu.gpr[5], mem);
                cpu.gpr[2] = if ok { 0 } else { (-1i32) as u32 };
                true
            }
            24 => {
                // SleepThread
                let must_sleep = match self.current_thread_mut() {
                    Some(t) if t.wakeup_count > 0 => {
                        t.wakeup_count -= 1;
                        false
                    }
                    Some(_) => true,
                    None => false,
                };
                if must_sleep {
                    self.sleep_current(cpu);
                }
                cpu.gpr[2] = 0;
                true
            }
            25 | 26 => {
                // WakeupThread
                let id = cpu.gpr[4] as i32;
                match self.threads.get_mut(&id) {
                    None => cpu.gpr[2] = (-1i32) as u32,
                    Some(t) => {
                        if t.state == IopThreadState::Sleep {
                            t.state = IopThreadState::Ready;
                        } else {
                            t.wakeup_count += 1;
                        }
                        cpu.gpr[2] = 0;
                    }
                }
                true
            }
            27 | 28 => {
                // CancelWakeupThread
                let id = cpu.gpr[4] as i32;
                match self.threads.get_mut(&id) {
                    None => cpu.gpr[2] = (-1i32) as u32,
                    Some(t) => {
                        let old = t.wakeup_count;
                        t.wakeup_count = 0;
                        cpu.gpr[2] = old as u32;
                    }
                }
                true
            }
            29 | 30 => {
                // SuspendThread
                let id = cpu.gpr[4] as i32;
                let is_current = self.current == Some(id);
                match self.threads.get_mut(&id) {
                    None => cpu.gpr[2] = (-1i32) as u32,
                    Some(t) => {
                        t.state = IopThreadState::Suspended;
                        if is_current {
                            cpu.yielded = true;
                        }
                        cpu.gpr[2] = 0;
                    }
                }
                true
            }
            31 | 32 => {
                // ResumeThread
                let id = cpu.gpr[4] as i32;
                match self.threads.get_mut(&id) {
                    None => cpu.gpr[2] = (-1i32) as u32,
                    Some(t) => {
                        if t.state == IopThreadState::Suspended {
                            t.state = IopThreadState::Ready;
                        }
                        cpu.gpr[2] = 0;
                    }
                }
                true
            }
            33 => {
                // DelayThread (microsecondes)
                if self.current.is_some() {
                    let delay_cycles = (cpu.gpr[4] as u64 * K_IOP_CLOCK_HZ + 999_999) / 1_000_000;
                    self.delay_current_until(current_cycle + delay_cycles.max(1), cpu);
                }
                cpu.gpr[2] = 0;
                true
            }
            34 => {
                // GetSystemTime
                mem.write32(cpu.gpr[4], current_cycle as u32);
                mem.write32(cpu.gpr[4].wrapping_add(4), (current_cycle >> 32) as u32);
                cpu.gpr[2] = 0;
                true
            }
            35..=38 => {
                cpu.gpr[2] = 0;
                true
            }
            39 => {
                // USec2SysClock
                let cycles = (cpu.gpr[4] as u64 * K_IOP_CLOCK_HZ) / 1_000_000;
                mem.write32(cpu.gpr[5], cycles as u32);
                mem.write32(cpu.gpr[5].wrapping_add(4), (cycles >> 32) as u32);
                cpu.gpr[2] = 0;
                true
            }
            40 => {
                // SysClock2USec
                let lo = mem.read32(cpu.gpr[4]) as u64;
                let hi = mem.read32(cpu.gpr[4].wrapping_add(4)) as u64;
                let cycles = lo | (hi << 32);
                let usec = cycles.wrapping_mul(1_000_000) / K_IOP_CLOCK_HZ;
                if cpu.gpr[5] != 0 {
                    mem.write32(cpu.gpr[5], (usec / 1_000_000) as u32);
                }
                if cpu.gpr[6] != 0 {
                    mem.write32(cpu.gpr[6], (usec % 1_000_000) as u32);
                }
                cpu.gpr[2] = 0;
                true
            }
            41 => {
                cpu.gpr[2] = 0;
                true
            }
            _ => false,
        }
    }

    fn refer_thread_status(&mut self, id: i32, out: u32, mem: &mut IopMemory) -> bool {
        let mut id = id;
        if id == 0 {
            if let Some(c) = self.current {
                id = c;
            }
        }
        let Some(thread) = self.threads.get(&id) else { return false };
        if out == 0 {
            return false;
        }
        let status: u32 = match thread.state {
            IopThreadState::Running => 0x01,
            IopThreadState::Ready => 0x02,
            IopThreadState::Sleep | IopThreadState::Delay | IopThreadState::Semaphore | IopThreadState::EventFlag => 0x04,
            IopThreadState::Suspended => 0x08,
            _ => 0x10,
        };
        let wait_type: u32 = match thread.state {
            IopThreadState::Sleep => 1,
            IopThreadState::Delay => 2,
            IopThreadState::Semaphore => 3,
            IopThreadState::EventFlag => 4,
            _ => 0,
        };
        mem.write32(out, thread.attr);
        mem.write32(out.wrapping_add(4), thread.option);
        mem.write32(out.wrapping_add(8), status);
        mem.write32(out.wrapping_add(12), thread.entry);
        mem.write32(out.wrapping_add(16), thread.stack_base);
        mem.write32(out.wrapping_add(20), thread.stack_size);
        mem.write32(out.wrapping_add(24), thread.cpu.gpr[28]);
        mem.write32(out.wrapping_add(28), thread.initial_priority);
        mem.write32(out.wrapping_add(32), thread.priority);
        mem.write32(out.wrapping_add(36), wait_type);
        mem.write32(out.wrapping_add(40), thread.wait_id as u32);
        mem.write32(out.wrapping_add(44), thread.wakeup_count as u32);
        true
    }

    // -----------------------------------------------------------------------
    // thsemap
    // -----------------------------------------------------------------------

    pub fn dispatch_semaphore_import(&mut self, ordinal: u16, cpu: &mut IopCpuState, mem: &mut IopMemory) -> bool {
        match ordinal {
            4 => {
                let d = cpu.gpr[4];
                let sem = Semaphore {
                    id: self.next_semaphore_id as i32,
                    attr: mem.read32(d),
                    option: mem.read32(d.wrapping_add(4)),
                    current: mem.read32(d.wrapping_add(8)) as i32,
                    maximum: (mem.read32(d.wrapping_add(12)) as i32).max(1),
                };
                self.next_semaphore_id += 1;
                cpu.gpr[2] = sem.id as u32;
                self.semaphores.insert(sem.id, sem);
                true
            }
            5 => {
                let ok = self.semaphores.remove(&(cpu.gpr[4] as i32)).is_some();
                cpu.gpr[2] = if ok { 0 } else { (-1i32) as u32 };
                true
            }
            6 | 7 => {
                // SignalSema
                let id = cpu.gpr[4] as i32;
                match self.semaphores.get_mut(&id) {
                    None => cpu.gpr[2] = (-1i32) as u32,
                    Some(s) => {
                        if s.current < s.maximum {
                            s.current += 1;
                        }
                        self.wake_one_semaphore(id);
                        cpu.gpr[2] = 0;
                    }
                }
                true
            }
            8 | 9 => {
                // WaitSema / PollSema
                let id = cpu.gpr[4] as i32;
                let has_current = self.current.is_some();
                // 0 = acquired, 1 = Poll failed, 2 = block, 3 = off thread, 4 = unknown
                let outcome: u8 = match self.semaphores.get_mut(&id) {
                    None => 4,
                    Some(s) => {
                        if s.current > 0 {
                            s.current -= 1;
                            0
                        } else if ordinal == 9 {
                            1
                        } else if has_current {
                            2
                        } else {
                            3
                        }
                    }
                };
                match outcome {
                    0 | 3 => cpu.gpr[2] = 0, // off thread: the reference leaves v0, we return "success"
                    1 => cpu.gpr[2] = (-419i32) as u32,
                    2 => {
                        if let Some(t) = self.current_thread_mut() {
                            t.state = IopThreadState::Semaphore;
                            t.wait_id = id;
                        }
                        cpu.yielded = true;
                        cpu.gpr[2] = 0;
                    }
                    _ => cpu.gpr[2] = (-1i32) as u32,
                }
                true
            }
            11 | 12 => {
                // ReferSemaStatus
                let id = cpu.gpr[4] as i32;
                let Some(s) = self.semaphores.get(&id) else {
                    cpu.gpr[2] = (-1i32) as u32;
                    return true;
                };
                let out = cpu.gpr[5];
                if out != 0 {
                    mem.write32(out, s.attr);
                    mem.write32(out.wrapping_add(4), s.option);
                    mem.write32(out.wrapping_add(8), 0);
                    mem.write32(out.wrapping_add(12), s.maximum as u32);
                    mem.write32(out.wrapping_add(16), s.current as u32);
                    let waiters = self
                        .threads
                        .values()
                        .filter(|t| t.state == IopThreadState::Semaphore && t.wait_id == id)
                        .count() as u32;
                    mem.write32(out.wrapping_add(20), waiters);
                }
                cpu.gpr[2] = 0;
                true
            }
            _ => false,
        }
    }

    fn wake_one_semaphore(&mut self, id: i32) {
        let mut best: Option<(u32, i32)> = None; // (priority, thread id)
        for (tid, t) in self.threads.iter() {
            if t.state != IopThreadState::Semaphore || t.wait_id != id {
                continue;
            }
            match best {
                None => best = Some((t.priority, *tid)),
                Some((p, _)) if t.priority < p => best = Some((t.priority, *tid)),
                _ => {}
            }
        }
        if let (Some((_, tid)), Some(sem)) = (best, self.semaphores.get_mut(&id)) {
            if sem.current > 0 {
                sem.current -= 1;
                if let Some(t) = self.threads.get_mut(&tid) {
                    t.state = IopThreadState::Ready;
                    t.wait_id = 0;
                }
            }
        }
    }

    // -----------------------------------------------------------------------
    // thevent
    // -----------------------------------------------------------------------

    fn wake_event_waiters(&mut self, event_id: i32) {
        let Some(event) = self.event_flags.get_mut(&event_id) else { return };
        for t in self.threads.values_mut() {
            if t.state != IopThreadState::EventFlag || t.wait_id != event_id {
                continue;
            }
            if !event_satisfied(event.bits, t.wait_bits, t.wait_mode) {
                continue;
            }
            if t.wait_result_address != 0 {
                self.pending_writes.push((t.wait_result_address, event.bits));
            }
            t.cpu.gpr[2] = 0;
            if t.wait_mode & 0x10 != 0 {
                event.bits = 0;
            }
            t.state = IopThreadState::Ready;
            t.wait_id = 0;
            t.wait_bits = 0;
            t.wait_mode = 0;
            t.wait_result_address = 0;
            if event.bits == 0 {
                break;
            }
        }
    }

    pub fn create_internal_event_flag(&mut self, attr: u32, option: u32, bits: u32) -> i32 {
        let id = self.next_event_flag_id as i32;
        self.next_event_flag_id += 1;
        self.event_flags.insert(id, EventFlag { id, bits, attr, option });
        id
    }

    pub fn set_internal_event_flag(&mut self, id: i32, bits: u32) -> bool {
        match self.event_flags.get_mut(&id) {
            None => false,
            Some(e) => {
                e.bits |= bits;
                self.wake_event_waiters(id);
                true
            }
        }
    }

    pub fn dispatch_event_import(&mut self, ordinal: u16, cpu: &mut IopCpuState, mem: &mut IopMemory) -> bool {
        match ordinal {
            4 => {
                let d = cpu.gpr[4];
                let id = self.create_internal_event_flag(
                    mem.read32(d),
                    mem.read32(d.wrapping_add(4)),
                    mem.read32(d.wrapping_add(8)),
                );
                cpu.gpr[2] = id as u32;
                true
            }
            5 => {
                let id = cpu.gpr[4] as i32;
                if self.event_flags.remove(&id).is_none() {
                    cpu.gpr[2] = (-1i32) as u32;
                    return true;
                }
                for t in self.threads.values_mut() {
                    if t.state == IopThreadState::EventFlag && t.wait_id == id {
                        t.state = IopThreadState::Ready;
                        t.wait_id = 0;
                        t.cpu.gpr[2] = (-1i32) as u32;
                    }
                }
                cpu.gpr[2] = 0;
                true
            }
            6 | 7 => {
                let ok = self.set_internal_event_flag(cpu.gpr[4] as i32, cpu.gpr[5]);
                cpu.gpr[2] = if ok { 0 } else { (-1i32) as u32 };
                self.flush_pending_writes(mem);
                true
            }
            8 | 9 => {
                // ClearEventFlag: the callers pass ~bits to clear.
                match self.event_flags.get_mut(&(cpu.gpr[4] as i32)) {
                    None => cpu.gpr[2] = (-1i32) as u32,
                    Some(e) => {
                        e.bits &= cpu.gpr[5];
                        cpu.gpr[2] = 0;
                    }
                }
                true
            }
            10 | 11 => {
                // WaitEventFlag / PollEventFlag
                let id = cpu.gpr[4] as i32;
                let bits = cpu.gpr[5];
                let mode = cpu.gpr[6];
                let result_addr = cpu.gpr[7];
                let has_current = self.current.is_some();
                let Some(e) = self.event_flags.get_mut(&id) else {
                    cpu.gpr[2] = (-1i32) as u32;
                    return true;
                };
                if event_satisfied(e.bits, bits, mode) {
                    if result_addr != 0 {
                        mem.write32(result_addr, e.bits);
                    }
                    if mode & 0x10 != 0 {
                        e.bits = 0;
                    }
                    cpu.gpr[2] = 0;
                } else if ordinal == 11 {
                    cpu.gpr[2] = (-418i32) as u32;
                } else if has_current {
                    let eid = e.id;
                    if let Some(t) = self.current_thread_mut() {
                        t.state = IopThreadState::EventFlag;
                        t.wait_id = eid;
                        t.wait_bits = bits;
                        t.wait_mode = mode;
                        t.wait_result_address = result_addr;
                    }
                    cpu.gpr[2] = 0;
                    cpu.yielded = true;
                } else {
                    cpu.gpr[2] = (-418i32) as u32;
                }
                true
            }
            13 | 14 => {
                // ReferEventFlagStatus
                let id = cpu.gpr[4] as i32;
                let Some(e) = self.event_flags.get(&id) else {
                    cpu.gpr[2] = (-1i32) as u32;
                    return true;
                };
                let out = cpu.gpr[5];
                if out != 0 {
                    let waiters = self
                        .threads
                        .values()
                        .filter(|t| t.state == IopThreadState::EventFlag && t.wait_id == e.id)
                        .count() as u32;
                    mem.write32(out, e.attr);
                    mem.write32(out.wrapping_add(4), e.option);
                    mem.write32(out.wrapping_add(8), e.bits);
                    mem.write32(out.wrapping_add(12), e.bits);
                    mem.write32(out.wrapping_add(16), waiters);
                }
                cpu.gpr[2] = 0;
                true
            }
            _ => false,
        }
    }

    // -----------------------------------------------------------------------
    // Ordonnancement
    // -----------------------------------------------------------------------

    pub fn sleep_current(&mut self, cpu: &mut IopCpuState) {
        if let Some(t) = self.current_thread_mut() {
            t.state = IopThreadState::Sleep;
            cpu.yielded = true;
        }
    }

    pub fn delay_current_until(&mut self, wake_cycle: u64, cpu: &mut IopCpuState) {
        if let Some(t) = self.current_thread_mut() {
            t.wake_cycle = wake_cycle;
            t.state = IopThreadState::Delay;
            cpu.yielded = true;
        }
    }

    /// Chooses the next ready thread (highest priority = smallest number,
    /// then smallest identifier). Returns (id, CPU); the CPU is taken out of the
    /// thread until `end_timeslice`.
    pub fn begin_next_ready(&mut self, current_cycle: u64) -> Option<(i32, IopCpuState)> {
        for t in self.threads.values_mut() {
            if t.state == IopThreadState::Delay && t.wake_cycle <= current_cycle {
                t.state = IopThreadState::Ready;
            }
        }
        let mut next: Option<(u32, i32)> = None;
        for (id, t) in self.threads.iter() {
            if t.state != IopThreadState::Ready {
                continue;
            }
            match next {
                None => next = Some((t.priority, *id)),
                Some((p, nid)) => {
                    if t.priority < p || (t.priority == p && *id < nid) {
                        next = Some((t.priority, *id));
                    }
                }
            }
        }
        let (_, id) = next?;
        let t = self.threads.get_mut(&id)?;
        self.current = Some(id);
        t.state = IopThreadState::Running;
        let mut cpu = std::mem::take(&mut t.cpu);
        cpu.stopped = false;
        cpu.yielded = false;
        Some((id, cpu))
    }

    pub fn next_wake_cycle(&self, fallback: u64) -> u64 {
        let mut next = fallback;
        for t in self.threads.values() {
            if t.state == IopThreadState::Delay {
                next = next.min(t.wake_cycle);
            }
        }
        next
    }

    /// End of timeslice: puts the CPU back into the thread and updates its state.
    pub fn end_timeslice(&mut self, id: i32, cpu: IopCpuState, return_sentinel: u32, mem: &mut IopMemory) {
        let mut dead_value = false;
        if let Some(t) = self.threads.get_mut(&id) {
            let done = cpu.pc == return_sentinel || cpu.stopped;
            t.cpu = cpu;
            if done {
                // A Dead thread (ExitDeleteThread) stays so: cleaned up below.
                if t.state != IopThreadState::Dead {
                    t.state = IopThreadState::Dormant;
                }
            } else if t.state == IopThreadState::Running {
                t.state = IopThreadState::Ready;
            }
            dead_value = t.state == IopThreadState::Dead;
        }
        self.current = None;
        // Only the current thread can be dead here (ExitDeleteThread): no need to re-read all of them at each slice.
        if dead_value {
            self.cleanup_dead_threads(mem);
        }
    }

    pub fn cleanup_dead_threads(&mut self, mem: &mut IopMemory) {
        let dead: Vec<i32> = self
            .threads
            .iter()
            .filter(|(_, t)| t.state == IopThreadState::Dead)
            .map(|(id, _)| *id)
            .collect();
        for id in dead {
            if let Some(t) = self.threads.remove(&id) {
                if t.stack_base != 0 {
                    let _ = mem.free_allocation(t.stack_base);
                }
            }
        }
    }

    pub fn terminate_threads_in_range(&mut self, base: u32, size: u32) {
        for t in self.threads.values_mut() {
            let pc = IopMemory::physical_address(t.cpu.pc);
            if pc >= base && pc < base.wrapping_add(size) {
                t.state = IopThreadState::Dead;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_thread(k: &mut IopKernel, mem: &mut IopMemory, entry: u32, prio: u32) -> i32 {
        let d = 0x1000u32;
        mem.write32(d, 0);
        mem.write32(d + 4, 0);
        mem.write32(d + 8, entry);
        mem.write32(d + 12, 0x400);
        mem.write32(d + 16, prio);
        let mut cpu = IopCpuState::default();
        cpu.gpr[4] = d;
        assert!(k.dispatch_thread_import(4, &mut cpu, mem, 0));
        let id = cpu.gpr[2] as i32;
        assert!(id > 0);
        let mut c2 = IopCpuState::default();
        c2.gpr[4] = id as u32;
        assert!(k.dispatch_thread_import(6, &mut c2, mem, 0));
        id
    }

    #[test]
    fn priority_order() {
        let mut k = IopKernel::new();
        let mut mem = IopMemory::new();
        let a = make_thread(&mut k, &mut mem, 0x2000, 50);
        let b = make_thread(&mut k, &mut mem, 0x3000, 10);
        let (id, cpu) = k.begin_next_ready(0).unwrap();
        assert_eq!(id, b);
        assert_eq!(cpu.pc, 0x3000);
        k.end_timeslice(id, cpu, 0x1FFF_FF00, &mut mem);
        let (id2, _) = k.begin_next_ready(0).unwrap();
        assert_eq!(id2, b); // same higher priority, always ready
        let _ = a;
    }

    #[test]
    fn semaphore_wait_signal() {
        let mut k = IopKernel::new();
        let mut mem = IopMemory::new();
        let _t = make_thread(&mut k, &mut mem, 0x2000, 20);
        mem.write32(0x1100, 0);
        mem.write32(0x1104, 0);
        mem.write32(0x1108, 0); // initial
        mem.write32(0x110C, 4); // max
        let mut cpu = IopCpuState::default();
        cpu.gpr[4] = 0x1100;
        assert!(k.dispatch_semaphore_import(4, &mut cpu, &mut mem));
        let sid = cpu.gpr[2];
        let (tid, mut tcpu) = k.begin_next_ready(0).unwrap();
        tcpu.gpr[4] = sid;
        assert!(k.dispatch_semaphore_import(8, &mut tcpu, &mut mem));
        assert!(tcpu.yielded);
        k.end_timeslice(tid, tcpu, 0x1FFF_FF00, &mut mem);
        assert!(k.begin_next_ready(0).is_none());
        let mut sc = IopCpuState::default();
        sc.gpr[4] = sid;
        assert!(k.dispatch_semaphore_import(6, &mut sc, &mut mem));
        assert!(k.begin_next_ready(0).is_some());
    }
}

// ------------------------------------------------------------ IOP instant
fn thread_state_code(s: IopThreadState) -> u8 {
    match s {
        IopThreadState::Dormant => 0,
        IopThreadState::Ready => 1,
        IopThreadState::Running => 2,
        IopThreadState::Sleep => 3,
        IopThreadState::Delay => 4,
        IopThreadState::Semaphore => 5,
        IopThreadState::EventFlag => 6,
        IopThreadState::Suspended => 7,
        IopThreadState::Dead => 8,
    }
}

fn thread_state_from(c: u8) -> std::io::Result<IopThreadState> {
    Ok(match c {
        0 => IopThreadState::Dormant,
        1 => IopThreadState::Ready,
        2 => IopThreadState::Running,
        3 => IopThreadState::Sleep,
        4 => IopThreadState::Delay,
        5 => IopThreadState::Semaphore,
        6 => IopThreadState::EventFlag,
        7 => IopThreadState::Suspended,
        8 => IopThreadState::Dead,
        _ => return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "unknown IOP thread state")),
    })
}

impl IopKernel {
    pub fn snap_write(&self, w: &mut crate::snapshot::W) {
        w.usize(self.threads.len());
        for (id, t) in self.threads.iter() {
            w.i32(*id);
            w.i32(t.id);
            w.u8(thread_state_code(t.state));
            t.cpu.snap_write(w);
            w.u32(t.entry);
            w.u32(t.stack_base);
            w.u32(t.stack_size);
            w.u32(t.priority);
            w.u32(t.initial_priority);
            w.u32(t.option);
            w.u32(t.attr);
            w.u64(t.wake_cycle);
            w.i32(t.wait_id);
            w.u32(t.wait_bits);
            w.u32(t.wait_mode);
            w.u32(t.wait_result_address);
            w.i32(t.wakeup_count);
        }
        w.usize(self.semaphores.len());
        for (id, s) in self.semaphores.iter() {
            w.i32(*id);
            w.i32(s.id);
            w.u32(s.attr);
            w.u32(s.option);
            w.i32(s.current);
            w.i32(s.maximum);
        }
        w.usize(self.event_flags.len());
        for (id, e) in self.event_flags.iter() {
            w.i32(*id);
            w.i32(e.id);
            w.u32(e.bits);
            w.u32(e.attr);
            w.u32(e.option);
        }
        w.u32(self.next_thread_id);
        w.u32(self.next_semaphore_id);
        w.u32(self.next_event_flag_id);
        w.opt_i32(self.current);
        w.usize(self.pending_writes.len());
        for (a, v) in self.pending_writes.iter() {
            w.u32(*a);
            w.u32(*v);
        }
    }

    pub fn snap_read(&mut self, r: &mut crate::snapshot::R) -> std::io::Result<()> {
        self.reset();
        let n = r.usize()?;
        for _ in 0..n {
            let key = r.i32()?;
            let mut t = IopThread::default();
            t.id = r.i32()?;
            t.state = thread_state_from(r.u8()?)?;
            t.cpu = IopCpuState::snap_read(r)?;
            t.entry = r.u32()?;
            t.stack_base = r.u32()?;
            t.stack_size = r.u32()?;
            t.priority = r.u32()?;
            t.initial_priority = r.u32()?;
            t.option = r.u32()?;
            t.attr = r.u32()?;
            t.wake_cycle = r.u64()?;
            t.wait_id = r.i32()?;
            t.wait_bits = r.u32()?;
            t.wait_mode = r.u32()?;
            t.wait_result_address = r.u32()?;
            t.wakeup_count = r.i32()?;
            self.threads.insert(key, t);
        }
        let n = r.usize()?;
        for _ in 0..n {
            let key = r.i32()?;
            let s = Semaphore { id: r.i32()?, attr: r.u32()?, option: r.u32()?, current: r.i32()?, maximum: r.i32()? };
            self.semaphores.insert(key, s);
        }
        let n = r.usize()?;
        for _ in 0..n {
            let key = r.i32()?;
            let e = EventFlag { id: r.i32()?, bits: r.u32()?, attr: r.u32()?, option: r.u32()? };
            self.event_flags.insert(key, e);
        }
        self.next_thread_id = r.u32()?;
        self.next_semaphore_id = r.u32()?;
        self.next_event_flag_id = r.u32()?;
        self.current = r.opt_i32()?;
        let n = r.usize()?;
        for _ in 0..n {
            let a = r.u32()?;
            let v = r.u32()?;
            self.pending_writes.push((a, v));
        }
        Ok(())
    }
}
