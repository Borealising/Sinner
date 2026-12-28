//! Catalogue of the player options, command-line parsing, INI file and priority of the sources.
//!
//! Role: provide a single source of truth for the settings exposed by the launcher,
//! resolve their value according to `command line > environment > ffx-config.ini > default`,
//! then set the environment variables before any read by the runtime.
//!
//! Inputs: `std::env::args()`, `std::env::var()`, content of `ffx-config.ini`.
//! Outputs: [`Value`] (name, text, origin), side effects `set_var`/`remove_var`, help text.
//!
//! No variable is invented: those that do not exist in these sources are absent from the catalogue.

use std::path::Path;

/// Grouping shown in the launcher.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Category {
    Display,
    Performances,
    Sound,
    Controls,
    Files,
    /// Diagnostic: hidden until the user opens this section.
    Advance,
}

impl Category {
    /// Label of the section in the interface and in the INI file written.
    pub fn title(self) -> &'static str {
        match self {
            Category::Display => "Display",
            Category::Performances => "Performances",
            Category::Sound => "Son",
            Category::Controls => "Controls",
            Category::Files => "Files",
            Category::Advance => "Advanced (diagnostic)",
        }
    }
}

/// Way the option is presented and applied.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    /// List of values cycled through with left/right.
    Cycle,
    /// Tick box: values `1` / `0` (or `1` / variable absent if `presence`).
    Case,
    /// Text field (path, prefix).
    Text,
}

/// Immutable definition of an option.
#[derive(Clone, Copy, Debug)]
pub struct OptionDef {
    /// Short name, used in the CLI (`--rendering=vk`) and as the INI key.
    pub name_value: &'static str,
    /// Environment variable read by the runtime.
    pub env: &'static str,
    /// French label shown.
    pub label: &'static str,
    /// Short explanation, without jargon, shown in the hover bubble.
    pub help_simple: &'static str,
    /// Technical tooltip, shown in small type under the simple explanation.
    pub help: &'static str,
    pub category: Category,
    pub kind_value: Kind,
    /// Values offered for a `Cycle` (and "ticked" value for a `Case`).
    pub values_value: &'static [&'static str],
    /// Value of the runtime when the variable is absent.
    pub default_value: &'static str,
    /// True if the "unticked" state must *remove* the variable (e.g. `FFX_PAD_NEUTRAL`,
    /// whose mere presence enables the option, see `ps2-rt/src/lib.rs:179`).
    pub presence: bool,
}

