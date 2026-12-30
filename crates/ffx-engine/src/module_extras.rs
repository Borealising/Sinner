//! Model drawings of the "Opus" engine (battle modules), ref/ffxdecomp overlays/p1_md_*.inc.c (written to
//! group11/09044) and p1_md_vu0.h. A function of the module draws ONE OMD part (triangles): at its ENTRY we read the
//! model (a0), the request `OpMdDrawReq` (a1, matrices already composed by the caller) and its arguments, and return the
//! faces. No packet is emitted or read back, nothing is written. Not taken over: the GS fog.
//! `EgoChrOvr` (group11/09341 and 09470, chr_vu0.h): the character is drawn again under a rising veil.
use crate::{effects::{Homogeneous, Sprite}, mdc::{self, TrackingMdc}, module_others::texture_actor,
    module_drawings::{loaded_addresses, matrix_, n, s16_, f32_, transform, u16_, u32_, vec4_, byte, triangle, Call, Batch, FACES_MAX}};
use ffx_models::skin::product;
use crate::map::Image;
use ffx_assets::texture::palette_from_bytes;

/// `opus_md_draw_ref_fog`: lit reflection.
pub const SIGNATURE_REFLECTION: u64 = 0xe46baa9c5416731a;
/// `opus_md_draw_ref_nofog`: unlit reflection.
pub const SIGNATURE_REFLECTION_SIMPLE: u64 = 0x02841adf3ddf0371;
/// `opus_md_draw_y_fade`: model fading out under a height.
pub const SIGNATURE_FADE_HEIGHT: u64 = 0x78367ae0007c24dd;
/// `opus_md_draw_band_fog`: model faded beyond a height and a distance.
pub const SIGNATURE_STRIP: u64 = 0x93dacf01e6fca5c5;
/// `opus_md_draw_sorting_dissolve_fog`: model that breaks into pieces.
pub const SIGNATURE_SPLIT_UP: u64 = 0x6363ae993de9d3de;

// OmdH.
const OMD_FLAGS: u32 = 0;
const OMD_REPEAT: u32 = 4;
const OMD_PRIMITIVES: u32 = 4;
const OMD_POSITIONS: u32 = 8;
const OMD_NORMALS: u32 = 0x0c;
const OMD_COUNT_VERTICES: u32 = 0x12;
const OMD_COUNT_NORMALS: u32 = 0x14;
const OMD_ALPHA: u32 = 0x16;
const OMD_LIST_NORMALS: u32 = 0x1c;
const TRIANGLES_GROUP: u8 = 0x10;
const GROUP_SIZE: u32 = 0x20;
const TRIANGLE_SIZE: u32 = 0x1c;
const VERTICES_MAX: u32 = 0x8000;
// OpMdDrawReq (include/ffx/model_draw_types.h).
const REQ_FLAGS: u32 = 0;
const REQ_ALPHA: u32 = 0x08;
const REQ_OFFSET_TEXTURE: u32 = 0x0c;
const REQ_OFFSET_PALETTE: u32 = 0x0e;
const REQ_UV: u32 = 0x10;
const REQ_COLOR: u32 = 0x18;
const REQ_SPECULAR: u32 = 0x1c;
const REQ_MATRIX: u32 = 0x20;
const REQ_COLORS_LIGHT: u32 = 0x24;
const REQ_POSITIONS_LIGHT: u32 = 0x28;
const REQ_LOCALE: u32 = 0x2c;
const REQ_VERTICES: u32 = 0x38;
const REQ_NORMALS: u32 = 0x3c;
const REQ_LEVEL_BASE: u32 = 0x4c;
const REQ_LEVEL_LIGHT: u32 = 0x4d;
const REJECTION_FACES: u32 = 0x10;
/// The request asks to write the depth (`op_md_spr_init`: ZBUF of `g_OpMdGsEnvPacket` instead of the default state).
const WRITE_DEPTH: u32 = 8;
/// `g_OpClipBounds` + 0x30: centre (w = half-depth), then inner and outer half-widths in w.
const BOUNDS_DRAWING: u32 = 0x004f_43d0;
/// The reflection is advanced towards the camera (0x4000 in z 28.4).
const ADVANCE_REFLECTION: f32 = 1024.0;
/// Slope of the two fades (`f1 = 0.05`), per unit beyond the limit or per unit of model size.
const SLOPE_FADE: f32 = 0.05;
// `opus_tri_fade_pool`: table of the pieces per face (s16: >= 0 piece, -1 whole face, -2 face removed).
const PIECES_INDEX: u32 = 0x0c;
const PIECES_TABLE: u32 = 0x30;
const PIECE_SIZE: u32 = 0x60;
const PIECE_ALPHA: u32 = 0x5e;
const FACE_REMOVED: f32 = -2.0;

#[derive(Clone, Copy, PartialEq)]
enum Mode { Reflection { light_value: bool }, FadeHeight, Strip, SplitUp }

/// `opus_md_draw_ref_fog(omd, req, node_value, _, image)`: NOT required for the rest (it only sets a model flag).
pub fn opus_md_draw_ref_fog(a: &Call, ram: &[u8], tracking: &mut TrackingMdc) -> Batch { draw_value(Mode::Reflection { light_value: true }, a, ram, tracking) }
/// `opus_md_draw_ref_nofog`: same arguments.
pub fn opus_md_draw_ref_nofog(a: &Call, ram: &[u8], tracking: &mut TrackingMdc) -> Batch { draw_value(Mode::Reflection { light_value: false }, a, ram, tracking) }
/// `opus_md_draw_y_fade(omd, req, node_value, other_value, bounds)`.
pub fn opus_md_draw_y_fade(a: &Call, ram: &[u8], tracking: &mut TrackingMdc) -> Batch { draw_value(Mode::FadeHeight, a, ram, tracking) }
/// `opus_md_draw_band_fog(omd, req, node_value, object, matrix)`: its return is read back, the game keeps running it.
pub fn opus_md_draw_band_fog(a: &Call, ram: &[u8], tracking: &mut TrackingMdc) -> Batch { draw_value(Mode::Strip, a, ram, tracking) }
/// `opus_md_draw_sorting_dissolve_fog(omd, req, node_value, other_value, pieces, face)`: same remark (returns the next face).
pub fn opus_md_draw_sorting_dissolve_fog(a: &Call, ram: &[u8], tracking: &mut TrackingMdc) -> Batch { draw_value(Mode::SplitUp, a, ram, tracking) }

/// Four point lights (weight in w, attenuation as 1 / distance) on the world normal `nm` at point `p`.
pub(crate) fn point_value(nm: [f32; 3], p: [f32; 4], positions: &[[f32; 4]; 4], colors: &[[f32; 4]; 4]) -> [f32; 3] {
    let mut l = [0f32; 3];
    for (position, color_value) in positions.iter().zip(colors) {
        let d: [f32; 3] = std::array::from_fn(|i| position[i] - p[i]);
        let square: f32 = d.iter().map(|v| v * v).sum();
        if square <= 0.0 { continue; }
        let v = ((nm[0] * d[0] + nm[1] * d[1] + nm[2] * d[2]) * position[3] / square).max(0.0);
        for c in 0..3 { l[c] += color_value[c] * v; }
    }
    l.map(|v| v.max(0.0))
}

