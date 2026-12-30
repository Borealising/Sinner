//! Audio master clock (audio mission audio1): rate regulation between the SPU2
//! of the IOP (producer of 48 kHz frames, paced by the game's VBlanks) and the
//! output queue (consumer at a fixed 48 kHz rate).
//!
//! Role: prevent gaps (queue empty when the game slows down, e.g. snap1390 at
//! ~17.8 vbl/s) and jumps (blocks thrown away when the game speeds up), without changing
//! the pitch of the sound.
//!
//! Inputs: one i16 stereo 48 kHz block per VBlank (`push_pcm`) and the level of
//! the queue (SDL bytes, or queue simulated at the wall clock in WAV mode).
//! Outputs: the frames actually to put into the queue.
//! Origin: chain `iop/lle.rs:481-482` -> `sound.rs:268` -> `audio.rs:726`.
//!
//! Algorithm:
//!  1. a PI regulator compares the queue level with a target of 2 blocks
//!     (~40 ms) and produces a soft "ratio" bounded to ±5%;
//!  2. this ratio is accumulated into a stretch factor, applied by a
//!     WSOLA stretcher (Synchronous Overlap-Add) that changes the DURATION without changing
//!     the PITCH: unlike a classic resampling, the pitch
//!     therefore stays exact even at 17.8 vbl/s (factor ~2.7);
//!  3. if the input buffer overflows, the cut is joined with a fade;
//!  4. at normal speed the stretcher copies the input as it is, without computation.

use std::time::Instant;

// UIKit publishes the preference. Only the audio producer updates its clock.
#[cfg(target_os = "ios")]
static EXTRA_BUFFER: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

#[cfg(target_os = "ios")]
#[no_mangle]
pub extern "C" fn sinner_extra_audio_buffer(extra: bool) {
    EXTRA_BUFFER.store(extra, std::sync::atomic::Ordering::Relaxed);
}

use crate::audio::OUT_RATE;

// ---------------------------------------------------------------------------
// Named constants (all in frames, unless stated otherwise)
// ---------------------------------------------------------------------------
/// Number of blocks targeted in the queue (latency ~40 ms).
const TARGET_BLOCKS: usize = 2;
/// Frames of a block at 50 Hz (PAL reference).
const FRAMES_PER_BLOCK: usize = 960;
/// Target level of the queue, in frames (1920 = 40 ms at 48 kHz).
/// With a buffer, the target is its own (`ClockAudio::with_buffer`); this
/// constant remains the scale of the trim.
pub const TARGET_FRAMES: usize = TARGET_BLOCKS * FRAMES_PER_BLOCK;

/// Lower bound of the PI ratio (±5%).
const REPORT_MIN: f64 = 0.95;
/// Upper bound of the PI ratio (±5%).
const REPORT_MAX: f64 = 1.05;
/// Proportional gain of the PI: correction bounded to ±5% of the ratio for a
/// level deviation equal to the target. Serves as a trim around the estimate.
const GAIN_P: f64 = 0.05;
/// Smoothing of the feedforward estimate (0.25 ≈ 4 VBlanks of time constant). Without this term,
/// level and factor form a double integrator that oscillates: the measured input rate directly
/// gives the stretch needed.
const ALPHA_STREAM: f64 = 0.25;
/// Bounds of the relative deviation taken into account by the trim.
const GAP_MAX: f64 = 2.0;
/// Default time step before the first measurement (50 Hz PAL).
const DT_INITIAL: f64 = 0.02;
/// Settings when a buffer follows (`with_buffer`). The game takes up to 8 VBlanks in advance then
/// gives them back on heavy frames: at 50 VBL/s on average, the interval varies without the rate changing.
/// The buffer absorbs this jitter; the stretcher must only react to a real change of speed.
const ALPHA_STREAM_BUFFER: f64 = 0.15;
/// Rate deviation treated as zero; stays under the ±5% of the trim, which catches up on its own what it hides.
const ZONE_NEUTRAL_BUFFER: f64 = 0.04;
/// Level deviation without correction (fraction of `TARGET_FRAMES`, 20 ms): the sound card removes
/// blocks of 1024 frames, the level read ripples by as much.
const REPOS_LEVEL_BUFFER: f64 = 0.5;
/// Floor of the instantaneous rate with a buffer: at 0.5 a VBlank in a burst (< 10 ms) would count too much.
const ESTIMATE_MIN_BUFFER: f64 = 0.05;
/// Minimum stretch factor (compression at most ×2).
const STRETCHING_MIN: f64 = 0.5;
/// Maximum stretch factor (stretch at most ×4; enough for 17.8 vbl/s).
const STRETCHING_MAX: f64 = 4.0;

/// Length of the WSOLA window (20 ms at 48 kHz: ~9 periods at 440 Hz, enough
/// to find the phase, and short enough to fill the queue well).
const WINDOW: usize = 960;
/// Overlap between two windows (10 ms); WINDOW = 2 × OVERLAP.
const OVERLAP: usize = 480;
/// Frames returned at each WSOLA iteration (10 ms).
const SLICE: usize = WINDOW - OVERLAP;
/// Half-width of the phase search (4 ms, ~2 periods at 440 Hz).
const HALF_SEARCH: usize = 192;
/// Decimation step for the correlation (CPU cost).
const CORRELATION_STEP: usize = 4;
/// Maximum number of slices produced per VBlank (~160 ms safety guard).
const SLICES_MAX_PER_PUSH: usize = 8;
/// Beyond this number of frames waiting, we cut with a fade.
const INPUT_MAX: usize = OUT_RATE as usize * 4;
/// Input waiting beyond which the stretcher consumes it faster (60 ms): the queue level does not see it,
/// and the slightest surplus of sound accumulated there into an endless delay.
const REPOS_INPUT: usize = OUT_RATE as usize * 60 / 1000;
/// Period of the diagnostic, in VBlanks (250 ≈ 5 s at 50 Hz).
pub const STATS_EVERY: u64 = 250;
/// Silence threshold, so as not to correlate quantisation noise.
const EPSILON_CORRELATION: f64 = 1e-9;

