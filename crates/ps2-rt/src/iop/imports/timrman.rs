// Port of ps2xIOP/ps2recomp, GPL-3.0-or-later.
// C++ source: src/emulator/imports/iop_timrman.h and iop_timrman.cpp.
// Deviation: `service_due` first collects the callbacks to launch, then runs them
// (the C++ launches them inside the loop). A callback that modifies another timer
// is only taken into account by the "still running" test before its execution.

//! `timrman` IOP import module: hardware timers (6 counters) and callbacks.

use crate::iop::{IopCpuState, IopSystem, K_IOP_CLOCK_HZ};

const NO_TIMER: i32 = -150;
const ILLEGAL_TIMER_ID: i32 = -151;
const ILLEGAL_SOURCE: i32 = -152;
const ILLEGAL_PRESCALE: i32 = -153;
const TIMER_BUSY: i32 = -154;
const TIMER_NOT_CONFIGURED: i32 = -155;
const TIMER_NOT_RUNNING: i32 = -156;
const ILLEGAL_MODE: i32 = -405;

/// Pixel clock (source 2), in Hz.
const PIXEL_CLOCK_HZ: u64 = 13_500_000;
/// Horizontal clock (source 4), in Hz.
const HLINE_CLOCK_HZ: u64 = 15_734;
/// Safety bound of a timer callback, in instructions. The IOPSOUND sound callback (0x1F188) replays at once all the
/// overdue deadlines: cut at 100 000, it returned an arbitrary register, and 0 stopped the timer forever (no more
/// sound, then the game froze at the next battle waiting for its music).
const CALLBACK_BUDGET: u32 = crate::iop::emulator::BUDGET_CALLBACK;

