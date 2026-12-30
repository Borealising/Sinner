//! Software anti-crackle audio buffer (audio mission, 15/12, redesign
//! after the supervisor's measurement on the evening of 15/12): it absorbs the jitter of
//! production (irregular VBlanks) before the output queue, instead of
//! letting it empty (clicks) or overflow (block skips).
//!
//! Role: insert a latency reserve between the producer (one block per
//! VBlank, already processed by the PI+WSOLA clock if active) and the
//! destination queue (real SDL, or simulated queue in `FFX_AUDIO_WAV` mode).
//! Inputs: the i16 stereo 48 kHz frames and the current level of the
//! destination queue in frames (SDL measured by the caller, or simulated here).
//! Outputs: the frames actually released to the queue.
//! Origin: user request of 15/12 ("the sound crackles, load it into a
//! buffer"), chain `sound.rs` -> `audio.rs:AudioOut::push`.
//!
//! Algorithm:
//!  1. pre-fill: at start-up, we accumulate `PRIME` ms before the
//!     first release (no gap: nothing has played yet);
//!  2. steady state: everything goes straight into the queue, up to the `TOP` threshold.
//!     Only the queue plays during a pause of the producer: a frame kept
//!     here would delay the sound without protecting anything (the old
//!     180 ms reserve brought the real delay to ~400 ms). The PI clock holds the total
//!     (reserve + queue) at the target;
//!  3. queue emptied (loading, pause, blocked window): we hold back up to
//!     `PRIME`/2, then resume with a fade: a single silence instead of a
//!     series of crackles;
//!  4. lasting drift: beyond `MAX` ms of reserve, the oldest frames are removed
//!     with a 5 ms chained fade: never a hard cut.
//!
//! Simulation of the WAV mode (wall clock, like that of the PI clock):
//! the simulated consumer removes 48 000 frames/s from the first
//! release. Two corrections compared with v1 (bug measured on 15/12):
//! the "debt" is reset to zero when the simulated queue empties (otherwise the
//! level stays stuck at 0 for ever on a slow host: 5.76 vbl/s measured
//! on the server, i.e. 8352 frames of demand per block for ~2400 produced
//! after stretching x2.1 — no buffer can feed a wall-clock consumer
//! 4x faster than the producer), and the level read by the statistics
//! is the **total reserve + queue** (what is left to play, wherever it is).
//!
//! Added latency: the target (180 ms by default, 250 at most). Everything
//! is adjustable through the environment.
//! `FFX_AUDIO_BUFFER` absent or `0`: no buffer, history unchanged.

use std::collections::VecDeque;
use std::time::Instant;

use crate::audio::OUT_RATE;

// ---------------------------------------------------------------------------
// Named constants (all in milliseconds or in frames, depending on the name)
// ---------------------------------------------------------------------------
/// Fill target of the queue, in ms (held by the PI clock).
pub const TARGET_MS_DEFAULT: f64 = 180.0;
/// High hysteresis threshold, in ms: beyond it, no release.
pub const TOP_MS_DEFAULT: f64 = 240.0;
/// Reserve accumulated before the first release, in ms (half of it after a flush).
pub const PRIME_MS_DEFAULT: f64 = 180.0;
/// Maximum capacity of the reserve before a forced removal, in ms.
pub const MAX_MS_DEFAULT: f64 = 360.0;
/// Lower bound of the adjustable target (avoids a ridiculous, costly buffer).
const TARGET_MS_MIN: f64 = 40.0;
/// Upper bound of the adjustable target: accepted latency ceiling (~250 ms).
const TARGET_MS_MAX: f64 = 250.0;
/// Duration of the fades (forced removal, resume after a flush): 5 ms.
const FADE_FRAMES: usize = (OUT_RATE as usize * 5) / 1000;
/// Frames of a VBlank block at 50 Hz: "more than 4 blocks" threshold of the stats.
pub const FRAMES_PER_BLOCK_VBL: usize = 960;
/// "More than 4 blocks waiting" threshold of the queue statistics, in frames.
pub const THRESHOLD_4_PLUS_BLOCKS_FRAMES: f64 = 4.0 * FRAMES_PER_BLOCK_VBL as f64;

