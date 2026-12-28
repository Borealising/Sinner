// Port of ps2xIOP/ps2recomp, GPL-3.0-or-later.
// C++ source: src/emulator/imports/iop_stdio.h and iop_stdio.cpp.

//! `stdio` IOP import module: strings are logged via `IopHost::log`.
//!
//! The C++ has no printf formatter: the format string is logged
//! as it is (same 2048-byte limits, same return value).

use crate::iop::{IopCpuState, IopSystem, LogLevel};

/// Read limit of a guest string, identical to the C++.
const STRING_LIMIT: usize = 2048;

/// `stdio` module. No state of its own.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct IopStdio {}

impl IopStdio {
    pub fn new() -> Self {
        Self::default()
    }

    /// Handles an ordinal of the `stdio` module. `false` if the ordinal is not handled.
    pub fn dispatch_import(
        &mut self,
        ordinal: u16,
        cpu: &mut IopCpuState,
        sys: &mut dyn IopSystem,
    ) -> bool {
        let a0 = cpu.gpr[4];
        let a1 = cpu.gpr[5];

        match ordinal {
            // printf
            4 => {
                log_string(sys, cpu, "[IOP printf] ", a0, 0);
                true
            }
            // getchar / (10)
            5 | 10 => {
                cpu.gpr[2] = u32::MAX;
                true
            }
            // putchar
            6 => {
                let byte = (a0 & 0xFF) as u8;
                sys.host().log(
                    LogLevel::Info,
                    &format!("[IOP putchar] {}", char::from(byte)),
                );
                cpu.gpr[2] = a0 & 0xFF;
                true
            }
            // puts: v0 = length + 1
            7 => {
                log_string(sys, cpu, "[IOP puts] ", a0, 1);
                true
            }
            // gets / (13)
            8 | 13 => {
                cpu.gpr[2] = 0;
                true
            }
            // fdprintf: the string is in a1
            9 => {
                log_string(sys, cpu, "[IOP fdprintf] ", a1, 0);
                true
            }
            // (11)
            11 => {
                cpu.gpr[2] = a0 & 0xFF;
                true
            }
            // fdputs
            12 => {
                log_string(sys, cpu, "[IOP fdputs] ", a0, 0);
                true
            }
            // vfdprintf: the string is in a1
            14 => {
                log_string(sys, cpu, "[IOP vfdprintf] ", a1, 0);
                true
            }
            _ => false,
        }
    }
}

/// Reads the guest string (2048 bytes max), logs it with its prefix and
/// returns `length + bias` in v0.
fn log_string(sys: &mut dyn IopSystem, cpu: &mut IopCpuState, prefix: &str, address: u32, bias: u32) {
    let bytes = sys.mem().read_cstr_bytes(address, STRING_LIMIT);
    let text: String = bytes.iter().map(|&byte| char::from(byte)).collect();
    sys.host().log(LogLevel::Info, &format!("{}{}", prefix, text));
    cpu.gpr[2] = (bytes.len() as u32).wrapping_add(bias);
}
