//! MSB-first bit reader over a video packet payload.
//!
//! Role: provide the reading primitives of the macroblock stream
//! (`peek` without advancing, `get` which advances, signs) exactly like the
//! `UBITS`/`GETBITS`/`DUMPBITS` macros of PCSX2's IPU decoder
//! (`IPU_MultiISA.cpp`), so that the analysis of the VLC codes is identical.
//!
//! Origin: payload of the PSS packets (see `container.rs`); the bit order
//! is that of the DMA stream to the IPU FIFO (first bit = most significant bit
//! of the first byte), confirmed by the complete synchronisation of the
//! I packet n0 of file 16240 (1040 macroblocks).

/// Read-only bit reader on a byte buffer.
#[derive(Clone)]
pub struct ReaderBits<'a> {
    data_value: &'a [u8],
    /// Current position in bits from the start of the buffer.
    pub position: usize,
}

impl<'a> ReaderBits<'a> {
    /// Role: create a reader at the start of the buffer.
    /// Inputs: payload bytes. Outputs: reader positioned at 0.
    pub fn new_value(data_value: &'a [u8]) -> Self {
        ReaderBits {
            data_value,
            position: 0,
        }
    }

    /// Role: read `n` bits without advancing (PCSX2's `UBITS(n)` equivalent).
    /// Inputs: number of bits (<= 32). Outputs: value, or 0 beyond
    /// the end of the buffer (like the zero filling of `FillBuffer`).
    pub fn peek(&self, n: u32) -> u32 {
        if n == 0 {
            return 0;
        }
        // 64-bit window from the current byte: at least 57 useful bits, n <= 32.
        let start_data = self.position / 8;
        let window = match self.data_value.get(start_data..start_data + 8) {
            Some(o) => u64::from_be_bytes(o.try_into().unwrap()),
            None => {
                let mut o = [0u8; 8];
                let rest = self.data_value.get(start_data..).unwrap_or(&[]);
                o[..rest.len()].copy_from_slice(rest);
                u64::from_be_bytes(o)
            }
        };
        ((window << (self.position % 8)) >> (64 - n)) as u32
    }

    /// Role: read and consume `n` bits (`GETBITS(n)` signed in two's
    /// complement over `n` bits if the sign bit is 1, via `sbits`).
    /// Inputs: number of bits. Outputs: unsigned value.
    pub fn get(&mut self, n: u32) -> u32 {
        let v = self.peek(n);
        self.position += n as usize;
        v
    }

    /// Role: read and consume `n` signed bits (sign extension).
    /// Inputs: number of bits. Outputs: signed value.
    pub fn sbits(&mut self, n: u32) -> i32 {
        let v = self.get(n) as i32;
        if n > 0 && (v & (1 << (n - 1))) != 0 {
            v - (1 << n)
        } else {
            v
        }
    }

    /// Role: advance by `n` bits without reading the value (`DUMPBITS`).
    pub fn advance_value(&mut self, n: u32) {
        self.position += n as usize;
    }

    /// Role: total number of bits in the buffer.
    pub fn bits_length(&self) -> usize {
        self.data_value.len() * 8
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn peek_consume_not_and_get_advance() {
        let mut l = ReaderBits::new_value(&[0b1100_0101, 0b1000_0000]);
        assert_eq!(l.peek(4), 0b1100);
        assert_eq!(l.position, 0);
        assert_eq!(l.get(4), 0b1100);
        assert_eq!(l.position, 4);
        assert_eq!(l.get(4), 0b0101);
        assert_eq!(l.sbits(1), -1); // the next bit is 1
        assert_eq!(l.position, 9);
    }

    #[test]
    fn read_at_beyond_end_worth_zero() {
        let mut l = ReaderBits::new_value(&[0xFF]);
        assert_eq!(l.get(12), 0xFF0);
        assert_eq!(l.get(8), 0);
    }
}
