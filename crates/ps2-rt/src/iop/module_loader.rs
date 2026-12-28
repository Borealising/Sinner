//! IRX module loader (ELF32 MIPS little endian, SCE IOPRELEXEC type).
//!
//! Port of `ps2xIOP/src/emulator/services/iop_module_loader.cpp`
//! (ps2recomp, GPL-3.0-or-later). The MIPS relocations (R_MIPS_32/26/HI16/LO16/16)
//! are applied as `loadcore` does on the real console: the SCE IRX
//! use absolute offsets in the image and the symbol index 0.

use super::memory::IopMemory;
use super::IopHost;

const MAX_IMAGE_SIZE: u32 = 64 * 1024 * 1024;

const ET_EXEC: u16 = 2;
const ET_SCE_IOPRELEXEC: u16 = 0xFF80;
const ET_SCE_IOPRELEXEC2: u16 = 0xFF81;
const EM_MIPS: u16 = 8;
const PT_LOAD: u32 = 1;
const PT_SCE_IOPMOD: u32 = 0x7000_0080;
const PT_MIPS_REGINFO: u32 = 0x7000_0000;
const SHT_SYMTAB: u32 = 2;
const SHT_MIPS_REGINFO: u32 = 0x7000_0006;
const SHT_RELA: u32 = 4;
const SHT_NOBITS: u32 = 8;
const SHT_REL: u32 = 9;
const SHF_ALLOC: u32 = 0x2;
const R_MIPS_NONE: u32 = 0;
const R_MIPS_16: u32 = 1;
const R_MIPS_32: u32 = 2;
const R_MIPS_REL32: u32 = 3;
const R_MIPS_26: u32 = 4;
const R_MIPS_HI16: u32 = 5;
const R_MIPS_LO16: u32 = 6;

const EHDR_SIZE: usize = 52;
const PHDR_SIZE: usize = 32;
const SHDR_SIZE: usize = 40;
const SYM_SIZE: usize = 16;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IopImageLoadError {
    None,
    InvalidElf,
    ArenaExhausted,
    MalformedImage,
}

#[derive(Clone, Copy, Debug)]
pub struct IopImageLoadResult {
    pub error: IopImageLoadError,
    pub base: u32,
    pub size: u32,
    pub entry: u32,
    pub gp: u32,
    pub next_module_cursor: u32,
    pub relocations_complete: bool,
}

impl IopImageLoadResult {
    pub fn ok(&self) -> bool {
        self.error == IopImageLoadError::None
    }
}

#[derive(Clone, Copy, Default)]
struct Ehdr {
    ident: [u8; 16],
    etype: u16,
    machine: u16,
    entry: u32,
    phoff: u32,
    shoff: u32,
    ehsize: u16,
    phentsize: u16,
    phnum: u16,
    shentsize: u16,
    shnum: u16,
}

#[derive(Clone, Copy, Default)]
struct Phdr {
    ptype: u32,
    offset: u32,
    vaddr: u32,
    filesz: u32,
    memsz: u32,
}

#[derive(Clone, Copy, Default)]
struct Shdr {
    stype: u32,
    flags: u32,
    addr: u32,
    offset: u32,
    size: u32,
    link: u32,
    info: u32,
    addralign: u32,
    entsize: u32,
}

#[derive(Clone, Copy, Default)]
struct Sym {
    value: u32,
    shndx: u16,
}

fn u16at(b: &[u8], o: usize) -> u16 {
    u16::from_le_bytes([b[o], b[o + 1]])
}
fn u32at(b: &[u8], o: usize) -> u32 {
    u32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]])
}

fn parse_ehdr(b: &[u8]) -> Option<Ehdr> {
    if b.len() < EHDR_SIZE {
        return None;
    }
    let mut ident = [0u8; 16];
    ident.copy_from_slice(&b[0..16]);
    Some(Ehdr {
        ident,
        etype: u16at(b, 16),
        machine: u16at(b, 18),
        entry: u32at(b, 24),
        phoff: u32at(b, 28),
        shoff: u32at(b, 32),
        ehsize: u16at(b, 40),
        phentsize: u16at(b, 42),
        phnum: u16at(b, 44),
        shentsize: u16at(b, 46),
        shnum: u16at(b, 48),
    })
}

