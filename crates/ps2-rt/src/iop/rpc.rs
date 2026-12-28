//! IOP-side SIF RPC bridge: `sifman` / `sifcmd` imports and calls to the servers
//! registered by the IRX (`sceSifRegisterRpc`).
//!
//! Port of `ps2xIOP/src/emulator/services/iop_rpc.cpp` (ps2recomp,
//! GPL-3.0-or-later). As in the reference, the server function is
//! run SYNCHRONOUSLY from `handle_rpc` (not by the IRX's `sceSifRpcLoop`
//! loop, whose thread sleeps forever on `SleepThread`).

use std::collections::HashMap;

use super::cpu::IopCpuState;
use super::memory::IopMemory;
use super::{IopSystem, LogLevel, RpcRequest, RpcResult};

#[derive(Clone, Copy, Debug, Default)]
pub struct RpcServer {
    pub sid: u32,
    pub server_data: u32,
    pub function: u32,
    pub gp: u32,
    pub buffer: u32,
    pub callback: u32,
    pub callback_buffer: u32,
    pub queue: u32,
}

#[derive(Default)]
pub struct IopRpcBridge {
    servers: HashMap<u32, RpcServer>,
    next_dma_id: u32,
    sif_initialized: bool,
}

impl IopRpcBridge {
    pub fn new() -> Self {
        let mut r = IopRpcBridge::default();
        r.reset();
        r
    }

    pub fn reset(&mut self) {
        self.servers.clear();
        self.next_dma_id = 1;
        self.sif_initialized = false;
    }

    pub fn server_count(&self) -> usize {
        self.servers.len()
    }

    pub fn has_server(&self, sid: u32) -> bool {
        self.servers.get(&sid).map(|s| s.function != 0).unwrap_or(false)
    }

    /// Server registered for `sid`.
    pub fn server(&self, sid: u32) -> Option<RpcServer> {
        self.servers.get(&sid).copied()
    }

    pub fn sids(&self) -> Vec<u32> {
        let mut v: Vec<u32> = self.servers.keys().copied().collect();
        v.sort_unstable();
        v
    }

    /// Temporary bridge installed in the emulator during `handle_rpc` (the real
    /// bridge has been taken out of it): same counters, no server. The IOP threads
    /// run during a wait outside a thread thus see an initialized SIF
    /// and non-zero DMA identifiers (0 = failure for sceSifSetDma).
    pub fn detached(&self) -> IopRpcBridge {
        IopRpcBridge { servers: HashMap::new(), next_dma_id: self.next_dma_id, sif_initialized: self.sif_initialized }
    }

    fn next_dma(&mut self) -> u32 {
        if self.next_dma_id == 0 {
            self.next_dma_id = 1;
        }
        let id = self.next_dma_id;
        self.next_dma_id = self.next_dma_id.wrapping_add(1);
        if self.next_dma_id == 0 || self.next_dma_id > i32::MAX as u32 {
            self.next_dma_id = 1;
        }
        id
    }

    // -----------------------------------------------------------------------
    // sifman
    // -----------------------------------------------------------------------

    pub fn dispatch_sifman_import(&mut self, ordinal: u16, cpu: &mut IopCpuState, sys: &mut dyn IopSystem) -> bool {
        match ordinal {
            4 | 5 => {
                // sceSifDma2Init / sceSifInit
                self.sif_initialized = true;
                cpu.gpr[2] = 0;
            }
            7 => {
                // sceSifSetDma : RAM IOP -> RAM EE
                const DESCRIPTOR_SIZE: u32 = 16;
                const MAX_DESCRIPTORS: u32 = 32;
                let descriptor_address = cpu.gpr[4];
                let descriptor_count = cpu.gpr[5];
                cpu.gpr[2] = 0;
                if descriptor_address == 0 || descriptor_count == 0 || descriptor_count > MAX_DESCRIPTORS {
                    return true;
                }
                let mut raw = vec![0u8; (descriptor_count * DESCRIPTOR_SIZE) as usize];
                if !sys.mem().read_ram(descriptor_address, &mut raw) {
                    return true;
                }
                let word = |i: usize| -> u32 { u32::from_le_bytes([raw[i * 4], raw[i * 4 + 1], raw[i * 4 + 2], raw[i * 4 + 3]]) };
                let mut pending: Vec<(u32, u32, u32)> = Vec::new(); // (source, destination, size)
                let mut largest = 0u32;
                for i in 0..descriptor_count as usize {
                    let source = word(i * 4);
                    let destination = word(i * 4 + 1);
                    let signed_size = word(i * 4 + 2) as i32;
                    if signed_size <= 0 {
                        continue;
                    }
                    let size = signed_size as u32;
                    if !sys.mem().owns_ram_range(source, size as usize) {
                        return true;
                    }
                    pending.push((source, destination, size));
                    largest = largest.max(size);
                }
                let mut scratch = vec![0u8; largest as usize];
                // Validates all the EE destinations before writing anything.
                for &(_, destination, size) in pending.iter() {
                    if !sys.host().read_guest(destination, &mut scratch[..size as usize]) {
                        return true;
                    }
                }
                for &(source, destination, size) in pending.iter() {
                    let buf = &mut scratch[..size as usize];
                    if !sys.mem().read_ram(source, buf) {
                        return true;
                    }
                    if !sys.host().write_guest(destination, buf) {
                        return true;
                    }
                }
                cpu.gpr[2] = self.next_dma();
            }
            8 => {
                // sceSifDmaStat: always "finished"
                cpu.gpr[2] = 0xFFFF_FFFF;
            }
            29 => {
                cpu.gpr[2] = if self.sif_initialized { 1 } else { 0 };
            }
            _ => {
                cpu.gpr[2] = 0;
            }
        }
        true
    }

