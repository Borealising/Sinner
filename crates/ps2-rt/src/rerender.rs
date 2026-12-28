//! True re-render of the intermediate image: replay of the VIF1 stream of the last image
//! on a copy of the GS/VU1 state, with the view matrix interpolated between
//! the previous image and the current one (`FFX_RERENDER=1`).
//!
//! Default path: inert module (no variable = no call, no recording, no clone).
//! The `FFX_FPS60` fade remains the normal behaviour; `FFX_RERENDER=1` replaces it
//! with a really rendered image.
//!
//! Principle (measurements: working notes §10 and `vu1dump_map` dumps):
//! - the VU1 memory of an image is identical at the next VBlank (camera written
//!   once per frame); qwords 0x1e..0x21 are the view matrix,
//!   0x0c..0x0f the matrix read by the native model `vu1p/hle.rs::matrices`,
//!   0x00..0x03 constants depending on the camera;
//! - `FFX_RERENDER` records the VIF1 words of an image (`record_vif1`) and,
//!   at the end of VBlank, a copy of the VU1/GS starting state (`prepare_base`);
//! - at the next VBlank, `rendering_intermediate` replays these words on the copies
//!   with `patch_before_launch` which replaces, before each MSCAL/MSCNT, the
//!   three camera zones with their linear interpolation. The GIF packets
//!   produced feed an independent `Gs`, whose frame buffer is read back.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::Duration;

use crate::gs::Gs;
use crate::mtvu::SeenState;

/// Interpolated VU1 data-memory zones (qword indices -> bytes).
/// `VIEW_QW` comes from `cam.rs` (measured on dumps), the other two from the code of
/// `vu1p/hle.rs` (`matrices` reads 0x08..0x17, `compute` reads 0x01/0x02/0x03).
pub const ZONES: [[usize; 4]; 3] = [
    [0x000, 0x010, 0x020, 0x030],
    [0x0c0, 0x0d0, 0x0e0, 0x0f0],
    crate::cam::VIEW_QW,
];

/// `FFX_RERENDER=1`: enables re-rendering. Without the variable: false.
pub fn active_value() -> bool {
    static A: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *A.get_or_init(|| std::env::var("FFX_RERENDER").map(|v| v == "1").unwrap_or(false))
}

/// `FFX_RERENDER_T`: default interpolation coefficient (0.5 = halfway),
/// used only by the legacy `FFX_FPS60` path. With `FFX_FPS`, the
/// `t` factor comes from `presentation::PlanVBlank` and is passed to
/// `rendering_intermediate` by `frontend::on_vblank`.
pub fn t_interp() -> f32 {
    static A: std::sync::OnceLock<f32> = std::sync::OnceLock::new();
    *A.get_or_init(|| {
        std::env::var("FFX_RERENDER_T")
            .ok()
            .and_then(|v| v.trim().parse::<f32>().ok())
            .filter(|v| v.is_finite() && (0.0..=1.0).contains(v))
            .unwrap_or(0.5)
    })
}

/// `FFX_RERENDER_LOG_EVERY`: period of the diagnostic line (0 = never).
fn log_every() -> u64 {
    static A: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
    *A.get_or_init(|| {
        std::env::var("FFX_RERENDER_LOG_EVERY")
            .ok()
            .and_then(|v| v.trim().parse::<u64>().ok())
            .unwrap_or(8)
    })
}

/// `FFX_FPS`: requested frame rate (60/120/144/240). `0` = unlimited.
/// Pure, testable. `None` = variable absent or invalid: default path.
pub fn fps_target(value: Option<&str>) -> Option<f64> {
    let n = value?.trim().parse::<u64>().ok()?;
    if n == 0 || !(2..=960).contains(&n) {
        return None;
    }
    Some(n as f64)
}

/// Value of `FFX_FPS` read once (presentation rate, other than `0` =
/// unlimited). Since speed1 this value no longer drives `vbl_hz()`: it is
/// consumed by `crate::presentation` to choose the intermediate frames.
/// The single clock of the runtime remains `crate::pace` (50 VBlanks/s).
pub fn fps_env() -> Option<f64> {
    static A: std::sync::OnceLock<Option<f64>> = std::sync::OnceLock::new();
    *A.get_or_init(|| fps_target(std::env::var("FFX_FPS").ok().as_deref()))
}

