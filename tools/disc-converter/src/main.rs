//! OpenFayth Disc Converter: from the player's own Final Fantasy X disc images, the optional files the game reads.
//!
//! No argument, or disc images as arguments: the window. `--check` and `--convert`: the command line.

#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod app;

use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::atomic::AtomicBool;

use openfayth_disc_converter::{disc, text};

const USAGE: &str = "usage: openfayth-disc-converter [image...]
       openfayth-disc-converter --check <image>
       openfayth-disc-converter --convert <image> [--out <folder>] [--force]";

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

/// The folder of the program.
fn program_folder() -> PathBuf {
    std::env::current_exe().ok().and_then(|p| p.parent().map(PathBuf::from)).unwrap_or_else(|| PathBuf::from("."))
}

fn command_line(args: &[std::ffi::OsString]) -> ExitCode {
    let lang = text::Ui::system();
    let mut image = None;
    let mut output = program_folder();
    let (mut convert, mut force) = (false, false);
    let mut args = args.iter();
    while let Some(a) = args.next() {
        match a.to_str() {
            Some("--check") => image = args.next().map(PathBuf::from),
            Some("--convert") => (convert, image) = (true, args.next().map(PathBuf::from)),
            Some("--out") => match args.next() {
                Some(o) => output = o.into(),
                None => image = None,
            },
            Some("--force") => force = true,
            Some("--help" | "-h") => {
                println!("{USAGE}");
                return ExitCode::SUCCESS;
            }
            _ => {
                eprintln!("{USAGE}");
                return ExitCode::from(1);
            }
        }
    }
    let Some(image) = image else {
        eprintln!("{USAGE}");
        return ExitCode::from(1);
    };
    let found = match disc::check(&image) {
        Ok(found) => found,
        Err(p) => {
            eprintln!("{}", lang.problem(&p));
            return ExitCode::from(2);
        }
    };
    println!("{}", lang.ready(found.kind, found.size));
    if !convert {
        return ExitCode::SUCCESS;
    }
    if !force && disc::already_converted(found.kind, &output) {
        eprintln!("{} (--force)", lang.already(&found.kind.file_name()));
        return ExitCode::from(3);
    }
    let mut shown = None;
    let done = disc::convert(&found, &output, &AtomicBool::new(false), |step, fraction| {
        let now = (step, (fraction * 10.0) as u32);
        if shown != Some(now) {
            shown = Some(now);
            println!("{}: {} %", lang.step(step, found.kind), now.1 * 10);
        }
    });
    match done {
        Ok(file) => {
            println!("{}\n{}", file.display(), lang.copy_one());
            ExitCode::SUCCESS
        }
        Err(f) => {
            eprintln!("{}", lang.failure(&f));
            ExitCode::from(2)
        }
    }
}

fn main() -> ExitCode {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    if args.first().and_then(|a| a.to_str()).is_some_and(|a| a.starts_with('-')) {
        attach_console();
        return command_line(&args);
    }
    let images = args.into_iter().map(PathBuf::from).collect();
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
            // Without a console the player would see nothing.
            rfd::MessageDialog::new()
                .set_title("OpenFayth Disc Converter")
                .set_description(format!("The window could not be opened (OpenGL is required, and on Linux libxkbcommon-x11): {e}"))
                .show();
            ExitCode::from(2)
        }
    }
}
