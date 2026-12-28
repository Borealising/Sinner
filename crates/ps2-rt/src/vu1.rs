//! VU1 microprogram interpreter (PS2).
//!
//! VU1 executes a 16 KB microprogram: each instruction takes 8 bytes,
//! low word = instruction (FMAC or integer), high word = FMAC + flags
//! I(31) E(30) M(29) D(28) T(27). VU1 has its own 32 float registers,
//! 16 integer registers, accumulator, Q, I, P, R, and 16 KB of data memory.
//!
//! `run` executes from `entry` (bytes) up to the E bit (delay slot included),
//! and pushes the GIF quadwords sent by XGKICK into `out` (to pass to Gs::feed).

use crate::{ps2_fadd, ps2_fdiv, ps2_fmul, ps2_frsqrt, ps2_fsqrt, ps2_fsub};

pub const VU1_MICRO_SIZE: usize = 16 * 1024;
pub const VU1_MEM_SIZE: usize = 16 * 1024;

/// Persistent VU1 state (registers, accumulator, Q, I, P, R). It survives between
/// two MSCALs: only `Default` (state creation) resets it.
#[derive(Clone)]
pub struct State {
    vf: [[f32; 4]; 32],
    vi: [u16; 16],
    acc: [f32; 4],
    q: f32,
    i: f32,
    p: f32,
    r: u32,
    /// 24-bit clipping register (historically 4 x 6 bits).
    clip: u32,
    /// MAC flags (16 bits): bits 0-3 = zero component, 4-7 = negative.
    mac: u16,
    status: u32,
    /// Current TOP (VIF1 register exposed by XTOP).
    pub top: u16,
    /// Current ITOP (exposed by XITOP).
    pub itop: u16,
    /// Resume address for MSCNT: instruction following the previous end (bit E).
    pub next_pc: u32,
    /// Cycle counter (one instruction = one cycle).
    pub cycle: u64,
    /// Pending division: (value, cycle of availability). On the real VU1,
    /// Q is only updated 7 cycles after the DIV; the FFX microcode pipes the
    /// divisions and deliberately reads the old Q.
    pub q_hang: Option<(f32, u64)>,
    /// Pending EFU result (P), same mechanism.
    pub p_hang: Option<(f32, u64)>,
}

impl Default for State {
    fn default() -> Self {
        let mut st = State {
            vf: [[0.0; 4]; 32],
            vi: [0; 16],
            acc: [0.0; 4],
            q: 0.0,
            i: 0.0,
            p: 0.0,
            r: 0,
            mac: 0,
            status: 0,
            top: 0,
            itop: 0,
            next_pc: 0,
            cycle: 0,
            q_hang: None,
            p_hang: None,
            clip: 0,
        };
        // vf0 is wired to (0, 0, 0, 1.0) on the VU: the microcode uses it as a
        // constant 1.0.
        st.vf[0] = [0.0, 0.0, 0.0, 1.0];
        st
    }
}

#[inline]
fn rd32(buf: &[u8], off: usize) -> u32 {
    u32::from_le_bytes([buf[off], buf[off + 1], buf[off + 2], buf[off + 3]])
}

#[inline]
fn wr32(buf: &mut [u8], off: usize, v: u32) {
    buf[off..off + 4].copy_from_slice(&v.to_le_bytes());
}

#[inline]
    pub fn getf(st: &State, r: usize) -> [f32; 4] {
        // VF0 is wired to (0, 0, 0, 1): never read from the register file.
        if (r & 31) == 0 {
            return [0.0, 0.0, 0.0, 1.0];
        }
        st.vf[r & 31]
    }

impl State {
    /// Validates Q if its latency has elapsed.
    #[inline]
    pub fn tick(&mut self) {
        self.cycle += 1;
        if let Some((v, at)) = self.q_hang {
            if self.cycle >= at {
                self.q = v;
                self.q_hang = None;
            }
        }
        if let Some((v, at)) = self.p_hang {
            if self.cycle >= at {
                self.p = v;
                self.p_hang = None;
            }
        }
    }

    #[inline]
    fn set_q(&mut self, v: f32, latency: u64) {
        // A new DIV first validates the previous one (PCSX2 behaviour).
        if let Some((old, _)) = self.q_hang.take() {
            self.q = old;
        }
        self.q_hang = Some((v, self.cycle + latency));
    }

    #[inline]
    fn set_p(&mut self, v: f32, latency: u64) {
        if let Some((old, _)) = self.p_hang.take() {
            self.p = old;
        }
        self.p_hang = Some((v, self.cycle + latency));
    }

    /// Reading of Q: flags the reads made while a division is pending
    /// (the pipeline then deliberately reads the old value).
    #[inline]
    fn read_q(&self) -> f32 {
        if self.q_hang.is_some() {
            crate::Q_OLD.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }
        self.q
    }

    #[inline]
    fn wait_q(&mut self) {
        if let Some((v, _)) = self.q_hang.take() {
            self.q = v;
        }
    }

    #[inline]
    fn wait_p(&mut self) {
        if let Some((v, _)) = self.p_hang.take() {
            self.p = v;
        }
    }
}

#[inline]
fn setf(st: &mut State, r: usize, v: [f32; 4], mask: u8) {
    // The destination field is coded x = bit 24 ... w = bit 21: the high bit therefore stands for x. Testing `1 << k` wrote
    // into the mirror component (.x -> w), which destroyed all the partial writes
    // (positions) while leaving .xyzw correct.
    if r & 31 == 0 {
        return; // vf0 is read-only
    }
    let d = &mut st.vf[r & 31];
    for k in 0..4 {
        if mask & (8 >> k) != 0 {
            d[k] = v[k];
        }
    }
}

#[inline]
fn bc_of(v: [f32; 4], c: u8) -> [f32; 4] {
    [v[(c & 3) as usize]; 4]
}

/// Updates the MAC flags after an arithmetic operation.
/// bits 0..3: zero component; bits 4..7: negative component.
/// Components outside the mask are forced to 0 (neither zero nor negative).
#[inline]
fn mac_update(st: &mut State, r: [f32; 4], mask: u8) {
    let mut m: u16 = 0;
    for k in 0..4 {
        if mask & (8 >> k) != 0 {
            if r[k] == 0.0 {
                m |= 1 << (3 - k);
            }
            if r[k].is_sign_negative() {
                m |= 1 << (7 - k);
            }
        }
    }
    st.mac = m;
}

