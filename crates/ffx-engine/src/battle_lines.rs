//! Battle lines drawn by the game in GS packets and absent from the engine: weapon trails.
//! On the game side, the call is noted at the entry of the function (registers and memory read on the spot) in the form of an
//! [`CallSpell`]; [`crate::sorts::read_sprites`] stores it with the spells, at its slot of the sort table.
use crate::effects::{Homogeneous, Sprite, TEX0_SCREEN};
use crate::module_particles::TEX0_POINT;
use crate::spells::CallSpell;
use crate::{map::Image, mdc::{self, TrackingMdc}};

/// `weaponShadowDraw(trail, advance_value, packet, color0, color1, alpha)` (opu_2A6FE8.c), called by `opp_weapon_shadow`.
/// The string of points is computed by `op_2point_shadow`, which the game keeps executing.
pub const WEAPON_SHADOW_DRAW: u32 = 0x002a_88f8;
/// Slot imposed by `op_packet_add_ot_model(packet, n, 0x3ff, 0)`.
pub const RANK_TRAIL: i32 = 0x3ff;
/// g_OpCameraMatrix and g_OpScreenMatrix.
const CAMERA: u32 = 0x004f_3fd0;
const SCREEN: u32 = 0x004f_4010;
/// A trail counts at most a few hundred points.
const POINTS_MAX: i32 = 2048;
/// Data header: number of points, total, colour0, colour1, alpha; then camera, screen, points.
const HEAD: usize = 5;
const WORDS_MATRICES: usize = 32;
/// Words per pair of points (two vectors of 4 floats).
const WORDS_PAIR: usize = 8;

/// Game side: copy of the visible points of the trail. `registres`: a0, a1, a2, a3, t0, t1. `None`: the game does not
/// draw anything. The function returns a2 (the packet unchanged).
pub fn note_trail(registers: [u32; 6], lw: impl Fn(u32) -> u32) -> Option<CallSpell> {
    let [trail, advance_value, _, color0, color1, alpha] = registers;
    let half_value = |a: u32| (lw(a & !3) >> (8 * (a & 2))) as u16 as i16 as i32;
    let (under_value, segments, visible_value, first_value) = (half_value(trail + 4), half_value(trail + 6), half_value(trail + 8), half_value(trail + 10));
    let total = under_value.wrapping_mul(segments);
    if visible_value == 0 || total <= 0 || total > POINTS_MAX { return None; }
    let shift_value = total.wrapping_mul(advance_value as i32) / 256;
    if shift_value <= -total || shift_value >= total { return None; }
    let (count_data, depart) = if shift_value < 0 { (visible_value + shift_value, first_value - shift_value) } else { (visible_value - shift_value, first_value) };
    if count_data < 2 || count_data > POINTS_MAX || depart < 0 { return None; }
    let pairs_value = lw(trail + 0x1c);
    let head = [count_data as u32, total as u32, color0, color1, alpha & 0xffff];
    let matrices = [CAMERA, SCREEN].into_iter().flat_map(|m| (0..16).map(move |i| m + 4 * i));
    let points = (0..count_data).flat_map(|i| {
        let a = pairs_value.wrapping_add(32 * ((depart + i) % total) as u32);
        (0..WORDS_PAIR as u32).map(move |k| a + 4 * k)
    });
    let data_value = head.into_iter().chain(matrices.chain(points).map(&lw)).flat_map(u32::to_le_bytes).collect();
    Some(CallSpell { function: WEAPON_SHADOW_DRAW, object: trail, data_value, copy: Vec::new() })
}

struct Point {
    screen: Homogeneous,
    /// ADC bit raised: the point does not complete a triangle.
    cut: bool,
    color_value: [u8; 4],
}

