//! Meshes drawn by the clean code of the battle modules (each MDC triangle sent by `sceDmaSend`).
//!
//! Role: at the ENTRY of the drawing function, READ its arguments and its meshes in RAM and return `Sprite`s.
//! Nothing is written in RAM, no packet is read back.
//! Origin: ref/ffxdecomp overlays/draw_animated_uv_mesh.inc.c, draw_influence_mesh.inc.c, fade_points.inc.c,
//! group11/09475/ovl_09475_textured_mesh.c. ISO file number of the PAL disc = container + 28.
//!
//! Caller: these functions do not recompute the envelope. If `u32(mdc)` (the actor) is not zero, call
//! `mdc::envelope_complete` before, as `modules_dessins::two_passes` does.
use crate::{effects::{Homogeneous, Sprite}, mdc::{self, TrackingMdc}, module_drawings::*, module_particles};
use ffx_models::skin::{product, Mat4};

// ---- Signatures (first 48 words, immediates erased), one per code variant.
/// `mesh_draw_animated_uv` of 09310 (Blender), 09392 (Metamorphosis) and 09394: same code, different constants.
pub const SIGNATURE_UV: u64 = 0x7bb2_0f48_198f_ecea;
/// 09397 (dissolution at death).
pub const SIGNATURE_UV_09397: u64 = 0xdb3e_aee2_242b_bf78;
/// 09716 (boss death).
pub const SIGNATURE_UV_09716: u64 = 0xa33c_5a0a_444b_f7da;
/// 09475 (Kozuka, `kozuka_draw_env_mesh`).
pub const SIGNATURE_UV_09475: u64 = 0xc9b5_732a_8a14_f2a3;
/// 09293 and 09606 (Death).
pub const SIGNATURE_INFLUENCE: u64 = 0x8218_b1b1_4a0c_04d1;
/// 09397: signed UV 4.12.
pub const SIGNATURE_INFLUENCE_09397: u64 = 0x8dd0_cfec_1b76_7c4e;

/// Position, in the common code of `SIGNATURE_UV`, of the instruction carrying the ALPHA register byte.
const INSTRUCTION_ALPHA: u32 = 0x9c;

/// Entry registers that `Call` does not carry: `t0` on 64 bits (the TEX0) and the floats `f12`, `f13`.
#[derive(Clone, Copy, Debug, Default)]
pub struct Registers { pub t0: u64, pub f12: f32, pub f13: f32 }

/// Constants of a `mesh_draw_animated_uv` variant (the module's `MATERIAL_*` macros).
struct Matter {
    /// A/B/C/D byte of the ALPHA register.
    blend_value: u8,
    /// Vertex colour (red, green), 128 = 1.0; blue always 128.
    red_green: [u8; 2],
    uv_scale: f32,
    /// Share of the UVs that follows the vertex position (0 = none).
    position_scale: f32,
    /// Depth advance (GS z units) to pass in front of the skin already drawn.
    advance_z: f32,
    first_part_only: bool,
    repeat: bool,
}

const ADVANCE_Z: f32 = 100.0;
const POSITION_SCALE: f32 = 0.00003;
/// Kind of a group of textured triangles.
const TRIANGLES_KIND: u8 = 16;
const GROUP_SIZE: u32 = 0x20;
const TRIANGLE_SIZE: u32 = 0x1c;
const PARTS_MAX: u32 = 16;
/// Beyond the GS guard band (0..4096), the triangle is rejected.
const GUARD_STRIP: f32 = 4096.0;

/// `alpha_code`: immediate read at `INSTRUCTION_ALPHA` (only for `SIGNATURE_UV`).
fn matter(signature: u64, alpha_code: u16) -> Option<Matter> {
    let m = |blend_value, red_green, uv_scale, position_scale| Matter { blend_value, red_green, uv_scale, position_scale, advance_z: ADVANCE_Z, first_part_only: false, repeat: true };
    Some(match signature {
        SIGNATURE_UV if alpha_code == 0x48 => m(0x48, [64, 64], 0.5, 0.0),
        SIGNATURE_UV if alpha_code == 0x42 => m(0x42, [0, 128], 1.5, 0.0),
        SIGNATURE_UV_09397 => m(0x42, [0, 128], 0.5, POSITION_SCALE),
        SIGNATURE_UV_09716 => Matter { first_part_only: true, ..m(0x48, [96, 96], 0.5, POSITION_SCALE) },
        SIGNATURE_UV_09475 => Matter { advance_z: 0.0, repeat: false, ..m(0x48, [128, 128], 0.5, 0.0) },
        _ => return None,
    })
}

