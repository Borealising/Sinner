//! RGBA8 image and PNG writing without external dependency.
//!
//! Role: represent the decoded images (`decoder::ImageYuv::to_rgba`)
//! and write them as PNG for validation against the oracle (PCSX2 captures).
//! The PNG encoder is minimal and self-contained: PNG signature, `IHDR`, a single
//! `IDAT` chunk in *stored* DEFLATE (no compression, blocks
//! `final=1, type=00` in slices of 65535 bytes), line-by-line filters
//! set to zero (none), standard PNG CRC32. Validated by the unit tests
//! (re-reading of the signature and of the sizes) and by `ffprobe`/viewing.
//!
//! Origin: PNG format (ISO/IEC 15948); no third-party code copied.

/// RGB + alpha image, 8 bits per channel, line by line without padding.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImageRgba {
    pub width_value: u32,
    pub height_value: u32,
    /// Pixels `width * height * 4` bytes (R,G,B,A per pixel).
    pub pixels: Vec<u8>,
}

impl ImageRgba {
    /// Role: encode the image as PNG (8-bit RGBA, no interlacing).
    /// Inputs: `&self`. Outputs: bytes of the complete PNG file.
    pub fn to_png(&self) -> Vec<u8> {
        let mut output: Vec<u8> = Vec::new();
        output.extend_from_slice(&[137, 80, 78, 71, 13, 10, 26, 10]);
        // IHDR: width, height, depth 8, type 6 (RVBA).
        let mut ihdr: Vec<u8> = Vec::new();
        ihdr.extend_from_slice(&self.width_value.to_be_bytes());
        ihdr.extend_from_slice(&self.height_value.to_be_bytes());
        ihdr.extend_from_slice(&[8, 6, 0, 0, 0]);
        write_fragment(&mut output, b"IHDR", &ihdr);
        // Raw data per line: 1 filter byte (0) then the pixels.
        let bytes_line = self.width_value as usize * 4;
        let mut raw_value: Vec<u8> = Vec::with_capacity((bytes_line + 1) * self.height_value as usize);
        for line_value in 0..self.height_value as usize {
            raw_value.push(0);
            let start_data = line_value * bytes_line;
            raw_value.extend_from_slice(&self.pixels[start_data..start_data + bytes_line]);
        }
        // zlib: header 0x78 0x01 (32K window, lowest compression),
        // stored DEFLATE blocks, then Adler-32.
        let mut deflate: Vec<u8> = vec![0x78, 0x01];
        let mut rest = &raw_value[..];
        loop {
            let slice_value = rest.len().min(65535);
            let last_data = if rest.len() > slice_value { 0u8 } else { 1u8 };
            deflate.push(last_data); // BFINAL + byte alignment (type 00)
            deflate.extend_from_slice(&(slice_value as u16).to_le_bytes());
            deflate.extend_from_slice(&(!(slice_value as u16)).to_le_bytes());
            deflate.extend_from_slice(&rest[..slice_value]);
            rest = &rest[slice_value..];
            if last_data == 1 {
                break;
            }
        }
        deflate.extend_from_slice(&adler32(&raw_value).to_be_bytes());
        write_fragment(&mut output, b"IDAT", &deflate);
        write_fragment(&mut output, b"IEND", &[]);
        output
    }
}

/// Role: write a PNG chunk (length + type + data + CRC32).
/// CRC computed over `type || data` (standard PNG polynomial).
fn write_fragment(output: &mut Vec<u8>, type_fragment: &[u8; 4], data_value: &[u8]) {
    output.extend_from_slice(&(data_value.len() as u32).to_be_bytes());
    output.extend_from_slice(type_fragment);
    output.extend_from_slice(data_value);
    let mut crc_input: Vec<u8> = Vec::with_capacity(4 + data_value.len());
    crc_input.extend_from_slice(type_fragment);
    crc_input.extend_from_slice(data_value);
    output.extend_from_slice(&crc32_png(&crc_input).to_be_bytes());
}

/// Role: PNG CRC32 (polynomial 0xEDB88320, initial value 0xFFFFFFFF).
fn crc32_png(data_value: &[u8]) -> u32 {
    let mut crc: u32 = 0xFFFF_FFFF;
    for &byte in data_value {
        crc ^= byte as u32;
        for _ in 0..8 {
            crc = if crc & 1 != 0 {
                (crc >> 1) ^ 0xEDB8_8320
            } else {
                crc >> 1
            };
        }
    }
    !crc
}

/// Role: Adler-32 for the zlib wrapper of the DEFLATE stream.
fn adler32(data_value: &[u8]) -> u32 {
    const MOD: u32 = 65521;
    let (mut a, mut b): (u32, u32) = (1, 0);
    for &byte in data_value {
        a = (a + byte as u32) % MOD;
        b = (b + a) % MOD;
    }
    (b << 16) | a
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn png_signature_et_fragments() {
        let img = ImageRgba {
            width_value: 2,
            height_value: 1,
            pixels: vec![255, 0, 0, 255, 0, 255, 0, 255],
        };
        let png = img.to_png();
        assert_eq!(&png[0..8], &[137, 80, 78, 71, 13, 10, 26, 10]);
        // IHDR starts at offset 8: length 13, type "IHDR".
        assert_eq!(u32::from_be_bytes([png[8], png[9], png[10], png[11]]), 13);
        assert_eq!(&png[12..16], b"IHDR");
        // Last fragment: length 0, type "IEND".
        let n = png.len();
        assert_eq!(&png[n - 8..n - 4], b"IEND");
        assert_eq!(u32::from_be_bytes([png[n-12], png[n-11], png[n-10], png[n-9]]), 0);
    }

    #[test]
    fn crc32_known() {
        // PNG CRC32 of "IEND" alone is the known constant 0xAE426082.
        assert_eq!(crc32_png(b"IEND"), 0xAE42_6082);
    }
}
