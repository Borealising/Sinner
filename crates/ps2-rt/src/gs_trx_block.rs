//! Host → CPU VRAM transfers by blocks of 256 bytes (hot path `trx_push`).
//!
//! Role: replace the loop "one pixel = one call to `elem_index` + `write_elem`"
//! by an accumulation of the IMAGE bytes in a source block, then a scatter
//! of this block to the VRAM using tables precomputed once and for all.
//!
//! Inputs: destination PSM, window position (BITBLTBUF / TRXPOS / TRXREG),
//! bytes sent by the GIF IMAGE (16 bytes per call in practice).
//! Outputs: modified VRAM, `done` / `stat_host_pixels` counters identical to the
//! scalar path; no state change for the cases not handled.
//!
//! Origin: organization of the blocks/pages of PCSX2 `GSLocalMemory.cpp` and
//! `GSTables.cpp` (taken as they are in `gs_tables.rs`), swizzle table
//! of `ps2-web-recomp/runtime/src/gs/gs.cpp:79-118` (`build_tables`). The scatter tables
//! below are derived from the page table of `gs_mem.rs`,
//! hence exactly consistent with the reference scalar path.
//!
//! A VRAM block = 256 bytes:
//! - PSMCT32 / Z32: 8×8 pixels, 4 bytes/pixel → 29 copies of 8 or 16 bytes;
//! - PSMCT16 / Z16: 16×8 pixels, 2 bytes/pixel → copies of 2 or 4 bytes;
//! - PSMT8: 16×16 pixels, 1 byte/pixel → copies of 1 or 2 bytes;
//! - PSMT4 (runtime's 8-bit convention): 32×16 pixels, 2 pixels/byte;
//! - PSMCT24: 8×8 pixels, 3 bytes/pixel (VRAM alpha preserved);
//! - PSMT8H / PSMT4HL / PSMT4HH: bytes/nibbles in the PSMCT32 word.

use crate::gs_mem::{page_tab, trx_bpp, PageTab, VM_BYTES};
use std::sync::OnceLock;

/// Copy of a range of contiguous bytes from the source block to the VRAM.
#[derive(Clone, Copy, Debug)]
pub(crate) struct ByteRun {
    /// First byte in the block's source buffer.
    pub src: u16,
    /// First byte in the VRAM block (relative to the start of the block).
    pub dst: u16,
    /// Number of bytes copied.
    pub len: u8,
    /// PSMCT24: the 3 RGB bytes overwrite bytes 0-2 of the word, the alpha is kept.
    pub alpha_preserve: bool,
}

/// Writing of a nibble (PSMT4, PSMT4HL, PSMT4HH) preserving the other nibble.
#[derive(Clone, Copy, Debug)]
pub(crate) struct NibbleRun {
    /// Source byte (contains two pixels: low nibble then high nibble).
    pub src: u16,
    /// Destination VRAM byte (relative to the start of the block).
    pub dst: u16,
    /// Shift of the nibble within the VRAM byte (0 or 4).
    pub shift: u8,
    /// Is the source nibble the high nibble of the source byte?
    pub high_nibble: bool,
}

/// Geometry of a block and write program for a given PSM.
pub(crate) struct BlockMap {
    /// Origin PSM of the table (the PSMT8 path depends on `psm == 19`).
    pub psm: u8,
    /// Page table the scatters come from (gives `tab`, `pw`, `mask`).
    pub page: &'static PageTab,
    /// Width / height of a block in pixels of the transfer window.
    pub bw: usize,
    pub bh: usize,
    /// Blocks per page in each direction (to find the page from (bx,by)).
    pub bpx: usize,
    pub bpy: usize,
    /// Source bytes consumed to fill a block (256 except PSMCT24/8H/4H).
    pub src_bytes: usize,
    /// Contiguous byte copies (formats ≥ 8 bits/pixel transferred).
    pub byte_runs: Vec<ByteRun>,
    /// Nibble writes (formats 4 bits/pixel transferred).
    pub nibble_runs: Vec<NibbleRun>,
    /// PSMT8: flat permutation of the 256 source bytes to their relative address
    /// in the block (256 runs of 1 byte in `byte_runs` otherwise).
    pub perm8: Option<[u8; 256]>,
}

