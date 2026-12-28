//! Tests on small made-up disc images. Everything is written under the crate's `test-work` folder.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use ffx_assets::{language_pack, voices};

use crate::disc::{self, Disc, Failure, Kind, Language, Problem, Step};
use crate::text::Ui;

const S: usize = 2048;
/// Words of the made-up file table (the last one only bounds the last file).
const WORDS: usize = 500;
/// Film of the made-up Japanese disc: its entry of frame sizes; the next entry holds the frames.
const FILM: usize = 400;
const PACKETS: usize = 12;
const PACKET: usize = 14 * S;

struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Folder {
        let f = Path::new(env!("CARGO_MANIFEST_DIR")).join("test-work").join(name);
        let _ = fs::remove_dir_all(&f);
        fs::create_dir_all(&f).unwrap();
        Folder(f)
    }
    fn names(&self) -> Vec<String> {
        let mut v: Vec<String> = fs::read_dir(&self.0).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
        v.sort();
        v
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
        let _ = fs::remove_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("test-work"));
    }
}

fn put32(image: &mut [u8], at: usize, v: u32) {
    image[at..at + 4].copy_from_slice(&v.to_le_bytes());
}

fn record(image: &mut [u8], at: usize, name: &str, sector: u32, size: u32) -> usize {
    let length = (33 + name.len() + 1) & !1;
    image[at] = length as u8;
    put32(image, at + 2, sector);
    put32(image, at + 10, size);
    image[at + 32] = name.len() as u8;
    image[at + 33..at + 33 + name.len()].copy_from_slice(name.as_bytes());
    at + length
}

/// A disc whose boot program is `program`, with a plausible file table.
fn image(program: &str) -> Vec<u8> {
    let mut sectors = vec![1u32; WORDS];
    sectors[FILM + 1] = (PACKETS * PACKET / S) as u32;
    let mut starts = vec![400u32; WORDS];
    for i in 1..WORDS {
        starts[i] = starts[i - 1] + sectors[i - 1];
    }
    let length = (starts[WORDS - 1] as usize + 2).max(3000);
    let mut b = vec![0u8; length * S];
    b[16 * S..16 * S + 6].copy_from_slice(b"\x01CD001");
    put32(&mut b, 16 * S + 80, length as u32);
    put32(&mut b, 16 * S + 156 + 2, 261);
    put32(&mut b, 16 * S + 156 + 10, S as u32);
    let cnf = format!("BOOT2 = cdrom0:\\{program};1\r\nVER = 1.00\r\nVMODE = PAL\r\n");
    let at = record(&mut b, 261 * S, "SYSTEM.CNF;1", 262, cnf.len() as u32);
    record(&mut b, at, &format!("{program};1"), 263, 100);
    b[262 * S..262 * S + cnf.len()].copy_from_slice(cnf.as_bytes());
    for i in 0..WORDS {
        put32(&mut b, 280 * S + 4 * i, starts[i]);
        if i + 1 < WORDS {
            let (a, n) = (starts[i] as usize * S, sectors[i] as usize * S);
            b[a..a + n].fill((i % 251) as u8 + 1);
        }
    }
    // Voice table (file 17): one group, one hundred, lines 0 and 2.
    let table: Vec<u8> = [1u16, 4, 1, 8, 3, 0, 0xffff, 1, 1].iter().flat_map(|v| v.to_le_bytes()).collect();
    let at = starts[17] as usize * S;
    b[at..at + S].fill(0);
    b[at..at + table.len()].copy_from_slice(&table);
    // One film: frame sizes after 32 words, then packets of [header, video, sound header, sound].
    let at = starts[FILM] as usize * S;
    b[at..at + S].fill(0);
    for p in 0..PACKETS {
        put32(&mut b, at + 4 * (32 + p), PACKET as u32);
        let packet = starts[FILM + 1] as usize * S + p * PACKET;
        b[packet..packet + PACKET].fill(0);
        put32(&mut b, packet, 1000);
        let sound = packet + 16 + 1000;
        put32(&mut b, sound, 0x6400);
        put32(&mut b, sound + 8, 0x6400);
        b[sound + 16..sound + 16 + 0x6400].fill(p as u8);
    }
    b
}

