//! Spell blurs and after-images: the module redraws the screen (or the previous image) enlarged around a point, over the 3D.
//! `effect_zoom_blur_task` (09206), `EgdBlur2_visit` (overlays/blur_children.inc.c), `EgdBlur_visit` (09086 and
//! 09317), earthquake (09229) and the Obliteration fade (09749).
//! Nothing is written in RAM: the game keeps running the function (timers, fades).
use crate::{effects::{Sprite, TEX0_SCREEN, TEX0_PREVIOUS},
    module_drawings::{loaded_addresses, f32_, matrix_, n, transform, triangle, u32_, vec4_, Call}};
use ffx_models::skin::product;

/// Signatures (`modules_points::signature`) computed on the modules of the ISO.
pub const SIGNATURE_ZOOM: u64 = 0x8acf_9423_4253_0d9f;
pub const SIGNATURE_BLUR_POINT: u64 = 0x48f2_9620_e62d_5c7c;
/// Other build of `EgdBlur2_visit` (09086): same fields.
pub const SIGNATURE_BLUR_POINT_09086: u64 = 0x9636_738a_cfbb_d6a1;
pub const SIGNATURE_FANS: u64 = 0xf09a_51dd_f081_70fa;
pub const SIGNATURE_FIXED_BLUR: u64 = 0xa820_349d_8fe6_e081;
pub const SIGNATURE_BLUR_COUNT: u64 = 0xcefb_3c7a_d36c_885a;
/// Blur node of Energy Ray (09222 `0x01B07A70`, 09675 `0x01B07360`; no decompiled source).
pub const SIGNATURE_BLUR_RADIUS: u64 = 0xa20f_4046_1e3b_7c77;
pub const SIGNATURE_SEISME: u64 = 0xda01_54ec_1a93_a05d;
pub const SIGNATURE_FADE_OBLITERATION: u64 = 0x39eb_d683_8c50_1ba3;

const LEFT: f32 = 1791.5;
const TOP: f32 = 1839.5;

/// Whole game image (512 x 416) sampled from `uv0` to `uv1` (fractions of the 512 x 512 copy).
fn screen(uv0: [f32; 2], uv1: [f32; 2], color_value: [u8; 4], tex0: u64) -> Sprite {
    let corners = |x0: f32, y0: f32, x1: f32, y1: f32| [[x0, y0], [x1, y0], [x0, y1], [x1, y1]];
    Sprite { corners: corners(LEFT, TOP, LEFT + 512.0, TOP + 416.0).map(|[x, y]| [x, y, 0.0, 1.0]),
        uv: corners(uv0[0], uv0[1], uv1[0], uv1[1]), colors: [color_value; 4], repeat: false, tex0, anime: None,
        blend_value: 0x44, emitter_value: 0, without_z: true, write_z: false, ident: 0, mist: Default::default() }
}

/// Enlargement by factor `zoom` around the point (x, y) in pixels: the corners keep the point under themselves.
fn around(x: f32, y: f32, zoom: f32) -> ([f32; 2], [f32; 2]) {
    ([(x - x * zoom) / 512.0, (y - y * zoom) / 512.0], [(x + (512.0 - x) * zoom) / 512.0, (y + (416.0 - y) * zoom) / 512.0])
}

fn s32_(ram: &[u8], a: u32) -> i32 { u32_(ram, a) as i32 }
fn u8_(ram: &[u8], a: u32) -> u8 { n::<1>(ram, a)[0] }

