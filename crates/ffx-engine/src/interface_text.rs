//! Game text as interface quads: the 14x18 font (FTCX), its palettes and the message windows.
//! Origin: ref/ffxdecomp/src/game/menu/to (TOGetFontInfo, TOMakePktFont1612*, _TODrawMessageWaitNamesp).
//!
//! `FontValue::glyph` replaces `TextGlyphDraw` (TOMakePktFont1612) for a hook;
//! `messages_from_ram` replays the layout of the message windows (subtitles, dialogues).
use crate::map::Image;
use crate::interface::{u16_, u32_, u8_, ElementInterface, GS_OFFSET};

/// Font image: 128x216 with 4-bit indices; two glyphs per cell, separated by the palette.
const FONT_L: usize = 128;
const FONT_H: usize = 216;
const CELL_L: usize = 14;
const CELL_H: usize = 18;
const CELLS_PER_LINE: usize = 9;
/// One copy of the font per palette, stored in a single atlas: 8 columns x 4 rows.
const COPIES_PER_LINE: usize = 8;
/// The 16 palettes (CSA) of the CLUT blocks 0x2EB8 (text) then 0x2EBC (shadows and outlines).
const TEXT_BLOCK: usize = 0;
const SHADOW_BLOCK: usize = 1;
const ATLAS_L: usize = FONT_L * COPIES_PER_LINE;
const ATLAS_H: usize = FONT_H * 4;

/// `g_TOFonts` (MenuFont, 16 bytes); type 4 = Latin alphabet other than NTSC English.
const FONTS: usize = 0x66b530;
const FONT_LATIN: usize = 4;
/// `g_TOClutPackAdrs`: 64x64 CT32 image of the palettes, sent at 0x2EA0.
const PACKET_PALETTES: usize = 0x66b598;
/// Position of the two 16x16 blocks in this packet.
const CORNER_BLOCK: [(usize, usize); 2] = [(32, 16), (48, 16)];
/// `g_TOFontEdgeOffsets`: 10 offsets (x, y) of the outline.
const OFFSETS_OUTLINE: usize = 0x56fe90;
/// `g_TOMsgWindows`: 8 pointers to `TOMsgWindow` (include/ffx/types_platform.h).
const WINDOWS: usize = 0x668740;
const WINDOWS_COUNT: usize = 8;

/// `TextItem.f12`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Style { Shadow, Outline, Italic }

impl Style {
    pub fn from_f12(v: u8) -> Style {
        match v { 1 => Style::Outline, 3 => Style::Italic, _ => Style::Shadow }
    }
    /// Space added after each glyph.
    fn letter_spacing(self) -> i32 { if self == Style::Shadow { 2 } else { 4 } }
}

/// Resolved glyph: the useful fields of `TOGlyphInfo` (a1 of TextGlyphDraw).
#[derive(Clone, Copy, Debug)]
pub struct Glyph {
    pub u0: i16,
    pub v0: i16,
    pub width_value: i16,
    pub height_value: i16,
    pub offset_y: i16,
    /// 0 or 1: which of the two glyphs of the cell.
    pub half: u8,
}

/// The useful fields of `TextItem` (a0 of TextGlyphDraw).
#[derive(Clone, Copy, Debug)]
pub struct Stylo {
    pub x: i32,
    pub y: i32,
    pub color_value: [u8; 4],
    pub style: Style,
    /// `f13`: low 4 bits = text palette row, high 4 bits = that of the shadow.
    pub palette: u8,
}

pub struct FontValue {
    /// Index of the atlas sent to the GPU (`Interface::add_atlas`).
    pub atlas: usize,
    widths: Vec<u8>,
    outline_value: [(i32, i32); 10],
}

/// Pixels (4-bit index) and widths of an FTCX font file of the ISO (`FtcHdr` header).
pub fn ftcx(data: &[u8]) -> Option<(u16, &[u8], &[u8])> {
    if data.len() < 0x34 || &data[..4] != b"FTCX" {
        return None;
    }
    let pixels = data.get(u32_(data, 0x20) as usize..)?.get(..u32_(data, 0x24) as usize)?;
    let widths = data.get(u32_(data, 0x30) as usize..)?.get(..u32_(data, 0x10) as usize)?;
    Some((u16_(data, 8), pixels, widths))
}