/// Full catalogue. The order is also the display and INI write order.
pub static CATALOGUE: &[OptionDef] = &[
    // --- Display -----------------------------------------------------------
    OptionDef { name_value: "resolution", env: "FFX_NATIVE_SCALE", label: "Frame resolution",
        help_simple: "Number of picture lines at first launch; after that, the game menu (F2) takes over. 1 = like on the console.",
        help: "Starting engine resolution: 1 = original, otherwise number of lines.",
        category: Category::Display, kind_value: Kind::Cycle,
        values_value: &["1", "720", "1080", "1440"], default_value: "1", presence: false },
    OptionDef { name_value: "opengl", env: "FFX_GLES", label: "OpenGL ES (Linux)",
        help_simple: "Draws with OpenGL ES instead of Vulkan. Try it if the screen stays black or Vulkan is missing.",
        help: "Linux only; no effect on Windows.",
        category: Category::Display, kind_value: Kind::Case,
        values_value: &["1"], default_value: "", presence: true },
    OptionDef { name_value: "scale", env: "FFX_PLAY_SCALE", label: "Window size",
        help_simple: "Makes the window larger or smaller. Increase this value if the text looks too small.",
        help: "Picture enlargement: 1 = native, 2 or 3 = easier to read.",
        category: Category::Display, kind_value: Kind::Cycle,
        values_value: &["1", "2", "3"], default_value: "1", presence: false },
    OptionDef { name_value: "full-screen", env: "FFX_PLAY_FULLSCREEN", label: "Full screen",
        help_simple: "Shows the game full screen. Handy for playing, less handy for changing settings.",
        help: "Opens the window full screen (SDL_WINDOW_FULLSCREEN_DESKTOP flag).",
        category: Category::Display, kind_value: Kind::Case,
        values_value: &["1"], default_value: "0", presence: false },
    OptionDef { name_value: "format-169", env: "FFX_169", label: "Format 16:9 (Hor+)",
        help_simple: "Widens the picture to the modern TV format. Characters keep their proportions.",
        help: "Widens the field of view to 16:9 without distorting characters.",
        category: Category::Display, kind_value: Kind::Case,
        values_value: &["1"], default_value: "0", presence: false },
    OptionDef { name_value: "fps-screen", env: "FFX_PLAY_STATS", label: "Speed in the title",
        help_simple: "Shows the game speed in the window title. Handy to see whether the game is lagging.",
        help: "Game speed in the window title (F1 hides it).",
        category: Category::Display, kind_value: Kind::Case,
        values_value: &["1"], default_value: "1", presence: false },
    OptionDef { name_value: "fps-console", env: "FFX_PLAY_STATS_STDOUT", label: "Console statistics",
        help_simple: "Writes the same information to the terminal's black window.",
        help: "Writes one line of statistics per second to standard output.",
        category: Category::Display, kind_value: Kind::Case,
        values_value: &["1"], default_value: "0", presence: false },
    // --- Performances --------------------------------------------------------
    OptionDef { name_value: "cadence", env: "FFX_PACE", label: "Normal speed",
        help_simple: "Makes the computer wait to hold the chosen speed, instead of running the game too fast.",
        help: "Paces the frames on the machine's clock when a pace is chosen.",
        category: Category::Performances, kind_value: Kind::Case,
        values_value: &["1"], default_value: "1", presence: false },
    OptionDef { name_value: "vbl-hz", env: "FFX_VBL_HZ", label: "Simulated VBlank rate",
        help_simple: "Sets the base rate: 50 for Europe, 60 for American displays.",
        help: "50 = PAL (default), 60 = NTSC; also used as the audio reference.",
        category: Category::Performances, kind_value: Kind::Cycle,
        values_value: &["50", "60"], default_value: "50", presence: false },
    OptionDef { name_value: "pace-advance", env: "FFX_PACE_ADVANCE", label: "Allowed lead",
        help_simple: "Lets the game get slightly ahead to absorb heavy frames.",
        help: "Number of VBlanks ahead of the clock (0 = none).",
        category: Category::Performances, kind_value: Kind::Cycle,
        values_value: &["0", "4", "8", "16"], default_value: "8", presence: false },
    // --- Sound -----------------------------------------------------------------
    OptionDef { name_value: "audio", env: "FFX_AUDIO", label: "Son",
        help_simple: "Enables game sound. Leave unchecked if you have no sound card or if the sound bothers you.",
        help: "Enables audio output.",
        category: Category::Sound, kind_value: Kind::Case,
        values_value: &["1"], default_value: "1", presence: false },
    OptionDef { name_value: "iop", env: "FFX_IOP_LLE", label: "Emulated sound processor (IOP)",
        help_simple: "Plays the game's music and voices. Leave checked unless the game is too slow.",
        help: "Runs the game's real sound driver; required for music and voices.",
        category: Category::Sound, kind_value: Kind::Case,
        values_value: &["1"], default_value: "1", presence: false },
    OptionDef { name_value: "audio-wav", env: "FFX_AUDIO_WAV", label: "Record sound to WAV",
        help_simple: "Records all sound to a file. Leave empty to hear sound normally.",
        help: "Path of a WAV file; the whole soundtrack is written there, without a sound card.",
        category: Category::Sound, kind_value: Kind::Text,
        values_value: &[], default_value: "", presence: false },
    OptionDef { name_value: "audio-clock", env: "FFX_AUDIO_CLOCK", label: "Sound synchronization",
        help_simple: "Locks the sound to the picture to prevent drift.",
        help: "Audio clock.",
        category: Category::Sound, kind_value: Kind::Case,
        values_value: &["1"], default_value: "1", presence: false },
    // --- Controls ------------------------------------------------------------
    OptionDef { name_value: "sticks", env: "FFX_PAD_ANALOG", label: "Sticks analogiques",
        help_simple: "Lets you move characters with the gamepad sticks, in addition to the buttons.",
        help: "Reads the gamepad stick axes in addition to the buttons.",
        category: Category::Controls, kind_value: Kind::Case,
        values_value: &["1"], default_value: "1", presence: false },
    OptionDef { name_value: "neutral-pad", env: "FFX_PAD_NEUTRAL", label: "Gamepad neutral",
        help_simple: "Acts as if no gamepad is connected. Use only if there is a problem with it.",
        help: "Ignores the gamepad (left neutral); useful for capture tests.",
        category: Category::Controls, kind_value: Kind::Case,
        values_value: &["1"], default_value: "", presence: true },
    OptionDef { name_value: "memory-card", env: "FFX_MC_CARD", label: "Memory card",
        help_simple: "Allows saving the game. Leave checked to keep your progress.",
        help: "Enables access to the memory card (libmc client).",
        category: Category::Controls, kind_value: Kind::Case,
        values_value: &["1"], default_value: "1", presence: false },
    // --- Files -------------------------------------------------------------
    OptionDef { name_value: "iso", env: "FFX_ISO", label: "Disc image (ISO)",
        help_simple: "Specifies where the game file is on your computer. You must choose it to start.",
        help: "Path to your game's ISO, for example: C:\\Games\\Final Fantasy X (France).iso",
        category: Category::Files, kind_value: Kind::Text,
        values_value: &[], default_value: "", presence: false },
    // --- Advanced ---------------------------------------------------------------
    OptionDef { name_value: "snapshot", env: "FFX_SNAPSHOT_LOAD", label: "Resume a save",
        help_simple: "Resumes the game exactly where a technical save was made.",
        help: "Path of a saved machine state; empty = normal start.",
        category: Category::Advance, kind_value: Kind::Text,
        values_value: &[], default_value: "", presence: false },
    OptionDef { name_value: "max-vbl", env: "FFX_PLAY_MAX_VBL", label: "Stop after N frames",
        help_simple: "Stops the game after a set number of frames. Leave empty to play without limit.",
        help: "Number of frames shown before automatic stop; empty = no limit.",
        category: Category::Advance, kind_value: Kind::Text,
        values_value: &[], default_value: "", presence: false },
];