// ---------------------------------------------------------------------------
// Statistics (diagnostic FFX_AUDIO_STATS)
// ---------------------------------------------------------------------------
/// Counters and last values of the regulator.
#[derive(Clone, Debug, Default)]
pub struct Statistics {
    /// VBlanks where the queue was empty (under-supply).
    pub under_feeds: u64,
    /// Slices discarded for buffer overflow (with a fade).
    pub blocks_jetes: u64,
    /// Last PI ratio (bounded ±5%).
    pub report_value: f64,
    /// Last WSOLA stretch factor.
    pub stretching: f64,
    /// Queue level seen at the last VBlank, in milliseconds.
    pub ms_level: f64,
    /// Input frames received.
    pub frames_inputs: u64,
    /// Frames output to the queue.
    pub frames_outputs: u64,
    /// WSOLA joins made away from the exact continuation of the signal (≈ 0 at 50 VBL/s stable).
    pub joins: u64,
}

/// Formats the diagnostic line requested by the mission.
///
/// `role`: produce a readable line every 250 VBlanks.
/// `inputs`: the current statistics.
/// `outputs`: a string `AUDIO-CLOCK file_ms=… report_value=… …`.
pub fn diagnostic_line(s: &Statistics) -> String {
    format!(
        "AUDIO-CLOCK file_ms={:.1} ratio={:.4} under_alim={} blocks_jetes={} stretch={:.3} joins={}",
        s.ms_level, s.report_value, s.under_feeds, s.blocks_jetes, s.stretching, s.joins
    )
}

// ---------------------------------------------------------------------------
// WSOLA stretcher
// ---------------------------------------------------------------------------
/// Time stretcher that keeps the pitch (simple WSOLA).
///
/// The buffer `input` holds the stereo frames not yet consumed.
/// `queue_output` keeps the `OVERLAP` frames that follow the last
/// frame emitted, NOT yet emitted: they serve as phase reference, then
/// go out faded with the start of the new window.
struct StretcherWsola {
    input: Vec<i16>,
    queue_output: Vec<i16>,
    /// Analysis position (in frames) in a frame of reference where `input[0]` is frame 0.
    position_analyse: f64,
    /// Frame of `input` where `queue_output` starts (negative if already removed): resuming there
    /// extends the signal identically, with no phase search and no fade.
    next_here: isize,
    /// Joins made elsewhere than at `next_here`.
    joins: u64,
    /// True as long as no window has been emitted.
    first_window: bool,
}

impl Default for StretcherWsola {
    fn default() -> Self {
        Self {
            input: Vec::new(),
            queue_output: Vec::new(),
            position_analyse: 0.0,
            next_here: 0,
            joins: 0,
            first_window: true,
        }
    }
}

impl StretcherWsola {
    /// Mono sample of a frame (average of the two channels), for the correlation.
    #[inline]
    fn mono(interlace: &[i16], frame: usize) -> f64 {
        let i = frame * 2;
        (interlace[i] as f64 + interlace[i + 1] as f64) * 0.5
    }

    /// Chooses the phase offset that aligns the start of the new window
    /// with the tail of the output. A normalised correlation (cosine) is
    /// computed on the decimated channels: the maximum gives the softest
    /// transition, so a sinusoid stays a sinusoid after stretching.
    ///
    /// Exact integer sums: the energy of the reference is computed once, that of the
    /// window slides from one offset to the next. Same choice as the direct version (see the tests).
    fn best_depalage(
        &self,
        position: usize,
        depalage_min: isize,
        depalage_max: isize,
    ) -> isize {
        const N: usize = OVERLAP.div_ceil(CORRELATION_STEP);
        let sum_value = |t: &[i16]| t[0] as i32 + t[1] as i32;
        let mut reference = [0i32; N];
        for (k, r) in reference.iter_mut().enumerate() {
            *r = sum_value(&self.queue_output[k * CORRELATION_STEP * 2..]);
        }
        let square = |v: i32| v as i64 * v as i64;
        let energy_ref: i64 = reference.iter().map(|&v| square(v)).sum();
        let start_data = (position as isize + depalage_min) as usize;
        let count_value = (depalage_max - depalage_min + 1) as usize;
        let mut scores = vec![0.0f64; count_value];
        let mut phase = Vec::with_capacity(count_value / CORRELATION_STEP + N + 1);
        for rest in 0..CORRELATION_STEP.min(count_value) {
            // Offsets rest, rest + STEP, ...: successive windows of one decimated array.
            let trials = (count_value - rest).div_ceil(CORRELATION_STEP);
            phase.clear();
            phase.extend((0..trials + N - 1).map(|k| sum_value(&self.input[(start_data + rest + k * CORRELATION_STEP) * 2..])));
            let mut energy: i64 = phase[..N].iter().map(|&v| square(v)).sum();
            for e in 0..trials {
                let product: i64 = reference.iter().zip(&phase[e..e + N]).map(|(&a, &b)| a as i64 * b as i64).sum();
                // The sums L + R are worth twice the average: factor 4 on the threshold.
                let denominator = (energy_ref as f64 * energy as f64).sqrt();
                scores[rest + e * CORRELATION_STEP] =
                    if denominator < EPSILON_CORRELATION * 4.0 { 0.0 } else { product as f64 / denominator };
                if e + 1 < trials {
                    energy += square(phase[e + N]) - square(phase[e]);
                }
            }
        }
        let mut best = 0;
        for (k, &score) in scores.iter().enumerate() {
            if score > scores[best] {
                best = k;
            }
        }
        depalage_min + best as isize
    }

    /// Adds interleaved stereo frames to the input buffer.
    fn add_value(&mut self, samples: &[i16]) {
        self.input.extend_from_slice(samples);
    }

    /// Number of stereo frames still waiting.
    fn available_frames(&self) -> usize {
        self.input.len() / 2
    }

    /// Discards the `frames_count` oldest frames. No click: `queue_output` remains to be emitted
    /// and the next slice joins it with a fade.
    fn cut(&mut self, frames_count: usize) {
        let count_value = frames_count.min(self.available_frames());
        self.input.drain(..count_value * 2);
        self.position_analyse = (self.position_analyse - count_value as f64).max(0.0);
        self.next_here -= count_value as isize;
    }

