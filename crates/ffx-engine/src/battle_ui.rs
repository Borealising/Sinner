//! Battle interface: the two drawings the game writes itself without going through a function already hooked.
//!
//! All the rest of `TODrawBtlWindow` (to/to_214650.c:142; command windows, status, turn order,
//! help, information, Libra, limits, damage, cursors) ends up in the leaves of `menus.rs`,
//! `more_menus.rs` and `menu_text.rs`: call tree in the working notes.
use crate::interface::ElementInterface;
use crate::menus::{CallMenu, Drawing};
use crate::more_menus::CASE_NAME;

/// `TOMakePktSampleBlueWindowXY2(x0, y0, x1, y1)`: background of the character-change plates
/// (`TOBtlDrawChangeSeqAnm0`), without texture (to/to_1EF910.c:98).
pub const WINDOW_BLUE: u32 = 0x1efbf8;
/// `TOMkpMenuSheetCell(number_value, x, y)`: name cell of the end-of-battle screen (`BtlEnd_Draw*`), version without
/// `TOAdpMenuSheetCell` list.
pub const CASE_DIRECT_NAME: u32 = 0x2018d8;

/// Colours written by the game: top and bottom, RGBA, 128 = 1.0.
const BLUE_TOP: [u8; 4] = [0x10, 0x10, 0x70, 0x58];
const BLUE_BOTTOM: [u8; 4] = [0x50, 0x50, 0x50, 0x60];
/// Tint with no effect, forced on the name cell.
const NEUTRAL: u32 = 0x8080_8080;

impl Drawing<'_> {
    /// False if the function is not handled.
    pub(crate) fn call_battle(&mut self, a: &CallMenu) -> bool {
        match a.function {
            WINDOW_BLUE => {
                let [x0, y0, x1, y1] = [0, 1, 2, 3].map(|k| a.a[k] as i32 as f32);
                self.push_value(ElementInterface::flat_area([x0, y0, x1, y1], [BLUE_TOP, BLUE_TOP, BLUE_BOTTOM, BLUE_BOTTOM]));
                true
            }
            CASE_DIRECT_NAME => {
                let [number_value, x, y] = [a.a[0], a.a[1], a.a[2]];
                self.next_call(&CallMenu { function: CASE_NAME, a: [0, number_value, x, y, NEUTRAL, 0, 0, 0], ..Default::default() })
            }
            _ => false,
        }
    }
}

#[cfg(test)]
mod trials {
    use super::*;
    use crate::menus::{file_from_calls, Textures};

    fn call(function: u32, a: [u32; 4]) -> CallMenu {
        CallMenu { function, a: [a[0], a[1], a[2], a[3], 0, 0, 0, 0], ..Default::default() }
    }

    #[test]
    fn window_blue_vertical_gradient() {
        let mut file = Vec::new();
        let unknown_value = file_from_calls(&[call(WINDOW_BLUE, [20, 30, 182, 74])], &[], &mut Textures::default(), &mut file);
        assert_eq!((unknown_value, file.len()), (0, 1));
        assert_eq!(file[0].corners, [[20.0, 30.0], [182.0, 30.0], [20.0, 74.0], [182.0, 74.0]]);
        assert_eq!(file[0].colors, [BLUE_TOP, BLUE_TOP, BLUE_BOTTOM, BLUE_BOTTOM]);
    }

    /// Bar of the active character: light line in a fade, one pixel high (call lifted in battle).
    #[test]
    fn trait_active_bar() {
        let mut file = Vec::new();
        let mut a = call(crate::menus::functions::LINE, [206, 346, 256, 346]);
        (a.a[4], a.a[5]) = (0x0080_8080, 0x80a0_a0a0);
        assert_eq!(file_from_calls(&[a], &[], &mut Textures::default(), &mut file), 0);
        let (left_value, right_value) = ([128, 128, 128, 0], [160, 160, 160, 128]);
        assert_eq!(file[0].corners, [[206.0, 346.0], [256.0, 346.0], [206.0, 347.0], [256.0, 347.0]]);
        assert_eq!(file[0].colors, [left_value, right_value, left_value, right_value]);
    }

}
