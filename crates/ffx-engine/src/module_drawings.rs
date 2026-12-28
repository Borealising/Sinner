//! Drawing functions embedded in the battle modules (39 modules out of 419 send their own packets).
//!
//! Role: at the ENTRY of such a function, we READ its arguments and its meshes in RAM and return faces for the
//! `effects_value` layer. No packet is emitted or read back.
//! Recognition: signature of the code (the address changes from one module to another), see `modules_points::signature`.
//! Origin: ref/ffxdecomp overlays/draw_two_pass_mesh.inc.c and draw_three_pass_mesh.inc.c (Shiva 09206, 09630).
use crate::{map::Image, effects::{Homogeneous, Sprite, TEX0_SCREEN}, mdc::{self, TrackingMdc}, module_screens as screen, module_surroundings as env, module_blurs as blurs, module_blades as blades, module_meshes as meshes, module_particles::{self, Family}, module_extras as opus, module_others as rest, ripples};
use ffx_models::skin::{product, Mat4, IDENTITY};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Drawing {
    /// Sparks and orbits: the game's function goes on (it advances its particles).
    Points(Family),
    /// `mesh_draw_two_pass(_, mdc, model, rotation, lights, texture, alpha, alpha2, direction_value)`
    TwoPasses,
    /// `mesh_draw_three_pass(mesh, matrix, uv_refraction, alpha, blend_value, alpha_reflection)`
    ThreePasses,
    /// Blades, shards, grid, ribbons, animated meshes and arcs: rank in `BLADES`.
    Blade(usize),
    /// Shards stored in the sort table with the spells (`modules_eclats`).
    Glows,
    /// Haze of Karma's trail, also stored with the spells (`waves::mist_trail`).
    MistTrail,
    /// Full-screen drawings, over the 3D: rank in `SCREENS`.
    Screen(usize),
}

type DrawingBlade = (u64, fn(&Call, &mut [u8], &mut TrackingMdc) -> Batch);
static BLADES: &[DrawingBlade] = &[
    (blades::SIGNATURE_GLOWS, |a, r, _| blades::glows(a, [a.r64[4], a.r64[5]], [a.f[0], a.f[1]], r).into()),
    (blades::SIGNATURE_MESH_LIGHT, |a, r, s| blades::mesh_light(a, r, s)),
    (blades::SIGNATURE_PART_LIT, |a, r, s| blades::part_lit(a, r, s)),
    (blades::SIGNATURE_REFLECTION_BLADE, |a, r, _| blades::reflection_blade(a, [a.r64[6], tex0_du_module(r, a.address_value, 5).unwrap_or(0)], a.f[0], r).into()),
    (blades::SIGNATURE_GRID, |a, _, _| blades::grid_distorted(a, a.f[0]).into()),
    (blades::SIGNATURE_ENV_KOZUKA, |a, r, s| blades::env_kozuka(a, a.r64[4], r, s).into()),
    (blades::SIGNATURE_RIBBON, |a, r, _| blades::ribbon(a, r).into()),
    (blades::SIGNATURE_TWO_SCROLLINGS, |a, r, s| blades::two_scrollings(a, [a.r64[5], a.r64[6]], [a.f[0], a.f[1], a.f[2], a.f[3]], r, s).into()),
    (meshes::SIGNATURE_UV, uv_anime), (meshes::SIGNATURE_UV_09397, uv_anime), (meshes::SIGNATURE_UV_09716, uv_anime),
    (meshes::SIGNATURE_INFLUENCE, influence), (meshes::SIGNATURE_INFLUENCE_09397, influence),
    (meshes::SIGNATURE_ARCS, |a, r, _| meshes::arcs(a, r).unwrap_or_default().into()),
    (meshes::SIGNATURE_ARCS_MARKS, |a, r, _| meshes::arcs(a, r).unwrap_or_default().into()),
    (rest::SIGNATURE_DOUBLE_MODE, |a, r, _| rest::mesh_draw_read_dual_mode(a, r).into()),
    (rest::SIGNATURE_STRIP_HEIGHT, |a, r, s| rest::mesh_draw_height_band(a, r, s)),
    (rest::SIGNATURE_PIECES, |a, r, s| rest::opus_subdiv_mesh_draw(a, r, s)),
    (rest::SIGNATURE_PARTICLES_TRIANGLES, |a, r, _| rest::triangle_particles_update_draw(a, r).into()),
    (opus::SIGNATURE_REFLECTION, |a, r, s| opus::opus_md_draw_ref_fog(a, r, s)),
    (opus::SIGNATURE_REFLECTION_SIMPLE, |a, r, s| opus::opus_md_draw_ref_nofog(a, r, s)),
    (opus::SIGNATURE_FADE_HEIGHT, |a, r, s| opus::opus_md_draw_y_fade(a, r, s)),
    (opus::SIGNATURE_STRIP, |a, r, s| opus::opus_md_draw_band_fog(a, r, s)),
    (opus::SIGNATURE_SPLIT_UP, |a, r, s| opus::opus_md_draw_sorting_dissolve_fog(a, r, s)),
    (opus::SIGNATURE_VEIL_VISIT, |a, r, s| opus::ego_chr_ovr_visit(a, r, s)),
    (opus::SIGNATURE_VEIL_DRAWING, |a, r, s| opus::ego_chr_ovr_draw_mdc(a, r, s)),
    (env::SIGNATURE_ENV, |a, r, _| env::env_sorting(a, r).into()),
];
/// Functions that also advance their state: the game keeps running them.
const BLADES_ALIVE: [u64; 8] = [opus::SIGNATURE_STRIP, opus::SIGNATURE_SPLIT_UP, opus::SIGNATURE_VEIL_VISIT,
    blades::SIGNATURE_RIBBON, meshes::SIGNATURE_ARCS, meshes::SIGNATURE_ARCS_MARKS,
    rest::SIGNATURE_PIECES, rest::SIGNATURE_PARTICLES_TRIANGLES];