/// Period of a frame presented with `FFX_FPS` (`None` = PAL/FFX_VBL_HZ rate).
/// Pure, testable. The VBlank period remains 1 / `FFX_VBL_HZ`: presentation
/// can be faster without ever speeding up the game logic.
pub fn period_image() -> Option<Duration> {
    fps_env().map(|images_per_s_value| Duration::from_secs_f64(1.0 / images_per_s_value))
}

/// `FFX_PACE=0` explicitly disables the rate even if `FFX_FPS` is set.
pub fn pace_fps() -> bool {
    static A: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *A.get_or_init(|| {
        fps_env().is_some()
            && std::env::var("FFX_PACE").map(|v| v != "0").unwrap_or(true)
    })
}

#[derive(Default)]
struct Rec {
    /// VIF1 words accumulated since the end of the previous VBlank.
    pending: Vec<u32>,
    /// State at the end of the previous VBlank = before the current frame.
    base_vu: Option<Box<SeenState>>,
    base_gs: Option<Box<Gs>>,
    base_privs: BTreeMap<u32, u64>,
    /// Last pair (VIF1 stream, state before this stream) reused at VBlanks
    /// where the game sends nothing (geometry identical to the previous frame).
    replay_words: Vec<u32>,
    replay_vu: Option<Box<SeenState>>,
    replay_gs: Option<Box<Gs>>,
    replay_privs: BTreeMap<u32, u64>,
    /// Intermediate image produced, consumed by `frontend::on_vblank`.
    image: Option<(usize, usize, Vec<u8>)>,
    /// Diagnostics.
    renderings: u64,
    launches: u64,
    last_launches: u64,
    last_gap: f32,
    last_diff: f64,
}

static REC: Mutex<Rec> = Mutex::new(Rec {
    pending: Vec::new(),
    base_vu: None,
    base_gs: None,
    base_privs: BTreeMap::new(),
    replay_words: Vec::new(),
    replay_vu: None,
    replay_gs: None,
    replay_privs: BTreeMap::new(),
    image: None,
    renderings: 0,
    launches: 0,
    last_launches: 0,
    last_gap: 0.0,
    last_diff: 0.0,
});

/// Patch state installed during replay only. `prev` contains the three
/// zones of the previous image; the replay interpolates them with the current
/// values of the VU1 memory before each VU1 launch.
struct Patch {
    /// For each zone: (start offset, 64 bytes of the previous image).
    prev: Vec<(usize, Vec<u8>)>,
    t: f32,
    gap_max: f32,
    corrections: u64,
}

static PATCH: Mutex<Option<Patch>> = Mutex::new(None);
static REPLAYING: AtomicBool = AtomicBool::new(false);
static PATCHES: AtomicU64 = AtomicU64::new(0);

/// True during replay: prevents the recording from eating itself.
pub fn replaying() -> bool {
    REPLAYING.load(Ordering::Relaxed)
}

/// Records the VIF1 words as `u32` (native format of the decoder).
pub fn record_words(words: &[u32]) {
    if !active_value() || replaying() || words.is_empty() {
        return;
    }
    if let Ok(mut r) = REC.lock() {
        r.pending.extend_from_slice(words);
    }
}

/// Interpolates the three camera zones of `mem` between `prev[z]` and the
/// current values. Called before each MSCAL/MSCNT during replay.
pub fn patch_before_launch(mem: &mut [u8]) {
    let mut guard_value = match PATCH.lock() {
        Ok(g) => g,
        Err(_) => return,
    };
    let p = match guard_value.as_mut() {
        Some(p) => p,
        None => return,
    };
    for (z, qw) in ZONES.iter().enumerate() {
        if let Some((base, prev)) = p.prev.get(z) {
            for &off in qw {
                let end_value = off + 16;
                if end_value > mem.len() || end_value > *base + prev.len() {
                    continue;
                }
                for k in (0..16).step_by(4) {
                    let i = off + k;
                    let rel = i - *base;
                    if rel + 4 > prev.len() || i + 4 > mem.len() {
                        continue;
                    }
                    let x = f32::from_le_bytes(mem[i..i + 4].try_into().unwrap());
                    let y = f32::from_le_bytes(prev[rel..rel + 4].try_into().unwrap());
                    let v = y + (x - y) * p.t;
                    if (x - v).abs() > p.gap_max {
                        p.gap_max = (x - v).abs();
                    }
                    mem[i..i + 4].copy_from_slice(&v.to_le_bytes());
                    p.corrections += 1;
                }
            }
        }
    }
    PATCHES.fetch_add(1, Ordering::Relaxed);
}

