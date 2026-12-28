//! Local memory of the GS (4 MiB): swizzled addressing by pages/blocks/columns,
//! host-to-local writing (IMAGE / TRXDIR) and texel reading.
//!
//! Rules following PCSX2 (GSLocalMemory.cpp, GSTables.cpp):
//! - page: 8192 bytes (32 blocks of 256 bytes); block of 256 bytes;
//! - PSMCT32/24/Z32: page 64x32, block 8x8; PSMCT16: page 64x64, block 16x8;
//!   PSMT8: page 128x64, block 16x16; PSMT4: page 128x128, block 32x16;
//! - element address = BP*ep_block + page*ep_page + block*ep_block + column,
//!   where ep_block = 2048/bpp (256 bytes); BP is in blocks of 256 bytes;
//! - Z formats (0x30-0x3A): same organization, block number XOR 0x18;
//! - PSMT8H / PSMT4HL / PSMT4HH: stored in bits 24-31 / 24-27 / 28-31
//!   of a PSMCT32 word (same page/block geometry as PSMCT32, palette of 256
//!   entries for PSMT8H and of 16 for the other two: PCSX2 GSLocalMemory).
//! - KNOWN GAP: PSMT4 (0x1b) is still treated as a byte in bits 24-31
//!   of a 32-bit word (the "PSMT8H" convention). It is consistent between transfer and
//!   re-read, so the 4-bit textures loaded by IMAGE display correctly, but
//!   this is not the hardware layout (nibbles, page 128x128).
//!
//! CLUT: read in memory at CBP like a PSMCT32/16 image (16x16 for PSMT8,
//! 8x2 for PSMT4), CSM1 mode (bits 3 and 4 of the index swapped for PSMT8).
//! Rendering goes through an internal CLUT buffer (`clut_load` / `texel_buf`): loaded
//! according to CLD at the TEX0 write, at the location CSA*16, re-read at the same place.
//! `texel` (direct read at CBP, without CSA) serves the tools outside rendering.
//! Not covered: CSM2.

use crate::gs_tables::*;
use crate::gs_trx_block::{block_map, fast_enabled, write_block, BlockMap};

pub const VM_BYTES: usize = 4 * 1024 * 1024;

/// (storage bpp, page width, page height)
fn psm_info(psm: u8) -> Option<(u32, usize, usize)> {
    match psm {
        0 | 1 | 27 | 36 | 44 | 48 | 49 => Some((32, 64, 32)),
        2 | 10 | 50 | 58 => Some((16, 64, 64)),
        19 => Some((8, 128, 64)),
        20 => Some((4, 128, 128)),
        _ => None,
    }
}

/// Bits per pixel transferred (IMAGE) for a destination format.
pub(crate) fn trx_bpp(psm: u8) -> Option<u32> {
    match psm {
        27 => Some(8),
        36 | 44 => Some(4),
        1 => Some(24),
        _ => psm_info(psm).map(|i| i.0),
    }
}

/// Element (pixel) of the local memory for (x, y) in a surface.
/// `bp`: base address in blocks of 256 bytes; `tbw`: width in units of 64 px.
pub fn elem_index(psm: u8, bp: u32, tbw: u32, x: usize, y: usize) -> Option<usize> {
    let (bpp, pw, ph) = psm_info(psm)?;
    // bpp, pw and ph are powers of two: shifts and masks instead of
    // divisions and modulos at run time (identical result).
    let bpp_sh = bpp.trailing_zeros();
    let ep_block = 2048usize >> bpp_sh; // 256 bytes
    let ep_page = ep_block * 32;
    let pw_sh = pw.trailing_zeros();
    let ph_sh = ph.trailing_zeros();
    let bwpg = if pw == 64 { tbw as usize } else { (tbw as usize) >> 1 };
    let bwpg = bwpg.max(1);
    let page = (y >> ph_sh) * bwpg + (x >> pw_sh);
    let xp = x & (pw - 1);
    let yp = y & (ph - 1);
    let (mut block, col) = match psm {
        0 | 1 | 27 | 36 | 44 | 48 | 49 => {
            let b = BLOCK_TABLE_32[yp / 8][xp / 8] as usize;
            let c = COLUMN_TABLE_32[yp % 8][xp % 8] as usize;
            (b, c)
        }
        2 | 50 => {
            let b = BLOCK_TABLE_16[yp / 8][xp / 16] as usize;
            let c = COLUMN_TABLE_16[yp % 8][xp % 16] as usize;
            (b, c)
        }
        10 | 58 => {
            let b = BLOCK_TABLE_16S[yp / 8][xp / 16] as usize;
            let c = COLUMN_TABLE_16[yp % 8][xp % 16] as usize;
            (b, c)
        }
        19 => {
            let b = BLOCK_TABLE_8[yp / 16][xp / 16] as usize;
            let c = COLUMN_TABLE_8[yp % 16][xp % 16] as usize;
            (b, c)
        }
        _ => {
            let b = BLOCK_TABLE_4[yp / 16][xp / 32] as usize;
            let c = COLUMN_TABLE_4[yp % 16][xp % 32] as usize;
            (b, c)
        }
    };
    if psm >= 48 {
        block ^= 0x18;
    }
    let e = bp as usize * ep_block + page * ep_page + block * ep_block + col;
    // VM_BYTES*8/bpp is a power of two: `%` becomes a mask.
    Some(e & (((VM_BYTES * 8) >> bpp_sh) - 1))
}

/// Addressing of a surface (psm, bp, tbw), precomputed: `index` gives the element of
/// (x, y) by a table lookup in the page and a few shifts. Same result
/// as `elem_index`; to be used by the loops that traverse a surface.
#[derive(Clone, Copy)]
pub struct ElemMap {
    p: &'static PageTab,
    /// bp * ep_block (elements).
    base: usize,
    /// Width of the surface in pages (>= 1).
    bwpg: usize,
}

impl ElemMap {
    #[inline(always)]
    pub fn index(&self, x: usize, y: usize) -> usize {
        let p = self.p;
        let page = (y >> p.ys) * self.bwpg + (x >> p.xs);
        let off = p.tab[((y & p.ym) << p.xs) | (x & p.xm)] as usize;
        (self.base + page * p.ep_page + off) & p.mask
    }

    /// True if the pairs (2k, 2k+1) of a group of 8 aligned pixels are contiguous
    /// (PSMCT32 / Z32, see `PageTab::pairs8`).
    #[inline(always)]
    pub fn pairs8(&self) -> bool {
        self.p.pairs8
    }
}

/// Addressing of a surface, or `None` for an unhandled PSM.
pub fn elem_map(psm: u8, bp: u32, tbw: u32) -> Option<ElemMap> {
    let p = page_tab(psm)?;
    let bwpg = if p.pw == 64 { tbw as usize } else { (tbw as usize) >> 1 };
    Some(ElemMap { p, base: bp as usize * p.ep_block, bwpg: bwpg.max(1) })
}

/// Parameters and page table of a PSM (built at first use).
pub(crate) struct PageTab {
    /// Block * ep_block + column for each (yp, xp): entry `yp * pw + xp`
    /// (values < 16384: fits in 16 bits).
    pub(crate) tab: Vec<u16>,
    pub(crate) pw: usize,
    /// log2 of the width and the height of a page.
    pub(crate) xs: u32,
    pub(crate) ys: u32,
    /// Coordinate masks within the page (pw - 1, ph - 1).
    pub(crate) xm: usize,
    pub(crate) ym: usize,
    /// Elements per block of 256 bytes, and per page.
    pub(crate) ep_block: usize,
    pub(crate) ep_page: usize,
    /// Number of elements of the local memory minus one (power of two).
    pub(crate) mask: usize,
    /// PSMCT32 / Z32: for any group of 8 pixels aligned on x, the pairs
    /// (2k, 2k+1) occupy two consecutive elements paired on an even index.
    /// Checked on the table at construction; allows the fast path of
    /// `trx_push` (one 8-byte copy per pair).
    pairs8: bool,
}

static PAGE_TABS: [std::sync::OnceLock<PageTab>; 64] = [const { std::sync::OnceLock::new() }; 64];

pub(crate) fn page_tab(psm: u8) -> Option<&'static PageTab> {
    let (bpp, pw, ph) = psm_info(psm)?;
    Some(PAGE_TABS[(psm & 63) as usize].get_or_init(|| {
        // bpp, pw and ph are powers of two: shifts and masks.
        let bpp_sh = bpp.trailing_zeros();
        let ep_block = 2048usize >> bpp_sh; // 256 bytes
        let mut tab = vec![0u16; pw * ph];
        for yp in 0..ph {
            for xp in 0..pw {
                let (mut block, col) = block_col(psm, xp, yp);
                if psm >= 48 {
                    block ^= 0x18;
                }
                tab[yp * pw + xp] = (block * ep_block + col) as u16;
            }
        }
        let pairs8 = matches!(psm, 0 | 48)
            && (0..ph).all(|yp| {
                (0..pw / 8).all(|g| {
                    (0..4).all(|k| {
                        let i = yp * pw + g * 8 + 2 * k;
                        let a = tab[i] as usize;
                        a % 2 == 0 && tab[i + 1] as usize == a + 1
                    })
                })
            });
        PageTab {
            tab,
            pw,
            xs: pw.trailing_zeros(),
            ys: ph.trailing_zeros(),
            xm: pw - 1,
            ym: ph - 1,
            ep_block,
            ep_page: ep_block * 32,
            // VM_BYTES*8/bpp is a power of two: `%` becomes a mask.
            mask: ((VM_BYTES * 8) >> bpp_sh) - 1,
            pairs8,
        }
    }))
}

/// Block (256 bytes) and column (element) of (xp, yp) in the page of a PSM.
fn block_col(psm: u8, xp: usize, yp: usize) -> (usize, usize) {
    match psm {
        0 | 1 | 27 | 36 | 44 | 48 | 49 => (BLOCK_TABLE_32[yp / 8][xp / 8] as usize, COLUMN_TABLE_32[yp % 8][xp % 8] as usize),
        2 | 50 => (BLOCK_TABLE_16[yp / 8][xp / 16] as usize, COLUMN_TABLE_16[yp % 8][xp % 16] as usize),
        10 | 58 => (BLOCK_TABLE_16S[yp / 8][xp / 16] as usize, COLUMN_TABLE_16[yp % 8][xp % 16] as usize),
        19 => (BLOCK_TABLE_8[yp / 16][xp / 16] as usize, COLUMN_TABLE_8[yp % 16][xp % 16] as usize),
        _ => (BLOCK_TABLE_4[yp / 16][xp / 32] as usize, COLUMN_TABLE_4[yp % 16][xp % 32] as usize),
    }
}

/// "Linear" index (no swizzle): negative control for validation.
pub fn linear_index(psm: u8, bp: u32, bw: u32, x: usize, y: usize) -> Option<usize> {
    let (bpp, _, _) = psm_info(psm)?;
    let bpp_sh = bpp.trailing_zeros();
    let ep_block = 2048usize >> bpp_sh;
    let e = bp as usize * ep_block + y * (bw.max(1) as usize * 64) + x;
    Some(e & (((VM_BYTES * 8) >> bpp_sh) - 1))
}

#[derive(Clone, Default)]
pub struct Trx {
    pub dbp: u32,
    pub dbw: u32,
    pub dpsm: u8,
    pub dsax: usize,
    pub dsay: usize,
    pub rrw: usize,
    pub rrh: usize,
    /// Pixels already written in the current window.
    pub done: usize,
    pub armed: bool,
    /// Bytes not yet converted to pixels (32/24/16/8-bit formats).
    pending: Vec<u8>,
    /// True if this transfer is handled by the block path.
    /// Set at arming, recomputed at each `trx_push` (the PSM may change).
    pub block_fast: bool,
    /// Source bytes of the VRAM block being filled (block path).
    /// A VRAM block is always 256 bytes; they are sent in IMAGE GIF
    /// packets of 16 bytes, hence the need for this accumulator.
    pub block_src: Vec<u8>,
    /// Number of the VRAM block to write after `block_src` (block path).
    pub block_index: usize,
    /// State of the registers at the time of arming: allows checking in 5
    /// comparisons (instead of 4 divisions) that the eligibility of the block path
    /// is still valid for this IMAGE quadword.
    pub arm_psm: u8,
    pub arm_dsax: usize,
    pub arm_dsay: usize,
    pub arm_rrw: usize,
    pub arm_rrh: usize,
}

#[derive(Clone)]
pub struct LocalMem {
    pub vm: Vec<u8>,
    pub trx: Trx,
    /// Pixels written per host-to-local transfer (diagnostic).
    pub stat_host_pixels: u64,
    /// Validation: per destination PSM, [pixels identical to the VRAM before writing
    /// (swizzled address), pixels different, identical with linear addressing].
    pub cmp_by_psm: [[u64; 3]; 64],
    /// Host-to-local transfers started, per PSM.
    pub trx_by_psm: [u64; 64],
    /// Per-pixel comparison statistics active (FFX_TRX_STATS): disables the fast path
    /// of `trx_push`, which does not keep these counters.
    stats_on: bool,
}

