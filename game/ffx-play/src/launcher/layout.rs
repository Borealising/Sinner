//! Layout of the launcher, independent of SDL and testable without a window.
//!
//! Role: place the title, the list of options, the "Preview" panel on the right,
//! the description of the selected option under the list and the two buttons,
//! without ever leaving the screen at 1280×720 nor at 800×600.
//!
//! Inputs: logical size of the screen, number of lines to display.
//! Outputs: [`Disposition`] (rectangles in pixels).
//! Origin: instruction from the supervisor (preview panel + description over 2-3 lines).

/// Rectangle in pixels, origin at the top left.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rect {
    pub x: usize,
    pub y: usize,
    pub l: usize,
    pub h: usize,
}

impl Rect {
    /// True if the point is inside the rectangle.
    pub fn contains_value(self, x: usize, y: usize) -> bool {
        x >= self.x && x < self.x + self.l && y >= self.y && y < self.y + self.h
    }

    /// True if the rectangle is entirely inside the screen.
    pub fn in_screen(self, width_value: usize, height_value: usize) -> bool {
        self.x + self.l <= width_value && self.y + self.h <= height_value
    }
}

/// Set of the areas computed for a screen size.
#[derive(Clone, Debug)]
pub struct Disposition {
    /// Title (40 px) and subtitle (20 px).
    pub title: Rect,
    pub panel: Rect,
    /// Left column: the drop-down list of options.
    pub list_value: Rect,
    /// Right column: thumbnail of the background / of the title screen.
    pub preview: Rect,
    /// Under the list: description of the selected option, over 2-3 lines.
    pub description: Rect,
    /// One entry per visible line, in display order.
    pub lines_value: Vec<Rect>,
    pub button_play: Rect,
    pub button_quit: Rect,
    /// Height of one line of the list.
    pub line_step: usize,
}

/// Computes the layout. The areas are built from the bottom up so that
/// the buttons, the description and the preview can never leave the screen.
pub fn compute(width_value: usize, height_value: usize, lines_count: usize) -> Disposition {
    let margin = (width_value / 25).clamp(12, 64);
    let useful_width = width_value.saturating_sub(2 * margin);

    let title = Rect { x: margin, y: height_value / 50, l: useful_width, h: 66 };

    let button_h = (height_value / 16).clamp(20, 36);
    let button_y = height_value.saturating_sub(button_h + margin / 3);
    let button_l = useful_width.saturating_sub(margin) / 2;
    let button_play = Rect { x: margin, y: button_y, l: button_l, h: button_h };
    let button_quit = Rect { x: margin * 2 + button_l, y: button_y, l: button_l, h: button_h };

    let panel_y = height_value / 6;
    let panel_h = height_value.saturating_sub(panel_y).saturating_sub(
        height_value.saturating_sub(button_y) + 8,
    );
    let panel = Rect { x: margin, y: panel_y, l: useful_width, h: panel_h };

    // Description: at least 2 lines of 22 px, at most 3, just under the list.
    let description_h = 72.min(panel.h / 4);
    let description = Rect {
        x: panel.x + 12,
        y: panel.y + panel.h - description_h - 8,
        l: panel.l - 24,
        h: description_h,
    };

    let column_x = panel.x + 12;
    let column_y = panel.y + 34;
    let column_h = description.y.saturating_sub(column_y + 8);
    let list_l = ((panel.l - 36) * 2) / 3;
    let list_value = Rect { x: column_x, y: column_y, l: list_l, h: column_h };
    let preview = Rect {
        x: column_x + list_l + 12,
        y: column_y,
        l: panel.l - 24 - list_l - 12,
        h: column_h,
    };

    let available = list_value.h.saturating_sub(4);
    let line_step = if lines_count == 0 {
        available
    } else {
        (available / lines_count).clamp(14, 34)
    };
    let lines_value = (0..lines_count)
        .map(|i| Rect {
            x: list_value.x + 8,
            y: list_value.y + i * line_step,
            l: list_value.l.saturating_sub(16),
            h: line_step.saturating_sub(2),
        })
        .collect();

    Disposition { title, panel, list_value, preview, description, lines_value, button_play, button_quit, line_step }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check(width_value: usize, height_value: usize, n: usize) {
        let d = compute(width_value, height_value, n);
        for r in [d.title, d.panel, d.list_value, d.preview, d.description, d.button_play, d.button_quit] {
            assert!(r.in_screen(width_value, height_value), "area off screen: {r:?}");
        }
        assert_eq!(d.lines_value.len(), n);
        for l in &d.lines_value {
            assert!(l.in_screen(width_value, height_value), "line off screen: {l:?}");
        }
        assert!(d.preview.x >= d.list_value.x + d.list_value.l, "preview overlaps the list");
        assert!(d.description.y >= d.list_value.y + d.list_value.h, "description overlaps the list");
        assert!(d.button_play.x + d.button_play.l <= d.button_quit.x);
    }

    #[test]
    fn setting_in_page_1280x720() {
        check(1280, 720, 8);
    }

    #[test]
    fn setting_in_page_800x600() {
        check(800, 600, 8);
    }

    #[test]
    fn setting_in_page_with_section_advanced() {
        check(1280, 720, 28);
        check(800, 600, 28);
    }

    #[test]
    fn click_in_line_and_preview() {
        let d = compute(1280, 720, 5);
        let l = d.lines_value[2];
        assert!(l.contains_value(l.x + 5, l.y + 2));
        assert!(!l.contains_value(l.x + 5, l.y - 2));
        assert!(d.preview.contains_value(d.preview.x + 4, d.preview.y + 4));
        assert!(!d.preview.contains_value(d.list_value.x + 4, d.list_value.y + 4));
    }
}
