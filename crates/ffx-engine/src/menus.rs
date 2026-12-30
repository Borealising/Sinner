//! Menus: shapes (frames, plates, cursors, buttons) taken from the game's image sheets.
//!
//! The game draws its menus with simple functions (`TOAdpEasyShapeXYWHC2`, `TOMakePktShapeCursor`,
//! `TODrawBoxXYWHC2`...). The native game records these calls (`CallMenu`: address and arguments);
//! `file_from_calls` derives interface quads from them. No graphics packet of the game is read back.
//! Origin: ref/ffxdecomp/src/game/menu/to (to_1FA0E8.c, to_1F5060.c, to_1F8418.c, to_1EF910.c,
//! to_1F1EB8.c, to_204080.c), menu/menu_2004D0.c, menu/menu_201760.c.
use crate::interface::{u16_, u32_, u8_, ElementInterface, WHITE, FULL_SCREEN};
pub use crate::menu_textures::{Key, Source, Textures};

/// Shape banks (`g_TOShapeBank0..2`): count, then offsets; a shape = number of pieces then
/// pieces of 12 bytes {u, v, dx, dy, l u16, h u16, mirror x u16, mirror y u16}.
const BANKS: [usize; 3] = [0x321328, 0x322190, 0x323440];
/// Identifiers of the game's functions: 0 and 200 -> bank 0, 400 -> bank 1, 600 -> bank 2.
const FIRST_ID: [(u32, usize); 4] = [(600, 2), (400, 1), (200, 0), (0, 0)];
/// `g_TOCursorColorHand`, followed by `g_TOCursorColorMode4` and `5`.
const MAIN_COLOR: usize = 0x3241cc;
/// `g_TOBtlIconUvRects`.
const CASES_ICONS_BATTLE: usize = 0x570000;
/// `g_TOIconSpriteRects`: {u, v, l, h} as s16.
const CASES_ICONS_LEAF: usize = 0x56ff98;
/// `g_TOMsgWindows` and `g_TOMsgSelects`.
const WINDOWS: usize = 0x668740;
const CHOICE: usize = 0x669ae0;

const NEUTRAL: u32 = 0x8080_8080;
/// Common TEX0s: menu sheet (tbp 0x3E00, cbp 0x2EA0) and battle sheet (0x3F00, 0x2EA4).
pub(crate) const LEAF_MENUS: Key = Key { source: Source::Menus, cbp: 0x2ea0, csa: 0 };
pub(crate) const LEAF_BATTLE: Key = Key { source: Source::Battle, cbp: 0x2ea4, csa: 0 };

pub(crate) type Color = [u8; 4];
type File = Vec<ElementInterface>;

/// Call of a game drawing function: PAL address, registers a0..a7 (r4..r11) on entry, word on the top of
/// the stack (9th argument) and copy of the structures the function receives by pointer.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CallMenu { pub function: u32, pub a: [u32; 8], pub stack: u32, pub data_value: Vec<u8> }

/// Piece of a shape (`MenuShapePart`).
#[derive(Clone, Copy, Debug)]
struct Piece { u: i32, v: i32, dx: i32, dy: i32, l: i32, h: i32, mirror: [bool; 2] }

/// Pieces of a shape and the bank it comes from (`TOGetEasyShapeAdrs`).
fn pieces(ram: &[u8], id: u32) -> (usize, Vec<Piece>) {
    let &(first_value, bank) = FIRST_ID.iter().find(|p| id >= p.0).unwrap();
    let (base, n) = (BANKS[bank], (id - first_value) as usize);
    if n >= u32_(ram, base) as usize {
        return (bank, Vec::new());
    }
    let shape = base + u32_(ram, base + 4 + 4 * n) as usize;
    let list_value = (0..u32_(ram, shape).min(64) as usize).map(|i| {
        let p = shape + 4 + 12 * i;
        let word_value = |d: usize| u16_(ram, p + d) as i32;
        Piece { u: u8_(ram, p) as i32, v: u8_(ram, p + 1) as i32, dx: u8_(ram, p + 2) as i8 as i32, dy: u8_(ram, p + 3) as i8 as i32,
            l: word_value(4), h: word_value(6), mirror: [word_value(8) == 1, word_value(10) == 1] }
    }).collect();
    (bank, list_value)
}