    /// Adds a slice to `output` and returns its number of frames (`SLICE`, fewer for the
    /// first); `None` if there is not enough input.
    ///
    /// `factor`: ratio output_duration / input_duration. >1 stretches (more
    /// output for less input), <1 compresses. The pitch is kept: we
    /// advance the analysis by `SLICE / factor` frames only.
    fn produce_slice(&mut self, factor: f64, output: &mut Vec<i16>) -> Option<usize> {
        let position = self.position_analyse as usize;
        let available = self.available_frames();

        if self.first_window {
            // First block: emitted without stretching, except the tail kept for the next fade.
            if available < OVERLAP {
                return None;
            }
            let n = available.min(WINDOW);
            let queue_start = n - OVERLAP;
            output.extend_from_slice(&self.input[..queue_start * 2]);
            self.queue_output.clear();
            self.queue_output.extend_from_slice(&self.input[queue_start * 2..n * 2]);
            self.first_window = false;
            self.position_analyse = queue_start as f64;
            self.next_here = queue_start as isize;
            return Some(queue_start);
        }

        // Enough input is needed for the phase search and the window.
        if available < position + WINDOW {
            return None;
        }
        let start_data = if (self.next_here - position as isize).unsigned_abs() <= HALF_SEARCH && self.next_here >= 0 {
            // The exact continuation is in reach: its correlation is 1, the search would choose it. We
            // copy it without computation (permanent case at normal speed), even if we have to wait for its frames.
            let next_here = self.next_here as usize;
            if available < next_here + WINDOW {
                return None;
            }
            output.extend_from_slice(&self.queue_output);
            next_here
        } else {
            let depalage_min = -(HALF_SEARCH.min(position) as isize);
            let depalage_max = HALF_SEARCH.min(available - position - WINDOW) as isize;
            let start_data = (position as isize + self.best_depalage(position, depalage_min, depalage_max)) as usize;
            // Cross-fade: the old continuation fades out while the new window appears.
            let new_value = &self.input[start_data * 2..(start_data + OVERLAP) * 2];
            for (i, (&a, &n)) in self.queue_output.iter().zip(new_value).enumerate() {
                let weight = (i / 2) as i32;
                let total = OVERLAP as i32;
                output.push(((a as i32 * (total - weight) + n as i32 * weight) / total) as i16);
            }
            self.joins += 1;
            start_data
        };
        let queue = start_data + OVERLAP;
        self.queue_output.clear();
        self.queue_output.extend_from_slice(&self.input[queue * 2..(queue + OVERLAP) * 2]);
        self.next_here = queue as isize;
        self.position_analyse += (SLICE as f64 / factor).max(1.0);
        self.tailler_buffer();
        Some(SLICE)
    }

    /// Releases the input already analysed (we keep `HALF_SEARCH` frames of margin
    /// for the phase search).
    fn tailler_buffer(&mut self) {
        if self.position_analyse <= HALF_SEARCH as f64 * 2.0 {
            return;
        }
        let a_remove = (self.position_analyse - HALF_SEARCH as f64) as usize;
        if a_remove == 0 {
            return;
        }
        self.input.drain(..a_remove * 2);
        self.position_analyse -= a_remove as f64;
        self.next_here -= a_remove as isize;
    }
}

// ---------------------------------------------------------------------------
// Regulator (facade used by audio.rs)
// ---------------------------------------------------------------------------
/// Clock regulator: PI + WSOLA stretcher + simulated queue for WAV mode.
pub struct ClockAudio {
    stretcher: StretcherWsola,
    /// Level aimed at (queue alone, or reserve + queue with a buffer), in frames.
    target_value: f64,
    /// Optional iPad queue target in frames. The configured target stays the ceiling.
    adaptive_target: Option<f64>,
    /// True if a buffer absorbs the jitter downstream (`*_TAMPON` settings).
    buffer_value: bool,
    /// Smoothed estimate of the permanent factor, from the ratio between the consumer
    /// rate (48 kHz) and the measured producer rate (feedforward).
    bias: f64,
    /// Current stretch factor = bias × proportional trim.
    factor_stretching: f64,
    /// Time of the previous VBlank (for the wall-clock time step in SDL/WAV).
    last_instant: Option<Instant>,
    /// Fractional budget of frames to emit: converts the continuous factor
    /// into whole slices of `SLICE` without rounding loss (otherwise the level
    /// would settle below the target and the PI would keep increasing).
    budget_output: f64,
    /// Time of the first push (simulated WAV queue).
    file_start: Option<Instant>,
    /// Frames already pushed into the simulated queue.
    frames_file: f64,
    /// Statistics.
    pub statistics: Statistics,
}

impl Default for ClockAudio {
    fn default() -> Self {
        Self {
            stretcher: StretcherWsola::default(),
            target_value: TARGET_FRAMES as f64,
            adaptive_target: None,
            buffer_value: false,
            bias: 1.0,
            factor_stretching: 1.0,
            last_instant: None,
            budget_output: 0.0,
            file_start: None,
            frames_file: 0.0,
            statistics: Statistics::default(),
        }
    }
}

impl ClockAudio {
    pub fn new() -> Self {
        Self::default()
    }

    /// Regulator with a buffer: aims at `target_frames` in total (reserve + queue).
    pub fn with_buffer(target_frames: usize) -> Self {
        let target_value = target_frames as f64;
        Self {
            target_value,
            adaptive_target: Self::adaptive_enabled().then_some(target_value),
            buffer_value: true,
            ..Self::default()
        }
    }

    fn adaptive_enabled() -> bool {
        #[cfg(target_os = "ios")]
        {
            !EXTRA_BUFFER.load(std::sync::atomic::Ordering::Relaxed)
                && std::env::var_os("FFX_AUDIO_BUFFER_TARGET_MS").is_none()
        }
        #[cfg(not(target_os = "ios"))]
        { false }
    }

