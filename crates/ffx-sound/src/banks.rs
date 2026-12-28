//! WD banks (128 entries, the last 112 in an LRU cache), SEP packets, SEB block,
//! music in memory and disc reads (func_009330 to 00C7A4).

use crate::state::*;
use crate::driver::Driver;

/// Start of the movable zone of the sound memory.
const ZONE_MOBILE: u32 = 0x22000;

impl Driver {
    pub(crate) fn heap_allocate(&mut self, n: u32) -> u32 {
        self.heap_value.allocate((n + 3) & !3)
    }
    pub(crate) fn free_heap(&mut self, a: u32) {
        if a != 0 {
            self.heap_value.free_value(a);
        }
    }

    fn index_bank(&self, id: i32) -> Option<usize> {
        self.banks.iter().position(|b| b.size_value != 0 && b.ident == id)
    }

    fn lru_remove(&mut self, rank: i32) {
        if rank != 0 {
            self.banks.iter_mut().filter(|b| b.lru > rank).for_each(|b| b.lru -= 1);
        }
    }

    fn bank_mark_useful(&mut self, i: usize) {
        let r = self.banks[i].lru;
        if r != 0 {
            self.lru_remove(r);
            self.banks[i].lru = 0;
        }
    }

    /// func_00B5EC: `mode` 1 sound effect finished, 4 music finished (the bank becomes evictable again),
    /// 2 use.
    pub(crate) fn lru_bank(&mut self, mode: u32, id: i32) {
        if mode & 5 != 0 {
            let used = if mode & 1 != 0 {
                self.packets.iter().any(|p| p.size_value != 0 && self.packet_bank(p.data_value) == id)
            } else {
                self.seq[..2].iter().any(|q| q.actives != 0 && q.bank == id)
            };
            if !used {
                if let Some(i) = self.index_bank(id) {
                    if i >= 16 && self.banks[i].lru == 0 {
                        self.banks[16..].iter_mut().filter(|b| b.lru != 0).for_each(|b| b.lru += 1);
                        self.banks[i].lru = 1;
                    }
                }
            }
        } else if let Some(i) = self.index_bank(id) {
            if i >= 16 {
                self.bank_mark_useful(i);
            }
        }
    }

    /// func_009C14.
    pub(crate) fn free_bank(&mut self, i: usize) {
        let b = self.banks[i];
        if b.ident < 0 {
            return;
        }
        self.lru_remove(b.lru);
        self.banks[i] = Bank { ident: -1, spu: b.spu, ..Bank::default() };
        if self.index_bank(b.ident).is_none() && b.header != 0 {
            let spu = self.m32(b.header + 0x10);
            self.heap_value.free_value(b.header);
            if spu != 0 {
                self.sound.free_value(spu);
            }
        }
    }

    /// func_00B4A8: -1 all the banks in cache, -2 the unused ones, otherwise one.
    pub(crate) fn forget_bank(&mut self, id: i32) {
        if id >= 0 {
            if let Some(i) = self.index_bank(id) {
                self.free_bank(i);
            }
        } else {
            for i in 16..128 {
                if self.banks[i].ident >= 0 && (id == -1 || id == -2 && self.banks[i].lru > 0) {
                    self.free_bank(i);
                }
            }
        }
    }

    /// Eviction of the oldest bank; false if there is none.
    fn evict(&mut self) -> bool {
        let Some(i) = (16..128).filter(|&i| self.banks[i].lru > 0).max_by_key(|&i| self.banks[i].lru) else {
            return false;
        };
        self.free_bank(i);
        true
    }

    /// Moves a bank in the sound memory (func_009D04 and func_0150C0).
    fn move_bank(&mut self, i: usize, to_value: u32) {
        let e = self.banks[i].header;
        let (de, n) = (self.m32(e + 0x10), self.m32(e + 4));
        if de == to_value {
            return;
        }
        self.sound.free_value(de);
        self.sound.reserve(to_value, n);
        self.spu.move_value(de, to_value, n);
        self.write32(e + 0x10, to_value);
        self.banks[i].spu = to_value;
        let in_value = |a: u32| a >= de && a < de + n;
        let gap = to_value.wrapping_sub(de);
        for v in self.spu.cores.iter_mut().flat_map(|c| c.voice_value.iter_mut()) {
            if in_value(v.ssa) && v.active {
                v.ssa = v.ssa.wrapping_add(gap);
                v.lsax = v.lsax.wrapping_add(gap);
                v.nax = v.nax.wrapping_add(gap);
            }
        }
        self.tracks.iter_mut().filter(|t| t.bank == e).for_each(|t| t.spu_bank = to_value);
    }

