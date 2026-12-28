//! Drawings specific to the "blades and crystals" battle modules (Diamond Dust, Zanmato, Yojimbo, Kozuka, Wakizashi,
//! Giga-Graviton). As `modules_dessins`: at the ENTRY of the module's function we READ its arguments and its
//! structures in RAM and return `Sprite`s. No packet is emitted or read back, nothing is written (except the envelope
//! of the copied characters, as `modules_dessins::two_passes`).
//! Origin: ref/ffxdecomp overlays/ (file cited for each function). The modules of the French disc carry the
//! decompilation number + 28.
//!
//! Arguments outside `Call`: the floats (f12..f15) and the 64-bit TEX0s do not fit in its 32-bit registers;
//! the caller reads them and passes them separately.
use crate::{effects::{Homogeneous, Sprite, TEX0_SCREEN}, mdc::{self, TrackingMdc}, module_drawings::{matrix_, n, s16_, transform, u16_, u32_, vec4_, byte, Call, Batch, CAMERA, SCREEN, FACES_MAX}, module_particles::TEX0_POINT, characters};
use ffx_models::skin::{product, Mat4};

// Signatures (`modules_points::signature` at the start of the function). Computed on the modules of the ISO; the test
// `signatures_in_modules_iso` checks that they are found nowhere else.
/// `diamond_dust_draw_shard_3pass`, modules 09237 and 09678.
pub const SIGNATURE_GLOWS: u64 = 0x728d8c31eaf35be8;
/// `mesh_draw_lit`, modules 09506 and 09682.
pub const SIGNATURE_MESH_LIGHT: u64 = 0xc25c4bd1d8d39ab5;
/// `mesh_draw_lit_entry`, module 09506.
pub const SIGNATURE_PART_LIT: u64 = 0x92805542bd873eae;
/// `zanmato_draw_blade_reflection`, module 09506.
pub const SIGNATURE_REFLECTION_BLADE: u64 = 0x7b20537c6cb0976d;
/// `warp_grid_draw`, modules 09502 and 09660.
pub const SIGNATURE_GRID: u64 = 0x2ef2535200d753b9;
/// `kozuka_draw_env_mesh`, module 09503.
pub const SIGNATURE_ENV_KOZUKA: u64 = 0xc9b5732a8a14f2a3;
/// `ribbon_trail_draw`, modules 09504, 09506 and 09682.
pub const SIGNATURE_RIBBON: u64 = 0x11e800b6c1e79e96;
/// `mesh_draw_dual_scrolling_uv`, module 09545.
pub const SIGNATURE_TWO_SCROLLINGS: u64 = 0x6589ae70ca814ba1;

/// g_ChrPool and its number of actors (see `personnages`).
const ACTORS: u32 = 0x0030_0664;
const ACTORS_COUNT: u32 = 0x0030_0668;
const ACTOR_SIZE: u32 = 0x840;
const ACTORS_MAX: u32 = 64;
/// Group type of the character meshes.
const TEXTURE_GROUP: u8 = 16;
const UV_UNIT: f32 = 4096.0;

/// Homogeneous of the game screen: a corner is rejected if one of its x, y, w leaves the GS guard band
/// (`OVL_OFF_SCREEN`: the whole triangle is skipped).
fn outside_screen(p: &[Homogeneous]) -> bool {
    p.iter().any(|c| c[3] <= 0.0 || !(0.0..4096.0).contains(&(c[0] / c[3])) || !(0.0..4096.0).contains(&(c[1] / c[3])))
}
/// z component of (b - a) x (c - a) after division (`OVL_FACE_NORMAL`).
fn orientation(p: &[Homogeneous; 3]) -> f32 {
    let e = p.map(|c| [c[0] / c[3], c[1] / c[3]]);
    (e[1][0] - e[0][0]) * (e[2][1] - e[0][1]) - (e[1][1] - e[0][1]) * (e[2][0] - e[0][0])
}
/// GS state around the drawing: depth test and write, texture repeat.
#[derive(Clone, Copy)]
struct State { without_z: bool, write_z: bool, repeat: bool }
fn face(p: [Homogeneous; 3], uv: [[f32; 2]; 3], c: [[u8; 4]; 3], tex0: u64, blend_value: u8, e: State) -> Sprite {
    Sprite { corners: [p[0], p[1], p[2], p[2]], uv: [uv[0], uv[1], uv[2], uv[2]], colors: [c[0], c[1], c[2], c[2]],
        repeat: e.repeat, tex0, anime: None, blend_value, emitter_value: 0, without_z: e.without_z, write_z: e.write_z, ident: 0, mist: Default::default() }
}
fn game_screen(ram: &[u8]) -> Mat4 { product(&matrix_(ram, CAMERA), &matrix_(ram, SCREEN)) }
fn indices(ram: &[u8], a: u32) -> [u32; 3] { std::array::from_fn(|i| u16_(ram, a.wrapping_add(2 * i as u32)) as u32) }
fn uv_s16(ram: &[u8], a: u32) -> [[f32; 2]; 3] {
    std::array::from_fn(|i| std::array::from_fn(|c| s16_(ram, a.wrapping_add(4 * i as u32 + 2 * c as u32)) / UV_UNIT))
}
/// UNSIGNED coordinates (`lhu` of module 9506 at 0x1b05734 and 0x1b03db8): visible when the texture is clamped.
fn uv_u16(ram: &[u8], a: u32) -> [[f32; 2]; 3] {
    std::array::from_fn(|i| std::array::from_fn(|c| u16_(ram, a.wrapping_add(4 * i as u32 + 2 * c as u32)) as f32 / UV_UNIT))
}
fn tex0_(ram: &[u8], a: u32) -> u64 { u32_(ram, a) as u64 | (u32_(ram, a.wrapping_add(4)) as u64) << 32 }

/// Mesh part (`Submesh` / MDC entry): groups, vertices, normals, face count.
/// ref/ffxdecomp overlays/textured_mesh_geometry.h (group of 0x20 bytes, triangle of 0x1c).
struct Part { groups: u32, vertices: u32, normals: u32, faces: i32 }
impl Part {
    fn read_data(ram: &[u8], a: u32) -> Part {
        Part { groups: a.wrapping_add(u32_(ram, a + 4)), vertices: a.wrapping_add(u32_(ram, a + 8)), normals: a.wrapping_add(u32_(ram, a + 0x0c)),
            faces: (s16_(ram, a + 0x10) as i32).min(FACES_MAX as i32) }
    }
    /// Calls `f(address of the group, address of the triangle)` for each triangle of the textured groups.
    fn for_each(&self, ram: &[u8], mut f: impl FnMut(u32, u32)) {
        let (mut group, mut rest) = (self.groups, self.faces);
        while rest > 0 {
            let count_item = s16_(ram, group + 2) as i32;
            if count_item <= 0 { break; }
            let textures = n::<1>(ram, group + 1)[0] == TEXTURE_GROUP;
            if textures { for j in 0..count_item as u32 { f(group, group + 0x20 + 0x1c * j); } }
            rest -= count_item;
            group += 0x20 + if textures { 0x1c * count_item as u32 } else { 0 };
        }
    }
}

