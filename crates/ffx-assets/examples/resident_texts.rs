//! Which language-dependent files does a saved RAM image hold, where, and how large are they in each language?
//! resident_texts <iso> <snapshot> <offset of RAM in the snapshot> <other iso>...
use ffx_assets::{iso::Iso, language_pack};
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let mut iso = Iso::open_data(a[1].as_ref()).unwrap();
    let mut others: Vec<Iso> = a[4..].iter().map(|p| Iso::open_data(p.as_ref()).unwrap()).collect();
    let snap = std::fs::read(&a[2]).unwrap();
    let base: usize = a[3].parse().unwrap();
    let ram = &snap[base..(base + 0x200_0000).min(snap.len())];
    let mut index = std::collections::HashMap::<[u8; 16], Vec<u32>>::new();
    for i in (0..ram.len() - 16).step_by(16) { if ram[i..i + 16].iter().any(|&b| b != 0) { index.entry(ram[i..i + 16].try_into().unwrap()).or_default().push(i as u32); } }
    for n in language_pack::replaceable() {
        let Ok(f) = iso.read_data(n) else { continue };
        if f.len() < 64 { continue }
        // Votes: address of the file start according to each block found once in RAM.
        let mut votes = std::collections::HashMap::<i64, usize>::new();
        for (k, b) in f.chunks_exact(16).enumerate() { if let Some(v) = index.get(b) { if v.len() < 4 { for &p in v { *votes.entry(p as i64 - k as i64 * 16).or_default() += 1; } } } }
        let Some((at, n_ok)) = votes.into_iter().max_by_key(|v| v.1) else { continue };
        if n_ok * 16 * 5 < f.len() && n_ok < 8 { continue }
        let sizes: Vec<usize> = others.iter_mut().map(|o| o.read_data(n).map_or(0, |f| f.len())).collect();
        println!("{n} at {at:#x} blocks {n_ok}/{} size {} others {:?}", f.len() / 16, f.len(), sizes);
    }
}
