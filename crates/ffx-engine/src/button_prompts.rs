//! Controller prompts for the known PAL icon sheet. Only complete button
//! quads select this small, separate atlas. No font, palette, image pack
//! or disc data is modified. Touch returns to the original draw immediately.
use super::{blend, mask, polygon, segment, shape, sharp_font, w, Image, SMOOTHNESS};
use crate::interface::ElementInterface;

const WIDTH: usize = 224;
const HEIGHT: usize = 40;
const TOP: usize = 56;
const START: usize = 10;
const KEEP_START: u64 = 1 << 44;
// (left, top, width, height) on the source sheet, then PS2 action index
// in ControllerLayout.h order. The physical Select button opens Glass,
// so the game's Select prompt still refers to the touch control.
const CELLS: [([usize; 4], usize); 9] = [
    ([0, 56, 24, 24], 6),
    ([24, 56, 24, 24], 8),
    ([48, 56, 24, 24], 7),
    ([72, 56, 24, 24], 9),
    ([128, 56, 24, 16], 4),
    ([152, 56, 24, 16], 2),
    ([176, 56, 24, 16], 5),
    ([200, 56, 24, 16], 3),
    ([48, 80, 48, 16], START),
];
const LABELS: [[&str; 11]; 3] = [
    [
        "L3", "R3", "L2", "R2", "L1", "R1", "", "", "", "", "OPTIONS",
    ],
    ["L3", "R3", "ZL", "ZR", "L", "R", "X", "A", "B", "Y", "+"],
    [
        "LS", "RS", "LT", "RT", "LB", "RB", "Y", "B", "A", "X", "MENU",
    ],
];

#[derive(Default)]
pub(crate) struct Prompts {
    pub(crate) requested: u64,
    uploaded: Option<(u64, usize)>,
}

// Packed by SinnerPromptKey. Zero disables all substitutions.
fn physical(key: u64, action: usize) -> usize {
    if action == START {
        START
    } else {
        ((key >> (4 + 4 * action)) & 15) as usize
    }
}

fn valid(key: u64) -> bool {
    if !(1..=3).contains(&(key & 15)) || key >> 45 != 0 {
        return false;
    }
    let bits = (0..10).fold(0_u16, |mask, i| mask | (1 << physical(key, i)));
    bits == 0x3ff
}

fn action([u0, v0, u1, v1]: [f32; 4]) -> Option<usize> {
    // A stretched shape can have a half-texel inset on one or both axes.
    let matches = |lo: f32, hi: f32, start: usize, size: usize| {
        let inset = lo - start as f32;
        (inset == 0.0 || inset == 0.5) && hi + inset == (start + size) as f32
    };
    CELLS.iter().find_map(|&([x, y, l, h], action)| {
        (matches(u0 * 256., u1 * 256., x, l) && matches(v0 * 128., v1 * 128., y, h))
            .then_some(action)
    })
}

impl Prompts {
    // The turn list uses two 8×16 pieces from the battle sheet. The digit
    // is drawn first, then possibly a scroll arrow, followed by the R.
    // Match both pieces, their spacing and the atlas before changing either.
    pub(crate) fn turn_list(
        &mut self,
        digit: &mut ElementInterface,
        rest: &mut [ElementInterface],
        place: &mut impl FnMut(Option<usize>, Image) -> usize,
    ) -> bool {
        if self.requested == 0 {
            return false;
        }
        let u = match digit.uv.map(|x| x * 256.) {
            [184., 224., 192., 240.] => 176., // R1
            [176., 224., 184., 240.] => 200., // R2
            _ => return false,
        };
        let mut next = rest.iter_mut();
        let Some(first) = next.next() else {
            return false;
        };
        let letter = if first.atlas == digit.atlas
            && first.uv.map(|x| x * 256.) == [176., 216., 192., 224.]
        {
            let Some(second) = next.next() else {
                return false;
            };
            second
        } else {
            first
        };
        let [x, y] = digit.corners[0];
        if digit.corners[3] != [x + 8., y + 16.]
            || letter.atlas != digit.atlas
            || letter.uv.map(|p| p * 256.) != [184., 240., 192., 256.]
            || letter.corners[0] != [x - 12., y]
            || letter.corners[3] != [x - 4., y + 16.]
        {
            return false;
        }
        let mut replacement = *digit;
        replacement.uv = [u / 256., 56. / 128., (u + 24.) / 256., 72. / 128.];
        // Fit the label on its existing backing. Keep the arrow, scissor
        // and fade. A single draw replaces both halves of the old label.
        replacement.corners = [
            [x - 12., y - 2.],
            [x + 12., y - 2.],
            [x - 12., y + 14.],
            [x + 12., y + 14.],
        ];
        if !self.redirect(&mut replacement, place) {
            return false;
        }
        *digit = replacement;
        letter.corners = [letter.corners[0]; 4];
        true
    }