/// `effect_zoom_blur_task(task)`: object at task+0x14. FIX blend = byte +0xF3.
/// The aimed point (+0x114, +0x118) is recomputed by the function: we read that of the previous image, and the first
/// image of a followed point (mode 1 to 4) is not drawn.
pub fn zoom(a: &Call, ram: &[u8]) -> Vec<Sprite> {
    let o = u32_(ram, a.r[0].wrapping_add(0x14));
    if o == 0 || s32_(ram, o + 0x110) > 0 { return Vec::new(); }
    let (duration, rest) = (s32_(ram, o + 0x104), s32_(ram, o + 0x108));
    let mode = i16::from_le_bytes(n(ram, o + 0x124));
    let alpha = u8_(ram, o + 0xf3);
    if duration == 0 || alpha == 0 || (rest == duration && (1..=4).contains(&mode)) { return Vec::new(); }
    // `bezier_eval_quad(a, b, c, t)`
    let t = (duration - rest) as f32 / duration as f32;
    let s = f32_(ram, o + 0xf8) * (1.0 - t) * (1.0 - t) + 2.0 * f32_(ram, o + 0xfc) * (1.0 - t) * t
        + f32_(ram, o + 0x100) * t * t;
    let (x, y) = (s32_(ram, o + 0x114) as f32, s32_(ram, o + 0x118) as f32);
    let uv0 = [x / 256.0 * s, y / 208.0 * s * 0.8125];
    let uv1 = [1.0 - (512.0 - x) / 256.0 * s, (1.0 - (416.0 - y) / 208.0 * s) * 0.8125];
    let [r, v, b] = [u8_(ram, o + 0xf0), u8_(ram, o + 0xf1), u8_(ram, o + 0xf2)];
    vec![screen(uv0, uv1, [r, v, b, alpha], TEX0_SCREEN)]
}

/// The game reads `disp[(buffer_value + offset) & 1].dispfb`: even offset = DISPLAYED image (that of the previous turn),
/// odd = the buffer it is drawing into.
fn buffer_value(offset: u32) -> u64 { if offset & 1 == 0 { TEX0_PREVIOUS } else { TEX0_SCREEN } }

/// Previous image laid back as it is, blended by `alpha`.
fn afterglow(alpha: u8) -> Vec<Sprite> {
    if alpha == 0 { return Vec::new(); }
    vec![screen([0.0, 0.0], [1.0, 0.8125], [128, 128, 128, alpha], TEX0_PREVIOUS)]
}

/// `earthquake_draw_screen_blur(alpha)` (09229).
pub fn seisme(a: &Call, _: &[u8]) -> Vec<Sprite> { afterglow(a.r[0] as u8) }

/// `obliteration_fb_fade_quad_step(image, start_data, rise, end_value, descent, alpha)` (09749): trapezoid envelope.
pub fn fade_obliteration(a: &Call, _: &[u8]) -> Vec<Sprite> {
    let [image, start_data, rise, end_value, descent, alpha] = std::array::from_fn(|i| a.r[i] as i32);
    let (t, end_value) = (image.wrapping_sub(start_data), end_value.wrapping_sub(start_data));
    let k = if t <= 0 || t >= end_value.saturating_add(descent) { 0.0 }
        else if t <= rise { t as f32 / rise as f32 }
        else if t > end_value { 1.0 - (t - end_value) as f32 / descent as f32 }
        else { 1.0 };
    afterglow((alpha as f32 * k).clamp(0.0, 255.0) as u8)
}

/// `EgdBlur_visit` of 09317: same fixed blur, forced rise, hold, then descent by three counters.
pub fn blur_count(a: &Call, ram: &[u8]) -> Vec<Sprite> {
    let visitor = a.r[0];
    let node_value = u32_(ram, visitor);
    if node_value == 0 || u8_(ram, node_value + 0x1a) == u8_(ram, visitor + 5) || u8_(ram, node_value + 0x2b) & 1 == 0 { return Vec::new(); }
    let counter = |d: u32| i16::from_le_bytes(n(ram, node_value + d)) as f32;
    let (held_value, rise, descent) = (counter(0x24), counter(0x26), counter(0x28));
    let (rise_duration, descent_duration) = (f32_(ram, node_value + 0x1c), f32_(ram, node_value + 0x20));
    let weight = if rise != 0.0 { (rise_duration - rise) / rise_duration }
        else if held_value != 0.0 { 1.0 }
        else if descent != 0.0 { 1.0 - (descent_duration - descent) / descent_duration }
        else { return Vec::new() };
    let alpha = u8_(ram, node_value + 0x2a) as f32 * weight;
    if !(alpha > 0.0) { return Vec::new(); }
    let (uv0, uv1) = around(255.5, 111.5, f32_(ram, node_value + 0x2c));
    vec![screen(uv0, uv1, [128, 128, 128, alpha.min(255.0) as u8], buffer_value(0))]
}