/// Updates the positions of the copied character (`mdc` in a1).
fn distort(a: &Call, ram: &mut [u8], tracking: &mut TrackingMdc) {
    let actor = u32_(ram, a.r[1]);
    if actor != 0 { mdc::envelope_complete(ram, actor, tracking); }
}
fn uv_anime(a: &Call, ram: &mut [u8], tracking: &mut TrackingMdc) -> Batch {
    distort(a, ram, tracking);
    meshes::mesh_uv_anime(a, &meshes::Registers { t0: a.r64[4], f12: a.f[0], f13: a.f[1] }, ram).unwrap_or_default().into()
}
fn influence(a: &Call, ram: &mut [u8], tracking: &mut TrackingMdc) -> Batch {
    distort(a, ram, tracking);
    meshes::mesh_influence(a, ram, tracking).unwrap_or_default()
}

/// (signature, the game may skip the function, drawing). A non-skippable function also holds counters.
type DrawingScreen = (u64, bool, fn(&Call, &[u8]) -> Vec<Sprite>);
static SCREENS: &[DrawingScreen] = &[
    (screen::SIGNATURE_ROLL, false, screen::real_slot_draw_real),
    (screen::SIGNATURE_SYMBOL, true, screen::real_slot_draw_symbol),
    (screen::SIGNATURE_SHADOW_ROLL, true, screen::real_slot_draw_real_shade),
    (screen::SIGNATURE_FRAME, true, screen::real_slot_draw_frame_border),
    (screen::SIGNATURE_VEIL_LIMIT, false, screen::effect_limit_overlay_draw),
    (screen::SIGNATURE_CAPTURE, true, screen::effect_framebuffer_capture),
    (screen::SIGNATURE_RESTORE, true, screen::effect_framebuffer_restore),
    (screen::SIGNATURE_SCAN_SHIFT, true, |a, r| screen::scan_dma_blend_fb_offset(a, &a.f, r)),
    (screen::SIGNATURE_SCAN_TINT, true, |a, r| screen::scan_dma_draw_tint_rect(a, &a.f, r)),
    (screen::SIGNATURE_SCAN_REDUCE, true, screen::scan_dma_capture_fb_half),
    (screen::SIGNATURE_SCAN_ENLARGE, true, |a, r| screen::scan_dma_blend_half_to_fb(a, &a.f, r)),
    (screen::SIGNATURE_LINES_WAVE, true, screen::opus_scanline_sprites_draw_wave),
    (screen::SIGNATURE_LINES_CUT, true, screen::opus_scanline_sprites_draw_split),
    (screen::SIGNATURE_WHITE_FADE, false, screen::mind_blast_white_fade_task),
    (screen::SIGNATURE_STRIPS_SHAKEN, false, screen::effect_draw_jittered_screen_strips),
    (screen::SIGNATURE_WHITE_LIGHTNING, false, screen::screen_overlay_draw_white_flash_cb),
    (rest::SIGNATURE_EDGE_SCREEN, false, rest::opus_screen_edge_draw),
    (blurs::SIGNATURE_ZOOM, false, blurs::zoom),
    (blurs::SIGNATURE_BLUR_POINT, false, blurs::blur_point),
    (blurs::SIGNATURE_BLUR_POINT_09086, false, blurs::blur_point),
    (blurs::SIGNATURE_FIXED_BLUR, false, blurs::fixed_blur),
    (blurs::SIGNATURE_BLUR_COUNT, false, blurs::blur_count),
    (blurs::SIGNATURE_FANS, false, blurs::fans),
    (blurs::SIGNATURE_SEISME, true, blurs::seisme),
    (blurs::SIGNATURE_BLUR_RADIUS, false, blurs::blur_radius),
    (blurs::SIGNATURE_FADE_OBLITERATION, true, blurs::fade_obliteration),
];

