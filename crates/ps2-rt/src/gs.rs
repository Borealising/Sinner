//! Software rendering of the GS (Graphics Synthesizer).
//!
//! Chain: GIF / VIF DIRECT DMA → tags → GIF packets (PACKED / REGLIST / IMAGE)
//! → GS registers → primitives (points, lines, triangles, sprites) rasterized
//! into the GS local memory (`gs_mem`), at the FRAME address of the context
//! (PSMCT32/24/16 swizzle), with Z test (ZBUF), alpha test, alpha blending
//! (ALPHA), scissor, FBMSK mask, textures (TEX0, CLAMP, TEXA, CLUT).
//! The RGB framebuffer `fb` (640x512) is reread from local memory at the
//! moment of the dumps. Limits: no bilinear filtering, no mipmap,
//! no fog, no DATE, no anti-aliasing.
//!
//! Specification points (GS User's Manual / PCSX2 GSState.cpp):
//! - GIF tag: NLOOP 0-14, EOP 15, PRE 46, PRIM 47-57, FLG 58-59, NREG 60-63;
//!   if PRE=1 in PACKED mode, the PRIM field of the tag is written into PRIM;
//! - PACKED: 0x0 PRIM, 0x1 RGBAQ, 0x2 ST, 0x3 UV, 0x4 XYZF2, 0x5 XYZ2,
//!   0x6-0x9 TEX0/CLAMP (low 64 bits), 0xA FOG, 0xC XYZF3, 0xD XYZ3,
//!   0xE A+D (data bits 0-63, address bits 64-71), 0xF NOP;
//! - XYZ2 (A+D): X bits 0-15, Y bits 16-31, Z bits 32-63.

use std::io::Write;

use crate::gs_mem::{elem_index, linear_index, LocalMem, TexState, VM_BYTES};
use crate::gs_tables::{
    BLOCK_TABLE_16, BLOCK_TABLE_16S, BLOCK_TABLE_32, BLOCK_TABLE_4, BLOCK_TABLE_8, COLUMN_TABLE_16, COLUMN_TABLE_32,
    COLUMN_TABLE_4, COLUMN_TABLE_8,
};

pub const FB_W: usize = 640;
pub const FB_H: usize = 512;

/// Fallback colour for an undecodable texel (visible on screen for debugging).
const MISSING_TEXEL: [u8; 4] = [255, 0, 255, 128];

#[derive(Clone, Copy, Default, Debug)]
struct Vertex {
    /// Window position (after XYOFFSET), in pixels.
    x: f64,
    y: f64,
    z: f64,
    r: f32,
    g: f32,
    b: f32,
    a: f32,
    /// ST and Q coordinates (perspective: s/q) and UV (in texels).
    s: f32,
    t: f32,
    q: f32,
    u: f32,
    v: f32,
}

/// FFX_GS_REGWATCH=1: logs every write to FRAME/ZBUF (0x4c..0x4f).
/// Limits the REGWATCH log to 20 lines.
static REGLOG: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// Suspicious FRAME/ZBUF value: unknown PSM (not 0,1,2,3,8,10) or FBP outside
/// the VRAM (9 bits). Legitimate boot values therefore no longer use up the line quota.
#[inline]
fn frame_suspect(v: u64) -> bool {
    let psm6 = (v >> 24) & 0x3f;
    let psm4 = (v >> 24) & 0x0f;
    let ok = |p: u64| matches!(p, 0 | 1 | 2 | 3 | 8 | 10);
    !(ok(psm6) || ok(psm4)) || (v & 0x1ff) > 0x1ff
}

static WATCH_FRAME: std::sync::LazyLock<bool> =
    std::sync::LazyLock::new(|| std::env::var_os("FFX_GS_REGWATCH").is_some());

/// State of the GIF parser for one path.
#[derive(Clone, Copy, Default)]
struct GifState {
    loops_left: u32,
    flg: u8,
    nreg: u32,
    regs: u64,
    reg_pos: u32,
    tag: u64,
}

#[derive(Clone)]
pub struct Gs {
    /// FFX_EXP_DISPFB=1: (PMODE, DISPFB1, DISPFB2) copied from the privileged registers.
    pub exp_disp: Option<(u64, u64, u64)>,
    /// Display frozen for FFX_GS_DRAW=0 after a p2s resume: avoids bimodality
    /// when the game switches DISPFB to a buffer never rasterized.
    pub pinned_exp_disp: Option<(u64, u64, u64)>,
    /// GS registers addressed by A+D (memory of the last writes).
    regs: [u64; 256],
    /// Current primitive type (PRIM bits 0-2).
    prim_type: u8,
    /// Current colour (RGBAQ).
    color: [u8; 4],
    /// Last ST and Q latched (PACKED and A+D packets).
    st: (f32, f32),
    q: f32,
    /// Last UV latched (in texels).
    uv: (f32, f32),
    /// Vertex queue (the last 3 are enough for strips/fans).
    green: Vec<Vertex>,
    /// Local memory (texture + host-to-local transfers + framebuffer).
    pub local: LocalMem,
    /// Internal CLUT buffer (raw entries) and CBP0/CBP1 (CLD 2-5).
    clut: Box<[u32; 512]>,
    cbp01: [u32; 2],
    /// CLUT loads performed / ignored (CLD).
    pub stat_clut_loads: [u64; 2],
    // --- GIF parser state ---
    /// Original path of the current GIF stream: 1=XGKICK VU1, 2=VIF1 DIRECT, 3=DMA GIF.
    cur_path: u8,
    /// Circular history of the last 32 GIF events (path, tag/register, value).
    pub evq: std::collections::VecDeque<(u8, u64, u64)>,
    /// History already printed?
    pub evq_dumped: bool,
    /// Last GIF tag read (for the log).
    cur_tag: u64,
    /// GIF parser states per path (P1 = XGKICK VU1, P2 = VIF1 DIRECT,
    /// P3 = DMA GIF). The GS registers stay shared: only the position in the stream
    /// of each path is independent, as on the real machine.
    path_states: [GifState; 3],
    /// Path currently loaded in the scalar fields above.
    active_path: usize,
    loops_left: u32,
    gif_flg: u8,
    gif_nreg: u32,
    gif_regs: u64,
    gif_reg_pos: u32,
    /// RGB24 framebuffer (FB_W x FB_H), reread from local memory.
    pub fb: Vec<u8>,
    /// True if anything has been drawn since the last dump.
    pub dirty: bool,
    /// Number of vertices / primitives processed (diagnostic).
    pub stat_prims: u64,
    pub stat_kicks: u64,
    pub stat_texels_missing: u64,
    /// Undecoded texels, by texture PSM.
    pub stat_missing_by_psm: [u64; 64],
    /// Primitives drawn, by texture PSM (TME=1).
    pub stat_tex_prims_by_psm: [u64; 64],
    /// Primitives drawn by type, and among them textured ones (TME).
    pub stat_by_prim: [u64; 8],
    pub stat_tme: u64,
    /// PRIM writes by type (diagnostic): A+D/PACKED/REGLIST.
    pub prim_writes: [u64; 8],
    /// PRIM coming from a GIF tag (PRE=1), by type.
    pub prim_tag_writes: [u64; 8],
    /// Pixels written.
    pub stat_pixels: u64,
    /// Vertex colours (RGBAQ) of the drawn primitives: total, of which black,
    /// and sum of the channels (for the RGB average).
    pub stat_rgba_total: u64,
    pub stat_rgba_zero: u64,
    pub stat_rgba_sum: [u64; 4],
    /// Primitives per target (FBP, FRAME PSM).
    pub stat_targets: std::collections::BTreeMap<(u32, u8), u64>,
    /// Last FRAME used for a drawing at least 512 px wide (main target).
    pub main_frame: u64,
    /// Number of images written.
    pub frames_written: u32,
    out_dir: Option<String>,
    max_frames: u32,
    dbg_left: u32,
    /// Number of GIF DMA chains completed.
    pub chains: u64,
    every: u64,
    /// Draw gate (FFX_GS_DRAW): mode, current state (set at each VBlank by
    /// `draw_vbl`), capture spacing (0 if FFX_GS_VBL is absent) and number of
    /// frames drawn before each capture. Outside the saved state.
    draw_mode: DrawMode,
    draw_on: bool,
    cap_every: u64,
    cap_k: u64,
}

impl Default for Gs {
    fn default() -> Self {
        Self::new()
    }
}

/// Disabling for measurements (variable FFX_GS_ABLATE, comma-separated list):
/// `nopre` (ignores PRE of the tags), `directclut` (CLUT read at CBP without
/// buffer/CSA), `noz` (no Z test), `noblend` (no alpha blending), `oldadc`
/// (ADC vertices ignored), `nocsm1` (no swap of bits 3/4 of the PSMT8 CLUT index),
/// `linear` (indexed texels read without swizzle).
#[inline]
pub fn ablate(flag: &str) -> bool {
    static F: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    // Called per primitive and per vertex: without FFX_GS_ABLATE, immediate return.
    let list_value = F.get_or_init(|| std::env::var("FFX_GS_ABLATE").unwrap_or_default());
    !list_value.is_empty() && list_value.split(',').any(|f| f == flag)
}

/// Bit field of a 64-bit register.
#[inline]
fn bits(v: u64, lo: u32, n: u32) -> u64 {
    (v >> lo) & ((1u64 << n) - 1)
}

/// `FFX_GS_PRIMSTATS=1`: PER-PRIMITIVE diagnostic statistics
/// (`stat_targets`, `stat_rgba_*`, `stat_by_prim`, `stat_tex_prims_by_psm`).
/// They only feed the reports (`GSREPLAY`, detailed `VBL` line) and
/// cost one `BTreeMap` entry per primitive: 23 000 per image in the
/// heavy 3D scene. Disabled by default (rendering and state unchanged).
#[inline]
pub fn prim_stats_on() -> bool {
    static A: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *A.get_or_init(|| std::env::var("FFX_GS_PRIMSTATS").map(|v| v != "0").unwrap_or(false))
}

// ---------------------------------------------------------------------------
// Indexed texture diagnostic (text on screen). VBlank window given by
// FFX_TEX_DIAG_FROM / FFX_TEX_DIAG_TO; line quota per VBlank
// FFX_TEX_DIAG_MAX (default 300). Write only: no change to the rendering.
// STATIC counters (outside the saved state).

static DIAG_VBL: AtomicU64 = AtomicU64::new(0);
static DIAG_LINES: AtomicU64 = AtomicU64::new(0);
static DIAG_LAST_VBL: AtomicU64 = AtomicU64::new(u64::MAX);
static DIAG_SEQ: AtomicU64 = AtomicU64::new(0);

fn diag_range() -> (u64, u64) {
    static R: std::sync::OnceLock<(u64, u64)> = std::sync::OnceLock::new();
    *R.get_or_init(|| {
        let g = |n: &str| std::env::var(n).ok().and_then(|v| v.parse::<u64>().ok());
        (
            g("FFX_TEX_DIAG_FROM").unwrap_or(u64::MAX),
            g("FFX_TEX_DIAG_TO").unwrap_or(u64::MAX),
        )
    })
}

/// True if the current VBlank is in the window and the line quota of
/// this VBlank is not used up (counted).
fn diag_take() -> bool {
    let (from, to) = diag_range();
    if from == u64::MAX {
        return false;
    }
    let v = DIAG_VBL.load(Relaxed);
    if v < from || v > to {
        return false;
    }
    if DIAG_LAST_VBL.swap(v, Relaxed) != v {
        DIAG_LINES.store(0, Relaxed);
        DIAG_SEQ.store(0, Relaxed);
    }
    let max = std::env::var("FFX_TEX_DIAG_MAX").ok().and_then(|s| s.parse().ok()).unwrap_or(300u64);
    DIAG_LINES.fetch_add(1, Relaxed) < max
}

// ---------------------------------------------------------------------------
// Primitive watch (FFX_PRIM_WATCH="x0,y0,x1,y1,vbl0,vbl1[,max_lines]").
// For each primitive, counts the pixels deposited in the given rectangle (no
// Z/alpha test: we want to know WHICH write lands there) and prints a line with TEX0, CLUT,
// target and bounding box. Write only; STATIC counters (outside the
// saved state), no change to the rendering.

struct PrimWatch {
    x0: i64,
    y0: i64,
    x1: i64,
    y1: i64,
    from: u64,
    to: u64,
    max: u64,
}

static PRIM_WATCH: std::sync::OnceLock<Option<PrimWatch>> = std::sync::OnceLock::new();

fn prim_watch() -> Option<&'static PrimWatch> {
    PRIM_WATCH
        .get_or_init(|| {
            let v = std::env::var("FFX_PRIM_WATCH").ok()?;
            let n: Vec<i64> = v.split(',').filter_map(|s| s.trim().parse().ok()).collect();
            if n.len() < 6 {
                return None;
            }
            Some(PrimWatch {
                x0: n[0].min(n[2]),
                y0: n[1].min(n[3]),
                x1: n[0].max(n[2]),
                y1: n[1].max(n[3]),
                from: n[4].max(0) as u64,
                to: n[5].max(0) as u64,
                max: if n.len() > 6 { n[6].max(0) as u64 } else { 400 },
            })
        })
        .as_ref()
}

static PW_MINX: std::sync::atomic::AtomicI64 = std::sync::atomic::AtomicI64::new(i64::MAX);
static PW_MAXX: std::sync::atomic::AtomicI64 = std::sync::atomic::AtomicI64::new(i64::MIN);
static PW_MINY: std::sync::atomic::AtomicI64 = std::sync::atomic::AtomicI64::new(i64::MAX);
static PW_MAXY: std::sync::atomic::AtomicI64 = std::sync::atomic::AtomicI64::new(i64::MIN);
static PW_N: AtomicU64 = AtomicU64::new(0);
static PW_MISS: AtomicU64 = AtomicU64::new(0);
static PW_LINES: AtomicU64 = AtomicU64::new(0);
/// Descriptor (TEX0/CLUT/type/target) of the current primitive.
static PW_DESC: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

/// Prints the previous primitive if it deposited pixels in the rectangle.
fn prim_watch_flush() {
    let Some(w) = prim_watch() else { return };
    let minx = PW_MINX.swap(i64::MAX, Relaxed);
    let maxx = PW_MAXX.swap(i64::MIN, Relaxed);
    let miny = PW_MINY.swap(i64::MAX, Relaxed);
    let maxy = PW_MAXY.swap(i64::MIN, Relaxed);
    let n = PW_N.swap(0, Relaxed);
    let miss = PW_MISS.swap(0, Relaxed);
    let desc = PW_DESC.lock().ok().and_then(|mut d| d.take());
    if n == 0 || minx > maxx || miny > maxy {
        return;
    }
    if maxx < w.x0 || minx > w.x1 || maxy < w.y0 || miny > w.y1 {
        return;
    }
    if PW_LINES.fetch_add(1, Relaxed) >= w.max {
        return;
    }
    let Some(desc) = desc else { return };
    eprintln!("PRIMW {desc} bbox=({minx},{miny})-({maxx},{maxy}) px={n} miss={miss}");
}

// ---------------------------------------------------------------------------
// Diagnostic funnel (FFX_GS_FUNNEL=1). STATIC counters (outside the
// saved state, so no effect on resume); no change to the rendering.
// Active only from vbl FUNNEL_FROM_VBL. Paths: P1 = XGKICK VU1,
// P2 = VIF1 DIRECT, P3 = DMA GIF.

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicU8, Ordering::Relaxed};

const FUNNEL_FROM_VBL: u64 = 880;
const NP: usize = 3;
const Z64: AtomicU64 = AtomicU64::new(0);
const Z32: AtomicU32 = AtomicU32::new(0);
const R2: [AtomicU64; 2] = [Z64; 2];
const R3: [AtomicU64; 3] = [Z64; 3];
const R4: [AtomicU64; 4] = [Z64; 4];
const R8: [AtomicU64; 8] = [Z64; 8];
const R256: [AtomicU64; 256] = [Z64; 256];

static ENV_FUNNEL: std::sync::LazyLock<bool> =
    std::sync::LazyLock::new(|| std::env::var("FFX_GS_FUNNEL").map(|v| v == "1").unwrap_or(false));
static FUNNEL_ON: AtomicBool = AtomicBool::new(false);
/// Number (1..) of the PATH1 packet being fed (0 = none).
static FUNNEL_SEQ: AtomicU64 = AtomicU64::new(0);
/// Shape of the last vertex (GS register 0x04/0x05/0x0c/0x0d).
static CUR_FORM: AtomicU8 = AtomicU8::new(0);
static F_PKT: [AtomicU64; NP] = [Z64; NP];
static F_TAG: [[AtomicU64; 3]; NP] = [R3; NP];
static F_TAG_NL0: [AtomicU64; NP] = [Z64; NP];
static F_REG: [[AtomicU64; 256]; NP] = [R256; NP];
static F_AD: [AtomicU64; NP] = [Z64; NP];
static F_VTX: [AtomicU64; NP] = [Z64; NP];
static F_ADC: [AtomicU64; NP] = [Z64; NP];
static F_FORM3: [AtomicU64; NP] = [Z64; NP];
static F_KICK: [AtomicU64; NP] = [Z64; NP];
static F_KPRIM: [[AtomicU64; 8]; NP] = [R8; NP];
static F_KCTX: [[AtomicU64; 2]; NP] = [R2; NP];
static F_NODRAW: [AtomicU64; NP] = [Z64; NP];
static F_RAST: [[AtomicU64; 8]; NP] = [R8; NP];
/// Rejections before rasterization: 0 zero area, 1 outside scissor, 2 invalid type, 3 other.
static F_REJ: [[AtomicU64; 4]; NP] = [R4; NP];
static F_FRAG: [AtomicU64; NP] = [Z64; NP];
static F_FSCI: [AtomicU64; NP] = [Z64; NP];
/// Alpha test failures, by AFAIL (0 KEEP, 1 FB_ONLY, 2 ZB_ONLY, 3 RGB_ONLY).
static F_AFAIL: [[AtomicU64; 4]; NP] = [R4; NP];
static F_FATE: [AtomicU64; NP] = [Z64; NP];
static F_FZ: [AtomicU64; NP] = [Z64; NP];
static F_FZOOB: [AtomicU64; NP] = [Z64; NP];
static F_FBOOB: [AtomicU64; NP] = [Z64; NP];
static F_DATEON: [AtomicU64; NP] = [Z64; NP];
static F_DATEREJ: [AtomicU64; NP] = [Z64; NP];
static F_PIX: [AtomicU64; NP] = [Z64; NP];
/// Vertices whose raw X and Y (12.4) are zero; vertices whose ST/Q are aberrant (|f| > 1e6 or not finite).
static F_XY0: [AtomicU64; NP] = [Z64; NP];
static F_STBAD: [AtomicU64; NP] = [Z64; NP];
/// Trace per packet (index = packet number 1..=3): vertices printed, first kick printed.
static TRV_N: [AtomicU32; 4] = [Z32; 4];
static TRK_DONE: [AtomicU32; 4] = [Z32; 4];

/// FFX_NULL_AD_NOP read once (and not at every A+D).
static NULL_AD_NOP: std::sync::LazyLock<bool> = std::sync::LazyLock::new(|| std::env::var("FFX_NULL_AD_NOP").is_ok());

/// FFX_GS_DRAW: `0` = full decoding, no primitive pixel drawn;
/// `capture` = drawing only in the frames that precede a capture
/// (FFX_GS_VBL + FFX_GS_VBL_EVERY, K frames with FFX_GS_DRAW_K, default 1).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum DrawMode {
    Normal,
    Off,
    Capture,
}

static DRAW_MODE: std::sync::LazyLock<DrawMode> = std::sync::LazyLock::new(|| match std::env::var("FFX_GS_DRAW").as_deref() {
    Ok("0") => DrawMode::Off,
    Ok("capture") => DrawMode::Capture,
    Ok("") | Err(_) => DrawMode::Normal,
    Ok(v) => {
        eprintln!("FFX_GS_DRAW={v} unknown: normal mode");
        DrawMode::Normal
    }
});

/// FFX_GS_PROFILE=1: timers (ns) around feed(), of the drawings (points,
/// lines, sprites, triangles) and of the HOST->LOCAL transfers; `GS-PROF`
/// report at each VBlank that is a multiple of 100. Static counters: no effect
/// on the rendering and outside the saved state.
static PROFILE_ON: std::sync::LazyLock<bool> = std::sync::LazyLock::new(|| std::env::var("FFX_GS_PROFILE").map(|v| v == "1").unwrap_or(false));
static PROFILE_T0: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
static P_FEED: AtomicU64 = Z64;
static P_TRX: AtomicU64 = Z64;
/// Indices: 0 points, 1 lines, 2 sprites, 3 triangles.
static P_DRAW: [AtomicU64; 4] = [Z64; 4];
static P_DRAW_N: [AtomicU64; 4] = [Z64; 4];
/// TRXDIR commands: HOST->LOCAL (0), LOCAL->HOST (1, not implemented), LOCAL->LOCAL (2).
static TRX_CMD: [AtomicU64; 4] = [Z64; 4];

/// Counters of the light mode (frequency of the avoided work, shown by `GS-PROF`).
/// Outside the saved state, incremented only when `FFX_GS_PROFILE=1`.
static LIGHT_WEIGHT_TAGS: AtomicU64 = Z64;
static LIGHT_WEIGHT_PACKED: AtomicU64 = Z64;
static LIGHT_WEIGHT_REGLIST: AtomicU64 = Z64;
static LIGHT_WEIGHT_IMAGE_QW: AtomicU64 = Z64;
static LIGHT_WEIGHT_AD: AtomicU64 = Z64;
static LIGHT_WEIGHT_OBS: AtomicU64 = Z64;

/// "Light GS" mode (`FFX_GS_LIGHT`, active by default with GPU rendering).
///
/// Role: decide whether the CPU decoder gives up redoing the work already done by
/// the GPU rendering (vertex analysis, rasterization, VRAM/CLUT/local copy writes).
/// Inputs: `FFX_PLAY_RENDER` (vk/gles/compute, or none + FFX_NATIVE=1),
/// `FFX_GS_LIGHT` (0 = disables, 1 = forces, default = 1 on GPU), `FFX_GS_DRAW`,
/// `FFX_PLAY_RENDER_CHECK`. Output: true only if GPU rendering is active
/// AND the software rasterizer is off (otherwise its VRAM stays necessary).
/// Origin: duplicate measured in the `ffx-gs` profile (task gslight1); same
/// safeguard as `gs_compute::active_value()` (`gs_compute.rs:85-87`).
///
/// natperf1 addition: the `null` backend produces NO image, so the CPU VRAM mirror and
/// `vertex_kick` have no reader. They are removed only in measurement (`FFX_NATIVE_PERF=1`)
/// with `FFX_NATIVE=1` (3D rendering is then ensured by ffx-natif): the default path
/// stays strictly unchanged.
pub fn active_light_weight() -> bool {
    static LIGHT_WEIGHT: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *LIGHT_WEIGHT.get_or_init(|| {
        let render = std::env::var("FFX_PLAY_RENDER").unwrap_or_default();
        let native = std::env::var("FFX_NATIVE").map(|v| v == "1").unwrap_or(false)
            && std::env::var("FFX_NATIVE_PERF").map(|v| v == "1").unwrap_or(false);
        let request_value = std::env::var("FFX_GS_LIGHT").map(|v| v != "0").unwrap_or(true);
        let draw = std::env::var("FFX_GS_DRAW").map(|v| v != "0").unwrap_or(true);
        let check = std::env::var("FFX_PLAY_RENDER_CHECK").map(|v| v == "1").unwrap_or(false);
        // char6: character texture capture lives in `clut_control`
        // (TEX0 write), which the light mode never goes through; when
        // it is requested (`FFX_DL_CHARACTER_TEX=1`), full decoding resumes.
        let capture = crate::gs_mem::capture_active_character();
        let active_value = active_light_weight_from(&render, native, request_value, draw, check, capture);
        if active_value {
            eprintln!("GS-LIGHT: minimal CPU decoding (no vertex_kick nor VRAM writes; observed registers kept)");
        }
        active_value
    })
}

/// Role: decide the light mode from explicit parameters (pure function,
/// testable without environment variables).
/// Inputs: `render` = backend (`vk`/`gles`/`compute`/`null`), `native` =
/// `FFX_NATIVE=1`, `request_value` = `FFX_GS_LIGHT != 0`, `draw` = `FFX_GS_DRAW != 0`,
/// `check` = rendering comparison active.
/// Outputs: true if the CPU may give up rasterization and VRAM writes
/// (no reader of this data). Origin: logic extracted from
/// `active_light_weight()` (gs.rs:436), null+native addition of natperf1.
pub fn active_light_weight_from(render: &str, native: bool, request_value: bool, draw: bool, check: bool, capture: bool) -> bool {
    let backend_gpu = matches!(render, "vk" | "gles" | "compute");
    let backend_null_without_reader = render == "null" && native;
    // `capture` (char5/char6): taking a picture of a texture at the TEX0 write
    // requires the full path (`clut_control` + VRAM IMAGE writes), which the light
    // mode skips entirely — in s34 the cache stayed empty.
    (backend_gpu || backend_null_without_reader) && request_value && !draw && !check && !capture
}

