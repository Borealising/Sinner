//! Player choices, changed during play from the menu (`menu.rs`) and kept in `settings.txt`.
use ffx_assets::language_pack::{self, Language};
use crate::{menu::SHORTCUTS, launcher::font, ui_text::{self, pick}};
use ffx_engine::{map::Image, sharp_font::{self, NAMES}};
use ps2_rt::{frame_pacing::SPEED, frontend::{BTN_BOTTOM, BTN_SQUARE, BTN_CROSS, BTN_RIGHT, BTN_LEFT, BTN_TOP, BTN_L1, BTN_L2, BTN_L3, BTN_R1, BTN_R2, BTN_R3, BTN_ROUND, BTN_SELECT, BTN_START, BTN_TRIANGLE}};
use std::sync::{atomic::{AtomicBool, Ordering::Relaxed}, Mutex};

/// Player choices. `aniso`: 1 = original filter.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Choice { /** Rows of the internal picture: see `RESOLUTIONS`. */ pub lines_value: u16, pub wide_value: bool, pub wide_ten: bool, pub expand_y: bool, pub smooth: bool, pub aniso: u16, /** Textures of the player's pack. */ pub hd: bool, /** Shadows cast by the game's light. */ pub shadows_value: bool, pub shadow: ffx_engine::shadows::Choice, /** Scene computed one notch lower, then enlarged by FSR 1. */ pub fsr: bool, /** FPS corner, 0 = hidden: see `COINS`. */ pub fps: u8, /** Shows during the logos how to open the menu. */ pub menu_hint: bool, /** Ask at the start whether a newer version exists. */ pub updates: bool, /** Text font: 0 = the game's, otherwise `police_nette::NAMES`. */ pub font_value: u8, /** Where that font applies: subtitles, menus, icons and damage. */ pub font_scope: [bool; 3], /** Pictures per second displayed, with in-between pictures; 0 = the game's own. */ pub smooth_value: u16, /** Volumes in percent: master, music, sound effects, voices. */ pub volumes: [u8; 4], /** Japanese voices, if their file is there: see `ffx_assets::language_value`. */ pub japanese_value: bool, /** Text language: 0 = the disc's, else `Language::id` of a pack; applied at once, see `live_language`. */ pub language: u8, /** Mods: see `Mods`. */ pub mods: Mods,
    /// Optional button masks, zero for unassigned actions.
    pub shortcuts: [u16; SHORTCUTS.len()],
}

/// Optional aids: they change the game's rules. `encounters` and `speed` in percent.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Mods { pub encounters: u16, pub sensor: bool, pub al_bhed: bool, pub ap_all: bool, /** Multipliers in percent: damage dealt, resistance of the party, AP earned, strength of the enemies. */ pub damage: u16, pub defense: u16, pub ap: u16, pub enemies: u16, /** The main characters always wear their detailed model. */ pub detailed: bool, /** Cross held during a cutscene: it scrolls without a picture. */ pub skip_value: bool, /** Speed triggered by `buttons_value`. */ pub speed: u16, /** Keep music at normal tempo during fast-forward. */ pub fast_music: bool, /** Mute dialogue and effects during fast-forward. */ pub fast_cut: bool, /** Buttons to hold together. */ pub buttons_value: u16 }

impl Mods {
    pub const NONE: Mods = Mods { encounters: 100, sensor: false, al_bhed: false, ap_all: false, damage: 100, defense: 100, ap: 100, enemies: 100, detailed: false, skip_value: false, speed: 100, fast_music: true, fast_cut: false, buttons_value: BTN_SQUARE | BTN_R2 };
    pub const ENCOUNTERS: [u16; 4] = [100, 50, 0, 200];
    pub const MULTIPLIERS: [u16; 6] = [100, 150, 200, 300, 500, 1000];
    pub const ENEMIES: [u16; 5] = [100, 150, 200, 300, 50];
    pub const SPEEDS: [u16; 7] = [100, 150, 200, 300, 400, 600, 800];
    /// Buttons allowed in `buttons_value`: neither START nor SELECT (menu, exit), nor the arrows (the menu also takes them from the stick).
    pub const ALLOWED: u16 = !(BTN_START | BTN_SELECT | BTN_TOP | BTN_BOTTOM | BTN_LEFT | BTN_RIGHT);
    pub fn buttons_name(&self) -> String {
        let names: [(u16, &str); 10] = [(BTN_SQUARE, ui_text::SQUARE), (BTN_TRIANGLE, ui_text::TRIANGLE), (BTN_ROUND, ui_text::CIRCLE), (BTN_CROSS, ui_text::CROSS), (BTN_L1, ui_text::L1), (BTN_R1, ui_text::R1), (BTN_L2, ui_text::L2), (BTN_R2, ui_text::R2), (BTN_L3, ui_text::L3), (BTN_R3, ui_text::R3)];
        names.iter().filter(|n| self.buttons_value & n.0 != 0).map(|n| n.1).collect::<Vec<_>>().join(" ")
    }
    pub fn speed_name(&self) -> &'static str {
        match self.speed { 150 => pick(["x1,5", "x1.5", "x1,5", "x1,5", "x1,5"]), 200 => "x2", 300 => "x3", 400 => "x4", 600 => "x6", 800 => "x8", _ => pick(["Non", "Off", "Aus", "No", "No"]) }
    }
}

pub mod render_size;
pub use render_size::RESOLUTIONS;
use render_size::read as lines_value;

/// Places of the FPS display (`speed=` in the file).
pub fn corners() -> [&'static str; 5] {
    [pick(["Non", "Off", "Aus", "No", "No"]),
        pick(["En haut à droite", "Top right", "Oben rechts", "In alto a destra", "Arriba a la derecha"]),
        pick(["En haut à gauche", "Top left", "Oben links", "In alto a sinistra", "Arriba a la izquierda"]),
        pick(["En bas à droite", "Bottom right", "Unten rechts", "In basso a destra", "Abajo a la derecha"]),
        pick(["En bas à gauche", "Bottom left", "Unten links", "In basso a sinistra", "Abajo a la izquierda"])]
}

