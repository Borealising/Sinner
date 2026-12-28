//! VIF1 decoder (interface between DMA channel 1 and VU1).
//!
//! DMA channel 1 pushes 32-bit words into the VIF1. Each command word
//! carries: CMD (bits 24-30), NUM (bits 16-23), IMM (bits 0-15).
//! Commands that follow data wait until they have received all their words
//! before acting: the queue keeps the rest for the next DMA transfer.
//!
//! Semantics following PCSX2 (Vif_Codes.cpp, Vif_Unpack.cpp):
//! - MPG (0x4A): NUM*2 words (0 = 512), written into micro-memory at `IMM*8` bytes.
//! - UNPACK (0x60-0x7F): format = CMD&3 (32/16/8/5 bits), CMD>>2&3 (S/V2/V3/V4),
//!   CMD&0x20 = unsigned, IMM&0x3FF = address in quadwords, IMM bit 15 = FLG
//!   (address relative to TOPS). Lanes: S = (e,e,e,e), V2 = (x,y,x,y).
//!   STCYCL (CL/WL) drives the write: skip (CL >= WL) or fill (CL < WL).
//! - MSCAL/MSCALF (0x14/0x15): launches VU1 at `IMM*8` bytes of micro-memory.
//! - DIRECT (0x50): `IMM` quadwords of data destined for the GIF.
//!
//! Not covered for now: MSKPATH3, timing.

/// FFX_DMA_WATCH=1: logs VIF writes into the low zone of VU1.
static MPG_LOG: std::sync::LazyLock<bool> = std::sync::LazyLock::new(|| std::env::var_os("FFX_MPG_LOG").is_some());
static WATCH_LOW: std::sync::LazyLock<bool> =
    std::sync::LazyLock::new(|| std::env::var_os("FFX_DMA_WATCH").is_some());
/// AOT probe (FFX_AOT_PROBE=1, inventory): hashes each MPG upload and each launch.
pub static AOT_PROBE: std::sync::LazyLock<bool> = std::sync::LazyLock::new(|| std::env::var_os("FFX_AOT_PROBE").is_some());
static LOWLOG: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

// ---------------------------------------------------------------- diagnostic
// FFX_VIF_TRACE=1: traces each decoded VIF1 command (cmd/num/imm + DMA block
// number + vbl) and, for an MSCAL outside micro-memory (>= 0x4000), the 32 words
// preceding the command. FFX_VIF_RAW=<file>: additionally writes the raw stream
// (32-bit LE words, in order) and a text index of the DMA blocks
// (`<file>.idx`: block, offset in words, word count, CHCR, MADR, TADR) to
// replay/analyse offline.
static TRACE: std::sync::LazyLock<bool> = std::sync::LazyLock::new(|| std::env::var_os("FFX_VIF_TRACE").is_some());
static BLK: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// FFX_UNPACK_TRACE=1: record of each VIF1 UNPACK with the EE RAM address
/// source (found through the DMA segments of `mattrace`), the VIF parameters
/// (cmd, num, MASK, ROW/COL, CL/WL, MODE, FLG) and the first words of the payload.
/// Pure diagnostic: no memory write, no change to decoding.
/// FFX_UNPACK_TRACE_MAX (default 4000) bounds the number of lines;
/// FFX_UNPACK_TRACE_MIN_NUM (default 0) keeps only batches of at least N vectors;
/// FFX_UNPACK_TRACE_CMD (hex) keeps only one UNPACK code.
static UNPACK_TRACE: std::sync::LazyLock<bool> =
    std::sync::LazyLock::new(|| std::env::var_os("FFX_UNPACK_TRACE").is_some());
static UNPACK_TRACE_MAX: std::sync::LazyLock<u64> = std::sync::LazyLock::new(|| {
    std::env::var("FFX_UNPACK_TRACE_MAX").ok().and_then(|v| v.parse().ok()).unwrap_or(4000)
});
static UNPACK_TRACE_MIN_NUM: std::sync::LazyLock<u32> = std::sync::LazyLock::new(|| {
    std::env::var("FFX_UNPACK_TRACE_MIN_NUM").ok().and_then(|v| v.parse().ok()).unwrap_or(0)
});
static UNPACK_TRACE_CMD: std::sync::LazyLock<Option<u32>> = std::sync::LazyLock::new(|| {
    std::env::var("FFX_UNPACK_TRACE_CMD")
        .ok()
        .and_then(|v| u32::from_str_radix(v.trim().trim_start_matches("0x"), 16).ok())
});
static UNPACK_TRACE_LINES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

struct RawDump {
    bin: std::sync::Mutex<std::fs::File>,
    idx: std::sync::Mutex<std::fs::File>,
    words: std::sync::atomic::AtomicU64,
}
static RAW: std::sync::LazyLock<Option<RawDump>> = std::sync::LazyLock::new(|| {
    let path = std::env::var_os("FFX_VIF_RAW")?;
    let p = std::path::PathBuf::from(path);
    let bin = std::fs::File::create(p.with_extension("bin")).ok()?;
    let idx = std::fs::File::create(p.with_extension("idx")).ok()?;
    Some(RawDump {
        bin: std::sync::Mutex::new(bin),
        idx: std::sync::Mutex::new(idx),
        words: std::sync::atomic::AtomicU64::new(0),
    })
});

/// Ignore MSCALs whose microcode address falls outside micro-memory
/// (IMM*8 >= 0x4000). FFX_VU1_GARBAGE=0 to disable (A/B): we then get
/// the old behaviour (VU1 launched on garbage, 1 M cycles per
/// launch). See NOTES 29.76.
pub fn skip_out_of_range_mscal() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("FFX_VU1_GARBAGE").map(|v| v != "0").unwrap_or(true))
}

/// Records a VIF1 DMA block as pushed into the decoder (FFX_VIF_RAW probe).
pub fn raw_dump(words: &[u32], chcr: u32, madr: u32, tadr: u32) {
    let Some(r) = RAW.as_ref() else { return };
    use std::io::Write;
    use std::sync::atomic::Ordering;
    let off = r.words.fetch_add(words.len() as u64, Ordering::Relaxed);
    if let Ok(mut f) = r.bin.lock() {
        let mut buf = Vec::with_capacity(words.len() * 4);
        for w in words {
            buf.extend_from_slice(&w.to_le_bytes());
        }
        let _ = f.write_all(&buf);
    }
    if let Ok(mut f) = r.idx.lock() {
        let _ = writeln!(
            f,
            "{} {} {} 0x{chcr:08x} 0x{madr:08x} 0x{tadr:08x}",
            BLK.load(Ordering::Relaxed),
            off,
            words.len()
        );
    }
}

/// VIF diagnostic (per-command counters, LOW/MIN probes, UNPACK_NZ): read ONCE.
/// Active in the tests (comparison with the reference); outside tests, only with FFX_VIF_STATS=1.
#[inline]
fn stats() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    cfg!(test) || *ON.get_or_init(|| std::env::var_os("FFX_VIF_STATS").is_some())
}

/// FFX_GS3 (default 1, `=0` = original code): CPU optimisations of the GS thread
/// (agent gs3). Read ONCE; the tests can compare the two paths by
/// calling the `_gs3` functions and their originals directly.
#[inline]
pub fn gs3_active() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("FFX_GS3").map(|v| v != "0").unwrap_or(true))
}

/// FFX_FAST_VIF: enables the four specialised UNPACK loops and the recycling
/// of DIRECT buffers. `FFX_FAST_VIF=0` keeps the historic path (exact A/B).
/// The unit tests compare the two paths with `push_mode`.
#[inline]
pub fn fast() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("FFX_FAST_VIF").map(|v| v != "0").unwrap_or(true))
}

/// Index of the four dominant UNPACK formats in the heavy scene (measured
/// on the trials, 177 M words: 0x78, 0x75, 0x6e, 0x6c).
const FAST_75: usize = 0;
const FAST_6E: usize = 1;
const FAST_78: usize = 2;

pub const VU1_MICRO_SIZE: usize = 16 * 1024;
pub const VU1_MEM_SIZE: usize = 16 * 1024;

#[derive(Debug, Clone, PartialEq)]
pub enum VifEvent {
    /// Launch VU1 at this address (bytes in micro-memory).
    Mscal { pc: u32, flush: bool },
    /// MSCNT: resume the microprogram after the previous end.
    Mscnt,
    /// DIRECT data to send to the GIF (32-bit words).
    Direct(Vec<u32>),
}

#[derive(Clone)]
pub struct Vif1 {
    pub micro: Vec<u8>,
    pub mem: Vec<u8>,
    /// Words not yet consumed: an incomplete command waits for the next DMA.
    q: Vec<u32>,
    /// Index of the first unconsumed word of `q` (the queue is only compacted when empty or half read:
    /// a `drain` at each MSCAL return copied the whole remaining queue, quadratic cost).
    qi: usize,
    /// VIF1 double buffer: TOPS (current top), BASE/OFFSET (cmd 0x02/0x03),
    /// ITOPS (ITOP of the next launch), DBF (buffer state), TOP (exposed to VU1).
    pub tops: u32,
    pub itop: u32,
    pub itops: u32,
    pub base: u32,
    pub offset: u32,
    pub dbf: bool,
    pub top: u32,
    pub cl: u32,
    pub wl: u32,
    pub mode: u32,
    pub mask: u32,
    pub row: [u32; 4],
    pub col: [u32; 4],
    /// Counter per command code (diagnostic).
    pub cmd_count: [u64; 128],
    /// Unknown command words encountered.
    pub unknown: u64,
    /// Microcode generation: incremented at each MPG that writes the VU1
    /// micro-memory. The ported VU1 uses it to invalidate its decode cache
    /// (equivalent of `m_memoryGeneration` upstream).
    pub code_generation: u64,
    /// VIF1 STAT (bits 8..13: stop / interrupt, as in `vif.cpp`).
    pub stat: u32,
    /// VIF1 is stopped by a command with bit 31 (bit i): no further
    /// command is executed (the words stay in the queue) until
    /// `FBRST.STC` (`stc()`). Not saved: the stop is transient.
    pub stalled: bool,
    /// Byte buffer reused by the general UNPACK path.
    ubytes: Vec<u8>,
    /// Buffer pool for DIRECT events: avoids an allocation
    /// per 0x50/0x51 command (the consumer returns the buffer via `recycle_direct`).
    direct_pool: Vec<Vec<u32>>,
    /// Counters of the specialised UNPACK loops (FFX_VIF_STATS diagnostic).
    pub fast_count: [u64; 3],
}

impl Default for Vif1 {
    fn default() -> Self {
        Self::new()
    }
}

impl Vif1 {
    pub fn new() -> Self {
        Vif1 {
            micro: vec![0; VU1_MICRO_SIZE],
            mem: vec![0; VU1_MEM_SIZE],
            q: Vec::new(),
            qi: 0,
            tops: 0,
            itops: 0,
            dbf: false,
            top: 0,
            itop: 0,
            base: 0,
            offset: 0,
            cl: 1,
            wl: 1,
            mode: 0,
            mask: 0,
            row: [0; 4],
            col: [0; 4],
            cmd_count: [0; 128],
            unknown: 0,
            code_generation: 0,
            stat: 0,
            stalled: false,
            ubytes: Vec::new(),
            direct_pool: Vec::with_capacity(4),
            fast_count: [0; 3],
        }
    }

    /// Number of data words that follow a given command code.
    /// `None` = unknown command (treated as having no data).
    fn payload_words(&self, cmd: u32, num: u32, imm: u32) -> Option<usize> {
        match cmd {
            0x20 => Some(1),
            0x30 | 0x31 => Some(4),
            0x4a => Some(if num == 0 { 512 } else { num as usize * 2 }),
            0x50 | 0x51 => Some(if imm == 0 { 65536 * 4 } else { imm as usize * 4 }),
            0x60..=0x7f => Some(unpack_words(cmd, num, self.cl, self.wl)),
            _ => None,
        }
    }

    /// Pushes DMA words and executes all the complete commands.
    /// Words still to decode in the VIF queue.
    pub fn queued(&self) -> usize {
        self.q.len() - self.qi
    }

    /// Pushes DMA words; `fast` chooses the specialised loops.
    /// `role`: decode the complete VIF1 commands; `inputs`: DMA words,
    /// path switch; `outputs`: MSCAL/MSCNT/DIRECT events,
    /// VU1 registers and memories updated. Origin: PS2 VIF1 decoder,
    /// vif.rs (`push`, historic path) + PCSX2 Vif_Codes.cpp.
    #[inline]
    pub fn push(&mut self, words: &[u32]) -> Vec<VifEvent> {
        self.push_mode(words, fast())
    }