    /// Packs the movable banks downward. Intended deviation: replaces the three passes of the
    /// driver (009EDC, 00A038, 00A200); only the internal addresses change.
    fn compact(&mut self) {
        let mut l: Vec<(u32, usize)> = (0..128)
            .filter(|&i| self.banks[i].size_value != 0 && self.banks[i].header != 0)
            .map(|i| (self.m32(self.banks[i].header + 0x10), i))
            .filter(|&(a, _)| a >= ZONE_MOBILE)
            .collect();
        l.sort_unstable();
        l.dedup_by_key(|x| x.0);
        for (a, i) in l {
            let e = self.banks[i].header;
            let n = self.m32(e + 4);
            // first hole above the reserved zone, below the current address
            let mut free_data = ZONE_MOBILE;
            for &(b, t) in &self.sound.blocks {
                if b + t <= ZONE_MOBILE {
                    continue;
                }
                if b >= free_data + n || b >= a {
                    break;
                }
                free_data = free_data.max(b + t);
            }
            if free_data < a {
                self.move_bank(i, free_data);
            }
        }
    }

    /// func_00A7A0: registers the bank whose header is at `h`; returns its sound address (0 = failure).
    fn register_bank(&mut self, case: i32, h: u32, id: i32) -> u32 {
        if self.m16(h) != 0x4457 {
            return 0;
        }
        for i in 0..128 {
            if self.banks[i].size_value != 0 {
                self.banks[i].spu = self.m32(self.banks[i].header + 0x10);
            }
        }
        self.write16(h + 2, id as u16);
        let size_value = self.m32(h + 4);
        let impose = self.m32(h + 0x10);
        let header = (((self.m32(h + 8).wrapping_add(3)) & !3) << 2).wrapping_add((self.m32(h + 12) << 5) + 32);
        let mut compact = false;
        for _ in 0..256 {
            let i = if case < 0 {
                match (16..128).find(|&i| self.banks[i].size_value == 0) {
                    Some(i) => i,
                    None => return 0,
                }
            } else {
                let i = case as usize & 15;
                if self.banks[i].size_value != 0 {
                    self.free_bank(i);
                }
                i
            };
            let spu = if impose != 0 {
                self.sound_reserve(impose, size_value);
                impose
            } else {
                self.sound.allocate(size_value)
            };
            if spu != 0 {
                let heap_value = self.heap_allocate(header);
                if heap_value != 0 {
                    self.write32(h + 0x10, spu);
                    let (a, b) = (h as usize, heap_value as usize);
                    let n = header as usize;
                    if a + n <= self.memory.len() && b + n <= self.memory.len() {
                        self.memory.copy_within(a..a + n, b);
                    }
                    self.banks[i] = Bank { ident: id, lru: 0, header: heap_value, size_value: header, spu };
                    return spu;
                }
                self.sound.free_value(spu);
            }
            if !self.evict() {
                if compact || self.options & 1 != 0 {
                    break;
                }
                self.compact();
                compact = true;
                if self.sound.plus_grand_hole() < size_value {
                    break;
                }
            }
        }
        self.error_value(4);
        0
    }

    /// func_0095C4: reserves at an imposed address by evicting whatever covers it.
    fn sound_reserve(&mut self, a: u32, n: u32) {
        while let Some(x) = self.sound.overlap(a, n) {
            let i = (0..128).find(|&i| {
                let b = self.banks[i];
                b.size_value != 0 && self.m32(b.header + 0x10) == x
            });
            if let Some(i) = i {
                self.free_bank(i);
            }
            self.sound.free_value(x);
        }
        self.sound.reserve(a, n);
    }

