//! Decoder of PSS video packets into a YUV420 image, then RGBA.
//!
//! Role: for a video packet (`conteneur::PacketVideo`), produce the
//! corresponding Luma/Chroma image by decoding the macroblock stream of the payload
//! exactly as the game's driver runs it on the IPU, but in pure
//! logic: no IPU registers, no DMA, no GS.
//!
//! Stream syntax per macroblock (measured, see working notes):
//! - intra image (`FUN_0015de90`, disassembled on 11/12): per macroblock,
//!   an MBAI code (VDEC sub-type 0, value ignored except the start code),
//!   then an intra BDEC command (`MBI=1`, `DCR=1` on the first macroblock
//!   only): 6 intra blocks: DC difference (tables B-12/B-13) and
//!   AC coefficients (tables B-14/B-15 in the MPEG-1 variant `tab0a`/`tab1a`,
//!   because the IVF bit of `IPU_CTRL` is 1), constant quantiser of the
//!   packet header (byte 9).
//! - interleaved image (`FUN_0015e1d0`, disassembled on 11/12): per
//!   macroblock, TWO MBAI reads: the first (at the end of the loop,
//!   `s0`) serves as dispatch and end of image (`s0 == 4`), the second
//!   (at the head of the body, loop on the escape value 35) is
//!   ignored except for this check; if `s0` is odd, 4 motion codes
//!   (VDEC sub-type 2, cumulative vector `h = c1+c3`, `v = c2+c4` per
//!   macroblock); then dispatch on `s0`: 1 = BDEC pattern (`MBI=0`,
//!   quantiser byte 10): pattern of coded blocks read by the BDEC
//!   (tables B-16/B-17 `CBP_7`/`CBP_9`), blocks in PCSX2's non-intra
//!   format (`get_non_intra_block`: tables `tab0`/`tab1`/`first`/`next`,
//!   non-intra matrix, no DC) added to the motion prediction
//!   copied into the image buffer; 2 = intra BDEC (`MBI=1`,
//!   quantiser byte 9, `DCR` on the first macroblock thus coded):
//!   6 absolute intra blocks; 3 = motion copy alone (no block);
//!   other value (>= 5, 34, 35) = macroblock skipped (nothing is drawn,
//!   the buffer keeps the previous image). The position of the drawn
//!   macroblock is the MBAI call counter (`s1 = s5`), not the sum of the
//!   increments: the MBAI value is not used as an increment in this driver.
//!   Validation (11/12, Python prototype in tests): packets 2
//!   and 5 of file 16240 decoded in full (1040 calls, second MBAI code
//!   always equal to 1, end at 78 and 15 bits from the end of the payload);
//!   packet 1 desynchronises at macroblock call 588 (block with two escapes): see the report.
//!
//! Inputs/outputs: `decode_image` takes a packet and the reference images
//! before/after (in file order) and returns an `ImageYuv`.
//! Origin of the constants: VLC tables `tables.rs`; quantisation matrices read
//! from the game's ELF (intra at `0x30dcf0`, non-intra
//! at `0x30dd30`, raster order: the driver permutes them into zigzag via
//! `FUN_0015f140` before loading them into the IPU with `SETIQ`);
//! colour conversion formula: the one documented for the IPU hardware
//! in PCSX2's `yuv2rgb_reference` (BT.601, Y bias of 16).

use crate::bitstream::ReaderBits;
use std::sync::Arc;
use crate::container::{PacketVideo, TypeImage};
use crate::tables::*;

/// Game's intra quantisation matrix (ELF `0x30dcf0`, raster order).
pub static INTRA_MATRIX: [i32; 64] = [
    8, 16, 19, 22, 26, 27, 29, 34, 16, 16, 22, 24, 27, 29, 34, 37, 19, 22, 26, 27, 29, 34, 34,
    38, 22, 22, 26, 27, 29, 34, 37, 40, 22, 26, 27, 29, 32, 35, 40, 48, 26, 27, 29, 32, 35, 40,
    48, 58, 26, 27, 29, 34, 38, 46, 56, 69, 27, 29, 35, 38, 46, 56, 69, 83,
];
/// Game's non-intra quantisation matrix (ELF `0x30dd30`).
pub static MATRIX_NON_INTRA: [i32; 64] = [
    16, 17, 18, 19, 20, 21, 22, 23, 17, 18, 19, 20, 21, 22, 23, 24, 18, 19, 20, 21, 22, 23, 24,
    25, 19, 20, 21, 22, 23, 24, 26, 27, 20, 21, 22, 23, 25, 26, 27, 28, 21, 22, 23, 24, 26, 27,
    28, 30, 22, 23, 24, 26, 27, 28, 30, 31, 23, 24, 25, 27, 28, 30, 31, 33,
];
/// Normal zigzag scan (ELF `0x30dd70`, table B-13 of the standard).
pub static SWEEP_ZIGZAG: [usize; 64] = [
    0, 1, 8, 16, 9, 2, 3, 10, 17, 24, 32, 25, 18, 11, 4, 5, 12, 19, 26, 33, 40, 48, 41, 34, 27,
    20, 13, 6, 7, 14, 21, 28, 35, 42, 49, 56, 57, 50, 43, 36, 29, 22, 15, 23, 30, 37, 44, 51, 58,
    59, 52, 45, 38, 31, 39, 46, 53, 60, 61, 54, 47, 55, 62, 63,
];

/// Decoding error with position in the stream (macroblock + bit).
#[derive(Clone, Debug)]
pub struct ErrorDecoding {
    /// Readable message (faulty branch of the parser).
    pub message: String,
    /// Index of the current image macroblock (`None` before the first).
    pub macroblock: Option<usize>,
    /// Bit position in the payload.
    pub bit: usize,
}

impl std::fmt::Display for ErrorDecoding {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "FMV decoding: {} (macroblock {:?}, bit {})",
            self.message, self.macroblock, self.bit
        )
    }
}
impl std::error::Error for ErrorDecoding {}

fn error_value(message: &str, macroblock: Option<usize>, reader: &ReaderBits) -> ErrorDecoding {
    ErrorDecoding {
        message: message.to_string(),
        macroblock,
        bit: reader.position,
    }
}

/// Decoded YUV420 image (separate planes, no hidden subsampling).
#[derive(Clone, Debug)]
pub struct ImageYuv {
    pub width_value: u32,
    pub height_value: u32,
    /// Luma plane, `width * height` bytes.
    pub y: Vec<u8>,
    /// Cb chroma plane, `(width/2) * (height/2)` bytes.
    pub cb: Vec<u8>,
    /// Cr chroma plane, same dimensions as Cb.
    pub cr: Vec<u8>,
}