    pub fn push_mode(&mut self, words: &[u32], fast: bool) -> Vec<VifEvent> {
        // The stop by bit i is only cleared by FBRST.STC, written by the game's
        // VIF1 interrupt handler: the HLE kernel does not deliver this interrupt,
        // and only the faithful DMAC (FFX_DMAC2) has a safety net (dma2_vbl).
        // Without it, VIF1 stayed stopped forever: a queue growing by several GB
        // (RAM leak QA 19/11) and no more 3D (black screen).
        // FFX_VIF_RAW probe: raw stream + block index (diagnostic, see raw_dump).
        BLK.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        raw_dump(words, 0, 0, 0);
        if self.stalled {
            // VIF1 stopped by a bit i: the words pile up in the queue
            // (like the hardware FIFO), nothing is decoded until STC.
            self.q.extend_from_slice(words);
            return Vec::new();
        }
        // The queue is taken out of `self` during decoding: the payloads are read
        // in place (no copy per command), `i` is the first unconsumed word.
        let mut qv = std::mem::take(&mut self.q);
        // FFX_GS3: empty queue (usual case) = direct decoding into `words`, without
        // copying the whole block; the unconsumed rest is copied at the end of the function.
        let direct = gs3_active() && qv.is_empty() && self.qi == 0;
        if !direct {
            qv.extend_from_slice(words);
        }
        let q: &[u32] = if direct { words } else { &qv };
        let mut events = Vec::new();
        let diag = stats();
        let mut i = self.qi;
        while i < q.len() {
            let hdr = q[i];
            let cmd = (hdr >> 24) & 0x7f;
            let num = (hdr >> 16) & 0xff;
            let imm = hdr & 0xffff;
            if diag {
                self.cmd_count[cmd as usize] += 1;
            }
            let need = self.payload_words(cmd, num, imm).unwrap_or(0);
            if *TRACE {
                eprintln!(
                    "VIFTRACE vbl={} blk={} i={} n={} hdr=0x{hdr:08x} cmd=0x{cmd:02x} num={num} imm=0x{imm:04x} need={need} cl={} wl={} mode={} tops=0x{:03x} base=0x{:03x} off=0x{:03x}",
                    crate::mattrace::VBL.load(std::sync::atomic::Ordering::Relaxed),
                    BLK.load(std::sync::atomic::Ordering::Relaxed),
                    i,
                    q.len(),
                    self.cl,
                    self.wl,
                    self.mode,
                    self.tops,
                    self.base,
                    self.offset
                );
            }
            if q.len() - i < 1 + need {
                break; // incomplete data: we wait for the next DMA
            }
            let (p0, p1) = (i + 1, i + 1 + need);
            i = p1;
            let payload = &q[p0..p1];
            match cmd {
                0x00 | 0x08..=0x0f => {}
                0x01 => {
                    self.cl = imm & 0xff;
                    self.wl = (imm >> 8) & 0xff;
                }
                // OFFSET: arms the offset, resets the double buffer to zero, TOPS = BASE.
                0x02 => {
                    self.offset = imm & 0x3ff;
                    self.dbf = false;
                    self.tops = self.base;
                }
                0x03 => self.base = imm & 0x3ff,
                0x04 => self.itops = imm & 0x3ff,
                0x05 => self.mode = imm & 3,
                0x07 => {}
                0x10 | 0x11 | 0x13 => {}
                0x14 | 0x15 => {
                    self.top = self.tops;
                    self.itop = self.itops;
                    if self.dbf { self.tops = self.base; self.dbf = false; }
                    else { self.tops = (self.base + self.offset) & 0x3ff; self.dbf = true; }
                    events.push(VifEvent::Mscal { pc: imm * 8, flush: cmd == 0x15 });
                    // Bit i on an MSCAL: stop after execution (vif.cpp).
                    if hdr & 0x8000_0000 != 0 && stop_bit_i() {
                        self.stat |= 0xC00;
                        self.stalled = true;
                    }
                    // The VIF stops here: VU1 must run BEFORE the rest
                    // of the block is decoded (otherwise the batches overwrite each other and TOP is
                    // that of the end of the block).
                    break;
                }
                // MSCNT: resumes execution where the previous one stopped.
                0x17 => {
                    self.top = self.tops;
                    self.itop = self.itops;
                    if self.dbf { self.tops = self.base; self.dbf = false; }
                    else { self.tops = (self.base + self.offset) & 0x3ff; self.dbf = true; }
                    events.push(VifEvent::Mscnt);
                    if hdr & 0x8000_0000 != 0 && stop_bit_i() {
                        self.stat |= 0xC00;
                        self.stalled = true;
                    }
                    break;
                }
                0x20 => self.mask = payload[0],
                0x30 => self.row.copy_from_slice(&payload[..4]),
                0x31 => self.col.copy_from_slice(&payload[..4]),
                0x4a => self.mpg(imm, payload),
                0x50 | 0x51 => {
                    // Buffer recycling: one DIRECT command per block must
                    // not allocate a new Vec at each call to `push`.
                    let mut buf = if fast {
                        self.direct_pool.pop().unwrap_or_default()
                    } else {
                        Vec::new()
                    };
                    buf.clear();
                    buf.extend_from_slice(payload);
                    events.push(VifEvent::Direct(buf));
                }
                0x60..=0x7f => self.unpack_mode(cmd, num, imm, payload, q.len() - p1, fast),
                _ => self.unknown += 1,
            }
            // Bit i: the command has just been executed and the VIF stops
            // (STAT |= 0xC00) until FBRST.STC (vif.cpp). The following words
            // stay in the queue as long as `stalled`.
            if hdr & 0x8000_0000 != 0 && stop_bit_i() {
                self.stat |= 0xC00;
                self.stalled = true;
                break;
            }
        }
        let q_len = q.len();
        if direct {
            // `qv` is empty: we only put the remaining words in it (incomplete command).
            if i < q_len {
                qv.extend_from_slice(&words[i..]);
            }
            self.qi = 0;
        } else if i >= q_len {
            qv.clear();
            self.qi = 0;
        } else if i > 4096 && 2 * i > q_len {
            qv.drain(..i);
            self.qi = 0;
        } else {
            self.qi = i;
        }
        self.q = qv;
        events
    }

    /// `FBRST.STC`: the VIF1 stop is cleared; the commands waiting in
    /// the queue resume (bits 8..13 of STAT cleared, as in `vif.cpp`).
    pub fn stc(&mut self) -> Vec<VifEvent> {
        self.stat &= !0x3F00;
        self.stalled = false;
        Vec::new()
    }

    /// Returns a DIRECT buffer to VIF1 after it has been consumed by the executor.
    /// `role`: avoid one allocation per PATH2 packet; `inputs`: buffer
    /// filled by `push`; `outputs`: emptied buffer returned to the pool (max 4).
    /// Origin: `VifEvent::Direct` (vif.rs) consumed in `mtvu.rs::push_words`.
    #[inline]
    pub fn recycle_direct(&mut self, mut buf: Vec<u32>) {
        buf.clear();
        if self.direct_pool.len() < 4 {
            self.direct_pool.push(buf);
        }
    }

    /// Diagnostic line of the fast paths, printed with FFX_VIF_STATS.
    pub fn stats_line(&self) -> String {
        let names_value = ["75", "6e", "78"];
        let parts_value: Vec<String> = (0..3)
            .filter(|&k| self.fast_count[k] != 0)
            .map(|k| format!("{}:{}", names_value[k], self.fast_count[k]))
            .collect();
        format!("VIF-FAST-CUM {}", parts_value.join(" "))
    }

    /// UNPACK V4-32 without mask or MODE, with CL >= WL: each vector is
    /// 4 32-bit words copied as they are (LE bytes) to its location. Same
    /// result as the general path of `unpack` (lanes = words, lanes written).
    #[inline(always)]
    fn unpack_v4_32(&mut self, addr0: usize, count: usize, cl: usize, wl: usize, payload: &[u32]) {
        let mem = &mut self.mem;
        // `cyc` = addr0 + (vi / wl) * cl and `sub` = vi % wl, kept without division.
        let mut cyc = addr0;
        let mut sub = 0usize;
        for vi in 0..count {
            let base = ((cyc + sub) & 0x3ff) * 16;
            let w = &payload[vi * 4..vi * 4 + 4];
            let dst = &mut mem[base..base + 16];
            for k in 0..4 {
                dst[k * 4..k * 4 + 4].copy_from_slice(&w[k].to_le_bytes());
            }
            sub += 1;
            if sub == wl {
                sub = 0;
                cyc += cl;
            }
        }
    }

    /// UNPACK in MODE 0 with CL >= WL (32/16/8-bit formats, S/V2/V3/V4, M, USN): same result
    /// as the general path of `unpack`, without a byte buffer. Each element is read from the
    /// payload word that contains it; with M, MASK/ROW/COL are applied as in `unpack`.
    fn unpack_fast(&mut self, cmd: u32, addr0: usize, count: usize, cl: usize, wl: usize, payload: &[u32]) {
        let vl = (cmd & 3) as usize;
        let vn = ((cmd >> 2) & 3) as usize;
        let usn = cmd & 0x20 != 0;
        let m_bit = cmd & 0x10 != 0;
        let elems = [1usize, 2, 3, 4][vn];
        let bytes_per = [4usize, 2, 1][vl];
        let (row, col, mask) = (self.row, self.col, self.mask);
        let mem = &mut self.mem;
        let mut pos = 0usize; // current byte in the payload
        // `cyc` = addr0 + (vi / wl) * cl and `sub` = vi % wl, kept without division.
        let mut cyc = addr0;
        let mut sub = 0usize;
        for _ in 0..count {
            let mut e = [0u32; 4];
            for ek in e.iter_mut().take(elems) {
                let word_value = payload[pos >> 2] >> ((pos & 3) * 8);
                *ek = match vl {
                    0 => payload[pos >> 2],
                    1 => {
                        let v = word_value as u16;
                        if usn { v as u32 } else { v as i16 as i32 as u32 }
                    }
                    _ => {
                        let v = word_value as u8;
                        if usn { v as u32 } else { v as i8 as i32 as u32 }
                    }
                };
                pos += bytes_per;
            }
            let lanes = match vn {
                0 => [e[0]; 4],
                1 => [e[0], e[1], e[0], e[1]],
                _ => e,
            };
            let slot = (cyc + sub) & 0x3ff;
            let base = (slot * 16) & (VU1_MEM_SIZE - 1);
            let line = if sub > 3 { 3 } else { sub };
            let mut out = lanes;
            let mut write = [true; 4];
            if m_bit {
                for k in 0..4 {
                    match (mask >> (8 * line + 2 * k)) & 3 {
                        1 => out[k] = row[k],
                        2 => out[k] = col[line],
                        3 => write[k] = false,
                        _ => {}
                    }
                }
            }
            for k in 0..4 {
                if write[k] {
                    mem[base + k * 4..base + k * 4 + 4].copy_from_slice(&out[k].to_le_bytes());
                }
            }
            sub += 1;
            if sub == wl {
                sub = 0;
                cyc += cl;
            }
        }
    }

    /// Writes the four lanes of a vector, with the VIF mask (spec 0 = data,
    /// 1 = ROW, 2 = COL[line], 3 = not written). `role`: factor out the application
    /// of MASK/ROW/COL for the four majority formats; `inputs`: decoded lanes,
    /// specs precomputed for the line of the cycle, VU1 memory;
    /// `outputs`: 0 to 4 words written. Origin: PCSX2 Vif_Unpack.cpp, `unpack`.
    #[inline(always)]
    fn write_lanes(
        mem: &mut [u8],
        base: usize,
        lanes: [u32; 4],
        specs: [u32; 4],
        row: [u32; 4],
        col_line: u32,
    ) {
        for k in 0..4 {
            let value = match specs[k] {
                1 => row[k],
                2 => col_line,
                3 => continue,
                _ => lanes[k],
            };
            mem[base + k * 4..base + k * 4 + 4].copy_from_slice(&value.to_le_bytes());
        }
    }

    /// Precomputes the 4×4 mask specs (VIF codes 0x78/0x75).
    #[inline]
    fn specs_mask(mask: u32) -> [[u32; 4]; 4] {
        let mut specs = [[0u32; 4]; 4];
        for line in 0..4 {
            for k in 0..4 {
                specs[line][k] = (mask >> (8 * line + 2 * k)) & 3;
            }
        }
        specs
    }