/// Drawer: translates each game function into quads.
pub(crate) struct Drawing<'a> { pub(crate) ram: &'a [u8], textures: &'a mut Textures, file: &'a mut File, slice_value: [u16; 4], under_titles: bool }

/// Cutscene subtitles: the game composes them in a 512x128 image placed at this height
/// (`TODrawMovieMessage`). They are drawn directly at their place.
const HEIGHT_UNDER_TITLES: u16 = 288;

pub(crate) fn rgba(c: u32) -> Color { c.to_le_bytes() }
pub(crate) fn left_right(c0: u32, c1: u32) -> [Color; 4] { [rgba(c0), rgba(c1), rgba(c0), rgba(c1)] }

impl Drawing<'_> {
    pub(crate) fn push_value(&mut self, mut e: ElementInterface) {
        e.slice_value = self.slice_value;
        if self.under_titles { for c in &mut e.corners { c[1] += HEIGHT_UNDER_TITLES as f32; } }
        e.sharp_edges = e.atlas != WHITE;
        self.file.push(e);
    }

    /// Clipping rectangle of the game (GS SCISSOR register), inclusive bounds.
    pub(crate) fn slice_gs(&mut self, [x0, y0, x1, y1]: [i32; 4]) {
        let clamp_value = |v: i32, max: u16| v.clamp(0, max as i32) as u16;
        self.slice_value = [clamp_value(x0, 512), clamp_value(y0, 416), clamp_value(x1 + 1, 512), clamp_value(y1 + 1, 416)];
        self.under_titles = false;
    }

    /// Textured quad: top-left, top-right, bottom-left, bottom-right corners in pixels; `uv` = u0, v0, u1, v1 in texels of the image `key_value`.
    pub(crate) fn quad(&mut self, key_value: Key, corners: [[f32; 2]; 4], uv: [f32; 4], colors: [Color; 4]) {
        let Some((n, [l, h])) = self.textures.index_value(self.ram, key_value) else { return };
        let mut e = ElementInterface::image(n, [0.0; 4], [uv[0] / l, uv[1] / h, uv[2] / l, uv[3] / h], colors);
        e.corners = corners;
        self.push_value(e);
    }

    /// Rectangle x0, y0, x1, y1 in pixels.
    pub(crate) fn image(&mut self, key_value: Key, [x0, y0, x1, y1]: [f32; 4], uv: [f32; 4], colors: [Color; 4]) {
        self.quad(key_value, [[x0, y0], [x1, y0], [x0, y1], [x1, y1]], uv, colors);
    }

    /// Rectangle of a 256x256 sheet (0 menus, 1 battle), in whole pixels.
    pub(crate) fn leaf(&mut self, bank: usize, r: [i32; 4], uv: [f32; 4], colors: [Color; 4]) {
        let key_value = match bank { 0 => LEAF_MENUS, 1 => LEAF_BATTLE, _ => return };
        self.image(key_value, r.map(|v| v as f32), uv, colors);
    }

    /// `TOAdpEasyShapeXYWHC2`: l or h zero = own size. A stretched piece stops in the middle of its
    /// last texel, so as not to spill over its neighbour.
    fn shape(&mut self, id: u32, x: i32, y: i32, l: i32, h: i32, c0: u32, c1: u32) {
        let (bank, list_value) = pieces(self.ram, id);
        for p in list_value {
            let axis_value = |request_value: i32, clean: i32, start_data: i32, texel: i32, mirror: bool| {
                let size_value = if request_value == 0 { clean } else { request_value };
                let t = if request_value == 0 { [texel as f32, (texel + clean) as f32] } else { [texel as f32 + 0.5, (texel + clean) as f32 - 0.5] };
                (start_data, start_data + size_value, if mirror { [t[1], t[0]] } else { t })
            };
            let (x0, x1, u) = axis_value(l, p.l, x + p.dx, p.u, p.mirror[0]);
            let (y0, y1, v) = axis_value(h, p.h, y + p.dy, p.v, p.mirror[1]);
            // A mirror swaps the edges: the colours follow.
            let c = if p.mirror[0] { left_right(c1, c0) } else { left_right(c0, c1) };
            if bank == 2 {
                self.icons([x0, y0, x1, y1], [u[0], v[0], u[1], v[1]], 3 * 16 + 2, c);
            } else {
                self.leaf(bank, [x0, y0, x1, y1], [u[0], v[0], u[1], v[1]], c);
            }
        }
    }

    /// Rectangle of the icon sheet with the palette `copy` (block 0x2EC0 + 4n, 16 rows per block).
    fn icons(&mut self, r: [i32; 4], uv: [f32; 4], copy: usize, c: [Color; 4]) {
        let key_value = Key { source: Source::Icons, cbp: 0x2ec0 + 4 * (copy / 16) as u16, csa: (copy % 16) as u8 };
        self.image(key_value, r.map(|v| v as f32), uv, c);
    }

    /// Frame in nine pieces: fixed corners, stretched edges and background. `u` and `v`: the 4 texel limits.
    fn new_here(&mut self, bank: usize, [x0, y0, x1, y1]: [i32; 4], u: [i32; 4], v: [i32; 4], bottom: i32, right_value: i32) {
        let (xs, ys) = ([x0, x0 + u[1] - u[0], x1 - right_value, x1], [y0, y0 + v[1] - v[0], y1 - bottom, y1]);
        for j in 0..3 {
            for i in 0..3 {
                // The stretched pieces stop in the middle of the last texel.
                let clamp_value = |t: [i32; 4], k: usize| if k == 1 { [t[1] as f32 + 0.5, t[2] as f32 - 0.5] } else { [t[k] as f32, t[k + 1] as f32] };
                let (a, b) = (clamp_value(u, i), clamp_value(v, j));
                self.leaf(bank, [xs[i], ys[j], xs[i + 1], ys[j + 1]], [a[0], b[0], a[1], b[1]], [[128; 4]; 4]);
            }
        }
    }

    pub(crate) fn box_value(&mut self, [x0, y0, x1, y1]: [i32; 4], colors: [Color; 4]) {
        self.push_value(ElementInterface::flat_area([x0, y0, x1, y1].map(|v| v as f32), colors));
    }

    /// `TOMakePktShapeCursor`: 0 menu hand, 4 and 5 target hands in battle (clamped to the screen).
    fn cursor(&mut self, mode: u32, x: i32, y: i32) {
        let (id, x, y, color_value) = match mode {
            0 => (0x2d, x, y, MAIN_COLOR),
            4 => (8, x.clamp(0x22, 0x200), y.clamp(9, 0x197), MAIN_COLOR + 4),
            5 => (9, if x > 0x200 { 0x1de } else { x.max(0) }, y.clamp(9, 0x197), MAIN_COLOR + 8),
            _ => return,
        };
        // Target hands track projected actors. Menu hands stay in HUD space.
        let scale=if mode==0 {1.0} else {crate::vertical()};
        let x=(256.0+(x as f32-256.0)*scale).round() as i32;
        let y=(208.0+(y as f32-208.0)*scale).round() as i32;
        self.main_de_menu(id, color_value, x, y);
    }

    /// First piece: tinted halo; the others: the hand.
    fn main_de_menu(&mut self, id: u32, color_value: usize, x: i32, y: i32) {
        for (i, p) in pieces(self.ram, id).1.into_iter().enumerate() {
            let c = rgba(if i == 0 { u32_(self.ram, color_value) } else { NEUTRAL });
            let (x, y) = (x + p.dx, y + p.dy);
            self.leaf(0, [x, y, x + p.l, y + p.h], [p.u, p.v, p.u + p.l, p.v + p.h].map(|v| v as f32), [c; 4]);
        }
    }

    /// `TOAdpShapePartIndexXYWHC2`: start of a shape, cut at width l (windows that open).
    fn piece(&mut self, id: u32, x: i32, y: i32, l: i32, h: i32, c0: u32, c1: u32) {
        let (bank, list_value) = pieces(self.ram, id);
        if l == 0 || h == 0 || bank == 2 {
            return;
        }
        for p in list_value {
            let (x, y) = (x + p.dx, y + p.dy);
            let mut uv = [p.u, p.v, p.u + l, p.v + p.h].map(|v| v as f32);
            if p.mirror[0] { uv.swap(0, 2) }
            if p.mirror[1] { uv.swap(1, 3) }
            let c = if p.mirror[0] { left_right(c1, c0) } else { left_right(c0, c1) };
            self.leaf(bank, [x, y, x + l, y + h], uv, c);
        }
    }

    /// Bar in three pieces: fixed ends, stretched middle.
    fn bar(&mut self, bank: usize, x: [i32; 4], y: i32, u: [i32; 4], v: [i32; 2], c: Color) {
        for i in 0..3 {
            let t = if i == 1 { [u[1] as f32 + 0.5, u[2] as f32 - 0.5] } else { [u[i] as f32, u[i + 1] as f32] };
            self.leaf(bank, [x[i], y, x[i + 1], y + v[1] - v[0]], [t[0], v[0] as f32, t[1], v[1] as f32], [c; 4]);
        }
    }

    /// Executes a call; false if the function is not handled.
    fn call(&mut self, a: &CallMenu) -> bool {
        let i = a.a.map(|v| v as i32);
        // These functions reset the clipping to the whole screen themselves.
        if matches!(a.function, functions::CURSOR | functions::FRAME_MENU | functions::FRAME_BATTLE | functions::BLACK_BAR | functions::DIGIT_DAMAGE) {
            self.slice_value = FULL_SCREEN;
        }
        let rgba_list = [a.a[4] as u8, a.a[5] as u8, a.a[6] as u8, a.a[7] as u8];
        match a.function {
            functions::SHAPE => self.shape(a.a[1], i[2], i[3], i[4], i[5], a.a[6], a.a[7]),
            functions::PIECE => self.piece(a.a[1], i[2], i[3], i[4], i[5], a.a[6], a.a[7]),
            functions::CURSOR => self.cursor(a.a[0], i[1], i[2]),
            functions::SPHERE_GRID_CURSOR => self.main_de_menu(if a.a[1] == 0 { 8 } else { 9 }, MAIN_COLOR, i[2], i[3]),
            functions::MENU_CURSOR => self.main_de_menu(if a.a[1] == 0 { 0x2d } else { 9 }, MAIN_COLOR, i[2], i[3]),
            functions::BOX_XY2 => self.box_value([i[0], i[1], i[2], i[3]], [rgba_list; 4]),
            functions::BOX_LH => self.box_value([i[0], i[1], i[0] + i[2], i[1] + i[3]], [rgba_list; 4]),
            // Drawn without blending.
            functions::OPAQUE_BOX if self.under_titles => {} // erases the intermediate image
            functions::OPAQUE_BOX => self.box_value([i[0], i[1], i[0] + i[2], i[1] + i[3]], [[rgba_list[0], rgba_list[1], rgba_list[2], 128]; 4]),
            functions::BOX_C2 | functions::PLATE_C2 | functions::RECTANGLE_MENU | functions::RECTANGLE_MENU2 =>
                self.box_value([i[0], i[1], i[0] + i[2], i[1] + i[3]], left_right(a.a[4], a.a[5])),
            functions::LINE => self.trait_end([i[0], i[1], i[2], i[3]].map(|v| v as f32), rgba(a.a[4]), rgba(a.a[5])),
            functions::GAUGE => {
                // The gradient is that of the full gauge (a6), cut at width l.
                let (c0, c1, full_data) = (rgba(a.a[4]), rgba(a.a[5]), i[6].max(1));
                let tip = std::array::from_fn(|k| if k < 3 { ((c1[k] as i32 - c0[k] as i32) * i[2] / full_data + c0[k] as i32) as u8 } else { 128 });
                self.box_value([i[0], i[1], i[0] + i[2], i[1] + i[3]], [c0, tip, c0, tip]);
            }
            functions::SCROLLBAR => {
                let (x, y, l, h, start_data, page, total) = (i[1], i[2], i[3], i[4], i[5], i[6], i[7]);
                if page < total {
                    let step = h as f64 / total as f64;
                    let top_value = y as f64 + step * start_data as f64;
                    let bottom = if start_data + page >= total { y + h } else { (top_value + step * page as f64) as i32 };
                    self.box_value([x, y, x + l, y + h], [[0x11, 0x11, 0x11, 128]; 4]);
                    self.box_value([x + 1, top_value as i32, x + l - 1, bottom], [[0xf0, 0xf0, 0xf0, 128]; 4]);
                }
            }
            functions::FRAME_MENU => self.new_here(0, [i[1], i[2], i[3], i[4]], [0x88, 0x99, 0x9d, 0xae], [0, 0x0a, 0x0e, 0x18], 10, 17),
            functions::FRAME_BATTLE => self.new_here(1, [i[1], i[2], i[3], i[4]], [0x93, 0x9b, 0xa0, 0xa9], [0x98, 0xa0, 0xa3, 0xac], 9, 9),
            functions::FRAME_1612 => self.new_here(0, [i[1], i[2], i[1] + i[3], i[2] + i[4]], [0xd8, 0xe3, 0xe7, 0xf2], [0x28, 0x2c, 0x30, 0x35], 5, 11),
            functions::BLACK_BAR => self.box_value([i[1], i[2], i[1] + i[3], i[2] + 0x13], [[0, 0, 0, 128]; 4]),
            functions::BAR_TIPS => self.bar(0, [i[1] - 14, i[1], i[1] + i[3], i[1] + i[3] + 12], i[2] - 3, [0x67, 0x75, 0x79, 0x85], [0, 0x13], rgba_list),
            functions::ICON_MENU => {
                // Icons 15x18, 17 per row; palette = number.
                let n = a.a[3] & 0xff;
                let (u, v) = ((n % 17 * 15) as f32, (n / 17 * 18) as f32);
                self.icons([i[1], i[2], i[1] + 15, i[2] + 18], [u, v, u + 15.0, v + 18.0], n as usize & 63, [rgba_list; 4]);
            }
            functions::ICON_BATTLE => {
                let n = a.a[1] as usize & 3;
                let t: [i32; 4] = std::array::from_fn(|k| u16_(self.ram, CASES_ICONS_BATTLE + 8 * n + 2 * k) as i16 as i32);
                self.icons([i[2], i[3], i[2] + t[2] - t[0], i[3] + t[3] - t[1]], t.map(|v| v as f32), 48 + 13 - n, [rgba_list; 4]);
            }
            functions::ICON_LEAF => {
                let c = CASES_ICONS_LEAF + 8 * a.a[3].min(12) as usize;
                let [u, v, l, h]: [i32; 4] = std::array::from_fn(|k| u16_(self.ram, c + 2 * k) as i16 as i32);
                self.leaf(0, [i[1], i[2], i[1] + l, i[2] + h], [u, v, u + l, v + h].map(|v| v as f32), [[128; 4]; 4]);
            }
            functions::DIGIT_DAMAGE => {
                let (u, v) = (i[1] % 5 * 12 + 0x70, i[1] / 5 * 16 + 0x40);
                self.leaf(1, [i[2], i[3], i[2] + 12, i[3] + 16], [u, v, u + 12, v + 16].map(|v| v as f32), [rgba_list; 4]);
            }
            functions::SLICE | functions::SLICE_XY2 => {
                self.slice_gs([i[0], i[1], i[2], i[3]]);
                self.under_titles = a.function == functions::SLICE && i[..4] == [0, 0, 0x1ff, 0x7f];
                if self.under_titles { self.slice_value = [0, HEIGHT_UNDER_TITLES, 512, 416]; }
            }
            functions::SLICE_LH | functions::SLICE_TKMN2 | functions::SLICE_TKMENU => self.slice_gs([i[0], i[1], i[0] + i[2], i[1] + i[3]]),
            functions::SLICE_SCREEN => self.slice_gs([0, 0, 511, 415]),
            functions::BOX_XY2_DIRECT => self.box_value([i[0], i[1], i[2], i[3]], [rgba_list; 4]),
            functions::BOX_LH_DIRECT => self.box_value([i[0], i[1], i[0] + i[2], i[1] + i[3]], [rgba_list; 4]),
            functions::BOX_XY2_C2 => self.box_value([i[0], i[1], i[2], i[3]], left_right(a.a[4], a.a[5])),
            _ => return self.call_text(a) || self.next_call(a) || self.call_battle(a) || self.call_sphere_grid(a),
        }
        true
    }
}