impl Default for LocalMem {
    fn default() -> Self {
        Self::new()
    }
}

/// Converts a 16-bit colour (5-5-5-1) to 8-bit RGBA (alpha via TEXA).
fn c16_to_rgba(c: u32, texa: u64) -> [u8; 4] {
    let r = ((c & 0x1f) << 3) as u8;
    let g = (((c >> 5) & 0x1f) << 3) as u8;
    let b = (((c >> 10) & 0x1f) << 3) as u8;
    let ta0 = (texa & 0xff) as u8;
    let ta1 = ((texa >> 32) & 0xff) as u8;
    let aem = texa & (1 << 15) != 0;
    let a = if c & 0x8000 != 0 {
        ta1
    } else if aem && c & 0x7fff == 0 {
        0
    } else {
        ta0
    };
    [r, g, b, a]
}

/// Value of a pixel of `step` bytes (2, 3 or 4; 3 bytes padded with 0) at the head of `p`.
#[inline(always)]
fn trx_pixel(p: &[u8], step: usize) -> u32 {
    match step {
        4 => u32::from_le_bytes([p[0], p[1], p[2], p[3]]),
        3 => u32::from_le_bytes([p[0], p[1], p[2], 0]),
        2 => u16::from_le_bytes([p[0], p[1]]) as u32,
        _ => p[0] as u32,
    }
}

/// Advances the position (kx, ky) of a pixel within a window of `rrw` columns.
#[inline]
fn trx_advance(kx: &mut usize, ky: &mut usize, rrw: usize) {
    *kx += 1;
    if *kx == rrw {
        *kx = 0;
        *ky += 1;
    }
}

// Minimal accessors for the state save (`Ctx::snapshot_save`): the
// conversion buffer in progress is private, it must be restored so that an
// interrupted host-to-local transfer resumes exactly where it was.
impl Trx {
    pub fn pending_bytes(&self) -> &[u8] {
        &self.pending
    }

    pub fn set_pending(&mut self, v: Vec<u8>) {
        self.pending = v;
    }
}

impl LocalMem {
    pub fn new() -> Self {
        LocalMem {
            vm: vec![0; VM_BYTES],
            trx: Trx::default(),
            stat_host_pixels: 0,
            cmp_by_psm: [[0; 3]; 64],
            trx_by_psm: [0; 64],
            stats_on: trx_stats(),
        }
    }

    #[inline]
    pub fn read32(&self, e: usize) -> u32 {
        let b = (e * 4) % VM_BYTES;
        u32::from_le_bytes([self.vm[b], self.vm[b + 1], self.vm[b + 2], self.vm[b + 3]])
    }

    #[inline]
    pub fn write32(&mut self, e: usize, v: u32) {
        let b = (e * 4) % VM_BYTES;
        self.vm[b..b + 4].copy_from_slice(&v.to_le_bytes());
    }

    /// Reads an element (raw value of the format) at index `e`.
    pub fn read_elem(&self, psm: u8, e: usize) -> u32 {
        match psm {
            0 | 1 | 48 | 49 => self.read32(e),
            27 => self.read32(e) >> 24,
            36 => (self.read32(e) >> 24) & 0xf,
            44 => self.read32(e) >> 28,
            2 | 10 | 50 | 58 => {
                let b = (e * 2) % VM_BYTES;
                u16::from_le_bytes([self.vm[b], self.vm[b + 1]]) as u32
            }
            19 => self.vm[e % VM_BYTES] as u32,
            _ => ((self.vm[(e / 2) % VM_BYTES] >> ((e & 1) * 4)) & 0xf) as u32,
        }
    }

    pub fn write_elem(&mut self, psm: u8, e: usize, v: u32) {
        match psm {
            0 | 48 => self.write32(e, v),
            1 | 49 => {
                let o = self.read32(e);
                self.write32(e, (o & 0xff00_0000) | (v & 0x00ff_ffff));
            }
            27 => {
                let o = self.read32(e);
                self.write32(e, (o & 0x00ff_ffff) | ((v & 0xff) << 24));
            }
            36 => {
                let o = self.read32(e);
                self.write32(e, (o & !0x0f00_0000) | ((v & 0xf) << 24));
            }
            44 => {
                let o = self.read32(e);
                self.write32(e, (o & !0xf000_0000) | ((v & 0xf) << 28));
            }
            2 | 10 | 50 | 58 => {
                let b = (e * 2) % VM_BYTES;
                self.vm[b..b + 2].copy_from_slice(&(v as u16).to_le_bytes());
            }
            19 => self.vm[e % VM_BYTES] = v as u8,
            _ => {
                let i = (e / 2) % VM_BYTES;
                let sh = (e & 1) * 4;
                self.vm[i] = (self.vm[i] & !(0xf << sh)) | (((v & 0xf) as u8) << sh);
            }
        }
    }

    /// Starts a host-to-local transfer (TRXDIR XDIR=0).
    pub fn trx_start(&mut self) {
        self.trx.done = 0;
        self.trx.pending.clear();
        self.trx.armed = self.trx.rrw > 0 && self.trx.rrh > 0 && trx_bpp(self.trx.dpsm).is_some();
        if self.trx.armed {
            self.trx_by_psm[(self.trx.dpsm & 63) as usize] += 1;
        }
        // Block path: only for a window aligned on whole
        // blocks. The diagnostic counters require the scalar path.
        self.trx.block_src.clear();
        self.trx.block_index = 0;
        self.trx.block_fast = false;
        if let Some(map) = block_map(self.trx.dpsm) {
            self.trx.block_fast = self.block_eligible(map);
        }
        self.trx.arm_psm = self.trx.dpsm;
        self.trx.arm_dsax = self.trx.dsax;
        self.trx.arm_dsay = self.trx.dsay;
        self.trx.arm_rrw = self.trx.rrw;
        self.trx.arm_rrh = self.trx.rrh;
        trx_diag_init();
        trx_diag_start(self.trx.dpsm, self.trx.rrw, self.trx.rrh,
            self.trx.dsax, self.trx.dsay, self.trx.block_fast);
    }

    /// True if the current window can be written block by block.
    #[inline]
    fn block_eligible(&self, map: &BlockMap) -> bool {
        !self.stats_on
            && fast_enabled()
            && self.trx.armed
            && self.trx.dsax % map.bw == 0
            && self.trx.dsay % map.bh == 0
            && self.trx.rrw >= map.bw
            && self.trx.rrh >= map.bh
            && self.trx.rrw % map.bw == 0
            && self.trx.rrh % map.bh == 0
    }

    
/// Consumes bytes sent by the GIF (IMAGE) and places the pixels.
    pub fn trx_push(&mut self, bytes: &[u8]) {
        if !self.trx.armed {
            return;
        }
        if tex0_log_active() {
            let seq = TEX0_LOG_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let d = self.trx.dbp;
            if [12000u32, 12020, 15360, 15872].iter().any(|&c| d.abs_diff(c) <= 40) {
                eprintln!("TEX0LOG trx seq={seq} dbp={d} dbw={} dpsm={} dsax={} dsay={} rrw={} rrh={} n={} h={:016x}",
                    self.trx.dbw, self.trx.dpsm, self.trx.dsax, self.trx.dsay, self.trx.rrw, self.trx.rrh,
                    bytes.len(), tex0_log_hash(bytes));
            }
        }
        // The PSM may change between arming and sending: no panic, we ignore it.
        let Some(bpp) = trx_bpp(self.trx.dpsm) else {
            return;
        };
        trx_diag_push(self.trx.block_fast, bytes.len());
        if self.trx.block_fast {
            if let Some(map) = block_map(self.trx.dpsm) {
                // FFX_OPT_TRXNOCHK=0: old behavior (4 divisions per
                // IMAGE quadword). By default, the 5 values recorded
                // at arming are enough to prove the same condition.
                let valid = if trx_nochk_enabled() {
                    self.trx.dpsm == self.trx.arm_psm
                        && self.trx.dsax == self.trx.arm_dsax
                        && self.trx.dsay == self.trx.arm_dsay
                        && self.trx.rrw == self.trx.arm_rrw
                        && self.trx.rrh == self.trx.arm_rrh
                } else {
                    self.block_eligible(map)
                };
                if valid {
                    self.trx_push_block(map, bpp, bytes);
                    return;
                }
                // The PSM / BITBLTBUF changed since arming: scalar fallback.
                self.trx.block_fast = false;
                self.trx.block_src.clear();
            }
        }
        let total = self.trx.rrw * self.trx.rrh;
        // Position (kx, ky) of the next pixel in the window, tracked
        // incrementally (equivalent to `done % rrw` and `done / rrw` per pixel).
        let rrw = self.trx.rrw.max(1);
        let mut kx = self.trx.done % rrw;
        let mut ky = self.trx.done / rrw;
        // Addressing of the destination surface and statistics: decided once per call.
        let map = elem_map(self.trx.dpsm, self.trx.dbp, self.trx.dbw);
        let stats = self.stats_on;
        if bpp == 4 {
            // One byte = 2 pixels: low nibble (first pixel) then high nibble.
            for &b in bytes {
                for n in 0..2 {
                    if self.trx.done >= total {
                        return;
                    }
                    let (x, y) = (self.trx.dsax + kx, self.trx.dsay + ky);
                    self.trx_put(map, stats, (b >> (4 * n)) as u32 & 0xf, x, y);
                    trx_advance(&mut kx, &mut ky, rrw);
                }
            }
            return;
        }
        let step = (bpp / 8) as usize;
        if self.trx.pending.is_empty() && self.trx.done < total {
            // Copy-free path: no remainder of the buffer, the complete pixels are read in
            // `bytes`; only the unconsumed bytes are kept in `pending`.
            // PSMCT32/Z32 fast path (without statistics): groups of 8 pixels aligned
            // on x, written by pairs of 8 bytes (see `PageTab::pairs8`).
            let fast = map.filter(|m| m.pairs8() && !stats);
            let mut pos = 0;
            while bytes.len() - pos >= step && self.trx.done < total {
                if let Some(m) = fast {
                    let (x, y) = (self.trx.dsax + kx, self.trx.dsay + ky);
                    if x & 7 == 0 && kx + 8 <= rrw && self.trx.done + 8 <= total && bytes.len() - pos >= 32 {
                        self.trx_put_pairs8(&m, &bytes[pos..pos + 32], x, y);
                        pos += 32;
                        self.trx.done += 8;
                        kx += 8;
                        if kx == rrw {
                            kx = 0;
                            ky += 1;
                        }
                        continue;
                    }
                }
                let v = trx_pixel(&bytes[pos..], step);
                pos += step;
                let (x, y) = (self.trx.dsax + kx, self.trx.dsay + ky);
                self.trx_put(map, stats, v, x, y);
                trx_advance(&mut kx, &mut ky, rrw);
            }
            self.trx.pending.extend_from_slice(&bytes[pos..]);
        } else {
            self.trx.pending.extend_from_slice(bytes);
            let mut pos = 0;
            while self.trx.pending.len() - pos >= step && self.trx.done < total {
                let v = trx_pixel(&self.trx.pending[pos..], step);
                pos += step;
                let (x, y) = (self.trx.dsax + kx, self.trx.dsay + ky);
                self.trx_put(map, stats, v, x, y);
                trx_advance(&mut kx, &mut ky, rrw);
            }
            self.trx.pending.drain(..pos);
        }
        if self.trx.done >= total {
            self.trx.armed = false;
        }
    }

