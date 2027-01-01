//! Emulation of the SIF `PADMAN` server / libpad protocol (DualShock 2).
//!
//! The game (FFX) embeds `libpad` on the EE side: the `scePad*` functions fill a
//! `PadState` (0x0078bc90 + port*112 + slot*28) whose word +0 points to a
//! 256-byte `padArea` (2 blocks of 128, DOUBLE BUFFER). `scePadRead`
//! (0x002d2f20) copies the current block (+0x80) into the game's internal buffer
//! (0x0079acc8 + port*0xc0, 4 entries of 32 bytes, buttons at +4).
//!
//! Reference: PCSX2 `pcsx2/SIO/Pad/PadDualshock2.cpp` (state machine of the
//! SIO2 commands 0x40..0x4F, modes 0x41/0x73/0x79), ps2sdk `libpad.h`
//! (`scePadPortOpen`, `scePadGetState`, `scePadInfoMode`, `scePadSetMainMode`,
//! `scePadRead`, `padButtonStatus` structure of 32 bytes), and the stubs
//! `ps2xRuntime/src/lib/Kernel/Stubs/Pad.cpp` (states DISCONN/FINDPAD/EXECCMD/
//! STABLE, mode info, pressures).
//!
//! This module replaces the "raw" writes to the padArea: it owns the state
//! of the terminal (mode, lock, state, buttons, sticks), answers the RPC
//! commands of PADMAN and produces the 32-byte buffer matching the current mode.
//! No stick -> D-pad conversion is done here: the D-pad stays a button
//! and the stick stays an axis, exactly as on a real DualShock 2.

use crate::Ctx;
use std::sync::Mutex;

/// `scePadState*` states of libpad.
pub const ST_DISCONN: u8 = 0;
pub const ST_FINDPAD: u8 = 1;
pub const ST_FINDCTP1: u8 = 2;
pub const ST_EXECCMD: u8 = 5;
pub const ST_STABLE: u8 = 6;
pub const ST_ERROR: u8 = 7;

/// Mode identifiers returned by `scePadInfoMode` (ps2sdk).
pub const TYPE_DIGITAL: i32 = 4;
pub const TYPE_DUALSHOCK: i32 = 7;
pub const TYPE_DS2_NATIVE: i32 = 0x0f;

/// Mode bytes of the SIO2 response (byte 1 of the `padButtonStatus`).
pub const MODE_DIGITAL: u8 = 0x41;
pub const MODE_ANALOG: u8 = 0x73;
pub const MODE_DS2_NATIVE: u8 = 0x79;

const PAD_TABLE: u32 = 0x0078_bc90;

/// One pad port/slot (the game only uses slot 0).
#[derive(Clone)]
struct PortState {
    open: bool,
    state: u8,
    /// Current mode of the terminal: 0x41 (digital), 0x73 (analog),
    /// 0x79 (native DS2, pressures).
    mode: u8,
    locked: bool,
    pressure: bool,
    /// Buttons, ACTIVE AT 0 (libpad convention).
    buttons: u16,
    /// rx, ry, lx, ly (0x80 = centre).
    sticks: [u8; 4],
    /// Pressures of the 12 buttons (native DS2).
    pressures: [u8; 12],
    dma: u32,
    frame: u32,
}

impl Default for PortState {
    fn default() -> Self {
        Self {
            open: false,
            state: ST_DISCONN,
            mode: MODE_DIGITAL,
            locked: false,
            pressure: false,
            buttons: 0xffff,
            sticks: [0x80; 4],
            pressures: [0; 12],
            dma: 0,
            frame: 0,
        }
    }
}

struct Padman {
    ports: [PortState; 2],
    /// State requested by the game via `FFX_PAD_MODE` (0x41/0x73/0x79). In analog mode
    /// the terminal must correctly announce its mode id (7), otherwise
    /// libpad ignores the padArea data.
    initiate: u8,
}

