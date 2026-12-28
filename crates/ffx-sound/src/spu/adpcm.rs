//! ADPCM decoding of the chip: block of 16 bytes -> 28 samples (same computation
//! as `ps2-rt/src/audio.rs::decode_block`).

pub const PER_BLOCK: usize = 28;
const FILTERS: [(i32, i32); 5] = [(0, 0), (60, 0), (115, -52), (98, -55), (122, -60)];

/// Decodes `block_value` into `out`; `hist` = last two samples. Returns the flag byte.
pub fn decode(block_value: &[u8], hist: &mut [i16; 2], out: &mut [i16; PER_BLOCK]) -> u8 {
    let mut dec = block_value[0] & 0x0F;
    if dec > 12 {
        dec = 9;
    }
    let (k1, k2) = FILTERS.get(usize::from((block_value[0] >> 4) & 7)).copied().unwrap_or((0, 0));
    let (mut s1, mut s2) = (i32::from(hist[0]), i32::from(hist[1]));
    for (i, o) in out.iter_mut().enumerate() {
        let q = block_value[2 + i / 2] >> (4 * (i & 1));
        let raw_value = i32::from((u16::from(q) << 12) as i16) >> dec;
        let pred = if (k1, k2) == (0, 0) { 0 } else { (k1 * s1 + k2 * s2 + 32) / 64 };
        let v = (raw_value + pred).clamp(-32768, 32767);
        s2 = s1;
        s1 = v;
        *o = v as i16;
    }
    *hist = [s1 as i16, s2 as i16];
    block_value[1]
}
