//! PRESENTATION rate: `FFX_FPS` does NOT change the game's speed.
//!
//! Role: choose, for each VBlank (50 Hz real time), how many frames to present
//! and the interpolation factor `t` attached to each intermediate frame.
//! The game logic advances at the VBlank (`FUN_002d3ff0(2)` @
//! 0x0011b93c: 2 VBlanks per logic frame) and keeps its PAL rhythm; only the
//! frames shown to the user are multiplied.
//!
//! Inputs: `FFX_FPS` (frame rate; `0` = unlimited), `FFX_FPS60`
//! (legacy: 2 frames per VBlank), `FFX_VBL_HZ` (PAL reference, 50 by default)
//! and the real clock for unlimited mode. Outputs: `PlanVBlank` (number of
//! intermediate frames + increasing factors `t` in [0,1)) consumed by
//! `frontend::on_vblank`.
//!
//! Origin: `frontend::on_vblank` (presentation), `rerender::ZONES` and
//! `cam::VIEW_QW` (view matrix in VU1 qwords 0x1e..0x21, written once per
//! frame), `pace::Pacer` (the single clock of the runtime).

use std::time::{Duration, Instant};

/// Maximum number of intermediate frames per VBlank in unlimited mode: guard
/// against an endless loop if the presentation is extremely fast.
pub const MAX_IMAGES_PER_VBL: usize = 240;

/// Margin reserved before the deadline of the next VBlank in unlimited mode (3 ms):
/// enough for the last presentation (SDL_UpdateTexture + swap) without ever
/// running past the next VBlank and slowing the game down.
pub const MARGIN_END_VBL: Duration = Duration::from_millis(3);

/// Comparison margin for the accumulator: 5 × 0.6 = 2.9999999999999996 in
/// floating point, so 3 frames (not 2) must be counted at the 5th period.
const EPSILON_ACCUMULATION: f64 = 1e-9;

/// Maximum rate in unlimited mode: at most one frame every 2 ms (500/s).
/// Without this limit, presentation can consume the whole core and starve
/// the game (measured in pass L: 2.3 VBlanks/s for 557 frames/s).
pub const INTERVAL_MIN_IMAGES: Duration = Duration::from_millis(2);

/// Requested presentation mode, read only once from the environment.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Mode {
    /// No option: one real frame per VBlank, as is.
    Inherit,
    /// `FFX_FPS60=1` without `FFX_FPS`: two frames per VBlank (one at t = 0.5).
    Fps60,
    /// `FFX_FPS=<n>`: `n` frames presented per second.
    Fixed(f64),
    /// `FFX_FPS=0`: as many frames as the machine can, `t` taken from the clock.
    Unlimited,
}

/// `FFX_FPS`: `0`/`unlimited` = unlimited, `n` = frames per second, unset =
/// `None`. Pure, testable (the old `rerender::fps_target` refused `0`).
pub fn fps_target_presentation(value: Option<&str>) -> Option<Mode> {
    let raw_value = value?.trim().to_ascii_lowercase();
    if raw_value == "0" || raw_value == "unlimited" || raw_value == "unlimited" || raw_value == "unlimited" {
        return Some(Mode::Unlimited);
    }
    let n = raw_value.parse::<f64>().ok()?;
    if n.is_finite() && (2.0..=960.0).contains(&n) {
        Some(Mode::Fixed(n))
    } else {
        None
    }
}

/// Provisional cap of the "unlimited" mode (frames/s), see `mode()`.
pub const CEILING_UNLIMITED_TEMPORARY: f64 = 240.0;

/// Presentation mode of the process (`OnceLock`: consistent for the whole run).
pub fn mode() -> Mode {
    static A: std::sync::OnceLock<Mode> = std::sync::OnceLock::new();
    *A.get_or_init(|| {
        if let Some(m) = fps_target_presentation(std::env::var("FFX_FPS").ok().as_deref()) {
            // Provisional (v12): unlimited mode still slows the game down on a loaded
            // machine (pass N: 23.5 VBlanks/s instead of 50). Until it is validated,
            // "unlimited" is capped at CEILING_UNLIMITED_TEMPORARY frames/s;
            // `FFX_UNLIMITED_FPS_EXPERIMENTAL=1` re-enables the real unlimited mode.
            if m == Mode::Unlimited
                && std::env::var("FFX_UNLIMITED_FPS_EXPERIMENTAL").as_deref() != Ok("1")
            {
                return Mode::Fixed(CEILING_UNLIMITED_TEMPORARY);
            }
            return m;
        }
        if *crate::envflag::FPS60 {
            return Mode::Fps60;
        }
        Mode::Inherit
    })
}