/// Pixels of the Latin font loaded by the game (copy of the FTCX).
pub fn pixels_font_ram(ram: &[u8]) -> Option<&[u8]> {
    let a = u32_(ram, FONTS + 16 * FONT_LATIN) as usize & 0x1ff_ffff;
    (a != 0).then(|| ram.get(a..a + FONT_L * FONT_H / 2)).flatten()
}

/// Atlas of all the palettes: to be sent once.
pub fn atlas_font(ram: &[u8], pixels: &[u8]) -> Option<Image> {
    let packet = u32_(ram, PACKET_PALETTES) as usize;
    if packet == 0 || pixels.len() < FONT_L * FONT_H / 2 {
        return None;
    }
    let mut rgba = vec![0u8; ATLAS_L * ATLAS_H * 4];
    for (block_value, &(bx, by)) in CORNER_BLOCK.iter().enumerate() {
        for csa in 0..16 {
            // CSM1: rank of entry CSA*16+i in the 16x16 block (bits 3 and 4 swapped).
            let palette: [[u8; 4]; 16] = std::array::from_fn(|i| {
                let n = csa * 16 + i;
                let j = (n & 0xe7) | (n & 8) << 1 | (n & 16) >> 1;
                let a = packet + 4 * (64 * (by + j / 16) + bx + j % 16);
                std::array::from_fn(|k| u8_(ram, a + k))
            });
            let copy = block_value * 16 + csa;
            let (ox, oy) = (copy % COPIES_PER_LINE * FONT_L, copy / COPIES_PER_LINE * FONT_H);
            for y in 0..FONT_H {
                for x in 0..FONT_L {
                    let n = y * FONT_L + x;
                    let index = (pixels[n / 2] >> (4 * (n & 1))) & 15;
                    let o = 4 * ((oy + y) * ATLAS_L + ox + x);
                    rgba[o..o + 4].copy_from_slice(&palette[index as usize]);
                }
            }
        }
    }
    Some(Image { width_value: ATLAS_L as u32, height_value: ATLAS_H as u32, rgba, key_value: Default::default(), name_value: None })
}

impl FontValue {
    /// `atlas`: index returned for the image of `atlas_font`.
    pub fn new_data(ram: &[u8], atlas: usize) -> FontValue {
        let font_data = FONTS + 16 * FONT_LATIN;
        let widths = u32_(ram, font_data + 4) as usize;
        let outline_value = std::array::from_fn(|i| (u8_(ram, OFFSETS_OUTLINE + 2 * i) as i8 as i32, u8_(ram, OFFSETS_OUTLINE + 2 * i + 1) as i8 as i32));
        FontValue { atlas, widths: (0..0x400).map(|i| u8_(ram, widths + i)).collect(), outline_value }
    }

    /// `TOGetFontInfo` for the Latin font; `None` for the codes of the other fonts.
    pub fn resolve(&self, code: &[u8]) -> Option<Glyph> {
        let index = match *code {
            [c @ 0x30..=0xff, ..] => c as usize - 0x30,
            [c @ 0x2c..=0x2f, d @ 0x30..=0xff, ..] => (c as usize - 0x2b) * 0xd0 + d as usize - 0x30,
            _ => return None,
        };
        Some(Glyph {
            u0: ((index % (2 * CELLS_PER_LINE)) / 2 * CELL_L) as i16,
            v0: (index / (2 * CELLS_PER_LINE) * CELL_H) as i16,
            width_value: *self.widths.get(index)? as i8 as i16,
            height_value: CELL_H as i16,
            offset_y: if (0xea..0x104).contains(&index) { 2 } else { 0 },
            half: (index & 1) as u8,
        })
    }

