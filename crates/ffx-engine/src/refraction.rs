//! Models that show the image behind them, bent according to their relief (`pppRefract_Step` 0x286630,
//! `pppRefract_BuildPackets`, ppp_refract_vu0.h): water, glass, shock waves. Untextured triangles of an OMD; each
//! vertex reads the image at its place, shifted in the direction centre of model -> vertex. Alpha blend, depth tested.
use crate::effects::{rank_depth, Ram, Sprite, TEX0_SCREEN, TEX0_PREVIOUS};
use crate::spells::CallSpell;

pub const DRAWING_REFRACTION: u32 = 0x0028_6630;
/// ppvMng, g_PppCurrentHeapMgr, g_pppScreenMatrix.
const EMITTER_IN_COURSE: u32 = 0x006a_3920;
const MANAGER: u32 = 0x006a_3924;
const SCREEN_GAME: u32 = 0x006a_3a70;
/// g_pppFpSlotTable: emitters of the map.
const EMITTERS: std::ops::Range<u32> = 0x006e_3bd0..0x006e_3bd0 + 0x80 * 128;
const OBJ_POINTS: u32 = 0x90;
const OBJ_WORK: u32 = 0xa0;
/// Corner of the game screen in the GS window (XYOFFSET), minus half a pixel.
const ORIGIN: [f32; 2] = [1791.5, 1839.5];
const TRIANGLES_MAX: u32 = 4096;
const CLOSING_MAX: u32 = 0x4000;

/// Is the emitter the game is drawing one of the map's?
pub fn is_map(ram: &[u8]) -> bool { EMITTERS.contains(&(Ram(ram).u32(EMITTER_IN_COURSE) & 0x01ff_ffff)) }

/// Address of the kept coordinates (`ParticleSharedUv`), to read before the game advances it; 0: none.
pub fn coordinates_kept(ram: &[u8], base: u32, key_value: u32, ctx: u32) -> u32 {
    let r = Ram(ram);
    if r.u8(key_value + 0x14) < 4 { return 0; }
    let pointer = r.u32(base + OBJ_WORK + r.u32(r.u32(ctx + 12)) + 8);
    if pointer == 0 { 0 } else { r.u32(pointer) }
}