    /// UNPACK 0x78 (V3-32, USN, mask) — dedicated loop, one word read per lane.
    /// `role`: decode the 3×32-bit vectors of the FFX stream; `inputs`:
    /// start address in qwords, number of vectors, CL/WL, 32-bit payload
    /// (the VIF's MASK/ROW/COL state is read once); `outputs`: VU1 memory.
    /// Origin: scene snap1390 (89 M words, code 0x78), PCSX2 Vif_Unpack.cpp.
    fn unpack_v3_32_mask(
        &mut self,
        addr0: usize,
        count: usize,
        cl: usize,
        wl: usize,
        payload: &[u32],
    ) {
        let (row, col, specs) = (self.row, self.col, Self::specs_mask(self.mask));
        let mem = &mut self.mem;
        let mut pos = 0usize;
        let mut cyc = addr0;
        let mut sub = 0usize;
        for _ in 0..count {
            let base = ((cyc + sub) & 0x3ff) * 16;
            let line = if sub > 3 { 3 } else { sub };
            let complete = pos + 3 <= payload.len();
            let lanes = if complete {
                let v = [payload[pos], payload[pos + 1], payload[pos + 2], 0];
                pos += 3;
                v
            } else {
                [0; 4]
            };
            Self::write_lanes(mem, base, lanes, specs[line], row, col[line]);
            sub += 1;
            if sub == wl {
                sub = 0;
                cyc += cl;
            }
        }
    }

    /// UNPACK 0x75 (V2-16, USN, mask) — two 16-bit integers per word.
    /// `role`: decode the 2×16-bit vectors into x,y,x,y width; `inputs`:
    /// address, count, CL/WL, payload, sign extension `usn`; `outputs`:
    /// VU1 memory. Origin: scene snap1390 (33.7 M words, code 0x75),
    /// PCSX2 Vif_Unpack.cpp.
    fn unpack_v2_16_mask(
        &mut self,
        addr0: usize,
        count: usize,
        cl: usize,
        wl: usize,
        usn: bool,
        payload: &[u32],
    ) {
        let (row, col, specs) = (self.row, self.col, Self::specs_mask(self.mask));
        let mem = &mut self.mem;
        let mut pos = 0usize;
        let mut cyc = addr0;
        let mut sub = 0usize;
        for _ in 0..count {
            let base = ((cyc + sub) & 0x3ff) * 16;
            let line = if sub > 3 { 3 } else { sub };
            let complete = pos < payload.len();
            let lanes = if complete {
                let word_value = payload[pos];
                pos += 1;
                let (x, y) = if usn {
                    (word_value as u16 as u32, (word_value >> 16) as u16 as u32)
                } else {
                    (
                        (word_value as u16 as i16 as i32) as u32,
                        ((word_value >> 16) as u16 as i16 as i32) as u32,
                    )
                };
                [x, y, x, y]
            } else {
                [0; 4]
            };
            Self::write_lanes(mem, base, lanes, specs[line], row, col[line]);
            sub += 1;
            if sub == wl {
                sub = 0;
                cyc += cl;
            }
        }
    }

    /// Write plan for a VIF mask line (gs3 agent, FFX_GS3).
    /// `role`: turn "spec per lane" (0 data, 1 ROW, 2 COL, 3 unchanged) into
    /// three 4×32-bit masks without branching: `new = (lanes & keep_data)
    /// | (old & keep_old) | fixed`. `inputs`: specs of the line, ROW, COL of
    /// the line; `outputs`: [keep_data, keep_old, fixed]. Origin: PCSX2
    /// Vif_Unpack.cpp.
    #[inline]
    fn plan_line(specs: [u32; 4], row: [u32; 4], col_line: u32) -> [[u32; 4]; 3] {
        let (mut guard_datum, mut old_guard, mut fixed) = ([0u32; 4], [0u32; 4], [0u32; 4]);
        for k in 0..4 {
            match specs[k] {
                1 => fixed[k] = row[k],
                2 => fixed[k] = col_line,
                3 => old_guard[k] = u32::MAX,
                _ => guard_datum[k] = u32::MAX,
            }
        }
        [guard_datum, old_guard, fixed]
    }

    /// Writes a vector of four words with the plan of its line (a single bounds check).
    #[inline(always)]
    fn write_vector(mem: &mut [u8], base: usize, lanes: [u32; 4], plan: &[[u32; 4]; 3]) {
        let dst = &mut mem[base..base + 16];
        for k in 0..4 {
            let old_data = u32::from_le_bytes(dst[4 * k..4 * k + 4].try_into().unwrap());
            let new_value = (lanes[k] & plan[0][k]) | (old_data & plan[1][k]) | plan[2][k];
            dst[4 * k..4 * k + 4].copy_from_slice(&new_value.to_le_bytes());
        }
    }

    /// FFX_GS3 version of `unpack_v3_32_mask` (same result to the bit): writes
    /// with 128-bit masks instead of four conditional writes.
    fn unpack_v3_32_mask_gs3(&mut self, addr0: usize, count: usize, cl: usize, wl: usize, payload: &[u32]) {
        let specs = Self::specs_mask(self.mask);
        let plans: [[[u32; 4]; 3]; 4] = core::array::from_fn(|l| Self::plan_line(specs[l], self.row, self.col[l]));
        let mem = &mut self.mem[..VU1_MEM_SIZE];
        let mut pos = 0usize;
        let mut cyc = addr0;
        let mut sub = 0usize;
        for _ in 0..count {
            let base = ((cyc + sub) & 0x3ff) * 16;
            let line = if sub > 3 { 3 } else { sub };
            // Data missing (payload too short): null vector, as in the original.
            let lanes = match payload.get(pos..pos + 3) {
                Some(w) => {
                    pos += 3;
                    [w[0], w[1], w[2], 0]
                }
                None => [0; 4],
            };
            Self::write_vector(mem, base, lanes, &plans[line]);
            sub += 1;
            if sub == wl {
                sub = 0;
                cyc += cl;
            }
        }
    }

    /// FFX_GS3 version of `unpack_v2_16_mask` (same result to the bit).
    fn unpack_v2_16_mask_gs3(&mut self, addr0: usize, count: usize, cl: usize, wl: usize, usn: bool, payload: &[u32]) {
        let specs = Self::specs_mask(self.mask);
        let plans: [[[u32; 4]; 3]; 4] = core::array::from_fn(|l| Self::plan_line(specs[l], self.row, self.col[l]));
        let mem = &mut self.mem[..VU1_MEM_SIZE];
        let mut pos = 0usize;
        let mut cyc = addr0;
        let mut sub = 0usize;
        for _ in 0..count {
            let base = ((cyc + sub) & 0x3ff) * 16;
            let line = if sub > 3 { 3 } else { sub };
            let lanes = match payload.get(pos) {
                Some(&word_value) => {
                    pos += 1;
                    let (x, y) = if usn {
                        (word_value as u16 as u32, (word_value >> 16) as u16 as u32)
                    } else {
                        ((word_value as u16 as i16 as i32) as u32, ((word_value >> 16) as u16 as i16 as i32) as u32)
                    };
                    [x, y, x, y]
                }
                None => [0; 4],
            };
            Self::write_vector(mem, base, lanes, &plans[line]);
            sub += 1;
            if sub == wl {
                sub = 0;
                cyc += cl;
            }
        }
    }

    /// UNPACK 0x6e (V4-8, USN, no mask) — four bytes per word.
    /// `role`: extend 4 8-bit components into 4 32-bit words; `inputs`:
    /// address, count, CL/WL, payload, sign extension; `outputs`: VU1
    /// memory. Origin: scene snap1390 (30.4 M words, code 0x6e), PCSX2 Vif_Unpack.cpp.
    fn unpack_v4_8(&mut self, addr0: usize, count: usize, cl: usize, wl: usize, usn: bool, payload: &[u32]) {
        let mem = &mut self.mem;
        let mut pos = 0usize;
        let mut cyc = addr0;
        let mut sub = 0usize;
        for _ in 0..count {
            let base = ((cyc + sub) & 0x3ff) * 16;
            let complete = pos < payload.len();
            let mut bytes_value = [0u32; 4];
            if complete {
                let word_value = payload[pos];
                pos += 1;
                for k in 0..4 {
                    let v = (word_value >> (8 * k)) as u8;
                    bytes_value[k] = if usn { v as u32 } else { (v as i8 as i32) as u32 };
                }
            }
            for k in 0..4 {
                mem[base + k * 4..base + k * 4 + 4].copy_from_slice(&bytes_value[k].to_le_bytes());
            }
            sub += 1;
            if sub == wl {
                sub = 0;
                cyc += cl;
            }
        }
    }

    /// MPG: copies the words into micro-memory at `IMM*8` (modulo wrap at 16 KB).
    fn mpg(&mut self, imm: u32, payload: &[u32]) {
        let mut addr = (imm as usize * 8) & (VU1_MICRO_SIZE - 1);
        // Any micro-memory write invalidates the VU1 decode cache.
        self.code_generation = self.code_generation.wrapping_add(1);
        if *AOT_PROBE {
            let mut h: u64 = 0xcbf2_9ce4_8422_2325;
            for w in payload {
                for b in w.to_le_bytes() {
                    h = (h ^ b as u64).wrapping_mul(0x0100_0000_01b3);
                }
            }
            eprintln!("AOT-MPG addr=0x{addr:04x} words={} hash={h:016x}", payload.len());
        }
        if *MPG_LOG {
            use std::sync::atomic::{AtomicU32, Ordering};
            static N: AtomicU32 = AtomicU32::new(0);
            let n = N.fetch_add(1, Ordering::Relaxed);
            if n < 40 || n % 200 == 0 {
                eprintln!("MPG #{n} addr=0x{addr:04x} imm=0x{imm:04x} words={} first=0x{:08x}", payload.len(), payload[0]);
            }
        }
        for w in payload {
            let b = w.to_le_bytes();
            if addr + 4 <= VU1_MICRO_SIZE {
                // No modulo wrap in this case: direct copy of the word.
                self.micro[addr..addr + 4].copy_from_slice(&b);
            } else {
                for k in 0..4 {
                    self.micro[(addr + k) & (VU1_MICRO_SIZE - 1)] = b[k];
                }
            }
            addr = (addr + 4) & (VU1_MICRO_SIZE - 1);
        }
    }

