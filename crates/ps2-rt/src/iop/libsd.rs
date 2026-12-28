//! HLE of LIBSD (the IOP's SPU2 library): the `libsd` imports of IOPSOUND.IRX
//! are handled here and drive `spu2::Spu2`. The ordinals are those of
//! ps2sdk (4 sdInit .. 31); those used by IOPSOUND are
//! 4..12, 17..20, 23..28 (PROVEN by the IRX import table; the
//! ordinal -> name mapping is ASSUMED from ps2sdk and cross-checked with
//! the call constants in the disassembly).
//!
//! Completes `ps2xIOP/src/modules/libsd.cpp` (which only routed the RPC SID
//! 0x80000701 to the host): here it is the real level of function calls.

use super::cpu::IopCpuState;
use super::spu2::{IntrHandler, SpuEvent};
use super::{IopSystem, LogLevel};

#[derive(Default)]
pub struct LibSd {
    pub calls: u64,
    seen_unknown: Vec<u16>,
}

fn note2pitch(center_note: u32, center_fine: u32, note: u32, fine: u32) -> u32 {
    let d = (note as i32 - center_note as i32) * 128 + (fine as i32 - center_fine as i32);
    let p = 4096.0f64 * (2.0f64).powf(d as f64 / (12.0 * 128.0));
    (p as u32).min(0x3FFF)
}

/// Duration of a transfer to or from the sound memory, in IOP cycles: 4 bytes every 2 cycles, as the DMA of `memory.rs`, plus
/// the interrupt entry and the end code of LIBSD.
/// The game's driver starts its transfers THEN raises its wait flag: an immediate end blocked it forever
/// ("SPU Sort Start" without end, game frozen at the change of location).
/// The stream reader (0x1D89C) likewise sets its next step ~60 instructions after the start, whatever the size.
fn transfer_duration(bytes_value: u32) -> u64 { u64::from(bytes_value / 2) + 512 }

impl LibSd {
    pub fn new() -> Self {
        LibSd::default()
    }

    pub fn dispatch_import(&mut self, ordinal: u16, cpu: &mut IopCpuState, sys: &mut dyn IopSystem) -> bool {
        self.calls += 1;
        let (a0, a1, a2, a3) = (cpu.gpr[4], cpu.gpr[5], cpu.gpr[6], cpu.gpr[7]);
        let gp = cpu.gpr[28];
        let mut v0: u32 = 0;
        match ordinal {
            4 => sys.spu2().reset_cores(),
            5 => sys.spu2().set_param(a0, a1),
            6 => v0 = sys.spu2().get_param(a0),
            7 => sys.spu2().set_switch(a0, a1),
            8 => v0 = sys.spu2().get_switch(a0),
            9 => sys.spu2().set_addr(a0, a1),
            10 => v0 = sys.spu2().get_addr(a0),
            11 => sys.spu2().set_core_attr(a0, a1),
            12 => v0 = sys.spu2().get_core_attr(a0),
            13 => v0 = note2pitch(a0, a1, a2, a3),
            14 => v0 = 0,
            15 | 16 => v0 = 0,
            17 => {
                // sceSdVoiceTrans(channel, mode, iop_addr, spu_addr, size)
                let ch = (a0 & 1) as usize;
                let size = cpu_stack_arg(sys, cpu, 4);
                let mode = a1 & 3;
                if mode == 2 {
                    sys.spu2().stop_block_trans(ch);
                } else if mode == 1 {
                    let mut buf = vec![0u8; size as usize];
                    sys.spu2().read_ram(a3, &mut buf);
                    let _ = sys.mem().write_ram(a2, &buf);
                } else {
                    let mut buf = vec![0u8; size as usize];
                    if sys.mem().read_ram(a2, &mut buf) {
                        sys.spu2().write_ram(a3, &buf);
                    }
                }
                let h = sys.spu2().trans_handlers[ch];
                if h.function != 0 {
                    sys.spu2().events.push(SpuEvent { function: h.function, gp: h.gp, a0: ch as u32, a1: h.arg, delay_value: transfer_duration(size) });
                }
                v0 = size;
            }
            18 => {
                // sceSdBlockTrans(channel, mode, iop_addr, size [, start_addr])
                let ch = (a0 & 1) as usize;
                if a1 & 3 == 2 {
                    sys.spu2().stop_block_trans(ch);
                } else {
                    sys.spu2().start_block_trans(ch, a2, a3, a1 & 0x10 != 0);
                }
                v0 = a3;
            }
            19 => v0 = 1,
            20 => v0 = sys.spu2().block_trans_status((a0 & 1) as usize),
            21 => {
                let ch = (a0 & 1) as usize;
                let old = sys.spu2().trans_handlers[ch];
                sys.spu2().trans_handlers[ch] = IntrHandler { function: a1, gp, arg: 0 };
                v0 = old.function;
            }
            22 => {}
            23 | 24 | 25 => {}
            26 => {
                // sceSdSetTransIntrHandler(channel, func, arg)
                let ch = (a0 & 1) as usize;
                let old = sys.spu2().trans_handlers[ch];
                sys.spu2().trans_handlers[ch] = IntrHandler { function: a1, gp, arg: a2 };
                v0 = old.function;
            }
            27 => {
                let old = sys.spu2().spu2_handler;
                sys.spu2().spu2_handler = IntrHandler { function: a0, gp, arg: a1 };
                v0 = old.function;
            }
            28 => v0 = sys.spu2().trans_handlers[(a0 & 1) as usize].arg,
            29 => v0 = sys.spu2().spu2_handler.arg,
            30 => {
                sys.spu2().stop_block_trans((a0 & 1) as usize);
            }
            31 => {}
            _ => {
                if !self.seen_unknown.contains(&ordinal) {
                    self.seen_unknown.push(ordinal);
                    let m = format!("[IOP] libsd: ordinal {ordinal} non gere (v0=0)");
                    sys.host().log(LogLevel::Warning, &m);
                }
            }
        }
        cpu.gpr[2] = v0;
        true
    }
}

/// Argument n (0 = a0) read on the stack for calls with more than 4 arguments
/// (the 5th is at sp+16).
fn cpu_stack_arg(sys: &mut dyn IopSystem, cpu: &IopCpuState, n: u32) -> u32 {
    sys.mem().read32(cpu.gpr[29].wrapping_add(n * 4))
}
