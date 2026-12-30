//! Effect copies of character models (MDC): `op1_mdc_draw` (textured copy) and `op1_mdc_ref_nolight`
//! (environment reflection over the character).
//!
//! The game records the call (`note`, at the entry of the function, no packet emitted): we READ the request, the matrices,
//! the OMD triangles (type 0x10 groups, `Ch_EffectPacketStorePoly`) and the positions / normals of the parts,
//! and return faces in clip space for the `effects_value` layer (instanced quads, last corner repeated).
//! As the game skips `Apply_Envelope` (the GPU deforms the characters), the actor's positions and normals are
//! first recomputed here (`envelope_complete`), otherwise the copy would be at the rest pose.
//! Origin: ref/ffxdecomp src/game/op/op_2B6B50.c (op1_mdc_draw, op_md_chara_path3, op_md_ref_nolight),
//! op_md_c.h (opMdWriteFace, opMdFaceUv), op_2D0AF0.c (op_md_ref_uv_make, lights), include/ffx/mdc_model.h.
use crate::{map::Image, effects::{Homogeneous, Sprite}, module_extras::point_value, characters};
use ffx_models::{format::Model, skin::{influences, inverse, product, Mat4, IDENTITY}};
use std::collections::HashMap;

/// u8 *op1_mdc_draw(MdcHdr *, OpMdDrawReq *, void *model, void *camera, void *screen)
pub const OP1_MDC_DRAW: u32 = 0x002b_7be8;
/// sptr op1_mdc_ref_nolight(MdcHdr *, OpMdDrawReq *, m2, m3, m4, const Oef2Texture *env, float, m6)
pub const OP1_MDC_REF_NOLIGHT: u32 = 0x002b_7ce8;
const CAMERA_PER_DEFAULT: u32 = 0x004f_3fd0; // g_OpCameraMatrix
const SCREEN_PER_DEFAULT: u32 = 0x004f_4010; // g_OpScreenMatrix
// MdcHdr { chr, u16 count, u8 mode, ..., entries at +0x10 }; MdcModelEntry { pkt, mat, flags, idx } (16 bytes).
const MDC_COUNT: u32 = 4;
const MDC_INPUTS: u32 = 0x10;
const INPUT_SIZE: u32 = 0x10;
const INPUTS_MAX: u32 = 16;
// OmdH.
const OMD_PRIMITIVES: u32 = 4;
const OMD_POSITIONS: u32 = 8;
const OMD_NORMALS: u32 = 0x0c;
const OMD_COUNT_VERTICES: u32 = 0x12;
const OMD_COUNT_NORMALS: u32 = 0x14;
const OMD_ALPHA: u32 = 0x16;
const OMD_LIST_NORMALS: u32 = 0x1c; // vna
const TRIANGLES_GROUP: u8 = 0x10;
const TEX0_KEY: u64 = 0x3fff | 0x3fff << 37;
/// CBP of a made TEX0 (character texture number in TBP): no effect palette is there.
const CBP_CHARACTER: u64 = 0x3fff << 37;
const GROUP_SIZE: u32 = 0x20;
const TRIANGLE_SIZE: u32 = 0x1c;
// OpMdDrawReq (include/ffx/model_draw_types.h).
const REQ_FLAGS: u32 = 0;
const REQ_ALPHA: u32 = 0x08;
const REQ_OFFSET_TEXTURE: u32 = 0x0c;
const REQ_OFFSET_PALETTE: u32 = 0x0e;
const REQ_UV: u32 = 0x10;
const REQ_COLOR: u32 = 0x18;
const REQ_SPECULAR: u32 = 0x1c;
const REQ_COLORS_LIGHT: u32 = 0x24;
const REQ_POSITIONS_LIGHT: u32 = 0x28;
const REQ_PACKETS: u32 = 0x34;
const REQ_VERTICES: u32 = 0x38;
const REQ_NORMALS: u32 = 0x3c;
const REQ_LEVEL: u32 = 0x4c;
const REJECTION_FACES: u32 = 0x10;
/// The copy writes the depth (op_md_chara_path3: g_OpMdGsEnvPacket instead of g_GsEnvInitPacket).
const WRITE_DEPTH: u32 = 8;
/// g_OpClipBounds.bounds: centre and half-depth, then inner and outer half-widths in w.
const BOUNDS_DRAWING: u32 = 0x004f_43a0 + 0x30;
const WITHOUT_LIGHT: u32 = 0x20;
/// Point lights (`op_md_vertex_point4_plus_ffx_fog`).
const LAMPS_NEAR: u32 = 0x40;
/// The reflection is advanced towards the camera (0x4000 in z 28.4).
const ADVANCE_REFLECTION: f32 = 1024.0;
// Global lights (Sg_LightGetDir / Color).
pub(crate) const DIRECTIONS_GLOBAL: u32 = 0x0030_35c0;
/// g_SgLightDirMatrix: directions of the scene's lights (`Sg_GetLightDirMatrix`).
pub(crate) const DIRECTIONS_LIGHT: u32 = 0x0057_e970;
pub(crate) const GLOBAL_COLORS: u32 = 0x0030_35f0;
pub(crate) const GLOBAL_AMBIENT: u32 = 0x0030_3620;
// Chr (include/ffx/types_chr.h).
const ACTOR_PARTS: u32 = 0x1c8;
const ACTOR_MODEL: u32 = 0x1cc;
const ACTOR_OS: u32 = 0x320;
const PART_SIZE: u32 = 0x30;
const PART_NORMALS: u32 = 4;
const PART_POSITIONS: u32 = 8;
const OS_SIZE: u32 = 0x140;
const OS_MATRIX: u32 = 0x90;

