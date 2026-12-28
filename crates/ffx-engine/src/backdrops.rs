//! 2D backgrounds of the maps (title and choice screens, painted scenery): `RcbgLayer` layers read from RAM.
//!
//! Role: draws the visible layers of the scene, from back to front, as interface quads.
//! Origin: ref/ffxdecomp/src/game/rc/bg/rcbgScene.c (rcbgSceneDrawLayerSorted) and rcbgDebug.c
//! (rcbgLayerDraw, rcbgLayerPackQuad). The pixels (8-bit indices) and palettes come from the map file
//! of the ISO, which the game keeps as they are in RAM: each image is sent only once.
use crate::map::Image;
use crate::interface::{u16_, u32_, u8_, ElementInterface, Interface, BlendInterface, GS_OFFSET, SCREEN_LOGICAL};
use crate::Engine;
use ffx_assets::{texture::{decode_rgba, palette_from_bytes}, vram::PSM_T8};
use std::collections::HashMap;

/// `g_pMainWork` (RcbgMainWork): +0 core `RcbgPre`, +4 minimap.
pub(crate) const WORK_PRINCIPAL: usize = 0x3136d0;
const LAYER_SIZE: usize = 0xc0;
const LAYERS_MAX: usize = 256;
/// `g_ScreenMatrix`.
const SCREEN_MATRIX: usize = 0x314260;
/// Layer flag bit: depth tested but not written (ZBUF mask).
const WITHOUT_DEPTH: u32 = 0x20;
/// The game describes its backgrounds on 448 lines: 16 are off screen at the top.
const HIDDEN_LINES: f32 = 16.0;
/// Header placed by the game in front of each image and palette.
const HEADER_IMAGE: usize = 16;

pub(crate) fn f32_(r: &[u8], a: usize) -> f32 { f32::from_bits(u32_(r, a)) }
pub(crate) fn i32_(r: &[u8], a: usize) -> i32 { u32_(r, a) as i32 }

/// `RCBG_SCENE()`; 0 if no map is loaded.
pub(crate) fn scene(ram: &[u8]) -> usize {
    match u32_(ram, WORK_PRINCIPAL) as usize {
        0 => 0,
        work_value => match u32_(ram, work_value) as usize { 0 => 0, core => u32_(ram, core + 8) as usize },
    }
}

/// Image of a layer: addresses in RAM and fingerprint (an animated palette changes the fingerprint).
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct BackgroundKey { pixels: usize, palette: usize, fingerprint: u64 }

/// Visible layer.
#[derive(Clone, Debug)]
pub struct Layer {
    pub key_value: BackgroundKey,
    /// Stored size of the image (the drawn part may be smaller).
    pub size_value: [usize; 2],
    pub element: ElementInterface,
    /// Distance: the layers are rendered from the farthest to the nearest.
    pub distance: f32,
    /// True: drawn after the 3D objects; false: behind them.
    pub after_3d: bool,
    /// No opaque colour: the scene shows through everywhere.
    pub translucent: bool,
}

impl Layer {
    /// Veil placed in front of the 3D over the whole screen (memories): it stretches, the scene stays whole in wide image.
    pub fn veil(&self) -> bool {
        let x = self.element.corners.map(|c| c[0]);
        let y = self.element.corners.map(|c| c[1]);
        self.after_3d && self.translucent && x.iter().any(|&x| x <= 1.0) && x.iter().any(|&x| x >= SCREEN_LOGICAL[0] - 1.0) && y.iter().any(|&y| y <= 1.0) && y.iter().any(|&y| y >= SCREEN_LOGICAL[1] - 1.0)
    }
}

/// No opaque pixel, on a sample (the palette contains colours that are not used).
fn translucent(pixels: &[u8], palette: &[u8]) -> bool {
    // Arrangement of the 256-colour palettes: bits 3 and 4 swapped.
    let alpha = |i: u8| palette.get(4 * ((i & !0x18) | (i & 8) << 1 | (i & 16) >> 1) as usize + 3).copied().unwrap_or(0xff);
    !pixels.is_empty() && pixels.iter().step_by(211).all(|&i| alpha(i) < 0x70)
}