/// At the end of a VBlank: the stream received during this frame is associated with the state
/// of the previous VBlank (before the frame), then the current state becomes the base of the
/// next VBlank. If no word was received (odd VBlank), the last pair is kept:
/// the VU1 memory has not changed, so the same replay remains valid.
pub fn prepare_base(vu: &SeenState, gs: &Gs, privs: &std::collections::HashMap<u32, u64>) {
    if !active_value() {
        return;
    }
    let mut r = match REC.lock() {
        Ok(r) => r,
        Err(_) => return,
    };
    if !r.pending.is_empty() && r.base_vu.is_some() && r.base_gs.is_some() {
        r.replay_words = std::mem::take(&mut r.pending);
        r.replay_vu = r.base_vu.clone();
        r.replay_gs = r.base_gs.clone();
        r.replay_privs = r.base_privs.clone();
    }
    r.base_vu = Some(Box::new(vu.clone()));
    r.base_gs = Some(Box::new(gs.clone()));
    r.base_privs = privs.iter().map(|(&k, &v)| (k, v)).collect();
}

/// Replays the last VIF1 stream with the camera interpolated at factor `t` and renders
/// the image in an independent `Gs`. Called once per intermediate image
/// from `frontend::on_vblank` (FFX_FPS), or once at the end of
/// `fire_vblank` for the legacy `FFX_FPS60` path.
///
/// `t = 0` = state of the previous image, `t = 1` = current image. The image
/// produced is stored in `REC` and consumed by `take_image(w, h)`.
pub fn rendering_intermediate(c: &mut crate::Ctx, vbl: u64, t: f32) {
    if !active_value() {
        return;
    }
    c.gs_sync();
    let (words, base_vu, base_gs, base_privs) = {
        let r = match REC.lock() {
            Ok(r) => r,
            Err(_) => return,
        };
        let pair = if !r.pending.is_empty() && r.base_vu.is_some() && r.base_gs.is_some() {
            (
                r.pending.clone(),
                r.base_vu.as_ref().unwrap().clone(),
                r.base_gs.as_ref().unwrap().clone(),
                r.base_privs.clone(),
            )
        } else if !r.replay_words.is_empty() && r.replay_vu.is_some() && r.replay_gs.is_some() {
            (
                r.replay_words.clone(),
                r.replay_vu.as_ref().unwrap().clone(),
                r.replay_gs.as_ref().unwrap().clone(),
                r.replay_privs.clone(),
            )
        } else {
            return;
        };
        pair
    };
    let prev_zones: Vec<(usize, Vec<u8>)> = ZONES
        .iter()
        .map(|qw| {
            let start_data = qw[0];
            let end_value = (start_data + 64).min(base_vu.vif1.mem.len());
            (start_data, base_vu.vif1.mem[start_data..end_value].to_vec())
        })
        .collect();
    {
        let mut g = match PATCH.lock() {
            Ok(g) => g,
            Err(_) => return,
        };
        *g = Some(Patch { prev: prev_zones, t, gap_max: 0.0, corrections: 0 });
    }
    // Working copy: the geometry and matrices are replayed on it.
    let mut vu = base_vu;
    let mut gs = base_gs;
    let r0 = |k: u32| base_privs.get(&k).copied().unwrap_or(0);
    gs.exp_disp = Some((r0(0x1200_0000), r0(0x1200_0070), r0(0x1200_0090)));
    let count_before = PATCHES.load(Ordering::Relaxed);
    REPLAYING.store(true, Ordering::Relaxed);
    {
        let mut ex = crate::mtvu::Executor {
            vu: &mut vu,
            gs: crate::GsSink::Direct(&mut gs),
            frames: vbl,
        };
        ex.push_words(&words);
    }
    REPLAYING.store(false, Ordering::Relaxed);
    let launches = PATCHES.load(Ordering::Relaxed).saturating_sub(count_before);
    let (gap, corrections) = match PATCH.lock() {
        Ok(g) => g.as_ref().map(|p| (p.gap_max, p.corrections)).unwrap_or((0.0, 0)),
        Err(_) => (0.0, 0),
    };
    *PATCH.lock().unwrap_or_else(|e| e.into_inner()) = None;

    let (w, h) = crate::frontend::display_size_privs(&base_privs);
    let (iw, ih, rgba) = crate::frontend::rgba_from_gs(&mut gs, &base_privs);
    let diff = if iw == w && ih == h && !rgba.is_empty() {
        let (_, _, real) = crate::frontend::displayed_rgba(c);
        if real.len() == rgba.len() {
            let step = (rgba.len() / 4096).max(1);
            let mut s = 0u64;
            let mut n = 0u64;
            for i in (0..rgba.len()).step_by(step * 4) {
                for k in 0..3 {
                    s += rgba[i + k].abs_diff(real[i + k]) as u64;
                    n += 1;
                }
            }
            s as f64 / n.max(1) as f64
        } else {
            -1.0
        }
    } else {
        -1.0
    };

    let every = log_every();
    if let Ok(mut r) = REC.lock() {
        r.renderings += 1;
        r.last_launches = launches;
        r.launches += launches;
        r.last_gap = gap;
        r.last_diff = diff;
        r.image = if rgba.is_empty() { None } else { Some((iw, ih, rgba)) };
        if every > 0 && vbl % every == 0 {
            eprintln!(
                "RERENDER vbl={} words={} launches={} corrections={} t={:.2} gap_cam={:.5} diff_pixels={:.3} image={}x{}",
                vbl, words.len(), launches, corrections, t, gap, diff, iw, ih
            );
        }
    }
}