/// Rates of the smooth pictures (`smooth_value=`); the last one is unlimited.
pub const FRAME_RATES: [u16; 8] = [0, 30, 60, 90, 120, 144, 165, ffx_engine::smooth_motion::UNLIMITED as u16];

const VOLUMES: [&str; 4] = ["volume", "music", "effects", "voices"];

static CHOICE: Mutex<Option<Choice>> = Mutex::new(None);

pub fn file_value() -> std::path::PathBuf {
    std::env::var_os("FFX_SETTINGS").map(std::path::PathBuf::from).unwrap_or_else(|| {
        std::env::var_os("FFX_DATA_DIR").map(std::path::PathBuf::from).unwrap_or_default().join("settings.txt")
    })
}
/// Folder of the player's texture pack: `FFX_TEXTURES`, otherwise `textures`.
pub fn textures_folder() -> std::path::PathBuf {
    std::env::var_os("FFX_TEXTURES").map(std::path::PathBuf::from).unwrap_or_else(|| {
        std::env::var_os("FFX_DATA_DIR").map_or("textures".into(), |d| std::path::PathBuf::from(d).join("textures"))
    })
}

impl Choice {
    pub fn camera_aspect(&self) -> f32 {
        if !self.wide_value { 4.0/3.0 } else if self.wide_ten { 1.6 } else { 16.0/9.0 }
    }
    pub fn expanded(&self) -> bool { self.wide_value && self.expand_y }
    pub fn output_aspect(&self) -> f32 {
        if self.expanded() { 4.0/3.0 } else { self.camera_aspect() }
    }
    pub fn dimensions(&self, rows: u16) -> [u32; 2] {
        let wide = self.wide_value && !self.expand_y;
        [render_size::of_render_width(rows, wide, self.wide_ten), u32::from(rows)]
    }

    /// Start: `FFX_NATIVE_SCALE` and `FFX_169`, then the kept choices, which take precedence.
    fn read_data(text_value: &str, mut c: Choice) -> Choice {
        for line_value in text_value.lines() {
            let Some((name_value, v)) = line_value.split_once('=') else { continue };
            let Ok(v) = v.trim().parse::<u32>() else { continue };
            match name_value.trim() {
                "resolution" => c.lines_value = lines_value(v),
                "wide_ten" => c.wide_ten = v != 0,
                "expand_y" => c.expand_y = v != 0,
                "widescreen" => c.wide_value = v != 0,
                "antialias" => c.smooth = v != 0,
                "anisotropy" => c.aniso = [1, 2, 4, 8, 16].into_iter().rfind(|&n| n <= v as u16).unwrap_or(1),
                "hd_textures" => c.hd = v != 0,
                "shadows" => c.shadows_value = v != 0,
                "shadows_on_characters" => c.shadow.on_characters = v != 0,
                "shadows_by_characters" => c.shadow.of_characters = v != 0,
                "shadows_by_scenery" => c.shadow.of_scenery = v != 0,
                "shadow_strength" => c.shadow.force = v.min(2) as u8,
                "fsr" => c.fsr = v != 0,
                "font" => c.font_value = if v as usize == sharp_font::PLAYER {
                    if sharp_font::player() { v as u8 } else { 0 }
                } else { (v as usize).min(NAMES.len() - 1) as u8 },
                "font_subtitles" => c.font_scope[0] = v != 0,
                "font_menus" => c.font_scope[1] = v != 0,
                "font_icons" => c.font_scope[2] = v != 0,
                // 200: former maximum.
                "frame_rate" => c.smooth_value = if v >= 200 { FRAME_RATES[7] } else { FRAME_RATES.into_iter().rfind(|&n| n as u32 <= v).unwrap_or(0) },
                k if VOLUMES.contains(&k) => c.volumes[VOLUMES.iter().position(|n| *n == k).unwrap()] = v.min(100) as u8,
                "japanese_voices" => c.japanese_value = v != 0,
                "language" => c.language = v.min(5) as u8,
                "mod_encounters" => c.mods.encounters = Mods::ENCOUNTERS.into_iter().find(|&n| n as u32 == v).unwrap_or(100),
                "mod_sensor" => c.mods.sensor = v != 0,
                "cheat_al_bhed" => c.mods.al_bhed = v != 0,
                key if key.starts_with("shortcut_") => {
                    // Never turn a damaged combination into a single-button load.
                    if let Some(k) = SHORTCUTS.iter().position(|a| a.key == &key["shortcut_".len()..]) {
                        if v & !u32::from(Mods::ALLOWED) == 0 { c.shortcuts[k] = v as u16; }
                    }
                }
                "mod_detailed" => c.mods.detailed = v != 0,
                "mod_ap_all" => c.mods.ap_all = v != 0,
                "mod_damage" => c.mods.damage = multiplier(v),
                "mod_defense" => c.mods.defense = multiplier(v),
                "mod_ap" => c.mods.ap = multiplier(v),
                "mod_enemies" => c.mods.enemies = Mods::ENEMIES.into_iter().find(|&n| n as u32 == v).unwrap_or(100),
                "mod_skip" => c.mods.skip_value = v != 0,
                "mod_speed" => c.mods.speed = Mods::SPEEDS.into_iter().find(|&n| n as u32 == v).unwrap_or(100),
                "mod_speed_music" => c.mods.fast_music = v != 0,
                "mod_speed_cut" => c.mods.fast_cut = v != 0,
                "mod_buttons" => c.mods.buttons_value = Some(v as u16 & Mods::ALLOWED).filter(|&t| t != 0).unwrap_or(Mods::NONE.buttons_value),
                "menu_hint" => c.menu_hint = v != 0,
                "check_updates" => c.updates = v != 0,
                "fps_counter" => c.fps = v.min(4) as u8,
                _ => {}
            }
        }
        // UIKit sends a delta in arbitrary order. Check the final bindings as
        // a set, prioritizing the speed binding and then the catalogue order.
        for k in 0..c.shortcuts.len() {
            let mask = c.shortcuts[k];
            if mask != 0 && (collide(mask, c.mods.buttons_value)
                || c.shortcuts[..k].iter().any(|&other| collide(mask, other))) {
                c.shortcuts[k] = 0;
            }
        }
        // A scale selection wins regardless of the order of fields in a saved file.
        c.fsr &= c.fsr_available();
        c
    }
    pub fn fsr_available(&self) -> bool { !render_size::fixed(self.lines_value) }
    pub fn lines_scene(&self) -> u16 {
        if self.fsr { render_size::of_fsr_source(self.lines_value) } else { self.lines_value }
    }
    /// Smooth pictures requested; none when the game is accelerated.
    pub fn pace_smooth(&self) -> u32 { if SPEED.load(Relaxed) > 100 { 0 } else { self.smooth_value as u32 } }
    fn text_value(&self) -> String {
        let m = &self.mods;
        format!("resolution={}\nwidescreen={}\nantialias={}\nanisotropy={}\nhd_textures={}\nshadows={}\nfsr={}\nfps_counter={}\nmenu_hint={}\ncheck_updates={}\nfont={}\nframe_rate={}\njapanese_voices={}\nlanguage={}\n", self.lines_value, self.wide_value as u8, self.smooth as u8, self.aniso, self.hd as u8, self.shadows_value as u8, self.fsr as u8, self.fps, self.menu_hint as u8, self.updates as u8, self.font_value, self.smooth_value, self.japanese_value as u8, self.language) + &std::iter::zip(VOLUMES, self.volumes).map(|(n, v)| format!("{n}={v}\n")).collect::<String>()
            + &format!("shadows_on_characters={}\nshadows_by_characters={}\nshadows_by_scenery={}\nshadow_strength={}\n", self.shadow.on_characters as u8, self.shadow.of_characters as u8, self.shadow.of_scenery as u8, self.shadow.force)
            + &format!("mod_encounters={}\nmod_sensor={}\nmod_ap_all={}\nmod_detailed={}\nmod_skip={}\nmod_speed={}\nmod_speed_music={}\nmod_speed_cut={}\nmod_buttons={}\nmod_damage={}\nmod_defense={}\nmod_ap={}\nmod_enemies={}\n", m.encounters, m.sensor as u8, m.ap_all as u8, m.detailed as u8, m.skip_value as u8, m.speed, m.fast_music as u8, m.fast_cut as u8, m.buttons_value, m.damage, m.defense, m.ap, m.enemies)
            + &format!("cheat_al_bhed={}\n", m.al_bhed as u8)
            + &SHORTCUTS.iter().zip(self.shortcuts).filter(|(_, b)| *b != 0)
                .map(|(a, b)| format!("shortcut_{}={b}\n", a.key)).collect::<String>()
            + &format!("wide_ten={}\nexpand_y={}\n", self.wide_ten as u8, self.expand_y as u8)
            + &format!("font_subtitles={}\nfont_menus={}\nfont_icons={}\n", self.font_scope[0] as u8, self.font_scope[1] as u8, self.font_scope[2] as u8)
    }
}