    /// UNPACK: decodes the vectors and writes them into the VU1 data memory.
    /// `role`: dispatch each UNPACK command to the dedicated loop (fast paths
    /// FFX_FAST_VIF) or to the general path; `inputs`: VIF code,
    /// NUM/IMM, payload, rest of the queue, switch; `outputs`: VU1 memory.
    /// Origin: PCSX2 Vif_Unpack.cpp, VIF1 decoder (`unpack`, vif.rs).
    fn unpack_mode(&mut self, cmd: u32, num: u32, imm: u32, payload: &[u32], rest: usize, fast: bool) {
        let vl = cmd & 3;
        let vn = (cmd >> 2) & 3;
        let usn = cmd & 0x20 != 0;
        let flg = imm & 0x8000 != 0;
        // UNPACK destination address: (FLG ? TOPS : BASE + OFFSET) + imm,
        // in quadwords, modulo 0x400. The runtime only used imm (+TOPS):
        // BASE and OFFSET, which the game arms permanently (VIF command 0x02/0x03),
        // were ignored, so the vertices landed at the wrong address
        // of the VU1 memory.
        // VIF1 model: address = imm + (FLG ? TOPS : 0), modulo 0x400.
        // BASE/OFFSET are only used to compute TOPS at launch (double buffer).
        let start = if flg { self.tops as usize } else { 0 };
        let addr0 = (start + (imm & 0x3ff) as usize) & 0x3ff;
        let count = if num == 0 { 256 } else { num as usize };
        let m_bit = cmd & 0x10 != 0;
        let bits = [32usize, 16, 8, 5][vl as usize];
        let elems = [1usize, 2, 3, 4][vn as usize];
        let vec_bytes = if vl == 3 { 2 } else { elems * bits / 8 };
        // STCYCL: CL = source data cycles, WL = write cycles, 0 counts as 1.
        let cl = if self.cl == 0 { 1usize } else { self.cl as usize };
        let wl = if self.wl == 0 { 1usize } else { self.wl as usize };
        let mt = crate::mattrace::active();
        // FFX_UNPACK_TRACE record: one line per UNPACK, BEFORE the fast paths
        // (which exit lower down). The EE address comes from the DMA segments
        // recorded by `mattrace::seg_note`: it is the real RAM address
        // from which the game read this packet, not a guess from TOP.
        // `role`: provide the cmd/num/EE/CL/WL/MASK/ROW/COL/MODE table
        // needed to rebuild the native decoder from RAM.
        // `inputs`: VIF parameters already decoded + position in the stream.
        // `outputs`: one `UNPACK-TRACE` line on stderr. Origin: VIF1
        // (PCSX2 Vif_Unpack.cpp) + DMA channel 1 (MADR/TADR).
        if *UNPACK_TRACE
            && count >= *UNPACK_TRACE_MIN_NUM as usize
            && UNPACK_TRACE_CMD.map_or(true, |c| c == cmd)
            && UNPACK_TRACE_LINES.fetch_add(1, std::sync::atomic::Ordering::Relaxed) < *UNPACK_TRACE_MAX
        {
            use std::sync::atomic::Ordering::Relaxed;
            let word0_value = crate::mattrace::BASE_DECODING.load(Relaxed)
                .saturating_sub(rest as u64)
                .saturating_sub(payload.len() as u64);
            let ee = crate::mattrace::ee_of(word0_value);
            let ee_end = crate::mattrace::ee_of(word0_value + payload.len().saturating_sub(1) as u64);
            let address_value = |a: Option<u32>| a.map(|v| format!("0x{v:08x}")).unwrap_or_else(|| "?".to_string());
            let start_data: Vec<String> = payload.iter().take(12).map(|w| format!("{w:08x}")).collect();
            let fmt = if vl == 3 {
                "V4-5".to_string()
            } else if vn == 0 {
                format!("S-{bits}")
            } else {
                format!("V{elems}-{bits}")
            };
            eprintln!(
                "UNPACK-TRACE vbl={} cmd=0x{cmd:02x} fmt={fmt} M={} USN={} FLG={} num={num} count={count} imm=0x{imm:04x} dest_qw=0x{addr0:03x} CL={cl} WL={wl} MODE={} MASK=0x{:08x} ROW=[{}] COL=[{}] EE=({},{}) DMA_MADR=0x{:08x} DMA_TADR=0x{:08x} words={} payload=[{}]",
                crate::mattrace::VBL.load(Relaxed),
                m_bit as u8, usn as u8, flg as u8,
                self.mode, self.mask,
                self.row.iter().map(|v| format!("{v:08x}")).collect::<Vec<_>>().join(","),
                self.col.iter().map(|v| format!("{v:08x}")).collect::<Vec<_>>().join(","),
                address_value(ee), address_value(ee_end),
                crate::mattrace::DMA_MADR.load(Relaxed), crate::mattrace::DMA_TADR.load(Relaxed),
                payload.len(), start_data.join(" "),
            );
        }
        // Diagnostic, once per command: low zone (LOW/MIN probe) and non-zero load.
        if stats() {
            use std::sync::atomic::{AtomicU32, Ordering};
            static MIN: AtomicU32 = AtomicU32::new(0xffff);
            if addr0 <= 0x3f {
                crate::UNPACK_LOW.fetch_add(1, Ordering::Relaxed);
                let m = MIN.load(Ordering::Relaxed);
                if (addr0 as u32) < m {
                    MIN.store(addr0 as u32, Ordering::Relaxed);
                    crate::UNPACK_MIN.store(addr0 as u32, Ordering::Relaxed);
                }
            }
            if payload.iter().any(|w| *w != 0) {
                crate::UNPACK_NZ.fetch_add(1, Ordering::Relaxed);
            }
        }
        // Three specialised loops for the formats that carry 77% of the
        // UNPACK words of the heavy scene (measured on the trials); the fourth
        // (0x6c) already uses `unpack_v4_32`, unchanged (bench: 14% slower
        // with one extra dispatch). Same preconditions as
        // `unpack_fast`; falls back to it for everything else.
        if fast && self.mode == 0 && cl >= wl && !mt && !*WATCH_LOW && payload.len() * 4 >= count * vec_bytes {
            if stats() {
                // Diagnostic counter: check in game that the specialised loops
                // are indeed the ones running.
                match cmd {
                    0x75 => self.fast_count[FAST_75] += 1,
                    0x6e => self.fast_count[FAST_6E] += 1,
                    0x78 => self.fast_count[FAST_78] += 1,
                    _ => {}
                }
            }
            match cmd {
                0x75 => {
                    if gs3_active() { self.unpack_v2_16_mask_gs3(addr0, count, cl, wl, usn, payload); } else { self.unpack_v2_16_mask(addr0, count, cl, wl, usn, payload); }
                    return;
                }
                0x6e => {
                    self.unpack_v4_8(addr0, count, cl, wl, usn, payload);
                    return;
                }
                0x78 => {
                    if gs3_active() { self.unpack_v3_32_mask_gs3(addr0, count, cl, wl, payload); } else { self.unpack_v3_32_mask(addr0, count, cl, wl, payload); }
                    return;
                }
                _ => {}
            }
        }
        // Fast path: V4-32, without mask or MODE, CL >= WL. Outside the MATTRACE trace
        // and outside the FFX_DMA_WATCH probe (these probes require the general path).
        if vl == 0 && vn == 3 && !m_bit && self.mode == 0 && cl >= wl && !mt && !*WATCH_LOW && payload.len() >= count * 4 {
            self.unpack_v4_32(addr0, count, cl, wl, payload);
            return;
        }
        // Generic fast path (all formats except V4-5, MODE 0, CL >= WL, M and USN included):
        // direct read in the payload. Same exit conditions as above.
        if vl != 3 && self.mode == 0 && cl >= wl && !mt && !*WATCH_LOW && payload.len() * 4 >= count * vec_bytes {
            self.unpack_fast(cmd, addr0, count, cl, wl, payload);
            return;
        }
        let mut bytes = std::mem::take(&mut self.ubytes);
        bytes.clear();
        for w in payload {
            bytes.extend_from_slice(&w.to_le_bytes());
        }
        let mut pos = 0usize;
        for vi in 0..count {
            let pos0 = pos;
            let cycle_pos = vi % wl;
            // Skip (CL >= WL): each write reads the source. Fill
            // (CL < WL): only the first CL writes of the cycle read.
            let decoded = cl >= wl || cycle_pos < cl;
            // Destination: skip of CL slots per cycle when CL >= WL,
            // consecutive writes in fill mode (Vif_Unpack.cpp).
            let slot = if cl >= wl {
                (addr0 + (vi / wl) * cl + cycle_pos) & 0x3ff
            } else {
                (addr0 + vi) & 0x3ff
            };
            let mut e = [0u32; 4];
            let mut lanes = [0u32; 4];
            if decoded && pos + vec_bytes <= bytes.len() {
                if vl == 3 {
                    // V4-5: 16 bits per vector, x/y/z lanes 5 bits, w 1 bit.
                    let d = u16::from_le_bytes([bytes[pos], bytes[pos + 1]]) as u32;
                    pos += 2;
                    lanes[0] = (d & 0x1f) << 3;
                    lanes[1] = ((d >> 5) & 0x1f) << 3;
                    lanes[2] = ((d >> 10) & 0x1f) << 3;
                    lanes[3] = ((d >> 15) & 1) << 7;
                } else {
                    for k in 0..elems {
                        let v = match bits {
                            32 => {
                                let v = u32::from_le_bytes([
                                    bytes[pos],
                                    bytes[pos + 1],
                                    bytes[pos + 2],
                                    bytes[pos + 3],
                                ]);
                                pos += 4;
                                v
                            }
                            16 => {
                                let v = u16::from_le_bytes([bytes[pos], bytes[pos + 1]]);
                                pos += 2;
                                if usn { v as u32 } else { v as i16 as i32 as u32 }
                            }
                            _ => {
                                let v = bytes[pos];
                                pos += 1;
                                if usn { v as u32 } else { v as i8 as i32 as u32 }
                            }
                        };
                        e[k] = v;
                    }
                    match vn {
                        0 => lanes = [e[0]; 4],
                        1 => lanes = [e[0], e[1], e[0], e[1]],
                        _ => lanes = [e[0], e[1], e[2], e[3]],
                    }
                }
            }
            let base = (slot * 16) & (VU1_MEM_SIZE - 1);
            if base < 0x40 && *WATCH_LOW && LOWLOG.fetch_add(1, std::sync::atomic::Ordering::Relaxed) < 40 {
                eprintln!(
                    "VU1-LOWWRITE source=VIF cmd=0x{cmd:02x} slot=0x{slot:03x} flg={} mask=0x{:08x} mode={} cl={} data=[{:08x},{:08x},{:08x},{:08x}]",
                    flg as u8, self.mask, self.mode, self.cl, lanes[0], lanes[1], lanes[2], lanes[3]
                );
            }
            // Mask line: position within the WL cycle (Vif_Unpack.cpp,
            // cyclePos = writeIndex % WL, capped at 3) — it depends on WL, not on CL.
            let line = if cycle_pos > 3 { 3 } else { cycle_pos };
            let mut out = lanes;
            let mut write = [true; 4];
            for k in 0..4 {
                let mut spec = if m_bit {
                    (self.mask >> (8 * line + 2 * k)) & 3
                } else {
                    0
                };
                // Fill write without source: the "data" fields
                // (spec 0) take the value of ROW (same as the reference/PCSX2).
                if !decoded && spec == 0 {
                    spec = 1;
                }
                match spec {
                    1 => out[k] = self.row[k],
                    2 => out[k] = self.col[line],
                    3 => write[k] = false,
                    _ => {
                        // MODE: 0 direct, 1 offset (+ROW), 2 difference (+ROW, ROW updated).
                        match self.mode {
                            1 => out[k] = (f32::from_bits(lanes[k]) + f32::from_bits(self.row[k])).to_bits(),
                            2 => {
                                out[k] = (f32::from_bits(lanes[k]) + f32::from_bits(self.row[k])).to_bits();
                                self.row[k] = out[k];
                            }
                            _ => out[k] = lanes[k],
                        }
                    }
                }
            }
            // base = slot*16 with slot < 0x400: base + 16 <= VU1_MEM_SIZE, so
            // no modulo wrap and each lane is written by a 4-byte copy.
            debug_assert!(base + 16 <= VU1_MEM_SIZE);
            for k in 0..4 {
                if write[k] {
                    self.mem[base + k * 4..base + k * 4 + 4].copy_from_slice(&out[k].to_le_bytes());
                }
            }
            // FFX_MATTRACE: UNPACK write into qwords 0x04..0x37 (vbl >= 880).
            if mt && crate::mattrace::watched(slot) && crate::mattrace::line() {
                use std::sync::atomic::Ordering::Relaxed;
                // Position of the first word of the vector in the VIF1 stream: words
                // consumed (total pushed minus what remains in the queue, payload
                // already removed) minus the payload, plus the offset of the vector.
                let consumed = crate::mattrace::BASE_DECODING.load(Relaxed).saturating_sub(rest as u64);
                let word0 = consumed.saturating_sub(payload.len() as u64) + (pos0 / 4) as u64;
                let ee = match crate::mattrace::ee_of(word0) {
                    Some(a) => format!("0x{a:08x}"),
                    None => "unknown (CPU FIFO?)".to_string(),
                };
                let fmt = if vl == 3 {
                    "V4-5".to_string()
                } else if vn == 0 {
                    format!("S-{bits}")
                } else {
                    format!("V{elems}-{bits}")
                };
                let ws: Vec<String> = (0..4)
                    .map(|k| if write[k] { crate::mattrace::word(out[k]) } else { "-".to_string() })
                    .collect();
                eprintln!(
                    "MATTRACE VIF-UNPACK vbl={} cmd=0x{cmd:02x} fmt={fmt} M={} USN={} FLG={} num={num} vec={vi}/{count} dest=qw 0x{slot:02x} MASK=0x{:08x} MODE={} CL={} WL={} TOPS=0x{:03x} ee={ee} DMA_TADR=0x{:08x} DMA_MADR=0x{:08x} words=[{}]",
                    crate::mattrace::VBL.load(Relaxed),
                    m_bit as u8,
                    usn as u8,
                    flg as u8,
                    self.mask,
                    self.mode,
                    self.cl,
                    self.wl,
                    self.tops,
                    crate::mattrace::DMA_TADR.load(Relaxed),
                    crate::mattrace::DMA_MADR.load(Relaxed),
                    ws.join(" ")
                );
            }
            let _ = pos0;
        }
        self.ubytes = bytes;
        // (Double buffer: the offset is applied at launch, not here.)
    }
}