/// Arguments of the call (EE ABI: a0-a3, t0-t2, f12).
#[derive(Clone, Copy, Debug, Default)]
pub struct Arguments { pub a0: u32, pub a1: u32, pub a2: u32, pub a3: u32, pub t0: u32, pub t1: u32, pub t2: u32, pub f12: f32 }

/// Faces of a call and character textures not yet sent (key: TEX0).
#[derive(Default)]
pub struct BatchMdc {
    pub sprites: Vec<Sprite>,
    pub textures: Vec<(u64, Image)>,
}

/// Skin of a model: per part and per vertex (rank of the bone pair, weight, local).
type Skins = Vec<Vec<Vec<(u16, f32, [f32; 3])>>>;

/// Skin decoded once; `fingerprint`: the game's memory is reused by other models.
#[derive(Default)]
struct SkinModel {
    fingerprint: u64,
    zones: Vec<(u32, usize)>,
    /// Distinct bone pairs (bone, reference bone).
    pairs_value: Vec<(u16, u16)>,
    positions: Skins,
    normals: Skins,
    cloth: std::collections::HashSet<(u8, u16)>,
}

fn read_skin(ram: &[u8], m: u32) -> SkinModel {
    let zones = characters::zones_model(ram, m);
    let mut p = SkinModel { fingerprint: characters::fingerprint_zones(ram, &zones), zones, ..Default::default() };
    let Ok(model) = Model::decode_ram(ram, m) else { return p };
    let mut ranks_value = HashMap::new();
    for normals in [false, true] {
        let groups = if normals { &model.groups_normal } else { &model.groups_position };
        let skin_value: Skins = influences(&model, normals).into_iter().map(|part| part.into_iter().map(|s| s.into_iter().map(|i| {
            let g = &groups[i.group as usize];
            (characters::rank_pair(&mut ranks_value, &mut p.pairs_value, (g.os, g.os_ref)), i.weight, i.local)
        }).collect()).collect()).collect();
        if normals { p.normals = skin_value } else { p.positions = skin_value }
    }
    p.cloth = characters::vertices_cloth(ram, m, &model, false).into_iter().collect();
    p
}

/// Memory of the game thread.
#[derive(Default)]
pub struct TrackingMdc {
    models: HashMap<u32, SkinModel>,
    /// (actor, TBP and CBP fields of the game) -> texture number. The VRAM places are reused from one character to
    /// another: the faces designate their texture by this number, not by the game's TEX0.
    textures: HashMap<(u32, u64), u64>,
    last_data: u64,
    /// Veils `EgoChrOvr` with an animated palette: made TEX0 -> (game TEX0, texel address, width, height,
    /// fingerprint of the last palette sent). Null address: image not found, we no longer look for it.
    pub(crate) veils: HashMap<u64, (u64, u32, u32, u32, u64)>,
}

