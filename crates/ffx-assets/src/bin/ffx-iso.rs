//! Inspection tool: `ffx-iso <iso> toc` | `extract_value <index> <output>` | `find_value <iso> <fichier_motifs> [max_octets]`
use ffx_assets::iso::Iso;
use std::path::Path;

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let mut iso = Iso::open_data(Path::new(&a[1])).expect("iso");
    match a[2].as_str() {
        "toc" => {
            for e in &iso.inputs {
                println!("{}\t{}\t{}\t{}\t{}", e.index, e.sector_value, e.compressed as u8, e.separator as u8, e.disc_size);
            }
        }
        "extract" => {
            let i: u32 = a[3].parse().unwrap();
            std::fs::write(&a[4], iso.read_data(i).unwrap()).unwrap();
        }
        "find" => {
            // each line of the pattern file: hex; prints file index + offset
            let patterns: Vec<Vec<u8>> = std::fs::read_to_string(&a[3]).unwrap().lines().filter(|l| !l.is_empty()).map(|l| {
                (0..l.len() / 2).map(|i| u8::from_str_radix(&l[2 * i..2 * i + 2], 16).unwrap()).collect()
            }).collect();
            let max: u64 = a.get(4).map(|s| s.parse().unwrap()).unwrap_or(64 << 20);
            // index of the first 8 bytes of each pattern, one lookup per position
            use std::collections::HashMap;
            let mut head: HashMap<u64, Vec<usize>> = HashMap::new();
            for (k, m) in patterns.iter().enumerate() {
                head.entry(u64::from_le_bytes(m[..8].try_into().unwrap())).or_default().push(k);
            }
            let n = iso.inputs.len() as u32;
            for i in 0..n {
                let e = iso.inputs[i as usize];
                if e.separator || e.disc_size == 0 || e.disc_size > max { continue; }
                let Ok(d) = iso.read_data(i) else { continue };
                if d.len() < 8 { continue; }
                for p in 0..d.len() - 7 {
                    let t = u64::from_le_bytes(d[p..p + 8].try_into().unwrap());
                    if let Some(ks) = head.get(&t) {
                        for &k in ks {
                            if d[p..].starts_with(&patterns[k]) {
                                println!("pattern {} file {} offset {} (size {})", k, i, p, d.len());
                            }
                        }
                    }
                }
            }
        }
        "balaie" => {
            // scans <iso> <catalog.tsv> <png_dir>: descriptors of all textures + PNGs of a varied sample
            use ffx_assets::cache::{CacheTextures, CatalogueInput, TexId};
            use ffx_assets::scan::descriptors;
            use ffx_assets::texture::write_png;
            use std::collections::BTreeMap;
            let mut tsv = String::from("file\toffset\tpsm\twidth\theight\tfile_palette\toffset_palette\tformat_palette\tdbp\tdbw\n");
            let mut per_psm: BTreeMap<u8, usize> = BTreeMap::new();
            let mut per_file: BTreeMap<u32, Vec<CatalogueInput>> = BTreeMap::new();
            let n = iso.inputs.len() as u32;
            for i in 0..n {
                let e = iso.inputs[i as usize];
                if e.separator || e.disc_size == 0 || e.disc_size > (64 << 20) { continue; }
                let Ok(d) = iso.read_data(i) else { continue };
                for ds in descriptors(&d) {
                    *per_psm.entry(ds.psm).or_default() += 1;
                    let ent = CatalogueInput { id: TexId { file_value: i, offset: ds.data_value() as u32 }, psm: ds.psm, width_value: ds.width_value as usize, height_value: ds.height_value as usize, palette: None, format_palette: 0, tbw: ds.dbw, stream_ct32: ds.psm == 20 };
                    tsv.push_str(&format!("{}\t{}\t{}\t{}\t{}\t-\t-\t0\t{}\t{}\n", i, ent.id.offset, ds.psm, ds.width_value, ds.height_value, ds.dbp, ds.dbw));
                    per_file.entry(i).or_default().push(ent);
                }
            }
            std::fs::write(&a[3], tsv).unwrap();
            let total: usize = per_file.values().map(|v| v.len()).sum();
            println!("textures found: {total} in {} files; per psm: {:?}", per_file.len(), per_psm);
            // sample: only the 8-bit indices (psm 19), the only formats whose ISO bytes are
            // in reading order (the 4-bit and 8H/4H planes are in another order: see the report);
            // round-robin over the files, at most 4 textures per file
            std::fs::create_dir_all(&a[4]).unwrap();
            let max: usize = a.get(5).map(|s| s.parse().unwrap()).unwrap_or(300);
            let mut cache = CacheTextures::new_value(Iso::open_data(Path::new(&a[1])).unwrap());
            let mut written_value = 0;
            'turn: for rank in 0..4 {
                for (f, v) in &per_file {
                    let cand: Vec<&CatalogueInput> = v.iter().filter(|e| e.psm == 19).collect();
                    let Some(e) = cand.get(rank * (cand.len() / 4).max(1)).copied() else { continue };
                    if e.width_value * e.height_value < 32 * 32 { continue; }
                    let Ok(px) = cache.rgba(e) else { continue };
                    if px.chunks(4).all(|p| p == &px[..4]) { continue; }
                    let name_value = format!("iso{}_o{}_{}x{}_psm{}{}.png", f, e.id.offset, e.width_value, e.height_value, e.psm, "_gray");
                    write_png(&Path::new(&a[4]).join(name_value), e.width_value, e.height_value, &px).unwrap();
                    written_value += 1;
                    if written_value >= max { break 'turn; }
                }
            }
            println!("PNG written: {written_value}");
        }
        _ => eprintln!("unknown command"),
    }
}
