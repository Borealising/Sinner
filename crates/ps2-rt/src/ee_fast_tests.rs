//! Tests of FFX_EE_FAST: fast path (new) against the original path (old).
//! - MMI: `Ctx::mmi` with `mmi_direct` true/false (words drawn at random).
//! - Scratchpad: 1/2/4/8-byte reads/writes with `ee_fast` true/false.
//! - Micro-bench `#[ignore]`: old/new timings.

use crate::Ctx;

/// Deterministic xorshift64 generator.
struct Random(u64);
impl Random {
    fn next_value(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn u128(&mut self) -> u128 {
        ((self.next_value() as u128) << 64) | self.next_value() as u128
    }
}

fn context(ee_fast: bool, seed_value: u64) -> Ctx {
    let mut c = Ctx::new();
    c.ee_fast = ee_fast;
    c.mmi_direct = ee_fast;
    let mut a = Random(seed_value);
    for r in 1..32 {
        c.gpr[r] = a.u128();
    }
    c.hi = a.u128();
    c.lo = a.u128();
    c.hi1 = a.u128();
    c.lo1 = a.u128();
    c
}

#[test]
fn mmi_direct_old_equal() {
    let mut a = Random(0x1234_5678_9abc_def1);
    let mut covered = 0;
    // All the MMI pairs (funct, sa), with registers drawn at random.
    for funct in 0..64u32 {
        for sa in 0..32u32 {
            for _ in 0..8 {
                let (rs, rt, rd) = (a.next_value() as u32 & 31, a.next_value() as u32 & 31, a.next_value() as u32 & 31);
                let word = (0x1cu32 << 26) | (rs << 21) | (rt << 16) | (rd << 11) | (sa << 6) | funct;
                let seed_value = a.next_value();
                let mut old_data = context(false, seed_value);
                let mut new_value = context(true, seed_value);
                old_data.mmi(word);
                new_value.mmi(word);
                assert_eq!(old_data.gpr, new_value.gpr, "gpr word=0x{word:08x}");
                assert_eq!((old_data.hi, old_data.lo, old_data.hi1, old_data.lo1), (new_value.hi, new_value.lo, new_value.hi1, new_value.lo1), "hi/lo word=0x{word:08x}");
            }
            let mut t = context(true, 1);
            if crate::mmi::exec_direct(&mut t, (0x1cu32 << 26) | (sa << 6) | funct) {
                covered += 1;
            }
        }
    }
    assert!(covered >= 18, "covered={covered}");
    // Word outside the MMI opcode: never taken by the direct path.
    let mut t = context(true, 1);
    assert!(!crate::mmi::exec_direct(&mut t, 0x0000_0000));
}

#[test]
fn scratchpad_fast_old_equal() {
    for spr_sep in [false, true] {
        let mut a = Random(0xdead_beef_0bad_f00d);
        let mut old_data = Ctx::new();
        let mut new_value = Ctx::new();
        for c in [&mut old_data, &mut new_value] {
            c.spr_sep = spr_sep;
        }
        old_data.ee_fast = false;
        new_value.ee_fast = true;
        let mut random_ram = Random(7);
        for k in 0..old_data.ram.len() {
            let v = random_ram.next_value() as u8;
            old_data.ram[k] = v;
            new_value.ram[k] = v;
        }
        for _ in 0..200_000 {
            let r = a.next_value();
            // Addresses: scratchpad (edges included), low/high RAM, I/O excluded
            // (the MMIO behaviour is not modified).
            let adr = match (r >> 8) % 4 {
                0 => 0x7000_0000 | (a.next_value() as u32 & 0x3fff),
                1 => 0x7000_3ff0 + (a.next_value() as u32 & 0xf),
                2 => a.next_value() as u32 & 0x01ff_ffff,
                _ => 0x7000_0000 + (a.next_value() as u32 & 0x3fff),
            };
            let v = a.next_value();
            match r % 8 {
                0 => assert_eq!(old_data.rb(adr), new_value.rb(adr)),
                1 => assert_eq!(old_data.rh(adr), new_value.rh(adr)),
                2 => assert_eq!(old_data.rw(adr), new_value.rw(adr)),
                3 => assert_eq!(old_data.rd(adr), new_value.rd(adr)),
                4 => { old_data.wb(adr, v as u8); new_value.wb(adr, v as u8); }
                5 => { old_data.wh(adr, v as u16); new_value.wh(adr, v as u16); }
                6 => { old_data.ww(adr, v as u32); new_value.ww(adr, v as u32); }
                _ => { old_data.wd(adr, v); new_value.wd(adr, v); }
            }
        }
        assert!(old_data.ram == new_value.ram, "RAM differs (spr_sep={spr_sep})");
    }
}

/// Micro-benchmark: `cargo test -p ps2-rt --lib ee_fast_tests::banc -- --ignored --nocapture`.
#[test]
#[ignore]
fn bench_scratchpad_and_mmi() {
    use std::time::Instant;
    for ee_fast in [false, true] {
        let mut c = context(ee_fast, 3);
        let t = Instant::now();
        let mut sum_value = 0u64;
        for turn in 0..20_000_000u32 {
            let adr = 0x7000_0000 + ((turn.wrapping_mul(2654435761) >> 18) & 0x3ff8);
            c.ww(adr, turn);
            sum_value = sum_value.wrapping_add(c.rw(adr) as u64 + c.rd(adr ^ 8) );
        }
        println!("scratchpad ee_fast={ee_fast}: {:?} (sum {sum_value})", t.elapsed());
        let t = Instant::now();
        for turn in 0..50_000_000u32 {
            c.mmi(0x7000_0000 | (3 << 21) | (4 << 16) | (5 << 11) | (0x16 << 6) | 0x08 ^ (turn & 0)); // PEXTLH
            c.mmi(0x7000_1ca9 | ((turn & 1) << 11)); // POR
        }
        println!("mmi ee_fast={ee_fast} : {:?} (gpr5 {:x})", t.elapsed(), c.gpr[5]);
    }
}

// ------------------------------------------------------------------ FFX_EE5

/// FFX_EE5: `tick`/`tick_front` during a pending CD read (`cd_read_done`) return
/// the same budgets, VBlank safety nets and the same delivery of the end of read at 0x163710
/// as the original slow path. Both contexts receive the same random sequence of PCs.
#[test]
fn ee5_tick_cd_in_wait_equal_slow_path() {
    let mut random = Random(0xdead_beef_1234_5678);
    for turn in 0..300 {
        let guard_value = if turn % 3 == 0 { 0 } else { 5 + random.next_value() % 40 };
        let budget = 20 + random.next_value() % 300;
        let mut old_data = Ctx::new();
        let mut new_value = Ctx::new();
        for c in [&mut old_data, &mut new_value] {
            c.cd_read_done = true;
            c.steps_left = budget;
            c.vbl_guard = guard_value;
            c.vbl_guard_blocks = 0;
        }
        // Original path: everything goes through tick_slow (tick_fast false).
        old_data.tick_fast = false;
        new_value.maj_tick_fast();
        assert!(new_value.tick_fast, "FFX_EE5 must keep the fast path during a CD read");
        let pcs = [0x0016_3710u32, 0x0013_2a60, 0x0010_0000, 0x0020_1230, 0x0016_3710, 0x0030_0000];
        for _ in 0..200 {
            let pc = pcs[(random.next_value() % pcs.len() as u64) as usize];
            let n = 1 + (random.next_value() % 4) as u32;
            let (ra, rn) = if random.next_value() & 1 == 0 {
                (old_data.tick(pc), new_value.tick(pc))
            } else {
                (old_data.tick_front(pc, n), new_value.tick_front(pc, n))
            };
            assert_eq!(ra, rn, "tick return pc=0x{pc:08x}");
            assert_eq!(old_data.steps_left, new_value.steps_left, "steps_left");
            assert_eq!(old_data.vbl_guard_blocks, new_value.vbl_guard_blocks, "guard blocks");
            assert_eq!(old_data.vblank_frames, new_value.vblank_frames, "vblank");
            assert_eq!(old_data.cd_read_done, new_value.cd_read_done, "cd_read_done");
            assert_eq!(old_data.pc, new_value.pc, "pc");
            // The old path always updates tick_fast via maj; we keep it forced to false
            // to stay the reference.
            old_data.tick_fast = false;
            if !ra {
                break;
            }
            if random.next_value() % 50 == 0 {
                for c in [&mut old_data, &mut new_value] {
                    c.cd_read_done = true;
                }
                new_value.maj_tick_fast();
            }
        }
    }
}

/// FFX_EE5: the conversion bytes -> words by memory copy equals the word-by-word conversion,
/// with content already present in the batch.
#[test]
fn ee5_bytes_in_words_equal_conversion() {
    let mut random = Random(7);
    for _ in 0..500 {
        let n_qw = (random.next_value() % 40) as usize;
        let bytes_value: Vec<u8> = (0..16 * n_qw).map(|_| random.next_value() as u8).collect();
        let prefix_value: Vec<u32> = (0..(random.next_value() % 9)).map(|_| random.next_value() as u32).collect();
        let mut expected = prefix_value.clone();
        expected.extend(bytes_value.chunks_exact(4).map(|m| u32::from_le_bytes([m[0], m[1], m[2], m[3]])));
        let mut obtained = prefix_value;
        Ctx::add_bytes_in_words(&mut obtained, &bytes_value);
        assert_eq!(expected, obtained);
    }
}

/// Micro-benchmark: `cargo test -p ps2-rt --lib ee5_banc -- --ignored --nocapture`
#[test]
#[ignore]
fn ee5_bench_bytes_in_words() {
    let bytes_value: Vec<u8> = (0..16 * 256).map(|i| i as u8).collect();
    for copy in [false, true, false, true] {
        let mut batch_value: Vec<u32> = Vec::with_capacity(4096);
        let t = std::time::Instant::now();
        let mut s = 0u32;
        for _ in 0..200_000 {
            batch_value.clear();
            if copy {
                Ctx::add_bytes_in_words(&mut batch_value, &bytes_value);
            } else {
                batch_value.extend(bytes_value.chunks_exact(4).map(|m| u32::from_le_bytes([m[0], m[1], m[2], m[3]])));
            }
            s = s.wrapping_add(batch_value[17]);
        }
        eprintln!("EE5 bench bytes->words copy={copy}: {:?} ({s})", t.elapsed());
    }
}

// ------------------------------------------------------------------ FFX_EE6

/// Blocks with special handling in `tick_body` + a few ordinary blocks.
const PCS_EE6: [u32; 10] = [
    0x0013_2a60, 0x002d_f8f0, 0x002d_ded8, 0x0016_3710,
    0x0010_0000, 0x0020_1230, 0x0030_0000, 0x0010_0004, 0x0040_0010, 0x0016_3714,
];

/// Prepares a context for the comparison: deterministic HLE memory
/// (the "snapshot recovery" part of sceMcSync, which reads shared global
/// statics, stays inactive: 0x78c024 = 0).
fn ctx_ee6(budget: u64, guard_value: u64, entry_sp: bool) -> Ctx {
    let mut c = Ctx::new();
    c.steps_left = budget;
    c.vbl_guard = guard_value;
    c.vbl_guard_blocks = 0;
    c.ww(0x0078_c024, 0);
    c.slice_entry_sp = if entry_sp { Some(0x01f8_0000) } else { None };
    c.slice_grace_cap = 7;
    c.maj_tick_fast();
    c
}

/// Observable state after a block: everything `tick_body` can modify.
fn ee6_state(c: &Ctx) -> (u32, u64, u64, u64, bool, bool, u64, u64, u32, u32, u32) {
    (
        c.pc, c.steps_left, c.vbl_guard_blocks, c.vblank_frames, c.cd_read_done,
        c.slice_expired, c.slice_extra, c.slice_grace_cap,
        c.rw(0x0056_6388), c.rw(0x0058_cf00), c.u32(2),
    )
}

/// Simulates `blocks` blocks with random events (end of CD read, budget,
/// VBlank safety net, memory card command, thread grace) and compares, block by
/// block, `tick_slow` FFX_EE6 (reduced variant) with the original `tick_body`:
/// returned value, time of each VBlank / CD delivery and the whole state.
fn compare_ee6(blocks: u64, seed_value: u64) -> u64 {
    let mut random = Random(seed_value);
    let (mut done_value, mut slow) = (0u64, 0u64);
    while done_value < blocks {
        let guard_value = match random.next_value() % 3 { 0 => 0, 1 => 3 + random.next_value() % 50, _ => 500 + random.next_value() % 4000 };
        let budget = 1 + random.next_value() % 3000;
        let sp = random.next_value() % 4 == 0;
        let mut old_data = ctx_ee6(budget, guard_value, sp);
        let mut new_value = ctx_ee6(budget, guard_value, sp);
        assert!(new_value.tick_fast || guard_value > 0, "non-fast test context");
        for _ in 0..400 {
            let pc = if random.next_value() % 5 == 0 { PCS_EE6[(random.next_value() % 10) as usize] } else { 0x0010_0000 + 4 * (random.next_value() % 5000) as u32 };
            // Random events identical on both contexts.
            let ev = random.next_value() % 40;
            for c in [&mut old_data, &mut new_value] {
                match ev {
                    0 => { c.cd_read_done = true; c.maj_tick_fast(); }
                    1 => { c.ww(0x0056_6388, 0x10); }
                    2 => { c.ww(0x0056_6388, 0); }
                    3 => { c.ww(c.u32(19), 9); }
                    4 => { c.steps_left = c.steps_left.min(2); }
                    5 => { c.slice_expired = false; }
                    _ => {}
                }
            }
            if ev == 3 { // s3 identical on both sides
                for c in [&mut old_data, &mut new_value] { c.gpr[19] = 0x0020_0000; c.ww(0x0020_0000, 9); }
            }
            let ra = old_data.tick_body(pc);
            let rn = new_value.tick_slow(pc);
            slow += 1;
            done_value += 1;
            assert_eq!(ra, rn, "return pc=0x{pc:08x}");
            assert_eq!(ee6_state(&old_data), ee6_state(&new_value), "state pc=0x{pc:08x} block {done_value}");
            assert_eq!(old_data.rw(0x0020_0000), new_value.rw(0x0020_0000), "mcboot state");
            if !ra {
                break;
            }
        }
    }
    slow
}

/// FFX_EE6: one hundred thousand random blocks, same returns, same instants of
/// VBlank and CD delivery, same state, old against new.
#[test]
fn ee6_tick_body_fast_equal_tick_body() {
    assert!(super::ee6_active(), "launch without FFX_EE6=0");
    let n = compare_ee6(100_000, 0x1234_5678_9abc_def0);
    assert!(n >= 100_000);
}

/// FFX_EE6: the counted reasons match the state that sent the block in
/// `tick_slow`, and the sum of the counters equals the number of calls.
#[test]
fn ee6_reasons_counted() {
    use crate::SlowReason::*;
    let mut c = ctx_ee6(10, 0, false);
    assert_eq!(c.slow_reason(0x002d_f8f0), PcMcSync);
    assert_eq!(c.slow_reason(0x002d_ded8), PcPadPortOpen);
    assert_eq!(c.slow_reason(0x0010_0000), BoundaryQuantum);
    c.cd_read_done = true;
    assert_eq!(c.slow_reason(0x0016_3710), PcReadCd);
    assert_eq!(c.slow_reason(0x0013_2a60), PcReadCd);
    assert_eq!(c.slow_reason(0x0016_3714), BoundaryQuantum);
    c.steps_left = 0;
    assert_eq!(c.slow_reason(0x0010_0000), BudgetNull);
    c.steps_left = 5;
    c.vbl_guard = 4;
    c.vbl_guard_blocks = 3;
    assert_eq!(c.slow_reason(0x0010_0000), ThinLineVblank);
    c.tick_fast = false;
    c.trace = true;
    assert_eq!(c.slow_reason(0x0010_0000), Trace);
    c.trace = false;
    c.hist_on = true;
    assert_eq!(c.slow_reason(0x0010_0000), Histogram);
    c.hist_on = false;
    c.vblank_period = 9;
    assert_eq!(c.slow_reason(0x0010_0000), VblankSimulate);
    c.vblank_period = 0;
    c.vif_stream = true;
    assert_eq!(c.slow_reason(0x0010_0000), Vif1Spread);
    c.opt_tick = false;
    assert_eq!(c.slow_reason(0x0010_0000), OptTickOff);
    // The names and the enum have the same size.
    assert_eq!(super::NAMES_REASONS.len(), super::REASONS_COUNT);
    assert_eq!(ProbesPc as usize, super::REASONS_COUNT - 1);
    tick_reasons_reset_ok();
}

fn tick_reasons_reset_ok() {
    super::tick_reasons_reset();
    assert_eq!(super::tick_reasons_values().iter().sum::<u64>(), 0);
}

/// FFX_EE6 micro-benchmark (run with `CARGO_PROFILE_DEV_OPT_LEVEL=3 ... --ignored
/// --nocapture`): simulated run of 20 M blocks taking the slow path,
/// original `tick_body` against `tick_slow` (reduced variant).
#[test]
#[ignore]
fn ee6_bench_tick_body() {
    use std::time::Instant;
    const N: u64 = 20_000_000;
    let next_here: Vec<u32> = {
        let mut a = Random(77);
        (0..4096).map(|_| if a.next_value() % 50 == 0 { PCS_EE6[(a.next_value() % 10) as usize] } else { 0x0010_0000 + 4 * (a.next_value() % 5000) as u32 }).collect()
    };
    for turn in 0..3 {
        let mut a = ctx_ee6(u64::MAX, 450_000, false);
        let t0 = Instant::now();
        let mut s = 0u64;
        for i in 0..N {
            s += a.tick_body(next_here[(i & 4095) as usize]) as u64;
        }
        let d_old = t0.elapsed();
        let mut b = ctx_ee6(u64::MAX, 450_000, false);
        let t1 = Instant::now();
        for i in 0..N {
            s += b.tick_slow(next_here[(i & 4095) as usize]) as u64;
        }
        let d_new = t1.elapsed();
        eprintln!("BENCH-EE6 round {turn}: tick_body {:?}  tick_slow+fast {:?}  (s={s})", d_old, d_new);
    }
}

// ------------------------------------------------------------------ FFX_EE7

/// Reference: original `tick_front` (before FFX_EE7), two inline `tick_slow`
/// loops. Used as the model for the equality tests.
fn tick_front_origin(c: &mut Ctx, pc: u32, n: u32) -> bool {
    c.pc = pc;
    if !c.tick_fast || pc == 0x002d_f8f0 || pc == 0x002d_ded8 || c.cd_read_done && (pc == 0x0016_3710 || pc == 0x0013_2a60) {
        let mut ok = true;
        for _ in 0..n {
            if !c.tick_slow(pc) { ok = false; break; }
        }
        return ok;
    }
    if c.steps_left < n as u64 || (c.vbl_guard > 0 && c.vbl_guard_blocks + n as u64 >= c.vbl_guard) {
        let mut ok = true;
        for _ in 0..n {
            if !c.tick_slow(pc) { ok = false; break; }
        }
        return ok;
    }
    if c.vbl_guard > 0 {
        c.vbl_guard_blocks += n as u64;
    }
    c.steps_left -= n as u64;
    true
}

/// FFX_EE7: `tick_front` (offline slow path) against the original, one hundred
/// thousand random blocks (n from 1 to 9, CD / budget / safety-net events):
/// same return value, same pc, same budget, same VBlank and CD delivery times.
#[test]
fn ee7_tick_front_equal_origin() {
    let mut random = Random(0xee7_0001);
    let mut done_value = 0u64;
    // FFX_EE7_BLOCKS (tests only): reduces the number of blocks (mutant).
    let total: u64 = std::env::var("FFX_EE7_BLOCKS").ok().and_then(|v| v.parse().ok()).unwrap_or(100_000);
    while done_value < total {
        let guard_value = match random.next_value() % 3 { 0 => 0, 1 => 3 + random.next_value() % 50, _ => 500 + random.next_value() % 4000 };
        let budget = 1 + random.next_value() % 3000;
        let sp = random.next_value() % 4 == 0;
        let mut old_data = ctx_ee6(budget, guard_value, sp);
        let mut new_value = ctx_ee6(budget, guard_value, sp);
        for _ in 0..400 {
            let pc = if random.next_value() % 5 == 0 { PCS_EE6[(random.next_value() % 10) as usize] } else { 0x0010_0000 + 4 * (random.next_value() % 5000) as u32 };
            let n = 1 + (random.next_value() % 9) as u32;
            match random.next_value() % 40 {
                0 => for c in [&mut old_data, &mut new_value] { c.cd_read_done = true; c.maj_tick_fast(); },
                1 => for c in [&mut old_data, &mut new_value] { c.ww(0x0056_6388, 0x10); },
                2 => for c in [&mut old_data, &mut new_value] { c.ww(0x0056_6388, 0); },
                3 => for c in [&mut old_data, &mut new_value] { c.steps_left = c.steps_left.min(5); },
                4 => for c in [&mut old_data, &mut new_value] { c.slice_expired = false; },
                _ => {}
            }
            let ra = tick_front_origin(&mut old_data, pc, n);
            let rn = new_value.tick_front(pc, n);
            done_value += 1;
            assert_eq!(ra, rn, "return pc=0x{pc:08x} n={n}");
            assert_eq!(ee6_state(&old_data), ee6_state(&new_value), "state pc=0x{pc:08x} n={n} block {done_value}");
            if !ra { break; }
        }
    }
}

/// FFX_EE7: with FFX_TICK_REASONS=1, each entry into a tick body is
/// preceded by a reason count (sum of reasons == body entries).
/// Without the variable, the test checks nothing (OnceLock read once per process).
#[test]
fn ee7_inputs_body_equal_sum_reasons() {
    if !super::tick_active_reasons() { return; }
    super::tick_reasons_reset();
    let before_value = super::tick_inputs_body();
    let mut random = Random(5);
    let mut c = ctx_ee6(u64::MAX, 20, false);
    for _ in 0..50_000 {
        let pc = if random.next_value() % 7 == 0 { PCS_EE6[(random.next_value() % 10) as usize] } else { 0x0010_0000 + 4 * (random.next_value() % 500) as u32 };
        let n = 1 + (random.next_value() % 4) as u32;
        c.tick_front(pc, n);
    }
    let sum_value: u64 = super::tick_reasons_values().iter().sum();
    assert!(sum_value > 0);
    assert_eq!(sum_value, super::tick_inputs_body() - before_value);
}

/// FFX_EE7 micro-benchmark (opt3, `--ignored --nocapture`): 40 M calls of `tick_front`
/// (n=3, 1 % special PCs), old (inline loops) against new.
#[test]
#[ignore]
fn ee7_bench_tick_front() {
    use std::time::Instant;
    const N: u64 = 40_000_000;
    let next_here: Vec<u32> = {
        let mut a = Random(78);
        (0..4096).map(|_| if a.next_value() % 100 == 0 { PCS_EE6[(a.next_value() % 4) as usize] } else { 0x0010_0000 + 4 * (a.next_value() % 5000) as u32 }).collect()
    };
    for turn in 0..3 {
        let mut a = ctx_ee6(u64::MAX, 450_000, false);
        let t0 = Instant::now();
        let mut s = 0u64;
        for i in 0..N { s += tick_front_origin(&mut a, next_here[(i & 4095) as usize], 3) as u64; }
        let d_old = t0.elapsed();
        let mut b = ctx_ee6(u64::MAX, 450_000, false);
        let t1 = Instant::now();
        for i in 0..N { s += b.tick_front(next_here[(i & 4095) as usize], 3) as u64; }
        let d_new = t1.elapsed();
        eprintln!("BENCH-EE7 round {turn}: origin {:?}  ee7 {:?}  (s={s})", d_old, d_new);
    }
}
