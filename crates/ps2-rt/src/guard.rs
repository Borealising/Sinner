//! Watchdog of the VBlank (switch `FFX_GUARD=<seconds>`).
//!
//! Role: detect a freeze of the EE when the VBlank counter stops advancing,
//! and print ONCE (then every 30 s) the hardware and software state
//! needed to identify the waiting loop responsible.
//!
//! Origin: original module for this runtime, inspired by the probes
//! `FFX_HIST_DUMP_VBL` / `FFX_DMAC2_LOG` (lib.rs, dmac.rs). No line of this
//! module is active without `FFX_GUARD`: the default path stays unchanged.
//!
//! Architecture (two producers, one report):
//! * the game thread feeds cheap atomics at each `tick` block
//!   (pc/ra/sp), each `rw` memory read (1/16 sample) and each
//!   VBlank (counter);
//! * the watchdog thread only monitors the VBlank counter;
//!   when the delay expires it prints what it can read without a lock and sets
//!   a detailed-report request flag;
//! * the game thread satisfies this request in `tick`: only it can read
//!   the DMAC/VIF/GIF/IPU/INTC registers and the HLE semaphores, and only it
//!   can write a `snapshot.rs` save (the `Ctx` is not `Send`).
//!
//! Line formats: `GARDE ...` (watchdog thread) and
//! `GARDE-DETAIL ...` (game thread). `test_integration.sh` extracts both.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use crate::Ctx;

/// Number of block pcs kept (mission: the last 64 pcs of `tick`).
const N_PC: usize = 64;
/// Size of the circular buffer of read samples. 131072 samples
/// at 1 read in 16 cover about 2 million reads, i.e. ≈ 1 s of game.
const N_READS: usize = 131_072;
/// One read sample in 16 (binary counter, no division).
const DIVISOR_SAMPLE: u64 = 16;
/// Repetition period of the report after the first.
const PERIOD_CALLBACK: Duration = Duration::from_secs(30);
/// Polling step of the VBlank counter by the watchdog thread.
const POLLING_STEP: Duration = Duration::from_millis(250);
/// Sentinel value of an empty slot of the read buffer.
const READ_EMPTY: u32 = u32::MAX;

// ---------------------------------------------------------------- hardware constants

/// Bases of the DMAC channels, as the runtime addresses them (`dmac.rs:33-44`).
const DMAC_BASE: [u32; 6] = [
    0x1000_9000, // channel 1: VIF1
    0x1000_a000, // channel 2: GIF
    0x1000_b000, // channel 3: PVU
    0x1000_b400, // channel 4: PU
    0x1000_d000, // channel 8: fromSPR (MFIFO ring)
    0x1000_d400, // channel 9: toSPR
];
/// runtime mapping (`dmac.rs:281-288`, `370-379`): CHCR at +0, MADR at +0x10,
/// QWC at +0x20, TADR at +0x30. The names are those of the ps2-web-recomp port.
const DMAC_CHCR: u32 = 0x00;
const DMAC_MADR: u32 = 0x10;
const DMAC_QWC: u32 = 0x20;
const DMAC_TADR: u32 = 0x30;
/// Global DMAC registers (`dmac.rs:294-311`).
const D_CTRL: u32 = 0x1000_e000;
const D_STAT: u32 = 0x1000_e010;
/// Other hardware registers read by the game's waiting loops.
const VIF1_STAT: u32 = 0x1000_3c00;
const GIF_STAT: u32 = 0x1000_5000;
const IPU_CTRL: u32 = 0x1000_2000;
const INTC_STAT: u32 = 0x1000_f000;
const INTC_MASK: u32 = 0x1000_f010;

// ---------------------------------------------------------------- atomic state