/// True as soon as `FFX_FPS` is given (including `0`): the intermediate rendering
/// is then no longer done once per VBlank in `lib.rs::fire_vblank`, but
/// as many times as this function asks from `on_vblank`.
pub fn presentation_generalized() -> bool {
    matches!(mode(), Mode::Fixed(_) | Mode::Unlimited)
}

/// Frame scheduler with fractional deadlines. One VBlank out of two at 60 fps,
/// two at 120 fps, etc.: the accumulator avoids the rounding that would give 50 or
/// 150 frames/s instead of 60. A real frame is always presented when
/// `total >= 1`; the other `total - 1` are interpolated.
pub struct Scheduler {
    images_per_s_value: f64,
    vblanks_per_s: f64,
    images_due: f64,
}

/// Decision for a VBlank: `intermediate` contains the `t` factors of the
/// frames to present before the real frame; `image_real` says whether the latter
/// must be presented (false only if `FFX_FPS` < `FFX_VBL_HZ`).
#[derive(Debug, PartialEq)]
pub struct PlanVBlank {
    pub intermediate: Vec<f32>,
    pub image_real: bool,
}

impl Scheduler {
    /// Builds a scheduler. `images_per_s_value` and `vblanks_per_s` must be
    /// finite and strictly positive (unlimited mode does not use it).
    pub fn new_value(images_per_s_value: f64, vblanks_per_s: f64) -> Self {
        assert!(images_per_s_value > 0.0 && images_per_s_value.is_finite());
        assert!(vblanks_per_s > 0.0 && vblanks_per_s.is_finite());
        Self { images_per_s_value, vblanks_per_s, images_due: 0.0 }
    }

    /// Frames due for this VBlank. `total` counts the real frame; the others
    /// are spread at `t = i / total` for `i = 1..total` (so `t` increases
    /// strictly within (0,1)). The real frame corresponds to `t = 1`.
    pub fn schedule_value(&mut self) -> PlanVBlank {
        self.images_due += self.images_per_s_value / self.vblanks_per_s;
        let total = (self.images_due + EPSILON_ACCUMULATION).floor() as usize;
        self.images_due = (self.images_due - total as f64).max(0.0);
        let intermediate = (1..total).map(|i| i as f32 / total as f32).collect();
        PlanVBlank { intermediate, image_real: total > 0 }
    }
}

/// Interpolation factor of unlimited mode: fraction of the time elapsed since
/// the start of the current VBlank, bounded to [0,1). Pure, testable with a
/// simulated clock (the next VBlank falling at `period`).
pub fn t_from_clock(elapsed_value: Duration, period: Duration) -> f32 {
    if period.is_zero() {
        return 0.0;
    }
    // Bound strictly below 1, with a margin representable in f32
    // (1 - 1/256 = 0.99609375): the real frame is presented at t = 1.
    const T_MAX: f64 = 1.0 - 1.0 / 256.0;
    let fraction = elapsed_value.as_secs_f64() / period.as_secs_f64();
    fraction.clamp(0.0, T_MAX) as f32
}

/// Frames of unlimited mode, decided ONE BY ONE just before being presented.
///
/// Role: let the game logic (50 VBlanks/s) run its VBlank before
/// any superfluous presentation. The real cost of each frame (fade of ~0.8 MB
/// + `SDL_UpdateTexture`, measured at ~1.7 ms/frame in pass L) is thus
/// taken into account: the clock is read again at each iteration, including after the last
/// frame presented.
///
/// Inputs: `period` of the VBlank (1 / FFX_VBL_HZ), `end_value` = absolute deadline of the
/// next VBlank (supplied by `pace::next_deadline`). Outputs: a sequence
/// of increasing `t` factors in [0,1), empty as soon as time runs out.
///
/// Origin: fix after pass L (15:38); `frontend::on_vblank`,
/// `pace::Pacer::next_deadline`.
pub struct ImagesUnlimited {
    period: Duration,
    vblank_start: Instant,
    vblank_end: Instant,
    next_image: Instant,
    presented: usize,
}

impl ImagesUnlimited {
    /// Builds the iterator. `vblank_start` = current deadline deduced from the
    /// announced end; the first frame is allowed immediately.
    pub fn new_value(period: Duration, vblank_end: Instant) -> Self {
        Self {
            period,
            vblank_start: vblank_end.checked_sub(period).unwrap_or_else(Instant::now),
            vblank_end,
            next_image: Instant::now(),
            presented: 0,
        }
    }
}

impl Iterator for ImagesUnlimited {
    type Item = f32;

