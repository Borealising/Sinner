//! "Hamon" screen ripple (`yiScreff_draw` 0x189040, ref/ffxdecomp/src/game/yi/yi_188D98.c),
//! enabled by the scripts (native 01e2..01e6 and 021e). The game, after the 3D scene, the effects and the screen filters,
//! before the message windows (sg_11A538.c, `yiScreff_entryIfEnabled`):
//! 1. T = current image x k + result of the previous image x (1 - k), k = alpha of the script / 128
//!    (k = 1 on the first image);
//! 2. redraws the image with a grid of 8 x 8 cells of 64 x 52 pixels reading T at positions shifted by
//!    sines, tinted by the script's colour (128 = 1), blended with the image according to the vertex alpha (fade
//!    line: the effect disappears above a height of the world).
//! Here: one drawing pass (the grid) preceded and followed by a GPU copy; nothing is reread by the processor.
//! Differences: the game's memory is in 16-bit frames (not imitated); column 0, the game reads an uninitialised
//! variable in the vertical offset (the formula of the other columns is kept).
//!
//! Second effect of the file: the heat haze `KeHaze_Draw` (0x28b148), see [`read_mist`].
use crate::effects::{Ram, Sprite, TEX0_SCREEN, TEX0_PREVIOUS};
use crate::module_drawings::{f32_, matrix_, n, transform, u32_, vec4_, Call, CAMERA as CAMERA_GAME, SCREEN};
use crate::post::InternalTarget;
use crate::{Engine, FORMAT};

/// `g_YiRenderWork` and its fields.
const WORKS: usize = 0x0059_7f00;
const RENDERING_FLAGS: usize = WORKS + 0x67f20;
const CAMERA: usize = WORKS + 0x67f90;
const DISTANCE_SCREEN: usize = WORKS + 0x68390;
const HAMON: usize = WORKS + 0xc0de0;
/// Bit of `w67F20` set by `yiScreff_enable`.
const ACTIVE: u32 = 0x100_0000;

/// Settings of the effect for one image.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ParamWaves {
    /// Phases used by the image (values before their advance).
    pub phase_x: f32,
    pub phase_y: f32,
    pub frequency: f32,
    /// In texture units (1.0 = 512 pixels).
    pub amplitude: f32,
    /// Weight of the current image against the previous result; `None`: first image, no trail.
    pub trail: Option<f32>,
    pub color_value: [u8; 3],
    /// `Some`: the alpha of line y (pixels) is `(y + offset) / 128`, capped to 0..1.
    pub fade: Option<f32>,
}

/// Grid vertex: position and uv in 0..1 of the image, tint (1 = neutral), alpha and weight of the current image.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct WaveVertex {
    pub xy: [f32; 2],
    pub uv: [f32; 2],
    pub color_value: [f32; 4],
    pub k: f32,
}

fn word_value(ram: &[u8], a: usize) -> u32 { ram.get(a..a + 4).map_or(0, |o| u32::from_le_bytes(o.try_into().unwrap())) }
fn flt(ram: &[u8], a: usize) -> f32 { f32::from_bits(word_value(ram, a)) }

impl ParamWaves {
    /// State read at the end of the game image, AFTER `yiScreff_draw` (which advances the phases and the counter).
    /// `None`: effect cut or not yet drawn. The caller discards the images without a 3D scene.
    pub fn from_ram(ram: &[u8]) -> Option<ParamWaves> {
        let counter = word_value(ram, HAMON + 0x30) as i32;
        if word_value(ram, RENDERING_FLAGS) & ACTIVE == 0 || counter <= 0 { return None; }
        let speed = flt(ram, HAMON + 0x18);
        let flags_value = word_value(ram, HAMON);
        // Flag 2 (never requested by the scripts read): no per-line fade.
        let fade = (flags_value & 3 == 1).then(|| fade_line(ram));
        let c = word_value(ram, HAMON + 0x2c).to_le_bytes();
        Some(ParamWaves {
            phase_x: flt(ram, HAMON + 8) - (speed as f64 * 1.5) as f32,
            phase_y: flt(ram, HAMON + 0xc) - speed,
            frequency: flt(ram, HAMON + 0x1c),
            amplitude: flt(ram, HAMON + 0x20),
            trail: (counter > 1).then(|| (word_value(ram, HAMON + 0x28) & 0xff) as f32 / 128.0),
            color_value: [c[0], c[1], c[2]],
            fade,
        })
    }

    fn alpha(&self, y: f32) -> f32 { self.fade.map_or(1.0, |d| ((y + d) / 128.0).clamp(0.0, 1.0)) }