impl Default for Padman {
    fn default() -> Self {
        let analog_on = std::env::var("FFX_PAD_ANALOG").map(|v| v != "0").unwrap_or(true);
        let initiate = if !analog_on {
            MODE_DIGITAL
        } else {
            std::env::var("FFX_PAD_MODE")
                .ok()
                .and_then(|v| u8::from_str_radix(v.trim().trim_start_matches("0x"), 16).ok())
                .filter(|&m| m == MODE_DIGITAL || m == MODE_ANALOG || m == MODE_DS2_NATIVE)
                // FFX expects native DS2 mode (0x79): it is the one in PCSX2's
                // reference save, and the only one where the game's `libpad` copies
                // the buttons (checked in game, 0x003038f4 != 0).
                .unwrap_or(MODE_DS2_NATIVE)
        };
        Self {
            ports: [PortState::default(), PortState::default()],
            initiate,
        }
    }
}

static PADMAN: std::sync::OnceLock<Mutex<Padman>> = std::sync::OnceLock::new();

fn padman() -> &'static Mutex<Padman> {
    PADMAN.get_or_init(|| Mutex::new(Padman::default()))
}

#[cfg(target_os = "ios")]
pub(crate) fn reset_ports() {
    *padman().lock().unwrap_or_else(|e| e.into_inner()) = Padman::default();
}

impl Padman {

    fn port(&self, port: u32) -> Option<&PortState> {
        self.ports.get(port as usize)
    }

    fn port_mut(&mut self, port: u32) -> Option<&mut PortState> {
        self.ports.get_mut(port as usize)
    }

    /// `scePadInit`: the terminal is disconnected, digital mode at rest.
    fn init(&mut self) {
        for p in &mut self.ports {
            *p = PortState::default();
        }
    }

    /// `scePadPortOpen(port, slot, area)`: we simulate the sequence
    /// DISCONN -> FINDPAD -> FINDCTP1 -> EXECCMD -> STABLE of PADMAN. The
    /// terminal is a DualShock 2: after opening it is in analog mode
    /// (`FFX_PAD_MODE`, 0x79 = native DS2 by default) with buttons released.
    /// 0x73 is accepted but FFX does not read the buttons in it (checked).
    fn port_open(&mut self, port: u32, area: u32) -> i32 {
        let initial = self.initiate;
        let Some(p) = self.port_mut(port) else { return 0 };
        p.open = true;
        p.state = ST_STABLE;
        p.mode = initial;
        p.locked = false;
        p.pressure = p.mode == MODE_DS2_NATIVE;
        p.buttons = 0xffff;
        p.sticks = [0x80; 4];
        p.pressures = [0; 12];
        p.dma = area;
        p.frame = 0;
        1
    }

    fn port_close(&mut self, port: u32) -> i32 {
        let Some(p) = self.port_mut(port) else { return 0 };
        p.open = false;
        p.state = ST_DISCONN;
        1
    }

    /// `scePadSetMainMode(port, slot, mode, lock)`: `mode != 0` = analog.
    /// The pass through EXECCMD is visible at the next `scePadGetState`.
    fn set_main_mode(&mut self, port: u32, mode: u32, lock: u32) -> i32 {
        let Some(p) = self.port_mut(port) else { return 0 };
        if !p.open {
            return 0;
        }
        p.mode = if mode != 0 { MODE_ANALOG } else { MODE_DIGITAL };
        p.locked = lock == 3;
        p.pressure = false;
        p.state = ST_EXECCMD;
        1
    }

    fn enter_press_mode(&mut self, port: u32) -> i32 {
        let Some(p) = self.port_mut(port) else { return 0 };
        if !p.open { return 0; }
        p.pressure = true;
        p.mode = MODE_DS2_NATIVE;
        p.state = ST_EXECCMD;
        1
    }

    fn exit_press_mode(&mut self, port: u32) -> i32 {
        let Some(p) = self.port_mut(port) else { return 0 };
        if !p.open { return 0; }
        p.pressure = false;
        if p.mode == MODE_DS2_NATIVE { p.mode = MODE_ANALOG; }
        p.state = ST_EXECCMD;
        1
    }