fn write(folder: &Folder, name: &str, bytes: &[u8]) -> PathBuf {
    let p = folder.0.join(name);
    fs::write(&p, bytes).unwrap();
    p
}

fn run(disc: &Disc, out: &Folder) -> Result<PathBuf, Failure> {
    disc::convert(disc, &out.0, &AtomicBool::new(false), |_, _| {})
}

#[test]
fn european_disc() {
    let (input, out) = (Folder::new("eu-in"), Folder::new("eu-out"));
    let bytes = image("SCES_504.94");
    let iso = write(&input, "spanish.iso", &bytes);
    let found = disc::check(&iso).unwrap();
    assert_eq!(found.kind, Kind::European(Language::Spanish));
    assert!(!disc::already_converted(found.kind, &out.0));
    let file = run(&found, &out).unwrap();
    assert_eq!(out.names(), ["language-spanish.bin"]);
    assert_eq!(fs::metadata(&file).unwrap().len(), found.size);
    assert_eq!(language_pack::find(Language::Spanish, &[out.0.clone()]), Some(file.clone()));
    assert!(disc::already_converted(found.kind, &out.0));
    // The disc image is untouched, and writing again over the result works.
    assert!(fs::read(&iso).unwrap() == bytes);
    run(&found, &out).unwrap();
    assert_eq!(out.names(), ["language-spanish.bin"]);
    // The result is recognised as such if the player gives it back.
    assert_eq!(disc::check(&file).unwrap_err(), Problem::AlreadyOutput);
}

#[test]
fn japanese_disc() {
    let (input, out) = (Folder::new("ja-in"), Folder::new("ja-out"));
    let iso = write(&input, "japan.iso", &image("SLPS_250.50"));
    let found = disc::check(&iso).unwrap();
    assert_eq!(found.kind, Kind::Japanese);
    let file = run(&found, &out).unwrap();
    assert_eq!(out.names(), ["japanese-voices.bin"]);
    let mut voices = voices::Voice::open_data(&file).unwrap();
    assert!(voices.line_spoken(0).is_some() && voices.line_spoken(1).is_none() && voices.line_spoken(2).is_some());
    let mut sound = vec![0i16; voices::BLOCK * 2];
    // A film is known by its rank from the end of the table; block 25 is the start of its second packet.
    assert!(voices.film((WORDS - 2 - FILM) as u32, 25, &mut sound));
    assert!(sound.iter().all(|&s| s == 0x0101));
    assert!(disc::already_converted(found.kind, &out.0));
}

#[test]
fn refused_images() {
    let input = Folder::new("refused");
    let good = image("SCES_504.91");
    let check = |name: &str, bytes: &[u8]| disc::check(&write(&input, name, bytes)).unwrap_err();
    assert_eq!(check("notes.txt", b"hello"), Problem::NotDisc);
    assert_eq!(check("zeros.iso", &vec![0; 100 * S]), Problem::NotDisc);
    assert_eq!(check("a.iso", b"MComprHD........"), Problem::Compressed("CHD"));
    assert_eq!(check("b.cso", b"CISO............"), Problem::Compressed("CSO"));
    assert_eq!(check("c.bin", b"PK\x03\x04............"), Problem::Compressed("ZIP"));
    assert_eq!(check("d.7z", b"7z\xBC\xAF\x27\x1C.........."), Problem::Compressed("7z"));
    assert_eq!(check("us.iso", &image("SLUS_203.12")), Problem::American);
    assert_eq!(check("int.iso", &image("SLPS_250.88")), Problem::International);
    assert_eq!(check("other.iso", &image("SLES_123.45")), Problem::OtherGame("SLES_123.45".into()));
    for half in [good.len() / 2, 300 * S, 261 * S + 10, 100 * S] {
        assert!(matches!(check("cut.iso", &good[..half]), Problem::Truncated(..)), "cut at {half}");
    }
    let mut broken = good.clone();
    broken[280 * S..344 * S].fill(0xff);
    assert_eq!(check("broken.iso", &broken), Problem::Damaged);
    assert!(matches!(disc::check(&input.0.join("missing.iso")).unwrap_err(), Problem::Unreadable(_)));
    assert_eq!(disc::check(&input.0).unwrap_err(), Problem::Folder);
}

