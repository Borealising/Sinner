//! Faithful DMAC: VIF1 MFIFO, chains consumed tag by tag, VIF1 stops.
//!
//! Port of the reference `ps2-web-recomp` (`runtime/src/dmac.cpp`, `vif.cpp`,
//! MIT) to our runtime: the same hardware states (CHCR/MADR/QWC/TADR/
//! ASR/SADR per channel, D_CTRL.MFD, D_RBOR/D_RBSR, D_STAT), the same order
//! of operations, and the same stop model:
//!
//! * **MFIFO** (`D_CTRL.MFD == 2`): channel 8 "fromSPR" fills a ring
//!   in RDRAM (`D_RBOR`/`D_RBSR`); the VIF1 channel runs its chain *inside
//!   the ring* (`ring(a) = RBOR | (a & RBSR)`), stops when its TADR
//!   catches up with the MADR of channel 8, and resumes at each end of a
//!   transfer of channel 8 (`finish(8)` -> `run_chain(1)`).
//! * **Chain**: consumed tag by tag (ID/QWC/ADDR, TTE, CALL/RET with the ASR
//!   stack, REF/REFS/REFE/CNT/NEXT/END), MADR/TADR/QWC/ASR updated as the
//!   hardware does; ends on END, on RET with an empty stack, or on `TIE && IRQ`.
//! * **VIF1**: a command whose bit 31 is 1 and which is *executed* sets
//!   `STAT |= 0xC00`, stops the VIF, and stops the DMA (`pause`). The write
//!   `FBRST.STC` (bit 3) lifts the stop and restarts the DMA where it had
//!   stopped.
//!
//! The VIF1 itself lives on the GS thread (`mtvu.rs`): the main thread holds
//! a **shadow VIF** (`VifShadow`) that decodes the same words with the same
//! payload lengths. It only serves to know the stop, the STAT bits and the
//! interrupts, without synchronisation with the VU thread: it is the
//! `shadow()`/`scan_signals` of the reference.
//!
//! Switch: `FFX_DMAC2=0` restores the old path (transfers read in one go
//! when the channel starts, cf. `lib.rs::vif1_dma`/`from_spr_dma`).

use crate::Ctx;

/// Bases of the channel registers (0x10008000 + 0x1000*channel, channel 4 at 0xB400).
pub const BASE: [u32; 10] = [
    0x1000_8000,
    0x1000_9000,
    0x1000_a000,
    0x1000_b000,
    0x1000_b400,
    0x1000_c000,
    0x1000_c400,
    0x1000_c800,
    0x1000_d000,
    0x1000_d400,
];

/// New DMAC active (default); `FFX_DMAC2=0` = old path.
pub fn active_value() -> bool {
    static A: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    // On by default (06/12): without it the VIF1 list is read before it is written (fire, fireflies, credits missing). FFX_DMAC2=0 = old path.
    *A.get_or_init(|| std::env::var("FFX_DMAC2").map(|v| v != "0").unwrap_or(true))
}

/// dma1b: compatibility with the old path (A/B, diagnostic).
/// `FFX_DMAC2_COMPAT=1` disables ALL the new observable effects
/// (STAT 0xC00, INTC, D_STAT, VIF delivery per tag); the individual
/// switches make it possible to isolate which one shifts the pace of the intro.
fn compat() -> bool {
    static A: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *A.get_or_init(|| std::env::var("FFX_DMAC2_COMPAT").map(|v| v == "1").unwrap_or(false))
}
fn flag_env(name: &str) -> bool {
    let full = format!("FFX_DMAC2_{name}");
    compat() || std::env::var(&full).map(|v| v == "1").unwrap_or(false)
}
/// o_ee: each flag read once (OnceLock) instead of `format!` + getenv
/// at each DMA event. `FFX_OEE=0`: re-read at each call (old path).
macro_rules! flag_freeze {
    ($name:literal) => {{
        static C: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        if crate::oee_on() { *C.get_or_init(|| flag_env($name)) } else { flag_env($name) }
    }};
}
/// VIF1 STAT read by the game: 0 as in the old path if `NOSTAT`.
pub(crate) fn stat_visible() -> bool { !flag_freeze!("NOSTAT") }
/// INTC_STAT read by the game: without the DMA/VIF causes if `NOINTC`.
pub(crate) fn intc_visible() -> bool { !flag_freeze!("NOINTC") }
/// D_STAT / INTC raised at the end of a transfer: not if `NODSTAT`.
fn dstat_visible() -> bool { !flag_freeze!("NODSTAT") }
/// VIF1 delivery by the old `vif1_dma()` (the whole block at once).
fn old_delivery() -> bool { flag_freeze!("OLDDELIVERY") }
/// `FFX_DMAC2_OLDDELIVERY=mf`: old delivery only for the MFIFO chains
/// of channel 1; `=nomf`: only outside MFIFO (exchange chain
/// 0x1f00000). Bisection of the black screen at loading (07/12).
fn old_delivery_part(mf: bool) -> bool {
    static A: std::sync::OnceLock<u8> = std::sync::OnceLock::new();
    let m = *A.get_or_init(|| match std::env::var("FFX_DMAC2_OLDDELIVERY").as_deref() {
        Ok("mf") => 1,
        Ok("nomf") => 2,
        _ => 0,
    });
    (m == 1 && mf) || (m == 2 && !mf)
}
/// STR left at 0 in the register read by the game (old behaviour).
fn str_zero() -> bool { flag_freeze!("STRZERO") }
/// dma1b (18/11): TTE: 2 words as the old `dma_gather_vif` instead of the 4
/// words `[0,0,w2,w3]`. The 2 zeros shift the whole VIF stream (measured: +1 085 616
/// words, first divergent word 4). `FFX_DMAC2_TTE4=1` restores the 4 words.
fn tte4() -> bool {
    static A: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *A.get_or_init(|| std::env::var("FFX_DMAC2_TTE4").map(|v| v == "1").unwrap_or(false))
}
/// dma1b (18/11): a single `vif1_push` per chain (546 blocks as the old
/// path) instead of one per tag (199 305 blocks measured).
/// `FFX_DMAC2_PER_TAG=1` restores the delivery tag by tag.
fn batch() -> bool {
    static A: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *A.get_or_init(|| std::env::var("FFX_DMAC2_PER_TAG").map(|v| v != "1").unwrap_or(true))
}

/// Probe `FFX_DMAC2_LOG=1`: MFIFO ring, stops, resumes (first lines).
fn log_on() -> bool {
    static A: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *A.get_or_init(|| std::env::var_os("FFX_DMAC2_LOG").is_some())
}

/// Current VBlank (updated by `dma2_vbl`), for `FFX_DMAC2_LOG_FROM`.
static VBL_NOW: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// `FFX_DMAC2_LOG_FROM=<vbl>`: the diagnostic lines only start at
/// this VBlank (to observe a late phase).
fn log_from() -> u64 {
    static A: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
    *A.get_or_init(|| std::env::var("FFX_DMAC2_LOG_FROM").ok().and_then(|v| v.parse().ok()).unwrap_or(0))
}

/// `FFX_DMAC2_LOG_TO=<vbl>`: end of the diagnostic window.
fn log_to() -> u64 {
    static A: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
    *A.get_or_init(|| std::env::var("FFX_DMAC2_LOG_TO").ok().and_then(|v| v.parse().ok()).unwrap_or(u64::MAX))
}

fn diag(n: &'static std::sync::atomic::AtomicU32, max: u32) -> bool {
    use std::sync::atomic::Ordering::Relaxed;
    let v = VBL_NOW.load(Relaxed);
    log_on() && v >= log_from() && v <= log_to() && n.fetch_add(1, Relaxed) < max.saturating_mul(diag_mult())
}

/// `FFX_DMAC2_LOG_MULT`: multiplies the ceilings of diagnostic lines.
fn diag_mult() -> u32 {
    static A: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
    *A.get_or_init(|| std::env::var("FFX_DMAC2_LOG_MULT").ok().and_then(|v| v.parse().ok()).unwrap_or(1))
}

/// State of the probe `FFX_TRX_SRC` (transfer registers seen in the previous GIF packets).
#[derive(Default)]
struct TrxSrcState {
    bitblt: u64,
    trxpos: u64,
    trxreg: u64,
    /// IMAGE quadwords still expected in the following DMA pieces.
    remaining: u32,
}