    /// `scePadGetState`: consumes the transient EXECCMD state and returns STABLE.
    fn get_state(&mut self, port: u32) -> i32 {
        match self.port_mut(port) {
            Some(p) if p.open => {
                let s = p.state;
                if s == ST_EXECCMD { p.state = ST_STABLE; }
                s as i32
            }
            _ => ST_DISCONN as i32,
        }
    }

    /// `scePadInfoMode(port, slot, term, index)`.
    fn info_mode(&self, port: u32, term: u32, index: i32) -> i32 {
        let Some(p) = self.port(port) else { return 0 };
        if !p.open { return 0; }
        let id = match p.mode {
            MODE_DIGITAL => TYPE_DIGITAL,
            MODE_ANALOG => TYPE_DUALSHOCK,
            _ => TYPE_DS2_NATIVE,
        };
        match term {
            1 => id,                 // PAD_MODECURID
            2 => id,                 // PAD_MODECUREXID
            3 => if p.pressure { 1 } else { 0 }, // PAD_MODECUROFFS
            4 => {                   // PAD_MODETABLE
                if index == -1 { 2 }
                else if index == 0 { TYPE_DIGITAL }
                else if index == 1 { TYPE_DUALSHOCK }
                else { 0 }
            }
            _ => 0,
        }
    }

    fn info_press_mode(&self, port: u32) -> i32 {
        match self.port(port) {
            Some(p) if p.open => if p.pressure { 1 } else { 0 },
            _ => 0,
        }
    }

    /// `scePadInfoAct(port, slot, actno, term)`: 2 vibration motors.
    fn info_act(&self, port: u32, actno: i32, term: u32) -> i32 {
        if self.port(port).map_or(true, |p| !p.open) { return 0; }
        if actno < 0 { return 2; }
        if actno >= 2 { return 0; }
        match term { 1 | 2 | 4 => 1, _ => 0 }
    }

    fn info_comb(&self, port: u32) -> i32 {
        if self.port(port).map_or(true, |p| !p.open) { 0 } else { 0 }
    }

    /// Updates the terminal's entries (active buttons at 0, axes 0..255).
    fn set_input(&mut self, port: u32, buttons: u16, sticks: Option<[u8; 4]>) {
        let Some(p) = self.port_mut(port) else { return };
        if !p.open { return; }
        p.buttons = buttons;
        if let Some(s) = sticks { p.sticks = s; }
        // Pressures: 0xFF if the button is pressed, otherwise 0 (PCSX2 returns
        // one pressure per button in native DS2 mode).
        if p.pressure {
            // PCSX2 order of the 12 native DS2 pressures:
            // RIGHT, LEFT, UP, DOWN, TRIANGLE, CIRCLE, CROSS, SQUARE, L1, R1, L2, R2.
            const BITS: [u16; 12] = [
                0x0020, 0x0080, 0x0010, 0x0040, 0x1000, 0x2000,
                0x4000, 0x8000, 0x0400, 0x0800, 0x0100, 0x0200,
            ];
            for (i, bit) in BITS.iter().enumerate() {
                p.pressures[i] = if buttons & bit == 0 { 0xff } else { 0 };
            }
        }
    }

    /// 32-byte `padButtonStatus`, in libpad format.
    fn status(&self, port: u32) -> [u8; 32] {
        let mut d = [0u8; 32];
        let Some(p) = self.port(port) else { return d };
        if !p.open { return d; }
        d[0] = 0; // success
        d[1] = p.mode;
        d[2] = p.buttons as u8;
        d[3] = (p.buttons >> 8) as u8;
        if p.mode != MODE_DIGITAL {
            d[4] = p.sticks[0]; // rx
            d[5] = p.sticks[1]; // ry
            d[6] = p.sticks[2]; // lx
            d[7] = p.sticks[3]; // ly
        }
        if p.mode == MODE_DS2_NATIVE {
            d[8..20].copy_from_slice(&p.pressures);
        }
        d
    }

