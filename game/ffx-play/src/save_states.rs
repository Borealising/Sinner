//! Player's quick saves (`states` folder): as many as he wants, each in its numbered file, thumbnails, PCSX2 states, and resume.
//! A state is resumed by relaunching the program on it: everything the game keeps outside its memory restarts from zero.
use crate::ui_text::pick;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

#[cfg(any(target_os = "ios", all(test, unix)))]
pub(crate) mod ipad_preview;

/// Thumbnail width.
const VIEW: usize = 200;

fn folder_value() -> PathBuf {
    let states = folder();
    crate::earlier::carry_over(&crate::settings::file_value(), &states);
    states
}
pub fn folder() -> PathBuf {
    std::env::var_os("FFX_STATES").map(PathBuf::from).unwrap_or_else(|| {
        std::env::var_os("FFX_DATA_DIR").map_or("states".into(), |d| PathBuf::from(d).join("states"))
    })
}
fn name_value(k: usize) -> String { if k == 0 { "quick".into() } else { format!("state_{k}") } }
/// Number of the state stored in this file.
fn number_value(p: &Path) -> Option<usize> {
    if p.extension()? != "ffxsnap" { return None; }
    match p.file_stem()?.to_str()? { "quick" => Some(0), s => s.strip_prefix("state_")?.parse().ok().filter(|&k| k > 0 && name_value(k) == s) }
}
pub fn file_value(k: usize) -> PathBuf { folder_value().join(name_value(k) + ".ffxsnap") }
fn view_file(k: usize) -> PathBuf { folder_value().join(name_value(k) + ".ppm") }

pub struct State { /** 0: "quick", file of the versions with fixed slots. */ pub k: usize, /** Seconds since it was written; see `age`. */ pub seconds: u64, pub bytes_value: u64 }

/// The states present, from the most recent to the oldest.
pub fn list_value() -> Vec<State> {
    ps2_rt::frontend::finish_saves();
    let mut l: Vec<_> = std::fs::read_dir(folder_value()).into_iter().flatten().flatten().filter_map(|e| {
        let (k, m) = (number_value(&e.path())?, e.metadata().ok()?);
        #[cfg(target_os = "ios")]
        {
            use std::os::unix::fs::MetadataExt;
            if !e.file_type().ok()?.is_file() || m.nlink() != 1 || k >= u32::MAX as usize {
                return None;
            }
        }
        Some((m.modified().ok()?, k, m.len()))
    }).collect();
    l.sort_by(|a, b| b.cmp(a));
    l.into_iter().map(|(t, k, bytes_value)| State { k, seconds: t.elapsed().unwrap_or_default().as_secs(), bytes_value }).collect()
}

/// Number of a new save: never that of a state present or being written.
pub fn new_value() -> usize {
    static LAST: Mutex<usize> = Mutex::new(0);
    let mut d = LAST.lock().unwrap();
    #[cfg(target_os = "ios")]
    {
        let next = next_ipad_slot(&folder_value(), *d);
        if next == usize::MAX { return next; }
        *d = next;
    }
    #[cfg(not(target_os = "ios"))]
    { *d = list_value().iter().map(|e| e.k).max().unwrap_or(0).max(*d) + 1; }
    *d
}

