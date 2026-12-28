// Port of ps2xIOP/ps2recomp, GPL-3.0-or-later.
// C++ source: src/emulator/imports/iop_ioman.h and iop_ioman.cpp (AddDrv / DelDrv).
// The ordinals open / close / read / write / lseek do not exist in the C++:
// they are added here (ps2sdk numbers) to read the files of the ISO image.

//! `ioman` IOP import module: device drivers and files on the ISO.
//!
//! No host file access: the files are read by sectors via
//! `IopHost::cd_find_file` and `IopHost::cd_read`.

use std::collections::HashMap;

use crate::iop::{IopCpuState, IopSystem, LogLevel};

/// Maximum number of registered drivers (identical to the C++).
const MAX_DEVICES: usize = 16;
/// Size of an ISO sector.
const SECTOR_SIZE: u64 = 2048;
/// Maximum size of a read served in one call (64 MB).
const MAX_READ_BYTES: u32 = 64 * 1024 * 1024;
/// First descriptor assigned (0, 1, 2 are reserved).
const FIRST_FD: i32 = 3;

const ENOENT: i32 = -2;
const EIO: i32 = -5;
const EBADF: i32 = -9;
const EFAULT: i32 = -14;
const EINVAL: i32 = -22;

/// Device prefixes accepted at the head of a path.
const DEVICE_PREFIXES: [&str; 4] = ["cdrom0:", "host0:", "cdrom:", "host:"];

#[derive(Debug, Clone, PartialEq, Eq)]
struct Device {
    address: u32,
    gp: u32,
    name: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct OpenFile {
    lsn: u32,
    size: u32,
    pos: u32,
}

/// Module `ioman`.
#[derive(Debug, Default)]
pub struct IopIoman {
    devices: Vec<Device>,
    files: HashMap<i32, OpenFile>,
    next_fd: i32,
}

impl IopIoman {
    pub fn new() -> Self {
        let mut ioman = Self::default();
        ioman.reset();
        ioman
    }

    pub fn reset(&mut self) {
        self.devices.clear();
        self.files.clear();
        self.next_fd = FIRST_FD;
    }

    /// Handles an ordinal of the `ioman` module. `false` if the ordinal is not handled
    /// (or if the device of the path is unknown).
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
            // AddDrv(device*): adds the driver and runs its init.
            20 => {
                if a0 == 0 || self.devices.len() >= MAX_DEVICES {
                    cpu.gpr[2] = u32::MAX;
                    return true;
                }
                let name_address = sys.mem().read32(a0);
                let operations = sys.mem().read32(a0.wrapping_add(16));
                let name_bytes = sys.mem().read_cstr_bytes(name_address, 64);
                let name = bytes_to_text(&name_bytes);
                if name_address == 0 || operations == 0 || name.is_empty() {
                    cpu.gpr[2] = u32::MAX;
                    return true;
                }

                let gp = cpu.gpr[28];
                self.devices.push(Device {
                    address: a0,
                    gp,
                    name,
                });
                let init = sys.mem().read32(operations);
                if init != 0 {
                    let result = sys.execute_guest_function(init, a0, 0, 0, 0, gp) as i32;
                    if result < 0 {
                        self.devices.pop();
                        cpu.gpr[2] = u32::MAX;
                        return true;
                    }
                }
                cpu.gpr[2] = 0;
                true
            }
            // DelDrv(name*): runs the deinit then removes the driver.
            21 => {
                let name_bytes = sys.mem().read_cstr_bytes(a0, 64);
                let name = bytes_to_text(&name_bytes);
                let index = match self.devices.iter().position(|device| device.name == name) {
                    Some(index) => index,
                    None => {
                        cpu.gpr[2] = u32::MAX;
                        return true;
                    }
                };
                let device = match self.devices.get(index) {
                    Some(device) => device.clone(),
                    None => {
                        cpu.gpr[2] = u32::MAX;
                        return true;
                    }
                };
                let operations = sys.mem().read32(device.address.wrapping_add(16));
                let deinit = if operations != 0 {
                    sys.mem().read32(operations.wrapping_add(4))
                } else {
                    0
                };
                if deinit != 0 {
                    let _ = sys.execute_guest_function(deinit, device.address, 0, 0, 0, device.gp);
                }
                if index < self.devices.len() {
                    self.devices.remove(index);
                }
                cpu.gpr[2] = 0;
                true
            }
            // open(path, flags) -> fd, or ENOENT.
            4 => {
                let raw_bytes = sys.mem().read_cstr_bytes(a0, 1024);
                let raw = bytes_to_text(&raw_bytes);
                let stripped = match strip_device(&raw) {
                    Some(stripped) => stripped,
                    None => return false,
                };
                let path = normalize_path(stripped);
                let found = sys.host().cd_find_file(&path);
                match found {
                    Some((lsn, size)) => {
                        let fd = self.next_fd.max(FIRST_FD);
                        self.next_fd = fd.wrapping_add(1);
                        self.files.insert(fd, OpenFile { lsn, size, pos: 0 });
                        cpu.gpr[2] = fd as u32;
                    }
                    None => {
                        sys.host()
                            .log(LogLevel::Warning, &format!("[IOP] open failed: {}", raw));
                        cpu.gpr[2] = ENOENT as u32;
                    }
                }
                true
            }
            // close(fd)
            5 => {
                let fd = a0 as i32;
                cpu.gpr[2] = if self.files.remove(&fd).is_some() {
                    0
                } else {
                    EBADF as u32
                };
                true
            }
            // read(fd, buffer, size) -> bytes read
            6 => {
                let fd = a0 as i32;
                let buffer = a1;
                let requested = a2;
                let file = match self.files.get(&fd) {
                    Some(file) => *file,
                    None => {
                        cpu.gpr[2] = EBADF as u32;
                        return true;
                    }
                };
                let remaining = file.size.saturating_sub(file.pos);
                let count = requested.min(remaining).min(MAX_READ_BYTES);
                if count == 0 {
                    cpu.gpr[2] = 0;
                    return true;
                }

                let sector_offset = u64::from(file.pos) / SECTOR_SIZE;
                let start = (u64::from(file.pos) % SECTOR_SIZE) as usize;
                let total = start as u64 + u64::from(count);
                let sectors = (total + SECTOR_SIZE - 1) / SECTOR_SIZE;
                let first_lsn = file.lsn.wrapping_add(sector_offset as u32);
                let mut sector_buffer = vec![0u8; (sectors * SECTOR_SIZE) as usize];

                let read_ok = sys
                    .host()
                    .cd_read(first_lsn, sectors as u32, &mut sector_buffer);
                if !read_ok {
                    cpu.gpr[2] = EIO as u32;
                    return true;
                }
                let end = start + count as usize;
                let payload = match sector_buffer.get(start..end) {
                    Some(payload) => payload,
                    None => {
                        cpu.gpr[2] = EIO as u32;
                        return true;
                    }
                };
                if !sys.mem().write_ram(buffer, payload) {
                    cpu.gpr[2] = EFAULT as u32;
                    return true;
                }
                if let Some(entry) = self.files.get_mut(&fd) {
                    entry.pos = entry.pos.wrapping_add(count);
                }
                cpu.gpr[2] = count;
                true
            }
            // write: not supported on the disc image.
            7 => {
                cpu.gpr[2] = u32::MAX;
                true
            }
            // lseek(fd, offset, whence) -> new position
            8 => {
                let fd = a0 as i32;
                let offset = i64::from(a1 as i32);
                let whence = a2;
                let file = match self.files.get(&fd) {
                    Some(file) => *file,
                    None => {
                        cpu.gpr[2] = EBADF as u32;
                        return true;
                    }
                };
                let base: i64 = match whence {
                    0 => 0,
                    1 => i64::from(file.pos),
                    2 => i64::from(file.size),
                    _ => {
                        cpu.gpr[2] = EINVAL as u32;
                        return true;
                    }
                };
                let target = base + offset;
                if target < 0 || target > i64::from(u32::MAX) {
                    cpu.gpr[2] = EINVAL as u32;
                    return true;
                }
                if let Some(entry) = self.files.get_mut(&fd) {
                    entry.pos = target as u32;
                }
                cpu.gpr[2] = target as u32;
                true
            }
            _ => false,
        }
    }
}