    #[cfg(any(target_os = "ios", test))]
    fn set_adaptive(&mut self, enabled: bool) {
        if enabled && self.buffer_value {
            self.adaptive_target.get_or_insert(self.target_value);
        } else {
            self.adaptive_target = None;
        }
    }

    /// Clear the previous playback history and restore the startup target.
    pub fn reset(&mut self) {
        // A new route needs the same initial headroom as a cold start.
        *self = Self {
            target_value: self.target_value,
            adaptive_target: self.adaptive_target.map(|_| self.target_value),
            buffer_value: self.buffer_value,
            ..Self::default()
        };
    }

    /// Level of the simulated queue in WAV mode, in frames, from the wall clock:
    /// the consumer removes `OUT_RATE` frames per real second.
    ///
    /// `role`: give the PI the fill level of the queue (never negative: an
    /// empty queue holds 0 frames, not a negative debt).
    /// `inputs`: wall clock and cumulative `frames_file`.
    /// `outputs`: level in [0 ; +inf[ in frames.
    /// `origin`: audio1 mission §4 (WAV simulation at real rate).
    pub fn level_file_simulated(&mut self) -> f64 {
        let now_value = Instant::now();
        let start_data = *self.file_start.get_or_insert(now_value);
        let elapsed = now_value.duration_since(start_data).as_secs_f64();
        let raw_value = self.frames_file - elapsed * OUT_RATE as f64;
        // A negative level has no physical meaning and made the PI "see" a deficit
        // of -34 s (measured in pass I): the queue is simply empty.
        // The debt is also cleared (rebase): otherwise, once late, the cumulative
        // counter would stay negative for ever and the simulated level would stay
        // stuck at 0 even when production caught up with consumption
        // (seen on 15/12: file_ms=0.0 permanent at 5.76 vbl/s).
        if raw_value <= 0.0 {
            self.file_start = Some(now_value);
            self.frames_file = 0.0;
            0.0
        } else {
            raw_value
        }
    }

    /// Records the frames actually sent to the simulated queue.
    pub fn notifier_output(&mut self, frames_value: usize) {
        self.frames_file += frames_value as f64;
        self.statistics.frames_outputs += frames_value as u64;
    }

    /// Updates the regulator and returns the new stretch factor.
    ///
    /// `role`: estimate the stretch factor from the measured input rate
    /// (feedforward, without oscillating), then gently correct it with the queue level.
    /// `inputs`: `frames_level` (frames waiting), `frames_block`, `dt` (time
    /// elapsed since the previous VBlank, in seconds).
    /// `outputs`: the updated `factor_stretching`.
    /// `origin`: audio1 mission, target 2 blocks (~40 ms), PI trim bounded to ±5%.
    fn adjust(&mut self, frames_level: f64, frames_block: usize, dt: f64) {
        let ms_level = frames_level * 1000.0 / OUT_RATE as f64;
        let mut target = self.target_value;
        let mut smoothing = ALPHA_STREAM_BUFFER;
        if let Some(current) = &mut self.adaptive_target {
            // Budget the last producer interval plus three PAL blocks of headroom.
            // Raise the goal promptly under pressure. Ease back by 4 ms per second
            // of source audio, down to 100 ms. Only the normal PI trim changes the
            // queue, so no buffered speech is discarded to reach the lower goal.
            let block = FRAMES_PER_BLOCK as f64;
            let required = if frames_level < 1.5 * block {
                self.target_value
            } else {
                (dt * OUT_RATE as f64 + 3.0 * block).max(5.0 * block)
            };
            *current = (*current - frames_block as f64 * 0.004).max(required).min(self.target_value);
            target = *current;
            // Stable PAL alternates short and long intervals. Average over about
            // 20 blocks except when the queue is low or game speed has changed.
            smoothing = if frames_level < 3.0 * block || (self.bias - 1.0).abs() > 0.15 { 0.4 } else { 0.05 };
        }
        let mut gap_relative =
            ((target - frames_level) / TARGET_FRAMES as f64).clamp(-GAP_MAX, GAP_MAX);
        let (alpha, zone, estimate_min) = if self.buffer_value {
            gap_relative -= gap_relative.clamp(-REPOS_LEVEL_BUFFER, REPOS_LEVEL_BUFFER);
            (smoothing, ZONE_NEUTRAL_BUFFER, ESTIMATE_MIN_BUFFER)
        } else {
            (ALPHA_STREAM, 0.0, STRETCHING_MIN)
        };

        // Feedforward: if the game produces 960 frames in `dt` s, the consumer
        // asks for 48 000 × dt; their ratio is the stretch needed.
        if frames_block > 0 && dt > 0.0 {
            // Instantaneous rate (reactive under jitter), then smoothing by ALPHA_STREAM;
            // the cumulative average would mask changes of speed.
            let rate_producer = frames_block as f64 / dt;
            if rate_producer > 1.0 {
                let estimate = (OUT_RATE as f64 / rate_producer)
                    .clamp(estimate_min, STRETCHING_MAX);
                if self.statistics.frames_inputs == frames_block as u64 {
                    // First VBlank: the estimate is taken as it is, so that
                    // a 1 s deficit does not build up at start-up.
                    self.bias = estimate;
                } else {
                    self.bias += alpha * (estimate - self.bias);
                }
            }
        }

        // PI trim: the queue level refines the estimate, with a soft correction
        // bounded to ±5% (absorbs the jitter without changing the pitch).
        self.statistics.report_value =
            (1.0 + GAIN_P * gap_relative).clamp(REPORT_MIN, REPORT_MAX);
        let bias = if (self.bias - 1.0).abs() < zone { 1.0 } else { self.bias };
        self.factor_stretching =
            (bias * self.statistics.report_value).clamp(STRETCHING_MIN, STRETCHING_MAX);
        self.statistics.stretching = self.factor_stretching;
        self.statistics.ms_level = ms_level;
        // An empty queue (0 frames, floor value since the fix) counts as
        // under-supply: it is the only observable state where the consumer
        // had to wait. SDL and simulated WAV are thus consistent.
        if frames_level <= 0.0 {
            self.statistics.under_feeds += 1;
        }
    }

