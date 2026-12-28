//! Shards of the battle modules (`opus_shards_draw`, ref/ffxdecomp overlays/draw_shards.inc.c): glints, debris and
//! droplets, one textured triangle per living shard. The same function is embedded in 131 modules.
//!
//! The game's function advances the shards then stores its triangles in the sort table. The game keeps
//! running it; the call is noted at the entry, and the matrices it computed are read at the end of the image.
use crate::effects::{Homogeneous, Sprite};
use crate::module_drawings::{matrix_, fixed_blend, n, byte, transform, triangle, u16_, u32_, vec4_};
use crate::spells::CallSpell;

/// Locator of these calls in the spell list (the real address changes from one module to another).
pub const GLOWS: u32 = 0x01b0_1840;
pub const SIGNATURE: u64 = 0xd8dc_1c1a_8db6_b17e;

// `P4Thread`: local matrix, matrix to the screen, parameters. `P4Prm`: list of shards.
const THREAD_LOCALE: u32 = 0x80;
const THREAD_SCREEN: u32 = 0xc0;
const THREAD_PARAMETERS: u32 = 0x220;
const PARAMETERS_LIST: u32 = 0xbc;
// `P4Shards`: flags, count, TEX0, ALPHA (high byte: fixed opacity), then the shards.
const GLOWS_LIST: u32 = 0x20;
const REPEAT: u32 = 4;
// `P4Shard`.
const SIZE: u32 = 0x100;
const VERTICES: u32 = 0x10;
const TEXTURE: u32 = 0x40;
const LIFE: u32 = 0xb0;
const MATRIX: u32 = 0xc0;
const COUNT_MAX: u32 = 4096;
/// Bytes per noted shard: address, life, three points, three (u, v), three colours.
const NOTE: usize = 4 * (2 + 12 + 3 + 3);
const HEAD: usize = 16;

/// On entry to the function: only the execution thread (a0) is kept.
pub fn note(thread_value: u32) -> CallSpell { CallSpell { function: GLOWS, object: thread_value, data_value: Vec::new(), copy: Vec::new() } }

/// At the end of the image: copy of the living shards, placed by the game.
pub fn complete(ram: &[u8], a: &mut CallSpell) {
    let thread_value = a.object;
    let list_value = u32_(ram, u32_(ram, thread_value + THREAD_PARAMETERS).wrapping_add(PARAMETERS_LIST));
    if list_value == 0 { return; }
    let (locale, screen) = (matrix_(ram, thread_value + THREAD_LOCALE), matrix_(ram, thread_value + THREAD_SCREEN));
    let d = &mut a.data_value;
    d.extend([0, 8, 12, 16].into_iter().flat_map(|o| u32_(ram, list_value + o).to_le_bytes()));
    for k in 0..u32_(ram, list_value + 4).min(COUNT_MAX) {
        let e = list_value + GLOWS_LIST + SIZE * k;
        let life = u32_(ram, e + LIFE);
        if life as i32 <= 0 { continue; }
        // The axes already contain the local matrix; the position, no.
        let mut m = matrix_(ram, e + MATRIX);
        m[3] = transform(&locale, [m[3][0], m[3][1], m[3][2], 1.0]);
        let points = [0, 1, 2].map(|i| { let v = vec4_(ram, e + VERTICES + 16 * i); transform(&screen, transform(&m, [v[0], v[1], v[2], 1.0])) });
        d.extend(e.to_le_bytes());
        d.extend(life.to_le_bytes());
        d.extend(points.iter().flatten().flat_map(|v| v.to_le_bytes()));
        for o in [TEXTURE, 0] { for i in 0..3 { d.extend(n::<4>(ram, e + o + 4 * i)); } }
    }
}