const SIGNATURE_TWO_PASSES: u64 = 0x9022767f194d0f09;
const SIGNATURE_THREE_PASSES: u64 = 0xd8988f61a63b16e2;

impl Drawing {
    /// True if the function only draws: the game may skip it.
    pub fn skippable(self) -> bool { match self { Drawing::Points(_) | Drawing::Glows | Drawing::MistTrail => false, Drawing::Screen(i) => SCREENS[i].1, Drawing::Blade(i) => !BLADES_ALIVE.contains(&BLADES[i].0), _ => true } }
    /// The game keeps the displayed image: the engine takes a snapshot of it.
    pub fn capture(self) -> bool { matches!(self, Drawing::Screen(i) if SCREENS[i].0 == screen::SIGNATURE_CAPTURE) }
    /// Draws after all the 3D and the effects (the white Game Over screen serves as background for its own).
    pub fn per_over(self) -> bool { match self { Drawing::Screen(i) => SCREENS[i].0 != screen::SIGNATURE_WHITE_LIGHTNING, Drawing::Blade(i) => BLADES[i].0 == blades::SIGNATURE_GRID, _ => false } }
    /// Wakka's rollers: placed on the overdrive window, a 2D drawing.
    pub fn on_window(self) -> bool {
        matches!(self, Drawing::Screen(i) if [screen::SIGNATURE_ROLL, screen::SIGNATURE_SYMBOL, screen::SIGNATURE_SHADOW_ROLL, screen::SIGNATURE_FRAME].contains(&SCREENS[i].0))
    }
}

/// Is the module function located at `address_value` taken over here? (To remember by address.)
pub fn recognize(ram: &[u8], address_value: u32) -> Option<Drawing> {
    let signature = module_particles::signature(ram, address_value);
    if let Some(i) = SCREENS.iter().position(|e| e.0 == signature) { return Some(Drawing::Screen(i)); }
    if let Some(i) = BLADES.iter().position(|e| e.0 == signature) { return Some(Drawing::Blade(i)); }
    match signature {
        SIGNATURE_TWO_PASSES => Some(Drawing::TwoPasses),
        crate::module_flashes::SIGNATURE => Some(Drawing::Glows),
        ripples::SIGNATURE_MIST_TRAIL => Some(Drawing::MistTrail),
        SIGNATURE_THREE_PASSES => Some(Drawing::ThreePasses),
        _ => module_particles::recognize(ram, address_value).map(Drawing::Points),
    }
}

/// Call: function address, registers a0-a3 and t0-t3, f12-f19, first words of the stack.
#[derive(Clone, Copy, Debug, Default)]
pub struct Call { pub address_value: u32, pub r: [u32; 8], pub stack: [u32; 4], pub f: [f32; 8], /** `r` on 64 bits (TEX0). */ pub r64: [u64; 8] }

/// Faces of the call and character textures not yet sent.
#[derive(Default)]
pub struct Batch { pub sprites: Vec<Sprite>, pub textures: Vec<(u64, Image)> }
impl From<Vec<Sprite>> for Batch { fn from(sprites: Vec<Sprite>) -> Batch { Batch { sprites, textures: Vec::new() } } }

