// Port of ps2xIOP/ps2recomp, GPL-3.0-or-later
// C++ source: src/emulator/core/iop_cpu.h and iop_cpu.cpp (namespace ps2x::iop::detail).

//! R3000A interpreter of the PS2 IOP (MIPS I instruction set + minimal COP0).
//!
//! 1:1 structure with `IopCpuCore` (C++). The memory is not stored in the core:
//! it is passed to each call of [`IopCpuCore::execute_instruction`].
//!
//! # Semantics taken from the reference
//! - Branch delay: the instruction following a branch executes, then `pc`
//!   takes the target. A branch placed in a delay slot is ignored.
//! - Deferred load: LB, LBU, LH, LHU, LW, LWL, LWR and MFC0 write their register
//!   only after the next instruction, unless that one writes the same register.
//! - Deviations kept identical (the reference reads `rs` after the link write):
//!   JALR, BLTZAL and BGEZAL read `rs` after the write of `$31` / `rd`.
//! - PC and address arithmetic modulo 2^32 (`wrapping_*`), as in the unsigned C++.

use super::memory::IopMemory;

/// Complete state of an R3000A core (equivalent of `IopCpuState`).
#[derive(Clone, Debug, Default)]
pub struct IopCpuState {
    pub gpr: [u32; 32],
    pub hi: u32,
    pub lo: u32,
    pub pc: u32,
    pub cop0: [u32; 32],
    pub pending_load_reg: u32,
    pub pending_load_value: u32,
    pub pending_load: bool,
    pub branch_pending: bool,
    pub branch_target: u32,
    pub stopped: bool,
    pub yielded: bool,
    pub exception: bool,
}

/// R3000A execution core (equivalent of `IopCpuCore`). No state of its own.
#[derive(Clone, Copy, Debug, Default)]
pub struct IopCpuCore;

/// Index COP0 : BadVAddr.
const COP0_BADVADDR: usize = 8;
/// Index COP0 : Status (SR).
const COP0_STATUS: usize = 12;
/// Index COP0 : Cause.
const COP0_CAUSE: usize = 13;
/// Index COP0 : EPC.
const COP0_EPC: usize = 14;

/// Reads `gpr[reg]` (register masked to 5 bits, hence always within bounds).
fn gpr(cpu: &IopCpuState, reg: u32) -> u32 {
    cpu.gpr[(reg & 31) as usize]
}

/// Signed 32-bit result: `None` if `value` overflows (overflowAdd / overflowSub tests of the C++).
fn signed_result(value: i64) -> Option<u32> {
    if value > i64::from(i32::MAX) || value < i64::from(i32::MIN) {
        None
    } else {
        Some(value as i32 as u32)
    }
}

/// Target of a relative branch: next PC + (signed offset << 2).
fn branch_target(next_pc: u32, simm: i32) -> u32 {
    next_pc.wrapping_add((simm as u32).wrapping_shl(2))
}

/// Equivalent of the `branch` lambda of the C++.
fn branch_if(
    condition: bool,
    next_pc: u32,
    simm: i32,
    new_branch: &mut bool,
    new_branch_target: &mut u32,
) {
    if condition {
        *new_branch = true;
        *new_branch_target = branch_target(next_pc, simm);
    }
}

/// Target of a J/JAL jump: high bits of the next PC + 26-bit index << 2.
fn jump_target(next_pc: u32, instruction: u32) -> u32 {
    (next_pc & 0xF000_0000) | ((instruction & 0x03FF_FFFF) << 2)
}

impl IopCpuCore {
    /// Creates the core (equivalent of the C++ constructor).
    pub fn new() -> Self {
        IopCpuCore
    }

    /// Writes `value` into `gpr[reg]`; `r0` is ignored. Records the register written.
    fn write_register(cpu: &mut IopCpuState, reg: u32, value: u32, written_reg: &mut u32) {
        if reg == 0 {
            return;
        }
        if let Some(slot) = cpu.gpr.get_mut(reg as usize) {
            *slot = value;
            *written_reg = reg;
        }
    }

