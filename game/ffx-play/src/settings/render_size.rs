//! Scene sizes before upscaling. The PS2 used non-square pixels. Doubling a
//! 512×416 scene therefore gives 1024×832, even on a 4:3 display.

pub const ORIGINAL: u16 = 416;
pub const DOUBLE: u16 = 2 * ORIGINAL;
pub const RESOLUTIONS: [u16; 7] = [ORIGINAL, 480, 720, DOUBLE, 1080, 1440, 2160];

// Panel sizes are stored as even pixel heights. Odd legacy values and
// out-of-range inputs retain the old preset-index fallback.
const MAX_ROWS: u16 = 4320;
fn panel_height(rows: u16) -> bool {
    (480..=MAX_ROWS).contains(&rows) && rows % 2 == 0 && !fixed(rows)
}

// Keep the old Auto and FSR steps. The two exact scales are never FSR targets.
// Auto can still reach the original resolution when no smaller preset remains.
const STEPS: [u16; 6] = [ORIGINAL, 480, 720, 1080, 1440, 2160];

pub fn fixed(rows: u16) -> bool {
    matches!(rows, ORIGINAL | DOUBLE)
}

pub fn read(value: u32) -> u16 {
    match value {
        // Old saves use a preset index. In particular 2 has always meant 720p.
        0 | 1 => ORIGINAL,
        2 => 720,
        3 => 1080,
        4 => 1440,
        n if n == u32::from(DOUBLE) => DOUBLE,
        n if u16::try_from(n).is_ok_and(panel_height) => n as u16,
        n => STEPS
            .into_iter()
            .rfind(|&h| u32::from(h) <= n)
            .unwrap_or(ORIGINAL),
    }
}

#[cfg_attr(target_os = "ios", no_mangle)]
pub extern "C" fn of_render_width(rows: u16, wide: bool, ten: bool) -> u32 {
    let h = u32::from(rows);
    if fixed(rows) {
        let native = match (wide, ten) {
            (false, _) => 512,
            (true, true) => 614,
            (true, false) => ffx_engine::WIDTH_169,
        };
        native * u32::from(rows / ORIGINAL)
    } else if !wide {
        h * 4 / 3
    } else if ten {
        h * 8 / 5
    } else if rows == 480 {
        854
    } else {
        h * 16 / 9
    }
}

#[cfg_attr(target_os = "ios", no_mangle)]
pub extern "C" fn of_fsr_source(rows: u16) -> u16 {
    if fixed(rows) {
        return rows;
    }
    STEPS.into_iter().rfind(|&h| h < rows).unwrap_or(rows)
}

#[cfg(any(target_os = "ios", test))]
#[derive(Default, Clone, Copy)]
struct AutoResolution {
    ceiling: u16,
    current: u16,
    slow: u8,
    stable: u8,
    cooldown: u8,
}

#[cfg(any(target_os = "ios", test))]
impl AutoResolution {
    fn active(&self, ceiling: u16) -> u16 {
        if !fixed(ceiling) && self.ceiling == ceiling {
            self.current
        } else {
            ceiling
        }
    }

    // Samples arrive at most twice per second. Speed is PAL game speed in
    // percent. Display targets above 60 are optional interpolation work.
    fn sample(
        &mut self,
        ceiling: u16,
        speed: f64,
        fps: f64,
        target: u32,
        heat: i32,
    ) -> Option<u16> {
        if heat < 0 || !panel_height(ceiling) {
            *self = Self::default();
            return None;
        }
        if self.ceiling != ceiling {
            *self = Self {
                ceiling,
                current: ceiling,
                ..Self::default()
            };
        }
        if !(1.0..=110.0).contains(&speed) {
            return None;
        }
        let hot = heat >= 2;
        let late = speed < 94.0 || (target >= 60 && fps > 0.0 && fps < 48.0);
        self.slow = if hot || late {
            self.slow.saturating_add(1)
        } else {
            0
        };
        self.stable = if !late && heat == 0 && speed >= 98.0 {
            self.stable.saturating_add(1)
        } else {
            0
        };
        if self.cooldown > 0 {
            self.cooldown -= 1;
            return None;
        }
        let threshold = if hot { 4 } else { 12 };
        self.current = if self.slow >= threshold {
            STEPS.into_iter().rfind(|&rows| rows < self.current)?
        } else if self.stable >= 120 && self.current < ceiling {
            STEPS.into_iter().find(|&rows| rows > self.current).unwrap_or(ceiling).min(ceiling)
        } else {
            return None;
        };
        self.slow = 0;
        self.stable = 0;
        self.cooldown = 24;
        Some(self.current)
    }
}