// Matrices of the image (those copied by `effect_copy_screen_camera_mtx`) and light directions.
pub(crate) const CAMERA: u32 = 0x004f_3fd0;
pub(crate) const SCREEN: u32 = 0x004f_4010;
const OP_OEF2_A_GET: u32 = 0x002b_49a0;
pub(crate) const FACES_MAX: u32 = 8192;

pub(crate) fn n<const N: usize>(ram: &[u8], a: u32) -> [u8; N] {
    let o = crate::place(a);
    ram.get(o..o + N).map_or([0; N], |v| v.try_into().unwrap())
}
pub(crate) fn u16_(ram: &[u8], a: u32) -> u16 { u16::from_le_bytes(n(ram, a)) }
pub(crate) fn s16_(ram: &[u8], a: u32) -> f32 { i16::from_le_bytes(n(ram, a)) as f32 }
pub(crate) fn u32_(ram: &[u8], a: u32) -> u32 { u32::from_le_bytes(n(ram, a)) }
pub(crate) fn f32_(ram: &[u8], a: u32) -> f32 { f32::from_le_bytes(n(ram, a)) }
pub(crate) fn vec4_(ram: &[u8], a: u32) -> [f32; 4] { std::array::from_fn(|i| f32_(ram, a.wrapping_add(4 * i as u32))) }
pub(crate) fn matrix_(ram: &[u8], a: u32) -> Mat4 { std::array::from_fn(|i| vec4_(ram, a.wrapping_add(16 * i as u32))) }
pub(crate) fn transform(m: &Mat4, p: [f32; 4]) -> [f32; 4] { std::array::from_fn(|c| (0..4).map(|i| p[i] * m[i][c]).sum()) }
pub(crate) fn byte(v: f32) -> u8 { v.clamp(0.0, 255.0) as u8 }

/// ALPHA register whose factor is FIX (field C = 2, e.g. 0x64): the effects layer reads the opacity from the vertex,
/// so the same alpha blend of the vertex (0x64 -> 0x44) and FIX as opacity. Otherwise the blend does not change.
pub(crate) fn fixed_blend(alpha: u8, fixed: u8) -> (u8, Option<u8>) {
    if alpha & 0x30 == 0x20 { (alpha & !0x30, Some(fixed)) } else { (alpha, None) }
}

/// Addresses that a function's code loads: (constants `lui` + `addiu`, globals `lui` + `lw`), in order,
/// with the instruction; limited to the first `words_value` words.
pub(crate) fn loaded_addresses(ram: &[u8], function: u32, words_value: u32) -> Vec<(u32, bool, u32)> {
    let mut tops = [None::<u32>; 32];
    let mut output = Vec::new();
    for i in 0..words_value {
        let w = u32_(ram, function + 4 * i);
        let (rs, rt, bottom) = ((w >> 21 & 31) as usize, (w >> 16 & 31) as usize, w as i16 as i32 as u32);
        match w >> 26 {
            0x0f => tops[rt] = Some(w << 16),
            0x09 | 0x23 => {
                if let Some(h) = tops[rs] { output.push((i, w >> 26 == 0x23, h.wrapping_add(bottom))); }
                tops[rt] = None;
            }
            _ => {}
        }
    }
    output
}

/// TEX0 of image `rank` of the OEF2 directory that the function queries (`op_oef2_a_get(folder_value, 2, rank)`).
pub(crate) fn tex0_du_module(ram: &[u8], function: u32, rank: u32) -> Option<u64> {
    const WORDS: u32 = 700;
    let call = (0..WORDS).find(|&i| u32_(ram, function + 4 * i) == 3 << 26 | OP_OEF2_A_GET >> 2)?;
    let folder_value = loaded_addresses(ram, function, call + 2).into_iter().rev()
        .filter(|a| !a.1 && (0x01b0_0000..0x0200_0000).contains(&a.2)).map(|a| a.2)
        .find(|&r| (rank + 1..512).contains(&(u32_(ram, r + 68) & 0xffff)))?;
    let e = folder_value + u32_(ram, folder_value + 8) + 32 * rank;
    Some(u32_(ram, e) as u64 | (u32_(ram, e + 4) as u64) << 32)
}

/// Rank of the environment texture in the module's directory.
const RANK_REFLECTION: u32 = 14;