impl ImageYuv {
    /// Role: create a black YUV420 image of the given dimensions.
    fn new_data(width_value: u32, height_value: u32) -> Self {
        ImageYuv {
            width_value,
            height_value,
            y: vec![0; (width_value * height_value) as usize],
            cb: vec![0; ((width_value / 2) * (height_value / 2)) as usize],
            cr: vec![0; ((width_value / 2) * (height_value / 2)) as usize],
        }
    }

    /// Role: convert the image to opaque RGBA8 with the exact IPU hardware
    /// formula of PCSX2 (`yuv2rgb_reference`, `yuv2rgb.cpp` l.13-42: "the precise documented integer method used by the hardware",
    /// BT.601 studio range): `lum = IPU_Y_COEFF * max(0, Y-IPU_Y_BIAS) >> 6`,
    /// `rcr = IPU_RCR_COEFF * (Cr-128) >> 6`, etc., then
    /// `(lum + component + 1) >> 1` clamped to `[0,255]`.
    /// Inputs: `&self`. Outputs: `ImageRgba` of the same dimensions.
    /// Origin: constants `IPU_Y_BIAS=16`, `IPU_C_BIAS=128`,
    /// `IPU_Y_COEFF=0x95`, `IPU_GCR_COEFF=-0x68`, `IPU_GCB_COEFF=-0x32`,
    /// `IPU_RCR_COEFF=0xcc`, `IPU_BCB_COEFF=0x102` (read on 11/12
    /// in tests).
    /// The game's driver does request a CSC (`FUN_0015f028` after the
    /// BDEC); alpha set to 255 for an opaque PNG (PCSX2 sets 0x80 then
    /// thresholds according to DTE/OFM in `ipuCSC`).
    pub fn to_rgba(&self) -> crate::ImageRgba {
        const IPU_Y_BIAS: i32 = 16;
        const IPU_C_BIAS: i32 = 128;
        const IPU_Y_COEFF: i32 = 0x95;
        const IPU_RCR_COEFF: i32 = 0xcc;
        const IPU_GCR_COEFF: i32 = -0x68;
        const IPU_GCB_COEFF: i32 = -0x32;
        const IPU_BCB_COEFF: i32 = 0x102;
        let (w, h) = (self.width_value as usize, self.height_value as usize);
        let mut rgba = vec![0u8; w * h * 4];
        for line_value in 0..h {
            for column in 0..w {
                let lum =
                    (IPU_Y_COEFF * (self.y[line_value * w + column] as i32 - IPU_Y_BIAS).max(0)) >> 6;
                let cb =
                    self.cb[(line_value / 2) * (w / 2) + column / 2] as i32 - IPU_C_BIAS;
                let cr =
                    self.cr[(line_value / 2) * (w / 2) + column / 2] as i32 - IPU_C_BIAS;
                let rcr = (IPU_RCR_COEFF * cr) >> 6;
                let gcr = (IPU_GCR_COEFF * cr) >> 6;
                let gcb = (IPU_GCB_COEFF * cb) >> 6;
                let bcb = (IPU_BCB_COEFF * cb) >> 6;
                let i = (line_value * w + column) * 4;
                rgba[i] = ((lum + rcr + 1) >> 1).clamp(0, 255) as u8;
                rgba[i + 1] = ((lum + gcr + gcb + 1) >> 1).clamp(0, 255) as u8;
                rgba[i + 2] = ((lum + bcb + 1) >> 1).clamp(0, 255) as u8;
                rgba[i + 3] = 255;
            }
        }
        crate::ImageRgba {
            width_value: self.width_value,
            height_value: self.height_value,
            pixels: rgba,
        }
    }
}

// ---------------------------------------------------------------------------
// Access to the tables (flattened entries in tables.rs)
// ---------------------------------------------------------------------------

fn pair(table: &[u8], idx: usize) -> (i32, i32) {
    (table[idx * 2] as i32, table[idx * 2 + 1] as i32)
}
fn triplet(table: &[u8], idx: usize) -> (i32, i32, i32) {
    (
        table[idx * 3] as i32,
        table[idx * 3 + 1] as i32,
        table[idx * 3 + 2] as i32,
    )
}

/// Role: read the full macroblock address increment (MBAI), following
/// the escapes like PCSX2's IDEC loop: an escape code adds 33 then a new MBAI
/// is read, a stuffing code is skipped.
/// Inputs: bit reader. Outputs: total increment (>= 1) or error.
/// Origin: `get_macroblock_address_increment` + the `case 3` loop of
/// `mpeg2sliceIDEC` in `IPU_MultiISA.cpp`.
fn read_mbai(
    reader: &mut ReaderBits,
    macroblock: Option<usize>,
) -> Result<i32, ErrorDecoding> {
    let mut total: i32 = 0;
    loop {
        let code16 = reader.peek(16);
        let (mba, len) = if code16 >= 4096 {
            let idx = reader.peek(5) as usize;
            if idx < 2 || idx - 2 >= MBA5.len() / 2 {
                return Err(error_value("MBAI5 out of table", macroblock, reader));
            }
            pair(MBA5, idx - 2)
        } else if code16 >= 768 {
            let idx = reader.peek(11) as usize;
            if idx < 24 || idx - 24 >= MBA11.len() / 2 {
                return Err(error_value("MBAI11 out of table", macroblock, reader));
            }
            pair(MBA11, idx - 24)
        } else {
            match reader.peek(11) {
                8 => {
                    // macroblock_escape: +33 then resume.
                    reader.advance_value(11);
                    total += 33;
                    continue;
                }
                15 => {
                    // macroblock_stuffing: skip, resume.
                    reader.advance_value(11);
                    continue;
                }
                _ => {
                    return Err(error_value(
                        "invalid MBAI code",
                        macroblock,
                        reader,
                    ))
                }
            }
        };
        reader.advance_value(len as u32);
        total += mba + 1;
        return Ok(total);
    }
}

/// Role: read the luma DC difference of an intra block.
/// Inputs: reader. Outputs: signed difference to add to the predictor.
/// Origin: PCSX2's `get_luma_dc_dct_diff` (tables B-12, two ranges).
fn diff_dc_luma(reader: &mut ReaderBits) -> i32 {
    let code = reader.peek(5);
    let (size_value, length_value) = if code < 31 {
        pair(LUM0, code as usize)
    } else {
        let idx = reader.peek(9).saturating_sub(0x1f0) as usize;
        if idx >= LUM1.len() / 2 {
            // Invalid code: consume no further bit (the parser will fail
            // further on with a usable position).
            return 0;
        }
        pair(LUM1, idx)
    };
    reader.advance_value(length_value as u32);
    value_diff_dc(reader, size_value)
}