/// Number of 32-bit words consumed by an UNPACK of `num` vectors, taking
/// STCYCL into account: in fill mode (CL < WL) the writes beyond the first CL
/// of the cycle do not consume any source.
pub(crate) fn unpack_words(cmd: u32, num: u32, cl: u32, wl: u32) -> usize {
    let vl = cmd & 3;
    let vn = (cmd >> 2) & 3;
    let count = if num == 0 { 256 } else { num as usize };
    let cl = if cl == 0 { 1usize } else { cl as usize };
    let wl = if wl == 0 { 1usize } else { wl as usize };
    let src = if cl < wl {
        let full = count / wl;
        let rem = (count % wl).min(cl);
        full * cl + rem
    } else {
        count
    };
    let bytes = if vl == 3 {
        src * 2
    } else {
        let bits = [32usize, 16, 8][vl as usize];
        let elems = [1usize, 2, 3, 4][vn as usize];
        src * elems * bits / 8
    };
    bytes.div_ceil(4)
}

// ---------------------------------------------------------------------------
// VU1 microcode decoder (disassembler). First step before an
// interpreter: each 64-bit word = upper instruction (bits 32-63,
// FMAC) + lower instruction (bits 0-31). High bits: I(63) E(62) M(61) D(60)
// T(59). If I=1, the lower word is a floating constant loaded into I.
// Encodings following the VU manual (VU User's Manual, ch. 8) and PCSX2 (VUops.cpp).

const BC: [&str; 4] = ["x", "y", "z", "w"];

fn vu_dest(w: u32) -> String {
    let d = (w >> 21) & 0xf;
    let mut s = String::new();
    for (i, c) in ['x', 'y', 'z', 'w'].iter().enumerate() {
        if d & (8 >> i) != 0 {
            s.push(*c);
        }
    }
    s
}

/// Mnemonic of the upper instruction (FMAC), or `None` if unknown.
pub fn vu_upper(w: u32) -> Option<String> {
    let f = w & 0x3f;
    let (ft, fs, fd) = ((w >> 16) & 31, (w >> 11) & 31, (w >> 6) & 31);
    let dst = vu_dest(w);
    let bc = BC[(w & 3) as usize];
    let m = match f {
        0x00..=0x1b => {
            let ops = ["add", "sub", "madd", "msub", "max", "mini", "mul"];
            format!("{}{bc}.{dst} vf{fd}, vf{fs}, vf{ft}{bc}", ops[(f >> 2) as usize])
        }
        0x1c => format!("mulq.{dst} vf{fd}, vf{fs}, Q"),
        0x1d => format!("maxi.{dst} vf{fd}, vf{fs}, I"),
        0x1e => format!("muli.{dst} vf{fd}, vf{fs}, I"),
        0x1f => format!("minii.{dst} vf{fd}, vf{fs}, I"),
        0x20..=0x27 => {
            let ops = ["addq", "maddq", "addi", "maddi", "subq", "msubq", "subi", "msubi"];
            format!("{}.{dst} vf{fd}, vf{fs}", ops[(f - 0x20) as usize])
        }
        0x28..=0x2f => {
            let ops = ["add", "madd", "mul", "max", "sub", "msub", "opmsub", "mini"];
            format!("{}.{dst} vf{fd}, vf{fs}, vf{ft}", ops[(f - 0x28) as usize])
        }
        0x3c..=0x3f => {
            let i = ((w >> 4) & 0x7c) | (w & 3);
            match i {
                0x00..=0x0f => {
                    let ops = ["adda", "suba", "madda", "msuba"];
                    format!("{}{bc}.{dst} ACC, vf{fs}, vf{ft}{bc}", ops[(i >> 2) as usize])
                }
                0x10..=0x13 => format!("itof{}.{dst} vf{ft}, vf{fs}", [0, 4, 12, 15][(i & 3) as usize]),
                0x14..=0x17 => format!("ftoi{}.{dst} vf{ft}, vf{fs}", [0, 4, 12, 15][(i & 3) as usize]),
                0x18..=0x1b => format!("mula{bc}.{dst} ACC, vf{fs}, vf{ft}{bc}"),
                0x1c => format!("mulaq.{dst} ACC, vf{fs}, Q"),
                0x1d => format!("abs.{dst} vf{ft}, vf{fs}"),
                0x1e => format!("mulai.{dst} ACC, vf{fs}, I"),
                0x1f => format!("clipw.xyz vf{fs}, vf{ft}w"),
                0x20..=0x27 => {
                    let ops = ["addaq", "maddaq", "addai", "maddai", "subaq", "msubaq", "subai", "msubai"];
                    format!("{}.{dst} ACC, vf{fs}", ops[(i - 0x20) as usize])
                }
                0x28 => format!("adda.{dst} ACC, vf{fs}, vf{ft}"),
                0x29 => format!("madda.{dst} ACC, vf{fs}, vf{ft}"),
                0x2a => format!("mula.{dst} ACC, vf{fs}, vf{ft}"),
                0x2c => format!("suba.{dst} ACC, vf{fs}, vf{ft}"),
                0x2d => format!("msuba.{dst} ACC, vf{fs}, vf{ft}"),
                0x2e => format!("opmula.{dst} ACC, vf{fs}, vf{ft}"),
                0x2f => "nop".to_string(),
                _ => return None,
            }
        }
        _ => return None,
    };
    Some(m)
}

/// Mnemonic of the lower instruction, or `None` if unknown. `pc` in bytes.
pub fn vu_lower(w: u32, pc: u32) -> Option<String> {
    let op = w >> 25;
    let (it, is, id) = ((w >> 16) & 31, (w >> 11) & 31, (w >> 6) & 31);
    let dst = vu_dest(w);
    let imm11 = ((w & 0x7ff) as i32) << 21 >> 21;
    let target = (pc as i32 + 8 + imm11 * 8) as u32 & 0x3fff;
    let imm15 = (w & 0x7ff) | ((w >> 10) & 0x7800);
    let m = match op {
        0x00 => format!("lq.{dst} vf{it}, {imm11}(vi{is})"),
        0x01 => format!("sq.{dst} vf{is}, {imm11}(vi{it})"),
        0x04 => format!("ilw.{dst} vi{it}, {imm11}(vi{is})"),
        0x05 => format!("isw.{dst} vi{it}, {imm11}(vi{is})"),
        0x08 => format!("iaddiu vi{it}, vi{is}, 0x{imm15:x}"),
        0x09 => format!("isubiu vi{it}, vi{is}, 0x{imm15:x}"),
        0x10..=0x1c => {
            let n = match op {
                0x10 => "fceq",
                0x11 => "fcset",
                0x12 => "fcand",
                0x13 => "fcor",
                0x14 => "fseq",
                0x15 => "fsset",
                0x16 => "fsand",
                0x17 => "fsor",
                0x18 => "fmeq",
                0x1a => "fmand",
                0x1b => "fmor",
                0x1c => "fcget",
                _ => return None,
            };
            format!("{n} vi{it}, 0x{:x}", w & 0xff_ffff)
        }
        0x20 => format!("b 0x{target:x}"),
        0x21 => format!("bal vi{it}, 0x{target:x}"),
        0x24 => format!("jr vi{is}"),
        0x25 => format!("jalr vi{it}, vi{is}"),
        0x28 => format!("ibeq vi{it}, vi{is}, 0x{target:x}"),
        0x29 => format!("ibne vi{it}, vi{is}, 0x{target:x}"),
        0x2c => format!("ibltz vi{is}, 0x{target:x}"),
        0x2d => format!("ibgtz vi{is}, 0x{target:x}"),
        0x2e => format!("iblez vi{is}, 0x{target:x}"),
        0x2f => format!("ibgez vi{is}, 0x{target:x}"),
        0x40 => {
            let f = w & 0x3f;
            match f {
                0x30 => format!("iadd vi{id}, vi{is}, vi{it}"),
                0x31 => format!("isub vi{id}, vi{is}, vi{it}"),
                0x32 => format!("iaddi vi{it}, vi{is}, {}", ((id as i32) << 27) >> 27),
                0x34 => format!("iand vi{id}, vi{is}, vi{it}"),
                0x35 => format!("ior vi{id}, vi{is}, vi{it}"),
                0x3c..=0x3f => {
                    let i = ((w >> 4) & 0x7c) | (w & 3);
                    let fsf = BC[((w >> 21) & 3) as usize];
                    let ftf = BC[((w >> 23) & 3) as usize];
                    match i {
                        0x30 if w == 0x8000_033c => "nop".to_string(),
                        0x30 => format!("move.{dst} vf{it}, vf{is}"),
                        0x31 => format!("mr32.{dst} vf{it}, vf{is}"),
                        0x34 => format!("lqi.{dst} vf{it}, (vi{is}++)"),
                        0x35 => format!("sqi.{dst} vf{is}, (vi{it}++)"),
                        0x36 => format!("lqd.{dst} vf{it}, (--vi{is})"),
                        0x37 => format!("sqd.{dst} vf{is}, (--vi{it})"),
                        0x38 => format!("div Q, vf{is}{fsf}, vf{it}{ftf}"),
                        0x39 => format!("sqrt Q, vf{it}{ftf}"),
                        0x3a => format!("rsqrt Q, vf{is}{fsf}, vf{it}{ftf}"),
                        0x3b => "waitq".to_string(),
                        0x3c => format!("mtir vi{it}, vf{is}{fsf}"),
                        0x3d => format!("mfir.{dst} vf{it}, vi{is}"),
                        0x3e => format!("ilwr.{dst} vi{it}, (vi{is})"),
                        0x3f => format!("iswr.{dst} vi{it}, (vi{is})"),
                        0x40 => format!("rnext.{dst} vf{it}, R"),
                        0x41 => format!("rget.{dst} vf{it}, R"),
                        0x42 => format!("rinit R, vf{is}{fsf}"),
                        0x43 => format!("rxor R, vf{is}{fsf}"),
                        0x64 => format!("mfp.{dst} vf{it}, P"),
                        0x68 => format!("xtop vi{it}"),
                        0x69 => format!("xitop vi{it}"),
                        0x6c => format!("xgkick vi{is}"),
                        0x70 => format!("esadd P, vf{is}"),
                        0x71 => format!("ersadd P, vf{is}"),
                        0x72 => format!("eleng P, vf{is}"),
                        0x73 => format!("erleng P, vf{is}"),
                        0x74 => format!("eatanxy P, vf{is}"),
                        0x75 => format!("eatanxz P, vf{is}"),
                        0x76 => format!("esum P, vf{is}"),
                        0x78 => format!("esqrt P, vf{is}{fsf}"),
                        0x79 => format!("ersqrt P, vf{is}{fsf}"),
                        0x7a => format!("ercpr P, vf{is}{fsf}"),
                        0x7b => "waitp".to_string(),
                        0x7c => format!("esin P, vf{is}{fsf}"),
                        0x7d => format!("eatan P, vf{is}{fsf}"),
                        0x7e => format!("eexp P, vf{is}{fsf}"),
                        _ => return None,
                    }
                }
                _ => return None,
            }
        }
        _ => return None,
    };
    Some(m)
}

/// Result of decoding a microprogram.
#[derive(Default, Debug)]
pub struct VuDecodeStats {
    pub instrs: usize,
    pub unknown_upper: usize,
    pub unknown_lower: usize,
    pub i_imm: usize,
    pub xgkick: usize,
    /// End reached (E bit); otherwise stopped at the limit.
    pub ended: bool,
}

/// Disassembles the microprogram starting at `pc` (bytes) up to the E bit
/// (+ delay slot) or `max` instructions. Returns lines and statistics.
pub fn vu1_disasm(micro: &[u8], pc: u32, max: usize) -> (Vec<String>, VuDecodeStats) {
    let mut out = Vec::new();
    let mut st = VuDecodeStats::default();
    let mut p = pc & 0x3ff8;
    let mut end_in: Option<u32> = None;
    for _ in 0..max {
        let o = p as usize;
        let lo = u32::from_le_bytes(micro[o..o + 4].try_into().unwrap());
        let hi = u32::from_le_bytes(micro[o + 4..o + 8].try_into().unwrap());
        let flags: String = [(31, 'I'), (30, 'E'), (29, 'M'), (28, 'D'), (27, 'T')]
            .iter()
            .filter(|(b, _)| hi >> b & 1 != 0)
            .map(|(_, c)| *c)
            .collect();
        let up = vu_upper(hi).unwrap_or_else(|| {
            st.unknown_upper += 1;
            format!("??? 0x{hi:08x}")
        });
        let low = if hi >> 31 & 1 != 0 {
            st.i_imm += 1;
            format!("loi {}", f32::from_bits(lo))
        } else {
            vu_lower(lo, p).unwrap_or_else(|| {
                st.unknown_lower += 1;
                format!("??? 0x{lo:08x}")
            })
        };
        if low.starts_with("xgkick") {
            st.xgkick += 1;
        }
        out.push(format!("{p:04x}: {hi:08x} {lo:08x}  {:<5} {up:<36} | {low}", flags));
        st.instrs += 1;
        if let Some(n) = end_in {
            if n == 0 {
                st.ended = true;
                break;
            }
        }
        if hi >> 30 & 1 != 0 {
            end_in = Some(0);
        }
        p = (p + 8) & 0x3ff8;
    }
    (out, st)
}