/// Executes the microprogram with state `st` (persistent between calls).
/// Returns the number of instructions executed; the XGKICK packets go into `out`.
pub fn run(
    st: &mut State,
    micro: &[u8],
    mem: &mut [u8],
    entry: u32,
    max_steps: u64,
    out: &mut Vec<u128>,
) -> u64 {
    let mut pc = (entry as usize) & 0x1ff8;
    let mut steps = 0u64;
    // FFX_VU1_TRACE=1: histogram of the execution PCs (to see where an execution
    // that hits the stall goes around in circles).
    let ptrace = std::env::var_os("FFX_VU1_PCTRACE").is_some();
    let mut hist: Option<std::collections::HashMap<usize, u64>> =
        if std::env::var_os("FFX_VU1_TRACE").is_some() || ptrace { Some(Default::default()) } else { None };
    // Pending branch: applied after the delay slot.
    let mut delay: Option<usize> = None;
    // End of program reached: one more instruction is still executed (delay slot).
    let mut end_pending = false;
    // Instruction trace (FFX_VU1_ITRACE=1): geometry kernel 0x2a0 only.
    let mut trace_on = std::env::var_os("FFX_VU1_ITRACE").is_some()
        && entry == 0x2a0
        && crate::ITRACE_ARMED.load(std::sync::atomic::Ordering::Relaxed)
        && !std::env::var_os("FFX_VU1_ITRACE_DONE").is_some();
    let mut trace_lines: Vec<String> = Vec::new();
    // Probe: who writes into the low zone of the data memory?
    let watch_low = std::env::var_os("FFX_DMA_WATCH").is_some();
    let mut shadow = [0u8; 0x40];
    if watch_low {
        shadow.copy_from_slice(&mem[..0x40]);
    }
    static LOWLOG_VU: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let mut loop3a8: u32 = 0;
    if trace_on {
        let mut h = String::from("ITRACE ENTRY\n");
        for (r, v) in st.vf.iter().enumerate() {
            h.push_str(&format!(
                "vf{r:02}={:08x},{:08x},{:08x},{:08x}\n",
                v[0].to_bits(), v[1].to_bits(), v[2].to_bits(), v[3].to_bits()
            ));
        }
        h.push_str(&format!("vi={:?}\n", st.vi));
        h.push_str(&format!(
            "acc={:08x},{:08x},{:08x},{:08x} q={:08x} p={:08x} mac={:04x} clip={:06x} status={:08x} top=0x{:03x} itop=0x{:03x}\n",
            st.acc[0].to_bits(), st.acc[1].to_bits(), st.acc[2].to_bits(), st.acc[3].to_bits(),
            st.q.to_bits(), st.p.to_bits(), st.mac, st.clip, st.status, st.top, st.itop
        ));
        eprintln!("{h}");
        let _ = std::fs::write("/tmp/ffxw/h/vu1_entry.bin", &mem[..]);
    }

    while steps < max_steps {
        steps += 1;
        // VU1 clock: validates the piped results (Q, P) before reading.
        st.tick();
        if let Some(h) = hist.as_mut() {
            *h.entry(pc).or_insert(0) += 1;
        }
        if pc == 0x3a8 {
            loop3a8 += 1;
        }
        let snap = if trace_on {
            Some((st.vf, st.vi, st.acc, st.q, st.mac, st.clip, mem.to_vec(), pc))
        } else {
            None
        };
        let hi = rd32(micro, pc + 4);
        let lo = rd32(micro, pc);
        let is_i = hi & 0x8000_0000 != 0;
        let e_bit = hi & 0x4000_0000 != 0;

        let mut target: Option<usize> = None;

        if is_i {
            // Low word = floating constant loaded into I.
            st.i = f32::from_bits(lo);
        } else {
            exec_upper(st, hi);
            exec_lower(st, lo, pc, mem, &mut target, out);
        }

        let mut npc = (pc + 8) & 0x1ff8;
        if let Some(t) = delay.take() {
            npc = t;
        }
        if let Some(t) = target {
            delay = Some(t);
        }
        if watch_low {
            // Targeted destructive writes: pc 0x440 (0x20-0x2f) and 0x4e8 (0x10-0x17).
            let mut button_value = false;
            for k in 0..0x40 {
                if mem[k] != shadow[k] {
                    button_value = true;
                    if LOWLOG_VU.fetch_add(1, std::sync::atomic::Ordering::Relaxed) < 40 {
                        eprintln!(
                            "VU1-LOWWRITE source=VU pc=0x{pc:04x} mem[0x{k:02x}]=0x{:02x}",
                            mem[k]
                        );
                    }
                }
            }
            let target_value = (pc == 0x440 || pc == 0x4e8) && button_value;
            if target_value {
                use std::sync::atomic::{AtomicUsize, Ordering};
                static REP: AtomicUsize = AtomicUsize::new(0);
                if REP.fetch_add(1, Ordering::Relaxed) < 5 {
                    let top = st.top as usize;
                    let q = |n: usize| {
                        let b = (n * 16) & (VU1_MEM_SIZE - 1);
                        format!(
                            "0x{:08x},0x{:08x},0x{:08x},0x{:08x}",
                            rd32(mem, b), rd32(mem, b + 4), rd32(mem, b + 8), rd32(mem, b + 12)
                        )
                    };
                    eprintln!(
                        "VU-DESTRUCT pc=0x{pc:04x} entry=0x{entry:03x} top=0x{top:03x} loops_0x3a8={loop3a8} vi10=0x{:03x} vi={:?}",
                        st.vi[10], st.vi
                    );
                    eprintln!(
                        "VU-DESTRUCT header TOP+0=[{}] TOP+1=[{}]",
                        q(top),
                        q(top + 1)
                    );
                }
            }
            shadow.copy_from_slice(&mem[..0x40]);
        }
        st.vi[0] = 0;
        if let Some((ovf, ovi, oacc, oq, omac, oclip, omem, opc)) = snap {
            let mut d = format!("T pc=0x{opc:04x}");
            for r in 0..32 {
                if st.vf[r].map(|x| x.to_bits()) != ovf[r].map(|x| x.to_bits()) {
                    let v = st.vf[r];
                    d.push_str(&format!(
                        " vf{r}=[{:08x},{:08x},{:08x},{:08x}]",
                        v[0].to_bits(), v[1].to_bits(), v[2].to_bits(), v[3].to_bits()
                    ));
                }
            }
            for r in 0..16 {
                if st.vi[r] != ovi[r] {
                    d.push_str(&format!(" vi{r}=0x{:04x}", st.vi[r]));
                }
            }
            if st.acc.map(|x| x.to_bits()) != oacc.map(|x| x.to_bits()) {
                d.push_str(&format!(
                    " acc=[{:08x},{:08x},{:08x},{:08x}]",
                    st.acc[0].to_bits(), st.acc[1].to_bits(), st.acc[2].to_bits(), st.acc[3].to_bits()
                ));
            }
            if st.q.to_bits() != oq.to_bits() {
                d.push_str(&format!(" q={:08x}", st.q.to_bits()));
            }
            if st.mac != omac {
                d.push_str(&format!(" mac={:04x}", st.mac));
            }
            if st.clip != oclip {
                d.push_str(&format!(" clip={:06x}", st.clip));
            }
            let mut n = 0;
            for k in 0..mem.len() / 4 {
                if rd32(mem, k * 4) != rd32(&omem, k * 4) {
                    d.push_str(&format!(" mem[0x{:04x}]=0x{:08x}", k * 4, rd32(mem, k * 4)));
                    n += 1;
                    if n > 6 {
                        break;
                    }
                }
            }
            trace_lines.push(d);
            if trace_lines.len() >= 4000 {
                trace_on = false;
            }
        }

        pc = npc;

        if e_bit {
            end_pending = true;
        } else if end_pending {
            // Normal end: `pc` is already the instruction following the delay
            // slot. This is where MSCNT must resume.
            st.next_pc = pc as u32;
            break;
        }
    }

    // Trace: printed if an aberrant kick was seen (only once per run).
    if !trace_lines.is_empty()
        && crate::ITRACE_WANT.load(std::sync::atomic::Ordering::Relaxed)
        && !crate::ITRACE_PRINTED.swap(true, std::sync::atomic::Ordering::Relaxed)
    {
        eprintln!("ITRACE 4000/{} instructions (entry=0x{entry:03x})", trace_lines.len());
        for l in &trace_lines {
            eprintln!("{l}");
        }
        crate::ITRACE_WANT.store(false, std::sync::atomic::Ordering::Relaxed);
    }

    let _ = ps2_fadd(0.0, 0.0);
    // FFX_VU1_PCTRACE=N: histogram EVEN when the execution ends normally
    // (the usual histogram is only printed on a stall). Also prints the
    // integer registers at exit, which carry the packet pointers.
    if ptrace {
        use std::sync::atomic::{AtomicU32, Ordering};
        static SHOWN: AtomicU32 = AtomicU32::new(0);
        let max: u32 = std::env::var("FFX_VU1_PCTRACE").ok().and_then(|v| v.parse().ok()).unwrap_or(3);
        let n = SHOWN.fetch_add(1, Ordering::Relaxed);
        if n < max {
            if let Some(h) = hist.as_ref() {
                let mut v: Vec<(usize, u64)> = h.iter().map(|(k, c)| (*k, *c)).collect();
                v.sort_unstable_by_key(|(_, c)| std::cmp::Reverse(*c));
                let top: Vec<String> = v.iter().take(10).map(|(p, c)| format!("0x{p:04x}:{c}")).collect();
                let vis: Vec<String> = (1..10).map(|k| format!("vi{k}=0x{:04x}", st.vi[k])).collect();
                eprintln!(
                    "VU1-PC #{n} entry=0x{entry:04x} steps={steps} distincts={} top={} | {}",
                    v.len(),
                    top.join(" "),
                    vis.join(" ")
                );
            }
        }
    }
    if let Some(h) = hist {
        if steps >= max_steps {
            use std::sync::atomic::{AtomicU32, Ordering};
            static SHOWN: AtomicU32 = AtomicU32::new(0);
            if SHOWN.fetch_add(1, Ordering::Relaxed) < 2 {
                let mut v: Vec<(usize, u64)> = h.into_iter().collect();
                v.sort_unstable_by_key(|(_, n)| std::cmp::Reverse(*n));
                let top: Vec<String> = v.iter().take(6).map(|(p, n)| format!("0x{p:04x}:{n}")).collect();
                eprintln!("VU1-LOOP entry=0x{entry:04x} instrs_distinct={} top={}", v.len(), top.join(" "));
            }
        }
    }
    steps
}

