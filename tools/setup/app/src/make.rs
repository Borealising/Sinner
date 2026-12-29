//! A whole build: unpack, translate the game from the disc image, compile, put the result together.
//! Everything temporary stays in the work folder; the user's own Rust, Cargo or Zig settings are not read.

use std::fs::{self, File};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::time::Duration;

use crate::{extras, linker, payload, result};

/// Free space asked for a whole build, and when the work folder of a failed one is reused.
const SPACE_NEEDED: u64 = 5_000_000_000;
const SPACE_AGAIN: u64 = 1_500_000_000;
/// File that says a folder is one of our work folders: nothing else is ever deleted.
const MARKER: &str = "openfayth-work-folder.txt";
const MARKER_TEXT: &str = "Temporary files of OpenFayth Setup. This whole folder can be deleted.\n";
pub const LOG: &str = "setup-log.txt";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    Windows,
    Linux,
    Handheld,
    Android,
}

impl Target {
    pub fn from_name(name: &str) -> Option<Target> {
        match name {
            "windows" => Some(Target::Windows),
            "linux" => Some(Target::Linux),
            "handheld" => Some(Target::Handheld),
            "android" => Some(Target::Android),
            _ => None,
        }
    }

    /// The system of this computer.
    pub fn here() -> Target {
        if cfg!(windows) {
            Target::Windows
        } else if cfg!(target_arch = "aarch64") {
            Target::Handheld
        } else {
            Target::Linux
        }
    }

    pub fn triple(self) -> &'static str {
        match self {
            Target::Windows => "x86_64-pc-windows-gnu",
            Target::Linux => "x86_64-unknown-linux-gnu",
            Target::Handheld => "aarch64-unknown-linux-gnu",
            Target::Android => "aarch64-linux-android",
        }
    }

    fn zig(self) -> &'static str {
        match self {
            Target::Windows => "x86_64-windows-gnu",
            Target::Linux => "x86_64-linux-gnu.2.28",
            Target::Handheld => "aarch64-linux-gnu.2.28",
            // Known to the linker mode only (`linker::android_libraries`).
            Target::Android => "aarch64-linux-android",
        }
    }

    pub fn program(self) -> &'static str {
        match self {
            Target::Windows => "ffx-play.exe",
            Target::Android => "libmain.so",
            _ => "ffx-play",
        }
    }
}

#[derive(Clone, Debug)]
pub struct Job {
    /// None for a test build with empty game code.
    pub iso: Option<PathBuf>,
    pub target: Target,
    pub out: PathBuf,
    pub work: PathBuf,
    pub jobs: usize,
    pub stub: bool,
    pub copy_disc: bool,
    /// Copy the disc image in parts of 2000 MB (FAT32 memory cards).
    pub split: bool,
    /// Disc images the optional files come from: other languages, Japanese voices.
    pub extras: Vec<extras::Disc>,
    /// Only add those files to the game already in `out`.
    pub only_extras: bool,
    /// The player agrees to keep logs (of this build and of the game), to help the project.
    pub keep_logs: bool,
}

impl Job {
    pub fn new(iso: Option<PathBuf>, target: Target, out: PathBuf) -> Job {
        let out = std::path::absolute(&out).unwrap_or(out);
        let work = default_work(&out);
        Job { iso, target, out, work, jobs: default_jobs(), stub: false, copy_disc: false, split: false, extras: Vec::new(), only_extras: false, keep_logs: false }
    }

    pub fn log_file(&self) -> PathBuf {
        self.out.join(LOG)
    }
}

/// Inside the output folder; on Windows, at the root of its drive if that would make the paths too long.
fn default_work(out: &Path) -> PathBuf {
    let inside = out.join("work");
    if cfg!(windows) && inside.as_os_str().len() > 80 {
        if let Some(drive) = out.components().next() {
            return PathBuf::from(drive.as_os_str()).join("\\OpenFayth-work");
        }
    }
    inside
}

