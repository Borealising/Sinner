//! GS on a separate thread (like PCSX2's MTGS), ACTIVE by default (`FFX_MTGS=0` turns it off).
//!
//! Since `FFX_MTVU` (active by default when `FFX_MTGS` is), this same thread
//! also runs VIF1 and VU1: the main thread (EE + DMA) sends the words of
//! channel 1 into the SAME queue as the GIF packets (`Msg::Vif1`), so the
//! order VIF1/PATH1 vs PATH2/PATH3 is kept. The worker processes the
//! messages in order: `Vif1::push`, VU1 (native `hle`, then emulator),
//! PATH1 send (XGKICK) and PATH2 (DIRECT), then `Gs::feed`.
//!
//! The main thread no longer writes to `Ctx::vu` (vif1, vu1_state,
//! vu1_interp, counters): all its reads (statistics, state saves, probes)
//! are preceded by a `gs_sync()`, which waits until the queue is drained.
//!
//! Rule: between two `sync()` calls, the main thread DOES NOT TOUCH `Ctx::gs`
//! NOR `Ctx::vu`. The worker works through a pointer: `Ctx` must not be moved
//! in memory while the thread exists (created at the first send, when `Ctx`
//! is at its final place; `Ctx::vu` is a `Box`, so its address stays
//! stable even if `Ctx` moved).
//!
//! ## Frame pipeline (`FFX_MTGS_LAG`, active by default)
//!
//! The `gs_sync()` at the end of VBlank waited for ALL the GS work of the
//! current frame: the main thread stayed blocked whenever the GS thread was
//! late, and the two threads added up instead of overlapping.
//! Now VBlank only sets a **deferred barrier**: at the start of VBlank N we
//! wait for the barrier set at the end of VBlank N-1 (so all the work of
//! frame N-1), then we set a new barrier without waiting. The main thread
//! thus moves on to frame N+1 while the GS thread is still processing
//! frame N: one frame of latency, exactly the model of PCSX2's MTGS
//! (its packet queue also delays the GS by one frame).
//!
//! The GS state is never read by the main thread without having been drained:
//! `barrier_wait_for()` guarantees the queue is empty (so the worker is
//! idle) before every VBlank use (registers, displayed image, saves,
//! captures), and the output paths (`FFX_GS_VBL` capture, state save,
//! `%100` statistics) do a **catch-up** `sync()` that also drains the
//! current frame: the produced images are identical to the old behaviour.
//! `FFX_MTGS_LAG=0` restores the old behaviour (full drain at every VBlank).

use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering::Relaxed};
use std::sync::mpsc::{sync_channel, Receiver, SyncSender};
use std::sync::{Arc, Mutex, OnceLock};

/// Diagnostics (`FFX_MTVU_STATS=1`): number of `sync()` calls, including those
/// that actually had to wait, and number of messages sent.
pub static SYNCS: AtomicU64 = AtomicU64::new(0);
pub static SYNCS_WAIT: AtomicU64 = AtomicU64::new(0);
pub static MSGS: AtomicU64 = AtomicU64::new(0);
/// Time spent waiting in `sync()` (ns) and in the VBlank barriers (ns).
pub static SYNCS_NS: AtomicU64 = AtomicU64::new(0);
pub static BARRIERS: AtomicU64 = AtomicU64::new(0);
/// Sum of the messages still in flight when the barrier starts to wait
/// (structural measure of the GS thread's lag, independent of machine load:
/// it counts messages, not milliseconds).
pub static BAR_TAKEOFF_MSGS: AtomicU64 = AtomicU64::new(0);
pub static BARRIERS_WAIT: AtomicU64 = AtomicU64::new(0);
pub static BARRIERS_NS: AtomicU64 = AtomicU64::new(0);
/// Worker counters: time busy processing, time idle waiting for a
/// message (ns), and messages processed.
pub static GS_BUSY_NS: AtomicU64 = AtomicU64::new(0);
pub static GS_INACTIVE_NS: AtomicU64 = AtomicU64::new(0);
pub static GS_MSG: AtomicU64 = AtomicU64::new(0);