/// Control-flow decoding from entry points: follows the branches (targets and
/// fall-through), stops after the delay slot of an E bit, of a `b` or of a `jr`. Returns the reached
/// addresses (sorted) and the statistics on these instructions alone (unknown = the decoder's real gap).
pub fn vu1_reachable(micro: &[u8], entries: &[u32]) -> (Vec<u32>, VuDecodeStats) {
    let mut seen = std::collections::BTreeSet::new();
    let mut work: Vec<u32> = entries.iter().map(|p| p & 0x3ff8).collect();
    let rd = |o: usize| u32::from_le_bytes(micro[o..o + 4].try_into().unwrap());
    while let Some(start) = work.pop() {
        let mut p = start;
        let mut stop_after_next = false;
        loop {
            if !seen.insert(p) {
                break;
            }
            let (lo, hi) = (rd(p as usize), rd(p as usize + 4));
            let next = (p + 8) & 0x3ff8;
            if stop_after_next {
                break;
            }
            if hi >> 30 & 1 != 0 {
                stop_after_next = true;
            }
            if hi >> 31 & 1 == 0 {
                let op = lo >> 25;
                let imm11 = ((lo & 0x7ff) as i32) << 21 >> 21;
                let target = (p as i32 + 8 + imm11 * 8) as u32 & 0x3ff8;
                match op {
                    0x20 => {
                        work.push(target);
                        stop_after_next = true;
                    }
                    0x21 | 0x28 | 0x29 | 0x2c..=0x2f => work.push(target),
                    0x24 => stop_after_next = true,
                    _ => {}
                }
            }
            p = next;
        }
    }
    let mut st = VuDecodeStats::default();
    for &p in &seen {
        let (lo, hi) = (rd(p as usize), rd(p as usize + 4));
        st.instrs += 1;
        if vu_upper(hi).is_none() {
            st.unknown_upper += 1;
        }
        if hi >> 31 & 1 != 0 {
            st.i_imm += 1;
        } else {
            match vu_lower(lo, p) {
                None => st.unknown_lower += 1,
                Some(s) if s.starts_with("xgkick") => st.xgkick += 1,
                _ => {}
            }
        }
        if hi >> 30 & 1 != 0 {
            st.ended = true;
        }
    }
    (seen.into_iter().collect(), st)
}

// --------------------------------------------------------------- snapshot
//
// VIF1: VU1 micro-memory and data memory, queue of VIF words being
// decoded, double buffer registers and counters. Format: `snapshot.rs`.

impl Vif1 {
    pub fn snap_write(&self, w: &mut crate::snapshot::W) {
        w.bytes(&self.micro);
        w.bytes(&self.mem);
        w.usize(self.q.len() - self.qi);
        for x in self.q[self.qi..].iter() {
            w.u32(*x);
        }
        w.u32(self.tops);
        w.u32(self.itop);
        w.u32(self.itops);
        w.u32(self.base);
        w.u32(self.offset);
        w.bool(self.dbf);
        w.u32(self.top);
        w.u32(self.cl);
        w.u32(self.wl);
        w.u32(self.mode);
        w.u32(self.mask);
        for x in self.row.iter() {
            w.u32(*x);
        }
        for x in self.col.iter() {
            w.u32(*x);
        }
        for x in self.cmd_count.iter() {
            w.u64(*x);
        }
        w.u64(self.unknown);
    }