// ---------------------------------------------------------------- FMAC (upper word)

fn exec_upper(st: &mut State, w: u32) {
    let f = w & 0x3f;
    let ft = ((w >> 16) & 31) as usize;
    let fs = ((w >> 11) & 31) as usize;
    let fd = ((w >> 6) & 31) as usize;
    let mask = ((w >> 21) & 0xf) as u8;
    let c = (w & 3) as u8;
    let a = getf(st, fs);
    let b = getf(st, ft);
    let bc = bc_of(b, c);

    match f {
        0x00..=0x1b => {
            let op = (f >> 2) as usize;
            let r = match op {
                0 => [ps2_fadd(a[0], bc[0]), ps2_fadd(a[1], bc[1]), ps2_fadd(a[2], bc[2]), ps2_fadd(a[3], bc[3])],
                1 => [ps2_fsub(a[0], bc[0]), ps2_fsub(a[1], bc[1]), ps2_fsub(a[2], bc[2]), ps2_fsub(a[3], bc[3])],
                2 => {
                    let p = [ps2_fmul(a[0], bc[0]), ps2_fmul(a[1], bc[1]), ps2_fmul(a[2], bc[2]), ps2_fmul(a[3], bc[3])];
                    let r = [ps2_fadd(st.acc[0], p[0]), ps2_fadd(st.acc[1], p[1]), ps2_fadd(st.acc[2], p[2]), ps2_fadd(st.acc[3], p[3])];
                    st.acc = r;
                    r
                }
                3 => {
                    let p = [ps2_fmul(a[0], bc[0]), ps2_fmul(a[1], bc[1]), ps2_fmul(a[2], bc[2]), ps2_fmul(a[3], bc[3])];
                    let r = [ps2_fsub(st.acc[0], p[0]), ps2_fsub(st.acc[1], p[1]), ps2_fsub(st.acc[2], p[2]), ps2_fsub(st.acc[3], p[3])];
                    st.acc = r;
                    r
                }
                4 => [
                    if a[0] > bc[0] { a[0] } else { bc[0] },
                    if a[1] > bc[1] { a[1] } else { bc[1] },
                    if a[2] > bc[2] { a[2] } else { bc[2] },
                    if a[3] > bc[3] { a[3] } else { bc[3] },
                ],
                5 => [
                    if a[0] < bc[0] { a[0] } else { bc[0] },
                    if a[1] < bc[1] { a[1] } else { bc[1] },
                    if a[2] < bc[2] { a[2] } else { bc[2] },
                    if a[3] < bc[3] { a[3] } else { bc[3] },
                ],
                _ => [ps2_fmul(a[0], bc[0]), ps2_fmul(a[1], bc[1]), ps2_fmul(a[2], bc[2]), ps2_fmul(a[3], bc[3])],
            };
            // MAC: arithmetic operations only (not MAX/MINI).
            if op <= 3 || op >= 6 {
                mac_update(st, r, mask);
            }
            setf(st, fd, r, mask);
        }
        0x1c => {
                    let q = st.read_q();
                    setf(st, fd, [ps2_fmul(a[0], q), ps2_fmul(a[1], q), ps2_fmul(a[2], q), ps2_fmul(a[3], q)], mask)
                }
        0x1d => {
            let i = [st.i; 4];
            setf(
                st,
                fd,
                [
                    if a[0] > i[0] { a[0] } else { i[0] },
                    if a[1] > i[1] { a[1] } else { i[1] },
                    if a[2] > i[2] { a[2] } else { i[2] },
                    if a[3] > i[3] { a[3] } else { i[3] },
                ],
                mask,
            )
        }
        0x1e => setf(st, fd, [ps2_fmul(a[0], st.i), ps2_fmul(a[1], st.i), ps2_fmul(a[2], st.i), ps2_fmul(a[3], st.i)], mask),
        0x1f => {
            let i = [st.i; 4];
            setf(
                st,
                fd,
                [
                    if a[0] < i[0] { a[0] } else { i[0] },
                    if a[1] < i[1] { a[1] } else { i[1] },
                    if a[2] < i[2] { a[2] } else { i[2] },
                    if a[3] < i[3] { a[3] } else { i[3] },
                ],
                mask,
            )
        }
        0x20..=0x27 => {
            let op = (f - 0x20) as usize;
            let bv = match op {
                0 => st.q,
                1 => st.q,
                2 => st.i,
                3 => st.i,
                4 => st.q,
                5 => st.q,
                6 => st.i,
                _ => st.i,
            };
            let b4 = [bv; 4];
            let r = match op {
                0 => [ps2_fadd(a[0], b4[0]), ps2_fadd(a[1], b4[1]), ps2_fadd(a[2], b4[2]), ps2_fadd(a[3], b4[3])],
                1 => {
                    let p = [ps2_fmul(a[0], b4[0]), ps2_fmul(a[1], b4[1]), ps2_fmul(a[2], b4[2]), ps2_fmul(a[3], b4[3])];
                    let r = [ps2_fadd(st.acc[0], p[0]), ps2_fadd(st.acc[1], p[1]), ps2_fadd(st.acc[2], p[2]), ps2_fadd(st.acc[3], p[3])];
                    st.acc = r;
                    r
                }
                2 => [ps2_fadd(a[0], b4[0]), ps2_fadd(a[1], b4[1]), ps2_fadd(a[2], b4[2]), ps2_fadd(a[3], b4[3])],
                3 => {
                    let p = [ps2_fmul(a[0], b4[0]), ps2_fmul(a[1], b4[1]), ps2_fmul(a[2], b4[2]), ps2_fmul(a[3], b4[3])];
                    let r = [ps2_fadd(st.acc[0], p[0]), ps2_fadd(st.acc[1], p[1]), ps2_fadd(st.acc[2], p[2]), ps2_fadd(st.acc[3], p[3])];
                    st.acc = r;
                    r
                }
                4 => [ps2_fsub(a[0], b4[0]), ps2_fsub(a[1], b4[1]), ps2_fsub(a[2], b4[2]), ps2_fsub(a[3], b4[3])],
                5 => {
                    let p = [ps2_fmul(a[0], b4[0]), ps2_fmul(a[1], b4[1]), ps2_fmul(a[2], b4[2]), ps2_fmul(a[3], b4[3])];
                    let r = [ps2_fsub(st.acc[0], p[0]), ps2_fsub(st.acc[1], p[1]), ps2_fsub(st.acc[2], p[2]), ps2_fsub(st.acc[3], p[3])];
                    st.acc = r;
                    r
                }
                6 => [ps2_fsub(a[0], b4[0]), ps2_fsub(a[1], b4[1]), ps2_fsub(a[2], b4[2]), ps2_fsub(a[3], b4[3])],
                _ => {
                    let p = [ps2_fmul(a[0], b4[0]), ps2_fmul(a[1], b4[1]), ps2_fmul(a[2], b4[2]), ps2_fmul(a[3], b4[3])];
                    [ps2_fsub(st.acc[0], p[0]), ps2_fsub(st.acc[1], p[1]), ps2_fsub(st.acc[2], p[2]), ps2_fsub(st.acc[3], p[3])]
                }
            };
            if op == 5 || op == 7 {
                st.acc = r;
            }
            setf(st, fd, r, mask);
        }
        0x28..=0x2f => {
            let op = (f - 0x28) as usize;
            match op {
                0 => setf(st, fd, [ps2_fadd(a[0], b[0]), ps2_fadd(a[1], b[1]), ps2_fadd(a[2], b[2]), ps2_fadd(a[3], b[3])], mask),
                1 => {
                    let p = [ps2_fmul(a[0], b[0]), ps2_fmul(a[1], b[1]), ps2_fmul(a[2], b[2]), ps2_fmul(a[3], b[3])];
                    let r = [ps2_fadd(st.acc[0], p[0]), ps2_fadd(st.acc[1], p[1]), ps2_fadd(st.acc[2], p[2]), ps2_fadd(st.acc[3], p[3])];
                    st.acc = r;
                    setf(st, fd, r, mask);
                }
                2 => setf(st, fd, [ps2_fmul(a[0], b[0]), ps2_fmul(a[1], b[1]), ps2_fmul(a[2], b[2]), ps2_fmul(a[3], b[3])], mask),
                3 => setf(
                    st,
                    fd,
                    [
                        if a[0] > b[0] { a[0] } else { b[0] },
                        if a[1] > b[1] { a[1] } else { b[1] },
                        if a[2] > b[2] { a[2] } else { b[2] },
                        if a[3] > b[3] { a[3] } else { b[3] },
                    ],
                    mask,
                ),
                4 => setf(st, fd, [ps2_fsub(a[0], b[0]), ps2_fsub(a[1], b[1]), ps2_fsub(a[2], b[2]), ps2_fsub(a[3], b[3])], mask),
                5 => {
                    let p = [ps2_fmul(a[0], b[0]), ps2_fmul(a[1], b[1]), ps2_fmul(a[2], b[2]), ps2_fmul(a[3], b[3])];
                    let r = [ps2_fsub(st.acc[0], p[0]), ps2_fsub(st.acc[1], p[1]), ps2_fsub(st.acc[2], p[2]), ps2_fsub(st.acc[3], p[3])];
                    st.acc = r;
                    setf(st, fd, r, mask);
                }
                6 => {
                    let t = [
                        ps2_fmul(a[1], b[2]),
                        ps2_fmul(a[2], b[0]),
                        ps2_fmul(a[0], b[1]),
                        ps2_fmul(a[3], b[3]),
                    ];
                    setf(st, fd, [ps2_fsub(st.acc[0], t[0]), ps2_fsub(st.acc[1], t[1]), ps2_fsub(st.acc[2], t[2]), ps2_fsub(st.acc[3], t[3])], mask);
                }
                _ => setf(
                    st,
                    fd,
                    [
                        if a[0] < b[0] { a[0] } else { b[0] },
                        if a[1] < b[1] { a[1] } else { b[1] },
                        if a[2] < b[2] { a[2] } else { b[2] },
                        if a[3] < b[3] { a[3] } else { b[3] },
                    ],
                    mask,
                ),
            }
        }
        0x3c..=0x3f => {
            let i = ((w >> 4) & 0x7c) | (w & 3);
            match i {
                0x00..=0x0f => {
                    let op = (i >> 2) as usize;
                    let bc = bc_of(b, c);
                    match op {
                        0 => st.acc = [ps2_fadd(a[0], bc[0]), ps2_fadd(a[1], bc[1]), ps2_fadd(a[2], bc[2]), ps2_fadd(a[3], bc[3])],
                        1 => st.acc = [ps2_fsub(a[0], bc[0]), ps2_fsub(a[1], bc[1]), ps2_fsub(a[2], bc[2]), ps2_fsub(a[3], bc[3])],
                        2 => {
                            let p = [ps2_fmul(a[0], bc[0]), ps2_fmul(a[1], bc[1]), ps2_fmul(a[2], bc[2]), ps2_fmul(a[3], bc[3])];
                            st.acc = [ps2_fadd(st.acc[0], p[0]), ps2_fadd(st.acc[1], p[1]), ps2_fadd(st.acc[2], p[2]), ps2_fadd(st.acc[3], p[3])];
                        }
                        _ => {
                            let p = [ps2_fmul(a[0], bc[0]), ps2_fmul(a[1], bc[1]), ps2_fmul(a[2], bc[2]), ps2_fmul(a[3], bc[3])];
                            st.acc = [ps2_fsub(st.acc[0], p[0]), ps2_fsub(st.acc[1], p[1]), ps2_fsub(st.acc[2], p[2]), ps2_fsub(st.acc[3], p[3])];
                        }
                    }
                }
                0x10..=0x13 => {
                    let scale = match i & 3 {
                        0 => 1.0,
                        1 => 16.0,
                        2 => 4096.0,
                        _ => 32768.0,
                    };
                    let mut r = [0.0f32; 4];
                    for k in 0..4 {
                        r[k] = crate::ps2_from_double(a[k].to_bits() as i32 as f64 * scale as f64);
                    }
                    setf(st, ft, r, mask);
                }
                0x14..=0x17 => {
                    crate::ITOF_N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    // ITOF0/4/12/15: DIVIDE by 1/16/4096/32768 (FTOI multiplies).
                    let scale = match i & 3 {
                        0 => 1.0,
                        1 => 1.0 / 16.0,
                        2 => 1.0 / 4096.0,
                        _ => 1.0 / 32768.0,
                    };
                    let mut r = [0.0f32; 4];
                    for k in 0..4 {
                        let v = crate::ps2_to_double(a[k]) * scale;
                        let v = v.clamp(i32::MIN as f64, i32::MAX as f64);
                        r[k] = f32::from_bits(v as i32 as u32);
                    }
                    setf(st, ft, r, mask);
                }
                0x18 => st.acc = [ps2_fmul(a[0], bc[0]), ps2_fmul(a[1], bc[1]), ps2_fmul(a[2], bc[2]), ps2_fmul(a[3], bc[3])],
                0x1c => {
                    let q = st.read_q();
                    st.acc = [ps2_fmul(a[0], q), ps2_fmul(a[1], q), ps2_fmul(a[2], q), ps2_fmul(a[3], q)];
                    mac_update(st, st.acc, 0xf);
                }
                0x1d => setf(st, ft, [a[0].abs(), a[1].abs(), a[2].abs(), a[3].abs()], mask),
                0x1e => { st.acc = [ps2_fmul(a[0], st.i), ps2_fmul(a[1], st.i), ps2_fmul(a[2], st.i), ps2_fmul(a[3], st.i)]; mac_update(st, st.acc, 0xf); }
                0x1f => {
                    // CLIP: compares x,y,z with |w| and pushes 6 new bits.
                    let lim = b[3].abs();
                    let mut n6: u32 = 0;
                    if a[0] > lim { n6 |= 1; }
                    if a[0] < -lim { n6 |= 2; }
                    if a[1] > lim { n6 |= 4; }
                    if a[1] < -lim { n6 |= 8; }
                    if a[2] > lim { n6 |= 16; }
                    if a[2] < -lim { n6 |= 32; }
                    st.clip = ((st.clip << 6) | n6) & 0x00ff_ffff;
                }
                0x20..=0x27 => {
                    let op = (i - 0x20) as usize;
                    let bv = if op == 2 || op == 3 || op == 6 || op == 7 { st.i } else { st.q };
                    let b4 = [bv; 4];
                    match op {
                        0 => st.acc = [ps2_fadd(a[0], b4[0]), ps2_fadd(a[1], b4[1]), ps2_fadd(a[2], b4[2]), ps2_fadd(a[3], b4[3])],
                        1 | 3 => {
                            let p = [ps2_fmul(a[0], b4[0]), ps2_fmul(a[1], b4[1]), ps2_fmul(a[2], b4[2]), ps2_fmul(a[3], b4[3])];
                            st.acc = if op == 1 {
                                [ps2_fadd(st.acc[0], p[0]), ps2_fadd(st.acc[1], p[1]), ps2_fadd(st.acc[2], p[2]), ps2_fadd(st.acc[3], p[3])]
                            } else {
                                [ps2_fadd(st.acc[0], p[0]), ps2_fadd(st.acc[1], p[1]), ps2_fadd(st.acc[2], p[2]), ps2_fadd(st.acc[3], p[3])]
                            };
                        }
                        4 => st.acc = [ps2_fsub(a[0], b4[0]), ps2_fsub(a[1], b4[1]), ps2_fsub(a[2], b4[2]), ps2_fsub(a[3], b4[3])],
                        _ => {
                            let p = [ps2_fmul(a[0], b4[0]), ps2_fmul(a[1], b4[1]), ps2_fmul(a[2], b4[2]), ps2_fmul(a[3], b4[3])];
                            st.acc = [ps2_fsub(st.acc[0], p[0]), ps2_fsub(st.acc[1], p[1]), ps2_fsub(st.acc[2], p[2]), ps2_fsub(st.acc[3], p[3])];
                        }
                    }
                }
                0x28 => st.acc = [ps2_fadd(a[0], b[0]), ps2_fadd(a[1], b[1]), ps2_fadd(a[2], b[2]), ps2_fadd(a[3], b[3])],
                0x29 => {
                    let p = [ps2_fmul(a[0], b[0]), ps2_fmul(a[1], b[1]), ps2_fmul(a[2], b[2]), ps2_fmul(a[3], b[3])];
                    st.acc = [ps2_fadd(st.acc[0], p[0]), ps2_fadd(st.acc[1], p[1]), ps2_fadd(st.acc[2], p[2]), ps2_fadd(st.acc[3], p[3])];
                }
                0x2a => st.acc = [ps2_fmul(a[0], b[0]), ps2_fmul(a[1], b[1]), ps2_fmul(a[2], b[2]), ps2_fmul(a[3], b[3])],
                0x2c => st.acc = [ps2_fsub(a[0], b[0]), ps2_fsub(a[1], b[1]), ps2_fsub(a[2], b[2]), ps2_fsub(a[3], b[3])],
                0x2d => {
                    let p = [ps2_fmul(a[0], b[0]), ps2_fmul(a[1], b[1]), ps2_fmul(a[2], b[2]), ps2_fmul(a[3], b[3])];
                    st.acc = [ps2_fsub(st.acc[0], p[0]), ps2_fsub(st.acc[1], p[1]), ps2_fsub(st.acc[2], p[2]), ps2_fsub(st.acc[3], p[3])];
                }
                0x2e => {
                    st.acc = [
                        ps2_fmul(a[1], b[2]),
                        ps2_fmul(a[2], b[0]),
                        ps2_fmul(a[0], b[1]),
                        ps2_fmul(a[3], b[3]),
                    ];
                }
                _ => {}
            }
        }
        _ => {}
    }
}