/// Probe `FFX_TRX_SRC=1` (mission iso2): for each IMAGE transfer sent to the GIF by channel 2,
/// logs `TRXSRC vbl pc src qwc dbp dbw psm pos size_value`. `src` = EE address of the data
/// (the buffer to watch with `FFX_WATCH` to find the code that makes the texture),
/// `pc` = PC of the game's code when the DMA is launched. Ceiling: `FFX_TRX_SRC_MAX` lines (4000).
/// Known limit: a GIF A+D packet cut between two DMA pieces is not read back.
fn trx_src_note(qws: &[u128], addr: u32, vbl: u64, pc: u32) {
    use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
    static ACTIVE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    static MAX: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
    static N: AtomicU32 = AtomicU32::new(0);
    static STATE: std::sync::Mutex<Option<TrxSrcState>> = std::sync::Mutex::new(None);
    if !*ACTIVE.get_or_init(|| std::env::var_os("FFX_TRX_SRC").is_some()) {
        return;
    }
    let max = *MAX.get_or_init(|| std::env::var("FFX_TRX_SRC_MAX").ok().and_then(|v| v.parse().ok()).unwrap_or(4000));
    let mut guard_value = STATE.lock().unwrap();
    let st = guard_value.get_or_insert_with(TrxSrcState::default);
    let mut k = 0usize;
    while k < qws.len() {
        if st.remaining > 0 {
            let taken = (st.remaining as usize).min(qws.len() - k);
            st.remaining -= taken as u32;
            k += taken;
            continue;
        }
        let tag = qws[k];
        let (bottom, top_value) = (tag as u64, (tag >> 64) as u64);
        let nloop = (bottom & 0x7fff) as usize;
        let format = (bottom >> 58) & 3;
        let nreg = match (bottom >> 60) as usize & 15 { 0 => 16, n => n };
        k += 1;
        match format {
            0 => {
                // packet: reads the A+D registers (0xE) to keep BITBLTBUF / TRXPOS / TRXREG
                for i in 0..nloop * nreg {
                    let Some(q) = qws.get(k + i) else { break };
                    let reg_in_tag = (top_value >> (4 * (i % nreg))) & 15;
                    if reg_in_tag == 0xe {
                        let value = *q as u64;
                        match (*q >> 64) as u8 {
                            0x50 => st.bitblt = value,
                            0x51 => st.trxpos = value,
                            0x52 => st.trxreg = value,
                            _ => {}
                        }
                    }
                }
                k += nloop * nreg;
            }
            1 => k += (nloop * nreg + 1) / 2,
            2 => {
                if N.fetch_add(1, Relaxed) < max {
                    eprintln!(
                        "TRXSRC vbl={vbl} pc=0x{pc:08x} src=0x{:08x} qwc={nloop} dbp={} dbw={} psm={} pos=({},{}) size={}x{}",
                        addr.wrapping_add(16 * k as u32),
                        (st.bitblt >> 32) & 0x3fff,
                        (st.bitblt >> 48) & 63,
                        (st.bitblt >> 56) & 63,
                        (st.trxpos >> 32) & 0x7ff,
                        (st.trxpos >> 48) & 0x7ff,
                        st.trxreg & 0xfff,
                        (st.trxreg >> 32) & 0xfff
                    );
                }
                st.remaining = nloop as u32;
            }
            _ => k += nloop,
        }
    }
}

/// Diagnostic: spots in a block a GIF packet FRAME_1 (A+D, register 0x4c)
/// and logs its fbp value with the source (channel, address).
fn frame_scan(qws: &[u128], ch: usize, addr: u32, vbl: u64, pc: u32) {
    static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    if !log_on() {
        return;
    }
    for (k, q) in qws.iter().enumerate() {
        if (*q >> 64) as u64 == 0x4c && k > 0 {
            let t = qws[k - 1];
            // GIFtag A+D (REGS = 0xe, NREG 1)
            if (t >> 64) as u64 == 0xe && diag(&N, 400) {
                eprintln!(
                    "DMAC2 FRAME ch{ch} addr=0x{:08x} fbp=0x{:x} fbw={} vbl={vbl} pc=0x{pc:08x}",
                    addr.wrapping_add(16 * k as u32),
                    (*q as u64) & 0x1ff,
                    ((*q as u64) >> 16) & 0x3f
                );
            }
        }
    }
}

/// Shadow VIF: follows the VIF1 decoder word by word to know the stops
/// (bit 31 = bit i) without touching the state of the GS thread.
#[derive(Clone, Debug)]
pub struct VifShadow {
    /// VIF1 STAT as the game reads it (0xC00 as long as a stop is armed).
    pub stat: u32,
    /// The VIF is stopped (bit i executed, STC not yet written).
    pub stalled: bool,
    /// Payload words still to consume for the current command.
    need: usize,
    /// The current command carries bit i.
    i_pending: bool,
    /// Current STCYCL (cl then wl), as `vif::Vif1`.
    cl: u32,
    wl: u32,
    /// Diagnostics.
    pub cmds: u64,
    pub stalls: u64,
    pub word_stop: u32,
}

impl Default for VifShadow {
    fn default() -> Self {
        VifShadow {
            stat: 0,
            stalled: false,
            need: 0,
            i_pending: false,
            cl: 1,
            wl: 1,
            cmds: 0,
            stalls: 0,
            word_stop: 0,
        }
    }
}

impl VifShadow {
    /// Consumes VIF1 words exactly as `vif::Vif1::push`: same payload
    /// lengths (`payload_words`, STCYCL included). A command with bit 31 sets
    /// `STAT |= 0xC00` and stops the decoder **after its payload**; the following
    /// words are ignored (the hardware FIFO keeps them) until `stc()`.
    pub fn push(&mut self, words: &[u32]) {
        // o_ee: the payload (`need` words) is skipped in one block, not word by word;
        // the stop can only happen at need == 0: same result.
        if crate::oee_on() {
            let mut i = 0;
            while i < words.len() {
                if self.stalled {
                    return;
                }
                if self.need > 0 {
                    let k = self.need.min(words.len() - i);
                    self.need -= k;
                    i += k;
                    if self.need == 0 && self.i_pending {
                        self.stat |= 0xC00;
                        self.stalled = true;
                        self.stalls += 1;
                    }
                    continue;
                }
                let w = words[i];
                i += 1;
                self.command_value(w);
            }
            return;
        }
        for &w in words {
            if self.stalled {
                return;
            }
            if self.need > 0 {
                self.need -= 1;
                if self.need == 0 && self.i_pending {
                    self.stat |= 0xC00;
                    self.stalled = true;
                    self.stalls += 1;
                }
                continue;
            }
            self.command_value(w);
        }
    }

    /// A VIF command (word outside the payload): length and possible stop.
    #[inline]
    fn command_value(&mut self, w: u32) {
        {
            let cmd = (w >> 24) & 0x7f;
            let num = (w >> 16) & 0xff;
            let imm = w & 0xffff;
            if cmd == 0x01 {
                self.cl = imm & 0xff;
                self.wl = (imm >> 8) & 0xff;
            }
            self.cmds += 1;
            self.i_pending = w & 0x8000_0000 != 0;
            self.word_stop = w;
            self.need = match cmd {
                0x20 => 1,
                0x30 | 0x31 => 4,
                0x4a => {
                    if num == 0 {
                        512
                    } else {
                        num as usize * 2
                    }
                }
                0x50 | 0x51 => {
                    if imm == 0 {
                        65536 * 4
                    } else {
                        imm as usize * 4
                    }
                }
                0x60..=0x7f => crate::vif::unpack_words(cmd, num, self.cl, self.wl),
                _ => 0,
            };
            if self.need == 0 && self.i_pending {
                self.stat |= 0xC00;
                self.stalled = true;
                self.stalls += 1;
            }
        }
    }

    /// `FBRST.STC`: the stop is lifted (STAT bits 8..13 cleared).
    pub fn stc(&mut self) {
        self.stat &= !0x3F00;
        self.stalled = false;
        self.i_pending = false;
    }
}

