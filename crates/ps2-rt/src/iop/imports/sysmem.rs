// Port of ps2xIOP/ps2recomp, GPL-3.0-or-later.
// C++ source: src/emulator/imports/iop_sysmem.h and iop_sysmem.cpp.

//! `sysmem` IOP import module: system memory allocation and Kprintf.

use crate::iop::{IopCpuState, IopMemory, IopSystem, LogLevel};

/// `sysmem` module. No state of its own: all memory goes through `sys`.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct IopSysmem {}

impl IopSysmem {
    pub fn new() -> Self {
        Self::default()
    }

    /// Handles an ordinal of the `sysmem` module. `false` if the ordinal is not handled.
    pub fn dispatch_import(
        &mut self,
        ordinal: u16,
        cpu: &mut IopCpuState,
        sys: &mut dyn IopSystem,
    ) -> bool {
        let a0 = cpu.gpr[4];
        let a1 = cpu.gpr[5];
        let a2 = cpu.gpr[6];

        match ordinal {
            // AllocSysMemory
            4 => {
                let fixed = if a0 == 2 { Some(a2) } else { None };
                let address = sys.mem().allocate(a1, 16, fixed);
                cpu.gpr[2] = address;
                true
            }
            // FreeSysMemory
            5 => {
                let freed = sys.mem().free_allocation(a0);
                cpu.gpr[2] = if freed { 0 } else { u32::MAX };
                true
            }
            // QueryMemSize
            6 => {
                cpu.gpr[2] = IopMemory::RAM_SIZE;
                true
            }
            // QueryMaxFreeMemSize / QueryTotalFreeMemSize
            7 | 8 => {
                let free = sys.mem().max_free_memory();
                cpu.gpr[2] = free;
                true
            }
            // QueryBlockTopAddress
            9 => {
                let top = match sys.mem().allocation_containing(a0) {
                    Some(block) => block.address,
                    None => 0,
                };
                cpu.gpr[2] = top;
                true
            }
            // QueryBlockSize
            10 => {
                let size = match sys.mem().allocation_containing(a0) {
                    Some(block) => block.size,
                    None => u32::MAX,
                };
                cpu.gpr[2] = size;
                true
            }
            // Kprintf: logs the string (512 bytes max), v0 = length in bytes.
            14 => {
                let bytes = sys.mem().read_cstr_bytes(a0, 512);
                let text = bytes_to_text(&bytes);
                sys.host()
                    .log(LogLevel::Info, &format!("[IOP Kprintf] {}", text));
                cpu.gpr[2] = bytes.len() as u32;
                true
            }
            15 => {
                cpu.gpr[2] = 0;
                true
            }
            _ => false,
        }
    }
}

/// Converts raw IOP bytes to text (one byte = one Latin-1 character).
fn bytes_to_text(bytes: &[u8]) -> String {
    bytes.iter().map(|&byte| char::from(byte)).collect()
}
