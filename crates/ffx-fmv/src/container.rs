//! FFX's own PSS video container: image packets + padding + audio.
//!
//! Role: cut a video file of the ISO into individual image packets
//! and recognise their properties (dimensions, I or interleaved type,
//! number of coded macroblocks, quantiser, DC precision).
//!
//! Format measured (index file 16240 and 53 files of the same pattern):
//! each image is a packet of 16 header bytes followed by `size`
//! bytes of payload ending in `00 00 01 00` (image start code,
//! which the IPU detects at the end of the stream):
//! ```text
//! +0  u32 LE  payload size in bytes (excluding header)
//! +4  u32 LE  number of coded macroblocks in the image
//!             (1040 = 40x26 for a full I image at 640x416)
//! +8  u8      type: 0 = I image (driver FUN_0015de90),
//!                    1 = interleaved image (driver FUN_0015e1d0)
//! +9  u8      driver quantiser (QSC field of the IPU BDEC command)
//! +10 u8      second quantiser (secondary BDEC path of FUN_0015e1d0)
//! +11 u8      width / 16   (40 -> 640, 32 -> 512: read by FUN_0015d730)
//! +12 u8      height / 16  (26 -> 416: read by FUN_0015d730)
//! +13 u8      0
//! +14 u8      0
//! +15 u8      low IPU_CTRL flags: bit0 = QST (quantisation scale type),
//!             bits 1.. = intra DC precision (IDP)
//! ```
//! Between two video packets: 32 bytes of zero padding, and from time to
//! time an interleaved audio packet (its own header + data, not decoded
//! here). The scan therefore resynchronises on the video header
//! (`bytes 9..13 == [3, 3, width>>4, height>>4]` with a payload whose
//! last 4 bytes are the image code), which skips the padding and the audio
//! without having to know their exact format.

use crate::audio::PacketAudio;
use crate::iso::IsoFmv;

/// A packet of the video file, video or audio, in the order of the file.
#[derive(Clone, Debug)]
pub enum PacketFile {
    /// Video image packet (see `PacketVideo`).
    Video(PacketVideo),
    /// Interleaved audio packet (see `crate::audio`).
    Audio(PacketAudio),
}

/// Size of the header of a video packet, in bytes.
pub const SIZE_IN_HEAD: usize = 16;
/// End-of-payload marker: MPEG-2 image start code.
pub const CODE_IMAGE: [u8; 4] = [0x00, 0x00, 0x01, 0x00];

/// Image type from byte 8 of the packet header.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TypeImage {
    /// Byte 8 == 0: intra image (driver `FUN_0015de90`).
    Intra,
    /// Byte 8 == 1: interleaved image (driver `FUN_0015e1d0`).
    Interleaved,
    /// Other value (lost resynchronisation or audio packet).
    Unknown(u8),
}

/// A video packet extracted from a file of the ISO.
#[derive(Clone, Debug)]
pub struct PacketVideo {
    /// Image type (byte 8).
    pub type_image: TypeImage,
    /// Announced number of coded macroblocks (bytes 4..8).
    pub macroblocks_codes: u32,
    /// Driver quantiser (byte 9), linear scale.
    pub quantizer: u8,
    /// Second quantiser (byte 10), secondary driver path.
    pub quantizer_again: u8,
    /// Width in pixels (byte 11 << 4).
    pub width_value: u32,
    /// Height in pixels (byte 12 << 4).
    pub height_value: u32,
    /// Raw flags of byte 15.
    pub flags_value: u8,
    /// Packet payload, without the header or the final image code
    /// (the 4 `CODE_IMAGE` bytes are removed by the parser).
    pub payload: Vec<u8>,
}

impl PacketVideo {
    /// Role: intra DC precision (`IDP`, bits 16-17 of `IPU_CTRL`).
    /// Inputs: none (`flags_value` field). Outputs: 0, 1 or 2.
    /// Origin: `FUN_0015de90` computes
    /// `IPU_CTRL = ((byte15>>1) << 16 | ...)`; for `flags_value == 4`
    /// (general case of the PAL files), `IDP == 2`.
    pub fn precision_dc(&self) -> u32 {
        ((self.flags_value >> 1) & 0x3) as u32
    }

    /// Role: quantisation scale for the AC coefficients.
    /// Inputs: none. Outputs: `quantiser << 1` on a linear scale
    /// (QST bit at zero in all the measured files).
    /// Origin: PCSX2's `ipuBDEC` (`QSC << 1` if `QST == 0`).
    pub fn quantification_scale(&self) -> i32 {
        (self.quantizer as i32) << 1
    }
}

/// Identification information of a video file of the ISO.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VideoInfo {
    /// Index in the `cdrom.mdg` table.
    pub index: u32,
    /// Size on disc, in bytes.
    pub size_value: u64,
    /// Width in pixels (byte 11 of the first packet's header << 4).
    pub width_value: u32,
    /// Height in pixels (byte 12 of the first packet's header << 4).
    pub height_value: u32,
    /// Number of video packets (images) in the file.
    pub images_count: usize,
    /// Number of intra images (type 0).
    pub intra_count: usize,
}