// -------------------------------------------------------------- instructions basses

#[allow(clippy::too_many_arguments)]
fn exec_lower(st: &mut State, w: u32, pc: usize, mem: &mut [u8], target: &mut Option<usize>, out: &mut Vec<u128>) {
    let op = w >> 25;
    let it = ((w >> 16) & 31) as usize;
    let is = ((w >> 11) & 31) as usize;
    let id = ((w >> 6) & 31) as usize;
    let mask = ((w >> 21) & 0xf) as u8;
    let imm11 = (((w & 0x7ff) as i32) << 21) >> 21;
    let bt = ((pc as i32 + 8 + imm11 * 8) as usize) & 0x1ff8;
    let imm15 = ((w & 0x7ff) | ((w >> 10) & 0x7800)) as i32;

    match op {
        // LQ: loads 4 floats (quadword) from the data memory.
        // Address in quadwords: (vi[is] + imm) & 0x3ff, i.e. *16 in bytes.
        // LQ has no mask field: the 4 components are loaded.
        0x00 => {
            let r = load_quad(mem, qaddr(st.vi[is] as i32 + imm11));
            setf(st, it, r, mask);
        }
        // SQ: stores 4 floats (quadword), same addressing as LQ, base = vi[it].
        0x01 => {
            let a = qaddr(st.vi[it] as i32 + imm11);
            let mut cur = load_quad(mem, a);
            let v = getf(st, is);
            for k in 0..4 {
                if mask & (8 >> k) != 0 {
                    cur[k] = v[k];
                }
            }
            store_quad(mem, a, cur);
        }
        // ILW: the 16 bits of the field (x/y/z/w) of the quadword (vi[is] + imm).
        0x04 => {
            let a = iaddr(st.vi[is] as i32 + imm11, mask);
            st.vi[it] = u16::from_le_bytes([mem[a], mem[a + 1]]);
        }
        // ISW: writes vi[it] into ALL the selected fields of the quadword.
        0x05 => {
            let base = st.vi[is] as i32 + imm11;
            let d = st.vi[it];
            for k in 0..4 {
                if mask & (8 >> k) == 0 {
                    continue;
                }
                let a = iaddr(base, 8 >> k);
                mem[a] = d as u8;
                mem[a + 1] = (d >> 8) as u8;
            }
        }
        0x08 => st.vi[it] = (st.vi[is] as i32 + imm15) as u16,
        0x09 => st.vi[it] = (st.vi[is] as i32 - imm15) as u16,
        0x10..=0x1c => {
            // Flag instructions. FC* work on the clipping register
            // (24 bits), FSC* on STATUS, FM* on the MAC flags.
            let imm = w & 0x00ff_ffff;
            match op {
                0x10 => st.vi[it] = u16::from((st.clip & 0x00ff_ffff) == imm),          // FCEQ
                0x11 => st.clip = imm,                                                  // FCSET
                0x12 => st.vi[it] = u16::from((st.clip & imm) != 0),                     // FCAND
                0x13 => st.vi[it] = u16::from(((st.clip | imm) & 0x00ff_ffff) == 0x00ff_ffff), // FCOR
                0x14 => st.vi[it] = u16::from(st.status == imm),                         // FSEQ
                0x15 => st.status = imm,                                                // FSSET
                0x16 => st.vi[it] = u16::from((st.status & imm) != 0),                   // FSAND
                0x17 => st.vi[it] = u16::from(((st.status | imm) & 0x00ff_ffff) == 0x00ff_ffff), // FSOR
                0x18 => st.vi[it] = u16::from((st.mac as u32) == (imm & 0xffff)),         // FMEQ
                0x1a => st.vi[it] = st.vi[is] & st.mac,                                 // FMAND
                0x1b => st.vi[it] = st.vi[is] | st.mac,                                 // FMOR
                0x1c => st.vi[it] = (st.clip & 0x0fff) as u16,                           // FCGET
                _ => {}
            }
        }
        0x20 => *target = Some(bt),
        0x21 => {
            // The return address is stored in INSTRUCTION UNITS (pc/8),
            // not in bytes: `jr vi15` multiplies it by 8. Storing bytes
            // jumped 8x too far (bal 0x1b0 -> vi15=0x1b8 -> jr 0x0dc0).
            st.vi[it] = ((pc + 8) >> 3) as u16;
            *target = Some(bt);
        }
        0x24 => *target = Some((st.vi[is] as usize * 8) & 0x1ff8),
        0x25 => {
            // Same for bal: return address in instruction units.
            // The target is read BEFORE writing the link (it may be the same as is).
            let tgt = (st.vi[is] as usize * 8) & 0x1ff8;
            st.vi[it] = ((pc + 8) >> 3) as u16;
            *target = Some(tgt);
        }
        0x28 => {
            if st.vi[it] == st.vi[is] {
                *target = Some(bt);
            }
        }
        0x29 => {
            if st.vi[it] != st.vi[is] {
                *target = Some(bt);
            }
        }
        0x2c => {
            if (st.vi[is] as i16) < 0 {
                *target = Some(bt);
            }
        }
        0x2d => {
            if (st.vi[is] as i16) > 0 {
                *target = Some(bt);
            }
        }
        0x2e => {
            if (st.vi[is] as i16) <= 0 {
                *target = Some(bt);
            }
        }
        0x2f => {
            if (st.vi[is] as i16) >= 0 {
                *target = Some(bt);
            }
        }
        0x40 => {
            let f = w & 0x3f;
            match f {
                0x30 => st.vi[id] = st.vi[is].wrapping_add(st.vi[it]),
                0x31 => st.vi[id] = st.vi[is].wrapping_sub(st.vi[it]),
                0x32 => {
                    let imm = ((id as i32) << 27) >> 27;
                    st.vi[it] = (st.vi[is] as i32 + imm) as u16;
                }
                0x34 => st.vi[id] = st.vi[is] & st.vi[it],
                0x35 => st.vi[id] = st.vi[is] | st.vi[it],
                0x3c..=0x3f => {
                    let k = ((w >> 4) & 0x7c) | (w & 3);
                    match k {
                        0x30 => setf(st, it, getf(st, is), mask),
                        0x31 => {
                            let a = getf(st, is);
                            setf(st, it, [a[1], a[2], a[3], a[0]], mask);
                        }
                        // LQI: loads (vi[is]), then vi[is] += 1 (quadwords).
                        0x34 => {
                            let r = load_quad(mem, qaddr(st.vi[is] as i32));
                            st.vi[is] = st.vi[is].wrapping_add(1);
                            setf(st, it, r, 0xf);
                        }
                        // SQI: stores fs at (vi[it]), then vi[it] += 1.
                        0x35 => {
                            let v = getf(st, is);
                            store_quad(mem, qaddr(st.vi[it] as i32), v);
                            st.vi[it] = st.vi[it].wrapping_add(1);
                        }
                        // LQD: vi[is] -= 1, then loads (vi[is]).
                        0x36 => {
                            st.vi[is] = st.vi[is].wrapping_sub(1);
                            let r = load_quad(mem, qaddr(st.vi[is] as i32));
                            setf(st, it, r, 0xf);
                        }
                        // SQD: vi[it] -= 1, then stores fs at (vi[it]).
                        0x37 => {
                            let v = getf(st, is);
                            st.vi[it] = st.vi[it].wrapping_sub(1);
                            store_quad(mem, qaddr(st.vi[it] as i32), v);
                        }
                        0x38 => {
                            let l = ((w >> 21) & 3) as usize;
                            let r = ((w >> 23) & 3) as usize;
                            let v = ps2_fdiv(getf(st, is)[l], getf(st, it)[r]);
                            st.set_q(v, 7);
                        }
                        0x39 => {
                            let r = ((w >> 23) & 3) as usize;
                            let v = ps2_fsqrt(getf(st, it)[r]);
                            st.set_q(v, 7);
                        }
                        0x3a => {
                            let l = ((w >> 21) & 3) as usize;
                            let r = ((w >> 23) & 3) as usize;
                            let v = ps2_frsqrt(getf(st, is)[l], getf(st, it)[r]);
                            st.set_q(v, 13);
                        }
                        0x3b => st.wait_q(), // WAITQ
                        0x3c => {
                            let c = ((w >> 21) & 3) as usize;
                            st.vi[it] = (getf(st, is)[c].to_bits() & 0xffff) as u16;
                        }
                        0x3d => {
                            let v = st.vi[is] as i16 as f32;
                            setf(st, it, [v; 4], mask);
                        }
                        // ILWR / ISWR: same without imm, field x/y/z/w of the quadword vi[is].
                        0x3e => {
                            let a = iaddr(st.vi[is] as i32, mask);
                            st.vi[it] = u16::from_le_bytes([mem[a], mem[a + 1]]);
                        }
                        0x3f => {
                            let a = iaddr(st.vi[is] as i32, mask);
                            let d = st.vi[it];
                            mem[a] = d as u8;
                            mem[a + 1] = (d >> 8) as u8;
                        }
                        0x40 => {
                            let r = st.r;
                            let x = (r >> 4) & 1;
                            let y = (r >> 22) & 1;
                            st.r = (((r << 1) ^ x ^ y) & 0x007f_ffff) | 0x3f80_0000;
                            let v = f32::from_bits(st.r);
                            if it != 0 {
                                setf(st, it, [v; 4], mask);
                            }
                        }
                        0x41 => {
                            let v = f32::from_bits(st.r);
                            setf(st, it, [v; 4], mask);
                        }
                        0x42 => {
                            let c = ((w >> 21) & 3) as usize;
                            st.r = 0x3f80_0000 | (getf(st, is)[c].to_bits() & 0x007f_ffff);
                        }
                        0x43 => {
                            let c = ((w >> 21) & 3) as usize;
                            st.r = 0x3f80_0000 | ((st.r ^ getf(st, is)[c].to_bits()) & 0x007f_ffff);
                        }
                        0x64 => {
                            st.wait_p();
                            let v = st.p;
                            setf(st, it, [v; 4], mask);
                        }
                        0x68 => {
                            // XTOP: current TOP (and not the STATUS flags).
                            st.vi[it] = st.top;
                        }
                        0x69 => {
                            // XITOP: current ITOP, without touching STATUS.
                            st.vi[it] = st.itop;
                        }
                        0x6c => {
                            // XGKICK: sends to the GIF the quadwords of the data memory
                            // starting at address vi[is]*16, up to the EOP tag.
                            xgkick(mem, st.vi[is] as usize, out);
                        }
                        0x70 => st.set_p(sum_abs(&getf(st, is)), 18),
                        0x71 => st.set_p(sum_abs(&getf(st, is)), 18),
                        0x72 => st.set_p(len(&getf(st, is)), 18),
                        0x73 => st.set_p(1.0 / len(&getf(st, is)).max(1e-30), 18),
                        0x74 | 0x75 => st.set_p(0.0, 18),
                        0x76 => st.set_p(sum_abs(&getf(st, is)), 18),
                        0x78 => {
                            let c = ((w >> 23) & 3) as usize;
                            st.set_p(ps2_fsqrt(getf(st, is)[c]), 12);
                        }
                        0x79 => {
                            let c = ((w >> 23) & 3) as usize;
                            st.set_p(1.0 / ps2_fsqrt(getf(st, is)[c]).max(1e-30), 12);
                        }
                        0x7a => {
                            let c = ((w >> 23) & 3) as usize;
                            st.set_p(1.0 / getf(st, is)[c].max(1e-30), 12);
                        }
                        0x7b => {}
                        _ => {
                            let _ = id;
                        }
                    }
                }
                _ => {}
            }
        }
        _ => {}
    }
}

