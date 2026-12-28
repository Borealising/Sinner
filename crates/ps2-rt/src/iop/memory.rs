// Port of ps2xIOP/ps2recomp, GPL-3.0-or-later
// C++ source: src/emulator/core/iop_memory.h and iop_memory.cpp (namespace ps2x::iop::detail).

//! PS2 IOP memory: 2 MB RAM, 1 KB scratchpad, hardware registers
//! (interrupts, SPU2 DMA) and heap management (allocate / free).
//!
//! 1:1 structure with the C++ class `IopMemory`. Differences in form only:
//! - `readRam(addr, void*, size)` becomes `read_ram(addr, &mut [u8]) -> bool`
//!   (the size is the length of the slice).
//! - `readString` returns a `String` (`from_utf8_lossy` of the bytes read).
//! - No default arguments: `allocate(size, 16, None)` replaces
//!   `allocate(size)`.
//! - The unsigned C++ overflows are reproduced with `wrapping_*`.

use std::collections::HashMap;
use std::ops::Range;

/// Address of the I_STAT register (interrupt status).
const INT_STATUS_ADDR: u32 = 0x1F80_1070;
/// Address of the I_MASK register.
const INT_MASK_ADDR: u32 = 0x1F80_1074;
/// Address of the interrupt control register.
const INT_CONTROL_ADDR: u32 = 0x1F80_1078;

/// CHCR of the SPU0 DMA (channel 4).
const DMA_SPU0_CHCR: u32 = 0x1F80_10C8;
/// CHCR of the SPU1 DMA (channel 5).
const DMA_SPU1_CHCR: u32 = 0x1F80_1508;
/// CHCR bit 24: start of the transfer.
const DMA_START: u32 = 1 << 24;
/// Interrupt number raised at the end of the SPU0 DMA (kDmaSpu0Irq).
const DMA_SPU0_IRQ: i32 = 0x24;
/// Interrupt number raised at the end of the SPU1 DMA (kDmaSpu1Irq).
const DMA_SPU1_IRQ: i32 = 0x28;

/// SPU2 status register of core 0 (0x1F900344 in the C++).
const SPU_STATUS_BASE: u32 = 0x1F90_0344;
/// Offset between the status registers of the two SPU2 cores.
const SPU_CORE_STRIDE: u32 = 0x400;

/// RAM size as `usize`, for index computations.
const RAM_LEN: usize = IopMemory::RAM_SIZE as usize;
/// Scratchpad size as `usize`.
const SCRATCH_LEN: usize = IopMemory::SCRATCH_SIZE as usize;

/// Aligns `value` upwards to `alignment` (power of 2), modulo 2^32 as the C++.
fn align_up(value: u32, alignment: u32) -> u32 {
    value.wrapping_add(alignment - 1) & !(alignment - 1)
}

/// Byte range `[address, address + size)` if it fits entirely in the RAM.
/// Equivalent of the `phys > RamSize || size > RamSize - phys` tests of the C++.
fn ram_range(address: u32, size: usize) -> Option<Range<usize>> {
    let start = address as usize;
    if start > RAM_LEN || size > RAM_LEN - start {
        None
    } else {
        Some(start..start + size)
    }
}

/// Block allocated in the heap (equivalent of `IopMemory::Allocation`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Allocation {
    pub address: u32,
    pub size: u32,
}

/// Pending DMA start (equivalent of `IopMemory::DmaStart`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DmaStart {
    /// Interrupt number to raise at the end of the transfer.
    pub irq: i32,
    /// Simulated delay, in cycles, before the end of the transfer (at least 64).
    pub delay_cycles: u64,
}

/// IOP memory (equivalent of the `IopMemory` class).
pub struct IopMemory {
    ram: Vec<u8>,
    owned: Vec<u8>,
    scratch: Vec<u8>,
    hardware: HashMap<u32, u32>,
    allocations: Vec<Allocation>,
    heap_cursor: u32,
    interrupt_status: u32,
    interrupt_mask: u32,
    interrupt_control: u32,
    dma_start: Option<DmaStart>,
}

