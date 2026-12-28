//! Discovery of the functions of the code modules the game loads at 0x01B00000 (battle effects, title card).
//!
//! Port of tools/overlays.py, copied there from the ffxdecomp project and under its licence:
//!
//! MIT License
//!
//! Copyright (c) 2026 Chris Hasiński and contributors
//!
//! Permission is hereby granted, free of charge, to any person obtaining a copy
//! of this software and associated documentation files (the "Software"), to deal
//! in the Software without restriction, including without limitation the rights
//! to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
//! copies of the Software, and to permit persons to whom the Software is
//! furnished to do so, subject to the following conditions:
//!
//! The above copyright notice and this permission notice shall be included in all
//! copies or substantial portions of the Software.
//!
//! THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
//! IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
//! FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
//! AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
//! LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
//! OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
//! SOFTWARE.

use std::collections::{BTreeSet, HashMap};

use crate::Error;

pub const BASE: u32 = 0x01B0_0000;
const B: i64 = BASE as i64;
const NOP: u32 = 0;

fn damaged() -> Error {
    Error::new("a code module of the disc cannot be unpacked (damaged image)")
}

/// Unpacks a compressed module.
pub fn decode(b: &[u8]) -> Result<Vec<u8>, Error> {
    let byte = |p: usize| b.get(p).copied().ok_or_else(damaged);
    // Like a Python slice: cut short at the end of the input.
    let slice = |p: usize, n: usize| &b[p.min(b.len())..(p + n).min(b.len())];
    let kind = byte(0)?;
    let expected = u32::from_le_bytes([byte(1)?, byte(2)?, byte(3)?, byte(4)?]) as usize;
    if kind == 0 {
        return Ok(slice(5, expected).to_vec());
    }
    if kind > 2 || expected > 64 << 20 {
        return Err(damaged());
    }
    let mut out = Vec::new();
    let mut p = 5;
    loop {
        let c = byte(p)? as usize;
        p += 1;
        if c == 0 {
            break;
        }
        if c < 126 {
            out.extend_from_slice(slice(p, c));
            p += c;
        } else if c == 126 {
            let (n, v) = (byte(p)? as usize + 4, byte(p + 1)?);
            p += 2;
            out.resize(out.len() + n, v);
        } else if c == 127 {
            let (n, v) = (u16::from_le_bytes([byte(p)?, byte(p + 1)?]) as usize, byte(p + 2)?);
            p += 3;
            out.resize(out.len() + n, v);
        } else {
            let n = (if kind == 1 { c >> 3 & 15 } else { c >> 4 & 7 }) + 3;
            let distance = ((c & if kind == 1 { 7 } else { 15 }) << 8) + byte(p)? as usize + 1;
            p += 1;
            for _ in 0..n {
                let v = if out.len() >= distance { out[out.len() - distance] } else { 0 };
                out.push(v);
            }
        }
        if out.len() > expected {
            return Err(damaged());
        }
    }
    if out.len() != expected {
        return Err(damaged());
    }
    Ok(out)
}

fn fields(x: u32) -> (u32, u32, u32, u32) {
    (x >> 26, x >> 21 & 31, x >> 16 & 31, x & 63)
}

fn imm(x: u32) -> i64 {
    (x & 0xFFFF) as u16 as i16 as i64
}

/// Rough "could be an instruction gcc emitted" test.
fn plausible(x: u32) -> bool {
    let (op, rs, rt, function) = fields(x);
    if x == 0xFFFF_FFFF || matches!(op, 0x13 | 0x1D | 0x3B) || (op == 15 && (rs != 0 || rt == 0)) {
        return false;
    }
    op != 0 || matches!(function, 0 | 2..=4 | 6..=13 | 15..=20 | 22..=39 | 42..=47 | 56 | 58..=60 | 62 | 63)
}

fn is_branch(x: u32) -> bool {
    let (op, rs, rt, _) = fields(x);
    matches!(op, 4..=7 | 20..=23) || (op == 1 && matches!(rt, 0..=3 | 16..=19)) || (matches!(op, 16..=18) && rs == 8)
}

fn branch_dest(x: u32, p: i64) -> Option<i64> {
    is_branch(x).then(|| p + 4 + imm(x) * 4)
}

/// The words of a module; positions are byte offsets from its start.
struct Words<'a>(&'a [u32]);

