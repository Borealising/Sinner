//! Scripted injection of pad buttons (port 0, slot 0) at each VBlank.
//!
//! - `FFX_PAD_SCRIPT=<file>`: lines `<vbl> <buttons> <duration_in_vbl>`.
//!   `#` = comment. `<buttons>` = names joined by `+` (SELECT, START, UP,
//!   DOWN, LEFT, RIGHT, L1, L2, R1, R2, L3, R3, TRIANGLE, CIRCLE, CROSS, SQUARE)
//!   or hex mask `0x....` (same bit numbering as libpad, 1 = pressed).
//!   An entry is active for `vbl <= vblank_frames < vbl + duration`.
//! - **Analog sticks** (pad_stick extension): in the `<buttons>` column,
//!   extra tokens that can be combined with the buttons via `+`:
//!   `LSTICK=<lx>,<ly>` (LEFT stick) and `RSTICK=<rx>,<ry>` (RIGHT stick).
//!   Integer values `0..255`, `128` = neutral; `0x80`. E.g.:
//!   `<vbl> LSTICK=128,0 <duration>`, `<vbl> CROSS+LSTICK=128,0 <duration>`,
//!   `<vbl> LSTICK=0,128+CROSS <duration>`. An axis is only forced while
//!   the entry is active; outside the entries, the real stick passes unchanged.
//!   The scripted stick has PRIORITY over the real pad and is merged with
//!   it (same principle as `pad_script_mask` for the buttons), and written
//!   into the libpad padArea: `area+4 = RX`, `+5 = RY`, `+6 = LX`, `+7 = LY`
//!   (`0x80` = centre; DualShock 2, libpad format), in both 128-byte
//!   blocks. Nothing is disabled if an entry only forces one stick.
//! - `FFX_PAD_FRAMECOUNT=1`: at each VBlank, writes the frame counter into
//!   both blocks of the padArea: `+88` (current frame) = vbl, `+0` (previous
//!   frame) = vbl - 1.
//!
//! libpad format: u16 LE words at `area+2` (and `+3`) of each 128-byte block
//! (`area + k*128`, k = 0..1), ACTIVE AT 0: we write `!mask`.
//!
//! Statics only: nothing goes into the structures saved by snapshot. Without
//! the two variables, `pad_script_vblank` does nothing.

use crate::Ctx;
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
use std::sync::OnceLock;

/// Port 0 slot 0 entry of the PadState table; its word +0 = address of the padArea.
const PAD_TABLE_P0S0: u32 = 0x0078_bc90;

/// Neutral value of a stick axis (DualShock 2 / libpad).
pub const STICK_NEUTRAL: u8 = 0x80;

/// One script entry: (vbl_start, pressed_mask, duration_in_vbl,
/// left_stick, right_stick). `stick_*` = `Some((x, y))` forces the stick.
#[derive(Clone, Copy, Debug, Default)]
pub struct PadEntry {
    /// First active VBlank (inclusive).
    pub vbl: u64,
    /// Pressed button mask (1 = pressed), libpad.
    pub mask_value: u16,
    /// Number of active VBlanks (`vbl <= t < vbl + duration`).
    pub duration: u64,
    /// Left stick forced `(lx, ly)`, 0..255, `STICK_NEUTRAL` = centre.
    pub lstick: Option<(u8, u8)>,
    /// Right stick forced `(rx, ry)`, 0..255, `STICK_NEUTRAL` = centre.
    pub rstick: Option<(u8, u8)>,
}

/// Sticks forced by the script at a VBlank: per axis, `None` = no forcing
/// (the real pad passes), `Some(v)` = imposed value. `(rx, ry, lx, ly)`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ScriptedSticks {
    /// Right stick X (`area+4`).
    pub rx: Option<u8>,
    /// Right stick Y (`area+5`).
    pub ry: Option<u8>,
    /// Left stick X (`area+6`).
    pub lx: Option<u8>,
    /// Left stick Y (`area+7`).
    pub ly: Option<u8>,
}