/// Looks up an option by its short name or by the name of its variable.
pub fn per_name(name_value: &str) -> Option<&'static OptionDef> {
    CATALOGUE.iter().find(|o| o.name_value == name_value || o.env == name_value)
}

/// Origin of a resolved value (used so as not to overwrite the explicit settings).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Origin {
    DefaultValue,
    Ini,
    Surroundings,
    CommandLine,
}

impl Origin {
    pub fn text_value(self) -> &'static str {
        match self {
            Origin::DefaultValue => "default",
            Origin::Ini => "ffx-config.ini",
            Origin::Surroundings => "environment",
            Origin::CommandLine => "command line",
        }
    }
}

/// Final value of an option and where it comes from.
#[derive(Clone, Debug)]
pub struct Value {
    pub name_value: &'static str,
    pub env: &'static str,
    pub text_value: String,
    pub origin: Origin,
}

/// Access to the environment, abstracted for deterministic unit tests.
pub trait Surroundings {
    fn var(&self, name_value: &str) -> Option<String>;
}

/// Real environment of the process.
pub struct SurroundingsReal;

impl Surroundings for SurroundingsReal {
    fn var(&self, name_value: &str) -> Option<String> {
        std::env::var(name_value).ok()
    }
}

/// Fake environment for the tests (table `name -> value`).
pub struct SurroundingsMap(pub Vec<(&'static str, &'static str)>);

impl Surroundings for SurroundingsMap {
    fn var(&self, name_value: &str) -> Option<String> {
        self.0.iter().find(|(k, _)| *k == name_value).map(|(_, v)| (*v).to_string())
    }
}

/// Result of the command-line parsing.
#[derive(Debug, Default)]
pub struct CommandLineValue {
    pub without_launcher: bool,
    pub help: bool,
    /// Explicit options, in the order they appear.
    pub values_value: Vec<(String, String)>,
    /// Arguments left to the game (ELF, budget, ...), launcher removed.
    pub arguments_game: Vec<String>,
    /// First error encountered (unknown option or missing value).
    pub error_value: Option<String>,
}

