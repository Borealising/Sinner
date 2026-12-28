//! The 3D models (characters, monsters) read straight from the disc image.
//!
//! * `format`: decodes a model file (parts, triangle strips, skinning groups).
//! * `skin`: CPU skinning (validation reference) and bone matrices.
//! * `buffers_value`: GPU-ready buffers.
//! * `snapshot`: reads the game's memory and 3D objects from a save state (validation).
pub mod format;
pub mod skin;
pub mod snapshot;
pub mod buffers;
