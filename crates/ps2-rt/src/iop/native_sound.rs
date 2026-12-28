//! Native sound (crate `ffx-sound`) in place of the emulated IOP and SPU2: the game keeps the same calls (`lle.rs`).
//! Active by default, `FFX_NATIVE_SOUND=0` keeps the old one; a snapshot recorded with the native sound (block "SONN") also activates it.
use super::lle::IopLle;
use ffx_assets::disc_image::DiscValue;
use ffx_sound::Driver;
use std::io::{Read, Seek, SeekFrom};
use std::sync::{atomic::{AtomicU8, Ordering::Relaxed}, LazyLock};

/// Stereo samples of one VBlank (48 kHz, 50 Hz).
const PER_VBL: usize = 2 * 960;

pub fn wanted() -> bool {
    static ON: LazyLock<bool> = LazyLock::new(|| std::env::var("FFX_NATIVE_SOUND").map_or(true, |v| v != "0"));
    *ON
}

pub fn is_sound_server(sid: u32) -> bool {
    sid == 0x1000 || sid == 0x1001
}

struct Reader(Option<DiscValue>);

impl ffx_sound::DiscValue for Reader {
    fn read_value(&mut self, lsn: u32, dst: &mut [u8]) -> bool {
        if lsn >= ffx_assets::voices::SECTOR_VOICE { return ffx_assets::voices::read_sectors(lsn, dst); }
        let Some(d) = self.0.as_mut() else { return false };
        if d.seek(SeekFrom::Start(u64::from(lsn) * 2048)).is_err() {
            return false;
        }
        let mut lu = 0;
        while lu < dst.len() {
            match d.read(&mut dst[lu..]) {
                Ok(0) => break,
                Ok(n) => lu += n,
                Err(_) => return false,
            }
        }
        dst[lu..].fill(0);
        true
    }
}

/// `irx`: IOPSOUND.IRX read from the player's disc.
pub fn create_value(irx: &[u8]) -> Option<Box<Driver>> {
    let disc = std::env::var("FFX_ISO").ok().and_then(|p| DiscValue::open_data(p).ok());
    Driver::new(irx, Box::new(Reader(disc))).map(Box::new)
}

/// Driver taken over from the loaded state: native block if it exists, otherwise emulated IOP memory and SPU2 registers.
pub fn resume(lle: &mut IopLle, irx: &[u8]) -> bool {
    let Some(mut p) = create_value(irx) else { return false };
    let ok = match (lle.native_state.take(), lle.pcsx2_state.take()) {
        (Some(e), _) => p.restore(&e),
        (None, Some(m)) => m.split_at_checked(0x20_0000).is_some_and(|(iop, spu)| p.import_pcsx2(iop, spu)),
        (None, None) => {
            let mut w = crate::snapshot::W::new();
            lle.emu.spu2.snap_write(&mut w);
            p.import_memory(lle.emu.mem.ram()) && p.import_spu2(&w.b)
        }
    };
    eprintln!("NATIVE SOUND: resumed from the state: {}", if ok { "yes" } else { "FAILED, previous sound kept" });
    if ok {
        lle.native = Some(p);
    }
    ok
}

/// Player volumes in percent: master, music, sound effects, voices (options menu).
pub static VOLUMES: [AtomicU8; 4] = [const { AtomicU8::new(100) }; 4];

/// One sound VBlank; returns the writes to make in the game's RAM.
pub fn turn(p: &mut Driver) -> Vec<(usize, Vec<u8>)> {
    let mut pcm = [0i16; PER_VBL];
    // Signed volumes, as the chip: read unsigned, the weakly negative effects came out at full volume.
    p.spu.volumes = ffx_sound::spu::Volumes::Hardware;
    let [general, rest @ ..] = [0, 1, 2, 3].map(|i| i32::from(VOLUMES[i].load(Relaxed)) * 0x8000 / 100);
    p.rule_gains(rest);
    p.render(&mut pcm);
    if general != 0x8000 {
        pcm.iter_mut().for_each(|s| *s = ((i32::from(*s) * general) >> 15) as i16);
    }
    crate::sound::push_pcm(&pcm);
    writes(p)
}

pub fn writes(p: &mut Driver) -> Vec<(usize, Vec<u8>)> {
    p.writes_ee()
        .into_iter()
        .map(|(a, o)| ((a & 0x01FF_FFFF) as usize, o))
        .filter(|(a, o)| a + o.len() <= 0x0200_0000)
        .collect()
}