impl Words<'_> {
    fn at(&self, p: i64) -> u32 {
        self.0[(p / 4) as usize]
    }
}

fn trace(w: &Words, end: i64, seeds: &BTreeSet<i64>) -> (BTreeSet<i64>, BTreeSet<i64>) {
    let inside = |p: i64| 0x40 <= p && p < end && p % 4 == 0;
    let mut seen = BTreeSet::new();
    let mut calls = BTreeSet::new();
    let mut todo: Vec<i64> = seeds.iter().copied().filter(|&s| inside(s)).collect();
    while let Some(mut p) = todo.pop() {
        while inside(p) && !seen.contains(&p) {
            let x = w.at(p);
            let i = (p / 4) as usize;
            if !plausible(x) || (x == 0 && w.0[i..(i + 8).min(w.0.len())].iter().all(|&v| v == 0)) {
                break;
            }
            seen.insert(p);
            let (op, rs, rt, function) = fields(x);
            let direct = matches!(op, 2 | 3);
            let jr = op == 0 && matches!(function, 8 | 9);
            if !(direct || jr || is_branch(x)) {
                p += 4;
                continue;
            }
            if inside(p + 4) {
                seen.insert(p + 4);
            }
            if direct {
                let dest = (((x & 0x3FF_FFFF) << 2) as i64) - B;
                if inside(dest) {
                    todo.push(dest);
                    // A jump over a single conditional branch can rejoin the same basic block as that
                    // branch's fallthrough (9194:AC80). Trace the join, but only independent calls seed an entry.
                    let mut join = false;
                    if op == 2 && dest == p + 16 {
                        let branch = w.at(p + 8);
                        if matches!(branch >> 26, 4 | 5) && (branch >> 21 & 31) != (branch >> 16 & 31) {
                            join = branch_dest(branch, p + 8).is_some_and(|d| d > dest);
                        }
                    }
                    if !join {
                        calls.insert(dest);
                    }
                }
                if op == 2 {
                    break;
                }
            } else if jr {
                if function == 8 {
                    break;
                }
            } else {
                let dest = p + 4 + imm(x) * 4;
                if inside(dest) {
                    todo.push(dest);
                }
                if op == 4 && rs == rt {
                    break;
                }
            }
            p += 8;
        }
    }
    (seen, calls)
}

/// Addresses built by `lui r,hi` / `addiu r',r,lo` pairs inside [lo, hi).
fn lohi(w: &Words, lo: i64, hi: i64) -> BTreeSet<i64> {
    let mut out = BTreeSet::new();
    let mut last: HashMap<u32, i64> = HashMap::new();
    for p in (lo..hi).step_by(4) {
        let x = w.at(p);
        let (op, rs, rt, _) = fields(x);
        if op == 15 {
            last.insert(rt, ((x & 0xFFFF) as i64) << 16);
        } else if op == 9 {
            if let Some(&high) = last.get(&rs) {
                out.insert(high + imm(x) - B);
            }
        }
    }
    out
}

pub fn lohi_pointers(w: &[u32], lo: i64, hi: i64) -> BTreeSet<i64> {
    lohi(&Words(w), lo, hi)
}