impl IopMemory {
    pub const RAM_SIZE: u32 = 2 * 1024 * 1024;
    pub const SCRATCH_BASE: u32 = 0x1F80_0000;
    pub const SCRATCH_SIZE: u32 = 0x400;
    pub const HARDWARE_BASE: u32 = 0x1F80_1000;
    pub const HARDWARE_END: u32 = 0x1F90_0000;
    pub const SPU2_BASE: u32 = 0x1F90_0000;
    pub const SPU2_END: u32 = 0x1FA0_0000;
    pub const SIF_BASE: u32 = 0x1D00_0000;
    pub const SIF_END: u32 = 0x1D00_1000;
    pub const HEAP_BASE: u32 = 0x0014_0000; // IOPSOUND.IRX occupies 0x10000..0x132670 (1 MB bss): heap moved (C++ ref.: 0x120000)
    pub const HEAP_LIMIT: u32 = 0x001F_0000;

    /// Creates a memory reset to zero (equivalent of the C++ constructor).
    pub fn new() -> Self {
        Self {
            ram: vec![0u8; RAM_LEN],
            owned: vec![0u8; RAM_LEN],
            scratch: vec![0u8; SCRATCH_LEN],
            hardware: HashMap::new(),
            allocations: Vec::new(),
            heap_cursor: Self::HEAP_BASE,
            interrupt_status: 0,
            interrupt_mask: 0,
            interrupt_control: 1,
            dma_start: None,
        }
    }

    /// Resets the memory to its initial state (RAM, scratchpad, registers, heap, DMA).
    pub fn reset(&mut self) {
        self.ram.fill(0);
        self.owned.fill(0);
        self.scratch.fill(0);
        self.hardware.clear();
        self.allocations.clear();
        self.heap_cursor = Self::HEAP_BASE;
        self.interrupt_status = 0;
        self.interrupt_mask = 0;
        self.interrupt_control = 1;
        self.dma_start = None;
    }

    /// Physical address: mask `0x1FFFFFFF` (KSEG0, KSEG1 and KUSEG coincide).
    pub const fn physical_address(address: u32) -> u32 {
        address & 0x1FFF_FFFF
    }

    /// Reads a byte. Outside RAM and scratchpad, reads the hardware register containing the byte.
    pub fn read8(&self, address: u32) -> u8 {
        let phys = Self::physical_address(address);
        if phys < Self::RAM_SIZE {
            return self.ram[phys as usize];
        }
        if phys >= Self::SCRATCH_BASE && phys < Self::SCRATCH_BASE + Self::SCRATCH_SIZE {
            return self.scratch[(phys - Self::SCRATCH_BASE) as usize];
        }
        let value = self.read_hardware32(phys & !3);
        (value >> ((phys & 3) * 8)) as u8
    }

    /// Reads a little-endian halfword. May be unaligned.
    pub fn read16(&self, address: u32) -> u16 {
        let phys = Self::physical_address(address);
        if phys.wrapping_add(1) < Self::RAM_SIZE {
            let p = phys as usize;
            return u16::from_le_bytes([self.ram[p], self.ram[p + 1]]);
        }
        u16::from(self.read8(address))
            | (u16::from(self.read8(address.wrapping_add(1))) << 8)
    }

    /// Reads a little-endian word. May be unaligned (composed byte by byte).
    pub fn read32(&self, address: u32) -> u32 {
        let phys = Self::physical_address(address);
        if (phys & 3) == 0 && phys.wrapping_add(3) < Self::RAM_SIZE {
            let p = phys as usize;
            return u32::from_le_bytes([
                self.ram[p],
                self.ram[p + 1],
                self.ram[p + 2],
                self.ram[p + 3],
            ]);
        }
        if (phys & 3) == 0
            && phys >= Self::SCRATCH_BASE
            && phys.wrapping_add(3) < Self::SCRATCH_BASE + Self::SCRATCH_SIZE
        {
            let p = (phys - Self::SCRATCH_BASE) as usize;
            return u32::from_le_bytes([
                self.scratch[p],
                self.scratch[p + 1],
                self.scratch[p + 2],
                self.scratch[p + 3],
            ]);
        }
        if (phys & 3) == 0 && self.is_hardware_address(phys) {
            return self.read_hardware32(phys);
        }
        u32::from(self.read8(address))
            | (u32::from(self.read8(address.wrapping_add(1))) << 8)
            | (u32::from(self.read8(address.wrapping_add(2))) << 16)
            | (u32::from(self.read8(address.wrapping_add(3))) << 24)
    }

