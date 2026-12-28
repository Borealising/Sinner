//! Menu, window and video text: one quad per call of the leaf functions `TOMakePktFont*`,
//! which receive the glyph already chosen. `data_value` = `TextItem` (20 bytes) then `TOGlyphInfo` (32 bytes).
//! Origin: ref/ffxdecomp/src/game/menu/to/to_1EF910.c (include/ffx/types_menu.h, menu_caption.h).
use crate::interface::{u16_, u8_};
use crate::menus::{rgba, CallMenu, Key, Color, Drawing, Source};

/// TOMakePktMovieFont1612Font / Edge (video subtitles).
pub const VIDEO_FULL: u32 = 0x1f0870;
pub const VIDEO_OUTLINE: u32 = 0x1f0a20;
/// `_TOMakePktFont1612Font` and `TOMakePktFont1612Font`.
pub const FULL: [u32; 2] = [0x1f0ec0, 0x1f0d58];
/// `TOMakePktFont1612Shadow` and `_...`.
pub const SHADOW: [u32; 2] = [0x1f1028, 0x1f11e0];
/// `TOMakePktFont1612Edge` and `_...`.
pub const OUTLINE: [u32; 2] = [0x1f1408, 0x1f1630];
/// TOMakePktFontLItalicFont / Edge.
pub const FULL_ITALIC: u32 = 0x1f1850;
pub const ITALIC_OUTLINE: u32 = 0x1f1a48;

/// M font (10x12) and 8x10 / 8x8 digits of the image `g_TOTextureImage`, one character per call:
/// TOAdpFontMCode, TOAdpFontM_ASCII, TODrawFont3d80Glyph, TODrawFont3d80SmallGlyph
/// (list, character, x, y, colours, r, g, b, a on the stack). `data_value` = the bytes pointed to by a1.
/// Cell: width, height, cells per row, first line.
pub const FONTS_SYMBOLS: [(u32, i32, i32, i32, i32); 4] =
    [(0x1f59f0, 10, 12, 24, 0), (0x1f6108, 10, 12, 24, 0x90), (0x1f66e8, 8, 10, 32, 0xc0), (0x1f6bd8, 8, 8, 32, 0xf0)];

/// `g_TOFontEdgeOffsets` and `g_TOMovieFontEdgeOffsets`: 10 offsets (x, y) in signed bytes.
const OFFSETS_OUTLINE: usize = 0x56fe90;
const OFFSETS_VIDEO: usize = 0x56fe78;
/// Text palettes (0x2EB8) and of its second half (0x2EBC).
const PALETTES: u16 = 0x2eb8;
const PALETTES_HIGH: u16 = 0x2ebc;
/// Advance of the top of an italic glyph.
const LEAN: f32 = 5.0;

