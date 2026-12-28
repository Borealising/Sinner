//! Recording and replay of GS frames in GSFR format (version 1).
//!
//! A GSFR frame can be replayed outside the game: it contains the complete state of the GS
//! at the start of the frame and the ordered sequence of the packets received during the frame.
//!
//! Numbering convention: frame N is the image displayed at VBlank N, that is
//! the FFX_GS_VBL capture `vbl_NNNNN.ppm` made at the same VBlank. It contains the packets
//! received between VBlank N-1 and VBlank N; its initial state is taken at VBlank N-1.
//!
//! Recording: `FFX_GS_RECORD=<folder>,<N1>,<N2>,...` (+ FFX_EXP_DISPFB=1 so that
//! the reference is that of the DISPFB output). Without the variable: zero cost (one test).
//! Outputs: `<folder>/fNNNNN.gsfr`, `fNNNNN_ref.ppm` (same writing as FFX_GS_VBL) and
//! `fNNNNN_ref.png`. In recording runs, do not use FFX_GS_DRAW=0/capture.
//!
//! Replay: `FFX_GSFR_REPLAY=<file.gsfr> [FFX_GSFR_OUT=<folder>]` (ffx-run). Writes
//! `fNNNNN_replay.ppm`, `fNNNNN_replay.png`, `fNNNNN_stats.txt`, compares with `fNNNNN_ref.ppm`.
//!
//! Layout (little-endian):
//! - header, 32 bytes: "GSFR" | u32 version=1 | u64 N (VBlank of the image) | u64 N-1
//!   (VBlank of the initial state) | u32 flags (bit0: FFX_EXP_DISPFB active at recording)
//!   | u32 reserved (0);
//! - VRAM: u32 length (4194304) | 4 MiB = local memory at the start of the frame;
//! - privileged registers: u32 n | n x (u32 address (a & !7), u64 value), state at the start;
//! - GS state: u64 length | `Gs::snap_write` (registers 0x00-0xff of both contexts,
//!   PRIM, latched colour/ST/UV, GIF parsers of the 3 paths, pending vertices, CLUT,
//!   host-to-local transfer in progress, exp_disp). The block also contains the VRAM; the replay
//!   copies the VRAM section above over it (identical by construction);
//! - packets, up to the end of the file, in arrival order:
//!   - 0x00 GIF: u8 path (1 = XGKICK VU1, 2 = VIF1 DIRECT, 3 = DMA GIF) | u32 n |
//!     n x u128 (raw quadwords, 16 bytes each);
//!   - 0x01 PRIV: u32 address | u64 value (write of a GS privileged register).

use std::collections::{BTreeMap, HashMap};
use std::io;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::{LazyLock, Mutex};

use crate::gs::{write_png, Gs, FB_H, FB_W};
use crate::snapshot::{R, W};

pub const MAGIC: &[u8; 4] = b"GSFR";
pub const VERSION: u32 = 1;
const VRAM_LEN: usize = 4 * 1024 * 1024;

struct Req {
    dir: String,
    vbls: Vec<u64>,
}

static REQ: LazyLock<Option<Req>> = LazyLock::new(|| {
    let v = std::env::var("FFX_GS_RECORD").ok()?;
    let mut it = v.split(',');
    let dir = it.next()?.trim().to_string();
    let vbls = it.filter_map(|s| s.trim().parse::<u64>().ok()).collect();
    Some(Req { dir, vbls })
});

static EXP_ON: LazyLock<bool> = LazyLock::new(|| std::env::var("FFX_EXP_DISPFB").map(|v| v == "1").unwrap_or(false));

/// Frame being recorded (opened at VBlank N-1, closed at VBlank N).
struct Open {
    target: u64,
    vram: Vec<u8>,
    privs: Vec<(u32, u64)>,
    blob: Vec<u8>,
    pkts: Vec<u8>,
}

static CUR: Mutex<Option<Open>> = Mutex::new(None);
/// Diagnostics (per-frame only): total number of calls to `on_feed`, of which those in the
/// recorded window, and value of the total when the window opened.
static FEEDS: AtomicU64 = AtomicU64::new(0);
static WFEEDS: AtomicU64 = AtomicU64::new(0);
static OPEN_FEEDS: AtomicU64 = AtomicU64::new(0);

