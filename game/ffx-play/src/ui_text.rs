//! Texts of the game window in the five languages of the game. Each text is written where it is used, as
//! `pick([French, English, German, Italian, Spanish])`, and chosen when it is drawn.
use ffx_assets::language_pack::Language;

/// Language of the window: the one chosen in the menu, even while the game is stopped.
pub fn language() -> Language {
    #[cfg(test)]
    if let Some(l) = FORCED.get() { return l; }
    #[cfg(target_os="ios")]
    if matches!(crate::live_language::preference(), 0 | 2) {
        return Language::English;
    }
    crate::live_language::shown()
}

#[cfg(test)]
thread_local!(pub static FORCED: std::cell::Cell<Option<Language>> = const { std::cell::Cell::new(None) });

pub fn pick<'a>(texts: [&'a str; 5]) -> &'a str {
    texts[match language() { Language::French => 0, Language::English => 1, Language::German => 2, Language::Italian => 3, Language::Spanish => 4 }]
}

/// Each language in its own words, in the order of `Language::ALL`.
pub const LANGUAGE_NAMES: [&str; 5] = ["Français", "English", "Deutsch", "Italiano", "Español"];

/// Face buttons, with the names of the PlayStation versions.
// Controller buttons: characters that the menu font draws as pictures (`font_value::BUTTONS`).
pub const CROSS: &str = "\u{e001}";
pub const CIRCLE: &str = "\u{e002}";
pub const SQUARE: &str = "\u{e003}";
pub const TRIANGLE: &str = "\u{e004}";
pub const L1: &str = "\u{e005}";
pub const R1: &str = "\u{e006}";
pub const L2: &str = "\u{e007}";
pub const R2: &str = "\u{e008}";
pub const L3: &str = "\u{e009}";
pub const R3: &str = "\u{e00a}";
pub const START: &str = "\u{e00b}";
pub const SELECT: &str = "\u{e00c}";
pub const UP_DOWN: &str = "\u{e00d}";
/// Keyboard key that opens the menu.
pub const F2: &str = "\u{e00e}";

/// Unit of memory and file sizes.
pub fn megabytes() -> &'static str { pick(["Mo", "MB", "MB", "MB", "MB"]) }