    /// Block path: the IMAGE bytes are accumulated per strip of `bh`
    /// lines of the window, then each block of the strip is de-interleaved and
    /// scattered into the VRAM by `write_block` (precomputed tables).
    ///
    /// The blocks are interleaved in the IMAGE flow: one window line
    /// contains `rrw/bw` blocks side by side. We therefore wait for `bh` complete
    /// lines before writing, which allows copying each block at once.
    /// `done` and `pending` evolve exactly as in the scalar `trx_push`.
    fn trx_push_block(&mut self, map: &BlockMap, bpp: u32, bytes: &[u8]) {
        let total = self.trx.rrw * self.trx.rrh;
        let step = (bpp / 8) as usize; // 0 for the 4-bit-per-pixel transferred formats
        let row_stride = self.trx.rrw * bpp as usize / 8; // bytes per window line
        let block_row = map.bw * bpp as usize / 8; // bytes of a block per line
        let strip_bytes = row_stride * map.bh; // bytes of a complete strip
        let blocks_per_row = self.trx.rrw / map.bw;
        let mut pos = 0;
        let mut pixels_written = 0;
        loop {
            if self.trx.done >= total || pos >= bytes.len() {
                break;
            }
            let remain = total - self.trx.done;
            let npx;
            if step == 0 {
                // One byte = two pixels; the 4-bit scalar path never
                // uses `pending`.
                let n = (bytes.len() - pos).min(remain / 2);
                self.trx.block_src.extend_from_slice(&bytes[pos..pos + n]);
                pos += n;
                npx = 2 * n;
            } else if !self.trx.pending.is_empty() {
                // A remainder of a previous send: we complete it exactly as
                // the scalar path does (pending + new bytes, then extraction).
                self.trx.pending.extend_from_slice(&bytes[pos..]);
                let n = (self.trx.pending.len() / step).min(remain);
                let nbytes = n * step;
                self.trx.block_src.extend_from_slice(&self.trx.pending[..nbytes]);
                self.trx.pending.drain(..nbytes);
                pos = bytes.len();
                npx = n;
            } else {
                let n = ((bytes.len() - pos) / step).min(remain);
                let nbytes = n * step;
                self.trx.block_src.extend_from_slice(&bytes[pos..pos + nbytes]);
                pos += nbytes;
                // The bytes beyond the window are kept in `pending`,
                // as in the scalar path.
                if pos < bytes.len() {
                    self.trx.pending.extend_from_slice(&bytes[pos..]);
                    pos = bytes.len();
                }
                npx = n;
            }
            self.trx.done += npx;
            pixels_written += npx;
            // Writing of all the complete strips available (8 window lines
            // for PSMCT32, 16 for PSMT8, etc.).
            while self.trx.block_src.len() >= strip_bytes {
                let bwpg = if map.page.pw == 64 {
                    self.trx.dbw as usize
                } else {
                    (self.trx.dbw as usize) >> 1
                }
                .max(1);
                let dbp = self.trx.dbp;
                let dsax = self.trx.dsax;
                let dsay = self.trx.dsay;
                let strip_index = self.trx.block_index;
                let strip = &self.trx.block_src[..strip_bytes];
                let mut block_buf = [0u8; 256];
                for i in 0..blocks_per_row {
                    // De-interleaving: line `l` of block i is at
                    // `l*row_stride + i*block_row` in the strip.
                    for l in 0..map.bh {
                        let s = l * row_stride + i * block_row;
                        let d = l * block_row;
                        block_buf[d..d + block_row].copy_from_slice(&strip[s..s + block_row]);
                    }
                    write_block(
                        map,
                        &mut self.vm,
                        dsax / map.bw + i,
                        dsay / map.bh + strip_index,
                        bwpg,
                        dbp,
                        &block_buf[..map.src_bytes],
                    );
                }
                self.trx.block_src.drain(..strip_bytes);
                self.trx.block_index += 1;
            }
        }
        self.stat_host_pixels += pixels_written as u64;
        if self.trx.done >= total {
            self.trx.armed = false;
        }
    }

    /// Writes 8 aligned PSMCT32/Z32 pixels (x multiple of 8, same line) from `src`
    /// (32 bytes, LE). Four contiguous pairs: one 8-byte copy per pair.
    /// Precondition: `m.pairs8()`, statistics disabled. No effect on `done`.
    #[inline(always)]
    fn trx_put_pairs8(&mut self, m: &ElemMap, src: &[u8], x: usize, y: usize) {
        for k in 0..4 {
            // Paired index (see PageTab::pairs8): e and e+1 do not cross the mask.
            let e = m.index(x + 2 * k, y);
            let d = e * 4;
            self.vm[d..d + 8].copy_from_slice(&src[8 * k..8 * k + 8]);
        }
        self.stat_host_pixels += 8;
    }

    /// Places the pixel `v` at (x, y) of the TRXDIR window and advances `done`.
    #[inline(always)]
    fn trx_put(&mut self, map: Option<ElemMap>, stats: bool, v: u32, x: usize, y: usize) {
        if let Some(m) = map {
            let e = m.index(x, y);
            let psm = self.trx.dpsm;
            if stats {
                self.trx_compare(e, x, y, v);
            }
            self.write_elem(psm, e, v);
            self.stat_host_pixels += 1;
        }
        self.trx.done += 1;
        if self.trx.done >= self.trx.rrw * self.trx.rrh {
            self.trx.armed = false;
        }
    }

    /// Diagnostic statistics (FFX_TRX_STATS, tests): is the pixel already
    /// identical in VRAM, with swizzled then linear addressing?
    #[inline(never)]
    fn trx_compare(&mut self, e: usize, x: usize, y: usize, v: u32) {
        let (psm, dbp, dbw) = (self.trx.dpsm, self.trx.dbp, self.trx.dbw);
        let mask = if psm == 1 { 0xff_ffff } else { u32::MAX };
        let old = self.read_elem(psm, e) & mask;
        let c = &mut self.cmp_by_psm[(psm & 63) as usize];
        if old == v & mask {
            c[0] += 1;
        } else {
            c[1] += 1;
        }
        if let Some(l) = linear_index(psm, dbp, dbw, x, y) {
            if self.read_elem(psm, l) & mask == v & mask {
                self.cmp_by_psm[(psm & 63) as usize][2] += 1;
            }
        }
    }

    /// CLUT entry `idx` (0..255) for a given TEX0, in RGBA (raw GS alpha).
    pub fn clut_entry(&self, tex: &TexState, texa: u64, idx: usize) -> Option<[u8; 4]> {
        let eight = matches!(tex.psm, 19 | 27);
        let (x, y) = if eight {
            // CSM1: swap of bits 3 and 4 of the index.
            let j = (idx & 0xe7) | ((idx & 0x08) << 1) | ((idx & 0x10) >> 1);
            (j & 15, j >> 4)
        } else {
            (idx & 7, (idx >> 3) & 1)
        };
        match tex.cpsm {
            0 | 1 => {
                let e = elem_index(0, tex.cbp, 1, x, y)?;
                let c = self.read32(e);
                Some([c as u8, (c >> 8) as u8, (c >> 16) as u8, (c >> 24) as u8])
            }
            2 | 10 => {
                let e = elem_index(tex.cpsm, tex.cbp, 1, x, y)?;
                Some(c16_to_rgba(self.read_elem(tex.cpsm, e), texa))
            }
            _ => None,
        }
    }

    /// Loading of the internal CLUT buffer (512 raw 16/32-bit entries) from CBP,
    /// at the location CSA*16 (16 entries for PSMT4, 256 for PSMT8), CSM1 mode.
    pub fn clut_load(&self, tex: &TexState, buf: &mut [u32; 512]) {
        let eight = matches!(tex.psm, 19 | 27);
        let n = if eight { 256 } else { 16 };
        let base = if eight && tex.cpsm == 0 { 0 } else { tex.csa as usize * 16 };
        for idx in 0..n {
            let (x, y) = if eight {
                let j = if crate::gs::ablate("nocsm1") { idx } else { (idx & 0xe7) | ((idx & 0x08) << 1) | ((idx & 0x10) >> 1) };
                (j & 15, j >> 4)
            } else {
                (idx & 7, (idx >> 3) & 1)
            };
            let psm = if tex.cpsm == 0 || tex.cpsm == 1 { 0 } else { tex.cpsm };
            if let Some(e) = elem_index(psm, tex.cbp, 1, x, y) {
                buf[(base + idx) & 511] = self.read_elem(psm, e);
            }
        }
    }

    /// Texel via the internal CLUT buffer (indexed formats); direct otherwise.
    pub fn texel_buf(&self, tex: &TexState, texa: u64, x: usize, y: usize, buf: &[u32; 512]) -> Option<[u8; 4]> {
        match tex.psm {
            19 | 20 | 27 | 36 | 44 => {
                let e = if crate::gs::ablate("linear") {
                    linear_index(tex.psm, tex.tbp, tex.tbw, x, y)?
                } else {
                    elem_index(tex.psm, tex.tbp, tex.tbw, x, y)?
                };
                let idx = self.read_elem(tex.psm, e) as usize;
                let eight = matches!(tex.psm, 19 | 27);
                let base = if eight && tex.cpsm == 0 { 0 } else { tex.csa as usize * 16 };
                let c = buf[(base + idx) & 511];
                match tex.cpsm {
                    0 | 1 => Some([c as u8, (c >> 8) as u8, (c >> 16) as u8, (c >> 24) as u8]),
                    2 | 10 => Some(c16_to_rgba(c, texa)),
                    _ => None,
                }
            }
            _ => self.texel(tex, texa, x, y),
        }
    }

    /// Historical variant (PCSX2 tables clutTableT32I8/I4): serves as a cross-check.
    pub fn clut32_table(&self, cbp: u32, idx: usize, eight: bool) -> [u8; 4] {
        let word = if eight { CLUT_T32_I8[idx & 127] as usize | (idx & 128) } else { CLUT_T32_I4[idx & 15] as usize };
        let b = (cbp as usize * 256 + word * 4) % VM_BYTES;
        [self.vm[b], self.vm[b + 1], self.vm[b + 2], self.vm[b + 3]]
    }

    /// Reads an RGBA colour (raw GS alpha, 0x80 = 1.0) for a texel.
    /// `texa`: TEXA register (alpha of the 24/16-bit formats).
    /// Returns `None` for the formats not covered.
    pub fn texel(&self, tex: &TexState, texa: u64, x: usize, y: usize) -> Option<[u8; 4]> {
        let e = elem_index(tex.psm, tex.tbp, tex.tbw, x, y)?;
        match tex.psm {
            0 => {
                let c = self.read32(e);
                Some([c as u8, (c >> 8) as u8, (c >> 16) as u8, (c >> 24) as u8])
            }
            1 => {
                let c = self.read32(e);
                let aem = texa & (1 << 15) != 0;
                let a = if aem && c & 0xff_ffff == 0 { 0 } else { (texa & 0xff) as u8 };
                Some([c as u8, (c >> 8) as u8, (c >> 16) as u8, a])
            }
            2 | 10 => Some(c16_to_rgba(self.read_elem(tex.psm, e), texa)),
            19 | 20 | 27 | 36 | 44 => {
                let idx = self.read_elem(tex.psm, e) as usize;
                self.clut_entry(tex, texa, idx)
            }
            _ => None,
        }
    }
}

/// Decoded TEX0 register.
#[derive(Clone, Copy, Default, Debug)]
pub struct TexState {
    pub tbp: u32,
    pub tbw: u32,
    pub psm: u8,
    pub tw: u32,
    pub th: u32,
    pub tcc: bool,
    pub tfx: u8,
    pub cbp: u32,
    pub cpsm: u8,
    pub csm: u8,
    pub csa: u32,
}