/// Called at each VBlank (lib.rs), after the counter increment and before the
/// FFX_GS_VBL capture: closes the frame whose N = `vbl`, opens the frame `vbl + 1` if requested.
pub fn on_vbl(vbl: u64, gs: &mut Gs, privs: &HashMap<u32, u64>) {
    let Some(req) = REQ.as_ref() else { return };
    let mut cur = CUR.lock().unwrap();
    if cur.as_ref().is_some_and(|o| o.target <= vbl) {
        let o = cur.take().unwrap();
        eprintln!(
            "GSFR closes frame {} @vbl {}: window={} calls_feed (total {} since opening)",
            o.target,
            vbl,
            WFEEDS.load(Relaxed),
            FEEDS.load(Relaxed).saturating_sub(OPEN_FEEDS.load(Relaxed))
        );
        match close(req, o, gs) {
            Ok(()) => {}
            Err(e) => eprintln!("GSFR VBL error {vbl}: {e}"),
        }
    }
    // Next requested frame still to come (normally vbl + 1: frame N covers
    // the packets from VBlank N-1 to VBlank N, and its initial state is that of VBlank N-1).
    if cur.is_none() {
        if let Some(&target) = req.vbls.iter().filter(|&&t| t > vbl).min() {
            // Opens only near the target VBlank (tolerates a skipped VBlank): otherwise
            // the window would open hundreds of VBlanks too early.
            if target > vbl + 2 {
                return;
            }
            if target != vbl + 1 {
                eprintln!("GSFR warning: VBlank {vbl} -> frame {target} (late opening, not {})", vbl + 1);
            }
            let mut w = W::new();
            gs.snap_write(&mut w);
            let mut pv: Vec<(u32, u64)> = privs.iter().map(|(k, v)| (*k, *v)).collect();
            pv.sort();
            OPEN_FEEDS.store(FEEDS.load(Relaxed), Relaxed);
            WFEEDS.store(0, Relaxed);
            eprintln!("GSFR opens frame {target} @vbl {vbl} (calls_feed cumulative {})", FEEDS.load(Relaxed));
            *cur = Some(Open { target, vram: gs.local.vm.clone(), privs: pv, blob: w.b, pkts: Vec::new() });
        }
    }
}

fn close(req: &Req, o: Open, gs: &mut Gs) -> io::Result<()> {
    std::fs::create_dir_all(&req.dir)?;
    let base = format!("{}/f{:05}", req.dir, o.target);
    // Reference: same writing as the FFX_GS_VBL capture, at the same VBlank.
    gs.dump_now(&format!("{base}_ref.ppm"));
    write_png(&format!("{base}_ref.png"), FB_W, FB_H, &gs.fb)?;
    let mut out: Vec<u8> = Vec::with_capacity(VRAM_LEN + o.blob.len() + o.pkts.len() + 1024);
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&VERSION.to_le_bytes());
    out.extend_from_slice(&o.target.to_le_bytes());
    out.extend_from_slice(&(o.target - 1).to_le_bytes());
    out.extend_from_slice(&(*EXP_ON as u32).to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&(o.vram.len() as u32).to_le_bytes());
    out.extend_from_slice(&o.vram);
    out.extend_from_slice(&(o.privs.len() as u32).to_le_bytes());
    for (k, v) in &o.privs {
        out.extend_from_slice(&k.to_le_bytes());
        out.extend_from_slice(&v.to_le_bytes());
    }
    out.extend_from_slice(&(o.blob.len() as u64).to_le_bytes());
    out.extend_from_slice(&o.blob);
    out.extend_from_slice(&o.pkts);
    std::fs::write(format!("{base}.gsfr"), &out)?;
    eprintln!("GSFR {base}.gsfr: {} bytes, packets {} bytes", out.len(), o.pkts.len());
    Ok(())
}

/// Called by `Gs::feed`: adds the packet to the open frame.
#[inline]
pub fn on_feed(path: u8, qwords: &[u128]) {
    if REQ.is_none() {
        return;
    }
    FEEDS.fetch_add(1, Relaxed);
    if let Some(o) = CUR.lock().unwrap().as_mut() {
        WFEEDS.fetch_add(1, Relaxed);
        o.pkts.push(0);
        o.pkts.push(path);
        o.pkts.extend_from_slice(&(qwords.len() as u32).to_le_bytes());
        for q in qwords {
            o.pkts.extend_from_slice(&q.to_le_bytes());
        }
    }
}

/// Called by `Ctx::gs_priv_write`: write of a privileged register.
pub fn on_priv(key: u32, val: u64) {
    if REQ.is_none() {
        return;
    }
    if let Some(o) = CUR.lock().unwrap().as_mut() {
        o.pkts.push(1);
        o.pkts.extend_from_slice(&key.to_le_bytes());
        o.pkts.extend_from_slice(&val.to_le_bytes());
    }
}

// ----------------------------------------------------------- statistics (replay)
//
// Active only during `replay`: per-frame counters (primitives, PSM, blend,
// tests, FRAME/ZBUF, transfers). They do not modify the rendering.

