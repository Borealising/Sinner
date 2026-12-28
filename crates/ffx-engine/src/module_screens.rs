//! Drawings specific to the battle modules that work on the screen: veils, bands, Wakka's rollers, Scan blur,
//! scrambled lines, focus triangle.
//! On ENTRY to the drawing function we READ its arguments and variables in RAM and return `Sprite`s; nothing is
//! emitted, read back or written in the game's RAM. Coordinates: the game's own (screen centre = 2048, w = 1).
//! Origin: ref/ffxdecomp/overlays/group11/{09064,09065,09320,09396,09437,09438,09439,09559,09609,09715}.
//! None of these functions has been seen on screen: (frozen textures, order in the image).
use std::sync::atomic::{AtomicU32, Ordering};

use crate::{effects::{Sprite, TEX0_SCREEN}, module_drawings::{loaded_addresses, tex0_du_module, Call}, module_particles::TEX0_POINT};

/// FROZEN image of the screen (game buffer 0x1A00): the photo taken by the GPU at `effect_framebuffer_capture`.
pub const TEX0_FREEZE: u64 = crate::effects::TEX0_PHOTO;

// Signatures (`modules_points::signature`) computed on the modules of the ISO.
pub const SIGNATURE_ROLL: u64 = 0xe574_82ad_6354_464e;
pub const SIGNATURE_SHADOW_ROLL: u64 = 0x381e_faa3_913e_f70e;
pub const SIGNATURE_FRAME: u64 = 0x9394_05cd_a986_44aa;
pub const SIGNATURE_SYMBOL: u64 = 0xcc38_340f_b70c_45c5;
/// `effect_limit_overlay_draw` AND `reels_limit_window_draw`: same first 48 words, same veil.
pub const SIGNATURE_VEIL_LIMIT: u64 = 0x94c2_6e26_6038_f6a8;
pub const SIGNATURE_CAPTURE: u64 = 0x0f3f_cd3d_0d99_9d6f;
pub const SIGNATURE_RESTORE: u64 = 0x5d69_e96c_061a_a47f;
pub const SIGNATURE_SCAN_SHIFT: u64 = 0xe478_8073_e680_fecf;
pub const SIGNATURE_SCAN_TINT: u64 = 0x2ded_0c68_bc09_354b;
pub const SIGNATURE_SCAN_REDUCE: u64 = 0x7e2c_3967_a9f4_4a3d;
pub const SIGNATURE_SCAN_ENLARGE: u64 = 0x3c67_f840_ab01_81b1;
pub const SIGNATURE_LINES_WAVE: u64 = 0x3615_42b9_bc11_114d;
pub const SIGNATURE_LINES_CUT: u64 = 0x88be_0b4e_6db0_53d0;
pub const SIGNATURE_WHITE_FADE: u64 = 0xb1c8_fd88_e1e2_50fe;
pub const SIGNATURE_POSE_CAPTURE: u64 = 0xc919_4b6b_a464_25e2;
pub const SIGNATURE_STRIPS_SHAKEN: u64 = 0xd249_8570_adaa_8c6d;
pub const SIGNATURE_WHITE_LIGHTNING: u64 = 0x0af5_b205_886b_eb6d;
pub const SIGNATURE_FRAME_OF_REFERENCE_CAMERA: u64 = 0xe9cf_1876_7f0d_e051;

const ALPHA_BLEND: u8 = 0x44;
const ALPHA_ADDITIVE: u8 = 0x48;
const ALPHA_FIXED: u8 = 0x64;
const OPAQUE: u8 = 0x88;
/// Edges of the game image in GS coordinates (512 x 416 centred on 2048, shifted by half a pixel).
const LEFT: f32 = 1791.5;
const TOP: f32 = 1839.5;
const RIGHT: f32 = LEFT + 512.0;
const BOTTOM: f32 = TOP + 416.0;
/// The screen occupies the first 416 lines of its 512 copy.
const V_SCREEN: f32 = 416.0 / 512.0;
/// Pointer to the state of `rand` (0x2efd78: lw 0x5681a4, field +0x58).
const RAND_STATE: u32 = 0x0056_81a4;