/// 1 up to the limit, then down to 0 (`p1MdWeight`).
fn weight(v: f32, limit_value: f32) -> f32 { if v <= limit_value { 1.0 } else { (1.0 + (limit_value - v) * SLOPE_FADE).max(0.0) } }

/// Face not drawn by the game (`opMdOutside`): entirely off the screen, or overflowing the outer area.
fn outside_drawing(p: &[Homogeneous; 3], bounds: &[[f32; 4]; 3]) -> bool {
    if p.iter().any(|c| c[3] <= 0.0) { return true; }
    let extent = |k: usize| p.iter().map(|c| c[k] / c[3] - bounds[0][k]).fold((f32::MAX, f32::MIN), |(a, b), v| (a.min(v), b.max(v)));
    let (inside_value, outside, background) = (bounds[1][3].abs(), bounds[2][3].abs(), bounds[0][3].abs());
    let (z0, z1) = extent(2);
    (0..2).any(|k| { let (a, b) = extent(k); let inside_value = if k == 0 { inside_value / crate::tighten() } else { inside_value / crate::vertical() }; b < -inside_value || a > inside_value || b > outside || a < -outside }) || z1 < -background || z0 > background
}

fn draw_value(mode: Mode, a: &Call, ram: &[u8], tracking: &mut TrackingMdc) -> Batch {
    let [omd, req, node_value, other_value, extra, first_face, ..] = a.r;
    let mut batch_value = Batch::default();
    let pointer = |field: u32| u32_(ram, req + field);
    let zero_matrix = |p: u32| if p == 0 { [[0.0; 4]; 4] } else { matrix_(ram, p) };
    if pointer(REQ_MATRIX) == 0 || pointer(REQ_LOCALE) == 0 { return batch_value; }
    let screen = matrix_(ram, pointer(REQ_MATRIX));
    let locale = matrix_(ram, pointer(REQ_LOCALE));
    let table = |field: u32, clean: u32| match (mode, pointer(field)) {
        // The fade by height imposes the model's tables.
        (Mode::FadeHeight, _) | (_, 0) => omd.wrapping_add(u32_(ram, omd + clean)),
        (_, t) => t,
    };
    let (vertices, normals) = (table(REQ_VERTICES, OMD_POSITIONS), table(REQ_NORMALS, OMD_NORMALS));
    let vertices_count = (u16_(ram, omd + OMD_COUNT_VERTICES) as u32).min(VERTICES_MAX);
    let normals_count = (u16_(ram, omd + OMD_COUNT_NORMALS) as u32).min(VERTICES_MAX);
    let reflection = matches!(mode, Mode::Reflection { .. });
    let light_value = mode != (Mode::Reflection { light_value: false });

    let points: Vec<[f32; 4]> = (0..vertices_count).map(|v| { let p = vec4_(ram, vertices + 16 * v); [p[0], p[1], p[2], 1.0] }).collect();
    let screens: Vec<Homogeneous> = points.iter().map(|&p| transform(&screen, p)).collect();
    let bounds: [[f32; 4]; 3] = std::array::from_fn(|i| vec4_(ram, BOUNDS_DRAWING + 16 * i as u32));
    let worlds: Vec<[f32; 4]> = points.iter().map(|&p| transform(&locale, p)).collect();
    let normal = |i: u32| { let v = vec4_(ram, normals + 16 * i); [v[0], v[1], v[2]] };
    // Normal indices of each vertex (vna); without a list, one normal per vertex, in order.
    let lists: Vec<Vec<u32>> = {
        let vna = u32_(ram, omd + OMD_LIST_NORMALS);
        let mut list_value = omd.wrapping_add(vna).wrapping_add(0x10);
        let mut read_data = || { let v = u16_(ram, list_value) as u32; list_value += 2; v };
        (0..vertices_count).map(|v| if vna == 0 { vec![v] } else { let c = read_data().min(64); (0..c).map(|_| read_data()).collect() }).collect()
    };
    let frame_of_reference = mdc::axes(&locale);

    // Light of each normal.
    let base_level = n::<1>(ram, req + REQ_LEVEL_BASE)[0] as f32 / 128.0;
    let mut lights = vec![[1.0f32; 3]; if light_value { normals_count as usize } else { 0 }];
    if light_value {
        let colors = zero_matrix(pointer(REQ_COLORS_LIGHT));
        let positions = zero_matrix(pointer(REQ_POSITIONS_LIGHT));
        let directions: [[f32; 4]; 4] = std::array::from_fn(|i| if i < 3 {
            let d = vec4_(ram, mdc::DIRECTIONS_GLOBAL + 16 * i as u32);
            [-d[0], -d[1], -d[2], 1.0]
        } else { [0.0; 4] });
        let tints: [[f32; 4]; 4] = std::array::from_fn(|i| if i < 3 { vec4_(ram, mdc::GLOBAL_COLORS + 16 * i as u32) } else { [0.0; 4] });
        if mode == Mode::Strip {
            // `op_md_normal_light4_plus_ffx`: the request's positions are directions here.
            for (i, l) in lights.iter_mut().enumerate() {
                let nm = mdc::turn(&frame_of_reference, normal(i as u32));
                let (p, g) = (mdc::light_value(nm, &positions, &colors), mdc::light_value(nm, &directions, &tints));
                *l = std::array::from_fn(|c| (p[c] + g[c]) * base_level);
            }
        } else {
            let level_value = n::<1>(ram, req + REQ_LEVEL_LIGHT)[0] as f32 / 128.0;
            for (v, list_value) in lists.iter().enumerate() {
                for &i in list_value {
                    let nm = mdc::turn(&frame_of_reference, normal(i));
                    let (p, g) = (point_value(nm, worlds[v], &positions, &colors), mdc::light_value(nm, &directions, &tints));
                    if let Some(l) = lights.get_mut(i as usize) { *l = std::array::from_fn(|c| p[c] * level_value + g[c] * base_level); }
                }
            }
        }
    }

    // Added colour: that of the request, mixed with the ambient (except for the unlit reflection).
    // `op_ffxambient_to_omdambient`: the colour (0..1) x 256, capped at 255.
    let ambient = vec4_(ram, mdc::GLOBAL_AMBIENT);
    let addition: [f32; 4] = std::array::from_fn(|i| {
        let s = n::<1>(ram, req + REQ_SPECULAR + i as u32)[0] as f32;
        let amb = if i < 3 { (ambient[i] * 256.0).clamp(0.0, 255.0).floor() } else { 0.0 };
        if light_value { s * (1.0 - base_level) + amb * base_level } else { s }
    });
    let tint: [f32; 4] = std::array::from_fn(|i| n::<1>(ram, req + REQ_COLOR + i as u32)[0] as f32 / 128.0);

    // Kept share of each vertex (fades).
    let parts: Vec<f32> = match mode {
        Mode::FadeHeight => {
            let (bottom, top_value) = (f32_(ram, extra + 4), f32_(ram, extra + 0x14));
            let center = top_value - (top_value - bottom) * f32_(ram, other_value + 0x44) / 256.0;
            let slope = (top_value - bottom) * SLOPE_FADE;
            worlds.iter().map(|p| if p[1] <= center { (1.0 + (p[1] - center) * slope).max(0.0) } else { 1.0 }).collect()
        }
        Mode::Strip => {
            let (height_value, distance) = (f32_(ram, other_value + 0x94), f32_(ram, other_value + 0x98));
            worlds.iter().map(|p| weight(p[1], height_value) * weight(p[2], distance)).collect()
        }
        _ => Vec::new(),
    };

    // Reflection: one coordinate per normal, offset by the position of the vertex carrying it (`op_md_ref_uv_make`).
    let uv_reflection: Vec<[f32; 2]> = if !reflection { Vec::new() } else {
        let scale_value = ((f32_(ram, node_value + 0x3c) * 16.0) as i32) as f32 / 4096.0;
        let size_value = [n::<1>(ram, extra + 0x0a)[0], n::<1>(ram, extra + 0x0b)[0]].map(|d| ((d as i32) << 4).max(1));
        let mut uv = vec![[0.0f32; 2]; normals_count as usize];
        for (v, list_value) in lists.iter().enumerate() {
            let p = points[v];
            let q = mdc::turn(&frame_of_reference, [p[0] * scale_value, p[1] * scale_value, p[2] * scale_value]);
            let offset: [f32; 2] = std::array::from_fn(|i| (((q[i] + 1_048_576.0) as i32 % size_value[i]) * (0x1000 / size_value[i])) as f32 / 4096.0);
            for &i in list_value {
                let r = mdc::turn(&frame_of_reference, normal(i));
                if let Some(c) = uv.get_mut(i as usize) { *c = [(r[0] + 3.0) * 0.5 + offset[0], (r[1] + 3.0) * 0.5 + offset[1]]; }
            }
        }
        uv
    };

    let flags_value = u32_(ram, req + REQ_FLAGS);
    // The fade by height always writes the depth (`p1_md_3078.inc.c`: `env->q30`).
    let write_z = mode == Mode::FadeHeight || flags_value & WRITE_DEPTH != 0;
    let blend_value = if u16_(ram, req + REQ_ALPHA) != 0 { n::<1>(ram, req + REQ_ALPHA)[0] } else { n::<1>(ram, omd + OMD_ALPHA)[0] };
    let repeat = match mode {
        Mode::Reflection { .. } | Mode::Strip => true,
        Mode::FadeHeight => false,
        Mode::SplitUp => u32_(ram, omd + OMD_FLAGS) & OMD_REPEAT != 0,
    };
    let scroll: [f32; 2] = if mode == Mode::Strip { [0.0; 2] } else {
        std::array::from_fn(|i| u32_(ram, req + REQ_UV + 4 * i as u32) as i32 as f32 / 65536.0)
    };
    let mut face_current = first_face;
    let mut actor = None;
    let mut group = omd.wrapping_add(u32_(ram, omd + OMD_PRIMITIVES));
    while n::<1>(ram, group + 1)[0] == TRIANGLES_GROUP {
        let faces = u16_(ram, group + 2) as u32;
        if faces == 0 || faces > FACES_MAX || batch_value.sprites.len() > FACES_MAX as usize { break; }
        let tex0 = if reflection {
            u32_(ram, extra) as u64 | (u32_(ram, extra + 4) as u64) << 32
        } else {
            let shift_value = mode != Mode::Strip;
            let bottom = u32_(ram, group + 8).wrapping_add(if shift_value { u16_(ram, req + REQ_OFFSET_TEXTURE) as u32 } else { 0 });
            let top_value = u32_(ram, group + 12).wrapping_add(if shift_value { (u16_(ram, req + REQ_OFFSET_PALETTE) as u32) << 5 } else { 0 });
            let tex0 = bottom as u64 | (top_value as u64) << 32;
            // Character texture: decoded once; otherwise an effect texture, designated by its TEX0.
            match *actor.get_or_insert_with(|| texture_actor(ram, tex0)) {
                Some(c) => mdc::texture_character(ram, c, tex0, tracking, &mut batch_value.textures),
                None => tex0,
            }
        };
        let size_value = [26, 30].map(|d| (1u32 << ((tex0 >> d) & 15)) as f32);
        // Stays signed, like `opMdScroll`: a negative scroll stays negative (visible when the texture is clamped).
        let slide: [f32; 2] = std::array::from_fn(|i| (scroll[i] % size_value[i]) / size_value[i]);
        // Colour of the group, except reflection and band which start from 128.
        let base: [f32; 4] = std::array::from_fn(|i| if reflection || mode == Mode::Strip { 128.0 } else { n::<1>(ram, group + 4 + i as u32)[0] as f32 });
        for f in 0..faces {
            let face = group + GROUP_SIZE + TRIANGLE_SIZE * f;
            // Detached piece: its opacity replaces that of the request, and the face is no longer rejected from behind.
            let mut opacity = None;
            if mode == Mode::SplitUp {
                let index = s16_(ram, u32_(ram, extra + PIECES_INDEX).wrapping_add(2 * face_current));
                face_current = face_current.wrapping_add(1);
                if index == FACE_REMOVED { continue; }
                if index >= 0.0 {
                    opacity = Some(u16_(ram, extra + PIECES_TABLE + PIECE_SIZE * index as u32 + PIECE_ALPHA) as f32 / 4096.0);
                }
            }
            let ids: [u32; 3] = std::array::from_fn(|i| u16_(ram, face + 2 * i as u32) as u32);
            if ids.iter().any(|&v| v >= vertices_count) { continue; }
            let p = ids.map(|v| screens[v as usize]);
            if outside_drawing(&p, &bounds) { continue; }
            if flags_value & REJECTION_FACES != 0 && opacity.is_none() {
                let e = p.map(|c| [c[0] / c[3], c[1] / c[3]]);
                if (e[0][0] - e[1][0]) * (e[2][1] - e[1][1]) - (e[2][0] - e[1][0]) * (e[0][1] - e[1][1]) <= 0.0 { continue; }
            }
            // The reflection is advanced only after the sorting of the faces off the screen.
            let p: [Homogeneous; 3] = if reflection { p.map(|c| [c[0], c[1], c[2] + ADVANCE_REFLECTION * c[3], c[3]]) } else { p };
            let ni: [u32; 3] = std::array::from_fn(|i| u16_(ram, face + 0x14 + 2 * i as u32) as u32);
            let uv: [[f32; 2]; 3] = std::array::from_fn(|i| {
                let raw_value = if reflection {
                    uv_reflection.get(ni[i] as usize).copied().unwrap_or_default()
                } else {
                    [0, 2].map(|d| s16_(ram, face + 8 + 4 * i as u32 + d) / 4096.0)
                };
                std::array::from_fn(|c| raw_value[c] + slide[c])
            });
            let colors: [[u8; 4]; 3] = std::array::from_fn(|i| {
                let light = lights.get(ni[i] as usize).copied().unwrap_or([1.0; 3]);
                let part = parts.get(ids[i] as usize).copied();
                std::array::from_fn(|c| {
                    let scale_value = match opacity { Some(o) if c == 3 => o, _ => tint[c] };
                    let v = base[c] * if c < 3 { light[c] } else { 1.0 } * scale_value + addition[c];
                    match part {
                        Some(part) => byte(v * part),
                        None => byte(if c == 3 { v.max(1.0) } else { v }),
                    }
                })
            });
            if colors.iter().all(|c| c[3] == 0) { continue; }
            batch_value.sprites.push(Sprite { repeat, write_z, ..triangle(p, uv, colors, tex0, blend_value, false) });
        }
        group += GROUP_SIZE + TRIANGLE_SIZE * faces;
    }
    // Without depth written: from the farthest face to the nearest. Otherwise the game's order, which the depth settles.
    let far = |s: &Sprite| s.corners[0][3] + s.corners[1][3] + s.corners[2][3];
    if !write_z { batch_value.sprites.sort_by(|x, y| far(y).total_cmp(&far(x))); }
    batch_value
}