// Match Glass's 32-bit slot numbers. Keep pending saves, orphan labels,
// previews and links occupied. Even a very large imported filename must
// not wrap the next save around to the legacy quick slot.
#[cfg(any(target_os = "ios", test))]
fn next_ipad_slot(dir: &Path, last: usize) -> usize {
    let mut used = std::collections::BTreeSet::new();
    // A missing directory is valid on the very first save. A failed
    // listing, a non-directory or a symlink must never mean "empty".
    match dir.symlink_metadata() {
        Ok(info) if info.is_dir() => {
            let Ok(entries) = std::fs::read_dir(dir) else { return usize::MAX };
            for entry in entries {
                let Ok(entry) = entry else { return usize::MAX };
                let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
                let Some(tail) = name.strip_prefix("state_") else { continue };
                let Ok(n) = tail.split('.').next().unwrap_or("").parse::<u32>() else { continue };
                if n != 0 && n != u32::MAX { used.insert(n as usize); }
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        _ => return usize::MAX,
    }
    if last != 0 { used.insert(last); }
    let top = used.last().copied().unwrap_or(0);
    if top < u32::MAX as usize - 1 { return top + 1; }
    (1..u32::MAX as usize).find(|i| !used.contains(i)).unwrap_or(usize::MAX)
}

/// Deletes a state and its thumbnail.
pub fn delete_value(k: usize) -> std::io::Result<()> {
    if !ps2_rt::frontend::finish_saves() {
        return Err(std::io::ErrorKind::WouldBlock.into());
    }
    std::fs::remove_file(file_value(k))?;
    let _ = std::fs::remove_file(view_file(k));
    Ok(())
}

/// Age rather than date: local time is not known everywhere.
pub fn age(s: u64) -> String {
    let (n, unit) = match s {
        0..=59 => return pick(["à l'instant", "just now", "gerade eben", "adesso", "ahora mismo"]).into(),
        60..=3599 => (s / 60, "min"),
        3600..=86399 => (s / 3600, "h"),
        86400..=172799 => (1, pick(["jour", "day", "Tag", "giorno", "día"])),
        _ => (s / 86400, pick(["jours", "days", "Tagen", "giorni", "días"])),
    };
    pick(["il y a {n} {u}", "{n} {u} ago", "vor {n} {u}", "{n} {u} fa", "hace {n} {u}"]).replace("{n}", &n.to_string()).replace("{u}", unit)
}

/// PCSX2 states left by the player.
pub fn pcsx2_list() -> Vec<PathBuf> {
    let mut l: Vec<PathBuf> = std::fs::read_dir(folder_value()).into_iter().flatten().flatten().map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("p2s"))).collect();
    l.sort();
    l
}

pub struct Thumbnail { pub l: usize, pub h: usize, pub rgb: Vec<u8> }
pub enum Source { State(usize), Pcsx2(PathBuf) }

pub fn thumbnail(s: &Source) -> Option<Thumbnail> {
    let (l, h, rgb) = match s {
        Source::State(k) => read_ppm(&std::fs::read(view_file(*k)).ok()?)?,
        Source::Pcsx2(p) => read_png(&p2s_import::thumbnail(p)?)?,
    };
    Some(reduce(l, h, &rgb))
}

/// Average of each block; 16:9 beyond a wide game picture, otherwise 4:3 (the game's pixels are not square).
fn reduce(l: usize, h: usize, rgb: &[u8]) -> Thumbnail {
    let vh = if l * 10 > h * 15 { VIEW * 9 / 16 } else { VIEW * 3 / 4 };
    let mut v = Vec::with_capacity(VIEW * vh * 3);
    for y in 0..vh { for x in 0..VIEW {
        let bounds = |i: usize, n: usize, t: usize| { let a = i * t / n; a..((i + 1) * t / n).max(a + 1) };
        let (mut s, mut n) = ([0u32; 3], 0);
        for j in bounds(y, vh, h) { for i in bounds(x, VIEW, l) { for c in 0..3 { s[c] += rgb[3 * (j * l + i) + c] as u32; } n += 1; } }
        v.extend(s.map(|t| (t / n) as u8));
    } }
    Thumbnail { l: VIEW, h: vh, rgb: v }
}

fn read_ppm(d: &[u8]) -> Option<(usize, usize, Vec<u8>)> {
    let (mut fields, mut p) = (Vec::new(), 0);
    while fields.len() < 4 {
        let end_value = p + d.get(p..)?.iter().position(|c| c.is_ascii_whitespace())?;
        fields.push(std::str::from_utf8(&d[p..end_value]).ok()?);
        p = end_value + 1;
    }
    let (l, h) = (fields[1].parse::<usize>().ok()?, fields[2].parse::<usize>().ok()?);
    (fields[0] == "P6" && l > 0 && h > 0 && l <= 8192 && h <= 8192).then_some(())?;
    Some((l, h, d.get(p..p + l * h * 3)?.to_vec()))
}

