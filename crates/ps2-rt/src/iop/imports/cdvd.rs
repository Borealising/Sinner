// Port of ps2xIOP/ps2recomp, GPL-3.0-or-later.
// C++ source: src/emulator/imports/iop_cdvd.h and iop_cdvd.cpp.
// Not ported: construction of the virtual ISO (addDirectory, directoryBytesFor,
// writeDirectoryRecord, nodes, metadataSectors, imageHandle...). The disc is
// read by sectors via `IopHost::cd_read` / `IopHost::cd_find_file`.

//! `cdvd` IOP import module: drive commands (sceCd*).

use crate::iop::{IopCpuState, IopMemory, IopSystem};

const SECTOR_SIZE: u32 = 2048;
const CDVD_ERROR_NONE: u32 = 0;
const CDVD_ERROR_READ: u32 = 0x30;
const CDVD_TYPE_PS2_DVD: u32 = 0x14;
const CDVD_READY_COMPLETE: u32 = 2;
const CDVD_STATUS_PAUSE: u32 = 0x0A;
const CDVD_INIT_EXIT: u32 = 5;
const CDVD_CALLBACK_READ: u32 = 1;
const CDVD_CALLBACK_SEEK: u32 = 4;
const CDVD_INTERRUPT_READY_BITS: u32 = 0x29;
const EVENT_FLAG_MULTI: u32 = 2;
const CDVD_STREAM_TIMEOUT: u32 = 5000;
const CDVD_SYNC_TIMEOUT: u32 = 15000;
const CDVD_MANAGER_VERSION: u32 = 0x0226;
/// Maximum length of the path read for sceCdSearchFile.
const SEARCH_PATH_LIMIT: usize = 1024;
/// Size of the sceCdlFILE record written in IOP RAM.
const FILE_RECORD_SIZE: usize = 32;

/// Callback waiting to be executed by the kernel (read or seek completed).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CompletionCallback {
    pub address: u32,
    pub gp: u32,
    pub reason: u32,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Callback {
    address: u32,
    gp: u32,
}

/// Module `cdvd`.
#[allow(dead_code)]
#[derive(Debug, Default)]
pub struct IopCdvd {
    callback: Callback,
    completion_callback: Option<CompletionCallback>,
    initialized: bool,
    media_mode: u32,
    current_lsn: u32,
    last_error: u32,
    stream_flag: u32,
    last_read_timeout: u32,
    interrupt_event_flag_id: i32,
}

impl IopCdvd {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn reset(&mut self) {
        *self = Self::default();
    }

    /// Takes the pending callback (only once).
    pub fn take_completion_callback(&mut self) -> Option<CompletionCallback> {
        self.completion_callback.take()
    }