    /// Writes a byte. Outside RAM and scratchpad, rewrites the hardware word containing the byte.
    pub fn write8(&mut self, address: u32, value: u8) {
        let phys = Self::physical_address(address);
        if phys < Self::RAM_SIZE {
            self.ram[phys as usize] = value;
            self.mark_owned(phys, 1);
            return;
        }
        if phys >= Self::SCRATCH_BASE && phys < Self::SCRATCH_BASE + Self::SCRATCH_SIZE {
            self.scratch[(phys - Self::SCRATCH_BASE) as usize] = value;
            return;
        }
        let aligned = phys & !3;
        let mut current = self.read_hardware32(aligned);
        let shift = (phys & 3) * 8;
        current = (current & !(0xFFu32 << shift)) | (u32::from(value) << shift);
        self.write_hardware32(aligned, current);
    }

    /// Writes a little-endian halfword. May be unaligned.
    pub fn write16(&mut self, address: u32, value: u16) {
        let phys = Self::physical_address(address);
        if phys.wrapping_add(1) < Self::RAM_SIZE {
            let p = phys as usize;
            self.ram[p..p + 2].copy_from_slice(&value.to_le_bytes());
            self.mark_owned(phys, 2);
            return;
        }
        self.write8(address, value as u8);
        self.write8(address.wrapping_add(1), (value >> 8) as u8);
    }

    /// Writes a little-endian word. May be unaligned.
    pub fn write32(&mut self, address: u32, value: u32) {
        let phys = Self::physical_address(address);
        if (phys & 3) == 0 && phys.wrapping_add(3) < Self::RAM_SIZE {
            let p = phys as usize;
            self.ram[p..p + 4].copy_from_slice(&value.to_le_bytes());
            self.mark_owned(phys, 4);
            return;
        }
        if (phys & 3) == 0
            && phys >= Self::SCRATCH_BASE
            && phys.wrapping_add(3) < Self::SCRATCH_BASE + Self::SCRATCH_SIZE
        {
            let p = (phys - Self::SCRATCH_BASE) as usize;
            self.scratch[p..p + 4].copy_from_slice(&value.to_le_bytes());
            return;
        }
        if (phys & 3) == 0 {
            self.write_hardware32(phys, value);
            return;
        }
        self.write8(address, value as u8);
        self.write8(address.wrapping_add(1), (value >> 8) as u8);
        self.write8(address.wrapping_add(2), (value >> 16) as u8);
        self.write8(address.wrapping_add(3), (value >> 24) as u8);
    }

    /// Copies `destination.len()` bytes from the RAM. `false` if the range leaves the RAM.
    pub fn read_ram(&self, address: u32, destination: &mut [u8]) -> bool {
        match ram_range(Self::physical_address(address), destination.len()) {
            Some(range) => {
                destination.copy_from_slice(&self.ram[range]);
                true
            }
            None => false,
        }
    }

    /// Copies `source` into the RAM and marks the range as owned. `false` if outside the RAM.
    pub fn write_ram(&mut self, address: u32, source: &[u8]) -> bool {
        let phys = Self::physical_address(address);
        match ram_range(phys, source.len()) {
            Some(range) => {
                if !source.is_empty() {
                    self.ram[range].copy_from_slice(source);
                    self.mark_owned(phys, source.len());
                }
                true
            }
            None => false,
        }
    }

    /// Sets `size` bytes of RAM to zero and marks them as owned. `false` if outside the RAM.
    pub fn zero_ram(&mut self, address: u32, size: usize) -> bool {
        let phys = Self::physical_address(address);
        match ram_range(phys, size) {
            Some(range) => {
                if size != 0 {
                    self.ram[range].fill(0);
                    self.mark_owned(phys, size);
                }
                true
            }
            None => false,
        }
    }