/// The faces of a noted trail: strip of triangles, edge 0 black and transparent, edge 1 coloured with `color1`
/// (oldest point) towards `color0`.
pub fn faces_trail(data_value: &[u8], emitter_value: u16, output: &mut Vec<Sprite>) {
    let word_value = |i: usize| data_value.get(4 * i..4 * i + 4).map_or(0, |v| u32::from_le_bytes(v.try_into().unwrap()));
    let float = |i: usize| f32::from_bits(word_value(i));
    let (count_data, total, color0, color1, alpha) = (word_value(0) as usize, word_value(1) as i32, word_value(2), word_value(3), word_value(4));
    if total <= 0 || count_data > POINTS_MAX as usize || data_value.len() < 4 * (HEAD + WORDS_MATRICES + WORDS_PAIR * count_data) { return; }
    let matrix = |base: usize| -> [[f32; 4]; 4] { std::array::from_fn(|i| std::array::from_fn(|j| float(base + 4 * i + j))) };
    let (camera, screen) = (matrix(HEAD), matrix(HEAD + 16));
    let m: [[f32; 4]; 4] = std::array::from_fn(|i| std::array::from_fn(|j| (0..4).map(|k| camera[i][k] * screen[k][j]).sum()));
    // Components in 16.16 and not integers, as the game does.
    let fixed = |c: u32| c.to_le_bytes().map(|v| (v as i32) << 16);
    let (start_data, end_value) = (fixed(color1), fixed(color0));
    let step: [i32; 4] = std::array::from_fn(|k| (start_data[k] - end_value[k]) / total);
    // ALPHA: bits C = 2, fixed opacity (high byte).
    let (mut blend_value, impose) = (alpha as u8, (alpha >> 8) as u8);
    let opacity = (blend_value & 0x30 == 0x20).then_some(impose);
    if opacity.is_some() { blend_value &= !0x30; }
    let mut previous = false;
    let mut points = Vec::with_capacity(2 * count_data);
    for i in 0..count_data {
        let color_value: [u8; 4] = std::array::from_fn(|k| (start_data[k].wrapping_sub(step[k].wrapping_mul(i as i32)) >> 16) as u8);
        for (edge, mut c) in [[0; 4], color_value].into_iter().enumerate() {
            let p = HEAD + WORDS_MATRICES + WORDS_PAIR * i + 4 * edge;
            let v = [float(p), float(p + 1), float(p + 2)];
            let e: Homogeneous = std::array::from_fn(|j| v[0] * m[0][j] + v[1] * m[1][j] + v[2] * m[2][j] + m[3][j]);
            // w in 1/16 of at least 2, x and y within the GS window 1280..2816.
            let valid = e[3] >= 0.125 && [e[0] / e[3], e[1] / e[3]].iter().all(|v| (1280.0..=2816.0).contains(v));
            if let Some(a) = opacity { c[3] = a; }
            points.push(Point { screen: e, cut: !(valid && previous), color_value: c });
            previous = valid;
        }
    }
    for q in 1..count_data {
        let [a, b, c, d]: &[Point; 4] = points[2 * q - 2..2 * q + 2].try_into().unwrap();
        if c.cut || [a, b, c].iter().any(|p| p.screen[3] <= 0.0) { continue; }
        let d = if d.cut { c } else { d };
        let corners = [a, b, c, d];
        output.push(Sprite { corners: corners.map(|p| p.screen), uv: [[0.5; 2]; 4], colors: corners.map(|p| p.color_value), repeat: false,
            tex0: TEX0_POINT, anime: None, blend_value, emitter_value, without_z: false, write_z: false, ident: 0, mist: Default::default() });
    }
}

// ---- Lightning arcs: `KeThCp_Draw` (ke_2803C0.c), geometry of `KeThBP_MkGifPk` (ke_vu0.h) ----

/// `KeThCp_Draw(list_value, camera, size_value, settings, &packet, alpha, test, tint)`: ribbons sent at once to the GS
/// (Lightning modules and `pppKeThDraw`).
pub const KE_TH_CP_DRAW: u32 = 0x0028_2358;
/// Branches per call and points per branch (`maxSegs` is a byte).
const BRANCHES_MAX: usize = 256;
const POINTS_ARC_MAX: u32 = 512;
/// Data header: low alpha, FIX, test; then camera, size, settings (0x40 bytes), tint; then the branches.
const HEAD_ARC: usize = 3;
const WORDS_ARC: usize = HEAD_ARC + 16 + 2 + 16 + 4;
/// Words copied per point: position (x, y, z, w) and `f1c` (thinning).
const WORDS_POINT: usize = 5;

/// Game side. `registres`: a0, a1, a2, a3, a5 (ALPHA, 64 bits), a6, a7. `None`: no branch of at least 3 points.
pub fn note_arcs(registers: [u64; 7], lw: impl Fn(u32) -> u32) -> Option<CallSpell> {
    let [list_value, camera, size_value, settings, alpha, test, tint] = registers;
    let (camera, size_value, settings, tint) = (camera as u32, size_value as u32, settings as u32, tint as u32);
    let words_value = |a: u32, n: u32| (0..n).map(move |i| a + 4 * i);
    let mut data_value: Vec<u32> = vec![alpha as u32 & 0xff, (alpha >> 32) as u32 & 0xff, test as u32];
    data_value.extend(words_value(camera, 16).chain(words_value(size_value, 2)).chain(words_value(settings, 16)).chain(words_value(tint, 4)).map(&lw));
    let mut branch = lw(list_value as u32);
    let mut views = 0;
    while branch != 0 && views < BRANCHES_MAX {
        let (head, queue_active, active_head) = (lw(branch + 0x34), lw(branch + 0x38) & 0xffff, lw(branch + 0x3c));
        let (index_value, flags_value, front) = (head & 0xffff, active_head >> 16, active_head & 0xffff);
        let total = queue_active + front;
        if (3..=POINTS_ARC_MAX).contains(&total) && index_value < POINTS_ARC_MAX {
            let reversed = flags_value & 0x1000 != 0;
            // Two runs of the ring; in reverse order, each starts from its end.
            let rank = |i: u32| if !reversed { if i < queue_active { index_value + i } else { i - queue_active } }
                else if i < front { front - 1 - i } else { index_value + queue_active - 1 - (i - front) };
            // With the flag, the colours do not age.
            data_value.extend([total, if reversed { 0 } else { lw(branch + 0x30) }]);
            for i in 0..total {
                let v = branch + 0x40 + 0x30 * rank(i);
                data_value.extend([0, 4, 8, 0xc, 0x1c].map(|o| lw(v + o)));
            }
        }
        branch = lw(branch);
        views += 1;
    }
    if data_value.len() == WORDS_ARC { return None; }
    Some(CallSpell { function: KE_TH_CP_DRAW, object: list_value as u32, data_value: data_value.into_iter().flat_map(u32::to_le_bytes).collect(), copy: Vec::new() })
}