/// Parses the arguments. `args` includes the program name in position 0.
///
/// Accepted forms: `--without-lanceur`, `--help`, `-h`, `--option NAME=value`,
/// `--NAME=value`, `--NAME value`, `--case` (equivalent to `--case=1`).
pub fn analyse(args: &[String]) -> CommandLineValue {
    let mut r = CommandLineValue::default();
    let mut i = 1usize;
    while i < args.len() {
        let a = args[i].as_str();
        match a {
            "--without-launcher" | "-s" => r.without_launcher = true,
            "--help" | "-h" => r.help = true,
            "--option" => {
                if let Some(next_value) = args.get(i + 1) {
                    if let Some((name_value, val)) = split_option(next_value) {
                        push_option(&mut r, name_value, val);
                        i += 1;
                    } else if r.error_value.is_none() {
                        r.error_value = Some(format!("--option expects NAME=value, got {:?}", next_value));
                    }
                } else if r.error_value.is_none() {
                    r.error_value = Some("--option expects NAME=value".into());
                }
            }
            _ if a.starts_with("--") => {
                let body_value = &a[2..];
                if let Some((name_value, val)) = split_option(body_value) {
                    push_option(&mut r, name_value, val);
                } else if let Some(o) = per_name(body_value) {
                    let val = match o.kind_value {
                        Kind::Case => "1",
                        Kind::Cycle => o.values_value.first().copied().unwrap_or("1"),
                        Kind::Text => {
                            if r.error_value.is_none() {
                                r.error_value = Some(format!("--{body_value} expects a value"));
                            }
                            ""
                        }
                    };
                    if !val.is_empty() || o.kind_value != Kind::Text {
                        push_option(&mut r, body_value, val);
                    }
                } else if let Some(next_value) = args.get(i + 1) {
                    if !next_value.starts_with('-') {
                        push_option(&mut r, body_value, next_value);
                        i += 1;
                    } else if r.error_value.is_none() {
                        r.error_value = Some(format!("unknown option: --{body_value}"));
                    }
                } else if r.error_value.is_none() {
                    r.error_value = Some(format!("unknown option: --{body_value}"));
                }
            }
            _ => r.arguments_game.push(a.to_string()),
        }
        i += 1;
    }
    r
}

/// Splits `NAME=value` at the first `=`. The value may contain `=`.
fn split_option(s: &str) -> Option<(&str, &str)> {
    let p = s.find('=')?;
    Some((&s[..p], &s[p + 1..]))
}

/// Adds an option after checking the name.
fn push_option(r: &mut CommandLineValue, name_value: &str, value: &str) {
    match per_name(name_value) {
        Some(o) => r.values_value.push((o.name_value.to_string(), value.to_string())),
        None if r.error_value.is_none() => r.error_value = Some(format!("unknown option: {name_value}")),
        None => {}
    }
}

/// INI file `key=value`, with `#` and `;` comments.
#[derive(Debug, Default)]
pub struct Ini {
    inputs: Vec<(String, String)>,
}

impl Ini {
    /// Reads an INI; a missing or unreadable file gives an empty INI (never fatal).
    pub fn read_data(path_value: &Path) -> Self {
        let mut ini = Ini::default();
        if let Ok(text_value) = std::fs::read_to_string(path_value) {
            for line_value in text_value.lines() {
                let l = line_value.trim();
                if l.is_empty() || l.starts_with('#') || l.starts_with(';') {
                    continue;
                }
                if let Some((k, v)) = split_option(l) {
                    if let Some(o) = per_name(k.trim()) {
                        ini.inputs.push((o.name_value.to_string(), v.trim().to_string()));
                    }
                }
            }
        }
        ini
    }

    /// Value of an option, or `None` if the key is absent.
    pub fn get(&self, name_value: &str) -> Option<&str> {
        self.inputs.iter().find(|(k, _)| k == name_value).map(|(_, v)| v.as_str())
    }

    /// Writes all the options, grouped by category with their comments.
    pub fn write_value(&self, path_value: &Path, values_value: &[Value]) -> std::io::Result<()> {
        use std::io::Write as _;
        let mut f = std::fs::File::create(path_value)?;
        writeln!(f, "# ffx-config.ini — FFX launcher options")?;
        writeln!(f, "# Priority: command line > environment > this file > defaults.")?;
        writeln!(f, "# One line = name=value. Comments are ignored.")?;
        let mut category = None;
        for o in CATALOGUE {
            if category != Some(o.category) {
                writeln!(f, "\n# === {} ===", o.category.title())?;
                category = Some(o.category);
            }
            writeln!(f, "# {} ({}); default: {}", o.label, o.env, if o.default_value.is_empty() { "(absent)" } else { o.default_value })?;
            let v = values_value.iter().find(|x| x.name_value == o.name_value).map(|x| x.text_value.as_str()).unwrap_or(o.default_value);
            writeln!(f, "{}={}", o.name_value, v)?;
        }
        Ok(())
    }
}