fn multiplier(v: u32) -> u16 { Mods::MULTIPLIERS.into_iter().find(|&n| n as u32 == v).unwrap_or(100) }

/// Languages the menu can offer: the disc's first (if known), then the packs found next to the game.
pub fn languages() -> &'static (Option<Language>, Vec<Language>) {
    static FOUND: std::sync::OnceLock<(Option<Language>, Vec<Language>)> = std::sync::OnceLock::new();
    FOUND.get_or_init(|| {
        let disc = std::env::var_os("FFX_ISO").and_then(|p| language_pack::disc_language(p.as_ref()));
        let directories = language_pack::directories();
        (disc, Language::ALL.into_iter().filter(|&l| Some(l) != disc && language_pack::find(l, &directories).is_some()).collect())
    })
}

#[cfg(target_os = "ios")]
#[no_mangle]
pub extern "C" fn sinner_custom_font() -> bool { sharp_font::player() }

/// Choices in force.
pub fn choice() -> Choice {
    *CHOICE.lock().unwrap().get_or_insert_with(|| {
        sharp_font::load_player(file_value().parent().unwrap_or_else(|| std::path::Path::new(".")));
        let depart = Choice { lines_value: lines_value(std::env::var("FFX_NATIVE_SCALE").ok().and_then(|v| v.parse().ok()).unwrap_or(1)), wide_value: *ps2_rt::FFX_169, wide_ten: false, expand_y: false, smooth: false, aniso: 1, fps: 0, menu_hint: true, updates: true, font_value: 0, font_scope: [true; 3], smooth_value: 0, volumes: [100; 4], japanese_value: false, language: 0, hd: false, shadows_value: false, shadow: Default::default(), fsr: false, mods: Mods::NONE, shortcuts: [0; SHORTCUTS.len()] };
        #[cfg(target_os="ios")]
        let depart = Choice { language: Language::English.id(), ..depart };
        let c = { crate::earlier::carry_over(&file_value(), &crate::save_states::folder()); std::fs::read_to_string(file_value()) }.map_or(depart, |t| Choice::read_data(&t, depart));
        apply(&c);
        c
    })
}