/// Instrumentation per call site (`FFX_MTGS_INSTR=1`, implied when
/// `FFX_MTVU_STATS=1`). No cost when it is off (a cached `bool`).
pub const NSITES: usize = 24;
static SITE_CALL: [AtomicU64; NSITES] = [const { AtomicU64::new(0) }; NSITES];
static SITE_WAIT: [AtomicU64; NSITES] = [const { AtomicU64::new(0) }; NSITES];
static SITE_NS: [AtomicU64; NSITES] = [const { AtomicU64::new(0) }; NSITES];
static SITE_REG: Mutex<Vec<(&'static str, u32)>> = Mutex::new(Vec::new());

/// Instrumentation active: `FFX_MTGS_INSTR=1` or `FFX_MTVU_STATS=1`.
pub fn instr() -> bool {
    static A: OnceLock<bool> = OnceLock::new();
    *A.get_or_init(|| {
        std::env::var("FFX_MTGS_INSTR").map(|v| v == "1").unwrap_or(false)
            || crate::mtvu::stats()
    })
}

/// Site index for a call location (0..NSITES).
fn site_slot(loc: &'static std::panic::Location<'static>) -> usize {
    let mut reg = match SITE_REG.lock() {
        Ok(g) => g,
        Err(e) => e.into_inner(),
    };
    for (i, (f, l)) in reg.iter().enumerate() {
        if *f == loc.file() && *l == loc.line() {
            return i;
        }
    }
    if reg.len() < NSITES {
        reg.push((loc.file(), loc.line()));
        return reg.len() - 1;
    }
    NSITES - 1
}

/// Records a `sync()` (or a barrier) for a given site.
fn note(site: usize, wait: bool, ns: u64) {
    SITE_CALL[site].fetch_add(1, Relaxed);
    if wait {
        SITE_WAIT[site].fetch_add(1, Relaxed);
    }
    if ns > 0 {
        SITE_NS[site].fetch_add(ns, Relaxed);
    }
}

enum Msg {
    /// GIF packet (quadwords + PATH 1/2/3).
    Feed(Vec<u128>, u8),
    /// 32-bit words of the VIF1 DMA + VBlank counter (logs).
    Vif1(Vec<u32>, u64),
    /// `FBRST.STC`: VIF1 resumes the words left in its queue.
    Vif1Stc(u64),
    Sync,
}

struct PtrGs(*mut crate::gs::Gs);
// Exclusive access guaranteed by the sync() protocol (see header).
unsafe impl Send for PtrGs {}

struct PtrVu(*mut crate::mtvu::SeenState);
unsafe impl Send for PtrVu {}

pub struct Mtgs {
    tx: SyncSender<Msg>,
    ack: Receiver<()>,
    /// Messages sent and not yet processed: lets `sync()` send nothing (no context
    /// switch) when the queue is already empty, which makes the `gs_sync()` calls
    /// on the hot paths almost free.
    wait_value: Arc<AtomicUsize>,
    /// VBlank barriers sent and not yet acknowledged (0 or 1).
    bar_pending: Arc<AtomicUsize>,
    /// `FFX_MTGS_LAG=0`: old behaviour (full drain at every VBlank).
    /// Otherwise: pipeline depth, **1** (one frame of latency). Going further
    /// is not offered: the VBlank reads the GS state from the main thread
    /// (statistics counters, displayed surface, captures), which requires an
    /// empty queue; a depth > 1 would need these reads to be deferred on the
    /// frontend side, and the measurement (§ 5) shows anyway that the worker is
    /// the limiting factor.
    lag: bool,
    /// Pipeline depth (number of barriers in flight tolerated).
    prof: usize,
}

impl Mtgs {
    pub fn start_value(gs: *mut crate::gs::Gs, vu: *mut crate::mtvu::SeenState) -> Mtgs {
        let (tx, rx) = sync_channel::<Msg>(4096);
        // Capacity 2: a deferred barrier may stay pending while a catch-up
        // `sync()` posts another one; the worker must never block on sending
        // an acknowledgement.
        let (ack_tx, ack) = sync_channel::<()>(depth_value().clamp(1, 64).max(2));
        let p = PtrGs(gs);
        let v = PtrVu(vu);
        let wait_value = Arc::new(AtomicUsize::new(0));
        let att_worker = Arc::clone(&wait_value);
        let instr_on = instr();
        std::thread::Builder::new()
            .name("ffx-gs".into())
            .spawn(move || {
                crate::prof::record_thread("gs");
                let p = p;
                let v = v;
                let wait_value = att_worker;
                loop {
                    let t_inactive = if instr_on { Some(std::time::Instant::now()) } else { None };
                    let m = match rx.recv() {
                        Ok(m) => m,
                        Err(_) => break,
                    };
                    if let Some(t) = t_inactive {
                        GS_INACTIVE_NS.fetch_add(t.elapsed().as_nanos() as u64, Relaxed);
                    }
                    let t_busy = if instr_on { Some(std::time::Instant::now()) } else { None };
                    GS_MSG.fetch_add(1, Relaxed);
                    match m {
                        Msg::Feed(q, path) => {
                            let gs = unsafe { &mut *p.0 };
                            gs.feed(&q, path);
                            gs.maybe_dump();
                            wait_value.fetch_sub(1, Relaxed);
                        }
                        Msg::Vif1(words, frames) => {
                            // The worker owns the GS: it feeds it directly
                            // (no detour through the queue, the order is already
                            // that of the messages).
                            let gs = unsafe { &mut *p.0 };
                            let vu = unsafe { &mut *v.0 };
                            crate::mtvu::Executor {
                                vu,
                                gs: crate::GsSink::Direct(gs),
                                frames,
                            }
                            .push_words(&words);
                            wait_value.fetch_sub(1, Relaxed);
                        }
                        Msg::Vif1Stc(frames) => {
                            let gs = unsafe { &mut *p.0 };
                            let vu = unsafe { &mut *v.0 };
                            crate::mtvu::Executor {
                                vu,
                                gs: crate::GsSink::Direct(gs),
                                frames,
                            }
                            .stc();
                            wait_value.fetch_sub(1, Relaxed);
                        }
                        Msg::Sync => {
                            // Waiting counter of the worker: the processing time
                            // of the Sync is not GS work.
                            if let Some(t) = t_busy {
                                GS_BUSY_NS
                                    .fetch_add(t.elapsed().as_nanos() as u64, Relaxed);
                            }
                            if ack_tx.send(()).is_err() {
                                break;
                            }
                            continue;
                        }
                    }
                    if let Some(t) = t_busy {
                        GS_BUSY_NS.fetch_add(t.elapsed().as_nanos() as u64, Relaxed);
                    }
                }
            })
            .expect("thread GS");
        eprintln!("MTGS: GS on a separate thread");
        Mtgs {
            tx,
            ack,
            wait_value,
            bar_pending: Arc::new(AtomicUsize::new(0)),
            lag: lag(),
            prof: depth_value().max(1),
        }
    }

    #[inline]
    pub fn feed(&self, q: Vec<u128>, path: u8) {
        // Counted BEFORE sending: the main thread always sees its own counter
        // go up, so a following `sync()` cannot miss it.
        self.wait_value.fetch_add(1, Relaxed);
        MSGS.fetch_add(1, Relaxed);
        let _ = self.tx.send(Msg::Feed(q, path));
    }

    /// VIF1 DMA words: executed (VIF1 + VU1 + PATH1/PATH2) by this thread.
    #[inline]
    pub fn feed_vif1(&self, words: Vec<u32>, frames: u64) {
        self.wait_value.fetch_add(1, Relaxed);
        MSGS.fetch_add(1, Relaxed);
        if self.tx.send(Msg::Vif1(words, frames)).is_err() {
            return;
        }
    }

    /// `FBRST.STC`: passed on to the thread that owns VIF1 (same queue, so
    /// after the words already sent and before those that follow).
    #[inline]
    pub fn vif1_stc(&self, frames: u64) {
        self.wait_value.fetch_add(1, Relaxed);
        MSGS.fetch_add(1, Relaxed);
        let _ = self.tx.send(Msg::Vif1Stc(frames));
    }

    /// Messages sent but not yet processed (diagnostic).
    pub fn in_wait(&self) -> usize {
        self.wait_value.load(Relaxed)
    }

    /// Actual wait for ONE deferred barrier: `Some(ns)` if it had to wait,
    /// `None` if the queue was already empty. No counting here (the public
    /// callers count only once).
    fn barrier_impl(&self) -> Option<u64> {
        if self.bar_pending.load(Relaxed) == 0 {
            return None;
        }
        // Number of messages still in flight when we start waiting:
        // this is the structural measure (independent of load)
        // of the GS thread's lag.
        let vol = self.wait_value.load(Relaxed) as u64;
        BAR_TAKEOFF_MSGS.fetch_add(vol, Relaxed);
        let t0 = std::time::Instant::now();
        let _ = self.ack.recv();
        let ns = t0.elapsed().as_nanos() as u64;
        self.bar_pending.fetch_sub(1, Relaxed);
        BARRIERS_WAIT.fetch_add(1, Relaxed);
        BARRIERS_NS.fetch_add(ns, Relaxed);
        Some(ns)
    }

    /// Start of VBlank: waits for the oldest barrier as long as there are
    /// `depth_value` barriers in flight (so, with `FFX_MTGS_LAG=1`, the end of the
    /// GS work of frame N-1). When this call returns the queue may still
    /// contain frame N if `depth_value >= 2`; in that case the main thread
    /// must NOT read `Ctx::gs` (see `sync`).
    #[track_caller]
    pub fn barrier_wait_for(&self) {
        BARRIERS.fetch_add(1, Relaxed);
        SYNCS.fetch_add(1, Relaxed);
        let prof = self.prof;
        let mut ns = 0u64;
        let mut waited = false;
        while self.bar_pending.load(Relaxed) >= prof {
            match self.barrier_impl() {
                Some(n) => {
                    ns += n;
                    waited = true;
                }
                None => break,
            }
        }
        if instr() {
            note(site_slot(std::panic::Location::caller()), waited, ns);
        }
    }

    /// End of VBlank: posts a barrier that will be waited for at the next VBlank
    /// (depth `FFX_MTGS_LAG`, 1 by default: one frame of latency).
    pub fn barrier_put(&self) {
        let prof = self.prof;
        // Queue full: settle the oldest one before posting another
        // (the worker must never block on sending an acknowledgement).
        while self.bar_pending.load(Relaxed) >= prof {
            if self.barrier_impl().is_none() {
                break;
            }
        }
        if self.tx.send(Msg::Sync).is_ok() {
            self.bar_pending.fetch_add(1, Relaxed);
        }
    }

    /// Waits until all the messages sent (packets and VIF1 batches) have been
    /// processed by the GS thread. **Catch-up**: also drains the current frame
    /// (zero latency), so use it before any read/write of the GS state by the
    /// main thread and before any observable output.
    #[track_caller]
    pub fn sync(&self) {
        let loc = std::panic::Location::caller();
        SYNCS.fetch_add(1, Relaxed);
        // Pending deferred barrier, if any: settling it is part of the
        // catch-up (its wait is counted separately).
        let mut ns = 0u64;
        if self.lag {
            while self.bar_pending.load(Relaxed) > 0 {
                match self.barrier_impl() {
                    Some(n) => ns += n,
                    None => break,
                }
            }
        }
        if self.wait_value.load(Relaxed) != 0 {
            SYNCS_WAIT.fetch_add(1, Relaxed);
            let t0 = std::time::Instant::now();
            if self.tx.send(Msg::Sync).is_ok() {
                let _ = self.ack.recv();
            }
            ns += t0.elapsed().as_nanos() as u64;
            SYNCS_NS.fetch_add(ns, Relaxed);
        }
        if instr() {
            note(site_slot(loc), ns > 0, ns);
        }
    }
}

/// `FFX_MTGS_LAG`: number of VBlank barriers tolerated in flight.
/// - absent or `0`: full drain at every VBlank (default, see [`DEPTH_DEFAULT`]);
/// - `1`: one frame of latency (blackens the Vulkan 3D rendering, QA v11);
/// - `N > 1`: measurement EXPERIMENT, the main thread no longer waits at
///   VBlank (then `FFX_PLAY_IMG=0` is required: VBlank must not read the GS
///   outside the catch-up points, otherwise it is a data race).
/// Default value of `FFX_MTGS_LAG`. It was already overwritten by mistake (copy of batch F):
/// the test `depth_default_zero` locks it. natperf1 only allows it in
/// the no-image case (null + native + FFX_NATIVE_PERF=1), since Vulkan 3D goes black
/// with a latency frame (see line 391).
pub const DEPTH_DEFAULT: usize = 0;

pub fn depth_value() -> usize {
    static A: OnceLock<usize> = OnceLock::new();
    *A.get_or_init(|| {
        if let Some(setting) = std::env::var("FFX_MTGS_LAG")
            .ok()
            .and_then(|v| v.trim().parse::<usize>().ok())
        {
            return setting;
        }
        // natperf1: in pure CPU measurement (null backend + native 3D rendering), no
        // image is read from the GS at VBlank: one frame of latency is enough to
        // overlap the GS thread and the EE thread (measured 33.9 -> 43.0 vbl/s,
        // back to back on int_AS, 20 s). FFX_NATIVE_PERF=1 is set ONLY by
        // the measurement script: the default path stays at 0.
        let native_perf = std::env::var("FFX_NATIVE_PERF").map(|v| v == "1").unwrap_or(false);
        let native = std::env::var("FFX_NATIVE").map(|v| v == "1").unwrap_or(false);
        let null = std::env::var("FFX_PLAY_RENDER").map(|v| v == "null").unwrap_or(false);
        depth_from(native_perf && native && null)
    })
}

/// Role: MTGS pipeline depth (pure, testable without environment).
/// Inputs: `allow_latency` = true only in null+native measurement mode.
/// Outputs: 1 if latency is allowed (thread overlap), otherwise
/// `DEPTH_DEFAULT` (0, full drain: mandatory for Vulkan rendering).
/// Origin: `depth_value()` (mtgs.rs:399), natperf1 measurement `lagcmp.sh`.
pub fn depth_from(allow_latency: bool) -> usize {
    if allow_latency { 1 } else { DEPTH_DEFAULT }
}

/// Pipeline active (at least one deferred barrier).
pub fn lag() -> bool {
    depth_value() >= 1
}

/// Location in `Ctx`: a clone of `Ctx` (verification bench) starts without a thread.
#[derive(Default)]
pub struct Slot(pub Option<Mtgs>);

impl Clone for Slot {
    fn clone(&self) -> Self {
        Slot(None)
    }
}

/// GS thread active unless FFX_MTGS=0.
pub fn active_value() -> bool {
    static A: OnceLock<bool> = OnceLock::new();
    *A.get_or_init(|| std::env::var("FFX_MTGS").map(|v| v != "0").unwrap_or(true) && !crate::gs::funnel_env())
}

/// Flag so the same report is not printed twice.
static ALREADY: AtomicBool = AtomicBool::new(false);

/// Report of the queues and waits (`FFX_MTVU_STATS=1`), to call at each VBlank.
/// Shows: syncs, waits, barriers, wait time, worker occupation,
/// then the detail **per call site** (file:line).
pub fn report_value(vbl: u64, in_wait: usize) {
    let ms = |v: u64| v as f64 / 1e6;
    eprintln!(
        "MTVU-ST vbl={vbl} syncs={} syncs_with_wait={} wait_sync_ms={:.2} \
         barriers={} barriers_with_wait={} wait_barrier_ms={:.2} \
         messages={} processed={} queue={} gs_busy_ms={:.2} gs_inactive_ms={:.2} lag={} in_vol_a_barrier={}",
        SYNCS.load(Relaxed),
        SYNCS_WAIT.load(Relaxed),
        ms(SYNCS_NS.load(Relaxed)),
        BARRIERS.load(Relaxed),
        BARRIERS_WAIT.load(Relaxed),
        ms(BARRIERS_NS.load(Relaxed)),
        MSGS.load(Relaxed),
        GS_MSG.load(Relaxed),
        in_wait,
        ms(GS_BUSY_NS.load(Relaxed)),
        ms(GS_INACTIVE_NS.load(Relaxed)),
        lag(),
        BAR_TAKEOFF_MSGS.load(Relaxed),
    );
    if !instr() {
        return;
    }
    let reg = match SITE_REG.lock() {
        Ok(g) => g.clone(),
        Err(e) => e.into_inner().clone(),
    };
    for (i, (f, l)) in reg.iter().enumerate() {
        let n = SITE_CALL[i].load(Relaxed);
        if n == 0 {
            continue;
        }
        let short = f.rsplit('/').next().unwrap_or(f);
        eprintln!(
            "MTVU-SITE vbl={vbl} {short}:{l} calls={n} waits={} wait_ms={:.2}",
            SITE_WAIT[i].load(Relaxed),
            ms(SITE_NS[i].load(Relaxed)),
        );
    }
}

/// Final summary (only once), useful when the program stops.
pub fn final_summary() {
    if !instr() || ALREADY.swap(true, Relaxed) {
        return;
    }
    report_value(0, 0);
}

#[cfg(test)]
mod tests_default {
    /// Safety guard: FFX_MTGS_LAG unset must give 0 (otherwise Vulkan 3D black screen).
    #[test]
    fn depth_default_zero() {
        assert_eq!(super::DEPTH_DEFAULT, 0);
        assert_eq!(super::depth_from(false), 0);
    }

    /// Latency is only allowed by the null+native measurement script.
    #[test]
    fn depth_latency_on_switch() {
        assert_eq!(super::depth_from(true), 1);
        assert_eq!(super::depth_from(false), 0);
    }
}