fn n<const N: usize>(ram: &[u8], a: u32) -> [u8; N] {
    let o = crate::place(a);
    ram.get(o..o + N).map_or([0; N], |v| v.try_into().unwrap())
}
fn u8_(ram: &[u8], a: u32) -> u8 { n::<1>(ram, a)[0] }
fn s32_(ram: &[u8], a: u32) -> i32 { i32::from_le_bytes(n(ram, a)) }
fn u32_(ram: &[u8], a: u32) -> u32 { u32::from_le_bytes(n(ram, a)) }
fn f32_(ram: &[u8], a: u32) -> f32 { f32::from_le_bytes(n(ram, a)) }

/// Quad: top-left, top-right, bottom-left, bottom-right corners.
fn quad(xy: [[f32; 2]; 4], z: f32, uv: [[f32; 2]; 4], colors: [[u8; 4]; 4], tex0: u64, blend_value: u8) -> Sprite {
    Sprite { corners: xy.map(|[x, y]| [x, y, z, 1.0]), uv, colors, repeat: false, tex0, anime: None, blend_value, emitter_value: 0, without_z: true, write_z: false, ident: 0, mist: Default::default() }
}
/// Aligned rectangle; `p` and `t` = [x0, y0, x1, y1].
fn rectangle(p: [f32; 4], t: [f32; 4], color_value: [u8; 4], tex0: u64, blend_value: u8) -> Sprite {
    let corners = |[x0, y0, x1, y1]: [f32; 4]| [[x0, y0], [x1, y0], [x0, y1], [x1, y1]];
    quad(corners(p), 0.0, corners(t), [color_value; 4], tex0, blend_value)
}
/// Flat fill without texture, high colour and low colour.
fn flat_area(p: [f32; 4], top_value: [u8; 4], bottom: [u8; 4], blend_value: u8) -> Sprite {
    let mut s = rectangle(p, [0.5; 4], top_value, TEX0_POINT, blend_value);
    s.colors = [top_value, top_value, bottom, bottom];
    s
}

/// Module globals read (`lw`) by the start of the function, without duplicates, in order.
fn global(ram: &[u8], function: u32, words_value: u32) -> Vec<u32> {
    let mut v: Vec<u32> = Vec::new();
    for (_, read, a) in loaded_addresses(ram, function, words_value) {
        if read && (0x01b0_0000..0x01c0_0000).contains(&a) && !v.contains(&a) { v.push(a); }
    }
    v
}

// ---------------------------------------------------------------- Overdrives: veil and frozen image

/// `effect_framebuffer_capture`: the game keeps the current image. Nothing to draw; the engine must freeze ITS own image.
pub fn effect_framebuffer_capture(_: &Call, _: &[u8]) -> Vec<Sprite> { Vec::new() }

/// `effect_framebuffer_restore`: already rendered by `effect_limit_overlay_draw`, its only caller (it must go
/// BEFORE the veil, yet this entry point is reached after that of the veil).
pub fn effect_framebuffer_restore(_: &Call, _: &[u8]) -> Vec<Sprite> { Vec::new() }

/// `effect_limit_overlay_draw` / `reels_limit_window_draw`: frozen image, black veil (up to 64/128), then bands
/// top and bottom (80 lines, up to 128/128). Timer = second global read (the first: "captured image").
pub fn effect_limit_overlay_draw(a: &Call, ram: &[u8]) -> Vec<Sprite> {
    let Some(&timer) = global(ram, a.address_value, 130).get(1) else { return Vec::new() };
    let rest = 10 - s32_(ram, timer);
    let veil = [0, 0, 0, (rest * 64 / 10).clamp(0, 255) as u8];
    let (edge, nothing) = ([0, 0, 0, (rest * 128 / 10).clamp(0, 255) as u8], [0; 4]);
    vec![
        rectangle([LEFT, TOP, RIGHT, BOTTOM], [0.0, 0.0, 1.0, V_SCREEN], [128; 4], TEX0_FREEZE, OPAQUE),
        flat_area([LEFT, TOP, RIGHT, BOTTOM], veil, veil, ALPHA_BLEND),
        flat_area([LEFT, TOP, RIGHT, TOP + 80.0], edge, nothing, ALPHA_BLEND),
        flat_area([LEFT, BOTTOM - 80.0, RIGHT, BOTTOM], nothing, edge, ALPHA_BLEND),
    ]
}

// ---------------------------------------------------------------- Wakka's rollers (09609)

const ROLL_WIDTH: i32 = 0x37;
const ROLL_HEIGHT: i32 = 0x69;
const SYMBOL_HEIGHT: i32 = 0x23;

