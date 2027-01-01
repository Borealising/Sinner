//! Minimap: background, grid, place plan, markers and player, read from the game's RAM.
//!
//! Origin: ref/ffxdecomp/src/game/rc/bg/rcbgGuide.c (rcbgGuideUpdateEx), rcbgDebug.c (rcPrim*) and
//! atel/atel_148F40.c (AtelGetGuideMapActorInfo). The plan is the walk mesh of the place; its matrix
//! to the screen is the one the game has just computed (`RcbgGuide.matrix`).
use crate::backdrops::{f32_, i32_, scene, WORK_PRINCIPAL};
use crate::interface::{u16_, u32_, u8_, ElementInterface, BlendInterface, GS_OFFSET, SCREEN_LOGICAL};
use std::f32::consts::TAU;

mod interaction;
pub use interaction::field_action;

/// `g_GuideFlags`: bit 0 shown, bit 8 plan visible; then size, position of the centre.
const FLAGS: usize = 0x313720;
const SIZE: usize = 0x313728;
const POSITION: usize = 0x31372c;
/// `g_RcbgGuideFadeAlpha` : 0 a 128.
const FADE: usize = 0x313748;
/// `g_RcbgGuideColorTable`: RGBA colours as floats; entry 3 is the player, entry 5 its circle.
const COLORS: usize = 0x313750;
const PLAYER_COLOR: usize = 3;
const CIRCLE_COLOR: usize = 5;
/// `g_AtelCtrlWorks[0]` (EvGameState): the place's script.
const SCRIPT_PLACE: usize = 0x58d450;

/// Sizes of the script's actor structures, according to their kind (atel_13A940.c, AtelGetBasicWork).
const ACTOR_COMPLETE: usize = 0xb58;
const ACTOR_BACKGROUND: usize = 0x558;
const ACTOR_LINE: usize = 0x5b8;
const ACTOR_LINE_EVENT: usize = 0x2e8;

/// Grid step and marker sizes (rcbgGuideUpdateEx); height = 7/6: non-square pixels.
const GRID_STEP: [f32; 2] = [32.0, 34.0];
const REPORT_PIXEL: f32 = 7.0 / 6.0;
const TRIANGLE_RADIUS: f32 = 6.0;
const CIRCLE_RADIUS: f32 = 10.0;
/// Angles of the three vertices of the triangle (`g_RcPrimTriAngles`, 65536 = one turn) and darkening of its base.
const ANGLES_TRIANGLE: [i32; 3] = [0x4000, 0xa38e, 0xdc71];
const SHADOW_BASE: f32 = 176.0 / 256.0;
/// Additive tint of the plan: vertex colour x 0x20,0x20,0x40 / 128, alpha 0x60.
const TINT_PLAN: [u32; 3] = [0x20, 0x20, 0x40];
const ALPHA_PLAN: u32 = 0x60;
/// Origin of the screen in the game's projection space.
const ORIGIN: [f32; 2] = [2048.0 - SCREEN_LOGICAL[0] / 2.0, 2048.0 - SCREEN_LOGICAL[1] / 2.0];

type Point = [f32; 2];
type Matrix = [[f32; 4]; 4];

fn project(m: &Matrix, p: [f32; 3]) -> Point {
    let c = |j: usize| p[0] * m[0][j] + p[1] * m[1][j] + p[2] * m[2][j] + m[3][j];
    let w = c(3);
    [c(0) / w - ORIGIN[0], c(1) / w - ORIGIN[1]]
}

/// Colour 0..255 (truncated integers, as the game), alpha 128 = opaque.
fn tint(c: [f32; 4], light: f32) -> [u8; 4] {
    std::array::from_fn(|k| (if k < 3 { c[k] * light } else { c[3] }) as u8)
}

/// Traces into the queue, within the bounds of the minimap. Game coordinates: `GS_OFFSET` is added here.
struct Trace<'a> { file: &'a mut Vec<ElementInterface>, slice_value: [u16; 4] }