const TIMER_COUNT: usize = 6;
/// Order of timer allocation (identical to the C++).
const ALLOCATION_ORDER: [usize; TIMER_COUNT] = [2, 5, 4, 3, 0, 1];
const ADDRESSES: [u32; TIMER_COUNT] = [
    0xBF80_1100,
    0xBF80_1110,
    0xBF80_1120,
    0xBF80_1480,
    0xBF80_1490,
    0xBF80_14A0,
];
const SOURCES: [u8; TIMER_COUNT] = [0x0B, 0x0D, 0x01, 0x05, 0x01, 0x01];
const WIDTHS: [u8; TIMER_COUNT] = [16, 16, 16, 32, 32, 32];
const MAX_PRESCALES: [u16; TIMER_COUNT] = [1, 1, 8, 1, 256, 256];
const IRQS: [u8; TIMER_COUNT] = [4, 5, 6, 14, 15, 16];

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Callback {
    function: u32,
    common: u32,
    gp: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Timer {
    address: u32,
    sources: u8,
    width: u8,
    max_prescale: u16,
    irq: u8,
    users: u8,

    source: u32,
    prescale: u32,
    setup_mode: u32,
    live_mode: u32,
    counter_base: u32,
    compare: u32,
    counter_base_cycle: u64,
    compare_cycle: u64,
    overflow_cycle: u64,
    configured: bool,
    running: bool,

    compare_callback: Callback,
    overflow_callback: Callback,
}

impl Default for Timer {
    fn default() -> Self {
        Timer {
            address: 0,
            sources: 0,
            width: 0,
            max_prescale: 0,
            irq: 0,
            users: 0,
            source: 1,
            prescale: 1,
            setup_mode: 0,
            live_mode: 0,
            counter_base: 0,
            compare: 0,
            counter_base_cycle: 0,
            compare_cycle: u64::MAX,
            overflow_cycle: u64::MAX,
            configured: false,
            running: false,
            compare_callback: Callback::default(),
            overflow_callback: Callback::default(),
        }
    }
}

/// Module `timrman`.
#[derive(Debug, Default)]
pub struct IopTimrman {
    timers: [Timer; TIMER_COUNT],
    hold_mode: u32,
    servicing: bool,
}

impl IopTimrman {
    /// Creates the module with the addresses and hardware properties of the 6 timers.
    pub fn new() -> Self {
        let mut timrman = Self::default();
        timrman.reset();
        timrman
    }

    pub fn reset(&mut self) {
        for index in 0..TIMER_COUNT {
            self.timers[index] = Timer {
                address: ADDRESSES[index],
                sources: SOURCES[index],
                width: WIDTHS[index],
                max_prescale: MAX_PRESCALES[index],
                irq: IRQS[index],
                ..Timer::default()
            };
        }
        self.hold_mode = 0;
        self.servicing = false;
    }

    /// Handles an ordinal of the `timrman` module. `false` if the ordinal is not handled.
    /// The clock is read via `sys.cycles()`.
    pub fn dispatch_import(
        &mut self,
        ordinal: u16,
        cpu: &mut IopCpuState,
        sys: &mut dyn IopSystem,
    ) -> bool {
        let a0 = cpu.gpr[4];
        let a1 = cpu.gpr[5];
        let a2 = cpu.gpr[6];
        let a3 = cpu.gpr[7];
        let gp = cpu.gpr[28];
        let now = sys.cycles();
        let illegal = ILLEGAL_TIMER_ID as u32;

        match ordinal {
            3 => {
                cpu.gpr[2] = 0;
                true
            }
            // AllocHardTimer(source, width, prescale)
            4 => {
                for index in ALLOCATION_ORDER {
                    let timer = &mut self.timers[index];
                    if timer.users != 0
                        || (u32::from(timer.sources) & a0) == 0
                        || u32::from(timer.width) != a1
                        || u32::from(timer.max_prescale) < a2
                    {
                        continue;
                    }
                    timer.users = 1;
                    timer.source = a0;
                    timer.prescale = a2.max(1);
                    timer.counter_base_cycle = now;
                    cpu.gpr[2] = timer_id(index);
                    return true;
                }
                cpu.gpr[2] = NO_TIMER as u32;
                true
            }
            // ReferHardTimer(source, width, mode, mode_mask)
            5 => {
                for index in 0..TIMER_COUNT {
                    let timer = &mut self.timers[index];
                    if timer.users == 0
                        || timer.live_mode == 0
                        || (u32::from(timer.sources) & a0) == 0
                        || u32::from(timer.width) != a1
                        || (timer.live_mode & a3) != a2
                    {
                        continue;
                    }
                    timer.users = timer.users.wrapping_add(1);
                    cpu.gpr[2] = timer_id(index);
                    return true;
                }
                cpu.gpr[2] = NO_TIMER as u32;
                true
            }
            // FreeHardTimer(id)
            6 => {
                let index = match self.timer_index(a0) {
                    Some(index) => index,
                    None => {
                        cpu.gpr[2] = illegal;
                        return true;
                    }
                };
                let timer = &mut self.timers[index];
                timer.users = timer.users.wrapping_sub(1);
                if timer.users == 0 {
                    *timer = Timer {
                        address: timer.address,
                        sources: timer.sources,
                        width: timer.width,
                        max_prescale: timer.max_prescale,
                        irq: timer.irq,
                        ..Timer::default()
                    };
                }
                cpu.gpr[2] = 0;
                true
            }
            // SetTimerMode(id, mode): 0 stops, otherwise starts in "live" mode.
            7 => {
                let index = match self.timer_index(a0) {
                    Some(index) => index,
                    None => {
                        cpu.gpr[2] = illegal;
                        return true;
                    }
                };
                let timer = &mut self.timers[index];
                if a1 == 0 {
                    stop(timer, now);
                } else {
                    timer.live_mode = a1;
                    timer.running = true;
                    timer.counter_base_cycle = now;
                    schedule(timer, now);
                }
                cpu.gpr[2] = 0;
                true
            }
            // GetTimerStatus(8) / GetTimerMode(17)
            8 | 17 => {
                cpu.gpr[2] = match self.timer_index(a0) {
                    Some(index) => self.timers[index].live_mode,
                    None => illegal,
                };
                true
            }
            // SetTimerCounter(id, value)
            9 => {
                let index = match self.timer_index(a0) {
                    Some(index) => index,
                    None => {
                        cpu.gpr[2] = illegal;
                        return true;
                    }
                };
                let timer = &mut self.timers[index];
                timer.counter_base = if timer.width == 16 { a1 & 0xFFFF } else { a1 };
                timer.counter_base_cycle = now;
                schedule(timer, now);
                cpu.gpr[2] = 0;
                true
            }
            // GetTimerCounter(id)
            10 => {
                cpu.gpr[2] = match self.timer_index(a0) {
                    Some(index) => counter_value(&self.timers[index], now),
                    None => illegal,
                };
                true
            }
            // SetTimerCompare(id, value)
            11 => {
                let index = match self.timer_index(a0) {
                    Some(index) => index,
                    None => {
                        cpu.gpr[2] = illegal;
                        return true;
                    }
                };
                let timer = &mut self.timers[index];
                timer.compare = if timer.width == 16 { a1 & 0xFFFF } else { a1 };
                schedule(timer, now);
                cpu.gpr[2] = 0;
                true
            }
            // GetTimerCompare(id)
            12 => {
                cpu.gpr[2] = match self.timer_index(a0) {
                    Some(index) => self.timers[index].compare,
                    None => illegal,
                };
                true
            }
            // SetHoldMode(id, mode): four bits per timer.
            13 => {
                let shift = (a0 & 7) * 4;
                let mask = 0xFu32 << shift;
                self.hold_mode = (self.hold_mode & !mask) | ((a1 & 0xF) << shift);
                cpu.gpr[2] = 0;
                true
            }
            // GetHoldMode(id)
            14 => {
                let shift = (a0 & 7) * 4;
                cpu.gpr[2] = (self.hold_mode >> shift) & 0xF;
                true
            }
            // GetHoldReg : non supporte.
            15 => {
                cpu.gpr[2] = 0;
                true
            }
            // GetHardTimerIntrCode(id)
            16 => {
                cpu.gpr[2] = match self.timer_index(a0) {
                    Some(index) => u32::from(self.timers[index].irq),
                    None => illegal,
                };
                true
            }
            // GetTimerReadFunc: no equivalent callback function.
            18 => {
                cpu.gpr[2] = 0;
                true
            }
            // SetTimerHandler(id, compare, common, gp) / SetOverflowHandler(id, _, common, gp)
            20 | 21 => {
                let index = match self.timer_index(a0) {
                    Some(index) => index,
                    None => {
                        cpu.gpr[2] = illegal;
                        return true;
                    }
                };
                let timer = &mut self.timers[index];
                if timer.running {
                    // Error code taken as is from the C++ (kTimerNotRunning).
                    cpu.gpr[2] = TIMER_NOT_RUNNING as u32;
                    return true;
                }
                if ordinal == 20 {
                    timer.compare = if timer.width == 16 { a1 & 0xFFFF } else { a1 };
                    timer.compare_callback = Callback {
                        function: a2,
                        common: a3,
                        gp,
                    };
                } else {
                    timer.overflow_callback = Callback {
                        function: a1,
                        common: a2,
                        gp,
                    };
                }
                cpu.gpr[2] = 0;
                true
            }
            // SetupHardTimer(id, source, mode, prescale)
            22 => {
                let index = match self.timer_index(a0) {
                    Some(index) => index,
                    None => {
                        cpu.gpr[2] = illegal;
                        return true;
                    }
                };
                let timer = &mut self.timers[index];
                if timer.running {
                    cpu.gpr[2] = TIMER_BUSY as u32;
                    return true;
                }
                if a2 != 0 && a2 != 1 && a2 != 3 && a2 != 5 && a2 != 7 {
                    cpu.gpr[2] = ILLEGAL_MODE as u32;
                    return true;
                }
                if (u32::from(timer.sources) & a1) == 0 {
                    cpu.gpr[2] = ILLEGAL_SOURCE as u32;
                    return true;
                }
                if a3 == 0 || a3 > u32::from(timer.max_prescale) {
                    cpu.gpr[2] = ILLEGAL_PRESCALE as u32;
                    return true;
                }
                timer.source = a1;
                timer.setup_mode = a2;
                timer.prescale = a3;
                timer.configured = true;
                cpu.gpr[2] = 0;
                true
            }
            // StartHardTimer(id)
            23 => {
                let index = match self.timer_index(a0) {
                    Some(index) => index,
                    None => {
                        cpu.gpr[2] = illegal;
                        return true;
                    }
                };
                let timer = &mut self.timers[index];
                if timer.running {
                    cpu.gpr[2] = TIMER_BUSY as u32;
                    return true;
                }
                if !timer.configured {
                    cpu.gpr[2] = TIMER_NOT_CONFIGURED as u32;
                    return true;
                }
                timer.counter_base = 0;
                timer.counter_base_cycle = now;
                timer.live_mode = 0x8000_0000 | timer.setup_mode;
                timer.running = true;
                schedule(timer, now);
                cpu.gpr[2] = 0;
                true
            }
            // StopHardTimer(id)
            24 => {
                let index = match self.timer_index(a0) {
                    Some(index) => index,
                    None => {
                        cpu.gpr[2] = illegal;
                        return true;
                    }
                };
                let timer = &mut self.timers[index];
                if !timer.running {
                    cpu.gpr[2] = TIMER_NOT_RUNNING as u32;
                    return true;
                }
                stop(timer, now);
                cpu.gpr[2] = 0;
                true
            }
            _ => false,
        }
    }

    /// Runs the callbacks that are due at `current_cycle` (comparison or overflow).
    pub fn service_due(&mut self, current_cycle: u64, sys: &mut dyn IopSystem) {
        if self.servicing {
            return;
        }
        self.servicing = true;

        // Phase 1: collect the due callbacks and cancel their deadlines.
        let mut jobs: Vec<(usize, Callback, bool)> = Vec::new();
        for index in 0..TIMER_COUNT {
            let timer = &mut self.timers[index];
            if !timer.running {
                continue;
            }
            let compare_due = timer.compare_cycle <= current_cycle;
            let overflow_due = timer.overflow_cycle <= current_cycle;
            if !compare_due && !overflow_due {
                continue;
            }
            let callback = if compare_due {
                timer.compare_callback
            } else {
                timer.overflow_callback
            };
            timer.compare_cycle = u64::MAX;
            timer.overflow_cycle = u64::MAX;
            jobs.push((index, callback, compare_due));
        }

        // Phase 2: run the callbacks (no more borrowing self.timers during the call).
        for (index, callback, compare_due) in jobs {
            if !self.timers[index].running {
                continue;
            }
            let result = if callback.function != 0 {
                sys.execute_callback_timer(callback.function, callback.common, callback.gp, CALLBACK_BUDGET)
            } else {
                Some(0)
            };
            let timer = &mut self.timers[index];
            if !timer.running {
                continue;
            }
            if result == Some(0) {
                stop(timer, current_cycle);
                continue;
            }
            // Callback cut: keep the previous comparison, the timer keeps running.
            if let (true, Some(result)) = (compare_due, result) {
                timer.compare = if timer.width == 16 {
                    result & 0xFFFF
                } else {
                    result
                };
            }
            timer.counter_base = 0;
            timer.counter_base_cycle = current_cycle;
            schedule(timer, current_cycle);
        }

        self.servicing = false;
    }

    /// Nearest timer deadline (or `fallback` if none is nearer).
    pub fn next_event_cycle(&self, fallback: u64) -> u64 {
        let mut next = fallback;
        for timer in self.timers.iter() {
            next = next.min(timer.compare_cycle);
            next = next.min(timer.overflow_cycle);
        }
        next
    }

    /// Index of the timer designated by an identifier (None if invalid or not allocated).
    fn timer_index(&self, id: u32) -> Option<usize> {
        let encoded = (id >> 28) as usize;
        if encoded == 0 || encoded > TIMER_COUNT {
            return None;
        }
        let index = encoded - 1;
        let timer = self.timers.get(index)?;
        if timer.users != 0 && (id & 0x0FFF_FFFF) == (timer.address >> 4) {
            Some(index)
        } else {
            None
        }
    }
}

/// Opaque identifier of a timer: index + 1 in bits 28..31, address >> 4 at the bottom.
fn timer_id(index: usize) -> u32 {
    let encoded = (index as u32).wrapping_add(1) << 28;
    encoded | (ADDRESSES[index] >> 4)
}

/// Frequency of the timer's counting source.
fn source_hz(source: u32) -> u64 {
    if source == 2 {
        PIXEL_CLOCK_HZ
    } else if source == 4 {
        HLINE_CLOCK_HZ
    } else {
        K_IOP_CLOCK_HZ
    }
}

/// Converts a number of timer ticks into IOP cycles (at least 1).
fn ticks_to_cycles(timer: &Timer, ticks: u64) -> u64 {
    let prescale = u64::from(timer.prescale.max(1));
    let hz = source_hz(timer.source);
    let mut ticks = ticks;
    if ticks == 0 {
        ticks = if timer.width == 16 { 1 << 16 } else { 1 << 32 };
    }
    let scaled = ticks.wrapping_mul(prescale);
    if hz == K_IOP_CLOCK_HZ {
        return scaled.max(1);
    }
    let whole = (scaled / hz).wrapping_mul(K_IOP_CLOCK_HZ);
    let remainder = scaled % hz;
    let adjusted = remainder
        .wrapping_mul(K_IOP_CLOCK_HZ)
        .wrapping_add(hz - 1)
        / hz;
    whole.wrapping_add(adjusted).max(1)
}

/// Number of ticks elapsed since the counter's base.
fn elapsed_ticks(timer: &Timer, current_cycle: u64) -> u64 {
    if !timer.running || current_cycle <= timer.counter_base_cycle {
        return 0;
    }
    let elapsed = current_cycle - timer.counter_base_cycle;
    let hz = source_hz(timer.source);
    let denominator = K_IOP_CLOCK_HZ * u64::from(timer.prescale.max(1));
    elapsed.wrapping_mul(hz) / denominator
}

/// Current counter value, truncated to the timer's width.
fn counter_value(timer: &Timer, current_cycle: u64) -> u32 {
    let value = u64::from(timer.counter_base).wrapping_add(elapsed_ticks(timer, current_cycle));
    if timer.width == 16 {
        (value & 0xFFFF) as u32
    } else {
        value as u32
    }
}

/// Recomputes the comparison and overflow deadlines from the current state.
fn schedule(timer: &mut Timer, current_cycle: u64) {
    timer.compare_cycle = u64::MAX;
    timer.overflow_cycle = u64::MAX;
    if !timer.running {
        return;
    }

    let current = counter_value(timer, current_cycle);
    timer.counter_base = current;
    timer.counter_base_cycle = current_cycle;
    let modulus: u64 = if timer.width == 16 { 1 << 16 } else { 1 << 32 };
    let current64 = u64::from(current);

    if timer.compare_callback.function != 0 {
        let compare = if timer.width == 16 {
            u64::from(timer.compare & 0xFFFF)
        } else {
            u64::from(timer.compare)
        };
        let mut delta = compare.wrapping_add(modulus).wrapping_sub(current64) % modulus;
        if delta == 0 {
            delta = modulus;
        }
        timer.compare_cycle = current_cycle.wrapping_add(ticks_to_cycles(timer, delta));
    }

    if timer.overflow_callback.function != 0 {
        let mut delta = modulus.wrapping_sub(current64);
        if delta == 0 {
            delta = modulus;
        }
        timer.overflow_cycle = current_cycle.wrapping_add(ticks_to_cycles(timer, delta));
    }
}

/// Stops the timer by freezing the counter value.
fn stop(timer: &mut Timer, current_cycle: u64) {
    let value = counter_value(timer, current_cycle);
    timer.counter_base = value;
    timer.counter_base_cycle = current_cycle;
    timer.running = false;
    timer.live_mode = 0;
    timer.compare_cycle = u64::MAX;
    timer.overflow_cycle = u64::MAX;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn running_timer(width: u8) -> Timer {
        Timer {
            width,
            running: true,
            ..Timer::default()
        }
    }

    #[test]
    fn iop_clock_ticks_map_one_to_one_with_prescale() {
        let timer = running_timer(32);
        assert_eq!(ticks_to_cycles(&timer, 100), 100);
        let prescaled = Timer {
            prescale: 8,
            ..running_timer(32)
        };
        assert_eq!(ticks_to_cycles(&prescaled, 100), 800);
    }

    #[test]
    fn pixel_clock_full_second_is_one_iop_second() {
        let timer = Timer {
            source: 2,
            ..running_timer(32)
        };
        assert_eq!(ticks_to_cycles(&timer, PIXEL_CLOCK_HZ), K_IOP_CLOCK_HZ);
    }

    #[test]
    fn counter_follows_elapsed_cycles_and_width() {
        let timer = running_timer(32);
        assert_eq!(counter_value(&timer, 100), 100);
        let narrow = running_timer(16);
        assert_eq!(counter_value(&narrow, 70_000), 70_000 - 65_536);
    }

    #[test]
    fn schedule_sets_compare_deadline() {
        let mut timer = Timer {
            compare: 50,
            compare_callback: Callback {
                function: 1,
                common: 0,
                gp: 0,
            },
            ..running_timer(32)
        };
        schedule(&mut timer, 0);
        assert_eq!(timer.compare_cycle, 50);
        assert_eq!(timer.overflow_cycle, u64::MAX);
    }

    #[test]
    fn next_event_defaults_to_fallback_without_deadlines() {
        let timrman = IopTimrman::new();
        assert_eq!(timrman.next_event_cycle(12_345), 12_345);
    }

    #[test]
    fn timer_ids_round_trip() {
        let mut timrman = IopTimrman::new();
        timrman.timers[0].users = 1;
        let id = timer_id(0);
        assert_eq!(timrman.timer_index(id), Some(0));
        assert_eq!(timrman.timer_index(0), None);
    }
}

// ------------------------------------------------------------ IOP instant
impl IopTimrman {
    pub fn snap_write(&self, w: &mut crate::snapshot::W) {
        for t in self.timers.iter() {
            w.u8(t.users);
            w.u32(t.source);
            w.u32(t.prescale);
            w.u32(t.setup_mode);
            w.u32(t.live_mode);
            w.u32(t.counter_base);
            w.u32(t.compare);
            w.u64(t.counter_base_cycle);
            w.u64(t.compare_cycle);
            w.u64(t.overflow_cycle);
            w.bool(t.configured);
            w.bool(t.running);
            for c in [t.compare_callback, t.overflow_callback] {
                w.u32(c.function);
                w.u32(c.common);
                w.u32(c.gp);
            }
        }
        w.u32(self.hold_mode);
        w.bool(self.servicing);
    }

    pub fn snap_read(&mut self, r: &mut crate::snapshot::R) -> std::io::Result<()> {
        self.reset();
        for t in self.timers.iter_mut() {
            t.users = r.u8()?;
            t.source = r.u32()?;
            t.prescale = r.u32()?;
            t.setup_mode = r.u32()?;
            t.live_mode = r.u32()?;
            t.counter_base = r.u32()?;
            t.compare = r.u32()?;
            t.counter_base_cycle = r.u64()?;
            t.compare_cycle = r.u64()?;
            t.overflow_cycle = r.u64()?;
            t.configured = r.bool()?;
            t.running = r.bool()?;
            t.compare_callback = Callback { function: r.u32()?, common: r.u32()?, gp: r.u32()? };
            t.overflow_callback = Callback { function: r.u32()?, common: r.u32()?, gp: r.u32()? };
        }
        self.hold_mode = r.u32()?;
        self.servicing = r.bool()?;
        Ok(())
    }
}
