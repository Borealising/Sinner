//! Command-line tool: `p2s-import <input.p2s|folder_value> <output.ffxsnap> [--report f.json] [--pc 0xA] [--sched N]`.

use std::path::Path;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() < 3 {
        eprintln!("usage: p2s-import <input.p2s|extracted_dir> <output.ffxsnap> [--report file.json] [--pc 0xADDR] [--sched N]");
        std::process::exit(2);
    }
    let mut report_value = None;
    let mut options = p2s_import::Options::default();
    let mut rest = args[3..].iter();
    while let Some(a) = rest.next() {
        match a.as_str() {
            "--report" => report_value = rest.next(),
            "--pc" => options.pc = rest.next().and_then(|s| u32::from_str_radix(s.trim_start_matches("0x"), 16).ok()),
            "--sched" => options.sched = rest.next().and_then(|s| s.parse().ok()).unwrap_or(0),
            other_value => eprintln!("option ignored: {other_value}"),
        }
    }
    match p2s_import::convert_report(Path::new(&args[1]), Path::new(&args[2]), &options) {
        Ok(r) => {
            let json = format!(
                "{{\"pc_original\":{},\"pc_original_hex\":\"0x{:08x}\",\"pc_resumed\":{},\"pc_resumed_hex\":\"0x{:08x}\",\"frame_counter_0x78B110\":{},\"vblank_frames\":{},\"n_threads_kernel\":{},\"n_semas_kernel\":0,\"n_io\":{},\"n_gs_priv\":{},\"has_iop\":{},\"has_spu2\":{},\"has_vu0\":{},\"has_vu1\":{},\"ee_ram\":33554432,\"scratchpad\":{},\"vram\":4194304}}",
                r.pc_original, r.pc_original, r.pc_resumed, r.pc_resumed, r.images, r.images, r.n_threads, r.n_io, r.n_gs_priv,
                r.has_iop, r.has_spu2, r.has_vu0, r.has_vu1, r.scratchpad
            );
            if let Some(f) = report_value {
                let _ = std::fs::write(f, &json);
            }
            eprintln!("{json}");
        }
        Err(e) => {
            eprintln!("p2s-import: error: {e}");
            std::process::exit(1);
        }
    }
}