/// Passes on the choices that act outside the drawing of the picture.
fn apply(c: &Choice) {
    sharp_font::rule(c.font_value as usize);
    sharp_font::scope(c.font_scope[0], c.font_scope[1], c.font_scope[2]);
    crate::live_language::want(c.language);
    ffx_assets::voices::JAPANESE.store(c.japanese_value, std::sync::atomic::Ordering::Relaxed);
    use ffx_rewritten::mods;
    mods::ENCOUNTERS.store(c.mods.encounters, Relaxed);
    mods::SENSOR.store(c.mods.sensor, Relaxed);
    mods::AL_BHED.store(c.mods.al_bhed, Relaxed);
    if let Ok(disc) = std::env::var("FFX_ISO") { ffx_engine::characters::detailed::set(c.mods.detailed, &disc); }
    mods::AP_FOR_ALL.store(c.mods.ap_all, Relaxed);
    for (place, percent) in [(&mods::DAMAGE, c.mods.damage), (&mods::DEFENSE, c.mods.defense), (&mods::AP, c.mods.ap), (&mods::ENEMIES, c.mods.enemies)] { place.store(percent, Relaxed); }
    ps2_rt::iop::native_sound::FAST_MUSIC_NORMAL.store(c.mods.fast_music, Relaxed);
    ps2_rt::iop::native_sound::FAST_EFFECTS_CUT.store(c.mods.fast_cut, Relaxed);
    SPEED.store(if SPEEDS_UP.load(Relaxed) { c.mods.speed } else { 100 }, Relaxed);
    // The game must no longer discard what goes beyond the old 4:3 frame.
    ps2_rt::FFX_169_FIX.rule(c.wide_value);
    for (n, v) in std::iter::zip(&ps2_rt::iop::native_sound::VOLUMES, c.volumes) { n.store(v, std::sync::atomic::Ordering::Relaxed); }
}

/// The player has triggered the chosen speed; never at the start.
static SPEEDS_UP: AtomicBool = AtomicBool::new(false);

/// What a combination asks for.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Fired { Speed, /** Index in `SHORTCUTS`. */ Action(usize), /** The buttons of the quick load are down: they must be held. */ Hold }

/// Two combinations that would get in each other's way: the same one, or one inside the other.
pub fn collide(a: u16, b: u16) -> bool { a != 0 && b != 0 && (a & b == a || a & b == b) }

/// Follows the combinations chosen by the player.
#[derive(Default)]
pub struct Trigger { /** Triggered: these buttons stay hidden from the game until they are all released. */ held_value: u16, /** Quick load asked for since. */ since: Option<std::time::Instant>,
    /// Do not re-arm a shortcut still down when leaving a menu or restoring a snapshot.
    blocked: u16,
}

impl Trigger {
    const HELD: std::time::Duration = std::time::Duration::from_millis(1000);
    pub fn interrupt(&mut self) {
        self.since = None;
        self.held_value = 0;
        self.blocked = Mods::ALLOWED;
    }

    /// One turn: buttons pressed; returns those the game must see, and what has just been asked for.
    pub fn turn(&mut self, buttons: u16, c: &Choice, now: std::time::Instant) -> (u16, Option<Fired>) {
        self.blocked &= buttons;
        if self.blocked != 0 { return (buttons, None); }
        if buttons & self.held_value == 0 { self.held_value = 0; }
        let made = |mask: u16| mask != 0 && buttons & mask == mask;
        let mut hidden = self.held_value;
        let mut fired = None;
        if self.held_value == 0 {
            let found = if c.mods.speed > 100 && made(c.mods.buttons_value) { Some((c.mods.buttons_value, Fired::Speed)) }
                else { c.shortcuts.iter().position(|&m| made(m)).map(|k| (c.shortcuts[k], Fired::Action(k))) };
            match found {
                Some((mask, Fired::Action(k))) if SHORTCUTS[k].requires_hold() => {
                    hidden = mask;
                    match self.since {
                        None => (self.since, fired) = (Some(now), Some(Fired::Hold)),
                        Some(t) if now.duration_since(t) >= Self::HELD => (self.held_value, self.since, fired) = (mask, None, Some(Fired::Action(k))),
                        Some(_) => {}
                    }
                }
                Some((mask, f)) => (self.held_value, hidden, self.since, fired) = (mask, mask, None, Some(f)),
                None => self.since = None,
            }
        }
        // A single button also keeps its role in the game.
        (if hidden.count_ones() > 1 { buttons & !hidden } else { buttons }, fired)
    }
}

/// What the game waits for, as seen by the key that skips the cutscenes.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Scene { /** The player has control: exploration, combat, menu, choices, input. */ Player, /** Cutscene or film. */ Play, /** Cutscene waiting for Cross for the next page. */ Page, /** The flags say playable, the character is not there: almost surely a cutscene. */ Doubt }

/// Cross held for one second during a cutscene skips it, without picture or sound, until the player has control again. Once
/// started it no longer depends on the button; pausing the game stops it.
#[derive(Default)]
pub struct Passage { from_value: Option<std::time::Instant>, /** One second went by: Cross stays hidden from the game until released. */ held_data: bool, skipping: bool, /** Turns since the player got control. */ control: u32, turns: u32 }

impl Passage {
    const DELAY: std::time::Duration = std::time::Duration::from_secs(1);
    /// Control given back for a shorter time is only a gap between two scenes.
    const CONTROL: u32 = 10;
    /// In doubt, the picture comes back after thirty seconds of game rather than never.
    const DOUBT: u32 = 1500;
    /// Twenty minutes of game: something is stuck, show it.
    const LIMIT: u32 = 60_000;

    /// One turn: the buttons for the game, and true while the scene is being skipped.
    pub fn turn(&mut self, buttons: u16, active_value: bool, scene: Scene, now_value: std::time::Instant) -> (u16, bool) {
        let held = buttons & BTN_CROSS != 0;
        if !active_value { *self = Passage::default(); return (buttons, false); }
        if !self.skipping {
            if !held || (scene == Scene::Player && !self.held_data) { *self = Passage::default(); return (buttons, false); }
            self.held_data |= now_value.duration_since(*self.from_value.get_or_insert(now_value)) >= Self::DELAY;
            if !self.held_data { return (buttons, false); }
            if scene == Scene::Player { return (buttons & !BTN_CROSS, false); }
            (self.skipping, self.control, self.turns) = (true, 0, 0);
        }
        self.turns += 1;
        self.control = if matches!(scene, Scene::Player | Scene::Doubt) { self.control + 1 } else { 0 };
        if self.control >= (if scene == Scene::Doubt { Self::DOUBT } else { Self::CONTROL }) || self.turns > Self::LIMIT {
            *self = Passage { from_value: self.from_value, held_data: held, ..Default::default() };
            return (buttons & !BTN_CROSS, false);
        }
        // Next page of a dialogue: short presses, repeated.
        let press = scene == Scene::Page && self.turns % 8 < 2;
        (if press { buttons | BTN_CROSS } else { buttons & !BTN_CROSS }, true)
    }
}