/// True as soon as `FFX_GUARD` is valid. Tested in the hot paths: a
/// single relaxed atomic load, no `LazyLock`, no lock.
static ACTIVE: AtomicBool = AtomicBool::new(false);
/// Last VBlank counter published by `fire_vblank`.
static VBLANK: AtomicU64 = AtomicU64::new(0);
/// EE registers at the last executed block.
static PC: AtomicU32 = AtomicU32::new(0);
static RA: AtomicU32 = AtomicU32::new(0);
static SP: AtomicU32 = AtomicU32::new(0);
/// Circular buffer of the last 64 block pcs. `POS_PC` designates the next
/// write; the read goes through from there to obtain the chronological order.
static PC_RING: [AtomicU32; N_PC] = [const { AtomicU32::new(0) }; N_PC];
static POS_PC: AtomicUsize = AtomicUsize::new(0);
/// Circular buffer of samples (address, value read).
static READ_ADDR: [AtomicU32; N_READS] = [const { AtomicU32::new(READ_EMPTY) }; N_READS];
static READ_VAL: [AtomicU32; N_READS] = [const { AtomicU32::new(0) }; N_READS];
static POS_READ: AtomicUsize = AtomicUsize::new(0);
static SEQ_READ: AtomicU64 = AtomicU64::new(0);
/// Requests from the watchdog thread to the game thread.
static REQUEST_DETAIL: AtomicBool = AtomicBool::new(false);
static REQUEST_SNAPSHOT: AtomicBool = AtomicBool::new(false);
/// Protection against two thread starts (several `Ctx::new`).
static START: OnceLock<()> = OnceLock::new();
/// Instant of the last printed report, for the 30 s periodicity.
static LAST_REPORT: Mutex<Option<Instant>> = Mutex::new(None);
/// Hardware state published at each VBlank by the game thread. The watchdog
/// can thus print everything even if the game is blocked in `gs_sync()`
/// (futex) and can no longer satisfy a detailed-report request.
static PUBLISH_STATE: Mutex<PublishState> = Mutex::new(PublishState::empty_value());

/// Plain copy of the HLE registers and counters, published without side effect.
#[derive(Clone, Copy)]
struct PublishState {
    vbl: u64,
    /// CHCR/MADR/QWC/TADR quadruplets of the six monitored channels.
    channels: [[u32; 4]; 6],
    /// D_STAT, D_CTRL, INTC_STAT, INTC_MASK, VIF1_STAT, GIF_STAT, IPU_CTRL.
    registers: [u32; 7],
    semas: usize,
    waits: usize,
    threads: usize,
    pending: usize,
    mode: u8,
    kt_on: bool,
    kt_cur: i32,
    kt_tcbs: usize,
    kt_switches: u64,
    kt_idle: u64,
}

impl PublishState {
    /// Constant constructor for static initialization.
    const fn empty_value() -> Self {
        PublishState {
            vbl: 0,
            channels: [[0; 4]; 6],
            registers: [0; 7],
            semas: 0,
            waits: 0,
            threads: 0,
            pending: 0,
            mode: 0,
            kt_on: false,
            kt_cur: 0,
            kt_tcbs: 0,
            kt_switches: 0,
            kt_idle: 0,
        }
    }
}

// ---------------------------------------------------------------- configuration

/// Reads `FFX_GUARD=<seconds>` only once. Accepted values: 1..=3600;
/// any other value disables the probe (no thread, no active hook).
/// Output: `Some(Duration)` if the probe is requested, `None` otherwise.
fn configure() -> Option<Duration> {
    let text_value = std::env::var("FFX_GUARD").ok()?;
    let seconds: u64 = text_value.trim().parse().ok()?;
    if (1..=3600).contains(&seconds) {
        Some(Duration::from_secs(seconds))
    } else {
        eprintln!("GUARD FFX_GUARD={seconds} outside [1;3600]: probe disabled");
        None
    }
}

/// Starts the watchdog as early as possible (called by `Ctx::new`).
/// Without `FFX_GUARD`, does nothing beyond a `OnceLock` initialization.
pub fn init() {
    START.get_or_init(|| {
        let Some(delay_value) = configure() else { return };
        ACTIVE.store(true, Relaxed);
        eprintln!(
            "GUARD active: delay={}s, report every 30s, pc={} reads={}",
            delay_value.as_secs(),
            N_PC,
            N_READS
        );
        if let Err(e) = std::thread::Builder::new()
            .name("ffx-guard".to_string())
            .spawn(move || watch(delay_value))
        {
            eprintln!("GUARD cannot start the thread: {e}");
        }
    });
}

/// True if the probe is active; used by the hooks of the hot paths.
#[inline(always)]
pub fn active_value() -> bool {
    ACTIVE.load(Relaxed)
}

// ---------------------------------------------------------------- hooks of the game thread