    /// Reads `n` bytes from the disc, starting at sector `lsn` + `offset` (offset), into memory.
    pub(crate) fn read_disc(&mut self, lsn: u32, offset: u32, a: u32, n: u32) -> bool {
        let (a, n) = (a as usize, n as usize);
        if a + n > self.memory.len() {
            return false;
        }
        let ok = self.disc.read_value(lsn.wrapping_add(offset >> 11), &mut self.memory[a..a + n]);
        if !ok {
            self.error_value(8);
        }
        ok
    }

    /// Samples of a bank read from the disc into the sound memory.
    fn disc_to_sound(&mut self, lsn: u32, start_data: u32, spu: u32, n: u32) {
        let mut buffer_value = vec![0u8; 0x8000];
        let mut done_value = 0;
        while done_value < n {
            let pos = start_data + done_value;
            let in_value = pos & 0x7FF;
            let l = (n - done_value).min(0x8000 - in_value);
            let sectors = (in_value + l + 0x7FF) & !0x7FF;
            if !self.disc.read_value(lsn + (pos >> 11), &mut buffer_value[..sectors as usize]) {
                return self.error_value(8);
            }
            self.spu.write_value(spu + done_value, &buffer_value[in_value as usize..(in_value + l) as usize]);
            done_value += l;
        }
    }

    /// func_00AAA8: bank `id` from the disc, in the slot `case` (-1 = cache).
    pub(crate) fn charge_bank(&mut self, case: i32, id: i32) -> u32 {
        if (0..128).contains(&case) && self.banks[case as usize].ident != id {
            self.free_bank(case as usize);
        }
        if let Some(mut i) = self.index_bank(id) {
            if (0..128).contains(&case) && i != case as usize {
                let s = self.banks[i];
                let d = &mut self.banks[case as usize];
                (d.ident, d.lru, d.header, d.size_value) = (s.ident, s.lru, s.header, s.size_value);
                i = case as usize;
            }
            self.bank_mark_useful(i);
            return self.m32(self.banks[i].header + 0x10);
        }
        // Table of 0x5000 bytes: 0x1400 numbers.
        if !(0..0x1400).contains(&id) {
            self.error_value(3);
            return 0;
        }
        let table = self.table_banks;
        let lsn = self.base_banks.wrapping_add(self.m32(table + 4 * id as u32));
        let buffer_value = self.work_buffer;
        if !self.read_disc(lsn, 0, buffer_value, 0x8000) {
            return 0;
        }
        if self.m16(buffer_value) != 0x4457 {
            self.error_value(1);
        }
        let n = self.m32(buffer_value + 4);
        let start_data = (((self.m32(buffer_value + 8).wrapping_add(3)) & !3) << 2).wrapping_add((self.m32(buffer_value + 12) << 5) + 32);
        let spu = self.register_bank(case, buffer_value, id);
        if spu == 0 {
            self.error_value(3);
            return 0;
        }
        if n <= 0x20_0000 {
            self.disc_to_sound(lsn, start_data, spu, (n + 63) & !63);
        }
        spu
    }

    /// func_00B1E0: bank already in IOP memory (sent by the game) at the address `h`.
    pub(crate) fn memory_bank(&mut self, h: u32) {
        let id = i32::from(self.m16(h + 2) as i16);
        if let Some(i) = self.index_bank(id) {
            self.bank_mark_useful(i);
        } else {
            if self.m16(h) != 0x4457 {
                self.error_value(5);
            }
            let n = (self.m32(h + 4).wrapping_add(63)) & !63;
            self.write32(h + 4, n);
            let start_data =
                (((self.m32(h + 8).wrapping_add(3)) & !3) << 2).wrapping_add((self.m32(h + 12) << 5) + 32);
            let spu = self.register_bank(-1, h, id);
            if spu != 0 {
                let a = h as usize + start_data as usize;
                let n = (n as usize).min(self.memory.len().saturating_sub(a));
                self.spu.write_value(spu, &self.memory[a..a + n]);
            }
        }
        self.forget_wait(id);
    }

    /// func_013F30: bank requested by a SEP packet.
    fn wait_bank(&mut self, id: i32) {
        if let Some(i) = self.index_bank(id) {
            self.bank_mark_useful(i);
        } else if self.expected_value.len() < 32 && !self.expected_value.contains(&id) {
            self.expected_value.push(id);
        }
    }

    /// func_014004.
    pub(crate) fn forget_wait(&mut self, id: i32) {
        self.expected_value.retain(|&x| x != id);
    }

