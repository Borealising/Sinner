//! Minimal, dependency-free ELF32 reader for PlayStation 2 executables.
//!
//! PS2 retail executables are normally big-endian, but converted/homebrew
//! images exist in little-endian form (this project's FFX dump is one of
//! them), so the reader honours `EI_DATA` instead of assuming an endianness.

use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Endian {
    Little,
    Big,
}

impl Endian {
    #[inline]
    pub fn u16(self, b: &[u8]) -> u16 {
        let a = [b[0], b[1]];
        match self {
            Endian::Little => u16::from_le_bytes(a),
            Endian::Big => u16::from_be_bytes(a),
        }
    }

    #[inline]
    pub fn u32(self, b: &[u8]) -> u32 {
        let a = [b[0], b[1], b[2], b[3]];
        match self {
            Endian::Little => u32::from_le_bytes(a),
            Endian::Big => u32::from_be_bytes(a),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    TooShort { need: usize, got: usize },
    BadMagic,
    NotElf32(u8),
    BadEndian(u8),
    BadSectionTable,
    BadProgramTable,
    BadStringTable,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::TooShort { need, got } => {
                write!(f, "file too short: {got} bytes, {need} required")
            }
            Error::BadMagic => write!(f, "invalid ELF magic"),
            Error::NotElf32(class) => write!(f, "ELF class {class} not supported (ELF32 expected)"),
            Error::BadEndian(e) => write!(f, "invalid endianness EI_DATA={e}"),
            Error::BadSectionTable => write!(f, "invalid section table"),
            Error::BadProgramTable => write!(f, "invalid segment table"),
            Error::BadStringTable => write!(f, "invalid section name table"),
        }
    }
}

impl std::error::Error for Error {}

pub const SHT_PROGBITS: u32 = 1;
pub const SHT_NOBITS: u32 = 8;
pub const SHF_ALLOC: u32 = 0x2;
pub const SHF_EXECINSTR: u32 = 0x4;
pub const PT_LOAD: u32 = 1;

#[derive(Debug)]
pub struct Section<'a> {
    pub name: &'a str,
    pub sh_type: u32,
    pub flags: u32,
    pub addr: u32,
    pub offset: u32,
    pub size: u32,
    pub data: &'a [u8],
}

impl Section<'_> {
    #[inline]
    pub fn is_executable(&self) -> bool {
        self.flags & SHF_EXECINSTR != 0
    }

    #[inline]
    pub fn is_alloc(&self) -> bool {
        self.flags & SHF_ALLOC != 0
    }

    /// True if the section occupies memory initialised from the file.
    #[inline]
    pub fn is_loaded(&self) -> bool {
        self.is_alloc() && self.sh_type == SHT_PROGBITS
    }

    #[inline]
    pub fn end(&self) -> u32 {
        self.addr.saturating_add(self.size)
    }

    #[inline]
    pub fn contains(&self, addr: u32) -> bool {
        addr >= self.addr && addr < self.end()
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Segment {
    pub kind: u32,
    pub offset: u32,
    pub vaddr: u32,
    pub filesz: u32,
    pub memsz: u32,
    pub flags: u32,
}

impl Segment {
    #[inline]
    pub fn is_load(&self) -> bool {
        self.kind == PT_LOAD
    }
    #[inline]
    pub fn is_executable(&self) -> bool {
        self.flags & 1 != 0
    }
}

#[derive(Debug)]
pub struct Elf<'a> {
    pub endian: Endian,
    pub entry: u32,
    pub sections: Vec<Section<'a>>,
    pub segments: Vec<Segment>,
}