fn valid_elf_header(h: &Ehdr) -> bool {
    h.ident[0] == 0x7F
        && h.ident[1] == b'E'
        && h.ident[2] == b'L'
        && h.ident[3] == b'F'
        && h.ident[4] == 1
        && h.ident[5] == 1
        && h.machine == EM_MIPS
        && h.ehsize as usize >= EHDR_SIZE
}

fn parse_phdr(b: &[u8], o: usize) -> Phdr {
    Phdr {
        ptype: u32at(b, o),
        offset: u32at(b, o + 4),
        vaddr: u32at(b, o + 8),
        filesz: u32at(b, o + 16),
        memsz: u32at(b, o + 20),
    }
}

fn parse_shdr(b: &[u8], o: usize) -> Shdr {
    Shdr {
        stype: u32at(b, o + 4),
        flags: u32at(b, o + 8),
        addr: u32at(b, o + 12),
        offset: u32at(b, o + 16),
        size: u32at(b, o + 20),
        link: u32at(b, o + 24),
        info: u32at(b, o + 28),
        addralign: u32at(b, o + 32),
        entsize: u32at(b, o + 36),
    }
}

fn align_up(value: u32, alignment: u32) -> u32 {
    if alignment <= 1 {
        return value;
    }
    let mask = alignment - 1;
    value.wrapping_add(mask) & !mask
}

fn checked_range(total: usize, offset: u32, size: u32) -> bool {
    (offset as usize) <= total && (size as usize) <= total - offset as usize
}

struct PendingHi16 {
    address: u32,
    symbol_value: u32,
    symbol_index: u32,
}

