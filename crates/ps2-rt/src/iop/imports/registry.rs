// Port of ps2xIOP/ps2recomp, GPL-3.0-or-later.
// C++ source: src/emulator/imports/iop_imports.h and iop_imports.cpp.

//! Registry of the IOP import / export tables.
//!
//! - `decode` finds, from the `jr $ra` + `addiu` of an import stub, the library
//!   name, the version and the ordinal called.
//! - The export tables (magic `0x41C00000`) are registered by `loadcore`
//!   and queried by `resolve` / `find_table`.

use std::collections::BTreeMap;

use crate::iop::IopMemory;

/// Magic of an import header (stub) on the IRX module side.
pub const IMPORT_MAGIC: u32 = 0x41E0_0000;
/// Magic of an export header (library table).
pub const EXPORT_MAGIC: u32 = 0x41C0_0000;

/// Maximum number of exported functions in one table.
const MAX_EXPORT_FUNCTIONS: usize = 1024;
/// Maximum backward search for an import header (64 KB).
const IMPORT_SEARCH_WINDOW: u32 = 0x1_0000;
/// Size of the import / export header before the pointers.
const TABLE_HEADER_SIZE: u32 = 20;

/// Decoded import call: library, ordinal and version.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IopImportCall {
    pub library: String,
    pub ordinal: u16,
    pub version: u16,
}

/// Export table read from IOP RAM, ready to be registered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExportTable {
    /// Physical address of the header.
    pub physical: u32,
    pub version: u16,
    pub name: String,
    pub functions: Vec<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ExportLibrary {
    table_address: u32,
    version: u16,
    name: String,
    functions: Vec<u32>,
}

/// Registry of the exported libraries, indexed by physical address.
#[derive(Debug, Default)]
pub struct IopImportRegistry {
    libraries: BTreeMap<u32, ExportLibrary>,
}

impl IopImportRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn reset(&mut self) {
        self.libraries.clear();
    }

    /// Decodes the import called at `pc` (`jr $ra` then `addiu` of the ordinal).
    /// `None` if the sequence does not match a known stub.
    pub fn decode(&self, mem: &IopMemory, pc: u32) -> Option<IopImportCall> {
        if mem.read32(pc) != 0x03E0_0008 {
            return None;
        }
        let delay = mem.read32(pc.wrapping_add(4));
        if (delay & 0xFFFF_0000) != 0x2400_0000 {
            return None;
        }

        let physical_pc = IopMemory::physical_address(pc);
        let search_begin = if physical_pc > IMPORT_SEARCH_WINDOW {
            physical_pc - IMPORT_SEARCH_WINDOW
        } else {
            0
        };
        let lower = search_begin + TABLE_HEADER_SIZE;
        let mut candidate = physical_pc & !3u32;
        while candidate >= lower {
            let table = candidate - TABLE_HEADER_SIZE;
            if mem.read32(table) == IMPORT_MAGIC {
                if let Some(call) = import_call_at(mem, table, physical_pc, delay) {
                    return Some(call);
                }
            } else if candidate == lower {
                break;
            }
            candidate -= 4;
        }
        None
    }

    /// Reads the export table from RAM then registers it. `false` if the header is invalid.
    pub fn register_export_table(&mut self, mem: &IopMemory, address: u32) -> bool {
        match read_export_table(mem, address) {
            Some(table) => {
                self.register_export_table_raw(table.physical, table.version, table.name, table.functions);
                true
            }
            None => false,
        }
    }

    /// Registers a table already read (physical address, version, name, pointers).
    pub fn register_export_table_raw(
        &mut self,
        physical: u32,
        version: u16,
        name: String,
        functions: Vec<u32>,
    ) {
        let physical = IopMemory::physical_address(physical);
        self.libraries.insert(
            physical,
            ExportLibrary {
                table_address: physical,
                version,
                name,
                functions,
            },
        );
    }

    /// True if a table is registered at this physical address.
    pub fn is_registered(&self, physical: u32) -> bool {
        self.libraries.contains_key(&physical)
    }

    /// Removes the table located at `address`. `false` if it did not exist.
    pub fn release_export_table(&mut self, address: u32) -> bool {
        self.libraries
            .remove(&IopMemory::physical_address(address))
            .is_some()
    }

    /// Address of the library header (0 if absent).
    pub fn find_table(&self, library: &str, version: Option<u16>) -> u32 {
        match self.find_library(library, version) {
            Some(found) => found.table_address,
            None => 0,
        }
    }

    /// Address of the function with ordinal `ordinal` (0 if absent).
    pub fn resolve(&self, library: &str, ordinal: u16, version: Option<u16>) -> u32 {
        match self.find_library(library, version) {
            Some(found) => found
                .functions
                .get(usize::from(ordinal))
                .copied()
                .unwrap_or(0),
            None => 0,
        }
    }

    /// Changes the "reboot time" mode of a library (bits 1..2 of the field at +10).
    pub fn set_reboot_time_library_handling_mode(
        &mut self,
        mem: &mut IopMemory,
        address: u32,
        mode: u32,
    ) -> i32 {
        const LIBRARY_NOT_FOUND: i32 = -213;
        const ILLEGAL_LIBRARY: i32 = -214;

        if address == 0 {
            return ILLEGAL_LIBRARY;
        }
        let physical = IopMemory::physical_address(address);
        if physical.wrapping_add(12) > IopMemory::RAM_SIZE {
            return LIBRARY_NOT_FOUND;
        }
        let registered = self.libraries.contains_key(&physical);
        if !registered && mem.read32(physical) != EXPORT_MAGIC {
            return LIBRARY_NOT_FOUND;
        }
        let old_mode = mem.read16(physical.wrapping_add(10));
        let new_mode = (old_mode & !6u16) | ((mode & 6) as u16);
        mem.write16(physical.wrapping_add(10), new_mode);
        0
    }

    /// Removes the tables whose physical address is in `[base, base + size)`.
    pub fn erase_range(&mut self, base: u32, size: u32) {
        let end = base.wrapping_add(size);
        self.libraries
            .retain(|&address, _| !(address >= base && address < end));
    }

    /// Library with the same name (case-insensitive) and the same major version.
    /// Wins the most recent minor version.
    fn find_library(&self, name: &str, version: Option<u16>) -> Option<&ExportLibrary> {
        let mut selected: Option<&ExportLibrary> = None;
        for library in self.libraries.values() {
            if !library.name.eq_ignore_ascii_case(name) {
                continue;
            }
            if let Some(wanted) = version {
                if (library.version >> 8) != (wanted >> 8) {
                    continue;
                }
            }
            let better = match selected {
                None => true,
                Some(current) => library.version > current.version,
            };
            if better {
                selected = Some(library);
            }
        }
        selected
    }
}