/// `diamond_dust_draw_shard_3pass(mesh, overlap, model, light, tex0_2, tex0_3, alpha1, alpha2, alpha3,
/// tint, u, v)`: ref/ffxdecomp overlays/draw_shards_three_pass.inc.c. Three passes per triangle: texture of the
/// mesh (alpha), UVs of the overlay mesh offset by (u, v) (additive), coordinates from the normal
/// (additive). State set by `effect_gs_setup_shards_fog`: depth test without write, repeated texture.
/// `tex0_passes` = registers t0 and t1 on 64 bits, `uv` = (f12, f13). Pure drawing (the game may skip it), called by `jal` from the shard task.
pub fn glows(a: &Call, tex0_passes: [u64; 2], uv: [f32; 2], ram: &[u8]) -> Vec<Sprite> {
    const TRIANGLE: u32 = 40;
    const STATE: State = State { without_z: false, write_z: false, repeat: true };
    let [mesh, overlap, model, light, _, _, alpha1, alpha2] = a.r;
    // 9th and 10th arguments: 8-byte stack slots.
    let (alpha3, tint) = (a.stack[0] as i32, a.stack[2] as i32);
    let [tex_b, tex_c] = tex0_passes;
    let to_screen = product(&matrix_(ram, model), &game_screen(ram));
    let light = matrix_(ram, light);
    let (vertices, normals) = (mesh + u32_(ram, mesh + 8), mesh + u32_(ram, mesh + 0x0c));
    let three = |t: u32, i: u32| -> [f32; 3] { std::array::from_fn(|c| s16_(ram, t + 6 * i + 2 * c as u32)) };
    let alpha = |v: i32| v.clamp(0, 255) as u8;
    let tints = [
        [128, 128, 128, alpha(alpha1 as i32)],
        [byte(tint as f32 + 64.0), 64, 128, alpha(alpha2 as i32)],
        [128, 128, 128, alpha(alpha3)],
    ];
    let mut output = Vec::new();
    let (mut group, mut other_value) = (mesh + u32_(ram, mesh + 4), overlap + u32_(ram, overlap + 4));
    let mut rest = (s16_(ram, mesh + 0x10) as i32).min(FACES_MAX as i32);
    while rest > 0 {
        let count_item = s16_(ram, group + 2) as i32;
        if count_item <= 0 { break; }
        let triangles = n::<1>(ram, group + 1)[0] == 3;
        let tex0 = tex0_(ram, group + 8);
        for j in 0..if triangles { count_item as u32 } else { 0 } {
            let (f, o) = (group + 16 + TRIANGLE * j, other_value + 16 + TRIANGLE * j);
            let p: [Homogeneous; 3] = indices(ram, f + 12).map(|i| { let v = three(vertices, i); transform(&to_screen, [v[0], v[1], v[2], 1.0]) });
            if outside_screen(&p) || orientation(&p) < 0.0 { continue; }
            let shifted_value = uv_s16(ram, o + 20).map(|c| [c[0] + uv[0], c[1] + uv[1]]);
            let normal = indices(ram, f + 32).map(|i| {
                let v = three(normals, i).map(|x| x / UV_UNIT);
                let q = transform(&light, [v[0], v[1], v[2], 1.0]);
                [(q[0] + 1.0) * 0.5, (q[1] + 1.0) * 0.5]
            });
            output.push(face(p, uv_s16(ram, f + 20), [tints[0]; 3], tex0, 0x44, STATE));
            output.push(face(p, shifted_value, [tints[1]; 3], tex_b, 0x48, STATE));
            output.push(face(p, normal, [tints[2]; 3], tex_c, 0x48, STATE));
        }
        rest -= count_item;
        // As the game does: the two meshes only advance past the triangles for a type 3 group.
        let jump_value = 16 + if triangles { TRIANGLE * count_item as u32 } else { 0 };
        group += jump_value;
        other_value += jump_value;
    }
    output
}

/// Character whose material carries this TEX0 (the modules first place its texture in VRAM with
/// `Ch_TextureSetImageBase`), for the functions that do not receive the character.
fn texture_actor(ram: &[u8], tex0: u64) -> Option<u32> {
    let reserve = u32_(ram, ACTORS);
    if reserve == 0 { return None; }
    (0..u32_(ram, ACTORS_COUNT).min(ACTORS_MAX)).map(|i| reserve + ACTOR_SIZE * i).find(|&a| characters::texture_tex0(ram, a, tex0).is_some())
}

/// `mesh_draw_lit(mesh, world, vertices, alpha)`: ref/ffxdecomp overlays/draw_lit_mesh.inc.c (slices of
/// Zanmato). Vertex colours of the mesh; back faces are grey 32 and pushed back by 256 in z. Blend taken
/// from each packet. The GS fog (PRIM FGE) is not rendered.
/// Pure drawing, called by `jal`.
pub fn mesh_light(a: &Call, ram: &[u8], tracking: &mut TrackingMdc) -> Batch {
    const TRIANGLE: u32 = 32;
    const SETBACK_BACK: f32 = 256.0;
    const STATE: State = State { without_z: false, write_z: true, repeat: false };
    let [mesh, world, vertices, alpha, ..] = a.r;
    let to_screen = product(&matrix_(ram, world), &game_screen(ram));
    let alpha = alpha.min(255) as u8;
    let mut batch_value = Batch::default();
    let mut actor = None;
    let (mut packet, mut rest) = (mesh + u32_(ram, mesh + 4), (s16_(ram, mesh + 0x10) as i32).min(FACES_MAX as i32));
    while rest > 0 {
        let count_item = s16_(ram, packet + 2) as i32;
        if count_item <= 0 { break; }
        let textures = n::<1>(ram, packet + 1)[0] == TEXTURE_GROUP;
        let tex0_game = tex0_(ram, packet + 8);
        let blend_value = n::<1>(ram, packet + 16)[0];
        if textures && actor.is_none() { actor = texture_actor(ram, tex0_game); }
        // Without a character found, the game's TEX0 is kept as it is.
        let tex0 = match actor {
            Some(c) if textures => mdc::texture_character(ram, c, tex0_game, tracking, &mut batch_value.textures),
            _ => tex0_game,
        };
        for j in 0..if textures { count_item as u32 } else { 0 } {
            let f = packet + 32 + TRIANGLE * j;
            let mut p: [Homogeneous; 3] = indices(ram, f + 12).map(|i| { let v = vec4_(ram, vertices + 16 * i); transform(&to_screen, [v[0], v[1], v[2], 1.0]) });
            if outside_screen(&p) { continue; }
            let back_value = orientation(&p) > 0.0;
            let colors = std::array::from_fn(|i| {
                let [r, g, b, _] = if back_value { [32; 4] } else { n::<4>(ram, f + 4 * i as u32) };
                [r, g, b, alpha]
            });
            if back_value { for c in &mut p { c[2] -= SETBACK_BACK * c[3]; } }
            batch_value.sprites.push(face(p, uv_u16(ram, f + 20), colors, tex0, blend_value, STATE));
        }
        rest -= count_item;
        packet += 32 + if textures { TRIANGLE * count_item as u32 } else { 0 };
    }
    batch_value
}