#[derive(Clone, Copy)]
struct VertexValue {
    screen: Homogeneous,
    color_value: [u8; 4],
    cut: bool,
}

/// Screen test flags: 0x40 if x, y, w - 1, 4096 - x or 4096 - y is zero, 0x80 if it is negative.
fn screen_flags(e: Homogeneous) -> u32 {
    let (x, y) = (e[0] / e[3], e[1] / e[3]);
    [x, y, e[3] - 1.0, 4096.0 - x, 4096.0 - y].iter().fold(0, |f, &d| f | if d > 0.0 { 0 } else if d == 0.0 { 0x40 } else { 0x80 })
}

fn unit(v: [f32; 2]) -> [f32; 2] {
    let n = (v[0] * v[0] + v[1] * v[1]).sqrt();
    if n > 0.0 { [v[0] / n, v[1] / n] } else { [0.0; 2] }
}

/// State of a branch: colours of the central line and of the inner edges, screen direction.
struct Ribbon {
    center: [f32; 4],
    edge: [f32; 4],
    center_step: [f32; 4],
    edge_step: [f32; 4],
    tint: [f32; 4],
    size_value: [f32; 2],
    direction: [f32; 2],
    inverse_w: f32,
    cut: u32,
}

impl Ribbon {
    fn age_value(&mut self, points: f32) {
        for k in 0..4 {
            self.center[k] = (self.center[k] + self.center_step[k] * points).clamp(0.0, 255.0);
            self.edge[k] = (self.edge[k] + self.edge_step[k] * points).clamp(0.0, 255.0);
        }
    }

    /// Offset of the outer edge at the current point, perpendicular to the average direction of the two sides.
    fn turn(&mut self, here_value: Homogeneous, next_value: Homogeneous, width_value: f32) -> [f32; 2] {
        let pixel = |p: Homogeneous| [p[0] / p[3], p[1] / p[3]];
        let (a, b) = (pixel(here_value), pixel(next_value));
        let direction = unit([b[0] - a[0], b[1] - a[1]]);
        let average = unit([self.direction[0] + direction[0], self.direction[1] + direction[1]]);
        let l = width_value * self.inverse_w;
        self.direction = direction;
        self.inverse_w = 1.0 / next_value[3];
        [average[1] * l * self.size_value[0], -average[0] * l * self.size_value[1]]
    }

    fn color_value(&self, c: [f32; 4], visible: bool) -> [u8; 4] {
        let mut r: [u8; 4] = std::array::from_fn(|k| (c[k] * self.tint[k]) as u8);
        if !visible { r[3] = 0; }
        r
    }

    /// Vertex at `k` times the offset of `p`; the screen flags accumulate up to the next segment.
    fn vertex_value(&mut self, c: [f32; 4], visible: bool, p: Homogeneous, offset: [f32; 2], k: f32) -> VertexValue {
        let e = [p[0] + offset[0] * k * p[3], p[1] + offset[1] * k * p[3], p[2], p[3]];
        self.cut |= screen_flags(e);
        VertexValue { screen: e, color_value: self.color_value(c, visible), cut: self.cut != 0 }
    }
}

fn face(s: [VertexValue; 4], blend_value: u8, fixed: Option<u8>, write_z: bool, emitter_value: u16, output: &mut Vec<Sprite>) {
    if s.iter().any(|p| p.screen[3] <= 0.0) { return; }
    let colors = s.map(|p| { let mut c = p.color_value; if let Some(a) = fixed { c[3] = a; } c });
    output.push(Sprite { corners: s.map(|p| p.screen), uv: [[0.5; 2]; 4], colors, repeat: false, tex0: TEX0_POINT, anime: None, blend_value, emitter_value, without_z: false, write_z, ident: 0, mist: Default::default() });
}

/// Fan of a tip: `s[0]` at the centre; each vertex from the 3rd completes a triangle.
fn fan(s: &[VertexValue; 6], blend_value: u8, fixed: Option<u8>, write_z: bool, emitter_value: u16, output: &mut Vec<Sprite>) {
    for i in 2..6 {
        if !s[i].cut { face([s[0], s[i - 1], s[i], s[i]], blend_value, fixed, write_z, emitter_value, output); }
    }
}

