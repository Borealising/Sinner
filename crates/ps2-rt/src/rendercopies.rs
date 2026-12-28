//! PROBE "COPIES 0x0010e028": `FFX_RENDER_COPIES=<file>`.
//!
//! Role: record `a0`/`a1`/`a2`/`ra` at EVERY entry into `FUN_0010e028`
//! (fromSPR DMA kick that fills the 0x00800000 chain), then aggregate
//! by `(a0, ra, source, destination)`. Goal: identify the SOURCE zone of the
//! copied buffer, to then point `FFX_RENDER_WRITERS_ZONES` at it.
//!
//! Inputs: `&Ctx` at the entry of block 0x0010e028 (`$4`/`$5`/`$6` = a0/a1/a2
//! and `$31` = `$ra`, still intact), DMA registers `0x1000d010` (MADR =
//! destination), `0x1000d020` (QWC), `0x1000d080` (SADR = source offset),
//! `0x1000d000` (CHCR) and `ctx.spr_sep` (separate SPR or RAM alias 0..0x4000).
//!
//! Outputs: Markdown table in `FFX_RENDER_COPIES`, with a line
//! `zone_source=<start>-<end>` reusable as is as the value of
//! `FFX_RENDER_WRITERS_ZONES`. Nothing without the environment variable.
//!
//! Origin: experiments (FUN_0010e028, FUN_00119370) and
//! `lib.rs:1698` (`Ctx::from_spr_dma`: `self.wq(dst, self.rq(...sadr))`).
//!
//! Cost: `COPIES_ON` read once. Without `FFX_RENDER_COPIES`, `Ctx::tick`
//! keeps its fast path and `copy_input` is never called.

use std::collections::HashMap;
use std::fs::{File, OpenOptions};
use std::io::{Seek, Write};
use std::sync::LazyLock;
use std::sync::Mutex;
use std::sync::OnceLock;

/// True as soon as `FFX_RENDER_COPIES` is defined (single test at entry).
pub static COPIES_ON: LazyLock<bool> =
    LazyLock::new(|| std::env::var_os("FFX_RENDER_COPIES").is_some());

/// Entry address of the function to watch (`FUN_0010e028`).
pub const COPY_ADDRESS: u32 = 0x0010_e028;

/// Registers of the fromSPR channel (base 0x1000d000), read by `from_spr_dma`
/// (lib.rs:1700-1703).
const REG_CHCR_FROM_SPR: u32 = 0x1000_d000;
const REG_MADR_FROM_SPR: u32 = 0x1000_d010;
const REG_QWC_FROM_SPR: u32 = 0x1000_d020;
const REG_SADR_FROM_SPR: u32 = 0x1000_d080;

/// Scratchpad: 16 KB. `SADR` is masked with `0x3ff0` by `from_spr_dma`,
/// so the source zone to watch is at most this size.
const SPR_SIZE: u32 = 0x4000;
const SADR_MASK: u32 = 0x3ff0;
const BASE_SPR_SEPARATE: u32 = 0x7000_0000;

/// Base used by the game to encode the end of the buffer in `a0`
/// (`FUN_0011d810` builds the chain at 0x70000000 or 0x70002000).
const BASE_ARG_A0: u32 = 0x7000_0000;

/// Identity of a copy: the arguments and the source/destination pair.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct CopyKey {
    a0: u32,
    ra: u32,
    source: u32,
    madr: u32,
}

/// Aggregated statistics of a copy.
struct StatCopy {
    calls: u64,
    images: u64,
    first_image: u64,
    last_image: u64,
    a1: u32,
    a2: u32,
    sadr: u32,
    qwc_register: u32,
    qwc_code_a0: u32,
    chcr: u32,
}

/// Global state of the copies probe: aggregates + output file.
struct ProbeCopies {
    file_value: File,
    path_value: String,
    stats: HashMap<CopyKey, StatCopy>,
    order: Vec<CopyKey>,
    image_last: u64,
    image_last_array: u64,
    images_views: u64,
    total_inputs: u64,
}

/// Log opened on the first call only.
static PROBE_COPIES: OnceLock<Option<Mutex<ProbeCopies>>> = OnceLock::new();

fn probe_copies() -> Option<&'static Mutex<ProbeCopies>> {
    PROBE_COPIES
        .get_or_init(|| {
            let path_value = std::env::var("FFX_RENDER_COPIES").ok()?;
            let file_value = OpenOptions::new()
                .create(true)
                .write(true)
                .truncate(true)
                .open(&path_value)
                .ok()?;
            Some(Mutex::new(ProbeCopies {
                file_value,
                path_value,
                stats: HashMap::new(),
                order: Vec::new(),
                image_last: u64::MAX,
                image_last_array: u64::MAX,
                images_views: 0,
                total_inputs: 0,
            }))
        })
        .as_ref()
}

/// Reads an MMIO register of the fromSPR channel (0 if never written).
fn register_value(ctx: &crate::Ctx, address_value: u32) -> u32 {
    ctx.io.get(&address_value).copied().unwrap_or(0)
}

/// Address actually read by `from_spr_dma` as the source. With `spr_sep`,
/// the SPR is at 0x70000000; otherwise it is the RAM alias 0..0x4000.
fn source_address(ctx: &crate::Ctx, sadr: u32) -> u32 {
    let offset = sadr & SADR_MASK;
    if ctx.spr_sep {
        BASE_SPR_SEPARATE | offset
    } else {
        offset
    }
}