// ---- EgoChrOvr: character redrawn, with a veil above a height ----

/// `EgoChrOvr_visit` of module 09341 (embedded drawing).
pub const SIGNATURE_VEIL_VISIT: u64 = 0xfdca024389c6f4b1;
/// `EgoChrOvr_draw_mdc` of module 09470.
pub const SIGNATURE_VEIL_DRAWING: u64 = 0x7449bdbca09e4e35;

// `ChrDrawCtx` (overlays/chr_vu0.h).
const CTX_TEX0_VEIL: u32 = 0x08;
const CTX_COLORS: u32 = 0x10;
const CTX_DIRECTIONS: u32 = 0x14;
const CTX_TINT: u32 = 0x30;
const CTX_MATRIX: u32 = 0x44;
const CTX_MODEL: u32 = 0x48;
const CTX_SCALE: u32 = 0x4c;
const CTX_START: u32 = 0x50;
const CTX_END: u32 = 0x54;
// `EgoChrOvr` (group11/09341/ovl_09341_2b28.c).
const OVR_BUFFER: u32 = 0x1a;
const OVR_TEX0: u32 = 0x80;
const OVR_OWNER: u32 = 0x88;
const OVR_FRAME_OF_REFERENCE: u32 = 0x8c;
const OVR_MODEL: u32 = 0x90;
const OVR_HEIGHT: u32 = 0x94;
const OVR_FADE: u32 = 0x98;
const OVR_BUT: u32 = 0x9c;
const OVR_SPEED: u32 = 0xa0;
const OVR_FLAGS: u32 = 0xb4;
const OVR_DURATION: u32 = 0xba;
const OVR_MOUNT: u16 = 4;
/// Flag 8: alpha ramp in the veil's palette (`EgoChrOvr_start_alpha_fade`).
const OVR_RAMP: u16 = 8;
const OVR_RAMP_POSITION: u32 = 0xa4;
const OVR_RAMP_SPEED: u32 = 0xa8;
const OVR_PALETTE: u32 = 0xac;
const OVR_RAMP_WIDTH: u32 = 0xb8;
/// `g_KeMdlClutBlockOfs` (32 signed bytes): place of entry `i & 31` in its block of the palette.
const PLACES_PALETTE: u32 = 0x0037_3080;
/// CBP of a TEX0 made for the veil (the node in the TBP).
const CBP_VEIL: u64 = 0x3ffc << 37;
const TEX0_KEY: u64 = 0x3fff | 0x3fff << 37;
/// Module area, where the effect's image directory is.
const MODULES: std::ops::Range<u32> = 0x01b0_0000..0x0200_0000;
const OWNER_ACTOR: u32 = 0x58;
const FRAME_OF_REFERENCE_MATRIX: u32 = 0xa0;
const ACTOR_PARAMETERS: u32 = 0x1d0;
const PARAMETERS_SCALE: u32 = 0x30;
/// Heights of the veil: ovr units -> model units.
const UNIT_HEIGHT: f32 = 10.0;
/// Ranks, in the visit's code, of the loads of `g_update_paused` and of the module's world -> screen matrix.
const RANK_PAUSE: u32 = 39;
const RANK_WORLD_SCREEN: u32 = 272;
const PARTS_MAX: u8 = 64;
/// ALPHA_1 of the module's common registers (normal blend).
const BLEND_VEIL: u8 = 0x44;