/// DMAC state that is not a hardware register (hence not saved).
#[derive(Clone, Debug, Default)]
pub struct State {
    /// Channel paused (VIF stop or empty MFIFO ring).
    pub paused: [bool; 10],
    /// The pause happened on a tag that ends the chain (`pause_end`).
    pub pause_end: [bool; 10],
    /// Channel 1 waits for channel 8 to fill the MFIFO ring.
    pub mfifo_waiting: bool,
    /// Shadow VIF of channel 1.
    pub shadow: VifShadow,
    /// INTC causes raised and not yet acknowledged (bit 5 = VIF1, 9 = DMAC).
    pub intc: u32,
    /// Frames spent waiting for an STC that the game has not written.
    pub pause_vbl: u32,
    /// Real CHCR.STR per channel (the bit can be masked when the register is read
    /// by the game via `FFX_DMAC2_HIDE_STR=1`, for a game that waits for the end of a
    /// transfer by reading CHCR).
    pub str: [bool; 10],
    /// VIF1 words accumulated for a grouped delivery (`FFX_DMAC2_PER_TAG=0`).
    pub batch: Vec<u32>,
    /// `FFX_DMAC2_LAZY=1`: channel 1 (MFIFO) has tags waiting in the ring but
    /// has not been restarted yet (deferred reading).
    pub mf_lazy: bool,
}

/// `FFX_DMAC2_HIDE_STR=1`: bit 8 of CHCR is masked on reading (the game
/// sees the channel at rest), but the state machine keeps its real state.
/// Diagnostic: distinguishes "the game waits for the end of the transfer" from something else.
fn hide_str() -> bool {
    static A: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *A.get_or_init(|| std::env::var("FFX_DMAC2_HIDE_STR").map(|v| v == "1").unwrap_or(false))
}

/// Read counters of the registers that decide how the game runs
/// (diagnostic `FFX_DMAC2_LOG`): CHCR ch1, D_STAT, INTC_STAT, VIF1 STAT.
pub static READS: [std::sync::atomic::AtomicU64; 4] = [
    std::sync::atomic::AtomicU64::new(0),
    std::sync::atomic::AtomicU64::new(0),
    std::sync::atomic::AtomicU64::new(0),
    std::sync::atomic::AtomicU64::new(0),
];
/// CHCR writes of channel 8 (all, starting or not).
pub static CH8_WRITES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
/// Last EE PC that read CHCR ch1 (diagnostic).
pub static LAST_PC_CHCR: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// Instrumentation of a register read (called by `Ctx::rw` if
/// `FFX_DMAC2_LOG`). Changes no behaviour.
#[inline]
pub(crate) fn note_read(key: u32, pc: u32) {
    use std::sync::atomic::Ordering::Relaxed;
    let i = match key {
        0x1000_9000 => 0,
        0x1000_e010 => 1,
        0x1000_f000 => 2,
        0x1000_3c00 => 3,
        _ => return,
    };
    READS[i].fetch_add(1, Relaxed);
    if i == 0 {
        LAST_PC_CHCR.store(pc, Relaxed);
    }
}

/// True if the diagnostic probe is active (keeps the counters above).
#[inline]
pub(crate) fn probe() -> bool {
    log_on()
}

impl Ctx {
    /// `D_CTRL.MFD == 2` : MFIFO vers VIF1.
    #[inline]
    pub(crate) fn mfifo(&self) -> bool {
        (self.io.get(&0x1000_e000).copied().unwrap_or(0) >> 2) & 3 == 2
    }

    /// Register of a channel (value as the game reads it).
    #[inline]
    pub(crate) fn dreg(&self, ch: usize, off: u32) -> u32 {
        self.io.get(&(BASE[ch] + off)).copied().unwrap_or(0)
    }

    #[inline]
    fn dset(&mut self, ch: usize, off: u32, v: u32) {
        self.io.insert(BASE[ch] + off, v);
    }

    /// Write to a DMA register. `a` is already aligned on 4. Returns `true` when
    /// the address belongs to the DMAC (global or channel registers).
    pub(crate) fn dma2_write(&mut self, a: u32, v: u32) -> bool {
        match a {
            0x1000_e000 => {
                // D_CTRL (MFD): logged when the ring is configured.
                self.dma2_lazy_flush();
                self.io.insert(a, v);
                if diag(&LOG_CTRL, 8) {
                    eprintln!(
                        "DMAC2 D_CTRL=0x{v:08x} mfd={} vbl={} str1={} wait_mfifo={} tadr1=0x{:08x} madr8=0x{:08x} pc=0x{:08x}",
                        (v >> 2) & 3,
                        self.vblank_frames,
                        self.dma.str[1] as u8,
                        self.dma.mfifo_waiting as u8,
                        self.dreg(1, 0x30),
                        self.dreg(8, 0x10),
                        self.pc
                    );
                }
                return true;
            }
            0x1000_e010 => {
                // D_STAT: the low 16 bits are cleared by the write, the high
                // 16 (CIM) toggle (dmac.cpp, hw.cpp).
                let st = self.io.get(&a).copied().unwrap_or(0);
                self.io.insert(a, (st & !(v & 0xffff)) ^ (v & 0xffff_0000));
                return true;
            }
            0x1000_e020 | 0x1000_e030 | 0x1000_e040 | 0x1000_e050 | 0x1000_e060 => {
                self.io.insert(a, v);
                if (a == 0x1000_e040 || a == 0x1000_e050) && diag(&LOG_RING, 8) {
                    let rbsr = self.io.get(&0x1000_e040).copied().unwrap_or(0);
                    let rbor = self.io.get(&0x1000_e050).copied().unwrap_or(0);
                    eprintln!(
                        "DMAC2 ring RBOR=0x{rbor:08x} RBSR=0x{rbsr:08x} (size {} bytes) vbl={}",
                        rbsr.wrapping_add(16),
                        self.vblank_frames
                    );
                }
                return true;
            }
            _ => {}
        }
        let Some(ch) = BASE.iter().position(|b| a >= *b && a < *b + 0x100) else {
            return false;
        };
        let off = a - BASE[ch];
        if ch == 1 {
            self.dma2_lazy_flush();
        }
        match off {
            0x00 => {
                if ch == 8 {
                    CH8_WRITES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                }
                let was = self.dma.str[ch];
                self.dma.str[ch] = v & 0x100 != 0;
                // The register read by the game carries STR unless it is masked.
                let stored = if hide_str() || str_zero() { v & !0x100 } else { v };
                self.dset(ch, 0, stored);
                if was && v & 0x100 != 0 && diag(&LOG_IGN, 100) {
                    eprintln!(
                        "DMAC2 start IGNORE ch{ch} (STR already armed) chcr=0x{v:08x} tadr=0x{:08x} madr=0x{:08x} \
                         qwc={} wait_mfifo={} pause={} mfifo={} vbl={} pc=0x{:08x}",
                        self.dreg(ch, 0x30),
                        self.dreg(ch, 0x10),
                        self.dreg(ch, 0x20),
                        self.dma.mfifo_waiting as u8,
                        self.dma.paused[ch] as u8,
                        self.mfifo() as u8,
                        self.vblank_frames,
                        self.pc
                    );
                }
                if !was && v & 0x100 != 0 {
                    self.dma2_start(ch);
                } else if was && v & 0x100 == 0 {
                    // The game cuts STR: the chain is abandoned.
                    self.dma.paused[ch] = false;
                    self.dma.pause_end[ch] = false;
                    if ch == 1 {
                        self.dma.mfifo_waiting = false;
                    }
                }
            }
            0x10 => self.dset(ch, 0x10, v),
            0x20 => self.dset(ch, 0x20, v & 0xffff),
            0x30 => self.dset(ch, 0x30, v),
            0x40 => self.dset(ch, 0x40, v),
            0x50 => self.dset(ch, 0x50, v),
            0x80 => self.dset(ch, 0x80, v & 0x3ff0),
            _ => {
                self.io.insert(a, v);
            }
        }
        true
    }