/// Symbol `sym` at (x, y in sixteenths): table { texture rank, u, v } of the module.
fn symbol(ram: &[u8], function: u32, sym: u32, x: i32, y16: i32, w: i32, h: i32, rgb: u8, alpha: u8) -> Option<Sprite> {
    let table = loaded_addresses(ram, function, 40).into_iter().find(|c| !c.1 && (0x01b0_0000..0x01c0_0000).contains(&c.2))?.2;
    let e = table + 12 * sym;
    let tex0 = tex0_du_module(ram, function, u32_(ram, e))?;
    let (u, v) = (f32_(ram, e + 4), f32_(ram, e + 8));
    let (x0, y0) = (LEFT + x as f32, TOP + y16 as f32 / 16.0);
    Some(rectangle([x0, y0, x0 + w as f32, y0 + h as f32], [u, v, u + 0.5, v + 0.48], [rgb, rgb, rgb, alpha], tex0, ALPHA_BLEND))
}

/// Cuts an aligned rectangle (and its uvs) to the window [x0, y0, x1, y1].
fn cut(mut s: Sprite, f: [f32; 4]) -> Option<Sprite> {
    let (p0, p1) = (s.corners[0], s.corners[3]);
    let (t0, t1) = (s.uv[0], s.uv[3]);
    let q = [p0[0].max(f[0]), p0[1].max(f[1]), p1[0].min(f[2]), p1[1].min(f[3])];
    if q[0] >= q[2] || q[1] >= q[3] { return None; }
    let u = |x: f32| t0[0] + (t1[0] - t0[0]) * (x - p0[0]) / (p1[0] - p0[0]);
    let v = |y: f32| t0[1] + (t1[1] - t0[1]) * (y - p0[1]) / (p1[1] - p0[1]);
    let corners = |[x0, y0, x1, y1]: [f32; 4]| [[x0, y0], [x1, y0], [x0, y1], [x1, y1]];
    s.corners = corners(q).map(|[x, y]| [x, y, 0.0, 1.0]);
    s.uv = corners([u(q[0]), v(q[1]), u(q[2]), v(q[3])]);
    Some(s)
}

/// `real_slot_draw_real(roll, x, y)`: the four symbols, cut to the reel's window. The shadow and the frame
/// then come from their own functions, called by the game.
pub fn real_slot_draw_real(a: &Call, ram: &[u8]) -> Vec<Sprite> {
    let (roll, x, y) = (a.r[0], a.r[1] as i32, a.r[2] as i32);
    // The symbol function is the target of the first `jal` followed by the loop: we find it by its signature.
    let Some(draw_value) = (0..0x100).map(|i| u32_(ram, a.address_value + 4 * i)).filter(|w| w >> 26 == 3)
        .map(|w| (w & 0x03ff_ffff) << 2)
        .find(|&f| f >= 0x01b0_0000 && crate::module_particles::signature(ram, f) == SIGNATURE_SYMBOL) else { return Vec::new() };
    let (table, position) = (u32_(ram, roll), s32_(ram, roll + 4));
    let (count_data, symbols) = (s32_(ram, table), u32_(ram, table + 4));
    // Blink counter: value the function is going to write before drawing.
    let mut phase = s32_(ram, roll + 0x14) + 1;
    if phase > 3 { phase = -3; }
    let mut index_value = position >> 16;
    let mut y16 = (y << 4) - (((position & 0xffff) * SYMBOL_HEIGHT) >> 12);
    // Window = SCISSOR register set by the game, inclusive bounds, limited to the screen.
    let clamp_value = |v: i32, size_value: i32, max: i32| if v > max { (0, max) } else { (v.max(0), (v + size_value).min(max)) };
    let ((fx0, fx1), (fy0, fy1)) = (clamp_value(x, ROLL_WIDTH, 0x200), clamp_value(y, ROLL_HEIGHT, 0x1a0));
    let window = [LEFT + fx0 as f32, TOP + fy0 as f32, LEFT + fx1 as f32 + 1.0, TOP + fy1 as f32 + 1.0];
    let mut output = Vec::new();
    for _ in 0..4 {
        let sym = u8_(ram, symbols.wrapping_add(index_value as u32)) as u32;
        let rgb = if sym == 10 { let p = phase.abs(); (p * 0x80 + (3 - p) * 0xf0) / 3 } else { 0x80 };
        output.extend(symbol(ram, draw_value, sym, x, y16, ROLL_WIDTH, SYMBOL_HEIGHT, rgb.clamp(0, 255) as u8, 0x80).and_then(|s| cut(s, window)));
        index_value += 1;
        if index_value >= count_data { index_value = 0; }
        y16 += SYMBOL_HEIGHT << 4;
    }
    output
}

