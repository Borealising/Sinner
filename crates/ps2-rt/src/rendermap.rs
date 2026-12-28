//! RENDER MAP of FFX: diagnostic probe (variable `FFX_RENDER_MAP=<file>`).
//!
//! Role: log, without changing the game's behaviour, the starts of VIF1 DMA
//! chains (channel 1), the GIF transfers (channel 2) and the VU1 launches
//! (MSCAL), with the EE context that triggered them (pc, `ra`, `ra`
//! saved on the stack). The lines are aggregated offline by caller.
//!
//! Inputs: `&Ctx` (EE registers + RAM) at the injection points, values of the
//! DMA registers (CHCR/MADR/TADR/QWC), address/software of VU1 at launch.
//! Outputs: one line per event in the `FFX_RENDER_MAP` file.
//! Origin: R5900 DMAC: VIF1 CHCR 0x1000_9000, MADR 0x1000_9010,
//! QWC 0x1000_9020, TADR 0x1000_9030; GIF CHCR 0x1000_c000.
//! Injection points: `lib.rs::vif1_dma`, `dmac.rs::dma2_start`,
//! `mtvu.rs::Executor::vu1_start`, `vu1p/hle.rs::image_name`.
//!
//! Without the environment variable, `active()` is false and no extra computation
//! (stack reading, formatting) takes place on the default path.

use std::fs::{File, OpenOptions};
use std::io::{BufWriter, Write};
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock};

/// Log opened on demand (_none_ if `FFX_RENDER_MAP` is absent).
static LOG: OnceLock<Option<Mutex<BufWriter<File>>>> = OnceLock::new();

/// Global event number, to rebuild the order of the threads.
static SEQ: AtomicU64 = AtomicU64::new(0);

/// Address range of the EE code in RAM: a stack word inside it is a saved `ra`.
const CODE_LO: u32 = 0x0010_0000;
const CODE_HI: u32 = 0x0040_0000;

/// Number of words of the stack window examined from `$sp`.
const STACK_WORDS: u32 = 8;

/// Upper limit of a plausible EE RAM address (beyond: IO/scratchpad).
const RAM_TOP: u32 = 0x0200_0000;

/// Gets the log, opening it on the first call only.
fn log() -> Option<&'static Mutex<BufWriter<File>>> {
    LOG.get_or_init(|| {
        std::env::var_os("FFX_RENDER_MAP")?;
        let path = std::env::var("FFX_RENDER_MAP").ok()?;
        let file = OpenOptions::new().create(true).append(true).open(path).ok()?;
        Some(Mutex::new(BufWriter::new(file)))
    })
    .as_ref()
}

/// True if the probe is armed (called at the injection points).
pub fn active() -> bool {
    log().is_some()
}

/// Writes a log line (mutex: EE and VU1 can write in parallel).
fn line(s: String) {
    if let Some(m) = log() {
        if let Ok(mut f) = m.lock() {
            let _ = writeln!(f, "{s}");
            let _ = f.flush();
        }
    }
}

/// `pc`, `ra` and plausible stack words (code addresses) of the current EE thread.
///
/// `$ra` (register 31) is the direct caller of the DMA setup routine;
/// the words `[sp .. sp+0x1c]` contain the `ra` saved by the prologues of
/// the successive callers (complete call chain).
fn caller(ctx: &crate::Ctx) -> String {
    let pc = ctx.pc;
    let ra = ctx.u32(31);
    let sp = ctx.u32(29);
    let mut saved: Vec<String> = Vec::new();
    if (0x1000..RAM_TOP).contains(&sp) {
        for i in 0..STACK_WORDS {
            let w = ctx.rd(sp.wrapping_add(i * 4)) as u32;
            if (CODE_LO..CODE_HI).contains(&w) {
                saved.push(format!("0x{w:08x}"));
            }
        }
    }
    format!(
        "pc=0x{pc:08x} ra=0x{ra:08x} sp=0x{sp:08x} stack=[{}]",
        saved.join(",")
    )
}

/// Start of a VIF1 DMA chain (channel 1). `tadr`/`madr` are already converted to
/// memory addresses by `Ctx::dma_addr`.
pub fn vif1_start(ctx: &crate::Ctx, chcr: u32, tadr: u32, madr: u32, qwc: u32) {
    if !active() {
        return;
    }
    let seq = SEQ.fetch_add(1, Relaxed);
    let tag = if tadr < RAM_TOP { ctx.rd(tadr & !0xf) } else { 0 };
    let tag_qwc = tag & 0xffff;
    let tag_id = (tag >> 28) & 7;
    line(format!(
        "VIF1 seq={seq} vbl={} {} chcr=0x{chcr:08x} tadr=0x{tadr:08x} madr=0x{madr:08x} qwc={qwc} tag.qwc={tag_qwc} tag.id={tag_id}",
        ctx.vblank_frames,
        caller(ctx)
    ));
}

/// Start of a GIF transfer by channel 2 of the DMAC.
pub fn gif2_start(ctx: &crate::Ctx, chcr: u32, tadr: u32, madr: u32, qwc: u32) {
    if !active() {
        return;
    }
    let seq = SEQ.fetch_add(1, Relaxed);
    line(format!(
        "GIF2 seq={seq} vbl={} {} chcr=0x{chcr:08x} tadr=0x{tadr:08x} madr=0x{madr:08x} qwc={qwc}",
        ctx.vblank_frames,
        caller(ctx)
    ));
}

/// VU1 launch (MSCAL). `image` is the name of the recognised HLE image
/// (`k2a0`, `img2` or `?`), `pc` the microcode address, `top`/`itop` the vertices
/// of the data memory. The TADR/MADR of `mattrace` allow linking this launch to the
/// VIF1 chain that preceded it.
pub fn vu1_launch(vbl: u64, pc: u32, image: &str, top: u32, itop: u32) {
    if !active() {
        return;
    }
    let seq = SEQ.load(Relaxed);
    let tadr = crate::mattrace::DMA_TADR.load(Relaxed);
    let madr = crate::mattrace::DMA_MADR.load(Relaxed);
    line(format!(
        "VU1 seq={seq} vbl={vbl} mscal=0x{pc:04x} img={image} top=0x{top:04x} itop=0x{itop:04x} tadr=0x{tadr:08x} madr=0x{madr:08x}"
    ));
}