/// Game side, after `pppRefract_Step(base, key_value, ctx)`: the triangles, and their rank in the sort table.
pub fn read_data(ram: &[u8], base: u32, key_value: u32, ctx: u32, kept: u32) -> (Vec<Sprite>, Vec<i32>) {
    let r = Ram(ram);
    let (mut output, mut ranks_value) = (Vec::new(), Vec::new());
    let emitter_value = r.u32(EMITTER_IN_COURSE);
    let offsets = r.u32(ctx + 12);
    let zone = |i: u32| base + OBJ_WORK + r.u32(offsets + 4 * i);
    // {frame, model, force, speed, acceleration, kept buffer and coordinates, mode}
    let (model, buffer_value, mode) = (r.u32(key_value + 4), r.u8(key_value + 0x14), r.u8(key_value + 0x15));
    if model == 0xffff || emitter_value == 0 { return (output, ranks_value); }
    let tint: [f32; 4] = std::array::from_fn(|i| (r.s16(zone(1) + 2 * i as u32) * r.u16(emitter_value + 0x70 + 2 * i as u32) as i32) as f32 / 67_108_864.0);
    if tint[3] == 0.0 { return (output, ranks_value); }
    let force = r.f32(zone(0)) * r.f32(emitter_value + 0x60);
    let (screen, view_value) = (r.matrix(SCREEN_GAME), r.matrix(zone(2)));
    let mesh = r.u32(r.u32(r.u32(MANAGER) + 0x20) + 0x20 * model + 0x1c);
    if mesh == 0 { return (output, ranks_value); }
    let points = match r.u32(base + OBJ_POINTS) { 0 => mesh + r.u32(mesh + 8), p => p };
    let tex0 = if buffer_value < 2 && buffer_value & 1 != 0 { TEX0_PREVIOUS } else { TEX0_SCREEN };
    let read_back = if buffer_value & 8 != 0 { kept } else { 0 };
    let mut rank = 0;
    let mut group = mesh + r.u32(mesh + 4);
    while r.u8(group + 1) == 0 && rank < TRIANGLES_MAX && group < 0x0200_0000 {
        let n = r.u16(group + 2) as u32;
        for t in (0..n.min(TRIANGLES_MAX)).map(|i| group + 0x10 + 0x14 * i) {
            let place = rank;
            rank += 1;
            let mut outside = false;
            let vertices: [_; 3] = std::array::from_fn(|k| {
                let k = k as u32;
                let p = points + 6 * r.u16(t + 12 + 2 * k) as u32;
                let p = [0, 2, 4].map(|o| r.s16(p + o) as f32);
                let v: [f32; 3] = std::array::from_fn(|c| (0..3).map(|i| p[i] * view_value[i][c]).sum::<f32>() + view_value[3][c]);
                let c = [screen[0][0] * v[0] + screen[2][0] * v[2], screen[1][1] * v[1] + screen[2][1] * v[2],
                    screen[2][2] * v[2] + screen[3][2], screen[2][3] * v[2] + screen[3][3]];
                let q = 1.0 / c[3];
                let xy = [c[0] * q, c[1] * q];
                outside |= !(c[3] >= 1.0 && xy.iter().all(|a| (0.0..=4096.0).contains(a)));
                let mut d: [f32; 3] = std::array::from_fn(|i| v[i] - view_value[3][i]);
                let l = d.iter().map(|a| a * a).sum::<f32>().sqrt().max(1e-9);
                d = d.map(|a| a / l);
                if mode != 0 { d = [d[0] * d[2], d[1] * d[2], d[2]]; }
                let uv: [f32; 2] = std::array::from_fn(|i| {
                    let pixel = if read_back != 0 { r.f32(read_back + 0x30 * place + 0x10 * k + 4 * i as u32) * 1024.0 }
                        else { xy[i] + d[i] * screen[i][i] * force * (screen[3][3] + q) - ORIGIN[i] };
                    // The game clamps to the screen per PIXEL (here the filter): clamping the vertices would stretch the image.
                    pixel / 512.0
                });
                let color_value: [u8; 4] = std::array::from_fn(|i| (r.u8(t + 4 * k + i as u32) as f32 * tint[i]).clamp(0.0, 255.0) as u8);
                (c, uv, color_value)
            });
            if outside { continue; }
            // A model is often made transparent over its whole edge: no need to send those faces.
            if vertices.iter().all(|s| s.2[3] == 0) { continue; }
            let [a, b, c] = vertices;
            let z = [a.0, b.0, c.0].into_iter().min_by(|x, y| (x[2] / x[3]).total_cmp(&(y[2] / y[3]))).unwrap();
            ranks_value.push(rank_depth(&[z]));
            output.push(Sprite { corners: [a.0, b.0, c.0, c.0], uv: [a.1, b.1, c.1, c.1], colors: [a.2, b.2, c.2, c.2], repeat: false,
                tex0, anime: None, blend_value: 0x44, emitter_value: 0, without_z: false, write_z: false, ident: (DRAWING_REFRACTION as u64) << 32 | base as u64, mist: Default::default() });
        }
        group += 0x10 + 0x14 * n;
        if n == 0 || group - mesh > 0x10 * CLOSING_MAX { break; }
    }
    (output, ranks_value)
}

/// Refraction of a module, stored among its other drawings: one call per triangle would keep the order but cost dearly;
/// the triangles of a model travel together, each with its rank.
pub fn in_call(base: u32, sprites: &[Sprite], ranks_value: &[i32]) -> Option<CallSpell> {
    if sprites.is_empty() { return None; }
    let mut data_value = Vec::with_capacity(sprites.len() * WORDS * 4);
    for (s, rank) in sprites.iter().zip(ranks_value) {
        for m in s.corners[..3].iter().flatten().chain(s.uv[..3].iter().flatten()) { data_value.extend_from_slice(&m.to_le_bytes()); }
        for c in &s.colors[..3] { data_value.extend_from_slice(c); }
        data_value.extend_from_slice(&((*rank as u32) << 1 | (s.tex0 == TEX0_PREVIOUS) as u32).to_le_bytes());
    }
    Some(CallSpell { function: DRAWING_REFRACTION, object: base, data_value, copy: Vec::new() })
}
/// 3 corners, 3 uvs, 3 colours, rank and texture.
const WORDS: usize = 12 + 6 + 3 + 1;