/// Converts a duration in ms into a number of stereo frames at 48 kHz.
fn ms_in_frames(ms: f64) -> usize {
    (ms * OUT_RATE as f64 / 1000.0).round().max(0.0) as usize
}

/// Converts a number of frames into a duration in ms.
fn frames_in_ms(frames_value: f64) -> f64 {
    frames_value * 1000.0 / OUT_RATE as f64
}

// ---------------------------------------------------------------------------
// Configuration (thresholds, read from the environment by default)
// ---------------------------------------------------------------------------
/// Buffer thresholds, in stereo frames. Build via
/// `ConfigurationBuffer::with_thresholds_ms` (bounds applied) or
/// `from_env_value`; the tests build the structure literally.
#[derive(Clone, Debug)]
pub struct ConfigurationBuffer {
    /// FFX_AUDIO_BUFFER=1: buffer active. Otherwise the pushes are pass-through.
    pub active_value: bool,
    /// Targeted fill of the destination queue, in frames.
    pub target_frames: usize,
    /// High hysteresis threshold (no more release), in frames.
    pub top_frames: usize,
    /// Pre-fill reserve, in frames.
    pub prime_frames: usize,
    /// Maximum reserve before a forced removal with fade, in frames.
    pub max_frames: usize,
}

impl ConfigurationBuffer {
    /// Builds a configuration from thresholds in milliseconds, bounded:
    /// target in [40 ; 250] ms, high in [target ; target+500 ms],
    /// prime in [1 frame ; max], max >= prime. Outlandish values or NaN
    /// fall back to the defaults rather than produce an inoperative buffer.
    pub fn with_thresholds_ms(target_ms: f64, top_ms: f64, prime_ms: f64, max_ms: f64) -> Self {
        let target_ms = clamp_ms(target_ms, TARGET_MS_DEFAULT, TARGET_MS_MIN, TARGET_MS_MAX);
        let top_ms = clamp_ms(top_ms, TOP_MS_DEFAULT, target_ms, target_ms + 500.0);
        let max_ms = clamp_ms(max_ms, MAX_MS_DEFAULT, 1.0, 5000.0);
        let prime_ms = clamp_ms(prime_ms, PRIME_MS_DEFAULT, 0.001, max_ms);
        Self {
            active_value: true,
            target_frames: ms_in_frames(target_ms),
            top_frames: ms_in_frames(top_ms),
            prime_frames: ms_in_frames(prime_ms).max(1),
            max_frames: ms_in_frames(max_ms).max(1),
        }
    }

    /// Configuration read from the environment:
    /// `FFX_AUDIO_BUFFER` (1 = active), `FFX_AUDIO_BUFFER_TARGET_MS`,
    /// `_HAUT_MS`, `_PRIME_MS`, `_MAX_MS`.
    pub fn from_env_value() -> Self {
        let mut config = Self::with_thresholds_ms(
            read_ms_env("FFX_AUDIO_BUFFER_TARGET_MS", TARGET_MS_DEFAULT),
            read_ms_env("FFX_AUDIO_BUFFER_HIGH_MS", TOP_MS_DEFAULT),
            read_ms_env("FFX_AUDIO_BUFFER_PRIME_MS", PRIME_MS_DEFAULT),
            read_ms_env("FFX_AUDIO_BUFFER_MAX_MS", MAX_MS_DEFAULT),
        );
        config.active_value = std::env::var("FFX_AUDIO_BUFFER").map(|v| v == "1").unwrap_or(false);
        config
    }
}

/// Bounds a duration: NaN/infinite -> default, otherwise clamp to [min ; max].
fn clamp_ms(value: f64, default_value: f64, min: f64, max: f64) -> f64 {
    if value.is_finite() {
        value.clamp(min, max)
    } else {
        default_value.clamp(min, max)
    }
}

/// Reads a duration in ms from the environment, default if absent/unreadable.
fn read_ms_env(name_value: &str, default_value: f64) -> f64 {
    std::env::var(name_value).ok().and_then(|v| v.parse::<f64>().ok()).unwrap_or(default_value)
}

