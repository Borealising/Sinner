//! LZ decompressor for the FFX ISO files (flag 1 of the TOC).
//!
//! Role: turn a compressed file (bytes read from disc) into its content.
//! Input: `[type u8][decompressed size u32 LE][stream]`. type 1 = variant A
//! (distance 11 bits, length 3..18), type 2 = variant B (distance 12 bits, length 3..10).
//! Output: decompressed bytes.
//! Origin: game functions FUN_00255cf8 (A) and FUN_00255ec8 (B), re-read in
//! `ws/ffx-rewritten/src/batch601.rs`; the format was re-verified on the ISO files
//! (300 files drawn at random: produced size == header size).
//!
//! Control byte `c`:
//!  * bit 7: back-copy, length `((c >> DECALAGE_LONGUEUR) & MASQUE_LONGUEUR) + 3`,
//!    distance `(((c & MASQUE_DISTANCE_HAUT) << 8) | next byte) + 1`; a source
//!    before the start of the output gives 0;
//!  * 0: end; 1..=125: `c` literal bytes;
//!  * 126: repetition, count = byte1 + 4, value = byte2;
//!  * 127: repetition, count = byte1 | byte2 << 8, value = byte3.

/// Header size (type + decompressed size).
const HEADER_SIZE: usize = 5;
const CTRL_COPY: u8 = 0x80;
const CTRL_REPEAT_SHORT: u8 = 126;
const CTRL_REPEAT_LONG: u8 = 127;

/// Back-copy parameters of a variant.
struct Variant {
    length_offset: u32,
    length_mask: u8,
    mask_distance_top: u8,
}
const VARIANT_A: Variant = Variant { length_offset: 3, length_mask: 0xf, mask_distance_top: 0x7 };
const VARIANT_B: Variant = Variant { length_offset: 4, length_mask: 0x7, mask_distance_top: 0xf };

/// Decompression error (truncated stream or unknown type).
#[derive(Debug)]
pub struct ErrorLz(pub &'static str);

/// Decompresses a file from the ISO (header included). The stream may be followed by padding bytes
/// of the sector: reading stops at the end code (0) or at the announced size.
pub fn decompress(src: &[u8]) -> Result<Vec<u8>, ErrorLz> {
    if src.len() < HEADER_SIZE {
        return Err(ErrorLz("truncated header"));
    }
    let variant = match src[0] {
        1 => VARIANT_A,
        2 => VARIANT_B,
        _ => return Err(ErrorLz("unknown compression type")),
    };
    let size_value = u32::from_le_bytes([src[1], src[2], src[3], src[4]]) as usize;
    let mut output: Vec<u8> = Vec::with_capacity(size_value);
    let mut i = HEADER_SIZE;
    let byte = |i: usize| -> Result<u8, ErrorLz> { src.get(i).copied().ok_or(ErrorLz("truncated stream")) };
    while output.len() < size_value {
        let c = byte(i)?;
        i += 1;
        if c & CTRL_COPY != 0 {
            let length_value = (((c >> variant.length_offset) & variant.length_mask) + 3) as usize;
            let distance = ((((c & variant.mask_distance_top) as usize) << 8) | byte(i)? as usize) + 1;
            i += 1;
            for _ in 0..length_value {
                let v = if output.len() >= distance { output[output.len() - distance] } else { 0 };
                output.push(v);
            }
        } else if c == 0 {
            break;
        } else if c < CTRL_REPEAT_SHORT {
            let n = c as usize;
            let end_value = i + n;
            if end_value > src.len() {
                return Err(ErrorLz("truncated literals"));
            }
            output.extend_from_slice(&src[i..end_value]);
            i = end_value;
        } else if c == CTRL_REPEAT_SHORT {
            let n = byte(i)? as usize + 4;
            let v = byte(i + 1)?;
            i += 2;
            output.resize(output.len() + n, v);
        } else {
            debug_assert_eq!(c, CTRL_REPEAT_LONG);
            let n = byte(i)? as usize | (byte(i + 1)? as usize) << 8;
            let v = byte(i + 2)?;
            i += 3;
            output.resize(output.len() + n, v);
        }
    }
    output.truncate(size_value);
    Ok(output)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn literals_and_end() {
        let mut stream_value = vec![1u8, 3, 0, 0, 0, 3, b'a', b'b', b'c', 0];
        assert_eq!(decompress(&stream_value).unwrap(), b"abc");
        stream_value[0] = 9;
        assert!(decompress(&stream_value).is_err());
    }

    #[test]
    fn copy_back_and_repetition() {
        // "ab" then copy length 4 distance 2 (variant A: c = 0x80 | (1 << 3) | high 0) -> "ababab"
        let stream_value = [1u8, 6, 0, 0, 0, 2, b'a', b'b', 0x80 | (1 << 3), 1, 0];
        assert_eq!(decompress(&stream_value).unwrap(), b"abababab"[..6].to_vec());
        // repetition courte : 4 + 2 = 6 fois 'z'
        let stream_value = [2u8, 6, 0, 0, 0, 126, 2, b'z', 0];
        assert_eq!(decompress(&stream_value).unwrap(), b"zzzzzz");
    }

    #[test]
    fn source_before_start_give_zero() {
        let stream_value = [1u8, 3, 0, 0, 0, 0x80, 4, 0];
        assert_eq!(decompress(&stream_value).unwrap(), vec![0, 0, 0]);
    }
}
