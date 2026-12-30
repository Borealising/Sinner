//! Build a read-only instruction table from the player's PAL executable in RAM.
//! The table contains only decoded operands and pointers to signed interpreter
//! routines. It is rebuilt each process, never serialized or made executable.
use super::interpreted_ops::{operation, Op};
use r5900::{decode_at, Insn};
use std::sync::OnceLock;

const BASE: usize = 0x0010_0000;
const LENGTH: usize = 0x0020_049c;
type Entry = (Insn, Op);
static PROGRAM: OnceLock<Box<[Entry]>> = OnceLock::new();

fn decode(code: &[u8]) -> Box<[Entry]> {
    code.chunks_exact(4)
        .enumerate()
        .map(|(n, bytes)| {
            let pc = (BASE + 4 * n) as u32;
            let instruction = decode_at(u32::from_le_bytes(bytes.try_into().unwrap()), pc);
            (instruction, operation(&instruction))
        })
        .collect()
}

pub(crate) fn prepare(ram: &[u8]) {
    PROGRAM.get_or_init(|| {
        let start = std::time::Instant::now();
        let program = decode(&ram[BASE..BASE + LENGTH]);
        eprintln!(
            "PAL interpreter prepared {} words in {} ms ({} KiB)",
            program.len(), start.elapsed().as_millis(), std::mem::size_of_val(&*program) / 1024
        );
        program
    });
}

// Game patches and overlays can change words after boot. A mismatch must
// fall through to the existing RAM decoder, including after snapshot loads.
#[inline]
fn at(table: &[Entry], pc: u32, word: u32) -> Option<Entry> {
    let offset = (pc as usize).wrapping_sub(BASE);
    if offset & 3 != 0 {
        return None;
    }
    let entry = table.get(offset / 4)?;
    (entry.0.word == word).then_some(*entry)
}

#[inline]
pub(crate) fn lookup(pc: u32, word: u32) -> Option<Entry> {
    at(PROGRAM.get()?, pc, word)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{dispatch, Ctx};

    // Hand-written instructions in otherwise empty RAM. Run the dispatcher,
    // including its fast path, without an ISO or translated game code.
    fn write(context: &mut Ctx, pc: u32, words: &[u32]) {
        for (index, word) in words.iter().enumerate() {
            let offset = pc as usize + index * 4;
            context.ram[offset..offset + 4].copy_from_slice(&word.to_le_bytes());
        }
    }

    #[test]
    fn cache_checks_range_alignment_and_word() {
        let instruction = 0x2402_0001u32;
        let program = decode(&instruction.to_le_bytes());
        let base = BASE as u32;
        assert_eq!(at(&program, base, instruction).unwrap().0.addr, base);
        assert!(at(&program, base, 0).is_none());
        for pc in [0, base - 4, base + 1, base + 4, u32::MAX] {
            assert!(at(&program, pc, instruction).is_none());
        }
    }

    #[test]
    fn signed_operation_executes_decoded_operands() {
        let mut context = ps2_rt::Ctx::new();
        let program = decode(&0x2402_0007u32.to_le_bytes());
        let (insn, op) = program[0];
        op(&mut context, &insn);
        assert_eq!(context.u32(2), 7);
    }

    #[test]
    fn misaligned_indirect_jump_stops_after_the_delay_slot() {
        let mut context = Ctx::new();
        let bad = BASE as u32 + 1;
        let pc = BASE as u32 + 12;
        context.steps_left = 8;
        context.set32(8, bad);
        // jr t0; addiu v0, zero, 7
        write(&mut context, pc, &[0x0100_0008, 0x2402_0007]);
        dispatch::call(&mut context, pc);
        assert_eq!(context.u32(2), 7);
        assert_eq!(context.last_unimplemented, bad);
        assert_eq!(context.unimplemented, 1);
    }

    #[test]
    fn fallthrough_and_changed_words_cross_a_symbol_boundary() {
        let mut context = Ctx::new();
        let pc = BASE as u32 + 0xb4;
        assert_ne!(dispatch::span(pc), dispatch::span(pc + 4));
        context.steps_left = 8;
        // addiu v0, zero, immediate; jr ra; addiu v0, v0, immediate
        write(&mut context, pc, &[0x2402_0004, 0x03e0_0008, 0x2442_0002]);
        dispatch::call(&mut context, pc);
        assert_eq!(context.u32(2), 6);
        write(&mut context, pc, &[0x2402_0001, 0x03e0_0008, 0x2442_0003]);
        dispatch::call(&mut context, pc);
        assert_eq!(context.u32(2), 4);
        assert_eq!(context.unimplemented, 0);
    }

    #[test]
    fn untaken_likely_branch_skips_delay_slot() {
        let mut context = Ctx::new();
        let pc = BASE as u32 + 20;
        context.steps_left = 8;
        // bnel zero, zero, +1; addiu v0, zero, 7; jr ra; addiu v0, v0, 3
        write(&mut context, pc, &[0x5400_0001, 0x2402_0007, 0x03e0_0008, 0x2442_0003]);
        dispatch::call(&mut context, pc);
        assert_eq!(context.u32(2), 3);
    }

    #[test]
    fn local_jump_respects_native_entry_in_a_symbol_gap() {
        let mut context = Ctx::new();
        // The public define_two_parameters_globals replacement is between
        // symbols. A tail jump must use the same hook as a direct call.
        let target = 0x0010_3c28;
        let pc = target - 8;
        context.steps_left = 8;
        write(&mut context, pc, &[0x0800_0000 | (target >> 2), 0, 0x03e0_0008, 0]);
        dispatch::call(&mut context, target);
        let expected = context.u32(2);
        assert_ne!(expected, 0);
        context.set32(2, 0);
        dispatch::call(&mut context, pc);
        assert_eq!(context.u32(2), expected);
    }
}

/// Require a portable engine when linking the iPad importer.
#[cfg(target_os = "ios")]
#[no_mangle]
pub extern "C" fn sinner_portable() -> u32 {
    1
}