impl<'a> Elf<'a> {
    pub fn parse(data: &'a [u8]) -> Result<Self, Error> {
        if data.len() < 52 {
            return Err(Error::TooShort { need: 52, got: data.len() });
        }
        if &data[0..4] != b"\x7fELF" {
            return Err(Error::BadMagic);
        }
        if data[4] != 1 {
            return Err(Error::NotElf32(data[4]));
        }
        let endian = match data[5] {
            1 => Endian::Little,
            2 => Endian::Big,
            other => return Err(Error::BadEndian(other)),
        };

        let entry = endian.u32(&data[0x18..]);
        let phoff = endian.u32(&data[0x1c..]) as usize;
        let shoff = endian.u32(&data[0x20..]) as usize;
        let phentsize = endian.u16(&data[0x2a..]) as usize;
        let phnum = endian.u16(&data[0x2c..]) as usize;
        let shentsize = endian.u16(&data[0x2e..]) as usize;
        let shnum = endian.u16(&data[0x30..]) as usize;
        let shstrndx = endian.u16(&data[0x32..]) as usize;

        let mut segments = Vec::with_capacity(phnum);
        if phnum > 0 {
            if phentsize < 32 || phoff + phentsize * phnum > data.len() {
                return Err(Error::BadProgramTable);
            }
            for i in 0..phnum {
                let o = phoff + i * phentsize;
                segments.push(Segment {
                    kind: endian.u32(&data[o..]),
                    offset: endian.u32(&data[o + 4..]),
                    vaddr: endian.u32(&data[o + 8..]),
                    filesz: endian.u32(&data[o + 16..]),
                    memsz: endian.u32(&data[o + 20..]),
                    flags: endian.u32(&data[o + 24..]),
                });
            }
        }

        // Raw section entries: (name_off, type, flags, addr, offset, size).
        let mut raw = Vec::with_capacity(shnum);
        let mut names: &[u8] = &[];
        if shnum > 0 {
            if shentsize < 40 || shoff + shentsize * shnum > data.len() {
                return Err(Error::BadSectionTable);
            }
            for i in 0..shnum {
                let o = shoff + i * shentsize;
                raw.push((
                    endian.u32(&data[o..]) as usize,
                    endian.u32(&data[o + 4..]),
                    endian.u32(&data[o + 8..]),
                    endian.u32(&data[o + 12..]),
                    endian.u32(&data[o + 16..]) as usize,
                    endian.u32(&data[o + 20..]) as usize,
                ));
            }
            if shstrndx >= raw.len() {
                return Err(Error::BadStringTable);
            }
            let (_, _, _, _, noff, nsize) = raw[shstrndx];
            names = data
                .get(noff..noff.saturating_add(nsize))
                .ok_or(Error::BadStringTable)?;
        }

        let mut sections = Vec::with_capacity(raw.len());
        for (name_off, sh_type, flags, addr, offset, size) in raw {
            let name = if name_off < names.len() {
                let tail = &names[name_off..];
                let end = tail.iter().position(|&b| b == 0).unwrap_or(tail.len());
                std::str::from_utf8(&tail[..end]).unwrap_or("<invalid>")
            } else {
                ""
            };
            let file_data = if sh_type == SHT_NOBITS {
                &data[0..0]
            } else {
                match offset.checked_add(size) {
                    Some(end) if end <= data.len() => &data[offset..end],
                    _ => &data[0..0],
                }
            };
            sections.push(Section {
                name,
                sh_type,
                flags,
                addr: addr as u32,
                offset: offset as u32,
                size: size as u32,
                data: file_data,
            });
        }

        Ok(Elf { endian, entry, sections, segments })
    }

    /// Loaded section in memory that contains `addr`.
    pub fn section_at(&self, addr: u32) -> Option<&Section<'a>> {
        self.sections.iter().find(|s| s.is_loaded() && s.contains(addr))
    }

    pub fn executable_sections(&self) -> impl Iterator<Item = &Section<'a>> {
        self.sections.iter().filter(|s| s.is_executable() && s.size > 0)
    }

    /// First executable section (`.text` on PS2).
    pub fn text(&self) -> Option<&Section<'a>> {
        self.executable_sections().max_by_key(|s| s.size)
    }

    pub fn read_bytes(&self, addr: u32, len: usize) -> Option<&'a [u8]> {
        let s = self.section_at(addr)?;
        let off = addr.checked_sub(s.addr)? as usize;
        s.data.get(off..off.checked_add(len)?)
    }

    pub fn read_u32(&self, addr: u32) -> Option<u32> {
        let b = self.read_bytes(addr, 4)?;
        Some(self.endian.u32(b))
    }

    /// Start addresses of all the executable sections, in increasing order.
    pub fn executable_ranges(&self) -> Vec<(u32, u32)> {
        let mut v: Vec<(u32, u32)> = self
            .executable_sections()
            .map(|s| (s.addr, s.addr + s.size))
            .collect();
        v.sort_unstable();
        v
    }
}

/// Encodes an instruction word to the requested endianness (useful for the tests).
pub fn encode_u32(endian: Endian, value: u32) -> [u8; 4] {
    match endian {
        Endian::Little => value.to_le_bytes(),
        Endian::Big => value.to_be_bytes(),
    }
}