fn apply_relocations(
    image: &[u8],
    sections: &[Shdr],
    delta: i64,
    load_base: u32,
    is_iop_relocatable: bool,
    memory: &mut IopMemory,
) -> bool {
    if sections.is_empty() {
        return true;
    }
    let mut all_supported = true;
    let mut hi16: Vec<PendingHi16> = Vec::new();
    for relsec in sections.iter() {
        if relsec.stype != SHT_REL && relsec.stype != SHT_RELA {
            continue;
        }
        if relsec.info as usize >= sections.len() {
            continue;
        }
        let target_section = &sections[relsec.info as usize];
        let target_base = (target_section.addr as i64).wrapping_add(delta) as u32;

        let mut symbols: Vec<Sym> = Vec::new();
        if (relsec.link as usize) < sections.len() {
            let symsec = &sections[relsec.link as usize];
            if symsec.stype == SHT_SYMTAB
                && symsec.entsize as usize >= SYM_SIZE
                && checked_range(image.len(), symsec.offset, symsec.size)
            {
                let count = (symsec.size / symsec.entsize) as usize;
                for i in 0..count {
                    let o = symsec.offset as usize + i * symsec.entsize as usize;
                    symbols.push(Sym { value: u32at(image, o + 4), shndx: u16at(image, o + 14) });
                }
            }
        }

        let entry_size: u32 = if relsec.stype == SHT_RELA { relsec.entsize.max(12) } else { relsec.entsize.max(8) };
        if entry_size == 0 || !checked_range(image.len(), relsec.offset, relsec.size) {
            continue;
        }

        let mut offset: u32 = 0;
        while offset.wrapping_add(entry_size) <= relsec.size {
            let at = (relsec.offset + offset) as usize;
            let relocation_offset = u32at(image, at);
            let relocation_info = u32at(image, at + 4);
            let explicit_addend: i32 = if relsec.stype == SHT_RELA { u32at(image, at + 8) as i32 } else { 0 };
            offset += entry_size;

            let rtype = relocation_info & 0xFF;
            let symbol_index = relocation_info >> 8;
            let mut symbol_value: u32 = if is_iop_relocatable { load_base } else { 0 };
            if (symbol_index as usize) < symbols.len() {
                let symbol = &symbols[symbol_index as usize];
                if !is_iop_relocatable || symbol_index != 0 {
                    symbol_value = symbol.value;
                    if symbol.shndx != 0 {
                        symbol_value = (symbol_value as i64).wrapping_add(delta) as u32;
                    }
                }
            }

            let place64: u64 = if is_iop_relocatable {
                load_base as u64 + relocation_offset as u64
            } else {
                target_base as u64 + relocation_offset as u64
            };
            if place64 > u32::MAX as u64 {
                all_supported = false;
                continue;
            }
            let place = place64 as u32;
            if place.wrapping_add(3) >= IopMemory::RAM_SIZE {
                all_supported = false;
                continue;
            }

            let word = memory.read32(place);
            let addend: i32 = if relsec.stype == SHT_RELA { explicit_addend } else { word as i32 };
            match rtype {
                R_MIPS_NONE => {}
                R_MIPS_32 | R_MIPS_REL32 => {
                    memory.write32(place, (addend as i64).wrapping_add(symbol_value as i64) as u32);
                }
                R_MIPS_26 => {
                    let target = ((word & 0x03FF_FFFF) << 2).wrapping_add(symbol_value);
                    memory.write32(place, (word & 0xFC00_0000) | ((target >> 2) & 0x03FF_FFFF));
                }
                R_MIPS_HI16 => {
                    hi16.push(PendingHi16 { address: place, symbol_value, symbol_index });
                }
                R_MIPS_LO16 => {
                    let lo: i32 = (word & 0xFFFF) as u16 as i16 as i32;
                    let mut i = 0;
                    while i < hi16.len() {
                        if hi16[i].symbol_index != symbol_index {
                            i += 1;
                            continue;
                        }
                        let p = hi16.remove(i);
                        let hi_word = memory.read32(p.address);
                        let hi: i32 = ((hi_word & 0xFFFF) as u16 as i16 as i32) << 16;
                        let full: i64 = hi as i64 + lo as i64 + p.symbol_value as i64;
                        let relocated_hi = (((full + 0x8000) >> 16) as u32) & 0xFFFF;
                        memory.write32(p.address, (hi_word & 0xFFFF_0000) | relocated_hi);
                    }
                    let full: i64 = lo as i64 + symbol_value as i64;
                    memory.write32(place, (word & 0xFFFF_0000) | ((full as u32) & 0xFFFF));
                }
                R_MIPS_16 => {
                    let v = (addend as i64).wrapping_add(symbol_value as i64) as u32;
                    memory.write32(place, (word & 0xFFFF_0000) | (v & 0xFFFF));
                }
                _ => {
                    all_supported = false;
                }
            }
        }
    }
    all_supported
}

/// Reads a complete file of the disc image (IRX) via the host.
pub fn read_whole_host_file(host: &mut dyn IopHost, path: &str) -> Option<Vec<u8>> {
    let bytes = host.cd_read_file(path)?;
    if bytes.is_empty() || bytes.len() as u64 > MAX_IMAGE_SIZE as u64 {
        return None;
    }
    Some(bytes)
}