    /// Vertex (column 0..=8, row 0..=8) of the grid.
    fn vertex_value(&self, i: usize, j: usize) -> WaveVertex {
        let (x, y) = (i as f32 * 64.0, j as f32 * 52.0);
        let alpha = self.alpha(y);
        let third = |a: f32, b: f32| (a.sin() + b.sin() / 3.0) * self.amplitude * alpha;
        // The game advances the vertical phase by 64 x frequency per line (not 52).
        let step = j as f32 * self.frequency * 64.0;
        let s = i as f32 * 0.125 + third(x * self.frequency + self.phase_x, x * (self.frequency * 3.0) - self.phase_x * 3.0);
        let t = j as f32 * 0.101_562_5 + third(self.phase_y + step, -self.phase_y * 3.0 + step);
        let tint = |c: u8| ((c as f32 - 128.0) * alpha + 128.0) / 128.0;
        WaveVertex {
            xy: [x / 512.0, y / 416.0],
            // Texture 512 high of which 416 are used.
            uv: [s.clamp(0.0, 1.0), t.clamp(0.0, 0.8125) / 0.8125],
            color_value: [tint(self.color_value[0]), tint(self.color_value[1]), tint(self.color_value[2]), alpha],
            k: self.trail.unwrap_or(1.0),
        }
    }

    /// Triangles of the grid, in the game's band order (column by column).
    pub fn grid(&self) -> Vec<WaveVertex> {
        let mut v = Vec::with_capacity(GRID_VERTICES);
        for i in 0..8 {
            for j in 0..8 {
                let [g, d, gb, db] = [(i, j), (i + 1, j), (i, j + 1), (i + 1, j + 1)].map(|(i, j)| self.vertex_value(i, j));
                v.extend([g, d, gb, d, gb, db]);
            }
        }
        v
    }
}

/// `yiScreff_CalcFadeLine`: y component of (inverse of the camera) x (0, -height, 1, 1), brought back to lines.
fn fade_line(ram: &[u8]) -> f32 {
    let m = |column: usize, l: usize| flt(ram, CAMERA + 16 * column + 4 * l);
    let height_value = flt(ram, HAMON + 4);
    // Inverse of a rigid transformation: transposed rotation, translation -(Rt t).
    let translation = -(0..3).map(|r| m(1, r) * m(3, r)).sum::<f32>();
    let y = -height_value * m(1, 1) + m(1, 2) + translation;
    let distance = flt(ram, DISTANCE_SCREEN);
    y / ((208.0 / distance) * 64.0) * 208.0 - 208.0
}

const SHADER: &str = r#"
@group(0) @binding(0) var current: texture_2d<f32>;
@group(0) @binding(1) var previous: texture_2d<f32>;
@group(0) @binding(2) var filter_v: sampler;
struct S { @builtin(position) p: vec4<f32>, @location(0) uv: vec2<f32>, @location(1) color: vec4<f32>, @location(2) k: f32 };
@vertex fn vertex_v(@location(0) xy: vec2<f32>, @location(1) uv: vec2<f32>, @location(2) color: vec4<f32>, @location(3) k: f32) -> S {
    return S(vec4<f32>(xy.x * 2.0 - 1.0, 1.0 - xy.y * 2.0, 0.0, 1.0), uv, color, k);
}
@fragment fn fragment(e: S) -> @location(0) vec4<f32> {
    let c = textureSampleLevel(current, filter_v, e.uv, 0.0).rgb;
    let p = textureSampleLevel(previous, filter_v, e.uv, 0.0).rgb;
    return vec4<f32>(min(mix(p, c, e.k) * e.color.rgb, vec3<f32>(1.0)), e.color.a);
}
"#;

/// g_pppFpSlotTable, g_pppFpPdt, g_pppScreenMatrix (same addresses as effects.rs).
const EMITTERS: u32 = 0x006e_3bd0;
const PDT: u32 = 0x006e_7bfc;
const SCREEN_GAME: u32 = 0x006a_3a70;
pub const DRAWING_MIST: u32 = 0x0028_b148; // KeHaze_Draw
/// `seeded_trail_draw_haze(trail, base, position)` (09315 in ref/ffxdecomp, ISO entry 9343).
pub const SIGNATURE_MIST_TRAIL: u64 = 0xc897_e395_0ca3_8212;
/// `SeededTrail` (ref/ffxdecomp overlays/seeded_trail.h).
const TRAIL_POINTS: u32 = 0x10;
const TRAIL_COLORS: u32 = 0x210;
const TRAIL_SCALES: u32 = 0x218;
const TRAIL_STEP: u32 = 0x220;
const TRAIL_HEAD: u32 = 0x228;
const TRAIL_COUNT: u32 = 0x22c;
const VALID_TRAIL: u32 = 0x230;
/// Bound on the number of shapes of a trail (false memory).
const SHAPES_MAX: i32 = 1024;
/// Game XYOFFSET: pixel (0, 0) of the screen in GS coordinates.
const ORIGIN_GS: [f32; 2] = [1792.0, 1840.0];