    /// Channel start (rising edge 0->1 of CHCR bit 8).
    fn dma2_start(&mut self, ch: usize) {
        self.dma.paused[ch] = false;
        self.dma.pause_end[ch] = false;
        let chcr = self.dreg(ch, 0);
        let mode = (chcr >> 2) & 3;
        if diag(&LOG_START, 40) {
            eprintln!(
                "DMAC2 start ch{ch} chcr=0x{chcr:08x} mode={mode} madr=0x{:08x} qwc={} \
                 tadr=0x{:08x} sadr=0x{:04x} mfifo={} vbl={}",
                self.dreg(ch, 0x10),
                self.dreg(ch, 0x20),
                self.dreg(ch, 0x30),
                self.dreg(ch, 0x80),
                self.mfifo() as u8,
                self.vblank_frames
            );
        }
        // FFX_RENDER_MAP: each GIF transfer (channel 2) is logged with
        // its EE caller (render map; no effect without the variable).
        if ch == 2 && crate::rendermap::active() {
            crate::rendermap::gif2_start(
                self,
                chcr,
                self.dreg(ch, 0x30),
                self.dreg(ch, 0x10),
                self.dreg(ch, 0x20),
            );
        }
        // dma1b: A/B — VIF1 delivery by the old path (the whole block at
        // once) while keeping the state machine faithful for the registers.
        if ch == 1 && (old_delivery() || old_delivery_part(self.mfifo())) {
            self.vif1_dma();
            // 07/12: without a transfer end, STR stayed armed and every next start of
            // channel 1 was ignored (VU1 nearly stopped).
            // The old path ended the channel at once.
            if old_delivery_part(self.mfifo()) || std::env::var_os("FFX_DMAC2_OLDDELIVERY_END").is_some() {
                self.dma2_finish(1);
            }
            return;
        }
        // A/B (07/12, black screen on loading): channels 9 (toSPR) and 2 (GIF)
        // via the old path. `FFX_DMAC2_CH9OFF=1`: toSPR ignored like
        // the default old path (FFX_SPR_DMA absent); `FFX_DMAC2_CH2OLD=1`:
        // GIF via `gif_dma()`. Diagnostic only (default unchanged).
        if ch == 9 && ch9_off() {
            let c = self.dreg(9, 0);
            self.dma.str[9] = false;
            self.dset(9, 0, c & !0x100);
            return;
        }
        if ch == 2 && ch2_old() {
            self.gif_dma();
            let c = self.dreg(2, 0);
            self.dma.str[2] = false;
            self.dset(2, 0, c & !0x100);
            return;
        }
        match ch {
            // Unemulated channels (SIF, IPU): ended immediately, without raising
            // D_STAT (they never happened).
            3..=7 => {
                let c = self.dreg(ch, 0);
                self.dma.str[ch] = false;
                self.dset(ch, 0, c & !0x100);
                self.dset(ch, 0x20, 0);
            }
            8 => {
                if mode == 1 {
                    self.dma2_from_spr_chain();
                } else {
                    self.dma2_normal(8);
                }
            }
            _ => {
                if mode == 1 {
                    self.dma2_chain(ch);
                } else {
                    self.dma2_normal(ch);
                }
            }
        }
    }

    /// dma1b: batched delivery of the VIF1 words accumulated during the chain.
    fn vif1_flush_batch(&mut self) {
        if !self.dma.batch.is_empty() {
            let w = std::mem::take(&mut self.dma.batch);
            self.vif1_push(w);
        }
    }

    /// End of transfer: STR drops, D_STAT carries the channel bit, and an end
    /// of channel 8 restarts channel 1 if it was waiting for the MFIFO ring.
    fn dma2_finish(&mut self, ch: usize) {
        self.vif1_flush_batch();
        let chcr = self.dreg(ch, 0);
        self.dma.str[ch] = false;
        self.dset(ch, 0, chcr & !0x100);
        self.dma.paused[ch] = false;
        self.dma.pause_end[ch] = false;
        // Native engine: what channel 8 just added to the ring is treated as read.
        if ch == 8 && crate::active_engine() && self.mfifo() { self.dset(1, 0x30, self.dreg(8, 0x10)); }
        let st = self.io.get(&0x1000_e010).copied().unwrap_or(0);
        if dstat_visible() {
            self.io.insert(0x1000_e010, st | (1 << ch));
            self.dma.intc |= 1 << 9;
        }
        if diag(&LOG_END, 40) {
            eprintln!(
                "DMAC2 fin ch{ch} madr=0x{:08x} tadr=0x{:08x} dstat=0x{:08x} vbl={}",
                self.dreg(ch, 0x10),
                self.dreg(ch, 0x30),
                st,
                self.vblank_frames
            );
        }
        if ch == 8 && self.dma.mfifo_waiting {
            if self.dma.str[1] && !self.dma.paused[1] {
                if lazy() && !self.mf_ring_ready() {
                    // Deferred read: the end of the frame's list is not
                    // yet in the ring; the REF buffers it designates
                    // may still be filled by the game.
                    self.dma.mf_lazy = true;
                    return;
                }
                self.dma.mf_lazy = false;
                self.dma.mfifo_waiting = false;
                self.dma2_chain(1);
            }
        }
    }

    /// `FFX_DMAC2_LAZY=1`: restarts the deferred channel 1 (VBlank, D_CTRL, CHCR).
    pub(crate) fn dma2_lazy_flush(&mut self) {
        if !self.dma.mf_lazy {
            return;
        }
        self.dma.mf_lazy = false;
        if self.dma.mfifo_waiting && self.dma.str[1] && !self.dma.paused[1] && self.mfifo() {
            self.dma.mfifo_waiting = false;
            self.dma2_chain(1);
        }
    }

    /// The MFIFO ring holds the end of channel 1's chain (END/REFE tag,
    /// or a NEXT/CALL/RET jump not followed here), or is more than half
    /// full: it must be consumed now.
    fn mf_ring_ready(&self) -> bool {
        let (rbor, rbsr) = self.ring_value();
        let ring = |a: u32| rbor | (a & rbsr);
        let m8 = ring(self.dreg(8, 0x10));
        let mut t = ring(self.dreg(1, 0x30));
        let used = m8.wrapping_sub(t) & rbsr;
        if used > rbsr / 2 {
            return true;
        }
        for _ in 0..200_000u32 {
            if t == m8 {
                return false;
            }
            let lo = self.rq(t) as u64;
            let qwc = (lo & 0xffff) as u32;
            match (lo >> 28) & 7 {
                0 | 7 | 2 | 5 | 6 => return true,
                1 => t = ring(t.wrapping_add(16 + qwc * 16)),
                _ => t = ring(t.wrapping_add(16)),
            }
        }
        true
    }

    /// `FBRST.STC`: resume the DMA where it had stopped.
    pub(crate) fn dma2_resume(&mut self, ch: usize) {
        if !self.dma.paused[ch] {
            return;
        }
        self.dma.paused[ch] = false;
        if diag(&LOG_STC, 40) {
            eprintln!(
                "DMAC2 resume ch{ch} tadr=0x{:08x} madr=0x{:08x} vbl={}",
                self.dreg(ch, 0x30),
                self.dreg(ch, 0x10),
                self.vblank_frames
            );
        }
        if self.dma.pause_end[ch] || (self.dreg(ch, 0) >> 2) & 3 != 1 {
            self.dset(ch, 0x20, 0);
            self.dma2_finish(ch);
            return;
        }
        self.dma2_chain(ch);
    }

    /// DMA address -> memory address (bit 31 selects the scratchpad).
    #[inline]
    fn dma2_addr(a: u32) -> u32 {
        if a & 0x8000_0000 != 0 {
            0x7000_0000 | (a & 0x3fff)
        } else {
            a
        }
    }

    /// FFX_EE4: (RBOR, RBSR) of the MFIFO ring, read once for a whole
    /// loop (they do not change during a transfer) instead of 2 hash-table lookups
    /// per address.
    #[inline]
    fn ring_value(&self) -> (u32, u32) {
        (
            self.io.get(&0x1000_e050).copied().unwrap_or(0),
            self.io.get(&0x1000_e040).copied().unwrap_or(0),
        )
    }

    /// MFIFO ring: `RBOR | (a & RBSR)`.
    #[inline]
    fn ring(&self, a: u32) -> u32 {
        let rbor = self.io.get(&0x1000_e050).copied().unwrap_or(0);
        let rbsr = self.io.get(&0x1000_e040).copied().unwrap_or(0);
        rbor | (a & rbsr)
    }