    /// True if the range is in the RAM and all its bytes have been written (owned).
    pub fn owns_ram_range(&self, address: u32, size: usize) -> bool {
        match ram_range(Self::physical_address(address), size) {
            Some(range) => self.owned[range].iter().all(|&value| value != 0),
            None => false,
        }
    }

    /// True if the address falls in a range of hardware registers (IOP, SPU2 or SIF).
    pub fn is_hardware_address(&self, address: u32) -> bool {
        let phys = Self::physical_address(address);
        (phys >= Self::HARDWARE_BASE && phys < Self::HARDWARE_END)
            || (phys >= Self::SPU2_BASE && phys < Self::SPU2_END)
            || (phys >= Self::SIF_BASE && phys < Self::SIF_END)
    }

    /// Reads a zero-terminated string (at most `limit` bytes), as a `String` (invalid bytes replaced).
    pub fn read_string(&self, address: u32, limit: usize) -> String {
        let mut bytes: Vec<u8> = Vec::with_capacity(limit.min(64));
        for i in 0..limit {
            let byte = self.read8(address.wrapping_add(i as u32));
            if byte == 0 {
                break;
            }
            bytes.push(byte);
        }
        String::from_utf8_lossy(&bytes).into_owned()
    }

    /// Like `read_string` but returns the raw bytes (without UTF-8 conversion).
    pub fn read_cstr_bytes(&self, address: u32, limit: usize) -> Vec<u8> {
        let mut bytes: Vec<u8> = Vec::with_capacity(limit.min(64));
        for i in 0..limit {
            let byte = self.read8(address.wrapping_add(i as u32));
            if byte == 0 {
                break;
            }
            bytes.push(byte);
        }
        bytes
    }

    /// Allocates a block in the heap. The size is rounded up to 16 bytes and `alignment`
    /// is raised to at least 4. `fixed` forces an address. Returns `0` on failure.
    pub fn allocate(&mut self, size: u32, alignment: u32, fixed: Option<u32>) -> u32 {
        let size = align_up(size.max(1), 16);
        let alignment = alignment.max(4);

        if let Some(address) = fixed {
            if address < Self::HEAP_BASE || address.wrapping_add(size) > Self::HEAP_LIMIT {
                return 0;
            }
            let overlaps = self.allocations.iter().any(|block| {
                address < block.address.wrapping_add(block.size)
                    && block.address < address.wrapping_add(size)
            });
            if overlaps {
                return 0;
            }
            self.allocations.push(Allocation { address, size });
            self.mark_owned(address, size as usize);
            return address;
        }

        let mut candidate = align_up(self.heap_cursor, alignment);
        loop {
            // Beyond HEAP_LIMIT the final result is 0 anyway (increasing candidate):
            // we exit early to avoid an infinite loop on overflow.
            if candidate > Self::HEAP_LIMIT {
                return 0;
            }
            let blocking_end = self.allocations.iter().find_map(|block| {
                let block_end = block.address.wrapping_add(block.size);
                if candidate < block_end && block.address < candidate.wrapping_add(size) {
                    Some(block_end)
                } else {
                    None
                }
            });
            match blocking_end {
                Some(end) => candidate = align_up(end, alignment),
                None => break,
            }
        }
        if candidate > Self::HEAP_LIMIT || size > Self::HEAP_LIMIT - candidate {
            return 0;
        }
        self.allocations.push(Allocation {
            address: candidate,
            size,
        });
        self.mark_owned(candidate, size as usize);
        self.heap_cursor = self.heap_cursor.max(candidate.wrapping_add(size));
        candidate
    }

    /// Frees the block that starts exactly at `address`. `false` if it does not exist.
    pub fn free_allocation(&mut self, address: u32) -> bool {
        let index = match self
            .allocations
            .iter()
            .position(|block| block.address == address)
        {
            Some(index) => index,
            None => return false,
        };
        let block = self.allocations.remove(index);
        if let Some(range) = ram_range(block.address, block.size as usize) {
            self.owned[range].fill(0);
        }
        true
    }

