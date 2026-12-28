use super::*;
use std::collections::BTreeSet;

const FUNCTION: u32 = 0x01b0_1000;

fn ram() -> Vec<u8> { vec![0; 0x0200_0000] }
fn write_value(r: &mut [u8], a: u32, v: u32) { r[a as usize..a as usize + 4].copy_from_slice(&v.to_le_bytes()); }
fn code(r: &mut [u8], a: u32, words_value: &[u32]) { for (i, &m) in words_value.iter().enumerate() { write_value(r, a + 4 * i as u32, m); } }
fn it(rt: u32, v: u32) -> u32 { 0x0f << 26 | rt << 16 | v >> 16 }
fn lw(rt: u32, rs: u32, d: u32) -> u32 { 0x23 << 26 | rs << 21 | rt << 16 | d }
fn addiu(rt: u32, rs: u32, d: u32) -> u32 { 9 << 26 | rs << 21 | rt << 16 | d }
fn jal(a: u32) -> u32 { 3 << 26 | a >> 2 }
fn call(r: &[u32]) -> Call {
    let mut a = Call { address_value: FUNCTION, r: [0; 8], ..Default::default() };
    a.r[..r.len()].copy_from_slice(r);
    a
}
/// (x0, y0, x1, y1) relative to the top-left corner of the screen.
fn frame_value(s: &Sprite) -> [f32; 4] { [s.corners[0][0] - LEFT, s.corners[0][1] - TOP, s.corners[3][0] - LEFT, s.corners[3][1] - TOP] }

#[test]
fn limit_veil() {
    let mut r = ram();
    code(&mut r, FUNCTION, &[it(2, 0x01b0_0000), lw(2, 2, 0x100), it(3, 0x01b0_0000), lw(3, 3, 0x200)]);
    write_value(&mut r, 0x01b0_0200, 5);
    let s = effect_limit_overlay_draw(&call(&[]), &r);
    assert_eq!(s.len(), 4);
    assert_eq!((s[0].tex0, frame_value(&s[0])), (TEX0_FREEZE, [0.0, 0.0, 512.0, 416.0]));
    assert_eq!(s[1].colors[0], [0, 0, 0, 32]);
    assert_eq!((frame_value(&s[2]), s[2].colors[0][3], s[2].colors[2][3]), ([0.0, 0.0, 512.0, 80.0], 64, 0));
    assert_eq!((frame_value(&s[3]), s[3].colors[0][3], s[3].colors[2][3]), ([0.0, 336.0, 512.0, 416.0], 0, 64));
}

#[test]
fn capture_and_restoring_not_draw_nothing() {
    let r = ram();
    assert!(effect_framebuffer_capture(&call(&[]), &r).is_empty());
    assert!(effect_framebuffer_restore(&call(&[]), &r).is_empty());
}

const SYMBOL: u32 = 0x01b0_3000;
const TABLE: u32 = 0x01b0_4000;
const FOLDER: u32 = 0x01c0_0000;

/// Made symbol function: loads the table and the OEF2 directory as the module does.
fn pose_symbol(r: &mut [u8], a: u32) {
    code(r, a, &[it(8, 0x01b0_0000), addiu(8, 8, 0x4000), it(4, FOLDER), jal(0x002b_49a0), addiu(4, 4, 0)]);
    write_value(r, FOLDER + 8, 0x100);
    write_value(r, FOLDER + 68, 20);
    for k in 0..20 { write_value(r, FOLDER + 0x100 + 32 * k, 0x1000 + k); }
    for k in 0..11 {
        write_value(r, TABLE + 12 * k, k);
        write_value(r, TABLE + 12 * k + 4, 0.25f32.to_bits());
        write_value(r, TABLE + 12 * k + 8, 0.5f32.to_bits());
    }
}

