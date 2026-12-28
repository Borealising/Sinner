//! Files of the first test versions, which had French names: renamed once, so that nothing is lost.

use std::path::Path;
use std::sync::Once;

const KEYS: [(&str, &str); 27] = [("large", "widescreen"), ("lisse", "antialias"), ("anisotrope", "anisotropy"), ("textures_hd", "hd_textures"),
    ("ombres", "shadows"), ("vitesse", "fps_counter"), ("police", "font"), ("fluide", "frame_rate"), ("japonais", "japanese_voices"),
    ("ombres_sur_persos", "shadows_on_characters"), ("ombres_des_persos", "shadows_by_characters"), ("ombres_du_decor", "shadows_by_scenery"),
    ("ombres_force", "shadow_strength"), ("mod_rencontres", "mod_encounters"), ("mod_capteur", "mod_sensor"), ("mod_ap_tous", "mod_ap_all"),
    ("mod_passer", "mod_skip"), ("mod_vitesse", "mod_speed"), ("mod_touches", "mod_buttons"), ("musique", "music"), ("bruitages", "effects"),
    ("voix", "voices"), ("resolution", "resolution"), ("fsr", "fsr"), ("volume", "volume"), ("language", "language"), ("", "")];

/// `settings` and `states`: today's file and folder. The old ones are looked for beside them.
pub fn carry_over(settings: &Path, states: &Path) {
    static DONE: Once = Once::new();
    DONE.call_once(|| {
        rename_settings(settings);
        rename_states(states);
    });
}

fn rename_settings(settings: &Path) {
    let old = settings.with_file_name("reglages.txt");
    if settings.exists() { return; }
    let Ok(text) = std::fs::read_to_string(&old) else { return };
    let text: String = text.lines().map(|line| match line.split_once('=') {
        Some((key, value)) => format!("{}={value}\n", KEYS.iter().find(|k| k.0 == key).map_or(key, |k| k.1)),
        None => format!("{line}\n"),
    }).collect();
    if std::fs::write(settings, text).is_ok() { let _ = std::fs::remove_file(old); }
}

fn rename_states(states: &Path) {
    let old = states.with_file_name("etats");
    if states.exists() || !old.is_dir() || std::fs::rename(&old, states).is_err() { return; }
    for file in std::fs::read_dir(states).into_iter().flatten().flatten() {
        let name = file.file_name().to_string_lossy().into_owned();
        let new = if let Some(end) = name.strip_prefix("rapide.") { format!("quick.{end}") }
            else if let Some(end) = name.strip_prefix("etat_") { format!("state_{end}") } else { continue };
        let new = states.join(new);
        if !new.exists() { let _ = std::fs::rename(file.path(), new); }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_of_test_versions_are_kept() {
        let d = std::env::temp_dir().join(format!("openfayth_earlier_{}", std::process::id()));
        std::fs::create_dir_all(d.join("etats")).unwrap();
        std::fs::write(d.join("reglages.txt"), "resolution=720\nmod_vitesse=300\nvitesse=2\nmusique=40\n").unwrap();
        for (name, content) in [("rapide.ffxsnap", "a"), ("etat_12.ffxsnap", "b"), ("etat_12.ppm", "c"), ("other.p2s", "d")] { std::fs::write(d.join("etats").join(name), content).unwrap(); }
        rename_settings(&d.join("settings.txt"));
        rename_states(&d.join("states"));
        let read = |name: &str| std::fs::read_to_string(d.join(name)).unwrap();
        assert_eq!(read("settings.txt"), "resolution=720\nmod_speed=300\nfps_counter=2\nmusic=40\n");
        assert_eq!([read("states/quick.ffxsnap"), read("states/state_12.ffxsnap"), read("states/state_12.ppm"), read("states/other.p2s")].concat(), "abcd");
        assert!(!d.join("etats").exists() && !d.join("reglages.txt").exists());
        std::fs::remove_dir_all(d).unwrap();
    }
}