/// Byte address of a quadword: address & 0x3ff (quadwords), then *16.
#[inline]
fn qaddr(q: i32) -> usize {
    ((q as usize) & 0x3ff) * 16
}

/// Byte address of a 32-bit word: address & 0xfff (words), then *4.
/// (Kept for legacy uses; ILW/ISW/ILWR/ISWR use `iaddr`.)
#[inline]
fn waddr(w: i32) -> usize {
    ((w as usize) & 0xfff) * 4
}

/// Address of a VU memory word for ILW/ISW/ILWR/ISWR:
/// quadword = (base) & 0x3ff, byte = quadword * 16 + 4 * field,
/// with x = 0, y = 1, z = 2, w = 3 (mask x=0x8, y=0x4, z=0x2, w=0x1).
#[inline]
fn iaddr(base: i32, mask: u8) -> usize {
    let q = (base as usize) & 0x3ff;
    let field = if mask == 0 { 0 } else { 3 - (mask.trailing_zeros() as usize) };
     q * 16 + 4 * field.min(3)
}

#[inline]
fn load_quad(mem: &[u8], base: usize) -> [f32; 4] {
    let mut r = [0.0f32; 4];
    for (k, x) in r.iter_mut().enumerate() {
        *x = f32::from_bits(rd32(mem, base + k * 4));
    }
    r
}