fn read_png(d: &[u8]) -> Option<(usize, usize, Vec<u8>)> {
    let mut dec = png::Decoder::new_with_limits(std::io::Cursor::new(d), png::Limits { bytes: 64 << 20 });
    dec.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut r = dec.read_info().ok()?;
    let mut t = vec![0; r.output_buffer_size()?];
    let i = r.next_frame(&mut t).ok()?;
    let n = i.color_type.samples();
    (n >= 3 && i.width > 0 && i.height > 0).then_some(())?;
    Some((i.width as usize, i.height as usize, t[..i.buffer_size()].chunks_exact(n).flat_map(|p| [p[0], p[1], p[2]]).collect()))
}

static MESSAGE: Mutex<Option<(String, Instant)>> = Mutex::new(None);

/// Short announcement in a corner, two and a half seconds.
pub fn announce(t: impl Into<String>) { *MESSAGE.lock().unwrap() = Some((t.into(), Instant::now())); }
pub fn message() -> Option<String> { MESSAGE.lock().unwrap().as_ref().filter(|m| m.1.elapsed() < Duration::from_millis(2500)).map(|m| m.0.clone()) }

/// Prepares the writing of slot `k` by the game; returns the file where the engine must place the displayed picture.
pub fn request_value(k: usize) -> Option<String> {
    // iPad has a single pending preview. Pair it with the preceding
    // completion before accepting another shortcut or replacement.
    if ps2_rt::frontend::saves_pending() || ps2_rt::frontend::PATH_STATE.lock().unwrap().is_some() {
        announce("Still saving");
        return None;
    }
    suit();
    #[cfg(target_os = "ios")]
    if k >= u32::MAX as usize {
        announce("No free quick save slot");
        return None;
    }
    if let Err(e) = std::fs::create_dir_all(folder_value()) { announce(pick(["Dossier « states » impossible", "Cannot create the \"states\" folder", "Ordner „states“ nicht möglich", "Cartella «states» impossibile", "No se puede crear «states»"])); eprintln!("STATES: {e}"); return None; }
    #[cfg(target_os = "ios")]
    if !folder_value().symlink_metadata().is_ok_and(|m| m.is_dir()) {
        announce("Quick save folder unavailable");
        return None;
    }
    *ps2_rt::frontend::PATH_STATE.lock().unwrap() = Some(file_value(k).to_string_lossy().into_owned());
    #[cfg(target_os = "ios")]
    {
        extern "C" { fn sinner_begin_save(); }
        unsafe { sinner_begin_save(); }
        Some(ipad_preview::request(k))
    }
    #[cfg(not(target_os = "ios"))]
    Some(folder_value().join(name_value(k) + ".view")).map(|p| { let _ = std::fs::remove_file(&p); p.to_string_lossy().into_owned() })
}

/// At each picture: has the game finished writing a state? Then the announcement, and stores its thumbnail.
pub fn suit() {
    while let Some((path, succeeded)) = ps2_rt::frontend::next_save_result() {
        finish_slot(path, succeeded);
    }
}

fn finish_slot(path_value: String, succeeded: bool) {
    let Some(k) = number_value(Path::new(&path_value)) else { return };
    announce(if succeeded { pick(["Sauvegarde {k} faite", "Save {k} done", "Spielstand {k} gespeichert", "Salvataggio {k} fatto", "Partida {k} guardada"]).replace("{k}", &k.to_string()) }
        else { pick(["Sauvegarde impossible", "Could not save", "Speichern fehlgeschlagen", "Salvataggio fallito", "No se pudo guardar"]).into() });
    #[cfg(target_os = "ios")]
    {
        extern "C" { fn sinner_end_save(); }
        unsafe { sinner_end_save(); }
        ipad_preview::finished(k, Path::new(&path_value), succeeded);
    }
    #[cfg(not(target_os = "ios"))]
    if succeeded { store_preview(k); }
}