/// One compilation job for 2 GB of memory, at most one per processor.
fn default_jobs() -> usize {
    let processors = std::thread::available_parallelism().map_or(1, |n| n.get());
    let by_memory = total_memory().map_or(2, |m| (m / 1_800_000_000).max(1) as usize);
    processors.min(by_memory)
}

#[cfg(target_os = "linux")]
fn total_memory() -> Option<u64> {
    let text = fs::read_to_string("/proc/meminfo").ok()?;
    let line = text.lines().find(|l| l.starts_with("MemTotal:"))?;
    line.split_whitespace().nth(1)?.parse::<u64>().ok().map(|kb| kb * 1024)
}

#[cfg(windows)]
fn total_memory() -> Option<u64> {
    #[repr(C)]
    struct MemoryStatus {
        length: u32,
        load: u32,
        total: u64,
        rest: [u64; 6],
    }
    #[link(name = "kernel32")]
    extern "system" {
        fn GlobalMemoryStatusEx(status: *mut MemoryStatus) -> i32;
    }
    let mut status = MemoryStatus { length: std::mem::size_of::<MemoryStatus>() as u32, load: 0, total: 0, rest: [0; 6] };
    // SAFETY: the structure has the documented layout and its length is set.
    (unsafe { GlobalMemoryStatusEx(&mut status) } != 0).then_some(status.total)
}