/// Karma trail haze, at the ENTRY of `seeded_trail_draw_haze`: we redo the addition of the point and the walk
/// (the game does them afterwards). Each shape (drawn separately by `op_shape_draw`) receives a `KeHaze` fan of side
/// `1.5 x scale`, colour (136, 120, 128, 128), transparent edge, depth tested, on the DISPLAYED image (buffer 0 when the game draws into 0xD00, and the reverse): the
/// trail feeds on itself, the black and the purple stretch. NOT
/// skippable.
/// Each fan is rendered as a stored haze ([`DRAWING_MIST`]): in the sort table, AFTER the immediate flames.
pub fn mist_trail(a: &Call, ram: &[u8]) -> Vec<crate::spells::CallSpell> {
    let mut output = Vec::new();
    let [trail, _, position, ..] = a.r;
    let head = u32_(ram, trail + TRAIL_HEAD) as i32;
    if !(0..32).contains(&head) { return output; }
    let point = |i: i32| vec4_(ram, if i == head { position } else { trail + TRAIL_POINTS + 16 * i as u32 });
    let valid = |i: i32| i == head || n::<1>(ram, trail + VALID_TRAIL + i as u32)[0] == 1;
    let count_data = u32_(ram, trail + TRAIL_COUNT) as i32;
    if !(1..=SHAPES_MAX).contains(&count_data) { return output; }
    let [start_data, end_value]: [[u8; 4]; 2] = std::array::from_fn(|i| n(ram, trail + TRAIL_COLORS + 4 * i as u32));
    let [start_scale, end_scale]: [f32; 2] = std::array::from_fn(|i| f32_(ram, trail + TRAIL_SCALES + 4 * i as u32));
    let step = f32_(ram, trail + TRAIL_STEP);
    // `effect_copy_screen_camera_mtx`: matrices of the image. Shift of the haze: the world's z axis in view frame.
    let (camera, screen) = (matrix_(ram, CAMERA_GAME), matrix_(ram, SCREEN));
    let movement = [camera[2][0], camera[2][1], camera[2][2]];
    let (mut idx, mut remaining, mut length_value, mut traversed) = (head, 32, 0.0f32, 0.0f32);
    let (mut origin, mut segment) = ([0.0f32; 4], [0.0f32; 3]);
    for i in 0..count_data {
        if length_value <= traversed {
            let before_value = if idx == 0 { 31 } else { idx - 1 };
            traversed -= length_value;
            if !valid(before_value) { break; }
            origin = point(idx);
            let next_value = point(before_value);
            segment = std::array::from_fn(|c| next_value[c] - origin[c]);
            length_value = segment.iter().map(|v| v * v).sum::<f32>().sqrt();
            idx = if idx == 0 { 31 } else { idx - 1 };
            remaining -= 1;
            if remaining <= 0 { break; }
            if length_value == 0.0 { continue; }
        }
        let alpha = (end_value[3] as i32 * i + start_data[3] as i32 * (count_data - i)) / count_data;
        let mut p = origin;
        if traversed < length_value {
            for c in 0..3 { p[c] += segment[c] * (traversed / length_value); }
            traversed += step;
        }
        if alpha & 0xff == 0 { continue; }
        let t = (i + 1) as f32 / count_data as f32;
        let side_value = (start_scale * (1.0 - t) + end_scale * t) * 1.5;
        let view_value = transform(&camera, [p[0], p[1], p[2], 1.0]);
        let floats = view_value.into_iter().chain(movement).chain([side_value; 2]).map(f32::to_bits);
        const OTHER_BUFFER: u32 = 1;
        let words_value = floats.chain([u32::from_le_bytes([136, 120, 128, 128]), OTHER_BUFFER]).chain(screen.iter().flatten().map(|v| v.to_bits()));
        output.push(crate::spells::CallSpell { function: DRAWING_MIST, object: trail, data_value: words_value.flat_map(u32::to_le_bytes).collect(), copy: Vec::new() });
    }
    output
}

/// Live heat hazes (`KeHaze_Draw` 0x28b148, `KeHaze_MkGifPk` 0x2832f0, ke_vu0.h `vu0m_haze_draw`):
/// a fan of 8 triangles that shows the image behind it, shifted and enlarged, modulated by the colour of the
/// particle, alpha blend (edge transparent unless flag 1), depth test unless flag 4, without writing it.
/// Rendered as refraction sprites of the effects layer: `TEX0_SCREEN` (current image), or `TEX0_PREVIOUS`
/// when the key asks for the other buffer. 4 sprites per haze (two triangles each).
pub fn read_mist(ram: &[u8]) -> Vec<Sprite> {
    let r = Ram(ram);
    let mut output = Vec::new();
    let pdt = r.u32(PDT);
    if pdt == 0 { return output; }
    let mut seen_value = 0;
    for e in 0..(r.u16(pdt + 4) as u32).min(128) {
        let emitter_value = EMITTERS + 0x80 * e;
        if crate::effects::visible_emitter(&r, e).is_none() { continue; }
        let mut object = r.u32(emitter_value + 0x30);
        while object != 0 && seen_value < 4096 {
            seen_value += 1;
            let def = r.u32(r.u32(object + 8));
            if crate::effects::without_drawing(&r, def) { object = r.u32(object); continue; }
            for k in 0..r.u16(def + 0x26) as u32 {
                let prop = def + 0x28 + 16 * k;
                let ops = r.u32(prop);
                if ops == 0 || ![4, 8, 12].iter().any(|d| r.u32(ops + d) == DRAWING_MIST) { continue; }
                let key_value = r.u32(object.wrapping_add(r.u32(def + 0x20)) + 4 * k);
                if let Some(m) = read_mist_value(&r, object, emitter_value, key_value, r.u32(prop + 12)) { draw_mist(&m, e as u16, &mut output); }
            }
            object = r.u32(object);
        }
    }
    output
}