impl Drawing<'_> {
    /// Character of the symbol fonts: its shadow shifted by one pixel, then itself.
    fn symbol(&mut self, a: &CallMenu, (f, l, h, rank, v_base): (u32, i32, i32, i32, i32)) {
        let c0 = u8_(&a.data_value, 0) as i32;
        let n = match f {
            0x1f59f0 if c0 < 0x30 => u8_(&a.data_value, 1) as i32 + 0xa0,
            0x1f59f0 => c0 - 0x30,
            _ => c0 - 0x20,
        };
        if a.data_value.is_empty() || n < 0 {
            return;
        }
        let (u, v) = ((n % rank / 2 * l) as f32, (n / rank * h + v_base) as f32);
        let (x, y) = (a.a[2] as i32 as f32, a.a[3] as i32 as f32);
        let color_value = [a.a[5] as u8, a.a[6] as u8, a.a[7] as u8, a.stack as u8];
        for (cbp, row, d) in [(PALETTES_HIGH, a.a[4] >> 4 & 15, 1.0), (PALETTES, a.a[4] & 15, 0.0)] {
            let key_value = Key { source: Source::Symbols, cbp, csa: ((2 * row + (n as u32 & 1)) & 15) as u8 };
            self.image(key_value, [x + d, y + d, x + d + l as f32, y + d + h as f32], [u, v, u + l as f32, v + h as f32], [color_value; 4]);
        }
    }

    /// True if the function is a text function.
    pub(crate) fn call_text(&mut self, a: &CallMenu) -> bool {
        let f = a.function;
        if let Some(&font_value) = FONTS_SYMBOLS.iter().find(|p| p.0 == f) {
            self.symbol(a, font_value);
            return true;
        }
        let others_value = [VIDEO_FULL, VIDEO_OUTLINE, FULL_ITALIC, ITALIC_OUTLINE];
        if !(others_value.contains(&f) || FULL.contains(&f) || SHADOW.contains(&f) || OUTLINE.contains(&f)) {
            return false;
        }
        let d = &a.data_value;
        if d.len() < 52 {
            return true;
        }
        let s16 = |o: usize| u16_(d, o) as i16 as f32;
        let color_value: Color = [u8_(d, 0), u8_(d, 1), u8_(d, 2), u8_(d, 3)];
        let (x, y, f13) = (s16(4), s16(6), u8_(d, 0x13));
        let (tbp, clut) = (u16_(d, 20), u16_(d, 24));
        let (u0, v0, u1, v1) = (s16(26), s16(28), s16(30), s16(32));
        let (offset_y, l, h) = (s16(34), s16(36), s16(38));
        let Some(source) = Source::font_value(self.ram, tbp) else { return true };
        // Dialogue windows and captions go through `TOMakePktFont1612` (film or not); menus call the `_` variants.
        let dialogue = [VIDEO_FULL, VIDEO_OUTLINE, FULL_ITALIC, ITALIC_OUTLINE, FULL[1], SHADOW[0], OUTLINE[0]].contains(&f);
        let replaced = if dialogue { crate::sharp_font::subtitles() } else { crate::sharp_font::menus() };
        let source = match source { Source::FontValue(i) if !replaced => Source::OriginalFont(i), s => s };
        let y = y + offset_y;

        // Palette row: low 4 bits for the text, high 4 bits for the shadow and outline.
        let full_value = FULL.contains(&f) || f == VIDEO_FULL || f == FULL_ITALIC;
        let (cbp, row) = if full_value {
            let r = (f13 & 15) as u16;
            if r >= 8 { (PALETTES_HIGH, r - 8) } else { (PALETTES, r) }
        } else {
            (PALETTES_HIGH, (f13 >> 4) as u16)
        };
        let key_value = Key { source, cbp, csa: ((2 * row + clut) & 15) as u8 };

        let italic = f == FULL_ITALIC || f == ITALIC_OUTLINE;
        let shadow = SHADOW.contains(&f);
        // The game aims at the centre of the texels (+8/16) because the GS centres its pixels on integers: here
        // this is already the case. Only the right edge of the italic remains, shortened by 12/16.
        let uv = if italic { [u0, v0, u1 - 0.75, v1] } else { [u0, v0, u1, v1] };
        let lean = if italic { LEAN } else { 0.0 };
        let table = if f == VIDEO_OUTLINE { Some(OFFSETS_VIDEO) } else if OUTLINE.contains(&f) || f == ITALIC_OUTLINE { Some(OFFSETS_OUTLINE) } else { None };
        let offsets: Vec<(f32, f32)> = match table {
            // Fine line: the game's ten copies would leave teeth; a circle of copies gives a smooth outline.
            Some(t) if crate::sharp_font::active() && crate::sharp_font::latin(source) => crate::sharp_font::outline_value(if t == OFFSETS_VIDEO { 1.4 } else { 2.2 }),
            Some(t) => (0..10).map(|i| (u8_(self.ram, t + 2 * i) as i8 as f32, u8_(self.ram, t + 2 * i + 1) as i8 as f32)).collect(),
            None if shadow => vec![(2.0, 2.0)],
            None => vec![(0.0, 0.0)],
        };
        // The video imposes its colour on the outline, and its alpha on the solid text.
        let color_value = match f {
            VIDEO_OUTLINE => rgba(0x2880_8080),
            VIDEO_FULL => [color_value[0], color_value[1], color_value[2], 0x60],
            _ => color_value,
        };
        for (dx, dy) in offsets {
            let (x, y) = (x + dx, y + dy);
            self.quad(key_value, [[x + lean, y], [x + l + lean, y], [x, y + h], [x + l, y + h]], uv, [color_value; 4]);
        }
        true
    }
}