    /// Space still available by advancing the heap cursor.
    pub fn max_free_memory(&self) -> u32 {
        if self.heap_cursor < Self::HEAP_LIMIT {
            Self::HEAP_LIMIT - self.heap_cursor
        } else {
            0
        }
    }

    /// Allocated block that contains `address`, if it exists.
    pub fn allocation_containing(&self, address: u32) -> Option<Allocation> {
        self.allocations
            .iter()
            .find(|block| {
                address >= block.address && address < block.address.wrapping_add(block.size)
            })
            .copied()
    }

    /// I_STAT interrupt status.
    pub fn interrupt_status(&self) -> u32 {
        self.interrupt_status
    }

    /// I_MASK interrupt mask.
    pub fn interrupt_mask(&self) -> u32 {
        self.interrupt_mask
    }

    /// Interrupt control bit (0 or 1).
    pub fn interrupt_control(&self) -> u32 {
        self.interrupt_control
    }

    pub fn set_interrupt_status(&mut self, value: u32) {
        self.interrupt_status = value;
    }

    pub fn set_interrupt_mask(&mut self, value: u32) {
        self.interrupt_mask = value;
    }

    pub fn set_interrupt_control(&mut self, value: u32) {
        self.interrupt_control = value & 1;
    }

    /// Returns the pending DMA start then clears it: a single call sees each start.
    pub fn take_dma_start(&mut self) -> Option<DmaStart> {
        self.dma_start.take()
    }

    /// Read-only view of the whole RAM.
    pub fn ram(&self) -> &[u8] {
        self.ram.as_slice()
    }

    /// Write view of the whole RAM (raw access, for the other modules).
    pub fn ram_mut(&mut self) -> &mut [u8] {
        self.ram.as_mut_slice()
    }

    /// Marks `size` bytes from `address` as owned (ignored if outside the RAM).
    fn mark_owned(&mut self, address: u32, size: usize) {
        if let Some(range) = ram_range(address, size) {
            self.owned[range].fill(1);
        }
    }

    /// Reads a 32-bit hardware register: written value if present, otherwise the default value
    /// of the interrupt registers, otherwise 0.
    fn read_hardware32(&self, address: u32) -> u32 {
        if let Some(value) = self.hardware.get(&address) {
            return *value;
        }
        match address {
            INT_STATUS_ADDR => self.interrupt_status,
            INT_MASK_ADDR => self.interrupt_mask,
            INT_CONTROL_ADDR => self.interrupt_control,
            _ => 0,
        }
    }

    /// Writes a 32-bit hardware register. Handles the side effects (I_STAT as AND, SPU DMA).
    fn write_hardware32(&mut self, address: u32, value: u32) {
        match address {
            INT_STATUS_ADDR => {
                self.interrupt_status &= value;
                return;
            }
            INT_MASK_ADDR => {
                self.interrupt_mask = value;
                return;
            }
            INT_CONTROL_ADDR => {
                self.interrupt_control = value & 1;
                return;
            }
            _ => {}
        }

        self.hardware.insert(address, value);
        if (address != DMA_SPU0_CHCR && address != DMA_SPU1_CHCR) || (value & DMA_START) == 0 {
            return;
        }

        let second_core = address == DMA_SPU1_CHCR;
        self.hardware.insert(address, value & !DMA_START);

        let core_offset = if second_core { SPU_CORE_STRIDE } else { 0 };
        let status_address = SPU_STATUS_BASE + core_offset;
        let aligned_status = status_address & !3;
        let shift = (status_address & 2) * 8;
        let status = self.hardware.get(&aligned_status).copied().unwrap_or(0);
        self.hardware
            .insert(aligned_status, status | (0x80u32 << shift));

        let block_control_address = address.wrapping_sub(4);
        let block_control = self
            .hardware
            .get(&block_control_address)
            .copied()
            .unwrap_or(0);
        let words_per_block = (block_control & 0xFFFF).max(1);
        let block_count = (block_control >> 16).max(1);
        let transfer_words = u64::from(words_per_block) * u64::from(block_count);
        let irq = if second_core {
            DMA_SPU1_IRQ
        } else {
            DMA_SPU0_IRQ
        };
        self.dma_start = Some(DmaStart {
            irq,
            delay_cycles: (transfer_words * 2).max(64),
        });
    }
}

