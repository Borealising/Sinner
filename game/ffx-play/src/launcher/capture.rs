//! Path of the settings file and detection of the no-screen mode.

use std::path::PathBuf;

/// Path of `ffx-config.ini`, next to the binary; fallback in the current folder.
pub fn path_config() -> PathBuf {
    match std::env::current_exe() {
        Ok(p) => match p.parent() {
            Some(d) => d.join("ffx-config.ini"),
            None => PathBuf::from("ffx-config.ini"),
        },
        Err(_) => PathBuf::from("ffx-config.ini"),
    }
}

/// True if the SDL video driver is `offscreen` (the launcher must not open).
pub fn video_offscreen() -> bool {
    std::env::var("SDL_VIDEODRIVER").map(|v| v == "offscreen").unwrap_or(false)
}
