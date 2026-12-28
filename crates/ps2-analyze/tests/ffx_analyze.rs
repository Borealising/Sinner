//! Validation of the CFG and of the jump tables against the real FFX binary.
//!
//! `FFX_ELF` = your SCES_504.91 file; without this variable, the tests check nothing.

use std::collections::HashMap;
use std::path::PathBuf;

use ps2_analyze::{Analysis, Resolution, Seed};
use ps2_elf::Elf;
use r5900::decode_at;

fn load() -> Option<(Vec<u8>, Vec<Seed>)> {
    let elf_path = PathBuf::from(std::env::var("FFX_ELF").unwrap_or_default());
    let csv_path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../data/functions_SCES_504.91.csv");
    if !elf_path.exists() || !csv_path.exists() {
        eprintln!("[skip] dump FFX absent");
        return None;
    }
    let bytes = std::fs::read(elf_path).expect("reading ELF");
    let text = std::fs::read_to_string(csv_path).expect("reading map");
    let mut seeds = Vec::new();
    for line in text.lines().skip(1) {
        let mut c = line.split(',');
        let (Some(name), Some(start), Some(end)) = (c.next(), c.next(), c.next()) else {
            continue;
        };
        let (Some(start), Some(end)) = (parse_hex(start), parse_hex(end)) else {
            continue;
        };
        seeds.push(Seed {
            name: name.to_string(),
            start,
            end,
        });
    }
    seeds.sort_unstable_by_key(|s| s.start);
    Some((bytes, seeds))
}

fn parse_hex(s: &str) -> Option<u32> {
    let s = s.trim();
    let s = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")).unwrap_or(s);
    u32::from_str_radix(s, 16).ok()
}

#[test]
fn ffx_cfg_and_jump_tables() {
    let Some((bytes, seeds)) = load() else { return };
    let elf = Elf::parse(&bytes).expect("valid ELF");
    let analysis = Analysis::run(&elf, &seeds);
    let stats = analysis.stats();

    println!(
        "functions={} blocks={} insns={} tables={} (bounded={}) targets={} jr_non_resolved={} jalr={}",
        stats.functions,
        stats.blocks,
        stats.insns,
        stats.tables,
        stats.bounded_tables,
        stats.table_targets,
        stats.unresolved_jumps,
        stats.indirect_calls
    );

    assert_eq!(stats.functions, seeds.len());
    assert!(stats.blocks > 70_000);
    assert!(stats.insns > 400_000);
    assert!(stats.direct_calls > 25_000);
    assert!(stats.returns > 8_000);

    // All the `jr` (except `jr $ra`) must be resolved, except the coroutine
    // switch `jr s0` of FUN_00171090 (the target address comes from a
    // register, it is dynamic by construction).
    let mut unresolved: Vec<(u32, u32)> = Vec::new();
    for f in &analysis.functions {
        for j in &f.jumps {
            if !j.link {
                if let Resolution::Unresolved(_) = &j.resolution {
                    unresolved.push((f.start, j.addr));
                }
            }
        }
    }
    assert_eq!(
        unresolved,
        vec![(0x00171090, 0x001710a8)],
        "one dynamic jr expected (coroutine switch)"
    );
    assert!(stats.tables > 230, "tables found: {}", stats.tables);
    assert!(
        stats.bounded_tables * 100 >= stats.tables * 95,
        "too many tables without sltiu bound"
    );

    // Each target must be aligned, decodable code.
    for f in &analysis.functions {
        for j in &f.jumps {
            if let Resolution::Table(t) = &j.resolution {
                for &target in &t.targets {
                    assert_eq!(target & 3, 0, "target not aligned {target:08x}");
                    let word = elf.read_u32(target).expect("target outside section");
                    assert!(
                        decode_at(word, target).is_valid(),
                        "target not decodable {target:08x}"
                    );
                }
            }
        }
    }

    // A switch table targets the inside of its function. We tolerate the
    // functions that Ghidra cut (the target then falls on the boundary).
    let ends: HashMap<u32, u32> = seeds.iter().map(|s| (s.start, s.end)).collect();
    let mut total = 0usize;
    let mut inside = 0usize;
    for f in &analysis.functions {
        let end = ends.get(&f.start).copied().unwrap_or(f.end);
        for j in &f.jumps {
            if let Resolution::Table(t) = &j.resolution {
                total += 1;
                if t.targets.iter().all(|&x| f.start <= x && x <= end) {
                    inside += 1;
                }
            }
        }
    }
    println!("tables inside their function: {inside}/{total}");
    assert!(
        inside * 100 >= total * 98,
        "only {inside}/{total} consistent tables"
    );
}