    /// Schedules a deferred load (ignored for `r0`).
    fn schedule_load(reg: u32, value: u32, scheduled: &mut Option<(u32, u32)>) {
        if reg == 0 {
            return;
        }
        *scheduled = Some((reg, value));
    }

    /// Enters an exception (equivalent of `raiseException`). The vector is `0x80000080`,
    /// or `0xBFC00180` if the BEV bit (bit 22) of SR is 1.
    pub fn raise_exception(
        &self,
        cpu: &mut IopCpuState,
        code: u32,
        fault_pc: u32,
        delay_slot: bool,
        bad_address: Option<u32>,
    ) {
        let mut cause = cpu.cop0[COP0_CAUSE] & !0x7C;
        cause |= (code & 0x1F) << 2;
        if delay_slot {
            cause |= 0x8000_0000;
            cpu.cop0[COP0_EPC] = fault_pc.wrapping_sub(4);
        } else {
            cause &= !0x8000_0000;
            cpu.cop0[COP0_EPC] = fault_pc;
        }
        cpu.cop0[COP0_CAUSE] = cause;
        if let Some(address) = bad_address {
            cpu.cop0[COP0_BADVADDR] = address;
        }
        let status = cpu.cop0[COP0_STATUS];
        cpu.cop0[COP0_STATUS] = (status & !0x3F) | (status.wrapping_shl(2) & 0x3F);
        cpu.pc = if (status & (1u32 << 22)) != 0 {
            0xBFC0_0180
        } else {
            0x8000_0080
        };
        cpu.branch_pending = false;
        cpu.pending_load = false;
        cpu.exception = true;
    }

