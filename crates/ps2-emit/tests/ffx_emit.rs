//! Validation of the emission against the real FFX (France) dump.
//!
//! `FFX_ELF` = your SCES_504.91 file; without this variable, the tests check nothing.

use std::path::PathBuf;

use ps2_analyze::{Analysis, Seed};
use ps2_elf::Elf;
use ps2_emit::{emit_crate, Names, Options};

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
    let s = s
        .strip_prefix("0x")
        .or_else(|| s.strip_prefix("0X"))
        .unwrap_or(s);
    u32::from_str_radix(s, 16).ok()
}

#[test]
fn emits_the_whole_executable() {
    let Some((bytes, seeds)) = load() else { return };
    let elf = Elf::parse(&bytes).expect("valid ELF");
    let analysis = Analysis::run(&elf, &seeds);
    let names = Names::from_analysis(&analysis);
    let opts = Options {
        chunk: 400,
        ..Options::default()
    };
    let gen = emit_crate(&analysis, &names, &opts);
    let st = gen.stats.clone();

    println!(
        "functions={} modules={} blocks={} instructions={} calls={} non_resolved={} tail={} non_traduites={}",
        st.functions,
        st.modules,
        st.blocks,
        st.instructions,
        st.calls,
        st.unresolved_calls,
        st.tail_jumps,
        st.unimplemented
    );

    assert_eq!(st.functions, seeds.len());
    assert!(st.modules >= 20);
    assert!(st.blocks > 70_000);
    assert!(st.instructions > 400_000);
    assert!(st.calls > 25_000);
    assert!(
        st.unresolved_calls < 500,
        "too many unresolved calls: {}",
        st.unresolved_calls
    );

    // Each function is defined once, and only once.
    let defs: usize = gen
        .files
        .iter()
        .filter(|f| f.path.starts_with("src/f") && f.path.ends_with(".rs"))
        .map(|f| f.text.matches("\npub fn ").count())
        .sum();
    assert_eq!(defs, st.functions, "function definitions");

    // The dispatch contains one entry per function.
    let dispatch = gen.file("src/dispatch.rs").expect("dispatch.rs");
    assert_eq!(dispatch.matches("    (0x").count(), st.functions);

    // Rust identifiers are all distinct (otherwise the crate does not compile).
    let mut names: Vec<&str> = Vec::new();
    for f in gen.files.iter().filter(|f| f.path.starts_with("src/f")) {
        for line in f.text.lines() {
            if let Some(rest) = line.strip_prefix("pub fn ") {
                let name = rest.split('(').next().unwrap();
                names.push(name);
            }
        }
    }
    names.sort_unstable();
    let before = names.len();
    names.dedup();
    assert_eq!(before, names.len(), "duplicate function names");
}