/// An MDC entry: address of the part and matrix of its bone.
fn parts_value(ram: &[u8], mdc: u32) -> impl Iterator<Item = (u32, Mat4)> + '_ {
    (0..(u32_(ram, mdc + 4) & 0xffff).min(PARTS_MAX)).filter_map(move |k| {
        let input = mdc + 0x10 + 16 * k;
        let (part, matrix) = (u32_(ram, input), u32_(ram, input + 4));
        (part != 0 && matrix != 0).then(|| (part, matrix_(ram, matrix)))
    })
}

/// (group, triangle) of the textured triangles of a part.
fn triangles(ram: &[u8], part: u32) -> Vec<(u32, u32)> {
    let mut output = Vec::new();
    let (mut group, mut rest) = (part + u32_(ram, part + 4), (u16_(ram, part + 0x10) as i16 as i32).min(FACES_MAX as i32));
    while rest > 0 {
        let count_item = u16_(ram, group + 2) as i16 as i32;
        if count_item <= 0 { break; }
        if n::<1>(ram, group + 1)[0] == TRIANGLES_KIND {
            output.extend((0..count_item as u32).map(|j| (group, group + GROUP_SIZE + TRIANGLE_SIZE * j)));
        }
        rest -= count_item;
        group += GROUP_SIZE + TRIANGLE_SIZE * count_item as u32;
    }
    output
}

/// Vertices of a part projected to the game's screen (w = 1 on input).
fn project(ram: &[u8], part: u32, to_screen: &Mat4) -> Vec<Homogeneous> {
    let vertices = part + u32_(ram, part + 8);
    (0..u16_(ram, part + 0x12) as u32).map(|v| { let p = vec4_(ram, vertices + 16 * v); transform(to_screen, [p[0], p[1], p[2], 1.0]) }).collect()
}

/// Visible corners of a triangle: valid indices, in front, in the guard band. `area`: sign of the face.
fn visible(ram: &[u8], face: u32, points: &[Homogeneous]) -> Option<([u32; 3], [Homogeneous; 3], f32)> {
    let ids: [u32; 3] = std::array::from_fn(|i| u16_(ram, face + 2 * i as u32) as u32);
    if ids.iter().any(|&i| i as usize >= points.len()) { return None; }
    let p = ids.map(|i| points[i as usize]);
    if p.iter().any(|c| c[3] <= 0.0 || (0..2).any(|k| !(0.0..=GUARD_STRIP).contains(&(c[k] / c[3])))) { return None; }
    let e = p.map(|c| [c[0] / c[3], c[1] / c[3]]);
    let area = (e[1][0] - e[0][0]) * (e[2][1] - e[0][1]) - (e[1][1] - e[0][1]) * (e[2][0] - e[0][0]);
    Some((ids, p, area))
}

/// Normal (vec4 as stored) of corner `i`.
fn normal(ram: &[u8], part: u32, face: u32, i: u32) -> [f32; 4] {
    vec4_(ram, part + u32_(ram, part + 0x0c) + 16 * u16_(ram, face + 0x14 + 2 * i) as u32)
}

fn camera_screen(ram: &[u8]) -> Mat4 { product(&matrix_(ram, CAMERA), &matrix_(ram, SCREEN)) }

/// `mesh_draw_animated_uv(_, mdc, model, texture, tex0, u, alpha, v)` and `kozuka_draw_env_mesh(_, mdc, modele,
/// texture, tex0, alpha)`: textured shell through the normals (`texture` matrix), UVs scrolling by (f12, f13),
/// alpha = `t1`. Pure drawing (the game may skip it). `None` if the function is not a known variant.
pub fn mesh_uv_anime(a: &Call, registers: &Registers, ram: &[u8]) -> Option<Vec<Sprite>> {
    let matter = matter(module_particles::signature(ram, a.address_value), u16_(ram, a.address_value + INSTRUCTION_ALPHA))?;
    Some(uv_anime(&matter, a, registers, ram))
}