/// Role: read the chroma DC difference of an intra block.
/// Origin: PCSX2's `get_chroma_dc_dct_diff` (tables B-13).
fn diff_dc_chroma(reader: &mut ReaderBits) -> i32 {
    let code = reader.peek(5);
    let (size_value, length_value) = if code < 31 {
        pair(CHR0, code as usize)
    } else {
        let idx = reader.peek(10).saturating_sub(0x3e0) as usize;
        if idx >= CHR1.len() / 2 {
            return 0;
        }
        pair(CHR1, idx)
    };
    reader.advance_value(length_value as u32);
    value_diff_dc(reader, size_value)
}

/// Role: read the DC difference bits after the size code and
/// convert them (shifted binary: sign bit at 0 => negative value).
/// Origin: PCSX2's `get_luma_dc_dct_diff`, end of function.
fn value_diff_dc(reader: &mut ReaderBits, size_value: i32) -> i32 {
    if size_value == 0 {
        return 0;
    }
    let v = reader.get(size_value as u32) as i32;
    if (v & (1 << (size_value - 1))) == 0 {
        v - ((1 << size_value) - 1)
    } else {
        v
    }
}

/// Role: saturate a dequantised coefficient to the IPU hardware range.
/// Origin: PCSX2's `SATURATE` macro (`[-2048, 2047]`).
fn saturate(value: i32) -> i32 {
    if value >= 2048 {
        2047
    } else if value < -2048 {
        -2048
    } else {
        value
    }
}

/// Role: select the AC coefficient table entry for an intra block,
/// according to the `peek16` ranges of PCSX2's `get_intra_block` with
/// `intra_vlc_format = 1` and `mpeg1 = false`: codes >= 1024 go
/// through `tab0a` (MPEG-1 variant), those >= 512 through `tab1a`, then the common
/// tables `tab2`..`tab6`. Codes < 16: end of block without consumption
/// (start of the start code detected by the hardware).
/// Inputs: `peek16` value. Outputs: `(run, level, length)`.
fn coeff_intra(peek16: u32) -> Option<(i32, i32, i32)> {
    if peek16 >= 1024 {
        let idx = (peek16 >> 8) as usize - 4;
        if idx < DCT_TAB0A_COUNT {
            Some(triplet(DCT_TAB0A, idx))
        } else {
            None
        }
    } else if peek16 >= 512 {
        let idx = (peek16 >> 6) as usize - 8;
        if idx < DCT_TAB1A_COUNT {
            Some(triplet(DCT_TAB1A, idx))
        } else {
            None
        }
    } else if peek16 >= 256 {
        Some(triplet(DCT_TAB2, (peek16 >> 4) as usize - 16))
    } else if peek16 >= 128 {
        Some(triplet(DCT_TAB3, (peek16 >> 3) as usize - 16))
    } else if peek16 >= 64 {
        Some(triplet(DCT_TAB4, (peek16 >> 2) as usize - 16))
    } else if peek16 >= 32 {
        Some(triplet(DCT_TAB5, (peek16 >> 1) as usize - 16))
    } else if peek16 >= 16 {
        Some(triplet(DCT_TAB6, peek16 as usize - 16))
    } else {
        None
    }
}

/// Role: decode the AC coefficients of an intra block (after the DC),
/// dequantise and place them in `block_value` (raster order, zigzag scan).
/// Inputs: reader, destination block, quantisation scale.
/// Outputs: `Ok` when the block is finished (EOB, index overrun
/// or code < 16), error if a table is indexed out of bounds.
/// Origin: PCSX2's `get_intra_block` (case `mpeg1 = false`): dequantised level
/// `(level * qscale * matrix) >> 4`, sign from the next bit
/// (`sign == 1` => negation), IPU saturation. Escape
/// (`run == 65`): run on 6 bits then signed level on 12 bits.
fn block_intra_ac(
    reader: &mut ReaderBits,
    block_value: &mut [i32; 64],
    qscale: i32,
    macroblock: Option<usize>,
) -> Result<(), ErrorDecoding> {
    let mut i: i32 = 1;
    loop {
        let peek16 = reader.peek(16);
        let Some((run, level, length_value)) = coeff_intra(peek16) else {
            return Ok(()); // code < 16 or outside the low table: end of block
        };
        reader.advance_value(length_value as u32);
        if run == 64 {
            return Ok(()); // end of block
        }
        if run == 65 {
            // Escape: run coded on 6 bits.
            i += reader.get(6) as i32;
            if i >= 64 {
                return Ok(());
            }
            let level_value = reader.sbits(12);
            // Division truncated towards zero (ISO 13818-2, 7.4.2.3).
            let val = saturate(level_value * qscale * INTRA_MATRIX[SWEEP_ZIGZAG[i as usize]] / 16);
            block_value[SWEEP_ZIGZAG[i as usize]] = val;
        } else {
            i += run;
            if i >= 64 {
                return Ok(());
            }
            let val_raw = (level * qscale * INTRA_MATRIX[SWEEP_ZIGZAG[i as usize]]) >> 4;
            let bit_sign = reader.peek(1) as i32;
            reader.advance_value(1);
            let val = if bit_sign == 1 { -val_raw } else { val_raw };
            block_value[SWEEP_ZIGZAG[i as usize]] = saturate(val);
        }
        // `run` only counts the zeros: the placed coefficient also takes its position.
        i += 1;
        let _ = macroblock;
    }
}

/// Role: decode a complete intra block (DC + AC) and compute its pixels
/// by IDCT, adding them to the designated prediction (0 for an I image:
/// the predicted DC already carries the level bias of 128).
/// Inputs: reader, plane DC predictor (updated), quantisation scale, DC precision (`IDP`), `est_chroma` for the DC table.
/// Outputs: block of 64 dequantised coefficients ready for the IDCT;
/// the caller applies the IDCT (separated to be reused in interleaved).
/// Origin: PCSX2's `slice_intra_DCT` (`DCTblock[0] = pred << (3-IDP)`).
fn block_intra_coeffs(
    reader: &mut ReaderBits,
    pred_dc: &mut i32,
    qscale: i32,
    idp: u32,
    est_chroma: bool,
    macroblock: Option<usize>,
) -> Result<[i32; 64], ErrorDecoding> {
    let mut block_value = [0i32; 64];
    let diff = if est_chroma {
        diff_dc_chroma(reader)
    } else {
        diff_dc_luma(reader)
    };
    *pred_dc += diff;
    block_value[0] = *pred_dc << (3 - idp as i32);
    block_intra_ac(reader, &mut block_value, qscale, macroblock)?;
    control_parity(&mut block_value);
    Ok(block_value)
}