    /// Writes the 32-byte buffer into both blocks of the padArea and
    /// fills the state fields that libpad reads (`state`, `length`, `frame`).
    fn write_area(&self, c: &mut Ctx) {
        for port in 0..2u32 {
            let Some(p) = self.port(port) else { continue };
            if !p.open { continue; }
            let area = c.rw(PAD_TABLE.wrapping_add(port.wrapping_mul(112)));
            if !(0x0010_0000..0x0200_0000).contains(&area) { continue; }
            let data = self.status(port);
            for k in 0..2u32 {
                let st = area.wrapping_add(k * 128);
                for (i, b) in data.iter().enumerate() {
                    c.wb(st.wrapping_add(i as u32), *b);
                }
                // Metadata outside the 32 data bytes (do NOT write to
                // +0..+7: those are the padButtonStatus bytes).
                c.wb(st.wrapping_add(112), ST_STABLE); // state (new)
                c.wb(st.wrapping_add(113), 0);        // reqState COMPLETE
                c.ww(st.wrapping_add(96), 32);        // length (new)
                c.ww(st.wrapping_add(88), p.frame);   // frame (current)
            }
        }
    }

    /// Advances one frame: transient states become STABLE.
    fn tick(&mut self) {
        for p in &mut self.ports {
            if p.open {
                p.frame = p.frame.wrapping_add(1);
                if p.state == ST_EXECCMD { p.state = ST_STABLE; }
            }
        }
    }
}

/// PADman commands observed in the game's SIF protocol (word 0 of the send
/// buffer, `fno = 1` on the PADman client 0x78bc40). The numbers are those
/// of FFX's PADMAN.IRX server; other values keep the historic generic
/// behaviour (result 1).
const CMD_INIT: u32 = 0x10;
const CMD_GET_STATE: u32 = 0x08;
const CMD_SET_BUTTON_INFO: u32 = 0x0a;
// 0x12 is handled by the historic path (result 4 + 0x400): it is the
// version/mode info request whose format is already validated.

/// Handles a PADman RPC command. `None` = not recognised (the caller keeps
/// the old generic handling). `Some(result)` = writes the reply into
/// `recvbuf` and returns the result.
pub fn rpc_cmd(cmd: u32, port: u32, area: u32) -> Option<i32> {
    let mut m = padman().lock().unwrap();
    let r = match cmd {
        CMD_INIT => { m.init(); 1 }
        CMD_GET_STATE => {
            let _ = area;
            m.get_state(port)
        }
        CMD_SET_BUTTON_INFO => {
            // (port, slot, mask): the button mask is used by
            // libpad to filter the inputs; we accept the command without
            // touching the terminal's state.
            let _ = area;
            1
        }
        _ => return None,
    };
    Some(r)
}

/// Replies to the `scePad*` functions that go through an explicit SIF call.
/// `fno` is the PADman client's function number; the only calls seen
/// in FFX use `fno = 1` with a command in the send buffer,
/// but the other cases are handled to stay compatible with other
/// recompiled games.
pub fn rpc_function(fno: u32, args: &[u32], recvbuf: u32, c: &mut Ctx) -> bool {
    let mut m = padman().lock().unwrap();
    let port = args.first().copied().unwrap_or(0);
    let term = args.get(2).copied().unwrap_or(0) as i32;
    let index = args.get(3).copied().unwrap_or(0) as i32;
    let r = match fno {
        0 => { m.init(); 1 }                                  // scePadInit
        1 => m.port_open(port, *args.get(2).unwrap_or(&0)),   // scePadPortOpen
        2 => m.port_close(port),                              // scePadPortClose
        3 => m.get_state(port),                               // scePadGetState
        4 => m.info_mode(port, term as u32, index),           // scePadInfoMode
        5 => m.info_act(port, index, term as u32),            // scePadInfoAct
        6 => m.info_comb(port),                               // scePadInfoComb
        7 => 1,                                               // scePadSetActAlign
        8 => 1,                                               // scePadSetActDirect
        9 => 1,                                               // scePadSetButtonInfo
        10 => m.set_main_mode(port, term as u32, index as u32), // scePadSetMainMode
        11 => 1,                                              // scePadSetReqState
        12 => m.get_state(port),                              // scePadGetReqState
        13 => m.enter_press_mode(port),                       // scePadEnterPressMode
        14 => m.exit_press_mode(port),                        // scePadExitPressMode
        15 => m.info_press_mode(port),                        // scePadInfoPressMode
        _ => return false,
    };
    c.ww(recvbuf, r as u32);
    true
}