fn uv_anime(m: &Matter, a: &Call, registers: &Registers, ram: &[u8]) -> Vec<Sprite> {
    let [_, mdc, model, texture, _, alpha, ..] = a.r;
    let color_value = [m.red_green[0], m.red_green[1], 128, (alpha as i32).clamp(0, 255) as u8];
    let screen = camera_screen(ram);
    let (model, texture) = (matrix_(ram, model), matrix_(ram, texture));
    let scroll = if m.advance_z == 0.0 { [0.0; 2] } else { [registers.f12, registers.f13] };
    let mut output = Vec::new();
    for (part, locale) in parts_value(ram, mdc).take(if m.first_part_only { 1 } else { PARTS_MAX as usize }) {
        let points = project(ram, part, &product(&product(&locale, &model), &screen));
        let vertices = part + u32_(ram, part + 8);
        for (_, face) in triangles(ram, part) {
            let Some((ids, p, area)) = visible(ram, face, &points) else { continue };
            if area > 0.0 { continue; }
            let uv = std::array::from_fn(|i| {
                let q = transform(&texture, normal(ram, part, face, i as u32));
                let s = transform(&texture, vec4_(ram, vertices + 16 * ids[i]));
                std::array::from_fn(|c| (q[c] + 1.0) * m.uv_scale + s[c] * m.position_scale + scroll[c])
            });
            let p = p.map(|c| [c[0], c[1], c[2] + m.advance_z * c[3], c[3]]);
            output.push(Sprite { repeat: m.repeat, ..triangle(p, uv, [color_value; 3], registers.t0, m.blend_value, false) });
        }
    }
    output
}

// ---- Mesh erased by influence spheres (Death).
/// { centre (object frame) +0x00, transformed centre +0x10, radius +0x20 }.
const SPHERE_SIZE: u32 = 0x40;
const SPHERES_MAX: u32 = 64;
/// Thickness of a sphere's faded edge.
const SPHERE_EDGE: f32 = 5.0;

/// Opacity (0..128) of a point: 128 outside the spheres, 0 at the core of one of them (`mesh_fade_points_by_spheres`).
fn opacity(point: [f32; 4], spheres: &[([f32; 4], f32)]) -> f32 {
    let mut alpha = 128.0;
    for (center, radius_value) in spheres {
        let d = (0..3).map(|c| (center[c] - point[c]).powi(2)).sum::<f32>().sqrt();
        if d < *radius_value {
            let background = radius_value - d;
            if background >= SPHERE_EDGE { return 0.0; }
            alpha *= 1.0 - background / SPHERE_EDGE;
        }
    }
    alpha
}

/// `mesh_draw_influence_spheres(chr, mdc, model, matrice_normales, couleurs_lumiere, spheres, count_data)`: the skin of the
/// lit character, whose alpha fades inside the spheres. TEX0 and blend come from each group.
/// Pure drawing (the function only writes the transformed centre of the spheres, recomputed at each call). Fog ignored.
/// `None` if the function is not a known variant.
pub fn mesh_influence(a: &Call, ram: &[u8], tracking: &mut TrackingMdc) -> Option<Batch> {
    let sign = match module_particles::signature(ram, a.address_value) {
        SIGNATURE_INFLUENCE => false,
        SIGNATURE_INFLUENCE_09397 => true,
        _ => return None,
    };
    Some(influence(sign, a, ram, tracking))
}

