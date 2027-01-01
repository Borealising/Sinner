//! Optional helpers (the "Mods" tab of the menu), all switched off at the start. They change the rules, not the picture.
use crate::engine_hooks::original;
use crate::regs::*;
use ps2_rt::Ctx;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU16, Ordering::Relaxed};

/// Frequency of random battles, in percent; 0 = none. Story battles do not depend on it.
pub static ENCOUNTERS: AtomicU16 = AtomicU16::new(100);
/// Sheet of the targeted enemy, without the weapon that gives it.
pub static SENSOR: AtomicBool = AtomicBool::new(false);
/// The party members who stayed out of the battle also receive the AP.
pub static AP_FOR_ALL: AtomicBool = AtomicBool::new(false);
/// Multipliers, in percent: damage dealt by the party, resistance of the party, AP earned, strength and toughness of the enemies.
pub static DAMAGE: AtomicU16 = AtomicU16::new(100);
pub static DEFENSE: AtomicU16 = AtomicU16::new(100);
pub static AP: AtomicU16 = AtomicU16::new(100);
pub static ENEMIES: AtomicU16 = AtomicU16::new(100);

// OpenFayth 1.3.6, European PS2 layout. Translation is a display option.
// A sigil is a one-time key item and must never be replayed from settings.
pub static AL_BHED: AtomicBool = AtomicBool::new(false);
pub const TO_CONV_ALBHED_WORD: u32 = 0x0020_21f8;
const PRIMERS: usize = 0x0031_d1e0;

/// TOConvAlbhedWord checks the primer mask for each letter. Only that call
/// sees all 26 primers. The player can still collect the real ones.
pub fn al_bhed_letter(c: &mut Ctx) {
    if !AL_BHED.load(Relaxed) { return original(c, TO_CONV_ALBHED_WORD); }
    let found = c.lw(PRIMERS as u32);
    c.ram[PRIMERS..PRIMERS + 4].copy_from_slice(&0x03ff_ffffu32.to_le_bytes());
    original(c, TO_CONV_ALBHED_WORD);
    c.ram[PRIMERS..PRIMERS + 4].copy_from_slice(&found.to_le_bytes());
}

const KEY_ITEMS: usize = 0x0031_d95c;
/// Sun, Moon, Saturn, Jupiter, Mercury, Mars, Venus.
const SIGILS: [usize; 7] = [36, 38, 40, 43, 45, 47, 49];
const NO_SESSION: u8 = u8::MAX;
static OWNED: AtomicU8 = AtomicU8::new(NO_SESSION);
static REQUESTED: AtomicU8 = AtomicU8::new(0);

/// The pause sheet reads a copy. Only the game thread writes inventory.
pub fn owned_sigils() -> Option<u8> {
    let bits = OWNED.load(Relaxed);
    (bits != NO_SESSION && !ps2_rt::memcard::snapshot_busy()).then_some(bits)
}

pub fn request_sigil(index: usize) -> bool {
    if index >= SIGILS.len() { return false; }
    let bit = 1 << index;
    owned_sigils().is_some_and(|owned| owned & bit == 0)
        && REQUESTED.compare_exchange(0, bit, Relaxed, Relaxed).is_ok()
}

/// A rewind replaces all key items, including grants that have not been saved.
pub fn reset_sigils() {
    REQUESTED.store(0, Relaxed);
    OWNED.store(NO_SESSION, Relaxed);
}

fn update_sigils(ram: &mut [u8], give: u8) -> u8 {
    let mut owned = 0;
    for (index, n) in SIGILS.into_iter().enumerate() {
        let item = &mut ram[KEY_ITEMS + n / 8];
        let bit = 1 << (n % 8);
        if give & (1 << index) != 0 { *item |= bit; }
        if *item & bit != 0 { owned |= 1 << index; }
    }
    owned
}

pub(crate) fn frame_sigils(ram: &mut [u8]) {
    let give = REQUESTED.swap(0, Relaxed);
    OWNED.store(update_sigils(ram, give), Relaxed);
}

pub const MS_BATTLE_ENCOUNT_EXE: u32 = 0x001a_e658;
pub const MS_MENU_CHECK_LOOK: u32 = 0x001d_c100;
pub const MS_BTL_GET_TERM: u32 = 0x001d_c888;
pub const MS_CALC_DAMAGE_COMMAND: u32 = 0x001c_2ed8;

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
    let percent = AP.load(Relaxed) as i64;
    if percent != 100 {
        for i in 0..18 {
            // +0x38: total before the battle, +0x80: total after it.
            let (before, after) = (c.lw((GAINS + 0x38 + 4 * i) as u32) as i32 as i64, c.lw((GAINS + 0x80 + 4 * i) as u32) as i32 as i64);
            if after > before {
                let total = (before + (after - before) * percent / 100).min(999_999_999) as u32;
                c.ram[GAINS + 0x80 + 4 * i..][..4].copy_from_slice(&total.to_le_bytes());
            }
        }
    }
}