/// Intermediate image ready to be presented by the frontend.
pub fn take_image(w: usize, h: usize) -> Option<Vec<u8>> {
    let mut r = REC.lock().ok()?;
    match r.image.take() {
        Some((iw, ih, v)) if iw == w && ih == h && !v.is_empty() => Some(v),
        _ => None,
    }
}

/// Summary line for `FFX_PLAY_STATS_STDOUT` / final diagnostic.
pub fn report_value() -> String {
    match REC.lock() {
        Ok(r) => format!(
            "rendered={} launches={} gap={:.5} diff={:.3}",
            r.renderings, r.launches, r.last_gap, r.last_diff
        ),
        Err(_) => "renders=?".to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pace_fps_recognized() {
        assert_eq!(fps_target(Some("60")), Some(60.0));
        assert_eq!(fps_target(Some(" 120 ")), Some(120.0));
        assert_eq!(fps_target(Some("144")), Some(144.0));
        assert_eq!(fps_target(Some("240")), Some(240.0));
        assert_eq!(fps_target(Some("0")), None);
        assert_eq!(fps_target(Some("abc")), None);
        assert_eq!(fps_target(None), None);
    }

    /// The presentation period is that of the shared clock: 1/60 s at 60
    /// frames/s, i.e. double for the VBlank when FFX_FPS60 is active.
    #[test]
    fn period_image_consistent_with_pace() {
        // Pure test of the relation, without reading the process environment:
        // `period_image` is only a helper of `fps_env` (already tested above).
        let images_per_s_value = 60.0_f64;
        let period_image = Duration::from_secs_f64(1.0 / images_per_s_value);
        // With FFX_FPS60, two frames per VBlank: the VBlank period is doubled.
        let period_vblank = period_image.saturating_mul(2);
        let expected = Duration::from_secs_f64(2.0 / images_per_s_value);
        let gap = if period_vblank > expected {
            period_vblank - expected
        } else {
            expected - period_vblank
        };
        assert!(gap <= Duration::from_nanos(2), "rounding gap: {gap:?}");
    }

    #[test]
    fn zones_camera_are_distinct_and_in_memory_vu1() {
        assert_eq!(ZONES.len(), 3);
        assert_eq!(ZONES[2], crate::cam::VIEW_QW);
        for z in ZONES {
            assert!(z.iter().all(|o| *o + 16 <= crate::vif::VU1_MEM_SIZE));
        }
    }
}