/// Instructions reached in the module and the function starts among them.
pub fn discover(words: &[u32], end: i64) -> (BTreeSet<i64>, BTreeSet<i64>) {
    let w = &Words(words);
    let header: BTreeSet<i64> =
        words.iter().take(16).enumerate().filter(|&(i, _)| i != 7).map(|(_, &x)| x as i64 - B).collect();
    let mut prologues = BTreeSet::new();
    for p in (0x40..end - 32).step_by(4) {
        let x = w.at(p);
        let i = (p / 4) as usize;
        if x >> 16 == 0x27BD
            && x & 0xFFFF >= 0xF000
            && (x & 0xFFFF) % 8 == 0
            && words[(i + 1).min(words.len())..(i + 12).min(words.len())]
                .iter()
                .any(|&z| matches!(z >> 16, 0xFFBF | 0xAFBF | 0x7FBF))
        {
            prologues.insert(p);
        }
    }
    // gcc may schedule e.g. a lui before the sp adjust: a prologue seeds tracing, but is only trusted as a
    // function start when it follows padding or the delay slot of a jr ra / j.
    let trusted: BTreeSet<i64> = prologues
        .iter()
        .copied()
        .filter(|&p| w.at(p - 4) == NOP || w.at(p - 8) == 0x03E0_0008 || w.at(p - 8) >> 26 == 2)
        .collect();
    let inner = |x: u32| B <= x as i64 && (x as i64) < B + end;
    let pointed: BTreeSet<i64> = words
        .iter()
        .take((end / 4) as usize)
        .filter(|&&x| inner(x) && x % 4 == 0)
        .map(|&x| x as i64 - B)
        .collect();
    let mut seeds: BTreeSet<i64> = header.union(&prologues).copied().collect();
    let (mut seen, mut calls) = trace(w, end, &seeds);
    let mut data_words = BTreeSet::new();
    let mut code_pointers = BTreeSet::new();
    for _ in 0..4 {
        let (Some(&lo), Some(&last)) = (seen.first(), seen.last()) else { break };
        let hi = last + 4;
        let ok = |p: &i64| {
            let p = *p;
            lo <= p && p < hi && !seen.contains(&p) && p % 4 == 0 && w.at(p) != 0 && plausible(w.at(p))
        };
        let dw: Vec<i64> = pointed.iter().copied().filter(ok).collect();
        let cp: Vec<i64> = lohi(w, lo, hi).into_iter().filter(ok).collect();
        if dw.is_empty() && cp.is_empty() {
            break;
        }
        data_words.extend(dw.iter().copied());
        code_pointers.extend(cp.iter().copied());
        seeds.extend(dw);
        seeds.extend(cp);
        (seen, calls) = trace(w, end, &seeds);
    }

    // Data words also hold switch tables (case labels): only a word that points right after a function end
    // (jr ra / j + delay slot, optionally one alignment nop) or at a trusted prologue is taken as a function
    // start; the others only seed tracing.
    let start_like = |p: i64| {
        trusted.contains(&p)
            || [2, 3].into_iter().any(|k| {
                if k == 3 && w.at(p - 4) != NOP {
                    return false;
                }
                let y = w.at(p - 4 * k);
                y == 0x03E0_0008 || (y >> 26 == 2 && !inner((y & 0x3FF_FFFF) << 2))
            })
    };
    let mut entries: BTreeSet<i64> = header
        .iter()
        .chain(&code_pointers)
        .chain(&trusted)
        .chain(&calls)
        .copied()
        .filter(|p| seen.contains(p))
        .collect();
    entries.extend(data_words.iter().copied().filter(|&s| seen.contains(&s) && start_like(s)));
    (seen, entries)
}

/// Cuts [lo, hi) into functions (start, end).
pub fn split(words: &[u32], lo: i64, hi: i64, entries: &BTreeSet<i64>) -> Vec<(i64, i64)> {
    let w = &Words(words);
    let mut functions = Vec::new();
    let mut p = lo;
    while p < hi {
        while p < hi && w.at(p) == NOP && !entries.contains(&p) {
            p += 4;
        }
        if p >= hi {
            break;
        }
        let start = p;
        let mut reach = p;
        let next = entries.range(start + 1..).next().copied().filter(|&e| e < hi).unwrap_or(hi);
        let mut q = p;
        let mut stop = None;
        while q < next.min(hi) {
            let x = w.at(q);
            let (op, rs, _, function) = fields(x);
            if let Some(d) = branch_dest(x, q) {
                if start <= d && d < next {
                    reach = reach.max(d);
                }
                q += 8;
            } else if op == 2 {
                let t = (((x & 0x3FF_FFFF) << 2) as i64) - B;
                let tail = entries.contains(&t) && t != start || !(lo <= t && t < hi);
                if !tail && start <= t && t < next {
                    reach = reach.max(t);
                }
                if tail && q + 8 > reach {
                    stop = Some(q + 8);
                    break;
                }
                q += 8;
            } else if op == 3 || (op == 0 && function == 9) {
                q += 8;
            } else if op == 0 && function == 8 {
                if rs == 31 && q + 8 > reach {
                    stop = Some(q + 8);
                    break;
                }
                q += 8;
            } else {
                q += 4;
            }
        }
        let stop = stop.unwrap_or_else(|| {
            let mut stop = q.min(next).min(hi);
            while stop - 4 > start && w.at(stop - 4) == NOP {
                stop -= 4;
            }
            stop
        });
        let stop = stop.min(hi);
        functions.push((start, stop));
        p = stop;
    }
    functions
}