    /// `TOMakePktFont1612`: shadow or outline then glyph; returns the pen advance.
    pub fn glyph(&self, g: &Glyph, s: &Stylo, file: &mut Vec<ElementInterface>) -> i32 {
        let (bottom, top_value) = ((s.palette & 15) as usize, (s.palette >> 4) as usize);
        let text_value = if bottom >= 8 { (SHADOW_BLOCK, (bottom - 8) * 2 + g.half as usize) } else { (TEXT_BLOCK, bottom * 2 + g.half as usize) };
        let shadow = (SHADOW_BLOCK, (top_value * 2 + g.half as usize) & 15);
        let mut quad = |(block_value, csa): (usize, usize), dx: i32, dy: i32, half_texel: bool| {
            let copy = block_value * 16 + csa;
            let (ox, oy) = ((copy % COPIES_PER_LINE * FONT_L) as f32, (copy / COPIES_PER_LINE * FONT_H) as f32);
            let italic = s.style == Style::Italic;
            // Game texel offsets: +8/16 everywhere, -4/16 on the right edge of the italic.
            let (d0, d1, dv) = match (italic, half_texel) { (true, _) => (0.5, -0.25, 0.5), (_, true) => (0.5, 0.5, 0.5), _ => (0.0, 0.0, 0.0) };
            let (x, y) = ((s.x + dx) as f32 + GS_OFFSET, (s.y + g.offset_y as i32 + dy) as f32 + GS_OFFSET);
            let uv = [(ox + g.u0 as f32 + d0) / ATLAS_L as f32, (oy + g.v0 as f32 + dv) / ATLAS_H as f32,
                (ox + (g.u0 + g.width_value) as f32 + d1) / ATLAS_L as f32, (oy + (g.v0 + g.height_value) as f32 + dv) / ATLAS_H as f32];
            file.push(ElementInterface::image(self.atlas, [x, y, x + g.width_value as f32, y + g.height_value as f32], uv, [s.color_value; 4]).lean(if italic { 5.0 } else { 0.0 }));
        };
        match s.style {
            Style::Shadow => quad(shadow, 2, 2, true),
            Style::Outline | Style::Italic => for (dx, dy) in self.outline_value { quad(shadow, dx, dy, false) },
        }
        quad(text_value, 0, 0, false);
        g.width_value as i32 + s.style.letter_spacing()
    }
}

/// `TOGetGroup`: 1 end of line, 2 command, 3 macro, 4 glyph.
fn group(c: u8) -> u8 {
    match c { 0..=3 => 1, 7..=11 | 13 | 14 | 16 => 2, 18..=35 => 3, _ => 4 }
}

/// `TOSkipCode`: length of a code.
fn length_value(c: u8) -> usize {
    match c { 7..=11 | 13 | 14 | 16 | 18..=47 => 2, _ => 1 }
}

/// Width in pixels of the line starting at `a` (up to the next end-of-line code).
fn line_width(ram: &[u8], font_value: &FontValue, mut a: usize, style: Style) -> i32 {
    let mut l = 0;
    for _ in 0..256 {
        let c = u8_(ram, a);
        if group(c) == 1 {
            break;
        }
        if group(c) == 4 {
            l += font_value.resolve(&[c, u8_(ram, a + 1)]).map_or(0, |g| g.width_value as i32 + style.letter_spacing());
        }
        a += length_value(c);
    }
    l
}

/// A voice can start before its caption. During a scene skip, wait until the game has
/// finished displaying a page before asking it to stop the voice. A choice needs input.
pub fn dialogue_page_ready(ram: &[u8]) -> bool {
    let mut ready = false;
    for w in visible_windows(ram) {
        if u16_(ram, w + 0x1e) == 1 { return false; }
        ready |= u16_(ram, w + 0x2c) == 2;
    }
    ready
}

fn visible_windows(ram: &[u8]) -> impl Iterator<Item = usize> + '_ {
    (0..WINDOWS_COUNT).filter_map(move |i| {
        let w = u32_(ram, WINDOWS + 4 * i) as usize & 0x1ff_ffff;
        (w != 0 && w + 0x2e <= ram.len() && u16_(ram, w) != 0 && u16_(ram, w + 2) == 0)
            .then_some(w)
    })
}

/// A visible, fully opened confirmation or choice. Mode 2 includes both
/// blocking dialogue (e.g. a merchant's greeting) and passive HUD captions.
pub fn confirm_window(ram: &[u8], allow_page: bool) -> bool {
    visible_windows(ram).any(|w| {
        if u16_(ram, w + 0x2c) != 2 { return false; }
        match u16_(ram, w + 8) {
            0 => allow_page || u16_(ram, w + 0x1e) == 1,
            2 => allow_page && u16_(ram, w + 0xc) == 1 && u16_(ram, w + 0x18) == 4
                && u16_(ram, w + 0x24) == 0,
            _ => false,
        }
    })
}

