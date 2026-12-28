//! "First hole" allocator of the driver, for the system heap (0x40000 B to 0x296D8)
//! and for the sound memory. The addresses returned are those of the original.

use crate::reader::state_fields;

#[derive(Clone, Debug, Default)]
pub struct Heap {
    pub base: u32,
    pub end_value: u32,
    /// Blocks (address, size) sorted by address.
    pub blocks: Vec<(u32, u32)>,
}
state_fields!(Heap: base, end_value, blocks);

impl Heap {
    pub fn new(base: u32, size_value: u32) -> Heap {
        Heap { base, end_value: base + size_value, blocks: Vec::new() }
    }

    /// First hole large enough; 0 = full.
    pub fn allocate(&mut self, n: u32) -> u32 {
        if n == 0 || n > self.end_value - self.base {
            return 0;
        }
        let mut a = self.base;
        for &(b, t) in &self.blocks {
            if b >= a + n {
                break;
            }
            a = b + t;
        }
        if a + n > self.end_value {
            return 0;
        }
        self.reserve(a, n);
        a
    }

    /// Records a block at an imposed address.
    pub fn reserve(&mut self, a: u32, n: u32) {
        let i = self.blocks.iter().position(|b| b.0 >= a).unwrap_or(self.blocks.len());
        self.blocks.insert(i, (a, n));
    }

    /// Frees the block starting at `a`; returns its size (0 = unknown).
    pub fn free_value(&mut self, a: u32) -> u32 {
        match self.blocks.iter().position(|b| b.0 == a) {
            Some(i) => self.blocks.remove(i).1,
            None => 0,
        }
    }

    /// Address of a block overlapping [a, a+n[.
    pub fn overlap(&self, a: u32, n: u32) -> Option<u32> {
        self.blocks.iter().find(|&&(b, t)| b < a.saturating_add(n) && b + t > a).map(|b| b.0)
    }

    pub fn plus_grand_hole(&self) -> u32 {
        let mut a = self.base;
        let mut m = 0;
        for &(b, t) in &self.blocks {
            m = m.max(b.saturating_sub(a));
            a = a.max(b + t);
        }
        m.max(self.end_value.saturating_sub(a))
    }
}