struct Veil {
    model: u32,
    tex0: u64,
    screen: ffx_models::skin::Mat4,
    scale_value: f32,
    /// Beyond `start_data` in y: veil only; short of `end_value`: model only; between the two: both.
    start_data: f32,
    end_value: f32,
    colors: [[f32; 4]; 4],
    directions: [[f32; 3]; 3],
    tint: [f32; 4],
    actor: u32,
}

/// `EgoChrOvr_draw_mdc(context)`.
pub fn ego_chr_ovr_draw_mdc(a: &Call, ram: &[u8], tracking: &mut TrackingMdc) -> Batch {
    let ctx = a.r[0];
    let p = |field: u32| u32_(ram, ctx + field);
    if [CTX_COLORS, CTX_DIRECTIONS, CTX_TINT, CTX_MATRIX, CTX_MODEL, CTX_SCALE].iter().any(|&c| p(c) == 0) { return Batch::default(); }
    let scale_value = vec4_(ram, p(CTX_SCALE));
    veil(ram, tracking, Veil {
        model: p(CTX_MODEL),
        tex0: p(CTX_TEX0_VEIL) as u64 | (p(CTX_TEX0_VEIL + 4) as u64) << 32,
        screen: matrix_(ram, p(CTX_MATRIX)),
        scale_value: scale_value[3],
        start_data: f32_(ram, ctx + CTX_START),
        end_value: f32_(ram, ctx + CTX_END),
        colors: std::array::from_fn(|i| vec4_(ram, p(CTX_COLORS) + 16 * i as u32)),
        directions: std::array::from_fn(|i| { let d = vec4_(ram, p(CTX_DIRECTIONS) + 16 * i as u32); [d[0], d[1], d[2]] }),
        tint: vec4_(ram, p(CTX_TINT)),
        actor: 0,
    })
}

