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
}

impl Controller {
    /// Returns the buttons for the game and a single rising edge for Glass.
    pub fn play(&mut self, raw: u16) -> (u16, bool) {
        let open = raw & !self.previous & BTN_SELECT != 0;
        self.previous = raw;
        self.blocked &= raw;
        (raw & !self.blocked & !BTN_SELECT, open)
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
        if held & ARROWS == 0 || held & !ARROWS != 0 {
            self.repeat = None;
        } else if pressed & ARROWS != 0 {
            self.repeat = Some(now + Duration::from_millis(380));
        } else if self.repeat.is_some_and(|at| now >= at) {
            self.repeat = Some(now + Duration::from_millis(115));
            return held & ARROWS;
        }
        pressed
    }

    /// The sheet can also close by touch while the player is holding a key.
    pub fn leave(&mut self, raw: u16, axes: Option<[u8; 4]>) {
        self.previous = raw;
        self.blocked = raw;
        self.wait_for_center = self.direction(axes) != 0;
        self.repeat = None;
    }

    pub fn sticks(&mut self, mut axes: Option<[u8; 4]>) -> Option<[u8; 4]> {
        if self.wait_for_center {
            self.wait_for_center = self.direction(axes) != 0;
            if let Some(a) = axes.as_mut() { a[2..].fill(128); }
        }
        axes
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
}