/// Resolves an option: default < INI < environment < command line.
pub fn resolve(o: &'static OptionDef, cli: &[(String, String)], env: &dyn Surroundings, ini: &Ini) -> Value {
    let mut text_value = o.default_value.to_string();
    let mut origin = Origin::DefaultValue;
    if let Some(v) = ini.get(o.name_value) {
        text_value = v.to_string();
        origin = Origin::Ini;
    }
    if let Some(v) = env.var(o.env) {
        text_value = v;
        origin = Origin::Surroundings;
    }
    if let Some((_, v)) = cli.iter().find(|(n, _)| n == o.name_value) {
        text_value = v.clone();
        origin = Origin::CommandLine;
    }
    Value { name_value: o.name_value, env: o.env, text_value, origin }
}

/// Resolves all the options of the catalogue.
pub fn resolve_all(cli: &[(String, String)], env: &dyn Surroundings, ini: &Ini) -> Vec<Value> {
    CATALOGUE.iter().map(|o| resolve(o, cli, env, ini)).collect()
}

/// Sets the explicit values in the environment (those coming from the default are
/// left absent: the runtime's default behaviour stays unchanged).
pub fn apply(values_value: &[Value]) {
    for v in values_value {
        if v.origin == Origin::DefaultValue {
            continue;
        }
        let o = per_name(v.name_value).unwrap();
        let empty_value = v.text_value.is_empty() || v.text_value == "0";
        if v.text_value == "auto" || ((o.presence || o.kind_value == Kind::Text) && empty_value) {
            std::env::remove_var(v.env);
        } else {
            std::env::set_var(v.env, &v.text_value);
        }
    }
}

/// Marks, in `values_value`, the options modified by the interface as coming from the
/// command line, so that `apply` actually sets them.
pub fn mark_modifications(values_value: &mut [Value], ui: &[(String, String)]) {
    for v in values_value.iter_mut() {
        if let Some((_, t)) = ui.iter().find(|(n, _)| n == v.name_value) {
            // A text whose default is a useful path (the suggested ISO) must
            // be set even if the user typed nothing: otherwise the game
            // would start without FFX_ISO while the launcher displayed a path.
            let o = per_name(v.name_value).unwrap();
            let path_propose = o.kind_value == Kind::Text && !o.default_value.is_empty();
            if *t != v.text_value || path_propose {
                v.text_value = t.clone();
                v.origin = Origin::CommandLine;
            }
        }
    }
}

