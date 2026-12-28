//! Point systems of the "Opus" engine embedded in the modules (dissolution sparks, orbiting particles): these
//! modules send their own packets. Here we READ their structures in RAM at the ENTRY of the module's drawing function
//! (before it makes them advance), without modifying anything: the module's function keeps running.
//! The function is recognised by the signature of its code (its address changes from one module to another).
//! Origin: ref/ffxdecomp overlays/group11/09044/ovl_09044_draw_ring.c, ovl_09044_94d8.c, vu0_overlay.h
//! (ovl_put_orbit_point). Present in 101 and 100 modules out of 465 (tools/signatures.py).
use crate::{map::Image, effects::{Homogeneous, Sprite}};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Family {
    /// `opus_dissolve_sparks_draw(Ring *, float matrix[4][4])`
    Sparks,
    /// `opus_orbit_particles_draw(pool, emetteurs, sub, node_value, mtx1, mtx2, freeze)`
    Orbit,
}

/// Code words taken into account by the signature.
const WORDS: usize = 48;
const SIGNATURE_SPARKS: u64 = 0xb192_da70_1367_3b0d;
const SIGNATURE_ORBIT: u64 = 0x8666_4924_2a84_9e3b;
/// The game's sine table (eff_sin_t, 4096 steps per turn).
const TABLE_SINUS: u32 = 0x004f_4610;
/// White texture of a point (TBP and CBP out of range of the game's textures, 1x1).
pub const TEX0_POINT: u64 = 0x3fff | 0x3fff << 37;
const PARTICLES_MAX: u32 = 4096;
const ALPHA_ADDITIVE: u8 = 0x48;

/// To send once to the render layer (`Textures::add_image`): grey 128, so that the colour of the point
/// passes as it is through the modulation "128 = 1.0".
pub fn image_point() -> (u64, Image) {
    (TEX0_POINT, Image { width_value: 1, height_value: 1, rgba: vec![128; 4], key_value: Default::default(), name_value: None })
}

fn n<const N: usize>(ram: &[u8], a: u32) -> [u8; N] {
    let o = crate::place(a);
    ram.get(o..o + N).map_or([0; N], |v| v.try_into().unwrap())
}
fn u8_(ram: &[u8], a: u32) -> u8 { n::<1>(ram, a)[0] }
fn u16_(ram: &[u8], a: u32) -> u16 { u16::from_le_bytes(n(ram, a)) }
fn u32_(ram: &[u8], a: u32) -> u32 { u32::from_le_bytes(n(ram, a)) }
fn f32_(ram: &[u8], a: u32) -> f32 { f32::from_le_bytes(n(ram, a)) }
fn vec3_(ram: &[u8], a: u32) -> [f32; 3] { std::array::from_fn(|i| f32_(ram, a + 4 * i as u32)) }

/// Signature of a code independent of its address: the immediate fields and the jump targets are erased.
pub fn signature(ram: &[u8], address_value: u32) -> u64 {
    (0..WORDS as u32).fold(0xcbf2_9ce4_8422_2325u64, |h, i| {
        let w = u32_(ram, address_value + 4 * i);
        let mask_value = match w >> 26 {
            0 | 0x10..=0x13 | 0x1c => w,
            2 | 3 => w & 0xfc00_0000,
            _ => w & 0xffff_0000,
        };
        (h ^ mask_value as u64).wrapping_mul(0x100_0000_01b3)
    })
}

/// Is the module function located at `address_value` a drawing function taken over here? (To remember by address.)
pub fn recognize(ram: &[u8], address_value: u32) -> Option<Family> {
    match signature(ram, address_value) {
        SIGNATURE_SPARKS => Some(Family::Sparks),
        SIGNATURE_ORBIT => Some(Family::Orbit),
        _ => None,
    }
}

/// Point of a game pixel. `p` is in the matrix frame (row vector, towards the homogeneous game screen).
fn point(m: &[[f32; 4]; 4], p: [f32; 3], color_value: [u8; 4], blend_value: u8, output: &mut Vec<Sprite>) {
    let e: Homogeneous = std::array::from_fn(|c| p[0] * m[0][c] + p[1] * m[1][c] + p[2] * m[2][c] + m[3][c]);
    if e[3] <= 0.0 || color_value[3] == 0 { return; }
    let corner = |dx: f32, dy: f32| [e[0] + dx * e[3], e[1] + dy * e[3], e[2], e[3]];
    output.push(Sprite { without_z: false, write_z: false,
        corners: [corner(0.0, 0.0), corner(1.0, 0.0), corner(0.0, 1.0), corner(1.0, 1.0)], uv: [[0.5; 2]; 4], colors: [color_value; 4],
        repeat: false, tex0: TEX0_POINT, anime: None, blend_value, emitter_value: 0, ident: 0, mist: Default::default()
    });
}

/// Points of the call. `arguments`: registers a0-a3, t0-t2 on entry to the function.
pub fn note(family: Family, arguments: [u32; 7], ram: &[u8]) -> Vec<Sprite> {
    let mut output = Vec::new();
    let matrix = |a: u32| -> [[f32; 4]; 4] { std::array::from_fn(|i| std::array::from_fn(|j| f32_(ram, a + 16 * i as u32 + 4 * j as u32))) };
    let reserve = arguments[0];
    let count_data = u32_(ram, reserve).min(PARTICLES_MAX);
    match family {
        // Ring: { position, colour, speed, s16 age } over 32 bytes; visible for 32 images.
        Family::Sparks => {
            let m = matrix(arguments[1]);
            for k in 0..count_data {
                let e = reserve + 0x10 + 32 * k;
                let age = u16_(ram, e + 0x1c) as i16 as i32;
                if !(0..32).contains(&age) { continue; }
                let (p, v) = (vec3_(ram, e), vec3_(ram, e + 0x10));
                let p = std::array::from_fn(|i| (p[i] + v[i]) / 16.0);
                let alpha = (if age < 16 { age } else { 32 - age } * 8) as u8;
                let [r, g, b, _] = n::<4>(ram, e + 0x0c);
                point(&m, p, [r, g, b, alpha], ALPHA_ADDITIVE, &mut output);
            }
        }
        // Particles of 0x30 bytes spinning around a centre; blend chosen by the sub-object.
        Family::Orbit => {
            let (m, blend_value, freeze) = (matrix(arguments[5]), u8_(ram, arguments[2] + 0xc2), arguments[6] != 0);
            for k in 0..count_data {
                let e = reserve + 0x10 + 0x30 * k;
                let mut life = u16_(ram, e) as u32;
                if life == 0 { continue; }
                let [mut radius_value, radius_speed, mut x, mut vx, ax] = std::array::from_fn(|i| f32_(ram, e + 8 + 4 * i as u32));
                let mut angle = u16_(ram, e + 0x1c);
                let mut alpha = u8_(ram, e + 2);
                if !freeze {
                    // What the function is going to write before drawing.
                    vx += ax;
                    life -= 1;
                    radius_value += radius_speed;
                    x += vx;
                    angle = angle.wrapping_add(u16_(ram, e + 0x1e));
                    alpha = if life >= 32 { 128 } else { (life * 128 / 32) as u8 };
                }
                let sinus = |a: u32| f32_(ram, TABLE_SINUS + 4 * (a & 0x0fff));
                let c = vec3_(ram, e + 0x20);
                let a = angle as i16 as i32 as u32;
                point(&m, [x + c[0], sinus(a) * radius_value + c[1], sinus(a.wrapping_add(1024)) * radius_value + c[2]], [128, 128, 128, alpha], blend_value, &mut output);
            }
        }
    }
    output
}