/// `EgdBlur2_visit(visitor)`: blur centred on a position node, colour and strength fading.
pub fn blur_point(a: &Call, ram: &[u8]) -> Vec<Sprite> {
    let visitor = a.r[0];
    let node_value = u32_(ram, visitor);
    // Already visited for this image: nothing.
    if node_value == 0 || u8_(ram, node_value + 0x1a) == u8_(ram, visitor + 5) { return Vec::new(); }
    let color_value = vec4_(ram, node_value + 0x20);
    if u32_(ram, node_value + 0x6c) & 1 == 0 || !(color_value[3] > 0.0) { return Vec::new(); }
    let (position, frame_of_reference) = (u32_(ram, node_value + 0x70), u32_(ram, node_value + 0x74));
    let Some(camera) = loaded_addresses(ram, a.address_value, 90).into_iter()
        .find(|c| !c.1 && (0x01b0_0000..0x01c0_0000).contains(&c.2)).map(|c| c.2) else { return Vec::new() };
    if position == 0 || frame_of_reference == 0 { return Vec::new(); }
    let m = product(&matrix_(ram, frame_of_reference + 0xa0), &matrix_(ram, camera));
    let p = transform(&m, vec4_(ram, position + 0x20));
    if p[3] == 0.0 { return Vec::new(); }
    let (x, y) = (p[0] / p[3] - LEFT, p[1] / p[3] - TOP);
    let (uv0, uv1) = around(x, y, f32_(ram, node_value + 0x60));
    vec![screen(uv0, uv1, color_value.map(|c| c.clamp(0.0, 255.0) as u8), buffer_value(u8_(ram, node_value + 0x78) as u32))]
}

/// `EgdBlur_visit(visitor)`: blur centred on the fixed point (255.5 ; 111.5), strength = byte +0x1C.
pub fn fixed_blur(a: &Call, ram: &[u8]) -> Vec<Sprite> {
    let node_value = u32_(ram, a.r[0]);
    let alpha = if node_value == 0 { 0 } else { u8_(ram, node_value + 0x1c) };
    if alpha == 0 { return Vec::new(); }
    let (uv0, uv1) = around(255.5, 111.5, f32_(ram, node_value + 0x20));
    vec![screen(uv0, uv1, [128, 128, 128, alpha], buffer_value(u32_(ram, node_value + 0x24)))]
}

/// Visit of the Energy Ray blur node: like `fixed_blur` (strength = byte +0x1C, factor +0x20, fixed centre), but
/// always on the displayed image (`disp[buffer_value].dispfb`, without offset). It visits its children then draws, even if
/// the node already carries the image's mark. NOT skippable.
pub fn blur_radius(a: &Call, ram: &[u8]) -> Vec<Sprite> {
    let node_value = u32_(ram, a.r[0]);
    let alpha = if node_value == 0 { 0 } else { u8_(ram, node_value + 0x1c) };
    if alpha == 0 { return Vec::new(); }
    let (uv0, uv1) = around(255.5, 111.5, f32_(ram, node_value + 0x20));
    vec![screen(uv0, uv1, [128, 128, 128, alpha], buffer_value(0))]
}

/// Direction of the nine vertices of the edge (the last one closes the fan).
const EDGE: [[f32; 2]; 9] = [[0.0, 1.0], [1.0, 1.0], [1.0, 0.0], [1.0, -1.0], [0.0, -1.0], [-1.0, -1.0], [-1.0, 0.0], [-1.0, 1.0], [0.0, 1.0]];

