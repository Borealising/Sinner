//! A snapshot must load the same sound state on cold launch and on Quick Load.
//! This test runs in its own process because snapshots also restore globals.
use ffx_sound::{DiscValue, Driver, Tables};
use ps2_rt::{iop::lle::IopLle, Ctx};
use std::fs;

struct NoDisc;
impl DiscValue for NoDisc {
    fn read_value(&mut self, _: u32, _: &mut [u8]) -> bool {
        false
    }
}

fn player() -> Box<Driver> {
    let tables = Tables {
        sinus: [0; 512],
        scale_notes: [0; 12],
        end_value: [0; 256],
        pan: [0; 256],
        random_value: [0; 256],
        mute: [0; 64],
        zones_reverb: [0; 10],
    };
    Box::new(Driver::with_tables(tables, Box::new(NoDisc)))
}

#[test]
fn quick_load_rewinds_the_native_player_and_pending_replies() {
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "sinner-sound-rewind-{}-{nonce}",
        std::process::id()
    ));
    fs::create_dir(&dir).unwrap();
    let early = dir.join("early");
    let playing = dir.join("playing");
    let mut ctx = Ctx::new();
    ctx.snapshot_save(early.to_str().unwrap()).unwrap();

    let mut lle = Box::new(IopLle::new());
    let mut sound = player();
    sound.force_counter(209);
    lle.native = Some(sound);
    lle.sound_loaded = true;
    ctx.iop_lle = Some(lle);
    ctx.sif_end_ready.push((7, [1; 16]));
    ctx.snapshot_save(playing.to_str().unwrap()).unwrap();

    let lle = ctx.iop_lle.as_mut().unwrap();
    lle.native.as_mut().unwrap().force_counter(216);
    lle.pcsx2_state = Some(vec![1]);
    ctx.sif_end_ready.push((8, [2; 16]));
    assert!(ctx
        .snapshot_load(dir.join("missing").to_str().unwrap())
        .is_err());
    let running = ctx.iop_lle.as_ref().unwrap().native.as_ref().unwrap();
    assert_eq!(running.counter(), 216);
    assert_eq!(ctx.sif_end_ready.len(), 2);

    ctx.snapshot_load(playing.to_str().unwrap()).unwrap();
    let lle = ctx.iop_lle.as_ref().unwrap();
    assert!(
        lle.native.is_none(),
        "a live player would block the saved state at first use"
    );
    assert!(lle.pcsx2_state.is_none());
    let mut restored = player();
    assert!(restored.restore(lle.native_state.as_deref().unwrap()));
    assert_eq!(restored.counter(), 209);
    assert_eq!(ctx.sif_end_ready, [(7, [1; 16])]);

    // A second save before the first audio tick must keep the queued player.
    ctx.snapshot_save(playing.to_str().unwrap()).unwrap();
    ctx.snapshot_load(playing.to_str().unwrap()).unwrap();
    let pending = ctx.iop_lle.as_ref().unwrap().native_state.as_deref();
    assert!(pending == Some(restored.save().as_slice()));

    // Snapshots made before IOP startup have no sound or RPC blocks.
    ctx.sif_end_deferred = Some((9, [3; 16]));
    ctx.snapshot_load(early.to_str().unwrap()).unwrap();
    assert!(ctx.iop_lle.is_none());
    assert!(ctx.sif_end_deferred.is_none());
    assert!(ctx.sif_end_ready.is_empty());
    fs::remove_file(early).unwrap();
    fs::remove_file(playing).unwrap();
    fs::remove_dir(dir).unwrap();
}
