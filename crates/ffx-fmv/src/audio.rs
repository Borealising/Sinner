//! Audio packets interleaved in FFX's PSS video files.
//!
//! Role: recognise and cut out the audio packets placed between the
//! video packets of a file on the ISO, and decode those whose format
//! is identified.
//!
//! Format measured on 11/12 (files 16240, 16117, 16191; see
//! working notes §audio): between two video packets, either 32
//! bytes of null padding, or one complete audio packet. Two families
//! measured:
//! - `Header32`: 32-byte prefix
//!   `[first_byte][total_field u32 LE][data_field u32 LE][0 u32]`
//!   `[sub_type u8][total_field (bytes 17..21)][data...]` with
//!   `data_field == packet_size - 32` (checked on all the
//!   packets of files 16240/16117/16191 on 13/12, fmv4 bench);
//!   `first_byte` is mostly `0x51`, sometimes `0x40` (then
//!   `sub_type` 0x10/0x12 measured in file 16240, against 2
//!   for the usual `0x51` packets). Format of the data **not
//!   identified** (fmv4 encoded NO-GO, see working notes):
//!   VAG SPU2, XA, PCM16 LE/BE (mono/interleaved stereo), PCM8, µ-law,
//!   A-law, IMA ADPCM, MP2, bit reversal and u32 permutation all
//!   rejected by measurement (correlations ≤ 0.58 with saturation,
//!   against 0.973 for the PCM16 known in the `Pcm16Le` family;
//!   no detectable frame periodicity at the 16/28/32/128-byte
//!   alignments). The data stays raw here.
//! - `Pcm16Le`: 16 bytes of header (four u32 worth 30720) followed by
//!   signed PCM16 big/little-endian mono: correlation between
//!   consecutive samples 0.97 measured, RMS stable over the whole
//!   packet, directly decodable (`samples_pcm16`).
//!
//! Inputs/outputs: `analyse` takes the raw bytes of an interval
//! between video packets and produces a `PacketAudio` (kind, header
//! fields, data). No sampling rate is stored or invented: the container
//! carries no timestamp; the playback rate is deduced from the game's
//! driver (see report).

/// Kind of an interleaved audio packet (see the module header).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AudioKind {
    /// 32-byte prefix + raw data (format not identified).
    Header32,
    /// 16-byte header + mono PCM16 LE.
    Pcm16Le,
}

/// An audio packet extracted from a video file.
#[derive(Clone, Debug)]
pub struct PacketAudio {
    /// Recognised family of the packet.
    pub kind_value: AudioKind,
    /// First byte of the packet (`0x51` or `0x40` measured for `Header32`).
    pub first_byte: u8,
    /// `total` field of the header (bytes 4..8), 0 for `Pcm16Le`.
    pub field_total: u32,
    /// `data` field of the header (bytes 8..12); for `Header32`,
    /// equals `packet size - 32` in all the measured cases.
    pub field_data: u32,
    /// Byte 16 of the packet for `Header32` (2, 3, 4, 6, 0x10 measured
    /// depending on the files); 0 for `Pcm16Le`.
    pub under_type: u8,
    /// Useful data (after the 32- or 16-byte prefix).
    pub data_value: Vec<u8>,
}

impl PacketAudio {
    /// Role: analyse the raw bytes of an interval between video
    /// packets and recognise its kind.
    /// Inputs: complete bytes of the interval (excluding null padding).
    /// Outputs: classified audio packet, data separated from the header.
    /// Origin: patterns measured on files 16240/16117/16191
    /// (tests, audio counts of 11/12).
    pub fn analyse(raw_data: &[u8]) -> PacketAudio {
        let u32_en = |offset: usize| -> u32 {
            if offset + 4 <= raw_data.len() {
                let b = &raw_data[offset..offset + 4];
                u32::from_le_bytes([b[0], b[1], b[2], b[3]])
            } else {
                0
            }
        };
        // PCM family: four u32 worth 30720 at the head (measured pattern),
        // PCM16 data from byte 16.
        if raw_data.len() >= 16 && u32_en(0) == 30720 && u32_en(4) == 30720 {
            return PacketAudio {
                kind_value: AudioKind::Pcm16Le,
                first_byte: raw_data.first().copied().unwrap_or(0),
                field_total: 0,
                field_data: 0,
                under_type: 0,
                data_value: raw_data[16..].to_vec(),
            };
        }
        // 32-byte header family: data after the prefix.
        let prefix_value = raw_data.len().min(32);
        PacketAudio {
            kind_value: AudioKind::Header32,
            first_byte: raw_data.first().copied().unwrap_or(0),
            field_total: u32_en(4),
            field_data: u32_en(8),
            under_type: if raw_data.len() > 16 { raw_data[16] } else { 0 },
            data_value: raw_data[prefix_value..].to_vec(),
        }
    }

    /// Role: decode the PCM16 LE samples of a `Pcm16Le` packet.
    /// Inputs: none (data already separated from the header).
    /// Outputs: signed mono samples (empty for the other kinds).
    /// Origin: measured format (correlation 0.97 between consecutive samples in
    /// the packet of file 16240 after video packet 6).
    pub fn samples_pcm16(&self) -> Vec<i16> {
        if self.kind_value != AudioKind::Pcm16Le {
            return Vec::new();
        }
        self.data_value
            .chunks_exact(2)
            .map(|pair| i16::from_le_bytes([pair[0], pair[1]]))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn analyse_pcm16() {
        // Measured header (4 x 30720) + 3 PCM16 samples.
        let mut raw_value = Vec::new();
        for _ in 0..4 {
            raw_value.extend_from_slice(&30720u32.to_le_bytes());
        }
        raw_value.extend_from_slice(&(-5823i16).to_le_bytes());
        raw_value.extend_from_slice(&(-4122i16).to_le_bytes());
        raw_value.extend_from_slice(&911i16.to_le_bytes());
        let packet = PacketAudio::analyse(&raw_value);
        assert_eq!(packet.kind_value, AudioKind::Pcm16Le);
        assert_eq!(packet.samples_pcm16(), vec![-5823, -4122, 911]);
    }

    #[test]
    fn analyse_header32() {
        // Pattern measured on file 16240 after packet 0:
        // [51][16952][16864][0][02][16952...] + data up to 16896 bytes.
        let mut raw_value = vec![0u8; 16896];
        raw_value[0] = 0x51;
        raw_value[4..8].copy_from_slice(&16952u32.to_le_bytes());
        raw_value[8..12].copy_from_slice(&16864u32.to_le_bytes());
        raw_value[16] = 0x02;
        raw_value[17..21].copy_from_slice(&16952u32.to_le_bytes());
        let packet = PacketAudio::analyse(&raw_value);
        assert_eq!(packet.kind_value, AudioKind::Header32);
        assert_eq!(packet.first_byte, 0x51);
        assert_eq!(packet.field_total, 16952);
        assert_eq!(packet.field_data, 16864);
        assert_eq!(packet.under_type, 0x02);
        assert_eq!(packet.data_value.len(), 16896 - 32);
        assert!(packet.samples_pcm16().is_empty());
    }
}
