//! Native decoder of the scenery (static geometry of the places).
//!
//! The scenery of a place is the map's `MAP1` file. It already holds the VIF1 packets the game sends to its VU1 program; this
//! crate reads them from the disc image and produces GPU buffers (vertices, indices, draw batches) without emulating anything.
//!
//! Modules: `map_value` (parses the file), `buffers_value` (vertex and index buffers), `projection` (the exact projection of the VU1
//! program), `validation` (measurement tools).
pub mod map;
pub mod projection;
pub mod buffers;
pub mod validation;