impl Default for IopMemory {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn little_endian_read_write() {
        let mut mem = IopMemory::new();
        mem.write32(0x100, 0x1122_3344);
        assert_eq!(mem.read8(0x100), 0x44);
        assert_eq!(mem.read8(0x103), 0x11);
        assert_eq!(mem.read16(0x100), 0x3344);
        assert_eq!(mem.read32(0x100), 0x1122_3344);
        // Unaligned read: bytes 0x101..0x104 = 33 22 11 00.
        assert_eq!(mem.read32(0x101), 0x0011_2233);

        mem.write16(0x200, 0xBEEF);
        assert_eq!(mem.read8(0x200), 0xEF);
        assert_eq!(mem.read8(0x201), 0xBE);
        assert!(mem.owns_ram_range(0x200, 2));
    }

    #[test]
    fn physical_address_masks_segments() {
        assert_eq!(IopMemory::physical_address(0x8000_1000), 0x0000_1000);
        assert_eq!(IopMemory::physical_address(0xA000_1000), 0x0000_1000);
        let mut mem = IopMemory::new();
        mem.write32(0xA000_0040, 0xCAFE_F00D);
        assert_eq!(mem.read32(0x0000_0040), 0xCAFE_F00D);
    }

    #[test]
    fn ram_block_access() {
        let mut mem = IopMemory::new();
        assert_eq!(mem.ram().len(), IopMemory::RAM_SIZE as usize);
        assert!(mem.write_ram(0x300, &[1, 2, 3, 4]));
        let mut out = [0u8; 4];
        assert!(mem.read_ram(0x300, &mut out));
        assert_eq!(out, [1, 2, 3, 4]);
        assert!(mem.owns_ram_range(0x300, 4));
        assert!(!mem.owns_ram_range(0x304, 1));
        assert!(mem.zero_ram(0x300, 4));
        assert_eq!(mem.read32(0x300), 0);
        // Outside RAM: refused.
        assert!(!mem.write_ram(IopMemory::RAM_SIZE - 1, &[0, 0]));
        assert!(!mem.read_ram(IopMemory::RAM_SIZE, &mut [0u8; 1]));
    }

    #[test]
    fn read_string_stops_at_null() {
        let mut mem = IopMemory::new();
        assert!(mem.write_ram(0x400, b"cdrom0:\0tail"));
        assert_eq!(mem.read_string(0x400, 64), "cdrom0:");
        assert_eq!(mem.read_string(0x400, 3), "cdr");
    }

    #[test]
    fn allocate_and_free() {
        let mut mem = IopMemory::new();
        let a = mem.allocate(100, 16, None);
        assert_eq!(a, IopMemory::HEAP_BASE);
        let b = mem.allocate(16, 16, None);
        assert_eq!(b, IopMemory::HEAP_BASE + 112);
        assert!(mem.owns_ram_range(a, 100));
        assert_eq!(mem.allocation_containing(b + 5).map(|x| x.address), Some(b));
        assert_eq!(
            mem.max_free_memory(),
            IopMemory::HEAP_LIMIT - (IopMemory::HEAP_BASE + 128)
        );
        // Fixed address already occupied: failure.
        assert_eq!(mem.allocate(16, 16, Some(IopMemory::HEAP_BASE)), 0);

        assert!(mem.free_allocation(a));
        assert!(!mem.free_allocation(a));
        assert!(!mem.owns_ram_range(a, 16));
        assert!(mem.allocation_containing(a).is_none());
    }

    #[test]
    fn interrupt_registers() {
        let mut mem = IopMemory::new();
        assert_eq!(mem.interrupt_control(), 1);
        mem.set_interrupt_status(0xFF);
        mem.write32(0x1F80_1070, 0x0F); // I_STAT is an AND.
        assert_eq!(mem.interrupt_status(), 0x0F);
        mem.write32(0x1F80_1074, 0x1234);
        assert_eq!(mem.read32(0x1F80_1074), 0x1234);
        mem.set_interrupt_control(0xFE);
        assert_eq!(mem.interrupt_control(), 0);
    }