/// `EgoChrOvr_visit(visitor)`: its tests and height advance are redone, which the game will apply afterwards.
/// NOT skippable (the function advances the node). Flag 8: see `ramp`.
pub fn ego_chr_ovr_visit(a: &Call, ram: &[u8], tracking: &mut TrackingMdc) -> Batch {
    let visitor = a.r[0];
    let node_value = u32_(ram, visitor);
    // Already visited for this image: nothing is drawn.
    if node_value == 0 || n::<1>(ram, node_value + OVR_BUFFER)[0] == n::<1>(ram, visitor + 5)[0] { return Batch::default(); }
    let loaded = loaded_addresses(ram, a.address_value, RANK_WORLD_SCREEN + 1);
    let address_value = |rank: u32| loaded.iter().find(|c| c.0 == rank).map(|c| c.2);
    let (Some(pause), Some(world_screen)) = (address_value(RANK_PAUSE), address_value(RANK_WORLD_SCREEN)) else { return Batch::default(); };
    let run_value = u32_(ram, pause) == 0;
    if run_value && u16_(ram, node_value + OVR_DURATION) == 0 { return Batch::default(); }
    let mut height_value = f32_(ram, node_value + OVR_HEIGHT);
    if run_value && u16_(ram, node_value + OVR_FLAGS) & OVR_MOUNT != 0 {
        let (speed, but) = (f32_(ram, node_value + OVR_SPEED), f32_(ram, node_value + OVR_BUT));
        height_value = if speed > 0.0 { (height_value + speed).min(but) } else { (height_value + speed).max(but) };
    }
    let (owner, frame_of_reference) = (u32_(ram, node_value + OVR_OWNER), u32_(ram, node_value + OVR_FRAME_OF_REFERENCE));
    let model = u32_(ram, node_value + OVR_MODEL);
    if owner == 0 || frame_of_reference == 0 || model == 0 { return Batch::default(); }
    let actor = u32_(ram, owner + OWNER_ACTOR);
    if actor == 0 { return Batch::default(); }
    let scale_value = f32_(ram, u32_(ram, actor + ACTOR_PARAMETERS) + PARAMETERS_SCALE);
    let world = matrix_(ram, frame_of_reference + FRAME_OF_REFERENCE_MATRIX);
    // Light directions in the model frame: matrix columns, normalised and opposed.
    let axes: [[f32; 3]; 3] = std::array::from_fn(|i| {
        let l = (0..3).map(|j| world[j][i] * world[j][i]).sum::<f32>().sqrt();
        std::array::from_fn(|j| if l > 0.0 { -world[j][i] / l } else { 0.0 })
    });
    let end_value = height_value * scale_value * UNIT_HEIGHT;
    let mut tex0 = u32_(ram, node_value + OVR_TEX0) as u64 | (u32_(ram, node_value + OVR_TEX0 + 4) as u64) << 32;
    let mut new_data = None;
    if u16_(ram, node_value + OVR_FLAGS) & OVR_RAMP != 0 {
        // Palette fully erased: the game frees the node without drawing anything.
        let Some(palette) = ramp(ram, node_value, run_value) else { return Batch::default(); };
        if let Some((key_value, image)) = texture_ramp(ram, node_value, tex0, &palette, tracking) {
            tex0 = key_value;
            new_data = image.map(|i| (key_value, i));
        }
    }
    let mut batch_value = veil(ram, tracking, Veil {
        model,
        tex0,
        screen: product(&world, &matrix_(ram, world_screen)),
        scale_value,
        start_data: end_value + f32_(ram, node_value + OVR_FADE) * scale_value * UNIT_HEIGHT,
        end_value,
        colors: std::array::from_fn(|i| vec4_(ram, mdc::GLOBAL_COLORS + 16 * i as u32)),
        directions: std::array::from_fn(|i| {
            let d = vec4_(ram, mdc::DIRECTIONS_GLOBAL + 16 * i as u32);
            std::array::from_fn(|c| (0..3).map(|k| d[k] * axes[k][c]).sum())
        }),
        tint: [1.0; 4],
        actor,
    });
    batch_value.textures.extend(new_data);
    batch_value
}

/// Palette the visit is going to send: that of RAM (state of the previous image) with this image's ramp.
/// Entries below the position: unchanged; in the ramp: alpha from 0 to 128; beyond: 0. `None`: everything is erased.
fn ramp(ram: &[u8], node_value: u32, run_value: bool) -> Option<[u8; 1024]> {
    let mut position = f32_(ram, node_value + OVR_RAMP_POSITION);
    if run_value { position -= f32_(ram, node_value + OVR_RAMP_SPEED); }
    let start_data = (position * 256.0) as i32;
    let width_value = u16_(ram, node_value + OVR_RAMP_WIDTH) as i32;
    let end_value = start_data.saturating_add(width_value).min(256);
    if start_data.max(0) >= end_value && start_data <= 0 { return None; }
    let mut palette: [u8; 1024] = n(ram, u32_(ram, node_value + OVR_PALETTE));
    for i in start_data.clamp(0, 256)..256 {
        let place = ((i & 0xe0) << 2) + ((n::<1>(ram, PLACES_PALETTE + (i & 0x1f) as u32)[0] as i8 as i32) << 2);
        if !(0..1024 - 3).contains(&place) { continue; }
        palette[place as usize + 3] = if i < end_value { ((i - start_data) as f32 / width_value as f32 * 128.0) as i32 as u8 } else { 0 };
    }
    Some(palette)
}

/// Texels (address, width, height) of the effect directory's image whose TEX0 is `tex0`
/// (`EgoChrOvr_set_tex_mode` copies the descriptor's TEX0 into the node). PSMT8, whole page.
fn veil_texels(ram: &[u8], tex0: u64) -> Option<(u32, u32, u32)> {
    MODULES.step_by(4).find_map(|e| {
        if u32_(ram, e) != tex0 as u32 || u32_(ram, e + 4) != (tex0 >> 32) as u32 { return None; }
        let (place, size_value, texels) = (u32_(ram, e + 8) & 0xffff, u32_(ram, e + 12), u32_(ram, e + 20) & 0x01ff_ffff);
        let (l, h) = (size_value & 0xffff, size_value >> 16);
        let valid = n::<1>(ram, e + 24)[0] == 0x13 && place == 0 && (1..=1024).contains(&l) && (1..=1024).contains(&h)
            && l <= 1 << (tex0 >> 26 & 15) && h <= 1 << (tex0 >> 30 & 15) && texels >= 0x10_0000 && (texels + l * h) as usize <= ram.len();
        valid.then_some((texels, l, h))
    })
}

/// Made TEX0 of the veil with animated palette, and its image when the palette has changed since the last send.
/// `None`: image not found (the veil keeps its fixed texture).
fn texture_ramp(ram: &[u8], node_value: u32, tex0: u64, palette: &[u8; 1024], tracking: &mut TrackingMdc) -> Option<(u64, Option<Image>)> {
    let key_value = tex0 & !TEX0_KEY | CBP_VEIL | (node_value >> 4 & 0x3fff) as u64;
    let fingerprint = palette.iter().fold(0xcbf2_9ce4_8422_2325u64 ^ tex0, |h, &o| (h ^ o as u64).wrapping_mul(0x100_0000_01b3));
    let (texels, l, h, sent) = match tracking.veils.get(&key_value) {
        Some(&(game, texels, l, h, sent)) if game == tex0 => (texels, l, h, sent),
        _ => {
            let (texels, l, h) = veil_texels(ram, tex0).unwrap_or_default();
            tracking.veils.insert(key_value, (tex0, texels, l, h, !fingerprint));
            (texels, l, h, !fingerprint)
        }
    };
    if texels == 0 { return None; }
    if sent == fingerprint { return Some((key_value, None)); }
    let colors = palette_from_bytes(palette, true);
    let rgba = ram.get(texels as usize..(texels + l * h) as usize)?.iter().flat_map(|&i| colors[i as usize]).collect();
    tracking.veils.insert(key_value, (tex0, texels, l, h, fingerprint));
    Some((key_value, Some(Image { width_value: l, height_value: h, rgba, key_value: Default::default(), name_value: None })))
}

