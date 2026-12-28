//! Optional helpers (the "Mods" tab of the menu), all switched off at the start. They change the rules, not the picture.
use crate::engine_hooks::original;
use crate::regs::*;
use ps2_rt::Ctx;
use std::sync::atomic::{AtomicBool, AtomicU16, Ordering::Relaxed};

/// Frequency of random battles, in percent; 0 = none. Story battles do not depend on it.
pub static ENCOUNTERS: AtomicU16 = AtomicU16::new(100);
/// Sheet of the targeted enemy, without the weapon that gives it.
pub static SENSOR: AtomicBool = AtomicBool::new(false);
/// The party members who stayed out of the battle also receive the AP.
pub static AP_FOR_ALL: AtomicBool = AtomicBool::new(false);

pub const MS_BATTLE_ENCOUNT_EXE: u32 = 0x001a_e658;
pub const MS_MENU_CHECK_LOOK: u32 = 0x001d_c100;
pub const MS_BTL_GET_TERM: u32 = 0x001d_c888;

/// `MsBattleEncountExe(terrain, group, distance)`: the draw depends only on the distance travelled.
pub fn encounter(c: &mut Ctx) {
    match ENCOUNTERS.load(Relaxed) {
        100 => {}
        p => c.set_f(12, c.f(12) * p as f32 / 100.0),
    }
    original(c, MS_BATTLE_ENCOUNT_EXE);
}

/// `MsMenuCheckLook()`: -1 if an ally able to act has the ability. Undecipherable enemies stay so.
pub fn sensor(c: &mut Ctx) {
    if SENSOR.load(Relaxed) { return_value_value(c, u32::MAX) } else { original(c, MS_MENU_CHECK_LOOK) }
}

/// `MsBtlGetTerm()`: end of the battle; removes the AP of those who did not act, are dead or petrified.
pub fn battle_end(c: &mut Ctx) {
    // Battle rewards: present (18 bytes), active (+0x24), AP earned (+0x80, one word each).
    const GAINS: usize = 0x0031_fbf0;
    // Party: 0x94 bytes per character; bit 4 of +0x2c = has joined the group.
    const TEAM: usize = 0x0031_ea9c;
    let all_value = AP_FOR_ALL.load(Relaxed);
    let group: Vec<usize> = (0..7).filter(|i| all_value && c.ram[TEAM + 0x94 * i + 0x2c] & 0x10 != 0).collect();
    for i in &group { c.ram[GAINS + 0x24 + i] = 1; }
    original(c, MS_BTL_GET_TERM);
    // Visible on the rewards screen, so distributed by it.
    for i in group { if c.lw((GAINS + 0x80 + 4 * i) as u32) != 0 { c.ram[GAINS + i] = 1; } }
}