    /// A menu stops the producer. Keep the pending audio and the speed estimate,
    /// but do not interpret the time spent in the menu as a slow VBlank.
    #[cfg(any(target_os = "ios", test))]
    pub(crate) fn resume_after_menu(&mut self) {
        #[cfg(target_os = "ios")]
        self.set_adaptive(Self::adaptive_enabled());
        self.last_instant = None;
    }

    /// Pushes a stereo block (time step taken from the wall clock).
    /// Used by `AudioOut::push`; the tests use `push_with_dt`.
    pub fn push_value(&mut self, block_value: &[i16], frames_level: f64) -> Vec<i16> {
        let now_value = Instant::now();
        let dt = match self.last_instant {
            Some(previous) => now_value
                .duration_since(previous)
                .as_secs_f64()
                .clamp(0.001, 1.0),
            None => DT_INITIAL,
        };
        self.last_instant = Some(now_value);
        self.push_with_dt(block_value, frames_level, dt)
    }

    /// Pushes a stereo block with an explicit time step (tests, replay).
    ///
    /// `role`: single entry point of the regulation (SDL and simulated WAV).
    /// `inputs`: `block_value` (interleaved i16), `frames_level` (queue level),
    /// `dt` (seconds since the previous VBlank).
    /// `outputs`: interleaved i16 frames to put into the queue.
    /// `origin`: called from `AudioOut::push` (audio.rs:726).
    pub fn push_with_dt(&mut self, block_value: &[i16], frames_level: f64, dt: f64) -> Vec<i16> {
        let frames_block = block_value.len() / 2;
        self.statistics.frames_inputs += frames_block as u64;
        self.stretcher.add_value(block_value);

        self.adjust(frames_level, frames_block, dt);

        // The number of frames to emit comes from the factor (rate), not from the
        // instantaneous level: the level only serves the PI. The fractional budget avoids
        // the rounding that would make the regulator oscillate around the target.
        self.budget_output += frames_block as f64 * self.factor_stretching;
        self.budget_output = self
            .budget_output
            .min(SLICE as f64 * SLICES_MAX_PER_PUSH as f64);
        let mut wanted = (self.budget_output / SLICE as f64) as isize;
        if wanted > SLICES_MAX_PER_PUSH as isize {
            wanted = SLICES_MAX_PER_PUSH as isize;
        }

        // Buffer overflow: we cut with a fade (in the next slice) rather than drop sharply.
        if self.stretcher.available_frames() > INPUT_MAX {
            let a_cut = self.stretcher.available_frames() - INPUT_MAX + SLICE;
            self.stretcher.cut(a_cut);
            self.statistics.blocks_jetes += 1;
        }

        // Same number of frames emitted, but more input read: the delay is absorbed without changing the pitch.
        let wait_value = self.stretcher.available_frames().saturating_sub(frames_block);
        // The queue measurement excludes WSOLA input. Leave a full 20 ms
        // window plus its 10 ms overlap before applying the existing catch-up.
        let waiting_limit = if self.adaptive_target.is_some() { WINDOW + OVERLAP } else { REPOS_INPUT };
        let catch_up = match wait_value {
            a if a > 8 * REPOS_INPUT => 0.8,
            a if a > waiting_limit => 0.94,
            _ => 1.0,
        };
        let mut output = Vec::with_capacity(wanted.max(0) as usize * SLICE * 2);
        for _ in 0..wanted.max(0) {
            let Some(frames_value) = self.stretcher.produce_slice(self.factor_stretching * catch_up, &mut output) else { break };
            // We debit the frames actually emitted: the first slice is shorter.
            self.budget_output = (self.budget_output - frames_value as f64).max(0.0);
        }
        self.statistics.joins = self.stretcher.joins;
        output
    }
}

#[cfg(test)]
mod tests_wsola {
    use super::*;

    #[test]
    fn menu_time_does_not_stretch_the_next_block() {
        let mut clock = ClockAudio::with_buffer(8640);
        let pcm = [7i16; 1920];
        for _ in 0..20 { clock.push_with_dt(&pcm, 8640.0, 0.020); }
        let pending = clock.stretcher.available_frames();
        let inputs = clock.statistics.frames_inputs;
        clock.last_instant = Instant::now().checked_sub(std::time::Duration::from_secs(1));
        clock.resume_after_menu();
        assert_eq!(clock.stretcher.available_frames(), pending);
        assert_eq!(clock.statistics.frames_inputs, inputs);
        clock.push_value(&pcm, 8640.0);
        assert!((clock.statistics.stretching - 1.0).abs() < 1e-6);
    }

    fn adaptive_clock() -> ClockAudio {
        let mut clock = ClockAudio::with_buffer(8640);
        clock.set_adaptive(true);
        clock
    }

    #[test]
    fn changing_buffer_preference_preserves_speech_and_clock_history() {
        let mut clock = adaptive_clock();
        for _ in 0..300 { clock.push_with_dt(&[7; 1920], 6600.0, 0.020); }
        let level = clock.adaptive_target.unwrap();
        assert!(level < 8640.0);
        let waiting = clock.stretcher.available_frames();
        let inputs = clock.statistics.frames_inputs;
        clock.set_adaptive(true);
        assert_eq!(clock.adaptive_target, Some(level));
        clock.set_adaptive(false);
        assert_eq!(clock.adaptive_target, None);
        clock.set_adaptive(true);
        assert_eq!(clock.adaptive_target, Some(8640.0));
        assert_eq!(clock.stretcher.available_frames(), waiting);
        assert_eq!(clock.statistics.frames_inputs, inputs);
        let mut unbuffered = ClockAudio::new();
        unbuffered.set_adaptive(true);
        assert_eq!(unbuffered.adaptive_target, None);
    }

