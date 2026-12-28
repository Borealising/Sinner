// Port of ps2xIOP/ps2recomp, GPL-3.0-or-later.
// C++ source: src/emulator/imports/iop_intrman.h and iop_intrman.cpp.

//! `intrman` IOP import module: interrupt handlers and masks.

use std::collections::BTreeMap;

use crate::iop::{IopCpuState, IopSystem};

/// Instruction budget of an interrupt handler (identical to the C++).
const HANDLER_BUDGET: u32 = crate::iop::emulator::BUDGET_CALLBACK;

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
struct Handler {
    function: u32,
    argument: u32,
    gp: u32,
}

/// Module `intrman`.
#[derive(Debug, Default)]
pub struct IopIntrman {
    handlers: BTreeMap<i32, Handler>,
    enabled: BTreeMap<i32, bool>,
}

impl IopIntrman {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn reset(&mut self) {
        self.handlers.clear();
        self.enabled.clear();
    }

    /// Handles an ordinal of the `intrman` module. `false` if the ordinal is not handled.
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

        match ordinal {
            3 => {
                cpu.gpr[2] = 0;
                true
            }
            // RegisterIntrHandler(irq, _, function, argument)
            4 => {
                self.handlers.insert(
                    a0 as i32,
                    Handler {
                        function: a2,
                        argument: a3,
                        gp,
                    },
                );
                cpu.gpr[2] = 0;
                true
            }
            // ReleaseIntrHandler
            5 => {
                self.handlers.remove(&(a0 as i32));
                cpu.gpr[2] = 0;
                true
            }
            // EnableIntr
            6 => {
                self.enabled.insert(a0 as i32, true);
                if a0 < 32 {
                    let mask = sys.mem().interrupt_mask();
                    sys.mem().set_interrupt_mask(mask | (1u32 << a0));
                }
                cpu.gpr[2] = 0;
                true
            }
            // DisableIntr(irq, previous_out)
            7 => {
                if a1 != 0 {
                    sys.mem().write32(a1, a0);
                }
                if a0 < 32 {
                    let mask = sys.mem().interrupt_mask();
                    sys.mem().set_interrupt_mask(mask & !(1u32 << a0));
                }
                self.enabled.insert(a0 as i32, false);
                cpu.gpr[2] = 0;
                true
            }
            // CpuDisableIntr
            8 => {
                sys.mem().set_interrupt_control(0);
                cpu.gpr[2] = 0;
                true
            }
            // CpuEnableIntr
            9 => {
                sys.mem().set_interrupt_control(1);
                cpu.gpr[2] = 0;
                true
            }
            // iSetHandler-like: runs the invited function, v0 = its return value
            14 => {
                let result = if a0 != 0 {
                    sys.execute_guest_function_with_budget(a0, a1, a2, a3, 0, gp, HANDLER_BUDGET)
                } else {
                    0
                };
                cpu.gpr[2] = result;
                true
            }
            15 | 16 | 23 | 24 | 25 | 28 | 30 => {
                cpu.gpr[2] = 0;
                true
            }
            // SuspendIntr(previous_out)
            17 => {
                if a0 != 0 {
                    let control = sys.mem().interrupt_control();
                    sys.mem().write32(a0, control);
                }
                sys.mem().set_interrupt_control(0);
                cpu.gpr[2] = 0;
                true
            }
            // ResumeIntr
            18 => {
                sys.mem().set_interrupt_control(if a0 != 0 { 1 } else { 0 });
                cpu.gpr[2] = 0;
                true
            }
            _ => false,
        }
    }

    /// Triggers the handler of `irq` if it is active and installed.
    /// `false` if nothing was executed.
    pub fn dispatch_interrupt(&self, irq: i32, sys: &mut dyn IopSystem) -> bool {
        if !matches!(self.enabled.get(&irq), Some(true)) {
            return false;
        }
        let handler = match self.handlers.get(&irq) {
            Some(handler) => *handler,
            None => return false,
        };
        if handler.function == 0 {
            return false;
        }
        let _ = sys.execute_guest_function_with_budget(
            handler.function,
            handler.argument,
            0,
            0,
            0,
            handler.gp,
            HANDLER_BUDGET,
        );
        true
    }
}

// ------------------------------------------------------------ IOP instant
impl IopIntrman {
    pub fn snap_write(&self, w: &mut crate::snapshot::W) {
        w.usize(self.handlers.len());
        for (k, h) in self.handlers.iter() {
            w.i32(*k);
            w.u32(h.function);
            w.u32(h.argument);
            w.u32(h.gp);
        }
        w.usize(self.enabled.len());
        for (k, e) in self.enabled.iter() {
            w.i32(*k);
            w.bool(*e);
        }
    }

    pub fn snap_read(&mut self, r: &mut crate::snapshot::R) -> std::io::Result<()> {
        self.reset();
        let n = r.usize()?;
        for _ in 0..n {
            let k = r.i32()?;
            let h = Handler { function: r.u32()?, argument: r.u32()?, gp: r.u32()? };
            self.handlers.insert(k, h);
        }
        let n = r.usize()?;
        for _ in 0..n {
            let k = r.i32()?;
            let e = r.bool()?;
            self.enabled.insert(k, e);
        }
        Ok(())
    }
}
