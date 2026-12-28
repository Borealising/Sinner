//! T5a — VU1 coverage counters (diagnostic, inert without `FFX_DL_STATS`).
//!
//! One line per VU1 launch handled by the native model:
//!   `DLSTAT vbl=<n> img=<k2a0|img2> pc=0x<pc> nv=<vertices> sorting=<triangles> gifq=<q>`
//! The counters are read by the T5a coverage analysis; no effect on the
//! default path (a single read of the environment variable on the first call).

use std::sync::{LazyLock, Mutex};

static ON: LazyLock<bool> = LazyLock::new(|| std::env::var_os("FFX_DL_STATS").is_some());
static LOG: LazyLock<Option<Mutex<std::io::BufWriter<std::fs::File>>>> = LazyLock::new(|| {
    let p = std::env::var("FFX_DL_STATS").ok()?;
    let f = std::fs::OpenOptions::new().create(true).append(true).open(p).ok()?;
    Some(Mutex::new(std::io::BufWriter::new(f)))
});

pub fn active_value() -> bool {
    *ON && LOG.is_some()
}

/// Records a launch. `nv` = vertices, `sorting` = triangles, `gifq` = GIF qwords.
pub fn note(img: &str, pc: u32, nv: u32, sorting: u32, gifq: u32) {
    if !active_value() { return; }
    let Some(m) = LOG.as_ref() else { return };
    if let Ok(mut f) = m.lock() {
        use std::io::Write;
        let _ = writeln!(f, "DLSTAT vbl={} img={} pc=0x{:04x} nv={} tri={} gifq={}",
            crate::mattrace::VBL.load(std::sync::atomic::Ordering::Relaxed), img, pc, nv, sorting, gifq);
        let _ = f.flush();
    }
}