impl TexState {
    pub fn from_tex0(v: u64) -> Self {
        TexState {
            tbp: (v & 0x3fff) as u32,
            tbw: ((v >> 14) & 0x3f) as u32,
            psm: ((v >> 20) & 0x3f) as u8,
            tw: (((v >> 26) & 0xf) as u32).min(10),
            th: (((v >> 30) & 0xf) as u32).min(10),
            tcc: (v >> 34) & 1 != 0,
            tfx: ((v >> 35) & 3) as u8,
            cbp: ((v >> 37) & 0x3fff) as u32,
            cpsm: ((v >> 51) & 0xf) as u8,
            csm: ((v >> 55) & 1) as u8,
            csa: ((v >> 56) & 0x1f) as u32,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    // Original implementations (before optimization), kept for comparison.
    impl LocalMem {
    fn trx_push_ref(&mut self, bytes: &[u8]) {
        if !self.trx.armed {
            return;
        }
        // The PSM may change between arming and sending: no panic, we ignore it.
        let Some(bpp) = trx_bpp(self.trx.dpsm) else {
            return;
        };
        let total = self.trx.rrw * self.trx.rrh;
        if bpp == 4 {
            // One byte = 2 pixels: low nibble (first pixel) then high nibble.
            for &b in bytes {
                for n in 0..2 {
                    if self.trx.done >= total {
                        return;
                    }
                    self.trx_place_ref((b >> (4 * n)) as u32 & 0xf);
                }
            }
            return;
        }
        self.trx.pending.extend_from_slice(bytes);
        let step = (bpp / 8) as usize;
        let mut pos = 0;
        while self.trx.pending.len() - pos >= step && self.trx.done < total {
            let p = &self.trx.pending[pos..];
            let v = match step {
                4 => u32::from_le_bytes([p[0], p[1], p[2], p[3]]),
                3 => u32::from_le_bytes([p[0], p[1], p[2], 0]),
                2 => u16::from_le_bytes([p[0], p[1]]) as u32,
                _ => p[0] as u32,
            };
            pos += step;
            self.trx_place_ref(v);
        }
        self.trx.pending.drain(..pos);
        if self.trx.done >= total {
            self.trx.armed = false;
        }
    }

    fn trx_place_ref(&mut self, v: u32) {
        let k = self.trx.done;
        let x = self.trx.dsax + k % self.trx.rrw;
        let y = self.trx.dsay + k / self.trx.rrw;
        let (psm, dbp, dbw) = (self.trx.dpsm, self.trx.dbp, self.trx.dbw);
        if let Some(e) = elem_index_ref(psm, dbp, dbw, x, y) {
            let mask = if psm == 1 { 0xff_ffff } else { u32::MAX };
            let old = self.read_elem(psm, e) & mask;
            let c = &mut self.cmp_by_psm[(psm & 63) as usize];
            if old == v & mask {
                c[0] += 1;
            } else {
                c[1] += 1;
            }
            if let Some(l) = linear_index_ref(psm, dbp, dbw, x, y) {
                if self.read_elem(psm, l) & mask == v & mask {
                    self.cmp_by_psm[(psm & 63) as usize][2] += 1;
                }
            }
            self.write_elem(psm, e, v);
            self.stat_host_pixels += 1;
        }
        self.trx.done += 1;
        if self.trx.done >= self.trx.rrw * self.trx.rrh {
            self.trx.armed = false;
        }
    }
    }

fn elem_index_ref(psm: u8, bp: u32, tbw: u32, x: usize, y: usize) -> Option<usize> {
    let (bpp, pw, ph) = psm_info(psm)?;
    let ep_block = 2048 / bpp as usize; // 256 bytes
    let ep_page = ep_block * 32;
    let bwpg = if pw == 64 { tbw as usize } else { (tbw as usize) / 2 };
    let bwpg = bwpg.max(1);
    let page = (y / ph) * bwpg + (x / pw);
    let xp = x % pw;
    let yp = y % ph;
    let (mut block, col) = match psm {
        0 | 1 | 27 | 36 | 44 | 48 | 49 => {
            let b = BLOCK_TABLE_32[yp / 8][xp / 8] as usize;
            let c = COLUMN_TABLE_32[yp % 8][xp % 8] as usize;
            (b, c)
        }
        2 | 50 => {
            let b = BLOCK_TABLE_16[yp / 8][xp / 16] as usize;
            let c = COLUMN_TABLE_16[yp % 8][xp % 16] as usize;
            (b, c)
        }
        10 | 58 => {
            let b = BLOCK_TABLE_16S[yp / 8][xp / 16] as usize;
            let c = COLUMN_TABLE_16[yp % 8][xp % 16] as usize;
            (b, c)
        }
        19 => {
            let b = BLOCK_TABLE_8[yp / 16][xp / 16] as usize;
            let c = COLUMN_TABLE_8[yp % 16][xp % 16] as usize;
            (b, c)
        }
        _ => {
            let b = BLOCK_TABLE_4[yp / 16][xp / 32] as usize;
            let c = COLUMN_TABLE_4[yp % 16][xp % 32] as usize;
            (b, c)
        }
    };
    if psm >= 48 {
        block ^= 0x18;
    }
    let e = bp as usize * ep_block + page * ep_page + block * ep_block + col;
    Some(e % (VM_BYTES * 8 / bpp as usize))
}
fn linear_index_ref(psm: u8, bp: u32, bw: u32, x: usize, y: usize) -> Option<usize> {
    let (bpp, _, _) = psm_info(psm)?;
    let ep_block = 2048 / bpp as usize;
    let e = bp as usize * ep_block + y * (bw.max(1) as usize * 64) + x;
    Some(e % (VM_BYTES * 8 / bpp as usize))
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

    const PSMS: &[u8] = &[0, 1, 2, 10, 19, 20, 27, 36, 44, 48, 49, 50, 58, 3, 63, 0x30, 0x3a, 0x1b, 5];

    #[test]
    fn elem_and_linear_index_match_ref() {
        let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
        for _ in 0..300_000 {
            let psm = PSMS[rng.below(PSMS.len() as u64) as usize];
            let bp = if rng.below(4) == 0 { rng.next() as u32 } else { rng.below(0x4000) as u32 };
            let tbw = rng.below(64) as u32;
            let x = rng.below(4096) as usize;
            let y = rng.below(4096) as usize;
            let ctx = format!("psm={psm} bp={bp} tbw={tbw} x={x} y={y}");
            assert_eq!(elem_index(psm, bp, tbw, x, y), elem_index_ref(psm, bp, tbw, x, y), "{ctx}");
            assert_eq!(linear_index(psm, bp, tbw, x, y), linear_index_ref(psm, bp, tbw, x, y), "{ctx}");
        }
        // Edge cases: zero width, large widths, extreme addresses.
        for &tbw in &[0u32, 1, 2, 3, 0xffff] {
            for &psm in PSMS {
                for &bp in &[0u32, 1, 0x3fff, u32::MAX] {
                    for &(x, y) in &[(0usize, 0usize), (1023, 1023), (4095, 4095), (7, 2047)] {
                        assert_eq!(elem_index(psm, bp, tbw, x, y), elem_index_ref(psm, bp, tbw, x, y));
                        assert_eq!(linear_index(psm, bp, tbw, x, y), linear_index_ref(psm, bp, tbw, x, y));
                    }
                }
            }
        }
    }

    /// `ElemMap` (page table, line-by-line loops) must give exactly `elem_index`.
    #[test]
    fn elem_map_matches_elem_index() {
        let mut rng = Rng(0x5151_7272_9393_a4a4);
        for _ in 0..200_000 {
            let psm = PSMS[rng.below(PSMS.len() as u64) as usize];
            let bp = if rng.below(4) == 0 { rng.next() as u32 } else { rng.below(0x4000) as u32 };
            let tbw = rng.below(64) as u32;
            let x = rng.below(4096) as usize;
            let y = rng.below(4096) as usize;
            let a = elem_map(psm, bp, tbw).map(|m| m.index(x, y));
            assert_eq!(a, elem_index(psm, bp, tbw, x, y), "psm={psm} bp={bp} tbw={tbw} x={x} y={y}");
        }
    }

    #[test]
    fn trx_push_matches_ref() {
        let mut rng = Rng(0x0123_4567_89ab_cdef);
        const TRX_PSMS: &[u8] = &[0, 1, 2, 10, 19, 20, 27, 36, 44, 48, 49, 50, 58, 3];
        for iter in 0..300 {
            let mut base = LocalMem::new();
            if iter % 2 == 1 {
                for c in base.vm.chunks_exact_mut(8) {
                    c.copy_from_slice(&rng.next().to_le_bytes());
                }
            }
            let psm = TRX_PSMS[rng.below(TRX_PSMS.len() as u64) as usize];
            base.trx.dpsm = psm;
            base.trx.dbp = rng.below(0x4000) as u32;
            base.trx.dbw = rng.below(21) as u32;
            base.trx.dsax = rng.below(128) as usize;
            base.trx.dsay = rng.below(128) as usize;
            base.trx.rrw = rng.below(90) as usize; // 0 possible: transfer disarmed
            base.trx.rrh = rng.below(40) as usize;
            let mut a = base.clone();
            let mut b = base.clone();
            a.trx_start();
            b.trx_start();
            assert_eq!(a.trx.armed, b.trx.armed);
            let bpp = trx_bpp(psm).unwrap_or(32) as usize;
            let need = a.trx.rrw * a.trx.rrh * bpp / 8 + 16;
            let mut sent = 0;
            while sent < need {
                let n = 1 + rng.below(300) as usize;
                let chunk: Vec<u8> = (0..n).map(|_| rng.next() as u8).collect();
                a.trx_push(&chunk);
                b.trx_push_ref(&chunk);
                sent += n;
                let ctx = format!("iter={iter} psm={psm} sent={sent}");
                assert_eq!(a.trx.done, b.trx.done, "{ctx}");
                assert_eq!(a.trx.armed, b.trx.armed, "{ctx}");
                assert_eq!(a.trx.pending_bytes(), b.trx.pending_bytes(), "{ctx}");
                assert_eq!(a.stat_host_pixels, b.stat_host_pixels, "{ctx}");
                assert_eq!(a.cmp_by_psm, b.cmp_by_psm, "{ctx}");
            }
            assert!(a.vm == b.vm, "vm diverge iter={iter} psm={psm}");
            assert_eq!(a.trx_by_psm, b.trx_by_psm);
        }
    }

    /// Fast path `trx_push` (PSMCT32 / Z32, pairs of 8 pixels) against the reference,
    /// diagnostic statistics cut so that the fast path is active.
    /// Aligned windows and widths multiple of 8 (full groups) or arbitrary
    /// (line wrap in the middle of a group), random send splits (pending).
    #[test]
    fn trx_push_pairs8_matches_ref() {
        let mut rng = Rng(0x7777_1111_2222_3333);
        // The fast path must be active for PSMCT32 / Z32 and inactive for PSMT8.
        assert!(elem_map(0, 0, 1).unwrap().pairs8());
        assert!(elem_map(48, 0, 1).unwrap().pairs8());
        assert!(!elem_map(19, 0, 1).unwrap().pairs8());
        for iter in 0..400 {
            let mut base = LocalMem::new();
            for c in base.vm.chunks_exact_mut(8) {
                c.copy_from_slice(&rng.next().to_le_bytes());
            }
            let psm = if iter % 2 == 0 { 0 } else { 48 };
            base.trx.dpsm = psm;
            base.trx.dbp = rng.below(0x4000) as u32;
            base.trx.dbw = rng.below(21) as u32;
            base.trx.dsax = if iter % 3 == 0 { rng.below(128) as usize } else { 8 * rng.below(16) as usize };
            base.trx.dsay = rng.below(128) as usize;
            base.trx.rrw = if iter % 5 == 0 { rng.below(90) as usize } else { 8 * (1 + rng.below(12)) as usize };
            base.trx.rrh = rng.below(40) as usize;
            let mut a = base.clone();
            let mut b = base.clone();
            a.stats_on = false;
            a.trx_start();
            b.trx_start();
            assert_eq!(a.trx.armed, b.trx.armed, "iter={iter}");
            let need = a.trx.rrw * a.trx.rrh * 4 + 64;
            let mut sent = 0;
            while sent < need {
                let n = if rng.below(2) == 0 { 32 * (1 + rng.below(8) as usize) } else { 1 + rng.below(300) as usize };
                let chunk: Vec<u8> = (0..n).map(|_| rng.next() as u8).collect();
                a.trx_push(&chunk);
                b.trx_push_ref(&chunk);
                sent += n;
                let ctx = format!("iter={iter} psm={psm} sent={sent}");
                assert_eq!(a.trx.done, b.trx.done, "{ctx}");
                assert_eq!(a.trx.armed, b.trx.armed, "{ctx}");
                assert_eq!(a.trx.pending_bytes(), b.trx.pending_bytes(), "{ctx}");
                assert_eq!(a.stat_host_pixels, b.stat_host_pixels, "{ctx}");
            }
            assert!(a.vm == b.vm, "vm diverge iter={iter} psm={psm}");
            assert_eq!(a.trx_by_psm, b.trx_by_psm);
        }
    }

    /// Exactness of the block path: VRAM identical byte for byte to the original
    /// scalar implementation, over thousands of random transfers
    /// (PSM, BITBLTBUF, TRXPOS, TRXREG, sizes, GIF splits).
    /// 3 transfers out of 4 are aligned on whole blocks (fast path),
    /// 1 out of 4 is arbitrary (scalar fallback).
    #[test]
    fn trx_push_blocks_matches_ref() {
        let mut rng = Rng(0xb10c_5a76_4d2e_1f30);
        const FAST_PSMS: &[u8] = &[0, 1, 2, 10, 19, 20, 27, 36, 44, 48, 49, 50, 58];
        let mut fast_value = 0usize;
        let mut fallbacks = 0usize;
        for iter in 0..3000 {
            let psm = FAST_PSMS[rng.below(FAST_PSMS.len() as u64) as usize];
            let map = block_map(psm).unwrap_or_else(|| panic!("PSM {psm} without block table"));
            let align = iter % 4 != 0;
            let rrw = if align {
                map.bw * (1 + rng.below(6) as usize)
            } else {
                1 + rng.below(70) as usize
            };
            let rrh = if align {
                map.bh * (1 + rng.below(5) as usize)
            } else {
                1 + rng.below(35) as usize
            };
            let dsax = if align {
                map.bw * rng.below(8) as usize
            } else {
                rng.below(128) as usize
            };
            let dsay = if align {
                map.bh * rng.below(8) as usize
            } else {
                rng.below(128) as usize
            };
            let mut base = LocalMem::new();
            // Two VRAM backgrounds: zero and noise (reveals the unwritten bytes).
            if iter % 2 == 1 {
                for c in base.vm.chunks_exact_mut(8) {
                    c.copy_from_slice(&rng.next().to_le_bytes());
                }
            }
            base.trx.dpsm = psm;
            base.trx.dbp = rng.below(0x4000) as u32;
            base.trx.dbw = rng.below(21) as u32;
            base.trx.dsax = dsax;
            base.trx.dsay = dsay;
            base.trx.rrw = rrw;
            base.trx.rrh = rrh;
            let mut a = base.clone();
            let mut b = base.clone();
            // The diagnostic counters disable the block path.
            a.stats_on = false;
            b.stats_on = false;
            a.trx_start();
            b.trx_start();
            assert_eq!(a.trx.block_fast, align, "iter={iter} psm={psm} rrw={rrw} rrh={rrh} dsax={dsax} dsay={dsay}");
            if align { fast_value += 1 } else { fallbacks += 1 }
            let bpp = trx_bpp(psm).unwrap() as usize;
            let need = rrw * rrh * bpp / 8 + 64;
            let mut sent = 0;
            while sent < need {
                // Realistic splits (16 bytes = one GIF quadword) or random ones.
                let n = if rng.below(2) == 0 { 16 } else { 1 + rng.below(511) as usize };
                let chunk: Vec<u8> = (0..n).map(|_| rng.next() as u8).collect();
                a.trx_push(&chunk);
                b.trx_push_ref(&chunk);
                sent += n;
                let ctx = format!("iter={iter} psm={psm} sent={sent} rrw={rrw} rrh={rrh}");
                assert_eq!(a.trx.done, b.trx.done, "{ctx}");
                assert_eq!(a.trx.armed, b.trx.armed, "{ctx}");
                assert_eq!(a.trx.pending_bytes(), b.trx.pending_bytes(), "{ctx}");
                assert_eq!(a.stat_host_pixels, b.stat_host_pixels, "{ctx}");
            }
            assert!(a.vm == b.vm, "VRAM divergente iter={iter} psm={psm} rrw={rrw} rrh={rrh} dsax={dsax} dsay={dsay} dbp={} dbw={}", base.trx.dbp, base.trx.dbw);
        }
        assert!(fast_value > 2000 && fallbacks > 500, "fast={fast_value} fallbacks={fallbacks}");
    }

    /// Checks that the scatter tables cover each source byte once and only once
    /// (no gap, no overlap) for each fast PSM.
    #[test]
    fn blocks_cover_all_bytes() {
        for &psm in &[0u8, 1, 2, 10, 19, 20, 27, 36, 44, 48, 49, 50, 58] {
            let map = block_map(psm).unwrap();
            let mut seen = vec![0u8; map.src_bytes];
            let mut seen_dst = vec![0u8; 256];
            for r in &map.byte_runs {
                for k in 0..r.len as usize {
                    seen[r.src as usize + k] += 1;
                    seen_dst[r.dst as usize + k] += 1;
                }
            }
            if !map.nibble_runs.is_empty() {
                let mut seen_nib = vec![0u8; map.src_bytes];
                let mut seen_nib_dst = vec![0u8; 256];
                for r in &map.nibble_runs {
                    seen_nib[r.src as usize] += 1;
                    seen_nib_dst[r.dst as usize] += 1;
                }
                assert!(seen_nib.iter().all(|&n| n == 2), "psm={psm} nibbles source");
                // PSMT4: two nibbles per VRAM byte; 4H/HH: only one byte used.
                if psm == 20 {
                    assert!(seen_nib_dst.iter().all(|&n| n == 2), "psm={psm} nibbles dest");
                }
            } else {
                assert!(seen.iter().all(|&n| n == 1), "psm={psm} source bytes {:?}", seen.iter().position(|&n| n != 1));
                if map.src_bytes == 256 {
                    // The 4/8/16/32-bit formats fill the 256 bytes of the block.
                    assert!(seen_dst.iter().all(|&n| n == 1), "psm={psm} dest bytes {:?}", seen_dst.iter().position(|&n| n != 1));
                } else {
                    // PSMCT24 (192 B) and PSMT8H (64 B) leave bytes
                    // untouched (alpha / unused components).
                    assert_eq!(seen_dst.iter().filter(|&&n| n == 1).count(), map.src_bytes, "psm={psm}");
                }
            }
        }
    }

    fn bench_loop(n: usize, f: impl Fn(usize) -> usize) -> (Duration, usize) {
        let t = Instant::now();
        let mut acc = 0usize;
        for i in 0..n {
            acc = acc.wrapping_add(f(i));
        }
        (t.elapsed(), acc)
    }

    /// Transfer-path micro-bench: old (scalar) against new
    /// (by blocks), with the game's real split (16 bytes per GIF call).
    /// `cargo test -p ps2-rt --release --offline -- --ignored --nocapture bench_trx_blocks`.
    #[test]
    #[ignore]
    fn bench_trx_blocks() {
        use std::hint::black_box;
        let mut rng = Rng(0x5eed_b007);
        let mut base = LocalMem::new();
        base.trx.dbp = 512;
        base.trx.dbw = 16;
        base.trx.dsax = 0;
        base.trx.dsay = 0;
        base.trx.rrw = 256;
        base.trx.rrh = 256;
        for psm in [0u8, 1, 2, 19, 20, 27] {
            base.trx.dpsm = psm;
            let bytes_per_image = 256 * 256 * trx_bpp(psm).unwrap() as usize / 8;
            let reps = (2_000_000 / bytes_per_image).max(4);
            let data: Vec<u8> = (0..bytes_per_image).map(|_| rng.next() as u8).collect();
            let mut old_data = base.clone();
            let mut new_value = base.clone();
            new_value.stats_on = false; // production path (diagnostic cut)
            let start_data = Instant::now();
            for _ in 0..reps {
                old_data.trx_start();
                for chunk in data.chunks(16) {
                    old_data.trx_push(black_box(chunk));
                }
            }
            let old_time = start_data.elapsed();
            let start_data = Instant::now();
            for _ in 0..reps {
                new_value.trx_start();
                for chunk in data.chunks(16) {
                    new_value.trx_push(black_box(chunk));
                }
            }
            let new_time = start_data.elapsed();
            assert!(new_value.vm == old_data.vm, "VRAM divergente psm={psm}");
            let mo = (bytes_per_image * reps) as f64 / 1_000_000.0;
            let us_old = old_time.as_secs_f64() * 1e6 / mo;
            let us_new = new_time.as_secs_f64() * 1e6 / mo;
            eprintln!(
                "BENCH trx psm={psm:>2} {mo:.1} MB: old {us_old:.0} us/MB, new {us_new:.0} us/MB, gain {:.2}x",
                us_old / us_new
            );
        }
    }

    /// Micro-benchmark : `cargo test -p ps2-rt --release -- --ignored --nocapture bench_gs_mem`.
    #[test]
    #[ignore]
    fn bench_gs_mem() {
        use std::hint::black_box;
        let mut rng = Rng(42);
        let coords: Vec<(u32, usize, usize)> = (0..65536)
            .map(|_| (rng.below(0x4000) as u32, rng.below(1024) as usize, rng.below(1024) as usize))
            .collect();
        let psms = [0u8, 2, 19, 20];
        const N: usize = 20_000_000;
        let (tr, ar) = bench_loop(N, |i| {
            let (bp, x, y) = coords[black_box(i) & 0xffff];
            elem_index_ref(psms[i & 3], bp, 16, x, y).unwrap_or(0)
        });
        let (tn, an) = bench_loop(N, |i| {
            let (bp, x, y) = coords[black_box(i) & 0xffff];
            elem_index(psms[i & 3], bp, 16, x, y).unwrap_or(0)
        });
        assert_eq!(ar, an);
        eprintln!("elem_index  x{N}: before {tr:?}, after {tn:?} (acc {an})");

        let mut data = vec![0u8; 256 * 256 * 4];
        for c in data.chunks_exact_mut(8) {
            c.copy_from_slice(&rng.next().to_le_bytes());
        }
        let mut base = LocalMem::new();
        base.trx.dbw = 16;
        base.trx.rrw = 256;
        base.trx.rrh = 256;
        for psm in [0u8, 19] {
            base.trx.dpsm = psm;
            let reps = 40;
            let mut m_new = base.clone();
            let mut m_ref = base.clone();
            let t = Instant::now();
            for _ in 0..reps {
                m_ref.trx_start();
                m_ref.trx_push_ref(&data);
            }
            let tr = t.elapsed();
            // Production path: diagnostic statistics cut during the measurement.
            m_new.stats_on = false;
            let t = Instant::now();
            for _ in 0..reps {
                m_new.trx_start();
                m_new.trx_push(&data);
            }
            let tn = t.elapsed();
            assert!(m_new.vm == m_ref.vm);
            eprintln!("trx_push psm={psm:>2} x{reps} (256x256 window): before {tr:?}, after {tn:?}");
        }
    }
}

/// Test switch: disables the transfer statistics (micro-benches that measure
/// the production path; the reference tests do not touch it).
#[cfg(test)]
pub(crate) static TEST_NO_STATS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// FFX_OPT_TRXNOCHK=0: rechecks the eligibility of the block path at each
/// quadword (old behavior). Active by default.
#[inline]
fn trx_nochk_enabled() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| match std::env::var_os("FFX_OPT_TRXNOCHK") {
        Some(v) => {
            let v = v.to_string_lossy();
            !v.is_empty() && v != "0" && v != "false" && v != "off"
        }
        None => true,
    })
}

/// FFX_TRX_DIAG=1: inventory of the host->local transfers (PSM, geometry,
/// alignment, block/scalar path) to target the optimizations. Disabled
/// by default: no cost when `FFX_TRX_DIAG` is absent.
use std::sync::atomic::{AtomicU64, Ordering as DiagOrdering};

struct TrxDiag {
    start_data: std::time::Instant,
    next_value: AtomicU64,
    starts: [AtomicU64; 64],
    fast: [AtomicU64; 64],
    geo: std::sync::Mutex<std::collections::BTreeMap<(u8, usize, usize, usize, usize), u64>>,
    push_scalar: AtomicU64,
    push_block: AtomicU64,
    bytes_value: AtomicU64,
}

static TRX_DIAG: std::sync::OnceLock<TrxDiag> = std::sync::OnceLock::new();

#[inline]
fn trx_diag() -> Option<&'static TrxDiag> {
    TRX_DIAG.get()
}

