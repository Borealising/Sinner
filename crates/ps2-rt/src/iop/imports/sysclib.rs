// Port of ps2xIOP/ps2recomp, GPL-3.0-or-later.
// C++ source: src/emulator/imports/iop_sysclib.h and iop_sysclib.cpp.
// Deviations: the string loops (strcpy, strcmp, ...) are bounded to 1 << 20
// bytes like the other loops of the C++ (strcpy was not); sprintf /
// vsprintf copy the format string without formatting, as the C++ does.

//! `sysclib` IOP import module: string and memory functions of the IOP libc.

use crate::iop::{IopCpuState, IopMemory, IopSystem};

/// Scan bound of a guest string (identical to the C++).
const SCAN_LIMIT: u32 = 1 << 20;
/// Maximum size read for a secondary string argument.
const STRING_LIMIT: usize = 4096;

/// `sysclib` module. No state of its own.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct IopSysclib {}

impl IopSysclib {
    pub fn new() -> Self {
        Self::default()
    }

    /// Handles an ordinal of the `sysclib` module. `false` if the ordinal is not handled.
    pub fn dispatch_import(
        &mut self,
        ordinal: u16,
        cpu: &mut IopCpuState,
        sys: &mut dyn IopSystem,
    ) -> bool {
        let a0 = cpu.gpr[4];
        let a1 = cpu.gpr[5];
        let a2 = cpu.gpr[6];

        match ordinal {
            // setjmp: sufficient for callers that only test the first return.
            4 => {
                cpu.gpr[2] = 0;
                true
            }
            // longjmp
            5 => {
                cpu.gpr[2] = if a1 == 0 { 1 } else { a1 };
                true
            }
            // toupper / tolower (C locale: ASCII only)
            6 => {
                cpu.gpr[2] = u32::from((a0 as u8).to_ascii_uppercase());
                true
            }
            7 => {
                cpu.gpr[2] = u32::from((a0 as u8).to_ascii_lowercase());
                true
            }
            // ctype table: optional for most IRX.
            8 | 9 => {
                cpu.gpr[2] = 0;
                true
            }
            // memchr(s, c, n)
            10 => {
                let needle = a1 as u8;
                let mut result = 0;
                let mem = sys.mem();
                for i in 0..a2 {
                    let address = a0.wrapping_add(i);
                    if mem.read8(address) == needle {
                        result = address;
                        break;
                    }
                }
                cpu.gpr[2] = result;
                true
            }
            // memcmp(a, b, n)
            11 => {
                let result = compare_memory(sys.mem(), a0, a1, a2);
                cpu.gpr[2] = result as u32;
                true
            }
            // memcpy(dst, src, n)
            12 => {
                copy_memory(sys.mem(), a0, a1, a2);
                cpu.gpr[2] = a0;
                true
            }
            // Copy via a temporary buffer then writeRam (ignores failure, as the C++ does).
            13 => {
                if a2 <= IopMemory::RAM_SIZE {
                    let mem = sys.mem();
                    let mut temporary = vec![0u8; a2 as usize];
                    for (i, slot) in temporary.iter_mut().enumerate() {
                        *slot = mem.read8(a1.wrapping_add(i as u32));
                    }
                    let _ = mem.write_ram(a0, &temporary);
                }
                cpu.gpr[2] = a0;
                true
            }
            // memset(dst, c, n)
            14 => {
                let value = a1 as u8;
                let mem = sys.mem();
                for i in 0..a2 {
                    mem.write8(a0.wrapping_add(i), value);
                }
                cpu.gpr[2] = a0;
                true
            }
            // bcmp
            15 => {
                let result = compare_memory(sys.mem(), a0, a1, a2);
                cpu.gpr[2] = result as u32;
                true
            }
            // bcopy(src, dst, n)
            16 => {
                copy_memory(sys.mem(), a1, a0, a2);
                cpu.gpr[2] = 0;
                true
            }
            // bzero(dst, n)
            17 => {
                let mem = sys.mem();
                for i in 0..a1 {
                    mem.write8(a0.wrapping_add(i), 0);
                }
                cpu.gpr[2] = 0;
                true
            }
            // prnt: no effect
            18 => {
                cpu.gpr[2] = 0;
                true
            }
            // sprintf(dst, fmt) / vsprintf: copies the format string.
            19 | 42 => {
                let format = sys.mem().read_cstr_bytes(a1, STRING_LIMIT);
                let mem = sys.mem();
                for (i, &byte) in format.iter().enumerate() {
                    mem.write8(a0.wrapping_add(i as u32), byte);
                }
                mem.write8(a0.wrapping_add(format.len() as u32), 0);
                cpu.gpr[2] = format.len() as u32;
                true
            }
            // strcat(dst, src)
            20 => {
                append_string(sys.mem(), a0, a1, None);
                cpu.gpr[2] = a0;
                true
            }
            // strchr / index
            21 | 25 => {
                let result = find_char(sys.mem(), a0, a1 as u8);
                cpu.gpr[2] = result;
                true
            }
            // strcmp
            22 => {
                let result = compare_string(sys.mem(), a0, a1, SCAN_LIMIT);
                cpu.gpr[2] = result as u32;
                true
            }
            // strcpy
            23 => {
                let mem = sys.mem();
                for i in 0..SCAN_LIMIT {
                    let character = mem.read8(a1.wrapping_add(i));
                    mem.write8(a0.wrapping_add(i), character);
                    if character == 0 {
                        break;
                    }
                }
                cpu.gpr[2] = a0;
                true
            }
            // strcspn
            24 => {
                let reject = sys.mem().read_cstr_bytes(a1, STRING_LIMIT);
                let mem = sys.mem();
                let mut count = 0u32;
                while count < SCAN_LIMIT {
                    let character = mem.read8(a0.wrapping_add(count));
                    if character == 0 || reject.contains(&character) {
                        break;
                    }
                    count += 1;
                }
                cpu.gpr[2] = count;
                true
            }
            // rindex / strrchr
            26 | 32 => {
                let result = find_last_char(sys.mem(), a0, a1 as u8);
                cpu.gpr[2] = result;
                true
            }
            // strlen
            27 => {
                let length = sys.mem().read_cstr_bytes(a0, SCAN_LIMIT as usize).len();
                cpu.gpr[2] = length as u32;
                true
            }
            // strncat(dst, src, n)
            28 => {
                append_string(sys.mem(), a0, a1, Some(a2));
                cpu.gpr[2] = a0;
                true
            }
            // strncmp
            29 => {
                let result = compare_string(sys.mem(), a0, a1, a2);
                cpu.gpr[2] = result as u32;
                true
            }
            // strncpy(dst, src, n): padded with zeros.
            30 => {
                let mem = sys.mem();
                let mut ended = false;
                for i in 0..a2 {
                    let character = if ended {
                        0
                    } else {
                        mem.read8(a1.wrapping_add(i))
                    };
                    if character == 0 {
                        ended = true;
                    }
                    mem.write8(a0.wrapping_add(i), character);
                }
                cpu.gpr[2] = a0;
                true
            }
            // strpbrk
            31 => {
                let accept = sys.mem().read_cstr_bytes(a1, STRING_LIMIT);
                let mem = sys.mem();
                let mut result = 0u32;
                for i in 0..SCAN_LIMIT {
                    let address = a0.wrapping_add(i);
                    let character = mem.read8(address);
                    if character == 0 {
                        break;
                    }
                    if accept.contains(&character) {
                        result = address;
                        break;
                    }
                }
                cpu.gpr[2] = result;
                true
            }
            // strspn
            33 => {
                let accept = sys.mem().read_cstr_bytes(a1, STRING_LIMIT);
                let mem = sys.mem();
                let mut count = 0u32;
                while count < SCAN_LIMIT {
                    let character = mem.read8(a0.wrapping_add(count));
                    if character == 0 || !accept.contains(&character) {
                        break;
                    }
                    count += 1;
                }
                cpu.gpr[2] = count;
                true
            }
            // strstr(haystack, needle)
            34 => {
                let needle = sys.mem().read_cstr_bytes(a1, STRING_LIMIT);
                if needle.is_empty() {
                    cpu.gpr[2] = a0;
                    return true;
                }
                let haystack = sys.mem().read_cstr_bytes(a0, SCAN_LIMIT as usize);
                let result = match find_subslice(&haystack, &needle) {
                    Some(position) => a0.wrapping_add(position as u32),
                    None => 0,
                };
                cpu.gpr[2] = result;
                true
            }
            // strtok: the state is not shared between modules.
            35 => {
                cpu.gpr[2] = 0;
                true
            }
            // strtol(s, endptr, base) / strtoul
            36 | 38 => {
                let text = sys.mem().read_cstr_bytes(a0, STRING_LIMIT);
                let parsed = parse_c_integer(&text, a2 as i32);
                let value: u64 = if ordinal == 36 {
                    signed_value(parsed) as u64
                } else {
                    unsigned_value(parsed)
                };
                if a1 != 0 {
                    sys.mem()
                        .write32(a1, a0.wrapping_add(parsed.consumed as u32));
                }
                cpu.gpr[2] = value as u32;
                true
            }
            // atob: not implemented in the C++.
            37 => {
                cpu.gpr[2] = 0;
                true
            }
            // _wmemcopy(dst, src, number of 32-bit words)
            40 => {
                let mem = sys.mem();
                for i in 0..a2 {
                    let offset = i.wrapping_mul(4);
                    let word = mem.read32(a1.wrapping_add(offset));
                    mem.write32(a0.wrapping_add(offset), word);
                }
                cpu.gpr[2] = a0;
                true
            }
            // _wmemset(dst, 32-bit value, number of words)
            41 => {
                let mem = sys.mem();
                for i in 0..a2 {
                    mem.write32(a0.wrapping_add(i.wrapping_mul(4)), a1);
                }
                cpu.gpr[2] = a0;
                true
            }
            43 => {
                cpu.gpr[2] = 0;
                true
            }
            _ => false,
        }
    }
}