// ---------------------------------------------------------------------------
// Statistics of the destination queue (diagnostic FFX_AUDIO_STATS)
// ---------------------------------------------------------------------------
/// Counters of the total level waiting (buffer reserve + destination
/// queue), sampled at each pushed block. Without a buffer, the
/// reserve is zero and the total is the level of the queue alone (history).
#[derive(Clone, Debug, Default)]
pub struct StatisticsFile {
    /// Number of samples taken (one per block, destination present).
    pub measurements_value: u64,
    /// Sum of the totals (reserve + queue) in frames, for the average.
    sum_total_frames: f64,
    /// Sum of the reserves alone in frames, for `reserve_moy_ms`.
    sum_reserve_frames: f64,
    /// Smallest total seen, in frames (infinite until a measurement).
    pub min_frames: f64,
    /// Largest total seen, in frames.
    pub max_frames: f64,
    /// VBlanks where reserve + queue were empty while the output was already
    /// playing (pre-fills do not count: nothing plays yet).
    pub flushes: u64,
    /// VBlanks where the queue alone exceeded 4 blocks (3840 frames = 80 ms).
    pub plus_de_4_blocs: u64,
    /// True as soon as at least one block has been released to the destination.
    free_already: bool,
}

impl StatisticsFile {
    /// Records a sample: level of the destination queue and buffer reserve
    /// (0 without a buffer), before/after the block depending on the mode
    /// (see `AudioOut::push`).
    ///
    /// `role`: feed the min/max/average of the total waiting and the
    /// flush / overrun counters, without mis-counting the initial flush
    /// (queue empty before the first sound, or during a pre-fill,
    /// is not a gap).
    pub fn sample(&mut self, level_file_frames: f64, reserve_frames: f64, buffer_in_priming: bool) {
        if !level_file_frames.is_finite() || !reserve_frames.is_finite() {
            return;
        }
        let file_level = level_file_frames.max(0.0);
        let reserve = reserve_frames.max(0.0);
        let total = file_level + reserve;
        self.measurements_value += 1;
        self.sum_total_frames += total;
        self.sum_reserve_frames += reserve;
        if self.measurements_value == 1 {
            self.min_frames = total;
        } else if total < self.min_frames {
            self.min_frames = total;
        }
        if total > self.max_frames {
            self.max_frames = total;
        }
        if total <= 0.0 && !buffer_in_priming && self.free_already {
            self.flushes += 1;
        }
        if file_level > THRESHOLD_4_PLUS_BLOCKS_FRAMES {
            self.plus_de_4_blocs += 1;
        }
    }

    /// Declares frames actually released to the destination (enables the
    /// counting of flushes: from here on, waiting at empty is a gap).
    pub fn notifier_liberation(&mut self, frames_value: usize) {
        if frames_value > 0 {
            self.free_already = true;
        }
    }

    /// Average total waiting, in frames (0 if no measurement).
    pub fn average_frames(&self) -> f64 {
        if self.measurements_value == 0 {
            0.0
        } else {
            self.sum_total_frames / self.measurements_value as f64
        }
    }

    /// Average reserve of the buffer, in frames (0 without buffer or measurement).
    pub fn reserve_average_frames(&self) -> f64 {
        if self.measurements_value == 0 {
            0.0
        } else {
            self.sum_reserve_frames / self.measurements_value as f64
        }
    }
}

/// Statistics specific to the buffer (in addition to those of the queue).
#[derive(Clone, Debug, Default)]
pub struct StatisticsBuffer {
    /// Frames received into the reserve.
    pub frames_received: u64,
    /// Frames released to the queue.
    pub frames_freed: u64,
    /// Re-primings (queue found empty: silence heard).
    pub reprimings: u64,
    /// Forced removals for drift (reserve beyond the maximum).
    pub removals_events: u64,
    /// Frames discarded by these removals.
    pub removals_frames: u64,
    /// Occupation of the reserve at the last call, in ms.
    pub level_buffer_ms: f64,
    /// Configured target, in ms (for the diagnostic line).
    pub target_ms: f64,
}