fn influence(uv_signed: bool, a: &Call, ram: &[u8], tracking: &mut TrackingMdc) -> Batch {
    let [_, mdc, model, normals, lights, spheres, count_data, ..] = a.r;
    let actor = u32_(ram, mdc);
    let screen = camera_screen(ram);
    let (model, normals, colors) = (matrix_(ram, model), matrix_(ram, normals), matrix_(ram, lights));
    let directions = matrix_(ram, mdc::DIRECTIONS_LIGHT);
    let mut batch_value = Batch::default();
    for (part, locale) in parts_value(ram, mdc) {
        let object = product(&locale, &model);
        let points = project(ram, part, &product(&object, &screen));
        let to_light = product(&product(&locale, &normals), &directions);
        let locales: Vec<([f32; 4], f32)> = (0..(count_data as i32).max(0).min(SPHERES_MAX as i32) as u32).map(|j| {
            let s = spheres + SPHERE_SIZE * j;
            let c = vec4_(ram, s);
            (transform(&object, [c[0], c[1], c[2], 1.0]), f32_(ram, s + 0x20))
        }).collect();
        let vertices = part + u32_(ram, part + 8);
        let alphas: Vec<f32> = (0..points.len() as u32).map(|v| {
            let p = vec4_(ram, vertices + 16 * v);
            opacity(transform(&object, [p[0], p[1], p[2], 1.0]), &locales)
        }).collect();
        for (group, face) in triangles(ram, part) {
            let Some((ids, p, area)) = visible(ram, face, &points) else { continue };
            if area >= 0.0 { continue; }
            // The game's alpha test (alpha > 0): a fully erased triangle writes nothing.
            if ids.iter().all(|&i| alphas[i as usize] < 1.0) { continue; }
            let tex0 = u32_(ram, group + 8) as u64 | (u32_(ram, group + 12) as u64) << 32;
            let tex0 = mdc::texture_character(ram, actor, tex0, tracking, &mut batch_value.textures);
            let uv = std::array::from_fn(|i| std::array::from_fn(|c| {
                let raw_value = u16_(ram, face + 8 + 4 * i as u32 + 2 * c as u32);
                (if uv_signed { raw_value as i16 as f32 } else { raw_value as f32 }) / 4096.0
            }));
            let tints = std::array::from_fn(|i| {
                let v = normal(ram, part, face, i as u32);
                let l = transform(&to_light, [v[0], v[1], v[2], 0.0]).map(|x| x.max(0.0));
                let c = transform(&colors, [l[0], l[1], l[2], 1.0]);
                [byte(c[0] * 128.0), byte(c[1] * 128.0), byte(c[2] * 128.0), byte(alphas[ids[i] as usize])]
            });
            let blend_value = n::<1>(ram, group + 0x10)[0];
            batch_value.sprites.push(Sprite { repeat: false, ..triangle(p, uv, tints, tex0, blend_value, false) });
        }
    }
    batch_value
}

// ---- Arcs (lightning): `opus_arcs_draw(list_value, effect, matrix, freeze)`, point or line-band arcs.
/// Present in more than 100 containers.
pub const SIGNATURE_ARCS: u64 = 0xf1a0_e001_e7be_03eb;
/// 09335: same drawing with measurement markers (`opus_arcs_draw_hooked`).
pub const SIGNATURE_ARCS_MARKS: u64 = 0xd19f_8473_df15_c31c;
/// The game's sine table (4096 steps per turn).
const TABLE_SINUS: u32 = 0x004f_4610;
/// Arc: { vector (radius x, height y, radius z, scale w), s16 phase, step, sweep, life, u32 colour, s8 appearance }.
const ARC_SIZE: u32 = 0x20;
const ARCS_MAX: u32 = 1024;
/// Thickness of a point or a line of the GS, in pixels of the game screen.
const TRAIT: f32 = 1.0;

/// One-pixel-wide band between two points of the homogeneous screen (a one-pixel square if `b` is absent).
fn trait_(a: (Homogeneous, [u8; 4]), b: Option<(Homogeneous, [u8; 4])>, blend_value: u8) -> Sprite {
    let shift_value = |p: Homogeneous, d: [f32; 2]| [p[0] + d[0] * p[3], p[1] + d[1] * p[3], p[2], p[3]];
    let (end_value, through) = match b {
        None => ((shift_value(a.0, [TRAIT, 0.0]), a.1), [0.0, TRAIT]),
        Some(b) => {
            let d = [b.0[0] / b.0[3] - a.0[0] / a.0[3], b.0[1] / b.0[3] - a.0[1] / a.0[3]];
            // Rather horizontal line: vertical thickness, otherwise horizontal (the GS line rule).
            (b, if d[0].abs() >= d[1].abs() { [0.0, TRAIT] } else { [TRAIT, 0.0] })
        }
    };
    Sprite { corners: [a.0, end_value.0, shift_value(a.0, through), shift_value(end_value.0, through)], uv: [[0.5; 2]; 4], colors: [a.1, end_value.1, a.1, end_value.1],
        repeat: false, tex0: module_particles::TEX0_POINT, anime: None, blend_value, emitter_value: 0, without_z: false, write_z: false, ident: 0, mist: Default::default() }
}

