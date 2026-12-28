//! No argument, or disc images (the game's first): the window. `--check` and `--build`: the command line. With `OPENFAYTH_LINK` in the
//! environment: the C compiler and linker of the build (see `linker`).

#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::atomic::AtomicBool;

use openfayth_setup::make::{self, Job, Stage, Target};
use openfayth_setup::{app, extras, linker, text};

const USAGE: &str = "usage: openfayth-setup [disc image] [optional disc image]...
       openfayth-setup --check <image>
       openfayth-setup --build <image> --target <windows|linux|handheld|android> --out <folder>
                       [--work <folder>] [--jobs N] [--copy-disc [--split]] [--extra <image>]... [--keep-logs]
       openfayth-setup --extras-only --extra <image>... --target <...> --out <folder of the game>
       openfayth-setup --build --stub --target <...> --out <folder>   (test build without a disc)";

/// The release build has no console of its own on Windows: borrow the caller's.
fn attach_console() {
    #[cfg(windows)]
    {
        #[link(name = "kernel32")]
        extern "system" {
            fn AttachConsole(process: u32) -> i32;
        }
        // SAFETY: no pointer; fails harmlessly without a parent console.
        unsafe { AttachConsole(u32::MAX) };
    }
}

fn usage() -> ExitCode {
    eprintln!("{USAGE}");
    ExitCode::from(1)
}

fn command_line(args: &[std::ffi::OsString]) -> ExitCode {
    let lang = text::Ui::system();
    let (mut check, mut build) = (None, false);
    let (mut iso, mut target, mut out, mut work, mut jobs) = (None, None, None, None, None);
    let (mut stub, mut copy_disc, mut split) = (false, false, false);
    let (mut extras, mut only_extras, mut keep_logs) = (Vec::new(), false, false);
    let mut args = args.iter().peekable();
    while let Some(a) = args.next() {
        match a.to_str() {
            Some("--check") => check = args.next().map(PathBuf::from),
            Some("--build") => {
                build = true;
                if args.peek().is_some_and(|a| !a.to_string_lossy().starts_with("--")) {
                    iso = args.next().map(PathBuf::from);
                }
            }
            Some("--target") => match args.next().and_then(|t| t.to_str()).and_then(Target::from_name) {
                Some(t) => target = Some(t),
                None => return usage(),
            },
            Some("--out") => out = args.next().map(PathBuf::from),
            Some("--work") => work = args.next().map(PathBuf::from),
            Some("--jobs") => match args.next().and_then(|n| n.to_str()?.parse().ok()).filter(|&n| n > 0) {
                Some(n) => jobs = Some(n),
                None => return usage(),
            },
            Some("--stub") => stub = true,
            Some("--copy-disc") => copy_disc = true,
            Some("--split") => split = true,
            Some("--keep-logs") => keep_logs = true,
            Some("--extras-only") => (build, only_extras) = (true, true),
            Some("--extra") => {
                let Some(image) = args.next().map(PathBuf::from) else { return usage() };
                match extras::check(&image) {
                    Ok(disc) => extras.push(disc),
                    Err(p) => {
                        eprintln!("{}: {}", image.display(), lang.discs().problem(&p));
                        return ExitCode::from(2);
                    }
                }
            }
            Some("--help" | "-h") => {
                println!("{USAGE}");
                return ExitCode::SUCCESS;
            }
            _ => return usage(),
        }
    }
    if let Some(image) = check {
        return match openfayth_generator::check_disc(&image) {
            Ok(disc) => {
                println!("{}", lang.disc_ok(disc.language));
                ExitCode::SUCCESS
            }
            Err(e) => {
                eprintln!("{}\n{e}", lang.disc_refused());
                ExitCode::from(2)
            }
        };
    }
    let (true, Some(target), Some(out)) = (build, target, out) else { return usage() };
    if (iso.is_none() != (stub || only_extras)) || (only_extras && extras.is_empty()) {
        return usage();
    }
    let mut job = Job::new(iso, target, out);
    if let Some(w) = work {
        job.work = w;
    }
    if let Some(n) = jobs {
        job.jobs = n;
    }
    (job.stub, job.copy_disc, job.split) = (stub, copy_disc, split);
    (job.extras, job.only_extras, job.keep_logs) = (extras, only_extras, keep_logs);
    let mut shown = String::new();
    let done = make::run(&job, &AtomicBool::new(false), &mut |stage| {
        let line = match stage {
            Stage::Compiling(..) => lang.stage(stage),
            Stage::Extras(f, _) | Stage::Unpacking(f) | Stage::Translating(f) => format!("{} {} %", lang.stage(stage), (f * 10.0) as u32 * 10),
            Stage::Finishing => lang.stage(stage),
        };
        if line != shown {
            println!("{line}");
            shown = line;
        }
    });
    match done {
        Ok(folder) => {
            println!("{}\n{}", lang.ready(), folder.display());
            ExitCode::SUCCESS
        }
        Err(f) => {
            eprintln!("{}", lang.failure(&f));
            let log = job.log_file();
            if log.is_file() {
                eprintln!("{} {}", lang.full_log(), log.display());
                // The end of the log, so that a machine without a screen (continuous integration) shows the cause.
                if let Ok(text) = std::fs::read(&log) {
                    let text = String::from_utf8_lossy(&text);
                    let lines: Vec<&str> = text.lines().collect();
                    eprintln!("{}", lines[lines.len().saturating_sub(60)..].join("\n"));
                }
            }
            ExitCode::from(2)
        }
    }
}

fn main() -> ExitCode {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    if let Ok(default) = std::env::var("OPENFAYTH_LINK") {
        return linker::run(&default, args);
    }
    if args.first().and_then(|a| a.to_str()).is_some_and(|a| a.starts_with('-')) {
        attach_console();
        return command_line(&args);
    }
    let images: Vec<_> = args.into_iter().map(PathBuf::from).collect();
    // The window libraries panic, rather than return an error, when a system library is missing.
    let opened = std::panic::catch_unwind(|| app::run(images)).unwrap_or_else(|p| {
        let text = p.downcast_ref::<String>().map(String::as_str).or_else(|| p.downcast_ref::<&str>().copied());
        Err(text.unwrap_or("unknown error").to_string())
    });
    match opened {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            attach_console();
            eprintln!("The window could not be opened: {e}\n{USAGE}");
            rfd::MessageDialog::new()
                .set_title("OpenFayth Setup")
                .set_description(format!("The window could not be opened (OpenGL is required, and on Linux libxkbcommon-x11): {e}"))
                .show();
            ExitCode::from(2)
        }
    }
}