/// Role: check whether the bytes at `depart` form a plausible video packet
/// header for a file of dimensions `width16`/`height16`.
/// Inputs: whole file, candidate position, expected dimensions.
/// Outputs: `Some((payload_size, header))` if the payload ends
/// with the image code, otherwise `None`.
/// Origin: pattern measured on the 53 video files (bytes 9..13).
pub(crate) fn in_head_a(
    data_value: &[u8],
    depart: usize,
    width16: u8,
    height16: u8,
) -> Option<(usize, [u8; SIZE_IN_HEAD])> {
    if depart + SIZE_IN_HEAD > data_value.len() {
        return None;
    }
    let e = &data_value[depart..depart + SIZE_IN_HEAD];
    // Bytes 9 and 10: packet quantisers (1..=31), varying from one image to the next in long
    // videos (16209 goes to 4); requiring 3 skipped those images.
    if !(1..=31).contains(&e[9]) || !(1..=31).contains(&e[10]) || e[11] != width16 || e[12] != height16 {
        return None;
    }
    if e[8] > 1 || e[13] != 0 || e[14] != 0 {
        return None;
    }
    let macroblocks = u32::from_le_bytes([e[4], e[5], e[6], e[7]]);
    if macroblocks > width16 as u32 * height16 as u32 {
        return None;
    }
    let size_value = u32::from_le_bytes([e[0], e[1], e[2], e[3]]) as usize;
    let end_value = depart + SIZE_IN_HEAD + size_value;
    if size_value < 4 || end_value > data_value.len() {
        return None;
    }
    if data_value[end_value - 4..end_value] != CODE_IMAGE {
        return None;
    }
    let mut copy = [0u8; SIZE_IN_HEAD];
    copy.copy_from_slice(e);
    Some((size_value, copy))
}

/// Role: recognise a video file in the ISO from its table.
/// Inputs: open image. Outputs: indices of the files whose first
/// packet matches the measured pattern (uncompressed file, bytes
/// 9..13 = `[3, 3, width>>4, 26]`, payload ending with the image code).
/// Origin: scan measured on 11/12 (53 candidates, indices 16115..16254).
pub fn files_video(iso: &mut IsoFmv) -> Vec<VideoInfo> {
    let mut results = Vec::new();
    // Whole read of each large uncompressed file only:
    // the videos are over 1 MiB and sit at indices >= 16000 in this
    // image, but we do not filter on the index, to stay general.
    let index_a_read: Vec<u32> = iso
        .inputs
        .iter()
        .filter(|e| !e.compressed && !e.separator && e.disc_size >= 1_000_000)
        .map(|e| e.index)
        .collect();
    for index in index_a_read {
        let Ok(data_value) = iso.read_raw(index) else {
            continue;
        };
        if data_value.len() < SIZE_IN_HEAD {
            continue;
        }
        let (width16, height16) = (data_value[11], data_value[12]);
        if in_head_a(&data_value, 0, width16, height16).is_none() {
            continue;
        }
        let packets = slice_value(&data_value);
        if packets.is_empty() {
            continue;
        }
        let intra_count = packets
            .iter()
            .filter(|p| p.type_image == TypeImage::Intra)
            .count();
        results.push(VideoInfo {
            index,
            size_value: data_value.len() as u64,
            width_value: packets[0].width_value,
            height_value: packets[0].height_value,
            images_count: packets.len(),
            intra_count,
        });
    }
    results
}

/// Role: cut a video file into image packets.
/// Inputs: whole bytes of the file. Outputs: packets in the order of the
/// file (decoding order), payloads without header or final code.
/// Method: first header at offset 0, then direct jump to the end of the
/// payload; if the next header is not immediately there, search for the
/// next plausible header (32-byte zero padding or interleaved audio packet
/// skipped). Dimensions are taken from the first packet.
pub fn slice_value(data_value: &[u8]) -> Vec<PacketVideo> {
    slice_complete(data_value)
        .into_iter()
        .filter_map(|p| match p {
            PacketFile::Video(v) => Some(v),
            PacketFile::Audio(_) => None,
        })
        .collect()
}

