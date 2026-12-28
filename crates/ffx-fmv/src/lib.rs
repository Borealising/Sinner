//! Native films: finds the video files in the disc image, parses the game's own PSS container (16-byte packet headers
//! followed by an MPEG-2 macroblock payload as fed to the console's image processor) and decodes the pictures to RGBA8 in
//! pure Rust. See `decoder` for the bit stream and `audio` for the sound packets.

pub mod audio;
pub mod bitstream;
pub mod container;
pub mod decoder;
pub mod stream;
pub mod image;
pub mod iso;
pub mod tables;

pub use audio::{AudioKind, PacketAudio};
pub use container::{slice_complete, PacketFile, PacketVideo, VideoInfo};
pub use decoder::{decode_idec, decode_image, decode_image_with_stats, Decoder, ErrorDecoding, ImageYuv, StatsDecoding};
pub use stream::StreamVideo;
pub use image::ImageRgba;
pub use iso::IsoFmv;