/// memcmp: difference of the first differing byte, 0 otherwise.
fn compare_memory(mem: &IopMemory, lhs: u32, rhs: u32, count: u32) -> i32 {
    for i in 0..count {
        let left = mem.read8(lhs.wrapping_add(i));
        let right = mem.read8(rhs.wrapping_add(i));
        if left != right {
            return i32::from(left) - i32::from(right);
        }
    }
    0
}

/// memcpy byte by byte, as the C++.
fn copy_memory(mem: &mut IopMemory, destination: u32, source: u32, count: u32) {
    for i in 0..count {
        let byte = mem.read8(source.wrapping_add(i));
        mem.write8(destination.wrapping_add(i), byte);
    }
}

/// strcmp / strncmp: stops at the first differing byte or at the terminating zero.
fn compare_string(mem: &IopMemory, lhs: u32, rhs: u32, limit: u32) -> i32 {
    for i in 0..limit {
        let left = mem.read8(lhs.wrapping_add(i));
        let right = mem.read8(rhs.wrapping_add(i));
        if left != right {
            return i32::from(left) - i32::from(right);
        }
        if left == 0 {
            break;
        }
    }
    0
}

/// strchr: address of the first occurrence (the terminating zero is also searched).
fn find_char(mem: &IopMemory, start: u32, needle: u8) -> u32 {
    for i in 0..SCAN_LIMIT {
        let address = start.wrapping_add(i);
        let character = mem.read8(address);
        if character == needle {
            return address;
        }
        if character == 0 {
            break;
        }
    }
    0
}

