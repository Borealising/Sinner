//! # FFX in readable Rust
//!
//! Each game function (original EE address) can be rewritten here in readable Rust:
//! descriptive variable names, named structures, comments.
//! The readable version REPLACES the recompiled version (`fns_*`) at the time of the
//! call: `ffx-dispatch::dispatch::call` consults [`replacement`] before its address table.
//!
//! ## Contract of a readable function (identical to the recompiled function)
//! - Signature `fn(c: &mut Ctx)`. Arguments in the MIPS registers: `a0..a3`
//!   (= 4..7), stack `sp` (29) for the following ones. Result in `v0` (2), `v1` (3).
//! - IDENTICAL memory effects (same bytes written, same addresses).
//! - IDENTICAL registers observable by the caller: v0, s0..s7 (16..23),
//!   gp (28), sp (29), fp (30), ra (31). The temporaries (at, v1, a0..a3, t0..t9,
//!   hi/lo) may differ (v1 is a result only for 64-bit returns).
//! - End: `c.jump = Some(c.u32(REG_RA))` (equivalent of `jr ra`).
//! - Call of another game function: `regs::call(c, address_value)` (like `jal`).
//!   The dead stack (32 KB below `sp`) is not compared by the bench.
//!
//! ## Verification
//! Each function of [`TABLE`] was run on random states, recompiled version against
//! readable version, by a bench that is not in this repository.
//!
//! `FFX_REWRITTEN=0` disables all the substitutions (A/B).
//!
//! ## In-game bisection, without recompiling
//! - `FFX_REWRITTEN_TABLES=<names>`: active tables. Names separated by `,` `;` or
//!   space, among [`NAMES_TABLES`] (`feuilles`, `loop_value`, `importantes`, `lot6`,
//!   `lot7`, `lot8`, `lot8_attente`), or `all_value` (= all except `lot8_attente`).
//!   `feuilles` and `loop_value` always stay active (valid base). Absent or
//!   empty: default path unchanged, only [`TABLE`] is active.
//! - `FFX_REWRITTEN_WITHOUT=<hex addresses>`: exclusions (e.g. `11fc58,118ee0`),
//!   applied after the selection of the tables.
//! - `FFX_REWRITTEN_IMP=<addresses|all_value>`: sub-filter of `importantes` (unchanged).

pub use ps2_rt::Ctx;

pub mod regs;
pub mod leaf_functions;
pub mod main_loop;
pub mod key_functions;
pub mod batch6;
pub mod batch7;
pub mod batch8;
pub mod batch14;
pub mod batch20;
pub mod batch21;
pub mod batch22;
pub mod batch23;
pub mod batch146;
pub mod eu_discs;
pub mod batch601;
pub mod animation;
pub mod matrices;
pub mod cloth;
pub mod engine_hooks;
pub mod mods;

/// A rewritten function: original address, readable name, implementation.
pub struct Rewritten {
    pub address_value: u32,
    pub name_value: &'static str,
    pub f: fn(&mut Ctx),
}

/// All the rewritten functions (add each new function here).
// 17/11: only this base is active BY DEFAULT. The other tables (importantes,
// lot6, lot7, lot8) are CANDIDATES: they activate without recompiling with
// `FFX_REWRITTEN_TABLES=importantes,lot6,lot7,lot8` (or `all_value`), and are excluded
// function by function with `FFX_REWRITTEN_WITHOUT=<hex addresses>`. See `NAMES_TABLES`.
pub static TABLE: &[&[Rewritten]] = &[leaf_functions::TABLE, main_loop::TABLE, matrices::TABLE, animation::TABLE, cloth::TABLE, batch14::TABLE, batch20::TABLE, batch21::TABLE, batch22::TABLE, batch23::TABLE, eu_discs::TABLE];

/// All the tables, including those not (yet) active in the game:
/// the verification bench tests them all.
pub static ALL: &[&[Rewritten]] = &[leaf_functions::TABLE, main_loop::TABLE, matrices::TABLE, animation::TABLE, cloth::TABLE, batch14::TABLE, batch20::TABLE, batch21::TABLE, batch22::TABLE, batch23::TABLE, batch23::IN_WAIT, key_functions::TABLE, batch6::TABLE, batch6::IN_WAIT, batch7::TABLE, batch8::TABLE, batch8::IN_WAIT, batch601::TABLE];