/// `mesh_draw_lit_entry(character, part, model, rotation, lights, alpha)`: ref/ffxdecomp
/// overlays/group11/09478/ovl_09478_draw_lit_entry.c (Zanmato blade). `part` = { mesh, matrix }.
/// PRIM without blending (ABE = 0): rendered as 0x88 with alpha 128, which is exact only for an opaque texel.
/// Pure drawing, called by `jal`.
pub fn part_lit(a: &Call, ram: &[u8], tracking: &mut TrackingMdc) -> Batch {
    const STATE: State = State { without_z: false, write_z: true, repeat: false };
    const OPAQUE: u8 = 0x88;
    let [character, input, model, rotation, lights, alpha, ..] = a.r;
    let (mesh, locale) = (u32_(ram, input), matrix_(ram, u32_(ram, input + 4)));
    let to_screen = product(&product(&locale, &matrix_(ram, model)), &game_screen(ram));
    let to_light = product(&product(&locale, &matrix_(ram, rotation)), &matrix_(ram, mdc::DIRECTIONS_LIGHT));
    let colors = matrix_(ram, lights);
    let mut batch_value = Batch::default();
    // ABE = 0: the requested opacity is only used by the alpha test; 0 = nothing written.
    if alpha == 0 { return batch_value; }
    let part = Part::read_data(ram, mesh);
    let mut last_data = None;
    part.for_each(ram, |group, f| {
        let p: [Homogeneous; 3] = indices(ram, f).map(|i| { let v = vec4_(ram, part.vertices + 16 * i); transform(&to_screen, [v[0], v[1], v[2], 1.0]) });
        if outside_screen(&p) || orientation(&p) > 0.0 { return; }
        let game = tex0_(ram, group + 8);
        let tex0 = match last_data {
            Some((j, t)) if j == game => t,
            _ => { let t = mdc::texture_character(ram, character, game, tracking, &mut batch_value.textures); last_data = Some((game, t)); t }
        };
        let tints = indices(ram, f + 0x14).map(|i| {
            let v = vec4_(ram, part.normals + 16 * i);
            let l = transform(&to_light, [v[0], v[1], v[2], 0.0]).map(|x| x.max(0.0));
            let c = transform(&colors, [l[0], l[1], l[2], 1.0]);
            [byte(c[0] * 128.0), byte(c[1] * 128.0), byte(c[2] * 128.0), 128]
        });
        batch_value.sprites.push(face(p, uv_u16(ram, f + 8), tints, tex0, OPAQUE, STATE));
    });
    batch_value
}

/// `zanmato_draw_blade_reflection(_, part, world, model, surroundings, texture, tex0, alpha, shadow)`:
/// ref/ffxdecomp overlays/group11/09478/ovl_09478_01b04360.c. Two additive passes per triangle: reflection by the
/// direction from the model's origin, then by the square of the seen normal.
/// `tex0_passes` = (register t2 on 64 bits, image 5 of the module's directory), `shadow` = f12.
/// Pure drawing, called by `jal`.
pub fn reflection_blade(a: &Call, tex0_passes: [u64; 2], shadow: f32, ram: &[u8]) -> Vec<Sprite> {
    // `effect_gs_set_overlay_blend_state` just before the call: ZBUF 0x31000108 (depth written), CLAMP 0 (repeat).
    const STATE: State = State { without_z: false, write_z: true, repeat: true };
    const ADDITIVE: u8 = 0x48;
    let [_, input, world, model, surroundings, texture, _, alpha] = a.r;
    let (mesh, locale) = (u32_(ram, input), matrix_(ram, u32_(ram, input + 4)));
    let to_screen = product(&product(&locale, &matrix_(ram, world)), &game_screen(ram));
    let model = matrix_(ram, model);
    let model_origin = model[3];
    let mut oriented = model;
    oriented[3] = [0.0, 0.0, 0.0, 1.0];
    let origin = transform(&oriented, model_origin);
    let to_direction = product(&locale, &oriented);
    let to_view = product(&product(&locale, &matrix_(ram, surroundings)), &matrix_(ram, CAMERA));
    let mut t = matrix_(ram, texture);
    t[3] = t[2];
    let alpha = alpha.min(255);
    let part = Part::read_data(ram, mesh);
    let mut output = Vec::new();
    part.for_each(ram, |_, f| {
        let vertices = indices(ram, f).map(|i| vec4_(ram, part.vertices + 16 * i));
        let p: [Homogeneous; 3] = vertices.map(|v| transform(&to_screen, [v[0], v[1], v[2], 1.0]));
        if outside_screen(&p) || orientation(&p) > 0.0 { return; }
        let normals = indices(ram, f + 0x14).map(|i| vec4_(ram, part.normals + 16 * i));
        let uv = vertices.map(|v| {
            let q = transform(&to_direction, [v[0], v[1], v[2], 1.0]);
            let d: [f32; 3] = std::array::from_fn(|c| q[c] / q[3] - origin[c] / origin[3]);
            let l = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt().max(1e-12);
            [(d[0] / l + 1.0) * 2.0, (d[1] / l + 1.0) * 2.0]
        });
        let colors = normals.map(|v| {
            // Lines 0 to 2 only (`vf9`-`vf11`).
            let q: [f32; 2] = std::array::from_fn(|c| (0..3).map(|i| v[i] * to_view[i][c]).sum());
            [128, 128, 128, byte(shadow * (1.0 - (q[0] * q[0] + q[1] * q[1]).sqrt()))]
        });
        let squares = normals.map(|v| { let q = transform(&t, v); [(q[0] * q[0] + 1.0) * 0.5, (q[1] * q[1] + 1.0) * 0.5] });
        output.push(face(p, uv, colors, tex0_passes[0], ADDITIVE, STATE));
        output.push(face(p, squares, [[128, 128, 128, alpha as u8]; 3], tex0_passes[1], ADDITIVE, STATE));
    });
    output
}