pub(crate) fn triangle(corners: [Homogeneous; 3], uv: [[f32; 2]; 3], colors: [[u8; 4]; 3], tex0: u64, blend_value: u8, without_z: bool) -> Sprite {
    Sprite { corners: [corners[0], corners[1], corners[2], corners[2]], uv: [uv[0], uv[1], uv[2], uv[2]], colors: [colors[0], colors[1], colors[2], colors[2]],
        repeat: false, tex0, anime: None, blend_value, emitter_value: 0, without_z, write_z: true, ident: 0, mist: Default::default() }
}

/// Faces of the call. `tracking`: textures and bones of the copied characters (shared with `mdc`).
pub fn note(drawing: Drawing, a: &Call, ram: &mut [u8], tracking: &mut TrackingMdc) -> Batch {
    match drawing {
        Drawing::Points(f) => Batch { sprites: module_particles::note(f, std::array::from_fn(|i| a.r[i]), ram), textures: Vec::new() },
        Drawing::Screen(i) => Batch { sprites: SCREENS[i].2(a, ram), textures: Vec::new() },
        Drawing::Blade(i) => BLADES[i].1(a, ram, tracking),
        // Notes with the spells, read at the end of the image.
        Drawing::Glows | Drawing::MistTrail => Batch::default(),
        Drawing::TwoPasses => two_passes(a, ram, tracking),
        Drawing::ThreePasses => Batch { sprites: three_passes(a, ram), textures: Vec::new() },
    }
}

/// Lit character model (alpha fade), then additive environment reflection, with depth written.
/// The game alternates the two layers per triangle; here all the alpha then all the additive (same image, the depth sorts it).
fn two_passes(a: &Call, ram: &mut [u8], tracking: &mut TrackingMdc) -> Batch {
    let mut batch_value = Batch::default();
    let [_, mdc, model, rotation, lights, texture, alpha, alpha_reflection] = a.r;
    let clockwise = a.stack[0] == 1;
    let actor = u32_(ram, mdc);
    if actor != 0 { mdc::envelope_complete(ram, actor, tracking); }
    let ram = &*ram;
    let screen = product(&matrix_(ram, CAMERA), &matrix_(ram, SCREEN));
    let (model, rotation, colors, texture) = (matrix_(ram, model), matrix_(ram, rotation), matrix_(ram, lights), matrix_(ram, texture));
    let directions = matrix_(ram, mdc::DIRECTIONS_LIGHT);
    let reflection = tex0_du_module(ram, a.address_value, RANK_REFLECTION);
    let mut reflections = Vec::new();
    for k in 0..(u16_(ram, mdc + 4) as u32).min(16) {
        let input = mdc + 0x10 + 16 * k;
        let (part, mat) = (u32_(ram, input), u32_(ram, input + 4));
        if part == 0 || mat == 0 { continue; }
        let locale = matrix_(ram, mat);
        let to_screen = product(&product(&locale, &model), &screen);
        let to_light = product(&product(&locale, &rotation), &directions);
        let (vertices, normals) = (part + u32_(ram, part + 8), part + u32_(ram, part + 0x0c));
        let (faces, count_value) = (u16_(ram, part + 0x10) as i16 as i32, u16_(ram, part + 0x12) as u32);
        let points: Vec<Homogeneous> = (0..count_value).map(|v| { let p = vec4_(ram, vertices + 16 * v); transform(&to_screen, [p[0], p[1], p[2], 1.0]) }).collect();
        let (mut group, mut rest) = (part + u32_(ram, part + 4), faces.min(FACES_MAX as i32));
        while rest > 0 {
            let count_item = u16_(ram, group + 2) as i16 as i32;
            if count_item <= 0 { break; }
            let (kind_value, mut face) = (n::<1>(ram, group + 1)[0], group + 0x20);
            let tex0 = u32_(ram, group + 8) as u64 | (u32_(ram, group + 12) as u64) << 32;
            let tex0 = if kind_value == 16 { mdc::texture_character(ram, actor, tex0, tracking, &mut batch_value.textures) } else { 0 };
            for _ in 0..if kind_value == 16 { count_item } else { 0 } {
                let f = face;
                face += 0x1c;
                let ids: [u32; 3] = std::array::from_fn(|i| u16_(ram, f + 2 * i as u32) as u32);
                if ids.iter().any(|&i| i >= count_value) { continue; }
                let p = ids.map(|i| points[i as usize]);
                if p.iter().any(|c| c[3] <= 0.0) { continue; }
                let e = p.map(|c| [c[0] / c[3], c[1] / c[3]]);
                let z = (e[1][0] - e[0][0]) * (e[2][1] - e[0][1]) - (e[1][1] - e[0][1]) * (e[2][0] - e[0][0]);
                if if clockwise { z > 0.0 } else { z < 0.0 } { continue; }
                let uv = std::array::from_fn(|i| std::array::from_fn(|c| s16_(ram, f + 8 + 4 * i as u32 + 2 * c as u32) / 4096.0));
                let normal: [[f32; 4]; 3] = std::array::from_fn(|i| { let v = vec4_(ram, normals + 16 * u16_(ram, f + 0x14 + 2 * i as u32) as u32); [v[0], v[1], v[2], 0.0] });
                let tints = normal.map(|v| {
                    let l = transform(&to_light, v).map(|x| x.max(0.0));
                    let c = transform(&colors, [l[0], l[1], l[2], 1.0]);
                    [byte(c[0] * 128.0), byte(c[1] * 128.0), byte(c[2] * 128.0), alpha.min(255) as u8]
                });
                batch_value.sprites.push(triangle(p, uv, tints, tex0, 0x44, false));
                if let (Some(t), true) = (reflection, alpha_reflection != 0) {
                    let uv = normal.map(|v| { let q = transform(&texture, v); [(q[0] + 1.0) * 0.5, (q[1] + 1.0) * 0.5] });
                    reflections.push(triangle(p, uv, [[128, 128, 128, alpha_reflection.min(255) as u8]; 3], t, 0x48, false));
                }
            }
            rest -= count_item;
            group += 0x20 + 0x1c * count_item as u32;
        }
    }
    if alpha == 0 { batch_value.sprites.clear(); }
    batch_value.sprites.extend(reflections);
    batch_value
}