#[cfg(not(target_os = "ios"))]
fn store_preview(k: usize) {
    let raw_value = folder_value().join(name_value(k) + ".view");
    std::thread::spawn(move || {
        // The engine writes the picture on its side: wait for it a little.
        for _ in 0..50 {
            if let Some((l, h, rgb)) = std::fs::read(&raw_value).ok().and_then(|d| read_ppm(&d)) {
                let v = reduce(l, h, &rgb);
                let mut o = format!("P6\n{} {}\n255\n", v.l, v.h).into_bytes();
                o.extend(v.rgb);
                let _ = std::fs::write(view_file(k), o);
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        let _ = std::fs::remove_file(&raw_value);
    });
}

#[cfg(not(target_os = "ios"))]
static RESUME: Mutex<Option<PathBuf>> = Mutex::new(None);

#[cfg(target_os = "ios")]
pub enum Prepared { Snapshot(PathBuf, Vec<u8>), Restart }
#[cfg(target_os = "ios")]
pub fn restart() {
    *RESUME.lock().unwrap() = Some(Prepared::Restart);
}
#[cfg(target_os = "ios")]
static RESUME: Mutex<Option<Prepared>> = Mutex::new(None);

#[cfg(target_os="ios")]
pub fn take_resume() -> Option<Prepared> { RESUME.lock().unwrap().take() }

/// Glass checks a selected file without changing any game state.
/// The actual load repeats this check on the bytes it will resume from.
#[cfg(target_os = "ios")]
#[no_mangle]
pub extern "C" fn sinner_check_snapshot(path: *const std::ffi::c_char) -> u8 {
    use std::ffi::CStr;
    if path.is_null() || ps2_rt::memcard::snapshot_busy() { return 0; }
    // The save library keeps the selected NSString alive for this call.
    let Ok(name) = (unsafe { CStr::from_ptr(path) }).to_str() else { return 0; };
    match read_for_resume(Path::new(name)) {
        Err(_) => 0,
        Ok(data) if &data[40..44] == b"SNR1" => 2,
        Ok(_) => 1,
    }
}

#[cfg(target_os = "ios")]
pub fn load_selection(import: bool) -> Result<(), String> {
    use std::ffi::{c_char, CStr};
    extern "C" {
        fn of_selected_slot() -> u32;
        fn of_selected_import() -> *const c_char;
    }
    if ps2_rt::memcard::snapshot_busy() { return Err("Card in use".into()); }
    if !import { return choose(&file_value(unsafe { of_selected_slot() } as usize)); }
    let ptr = unsafe { of_selected_import() };
    if ptr.is_null() { return Err("No state selected".into()); }
    // Only accept an existing regular file in the state's own directory.
    let name = unsafe { CStr::from_ptr(ptr) }.to_str().map_err(|_| "Invalid filename")?;
    let path = pcsx2_list().into_iter().find(|p| {
        p.file_name().and_then(|s| s.to_str()) == Some(name)
            && p.symlink_metadata().is_ok_and(|m| m.is_file())
    }).ok_or("Missing PCSX2 state")?;
    choose(&path)
}

/// Read once, while the active session can still reject the load. A file
/// edited, replaced or removed in Files later cannot change what we restore.
#[cfg(any(target_os = "ios", test))]
fn read_for_resume(path: &Path) -> Result<Vec<u8>, String> {
    use std::io::Read;
    let meta = path.symlink_metadata().map_err(|e| e.to_string())?;
    let len = meta.len();
    if !meta.is_file() || !(32 * 1024 * 1024..=256 * 1024 * 1024).contains(&len) {
        return Err("Invalid save file".into());
    }
    let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let mut data = Vec::new();
    data.try_reserve_exact(len as usize + 1).map_err(|_| "Not enough memory for Quick Load")?;
    file.take(len + 1).read_to_end(&mut data).map_err(|e| e.to_string())?;
    if data.len() as u64 != len {
        return Err("Save file changed during Quick Load".into());
    }
    ps2_rt::snapshot::validate_layout(&data).map_err(|_| "Damaged or incompatible save file")?;
    Ok(data)
}

/// State to resume on game exit; a PCSX2 state is converted first.
pub fn choose(p: &Path) -> Result<(), String> {
    if !ps2_rt::frontend::finish_saves() { return Err("Still saving".into()); }
    let ready = if p.extension().is_some_and(|e| e.eq_ignore_ascii_case("p2s")) {
        let s = folder_value().join("pcsx2.tmp");
        p2s_import::convert(p, &s)?;
        s
    } else { p.to_path_buf() };
    #[cfg(target_os = "ios")]
    let ready = {
        let bytes = read_for_resume(&ready)?;
        Prepared::Snapshot(ready, bytes)
    };
    #[cfg(not(target_os = "ios"))]
    if !std::fs::read(&ready).is_ok_and(|d| d.starts_with(b"FFXSNAP\0") && d.get(16..24).is_some_and(|t| t == (d.len() as u64).to_le_bytes())) { return Err("damaged file".into()); }
    *RESUME.lock().unwrap() = Some(ready);
    Ok(())
}

/// All at the end of the program: relaunches it on the chosen state. Only returns if there is none, or if the relaunch fails.
pub fn relaunch() {
    #[cfg(target_os = "ios")]
    let Some(Prepared::Snapshot(p, _)) = take_resume() else { return };
    #[cfg(not(target_os = "ios"))]
    let Some(p) = RESUME.lock().unwrap().take() else { return };
    #[cfg(any(target_os = "android", target_os = "ios"))]
    {
        // The launcher activity watches this file and restarts the game on the saved state.
        let dir = std::env::var_os("FFX_DATA_DIR").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."));
        let request = dir.join("resume.txt");
        match std::fs::write(&request, p.to_string_lossy().as_bytes()) {
            Ok(()) => eprintln!("STATES: resume requested -> {}", p.display()),
            Err(e) => eprintln!("STATES: resume request failed: {e}"),
        }
        return;
    }
    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    {
        let Ok(moi) = std::env::current_exe() else { return };
        eprintln!("STATES: resuming {}", p.display());
        let mut c = std::process::Command::new(moi);
        c.args(std::env::args_os().skip(1).filter(|a| a != "--without-launcher")).arg("--without-launcher").env("FFX_SNAPSHOT_LOAD", &p);
        // A PCSX2 state contains the normals computed by the game; ours do not.
        if p.ends_with("pcsx2.tmp") { c.env("FFX_ENGINE_NORMALS_RAM", "1"); } else { c.env_remove("FFX_ENGINE_NORMALS_RAM"); }
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            extern "C" { fn close(f: i32) -> i32; }
            // Same process: screen, sound and graphics card must be handed back first.
            for f in 3..1024 { unsafe { close(f); } }
            eprintln!("STATES: restart failed: {}", c.exec());
        }
        #[cfg(not(unix))]
        if let Err(e) = c.spawn() { eprintln!("STATES: restart failed: {e}"); }
    }
}

/// Trials: only one at a time changes the states folder.
#[cfg(test)]
pub static TRIAL_FOLDER: Mutex<()> = Mutex::new(());

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_value() {
        let _only = TRIAL_FOLDER.lock();
        for k in [0, 1, 5, 6, 123] { assert_eq!(number_value(&file_value(k)), Some(k)); }
        for f in ["state_0.ffxsnap", "state_07.ffxsnap", "state_3.ppm", "state_x.ffxsnap", "other.ffxsnap"] { assert_eq!(number_value(Path::new(f)), None); }
        let a = new_value();
        assert_eq!(new_value(), a + 1); // the first one is not written yet
    }

    #[test]
    fn ipad_reserves_metadata_and_never_wraps_to_quick() {
        use std::fs;
        let dir = std::env::temp_dir().join(format!("slot-number-{}-{:?}", std::process::id(), std::thread::current().id()));
        fs::create_dir(&dir).unwrap();
        assert_eq!(next_ipad_slot(&dir, 0), 1);
        for name in ["quick.ffxsnap", "state_1.ffxsnap", "state_3.sinner.plist", "state_4.ppm",
                     "state_4294967295.ffxsnap", "state_18446744073709551615.ffxsnap"] {
            fs::write(dir.join(name), b"test").unwrap();
        }
        assert_eq!(next_ipad_slot(&dir, 0), 5);
        assert_eq!(next_ipad_slot(&dir, 5), 6);
        assert_eq!(next_ipad_slot(&dir.join("missing"), 0), 1);
        assert_eq!(next_ipad_slot(&dir.join("quick.ffxsnap"), 0), usize::MAX);
        fs::write(dir.join("STATE_6.FFXSNAP"), b"test").unwrap();
        assert_eq!(next_ipad_slot(&dir, 0), 7);
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&dir, dir.join("link")).unwrap();
            assert_eq!(next_ipad_slot(&dir.join("link"), 0), usize::MAX);
        }
        fs::write(dir.join("state_4294967294.ffxsnap"), b"test").unwrap();
        assert_eq!(next_ipad_slot(&dir, 0), 2);
        assert_eq!(next_ipad_slot(&dir, 2), 5);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn quick_load_keeps_checked_bytes_and_rejects_bad_files() {
        use std::fs;
        let _only = TRIAL_FOLDER.lock().unwrap();
        let unique = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let dir = std::env::temp_dir().join(format!("sinner-resume-{}-{unique}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let file = dir.join("state_1.ffxsnap");
        assert!(read_for_resume(&dir).is_err());
        assert!(read_for_resume(&file).is_err());
        fs::write(&file, b"short").unwrap();
        assert!(read_for_resume(&file).is_err());
        fs::File::create(&file).unwrap().set_len(256 * 1024 * 1024 + 1).unwrap();
        assert!(read_for_resume(&file).is_err());

        ps2_rt::Ctx::new().snapshot_save(file.to_str().unwrap()).unwrap();
        #[cfg(unix)]
        {
            let link = dir.join("state_2.ffxsnap");
            std::os::unix::fs::symlink(&file, &link).unwrap();
            assert!(read_for_resume(&link).is_err());
            fs::remove_file(link).unwrap();
        }
        let bytes = read_for_resume(&file).unwrap();
        use std::io::{Seek, SeekFrom, Write};
        let mut edited = fs::OpenOptions::new().write(true).open(&file).unwrap();
        edited.seek(SeekFrom::Start(12)).unwrap();
        edited.write_all(&[0; 4]).unwrap();
        drop(edited);
        assert!(read_for_resume(&file).is_err());
        fs::remove_file(&file).unwrap();
        fs::remove_dir(dir).unwrap();
        // The file has gone away but the selected buffer is still intact.
        ps2_rt::snapshot::validate_layout(&bytes).unwrap();
    }

    #[test]
    fn thumbnails_and_files_damaged() {
        crate::ui_text::FORCED.set(Some(ffx_assets::language_pack::Language::English));
        let mut d = b"P6\n512 416\n255\n".to_vec();
        assert!(read_ppm(&d).is_none());
        d.extend([90u8; 512 * 416 * 3]);
        let (l, h, rgb) = read_ppm(&d).unwrap();
        let v = reduce(l, h, &rgb);
        assert_eq!((v.l, v.h, v.rgb.len()), (200, 150, 200 * 150 * 3));
        assert!(v.rgb.iter().all(|&c| c == 90));
        assert_eq!(reduce(684, 416, &vec![0; 684 * 416 * 3]).h, 112);
        assert!(read_ppm(b"P6\n99999999 9\n255\n").is_none() && read_png(b"abc").is_none());
        assert_eq!((age(5), age(7300)), ("just now".into(), "2 h ago".into()));
    }
}
