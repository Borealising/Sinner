//! Internal stopwatches (FFX_PROFILE=1): accumulated host time per category.
//!
//! Without FFX_PROFILE, each measurement point only reads a boolean (`ON`): no
//! `Instant::now`, no lock. With the variable, the intervals are assigned
//! EXCLUSIVELY: a nested call (e.g. `Gs::feed` called from the VU1) is
//! counted in its own category, and the enclosing category only keeps its
//! own time. The root category (`GAME`) groups the recompiled code and the
//! dispatch (everything that is not in a category).
//!
//! The block tick (`Ctx::tick`) is sampled 1 time in 1024: its time is given
//! INCLUSIVELY (it contains the nested categories).

use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Mutex, MutexGuard};
use std::time::Instant;

pub const GAME: usize = 0;
pub const GS: usize = 1;
pub const VU1: usize = 2;
pub const VIF: usize = 3;
pub const DMA: usize = 4;
pub const SYS: usize = 5;
pub const VBL: usize = 6;
pub const IO: usize = 7;
/// Syscall subcategories (exclusive: SYS only keeps the remainder).
pub const SYS_HLE: usize = 8;
pub const SYS_SIF: usize = 9;
pub const SYS_HANG: usize = 10;
const NCAT: usize = 11;
const NAME: [&str; NCAT] = ["game+tick", "GS", "VU1", "VIF", "DMA", "syscalls", "vbl+handlers", "E/S", "sys.hle", "sys.sif", "sys.slices"];
/// One block out of TICK_EVERY is timed (inclusive tick).
const TICK_EVERY: u64 = 1024;

/// Accumulated time (ns) and number of calls per syscall number (n & 0xff), if FFX_PROFILE.
pub static SYS_NS: [std::sync::atomic::AtomicU64; 256] = [const { std::sync::atomic::AtomicU64::new(0) }; 256];
pub static SYS_N: [std::sync::atomic::AtomicU64; 256] = [const { std::sync::atomic::AtomicU64::new(0) }; 256];

static ON: AtomicBool = AtomicBool::new(false);

/// VU1 loop steps (pairs), sampled 1 in 1024.
pub const VUK: [&str; 7] = ["commit", "decode", "wait-scoreboard", "exec-upper+lower", "writes-file", "branch/halt", "advance(commit+xgkick)"];
static VU_NS: [std::sync::atomic::AtomicU64; 7] = [const { std::sync::atomic::AtomicU64::new(0) }; 7];
static VU_PAIRS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
static VU_SAMP: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Start of a VU1 pair: Some(instant) for 1 pair in 1024 when FFX_PROFILE is active.
#[inline(always)]
pub fn vu_begin() -> Option<Instant> {
    if !on() {
        return None;
    }
    if VU_PAIRS.fetch_add(1, Relaxed) & 1023 == 0 {
        VU_SAMP.fetch_add(1, Relaxed);
        Some(Instant::now())
    } else {
        None
    }
}

/// End of step k: charges the time since the previous mark.
#[inline(always)]
pub fn vu_mark(t: &mut Option<Instant>, k: usize) {
    if let Some(p) = *t {
        let now = Instant::now();
        VU_NS[k].fetch_add(now.duration_since(p).as_nanos() as u64, Relaxed);
        *t = Some(now);
    }
}

thread_local! {
    /// Category stack of the current thread: VIF1/VU1 runs on the GS thread
    /// when `FFX_MTVU` is active, so each thread must have its own
    /// stack (otherwise the two threads mix and the time is misattributed).
    static STACK: std::cell::RefCell<Vec<usize>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// Current category of the calling thread (GAME if none).
fn cat_current() -> usize {
    STACK.with(|p| p.borrow().last().copied().unwrap_or(GAME))
}

struct State {
    t0: Instant,
    t_last: Instant,
    ns: [u64; NCAT],
    calls: [u64; NCAT],
    blocks: u64,
    tick_ech: u64,
    tick_ns: u64,
    vu1_cyc: u64,
}

impl State {
    /// Charges the time elapsed since the last boundary to `cat`.
    fn imputer(&mut self, now: Instant, cat: usize) {
        self.ns[cat] += now.duration_since(self.t_last).as_nanos() as u64;
        self.t_last = now;
    }
}

static STATE: Mutex<Option<State>> = Mutex::new(None);

fn lock_value() -> MutexGuard<'static, Option<State>> {
    STATE.lock().unwrap_or_else(|e| e.into_inner())
}