impl ScriptedSticks {
    /// True if no axis is forced.
    pub fn is_empty(&self) -> bool {
        self.rx.is_none() && self.ry.is_none() && self.lx.is_none() && self.ly.is_none()
    }

    /// Merges with the real pad `real` (`[rx, ry, lx, ly]`, `None` =
    /// no analog pad -> `0x80` everywhere). The script takes priority;
    /// unforced axes pass unchanged. Returns `None` if there is nothing to force
    /// AND no real pad (historic behaviour: digital).
    pub fn apply(&self, real: Option<[u8; 4]>) -> Option<[u8; 4]> {
        if self.is_empty() {
            return real;
        }
        let mut base = real.unwrap_or([STICK_NEUTRAL; 4]);
        if let Some(v) = self.rx { base[0] = v; }
        if let Some(v) = self.ry { base[1] = v; }
        if let Some(v) = self.lx { base[2] = v; }
        if let Some(v) = self.ly { base[3] = v; }
        Some(base)
    }
}

/// Script loaded once.
static SCRIPT: OnceLock<Option<Vec<PadEntry>>> = OnceLock::new();
/// FFX_PAD_FRAMECOUNT=1.
static FRAMECOUNT: OnceLock<bool> = OnceLock::new();
/// Last traced mask; u32::MAX = not traced yet.
static LAST_MASK: AtomicU32 = AtomicU32::new(u32::MAX);
/// Last forced sticks traced (`-1` = not traced yet); for `FFX_PAD_TRACE`.
static LAST_STICKS: std::sync::Mutex<[i32; 4]> = std::sync::Mutex::new([-1; 4]);
/// `FFX_PAD_TRACE=1`: traces each change of mask/stick on stderr.
static PAD_TRACE: OnceLock<bool> = OnceLock::new();

fn pad_trace() -> bool {
    *PAD_TRACE.get_or_init(|| std::env::var("FFX_PAD_TRACE").map(|v| v != "0").unwrap_or(false))
}

/// libpad bit of a button name.
fn button_bit(name_value: &str) -> Option<u16> {
    let bit = match name_value.to_ascii_uppercase().as_str() {
        "SELECT" => 0,
        "L3" => 1,
        "R3" => 2,
        "START" => 3,
        "UP" => 4,
        "RIGHT" => 5,
        "DOWN" => 6,
        "LEFT" => 7,
        "L2" => 8,
        "R2" => 9,
        "L1" => 10,
        "R1" => 11,
        "TRIANGLE" => 12,
        "CIRCLE" => 13,
        "CROSS" => 14,
        "SQUARE" => 15,
        _ => return None,
    };
    Some(1 << bit)
}

/// Parses an axis value `0..255`. `0x80` also accepts the hex form.
fn parse_axis(s: &str) -> Option<u8> {
    let s = s.trim();
    if let Some(hex) = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")) {
        return u8::from_str_radix(hex, 16).ok();
    }
    s.parse::<u8>().ok()
}

/// Parses a stick token `LSTICK=x,y` / `RSTICK=x,y` (case-insensitive).
/// Returns `Ok(Some((x, y)))` if the token is recognised, `Ok(None)` if not a stick,
/// `Err(())` if the stick token is malformed.
fn parse_stick_token(name_value: &str) -> Result<Option<(u8, u8)>, ()> {
    let (key_value, val) = match name_value.split_once('=') {
        Some(kv) => kv,
        None => return Ok(None),
    };
    let est_stick = matches!(key_value.trim().to_ascii_uppercase().as_str(), "LSTICK" | "RSTICK");
    if !est_stick {
        // Unknown `X=...`: not a stick; leave it to `button_bit` to reject.
        return Ok(None);
    }
    let (xs, ys) = val.split_once(',').ok_or(())?;
    let x = parse_axis(xs).ok_or(())?;
    let y = parse_axis(ys).ok_or(())?;
    Ok(Some((x, y)))
}