/// Current entry of an `RcbgTrx`: (data address, width, height).
fn image_current(ram: &[u8], trx: usize, cell_value: Option<usize>) -> Option<(usize, usize, usize)> {
    if trx == 0 {
        return None;
    }
    let (count_data, step, base) = (i32_(ram, trx + 0x30), u32_(ram, trx + 0x34) as usize, u32_(ram, trx + 0x38) as usize);
    let (requested, last_value) = (i32_(ram, trx + 0x3c), count_data - 1);
    // Image requested by the game, otherwise that of the animation, otherwise the last one (working palette).
    let n = if requested >= 0 { requested } else { cell_value.map_or(last_value, |c| c as i32) }.clamp(0, last_value.max(0)) as usize;
    let (l, h) = (u32_(ram, trx + 0x28) as usize, u32_(ram, trx + 0x2c) as usize);
    (base != 0 && l * h != 0).then_some((base + step * n + HEADER_IMAGE, l, h))
}

/// `Yn_DepthToScreen`: distance of a layer -> depth-buffer value (0..1, 1 = near).
fn depth_value(ram: &[u8], scene: usize, distance: f32) -> f32 {
    let m = |line_value: usize, k: usize| f32_(ram, SCREEN_MATRIX + 16 * line_value + 4 * k);
    let z = distance * f32_(ram, scene + 0xfc);
    let p = (m(2, 2) * z + m(3, 2)) / (m(2, 3) * z + m(3, 3)) / 16_777_216.0;
    if p.is_finite() { p.clamp(0.0, 1.0) } else { 0.0 }
}

fn fingerprint(bytes_value: &[u8]) -> u64 {
    bytes_value.iter().fold(0xcbf2_9ce4_8422_2325, |e, &o| (e ^ o as u64).wrapping_mul(0x100_0000_01b3))
}

/// Layers to draw (the element atlas is to be filled, see `Backgrounds2::add_value`), and number of layers
/// whose blending is not handled.
pub fn layers_from_ram(ram: &[u8]) -> (Vec<Layer>, usize) {
    let (mut layers, mut ignored) = (Vec::new(), 0);
    let s = scene(ram);
    if s == 0 || u32_(ram, s) & 1 == 0 {
        return (layers, 0);
    }
    let layer0 = u32_(ram, s + 8) as usize;
    for i in 0..(u32_(ram, s + 4) as usize).min(LAYERS_MAX) {
        let c = layer0 + LAYER_SIZE * i;
        let flags_value = u32_(ram, c);
        if flags_value & 3 != 0 {
            continue; // hidden
        }
        let integer = |d: usize| i32_(ram, c + d) as f32;
        let real = |d: usize| f32_(ram, c + d);
        // Current animation image: {cell, duration, dx, dy}.
        let images = u32_(ram, c + 0x9c) as usize;
        let current_value = images + 4 * u16_(ram, c + 0x96) as usize;
        let animated = images != 0 && u32_(ram, c + 0x98) >= 1;
        let cell_value = animated.then(|| u8_(ram, current_value) as usize);
        let offset = if animated { [u8_(ram, current_value + 2) as i8 as f32, u8_(ram, current_value + 3) as i8 as f32] } else { [0.0; 2] };
        let (Some((pixels, l, h)), Some((palette, _, _))) = (image_current(ram, u32_(ram, c + 0xa0) as usize, cell_value), image_current(ram, u32_(ram, c + 0xbc) as usize, None)) else { continue };
        // Position, with the scene's scroll weighted by the layer's depth.
        let mut p = [integer(0x0c) - i32_(ram, s + 0x5c) as f32 * integer(0x2c) / 256.0 + offset[0], integer(0x10) - i32_(ram, s + 0x60) as f32 * integer(0x30) / 256.0 + offset[1]];
        let mut t = [integer(4), integer(8)];
        let (mut uv, mut region) = ([integer(0x24), integer(0x28)], t);
        if i32_(ram, s + 0x100) == 0 {
            p[1] *= 2.0;
            t[1] *= 2.0;
        }
        p[0] += f32_(ram, s + 0xc0);
        p[1] += f32_(ram, s + 0xc4) + i32_(ram, s + 0x64) as f32 - HIDDEN_LINES;
        for a in 0..2 {
            let zoom = real(0x44 + 4 * a);
            if zoom != 1.0 && zoom != 0.0 {
                region[a] /= zoom;
                uv[a] = real(0x4c + 4 * a) - region[a] * 0.5;
            }
        }
        // Rotation of the scene around the centre of the screen.
        let (sinus, cosinus) = f32_(ram, s + 0xb4).sin_cos();
        let (ex, ey) = (f32_(ram, s + 0xb8), f32_(ram, s + 0xbc));
        let report_value = if sinus != 0.0 && ex * ey != 0.0 { ex / ey } else { 1.0 };
        let corner = |x: f32, y: f32| {
            let (x, y) = (x - SCREEN_LOGICAL[0] / 2.0, y - SCREEN_LOGICAL[1] / 2.0);
            // The game moves its vertices back by half a pixel: this cancels GS_OFFSET.
            [x * cosinus - y * sinus * report_value + SCREEN_LOGICAL[0] / 2.0 - 0.5 + GS_OFFSET, y * cosinus + x * sinus / report_value + SCREEN_LOGICAL[1] / 2.0 - 0.5 + GS_OFFSET]
        };
        let (dl, dh) = (l as f32, h as f32);
        let color_value = std::array::from_fn(|k| u8_(ram, c + 0x40 + k));
        let mut element = ElementInterface::image(0, [0.0; 4], [uv[0] / dl, uv[1] / dh, (uv[0] + region[0]) / dl, (uv[1] + region[1]) / dh], [color_value; 4]);
        element.corners = [corner(p[0], p[1]), corner(p[0] + t[0], p[1]), corner(p[0], p[1] + t[1]), corner(p[0] + t[0], p[1] + t[1])];
        element.depth_value = (depth_value(ram, s, real(0x14)), flags_value & WITHOUT_DEPTH == 0);
        element.blend_value = match u8_(ram, c + 0x38) {
            0x44 => BlendInterface::Alpha,
            0x48 => BlendInterface::Additive,
            0x42 => BlendInterface::Subtractive,
            _ => { ignored += 1; continue; }
        };
        let p_bytes = ram.get(palette..palette + 1024).unwrap_or(&[]);
        // A few lines are enough to see a map change at the same address.
        let pixels_bytes = ram.get(pixels..pixels + l * h).unwrap_or(&[]);
        let sample = fingerprint(&pixels_bytes[..pixels_bytes.len().min(64)]) ^ fingerprint(&pixels_bytes[pixels_bytes.len() / 2..][..(pixels_bytes.len() / 2).min(512)]);
        layers.push(Layer { key_value: BackgroundKey { pixels, palette, fingerprint: fingerprint(p_bytes) ^ sample.rotate_left(1) }, size_value: [l, h], element,
            distance: real(0x14), after_3d: flags_value & 0x40 != 0, translucent: translucent(pixels_bytes, p_bytes) });
    }
    // Stable sort: at equal distance, the file order (as the game does).
    layers.sort_by(|a, b| b.distance.total_cmp(&a.distance));
    (layers, ignored)
}