impl TrackingMdc {
    /// When the render layer forgets its textures (module change): send them back.
    pub fn forget_textures(&mut self) { self.textures.clear(); self.veils.clear(); }
}

fn n<const N: usize>(ram: &[u8], a: u32) -> [u8; N] {
    let o = crate::place(a);
    ram.get(o..o + N).map_or([0; N], |v| v.try_into().unwrap())
}
fn u8_(ram: &[u8], a: u32) -> u8 { n::<1>(ram, a)[0] }
fn u16_(ram: &[u8], a: u32) -> u16 { u16::from_le_bytes(n(ram, a)) }
fn u32_(ram: &[u8], a: u32) -> u32 { u32::from_le_bytes(n(ram, a)) }
fn f32_(ram: &[u8], a: u32) -> f32 { f32::from_le_bytes(n(ram, a)) }
fn vec4_(ram: &[u8], a: u32) -> [f32; 4] { std::array::from_fn(|i| f32_(ram, a.wrapping_add(4 * i as u32))) }
fn matrix_(ram: &[u8], a: u32) -> Mat4 { std::array::from_fn(|i| vec4_(ram, a.wrapping_add(16 * i as u32))) }
fn transform(m: &Mat4, p: [f32; 4]) -> [f32; 4] { std::array::from_fn(|c| (0..4).map(|i| p[i] * m[i][c]).sum()) }
fn unit(v: [f32; 3]) -> [f32; 3] {
    let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    if l > 1e-12 { v.map(|x| x / l) } else { [0.0; 3] }
}

/// Recomputes all the positions and normals of an actor into ent->positions / ent->normals (what
/// `Apply_Envelope` would do, skipped by the native engine). Returns the number of vectors written.
pub fn envelope_complete(ram: &mut [u8], actor: u32, tracking: &mut TrackingMdc) -> usize {
    let (m, os_ram, inputs) = (u32_(ram, actor + ACTOR_MODEL), u32_(ram, actor + ACTOR_OS), u32_(ram, actor + ACTOR_PARTS));
    if m == 0 || os_ram == 0 || inputs == 0 { return 0; }
    if !tracking.models.get(&m).is_some_and(|p| characters::fingerprint_zones(ram, &p.zones) == p.fingerprint) {
        tracking.models.insert(m, read_skin(ram, m));
    }
    let skin_value = &tracking.models[&m];
    // The cloth simulated by the game keeps its positions.
    let simulate = u32_(ram, actor + characters::ACTOR_FLAGS) as u64 & characters::CLOTH_FLAGS == characters::CLOTH_FLAGS;
    let matrix = |ram: &[u8], o: u16| matrix_(ram, os_ram + o as u32 * OS_SIZE + OS_MATRIX);
    let mut matrices: Vec<Mat4> = Vec::with_capacity(skin_value.pairs_value.len());
    for &(os, os_ref) in &skin_value.pairs_value { matrices.push(inverse(&matrix(ram, os_ref)).map_or(IDENTITY, |r| product(&matrix(ram, os), &r))); }
    let mut written_value = 0;
    for (skins, field, w) in [(&skin_value.positions, PART_POSITIONS, 1.0f32), (&skin_value.normals, PART_NORMALS, 0.0)] {
        for (p, part) in skins.iter().enumerate() {
            let table = u32_(ram, inputs + p as u32 * PART_SIZE + field);
            if table == 0 { continue; }
            for (v, influences) in part.iter().enumerate().filter(|(_, i)| !i.is_empty()) {
                if simulate && w == 1.0 && skin_value.cloth.contains(&(p as u8, v as u16)) { continue; }
                let mut sum_value = [0f32; 4];
                for &(pair, weight, l) in influences {
                    let q = transform(&matrices[pair as usize], [l[0], l[1], l[2], w]);
                    for k in 0..3 { sum_value[k] += weight * q[k]; }
                }
                let s = if w == 0.0 { unit([sum_value[0], sum_value[1], sum_value[2]]) } else { [sum_value[0], sum_value[1], sum_value[2]] };
                let o = (table.wrapping_add(16 * v as u32) & 0x01ff_ffff) as usize;
                if let Some(target_value) = ram.get_mut(o..o + 12) {
                    for k in 0..3 { target_value[4 * k..4 * k + 4].copy_from_slice(&s[k].to_le_bytes()); }
                    written_value += 1;
                }
            }
        }
    }
    written_value
}