/// Precomputed scatter tables, one per PSM (48 entries, lazy construction).
static BLOCK_MAPS: [OnceLock<Option<&'static BlockMap>>; 64] = [const { OnceLock::new() }; 64];

/// Retrieves (and builds if needed) the table of a PSM, or `None` if not handled.
pub(crate) fn block_map(psm: u8) -> Option<&'static BlockMap> {
    *BLOCK_MAPS[(psm & 63) as usize].get_or_init(|| build_block_map(psm).map(|m| &*Box::leak(Box::new(m))))
}

/// Switch `FFX_GS_TRX_FAST`: active by default, `=0` restores the scalar path.
pub(crate) fn fast_enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| match std::env::var_os("FFX_GS_TRX_FAST") {
        Some(v) => {
            let v = v.to_string_lossy();
            !v.is_empty() && v != "0" && v != "false" && v != "off"
        }
        None => true,
    })
}

/// FFX_OPT_TRXFAST=0: restores the generic copy of the runs (A/B isolated on the
/// same binary). Active by default. Does not touch `fast_enabled` (the block path
/// stays the same), only the way each run is copied.
pub(crate) fn copy_fast_enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| match std::env::var_os("FFX_OPT_TRXFAST") {
        Some(v) => {
            let v = v.to_string_lossy();
            !v.is_empty() && v != "0" && v != "false" && v != "off"
        }
        None => true,
    })
}

/// FFX_OPT_TRXPERM=0: restores the 256 one-byte runs for PSMT8 (A/B).
pub(crate) fn perm8_enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| match std::env::var_os("FFX_OPT_TRXPERM") {
        Some(v) => {
            let v = v.to_string_lossy();
            !v.is_empty() && v != "0" && v != "false" && v != "off"
        }
        None => true,
    })
}

/// Copies a VRAM run by specializing the current lengths: `copy_from_slice`
/// with a dynamic length goes through `memcpy@GLIBC` (~20 cycles/call), whereas
/// the PSMCT32/16 runs are 8 or 4 bytes and fit in one or two registers.
/// Precondition: `d + n <= VM_BYTES` and `s + n <= src.len()` (guaranteed by the
/// `byte_runs` tables built once and for all in `build_block_map`).
#[inline(always)]
fn copy_run(vm: &mut [u8], d: usize, src: &[u8], s: usize, n: usize) {
    match n {
        1 => vm[d] = src[s],
        2 => vm[d..d + 2].copy_from_slice(&src[s..s + 2]),
        4 => vm[d..d + 4].copy_from_slice(&src[s..s + 4]),
        8 => vm[d..d + 8].copy_from_slice(&src[s..s + 8]),
        16 => vm[d..d + 16].copy_from_slice(&src[s..s + 16]),
        _ => vm[d..d + n].copy_from_slice(&src[s..s + n]),
    }
}