pub(crate) fn from_call(a: &CallSpell, e: u16, output: &mut Vec<Sprite>, ranks_value: &mut Vec<i32>) {
    ranks_value.resize(output.len(), 0);
    for d in a.data_value.chunks_exact(4 * WORDS) {
        let r = Ram(d);
        let corner = |i: u32| std::array::from_fn(|c| r.f32(16 * i + 4 * c as u32));
        let uv = |i: u32| std::array::from_fn(|c| r.f32(48 + 8 * i + 4 * c as u32));
        let color_value = |i: u32| r.u32(72 + 4 * i).to_le_bytes();
        let end_value = r.u32(84);
        output.push(Sprite { corners: [corner(0), corner(1), corner(2), corner(2)], uv: [uv(0), uv(1), uv(2), uv(2)], colors: [color_value(0), color_value(1), color_value(2), color_value(2)],
            repeat: false, tex0: if end_value & 1 != 0 { TEX0_PREVIOUS } else { TEX0_SCREEN }, anime: None, blend_value: 0x44, emitter_value: e, without_z: false, write_z: false, ident: 0, mist: Default::default() });
        ranks_value.push((end_value >> 1) as i32);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn triangle_deviate() {
        let mut ram = vec![0u8; 0x70_0000];
        let mut word_value = |a: u32, v: u32| ram[a as usize..a as usize + 4].copy_from_slice(&v.to_le_bytes());
        let f = f32::to_bits;
        let (base, key_value, ctx, dec, emitter_value, manager, res, omd) = (0x1000, 0x2000, 0x2100, 0x2200, 0x3000, 0x4000, 0x5000, 0x6000);
        word_value(EMITTER_IN_COURSE, emitter_value);
        word_value(MANAGER, manager);
        word_value(manager + 0x20, res);
        word_value(res + 0x1c, omd);
        word_value(emitter_value + 0x60, f(1.0));
        for i in 0..2 { word_value(emitter_value + 0x70 + 4 * i, 0x1000_1000); }
        word_value(ctx + 12, dec);
        for (i, d) in [0u32, 0x20, 0x40].into_iter().enumerate() { word_value(dec + 4 * i as u32, d); }
        word_value(base + OBJ_WORK, f(100.0));
        for i in 0..2 { word_value(base + OBJ_WORK + 0x20 + 4 * i, 0x4000_4000); }
        // View: model at 1000 in front; screen: focal length 1000, centre 2048.
        for (a, v) in [(0, 1.0), (20, 1.0), (40, 1.0), (56, 1000.0), (60, 1.0)] { word_value(base + OBJ_WORK + 0x40 + a, f(v)); }
        for (a, v) in [(0, 1000.0), (20, 1000.0), (32, 2048.0), (36, 2048.0), (40, 0.0), (44, 1.0), (56, 768_000.0)] { word_value(SCREEN_GAME + a, f(v)); }
        word_value(omd + 4, 0x20);
        word_value(omd + 8, 0x100);
        word_value(omd + 0x20, 1 << 16);
        for i in 0..3 { word_value(omd + 0x30 + 4 * i, 0x8080_8080); }
        word_value(omd + 0x3c, 1 << 16);
        word_value(omd + 0x40, 2);
        word_value(omd + 0x44, 0xff00);
        // Vertices (100,0,0) (0,100,0) (-100,0,0).
        for (i, v) in [100i16, 0, 0, 0, 100, 0, -100, 0, 0].into_iter().enumerate() { ram[omd as usize + 0x100 + 2 * i..][..2].copy_from_slice(&v.to_le_bytes()); }
        let (s, ranks_value) = read_data(&ram, base, key_value, ctx, 0);
        assert_eq!(s.len(), 1);
        assert_eq!((s[0].tex0, s[0].colors[0], s[0].blend_value), (TEX0_SCREEN, [128; 4], 0x44));
        assert_eq!(s[0].corners[0], [2_148_000.0, 2_048_000.0, 768_000.0, 1000.0]);
        // Direction (1, 0) x focal length x strength / w = 100 pixels to the right.
        assert!((s[0].uv[0][0] * 512.0 - (2148.0 + 100.0 - 1791.5)).abs() < 1e-3);
        assert_eq!(ranks_value, [29]);
        let a = in_call(base, &s, &ranks_value).unwrap();
        let (mut s2, mut r2) = (Vec::new(), Vec::new());
        from_call(&a, 0, &mut s2, &mut r2);
        s2[0].ident = s[0].ident;
        assert_eq!((format!("{s2:?}"), r2), (format!("{s:?}"), ranks_value));
    }
}