    /// Handles an ordinal of the `cdvd` module. `false` if the ordinal is not handled.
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
            // sceCdInit(mode): 5 = close.
            4 => {
                self.initialized = a0 != CDVD_INIT_EXIT;
                if self.initialized {
                    self.callback = Callback::default();
                    self.completion_callback = None;
                }
                self.last_error = CDVD_ERROR_NONE;
                cpu.gpr[2] = 1;
                true
            }
            // sceCdStandby
            5 => {
                cpu.gpr[2] = 1;
                true
            }
            // sceCdRead(lsn, sectors, buffer)
            6 => {
                if self.read_sectors(sys, a0, a1, a2) {
                    self.signal_command_complete(sys);
                    if self.callback.address != 0 {
                        self.completion_callback = Some(CompletionCallback {
                            address: self.callback.address,
                            gp: self.callback.gp,
                            reason: CDVD_CALLBACK_READ,
                        });
                    }
                    cpu.gpr[2] = 1;
                } else {
                    cpu.gpr[2] = 0;
                }
                true
            }
            // sceCdSeek(lsn)
            7 => {
                self.current_lsn = a0;
                self.last_error = CDVD_ERROR_NONE;
                self.signal_command_complete(sys);
                if self.callback.address != 0 {
                    self.completion_callback = Some(CompletionCallback {
                        address: self.callback.address,
                        gp: self.callback.gp,
                        reason: CDVD_CALLBACK_SEEK,
                    });
                }
                cpu.gpr[2] = 1;
                true
            }
            // sceCdGetError
            8 => {
                cpu.gpr[2] = self.last_error;
                true
            }
            // sceCdSearchFile(result*, path)
            10 => {
                let found = self.search_file(sys, a0, a1);
                cpu.gpr[2] = u32::from(found);
                true
            }
            // sceCdSync
            11 => {
                cpu.gpr[2] = 0;
                true
            }
            // sceCdGetDiskType
            12 => {
                cpu.gpr[2] = CDVD_TYPE_PS2_DVD;
                true
            }
            // sceCdDiskReady
            13 => {
                cpu.gpr[2] = CDVD_READY_COMPLETE;
                true
            }
            // sceCdStatus
            28 => {
                cpu.gpr[2] = CDVD_STATUS_PAUSE;
                true
            }
            // sceCdCallback(function): v0 = previous callback.
            37 => {
                let previous = self.callback.address;
                self.callback = Callback {
                    address: a0,
                    gp: cpu.gpr[28],
                };
                cpu.gpr[2] = previous;
                true
            }
            // sceCdPause / sceCdStop: not critical.
            39 => {
                cpu.gpr[2] = 1;
                true
            }
            // sceCdSC(code, arg)
            50 => {
                cpu.gpr[2] = self.sc(sys, a0, a1);
                true
            }
            // sceCdMmode(mode)
            75 => {
                self.media_mode = a0;
                cpu.gpr[2] = 1;
                true
            }
            _ => false,
        }
    }

    /// Internal control sceCdSC. Unsupported codes return 0.
    fn sc(&mut self, sys: &mut dyn IopSystem, code_raw: u32, a1: u32) -> u32 {
        let code = code_raw as i32;
        match code {
            // Sector translation for dual layer: continuous LSN space, no offset.
            -23 => {
                if a1 != 0 {
                    sys.mem().read32(a1)
                } else {
                    0
                }
            }
            -18 => {
                self.last_read_timeout = if a1 != 0 { sys.mem().read32(a1) } else { 0 };
                0
            }
            -17 => CDVD_STREAM_TIMEOUT,
            -15 => CDVD_SYNC_TIMEOUT,
            -11 => self.ensure_interrupt_event_flag(sys) as u32,
            -9 => CDVD_MANAGER_VERSION,
            -2 => {
                self.last_error = if a1 != 0 {
                    u32::from(sys.mem().read8(a1))
                } else {
                    CDVD_ERROR_NONE
                };
                self.last_error
            }
            -1 | 0 | 1 | 2 => {
                if a1 != 0 {
                    let error = self.last_error & 0xFF;
                    sys.mem().write32(a1, error);
                }
                if code != -1 {
                    self.stream_flag = code as u32;
                }
                self.stream_flag
            }
            _ => 0,
        }
    }

    /// Creates on demand the internal event flag signalled at each command.
    fn ensure_interrupt_event_flag(&mut self, sys: &mut dyn IopSystem) -> i32 {
        if self.interrupt_event_flag_id == 0 {
            self.interrupt_event_flag_id = sys.kernel().create_internal_event_flag(
                EVENT_FLAG_MULTI,
                0,
                CDVD_INTERRUPT_READY_BITS,
            );
        }
        self.interrupt_event_flag_id
    }

    fn signal_command_complete(&self, sys: &mut dyn IopSystem) {
        if self.interrupt_event_flag_id != 0 {
            let _ = sys
                .kernel()
                .set_internal_event_flag(self.interrupt_event_flag_id, CDVD_INTERRUPT_READY_BITS);
        }
    }

    /// Reads `sectors` sectors from `lsn` and copies them into IOP RAM at `destination`.
    fn read_sectors(&mut self, sys: &mut dyn IopSystem, lsn: u32, sectors: u32, destination: u32) -> bool {
        if sectors == 0 {
            self.last_error = CDVD_ERROR_NONE;
            return true;
        }
        let byte_count64 = u64::from(sectors) * u64::from(SECTOR_SIZE);
        if byte_count64 > u64::from(IopMemory::RAM_SIZE)
            || !sys
                .mem()
                .owns_ram_range(destination, byte_count64 as usize)
        {
            self.last_error = CDVD_ERROR_READ;
            return false;
        }

        let mut buffer = vec![0u8; byte_count64 as usize];
        let read_ok = sys.host().cd_read(lsn, sectors, &mut buffer);
        if !read_ok || !sys.mem().write_ram(destination, &buffer) {
            self.last_error = CDVD_ERROR_READ;
            return false;
        }
        self.last_error = CDVD_ERROR_NONE;
        true
    }

    /// sceCdSearchFile: writes {lsn u32, size u32, name[16], date[8]} to `result_address`.
    fn search_file(&self, sys: &mut dyn IopSystem, result_address: u32, name_address: u32) -> bool {
        if result_address == 0 || name_address == 0 {
            return false;
        }
        let path_bytes = sys.mem().read_cstr_bytes(name_address, SEARCH_PATH_LIMIT);
        let path: String = path_bytes.iter().map(|&byte| char::from(byte)).collect();
        let (lsn, size) = match sys.host().cd_find_file(&path) {
            Some(found) => found,
            None => return false,
        };

        let mut record = [0u8; FILE_RECORD_SIZE];
        record[0..4].copy_from_slice(&lsn.to_le_bytes());
        record[4..8].copy_from_slice(&size.to_le_bytes());
        let name = sce_file_name(&path);
        let name_length = name.len().min(16);
        record[8..8 + name_length].copy_from_slice(&name[..name_length]);
        sys.mem().write_ram(result_address, &record)
    }
}