/// "Light + capture" mode (perf3, `FFX_PERF3_LIGHT_CAPTURE`, active by default,
/// `=0` restores the historical full decoding).
///
/// Role: when the character capture (`FFX_DL_CHARACTER_TEX=1`) disables the light
/// mode although the GPU rendering already receives the packets (`live_feed`), keep
/// only what the capture actually reads — VRAM IMAGE writes (`trx_push`),
/// TEX0/TEX2/TRX/TEXA registers and `clut_control` — and skip the
/// building of primitives (`vertex_kick`), which has no reader when the CPU
/// rasterizer is off (`FFX_GS_DRAW=0`). Measured: in native this is +39.7 ms/image of CPU on the
/// ffx-gs thread against the default (bench-b38def1 gs=5.96 s against bench-b40nat gs=29.80 s,
/// same GIF stream).
/// Inputs: same variables as [`active_light_weight`], plus `engine_value`.
/// Outputs: true only on GPU (excluding compute, where the CPU VRAM is already
/// not kept) with capture active and raster off.
/// Origin: `active_light_weight` (gs.rs:444); the capture only reads
/// `local.vm`/`clut` at TEX0 (`capture_tex0_character`, gs.rs:1618).
pub fn light_weight_capture_active() -> bool {
    static ACTIVE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ACTIVE.get_or_init(|| {
        let engine_value = std::env::var("FFX_PERF3_LIGHT_CAPTURE").map(|v| v != "0").unwrap_or(true);
        let render = std::env::var("FFX_PLAY_RENDER").unwrap_or_default();
        let native = std::env::var("FFX_NATIVE").map(|v| v == "1").unwrap_or(false)
            && std::env::var("FFX_NATIVE_PERF").map(|v| v == "1").unwrap_or(false);
        let request_value = std::env::var("FFX_GS_LIGHT").map(|v| v != "0").unwrap_or(true);
        let draw = std::env::var("FFX_GS_DRAW").map(|v| v != "0").unwrap_or(true);
        let check = std::env::var("FFX_PLAY_RENDER_CHECK").map(|v| v == "1").unwrap_or(false);
        let capture = crate::gs_mem::capture_active_character();
        // The diagnostic funnel counts the vertices: we keep the full path.
        let active_value = engine_value && !funnel_env() && light_weight_capture_from(capture, &render, native, request_value, draw, check);
        if active_value {
            eprintln!("GS-LIGHT-CAPTURE: selective decoding (VRAM transfers + clut_control kept, vertex_kick skipped)");
        }
        active_value
    })
}

/// Role: decide the light+capture mode from explicit parameters
/// (pure function, testable without environment).
/// Inputs: `engine_value` = perf3 switch, `capture` = character capture active,
/// `render`/`native`/`request_value`/`draw`/`check` as in [`active_light_weight_from`].
/// Outputs: true if the decoder may skip `vertex_kick` while feeding the
/// capture. Origin: [`light_weight_capture_active`].
pub fn light_weight_capture_from(capture: bool, render: &str, native: bool, request_value: bool, draw: bool, check: bool) -> bool {
    capture
        && render != "compute"
        && active_light_weight_from(render, native, request_value, draw, check, false)
}

/// IMAGE transfers kept in selective light+capture mode (perf3,
/// `FFX_PERF3_TRX_SELECTIVE`, active by default, `=0` = all transfers written
/// into the CPU VRAM as in full mode).
///
/// Role: pay `trx_push` (swizzle of the 466 MB/image measured) only for the
/// transfers the capture can re-read — indexed textures transferred in
/// their native PSM, and small transfers (≤ 1024 pixels = 4 KB in CT32, the case of the
/// 256-entry CLUTs read by `clut_load`). Large CT32 transfers (scenery, views,
/// FMV) are never re-read by `capture_tex0_character`, which reads the pages
/// of the TEX0 in the layout of the texture's PSM: a CT32 upload already there
/// would produce a false capture with the full path.
/// Inputs: `dpsm` of the armed transfer, dimensions of the window.
/// Outputs: true if the IMAGE data must write the CPU VRAM.
/// Origin: `capture_tex0_character`/`clut_load` (gs_mem.rs) — the only readers of
/// the CPU VRAM when the raster is off.
pub fn trx_pertinent_from(dpsm: u8, rrw: usize, rrh: usize) -> bool {
    matches!(dpsm & 0x3f, 19 | 20 | 27 | 36 | 44) || rrw.saturating_mul(rrh) <= 1024
}

/// Switch of the TRX selective mode, subordinate to the light+capture mode.
pub fn trx_active_selective() -> bool {
    static A: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *A.get_or_init(|| {
        std::env::var("FFX_PERF3_TRX_SELECTIVE").map(|v| v != "0").unwrap_or(true) && light_weight_capture_active()
    })
}

/// A+D registers kept in light mode.
///
/// Role: keep track of only the registers that could have a reader outside the
/// rasterizer (TRXDIR/BITBLTBUF/TRXPOS/TRXREG for a VRAM→EE transfer,
/// SIGNAL/FINISH/LABEL for the waits). Inputs: A+D address.
/// Output: true if the value must be stored in `Gs::regs`.
/// Origin: `gs.rs:1173-1207` (in the full path these writes only arm
/// the CPU VRAM, which is removed in light mode).
#[inline]
fn light_weight_reg_observable(addr: u8) -> bool {
    matches!(addr, 0x50..=0x53 | 0x60..=0x63)
}

/// Increments a diagnostic counter only if `FFX_GS_PROFILE=1`, so as to cost
/// nothing on the default path (at most one atomic load per count).
#[inline]
fn light_weight_count(counter: &AtomicU64) {
    if *PROFILE_ON {
        counter.fetch_add(1, Relaxed);
    }
}

#[inline]
fn pt() -> Option<std::time::Instant> {
    if *PROFILE_ON {
        Some(std::time::Instant::now())
    } else {
        None
    }
}

#[inline]
fn pacc(acc: &AtomicU64, t: Option<std::time::Instant>) {
    if let Some(t) = t {
        acc.fetch_add(t.elapsed().as_nanos() as u64, Relaxed);
    }
}

fn profile_report(vbl: u64) {
    let wall = PROFILE_T0.get_or_init(std::time::Instant::now).elapsed().as_secs_f64();
    let s = |a: &AtomicU64| a.load(Relaxed) as f64 * 1e-9;
    let feed = s(&P_FEED);
    let trx = s(&P_TRX);
    let d = |k: usize| format!("{:.2}s/{}", s(&P_DRAW[k]), P_DRAW_N[k].load(Relaxed));
    let cmd = |k: usize| TRX_CMD[k].load(Relaxed);
    eprintln!(
        "GS-PROF vbl={vbl} wall={wall:.2}s feed={feed:.2}s ({:.1}% of wall) trx_h2l={trx:.2}s point={} line={} sprite={} tri={} trxdir_h2l={} trxdir_l2h={} trxdir_l2l={} light_weight_tags={} light_weight_packed={} light_weight_reglist={} light_weight_image_qw={} light_weight_ad={} light_weight_obs={}",
        100.0 * feed / wall.max(1e-9),
        d(0),
        d(1),
        d(2),
        d(3),
        cmd(0),
        cmd(1),
        cmd(2),
        LIGHT_WEIGHT_TAGS.load(Relaxed),
        LIGHT_WEIGHT_PACKED.load(Relaxed),
        LIGHT_WEIGHT_REGLIST.load(Relaxed),
        LIGHT_WEIGHT_IMAGE_QW.load(Relaxed),
        LIGHT_WEIGHT_AD.load(Relaxed),
        LIGHT_WEIGHT_OBS.load(Relaxed)
    );
}

#[inline]
fn fa() -> bool {
    FUNNEL_ON.load(Relaxed)
}

#[inline]
fn inc(a: &AtomicU64) {
    a.fetch_add(1, Relaxed);
}

#[inline]
fn count_reg(p: usize, a: usize) {
    if fa() {
        inc(&F_REG[p.min(2)][a & 0xff]);
    }
}

fn ldv(a: &[AtomicU64]) -> Vec<u64> {
    a.iter().map(|x| x.load(Relaxed)).collect()
}

fn reg_name(a: usize) -> &'static str {
    match a {
        0x00 => "PRIM",
        0x01 => "RGBAQ",
        0x02 => "ST",
        0x03 => "UV",
        0x04 => "XYZF2",
        0x05 => "XYZ2",
        0x06 => "TEX0_1",
        0x07 => "TEX0_2",
        0x08 => "CLAMP_1",
        0x09 => "CLAMP_2",
        0x0a => "FOG",
        0x0c => "XYZF3",
        0x0d => "XYZ3",
        0x0e => "A+D",
        0x0f => "NOP",
        0x14 => "TEX1_1",
        0x15 => "TEX1_2",
        0x16 => "TEX2_1",
        0x17 => "TEX2_2",
        0x18 => "XYOFFSET_1",
        0x19 => "XYOFFSET_2",
        0x1a => "PRMODECONT",
        0x1b => "PRMODE",
        0x40 => "SCISSOR_1",
        0x41 => "SCISSOR_2",
        0x42 => "ALPHA_1",
        0x47 => "TEST_1",
        0x4c => "FRAME_1",
        0x4e => "ZBUF_1",
        0x50 => "BITBLTBUF",
        0x51 => "TRXPOS",
        0x52 => "TRXREG",
        0x53 => "TRXDIR",
        _ => "?",
    }
}

/// Activates/deactivates the funnel according to the vbl (called at VBlank; without
/// FFX_GS_FUNNEL=1, does nothing). Prints the report every 10 vbl.
pub fn funnel_vbl(vbl: u64) {
    if !*ENV_FUNNEL {
        return;
    }
    FUNNEL_ON.store(vbl >= FUNNEL_FROM_VBL, Relaxed);
    if vbl >= FUNNEL_FROM_VBL && vbl % 10 == 0 {
        funnel_report(vbl);
    }
}

pub fn funnel_env() -> bool {
    *ENV_FUNNEL
}

/// Counts a packet received on path `path` (1..3); returns its number (0 if inactive).
pub fn funnel_recv(path: u8) -> u64 {
    if !fa() {
        return 0;
    }
    F_PKT[(path.clamp(1, 3) - 1) as usize].fetch_add(1, Relaxed) + 1
}

pub fn funnel_set_seq(s: u64) {
    FUNNEL_SEQ.store(s, Relaxed);
}

fn funnel_report(vbl: u64) {
    const PN: [&str; NP] = ["P1 XGKICK", "P2 VIF1-DIRECT", "P3 DMA-GIF"];
    eprintln!("FUNNEL vbl={vbl} xgkicks_total_from_launch={}", crate::XGKICKS.load(Relaxed));
    for p in 0..NP {
        let t = format!("FUNNEL vbl={vbl} {}", PN[p]);
        let tags = ldv(&F_TAG[p]);
        eprintln!(
            "{t} a) packets={} tags={} [PACKED={} REGLIST={} IMAGE={}] NLOOP0={}",
            ldv(&F_PKT[p..p + 1])[0],
            tags.iter().sum::<u64>(),
            tags[0],
            tags[1],
            tags[2],
            ldv(&F_TAG_NL0[p..p + 1])[0]
        );
        let regs: Vec<String> = (0..256)
            .filter_map(|a| {
                let n = F_REG[p][a].load(Relaxed);
                (n > 0).then(|| format!("0x{a:02x}({})={n}", reg_name(a)))
            })
            .collect();
        eprintln!("{t} b) writes per address (A+D={}): {}", ldv(&F_AD[p..p + 1])[0], regs.join(" "));
        eprintln!(
            "{t} c) vertices={} without_kick_adc={} shape_xyz3={} kicks={} kick_per_prim[0..7]={:?} kick_per_ctxt[0,1]={:?} prims_formees_without_draw={} vertices_xy_raw_zeros={} vertices_st_q_absurd={}",
            ldv(&F_VTX[p..p + 1])[0],
            ldv(&F_ADC[p..p + 1])[0],
            ldv(&F_FORM3[p..p + 1])[0],
            ldv(&F_KICK[p..p + 1])[0],
            ldv(&F_KPRIM[p]),
            ldv(&F_KCTX[p]),
            ldv(&F_NODRAW[p..p + 1])[0],
            ldv(&F_XY0[p..p + 1])[0],
            ldv(&F_STBAD[p..p + 1])[0]
        );
        let r = ldv(&F_REJ[p]);
        eprintln!(
            "{t} d) prims_rasteriseur_per_type[0..7]={:?} rejets_before_raster: area_zero={} outside_scissor={} type_invalid={} other_bbox_empty={}",
            ldv(&F_RAST[p]),
            r[0],
            r[1],
            r[2],
            r[3]
        );
        eprintln!(
            "{t} e) frags={} rejection_scissor={} rejection_atest(AFAIL=KEEP)={} failures_atest_per_afail[KEEP,FB_ONLY,ZB_ONLY,RGB_ONLY]={:?} rejection_ztest={} z_outside_frame={} fb_outside_frame={} DATE_on={} date_rejection_theorique_non_apply={} pixels_written={}",
            ldv(&F_FRAG[p..p + 1])[0],
            ldv(&F_FSCI[p..p + 1])[0],
            ldv(&F_FATE[p..p + 1])[0],
            ldv(&F_AFAIL[p]),
            ldv(&F_FZ[p..p + 1])[0],
            ldv(&F_FZOOB[p..p + 1])[0],
            ldv(&F_FBOOB[p..p + 1])[0],
            ldv(&F_DATEON[p..p + 1])[0],
            ldv(&F_DATEREJ[p..p + 1])[0],
            ldv(&F_PIX[p..p + 1])[0]
        );
    }
}

impl Gs {
    /// Number (1..=3) of the PATH1 packet being fed if the detailed trace is active.
    fn trace_seq(&self) -> u64 {
        if !fa() || self.active_path != 0 {
            return 0;
        }
        let s = FUNNEL_SEQ.load(Relaxed);
        if (1..=3).contains(&s) {
            s
        } else {
            0
        }
    }

    /// Counts a GIF tag (called after reading the tag) and traces the first 3 PATH1 packets.
    fn funnel_tag(&self, lo: u64, hi: u64, nloop: u32, pre: bool) {
        if !fa() {
            return;
        }
        let p = self.active_path.min(2);
        inc(&F_TAG[p][self.gif_flg.min(2) as usize]);
        if nloop == 0 {
            inc(&F_TAG_NL0[p]);
        }
        let s = self.trace_seq();
        if s > 0 {
            eprintln!(
                "FUNNEL-TAG packet={s} NLOOP={nloop} EOP={} PRE={} PRIM=0x{:03x} FLG={} NREG={} REGS=0x{hi:016x}",
                (lo >> 15) & 1,
                pre as u8,
                bits(lo, 47, 11),
                self.gif_flg,
                self.gif_nreg
            );
        }
    }

    /// Counts a pushed vertex; traces the first 6 of each traced packet and the
    /// context at the first kick.
    fn funnel_vertex(&self, v: &Vertex, draw: bool, x_raw: i32, y_raw: i32, z: u32, form: u8) {
        if !fa() {
            return;
        }
        let p = self.active_path.min(2);
        inc(&F_VTX[p]);
        if x_raw == 0 && y_raw == 0 {
            inc(&F_XY0[p]);
        }
        if [v.s, v.t, v.q].iter().any(|f| !f.is_finite() || f.abs() > 1e6) {
            inc(&F_STBAD[p]);
        }
        if draw {
            inc(&F_KICK[p]);
            inc(&F_KPRIM[p][(self.prim_type & 7) as usize]);
            inc(&F_KCTX[p][self.ctxt()]);
        }
        let s = self.trace_seq();
        if s == 0 {
            return;
        }
        let si = s as usize;
        let n = TRV_N[si].fetch_add(1, Relaxed);
        if n < 6 {
            let adc = if form == 0x0c || form == 0x0d { "n/a(XYZ3)".to_string() } else { (!draw as u8).to_string() };
            eprintln!(
                "FUNNEL-VTX packet={s} n={n} form=0x{form:02x} X={:.4} Y={:.4} (12.4 raw x=0x{:04x} y=0x{:04x}, after XYOFFSET) Z={z} ADC={adc} KICK={} ST=({:.6},{:.6}) Q={:.6} RGBAQ=({},{},{},{}) UV=({:.4},{:.4})",
                v.x,
                v.y,
                x_raw as u16,
                y_raw as u16,
                draw as u8,
                self.st.0,
                self.st.1,
                self.q,
                self.color[0],
                self.color[1],
                self.color[2],
                self.color[3],
                self.uv.0,
                self.uv.1
            );
        }
        if draw && TRK_DONE[si].swap(1, Relaxed) == 0 {
            let c = self.ctxt();
            eprintln!(
                "FUNNEL-CTX packet={s} first kick: prim_type={} PRIM=0x{:x} CTXT={c} FRAME=0x{:x} ZBUF=0x{:x} TEST=0x{:x} ALPHA=0x{:x} SCISSOR=0x{:x} XYOFFSET=0x{:x} TEX0=0x{:x}",
                self.prim_type,
                self.regs[0],
                self.regs[0x4c + c],
                self.regs[0x4e + c],
                self.regs[0x47 + c],
                self.regs[0x42 + c],
                self.regs[0x40 + c],
                self.regs[0x18 + c],
                self.regs[0x06 + c]
            );
        }
    }

    /// Classifies a formed primitive: rasterized (by type), rejected before
    /// rasterization (reason), or formed without drawing (ADC).
    fn funnel_prim(&self, prim: Option<&[Vertex]>, draw: bool) {
        if !fa() {
            return;
        }
        let p = self.active_path.min(2);
        let t = (self.prim_type & 7) as usize;
        match (prim, draw) {
            (Some(pv), true) => match self.funnel_reject(pv) {
                None => inc(&F_RAST[p][t]),
                Some(r) => inc(&F_REJ[p][r]),
            },
            (Some(_), false) => inc(&F_NODRAW[p]),
            (None, true) => inc(&F_REJ[p][2]),
            (None, false) => {}
        }
    }

    /// Reason for rejecting a primitive before rasterization (None = to be rasterized).
    /// Same footprint rules as `draw_point`, `draw_line`, `fill_rect`, `fill_sorting`.
    fn funnel_reject(&self, pv: &[Vertex]) -> Option<usize> {
        let a = pv[0];
        let b = *pv.get(1).unwrap_or(&a);
        let c = *pv.get(2).unwrap_or(&b);
        let bb: (i64, i64, i64, i64) = match self.prim_type & 7 {
            0 => {
                let (x, y) = (a.x.round() as i64, a.y.round() as i64);
                (x, x, y, y)
            }
            1 | 2 => {
                if a.x == b.x && a.y == b.y {
                    return Some(0);
                }
                (
                    a.x.min(b.x).round() as i64,
                    a.x.max(b.x).round() as i64,
                    a.y.min(b.y).round() as i64,
                    a.y.max(b.y).round() as i64,
                )
            }
            6 => {
                if a.x == b.x || a.y == b.y {
                    return Some(0);
                }
                let xa = a.x.min(b.x).ceil().max(0.0) as i64;
                let xb = a.x.max(b.x).ceil().min(2048.0) as i64;
                let ya = a.y.min(b.y).ceil().max(0.0) as i64;
                let yb = a.y.max(b.y).ceil().min(2048.0) as i64;
                if xa >= xb || ya >= yb {
                    return Some(3);
                }
                (xa, xb - 1, ya, yb - 1)
            }
            3..=5 => {
                let edge = |p: &Vertex, q: &Vertex, x: f64, y: f64| (q.x - p.x) * (y - p.y) - (q.y - p.y) * (x - p.x);
                if edge(&a, &b, c.x, c.y) == 0.0 {
                    return Some(0);
                }
                let minx = a.x.min(b.x).min(c.x).ceil().max(0.0) as i64;
                let maxx = a.x.max(b.x).max(c.x).floor().min(2047.0) as i64;
                let miny = a.y.min(b.y).min(c.y).ceil().max(0.0) as i64;
                let maxy = a.y.max(b.y).max(c.y).floor().min(2047.0) as i64;
                if minx > maxx || miny > maxy {
                    return Some(3);
                }
                (minx, maxx, miny, maxy)
            }
            _ => return Some(2),
        };
        let sc = self.regs[0x40 + self.ctxt()];
        let (x1, x2) = (bits(sc, 0, 11) as i64, bits(sc, 16, 11) as i64);
        let (y1, y2) = (bits(sc, 32, 11) as i64, bits(sc, 48, 11) as i64);
        if bb.1 < x1 || bb.0 > x2 || bb.3 < y1 || bb.2 > y2 {
            Some(1)
        } else {
            None
        }
    }
}

impl Gs {
    pub fn new() -> Self {
        let draw_mode = *DRAW_MODE;
        if draw_mode == DrawMode::Capture && std::env::var_os("FFX_GS_VBL").is_none() {
            eprintln!("FFX_GS_DRAW=capture without FFX_GS_VBL: full draw");
        }
        let out_dir = std::env::var("FFX_GS_OUT").ok();
        let max_frames = std::env::var("FFX_GS_MAX")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(40);
        if let Some(d) = &out_dir {
            let _ = std::fs::create_dir_all(d);
        }
        let mut regs = [0u64; 256];
        // Reasonable reset values: PRMODECONT.AC=1, COLCLAMP=1, full-screen scissor.
        regs[0x1a] = 1;
        regs[0x46] = 1;
        regs[0x40] = (0x7ffu64 << 48) | (0x7ffu64 << 16);
        regs[0x41] = regs[0x40];
        regs[0x4c] = 10 << 16; // FRAME_1 : FBP 0, FBW 640
        Gs {
            exp_disp: None,
            pinned_exp_disp: None,
            regs,
            prim_type: 0,
            color: [255, 255, 255, 128],
            st: (0.0, 0.0),
            q: 1.0,
            uv: (0.0, 0.0),
            green: Vec::with_capacity(8),
            local: LocalMem::new(),
            clut: Box::new([0; 512]),
            cbp01: [0, 0],
            stat_clut_loads: [0; 2],
            cur_path: 0,
            evq: std::collections::VecDeque::with_capacity(32),
            evq_dumped: false,
            cur_tag: 0,
            path_states: [GifState::default(); 3],
            active_path: 3,
            loops_left: 0,
            gif_flg: 0,
            gif_nreg: 0,
            gif_regs: 0,
            gif_reg_pos: 0,
            fb: vec![0; FB_W * FB_H * 3],
            dirty: false,
            stat_prims: 0,
            stat_kicks: 0,
            stat_texels_missing: 0,
            stat_missing_by_psm: [0; 64],
            stat_tex_prims_by_psm: [0; 64],
            stat_by_prim: [0; 8],
            stat_tme: 0,
            prim_writes: [0; 8],
            prim_tag_writes: [0; 8],
            stat_pixels: 0,
            stat_rgba_total: 0,
            stat_rgba_zero: 0,
            stat_rgba_sum: [0; 4],
            stat_targets: Default::default(),
            main_frame: 10 << 16,
            frames_written: 0,
            out_dir,
            max_frames,
            dbg_left: std::env::var("FFX_GS_DEBUG").ok().and_then(|v| v.parse().ok()).unwrap_or(0),
            chains: 0,
            every: std::env::var("FFX_GS_EVERY").ok().and_then(|v| v.parse().ok()).unwrap_or(0),
            draw_mode,
            draw_on: draw_mode != DrawMode::Off,
            // Same default value as the capture in lib.rs (FFX_GS_VBL_EVERY, 20).
            cap_every: if std::env::var_os("FFX_GS_VBL").is_some() {
                std::env::var("FFX_GS_VBL_EVERY").ok().and_then(|v| v.parse().ok()).unwrap_or(20)
            } else {
                0
            },
            cap_k: std::env::var("FFX_GS_DRAW_K").ok().and_then(|v| v.parse().ok()).unwrap_or(1),
        }
    }

    /// True when rasterization is fully disabled (FFX_GS_DRAW=0).
    pub fn draw_off(&self) -> bool {
        self.draw_mode == DrawMode::Off
    }

    /// Called at each VBlank (lib.rs), after the increment of `vbl`. Sets whether the
    /// primitives of the next frame (feeds up to VBlank `vbl + 1`) are drawn.
    /// Capture: frame f is drawn if the next capture (multiple of
    /// FFX_GS_VBL_EVERY, starting from f) is less than K frames away.
    pub fn draw_vbl(&mut self, vbl: u64) {
        DIAG_VBL.store(vbl, Relaxed);
        let _ = PROFILE_T0.get_or_init(std::time::Instant::now);
        self.draw_on = match self.draw_mode {
            DrawMode::Normal => true,
            DrawMode::Off => false,
            DrawMode::Capture if self.cap_every == 0 => true,
            DrawMode::Capture => {
                let f = vbl + 1;
                (self.cap_every - f % self.cap_every) % self.cap_every < self.cap_k
            }
        };
        if *PROFILE_ON && vbl % 100 == 0 {
            profile_report(vbl);
        }
    }

    /// Number of GIF data still to consume for the current tag (0 = at a tag boundary).
    pub fn pending_loops(&self) -> u32 {
        self.loops_left
    }

    /// Reads a GS register (diagnostic).
    pub fn reg(&self, addr: u8) -> u64 {
        self.regs[addr as usize]
    }

    /// Loads an initial PRIM state (from a saved state).
    pub fn load_prim(&mut self, v: u64) {
        self.regs[0] = v;
        self.prim_type = (v & 7) as u8;
    }

