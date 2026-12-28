//! dump_files <iso> <output prefix> <common number>... : decoded files, numbered as on the four non-English discs.
use ffx_assets::{iso::Iso, language_pack as lp};
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let l = lp::disc_language(a[1].as_ref()).unwrap();
    let mut iso = Iso::open_data(a[1].as_ref()).unwrap();
    for n in &a[3..] { let n: u32 = n.parse().unwrap(); if let Some(s) = lp::source_number(n, l) { std::fs::write(format!("{}{n}", a[2]), iso.read_data(s).unwrap()).unwrap(); } }
}