/// Reads the library name (8 bytes max, stops at the first 0).
pub fn read_library_name(mem: &IopMemory, address: u32) -> String {
    let mut name = String::new();
    for offset in 0..8u32 {
        let byte = mem.read8(address.wrapping_add(offset));
        if byte == 0 {
            break;
        }
        name.push(char::from(byte));
    }
    name
}

/// Reads an export table at `address`: magic, version, name and pointers up to the first 0.
/// `None` if the magic is wrong, if the table leaves RAM or if it exceeds 1024 functions.
pub fn read_export_table(mem: &IopMemory, address: u32) -> Option<ExportTable> {
    let physical = IopMemory::physical_address(address);
    if physical.wrapping_add(TABLE_HEADER_SIZE) > IopMemory::RAM_SIZE
        || mem.read32(physical) != EXPORT_MAGIC
    {
        return None;
    }

    let name = read_library_name(mem, physical.wrapping_add(12));
    let version = mem.read16(physical.wrapping_add(8));

    let mut functions: Vec<u32> = Vec::new();
    let mut cursor = physical.wrapping_add(TABLE_HEADER_SIZE);
    while cursor.wrapping_add(3) < IopMemory::RAM_SIZE {
        let function = mem.read32(cursor);
        if function == 0 {
            break;
        }
        functions.push(function);
        if functions.len() > MAX_EXPORT_FUNCTIONS {
            return None;
        }
        cursor = cursor.wrapping_add(4);
    }

    Some(ExportTable {
        physical,
        version,
        name,
        functions,
    })
}