impl Trace<'_> {
    fn quad(&mut self, corners: [Point; 4], colors: [[u8; 4]; 4], blend_value: BlendInterface) {
        let corners = corners.map(|p| p.map(|v| v + GS_OFFSET));
        self.file.push(ElementInterface { blend_value, slice_value: self.slice_value, ..ElementInterface::shape(corners, colors) });
    }
    /// `rcPrimBox`.
    fn box_value(&mut self, [x, y]: Point, l: f32, h: f32, color_value: [f32; 4]) {
        let (l, h) = (l * 0.5, h * 0.5);
        self.quad([[x - l, y - h], [x + l, y - h], [x - l, y + h], [x + l, y + h]], [tint(color_value, 1.0); 4], BlendInterface::Alpha);
    }
    /// `rcPrimLine`: one logical pixel line, sharp at any resolution.
    fn trait_(&mut self, a: Point, b: Point, color_value: [f32; 4]) {
        let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
        let l = (dx * dx + dy * dy).sqrt().max(1e-3);
        let (nx, ny) = (-dy / l * 0.5, dx / l * 0.5);
        self.quad([[a[0] + nx, a[1] + ny], [b[0] + nx, b[1] + ny], [a[0] - nx, a[1] - ny], [b[0] - nx, b[1] - ny]], [tint(color_value, 1.0); 4], BlendInterface::Alpha);
    }
    /// `rcPrimCircleLine` : 16 segments.
    fn circle(&mut self, c: Point, radius_value: f32, color_value: [f32; 4]) {
        let point = |i: usize| { let (s, k) = (i as f32 / 16.0 * TAU).sin_cos(); [c[0] + s * radius_value, c[1] + k * radius_value * REPORT_PIXEL] };
        for i in 0..16 {
            self.trait_(point(i), point(i + 1), color_value);
        }
    }
    /// `rcPrimTri`: arrowhead in the direction `angle`, darkened base.
    fn triangle(&mut self, c: Point, radius_value: f32, angle: f32, color_value: [f32; 4]) {
        let base = (angle * 65536.0 / TAU) as i32;
        let p = ANGLES_TRIANGLE.map(|a| {
            let (s, k) = ((base.wrapping_add(a) & 0xffff) as f32 / 65536.0 * TAU).sin_cos();
            [c[0] + s * radius_value, c[1] + k * radius_value * REPORT_PIXEL]
        });
        let (clear, dark) = (tint(color_value, 1.0), tint(color_value, SHADOW_BASE));
        self.quad([p[0], p[1], p[2], p[2]], [clear, dark, dark, dark], BlendInterface::Alpha);
    }
    /// `rcPrimBatu` : croix.
    fn cross(&mut self, [x, y]: Point, size_value: f32, color_value: [f32; 4]) {
        let (l, li) = (size_value * 0.5, size_value / 3.0);
        let (h, hi) = (l * REPORT_PIXEL, li * REPORT_PIXEL);
        let t = [tint(color_value, 1.0); 4];
        self.quad([[x - l, y - hi], [x - li, y - h], [x + li, y + h], [x + l, y + hi]], t, BlendInterface::Alpha);
        self.quad([[x + li, y - h], [x + l, y - hi], [x - l, y + hi], [x - li, y + h]], t, BlendInterface::Alpha);
    }
}

/// `GuideMapActorInfo` and the ends of the lines.
struct FrameOfReference { flags_value: u32, position: [f32; 3], direction: f32, tips: Option<[[f32; 3]; 2]> }

fn actor_counts(ram: &[u8]) -> (usize, usize, usize) {
    let count_data = |d: usize| u16_(ram, SCRIPT_PLACE + d) as usize;
    let (total, lines_value, backgrounds, events) = (count_data(0x0c), count_data(0x14), count_data(0x16), count_data(0x18));
    let complete = total.saturating_sub(lines_value + backgrounds + events);
    (complete, backgrounds, lines_value)
}

/// Only full Atel actors can own field characters. The actor ID is not a Chr pool index.
pub(crate) fn controlled_character(ram: &[u8]) -> Option<u32> {
    let id = u16_(ram, SCRIPT_PLACE + 0x0a) as usize;
    let base = crate::place(u32_(ram, SCRIPT_PLACE + 0x1c));
    if base == 0 || id >= actor_counts(ram).0 { return None; }
    let a = base + id * ACTOR_COMPLETE;
    (a + ACTOR_COMPLETE <= ram.len()).then(|| u32_(ram, a + 0x9c))
}

/// `AtelGetBasicWork`.
fn actor(ram: &[u8], n: usize) -> usize {
    let (complete, backgrounds, lines_value) = actor_counts(ram);
    let rest = n.saturating_sub(complete);
    let (f, rest) = (rest.min(backgrounds), rest.saturating_sub(backgrounds));
    let (l, e) = (rest.min(lines_value), rest.saturating_sub(lines_value));
    u32_(ram, SCRIPT_PLACE + 0x1c) as usize + n.min(complete) * ACTOR_COMPLETE + f * ACTOR_BACKGROUND + l * ACTOR_LINE + e * ACTOR_LINE_EVENT
}

