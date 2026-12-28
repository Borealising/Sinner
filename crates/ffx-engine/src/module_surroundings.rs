//! `vu0_env_tri_draw(model, matrix, environment TEX0, alpha scale, mode)`: textured mesh, then additive
//! environment reflection (ref/ffxdecomp overlays/group11/09128/ovl_09128_45b8.c, 10 copies in the ISO).
//! Call: a0 model, a1 world-to-screen matrix, a2 TEX0, a3 alpha scale (128 = 1), t0 mode.
use crate::{effects::{Homogeneous, Sprite},
    module_drawings::{loaded_addresses, matrix_, n, rotation, s16_, transform, triangle, u16_, u32_, vec4_, Call, FACES_MAX}};

/// Signature (`modules_points::signature`) computed on the modules of the ISO.
pub const SIGNATURE_ENV: u64 = 0x0148_4c57_e5eb_e12d;

fn bytes_(ram: &[u8], a: u32) -> [u8; 4] { n(ram, a) }
fn three(ram: &[u8], a: u32) -> [f32; 3] { [s16_(ram, a), s16_(ram, a + 2), s16_(ram, a + 4)] }

pub fn env_sorting(a: &Call, ram: &[u8]) -> Vec<Sprite> {
    let (model, mode) = (a.r[0], a.r[4]);
    let screen = matrix_(ram, a.r[1]);
    let (tex_env, scale_value) = (a.r64[2], a.r[3] as i32);
    let Some(angles) = loaded_addresses(ram, a.address_value, 60).into_iter()
        .find(|c| !c.1 && (0x01b0_0000..0x01c0_0000).contains(&c.2)).map(|c| vec4_(ram, c.2)) else { return Vec::new() };
    let turn = rotation(angles);
    // Game CLAMP: 0 (repeat) if the model's flag 4 is set, 5 (clamp) otherwise.
    let repeat = u32_(ram, model) & 4 != 0;
    let mut group = model.wrapping_add(u32_(ram, model + 4));
    let positions = model.wrapping_add(u32_(ram, model + 8));
    let normals = model.wrapping_add(u32_(ram, model + 12));
    let mut rest = s16_(ram, model + 0x10) as i32;
    let mut output = Vec::new();
    while rest > 0 {
        let count_item = s16_(ram, group + 2) as i32;
        if bytes_(ram, group)[1] != 3 || count_item <= 0 || count_item as u32 > FACES_MAX || output.len() as u32 > FACES_MAX { break; }
        let tex0 = u32_(ram, group + 8) as u64 | (u32_(ram, group + 12) as u64) << 32;
        for k in 0..count_item as u32 {
            let face = group + 0x10 + 0x28 * k;
            let mut corners: [Homogeneous; 3] = [[0.0; 4]; 3];
            let (mut uv, mut reflection) = ([[0.0; 2]; 3], [[0.0; 2]; 3]);
            let mut colors = [[0u8; 4]; 3];
            let (mut outside, mut z, mut de_dos) = (false, 0.0f32, false);
            for i in 0..3u32 {
                let j = i as usize;
                let p = three(ram, positions + 6 * u16_(ram, face + 0x0c + 2 * i) as u32);
                corners[j] = transform(&screen, [p[0], p[1], p[2], 1.0]);
                let [x, y, pz, w] = corners[j];
                // Game test: vertex behind the camera or outside the guard band 0..4096.
                outside |= !(w > 0.0 && (0.0..=4096.0 * w).contains(&x) && (0.0..=4096.0 * w).contains(&y));
                z += pz / w / 3.0;
                uv[j] = [s16_(ram, face + 0x14 + 4 * i) / 4096.0, s16_(ram, face + 0x16 + 4 * i) / 4096.0];
                let raw_value = three(ram, normals + 6 * u16_(ram, face + 0x20 + 2 * i) as u32);
                let nr = transform(&turn, [raw_value[0] / 4096.0, raw_value[1] / 4096.0, raw_value[2] / 4096.0, 1.0]);
                de_dos |= nr[2] > 0.0;
                reflection[j] = [(nr[0] + 1.0) * 0.5, (nr[1] + 1.0) * 0.5];
                let [r, v, b, al] = bytes_(ram, face + 4 * i);
                colors[j] = [r, v, b, (al as i32 * scale_value / 128).clamp(0, 255) as u8];
            }
            if outside || !(z <= 0x02ff_ffff as f32) { continue; }
            let mut base = triangle(corners, uv, colors, tex0, 0x44, false);
            base.repeat = repeat;
            output.push(base);
            // Mode 1: no reflection when a normal looks backwards.
            if !(mode == 1 && de_dos) {
                let mut s = triangle(corners, reflection, colors, tex_env, 0x48, false);
                (s.repeat, s.write_z) = (repeat, false);
                output.push(s);
            }
        }
        rest -= count_item;
        group += 0x10 + 0x28 * count_item as u32;
    }
    output
}