/// `EgoDttTail_visit(visitor)` (overlays/draw_point_fan.inc.c): on each point, an elliptical fan that lays back
/// the previous image shifted in height, half opaque at the centre and zero at the edge.
pub fn fans(a: &Call, ram: &[u8]) -> Vec<Sprite> {
    let visitor = a.r[0];
    let node_value = u32_(ram, visitor);
    if node_value == 0 || u8_(ram, node_value + 0x1a) == u8_(ram, visitor + 5) { return Vec::new(); }
    // Module globals: view-to-screen matrix (loaded first), camera (the other), offset (`lwc1`).
    let mut matrices = loaded_addresses(ram, a.address_value, 160).into_iter()
        .filter(|c| !c.1 && (0x01b0_0000..0x01c0_0000).contains(&c.2)).map(|c| c.2);
    let Some(screen_) = matrices.next() else { return Vec::new() };
    let Some(camera) = matrices.find(|&m| m != screen_) else { return Vec::new() };
    let (screen_, camera) = (matrix_(ram, screen_), matrix_(ram, camera));
    let offset = float_charge(ram, a.address_value, 160).map_or(0.0, |d| f32_(ram, d));
    let lists = u32_(ram, node_value + 0x1c);
    if lists == 0 { return Vec::new(); }
    let radius_value = u16::from_le_bytes(n(ram, node_value + 0x20)) as f32;
    let [sx, sy] = [screen_[0][0], screen_[1][1]];
    let mut output = Vec::new();
    for group in 0..2 {
        let points = u32_(ram, lists + 0x24 + 4 * group);
        let count_item = u16::from_le_bytes(n(ram, lists + 0x2c + 2 * group)) as u32;
        if points == 0 || count_item > 512 { continue; }
        for i in 0..count_item {
            let view_value = transform(&camera, vec4_(ram, points + 16 * i));
            let h = transform(&screen_, view_value);
            let w = h[3];
            if !(w >= 1.0) { continue; }
            let (x, y) = (h[0] / w, h[1] / w);
            let (rx, ry) = (radius_value * sx / w, radius_value * sy / w);
            let (left_value, top_value) = (x - rx, y - ry);
            if left_value < 0.0 || top_value < 0.0 || 4096.0 - 2.0 * rx < left_value || 4096.0 - 2.0 * ry < top_value { continue; }
            let slide = sy * offset / w;
            let corner = |dx: f32, dy: f32| {
                // The oblique rays are brought back onto the ellipse.
                let k = if dx != 0.0 && dy != 0.0 { std::f32::consts::FRAC_1_SQRT_2 } else { 1.0 };
                let (px, py) = (x + dx * rx * k, y + dy * ry * k);
                ([px * w, py * w, h[2], w], [(px - LEFT) / 512.0, (py - TOP - slide) / 512.0])
            };
            for f in EDGE.windows(2) {
                let (c, p, q) = (corner(0.0, 0.0), corner(f[0][0], f[0][1]), corner(f[1][0], f[1][1]));
                let mut s = triangle([c.0, p.0, q.0], [c.1, p.1, q.1], [[160, 126, 126, 128], [160, 126, 126, 0], [160, 126, 126, 0]], TEX0_PREVIOUS, 0x44, false);
                s.write_z = false;
                output.push(s);
            }
        }
    }
    output
}

/// Address of the module's first float constant loaded by `lui` + `lwc1`.
fn float_charge(ram: &[u8], function: u32, words_value: u32) -> Option<u32> {
    let mut tops = [None::<u32>; 32];
    for i in 0..words_value {
        let w = u32_(ram, function + 4 * i);
        let (rs, rt) = ((w >> 21 & 31) as usize, (w >> 16 & 31) as usize);
        if w >> 26 == 0x0f { tops[rt] = Some(w << 16); }
        if w >> 26 == 0x31 {
            if let Some(h) = tops[rs] {
                let a = h.wrapping_add(w as i16 as i32 as u32);
                if (0x01b0_0000..0x01c0_0000).contains(&a) { return Some(a); }
            }
        }
    }
    None
}

#[cfg(test)]
mod trials {
    use super::*;

    fn write_value(ram: &mut [u8], a: u32, v: u32) { let o = a as usize; ram[o..o + 4].copy_from_slice(&v.to_le_bytes()); }
    fn float(ram: &mut [u8], a: u32, v: f32) { write_value(ram, a, v.to_bits()); }