/// Checks that an import stub contains `physical_pc` and returns the decoded call.
fn import_call_at(mem: &IopMemory, table: u32, physical_pc: u32, delay: u32) -> Option<IopImportCall> {
    let stubs = table.wrapping_add(TABLE_HEADER_SIZE);
    if physical_pc < stubs || ((physical_pc - stubs) & 7) != 0 {
        return None;
    }

    let mut valid = false;
    let mut stub = stubs;
    while stub.wrapping_add(7) < IopMemory::RAM_SIZE && stub <= physical_pc {
        let first = mem.read32(stub);
        let second = mem.read32(stub.wrapping_add(4));
        if first == 0 && second == 0 {
            break;
        }
        if stub == physical_pc {
            valid = true;
            break;
        }
        stub = stub.wrapping_add(8);
    }
    if !valid {
        return None;
    }

    Some(IopImportCall {
        library: read_library_name(mem, table.wrapping_add(12)),
        ordinal: (delay & 0xFFFF) as u16,
        version: mem.read16(table.wrapping_add(8)),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write_bytes(mem: &mut IopMemory, address: u32, bytes: &[u8]) {
        for (offset, &byte) in bytes.iter().enumerate() {
            mem.write8(address.wrapping_add(offset as u32), byte);
        }
    }

    #[test]
    fn export_table_registers_and_resolves() {
        let mut mem = IopMemory::new();
        let table = 0x1000u32;
        mem.write32(table, EXPORT_MAGIC);
        mem.write16(table + 8, 0x0101);
        write_bytes(&mut mem, table + 12, b"sysmem\0\0");
        mem.write32(table + 20, 0x2000);
        mem.write32(table + 24, 0x2010);
        mem.write32(table + 28, 0);

        let mut registry = IopImportRegistry::new();
        assert!(registry.register_export_table(&mem, table));
        assert_eq!(registry.find_table("SYSMEM", Some(0x0101)), table);
        assert_eq!(registry.find_table("sysmem", Some(0x0201)), 0);
        assert_eq!(registry.resolve("sysmem", 1, None), 0x2010);
        assert_eq!(registry.resolve("sysmem", 5, None), 0);
        assert!(registry.is_registered(table));
        assert!(registry.release_export_table(table));
        assert!(!registry.is_registered(table));
    }

    #[test]
    fn decode_finds_import_stub() {
        let mut mem = IopMemory::new();
        // Import header at 0x3000, stubs starting at 0x3014.
        mem.write32(0x3000, IMPORT_MAGIC);
        mem.write16(0x3008, 0x0101);
        write_bytes(&mut mem, 0x300C, b"sysmem\0\0");
        // Ordinal 5 stub: jr $ra ; addiu ... ordinal 5.
        mem.write32(0x3014, 0x03E0_0008);
        mem.write32(0x3018, 0x2400_0005);

        let registry = IopImportRegistry::new();
        let call = registry.decode(&mem, 0x3014);
        assert_eq!(
            call,
            Some(IopImportCall {
                library: "sysmem".to_string(),
                ordinal: 5,
                version: 0x0101,
            })
        );
        // An address that is not a stub does not decode.
        assert_eq!(registry.decode(&mem, 0x3018), None);
    }

    #[test]
    fn erase_range_removes_tables_in_window() {
        let mut mem = IopMemory::new();
        mem.write32(0x1000, EXPORT_MAGIC);
        write_bytes(&mut mem, 0x100C, b"lib\0\0\0\0\0");
        let mut registry = IopImportRegistry::new();
        assert!(registry.register_export_table(&mem, 0x1000));
        registry.erase_range(0x0FFF, 0x10);
        assert!(!registry.is_registered(0x1000));
    }
}

// ------------------------------------------------------------ IOP instant
impl IopImportRegistry {
    pub fn snap_write(&self, w: &mut crate::snapshot::W) {
        w.usize(self.libraries.len());
        for (k, l) in self.libraries.iter() {
            w.u32(*k);
            w.u32(l.table_address);
            w.u16(l.version);
            w.opt_str(Some(&l.name));
            w.usize(l.functions.len());
            for f in l.functions.iter() {
                w.u32(*f);
            }
        }
    }

    pub fn snap_read(&mut self, r: &mut crate::snapshot::R) -> std::io::Result<()> {
        self.libraries.clear();
        let n = r.usize()?;
        for _ in 0..n {
            let k = r.u32()?;
            let table_address = r.u32()?;
            let version = r.u16()?;
            let name = r.opt_str()?.unwrap_or_default();
            let nf = r.usize()?;
            let mut functions = Vec::with_capacity(nf.min(4096));
            for _ in 0..nf {
                functions.push(r.u32()?);
            }
            self.libraries.insert(k, ExportLibrary { table_address, version, name, functions });
        }
        Ok(())
    }
}
