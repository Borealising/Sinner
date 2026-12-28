//! OpenFayth Setup: from the player's own disc image, the game compiled for the chosen system, with nothing to
//! install. `openfayth-setup` carries everything a build needs (see `payload`); `openfayth-pack` puts it there.

pub mod app;
pub mod apk;
pub mod extras;
pub mod linker;
pub mod make;
pub mod payload;
pub mod result;
pub mod text;