    /// Loads the registers from a PCSX2 "freeze" state (GS.bin of a
    /// save, or state of a GSdump), `st` starting at the version field.
    /// Layout (version 9): PRIM@4, PRMODECONT, TEXCLUT, SCANMSK, TEXA, FOGCOL,
    /// DIMX, DTHE, COLCLAMP, PABE, BITBLTBUF, TRXDIR, TRXPOS, TRXREG, TRXREG,
    /// then 2 contexts of 12 registers at 124 and 220 (XYOFFSET, TEX0, TEX1, CLAMP,
    /// MIPTBP1, MIPTBP2, SCISSOR, ALPHA, TEST, FBA, FRAME, ZBUF), then RGBAQ@316.
    pub fn load_freeze(&mut self, st: &[u8]) {
        let r = |o: usize| u64::from_le_bytes(st[o..o + 8].try_into().unwrap());
        self.load_prim(r(4));
        for (i, a) in [0x1au8, 0x1c, 0x22, 0x3b, 0x3d, 0x44, 0x45, 0x46, 0x49, 0x50, 0x53, 0x51, 0x52].iter().enumerate() {
            if *WATCH_FRAME && (0x4c..=0x4f).contains(&(*a as usize)) && frame_suspect(r(12 + 8 * i)) && REGLOG.fetch_add(1, std::sync::atomic::Ordering::Relaxed) < 20 {
                eprintln!(
                    "GS-REGWATCH packed path=P{} idx=0x{:02x} val=0x{:016x} loops_left={} tag=0x{:016x} regpos={} flg={}",
                    self.cur_path, a, r(12 + 8 * i), self.loops_left, self.cur_tag, self.gif_reg_pos, self.gif_flg
                );
            }
            self.regs[*a as usize] = r(12 + 8 * i);
        }
        for c in 0..2usize {
            let base = 124 + 96 * c;
            let addrs = [0x18u8, 0x06, 0x14, 0x08, 0x34, 0x36, 0x40, 0x42, 0x47, 0x4a, 0x4c, 0x4e];
            for (i, a) in addrs.iter().enumerate() {
                self.regs[*a as usize + c] = r(base + 8 * i);
            }
        }
        let rgbaq = r(316);
        self.color = [rgbaq as u8, (rgbaq >> 8) as u8, (rgbaq >> 16) as u8, (rgbaq >> 24) as u8];
        self.main_frame = self.regs[0x4c];
    }

    /// Initializes the CLUT buffer from the current VRAM for both TEX0
    /// (saved state: the actual content of the buffer is not in the state).
    pub fn prime_clut(&mut self) {
        for c in 0..2 {
            let t = TexState::from_tex0(self.regs[0x06 + c]);
            if matches!(t.psm, 19 | 20 | 27 | 36 | 44) {
                self.local.clut_load(&t, &mut self.clut);
            }
        }
    }

    /// Feeds the parser with a run of quadwords (GIF data).
    pub fn feed(&mut self, qwords: &[u128], path: u8) {
        // The three backends ALWAYS receive the bytes of the packet again, even
        // when the `FFX_RNATIF` short-circuit avoids the register-by-register decoding
        // on the software GS side.
        crate::gs_record::on_feed(path, qwords);
        // Live rendering (ffx-play, FFX_PLAY_RENDER): copy of the packet, no-op otherwise.
        crate::frontend::live_feed(path, qwords);
        self.feed_without_hooks(qwords, path);
    }

    /// Parses the quadwords without warning the backends (already done by `feed`).
    fn feed_without_hooks(&mut self, qwords: &[u128], path: u8) {
        let t = pt();
        let pi = (path.clamp(1, 3) - 1) as usize;
        if pi != self.active_path {
            // Saves the state of the outgoing path, reloads that of the incoming path.
            if self.active_path < 3 {
                self.path_states[self.active_path] = GifState {
                    loops_left: self.loops_left,
                    flg: self.gif_flg,
                    nreg: self.gif_nreg,
                    regs: self.gif_regs,
                    reg_pos: self.gif_reg_pos,
                    tag: self.cur_tag,
                };
            }
            self.active_path = pi;
            let s = self.path_states[pi];
            self.loops_left = s.loops_left;
            self.gif_flg = s.flg;
            self.gif_nreg = s.nreg;
            self.gif_regs = s.regs;
            self.gif_reg_pos = s.reg_pos;
            self.cur_tag = s.tag;
        }
        self.cur_path = path;
        // The GPU hooks (live_feed / on_feed) have already received the bytes;
        // in light mode we only keep the synchronization of the GIF parser.
        if active_light_weight() && crate::oee_on() && !*PROFILE_ON {
            self.parse_light_weight_block(qwords, crate::vif::gs3_active());
        } else if light_weight_capture_active() {
            // perf3: the character capture forces the full path in active_light_weight;
            // the selective decoding keeps transfers + clut_control (read by the
            // capture) and skips vertex_kick (already received by the GPU via live_feed).
            self.parse_light_weight_capture_block(qwords);
        } else {
            let parse: fn(&mut Gs, u128) = if active_light_weight() { Gs::feed_qword_light_weight } else { Gs::feed_qword };
            for &q in qwords {
                parse(self, q);
            }
        }
        pacc(&P_FEED, t);
    }

    /// Walks a block of GIF quadwords in light mode.
    ///
    /// Role: keep the GIF parser aligned with the stream (tag boundaries,
    /// observable A+D registers). o_ee: block jump over IMAGE data. `gs3`
    /// (FFX_GS3): block jump over PACKED data whose register list
    /// does not contain A+D (0x0e), the case of the STQ/RGBAQ/XYZF2 triangle batches: none
    /// of these quadwords has an observable effect in light mode.
    /// Inputs: `qwords`, parser state; outputs: `loops_left`, `gif_reg_pos`,
    /// `regs` updated as by `feed_qword_light_weight` called quadword by quadword.
    /// Origin: loop of `feed_without_hooks` (gs.rs, light mode).
    pub(crate) fn parse_light_weight_block(&mut self, qwords: &[u128], gs3: bool) {
        let mut i = 0;
        while i < qwords.len() {
            if self.loops_left != 0 && self.gif_flg >= 2 {
                let n = (self.loops_left as usize).min(qwords.len() - i);
                self.loops_left -= n as u32;
                i += n;
                continue;
            }
            if gs3 && self.loops_left != 0 && self.gif_flg == 0 && !Self::list_contains_ad(self.gif_regs, self.gif_nreg) {
                // Remaining PACKED units of this tag: loops_left * nreg - reg_pos.
                let nreg = self.gif_nreg as usize;
                let remaining_value = self.loops_left as usize * nreg - self.gif_reg_pos as usize;
                let n = remaining_value.min(qwords.len() - i);
                let position = self.gif_reg_pos as usize + n;
                self.loops_left -= (position / nreg) as u32;
                self.gif_reg_pos = (position % nreg) as u32;
                i += n;
                continue;
            }
            self.feed_qword_light_weight(qwords[i]);
            i += 1;
        }
    }

    /// True if one of the first `nreg` registers of the list (4 bits each) is A+D (0x0e).
    #[inline]
    fn list_contains_ad(regs: u64, nreg: u32) -> bool {
        const NIBBLES_A: u64 = 0x1111_1111_1111_1111;
        const NIBBLES_BIT_TOP: u64 = 0x8888_8888_8888_8888;
        const NIBBLES_AD: u64 = 0xeeee_eeee_eeee_eeee;
        let mask_value = if nreg >= 16 { u64::MAX } else { (1u64 << (4 * nreg)) - 1 };
        // A nibble of `x` is zero exactly when the register is 0x0e (the "haszero" test).
        let x = regs ^ NIBBLES_AD;
        let zero = x.wrapping_sub(NIBBLES_A) & !x & NIBBLES_BIT_TOP;
        zero & mask_value != 0
    }

    /// Minimal decoding of a GIF quadword in light mode.
    ///
    /// Role: follow the tag boundaries and the number of data remaining
    /// (to stay aligned with the parser of the GPU rendering) and memorize only the
    /// A+D registers with an observable effect, without forming vertices, without writing
    /// into the CPU VRAM nor loading any CLUT.
    /// Inputs: `q` GIF stream quadword, `self` parser state.
    /// Outputs: `loops_left`, `gif_flg`, `gif_nreg`, `gif_regs`, `gif_reg_pos`,
    /// `cur_tag` and the observable registers updated.
    /// Origin: duplicate of the full path `feed_qword` (gs.rs:1036+), removable
    /// because `frontend::live_feed` (gs.rs:1003) has already sent the packet to the GPU.
    fn feed_qword_light_weight(&mut self, q: u128) {
        if self.loops_left == 0 {
            // GIF tag: same fields as `feed_qword` (NLOOP/EOP/PRE/PRIM/FLG/NREG).
            let lo = q as u64;
            let hi = (q >> 64) as u64;
            let nloop = (lo & 0x7fff) as u32;
            self.gif_flg = ((lo >> 58) & 3) as u8;
            let nreg = ((lo >> 60) & 0xf) as u32;
            self.gif_nreg = if nreg == 0 { 16 } else { nreg };
            self.gif_regs = hi;
            self.gif_reg_pos = 0;
            self.loops_left = nloop;
            self.cur_tag = lo;
            light_weight_count(&LIGHT_WEIGHT_TAGS);
            return;
        }
        match self.gif_flg {
            // PACKED: one datum per register; only A+D (0x0e) can address
            // one of the observable registers (PACKED registers are 0x0..0xf).
            0 => {
                let reg = ((self.gif_regs >> (4 * self.gif_reg_pos)) & 0xf) as u8;
                if reg == 0x0e {
                    light_weight_count(&LIGHT_WEIGHT_AD);
                    let addr = ((q >> 64) & 0xff) as u8;
                    if light_weight_reg_observable(addr) {
                        self.regs[addr as usize] = q as u64;
                        light_weight_count(&LIGHT_WEIGHT_OBS);
                    }
                }
                light_weight_count(&LIGHT_WEIGHT_PACKED);
                self.advance_loop();
            }
            // REGLIST: two 64-bit data; A+D and NOP write nothing
            // (as gs.rs:1084), the other registers have no reader here.
            1 => {
                for _ in 0..2 {
                    if self.loops_left == 0 {
                        break;
                    }
                    self.advance_loop();
                }
                light_weight_count(&LIGHT_WEIGHT_REGLIST);
            }
            // IMAGE: the bytes are already in the VRAM of the GPU rendering via
            // `frontend::live_feed` / `gs_compute::on_feed`; we skip the write of the
            // CPU mirror (`local.trx_push`, about 10 % of the GS thread).
            _ => {
                light_weight_count(&LIGHT_WEIGHT_IMAGE_QW);
                self.loops_left -= 1;
            }
        }
    }

    /// True if the PACKED register list contains a register that the
    /// character capture must see go by: direct TEX0/CLAMP (0x06..0x09, via
    /// `gs_write`) or A+D (0x0e, can address TEX0/TEX2/TRX/TEXA).
    /// Role: decide the block jump of a PACKED tag in light+capture mode.
    /// Inputs: `regs` = GIF list (4 bits per register), `nreg`.
    /// Origin: `list_contains_ad` (gs3 jump) extended to the direct registers.
    #[inline]
    fn essential_contains_list(regs: u64, nreg: u32) -> bool {
        (0..nreg.min(16)).any(|i| matches!((regs >> (4 * i)) & 0xf, 0x06..=0x09 | 0x0e))
    }

    /// Walks a block of GIF quadwords in light+capture mode (perf3).
    ///
    /// Role: same alignment as `parse_light_weight_block`, skipping as blocks the
    /// PACKED tags without an essential register (pure ST/RGBAQ/XYZ batches) and the
    /// IMAGE data when no transfer is armed; everything else goes through
    /// `feed_qword_light_weight_capture` quadword by quadword.
    /// Inputs: `qwords`, parser state. Outputs: aligned parser, CPU VRAM
    /// and essential registers identical to the full path (test
    /// `light_weight_capture_equal_complete_on_capture`).
    /// Origin: `parse_light_weight_block` (gs.rs) + full `feed_qword` semantics
    /// for the registers and transfers read by `capture_tex0_character`.
    pub(crate) fn parse_light_weight_capture_block(&mut self, qwords: &[u128]) {
        self.parse_light_weight_capture_block_with(qwords, trx_active_selective());
    }

    /// Core of `parse_light_weight_capture_block`, selective TRX forced or not (tests,
    /// perf3 bench). See the caller's doc; `selective_trx` = push only the transfers
    /// relevant to the capture ([`trx_pertinent_from`]).
    pub(crate) fn parse_light_weight_capture_block_with(&mut self, qwords: &[u128], selective_trx: bool) {
        let mut i = 0;
        while i < qwords.len() {
            if self.loops_left != 0 && self.gif_flg == 0 && !Self::essential_contains_list(self.gif_regs, self.gif_nreg) {
                // Pure PACKED tag (ST/RGBAQ/XYZ...): no quadword has an
                // observable effect for the capture; jump as in the gs3 light block.
                let nreg = self.gif_nreg as usize;
                let remaining_value = self.loops_left as usize * nreg - self.gif_reg_pos as usize;
                let n = remaining_value.min(qwords.len() - i);
                let position = self.gif_reg_pos as usize + n;
                self.loops_left -= (position / nreg) as u32;
                self.gif_reg_pos = (position % nreg) as u32;
                i += n;
                continue;
            }
            if self.loops_left != 0 && self.gif_flg >= 2 {
                // IMAGE data: without an armed or relevant transfer, the
                // bytes have no local effect; armed and relevant, they are
                // pushed in chunks of 256 quadwords (4 KB copied into a buffer)
                // rather than one trx_push call per quadword — measured 2x in the
                // bench_perf3 bench (16 KB at once against qw by qw).
                let pertinent = self.local.trx.armed
                    && (!selective_trx
                        || trx_pertinent_from(self.local.trx.dpsm, self.local.trx.rrw, self.local.trx.rrh));
                let n = (self.loops_left as usize).min(qwords.len() - i);
                if !pertinent {
                    self.loops_left -= n as u32;
                    i += n;
                    continue;
                }
                light_weight_count(&LIGHT_WEIGHT_IMAGE_QW);
                let t = pt();
                let mut buffer_value = [0u8; 4096];
                let mut done_value = 0;
                while done_value < n {
                    let c = (n - done_value).min(256);
                    for (k, q) in qwords[i + done_value..i + done_value + c].iter().enumerate() {
                        buffer_value[k * 16..k * 16 + 16].copy_from_slice(&q.to_le_bytes());
                    }
                    self.local.trx_push(&buffer_value[..c * 16]);
                    done_value += c;
                }
                pacc(&P_TRX, t);
                self.loops_left -= n as u32;
                i += n;
                continue;
            }
            self.feed_qword_light_weight_capture(qwords[i]);
            i += 1;
        }
    }

    /// Minimal decoding of a GIF quadword in light+capture mode (perf3).
    ///
    /// Role: exactly keep the effects of the full path that the character
    /// capture reads — `trx_push` of the IMAGE data, TEX0/TEX2 writes
    /// (`clut_control` → `capture_tex0_character`), arming of the transfers, and
    /// A+D registers other than vertices — and skip the building of primitives
    /// (`vertex_kick` of the XYZ forms), already sent to the GPU by `live_feed`.
    /// Inputs: `q` GIF stream quadword, `self` parser state.
    /// Outputs: parser aligned as `feed_qword_light_weight`; `local.vm`,
    /// `clut` and registers written identical to the full path for the
    /// non-vertex registers.
    /// Origin: `feed_qword_light_weight` (alignment) + useful arms of
    /// `feed_qword`/`packed_unit`/`gs_write` (gs.rs:1290,1369,1440).
    fn feed_qword_light_weight_capture(&mut self, q: u128) {
        if self.loops_left == 0 {
            // GIF tag: same fields as light mode (NLOOP/EOP/PRE/PRIM/FLG/NREG).
            // PRE does not write PRIM here: this register has a reader only via
            // vertex_kick, skipped in this mode (as in light mode).
            let lo = q as u64;
            let hi = (q >> 64) as u64;
            let nloop = (lo & 0x7fff) as u32;
            self.gif_flg = ((lo >> 58) & 3) as u8;
            let nreg = ((lo >> 60) & 0xf) as u32;
            self.gif_nreg = if nreg == 0 { 16 } else { nreg };
            self.gif_regs = hi;
            self.gif_reg_pos = 0;
            self.loops_left = nloop;
            self.cur_tag = lo;
            light_weight_count(&LIGHT_WEIGHT_TAGS);
            return;
        }
        match self.gif_flg {
            // PACKED: only the direct TEX/CLAMP, PRIM and A+D registers have a
            // kept effect; ST/UV/RGBAQ/XYZ form no vertex.
            0 => {
                let reg = ((self.gif_regs >> (4 * self.gif_reg_pos)) & 0xf) as u8;
                match reg {
                    0x00 => self.write_prim(q as u64 & 0x7ff),
                    0x06..=0x09 => self.gs_write(reg, q as u64),
                    0x0e => {
                        let addr = ((q >> 64) & 0xff) as u8;
                        // A+D vertex (XYZ...): gs_write would call vertex_kick,
                        // which has no reader here; the other addresses keep the
                        // full behavior (TEXA 0x3b read by the capture,
                        // TRX 0x50..0x53 arming the transfers, FRAME...).
                        if !matches!(addr, 0x04 | 0x05 | 0x0c | 0x0d) {
                            self.gs_write(addr, q as u64);
                        }
                        light_weight_count(&LIGHT_WEIGHT_AD);
                    }
                    _ => {}
                }
                light_weight_count(&LIGHT_WEIGHT_PACKED);
                self.advance_loop();
            }
            // REGLIST: as in the full path, except the XYZ forms
            // that would trigger vertex_kick via gs_write.
            1 => {
                for half in [q as u64, (q >> 64) as u64] {
                    if self.loops_left == 0 {
                        break;
                    }
                    let reg = ((self.gif_regs >> (4 * self.gif_reg_pos)) & 0xf) as u8;
                    if reg < 0x0e && !matches!(reg, 0x04 | 0x05 | 0x0c | 0x0d) {
                        self.gs_write(reg, half);
                    }
                    self.advance_loop();
                }
                light_weight_count(&LIGHT_WEIGHT_REGLIST);
            }
            // IMAGE: the armed transfer writes the CPU VRAM read by the capture
            // (and by clut_load); otherwise the bytes have no local effect.
            // In TRX selective mode (perf3), only the relevant transfers push.
            _ => {
                light_weight_count(&LIGHT_WEIGHT_IMAGE_QW);
                let pertinent = self.local.trx.armed
                    && (!trx_active_selective()
                        || trx_pertinent_from(self.local.trx.dpsm, self.local.trx.rrw, self.local.trx.rrh));
                if pertinent {
                    let t = pt();
                    self.local.trx_push(&q.to_le_bytes());
                    pacc(&P_TRX, t);
                }
                self.loops_left -= 1;
            }
        }
    }

    fn feed_qword(&mut self, q: u128) {
        if self.loops_left == 0 {
            // GIF tag: lo = NLOOP(0-14) EOP(15) PRE(46) PRIM(47-57) FLG(58-59) NREG(60-63),
            // hi = register list.
            let lo = q as u64;
            let hi = (q >> 64) as u64;
            let nloop = (lo & 0x7fff) as u32;
            self.gif_flg = ((lo >> 58) & 3) as u8;
            let nreg = ((lo >> 60) & 0xf) as u32;
            self.gif_nreg = if nreg == 0 { 16 } else { nreg };
            self.gif_regs = hi;
            self.gif_reg_pos = 0;
            self.loops_left = nloop;
            self.cur_tag = lo;
            let pre = (lo >> 46) & 1 != 0;
            self.funnel_tag(lo, hi, nloop, pre);
            if self.dbg_left > 0 {
                self.dbg_left -= 1;
                eprintln!("GIF-TAG nloop={nloop} flg={} nreg={} pre={pre} prim=0x{:x} regs=0x{hi:016x}", self.gif_flg, self.gif_nreg, bits(lo, 47, 11));
            }
            // PRE: the PRIM field of the tag is written into PRIM (PACKED mode only, as in PCSX2).
            if pre && self.gif_flg == 0 && !ablate("nopre") {
                let p = bits(lo, 47, 11);
                self.prim_tag_writes[(p & 7) as usize] += 1;
                self.write_prim(p);
            }
            return;
        }
        match self.gif_flg {
            // PACKED: one quadword per register of the list.
            0 => {
                let reg = ((self.gif_regs >> (4 * self.gif_reg_pos)) & 0xf) as u8;
                self.packed_unit(reg, q);
                self.advance_loop();
            }
            // REGLIST: two 64-bit data per quadword.
            1 => {
                for half in [q as u64, (q >> 64) as u64] {
                    if self.loops_left == 0 {
                        break;
                    }
                    let reg = ((self.gif_regs >> (4 * self.gif_reg_pos)) & 0xf) as u8;
                    count_reg(self.active_path, reg as usize);
                    // 0xE (A+D) and 0xF (NOP) write nothing in REGLIST.
                    if reg < 0x0e {
                        self.gs_write(reg, half);
                    }
                    self.advance_loop();
                }
            }
            // IMAGE: host-to-local data (texture).
            _ => {
                let t = pt();
                self.local.trx_push(&q.to_le_bytes());
                pacc(&P_TRX, t);
                self.loops_left -= 1;
            }
        }
    }

    fn advance_loop(&mut self) {
        self.gif_reg_pos += 1;
        if self.gif_reg_pos >= self.gif_nreg {
            self.gif_reg_pos = 0;
            self.loops_left -= 1;
        }
    }

    fn packed_unit(&mut self, reg: u8, q: u128) {
        if fa() {
            if reg == 0x0e {
                inc(&F_AD[self.active_path.min(2)]);
                count_reg(self.active_path, ((q >> 64) & 0xff) as usize);
            } else {
                count_reg(self.active_path, reg as usize);
            }
        }
        let w = [q as u32, (q >> 32) as u32, (q >> 64) as u32, (q >> 96) as u32];
        match reg {
            0x00 => self.write_prim(q as u64 & 0x7ff),
            // TEX0_1/2, CLAMP_1/2: low 64-bit data.
            0x06..=0x09 => self.gs_write(reg, q as u64),
            0x01 => self.color = [w[0] as u8, w[1] as u8, w[2] as u8, w[3] as u8],
            0x02 => {
                // ST : S, T, Q (floats).
                self.st = (f32::from_bits(w[0]), f32::from_bits(w[1]));
                self.q = f32::from_bits(w[2]);
            }
            0x03 => {
                // UV: 14 integer bits, 4 fractional bits (texels = value/16).
                self.uv = ((w[0] & 0x3fff) as f32 / 16.0, (w[1] & 0x3fff) as f32 / 16.0);
            }
            0x04 | 0x05 | 0x0c | 0x0d => {
                // XYZF2/XYZ2/XYZF3/XYZ3: X, Y 16 bits (12.4); Z 24 bits (bits 4-27 of w2,
                // F forms) or 32 bits; ADC at bit 111 (bit 15 of w3), 2 forms only.
                if self.dbg_left > 0 {
                    self.dbg_left -= 1;
                    eprintln!("GS-PACKED-XYZ reg=0x{reg:02x} w={:08x} {:08x} {:08x} {:08x}", w[0], w[1], w[2], w[3]);
                }
                let x = (w[0] & 0xffff) as i32;
                let y = (w[1] & 0xffff) as i32;
                let z = if reg == 0x04 || reg == 0x0c { (w[2] >> 4) & 0xff_ffff } else { w[2] };
                let kick = match reg {
                    0x04 | 0x05 => (w[3] >> 15) & 1 == 0,
                    _ => false,
                };
                if fa() {
                    let p = self.active_path.min(2);
                    if reg == 0x0c || reg == 0x0d {
                        inc(&F_FORM3[p]);
                    } else if !kick {
                        inc(&F_ADC[p]);
                    }
                    CUR_FORM.store(reg, Relaxed);
                }
                self.vertex_kick(x, y, z, kick);
            }
            0x0e => {
                // A+D: 64-bit data at the bottom, register address in bits 64-71.
                let data = q as u64;
                let addr = ((q >> 64) & 0xff) as u8;
                // Experiment: a fully zero A+D is a fill (NOP) and not a PRIM=0.
                if *NULL_AD_NOP && data == 0 && addr == 0 {
                    return;
                }
                self.gs_write(addr, data);
            }
            _ => {}
        }
    }

    fn write_prim(&mut self, data: u64) {
        self.regs[0] = data;
        self.prim_type = (data & 7) as u8;
        self.prim_writes[self.prim_type as usize] += 1;
        self.green.clear();
    }