/// Builds the scatter table of a block for a PSM.
///
/// Role: for each pixel of the block at the origin of a page, compute the position
/// of its bytes in the VRAM block (from `PageTab::tab`, hence without copying
/// the PCSX2 tables), then group the contiguous bytes on both sides.
/// Inputs: `psm` (destination format). Outputs: geometry + write programs.
fn build_block_map(psm: u8) -> Option<BlockMap> {
    let page = page_tab(psm)?;
    let bpp = trx_bpp(psm)?;
    // `mask` = (VM_BYTES*8 / storage_bits) - 1 = 2^n - 1: trailing_ones
    // gives n, so 25 - n = log2(storage_bits) (VM_BYTES*8 = 2^25).
    let storage_bits = 1u32 << (25 - page.mask.trailing_ones());
    // Block geometry: 256 bytes of storage in all cases.
    let (bw, bh) = match (page.pw, storage_bits) {
        (64, 32) => (8, 8),
        (64, 16) => (16, 8),
        (128, 8) => (16, 16),
        (128, 4) => (32, 16),
        _ => return None,
    };
    let bpx = page.pw / bw;
    let bpy = (page.tab.len() / page.pw) / bh;
    let src_bytes = bw * bh * bpp as usize / 8;
    let base = page.tab[0] as usize; // element of pixel (0,0) of block (0,0)
    let mut byte_runs = Vec::new();
    let mut nibble_runs = Vec::new();
    let mut perm8 = None;

    if bpp >= 8 {
        // One "destination source" table per source byte, then merge of the
        // contiguous ranges on both sides (PSMCT32 pixel pairs, PSMCT16 words, etc.).
        let mut dst_of_src = vec![-1i32; src_bytes];
        for j in 0..bh {
            for i in 0..bw {
                let off = page.tab[j * page.pw + i] as usize - base; // element in the block
                let pixel = j * bw + i;
                let step = (bpp / 8) as usize;
                for s in 0..step {
                    let src = pixel * step + s;
                    let dst = match storage_bits {
                        32 => off * 4 + if psm == 27 { 3 } else { s }, // PSMT8H: high byte
                        16 => off * 2 + s,
                        _ => off, // PSMT8
                    };
                    if src >= src_bytes || dst >= 256 {
                        return None;
                    }
                    dst_of_src[src] = dst as i32;
                }
            }
        }
        let mut src = 0;
        while src < src_bytes {
            if dst_of_src[src] < 0 {
                src += 1;
                continue;
            }
            let dst = dst_of_src[src] as usize;
            let mut len = 1;
            while src + len < src_bytes
                && dst_of_src[src + len] == dst as i32 + len as i32
                && len < 16
            {
                len += 1;
            }
            byte_runs.push(ByteRun {
                src: src as u16,
                dst: dst as u16,
                len: len as u8,
                alpha_preserve: matches!(psm, 1 | 49), // PSMCT24 / PSMZ24: alpha preserved by write_elem
            });
            src += len;
        }
        // PSMT8: each source byte has its own VRAM address (256 runs of 1).
        // A flat permutation avoids 256 `ByteRun` reads and 256 calls
        // to `copy_from_slice` of one byte per block.
        if psm == 19 && src_bytes == 256 && dst_of_src.iter().all(|d| *d >= 0) {
            let mut p = [0u8; 256];
            for (j, d) in dst_of_src.iter().enumerate() {
                p[j] = *d as u8;
            }
            perm8 = Some(p);
        }
    } else {
        // One source byte = two pixels. Each pixel can land in a different
        // VRAM byte: we emit two nibble writes with a mask.
        for j in 0..bh {
            for i in 0..bw {
                let off = page.tab[j * page.pw + i] as usize - base;
                let pixel = j * bw + i;
                let dst = match storage_bits {
                    4 => off / 2,       // PSMT4: 2 elements per byte
                    _ => off * 4 + 3,   // PSMT4HL / PSMT4HH : mot PSMCT32
                };
                let shift = match psm {
                    36 => 0,            // PSMT4HL: low nibble of the high byte
                    44 => 4,            // PSMT4HH: high nibble of the high byte
                    _ => (off & 1) as u8 * 4,
                };
                if pixel / 2 >= src_bytes || dst >= 256 {
                    return None;
                }
                nibble_runs.push(NibbleRun {
                    src: (pixel / 2) as u16,
                    dst: dst as u16,
                    shift,
                    high_nibble: (pixel & 1) != 0,
                });
            }
        }
    }
    Some(BlockMap {
        psm,
        page,
        bw,
        bh,
        bpx,
        bpy,
        src_bytes,
        byte_runs,
        nibble_runs,
        perm8,
    })
}