/// Arcs as the function is going to draw them (it advances appearance, life and phase: the game MUST run it).
/// Texture: `modules_points::image_point()`. `None` if the function is not the arcs one.
pub fn arcs(a: &Call, ram: &[u8]) -> Option<Vec<Sprite>> {
    let signature = module_particles::signature(ram, a.address_value);
    (signature == SIGNATURE_ARCS || signature == SIGNATURE_ARCS_MARKS).then(|| arcs_drawing(a, ram))
}

fn arcs_drawing(a: &Call, ram: &[u8]) -> Vec<Sprite> {
    let [list_value, effect, matrix, freeze, ..] = a.r;
    let to_screen = matrix_(ram, matrix);
    let (blend_value, fixed) = fixed_blend(n::<1>(ram, effect + 0xc2)[0], n::<1>(ram, effect + 0xc3)[0]);
    let sinus = |a: i32| f32_(ram, TABLE_SINUS + 4 * (a & 0x0fff) as u32);
    let mut output = Vec::new();
    for k in 0..u32_(ram, list_value).min(ARCS_MAX) {
        let e = list_value + 0x10 + ARC_SIZE * k;
        let field = |d: u32| u16_(ram, e + d) as i16 as i32;
        let (appearance, life) = (n::<1>(ram, e + 0x1c)[0] as i8 as i32, field(0x16));
        let mut alpha = if appearance != 0 { (8 - appearance) * 16 } else if life == 0 { continue } else if life < 16 { life * 8 } else { 128 };
        let mut phase = (field(0x10) + if freeze != 0 { 0 } else { field(0x12) }) & 0x0fff;
        let sweep = field(0x14);
        let segments = match sweep / 16 { d if d >= 64 => 32, d => d };
        let (angle_step, alpha_step) = if segments == 0 { (0, 0) } else { (sweep / segments, -(128 / segments)) };
        let [x, y, z, w] = vec4_(ram, e);
        let [r, g, b, _] = n::<4>(ram, e + 0x18);
        // `segments` vertices (a single point if zero); negative sweep: not met, ignored.
        if segments < 0 { continue; }
        let vertices: Vec<(Homogeneous, [u8; 4])> = (0..segments.max(1)).map(|_| {
            let p = transform(&to_screen, [sinus(phase) * x * w, y, sinus(phase + 1024) * z * w, 1.0]);
            let c = [r, g, b, fixed.unwrap_or(alpha as u8)];
            phase += angle_step;
            alpha = (alpha + alpha_step).max(0);
            (p, c)
        }).collect();
        if segments == 0 {
            if vertices[0].0[3] > 0.0 { output.push(trait_(vertices[0], None, blend_value)); }
        } else {
            output.extend(vertices.windows(2).filter(|s| s[0].0[3] > 0.0 && s[1].0[3] > 0.0).map(|s| trait_(s[0], Some(s[1]), blend_value)));
        }
    }
    output
}

#[cfg(test)]
mod trials {
    use super::*;

    const MDC: u32 = 0x0010_0000;
    const PART: u32 = 0x0011_0000;
    const OS: u32 = 0x0012_0000;
    const MODEL: u32 = 0x0013_0000;
    const SPHERES: u32 = 0x0014_0000;

    fn word_value(ram: &mut [u8], a: u32, v: u32) { ram[a as usize..a as usize + 4].copy_from_slice(&v.to_le_bytes()); }
    fn half_value(ram: &mut [u8], a: u32, v: u16) { ram[a as usize..a as usize + 2].copy_from_slice(&v.to_le_bytes()); }
    fn vector(ram: &mut [u8], a: u32, v: [f32; 4]) { for i in 0..4 { word_value(ram, a + 4 * i as u32, v[i].to_bits()); } }
    fn identity(ram: &mut [u8], a: u32) { for i in 0..4 { let mut l = [0.0; 4]; l[i] = 1.0; vector(ram, a + 16 * i as u32, l); } }