fn veil(ram: &[u8], tracking: &mut TrackingMdc, v: Veil) -> Batch {
    let mut batch_value = Batch::default();
    let slope = if v.start_data != v.end_value { 1.0 / (v.start_data - v.end_value) } else { 0.0 };
    let mut actor = Some(v.actor).filter(|&c| c != 0);
    let mut veils = Vec::new();
    for k in 0..n::<1>(ram, v.model + 4)[0].min(PARTS_MAX) as u32 {
        let (omd, locale) = (u32_(ram, v.model + 0x10 + 0x10 * k), u32_(ram, v.model + 0x14 + 0x10 * k));
        if omd == 0 || locale == 0 { continue; }
        let mut pose = matrix_(ram, locale);
        // The data scale precedes the common matrix.
        for line_value in pose.iter_mut() { for x in line_value.iter_mut().take(3) { *x *= v.scale_value; } }
        let screen = product(&pose, &v.screen);
        let (vertices, normals) = (omd.wrapping_add(u32_(ram, omd + OMD_POSITIONS)), omd.wrapping_add(u32_(ram, omd + OMD_NORMALS)));
        let mut group = omd.wrapping_add(u32_(ram, omd + OMD_PRIMITIVES));
        while n::<1>(ram, group + 1)[0] == TRIANGLES_GROUP {
            let faces = u16_(ram, group + 2) as u32;
            if faces == 0 || faces > FACES_MAX || batch_value.sprites.len() > FACES_MAX as usize { break; }
            let tex0 = u32_(ram, group + 8) as u64 | (u32_(ram, group + 12) as u64) << 32;
            let tex0 = match actor.or_else(|| texture_actor(ram, tex0)) {
                Some(c) => { actor = Some(c); mdc::texture_character(ram, c, tex0, tracking, &mut batch_value.textures) }
                None => tex0,
            };
            for f in 0..faces {
                let face = group + GROUP_SIZE + TRIANGLE_SIZE * f;
                let ids: [u32; 3] = std::array::from_fn(|i| u16_(ram, face + 2 * i as u32) as u32);
                let points = ids.map(|i| vec4_(ram, vertices + 16 * i));
                let p = points.map(|s| transform(&screen, [s[0], s[1], s[2], 1.0]));
                if p.iter().any(|c| !(c[3] > 1.0 && c[0] > 0.0 && c[1] > 0.0 && c[0] / c[3] < 4096.0 && c[1] / c[3] < 4096.0)) { continue; }
                let e = p.map(|c| [c[0] / c[3], c[1] / c[3]]);
                if !((e[1][0] - e[0][0]) * (e[2][1] - e[1][1]) - (e[1][1] - e[0][1]) * (e[2][0] - e[1][0]) < 0.0) { continue; }
                let uv: [[f32; 2]; 3] = std::array::from_fn(|i| [0, 2].map(|d| s16_(ram, face + 8 + 4 * i as u32 + d) / 4096.0));
                let rgb: [[f32; 3]; 3] = std::array::from_fn(|i| {
                    let m = vec4_(ram, normals + 16 * u16_(ram, face + 0x14 + 2 * i as u32) as u32);
                    let forces = v.directions.map(|d| (m[0] * d[0] + m[1] * d[1] + m[2] * d[2]).max(0.0));
                    std::array::from_fn(|c| (v.colors[3][c] + (0..3).map(|k| v.colors[k][c] * forces[k]).sum::<f32>()).clamp(0.0, 1.0) * v.tint[c] * 255.0)
                });
                let colors = |part: [f32; 3]| -> [[u8; 4]; 3] {
                    std::array::from_fn(|i| [byte(rgb[i][0]), byte(rgb[i][1]), byte(rgb[i][2]), byte(v.tint[3] * 128.0 * part[i])])
                };
                let do_value = |tex0: u64, c: [[u8; 4]; 3]| Sprite { repeat: true, write_z: false, ..triangle(p, uv, c, tex0, BLEND_VEIL, false) };
                let under_value = points.iter().any(|s| s[1] < v.start_data);
                let mut part = [1.0; 3];
                if under_value {
                    batch_value.sprites.push(do_value(tex0, colors([1.0; 3])));
                    if !points.iter().any(|s| s[1] > v.end_value) { continue; }
                    part = points.map(|s| ((s[1] - v.end_value) * slope).clamp(0.0, 1.0));
                }
                veils.push(do_value(v.tex0, colors(part)));
            }
            group += GROUP_SIZE + TRIANGLE_SIZE * faces;
        }
    }
    // The veil goes after the whole model.
    let far = |s: &Sprite| s.corners[0][3] + s.corners[1][3] + s.corners[2][3];
    batch_value.sprites.sort_by(|x, y| far(y).total_cmp(&far(x)));
    veils.sort_by(|x, y| far(y).total_cmp(&far(x)));
    batch_value.sprites.append(&mut veils);
    batch_value
}

#[cfg(test)]
mod trials {
    use super::*;
    use crate::module_particles::signature;
    use ffx_models::skin::{Mat4, IDENTITY};

    const M: u32 = 0x0100_0000;
    const OMD: u32 = M + 0x1000;
    const REQ: u32 = M + 0x2000;
    const NODE: u32 = M + 0x3000;
    const OTHER: u32 = M + 0x4000;
    const SUP: u32 = M + 0x5000;

    struct Ram(Vec<u8>);
    impl Ram {
        fn bytes_value(&mut self, a: u32, v: &[u8]) { self.0[a as usize..a as usize + v.len()].copy_from_slice(v); }
        fn word_value(&mut self, a: u32, v: u32) { self.bytes_value(a, &v.to_le_bytes()); }
        fn halves(&mut self, a: u32, v: &[i16]) { for (i, x) in v.iter().enumerate() { self.bytes_value(a + 2 * i as u32, &x.to_le_bytes()); } }
        fn floats(&mut self, a: u32, v: &[f32]) { for (i, x) in v.iter().enumerate() { self.word_value(a + 4 * i as u32, x.to_bits()); } }
        fn matrix(&mut self, a: u32, m: Mat4) { for (i, l) in m.iter().enumerate() { self.floats(a + 16 * i as u32, l); } }
        /// One triangle (y = 0, 0, 20), normal +z, request at centred screen and identity world frame.
        fn triangle() -> Ram {
            let mut r = Ram(vec![0; 0x0200_0000]);
            let mut screen = IDENTITY;
            screen[3] = [2048.0, 2048.0, 0.0, 1.0];
            r.matrix(M, screen);
            r.matrix(M + 0x40, IDENTITY);
            // Values taken from RAM.
            r.floats(BOUNDS_DRAWING, &[2048.0, 2048.0, 4_194_304.0, 4_194_304.0, 0.0, 0.0, 0.0, 256.0, 0.0, 0.0, 0.0, 1536.0]);
            r.word_value(REQ + REQ_MATRIX, M);
            r.word_value(REQ + REQ_LOCALE, M + 0x40);
            r.bytes_value(REQ + REQ_COLOR, &[128, 128, 128, 128]);
            for (o, v) in [(OMD_PRIMITIVES, 0x40), (OMD_POSITIONS, 0x100), (OMD_NORMALS, 0x140)] { r.word_value(OMD + o, v); }
            r.halves(OMD + OMD_COUNT_VERTICES, &[3, 1]);
            r.bytes_value(OMD + OMD_ALPHA, &[0x48]);
            r.bytes_value(OMD + 0x41, &[TRIANGLES_GROUP]);
            r.halves(OMD + 0x42, &[1]);
            r.bytes_value(OMD + 0x44, &[100, 100, 100, 128]);
            r.halves(OMD + 0x60, &[0, 1, 2]);
            r.floats(OMD + 0x100, &[0.0, 0.0, 0.0, 1.0, 10.0, 0.0, 0.0, 1.0, 0.0, 20.0, 0.0, 1.0]);
            r.floats(OMD + 0x140, &[0.0, 0.0, 1.0, 0.0]);
            r
        }
    }
    fn call(r: [u32; 8]) -> Call { Call { r, ..Default::default() } }
    fn args() -> Call { call([OMD, REQ, NODE, OTHER, SUP, 0, 0, 0]) }

