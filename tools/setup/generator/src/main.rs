//! Test command line of the generator.

use std::path::Path;
use std::process::ExitCode;
use std::time::Instant;

use openfayth_generator::{check_disc, generate, stub};

const USAGE: &str = "usage:
  openfayth-generator check <disc.iso>
  openfayth-generator generate <root> <disc.iso> <out>
  openfayth-generator stub <root> <out>";

fn main() -> ExitCode {
    let args: Vec<std::ffi::OsString> = std::env::args_os().skip(1).collect();
    let paths: Vec<&Path> = args.iter().skip(1).map(Path::new).collect();
    let started = Instant::now();
    let result = match (args.first().and_then(|a| a.to_str()), paths.as_slice()) {
        (Some("check"), [iso]) => check_disc(iso).map(|d| println!("{} ({}): supported", d.serial, d.language)),
        (Some("generate"), [root, iso, out]) => {
            let mut last = String::new();
            generate(root, iso, out, &mut |message, done| {
                if message != last {
                    println!("{:5.1} s {:3.0} % {message}", started.elapsed().as_secs_f32(), done * 100.0);
                    last = message.to_string();
                }
            })
        }
        (Some("stub"), [root, out]) => stub(root, out),
        _ => {
            eprintln!("{USAGE}");
            return ExitCode::from(2);
        }
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::FAILURE
        }
    }
}