pub fn faces_arcs(data_value: &[u8], emitter_value: u16, output: &mut Vec<Sprite>) {
    let words_value: Vec<u32> = data_value.chunks_exact(4).map(|v| u32::from_le_bytes(v.try_into().unwrap())).collect();
    if words_value.len() < WORDS_ARC { return; }
    let f = |i: usize| f32::from_bits(words_value[i]);
    let (mut blend_value, impose, test) = (words_value[0] as u8, words_value[1] as u8, words_value[2]);
    // ALPHA: bits C = 2, fixed opacity; 0xA8 = Cs x FIX, without the background.
    let fixed = (blend_value & 0x30 == 0x20).then_some(impose);
    if blend_value == 0xa8 { blend_value = 0x88; } else if fixed.is_some() { blend_value &= !0x30; }
    // Without alpha test (TEST bit 0), the game writes the depth.
    let write_z = test & 1 == 0;
    let camera: [[f32; 4]; 4] = std::array::from_fn(|i| std::array::from_fn(|j| f(HEAD_ARC + 4 * i + j)));
    let project = |p: [f32; 4]| -> Homogeneous { std::array::from_fn(|j| (0..4).map(|i| p[i] * camera[i][j]).sum()) };
    let size_value = [f(HEAD_ARC + 16), f(HEAD_ARC + 17)];
    let r = HEAD_ARC + 18;
    let byte = |o: usize| (words_value[r + o / 4] >> (8 * (o % 4))) as u8;
    let tint: [f32; 4] = std::array::from_fn(|k| f(r + 16 + k).clamp(0.0, 1.0));
    let (width0, width_step, interior, thin) = (f(r + 3), f(r + 7), f(r + 12), f(r + 14));
    let mut i = WORDS_ARC;
    while i + 2 <= words_value.len() {
        let (n, age) = (words_value[i] as usize, f(i + 1));
        i += 2;
        if n < 3 || i + WORDS_POINT * n > words_value.len() { break; }
        let point = |k: usize| project(std::array::from_fn(|c| f(i + WORDS_POINT * k + c)));
        let of_end = |k: usize| f(i + WORDS_POINT * k + 4);
        let mut b = Ribbon {
            center: std::array::from_fn(|k| byte(k) as f32), edge: std::array::from_fn(|k| byte(4 + k) as f32),
            center_step: std::array::from_fn(|k| byte(0x10 + k) as i8 as f32), edge_step: std::array::from_fn(|k| byte(0x14 + k) as i8 as f32),
            tint, size_value, direction: [0.0; 2], inverse_w: 0.0, cut: 0,
        };
        b.age_value(age);
        let mut width_value = width0;
        if age != 0.0 { width_value = (width_value + width_step * age).max(0.0); }
        width_value = (width_value + width_step).max(0.0);
        // Starting tip: fan from the first point to the section of the second.
        let (p0, mut p1, mut p2) = (point(0), point(1), point(2));
        let pixel = |p: Homogeneous| [p[0] / p[3], p[1] / p[3]];
        b.direction = unit([pixel(p1)[0] - pixel(p0)[0], pixel(p1)[1] - pixel(p0)[1]]);
        b.inverse_w = 1.0 / p1[3];
        let mut offset = b.turn(p1, p2, width_value * (1.0 - of_end(2) * thin));
        let pointe = VertexValue { screen: p0, color_value: b.color_value(b.edge, false), cut: false };
        b.cut = screen_flags(p0) << 4 | screen_flags(p1) | screen_flags(p2) >> 4;
        b.age_value(1.0);
        let (edge, center) = (b.edge, b.center);
        let section = [(edge, false, 1.0), (edge, true, interior), (center, true, 0.0), (edge, true, -interior), (edge, false, -1.0)];
        let mut s = [pointe; 6];
        for (k, &(c, visible, m)) in section.iter().enumerate() { s[k + 1] = b.vertex_value(c, visible, p1, offset, m); }
        fan(&s, blend_value, fixed, write_z, emitter_value, output);
        // Body: one band across per segment, the width no longer changing.
        for k in 3..n {
            let (edge, center) = (b.edge, b.center);
            (p1, p2) = (p2, point(k));
            b.cut = (b.cut & 0xccc) << 4 | screen_flags(p2) >> 4;
            let next_value = b.turn(p1, p2, width_value * (1.0 - of_end(k) * thin));
            b.age_value(1.0);
            let pairs_value: [[VertexValue; 2]; 5] = std::array::from_fn(|j| {
                let m = [1.0, interior, 0.0, -interior, -1.0][j];
                let visible = j > 0 && j < 4;
                // Previous section (point k - 2, old colours), then current (point k - 1, `p1`).
                let here_value = point(k - 2);
                let c0 = if j == 2 { center } else { edge };
                let c1 = if j == 2 { b.center } else { b.edge };
                [b.vertex_value(c0, visible, here_value, offset, m), b.vertex_value(c1, visible, p1, next_value, m)]
            });
            for j in 0..4 {
                let [a, c] = pairs_value[j];
                let [d, e] = pairs_value[j + 1];
                match (d.cut, e.cut) {
                    (false, false) => face([a, c, d, e], blend_value, fixed, write_z, emitter_value, output),
                    (false, true) => face([a, c, d, d], blend_value, fixed, write_z, emitter_value, output),
                    (true, false) => face([c, d, e, e], blend_value, fixed, write_z, emitter_value, output),
                    _ => {}
                }
            }
            offset = next_value;
        }
        // Arrival tip: fan from the last point to the section of the previous one.
        let (before_value, last_data) = (point(n - 2), point(n - 1));
        let accumulate = std::mem::replace(&mut b.cut, 0);
        let mut s = [b.vertex_value(b.edge, false, last_data, offset, 0.0); 6];
        b.cut |= accumulate;
        b.age_value(1.0);
        let (edge, center) = (b.edge, b.center);
        let section = [(edge, false, 1.0), (edge, true, interior), (center, true, 0.0), (edge, true, -interior), (edge, false, -1.0)];
        for (k, &(c, visible, m)) in section.iter().enumerate() { s[k + 1] = b.vertex_value(c, visible, before_value, offset, m); }
        fan(&s, blend_value, fixed, write_z, emitter_value, output);
        i += WORDS_POINT * n;
    }
}

