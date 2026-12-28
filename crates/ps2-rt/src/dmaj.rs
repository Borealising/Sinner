//! NATEX46: log of the VIF1 DMAs (gate `FFX_DMAJ`, no effect without the variable).
//!
//! `FFX_DMAJ=lo-hi` (hex): RAM range watched (e.g. `f83140-f86570`, skinned instance
//! buffer of etat_04). `FFX_DMAJ_VBL=<n>`: 1st VBL captured,
//! `FFX_DMAJ_NVBL=<k>` (default 2): number of VBLs captured.
//! `FFX_DMAJ_DIR=<folder>`: outputs
//!  * `segs.bin`: ALL the VIF1 segments of the window (40-byte header:
//!    vbl u64, tadr u32, id u32, qwc u32, src u32, addr u32, hit u32, tag_hi u64; then
//!    16·qwc bytes of data): MSCAL/UNPACK/matrices are decoded offline;
//!  * `hits.txt`: the segments whose source, TADR or ADDR falls in the range.
//! id: 0 REFE, 1 CNT, 2 NEXT, 3 REF, 4 REFS, 5 CALL, 6 RET, 7 END, 8 = normal transfer (MADR/QWC).

use std::io::Write;
use std::sync::{LazyLock, Mutex};

pub struct Cfg {
    pub lo: u32,
    pub hi: u32,
    pub vbl0: u64,
    pub nvbl: u64,
    pub dir: String,
    pub rel: bool,
}

pub static CFG: LazyLock<Option<Cfg>> = LazyLock::new(|| {
    let r = std::env::var("FFX_DMAJ").ok()?;
    let (a, b) = r.split_once('-')?;
    let p = |s: &str| u32::from_str_radix(s.trim().trim_start_matches("0x"), 16).ok();
    // `+k` = k VBL after the 1st VBL seen by the log (unknown start snapshot).
    let vbl0 = std::env::var("FFX_DMAJ_VBL").ok().and_then(|v| v.trim_start_matches('+').parse().ok()).unwrap_or(0);
    let nvbl = std::env::var("FFX_DMAJ_NVBL").ok().and_then(|v| v.parse().ok()).unwrap_or(2);
    let dir = std::env::var("FFX_DMAJ_DIR").unwrap_or_else(|_| ".".into());
    let _ = std::fs::create_dir_all(&dir);
    let rel = std::env::var("FFX_DMAJ_VBL").map(|v| v.starts_with('+')).unwrap_or(false);
    Some(Cfg { lo: p(a)?, hi: p(b)?, vbl0, nvbl, dir, rel })
});

static FILES: Mutex<Option<(std::fs::File, std::fs::File, u64)>> = Mutex::new(None);

/// True during the capture window (otherwise reading a static `Option`).
#[inline]
pub fn on(vbl: u64) -> bool {
    match &*CFG {
        Some(c) => {
            let base = if c.rel { *FIRST.get_or_init(|| vbl) } else { 0 };
            let v0 = base + c.vbl0;
            vbl >= v0 && vbl < v0 + c.nvbl
        }
        None => false,
    }
}

static FIRST: std::sync::OnceLock<u64> = std::sync::OnceLock::new();

/// Records a segment (data already read in RAM by the caller).
pub fn seg(vbl: u64, tadr: u32, id: u32, qwc: u32, src: u32, addr: u32, hi: u64, data: &[u8]) {
    let Some(c) = &*CFG else { return };
    let Ok(mut g) = FILES.lock() else { return };
    if g.is_none() {
        let s = std::fs::File::create(format!("{}/segs.bin", c.dir));
        let h = std::fs::File::create(format!("{}/hits.txt", c.dir));
        match (s, h) {
            (Ok(s), Ok(h)) => *g = Some((s, h, 0)),
            _ => return,
        }
    }
    let Some((s, h, nseg)) = g.as_mut() else { return };
    let in_value = |a: u32| a >= c.lo && a < c.hi;
    let end_value = src.wrapping_add(16 * qwc);
    let hit = (qwc > 0 && src < c.hi && end_value > c.lo) || in_value(tadr) || ((id == 2 || id == 5 || id == 0 || id == 3 || id == 4) && in_value(addr));
    let mut hd = Vec::with_capacity(32);
    hd.extend_from_slice(&vbl.to_le_bytes());
    for v in [tadr, id, qwc, src, addr, hit as u32] {
        hd.extend_from_slice(&v.to_le_bytes());
    }
    hd.extend_from_slice(&hi.to_le_bytes());
    let _ = s.write_all(&hd);
    let _ = s.write_all(data);
    if hit {
        let _ = writeln!(
            h,
            "seg#{} vbl={vbl} tadr=0x{tadr:08x} id={id} qwc={qwc} src=0x{src:08x} addr=0x{addr:08x}",
            *nseg
        );
    }
    *nseg += 1;
}