/// Game functions to hook (PAL addresses). These are the last-level functions: those that call them
/// (`TOMkpShapeXY*`, `TOMkpWindowFrame`, `TODrawMesBox`...) must NOT be hooked, otherwise
/// everything would be drawn twice. `list_value` = the game's display list, of no interest here.
pub mod functions {
    /// TOAdpEasyShapeXYWHC2(list, id, x, y, l, h, c0, c1): window frames, plates, buttons, digits.
    pub const SHAPE: u32 = 0x1fddd8;
    /// TOAdpShapePartIndexXYWHC2(list, id, x, y, l, h, c0, c1).
    pub const PIECE: u32 = 0x1fda70;
    /// TOMakePktShapeCursor(mode, x, y).
    pub const CURSOR: u32 = 0x1fe7f8;
    /// TOAdpShapeCursorId8Id9 and TOAdpShapeCursorId45Id9(list, mode, x, y).
    pub const SPHERE_GRID_CURSOR: u32 = 0x1fe2f8;
    pub const MENU_CURSOR: u32 = 0x1fe578;
    /// TOMakePktBoxXY2RGBA(x0, y0, x1, y1, r, v, b, a).
    pub const BOX_XY2: u32 = 0x1efdf8;
    /// TOMakePktBoxXYWHRGBA(x, y, l, h, r, v, b, a).
    pub const BOX_LH: u32 = 0x1eff08;
    /// TOMakePktDirectBoxXYWH(x, y, l, h, r, v, b, a).
    pub const OPAQUE_BOX: u32 = 0x1f0018;
    /// TODrawBoxXYWHC2(x, y, l, h, c0, c1).
    pub const BOX_C2: u32 = 0x1f0328;
    /// TODrawBoxXYWHC2FW(x, y, l, h, c0, c1, full width): gauges.
    pub const GAUGE: u32 = 0x1f0580;
    /// ToMakeBtlEasyEdgeFontChrName(x0, y0, x1, y1, c0, c1): one-pixel LINE, gradient from c0 to c1 (primitive 1).
    pub const LINE: u32 = 0x1f2d28;
    /// TOMkpSheetABoxXYWHC2(x, y, l, h, c0, c1).
    pub const PLATE_C2: u32 = 0x1ff398;
    /// TkMenuDrawRect and TkMn2DrawRect(x, y, l, h, c0, c1).
    pub const RECTANGLE_MENU: u32 = 0x245a80;
    pub const RECTANGLE_MENU2: u32 = 0x225718;
    /// TOAdpScrollBar(list, x, y, l, h, first line, visible lines, total).
    pub const SCROLLBAR: u32 = 0x200870;
    /// TOAdpWindowFrameSheet3E00 and 3F00(list, x0, y0, x1, y1).
    pub const FRAME_MENU: u32 = 0x1f6f88;
    pub const FRAME_BATTLE: u32 = 0x1f7378;
    /// TOAdpWindow1612Frame(list, x, y, l, h).
    pub const FRAME_1612: u32 = 0x1f8860;
    /// TOAdpBlackBarXYW(list, x, y, l).
    pub const BLACK_BAR: u32 = 0x1f9200;
    /// TOAdpBarCaps(list, x, y, l, r, v, b, a).
    pub const BAR_TIPS: u32 = 0x1f85d0;
    /// TOAddPktMenuIconRGBA(list, x, y, icon, r, v, b, a).
    pub const ICON_MENU: u32 = 0x1f9790;
    /// TOAdpBtlIconRGBA(list, icon, x, y, r, v, b, a).
    pub const ICON_BATTLE: u32 = 0x1f9b48;
    /// TOAdpIconSprite(list, x, y, number).
    pub const ICON_LEAF: u32 = 0x1f9548;
    /// TOAdpBtlDamageNumRGBA(list, digit, x, y, r, v, b, a).
    pub const DIGIT_DAMAGE: u32 = 0x1f9960;
    /// TOMakePktScissor and TODrawScissorXY2(x0, y0, x1, y1), inclusive bounds.
    pub const SLICE: u32 = 0x1f1d08;
    pub const SLICE_XY2: u32 = 0x1f1d60;
    /// TODrawScissorXYWH(x, y, l, h).
    pub const SLICE_LH: u32 = 0x1f1db8;
    /// TkMn2DrawScissorRect and TkMenuDrawScissorRect(x, y, l, h): lists of the shops, weapons, equipment.
    pub const SLICE_TKMN2: u32 = 0x225800;
    pub const SLICE_TKMENU: u32 = 0x245978;
    /// TOAdpSetEnvScreenScissor(list): whole screen.
    pub const SLICE_SCREEN: u32 = 0x1f6ec8;
    /// TODrawBoxXY2RGBA(x0, y0, x1, y1, r, v, b, a), TODrawBoxXYWHRGBA(x, y, l, h, ...), TODrawBoxXY2C2(x0, y0, x1, y1, c0, c1).
    pub const BOX_XY2_DIRECT: u32 = 0x1f0108;
    pub const BOX_LH_DIRECT: u32 = 0x1f0218;
    pub const BOX_XY2_C2: u32 = 0x1f0458;
}