/// Removes the device prefix. `None` if the device is unknown.
fn strip_device(path: &str) -> Option<&str> {
    if !path.contains(':') {
        return Some(path);
    }
    DEVICE_PREFIXES
        .iter()
        .find_map(|prefix| path.strip_prefix(*prefix))
}

/// Replaces `\` with `/`.
fn normalize_path(path: &str) -> String {
    path.replace('\\', "/")
}

/// Converts raw IOP bytes to text (one byte = one Latin-1 character).
fn bytes_to_text(bytes: &[u8]) -> String {
    bytes.iter().map(|&byte| char::from(byte)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn device_prefixes_are_stripped() {
        assert_eq!(strip_device("cdrom0:\\FOO\\BAR"), Some("\\FOO\\BAR"));
        assert_eq!(strip_device("host:/x"), Some("/x"));
        assert_eq!(strip_device("cdrom:FILE"), Some("FILE"));
        assert_eq!(strip_device("FILE;1"), Some("FILE;1"));
        assert_eq!(strip_device("mc0:/SAVE"), None);
    }

    #[test]
    fn backslashes_become_slashes() {
        assert_eq!(normalize_path("\\A\\B.IRX"), "/A/B.IRX");
    }
}

// ------------------------------------------------------------ IOP instant
impl IopIoman {
    pub fn snap_write(&self, w: &mut crate::snapshot::W) {
        w.usize(self.devices.len());
        for d in self.devices.iter() {
            w.u32(d.address);
            w.u32(d.gp);
            w.opt_str(Some(&d.name));
        }
        let mut f: Vec<(&i32, &OpenFile)> = self.files.iter().collect();
        f.sort_by_key(|(k, _)| **k);
        w.usize(f.len());
        for (k, o) in f {
            w.i32(*k);
            w.u32(o.lsn);
            w.u32(o.size);
            w.u32(o.pos);
        }
        w.i32(self.next_fd);
    }

    pub fn snap_read(&mut self, r: &mut crate::snapshot::R) -> std::io::Result<()> {
        self.reset();
        let n = r.usize()?;
        for _ in 0..n {
            let address = r.u32()?;
            let gp = r.u32()?;
            let name = r.opt_str()?.unwrap_or_default();
            self.devices.push(Device { address, gp, name });
        }
        let n = r.usize()?;
        for _ in 0..n {
            let k = r.i32()?;
            let o = OpenFile { lsn: r.u32()?, size: r.u32()?, pos: r.u32()? };
            self.files.insert(k, o);
        }
        self.next_fd = r.i32()?;
        Ok(())
    }
}