/// Made TEX0 of a character texture; its image is added to `textures` the first time.
pub(crate) fn texture_character(ram: &[u8], actor: u32, tex0: u64, tracking: &mut TrackingMdc, textures: &mut Vec<(u64, Image)>) -> u64 {
    let id = match tracking.textures.get(&(actor, tex0 & TEX0_KEY)) {
        Some(&id) => id,
        None => {
            tracking.last_data = (tracking.last_data + 1) & 0x3fff;
            let id = tracking.last_data;
            if let Some(image) = characters::texture_tex0(ram, actor, tex0) {
                textures.push((tex0 & !TEX0_KEY | CBP_CHARACTER | id, image));
                tracking.textures.insert((actor, tex0 & TEX0_KEY), id);
            } else if std::env::var_os("FFX_MISSING_ENGINE").is_some() {
                // Tests: what the game asked for and what the actor declares, once.
                tracking.textures.insert((actor, tex0 & TEX0_KEY), id);
                eprintln!("ENGINE character texture not found actor={actor:x} tex0={tex0:x} {}", characters::slots(ram, actor));
            }
            id
        }
    };
    tex0 & !TEX0_KEY | CBP_CHARACTER | id
}

/// Light of a normal in the world frame: `directions[k]` (towards the light, weight in w) and `colors[k]`.
pub(crate) fn light_value(n: [f32; 3], directions: &[[f32; 4]; 4], colors: &[[f32; 4]; 4]) -> [f32; 3] {
    let mut l = [0f32; 3];
    for k in 0..4 {
        let d = unit([directions[k][0], directions[k][1], directions[k][2]]);
        let v = ((n[0] * d[0] + n[1] * d[1] + n[2] * d[2]) * directions[k][3]).max(0.0);
        for c in 0..3 { l[c] += colors[k][c] * v; }
    }
    l.map(|v| v.max(0.0))
}

/// Orthonormal basis of a matrix (rows 0..2 normalised).
pub(crate) fn axes(m: &Mat4) -> [[f32; 3]; 3] { std::array::from_fn(|i| unit([m[i][0], m[i][1], m[i][2]])) }
pub(crate) fn turn(a: &[[f32; 3]; 3], v: [f32; 3]) -> [f32; 3] { std::array::from_fn(|c| (0..3).map(|i| v[i] * a[i][c]).sum()) }

/// Face that the game discards whole (opMdOutside): outside the inner area, or a vertex outside the outer area.
fn outside_drawing(p: &[Homogeneous; 3], bounds: &[[f32; 4]; 3]) -> bool {
    if p.iter().any(|c| c[3] <= 0.0) { return true; }
    let extent = |k: usize| p.iter().map(|c| c[k] / c[3] - bounds[0][k]).fold((f32::MAX, f32::MIN), |(a, b), v| (a.min(v), b.max(v)));
    let (inside_value, outside, depth_value) = (bounds[1][3].abs(), bounds[2][3].abs(), bounds[0][3].abs());
    let (z0, z1) = extent(2);
    (0..2).any(|k| { let (a, b) = extent(k); let inside_value = if k == 0 { inside_value / crate::tighten() } else { inside_value / crate::vertical() }; b < -inside_value || a > inside_value || b > outside || a < -outside }) || z1 < -depth_value || z0 > depth_value
}