#[test]
fn banner_symbol() {
    let mut r = ram();
    pose_symbol(&mut r, FUNCTION);
    let s = real_slot_draw_symbol(&call(&[3, 0x41, 0x4e << 4, 0x28, 0x19, 0x80, 0x60]), &r);
    assert_eq!((s.len(), s[0].tex0, frame_value(&s[0])), (1, 0x1003, [65.0, 78.0, 105.0, 103.0]));
    assert_eq!((s[0].uv[0], s[0].uv[3], s[0].colors[0]), ([0.25, 0.5], [0.75, 0.98], [128, 128, 128, 96]));
    // Call coming from a reel: already rendered by the reel.
    assert!(real_slot_draw_symbol(&call(&[3, 0, 0, 0x37, 0x23, 0x80, 0x80]), &r).is_empty());
}

#[test]
fn roll_cut_a_its_window() {
    let mut r = ram();
    pose_symbol(&mut r, SYMBOL);
    // The expected signature cannot be made: a real module is taken for it (see `signatures_in_iso`);
    // here we check the refusal without a recognised symbol function.
    code(&mut r, FUNCTION, &[jal(SYMBOL)]);
    assert!(real_slot_draw_real(&call(&[0x0100_0000, 10, 20]), &r).is_empty());
    // Geometry with the real symbol function of module 09609.
    let Some(module) = module(9609) else { return };
    r[0x01b0_0000..0x01b0_0000 + module.len()].copy_from_slice(&module);
    const DRAWING: u32 = 0x01b0_2b30;
    let words_value = loaded_addresses(&r, DRAWING, 40);
    let table = words_value.iter().find(|c| !c.1 && (0x01b0_0000..0x01c0_0000).contains(&c.2)).unwrap().2;
    let folder_value = loaded_addresses(&r, DRAWING, 120).into_iter().filter(|c| !c.1 && c.2 >= 0x01b0_0000 && c.2 != table).last().unwrap().2;
    assert_eq!(folder_value, 0x01c0_3dd0, "g_tex_se_oef2_data (units.json)");
    write_value(&mut r, folder_value + 8, 0x100);
    write_value(&mut r, folder_value + 68, 64);
    for k in 0..64 { write_value(&mut r, folder_value + 0x100 + 32 * k, 0x1000 + k); write_value(&mut r, folder_value + 0x104 + 32 * k, 0); }
    for k in 0..11 { write_value(&mut r, table + 12 * k, k); }
    const ROLL: u32 = 0x0100_0000;
    write_value(&mut r, ROLL, ROLL + 0x100);
    write_value(&mut r, ROLL + 4, 1 << 16 | 0x8000);
    write_value(&mut r, ROLL + 0x100, 3);
    write_value(&mut r, ROLL + 0x104, ROLL + 0x200);
    r[ROLL as usize + 0x200..ROLL as usize + 0x203].copy_from_slice(&[1, 2, 10]);
    let mut a = call(&[ROLL, 100, 50]);
    a.address_value = 0x01b0_3318;
    let s = real_slot_draw_real(&a, &r);
    // Position at half a symbol (17.5 lines): the first is cut at the top, the fourth at the bottom.
    assert_eq!(s.len(), 4);
    assert_eq!(s.iter().map(|s| s.tex0).collect::<Vec<_>>(), [0x1002, 0x100a, 0x1001, 0x1002]);
    assert_eq!(frame_value(&s[0]), [100.0, 50.0, 155.0, 67.5]);
    assert_eq!(frame_value(&s[3]), [100.0, 137.5, 155.0, 156.0]);
    // Symbol 10: counter 0 -> 1, i.e. (128 + 2 x 240) / 3.
    assert_eq!(s[1].colors[0][0], 202);
}

#[test]
fn roll_shadow() {
    let s = real_slot_draw_real_shade(&call(&[100, 50]), &ram());
    assert_eq!((frame_value(&s[0]), s[0].colors[0][3], s[0].colors[2][3]), ([100.0, 50.0, 155.0, 110.0], 0x70, 0));
    assert_eq!((frame_value(&s[1]), s[1].colors[0][3], s[1].colors[2][3]), ([100.0, 96.0, 155.0, 156.0], 0, 0x70));
}

