//! Input boundary for the iPad sheet. Only physical Select is reserved.
//! Keyboard Space and the touch Select key can still request battle help.
use ps2_rt::frontend::{BTN_SELECT, BTN_TOP, BTN_BOTTOM, BTN_LEFT, BTN_RIGHT};
use std::time::{Duration, Instant};

const ARROWS: u16 = BTN_TOP | BTN_BOTTOM | BTN_LEFT | BTN_RIGHT;

#[derive(Default)]
pub struct Controller {
    previous: u16,
    blocked: u16,
    stick_direction: u16,
    wait_for_center: bool,
    repeat: Option<Instant>,
    repeat_mode: u8,
    wait_for_right: bool,
}

impl Controller {
    /// A wake or hot swap can start with Select, Confirm or a stick held.
    /// Seed both input paths from that first sample. A held button is not
    /// a fresh press, and a replacement pad has its own repeat setting.
    pub fn attached(&mut self, held: u16, axes: Option<[u8; 4]>, repeat_mode: u8) {
        *self = Self::default();
        self.set_repeat(repeat_mode);
        self.leave(held, axes);
        self.enter(held, axes);
    }

    /// Returns the buttons for the game and a single rising edge for Glass.
    pub fn play(&mut self, raw: u16) -> (u16, bool) {
        let open = raw & !self.previous & BTN_SELECT != 0;
        self.previous = raw;
        self.blocked &= raw;
        (raw & !self.blocked & !BTN_SELECT, open)
    }

    // 0 standard, 1 slow, 2 fast, 3 off. A setting change must not
    // inherit the previous page's in-flight repeat.
    pub fn set_repeat(&mut self, mode: u8) {
        self.repeat_mode = mode;
        self.repeat = None;
    }

    pub fn enter(&mut self, held: u16, axes: Option<[u8; 4]>) {
        self.previous = held | self.direction(axes);
        self.repeat = None;
    }

    /// The stick has separate engage and release thresholds. A diagonal
    /// moves along its stronger axis, never both axes in one update.
    fn direction(&mut self, axes: Option<[u8; 4]>) -> u16 {
        let [_, _, x, y] = axes.unwrap_or([128; 4]);
        let (x, y) = (i16::from(x) - 128, i16::from(y) - 128);
        let threshold = if self.stick_direction == 0 { 70 } else { 42 };
        self.stick_direction = if x.abs().max(y.abs()) < threshold {
            0
        } else if y.abs() >= x.abs() {
            if y < 0 { BTN_TOP } else { BTN_BOTTOM }
        } else if x < 0 { BTN_LEFT } else { BTN_RIGHT };
        self.stick_direction
    }

    /// While the game is paused we still pump SDL. Repeat navigation only.
    /// In particular a held confirm must never accept the next prompt.
    pub fn menu(&mut self, raw: u16, axes: Option<[u8; 4]>, now: Instant) -> u16 {
        let direction = self.direction(axes);
        let held = if raw & ARROWS != 0 { raw } else { raw | direction };
        let pressed = held & !self.previous;
        self.previous = held;
        let (delay, interval) = match self.repeat_mode {
            1 => (550, 200),
            2 => (280, 75),
            _ => (380, 115),
        };
        if self.repeat_mode == 3 || held & ARROWS == 0 || held & !ARROWS != 0 {
            self.repeat = None;
        } else if pressed & ARROWS != 0 {
            self.repeat = Some(now + Duration::from_millis(delay));
        } else if self.repeat.is_some_and(|at| now >= at) {
            self.repeat = Some(now + Duration::from_millis(interval));
            return held & ARROWS;
        }
        pressed
    }

    /// The sheet can also close by touch while the player is holding a key.
    pub fn leave(&mut self, raw: u16, axes: Option<[u8; 4]>) {
        self.previous = raw;
        self.blocked = raw;
        self.wait_for_center = self.direction(axes) != 0;
        self.wait_for_right = axes.is_some_and(|a| a[0].abs_diff(128).max(a[1].abs_diff(128)) >= 70);
        self.repeat = None;
    }

