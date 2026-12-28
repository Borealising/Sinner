//! Everything that does not depend on the interface: checking a disc image and converting it.
//!
//! The extraction itself belongs to `ffx-assets`, the crate the game is built from. The disc image is only ever read.

use std::fs::{self, File};
use std::io::{self, Read, Seek, SeekFrom};
use std::panic::{self, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use ffx_assets::{disc_image::DiscValue, iso::Iso, language_pack, voices};
pub use ffx_assets::language_pack::Language;

const SECTOR: u64 = 2048;
/// Free space kept on top of the size of the file to write.
const MARGIN: u64 = 32 << 20;
/// Film sound kept in the voice file made from the Japanese disc, for the size estimate.
const FILM_SOUND: u64 = 456_300_000;

/// What a disc image gives.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    European(Language),
    Japanese,
}

impl Kind {
    /// Name of the file the game reads.
    pub fn file_name(self) -> String {
        match self {
            Kind::European(l) => l.file_name(),
            Kind::Japanese => voices::NAME.to_string(),
        }
    }
}

/// A disc image that passed every check.
#[derive(Clone, Debug)]
pub struct Disc {
    pub path: PathBuf,
    pub kind: Kind,
    /// Size of the file to write: exact for a language file, approximate for the voices.
    pub size: u64,
}

/// Why a disc image cannot be used.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Problem {
    Unreadable(String),
    Folder,
    /// Compressed or packed image; holds the format.
    Compressed(&'static str),
    AlreadyOutput,
    NotDisc,
    /// Bytes present, bytes expected.
    Truncated(u64, u64),
    /// Holds the program name, empty if the disc is not a PlayStation 2 game.
    OtherGame(String),
    American,
    International,
    Damaged,
    SplitJapanese,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Extracting,
    /// Waiting for the file to reach the drive.
    Saving,
    Checking,
}

/// Why a conversion stopped.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Failure {
    Cancelled,
    NotWritable(String),
    /// Bytes needed, bytes free.
    NoSpace(u64, u64),
    /// The disc image could not be read through.
    Read(String),
    /// The written file was not accepted by the game's reader.
    Verify(String),
    /// The finished file could not take its final name.
    Replace(String),
}

fn read_at(disc: &mut DiscValue, position: u64, length: usize) -> io::Result<Vec<u8>> {
    let mut v = vec![0; length];
    disc.seek(SeekFrom::Start(position))?;
    disc.read_exact(&mut v)?;
    Ok(v)
}

fn le32(b: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]])
}

/// `X.iso.001` stands for `X.iso`, which `DiscValue` reads from its parts.
fn base_path(path: &Path) -> PathBuf {
    if path.extension().is_some_and(|e| e == "001") {
        path.with_extension("")
    } else {
        path.to_path_buf()
    }
}

fn part_path(path: &Path, rank: usize) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(format!(".{rank:03}"));
    name.into()
}

/// Format recognised from the first bytes, or from the extension.
fn packed_format(head: &[u8], path: &Path) -> Option<&'static str> {
    const MAGICS: [(&[u8], &str); 7] = [
        (b"MComprHD", "CHD"),
        (b"CISO", "CSO"),
        (b"ZISO", "ZSO"),
        (b"PK\x03\x04", "ZIP"),
        (b"7z\xBC\xAF\x27\x1C", "7z"),
        (b"Rar!", "RAR"),
        (b"\x1F\x8B", "GZ"),
    ];
    if let Some(&(_, name)) = MAGICS.iter().find(|m| head.starts_with(m.0)) {
        return Some(name);
    }
    let extension = path.extension()?.to_str()?.to_ascii_lowercase();
    [("chd", "CHD"), ("cso", "CSO"), ("zso", "ZSO"), ("zip", "ZIP"), ("7z", "7z"), ("rar", "RAR"), ("gz", "GZ")]
        .iter()
        .find(|e| e.0 == extension)
        .map(|e| e.1)
}

/// A file of the root directory of the ISO 9660 volume: position and size in bytes.
fn root_file(directory: &[u8], name: &str) -> Option<(u64, u64)> {
    let mut i = 0;
    while i + 34 <= directory.len() {
        let length = directory[i] as usize;
        if length == 0 {
            // Records do not cross sectors.
            i = (i / SECTOR as usize + 1) * SECTOR as usize;
            continue;
        }
        let record = directory.get(i..i + length)?;
        let found = record.get(33..33 + *record.get(32)? as usize)?;
        let found = found.split(|&b| b == b';').next()?;
        if found.eq_ignore_ascii_case(name.as_bytes()) {
            return Some((le32(record, 2) as u64 * SECTOR, le32(record, 10) as u64));
        }
        i += length;
    }
    None
}

/// Program named by SYSTEM.CNF (`BOOT2 = cdrom0:\SCES_504.91;1`), in capitals.
fn boot_program(cnf: &[u8]) -> Option<String> {
    let text = String::from_utf8_lossy(cnf);
    let line = text.lines().find(|l| l.trim_start().starts_with("BOOT2"))?;
    let value = line.split_once('=')?.1.trim();
    let name = value.rsplit(['\\', '/', ':']).next()?.split(';').next()?.trim();
    (!name.is_empty()).then(|| name.to_ascii_uppercase())
}