/// Records the current block and its control registers.
/// Inputs: `pc` block pc, `ra` return register (r31), `sp` stack pointer
/// (r29). Output: none. Origin: hooked in `Ctx::tick` (lib.rs).
#[inline]
pub fn note_block(pc: u32, ra: u32, sp: u32) {
    if !active_value() {
        return;
    }
    PC.store(pc, Relaxed);
    RA.store(ra, Relaxed);
    SP.store(sp, Relaxed);
    let i = POS_PC.fetch_add(1, Relaxed) % N_PC;
    PC_RING[i].store(pc, Relaxed);
}

/// Records a sampled memory read (1 in 16).
/// Inputs: `address_value` address read, `value` value returned. Output: none.
/// Origin: hooked in `Ctx::rw` (lib.rs), after the value is computed.
#[inline]
pub fn note_read(address_value: u32, value: u32) {
    if !active_value() {
        return;
    }
    if SEQ_READ.fetch_add(1, Relaxed) & (DIVISOR_SAMPLE - 1) != 0 {
        return;
    }
    let i = POS_READ.fetch_add(1, Relaxed) % N_READS;
    READ_ADDR[i].store(address_value, Relaxed);
    READ_VAL[i].store(value, Relaxed);
}

/// Publishes the VBlank counter. Origin: `Ctx::fire_vblank` (lib.rs).
#[inline]
pub fn note_vblank(vbl: u64) {
    if active_value() {
        VBLANK.store(vbl, Relaxed);
    }
}

/// Publishes the hardware and HLE state at each VBlank, for the watchdog
/// report. Inputs: `ctx` complete state (direct access to the `io` map, without
/// call to `rw`: no side effect, no `gs_sync`). Output: none.
/// Origin: hooked in `Ctx::fire_vblank` (lib.rs), right after the counter.
pub fn publish_vblank(ctx: &Ctx) {
    if !active_value() {
        return;
    }
    let reg = |a: u32| ctx.io.get(&a).copied().unwrap_or(0);
    let state_value = PublishState {
        vbl: ctx.vblank_frames,
        channels: [
            [
                reg(DMAC_BASE[0] + DMAC_CHCR),
                reg(DMAC_BASE[0] + DMAC_MADR),
                reg(DMAC_BASE[0] + DMAC_QWC),
                reg(DMAC_BASE[0] + DMAC_TADR),
            ],
            [
                reg(DMAC_BASE[1] + DMAC_CHCR),
                reg(DMAC_BASE[1] + DMAC_MADR),
                reg(DMAC_BASE[1] + DMAC_QWC),
                reg(DMAC_BASE[1] + DMAC_TADR),
            ],
            [
                reg(DMAC_BASE[2] + DMAC_CHCR),
                reg(DMAC_BASE[2] + DMAC_MADR),
                reg(DMAC_BASE[2] + DMAC_QWC),
                reg(DMAC_BASE[2] + DMAC_TADR),
            ],
            [
                reg(DMAC_BASE[3] + DMAC_CHCR),
                reg(DMAC_BASE[3] + DMAC_MADR),
                reg(DMAC_BASE[3] + DMAC_QWC),
                reg(DMAC_BASE[3] + DMAC_TADR),
            ],
            [
                reg(DMAC_BASE[4] + DMAC_CHCR),
                reg(DMAC_BASE[4] + DMAC_MADR),
                reg(DMAC_BASE[4] + DMAC_QWC),
                reg(DMAC_BASE[4] + DMAC_TADR),
            ],
            [
                reg(DMAC_BASE[5] + DMAC_CHCR),
                reg(DMAC_BASE[5] + DMAC_MADR),
                reg(DMAC_BASE[5] + DMAC_QWC),
                reg(DMAC_BASE[5] + DMAC_TADR),
            ],
        ],
        registers: [
            reg(D_STAT),
            reg(D_CTRL),
            reg(INTC_STAT),
            reg(INTC_MASK),
            if crate::dmac::active_value() { ctx.vif1_stat() } else { reg(VIF1_STAT) },
            reg(GIF_STAT),
            reg(IPU_CTRL),
        ],
        semas: ctx.semas.len(),
        waits: ctx.sema_waiters.len(),
        threads: ctx.threads.len(),
        pending: ctx.pending_threads.len(),
        mode: ctx.sched_mode,
        kt_on: ctx.kt.on,
        kt_cur: ctx.kt.cur,
        kt_tcbs: ctx.kt.tcbs.len(),
        kt_switches: ctx.kt.switches,
        kt_idle: ctx.kt.idle_frames,
    };
    if let Ok(mut g) = PUBLISH_STATE.lock() {
        *g = state_value;
    }
}