    fn packet_bank(&self, data_value: u32) -> i32 {
        i32::from(self.m16(data_value + 17))
    }

    /// func_00BB90: records the SEP packet at the address `a` of the memory; `false` if there is no room.
    pub(crate) fn packet_register(&mut self, a: u32) -> bool {
        let ident = self.m32(a + 8) as i32;
        let known = self.packets.iter().find(|p| p.size_value != 0 && p.ident == ident).map(|p| p.data_value);
        let data_value = match known {
            Some(d) => d,
            None => {
                let Some(i) = self.packets.iter().position(|p| p.size_value == 0) else { return false };
                let n = (self.m32(a + 12).wrapping_add(3)) & !3;
                let d = self.heap_allocate(n);
                if d == 0 {
                    return false;
                }
                let (s, b, l) = (a as usize, d as usize, n as usize);
                if s + l <= self.memory.len() && b + l <= self.memory.len() {
                    self.memory.copy_within(s..s + l, b);
                }
                self.packets[i] = Packet { ident: ident | i32::MIN, data_value: d, size_value: n };
                d
            }
        };
        let bank = self.packet_bank(data_value);
        self.write32(a + 8, ident as u32 & 0x7FFF_FFFF);
        self.wait_bank(bank);
        true
    }

    /// func_00B8D4.
    fn free_packet(&mut self, i: usize) {
        let p = self.packets[i];
        let bank = self.packet_bank(p.data_value);
        let shared = self
            .packets
            .iter()
            .enumerate()
            .any(|(k, q)| k != i && q.size_value != 0 && self.packet_bank(q.data_value) == bank);
        self.heap_value.free_value(p.data_value);
        self.packets[i] = Packet { ident: -1, data_value: 0, size_value: 0 };
        if !shared {
            self.lru_bank(1, bank);
        }
    }

    /// func_00BC2C (mode 0): -1 = all the packets.
    pub(crate) fn free_packets(&mut self, ident: i32) {
        for i in 0..self.packets.len() {
            let p = self.packets[i];
            if p.size_value != 0 && (ident == -1 || p.ident == ident | i32::MIN) {
                self.noise_stop(p.ident);
                self.free_packet(i);
            }
        }
    }

    /// func_00BC2C (mode 1): frees all the packets except those in the list.
    pub(crate) fn packets_guard(&mut self, guard_value: &[i32]) {
        for i in 0..self.packets.len() {
            let p = self.packets[i];
            if p.size_value == 0 {
                continue;
            }
            if guard_value.contains(&p.ident) {
                let b = self.packet_bank(p.data_value);
                if let Some(k) = self.index_bank(b) {
                    if k >= 16 {
                        self.bank_mark_useful(k);
                    }
                }
            } else {
                self.noise_stop(p.ident);
                self.free_packet(i);
            }
        }
    }

    /// func_00BE50: SEB block of sound effects received at the address `a`.
    pub(crate) fn seb_install(&mut self, a: u32) {
        let old_data = std::mem::take(&mut self.seb);
        self.free_heap(old_data);
        let n = (self.m32(a + 0xC).wrapping_add(3)) & !3;
        self.write32(a + 0xC, n);
        let d = self.heap_allocate(n);
        let (s, b, l) = (a as usize, d as usize, n as usize);
        if d != 0 && s + l <= self.memory.len() && b + l <= self.memory.len() {
            self.memory.copy_within(s..s + l, b);
            self.seb = d;
        }
    }

    /// func_00C1C8: `mode` 1 release, 2 use of a music in memory.
    pub(crate) fn music_lru(&mut self, mode: u32, id: i32) {
        let Some(i) = self.musics.iter().position(|m| m.size_value != 0 && m.ident == id) else { return };
        if mode & 1 != 0 {
            if !self.seq[..2].iter().any(|q| q.actives != 0 && q.ident == id) && self.musics[i].lru == 0 {
                self.musics.iter_mut().filter(|m| m.lru != 0).for_each(|m| m.lru += 1);
                self.musics[i].lru = 1;
            }
        } else {
            let r = self.musics[i].lru;
            if r != 0 {
                self.musics.iter_mut().filter(|m| m.lru > r).for_each(|m| m.lru -= 1);
                self.musics[i].lru = 0;
            }
        }
    }