/// Formats the `AUDIO-FILE …` diagnostic line (every 250 VBlanks
/// when `FFX_AUDIO_STATS=1`, see `audio.rs:AudioOut::push`).
///
/// `role`: make the flushes (cause of the clicks), the total waiting (reserve + queue)
/// and the average reserve visible at a glance.
/// `output`: `AUDIO-FILE min_ms=… max_ms=… moy_ms=… reserve_moy_ms=… …`.
pub fn line_diagnostic_file(
    file: &StatisticsFile,
    buffer_value: Option<&StatisticsBuffer>,
    buffer_in_priming: bool,
) -> String {
    let mut line_value = format!(
        "AUDIO-FILE min_ms={:.1} max_ms={:.1} mean_ms={:.1} reserve_mean_ms={:.1} flushes={} more_than_4_blocks={} samples={}",
        frames_in_ms(file.min_frames),
        frames_in_ms(file.max_frames),
        frames_in_ms(file.average_frames()),
        frames_in_ms(file.reserve_average_frames()),
        file.flushes,
        file.plus_de_4_blocs,
        file.measurements_value,
    );
    if let Some(stats_buffer) = buffer_value {
        line_value.push_str(&format!(
            " ms_buffer={:.1} target_ms={:.1} priming={} reprimes={} removals_frames={}",
            stats_buffer.level_buffer_ms,
            stats_buffer.target_ms,
            if buffer_in_priming { 1 } else { 0 },
            stats_buffer.reprimings,
            stats_buffer.removals_frames,
        ));
    }
    line_value
}

// ---------------------------------------------------------------------------
// The buffer itself
// ---------------------------------------------------------------------------
/// Reserve of stereo frames between the producer and the destination queue.
///
/// See the module header for the algorithm. No hardware access here: the
/// level of the SDL queue is supplied by the caller; in WAV mode the queue is
/// simulated in game time by `push_simulate`. The logic is therefore deterministic
/// and testable without SDL or wall clock.
pub struct AudioBuffer {
    config: ConfigurationBuffer,
    /// Reserve of received stereo frames not yet released (interleaved L/R).
    reserve: VecDeque<i16>,
    /// True during a (re-)priming: everything is held back.
    priming: bool,
    /// True only during the very first priming (complete reserve).
    initial_priming: bool,
    /// True in simulated WAV mode: the file has no gap, so no resume fade.
    mode_simulate: bool,
    /// Instant of the first release (wall-clock simulation, WAV mode);
    /// set back to the present instant each time the simulated queue empties
    /// (debt cleared, see `level_destination_simulate`).
    simulation_start: Option<Instant>,
    /// Frames released since `simulation_start` (wall-clock simulation).
    frames_freed_sim: f64,
    /// Public statistics (diagnostic).
    pub statistics: StatisticsBuffer,
}

impl AudioBuffer {
    /// New buffer with the given configuration. If it is inactive, the
    /// pushes are pass-throughs (useful for the tests and without effect).
    pub fn new(config: ConfigurationBuffer) -> Self {
        let priming = config.active_value;
        AudioBuffer {
            statistics: StatisticsBuffer {
                target_ms: frames_in_ms(config.target_frames as f64),
                ..StatisticsBuffer::default()
            },
            config,
            reserve: VecDeque::new(),
            priming,
            initial_priming: priming,
            mode_simulate: false,
            simulation_start: None,
            frames_freed_sim: 0.0,
        }
    }

    /// Buffer configured from the environment (`FFX_AUDIO_BUFFER`, thresholds).
    pub fn from_env_value() -> Self {
        Self::new(ConfigurationBuffer::from_env_value())
    }

    /// True if the buffer is active (config) — otherwise the caller should not
    /// even use it, but the pushes remain safe pass-throughs.
    pub fn active_value(&self) -> bool {
        self.config.active_value
    }

    /// Targeted total (reserve + queue), in frames: the target of the PI clock.
    pub fn target_frames(&self) -> usize {
        self.config.target_frames
    }

    /// A replacement device has no relationship to the old reserve.
    pub(crate) fn reset_output(&mut self) {
        self.reserve.clear();
        self.priming = self.config.active_value;
        self.initial_priming = false;
    }