fn guide_script(ram: &[u8]) -> Option<(usize, usize)> {
    let script = u32_(ram, SCRIPT_PLACE + 0x48) as usize;
    let extension = if script == 0 { 0 } else { u32_(ram, script + 0x2c) as usize };
    (u32_(ram, SCRIPT_PLACE) & 1 != 0 && extension != 0).then_some((script, script + extension))
}

/// Share marker visibility and overrides with the skip check without building a draw list.
fn marked_actors(ram: &[u8], script: usize, e: usize) -> impl Iterator<Item = (u16, usize, u32)> + '_ {
    let state_value = u32_(ram, SCRIPT_PLACE);
    let table = u32_(ram, e + 0x18) as usize;
    let count = if table == 0 { 0 } else { u32_(ram, script + table).min(256) as usize };
    let table = script + table;
    (0..count).filter_map(move |i| {
        let id = u16_(ram, table + 8 + 8 * i);
        let a = actor(ram, id as usize);
        let force = u32_(ram, a + 0xbc);
        let mut flags_value = if force >> 31 != 0 { force & 0x7fff_ffff } else { u32_(ram, table + 4 + 8 * i) };
        // The controlled character carries the player's marker (`AtelEventGetNowCtrlTopId`: controlled actor).
        if state_value & 0x80_0000 != 0 && id == u16_(ram, SCRIPT_PLACE + 0x0a) {
            flags_value |= 0x800;
        }
        if u32_(ram, a + 0x34) >> 27 & 1 == 0 || flags_value == 0 {
            return None;
        }
        Some((id, a, flags_value))
    })
}

pub(crate) fn player_marker_shown(ram: &[u8]) -> bool {
    if active_guide(ram).is_none() { return false; }
    let Some((script, e)) = guide_script(ram) else { return false };
    let player = u16_(ram, SCRIPT_PLACE + 0x0a);
    marked_actors(ram, script, e).any(|(id, _, flags)| id == player && flags & 0x2800 == 0x800)
}

/// Rotation of the minimap and markers declared by the place's script.
fn markers(ram: &[u8], plan: usize) -> (f32, Vec<FrameOfReference>) {
    let Some((script, e)) = guide_script(ram) else { return (0.0, Vec::new()) };
    let rotation = match u32_(ram, e + 0x3c) as usize { 0 => f32_(ram, e + 0x14), x => f32_(ram, script + x + 0x44 + 4 * plan) };
    let vec3 = |a: usize| [f32_(ram, a), 0.0, f32_(ram, a + 8)];
    let list_value = marked_actors(ram, script, e).map(|(_, a, flags_value)| {
        let kind_value = u8_(ram, u32_(ram, a) as usize);
        let p = a + if matches!(kind_value, 5 | 6) { 0x284 } else { 0x558 };
        let tips = matches!(kind_value, 2 | 5).then(|| [vec3(p), vec3(p + 0x30)]);
        let position = tips.map_or(vec3(p), |[d, f]| [(d[0] + f[0]) * 0.5, 0.0, (d[2] + f[2]) * 0.5]);
        let direction = if matches!(kind_value, 2 | 3 | 5 | 6) { 0.0 } else { f32_(ram, p + 0x34) };
        FrameOfReference { flags_value, position, direction, tips }
    });
    (rotation, list_value.collect())
}

/// Intersection of two segments.
fn crossing(a: Point, b: Point, c: Point, d: Point) -> Option<Point> {
    let (r, s) = ([b[0] - a[0], b[1] - a[1]], [d[0] - c[0], d[1] - c[1]]);
    let det = r[0] * s[1] - r[1] * s[0];
    if det.abs() < 1e-5 {
        return None;
    }
    let q = [c[0] - a[0], c[1] - a[1]];
    let (t, u) = ((q[0] * s[1] - q[1] * s[0]) / det, (q[0] * r[1] - q[1] * r[0]) / det);
    ((0.0..=1.0).contains(&t) && (0.0..=1.0).contains(&u)).then(|| [a[0] + r[0] * t, a[1] + r[1] * t])
}