#[test]
fn split_images() {
    let (input, out) = (Folder::new("split-in"), Folder::new("split-out"));
    let bytes = image("SCES_504.92");
    write(&input, "g.iso.001", &bytes[..1000 * S]);
    write(&input, "g.iso.002", &bytes[1000 * S..]);
    let found = disc::check(&input.0.join("g.iso.001")).unwrap();
    assert_eq!(found.kind, Kind::European(Language::German));
    run(&found, &out).unwrap();
    let japanese = image("SLPS_250.50");
    write(&input, "j.iso.001", &japanese);
    assert_eq!(disc::check(&input.0.join("j.iso")).unwrap_err(), Problem::SplitJapanese);
}

#[test]
fn cancelled_or_failed_runs_leave_nothing() {
    let (input, out) = (Folder::new("stop-in"), Folder::new("stop-out"));
    // A file that was there before must survive.
    write(&out, "language-italian.bin", b"older file");
    write(&out, "japanese-voices.tmp", b"not ours");
    for (name, program) in [("i.iso", "SCES_504.93"), ("j.iso", "SLPS_250.50")] {
        let found = disc::check(&write(&input, name, &image(program))).unwrap();
        for stop_at in [Step::Extracting, Step::Saving, Step::Checking] {
            let cancel = AtomicBool::new(false);
            let mut calls = 0;
            let result = disc::convert(&found, &out.0, &cancel, |step, _| {
                calls += 1;
                if step == stop_at && (stop_at != Step::Extracting || calls > 3) {
                    cancel.store(true, Ordering::Relaxed);
                }
            });
            // Saving is the extractor's last call: cancelling there is seen after the check.
            assert_eq!(result, Err(Failure::Cancelled), "{name} {stop_at:?}");
            assert_eq!(out.names(), ["japanese-voices.tmp", "language-italian.bin"]);
        }
        // The image shrinks between the check and the conversion.
        fs::write(&found.path, &fs::read(&found.path).unwrap()[..405 * S]).unwrap();
        assert!(matches!(run(&found, &out), Err(Failure::Read(_))));
        assert_eq!(out.names(), ["japanese-voices.tmp", "language-italian.bin"]);
    }
    assert_eq!(fs::read(out.0.join("language-italian.bin")).unwrap(), b"older file");
}

#[test]
fn folder_and_space() {
    let (input, out) = (Folder::new("space-in"), Folder::new("space-out"));
    let mut found = disc::check(&write(&input, "f.iso", &image("SCES_504.91"))).unwrap();
    assert!(disc::writable(&out.0));
    assert!(out.names().is_empty());
    assert!(!disc::writable(&out.0.join("missing")));
    assert!(matches!(disc::convert(&found, &out.0.join("missing"), &AtomicBool::new(false), |_, _| {}), Err(Failure::NotWritable(_))));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&out.0, fs::Permissions::from_mode(0o500)).unwrap();
        let refused = run(&found, &out);
        fs::set_permissions(&out.0, fs::Permissions::from_mode(0o700)).unwrap();
        assert!(matches!(refused, Err(Failure::NotWritable(_))));
    }
    found.size = u64::MAX / 2;
    assert!(matches!(run(&found, &out), Err(Failure::NoSpace(..))));
    assert!(out.names().is_empty());
}

#[test]
fn languages_of_the_interface() {
    let all = ["en_GB.UTF-8", "fr-FR", "de_DE", "it-IT", "es-MX", "ja-JP", "C"].map(Ui::from_locale);
    assert_eq!(all, [Ui::En, Ui::Fr, Ui::De, Ui::It, Ui::Es, Ui::En, Ui::En]);
    assert_eq!(Ui::Fr.size(1_137_090_176), "1,1 Go");
    assert_eq!(Ui::En.size(43_130_880), "43 MB");
    assert_eq!(
        Ui::En.ready(Kind::European(Language::Spanish), 43_130_880),
        "European disc, Spanish: will create language-spanish.bin, 43 MB."
    );
}

/// The check of the written file accepts a voice file made from the real disc (read only).
#[test]
#[ignore]
fn existing_voice_file() {
    let file = PathBuf::from(std::env::var_os("OPENFAYTH_VOICES").expect("OPENFAYTH_VOICES"));
    let found = Disc { path: PathBuf::new(), kind: Kind::Japanese, size: 0 };
    disc::verify(&found, &file).unwrap();
}