// Both calls run on the SDL game thread, before handing a frame to the renderer.
#[cfg(target_os = "ios")]
thread_local! {
    static AUTO: std::cell::Cell<AutoResolution> = std::cell::Cell::new(AutoResolution::default());
}

#[cfg(target_os = "ios")]
pub fn active(rows: u16) -> u16 {
    AUTO.with(|s| s.get().active(rows))
}

#[cfg(target_os = "ios")]
#[no_mangle]
pub extern "C" fn of_reset_auto() {
    AUTO.with(|s| s.set(AutoResolution::default()));
}

#[cfg(target_os = "ios")]
pub fn adjust(rows: u16, speed: f64, fps: f64, target: u32) {
    extern "C" {
        fn of_auto_heat() -> i32;
    }
    let heat = unsafe { of_auto_heat() };
    AUTO.with(|s| {
        let mut state = s.get();
        if let Some(h) = state.sample(rows, speed, fps, target, heat) {
            eprintln!("Auto resolution {h}p thermal={heat}");
        }
        s.set(state);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_scales_are_independent_of_height_presets() {
        for (wide, ten, w) in [
            (false, false, 512),
            (false, true, 512),
            (true, true, 614),
            (true, false, 684),
        ] {
            assert_eq!(of_render_width(ORIGINAL, wide, ten), w);
            assert_eq!(of_render_width(DOUBLE, wide, ten), 2 * w);
        }
        assert_eq!(
            RESOLUTIONS.map(|h| of_fsr_source(h)),
            [416, 416, 480, 832, 720, 1080, 1440]
        );
        assert_eq!(
            [2, 720, 831, 832, 833, 1079, 1080].map(read),
            [720, 720, 720, 832, 720, 720, 1080]
        );
        assert_eq!(RESOLUTIONS.map(|h| read(u32::from(h))), RESOLUTIONS);
    }

    #[test]
    fn panel_sizes_survive_reload_and_auto_returns_to_the_exact_ceiling() {
        for (rows, lower) in [(1536, 1440), (2048, 1440), (2192, 2160), (4096, 2160)] {
            assert_eq!(read(u32::from(rows)), rows);
            assert_eq!(of_fsr_source(rows), lower);
            let mut a = AutoResolution::default();
            assert_eq!((0..4).find_map(|_| a.sample(rows, 100., 60., 60, 2)), Some(lower));
            assert_eq!((0..180).find_map(|_| a.sample(rows, 100., 60., 60, 0)), Some(rows));
            assert_eq!(a.active(rows), rows);
        }
        assert_eq!(read(65536 + 2048), 2160);
        assert_eq!(read(4322), 2160);
        assert_eq!(read(4320), 4320);
    }

    #[test]
    fn auto_stays_under_ceiling_and_uses_only_presets() {
        let mut a = AutoResolution::default();
        let mut changes = Vec::new();
        for _ in 0..200 {
            if let Some(h) = a.sample(1440, 100., 40., 60, 0) {
                changes.push(h);
            }
        }
        assert_eq!(changes, [1080, 720, 480, 416]);
        changes.clear();
        for _ in 0..800 {
            if let Some(h) = a.sample(1440, 100., 60., 120, 0) {
                changes.push(h);
            }
        }
        assert_eq!(changes, [480, 720, 1080, 1440]);
    }

    #[test]
    fn changing_modes_clears_pressure_and_never_changes_an_exact_scale() {
        let mut a = AutoResolution::default();
        for _ in 0..50 {
            assert_eq!(a.sample(1440, 400., 10., 60, 2), None);
        }
        for _ in 0..3 {
            assert_eq!(a.sample(1440, 100., 60., 60, 2), None);
        }
        assert_eq!(a.sample(1440, 100., 60., 60, 2), Some(1080));
        assert_eq!(a.active(1440), 1080);
        assert_eq!(a.active(720), 720);
        a.sample(1440, 100., 60., 60, -1);
        assert_eq!(a.active(1440), 1440);
        for scale in [ORIGINAL, DOUBLE] {
            for _ in 0..800 {
                assert_eq!(a.sample(scale, 75., 10., 60, 3), None);
            }
            assert_eq!(a.active(scale), scale);
        }
    }
}