/// Role: separable floating-point 8x8 IDCT (IEEE 1180 / MPEG-2 definition:
/// `(1/4) * sum` with factors `C(0) = 1/sqrt(2)`), rounded to an integer.
/// Inputs: dequantised coefficients in raster order.
/// Outputs: 64 signed pixels (no bias: the intra DC carries 1024 for
/// a median grey, i.e. 128 after IDCT).
/// Origin: normative definition of the MPEG-2 IDCT. Speed: same floating-point operations, in the same
/// order, as the naive form (identical result to the bit); cosine table computed once,
/// per-row loops vectorisable, zero rows and columns skipped, DC-only block handled apart.
fn idct8x8(coeffs: &[i32; 64]) -> [i32; 64] {
    let cos = &*COSINUS;
    let cu = |u: usize| if u == 0 { std::f64::consts::FRAC_1_SQRT_2 } else { 1.0 };
    if coeffs[1..].iter().all(|&c| c == 0) {
        let column = cu(0) * coeffs[0] as f64 * cos[0][0] * 0.5;
        return [round_off(cu(0) * column * cos[0][0] * 0.5); 64];
    }
    // First pass: tmp[y][x], one term per non-zero vertical frequency.
    let mut tmp = [[0.0f64; 8]; 8];
    for u in 0..8 {
        let line_value = &coeffs[u * 8..u * 8 + 8];
        if line_value.iter().all(|&c| c == 0) {
            continue;
        }
        let term: [f64; 8] = std::array::from_fn(|x| cu(u) * line_value[x] as f64);
        for y in 0..8 {
            for x in 0..8 {
                tmp[y][x] += term[x] * cos[u][y];
            }
        }
    }
    let mut output = [0i32; 64];
    for y in 0..8 {
        let mut sum_value = [0.0f64; 8];
        for u in 0..8 {
            let term = cu(u) * (tmp[y][u] * 0.5);
            if term == 0.0 {
                continue;
            }
            for x in 0..8 {
                sum_value[x] += term * cos[u][x];
            }
        }
        for x in 0..8 {
            output[y * 8 + x] = round_off(sum_value[x] * 0.5);
        }
    }
    output
}

/// cos((2x+1)*u*pi/16), indices [u][x].
static COSINUS: std::sync::LazyLock<[[f64; 8]; 8]> = std::sync::LazyLock::new(|| {
    std::array::from_fn(|u| std::array::from_fn(|x| ((2 * x + 1) as f64 * u as f64 * std::f64::consts::PI / 16.0).cos()))
});

/// `f64::round` (half away from zero) without a call to the maths library.
#[inline]
fn round_off(t: f64) -> i32 {
    let integer = t as i32;
    let rest = t - integer as f64;
    integer + (rest >= 0.5) as i32 - (rest <= -0.5) as i32
}

/// Role: write an 8x8 block of pixels into a YUV plane (with the level offset
/// already included in the coefficients for intra; for the interleaved
/// residual, the caller adds it to the prediction before the call).
/// Inputs: plane, plane width, origin (x,y) of the block, signed pixels.
fn write_block(plan: &mut [u8], plan_width: usize, x0: usize, y0: usize, pixels: &[i32; 64]) {
    for line_value in 0..8usize {
        for column in 0..8usize {
            let x = x0 + column;
            let y = y0 + line_value;
            if x < plan_width && y * plan_width + x < plan.len() {
                plan[y * plan_width + x] = pixels[line_value * 8 + column].clamp(0, 255) as u8;
            }
        }
    }
}

/// Role: read an MPEG-2 motion code (tables B-6) and return its signed
/// delta (0 if the first bit is 1, no sign bit consumed).
/// Inputs: reader. Outputs: signed integer delta.
/// Origin: case 2 (Motion Code) of PCSX2's `ipuVDEC`: selection
/// `MV_4`/`MV_10` on the 16 head bits, then 1 sign bit.
fn read_code_movement(reader: &mut ReaderBits) -> i32 {
    let code = reader.peek(16);
    if code & 0x8000 != 0 {
        reader.advance_value(1);
        return 0;
    }
    let (delta_tab, length_value) = if (code & 0xf000) != 0 || (code & 0xfc00) == 0x0c00 {
        let idx = reader.peek(4) as usize;
        if idx >= MV4.len() / 2 {
            // Should not happen (the head bit was already tested at 0).
            (0, 0)
        } else {
            pair(MV4, idx)
        }
    } else {
        let idx = reader.peek(10) as usize;
        if idx >= MV10.len() / 2 {
            (0, 0)
        } else {
            pair(MV10, idx)
        }
    };
    reader.advance_value(length_value as u32);
    let sign = reader.peek(1) as i32;
    reader.advance_value(1);
    let delta = delta_tab + 1;
    if sign == 1 {
        -delta
    } else {
        delta
    }
}

/// Role: read the coded block pattern (CBP) of an interleaved macroblock.
/// Inputs: reader. Outputs: 6-bit pattern (bit 0x20 = first block).
/// Origin: non-intra branch of PCSX2's `mpeg2_slice` (`CBP_7` if the
/// 16 head bits >= 0x2000, otherwise `CBP_9`).
fn read_pattern_blocks(reader: &mut ReaderBits) -> i32 {
    let code = reader.peek(16);
    let (pattern, length_value) = if code >= 0x2000 {
        let idx = reader.peek(7).saturating_sub(16) as usize;
        if idx >= CBP7.len() / 2 {
            (0, 0)
        } else {
            pair(CBP7, idx)
        }
    } else {
        let idx = reader.peek(9) as usize;
        if idx >= CBP9.len() / 2 {
            (0, 0)
        } else {
            pair(CBP9, idx)
        }
    };
    reader.advance_value(length_value as u32);
    pattern
}

/// Role: read ONE MBAI code of the interleaved driver and return the low value
/// given back by the IPU (`DATA & 0xffff`), without escape loop:
/// normal increment (`mba+1`), 35 for the escape code
/// (+33 macroblocks), 34 for the stuffing code (MPEG-1).
/// Inputs: reader, current macroblock (for the error). Outputs:
/// value 1..=35, or a positioned error if the code is invalid.
/// Origin: PCSX2's `get_macroblock_address_increment` (`IPU_MultiISA.cpp` l.507-538:
/// escape `0xb0023`, stuffing `0xb0022`); the driver `FUN_0015e1d0` compares this value to 35
/// (loop on the second code), to 4 (end of image on the first) and
/// dispatches on 1/2/3.
fn read_mbai_unique(
    reader: &mut ReaderBits,
    macroblock: Option<usize>,
) -> Result<i32, ErrorDecoding> {
    let code16 = reader.peek(16);
    if code16 >= 4096 {
        let idx = reader.peek(5) as usize;
        if idx < 2 || idx - 2 >= MBA5.len() / 2 {
            return Err(error_value("MBAI5 out of table", macroblock, reader));
        }
        let (mba, len) = pair(MBA5, idx - 2);
        reader.advance_value(len as u32);
        Ok(mba + 1)
    } else if code16 >= 768 {
        let idx = reader.peek(11) as usize;
        if idx < 24 || idx - 24 >= MBA11.len() / 2 {
            return Err(error_value("MBAI11 out of table", macroblock, reader));
        }
        let (mba, len) = pair(MBA11, idx - 24);
        reader.advance_value(len as u32);
        Ok(mba + 1)
    } else {
        match reader.peek(11) {
            8 => {
                reader.advance_value(11);
                Ok(35)
            }
            15 => {
                reader.advance_value(11);
                Ok(34)
            }
            _ => Err(error_value("invalid MBAI code", macroblock, reader)),
        }
    }
}