    #[test]
    fn adaptive_resume_keeps_audio_but_a_route_reset_starts_cold() {
        let mut clock = adaptive_clock();
        let block = [7i16; 1920];
        for _ in 0..1500 { clock.push_with_dt(&block, 4800.0, 0.020); }
        assert_eq!(clock.adaptive_target, Some(4800.0));
        let waiting = clock.stretcher.available_frames();
        clock.last_instant = Instant::now().checked_sub(std::time::Duration::from_secs(5));
        clock.resume_after_menu();
        assert_eq!(clock.stretcher.available_frames(), waiting);
        clock.push_value(&block, 4800.0);
        assert_eq!(clock.adaptive_target, Some(4800.0));
        assert_eq!(clock.statistics.stretching, 1.0);

        clock.reset();
        assert_eq!(clock.adaptive_target, Some(8640.0));
        assert_eq!(clock.stretcher.available_frames(), 0);
        assert!(clock.stretcher.queue_output.is_empty());
        let mut cold = adaptive_clock();
        for i in 0..12 {
            let level = (i * 720) as f64;
            assert_eq!(clock.push_with_dt(&[0; 1920], level, 0.020), cold.push_with_dt(&[0; 1920], level, 0.020));
        }
    }

    #[test]
    fn adaptive_queue_handles_producer_jitter_and_short_slowdowns() {
        use crate::audio_buffer::{AudioBuffer, ConfigurationBuffer};
        let mut clock = adaptive_clock();
        let mut buffer = AudioBuffer::new(ConfigurationBuffer::with_thresholds_ms(180.0, 240.0, 180.0, 360.0));
        let (mut queued, mut due, mut started) = (0usize, 0usize, false);
        for i in 0..4200 {
            // Each iteration produces 960 frames and the simulated output
            // consumes whole 1024-frame callbacks, including across a stall.
            let ms = match i {
                1600 => 80,
                1601..=1603 => 1,
                2300..=2324 => 40,
                2800..=2849 => 10,
                _ if i % 2 == 0 => 12,
                _ => 28,
            };
            due += ms * 48;
            while due >= 1024 {
                if started { assert!(queued >= 1024, "short callback at block {i}"); }
                queued = queued.saturating_sub(1024);
                due -= 1024;
            }
            let level = queued + buffer.frames_in_reserve();
            let output = clock.push_with_dt(&[0; 1920], level as f64, ms as f64 / 1000.0);
            queued += buffer.push_with_level(&output, queued as f64).len() / 2;
            started |= queued != 0;
            if i == 1500 { assert_eq!(clock.adaptive_target, Some(4800.0)); }
            if i == 1600 { assert!(clock.adaptive_target.unwrap() >= 6720.0); }
        }
        assert_eq!(clock.adaptive_target, Some(4800.0));
        assert_eq!(buffer.statistics.reprimings, 0);
        assert_eq!(buffer.statistics.removals_frames, 0);
        assert!(queued + buffer.frames_in_reserve() < 48 * 150);
    }

    /// Original direct computation, witness of `best_depalage`.
    fn witness(
        e: &StretcherWsola,
        position: usize,
        depalage_min: isize,
        depalage_max: isize,
    ) -> isize {
        let reference = &e.queue_output;
        let mut best = depalage_min;
        let mut best_score = f64::NEG_INFINITY;

        for depalage in depalage_min..=depalage_max {
            let start_data = (position as isize + depalage) as usize;
            let mut product = 0.0f64;
            let mut energy_ref = 0.0f64;
            let mut new_energy = 0.0f64;
            for i in (0..OVERLAP).step_by(CORRELATION_STEP) {
                let reference_i = StretcherWsola::mono(reference, i);
                let new_i = StretcherWsola::mono(&e.input, start_data + i);
                product += reference_i * new_i;
                energy_ref += reference_i * reference_i;
                new_energy += new_i * new_i;
            }
            let denominator = (energy_ref * new_energy).sqrt();
            let score = if denominator < EPSILON_CORRELATION {
                0.0
            } else {
                product / denominator
            };
            if score > best_score {
                best_score = score;
                best = depalage;
            }
        }
        best
    }


    #[test]
    fn search_identical_at_direct_computation() {
        let mut seed_value = 1u32;
        let mut random = |ampli: i32| { seed_value = seed_value.wrapping_mul(1664525).wrapping_add(1013904223); ((seed_value >> 16) as i32 % (2 * ampli + 1) - ampli) as i16 };
        for cas in 0..60 {
            let ampli = [0, 1, 40, 3000, 32767][cas % 5];
            let mut e = ClockAudio::new().stretcher;
            e.queue_output = (0..OVERLAP * 2).map(|_| random(ampli)).collect();
            e.input = (0..4000 * 2).map(|i| if cas % 2 == 0 { random(ampli) } else { ((i as f64 * 0.013).sin() * ampli as f64) as i16 }).collect();
            for (a, b) in [(-192, 192), (0, 192), (-5, 0), (-1, 1), (0, 0)] {
                assert_eq!(e.best_depalage(400, a, b), witness(&e, 400, a, b), "cas {cas} {a}..{b}");
            }
        }
    }

    /// Ten minutes of play whose sound is a bit too long or irregular: the delay must not grow.
    #[test]
    fn lag_clamp_on_duration() {
        for (name_value, frames_value, gigue) in [("exact", 960, 0.0), ("+2,2 %", 981, 0.0), ("+2,2 % irregulier", 981, 0.012), ("+4 %", 998, 0.012), ("exact irregulier", 960, 0.018)] {
            let block_value: Vec<i16> = (0..frames_value * 2).map(|i| ((i as f64 * 0.03).sin() * 8000.0) as i16).collect();
            let mut h = ClockAudio::with_buffer(8640);
            let (mut file, mut worst, mut random_value) = (0.0f64, 0.0f64, 1u32);
            for vbl in 0..12_000 {
                random_value = random_value.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                let dt = 0.02 + gigue * ((random_value >> 16) as f64 / 32_768.0 - 1.0);
                file = (file - dt * OUT_RATE as f64).max(0.0);
                file += (h.push_with_dt(&block_value, file, dt).len() / 2) as f64;
                let ms = (file + h.stretcher.available_frames() as f64) / 48.0;
                worst = worst.max(ms);
                if vbl % 3000 == 2999 { eprintln!("{name_value} {} min: queue {:.0} ms, stretcher {:.0} ms", (vbl + 1) / 3000, file / 48.0, h.stretcher.available_frames() as f64 / 48.0); }
            }
            assert!(worst < 400.0, "{name_value}: {worst} ms late");
        }
    }