    /// `chain_ends_after_current` (`dmac.cpp:220-224`): the tag described by CHCR
    /// ends the chain (ENDE/END, or TIE armed and IRQ in the tag).
    #[inline]
    fn chain_ends(chcr: u32) -> bool {
        let id = (chcr >> 28) & 7;
        id == 0 || id == 7 || (chcr & 0x80 != 0 && chcr & 0x8000_0000 != 0)
    }

    /// `tag_data_in_ring` (`dmac.cpp:44-47`): CNT/END read their data from
    /// the MFIFO ring (other tags point outside the ring).
    #[inline]
    fn tag_data_in_ring(chcr: u32) -> bool {
        let id = (chcr >> 28) & 7;
        id == 1 || id == 7
    }

    /// FFX_EE5: appends `bytes_value` (length a multiple of 16) to `batch_value` as
    /// `u32` little-endian words, in one memory copy instead of a word-by-word conversion
    /// (`chunks_exact` + `from_le_bytes`, costs `extend_trusted`).
    /// On a little-endian host the in-memory layout of the words is that of the
    /// bytes; on a big-endian host the conversion is kept.
    #[inline]
    pub(crate) fn add_bytes_in_words(batch_value: &mut Vec<u32>, bytes_value: &[u8]) {
        let words_value = bytes_value.len() / 4;
        if cfg!(target_endian = "little") {
            batch_value.reserve(words_value);
            let start_data = batch_value.len();
            // SAFETY: `reserve` guarantees room for `words_value` u32 after `start_data`;
            // the `words_value * 4` copied bytes initialize exactly those words.
            unsafe {
                std::ptr::copy_nonoverlapping(
                    bytes_value.as_ptr(),
                    batch_value.as_mut_ptr().add(start_data) as *mut u8,
                    words_value * 4,
                );
                batch_value.set_len(start_data + words_value);
            }
        } else {
            batch_value.extend(bytes_value.chunks_exact(4).map(|m| u32::from_le_bytes([m[0], m[1], m[2], m[3]])));
        }
    }

    /// Delivers a tag's data to the channel's device.
    fn dma2_deliver(&mut self, ch: usize, addr: u32, qwc: u32) {
        if qwc == 0 {
            return;
        }
        match ch {
            0 => {
                // VIF0 not emulated (no transfer observed in FFX): nothing is
                // pushed, but the chain's progress remains faithful.
            }
            1 if batch() && crate::oee_on() => {
                // o_ee: words written directly into the batch (no temporary Vec).
                let start_data = self.dma.batch.len();
                let mut batch_value = std::mem::take(&mut self.dma.batch);
                batch_value.reserve(qwc as usize * 4);
                // FFX_EE3: a slice of bytes converted to words (same
                // little-endian order as the split of each quadword).
                let slice_value = if crate::ee3_active() {
                    self.slice_qw(Self::dma2_addr(addr), qwc as usize)
                } else {
                    None
                };
                if let Some(bytes_value) = slice_value {
                    if crate::ee5_active() {
                        Self::add_bytes_in_words(&mut batch_value, bytes_value);
                    } else {
                        batch_value.extend(
                            bytes_value
                                .chunks_exact(4)
                                .map(|m| u32::from_le_bytes([m[0], m[1], m[2], m[3]])),
                        );
                    }
                } else {
                    self.rq_each(Self::dma2_addr(addr), qwc as usize, |q| {
                        for k in 0..4 {
                            batch_value.push((q >> (32 * k)) as u32);
                        }
                    });
                }
                self.dma.shadow.push(&batch_value[start_data..]);
                crate::mattrace::seg_note(0, qwc as usize * 4, addr);
                self.dma.batch = batch_value;
            }
            1 => {
                let mut words: Vec<u32> = Vec::with_capacity(qwc as usize * 4);
                let scan = log_on();
                let mut qs: Vec<u128> = Vec::new();
                self.rq_each(Self::dma2_addr(addr), qwc as usize, |q| {
                    if scan {
                        qs.push(q);
                    }
                    for k in 0..4 {
                        words.push((q >> (32 * k)) as u32);
                    }
                });
                if scan {
                    frame_scan(&qs, 1, addr, self.vblank_frames as u64, self.pc);
                }
                // VIF shadow first (stop / STAT), then the real decoder.
                self.dma.shadow.push(&words);
                crate::mattrace::seg_note(0, qwc as usize * 4, addr);
                if ch == 1 && batch() {
                    self.dma.batch.extend(words);
                } else {
                    self.vif1_push(words);
                }
            }
            // Native engine: textures and drawings come from the ISO, nobody reads the packet.
            2 if crate::active_engine() => {}
            2 => {
                let mut qw: Vec<u128> = Vec::with_capacity(qwc as usize);
                self.rq_each(Self::dma2_addr(addr), qwc as usize, |q| qw.push(q));
                frame_scan(&qw, 2, addr, self.vblank_frames as u64, self.pc);
                trx_src_note(&qw, addr, self.vblank_frames as u64, self.pc);
                crate::gs::funnel_recv(3);
                self.gs_feed(qw, 3);
            }
            9 => {
                let mut sadr = self.dreg(9, 0x80) & 0x3ff0;
                for k in 0..qwc as usize {
                    let q = self.rq(Self::dma2_addr(addr).wrapping_add((16 * k) as u32));
                    self.wq(0x7000_0000 | sadr, q);
                    sadr = (sadr + 16) & 0x3ff0;
                }
                self.dset(9, 0x80, sadr);
            }
            _ => {}
        }
    }

    /// Delivery into the MFIFO ring (`deliver_ring`): the payload may
    /// overlap the end of the ring.
    fn dma2_deliver_ring(&mut self, ch: usize, addr: u32, mut qwc: u32) {
        let rbsr = self.io.get(&0x1000_e040).copied().unwrap_or(0);
        let mut a = self.ring(addr);
        while qwc > 0 {
            let room = ((rbsr - (a & rbsr)) >> 4) + 1;
            let n = qwc.min(room);
            self.dma2_deliver(ch, a, n);
            a = self.ring(a.wrapping_add(n * 16));
            qwc -= n;
        }
    }

    /// Native engine: nobody reads the game's display lists, nor those of VIF1 (channel 1) or GIF
    /// (channel 2). The send ends at once and the ring is returned empty; a malformed list can no longer block
    /// the game (Sg_MFIFOSync).
    fn sending_without_reader(&mut self, ch: usize) {
        self.dset(ch, 0x20, 0);
        if ch == 1 {
            self.dma.mfifo_waiting = false;
            if self.mfifo() { self.dset(1, 0x30, self.dreg(8, 0x10)); }
        }
        self.dma2_finish(ch);
    }

    /// Normal mode (no chain): a single MADR/QWC block.
    fn dma2_normal(&mut self, ch: usize) {
        let _p = crate::prof::span(crate::prof::DMA);
        if matches!(ch, 1 | 2) && crate::active_engine() { return self.sending_without_reader(ch); }
        let qwc = self.dreg(ch, 0x20);
        let madr = self.dreg(ch, 0x10);
        if ch == 8 {
            self.dma2_spr_to_ram(qwc);
            let madr = if self.mfifo() {
                self.ring(madr.wrapping_add(qwc * 16))
            } else {
                madr.wrapping_add(qwc * 16)
            };
            self.dset(8, 0x10, madr);
            self.dset(8, 0x20, 0);
            self.dma2_finish(8);
            return;
        }
        let mf = ch == 1 && self.mfifo();
        if mf {
            self.dma2_deliver_ring(ch, madr, qwc);
        } else {
            self.dma2_deliver(ch, madr, qwc);
        }
        self.dset(ch, 0x10, madr.wrapping_add(qwc * 16));
        self.dset(ch, 0x20, 0);
        if (ch == 0 || ch == 1) && self.dma.shadow.stalled {
            self.dma.paused[ch] = true;
            self.dma.pause_end[ch] = true;
            self.dma.intc |= 1 << (4 + ch); // INTC 4 = VIF0, 5 = VIF1
            self.vif1_flush_batch();
            return;
        }
        self.dma2_finish(ch);
    }