/// Game side, at the entry of one of the two functions. Returns the faces and the return value (end of list unchanged).
pub fn note(function: u32, a: &Arguments, ram: &mut [u8], tracking: &mut TrackingMdc) -> (BatchMdc, u32) {
    let req = a.a1;
    let return_value = u32_(ram, req + REQ_PACKETS);
    let mut batch_value = BatchMdc::default();
    let reflection = function == OP1_MDC_REF_NOLIGHT;
    let mdc = a.a0;
    let count_data = (u16_(ram, mdc + MDC_COUNT) as u32).min(INPUTS_MAX);
    let actor = u32_(ram, mdc);
    if actor != 0 { envelope_complete(ram, actor, tracking); }
    let ram = &*ram;
    let tint: [f32; 4] = std::array::from_fn(|i| u8_(ram, req + REQ_COLOR + i as u32) as f32 / 128.0);
    if tint[3] == 0.0 { return (batch_value, return_value); }
    let flags_value = u32_(ram, req + REQ_FLAGS);
    let write_z = flags_value & WRITE_DEPTH != 0;
    let bounds: [[f32; 4]; 3] = std::array::from_fn(|i| vec4_(ram, BOUNDS_DRAWING + 16 * i as u32));
    let camera = if a.a3 == 0 { CAMERA_PER_DEFAULT } else { a.a3 };
    let screen = if a.t0 == 0 { SCREEN_PER_DEFAULT } else { a.t0 };
    let world_screen = product(&matrix_(ram, camera), &matrix_(ram, screen));
    let scroll: [f32; 2] = std::array::from_fn(|i| u32_(ram, req + REQ_UV + 4 * i as u32) as i32 as f32 / 65536.0);
    let level_value = u8_(ram, req + REQ_LEVEL) as f32 / 128.0;
    // Specular added to the colour; in the textured copy it is mixed with the ambient according to the base level.
    let ambient = vec4_(ram, GLOBAL_AMBIENT);
    let specular: [f32; 4] = std::array::from_fn(|i| {
        let s = u8_(ram, req + REQ_SPECULAR + i as u32) as f32;
        let ambient = if i < 3 { (ambient[i] * 256.0).clamp(0.0, 255.0) } else { 0.0 };
        if reflection { s } else { s * (1.0 - level_value) + ambient * level_value }
    });
    let lights_point = (u32_(ram, req + REQ_POSITIONS_LIGHT), u32_(ram, req + REQ_COLORS_LIGHT));
    let color_value = |base: [f32; 4], light: [f32; 3]| -> [u8; 4] {
        std::array::from_fn(|i| (base[i] * if i < 3 { light[i] } else { 1.0 } * tint[i] + specular[i]).clamp(if i == 3 { 1.0 } else { 0.0 }, 255.0) as u8)
    };

    for k in 0..count_data {
        let input = mdc + MDC_INPUTS + INPUT_SIZE * k;
        let (omd, mat) = (u32_(ram, input), u32_(ram, input + 4));
        if omd == 0 || mat == 0 { continue; }
        let locale = matrix_(ram, mat);
        let model_screen = product(&product(&locale, &matrix_(ram, a.a2)), &world_screen);
        let table = |field: u32, clean: u32| match u32_(ram, req + field) { 0 => omd.wrapping_add(u32_(ram, omd + clean)), t => t };
        let (vertices, normals) = (table(REQ_VERTICES, OMD_POSITIONS), table(REQ_NORMALS, OMD_NORMALS));
        let (vertices_count, normals_count) = (u16_(ram, omd + OMD_COUNT_VERTICES) as u32, u16_(ram, omd + OMD_COUNT_NORMALS) as u32);
        let screens: Vec<Homogeneous> = (0..vertices_count).map(|v| {
            let p = vec4_(ram, vertices + 16 * v);
            let mut e = transform(&model_screen, [p[0], p[1], p[2], 1.0]);
            if reflection { e[2] += ADVANCE_REFLECTION * e[3]; }
            e
        }).collect();
        let normal = |i: u32| { let v = vec4_(ram, normals + 16 * i); [v[0], v[1], v[2]] };

        // Lights of the lit copy: 4 point lights from the request + 3 global ones, in the world frame.
        let lights: Vec<[f32; 3]> = if reflection || flags_value & WITHOUT_LIGHT != 0 || normals_count == 0 { Vec::new() } else {
            let frame_of_reference = axes(&product(&locale, &matrix_(ram, a.a2)));
            let points = |p: u32| if p == 0 { [[0.0; 4]; 4] } else { matrix_(ram, p) };
            let (positions, colors) = (points(lights_point.0), points(lights_point.1));
            let global = std::array::from_fn(|i| if i < 3 {
                let d = vec4_(ram, DIRECTIONS_GLOBAL + 16 * i as u32);
                [-d[0], -d[1], -d[2], 1.0]
            } else { [0.0; 4] });
            let global_tints = std::array::from_fn(|i| if i < 3 { vec4_(ram, GLOBAL_COLORS + 16 * i as u32) } else { [0.0; 4] });
            if flags_value & LAMPS_NEAR != 0 {
                // Point lamps computed at the vertex carrying the normal; each of the two families has its own intensity.
                let world = product(&locale, &matrix_(ram, a.a2));
                let lamps_level = u8_(ram, req + REQ_LEVEL + 1) as f32 / 128.0;
                let vna = u32_(ram, omd + OMD_LIST_NORMALS);
                let mut list_value = omd.wrapping_add(vna).wrapping_add(0x10);
                let mut read_data = || { let v = u16_(ram, list_value) as u32; list_value += 2; v };
                let mut lights = vec![[1.0f32; 3]; normals_count as usize];
                for v in 0..vertices_count {
                    let p = vec4_(ram, vertices + 16 * v);
                    let p = transform(&world, [p[0], p[1], p[2], 1.0]);
                    for _ in 0..if vna != 0 { read_data().min(64) } else { 1 } {
                        let i = if vna != 0 { read_data() } else { v };
                        let Some(l) = lights.get_mut(i as usize) else { continue };
                        let n = turn(&frame_of_reference, normal(i));
                        let (near, global_value) = (point_value(n, p, &positions, &colors), light_value(n, &global, &global_tints));
                        *l = std::array::from_fn(|c| near[c] * lamps_level + global_value[c] * level_value);
                    }
                }
                lights
            } else { (0..normals_count).map(|i| {
                let n = turn(&frame_of_reference, normal(i));
                let (p, g) = (light_value(n, &positions, &colors), light_value(n, &global, &global_tints));
                std::array::from_fn(|c| (p[c] + g[c]) * level_value)
            }).collect() }
        };

        // Reflection: one coordinate per normal, offset by the position of the vertex carrying it (op_md_ref_uv_make).
        let uv_reflection: Vec<[f32; 2]> = if !reflection { Vec::new() } else {
            let frame_of_reference = axes(&product(&locale, &matrix_(ram, a.t2)));
            let scale_value = (a.f12 as i32) as f32 / 4096.0;
            // Dimensions of the Oef2Texture (bytes +0xa and +0xb, in blocks of 16 texels).
            let size_value = [u8_(ram, a.t1 + 0x0a), u8_(ram, a.t1 + 0x0b)].map(|d| ((d as i32) << 4).max(1));
            let mut uv = vec![[0.0f32; 2]; normals_count as usize];
            let vna = u32_(ram, omd + OMD_LIST_NORMALS);
            let mut list_value = omd.wrapping_add(vna).wrapping_add(0x10);
            let mut next_value = 0u32;
            let mut read_data = |ram: &[u8]| { let v = u16_(ram, list_value); list_value += 2; v as u32 };
            for v in 0..vertices_count {
                let p = vec4_(ram, vertices + 16 * v);
                let q = turn(&frame_of_reference, [p[0] * scale_value, p[1] * scale_value, p[2] * scale_value]);
                let offset: [f32; 2] = std::array::from_fn(|i| (((q[i] + 1_048_576.0) as i32 % size_value[i]) * (0x1000 / size_value[i])) as f32 / 4096.0);
                for _ in 0..if vna != 0 { read_data(ram) } else { 1 } {
                    let i = if vna != 0 { read_data(ram) } else { next_value += 1; next_value - 1 };
                    let r = turn(&frame_of_reference, normal(i));
                    if let Some(c) = uv.get_mut(i as usize) { *c = [(r[0] + 3.0) * 0.5 + offset[0], (r[1] + 3.0) * 0.5 + offset[1]]; }
                }
            }
            uv
        };

        // Blend: that of the request if it is given, otherwise that of the model.
        let blend_value = if u16_(ram, req + REQ_ALPHA) != 0 { u8_(ram, req + REQ_ALPHA) } else { u8_(ram, omd + OMD_ALPHA) };
        let start_data = batch_value.sprites.len();
        let mut group = omd.wrapping_add(u32_(ram, omd + OMD_PRIMITIVES));
        while u8_(ram, group + 1) == TRIANGLES_GROUP {
            let faces = (u16_(ram, group + 2) as i16).clamp(0, 4096) as u32;
            if faces == 0 { break; }
            let tex0 = if reflection {
                u32_(ram, a.t1) as u64 | (u32_(ram, a.t1 + 4) as u64) << 32
            } else {
                let bottom = u32_(ram, group + 8).wrapping_add(u16_(ram, req + REQ_OFFSET_TEXTURE) as u32);
                let top_value = u32_(ram, group + 12).wrapping_add((u16_(ram, req + REQ_OFFSET_PALETTE) as u32) << 5);
                bottom as u64 | (top_value as u64) << 32
            };
            // Character texture: decoded once, afterwards designated by its number.
            let tex0 = if reflection { tex0 } else { texture_character(ram, actor, tex0, tracking, &mut batch_value.textures) };
            let size_value = [26, 30].map(|d| (1u32 << ((tex0 >> d) & 15)) as f32);
            let slide: [f32; 2] = std::array::from_fn(|i| scroll[i].rem_euclid(size_value[i]) / size_value[i]);
            // Base colour: that of the group; the reflection starts from 128.
            let base: [f32; 4] = std::array::from_fn(|i| if reflection { 128.0 } else { u8_(ram, group + 4 + i as u32) as f32 });
            for f in 0..faces {
                let face = group + GROUP_SIZE + TRIANGLE_SIZE * f;
                let ids: [u32; 3] = std::array::from_fn(|i| u16_(ram, face + 2 * i as u32) as u32);
                if ids.iter().any(|&v| v >= vertices_count) { continue; }
                let p = ids.map(|v| screens[v as usize]);
                if outside_drawing(&p, &bounds) { continue; }
                if flags_value & REJECTION_FACES != 0 {
                    let e = p.map(|c| [c[0] / c[3], c[1] / c[3]]);
                    // Same sense as the game (MD_CLOCKWISE: visible if the product is positive).
                    if (e[0][0] - e[1][0]) * (e[2][1] - e[1][1]) - (e[2][0] - e[1][0]) * (e[0][1] - e[1][1]) <= 0.0 { continue; }
                }
                let ni: [u32; 3] = std::array::from_fn(|i| u16_(ram, face + 0x14 + 2 * i as u32) as u32);
                let uv: [[f32; 2]; 3] = std::array::from_fn(|i| {
                    let raw_value = if reflection {
                        uv_reflection.get(ni[i] as usize).copied().unwrap_or_default()
                    } else {
                        let word_value = face + 8 + 4 * i as u32;
                        [0, 2].map(|d| u16_(ram, word_value + d) as i16 as f32 / 4096.0)
                    };
                    std::array::from_fn(|c| raw_value[c] + slide[c])
                });
                let colors: [[u8; 4]; 3] = std::array::from_fn(|i| color_value(base, lights.get(ni[i] as usize).copied().unwrap_or([1.0; 3])));
                batch_value.sprites.push(Sprite { without_z: false, write_z,
                    corners: [p[0], p[1], p[2], p[2]], uv: [uv[0], uv[1], uv[2], uv[2]],
                    colors: [colors[0], colors[1], colors[2], colors[2]],
                    repeat: true, tex0, anime: None, blend_value, emitter_value: k as u16, ident: 0, mist: Default::default()
                });
            }
            group += GROUP_SIZE + TRIANGLE_SIZE * faces;
        }
        // Without depth writing: faces of a model from farthest to nearest. With: the game's order.
        let far = |s: &Sprite| s.corners[0][3] + s.corners[1][3] + s.corners[2][3];
        if !write_z { batch_value.sprites[start_data..].sort_by(|x, y| far(y).total_cmp(&far(x))); }
    }
    (batch_value, return_value)
}