static ACTIVE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

/// Enables / disables the substitutions (verification bench, A/B).
pub fn activate(yes: bool) {
    ACTIVE.store(yes, std::sync::atomic::Ordering::Relaxed);
}

/// Quick filter: bit (address >> 2) & 4095 set if a readable version CAN exist at this
/// address (rejects in one instruction the vast majority of calls, without a hash table).
static FILTER: std::sync::OnceLock<[u64; 64]> = std::sync::OnceLock::new();

fn filter_value() -> &'static [u64; 64] {
    FILTER.get_or_init(|| {
        let mut f = [0u64; 64];
        // All the tables, including `importantes` (activatable by FFX_REWRITTEN_IMP):
        // one extra bit only costs a lookup in the hash table.
        for r in ALL.iter().flat_map(|t| t.iter())
            .chain(engine_hooks::TABLE.iter()).chain(engine_hooks::TABLE_2D.iter()).chain(engine_hooks::TABLE_2D_LIST.iter())
        {
            let b = ((r.address_value >> 2) & 4095) as usize;
            f[b >> 6] |= 1 << (b & 63);
        }
        f
    })
}

/// Candidate tables, activatable by `FFX_REWRITTEN_TABLES` (names separated by
/// `,` `;` or space):
///
/// | name           | contents                                             |
/// |----------------|------------------------------------------------------|
/// | `feuilles`     | `feuilles::TABLE` (active by default)                 |
/// | `loop_value`       | `loop_value::TABLE` (active by default)                   |
/// | `importantes`  | `importantes::TABLE`                                  |
/// | `lot6`         | `lot6::TABLE`                                         |
/// | `lot7`         | `lot7::TABLE`                                         |
/// | `lot8`         | `lot8::TABLE`                                         |
/// | `lot8_attente` | `lot8::IN_WAIT` (not verified: never in `all_value`)    |
///
/// `all_value` / `*` = all the tables except `lot8_attente`.
/// Absent or empty = default behaviour (only the tables of [`TABLE`]).
pub const NAMES_TABLES: &[&str] = &["leaves", "loop", "key", "batch6", "batch7", "batch8", "batch8_wait"];

fn table_per_name(name_value: &str) -> Option<&'static [Rewritten]> {
    Some(match name_value {
        "leaves" | "leaf" => leaf_functions::TABLE,
        "loop" => main_loop::TABLE,
        "key" | "imp" => key_functions::TABLE,
        "batch6" => batch6::TABLE,
        "batch7" => batch7::TABLE,
        "batch8" => batch8::TABLE,
        "batch8_wait" | "wait" => batch8::IN_WAIT,
        _ => return None,
    })
}

/// Tables requested by `FFX_REWRITTEN_TABLES`: `None` = variable absent or
/// empty (default path, unchanged).
fn selection_tables() -> Option<std::collections::HashSet<&'static str>> {
    let v = std::env::var("FFX_REWRITTEN_TABLES").ok()?;
    let v = v.trim().to_string();
    if v.is_empty() {
        return None;
    }
    let mut s = std::collections::HashSet::new();
    if v.eq_ignore_ascii_case("all") || v == "*" {
        for n in NAMES_TABLES.iter().filter(|n| **n != "batch8_wait") {
            s.insert(*n);
        }
        return Some(s);
    }
    for word_value in v.split(|ch: char| ch == ',' || ch == ';' || ch == ' ') {
        let word_value = word_value.trim();
        if word_value.is_empty() {
            continue;
        }
        match NAMES_TABLES.iter().find(|n| n.eq_ignore_ascii_case(word_value)) {
            Some(n) => {
                s.insert(*n);
            }
            None => eprintln!("FFX_REWRITTEN_TABLES: unknown table « {word_value} » (known: {})", NAMES_TABLES.join(",")),
        }
    }
    Some(s)
}