/// strrchr: address of the last occurrence before the terminating zero.
fn find_last_char(mem: &IopMemory, start: u32, needle: u8) -> u32 {
    let mut found = 0u32;
    for i in 0..SCAN_LIMIT {
        let address = start.wrapping_add(i);
        let character = mem.read8(address);
        if character == needle {
            found = address;
        }
        if character == 0 {
            break;
        }
    }
    found
}

/// strcat / strncat: appends `source` (at most `max_append` bytes) to the end of `destination`.
fn append_string(mem: &mut IopMemory, destination: u32, source: u32, max_append: Option<u32>) {
    let mut destination_offset = 0u32;
    while destination_offset < SCAN_LIMIT
        && mem.read8(destination.wrapping_add(destination_offset)) != 0
    {
        destination_offset += 1;
    }

    let mut source_offset = 0u32;
    while source_offset < SCAN_LIMIT && max_append.map_or(true, |limit| source_offset < limit) {
        let character = mem.read8(source.wrapping_add(source_offset));
        let target = destination
            .wrapping_add(destination_offset)
            .wrapping_add(source_offset);
        mem.write8(target, character);
        source_offset += 1;
        if character == 0 {
            return;
        }
    }
    let terminator = destination
        .wrapping_add(destination_offset)
        .wrapping_add(source_offset);
    mem.write8(terminator, 0);
}