/// True if FFX_PROFILE is defined (reading of a static boolean).
#[inline(always)]
pub fn on() -> bool {
    ON.load(Relaxed)
}

/// Reads FFX_PROFILE once (called by `Ctx::new`).
pub fn init() {
    if std::env::var_os("FFX_SAMPLE").is_some() {
        SAMPLE_ON.store(true, Relaxed);
    }
    let active_value = std::env::var_os("FFX_PROFILE").is_some();
    ON.store(active_value, Relaxed);
    // The thread calling init() is the game's (EE): we register it straight away
    // so the sampler sees it from the start (before, only at the END report).
    record_thread("ee");
    if active_value {
        let now = Instant::now();
        lock_value().get_or_insert_with(|| State {
            t0: now,
            t_last: now,
            ns: [0; NCAT],
            calls: [0; NCAT],
            blocks: 0,
            tick_ech: 0,
            tick_ns: 0,
            vu1_cyc: 0,
        });
    }
}

/// Category guard: the time is charged to `cat` until the guard ends.
pub struct Span(bool);

/// Opens a category. Without FFX_PROFILE: a boolean read, nothing else.
#[inline(always)]
pub fn span(cat: usize) -> Span {
    if !on() {
        return Span(false);
    }
    between(cat);
    Span(true)
}

impl Drop for Span {
    #[inline(always)]
    fn drop(&mut self) {
        if self.0 {
            sort();
        }
    }
}

#[inline(never)]
fn between(cat: usize) {
    let before_value = cat_current();
    if let Some(e) = lock_value().as_mut() {
        let now = Instant::now();
        e.imputer(now, before_value);
        e.calls[cat] += 1;
    }
    STACK.with(|p| p.borrow_mut().push(cat));
}

#[inline(never)]
fn sort() {
    STACK.with(|p| {
        p.borrow_mut().pop();
    });
    let before_value = cat_current();
    if let Some(e) = lock_value().as_mut() {
        let now = Instant::now();
        e.imputer(now, before_value);
    }
}

/// Start of block measurement: counts each block, times 1 in TICK_EVERY.
#[inline(never)]
pub fn start_block() -> Option<Instant> {
    let mut g = lock_value();
    let e = g.as_mut()?;
    e.blocks += 1;
    if e.blocks % TICK_EVERY == 1 {
        Some(Instant::now())
    } else {
        None
    }
}

/// VU1 cycles executed by one launch (diagnostic counter).
#[inline(never)]
pub fn vu1_cycles(n: u64) {
    if let Some(e) = lock_value().as_mut() {
        e.vu1_cyc += n;
    }
}

/// End of a sampled block measurement.
#[inline(never)]
pub fn end_block(t: Option<Instant>) {
    if let Some(t) = t {
        if let Some(e) = lock_value().as_mut() {
            e.tick_ech += 1;
            e.tick_ns += t.elapsed().as_nanos() as u64;
        }
    }
}

