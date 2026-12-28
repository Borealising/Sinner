//! Generator of the 0x01B00000 modules, translated in advance.
//! Usage: gen-modules <modules.bin> <interpreted_ops.rs> <output> [--measure]   (run by tools/generate.py)
//! Output: `<output>/aot_NN/`, `<output>/aot/src/tables.rs` and `words.bin`.
//! Semantics: the body of each instruction is the text of `interpreted_ops.rs` (that of the interpreter).
//! The fields that change from one module to another (internal addresses) are read again in RAM at run time.
use std::path::Path;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).filter(|a| a != "--measure").collect();
    let measure = std::env::args().any(|a| a == "--measure");
    let [input, ops, output] = &args[..] else {
        eprintln!("usage: gen-modules <modules.bin> <interpreted_ops.rs> <output> [--measure]");
        std::process::exit(2);
    };
    gen_modules::run(Path::new(input), Path::new(ops), Path::new(output), measure, &mut std::io::stdout());
}