    /// func_00BFE8: music requested again.
    fn music_refresh(&mut self, i: usize) {
        let r = self.musics[i].lru;
        if r != 0 {
            self.musics.iter_mut().filter(|m| m.lru != 0 && m.lru < r).for_each(|m| m.lru += 1);
            self.musics[i].lru = 1;
        }
    }

    /// func_00C0AC.
    fn free_music(&mut self, i: usize) {
        let m = self.musics[i];
        if m.data_value != 0 {
            let b = i32::from(self.m16(m.data_value + 6) as i16);
            self.lru_bank(4, b);
            self.heap_value.free_value(m.data_value);
        }
        self.musics[i] = LoadedMusic { ident: -1, lru: 0, data_value: 0, size_value: 0 };
    }

    /// func_00C7A4: -1 = all the musics that are not playing.
    pub(crate) fn music_forget(&mut self, id: i32) {
        for i in 0..self.musics.len() {
            let m = self.musics[i];
            if m.size_value != 0 && (id == -1 || m.ident == id) && m.ident != self.seq[0].ident && m.ident != self.seq[1].ident
            {
                self.free_music(i);
            }
        }
    }

    /// func_00C43C and 00C348: keeps the music received at the address `a`, then loads its bank.
    /// Returns false when the counter has already been advanced (failure).
    pub(crate) fn music_receive(&mut self, a: u32) -> bool {
        self.clear_error(9);
        if self.m32(a) != 0x204D_4742 {
            self.error_value(9);
            return false;
        }
        let id = i32::from(self.m16(a + 4));
        let h = match self.musics.iter().position(|m| m.size_value != 0 && m.ident == id) {
            Some(i) => {
                self.music_refresh(i);
                self.musics[i].data_value
            }
            None => self.music_copy(a, id),
        };
        if h == 0 {
            return false;
        }
        let b = i32::from(self.m16(h + 6) as i16);
        self.charge_bank(-1, b);
        true
    }

    fn music_copy(&mut self, a: u32, id: i32) -> u32 {
        let free_data = |p: &Driver| {
            p.musics.iter().position(|m| m.size_value == 0).or_else(|| {
                (0..2).filter(|&i| p.musics[i].lru > 0).max_by_key(|&i| p.musics[i].lru)
            })
        };
        let Some(mut i) = free_data(self) else { return 0 };
        if self.musics[i].size_value != 0 {
            self.free_music(i);
            let Some(j) = free_data(self) else { return 0 };
            i = j;
        }
        let n = (self.m32(a + 0x10).wrapping_add(3)) & !3;
        self.write32(a + 0x10, n);
        let d = self.heap_allocate(n);
        let (s, b, l) = (a as usize, d as usize, n as usize);
        if d == 0 || s + l > self.memory.len() || b + l > self.memory.len() {
            self.error_value(13);
            return 0;
        }
        self.memory.copy_within(s..s + l, b);
        self.musics.iter_mut().filter(|m| m.lru != 0).for_each(|m| m.lru += 1);
        self.musics[i] = LoadedMusic { ident: id, lru: 1, data_value: d, size_value: n };
        d
    }

    /// func_00C564: loads the music `id` from the disc (game table in memory).
    pub(crate) fn disc_music(&mut self, id: i32) -> bool {
        if let Some(i) = self.musics.iter().position(|m| m.size_value != 0 && m.ident == id) {
            self.music_refresh(i);
            let h = self.musics[i].data_value;
            let b = i32::from(self.m16(h + 6) as i16);
            self.charge_bank(-1, b);
            return true;
        }
        let e = self.table_musics + 8 * (id as u32 & 0xFF);
        let (sector_value, n) = (self.m32(e), self.m32(e + 4) as i32);
        if n == 0 {
            self.error_value(11);
            return false;
        }
        if !(0..=0xFFFF).contains(&n) {
            self.error_value(10);
            return false;
        }
        let buffer_value = self.work_buffer;
        let lsn = self.base_musics.wrapping_add(sector_value);
        if self.read_disc(lsn, 0, buffer_value, (n as u32 + 0x7FF) & !0x7FF) {
            self.music_receive(buffer_value)
        } else {
            false
        }
    }
}