    /// True during a (re-)priming: the incoming blocks are held back.
    pub fn in_priming(&self) -> bool {
        self.priming
    }

    /// Stereo frames currently in reserve.
    pub fn frames_in_reserve(&self) -> usize {
        self.reserve.len() / 2
    }

    /// Simulated level of the queue in WAV mode, in frames: frames released
    /// minus what a 48 kHz consumer has played since `simulation_start`.
    /// When the level reaches 0, the debt is cleared (start moved to the
    /// present, counter at zero): an empty queue holds 0 frames, it must
    /// not keep a deficit that would stick it at 0 for ever — this is
    /// the bug that, on a slow host, made the v1 simulation unusable
    /// (level pinned at 0, whole reserve released at each VBlank).
    pub fn level_destination_simulate(&mut self) -> f64 {
        let Some(start_data) = self.simulation_start else {
            return 0.0;
        };
        let elapsed_value = start_data.elapsed().as_secs_f64();
        let raw_value = self.frames_freed_sim - elapsed_value * OUT_RATE as f64;
        if raw_value <= 0.0 {
            self.simulation_start = Some(Instant::now());
            self.frames_freed_sim = 0.0;
            0.0
        } else {
            raw_value
        }
    }

    /// Pushes a stereo block in simulated WAV mode: computes the level of the
    /// simulated queue at the wall clock, then delegates to
    /// `push_with_level`.
    ///
    /// `role`: entry point of the `FFX_AUDIO_WAV` mode (no SDL).
    /// `output`: frames released to the WAV during this call.
    pub fn push_simulate(&mut self, block_value: &[i16]) -> Vec<i16> {
        self.mode_simulate = true;
        let level_value = self.level_destination_simulate();
        self.push_with_level(block_value, level_value)
    }

    /// Pushes a stereo block into the reserve and returns the frames to release
    /// to the queue (possibly empty).
    ///
    /// `role`: apply the module's algorithm with a queue level
    /// supplied by the caller (real SDL, or simulated via `push_simulate`).
    /// `inputs`: `block_value` (interleaved i16, already processed by the clock if it
    /// is active), `level_file_frames` (current content of the destination,
    /// measured BEFORE this block).
    /// `outputs`: frames released during this call, in arrival order.
    pub fn push_with_level(&mut self, block_value: &[i16], level_file_frames: f64) -> Vec<i16> {
        let frames_block = block_value.len() / 2;
        self.statistics.frames_received += frames_block as u64;
        if !self.config.active_value {
            self.statistics.frames_freed += frames_block as u64;
            return block_value.to_vec();
        }
        self.reserve.extend(block_value.iter().copied());

        // Lasting drift: the reserve must never grow without bound.
        let en_reserve = self.frames_in_reserve();
        if en_reserve > self.config.max_frames {
            self.remove_with_fade(en_reserve - self.config.max_frames);
        }

        // Queue found empty while it was playing: a silence is already heard.
        // Restarting block by block without a cushion would crackle at each jolt.
        if !self.priming && level_file_frames <= 0.0 {
            self.priming = true;
            self.statistics.reprimings += 1;
        }
        if self.priming {
            let threshold = if self.initial_priming { self.config.prime_frames } else { (self.config.prime_frames / 2).max(1) };
            if self.frames_in_reserve() < threshold {
                self.statistics.level_buffer_ms = frames_in_ms(self.frames_in_reserve() as f64);
                return Vec::new();
            }
            if !self.initial_priming && !self.mode_simulate {
                self.fade_start();
            }
            self.priming = false;
            self.initial_priming = false;
        }

        let level_value = level_file_frames.max(0.0).round() as usize;
        let a_free = self.config.top_frames.saturating_sub(level_value).min(self.frames_in_reserve());
        if a_free == 0 {
            self.statistics.level_buffer_ms = frames_in_ms(self.frames_in_reserve() as f64);
            return Vec::new();
        }
        let freed: Vec<i16> = self.reserve.drain(..a_free * 2).collect();
        self.statistics.frames_freed += a_free as u64;
        if self.simulation_start.is_none() {
            self.simulation_start = Some(Instant::now());
        }
        self.frames_freed_sim += a_free as f64;
        self.statistics.level_buffer_ms = frames_in_ms(self.frames_in_reserve() as f64);
        freed
    }