    pub fn sticks(&mut self, mut axes: Option<[u8; 4]>) -> Option<[u8; 4]> {
        if self.wait_for_center {
            self.wait_for_center = self.direction(axes) != 0;
            if let Some(a) = axes.as_mut() { a[2..].fill(128); }
        }
        if self.wait_for_right {
            self.wait_for_right = axes.is_some_and(|a| a[0].abs_diff(128).max(a[1].abs_diff(128)) >= 42);
            if let Some(a) = axes.as_mut() { a[..2].fill(128); }
        }
        axes
    }
}

/// SDL expires an active command in a quarter of a second if the producer
/// stops. Refresh steady motors at most ten times a second.
#[derive(Default)]
pub struct Motors {
    last: Option<([u16; 2], Instant)>,
}

impl Motors {
    pub fn update(&mut self, motors: u16, percent: u8, now: Instant) -> Option<[u16; 2]> {
        let scale = |level: u32| (level * u32::from(percent.min(100)) / 100) as u16;
        let pair = [scale(u32::from(motors & 255) * 257),
                    scale(if motors & 256 != 0 { 65535 } else { 0 })];
        if pair == [0, 0] { return self.last.take().map(|_| pair); }
        if self.last.is_some_and(|(p, t)| p == pair && now.duration_since(t) < Duration::from_millis(100)) {
            return None;
        }
        self.last = Some((pair, now));
        Some(pair)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ps2_rt::frontend::{BTN_CROSS, BTN_ROUND, BTN_SQUARE, BTN_START, BTN_TRIANGLE};

    #[test]
    fn face_buttons_stay_in_game_until_select_is_pressed() {
        let mut c = Controller::default();
        for button in [BTN_CROSS, BTN_ROUND, BTN_SQUARE, BTN_TRIANGLE] {
            assert_eq!(c.play(button), (button, false));
            assert_eq!(c.play(button | BTN_SELECT), (button, true));
            assert_eq!(c.play(BTN_SELECT), (0, false));
            assert_eq!(c.play(0), (0, false));
        }
    }

    #[test]
    fn select_opens_once_and_never_becomes_battle_help() {
        let mut c = Controller::default();
        assert_eq!(c.play(BTN_START), (BTN_START, false));
        assert_eq!(c.play(BTN_SELECT), (0, true));
        c.enter(BTN_SELECT, None);
        let now = Instant::now();
        assert_eq!(c.menu(BTN_SELECT, None, now), 0);
        assert_eq!(c.menu(BTN_SELECT, None, now + Duration::from_secs(3)), 0);
        c.menu(0, None, now);
        assert_eq!(c.menu(BTN_SELECT, None, now), BTN_SELECT);
        c.leave(BTN_SELECT | BTN_CROSS, None);
        assert_eq!(c.play(BTN_SELECT | BTN_CROSS), (0, false));
        assert_eq!(c.play(BTN_CROSS | BTN_ROUND), (BTN_ROUND, false));
        c.play(0);
        assert_eq!(c.play(BTN_CROSS), (BTN_CROSS, false));
        assert_eq!(c.play(BTN_SELECT), (0, true));
    }

    #[test]
    fn reconnect_blocks_held_actions_in_glass_and_in_play() {
        let mut pad = Controller::default();
        let now = Instant::now();
        let held = BTN_SELECT | BTN_CROSS;
        let tilted = Some([255, 128, 128, 0]);
        assert_eq!(pad.menu(BTN_LEFT, None, now), BTN_LEFT);
        pad.attached(held, tilted, 3);
        assert_eq!(pad.menu(held, tilted, now + Duration::from_secs(1)), 0);
        assert_eq!(pad.menu(0, tilted, now + Duration::from_secs(2)), 0);
        assert_eq!(pad.menu(0, None, now), 0);
        assert_eq!(pad.menu(BTN_CROSS, None, now), BTN_CROSS);
        assert_eq!(pad.menu(BTN_BOTTOM, None, now), BTN_BOTTOM);
        assert_eq!(pad.menu(BTN_BOTTOM, None, now + Duration::from_secs(2)), 0);

        pad.attached(held, tilted, 0);
        assert_eq!(pad.play(held), (0, false));
        assert_eq!(pad.sticks(tilted), Some([128; 4]));
        assert_eq!(pad.play(held | BTN_START), (BTN_START, false));
        assert_eq!(pad.play(0), (0, false));
        assert_eq!(pad.sticks(None), None);
        assert_eq!(pad.sticks(tilted), tilted);
        assert_eq!(pad.play(BTN_CROSS), (BTN_CROSS, false));
        assert_eq!(pad.play(BTN_SELECT), (0, true));
    }

    #[test]
    fn navigation_repeats_but_confirm_does_not() {
        let mut c = Controller::default();
        let start = Instant::now();
        let mut press = |mask, ms| c.menu(mask, None, start + Duration::from_millis(ms));
        assert_eq!(press(BTN_BOTTOM, 0), BTN_BOTTOM);
        assert_eq!(press(BTN_BOTTOM, 370), 0);
        assert_eq!(press(BTN_BOTTOM, 380), BTN_BOTTOM);
        assert_eq!(press(BTN_BOTTOM, 430), 0);
        assert_eq!(press(BTN_BOTTOM, 496), BTN_BOTTOM);
        assert_eq!(press(BTN_CROSS, 500), BTN_CROSS);
        assert_eq!(press(BTN_CROSS, 2000), 0);
        assert_eq!(press(BTN_ROUND, 2001), BTN_ROUND);
    }

    #[test]
    fn stick_is_directional_and_must_center_after_resume() {
        let mut c = Controller::default();
        let now = Instant::now();
        let up = Some([128, 128, 198, 0]);
        c.enter(0, up);
        assert_eq!(c.menu(0, up, now), 0);
        assert_eq!(c.menu(0, None, now), 0);
        assert_eq!(c.menu(0, up, now), BTN_TOP);
        assert_eq!(c.menu(0, Some([128,128,130,70]), now), 0);
        assert_eq!(c.menu(BTN_RIGHT, up, now), BTN_RIGHT);
        c.leave(0, up);
        assert_eq!(c.sticks(up), Some([128;4]));
        assert_eq!(c.sticks(None), None);
        assert_eq!(c.sticks(up), up);
    }

    #[test]
    fn repeat_speed_only_affects_navigation() {
        let now = Instant::now();
        for (mode, millis) in [(0, 380), (1, 550), (2, 280), (3, 3000)] {
            let mut c = Controller::default();
            c.set_repeat(mode);
            c.enter(0, None);
            assert_eq!(c.menu(BTN_RIGHT, None, now), BTN_RIGHT);
            assert_eq!(c.menu(BTN_RIGHT, None, now + Duration::from_millis(millis - 1)), 0);
            assert_eq!(c.menu(BTN_RIGHT, None, now + Duration::from_millis(millis)),
                       if mode == 3 { 0 } else { BTN_RIGHT });
            let later = now + Duration::from_secs(4);
            assert_eq!(c.menu(BTN_ROUND, None, later), BTN_ROUND);
            assert_eq!(c.menu(BTN_ROUND, None, later + Duration::from_secs(2)), 0);
        }
    }

    #[test]
    fn both_sticks_are_released_independently_after_testing() {
        let mut c = Controller::default();
        let both = Some([255, 80, 0, 128]);
        c.leave(BTN_CROSS, both);
        assert_eq!(c.sticks(both), Some([128; 4]));
        assert_eq!(c.sticks(Some([128, 128, 0, 128])), Some([128; 4]));
        assert_eq!(c.sticks(both), Some([255, 80, 128, 128]));
        c.sticks(None);
        assert_eq!(c.sticks(both), both);
    }

    #[test]
    fn motor_requests_respect_off_scale_and_repeated_stops() {
        let mut output = Motors::default();
        let t = Instant::now();
        assert_eq!(output.update(0x1ff, 0, t), None);
        assert_eq!(output.update(0x1ff, 50, t), Some([32767, 32767]));
        assert_eq!(output.update(0x1ff, 50, t + Duration::from_millis(99)), None);
        assert_eq!(output.update(0x1ff, 50, t + Duration::from_millis(100)), Some([32767, 32767]));
        let now = t + Duration::from_millis(110);
        assert_eq!(output.update(180, 100, now), Some([46260, 0]));
        assert_eq!(output.update(0, 100, now), Some([0, 0]));
        assert_eq!(output.update(0, 100, now), None);
        assert_eq!(output.update(0x100, 120, now), Some([0, 65535]));
        assert_eq!(output.update(0x100, 0, now), Some([0, 0]));
    }
}