/// Grid of 32 x 32 cells (33 x 33 points).
const CELLS: usize = 32;
/// `warp_grid_build_uvs(uv, phase)`: coordinates in the screen copy declared 512x512.
/// ref/ffxdecomp overlays/group11/09474/ovl_09474_13d0.c.
fn uv_grid(phase: f32) -> Vec<[f32; 2]> {
    let lerp = |a: f32, b: f32, t: f32| (1.0 - t) * a + t * b;
    let pi = std::f32::consts::PI;
    let force = phase.sin();
    let mut output = Vec::with_capacity((CELLS + 1) * (CELLS + 1));
    let mut y = 0.0f32;
    for i in 0..=CELLS {
        let sy = (i as f32 * 0.03125 * pi).sin();
        let (b, a) = (lerp(0.0, 8.0 * pi, sy), lerp(pi / 2.0, pi / 4.0, sy));
        let mut x = 0.0f32;
        for _ in 0..=CELLS {
            let sx = (x * pi).sin();
            let mut t = lerp(0.0, pi / 4.0, sx);
            t = t * t.sin() * force;
            let w = b * t.sin() * force;
            let u = ((t.sin() * w.sin()).sin() * 0.4 * sx + x).clamp(0.0, 1.0);
            let w = lerp(-4.0 * pi, 4.0 * pi, x.sin());
            let t = a * a.sin() * force;
            let w = w * t.sin() * force;
            let v = ((t.sin() * w.sin()).sin() * 0.3 * sy + y).max(0.01).min(0.8125);
            output.push([u, v]);
            x += 0.03125;
        }
        y += 0.025390625;
    }
    output
}

/// `warp_grid_draw(phase, intensity)`: ref/ffxdecomp overlays/warp_grid.inc.c (Yojimbo's invocation). The screen
/// copy is laid again as a deformed grid, opaque, modulated by `intensity` (128 = unchanged). The prior copy is
/// that of the layer (`Effects::copy_screen`). `phase` = f12.
/// Pure drawing, called by `jal` from a callback set by `op_func_after_ot3d_set`.
pub fn grid_distorted(a: &Call, phase: f32) -> Vec<Sprite> {
    let intensity = byte(a.r[0] as i32 as f32);
    let uv = uv_grid(phase);
    let color_value = [intensity, intensity, intensity, 128];
    let mut output = Vec::with_capacity(CELLS * CELLS);
    for x in 0..CELLS {
        for y in 0..CELLS {
            // XYZ2 in 12.4: 16 x 13 pixels, shifted by half a pixel.
            let (g, h) = (1791.5 + 16.0 * x as f32, 1839.5 + 13.0 * y as f32);
            let (d, b) = (g + 16.0, h + 13.0);
            let point = |x: usize, y: usize| uv[y * (CELLS + 1) + x];
            output.push(Sprite { corners: [[g, h, 0.0, 1.0], [d, h, 0.0, 1.0], [g, b, 0.0, 1.0], [d, b, 0.0, 1.0]],
                uv: [point(x, y), point(x + 1, y), point(x, y + 1), point(x + 1, y + 1)], colors: [color_value; 4],
                repeat: false, tex0: TEX0_SCREEN, anime: None, blend_value: 0x44, emitter_value: 0, without_z: true, write_z: false, ident: 0, mist: Default::default() });
        }
    }
    output
}

/// For each entry of a copied MDC: (mesh, mesh -> world).
fn inputs_mdc(ram: &[u8], mdc: u32, model: &Mat4) -> Vec<(u32, Mat4, Mat4)> {
    (0..(u16_(ram, mdc + 4) as u32).min(16)).filter_map(|k| {
        let e = mdc + 0x10 + 16 * k;
        let (mesh, matrix) = (u32_(ram, e), u32_(ram, e + 4));
        (mesh != 0 && matrix != 0).then(|| { let locale = matrix_(ram, matrix); (mesh, product(&locale, model), locale) })
    }).collect()
}

/// Positions and normals of the copied characters (the engine skips `Apply_Envelope`).
fn mdc_envelope(ram: &mut [u8], mdc: u32, tracking: &mut TrackingMdc) {
    let actor = u32_(ram, mdc);
    if actor != 0 { mdc::envelope_complete(ram, actor, tracking); }
}

/// `kozuka_draw_env_mesh(_, mdc, model, texture, tex0, alpha)`: ref/ffxdecomp
/// overlays/group11/09475/ovl_09475_textured_mesh.c. Additive environment reflection on all the parts.
/// `tex0` = register t0 on 64 bits. Pure drawing, called by `jal`.
pub fn env_kozuka(a: &Call, tex0: u64, ram: &mut [u8], tracking: &mut TrackingMdc) -> Vec<Sprite> {
    const STATE: State = State { without_z: false, write_z: true, repeat: false };
    const ADDITIVE: u8 = 0x48;
    let [_, mdc, model, texture, _, alpha, ..] = a.r;
    mdc_envelope(ram, mdc, tracking);
    let ram = &*ram;
    let screen = game_screen(ram);
    let texture = matrix_(ram, texture);
    let color_value = [128, 128, 128, alpha.min(255) as u8];
    let mut output = Vec::new();
    for (mesh, world, _) in inputs_mdc(ram, mdc, &matrix_(ram, model)) {
        let to_screen = product(&world, &screen);
        let part = Part::read_data(ram, mesh);
        part.for_each(ram, |_, f| {
            let p: [Homogeneous; 3] = indices(ram, f).map(|i| { let v = vec4_(ram, part.vertices + 16 * i); transform(&to_screen, [v[0], v[1], v[2], 1.0]) });
            if outside_screen(&p) || orientation(&p) > 0.0 { return; }
            let uv = indices(ram, f + 0x14).map(|i| {
                let q = transform(&texture, vec4_(ram, part.normals + 16 * i));
                [(q[0] + 1.0) * 0.5, (q[1] + 1.0) * 0.5]
            });
            output.push(face(p, uv, [color_value; 3], tex0, ADDITIVE, STATE));
        });
    }
    output
}