/// Role: select the AC table entry of a non-intra block.
/// Inputs: `peek16`, `first_value` (true for the first coefficient of the
/// block: `first` table, otherwise `next`). Outputs: `(run, level,
/// length)`, or `None` if the code is end of block (< 16).
/// Origin: PCSX2's `get_non_intra_block` (branches `code >= 16384`
/// `first`/`next`, then `tab0`, `tab1`, `tab2`..`tab6`).
fn coeff_non_intra(peek16: u32, first_value: bool) -> Option<(i32, i32, i32)> {
    if peek16 >= 16384 {
        let idx = (peek16 >> 12) as usize - 4;
        if first_value {
            if idx < DCT_FIRST_COUNT {
                Some(triplet(DCT_FIRST, idx))
            } else {
                None
            }
        } else if idx < DCT_NEXT_COUNT {
            Some(triplet(DCT_NEXT, idx))
        } else {
            None
        }
    } else if peek16 >= 1024 {
        let idx = (peek16 >> 8) as usize - 4;
        if idx < DCT_TAB0_COUNT {
            Some(triplet(DCT_TAB0, idx))
        } else {
            None
        }
    } else if peek16 >= 512 {
        let idx = (peek16 >> 6) as usize - 8;
        if idx < DCT_TAB1_COUNT {
            Some(triplet(DCT_TAB1, idx))
        } else {
            None
        }
    } else if peek16 >= 256 {
        Some(triplet(DCT_TAB2, (peek16 >> 4) as usize - 16))
    } else if peek16 >= 128 {
        Some(triplet(DCT_TAB3, (peek16 >> 3) as usize - 16))
    } else if peek16 >= 64 {
        Some(triplet(DCT_TAB4, (peek16 >> 2) as usize - 16))
    } else if peek16 >= 32 {
        Some(triplet(DCT_TAB5, (peek16 >> 1) as usize - 16))
    } else if peek16 >= 16 {
        Some(triplet(DCT_TAB6, peek16 as usize - 16))
    } else {
        None
    }
}

/// Role: decode the AC coefficients of a non-intra block (residual of
/// an interleaved image in BDEC pattern mode) and dequantise them
/// into `block_value` (raster order, zigzag scan). No DC: the block starts
/// directly with the AC coefficients.
/// Inputs: reader, destination block, quantisation scale
/// (`packet byte 10 << 1`, QSC field of the pattern BDEC).
/// Outputs: block of 64 coefficients ready for the IDCT (residual centred
/// on zero, to add to the prediction).
/// Origin: PCSX2's `get_non_intra_block` (`mpeg1 = false`): dequantisation
/// `((2*level+1) * qscale * non_intra_matrix) >> 5`, sign bit following the code (1 = negation),
/// IPU saturation [-2048, 2047]; escape: run on 6 bits then signed level on
/// 12 bits with PCSX2's formula
/// `((2*(SBITS(12)+SBITS(1))+1) * qscale * matrix) >> 5`
/// (12 bits consumed, `SBITS` = read without advancing).
/// Bound: if the index exceeds 63 after adding the run, the block
/// ends without reading the level/sign (PCSX2 behaviour).
fn block_non_intra_coeffs(reader: &mut ReaderBits, qscale: i32, macroblock: Option<usize>) -> Result<[i32; 64], ErrorDecoding> {
    let mut block_value = block_non_intra_raw(reader, qscale, macroblock)?;
    control_parity(&mut block_value);
    Ok(block_value)
}

fn block_non_intra_raw(
    reader: &mut ReaderBits,
    qscale: i32,
    macroblock: Option<usize>,
) -> Result<[i32; 64], ErrorDecoding> {
    let mut block_value = [0i32; 64];
    // Index of the coefficient to place after adding the run of the current code
    // (semantics of the PCSX2 loop: `i += run`, placement, `i++`).
    let mut index: i32 = 0;
    loop {
        let peek16 = reader.peek(16);
        let Some((run, level, length_value)) = coeff_non_intra(peek16, index == 0) else {
            return Ok(block_value);
        };
        reader.advance_value(length_value as u32);
        if run == 64 {
            return Ok(block_value);
        }
        if run == 65 {
            // Escape: run on 6 bits, signed level on 12 bits.
            index += reader.get(6) as i32;
            if index >= 64 {
                return Ok(block_value);
            }
            let level12_raw = reader.peek(12) as i32;
            let level12 = if level12_raw & 0x800 != 0 {
                level12_raw - 4096
            } else {
                level12_raw
            };
            let bit_sign_lu = if reader.peek(1) == 1 { -1 } else { 0 };
            reader.advance_value(12);
            let quant = MATRIX_NON_INTRA[SWEEP_ZIGZAG[index as usize]];
            let val = (2 * (level12 + bit_sign_lu) + 1) * qscale * quant / 32;
            block_value[SWEEP_ZIGZAG[index as usize]] = saturate(val);
        } else {
            index += run;
            if index >= 64 {
                return Ok(block_value);
            }
            let quant = MATRIX_NON_INTRA[SWEEP_ZIGZAG[index as usize]];
            let val_raw = ((2 * level + 1) * qscale * quant) >> 5;
            let bit_sign = reader.peek(1) as i32;
            reader.advance_value(1);
            let val = if bit_sign == 1 { -val_raw } else { val_raw };
            block_value[SWEEP_ZIGZAG[index as usize]] = saturate(val);
        }
        index += 1;
        let _ = macroblock;
    }
}

/// MPEG-2 parity control (ISO 13818-2, 7.4.4): sum of the coefficients, made odd by the last one.
fn control_parity(block_value: &mut [i32; 64]) {
    if block_value.iter().fold(0, |p, &c| p ^ c) & 1 == 0 {
        block_value[63] ^= 1;
    }
}

/// End-of-decoding statistics of an image (validation by stream synchronisation).
#[derive(Clone, Debug, Default)]
pub struct StatsDecoding {
    /// Number of macroblocks processed (for an interleaved image, also the raster position).
    pub macroblocks_processed: usize,
    /// Interleaved images: number of second MBAI codes equal to 1 (all the macroblocks valid).
    pub seconds_codes_mbai_un: usize,
    /// Bit position of the reader at the end of decoding.
    pub bit_final: usize,
    /// True if the end was marked by the driver's end code (first MBAI equal to 4).
    pub eos_ia4: bool,
}