/// Called every frame by the frontend with the button mask already merged
/// with `FFX_PAD_SCRIPT` and the SDL axes (if available).
pub fn frame(c: &mut Ctx, buttons: u16, sticks: Option<[u8; 4]>) {
    let frame = {
        let mut m = padman().lock().unwrap();
        // `scePadPortOpen` is HLE (0x2dded8): it fills the PadState table
        // without going through the SIF server. If the opening RPC was not
        // observed, we synchronise the terminal's state as soon as the table is
        // valid (behaviour equivalent to an open port).
        let area = c.rw(PAD_TABLE);
        if !m.ports[0].open && (0x0010_0000..0x0200_0000).contains(&area) {
            m.port_open(0, area);
        }
        m.tick();
        // Sticks: merge the real pad (`sticks`, `[rx, ry, lx, ly]`,
        // 0x80=center; `None` = no analog) with the SCRIPTED sticks
        // (`FFX_PAD_SCRIPT`, tokens `LSTICK=x,y` / `RSTICK=x,y`, see padscript).
        // The script takes priority over the real pad, axis by axis. `None` =
        // stick released (keyboard, no pad, end of a script entry): back to
        // centre, otherwise the character kept walking on its own. The padArea is then written
        // (`write_area`) with the merged sticks: +4=RX +5=RY +6=LX +7=LY.
        let scripted = c.pad_script_sticks();
        let mut merged = sticks.unwrap_or([0x80; 4]);
        if let Some(v) = scripted.rx { merged[0] = v; }
        if let Some(v) = scripted.ry { merged[1] = v; }
        if let Some(v) = scripted.lx { merged[2] = v; }
        if let Some(v) = scripted.ly { merged[3] = v; }
        m.set_input(0, buttons, Some(merged));
        // Port 1 stays out of service: FFX does not handle a 2nd pad.
        m.ports[0].frame
    };
    // Writes the state into the padArea; `padscript` has already merged its mask.
    padman().lock().unwrap().write_area(c);
    if std::env::var_os("FFX_PAD_DEBUG").is_some() && frame % 100 == 0 {
        eprintln!(
            "PAD-FRAME vbl={} buttons=0x{:04x} sticks={:02x?} area=0x{:08x} game_word=0x{:08x}",
            c.vblank_frames,
            buttons,
            sticks.unwrap_or([0x80; 4]),
            c.rw(PAD_TABLE),
            c.rw(0x0030_38f4)
        );
    }
}