/// `mesh_draw_dual_scrolling_uv(_, mdc, model, texture, texture2, tex0, tex1, color0, color1, u0, v0, u1, v1)`:
/// ref/ffxdecomp overlays/group11/09517/ovl_09517_textured_mesh.c (Giga-Graviton). Subtractive pass then
/// additive pass, UV = seen normal + position * 0.0003 + offset; z advances by 100.
/// `tex0_passes` = registers t1 and t2 on 64 bits, `scrolling` = (f12, f13, f14, f15). Pure drawing, called by `jal`.
pub fn two_scrollings(a: &Call, tex0_passes: [u64; 2], scrolling: [f32; 4], ram: &mut [u8], tracking: &mut TrackingMdc) -> Vec<Sprite> {
    const STATE: State = State { without_z: false, write_z: true, repeat: true };
    const POSITION_SCALE: f32 = 0.0003;
    const ADVANCE: f32 = 100.0;
    let [_, mdc, model, texture, texture2, _, _, color0] = a.r;
    mdc_envelope(ram, mdc, tracking);
    let ram = &*ram;
    let screen = game_screen(ram);
    let textures = [matrix_(ram, texture), matrix_(ram, texture2)];
    // MeshColor: four integers, copied into RGBAQ.
    let colors = [color0, a.stack[0]].map(|c| -> [u8; 4] { std::array::from_fn(|i| u32_(ram, c + 4 * i as u32) as u8) });
    let mut output = Vec::new();
    for (mesh, world, _) in inputs_mdc(ram, mdc, &matrix_(ram, model)) {
        let to_screen = product(&world, &screen);
        let part = Part::read_data(ram, mesh);
        part.for_each(ram, |_, f| {
            let vertices = indices(ram, f).map(|i| vec4_(ram, part.vertices + 16 * i));
            let mut p: [Homogeneous; 3] = vertices.map(|v| transform(&to_screen, [v[0], v[1], v[2], 1.0]));
            if outside_screen(&p) || orientation(&p) > 0.0 { return; }
            for c in &mut p { c[2] += ADVANCE * c[3]; }
            let normals = indices(ram, f + 0x14).map(|i| vec4_(ram, part.normals + 16 * i));
            for (pass, blend_value) in [0x42u8, 0x48].into_iter().enumerate() {
                let uv = std::array::from_fn(|i| {
                    let q = transform(&textures[0], normals[i]);
                    let s = transform(&textures[pass], vertices[i]);
                    std::array::from_fn(|c| (q[c] + 1.0) * 0.5 + s[c] * POSITION_SCALE + scrolling[2 * pass + c])
                });
                output.push(face(p, uv, [colors[pass]; 3], tex0_passes[pass], blend_value, STATE));
            }
        });
    }
    output
}

/// struct Ribbon (overlays/ribbon.h) : left[9], right[9], colors[2], next, count.
const RIBBON_POINTS: usize = 9;
const RIBBON_COLORS: u32 = 0x120;
const NEXT_RIBBON: u32 = 0x128;
const RIBBON_COUNT: u32 = 0x12c;
/// Samples per history point.
const STEP_PER_POINT: i32 = 16;

/// Cubic spline parametrised by chord length: overlays/group11/09476/ovl_09476_01b05b18.c.
struct Spline { t: Vec<f32>, z: [Vec<f32>; 3], points: Vec<[f32; 3]> }
impl Spline {
    fn new_data(points: Vec<[f32; 3]>) -> Spline {
        let n = points.len();
        let mut t = vec![0.0f32; n];
        for i in 1..n {
            let d: [f32; 3] = std::array::from_fn(|c| points[i][c] - points[i - 1][c]);
            t[i] = (t[i - 1] as f64 + ((d[0] * d[0] + d[1] * d[1] + d[2] * d[2]) as f64).sqrt()) as f32;
        }
        let total = t[n - 1];
        for v in t.iter_mut().skip(1) { *v /= total; }
        let z = std::array::from_fn(|axis_value| {
            let m = n - 1;
            let (mut z, mut h, mut d) = (vec![0.0f32; n], vec![0.0f32; n], vec![0.0f32; n]);
            for i in 0..m {
                h[i] = t[i + 1] - t[i];
                d[i + 1] = (points[i + 1][axis_value] - points[i][axis_value]) / h[i];
            }
            z[1] = d[2] - d[1];
            d[1] = 2.0 * (t[2] - t[0]);
            for i in 1..n.saturating_sub(2) {
                let r = h[i] / d[i];
                z[i + 1] = d[i + 2] - d[i + 1] - z[i] * r;
                d[i + 1] = 2.0 * (t[i + 2] - t[i]) - h[i] * r;
            }
            z[m - 1] -= h[m - 1] * z[m];
            for i in (1..=n - 2).rev() { z[i] = (z[i] - h[i] * z[i + 1]) / d[i]; }
            z
        });
        Spline { t, z, points }
    }
    fn point(&self, u: f32) -> [f32; 3] {
        let (mut i, mut j) = (0, self.t.len() - 1);
        while i < j {
            let k = (i + j) / 2;
            if self.t[k] < u { i = k + 1; } else { j = k; }
        }
        let i = i.saturating_sub(1);
        let (h, d) = (self.t[i + 1] - self.t[i], u - self.t[i]);
        std::array::from_fn(|c| {
            let (z, p) = (&self.z[c], &self.points);
            (((z[i + 1] - z[i]) * d / h + z[i] * 3.0) * d + ((p[i + 1][c] - p[i][c]) / h - (z[i] * 2.0 + z[i + 1]) * h)) * d + p[i][c]
        })
    }
}

/// `ribbon_trail_draw(ribbon, left_value, right_value)`: ref/ffxdecomp overlays/group11/09476/ovl_09476_ribbon_draw.c
/// (Wakizashi's trail; same code in 09506 and 09682). The function ADVANCES the history: it must keep
/// running; here we compute, without writing, the history it is going to produce. Additive ribbon without texture
/// (`modules_points::image_point` must be sent to the layer). Called by `jal`.
pub fn ribbon(a: &Call, ram: &[u8]) -> Vec<Sprite> {
    const STATE: State = State { without_z: false, write_z: false, repeat: false };
    const ADDITIVE: u8 = 0x48;
    let [ribbon, left_value, right_value, ..] = a.r;
    let next_value = (u32_(ram, ribbon + NEXT_RIBBON) as usize).min(RIBBON_POINTS - 1);
    let count_data = (u32_(ram, ribbon + RIBBON_COUNT) as usize).min(RIBBON_POINTS);
    let count_data = if count_data < RIBBON_POINTS { count_data + 1 } else { count_data };
    let mut output = Vec::new();
    if count_data < 3 { return output; }
    let edges = [(0, left_value), (16 * RIBBON_POINTS as u32, right_value)].map(|(start_data, new_value)| {
        Spline::new_data((0..count_data).map(|i| {
            let case = (next_value + RIBBON_POINTS - i) % RIBBON_POINTS;
            let v = vec4_(ram, if i == 0 { new_value } else { ribbon + start_data + 16 * case as u32 });
            [v[0], v[1], v[2]]
        }).collect())
    });
    let [c0, c1]: [[u8; 4]; 2] = std::array::from_fn(|i| n(ram, ribbon + RIBBON_COLORS + 4 * i as u32));
    let screen = game_screen(ram);
    let project = |p: [f32; 3]| -> Homogeneous { transform(&screen, [p[0], p[1], p[2], 1.0]) };
    let step = STEP_PER_POINT * count_data as i32;
    let segments = step - STEP_PER_POINT;
    let mut before_value = edges.each_ref().map(|s| project(s.point(0.0)));
    for i in 0..segments {
        let t = (i + 1) as f32 / step as f32;
        let after = edges.each_ref().map(|s| project(s.point(t)));
        let c1 = [c1[0], c1[1], c1[2], (c1[3] as i32 * (segments - i) / segments) as u8];
        let corners = [before_value[0], before_value[1], after[0], after[1]];
        if !outside_screen(&corners) {
            output.push(Sprite { corners, uv: [[0.5; 2]; 4], colors: [c0, c1, c0, c1], repeat: STATE.repeat, tex0: TEX0_POINT,
                anime: None, blend_value: ADDITIVE, emitter_value: 0, without_z: STATE.without_z, write_z: STATE.write_z, ident: 0, mist: Default::default() });
        }
        before_value = after;
    }
    output
}

