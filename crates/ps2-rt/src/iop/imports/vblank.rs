// Port of ps2xIOP/ps2recomp, GPL-3.0-or-later.
// C++ source: src/emulator/imports/iop_vblank.h and iop_vblank.cpp.

//! `vblank` IOP import module: VBlank waits translated into scheduler wake-ups.

use crate::iop::{IopCpuState, IopSystem, K_VBLANK_END_PHASE_CYCLES, K_VBLANK_PERIOD_CYCLES};

/// `vblank` module. No state of its own.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct IopVblank {}

impl IopVblank {
    pub fn new() -> Self {
        Self::default()
    }

    /// Handles an ordinal of the `vblank` module. `false` if the ordinal is not handled.
    pub fn dispatch_import(
        &mut self,
        ordinal: u16,
        cpu: &mut IopCpuState,
        sys: &mut dyn IopSystem,
    ) -> bool {
        match ordinal {
            // WaitVblankStart(4), WaitVblankEnd(5), WaitVblank(6), WaitNonVblank(7)
            4 | 5 | 6 | 7 => {
                let wait_for_end = ordinal == 5 || ordinal == 7;
                let phase = if wait_for_end {
                    K_VBLANK_END_PHASE_CYCLES
                } else {
                    0
                };
                let current = sys.cycles();
                let field_start = current - (current % K_VBLANK_PERIOD_CYCLES);
                let mut wake = field_start.wrapping_add(phase);
                if wake <= current {
                    wake = wake.wrapping_add(K_VBLANK_PERIOD_CYCLES);
                }
                sys.kernel().delay_current_until(wake, cpu);
                cpu.gpr[2] = 0;
                true
            }
            // RegisterVblankHandler(8), ReleaseVblankHandler(9): no callback delivered.
            8 | 9 => {
                cpu.gpr[2] = 0;
                true
            }
            _ => false,
        }
    }
}