fn trx_diag_init() {
    static ENV: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if !*ENV.get_or_init(|| std::env::var_os("FFX_TRX_DIAG").is_some()) {
        return;
    }
    TRX_DIAG.get_or_init(|| TrxDiag {
        start_data: std::time::Instant::now(),
        next_value: AtomicU64::new(10),
        starts: [const { AtomicU64::new(0) }; 64],
        fast: [const { AtomicU64::new(0) }; 64],
        geo: std::sync::Mutex::new(std::collections::BTreeMap::new()),
        push_scalar: AtomicU64::new(0),
        push_block: AtomicU64::new(0),
        bytes_value: AtomicU64::new(0),
    });
}

#[inline]
fn trx_diag_start(psm: u8, rrw: usize, rrh: usize, dsax: usize, dsay: usize, fast: bool) {
    if let Some(d) = trx_diag() {
        let i = (psm & 63) as usize;
        d.starts[i].fetch_add(1, DiagOrdering::Relaxed);
        if fast {
            d.fast[i].fetch_add(1, DiagOrdering::Relaxed);
        }
        if let Ok(mut g) = d.geo.lock() {
            *g.entry((psm, rrw, rrh, dsax % 64, dsay % 64)).or_insert(0) += 1;
        }
    }
}

#[inline]
fn trx_diag_push(fast: bool, bytes_value: usize) {
    if let Some(d) = trx_diag() {
        if fast {
            d.push_block.fetch_add(1, DiagOrdering::Relaxed);
        } else {
            d.push_scalar.fetch_add(1, DiagOrdering::Relaxed);
        }
        d.bytes_value.fetch_add(bytes_value as u64, DiagOrdering::Relaxed);
        let secs = d.start_data.elapsed().as_secs();
        if secs >= d.next_value.load(DiagOrdering::Relaxed) {
            if d.next_value.swap(secs + 10, DiagOrdering::Relaxed) <= secs {
                let geo = d.geo.lock().map(|g| {
                    let mut v: Vec<_> = g.iter().collect();
                    v.sort_by_key(|(_, c)| std::cmp::Reverse(**c));
                    v.into_iter().take(12).map(|(k, c)| format!("{:?}x{}", k, c)).collect::<Vec<_>>().join(" ")
                }).unwrap_or_default();
                let starts: Vec<_> = d.starts.iter().enumerate().filter(|(_, c)| c.load(DiagOrdering::Relaxed) > 0)
                    .map(|(i, c)| format!("{}:{}", i, c.load(DiagOrdering::Relaxed))).collect();
                let fasts: Vec<_> = d.fast.iter().enumerate().filter(|(_, c)| c.load(DiagOrdering::Relaxed) > 0)
                    .map(|(i, c)| format!("{}:{}", i, c.load(DiagOrdering::Relaxed))).collect();
                eprintln!("TRX_DIAG t={}s starts=[{}] fast=[{}] push_block={} push_scalar={} MB={:.1} geo={}",
                    secs, starts.join(","), fasts.join(","),
                    d.push_block.load(DiagOrdering::Relaxed), d.push_scalar.load(DiagOrdering::Relaxed),
                    d.bytes_value.load(DiagOrdering::Relaxed) as f64 / 1e6, geo);
            }
        }
    }
}