    // -----------------------------------------------------------------------
    // sifcmd
    // -----------------------------------------------------------------------

    pub fn dispatch_sifcmd_import(&mut self, ordinal: u16, cpu: &mut IopCpuState, sys: &mut dyn IopSystem) -> bool {
        match ordinal {
            4..=11 | 14..=16 => {
                cpu.gpr[2] = 0;
            }
            12 | 13 => {
                // sceSifSendCmd / isceSifSendCmd: packet IOP -> EE
                const HEADER_SIZE: u32 = 16;
                const MAX_PACKET_SIZE: u32 = 112;
                let command_id = cpu.gpr[4];
                let packet_address = cpu.gpr[5];
                let packet_size = cpu.gpr[6];
                let extra_source = cpu.gpr[7];
                let sp = cpu.gpr[29];
                let extra_destination = sys.mem().read32(sp.wrapping_add(16));
                let signed_extra_size = sys.mem().read32(sp.wrapping_add(20)) as i32;
                cpu.gpr[2] = 0;
                if packet_address == 0
                    || packet_size < HEADER_SIZE
                    || packet_size > MAX_PACKET_SIZE
                    || !sys.mem().owns_ram_range(packet_address, packet_size as usize)
                {
                    return true;
                }
                let mut packet = vec![0u8; packet_size as usize];
                if !sys.mem().read_ram(packet_address, &mut packet) {
                    return true;
                }
                let mut extra_size = 0u32;
                if signed_extra_size > 0 {
                    extra_size = signed_extra_size as u32;
                    if extra_source == 0
                        || extra_destination == 0
                        || !sys.mem().owns_ram_range(extra_source, extra_size as usize)
                    {
                        return true;
                    }
                    let mut extra = vec![0u8; extra_size as usize];
                    if !sys.mem().read_ram(extra_source, &mut extra) {
                        return true;
                    }
                    if !sys.host().write_guest(extra_destination, &extra) {
                        return true;
                    }
                }
                let size_word = packet_size | (extra_size << 8);
                packet[0..4].copy_from_slice(&size_word.to_le_bytes());
                packet[4..8].copy_from_slice(&extra_destination.to_le_bytes());
                packet[8..12].copy_from_slice(&command_id.to_le_bytes());
                let _ = sys.host().send_sif_command(command_id, &packet);
                cpu.gpr[2] = self.next_dma();
            }
            17 => {
                // sceSifRegisterRpc(sd, sid, func, buf, cfunc, cbuf, qd)
                let sp = cpu.gpr[29];
                let server = RpcServer {
                    server_data: cpu.gpr[4],
                    sid: cpu.gpr[5],
                    function: cpu.gpr[6],
                    gp: cpu.gpr[28],
                    buffer: cpu.gpr[7],
                    callback: sys.mem().read32(sp.wrapping_add(16)),
                    callback_buffer: sys.mem().read32(sp.wrapping_add(20)),
                    queue: sys.mem().read32(sp.wrapping_add(24)),
                };
                if server.server_data != 0 {
                    sys.mem().write32(server.server_data.wrapping_add(0x20), server.sid);
                    sys.mem().write32(server.server_data.wrapping_add(0x28), server.function);
                    sys.mem().write32(server.server_data.wrapping_add(0x2C), server.buffer);
                }
                let msg = format!(
                    "[IOP] sceSifRegisterRpc sid=0x{:x} func=0x{:08x} buf=0x{:08x}",
                    server.sid, server.function, server.buffer
                );
                sys.host().log(LogLevel::Info, &msg);
                cpu.gpr[2] = server.server_data;
                self.servers.insert(server.sid, server);
            }
            18 => {
                cpu.gpr[2] = 0;
            }
            19 => {
                // sceSifSetRpcQueue
                cpu.gpr[2] = cpu.gpr[4];
            }
            20 | 21 => {
                // sceSifGetNextRequest / sceSifExecRequest: no request in
                // the queue (the calls are executed synchronously).
                cpu.gpr[2] = 0;
            }
            22 => {
                // sceSifRpcLoop: the thread sleeps forever.
                sys.kernel().sleep_current(cpu);
                cpu.gpr[2] = 0;
            }
            23 => {
                cpu.gpr[2] = 0;
            }
            24 => {
                // sceSifRemoveRpc
                let server_data = cpu.gpr[4];
                // Smallest identifier among the matches: the HashMap iteration order
                // (RandomState) must not choose the server to remove.
                let found = self.servers.iter().filter(|(_, s)| s.server_data == server_data).map(|(k, _)| *k).min();
                if let Some(k) = found {
                    self.servers.remove(&k);
                }
                cpu.gpr[2] = 0;
            }
            25..=29 => {
                cpu.gpr[2] = 0;
            }
            _ => return false,
        }
        true
    }