/// Adds the text of the open message windows. Returns the number of codes not handled (macros,
/// extended fonts, button icons).
pub fn messages_from_ram(ram: &[u8], font_value: &FontValue, file: &mut Vec<ElementInterface>) -> usize {
    let mut ignores = 0;
    for i in 0..WINDOWS_COUNT {
        let w = u32_(ram, WINDOWS + 4 * i) as usize;
        // open, hidden.
        if w == 0 || u16_(ram, w) == 0 || u16_(ram, w + 2) == 1 {
            continue;
        }
        let field = |d: usize| u16_(ram, w + d) as i16 as i32;
        let (x0, y0, x1) = (field(0x40), field(0x42), field(0x44));
        let style = Style::from_f12(u8_(ram, w + 0x1a));
        let mut s = Stylo { x: x0, y: y0, color_value: std::array::from_fn(|k| u8_(ram, w + 0x48 + k)), style, palette: 0 };
        let line_spacing = if style == Style::Outline { 22 } else { 20 };
        let (center, show_name) = (field(0x0e) == 1, field(0x22) == 1);
        let reveal = u32_(ram, w + 0x90).min(1024);
        let mut a = u32_(ram, w + 0x84) as usize;
        // Line 0: speaker name; column start of the following lines.
        let (mut line_value, mut words_value, mut start_x) = (0, 0, x0);
        let mut step = 0;
        while words_value < reveal && step < 2048 {
            step += 1;
            let c = u8_(ram, a);
            let next_here = u8_(ram, a + 1);
            match group(c) {
                4 => {
                    words_value += 1;
                    if line_value > 0 || show_name {
                        match font_value.resolve(&[c, next_here]) {
                            Some(g) => s.x += font_value.glyph(&g, &s, file),
                            None => ignores += 1,
                        }
                    }
                }
                1 => {
                    if line_value == 0 {
                        start_x = s.x;
                    } else {
                        s.x = start_x;
                        s.y += line_spacing;
                    }
                    line_value += 1;
                    if center {
                        s.x = x0 + (x1 - x0 - line_width(ram, font_value, a + 1, style)) / 2;
                    }
                }
                2 => {
                    // `TOSetDrawInfo`: advance or alignment (7), button icon (11).
                    if c == 7 {
                        match next_here {
                            0xe0..=0xef => s.x += next_here as i32 - 0xe0,
                            0x31 | 0x38 => s.x = x0 + (x1 - x0 - line_width(ram, font_value, a + 2, style)) / 2,
                            0x32 => s.x = x1 - line_width(ram, font_value, a + 2, style),
                            0x40..=0x7f => s.x = x0 + (next_here as i32 - 0x40) * 4,
                            _ => {}
                        }
                    }
                    ignores += (c == 11) as usize;
                    words_value += (c == 9 && next_here >= 0xc0) as u32;
                }
                _ => ignores += 1,
            }
            if c == 0 {
                break;
            }
            a += length_value(c);
        }
    }
    ignores
}

#[cfg(test)]
mod tests {
    use super::{dialogue_page_ready, WINDOWS};

    #[test]
    fn voice_cut_waits_for_the_caption_and_respects_choices() {
        let mut ram = vec![0u8; WINDOWS + 32];
        let w = 0x100;
        ram[WINDOWS..WINDOWS + 4].copy_from_slice(&(w as u32).to_le_bytes());
        assert!(!dialogue_page_ready(&ram));
        ram[w] = 1;
        ram[w + 0x2c] = 1; // Text is still appearing.
        assert!(!dialogue_page_ready(&ram));
        ram[w + 0x2c] = 2;
        assert!(dialogue_page_ready(&ram));
        ram[w + 2] = 1;
        assert!(!dialogue_page_ready(&ram));
        ram[w + 2] = 0;
        ram[WINDOWS + 4..WINDOWS + 8].copy_from_slice(&0x200u32.to_le_bytes());
        ram[0x200] = 1;
        ram[0x21e] = 1;
        assert!(!dialogue_page_ready(&ram));
        ram[0x200] = 0;
        ram[w + 0x2c] = 4; // Closing.
        assert!(!dialogue_page_ready(&ram));
        ram[w] = 0;
        ram[w + 0x2c] = 2;
        assert!(!dialogue_page_ready(&ram));
    }
}