    pub(crate) fn redirect(
        &mut self,
        quad: &mut ElementInterface,
        place: &mut impl FnMut(Option<usize>, Image) -> usize,
    ) -> bool {
        let key = self.requested;
        if key == 0 {
            return false;
        }
        let Some(i) = action(quad.uv) else {
            return false;
        };
        if i == START && key & KEEP_START != 0 {
            return false;
        }
        if key & 15 == 1 && i != START && physical(key, i) == i {
            return false; // Preserve the player's normal PlayStation symbols.
        }
        let slot = match self.uploaded {
            Some((previous, slot)) if previous == key => slot,
            _ => {
                if !valid(key) {
                    return false;
                }
                let slot = place(self.uploaded.map(|p| p.1), draw(key));
                self.uploaded = Some((key, slot));
                slot
            }
        };
        quad.atlas = slot;
        for pair in quad.uv.chunks_exact_mut(2) {
            pair[0] *= 256. / WIDTH as f32;
            pair[1] = (pair[1] * 128. - TOP as f32) / HEIGHT as f32;
        }
        true
    }
}

fn draw(key: u64) -> Image {
    let mut rgba = vec![0; WIDTH * HEIGHT * 4 * SMOOTHNESS * SMOOTHNESS];
    let family = (key & 15) as usize - 1;
    let font = sharp_font::font_value(5);
    for ([left, top, width, height], action) in CELLS {
        let button = physical(key, action);
        let area = [left, top - TOP, width, height];
        let large = height == 24;
        let circle = (6..10).contains(&button);
        let center = if large {
            9.5
        } else if action == START {
            21.5
        } else {
            10.5
        };
        let x = left as f32 + center;
        let y = (top - TOP) as f32 + if large { 9.0 } else { 8.0 };
        let r = if large { 8.8 } else { 7.5 };
        // Dark rim, light keyline, charcoal centre. Maintain contrast over
        // bright scenery and over the dark blue in-game help window.
        let distance = |u: f32, v: f32| {
            if circle {
                return (u - x).hypot(v - y) - r;
            }
            let dx = (u - x).abs() - (if action == START { 21. } else { center }) + 3.;
            let dy = (v - y).abs() - 4.6;
            dx.max(0.).hypot(dy.max(0.)) + dx.max(dy).min(0.) - 3.
        };
        for (inset, ink) in [
            (0., [6, 10, 18, 128]),
            (0.8, [220, 228, 242, 128]),
            (1.5, [23, 29, 40, 128]),
        ] {
            shape(&mut rgba, WIDTH, area, ink, &|u, v| distance(u, v) + inset);
        }
        let ink = match (family, button) {
            (2, 8) => [140, 244, 105, 128],
            (2, 7) => [255, 118, 106, 128],
            (2, 9) => [103, 200, 255, 128],
            (2, 6) => [255, 221, 91, 128],
            _ => [255, 255, 255, 128],
        };
        if family == 0 && circle {
            let s = (r - 2.8) * 0.8;
            shape(&mut rgba, WIDTH, area, ink, &|u, v| {
                let (a, b) = (u - x, v - y);
                let d =
                    match button {
                        6 => polygon((a, b), &[(0., -s), (s, 0.75 * s), (-s, 0.75 * s)]).abs(),
                        7 => (a.hypot(b) - s).abs(),
                        8 => segment((a, b), (-0.8 * s, -0.8 * s), (0.8 * s, 0.8 * s))
                            .min(segment((a, b), (0.8 * s, -0.8 * s), (-0.8 * s, 0.8 * s))),
                        _ => (a.abs().max(b.abs()) - 0.8 * s).abs(),
                    };
                d - 0.75
            });
            continue;
        }
        let text = LABELS[family][button];
        let l = if action == START {
            37
        } else if circle {
            if large {
                12
            } else {
                10
            }
        } else {
            16
        };
        let h = if circle && large { 13 } else { 11 };
        let (l, h) = (l * SMOOTHNESS, h * SMOOTHNESS);
        let drawing = mask(font, &w("pad", [0; 4], text, false), [l, h], false);
        let x0 = (x * SMOOTHNESS as f32) as usize - l / 2;
        let y0 = (y * SMOOTHNESS as f32) as usize - h / 2;
        for (i, &coverage) in drawing.face.iter().enumerate() {
            if coverage == 0 {
                continue;
            }
            let at = ((y0 + i / l) * WIDTH * SMOOTHNESS + x0 + i % l) * 4;
            let pixel = &mut rgba[at..at + 4];
            let under = [pixel[0], pixel[1], pixel[2], pixel[3]];
            pixel.copy_from_slice(&blend(under, ink, coverage));
        }
    }
    Image {
        width_value: (WIDTH * SMOOTHNESS) as u32,
        height_value: (HEIGHT * SMOOTHNESS) as u32,
        rgba,
        key_value: Default::default(),
        name_value: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PS: u64 = 0x98765432101;
    const SWITCH: u64 = 0x98765432102;
    const XBOX: u64 = 0x98765432103;
    const SWAPPED: u64 = 0x97865432102;

    fn icon(left: usize, top: usize, width: usize, height: usize) -> ElementInterface {
        ElementInterface::image(
            3,
            [11., 8., 35., 32.],
            [
                left as f32 / 256.,
                top as f32 / 128.,
                (left + width) as f32 / 256.,
                (top + height) as f32 / 128.,
            ],
            [[128; 4]; 4],
        )
    }

    #[test]
    fn exact_cells_only() {
        for ([x, y, l, h], i) in CELLS {
            let mut uv = icon(x, y, l, h).uv;
            assert_eq!(action(uv), Some(i));
            uv[0] += 0.5 / 256.;
            uv[2] -= 0.5 / 256.;
            assert_eq!(action(uv), Some(i));
            uv[3] -= 1. / 128.;
            assert_eq!(action(uv), None);
        }
        for other in [
            [96, 56, 8, 8],
            [0, 80, 48, 16],
            [0, 88, 56, 16],
            [15, 54, 15, 18],
            [24, 56, 12, 24],
        ] {
            let [x, y, l, h] = other;
            assert_eq!(action(icon(x, y, l, h).uv), None);
        }
    }

    #[test]
    fn prompts_follow_gameplay_remapping() {
        for key in [PS, SWITCH, XBOX, SWAPPED] {
            assert!(valid(key));
        }
        for invalid in [0, 1, 0x98765432104, 0x98765432f01, 0x98765432112, u64::MAX] {
            assert!(!valid(invalid));
        }
        let label = |k, i| LABELS[(k as usize & 15) - 1][physical(k, i)];
        assert_eq!(label(SWITCH, 8), "B");
        assert_eq!(label(SWITCH, 7), "A");
        assert_eq!(label(SWAPPED, 8), "A");
        assert_eq!(label(XBOX, 8), "A");
        assert_eq!(label(XBOX, 9), "X");
        assert_eq!(label(XBOX, 4), "LB");
        assert_eq!(label(SWITCH, 2), "ZL");
        assert_eq!(label(SWITCH, START), "+");
    }

    #[test]
    fn turn_order_requires_a_pair_and_preserves_the_arrow() {
        let mut prompts = Prompts {
            requested: SWITCH,
            ..Default::default()
        };
        let glyph = |x: f32, y: f32, u: f32, v: f32| {
            ElementInterface::image(
                5,
                [x, y, x + 8., y + 16.],
                [u, v, u + 8., v + 16.].map(|p| p / 256.),
                [[128; 4]; 4],
            )
        };
        let letter = glyph(20., 8., 184., 240.);
        let mut arrow = glyph(24., 20., 176., 216.);
        arrow.uv = [176., 216., 192., 224.].map(|p| p / 256.);
        let mut one = glyph(32., 8., 184., 224.);
        let mut two = glyph(32., 8., 176., 224.);
        let mut other = letter;
        other.atlas = 1;
        let mut upload = |_, _| 13;
        assert!(!prompts.turn_list(&mut two, &mut [], &mut upload));
        assert!(!prompts.turn_list(&mut one, &mut [other], &mut upload));
        assert!(!prompts.turn_list(&mut one, &mut [two, letter], &mut upload));
        assert_eq!(one.atlas, 5);
        assert!(prompts.turn_list(&mut one, &mut [letter], &mut upload));
        let mut rest = [arrow, letter];
        assert!(prompts.turn_list(&mut two, &mut rest, &mut upload));
        assert_eq!(rest[0].corners, arrow.corners);
        assert_eq!(rest[1].corners[0], rest[1].corners[3]);
        assert_eq!((one.atlas, two.atlas), (13, 13));
        assert_ne!(one.uv, two.uv);
        prompts.requested = 0;
        let mut original = glyph(32., 8., 176., 224.);
        assert!(!prompts.turn_list(&mut original, &mut [arrow, letter], &mut upload));
        assert_eq!(original.atlas, 5);
    }

    #[test]
    fn legacy_pads_keep_the_start_label() {
        for key in [PS, XBOX] {
            let mut prompts = Prompts::default();
            prompts.requested = key | KEEP_START;
            let mut start = icon(48, 80, 48, 16);
            let mut upload = |_, _| 11;
            assert!(valid(prompts.requested));
            assert!(!prompts.redirect(&mut start, &mut upload));
            let mut button = icon(0, 56, 24, 24);
            assert_eq!(prompts.redirect(&mut button, &mut upload), key == XBOX);
            prompts.requested = key;
            assert!(prompts.redirect(&mut start, &mut upload));
        }
    }

    #[test]
    fn switches_restore_original_without_rewriting_the_source() {
        let mut prompts = Prompts::default();
        let original = icon(24, 56, 24, 24);
        let mut uploads = Vec::new();
        for (key, expected) in [
            (0, false),
            (PS, false),
            (SWITCH, true),
            (0, false),
            (SWITCH, true),
            (SWAPPED, true),
            (XBOX, true),
            (0, false),
        ] {
            let mut q = original;
            prompts.requested = key;
            let replaced = prompts.redirect(&mut q, &mut |slot, image| {
                assert_eq!(slot, (!uploads.is_empty()).then_some(17));
                uploads.push(image);
                17
            });
            assert_eq!(replaced, expected);
            assert_eq!(q.atlas, if expected { 17 } else { original.atlas });
            assert_eq!(q.corners, original.corners);
            assert_eq!(q.colors, original.colors);
            if !expected {
                assert_eq!(q.uv, original.uv);
            }
        }
        assert_eq!(uploads.len(), 3);
        assert_ne!(uploads[0].rgba, uploads[1].rgba);
        assert_ne!(uploads[1].rgba, uploads[2].rgba);
        let cell = |i: usize, left: usize| {
            let image = &uploads[i];
            let stride = image.width_value as usize * 4;
            image
                .rgba
                .chunks_exact(stride)
                .take(24 * SMOOTHNESS)
                .flat_map(|row| &row[left * SMOOTHNESS * 4..(left + 24) * SMOOTHNESS * 4])
                .copied()
                .collect::<Vec<_>>()
        };
        assert_eq!(cell(0, 24), cell(1, 48));
        assert_eq!(cell(0, 48), cell(1, 24));
        assert_ne!(cell(0, 24), cell(1, 24));
        assert_eq!(cell(0, 0), cell(1, 0));
        assert!(cell(0, 96).iter().all(|&v| v == 0));
    }
}