    /// Total delay (stretcher + queue) 10 s after a slow passage: nothing of the incident must remain.
    #[test]
    fn lag_catch_up_after_slow_passage() {
        let block_value: Vec<i16> = (0..960 * 2).map(|i| ((i as f64 * 0.03).sin() * 8000.0) as i16).collect();
        for (name_value, incident) in [("stable", vec![]), ("10 vbl/s 6 s", vec![0.1; 60]), ("6 vbl/s 10 s", vec![0.166; 60]),
            ("stops of 0.4 s then bursts", [vec![0.4], vec![0.002; 19]].concat().repeat(20)),
            ("stops of 1 s then bursts", [vec![1.0], vec![0.002; 8]].concat().repeat(20))] {
            let mut h = ClockAudio::with_buffer(8640);
            let mut file = 0.0f64;
            let mut step = |h: &mut ClockAudio, dt: f64| {
                file = (file - dt * OUT_RATE as f64).max(0.0);
                file += (h.push_with_dt(&block_value, file, dt).len() / 2) as f64;
                (file, h.stretcher.available_frames() as f64)
            };
            for _ in 0..200 { step(&mut h, 0.02); }
            for dt in incident { step(&mut h, dt); }
            let mut end_value = (0.0, 0.0);
            for _ in 0..500 { end_value = step(&mut h, 0.02); }
            let ms = (end_value.0 + end_value.1) / 48.0;
            eprintln!("{name_value}: queue {:.0} ms, stretcher {:.0} ms", end_value.0 / 48.0, end_value.1 / 48.0);
            assert!(ms < 260.0, "{name_value}: {ms} ms late");
        }
    }

    /// Measures the frequency of a stereo signal by zero crossings (channel G).
    fn frequency_per_passages(signal: &[i16]) -> f64 {
        let mut passages = 0usize;
        let mut previous = signal[0] as i64;
        for i in (2..signal.len()).step_by(2) {
            let current = signal[i] as i64;
            // One count per period: the rising crossings (the falling ones would give
            // double the real frequency).
            if previous <= 0 && current > 0 {
                passages += 1;
            }
            previous = current;
        }
        let seconds = (signal.len() / 2) as f64 / OUT_RATE as f64;
        passages as f64 / seconds
    }

    /// Largest discontinuity between two consecutive samples of channel G.
    fn plus_large_discontinuity(signal: &[i16]) -> i64 {
        let mut max = 0i64;
        let mut previous = signal[0] as i64;
        for i in (2..signal.len()).step_by(2) {
            let current = signal[i] as i64;
            max = max.max((current - previous).abs());
            previous = current;
        }
        max
    }

    /// Full regulator: 440 Hz sine at 70%, 100%, 130%, then random jitter
    /// ±30%, simulated queue consumed at 48 kHz. Mission criteria:
    /// 0 under-supply after 1 s, 0 block dropped, 440 Hz ±1%, no click.
    #[test]
    fn regulator_sinus_rate_variable() {
        for speed in [0.7f64, 1.0, 1.3] {
            let mut clock = ClockAudio::new();
            let mut level_value = 0.0f64;
            let mut phase = 0.0f64;
            let mut output = Vec::new();
            let mut time_value = 0.0f64;
            let mut under_alim_after_startup = 0u64;

            for _ in 0..600 {
                let mut block_value = Vec::with_capacity(960 * 2);
                for _ in 0..960 {
                    let v = (20_000.0 * phase.sin()) as i16;
                    block_value.push(v);
                    block_value.push(v);
                    phase += 2.0 * std::f64::consts::PI * 440.0 / OUT_RATE as f64;
                }
                let dt = 1.0 / (50.0 * speed);
                let process = clock.push_with_dt(&block_value, level_value, dt);
                let frames_value = process.len() / 2;
                output.extend_from_slice(&process);
                clock.notifier_output(frames_value);
                level_value += frames_value as f64;

                time_value += dt;
                level_value -= dt * OUT_RATE as f64;
                if time_value > 1.0 && level_value < 0.0 {
                    under_alim_after_startup += 1;
                }
            }
            let blocks_jetes = clock.statistics.blocks_jetes;
            let frequency = frequency_per_passages(&output);
            let discontinuity = plus_large_discontinuity(&output);
            assert_eq!(under_alim_after_startup, 0, "underfeed at {speed}");
            assert_eq!(blocks_jetes, 0, "blocks dropped at {speed}");
            assert!((frequency - 440.0).abs() <= 4.4, "frequency {frequency} Hz at {speed}");
            assert!(discontinuity < 6000, "discontinuity {discontinuity} at {speed}");
        }
    }

    /// At real speed or above (≥ 50 vbl/s), the producer already supplies
    /// 48 kHz: the stretch must stay ~1.0 and the queue level positive.
    #[test]
    fn speed_real_without_stretching() {
        for vbl_hz in [50.0f64, 60.0, 75.0] {
            let mut clock = ClockAudio::new();
            // We start from the target: this test measures the steady state, not the start-up.
            let mut level_value = TARGET_FRAMES as f64;
            let dt = 1.0 / vbl_hz;
            let frames_value = (OUT_RATE as f64 * dt).round() as usize;
            let block_value = vec![0i16; frames_value * 2];
            for _ in 0..200 {
                let process = clock.push_with_dt(&block_value, level_value, dt);
                let rendered = process.len() / 2;
                clock.notifier_output(rendered);
                level_value += rendered as f64;
                level_value -= dt * OUT_RATE as f64;
            }
            let stretching = clock.statistics.stretching;
            assert!(
                (stretching - 1.0).abs() <= 0.05,
                "stretch {stretching:.3} at {vbl_hz} vbl/s (expected ≈1)"
            );
            assert!(clock.statistics.under_feeds <= 3,
                "underfeed {} at {vbl_hz} vbl/s", clock.statistics.under_feeds);
            assert!(clock.statistics.blocks_jetes == 0, "block dropped at {vbl_hz} vbl/s");
        }
    }