/// Decoder of a video, packet after packet. The game keeps two buffers: the displayed image (a skipped macroblock
/// keeps it) and the last intra image, the only motion reference of the interleaved images
/// (`MovieViewer_IntraDecode` is the only one to write this buffer, `movie_str.c` of the decompilation).
#[derive(Default)]
pub struct Decoder {
    shown_data: Option<Arc<ImageYuv>>,
    intra: Option<Arc<ImageYuv>>,
}

impl Decoder {
    /// Next image. If the packet is unreadable, the buffers stay unchanged.
    pub fn decode(&mut self, packet: &PacketVideo) -> Result<Arc<ImageYuv>, ErrorDecoding> {
        let image = Arc::new(decode_image(packet, self.shown_data.as_deref(), self.intra.as_deref())?);
        if packet.type_image == TypeImage::Intra {
            self.intra = Some(image.clone());
        }
        self.shown_data = Some(image.clone());
        Ok(image)
    }

    /// Last image decoded successfully.
    pub fn shown_data(&self) -> Option<&Arc<ImageYuv>> {
        self.shown_data.as_ref()
    }
}

/// Role: decode an image from its packet. `shown_data` = previous image, `intra` = last intra image
/// (ignored for an intra packet). See `Decoder` for the chaining.
pub fn decode_image(packet: &PacketVideo, shown_data: Option<&ImageYuv>, intra: Option<&ImageYuv>) -> Result<ImageYuv, ErrorDecoding> {
    Ok(decode_image_with_stats(packet, shown_data, intra)?.0)
}

/// Like `decode_image`, with the end-of-stream statistics.
pub fn decode_image_with_stats(
    packet: &PacketVideo,
    shown_data: Option<&ImageYuv>,
    intra: Option<&ImageYuv>,
) -> Result<(ImageYuv, StatsDecoding), ErrorDecoding> {
    let (width_value, height_value) = (packet.width_value, packet.height_value);
    let dimensions_wrong = |message: String| ErrorDecoding { message, macroblock: None, bit: 0 };
    if width_value == 0 || height_value == 0 || width_value % 16 != 0 || height_value % 16 != 0 {
        return Err(dimensions_wrong(format!("dimensions invalides {width_value}x{height_value}")));
    }
    let same_size = |i: &&ImageYuv| i.width_value == width_value && i.height_value == height_value;
    match packet.type_image {
        TypeImage::Intra => decode_intra(packet),
        TypeImage::Interleaved => decode_interleaved(packet, shown_data.filter(same_size), intra.filter(same_size)),
        TypeImage::Unknown(t) => Err(dimensions_wrong(format!("unknown frame type ({t})"))),
    }
}

/// Image of a film played from memory (`MovieMemDecodeLoop`, `movie_str.c`): an IDEC command of the IPU.
/// Unlike the cutscene packets, each macroblock carries its type (`1` intra, `01` intra with a new
/// scale on 5 bits), the MBAI increment comes AFTER the blocks, and a start code ends the image
/// (`mpeg2sliceIDEC`, PCSX2). The game's command sets the starting scale to 1, with no DCT type per macroblock;
/// `IPU_CTRL` = header of the film | IVF | I image: same AC tables as the cutscenes.
/// The macroblocks come out line by line (checked on the image for the films of the disc).
pub fn decode_idec(data_value: &[u8], width_value: u32, height_value: u32, idp: u32) -> Result<ImageYuv, ErrorDecoding> {
    let mut reader = ReaderBits::new_value(data_value);
    if width_value == 0 || height_value == 0 || width_value % 16 != 0 || height_value % 16 != 0 || idp > 2 {
        return Err(error_value("movie: invalid dimensions or precision", None, &reader));
    }
    let mut image = ImageYuv::new_data(width_value, height_value);
    let columns = (width_value / 16) as usize;
    let mb_count = columns * (height_value / 16) as usize;
    let mut pred_dc = [128i32 << idp; 3];
    let mut scale_value = 2;
    let mut mb = 0usize;
    while mb < mb_count {
        match reader.peek(2) {
            2 | 3 => reader.advance_value(1),
            1 => {
                reader.advance_value(2);
                scale_value = (reader.get(5) as i32) << 1;
            }
            _ => return Err(error_value("movie: macroblock type", Some(mb), &reader)),
        }
        macroblock_intra(&mut reader, &mut pred_dc, scale_value, idp, &mut image, mb % columns, mb / columns, mb)?;
        mb += 1;
        if mb >= mb_count || reader.peek(11) == 0 {
            break;
        }
        let increment = read_mbai(&mut reader, Some(mb))? as usize;
        if increment > 1 {
            pred_dc = [128i32 << idp; 3];
            mb += increment - 1;
        }
    }
    if mb < mb_count {
        return Err(error_value("movie: incomplete frame", Some(mb), &reader));
    }
    Ok(image)
}

/// Six intra blocks of a macroblock (Y0 Y1 Y2 Y3 Cb Cr), written as they are into the image.
fn macroblock_intra(
    reader: &mut ReaderBits,
    pred_dc: &mut [i32; 3],
    qscale: i32,
    idp: u32,
    image: &mut ImageYuv,
    mb_x: usize,
    mb_y: usize,
    mb: usize,
) -> Result<(), ErrorDecoding> {
    let width_value = image.width_value as usize;
    for (ox, oy) in [(0, 0), (8, 0), (0, 8), (8, 8)] {
        let coeffs = block_intra_coeffs(reader, &mut pred_dc[0], qscale, idp, false, Some(mb))?;
        write_block(&mut image.y, width_value, mb_x * 16 + ox, mb_y * 16 + oy, &idct8x8(&coeffs));
    }
    for (plan, pred) in [(&mut image.cb, 1), (&mut image.cr, 2)] {
        let coeffs = block_intra_coeffs(reader, &mut pred_dc[pred], qscale, idp, true, Some(mb))?;
        write_block(plan, width_value / 2, mb_x * 8, mb_y * 8, &idct8x8(&coeffs));
    }
    Ok(())
}

/// Intra image (`FUN_0015de90`, `MovieViewer_IntraDecode`): one MBAI code then an intra macroblock, DC
/// predictors reset to zero at the first.
fn decode_intra(packet: &PacketVideo) -> Result<(ImageYuv, StatsDecoding), ErrorDecoding> {
    let mut image = ImageYuv::new_data(packet.width_value, packet.height_value);
    let count_mb_x = (packet.width_value / 16) as usize;
    let mb_count = count_mb_x * (packet.height_value / 16) as usize;
    let idp = packet.precision_dc();
    let qscale = packet.quantification_scale();
    let mut reader = ReaderBits::new_value(&packet.payload);
    let mut pred_dc = [128i32 << idp; 3];
    let mut stats = StatsDecoding::default();
    let mut next_value = 0usize;
    while next_value < mb_count {
        let increment = read_mbai(&mut reader, Some(next_value))?;
        let mb = next_value + increment as usize - 1;
        if mb >= mb_count {
            break;
        }
        macroblock_intra(&mut reader, &mut pred_dc, qscale, idp, &mut image, mb % count_mb_x, mb / count_mb_x, mb)?;
        next_value = mb + 1;
        stats.macroblocks_processed += 1;
    }
    stats.bit_final = reader.position;
    Ok((image, stats))
}