/// Switch from normal speed to the chosen speed, or the reverse; returns the announcement to display, and the log line.
pub fn toggle_speed() -> (String, String) {
    let (c, quickly) = (choice(), !SPEEDS_UP.fetch_xor(true, Relaxed));
    apply(&c);
    if !quickly { return (pick(["Vitesse normale", "Normal speed", "Normales Tempo", "Velocità normale", "Velocidad normal"]).into(), "normal speed".into()); }
    let shown = format!("{} {}", pick(["Vitesse", "Speed", "Tempo", "Velocità", "Velocidad"]), c.mods.speed_name());
    (shown, format!("speed {}", match c.mods.speed { 150 => "x1.5", 200 => "x2", 300 => "x3", 400 => "x4", 600 => "x6", 800 => "x8", _ => "off" }))
}

/// Trial choice, never saved.
pub fn rule_time(c: Choice) { *CHOICE.lock().unwrap() = Some(c); }

pub fn rule(mut c: Choice) {
    c.fsr &= c.fsr_available();
    *CHOICE.lock().unwrap() = Some(c);
    apply(&c);
    if let Err(e) = std::fs::write(file_value(), c.text_value()) { eprintln!("settings not saved: {e}"); }
}

/// Size of the FPS on screen, in game pixels (512 x 416).
pub const FPS_SIZE: [f32; 2] = [232.0, 20.0];

/// How to open the menu, shown during the logos. With a keyboard only, F2 opens it at any time.
pub fn image_hint(keyboard: bool, button: &str) -> Image {
    use crate::ui_text::{pick, F2, SELECT, START};
    let text = if cfg!(target_os = "ios") {
        if button.is_empty() { "Tap top center to reveal Pause".to_owned() }
        else { format!("Pause  ·  Press {button} or tap top center") }
    } else if keyboard { format!("{F2}  Menu") } else {
        pick(["{e}  Menu     En jeu :  {a}  puis  {e}", "{e}  Menu     In game:  {a}  then  {e}", "{e}  Menü     Im Spiel:  {a}  dann  {e}",
            "{e}  Menu     In gioco:  {a}  poi  {e}", "{e}  Menú     En partida:  {a}  y luego  {e}"]).replace("{e}", SELECT).replace("{a}", START)
    };
    pill(&text)
}

/// Short message on a dark rounded background.
fn pill(text: &str) -> Image {
    const HEIGHT: usize = 60;
    const BODY: f32 = 27.0;
    let l = font::text_width(text, BODY, false).ceil() as usize + 52;
    let mut b = vec![0u8; l * HEIGHT * 4];
    font::fill_rounded(&mut b, l, HEIGHT, 0, 0, l, HEIGHT, 30.0, [10, 14, 24, 255]);
    font::trace_text(&mut b, l, HEIGHT, 26.0, 30.0 + BODY * 0.36, text, [235, 240, 250, 255], BODY, false);
    Image { width_value: l as u32, height_value: HEIGHT as u32, rgba: b, key_value: Default::default(), name_value: None }
}

/// A newer version exists: shown on the title screen.
pub fn image_update(version: &str) -> Image {
    use crate::ui_text::pick;
    pill(&pick(["Mise à jour disponible : OpenFayth {v}", "Update available: OpenFayth {v}", "Update verfügbar: OpenFayth {v}", "Aggiornamento disponibile: OpenFayth {v}",
        "Actualización disponible: OpenFayth {v}"]).replace("{v}", version))
}