/// `MsCalcDamageCommand(source, target, command, formula, power, flags, gauge, ...)`: raw damage, before the elements, the
/// protections and the 9999 limit. Only what one side inflicts to the HP of the other changes, never the healing.
pub fn damage(c: &mut Ctx) {
    // BtlChr +0x0c: number of the fighter.
    let number = |c: &Ctx, a: usize| c.ram.get((c.u32(a) as usize & 0x1ff_ffff) + 0x0c).copied().unwrap_or(0);
    let (source, target) = (number(c, A0), number(c, A1));
    let (formula, gauge) = (c.u32(A3), c.u32(A0 + 6));
    original(c, MS_CALC_DAMAGE_COMMAND);
    let value = c.u32(V0) as i32;
    if gauge != 1 || value <= 0 || !scaled(formula) { return; }
    let percent = [DAMAGE.load(Relaxed), DEFENSE.load(Relaxed), ENEMIES.load(Relaxed)];
    c.set32(V0, scale(value, monster(source), monster(target), percent) as u32);
}

/// `MsGetRamChrMonster`: the enemies are the fighters 20 to 27; the party and its aeons come before.
fn monster(number: u8) -> bool { (20..28).contains(&number) }

/// Shares of the HP (Demi...) keep their meaning.
fn scaled(formula: u32) -> bool { !matches!(formula, 5 | 8) }

fn scale(value: i32, from_monster: bool, to_monster: bool, [damage, defense, enemies]: [u16; 3]) -> i32 {
    let (up, down) = match (from_monster, to_monster) {
        (false, true) => (damage, enemies),
        (true, false) => (enemies, defense),
        _ => return value,
    };
    (value as i64 * up as i64 / down.max(1) as i64).clamp(1, 9_999_999) as i32
}

// OpenFayth 1.3.7, event 19 at Besaid beach. Only clear the hidden
// bit after attachment. Check both the script command and the effect ID.
// No event script, card file or game progression flag is modified.
pub(crate) fn beach_sphere(ram: &mut [u8]) {
    const FLAGS: usize = 0x006e_7c00 + 16 * 0x50;
    let word = |at: usize| ram.get(at..at + 4).map(|s| u32::from_le_bytes(s.try_into().unwrap()) as usize);
    if word(0x0031_94d0).map(|n| n & 0xffff) != Some(19)
        || !ram.get(FLAGS).is_some_and(|f| f & 0x11 == 0x11) { return; }
    let script = word(0x0058_d498).unwrap_or(0) & 0x1ff_ffff;
    let effects = word(0x006e_7bfc).unwrap_or(0) & 0x1ff_ffff;
    if script == 0 || effects == 0 { return; }
    let Some(offset) = word(script + 0x30) else { return };
    if offset >= ram.len() { return; }
    let number = effects + 0x20 + 16 * 0x50 + 0x44;
    let command = script + offset + 35_754;
    let Some(code) = ram.get(command..command + 9) else { return };
    let argument = |i| u16::from_le_bytes([code[i], code[i+1]]);
    if code[0] == 0xae && argument(1) == 16 && code[3] == 0xae && argument(4) == 0
        && code[6] == 0xd8 && argument(7) == 0x800d && ram.get(number..number+2) == Some(&16u16.to_le_bytes()[..]) {
        ram[FLAGS] &= !0x10;
    }
}

/// What the game asks of the two motors of the controller for the picture just made: `RUMBLE_ASKED`, strength of the large
/// one (0-255) in the low byte, small one on or off in bit 8. Taken by the program, so that a stopped game stops asking.
pub static RUMBLE: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
pub const RUMBLE_ASKED: u32 = 1 << 16;

/// `g_TkControlerPads[0][0]`: `state` (5: controller ready) and `actDirect`, the argument of `scePadSetActDirect`. The game
/// has already applied its own Vibration option (Config menu) to it.
#[cfg(any(target_os = "ios", test))]
fn rumble(ram: &[u8]) -> u32 {
    const PAD: usize = 0x0078_acc8;
    let byte = |a: usize| ram.get(PAD + a).map_or(0, |b| *b as u32);
    RUMBLE_ASKED | if byte(159) == 5 { byte(184) | (byte(185) & 1) << 8 } else { 0 }
}