static STATS_ON: AtomicBool = AtomicBool::new(false);
static ACC: Mutex<BTreeMap<String, u64>> = Mutex::new(BTreeMap::new());
static LAST_FRAME: [AtomicU64; 4] = [AtomicU64::new(u64::MAX), AtomicU64::new(u64::MAX), AtomicU64::new(u64::MAX), AtomicU64::new(u64::MAX)];
static LAST_TRXREG: AtomicU64 = AtomicU64::new(0);

fn add(k: String) {
    *ACC.lock().unwrap().entry(k).or_default() += 1;
}

/// Called by `Gs::gs_write`: any write of an A+D or REGLIST register.
#[inline]
pub fn on_reg(addr: u8, data: u64) {
    if !STATS_ON.load(Relaxed) {
        return;
    }
    add(format!("wr.reg{addr:02x}"));
    match addr {
        0x4c..=0x4f => {
            let i = (addr - 0x4c) as usize;
            let kind = if addr <= 0x4d { "frame" } else { "zbuf" };
            let prev = LAST_FRAME[i].swap(data, Relaxed);
            if prev != u64::MAX && prev != data {
                add(format!("{kind}.changement_reg{addr:02x}"));
            }
            add(format!("{kind}.write_reg{addr:02x}"));
            if addr <= 0x4d {
                add(format!("{kind}.fbp{:03x}.psm{:02x}.fbw{}", data & 0x1ff, (data >> 24) & 0x3f, (data >> 16) & 0x3f));
            }
        }
        0x52 => LAST_TRXREG.store(data, Relaxed),
        0x53 => {
            let dir = data & 3;
            add(format!("trx.dir{dir}"));
            if dir == 0 {
                let t = LAST_TRXREG.load(Relaxed);
                let (rrw, rrh) = (t & 0xfff, (t >> 32) & 0xfff);
                add("trx.host_pixels".to_string());
                *ACC.lock().unwrap().entry("trx.host_pixels_total".to_string()).or_default() += rrw * rrh;
            }
        }
        _ => {}
    }
}

/// Called by `Gs::vertex_kick` once the primitive is rasterized (after `stat_prims += 1`).
#[inline]
pub fn on_draw(gs: &Gs) {
    if !STATS_ON.load(Relaxed) {
        return;
    }
    let attr = if gs.reg(0x1a) & 1 != 0 { gs.reg(0) } else { (gs.reg(0x1b) & !7) | (gs.reg(0) & 7) };
    let ctx = ((attr >> 9) & 1) as usize;
    let ty = attr & 7;
    add(format!("prim.type{ty}"));
    if attr & (1 << 4) != 0 {
        let tex0 = gs.reg(0x06 + ctx as u8);
        let psm = (tex0 >> 20) & 0x3f;
        add(format!("tex.psm{psm:02x}"));
        if matches!(psm, 19 | 20 | 27 | 36 | 44) {
            let cpsm = (tex0 >> 51) & 0xf;
            let csm = (tex0 >> 55) & 1;
            let bits = if matches!(psm, 19 | 27) { 8 } else { 4 };
            add(format!("tex.indexed{bits}.clut_psm{cpsm:x}.csm{csm}"));
        }
        add(format!("tex.tfx{}", (tex0 >> 35) & 3));
    }
    if attr & (1 << 6) != 0 {
        let a = gs.reg(0x42 + ctx as u8);
        let f = |s: u32| (a >> s) & 3;
        add(format!("blend.A{}B{}C{}D{}", f(0), f(2), f(4), f(6)));
    } else {
        add("blend.off".to_string());
    }
    let t = gs.reg(0x47 + ctx as u8);
    add(format!("test.ate{}.atst{}.zte{}.ztst{}.date{}", t & 1, (t >> 1) & 7, (t >> 16) & 1, (t >> 17) & 3, (t >> 14) & 1));
    add(format!("zbuf.zmsk{}", (gs.reg(0x4e + ctx as u8) >> 32) & 1));
    let fr = gs.reg(0x4c + ctx as u8);
    add(format!("target.fbp{:03x}.psm{:02x}", fr & 0x1ff, (fr >> 24) & 0x3f));
}

// ----------------------------------------------------------------- replay

struct Cur<'a> {
    d: &'a [u8],
    o: usize,
}

impl<'a> Cur<'a> {
    fn b(&mut self, n: usize) -> io::Result<&'a [u8]> {
        if self.d.len() - self.o < n {
            return Err(io::Error::other(format!("unexpected end of file @0x{:x}", self.o)));
        }
        let s = &self.d[self.o..self.o + n];
        self.o += n;
        Ok(s)
    }
    fn u8(&mut self) -> io::Result<u8> {
        Ok(self.b(1)?[0])
    }
    fn u32(&mut self) -> io::Result<u32> {
        Ok(u32::from_le_bytes(self.b(4)?.try_into().unwrap()))
    }
    fn u64(&mut self) -> io::Result<u64> {
        Ok(u64::from_le_bytes(self.b(8)?.try_into().unwrap()))
    }
}

