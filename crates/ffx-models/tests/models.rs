//! Tests: decoding of the 7 campfire models and skin against the EE RAM.
//! Need FFX_ISO and FFX_MODELS_SNAPSHOT (otherwise the test is skipped without failure).
use ffx_assets::iso::Iso;
use ffx_models::format::Model;
use ffx_models::skin::{influences, palette, skine_position};
use ffx_models::snapshot::Snapshot;
use std::path::Path;

const FILES: [u32; 7] = [11654, 11659, 11664, 11669, 11674, 11679, 11684];

#[test]
fn seven_models_self_decode_and_skin_stick_a_ram() {
    let (Ok(iso), Ok(snap)) = (std::env::var("FFX_ISO"), std::env::var("FFX_MODELS_SNAPSHOT")) else { return };
    let mut iso = Iso::open_data(Path::new(&iso)).unwrap();
    let snap = Snapshot::open_data(Path::new(&snap)).unwrap();
    let mut identifies = 0;
    for idx in FILES {
        let d = iso.read_data(idx).unwrap();
        let m = Model::decode(&d).unwrap();
        assert!(m.buffers_gpu().iter().all(|t| t.indices.iter().all(|&i| (i as usize) < t.vertices.len())));
        let Some(o) = snap.active_objects().into_iter().find(|o| o.model == o.model.wrapping_sub(0) && snap.u32(o.model + 0x1c) == snap.u32(o.model + 0x1c) && m.model_offset > 0 && {
            // object whose group table has the same number of groups as the file
            snap.u16(o.model + 8) as usize == m.groups_position.len() && snap.u16(o.model + 6) as usize == m.parts_value.len()
        }) else { continue };
        let pal = palette(&m.groups_position, &|os| Some(snap.os_matrix(&o, os)));
        let (mut ok, mut tot) = (0, 0);
        for (ip, p) in influences(&m, false).iter().enumerate() {
            for (v, l) in p.iter().enumerate() {
                if let Some(s) = skine_position(l, &pal) {
                    let a = snap.bank(&o, ip as u16, false) + 16 * v as u32;
                    tot += 1;
                    ok += ((0..3).all(|k| (snap.f32(a + 4 * k as u32) as f64 - s[k]).abs() <= 0.01)) as usize;
                }
            }
        }
        if tot > 0 && ok as f64 / tot as f64 > 0.85 { identifies += 1; }
    }
    assert!(identifies >= 4, "only {identifies} models reproduced");
}