/// Current state for the diagnostic log (`FFX_PAD_DEBUG`).
pub fn description() -> String {
    let m = padman().lock().unwrap();
    let mut s = String::new();
    for (i, p) in m.ports.iter().enumerate() {
        if i > 0 { s.push(' '); }
        s.push_str(&format!("p{i}:open={} state={} mode=0x{:02x} buttons=0x{:04x}", p.open, p.state, p.mode, p.buttons));
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    fn terminal(mode: u8) -> Padman {
        let mut m = Padman::default();
        m.initiate = mode;
        assert_eq!(m.port_open(0, 0x0078_aec0), 1);
        m
    }

    #[test]
    fn mode_digital_status() {
        let m = terminal(MODE_DIGITAL);
        let d = m.status(0);
        assert_eq!(d[0], 0, "byte 0 = success");
        assert_eq!(d[1], 0x41);
        assert_eq!(&d[2..4], &[0xff, 0xff]);
        assert_eq!(m.info_mode(0, 1, -1), TYPE_DIGITAL);
        assert_eq!(m.info_mode(0, 4, -1), 2);
        assert_eq!(m.info_mode(0, 4, 0), TYPE_DIGITAL);
        assert_eq!(m.info_mode(0, 4, 1), TYPE_DUALSHOCK);
    }

    #[test]
    fn mode_analog_status_and_buttons() {
        let mut m = terminal(MODE_ANALOG);
        m.set_input(0, !(BTN_CROSS_BIT as u16), Some([0x10, 0x20, 0xff, 0x80]));
        let d = m.status(0);
        assert_eq!(d[1], 0x73);
        assert_eq!(d[2], (!BTN_CROSS_BIT as u16) as u8);
        assert_eq!(&d[4..8], &[0x10, 0x20, 0xff, 0x80]);
        assert_eq!(m.info_mode(0, 1, -1), TYPE_DUALSHOCK);
        assert_eq!(m.info_mode(0, 2, -1), TYPE_DUALSHOCK);
        // The analog main mode goes through EXECCMD then STABLE.
        assert_eq!(m.set_main_mode(0, 1, 3), 1);
        assert_eq!(m.get_state(0), ST_EXECCMD as i32);
        assert_eq!(m.get_state(0), ST_STABLE as i32);
    }

    #[test]
    fn mode_ds2_pressures() {
        let mut m = terminal(MODE_DS2_NATIVE);
        assert_eq!(m.enter_press_mode(0), 1);
        m.set_input(0, 0xffff & !0x4000, None); // CROSS pressed (active at 0)
        let d = m.status(0);
        assert_eq!(d[1], 0x79);
        assert_eq!(d[8 + 6], 0xff, "CROSS press (PCSX2 index order 6)");
        assert_eq!(d[8 + 7], 0, "button released");
    }

    /// WASD released: `ffx-play` returns `None`, the stick must return to centre.
    #[test]
    fn stick_release_come_back_at_center() {
        let mut c = Ctx::new();
        let area = 0x0078_aec0u32;
        c.ww(PAD_TABLE, area);
        frame(&mut c, 0xffff, Some([0x80, 0x80, 0xff, 0x80]));
        assert_eq!(c.rb(area + 6), 0xff);
        frame(&mut c, 0xffff, None);
        assert_eq!(c.rb(area + 6), 0x80);
    }

    #[test]
    fn state_machine() {
        let mut m = Padman::default();
        assert_eq!(m.get_state(0), ST_DISCONN as i32);
        m.port_open(0, 0x0078_aec0);
        assert_eq!(m.get_state(0), ST_STABLE as i32);
        assert_eq!(m.port_close(0), 1);
        assert_eq!(m.get_state(0), ST_DISCONN as i32);
    }

    const BTN_CROSS_BIT: u32 = 14;
}

// ------------------------------------------------------------ snapshot
// "PADM" block of the .ffxsnap: HLE state of padman (open ports, padArea, mode).
// Without it, a resume restarts from a fresh padman (closed ports, digital mode).
pub fn snap_write(w: &mut crate::snapshot::W) {
    let m = padman().lock().unwrap();
    w.u8(m.initiate);
    for p in m.ports.iter() {
        w.bool(p.open);
        w.u8(p.state);
        w.u8(p.mode);
        w.bool(p.locked);
        w.bool(p.pressure);
        w.u16(p.buttons);
        w.bytes(&p.sticks);
        w.bytes(&p.pressures);
        w.u32(p.dma);
        w.u32(p.frame);
    }
}

pub fn snap_read(r: &mut crate::snapshot::R) -> std::io::Result<()> {
    let mut m = padman().lock().unwrap();
    m.initiate = r.u8()?;
    for p in m.ports.iter_mut() {
        p.open = r.bool()?;
        p.state = r.u8()?;
        p.mode = r.u8()?;
        p.locked = r.bool()?;
        p.pressure = r.bool()?;
        p.buttons = r.u16()?;
        p.sticks.copy_from_slice(r.bytes(4)?);
        p.pressures.copy_from_slice(r.bytes(12)?);
        p.dma = r.u32()?;
        p.frame = r.u32()?;
    }
    Ok(())
}