#[test]
fn roll_frame() {
    let s = real_slot_draw_frame_border(&call(&[10, 20, 0x37, 0x69, 0xc0, 0x50, 0x80]), &ram());
    assert_eq!(s.len(), 8);
    assert_eq!((frame_value(&s[0]), s[0].colors[0]), ([10.0, 20.0, 66.0, 21.0], [0xc0, 0xc0, 0xc0, 0x80]));
    assert_eq!(frame_value(&s[1]), [10.0, 125.0, 66.0, 126.0]);
    assert_eq!((frame_value(&s[4]), s[4].colors[0][0]), ([11.0, 21.0, 65.0, 22.0], 0x50));
    assert_eq!(frame_value(&s[7]), [64.0, 22.0, 65.0, 124.0]);
}

#[test]
fn scan_copy_shifted() {
    let mut a = call(&[0]);
    a.stack[0] = 1.0f32.to_bits();
    let s = scan_dma_blend_fb_offset(&a, &[0.25, -1.0, -1.0, 1.0, 1.0, -1.0, -0.5, 1.0], &ram());
    // y0 = -0.5: 2048 - 104 - 0.5 = 1943.5; end: 2304 - 9/16.
    assert_eq!(frame_value(&s[0]), [0.0, 104.0, 511.9375 - 0.0, 415.9375]);
    assert_eq!((s[0].uv[0], s[0].uv[3], s[0].colors[0][3], s[0].tex0), ([0.0, 0.0], [1.0, V_SCREEN], 32, TEX0_SCREEN));
}

#[test]
fn scan_tint() {
    let s = scan_dma_draw_tint_rect(&call(&[0, 0, 0, 0, 48]), &[-1.0, -1.0, 1.0, 1.0, 0.0, 0.0, 0.0, 0.0], &ram());
    assert_eq!((frame_value(&s[0]), s[0].colors[0], s[0].tex0), ([0.0, 0.0, 511.9375, 415.9375], [0, 0, 0, 48], TEX0_POINT));
}

#[test]
fn scan_reduction_and_return_value() {
    assert!(scan_dma_capture_fb_half(&call(&[]), &ram()).is_empty());
    let s = scan_dma_blend_half_to_fb(&call(&[]), &[0.5, -1.0, -1.0, 0.0, 0.0, 0.0, 0.0, 0.0], &ram());
    assert_eq!((frame_value(&s[0]), s[0].colors[0][3]), ([0.0, 0.0, 255.9375, 207.9375], 64));
}

#[test]
fn lines_in_wave() {
    let mut r = ram();
    write_value(&mut r, 0x0100_0040, 204.8f32.to_bits());
    let s = opus_scanline_sprites_draw_wave(&call(&[0x0100_0000, 0x44]), &r);
    assert_eq!(s.len(), 416);
    assert_eq!(frame_value(&s[415]), [0.5, 415.5, 512.5, 416.5]);
    assert!(s.iter().all(|s| s.uv[0][0].abs() <= 0.05 + 1e-6 && (s.uv[1][0] - s.uv[0][0] - 1.0).abs() < 1e-6 && s.repeat && s.blend_value == 0x44));
}

#[test]
fn lines_cut() {
    let mut r = ram();
    write_value(&mut r, 0x0100_0000, 0x1234);
    let s = opus_scanline_sprites_draw_split(&call(&[0x0100_0000, 0x48]), &r);
    assert_eq!((s.len(), s[0].tex0, s[0].blend_value), (832, 0x1234, 0x48));
    assert_eq!((frame_value(&s[0]), frame_value(&s[1])), ([0.5, 0.5, 256.5, 1.5], [256.5, 0.5, 512.5, 1.5]));
    assert_eq!((s[2].uv[0][1], s[2].uv[2][1]), (1.0 / 256.0, 2.0 / 256.0));
}

