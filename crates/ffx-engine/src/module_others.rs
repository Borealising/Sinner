//! Last drawings specific to the battle modules. As `modules_dessins`: at the ENTRY of the module's function we
//! READ its arguments and its structures in RAM and return `Sprite`s. No packet is emitted or read back, nothing is
//! written (except the characters' envelope, as `modules_dessins::two_passes`).
//! Origin: ref/ffxdecomp overlays/ (file cited for each function); ISO file = decompiled module + 28.
use crate::{effects::{Homogeneous, Sprite, TEX0_SCREEN}, mdc::{self, TrackingMdc},
    module_drawings::{matrix_, fixed_blend, n, s16_, f32_, transform, u16_, u32_, vec4_, byte, Call, Batch, CAMERA, SCREEN, FACES_MAX}};
use ffx_models::skin::{product, Mat4, IDENTITY};

/// `mesh_draw_read_dual_mode`, module decompile 09311.
pub const SIGNATURE_DOUBLE_MODE: u64 = 0xfa4d12d3992feabe;

/// `mesh_draw_height_band`, decompiled modules 09096 and 09108.
pub const SIGNATURE_STRIP_HEIGHT: u64 = 0xb66a06b684e6ad98;
/// `opus_subdiv_mesh_draw`, "Opus" engine (149 modules, see the test).
pub const SIGNATURE_PIECES: u64 = 0xb5822cb34a7ce96e;
/// `opus_screen_edge_draw`, same modules plus 09335.
pub const SIGNATURE_EDGE_SCREEN: u64 = 0x64e580fd7db27164;
/// `triangle_particles_update_draw`, module decompile 09392.
pub const SIGNATURE_PARTICLES_TRIANGLES: u64 = 0x079b954a053cdc59;

const UV_UNIT: f32 = 4096.0;
/// Top-left corner of the image in the GS frame (2048 - 256, 2048 - 208) and size of the screen copy.
const SCREEN_EDGE: [f32; 2] = [1792.0, 1840.0];
const SIDE_COPY: f32 = 512.0;