    /// One triangle (0,0) (0,10) (10,0) around the centre (2000, 2000); negative screen area.
    fn scene() -> Vec<u8> {
        let mut ram = vec![0u8; 0x0060_0000];
        for a in [OS, MODEL, CAMERA, MODEL + 0x40] { identity(&mut ram, a); }
        identity(&mut ram, SCREEN);
        vector(&mut ram, SCREEN + 48, [2000.0, 2000.0, 500.0, 1.0]);
        word_value(&mut ram, MDC + 4, 1);
        word_value(&mut ram, MDC + 0x10, PART);
        word_value(&mut ram, MDC + 0x14, OS);
        word_value(&mut ram, PART + 4, 0x100);
        word_value(&mut ram, PART + 8, 0x200);
        word_value(&mut ram, PART + 0x0c, 0x300);
        half_value(&mut ram, PART + 0x10, 1);
        half_value(&mut ram, PART + 0x12, 3);
        for (i, p) in [[0.0, 0.0], [0.0, 10.0], [10.0, 0.0]].iter().enumerate() { vector(&mut ram, PART + 0x200 + 16 * i as u32, [p[0], p[1], 0.0, 1.0]); }
        vector(&mut ram, PART + 0x300, [0.5, -0.5, 0.0, 0.0]);
        let group = PART + 0x100;
        ram[group as usize + 1] = TRIANGLES_KIND;
        half_value(&mut ram, group + 2, 1);
        ram[group as usize + 0x10] = 0x44;
        let face = group + 0x20;
        for i in 0..3 { half_value(&mut ram, face + 2 * i, i as u16); }
        half_value(&mut ram, face + 8, 0xf000);
        ram
    }

    #[test]
    fn uv_anime_positions_et_uv() {
        let ram = scene();
        let a = Call { address_value: 0, r: [0, MDC, MODEL, MODEL + 0x40, 0, 100, 0, 0], ..Default::default() };
        let registers = Registers { t0: 0x1234_5678_9abc, f12: 0.25, f13: 0.5 };
        let m = matter(SIGNATURE_UV, 0x42).unwrap();
        let s = uv_anime(&m, &a, &registers, &ram);
        assert_eq!(s.len(), 1);
        assert_eq!(s[0].corners[1], [2000.0, 2010.0, 600.0, 1.0]);
        assert_eq!(s[0].corners[2], [2010.0, 2000.0, 600.0, 1.0]);
        // (0.5 + 1) * 1.5 + 0.25 ; (-0.5 + 1) * 1.5 + 0.5
        assert_eq!(s[0].uv[0], [2.5, 1.25]);
        assert_eq!(s[0].colors[0], [0, 128, 128, 100]);
        assert_eq!((s[0].tex0, s[0].blend_value, s[0].write_z, s[0].repeat), (registers.t0, 0x42, true, true));
    }

    /// Container = ISO file - 28. Each signature must be found in these containers and nowhere else.
    #[test]
    fn signatures_in_modules_iso() {
        fn iso() -> String { std::env::var("FFX_ISO").unwrap_or_default() }
        let Ok(mut iso) = ffx_assets::iso::Iso::open_data(std::path::Path::new(&iso())) else { eprintln!("ISO missing: not checked"); return };
        let expected_value: [(u64, &[u32]); 6] = [(SIGNATURE_UV, &[9310, 9392, 9394]), (SIGNATURE_UV_09397, &[9397]), (SIGNATURE_UV_09716, &[9716]),
            (SIGNATURE_UV_09475, &[9475]), (SIGNATURE_INFLUENCE, &[9293, 9606]), (SIGNATURE_INFLUENCE_09397, &[9397])];
        let mut found_value = vec![Vec::new(); expected_value.len()];
        let (mut arcs_common, mut arcs_marks) = (Vec::new(), Vec::new());
        let mut ram = vec![0u8; 0x0200_0000];
        for index in 8900..10200.min(iso.inputs.len() as u32) {
            let e = iso.inputs[index as usize];
            if e.separator || e.disc_size == 0 || e.disc_size > 8 << 20 { continue; }
            let Ok(d) = iso.read_data(index) else { continue };
            if d.len() < 256 || d.len() > 0x40_0000 { continue; }
            ram[..d.len()].copy_from_slice(&d);
            // Function starts: `addiu sp, sp, -N`.
            for p in (0..d.len() - 192).step_by(4).filter(|&p| d[p + 2] == 0xbd && d[p + 3] == 0x27 && d[p + 1] & 0x80 != 0) {
                let s = module_particles::signature(&ram, p as u32);
                if s == SIGNATURE_ARCS { arcs_common.push(index - 28); }
                if s == SIGNATURE_ARCS_MARKS { arcs_marks.push(index - 28); }
                if let Some(k) = expected_value.iter().position(|a| a.0 == s) {
                    if s == SIGNATURE_UV { assert!(matter(s, u16_(&ram, p as u32 + INSTRUCTION_ALPHA)).is_some(), "constants {index}"); }
                    found_value[k].push(index - 28);
                }
            }
        }
        for (k, (_, modules)) in expected_value.iter().enumerate() { assert_eq!(found_value[k], modules.to_vec(), "signature {k}"); }
        assert_eq!(arcs_marks, [9335]);
        assert!(arcs_common.contains(&9044) && !arcs_common.contains(&9335));
        eprintln!("arcs : {} conteneurs {arcs_common:?}", arcs_common.len());
    }