#[inline]
fn store_quad(mem: &mut [u8], base: usize, v: [f32; 4]) {
    for (k, x) in v.iter().enumerate() {
        wr32(mem, base + k * 4, x.to_bits());
    }
}

/// XGKICK: copies into `out` the quadwords (GIF tags included) of the data
/// memory, starting at `start` (in quadwords), up to the tag whose EOP (bit 15) is set.
#[inline]
fn xgkick(mem: &[u8], start: usize, out: &mut Vec<u128>) {
    crate::XGKICKS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    // XGKICK: the register address is in QUADWORDS (like lq/sq); only
    // the jump targets (jr/jalr/bal) are in units of 8 bytes.
    let mut a = qaddr(start as i32);
    // Data quadwords remaining for the current GIF tag.
    let mut remaining: u64 = 0;
    let mut last = false;
    for _ in 0..VU1_MEM_SIZE / 16 {
        let q = u128::from_le_bytes(mem[a..a + 16].try_into().unwrap());
        out.push(q);
        a = (a + 16) & (VU1_MEM_SIZE - 1);
        if remaining > 0 {
            remaining -= 1;
        } else {
            let lo = q as u64;
            let nloop = lo & 0x7fff;
            let flg = (lo >> 58) & 3;
            let nreg = match (lo >> 60) & 0xf {
                0 => 16,
                n => n,
            };
            remaining = match flg {
                0 => nloop * nreg,
                1 => (nloop * nreg).div_ceil(2),
                _ => nloop,
            };
            last = (lo >> 15) & 1 != 0;
        }
        if last && remaining == 0 {
            break;
        }
    }
    // Histogram: full walk of the tag chain up to EOP.
    crate::kick_note(start as u32, out);
    // Logs an unfinished read (no tag with EOP found): a sign of a wrong
    // start pointer or of an empty list.
    if !last && std::env::var_os("FFX_VU1_XGKICK_LOG").is_some() {
        let n = out.len();
        eprintln!(
            "VU1-XGKICK start=0x{start:04x} qwords={n} NOT FINISHED (no EOP, remaining={remaining})"
        );
    }
}

