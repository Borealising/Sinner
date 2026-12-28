//! VIF1 + VU1 moved to the GS thread (like PCSX2's MTVU): `FFX_MTVU`,
//! active by default when `FFX_MTGS` is (`FFX_MTVU=0` = historic behaviour,
//! VIF1/VU1 on the main thread).
//!
//! The main thread now only runs the game code (EE) and the DMA: instead
//! of calling `vif1_push_words`, it sends the VIF1 words of channel 1 into
//! the SAME queue as the GS packets (`Msg::Vif1`). The order VIF1/PATH1/PATH2/
//! PATH3 is therefore kept, and the GS thread runs in that order:
//! `Vif1::push`, VU1 (native `hle`, then emulator `exec`), the PATH1 send
//! (XGKICK) and PATH2 (DIRECT), then the GS itself.
//!
//! Rule (same as for `Ctx::gs`): between two `Ctx::gs_sync()` calls, the
//! main thread DOES NOT TOUCH `Ctx::vu` (vif1, vu1_state, vu1_interp,
//! vu1_entries). All reads (registers, statistics, state save) are preceded
//! by a `gs_sync()` that drains the queue.
//!
//! `SeenState` is held by a `Box` in `Ctx`: its address stays stable, so the
//! GS thread can use it through a raw pointer (see `mtgs.rs`).

use crate::vif::{Vif1, VifEvent};
use crate::GsSink;

/// VIF1/VU1 state, owned by a `Box` in `Ctx` (stable address).
#[derive(Clone)]
pub struct SeenState {
    pub vif1: Vif1,
    pub vu1_state: crate::vu1p::model::Vu1State,
    pub vu1_interp: crate::vu1p::model::Vu1InterpreterFields,
    pub vu1_entries: std::collections::HashMap<u32, u64>,
}

impl Default for SeenState {
    fn default() -> Self {
        SeenState {
            vif1: Vif1::new(),
            vu1_state: crate::vu1p::model::Vu1State::default(),
            vu1_interp: crate::vu1p::model::Vu1InterpreterFields {
                // Served unit: VU1 (otherwise XGKICK/EFU are treated as reserved).
                unit: crate::vu1p::model::Unit::Vu1,
                ..Default::default()
            },
            vu1_entries: std::collections::HashMap::new(),
        }
    }
}

/// VIF1 + VU1 executor: same code bodies on the main thread
/// (`FFX_MTVU=0`, `gs` = `GsSink::File` or `Direct`) and on the GS thread
/// (`gs` = `GsSink::Direct`, which then owns the GS).
pub struct Executor<'a> {
    pub vu: &'a mut SeenState,
    /// Destination of the GIF packets (PATH1/PATH2): the GS thread's queue, or the GS
    /// directly when we are already on the GS thread.
    pub gs: GsSink<'a>,
    /// VBlank counter, taken from the context for the logs.
    pub frames: u64,
}