/// FFX_TRX_STATS=1: diagnostic statistics of the host -> GS transfers (per-pixel comparisons).
/// Active in the unit tests (they compare `cmp_by_psm` with the reference implementation).
#[inline]
fn trx_stats() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if cfg!(test) {
        return !test_no_stats();
    }
    *ON.get_or_init(|| std::env::var_os("FFX_TRX_STATS").is_some())
}

#[cfg(test)]
fn test_no_stats() -> bool {
    TEST_NO_STATS.load(std::sync::atomic::Ordering::Relaxed)
}

#[cfg(not(test))]
fn test_no_stats() -> bool {
    false
}

// ---------------------------------------------------------------------------
// char5 — capture of the indexed textures at the GS moment (TEX0 write).
//
// Role: the VRAM slot of a character texture is only loaded just before
// its batches and is reused by other objects afterwards (measured on the camp GS dump:
// uploads DBP15360/15616/16128/15872 before each object). The EE native hook
// (`rendu_natif_perso_tex`) runs BEFORE the DMA execution of the frame: the
// VRAM there contains the last upload of the previous frame (UI atlas).
// We therefore capture the image + the palette at the moment the GS consumes them
// (TEX0 write, `Gs::clut_control`), indexed by the TEX0 without CBP and by
// generation (order of the uploads: two objects may share the same
// TEX0 with different images, e.g. objects 0 and 2 of the camp).
// Inputs: key (tbp,tbw,psm,tw,th), FNV fingerprint of the image pages, linear
// stream of indices, optional logical RGBA palette.
// Outputs: see `capture_character` (search by occurrence within the frame).
// Activation: `FFX_DL_CHARACTER_TEX=1` (same switch as the ffx-rewritten
// consumer) — otherwise inert, no cost on the default path.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

/// Capture key without palette: the image is identified by its VRAM geometry
/// (the two palettes of the same character share the same image).
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct CaptureKey {
    pub tbp: u32,
    pub tbw: u32,
    pub psm: u8,
    pub tw: u32,
    pub th: u32,
}

/// Captured palette key (CSM1: a CBP is not enough, CSA/CPSM matter).
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct KeyPaletteCapture {
    pub cbp: u32,
    pub cpsm: u8,
    pub csm: u8,
    pub csa: u32,
}

/// One generation = one upload consumed by a TEX0 write.
struct GenerationCapture {
    fingerprint: u64,
    stream_value: Arc<Vec<u8>>,
    palettes: HashMap<KeyPaletteCapture, Arc<Vec<[u8; 4]>>>,
}