    /// 5 ms fade-in: the loudspeaker comes out of a silence.
    fn fade_start(&mut self) {
        let fade = FADE_FRAMES.min(self.frames_in_reserve());
        for i in 0..fade * 2 {
            self.reserve[i] = (self.reserve[i] as i32 * (i / 2) as i32 / fade as i32) as i16;
        }
    }

    /// Removes the `frames_count` oldest frames from the reserve. They followed the last
    /// frame already released: their start is faded over 5 ms with the new one, with no jump.
    fn remove_with_fade(&mut self, frames_count: usize) {
        let count_value = frames_count.min(self.frames_in_reserve());
        if count_value == 0 {
            return;
        }
        let fade = FADE_FRAMES.min(count_value).min(self.frames_in_reserve() - count_value);
        for i in 0..fade * 2 {
            let (old_data, new_value) = (self.reserve[i] as i32, self.reserve[count_value * 2 + i] as i32);
            let (weight, total) = ((i / 2) as i32, fade as i32);
            self.reserve[count_value * 2 + i] = ((old_data * (total - weight) + new_value * weight) / total) as i16;
        }
        self.reserve.drain(..count_value * 2);
        self.statistics.removals_events += 1;
        self.statistics.removals_frames += count_value as u64;
    }

    /// Empties the whole reserve and returns its content in order (end of
    /// stream: the last held block must not be lost in WAV mode).
    pub fn empty_out(&mut self) -> Vec<i16> {
        let rest: Vec<i16> = self.reserve.drain(..).collect();
        self.statistics.frames_freed += (rest.len() / 2) as u64;
        self.statistics.level_buffer_ms = 0.0;
        rest
    }
}

#[cfg(test)]
mod tests_buffer {
    use super::*;

    /// Small configuration readable in tests (direct frames, no ms).
    /// Target 1000, high 1500, prime 500 (resume 250), max 2000.
    fn config_small() -> ConfigurationBuffer {
        ConfigurationBuffer {
            active_value: true,
            target_frames: 1000,
            top_frames: 1500,
            prime_frames: 500,
            max_frames: 2000,
        }
    }

    /// Block of `frames_value` stereo frames constant at `value`.
    fn constant_block(frames_value: usize, value: i16) -> Vec<i16> {
        vec![value; frames_value * 2]
    }

    #[test]
    fn replaced_device_does_not_play_old_reserve() {
        let mut buffer = AudioBuffer::new(config_small());
        assert!(buffer.push_with_level(&constant_block(400, -1000), 0.0).is_empty());
        buffer.reset_output();
        assert!(buffer.in_priming());
        assert_eq!(buffer.frames_in_reserve(), 0);
        assert!(buffer.push_with_level(&constant_block(249, 500), 0.0).is_empty());
        let fresh = buffer.push_with_level(&constant_block(1, 500), 0.0);
        assert_eq!(fresh.len(), 2 * 250);
        assert!(fresh.iter().all(|&v| v >= 0));
        assert_eq!(fresh.last(), Some(&500));
    }

    /// Pre-fill: nothing comes out before PRIME (500), then everything goes into the queue.
    #[test]
    fn priming_keep_then_free() {
        let mut buffer_value = AudioBuffer::new(config_small());
        assert!(buffer_value.push_with_level(&constant_block(499, 1000), 0.0).is_empty());
        assert!(buffer_value.in_priming());
        let free_value = buffer_value.push_with_level(&constant_block(1, 2000), 0.0);
        assert_eq!(free_value.len() / 2, 500);
        assert_eq!(free_value[0], 1000, "first sound: no fade");
        assert_eq!(*free_value.last().unwrap(), 2000);
        assert!(!buffer_value.in_priming());
        assert_eq!(buffer_value.statistics.reprimings, 0);
    }