    /// Executes ONE instruction at `cpu.pc`. Returns `!cpu.stopped`.
    pub fn execute_instruction(&self, cpu: &mut IopCpuState, mem: &mut IopMemory) -> bool {
        let pc = cpu.pc;
        let instruction = mem.read32(pc);
        let was_delay_slot = cpu.branch_pending;
        let prior_branch_target = cpu.branch_target;

        cpu.branch_pending = false;
        cpu.exception = false;
        cpu.yielded = false;

        let opcode = instruction >> 26;
        let rs = (instruction >> 21) & 31;
        let rt = (instruction >> 16) & 31;
        let rd = (instruction >> 11) & 31;
        let sa = (instruction >> 6) & 31;
        let funct = instruction & 63;
        let imm = instruction & 0xFFFF;
        let simm: i32 = i32::from(imm as u16 as i16);
        let next_pc = pc.wrapping_add(4);

        // Values read before any write of the instruction (as in the C++; JALR, BLTZAL
        // and BGEZAL explicitly re-read `cpu.gpr` after the link write).
        let rs_val = gpr(cpu, rs);
        let rt_val = gpr(cpu, rt);

        let mut written_reg: u32 = 0;
        let mut scheduled_load: Option<(u32, u32)> = None;
        let mut new_branch = false;
        let mut new_branch_target: u32 = 0;

        match opcode {
            0x00 => match funct {
                0x00 => Self::write_register(
                    cpu,
                    rd,
                    rt_val.wrapping_shl(sa),
                    &mut written_reg,
                ),
                0x02 => Self::write_register(
                    cpu,
                    rd,
                    rt_val.wrapping_shr(sa),
                    &mut written_reg,
                ),
                0x03 => Self::write_register(
                    cpu,
                    rd,
                    (rt_val as i32).wrapping_shr(sa) as u32,
                    &mut written_reg,
                ),
                0x04 => Self::write_register(
                    cpu,
                    rd,
                    rt_val.wrapping_shl(rs_val & 31),
                    &mut written_reg,
                ),
                0x06 => Self::write_register(
                    cpu,
                    rd,
                    rt_val.wrapping_shr(rs_val & 31),
                    &mut written_reg,
                ),
                0x07 => Self::write_register(
                    cpu,
                    rd,
                    (rt_val as i32).wrapping_shr(rs_val & 31) as u32,
                    &mut written_reg,
                ),
                0x08 => {
                    new_branch = true;
                    new_branch_target = rs_val;
                }
                0x09 => {
                    let link = if rd != 0 { rd } else { 31 };
                    Self::write_register(cpu, link, pc.wrapping_add(8), &mut written_reg);
                    new_branch = true;
                    new_branch_target = gpr(cpu, rs);
                }
                0x0C => self.raise_exception(cpu, 8, pc, was_delay_slot, None),
                0x0D => self.raise_exception(cpu, 9, pc, was_delay_slot, None),
                0x10 => {
                    let hi = cpu.hi;
                    Self::write_register(cpu, rd, hi, &mut written_reg);
                }
                0x11 => cpu.hi = rs_val,
                0x12 => {
                    let lo = cpu.lo;
                    Self::write_register(cpu, rd, lo, &mut written_reg);
                }
                0x13 => cpu.lo = rs_val,
                0x18 => {
                    let result = i64::from(rs_val as i32) * i64::from(rt_val as i32);
                    cpu.lo = result as u32;
                    cpu.hi = ((result as u64) >> 32) as u32;
                }
                0x19 => {
                    let result = u64::from(rs_val).wrapping_mul(u64::from(rt_val));
                    cpu.lo = result as u32;
                    cpu.hi = (result >> 32) as u32;
                }
                0x1A => {
                    let lhs = rs_val as i32;
                    let rhs = rt_val as i32;
                    if rhs == 0 {
                        cpu.lo = if lhs >= 0 { 0xFFFF_FFFF } else { 1 };
                        cpu.hi = lhs as u32;
                    } else if lhs == i32::MIN && rhs == -1 {
                        cpu.lo = lhs as u32;
                        cpu.hi = 0;
                    } else {
                        cpu.lo = (lhs / rhs) as u32;
                        cpu.hi = (lhs % rhs) as u32;
                    }
                }
                0x1B => {
                    if rt_val == 0 {
                        cpu.lo = 0xFFFF_FFFF;
                        cpu.hi = rs_val;
                    } else {
                        cpu.lo = rs_val / rt_val;
                        cpu.hi = rs_val % rt_val;
                    }
                }
                0x20 => {
                    let result = i64::from(rs_val as i32) + i64::from(rt_val as i32);
                    match signed_result(result) {
                        Some(value) => Self::write_register(cpu, rd, value, &mut written_reg),
                        None => self.raise_exception(cpu, 12, pc, was_delay_slot, None),
                    }
                }
                0x21 => Self::write_register(
                    cpu,
                    rd,
                    rs_val.wrapping_add(rt_val),
                    &mut written_reg,
                ),
                0x22 => {
                    let result = i64::from(rs_val as i32) - i64::from(rt_val as i32);
                    match signed_result(result) {
                        Some(value) => Self::write_register(cpu, rd, value, &mut written_reg),
                        None => self.raise_exception(cpu, 12, pc, was_delay_slot, None),
                    }
                }
                0x23 => Self::write_register(
                    cpu,
                    rd,
                    rs_val.wrapping_sub(rt_val),
                    &mut written_reg,
                ),
                0x24 => Self::write_register(cpu, rd, rs_val & rt_val, &mut written_reg),
                0x25 => Self::write_register(cpu, rd, rs_val | rt_val, &mut written_reg),
                0x26 => Self::write_register(cpu, rd, rs_val ^ rt_val, &mut written_reg),
                0x27 => Self::write_register(cpu, rd, !(rs_val | rt_val), &mut written_reg),
                0x2A => Self::write_register(
                    cpu,
                    rd,
                    u32::from((rs_val as i32) < (rt_val as i32)),
                    &mut written_reg,
                ),
                0x2B => Self::write_register(
                    cpu,
                    rd,
                    u32::from(rs_val < rt_val),
                    &mut written_reg,
                ),
                _ => self.raise_exception(cpu, 10, pc, was_delay_slot, None),
            },
            0x01 => match rt {
                0x00 => branch_if(
                    (rs_val as i32) < 0,
                    next_pc,
                    simm,
                    &mut new_branch,
                    &mut new_branch_target,
                ),
                0x01 => branch_if(
                    (rs_val as i32) >= 0,
                    next_pc,
                    simm,
                    &mut new_branch,
                    &mut new_branch_target,
                ),
                0x10 => {
                    Self::write_register(cpu, 31, pc.wrapping_add(8), &mut written_reg);
                    // Read after the link write, as in the C++.
                    let condition = (gpr(cpu, rs) as i32) < 0;
                    branch_if(condition, next_pc, simm, &mut new_branch, &mut new_branch_target);
                }
                0x11 => {
                    Self::write_register(cpu, 31, pc.wrapping_add(8), &mut written_reg);
                    // Read after the link write, as in the C++.
                    let condition = (gpr(cpu, rs) as i32) >= 0;
                    branch_if(condition, next_pc, simm, &mut new_branch, &mut new_branch_target);
                }
                _ => self.raise_exception(cpu, 10, pc, was_delay_slot, None),
            },
            0x02 => {
                new_branch = true;
                new_branch_target = jump_target(next_pc, instruction);
            }
            0x03 => {
                Self::write_register(cpu, 31, pc.wrapping_add(8), &mut written_reg);
                new_branch = true;
                new_branch_target = jump_target(next_pc, instruction);
            }
            0x04 => branch_if(
                rs_val == rt_val,
                next_pc,
                simm,
                &mut new_branch,
                &mut new_branch_target,
            ),
            0x05 => branch_if(
                rs_val != rt_val,
                next_pc,
                simm,
                &mut new_branch,
                &mut new_branch_target,
            ),
            0x06 => branch_if(
                (rs_val as i32) <= 0,
                next_pc,
                simm,
                &mut new_branch,
                &mut new_branch_target,
            ),
            0x07 => branch_if(
                (rs_val as i32) > 0,
                next_pc,
                simm,
                &mut new_branch,
                &mut new_branch_target,
            ),
            0x08 => {
                let result = i64::from(rs_val as i32) + i64::from(simm);
                match signed_result(result) {
                    Some(value) => Self::write_register(cpu, rt, value, &mut written_reg),
                    None => self.raise_exception(cpu, 12, pc, was_delay_slot, None),
                }
            }
            0x09 => Self::write_register(
                cpu,
                rt,
                rs_val.wrapping_add(simm as u32),
                &mut written_reg,
            ),
            0x0A => Self::write_register(
                cpu,
                rt,
                u32::from((rs_val as i32) < simm),
                &mut written_reg,
            ),
            0x0B => Self::write_register(
                cpu,
                rt,
                u32::from(rs_val < simm as u32),
                &mut written_reg,
            ),
            0x0C => Self::write_register(cpu, rt, rs_val & imm, &mut written_reg),
            0x0D => Self::write_register(cpu, rt, rs_val | imm, &mut written_reg),
            0x0E => Self::write_register(cpu, rt, rs_val ^ imm, &mut written_reg),
            0x0F => Self::write_register(cpu, rt, imm << 16, &mut written_reg),
            0x10 => {
                // Coprocessor 0: rs = sub-operation (MFC0, MTC0, RFE).
                if rs == 0x00 {
                    let value = cpu.cop0[(rd & 31) as usize];
                    Self::schedule_load(rt, value, &mut scheduled_load);
                } else if rs == 0x04 {
                    cpu.cop0[(rd & 31) as usize] = rt_val;
                } else if rs == 0x10 && funct == 0x10 {
                    let status = cpu.cop0[COP0_STATUS];
                    cpu.cop0[COP0_STATUS] = (status & !0x0F) | ((status >> 2) & 0x0F);
                } else {
                    self.raise_exception(cpu, 10, pc, was_delay_slot, None);
                }
            }
            0x20 | 0x24 => {
                let address = rs_val.wrapping_add(simm as u32);
                let value = mem.read8(address);
                let loaded = if opcode == 0x20 {
                    (value as i8) as i32 as u32
                } else {
                    u32::from(value)
                };
                Self::schedule_load(rt, loaded, &mut scheduled_load);
            }
            0x21 | 0x25 => {
                let address = rs_val.wrapping_add(simm as u32);
                if (address & 1) != 0 {
                    self.raise_exception(cpu, 4, pc, was_delay_slot, Some(address));
                } else {
                    let value = mem.read16(address);
                    let loaded = if opcode == 0x21 {
                        (value as i16) as i32 as u32
                    } else {
                        u32::from(value)
                    };
                    Self::schedule_load(rt, loaded, &mut scheduled_load);
                }
            }
            0x22 => {
                // LWL
                let address = rs_val.wrapping_add(simm as u32);
                let memory = mem.read32(address & !3);
                let old = rt_val;
                const MASKS: [u32; 4] = [0x00FF_FFFF, 0x0000_FFFF, 0x0000_00FF, 0x0000_0000];
                const SHIFTS: [u32; 4] = [24, 16, 8, 0];
                let index = (address & 3) as usize;
                let loaded = (old & MASKS[index]) | memory.wrapping_shl(SHIFTS[index]);
                Self::schedule_load(rt, loaded, &mut scheduled_load);
            }
            0x23 => {
                // LW
                let address = rs_val.wrapping_add(simm as u32);
                if (address & 3) != 0 {
                    self.raise_exception(cpu, 4, pc, was_delay_slot, Some(address));
                } else {
                    let value = mem.read32(address);
                    Self::schedule_load(rt, value, &mut scheduled_load);
                }
            }
            0x26 => {
                // LWR
                let address = rs_val.wrapping_add(simm as u32);
                let memory = mem.read32(address & !3);
                let old = rt_val;
                const MASKS: [u32; 4] = [0x0000_0000, 0xFF00_0000, 0xFFFF_0000, 0xFFFF_FF00];
                const SHIFTS: [u32; 4] = [0, 8, 16, 24];
                let index = (address & 3) as usize;
                let loaded = (old & MASKS[index]) | memory.wrapping_shr(SHIFTS[index]);
                Self::schedule_load(rt, loaded, &mut scheduled_load);
            }
            0x28 => {
                // SB
                let address = rs_val.wrapping_add(simm as u32);
                mem.write8(address, rt_val as u8);
            }
            0x29 => {
                // SH
                let address = rs_val.wrapping_add(simm as u32);
                if (address & 1) != 0 {
                    self.raise_exception(cpu, 5, pc, was_delay_slot, Some(address));
                } else {
                    mem.write16(address, rt_val as u16);
                }
            }
            0x2A => {
                // SWL
                let address = rs_val.wrapping_add(simm as u32);
                let aligned = address & !3;
                let old = mem.read32(aligned);
                let value = rt_val;
                let result = match address & 3 {
                    0 => (old & 0xFFFF_FF00) | (value >> 24),
                    1 => (old & 0xFFFF_0000) | (value >> 16),
                    2 => (old & 0xFF00_0000) | (value >> 8),
                    _ => value,
                };
                mem.write32(aligned, result);
            }
            0x2B => {
                // SW
                let address = rs_val.wrapping_add(simm as u32);
                if (address & 3) != 0 {
                    self.raise_exception(cpu, 5, pc, was_delay_slot, Some(address));
                } else {
                    mem.write32(address, rt_val);
                }
            }
            0x2E => {
                // SWR
                let address = rs_val.wrapping_add(simm as u32);
                let aligned = address & !3;
                let old = mem.read32(aligned);
                let value = rt_val;
                let result = match address & 3 {
                    0 => value,
                    1 => (old & 0x0000_00FF) | (value << 8),
                    2 => (old & 0x0000_FFFF) | (value << 16),
                    _ => (old & 0x00FF_FFFF) | (value << 24),
                };
                mem.write32(aligned, result);
            }
            _ => self.raise_exception(cpu, 10, pc, was_delay_slot, None),
        }

        cpu.gpr[0] = 0;
        if cpu.exception {
            return !cpu.stopped;
        }

        if cpu.pending_load {
            let pending_reg = cpu.pending_load_reg;
            let pending_value = cpu.pending_load_value;
            if pending_reg != 0 && pending_reg != written_reg {
                if let Some(slot) = cpu.gpr.get_mut(pending_reg as usize) {
                    *slot = pending_value;
                }
            }
            cpu.pending_load = false;
        }
        if let Some((reg, value)) = scheduled_load {
            cpu.pending_load = true;
            cpu.pending_load_reg = reg;
            cpu.pending_load_value = value;
        }
        cpu.gpr[0] = 0;

        if was_delay_slot {
            cpu.pc = prior_branch_target;
            cpu.branch_pending = false;
        } else {
            cpu.pc = next_pc;
            cpu.branch_pending = new_branch;
            cpu.branch_target = new_branch_target;
        }
        !cpu.stopped
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Start address of the test programs (RAM).
    const PC: u32 = 0x0000_1000;

    /// Encodage type I : op(6) rs(5) rt(5) imm(16).
    fn i_type(op: u32, rs: u32, rt: u32, imm: u32) -> u32 {
        (op << 26) | (rs << 21) | (rt << 16) | (imm & 0xFFFF)
    }

    /// R-type encoding: rs rt rd sa funct.
    fn r_type(rs: u32, rt: u32, rd: u32, sa: u32, funct: u32) -> u32 {
        (rs << 21) | (rt << 16) | (rd << 11) | (sa << 6) | funct
    }

    /// Writes a program starting at `PC` and returns an initial state pointing to it.
    fn setup(mem: &mut IopMemory, words: &[u32]) -> IopCpuState {
        for (i, word) in words.iter().enumerate() {
            mem.write32(PC + (i as u32) * 4, *word);
        }
        IopCpuState {
            pc: PC,
            ..IopCpuState::default()
        }
    }

    #[test]
    fn addiu_then_lw_has_load_delay() {
        let core = IopCpuCore::new();
        let mut mem = IopMemory::new();
        mem.write32(0x2000, 0xDEAD_BEEF);
        let mut cpu = setup(
            &mut mem,
            &[
                i_type(0x09, 0, 8, 0x2000), // addiu $t0, $zero, 0x2000
                i_type(0x23, 8, 9, 0),      // lw    $t1, 0($t0)
                i_type(0x09, 9, 10, 0),     // addiu $t2, $t1, 0 (reads the old $t1)
            ],
        );

        assert!(core.execute_instruction(&mut cpu, &mut mem));
        assert_eq!(cpu.gpr[8], 0x2000);
        assert_eq!(cpu.pc, PC + 4);

        assert!(core.execute_instruction(&mut cpu, &mut mem));
        assert_eq!(cpu.gpr[9], 0, "the LW load is not yet visible");
        assert!(cpu.pending_load);
        assert_eq!(cpu.pending_load_reg, 9);
        assert_eq!(cpu.pending_load_value, 0xDEAD_BEEF);

        assert!(core.execute_instruction(&mut cpu, &mut mem));
        assert_eq!(cpu.gpr[10], 0, "the next instruction reads the old value");
        assert_eq!(cpu.gpr[9], 0xDEAD_BEEF, "the deferred load is applied");
        assert!(!cpu.pending_load);
    }

    #[test]
    fn beq_executes_delay_slot() {
        let core = IopCpuCore::new();
        let mut mem = IopMemory::new();
        let mut cpu = setup(
            &mut mem,
            &[
                i_type(0x04, 0, 0, 2),  // beq $zero, $zero, +2 -> PC+4+8 = PC+12
                i_type(0x09, 0, 1, 7),  // delay slot : addiu $at, $zero, 7
                i_type(0x09, 0, 2, 9),  // jump: addiu $v0, $zero, 9 (PC+8)
                i_type(0x09, 0, 3, 5),  // target: addiu $v1, $zero, 5 (PC+12)
            ],
        );

        assert!(core.execute_instruction(&mut cpu, &mut mem));
        assert!(cpu.branch_pending);
        assert_eq!(cpu.branch_target, PC + 12);
        assert_eq!(cpu.pc, PC + 4);

        assert!(core.execute_instruction(&mut cpu, &mut mem));
        assert_eq!(cpu.gpr[1], 7, "the delay slot executes");
        assert_eq!(cpu.gpr[2], 0);
        assert_eq!(cpu.pc, PC + 12);
        assert!(!cpu.branch_pending);

        assert!(core.execute_instruction(&mut cpu, &mut mem));
        assert_eq!(cpu.gpr[3], 5);
        assert_eq!(cpu.gpr[2], 0, "the skipped instruction is never executed");
    }

    #[test]
    fn syscall_raises_exception_8() {
        let core = IopCpuCore::new();
        let mut mem = IopMemory::new();
        let mut cpu = setup(&mut mem, &[0x0000_000C]); // syscall

        assert!(core.execute_instruction(&mut cpu, &mut mem));
        assert!(cpu.exception);
        assert_eq!((cpu.cop0[COP0_CAUSE] >> 2) & 0x1F, 8);
        assert_eq!(cpu.cop0[COP0_EPC], PC);
        assert_eq!(cpu.pc, 0x8000_0080);
        assert_eq!(cpu.cop0[COP0_CAUSE] & 0x8000_0000, 0);
    }

    #[test]
    fn add_overflow_raises_exception_12() {
        let core = IopCpuCore::new();
        let mut mem = IopMemory::new();
        let mut cpu = setup(&mut mem, &[r_type(1, 2, 3, 0, 0x20)]); // add $v1, $at, $v0
        cpu.gpr[1] = 0x7FFF_FFFF;
        cpu.gpr[2] = 1;

        assert!(core.execute_instruction(&mut cpu, &mut mem));
        assert!(cpu.exception);
        assert_eq!((cpu.cop0[COP0_CAUSE] >> 2) & 0x1F, 12);
        assert_eq!(cpu.gpr[3], 0, "the register is not written on overflow");
    }

    #[test]
    fn unaligned_lw_raises_address_error() {
        let core = IopCpuCore::new();
        let mut mem = IopMemory::new();
        let mut cpu = setup(&mut mem, &[i_type(0x23, 0, 1, 1)]); // lw $at, 1($zero)

        assert!(core.execute_instruction(&mut cpu, &mut mem));
        assert!(cpu.exception);
        assert_eq!((cpu.cop0[COP0_CAUSE] >> 2) & 0x1F, 4);
        assert_eq!(cpu.cop0[COP0_BADVADDR], 1);
    }
}

// ------------------------------------------------------------ IOP instant
impl IopCpuState {
    pub fn snap_write(&self, w: &mut crate::snapshot::W) {
        for v in self.gpr.iter().chain(self.cop0.iter()) {
            w.u32(*v);
        }
        w.u32(self.hi);
        w.u32(self.lo);
        w.u32(self.pc);
        w.u32(self.pending_load_reg);
        w.u32(self.pending_load_value);
        w.bool(self.pending_load);
        w.bool(self.branch_pending);
        w.u32(self.branch_target);
        w.bool(self.stopped);
        w.bool(self.yielded);
        w.bool(self.exception);
    }

    pub fn snap_read(r: &mut crate::snapshot::R) -> std::io::Result<Self> {
        let mut c = IopCpuState::default();
        for v in c.gpr.iter_mut() {
            *v = r.u32()?;
        }
        for v in c.cop0.iter_mut() {
            *v = r.u32()?;
        }
        c.hi = r.u32()?;
        c.lo = r.u32()?;
        c.pc = r.u32()?;
        c.pending_load_reg = r.u32()?;
        c.pending_load_value = r.u32()?;
        c.pending_load = r.bool()?;
        c.branch_pending = r.bool()?;
        c.branch_target = r.u32()?;
        c.stopped = r.bool()?;
        c.yielded = r.bool()?;
        c.exception = r.bool()?;
        Ok(c)
    }
}