    /// Scratchpad -> RDRAM (channel 8), in the ring if MFIFO.
    fn dma2_spr_to_ram(&mut self, qwc: u32) {
        self.dma2_spr_to_ram_mode(qwc, crate::ee3_active());
    }

    /// FFX_EE3: fromSPR copy of a block of `qwc` quadwords. Outside MFIFO and without
    /// probe, when source (scratchpad, without fallback) and destination are disjoint
    /// RDRAM ranges, a single memory copy replaces `qwc` rq/wq pairs.
    /// Returns `true` if the block copy took place (MADR/SADR updated as the loop does).
    fn spr_to_ram_block(&mut self, qwc: u32, sadr: u32, madr: u32) -> bool {
        if !self.spr_to_ram_block_possible(qwc, sadr, madr) {
            return false;
        }
        let src = (sadr & !0xF) as usize;
        let dst = (madr & !0xF) as usize;
        let n = qwc as usize;
        self.ram.copy_within(src..src + 16 * n, dst);
        true
    }

    /// Conditions of `spr_to_ram_block`, without copying anything: source range in the
    /// scratchpad (without fallback), source/destination ranges in fast RDRAM
    /// and disjoint, no probe.
    fn spr_to_ram_block_possible(&self, qwc: u32, sadr: u32, madr: u32) -> bool {
        if qwc == 0 || sadr + 16 * qwc > 0x4000 || log_on() {
            return false;
        }
        let n = qwc as usize;
        let src = (sadr & !0xF) as usize;
        let dst = (madr & !0xF) as usize;
        let lim = self.mem_fast_lim as usize;
        if self_spr_sep() || src + 16 * (n - 1) >= lim || dst + 16 * (n - 1) >= lim {
            return false;
        }
        let (src_end, dst_end) = (src + 16 * n, dst + 16 * n);
        // overlap: we keep the quadword-by-quadword semantics
        !(dst < src_end && src < dst_end)
    }

    /// FFX_EE5: fromSPR copy outside MFIFO whose source crosses the end of the
    /// scratchpad (SADR wraps from 0x4000 to 0). Same result as the loop:
    /// two block copies, `[sadr, 0x4000)` then `[0, rest)` to the rest of the
    /// destination. Returns `true` (and updates SADR) only if BOTH
    /// pieces can be block-copied; otherwise nothing is modified.
    fn spr_to_ram_wrap(&mut self, qwc: u32, sadr: u32, madr: u32) -> bool {
        let before_value = (0x4000 - sadr) >> 4;
        if qwc <= before_value || before_value == 0 {
            return false;
        }
        let after = qwc - before_value;
        let madr2 = madr.wrapping_add(16 * before_value);
        if madr2 < madr
            || !self.spr_to_ram_block_possible(before_value, sadr, madr)
            || !self.spr_to_ram_block_possible(after, 0, madr2)
        {
            return false;
        }
        // The second piece must not overwrite the source of the first either
        // (the loop reads the source of the first before writing the second).
        let (s1, f1) = ((sadr & !0xF) as usize, (sadr & !0xF) as usize + 16 * before_value as usize);
        let d2 = (madr2 & !0xF) as usize;
        if d2 < f1 && s1 < d2 + 16 * after as usize {
            return false;
        }
        self.spr_to_ram_block(before_value, sadr, madr);
        self.spr_to_ram_block(after, 0, madr2);
        self.dset(8, 0x80, (16 * after) & 0x3ff0);
        true
    }

    /// FFX_EE4: fromSPR copy of `qwc` quadwords to the MFIFO ring, in slices.
    /// Role: same result as the quadword-by-quadword loop (`dst = ring(madr)`,
    /// SADR wraps at 0x4000); each slice stops at the end of the ring or of the
    /// scratchpad, so its addresses are contiguous and copied as one block when
    /// `spr_to_ram_block` allows it (otherwise quadword by quadword).
    /// Inputs: `sadr`/`madr` (input and output, final MADR = ring(madr + 16 qwc)).
    fn spr_to_ring_slices(&mut self, qwc: u32, sadr: &mut u32, madr: &mut u32) {
        let (rbor, rbsr) = self.ring_value();
        let ring = |a: u32| rbor | (a & rbsr);
        let mut remaining = qwc;
        while remaining > 0 {
            let dst = ring(*madr);
            let place_ring = (rbsr.wrapping_sub(dst & rbsr) >> 4).wrapping_add(1);
            let place_spr = (0x4000 - *sadr) >> 4;
            let n = remaining.min(place_ring).min(place_spr).max(1);
            if !(n > 1 && self.spr_to_ram_block(n, *sadr, dst)) {
                for k in 0..n {
                    let v = self.rq((*sadr + 16 * k) & 0x3ff0);
                    self.wq(ring(madr.wrapping_add(16 * k)), v);
                }
            }
            *madr = ring(madr.wrapping_add(16 * n));
            *sadr = (*sadr + 16 * n) & 0x3ff0;
            remaining -= n;
        }
    }

    fn dma2_spr_to_ram_mode(&mut self, qwc: u32, fast: bool) {
        let mf = self.mfifo();
        if fast && !mf {
            let sadr = self.dreg(8, 0x80) & 0x3ff0;
            let madr = self.dreg(8, 0x10);
            if self.spr_to_ram_block(qwc, sadr, madr) {
                self.dset(8, 0x80, (sadr + 16 * qwc) & 0x3ff0);
                return;
            }
            if crate::ee5_active() && self.spr_to_ram_wrap(qwc, sadr, madr) {
                return;
            }
        }
        let mut sadr = self.dreg(8, 0x80) & 0x3ff0;
        let mut madr = self.dreg(8, 0x10);
        if fast && mf && crate::ee4_active() && !log_on() && !self_spr_sep() {
            self.spr_to_ring_slices(qwc, &mut sadr, &mut madr);
            self.dset(8, 0x80, sadr);
            return;
        }
        let sp = |a: u32| {
            if self_spr_sep() {
                0x7000_0000 | a
            } else {
                a
            }
        };
        let scan = log_on();
        let mut qs: Vec<u128> = Vec::new();
        let madr_0 = if mf { self.ring(madr) } else { madr };
        for _ in 0..qwc {
            let v = self.rq(sp(sadr));
            if scan {
                qs.push(v);
            }
            let dst = if mf { self.ring(madr) } else { madr };
            self.wq(dst, v);
            self.ramwatch(dst, 16, &v.to_le_bytes());
            madr = if mf {
                self.ring(madr.wrapping_add(16))
            } else {
                madr.wrapping_add(16)
            };
            sadr = (sadr + 16) & 0x3ff0;
        }
        if scan {
            frame_scan(&qs, 8, madr_0, self.vblank_frames as u64, self.pc);
        }
        self.dset(8, 0x80, sadr);
        if diag(&LOG_SPR, 30) && qwc > 0 {
            eprintln!(
                "DMAC2 ch8 fromSPR qwc={qwc} -> madr=0x{madr:08x} mfifo={} vbl={}",
                mf as u8, self.vblank_frames
            );
        }
    }

    /// Channel 8 in chain mode: the tags are read from the scratchpad at SADR.
    fn dma2_from_spr_chain(&mut self) {
        let tie = self.dreg(8, 0) & 0x80 != 0;
        let mut sadr = self.dreg(8, 0x80) & 0x3ff0;
        let mut madr = self.dreg(8, 0x10);
        let mut end = false;
        for _ in 0..1_000_000u32 {
            let tag = self.rq(0x7000_0000 | sadr);
            // The tag is 16 bytes: the tag's data follows in the SPR
            // (fromSPR chain reads its source sequentially).
            sadr = (sadr + 16) & 0x3ff0;
            self.dset(8, 0x80, sadr);
            let lo = tag as u64;
            let qwc = (lo & 0xffff) as u32;
            let id = (lo >> 28) & 7;
            let irq = (lo >> 31) & 1 != 0;
            madr = ((lo >> 32) as u32) & 0x7fff_fff0;
            self.dset(8, 0x10, madr);
            self.dma2_spr_to_ram(qwc);
            madr = if self.mfifo() {
                self.ring(madr.wrapping_add(qwc * 16))
            } else {
                madr.wrapping_add(qwc * 16)
            };
            self.dset(8, 0x10, madr);
            sadr = self.dreg(8, 0x80) & 0x3ff0;
            end = id == 7 || (tie && irq);
            let _ = madr;
            if end {
                break;
            }
        }
        self.dset(8, 0x80, sadr);
        self.dset(8, 0x20, 0);
        self.dma2_finish(8);
    }