/// A haze ready to draw, in order: position (4), movement (3), half-size (2), colour, buffer and
/// flags, screen matrix (16). 32-bit words.
const WORDS_MIST: usize = 27;

/// `base`, `key_value`, `ctx`: arguments of `KeHaze_Draw`; `emitter_value`: `ppvMng`. `None`: invisible.
fn read_mist_value(r: &Ram, object: u32, emitter_value: u32, key_value: u32, offsets: u32) -> Option<[u32; WORDS_MIST]> {
    let work_value = |i: u32| object + 0xa0 + r.u32(offsets + 4 * i);
    let proj = r.matrix(SCREEN_GAME);
    // HazeKey: frame, {value, speed, acceleration}, width, height, buffer, flags.
    let (buffer_value, flags_value) = (r.u8(key_value + 0x18), r.u8(key_value + 0x19));
    let size_value = [r.f32(key_value + 0x10) * r.f32(emitter_value + 0x60), r.f32(key_value + 0x14) * r.f32(emitter_value + 0x64)];
    let matrix = r.matrix(work_value(2));
    let pos = if flags_value & 2 != 0 { let a = work_value(3); [r.f32(a), r.f32(a + 4), 512.0, 1.0] } else { matrix[3] };
    // Movement: (0, -value, 0, 0) through the matrix; z enlarges.
    let value = r.f32(work_value(0));
    let color_value: [u8; 4] = std::array::from_fn(|c| {
        let v = r.s16(work_value(1) + 2 * c as u32) * r.u16(emitter_value + 0x70 + 2 * c as u32) as i32;
        (v / 524_288).clamp(0, 255) as u8
    });
    if color_value[3] == 0 { return None; }
    let floats = pos.into_iter().chain((0..3).map(|c| -value * matrix[1][c])).chain(size_value).map(f32::to_bits);
    let words_value = floats.chain([u32::from_le_bytes(color_value), buffer_value as u32 | (flags_value as u32) << 8]).chain(proj.into_iter().flatten().map(f32::to_bits));
    let mut output = [0; WORDS_MIST];
    for (s, m) in output.iter_mut().zip(words_value) { *s = m; }
    Some(output)
}

fn draw_mist(m: &[u32; WORDS_MIST], e: u16, output: &mut Vec<Sprite>) {
    let f = |i: usize| f32::from_bits(m[i]);
    let (color_value, buffer_value, flags_value) = (m[9].to_le_bytes(), m[10] as u8, (m[10] >> 8) as u8);
    let edge = if flags_value & 1 != 0 { color_value[3] } else { 0 };
    let tex0 = if buffer_value & 1 == 0 { TEX0_SCREEN } else { TEX0_PREVIOUS };
    let proj = std::array::from_fn(|i| std::array::from_fn(|j| f(11 + 4 * i + j)));
    fan(&proj, [f(0), f(1), f(2), f(3)], [f(4), f(5), f(6)], [f(7), f(8)], [color_value, [color_value[0], color_value[1], color_value[2], edge]], tex0, flags_value & 4 != 0, e, output);
}

/// Game side, after `KeHaze_Draw(base, key_value, ctx)`: a module's haze. Those of the map are read back by [`read_mist`].
pub fn note_mist(ram: &[u8], base: u32, key_value: u32, ctx: u32) -> Option<crate::spells::CallSpell> {
    const EMITTER_IN_COURSE: u32 = 0x006a_3920; // ppvMng
    let r = Ram(ram);
    let emitter_value = r.u32(EMITTER_IN_COURSE);
    if emitter_value == 0 || (EMITTERS..EMITTERS + 0x80 * 128).contains(&(emitter_value & 0x01ff_ffff)) { return None; }
    let words_value = read_mist_value(&r, base, emitter_value, key_value, r.u32(ctx + 12))?;
    Some(crate::spells::CallSpell { function: DRAWING_MIST, object: base, data_value: words_value.into_iter().flat_map(u32::to_le_bytes).collect(), copy: Vec::new() })
}

/// Sprites of a stored haze; returns true if it passes over the whole scene (`op_packet_add_wot`).
pub(crate) fn mist_noted(data_value: &[u8], e: u16, output: &mut Vec<Sprite>) -> bool {
    let r = Ram(data_value);
    let words_value: [u32; WORDS_MIST] = std::array::from_fn(|i| r.u32(4 * i as u32));
    draw_mist(&words_value, e, output);
    words_value[10] >> 8 & 2 != 0
}