#[cfg(test)]
mod trials {
    use super::*;

    fn write_value(ram: &mut [u8], a: u32, v: u32) { let o = a as usize; ram[o..o + 4].copy_from_slice(&v.to_le_bytes()); }
    fn short(ram: &mut [u8], a: u32, v: i16) { let o = a as usize; ram[o..o + 2].copy_from_slice(&v.to_le_bytes()); }

    #[test]
    fn two_passes_per_triangle() {
        let mut ram = vec![0u8; 0x0200_0000];
        let (code, model, matrix) = (0x1b0_0000u32, 0x1000u32, 0x2000u32);
        write_value(&mut ram, code, 0x3c02_01b0);
        write_value(&mut ram, code + 4, 0x2445_1000);
        for i in 0..4 { write_value(&mut ram, matrix + 20 * i, 1.0f32.to_bits()); }
        for (d, v) in [(4, 0x20), (8, 0x100), (12, 0x200)] { write_value(&mut ram, model + d, v); }
        short(&mut ram, model + 0x10, 1);
        let group = model + 0x20;
        ram[group as usize + 1] = 3;
        short(&mut ram, group + 2, 1);
        write_value(&mut ram, group + 8, 0x1234);
        let face = group + 0x10;
        for i in 0..3 {
            write_value(&mut ram, face + 4 * i, 0x8040_2010);
            short(&mut ram, face + 0x0c + 2 * i, i as i16);
            short(&mut ram, face + 0x14 + 4 * i, 2048);
            short(&mut ram, model + 0x100 + 6 * i, 2000);
            short(&mut ram, model + 0x102 + 6 * i, 2000 + i as i16);
        }
        // Single normal: (0, 0, -1).
        short(&mut ram, model + 0x204, -4096);
        let a = Call { address_value: code, r: [model, matrix, 0, 64, 1, 0, 0, 0], r64: [0, 0, 0x99, 0, 0, 0, 0, 0], ..Default::default() };
        let s = env_sorting(&a, &ram);
        assert_eq!(s.len(), 2);
        assert_eq!((s[0].tex0, s[0].blend_value, s[0].colors[0], s[0].uv[0]), (0x1234, 0x44, [0x10, 0x20, 0x40, 0x40], [0.5, 0.0]));
        assert_eq!((s[1].tex0, s[1].blend_value, s[1].uv[0]), (0x99, 0x48, [0.5, 0.5]));
        assert_eq!(s[0].corners[1], [2000.0, 2001.0, 0.0, 1.0]);
        // Normal reversed: mode 1 keeps the base alone.
        short(&mut ram, model + 0x204, 4096);
        assert_eq!(env_sorting(&a, &ram).len(), 1);
        // Vertex outside the guard band: triangle dropped.
        short(&mut ram, model + 0x100, -5);
        assert!(env_sorting(&a, &ram).is_empty());
    }
}