    /// Write of a GS register via A+D (or REGLIST).
    fn gs_write(&mut self, addr: u8, data: u64) {
        crate::gs_record::on_reg(addr, data);
        if self.dbg_left > 0 && matches!(addr, 0x00 | 0x01 | 0x05 | 0x18 | 0x4c | 0x50 | 0x51 | 0x52 | 0x53) {
            self.dbg_left -= 1;
            eprintln!("GS-REG addr=0x{addr:02x} data=0x{data:016x}");
        }
        match addr {
            0x00 => {
                self.write_prim(data);
                return;
            }
            0x01 => {
                // RGBAQ : RGBA 8 bits, Q float bits 32-63.
                self.color = [data as u8, (data >> 8) as u8, (data >> 16) as u8, (data >> 24) as u8];
                self.q = f32::from_bits((data >> 32) as u32);
            }
            0x02 => self.st = (f32::from_bits(data as u32), f32::from_bits((data >> 32) as u32)),
            0x03 => {
                // UV (A+D) : U bits 0-13, V bits 16-29, 4 bits fractionnaires.
                self.uv = ((data & 0x3fff) as f32 / 16.0, ((data >> 16) & 0x3fff) as f32 / 16.0);
            }
            0x04 | 0x05 | 0x0c | 0x0d => {
                // XYZF2/XYZ2/XYZF3/XYZ3: X 0-15, Y 16-31, Z 32-63 (32-55 for the F forms).
                let x = (data & 0xffff) as i32;
                let y = ((data >> 16) & 0xffff) as i32;
                let z = if addr == 0x04 || addr == 0x0c { bits(data, 32, 24) as u32 } else { (data >> 32) as u32 };
                if fa() {
                    if addr == 0x0c || addr == 0x0d {
                        inc(&F_FORM3[self.active_path.min(2)]);
                    }
                    CUR_FORM.store(addr, Relaxed);
                }
                self.vertex_kick(x, y, z, addr == 0x04 || addr == 0x05);
            }
            0x06 | 0x07 => self.clut_control(data),
            // TEX2_1/2: only replaces the PSM and the CLUT fields of TEX0.
            0x16 | 0x17 => {
                let t = (addr - 0x16 + 0x06) as usize;
                let mask: u64 = (0x3f << 20) | (!0u64 << 37);
                self.regs[t] = (self.regs[t] & !mask) | (data & mask);
                self.clut_control(self.regs[t]);
            }
            // BITBLTBUF: DBP 32-45, DBW 48-53, DPSM 56-61 (host-to-local transfer).
            0x50 => {
                self.local.trx.dbp = ((data >> 32) & 0x3fff) as u32;
                self.local.trx.dbw = ((data >> 48) & 0x3f) as u32;
                self.local.trx.dpsm = ((data >> 56) & 0x3f) as u8;
            }
            // TRXPOS : DSAX 32-42, DSAY 48-58.
            0x51 => {
                self.local.trx.dsax = ((data >> 32) & 0x7ff) as usize;
                self.local.trx.dsay = ((data >> 48) & 0x7ff) as usize;
            }
            // TRXREG : RRW 0-11, RRH 32-43.
            0x52 => {
                self.local.trx.rrw = (data & 0xfff) as usize;
                self.local.trx.rrh = ((data >> 32) & 0xfff) as usize;
            }
            // TRXDIR : XDIR 0 = host -> local, 2 = local -> local.
            0x53 => {
                TRX_CMD[(data & 3) as usize].fetch_add(1, Relaxed);
                match data & 3 {
                    // The arming still runs: BITBLTBUF/TRXPOS/TRXREG/TRXDIR
                    // are part of the state of the registers kept.
                    0 => self.local.trx_start(),
                    2 => {
                        self.local_to_local();
                    }
                    // 1 = LOCAL->HOST: never implemented (no data is returned to the CPU).
                    _ => {}
                }
            }
            _ => {}
        }
        self.evq.push_back((self.cur_path, 0x100 | addr as u64, data));
        if self.evq.len() > 32 {
            self.evq.pop_front();
        }
        if frame_suspect(data) && (0x4c..=0x4f).contains(&(addr as usize)) && !self.evq_dumped {
            self.evq_dumped = true;
            eprintln!("GS-EVHIST --- last 32 GIF events before the corruption ---");
            let h: Vec<String> = self
                .evq
                .iter()
                .map(|(p, k, v)| format!("P{p} reg=0x{:02x} val=0x{v:012x}", k & 0xff))
                .collect();
            for (i, l) in h.iter().enumerate() {
                eprintln!("GS-EVHIST [{i:02}] {l}");
            }
        }
        if *WATCH_FRAME && (0x4c..=0x4f).contains(&(addr as usize)) && frame_suspect(data) && REGLOG.fetch_add(1, std::sync::atomic::Ordering::Relaxed) < 20 {
            eprintln!(
                "GS-REGWATCH ad path=P{} idx=0x{addr:02x} val=0x{data:016x} loops_left={} tag=0x{:016x} regpos={} flg={}",
                self.cur_path, self.loops_left, self.cur_tag, self.gif_reg_pos, self.gif_flg
            );
        }
        self.regs[addr as usize] = data;
    }

    /// CLUT load control (CLD, bits 61-63 of TEX0) on the TEX0/TEX2 write.
    fn clut_control(&mut self, tex0: u64) {
        let t = TexState::from_tex0(tex0);
        if !matches!(t.psm, 19 | 20 | 27 | 36 | 44) {
            return;
        }
        let cld = bits(tex0, 61, 3);
        let load = match cld {
            1 => true,
            2 => {
                self.cbp01[0] = t.cbp;
                true
            }
            3 => {
                self.cbp01[1] = t.cbp;
                true
            }
            4 => {
                let l = self.cbp01[0] != t.cbp;
                self.cbp01[0] = t.cbp;
                l
            }
            5 => {
                let l = self.cbp01[1] != t.cbp;
                self.cbp01[1] = t.cbp;
                l
            }
            _ => false,
        };
        if load {
            self.local.clut_load(&t, &mut self.clut);
            if diag_take() {
                let n = if matches!(t.psm, 19 | 27) { 256 } else { 16 };
                let base = if matches!(t.psm, 19 | 27) && t.cpsm == 0 { 0 } else { t.csa as usize * 16 };
                let mut sum = 0u64;
                let mut nz = 0u64;
                for i in 0..n {
                    let c = self.clut[(base + i) & 511];
                    sum = sum.wrapping_add(c as u64);
                    nz += (c != 0) as u64;
                }
                eprintln!(
                    "TEXDIAG-CLUT vbl={} psm=0x{:02x} cpsm=0x{:02x} csm={} csa={} cbp=0x{:x} cld={} nz={}/{} sum=0x{:x} e0=0x{:08x} e1=0x{:08x} e2=0x{:08x} e3=0x{:08x}",
                    DIAG_VBL.load(Relaxed), t.psm, t.cpsm, t.csm, t.csa, t.cbp, cld, nz, n, sum,
                    self.clut[base & 511],
                    self.clut[(base + 1) & 511],
                    self.clut[(base + 2) & 511],
                    self.clut[(base + 3) & 511]
                );
            }
        }
        self.stat_clut_loads[if load { 0 } else { 1 }] += 1;
        // char5: capture for the character native rendering, at the moment the
        // GS consumes the texture (the VRAM slot is reused afterwards).
        if crate::gs_mem::capture_active_character() {
            self.capture_tex0_character(&t, load);
        }
    }

    /// Role: capture the image + palette of an indexed texture consumed by
    /// a TEX0 write (see `gs_mem::capture_note`).
    /// Inputs: decoded TEX0, palette freshly loaded or not.
    /// Steps: (1) fingerprint of the image pages; (2) linearization only
    /// if the image has changed since the last generation of this key;
    /// (3) logical palette from the internal CLUT buffer if loaded.
    /// Origin: measured on the GS dump of the camp (uploads per object just
    /// before its batches, shared slots); the native EE hook reads the capture of
    /// the previous frame rather than the stale VRAM.
    fn capture_tex0_character(&self, t: &TexState, palette_loaded: bool) {
        use crate::gs_mem::{capture_note, CaptureKey, KeyPaletteCapture};
        let (pw, ph): (usize, usize) = match t.psm {
            19 | 27 => (128, 64),
            20 | 36 | 44 => (128, 128),
            _ => return,
        };
        let (w, h) = ((1usize << t.tw.min(10)), (1usize << t.th.min(10)));
        let key_value = CaptureKey { tbp: t.tbp, tbw: t.tbw, psm: t.psm, tw: t.tw, th: t.th };
        let bwpg = ((t.tbw as usize) >> 1).max(1);
        let pages_count = bwpg * h.div_ceil(ph);
        let _ = pw;
        let fingerprint = crate::gs_mem::fingerprint_pages_cache(&self.local.vm, t.tbp, pages_count);
        if crate::gs_mem::tex0_log_active() {
            let clut_oct: Vec<u8> = self.clut[..512].iter().flat_map(|c| c.to_le_bytes()).collect();
            eprintln!("TEX0LOG tex0 seq={} tbp={} tbw={} psm={} cbp={} cpsm={} csa={} palette={} emp={:016x} clut={:016x}",
                crate::gs_mem::tex0_log_seq(), t.tbp, t.tbw, t.psm, t.cbp, t.cpsm, t.csa, palette_loaded,
                fingerprint, crate::gs_mem::tex0_log_hash(&clut_oct));
        }
        // perf3: generation already kept (even non-latest, alternating
        // A,B,A,B) -> no linearization; capture_note finds the
        // generation by its fingerprint and stores the possible palette there.
        let fingerprint_already_view = crate::gs_mem::capture_fingerprint_view(key_value, fingerprint);
        let stream_value = if !fingerprint_already_view {
            // Linear stream of indices (same packing as
            // `Vram::bytes_linear` on the ffx-assets side); exact cache perf18.
            Some(crate::gs_mem::stream_linear_cache(&self.local, t.psm, t.tbp, t.tbw, w, h))
        } else {
            None
        };
        // FFX_DL_TEX0_CLUTBUF=1 (default 0): CLD=0 (palette_loaded=false): the GS keeps the CLUT buffer of the
        // last load (gs.rs clut_control); the palette of the draw IS this buffer, stored under the CBP of the TEX0.
        let (palette_key, palette) = if palette_loaded || crate::gs_mem::clutbuf_active() {
            let eight_value = matches!(t.psm, 19 | 27);
            let n = if eight_value { 256 } else { 16 };
            let base = if eight_value && t.cpsm == 0 { 0 } else { t.csa as usize * 16 };
            let texa = self.regs[0x3b];
            let palette: Vec<[u8; 4]> = (0..n)
                .map(|i| {
                    let c = self.clut[(base + i) & 511];
                    match t.cpsm {
                        0 | 1 => [c as u8, (c >> 8) as u8, (c >> 16) as u8, (c >> 24) as u8],
                        _ => c16_to_rgba(c, texa),
                    }
                })
                .collect();
            (
                Some(KeyPaletteCapture { cbp: t.cbp, cpsm: t.cpsm, csm: t.csm, csa: t.csa }),
                Some(std::sync::Arc::new(palette)),
            )
        } else {
            (None, None)
        };
        // Perf10 (`FFX_PERF10_FAST_FINGERPRINT=1` only): if the
        // fingerprint is already seen and no palette has to be stored,
        // `capture_note` is a strict no-op (generation present under the
        // key, stream `None`, insertion conditioned on a palette): we
        // skip its lock and its HashMap lookup. Default 0: historical call
        // unchanged.
        if fingerprint_already_view && palette_key.is_none() && crate::gs_mem::fast_fingerprint_active() {
            // Nothing to note: see above.
        } else {
            capture_note(key_value, fingerprint, stream_value, palette_key, palette);
        }
    }

    /// Local -> local copy (TRXDIR XDIR=2): rectangle SBP/SSAX/SSAY -> DBP/DSAX/DSAY.
    fn local_to_local(&mut self) {
        let b = self.regs[0x50];
        let p = self.regs[0x51];
        let r = self.regs[0x52];
        let (sbp, sbw, spsm) = (bits(b, 0, 14) as u32, bits(b, 16, 6) as u32, bits(b, 24, 6) as u8);
        let (dbp, dbw, dpsm) = (bits(b, 32, 14) as u32, bits(b, 48, 6) as u32, bits(b, 56, 6) as u8);
        let (sx, sy, dx, dy) = (bits(p, 0, 11) as usize, bits(p, 16, 11) as usize, bits(p, 32, 11) as usize, bits(p, 48, 11) as usize);
        let (w, h) = (bits(r, 0, 12) as usize, bits(r, 32, 12) as usize);
        for y in 0..h {
            for x in 0..w {
                let (Some(se), Some(de)) = (
                    elem_index(spsm, sbp, sbw, sx + x, sy + y),
                    elem_index(dpsm, dbp, dbw, dx + x, dy + y),
                ) else {
                    return;
                };
                let v = self.local.read_elem(spsm, se);
                self.local.write_elem(dpsm, de, v);
            }
        }
    }

    /// Active context (CTXT bit of PRIM or of PRMODE).
    fn ctxt(&self) -> usize {
        ((self.attr() >> 9) & 1) as usize
    }

    /// Primitive attributes (PRIM if PRMODECONT.AC=1, otherwise PRMODE).
    fn attr(&self) -> u64 {
        if self.regs[0x1a] & 1 != 0 {
            self.regs[0]
        } else {
            (self.regs[0x1b] & !7) | (self.regs[0] & 7)
        }
    }

    /// Adds a vertex; if `draw`, triggers the drawing according to the primitive type.
    fn vertex_kick(&mut self, x12_4: i32, y12_4: i32, z: u32, draw: bool) {
        let c = self.ctxt();
        let off = self.regs[0x18 + c];
        let ofx = bits(off, 0, 16) as i32;
        let ofy = bits(off, 32, 16) as i32;
        let v = Vertex {
            x: (x12_4 - ofx) as f64 / 16.0,
            y: (y12_4 - ofy) as f64 / 16.0,
            z: z as f64,
            r: self.color[0] as f32,
            g: self.color[1] as f32,
            b: self.color[2] as f32,
            a: self.color[3] as f32,
            s: self.st.0,
            t: self.st.1,
            q: self.q,
            u: self.uv.0,
            v: self.uv.1,
        };
        self.funnel_vertex(&v, draw, x12_4, y12_4, z, CUR_FORM.load(Relaxed));
        self.green.push(v);
        let n = self.green.len();
        let need = match self.prim_type {
            0 => 1,
            1 | 2 | 6 => 2,
            3 | 4 | 5 => 3,
            _ => 1,
        };
        if !draw && ablate("oldadc") {
            return;
        }
        if self.dbg_left > 0 && draw {
            self.dbg_left -= 1;
            let v = self.green[n - 1];
            eprintln!("GS-KICK prim={} n={n} x={:.1} y={:.1} rgb=({:.0},{:.0},{:.0})", self.prim_type, v.x, v.y, v.r, v.g, v.b);
        }
        if n < need {
            return;
        }
        // GS vertex queue (PCSX2 VertexKick): the primitive is formed as soon
        // as the queue is full, whether the vertex is a kick or not; ADC (or
        // XYZ3) only suppresses the drawing. Queue update according to the type.
        if draw {
            self.stat_kicks += 1;
        }
        // Vertex queue without allocation: at most 3 vertices (np = 0: no primitive).
        let mut vs = [Vertex::default(); 3];
        for (d, s) in vs.iter_mut().zip(self.green.iter()) {
            *d = *s;
        }
        // (number of vertices of the primitive, vertices kept for later, number kept)
        let (np, keep, kn): (usize, [Vertex; 3], usize) = match self.prim_type {
            0 => (1, vs, 0),
            1 | 6 => (2, vs, 0),
            2 => (2, [vs[1], vs[1], vs[1]], 1),
            3 => (3, vs, 0),
            4 => (3, [vs[1], vs[2], vs[2]], 2),
            5 => (3, [vs[0], vs[2], vs[2]], 2),
            _ => (0, vs, 0),
        };
        let formed = np > 0;
        self.funnel_prim(if formed { Some(&vs[..np]) } else { None }, draw);
        self.green.clear();
        self.green.extend_from_slice(&keep[..kn]);
        let drew = match (draw, formed) {
            (true, true) => {
                // Primitive decoded and counted in all cases; the pixels are
                // rasterized only if the draw gate is open (FFX_GS_DRAW).
                if self.draw_on && !replay_skip(self.attr(), self.regs[0x06 + self.ctxt()]) {
                    if replay_clut_drawing() && self.attr() & (1 << 4) != 0 {
                        // Diagnostic: palette read at the moment of the drawing (as PCSX2 HW does).
                        let t0 = TexState::from_tex0(self.regs[0x06 + self.ctxt()]);
                        if matches!(t0.psm, 19 | 20 | 27 | 36 | 44) {
                            self.local.clut_load(&t0, &mut self.clut);
                        }
                    }
                    let t = pt();
                    let k = match self.prim_type {
                        0 => {
                            self.draw_point(vs[0]);
                            0
                        }
                        1 | 2 => {
                            self.draw_line(vs[0], vs[1]);
                            1
                        }
                        6 => {
                            self.fill_rect(vs[0], vs[1]);
                            2
                        }
                        _ => {
                            self.fill_sorting([vs[0], vs[1], vs[2]]);
                            3
                        }
                    };
                    if t.is_some() {
                        P_DRAW_N[k].fetch_add(1, Relaxed);
                    }
                    pacc(&P_DRAW[k], t);
                }
                true
            }
            _ => false,
        };
        if drew {
            self.stat_prims += 1;
            crate::gs_record::on_draw(self);
            // `FFX_GS_PRIMSTATS=1`: PER-PRIMITIVE diagnostic statistics
            // (average RGBA, distribution by target and by texture PSM). They
            // only serve the reports (`GSREPLAY`, detailed `VBL` line) and
            // cost a lot: one `BTreeMap` entry per primitive, i.e. 23 000
            // insertions per image in the heavy 3D scene. Disabled by default.
            let primstats = prim_stats_on();
            // RGBAQ : R bits 0-7, G 8-15, B 16-23, A 24-31.
            let q = self.regs[0x01];
            let frame = self.regs[0x4c + self.ctxt()];
            if primstats {
                let c = [
                    (q & 0xff) as u64,
                    ((q >> 8) & 0xff) as u64,
                    ((q >> 16) & 0xff) as u64,
                    ((q >> 24) & 0xff) as u64,
                ];
                self.stat_rgba_total += 1;
                if c[0] | c[1] | c[2] == 0 {
                    self.stat_rgba_zero += 1;
                }
                for k in 0..4 {
                    self.stat_rgba_sum[k] += c[k];
                }
                self.stat_by_prim[(self.prim_type & 7) as usize] += 1;
                *self.stat_targets.entry((bits(frame, 0, 9) as u32, bits(frame, 24, 6) as u8)).or_default() += 1;
            }
            if bits(frame, 16, 6) >= 8 {
                self.main_frame = frame;
            }
            if primstats && (self.attr() & (1 << 4)) != 0 {
                self.stat_tme += 1;
                let psm = bits(self.regs[0x06 + self.ctxt()], 20, 6) as usize;
                self.stat_tex_prims_by_psm[psm] += 1;
            }
        }
    }

    /// Texel (u, v) via the internal CLUT buffer; same result as
    /// `LocalMem::texel_buf` (indexed formats) and `LocalMem::texel` (direct formats),
    /// with the addressing precomputed for the primitive (`ps.tsurf`).
    #[inline]
    fn texel_fast(&self, ps: &PrimState, x: usize, y: usize) -> Option<[u8; 4]> {
        let tex = &ps.tex;
        match tex.psm {
            19 | 20 | 27 | 36 | 44 => {
                let e = if ps.ablate_linear {
                    linear_index(tex.psm, tex.tbp, tex.tbw, x, y)?
                } else {
                    ps.tsurf?.idx(x, y)
                };
                let idx = self.local.read_elem(tex.psm, e) as usize;
                let eight = matches!(tex.psm, 19 | 27);
                let base = if eight && tex.cpsm == 0 { 0 } else { tex.csa as usize * 16 };
                let c = self.clut[(base + idx) & 511];
                match tex.cpsm {
                    0 | 1 => Some([c as u8, (c >> 8) as u8, (c >> 16) as u8, (c >> 24) as u8]),
                    2 | 10 => Some(c16_to_rgba(c, ps.texa)),
                    _ => None,
                }
            }
            _ => {
                let e = ps.tsurf?.idx(x, y);
                match tex.psm {
                    0 => {
                        let c = self.local.read32(e);
                        Some([c as u8, (c >> 8) as u8, (c >> 16) as u8, (c >> 24) as u8])
                    }
                    1 => {
                        let c = self.local.read32(e);
                        let aem = ps.texa & (1 << 15) != 0;
                        let a = if aem && c & 0xff_ffff == 0 { 0 } else { (ps.texa & 0xff) as u8 };
                        Some([c as u8, (c >> 8) as u8, (c >> 16) as u8, a])
                    }
                    2 | 10 => Some(c16_to_rgba(self.local.read_elem(tex.psm, e), ps.texa)),
                    _ => None,
                }
            }
        }
    }

    /// Texel (u, v in texels) with the primitive's CLAMP.
    fn sample_ps(&mut self, ps: &PrimState, tu: f32, tv: f32) -> [u8; 4] {
        let tex = &ps.tex;
        let w = 1i64 << tex.tw;
        let h = 1i64 << tex.th;
        let clamp = ps.clamp;
        let wrap = |c: i64, size: i64, mode: u64, min: i64, max: i64| -> i64 {
            match mode {
                0 => c.rem_euclid(size),
                1 => c.clamp(0, size - 1),
                2 => c.clamp(min, max.max(min)),
                // REGION_REPEAT : (c & MSK) | FIX
                _ => (c & min) | max,
            }
        };
        let x = wrap(tu.floor() as i64, w, bits(clamp, 0, 2), bits(clamp, 4, 10) as i64, bits(clamp, 14, 10) as i64);
        let y = wrap(tv.floor() as i64, h, bits(clamp, 2, 2), bits(clamp, 24, 10) as i64, bits(clamp, 34, 10) as i64);
        let (xu, yu) = (x.max(0) as usize, y.max(0) as usize);
        let r = if ps.directclut {
            self.local.texel(tex, ps.texa, xu, yu)
        } else {
            self.texel_fast(ps, xu, yu)
        };
        match r {
            Some(c) => c,
            None => {
                self.stat_texels_missing += 1;
                self.stat_missing_by_psm[(tex.psm & 63) as usize] += 1;
                if prim_watch().is_some() {
                    PW_MISS.fetch_add(1, Relaxed);
                }
                MISSING_TEXEL
            }
        }
    }

    /// Colour of a fragment (texture + TFX function), RGBA 0..255 (raw GS alpha).
    fn shade_ps(&mut self, ps: &PrimState, v: &Vertex) -> [f32; 4] {
        let base = [v.r, v.g, v.b, v.a];
        if !ps.textured {
            return base;
        }
        let tex = &ps.tex;
        let (tu, tv) = if ps.uv_direct {
            (v.u, v.v)
        } else {
            let qq = if v.q.abs() < 1e-20 { 1.0 } else { v.q };
            ((v.s / qq) * ps.tw_f, (v.t / qq) * ps.th_f)
        };
        let t = self.sample_ps(ps, tu, tv);
        let tf = [t[0] as f32, t[1] as f32, t[2] as f32, t[3] as f32];
        let m = |a: f32, b: f32| (a * b / 128.0).min(255.0);
        match tex.tfx {
            0 => [m(tf[0], base[0]), m(tf[1], base[1]), m(tf[2], base[2]), if tex.tcc { m(tf[3], base[3]) } else { base[3] }],
            1 => [tf[0], tf[1], tf[2], if tex.tcc { tf[3] } else { base[3] }],
            2 => [
                (m(tf[0], base[0]) + base[3]).min(255.0),
                (m(tf[1], base[1]) + base[3]).min(255.0),
                (m(tf[2], base[2]) + base[3]).min(255.0),
                if tex.tcc { (tf[3] + base[3]).min(255.0) } else { base[3] },
            ],
            _ => [
                (m(tf[0], base[0]) + base[3]).min(255.0),
                (m(tf[1], base[1]) + base[3]).min(255.0),
                (m(tf[2], base[2]) + base[3]).min(255.0),
                if tex.tcc { tf[3] } else { base[3] },
            ],
        }
    }

    /// Fragment at (x, y) window: scissor, alpha test, Z test, blending, write.
    /// Same rules as the old version; the primitive's registers are
    /// read once into `PrimState` (they do not change during the drawing).
    fn fragment_ps(&mut self, ps: &PrimState, x: i64, y: i64, v: &Vertex) {
        let p = self.active_path.min(2);
        if fa() {
            inc(&F_FRAG[p]);
        }
        if x < ps.sc[0] || x > ps.sc[1] || y < ps.sc[2] || y > ps.sc[3] {
            if fa() {
                inc(&F_FSCI[p]);
            }
            return;
        }
        let (x, y) = (x as usize, y as usize);
        // Watch: does this pixel fall into the monitored rectangle?
        if let Some(w) = prim_watch() {
            let (xi, yi) = (x as i64, y as i64);
            if xi >= w.x0 && xi <= w.x1 && yi >= w.y0 && yi <= w.y1 {
                PW_MINX.fetch_min(xi, Relaxed);
                PW_MAXX.fetch_max(xi, Relaxed);
                PW_MINY.fetch_min(yi, Relaxed);
                PW_MAXY.fetch_max(yi, Relaxed);
                PW_N.fetch_add(1, Relaxed);
            }
        }
        let col = self.shade_ps(ps, v);
        let test = ps.test;
        let mut write_fb = true;
        let mut write_z = ps.write_z_default;
        let mut write_a = true;
        // Test alpha.
        if ps.atest_on {
            let a = col[3] as u32;
            let aref = bits(test, 4, 8) as u32;
            let pass = match bits(test, 1, 3) {
                0 => false,
                1 => true,
                2 => a < aref,
                3 => a <= aref,
                4 => a == aref,
                5 => a >= aref,
                6 => a > aref,
                _ => a != aref,
            };
            if !pass {
                if fa() {
                    inc(&F_AFAIL[p][bits(test, 12, 2) as usize]);
                }
                match bits(test, 12, 2) {
                    0 => {
                        if fa() {
                            inc(&F_FATE[p]);
                        }
                        return;
                    }
                    1 => write_z = false,
                    2 => write_fb = false,
                    _ => {
                        write_z = false;
                        write_a = false;
                    }
                }
            }
        }
        // Test Z (ZTE bit 16, ZTST bits 17-18: 0 never, 1 always, 2 >=, 3 >).
        let ze = ps.zsurf.map(|s| s.idx(x, y));
        // As PS2Recomp (gs_cpu_backend.cpp:924/928): Z not bounded by the format, only saturation
        // at u32::MAX is applied; the 24/16-bit masking is done at the write (write_elem).
        let z = v.z.clamp(0.0, u32::MAX as f64) as u32;
        if ps.ztest_on && ps.ztst != 1 {
            let Some(e) = ze else {
                if fa() {
                    inc(&F_FZOOB[p]);
                }
                return;
            };
            let mut cur = self.local.read_elem(ps.zpsm, e);
            if ps.zpsm == 0x31 {
                cur &= 0xff_ffff;
            }
            let pass = match ps.ztst {
                0 => false,
                2 => z >= cur,
                _ => z > cur,
            };
            if !pass {
                if fa() {
                    inc(&F_FZ[p]);
                }
                return;
            }
        }
        // ZTE=0: treated as ZTST=ALWAYS (as PCSX2), write according to ZMSK.
        if write_z {
            if let Some(e) = ze {
                self.local.write_elem(ps.zpsm, e, z);
            }
        }
        if !write_fb {
            return;
        }
        let fpsm = ps.fpsm;
        let Some(fe) = ps.fsurf.map(|s| s.idx(x, y)) else {
            if fa() {
                inc(&F_FBOOB[p]);
            }
            return;
        };
        let old = self.local.read_elem(fpsm, fe);
        let dst = unpack_color(fpsm, old);
        if fa() && bits(test, 14, 1) != 0 {
            // DATE: not implemented (probe only, rendering unchanged).
            inc(&F_DATEON[p]);
            let msb = match fpsm {
                0 => ((old >> 31) as u64) & 1,
                2 | 10 => ((old >> 15) as u64) & 1,
                _ => 0,
            };
            if msb != bits(test, 15, 1) {
                inc(&F_DATEREJ[p]);
            }
        }
        let mut out = col;
        // Alpha blending: ((A - B) * C >> 7) + D.
        if ps.abe && !(ps.pabe && col[3] < 128.0) && !ps.ablate_noblend {
            let sel = |s: u64, i: usize| match s {
                0 => col[i],
                1 => dst[i],
                _ => 0.0,
            };
            let cc = match ps.blend_cc {
                0 => col[3],
                1 => dst[3],
                _ => ps.blend_fix,
            };
            for i in 0..3 {
                let r = ((sel(ps.blend_a, i) - sel(ps.blend_b, i)) * cc / 128.0).floor() + sel(ps.blend_d, i);
                out[i] = if ps.colclamp { r.clamp(0.0, 255.0) } else { (r as i32 & 0xff) as f32 };
            }
        }
        if ps.fba {
            out[3] = (out[3] as u32 | 0x80) as f32;
        }
        if !write_a {
            out[3] = dst[3];
        }
        let mut val = pack_color(fpsm, out);
        if ps.fbmsk != 0 {
            let m = ps.fbmsk_m;
            val = (val & !m) | (old & m);
        }
        self.local.write_elem(fpsm, fe, val);
        self.stat_pixels += 1;
        if fa() {
            inc(&F_PIX[p]);
        }
    }