/// `KeHaze_InitDrawRegs` + `KeHaze_MkGifPk`: the fan of a haze. `pos` in the frame of the matrix `proj`,
/// `movement` = `arg.offset`, `colors` = [centre, edge].
#[allow(clippy::too_many_arguments)]
fn fan(proj: &[[f32; 4]; 4], pos: [f32; 4], movement: [f32; 3], size_value: [f32; 2], colors: [[u8; 4]; 2], tex0: u64, without_z: bool, e: u16, output: &mut Vec<Sprite>) {
    let [color_value, edge] = colors;
    if color_value[3] == 0 { return; }
    let focal = [proj[0][0], proj[1][1]];
    let p: [f32; 4] = std::array::from_fn(|c| (0..4).map(|i| pos[i] * proj[i][c]).sum());
    if p[3] == 0.0 { return; }
    let q = 1.0 / p[3];
    let screen = [p[0] * q, p[1] * q, p[2] * q];
    let radius_value: [f32; 2] = std::array::from_fn(|i| size_value[i] * focal[i] * q);
    // The game only draws if the fan fits in the GS window and in front of the camera.
    if p[3] < 1.0 || (0..2).any(|i| screen[i] - radius_value[i] < 0.0 || screen[i] + radius_value[i] > 4096.0) { return; }
    // (homogeneous screen corner, uv as a fraction of the declared 512 x 512, colour); `d` = direction from the centre.
    let vertex_value = |d: [f32; 2], c: [u8; 4]| {
        let xy: [f32; 2] = std::array::from_fn(|i| screen[i] + d[i] * radius_value[i]);
        let uv: [f32; 2] = std::array::from_fn(|i| {
            let shift_value = xy[i] - ORIGIN_GS[i] - movement[i] * focal[i] * q + d[i] * movement[2] * focal[i] * q;
            // The game clamps to the screen per PIXEL (here the filter): clamping the vertices would stretch the image.
            shift_value / 512.0
        });
        ([xy[0], xy[1], screen[2], 1.0], uv, c)
    };
    let center = vertex_value([0.0; 2], color_value);
    const K: f32 = std::f32::consts::FRAC_1_SQRT_2;
    let turn: [[f32; 2]; 8] = [[0.0, 1.0], [K, K], [1.0, 0.0], [K, -K], [0.0, -1.0], [-K, -K], [-1.0, 0.0], [-K, K]];
    let edges = turn.map(|d| vertex_value(d, edge));
    for i in 0..4 {
        // Band (0,1,2)(1,2,3): the triangles centre-b0-b1 and centre-b1-b2 of the fan.
        let corners = [edges[2 * i], edges[2 * i + 1], center, edges[(2 * i + 2) % 8]];
        output.push(Sprite {
            corners: corners.map(|c| c.0), uv: corners.map(|c| c.1), colors: corners.map(|c| c.2), repeat: false,
            tex0,
            anime: None, blend_value: 0x44, emitter_value: e, without_z, write_z: false, ident: 0, mist: Default::default()
        });
    }
}

struct Copies {
    size_value: [u32; 2],
    /// [current image, result of the previous image]
    textures: [wgpu::Texture; 2],
    link_value: wgpu::BindGroup,
}

/// Vertices of `ParamWaves::grid`: 8 x 8 squares of two triangles.
const GRID_VERTICES: usize = 8 * 8 * 6;

/// GPU layer: one pipeline, and two copies of the image created at first use.
pub struct Waves {
    tube: wgpu::RenderPipeline,
    plan: wgpu::BindGroupLayout,
    filter_value: wgpu::Sampler,
    /// Grid of the image, rewritten at each use (constant size).
    vertices: wgpu::Buffer,
    copies: Option<Copies>,
    /// The second copy holds the result of the previous image.
    guard_value: bool,
}

