//! Validation of the decoder against the real FFX (France) binary.
//!
//! `FFX_ELF` = your SCES_504.91 file; without this variable, the tests check nothing, so that
//! the crate stays usable on a machine without a dump.

use std::path::PathBuf;

use ps2_elf::Elf;
use r5900::{decode_at, Class};

fn elf_path() -> PathBuf {
    PathBuf::from(std::env::var("FFX_ELF").unwrap_or_default())
}

fn csv_path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../data/functions_SCES_504.91.csv")
}

struct Fixture {
    bytes: Vec<u8>,
}

impl Fixture {
    fn load() -> Option<Self> {
        let p = elf_path();
        if !p.exists() {
            eprintln!("[skip] {} absent", p.display());
            return None;
        }
        Some(Fixture { bytes: std::fs::read(p).expect("reading ELF") })
    }
}

#[test]
fn elf_header_matches_known_dump() {
    let Some(fx) = Fixture::load() else { return };
    let elf = Elf::parse(&fx.bytes).expect("valid ELF");
    assert_eq!(elf.endian, ps2_elf::Endian::Little, "this image is converted to LE");
    assert_eq!(elf.entry, 0x0010_0008);
    let text = elf.text().expect("section .text");
    assert_eq!(text.name, ".text");
    assert_eq!(text.addr, 0x0010_0000);
    // 524,583 words of 4 bytes, measured by the Ghidra analysis.
    assert_eq!(text.size, 524_583 * 4);
    assert!(text.is_executable());
}

#[test]
fn every_function_start_decodes() {
    let Some(fx) = Fixture::load() else { return };
    let elf = Elf::parse(&fx.bytes).expect("valid ELF");
    let csv = std::fs::read_to_string(csv_path()).expect("function map");

    let mut checked = 0usize;
    let mut invalid = Vec::new();
    for line in csv.lines().skip(1) {
        let mut cols = line.split(',');
        let _name = cols.next();
        let Some(start) = cols.next() else { continue };
        let Ok(addr) = u32::from_str_radix(start.trim_start_matches("0x"), 16) else {
            continue;
        };
        let Some(word) = elf.read_u32(addr) else { continue };
        let insn = decode_at(word, addr);
        checked += 1;
        if !insn.is_valid() {
            invalid.push((addr, word));
        }
    }

    assert!(checked > 9000, "only {checked} entry points verified");
    // The boundaries must fall on a decodable instruction.
    assert_eq!(
        invalid.len(),
        0,
        "{} frontieres non decodables (ex: {:08x?})",
        invalid.len(),
        &invalid[..invalid.len().min(5)]
    );
}

#[test]
fn text_section_decode_report() {
    let Some(fx) = Fixture::load() else { return };
    let elf = Elf::parse(&fx.bytes).expect("valid ELF");
    let text = elf.text().expect("section .text");

    let mut total = 0usize;
    let mut invalid = 0usize;
    let mut per_class = std::collections::BTreeMap::new();

    let mut addr = text.addr;
    let end = text.addr + text.size;
    while addr + 4 <= end {
        let word = elf.read_u32(addr).unwrap();
        let insn = decode_at(word, addr);
        total += 1;
        if !insn.is_valid() {
            invalid += 1;
        }
        *per_class.entry(insn.class.name()).or_insert(0usize) += 1;
        addr += 4;
    }

    let pct = 100.0 * invalid as f64 / total as f64;
    println!(
        "text words: {total}  invalid: {invalid} ({pct:.3}%)  classes: {per_class:?}"
    );
    assert!(total > 500_000);
    // .text contains inline data (jump tables, constants):
    // a small rate of invalid words is normal; a high rate means a hole
    // in the opcode tables.
    assert!(pct < 1.0, "invalid rate too high: {pct:.3}%");

    // Distribution measured on this image (.text words):
    // core 470k, fpu 31k, vu 16k, mmi 2.5k, lq 1.0k, sq 1.5k.
    assert!(per_class.get("core").copied().unwrap_or(0) > 300_000);
    assert!(per_class.get("mmi").copied().unwrap_or(0) > 2_000);
    assert!(per_class.get("fpu").copied().unwrap_or(0) > 10_000);
    assert!(per_class.get("vu").copied().unwrap_or(0) > 10_000);
    assert!(per_class.get("lq").copied().unwrap_or(0) > 500);
    assert!(per_class.get("sq").copied().unwrap_or(0) > 500);
    let _ = Class::Invalid;
}