    /// Registers of the current primitive, frozen while it is drawn.
    fn prim_state(&self, attr: u64) -> PrimState {
        let c = self.ctxt();
        let tex = TexState::from_tex0(self.regs[0x06 + c]);
        let frame = self.regs[0x4c + c];
        let zbuf = self.regs[0x4e + c];
        let fbw = bits(frame, 16, 6) as u32;
        let zpsm = 0x30 | bits(zbuf, 24, 4) as u8;
        let zbp = bits(zbuf, 0, 9) as u32 * 32;
        let fpsm = bits(frame, 24, 6) as u8;
        let fbp = bits(frame, 0, 9) as u32 * 32;
        let test = self.regs[0x47 + c];
        let sc = self.regs[0x40 + c];
        let al = self.regs[0x42 + c];
        let fbmsk = (frame >> 32) as u32;
        let fbmsk_m = match fpsm {
            2 | 10 => {
                // FBMSK applied to the 16-bit format (bits 3-7, 11-15, 19-23, 31).
                let f = fbmsk;
                ((f >> 3) & 0x1f) | ((f >> 6) & 0x3e0) | ((f >> 9) & 0x7c00) | ((f >> 16) & 0x8000)
            }
            _ => fbmsk,
        };
        let ps = PrimState {
            gouraud: attr & (1 << 3) != 0,
            textured: attr & (1 << 4) != 0,
            abe: attr & (1 << 6) != 0,
            uv_direct: attr & (1 << 8) != 0,
            tex,
            tw_f: (1u32 << tex.tw) as f32,
            th_f: (1u32 << tex.th) as f32,
            clamp: self.regs[0x08 + c],
            texa: self.regs[0x3b],
            tsurf: Surf::new(tex.psm, tex.tbp, tex.tbw),
            directclut: ablate("directclut"),
            ablate_linear: ablate("linear"),
            ablate_noblend: ablate("noblend"),
            sc: [bits(sc, 0, 11) as i64, bits(sc, 16, 11) as i64, bits(sc, 32, 11) as i64, bits(sc, 48, 11) as i64],
            test,
            atest_on: test & 1 != 0,
            ztest_on: test & (1 << 16) != 0 && !ablate("noz"),
            ztst: bits(test, 17, 2),
            write_z_default: bits(zbuf, 32, 1) == 0,
            zpsm,
            zsurf: Surf::new(zpsm, zbp, fbw),
            fpsm,
            fsurf: Surf::new(fpsm, fbp, fbw),
            fbmsk,
            fbmsk_m,
            fba: self.regs[0x4a + c] & 1 != 0,
            colclamp: self.regs[0x46] & 1 != 0,
            pabe: self.regs[0x49] & 1 != 0,
            blend_a: bits(al, 0, 2),
            blend_b: bits(al, 2, 2),
            blend_cc: bits(al, 4, 2),
            blend_d: bits(al, 6, 2),
            blend_fix: bits(al, 32, 8) as f32,
        };
        self.diag_prim(&ps);
        // Primitive watch: prints the previous primitive, then memorizes the
        // description of the one that starts (FFX_PRIM_WATCH, no effect otherwise).
        if let Some(w) = prim_watch() {
            let v = DIAG_VBL.load(Relaxed);
            if v >= w.from && v <= w.to {
                prim_watch_flush();
                let t = &ps.tex;
                let fb = self.regs[0x4c + self.ctxt()];
                let d = format!(
                    "vbl={} prim={} tex={} psm=0x{:02x} tbp=0x{:x} tbw={} tw={} th={} cbp=0x{:x} cpsm=0x{:02x} csa={} csm={} tcc={} tfx={} texa=0x{:x} abe={} rgbaq=({},{},{},{}) fb=(0x{:x},psm{})",
                    v, self.prim_type, ps.textured as u8, t.psm, t.tbp, t.tbw, t.tw, t.th, t.cbp, t.cpsm,
                    t.csa, t.csm, t.tcc as u8, t.tfx, ps.texa, ps.abe as u8,
                    self.color[0], self.color[1], self.color[2], self.color[3],
                    bits(fb, 0, 9), bits(fb, 24, 6)
                );
                if let Ok(mut g) = PW_DESC.lock() {
                    *g = Some(d);
                }
            } else {
                prim_watch_flush();
            }
        }
        ps
    }

    /// Diagnostic (FFX_TEX_DIAG_FROM/TO): one line per textured primitive in
    /// indexed format (PSMT4/8 and H variants), with TEX0, CLUT and target.
    fn diag_prim(&self, ps: &PrimState) {
        if !ps.textured || !matches!(ps.tex.psm, 19 | 20 | 27 | 36 | 44) || !diag_take() {
            return;
        }
        let t = &ps.tex;
        let seq = DIAG_SEQ.fetch_add(1, Relaxed);
        // Fingerprint of the CLUT buffer: sum and number of non-zero entries.
        let n = if matches!(t.psm, 19 | 27) { 256 } else { 16 };
        let base = if matches!(t.psm, 19 | 27) && t.cpsm == 0 { 0 } else { t.csa as usize * 16 };
        let mut sum = 0u64;
        let mut nz = 0u64;
        for i in 0..n {
            let c = self.clut[(base + i) & 511];
            sum = sum.wrapping_add(c as u64);
            nz += (c != 0) as u64;
        }
        let fb = self.regs[0x4c + self.ctxt()];
        eprintln!(
            "TEXDIAG vbl={} seq={} prim={} fst={} psm=0x{:02x} cpsm=0x{:02x} csm={} csa={} tbp=0x{:x} tbw={} tw={} th={} cbp=0x{:x} tcc={} tfx={} texa=0x{:x} rgbaq=({},{},{},{}) fb=(0x{:x},psm{}) sc=({},{},{},{}) clut[{}nz sum=0x{:x} e0=0x{:08x} e1=0x{:08x}]",
            DIAG_VBL.load(Relaxed), seq, self.prim_type, ps.uv_direct as u8, t.psm, t.cpsm, t.csm, t.csa, t.tbp, t.tbw, t.tw, t.th,
            t.cbp, t.tcc as u8, t.tfx, ps.texa,
            self.color[0], self.color[1], self.color[2], self.color[3],
            bits(fb, 0, 9), bits(fb, 24, 6),
            ps.sc[0], ps.sc[1], ps.sc[2], ps.sc[3],
            nz, sum, self.clut[base & 511], self.clut[(base + 1) & 511]
        );
    }

    fn draw_point(&mut self, p: Vertex) {
        let ps = self.prim_state(self.attr());
        self.fragment_ps(&ps, p.x.round() as i64, p.y.round() as i64, &p);
        self.dirty = true;
    }

    fn draw_line(&mut self, a: Vertex, b: Vertex) {
        let ps = self.prim_state(self.attr());
        let dx = b.x - a.x;
        let dy = b.y - a.y;
        let n = dx.abs().max(dy.abs()).ceil().max(1.0) as i64;
        for i in 0..=n {
            let k = i as f32 / n as f32;
            let mut v = lerp_v(&a, &b, k);
            if !ps.gouraud {
                set_color(&mut v, &b);
            }
            self.fragment_ps(&ps, v.x.round() as i64, v.y.round() as i64, &v);
        }
        self.dirty = true;
    }

    /// Sprite: rectangle [x0, x1) x [y0, y1), coordinates interpolated linearly.
    fn fill_rect(&mut self, a: Vertex, b: Vertex) {
        let ps = self.prim_state(self.attr());
        let (l, r) = if a.x <= b.x { (a, b) } else { (b, a) };
        let xa = l.x.ceil() as i64;
        let xb = r.x.ceil() as i64;
        let (ya, yb) = (a.y.min(b.y).ceil() as i64, a.y.max(b.y).ceil() as i64);
        let (xa, xb) = (xa.max(0), xb.min(2048));
        let (ya, yb) = (ya.max(0), yb.min(2048));
        let dx = if b.x != a.x { b.x - a.x } else { 1.0 };
        let dy = if b.y != a.y { b.y - a.y } else { 1.0 };
        // Diagnostic: sprite geometry (same sequence number as the TEXDIAG line).
        if ps.textured && matches!(ps.tex.psm, 19 | 20 | 27 | 36 | 44) {
            let (from, to) = diag_range();
            let v = DIAG_VBL.load(Relaxed);
            if from != u64::MAX && v >= from && v <= to {
                eprintln!(
                    "TEXDIAG-R vbl={v} rect=({},{})-({},{}) fst={} st=({:.3},{:.3})-({:.3},{:.3}) q={} uv=({:.3},{:.3})-({:.3},{:.3})",
                    xa, ya, xb, yb, ps.uv_direct as u8, a.s, a.t, b.s, b.t, b.q, a.u, a.v, b.u, b.v
                );
            }
        }
        // Texture coordinates divided by Q at the vertices (Q of the second vertex for the sprite).
        let lin = |p: f32, q: f32, k: f64| p + (q - p) * k as f32;
        for y in ya..yb {
            let ty = (y as f64 - a.y) / dy;
            for x in xa..xb {
                let mut v = b;
                if ps.textured {
                    let tx = (x as f64 - a.x) / dx;
                    v.s = lin(a.s, b.s, tx);
                    v.t = lin(a.t, b.t, ty);
                    v.q = b.q;
                    v.u = lin(a.u, b.u, tx);
                    v.v = lin(a.v, b.v, ty);
                }
                self.fragment_ps(&ps, x, y, &v);
            }
        }
        self.dirty = true;
    }

    /// Triangle: edge functions, sampling at integer coordinates,
    /// top-left rule; colours (if IIP) and interpolated coordinates (if textured).
    fn fill_sorting(&mut self, t: [Vertex; 3]) {
        let ps = self.prim_state(self.attr());
        let gouraud = ps.gouraud;
        let (a, mut b, mut c) = (t[0], t[1], t[2]);
        let flat = t[2];
        let edge = |p: &Vertex, q: &Vertex, x: f64, y: f64| (q.x - p.x) * (y - p.y) - (q.y - p.y) * (x - p.x);
        let mut area = edge(&a, &b, c.x, c.y);
        if area == 0.0 {
            return;
        }
        if area < 0.0 {
            std::mem::swap(&mut b, &mut c);
            area = -area;
        }
        let top_left = |p: &Vertex, q: &Vertex| {
            let dy = q.y - p.y;
            let dx = q.x - p.x;
            dy < 0.0 || (dy == 0.0 && dx > 0.0)
        };
        let (tl_ab, tl_bc, tl_ca) = (top_left(&a, &b), top_left(&b, &c), top_left(&c, &a));
        let minx = a.x.min(b.x).min(c.x).ceil().max(0.0) as i64;
        let maxx = a.x.max(b.x).max(c.x).floor().min(2047.0) as i64;
        let miny = a.y.min(b.y).min(c.y).ceil().max(0.0) as i64;
        let maxy = a.y.max(b.y).max(c.y).floor().min(2047.0) as i64;
        let inside = |e: f64, tl: bool| e > 0.0 || (e == 0.0 && tl);
        for y in miny..=maxy {
            let py = y as f64;
            for x in minx..=maxx {
                let px = x as f64;
                let ea = edge(&b, &c, px, py);
                let eb = edge(&c, &a, px, py);
                let ec = edge(&a, &b, px, py);
                if !(inside(ea, tl_bc) && inside(eb, tl_ca) && inside(ec, tl_ab)) {
                    continue;
                }
                let (wa, wb, wc) = (ea / area, eb / area, ec / area);
                let f = |g: fn(&Vertex) -> f32| (wa as f32) * g(&a) + (wb as f32) * g(&b) + (wc as f32) * g(&c);
                // Unused attributes (neither IIP nor texture): no interpolation.
                let mut v = Vertex {
                    x: px,
                    y: py,
                    // Rounding +0.5 as PS2Recomp (gs_cpu_backend.cpp:1391, static_cast<u32>(z + 0.5));
                    // the `as u32` truncation in fragment() then gives floor(z + 0.5).
                    z: wa * a.z + wb * b.z + wc * c.z + 0.5,
                    r: if gouraud { f(|v| v.r) } else { 0.0 },
                    g: if gouraud { f(|v| v.g) } else { 0.0 },
                    b: if gouraud { f(|v| v.b) } else { 0.0 },
                    a: if gouraud { f(|v| v.a) } else { 0.0 },
                    s: if ps.textured { f(|v| v.s) } else { 0.0 },
                    t: if ps.textured { f(|v| v.t) } else { 0.0 },
                    q: if ps.textured { f(|v| v.q) } else { 0.0 },
                    u: if ps.textured { f(|v| v.u) } else { 0.0 },
                    v: if ps.textured { f(|v| v.v) } else { 0.0 },
                };
                if !gouraud {
                    set_color(&mut v, &flat);
                }
                self.fragment_ps(&ps, x, y, &v);
            }
        }
        self.dirty = true;
    }

    /// Rereads a surface of local memory as RGB24 (w x h).
    pub fn read_surface(&self, fbp_blocks: u32, fbw: u32, psm: u8, w: usize, h: usize) -> Vec<u8> {
        read_surface(&self.local, fbp_blocks, fbw, psm, w, h)
    }

    /// Copies the main target (last wide FRAME) into `fb`.
    /// Immediately writes the framebuffer of the display bank as PPM
    /// (to call at VBlank, for an image comparable to a PCSX2 capture).
    pub fn dump_now(&mut self, path: &str) {
        self.refresh_fb();
        let _ = write_ppm(&self.fb, path);
        // FFX_VRAM_DUMP=<dir>: copy of the 4 MiB of local memory at each capture
        // (texture diagnostic: rereading the VRAM offline).
        if let Ok(dir) = std::env::var("FFX_VRAM_DUMP") {
            if let Some(name_value) = path.rsplit('/').next() {
                let _ = std::fs::write(format!("{dir}/{}", name_value.replace(".ppm", ".vram")), &self.local.vm);
            }
        }
    }

    pub fn refresh_fb(&mut self) {
        if let Some((pmode, d1, d2)) = self.exp_disp {
            // Output according to PMODE/DISPFB (circuit 1 has priority if EN1).
            let d = if pmode & 1 == 0 && pmode & 2 != 0 { d2 } else { d1 };
            let fbw = bits(d, 9, 6) as u32;
            let w = ((fbw as usize) * 64).clamp(64, FB_W);
            let img = self.read_surface(bits(d, 0, 9) as u32 * 32, fbw, bits(d, 15, 5) as u8, w, FB_H);
            self.fb.fill(0);
            for y in 0..FB_H {
                self.fb[y * FB_W * 3..y * FB_W * 3 + w * 3].copy_from_slice(&img[y * w * 3..(y + 1) * w * 3]);
            }
            static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
            let k = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
            if k <= 3 || k.is_power_of_two() {
                eprintln!("EXP-DISPFB n={k} pmode=0x{pmode:x} dispfb=0x{d:x} frame=0x{:x}", self.main_frame);
            }
            return;
        }
        let f = self.main_frame;
        let fbw = bits(f, 16, 6) as u32;
        let w = ((fbw as usize) * 64).clamp(64, FB_W);
        let img = self.read_surface(bits(f, 0, 9) as u32 * 32, fbw, bits(f, 24, 6) as u8, w, FB_H);
        self.fb.fill(0);
        for y in 0..FB_H {
            self.fb[y * FB_W * 3..y * FB_W * 3 + w * 3].copy_from_slice(&img[y * w * 3..(y + 1) * w * 3]);
        }
    }

    /// Writes the current framebuffer as PPM if an output folder is defined
    /// (variable FFX_GS_OUT) and the image quota is not reached.
    pub fn maybe_dump(&mut self) {
        self.chains += 1;
        let Some(dir) = self.out_dir.clone() else { return };
        // By default: dump as soon as there has been some drawing. FFX_GS_EVERY=N: dump every N chains.
        let due = if self.every > 0 { self.chains % self.every == 0 } else { self.dirty };
        if !due || self.frames_written >= self.max_frames {
            return;
        }
        self.refresh_fb();
        let path = format!("{dir}/gs_{:04}.ppm", self.frames_written);
        if let Ok(mut f) = std::fs::File::create(&path) {
            let _ = write!(f, "P6\n{FB_W} {FB_H}\n255\n");
            let _ = f.write_all(&self.fb);
            self.frames_written += 1;
            self.dirty = false;
            eprintln!(
                "GS-DUMP {path} (prims={} tme={} types={:?} missing_texels={} host_px={})",
                self.stat_prims, self.stat_tme, self.stat_by_prim, self.stat_texels_missing, self.local.stat_host_pixels
            );
        }
    }
}

/// Precomputed addressing of a surface: same result as `gs_mem::elem_index`
/// (32/16/8/4-bit formats, swizzled pages and blocks), without divisions nor
/// modulos: page widths and element sizes are powers of two.
#[derive(Clone, Copy)]
struct Surf {
    psm: u8,
    /// bp * ep_block (elements).
    base: usize,
    ep_block: usize,
    ep_page: usize,
    /// Width of the surface in pages (>= 1).
    bwpg: usize,
    /// log2 of the width and the height of a page.
    xs: u32,
    ys: u32,
    /// Number of elements of the local memory minus one (power of two).
    mask: usize,
}

impl Surf {
    fn new(psm: u8, bp: u32, tbw: u32) -> Option<Surf> {
        let (bpp, pw, ph): (usize, usize, usize) = match psm {
            0 | 1 | 27 | 36 | 44 | 48 | 49 => (32, 64, 32),
            2 | 10 | 50 | 58 => (16, 64, 64),
            19 => (8, 128, 64),
            20 => (4, 128, 128),
            _ => return None,
        };
        let ep_block = 2048 / bpp;
        let bwpg = (if pw == 64 { tbw as usize } else { (tbw as usize) / 2 }).max(1);
        Some(Surf {
            psm,
            base: bp as usize * ep_block,
            ep_block,
            ep_page: ep_block * 32,
            bwpg,
            xs: pw.trailing_zeros(),
            ys: ph.trailing_zeros(),
            mask: VM_BYTES * 8 / bpp - 1,
        })
    }

    /// Element index of (x, y); identical to `elem_index(psm, bp, tbw, x, y)`.
    #[inline(always)]
    fn idx(&self, x: usize, y: usize) -> usize {
        let page = (y >> self.ys) * self.bwpg + (x >> self.xs);
        let xp = x & ((1usize << self.xs) - 1);
        let yp = y & ((1usize << self.ys) - 1);
        let (mut block, col) = match self.psm {
            0 | 1 | 27 | 36 | 44 | 48 | 49 => (BLOCK_TABLE_32[yp >> 3][xp >> 3] as usize, COLUMN_TABLE_32[yp & 7][xp & 7] as usize),
            2 | 50 => (BLOCK_TABLE_16[yp >> 3][xp >> 4] as usize, COLUMN_TABLE_16[yp & 7][xp & 15] as usize),
            10 | 58 => (BLOCK_TABLE_16S[yp >> 3][xp >> 4] as usize, COLUMN_TABLE_16[yp & 7][xp & 15] as usize),
            19 => (BLOCK_TABLE_8[yp >> 4][xp >> 4] as usize, COLUMN_TABLE_8[yp & 15][xp & 15] as usize),
            _ => (BLOCK_TABLE_4[yp >> 4][xp >> 5] as usize, COLUMN_TABLE_4[yp & 15][xp & 31] as usize),
        };
        if self.psm >= 48 {
            block ^= 0x18;
        }
        (self.base + page * self.ep_page + block * self.ep_block + col) & self.mask
    }
}

/// Registers of a primitive, frozen while it is drawn (read once, not per pixel).
struct PrimState {
    gouraud: bool,
    textured: bool,
    abe: bool,
    uv_direct: bool,
    tex: TexState,
    tw_f: f32,
    th_f: f32,
    clamp: u64,
    texa: u64,
    tsurf: Option<Surf>,
    directclut: bool,
    ablate_linear: bool,
    ablate_noblend: bool,
    /// Scissor : x1, x2, y1, y2.
    sc: [i64; 4],
    test: u64,
    atest_on: bool,
    ztest_on: bool,
    ztst: u64,
    write_z_default: bool,
    zpsm: u8,
    zsurf: Option<Surf>,
    fpsm: u8,
    fsurf: Option<Surf>,
    /// Raw FBMSK (non-write test) and mask converted to the target's format.
    fbmsk: u32,
    fbmsk_m: u32,
    fba: bool,
    colclamp: bool,
    pabe: bool,
    blend_a: u64,
    blend_b: u64,
    blend_cc: u64,
    blend_d: u64,
    blend_fix: f32,
}

/// 16-bit colour (5-5-5-1) to 8-bit RGBA; copy of `gs_mem::c16_to_rgba` (private there).
fn c16_to_rgba(c: u32, texa: u64) -> [u8; 4] {
    let r = ((c & 0x1f) << 3) as u8;
    let g = (((c >> 5) & 0x1f) << 3) as u8;
    let b = (((c >> 10) & 0x1f) << 3) as u8;
    let ta0 = (texa & 0xff) as u8;
    let ta1 = ((texa >> 32) & 0xff) as u8;
    let aem = texa & (1 << 15) != 0;
    let a = if c & 0x8000 != 0 {
        ta1
    } else if aem && c & 0x7fff == 0 {
        0
    } else {
        ta0
    };
    [r, g, b, a]
}

#[cfg(test)]
mod surf_tests {
    use super::*;

    /// `Surf` must give exactly the index of `elem_index`, for all PSMs
    /// and varied BP/BW/coordinates (including out of format).
    #[test]
    fn surf_equal_elem_index() {
        let psms = [0u8, 1, 2, 10, 19, 20, 27, 36, 44, 48, 49, 50, 58, 3, 24, 63];
        let mut s = 0x9e37_79b9_7f4a_7c15u64;
        let mut rnd = || {
            s = s.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (s >> 33) as u32
        };
        for &psm in &psms {
            for _ in 0..20000 {
                let bp = rnd() & 0x3fff;
                let tbw = rnd() % 64;
                let x = (rnd() % 4096) as usize;
                let y = (rnd() % 4096) as usize;
                let a = elem_index(psm, bp, tbw, x, y);
                let b = Surf::new(psm, bp, tbw).map(|s| s.idx(x, y));
                assert_eq!(a, b, "psm={psm} bp={bp} tbw={tbw} x={x} y={y}");
            }
        }
    }
}

fn lerp_v(a: &Vertex, b: &Vertex, k: f32) -> Vertex {
    let l = |p: f32, q: f32| p + (q - p) * k;
    Vertex {
        x: a.x + (b.x - a.x) * k as f64,
        y: a.y + (b.y - a.y) * k as f64,
        z: a.z + (b.z - a.z) * k as f64,
        r: l(a.r, b.r),
        g: l(a.g, b.g),
        b: l(a.b, b.b),
        a: l(a.a, b.a),
        s: l(a.s, b.s),
        t: l(a.t, b.t),
        q: l(a.q, b.q),
        u: l(a.u, b.u),
        v: l(a.v, b.v),
    }
}

fn set_color(v: &mut Vertex, src: &Vertex) {
    v.r = src.r;
    v.g = src.g;
    v.b = src.b;
    v.a = src.a;
}

/// RGBA colour (raw GS alpha) of a framebuffer pixel.
fn unpack_color(psm: u8, c: u32) -> [f32; 4] {
    match psm {
        2 | 10 => [
            ((c & 0x1f) << 3) as f32,
            (((c >> 5) & 0x1f) << 3) as f32,
            (((c >> 10) & 0x1f) << 3) as f32,
            if c & 0x8000 != 0 { 128.0 } else { 0.0 },
        ],
        1 => [(c & 0xff) as f32, ((c >> 8) & 0xff) as f32, ((c >> 16) & 0xff) as f32, 128.0],
        _ => [(c & 0xff) as f32, ((c >> 8) & 0xff) as f32, ((c >> 16) & 0xff) as f32, (c >> 24) as f32],
    }
}

fn pack_color(psm: u8, c: [f32; 4]) -> u32 {
    let b = |v: f32| v.clamp(0.0, 255.0) as u32;
    match psm {
        2 | 10 => (b(c[0]) >> 3) | ((b(c[1]) >> 3) << 5) | ((b(c[2]) >> 3) << 10) | (((b(c[3]) >> 7) & 1) << 15),
        _ => b(c[0]) | (b(c[1]) << 8) | (b(c[2]) << 16) | (b(c[3]) << 24),
    }
}