    #[test]
    fn zoom_suit_curve_and_point() {
        let mut ram = vec![0u8; 0x2000];
        let (task, o) = (0x100, 0x400);
        write_value(&mut ram, task + 0x14, o);
        write_value(&mut ram, o + 0x104, 10);
        write_value(&mut ram, o + 0x108, 5);
        ram[(o + 0xf0) as usize..(o + 0xf4) as usize].copy_from_slice(&[10, 20, 30, 64]);
        for (d, v) in [(0xf8, 0.0), (0xfc, 0.1), (0x100, 0.0)] { float(&mut ram, o + d, v); }
        write_value(&mut ram, o + 0x114, 256);
        write_value(&mut ram, o + 0x118, 208);
        let a = Call { r: [task, 0, 0, 0, 0, 0, 0, 0], ..Default::default() };
        let s = zoom(&a, &ram);
        assert_eq!(s.len(), 1);
        assert_eq!((s[0].tex0, s[0].blend_value, s[0].colors[0]), (TEX0_SCREEN, 0x44, [10, 20, 30, 64]));
        // t = 0.5: factor 0.05, centre of the screen.
        assert!((s[0].uv[0][0] - 0.05).abs() < 1e-6 && (s[0].uv[3][0] - 0.95).abs() < 1e-6);
        assert!((s[0].uv[0][1] - 0.040625).abs() < 1e-6 && (s[0].uv[3][1] - 0.771875).abs() < 1e-6);
        // Wait before departure: nothing.
        write_value(&mut ram, o + 0x110, 2);
        assert!(zoom(&a, &ram).is_empty());
    }

    #[test]
    fn blur_point_project_and_respect_mark() {
        let mut ram = vec![0u8; 0x0200_0000];
        let (code, visitor, node_value, position, frame_of_reference, camera) = (0x1b0_0000u32, 0x100, 0x200, 0x300, 0x400, 0x01b0_0f00u32);
        // lui v0, 0x1b0 ; addiu a1, v0, 0x0f00
        write_value(&mut ram, code, 0x3c02_01b0);
        write_value(&mut ram, code + 4, 0x2445_0f00);
        write_value(&mut ram, visitor, node_value);
        ram[visitor as usize + 5] = 1;
        for (i, v) in [128.0, 128.0, 128.0, 64.0].into_iter().enumerate() { float(&mut ram, node_value + 0x20 + 4 * i as u32, v); }
        float(&mut ram, node_value + 0x60, 0.5);
        write_value(&mut ram, node_value + 0x6c, 1);
        write_value(&mut ram, node_value + 0x70, position);
        write_value(&mut ram, node_value + 0x74, frame_of_reference);
        for i in 0..4 { float(&mut ram, frame_of_reference + 0xa0 + 20 * i, 1.0); float(&mut ram, camera + 20 * i, 1.0); }
        for (i, v) in [2048.0, 2048.0, 0.0, 1.0].into_iter().enumerate() { float(&mut ram, position + 0x20 + 4 * i as u32, v); }
        let a = Call { address_value: code, r: [visitor, 0, 0, 0, 0, 0, 0, 0], ..Default::default() };
        let s = blur_point(&a, &ram);
        assert_eq!((s.len(), s[0].colors[0], s[0].tex0), (1, [128, 128, 128, 64], TEX0_PREVIOUS));
        // Point (256.5 ; 208.5), factor 0.5: it stays in place, the edges come closer to it.
        assert!((s[0].uv[0][0] - 128.25 / 512.0).abs() < 1e-6 && (s[0].uv[3][0] - 384.25 / 512.0).abs() < 1e-6);
        ram[node_value as usize + 0x78] = 1;
        assert_eq!(blur_point(&a, &ram)[0].tex0, TEX0_SCREEN);
        ram[node_value as usize + 0x1a] = 1;
        assert!(blur_point(&a, &ram).is_empty());
    }

    #[test]
    fn fixed_blur_suit_sound_node() {
        let mut ram = vec![0u8; 0x1000];
        write_value(&mut ram, 0x100, 0x200);
        float(&mut ram, 0x220, 1.0);
        let a = Call { r: [0x100, 0, 0, 0, 0, 0, 0, 0], ..Default::default() };
        assert!(fixed_blur(&a, &ram).is_empty());
        ram[0x21c] = 40;
        let s = fixed_blur(&a, &ram);
        assert_eq!((s[0].colors[0], s[0].uv[0], s[0].uv[3]), ([128, 128, 128, 40], [0.0, 0.0], [1.0, 0.8125]));
    }