/// A corner (x, y or w) outside the GS guard band: the game skips the whole triangle.
fn outside_screen(p: &[Homogeneous; 3]) -> bool {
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
fn three_s16(ram: &[u8], array_value: u32, i: u32) -> [f32; 3] { std::array::from_fn(|c| s16_(ram, array_value.wrapping_add(6 * i + 2 * c as u32))) }
fn uv_s16(ram: &[u8], a: u32) -> [[f32; 2]; 3] {
    std::array::from_fn(|i| std::array::from_fn(|c| s16_(ram, a.wrapping_add(4 * i as u32 + 2 * c as u32)) / UV_UNIT))
}
/// The game's `bezier_eval_quad(a, b, c, t)`.
fn bezier(a: f32, b: f32, c: f32, t: f32) -> f32 { a * (1.0 - t) * (1.0 - t) + 2.0 * b * (1.0 - t) * t + c * t * t }
/// (min, max) starting from the game's bounds.
fn bounds(depart: [f32; 2], values_value: impl Iterator<Item = f32>) -> [f32; 2] {
    values_value.fold(depart, |[a, b], v| [a.min(v), b.max(v)])
}

/// `mesh_draw_read_dual_mode(mesh, model, light, fix, mode)`: ref/ffxdecomp overlays/group11/09311/
/// ovl_09311_mesh_draw.c. Magnifier over a copy of the screen: the texture covers the bounding rectangle on the screen of the
/// mesh, sampled from the position (camera frame, centred on the object) deformed by the normal; blend
/// (screen - background) x fix + background. The game calls the function twice (mode 1 then 0, same computations) and copies
/// the screen each time; here both layers read the same copy. Pure drawing, called by `jal` from
/// `orb_death_mesh_draw_cb`.
pub fn mesh_draw_read_dual_mode(a: &Call, ram: &[u8]) -> Vec<Sprite> {
    const STATE: State = State { without_z: false, write_z: true, repeat: false };
    const TRIANGLE: u32 = 0x1c;
    const GROUP: u32 = 0x10;
    let [mesh, model, light, fix, ..] = a.r;
    let (model, light) = (matrix_(ram, model), matrix_(ram, light));
    let mut view_value = product(&model, &matrix_(ram, CAMERA));
    let to_screen = product(&view_value, &matrix_(ram, SCREEN));
    view_value[3] = [0.0, 0.0, 0.0, view_value[3][3]];
    let (positions, normals) = (mesh.wrapping_add(u32_(ram, mesh + 8)), mesh.wrapping_add(u32_(ram, mesh + 0x0c)));
    let points = (u16_(ram, mesh + 0x12) as i16).max(0) as u32;
    let vertex_value = |i: u32| { let v = three_s16(ram, positions, i); [v[0], v[1], v[2], 1.0] };
    let projected: Vec<Homogeneous> = (0..points).map(|i| transform(&to_screen, vertex_value(i))).collect();
    let seen_value: Vec<[f32; 4]> = (0..points).map(|i| transform(&view_value, vertex_value(i))).collect();
    let [x0, x1] = bounds([100000.0, -100000.0], seen_value.iter().map(|v| v[0]));
    let [y0, y1] = bounds([100000.0, -100000.0], seen_value.iter().map(|v| v[1]));
    let [s0, s1] = bounds([1.0, -1.0], projected.iter().map(|p| (p[0] / p[3] - SCREEN_EDGE[0]) / SIDE_COPY));
    let [t0, t1] = bounds([1.0, -1.0], projected.iter().map(|p| (p[1] / p[3] - SCREEN_EDGE[1]) / SIDE_COPY));
    let (width_value, height_value) = (x1 - x0, y1 - y0);
    let mut output = Vec::new();
    if !(width_value > 0.0 && height_value > 0.0) { return output; }
    let color_value = [128, 128, 128, fix.min(255) as u8];
    let mut group = mesh.wrapping_add(u32_(ram, mesh + 4));
    let mut rest = (s16_(ram, mesh + 0x10) as i32).min(FACES_MAX as i32);
    while rest > 0 {
        let count_item = s16_(ram, group + 2) as i32;
        if count_item <= 0 { break; }
        let triangles = n::<1>(ram, group + 1)[0] == 1;
        for j in 0..if triangles { count_item as u32 } else { 0 } {
            let f = group + GROUP + TRIANGLE * j;
            let ids = indices(ram, f + 0x0c);
            if ids.iter().any(|&i| i >= points) { continue; }
            let p = ids.map(|i| projected[i as usize]);
            if outside_screen(&p) || orientation(&p) < 0.0 { continue; }
            let normal = indices(ram, f + 0x14);
            let uv = std::array::from_fn(|k| {
                let v = three_s16(ram, normals, normal[k]).map(|x| x / UV_UNIT);
                let q = transform(&light, [v[0], v[1], v[2], 1.0]);
                let vu = seen_value[ids[k] as usize];
                let u = (vu[0] * bezier(0.5, 1.0, 1.0, q[0].abs()) - x0) / width_value;
                let v = (vu[1] * bezier(0.5, 1.0, 1.0, q[1].abs()) - y0) / height_value;
                [s0 * (1.0 - u) + s1 * u, t0 * (1.0 - v) + t1 * v]
            });
            output.push(face(p, uv, [color_value; 3], TEX0_SCREEN, 0x64, STATE));
        }
        rest -= count_item;
        group += GROUP + if triangles { TRIANGLE * count_item as u32 } else { 0 };
    }
    output
}

// Fields of `Chr` (read in the game's accessors: Ch_GetPos 0x110220, Ch_GetFixHeight 0x1109b0,
// Ch_GetScaleY 0x1107c8, Ch_OptposGet 0x108910).
/// optPositions[i] (16 bytes each); fallback: the first, then the translation of the root bone.
const CHR_POINTS: u32 = 0x530;
const CHR_OS_ROOT_Y: u32 = 0x224;
/// Body point read by `effect_target_get_pos(_, _, 2)`.
const POINT_CENTER: u32 = 6;
const CHR_SCALE_Y: u32 = 0x64;
const CHR_HEIGHT: u32 = 0x4fc;
/// Height of `Ch_OptposGet(chr, i)`.
fn point_height(ram: &[u8], chr: u32, i: u32) -> f32 {
    for k in [i, 0] {
        let p = chr + CHR_POINTS + 16 * k;
        if f32_(ram, p + 12) != 0.0 { return f32_(ram, p + 4); }
    }
    f32_(ram, chr + CHR_OS_ROOT_Y)
}
/// Group type of the character meshes.
const TEXTURE_GROUP: u8 = 16;

/// `mesh_draw_height_band(chr, mdc, world, normal, colors, target_value, progress, fade)`: ref/ffxdecomp
/// overlays/draw_height_band_mesh.inc.c (Threaten). The model is redrawn lit; below the height `progress`
/// (band of 1/10 of the size) the colour goes from neutral (128) to the target colour. Not taken over: the fog.
/// Pure drawing. `f` = (f12 progress, f13 fade).
pub fn mesh_draw_height_band(a: &Call, ram: &mut [u8], tracking: &mut TrackingMdc) -> Batch {
    const NEUTRAL: f32 = 128.0;
    let mut batch_value = Batch::default();
    let [actor, mdc_, world, normal, colors, target_value, ..] = a.r;
    if actor == 0 { return batch_value; }
    mdc::envelope_complete(ram, actor, tracking);
    let ram = &*ram;
    let [progress, fade] = [a.f[0], a.f[1]];
    let size_value = f32_(ram, actor + CHR_HEIGHT) * f32_(ram, actor + CHR_SCALE_Y);
    let strip_value = size_value * 0.1;
    // Centre of the target: point 6 minus the half-size (`effect_target_get_pos` mode 2, module 9124 at 0x01b01dd8).
    let origin = point_height(ram, actor, POINT_CENTER) - size_value * 0.5;
    let threshold = origin + (1.0 - progress) * -4.0 + (size_value + 4.0) * progress;
    let slope = fade / strip_value;
    let (world, normal, colors, target_value) = (matrix_(ram, world), matrix_(ram, normal), matrix_(ram, colors), vec4_(ram, target_value));
    let directions = matrix_(ram, mdc::DIRECTIONS_LIGHT);
    let screen = game_screen(ram);
    for k in 0..(u16_(ram, mdc_ + 4) as u32).min(16) {
        let input = mdc_ + 0x10 + 16 * k;
        let (part, mat) = (u32_(ram, input), u32_(ram, input + 4));
        if part == 0 || mat == 0 { continue; }
        let locale = matrix_(ram, mat);
        let object = product(&locale, &world);
        let to_screen = product(&object, &screen);
        let to_light = product(&product(&locale, &normal), &directions);
        let (vertices, normals) = (part + u32_(ram, part + 8), part + u32_(ram, part + 0x0c));
        let count_value = u16_(ram, part + 0x12) as u32;
        let vertex_value = |i: u32| { let p = vec4_(ram, vertices + 16 * i); [p[0], p[1], p[2], 1.0] };
        let points: Vec<(Homogeneous, f32)> = (0..count_value).map(|i| (transform(&to_screen, vertex_value(i)), transform(&object, vertex_value(i))[1])).collect();
        let (mut group, mut rest) = (part + u32_(ram, part + 4), (s16_(ram, part + 0x10) as i32).min(FACES_MAX as i32));
        while rest > 0 {
            let count_item = s16_(ram, group + 2) as i32;
            if count_item <= 0 { break; }
            let textures = n::<1>(ram, group + 1)[0] == TEXTURE_GROUP;
            let tex0 = u32_(ram, group + 8) as u64 | (u32_(ram, group + 12) as u64) << 32;
            let tex0 = if textures { mdc::texture_character(ram, actor, tex0, tracking, &mut batch_value.textures) } else { 0 };
            let blend_value = n::<1>(ram, group + 0x10)[0];
            for j in 0..if textures { count_item as u32 } else { 0 } {
                let f = group + 0x20 + 0x1c * j;
                let ids = indices(ram, f);
                if ids.iter().any(|&i| i >= count_value) { continue; }
                let p = ids.map(|i| points[i as usize].0);
                if outside_screen(&p) || orientation(&p) >= 0.0 { continue; }
                let normal = indices(ram, f + 0x14);
                let tints = std::array::from_fn(|k| {
                    let y = points[ids[k] as usize].1;
                    let weight = if y >= threshold { 0.0 } else if threshold - y < strip_value { fade * (threshold - y) * slope } else { fade };
                    let base: [f32; 4] = std::array::from_fn(|c| NEUTRAL * (1.0 - weight) + target_value[c] * weight);
                    let v = vec4_(ram, normals + 16 * normal[k]);
                    let l = transform(&to_light, [v[0], v[1], v[2], 0.0]).map(|x| x.max(0.0));
                    let c = transform(&colors, [l[0], l[1], l[2], 1.0]);
                    [byte(c[0] * base[0]), byte(c[1] * base[1]), byte(c[2] * base[2]), byte(base[3])]
                });
                batch_value.sprites.push(face(p, uv_s16(ram, f + 8), tints, tex0, blend_value, State { without_z: false, write_z: true, repeat: false }));
            }
            rest -= count_item;
            group += 0x20 + if textures { 0x1c * count_item as u32 } else { 0 };
        }
    }
    batch_value
}

// `Particle` and `Triangle` of ref/ffxdecomp overlays/triangle_particle_mesh.h.
const PARTICLE_SIZE: u32 = 0x80;
const TRIANGLE_SIZE: u32 = 0x20;

/// `sceVu0RotMatrixY` then `X` on the identity, then translation (row vector).
fn frame_of_reference_particle(angle_x: f32, angle_y: f32, position: [f32; 3]) -> Mat4 {
    let turn = |a: usize, b: usize, angle: f32| { let (s, c) = angle.sin_cos(); let mut m = IDENTITY; m[a][a] = c; m[a][b] = s; m[b][a] = -s; m[b][b] = c; m };
    let mut m = product(&turn(2, 0, angle_y), &turn(1, 2, angle_x));
    m[3] = [position[0], position[1], position[2], 1.0];
    m
}
fn wrap(a: f32) -> f32 {
    use std::f32::consts::{PI, TAU};
    if a > PI { a - TAU } else if a < -PI { a + TAU } else { a }
}

/// `triangle_particles_update_draw(mesh, particles, model, alpha)`: ref/ffxdecomp
/// overlays/group11/09392/ovl_09392_draw_triangle_particles.c (Metamorphosis). Each triangle of the mesh is a
/// particle that spins, spreads out and fades; additive, without depth writing, without back-face rejection.
/// NOT skippable: the function advances the particles and its result ends the task. Here we compute, without
/// writing it, the state it is going to draw. Called by `jal` from `metamorphosis1_shatter_draw_task`.
pub fn triangle_particles_update_draw(a: &Call, ram: &[u8]) -> Vec<Sprite> {
    const STATE: State = State { without_z: false, write_z: false, repeat: true };
    let [mesh, mut particle, model, alpha, ..] = a.r;
    let to_screen = product(&matrix_(ram, model), &game_screen(ram));
    let vertices = mesh.wrapping_add(u32_(ram, mesh + 8));
    let mut group = mesh.wrapping_add(u32_(ram, mesh + 4));
    let mut rest = (s16_(ram, mesh + 0x10) as i32).min(FACES_MAX as i32);
    let mut output = Vec::new();
    while rest > 0 {
        let count_item = s16_(ram, group + 2) as i32;
        if count_item <= 0 { break; }
        let triangles = n::<1>(ram, group + 1)[0] == 2;
        let tex0 = u32_(ram, group + 8) as u64 | (u32_(ram, group + 12) as u64) << 32;
        for j in 0..if triangles { count_item as u32 } else { 0 } {
            let (f, q) = (group + 0x10 + TRIANGLE_SIZE * j, particle);
            particle = particle.wrapping_add(PARTICLE_SIZE);
            let (life, remaining) = (u32_(ram, q + 0x74) as i32, u32_(ram, q + 0x78) as i32);
            if remaining <= 0 || life == 0 { continue; }
            let three = |o: u32| -> [f32; 3] { let v = vec4_(ram, q + o); [v[0], v[1], v[2]] };
            let [center, gap, angles, speed, acceleration, rotation, brake] = [0, 0x10, 0x20, 0x30, 0x40, 0x50, 0x60].map(three);
            let speed: [f32; 3] = std::array::from_fn(|i| speed[i] + acceleration[i]);
            let gap: [f32; 3] = std::array::from_fn(|i| gap[i] + speed[i]);
            let rotation: [f32; 3] = std::array::from_fn(|i| rotation[i] + brake[i]);
            // As the game: the rotation is added once to x, y, z then again, with fallback, to x and y.
            let [ax, ay]: [f32; 2] = std::array::from_fn(|i| wrap(angles[i] + rotation[i] + rotation[i]));
            let frame_of_reference = frame_of_reference_particle(ax, ay, std::array::from_fn(|i| center[i] + gap[i]));
            let local = product(&frame_of_reference, &to_screen);
            let p: [Homogeneous; 3] = indices(ram, f + 0x0c).map(|i| {
                let v = three_s16(ram, vertices, i);
                transform(&local, [v[0] - center[0], v[1] - center[1], v[2] - center[2], 1.0])
            });
            if outside_screen(&p) { continue; }
            let opacity = (alpha as i32 * (remaining - 1) / life).clamp(0, 255) as u8;
            output.push(face(p, uv_s16(ram, f + 0x14), [[128, 128, 128, opacity]; 3], tex0, 0x48, STATE));
        }
        rest -= count_item;
        group += 0x10 + if triangles { TRIANGLE_SIZE * count_item as u32 } else { 0 };
    }
    output
}

// g_ChrPool and its number of actors (same values as `modules_lames`).
const ACTORS: u32 = 0x0030_0664;
const ACTORS_COUNT: u32 = 0x0030_0668;
const ACTOR_SIZE: u32 = 0x840;
const ACTORS_MAX: u32 = 64;

/// Character whose material carries this TEX0 (the module places its texture in VRAM before calling the drawing).
pub(crate) fn texture_actor(ram: &[u8], tex0: u64) -> Option<u32> {
    let reserve = u32_(ram, ACTORS);
    if reserve == 0 { return None; }
    (0..u32_(ram, ACTORS_COUNT).min(ACTORS_MAX)).map(|i| reserve + ACTOR_SIZE * i).find(|&c| crate::characters::texture_tex0(ram, c, tex0).is_some())
}

// `F4bTri` of ref/ffxdecomp overlays/group11/09044/ovl_09044_8e08.c: TEX0, three (u, v), three world positions.
const PIECE_SIZE: u32 = 0x80;
const PIECES: u32 = 0x40;
const PIECES_MAX: u32 = 0x4000;

/// `opus_subdiv_mesh_draw(triangles, sub, node_value, world, mtx1, mtx2)`: ref/ffxdecomp overlays/group11/09044/
/// ovl_09044_8e08.c. Model cut into pieces (already in the world frame) that disappears from a point: full opacity
/// inside `radius_value - strip_value`, zero beyond `radius_value` (distance in the yz plane). Blend = byte `sub->bC2`
/// (FIX `sub->bC3`). NOT skippable: the function marks in each piece (b09) those being faded, which
/// the spark emitter reads back. Called by `jal` by the module's command interpreter (case 0x5000).
pub fn opus_subdiv_mesh_draw(a: &Call, ram: &[u8], tracking: &mut TrackingMdc) -> Batch {
    let [pieces, sub, node_value, _world, mtx1, mtx2, ..] = a.r;
    let to_screen = product(&matrix_(ram, mtx1), &matrix_(ram, mtx2));
    let point = vec4_(ram, node_value + 0x90);
    let (radius_value, strip_value) = (f32_(ram, node_value + 0x30), f32_(ram, node_value + 0x34));
    let full_value = (radius_value - strip_value).max(0.0);
    let slope = if strip_value >= 0.1 { 128.0 / strip_value } else { 0.0 };
    let (blend_value, fixed) = fixed_blend(n::<1>(ram, sub + 0xc2)[0], n::<1>(ram, sub + 0xc3)[0]);
    let mut batch_value = Batch::default();
    let mut actor = None;
    for k in 0..(u16_(ram, pieces) as u32).min(PIECES_MAX) {
        let m = pieces + PIECES + PIECE_SIZE * k;
        let vertices: [[f32; 4]; 3] = std::array::from_fn(|i| vec4_(ram, m + 0x40 + 16 * i as u32));
        let alphas = vertices.map(|s| {
            let (dy, dz) = (s[1] - point[1], s[2] - point[2]);
            let d = (dy * dy + dz * dz).sqrt();
            if d >= radius_value { 0.0 } else if d <= full_value { 128.0 } else { (radius_value - d) * slope }
        });
        let p: [Homogeneous; 3] = vertices.map(|s| transform(&to_screen, [s[0], s[1], s[2], 1.0]));
        if p.iter().any(|c| c[3] <= 0.0) || alphas.iter().all(|&v| v < 1.0) { continue; }
        let tex0_game = u32_(ram, m) as u64 | (u32_(ram, m + 4) as u64) << 32;
        if actor.is_none() { actor = texture_actor(ram, tex0_game); }
        // Without a character found, the game's TEX0 is kept as it is.
        let tex0 = actor.map_or(tex0_game, |c| mdc::texture_character(ram, c, tex0_game, tracking, &mut batch_value.textures));
        let uv = std::array::from_fn(|i| { let q = vec4_(ram, m + 0x10 + 16 * i as u32); [q[0], q[1]] });
        let tints = alphas.map(|v| [128, 128, 128, fixed.unwrap_or(byte(v))]);
        batch_value.sprites.push(face(p, uv, tints, tex0, blend_value, State { without_z: false, write_z: true, repeat: false }));
    }
    batch_value
}

// `P3Edge` of ref/ffxdecomp overlays/p3_overlay.h.
const PARTICLES_EDGE: u32 = 0x740;
const EDGE_SIZE: u32 = 0x58;

/// `opus_screen_edge_draw(task, sub, field, position, packet)`: ref/ffxdecomp overlays/group11/09044/
/// ovl_09044_01b02978.c. 1856 one-pixel lines, from a centre towards the edge of the image, textured with a copy of
/// the screen that slides into place (t0). Blend `sub->bC2` / FIX `sub->bC3`, opacities of the two ends in
/// `sub->params[1].z` and `.w`. NOT skippable (the function advances t0 and t1). Here we compute the t0 it is going
/// to write. The lines become one-pixel-wide bands.
pub fn opus_screen_edge_draw(a: &Call, ram: &[u8]) -> Vec<Sprite> {
    const PAUSE: u32 = 0x212;
    let [task, sub, field, position, ..] = a.r;
    let pause = u16_(ram, task + PAUSE) != 0;
    let center = [f32_(ram, position), f32_(ram, position + 4)];
    let (blend_value, fixed) = fixed_blend(n::<1>(ram, sub + 0xc2)[0], n::<1>(ram, sub + 0xc3)[0]);
    let alphas = [f32_(ram, sub + 0x48), f32_(ram, sub + 0x4c)].map(|v| fixed.unwrap_or(byte(v)));
    let mut output = Vec::with_capacity(PARTICLES_EDGE as usize);
    for k in 0..PARTICLES_EDGE {
        let p = field + 0x20 + EDGE_SIZE * k;
        let f = |o: u32| f32_(ram, p + o);
        let mut t0 = f(0x48);
        if !pause { t0 = (t0 + f(0x4c)).min(1.0); }
        let [dx, dy, u, v] = [f(0x30), f(0x34), f(0x38), f(0x3c)];
        let tips = [[(f(0) + center[0]).trunc(), (f(4) + center[1]).trunc()], [f(0x10).trunc(), f(0x14).trunc()]];
        let uv = [[(u - dx) * t0 + dx, (v - dy) * t0 + dy], [u, v]];
        let d = [tips[1][0] - tips[0][0], tips[1][1] - tips[0][1]];
        let length_value = (d[0] * d[0] + d[1] * d[1]).sqrt();
        if !(length_value > 0.0) { continue; }
        let through = [-d[1] * 0.5 / length_value, d[0] * 0.5 / length_value];
        let corner = |b: usize, s: f32| -> Homogeneous { [tips[b][0] + s * through[0], tips[b][1] + s * through[1], 0.0, 1.0] };
        let color_value = |b: usize| [128, 128, 128, alphas[b]];
        output.push(Sprite { corners: [corner(0, -1.0), corner(0, 1.0), corner(1, -1.0), corner(1, 1.0)], uv: [uv[0], uv[0], uv[1], uv[1]],
            colors: [color_value(0), color_value(0), color_value(1), color_value(1)], repeat: false, tex0: TEX0_SCREEN, anime: None, blend_value, emitter_value: 0, without_z: true, write_z: false, ident: 0, mist: Default::default() });
    }
    output
}

#[cfg(test)]
mod trials {
    use super::*;
    use crate::{mdc::DIRECTIONS_LIGHT, module_particles::signature};
    use std::collections::BTreeSet;

    const M: u32 = 0x0100_0000;
    struct Ram(Vec<u8>);
    impl Ram {
        /// Identity camera, screen centred at (2048, 2048).
        fn new_data() -> Ram {
            let mut r = Ram(vec![0; 0x0200_0000]);
            r.matrix(CAMERA, IDENTITY);
            r.matrix(SCREEN, screen_center());
            r
        }
        fn bytes_value(&mut self, a: u32, v: &[u8]) { self.0[a as usize..a as usize + v.len()].copy_from_slice(v); }
        fn word_value(&mut self, a: u32, v: u32) { self.bytes_value(a, &v.to_le_bytes()); }
        fn halves(&mut self, a: u32, v: &[i16]) { for (i, x) in v.iter().enumerate() { self.bytes_value(a + 2 * i as u32, &x.to_le_bytes()); } }
        fn floats(&mut self, a: u32, v: &[f32]) { for (i, x) in v.iter().enumerate() { self.word_value(a + 4 * i as u32, x.to_bits()); } }
        fn matrix(&mut self, a: u32, m: Mat4) { for (i, l) in m.iter().enumerate() { self.floats(a + 16 * i as u32, l); } }
    }
    fn screen_center() -> Mat4 { let mut e = IDENTITY; e[3] = [2048.0, 2048.0, 0.0, 1.0]; e }
    fn call(r: [u32; 8], f: [f32; 2]) -> Call { let mut a = Call { r, ..Default::default() }; a.f[..2].copy_from_slice(&f); a }
    fn pixels(s: &Sprite) -> [[f32; 2]; 3] { std::array::from_fn(|i| [s.corners[i][0] / s.corners[i][3], s.corners[i][1] / s.corners[i][3]]) }

    #[test]
    fn double_mode_magnifier() {
        let mut r = Ram::new_data();
        let (mesh, model, light) = (M, M + 0x1000, M + 0x1100);
        r.matrix(model, IDENTITY);
        for (o, v) in [(4, 0x40), (8, 0x100), (0x0c, 0x140)] { r.word_value(mesh + o, v); }
        r.halves(mesh + 0x10, &[1, 3, 1]);
        r.bytes_value(mesh + 0x41, &[1]);
        r.halves(mesh + 0x42, &[1]);
        r.halves(mesh + 0x50 + 0x0c, &[0, 2, 1]);
        r.halves(mesh + 0x100, &[0, 0, 0, 0, 10, 0, 10, 0, 0]);
        // Null light: bezier(0) = 0.5.
        let s = mesh_draw_read_dual_mode(&call([mesh, model, light, 64, 1, 0, 0, 0], [0.0; 2]), &r.0);
        assert_eq!(s.len(), 1);
        assert_eq!(pixels(&s[0]), [[2048.0, 2048.0], [2058.0, 2048.0], [2048.0, 2058.0]]);
        assert_eq!(s[0].uv[..3], [[0.5, 0.40625], [0.509765625, 0.40625], [0.5, 0.416015625]]);
        assert_eq!((s[0].tex0, s[0].blend_value, s[0].colors[0]), (TEX0_SCREEN, 0x64, [128, 128, 128, 64]));
    }

    #[test]
    fn colors_strip_height() {
        let mut r = Ram::new_data();
        let (chr, mdc_, part, id, colors, target_value) = (M, M + 0x1000, M + 0x2000, M + 0x3000, M + 0x3100, M + 0x3200);
        r.floats(chr + CHR_HEIGHT, &[10.0]);
        r.floats(chr + CHR_SCALE_Y, &[1.0]);
        r.floats(chr + CHR_POINTS + 16 * POINT_CENTER, &[0.0, 5.0, 0.0, 1.0]);
        r.halves(mdc_ + 4, &[1]);
        r.word_value(mdc_ + 0x10, part);
        r.word_value(mdc_ + 0x14, id);
        r.matrix(id, IDENTITY);
        r.matrix(DIRECTIONS_LIGHT, IDENTITY);
        // Ambient only, equal to 1.
        let mut c = [[0.0; 4]; 4];
        c[3] = [1.0, 1.0, 1.0, 0.0];
        r.matrix(colors, c);
        r.floats(target_value, &[80.0, 80.0, 220.0, 128.0]);
        for (o, v) in [(4, 0x40), (8, 0x100), (0x0c, 0x140)] { r.word_value(part + o, v); }
        r.halves(part + 0x10, &[1, 3]);
        let g = part + 0x40;
        r.bytes_value(g + 1, &[TEXTURE_GROUP]);
        r.halves(g + 2, &[1]);
        r.bytes_value(g + 0x10, &[0x44]);
        r.halves(g + 0x20, &[0, 1, 2]);
        r.halves(g + 0x28, &[0, 0, 4096, 0, 0, 2048]);
        for (i, p) in [[0.0, 0.0], [0.0, 10.0], [10.0, 4.5]].iter().enumerate() { r.floats(part + 0x100 + 16 * i as u32, &[p[0], p[1], 0.0, 1.0]); }
        // origin = 5 - 10/2 = 0; threshold = 0 + 0.5 x -4 + 14 x 0.5 = 5; band = 1.
        let a = call([chr, mdc_, id, id, colors, target_value, 0, 0], [0.5, 1.0]);
        let batch_value = mesh_draw_height_band(&a, &mut r.0, &mut TrackingMdc::default());
        assert_eq!(batch_value.sprites.len(), 1);
        let s = &batch_value.sprites[0];
        assert_eq!(s.colors[..3], [[80, 80, 220, 128], [128, 128, 128, 128], [104, 104, 174, 128]]);
        assert_eq!(s.uv[..3], [[0.0, 0.0], [1.0, 0.0], [0.0, 0.5]]);
        assert_eq!(s.blend_value, 0x44);
    }

    #[test]
    fn particles_triangles_next_state() {
        let mut r = Ram::new_data();
        let (mesh, particle, id) = (M, M + 0x1000, M + 0x2000);
        r.matrix(id, IDENTITY);
        r.word_value(mesh + 4, 0x40);
        r.word_value(mesh + 8, 0x100);
        r.halves(mesh + 0x10, &[1]);
        r.bytes_value(mesh + 0x41, &[2]);
        r.halves(mesh + 0x42, &[1]);
        r.halves(mesh + 0x50 + 0x0c, &[0, 1, 2]);
        r.halves(mesh + 0x100, &[0, 0, 0, 0, 10, 0, 10, 0, 0]);
        r.floats(particle + 0x10, &[100.0, 0.0, 0.0]);
        r.floats(particle + 0x30, &[1.0, 0.0, 0.0]);
        r.floats(particle + 0x40, &[1.0, 0.0, 0.0]);
        r.word_value(particle + 0x74, 10);
        r.word_value(particle + 0x78, 6);
        let before_value = r.0.clone();
        let s = triangle_particles_update_draw(&call([mesh, particle, id, 128, 0, 0, 0, 0], [0.0; 2]), &r.0);
        assert!(before_value == r.0);
        assert_eq!(s.len(), 1);
        // speed 1 + 1 = 2, gap 100 + 2 = 102; opacity 128 x 5 / 10.
        assert_eq!(pixels(&s[0]), [[2150.0, 2048.0], [2150.0, 2058.0], [2160.0, 2048.0]]);
        assert_eq!((s[0].colors[0], s[0].blend_value, s[0].write_z), ([128, 128, 128, 64], 0x48, false));
        r.word_value(particle + 0x78, 0);
        assert!(triangle_particles_update_draw(&call([mesh, particle, id, 128, 0, 0, 0, 0], [0.0; 2]), &r.0).is_empty());
    }

    #[test]
    fn pieces_fade_per_distance() {
        let mut r = Ram::new_data();
        let (pieces, sub, node_value, id, screen) = (M, M + 0x1000, M + 0x2000, M + 0x3000, M + 0x3100);
        r.matrix(id, IDENTITY);
        r.matrix(screen, screen_center());
        r.halves(pieces, &[1]);
        r.bytes_value(sub + 0xc2, &[0x44]);
        r.floats(node_value + 0x30, &[10.0, 5.0]);
        let m = pieces + 0x40;
        r.word_value(m, 0x1234);
        for (i, p) in [[0.0, 0.0, 0.0], [0.0, 6.0, 0.0], [10.0, 0.0, 12.0]].iter().enumerate() { r.floats(m + 0x40 + 16 * i as u32, p); }
        r.floats(m + 0x20, &[0.5, 0.25]);
        let batch_value = opus_subdiv_mesh_draw(&call([pieces, sub, node_value, id, id, screen, 0, 0], [0.0; 2]), &r.0, &mut TrackingMdc::default());
        assert_eq!(batch_value.sprites.len(), 1);
        let s = &batch_value.sprites[0];
        assert_eq!(pixels(s), [[2048.0, 2048.0], [2048.0, 2054.0], [2058.0, 2048.0]]);
        // Distances 0, 6 and 12; radius 10, band 5: 128, (10 - 6) x 25.6, 0.
        assert_eq!([s.colors[0][3], s.colors[1][3], s.colors[2][3]], [128, 102, 0]);
        assert_eq!((s.tex0, s.uv[1]), (0x1234, [0.5, 0.25]));
        // FIX factor: same blend, FIX opacity everywhere.
        r.bytes_value(sub + 0xc2, &[0x64, 40]);
        let batch_value = opus_subdiv_mesh_draw(&call([pieces, sub, node_value, id, id, screen, 0, 0], [0.0; 2]), &r.0, &mut TrackingMdc::default());
        assert_eq!((batch_value.sprites[0].blend_value, batch_value.sprites[0].colors.map(|c| c[3])), (0x44, [40; 4]));
    }

    #[test]
    fn screen_edge_first_trait() {
        let mut r = Ram::new_data();
        let (task, sub, field, position) = (M, M + 0x1000, M + 0x10000, M + 0x2000);
        r.floats(position, &[10.0, 20.0]);
        r.bytes_value(sub + 0xc2, &[0x44]);
        r.floats(sub + 0x48, &[100.0, 50.0]);
        let p = field + 0x20;
        r.floats(p, &[2000.0, 2000.0]);
        r.floats(p + 0x10, &[2010.0, 2120.0]);
        r.floats(p + 0x30, &[1.0, 1.0, 0.0, 0.0]);
        r.floats(p + 0x48, &[0.5, 0.25]);
        let s = opus_screen_edge_draw(&call([task, sub, field, position, 0, 0, 0, 0], [0.0; 2]), &r.0);
        assert_eq!(s.len(), PARTICLES_EDGE as usize);
        assert_eq!(s[0].corners[0], [2010.5, 2020.0, 0.0, 1.0]);
        assert_eq!(s[0].corners[3], [2009.5, 2120.0, 0.0, 1.0]);
        // t0 = 0.5 + 0.25 : (0 - 1) x 0.75 + 1.
        assert_eq!((s[0].uv[0], s[0].uv[2]), ([0.25, 0.25], [0.0, 0.0]));
        assert_eq!((s[0].colors[0][3], s[0].colors[2][3]), (100, 50));
        // When paused, t0 does not move.
        r.halves(task + 0x212, &[1]);
        let s = opus_screen_edge_draw(&call([task, sub, field, position, 0, 0, 0, 0], [0.0; 2]), &r.0);
        assert_eq!(s[0].uv[0], [0.5, 0.5]);
    }

    /// (name, declared signature, address in the first module, ISO modules where the code must be found).
    const EXPECTED: &[(&str, u64, u32, &[u32])] = &[
        ("mesh_draw_lit_dual_mode", SIGNATURE_DOUBLE_MODE, 0x01b00c48, &[9339]),
        ("mesh_draw_height_band", SIGNATURE_STRIP_HEIGHT, 0x01b00588, &[9124, 9136]),
        ("opus_subdiv_mesh_draw", SIGNATURE_PIECES, 0x01b08e08, &[9072, 9093, 9094, 9095, 9096, 9097, 9098, 9099, 9100, 9101, 9102, 9103, 9106, 9107, 9108, 9109, 9110, 9111, 9141, 9145, 9190, 9191, 9194, 9195, 9196, 9197, 9202, 9203, 9208, 9209, 9210, 9211, 9212, 9213, 9214, 9215, 9220, 9223, 9226, 9229, 9230, 9232, 9233, 9239, 9241, 9242, 9247, 9262, 9280, 9307, 9308, 9309, 9310, 9328, 9331, 9333, 9336, 9337, 9349, 9350, 9351, 9352, 9353, 9354, 9355, 9361, 9362, 9366, 9368, 9374, 9378, 9381, 9387, 9391, 9392, 9393, 9395, 9396, 9398, 9399, 9400, 9401, 9412, 9416, 9417, 9418, 9427, 9430, 9458, 9490, 9494, 9508, 9509, 9510, 9557, 9588, 9625, 9641, 9653, 9654, 9664, 9665, 9667, 9676, 9679, 9680, 9687, 9694, 9695, 9696, 9697, 9698, 9699, 9700, 9701, 9702, 9703, 9704, 9705, 9706, 9707, 9708, 9709, 9712, 9742, 9771, 9778, 9781, 9782, 9784]),
        ("opus_screen_edge_draw", SIGNATURE_EDGE_SCREEN, 0x01b02978, &[9072, 9093, 9094, 9095, 9096, 9097, 9098, 9099, 9100, 9101, 9102, 9103, 9106, 9107, 9108, 9109, 9110, 9111, 9141, 9145, 9190, 9191, 9194, 9195, 9196, 9197, 9202, 9203, 9208, 9209, 9210, 9211, 9212, 9213, 9214, 9215, 9220, 9223, 9226, 9229, 9230, 9232, 9233, 9239, 9241, 9242, 9247, 9262, 9280, 9307, 9308, 9309, 9310, 9328, 9331, 9333, 9336, 9337, 9349, 9350, 9351, 9352, 9353, 9354, 9355, 9361, 9362, 9363, 9366, 9368, 9374, 9378, 9381, 9387, 9391, 9392, 9393, 9395, 9396, 9398, 9399, 9400, 9401, 9412, 9416, 9417, 9418, 9427, 9430, 9458, 9490, 9494, 9508, 9509, 9510, 9557, 9588, 9625, 9641, 9653, 9654, 9664, 9665, 9667, 9676, 9679, 9680, 9687, 9694, 9695, 9696, 9697, 9698, 9699, 9700, 9701, 9702, 9703, 9704, 9705, 9706, 9707, 9708, 9709, 9712, 9742, 9771, 9778, 9781, 9782, 9784]),
        ("triangle_particles_update_draw", SIGNATURE_PARTICLES_TRIANGLES, 0x01b01ad0, &[9420]),
    ];

    #[test]
    fn signatures_in_modules_iso() {
        const BASE: usize = 0x01b0_0000;
        let path_value = std::env::var("FFX_ISO").unwrap_or_default();
        let Ok(mut iso) = ffx_assets::iso::Iso::open_data(path_value.as_ref()) else { eprintln!("ISO missing: not checked"); return };
        let mut ram = vec![0u8; 0x0200_0000];
        let mut found_value: Vec<BTreeSet<u32>> = vec![BTreeSet::new(); EXPECTED.len()];
        for i in 9000..9800u32 {
            let Some(e) = iso.inputs.get(i as usize).copied() else { break };
            if e.separator || e.disc_size == 0 { continue; }
            let Ok(m) = iso.read_data(i) else { continue };
            let l = m.len().min(ram.len() - BASE);
            ram[BASE..].fill(0);
            ram[BASE..BASE + l].copy_from_slice(&m[..l]);
            for a in EXPECTED { if a.3[0] == i { assert_eq!(signature(&ram, a.2), a.1, "{} : signature declaree", a.0); } }
            for p in (0..l.saturating_sub(4)).step_by(4) {
                let w = u32_(&ram, (BASE + p) as u32);
                if w >> 16 != 0x27bd || w & 0x8000 == 0 { continue; }
                let s = signature(&ram, (BASE + p) as u32);
                if let Some(k) = EXPECTED.iter().position(|a| a.1 == s) { found_value[k].insert(i); }
            }
        }
        for (k, a) in EXPECTED.iter().enumerate() {
            assert_eq!(found_value[k], a.3.iter().copied().collect::<BTreeSet<_>>(), "{}", a.0);
        }
    }
}