    #[test]
    fn spu0_dma_start_raises_irq_0x24() {
        let mut mem = IopMemory::new();
        // Block: 4 words x 1 block (low 16 bits = words, high 16 bits = blocks).
        mem.write32(0x1F80_10C4, 0x0001_0004);
        mem.write32(0x1F80_10C8, 0x0100_0000);

        let start = mem.take_dma_start().expect("expected DMA start");
        assert_eq!(start.irq, 0x24);
        assert_eq!(start.delay_cycles, 64);
        assert!(mem.take_dma_start().is_none());
        // The start bit is cleared in CHCR.
        assert_eq!(mem.read32(0x1F80_10C8), 0);
        // SPU2 core 0 status: bit 0x80 raised.
        assert_eq!(mem.read32(0x1F90_0344) & 0x80, 0x80);
    }

    #[test]
    fn spu1_dma_start_uses_irq_0x28() {
        let mut mem = IopMemory::new();
        mem.write32(0x1F80_1504, 0x0002_0010); // 16 words x 2 blocks = 32 words -> 64 cycles
        mem.write32(0x1F80_1508, 0x0100_0000);
        let start = mem.take_dma_start().expect("expected DMA start");
        assert_eq!(start.irq, 0x28);
        assert_eq!(start.delay_cycles, 64);
        assert_eq!(mem.read32(0x1F90_0744) & 0x80, 0x80);
    }
}

// ------------------------------------------------------------ IOP instant
impl IopMemory {
    pub fn snap_write(&self, w: &mut crate::snapshot::W) {
        w.blob(&self.ram);
        w.blob(&self.owned);
        w.blob(&self.scratch);
        // Sorted order: the HashMap iteration (RandomState) made the snapshot bytes unstable.
        let mut hw: Vec<(&u32, &u32)> = self.hardware.iter().collect();
        hw.sort_by_key(|(a, _)| **a);
        w.usize(hw.len());
        for (a, v) in hw {
            w.u32(*a);
            w.u32(*v);
        }
        w.usize(self.allocations.len());
        for a in self.allocations.iter() {
            w.u32(a.address);
            w.u32(a.size);
        }
        w.u32(self.heap_cursor);
        w.u32(self.interrupt_status);
        w.u32(self.interrupt_mask);
        w.u32(self.interrupt_control);
        w.bool(self.dma_start.is_some());
        if let Some(d) = self.dma_start {
            w.i32(d.irq);
            w.u64(d.delay_cycles);
        }
    }

    pub fn snap_read(&mut self, r: &mut crate::snapshot::R) -> std::io::Result<()> {
        let bad = |m: &str| std::io::Error::new(std::io::ErrorKind::InvalidData, m.to_string());
        let ram = r.blob()?;
        let owned = r.blob()?;
        let scratch = r.blob()?;
        if ram.len() != self.ram.len() || owned.len() != self.owned.len() || scratch.len() != self.scratch.len() {
            return Err(bad("IOP memory: unexpected size"));
        }
        self.ram.copy_from_slice(ram);
        self.owned.copy_from_slice(owned);
        self.scratch.copy_from_slice(scratch);
        self.hardware.clear();
        let n = r.usize()?;
        for _ in 0..n {
            let a = r.u32()?;
            let v = r.u32()?;
            self.hardware.insert(a, v);
        }
        self.allocations.clear();
        let n = r.usize()?;
        for _ in 0..n {
            self.allocations.push(Allocation { address: r.u32()?, size: r.u32()? });
        }
        self.heap_cursor = r.u32()?;
        self.interrupt_status = r.u32()?;
        self.interrupt_mask = r.u32()?;
        self.interrupt_control = r.u32()?;
        self.dma_start = if r.bool()? { Some(DmaStart { irq: r.i32()?, delay_cycles: r.u64()? }) } else { None };
        Ok(())
    }
}