/// Addresses to exclude (variable `FFX_REWRITTEN_WITHOUT`, hex separated by `,` `;`
/// or space, optional `0x` prefix). E.g. `FFX_REWRITTEN_WITHOUT=11fc58,0x00118ee0`.
fn selection_without() -> std::collections::HashSet<u32> {
    match std::env::var("FFX_REWRITTEN_WITHOUT") {
        Ok(v) => v
            .split(|ch: char| ch == ',' || ch == ';' || ch == ' ')
            .filter(|s| !s.is_empty())
            .filter_map(|s| u32::from_str_radix(s.trim().trim_start_matches("0x"), 16).ok())
            .collect(),
        Err(_) => std::collections::HashSet::new(),
    }
}

/// Selection of the entries of `importantes::TABLE` (variable FFX_REWRITTEN_IMP):
/// - absent/empty: none (default behaviour of the game);
/// - `all_value`: all;
/// - otherwise: list of hex addresses separated by `,` or `;` (e.g. `0x0011b2b8,29b8`).
fn selection_key() -> Option<std::collections::HashSet<u32>> {
    let v = match std::env::var("FFX_REWRITTEN_IMP") {
        Ok(v) => v,
        Err(_) => return Some(std::collections::HashSet::new()),
    };
    let v = v.trim();
    if v.eq_ignore_ascii_case("all") || v == "*" {
        return None; // None = all
    }
    Some(
        v.split(|ch: char| ch == ',' || ch == ';' || ch == ' ')
            .filter(|s| !s.is_empty())
            .filter_map(|s| u32::from_str_radix(s.trim().trim_start_matches("0x"), 16).ok())
            .collect(),
    )
}

/// o_ee: multiplicative hash of the addresses (instead of SipHash) for
/// the index of the readable functions, consulted at each filtered call.
#[derive(Default, Clone, Copy)]
struct HashAdr(u64);
impl std::hash::Hasher for HashAdr {
    #[inline]
    fn finish(&self) -> u64 { self.0.wrapping_mul(0x517c_c1b7_2722_0a95).rotate_left(26) }
    #[inline]
    fn write_u32(&mut self, v: u32) { self.0 = (self.0 << 32) ^ v as u64; }
    fn write(&mut self, o: &[u8]) { for &b in o { self.0 = (self.0 << 8) ^ b as u64; } }
}
type IndexMap = std::collections::HashMap<u32, fn(&mut Ctx), std::hash::BuildHasherDefault<HashAdr>>;