    /// Queue at HAUT: nothing comes out; then only the space below HAUT is filled.
    #[test]
    fn ceiling_top_then_resume() {
        let mut buffer_value = AudioBuffer::new(config_small());
        assert_eq!(buffer_value.push_with_level(&constant_block(500, 1000), 0.0).len() / 2, 500);
        assert!(buffer_value.push_with_level(&constant_block(500, 1000), 1500.0).is_empty());
        assert_eq!(buffer_value.frames_in_reserve(), 500);
        assert_eq!(buffer_value.push_with_level(&constant_block(500, 1000), 1200.0).len() / 2, 300);
        assert_eq!(buffer_value.frames_in_reserve(), 700);
        assert_eq!(buffer_value.push_with_level(&constant_block(0, 0), 900.0).len() / 2, 600);
        assert_eq!(buffer_value.frames_in_reserve(), 100);
    }

    /// Queue emptied: a single silence (held back until PRIME/2 = 250), then resume with a fade.
    #[test]
    fn repriming_after_flush() {
        let mut buffer_value = AudioBuffer::new(config_small());
        buffer_value.push_with_level(&constant_block(500, 1000), 0.0);
        assert!(buffer_value.push_with_level(&constant_block(100, 1000), 0.0).is_empty());
        assert!(buffer_value.push_with_level(&constant_block(100, 1000), 0.0).is_empty());
        assert!(buffer_value.in_priming());
        let free_value = buffer_value.push_with_level(&constant_block(100, 1000), 0.0);
        assert_eq!(free_value.len() / 2, 300);
        assert_eq!((free_value[0], free_value[1]), (0, 0), "resume from silence");
        assert_eq!(free_value[240 * 2], 1000);
        assert_eq!(buffer_value.statistics.reprimings, 1);
        assert!(!buffer_value.in_priming());
    }

    /// Drift: beyond MAX, the head is removed and joined by a chained fade.
    #[test]
    fn removal_with_fade_without_click() {
        let mut buffer_value = AudioBuffer::new(config_small());
        let mut block_value = constant_block(500, 10_000);
        block_value.extend(constant_block(2000, -10_000));
        let free_value = buffer_value.push_with_level(&block_value, 0.0);
        assert_eq!(buffer_value.statistics.removals_frames, 500);
        assert_eq!(buffer_value.statistics.removals_events, 1);
        assert_eq!(free_value.len() / 2, 1500);
        assert_eq!(free_value[0], 10_000, "extends the sound already released");
        assert_eq!(free_value[240 * 2], -10_000);
        let jump_max = (1..1500).map(|t| (free_value[t * 2] as i32 - free_value[t * 2 - 2] as i32).abs()).max().unwrap();
        assert!(jump_max <= 100, "max jump {jump_max} in fade");
    }

    /// Equal rate and a 140 ms pause of the producer: the total stays at the target (no reserve
    /// adding to the delay) and the queue does not empty.
    #[test]
    fn total_a_target_and_140ms_pause_absorbed() {
        let mut buffer_value = AudioBuffer::new(ConfigurationBuffer::with_thresholds_ms(180.0, 240.0, 180.0, 360.0));
        let mut file = 0.0f64;
        for step in 0..300 {
            file = (file - 960.0).max(0.0);
            if (150..157).contains(&step) {
                continue; // the consumer plays the queue
            }
            let total = file + 960.0 + buffer_value.frames_in_reserve() as f64;
            file += (buffer_value.push_with_level(&constant_block(960, 8000), file).len() / 2) as f64;
            assert_eq!(file + buffer_value.frames_in_reserve() as f64, total);
            if (8..150).contains(&step) {
                assert_eq!((file, buffer_value.frames_in_reserve()), (8640.0, 0));
            }
        }
        assert_eq!(buffer_value.statistics.reprimings, 0);
        assert_eq!(buffer_value.statistics.removals_frames, 0);
    }

    /// Simulated WAV wall clock: the level follows the releases minus the consumption at 48 kHz;
    /// emptied, it restarts from zero (no debt) and the following releases show up at once.
    #[test]
    fn simulation_wall_rebased() {
        let mut buffer_value = AudioBuffer::new(config_small());
        assert_eq!(buffer_value.level_destination_simulate(), 0.0);
        buffer_value.push_simulate(&constant_block(500, 1000));
        let level_value = buffer_value.level_destination_simulate();
        assert!(level_value > 0.0 && level_value <= 500.0, "level {level_value} outside (0 ; 500]");
        std::thread::sleep(std::time::Duration::from_millis(30));
        assert_eq!(buffer_value.level_destination_simulate(), 0.0);
        let free_value = buffer_value.push_simulate(&constant_block(500, 1000));
        assert_eq!(free_value, constant_block(500, 1000), "WAV file without gaps: no fade");
        assert!(buffer_value.level_destination_simulate() > 0.0);
    }