/// RGBA image of a layer.
pub fn decode_layer(ram: &[u8], c: &Layer) -> Option<Image> {
    let [l, h] = c.size_value;
    let palette = palette_from_bytes(ram.get(c.key_value.palette..c.key_value.palette + 1024)?, true);
    let rgba = decode_rgba(ram.get(c.key_value.pixels..c.key_value.pixels + l * h)?, PSM_T8, l, h, Some(&palette))?;
    Some(Image { width_value: l as u32, height_value: h as u32, rgba, key_value: Default::default(), name_value: None })
}

/// Name of a layer's image in the pack, and area (x, y, width, height) of the layer it covers.
pub fn layer_name(ram: &[u8], c: &Layer, pack: &ffx_packs::Pack) -> Option<(ffx_packs::Name, [usize; 4])> {
    let [l, h] = c.size_value;
    let palette = palette_from_bytes(ram.get(c.key_value.palette..c.key_value.palette + 1024)?, true);
    let t = ffx_packs::Texture { psm: PSM_T8, width_value: l, height_value: h, indices: ram.get(c.key_value.pixels..c.key_value.pixels + l * h)?, palette: &palette };
    // Drawn part of the layer, then the usual screen sizes of the pack.
    let [u0, v0, u1, v1] = c.element.uv;
    let clamp_value = |u: f32, t: usize| ((u * t as f32).round().max(0.0) as usize).min(t);
    let (x, y) = (clamp_value(u0.min(u1), l), clamp_value(v0.min(v1), h));
    let (fx, fy) = (clamp_value(u0.max(u1), l), clamp_value(v0.max(v1), h));
    let mut zones = vec![[0, 0, l, h], [x, y, fx - x, fy - y], [0, 0, l.min(512), h.min(448)], [0, 0, l.min(512), h.min(416)], [0, 0, l.min(440), h.min(360)]];
    // An area smaller than the drawn part would smear its edges.
    zones.retain(|&[a, b, zl, zh]| a <= x && b <= y && a + zl + 1 >= fx && b + zh + 1 >= fy);
    pack.find_value(&t, &zones)
}

