//! CLI: emits a Rust crate recompiled from a PS2 ELF and its
//! function map.
//!
//! Usage:
//!   ps2-emit <elf> <map.csv> <output> [--chunk N] [--package NAME] [--entry ADDR]

use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().collect();
    match ps2_emit::driver::run(&args, &mut std::io::stdout()) {
        Ok(()) => ExitCode::SUCCESS,
        Err((status, message)) => {
            eprintln!("{message}");
            ExitCode::from(status)
        }
    }
}