/// `real_slot_draw_symbol(sym, x, y16, w, h, rgb, alpha)`: result banner only; the calls made by a reel
/// (w = 0x37, h = 0x23) are already rendered, cut, by `real_slot_draw_real`.
pub fn real_slot_draw_symbol(a: &Call, ram: &[u8]) -> Vec<Sprite> {
    let [sym, x, y16, w, h, rgb, alpha, _] = a.r;
    if (w as i32, h as i32) == (ROLL_WIDTH, SYMBOL_HEIGHT) { return Vec::new(); }
    symbol(ram, a.address_value, sym, x as i32, y16 as i32, w as i32, h as i32, rgb.min(255) as u8, alpha.min(255) as u8).into_iter().collect()
}

/// `real_slot_draw_real_shade(x, y)`: black gradient at the top (60 lines) and at the bottom (60 lines) of the reel.
pub fn real_slot_draw_real_shade(a: &Call, _: &[u8]) -> Vec<Sprite> {
    let (x, y) = (LEFT + a.r[0] as i32 as f32, TOP + a.r[1] as i32 as f32);
    let (black, nothing, right_value) = ([0, 0, 0, 0x70], [0; 4], x + ROLL_WIDTH as f32);
    vec![
        flat_area([x, y, right_value, y + 60.0], black, nothing, ALPHA_BLEND),
        flat_area([x, y + 46.0, right_value, y + 106.0], nothing, black, ALPHA_BLEND),
    ]
}

/// `real_slot_draw_frame_border(x, y, w, h, outer grey, inner grey, alpha)`: two one-pixel rectangles.
pub fn real_slot_draw_frame_border(a: &Call, _: &[u8]) -> Vec<Sprite> {
    let [x, y, w, h, c1, c2, alpha, _] = a.r.map(|v| v as i32);
    let (x, y) = (LEFT + x as f32, TOP + y as f32);
    let mut output = Vec::with_capacity(8);
    for (removal, gray) in [(0, c1), (1, c2)] {
        let g = gray.clamp(0, 255) as u8;
        let c = [g, g, g, alpha.clamp(0, 255) as u8];
        let (x0, y0) = (x + removal as f32, y + removal as f32);
        let (x1, y1) = (x + (w - removal) as f32, y + (h - removal) as f32);
        for p in [[x0, y0, x1 + 1.0, y0 + 1.0], [x0, y1, x1 + 1.0, y1 + 1.0], [x0, y0 + 1.0, x0 + 1.0, y1], [x1, y0 + 1.0, x1 + 1.0, y1]] {
            output.push(flat_area(p, c, c, ALPHA_BLEND));
        }
    }
    output
}

// ---------------------------------------------------------------- Scan (09064)

/// Corners [x0, y0, x1, y1] from -1 to 1 -> GS coordinates that the function writes (half a pixel at the origin, 9/16 at the end).
fn full_screen(c: [f32; 4]) -> [f32; 4] {
    let v = |v: f32, scale_value: f32, offset: f32| (v * scale_value * 16.0 - offset + 32768.0) as u32 as f32 / 16.0;
    [v(c[0], 256.0, 8.0), v(c[1], 208.0, 8.0), v(c[2], 256.0, 9.0), v(c[3], 208.0, 9.0)]
}

/// `scan_dma_blend_fb_offset(packet, alpha, u0, v0, u1, v1, x0, y0, x1, y1)`: the screen pasted back shifted (blur).
/// `f` = f12..f19; `y1`, the ninth float, is on top of the stack.
pub fn scan_dma_blend_fb_offset(a: &Call, f: &[f32; 8], _: &[u8]) -> Vec<Sprite> {
    let [alpha, u0, v0, u1, v1, x0, y0, x1] = *f;
    let t = [u0 * 0.5 + 0.5, (v0 * 0.5 + 0.5) * V_SCREEN, u1 * 0.5 + 0.5, (v1 * 0.5 + 0.5) * V_SCREEN];
    let color_value = [128, 128, 128, (alpha * 128.0).clamp(0.0, 255.0) as u8];
    vec![rectangle(full_screen([x0, y0, x1, f32::from_bits(a.stack[0])]), t, color_value, TEX0_SCREEN, ALPHA_BLEND)]
}