    // -----------------------------------------------------------------------
    // Call of a server from the EE
    // -----------------------------------------------------------------------

    pub fn handle_rpc(&mut self, request: &RpcRequest, sys: &mut dyn IopSystem) -> RpcResult {
        let mut result = RpcResult::default();
        let Some(server) = self.servers.get(&request.sid).copied() else { return result };
        if server.function == 0 {
            return result;
        }

        if request.send.size != 0 && server.buffer != 0 {
            let room = IopMemory::RAM_SIZE - server.buffer.min(IopMemory::RAM_SIZE);
            let copy_size = request.send.size.min(room);
            if copy_size != 0 {
                let mut payload = vec![0u8; copy_size as usize];
                if sys.host().read_guest(request.send.address, &mut payload) {
                    let _ = sys.mem().write_ram(server.buffer, &payload);
                }
            }
        }

        // Deferred call: data already in the buffer, size in server_buffer.
        let send_size = if request.mode & super::emulator::RPC_MODE_PRESENT_SIZE != 0 {
            request.server_buffer
        } else {
            request.send.size
        };
        let mut return_pointer = sys.execute_guest_function(
            server.function,
            request.function,
            server.buffer,
            send_size,
            0,
            server.gp,
        );
        if return_pointer == 0 {
            return_pointer = server.buffer;
        }
        if request.receive.address != 0 && request.receive.size != 0 && return_pointer != 0 {
            let physical = IopMemory::physical_address(return_pointer);
            if physical < IopMemory::RAM_SIZE {
                let copy_size = request.receive.size.min(IopMemory::RAM_SIZE - physical);
                let mut data = vec![0u8; copy_size as usize];
                if sys.mem().read_ram(physical, &mut data) {
                    let _ = sys.host().write_guest(request.receive.address, &data);
                }
                if copy_size < request.receive.size {
                    let _ = sys
                        .host()
                        .zero_guest(request.receive.address + copy_size, (request.receive.size - copy_size) as usize);
                }
            }
        }

        result.handled = true;
        result.result_address = request.receive.address;
        result.signal_nowait_completion = true;
        result.signal_completion = true;
        result
    }

    pub fn remove_servers_in_range(&mut self, base: u32, size: u32) {
        self.servers.retain(|_, s| {
            let function = IopMemory::physical_address(s.function);
            !(function >= base && function < base.wrapping_add(size))
        });
    }
}

impl IopRpcBridge {
    /// Merges the servers of a temporary instance (registered while `self` was
    /// out of the emulator).
    pub fn absorb(&mut self, other: IopRpcBridge) {
        for (k, v) in other.servers {
            self.servers.insert(k, v);
        }
        self.sif_initialized |= other.sif_initialized;
        // DMA identifiers distributed by the temporary instance: do not reuse them.
        if other.next_dma_id > self.next_dma_id {
            self.next_dma_id = other.next_dma_id;
        }
    }
}

// ------------------------------------------------------------ IOP instant
impl IopRpcBridge {
    pub fn snap_write(&self, w: &mut crate::snapshot::W) {
        let mut v: Vec<&RpcServer> = self.servers.values().collect();
        v.sort_by_key(|s| s.sid);
        w.usize(v.len());
        for s in v {
            w.u32(s.sid);
            w.u32(s.server_data);
            w.u32(s.function);
            w.u32(s.gp);
            w.u32(s.buffer);
            w.u32(s.callback);
            w.u32(s.callback_buffer);
            w.u32(s.queue);
        }
        w.u32(self.next_dma_id);
        w.bool(self.sif_initialized);
    }

    pub fn snap_read(&mut self, r: &mut crate::snapshot::R) -> std::io::Result<()> {
        self.servers.clear();
        let n = r.usize()?;
        for _ in 0..n {
            let s = RpcServer {
                sid: r.u32()?,
                server_data: r.u32()?,
                function: r.u32()?,
                gp: r.u32()?,
                buffer: r.u32()?,
                callback: r.u32()?,
                callback_buffer: r.u32()?,
                queue: r.u32()?,
            };
            self.servers.insert(s.sid, s);
        }
        self.next_dma_id = r.u32()?;
        self.sif_initialized = r.bool()?;
        Ok(())
    }
}