impl<'a> Executor<'a> {
    /// Pushes words into the VIF1 decoder and handles MSCAL / MSCNT / DIRECT.
    pub fn push_words(&mut self, words: &[u32]) {
        // The VIF hands control back at each MSCAL/MSCALF/MSCNT: we run VU1
        // with TOP/ITOP frozen at that moment, then resume decoding.
        // `mattrace::PUSHED` is incremented ONCE per block, on the producer side
        // (`lib.rs::vif1_push` / `vif1_push_words`), before `seg_note`. Counting it
        // here too doubled it (MTVU: producer + consumer), which shifted
        // `ee_of` by the whole length of the block: the RAM address of the UNPACKs was wrong.
        // This counter is only used by the MATTRACE/UNPACK-TRACE probes.
        // The block base is stored on the producer side: it stays correct even
        // if several blocks were pushed before this one was decoded.
        let _base_block = crate::mattrace::base_next_block();
        let mut chunk: &[u32] = words;
        loop {
            let events = {
                let _p = crate::prof::span(crate::prof::VIF);
                self.vu.vif1.push(chunk)
            };
            chunk = &[];
            let mut relaunch = false;
            for ev in events {
                match ev {
                    VifEvent::Mscal { pc, flush } => {
                        self.vu1_start(pc, flush);
                        relaunch = true;
                    }
                    VifEvent::Mscnt => {
                        self.vu1_continue();
                        relaunch = true;
                    }
                    VifEvent::Direct(ws) => {
                        // The buffer is returned to VIF1: successive DIRECTs
                        // reuse the same allocation (FFX_FAST_VIF).
                        let mut q: Vec<u128> = Vec::with_capacity(ws.len() / 4);
                        for c in ws.chunks(4) {
                            let mut v = 0u128;
                            for (k, w) in c.iter().enumerate() {
                                v |= (*w as u128) << (32 * k);
                            }
                            q.push(v);
                        }
                        let _p = crate::prof::span(crate::prof::GS);
                        crate::gs::funnel_recv(2);
                        self.gs.feed(q, 2);
                        self.vu.vif1.recycle_direct(ws);
                    }
                }
            }
            if !relaunch || self.vu.vif1.queued() == 0 {
                break;
            }
        }
    }

    /// `FBRST.STC`: raises VIF1's stop and resumes decoding the words
    /// left in the queue (those that followed the command at bit i).
    pub fn stc(&mut self) {
        self.vu.vif1.stc();
        self.push_words(&[]);
    }

