//! CLI: builds the CFG of a PS2 executable and resolves the jump tables.
//!
//! Usage:
//!   ps2-analyze <elf> <map.csv> [output.toml]
//!
//! The CSV map must contain the columns `name_value,start_data,end_value,size_value` (Ghidra export
//! format used by the project).

use std::fmt::Write as _;
use std::path::Path;
use std::process::ExitCode;

use ps2_analyze::{Analysis, Resolution, Seed};
use ps2_elf::Elf;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().collect();
    if args.len() < 3 {
        eprintln!("usage: ps2-analyze <elf> <map.csv> [output.toml]");
        return ExitCode::from(2);
    }

    let bytes = match std::fs::read(&args[1]) {
        Ok(b) => b,
        Err(e) => {
            eprintln!("cannot read {}: {e}", args[1]);
            return ExitCode::FAILURE;
        }
    };
    let elf = match Elf::parse(&bytes) {
        Ok(e) => e,
        Err(e) => {
            eprintln!("invalid ELF: {e}");
            return ExitCode::FAILURE;
        }
    };
    let seeds = match load_seeds(Path::new(&args[2])) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("unreadable map {}: {e}", args[2]);
            return ExitCode::FAILURE;
        }
    };

    let analysis = Analysis::run(&elf, &seeds);
    let stats = analysis.stats();

    println!("ELF        : {} ({:?})", args[1], elf.endian);
    println!("functions  : {}", stats.functions);
    println!("blocks      : {}", stats.blocks);
    println!("instructions: {}", stats.insns);
    println!("jal calls: {}", stats.direct_calls);
    println!("jr$ra returns: {}", stats.returns);
    println!("const jumps: {}", stats.constant_jumps);
    println!(
        "tables      : {} ({} bounded by sltiu)",
        stats.tables, stats.bounded_tables
    );
    println!("entries read: {}", stats.table_entries);
    println!("targets      : {}", stats.table_targets);
    println!("unresolved jr : {}", stats.unresolved_jumps);
    println!(
        "jalr calls: {} ({} resolved, {} dynamic)",
        stats.indirect_calls, stats.resolved_calls, stats.unresolved_calls
    );

    let mut unresolved_lines = String::new();
    let mut shown = 0;
    for f in &analysis.functions {
        for j in &f.jumps {
            if j.link {
                continue;
            }
            if let Resolution::Unresolved(reason) = &j.resolution {
                let _ = writeln!(
                    unresolved_lines,
                    "0x{:08x}  {}  {}  ({})",
                    j.addr, f.name, reason, f.name
                );
                shown += 1;
            }
        }
    }
    if shown > 0 {
        println!("\nfirst unresolved jr jumps:");
        for line in unresolved_lines.lines().take(20) {
            println!("  {line}");
        }
    }

    if let Some(out) = args.get(3) {
        match write_toml(&analysis, out) {
            Ok(n) => println!("\n{n} tables written to {out}"),
            Err(e) => {
                eprintln!("cannot write {out}: {e}");
                return ExitCode::FAILURE;
            }
        }
    }

    ExitCode::SUCCESS
}

fn load_seeds(path: &Path) -> std::io::Result<Vec<Seed>> {
    let text = std::fs::read_to_string(path)?;
    let mut seeds = Vec::new();
    for line in text.lines().skip(1) {
        let mut cols = line.split(',');
        let (Some(name), Some(start), Some(end)) = (cols.next(), cols.next(), cols.next()) else {
            continue;
        };
        let (Some(start), Some(end)) = (parse_hex(start), parse_hex(end)) else {
            continue;
        };
        seeds.push(Seed {
            name: name.trim().to_string(),
            start,
            end,
        });
    }
    seeds.sort_unstable_by_key(|s| s.start);
    Ok(seeds)
}

fn parse_hex(s: &str) -> Option<u32> {
    let s = s.trim();
    let s = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")).unwrap_or(s);
    u32::from_str_radix(s, 16).ok()
}

fn write_toml(analysis: &Analysis, out: &str) -> std::io::Result<usize> {
    let stats = analysis.stats();
    let mut s = String::new();
    let _ = writeln!(s, "# ps2-analyze: resolved jump tables");
    let _ = writeln!(s, "[summary]");
    let _ = writeln!(s, "functions = {}", stats.functions);
    let _ = writeln!(s, "blocks = {}", stats.blocks);
    let _ = writeln!(s, "instructions = {}", stats.insns);
    let _ = writeln!(s, "tables = {}", stats.tables);
    let _ = writeln!(s, "bounded_tables = {}", stats.bounded_tables);
    let _ = writeln!(s, "unresolved_jumps = {}", stats.unresolved_jumps);
    let _ = writeln!(s, "indirect_calls = {}", stats.indirect_calls);
    let _ = writeln!(s, "unresolved_calls = {}", stats.unresolved_calls);
    let _ = writeln!(s);

    let mut count = 0;
    for f in &analysis.functions {
        for j in &f.jumps {
            if let Resolution::Table(t) = &j.resolution {
                let _ = writeln!(s, "[[table]]");
                let _ = writeln!(s, "function = \"{}\"", f.name);
                let _ = writeln!(s, "function_start = 0x{:08x}", f.start);
                let _ = writeln!(s, "jr = 0x{:08x}", j.addr);
                let _ = writeln!(s, "base = 0x{:08x}", t.base);
                let _ = writeln!(s, "count = {}", t.count);
                let _ = writeln!(s, "shift = {}", t.shift);
                let _ = writeln!(s, "addend = 0x{:08x}", t.addend);
                let _ = writeln!(s, "bounded = {}", t.bounded);
                let _ = writeln!(s, "targets = [{}]", join_hex(&t.targets));
                let _ = writeln!(s);
                count += 1;
            }
        }
    }
    std::fs::write(out, s)?;
    Ok(count)
}

fn join_hex(v: &[u32]) -> String {
    v.iter()
        .map(|x| format!("0x{x:08x}"))
        .collect::<Vec<_>>()
        .join(", ")
}