/// Reads an ELF from the EE RAM (module sent by SIF LOAD BUFFER).
pub fn read_elf_from_guest(host: &mut dyn IopHost, guest_address: u32) -> Option<Vec<u8>> {
    let mut head = vec![0u8; EHDR_SIZE];
    if !host.read_guest(guest_address, &mut head) {
        return None;
    }
    let h = parse_ehdr(&head)?;
    if !valid_elf_header(&h) {
        return None;
    }
    let mut required: u64 = EHDR_SIZE as u64;
    required = required.max(h.phoff as u64 + h.phentsize as u64 * h.phnum as u64);
    required = required.max(h.shoff as u64 + h.shentsize as u64 * h.shnum as u64);
    if required > MAX_IMAGE_SIZE as u64 {
        return None;
    }
    let mut bytes = vec![0u8; required as usize];
    if !host.read_guest(guest_address, &mut bytes) {
        return None;
    }
    if h.shnum != 0 && h.shentsize as usize >= SHDR_SIZE {
        for i in 0..h.shnum as usize {
            let off = h.shoff as usize + i * h.shentsize as usize;
            if off + SHDR_SIZE > bytes.len() {
                return None;
            }
            let s = parse_shdr(&bytes, off);
            if s.stype != SHT_NOBITS {
                required = required.max(s.offset as u64 + s.size as u64);
            }
        }
    }
    if h.phnum != 0 && h.phentsize as usize >= PHDR_SIZE {
        for i in 0..h.phnum as usize {
            let off = h.phoff as usize + i * h.phentsize as usize;
            if off + PHDR_SIZE > bytes.len() {
                return None;
            }
            let p = parse_phdr(&bytes, off);
            required = required.max(p.offset as u64 + p.filesz as u64);
        }
    }
    if required > MAX_IMAGE_SIZE as u64 {
        return None;
    }
    let mut full = vec![0u8; required as usize];
    if !host.read_guest(guest_address, &mut full) {
        return None;
    }
    Some(full)
}