/// `sceVu0RotMatrix`: rotations Z, then Y, then X.
pub(crate) fn rotation(v: [f32; 4]) -> Mat4 {
    let turn = |a: usize, b: usize, angle: f32| { let (s, c) = angle.sin_cos(); let mut m = IDENTITY; m[a][a] = c; m[a][b] = s; m[b][a] = -s; m[b][b] = c; m };
    product(&product(&turn(0, 1, v[2]), &turn(2, 0, v[1])), &turn(1, 2, v[0]))
}

/// Crystal: refracted screen (opaque), own texture and additive environment reflection, in triangle order
/// (the game does not test the depth).
fn three_passes(a: &Call, ram: &[u8]) -> Vec<Sprite> {
    const FACE_SIZE: u32 = 40;
    let [mesh, matrix, uv_refraction, alpha, blend_value, alpha_reflection, ..] = a.r;
    let mut output = Vec::new();
    // The game's CLAMP: 0 (repeat) if flag 4 of the mesh is set, 5 (clamp) otherwise. The UVs of the statue go from 1 to 2.
    let repeat = u32_(ram, mesh) & 4 != 0;
    let to_screen = matrix_(ram, matrix);
    // Reflection angles: `g_scene_work->mesh.rotation.reflection`, 16 bytes after `rotation.axis` (the only offset of this
    // order in the code: 0xa00 for 09206, 0x9a0 for 09630).
    let loaded = loaded_addresses(ram, a.address_value, 200);
    let angles = loaded.iter().find(|c| c.1 && (0x01b0_0000..0x01c0_0000).contains(&c.2)).and_then(|c| {
        let offset = (0..200).map(|i| u32_(ram, a.address_value + 4 * i)).find(|w| w >> 26 == 9 && matches!(w & 0xffff, 0x0a00 | 0x09a0))? & 0xffff;
        Some(vec4_(ram, u32_(ram, c.2) + offset + 0x10))
    }).unwrap_or_default();
    let mut view_value = matrix_(ram, CAMERA);
    view_value[3] = [0.0, 0.0, 0.0, 1.0];
    let reflection = tex0_du_module(ram, a.address_value, RANK_REFLECTION);
    let surroundings = product(&view_value, &rotation(angles));
    let (positions, normals) = (mesh + u32_(ram, mesh + 8), mesh + u32_(ram, mesh + 0x0c));
    let three = |t: u32, i: u32| -> [f32; 3] { std::array::from_fn(|c| s16_(ram, t + 6 * i + 2 * c as u32)) };
    let (mut group, mut rest, mut corner) = (mesh + u32_(ram, mesh + 4), u16_(ram, mesh + 0x10) as i16 as i32, 0u32);
    while rest > 0 {
        let count_item = u16_(ram, group + 2) as i16 as i32;
        if count_item <= 0 { break; }
        let tex0 = u32_(ram, group + 8) as u64 | (u32_(ram, group + 12) as u64) << 32;
        if n::<1>(ram, group + 1)[0] == 3 {
            for j in 0..count_item as u32 {
                let f = group + 16 + FACE_SIZE * j;
                let p: [Homogeneous; 3] = std::array::from_fn(|i| { let v = three(positions, u16_(ram, f + 12 + 2 * i as u32) as u32); transform(&to_screen, [v[0], v[1], v[2], 1.0]) });
                let screen = std::array::from_fn(|i| { let e = uv_refraction + 16 * (corner + i as u32); [f32_(ram, e), f32_(ram, e + 4)] });
                corner += 3;
                if p.iter().any(|c| c[3] <= 0.0) { continue; }
                let color_value: [[u8; 4]; 3] = std::array::from_fn(|i| n(ram, f + 4 * i as u32));
                let uv = std::array::from_fn(|i| std::array::from_fn(|c| s16_(ram, f + 20 + 4 * i as u32 + 2 * c as u32) / 4096.0));
                let with_value = |alpha: [u32; 3]| std::array::from_fn(|i| [color_value[i][0], color_value[i][1], color_value[i][2], alpha[i].min(255) as u8]);
                output.push(triangle(p, screen, with_value([blend_value; 3]), TEX0_SCREEN, 0x64, true));
                output.push(Sprite { repeat, ..triangle(p, uv, with_value(color_value.map(|c| c[3] as u32 * alpha / 128)), tex0, 0x48, true) });
                if let Some(t) = reflection {
                    let uv = std::array::from_fn(|i| {
                        let v = three(normals, u16_(ram, f + 32 + 2 * i as u32) as u32).map(|x| x / 4096.0);
                        let q = transform(&surroundings, [v[0], v[1], v[2], 0.0]);
                        [(q[0] + 1.0) * 0.5, (q[1] + 1.0) * 0.5]
                    });
                    output.push(triangle(p, uv, with_value([alpha_reflection; 3]), t, 0x48, true));
                }
            }
        }
        rest -= count_item;
        group += 16 + FACE_SIZE * count_item as u32;
    }
    output
}