// ---- Enemy break-up (`opu_mdc_break`): `opus_mdc_break_calc_draw` (opu_2A6FE8.c) ----

/// `opus_mdc_break_calc_draw(work_value, slot_value, locale, camera, pause)`: moves the fragments, then sends them to the
/// GS. The game must run it (movement); the faces are read back right after.
pub const OPUS_MDC_BREAK_CALC_DRAW: u32 = 0x002a_7ba8;
/// g_OpClipBounds.bounds.
const BOUNDS_DRAWING: u32 = 0x004f_43a0 + 0x30;
const GLOWS_MAX: u32 = 0x1000;
/// MdcBreakWork: count at +4, model (MdcHdr, actor first) at +8, fragments at +0x30.
const GLOWS: u32 = 0x30;
/// MdcBreakPiece: vertices (3 x 4 floats) at 0, UV at 0x30 / 0x40 / 0x50, TEX0 at 0x38, colour at 0x58,
/// centre at 0x60, rotation (4096 = one turn) at 0x90.
const GLOW_STEP: u32 = 0xc0;

type M4 = [[f32; 4]; 4];

fn product(a: &M4, b: &M4) -> M4 {
    std::array::from_fn(|i| std::array::from_fn(|j| (0..4).map(|k| a[i][k] * b[k][j]).sum()))
}

/// `op_rt_m` on the identity (row vector): rotations z, y then x, then translation.
fn placement(angles: [f32; 3], position: [f32; 3]) -> M4 {
    let mut m: M4 = std::array::from_fn(|i| std::array::from_fn(|j| (i == j) as u8 as f32));
    for axis_value in [2, 1, 0] {
        let (sin, cos) = ((angles[axis_value] as i32 & 0xfff) as f32 * std::f32::consts::TAU / 4096.0).sin_cos();
        let mut r: M4 = std::array::from_fn(|i| std::array::from_fn(|j| (i == j) as u8 as f32));
        let (a, b) = ((axis_value + 1) % 3, (axis_value + 2) % 3);
        r[a][a] = cos; r[b][b] = cos; r[a][b] = sin; r[b][a] = -sin;
        m = product(&m, &r);
    }
    for i in 0..3 { m[3][i] += position[i]; }
    m
}

/// Faces of the visible fragments. `locale`, `camera`: matrices received by the function.
pub fn faces_glows(ram: &[u8], work_value: u32, locale: &M4, camera: &M4, tracking: &mut TrackingMdc) -> (Vec<Sprite>, Vec<(u64, Image)>) {
    let word_value = |a: u32| {
        let o = crate::place(a);
        ram.get(o..o + 4).map_or(0, |v| u32::from_le_bytes(v.try_into().unwrap()))
    };
    let f = |a: u32| f32::from_bits(word_value(a));
    let (count_data, model) = (word_value(work_value + 4), word_value(work_value + 8));
    let (mut output, mut textures) = (Vec::new(), Vec::new());
    if count_data > GLOWS_MAX || model == 0 { return (output, textures); }
    let actor = word_value(model);
    let to_screen = product(locale, camera);
    let bounds: [[f32; 4]; 3] = std::array::from_fn(|i| std::array::from_fn(|j| f(BOUNDS_DRAWING + 16 * i as u32 + 4 * j as u32)));
    for i in 0..count_data {
        let e = work_value + GLOWS + GLOW_STEP * i;
        let color_value = word_value(e + 0x58).to_le_bytes();
        if color_value[3] == 0 { continue; }
        let m = product(&placement(std::array::from_fn(|k| f(e + 0x90 + 4 * k as u32)), std::array::from_fn(|k| f(e + 0x60 + 4 * k as u32))), &to_screen);
        let vertex_value = |s: u32| -> Homogeneous {
            let p: [f32; 3] = std::array::from_fn(|k| f(e + 16 * s + 4 * k as u32));
            std::array::from_fn(|j| p[0] * m[0][j] + p[1] * m[1][j] + p[2] * m[2][j] + m[3][j])
        };
        let corners = [vertex_value(0), vertex_value(1), vertex_value(2), vertex_value(2)];
        if crate::effects::outside_drawing(&corners, &bounds) { continue; }
        let uv = |o: u32| [f(e + o), f(e + o + 4)];
        let tex0 = word_value(e + 0x38) as u64 | (word_value(e + 0x3c) as u64) << 32;
        let tex0 = mdc::texture_character(ram, actor, tex0, tracking, &mut textures);
        output.push(Sprite { corners, uv: [uv(0x30), uv(0x40), uv(0x50), uv(0x50)], colors: [color_value; 4], repeat: true, tex0, anime: None,
            blend_value: 0x44, emitter_value: 0, without_z: false, write_z: true, ident: 0, mist: Default::default() });
    }
    (output, textures)
}