/// Checks a disc image, without writing anything.
pub fn check(path: &Path) -> Result<Disc, Problem> {
    let path = base_path(path);
    let unreadable = |e: io::Error| Problem::Unreadable(e.to_string());
    if path.is_dir() {
        return Err(Problem::Folder);
    }
    let split = !path.exists() && part_path(&path, 1).exists();
    let mut head = Vec::new();
    let first = if split { part_path(&path, 1) } else { path.clone() };
    File::open(&first).map_err(unreadable)?.take(8).read_to_end(&mut head).map_err(unreadable)?;
    if head.starts_with(b"FFXLANG1") || head.starts_with(b"FFXVOIX1") {
        return Err(Problem::AlreadyOutput);
    }
    if let Some(format) = packed_format(&head, &path) {
        return Err(Problem::Compressed(format));
    }
    let mut disc = DiscValue::open_data(&path).map_err(unreadable)?;
    let length = disc.seek(SeekFrom::End(0)).map_err(unreadable)?;
    if length < 17 * SECTOR {
        return Err(Problem::NotDisc);
    }
    let volume = read_at(&mut disc, 16 * SECTOR, SECTOR as usize).map_err(unreadable)?;
    if !volume.starts_with(b"\x01CD001") {
        return Err(Problem::NotDisc);
    }
    let expected = le32(&volume, 80) as u64 * SECTOR;
    let truncated = |needed: u64| Problem::Truncated(length, needed);
    let (root, root_size) = (le32(&volume, 156 + 2) as u64 * SECTOR, (le32(&volume, 156 + 10) as u64).min(1 << 20));
    if root + root_size > length {
        return Err(truncated(expected));
    }
    let directory = read_at(&mut disc, root, root_size as usize).map_err(unreadable)?;
    let Some((cnf, cnf_size)) = root_file(&directory, "SYSTEM.CNF") else {
        return Err(Problem::OtherGame(String::new()));
    };
    if cnf + cnf_size > length {
        return Err(truncated(expected));
    }
    let cnf = read_at(&mut disc, cnf, cnf_size.min(4096) as usize).map_err(unreadable)?;
    let program = boot_program(&cnf).ok_or_else(|| Problem::OtherGame(String::new()))?;
    let kind = match program.as_str() {
        "SCES_504.90" => Kind::European(Language::English),
        "SCES_504.91" => Kind::European(Language::French),
        "SCES_504.92" => Kind::European(Language::German),
        "SCES_504.93" => Kind::European(Language::Italian),
        "SCES_504.94" => Kind::European(Language::Spanish),
        "SLPS_250.50" => Kind::Japanese,
        "SLUS_203.12" => return Err(Problem::American),
        "SLPS_250.88" => return Err(Problem::International),
        _ => return Err(Problem::OtherGame(program)),
    };
    if expected > length {
        return Err(truncated(expected));
    }

    // Our own content check: the game's file table, and every file inside the image.
    if length < (280 + 64) * SECTOR {
        return Err(Problem::Damaged);
    }
    let entries = Iso::open_data(&path).map_err(|_| Problem::Damaged)?.inputs;
    if entries.len() < 400 {
        return Err(Problem::Damaged);
    }
    let end = entries.iter().map(|e| e.sector_value as u64 * SECTOR + e.disc_size).max().unwrap_or(0);
    // The volume is all there (checked above): an entry beyond it means a damaged table.
    if end > length {
        return Err(Problem::Damaged);
    }
    let size = match kind {
        Kind::European(language) => {
            // The same test as the game's: it must agree with SYSTEM.CNF.
            if language_pack::disc_language(&path) != Some(language) {
                return Err(Problem::Damaged);
            }
            let (mut count, mut sectors) = (0u64, 0u64);
            for n in language_pack::replaceable().filter_map(|c| language_pack::source_number(c, language)) {
                let Some(e) = entries.get(n as usize) else { continue };
                count += 1;
                sectors += e.disc_size.div_ceil(SECTOR);
            }
            (24 + 12 * count).next_multiple_of(SECTOR) + sectors * SECTOR
        }
        Kind::Japanese => {
            if split {
                return Err(Problem::SplitJapanese);
            }
            if !voices::is_japanese(&path) {
                return Err(Problem::Damaged);
            }
            // 42 voice archives (files 18..=38 and 81..=101), then the sound of the films.
            let archives: u64 = (18..=38).chain(81..=101).filter_map(|i: usize| entries.get(i)).map(|e| e.disc_size).sum();
            let films: u64 = entries[entries.len() - 141..].iter().map(|e| e.disc_size).sum();
            archives + films.min(FILM_SOUND)
        }
    };
    Ok(Disc { path, kind, size })
}

/// True if `folder` already holds a file of this kind that the game accepts.
pub fn already_converted(kind: Kind, folder: &Path) -> bool {
    match kind {
        Kind::European(l) => language_pack::find(l, &[folder.to_path_buf()]).is_some(),
        Kind::Japanese => voices::Voice::open_data(&folder.join(voices::NAME)).is_ok(),
    }
}