/// Quads of the calls recorded during the image, in their order, added to `file`; returns the number of calls
/// not handled. The textures are provisional: go through `Textures::send_value` afterwards.
pub fn file_from_calls(calls: &[CallMenu], ram: &[u8], textures: &mut Textures, file: &mut Vec<ElementInterface>) -> usize {
    textures.new_image();
    let mut d = Drawing { ram, textures, file, slice_value: FULL_SCREEN, under_titles: false };
    // Sphere grid: the game stores the panel backgrounds (`op_packet_add_ot_model`) under their frames and texts.
    let background = |a: &&CallMenu| a.function == crate::sphere_grid_2d::GRADIENT;
    let rates = calls.iter().filter(background).filter(|a| !d.call(a)).count();
    rates + calls.iter().filter(|a| !background(a)).filter(|a| !d.call(a)).count()
}

/// Cursors of the message windows waiting for a choice (`TODrawSelectCursor`), without hook.
pub fn cursors_from_ram(ram: &[u8]) -> Vec<CallMenu> {
    (0..8).filter_map(|i| {
        let (f, c) = (u32_(ram, WINDOWS + 4 * i) as usize, u32_(ram, CHOICE + 4 * i) as usize);
        let field = |d: usize| u16_(ram, f + d) as i16;
        // Open, not hidden; active choice (`MessageInput.state`).
        if f == 0 || c == 0 || field(0) == 0 || field(2) == 1 || u8_(ram, c + 1) != 1 {
            return None;
        }
        // `MessageInputEntry`: {_, width, x, y}.
        let line_value = c + 0x38 + 8 * u8_(ram, c + 2) as usize;
        let (x, y) = ((field(0x40) + u16_(ram, line_value + 4) as i16) as i32, (field(0x42) + u16_(ram, line_value + 6) as i16) as i32 - 2);
        match field(0x1c) {
            1 => Some(CallMenu { function: functions::CURSOR, a: [0, x as u32, (y - 0x14) as u32, 0, 0, 0, 0, 0], ..Default::default() }),
            // Entering a number: pad behind the current digit.
            2 => Some(CallMenu { function: functions::BOX_C2, a: [x as u32, (y - 0x12) as u32, 8, 0x14, 0x8000_8080, 0x8000_8080, 0, 0], ..Default::default() }),
            _ => None,
        }
    }).collect()
}