/// Rereads a surface (PSMCT32/24/16) of local memory as RGB24.
pub fn read_surface(m: &LocalMem, bp: u32, bw: u32, psm: u8, w: usize, h: usize) -> Vec<u8> {
    let mut out = vec![0u8; w * h * 3];
    let Some(map) = crate::gs_mem::elem_map(psm, bp, bw) else {
        return out;
    };
    // Conversion of an element to RGB8, identical to `unpack_color` (integer values
    // 0..=255, identical truncation). The format is chosen once, not per pixel.
    match psm {
        0 | 1 | 48 | 49 => fill_rgb(&mut out, w, h, map, |e| {
            let c = m.read32(e);
            [c as u8, (c >> 8) as u8, (c >> 16) as u8]
        }),
        2 | 10 => fill_rgb(&mut out, w, h, map, |e| {
            let c = m.read_elem(psm, e);
            [((c & 0x1f) << 3) as u8, (((c >> 5) & 0x1f) << 3) as u8, (((c >> 10) & 0x1f) << 3) as u8]
        }),
        _ => fill_rgb(&mut out, w, h, map, |e| {
            let c = unpack_color(psm, m.read_elem(psm, e));
            [c[0] as u8, c[1] as u8, c[2] as u8]
        }),
    }
    out
}

/// Fills an RGB24 image line by line; `px` gives the RGB of the element of index `e`.
#[inline(always)]
fn fill_rgb(out: &mut [u8], w: usize, h: usize, map: crate::gs_mem::ElemMap, px: impl Fn(usize) -> [u8; 3]) {
    for y in 0..h {
        let row = &mut out[y * w * 3..(y + 1) * w * 3];
        for (x, p) in row.chunks_exact_mut(3).enumerate() {
            p.copy_from_slice(&px(map.index(x, y)));
        }
    }
}

// ---------------------------------------------------------------------------
// Image output: minimal PNG (zlib "stored", no dependency).

fn crc32(data: &[u8]) -> u32 {
    let mut c = 0xffff_ffffu32;
    for &b in data {
        c ^= b as u32;
        for _ in 0..8 {
            c = if c & 1 != 0 { 0xedb8_8320 ^ (c >> 1) } else { c >> 1 };
        }
    }
    !c
}

/// Writes an RGB24 image as PNG (uncompressed).
pub fn write_png(path: &str, w: usize, h: usize, rgb: &[u8]) -> std::io::Result<()> {
    let mut raw = Vec::with_capacity((w * 3 + 1) * h);
    for y in 0..h {
        raw.push(0);
        raw.extend_from_slice(&rgb[y * w * 3..(y + 1) * w * 3]);
    }
    let mut z = vec![0x78, 0x01];
    let chunks: Vec<&[u8]> = raw.chunks(65535).collect();
    for (i, ch) in chunks.iter().enumerate() {
        z.push(if i + 1 == chunks.len() { 1 } else { 0 });
        let n = ch.len() as u16;
        z.extend_from_slice(&n.to_le_bytes());
        z.extend_from_slice(&(!n).to_le_bytes());
        z.extend_from_slice(ch);
    }
    let (mut s1, mut s2) = (1u32, 0u32);
    for &b in &raw {
        s1 = (s1 + b as u32) % 65521;
        s2 = (s2 + s1) % 65521;
    }
    z.extend_from_slice(&((s2 << 16) | s1).to_be_bytes());
    let mut f = std::fs::File::create(path)?;
    f.write_all(b"\x89PNG\r\n\x1a\n")?;
    let mut chunk = |t: &[u8], d: &[u8]| -> std::io::Result<()> {
        f.write_all(&(d.len() as u32).to_be_bytes())?;
        let mut td = t.to_vec();
        td.extend_from_slice(d);
        f.write_all(&td)?;
        f.write_all(&crc32(&td).to_be_bytes())
    };
    let mut ihdr = Vec::new();
    ihdr.extend_from_slice(&(w as u32).to_be_bytes());
    ihdr.extend_from_slice(&(h as u32).to_be_bytes());
    ihdr.extend_from_slice(&[8, 2, 0, 0, 0]);
    chunk(b"IHDR", &ihdr)?;
    chunk(b"IDAT", &z)?;
    chunk(b"IEND", &[])
}

fn write_ppm(fb: &[u8], path: &str) -> std::io::Result<()> {
    let mut f = std::fs::File::create(path)?;
    write!(f, "P6\n{FB_W} {FB_H}\n255\n")?;
    f.write_all(fb)
}

/// Comparison of RGB images of the same size: (mean absolute error per channel,
/// PSNR in dB, % of pixels whose channels are all within ±16).
pub fn compare_rgb(a: &[u8], b: &[u8]) -> (f64, f64, f64) {
    let n = a.len().min(b.len());
    let (mut sad, mut sse, mut close) = (0f64, 0f64, 0usize);
    for i in (0..n).step_by(3) {
        let mut ok = true;
        for k in 0..3 {
            let d = a[i + k] as f64 - b[i + k] as f64;
            sad += d.abs();
            sse += d * d;
            if d.abs() > 16.0 {
                ok = false;
            }
        }
        if ok {
            close += 1;
        }
    }
    let mse = sse / n as f64;
    let psnr = if mse == 0.0 { 99.0 } else { 10.0 * (255.0f64 * 255.0 / mse).log10() };
    (sad / n as f64, psnr, 100.0 * close as f64 / (n / 3) as f64)
}

/// FNV-1a 64-bit fingerprint (short image identifier).
pub fn fnv64(d: &[u8]) -> u64 {
    let mut h = 0xcbf2_9ce4_8422_2325u64;
    for &b in d {
        h ^= b as u64;
        h = h.wrapping_mul(0x100_0000_01b3);
    }
    h
}

/// Mean difference between horizontal neighbouring texels (coherence measure: a
/// texture read with the right swizzle is smooth, a wrong read is noisy).
pub fn roughness(rgb: &[u8], w: usize, h: usize) -> f64 {
    let mut s = 0f64;
    let mut n = 0usize;
    for y in 0..h {
        for x in 1..w {
            let i = (y * w + x) * 3;
            for k in 0..3 {
                s += (rgb[i + k] as f64 - rgb[i - 3 + k] as f64).abs();
            }
            n += 3;
        }
    }
    if n == 0 { 0.0 } else { s / n as f64 }
}

/// Rebuilds the displayed image (512 wide) into 640x480 as the PCSX2 capture does:
/// nearest-neighbour scaling from `src` (sw x sh) to dw x dh.
pub fn scale_nearest(src: &[u8], sw: usize, sh: usize, dw: usize, dh: usize) -> Vec<u8> {
    let mut out = vec![0u8; dw * dh * 3];
    for y in 0..dh {
        let sy = y * sh / dh;
        for x in 0..dw {
            let sx = x * sw / dw;
            out[(y * dw + x) * 3..(y * dw + x) * 3 + 3].copy_from_slice(&src[(sy * sw + sx) * 3..(sy * sw + sx) * 3 + 3]);
        }
    }
    out
}

/// Compares a rendered image to a PCSX2 capture with black bands: the useful band
/// (non-black lines) of the capture receives the scaled image.
/// Returns (first line, last line, mean difference, PSNR, % within ±16).
pub fn compare_to_capture(img: &[u8], w: usize, h: usize, shot: &[u8], sw: usize, sh: usize) -> (usize, usize, f64, f64, f64) {
    let row_read = |y: usize| shot[y * sw * 3..(y + 1) * sw * 3].iter().any(|&b| b > 24);
    let y0 = (0..sh).find(|&y| row_read(y)).unwrap_or(0);
    let y1 = (0..sh).rev().find(|&y| row_read(y)).unwrap_or(sh - 1);
    let sc = scale_nearest(img, w, h, sw, y1 - y0 + 1);
    let (mad, psnr, close) = compare_rgb(&sc, &shot[y0 * sw * 3..(y1 + 1) * sw * 3]);
    (y0, y1, mad, psnr, close)
}

/// Data of a PCSX2 GSdump: freeze state, privileged registers, packets, capture.
pub struct GsDump {
    pub data: Vec<u8>,
    pub freeze: usize,
    pub state_size: usize,
    pub regs_off: usize,
    /// RGB capture (640x480 in FFX dumps) and its size.
    pub shot: Option<(usize, usize, Vec<u8>)>,
}

impl GsDump {
    pub fn open(path: &str) -> std::io::Result<GsDump> {
        let d = std::fs::read(path)?;
        let u32le = |o: usize| u32::from_le_bytes([d[o], d[o + 1], d[o + 2], d[o + 3]]);
        if u32le(0) != 0xffff_ffff {
            return Err(std::io::Error::other("magic GSdump absent"));
        }
        let header_size = u32le(4) as usize;
        let freeze = 8 + header_size;
        let state_size = u32le(12) as usize;
        // v9 header: version, state_size, serial_off, serial_size, crc, sw, sh, shot_off, shot_size.
        let shot = if header_size >= 36 {
            let (sw, sh, so, ss) = (u32le(8 + 20) as usize, u32le(8 + 24) as usize, u32le(8 + 28) as usize, u32le(8 + 32) as usize);
            if sw * sh * 4 == ss && so + ss <= header_size {
                let img = &d[8 + so..8 + so + ss];
                Some((sw, sh, img.chunks_exact(4).flat_map(|p| [p[0], p[1], p[2]]).collect()))
            } else {
                None
            }
        } else {
            None
        };
        let regs_off = freeze + state_size;
        Ok(GsDump { data: d, freeze, state_size, regs_off, shot })
    }

    /// Privileged register (offset in the 8 KiB block, e.g. 0x70 = DISPFB1).
    pub fn priv_reg(&self, off: usize) -> u64 {
        u64::from_le_bytes(self.data[self.regs_off + off..self.regs_off + off + 8].try_into().unwrap())
    }
}

/// Displayed image according to DISPFB/DISPLAY (privileged registers): (w, h, rgb).
pub fn display_image(m: &LocalMem, dispfb: u64, display: u64) -> (usize, usize, Vec<u8>) {
    let fbp = bits(dispfb, 0, 9) as u32 * 32;
    let fbw = bits(dispfb, 9, 6) as u32;
    let psm = bits(dispfb, 15, 5) as u8;
    let magh = bits(display, 23, 4) as usize + 1;
    let magv = bits(display, 27, 2) as usize + 1;
    let w = ((bits(display, 32, 12) as usize + 1) / magh).clamp(1, 2048);
    let h = ((bits(display, 44, 11) as usize + 1) / magv).clamp(1, 2048);
    (w, h, read_surface(m, fbp, fbw, psm, w, h))
}

/// Loads a PCSX2 freeze-state VRAM (GS.bin of a save or GSdump) into a Gs.
fn gs_from_state(st: &[u8]) -> Gs {
    const VRAM: usize = 4 * 1024 * 1024;
    let mut gs = Gs::new();
    // PCSX2 writes after the VRAM the 4 GIF paths (tag 16 B + register 4 B) then Q (4 B): 84 bytes.
    let vram_off = st.len() - VRAM - 84;
    gs.local.vm.copy_from_slice(&st[vram_off..vram_off + VRAM]);
    gs.load_freeze(st);
    gs.prime_clut();
    gs
}

/// Decoding of a complete TEX0 texture (w x h): (rgb, missing texels).
fn decode_texture(gs: &Gs, tex0: u64) -> (usize, usize, Vec<u8>, u64) {
    let tex = TexState::from_tex0(tex0);
    let (w, h) = (1usize << tex.tw, 1usize << tex.th);
    let mut rgb = vec![0u8; w * h * 3];
    let mut miss = 0;
    for y in 0..h {
        for x in 0..w {
            let c = gs.local.texel(&tex, gs.regs[0x3b], x, y).unwrap_or_else(|| {
                miss += 1;
                MISSING_TEXEL
            });
            rgb[(y * w + x) * 3..(y * w + x) * 3 + 3].copy_from_slice(&c[..3]);
        }
    }
    (w, h, rgb, miss)
}

/// Same texture read without swizzle (negative control).
fn decode_texture_linear(gs: &Gs, tex0: u64) -> Vec<u8> {
    let tex = TexState::from_tex0(tex0);
    let (w, h) = (1usize << tex.tw, 1usize << tex.th);
    let mut rgb = vec![0u8; w * h * 3];
    for y in 0..h {
        for x in 0..w {
            let Some(e) = crate::gs_mem::linear_index(tex.psm, tex.tbp, tex.tbw, x, y) else { continue };
            let idx = gs.local.read_elem(tex.psm, e) as usize;
            let c = match tex.psm {
                19 | 20 | 27 | 36 | 44 => gs.local.clut_entry(&tex, gs.regs[0x3b], idx).unwrap_or(MISSING_TEXEL),
                _ => [idx as u8, (idx >> 8) as u8, (idx >> 16) as u8, 0],
            };
            rgb[(y * w + x) * 3..(y * w + x) * 3 + 3].copy_from_slice(&c[..3]);
        }
    }
    rgb
}

/// VRAM inspection tool: `path` = PCSX2 save GS.bin (425 bytes of state,
/// 4 MiB of VRAM, then 84 bytes of GIF paths — see `gs_from_state`) or an uncompressed
/// GSdump. Writes into `out`: FRAME surfaces of the two contexts, displayed image
/// (DISPFB, GSdump), TEX0_1/TEX0_2 textures, PCSX2 capture; prints registers and
/// measurements (missing texels, roughness).
pub fn vram_view(path: &str, out: &str) -> std::io::Result<()> {
    std::fs::create_dir_all(out)?;
    let raw = std::fs::read(path)?;
    let (st, dump): (Vec<u8>, Option<GsDump>) = if raw.len() >= 4 && raw[..4] == [0xff; 4] {
        let d = GsDump::open(path)?;
        (d.data[d.freeze..d.freeze + d.state_size].to_vec(), Some(d))
    } else {
        (raw, None)
    };
    let gs = gs_from_state(&st);
    println!("VRAMVIEW state={} bytes, PRIM=0x{:x} TEXA=0x{:x} TEXCLUT=0x{:x}", st.len(), gs.regs[0], gs.regs[0x3b], gs.regs[0x1c]);
    for c in 0..2 {
        let f = gs.regs[0x4c + c];
        let z = gs.regs[0x4e + c];
        let t = TexState::from_tex0(gs.regs[0x06 + c]);
        println!(
            "  ctx{} FRAME fbp={} fbw={} psm=0x{:x} fbmsk=0x{:x} | ZBUF zbp={} psm=0x3{:x} | SCISSOR=0x{:x} | TEST=0x{:x} ALPHA=0x{:x}",
            c + 1, bits(f, 0, 9), bits(f, 16, 6), bits(f, 24, 6), f >> 32, bits(z, 0, 9), bits(z, 24, 4), gs.regs[0x40 + c], gs.regs[0x47 + c], gs.regs[0x42 + c]
        );
        println!("        TEX0 {t:?}");
        let sc = gs.regs[0x40 + c];
        let w = (bits(f, 16, 6) as usize * 64).max(64);
        let h = bits(sc, 48, 11) as usize + 1;
        let img = read_surface(&gs.local, bits(f, 0, 9) as u32 * 32, bits(f, 16, 6) as u32, bits(f, 24, 6) as u8, w, h.min(1024));
        let p = format!("{out}/frame_ctx{}.png", c + 1);
        write_png(&p, w, h.min(1024), &img)?;
        println!("        surface FRAME {w}x{} -> {p} hash={:016x}", h.min(1024), fnv64(&img));
        // Texture: swizzled decoding and linear control.
        let (tw, th, tex, miss) = decode_texture(&gs, gs.regs[0x06 + c]);
        let lin = decode_texture_linear(&gs, gs.regs[0x06 + c]);
        let p = format!("{out}/tex0_ctx{}_psm{:02x}.png", c + 1, t.psm);
        write_png(&p, tw, th, &tex)?;
        write_png(&format!("{out}/tex0_ctx{}_linear.png", c + 1), tw, th, &lin)?;
        println!(
            "        texture {tw}x{th} psm=0x{:x} cpsm=0x{:x}: missing texels={miss}/{} swizzle roughness={:.1} linear={:.1} -> {p}",
            t.psm, t.cpsm, tw * th, roughness(&tex, tw, th), roughness(&lin, tw, th)
        );
        // Raw indices in grayscale (independent of the CLUT): swizzle versus linear.
        if matches!(t.psm, 19 | 20 | 27 | 36 | 44) {
            let (tw, th) = (1usize << t.tw, 1usize << t.th);
            let k = if t.psm == 19 { 1 } else { 17 };
            let mut gs_sw = vec![0u8; tw * th * 3];
            let mut gs_li = vec![0u8; tw * th * 3];
            for y in 0..th {
                for x in 0..tw {
                    let i = (y * tw + x) * 3;
                    let a = elem_index(t.psm, t.tbp, t.tbw, x, y).map(|e| gs.local.read_elem(t.psm, e)).unwrap_or(0) as u8;
                    let b = crate::gs_mem::linear_index(t.psm, t.tbp, t.tbw, x, y).map(|e| gs.local.read_elem(t.psm, e)).unwrap_or(0) as u8;
                    gs_sw[i..i + 3].fill(a.wrapping_mul(k));
                    gs_li[i..i + 3].fill(b.wrapping_mul(k));
                }
            }
            write_png(&format!("{out}/tex0_ctx{}_index.png", c + 1), tw, th, &gs_sw)?;
            println!(
                "        raw indices (without CLUT): swizzle roughness={:.1} linear={:.1}",
                roughness(&gs_sw, tw, th),
                roughness(&gs_li, tw, th)
            );
        }
        // CLUT cross-check: generic path (elem_index + CSM1) against the PCSX2 tables.
        if matches!(t.psm, 19 | 20 | 27 | 36 | 44) && t.cpsm == 0 {
            let eight = matches!(t.psm, 19 | 27);
            let n = if eight { 256 } else { 16 };
            let diff = (0..n)
                .filter(|&i| gs.local.clut_entry(&t, gs.regs[0x3b], i) != Some(gs.local.clut32_table(t.cbp, i, eight)))
                .count();
            println!("        CLUT32 cbp={}: {n} entries, generic/PCSX2 table gap = {diff}", t.cbp);
        }
    }
    if let Some(d) = &dump {
        let (dispfb1, display1, dispfb2, display2, pmode) = (d.priv_reg(0x70), d.priv_reg(0x80), d.priv_reg(0x90), d.priv_reg(0xa0), d.priv_reg(0));
        println!("  PMODE=0x{pmode:x} DISPFB1=0x{dispfb1:x} DISPLAY1=0x{display1:x} DISPFB2=0x{dispfb2:x} DISPLAY2=0x{display2:x}");
        for (i, (fb, dp)) in [(dispfb1, display1), (dispfb2, display2)].iter().enumerate() {
            let (w, h, img) = display_image(&gs.local, *fb, *dp);
            let p = format!("{out}/display{}.png", i + 1);
            write_png(&p, w, h, &img)?;
            println!("  display {}: {w}x{h} fbp={} -> {p}", i + 1, bits(*fb, 0, 9));
            if let Some((sw, sh, shot)) = &d.shot {
                let sc = scale_nearest(&img, w, h, *sw, *sh);
                let (mad, psnr, close) = compare_rgb(&sc, shot);
                println!("    against PCSX2 capture {sw}x{sh}: mean gap={mad:.2} PSNR={psnr:.2} dB, pixels within ±16 = {close:.1} %");
            }
        }
        if let Some((sw, sh, shot)) = &d.shot {
            write_png(&format!("{out}/capture_pcsx2.png"), *sw, *sh, shot)?;
        }
    }
    Ok(())
}

/// Replays an uncompressed PCSX2 GSdump: initial VRAM from the state,
/// transfer packets -> rendering, PPM/PNG output at each VSync.
/// Format: magic 0xFFFFFFFF, header_size, header (state_version, state_size, ...),
/// GS state (state_size bytes, 4 MiB VRAM at the end), registers (8192 B), packets.
/// Measurements: comparison of the displayed image (DISPFB) with the PCSX2 capture of the
/// dump and with the initial image of the VRAM; validation of the IMAGE transfers (pixels
/// identical to the initial VRAM, swizzled versus linear addressing).
pub fn replay_gsdump(path: &str, out_dir: &str) -> std::io::Result<()> {
    let dump = GsDump::open(path)?;
    let d = &dump.data;
    let u32le = |o: usize| u32::from_le_bytes([d[o], d[o + 1], d[o + 2], d[o + 3]]);
    std::fs::create_dir_all(out_dir)?;
    let mut gs = gs_from_state(&d[dump.freeze..dump.freeze + dump.state_size]);
    let max_frames: u32 = std::env::var("FFX_GSREPLAY_FRAMES").ok().and_then(|v| v.parse().ok()).unwrap_or(u32::MAX);
    eprintln!("GSREPLAY PRIM initial=0x{:x} packets@0x{:x}", gs.regs[0], dump.regs_off + 8192);
    let mut dispfb = dump.priv_reg(0x70);
    let mut display = dump.priv_reg(0x80);
    let pmode = dump.priv_reg(0);
    // PMODE: EN1 bit 0, EN2 bit 1; take the active circuit (2 first if alone).
    if pmode & 1 == 0 && pmode & 2 != 0 {
        dispfb = dump.priv_reg(0x90);
        display = dump.priv_reg(0xa0);
    }
    let (w0, h0, initial) = display_image(&gs.local, dispfb, display);
    write_png(&format!("{out_dir}/initial.png"), w0, h0, &initial)?;
    if let Some((sw, sh, shot)) = &dump.shot {
        write_png(&format!("{out_dir}/capture_pcsx2.png"), *sw, *sh, shot)?;
    }
    let mut p = dump.regs_off + 8192;
    let mut frame = 0u32;
    let mut transfers = 0u64;
    let mut unaligned = 0u64;
    while p < d.len() && frame < max_frames {
        match d[p] {
            0 => {
                let size = u32le(p + 2) as usize;
                let data = &d[p + 6..p + 6 + size];
                let q: Vec<u128> = data
                    .chunks_exact(16)
                    .map(|c| u128::from_le_bytes(c.try_into().unwrap()))
                    .collect();
                gs.feed(&q, 3);
                if gs.pending_loops() != 0 {
                    unaligned += 1;
                }
                transfers += 1;
                p += 6 + size;
            }
            1 => {
                gs.refresh_fb();
                write_ppm(&gs.fb, &format!("{out_dir}/frame_{frame:03}.ppm"))?;
                // Drawn image: main target (last wide FRAME), height of the display.
                // (DISPFB points to the buffer of the previous frame, double buffering.)
                let mf = gs.main_frame;
                let (w, h) = ((bits(mf, 16, 6) as usize * 64).max(64), h0);
                let img = gs.read_surface(bits(mf, 0, 9) as u32 * 32, bits(mf, 16, 6) as u32, bits(mf, 24, 6) as u8, w, h);
                let (dw, dh, disp) = display_image(&gs.local, dispfb, display);
                write_png(&format!("{out_dir}/display_{frame:03}.png"), dw, dh, &disp)?;
                let png = format!("{out_dir}/frame_{frame:03}.png");
                write_png(&png, w, h, &img)?;
                eprintln!(
                    "GSREPLAY vsync #{frame} unaligned_packets={unaligned} transfers={transfers} prims={} tme={} types={:?} prim_writes={:?} prim_tags(PRE)={:?} pixels={} missing_texels={} host_px={} clut_loaded/ignored={:?}",
                    gs.stat_prims, gs.stat_tme, gs.stat_by_prim, gs.prim_writes, gs.prim_tag_writes, gs.stat_pixels, gs.stat_texels_missing, gs.local.stat_host_pixels, gs.stat_clut_loads
                );
                let miss: Vec<String> = (0..64).filter(|&i| gs.stat_missing_by_psm[i] > 0).map(|i| format!("psm{i:02x}:{}", gs.stat_missing_by_psm[i])).collect();
                let tp: Vec<String> = (0..64).filter(|&i| gs.stat_tex_prims_by_psm[i] > 0).map(|i| format!("psm{i:02x}:{}", gs.stat_tex_prims_by_psm[i])).collect();
                eprintln!("  textured prims per PSM {tp:?}; missing texels per PSM {miss:?}");
                let tg: Vec<String> = gs.stat_targets.iter().map(|((fbp, psm), n)| format!("fbp{fbp}/psm{psm:x}:{n}")).collect();
                eprintln!("  FRAME targets {tg:?}");
                if frame == 0 {
                    let c: Vec<String> = (0..64)
                        .filter(|&i| gs.local.trx_by_psm[i] > 0)
                        .map(|i| {
                            let s = gs.local.cmp_by_psm[i];
                            format!("psm{i:02x}: transfers={} identical={} different={} linear_identical={}", gs.local.trx_by_psm[i], s[0], s[1], s[2])
                        })
                        .collect();
                    eprintln!("  IMAGE validation against initial VRAM: {c:?}");
                }
                let (mad, psnr, close) = compare_rgb(&img, &initial);
                eprintln!("  {png} {w}x{h} hash={:016x}; against the initial VRAM image: gap={mad:.2} PSNR={psnr:.2} dB ±16={close:.1} %", fnv64(&img));
                if let Some((sw, sh, shot)) = &dump.shot {
                    let (y0, y1, mad, psnr, close) = compare_to_capture(&img, w, h, shot, *sw, *sh);
                    eprintln!("  against PCSX2 capture (useful band lines {y0}-{y1}, scaled {w}x{h} -> {sw}x{}): gap={mad:.2} PSNR={psnr:.2} dB ±16={close:.1} %", y1 - y0 + 1);
                    let sc = scale_nearest(&img, w, h, *sw, y1 - y0 + 1);
                    let mut full = vec![0u8; sw * sh * 3];
                    full[y0 * sw * 3..(y1 + 1) * sw * 3].copy_from_slice(&sc);
                    write_png(&format!("{out_dir}/frame_{frame:03}_640x480.png"), *sw, *sh, &full)?;
                }
                frame += 1;
                p += 2;
            }
            2 => p += 5 + u32le(p + 1) as usize,
            3 => {
                // Privileged registers: follow DISPFB/DISPLAY.
                let r = |o: usize| u64::from_le_bytes(d[p + 1 + o..p + 9 + o].try_into().unwrap());
                let pm = r(0);
                if pm & 1 == 0 && pm & 2 != 0 {
                    dispfb = r(0x90);
                    display = r(0xa0);
                } else {
                    dispfb = r(0x70);
                    display = r(0x80);
                }
                p += 1 + 8192;
            }
            t => return Err(std::io::Error::other(format!("unknown packet type {t} @0x{p:x}"))),
        }
    }
    Ok(())
}