    /// Returns the `t` factor of the next frame, or `None` if the deadline of the
    /// VBlank is near (margin `MARGIN_END_VBL`) or if the cap is reached.
    /// Between two frames, a `sleep` of at most 2 ms bounds the rate; it is
    /// abandoned as soon as it would encroach on the time owed to the game.
    fn next(&mut self) -> Option<f32> {
        if self.presented >= MAX_IMAGES_PER_VBL {
            return None;
        }
        let mut now_value = Instant::now();
        if now_value < self.next_image {
            // Wait bounded to the next slot (2 ms at most); we give up
            // if this slot would encroach on the margin of the next VBlank.
            if self.next_image + MARGIN_END_VBL >= self.vblank_end {
                return None;
            }
            std::thread::sleep(self.next_image - now_value);
            now_value = Instant::now();
        }
        // A frame costs ~1.7 ms (pass L measurement): this duration must be reserved
        // AS the margin before the deadline, otherwise presentation overruns.
        if now_value + INTERVAL_MIN_IMAGES + MARGIN_END_VBL >= self.vblank_end {
            return None;
        }
        self.presented += 1;
        self.next_image = now_value + INTERVAL_MIN_IMAGES;
        let elapsed_value = now_value.saturating_duration_since(self.vblank_start);
        Some(t_from_clock(elapsed_value, self.period))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn read_ffx_fps_y_included_unlimited() {
        assert_eq!(fps_target_presentation(Some("50")), Some(Mode::Fixed(50.0)));
        assert_eq!(fps_target_presentation(Some(" 144 ")), Some(Mode::Fixed(144.0)));
        assert_eq!(fps_target_presentation(Some("0")), Some(Mode::Unlimited));
        assert_eq!(fps_target_presentation(Some("unlimited")), Some(Mode::Unlimited));
        assert_eq!(fps_target_presentation(Some("abc")), None);
        assert_eq!(fps_target_presentation(None), None);
    }

    /// Over one simulated second at 50 VBlanks, the number of presented frames
    /// (real + interpolated) approaches `FFX_FPS`, and the `t` are increasing
    /// within [0,1) between two VBlanks.
    #[test]
    fn images_presented_approach_ffx_fps() {
        for fps in [50.0, 60.0, 120.0, 144.0, 240.0] {
            let mut plan = Scheduler::new_value(fps, 50.0);
            let mut images = 0usize;
            for _ in 0..50 {
                let decision = plan.schedule_value();
                if decision.image_real {
                    images += 1;
                }
                // `t` increases between two VBlanks; it restarts from zero at each
                // VBlank (each real frame is a new starting point).
                let mut last_t = 0.0;
                for t in decision.intermediate {
                    assert!(t > last_t && t > 0.0 && t < 1.0, "fps={fps} t={t}");
                    last_t = t;
                    images += 1;
                }
            }
            let gap = (images as f64 - fps).abs();
            assert!(gap <= 2.0, "fps={fps} images={images} gap={gap}");
        }
    }

    /// Only one VBlank out of five presents a frame at 30 fps: the total over one
    /// second stays 30, not 50 or 60.
    #[test]
    fn pace_lower_a_vblank_burst_not() {
        let mut plan = Scheduler::new_value(30.0, 50.0);
        let mut images = 0usize;
        for _ in 0..50 {
            let decision = plan.schedule_value();
            assert!(decision.intermediate.is_empty());
            if decision.image_real {
                images += 1;
            }
        }
        assert_eq!(images, 30);
    }

    /// Unlimited mode: the iterator stops before the deadline of the VBlank,
    /// even if time remains, and does not present more than one frame per 2 ms.
    #[test]
    fn unlimited_respect_deadline_and_rate() {
        let period = Duration::from_millis(20);
        let end_value = Instant::now() + Duration::from_millis(5);
        let factors: Vec<f32> = ImagesUnlimited::new_value(period, end_value).collect();
        assert!(factors.len() <= 1, "images={}", factors.len());
        assert!(factors.iter().all(|t| (0.0..1.0).contains(t)));
    }

    /// A sufficient free slot gives several frames whose factors
    /// follow the clock (increasing); the absolute cap remains 240.
    #[test]
    fn unlimited_several_images_on_free_slot() {
        let period = Duration::from_millis(20);
        let end_value = Instant::now() + Duration::from_millis(30);
        let factors: Vec<f32> = ImagesUnlimited::new_value(period, end_value).collect();
        assert!(!factors.is_empty());
        assert!(factors.len() <= MAX_IMAGES_PER_VBL);
        for pair in factors.windows(2) {
            assert!(pair[1] >= pair[0], "factors not increasing: {factors:?}");
        }
    }

    /// Unlimited mode: `t` follows the real clock, stays within [0,1) and increases.
    #[test]
    fn mode_unlimited_t_on_clock_real() {
        let period = Duration::from_millis(20);
        let mut previous = -1.0;
        for millis in [0u64, 1, 5, 10, 19, 20, 25] {
            let t = t_from_clock(Duration::from_millis(millis), period);
            assert!((0.0..1.0).contains(&t), "t={t}");
            if millis <= 19 {
                assert!(t > previous, "t={t} is not increasing");
                previous = t;
            }
        }
    }
}