    /// Buffer disabled: bit-exact pass-through, whatever the queue level.
    #[test]
    fn disable_is_pass_plat() {
        let mut config = config_small();
        config.active_value = false;
        let mut buffer_value = AudioBuffer::new(config);
        let block_value = constant_block(960, 1234);
        assert_eq!(buffer_value.push_with_level(&block_value, 999_999.0), block_value);
        assert!(!buffer_value.in_priming());
    }

    /// Bounds of the configuration in ms: target capped at 250 ms, thresholds
    /// ordered target <= high, prime <= max, NaN -> defaults.
    #[test]
    fn configuration_bounds() {
        let c = ConfigurationBuffer::with_thresholds_ms(1000.0, 1.0, 9999.0, 99999.0);
        assert_eq!(c.target_frames, ms_in_frames(250.0));
        assert!(c.top_frames >= c.target_frames);
        assert!(c.prime_frames <= c.max_frames);
        let n = ConfigurationBuffer::with_thresholds_ms(f64::NAN, f64::NAN, f64::NAN, f64::NAN);
        assert_eq!(n.target_frames, ms_in_frames(TARGET_MS_DEFAULT));
        assert_eq!(n.top_frames, ms_in_frames(TOP_MS_DEFAULT));
        assert_eq!(n.prime_frames, ms_in_frames(PRIME_MS_DEFAULT));
    }

    /// End of stream: `empty_out` returns the reserve in order (nothing lost).
    #[test]
    fn empty_out_render_rest_in_order() {
        let mut buffer_value = AudioBuffer::new(config_small());
        buffer_value.push_with_level(&constant_block(500, 1000), 0.0); // free everything
        buffer_value.push_with_level(&constant_block(300, 2000), 1500.0); // queue full: held
        let rest = buffer_value.empty_out();
        assert_eq!(rest.len() / 2, 300);
        assert!(rest.iter().all(|&v| v == 2000));
        assert_eq!(buffer_value.frames_in_reserve(), 0);
        assert!(buffer_value.empty_out().is_empty(), "second flush = empty");
    }

    /// Statistics: reserve+queue totals for min/max/average, flush only
    /// on an empty total after the first release and outside the start-up,
    /// overrun > 4 blocks on the queue alone, average reserve tracked.
    #[test]
    fn file_statistics() {
        let mut stats = StatisticsFile::default();
        stats.sample(0.0, 0.0, true); // start-up: not a flush
        stats.sample(0.0, 0.0, false); // nothing released yet: not counted
        assert_eq!(stats.flushes, 0);
        stats.notifier_liberation(960);
        stats.sample(0.0, 0.0, false); // real hole: total empty
        stats.sample(5000.0, 0.0, false); // queue > 4 blocks (3840)
        stats.sample(960.0, 240.0, false); // total 1200, reserve 240
        assert_eq!(stats.flushes, 1);
        assert_eq!(stats.plus_de_4_blocs, 1);
        assert_eq!(stats.min_frames, 0.0);
        assert_eq!(stats.max_frames, 5000.0);
        // Average of the total: (0+0+0+5000+1200)/5 = 1240; average reserve = 240/5 = 48 frames = 1 ms.
        assert!((stats.average_frames() - 1240.0).abs() < 1e-9);
        assert!((stats.reserve_average_frames() - 48.0).abs() < 1e-9);
        let line_value = line_diagnostic_file(&stats, None, false);
        assert!(line_value.starts_with("AUDIO-FILE "), "line {line_value}");
        assert!(line_value.contains("flushes=1"), "line {line_value}");
        assert!(line_value.contains("reserve_mean_ms=1.0"), "line {line_value}");
    }
}