/// `scan_dma_draw_tint_rect(packet, r, g, b, a, x0, y0, x1, y1)`; `f` = f12..f15. Black: plain flat fill.
pub fn scan_dma_draw_tint_rect(a: &Call, f: &[f32; 8], _: &[u8]) -> Vec<Sprite> {
    let color_value: [u8; 4] = std::array::from_fn(|i| a.r[1 + i].min(255) as u8);
    let c = [f[0], f[1], f[2], f[3]];
    let tex0 = if color_value[..3] == [0; 3] { TEX0_POINT } else { TEX0_SCREEN };
    let t = [c[0] * 0.5 + 0.5, (c[1] * 0.5 + 0.5) * V_SCREEN, c[2] * 0.5 + 0.5, (c[3] * 0.5 + 0.5) * V_SCREEN];
    vec![rectangle(full_screen(c), t, color_value, tex0, ALPHA_BLEND)]
}

/// `scan_dma_capture_fb_half`: half-size reduced copy off screen; nothing visible.
pub fn scan_dma_capture_fb_half(_: &Call, _: &[u8]) -> Vec<Sprite> { Vec::new() }

/// `scan_dma_blend_half_to_fb(packet, alpha, x0, y0, x1, y1)`; `f` = f12..f16. APPROXIMATE: the full-resolution image
/// replaces the reduced copy (the reduction blur is missing).
pub fn scan_dma_blend_half_to_fb(_: &Call, f: &[f32; 8], _: &[u8]) -> Vec<Sprite> {
    let color_value = [128, 128, 128, (f[0] * 128.0).clamp(0.0, 255.0) as u8];
    vec![rectangle(full_screen([f[1], f[2], f[3], f[4]]), [0.0, 0.0, 1.0, V_SCREEN], color_value, TEX0_SCREEN, ALPHA_BLEND)]
}

// ---------------------------------------------------------------- Scrambled lines (09065 and 128 other modules)

/// Draw in [-1, 1]. The game uses the VU0 random register, absent from the RAM: an engine-specific sequence.
fn random() -> f32 {
    static SEED: AtomicU32 = AtomicU32::new(0x2545_f491);
    let mut g = SEED.load(Ordering::Relaxed);
    g ^= g << 13;
    g ^= g >> 17;
    g ^= g << 5;
    SEED.store(g, Ordering::Relaxed);
    (g >> 8) as f32 / (1 << 23) as f32 - 1.0
}

/// `opus_scanline_sprites_draw_wave(prm, alpha)`: 416 lines of the screen, each slid horizontally at random.
/// `alpha` = byte of the ALPHA register.
pub fn opus_scanline_sprites_draw_wave(a: &Call, ram: &[u8]) -> Vec<Sprite> {
    let amplitude = f32_(ram, a.r[0] + 0x40) / 4096.0;
    (0..416).map(|k| {
        let (y, t, r) = (1840.0 + k as f32, k as f32 / 512.0, random() * amplitude);
        let mut s = rectangle([1792.0, y, 2304.0, y + 1.0], [r, t, r + 1.0, t + 1.0 / 256.0], [128; 4], TEX0_SCREEN, a.r[1] as u8);
        s.repeat = true;
        s
    }).collect()
}

/// `opus_scanline_sprites_draw_split(&tex0, alpha)`: a texture of the module, two half-lines per line.
pub fn opus_scanline_sprites_draw_split(a: &Call, ram: &[u8]) -> Vec<Sprite> {
    let tex0 = u64::from_le_bytes(n(ram, a.r[0]));
    let mut output = Vec::with_capacity(832);
    for k in 0..416 {
        let (y, t) = (1840.0 + k as f32, k as f32 / 256.0);
        for x in [1792.0, 2048.0] {
            let r = random();
            let mut s = rectangle([x, y, x + 256.0, y + 1.0], [r, t, r + 1.0, t + 1.0 / 256.0], [0x60, 0x60, 0x60, 0x80], tex0, a.r[1] as u8);
            s.repeat = true;
            output.push(s);
        }
    }
    output
}