/// Records an entry in `FUN_0010e028`. Called from `Ctx::tick`
/// only when `FFX_RENDER_COPIES` is defined.
#[cold]
#[inline(never)]
pub fn copy_input(ctx: &crate::Ctx) {
    let Some(lock_value) = probe_copies() else { return };
    let Ok(mut state_value) = lock_value.lock() else { return };

    let image = ctx.vblank_frames;
    if image != state_value.image_last {
        state_value.images_views += 1;
        state_value.image_last = image;
    }

    let a0 = ctx.u32(4);
    let a1 = ctx.u32(5);
    let a2 = ctx.u32(6);
    let ra = ctx.u32(31);
    let sadr = register_value(ctx, REG_SADR_FROM_SPR);
    let madr = register_value(ctx, REG_MADR_FROM_SPR);
    let qwc_register = register_value(ctx, REG_QWC_FROM_SPR);
    let chcr = register_value(ctx, REG_CHCR_FROM_SPR);
    let source = source_address(ctx, sadr);
    let qwc_code_a0 = a0.wrapping_sub(BASE_ARG_A0) >> 4;

    let key_value = CopyKey { a0, ra, source, madr };
    if !state_value.stats.contains_key(&key_value) {
        state_value.order.push(key_value);
        state_value.stats.insert(
            key_value,
            StatCopy {
                calls: 0,
                images: 0,
                first_image: image,
                last_image: image,
                a1,
                a2,
                sadr,
                qwc_register,
                qwc_code_a0,
                chcr,
            },
        );
    }
    let statistic = state_value.stats.get_mut(&key_value).unwrap();

    statistic.calls += 1;
    if statistic.last_image != image {
        statistic.images += 1;
        statistic.last_image = image;
    }
    state_value.total_inputs += 1;

    if state_value.image_last_array != image {
        state_value.write_array();
        state_value.image_last_array = image;
    }
}

impl ProbeCopies {
    /// Most frequent source (the one that weighs most in entries) and its
    /// 16 KB zone, in the format expected by `FFX_RENDER_WRITERS_ZONES`.
    fn zone_source_main(&self) -> (u32, u32) {
        let key_value = self
            .order
            .iter()
            .max_by_key(|key_value| self.stats.get(key_value).map(|s| s.calls).unwrap_or(0));
        let source = key_value.map(|c| c.source).unwrap_or(0);
        (source, source.wrapping_add(SPR_SIZE))
    }

    /// Rewrites the whole table, sorted by decreasing number of calls.
    fn write_array(&mut self) {
        let (source, source_end) = self.zone_source_main();
        let zones: Vec<String> = self
            .order
            .iter()
            .map(|key_value| format!("0x{:08x}-0x{:08x}", key_value.source, key_value.source.wrapping_add(SPR_SIZE)))
            .collect();
        let mut lines_value = vec![
            format!(
                "# Copies 0x0010e028 — vbl={} ({} images, {} entries)",
                self.image_last, self.images_views, self.total_inputs
            ),
            format!("# zone_source=0x{source:08x}-0x{source_end:08x}"),
            format!("# zones_source={}", zones.join(",")),
        ];
        for key_value in &self.order {
            lines_value.push(format!(
                "# destination=0x{:08x} a0=0x{:08x} ra=0x{:08x}",
                key_value.madr, key_value.a0, key_value.ra
            ));
        }
        lines_value.push(String::new());

        lines_value.push("| a0 (buffer end) | a1 | a2 | ra | source | source_end | dest(MADR) | SADR | QWC(reg) | QWC(a0) | CHCR | calls | images | first_vbl |".to_string());
        lines_value.push("|---|---|---|---|---|---|---|---|---:|---:|---|---|---:|".to_string());
        let mut keyed: Vec<CopyKey> = self.order.clone();
        keyed.sort_by_key(|key_value| {
            std::cmp::Reverse(self.stats.get(key_value).map(|s| s.calls).unwrap_or(0))
        });
        for key_value in keyed {
            let s = &self.stats[&key_value];
            lines_value.push(format!(
                "| 0x{:08x} | 0x{:08x} | 0x{:08x} | 0x{:08x} | 0x{:08x} | 0x{:08x} | 0x{:08x} | 0x{:04x} | {} | {} | 0x{:x} | {} | {} | {} |",
                key_value.a0, s.a1, s.a2, key_value.ra, key_value.source,
                key_value.source.wrapping_add(SPR_SIZE), key_value.madr, s.sadr,
                s.qwc_register, s.qwc_code_a0, s.chcr, s.calls, s.images,
                s.first_image
            ));
        }

        let content_value = lines_value.join("\n") + "\n";
        if self.file_value.rewind().is_err() {
            eprintln!("RENDER_COPIES cannot rewrite {}", self.path_value);
            return;
        }
        let _ = self.file_value.set_len(0);
        let _ = self.file_value.write_all(content_value.as_bytes());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The SADR offset is indeed masked to 0x3ff0, as in `from_spr_dma`.
    #[test]
    fn source_spr_computed_per_setting() {
        let mut ctx = crate::Ctx::new();
        ctx.spr_sep = false;
        assert_eq!(source_address(&ctx, 0x2000), 0x0000_2000);
        assert_eq!(source_address(&ctx, 0x0001_2340), 0x0000_2340);
        ctx.spr_sep = true;
        assert_eq!(source_address(&ctx, 0x2000), 0x7000_2000);
    }
}