/// Loads an ELF image into the IOP RAM (equivalent of `IopModuleLoader::load`).
pub fn load(image: &[u8], memory: &mut IopMemory, module_cursor: u32) -> IopImageLoadResult {
    let mut result = IopImageLoadResult {
        error: IopImageLoadError::MalformedImage,
        base: 0,
        size: 0,
        entry: 0,
        gp: 0,
        next_module_cursor: module_cursor,
        relocations_complete: true,
    };
    let Some(header) = parse_ehdr(image) else { return result };
    if !valid_elf_header(&header) {
        result.error = IopImageLoadError::InvalidElf;
        return result;
    }

    let mut min_vaddr = u32::MAX;
    let mut max_vaddr: u32 = 0;
    let mut has_load = false;
    let mut program_headers: Vec<Phdr> = Vec::new();
    if header.phnum != 0
        && header.phentsize as usize >= PHDR_SIZE
        && checked_range(image.len(), header.phoff, header.phentsize as u32 * header.phnum as u32)
    {
        for i in 0..header.phnum as usize {
            let p = parse_phdr(image, header.phoff as usize + i * header.phentsize as usize);
            program_headers.push(p);
            if p.ptype == PT_LOAD && p.memsz != 0 {
                has_load = true;
                min_vaddr = min_vaddr.min(p.vaddr);
                max_vaddr = max_vaddr.max(p.vaddr.wrapping_add(p.memsz));
            }
        }
    }

    let mut section_headers: Vec<Shdr> = Vec::new();
    if header.shnum != 0
        && header.shentsize as usize >= SHDR_SIZE
        && checked_range(image.len(), header.shoff, header.shentsize as u32 * header.shnum as u32)
    {
        for i in 0..header.shnum as usize {
            let s = parse_shdr(image, header.shoff as usize + i * header.shentsize as usize);
            section_headers.push(s);
            if !has_load && (s.flags & SHF_ALLOC) != 0 && s.size != 0 {
                min_vaddr = min_vaddr.min(s.addr);
                max_vaddr = max_vaddr.max(s.addr.wrapping_add(s.size));
            }
        }
    }

    if min_vaddr == u32::MAX {
        min_vaddr = 0;
    }
    let mut span = if max_vaddr > min_vaddr { max_vaddr - min_vaddr } else { 0x1000 };
    span = align_up(span, 0x100);
    let relocate = header.etype != ET_EXEC
        || max_vaddr > IopMemory::RAM_SIZE
        || (min_vaddr < super::K_MODULE_LOAD_BASE && min_vaddr != 0);
    let base: u32;
    let mut delta: i64 = 0;
    if relocate {
        base = align_up(module_cursor, 0x100);
        if base as u64 + span as u64 >= IopMemory::HEAP_BASE as u64 {
            result.error = IopImageLoadError::ArenaExhausted;
            return result;
        }
        delta = base as i64 - min_vaddr as i64;
        result.next_module_cursor = base + span;
    } else {
        base = min_vaddr;
    }

    if has_load {
        for p in program_headers.iter() {
            if p.ptype != PT_LOAD || p.memsz == 0 {
                continue;
            }
            if !checked_range(image.len(), p.offset, p.filesz) || p.memsz < p.filesz {
                return result;
            }
            let destination = (p.vaddr as i64).wrapping_add(delta) as u32;
            if destination >= IopMemory::RAM_SIZE || p.memsz > IopMemory::RAM_SIZE - destination {
                return result;
            }
            let src = &image[p.offset as usize..p.offset as usize + p.filesz as usize];
            if !memory.write_ram(destination, src) {
                return result;
            }
            if p.memsz > p.filesz && !memory.zero_ram(destination + p.filesz, (p.memsz - p.filesz) as usize) {
                return result;
            }
        }
    } else {
        let mut section_cursor = base;
        for s in section_headers.iter_mut() {
            if (s.flags & SHF_ALLOC) == 0 || s.size == 0 {
                continue;
            }
            let destination: u32;
            if s.addr != 0 {
                destination = (s.addr as i64).wrapping_add(delta) as u32;
            } else {
                section_cursor = align_up(section_cursor, s.addralign.max(4));
                destination = section_cursor;
                s.addr = (destination as i64 - delta) as u32;
                section_cursor = section_cursor.wrapping_add(s.size);
            }
            if destination >= IopMemory::RAM_SIZE || s.size > IopMemory::RAM_SIZE - destination {
                return result;
            }
            if s.stype == SHT_NOBITS {
                if !memory.zero_ram(destination, s.size as usize) {
                    return result;
                }
            } else {
                if !checked_range(image.len(), s.offset, s.size) {
                    return result;
                }
                let src = &image[s.offset as usize..s.offset as usize + s.size as usize];
                if !memory.write_ram(destination, src) {
                    return result;
                }
            }
        }
    }

    let is_iop_relocatable = header.etype == ET_SCE_IOPRELEXEC || header.etype == ET_SCE_IOPRELEXEC2;
    result.relocations_complete =
        apply_relocations(image, &section_headers, delta, base, is_iop_relocatable, memory);

    result.base = base;
    result.size = span;
    result.entry = (header.entry as i64).wrapping_add(delta) as u32;
    result.gp = 0;
    for p in program_headers.iter() {
        if p.ptype == PT_SCE_IOPMOD && p.filesz >= 12 && checked_range(image.len(), p.offset, 12) {
            let entry = u32at(image, p.offset as usize + 4);
            let gp = u32at(image, p.offset as usize + 8);
            result.entry = (entry as i64).wrapping_add(delta) as u32;
            result.gp = if gp != 0 { (gp as i64).wrapping_add(delta) as u32 } else { 0 };
            break;
        }
    }
    for p in program_headers.iter() {
        if result.gp != 0 {
            break;
        }
        if p.ptype == PT_MIPS_REGINFO && p.filesz >= 24 && checked_range(image.len(), p.offset, 24) {
            let gp = u32at(image, p.offset as usize + 20);
            result.gp = if gp != 0 { (gp as i64).wrapping_add(delta) as u32 } else { 0 };
            break;
        }
    }
    if result.gp == 0 {
        for s in section_headers.iter() {
            if s.stype == SHT_MIPS_REGINFO && s.size >= 24 && checked_range(image.len(), s.offset, 24) {
                let gp = u32at(image, s.offset as usize + 20);
                result.gp = if gp != 0 { (gp as i64).wrapping_add(delta) as u32 } else { 0 };
                break;
            }
        }
    }

    result.error = IopImageLoadError::None;
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_non_elf() {
        let mut mem = IopMemory::new();
        let r = load(&[0u8; 64], &mut mem, 0x10000);
        assert_eq!(r.error, IopImageLoadError::InvalidElf);
    }

}