/// Transfer of a complete block to the VRAM.
///
/// Role: scatter the `src_bytes` bytes of `src` to a VRAM block.
/// Inputs: PSM table, coordinates of the block in the window, width of the
/// surface in pages, base address `dbp`, source bytes of the block.
/// Outputs: modified VRAM (identical to `write_elem` pixel by pixel).
#[allow(clippy::too_many_arguments)]
pub(crate) fn write_block(
    map: &BlockMap,
    vm: &mut [u8],
    block_x: usize,
    block_y: usize,
    bwpg: usize,
    dbp: u32,
    src: &[u8],
) {
    let page = (block_y / map.bpy) * bwpg + (block_x / map.bpx);
    let cx = (block_x % map.bpx) * map.bw;
    let cy = (block_y % map.bpy) * map.bh;
    // VRAM element of the block corner: the page table already contains the block
    // number (with the XOR 0x18 of the Z formats) and the column of pixel (0,0).
    let elem = dbp as usize * map.page.ep_block
        + page * map.page.ep_page
        + map.page.tab[cy * map.page.pw + cx] as usize;
    let base = elem_byte_base(map, elem);
    let mask = VM_BYTES - 1;

    if perm8_enabled() && map.psm == 19 {
        if let Some(perm) = map.perm8 {
            // PSMT8: 256 bytes, one run each. A single pass indexes into
            // the permutation table, with a single fallback test outside the loop.
            if base + 255 < VM_BYTES {
                for j in 0..256 {
                    vm[base + perm[j] as usize] = src[j];
                }
            } else {
                for j in 0..256 {
                    vm[(base + perm[j] as usize) & mask] = src[j];
                }
            }
            return;
        }
    }

    for run in &map.byte_runs {
        let d = (base + run.dst as usize) & mask;
        let n = run.len as usize;
        let s = run.src as usize;
        if run.alpha_preserve && n == 3 {
            // PSMCT24: 3 RGB bytes per pixel, the high byte of the word is kept.
            let old = read_word(vm, d);
            let v = (old & 0xff00_0000) | u32::from_le_bytes([src[s], src[s + 1], src[s + 2], 0]);
            write_word(vm, d, v);
        } else if run.alpha_preserve {
            // PSMZ24: 4 bytes transferred per pixel, but `write_elem` only replaces
            // the 3 low bytes. A range may contain several pixels
            // (PSMCT32 pairs): we process the range word by word.
            debug_assert_eq!(n % 4, 0);
            for k in (0..n).step_by(4) {
                let word_addr = (d + k) & mask;
                let old = read_word(vm, word_addr);
                let v = (old & 0xff00_0000)
                    | u32::from_le_bytes([src[s + k], src[s + k + 1], src[s + k + 2], 0]);
                write_word(vm, word_addr, v);
            }
        } else if d + n <= VM_BYTES {
            if copy_fast_enabled() {
                copy_run(vm, d, src, s, n);
            } else {
                vm[d..d + n].copy_from_slice(&src[s..s + n]);
            }
        } else {
            // Overflow at the end of the VRAM: the scalar path applies the mask
            // to each element; we split the copy to stay identical.
            let first = VM_BYTES - d;
            vm[d..].copy_from_slice(&src[s..s + first]);
            vm[..n - first].copy_from_slice(&src[s + first..s + n]);
        }
    }

    for run in &map.nibble_runs {
        let d = (base + run.dst as usize) & mask;
        let nibble = if run.high_nibble {
            src[run.src as usize] >> 4
        } else {
            src[run.src as usize] & 0xf
        };
        let shift = run.shift;
        let mask_nibble = 0x0f << shift;
        vm[d] = (vm[d] & !mask_nibble) | ((nibble << shift) & mask_nibble);
    }
}

/// Reads a 32-bit word in VRAM with wrap-around on 4 MiB (as `LocalMem::read32`).
#[inline(always)]
fn read_word(vm: &[u8], addr: usize) -> u32 {
    let mask = VM_BYTES - 1;
    u32::from_le_bytes([
        vm[addr],
        vm[(addr + 1) & mask],
        vm[(addr + 2) & mask],
        vm[(addr + 3) & mask],
    ])
}

/// Writes a 32-bit word in VRAM with wrap-around on 4 MiB (as `LocalMem::write32`).
#[inline(always)]
fn write_word(vm: &mut [u8], addr: usize, value: u32) {
    let mask = VM_BYTES - 1;
    let bytes = value.to_le_bytes();
    vm[addr] = bytes[0];
    vm[(addr + 1) & mask] = bytes[1];
    vm[(addr + 2) & mask] = bytes[2];
    vm[(addr + 3) & mask] = bytes[3];
}

/// Byte address of a VRAM element, with the same mask as `read_elem`/`write_elem`.
#[inline(always)]
fn elem_byte_base(map: &BlockMap, elem: usize) -> usize {
    let bits = 1u32 << (25 - map.page.mask.trailing_ones());
    match bits {
        32 => (elem << 2) & (VM_BYTES - 1),
        16 => (elem << 1) & (VM_BYTES - 1),
        8 => elem & (VM_BYTES - 1),
        _ => (elem >> 1) & (VM_BYTES - 1), // PSMT4: one element = one nibble
    }
}

