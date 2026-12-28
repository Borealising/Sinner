// Port of ps2xIOP/ps2recomp, GPL-3.0-or-later.
// C++ source: src/emulator/imports/iop_loadcore.h and iop_loadcore.cpp.

//! `loadcore` IOP import module: export tables of the IRX modules.
//!
//! Memory reads are done via `sys.mem()` into local variables, then the
//! registration is done via `sys.imports()`: never two accessors at once.

use crate::iop::imports::registry::{
    read_export_table, read_library_name, EXPORT_MAGIC,
};
use crate::iop::{IopCpuState, IopMemory, IopSystem};

const LIBRARY_NOT_FOUND: i32 = -213;
const ILLEGAL_LIBRARY: i32 = -214;

/// `loadcore` module. No state of its own: the table is in the `sys.imports()` registry.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct IopLoadcore {}

impl IopLoadcore {
    pub fn new() -> Self {
        Self::default()
    }

    /// Handles an ordinal of the `loadcore` module. `false` if the ordinal is not handled.
    pub fn dispatch_import(
        &mut self,
        ordinal: u16,
        cpu: &mut IopCpuState,
        sys: &mut dyn IopSystem,
    ) -> bool {
        let a0 = cpu.gpr[4];

        match ordinal {
            // Ordinals with no effect: return 0.
            3 | 4 | 5 | 8 | 9 | 12 | 13 | 14 | 15 | 16 | 17 | 20 | 21 => {
                cpu.gpr[2] = 0;
                true
            }
            // RegisterLibraryEntries(6) / ReleaseLibraryEntries(7) on the registration side.
            6 | 10 => {
                let ok = register_from_guest(sys, a0);
                cpu.gpr[2] = if ok { 0 } else { u32::MAX };
                true
            }
            7 => {
                let released = sys.imports().release_export_table(a0);
                cpu.gpr[2] = if released { 0 } else { u32::MAX };
                true
            }
            // QueryLibraryEntryTable: returns the table of functions, not the header.
            11 => {
                let physical = IopMemory::physical_address(a0);
                if a0 == 0 || physical > IopMemory::RAM_SIZE - 20 {
                    cpu.gpr[2] = 0;
                    return true;
                }
                let name = read_library_name(sys.mem(), physical.wrapping_add(12));
                let version = sys.mem().read16(physical.wrapping_add(8));
                let table = sys.imports().find_table(&name, Some(version));
                cpu.gpr[2] = if table != 0 { table.wrapping_add(20) } else { 0 };
                true
            }
            // SetRebootTimeLibraryHandlingMode(address, mode)
            27 => {
                let mode = cpu.gpr[5];
                let result = set_reboot_time_mode(sys, a0, mode);
                cpu.gpr[2] = result as u32;
                true
            }
            _ => false,
        }
    }
}

/// Reads the export header in IOP RAM then registers it in the registry.
fn register_from_guest(sys: &mut dyn IopSystem, address: u32) -> bool {
    let table = read_export_table(sys.mem(), address);
    match table {
        Some(table) => {
            sys.imports().register_export_table_raw(
                table.physical,
                table.version,
                table.name,
                table.functions,
            );
            true
        }
        None => false,
    }
}

/// Equivalent of `IopImportRegistry::setRebootTimeLibraryHandlingMode`, but with
/// the reads / writes done via `sys.mem()`.
fn set_reboot_time_mode(sys: &mut dyn IopSystem, address: u32, mode: u32) -> i32 {
    if address == 0 {
        return ILLEGAL_LIBRARY;
    }
    let physical = IopMemory::physical_address(address);
    if physical.wrapping_add(12) > IopMemory::RAM_SIZE {
        return LIBRARY_NOT_FOUND;
    }
    let registered = sys.imports().is_registered(physical);
    if !registered && sys.mem().read32(physical) != EXPORT_MAGIC {
        return LIBRARY_NOT_FOUND;
    }
    let old_mode = sys.mem().read16(physical.wrapping_add(10));
    let new_mode = (old_mode & !6u16) | ((mode & 6) as u16);
    sys.mem().write16(physical.wrapping_add(10), new_mode);
    0
}
