//! Sphere grid panels: gradient backgrounds, frames and scroll bars
//! (ref/ffxdecomp/src/game/abm/abmap_256098.c). The images come from the OEF2 that the game keeps in memory.
use crate::effects::{packet_sprites, Ram, Sprite, M4};
use crate::interface::u32_;
use crate::menus::{rgba, CallMenu, Key, Drawing, Source};

/// abmap_draw_shape(animation, x, y): x and y (floats) noted in a1 and a2.
pub const SHAPE: u32 = 0x256a90;
/// abmap_draw_rect_outline(x0, y0, x1, y1, colour).
pub const OUTLINE: u32 = 0x2567f0;
/// abmap_draw_filled_rect(x0, y0, x1, y1, colour).
pub const FULL: u32 = 0x2568c8;
/// abmap_draw_gradient_rect(x0, y0, x1, y1, four colours).
pub const GRADIENT: u32 = 0x256970;

/// abmap_packet_add_gs_reg(64-bit value, register): only SCISSOR_1 (0x40) is followed, for the lists that
/// scroll (AbmapPadDrawList) and the faces that slide (AbmapDrawChrFace). a0 = bits 0..31 of the value,
/// a1 = register, a2 = bits 32..63.
pub const REGISTER_GS: u32 = 0x257048;

/// `g_AbmapOef`, and `textAlpha` of the sphere grid's work area.
const OEF: usize = 0x6a_38f8;
const ALPHA: usize = 0x1e6_d0a0 + 0x11569;

/// OEF2 image whose palette is `cbp`: {texels, palette, width, height, starting u, v}.
pub(crate) struct ImageOef { pub texels: usize, pub palette: usize, pub width_value: usize, pub height_value: usize, x: f32, y: f32 }

pub(crate) fn image_oef(ram: &[u8], cbp: u16) -> Option<ImageOef> {
    let r = Ram(ram);
    let o = u32_(ram, OEF) & 0x1ff_ffff;
    if o == 0 { return None; }
    let (reloc, images, palettes) = (o + r.u32(o + 60), o + r.u32(o + 8), o + r.u32(o + 12));
    (0..(r.u16(o + 68) as u32).min(256)).find_map(|i| {
        if r.u16(palettes + 16 * i) != cbp { return None; }
        let (t, p) = (r.u32(reloc + r.u32(reloc + 8) + 4 * i), r.u32(reloc + r.u32(reloc + 12) + 4 * i));
        let e = images + 32 * i;
        (t != 0 && p != 0).then(|| ImageOef { texels: (reloc + t) as usize, palette: (reloc + p) as usize,
            width_value: r.u16(e + 12) as usize, height_value: r.u16(e + 14) as usize, x: 16.0 * r.u8(e + 8) as f32, y: 16.0 * r.u8(e + 9) as f32 })
    })
}

impl Drawing<'_> {
    pub(crate) fn call_sphere_grid(&mut self, a: &CallMenu) -> bool {
        let i = a.a.map(|v| v as i32);
        match a.function {
            GRADIENT => self.box_value([i[0], i[1], i[2], i[3]], [rgba(a.a[4]), rgba(a.a[5]), rgba(a.a[6]), rgba(a.a[7])]),
            FULL => self.box_value([i[0], i[1], i[2], i[3]], [rgba(a.a[4]); 4]),
            OUTLINE => {
                let c = [rgba(a.a[4]); 4];
                let (x0, y0, x1, y1) = (i[0], i[1], i[2], i[3]);
                for r in [[x0, y0, x1 + 1, y0 + 1], [x0, y1, x1 + 1, y1 + 1], [x0, y0 + 1, x0 + 1, y1], [x1, y0 + 1, x1 + 1, y1]] { self.box_value(r, c); }
            }
            REGISTER_GS => {
                if a.a[1] == 0x40 {
                    let field = |word_value: u32, bit: u32| (word_value >> bit & 0x7ff) as i32;
                    self.slice_gs([field(a.a[0], 0), field(a.a[2], 0), field(a.a[0], 16), field(a.a[2], 16)]);
                }
            }
            SHAPE => self.shape_sphere_grid(a.a[0], f32::from_bits(a.a[1]), f32::from_bits(a.a[2])),
            _ => return false,
        }
        true
    }

    fn shape_sphere_grid(&mut self, animation: u32, x: f32, y: f32) {
        let r = Ram(self.ram);
        let place: M4 = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0; 4], [x, y, 0.0, 1.0]];
        let alpha = r.u8(ALPHA as u32) as u32;
        let mut faces: Vec<Sprite> = Vec::new();
        packet_sprites(&r, &place, animation.wrapping_add(r.s16(animation + 0x10) as u32), [128, 128, 128, alpha], 0, &mut faces);
        for f in &faces {
            let cbp = (f.tex0 >> 37) as u16 & 0x3fff;
            let Some(t) = image_oef(self.ram, cbp) else { continue };
            let window = [26, 30].map(|b| (1u32 << ((f.tex0 >> b) & 15)) as f32);
            let uv = |k: usize| [f.uv[k][0] * window[0] - t.x, f.uv[k][1] * window[1] - t.y];
            let (u, v) = (uv(0), uv(3));
            self.quad(Key { source: Source::SphereGrid, cbp, csa: 0 }, std::array::from_fn(|k| [f.corners[k][0], f.corners[k][1]]), [u[0], u[1], v[0], v[1]], f.colors);
        }
    }
}