// ---- Battle entry no. 5: `opus_encount5_draw` (opu_2A6FE8.c) ----

/// `opus_encount5_draw(thread_value, slot_value, work_value, position, packet)`: one one-pixel line from the centre to each pixel of the
/// edge, textures from the screen copy. The game must run it (ray phases); they are read back right after.
pub const OPUS_ENCOUNT5_DRAW: u32 = 0x002a_b678;
/// Mark of an additive blend (ALPHA 0x48) of the screen copy, for the effects layer.
pub const ADDITIVE_SCREEN: u8 = 0x49;
/// Depth of the rays (the nearest): it sets them apart from the other screen copies.
pub const Z_RADIUS: f32 = 16_777_215.0;
/// One ray per pixel around a 512 x 416 screen.
const RAYS: u32 = 2 * (512 + 416);
/// EncRayWork: rays at +0x20; EncRay: centre 0, edge 0x10, alpha 0x2F, UV 0x30 / 0x38, phases 0x48 / 0x50.
const RADIUS_STEP: u32 = 0x58;

/// `slot_value`: ScriptSub (colour 0xC8, ALPHA 0xC2, opacities params[1].z / w); `position`: offset of the centre.
pub fn faces_rays(slot_value: u32, work_value: u32, position: u32, lw: impl Fn(u32) -> u32) -> Vec<Sprite> {
    let f = |a: u32| f32::from_bits(lw(a));
    let color_value = lw(slot_value + 0xc8).to_le_bytes();
    let blend_value = match (lw(slot_value + 0xc0) >> 16) as u8 { 0x48 => ADDITIVE_SCREEN, m => m };
    let opacities = [f(slot_value + 0x48) as i32, f(slot_value + 0x4c) as i32];
    let (px, py) = (f(position), f(position + 4));
    let mut output = Vec::new();
    for i in 0..RAYS {
        let r = work_value + 0x20 + RADIUS_STEP * i;
        let alpha = (lw(r + 0x2c) >> 24) as i32;
        let tints = opacities.map(|o| { let mut c = color_value; c[3] = (o.wrapping_mul(alpha) / 128) as u8; c });
        // TEST: only the pixels with non-zero alpha are written.
        if tints[0][3] == 0 && tints[1][3] == 0 { continue; }
        let uv = |o: u32| [f(r + o), f(r + o + 4)];
        let (center, edge) = (uv(0x30), uv(0x38));
        let (t, u) = (f(r + 0x48), f(r + 0x50));
        let uv_center: [f32; 2] = std::array::from_fn(|k| (edge[k] - center[k]) * t + center[k]);
        let uv_edge: [f32; 2] = std::array::from_fn(|k| edge[k] - (edge[k] - center[k]) * u);
        let a = [(f(r) + px) as i32 as f32, (f(r + 4) + py) as i32 as f32];
        let b = [f(r + 0x10) as i32 as f32, f(r + 0x14) as i32 as f32];
        let d = [b[0] - a[0], b[1] - a[1]];
        let length_value = (d[0] * d[0] + d[1] * d[1]).sqrt();
        if length_value == 0.0 { continue; }
        // Half a pixel on each side of the line.
        let n = [-d[1] / length_value * 0.5, d[0] / length_value * 0.5];
        let corner = |p: [f32; 2], s: f32| -> Homogeneous { [p[0] + s * n[0], p[1] + s * n[1], Z_RADIUS, 1.0] };
        output.push(Sprite { corners: [corner(a, -1.0), corner(a, 1.0), corner(b, -1.0), corner(b, 1.0)], uv: [uv_center, uv_center, uv_edge, uv_edge],
            colors: [tints[0], tints[0], tints[1], tints[1]], repeat: false, tex0: TEX0_SCREEN, anime: None, blend_value, emitter_value: 0,
            without_z: true, write_z: false, ident: 0, mist: Default::default() });
    }
    output
}

#[cfg(test)]
mod trials {
    use super::*;
    use std::collections::HashMap;

    const TRAIL: u32 = 0x10_0000;
    const PAIRS: u32 = 0x10_0100;