#[cfg(test)]
mod trials {
    use super::*;
    use crate::module_particles::signature;
    use std::collections::BTreeSet;

    /// Built RAM: identity camera, game screen = translation of (2048, 2048).
    struct Ram(Vec<u8>);
    impl Ram {
        fn new_data() -> Ram {
            let mut r = Ram(vec![0; 0x0200_0000]);
            r.matrix(CAMERA, identity());
            let mut e = identity();
            e[3] = [2048.0, 2048.0, 0.0, 1.0];
            r.matrix(SCREEN, e);
            r
        }
        fn bytes_value(&mut self, a: u32, v: &[u8]) { self.0[a as usize..a as usize + v.len()].copy_from_slice(v); }
        fn word_value(&mut self, a: u32, v: u32) { self.bytes_value(a, &v.to_le_bytes()); }
        fn half_value(&mut self, a: u32, v: i16) { self.bytes_value(a, &v.to_le_bytes()); }
        fn halves(&mut self, a: u32, v: &[i16]) { for (i, &x) in v.iter().enumerate() { self.half_value(a + 2 * i as u32, x); } }
        fn floats(&mut self, a: u32, v: &[f32]) { for (i, &x) in v.iter().enumerate() { self.word_value(a + 4 * i as u32, x.to_bits()); } }
        fn matrix(&mut self, a: u32, m: Mat4) { for (i, l) in m.iter().enumerate() { self.floats(a + 16 * i as u32, l); } }
        /// Part of a group of a triangle; vertices (0,0) (0,10) (10,0): front face of the meshes (orientation < 0).
        fn part(&mut self, a: u32, tex0: u64) {
            for (o, v) in [(4, 0x40), (8, 0x100), (0x0c, 0x140)] { self.word_value(a + o, v); }
            self.half_value(a + 0x10, 1);
            let g = a + 0x40;
            self.bytes_value(g + 1, &[TEXTURE_GROUP]);
            self.half_value(g + 2, 1);
            self.bytes_value(g + 8, &tex0.to_le_bytes());
            let f = g + 0x20;
            self.halves(f, &[0, 1, 2]);
            self.halves(f + 8, &[0, 0, 4096, 0, 0, 2048]);
            self.halves(f + 0x14, &[0, 1, 2]);
            for (i, p) in [[0.0, 0.0], [0.0, 10.0], [10.0, 0.0]].iter().enumerate() {
                self.floats(a + 0x100 + 16 * i as u32, &[p[0], p[1], 0.0, 1.0]);
                self.floats(a + 0x140 + 16 * i as u32, &[1.0, 0.0, 0.0, 0.0]);
            }
        }
        /// MDC with one entry (part + identity matrix), without character.
        fn mdc(&mut self, a: u32, tex0: u64) {
            self.half_value(a + 4, 1);
            self.word_value(a + 0x10, a + 0x1000);
            self.word_value(a + 0x14, a + 0x800);
            self.matrix(a + 0x800, identity());
            self.part(a + 0x1000, tex0);
        }
    }
    fn identity() -> Mat4 { std::array::from_fn(|i| std::array::from_fn(|j| (i == j) as u8 as f32)) }
    fn call(r: [u32; 8], stack: [u32; 4]) -> Call { Call { address_value: 0x01b0_0000, r, stack, ..Default::default() } }
    fn pixels(s: &Sprite) -> [[f32; 3]; 3] { std::array::from_fn(|i| { let c = s.corners[i]; [c[0] / c[3], c[1] / c[3], c[2] / c[3]] }) }
    const BEFORE: [[f32; 3]; 3] = [[2048.0, 2048.0, 0.0], [2048.0, 2058.0, 0.0], [2058.0, 2048.0, 0.0]];
    const M: u32 = 0x0100_0000;

    #[test]
    fn glows_three_passes() {
        let mut r = Ram::new_data();
        let (mesh, overlap, model, light) = (M, M + 0x1000, M + 0x2000, M + 0x2100);
        r.matrix(model, identity());
        r.matrix(light, identity());
        for m in [mesh, overlap] {
            for (o, v) in [(4, 0x40), (8, 0x100), (0x0c, 0x140)] { r.word_value(m + o, v); }
            r.half_value(m + 0x10, 1);
            r.bytes_value(m + 0x41, &[3]);
            r.half_value(m + 0x42, 1);
            let f = m + 0x40 + 16;
            r.halves(f + 12, &[0, 1, 2]);
            r.halves(f + 20, &[0, 0, 4096, 0, 0, 4096]);
            r.halves(f + 32, &[0, 0, 0]);
            r.halves(m + 0x100, &[0, 0, 0, 10, 0, 0, 0, 10, 0]);
            r.halves(m + 0x140, &[4096, 0, 0]);
        }
        r.word_value(mesh + 0x48, 0x1111);
        let s = glows(&call([mesh, overlap, model, light, 0, 0, 100, 90], [80, 0, 10, 0]), [0x2222, 0x3333], [0.25, 0.5], &r.0);
        assert_eq!(s.len(), 3);
        assert_eq!(pixels(&s[0]), [[2048.0, 2048.0, 0.0], [2058.0, 2048.0, 0.0], [2048.0, 2058.0, 0.0]]);
        assert_eq!([s[0].tex0, s[1].tex0, s[2].tex0], [0x1111, 0x2222, 0x3333]);
        assert_eq!([s[0].blend_value, s[1].blend_value, s[2].blend_value], [0x44, 0x48, 0x48]);
        assert_eq!([s[0].colors[0], s[1].colors[0], s[2].colors[0]], [[128, 128, 128, 100], [74, 64, 128, 90], [128, 128, 128, 80]]);
        assert_eq!(s[1].uv[1], [1.25, 0.5]);
        assert_eq!(s[2].uv[0], [1.0, 0.5]);
    }