    /// Launch of VU1 (MSCAL). Counts the entry points; if FFX_VU1=1,
    /// runs the microcode (interpreter) and sends the
    /// XGKICK packets to the GS.
    fn vu1_start(&mut self, pc: u32, _flush: bool) {
        if crate::active_engine() { return; }
        let vu = &mut *self.vu;
        let count = {
            let n = vu.vu1_entries.entry(pc).or_insert(0);
            *n += 1;
            *n
        };
        let distinct = vu.vu1_entries.len();
        if pc >= 0x4000 && !crate::frontend::VU1_CORRUPT.swap(true, std::sync::atomic::Ordering::Relaxed) {
            eprintln!("VU1 CORRUPTION: MSCAL pc=0x{pc:x} outside micro-memory, vbl={}; automatic saves frozen (snap_auto_*.bin)", self.frames);
        }
        if count == 1 && distinct <= 40 {
            eprintln!("VU1-MSCAL pc=0x{pc:04x} (new entry point)");
        }
        // FFX_RENDER_MAP: render map, VU1 launch with HLE image.
        if crate::rendermap::active() {
            crate::rendermap::vu1_launch(
                self.frames,
                pc,
                "VU1",
                vu.vif1.top,
                vu.vif1.itop,
            );
        }
        // (vu1fou) MSCAL outside micro-memory: IMM*8 >= 0x4000 is not a
        // possible address (micro-memory = 16 KiB, the hardware masks IMM to
        // 11 bits). Such a command can only come from a misaligned VIF stream
        // (data read as a command): running VU1 on it starts an execution at
        // random in the microcode, which reaches no E bit (1 M cycles lost) and
        // leaves `pc` random, hence a cascade on the following MSCNTs. So this launch is ignored.
        // FFX_VU1_GARBAGE=0: old behaviour (A/B).
        if pc >= crate::vif::VU1_MICRO_SIZE as u32 && crate::vif::skip_out_of_range_mscal() {
            use std::sync::atomic::{AtomicU32, Ordering};
            static ONCE: AtomicU32 = AtomicU32::new(0);
            let n = ONCE.fetch_add(1, Ordering::Relaxed);
            if n < 4 {
                eprintln!("VU1-MSCAL pc=0x{pc:04x} outside micro-memory: ignored (misaligned VIF stream)");
            }
            return;
        }
        if !crate::vu1_exec_enabled() {
            return;
        }
        // FFX_VU1_DUMP=<dir>: at the first MSCAL, writes the VU1 micro-memory and
        // data memory (comparable to PCSX2's vu1MicroMem.bin).
        if count == 1 {
            if let Ok(dir) = std::env::var("FFX_VU1_DUMP") {
                let _ = std::fs::create_dir_all(&dir);
                let _ = std::fs::write(format!("{dir}/vu1_micro.bin"), &vu.vif1.micro);
                let _ = std::fs::write(format!("{dir}/vu1_mem.bin"), &vu.vif1.mem);
                let nz = vu.vif1.micro.iter().filter(|b| **b != 0).count();
                eprintln!("VU1-DUMP entry=0x{pc:04x} micro_bytes_non_zeros={nz} -> {dir}");
            }
            // FFX_VU1_MICRO=<file>: replaces the micro-memory with a reference image
            // (PCSX2 savestate). A/B: if the stall disappears, the MPG upload is at fault,
            // not the interpreter.
            if let Ok(path) = std::env::var("FFX_VU1_MICRO") {
                if let Ok(img) = std::fs::read(&path) {
                    let n = img.len().min(vu.vif1.micro.len());
                    vu.vif1.micro[..n].copy_from_slice(&img[..n]);
                    eprintln!("VU1-MICRO replaced by {path} ({n} bytes)");
                }
            }
        }
        let vu = &mut *self.vu;
        vu.vu1_state.top = vu.vif1.top;
        vu.vu1_state.itop = vu.vif1.itop;
        let gen = vu.vif1.code_generation;
        let top = vu.vif1.top;
        let itop = vu.vif1.itop;
        let start_cycle = vu.vu1_state.cycles;
        // FFX_RERENDER: during replay only, replaces the camera zones
        // with their interpolation before the microprogram reads them.
        if crate::rerender::replaying() {
            crate::rerender::patch_before_launch(&mut vu.vif1.mem);
        }
        // FFX_MATTRACE: first execution of the init (pc 0) after vbl 880: memory dump.
        let init_probe = pc == 0
            && crate::mattrace::active()
            && !crate::mattrace::INIT_DONE.swap(true, std::sync::atomic::Ordering::Relaxed);
        if init_probe {
            crate::mattrace::dump_mem("START", &vu.vif1.mem);
        }
        crate::mattrace::ENTRY_PC.store(pc, std::sync::atomic::Ordering::Relaxed);
        crate::mattrace::ENTRY_KIND.store(0, std::sync::atomic::Ordering::Relaxed);
        crate::vu1p::exec::frameprobe::enter(0, pc, top, itop, &vu.vu1_state, &vu.vif1.mem);
        let mut host = crate::Vu1GsHost::new(self.gs.reborrow(), gen);
        let _pv = crate::prof::span(crate::prof::VU1);
        crate::vu1p::exec::execute(
            &mut vu.vu1_state,
            &mut vu.vu1_interp,
            &vu.vif1.micro,
            &mut vu.vif1.mem,
            &mut host,
            pc,
            top,
            itop,
            crate::VU1_MAX_STEPS as u32,
        );
        drop(_pv);
        host.flush();
        crate::vu1p::exec::frameprobe::exit(&vu.vu1_state);
        if init_probe {
            crate::mattrace::dump_mem("FIN", &vu.vif1.mem);
            crate::mattrace::dump_vf("FIN", &vu.vu1_state.vf);
        }
        let cycles = vu.vu1_state.cycles.wrapping_sub(start_cycle);
        if *crate::vif::AOT_PROBE {
            eprintln!("AOT-RUN kind=MSCAL pc=0x{pc:04x} cycles={cycles} vbl={}", self.frames);
        }
        crate::prof::vu1_cycles(cycles);
        crate::vu1p::dl_stats::note("INTERP-MSCAL", pc, cycles as u32, 0, 0);
        if cycles >= crate::VU1_MAX_STEPS {
            eprintln!("VU1 pc=0x{pc:04x}: cycle limit of {} reached", crate::VU1_MAX_STEPS);
        }
    }