/// Full help text, shown by `--help`.
pub fn help() -> String {
    let mut s = String::new();
    s.push_str("ffx-play — launcher and options\n\n");
    s.push_str("Usage : ffx-play [options] [elf] [budget]\n");
    s.push_str("  --without-launcher    Starts the game directly (no interface).\n");
    s.push_str("  --help, -h            Shows this help and exits.\n");
    s.push_str("  --option NAME=value   Long form of an option; --NAME=value is equivalent.\n");
    s.push_str("  --FIN=value          The short name or the FFX_* name is accepted.\n\n");
    s.push_str("Priority: command line > environment variables > ffx-config.ini > defaults.\n");
    let mut category = None;
    for o in CATALOGUE {
        if category != Some(o.category) {
            s.push_str(&format!("\n=== {} ===\n", o.category.title()));
            category = Some(o.category);
        }
        let choices = if o.kind_value == Kind::Cycle {
            format!(" [{}]", o.values_value.join("|"))
        } else if o.kind_value == Kind::Case {
            " [0|1]".to_string()
        } else {
            " [text]".to_string()
        };
        s.push_str(&format!("  --{}{:18} {} ({})\n", o.name_value, choices, o.label, o.env));
        s.push_str(&format!("      {} Default: {}.\n", o.help,
            if o.default_value.is_empty() { "(absent)" } else { o.default_value }));
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(v: &[&str]) -> Vec<String> {
        std::iter::once("ffx-play").chain(v.iter().copied()).map(str::to_string).collect()
    }

    #[test]
    fn analyse_options_short() {
        let c = analyse(&args(&["--without-launcher", "--resolution=720", "--vbl-hz=50", "--full-screen"]));
        assert!(c.without_launcher);
        assert_eq!(c.values_value, vec![
            ("resolution".into(), "720".into()),
            ("vbl-hz".into(), "50".into()),
            ("full-screen".into(), "1".into()),
        ]);
        assert!(c.arguments_game.is_empty());
        assert_eq!(c.error_value, None);
    }

    #[test]
    fn analyse_shape_option_and_alias_env() {
        let c = analyse(&args(&["--option", "scale=3", "--FFX_AUDIO=1", "game.elf", "42"]));
        assert_eq!(c.values_value, vec![("scale".into(), "3".into()), ("audio".into(), "1".into())]);
        assert_eq!(c.arguments_game, vec!["game.elf", "42"]);
    }

    #[test]
    fn analyse_option_unknown_signaled_without_block() {
        let c = analyse(&args(&["--unknown=1", "--resolution=1080"]));
        assert!(c.error_value.unwrap().contains("unknown"));
        assert_eq!(c.values_value, vec![("resolution".into(), "1080".into())]);
    }

    #[test]
    fn priority_cli_env_ini_default() {
        let ini = Ini { inputs: vec![("vbl-hz".into(), "55".into())] };
        let env = SurroundingsMap(vec![("FFX_VBL_HZ", "60")]);
        let v = resolve(per_name("vbl-hz").unwrap(), &[], &env, &ini);
        assert_eq!((v.text_value.as_str(), v.origin), ("60", Origin::Surroundings));
        let cli = vec![("vbl-hz".into(), "59".into())];
        let v = resolve(per_name("vbl-hz").unwrap(), &cli, &env, &ini);
        assert_eq!((v.text_value.as_str(), v.origin), ("59", Origin::CommandLine));
        let v = resolve(per_name("vbl-hz").unwrap(), &[], &SurroundingsMap(vec![]), &ini);
        assert_eq!((v.text_value.as_str(), v.origin), ("55", Origin::Ini));
        let v = resolve(per_name("vbl-hz").unwrap(), &[], &SurroundingsMap(vec![]), &Ini::default());
        assert_eq!((v.text_value.as_str(), v.origin), ("50", Origin::DefaultValue));
    }

    #[test]
    fn ini_go_return_value() {
        let d = std::env::temp_dir().join(format!("ffx_ini_test_{}", std::process::id()));
        let values_value = resolve_all(&[], &SurroundingsMap(vec![]), &Ini::default());
        let mut modified_value = values_value.clone();
        for v in modified_value.iter_mut() {
            if v.name_value == "resolution" { v.text_value = "1440".into(); }
            if v.name_value == "iso" { v.text_value = "/tmp/Final game.iso".into(); }
        }
        Ini::default().write_value(&d, &modified_value).unwrap();
        let reread = Ini::read_data(&d);
        assert_eq!(reread.get("resolution"), Some("1440"));
        assert_eq!(reread.get("iso"), Some("/tmp/Final game.iso"));
        assert_eq!(reread.get("audio"), Some("1"));
        let _ = std::fs::remove_file(&d);
    }

    #[test]
    fn path_iso_empty_per_default() {
        let mut values_value = resolve_all(&[], &SurroundingsMap(vec![]), &Ini::default());
        let ui = values_value.iter().map(|v| (v.name_value.to_string(), v.text_value.clone())).collect::<Vec<_>>();
        mark_modifications(&mut values_value, &ui);
        // No default ISO path (it depends on the player's machine).
        let iso = values_value.iter().find(|v| v.name_value == "iso").unwrap();
        assert!(iso.text_value.is_empty());
        let size_value = values_value.iter().find(|v| v.name_value == "scale").unwrap();
        assert_eq!(size_value.origin, Origin::DefaultValue, "an unchanged default must not be set");
    }

    #[test]
    fn catalogue_without_variables_nonexistent() {
        for o in CATALOGUE {
            assert!(!matches!(o.name_value, "compute-seul" | "audio-clock" | "keep"));
            assert!(o.help.len() > 10, "missing help for {}", o.name_value);
            assert!(o.help_simple.len() > 30, "missing short explanation for {}", o.name_value);
        }
        assert!(per_name("FFX_PLAY_SCALE").is_some());
    }
}