/// Position of `needle` in `haystack` (None if absent; empty `needle` -> 0).
fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() {
        return Some(0);
    }
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

/// Base-36 digit character (`u32::MAX` if it is not a digit).
fn digit_value(byte: u8) -> u32 {
    match byte {
        b'0'..=b'9' => u32::from(byte - b'0'),
        b'a'..=b'z' => u32::from(byte - b'a') + 10,
        b'A'..=b'Z' => u32::from(byte - b'A') + 10,
        _ => u32::MAX,
    }
}

/// Whitespace in the sense of the C libc (isspace in the C locale).
fn is_c_space(byte: u8) -> bool {
    matches!(byte, b' ' | b'\t' | b'\n' | 0x0B | 0x0C | b'\r')
}

/// Result of a strtol-style parse, without the final sign conversion.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct ParsedInteger {
    negative: bool,
    magnitude: u64,
    overflow: bool,
    /// Bytes consumed from the start of the string (0 if no digit).
    consumed: usize,
}

/// Parses an integer like strtol (base 0 = automatic, 2..=36 otherwise).
fn parse_c_integer(text: &[u8], base: i32) -> ParsedInteger {
    let mut parsed = ParsedInteger::default();
    if base != 0 && !(2..=36).contains(&base) {
        return parsed;
    }

    let mut pos = 0usize;
    while let Some(&byte) = text.get(pos) {
        if !is_c_space(byte) {
            break;
        }
        pos += 1;
    }

    match text.get(pos) {
        Some(&b'+') => pos += 1,
        Some(&b'-') => {
            parsed.negative = true;
            pos += 1;
        }
        _ => {}
    }

    let has_hex_prefix = text.get(pos) == Some(&b'0')
        && matches!(text.get(pos + 1), Some(&b'x') | Some(&b'X'));
    let hex_digit_follows = text
        .get(pos + 2)
        .map_or(false, |&byte| digit_value(byte) < 16);

    let mut radix: u32 = if base == 0 { 0 } else { base as u32 };
    if radix == 0 {
        if text.get(pos) == Some(&b'0') {
            if has_hex_prefix && hex_digit_follows {
                radix = 16;
                pos += 2;
            } else {
                radix = 8;
            }
        } else {
            radix = 10;
        }
    } else if radix == 16 && has_hex_prefix && hex_digit_follows {
        pos += 2;
    }

    let mut any_digit = false;
    while let Some(&byte) = text.get(pos) {
        let digit = digit_value(byte);
        if digit >= radix {
            break;
        }
        any_digit = true;
        if !parsed.overflow {
            let next = parsed
                .magnitude
                .checked_mul(u64::from(radix))
                .and_then(|value| value.checked_add(u64::from(digit)));
            match next {
                Some(value) => parsed.magnitude = value,
                None => parsed.overflow = true,
            }
        }
        pos += 1;
    }

    if any_digit {
        parsed.consumed = pos;
    } else {
        parsed.magnitude = 0;
        parsed.overflow = false;
        parsed.negative = false;
        parsed.consumed = 0;
    }
    parsed
}