    /// Random jitter ±30%: the rate varies at each VBlank between 70% and
    /// 130%. The regulator must smooth without a gap, without a jump and without changing
    /// the pitch (frequency measured over the whole output).
    #[test]
    fn regulator_gigue_random() {
        let mut clock = ClockAudio::new();
        let mut level_value = 0.0f64;
        let mut phase = 0.0f64;
        let mut output = Vec::new();
        let mut time_value = 0.0f64;
        let mut under_alim_after_startup = 0u64;
        // Linear congruential generator: reproducible, without dependency.
        let mut seed_value = 12_345u64;
        for _ in 0..600 {
            seed_value = seed_value.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
            let random_draw = (seed_value >> 40) as f64 / (1u64 << 24) as f64; // 0 .. 1
            let speed = 0.7 + 0.6 * random_draw;
            let dt = 1.0 / (50.0 * speed);
            let mut block_value = Vec::with_capacity(960 * 2);
            for _ in 0..960 {
                let v = (20_000.0 * phase.sin()) as i16;
                block_value.push(v);
                block_value.push(v);
                phase += 2.0 * std::f64::consts::PI * 440.0 / OUT_RATE as f64;
            }
            let process = clock.push_with_dt(&block_value, level_value, dt);
            let frames_value = process.len() / 2;
            output.extend_from_slice(&process);
            clock.notifier_output(frames_value);
            level_value += frames_value as f64;
            time_value += dt;
            level_value -= dt * OUT_RATE as f64;
            if time_value > 1.0 && level_value < 0.0 {
                under_alim_after_startup += 1;
            }
        }
        let frequency = frequency_per_passages(&output);
        let discontinuity = plus_large_discontinuity(&output);
        assert_eq!(under_alim_after_startup, 0, "underfeed under jitter");
        assert_eq!(clock.statistics.blocks_jetes, 0, "block dropped under jitter");
        assert!((frequency - 440.0).abs() <= 4.4, "frequency {frequency} Hz under jitter");
        assert!(discontinuity < 6000, "discontinuity {discontinuity} under jitter");
    }

    /// At normal speed the stretcher is neutral: output = input to the sample, no join,
    /// despite the jitter of the VBlanks and the ripple of the level read.
    #[test]
    fn exact_copy_back_normal_speed() {
        // Simulate ripple at the current equilibrium. Holding the measured
        // queue at 180 ms after the target falls tests correction instead.
        for target in [None, Some(4800.0)] {
            let mut clock = ClockAudio::with_buffer(8640);
            clock.adaptive_target = target;
            check_neutral_copy(clock, target.unwrap_or(8640.0));
        }
    }

    fn check_neutral_copy(mut clock: ClockAudio, target: f64) {
        let mut seed_value = 7u32;
        let (mut input, mut output): (Vec<i16>, Vec<i16>) = (Vec::new(), Vec::new());
        for k in 0..500 {
            let block_value: Vec<i16> = (0..960 * 2)
                .map(|_| {
                    seed_value = seed_value.wrapping_mul(1664525).wrapping_add(1013904223);
                    (seed_value >> 16) as i16
                })
                .collect();
            input.extend_from_slice(&block_value);
            let dt = if k % 2 == 0 { 0.0195 } else { 0.0205 };
            output.extend(clock.push_with_dt(&block_value, target + if k % 3 == 0 { 500.0 } else { -500.0 }, dt));
        }
        assert_eq!(clock.statistics.joins, 0);
        assert!(input.len() - output.len() <= WINDOW * 2 * 2, "late {}", (input.len() - output.len()) / 2);
        assert!(output[..] == input[..output.len()], "the output must copy the input");
    }

    /// Filtered noise (no phase to find) played at 80%: each join goes through the fade, so
    /// no jump larger than those of the signal. The old end-to-end join clicked here.
    #[test]
    fn joins_without_click() {
        let mut seed_value = 99u32;
        let (mut a, mut b) = (0.0f64, 0.0f64);
        let mut input: Vec<i16> = Vec::new();
        for _ in 0..OUT_RATE as usize {
            seed_value = seed_value.wrapping_mul(1664525).wrapping_add(1013904223);
            a += 0.02 * ((seed_value >> 16) as i16 as f64 - a);
            b += 0.02 * (a - b);
            input.extend([(b * 4.0) as i16; 2]);
        }
        let mut stretcher = StretcherWsola::default();
        stretcher.add_value(&input);
        let mut output = Vec::new();
        while stretcher.produce_slice(1.25, &mut output).is_some() {}
        assert!(stretcher.joins > 10, "joins {}", stretcher.joins);
        let (before_value, after) = (plus_large_discontinuity(&input), plus_large_discontinuity(&output));
        let pic = input.iter().map(|v| (*v as i64).abs()).max().unwrap();
        assert!(after <= before_value * 2 + pic / 100, "jump {after} (signal {before_value}, peak {pic})");
    }

    /// A 440 Hz sine stretched ×2.75 must keep its frequency (measured by
    /// zero crossings) and show no discontinuity between slices.
    #[test]
    fn stretching_keep_frequency() {
        let mut stretcher = StretcherWsola::default();
        let mut phase = 0.0f64;
        let mut input = Vec::new();
        for _ in 0..(OUT_RATE as usize * 2) {
            let v = (20_000.0 * (phase).sin()) as i16;
            input.push(v);
            input.push(v);
            phase += 2.0 * std::f64::consts::PI * 440.0 / OUT_RATE as f64;
        }
        stretcher.add_value(&input);
        let mut output = Vec::new();
        while stretcher.produce_slice(2.75, &mut output).is_some() {
            if output.len() / 2 > OUT_RATE as usize {
                break;
            }
        }
        assert!(output.len() > OUT_RATE as usize * 2, "enough output");
        let frequency = frequency_per_passages(&output);
        assert!((frequency - 440.0).abs() <= 4.4, "frequency {frequency} Hz outside ±1 %");
    }
}