/// Role: cut a video file into video AND audio packets, in the order of
/// the file (the 32-byte zero padding between packets is not reported).
/// Inputs: whole bytes of the file. Outputs: mixed packets in the order of the file.
/// Origin: same resynchronisation as `slice_value`; the interval between two
/// video packets, if it is not just zero padding, is an audio packet analysed by
/// `crate::audio::PacketAudio::analyse` (measured 11/12: audio packets of 16.9 KB to 30.8 KB between
/// video packets, every 1 to 4 video packets).
pub fn slice_complete(data_value: &[u8]) -> Vec<PacketFile> {
    let mut packets = Vec::new();
    if data_value.len() < SIZE_IN_HEAD {
        return packets;
    }
    let (width16, height16) = (data_value[11], data_value[12]);
    let mut depart = 0usize;
    while let Some((size_value, header)) = in_head_a(data_value, depart, width16, height16) {
        let payload_start = depart + SIZE_IN_HEAD;
        let payload_end = payload_start + size_value - 4; // removes CODE_IMAGE
        packets.push(PacketFile::Video(PacketVideo {
            type_image: match header[8] {
                0 => TypeImage::Intra,
                1 => TypeImage::Interleaved,
                other_value => TypeImage::Unknown(other_value),
            },
            macroblocks_codes: u32::from_le_bytes([header[4], header[5], header[6], header[7]]),
            quantizer: header[9],
            quantizer_again: header[10],
            width_value: (header[11] as u32) << 4,
            height_value: (header[12] as u32) << 4,
            flags_value: header[15],
            payload: data_value[payload_start..payload_end].to_vec(),
        }));
        depart = payload_start + size_value;
        if depart >= data_value.len() {
            break;
        }
        // Resynchronisation: immediate header, otherwise next search;
        // the skipped interval is zero padding or an audio packet.
        if in_head_a(data_value, depart, width16, height16).is_none() {
            match find_in_head(data_value, depart + 1, width16, height16) {
                Some(next_value) => {
                    let interval = &data_value[depart..next_value];
                    if interval.iter().any(|&b| b != 0) {
                        packets.push(PacketFile::Audio(PacketAudio::analyse(interval)));
                    }
                    depart = next_value;
                }
                None => break,
            }
        }
    }
    packets
}

/// Role: look for the next plausible video packet header.
/// Inputs: file, starting position, expected dimensions.
/// Outputs: offset of the next header, or `None` at end of file.
/// This is the resynchronisation after zero padding or an audio packet.
fn find_in_head(
    data_value: &[u8],
    mut depart: usize,
    width16: u8,
    height16: u8,
) -> Option<usize> {
    while depart + SIZE_IN_HEAD + 4 <= data_value.len() {
        if in_head_a(data_value, depart, width16, height16).is_some() {
            return Some(depart);
        }
        depart += 1;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Builds a synthetic video packet (any payload ending
    /// with the image code) to test the cutter without the real ISO.
    fn packet_synthetic(type_image: u8, payload: &[u8]) -> Vec<u8> {
        let mut v = Vec::new();
        let size_value = payload.len() + 4;
        v.extend_from_slice(&(size_value as u32).to_le_bytes());
        v.extend_from_slice(&1040u32.to_le_bytes());
        v.push(type_image);
        v.push(3); // quantiser
        v.push(3); // quantiser second
        v.push(40); // width>>4 = 640
        v.push(26); // height>>4 = 416
        v.push(0);
        v.push(0);
        v.push(4); // flags: IDP=2
        assert_eq!(v.len(), SIZE_IN_HEAD);
        v.extend_from_slice(payload);
        v.extend_from_slice(&CODE_IMAGE);
        v
    }

    #[test]
    fn slice_two_packets_with_padding_zero() {
        let mut file_value = packet_synthetic(0, &[1, 2, 3, 4, 5, 6]);
        file_value.extend_from_slice(&[0u8; 32]); // padding between packets
        file_value.extend_from_slice(&packet_synthetic(1, &[9, 8, 7]));
        let packets = slice_value(&file_value);
        assert_eq!(packets.len(), 2);
        assert_eq!(packets[0].type_image, TypeImage::Intra);
        assert_eq!(packets[0].payload, vec![1, 2, 3, 4, 5, 6]);
        assert_eq!(packets[0].width_value, 640);
        assert_eq!(packets[0].height_value, 416);
        assert_eq!(packets[0].precision_dc(), 2);
        assert_eq!(packets[1].type_image, TypeImage::Interleaved);
        assert_eq!(packets[1].payload, vec![9, 8, 7]);
    }

    #[test]
    fn slice_complete_report_packet_audio_between_two_videos() {
        // Video, audio packet of type Entete32 (measured pattern), video.
        let mut file_value = packet_synthetic(0, &[1, 2, 3, 4]);
        let mut audio = vec![0u8; 64];
        audio[0] = 0x51;
        audio[4..8].copy_from_slice(&120u32.to_le_bytes());
        audio[8..12].copy_from_slice(&32u32.to_le_bytes());
        audio[16] = 0x02;
        file_value.extend_from_slice(&audio);
        file_value.extend_from_slice(&packet_synthetic(1, &[9, 8, 7]));
        let packets = slice_complete(&file_value);
        assert_eq!(packets.len(), 3);
        assert!(matches!(packets[0], PacketFile::Video(_)));
        match &packets[1] {
            PacketFile::Audio(a) => {
                assert_eq!(a.kind_value, crate::audio::AudioKind::Header32);
                assert_eq!(a.field_data, 32);
                assert_eq!(a.data_value.len(), 32);
            }
            PacketFile::Video(_) => panic!("audio packet expected at position 1"),
        }
        assert!(matches!(packets[2], PacketFile::Video(_)));
        // `slice_value` only reports the videos (compatibility).
        assert_eq!(slice_value(&file_value).len(), 2);
    }

    #[test]
    fn slice_reject_in_head_without_code_image_final() {
        let mut file_value = packet_synthetic(0, &[1, 2, 3]);
        // Corrupt the end marker of the first packet.
        let n = file_value.len();
        file_value[n - 1] = 0xFF;
        assert!(slice_value(&file_value).is_empty());
    }
}