    /// MSCNT: resumes the microprogram at the address following the previous end
    /// (recorded in `vu1_state.next_pc`), then sends the XGKICKs to the GS.
    fn vu1_continue(&mut self) {
        // Native engine: never reached; this return lets the compiler remove all the VU1 code.
        if crate::active_engine() { return; }
        if !crate::vu1_exec_enabled() {
            return;
        }
        let vu = &mut *self.vu;
        let pc = vu.vu1_state.pc;
        vu.vu1_state.top = vu.vif1.top;
        vu.vu1_state.itop = vu.vif1.itop;
        let gen = vu.vif1.code_generation;
        let top = vu.vif1.top;
        let itop = vu.vif1.itop;
        let start_cycle = vu.vu1_state.cycles;
        if crate::rerender::replaying() {
            crate::rerender::patch_before_launch(&mut vu.vif1.mem);
        }
        crate::mattrace::ENTRY_PC.store(pc, std::sync::atomic::Ordering::Relaxed);
        crate::mattrace::ENTRY_KIND.store(1, std::sync::atomic::Ordering::Relaxed);
        crate::vu1p::exec::frameprobe::enter(1, pc, top, itop, &vu.vu1_state, &vu.vif1.mem);
        let mut host = crate::Vu1GsHost::new(self.gs.reborrow(), gen);
        let _pv = crate::prof::span(crate::prof::VU1);
        crate::vu1p::exec::resume(
            &mut vu.vu1_state,
            &mut vu.vu1_interp,
            &vu.vif1.micro,
            &mut vu.vif1.mem,
            &mut host,
            top,
            itop,
            crate::VU1_MAX_STEPS as u32,
        );
        drop(_pv);
        host.flush();
        crate::vu1p::exec::frameprobe::exit(&vu.vu1_state);
        let cycles = vu.vu1_state.cycles.wrapping_sub(start_cycle);
        if *crate::vif::AOT_PROBE {
            eprintln!("AOT-RUN kind=MSCNT pc=0x{pc:04x} cycles={cycles} vbl={}", self.frames);
        }
        crate::prof::vu1_cycles(cycles);
        crate::vu1p::dl_stats::note("INTERP-MSCNT", pc, cycles as u32, 0, 0);
        if cycles >= crate::VU1_MAX_STEPS {
            eprintln!("VU1-MSCNT pc=0x{pc:04x}: cycle limit of {} reached", crate::VU1_MAX_STEPS);
        }
    }
}

/// `FFX_MTVU_SYNC_IO=1`: also synchronise on the game's accesses to the
/// VIF1/VU1 registers (0x10003C00.., 0x10005000).
///
/// Disabled by default, for a measured reason: these registers are not
/// implemented in this runtime (STAT/ITOP/TOP/FBRST/FIFO return a constant
/// or are inert), so the sync has no observable effect on the game, while
/// it costs ~25% of the main thread's time (the game polls STAT about forty
/// times per frame, which drains the queue each time and prevents pipelined
/// execution). The sync points that depend on REAL state (VBlank statistics,
/// dumps, state saves, VIF_DEBUG) remain unconditional: see `Ctx::gs_sync`.
pub fn sync_io() -> bool {
    static A: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *A.get_or_init(|| std::env::var("FFX_MTVU_SYNC_IO").map(|v| v == "1").unwrap_or(false))
}

/// `FFX_MTVU_STATS=1`: report of the queues/synchronisations at each VBlank.
pub fn stats() -> bool {
    static A: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *A.get_or_init(|| std::env::var("FFX_MTVU_STATS").map(|v| v == "1").unwrap_or(false))
}

/// MTVU active: `FFX_MTVU=0` turns it off, otherwise it follows `FFX_MTGS`.
pub fn active_value() -> bool {
    static A: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *A.get_or_init(|| {
        crate::mtgs::active_value()
            && std::env::var("FFX_MTVU").map(|v| v != "0").unwrap_or(true)
    })
}