// --------------------------------------------------------------- snapshot
//
// Full serialization of the GS state for `Ctx::snapshot_save`/`snapshot_load`.
// The format (order of the fields, sizes) is described in `src/snapshot.rs`;
// `snap_read` is the exact mirror of `snap_write`.

impl Vertex {
    fn snap_write(&self, w: &mut crate::snapshot::W) {
        w.f64(self.x);
        w.f64(self.y);
        w.f64(self.z);
        w.f32(self.r);
        w.f32(self.g);
        w.f32(self.b);
        w.f32(self.a);
        w.f32(self.s);
        w.f32(self.t);
        w.f32(self.q);
        w.f32(self.u);
        w.f32(self.v);
    }

    fn snap_read(r: &mut crate::snapshot::R) -> std::io::Result<Vertex> {
        Ok(Vertex {
            x: r.f64()?,
            y: r.f64()?,
            z: r.f64()?,
            r: r.f32()?,
            g: r.f32()?,
            b: r.f32()?,
            a: r.f32()?,
            s: r.f32()?,
            t: r.f32()?,
            q: r.f32()?,
            u: r.f32()?,
            v: r.f32()?,
        })
    }
}

impl Gs {
    /// Writes the full state of the GS (registers, GIF parser per path, VRAM).
    pub fn snap_write(&self, w: &mut crate::snapshot::W) {
        self.snap_write_front(w, None)
    }

    /// `snap_write`, with the state of the GS rendering front (GS-LIGHT) in place of
    /// the geometry, the registers, the CLUT, the VRAM and the transfer in
    /// progress, which the software GS does not keep up to date in this mode.
    pub fn snap_write_front(&self, w: &mut crate::snapshot::W, f: Option<&crate::frontend::StateGsFront>) {
        // Current parser state (active path) and current geometry.
        w.u8(self.cur_path);
        w.usize(self.active_path);
        match f {
            Some(f) => {
                w.u8(f.prim_type);
                w.bytes(&f.color);
                w.f32(f.st.0);
                w.f32(f.st.1);
                w.f32(f.q);
                w.f32(f.uv.0);
                w.f32(f.uv.1);
            }
            None => {
                w.u8(self.prim_type);
                w.bytes(&self.color);
                w.f32(self.st.0);
                w.f32(self.st.1);
                w.f32(self.q);
                w.f32(self.uv.0);
                w.f32(self.uv.1);
            }
        }
        w.u64(self.cur_tag);
        // GS registers (A+D and the fast paths share this bank).
        match f {
            Some(f) => {
                for r in f.regs.iter() {
                    w.u64(*r);
                }
            }
            None => {
                for r in self.regs.iter() {
                    w.u64(*r);
                }
            }
        }
        // Independent parser states per path (XGKICK / VIF1 DIRECT / DMA GIF).
        for s in self.path_states.iter() {
            w.u32(s.loops_left);
            w.u8(s.flg);
            w.u32(s.nreg);
            w.u64(s.regs);
            w.u32(s.reg_pos);
            w.u64(s.tag);
        }
        w.u32(self.loops_left);
        w.u8(self.gif_flg);
        w.u32(self.gif_nreg);
        w.u64(self.gif_regs);
        w.u32(self.gif_reg_pos);
        if let Some(f) = f {
            w.usize(f.green.len());
            for (x, y, z, a) in f.green.iter() {
                Vertex { x: *x, y: *y, z: *z, r: a[0], g: a[1], b: a[2], a: a[3], s: a[4], t: a[5], q: a[6], u: a[7], v: a[8] }
                    .snap_write(w);
            }
            for c in f.clut.iter() {
                w.u32(*c);
            }
            w.u32(f.cbp01[0]);
            w.u32(f.cbp01[1]);
            w.bytes(&f.vm);
            let t = &f.trx;
            w.u32(t.0);
            w.u32(t.1);
            w.u8(t.2);
            w.usize(t.3);
            w.usize(t.4);
            w.usize(t.5);
            w.usize(t.6);
            w.usize(t.7);
            w.bool(t.8);
            w.blob(&t.9);
        } else {
        // Pending vertices (strips/fans).
        w.usize(self.green.len());
        for v in self.green.iter() {
            v.snap_write(w);
        }
        // CLUT and CBP pointers.
        for c in self.clut.iter() {
            w.u32(*c);
        }
        w.u32(self.cbp01[0]);
        w.u32(self.cbp01[1]);
        // Local memory (VRAM) and host-to-local transfer in progress.
        w.bytes(&self.local.vm);
        let t = &self.local.trx;
        w.u32(t.dbp);
        w.u32(t.dbw);
        w.u8(t.dpsm);
        w.usize(t.dsax);
        w.usize(t.dsay);
        w.usize(t.rrw);
        w.usize(t.rrh);
        w.usize(t.done);
        w.bool(t.armed);
        w.blob(t.pending_bytes());
        }
        w.u64(self.local.stat_host_pixels);
        for a in self.local.cmp_by_psm.iter() {
            for x in a.iter() {
                w.u64(*x);
            }
        }
        for x in self.local.trx_by_psm.iter() {
            w.u64(*x);
        }
        // Derived RGB framebuffer (keeps the dumps identical after resume).
        w.bytes(&self.fb);
        w.bool(self.dirty);
        // Statistics.
        w.u64(self.stat_prims);
        w.u64(self.stat_kicks);
        w.u64(self.stat_texels_missing);
        for x in self.stat_missing_by_psm.iter() {
            w.u64(*x);
        }
        for x in self.stat_tex_prims_by_psm.iter() {
            w.u64(*x);
        }
        for x in self.stat_by_prim.iter() {
            w.u64(*x);
        }
        w.u64(self.stat_tme);
        for x in self.prim_writes.iter() {
            w.u64(*x);
        }
        for x in self.prim_tag_writes.iter() {
            w.u64(*x);
        }
        w.u64(self.stat_pixels);
        w.u64(self.stat_rgba_total);
        w.u64(self.stat_rgba_zero);
        for x in self.stat_rgba_sum.iter() {
            w.u64(*x);
        }
        w.usize(self.stat_targets.len());
        for ((fbp, psm), n) in self.stat_targets.iter() {
            w.u32(*fbp);
            w.u8(*psm);
            w.u64(*n);
        }
        w.u64(self.main_frame);
        w.u32(self.frames_written);
        w.u64(self.chains);
        w.u64(self.stat_clut_loads[0]);
        w.u64(self.stat_clut_loads[1]);
        // Circular log of GIF events.
        w.usize(self.evq.len());
        for (p, a, v) in self.evq.iter() {
            w.u8(*p);
            w.u64(*a);
            w.u64(*v);
        }
        w.bool(self.evq_dumped);
        // Execution parameters taken from the environment.
        w.opt_str(self.out_dir.as_deref());
        w.u32(self.max_frames);
        w.u32(self.dbg_left);
        w.u64(self.every);
        match self.exp_disp {
            Some((a, b, c)) => {
                w.bool(true);
                w.u64(a);
                w.u64(b);
                w.u64(c);
            }
            None => w.bool(false),
        }
        // State of the block transfer (end of block: snapshot compatibility).
        w.bool(self.local.trx.block_fast);
        w.blob(&self.local.trx.block_src);
        w.usize(self.local.trx.block_index);
    }

    /// Reads a state written by [`Gs::snap_write`].
    pub fn snap_read(&mut self, r: &mut crate::snapshot::R) -> std::io::Result<()> {
        self.cur_path = r.u8()?;
        self.active_path = r.usize()?;
        self.prim_type = r.u8()?;
        self.color.copy_from_slice(r.bytes(4)?);
        self.st = (r.f32()?, r.f32()?);
        self.q = r.f32()?;
        self.uv = (r.f32()?, r.f32()?);
        self.cur_tag = r.u64()?;
        for v in self.regs.iter_mut() {
            *v = r.u64()?;
        }
        for s in self.path_states.iter_mut() {
            s.loops_left = r.u32()?;
            s.flg = r.u8()?;
            s.nreg = r.u32()?;
            s.regs = r.u64()?;
            s.reg_pos = r.u32()?;
            s.tag = r.u64()?;
        }
        self.loops_left = r.u32()?;
        self.gif_flg = r.u8()?;
        self.gif_nreg = r.u32()?;
        self.gif_regs = r.u64()?;
        self.gif_reg_pos = r.u32()?;
        let n = r.usize()?;
        self.green.clear();
        for _ in 0..n {
            self.green.push(Vertex::snap_read(r)?);
        }
        for c in self.clut.iter_mut() {
            *c = r.u32()?;
        }
        self.cbp01[0] = r.u32()?;
        self.cbp01[1] = r.u32()?;
        let vm = r.bytes(self.local.vm.len())?;
        self.local.vm.copy_from_slice(vm);
        self.local.trx.dbp = r.u32()?;
        self.local.trx.dbw = r.u32()?;
        self.local.trx.dpsm = r.u8()?;
        self.local.trx.dsax = r.usize()?;
        self.local.trx.dsay = r.usize()?;
        self.local.trx.rrw = r.usize()?;
        self.local.trx.rrh = r.usize()?;
        self.local.trx.done = r.usize()?;
        self.local.trx.armed = r.bool()?;
        let p = r.blob()?.to_vec();
        self.local.trx.set_pending(p);
        self.local.stat_host_pixels = r.u64()?;
        for a in self.local.cmp_by_psm.iter_mut() {
            for x in a.iter_mut() {
                *x = r.u64()?;
            }
        }
        for x in self.local.trx_by_psm.iter_mut() {
            *x = r.u64()?;
        }
        let fb = r.bytes(self.fb.len())?;
        self.fb.copy_from_slice(fb);
        self.dirty = r.bool()?;
        self.stat_prims = r.u64()?;
        self.stat_kicks = r.u64()?;
        self.stat_texels_missing = r.u64()?;
        for x in self.stat_missing_by_psm.iter_mut() {
            *x = r.u64()?;
        }
        for x in self.stat_tex_prims_by_psm.iter_mut() {
            *x = r.u64()?;
        }
        for x in self.stat_by_prim.iter_mut() {
            *x = r.u64()?;
        }
        self.stat_tme = r.u64()?;
        for x in self.prim_writes.iter_mut() {
            *x = r.u64()?;
        }
        for x in self.prim_tag_writes.iter_mut() {
            *x = r.u64()?;
        }
        self.stat_pixels = r.u64()?;
        self.stat_rgba_total = r.u64()?;
        self.stat_rgba_zero = r.u64()?;
        for x in self.stat_rgba_sum.iter_mut() {
            *x = r.u64()?;
        }
        let n = r.usize()?;
        self.stat_targets.clear();
        for _ in 0..n {
            let k = (r.u32()?, r.u8()?);
            let v = r.u64()?;
            self.stat_targets.insert(k, v);
        }
        self.main_frame = r.u64()?;
        self.frames_written = r.u32()?;
        self.chains = r.u64()?;
        self.stat_clut_loads[0] = r.u64()?;
        self.stat_clut_loads[1] = r.u64()?;
        let n = r.usize()?;
        self.evq.clear();
        for _ in 0..n {
            let p = r.u8()?;
            let a = r.u64()?;
            let v = r.u64()?;
            self.evq.push_back((p, a, v));
        }
        self.evq_dumped = r.bool()?;
        self.out_dir = r.opt_str()?;
        self.max_frames = r.u32()?;
        self.dbg_left = r.u32()?;
        self.every = r.u64()?;
        self.exp_disp = if r.bool()? {
            Some((r.u64()?, r.u64()?, r.u64()?))
        } else {
            None
        };
        // Block-transfer state: fields added AT THE END of the block so that
        // earlier snapshots (snap1390, etc.) remain readable.
        if r.remaining() >= 17 {
            self.local.trx.block_fast = r.bool()?;
            self.local.trx.block_src = r.blob()?.to_vec();
            self.local.trx.block_index = r.usize()?;
        } else {
            self.local.trx.block_fast = false;
            self.local.trx.block_src.clear();
            self.local.trx.block_index = 0;
        }
        Ok(())
    }
}

#[cfg(test)]
mod read_surface_tests {
    use super::*;
    use std::time::Instant;

    /// Old loop of `read_surface`: addressing `Surf::idx`, conversion `unpack_color`
    /// pixel by pixel. Serves as the reference.
    fn read_surface_ref(m: &LocalMem, bp: u32, bw: u32, psm: u8, w: usize, h: usize) -> Vec<u8> {
        let mut out = vec![0u8; w * h * 3];
        if let Some(s) = Surf::new(psm, bp, bw) {
            for y in 0..h {
                for x in 0..w {
                    let c = unpack_color(psm, m.read_elem(psm, s.idx(x, y)));
                    let i = (y * w + x) * 3;
                    out[i] = c[0] as u8;
                    out[i + 1] = c[1] as u8;
                    out[i + 2] = c[2] as u8;
                }
            }
        }
        out
    }

    fn fill_random(m: &mut LocalMem, s: &mut u64) {
        for c in m.vm.chunks_exact_mut(8) {
            *s ^= *s << 13;
            *s ^= *s >> 7;
            *s ^= *s << 17;
            c.copy_from_slice(&s.to_le_bytes());
        }
    }

    #[test]
    fn read_surface_matches_ref() {
        const PSMS: &[u8] = &[0, 1, 2, 10, 19, 20, 27, 36, 44, 48, 49, 50, 58, 3, 63, 24];
        let mut s = 0x2545_f491_4f6c_dd1du64;
        for iter in 0..200 {
            let mut m = LocalMem::new();
            fill_random(&mut m, &mut s);
            let psm = PSMS[(iter * 7 + (s as usize % 3)) % PSMS.len()];
            let bp = (s % 0x4000) as u32;
            let bw = ((s >> 20) % 64) as u32;
            let w = ((s >> 30) % 200) as usize;
            let h = ((s >> 40) % 150) as usize;
            s = s.rotate_left(17) ^ 0x9e37_79b9;
            let a = read_surface(&m, bp, bw, psm, w, h);
            let b = read_surface_ref(&m, bp, bw, psm, w, h);
            assert!(a == b, "iter={iter} psm={psm} bp={bp} bw={bw} w={w} h={h}");
        }
    }

    /// Micro-benchmark : `cargo test -p ps2-rt --release -- --ignored --nocapture bench_read_surface`.
    #[test]
    #[ignore]
    fn bench_read_surface() {
        let mut s = 42u64;
        let mut m = LocalMem::new();
        fill_random(&mut m, &mut s);
        for psm in [0u8, 2] {
            let reps = 20;
            let t = Instant::now();
            let mut r = Vec::new();
            for _ in 0..reps {
                r = read_surface_ref(&m, 0, 16, psm, 640, 512);
            }
            let tr = t.elapsed();
            let t = Instant::now();
            let mut n = Vec::new();
            for _ in 0..reps {
                n = read_surface(&m, 0, 16, psm, 640, 512);
            }
            let tn = t.elapsed();
            assert!(r == n);
            eprintln!("read_surface psm={psm:>2} 640x512 x{reps}: before {tr:?}, after {tn:?}");
        }
    }
}

#[cfg(test)]
mod light_weight_tests {
    use super::*;

    /// Builds a GIF tag: `nloop` data, format `flg`, `nreg` registers
    /// (list `regs`), possibly PRE. Inputs/outputs: see `feed_qword`.
    fn tag(nloop: u32, flg: u8, nreg: u32, regs: u64, pre: bool) -> u128 {
        let lo = (nloop as u64)
            | ((pre as u64) << 46)
            | ((flg as u64) << 58)
            | (((if nreg == 0 { 16 } else { nreg }) as u64) << 60);
        (regs as u128) << 64 | lo as u128
    }

    /// The light parser must stay aligned with the full parser, quadword by
    /// quadword, otherwise the IMAGE data would be taken for registers.
    #[test]
    fn light_weight_parser_rest_aligned() {
        let mut stream_value = Vec::new();
        stream_value.push(tag(2, 0, 1, 0x0e, false));
        stream_value.push(0x0500_0000_0000_1234u128 | (0x05u128 << 64)); // A+D XYZ2
        stream_value.push(0u128 | (0x53u128 << 64)); // A+D TRXDIR
        stream_value.push(tag(3, 1, 2, 0x0006_0007, false)); // REGLIST
        stream_value.push(0x1111_1111_2222_2222u128);
        stream_value.push(tag(2, 2, 0, 0, false)); // IMAGE
        stream_value.push(0xdead_beef_cafe_babeu128);
        stream_value.push(0x0123_4567_89ab_cdefu128);
        stream_value.push(tag(1, 0, 1, 0x0e, true)); // tag with PRE
        stream_value.push(0u128 | (0x53u128 << 64));

        let mut complete = Gs::new();
        let mut light_weight = Gs::new();
        for (i, &q) in stream_value.iter().enumerate() {
            complete.feed_qword(q);
            light_weight.feed_qword_light_weight(q);
            let a = (&complete.loops_left, &complete.gif_flg, &complete.gif_nreg,
                     &complete.gif_regs, &complete.gif_reg_pos, &complete.cur_tag);
            let b = (&light_weight.loops_left, &light_weight.gif_flg, &light_weight.gif_nreg,
                     &light_weight.gif_regs, &light_weight.gif_reg_pos, &light_weight.cur_tag);
            assert_eq!(a, b, "misaligned at qword {i}");
        }
    }

    /// Simple A+D quadword (64-bit datum, register address in bits 64-71).
    fn ad(addr: u8, data: u64) -> u128 {
        data as u128 | ((addr as u128) << 64)
    }

    /// The IMAGE data must not touch the CPU VRAM in light mode, whereas the
    /// full path writes it (via `local.trx_push`). The transfer is armed beforehand in
    /// both paths (BITBLTBUF/TRXREG/TRXDIR).
    #[test]
    fn light_weight_skip_image_vram() {
        let arme = [
            tag(1, 0, 1, 0x0e, false), ad(0x50, 1 << 48), // BITBLTBUF : DBW=1, PSMCT32
            tag(1, 0, 1, 0x0e, false), ad(0x51, 0),       // TRXPOS : 0,0
            tag(1, 0, 1, 0x0e, false), ad(0x52, 2 | (1 << 32)), // TRXREG : 2x1
            tag(1, 0, 1, 0x0e, false), ad(0x53, 0),       // TRXDIR : HOST->LOCAL
        ];
        let image = [
            tag(2, 2, 0, 0, false), 0x1122_3344_5566_7788u128, 0x99aa_bbcc_ddee_ff00u128,
        ];
        let mut complete = Gs::new();
        let mut light_weight = Gs::new();
        for &q in arme.iter().chain(image.iter()) {
            complete.feed_qword(q);
            light_weight.feed_qword_light_weight(q);
        }
        assert!(complete.local.trx.done > 0, "the full transfer must write pixels");
        assert!(!light_weight.local.trx.armed, "light mode must not arm the CPU VRAM");
        assert_eq!(light_weight.local.trx.done, 0);
        let write_complete = complete.local.vm.iter().any(|&v| v != 0);
        assert!(write_complete, "the full path must write the VRAM");
        assert!(
            light_weight.local.vm.iter().all(|&v| v == 0),
            "light mode must not write the CPU VRAM"
        );
    }

    /// An A+D on an observable register (TRXDIR) is kept, without arming
    /// a transfer nor writing a pixel; the other registers are ignored.
    #[test]
    fn light_weight_keep_registers_observable() {
        for &(addr, expected) in &[(0x53u8, 1u64), (0x50, 0xdead_beef), (0x51, 0x1234), (0x60, 42)] {
            let mut light_weight = Gs::new();
            light_weight.feed_qword_light_weight(tag(1, 0, 1, 0x0e, false));
            light_weight.feed_qword_light_weight(ad(addr, expected));
            assert_eq!(light_weight.regs[addr as usize], expected);
            assert!(!light_weight.local.trx.armed, "TRXDIR must not arm the CPU transfer");
            assert!(light_weight.local.vm.iter().all(|&v| v == 0));
        }
        // A non-observable register (FRAME=0x4c) must not be modified.
        let mut light_weight = Gs::new();
        let frame_before = light_weight.regs[0x4c];
        light_weight.feed_qword_light_weight(tag(1, 0, 1, 0x0e, false));
        light_weight.feed_qword_light_weight(ad(0x4c, 0x1234));
        assert_eq!(light_weight.regs[0x4c], frame_before);
    }

    /// Light mode must not call `vertex_kick` for any vertex form
    /// (PACKED XYZ2 and A+D XYZ2), unlike the full path.
    #[test]
    fn light_weight_skip_vertex_kick() {
        let stream_value = [
            tag(1, 0, 1, 0x05, false), // PACKED XYZ2
            0x0001_0002_0000_0003u128,
            tag(1, 0, 1, 0x0e, false), // A+D XYZ2
            0x0004_0005_0000_0006u128 | (0x05u128 << 64),
        ];
        let mut complete = Gs::new();
        let mut light_weight = Gs::new();
        for &q in &stream_value {
            complete.feed_qword(q);
            light_weight.feed_qword_light_weight(q);
        }
        assert!(complete.stat_kicks > 0, "the full path must process vertices");
        assert_eq!(light_weight.stat_kicks, 0, "light mode must not rasterize");
        assert_eq!(light_weight.stat_prims, 0);
    }