/// Cumulative report line(s) (stderr). `label_value` = "VBL" or "FIN".
fn report_cat(label_value: &str, vbl: u64) {
    if !on() {
        return;
    }
    let mut g = lock_value();
    let Some(e) = g.as_mut() else { return };
    let now = Instant::now();
    let cat = cat_current();
    e.imputer(now, cat);
    let wall = now.duration_since(e.t0).as_secs_f64().max(1e-9);
    let tot_ns: u64 = e.ns.iter().sum::<u64>().max(1);
    let mut cats = String::new();
    for c in 0..NCAT {
        let s = e.ns[c] as f64 / 1e9;
        cats.push_str(&format!(" {}={:.1}%({:.1}s)", NAME[c], 100.0 * e.ns[c] as f64 / tot_ns as f64, s));
    }
    let tick_moy = if e.tick_ech > 0 { e.tick_ns as f64 / e.tick_ech as f64 } else { 0.0 };
    let tick_pct = 100.0 * tick_moy * e.blocks as f64 / (wall * 1e9);
    eprintln!(
        "PROF {label_value} vbl={vbl} wall={wall:.1}s blocks={} blocks/s={:.0} inclusive_tick={:.1}% ({:.0}ns/block, {} samp.) |{cats}",
        e.blocks,
        e.blocks as f64 / wall,
        tick_pct,
        tick_moy,
        e.tick_ech
    );
    {
        let mut v: Vec<(usize, u64, u64)> = (0..256).map(|i| (i, SYS_NS[i].load(Relaxed), SYS_N[i].load(Relaxed))).filter(|x| x.2 > 0).collect();
        v.sort_by(|a, b| b.1.cmp(&a.1));
        let s: String = v.iter().take(8).map(|(i, ns, n)| format!(" 0x{i:02x}:{:.2}s/{}calls({:.0}us)", *ns as f64 / 1e9, n, *ns as f64 / *n as f64 / 1e3)).collect();
        eprintln!("PROF {label_value} SYSCALLS by number (hle_syscall time){s}");
    }
    let vu_tot: u64 = VU_NS.iter().map(|a| a.load(Relaxed)).sum::<u64>().max(1);
    let mut seen_value = String::new();
    for k in 0..VUK.len() {
        let v = VU_NS[k].load(Relaxed);
        seen_value.push_str(&format!(" {}={:.1}%", VUK[k], 100.0 * v as f64 / vu_tot as f64));
    }
    eprintln!("PROF {label_value} VU1 unsampled={} (1/1024) |{seen_value}", VU_SAMP.load(Relaxed));
    eprintln!(
        "PROF {label_value} calls: GS={} VU1={} VIF={} DMA={} SYS={} VBL={} I/O={} | VU1 cycles={} ({:.0} ns/VU1 cycle)",
        e.calls[GS], e.calls[VU1], e.calls[VIF], e.calls[DMA], e.calls[SYS], e.calls[VBL], e.calls[IO],
        e.vu1_cyc,
        e.ns[VU1] as f64 / e.vu1_cyc.max(1) as f64
    );
}

// ---------------------------------------------------------------------------
// CPU per thread (FFX_PROFILE): each thread registers itself, the report shows the
// accumulated CPU time (user + kernel) of each. Used to know WHICH thread is the limit
// (EE, geometry/VU1, rendering) without guessing. Linux: /proc; Windows: GetThreadTimes.
// ---------------------------------------------------------------------------