    pub fn snap_read(&mut self, r: &mut crate::snapshot::R) -> std::io::Result<()> {
        let micro = r.bytes(self.micro.len())?;
        self.micro.copy_from_slice(micro);
        let mem = r.bytes(self.mem.len())?;
        self.mem.copy_from_slice(mem);
        let n = r.usize()?;
        self.q.clear();
        self.qi = 0;
        for _ in 0..n {
            let v = r.u32()?;
            self.q.push(v);
        }
        self.tops = r.u32()?;
        self.itop = r.u32()?;
        self.itops = r.u32()?;
        self.base = r.u32()?;
        self.offset = r.u32()?;
        self.dbf = r.bool()?;
        self.top = r.u32()?;
        self.cl = r.u32()?;
        self.wl = r.u32()?;
        self.mode = r.u32()?;
        self.mask = r.u32()?;
        for x in self.row.iter_mut() {
            *x = r.u32()?;
        }
        for x in self.col.iter_mut() {
            *x = r.u32()?;
        }
        for x in self.cmd_count.iter_mut() {
            *x = r.u64()?;
        }
        self.unknown = r.u64()?;
        // Transient state (not saved): a load leaves neither stop
        // nor armed STAT bits.
        self.stat = 0;
        self.stalled = false;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;
    use std::time::{Duration, Instant};

    // Original implementations (before optimisation), kept for comparison.
    impl Vif1 {
    fn push_ref(&mut self, words: &[u32]) -> Vec<VifEvent> {
        let mut v = std::mem::take(&mut self.q);
        v.drain(..self.qi);
        self.qi = 0;
        let mut q: VecDeque<u32> = v.into();
        q.extend(words.iter().copied());
        let events = self.push_ref_loop(&mut q);
        self.q = q.into();
        events
    }

    /// Old decoding loop (`VecDeque` queue), kept as it was.
    fn push_ref_loop(&mut self, q: &mut VecDeque<u32>) -> Vec<VifEvent> {
        let mut events = Vec::new();
        loop {
            let Some(&hdr) = q.front() else { break };
            let cmd = (hdr >> 24) & 0x7f;
            let num = (hdr >> 16) & 0xff;
            let imm = hdr & 0xffff;
            self.cmd_count[cmd as usize] += 1;
            let need = match self.payload_words(cmd, num, imm) {
                Some(n) => n,
                None => 0,
            };
            if q.len() < 1 + need {
                break; // incomplete data: we wait for the next DMA
            }
            q.pop_front();
            let payload: Vec<u32> = q.drain(..need).collect();
            match cmd {
                0x00 | 0x08..=0x0f => {}
                0x01 => {
                    self.cl = imm & 0xff;
                    self.wl = (imm >> 8) & 0xff;
                }
                // OFFSET: arms the offset, resets the double buffer to zero, TOPS = BASE.
                0x02 => {
                    self.offset = imm & 0x3ff;
                    self.dbf = false;
                    self.tops = self.base;
                }
                0x03 => self.base = imm & 0x3ff,
                0x04 => self.itops = imm & 0x3ff,
                0x05 => self.mode = imm & 3,
                0x07 => {}
                0x10 | 0x11 | 0x13 => {}
                0x14 | 0x15 => {
                    self.top = self.tops;
                    self.itop = self.itops;
                    if self.dbf { self.tops = self.base; self.dbf = false; }
                    else { self.tops = (self.base + self.offset) & 0x3ff; self.dbf = true; }
                    events.push(VifEvent::Mscal { pc: imm * 8, flush: cmd == 0x15 });
                    // The VIF stops here: VU1 must run BEFORE the rest
                    // of the block is decoded (otherwise the batches overwrite each other and TOP is
                    // that of the end of the block).
                    return events;
                }
                // MSCNT: resumes execution where the previous one stopped.
                0x17 => {
                    self.top = self.tops;
                    self.itop = self.itops;
                    if self.dbf { self.tops = self.base; self.dbf = false; }
                    else { self.tops = (self.base + self.offset) & 0x3ff; self.dbf = true; }
                    events.push(VifEvent::Mscnt);
                    return events;
                }
                0x20 => self.mask = payload[0],
                0x30 => self.row.copy_from_slice(&payload[..4]),
                0x31 => self.col.copy_from_slice(&payload[..4]),
                0x4a => self.mpg_ref(imm, &payload),
                0x50 | 0x51 => events.push(VifEvent::Direct(payload)),
                0x60..=0x7f => self.unpack_ref(cmd, num, imm, &payload, q.len()),
                _ => self.unknown += 1,
            }
        }
        events
    }

    /// MPG: copies the words into micro-memory at `IMM*8` (modulo wrap at 16 KB).
    fn mpg_ref(&mut self, imm: u32, payload: &[u32]) {
        let mut addr = (imm as usize * 8) & (VU1_MICRO_SIZE - 1);
        // Any micro-memory write invalidates the VU1 decode cache.
        self.code_generation = self.code_generation.wrapping_add(1);
        if *AOT_PROBE {
            let mut h: u64 = 0xcbf2_9ce4_8422_2325;
            for w in payload {
                for b in w.to_le_bytes() {
                    h = (h ^ b as u64).wrapping_mul(0x0100_0000_01b3);
                }
            }
            eprintln!("AOT-MPG addr=0x{addr:04x} words={} hash={h:016x}", payload.len());
        }
        if *MPG_LOG {
            use std::sync::atomic::{AtomicU32, Ordering};
            static N: AtomicU32 = AtomicU32::new(0);
            let n = N.fetch_add(1, Ordering::Relaxed);
            if n < 40 || n % 200 == 0 {
                eprintln!("MPG #{n} addr=0x{addr:04x} imm=0x{imm:04x} words={} first=0x{:08x}", payload.len(), payload[0]);
            }
        }
        for w in payload {
            let b = w.to_le_bytes();
            for k in 0..4 {
                self.micro[(addr + k) & (VU1_MICRO_SIZE - 1)] = b[k];
            }
            addr = (addr + 4) & (VU1_MICRO_SIZE - 1);
        }
    }
    /// UNPACK: decodes the vectors and writes them into the VU1 data memory.
    fn unpack_ref(&mut self, cmd: u32, num: u32, imm: u32, payload: &[u32], rest: usize) {
        let vl = cmd & 3;
        let vn = (cmd >> 2) & 3;
        let usn = cmd & 0x20 != 0;
        let flg = imm & 0x8000 != 0;
        // UNPACK destination address: (FLG ? TOPS : BASE + OFFSET) + imm,
        // in quadwords, modulo 0x400. The runtime only used imm (+TOPS):
        // BASE and OFFSET, which the game arms permanently (VIF command 0x02/0x03),
        // were ignored, so the vertices landed at the wrong address
        // of the VU1 memory.
        // VIF1 model: address = imm + (FLG ? TOPS : 0), modulo 0x400.
        // BASE/OFFSET are only used to compute TOPS at launch (double buffer).
        let start = if flg { self.tops as usize } else { 0 };
        let addr0 = (start + (imm & 0x3ff) as usize) & 0x3ff;
        let mut slot = addr0;
        // Probe: do the UNPACKs target the low zone (constants/matrices)?
        {
            use std::sync::atomic::{AtomicU32, Ordering};
            static LOW: AtomicU32 = AtomicU32::new(0);
            static MIN: AtomicU32 = AtomicU32::new(0xffff);
            if (slot as u32) <= 0x3f {
                LOW.fetch_add(1, Ordering::Relaxed);
                crate::UNPACK_LOW.fetch_add(1, Ordering::Relaxed);
                let m = MIN.load(Ordering::Relaxed);
                if (slot as u32) < m {
                    MIN.store(slot as u32, Ordering::Relaxed);
                    crate::UNPACK_MIN.store(slot as u32, Ordering::Relaxed);
                }
                let _ = LOW;
            }
        }
        let count = if num == 0 { 256 } else { num as usize };
        let bytes: Vec<u8> = payload.iter().flat_map(|w| w.to_le_bytes()).collect();
        if payload.iter().any(|w| *w != 0) {
            crate::UNPACK_NZ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }
        let m_bit = cmd & 0x10 != 0;
        let bits = [32usize, 16, 8, 5][vl as usize];
        let elems = [1usize, 2, 3, 4][vn as usize];
        let vec_bytes = if vl == 3 { 2 } else { elems * bits / 8 };
        // STCYCL: CL = source data cycles, WL = write cycles, 0 counts as 1.
        let cl = if self.cl == 0 { 1usize } else { self.cl as usize };
        let wl = if self.wl == 0 { 1usize } else { self.wl as usize };
        let mut pos = 0usize;
        for vi in 0..count {
            let pos0 = pos;
            let cycle_pos = vi % wl;
            // Skip (CL >= WL): each write reads the source. Fill
            // (CL < WL): only the first CL writes of the cycle read.
            let decoded = cl >= wl || cycle_pos < cl;
            // Destination: skip of CL slots per cycle when CL >= WL,
            // consecutive writes in fill mode (Vif_Unpack.cpp).
            slot = if cl >= wl {
                (addr0 + (vi / wl) * cl + cycle_pos) & 0x3ff
            } else {
                (addr0 + vi) & 0x3ff
            };
            let mut e = [0u32; 4];
            let mut lanes = [0u32; 4];
            if decoded && pos + vec_bytes <= bytes.len() {
                if vl == 3 {
                    // V4-5: 16 bits per vector, x/y/z lanes 5 bits, w 1 bit.
                    let d = u16::from_le_bytes([bytes[pos], bytes[pos + 1]]) as u32;
                    pos += 2;
                    lanes[0] = (d & 0x1f) << 3;
                    lanes[1] = ((d >> 5) & 0x1f) << 3;
                    lanes[2] = ((d >> 10) & 0x1f) << 3;
                    lanes[3] = ((d >> 15) & 1) << 7;
                } else {
                    for k in 0..elems {
                        let v = match bits {
                            32 => {
                                let v = u32::from_le_bytes([
                                    bytes[pos],
                                    bytes[pos + 1],
                                    bytes[pos + 2],
                                    bytes[pos + 3],
                                ]);
                                pos += 4;
                                v
                            }
                            16 => {
                                let v = u16::from_le_bytes([bytes[pos], bytes[pos + 1]]);
                                pos += 2;
                                if usn { v as u32 } else { v as i16 as i32 as u32 }
                            }
                            _ => {
                                let v = bytes[pos];
                                pos += 1;
                                if usn { v as u32 } else { v as i8 as i32 as u32 }
                            }
                        };
                        e[k] = v;
                    }
                    match vn {
                        0 => lanes = [e[0]; 4],
                        1 => lanes = [e[0], e[1], e[0], e[1]],
                        _ => lanes = [e[0], e[1], e[2], e[3]],
                    }
                }
            }
            let base = (slot * 16) & (VU1_MEM_SIZE - 1);
            if base < 0x40 && *WATCH_LOW && LOWLOG.fetch_add(1, std::sync::atomic::Ordering::Relaxed) < 40 {
                eprintln!(
                    "VU1-LOWWRITE source=VIF cmd=0x{cmd:02x} slot=0x{slot:03x} flg={} mask=0x{:08x} mode={} cl={} data=[{:08x},{:08x},{:08x},{:08x}]",
                    flg as u8, self.mask, self.mode, self.cl, lanes[0], lanes[1], lanes[2], lanes[3]
                );
            }
            // Mask line: position within the WL cycle (Vif_Unpack.cpp,
            // cyclePos = writeIndex % WL, capped at 3) — it depends on WL, not on CL.
            let line = if cycle_pos > 3 { 3 } else { cycle_pos };
            let mut out = lanes;
            let mut write = [true; 4];
            for k in 0..4 {
                let mut spec = if m_bit {
                    (self.mask >> (8 * line + 2 * k)) & 3
                } else {
                    0
                };
                // Fill write without source: the "data" fields
                // (spec 0) take the value of ROW (same as the reference/PCSX2).
                if !decoded && spec == 0 {
                    spec = 1;
                }
                match spec {
                    1 => out[k] = self.row[k],
                    2 => out[k] = self.col[line],
                    3 => write[k] = false,
                    _ => {
                        // MODE: 0 direct, 1 offset (+ROW), 2 difference (+ROW, ROW updated).
                        match self.mode {
                            1 => out[k] = (f32::from_bits(lanes[k]) + f32::from_bits(self.row[k])).to_bits(),
                            2 => {
                                out[k] = (f32::from_bits(lanes[k]) + f32::from_bits(self.row[k])).to_bits();
                                self.row[k] = out[k];
                            }
                            _ => out[k] = lanes[k],
                        }
                    }
                }
            }
            for k in 0..4 {
                if !write[k] {
                    continue;
                }
                let b = out[k].to_le_bytes();
                for j in 0..4 {
                    self.mem[(base + k * 4 + j) & (VU1_MEM_SIZE - 1)] = b[j];
                }
            }
            // FFX_MATTRACE: UNPACK write into qwords 0x04..0x37 (vbl >= 880).
            if crate::mattrace::active() && crate::mattrace::watched(slot) && crate::mattrace::line() {
                use std::sync::atomic::Ordering::Relaxed;
                // Position of the first word of the vector in the VIF1 stream: words
                // consumed (total pushed minus what remains in the queue, payload
                // already removed) minus the payload, plus the offset of the vector.
                let consumed = crate::mattrace::BASE_DECODING.load(Relaxed).saturating_sub(rest as u64);
                let word0 = consumed.saturating_sub(payload.len() as u64) + (pos0 / 4) as u64;
                let ee = match crate::mattrace::ee_of(word0) {
                    Some(a) => format!("0x{a:08x}"),
                    None => "unknown (CPU FIFO?)".to_string(),
                };
                let fmt = if vl == 3 {
                    "V4-5".to_string()
                } else if vn == 0 {
                    format!("S-{bits}")
                } else {
                    format!("V{elems}-{bits}")
                };
                let ws: Vec<String> = (0..4)
                    .map(|k| if write[k] { crate::mattrace::word(out[k]) } else { "-".to_string() })
                    .collect();
                eprintln!(
                    "MATTRACE VIF-UNPACK vbl={} cmd=0x{cmd:02x} fmt={fmt} M={} USN={} FLG={} num={num} vec={vi}/{count} dest=qw 0x{slot:02x} MASK=0x{:08x} MODE={} CL={} WL={} TOPS=0x{:03x} ee={ee} DMA_TADR=0x{:08x} DMA_MADR=0x{:08x} words=[{}]",
                    crate::mattrace::VBL.load(Relaxed),
                    m_bit as u8,
                    usn as u8,
                    flg as u8,
                    self.mask,
                    self.mode,
                    self.cl,
                    self.wl,
                    self.tops,
                    crate::mattrace::DMA_TADR.load(Relaxed),
                    crate::mattrace::DMA_MADR.load(Relaxed),
                    ws.join(" ")
                );
            }
            let _ = pos0;
        }
        // (Double buffer: the offset is applied at launch, not here.)
    }
    }

    /// Deterministic pseudo-random generator (xorshift64*).
    struct Rng(u64);

    impl Rng {
        fn next(&mut self) -> u64 {
            let mut x = self.0;
            x ^= x >> 12;
            x ^= x << 25;
            x ^= x >> 27;
            self.0 = x;
            x.wrapping_mul(0x2545_f491_4f6c_dd1d)
        }

        fn below(&mut self, n: u64) -> u64 {
            self.next() % n
        }
    }

    fn hdr(cmd: u32, num: u32, imm: u32) -> u32 {
        (cmd << 24) | (num << 16) | imm
    }

    /// Random VIF stream mixing all the handled commands and a few unknown ones.
    /// The UNPACK payloads follow STCYCL (CL/WL) like the decoder does.
    fn gen_stream(rng: &mut Rng, target: usize) -> Vec<u32> {
        let mut w = Vec::new();
        let (mut cl, mut wl) = (1u32, 1u32);
        while w.len() < target {
            let r = rng.below(100);
            if r < 40 {
                let cmd = 0x60 | rng.below(32) as u32;
                let num = if rng.below(8) == 0 { 0 } else { 1 + rng.below(20) as u32 };
                let flg = if rng.below(3) == 0 { 0x8000 } else { 0 };
                let imm = rng.below(0x400) as u32 | flg;
                w.push(hdr(cmd, num, imm));
                let need = unpack_words(cmd, num, cl, wl);
                for _ in 0..need {
                    w.push(rng.next() as u32);
                }
            } else if r < 46 {
                let num = if rng.below(4) == 0 { 0 } else { 1 + rng.below(10) as u32 };
                let words = if num == 0 { 512 } else { num as usize * 2 };
                w.push(hdr(0x4a, num, rng.below(0x10000) as u32));
                for _ in 0..words {
                    w.push(rng.next() as u32);
                }
            } else if r < 52 {
                w.push(hdr(0x20, 0, 0));
                w.push(rng.next() as u32);
            } else if r < 56 {
                w.push(hdr(0x30, 0, 0));
                for _ in 0..4 {
                    w.push(rng.next() as u32);
                }
            } else if r < 58 {
                w.push(hdr(0x31, 0, 0));
                for _ in 0..4 {
                    w.push(rng.next() as u32);
                }
            } else if r < 62 {
                w.push(hdr(0x05, 0, rng.below(4) as u32));
            } else if r < 70 {
                let imm = rng.below(5) as u32 | ((rng.below(5) as u32) << 8);
                cl = imm & 0xff;
                wl = (imm >> 8) & 0xff;
                w.push(hdr(0x01, 0, imm));
            } else if r < 74 {
                let cmd = [0x02u32, 0x03, 0x04][rng.below(3) as usize];
                w.push(hdr(cmd, 0, rng.below(0x400) as u32));
            } else if r < 76 {
                let imm = 1 + rng.below(4) as u32;
                w.push(hdr(0x50 | rng.below(2) as u32, 0, imm));
                for _ in 0..imm * 4 {
                    w.push(rng.next() as u32);
                }
            } else if r < 79 {
                w.push(hdr(0x14 | rng.below(2) as u32, 0, rng.below(0x800) as u32));
            } else if r < 80 {
                w.push(hdr(0x17, 0, 0));
            } else if r < 82 {
                w.push(hdr(0x06, 0, 0)); // unknown command
            } else {
                w.push(hdr(0x00, 0, 0));
            }
        }
        w
    }

    fn assert_vif_eq(a: &Vif1, b: &Vif1, ctx: &str) {
        assert!(a.micro == b.micro, "micro {ctx}");
        assert!(a.mem == b.mem, "VU1 memory {ctx}");
        assert_eq!(a.q[a.qi..].to_vec(), b.q[b.qi..].to_vec(), "file {ctx}");
        assert_eq!(
            (a.tops, a.itop, a.itops, a.base, a.offset, a.dbf, a.top),
            (b.tops, b.itop, b.itops, b.base, b.offset, b.dbf, b.top),
            "double buffer {ctx}"
        );
        assert_eq!((a.cl, a.wl, a.mode, a.mask), (b.cl, b.wl, b.mode, b.mask), "registres {ctx}");
        assert_eq!(a.row, b.row, "ROW {ctx}");
        assert_eq!(a.col, b.col, "COL {ctx}");
        assert!(a.cmd_count == b.cmd_count, "counters {ctx}");
        assert_eq!((a.unknown, a.code_generation), (b.unknown, b.code_generation), "{ctx}");
        // `fast_count` is a diagnostic counter of the chosen path: it
        // differs by construction between the fast path and the reference path.
    }

    #[test]
    fn push_matches_ref_random_streams() {
        let mut rng = Rng(0xdead_beef_1234_5678);
        for iter in 0..400 {
            let stream = gen_stream(&mut rng, 4000);
            let mut a = Vif1::new();
            let mut b = Vif1::new();
            // Memories initialised identically and non-zero: partial writes
            // (mask, ROW/COL) must come out identical bit for bit.
            for (x, y) in a.mem.chunks_exact_mut(8).zip(b.mem.chunks_exact_mut(8)) {
                let v = rng.next().to_le_bytes();
                x.copy_from_slice(&v);
                y.copy_from_slice(&v);
            }
            let mut pos = 0;
            while pos < stream.len() {
                let n = 1 + rng.below(96) as usize;
                let end = (pos + n).min(stream.len());
                let ea = a.push(&stream[pos..end]);
                let eb = b.push_ref(&stream[pos..end]);
                let ctx = format!("iter={iter} pos={pos}");
                assert_eq!(ea, eb, "events {ctx}");
                assert_vif_eq(&a, &b, &ctx);
                pos = end;
            }
        }
    }

    /// Generic fast path (MODE 0, CL >= WL, MASK/ROW/COL) against the reference: all the
    /// UNPACK formats, M, USN, FLG and varied vector counts (0 = 256).
    #[test]
    fn unpack_fast_path_matches_ref() {
        let mut rng = Rng(0x0bad_cafe_f00d_1234);
        for iter in 0..300 {
            let wl = 1 + rng.below(4) as u32;
            let cl = wl + rng.below(4) as u32;
            let mut stream = vec![hdr(0x01, 0, cl | (wl << 8)), hdr(0x05, 0, 0), hdr(0x20, 0, 0), rng.next() as u32];
            stream.push(hdr(0x30, 0, 0));
            stream.extend((0..4).map(|_| rng.next() as u32));
            stream.push(hdr(0x31, 0, 0));
            stream.extend((0..4).map(|_| rng.next() as u32));
            for _ in 0..40 {
                let cmd = 0x60 | rng.below(32) as u32;
                let num = if rng.below(8) == 0 { 0 } else { 1 + rng.below(24) as u32 };
                let flg = if rng.below(2) == 0 { 0x8000 } else { 0 };
                stream.push(hdr(cmd, num, rng.below(0x400) as u32 | flg));
                for _ in 0..unpack_words(cmd, num, cl, wl) {
                    stream.push(rng.next() as u32);
                }
            }
            let mut a = Vif1::new();
            let mut b = Vif1::new();
            for (x, y) in a.mem.chunks_exact_mut(8).zip(b.mem.chunks_exact_mut(8)) {
                let v = rng.next().to_le_bytes();
                x.copy_from_slice(&v);
                y.copy_from_slice(&v);
            }
            let ea = a.push(&stream);
            let eb = b.push_ref(&stream);
            let ctx = format!("iter={iter}");
            assert_eq!(ea, eb, "events {ctx}");
            assert_vif_eq(&a, &b, &ctx);
        }
    }

    /// V4-32 fast path (without mask or MODE, CL >= WL) against the reference:
    /// CL/WL, FLG/TOPS and varied vector counts (0 = 256).
    #[test]
    fn v4_32_fast_path_matches_ref() {
        let mut rng = Rng(0x1357_9bdf_2468_ace0);
        for iter in 0..300 {
            let mut a = Vif1::new();
            let mut b = Vif1::new();
            for (x, y) in a.mem.chunks_exact_mut(8).zip(b.mem.chunks_exact_mut(8)) {
                let v = rng.next().to_le_bytes();
                x.copy_from_slice(&v);
                y.copy_from_slice(&v);
            }
            let mut stream = Vec::new();
            for _ in 0..(1 + rng.below(6)) {
                let wl = 1 + rng.below(4) as u32;
                let cl = wl + rng.below(4) as u32; // CL >= WL
                stream.push(hdr(0x01, 0, cl | (wl << 8)));
                stream.push(hdr(0x03, 0, rng.below(0x400) as u32)); // BASE
                stream.push(hdr(0x02, 0, rng.below(0x400) as u32)); // OFFSET : TOPS = BASE
                for _ in 0..(1 + rng.below(4)) {
                    let num = if rng.below(8) == 0 { 0 } else { 1 + rng.below(40) as u32 };
                    let flg = if rng.below(2) == 0 { 0x8000 } else { 0 };
                    stream.push(hdr(0x6c, num, rng.below(0x400) as u32 | flg));
                    for _ in 0..unpack_words(0x6c, num, cl, wl) {
                        stream.push(rng.next() as u32);
                    }
                }
            }
            let ea = a.push(&stream);
            let eb = b.push_ref(&stream);
            assert_eq!(ea, eb, "iter={iter}");
            assert_vif_eq(&a, &b, &format!("iter={iter}"));
        }
    }

    /// Explicit random differential, old (`FFX_FAST_VIF=0`) / fast
    /// (`=1`) on streams mixing all the codes, masks, STROW/STCOL and STCYCL.
    #[test]
    fn fast_matches_old_random_streams() {
        let mut rng = Rng(0x7a11_0f31_c0de_5511);
        for iter in 0..120 {
            let stream = gen_stream(&mut rng, 3000);
            let mut a = Vif1::new();
            let mut b = Vif1::new();
            for (x, y) in a.mem.chunks_exact_mut(8).zip(b.mem.chunks_exact_mut(8)) {
                let v = rng.next().to_le_bytes();
                x.copy_from_slice(&v);
                y.copy_from_slice(&v);
            }
            let mut pos = 0;
            while pos < stream.len() {
                let n = 1 + rng.below(128) as usize;
                let end_value = (pos + n).min(stream.len());
                let ea = a.push_mode(&stream[pos..end_value], false);
                let eb = b.push_mode(&stream[pos..end_value], true);
                let ctx = format!("random iter={iter} pos={pos}");
                assert_eq!(ea, eb, "events {ctx}");
                assert_vif_eq(&a, &b, &ctx);
                pos = end_value;
            }
        }
        // The four targeted formats must really be exercised (stats()).
        let mut a = Vif1::new();
        let mut b = Vif1::new();
        let mut stream_value = vec![hdr(0x01, 0, 4 | (4 << 8)), hdr(0x20, 0, 0), 0x1b_e7_72_4c];
        for cmd in [0x6cu32, 0x75, 0x6e, 0x78] {
            stream_value.push(hdr(cmd, 5, 0x8000));
            let n = unpack_words(cmd, 5, 4, 4);
            stream_value.extend((0..n).map(|_| rng.next() as u32));
        }
        let ea = a.push_mode(&stream_value, false);
        let eb = b.push_mode(&stream_value, true);
        assert_eq!(ea, eb, "events four formats");
        assert_vif_eq(&a, &b, "four formats");
        assert!(
            b.fast_count.iter().all(|&n| n == 1),
            "all three loops must be taken: {:?}",
            b.fast_count
        );
    }

    /// Back-to-back micro-bench of the four dominant formats:
    /// `cargo test -p ps2-rt --release -- --ignored --nocapture bench_vif2_formats`.
    #[test]
    #[ignore]
    fn bench_vif2_formats() {
        let mut rng = Rng(9);
        for cmd in [0x6cu32, 0x75, 0x6e, 0x78] {
            let mut stream_value = vec![hdr(0x20, 0, 0), 0x9249_6db6, hdr(0x30, 0, 0), 0, 0, 0, 0, hdr(0x31, 0, 0), 1, 2, 3, 4];
            for _ in 0..5000 {
                stream_value.push(hdr(cmd, 32, 0x8000));
                let n = unpack_words(cmd, 32, 1, 1);
                stream_value.extend((0..n).map(|_| rng.next() as u32));
            }
            // Alternating back-to-back (A/B/A/B…): on a shared machine, the minimum
            // over several pairs is the only relatively stable figure.
            let (mut before_value, mut after) = (Vec::new(), Vec::new());
            Vif1::new().push_mode(&stream_value, false);
            Vif1::new().push_mode(&stream_value, true);
            for _ in 0..7 {
                let t = Instant::now();
                let mut a = Vif1::new();
                a.push_mode(&stream_value, false);
                before_value.push(t.elapsed());
                let t = Instant::now();
                let mut b = Vif1::new();
                b.push_mode(&stream_value, true);
                after.push(t.elapsed());
                assert!(a.mem == b.mem, "identical memory for cmd=0x{cmd:02x}");
            }
            before_value.sort();
            after.sort();
            eprintln!(
                "bench vif2 cmd={cmd:02x} x5000: before(min) {:?} after(min) {:?} before(med) {:?} after(med) {:?}",
                before_value[0], after[0], before_value[3], after[3]
            );
        }
    }

    /// Micro-benchmark : `cargo test -p ps2-rt --release -- --ignored --nocapture bench_vif1`.
    #[test]
    #[ignore]
    fn bench_vif1() {
        let mut rng = Rng(7);
        let mut stream = Vec::new();
        for i in 0..20_000u32 {
            // UNPACK V4-32, 64 vectors, variable address (write into the VU1 memory).
            stream.push(hdr(0x6c, 64, i & 0x3ff));
            for _ in 0..256 {
                stream.push(rng.next() as u32);
            }
        }
        let t = Instant::now();
        let mut a = Vif1::new();
        a.push(&stream);
        let tn = t.elapsed();
        let t = Instant::now();
        let mut b = Vif1::new();
        b.push_ref(&stream);
        let tr: Duration = t.elapsed();
        assert!(a.mem == b.mem);
        eprintln!("Vif1::push (UNPACK V4-32 x20000 x64 vectors): before {tr:?}, after {tn:?}");
    }
}

/// True if the VIF1 must stop on a bit i (only with the faithful DMAC,
/// which can clear the stop; see `push_mode`).
#[inline]
fn stop_bit_i() -> bool {
    crate::dmac::active_value()
}

/// Tests and micro-bench of the gs3 agent: masked UNPACK 0x78 / 0x75 in the FFX_GS3 version.
#[cfg(test)]
mod tests_gs3 {
    use super::*;