fn sum_abs(v: &[f32; 4]) -> f32 {
    v[0].abs() + v[1].abs() + v[2].abs()
}

#[inline]
fn len(v: &[f32; 4]) -> f32 {
    (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt()
}

/// Number of bytes of micro-memory (exposed for the tests).
pub fn micro_size() -> usize {
    VU1_MICRO_SIZE
}
#[cfg(test)]
mod tests {
    use super::*;

    fn put(micro: &mut [u8], pc: usize, lo: u32, hi: u32) {
        wr32(micro, pc, lo);
        wr32(micro, pc + 4, hi);
    }

    /// SQ then LQ at the same address (vi[2] + 3) quadwords: the write and the
    /// read-back must land at (5 + 3) * 16 = 128 bytes, nowhere else.
    #[test]
    fn sq_lq_use_quadword_address() {
        let mut micro = vec![0u8; VU1_MICRO_SIZE];
        // SQ : op 0x01, base vi[2] (bits 20-16), source vf1 (bits 15-11), imm 3.
        put(&mut micro, 0, (0x01 << 25) | (0xF << 21) | (2 << 16) | (1 << 11) | 3, 0);
        // LQ: op 0x00, dest vf3 (bits 20-16), base vi[2] (bits 15-11), imm 3.
        // Bit E (30) on the high word: end of the program after the delay slot.
        put(&mut micro, 8, (0xF << 21) | (3 << 16) | (2 << 11) | 3, 0x4000_0000);

        let mut mem = vec![0u8; VU1_MEM_SIZE];
        let mut st = State::default();
        st.vi[2] = 5;
        st.vf[1] = [1.0, 2.0, 3.0, 4.0];
        let mut out = Vec::new();
        run(&mut st, &micro, &mut mem, 0, 100, &mut out);

        assert_eq!(st.vf[3], [1.0, 2.0, 3.0, 4.0]);
        for k in 0..4 {
            assert_eq!(rd32(&mem, 128 + k * 4), st.vf[1][k].to_bits());
        }
        // Wrong "natural" addresses (in bytes or without *16): nothing is written there.
        assert!(mem[..128].iter().all(|&b| b == 0));
        assert!(mem[144..].iter().all(|&b| b == 0));
        assert_eq!(st.vi[2], 5);
    }
}

// --------------------------------------------------------------- snapshot
//
// Persistent VU1 state (`Ctx::vu1_state`): registers, flags and the pending
// division/EFU pipeline. Format: `snapshot.rs`.

impl State {
    pub fn snap_write(&self, w: &mut crate::snapshot::W) {
        for v in self.vf.iter() {
            for x in v.iter() {
                w.f32(*x);
            }
        }
        for x in self.vi.iter() {
            w.u16(*x);
        }
        for x in self.acc.iter() {
            w.f32(*x);
        }
        w.f32(self.q);
        w.f32(self.i);
        w.f32(self.p);
        w.u32(self.r);
        w.u32(self.clip);
        w.u16(self.mac);
        w.u32(self.status);
        w.u16(self.top);
        w.u16(self.itop);
        w.u32(self.next_pc);
        w.u64(self.cycle);
        match self.q_hang {
            Some((v, c)) => {
                w.bool(true);
                w.f32(v);
                w.u64(c);
            }
            None => {
                w.bool(false);
                w.f32(0.0);
                w.u64(0);
            }
        }
        match self.p_hang {
            Some((v, c)) => {
                w.bool(true);
                w.f32(v);
                w.u64(c);
            }
            None => {
                w.bool(false);
                w.f32(0.0);
                w.u64(0);
            }
        }
    }

    pub fn snap_read(&mut self, r: &mut crate::snapshot::R) -> std::io::Result<()> {
        for v in self.vf.iter_mut() {
            for x in v.iter_mut() {
                *x = r.f32()?;
            }
        }
        for x in self.vi.iter_mut() {
            *x = r.u16()?;
        }
        for x in self.acc.iter_mut() {
            *x = r.f32()?;
        }
        self.q = r.f32()?;
        self.i = r.f32()?;
        self.p = r.f32()?;
        self.r = r.u32()?;
        self.clip = r.u32()?;
        self.mac = r.u16()?;
        self.status = r.u32()?;
        self.top = r.u16()?;
        self.itop = r.u16()?;
        self.next_pc = r.u32()?;
        self.cycle = r.u64()?;
        let has = r.bool()?;
        let v = r.f32()?;
        let c = r.u64()?;
        self.q_hang = if has { Some((v, c)) } else { None };
        let has = r.bool()?;
        let v = r.f32()?;
        let c = r.u64()?;
        self.p_hang = if has { Some((v, c)) } else { None };
        Ok(())
    }
}