static THREADS: std::sync::Mutex<Vec<(&'static str, u64)>> = std::sync::Mutex::new(Vec::new());

#[cfg(target_os = "linux")]
fn tid_current() -> u64 {
    std::fs::read_link("/proc/thread-self")
        .ok()
        .and_then(|p| p.file_name().map(|n| n.to_string_lossy().parse::<u64>().unwrap_or(0)))
        .unwrap_or(0)
}

#[cfg(windows)]
mod win {
    extern "system" {
        pub fn GetCurrentThreadId() -> u32;
        pub fn OpenThread(access: u32, inherit: i32, tid: u32) -> *mut core::ffi::c_void;
        pub fn GetThreadTimes(h: *mut core::ffi::c_void, c: *mut u64, e: *mut u64, k: *mut u64, u: *mut u64) -> i32;
        pub fn CloseHandle(h: *mut core::ffi::c_void) -> i32;
    }
}

#[cfg(windows)]
fn tid_current() -> u64 {
    unsafe { win::GetCurrentThreadId() as u64 }
}

#[cfg(not(any(target_os = "linux", windows)))]
fn tid_current() -> u64 {
    0
}

/// To call at the start of each important thread (no-op without FFX_PROFILE).
pub fn record_thread(name_value: &'static str) {
    if !on() && !SAMPLE_ON.load(Relaxed) {
        return;
    }
    let tid = tid_current();
    let first_value = match THREADS.lock() {
        Ok(mut g) => {
            if g.iter().any(|e| e.1 == tid) {
                return;
            }
            g.push((name_value, tid));
            g.len() == 1
        }
        Err(_) => false,
    };
    if first_value && SAMPLE_ON.load(Relaxed) {
        ech::start_value();
    }
    if first_value {
        // Sampler: keeps the last known value, useful for threads
        // already finished at the time of the final report (their /proc has gone).
        let _ = std::thread::Builder::new().name("ffx-profile".into()).spawn(|| loop {
            std::thread::sleep(std::time::Duration::from_millis(500));
            let list_value: Vec<(&'static str, u64)> = match THREADS.lock() {
                Ok(g) => g.clone(),
                Err(_) => return,
            };
            if let Ok(mut d) = LAST_VALUE.lock() {
                for (name_value, tid) in list_value {
                    if let Some(t) = cpu_thread(tid) {
                        if let Some(e) = d.iter_mut().find(|e| e.0 == name_value) {
                            e.1 = t;
                        } else {
                            d.push((name_value, t));
                        }
                    }
                }
            }
        });
    }
}

static LAST_VALUE: std::sync::Mutex<Vec<(&'static str, f64)>> = std::sync::Mutex::new(Vec::new());

/// Accumulated CPU time (seconds) of thread `tid`, or None.
fn cpu_thread(tid: u64) -> Option<f64> {
    #[cfg(target_os = "linux")]
    {
        let s = std::fs::read_to_string(format!("/proc/self/task/{tid}/stat")).ok()?;
        let after = s.rsplit_once(')')?.1;
        let fields: Vec<&str> = after.split_whitespace().collect();
        // after ')': fields[0] = state (field 3); utime = field 14 -> index 11, stime -> 12
        let u: f64 = fields.get(11)?.parse().ok()?;
        let k: f64 = fields.get(12)?.parse().ok()?;
        Some((u + k) / 100.0)
    }
    #[cfg(windows)]
    {
        unsafe {
            let h = win::OpenThread(0x0800, 0, tid as u32); // THREAD_QUERY_LIMITED_INFORMATION
            if h.is_null() {
                return None;
            }
            let (mut c, mut e, mut k, mut u) = (0u64, 0u64, 0u64, 0u64);
            let ok = win::GetThreadTimes(h, &mut c, &mut e, &mut k, &mut u);
            win::CloseHandle(h);
            if ok == 0 {
                return None;
            }
            Some((k + u) as f64 / 1.0e7)
        }
    }
    #[cfg(not(any(target_os = "linux", windows)))]
    {
        let _ = tid;
        None
    }
}

fn report_threads(label_value: &str, vbl: u64) {
    let list_value: Vec<(&'static str, u64)> = match THREADS.lock() {
        Ok(g) => g.clone(),
        Err(_) => return,
    };
    if list_value.is_empty() {
        return;
    }
    let mut s = String::new();
    for (name_value, tid) in list_value {
        let fresh = cpu_thread(tid);
        let last_data = LAST_VALUE.lock().ok().and_then(|d| d.iter().find(|e| e.0 == name_value).map(|e| e.1));
        match (fresh, last_data) {
            (Some(t), _) => s.push_str(&format!(" {name_value}={t:.2}s")),
            (None, Some(t)) => s.push_str(&format!(" {name_value}={t:.2}s(finished)")),
            (None, None) => s.push_str(&format!(" {name_value}=?")),
        }
    }
    let mut ph = String::new();
    for i in 0..PH_NAMES.len() {
        let n = PH_N[i].load(std::sync::atomic::Ordering::Relaxed);
        if n > 0 {
            let t = PH_NS[i].load(std::sync::atomic::Ordering::Relaxed) as f64 / 1e9;
            ph.push_str(&format!(" rendering.{}={:.2}s/{}calls({:.0}us)", PH_NAMES[i], t, n, t * 1e6 / n as f64));
        }
    }
    eprintln!("PROF-CHILD {label_value} vbl={vbl} cpu_per_thread:{s} |{ph}");
}

/// Cumulative report line(s) (stderr). `label_value` = "VBL" or "FIN".
pub fn report_value(label_value: &str, vbl: u64) {
    thread_local! { static RECORD: std::cell::Cell<bool> = const { std::cell::Cell::new(false) }; }
    if (on() || SAMPLE_ON.load(Relaxed)) && !RECORD.with(|e| e.replace(true)) {
        // The thread reporting each VBL is the EE thread (game).
        record_thread("ee");
    }
    report_cat(label_value, vbl);
    if on() || SAMPLE_ON.load(Relaxed) {
        report_threads(label_value, vbl);
    }
    if label_value == "FIN" {
        ech::end_value();
    }
}

// ---------------------------------------------------------------------------
// Phases of the render thread (FFX_PROFILE): accumulated WALL time + number of passes.
// 0 waiting for a job (idle), 1 submission (CPU: draw lists + submit),
// 2 collection (readback / GPU wait), 3 processing after collection (overlay,
// composition, SDL presentation, PNG).
// ---------------------------------------------------------------------------
// 4..7: DL layer (ffx-play `PontDl`, ffx-dl thread): 4 VK/GLES rendering (submission
// + fence wait + readback), 5 compose_masque CPU, 6 send to the worker (blocking send
// if the queue is full), 7 taking the list (take_prete). One Instant per pass,
// never per primitive.
pub const PH_NAMES: [&str; 8] = ["wait", "soumet", "collect", "process", "dl_rendering", "dl_compose", "dl_sending", "dl_prise"];
pub static PH_NS: [std::sync::atomic::AtomicU64; 8] = [const { std::sync::atomic::AtomicU64::new(0) }; 8];
pub static PH_N: [std::sync::atomic::AtomicU64; 8] = [const { std::sync::atomic::AtomicU64::new(0) }; 8];

/// Adds a duration measured by the caller to phase `i` (without RAII guard).
pub fn ph_add(i: usize, d: std::time::Duration) {
    PH_NS[i].fetch_add(d.as_nanos() as u64, std::sync::atomic::Ordering::Relaxed);
    PH_N[i].fetch_add(1, std::sync::atomic::Ordering::Relaxed);
}

pub struct Guard(usize, Instant);
impl Drop for Guard {
    fn drop(&mut self) {
        PH_NS[self.0].fetch_add(self.1.elapsed().as_nanos() as u64, std::sync::atomic::Ordering::Relaxed);
        PH_N[self.0].fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    }
}
/// Times the current scope in phase `i` (None, so free, without FFX_PROFILE).
pub fn guard_value(i: usize) -> Option<Guard> {
    if on() || SAMPLE_ON.load(Relaxed) { Some(Guard(i, Instant::now())) } else { None }
}

/// FFX_SAMPLE: sampling of ALL the registered threads (ee, gs, render), without
/// instrumenting the code. Windows: SuspendThread + GetThreadContext every ms;
/// we keep RIP and the first 3 return addresses found on the stack (within
/// the exe image). The FIN report writes the aggregated counters (ECH ...); the
/// resolution into function names is done offline (ds/analyse_ech.py + nm).
pub static SAMPLE_ON: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

mod ech {
    #[cfg(not(windows))]
    pub fn start_value() {}
    #[cfg(not(windows))]
    pub fn end_value() {}

    #[cfg(windows)]
    pub use w::*;
    #[cfg(windows)]
    mod w {
        use std::collections::HashMap;
        use std::ffi::c_void;
        use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
        use std::sync::Mutex;

        extern "system" {
            fn OpenThread(access: u32, inherit: i32, tid: u32) -> *mut c_void;
            fn SuspendThread(h: *mut c_void) -> u32;
            fn ResumeThread(h: *mut c_void) -> u32;
            fn GetThreadContext(h: *mut c_void, ctx: *mut Ctx) -> i32;
            fn ReadProcessMemory(p: *mut c_void, a: *const c_void, buf: *mut c_void, n: usize, lu: *mut usize) -> i32;
            fn GetCurrentProcess() -> *mut c_void;
            fn GetModuleHandleA(name_value: *const u8) -> *mut c_void;
            fn GetModuleHandleExA(flags: u32, addr: *const c_void, out: *mut *mut c_void) -> i32;
            fn GetModuleFileNameA(h: *mut c_void, buf: *mut u8, n: u32) -> u32;
        }
        #[link(name = "winmm")]
        extern "system" {
            fn timeBeginPeriod(ms: u32) -> u32;
        }

        #[repr(C, align(16))]
        struct Ctx([u8; 1232]);

        // key: (thread, rip, r1, r2, r3); rip/r* as offset from the exe base if inside,
        // otherwise raw address (marked by bit 63).
        type Key = (u8, u64, u64, u64, u64);
        static TABLE: Mutex<Option<HashMap<Key, u64>>> = Mutex::new(None);
        static TOTAL: Mutex<Vec<u64>> = Mutex::new(Vec::new());
        static STOP: AtomicBool = AtomicBool::new(false);
        static BASE_SIZE: Mutex<(u64, u64)> = Mutex::new((0, 0));

        fn base_and_size() -> (u64, u64) {
            unsafe {
                let b = GetModuleHandleA(core::ptr::null()) as u64;
                let e_lfanew = *((b + 0x3c) as *const u32) as u64;
                let size_value = *((b + e_lfanew + 24 + 56) as *const u32) as u64; // SizeOfImage
                (b, size_value)
            }
        }

        pub fn start_value() {
            let (b, t) = base_and_size();
            *BASE_SIZE.lock().unwrap() = (b, t);
            *TABLE.lock().unwrap() = Some(HashMap::new());
            let _ = std::thread::Builder::new().name("ffx-echant".into()).spawn(loop_value);
        }

        fn loop_value() {
            unsafe { timeBeginPeriod(1) };
            let ms: u64 = std::env::var("FFX_SAMPLE_MS").ok().and_then(|v| v.parse().ok()).unwrap_or(1);
            let (base, size_value) = *BASE_SIZE.lock().unwrap();
            let mut handles: Vec<(u8, *mut c_void)> = Vec::new();
            let mut seen_value = 0usize;
            let proc_ = unsafe { GetCurrentProcess() };
            let mut buffer_value = vec![0u64; 512];
            let mut batch_value: Vec<(Key, bool)> = Vec::with_capacity(8);
            loop {
                if STOP.load(Relaxed) {
                    return;
                }
                std::thread::sleep(std::time::Duration::from_millis(ms));
                let list_value = super::super::THREADS.lock().map(|g| g.clone()).unwrap_or_default();
                while seen_value < list_value.len() {
                    let h = unsafe { OpenThread(0x2 | 0x8 | 0x40, 0, list_value[seen_value].1 as u32) };
                    handles.push((seen_value as u8, h));
                    seen_value += 1;
                }
                batch_value.clear();
                for &(i, h) in &handles {
                    if h.is_null() {
                        continue;
                    }
                    let mut ctx = Ctx([0; 1232]);
                    ctx.0[0x30..0x34].copy_from_slice(&0x0010_0003u32.to_le_bytes()); // CONTROL|INTEGER
                    // Critical section: no allocation between Suspend and Resume.
                    let (rip, rsp, read_back);
                    unsafe {
                        if SuspendThread(h) == u32::MAX {
                            continue;
                        }
                        let ok = GetThreadContext(h, &mut ctx);
                        let mut n = 0usize;
                        if ok != 0 {
                            let rsp_ = u64::from_le_bytes(ctx.0[0x98..0xa0].try_into().unwrap());
                            ReadProcessMemory(proc_, rsp_ as *const c_void, buffer_value.as_mut_ptr() as *mut c_void, 512 * 8, &mut n);
                        }
                        ResumeThread(h);
                        if ok == 0 {
                            continue;
                        }
                        rip = u64::from_le_bytes(ctx.0[0xf8..0x100].try_into().unwrap());
                        rsp = u64::from_le_bytes(ctx.0[0x98..0xa0].try_into().unwrap());
                        read_back = n / 8;
                    }
                    let _ = rsp;
                    let rel = |a: u64| if a >= base && a < base + size_value { a - base } else { a | (1u64 << 63) };
                    let mut r = [0u64; 3];
                    let mut k = 0;
                    for &v in &buffer_value[..read_back] {
                        if v >= base && v < base + size_value {
                            r[k] = v - base;
                            k += 1;
                            if k == 3 {
                                break;
                            }
                        }
                    }
                    batch_value.push(((i, rel(rip), r[0], r[1], r[2]), true));
                }
                if let Ok(mut g) = TABLE.lock() {
                    if let Some(m) = g.as_mut() {
                        for (c, _) in &batch_value {
                            *m.entry(*c).or_insert(0) += 1;
                        }
                    }
                }
                if let Ok(mut t) = TOTAL.lock() {
                    for (c, _) in &batch_value {
                        let i = c.0 as usize;
                        if t.len() <= i {
                            t.resize(i + 1, 0);
                        }
                        t[i] += 1;
                    }
                }
            }
        }

        fn module_de(a: u64) -> String {
            unsafe {
                let mut h: *mut c_void = core::ptr::null_mut();
                if GetModuleHandleExA(6, a as *const c_void, &mut h) == 0 || h.is_null() {
                    return format!("?+0x{a:x}");
                }
                let mut name_value = [0u8; 260];
                let n = GetModuleFileNameA(h, name_value.as_mut_ptr(), 260) as usize;
                let s = String::from_utf8_lossy(&name_value[..n]).to_string();
                let short = s.rsplit(['\\', '/']).next().unwrap_or("?").to_string();
                format!("{}+0x{:x}", short, a - h as u64)
            }
        }

        pub fn end_value() {
            STOP.store(true, Relaxed);
            let Some(m) = TABLE.lock().ok().and_then(|mut g| g.take()) else { return };
            let (base, _) = *BASE_SIZE.lock().unwrap();
            let names_value: Vec<&'static str> = super::super::THREADS.lock().map(|g| g.iter().map(|e| e.0).collect()).unwrap_or_default();
            let total = TOTAL.lock().map(|t| t.clone()).unwrap_or_default();
            eprintln!("SAMP-BASE 0x{base:x} (addresses = offset from base; EXT = outside exe)");
            for (i, n) in total.iter().enumerate() {
                eprintln!("SAMP-TOTAL thread={} samples={}", names_value.get(i).copied().unwrap_or("?"), n);
            }
            let mut v: Vec<(Key, u64)> = m.into_iter().collect();
            v.sort_by(|a, b| b.1.cmp(&a.1));
            let fmt = |a: u64| if a >> 63 == 1 { format!("EXT:{}", module_de(a & !(1u64 << 63))) } else { format!("0x{a:x}") };
            for (c, n) in v.into_iter().take(60000) {
                let thread_value = names_value.get(c.0 as usize).copied().unwrap_or("?");
                eprintln!("ECH {} {} {} 0x{:x} 0x{:x} 0x{:x}", thread_value, n, fmt(c.1), c.2, c.3, c.4);
            }
            eprintln!("ECH-FIN");
        }
    }
}