/// Mask + sticks of a `<buttons>` column: names joined by `+`, or hex mask
/// `0x....`, plus `LSTICK=x,y` / `RSTICK=x,y` tokens.
fn parse_buttons(field: &str) -> Option<(u16, Option<(u8, u8)>, Option<(u8, u8)>)> {
    // Pure hex mask `0x....` (without `+`): historic compatibility.
    if !field.contains('+') {
        if let Some(hex) = field.strip_prefix("0x").or_else(|| field.strip_prefix("0X")) {
            return u16::from_str_radix(hex, 16).ok().map(|m| (m, None, None));
        }
    }
    let mut mask_value = 0u16;
    let mut lstick = None;
    let mut rstick = None;
    for name_value in field.split('+') {
        let name_value = name_value.trim();
        if name_value.is_empty() {
            continue;
        }
        match parse_stick_token(name_value) {
            Err(()) => return None,
            Ok(Some(st)) => {
                let key_value = name_value.split_once('=').map(|(k, _)| k.trim().to_ascii_uppercase());
                match key_value.as_deref() {
                    Some("LSTICK") => lstick = Some(st),
                    Some("RSTICK") => rstick = Some(st),
                    _ => {}
                }
            }
            Ok(None) => {
                // Hex mask attached by `+`, e.g. `CROSS+0x0001`.
                if let Some(hex) = name_value.strip_prefix("0x").or_else(|| name_value.strip_prefix("0X")) {
                    mask_value |= u16::from_str_radix(hex, 16).ok()?;
                } else {
                    mask_value |= button_bit(name_value)?;
                }
            }
        }
    }
    Some((mask_value, lstick, rstick))
}

/// Reads FFX_PAD_SCRIPT. None if the variable is absent or the file unreadable.
fn load_script() -> Option<Vec<PadEntry>> {
    let path_value = std::env::var("FFX_PAD_SCRIPT").ok()?;
    let text_value = match std::fs::read_to_string(&path_value) {
        Ok(t) => t,
        Err(e) => {
            eprintln!("PAD-SCRIPT cannot read ({path_value}): {e}");
            return None;
        }
    };
    let mut inputs = Vec::new();
    for (n, line_value) in text_value.lines().enumerate() {
        let line_value = line_value.split('#').next().unwrap_or("").trim();
        if line_value.is_empty() {
            continue;
        }
        let fields: Vec<&str> = line_value.split_whitespace().collect();
        let parse = || -> Option<PadEntry> {
            if fields.len() != 3 {
                return None;
            }
            let vbl = fields[0].parse::<u64>().ok()?;
            let (mask_value, lstick, rstick) = parse_buttons(fields[1])?;
            let duration = fields[2].parse::<u64>().ok()?;
            Some(PadEntry { vbl, mask_value, duration, lstick, rstick })
        };
        match parse() {
            Some(e) => inputs.push(e),
            None => eprintln!("PAD-SCRIPT line {} ignored: {line_value}", n + 1),
        }
    }
    eprintln!("PAD-SCRIPT {} entry(ies) loaded from {path_value}", inputs.len());
    Some(inputs)
}

fn active_value(e: &PadEntry, vbl: u64) -> bool {
    e.vbl <= vbl && vbl < e.vbl + e.duration
}

/// Mask of the buttons pressed at VBlank `vbl`.
fn mask_a(script: &[PadEntry], vbl: u64) -> u16 {
    script.iter().filter(|e| active_value(e, vbl)).fold(0u16, |acc, e| acc | e.mask_value)
}

/// Sticks forced at VBlank `vbl`: merge of the active entries, the last
/// listed entry wins for a given axis.
fn sticks_a(script: &[PadEntry], vbl: u64) -> ScriptedSticks {
    let mut s = ScriptedSticks::default();
    for e in script.iter().filter(|e| active_value(e, vbl)) {
        if let Some((x, y)) = e.lstick {
            s.lx = Some(x);
            s.ly = Some(y);
        }
        if let Some((x, y)) = e.rstick {
            s.rx = Some(x);
            s.ry = Some(y);
        }
    }
    s
}