    /// DMA chain: tags consumed one by one, MADR/TADR/QWC/ASR as the hardware does.
    fn dma2_chain(&mut self, ch: usize) {
        let _p = crate::prof::span(crate::prof::DMA);
        if matches!(ch, 1 | 2) && crate::active_engine() { return self.sending_without_reader(ch); }
        let mf = ch == 1 && self.mfifo();
        // QWC block already armed (`dmac.cpp:229-247`): the game may write STR with
        // a non-zero QWC (tail transfer, resume after STC, CHCR rewritten).
        // The reference delivers it before entering the tag loop.
        let qwc0 = self.dreg(ch, 0x20);
        if qwc0 != 0 && pre_block() {
            let chcr = self.dreg(ch, 0);
            let end = Self::chain_ends(chcr);
            let madr = self.dreg(ch, 0x10);
            if mf && Self::tag_data_in_ring(chcr) {
                self.dma2_deliver_ring(ch, madr, qwc0);
                self.dset(ch, 0x10, self.ring(madr.wrapping_add(qwc0 * 16)));
            } else {
                self.dma2_deliver(ch, madr, qwc0);
                self.dset(ch, 0x10, madr.wrapping_add(qwc0 * 16));
            }
            self.dset(ch, 0x20, 0);
            if (ch == 0 || ch == 1) && self.dma.shadow.stalled {
                self.dma.paused[ch] = true;
                self.dma.pause_end[ch] = end;
                self.dma.intc |= 1 << (4 + ch);
                self.vif1_flush_batch();
                return;
            }
            if end {
                self.dma2_finish(ch);
                return;
            }
        }
        let mut guard = 0u32;
        loop {
            guard += 1;
            if guard > 4_000_000 {
                if diag(&LOG_END, 40) {
                    eprintln!("DMAC2 ch{ch} guard hit (cyclic chain?)");
                }
                break;
            }
            let chcr = self.dreg(ch, 0);
            if !self.dma.str[ch] {
                return; // the game cut STR during the transfer
            }
            // MFIFO: TADR caught up with the channel 8 write -> we wait.
            if mf && self.ring(self.dreg(ch, 0x30)) == self.ring(self.dreg(8, 0x10)) {
                self.dma.mfifo_waiting = true;
                // Hardware/PCSX2: the empty ring raises D_STAT.MFIFO_EMPTY (bit 14); the IRQ
                // fires if the mask (bit 30) is armed. Test (07/12): FFX_DMAC2_MFEMPTY=1.
                if flag_freeze!("MFEMPTY") {
                    let st = self.io.get(&0x1000_e010).copied().unwrap_or(0);
                    if st & (1 << 14) == 0 {
                        self.io.insert(0x1000_e010, st | (1 << 14));
                        if st & (1 << 30) != 0 {
                            self.dma.intc |= 1 << 9;
                        }
                    }
                }
                if diag(&LOG_WAIT, 40) {
                    eprintln!(
                        "DMAC2 ch1 waits for the ring: tadr=0x{:08x} madr8=0x{:08x} vbl={}",
                        self.dreg(ch, 0x30),
                        self.dreg(8, 0x10),
                        self.vblank_frames
                    );
                }
                return;
            }
            let tte = chcr & 0x40 != 0;
            let tie = chcr & 0x80 != 0;
            let t = self.dreg(ch, 0x30);
            let at = if mf { self.ring(t) } else { Self::dma2_addr(t) };
            let tag = self.rq(at);
            let lo = tag as u64;
            let qwc = (lo & 0xffff) as u32;
            let id = ((lo >> 28) & 7) as u32;
            let irq = (lo >> 31) & 1 != 0;
            let addr = ((lo >> 32) as u32) & 0x7fff_fff0;
            let addr_full = addr | (((lo >> 63) as u32) << 31);
            // MFIFO: VIF1 never reads beyond the write pointer of
            // channel 8. A CNT/END tag whose payload is not yet
            // entirely in the ring (channel 8 copies the tag in one
            // transfer and the end of the data in the next) waits: otherwise
            // we read the remains of the previous lap of the ring and TADR
            // went past MADR8, so the equality above no longer held
            // the channel (old packets replayed, FRAME fbp 0 instead of 0x68 when
            // loading a save). Same rule as the old `mfifo_drain`.
            // `FFX_DMAC2_MFDATA=0` restores the old behaviour.
            if mf && mf_data_wait() {
                let rbsr = self.io.get(&0x1000_e040).copied().unwrap_or(0);
                let avail = self.ring(self.dreg(8, 0x10)).wrapping_sub(self.ring(t)) & rbsr;
                let need = if id == 1 || id == 7 { 16 + qwc * 16 } else { 16 };
                if avail < need {
                    self.dma.mfifo_waiting = true;
                    MF_PARTIAL.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    if diag(&LOG_WAIT, 40) {
                        eprintln!(
                            "DMAC2 ch1 waits for tag data: tadr=0x{t:08x} id={id} qwc={qwc} \
                             avail={avail} vbl={}",
                            self.vblank_frames
                        );
                    }
                    return;
                }
            }
            // `dmac.cpp:257`: CHCR[31:16] is replaced by bits 16-31 of
            // word 0 of the tag (ID, IRQ, TTE on the tag side); the low part of CHCR (STR, TIE,
            // ASP) stays the one written by the game.
            if chcr_tag() {
                self.dset(ch, 0, (chcr & 0xffff) | (((lo >> 16) as u32) << 16));
            }
            // TTE: words 2 and 3 of the tag pushed as two VIF commands, the
            // low half of the tag being read as a NOP (dmac.cpp).
            if tte && (ch == 0 || ch == 1) {
                let hi = (tag >> 64) as u64;
                let w4 = [0u32, 0, hi as u32, (hi >> 32) as u32];
                let w: &[u32] = if tte4() { &w4[..] } else { &w4[2..] };
                self.dma.shadow.push(w);
                if batch() {
                    self.dma.batch.extend_from_slice(w);
                } else {
                    self.vif1_push_words(w);
                }
            }
            // (data source, next TADR, end of chain)
            let mut src = t.wrapping_add(16);
            let mut next: Option<u32> = None;
            let mut end = false;
            match id {
                0 => {
                    // REFE: data at ADDR, next tag = tag+16, then end.
                    src = addr_full;
                    next = Some(t.wrapping_add(16));
                    end = true;
                }
                1 => {
                    // CNT: data inline.
                    next = Some(t.wrapping_add(16 + qwc * 16));
                }
                2 => {
                    // NEXT: data inline, jump to ADDR.
                    next = Some(addr_full);
                }
                3 | 4 => {
                    // REF / REFS: data at ADDR.
                    src = addr_full;
                    next = Some(t.wrapping_add(16));
                }
                5 => {
                    // CALL: pushes the return address into ASR[asp].
                    let asp = (chcr >> 4) & 3;
                    if asp < 2 {
                        self.dset(ch, 0x40 + 0x10 * asp, t.wrapping_add(16 + qwc * 16));
                    }
                    self.dset(ch, 0, (chcr & !0x30) | (asp.saturating_add(1).min(2) << 4));
                    next = Some(addr_full);
                }
                6 => {
                    // RET: pops ASR[asp-1]; empty stack = end of chain.
                    let asp = (chcr >> 4) & 3;
                    if asp > 0 {
                        let a = self.dreg(ch, 0x40 + 0x10 * (asp - 1));
                        self.dset(ch, 0, (chcr & !0x30) | ((asp - 1) << 4));
                        next = Some(a);
                    } else {
                        end = true;
                    }
                }
                7 => {
                    // END: end of chain, TADR stays on the tag (dmac.cpp).
                    next = Some(t);
                    end = true;
                }
                _ => end = true,
            }
            // MFIFO: data and TADR stay in the ring for CNT/END.
            if mf {
                if id == 1 || id == 7 {
                    src = self.ring(src);
                    if id == 1 {
                        next = Some(src.wrapping_add(qwc * 16));
                    }
                }
                if let Some(n) = next {
                    next = Some(self.ring(n));
                }
                self.dset(ch, 0x30, next.unwrap_or(self.ring(t)));
            } else if let Some(n) = next {
                self.dset(ch, 0x30, n);
            }
            self.dset(ch, 0x10, src);
            if diag(&LOG_TAG, 200) {
                eprintln!(
                    "DMAC2 ch{ch} tag t=0x{t:08x} id={id} qwc={qwc} irq={} addr=0x{addr_full:08x} \
                     src=0x{src:08x} next=0x{:08x} end={}",
                    self.dreg(ch, 0x30),
                    irq as u8,
                    end as u8
                );
            }
            if mf && (id == 1 || id == 7) {
                self.dma2_deliver_ring(ch, src, qwc);
                self.dset(ch, 0x10, self.ring(src.wrapping_add(qwc * 16)));
            } else {
                self.dma2_deliver(ch, src, qwc);
                self.dset(ch, 0x10, src.wrapping_add(qwc * 16));
            }
            self.dset(ch, 0x20, 0);
            // VIF stop (bit i): the DMA stops; resume follows STC.
            if (ch == 0 || ch == 1) && self.dma.shadow.stalled {
                self.dma.paused[ch] = true;
                self.dma.pause_end[ch] = end || (tie && irq);
                self.dma.intc |= 1 << (4 + ch); // INTC 4 = VIF0, 5 = VIF1
                if diag(&LOG_STALL, 40) {
                    eprintln!(
                        "DMAC2 VIF1 stop (bit i) word=0x{:08x} ch{ch} tadr=0x{:08x} vbl={}",
                        self.dma.shadow.word_stop,
                        self.dreg(ch, 0x30),
                        self.vblank_frames
                    );
                }
                self.vif1_flush_batch();
                return;
            }
            if end || (tie && irq) {
                break;
            }
        }
        self.dset(ch, 0x20, 0);
        self.dma2_finish(ch);
    }