/// A private folder for the file being written; dropping it removes what was created in it, and nothing else.
struct Temporary {
    folder: PathBuf,
    file: PathBuf,
}

impl Temporary {
    fn create(output: &Path, name: &str) -> io::Result<Temporary> {
        static COUNT: AtomicUsize = AtomicUsize::new(0);
        loop {
            let n = COUNT.fetch_add(1, Ordering::Relaxed);
            let folder = output.join(format!(".openfayth-tmp-{}-{n}", std::process::id()));
            match fs::create_dir(&folder) {
                Ok(()) => return Ok(Temporary { file: folder.join(name), folder }),
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists && n < 1000 => {}
                Err(e) => return Err(e),
            }
        }
    }
}

impl Drop for Temporary {
    fn drop(&mut self) {
        // The extractors write `<name>.tmp` first, then rename it to `<name>`.
        let _ = fs::remove_file(self.file.with_extension("tmp"));
        let _ = fs::remove_file(&self.file);
        let _ = fs::remove_dir(&self.folder);
    }
}

/// True if a file can be created in `folder`.
pub fn writable(folder: &Path) -> bool {
    Temporary::create(folder, "probe").is_ok()
}

/// Payload that unwinds an extractor when the player cancels.
struct Cancelled;

fn failure(e: io::Error, folder: &Path, size: u64) -> Failure {
    match e.kind() {
        io::ErrorKind::StorageFull => Failure::NoSpace(size, fs4::available_space(folder).unwrap_or(0)),
        io::ErrorKind::PermissionDenied | io::ErrorKind::ReadOnlyFilesystem => Failure::NotWritable(e.to_string()),
        _ => Failure::Read(e.to_string()),
    }
}

/// Reopens the written file with the reader the game uses.
pub(crate) fn verify(disc: &Disc, file: &Path) -> Result<(), String> {
    let length = fs::metadata(file).map_err(|e| e.to_string())?.len();
    match disc.kind {
        Kind::European(language) => {
            let folder = file.parent().ok_or("no folder")?.to_path_buf();
            language_pack::find(language, &[folder]).ok_or("the game does not accept the language file")?;
            if length != disc.size {
                return Err(format!("{length} bytes instead of {}", disc.size));
            }
        }
        Kind::Japanese => {
            let voices = voices::Voice::open_data(file).map_err(|e| e.to_string())?;
            let (mut found, mut end) = (0u32, 0u64);
            for line in 0..420_000 {
                if let Some((sector, sectors)) = voices.line_spoken(line) {
                    found += 1;
                    end = end.max((sector - voices::SECTOR_VOICE + sectors) as u64 * SECTOR);
                }
            }
            if found == 0 || end > length {
                return Err(format!("{found} voice lines, last one ends at {end} of {length} bytes"));
            }
        }
    }
    Ok(())
}

/// Writes the file of `disc` into `output`. A stopped or failed run leaves the folder as it was.
pub fn convert(disc: &Disc, output: &Path, cancel: &AtomicBool, mut progress: impl FnMut(Step, f32)) -> Result<PathBuf, Failure> {
    let cancelled = || cancel.load(Ordering::Relaxed);
    let name = disc.kind.file_name();
    let temporary = Temporary::create(output, &name).map_err(|e| Failure::NotWritable(e.to_string()))?;
    if let Ok(free) = fs4::available_space(output) {
        if free < disc.size + MARGIN {
            return Err(Failure::NoSpace(disc.size + MARGIN, free));
        }
    }
    if cancelled() {
        return Err(Failure::Cancelled);
    }
    progress(Step::Extracting, 0.0);
    let mut report = |f: f32| {
        // The extractors cannot be asked to stop: unwinding closes their files, and `temporary` removes them.
        if cancelled() {
            panic::resume_unwind(Box::new(Cancelled));
        }
        progress(if f >= 1.0 { Step::Saving } else { Step::Extracting }, f.min(1.0));
    };
    let extracted = panic::catch_unwind(AssertUnwindSafe(|| match disc.kind {
        Kind::European(_) => language_pack::extract(&disc.path, None, &temporary.file, &mut report).map(|_| ()),
        Kind::Japanese => voices::extract_value(&disc.path, &temporary.file, &mut report),
    }));
    match extracted {
        Ok(Ok(())) => {}
        Ok(Err(e)) => return Err(failure(e, output, disc.size)),
        Err(payload) if payload.is::<Cancelled>() => return Err(Failure::Cancelled),
        Err(_) => return Err(Failure::Read("unexpected data on the disc".into())),
    }
    progress(Step::Checking, 1.0);
    verify(disc, &temporary.file).map_err(Failure::Verify)?;
    if cancelled() {
        return Err(Failure::Cancelled);
    }
    let destination = output.join(name);
    fs::rename(&temporary.file, &destination).map_err(|e| Failure::Replace(e.to_string()))?;
    Ok(destination)
}