/// Replays a GSFR frame: recreates the Gs from the state, replays the packets, writes the image
/// (same write path as the game's capture) and compares with `fNNNNN_ref.ppm` if it exists.
pub fn replay(path: &str, out_dir: &str) -> io::Result<()> {
    let d = std::fs::read(path)?;
    let mut c = Cur { d: &d, o: 0 };
    if c.b(4)? != MAGIC {
        return Err(io::Error::other("magic GSFR absent"));
    }
    let ver = c.u32()?;
    if ver != VERSION {
        return Err(io::Error::other(format!("GSFR version {ver} not supported")));
    }
    let target = c.u64()?;
    let start = c.u64()?;
    let flags = c.u32()?;
    let _reserve = c.u32()?;
    let nvram = c.u32()? as usize;
    if nvram != VRAM_LEN {
        return Err(io::Error::other(format!("VRAM of {nvram} bytes (expected {VRAM_LEN})")));
    }
    let vram = c.b(nvram)?;
    let np = c.u32()?;
    let mut privs: BTreeMap<u32, u64> = BTreeMap::new();
    for _ in 0..np {
        let k = c.u32()?;
        let v = c.u64()?;
        privs.insert(k, v);
    }
    let count_value = c.u64()? as usize;
    let blob = c.b(count_value)?;

    let mut gs = Gs::new();
    gs.snap_read(&mut R::new(blob))?;
    gs.local.vm.copy_from_slice(vram);
    let exp = flags & 1 != 0;

    STATS_ON.store(true, Relaxed);
    ACC.lock().unwrap().clear();
    let (mut npk, mut nq) = (0u64, 0u64);
    while c.o < d.len() {
        match c.u8()? {
            0 => {
                let p = c.u8()?;
                let n = c.u32()? as usize;
                let raw = c.b(16 * n)?;
                let q: Vec<u128> = raw.chunks_exact(16).map(|x| u128::from_le_bytes(x.try_into().unwrap())).collect();
                gs.feed(&q, p);
                npk += 1;
                nq += n as u64;
            }
            1 => {
                let k = c.u32()?;
                let v = c.u64()?;
                privs.insert(k, v);
                if exp {
                    let r = |a: u32| privs.get(&a).copied().unwrap_or(0);
                    gs.exp_disp = Some((r(0x1200_0000), r(0x1200_0070), r(0x1200_0090)));
                }
            }
            t => return Err(io::Error::other(format!("unknown GSFR packet type {t} @0x{:x}", c.o - 1))),
        }
    }
    STATS_ON.store(false, Relaxed);

    std::fs::create_dir_all(out_dir)?;
    let base = format!("{out_dir}/f{target:05}");
    let replay_ppm = format!("{base}_replay.ppm");
    gs.dump_now(&replay_ppm);
    write_png(&format!("{base}_replay.png"), FB_W, FB_H, &gs.fb)?;

    let mut stats = format!(
        "# frame {target} (initial VBlank state {start}): {npk} GIF packets, {nq} quadwords, exp_disp={}\n",
        if exp { "yes" } else { "non" }
    );
    for (k, v) in ACC.lock().unwrap().iter() {
        stats.push_str(&format!("{k}\t{v}\n"));
    }
    std::fs::write(format!("{base}_stats.txt"), &stats)?;
    eprintln!("GSFR replay frame {target}: {npk} packets, {nq} quadwords -> {replay_ppm}");

    // Byte-by-byte comparison with the reference (FFX_GS_VBL-equivalent capture).
    let dir = std::path::Path::new(path).parent().map(|p| p.to_string_lossy().into_owned()).unwrap_or_else(|| ".".into());
    let refp = format!("{dir}/f{target:05}_ref.ppm");
    match std::fs::read(&refp) {
        Ok(r) => {
            let ours = std::fs::read(&replay_ppm)?;
            if r == ours {
                eprintln!("CMP IDENTICAL: {replay_ppm} == {refp} ({} bytes)", r.len());
            } else {
                let n = r.iter().zip(ours.iter()).filter(|(a, b)| a != b).count();
                let first = r.iter().zip(ours.iter()).position(|(a, b)| a != b);
                eprintln!("CMP DIFFERENT: {n} bytes differ, first @{first:?} (sizes {} / {})", ours.len(), r.len());
            }
        }
        Err(_) => eprintln!("CMP: no reference {refp}"),
    }
    Ok(())
}
