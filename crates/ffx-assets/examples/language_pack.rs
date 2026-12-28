//! Extracts or checks a language pack.
//!
//! `language_pack extract <other.iso> <out.bin> [base.iso]`
//! `language_pack verify <base.iso> [<pack.bin> <its iso>]...`: reads every file through the virtual disc, in each language, and
//! compares it with the disc of that language.
use ffx_assets::{iso::Iso, language_pack};
use std::path::Path;

fn main() -> std::io::Result<()> {
    let a: Vec<String> = std::env::args().skip(1).collect();
    match a.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["extract", iso, out, ref rest @ ..] => {
            let l = language_pack::extract(Path::new(iso), rest.first().map(Path::new), Path::new(out), |_| ())?;
            println!("{}: {out}, {} bytes", l.name(), std::fs::metadata(out)?.len());
        }
        ["verify", base, ref others @ ..] => {
            // others: pack, disc it comes from, pack, disc...
            let base = Path::new(base);
            let own = language_pack::disc_language(base).expect("base disc");
            let mut sources = vec![(own, Iso::open_data(base)?)];
            for p in others.chunks_exact(2) { sources.push((language_pack::disc_language(Path::new(p[1])).expect("source disc"), Iso::open_data(Path::new(p[1]))?)); }
            language_pack::prepare(base, &others.chunks_exact(2).map(|p| p[0].into()).collect::<Vec<_>>())?;
            let mut virt = Iso::open_data(base)?;
            let places: Vec<_> = virt.inputs.iter().map(|e| e.sector_value).collect();
            for (language, source) in &mut sources {
                assert!(language_pack::select(*language));
                assert!(virt.inputs.iter().map(|e| e.sector_value).eq(places.iter().copied()));
                let (mut same, mut absent, mut unlike) = (0, 0, Vec::new());
                for i in 16..virt.inputs.len() as u32 {
                    if (9072..=9785).contains(&i) || virt.inputs[i as usize].disc_size > 4 << 20 { continue; }
                    let Some(n) = language_pack::source_number(i, *language) else { absent += 1; continue };
                    let (x, y) = (virt.read_raw(i)?, source.read_raw(n)?);
                    if x.len() >= y.len() && x[..y.len()] == y[..] && x[y.len()..].iter().all(|&b| b == 0) { same += 1 } else { unlike.push(i) }
                }
                println!("{} selected on the {} disc: {same} files as on its own disc, {absent} absent there, {} unlike {:?}", language.name(), own.name(), unlike.len(), &unlike[..unlike.len().min(12)]);
            }
        }
        _ => eprintln!("usage: language_pack extract <other.iso> <out.bin> [base.iso] | verify <base.iso> [<pack.bin> <its iso>]..."),
    }
    Ok(())
}