/// strtol value (saturated to i64::MIN / i64::MAX).
fn signed_value(parsed: ParsedInteger) -> i64 {
    if parsed.overflow {
        return if parsed.negative { i64::MIN } else { i64::MAX };
    }
    if parsed.negative {
        if parsed.magnitude > (1u64 << 63) {
            i64::MIN
        } else {
            (parsed.magnitude as i64).wrapping_neg()
        }
    } else if parsed.magnitude > i64::MAX as u64 {
        i64::MAX
    } else {
        parsed.magnitude as i64
    }
}

/// strtoul value (saturated to u64::MAX, negation modulo 2^64).
fn unsigned_value(parsed: ParsedInteger) -> u64 {
    if parsed.overflow {
        return u64::MAX;
    }
    if parsed.negative {
        parsed.magnitude.wrapping_neg()
    } else {
        parsed.magnitude
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strtol_parses_sign_prefix_and_consumed_length() {
        let parsed = parse_c_integer(b"  -0x1F rest", 0);
        assert_eq!(signed_value(parsed), -31);
        assert_eq!(parsed.consumed, 7);

        let parsed = parse_c_integer(b"12abc", 10);
        assert_eq!(signed_value(parsed), 12);
        assert_eq!(parsed.consumed, 2);
    }

    #[test]
    fn strtol_without_digits_consumes_nothing() {
        let parsed = parse_c_integer(b"zz", 10);
        assert_eq!(signed_value(parsed), 0);
        assert_eq!(parsed.consumed, 0);
    }

    #[test]
    fn strtol_zero_prefix_is_octal_zero() {
        let parsed = parse_c_integer(b"0x", 0);
        assert_eq!(signed_value(parsed), 0);
        assert_eq!(parsed.consumed, 1);
    }

    #[test]
    fn strtol_and_strtoul_saturate_on_overflow() {
        let big = b"99999999999999999999999";
        assert_eq!(signed_value(parse_c_integer(big, 10)), i64::MAX);
        assert_eq!(unsigned_value(parse_c_integer(big, 10)), u64::MAX);
        assert_eq!(unsigned_value(parse_c_integer(b"-1", 10)), u64::MAX);
    }

    #[test]
    fn invalid_base_is_rejected() {
        let parsed = parse_c_integer(b"10", 1);
        assert_eq!(parsed.consumed, 0);
    }

    #[test]
    fn memory_helpers_on_real_ram() {
        let mut mem = IopMemory::new();
        for (offset, &byte) in b"hello\0".iter().enumerate() {
            mem.write8(0x1000 + offset as u32, byte);
        }
        assert_eq!(mem.read_cstr_bytes(0x1000, 64).len(), 5);
        copy_memory(&mut mem, 0x2000, 0x1000, 6);
        assert_eq!(mem.read_cstr_bytes(0x2000, 64), b"hello".to_vec());
        assert_eq!(compare_string(&mem, 0x1000, 0x2000, SCAN_LIMIT), 0);
        assert_eq!(find_last_char(&mem, 0x1000, b'l'), 0x1003);
        assert_eq!(find_char(&mem, 0x1000, b'e'), 0x1001);
    }

    #[test]
    fn subslice_search() {
        assert_eq!(find_subslice(b"abcdef", b"cd"), Some(2));
        assert_eq!(find_subslice(b"abc", b"x"), None);
        assert_eq!(find_subslice(b"abc", b""), Some(0));
    }
}