    #[test]
    fn reflection_colors_and_advance() {
        let mut r = Ram::triangle();
        r.bytes_value(REQ + REQ_SPECULAR, &[10, 0, 0, 0]);
        r.floats(NODE + 0x3c, &[1.0]);
        r.word_value(SUP, 0x1234);
        r.bytes_value(SUP + 0x0a, &[4, 4]);
        let mut s = TrackingMdc::default();
        let batch_value = opus_md_draw_ref_nofog(&args(), &r.0, &mut s);
        assert_eq!(batch_value.sprites.len(), 1);
        let f = &batch_value.sprites[0];
        assert_eq!((f.colors[0], f.tex0, f.repeat, f.blend_value), ([138, 128, 128, 128], 0x1234, true, 0x48));
        assert_eq!(f.corners[0][2], 1024.0);
        // Lit without any light: only the ambient remains (base level 128).
        r.bytes_value(REQ + REQ_LEVEL_BASE, &[128, 128]);
        r.floats(mdc::GLOBAL_AMBIENT, &[0.25, 0.0, 0.0, 0.0]);
        let batch_value = opus_md_draw_ref_fog(&args(), &r.0, &mut s);
        assert_eq!(batch_value.sprites[0].colors[0], [64, 0, 0, 128]);
    }

    #[test]
    fn fade_per_height() {
        let mut r = Ram::triangle();
        r.bytes_value(REQ + REQ_LEVEL_LIGHT, &[128]);
        r.floats(mdc::GLOBAL_COLORS, &[1.0, 1.0, 1.0, 0.0]);
        r.floats(mdc::DIRECTIONS_GLOBAL, &[0.0, 0.0, -1.0, 0.0]);
        r.bytes_value(REQ + REQ_LEVEL_BASE, &[128]);
        // Bounds y 0..20, advance 0: limited to y = 20, slope 1: the vertices at y = 0 are erased.
        r.floats(SUP + 4, &[0.0]);
        r.floats(SUP + 0x14, &[20.0]);
        let batch_value = opus_md_draw_y_fade(&args(), &r.0, &mut TrackingMdc::default());
        let f = &batch_value.sprites[0];
        assert_eq!([f.colors[0][3], f.colors[1][3], f.colors[2][3]], [0, 0, 128]);
        assert_eq!((f.colors[2][0], f.repeat), (100, false));
    }

    #[test]
    fn strip_clear_at_beyond() {
        let mut r = Ram::triangle();
        r.floats(OTHER + 0x94, &[10.0, 100.0]);
        let batch_value = opus_md_draw_band_fog(&args(), &r.0, &mut TrackingMdc::default());
        // y = 20 for a limit of 10: weight 0.5; base colour 128, no light.
        assert_eq!([batch_value.sprites[0].colors[0][3], batch_value.sprites[0].colors[2][3]], [128, 64]);
    }

    #[test]
    fn pieces_removed_or_fades() {
        let mut r = Ram::triangle();
        r.word_value(SUP + PIECES_INDEX, M + 0x6000);
        r.halves(M + 0x6000, &[-2, 0]);
        r.halves(SUP + PIECES_TABLE + PIECE_ALPHA, &[2048]);
        let mut s = TrackingMdc::default();
        assert!(opus_md_draw_sorting_dissolve_fog(&args(), &r.0, &mut s).sprites.is_empty());
        let mut next = args();
        next.r[5] = 1;
        assert_eq!(opus_md_draw_sorting_dissolve_fog(&next, &r.0, &mut s).sprites[0].colors[0][3], 64);
    }

    #[test]
    fn depth_scrolling_and_edges() {
        let mut r = Ram::triangle();
        let mut s = TrackingMdc::default();
        r.word_value(SUP + PIECES_INDEX, M + 0x6000);
        r.halves(M + 0x6000, &[-1]);
        // Texture of 16 x 16, scroll of -4 texels: -0.25, not +0.75.
        r.word_value(OMD + 0x48, 4 << 26);
        r.word_value(OMD + 0x4c, 1);
        r.word_value(REQ + REQ_UV, (-4i32 << 16) as u32);
        let f = opus_md_draw_sorting_dissolve_fog(&args(), &r.0, &mut s).sprites;
        assert_eq!((f.len(), f[0].uv[0], f[0].write_z), (1, [-0.25, 0.0], false));
        r.word_value(REQ + REQ_FLAGS, WRITE_DEPTH);
        assert!(opus_md_draw_sorting_dissolve_fog(&args(), &r.0, &mut s).sprites[0].write_z);
        // A vertex beyond the outer area: the game does not draw the face.
        r.floats(OMD + 0x110, &[2000.0]);
        assert!(opus_md_draw_sorting_dissolve_fog(&args(), &r.0, &mut s).sprites.is_empty());
    }

    #[test]
    fn veil_in_two_passes() {
        let mut r = Ram::triangle();
        let (ctx, model) = (M + 0x7000, M + 0x7100);
        r.bytes_value(model + 4, &[1]);
        r.word_value(model + 0x10, OMD);
        r.word_value(model + 0x14, M + 0x40);
        r.floats(M + 0x7200, &[1.0, 1.0, 1.0, 1.0]);
        for (o, v) in [(CTX_COLORS, M + 0x7300), (CTX_DIRECTIONS, M + 0x7400), (CTX_TINT, M + 0x7200),
            (CTX_MATRIX, M), (CTX_MODEL, model), (CTX_SCALE, M + 0x7200)] { r.word_value(ctx + o, v); }
        r.word_value(ctx + CTX_TEX0_VEIL, 0x99);
        // The game requires w > 1. Vertex order reversed: visible face.
        let mut screen = IDENTITY;
        screen[3] = [4096.0, 4096.0, 0.0, 2.0];
        r.matrix(M, screen);
        r.halves(OMD + 0x60, &[0, 2, 1]);
        r.floats(ctx + CTX_START, &[15.0, 5.0]);
        let batch_value = ego_chr_ovr_draw_mdc(&call([ctx, 0, 0, 0, 0, 0, 0, 0]), &r.0, &mut TrackingMdc::default());
        assert_eq!(batch_value.sprites.len(), 2);
        assert_eq!(batch_value.sprites[1].tex0, 0x99);
        assert_eq!(batch_value.sprites[1].colors.map(|c| c[3])[..3], [0, 128, 0]);
    }