#[cfg(not(any(target_os = "linux", windows)))]
fn total_memory() -> Option<u64> {
    None
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Stage {
    /// Optional files; true if nothing else is to be done.
    Extras(f32, bool),
    Unpacking(f32),
    Translating(f32),
    /// Parts compiled, parts in all.
    Compiling(usize, usize),
    Finishing,
}

impl Stage {
    /// Position on the whole bar.
    pub fn fraction(self) -> f32 {
        match self {
            Stage::Extras(f, true) => f,
            Stage::Extras(f, false) => 0.02 * f,
            Stage::Unpacking(f) => 0.02 + 0.08 * f,
            Stage::Translating(f) => 0.10 + 0.08 * f,
            Stage::Compiling(n, total) => 0.18 + 0.80 * n.min(total) as f32 / total.max(1) as f32,
            Stage::Finishing => 0.99,
        }
    }
}

#[derive(Debug)]
pub enum Failure {
    Cancelled,
    /// Bytes needed, bytes free.
    NoSpace(u64, u64),
    NotWritable(String),
    /// The work folder holds files that are not ours.
    WorkNotEmpty(PathBuf),
    /// This program has no payload: it was not downloaded from a release.
    NotPacked,
    Unpack(String),
    Translate(String),
    Compile(String),
    Finish(String),
    Extras(extras::Failure),
}

/// Free bytes on the drive of `folder`, which may not exist yet.
pub fn free_space(folder: &Path) -> Option<u64> {
    folder.ancestors().find(|p| p.is_dir()).and_then(|p| fs4::available_space(p).ok())
}

pub fn space_needed(job: &Job) -> u64 {
    let extras = job.extras.iter().map(|d| d.size).sum::<u64>();
    if job.only_extras {
        return extras + (64 << 20);
    }
    // Less is needed once the payload is unpacked (`OPENFAYTH_PAYLOAD_DIR`: see `unpack`).
    let unpacked = job.work.join(MARKER).is_file() || std::env::var_os("OPENFAYTH_PAYLOAD_DIR").is_some();
    let base = if unpacked { SPACE_AGAIN } else { SPACE_NEEDED };
    let disc = job.iso.as_ref().filter(|_| job.copy_disc).and_then(|i| fs::metadata(i).ok()).map_or(0, |m| m.len());
    base + disc + extras
}

/// Removes a work folder, only if it is one of ours.
pub fn remove_work(work: &Path) -> io::Result<()> {
    if !work.join(MARKER).is_file() {
        return Ok(());
    }
    fs::remove_dir_all(work)
}

fn prepare_work(job: &Job) -> Result<(), Failure> {
    let not_writable = |e: io::Error| Failure::NotWritable(e.to_string());
    let used = fs::read_dir(&job.work).map(|mut d| d.next().is_some()).unwrap_or(false);
    if (used && !job.work.join(MARKER).is_file()) || job.out.starts_with(&job.work) {
        return Err(Failure::WorkNotEmpty(job.work.clone()));
    }
    fs::create_dir_all(&job.work).map_err(not_writable)?;
    fs::write(job.work.join(MARKER), MARKER_TEXT).map_err(not_writable)
}

fn check_cancel(cancel: &AtomicBool) -> Result<(), Failure> {
    if cancel.load(Ordering::Relaxed) {
        return Err(Failure::Cancelled);
    }
    Ok(())
}

/// Does the whole job; returns the folder of the game. The work folder is removed on success and on
/// cancellation, kept after a failure so that trying again goes faster.
pub fn run(job: &Job, cancel: &AtomicBool, progress: &mut dyn FnMut(Stage)) -> Result<PathBuf, Failure> {
    let free = free_space(&job.out);
    let need = space_needed(job);
    if let Some(free) = free.filter(|&f| f < need) {
        return Err(Failure::NoSpace(need, free));
    }
    fs::create_dir_all(&job.out).map_err(|e| Failure::NotWritable(e.to_string()))?;
    let mut log = File::create(job.log_file()).map_err(|e| Failure::NotWritable(e.to_string()))?;
    // First: a problem with these discs shows before the long compilation.
    let done = extras::add(&job.extras, &job.out, cancel, &mut log, &mut |f| progress(Stage::Extras(f, job.only_extras)));
    let done = done.map_err(Failure::Extras);
    if job.only_extras {
        if let Err(f) = &done {
            let _ = writeln!(log, "FAILED: {f:?}");
        }
        if done.is_ok() {
            finish_log(job, log);
        }
        return done.map_err(|f| if cancel.load(Ordering::Relaxed) { Failure::Cancelled } else { f }).map(|()| job.out.clone());
    }
    let done = done.and_then(|()| prepare_work(job)).and_then(|()| build(job, cancel, &mut log, progress));
    let done = match done {
        Err(_) if cancel.load(Ordering::Relaxed) => Err(Failure::Cancelled),
        other => other,
    };
    match &done {
        Ok(_) | Err(Failure::Cancelled) => {
            if let Err(e) = remove_work(&job.work) {
                let _ = writeln!(log, "the temporary files could not be removed: {e}");
            }
        }
        Err(f) => {
            let _ = writeln!(log, "FAILED: {f:?}");
        }
    }
    if matches!(done, Ok(()) | Err(Failure::Cancelled)) {
        finish_log(job, log);
    }
    done.map(|()| job.out.clone())
}

/// Without the player's agreement the log of the build only stays if it failed, to show the cause.
fn finish_log(job: &Job, log: File) {
    drop(log);
    if !job.keep_logs {
        let _ = fs::remove_file(job.log_file());
    }
}

/// The unpacked payload. `OPENFAYTH_PAYLOAD_DIR` (development only) gives one already unpacked.
fn unpack(job: &Job, cancel: &AtomicBool, progress: &mut dyn FnMut(Stage)) -> Result<(PathBuf, Option<u64>), Failure> {
    let fail = |e: io::Error| Failure::Unpack(e.to_string());
    if let Some(folder) = std::env::var_os("OPENFAYTH_PAYLOAD_DIR") {
        return Ok((std::path::absolute(folder).map_err(fail)?, None));
    }
    let program = std::env::current_exe().map_err(fail)?;
    let trailer = payload::trailer(&program).map_err(fail)?.ok_or(Failure::NotPacked)?;
    let folder = job.work.join("p");
    let stamp = job.work.join("unpacked.txt");
    if fs::read_to_string(&stamp).ok() != Some(trailer.name()) {
        let _ = fs::remove_file(&stamp);
        if folder.exists() {
            fs::remove_dir_all(&folder).map_err(fail)?;
        }
        let mut last = -1.0;
        payload::extract(&program, &trailer, &folder, cancel, &mut |f| {
            if f - last >= 0.005 {
                last = f;
                progress(Stage::Unpacking(f));
            }
        })
        .map_err(fail)?;
        fs::write(&stamp, trailer.name()).map_err(fail)?;
    }
    Ok((folder, Some(trailer.offset)))
}

fn translate(job: &Job, source: &Path, log: &mut File, progress: &mut dyn FnMut(Stage)) -> Result<(), Failure> {
    let generated = source.join("game").join("generated");
    let stamp = fs::read_to_string(generated.join("GENERATED.json")).unwrap_or_default();
    progress(Stage::Translating(0.0));
    let done = match &job.iso {
        Some(iso) => {
            let disc = openfayth_generator::check_disc(iso).map_err(|e| Failure::Translate(e.to_string()))?;
            // Writing the code again would make cargo compile everything again.
            if stamp.contains("\"kind\": \"game\"") && stamp.contains(&disc.serial) {
                return Ok(());
            }
            let _ = writeln!(log, "translating the game of disc {}", disc.serial);
            openfayth_generator::generate(source, iso, &generated, &mut |_, f| progress(Stage::Translating(f)))
        }
        None if stamp.contains("\"kind\": \"stub\"") => return Ok(()),
        None => openfayth_generator::stub(source, &generated),
    };
    done.map_err(|e| {
        let _ = writeln!(log, "{e}");
        Failure::Translate(e.to_string())
    })
}

/// A string of a TOML file.
fn toml_string(text: &str) -> String {
    format!("\"{}\"", text.replace('\\', "\\\\").replace('"', "\\\""))
}

struct Tools {
    rust: PathBuf,
    cargo_home: PathBuf,
    linker: PathBuf,
    zig: PathBuf,
}

/// Cargo with nothing of the user's environment or configuration.
fn cargo(job: &Job, tools: &Tools, manifest: &Path) -> Command {
    let exe = |name: &str| tools.rust.join("bin").join(if cfg!(windows) { format!("{name}.exe") } else { name.to_string() });
    let mut c = Command::new(exe("cargo"));
    c.env_clear();
    // What Windows and the system libraries need to run at all.
    for name in ["SystemRoot", "SystemDrive", "windir", "ComSpec", "PATHEXT", "NUMBER_OF_PROCESSORS", "PROCESSOR_ARCHITECTURE"] {
        if let Some(v) = std::env::var_os(name) {
            c.env(name, v);
        }
    }
    let mut path = vec![tools.rust.join("bin")];
    if let Some(root) = std::env::var_os("SystemRoot").filter(|_| cfg!(windows)) {
        path.push(Path::new(&root).join("System32"));
    }
    c.env("PATH", std::env::join_paths(path).unwrap_or_default());
    let folder = |name: &str| job.work.join(name);
    for name in ["TMPDIR", "TEMP", "TMP"] {
        c.env(name, folder("tmp"));
    }
    for name in ["HOME", "USERPROFILE"] {
        c.env(name, folder("home"));
    }
    c.env("CARGO_HOME", &tools.cargo_home)
        .env("CARGO_TARGET_DIR", folder("target"))
        .env("RUSTC", exe("rustc"))
        .env("RUSTDOC", exe("rustdoc"))
        .env("ZIG_GLOBAL_CACHE_DIR", folder("zig-cache"))
        .env("ZIG_LOCAL_CACHE_DIR", folder("zig-local"))
        .env(linker::ZIG_VARIABLE, &tools.zig);
    let host = Target::here();
    c.env("OPENFAYTH_LINK", host.zig());
    for target in [host, job.target] {
        let name = target.triple().to_uppercase().replace('-', "_");
        c.env(format!("CARGO_TARGET_{name}_LINKER"), &tools.linker);
    }
    // These flags reach the chosen system only, never the programs that run during the build (`--target` is given).
    let mut flags = vec![format!("-Clink-arg={}{}", linker::TARGET_MARKER, job.target.zig())];
    match job.target {
        Target::Handheld => flags.push("-Ctarget-cpu=cortex-a53".into()),
        Target::Windows => flags.push(format!("-Cdlltool={}", tools.linker.display())),
        Target::Linux => {}
        Target::Android => flags.push("-Clinker-flavor=gcc".into()),
    }
    c.env("CARGO_ENCODED_RUSTFLAGS", flags.join("\x1f"));
    // Started from the root of the drive: a configuration file in a folder above the work folder is not read.
    let root = job.work.ancestors().last().unwrap_or(&job.work);
    c.current_dir(root);
    let what: &[&str] = if job.target == Target::Android { &["--lib", "-p", "ffx-play"] } else { &["--bin", "ffx-play"] };
    c.args(["build", "--release", "--offline"]).args(what).args(["--target", job.target.triple(), "-j"])
        .arg(job.jobs.to_string())
        .arg("--manifest-path")
        .arg(manifest)
        .stdin(Stdio::null());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt as _;
        c.process_group(0);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        c.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    c
}

/// Stops cargo and everything it started.
fn kill(child: &mut Child) {
    #[cfg(unix)]
    {
        extern "C" {
            fn kill(process: i32, signal: i32) -> i32;
        }
        // SAFETY: no pointer; the negative number is the process group created for this child.
        unsafe { kill(-(child.id() as i32), 9) };
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        let _ = Command::new("taskkill").args(["/T", "/F", "/PID", &child.id().to_string()]).creation_flags(0x0800_0000).status();
    }
    let _ = child.kill();
}

/// Number of compilations cargo is going to do, to show "n of N". Zero if it cannot tell.
fn count_units(job: &Job, tools: &Tools, manifest: &Path) -> usize {
    let mut c = cargo(job, tools, manifest);
    c.args(["-Z", "unstable-options", "--unit-graph"]).env("RUSTC_BOOTSTRAP", "1");
    c.output().ok().filter(|o| o.status.success()).map_or(0, |o| String::from_utf8_lossy(&o.stdout).matches("\"mode\":").count())
}

/// The line that says why a build failed: the last error that is not just a consequence of another one.
fn cause(errors: &str) -> Option<String> {
    let line = errors.lines().rev().map(|l| l.trim().trim_start_matches("= note: ").trim())
        .find(|l| l.starts_with("error") && !l.contains("could not compile") && !l.contains("linking with"))?;
    Some(line.chars().take(300).collect())
}

#[test]
fn a_failed_build_tells_its_cause() {
    let log = "warning: x\nerror: linking with `F:\\a b\\openfayth-link.exe` failed: exit code: 1\n  |\n  = note: \"F:\\a\" \"-lgcc\"\n  = note: error: FileNotFound\n\n\
               error: could not compile `ffx-play` (bin \"ffx-play\") due to 1 previous error\n";
    assert_eq!(cause(log).as_deref(), Some("error: FileNotFound"));
    assert_eq!(cause("warning: nothing\n"), None);
}

fn compile(job: &Job, tools: &Tools, source: &Path, cancel: &AtomicBool, log: &mut File, progress: &mut dyn FnMut(Stage)) -> Result<(), Failure> {
    let fail = |e: io::Error| Failure::Compile(e.to_string());
    let manifest = source.join("game").join("Cargo.toml");
    let total = count_units(job, tools, &manifest);
    let mut command = cargo(job, tools, &manifest);
    command.arg("--message-format=json-render-diagnostics").stdout(Stdio::piped()).stderr(Stdio::piped());
    let _ = writeln!(log, "compiling for {} ({total} parts, {} jobs)", job.target.triple(), job.jobs);
    let mut child = command.spawn().map_err(fail)?;
    let errors = child.stderr.take().expect("piped");
    let mut errors_log = log.try_clone().map_err(fail)?;
    let copy_value = std::thread::spawn(move || {
        let mut errors = errors;
        let mut buffer = [0; 4096];
        let mut end = Vec::new();
        while let Ok(n @ 1..) = errors.read(&mut buffer) {
            let _ = errors_log.write_all(&buffer[..n]);
            end.extend_from_slice(&buffer[..n]);
            if end.len() > 1 << 17 { end.drain(..end.len() - (1 << 16)); }
        }
        cause(&String::from_utf8_lossy(&end))
    });
    let messages = BufReader::new(child.stdout.take().expect("piped"));
    let (send, receive) = mpsc::channel();
    let reader = std::thread::spawn(move || {
        for line in messages.split(b'\n').map_while(Result::ok) {
            let line = String::from_utf8_lossy(&line);
            if (line.contains("\"reason\":\"compiler-artifact\"") || line.contains("\"reason\":\"build-script-executed\"")) && send.send(()).is_err() {
                break;
            }
        }
    });
    let mut done = 0;
    progress(Stage::Compiling(0, total));
    loop {
        if cancel.load(Ordering::Relaxed) {
            kill(&mut child);
            let _ = child.wait();
            return Err(Failure::Cancelled);
        }
        match receive.recv_timeout(Duration::from_millis(200)) {
            Ok(()) => {
                done += 1;
                progress(Stage::Compiling(done, total.max(done)));
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        }
    }
    let status = child.wait().map_err(fail)?;
    let _ = reader.join();
    let cause = copy_value.join().ok().flatten();
    if !status.success() {
        return Err(Failure::Compile(cause.unwrap_or_else(|| status.to_string())));
    }
    Ok(())
}

fn build(job: &Job, cancel: &AtomicBool, log: &mut File, progress: &mut dyn FnMut(Stage)) -> Result<(), Failure> {
    let _ = writeln!(log, "OpenFayth Setup {} - {:?} - work folder {}", env!("CARGO_PKG_VERSION"), job.target, job.work.display());
    progress(Stage::Unpacking(0.0));
    let (payload, program_size) = unpack(job, cancel, progress)?;
    check_cancel(cancel)?;
    let source = payload.join("src");
    translate(job, &source, log, progress)?;
    check_cancel(cancel)?;

    let fail = |e: io::Error| Failure::Compile(e.to_string());
    let cargo_home = job.work.join("cargo");
    // Zig writes a command line too long for Windows in `tmp` of its local cache, without creating that folder: with a long
    // work path the last link failed with "FileNotFound".
    for folder in [&cargo_home, &job.work.join("tmp"), &job.work.join("home"), &job.work.join("zig-local").join("tmp"), &job.work.join("zig-cache").join("tmp")] {
        fs::create_dir_all(folder).map_err(fail)?;
    }
    let vendor = payload.join("vendor");
    let vendor = vendor.to_str().ok_or_else(|| Failure::Compile("the path of the work folder is not valid Unicode".into()))?;
    let config = format!(
        "[source.crates-io]\nreplace-with = \"payload\"\n\n[source.payload]\ndirectory = {}\n\n[net]\noffline = true\n",
        toml_string(vendor)
    );
    fs::write(cargo_home.join("config.toml"), config).map_err(fail)?;
    let tools = Tools {
        rust: payload.join("rust"),
        cargo_home,
        linker: linker::copy_of_self(&job.work.join("link"), program_size).map_err(fail)?,
        zig: payload.join("zig").join(if cfg!(windows) { "zig.exe" } else { "zig" }),
    };
    compile(job, &tools, &source, cancel, log, progress)?;
    check_cancel(cancel)?;

    progress(Stage::Finishing);
    let program = job.work.join("target").join(job.target.triple()).join("release").join(job.target.program());
    result::assemble(job, &payload, &program, cancel).map_err(|e| Failure::Finish(e.to_string()))
}