    #[test]
    fn mesh_light_before_and_back() {
        let mut r = Ram::new_data();
        let (mesh, world, vertices) = (M, M + 0x1000, M + 0x2000);
        r.matrix(world, identity());
        r.word_value(mesh + 4, 0x40);
        r.half_value(mesh + 0x10, 2);
        let p = mesh + 0x40;
        r.bytes_value(p + 1, &[TEXTURE_GROUP]);
        r.half_value(p + 2, 2);
        r.bytes_value(p + 16, &[0x44]);
        for (j, order) in [[0i16, 1, 2], [0, 2, 1]].iter().enumerate() {
            let f = p + 32 + 32 * j as u32;
            r.bytes_value(f, &[10, 20, 30, 0, 40, 50, 60, 0, 70, 80, 90, 0]);
            r.halves(f + 12, order);
        }
        for (i, q) in [[0.0, 0.0], [0.0, 10.0], [10.0, 0.0]].iter().enumerate() { r.floats(vertices + 16 * i as u32, &[q[0], q[1], 1000.0, 1.0]); }
        let batch_value = mesh_light(&call([mesh, world, vertices, 77, 0, 0, 0, 0], [0; 4]), &r.0, &mut TrackingMdc::default());
        assert_eq!(batch_value.sprites.len(), 2);
        assert_eq!(pixels(&batch_value.sprites[0]), [[2048.0, 2048.0, 1000.0], [2048.0, 2058.0, 1000.0], [2058.0, 2048.0, 1000.0]]);
        assert_eq!(batch_value.sprites[0].colors[1], [40, 50, 60, 77]);
        assert_eq!(batch_value.sprites[1].colors[1], [32, 32, 32, 77]);
        assert_eq!(pixels(&batch_value.sprites[1])[0][2], 744.0);
        assert_eq!(batch_value.sprites[0].blend_value, 0x44);
    }

    #[test]
    fn part_lit_color_and_position() {
        let mut r = Ram::new_data();
        let (input, part, locale, model, rotation, lights) = (M, M + 0x1000, M + 0x2000, M + 0x2100, M + 0x2200, M + 0x2300);
        r.word_value(input, part);
        r.word_value(input + 4, locale);
        for m in [locale, model, rotation] { r.matrix(m, identity()); }
        // Light 0 along x; its colour (0.5, 0.25, 1).
        r.matrix(mdc::DIRECTIONS_LIGHT, identity());
        let mut c = [[0.0; 4]; 4];
        c[0] = [0.5, 0.25, 1.0, 0.0];
        r.matrix(lights, c);
        r.part(part, 0x1234);
        let batch_value = part_lit(&call([0, input, model, rotation, lights, 128, 0, 0], [0; 4]), &r.0, &mut TrackingMdc::default());
        assert_eq!(batch_value.sprites.len(), 1);
        assert_eq!(pixels(&batch_value.sprites[0]), BEFORE);
        assert_eq!(batch_value.sprites[0].colors[0], [64, 32, 128, 128]);
        assert_eq!(batch_value.sprites[0].uv[..3], [[0.0, 0.0], [1.0, 0.0], [0.0, 0.5]]);
        assert_eq!(batch_value.sprites[0].blend_value, 0x88);
    }

    #[test]
    fn reflection_blade_two_passes() {
        let mut r = Ram::new_data();
        let (input, part, id) = (M, M + 0x1000, M + 0x2000);
        r.word_value(input, part);
        r.word_value(input + 4, id);
        r.matrix(id, identity());
        r.part(part, 0);
        let s = reflection_blade(&call([0, input, id, id, id, id, 0, 96], [0; 4]), [0x11, 0x22], 80.0, &r.0);
        assert_eq!(s.len(), 2);
        assert_eq!(pixels(&s[0]), BEFORE);
        // Direction of vertex (0, 10, 0) from the origin: (0, 1, 0), i.e. (1, 2) x 2.
        assert_eq!(s[0].uv[1], [2.0, 4.0]);
        // Normal (1, 0, 0): length 1 in (x, y), zero opacity; coordinates ((1 + 1) / 2, 1 / 2).
        assert_eq!(s[0].colors[0], [128, 128, 128, 0]);
        assert_eq!(s[1].uv[0], [1.0, 0.5]);
        assert_eq!(s[1].colors[0], [128, 128, 128, 96]);
        assert_eq!([s[0].tex0, s[1].tex0], [0x11, 0x22]);
        assert!(s.iter().all(|s| s.write_z && s.repeat));
    }

    #[test]
    fn uv_non_signed() {
        let mut r = Ram::new_data();
        r.word_value(M, 0x8000_f000);
        assert_eq!(uv_u16(&r.0, M)[0], [15.0, 8.0]);
    }

    #[test]
    fn grid_distorted_at_repos() {
        // Phase 0: no deformation, u = x / 32, v = max(0.01, y * 13 / 512).
        let s = grid_distorted(&call([128, 0, 0, 0, 0, 0, 0, 0], [0; 4]), 0.0);
        assert_eq!(s.len(), 1024);
        let c = &s[32 + 2];
        assert_eq!(c.corners[0], [1807.5, 1865.5, 0.0, 1.0]);
        assert_eq!(c.corners[3], [1823.5, 1878.5, 0.0, 1.0]);
        assert_eq!(c.uv[0], [0.03125, 0.05078125]);
        assert_eq!(c.uv[3], [0.0625, 0.076171875]);
        assert_eq!((c.tex0, c.colors[0], c.without_z), (TEX0_SCREEN, [128; 4], true));
    }

    #[test]
    fn env_kozuka_reflection() {
        let mut r = Ram::new_data();
        let (mdc, id) = (M, M + 0x3000);
        r.mdc(mdc, 0);
        r.matrix(id, identity());
        let s = env_kozuka(&call([0, mdc, id, id, 0, 128, 0, 0], [0; 4]), 0x55, &mut r.0, &mut TrackingMdc::default());
        assert_eq!(s.len(), 1);
        assert_eq!(pixels(&s[0]), BEFORE);
        assert_eq!(s[0].uv[2], [1.0, 0.5]);
        assert_eq!((s[0].tex0, s[0].blend_value, s[0].colors[0]), (0x55, 0x48, [128; 4]));
    }