/// Pack images kept at most (the animated backgrounds go through the same ones again).
const HD_KEPT: usize = 48;

/// Image of a layer on the GPU; `hd`: name and area in the pack, `placed` when the pack image has replaced the one from disc.
struct Pose { atlas: usize, hd: Option<(ffx_packs::Name, [usize; 4])>, placed: bool }

/// Images of the layers already sent to the GPU.
#[derive(Default)]
pub struct Backgrounds2 { atlas: HashMap<BackgroundKey, Pose>, free_value: Vec<usize>, hd: HashMap<ffx_packs::Name, Option<wgpu::Texture>>, loader: Option<ffx_packs::Loader>, requests: HashMap<u64, ffx_packs::Name> }

impl Backgrounds2 {
    /// Adds to the queue the layers located behind (`after_3d` = false) or in front of the 3D objects.
    pub fn add_value(&mut self, m: &Engine, interface: &mut Interface, ram: &[u8], layers: &[Layer], after_3d: bool, file: &mut Vec<ElementInterface>) {
        // Images that are no longer used give up their place.
        let free_value = &mut self.free_value;
        self.atlas.retain(|key_value, pose| {
            let guard_value = layers.iter().any(|c| c.key_value == *key_value);
            if !guard_value { free_value.push(pose.atlas); }
            guard_value
        });
        for (k, image) in self.loader.as_mut().map(|c| c.received()).unwrap_or_default() {
            if let Some(name_value) = self.requests.remove(&k) { self.hd.insert(name_value, image.map(|i| m.texture_hd(&i))); }
        }
        let pack = ffx_packs::active_value();
        if pack.is_none() && !self.hd.is_empty() {
            self.hd.clear();
            self.free_value.extend(self.atlas.drain().map(|(_, p)| p.atlas));
        }
        for c in layers.iter().filter(|c| c.after_3d == after_3d) {
            if !self.atlas.contains_key(&c.key_value) {
                let Some(image) = decode_layer(ram, c) else { continue };
                let atlas = match self.free_value.pop() {
                    Some(a) => { interface.replace_atlas(m, a, &image); a }
                    None => interface.add_atlas(m, &image),
                };
                let hd = pack.as_ref().and_then(|p| layer_name(ram, c, p));
                if let (Some((name_value, _)), Some(pack)) = (hd, &pack) {
                    if !self.hd.contains_key(&name_value) && !self.requests.values().any(|&n| n == name_value) { self.request_value(pack.clone(), name_value, m.pack_caps()); }
                }
                self.atlas.insert(c.key_value, Pose { atlas, hd, placed: false });
            }
            let Some(pose) = self.atlas.get_mut(&c.key_value) else { continue };
            let mut element = ElementInterface { atlas: pose.atlas, ..c.element };
            if let Some((name_value, [x, y, l, h])) = pose.hd {
                if !pose.placed {
                    if let Some(Some(t)) = self.hd.get(&name_value) { interface.pose_hd(m, pose.atlas, t); pose.placed = true; }
                }
                // The pack image covers only its area.
                if pose.placed {
                    let [dl, dh] = c.size_value.map(|v| v as f32);
                    let [u0, v0, u1, v1] = element.uv;
                    element.uv = [(u0 * dl - x as f32) / l as f32, (v0 * dh - y as f32) / h as f32, (u1 * dl - x as f32) / l as f32, (v1 * dh - y as f32) / h as f32];
                }
            }
            file.push(element);
        }
        if self.hd.len() > HD_KEPT {
            let atlas = &self.atlas;
            self.hd.retain(|n, _| atlas.values().any(|p| p.hd.is_some_and(|h| h.0 == *n)));
        }
    }

    fn request_value(&mut self, pack: std::sync::Arc<ffx_packs::Pack>, name_value: ffx_packs::Name, m_caps: ffx_packs::Caps) {
        let (k, caps) = (ffx_packs::key(&name_value), m_caps);
        self.requests.insert(k, name_value);
        self.loader.get_or_insert_with(Default::default).request_value(k, move || pack.read_touched_up(&name_value, caps, false, |_, _, _, _| true));
    }
}