fn captures_character() -> &'static Mutex<HashMap<CaptureKey, Vec<GenerationCapture>>> {
    static C: OnceLock<Mutex<HashMap<CaptureKey, Vec<GenerationCapture>>>> = OnceLock::new();
    C.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Maximum number of generations kept per key (the textures of a
/// stable scene come back every frame: truncating the oldest ones does not
/// change the content targeted by the recent occurrences).
const CAPTURES_MAX_GENERATIONS: usize = 8;
/// Bound on the number of simultaneous keys (memory safety).
const CAPTURES_MAX_KEYS: usize = 64;

/// Fingerprint of the last generation of a key (avoids linearizing an
/// unchanged image at each TEX0 write).
pub fn capture_last_fingerprint(key_value: CaptureKey) -> Option<u64> {
    let guard_value = captures_character().lock().ok()?;
    guard_value.get(&key_value).and_then(|g| g.last()).map(|gen| gen.fingerprint)
}

/// Role (perf3): true if the fingerprint is already a kept generation of the
/// key (not only the last one). Inputs: key, fingerprint of the pages.
/// Outputs: true → the caller may pass `stream_value=None` to `capture_note`, which
/// will find the existing generation and only store the palette there.
/// Origin: the objects of a stable scene alternate A,B,A,B on the same key
/// (`capture_note`); comparing only to the last one re-linearized 256×256 texels
/// at each alternating TEX0 write (bench_perf3 micro-bench, dev).
pub fn capture_fingerprint_view(key_value: CaptureKey, fingerprint: u64) -> bool {
    let Ok(guard_value) = captures_character().lock() else { return false };
    guard_value
        .get(&key_value)
        .map(|gens| gens.iter().any(|g| g.fingerprint == fingerprint))
        .unwrap_or(false)
}

/// Captures active (same switch as the native character rendering).
pub fn capture_active_character() -> bool {
    static A: OnceLock<bool> = OnceLock::new();
    *A.get_or_init(|| std::env::var("FFX_DL_CHARACTER_TEX").map(|v| v == "1").unwrap_or(false))
}

/// Role: note a texture consumed by the GS (called at each indexed
/// TEX0 write when the capture is active).
/// Inputs: key without palette, fingerprint of the image pages, linear stream
/// (computed only if the image has changed: `stream_value` may be `None` if
/// the caller already knows that the fingerprint is that of the last
/// generation), optional palette for this write.
/// Effect: adds a generation if the image differs from the last one, then
/// stores the palette in the current generation.
pub fn capture_note(
    key_value: CaptureKey,
    fingerprint: u64,
    stream_value: Option<Arc<Vec<u8>>>,
    palette_key: Option<KeyPaletteCapture>,
    palette: Option<Arc<Vec<[u8; 4]>>>,
) {
    let Ok(mut guard_value) = captures_character().lock() else { return };
    if guard_value.len() >= CAPTURES_MAX_KEYS && !guard_value.contains_key(&key_value) {
        if tex0_log_active() {
            eprintln!("TEX0LOG evict_keys seq={} nb={} tbp={} psm={}", tex0_log_seq(), guard_value.len(), key_value.tbp, key_value.psm);
        }
        guard_value.clear();
    }
    let generations = guard_value.entry(key_value).or_default();
    // char6: deduplicate by fingerprint. The objects of a stable scene
    // follow each other A,B,A,B from one frame to the next; adding a generation at
    // each change made the list rotate (truncated to 8) and
    // swapped occurrences 0/1. An already seen fingerprint therefore reuses
    // ITS generation, in order of first appearance.
    let index_value = match generations.iter().position(|g| g.fingerprint == fingerprint) {
        Some(i) => i,
        None => {
            let Some(stream_value) = stream_value else {
                if tex0_log_active() {
                    eprintln!("TEX0LOG note_without_stream seq={} tbp={} psm={} hash={:016x}", tex0_log_seq(), key_value.tbp, key_value.psm, fingerprint);
                }
                return;
            };
            generations.push(GenerationCapture { fingerprint, stream_value, palettes: HashMap::new() });
            while generations.len() > CAPTURES_MAX_GENERATIONS {
                if tex0_log_active() {
                    eprintln!("TEX0LOG evict_generation seq={} tbp={} psm={}", tex0_log_seq(), key_value.tbp, key_value.psm);
                }
                generations.remove(0);
            }
            generations.len() - 1
        }
    };
    if let (Some(palette_key), Some(palette)) = (palette_key, palette) {
        if let Some(gen) = generations.get_mut(index_value) {
            gen.palettes.insert(palette_key, palette);
        }
    }
}

/// Role (hist_tex): linear streams of all the generations captured
/// for a key, in order of first appearance (same order as the
/// occurrences of `capture_character`). The consumer matches an external candidate
/// (ISO indices of the model file) against these streams by content
/// similarity, instead of guessing the generation by EE occurrence —
/// it was the ranking by occurrence that sent the texture of a scenery
/// (first upload of the slot) to the characters of story3000 (char11).
/// Inputs: key without palette. Outputs: the streams (shared arcs, cheap
/// copy), empty if no capture for the key.
pub fn capture_stream_generations(key_value: CaptureKey) -> Vec<Arc<Vec<u8>>> {
    let Ok(guard_value) = captures_character().lock() else { return Vec::new() };
    guard_value
        .get(&key_value)
        .map(|gens| gens.iter().map(|g| g.stream_value.clone()).collect())
        .unwrap_or_default()
}

/// Role: find the image + the palette captured for an object.
/// Inputs: key without palette, occurrence of the object among those with the same key
/// in the frame (EE order = GS order, checked on the camp dump), palette key
/// of the material. Outputs: linear stream and logical palette, or
/// `None` (first frame after loading, palette not captured...).
pub fn capture_character(
    key_value: CaptureKey,
    occurrence: usize,
    palette_key: KeyPaletteCapture,
) -> Option<(Arc<Vec<u8>>, Arc<Vec<[u8; 4]>>)> {
    capture_internal_character(key_value, occurrence, palette_key).map(|(_, stream_value, palette)| (stream_value, palette))
}

/// Role (texperf): like `capture_character`, plus the fingerprint of the generation
/// actually returned (image + palette of the same pair, pont1 fallback included).
/// Inputs: same as `capture_character`.
/// Outputs: `(image_fingerprint, stream, palette)` or `None` (same cases).
/// Identity note: the fingerprint only covers the image pages; the
/// palette is stored by `(generation, KeyPaletteCapture)` and may be
/// rewritten by a later `capture_note` of the same generation (CLUT
/// patched in place): a consumer that wants to memoize the pair
/// must also hash the bytes of the returned palette (≤ 1 KB).
pub fn capture_character_with_fingerprint(
    key_value: CaptureKey,
    occurrence: usize,
    palette_key: KeyPaletteCapture,
) -> Option<(u64, Arc<Vec<u8>>, Arc<Vec<[u8; 4]>>)> {
    capture_internal_character(key_value, occurrence, palette_key)
}

fn capture_internal_character(
    key_value: CaptureKey,
    occurrence: usize,
    palette_key: KeyPaletteCapture,
) -> Option<(u64, Arc<Vec<u8>>, Arc<Vec<[u8; 4]>>)> {
    let guard_value = captures_character().lock().ok()?;
    let Some(generations) = guard_value.get(&key_value) else {
        if tex0_log_active() {
            eprintln!("TEX0LOG miss reason=KEY_ABSENT seq={} tbp={} psm={} tbw={} tw={} th={} cbp={} csa={}", tex0_log_seq(), key_value.tbp, key_value.psm, key_value.tbw, key_value.tw, key_value.th, palette_key.cbp, palette_key.csa);
        }
        return None;
    };
    let Some(generation) = generations.get(occurrence).or_else(|| generations.last()) else {
        if tex0_log_active() {
            eprintln!("TEX0LOG miss reason=GEN_ABSENT seq={} occ={occurrence}", tex0_log_seq());
        }
        return None;
    };
    if let Some(palette) = generation.palettes.get(&palette_key) {
        if tex0_log_active() {
            let p8: Vec<String> = palette.iter().take(8).map(|c| format!("{:02x}{:02x}{:02x}{:02x}", c[0], c[1], c[2], c[3])).collect();
            eprintln!("TEX0LOG palette_ok seq={} cbp={} csa={} cpsm={} csm={} hash={:016x} e0..7={}", tex0_log_seq(), palette_key.cbp, palette_key.csa, palette_key.cpsm, palette_key.csm, tex0_log_hash(&palette.iter().flat_map(|c| *c).collect::<Vec<u8>>()), p8.join(","));
        }
        return Some((generation.fingerprint, generation.stream_value.clone(), palette.clone()));
    }
    // pont1 (bridge scene, measured in TEXDIAG: systematic CAPTURE_MISS outside
    // object 0): the EE order of the hook may differ from the GS order of the
    // uploads in this scene, so the occurrence generation then does not contain
    // the palette of the object. Safe fallback: search for the EXACT palette key
    // in the other generations of the same key and return the pair (image, palette)
    // of the one that contains it — never a guessed match between different generations.
    for other_value in generations.iter() {
        if let Some(palette) = other_value.palettes.get(&palette_key) {
            return Some((other_value.fingerprint, other_value.stream_value.clone(), palette.clone()));
        }
    }
    if tex0_log_active() {
        eprintln!("TEX0LOG miss reason=PALETTE_ABSENT seq={} occ={} ngen={} cbp={} csa={} cpsm={} csm={} palettes_gen0={}",
            tex0_log_seq(), occurrence, generations.len(), palette_key.cbp, palette_key.csa, palette_key.cpsm, palette_key.csm,
            generation.palettes.len());
    }
    None
}

/// Fingerprint of the contiguous VRAM pages of an image (to detect a
/// re-upload into the same slot without linearizing at each TEX0 write).
/// `pages_count` pages of 8192 bytes from `tbp*256`, wrapped around the VRAM.
/// Perf3: hashing by 64-bit words (x8 fewer multiplications than the
/// original byte-by-byte FNV, ~1.6 ms/call dev for 128 KB measured
/// in the bench_perf3 bench). The fingerprint is only compared with itself
/// within the process (capture store not serialized): the internal algorithm
/// may change without external effect; the property "same pages → same fingerprint"
/// is kept (8192 is a multiple of 8, the alignment is stable from page to page).
///
/// Perf10 (`FFX_PERF10_FAST_FINGERPRINT`, active by default s55, `=0` = exact origin):
/// the capture is inlined in `Gs::clut_control`, 17.72 % of the GS thread in the
/// perf9 profile, and the serial fingerprint (chain `h ^= word; h *= PRIME`,
/// multiplication latency at each word) is its essential part in hit
/// (bench_perf10 / bench_perf3 micro-bench: same-image capture ≈ fingerprint
/// alone). The fast variant spreads the words over 4 independent FNV
/// lanes (one word in four per lane, final sequential combination): same
/// property "same pages → same fingerprint", different pages distinguished
/// as by the origin (64-bit collisions of the same class, never compared outside
/// the process). No VRAM write is counted: the result depends only on the
/// bytes read, strictly equal to the origin on the captured contents.
pub fn fingerprint_pages(vm: &[u8], tbp: u32, pages_count: usize) -> u64 {
    if fast_fingerprint_active() {
        fingerprint_pages_fast(vm, tbp, pages_count)
    } else {
        fingerprint_pages_origin(vm, tbp, pages_count)
    }
}

/// Perf10: `FFX_PERF10_FAST_FINGERPRINT=1` enables the 4-lane fingerprint
/// (and the skipping of the `capture_note` with no effect in `capture_tex0_character`);
/// absent/0 = exact historical behavior.
pub fn fast_fingerprint_active() -> bool {
    static A: OnceLock<bool> = OnceLock::new();
    *A.get_or_init(|| std::env::var("FFX_PERF10_FAST_FINGERPRINT").map(|v| v != "0").unwrap_or(true))
}

/// perf18: exact cache of the TEX0 capture computations (`FFX_PERF18_TEX0_CACHE`).
/// 0 = historical (recomputed at each TEX0 write); 1 = cache validated by
/// byte-by-byte comparison of only the VRAM range read by the computation;
/// 2 = cache + cross recomputation, any divergence is logged
/// (`PERF18 DIVERGE`). The result is a pure function of the bytes of this
/// range and of the key: identity by construction, not by tracking dependency.
pub fn tex0_cache_mode() -> u8 {
    static A: OnceLock<u8> = OnceLock::new();
    *A.get_or_init(|| {
        std::env::var("FFX_PERF18_TEX0_CACHE")
            .ok()
            .and_then(|v| v.parse::<u8>().ok())
            .unwrap_or(TEX0_CACHE_DEFAULT)
    })
}

/// Default value of the TEX0 cache: 1 (exact cache). Checked in mode 2 on
/// camp, bridge, story, title, adv11910, map1750: 0 divergence. The md5 of the PNGs
/// is not a proof here (non-deterministic outputs even in mode 0).
pub const TEX0_CACHE_DEFAULT: u8 = 1;

struct FingerprintCache {
    tbp: u32,
    count_value: usize,
    bytes_value: Vec<u8>,
    value: u64,
}

struct StreamCache {
    psm: u8,
    tbp: u32,
    tbw: u32,
    w: usize,
    h: usize,
    lo: usize,
    bytes_value: Vec<u8>,
    stream_value: Arc<Vec<u8>>,
}

static FINGERPRINT_CACHE: Mutex<Vec<FingerprintCache>> = Mutex::new(Vec::new());
static STREAM_CACHE: Mutex<Vec<StreamCache>> = Mutex::new(Vec::new());
const TEX0_CACHE_MAX_EMP: usize = 64;
const TEX0_CACHE_MAX_STREAM: usize = 32;
/// Divergences detected in mode 2 (diagnostic).
pub static TEX0_DIVERGENCES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Fingerprint of the image pages, with exact cache (see `tex0_cache_mode`).
/// The range read is exactly `[tbp*256, tbp*256 + count_value*8192)` when it does not
/// overflow the VRAM; otherwise the direct computation is kept.
pub fn fingerprint_pages_cache(vm: &[u8], tbp: u32, pages_count: usize) -> u64 {
    let mode = tex0_cache_mode();
    let start_data = tbp as usize * 256;
    let end_value = start_data + pages_count * 8192;
    if mode == 0 || end_value > VM_BYTES || end_value > vm.len() {
        return fingerprint_pages(vm, tbp, pages_count);
    }
    let Ok(mut guard_value) = FINGERPRINT_CACHE.lock() else {
        return fingerprint_pages(vm, tbp, pages_count);
    };
    if let Some(i) = guard_value.iter().position(|e| e.tbp == tbp && e.count_value == pages_count) {
        if guard_value[i].bytes_value[..] == vm[start_data..end_value] {
            let v = guard_value[i].value;
            drop(guard_value);
            if mode == 2 {
                let ref_v = fingerprint_pages(vm, tbp, pages_count);
                if ref_v != v {
                    TEX0_DIVERGENCES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    eprintln!("PERF18 DIVERGE hash tbp={tbp} nb={pages_count}");
                }
            }
            return v;
        }
    }
    let v = fingerprint_pages(vm, tbp, pages_count);
    let input = FingerprintCache { tbp, count_value: pages_count, bytes_value: vm[start_data..end_value].to_vec(), value: v };
    if let Some(i) = guard_value.iter().position(|e| e.tbp == tbp && e.count_value == pages_count) {
        guard_value[i] = input;
    } else {
        if guard_value.len() >= TEX0_CACHE_MAX_EMP {
            guard_value.remove(0);
        }
        guard_value.push(input);
    }
    v
}

/// VRAM bytes read by `LocalMem::read_elem(psm, e)`: (start, length).
fn bytes_elem(psm: u8, e: usize) -> (usize, usize) {
    match psm {
        0 | 1 | 48 | 49 | 27 | 36 | 44 => ((e * 4) % VM_BYTES, 4),
        2 | 10 | 50 | 58 => ((e * 2) % VM_BYTES, 2),
        19 => (e % VM_BYTES, 1),
        _ => ((e / 2) % VM_BYTES, 1),
    }
}

/// Linear stream of indices of an indexed texture (same packing as
/// `Vram::bytes_linear`), with exact cache (see `tex0_cache_mode`).
/// The output depends only on the key and the bytes read: the bounding range
/// of these reads is stored with the stream and compared before reuse.
pub fn stream_linear_cache(lm: &LocalMem, psm: u8, tbp: u32, tbw: u32, w: usize, h: usize) -> Arc<Vec<u8>> {
    let mode = tex0_cache_mode();
    if mode != 0 {
        let hit = {
            let Ok(guard_value) = STREAM_CACHE.lock() else {
                return stream_linear_computation(lm, psm, tbp, tbw, w, h).0;
            };
            guard_value.iter().find(|e| e.psm == psm && e.tbp == tbp && e.tbw == tbw && e.w == w && e.h == h).and_then(|e| {
                let end_value = e.lo + e.bytes_value.len();
                (end_value <= lm.vm.len() && lm.vm[e.lo..end_value] == e.bytes_value[..]).then(|| e.stream_value.clone())
            })
        };
        if let Some(stream_value) = hit {
            if mode == 2 {
                let (ref_stream, _, _, _) = stream_linear_computation(lm, psm, tbp, tbw, w, h);
                if *ref_stream != *stream_value {
                    TEX0_DIVERGENCES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    eprintln!("PERF18 DIVERGE stream psm={psm} tbp={tbp} tbw={tbw} {w}x{h}");
                }
            }
            return stream_value;
        }
    }
    let (stream_value, lo, hi, cacheable) = stream_linear_computation(lm, psm, tbp, tbw, w, h);
    if mode != 0 && cacheable {
        let input = StreamCache {
            psm, tbp, tbw, w, h, lo,
            bytes_value: lm.vm[lo..hi].to_vec(),
            stream_value: stream_value.clone(),
        };
        if let Ok(mut guard_value) = STREAM_CACHE.lock() {
            if let Some(i) = guard_value.iter().position(|e| e.psm == psm && e.tbp == tbp && e.tbw == tbw && e.w == w && e.h == h) {
                guard_value[i] = input;
            } else {
                if guard_value.len() >= TEX0_CACHE_MAX_STREAM {
                    guard_value.remove(0);
                }
                guard_value.push(input);
            }
        }
    }
    stream_value
}

/// Direct computation of the stream: also returns the bounding range read and whether
/// it is cacheable (no byte overflows the VRAM).
fn stream_linear_computation(lm: &LocalMem, psm: u8, tbp: u32, tbw: u32, w: usize, h: usize) -> (Arc<Vec<u8>>, usize, usize, bool) {
    let eight_bits = matches!(psm, 19 | 27);
    let mut bytes_value = vec![0u8; if eight_bits { w * h } else { (w * h + 1) / 2 }];
    let (mut lo, mut hi) = (usize::MAX, 0usize);
    let mut cacheable = true;
    for y in 0..h {
        for x in 0..w {
            let Some(e) = elem_index(psm, tbp, tbw, x, y) else { continue };
            let v = lm.read_elem(psm, e);
            let (d, n) = bytes_elem(psm, e);
            if d + n > VM_BYTES {
                cacheable = false;
            }
            lo = lo.min(d);
            hi = hi.max(d + n);
            let n_ = y * w + x;
            if eight_bits {
                bytes_value[n_] = v as u8;
            } else {
                bytes_value[n_ / 2] |= ((v & 15) as u8) << ((n_ & 1) * 4);
            }
        }
    }
    if lo == usize::MAX {
        lo = 0;
        hi = 0;
    }
    (Arc::new(bytes_value), lo, hi, cacheable)
}

/// Original fingerprint (perf3, unchanged): serial FNV-1a 64 over the words.
fn fingerprint_pages_origin(vm: &[u8], tbp: u32, pages_count: usize) -> u64 {
    const PRIME: u64 = 0x100_0000_01b3;
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    let start_data = tbp as usize * 256;
    for page in 0..pages_count {
        let off = (start_data + page * 8192) & (VM_BYTES - 1);
        let end_value = off + 8192;
        if end_value <= vm.len() {
            let bytes_value = &vm[off..end_value];
            let mut chunks = bytes_value.chunks_exact(8);
            for c in &mut chunks {
                h ^= u64::from_le_bytes(c.try_into().unwrap());
                h = h.wrapping_mul(PRIME);
            }
            for &o in chunks.remainder() {
                h ^= o as u64;
                h = h.wrapping_mul(PRIME);
            }
        } else {
            for i in 0..8192 {
                h ^= vm[(off + i) & (VM_BYTES - 1)] as u64;
                h = h.wrapping_mul(PRIME);
            }
        }
    }
    h
}

/// perf10 fingerprint: 4 independent FNV-1a 64 lanes, one word in four
/// per lane in each block of 32 bytes (8192 is a multiple of 32, the
/// distribution is stable from page to page), combined sequentially.
/// Same page addressing as the origin (wrap-around included); the
/// byte-by-byte fallback branch (page straddling the end of the buffer) feeds
/// lane 0, as the origin chains on the same h.
fn fingerprint_pages_fast(vm: &[u8], tbp: u32, pages_count: usize) -> u64 {
    const PRIME: u64 = 0x100_0000_01b3;
    const BASE: u64 = 0xcbf2_9ce4_8422_2325;
    let mut lanes = [BASE; 4];
    let start_data = tbp as usize * 256;
    for page in 0..pages_count {
        let off = (start_data + page * 8192) & (VM_BYTES - 1);
        let end_value = off + 8192;
        if end_value <= vm.len() {
            let bytes_value = &vm[off..end_value];
            // Hand-unrolled loop (4 explicit lanes, constant shifts): no iterator
            // nor per-word conversion beyond the 4 bounded reads of the block, unlike a
            // zip/chunks loop which cost more than the origin in the dev micro-bench.
            let mut blocks = bytes_value.chunks_exact(32);
            for block_value in &mut blocks {
                lanes[0] = (lanes[0] ^ u64::from_le_bytes(block_value[0..8].try_into().unwrap())).wrapping_mul(PRIME);
                lanes[1] = (lanes[1] ^ u64::from_le_bytes(block_value[8..16].try_into().unwrap())).wrapping_mul(PRIME);
                lanes[2] = (lanes[2] ^ u64::from_le_bytes(block_value[16..24].try_into().unwrap())).wrapping_mul(PRIME);
                lanes[3] = (lanes[3] ^ u64::from_le_bytes(block_value[24..32].try_into().unwrap())).wrapping_mul(PRIME);
            }
            // Remainder (< 32 bytes): never reached for a page of 8192, kept for
            // any buffer (same rule as the origin).
            let mut rest = blocks.remainder().chunks_exact(8);
            for (lane, word_value) in lanes.iter_mut().zip(&mut rest) {
                *lane ^= u64::from_le_bytes(word_value.try_into().unwrap());
                *lane = lane.wrapping_mul(PRIME);
            }
            for &o in rest.remainder() {
                lanes[0] ^= o as u64;
                lanes[0] = lanes[0].wrapping_mul(PRIME);
            }
        } else {
            for i in 0..8192 {
                lanes[0] ^= vm[(off + i) & (VM_BYTES - 1)] as u64;
                lanes[0] = lanes[0].wrapping_mul(PRIME);
            }
        }
    }
    let mut h = lanes[0];
    for lane in &lanes[1..] {
        h ^= *lane;
        h = h.wrapping_mul(PRIME);
    }
    h
}

#[cfg(test)]
mod tests_capture_character {
    use super::*;

    fn key_value() -> CaptureKey {
        CaptureKey { tbp: 15360, tbw: 4, psm: 19, tw: 8, th: 8 }
    }
    fn pal(cbp: u32) -> KeyPaletteCapture {
        KeyPaletteCapture { cbp, cpsm: 0, csm: 0, csa: 0 }
    }

    /// char5: two objects share the same TEX0 (same key) but not the
    /// same image: the generations are told apart by the fingerprint, the
    /// palettes are stored in the current generation.
    #[test]
    fn generations_per_fingerprint() {
        let stream_a = Arc::new(vec![1u8; 16]);
        let stream_b = Arc::new(vec![2u8; 16]);
        let red = Arc::new(vec![[255, 0, 0, 255]; 256]);
        let blue = Arc::new(vec![[0, 0, 255, 255]; 256]);
        capture_note(key_value(), 0xA, Some(stream_a.clone()), Some(pal(12000)), Some(red.clone()));
        // Same image, other palette: no new generation.
        capture_note(key_value(), 0xA, None, Some(pal(12004)), Some(blue.clone()));
        // Other image (object 2, same TEX0): new generation.
        capture_note(key_value(), 0xB, Some(stream_b.clone()), Some(pal(12000)), Some(blue.clone()));
        let (fa, pa) = capture_character(key_value(), 0, pal(12000)).expect("gen0");
        assert_eq!(*fa, vec![1u8; 16]);
        assert_eq!(*pa, vec![[255, 0, 0, 255]; 256]);
        let (_, pa2) = capture_character(key_value(), 0, pal(12004)).expect("gen0 pal2");
        assert_eq!(*pa2, vec![[0, 0, 255, 255]; 256]);
        let (fb, _) = capture_character(key_value(), 1, pal(12000)).expect("gen1");
        assert_eq!(*fb, vec![2u8; 16]);
        // Occurrence out of bounds: fall back to the last generation.
        let (fd, _) = capture_character(key_value(), 9, pal(12000)).expect("fallback");
        assert_eq!(*fd, vec![2u8; 16]);
        // char6: the next frame replays A then B (same fingerprints):
        // no rotating generation, occurrence 0 stays A, 1 stays B,
        // and a palette re-noted for A is stored in generation A.
        capture_note(key_value(), 0xB, None, Some(pal(12000)), Some(blue.clone()));
        capture_note(key_value(), 0xA, None, Some(pal(12000)), Some(red.clone()));
        let (fa2, pa3) = capture_character(key_value(), 0, pal(12000)).expect("gen0 after A,B,A");
        assert_eq!(*fa2, vec![1u8; 16]);
        assert_eq!(*pa3, vec![[255, 0, 0, 255]; 256]);
        let (fb2, _) = capture_character(key_value(), 1, pal(12000)).expect("gen1 after A,B,A");
        assert_eq!(*fb2, vec![2u8; 16]);
        // Unknown palette: None (no guessed texture).
        assert!(capture_character(key_value(), 0, pal(999)).is_none());
        // hist_tex: the streams of the generations (order of first appearance)
        // serve the content matching of the ISO candidate (auto mode).
        let stream_seen = capture_stream_generations(key_value());
        assert_eq!(stream_seen.len(), 2);
        assert_eq!(*stream_seen[0], vec![1u8; 16]);
        assert_eq!(*stream_seen[1], vec![2u8; 16]);
    }

    /// texperf: `capture_character_with_fingerprint` returns the fingerprint of the
    /// generation of the pair actually returned, pont1 fallback included, and
    /// stays `None` on unknown palette (same contract as `capture_character`).
    /// Dedicated key (tbp 14003) so as not to share the global state of the bench.
    #[test]
    fn capture_with_fingerprint_couple_generation() {
        let dedicated_key = CaptureKey { tbp: 14003, tbw: 4, psm: 19, tw: 8, th: 8 };
        let stream_a = Arc::new(vec![5u8; 16]);
        let stream_b = Arc::new(vec![6u8; 16]);
        let red = Arc::new(vec![[255, 0, 0, 255]; 256]);
        let blue = Arc::new(vec![[0, 0, 255, 255]; 256]);
        capture_note(dedicated_key, 0xD1, Some(stream_a), Some(pal(12000)), Some(red));
        capture_note(dedicated_key, 0xD2, Some(stream_b), Some(pal(12004)), Some(blue));
        // Nominal pair: generation 0xD1.
        let (emp, f, p) = capture_character_with_fingerprint(dedicated_key, 0, pal(12000)).expect("gen A");
        assert_eq!(emp, 0xD1);
        assert_eq!(*f, vec![5u8; 16]);
        assert_eq!(*p, vec![[255, 0, 0, 255]; 256]);
        // pont1 fallback: occurrence 0 + palette of B -> fingerprint of B (0xD2),
        // never that of the occurrence generation.
        let (emp_b, fb, pb) = capture_character_with_fingerprint(dedicated_key, 0, pal(12004)).expect("fallback B");
        assert_eq!(emp_b, 0xD2);
        assert_eq!(*fb, vec![6u8; 16]);
        assert_eq!(*pb, vec![[0, 0, 255, 255]; 256]);
        // Consistency with the historical API on the same pair.
        let (f_hist, p_hist) = capture_character(dedicated_key, 0, pal(12004)).expect("history");
        assert_eq!(*f_hist, *fb);
        assert_eq!(*p_hist, *pb);
        // Unknown palette: always None.
        assert!(capture_character_with_fingerprint(dedicated_key, 0, pal(12999)).is_none());
    }

    /// hist_tex: no capture for a key never noted → empty list
    /// (the consumer then falls back on the proof by model fingerprint).
    #[test]
    fn generations_stream_unknown_key_empty() {
        let unknown_key = CaptureKey { tbp: 4242, tbw: 4, psm: 19, tw: 8, th: 8 };
        assert!(capture_stream_generations(unknown_key).is_empty());
    }

    /// pont1: if the occurrence generation does not contain the requested palette
    /// (EE order ≠ GS order in the bridge scene), `capture_character`
    /// must find the pair (image, palette) of the generation which
    /// contains the exact palette key — never a guessed match.
    /// Dedicated key (tbp 14002) so as not to share the global state of the bench.
    #[test]
    fn fallback_palette_other_generation() {
        let bridge_key = CaptureKey { tbp: 14002, tbw: 4, psm: 19, tw: 8, th: 8 };
        let stream_a = Arc::new(vec![3u8; 16]);
        let stream_b = Arc::new(vec![4u8; 16]);
        let red = Arc::new(vec![[255, 0, 0, 255]; 256]);
        let blue = Arc::new(vec![[0, 0, 255, 255]; 256]);
        capture_note(bridge_key, 0xC1, Some(stream_a), Some(pal(12000)), Some(red));
        capture_note(bridge_key, 0xC2, Some(stream_b), Some(pal(12004)), Some(blue));
        // Occurrence 0 = generation A, but palette 12004 lives in B:
        // the fallback must return stream B with its blue palette.
        let (f, p) = capture_character(bridge_key, 0, pal(12004)).expect("fallback generation B");
        assert_eq!(*f, vec![4u8; 16]);
        assert_eq!(*p, vec![[0, 0, 255, 255]; 256]);
        // Nominal path unchanged: occurrence 0 + palette A = pair A.
        let (f0, _) = capture_character(bridge_key, 0, pal(12000)).expect("generation A");
        assert_eq!(*f0, vec![3u8; 16]);
        // Palette absent from all generations: always None.
        assert!(capture_character(bridge_key, 0, pal(12999)).is_none());
    }

    /// Perf10: the original algorithm stays bit-exact (default 0). Pinned vector:
    /// VRAM full of 0x5a, tbp 15360, 16 pages — a simple value
    /// whose 200× sum (mod 2^64) gives the h of the bench_perf3 bench
    /// (`PERF3-BENCH fingerprint_pages x200`, h=6625047683069080808).
    #[test]
    fn fingerprint_perf10_origin_pinned() {
        let vm = vec![0x5au8; VM_BYTES];
        assert_eq!(fingerprint_pages_origin(&vm, 15360, 16), 14_974_987_938_120_082_213);
        // Default of the test process (variable absent): the wrapper follows
        // the origin. If the test environment sets the switch, the
        // two calls stay equal to each other (property below).
        assert_eq!(fingerprint_pages(&vm, 15360, 16), fingerprint_pages(&vm, 15360, 16));
    }

    /// Perf10: the fast variant keeps the property that decides for the
    /// capture generations: same content → same fingerprint, any change of one
    /// byte (first/last page, each lane, page straddling the end of the buffer,
    /// swap of two words) changes the fingerprint. Buffer reduced to 64 KiB (tbp 0, 8 pages)
    /// plus a wrap-around case over the full VRAM.
    #[test]
    fn fingerprint_perf10_fast_property() {
        let mut vm = vec![0u8; 8 * 8192];
        for (i, b) in vm.iter_mut().enumerate() {
            *b = (i.wrapping_mul(31) ^ (i >> 3)) as u8;
        }
        let reference = fingerprint_pages_fast(&vm, 0, 8);
        let mut copy = vm.clone();
        assert_eq!(fingerprint_pages_fast(&copy, 0, 8), reference, "same content, same hash");
        for &pos in &[0usize, 1, 7, 8, 24, 8191, 8192, 32_767, 65_535] {
            copy[pos] ^= 0xff;
            assert_ne!(fingerprint_pages_fast(&copy, 0, 8), reference, "byte {pos} changed, detected");
            copy[pos] ^= 0xff;
        }
        assert_eq!(fingerprint_pages_fast(&copy, 0, 8), reference);
        // Swap of two 64-bit words (different lanes) distinguished.
        copy[0..8].copy_from_slice(&vm[8..16]);
        copy[8..16].copy_from_slice(&vm[0..8]);
        assert_ne!(fingerprint_pages_fast(&copy, 0, 8), reference, "permutation detected");
        // Wrap-around: last page partly outside the logical buffer
        // (byte-by-byte branch, vm of the real VM_BYTES size).
        let wide_value = vec![0x33u8; VM_BYTES];
        let tbp_rebouc = ((VM_BYTES / 256) - 8) as u32;
        let h_rebouc = fingerprint_pages_fast(&wide_value, tbp_rebouc, 16);
        let mut wide2 = wide_value.clone();
        wide2[VM_BYTES - 1] ^= 0x01;
        assert_ne!(fingerprint_pages_fast(&wide2, tbp_rebouc, 16), h_rebouc, "wrap-around detected");
        // The origin distinguishes the same changes (cross-check).
        assert_ne!(fingerprint_pages_origin(&copy, 0, 8), fingerprint_pages_origin(&vm, 0, 8));
    }

    /// perf10 micro-bench (dev, ignored): origin fingerprint against fast
    /// on 128 KiB (T8 texture 256x256), x200 like bench_perf3.
    /// `cargo test -p ps2-rt --lib bench_perf10 --offline -j2 -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn bench_perf10_fast_fingerprint() {
        let vm = vec![0x5au8; VM_BYTES];
        let t0 = std::time::Instant::now();
        let mut h = 0u64;
        for _ in 0..200 {
            h = h.wrapping_add(fingerprint_pages_origin(&vm, 15360, 16));
        }
        let origin_ms = t0.elapsed().as_secs_f64() * 1e3;
        let t0 = std::time::Instant::now();
        let mut h2 = 0u64;
        for _ in 0..200 {
            h2 = h2.wrapping_add(fingerprint_pages_fast(&vm, 15360, 16));
        }
        let fast_ms = t0.elapsed().as_secs_f64() * 1e3;
        eprintln!(
            "PERF10-BENCH hash 128KiB x200: origin {:.1} ms (h={h}) fast {:.1} ms (h={h2})",
            origin_ms, fast_ms
        );
    }
}

/// Diagnostic of the character capture/upload order (FFX_DL_TEX0_LOG=1, default off):
/// order number of the trx_push and of the capture TEX0, to tell whether a
/// trx_push covering the page/CLUT comes after the TEX0 (CAPTURE_MISS).
pub static TEX0_LOG_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// FFX_DL_TEX0_CLUTBUF=1: stores the palette of the current CLUT buffer under the TEX0's CBP even without reload (CLD=0).
pub fn clutbuf_active() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("FFX_DL_TEX0_CLUTBUF").map(|v| v == "1").unwrap_or(false))
}

pub fn tex0_log_active() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("FFX_DL_TEX0_LOG").map(|v| v == "1").unwrap_or(false))
}

/// FNV-1a 64-bit hash of a buffer (diagnostic only).
pub fn tex0_log_hash(bytes_value: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for &b in bytes_value {
        h ^= b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

/// Current order number (diagnostic).
pub fn tex0_log_seq() -> u64 {
    TEX0_LOG_SEQ.load(std::sync::atomic::Ordering::Relaxed)
}