/// Noted triangles, each with its own depth in the sort table.
pub fn faces(data_value: &[u8], emitter_value: u16, output: &mut Vec<Sprite>) {
    if data_value.len() < HEAD { return; }
    let tex0 = u32_(data_value, 4) as u64 | (u32_(data_value, 8) as u64) << 32;
    let (blend_value, opacity) = fixed_blend(data_value[12], data_value[13]);
    for note in data_value[HEAD..].chunks_exact(NOTE) {
        let corners: [Homogeneous; 3] = std::array::from_fn(|i| vec4_(note, 8 + 16 * i as u32));
        if corners.iter().any(|c| c[3] <= 0.0) { continue; }
        let life = u32_(note, 4) as i32 as f32 / 4096.0;
        let uv = std::array::from_fn(|i| [0, 2].map(|c| u16_(note, 56 + 4 * i as u32 + c) as f32 / 4096.0));
        let colors = std::array::from_fn(|i| { let c: [u8; 4] = n(note, 68 + 4 * i as u32); [c[0], c[1], c[2], opacity.unwrap_or(byte(c[3] as f32 * life))] });
        output.push(Sprite { repeat: u32_(data_value, 0) & REPEAT != 0, write_z: false, emitter_value, ident: (GLOWS as u64) << 32 | u32_(note, 0) as u64,
            ..triangle(corners, uv, colors, tex0, blend_value, false) });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::module_particles::signature;

    #[test]
    fn glow_alive_on_two() {
        let mut r = vec![0u8; 0x0200_4000];
        let mut word_value = |a: u32, v: u32| r[a as usize..a as usize + 4].copy_from_slice(&v.to_le_bytes());
        let (thread_value, parameters, list_value) = (0x1000u32, 0x2000u32, 0x3000u32);
        word_value(thread_value + THREAD_PARAMETERS, parameters);
        word_value(parameters + PARAMETERS_LIST, list_value);
        for i in 0..4 { word_value(thread_value + THREAD_LOCALE + 20 * i, 1f32.to_bits()); word_value(thread_value + THREAD_SCREEN + 20 * i, 1f32.to_bits()); }
        word_value(thread_value + THREAD_LOCALE + 48, 10f32.to_bits()); // translation locale x = 10
        word_value(list_value, 4);
        word_value(list_value + 4, 2);
        word_value(list_value + 8, 0x1234);
        word_value(list_value + 16, 0x48);
        let e = list_value + GLOWS_LIST + SIZE; // the first is dead
        word_value(e, 0x8030_2010);
        word_value(e + VERTICES, 3f32.to_bits());
        word_value(e + TEXTURE, 0x0800_1000);
        word_value(e + LIFE, 2048);
        for i in 0..4 { word_value(e + MATRIX + 20 * i, 1f32.to_bits()); }
        word_value(e + MATRIX + 48, 5f32.to_bits()); // position x = 5
        let mut a = note(thread_value);
        complete(&r, &mut a);
        let mut s = Vec::new();
        faces(&a.data_value, 7, &mut s);
        assert_eq!(s.len(), 1);
        assert_eq!(s[0].corners[0], [18.0, 0.0, 0.0, 1.0]);
        assert_eq!((s[0].uv[0], s[0].colors[0], s[0].tex0, s[0].blend_value, s[0].repeat), ([1.0, 0.5], [0x10, 0x20, 0x30, 64], 0x1234, 0x48, true));
    }

    #[test]
    fn modules_de_l_iso() {
        let Ok(mut iso) = ffx_assets::iso::Iso::open_data(std::path::Path::new(&std::env::var("FFX_ISO").unwrap_or_default())) else { eprintln!("ISO missing: not checked"); return };
        const BASE: usize = 0x01b0_0000;
        let mut ram = vec![0u8; 0x0200_0000];
        let mut found_value = 0;
        for i in 9000..9800u32 {
            let Some(e) = iso.inputs.get(i as usize).copied() else { continue };
            if e.separator || e.disc_size == 0 { continue; }
            let Ok(m) = iso.read_data(i) else { continue };
            ram[BASE..].fill(0);
            let l = m.len().min(ram.len() - BASE);
            ram[BASE..BASE + l].copy_from_slice(&m[..l]);
            for a in (BASE..BASE + l.saturating_sub(4)).step_by(4).map(|a| a as u32) {
                let w = u32_(&ram, a);
                if w >> 16 != 0x27bd || w & 0x8000 == 0 { continue; }
                found_value += (signature(&ram, a) == SIGNATURE) as u32;
            }
        }
        assert_eq!(found_value, 131);
    }
}