/// True if `omd` is the plan's mesh. The game draws it with `op1_md_draw`, like the spell meshes: the
/// minimap already handles it, the spells must not take it again.
pub fn est_le_plan(omd: u32, lw: impl Fn(u32) -> u32) -> bool {
    let work_value = lw(WORK_PRINCIPAL as u32);
    let guide = if work_value == 0 { 0 } else { lw(work_value + 4) };
    if guide == 0 { return false; }
    let model = match lw(guide) { 0 => lw(guide + 8), m => m };
    model != 0 && lw(model + 0x14) & 0x1ff_ffff == omd & 0x1ff_ffff
}

fn active_guide(ram: &[u8]) -> Option<(usize, usize, usize, i32)> {
    let work_value = u32_(ram, WORK_PRINCIPAL) as usize;
    let guide = if work_value == 0 { 0 } else { u32_(ram, work_value + 4) as usize };
    let fade = i32_(ram, FADE);
    if guide == 0 || u32_(ram, FLAGS) & 1 == 0 || fade <= 0 {
        return None;
    }
    let model = match u32_(ram, guide) as usize { 0 => u32_(ram, guide + 8) as usize, m => m };
    let s = scene(ram);
    if model == 0 || s == 0 {
        return None;
    }
    Some((guide, model, s, fade))
}