#[test]
fn white_fade() {
    let mut r = ram();
    code(&mut r, FUNCTION, &[it(2, 0x01b0_0000), lw(3, 2, 0x100)]);
    write_value(&mut r, 0x01b0_0100, 0x0100_0000);
    write_value(&mut r, 0x0100_0c08, 31);
    let s = mind_blast_white_fade_task(&call(&[]), &r);
    assert_eq!((frame_value(&s[0]), s[0].colors[0], s[0].corners[0][2], s[0].without_z), ([0.0, 0.0, 512.0, 416.0], [255, 255, 255, 127], 3_145_728.0, false));
    write_value(&mut r, 0x0100_0c08, 0);
    assert!(mind_blast_white_fade_task(&call(&[]), &r).is_empty());
}

#[test]
fn pose_de_la_capture() { assert!(mind_blast_upload_capture_cb(&call(&[]), &ram()).is_empty()); }

#[test]
fn white_lightning() {
    let s = screen_overlay_draw_white_flash_cb(&call(&[]), &ram());
    assert_eq!((frame_value(&s[0]), s[0].colors[0]), ([0.0, 0.0, 512.0, 416.0], [255, 255, 255, 128]));
}

#[test]
fn strips_shaken() {
    let mut r = ram();
    // Zero state: successive states 0x3039, 0xc53f_6c4a... computed by hand for the first draw (12345 % 417 = 252).
    write_value(&mut r, RAND_STATE, 0x0100_0000);
    let s = effect_draw_jittered_screen_strips(&call(&[0, 0, 0, 1, 0x80, 0x40, 0x80, 0x20]), &r);
    // Without game (0, 0, max height 0): height 1, band [line, line] then [line, line + 1], the whole screen in width.
    assert_eq!(s.len(), 3);
    assert_eq!(frame_value(&s[0]), [0.0, 252.0, 512.0, 252.0]);
    assert_eq!(frame_value(&s[1]), [0.0, 252.0, 512.0, 253.0]);
    assert_eq!((s[1].uv[0][1], s[1].uv[2][1]), (252.0 / 512.0, 253.0 / 512.0));
    assert_eq!((s[2].colors[0], s[2].blend_value), ([0x80, 0x40, 0x80, 0x20], ALPHA_FIXED));
    assert_eq!(u32_(&r, 0x0100_0058), 0, "the engine does not write the state");
}

#[test]
fn setting_frame_of_reference_at_point() { assert!(effect_camera_draw_debug_marker(&call(&[]), &ram()).is_empty()); }

// ---------------------------------------------------------------- Signatures on the modules of the ISO

/// The group of modules starts at file 9072 on this disc (9044 for the decompilation).
const DISC_OFFSET: u32 = 28;
const MODULES: std::ops::Range<u32> = 9044..10233;

fn open_data() -> Option<ffx_assets::iso::Iso> {
    ffx_assets::iso::Iso::open_data(std::path::Path::new(&std::env::var("FFX_ISO").unwrap_or_default())).ok()
}
fn module(number_value: u32) -> Option<Vec<u8>> {
    open_data()?.read_data(number_value + DISC_OFFSET).ok()
}

/// Plausible function starts: after a `jr ra`, stack opening, `jal` targets, addresses formed by lui/addiu.
fn starts(m: &[u8]) -> BTreeSet<usize> {
    let w: Vec<u32> = m.chunks_exact(4).map(|c| u32::from_le_bytes(c.try_into().unwrap())).collect();
    let mut d = BTreeSet::new();
    let mut tops = [None::<u32>; 32];
    let mut add_value = |a: u32| if a >= 0x01b0_0000 && ((a - 0x01b0_0000) as usize / 4) < w.len() { d.insert((a - 0x01b0_0000) as usize / 4); };
    for (i, &x) in w.iter().enumerate() {
        let here_value = 0x01b0_0000 + 4 * i as u32;
        if x == 0x03e0_0008 {
            let mut k = i + 2;
            while w.get(k) == Some(&0) { k += 1; }
            add_value(0x01b0_0000 + 4 * k as u32);
        }
        if x >> 16 == 0x27bd && x & 0x8000 != 0 { add_value(here_value); }
        if x >> 26 == 3 || x >> 26 == 2 { add_value((x & 0x03ff_ffff) << 2); }
        let (rs, rt) = ((x >> 21 & 31) as usize, (x >> 16 & 31) as usize);
        if x >> 26 == 0x0f { tops[rt] = Some(x << 16); }
        if x >> 26 == 9 { if let Some(h) = tops[rs] { add_value(h.wrapping_add(x as i16 as u32)); } }
    }
    d
}