/// Satisfies the watchdog's requests. Called once per block from
/// `Ctx::tick`, only when the probe is active.
/// Inputs: `ctx` complete state of the EE (free access: we are on its
/// thread). Output: none; prints `GARDE-DETAIL` and writes a snapshot.
pub fn tick_hook(ctx: &Ctx) {
    if !active_value() {
        return;
    }
    // Loads before atomic swap: the flag is almost always false, a `swap` (RMW) at each
    // block would cost more than a `load`.
    if REQUEST_DETAIL.load(Relaxed) {
        REQUEST_DETAIL.store(false, Relaxed);
        report_detail(ctx);
    }
    if REQUEST_SNAPSHOT.load(Relaxed) {
        REQUEST_SNAPSHOT.store(false, Relaxed);
        write_snapshot(ctx);
    }
}

// ---------------------------------------------------------------- watchdog thread

/// Loop of the watchdog thread. Monitors the VBlank counter every
/// 250 ms. If the counter stays frozen for `delay_value`, prints the
/// atomic report and requests the detailed report from the game thread.
fn watch(delay_value: Duration) {
    let mut last_vbl = VBLANK.load(Relaxed);
    let mut deadline = Instant::now() + delay_value;
    loop {
        std::thread::sleep(POLLING_STEP);
        let vbl = VBLANK.load(Relaxed);
        // vbl == 0: the snapshot loading is still in progress; this is
        // not a freeze of the game, we must not print a wrong report.
        if vbl == 0 {
            deadline = Instant::now() + delay_value;
            continue;
        }
        if vbl != last_vbl {
            last_vbl = vbl;
            deadline = Instant::now() + delay_value;
            continue;
        }
        let now_value = Instant::now();
        if now_value < deadline {
            continue;
        }
        deadline = now_value + PERIOD_CALLBACK;
        // Two close calls (startup, 'every 30 s') must not
        // produce two concurrent snapshots.
        if LAST_REPORT
            .lock()
            .map(|mut g| {
                if g.map_or(false, |t| now_value.duration_since(t) < PERIOD_CALLBACK / 2) {
                    return false;
                }
                *g = Some(now_value);
                true
            })
            .unwrap_or(true)
        {
            report_atomic("FROZEN");
            REQUEST_DETAIL.store(true, Relaxed);
            REQUEST_SNAPSHOT.store(true, Relaxed);
        }
    }
}

/// Report printed by the watchdog thread, without lock nor access to the `Ctx`.
/// Inputs: `label_value` (`GEL` at the first call, `GEL+30s` afterwards).
fn report_atomic(label_value: &str) {
    let vbl = VBLANK.load(Relaxed);
    let pc = PC.load(Relaxed);
    let ra = RA.load(Relaxed);
    let sp = SP.load(Relaxed);
    eprintln!("GUARD {label_value} vbl={vbl} pc=0x{pc:08x} ra=0x{ra:08x} sp=0x{sp:08x}");
    // The last 64 block pcs, from oldest to newest: a circular buffer
    // written by `note_block`.
    let pos = POS_PC.load(Relaxed);
    let pcs: Vec<String> = (0..N_PC)
        .map(|k| format!("0x{:08x}", PC_RING[(pos + k) % N_PC].load(Relaxed)))
        .collect();
    eprintln!("GUARD PC-BLOCK-64 {}", pcs.join(" "));
    // State published at the last VBlank: available even if the game thread
    // is blocked in a wait (futex) and cannot answer `tick_hook`.
    if let Ok(e) = PUBLISH_STATE.lock() {
        for (name_value, base) in [
            ("ch1", 0usize),
            ("ch2", 1),
            ("ch3", 2),
            ("ch4", 3),
            ("ch8", 4),
            ("ch9", 5),
        ] {
            let r = e.channels[base];
            eprintln!(
                "GUARD-PUB-DMA vbl={} {name_value} CHCR=0x{:08x} MADR=0x{:08x} QWC=0x{:08x} TADR=0x{:08x}",
                e.vbl, r[0], r[1], r[2], r[3]
            );
        }
        eprintln!(
            "GUARD-PUB-REG vbl={} D_STAT=0x{:08x} D_CTRL=0x{:08x} INTC_STAT=0x{:08x} INTC_MASK=0x{:08x} VIF1_STAT=0x{:08x} GIF_STAT=0x{:08x} IPU_CTRL=0x{:08x}",
            e.vbl, e.registers[0], e.registers[1], e.registers[2], e.registers[3],
            e.registers[4], e.registers[5], e.registers[6]
        );
        eprintln!(
            "GUARD-PUB-HLE vbl={} semas={} waits={} threads={} pending={} mode={} kt_on={} kt_cur={} kt_tcbs={} kt_switches={} kt_idle={}",
            e.vbl, e.semas, e.waits, e.threads, e.pending, e.mode, e.kt_on,
            e.kt_cur, e.kt_tcbs, e.kt_switches, e.kt_idle
        );
    }
    // Histogram of the most-read addresses: we go through the circular buffer
    // of samples, group by address, keep the 16 most frequent.
    let (total, top) = histogram_reads(16);
    if top.is_empty() {
        eprintln!("GUARD READS none (buffer empty)");
    } else {
        eprintln!("GUARD READS samples={total} top16 (address xcount = value):");
        for (address_value, count_item, value) in top {
            eprintln!("GUARD READ 0x{address_value:08x} x{count_item} = 0x{value:08x}");
        }
    }
}

