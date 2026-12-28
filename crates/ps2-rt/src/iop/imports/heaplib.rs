// Port of ps2xIOP/ps2recomp, GPL-3.0-or-later.
// C++ source: src/emulator/imports/iop_heaplib.h and iop_heaplib.cpp.

//! `heaplib` IOP import module: simple heap attached to the allocator of `IopMemory`.

use crate::iop::{IopCpuState, IopSystem};

/// `heaplib` module. No state of its own.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct IopHeaplib {}

impl IopHeaplib {
    pub fn new() -> Self {
        Self::default()
    }

    /// Handles an ordinal of the `heaplib` module. `false` if the ordinal is not handled.
    pub fn dispatch_import(
        &mut self,
        ordinal: u16,
        cpu: &mut IopCpuState,
        sys: &mut dyn IopSystem,
    ) -> bool {
        let a0 = cpu.gpr[4];
        let a1 = cpu.gpr[5];

        match ordinal {
            // CreateHeap: fixed block of 16 bytes, as in the C++.
            4 => {
                let address = sys.mem().allocate(16, 16, None);
                cpu.gpr[2] = address;
                true
            }
            // DeleteHeap: frees the block if it exists, returns 0 in all cases.
            5 => {
                if a0 != 0 {
                    let _ = sys.mem().free_allocation(a0);
                }
                cpu.gpr[2] = 0;
                true
            }
            // AllocHeapMemory
            6 => {
                let address = sys.mem().allocate(a1, 16, None);
                cpu.gpr[2] = address;
                true
            }
            // FreeHeapMemory
            7 => {
                let freed = sys.mem().free_allocation(a1);
                cpu.gpr[2] = if freed { 0 } else { u32::MAX };
                true
            }
            // QueryTotalFreeSize
            8 => {
                let free = sys.mem().max_free_memory();
                cpu.gpr[2] = free;
                true
            }
            11 => {
                cpu.gpr[2] = 0;
                true
            }
            // QueryBlockSize
            15 => {
                let size = match sys.mem().allocation_containing(a0) {
                    Some(block) => block.size,
                    None => u32::MAX,
                };
                cpu.gpr[2] = size;
                true
            }
            _ => false,
        }
    }
}