#[test]
fn signatures_in_iso() {
    let Some(mut iso) = open_data() else { eprintln!("ISO missing: not checked"); return };
    let rolls = [9609, 9688, 9735, 9736, 9737, 9738, 9739, 9740, 9741, 9742];
    let limits_value = [9437, 9438, 9439, 9440, 9441, 9494];
    let all_value: Vec<u32> = limits_value.iter().chain(&rolls).copied().collect();
    let expected_value: [(&str, u64, Vec<u32>); 16] = [
        ("roll", SIGNATURE_ROLL, rolls.to_vec()),
        ("shadow", SIGNATURE_SHADOW_ROLL, rolls.to_vec()),
        ("frame", SIGNATURE_FRAME, rolls.to_vec()),
        ("symbol", SIGNATURE_SYMBOL, rolls.to_vec()),
        ("veil", SIGNATURE_VEIL_LIMIT, all_value.clone()),
        ("capture", SIGNATURE_CAPTURE, all_value.clone()),
        ("restore", SIGNATURE_RESTORE, all_value),
        ("scan shifted", SIGNATURE_SCAN_SHIFT, vec![9064]),
        ("scan tinted", SIGNATURE_SCAN_TINT, vec![9064]),
        ("scan reduced", SIGNATURE_SCAN_REDUCE, vec![9064]),
        ("scan enlarged", SIGNATURE_SCAN_ENLARGE, vec![9064]),
        ("white fade", SIGNATURE_WHITE_FADE, vec![9396]),
        ("pose capture", SIGNATURE_POSE_CAPTURE, vec![9396]),
        ("strips", SIGNATURE_STRIPS_SHAKEN, vec![9320]),
        ("lightning", SIGNATURE_WHITE_LIGHTNING, vec![9715, 9757]),
        ("marker", SIGNATURE_FRAME_OF_REFERENCE_CAMERA, vec![9559, 9563, 9655, 9711, 9712]),
    ];
    let sought: Vec<u64> = expected_value.iter().map(|a| a.1).chain([SIGNATURE_LINES_WAVE, SIGNATURE_LINES_CUT]).collect();
    let mut found_value = vec![BTreeSet::new(); sought.len()];
    let mut r = ram();
    for number_value in MODULES {
        let i = number_value + DISC_OFFSET;
        if i as usize >= iso.inputs.len() || iso.inputs[i as usize].disc_size == 0 { continue; }
        let Ok(m) = iso.read_data(i) else { continue };
        let m = &m[..m.len().min(0x40_0000)];
        r[0x01b0_0000..0x01f0_0000].fill(0);
        r[0x01b0_0000..0x01b0_0000 + m.len()].copy_from_slice(m);
        for d in starts(m) {
            let s = crate::module_particles::signature(&r, 0x01b0_0000 + 4 * d as u32);
            if let Some(k) = sought.iter().position(|&c| c == s) { found_value[k].insert(number_value); }
        }
    }
    let mut gaps_value = Vec::new();
    for (k, (name_value, _, list_value)) in expected_value.iter().enumerate() {
        let wanted: BTreeSet<u32> = list_value.iter().copied().collect();
        if found_value[k] != wanted { gaps_value.push(format!("{name_value} : {:?}", found_value[k])); }
    }
    for (k, name_value) in [(16, "wavy lines"), (17, "cut lines")] {
        println!("{name_value} : {} modules", found_value[k].len());
        if !found_value[k].contains(&9065) || found_value[k].len() != 129 { gaps_value.push(format!("{name_value} : {} modules", found_value[k].len())); }
    }
    assert!(gaps_value.is_empty(), "{gaps_value:#?}");
}