fn index() -> &'static IndexMap {
    static I: std::sync::OnceLock<IndexMap> = std::sync::OnceLock::new();
    I.get_or_init(|| {
        if std::env::var("FFX_REWRITTEN").map(|v| v == "0").unwrap_or(false) {
            ACTIVE.store(false, std::sync::atomic::Ordering::Relaxed);
        }
        let mut m: IndexMap = IndexMap::default();
        let tables = selection_tables();
        match &tables {
            // Default path: only `TABLE` (unchanged).
            None => {
                for r in TABLE.iter().flat_map(|t| t.iter()) {
                    m.insert(r.address_value, r.f);
                }
            }
            // Tables named explicitly (in-game bisection, without recompiling).
            Some(sel) => {
                // `TABLE` (leaves+loop) always stays active: it is the base
                // already validated in the game. Then the named tables; an address
                // present in two tables keeps the last writer.
                for r in TABLE.iter().flat_map(|t| t.iter()) {
                    m.insert(r.address_value, r.f);
                }
                for name_value in NAMES_TABLES {
                    if !sel.contains(name_value) {
                        continue;
                    }
                    if let Some(t) = table_per_name(name_value) {
                        for r in t.iter() {
                            m.insert(r.address_value, r.f);
                        }
                    }
                }
            }
        }
        // Sub-filter FFX_REWRITTEN_IMP (unchanged for the default path; if
        // `importantes` comes from FFX_REWRITTEN_TABLES and FFX_REWRITTEN_IMP is
        // absent, the whole table is kept).
        let imp_requested_per_tables = tables.as_ref().is_some_and(|s| s.contains("key"));
        let imp_var_missing = std::env::var("FFX_REWRITTEN_IMP").is_err();
        if !(imp_requested_per_tables && imp_var_missing) {
            match selection_key() {
                // No selection: default behaviour, everything is active.
                None => {
                    for r in key_functions::TABLE {
                        m.insert(r.address_value, r.f);
                    }
                }
                // Explicit selection: the entries of `importantes` that are not cited are
                // removed, the others added (in-game bisection).
                Some(sel) => {
                    for r in key_functions::TABLE {
                        if sel.contains(&r.address_value) {
                            m.insert(r.address_value, r.f);
                        } else {
                            m.remove(&r.address_value);
                        }
                    }
                }
            }
        }
        // Native graphics engine: game drawing functions replaced or observed.
        for r in engine_hooks::TABLE.iter().chain(engine_hooks::TABLE_2D).chain(engine_hooks::TABLE_2D_LIST) { m.insert(r.address_value, r.f); }
        // Explicit exclusions (FFX_REWRITTEN_WITHOUT), applied last.
        let without = selection_without();
        let mut excluded = 0usize;
        for a in &without {
            if m.remove(a).is_some() {
                excluded += 1;
            } else {
                eprintln!("FFX_REWRITTEN_WITHOUT: 0x{a:08x} was not active");
            }
        }
        if tables.is_some() || !without.is_empty() {
            eprintln!(
                "FFX_REWRITTEN : tables={} {} substitutions actives, {} exclues",
                match &tables {
                    None => "default(leaves,loop)".to_string(),
                    Some(s) => {
                        let mut v: Vec<&str> = s.iter().copied().collect();
                        v.sort();
                        v.join(",")
                    }
                },
                m.len(),
                excluded
            );
        }
        m
    })
}

/// Answer of `replacement` valid for the whole run, which the dispatcher may therefore keep.
pub enum Replacement {
    /// No native version of this address.
    Never,
    /// Always the same native version, as long as `active_value()`.
    Fixed(fn(&mut Ctx)),
    /// Depends on the moment (native function that calls back the original): `replacement` at each call.
    Variable,
}

pub fn fixed_replacement(address_value: u32) -> Replacement {
    // Packet emitters of the game (0x10f9f0: models, 0x14e700: effects, 0x118008: fades, 0x1f0c88: text,
    // 0x19a2e0: 2D images, 0x15ddb8 and 0x15c9b0: movies): reply requested at each call.
    let variables = [0x0010_f9f0, 0x0014_e700, 0x0011_8008, 0x001f_0c88, 0x0019_a2e0, 0x0015_ddb8, 0x0015_c9b0];
    match index().get(&address_value) {
        None => Replacement::Never,
        Some(_) if variables.contains(&address_value) || engine_hooks::OBSERVED.contains(&address_value) || main_loop::EFFECT_DRAWS.contains(&address_value) => Replacement::Variable,
        Some(f) => Replacement::Fixed(*f),
    }
}

/// True if the native versions are in service (the verification bench switches them off to run the translated version).
#[inline(always)]
pub fn active_value() -> bool {
    ACTIVE.load(std::sync::atomic::Ordering::Relaxed)
}

/// Readable version of the function that starts at `address_value`, if it exists.
#[inline]
pub fn replacement(address_value: u32) -> Option<fn(&mut Ctx)> {
    // o_ee: bit filter (pure) tested first; the four ignore tests
    // are pure reads, the order changes no result. FFX_OEE=0: old order.
    if ps2_rt::oee_on() {
        let b = ((address_value >> 2) & 4095) as usize;
        if filter_value()[b >> 6] & (1 << (b & 63)) == 0 {
            return None;
        }
    }
    if engine_hooks::ignored(address_value) { return None; }
    let b = ((address_value >> 2) & 4095) as usize;
    if filter_value()[b >> 6] & (1 << (b & 63)) == 0 {
        return None;
    }
    let i = index();
    if !ACTIVE.load(std::sync::atomic::Ordering::Relaxed) {
        return None;
    }
    i.get(&address_value).copied()
}
