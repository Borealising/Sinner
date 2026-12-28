//! Counts the decoded mnemonics in the executable segments of an ELF.
//!
//! Usage: cargo run --release -p r5900 --example mnemonics -- <elf>

use std::collections::HashMap;

use ps2_elf::Elf;
use r5900::{decode_at, Class, Flow};

fn main() {
    let path = std::env::args().nth(1).expect("usage: mnemonics <elf>");
    let bytes = std::fs::read(&path).expect("read");
    let elf = Elf::parse(&bytes).expect("elf");
    let mut counts: HashMap<&'static str, u64> = HashMap::new();
    let mut classes: HashMap<&'static str, u64> = HashMap::new();
    let mut flows: HashMap<&'static str, u64> = HashMap::new();
    let mut total = 0u64;
    for seg in &elf.segments {
        if !seg.is_executable() {
            continue;
        }
        let mut a = seg.vaddr;
        while a + 4 <= seg.vaddr + seg.filesz {
            let Some(w) = elf.read_u32(a) else { break };
            let i = decode_at(w, a);
            *counts.entry(i.mnemonic).or_default() += 1;
            *classes.entry(i.class.name()).or_default() += 1;
            let f = match i.flow {
                Flow::Next => "next",
                Flow::Branch { .. } => "branch",
                Flow::Jump { .. } => "jump",
                Flow::Indirect { .. } => "indirect",
                Flow::Return => "return",
                Flow::Trap => "trap",
            };
            *flows.entry(f).or_default() += 1;
            total += 1;
            a += 4;
        }
    }
    let mut v: Vec<_> = counts.into_iter().collect();
    v.sort_by_key(|(_, n)| std::cmp::Reverse(*n));
    println!("total {total}");
    for (name, n) in v {
        let pct = 100.0 * n as f64 / total as f64;
        if pct >= 0.001 {
            println!("{n:8} {pct:8.4}%  {name}");
        }
    }
    println!("--- classes");
    let mut c: Vec<_> = classes.into_iter().collect();
    c.sort_by_key(|(_, n)| std::cmp::Reverse(*n));
    for (k, n) in c {
        println!("{n:8}  {k}");
    }
    println!("--- flows");
    let mut f: Vec<_> = flows.into_iter().collect();
    f.sort_by_key(|(_, n)| std::cmp::Reverse(*n));
    for (k, n) in f {
        println!("{n:8}  {k}");
    }
    let _ = Class::Core;
}