    #[test]
    fn two_scrollings_passes() {
        let mut r = Ram::new_data();
        let (mdc, id, c0, c1) = (M, M + 0x3000, M + 0x3100, M + 0x3200);
        r.mdc(mdc, 0);
        r.matrix(id, identity());
        for (i, v) in [1u32, 2, 3, 4].iter().enumerate() { r.word_value(c0 + 4 * i as u32, *v); r.word_value(c1 + 4 * i as u32, 10 * v); }
        let s = two_scrollings(&call([0, mdc, id, id, id, 0, 0, c0], [c1, 0, 0, 0]), [0x66, 0x77], [0.25, 0.0, 0.0, 0.5], &mut r.0, &mut TrackingMdc::default());
        assert_eq!(s.len(), 2);
        assert_eq!(pixels(&s[0])[0], [2048.0, 2048.0, 100.0]);
        assert_eq!([s[0].blend_value, s[1].blend_value], [0x42, 0x48]);
        assert_eq!([s[0].colors[0], s[1].colors[0]], [[1, 2, 3, 4], [10, 20, 30, 40]]);
        // Normal (1,0,0) -> (1, 0.5); vertex (10, 0) x 0.0003 = 0.003.
        assert_eq!(s[0].uv[2], [1.0 + 10.0 * 0.0003 + 0.25, 0.5]);
        assert_eq!(s[1].uv[0], [1.0, 1.0]);
    }

    #[test]
    fn ribbon_right() {
        let mut r = Ram::new_data();
        let (ribbon_, left_value, right_value) = (M, M + 0x400, M + 0x410);
        // Two points already stored (x = 0 then 10), the new one is at x = 20; width 4 in y.
        for (case, x) in [(0u32, 0.0f32), (1, 10.0)] {
            r.floats(ribbon_ + 16 * case, &[x, 0.0, 0.0, 1.0]);
            r.floats(ribbon_ + 144 + 16 * case, &[x, 4.0, 0.0, 1.0]);
        }
        r.floats(left_value, &[20.0, 0.0, 0.0, 1.0]);
        r.floats(right_value, &[20.0, 4.0, 0.0, 1.0]);
        r.bytes_value(ribbon_ + RIBBON_COLORS, &[1, 2, 3, 4, 5, 6, 7, 64]);
        r.word_value(ribbon_ + NEXT_RIBBON, 2);
        r.word_value(ribbon_ + RIBBON_COUNT, 2);
        let s = ribbon(&call([ribbon_, left_value, right_value, 0, 0, 0, 0, 0], [0; 4]), &r.0);
        // 3 points: 48 samples, 32 segments, from the most recent to the oldest.
        assert_eq!(s.len(), 32);
        assert_eq!(s[0].corners[0], [2068.0, 2048.0, 0.0, 1.0]);
        assert_eq!(s[0].corners[1], [2068.0, 2052.0, 0.0, 1.0]);
        assert!((s[0].corners[2][0] - (2068.0 - 20.0 / 48.0)).abs() < 1e-3);
        assert_eq!(s[0].colors, [[1, 2, 3, 4], [5, 6, 7, 64], [1, 2, 3, 4], [5, 6, 7, 64]]);
        assert_eq!(s[31].colors[1][3], 2);
    }

    /// (name, declared signature, address in the module, ISO modules where the code must be found).
    const EXPECTED: &[(&str, u64, u32, &[u32])] = &[
        ("glows", SIGNATURE_GLOWS, 0x01b0_15b0, &[9237, 9678]),
        ("mesh_light", SIGNATURE_MESH_LIGHT, 0x01b0_3af0, &[9506, 9682]),
        ("part_lit", SIGNATURE_PART_LIT, 0x01b0_5138, &[9506]),
        ("reflection_blade", SIGNATURE_REFLECTION_BLADE, 0x01b0_4360, &[9506]),
        ("grid_distorted", SIGNATURE_GRID, 0x01b0_16b0, &[9502, 9660]),
        ("env_kozuka", SIGNATURE_ENV_KOZUKA, 0x01b0_0ce8, &[9503]),
        ("ribbon", SIGNATURE_RIBBON, 0x01b0_0df0, &[9504, 9506, 9682]),
        ("two_scrollings", SIGNATURE_TWO_SCROLLINGS, 0x01b0_0d40, &[9545]),
    ];

    #[test]
    fn signatures_in_modules_iso() {
        const BASE: usize = 0x01b0_0000;
        let path_value = std::env::var("FFX_ISO").unwrap_or_default();
        let Ok(mut iso) = ffx_assets::iso::Iso::open_data(path_value.as_ref()) else { eprintln!("ISO missing: not checked"); return };
        let mut ram = vec![0u8; 0x0200_0000];
        let mut computed = [0u64; 8];
        let first_value = |iso: &mut ffx_assets::iso::Iso, ram: &mut [u8], i: u32| -> Option<usize> {
            let e = *iso.inputs.get(i as usize)?;
            if e.separator || e.disc_size == 0 { return None; }
            let m = iso.read_data(i).ok()?;
            ram[BASE..].fill(0);
            let l = m.len().min(ram.len() - BASE);
            ram[BASE..BASE + l].copy_from_slice(&m[..l]);
            Some(l)
        };
        for (k, a) in EXPECTED.iter().enumerate() {
            assert!(first_value(&mut iso, &mut ram, a.3[0]).is_some(), "module {} absent", a.3[0]);
            computed[k] = signature(&ram, a.2);
        }
        let mut found_value: [BTreeSet<(u32, u32)>; 8] = Default::default();
        for i in 9000..9800 {
            let Some(l) = first_value(&mut iso, &mut ram, i) else { continue };
            for p in (0..l.saturating_sub(4)).step_by(4) {
                let w = u32_(&ram, (BASE + p) as u32);
                if w >> 16 != 0x27bd || w & 0x8000 == 0 { continue; }
                let s = signature(&ram, (BASE + p) as u32);
                for k in 0..8 { if s == computed[k] { found_value[k].insert((i, (BASE + p) as u32)); } }
            }
        }
        for (k, a) in EXPECTED.iter().enumerate() {
            println!("{} {:#018x} {:x?}", a.0, computed[k], found_value[k]);
        }
        for (k, a) in EXPECTED.iter().enumerate() {
            assert_eq!(a.1, computed[k], "{} : signature declaree", a.0);
            assert_eq!(found_value[k].iter().map(|t| t.0).collect::<BTreeSet<_>>(), a.3.iter().copied().collect(), "{}", a.0);
        }
    }
}