#[cfg(test)]
mod trials {
    use super::*;

    #[test]
    fn blend_a_fixed_factor() {
        assert_eq!(fixed_blend(0x64, 90), (0x44, Some(90)));
        assert_eq!(fixed_blend(0x68, 90), (0x48, Some(90)));
        assert_eq!(fixed_blend(0x62, 90), (0x42, Some(90)));
        assert_eq!(fixed_blend(0x44, 90), (0x44, None));
        assert_eq!(fixed_blend(0x48, 90), (0x48, None));
    }

    /// Shiva statue: mesh flag 4, repeated texture.
    #[test]
    fn three_passes_texture_repeated() {
        const M: u32 = 0x0010_0000;
        let mut ram = vec![0u8; 0x0060_0000];
        let mut word_value = |a: u32, v: u32| ram[a as usize..a as usize + 4].copy_from_slice(&v.to_le_bytes());
        for i in 0..4 { word_value(M + 0x1000 + 20 * i, 1.0f32.to_bits()); }
        for (o, v) in [(0, 4), (4, 0x20), (8, 0x100), (0x0c, 0x140), (0x10, 1)] { word_value(M + o, v); }
        // Group of kind 3, one face; TEX0 0x1234.
        word_value(M + 0x20, 1 << 16 | 3 << 8);
        word_value(M + 0x28, 0x1234);
        word_value(M + 0x30, 128 << 24);
        let a = Call { address_value: 0, r: [M, M + 0x1000, M + 0x2000, 64, 128, 0, 0, 0], ..Default::default() };
        let s = three_passes(&a, &ram);
        assert_eq!(s.len(), 2);
        assert_eq!((s[0].tex0, s[0].repeat), (TEX0_SCREEN, false));
        assert_eq!((s[1].tex0, s[1].repeat, s[1].colors[0][3]), (0x1234, true, 64));
        ram[M as usize] = 0;
        assert!(!three_passes(&a, &ram)[1].repeat);
    }
}