    #[test]
    fn arcs_points_and_strip() {
        let mut ram = vec![0u8; 0x0060_0000];
        // Quarter turn: sine(0) = 0, sine(1024) = 1, sine(2048) = 0.
        word_value(&mut ram, TABLE_SINUS + 4 * 1024, 1.0f32.to_bits());
        identity(&mut ram, MODEL);
        ram[(OS + 0xc2) as usize] = 0x48;
        word_value(&mut ram, SPHERES, 2);
        // Arc 0: band of 2 vertices, quarter turn, life 8 -> alpha 64 then 0.
        let e = SPHERES + 0x10;
        vector(&mut ram, e, [10.0, 5.0, 20.0, 2.0]);
        half_value(&mut ram, e + 0x14, 2048);
        half_value(&mut ram, e + 0x16, 8);
        word_value(&mut ram, e + 0x18, 0x00302010);
        // Arc 1: death (life 0, no appearance step).
        let a = Call { address_value: 0, r: [SPHERES, OS, MODEL, 0, 0, 0, 0, 0], ..Default::default() };
        // sweep 2048 -> 32 segments (>= 64), 64 per step.
        assert_eq!(arcs_drawing(&a, &ram).len(), 31);
        half_value(&mut ram, e + 0x14, 32);
        let s = arcs_drawing(&a, &ram);
        assert_eq!(s.len(), 1);
        assert_eq!(s[0].corners[0], [0.0, 5.0, 40.0, 1.0]);
        assert_eq!(s[0].colors[0], [0x10, 0x20, 0x30, 64]);
        assert_eq!(s[0].colors[1], [0x10, 0x20, 0x30, 0]);
        assert_eq!(s[0].blend_value, 0x48);
        // FIX factor: same blend, FIX opacity.
        ram[(OS + 0xc2) as usize..(OS + 0xc4) as usize].copy_from_slice(&[0x68, 40]);
        let f = arcs_drawing(&a, &ram);
        assert_eq!((f[0].blend_value, f[0].colors[0][3], f[0].colors[1][3]), (0x48, 40, 40));
        half_value(&mut ram, e + 0x14, 0);
        let s = arcs_drawing(&a, &ram);
        assert_eq!(s.len(), 1);
        assert_eq!(s[0].corners[3], [1.0, 6.0, 40.0, 1.0]);
    }

    #[test]
    fn influence_clear_in_spheres() {
        let mut ram = scene();
        // A sphere of radius 4 on vertex 1: distance 0, background 4 < 5, alpha 128 * 0.2.
        vector(&mut ram, SPHERES, [0.0, 10.0, 0.0, 0.0]);
        word_value(&mut ram, SPHERES + 0x20, 4.0f32.to_bits());
        let a = Call { address_value: 0, r: [0, MDC, MODEL, MODEL + 0x40, MODEL, SPHERES, 1, 0], ..Default::default() };
        let batch_value = influence(false, &a, &ram, &mut TrackingMdc::default());
        assert_eq!(batch_value.sprites.len(), 1);
        let s = batch_value.sprites[0];
        assert_eq!(s.corners[1], [2000.0, 2010.0, 500.0, 1.0]);
        assert_eq!([s.colors[0][3], s.colors[1][3], s.colors[2][3]], [128, 25, 128]);
        assert_eq!(s.uv[0][0], 61440.0 / 4096.0);
        assert_eq!(influence(true, &a, &ram, &mut TrackingMdc::default()).sprites[0].uv[0][0], -1.0);
        assert_eq!(s.blend_value, 0x44);
        assert_eq!(opacity([0.0; 4], &[([0.0; 4], 6.0)]), 0.0);
    }
}