/// sceCdlFILE name: last component of the path, in uppercase, suffix `;1` if absent,
/// truncated to 16 bytes.
fn sce_file_name(path: &str) -> Vec<u8> {
    let after_device = path.rsplit(':').next().unwrap_or(path);
    let leaf = after_device
        .rsplit(|c: char| c == '/' || c == '\\')
        .next()
        .unwrap_or(after_device);
    let mut name: Vec<u8> = leaf.bytes().map(|byte| byte.to_ascii_uppercase()).collect();
    if !name.contains(&b';') {
        name.extend_from_slice(b";1");
    }
    name.truncate(16);
    name
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_name_is_last_component_uppercased() {
        assert_eq!(sce_file_name("cdrom0:\\FFX\\sound\\iopsound.irx"), b"IOPSOUND.IRX;1".to_vec());
        assert_eq!(sce_file_name("/A/B.TXT;1"), b"B.TXT;1".to_vec());
    }

    #[test]
    fn file_name_is_truncated_to_sixteen_bytes() {
        let name = sce_file_name("VERYLONGFILENAMEFORTEST.DAT");
        assert_eq!(name.len(), 16);
        assert_eq!(&name[..], &b"VERYLONGFILENAME"[..]);
    }
}

// ------------------------------------------------------------ IOP instant
impl IopCdvd {
    pub fn snap_write(&self, w: &mut crate::snapshot::W) {
        w.u32(self.callback.address);
        w.u32(self.callback.gp);
        w.bool(self.completion_callback.is_some());
        if let Some(c) = self.completion_callback {
            w.u32(c.address);
            w.u32(c.gp);
            w.u32(c.reason);
        }
        w.bool(self.initialized);
        w.u32(self.media_mode);
        w.u32(self.current_lsn);
        w.u32(self.last_error);
        w.u32(self.stream_flag);
        w.u32(self.last_read_timeout);
        w.i32(self.interrupt_event_flag_id);
    }

    pub fn snap_read(&mut self, r: &mut crate::snapshot::R) -> std::io::Result<()> {
        self.callback = Callback { address: r.u32()?, gp: r.u32()? };
        self.completion_callback =
            if r.bool()? { Some(CompletionCallback { address: r.u32()?, gp: r.u32()?, reason: r.u32()? }) } else { None };
        self.initialized = r.bool()?;
        self.media_mode = r.u32()?;
        self.current_lsn = r.u32()?;
        self.last_error = r.u32()?;
        self.stream_flag = r.u32()?;
        self.last_read_timeout = r.u32()?;
        self.interrupt_event_flag_id = r.i32()?;
        Ok(())
    }
}