    /// The VRAM→EE fallback: XDIR=1 carries no data in both paths (never
    /// implemented). Light mode only keeps the value of the register.
    #[test]
    fn light_weight_trxdir_local_host_without_datum() {
        let mut light_weight = Gs::new();
        light_weight.feed_qword_light_weight(tag(1, 0, 1, 0x0e, false));
        light_weight.feed_qword_light_weight(1u128 | (0x53u128 << 64)); // TRXDIR = LOCAL->HOST
        assert_eq!(light_weight.regs[0x53], 1);
        assert!(!light_weight.local.trx.armed);
        assert_eq!(light_weight.local.trx.done, 0);
    }
    /// Micro-bench (dev, ignored by default): relative cost of full decoding
    /// against light decoding on a synthetic GIF stream dominated by the
    /// IMAGE transfers and the vertices. Run:
    /// `cargo test -p ps2-rt --lib leger_bench --offline -j2 -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn light_weight_bench_decoding() {
        let mut stream_value = Vec::new();
        for _ in 0..400 {
            // An IMAGE packet of 16 quadwords (typical texture upload).
            stream_value.push(tag(16, 2, 0, 0, false));
            for i in 0..16u128 {
                stream_value.push(0x1111_2222_3333_4444u128 ^ (i << 61));
            }
            // A PACKED packet of 8 XYZ2 vertices.
            stream_value.push(tag(8, 0, 1, 0x05, false));
            for i in 0..8u128 {
                stream_value.push(0x0100_0200_0000_0300u128 ^ (i << 40));
            }
        }
        let mut complete = Gs::new();
        let t0 = std::time::Instant::now();
        for &q in &stream_value {
            complete.feed_qword(std::hint::black_box(q));
        }
        let ns_complete = t0.elapsed().as_nanos() as f64 / stream_value.len() as f64;
        let mut light_weight = Gs::new();
        let t0 = std::time::Instant::now();
        for &q in &stream_value {
            light_weight.feed_qword_light_weight(std::hint::black_box(q));
        }
        let ns_light_weight = t0.elapsed().as_nanos() as f64 / stream_value.len() as f64;
        eprintln!(
            "GS-LIGHT-BENCH {} qwords: full {:.1} ns/qw, light {:.1} ns/qw ({:.1}x)",
            stream_value.len(), ns_complete, ns_light_weight, ns_complete / ns_light_weight.max(1.0)
        );
        assert!(light_weight.loops_left == complete.loops_left);
    }

    /// perf3 — synthetic GIF stream representative of an image of the camp
    /// (proportions measured in bench-b40nat.log: about 48.5 k IMAGE quadwords
    /// and about 74 k PACKED quadwords per image, 776 KB of transfers per image).
    /// One block = arming of a CT32 256x16 transfer + 1024 IMAGE quadwords
    /// + an indexed PSMT8 TEX0 (triggers clut_control) + triangle PRIM +
    /// 100 PACKED ST/RGBAQ/XYZF2 triangles (900 quadwords).
    fn stream_perf3(image: bool, packed: bool) -> Vec<u128> {
        let mut stream_value = Vec::new();
        if image {
            stream_value.push(tag(1, 0, 1, 0x0e, false));
            stream_value.push(ad(0x50, (1024u64 << 32) | (8u64 << 48))); // BITBLTBUF DBP=1024 DBW=8 PSM=CT32
            stream_value.push(tag(1, 0, 1, 0x0e, false));
            stream_value.push(ad(0x51, 0)); // TRXPOS 0,0
            stream_value.push(tag(1, 0, 1, 0x0e, false));
            stream_value.push(ad(0x52, 256 | (16u64 << 32))); // TRXREG 256x16
            stream_value.push(tag(1, 0, 1, 0x0e, false));
            stream_value.push(ad(0x53, 0)); // TRXDIR host->local
            stream_value.push(tag(1024, 2, 0, 0, false));
            for i in 0..1024u128 {
                stream_value.push(0x1122_3344_5566_7788u128 ^ (i.wrapping_mul(0x9e37_79b9_7f4a_7c15)));
            }
        }
        if packed {
            // TEX0 PSMT8 tbp=15360 tbw=8 256x256, CBP=12000, CLD=1 (CLUT load).
            let tex0: u64 = 15360 | (8 << 14) | (19 << 20) | (8 << 26) | (8 << 30) | (12000 << 37) | (1 << 61);
            stream_value.push(tag(1, 0, 1, 0x0e, false));
            stream_value.push(ad(0x06, tex0));
            stream_value.push(tag(1, 0, 1, 0x0e, false));
            stream_value.push(ad(0x00, 3 | (1 << 4))); // Textured triangle PRIM
            // PACKED: ST(2), RGBAQ(1), XYZF2(4) repeated. NLOOP counts the
            // repetitions of the list (3 registers = 1 vertex): 300 loops
            // for 100 triangles (900 quadwords below).
            stream_value.push(tag(300, 0, 3, 0x412, false));
            for t in 0..100u128 {
                for s in 0..3u128 {
                    stream_value.push(0x3f80_0000_3f80_0000u128 ^ ((t * 3 + s) << 40)); // ST
                    stream_value.push(0x3f80_0000_00ff_8040u128); // RGBAQ
                    // XYZF2: X,Y 12.4 low, Z bits 64+, ADC (bit 15 of w3) = 0.
                    stream_value.push(((0x1000u128 + t) << 64) | ((0x2000u128 + s * 0x100) << 32) | (0x800u128 + s));
                }
            }
        }
        stream_value
    }

    /// perf3 micro-bench (dev, ignored): breakdown of the extra cost of the FULL decoding
    /// (that of the ffx-gs thread when FFX_DL_CHARACTER_TEX=1 disables the light
    /// mode) against the light mode, raster off in both cases as in
    /// vk (FFX_GS_DRAW=0 set by ffx-play). Run:
    /// `cargo test -p ps2-rt --lib bench_perf3 --offline -j2 -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn bench_perf3_decode_complete_vs_light_weight() {
        // Outside the bench: the per-pixel trx stats (active in tests) would force the
        // scalar path; in production they are cut (FFX_TRX_STATS).
        crate::gs_mem::TEST_NO_STATS.store(true, std::sync::atomic::Ordering::Relaxed);
        // mode: 0 = full, 1 = light, 2 = light+capture (perf3, per block).
        let measurement = |name_value: &str, stream_value: &[u128], mode: u8| {
            let mut gs = Gs::new();
            gs.draw_on = false; // as FFX_GS_DRAW=0 in vk
            let t0 = std::time::Instant::now();
            if mode == 2 {
                gs.parse_light_weight_capture_block_with(stream_value, false);
            } else if mode == 3 {
                // Selective TRX forced: the bench stream is a large CT32 → skipped.
                gs.parse_light_weight_capture_block_with(stream_value, true);
            } else {
                for &q in stream_value {
                    if mode == 0 {
                        gs.feed_qword(std::hint::black_box(q));
                    } else {
                        gs.feed_qword_light_weight(std::hint::black_box(q));
                    }
                }
            }
            let ns = t0.elapsed().as_nanos() as f64;
            eprintln!(
                "PERF3-BENCH {name_value} {} : {:.1} ms ({:.1} ns/qw) prims={} trx_done={}",
                match mode { 0 => "complete", 1 => "light_weight  ", 2 => "capture", _ => "capt+sel" },
                ns / 1e6,
                ns / stream_value.len().max(1) as f64,
                gs.stat_prims,
                gs.local.trx.done
            );
            assert_eq!(gs.loops_left, 0, "stream {name_value} must end aligned");
        };
        let r = 300;
        let full_value: Vec<u128> = stream_perf3(true, true).iter().copied().cycle().take(stream_perf3(true, true).len() * r).collect();
        let img_block = stream_perf3(true, false); let img_only: Vec<u128> = img_block.iter().copied().cycle().take(img_block.len() * r).collect();
        let pack_block = stream_perf3(false, true); let pack_only: Vec<u128> = pack_block.iter().copied().cycle().take(pack_block.len() * r).collect();
        measurement("full   ", &full_value, 0);
        measurement("full   ", &full_value, 1);
        measurement("full   ", &full_value, 2);
        measurement("full   ", &full_value, 3);
        measurement("image   ", &img_only, 0);
        measurement("image   ", &img_only, 1);
        measurement("image   ", &img_only, 2);
        measurement("packed  ", &pack_only, 0);
        measurement("packed  ", &pack_only, 1);
        measurement("packed  ", &pack_only, 2);
        // trx_push at once (16 KB) against quadword by quadword: measures
        // the gain of a possible batching of the IMAGE runs in capture mode.
        {
            let block_value = stream_perf3(true, false); // armement (8 qw) + tag + 1024 qw
            let mut bytes_value = Vec::with_capacity(1024 * 16);
            for q in &block_value[9..] { bytes_value.extend_from_slice(&q.to_le_bytes()); }
            let mut gs = Gs::new();
            gs.draw_on = false;
            // Arming by gs_write (without going through the GIF parser): each
            // pass re-arms then pushes either 16 KB at once, or qw by qw.
            let arme = |gs: &mut Gs| {
                gs.gs_write(0x50, (1024u64 << 32) | (8u64 << 48));
                gs.gs_write(0x51, 0);
                gs.gs_write(0x52, 256 | (16u64 << 32));
                gs.gs_write(0x53, 0);
            };
            arme(&mut gs);
            eprintln!("PERF3-BENCH trx block_fast={} armed={}", gs.local.trx.block_fast, gs.local.trx.armed);
            let t0 = std::time::Instant::now();
            for _ in 0..r {
                arme(&mut gs);
                gs.local.trx_push(&bytes_value);
            }
            eprintln!("PERF3-BENCH trx &&16KB-at-once: {:.1} ms", t0.elapsed().as_secs_f64() * 1e3);
            let t0 = std::time::Instant::now();
            for _ in 0..r {
                arme(&mut gs);
                for q in &block_value[9..] { gs.local.trx_push(&q.to_le_bytes()); }
            }
            eprintln!("PERF3-BENCH trx &&qw-by-qw: {:.1} ms", t0.elapsed().as_secs_f64() * 1e3);
        }
        // Fingerprint only (pages of a T8 256x256 texture = 128 KB).
        {
            let mut gs = Gs::new();
            for v in gs.local.vm.iter_mut() { *v = 0x5a; }
            let t0 = std::time::Instant::now();
            let mut h = 0u64;
            for _ in 0..200 { h = h.wrapping_add(crate::gs_mem::fingerprint_pages(&gs.local.vm, 15360, 16)); }
            eprintln!("PERF3-BENCH fingerprint_pages x200: {:.1} ms (h={h})", t0.elapsed().as_secs_f64() * 1e3);
        }
        // Character capture: TEX0 repeated on the same image, then A/B alternation.
        let mut gs = Gs::new();
        gs.draw_on = false;
        let t = crate::gs_mem::TexState { tbp: 15360, tbw: 8, psm: 19, tw: 8, th: 8, cbp: 12000, cpsm: 0, csm: 0, csa: 0, ..Default::default() };
        for v in gs.local.vm.iter_mut() { *v = 0x5a; }
        let t0 = std::time::Instant::now();
        for _ in 0..200 { gs.capture_tex0_character(&t, true); }
        eprintln!("PERF3-BENCH capture same-image x200: {:.1} ms", t0.elapsed().as_secs_f64() * 1e3);
        // A/B alternation: only the 128 KB of the texture's pages change
        // (copy of precomputed patterns, outside the linearization timing).
        let pattern_a = vec![0xa5u8; 16 * 8192];
        let pattern_b = vec![0x3cu8; 16 * 8192];
        let start_data = 15360 * 256;
        let t0 = std::time::Instant::now();
        for i in 0..200 {
            let pattern = if i % 2 == 0 { &pattern_a } else { &pattern_b };
            gs.local.vm[start_data..start_data + pattern.len()].copy_from_slice(pattern);
            gs.capture_tex0_character(&t, true);
        }
        eprintln!("PERF3-BENCH capture A/B alternation x200: {:.1} ms", t0.elapsed().as_secs_f64() * 1e3);
        crate::gs_mem::TEST_NO_STATS.store(false, std::sync::atomic::Ordering::Relaxed);
    }

    /// perf3: matrix of the light+capture predicate (pure function).
    #[test]
    fn light_weight_capture_predicate() {
        // vk + capture + raster off (FFX_GS_DRAW=0 set by ffx-play): active.
        assert!(super::light_weight_capture_from(true, "vk", false, true, false, false));
        assert!(super::light_weight_capture_from(true, "gles", false, true, false, false));
        assert!(super::light_weight_capture_from(true, "null", true, true, false, false));
        // Without capture: classic light mode is enough, no selective.
        assert!(!super::light_weight_capture_from(false, "vk", false, true, false, false));
        // Compute: the CPU VRAM is not kept, capture already degraded there.
        assert!(!super::light_weight_capture_from(true, "compute", false, true, false, false));
        // CPU raster on, or comparison: never light.
        assert!(!super::light_weight_capture_from(true, "vk", false, true, true, false));
        assert!(!super::light_weight_capture_from(true, "vk", false, true, false, true));
        assert!(!super::light_weight_capture_from(true, "vk", false, false, false, false));
        assert!(!super::light_weight_capture_from(true, "soft", true, true, false, false));
    }

    /// perf3: matrix of the relevance of the transfers in selective mode.
    #[test]
    fn trx_pertinent_matrix() {
        // Indexed textures (PSMT8/T4...): always relevant, even large ones.
        assert!(super::trx_pertinent_from(19, 256, 256));
        assert!(super::trx_pertinent_from(20, 128, 128));
        assert!(super::trx_pertinent_from(44, 256, 256));
        // Large CT32 transfers (scenery, views): not relevant.
        assert!(!super::trx_pertinent_from(0, 256, 16));
        assert!(!super::trx_pertinent_from(0, 640, 448));
        // Small transfers (256-entry CLUT): relevant.
        assert!(super::trx_pertinent_from(0, 16, 16));
        assert!(super::trx_pertinent_from(2, 16, 16));
    }

    /// perf3: in forced selective mode, a large CT32 transfer does not write the CPU
    /// VRAM whereas a PSMT8 transfer (indexed texture) writes it as in full mode.
    #[test]
    fn trx_selective_big_skip_ct32_guard_indexed() {
        let mut stream_value: Vec<u128> = Vec::new();
        let arme = |stream_value: &mut Vec<u128>, dbp: u64, dpsm: u64, rrw: u64, rrh: u64, bytes_value: u128| {
            stream_value.push(tag(1, 0, 1, 0x0e, false));
            stream_value.push(ad(0x50, (dbp << 32) | (8u64 << 48) | (dpsm << 56)));
            stream_value.push(tag(1, 0, 1, 0x0e, false));
            stream_value.push(ad(0x51, 0));
            stream_value.push(tag(1, 0, 1, 0x0e, false));
            stream_value.push(ad(0x52, rrw | (rrh << 32)));
            stream_value.push(tag(1, 0, 1, 0x0e, false));
            stream_value.push(ad(0x53, 0));
            let n = (rrw * rrh / 4) as u32; // CT32 : 4 px/qw ; PSMT8 : 16 px/qw
            let n = if dpsm == 19 { (rrw * rrh / 16) as u32 } else { n };
            stream_value.push(tag(n, 2, 0, 0, false));
            for i in 0..n as u128 { stream_value.push(bytes_value ^ (i * 0x0101_0101_0101_0101)); }
        };
        arme(&mut stream_value, 1024, 0, 256, 16, 0x1122_3344_5566_7788); // large CT32
        arme(&mut stream_value, 15360, 19, 256, 16, 0xaabb_ccdd_eeff_0011); // PSMT8
        let mut complete = Gs::new();
        complete.draw_on = false;
        for &q in &stream_value { complete.feed_qword(q); }
        let mut selective = Gs::new();
        selective.draw_on = false;
        selective.parse_light_weight_capture_block_with(&stream_value, true);
        assert_eq!(selective.loops_left, 0);
        let zone_ct32 = 1024 * 256..1024 * 256 + 16 * 4096;
        assert!(complete.local.vm[zone_ct32.clone()].iter().any(|&b| b != 0), "full wrote the CT32");
        assert!(selective.local.vm[zone_ct32].iter().all(|&b| b == 0), "selective skips the large CT32");
        let zone_t8 = 15360 * 256..15360 * 256 + 8192;
        assert_eq!(complete.local.vm[zone_t8.clone()], selective.local.vm[zone_t8], "selective keeps the PSMT8");
        assert!(complete.local.vm[15360 * 256..15360 * 256 + 4096].iter().any(|&b| b != 0));
    }

    /// perf3: the light+capture decoder (per quadword AND per block) must
    /// produce the same CPU VRAM, the same CLUT, the same non-vertex registers
    /// and the same character capture as the full decoding, on a stream covering
    /// a CLUT IMAGE transfer + image transfer + TEXA + TEX0 + PACKED.
    #[test]
    fn light_weight_capture_equal_complete_on_capture() {
        // --- stream: CT32 uploads (CLUT then image), TEXA, TEX0, then the block
        // TEX0/PRIM/PACKED of stream_perf3.
        let mut stream_value: Vec<u128> = Vec::new();
        let arme = |stream_value: &mut Vec<u128>, dbp: u64, rrw: u64, rrh: u64, data_value: &[u128]| {
            stream_value.push(tag(1, 0, 1, 0x0e, false));
            stream_value.push(ad(0x50, (dbp << 32) | (8u64 << 48))); // BITBLTBUF DBW=8 PSM=CT32
            stream_value.push(tag(1, 0, 1, 0x0e, false));
            stream_value.push(ad(0x51, 0)); // TRXPOS
            stream_value.push(tag(1, 0, 1, 0x0e, false));
            stream_value.push(ad(0x52, rrw | (rrh << 32))); // TRXREG
            stream_value.push(tag(1, 0, 1, 0x0e, false));
            stream_value.push(ad(0x53, 0)); // TRXDIR host->local
            stream_value.push(tag(data_value.len() as u32, 2, 0, 0, false));
            stream_value.extend_from_slice(data_value);
        };
        let clut_data: Vec<u128> = (0..64u128).map(|i| 0x1000_2000_3000_4000u128 ^ (i * 0x1111_1111_1111_1111)).collect();
        arme(&mut stream_value, 12000, 16, 16, &clut_data); // palette at CBP=12000
        let img_data: Vec<u128> = (0..1024u128).map(|i| 0xaabb_ccdd_1234_5678u128 ^ (i.wrapping_mul(0x9e37_79b9_7f4a_7c15))).collect();
        arme(&mut stream_value, 15360, 256, 16, &img_data); // image at TBP=15360
        stream_value.push(tag(1, 0, 1, 0x0e, false));
        stream_value.push(ad(0x3b, 0x1234)); // TEXA (read by the capture if CPSM=16)
        stream_value.extend(stream_perf3(false, true));

        let play_value = |mode: u8| -> Gs {
            let mut gs = Gs::new();
            gs.draw_on = false;
            match mode {
                0 => { for &q in &stream_value { gs.feed_qword(q); } }
                1 => { for &q in &stream_value { gs.feed_qword_light_weight_capture(q); } }
                _ => gs.parse_light_weight_capture_block(&stream_value),
            }
            assert_eq!(gs.loops_left, 0, "mode {mode}: aligned stream");
            gs
        };
        let complete = play_value(0);
        let selective_qw = play_value(1);
        let selective_block = play_value(2);
        for (name_value, other_value) in [("par-quadword", &selective_qw), ("per-block", &selective_block)] {
            assert_eq!(complete.local.vm, other_value.local.vm, "{name_value} : VRAM CPU");
            assert_eq!(complete.clut, other_value.clut, "{name_value} : CLUT");
            for a in [0x06u8, 0x3b, 0x50, 0x51, 0x52, 0x53] {
                assert_eq!(complete.regs[a as usize], other_value.regs[a as usize], "{name_value} : registre {a:#x}");
            }
            assert!(complete.stat_prims > 0, "{name_value}: the full path does form primitives");
            assert_eq!(other_value.stat_prims, 0, "{name_value}: no vertex formed in selective mode");
        }
        // Character capture: same linear stream + same palette after each mode
        // (the store is global; the common fingerprint de-duplicates the generations).
        let capture_de = |gs: &Gs| {
            let t = crate::gs_mem::TexState::from_tex0(gs.regs[6]);
            gs.capture_tex0_character(&t, true);
            let key_value = crate::gs_mem::CaptureKey { tbp: t.tbp, tbw: t.tbw, psm: t.psm, tw: t.tw, th: t.th };
            let pal = crate::gs_mem::KeyPaletteCapture { cbp: t.cbp, cpsm: t.cpsm, csm: t.csm, csa: t.csa };
            crate::gs_mem::capture_character(key_value, 0, pal).expect("capture present")
        };
        let (stream_c, pal_c) = capture_de(&complete);
        let (stream_s, pal_s) = capture_de(&selective_qw);
        assert_eq!(*stream_c, *stream_s, "capture: index stream identical");
        assert_eq!(*pal_c, *pal_s, "capture: palette identical");
        assert_eq!(stream_c.len(), 256 * 256, "capture T8 256x256");
    }

    /// perf3: alternation A,B,A on the same key — the generation A found
    /// by fingerprint must not be re-linearized and stays occurrence 0.
    #[test]
    fn capture_alternation_generations_per_fingerprint_view() {
        let mut gs = Gs::new();
        let t = crate::gs_mem::TexState { tbp: 14002, tbw: 8, psm: 19, tw: 8, th: 8, cbp: 12000, cpsm: 0, csm: 0, csa: 0, ..Default::default() };
        let key_value = crate::gs_mem::CaptureKey { tbp: t.tbp, tbw: t.tbw, psm: t.psm, tw: t.tw, th: t.th };
        let pal = crate::gs_mem::KeyPaletteCapture { cbp: t.cbp, cpsm: t.cpsm, csm: t.csm, csa: t.csa };
        let start_data = t.tbp as usize * 256;
        let fill_value = |gs: &mut Gs, pattern: u8| {
            for v in &mut gs.local.vm[start_data..start_data + 16 * 8192] { *v = pattern; }
        };
        fill_value(&mut gs, 0xa5);
        gs.capture_tex0_character(&t, true);
        let (stream_a, _) = crate::gs_mem::capture_character(key_value, 0, pal).expect("generation A");
        assert!(stream_a.iter().all(|&b| b == 0xa5), "A linearised");
        fill_value(&mut gs, 0x3c);
        gs.capture_tex0_character(&t, true);
        let (stream_b, _) = crate::gs_mem::capture_character(key_value, 1, pal).expect("generation B");
        assert!(stream_b.iter().all(|&b| b == 0x3c), "B linearised");
        // Back to A: fingerprint already seen -> reuse, occurrence 0 unchanged.
        fill_value(&mut gs, 0xa5);
        let fingerprint_a = crate::gs_mem::fingerprint_pages(&gs.local.vm, t.tbp, 16);
        assert!(crate::gs_mem::capture_fingerprint_view(key_value, fingerprint_a));
        gs.capture_tex0_character(&t, true);
        let (stream_a2, _) = crate::gs_mem::capture_character(key_value, 0, pal).expect("generation A recovered");
        assert_eq!(*stream_a, *stream_a2);
        let (_, _) = crate::gs_mem::capture_character(key_value, 1, pal).expect("generation B still there");
    }

    /// The nul backend has no reader of the CPU VRAM: light mode must
    /// activate as soon as FFX_NATIVE=1, but never on the default path.
    #[test]
    fn native_light_weight_null_only() {
        assert!(!super::active_light_weight_from("null", false, true, false, false, false));
        assert!(super::active_light_weight_from("null", true, true, false, false, false));
        assert!(!super::active_light_weight_from("soft", true, true, false, false, false));
        assert!(!super::active_light_weight_from("null", true, true, true, false, false));
        assert!(!super::active_light_weight_from("null", true, false, false, false, false));
        assert!(!super::active_light_weight_from("null", true, true, false, true, false));
        // char6: character capture active ⇒ never light (otherwise empty cache, s34).
        assert!(!super::active_light_weight_from("null", true, true, false, false, true));
        assert!(!super::active_light_weight_from("vk", false, true, false, false, true));
    }

    /// The historical GPU backends keep exactly their behavior.
    #[test]
    fn light_weight_gpu_unchanged() {
        for rendering in ["vk", "gles", "compute"] {
            assert!(super::active_light_weight_from(rendering, false, true, false, false, false));
            assert!(!super::active_light_weight_from(rendering, false, true, true, false, false));
        }
    }

}

/// Replay diagnostic: `FFX_GSREPLAY_SKIP=<tbp,tbp,..>` skips the textured primitives whose TEX0.TBP0 is in the list;
/// `FFX_GSREPLAY_ONLY=<tbp,..>` draws only those (the untextured ones are always drawn).
fn replay_skip(attr: u64, tex0: u64) -> bool {
    static L: std::sync::OnceLock<(Vec<u32>, Vec<u32>)> = std::sync::OnceLock::new();
    let (skip, only) = L.get_or_init(|| {
        let f = |n: &str| std::env::var(n).map(|v| v.split(',').filter_map(|s| s.trim().parse().ok()).collect()).unwrap_or_default();
        (f("FFX_GSREPLAY_SKIP"), f("FFX_GSREPLAY_ONLY"))
    });
    if skip.is_empty() && only.is_empty() || attr & (1 << 4) == 0 {
        return false;
    }
    let tbp = (tex0 & 0x3fff) as u32;
    skip.contains(&tbp) || (!only.is_empty() && !only.contains(&tbp))
}

/// `FFX_GSREPLAY_CLUT_DRAW=1`: reloads the CLUT from the current VRAM before each indexed primitive (diagnostic).
fn replay_clut_drawing() -> bool {
    static A: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *A.get_or_init(|| std::env::var("FFX_GSREPLAY_CLUT_DRAW").as_deref() == Ok("1"))
}

/// Tests and micro-bench of the gs3 agent: block jump of the PACKED quadwords without A+D.
#[cfg(test)]
mod tests_gs3 {
    use super::*;

    fn random(e: &mut u64) -> u64 {
        *e ^= *e << 13;
        *e ^= *e >> 7;
        *e ^= *e << 17;
        *e
    }

    /// Random GIF stream (PACKED/REGLIST/IMAGE tags, lists with or without A+D,
    /// A+D quadwords to observable or non-observable addresses).
    fn stream_value(e: &mut u64, n_tags: usize) -> Vec<u128> {
        let mut v = Vec::new();
        for _ in 0..n_tags {
            let flg = [0u64, 0, 0, 1, 2][(random(e) % 5) as usize];
            let nreg = 1 + random(e) % 16;
            let mut regs = 0u64;
            for k in 0..16 {
                let r = if random(e) % 3 == 0 { 0x0e } else { [1, 2, 4, 5, 3][(random(e) % 5) as usize] };
                regs |= r << (4 * k);
            }
            let without_ad = random(e) % 2 == 0;
            if without_ad {
                for k in 0..16 {
                    if (regs >> (4 * k)) & 0xf == 0x0e {
                        regs &= !(0xfu64 << (4 * k));
                        regs |= 4 << (4 * k);
                    }
                }
            }
            let nloop = random(e) % 12;
            let lo = nloop | (flg << 58) | ((nreg & 0xf) << 60) | ((random(e) & 1) << 46);
            v.push((regs as u128) << 64 | lo as u128);
            let data_value = match flg { 0 => nloop * nreg, 1 => (nloop * nreg + 1) / 2, _ => nloop };
            for _ in 0..data_value {
                let address_value = [0x50u64, 0x52, 0x61, 0x4c, 0x00][(random(e) % 5) as usize];
                v.push((address_value as u128) << 64 | random(e) as u128);
            }
        }
        v
    }

    fn state_value(g: &Gs) -> (u32, u8, u32, u64, u32, u64, Vec<u64>) {
        (g.loops_left, g.gif_flg, g.gif_nreg, g.gif_regs, g.gif_reg_pos, g.cur_tag, g.regs.to_vec())
    }

    #[test]
    fn light_weight_block_gs3_equal_origin_and_bench() {
        let mut e = 0x2545_f491_4f6c_dd1du64;
        for trial in 0..3000 {
            let n_tags = 1 + (random(&mut e) % 40) as usize;
            let f = stream_value(&mut e, n_tags);
            let (mut a, mut b) = (Gs::new(), Gs::new());
            // Random split into blocks (the tags cross the boundaries).
            let mut i = 0;
            while i < f.len() {
                let n = (1 + random(&mut e) as usize % 30).min(f.len() - i);
                a.parse_light_weight_block(&f[i..i + n], false);
                b.parse_light_weight_block(&f[i..i + n], true);
                assert!(state_value(&a) == state_value(&b), "gap trial {trial} block a {i}");
                i += n;
            }
        }
        // bench: 40 000 PACKED STQ/RGBAQ/XYZF2 triangles (9 quadwords each), a single tag
        let mut f = vec![(0x0000_0000_0000_0412u128 << 64) | 40_000u128 | (0u128 << 58) | (3u128 << 60)];
        f[0] = (0x412u128 << 64) | 40_000 | (3u128 << 60);
        f.extend((0..120_000).map(|k| k as u128));
        let iters = 200;
        let measurement = |gs3: bool| {
            let mut g = Gs::new();
            let t = std::time::Instant::now();
            for _ in 0..iters {
                g.parse_light_weight_block(&f, gs3);
            }
            t.elapsed().as_nanos() as f64 / (iters as f64 * f.len() as f64)
        };
        eprintln!("GS3 light parse: origin {:.2} ns/qword, gs3 {:.3} ns/qword", measurement(false), measurement(true));
    }
}