    #[test]
    fn palette_ramp_of_veil() {
        let mut r = Ram(vec![0; 0x0200_0000]);
        let (node_value, palette, desc, texels) = (M + 0x8000, M + 0x9000, 0x01b0_0100u32, 0x01b0_1000u32);
        // Palette slots: direct order for the test.
        for i in 0..32 { r.bytes_value(PLACES_PALETTE + i, &[i as u8]); }
        r.bytes_value(palette, &[100; 1024]);
        r.word_value(node_value + OVR_PALETTE, palette);
        r.floats(node_value + OVR_RAMP_POSITION, &[0.5, 0.25]);
        r.halves(node_value + OVR_RAMP_WIDTH, &[16]);
        // Position 0.25 after the advance: entries 0..64 kept, 64..80 in ramp, then 0.
        let p = ramp(&r.0, node_value, true).unwrap();
        assert_eq!([p[4 * 63 + 3], p[4 * 64 + 3], p[4 * 72 + 3], p[4 * 80 + 3], p[4 * 255 + 3], p[4 * 72]], [100, 0, 64, 0, 0, 100]);
        // When paused, the position does not move.
        assert_eq!(ramp(&r.0, node_value, false).unwrap()[4 * 100 + 3], 100);
        r.floats(node_value + OVR_RAMP_POSITION, &[0.0, 0.25]);
        assert!(ramp(&r.0, node_value, true).is_none());

        // Image 16 x 8 in PSMT8: TEX0 with TW = 4, TH = 3.
        let tex0 = 0x1234u64 | 4 << 26 | 3 << 30 | 0x2000 << 37;
        r.word_value(desc, tex0 as u32);
        r.word_value(desc + 4, (tex0 >> 32) as u32);
        r.word_value(desc + 12, 16 | 8 << 16);
        r.word_value(desc + 20, texels);
        r.bytes_value(desc + 24, &[0x13]);
        let mut tracking = TrackingMdc::default();
        let (key_value, image) = texture_ramp(&r.0, node_value, tex0, &p, &mut tracking).unwrap();
        let image = image.unwrap();
        assert_eq!((image.width_value, image.height_value, image.rgba.len()), (16, 8, 512));
        assert_eq!((key_value >> 26 & 0xff, key_value >> 37 & 0x3fff), (3 << 4 | 4, 0x3ffc));
        // Same palette: nothing to send back; palette changed, or textures forgotten: sent back.
        assert!(texture_ramp(&r.0, node_value, tex0, &p, &mut tracking).unwrap().1.is_none());
        let mut other_value = p;
        other_value[3] = 1;
        assert!(texture_ramp(&r.0, node_value, tex0, &other_value, &mut tracking).unwrap().1.is_some());
        tracking.forget_textures();
        assert!(texture_ramp(&r.0, node_value, tex0, &other_value, &mut tracking).unwrap().1.is_some());
        // Other image on the same node, without descriptor: fixed texture.
        assert!(texture_ramp(&r.0, node_value, tex0 ^ 1, &p, &mut tracking).is_none());
    }

    /// Modules of the "Opus" engine that carry the five model drawings (same modules for all five).
    const MODULES_OPUS: &[u32] = &[9072, 9093, 9094, 9095, 9096, 9097, 9098, 9099, 9100, 9101, 9102, 9103, 9106, 9107, 9108, 9109, 9110, 9111, 9141, 9145, 9190, 9191, 9194, 9195, 9196, 9197, 9202, 9203, 9208, 9209, 9210, 9211, 9212, 9213, 9214, 9215, 9220, 9223, 9226, 9229, 9230, 9232, 9233, 9239, 9241, 9242, 9247, 9262, 9280, 9307, 9308, 9309, 9310, 9328, 9331, 9333, 9336, 9337, 9349, 9350, 9351, 9352, 9353, 9354, 9355, 9361, 9362, 9363, 9366, 9368, 9374, 9378, 9381, 9387, 9391, 9392, 9393, 9395, 9396, 9398, 9399, 9400, 9401, 9412, 9416, 9417, 9418, 9427, 9430, 9458, 9490, 9494, 9508, 9509, 9510, 9557, 9588, 9625, 9641, 9653, 9654, 9664, 9665, 9667, 9676, 9679, 9680, 9687, 9694, 9695, 9696, 9697, 9698, 9699, 9700, 9701, 9702, 9703, 9704, 9705, 9706, 9707, 9708, 9709, 9712, 9742, 9771, 9778, 9781, 9782, 9784];

    const ZANMATO: &[u32] = &[9506, 9682];

    /// Each signature falls on a prologue, in exactly the announced modules.
    #[test]
    fn signatures_in_modules_iso() {
        const BASE: usize = 0x01b0_0000;
        let expected_value: [(&str, u64, &[u32]); 10] = [
            ("Energy Ray blur", crate::module_blurs::SIGNATURE_BLUR_RADIUS, &[9222, 9675]),
            ("seeded_trail_draw_haze", crate::ripples::SIGNATURE_MIST_TRAIL, &[9343]),
            ("Zanmato slices (mesh_draw_read)", crate::module_blades::SIGNATURE_MESH_LIGHT, ZANMATO),
            ("opus_md_draw_ref_fog", SIGNATURE_REFLECTION, MODULES_OPUS), ("opus_md_draw_ref_nofog", SIGNATURE_REFLECTION_SIMPLE, MODULES_OPUS),
            ("opus_md_draw_y_fade", SIGNATURE_FADE_HEIGHT, MODULES_OPUS), ("opus_md_draw_band_fog", SIGNATURE_STRIP, MODULES_OPUS),
            ("opus_md_draw_tri_dissolve_fog", SIGNATURE_SPLIT_UP, MODULES_OPUS), ("EgoChrOvr_visit", SIGNATURE_VEIL_VISIT, &[9369]),
            ("EgoChrOvr_draw_mdc", SIGNATURE_VEIL_DRAWING, &[9498])];
        let path_value = std::env::var("FFX_ISO").unwrap_or_default();
        let Ok(mut iso) = ffx_assets::iso::Iso::open_data(path_value.as_ref()) else { eprintln!("ISO missing: not checked"); return };
        let mut ram = vec![0u8; 0x0200_0000];
        let mut found_value: Vec<Vec<u32>> = vec![Vec::new(); expected_value.len()];
        for i in 9000..9800u32 {
            let Some(e) = iso.inputs.get(i as usize).copied() else { break };
            if e.separator || e.disc_size == 0 { continue; }
            let Ok(m) = iso.read_data(i) else { continue };
            let l = m.len().min(ram.len() - BASE);
            ram[BASE..].fill(0);
            ram[BASE..BASE + l].copy_from_slice(&m[..l]);
            for p in (0..l.saturating_sub(4)).step_by(4) {
                let w = u32_(&ram, (BASE + p) as u32);
                if w >> 16 != 0x27bd || w & 0x8000 == 0 { continue; }
                let s = signature(&ram, (BASE + p) as u32);
                if let Some(k) = expected_value.iter().position(|a| a.1 == s) { if found_value[k].last() != Some(&i) { found_value[k].push(i); } }
            }
        }
        for (k, a) in expected_value.iter().enumerate() { assert_eq!(found_value[k], a.2, "{}", a.0); }
    }
}