    /// Camera unit, screen: pixel = 2048 + x, w = 1. Two segments of two points, four visible points.
    fn memory(xs: [f32; 4]) -> HashMap<u32, u32> {
        let mut m = HashMap::new();
        m.insert(TRAIL + 4, 2 | 2 << 16);
        m.insert(TRAIL + 8, 4 | 0 << 16);
        m.insert(TRAIL + 0x1c, PAIRS);
        let unit = |m: &mut HashMap<u32, u32>, a: u32| for i in 0..4 { m.insert(a + 20 * i, 1f32.to_bits()); };
        unit(&mut m, CAMERA);
        unit(&mut m, SCREEN);
        m.insert(SCREEN + 48, 2048f32.to_bits());
        m.insert(SCREEN + 52, 2048f32.to_bits());
        for (i, x) in xs.into_iter().enumerate() {
            for (edge, y) in [(0, 0f32), (1, 10f32)] {
                let a = PAIRS + 32 * i as u32 + 16 * edge;
                m.insert(a, x.to_bits());
                m.insert(a + 4, y.to_bits());
            }
        }
        m
    }

    fn faces(m: &HashMap<u32, u32>, advance_value: i32, alpha: u32) -> Vec<Sprite> {
        let mut output = Vec::new();
        if let Some(a) = note_trail([TRAIL, advance_value as u32, 0, 0x0000_0000, 0x8040_2010, alpha], |a| *m.get(&a).unwrap_or(&0)) {
            faces_trail(&a.data_value, 7, &mut output);
        }
        output
    }

    #[test]
    fn strip_and_colors() {
        let f = faces(&memory([0.0, 10.0, 20.0, 30.0]), 0, 0x48);
        assert_eq!(f.len(), 3);
        assert_eq!(f[0].corners[0][..2], [2048.0, 2048.0]);
        assert_eq!(f[0].corners[3][..2], [2058.0, 2058.0]);
        // Edge 0 black; edge 1: colour1 at the first point, a quarter of the gap less at the next one.
        assert_eq!(f[0].colors, [[0; 4], [0x10, 0x20, 0x40, 0x80], [0; 4], [0x0c, 0x18, 0x30, 0x60]]);
        assert_eq!((f[0].blend_value, f[0].without_z), (0x48, false));
    }

    #[test]
    fn advance_shorten() {
        let m = memory([0.0, 10.0, 20.0, 30.0]);
        // 64/256 of 4 points: one point fewer at the end; negative: shifted start.
        assert_eq!(faces(&m, 64, 0x48).len(), 2);
        assert_eq!(faces(&m, -64, 0x48)[0].corners[0][0], 2058.0);
        assert!(faces(&m, 256, 0x48).is_empty());
    }

    #[test]
    fn point_outside_window_cut_strip() {
        // The 3rd point leaves: only face 0-1 remains (the next one restarts at the 4th point, without a full triangle).
        assert_eq!(faces(&memory([0.0, 10.0, 5000.0, 30.0]), 0, 0x48).len(), 1);
    }

    #[test]
    fn fixed_opacity() {
        let f = faces(&memory([0.0, 10.0, 20.0, 30.0]), 0, 0x4064);
        assert_eq!((f[0].blend_value, f[0].colors[0][3], f[0].colors[1][3]), (0x44, 0x40, 0x40));
    }

    const LIST: u32 = 0x20_0000;
    const BRANCH: u32 = 0x20_0100;
    const CAMERA_ARC: u32 = 0x20_1000;
    const SIZE: u32 = 0x20_1100;
    const SETTINGS: u32 = 0x20_1200;
    const TINT: u32 = 0x20_1300;

    /// Camera: pixel = 2048 + 10 x, w = 2. One branch of `n` points aligned in x (spacing 1).
    fn memory_arc(n: u32, flags_value: u32) -> HashMap<u32, u32> {
        let mut m = HashMap::new();
        let mut pose = |a: u32, v: f32| { m.insert(a, v.to_bits()); };
        pose(CAMERA_ARC, 20.0);
        pose(CAMERA_ARC + 20, 20.0);
        pose(CAMERA_ARC + 48, 4096.0);
        pose(CAMERA_ARC + 52, 4096.0);
        pose(CAMERA_ARC + 60, 2.0);
        pose(SIZE, 1.0);
        pose(SIZE + 4, 1.0);
        pose(SETTINGS + 0x0c, 16.0);
        pose(SETTINGS + 0x30, 0.5);
        for k in 0..4 { pose(TINT + 4 * k, 1.0); }
        for i in 0..n {
            pose(BRANCH + 0x40 + 0x30 * i, i as f32);
            pose(BRANCH + 0x40 + 0x30 * i + 0xc, 1.0);
        }
        m.insert(LIST, BRANCH);
        m.insert(SETTINGS, 0x8080_8080);
        m.insert(SETTINGS + 4, 0x8040_4040);
        m.insert(BRANCH + 0x38, n);
        m.insert(BRANCH + 0x3c, flags_value << 16);
        m
    }

    fn faces_de(m: &HashMap<u32, u32>, alpha: u64, test: u64) -> Vec<Sprite> {
        let mut output = Vec::new();
        let registers = [LIST as u64, CAMERA_ARC as u64, SIZE as u64, SETTINGS as u64, alpha, test, TINT as u64];
        if let Some(a) = note_arcs(registers, |a| *m.get(&a).unwrap_or(&0)) { faces_arcs(&a.data_value, 0, &mut output); }
        output
    }