    fn random(state_value: &mut u64) -> u64 {
        *state_value ^= *state_value << 13;
        *state_value ^= *state_value >> 7;
        *state_value ^= *state_value << 17;
        *state_value
    }

    /// Bit-for-bit equality (complete VU1 memory) over thousands of configurations
    /// MASK/ROW/COL/CL/WL/payload (payload sometimes too short), then timing.
    #[test]
    fn unpack_masks_gs3_equal_origin_and_bench() {
        let mut e = 0x1234_5678_9abc_def1u64;
        let mut base = Vif1::new();
        for trial in 0..20_000 {
            for w in base.mem.chunks_mut(4) {
                w.copy_from_slice(&(random(&mut e) as u32).to_le_bytes());
            }
            base.mask = random(&mut e) as u32;
            if trial % 4 == 0 {
                base.mask &= 0xaaaa_aaaa;
            }
            base.row = core::array::from_fn(|_| random(&mut e) as u32);
            base.col = core::array::from_fn(|_| random(&mut e) as u32);
            let wl = 1 + (random(&mut e) % 6) as usize;
            let cl = wl + (random(&mut e) % 4) as usize;
            let count = (random(&mut e) % 70) as usize;
            let addr0 = (random(&mut e) % 1024) as usize;
            let usn = random(&mut e) & 1 == 0;
            let n_words = (random(&mut e) % (count as u64 * 3 + 2)) as usize;
            let payload: Vec<u32> = (0..n_words).map(|_| random(&mut e) as u32).collect();
            let (mut a, mut b) = (Vif1::new(), Vif1::new());
            for v in [&mut a, &mut b] {
                v.mem.copy_from_slice(&base.mem);
                v.mask = base.mask;
                v.row = base.row;
                v.col = base.col;
            }
            a.unpack_v3_32_mask(addr0, count, cl, wl, &payload);
            b.unpack_v3_32_mask_gs3(addr0, count, cl, wl, &payload);
            assert!(a.mem == b.mem, "0x78 gap trial {trial}");
            a.mem.copy_from_slice(&base.mem);
            b.mem.copy_from_slice(&base.mem);
            a.unpack_v2_16_mask(addr0, count, cl, wl, usn, &payload);
            b.unpack_v2_16_mask_gs3(addr0, count, cl, wl, usn, &payload);
            assert!(a.mem == b.mem, "0x75 gap trial {trial}");
        }
        // bench: 1 M vectors 0x78 with a real mask (w not written: spec 3 on lane w)
        let payload: Vec<u32> = (0..3000).map(|_| random(&mut e) as u32).collect();
        let (mut a, mut b) = (Vif1::new(), Vif1::new());
        for v in [&mut a, &mut b] {
            v.mask = 0xc0c0_c0c0;
            v.row = [1, 2, 3, 4];
        }
        let iters = 3000;
        let t = std::time::Instant::now();
        for _ in 0..iters {
            a.unpack_v3_32_mask(0, 1000, 4, 4, &payload);
        }
        let t0 = t.elapsed();
        let t = std::time::Instant::now();
        for _ in 0..iters {
            b.unpack_v3_32_mask_gs3(0, 1000, 4, 4, &payload);
        }
        let t1 = t.elapsed();
        let t = std::time::Instant::now();
        for _ in 0..iters {
            a.unpack_v2_16_mask(0, 1000, 4, 4, true, &payload);
        }
        let u0 = t.elapsed();
        let t = std::time::Instant::now();
        for _ in 0..iters {
            b.unpack_v2_16_mask_gs3(0, 1000, 4, 4, true, &payload);
        }
        let u1 = t.elapsed();
        let per = |d: std::time::Duration| d.as_nanos() as f64 / (iters as f64 * 1000.0);
        eprintln!("GS3 unpack 0x78: origin {:.2} ns/vec, gs3 {:.2}; 0x75: origin {:.2}, gs3 {:.2}", per(t0), per(t1), per(u0), per(u1));
    }
}