impl Waves {
    pub fn new_value(m: &Engine) -> Waves {
        let d = &m.device;
        let code = d.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("waves"), source: wgpu::ShaderSource::Wgsl(SHADER.into()) });
        let image = |binding| wgpu::BindGroupLayoutEntry { binding, visibility: wgpu::ShaderStages::FRAGMENT, count: None, ty: wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Float { filterable: true }, view_dimension: wgpu::TextureViewDimension::D2, multisampled: false } };
        let plan = d.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: None, entries: &[image(0), image(1),
            wgpu::BindGroupLayoutEntry { binding: 2, visibility: wgpu::ShaderStages::FRAGMENT, count: None, ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering) }] });
        let tubes = d.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: None, bind_group_layouts: &[&plan], push_constant_ranges: &[] });
        let tube = d.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: None, layout: Some(&tubes),
            vertex: wgpu::VertexState { module: &code, entry_point: Some("vertex_v"), compilation_options: Default::default(), buffers: &[wgpu::VertexBufferLayout {
                array_stride: std::mem::size_of::<WaveVertex>() as u64, step_mode: wgpu::VertexStepMode::Vertex,
                attributes: &wgpu::vertex_attr_array![0 => Float32x2, 1 => Float32x2, 2 => Float32x4, 3 => Float32] }] },
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState { module: &code, entry_point: Some("fragment"), compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState { format: FORMAT, blend: Some(wgpu::BlendState {
                    color: wgpu::BlendComponent { src_factor: wgpu::BlendFactor::SrcAlpha, dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha, operation: wgpu::BlendOperation::Add },
                    alpha: wgpu::BlendComponent { src_factor: wgpu::BlendFactor::Zero, dst_factor: wgpu::BlendFactor::One, operation: wgpu::BlendOperation::Add },
                }), write_mask: wgpu::ColorWrites::ALL })] }),
            multiview: None, cache: None,
        });
        let filter_value = d.create_sampler(&wgpu::SamplerDescriptor { mag_filter: wgpu::FilterMode::Linear, min_filter: wgpu::FilterMode::Linear, ..Default::default() });
        let vertices = d.create_buffer(&wgpu::BufferDescriptor { label: None, size: (GRID_VERTICES * std::mem::size_of::<WaveVertex>()) as u64,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false });
        Waves { vertices, tube, plan, filter_value, copies: None, guard_value: false }
    }

    /// The effect has stopped: the next image does not reuse the old result.
    pub fn forget(&mut self) { self.guard_value = false; }

    fn copies(&self, m: &Engine, size_value: [u32; 2]) -> Copies {
        let textures: [wgpu::Texture; 2] = std::array::from_fn(|_| m.device.create_texture(&wgpu::TextureDescriptor {
            label: None, size: wgpu::Extent3d { width: size_value[0], height: size_value[1], depth_or_array_layers: 1 }, mip_level_count: 1, sample_count: 1,
            dimension: wgpu::TextureDimension::D2, format: FORMAT, usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST, view_formats: &[] }));
        let views: [wgpu::TextureView; 2] = std::array::from_fn(|i| textures[i].create_view(&Default::default()));
        let link_value = m.device.create_bind_group(&wgpu::BindGroupDescriptor { label: None, layout: &self.plan, entries: &[
            wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&views[0]) },
            wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&views[1]) },
            wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::Sampler(&self.filter_value) }] });
        Copies { size_value, textures, link_value }
    }

    /// Deforms `image` in place. Once per game image, after the screen filters, before the messages.
    pub fn apply(&mut self, m: &Engine, image: &InternalTarget, p: &ParamWaves) {
        let size_value = [image.width_value, image.height_value];
        if self.copies.as_ref().map(|c| c.size_value) != Some(size_value) {
            self.copies = Some(self.copies(m, size_value));
            self.guard_value = false;
        }
        let Some(c) = &self.copies else { return };
        let mut grid = p.grid();
        if !self.guard_value { for s in &mut grid { s.k = 1.0; } }
        m.file.write_buffer(&self.vertices, 0, crate::bytes_value(&grid));
        let mut e = m.device.create_command_encoder(&Default::default());
        let extent = image.texture.size();
        e.copy_texture_to_texture(image.texture.as_image_copy(), c.textures[0].as_image_copy(), extent);
        {
            let mut pass = e.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: None,
                color_attachments: &[Some(wgpu::RenderPassColorAttachment { view: &image.view_value, resolve_target: None, ops: wgpu::Operations { load: wgpu::LoadOp::Load, store: wgpu::StoreOp::Store } })],
                depth_stencil_attachment: None,
                ..Default::default()
            });
            pass.set_pipeline(&self.tube);
            pass.set_bind_group(0, &c.link_value, &[]);
            pass.set_vertex_buffer(0, self.vertices.slice(..));
            pass.draw(0..grid.len() as u32, 0..1);
        }
        e.copy_texture_to_texture(image.texture.as_image_copy(), c.textures[1].as_image_copy(), extent);
        m.file.submit([e.finish()]);
        self.guard_value = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pose(ram: &mut [u8], a: usize, v: u32) { ram[a..a + 4].copy_from_slice(&v.to_le_bytes()); }

    /// State after `yiScreff_initParam`, `yiScreff_enable` and `n` drawings.
    fn ram(n: u32) -> Vec<u8> {
        let mut r = vec![0u8; HAMON + 0x40];
        pose(&mut r, RENDERING_FLAGS, ACTIVE);
        for (d, v) in [(8, 0.045f32), (0xc, 0.03), (0x18, 0.03), (0x1c, 0.02), (0x20, 0.005)] { pose(&mut r, HAMON + d, v.to_bits()); }
        pose(&mut r, HAMON + 0x28, 0x60);
        pose(&mut r, HAMON + 0x2c, 0x80_8080);
        pose(&mut r, HAMON + 0x30, n);
        r
    }

    #[test]
    fn read_state() {
        assert_eq!(ParamWaves::from_ram(&ram(0)), None);
        let mut cut = ram(5);
        pose(&mut cut, RENDERING_FLAGS, 0);
        assert_eq!(ParamWaves::from_ram(&cut), None);
        let p = ParamWaves::from_ram(&ram(1)).unwrap();
        assert!(p.phase_x.abs() < 1e-6 && p.phase_y.abs() < 1e-6 && p.trail.is_none() && p.fade.is_none());
        assert_eq!(ParamWaves::from_ram(&ram(2)).unwrap().trail, Some(0.75));
    }

    #[test]
    fn grid_identity_and_rippled() {
        let mut p = ParamWaves { frequency: 0.02, color_value: [128; 3], ..Default::default() };
        let g = p.grid();
        assert_eq!(g.len(), 384);
        assert!(g.iter().all(|s| (s.uv[0] - s.xy[0]).abs() < 1e-6 && (s.uv[1] - s.xy[1]).abs() < 1e-6 && s.color_value == [1.0; 4]));
        p.amplitude = 0.005;
        let g = p.grid();
        // At most 4/3 of the amplitude, and the edges stay in the image.
        assert!(g.iter().any(|s| (s.uv[0] - s.xy[0]).abs() > 0.002));
        assert!(g.iter().all(|s| (s.uv[0] - s.xy[0]).abs() <= 0.0067 && (0.0..=1.0).contains(&s.uv[0]) && (0.0..=1.0).contains(&s.uv[1])));
    }

    #[test]
    fn fade_line_camera_identity() {
        let mut r = ram(3);
        for k in 0..4 { pose(&mut r, CAMERA + 20 * k, 1.0f32.to_bits()); }
        pose(&mut r, HAMON, 1);
        pose(&mut r, DISTANCE_SCREEN, 512.0f32.to_bits());
        pose(&mut r, HAMON + 4, (-26.0f32).to_bits());
        // y = 26 ; 26 / (208/512*64) * 208 - 208 = 0.
        let p = ParamWaves::from_ram(&r).unwrap();
        assert!(p.fade.unwrap().abs() < 1e-3);
        assert_eq!((p.alpha(0.0), p.alpha(64.0), p.alpha(208.0)), (0.0, p.alpha(64.0), 1.0));
        assert!((p.alpha(64.0) - 0.5).abs() < 1e-4);
        pose(&mut r, HAMON, 3);
        assert_eq!(ParamWaves::from_ram(&r).unwrap().fade, None);
    }

    #[test]
    fn mist_emitter() {
        let mut r = vec![0u8; 0x70_0000];
        let mut word_value = |a: u32, v: u32| pose(&mut r, a as usize, v);
        let f = |v: f32| v.to_bits();
        let (pdt, object, class, def, ops, key_value, offsets) = (0x1000, 0x2000, 0x3000, 0x3100, 0x3200, 0x3300, 0x3400);
        word_value(PDT, pdt);
        word_value(pdt + 4, 1);
        // Displayed effects (0x3708b8); emitter not subject to the field of view.
        word_value(0x0037_08b8, 1);
        word_value(pdt + 0x20 + 0x44, 1);
        word_value(EMITTERS, -1i32 as u32);
        word_value(EMITTERS + 0x30, object);
        for c in 0..3 { word_value(EMITTERS + 0x60 + 4 * c, f(1.0)); }
        for c in 0..2 { word_value(EMITTERS + 0x70 + 4 * c, 0x1000_1000); }
        word_value(object + 8, class);
        word_value(class, def);
        word_value(def + 0x20, 0x80);
        word_value(def + 0x24, 1 << 16);
        word_value(def + 0x28, ops);
        word_value(def + 0x28 + 12, offsets);
        word_value(ops + 12, DRAWING_MIST);
        word_value(object + 0x80, key_value);
        word_value(key_value + 0x10, f(10.0));
        word_value(key_value + 0x14, f(20.0));
        for (i, d) in [0x100u32, 0x120, 0x130, 0x170].into_iter().enumerate() { word_value(offsets + 4 * i as u32, d); }
        // Colour 128 everywhere: s16 x 4096 >> 19 = value.
        for c in 0..2 { word_value(object + 0xa0 + 0x120 + 4 * c, 0x4000_4000); }
        // Game screen: focal length 512, centre (2048, 2048).
        for (a, v) in [(0, 512.0), (20, 512.0), (32, 2048.0), (36, 2048.0), (44, 1.0)] { word_value(SCREEN_GAME + a, f(v)); }
        let m = object + 0xa0 + 0x130;
        for (a, v) in [(0, 1.0), (20, 1.0), (40, 1.0), (48 + 8, 512.0), (60, 1.0)] { word_value(m + a, f(v)); }
        let s = read_mist(&r);
        assert_eq!(s.len(), 4);
        // Definition marked `skipAfterFrame`: the particle lives without being drawn.
        let mut cache = r.clone();
        pose(&mut cache, def as usize + 0xc, 1);
        assert!(read_mist(&cache).is_empty());
        assert!(s.iter().all(|s| s.tex0 == TEX0_SCREEN && s.blend_value == 0x44 && !s.without_z));
        // Centre in the middle (2048, 2048), radius 10 x 512 / 512; without movement, the image stays in place.
        assert_eq!(s[0].corners[2], [2048.0, 2048.0, 0.0, 1.0]);
        assert_eq!(s[0].corners[0], [2048.0, 2068.0, 0.0, 1.0]);
        assert_eq!(s[0].uv[2], [256.0 / 512.0, 208.0 / 512.0]);
        assert_eq!((s[0].colors[2], s[0].colors[0]), ([128; 4], [128, 128, 128, 0]));
        // The same haze noted at the call; ignored if it comes from the map.
        const MODULE: u32 = 0x5000;
        for i in 0x60..0x78 { let v = r[EMITTERS as usize + i]; r[MODULE as usize + i] = v; }
        pose(&mut r, 0x006a_3920, MODULE);
        let a = note_mist(&r, object, key_value, def + 0x28).unwrap();
        let mut n = Vec::new();
        assert!(!mist_noted(&a.data_value, s[0].emitter_value, &mut n));
        assert_eq!(format!("{n:?}"), format!("{s:?}"));
        pose(&mut r, 0x006a_3920, EMITTERS);
        assert!(note_mist(&r, object, key_value, def + 0x28).is_none());
        // Other buffer, and vertical movement: the texel read goes up.
        pose(&mut r, key_value as usize + 0x18, 1);
        pose(&mut r, object as usize + 0xa0 + 0x100, 5.0f32.to_bits());
        let t = read_mist(&r);
        assert_eq!(t[0].tex0, TEX0_PREVIOUS);
        assert!((t[0].uv[2][1] - 213.0 / 512.0).abs() < 1e-6);
    }

    #[test]
    fn mist_karma_trail() {
        let mut r = vec![0u8; 0x60_0000];
        let mut word_value = |a: u32, v: u32| pose(&mut r, a as usize, v);
        let f = |v: f32| v.to_bits();
        let (t, position) = (0x1000u32, 0x2000u32);
        for k in 0..4 { word_value(CAMERA_GAME + 20 * k, f(1.0)); }
        // Screen: focal length 512, centre (2048, 2048).
        for (a, v) in [(0, 512.0), (20, 512.0), (32, 2048.0), (36, 2048.0), (44, 1.0)] { word_value(SCREEN + a, f(v)); }
        // Current point (0, 0, 512), previous point (30, 0, 512); scale 4, one element every 10.
        word_value(position + 8, f(512.0));
        word_value(t + TRAIL_HEAD, 5);
        word_value(t + TRAIL_COUNT, 8);
        word_value(t + TRAIL_STEP, f(10.0));
        word_value(t + TRAIL_SCALES, f(4.0));
        word_value(t + TRAIL_SCALES + 4, f(4.0));
        word_value(t + TRAIL_COLORS, 0x8080_8080);
        word_value(t + TRAIL_POINTS + 16 * 4, f(30.0));
        word_value(t + TRAIL_POINTS + 16 * 4 + 8, f(512.0));
        r[(t + VALID_TRAIL + 4) as usize] = 1;
        let a = Call { r: [t, 0, position, 0, 0, 0, 0, 0], ..Default::default() };
        let calls = mist_trail(&a, &r);
        let mut s = Vec::new();
        for a in &calls { assert!(!mist_noted(&a.data_value, 0, &mut s)); }
        // Elements at 0, 10 and 20 on the segment; the point before the previous one is not valid.
        assert_eq!(s.len(), 12);
        assert!(s.iter().all(|s| s.tex0 == TEX0_PREVIOUS && s.blend_value == 0x44 && !s.without_z));
        assert_eq!([s[0].corners[2][0], s[4].corners[2][0], s[8].corners[2][0]], [2048.0, 2058.0, 2068.0]);
        // Radius 4 x 1.5 = 6; transparent edge; image read shifted along the z axis (enlargement).
        assert_eq!((s[0].corners[0], s[0].colors[2], s[0].colors[0][3]), ([2048.0, 2054.0, 0.0, 1.0], [136, 120, 128, 128], 0));
        assert!((s[0].uv[0][1] - (2054.0 - 1840.0 + 1.0) / 512.0).abs() < 1e-6);
    }

    #[test]
    fn drawing_neutral_then_tint_then_trail() {
        let Ok(m) = Engine::new_value(false) else { return eprintln!("no GPU: test skipped") };
        let image = InternalTarget::new_data(&m, 1);
        let clear = |v: f64| {
            let mut e = m.device.create_command_encoder(&Default::default());
            drop(e.begin_render_pass(&wgpu::RenderPassDescriptor { label: None, color_attachments: &[Some(wgpu::RenderPassColorAttachment { view: &image.view_value, resolve_target: None,
                ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color { r: v, g: v, b: v, a: 1.0 }), store: wgpu::StoreOp::Store } })], depth_stencil_attachment: None, ..Default::default() }));
            m.file.submit([e.finish()]);
        };
        let center = || m.reread(&image.texture)[(4 * (image.width_value * 208 + 256)) as usize];
        let mut waves = Waves::new_value(&m);
        let mut p = ParamWaves { frequency: 0.02, amplitude: 0.005, color_value: [128; 3], trail: Some(0.75), ..Default::default() };
        clear(200.0 / 255.0);
        waves.apply(&m, &image, &p);
        assert!((center() as i32 - 200).abs() <= 1, "no previous frame: unchanged");
        clear(0.0);
        waves.apply(&m, &image, &p);
        assert!((center() as i32 - 50).abs() <= 2, "0.75 x 0 + 0.25 x 200");
        waves.forget();
        p.color_value = [64; 3];
        clear(200.0 / 255.0);
        waves.apply(&m, &image, &p);
        assert!((center() as i32 - 100).abs() <= 2, "half tint");
    }
}