/// Prediction of an `n` x `n` block taken at (`x0`, `y0`) in the reference; `outside` outside the image
/// (`IpuLoadMacroblock` replaces the macroblocks outside the field with black).
fn predicted_block(reference: Option<&[u8]>, width_value: usize, x0: i32, y0: i32, n: usize, outside: u8, output: &mut [u8; 256]) {
    let Some(plan) = reference else {
        output.fill(outside);
        return;
    };
    let height_value = plan.len() / width_value;
    for dy in 0..n {
        let line_value = &mut output[dy * n..dy * n + n];
        let y = y0 + dy as i32;
        if y < 0 || y as usize >= height_value {
            line_value.fill(outside);
        } else if x0 >= 0 && x0 as usize + n <= width_value {
            let start_data = y as usize * width_value + x0 as usize;
            line_value.copy_from_slice(&plan[start_data..start_data + n]);
        } else {
            for (dx, v) in line_value.iter_mut().enumerate() {
                let x = x0 + dx as i32;
                *v = if x < 0 || x as usize >= width_value { outside } else { plan[y as usize * width_value + x as usize] };
            }
        }
    }
}

/// Writes an `n` x `n` prediction block into the plane.
fn pose_block(plan: &mut [u8], width_value: usize, x: usize, y: usize, n: usize, block_value: &[u8; 256]) {
    for dy in 0..n {
        let start_data = (y + dy) * width_value + x;
        plan[start_data..start_data + n].copy_from_slice(&block_value[dy * n..dy * n + n]);
    }
}

/// Adds an 8x8 residual to the prediction already placed.
fn add_residue(plan: &mut [u8], width_value: usize, x: usize, y: usize, residue: &[i32; 64]) {
    for dy in 0..8 {
        let start_data = (y + dy) * width_value + x;
        for (v, &r) in plan[start_data..start_data + 8].iter_mut().zip(&residue[dy * 8..dy * 8 + 8]) {
            *v = (*v as i32 + r).clamp(0, 255) as u8;
        }
    }
}

/// Interleaved image (`FUN_0015e1d0`, `MovieViewer_PredictedDecode`). Per macroblock (position = counter):
/// 1. MBAI code `s0` (4 = end of image), then a second code, re-read while it equals 35;
/// 2. if `s0` is odd, 4 codes: vector `16*c1 + c3`, `16*c2 + c4` in PIXELS (whole macroblocks +
///    offset); chroma = half, rounded down;
/// 3. `s0`: 1 = prediction + residual according to the pattern, 2 = intra macroblock, 3 = prediction alone,
///    other = macroblock unchanged.
fn decode_interleaved(
    packet: &PacketVideo,
    shown_data: Option<&ImageYuv>,
    intra: Option<&ImageYuv>,
) -> Result<(ImageYuv, StatsDecoding), ErrorDecoding> {
    let (width_value, height_value) = (packet.width_value, packet.height_value);
    let l = width_value as usize;
    let count_mb_x = l / 16;
    let mb_count = count_mb_x * (height_value / 16) as usize;
    let idp = packet.precision_dc();
    let qscale_intra = packet.quantification_scale();
    let qscale_residue = (packet.quantizer_again as i32) << 1;
    let mut reader = ReaderBits::new_value(&packet.payload);
    let mut image = match shown_data {
        Some(i) => i.clone(),
        None => ImageYuv::new_data(width_value, height_value),
    };
    let mut pred_dc = [128i32 << idp; 3];
    let mut stats = StatsDecoding::default();
    let mut block_value = [0u8; 256];
    for mb in 0..mb_count {
        let dispatch = read_mbai_unique(&mut reader, Some(mb))?;
        loop {
            let second = read_mbai_unique(&mut reader, Some(mb))?;
            if second == 1 {
                stats.seconds_codes_mbai_un += 1;
            }
            if second != 35 {
                break;
            }
        }
        if dispatch == 4 {
            stats.eos_ia4 = true;
            break;
        }
        stats.macroblocks_processed += 1;
        let (mb_x, mb_y) = (mb % count_mb_x, mb / count_mb_x);
        let (mut vx, mut vy) = (0, 0);
        if dispatch & 1 == 1 {
            let c: [i32; 4] = std::array::from_fn(|_| read_code_movement(&mut reader));
            (vx, vy) = (16 * c[0] + c[2], 16 * c[1] + c[3]);
        }
        match dispatch {
            1 | 3 => {
                let (x, y) = ((mb_x * 16) as i32 + vx, (mb_y * 16) as i32 + vy);
                predicted_block(intra.map(|i| &i.y[..]), l, x, y, 16, 0, &mut block_value);
                pose_block(&mut image.y, l, mb_x * 16, mb_y * 16, 16, &block_value);
                let (cx, cy) = ((mb_x * 8) as i32 + (vx >> 1), (mb_y * 8) as i32 + (vy >> 1));
                for (plan, reference) in [(&mut image.cb, intra.map(|i| &i.cb[..])), (&mut image.cr, intra.map(|i| &i.cr[..]))] {
                    predicted_block(reference, l / 2, cx, cy, 8, 128, &mut block_value);
                    pose_block(plan, l / 2, mb_x * 8, mb_y * 8, 8, &block_value);
                }
                if dispatch == 1 {
                    let pattern = read_pattern_blocks(&mut reader);
                    // Bits [0x20 .. 0x01] -> blocks [Y0, Y1, Y2, Y3, Cb, Cr].
                    for k in 0..6 {
                        if pattern & (0x20 >> k) == 0 {
                            continue;
                        }
                        let residue = idct8x8(&block_non_intra_coeffs(&mut reader, qscale_residue, Some(mb))?);
                        match k {
                            0..=3 => add_residue(&mut image.y, l, mb_x * 16 + 8 * (k & 1), mb_y * 16 + 8 * (k >> 1), &residue),
                            4 => add_residue(&mut image.cb, l / 2, mb_x * 8, mb_y * 8, &residue),
                            _ => add_residue(&mut image.cr, l / 2, mb_x * 8, mb_y * 8, &residue),
                        }
                    }
                }
            }
            2 => macroblock_intra(&mut reader, &mut pred_dc, qscale_intra, idp, &mut image, mb_x, mb_y, mb)?,
            _ => {}
        }
    }
    stats.bit_final = reader.position;
    Ok((image, stats))
}

