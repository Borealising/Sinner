//! The player's resolution is a preference. Only the renderer changes its working size.
use super::{AtomicBool, Choice, InternalTarget, Ordering};

static FALLBACK: AtomicBool = AtomicBool::new(false);

#[cfg(target_os = "ios")]
#[no_mangle]
pub extern "C" fn of_resolution_fallback() -> bool { FALLBACK.load(Ordering::Acquire) }

pub(super) fn reset() { FALLBACK.store(false, Ordering::Release); }

pub(super) fn publish(active: bool) {
    if FALLBACK.swap(active, Ordering::AcqRel) != active && active {
        crate::save_states::announce("Using 1x until resolution changes");
    }
}

type Size = [u32; 2];

/// Allocate only targets that changed. A failed resize never exposes a partial set.
/// The latch follows the user's selected height, not Auto's working height or a
/// temporary switch to 4:3 during a movie.
pub(super) struct Targets<T = InternalTarget> {
    slots: [Option<(Size, T)>; 3],
    failed_for: Option<u16>,
}

impl<T> Default for Targets<T> {
    fn default() -> Self { Self { slots: [None, None, None], failed_for: None } }
}

impl<T> Targets<T> {
    pub(super) fn fallback(&self) -> bool { self.failed_for.is_some() }

    /// Accessed only after a successful update.
    pub(super) fn views(&self) -> (&T, &T, Option<&T>) {
        let [scene, filtered, menu] = &self.slots;
        (&scene.as_ref().unwrap().1, &filtered.as_ref().unwrap().1, menu.as_ref().map(|t| &t.1))
    }

    pub(super) fn update(&mut self, configured: u16, requested: Choice, menu: bool,
        mut allocate: impl FnMut(Size) -> Result<T, String>, mut release: impl FnMut(),
    ) -> Result<Choice, String> {
        let mut fallback = self.failed_for == Some(configured);
        loop {
            let mut c = if fallback {
                Choice { lines_value: 416, fsr: false, shadows_value: false, ..requested }
            } else { requested };
            c.fsr &= c.lines_scene() < c.lines_value;
            let sharp = if fallback { 416 } else { c.lines_value.max(720) };
            let sizes = [
                Some(c.dimensions(c.lines_scene())),
                Some(c.dimensions(if c.font_value > 0 { sharp } else { c.lines_value })),
                menu.then(|| c.dimensions(sharp)),
            ];
            // Release mismatched textures before requesting replacements, including
            // the old filtered target when the scene grows.
            for (slot, size) in self.slots.iter_mut().zip(sizes) {
                if slot.as_ref().map(|v| v.0) != size { *slot = None; }
            }
            let mut error = None;
            for (slot, size) in self.slots.iter_mut().zip(sizes) {
                if let (None, Some(size)) = (slot.as_ref(), size) {
                    match allocate(size) {
                        Ok(texture) => *slot = Some((size, texture)),
                        Err(e) => { error = Some((size, e)); break; }
                    }
                }
            }
            if let Some(([w, h], e)) = error {
                if fallback || sizes.iter().flatten().all(|s| s[1] == 416) {
                    return Err(format!("cannot allocate 1x render targets ({w}x{h}): {e}"));
                }
                eprintln!("ENGINE render target {w}x{h} unavailable ({e}), retrying at 1x");
                self.slots = [None, None, None];
                release();
                fallback = true;
                continue;
            }
            self.failed_for = fallback.then_some(configured);
            return Ok(c);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn choice(lines_value: u16) -> Choice {
        Choice { lines_value, wide_value: false, wide_ten: false, expand_y: false, smooth: false, aniso: 1, fps: 0,
            menu_hint: true, updates: false, font_value: 0, font_scope: [true; 3], smooth_value: 0, volumes: [100; 4],
            japanese_value: false, language: 0, hd: false, shadows_value: true, shadow: Default::default(),
            fsr: false, mods: crate::settings::Mods::NONE, shortcuts: [0; crate::menu::SHORTCUTS.len()] }
    }

    #[test]
    fn startup_fsr_output_failure_and_auto() {
        let mut targets = Targets::default();
        let c = Choice { fsr: true, font_value: 1, ..choice(1080) };
        let mut sizes = Vec::new();
        let effective = targets.update(1080, c, false, |size| {
            sizes.push(size);
            if size[1] == 1080 { Err("filtered target".into()) } else { Ok(size) }
        }, || {}).unwrap();
        assert_eq!(sizes, [c.dimensions(c.lines_scene()), c.dimensions(1080), [512, 416], [512, 416]]);
        assert!(targets.fallback() && !effective.fsr && !effective.shadows_value);
        assert_eq!((c.lines_value, c.fsr, c.shadows_value), (1080, true, true));
        for h in [416, 480, 720, 1080] {
            let working = Choice { lines_value: h, ..c };
            let kept = targets.update(1080, working, false, |_| panic!("Auto retried"), || panic!()).unwrap();
            assert_eq!(kept.lines_value, 416);
        }
        let changed = targets.update(720, choice(720), false, Ok, || panic!()).unwrap();
        assert_eq!(changed.lines_value, 720);
        assert!(!targets.fallback());
    }

    #[test]
    fn resize_and_menu_failure_preserve_framing() {
        for (wide_value, wide_ten, expand_y, width) in [(true, false, false, 684), (true, true, false, 614), (true, true, true, 512)] {
            let mut targets = Targets::default();
            targets.update(416, choice(416), false, Ok, || panic!()).unwrap();
            let c = Choice { wide_value, wide_ten, expand_y, ..choice(832) };
            let mut calls = 0;
            let mut released = 0;
            let effective = targets.update(832, c, true, |size| {
                calls += 1;
                if calls == 3 { Err("menu".into()) } else { Ok(size) }
            }, || released += 1).unwrap();
            let size = [width, 416];
            assert_eq!(targets.views(), (&size, &size, Some(&size)));
            assert_eq!((calls, released), (6, 1));
            assert_eq!(effective.output_aspect(), c.output_aspect());
            assert_eq!(effective.camera_aspect(), c.camera_aspect());
        }
    }

    #[test]
    fn failed_baseline_stops_immediately() {
        for (h, expected) in [(416, 1), (1080, 2)] {
            let mut calls = 0;
            let failed = Targets::<()>::default().update(h, choice(h), false, |_| {
                calls += 1;
                Err("device refused texture".into())
            }, || {}).unwrap_err();
            assert_eq!(calls, expected);
            assert!(failed.contains("1x") && failed.contains("512x416"));
        }
    }
}