// ---------------------------------------------------------------- Mind Blast (09396), Game Over (09715)

/// `mind_blast_white_fade_task`: additive white over the whole image, tested against the depth (z = 0x300000).
/// Counters read on entry; the function counts them down before drawing.
pub fn mind_blast_white_fade_task(a: &Call, ram: &[u8]) -> Vec<Sprite> {
    let Some(&work_value) = global(ram, a.address_value, 20).first() else { return Vec::new() };
    let work_value = u32_(ram, work_value);
    let (wait_value, mut rest) = (s32_(ram, work_value + 0xc04), s32_(ram, work_value + 0xc08));
    if wait_value <= 0 {
        if rest <= 0 { return Vec::new(); }
        rest -= 1;
    }
    let mut s = flat_area([LEFT, TOP, RIGHT, BOTTOM], [255; 4], [255; 4], ALPHA_ADDITIVE);
    let alpha = (rest * 255 / 60) as u8;
    s.colors = [[255, 255, 255, alpha]; 4];
    s.corners.iter_mut().for_each(|c| c[2] = 0x30_0000 as f32);
    s.without_z = false;
    vec![s]
}

/// `mind_blast_upload_capture_cb`: reloads the captured screen as the texture of the shards (TEX0_FREEZE); draws nothing.
pub fn mind_blast_upload_capture_cb(_: &Call, _: &[u8]) -> Vec<Sprite> { Vec::new() }

/// `screen_overlay_draw_white_flash_cb`: entirely white screen (alpha 128 = 1.0), before the module's particles.
pub fn screen_overlay_draw_white_flash_cb(_: &Call, _: &[u8]) -> Vec<Sprite> {
    let c = [255, 255, 255, 128];
    vec![flat_area([LEFT, TOP, RIGHT, BOTTOM], c, c, ALPHA_BLEND)]
}

// ---------------------------------------------------------------- Sonic Tail (09320)

/// `effect_draw_jittered_screen_strips(x offset, y offset, max height, count, r, g, b, a)`: strips of the screen
/// pasted back at random, then the whole screen tinted. The draws replay `rand` from its state, without writing it.
pub fn effect_draw_jittered_screen_strips(a: &Call, ram: &[u8]) -> Vec<Sprite> {
    let [dx, dy, height_max, count_data, r, g, b, alpha] = a.r;
    let mut state_value = u32_(ram, u32_(ram, RAND_STATE) + 0x58);
    let mut pull = |module: u32| {
        state_value = state_value.wrapping_mul(0x41c6_4e6d).wrapping_add(0x3039);
        ((state_value & 0x7fff_ffff) % module.max(1)) as i32
    };
    let opacity = (alpha & 0xff) as u8;
    let mut output = Vec::new();
    for _ in 0..count_data.min(1024) {
        let line_value = pull(417);
        let height_value = pull(height_max + 1) + 1;
        let left_value = 0x700 - pull(dx + 1);
        let right_value = 0x900 + pull(dx + 1);
        let gap = pull(dy + 1);
        let half = height_value / 2;
        let y = [0x730 + line_value - gap, 0x730 + line_value + half, 0x730 + line_value + gap + height_value].map(|v| v as f32 - 0.5);
        let v = [line_value, line_value + half, line_value + height_value].map(|v| v as f32 / 512.0);
        for i in 0..2 {
            output.push(rectangle([left_value as f32 - 0.5, y[i], right_value as f32 - 0.5, y[i + 1]], [0.0, v[i], 1.0, v[i + 1]],
                [128, 128, 128, opacity], TEX0_SCREEN, ALPHA_FIXED));
        }
    }
    output.push(rectangle([LEFT, TOP, RIGHT, BOTTOM], [0.0, 0.0, 1.0, V_SCREEN], [r as u8, g as u8, b as u8, opacity], TEX0_SCREEN, ALPHA_FIXED));
    output
}

// ---------------------------------------------------------------- Delta Attack (09559)

/// `effect_camera_draw_debug_marker`: focus triangle. No caller in the five modules that contain it (neither `jal`
/// nor pointer): the game does not draw it, nor does the engine.
pub fn effect_camera_draw_debug_marker(_: &Call, _: &[u8]) -> Vec<Sprite> { Vec::new() }

#[cfg(test)]
mod trials;