/// Role: decode a complete sequence of packets (file order = display order).
pub fn decode_sequence(packets: &[PacketVideo]) -> Result<Vec<ImageYuv>, ErrorDecoding> {
    let mut decoder = Decoder::default();
    packets.iter().map(|p| decoder.decode(p).map(|i| (*i).clone())).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn idct_of_dc_only_give_level_constant() {
        // DC = 1024 (median grey in IDP=2 precision) -> pixels at 128.
        let mut coeffs = [0i32; 64];
        coeffs[0] = 1024;
        let pixels = idct8x8(&coeffs);
        assert!(
            pixels.iter().all(|&p| (p - 128).abs() <= 1),
            "pixels obtenus : {:?}",
            &pixels[..8]
        );
    }

    #[test]
    fn idct_zero_give_zero() {
        let pixels = idct8x8(&[0i32; 64]);
        assert!(pixels.iter().all(|&p| p == 0));
    }

    #[test]
    fn mba_i_increment_on_bit_1() {
        // First bit at 1: increment 1 (table MBA5, index 14, length 1).
        let mut l = ReaderBits::new_value(&[0b1000_0000]);
        assert_eq!(read_mbai(&mut l, None).unwrap(), 1);
        assert_eq!(l.position, 1);
    }

    #[test]
    fn code_movement_bit_1_worth_zero() {
        let mut l = ReaderBits::new_value(&[0b1000_0000]);
        assert_eq!(read_code_movement(&mut l), 0);
        assert_eq!(l.position, 1);
    }

    #[test]
    fn csc_yuv2rgb_reference_values_computed_a_main() {
        // Expected values computed by hand from PCSX2's `yuv2rgb_reference` (yuv2rgb.cpp l.32-40), not by
        // the code under test: lum = 0x95*max(0,Y-16)>>6,
        // rcr = 0xcc*(Cr-128)>>6, gcr = -0x68*(Cr-128)>>6,
        // gcb = -0x32*(Cb-128)>>6, bcb = 0x102*(Cb-128)>>6,
        // output = (lum+component+1)>>1 clamped [0,255].
        // Pixel (Y=116, Cb=90, Cr=240):
        //   lum = 149*100>>6 = 232 ; rcr = 204*112>>6 = 357 ;
        //   gcr = -104*112>>6 = -182 ; gcb = -50*(-38)>>6 = 29 ;
        //   bcb = 258*(-38)>>6 = -154.
        //   R = (232+357+1)>>1 = 295 -> 255 ; G = (232-182+29+1)>>1 = 40 ;
        //   B = (232-154+1)>>1 = 39.
        let img = ImageYuv {
            width_value: 2,
            height_value: 2,
            y: vec![116, 16, 0, 255],
            cb: vec![90],
            cr: vec![240],
        };
        let rgba = img.to_rgba();
        assert_eq!(&rgba.pixels[0..4], &[255, 40, 39, 255]);
        // Pixel (Y=16, Cb=90, Cr=240) : lum = 0 ;
        //   R = (357+1)>>1 = 179 ; G = (-182+29+1)>>1 = -76 -> 0 ;
        //   B = (-154+1)>>1 = -77 -> 0.
        assert_eq!(&rgba.pixels[4..8], &[179, 0, 0, 255]);
        // Pixel (Y=0): max(0, Y-16) = 0, same result as Y=16.
        assert_eq!(&rgba.pixels[8..12], &[179, 0, 0, 255]);
        // Pixel (Y=255, Cb=90, Cr=240) : lum = 149*239>>6 = 556 ;
        //   R = (556+357+1)>>1 = 457 -> 255 ; G = (556-182+29+1)>>1 = 202 ;
        //   B = (556-154+1)>>1 = 201.
        assert_eq!(&rgba.pixels[12..16], &[255, 202, 201, 255]);
    }

    #[test]
    fn block_non_intra_escape_consume_12_level_bits() {
        // Bits: tab0 escape code "000001" (6 bits), run "000000"
        // (6 bits), level 12 bits = 1, then zeroes (end of block < 16).
        // Bytes: 00000100 00000000 00000001.
        let mut l = ReaderBits::new_value(&[0x04, 0x00, 0x01]);
        let block_value = block_non_intra_coeffs(&mut l, 6, None).unwrap();
        assert_eq!(l.position, 24);
        // PCSX2 (mpeg2) : ((2*(1+0)+1) * 6 * niq[0]=16) >> 5 = 288>>5 = 9.
        assert_eq!(block_value[0], 9);
        // Odd sum: the parity control changes nothing.
        assert!(block_value[1..].iter().all(|&v| v == 0));
    }

    #[test]
    fn image_interleaved_driver_macroblock_empty_pattern() {
        // Pyramid stream for a 16x16 image (1 macroblock):
        // code A "1" (dispatch 1), code B "1", 4 motion codes
        // "1" (delta 0), CBP9 n1 pattern "000000001" (pattern 0, 9 bits).
        // Bits: 111111 000000001 -> bytes FC 02.
        let packet = PacketVideo {
            type_image: TypeImage::Interleaved,
            macroblocks_codes: 1,
            quantizer: 3,
            quantizer_again: 3,
            width_value: 16,
            height_value: 16,
            flags_value: 4,
            payload: vec![0xFC, 0x02],
        };
        let (image, stats) = decode_interleaved(&packet, None, None).unwrap();
        assert_eq!(stats.macroblocks_processed, 1);
        assert_eq!(stats.seconds_codes_mbai_un, 1);
        assert!(!stats.eos_ia4);
        assert_eq!(stats.bit_final, 15);
        assert!(image.y.iter().all(|&v| v == 0));
        assert!(image.cb.iter().chain(&image.cr).all(|&v| v == 128));
    }

    #[test]
    fn prediction_in_pixels_integers_and_black_outside_field() {
        // 32x32 plane: value = column + 1. 16x16 block taken at x = -3: 3 columns outside the field.
        let plan: Vec<u8> = (0..32 * 32).map(|i| (i % 32) as u8 + 1).collect();
        let mut block_value = [9u8; 256];
        predicted_block(Some(&plan), 32, -3, 0, 16, 0, &mut block_value);
        assert_eq!(&block_value[..6], &[0, 0, 0, 1, 2, 3]);
        predicted_block(Some(&plan), 32, 5, 31, 16, 128, &mut block_value);
        assert_eq!((block_value[0], block_value[15], block_value[16]), (6, 21, 128));
    }

    #[test]
    fn parity_render_sum_odd() {
        let mut block_value = [0i32; 64];
        block_value[0] = 4;
        control_parity(&mut block_value);
        assert_eq!(block_value[63], 1);
        control_parity(&mut block_value);
        assert_eq!(block_value[63], 1);
    }
}