#[cfg(test)]
mod trials {
    use super::*;

    fn slices(calls: &[(u32, [u32; 4])]) -> Vec<[u16; 4]> {
        let calls: Vec<CallMenu> = calls.iter().map(|&(function, [a, b, c, d])| CallMenu { function, a: [a, b, c, d, 0, 0, 0, 0], ..Default::default() }).collect();
        let mut file = Vec::new();
        assert_eq!(file_from_calls(&calls, &[], &mut Textures::default(), &mut file), 0);
        file.iter().map(|e| e.slice_value).collect()
    }

    #[test]
    fn game_slices() {
        let box_value = (functions::BOX_XY2, [0, 0, 10, 10]);
        // abmap_packet_add_gs_reg: x0 = 10, x1 = 101, y0 = 90, y1 = 187, then ALPHA register (ignored).
        let gs = (crate::sphere_grid_2d::REGISTER_GS, [10 | 101 << 16, 0x40, 90 | 187 << 16, 0]);
        let alpha = (crate::sphere_grid_2d::REGISTER_GS, [0x44, 0x42, 0, 0]);
        assert_eq!(slices(&[gs, alpha, box_value]), [[10, 90, 102, 188]]);
        // Shops: (0, y, 0x200, -1) lets nothing through, then the whole screen comes back.
        let empty_value = (functions::SLICE_TKMN2, [0, 50, 0x200, u32::MAX]);
        let full_value = (functions::SLICE_TKMN2, [0, 0, 0x1ff, 0x19f]);
        assert_eq!(slices(&[empty_value, box_value, full_value, box_value]), [[0, 50, 512, 50], FULL_SCREEN]);
    }
}