    /// Read of a VIF1 register by the game: STAT carries the stop bits.
    #[inline]
    pub(crate) fn vif1_stat(&self) -> u32 {
        if stat_visible() { self.dma.shadow.stat } else { 0 }
    }

    /// Called at each VBlank: safety net for a "bit i" stop that the
    /// game does not raise. The HLE kernel does not deliver the VIF1 interrupt (INTC 5)
    /// to the game's handlers; on hardware it is what triggers
    /// the write of `FBRST.STC`. Without this event, STC is forced after
    /// `FFX_VIF1_STC_VBL` frames (default 2; 0 = never, strict behaviour).
    pub(crate) fn dma2_vbl(&mut self) {
        VBL_NOW.store(self.vblank_frames as u64, std::sync::atomic::Ordering::Relaxed);
        self.dma2_lazy_flush();
        if log_on() && self.vblank_frames % 100 == 0 {
            use std::sync::atomic::Ordering::Relaxed;
            eprintln!(
                "DMAC2-READ vbl={} ch1_chcr={} dstat={} intc={} vif1stat={} ch8_writes={} \
                 last_read_chcr=0x{:08x} str1={} tadr1=0x{:08x} madr8=0x{:08x} mf_partial={}",
                self.vblank_frames,
                READS[0].load(Relaxed),
                READS[1].load(Relaxed),
                READS[2].load(Relaxed),
                READS[3].load(Relaxed),
                CH8_WRITES.load(Relaxed),
                LAST_PC_CHCR.load(Relaxed),
                self.dma.str[1] as u8,
                self.dreg(1, 0x30),
                self.dreg(8, 0x10),
                MF_PARTIAL.load(Relaxed),
            );
        }
        let threshold = stc_vbl();
        if threshold == 0 || !self.dma.paused[1] || self.dma.pause_end[1] {
            self.dma.pause_vbl = 0;
            return;
        }
        self.dma.pause_vbl += 1;
        if self.dma.pause_vbl >= threshold {
            if diag(&LOG_STC, 40) {
                eprintln!(
                    "DMAC2 STC forced ({} frames without the game's STC) vbl={}",
                    self.dma.pause_vbl, self.vblank_frames
                );
            }
            self.dma.pause_vbl = 0;
            self.dma2_stc();
        }
    }

    /// `FBRST.STC` (bit 3): the VIF resumes, then the DMA where it had stopped.
    pub(crate) fn dma2_stc(&mut self) {
        self.dma.shadow.stc();
        self.vif1_stc();
        if diag(&LOG_STC, 40) {
            eprintln!("DMAC2 STC vbl={} paused1={}", self.vblank_frames, self.dma.paused[1] as u8);
        }
        self.dma2_resume(1);
    }
}

/// `FFX_VIF1_STC_VBL`: wait frames before forcing an STC (default 2, 0 =
/// never).
fn stc_vbl() -> u32 {
    static A: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
    *A.get_or_init(|| {
        std::env::var("FFX_VIF1_STC_VBL")
            .ok()
            .and_then(|v| v.trim().parse().ok())
            .unwrap_or(2)
    })
}

/// `FFX_DMAC2_PRE=0`: do not consume the armed `QWC` block before the tag
/// loop (behaviour of resume 3). Default: enabled (`dmac.cpp:229-247`).
fn pre_block() -> bool {
    static A: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *A.get_or_init(|| std::env::var("FFX_DMAC2_PRE").map(|v| v != "0").unwrap_or(true))
}

/// `FFX_DMAC2_CHCRTAG=0`: do not copy CHCR[31:16] back from word 0 of the tag
/// (behaviour of resume 3). Default: enabled (`dmac.cpp:257`).
fn chcr_tag() -> bool {
    static A: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *A.get_or_init(|| {
        std::env::var("FFX_DMAC2_CHCRTAG")
            .map(|v| v != "0")
            .unwrap_or(true)
    })
}

/// `FFX_DMAC2_MFDATA=0`: in MFIFO, do not wait for the payload of a
/// CNT/END tag to be fully copied into the ring (previous behaviour).
fn mf_data_wait() -> bool {
    static A: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *A.get_or_init(|| std::env::var("FFX_DMAC2_MFDATA").map(|v| v != "0").unwrap_or(true))
}

/// `FFX_DMAC2_LAZY=1`: in MFIFO, channel 1 consumes the ring only once
/// the end of the list has arrived (or the ring is half full, or at VBlank, or
/// at a write to D_CTRL / a channel 1 register). Attempt at the black screen
/// on loading (07/12): only the "batched" delivery (OLDDELIVERY) fixed it, which suggests
/// REF buffers read before being filled.
fn lazy() -> bool {
    static A: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *A.get_or_init(|| std::env::var("FFX_DMAC2_LAZY").map(|v| v == "1").unwrap_or(false))
}

fn ch9_off() -> bool {
    static A: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *A.get_or_init(|| std::env::var("FFX_DMAC2_CH9OFF").map(|v| v == "1").unwrap_or(false))
}
fn ch2_old() -> bool {
    static A: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *A.get_or_init(|| std::env::var("FFX_DMAC2_CH2OLD").map(|v| v == "1").unwrap_or(false))
}

/// Number of waits "payload incomplete in the ring" (diagnostic).
pub static MF_PARTIAL: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// `FFX_SPR_SEP` (separate scratchpad): same flag as `Ctx::spr_sep`.
#[inline]
fn self_spr_sep() -> bool {
    static A: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *A.get_or_init(|| std::env::var("FFX_SPR_SEP").map(|v| v == "1").unwrap_or(false))
}

use std::sync::atomic::AtomicU32;
static LOG_CTRL: AtomicU32 = AtomicU32::new(0);
static LOG_RING: AtomicU32 = AtomicU32::new(0);
static LOG_START: AtomicU32 = AtomicU32::new(0);
static LOG_END: AtomicU32 = AtomicU32::new(0);
static LOG_TAG: AtomicU32 = AtomicU32::new(0);
static LOG_STALL: AtomicU32 = AtomicU32::new(0);
static LOG_STC: AtomicU32 = AtomicU32::new(0);
static LOG_WAIT: AtomicU32 = AtomicU32::new(0);
static LOG_SPR: AtomicU32 = AtomicU32::new(0);
static LOG_IGN: AtomicU32 = AtomicU32::new(0);

#[cfg(test)]
mod tests;