#[cfg(target_os = "ios")]
pub(crate) fn capture_vibration(ram: &[u8]) { RUMBLE.store(rumble(ram), Relaxed); }

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn beach_light_requires_matching_map_attachment_and_effect() {
        let mut ram = vec![0u8; 0x0080_0000];
        let (script, effects, flags) = (0x0010_0000usize, 0x0020_0000usize, 0x006e_8100);
        let set = |ram: &mut [u8], at, n: u32| ram[at..at+4].copy_from_slice(&n.to_le_bytes());
        set(&mut ram, 0x0058_d498, script as u32);
        set(&mut ram, script+0x30, 0x40);
        set(&mut ram, 0x006e_7bfc, effects as u32);
        let number = effects + 0x20 + 16*0x50 + 0x44;
        let call = script + 0x40 + 35_754;
        for (i, op, arg) in [(0, 0xae, 16u16), (3, 0xae, 0), (6, 0xd8, 0x800d)] {
            ram[call+i] = op;
            ram[call+i+1..call+i+3].copy_from_slice(&arg.to_le_bytes());
        }
        for (event, id, arg, before, after) in [
            (19,16,16,0x10,0x10), (20,16,16,0x11,0x11), (19,17,16,0x11,0x11),
            (19,16,17,0x11,0x11), (19,16,16,0x91,0x81), (19,16,16,0x01,0x01),
        ] {
            set(&mut ram, 0x0031_94d0, event);
            set(&mut ram, number, id);
            ram[call+1] = arg;
            ram[flags] = before;
            beach_sphere(&mut ram);
            assert_eq!(ram[flags], after);
        }
        ram[flags] = 0x11;
        set(&mut ram, script+0x30, u32::MAX);
        beach_sphere(&mut ram);
        assert_eq!(ram[flags], 0x11);
        beach_sphere(&mut []);
    }

    #[test]
    fn motors() {
        let mut ram = vec![0u8; 0x0080_0000];
        ram[0x0078_acc8 + 184..0x0078_acc8 + 186].copy_from_slice(&[200, 1]);
        assert_eq!(rumble(&ram), RUMBLE_ASKED);
        ram[0x0078_acc8 + 159] = 5;
        assert_eq!(rumble(&ram), RUMBLE_ASKED | 1 << 8 | 200);
        assert_eq!(rumble(&[]), RUMBLE_ASKED);
    }

    #[test]
    fn translation_restores_the_exact_original_primers() {
        let mut c = Ctx::new();
        const REAL: u32 = 0x8000_1040;
        c.ww(PRIMERS as u32, REAL);
        c.call_fn = Some(|c, pc| {
            assert_eq!(pc, TO_CONV_ALBHED_WORD);
            assert!(crate::engine_hooks::ignored(pc));
            c.set32(V0, c.lw(PRIMERS as u32));
        });
        for (enabled, expected) in [(false, REAL), (true, 0x03ff_ffff), (false, REAL)] {
            AL_BHED.store(enabled, Relaxed);
            al_bhed_letter(&mut c);
            assert_eq!(c.u32(V0), expected);
            assert_eq!(c.lw(PRIMERS as u32), REAL);
        }
    }

    #[test]
    fn single_confirmed_sigil_and_rewind() {
        let mut ram = vec![0; KEY_ITEMS + 16];
        reset_sigils();
        assert!(!request_sigil(3));
        frame_sigils(&mut ram);
        assert!(!request_sigil(7));
        assert!(request_sigil(3));
        assert!(!request_sigil(5));
        frame_sigils(&mut ram);
        assert_eq!(owned_sigils(), Some(1 << 3));
        assert_eq!(ram[KEY_ITEMS + 5], 1 << 3);
        assert_eq!(ram.iter().map(|b| b.count_ones()).sum::<u32>(), 1);
        assert!(!request_sigil(3));
        // A pending request must never follow a Quick Load to a different timeline.
        assert!(request_sigil(5));
        reset_sigils();
        ram.fill(0);
        frame_sigils(&mut ram);
        assert_eq!(owned_sigils(), Some(0));
        // Existing key items are preserved and no request is replayed.
        ram[KEY_ITEMS + 4] = 1;
        for k in 0..7 {
            assert!(request_sigil(k));
            frame_sigils(&mut ram);
            assert_eq!(owned_sigils(), Some((1 << (k + 1)) - 1));
        }
        assert_eq!(&ram[KEY_ITEMS + 4..KEY_ITEMS + 7], &[0x51, 0xa9, 0x02]);
        ram.fill(0);
        frame_sigils(&mut ram);
        assert_eq!(owned_sigils(), Some(0));
        reset_sigils();
    }

    #[test]
    fn multipliers() {
        // Party on enemy, enemy on party, then two fighters of the same side.
        assert_eq!(scale(100, false, true, [300, 200, 150]), 200);
        assert_eq!(scale(100, true, false, [300, 200, 150]), 75);
        assert_eq!(scale(100, true, true, [300, 200, 150]), 100);
        assert_eq!(scale(100, false, false, [300, 200, 150]), 100);
        assert_eq!(scale(1, true, false, [100, 1000, 100]), 1);
        assert!(scaled(1) && !scaled(8) && monster(20) && !monster(17));
    }
}