/// Adds the minimap to the queue if the game displays it. Returns false if it has an exploration fog
/// (4 places, `g_RcbgGuideWalkFogMapIds`): the plan is then drawn whole.
pub fn mini_map_from_ram(ram: &[u8], file: &mut Vec<ElementInterface>) -> bool {
    let Some((guide, model, s, fade)) = active_guide(ram) else { return true };
    let opacity = fade as f32 / 128.0;
    // Matrix of the plan (whole positions); the world's follows from it: the plan is only enlarged.
    let plan: Matrix = std::array::from_fn(|i| std::array::from_fn(|j| f32_(ram, guide + 0x10 + 16 * i + 4 * j)));
    let scale_value = f32_(ram, model + 0xc0);
    if scale_value == 0.0 || plan[3][3] == 0.0 {
        return true; // not yet computed by the game
    }
    let world: Matrix = std::array::from_fn(|i| std::array::from_fn(|j| if i < 3 { plan[i][j] / scale_value } else { plan[i][j] }));

    // Cadre.
    let l = i32_(ram, SIZE) as f32;
    let h = l * SCREEN_LOGICAL[1] / SCREEN_LOGICAL[0];
    let center = [i32_(ram, POSITION) as f32, i32_(ram, POSITION + 4) as f32];
    let (x0, y0) = ((center[0] - l * 0.5).trunc(), (center[1] - h * 0.5).trunc());
    let (x1, y1) = (x0 + l.trunc(), y0 + h.trunc());
    // The right and bottom edges are excluded: the game's inclusive bounds x1-1, y1-1.
    let slice_value = [x0, y0, x1, y1].map(|v| v.max(0.0) as u16);
    let mut t = Trace { file, slice_value };
    t.file.push(ElementInterface::flat_area([x0, y0, x1, y1], [tint([0.0, 30.0, 20.0, opacity * 80.0], 1.0); 4]));

    // Grid anchored to the world.
    let color_value = [60.0, 100.0, 80.0, opacity * 48.0];
    let anchor = project(&world, [0.0, 0.0, 1.0]);
    let depart = |a: usize, start_data: f32| {
        let middle = SCREEN_LOGICAL[a] / 2.0;
        start_data + (((anchor[a] - middle + 0.5) as i32 - (start_data - middle) as i32) % GRID_STEP[a] as i32) as f32
    };
    let (gx, gy) = (depart(0, x0), depart(1, y0));
    for i in 0..(l / GRID_STEP[0] + 1.0) as i32 {
        let x = gx + i as f32 * GRID_STEP[0];
        t.trait_([x, y0 - 1.0], [x, y1], color_value);
    }
    for i in 0..(h / GRID_STEP[1] + 1.0) as i32 {
        let y = gy + i as f32 * GRID_STEP[1];
        t.trait_([x0 - 1.0, y], [x1, y], color_value);
    }

    // Place plan: type 0 triangles {3 colours, 3 indices, 0}, s16 vertices.
    if u32_(ram, FLAGS) & 0x100 != 0 {
        let omd = u32_(ram, model + 0x14) as usize;
        let (part, vertices) = (omd + u32_(ram, omd + 4) as usize, omd + u32_(ram, omd + 8) as usize);
        let count_data = u16_(ram, omd + 16) as usize;
        if u8_(ram, part + 1) == 0 {
            for i in 0..count_data.min(2048) {
                let sorting = part + 16 + 20 * i;
                let p: [Point; 3] = std::array::from_fn(|k| {
                    let v = vertices + 6 * u16_(ram, sorting + 12 + 2 * k) as usize;
                    project(&plan, std::array::from_fn(|a| u16_(ram, v + 2 * a) as i16 as f32))
                });
                let c: [[u8; 4]; 3] = std::array::from_fn(|k| std::array::from_fn(|a| match a {
                    3 => (ALPHA_PLAN * fade as u32 / 128) as u8,
                    _ => (u8_(ram, sorting + 4 * k + a) as u32 * TINT_PLAN[a] / 128) as u8,
                }));
                t.quad([p[0], p[1], p[2], p[2]], [c[0], c[1], c[2], c[2]], BlendInterface::Additive);
            }
        }
    }

    // Markers.
    let table = |n: usize| -> [f32; 4] { std::array::from_fn(|k| f32_(ram, COLORS + 16 * (n & 7) + 4 * k)) };
    let attenuate = |mut c: [f32; 4], a: f32| { c[3] *= a; c };
    let image = u32_(ram, guide + 0x74);
    let blinking = { let n = image % 30; (if n >= 16 { 30 - n } else { n }) as f32 / 15.0 };
    let (rotation, list_value) = markers(ram, u16_(ram, s + 0x1a) as usize);
    let player = list_value.iter().find(|r| r.flags_value & 0x2800 == 0x800);
    for r in list_value.iter().filter(|r| r.flags_value & 0x2800 == 0) {
        let (p, d) = (project(&world, r.position), r.flags_value);
        let mut c = table(d as usize & 15);
        c[3] = if d & 0x1000 != 0 { blinking * 128.0 } else { c[3] } * opacity;
        match d & 0xf0300 {
            0x100 => t.box_value(p, 6.0, 7.0, c),
            0x200 => t.triangle(p, TRIANGLE_RADIUS, r.direction + rotation, c),
            0x10000 => if let Some([a, b]) = r.tips { t.trait_(project(&world, a), project(&world, b), c) },
            0x20000 => t.cross(p, 8.0, c),
            _ => {}
        }
        if d & 0x400 != 0 {
            t.circle(p, CIRCLE_RADIUS, table(d as usize >> 4 & 15));
        }
    }
    // Objective: arrow at the edge of the frame in its direction (rcbgGuideDrawPlayer), outside the clipping.
    if let Some(j) = player {
        let depart = project(&world, j.position);
        let mut free_data = Trace { file: &mut *t.file, slice_value: crate::interface::FULL_SCREEN };
        for r in list_value.iter().filter(|r| r.flags_value & 0x2000 != 0) {
            let but = project(&world, r.position);
            let c = [[x0, y0], [x1 - 1.0, y0], [x0, y1 - 1.0], [x1 - 1.0, y1 - 1.0]];
            let p = [(0, 1), (2, 3), (0, 2), (1, 3)].iter().find_map(|&(a, b)| crossing(depart, but, c[a], c[b])).unwrap_or(but);
            let (dx, dy) = (but[0] - depart[0], but[1] - depart[1]);
            let angle = { let a = (dx / (dx * dx + dy * dy).sqrt().max(1e-6)).acos(); if dy > 0.0 { TAU - a } else { a } };
            let n = (image & 15) as f32 / 15.0;
            let green = table(1);
            let c = [(green[0] - 204.0) * n + 204.0, (green[1] - 96.0) * n + 96.0, (green[2] - 32.0) * n + 32.0, opacity * 128.0];
            free_data.triangle(p, TRIANGLE_RADIUS, angle, c);
            free_data.circle(p, n * CIRCLE_RADIUS, attenuate(table(CIRCLE_COLOR), opacity));
        }
        // The player, on top of everything.
        t.triangle(depart, TRIANGLE_RADIUS, j.direction + rotation, attenuate(table(PLAYER_COLOR), opacity));
        t.circle(depart, CIRCLE_RADIUS, attenuate(table(CIRCLE_COLOR), opacity));
    }
    u32_(ram, guide + 0x70) == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plan_recognized_sound_per_mesh() {
        let lw = |a: u32| if a == WORK_PRINCIPAL as u32 { 0x100 } else { match a { 0x104 => 0x200, 0x208 => 0x300, 0x314 => 0x01c0_0000, _ => 0 } };
        assert!(est_le_plan(0x01c0_0000, lw));
        assert!(!est_le_plan(0x01c0_0040, lw));
        assert!(!est_le_plan(0, |_| 0));
    }
}