/// Pictures per second, processor and memory, or short announcement, in a corner. Drawn at triple size: sharp in high resolution.
pub fn image_fps(text_value: &str) -> Image {
    let [l, h] = FPS_SIZE.map(|t| t as usize * 3);
    let mut b = vec![0u8; l * h * 4];
    font::fill_rounded(&mut b, l, h, 0, 0, l, h, 12.0, [10, 14, 24, 255]);
    let body_value = 39.0 * ((l as f32 - 28.0) / font::text_width(text_value, 39.0, true)).min(1.0);
    let x = (l as f32 - font::text_width(text_value, body_value, true)) / 2.0;
    font::trace_text(&mut b, l, h, x, 31.0 + body_value * 0.36, text_value, [235, 240, 250, 255], body_value, true);
    Image { width_value: l as u32, height_value: h as u32, rgba: b, key_value: Default::default(), name_value: None }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plain() -> Choice {
        Choice { lines_value: 416, wide_value: false, wide_ten: false, expand_y: false, smooth: false, aniso: 1, fps: 0, menu_hint: true, updates: true, font_value: 0, font_scope: [true; 3], smooth_value: 0, volumes: [100; 4], japanese_value: false, language: 0, hd: false, shadows_value: false, shadow: Default::default(), fsr: false, mods: Mods::NONE, shortcuts: [0; SHORTCUTS.len()] }
    }

    #[test]
    fn choice_guards_and_reread() {
        let d = plain();
        let c = Choice { lines_value: 1080, wide_value: true, wide_ten: true, expand_y: true, smooth: true, aniso: 8, fps: 4, menu_hint: false, updates: false, font_value: 8, font_scope: [false, true, false], smooth_value: 144, volumes: [0, 50, 100, 10], japanese_value: true, language: 3, hd: true, shadows_value: true, shadow: ffx_engine::shadows::Choice { on_characters: true, of_characters: false, of_scenery: false, force: 2 }, fsr: true, shortcuts: [0; SHORTCUTS.len()], mods: Mods { encounters: 0, sensor: true, al_bhed: true, ap_all: true, damage: 150, defense: 200, ap: 1000, enemies: 50, detailed: true, skip_value: true, speed: 200, fast_music: false, fast_cut: true, buttons_value: BTN_L3 } };
        assert_eq!(Choice::read_data(&c.text_value(), d), c);
        for framing in [d, c, Choice { expand_y: false, ..c },
                        Choice { wide_ten: false, ..c }, Choice { wide_ten: false, expand_y: false, ..c }] {
            let a = Choice::read_data("resolution=416\nfsr=1", framing);
            let b = Choice::read_data("fsr=1\nresolution=832", framing);
            assert_eq!(a.dimensions(a.lines_scene()).map(|n| n * 2), b.dimensions(b.lines_scene()));
            assert!(!a.fsr && !b.fsr);
            assert_eq!(Choice::read_data(&b.text_value(), d), b);
            assert_eq!(Choice::read_data(&a.text_value(), c), a);
            assert_eq!(a.output_aspect(), b.output_aspect());
        }
        assert_eq!(c.dimensions(720), [960, 720]);
        assert_eq!(c.camera_aspect(), 1.6);
        assert_eq!(c.output_aspect(), 4.0 / 3.0);
        let wide = Choice { expand_y: false, ..c };
        assert_eq!(wide.dimensions(720), [1152, 720]);
        assert_eq!(wide.dimensions(416), [614, 416]);
        assert_eq!(Choice { wide_ten: false, ..wide }.dimensions(720), [1280, 720]);
        assert_eq!(Choice { wide_value: false, ..c }.camera_aspect(), 4.0 / 3.0);
        let preferred = Choice { language: Language::English.id(), ..d };
        assert_eq!(Choice::read_data("", preferred).language, 2);
        assert_eq!(Choice::read_data("language=0", preferred).language, 0);
        assert_eq!(Choice::read_data("language=3", preferred).language, 3);
        // Damaged file: bounds respected, the rest ignored.
        assert_eq!(Choice::read_data("resolution=99999\nanisotropy=5\nwidescreen=oui\n???", d), Choice { lines_value: 2160, aniso: 4, ..d });
        for (lu, guard_value) in [(1, 416), (2, 720), (4, 1440), (99, 416), (720, 720), (1079, 720)] { assert_eq!(Choice::read_data(&format!("resolution={lu}"), d).lines_value, guard_value); }
        assert_eq!([(false, 416), (true, 416), (false, 480), (true, 480), (false, 1080), (true, 720), (true, 1080), (true, 2160)].map(|(g, l)| Choice { wide_value: g, ..d }.dimensions(l)),
            [[512, 416], [684, 416], [640, 480], [854, 480], [1440, 1080], [1280, 720], [1920, 1080], [3840, 2160]]);
        assert_eq!(Choice::read_data("mod_speed=0\nmod_damage=7\nmod_enemies=1000\nmod_encounters=7\nmod_buttons=9", d), d);
        assert_eq!([(720, false), (720, true), (1080, true), (416, true)].map(|(lines_value, fsr)| Choice { lines_value, fsr, ..d }.lines_scene()), [720, 480, 720, 416]);
        assert_eq!(Choice::read_data("fps_counter=9", d).fps, 4);
        for (lu, guard_value) in [(20, 0), (30, 30), (60, 60), (143, 120), (200, 1000), (1000, 1000)] { assert_eq!(Choice::read_data(&format!("frame_rate={lu}"), d).smooth_value, guard_value); }
        assert_eq!(Choice::read_data("font=99", d).font_value as usize, NAMES.len() - 1);
        assert_eq!(Choice::read_data("font=9", d).font_value, 0);
        assert!(Choice::read_data("mod_speed=300", d).mods.fast_music);
        assert!(!Choice::read_data("mod_speed=300", d).mods.fast_cut);
    }

    #[test]
    fn a_dream_does_not_end_the_skip_but_doubt_has_a_limit() {
        let t = std::time::Instant::now();
        let mut p = Passage::default();
        p.turn(BTN_CROSS, true, Scene::Play, t);
        assert!(p.turn(BTN_CROSS, true, Scene::Play, t + Passage::DELAY).1);
        for _ in 0..Passage::DOUBT - 1 { assert!(p.turn(0, true, Scene::Doubt, t).1); }
        assert!(!p.turn(0, true, Scene::Doubt, t).1);
    }

    #[test]
    fn held_cross_pass_scene() {
        use Scene::*;
        let t = std::time::Instant::now();
        let a = |ms| t + std::time::Duration::from_millis(ms);
        let mut p = Passage::default();
        // Short press, then held for one second.
        assert_eq!(p.turn(BTN_CROSS, true, Play, a(0)), (BTN_CROSS, false));
        assert_eq!(p.turn(BTN_CROSS, true, Play, a(990)), (BTN_CROSS, false));
        assert_eq!(p.turn(BTN_CROSS | BTN_L1, true, Play, a(1000)), (BTN_L1, true));
        // A waiting page: short presses, with releases between them.
        let seen_value: Vec<_> = (0..16).map(|k| p.turn(BTN_CROSS, true, Page, a(1100 + k)).0).collect();
        assert_eq!((seen_value.iter().filter(|b| **b != 0).count(), seen_value.windows(2).filter(|w| w[0] == 0 && w[1] != 0).count()), (4, 2));
        // Released: the skip goes on by itself, through a short gap, until the player really has control.
        assert_eq!(p.turn(0, true, Play, a(1200)), (0, true));
        assert_eq!([p.turn(0, true, Player, a(1201)), p.turn(0, true, Play, a(1202))], [(0, true); 2]);
        let n = (0..20).take_while(|k| p.turn(BTN_CROSS, true, Player, a(1300 + k)).1).count();
        assert_eq!(n as u32, Passage::CONTROL - 1);
        // Still held: hidden from the game, and the next scene is skipped too.
        assert_eq!(p.turn(BTN_CROSS, true, Player, a(1400)), (0, false));
        assert_eq!(p.turn(BTN_CROSS, true, Play, a(1401)), (0, true));
        p = Passage::default();
        // Held since exploration or option off: nothing.
        assert_eq!([a(1500), a(9000)].map(|t| p.turn(BTN_CROSS, true, Player, t)), [(BTN_CROSS, false); 2]);
        assert_eq!([a(9100), a(19000)].map(|t| p.turn(BTN_CROSS, false, Play, t)), [(BTN_CROSS, false); 2]);
    }

    #[test]
    fn combination_speed() {
        crate::ui_text::FORCED.set(Some(Language::English));
        let m = Mods { speed: 200, ..Mods::NONE };
        assert_eq!(m.buttons_name(), "\u{e003} \u{e008}");
        let mut d = Trigger::default();
        let mut turn = |b, mods: &Mods| {
            let (pad, fired) = d.turn(b, &Choice { mods: *mods, ..plain() }, std::time::Instant::now());
            (pad, fired == Some(Fired::Speed))
        };
        // Square, then R2: only once while held; releasing R2 first does not give Square back to the game.
        let next_here = [BTN_SQUARE, BTN_SQUARE | BTN_R2 | BTN_L1, BTN_SQUARE | BTN_R2, BTN_SQUARE, 0, BTN_SQUARE | BTN_R2].map(|b| turn(b, &m));
        assert_eq!(next_here, [(BTN_SQUARE, false), (BTN_L1, true), (0, false), (0, false), (0, false), (0, true)]);
        turn(0, &m);
        // Option off: nothing; single button: the game always sees it.
        assert_eq!(turn(BTN_SQUARE | BTN_R2, &Mods::NONE), (BTN_SQUARE | BTN_R2, false));
        let only = Mods { buttons_value: BTN_L3, ..m };
        assert_eq!([BTN_L3, BTN_L3, 0, BTN_L3].map(|b| turn(b, &only)), [(BTN_L3, true), (BTN_L3, false), (0, false), (BTN_L3, true)]);
    }

    #[test]
    fn bindings_survive_relaunch_and_edits_without_conflicts() {
        let base = plain();
        assert!(!base.mods.al_bhed && base.shortcuts.iter().all(|&v| v == 0));
        let index = |key| SHORTCUTS.iter().position(|a| a.key == key).unwrap();
        for (k, action) in SHORTCUTS.iter().enumerate() {
            assert_eq!(index(action.key), k);
            let setting = format!("shortcut_{}={}", action.key, BTN_L1 | BTN_R1);
            let c = Choice::read_data(&setting, base);
            assert_eq!(c.shortcuts[k], BTN_L1 | BTN_R1);
            assert_eq!(Choice::read_data(&c.text_value(), base), c);
            assert_eq!(Choice::read_data(&format!("shortcut_{}=0", action.key), c), base);
            assert_eq!(action.requires_hold(), action.key == "quick_load");
        }
        for invalid in [u32::from(BTN_START | BTN_L1), u32::from(BTN_TOP), 65538, 1, 65535] {
            assert_eq!(Choice::read_data(&format!("shortcut_quick_load={invalid}"), base), base);
        }
        let a = BTN_L1 | BTN_R1;
        let b = BTN_L1 | BTN_L2;
        let c = Choice::read_data(&format!("shortcut_fsr={b}\nshortcut_quick_load={a}\nshortcut_quick_save={a}\nshortcut_font={}\nshortcut_volume={}\nshortcut_unknown=2", BTN_L1, BTN_R2), base);
        assert_eq!(c.shortcuts[index("quick_save")], a);
        assert_eq!(c.shortcuts[index("fsr")], b);
        assert_eq!(c.shortcuts.iter().filter(|&&m| m != 0).count(), 2);
        let swap = Choice::read_data(&format!("shortcut_fsr={a}\nshortcut_quick_save={b}"), c);
        assert_eq!((swap.shortcuts[index("quick_save")], swap.shortcuts[index("fsr")]), (b, a));
        assert!(collide(a, a) && collide(a, BTN_L1) && collide(BTN_L1, a) && !collide(a, b) && !collide(0, a));
    }

    #[test]
    fn load_requires_one_continuous_second_and_release_after_rewind() {
        let at = std::time::Instant::now();
        let load = BTN_L1 | BTN_R1;
        let c = Choice::read_data(&format!("shortcut_quick_load={load}\nshortcut_fsr={}", BTN_L3), plain());
        let mut trigger = Trigger::default();
        let tick = |d: &mut Trigger, b, ms| d.turn(b, &c, at + std::time::Duration::from_millis(ms));
        let action = |key| Some(Fired::Action(SHORTCUTS.iter().position(|a| a.key == key).unwrap()));
        assert_eq!(tick(&mut trigger, load, 0), (0, Some(Fired::Hold)));
        assert_eq!(tick(&mut trigger, load, 999), (0, None));
        assert_eq!(tick(&mut trigger, 0, 1000), (0, None));
        assert_eq!(tick(&mut trigger, load, 1001).1, Some(Fired::Hold));
        trigger.interrupt();
        assert_eq!(tick(&mut trigger, load, 3000).1, None);
        tick(&mut trigger, 0, 3100);
        assert_eq!(tick(&mut trigger, load, 3200).1, Some(Fired::Hold));
        assert_eq!(tick(&mut trigger, load | BTN_CROSS, 4200), (BTN_CROSS, action("quick_load")));
        assert_eq!(tick(&mut trigger, load, 5300).1, None);
        trigger = Trigger::default();
        trigger.interrupt();
        assert_eq!(tick(&mut trigger, load, 5400).1, None);
        assert_eq!(tick(&mut trigger, BTN_L1, 5500).1, None);
        assert_eq!(tick(&mut trigger, load, 6600).1, None);
        tick(&mut trigger, 0, 7100);
        assert_eq!(tick(&mut trigger, BTN_L3, 7200), (BTN_L3, action("fsr")));
        assert_eq!(tick(&mut trigger, BTN_L3, 7300), (BTN_L3, None));
    }
}