impl Ctx {
    /// Called in fire_vblank, just before the INTC cause 2 handler.
    /// Scripted mask active at this VBlank (0 without a script): the interface merges it with the
    /// real pad (otherwise its write of the padArea would erase the script).
    pub fn pad_script_mask(&self) -> u16 {
        match SCRIPT.get_or_init(load_script) {
            Some(inputs) => mask_a(inputs, self.vblank_frames),
            None => 0,
        }
    }

    /// Scripted sticks active at this VBlank: the interface merges them with the
    /// real pad (same principle as `pad_script_mask`), then `padman`
    /// writes the padArea. See `ScriptedSticks::apply`.
    pub fn pad_script_sticks(&self) -> ScriptedSticks {
        match SCRIPT.get_or_init(load_script) {
            Some(inputs) => sticks_a(inputs, self.vblank_frames),
            None => ScriptedSticks::default(),
        }
    }

    /// Compatibility: `[rx, ry, lx, ly]`, `Some(v)` = axis forced.
    pub fn pad_script_sticks_axes(&self) -> [Option<u8>; 4] {
        let s = self.pad_script_sticks();
        [s.rx, s.ry, s.lx, s.ly]
    }

    pub fn pad_script_vblank(&mut self) {
        let script = SCRIPT.get_or_init(load_script);
        let framecount =
            *FRAMECOUNT.get_or_init(|| std::env::var("FFX_PAD_FRAMECOUNT").map(|v| v != "0").unwrap_or(false));
        if script.is_none() && !framecount {
            return;
        }
        // Check: the table is only filled in after scePadPortOpen.
        let area = self.rw(PAD_TABLE_P0S0);
        if !(0x0010_0000..0x0200_0000).contains(&area) {
            return;
        }
        let vbl = self.vblank_frames;
        if framecount {
            for k in 0..2u32 {
                let st = area.wrapping_add(k * 128);
                self.ww(st.wrapping_add(88), vbl as u32);
                self.ww(st, (vbl as u32).wrapping_sub(1));
            }
        }
        if let Some(inputs) = script {
            let pressed = mask_a(inputs, vbl);
            let active_value = !pressed;
            let sticks = sticks_a(inputs, vbl);
            for k in 0..2u32 {
                let st = area.wrapping_add(k * 128);
                self.wb(st.wrapping_add(2), active_value as u8);
                self.wb(st.wrapping_add(3), (active_value >> 8) as u8);
                // libpad padArea: +4 = RX, +5 = RY, +6 = LX, +7 = LY (0x80 = centre).
                // We only write an axis when the script forces it; `padman` will then
                // write the full padArea with the merged sticks.
                if let Some(v) = sticks.rx { self.wb(st.wrapping_add(4), v); }
                if let Some(v) = sticks.ry { self.wb(st.wrapping_add(5), v); }
                if let Some(v) = sticks.lx { self.wb(st.wrapping_add(6), v); }
                if let Some(v) = sticks.ly { self.wb(st.wrapping_add(7), v); }
            }
            if LAST_MASK.load(Relaxed) != pressed as u32 {
                LAST_MASK.store(pressed as u32, Relaxed);
                eprintln!("PAD-SCRIPT vbl={vbl} mask=0x{pressed:04x}");
            }
            // Stick trace (FFX_PAD_TRACE=1 or PAD-SCRIPT). Compare with the
            // game's words 0x003038FC+ (sticks processed, rest 0x80808080).
            let stick_vec = [
                sticks.rx.map(|v| v as i32).unwrap_or(-1),
                sticks.ry.map(|v| v as i32).unwrap_or(-1),
                sticks.lx.map(|v| v as i32).unwrap_or(-1),
                sticks.ly.map(|v| v as i32).unwrap_or(-1),
            ];
            let mut last = LAST_STICKS.lock().unwrap();
            if *last != stick_vec {
                *last = stick_vec;
                if pad_trace() || !sticks.is_empty() {
                    eprintln!(
                        "PAD-SCRIPT vbl={vbl} sticks rx={} ry={} lx={} ly={} (-1=not forced) game=0x{:08x}",
                        stick_vec[0], stick_vec[1], stick_vec[2], stick_vec[3],
                        self.rw(0x0030_38fc)
                    );
                }
            } else if pad_trace() && !sticks.is_empty() {
                eprintln!("PAD-SCRIPT vbl={vbl} sticks inchanges {:?}", stick_vec);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_lstick_simple() {
        let (m, l, r) = parse_buttons("LSTICK=128,0").unwrap();
        assert_eq!(m, 0);
        assert_eq!(l, Some((128, 0)));
        assert_eq!(r, None);
    }

    #[test]
    fn parse_cross_plus_lstick() {
        let (m, l, r) = parse_buttons("CROSS+LSTICK=128,0").unwrap();
        assert_eq!(m, 1 << 14);
        assert_eq!(l, Some((128, 0)));
        assert_eq!(r, None);
    }

    #[test]
    fn parse_lstick_plus_cross_order() {
        let (m, l, _) = parse_buttons("LSTICK=0,128+CROSS").unwrap();
        assert_eq!(m, 1 << 14);
        assert_eq!(l, Some((0, 128)));
    }

    #[test]
    fn parse_rstick() {
        let (_, _, r) = parse_buttons("RSTICK=255,0").unwrap();
        assert_eq!(r, Some((255, 0)));
    }

    #[test]
    fn parse_lstick_and_rstick() {
        let (m, l, r) = parse_buttons("CROSS+LSTICK=128,0+RSTICK=0,255").unwrap();
        assert_eq!(m, 1 << 14);
        assert_eq!(l, Some((128, 0)));
        assert_eq!(r, Some((0, 255)));
    }

    #[test]
    fn parse_buttons_unchanged() {
        let (m, l, r) = parse_buttons("CROSS+SQUARE").unwrap();
        assert_eq!(m, (1 << 14) | (1 << 15));
        assert!(l.is_none() && r.is_none());
        let (m, _, _) = parse_buttons("0x4000").unwrap();
        assert_eq!(m, 1 << 14);
    }

    #[test]
    fn parse_lstick_bad_rejected() {
        assert!(parse_buttons("LSTICK=128").is_none());
        assert!(parse_buttons("LSTICK=128,300").is_none());
        assert!(parse_buttons("LSTICK=x,y").is_none());
        assert!(parse_buttons("LSTICK=-1,128").is_none());
    }

    #[test]
    fn sticks_a_combine() {
        let e = vec![
            PadEntry { vbl: 0, mask_value: 0, duration: 10, lstick: Some((0, 128)), rstick: None },
            PadEntry { vbl: 5, mask_value: 1 << 14, duration: 10, lstick: Some((255, 128)), rstick: Some((1, 2)) },
        ];
        let s = sticks_a(&e, 7);
        assert_eq!(s.lx, Some(255)); // last entry wins
        assert_eq!(s.ly, Some(128));
        assert_eq!(s.rx, Some(1));
        assert_eq!(s.ry, Some(2));
        assert!(!s.is_empty());
        assert!(sticks_a(&e, 20).is_empty());
    }

    #[test]
    fn apply_merge_real() {
        let s = ScriptedSticks { lx: Some(0), ly: Some(255), rx: None, ry: None };
        // without a real pad: neutral baseline
        assert_eq!(s.apply(None), Some([0x80, 0x80, 0, 255]));
        // real gamepad: non-forced axes kept
        assert_eq!(s.apply(Some([1, 2, 3, 4])), Some([1, 2, 0, 255]));
        // nothing to force: passes unchanged
        assert_eq!(ScriptedSticks::default().apply(None), None);
        assert_eq!(ScriptedSticks::default().apply(Some([1, 2, 3, 4])), Some([1, 2, 3, 4]));
    }
}