/// Public access for the `FFX_ANGLE_TRACE` probe: most-read addresses
/// just before the event (possible cause of the aberrant angle).
pub fn read_top(n: usize) -> Vec<(u32, u64, u32)> {
    histogram_reads(n).1
}

/// Builds the histogram of the sampled reads of the circular buffer.
/// Inputs: `n` number of entries to return. Output: (number of valid samples,
/// vector (address, count, last value) sorted by decreasing count).
fn histogram_reads(n: usize) -> (u64, Vec<(u32, u64, u32)>) {
    let pos = POS_READ.load(Relaxed);
    let mut counts: HashMap<u32, (u64, u32)> = HashMap::new();
    let mut total = 0u64;
    for k in 0..N_READS {
        let i = (pos + k) % N_READS;
        let a = READ_ADDR[i].load(Relaxed);
        if a == READ_EMPTY {
            continue;
        }
        let v = READ_VAL[i].load(Relaxed);
        total += 1;
        let e = counts.entry(a).or_insert((0, v));
        e.0 += 1;
        e.1 = v;
    }
    let mut top: Vec<(u32, u64, u32)> = counts
        .into_iter()
        .map(|(a, (c, v))| (a, c, v))
        .collect();
    top.sort_unstable_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    top.truncate(n);
    (total, top)
}

// ------------------------------------------------------------ detailed report (game thread)