    #[test]
    fn blur_radius_read_image_shown() {
        let mut ram = vec![0u8; 0x1000];
        write_value(&mut ram, 0x100, 0x200);
        float(&mut ram, 0x220, 0.5);
        // This field chooses the buffer for `fixed_blur`, not here.
        write_value(&mut ram, 0x224, 1);
        let a = Call { r: [0x100, 0, 0, 0, 0, 0, 0, 0], ..Default::default() };
        assert!(blur_radius(&a, &ram).is_empty());
        ram[0x21c] = 90;
        let s = blur_radius(&a, &ram);
        assert_eq!((s.len(), s[0].tex0, s[0].colors[0], s[0].blend_value), (1, TEX0_PREVIOUS, [128, 128, 128, 90], 0x44));
        assert_eq!((s[0].uv[0], s[0].uv[3]), ([127.75 / 512.0, 55.75 / 512.0], [383.75 / 512.0, 263.75 / 512.0]));
    }

    #[test]
    fn afterglows_in_trapezoid() {
        let a = |r: [u32; 8]| Call { r, ..Default::default() };
        assert_eq!(seisme(&a([0x60, 0, 0, 0, 0, 0, 0, 0]), &[])[0].colors[0], [128, 128, 128, 0x60]);
        // start 10, rise 4, end 20, fall 5, alpha 100
        let f = |image| fade_obliteration(&a([image, 10, 4, 20, 5, 100, 0, 0]), &[]).first().map_or(0, |s| s.colors[0][3]);
        assert_eq!([f(10), f(12), f(16), f(22), f(25)], [0, 50, 100, 60, 0]);
    }

    #[test]
    fn blur_count_suit_its_counters() {
        let mut ram = vec![0u8; 0x1000];
        write_value(&mut ram, 0x100, 0x200);
        ram[0x105] = 1;
        float(&mut ram, 0x21c, 10.0);
        float(&mut ram, 0x22c, 1.0);
        ram[0x226] = 4;
        ram[0x22a] = 100;
        ram[0x22b] = 1;
        let a = Call { r: [0x100, 0, 0, 0, 0, 0, 0, 0], ..Default::default() };
        assert_eq!(blur_count(&a, &ram)[0].colors[0][3], 60);
        ram[0x226] = 0;
        assert!(blur_count(&a, &ram).is_empty());
    }

    #[test]
    fn eight_fan_faces_per_point() {
        let mut ram = vec![0u8; 0x0200_0000];
        let (code, screen_, camera, offset) = (0x1b0_0000u32, 0x01b0_1000u32, 0x01b0_1040u32, 0x01b0_1080u32);
        // lui v0, 0x1b0 ; addiu a1, v0, 0x1000 ; addiu a2, v0, 0x1040 (lui again) ; lwc1 f0, 0x1080(v0)
        for (i, m) in [0x3c02_01b0u32, 0x2445_1000, 0x3c02_01b0, 0x2446_1040, 0x3c02_01b0, 0xc440_1080].into_iter().enumerate() { write_value(&mut ram, code + 4 * i as u32, m); }
        for i in 0..4 { float(&mut ram, screen_ + 20 * i, 1.0); float(&mut ram, camera + 20 * i, 1.0); }
        float(&mut ram, offset, 10.0);
        write_value(&mut ram, 0x100, 0x200);
        ram[0x105] = 1;
        write_value(&mut ram, 0x21c, 0x300);
        ram[0x220] = 16;
        write_value(&mut ram, 0x324, 0x400);
        ram[0x32c] = 1;
        for (i, v) in [2000.0, 2000.0, 5.0, 1.0].into_iter().enumerate() { float(&mut ram, 0x400 + 4 * i as u32, v); }
        let a = Call { address_value: code, r: [0x100, 0, 0, 0, 0, 0, 0, 0], ..Default::default() };
        let s = fans(&a, &ram);
        assert_eq!(s.len(), 8);
        assert_eq!((s[0].corners[0], s[0].corners[1], s[0].colors[0][3], s[0].colors[1][3]), ([2000.0, 2000.0, 5.0, 1.0], [2000.0, 2016.0, 5.0, 1.0], 128, 0));
        // The offset (10) raises the sample.
        assert!((s[0].uv[0][1] - (2000.0 - 1839.5 - 10.0) / 512.0).abs() < 1e-6);
        ram[0x21a] = 1;
        assert!(fans(&a, &ram).is_empty());
    }
}
