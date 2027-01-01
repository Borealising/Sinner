//! A frame and a save can reach us in either order. Only publish a thumbnail
//! after both succeed. Keep the full-size capture out of the user's Files.
use super::{read_ppm, reduce};
use std::{
    fs,
    io::Write,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicU64, Ordering},
        Mutex,
    },
};

static NEXT: AtomicU64 = AtomicU64::new(1);
static PENDING: Mutex<Option<Capture>> = Mutex::new(None);

struct Capture {
    ticket: String,
    slot: usize,
    frame: Option<Vec<u8>>,
    save: Option<(PathBuf, fs::Metadata)>,
}

pub fn request(slot: usize) -> String {
    let ticket = format!("sinner-preview-{}", NEXT.fetch_add(1, Ordering::Relaxed));
    *PENDING.lock().unwrap() = Some(Capture {
        ticket: ticket.clone(),
        slot,
        frame: None,
        save: None,
    });
    ticket
}

pub fn frame(ticket: &str, pixels: Vec<u8>) {
    let mut state = PENDING.lock().unwrap();
    let Some(job) = state.as_mut() else { return };
    if job.ticket == ticket && job.frame.is_none() {
        job.frame = Some(pixels);
        dispatch(&mut state);
    }
}

pub fn finished(slot: usize, path: &Path, success: bool) {
    let mut state = PENDING.lock().unwrap();
    let Some(job) = state.as_mut() else { return };
    if job.slot != slot {
        return;
    }
    let meta = path.symlink_metadata().ok();
    if !success || !meta.as_ref().is_some_and(|m| m.is_file() && m.nlink() == 1) {
        *state = None;
        return;
    }
    job.save = Some((path.into(), meta.unwrap()));
    dispatch(&mut state);
}

fn dispatch(state: &mut Option<Capture>) {
    if !state
        .as_ref()
        .is_some_and(|s| s.save.is_some() && s.frame.is_some())
    {
        return;
    }
    let job = state.take().unwrap();
    // Readback can already be queued when an on-screen save is cancelled.
    // Only this matched pair can produce a preview, even across restarts.
    let _ = std::thread::Builder::new().spawn(move || {
        let (path, metadata) = job.save.unwrap();
        let _ = publish(&path, &metadata, &job.ticket, &job.frame.unwrap());
    });
}

fn publish(path: &Path, saved: &fs::Metadata, ticket: &str, raw: &[u8]) -> std::io::Result<()> {
    let Some((w, h, pixels)) = read_ppm(raw) else {
        return Ok(());
    };
    let thumb = reduce(w, h, &pixels);
    let staging = path.with_file_name(format!(".{ticket}-{}.new", std::process::id()));
    let mut out = fs::File::create_new(&staging)?;
    let result = (|| {
        write!(out, "P6\n{} {}\n255\n", thumb.l, thumb.h)?;
        out.write_all(&thumb.rgb)?;
        drop(out);
        // Files, Recovery, or another quick save may have replaced this slot.
        let current = path.symlink_metadata()?;
        if current.is_file()
            && current.nlink() == 1
            && current.dev() == saved.dev()
            && current.ino() == saved.ino()
            && current.len() == saved.len()
            && current.modified()? == saved.modified()?
        {
            fs::rename(&staging, path.with_extension("ppm"))?;
        }
        Ok(())
    })();
    let _ = fs::remove_file(staging);
    result
}

#[test]
fn preview_needs_the_same_completed_save() {
    let root = std::env::temp_dir().join(format!("sinner-preview-{}", std::process::id()));
    fs::create_dir(&root).unwrap();
    let snap = root.join("state_1.ffxsnap");
    let thumb = snap.with_extension("ppm");
    fs::write(&snap, b"first").unwrap();
    let before = snap.metadata().unwrap();
    let frame_bytes = b"P6\n1 1\n255\nabc";
    let first = request(1);
    frame(&first, frame_bytes.to_vec());
    finished(1, &snap, false);
    assert!(PENDING.lock().unwrap().is_none());
    assert!(!thumb.exists());
    let second = request(1);
    finished(1, &snap, true);
    frame(&first, frame_bytes.to_vec());
    assert!(PENDING.lock().unwrap().as_ref().unwrap().frame.is_none());
    finished(1, &snap, false);
    fs::rename(&snap, root.join("previous")).unwrap();
    fs::write(&snap, b"other").unwrap();
    publish(&snap, &before, &first, frame_bytes).unwrap();
    assert!(!thumb.exists());
    publish(&snap, &snap.metadata().unwrap(), &second, frame_bytes).unwrap();
    let (w, h, rgb) = read_ppm(&fs::read(&thumb).unwrap()).unwrap();
    assert_eq!((w, h), (200, 150));
    assert_eq!(&rgb[0..3], b"abc");
    for first_frame in [false, true] {
        fs::remove_file(&thumb).unwrap();
        let ticket = request(1);
        if first_frame {
            frame(&ticket, frame_bytes.to_vec());
            finished(1, &snap, true);
        } else {
            finished(1, &snap, true);
            frame(&ticket, frame_bytes.to_vec());
        }
        for _ in 0..200 {
            if thumb.exists() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let (_, _, pixels) = read_ppm(&fs::read(&thumb).unwrap()).unwrap();
        assert_eq!(pixels, rgb);
        assert!(PENDING.lock().unwrap().is_none());
    }
    fs::remove_dir_all(root).unwrap();
}