    fn pixel(s: &Sprite, i: usize) -> [f32; 2] { [s.corners[i][0] / s.corners[i][3], s.corners[i][1] / s.corners[i][3]] }

    #[test]
    fn thunder_ribbon() {
        // 5 points: 4 faces per tip and 4 bands for each of the 2 segments.
        let f = faces_de(&memory_arc(5, 0), 0x48, 0x51801);
        assert_eq!(f.len(), 16);
        // Tip at the first point, transparent; first section at the second point, 8 pixels on each side.
        assert_eq!(pixel(&f[0], 0), [2048.0, 2048.0]);
        assert_eq!(f[0].colors[0][3], 0);
        assert_eq!(pixel(&f[0], 1), [2058.0, 2040.0]);
        assert_eq!(pixel(&f[0], 2), [2058.0, 2044.0]);
        // Central line and inner edges coloured.
        assert_eq!(f[1].colors[2], [0x80, 0x80, 0x80, 0x80]);
        assert_eq!(f[1].colors[1], [0x40, 0x40, 0x40, 0x80]);
        assert!(!f[0].write_z && !f[0].without_z);
        // End: the last tip is on the last point.
        assert_eq!(pixel(&f[12], 0), [2088.0, 2048.0]);
    }

    #[test]
    fn arcs_opaque_and_short() {
        let f = faces_de(&memory_arc(3, 0), 0x80_0000_00a8, 0x70000);
        assert_eq!(f.len(), 8);
        assert_eq!((f[0].blend_value, f[0].colors[0][3], f[0].write_z), (0x88, 0x80, true));
        assert!(faces_de(&memory_arc(2, 0), 0x48, 0x51801).is_empty());
        // Reversed: the starting tip is at the last point.
        let reversed = faces_de(&memory_arc(3, 0x1000), 0x48, 0x51801);
        assert_eq!(pixel(&reversed[0], 0), [2068.0, 2048.0]);
    }

    #[test]
    fn placement_glow() {
        // Quarter turn around z (1024): x -> y; then translation.
        let m = placement([0.0, 0.0, 1024.0], [10.0, 20.0, 30.0]);
        let p: [f32; 3] = std::array::from_fn(|j| m[0][j] + m[3][j]);
        assert!((p[0] - 10.0).abs() < 1e-5 && (p[1] - 21.0).abs() < 1e-5 && (p[2] - 30.0).abs() < 1e-5, "{p:?}");
    }

    #[test]
    fn transparent_glows_and_model_absent() {
        let mut ram = vec![0u8; 0x1000];
        let mut pose = |a: usize, v: u32| ram[a..a + 4].copy_from_slice(&v.to_le_bytes());
        pose(0x104, 1);
        let unit: M4 = std::array::from_fn(|i| std::array::from_fn(|j| (i == j) as u8 as f32));
        let mut tracking = TrackingMdc::default();
        // Null model, then fragment of zero opacity: nothing.
        assert!(faces_glows(&ram, 0x100, &unit, &unit, &mut tracking).0.is_empty());
        ram[0x108..0x10c].copy_from_slice(&0x400u32.to_le_bytes());
        assert!(faces_glows(&ram, 0x100, &unit, &unit, &mut tracking).0.is_empty());
    }

    #[test]
    fn rays_input_in_battle() {
        let (slot_value, work_value, position) = (0x1000u32, 0x2000u32, 0x3000u32);
        let mut m: HashMap<u32, u32> = HashMap::new();
        m.insert(slot_value + 0xc0, 0x48 << 16);
        m.insert(slot_value + 0xc8, 0x8040_2010);
        m.insert(slot_value + 0x48, 128f32.to_bits());
        m.insert(slot_value + 0x4c, 64f32.to_bits());
        m.insert(position, 4f32.to_bits());
        let r = work_value + 0x20;
        for (o, v) in [(0, 2044.0f32), (4, 2048.0), (0x10, 2148.0), (0x14, 2048.0), (0x30, 0.5), (0x34, 0.4), (0x38, 1.0), (0x3c, 0.4), (0x48, 0.5), (0x50, 0.25)] {
            m.insert(r + o, v.to_bits());
        }
        m.insert(r + 0x2c, 0x40 << 24);
        // Only the first ray is visible (the others have zero opacity).
        let s = faces_rays(slot_value, work_value, position, |a| *m.get(&a).unwrap_or(&0));
        assert_eq!(s.len(), 1);
        assert_eq!((s[0].corners[0][..2].to_vec(), s[0].corners[3][..2].to_vec()), (vec![2048.0, 2047.5], vec![2148.0, 2048.5]));
        assert_eq!((s[0].uv[0][0], s[0].uv[2][0]), (0.75, 0.875));
        assert_eq!((s[0].colors[0], s[0].colors[2][3]), ([0x10, 0x20, 0x40, 0x40], 0x20));
        assert_eq!(s[0].blend_value, ADDITIVE_SCREEN);
    }
}
