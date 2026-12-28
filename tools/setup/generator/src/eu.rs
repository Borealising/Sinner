//! German and Spanish discs: same steps as `crates/ffx-rewritten/src/eu_discs.rs`. The table holds positions and
//! checksums only, no code.

use crate::disc::CODE_SIZE;
use crate::Error;

const TABLE: &[u8] = include_bytes!("../../../../crates/ffx-rewritten/src/eu_discs.bin");

/// Increasing word positions, stored as variable-length differences.
fn positions(data: &[u8]) -> Vec<usize> {
    let (mut out, mut p, mut v, mut shift) = (Vec::new(), 0usize, 0usize, 0);
    for &x in data {
        v |= ((x & 127) as usize) << shift;
        if x & 128 != 0 {
            shift += 7;
        } else {
            p += v;
            out.push(p);
            (v, shift) = (0, 0);
        }
    }
    out
}

struct Module {
    size: u32,
    before: u32,
    jumps: usize,
    pointers: usize,
    after: u32,
}

pub struct EuTable {
    jumps: Vec<usize>,
    immediate_value: Vec<usize>,
    pointers: Vec<usize>,
    blocks: Vec<&'static [u8]>,
    modules: Vec<Module>,
}

struct Reader(&'static [u8]);

impl Reader {
    fn take(&mut self, n: usize) -> Result<&'static [u8], Error> {
        if n > self.0.len() {
            return Err(Error::new("the table of the German and Spanish discs is damaged"));
        }
        let (head, tail) = self.0.split_at(n);
        self.0 = tail;
        Ok(head)
    }

    fn number(&mut self, n: usize) -> Result<usize, Error> {
        Ok(self.take(n)?.iter().rev().fold(0, |v, &b| v << 8 | b as usize))
    }

    fn list(&mut self) -> Result<Vec<usize>, Error> {
        let n = self.number(4)?;
        Ok(positions(self.take(n)?))
    }
}

pub fn table() -> Result<EuTable, Error> {
    let mut r = Reader(TABLE);
    r.take(8)?;
    let jumps = r.list()?;
    let immediate_value = r.list()?;
    r.list()?;
    let pointers = r.list()?;
    let mut blocks = Vec::new();
    for _ in 0..r.number(4)? {
        let n = r.number(2)?;
        blocks.push(r.take(n)?);
    }
    let mut modules = Vec::new();
    for _ in 0..r.number(4)? {
        let (size, before) = (r.number(4)? as u32, r.number(4)? as u32);
        let (jumps, pointers, after) = (r.number(2)?, r.number(2)?, r.number(4)? as u32);
        modules.push(Module { size, before, jumps, pointers, after });
    }
    Ok(EuTable { jumps, immediate_value, pointers, blocks, modules })
}

/// Address in the translated program of a German or Spanish code address.
fn address(v: u32) -> u32 {
    if v < 0x1CEAE8 {
        v
    } else if v < 0x2F7FC8 {
        v.wrapping_sub(8)
    } else {
        v.wrapping_sub(0x40)
    }
}

fn jump(word: u32) -> u32 {
    word & 0xFC00_0000 | address((word & 0x03FF_FFFF) << 2) >> 2
}

fn patch(data: &mut [u8], words: &[usize], change: impl Fn(u32) -> u32) {
    for &i in words {
        if let Some(w) = data.get_mut(4 * i..4 * i + 4) {
            let v = change(u32::from_le_bytes((&*w).try_into().unwrap()));
            w.copy_from_slice(&v.to_le_bytes());
        }
    }
}

pub fn unshift_program(elf: &[u8], table: &EuTable) -> Result<Vec<u8>, Error> {
    let (start, first, second) = (0x1000, 0xCEAE8, 0x1F7FC8);
    if elf.len() < start + 0x47CB0C {
        return Err(Error::new("the game's program is truncated (damaged image)"));
    }
    let g = &elf[start..start + 0x47CB0C];
    let mut out = Vec::with_capacity(elf.len());
    for part in [&elf[..start], &g[..first], &g[first + 8..second], &g[second + 56..CODE_SIZE + 64], &elf[start + CODE_SIZE..]] {
        out.extend_from_slice(part);
    }
    out[start + CODE_SIZE..start + CODE_SIZE + 64].fill(0);
    let body = &mut out[start..];
    patch(body, &table.jumps, jump);
    patch(body, &table.immediate_value, |m| m & 0xFFFF_0000 | m.wrapping_sub(8) & 0xFFFF);
    patch(body, &table.pointers, address);
    patch(body, &[0xAD168 / 4], |_| 0x1040_0027);
    patch(body, &[0xCEAE0 / 4], |_| 0x1082_0004);
    Ok(out)
}

/// CRC-32 (the one of zlib).
fn crc32(data: &[u8]) -> u32 {
    let mut table = [0u32; 256];
    for (n, entry) in table.iter_mut().enumerate() {
        *entry = (0..8).fold(n as u32, |c, _| if c & 1 != 0 { 0xEDB8_8320 ^ c >> 1 } else { c >> 1 });
    }
    !data.iter().fold(!0u32, |c, &b| table[((c ^ b as u32) & 255) as usize] ^ c >> 8)
}

/// Brings the calls of a battle module back to the translated addresses.
pub fn unshift_module(mut data: Vec<u8>, table: &EuTable) -> Result<Vec<u8>, Error> {
    let crc = crc32(&data);
    // Like the Python dictionary: the last entry with this checksum counts.
    let Some(found) = table.modules.iter().rev().find(|m| m.before == crc) else { return Ok(data) };
    if found.size as usize != data.len() {
        return Ok(data);
    }
    let block = |n: usize| {
        table.blocks.get(n).map(|b| positions(b)).ok_or_else(|| Error::new("conversion of a battle module failed"))
    };
    patch(&mut data, &block(found.jumps)?, jump);
    patch(&mut data, &block(found.pointers)?, address);
    if crc32(&data) != found.after {
        return Err(Error::new("conversion of a battle module failed"));
    }
    Ok(data)
}