#[cfg(target_os = "ios")]
#[no_mangle]
pub extern "C" fn sinner_shortcut_conflict(a: u16, b: u16) -> bool { collide(a, b) }

// UIKit owns its pending edits. Only the game thread may publish a Choice.
// Keep SDL and UIKit responding while the game and its audio are stopped.
#[cfg(target_os = "ios")]
pub fn ipad_options(sdl: &mut crate::Sdl, engine: Option<&crate::engine::Thread>, vbl: u64) -> i32 {
    use std::ffi::{c_char, CStr, CString};
    extern "C" {
        fn of_request() -> i32;
        fn sinner_playtime_tick(in_game: bool);
        fn of_track_display(enabled: bool);
        fn of_present(mode: i32, settings: *const c_char, packs: u32, voices: bool,
                      shortcuts: *const c_char, sigils: i32, card_busy: bool, can_measure: bool);
        fn of_pad_command(buttons: u16);
        fn of_menu_repeat() -> u8;
        fn of_vibration_strength() -> u8;
        fn of_vibration_test() -> u8;
        fn of_vibration_result(sent: bool);
        fn of_controller_testing() -> bool;
        fn of_controller_sample(raw: u16, axes: *const i16);
        fn of_show_measurement(text: *const c_char);
        fn of_result() -> i32;
        fn of_changes() -> *const c_char;
    }
    let mode = unsafe { of_request() };
    let in_game = mode == 0 && engine.is_some() && crate::engine::active_value()
        && !ps2_rt::frame_pacing::OPENING.load(Relaxed) && crate::engine::front_screen().is_none()
        && !crate::engine::game_in_pause();
    unsafe { sinner_playtime_tick(in_game); }
    let original = choice();
    let align = mode == 0 && original.pace_smooth() == 60 && !ps2_rt::frame_pacing::PASS.load(Relaxed);
    unsafe { of_track_display(align); }
    use ffx_rewritten::mods::{RUMBLE, RUMBLE_ASKED};
    let request = RUMBLE.swap(0, Relaxed);
    if mode == 0 {
        if request & RUMBLE_ASKED != 0 { sdl.vibrate(request as u16, unsafe { of_vibration_strength() }); }
        return 0;
    }
    // The Files and Recovery panels read the same slots as the writer.
    // Keep pumping frames instead of blocking UIKit during a pending save.
    if ps2_rt::frontend::saves_pending() { return 0; }
    crate::save_states::suit();
    sdl.vibrate(0, 0);
    let _audio_pause = ps2_rt::sound::pause_for_menu();
    let text = CString::new(original.text_value()).unwrap();
    let packs = languages().1.iter().fold(languages().0.map_or(0, |l| (l.id() as u32) << 8), |bits, l| bits | 1 << l.id());
    let catalogue = CString::new(crate::menu::shortcut_catalogue()).unwrap();
    let sigils = if mode == 2 && crate::engine::active_value() && crate::engine::front_screen().is_none() {
        ffx_rewritten::mods::owned_sigils().map_or(-1, i32::from)
    } else { -1 };
    let held = sdl.read_pad_gc();
    let axes = sdl.external_sticks();
    sdl.glass.set_repeat(unsafe { of_menu_repeat() });
    sdl.glass.enter(held, axes);
    let can_measure = mode == 2 && engine.is_some() && crate::engine::active_value();
    unsafe {
        of_present(mode, text.as_ptr(), packs, ffx_assets::voices::available(), catalogue.as_ptr(),
                   sigils, ps2_rt::memcard::snapshot_busy(), can_measure);
    }
    let action = loop {
        let n = unsafe { of_result() };
        if n == 7 {
            // A measurement stays in the sheet. The engine restores its
            // settings afterwards and the player's pending edits stay local.
            let summary = match engine.filter(|_| can_measure) {
                Some(worker) => worker.measurement(vbl, &|| unsafe { (sdl.f_pump)() })
                    .unwrap_or_else(|_| "The graphics test could not finish.".into()),
                None => "Start playing to measure a scene.".into(),
            };
            let summary = CString::new(summary).unwrap();
            unsafe { of_show_measurement(summary.as_ptr()); }
        } else if n != 0 { break n; }
        unsafe { (sdl.f_pump)(); }
        let buttons = sdl.read_pad_gc();
        let axes = sdl.external_sticks();
        let pressed = sdl.glass.menu(buttons, axes, std::time::Instant::now());
        unsafe {
            let test = of_vibration_test();
            if test > 0 { of_vibration_result(sdl.vibrate(0x1ff, test)); }
            if of_controller_testing() {
                // Six SDL axes are borrowed only during this synchronous call.
                if sdl.gc.is_null() {
                    of_controller_sample(0, std::ptr::null());
                } else {
                    let raw: [i16; 6] = std::array::from_fn(|axis| (sdl.f_gc_axis)(sdl.gc, axis as i32));
                    of_controller_sample(buttons, raw.as_ptr());
                }
            }
            if pressed != 0 { of_pad_command(pressed); }
        }
        std::thread::sleep(std::time::Duration::from_millis(7));
    };
    let held = sdl.read_pad_gc();
    let axes = sdl.external_sticks();
    sdl.glass.leave(held, axes);
    sdl.vibrate(0, 0);
    // The Objective-C owner retains this UTF-8 buffer through the next presentation.
    let changes = unsafe { CStr::from_ptr(of_changes()) }.to_string_lossy();
    if !changes.is_empty() {
        let next = Choice::read_data(&changes, original);
        rule(next);
        eprintln!("iPad options {}p wide={} fsr={} rate={} aniso={} font={}", next.lines_value, next.wide_value, next.fsr, next.smooth_value, next.aniso, next.font_value);
    }
    // The sheet reserves 10..=16 for confirmed one-shot grants. They never
    // become settings or get replayed when a snapshot is opened.
    if (10..=16).contains(&action) {
        if sigils < 0 || !ffx_rewritten::mods::request_sigil((action - 10) as usize) {
            crate::save_states::announce("Sigil unavailable. Check your inventory.");
        }
        return 1;
    }
    action
}