/// Hardware and HLE report, called on the game thread after a request from the
/// watchdog. Inputs: `ctx` complete state; output: `GARDE-DETAIL` lines.
fn report_detail(ctx: &Ctx) {
    // Without a faithful DMAC, VIF1_STAT is the raw word of the I/O map (the game
    // then has no simulated VIF stall).
    let vif1_stat = if crate::dmac::active_value() {
        ctx.vif1_stat()
    } else {
        ctx.rw(VIF1_STAT)
    };
    eprintln!(
        "GUARD-DETAIL vbl={} pc=0x{:08x} ra=0x{:08x} sp=0x{:08x} steps_left={}",
        ctx.vblank_frames,
        PC.load(Relaxed),
        RA.load(Relaxed),
        SP.load(Relaxed),
        ctx.steps_left
    );
    // DMAC channels: one CHCR/MADR/QWC/TADR quadruplet per channel (runtime
    // mapping, see the constants at the top of the module).
    for (name_value, base) in [
        ("ch1", DMAC_BASE[0]),
        ("ch2", DMAC_BASE[1]),
        ("ch3", DMAC_BASE[2]),
        ("ch4", DMAC_BASE[3]),
        ("ch8", DMAC_BASE[4]),
        ("ch9", DMAC_BASE[5]),
    ] {
        let chcr = ctx.rw(base + DMAC_CHCR);
        let madr = ctx.rw(base + DMAC_MADR);
        let qwc = ctx.rw(base + DMAC_QWC);
        let tadr = ctx.rw(base + DMAC_TADR);
        eprintln!(
            "GUARD-DMA {name_value} CHCR=0x{chcr:08x} MADR=0x{madr:08x} QWC=0x{qwc:08x} TADR=0x{tadr:08x}"
        );
    }
    eprintln!(
        "GUARD-DMA D_STAT=0x{:08x} D_CTRL=0x{:08x} INTC_STAT=0x{:08x} INTC_MASK=0x{:08x}",
        ctx.rw(D_STAT),
        ctx.rw(D_CTRL),
        ctx.rw(INTC_STAT),
        ctx.rw(INTC_MASK)
    );
    eprintln!(
        "GUARD-IPU VIF1_STAT=0x{vif1_stat:08x} GIF_STAT=0x{:08x} IPU_CTRL=0x{:08x}",
        ctx.rw(GIF_STAT),
        ctx.rw(IPU_CTRL)
    );
    // HLE state: semaphores (id -> init/max/count), waits and threads created.
    // Limited to 16 entries to stay readable even with a loaded kernel.
    let semas: Vec<String> = ctx
        .semas
        .iter()
        .take(16)
        .map(|(id, (init, max, count))| format!("{id}:(0x{init:x},0x{max:x},{count})"))
        .collect();
    let waits: Vec<String> = ctx
        .sema_waiters
        .iter()
        .take(16)
        .map(|(id, n)| format!("{id}:{n}"))
        .collect();
    let threads: Vec<String> = ctx
        .threads
        .iter()
        .take(16)
        .map(|(id, input)| format!("{id}@0x{input:08x}"))
        .collect();
    eprintln!(
        "GUARD-HLE semas=[{}] waits=[{}] threads=[{}] pending={} mode={}",
        semas.join(" "),
        waits.join(" "),
        threads.join(" "),
        ctx.pending_threads.len(),
        ctx.sched_mode
    );
    // Mode 3 scheduler: precise states of the TCBs (waiting on a semaphore,
    // suspension, etc.) — the cause of the freeze may be a thread_wait.
    if ctx.kt.on {
        let tcbs: Vec<String> = ctx
            .kt
            .tcbs
            .values()
            .take(16)
            .map(|t| format!("{}:{:?}/{:?}/prio{}", t.id, t.status, t.wait, t.prio))
            .collect();
        eprintln!(
            "GUARD-HLE-KT cur={} tcbs=[{}] switches={} idle_frames={}",
            ctx.kt.cur,
            tcbs.join(" "),
            ctx.kt.switches,
            ctx.kt.idle_frames
        );
    }
}

/// Writes a complete save via the existing `snapshot.rs` mechanism.
/// Inputs: `ctx` complete state. Output: file `garde_snapshot.bin` in the
/// current directory (or `FFX_GUARD_SNAPSHOT` if defined). In case of failure,
/// prints the reason: the probe must never make the game fail.
fn write_snapshot(ctx: &Ctx) {
    let path_value = std::env::var("FFX_GUARD_SNAPSHOT")
        .unwrap_or_else(|_| "guard_snapshot.bin".to_string());
    match ctx.snapshot_save(&path_value) {
        Ok(()) => eprintln!("GUARD-SNAPSHOT OK {path_value}"),
        Err(e) => eprintln!("GUARD-SNAPSHOT FAILED {path_value}: {e}"),
    }
}

// ---------------------------------------------------------------- tests unitaires

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn histogram_trie_and_cap() {
        // The test does not depend on the environment: we fill the atomics of the
        // buffer directly, then check the order and the limit.
        let pos = POS_READ.load(Relaxed);
        READ_ADDR[pos % N_READS].store(0x1000_9000, Relaxed);
        READ_VAL[pos % N_READS].store(0xdead_beef, Relaxed);
        READ_ADDR[(pos + 1) % N_READS].store(0x1000_9000, Relaxed);
        READ_VAL[(pos + 1) % N_READS].store(0xdead_beef, Relaxed);
        READ_ADDR[(pos + 2) % N_READS].store(0x1000_f000, Relaxed);
        READ_VAL[(pos + 2) % N_READS].store(0x1234_5678, Relaxed);
        let (total, top) = histogram_reads(2);
        assert!(total >= 3);
        assert_eq!(top.len(), 2);
        assert_eq!(top[0].0, 0x1000_9000);
        assert!(top[0].1 >= 2);
        assert_eq!(top[0].2, 0xdead_beef);
    }

    #[test]
    fn configuration_outside_span_is_disabled() {
        // The function reads the global environment: we only test the
        // bound with an invalid value when the variable is absent.
        if std::env::var_os("FFX_GUARD").is_none() {
            assert_eq!(configure(), None);
        }
    }
}
