//! Reading the EE RAM of an FFXSNAP snapshot and the game's 3D objects (validation tool).
//!
//! Snapshot format: `ps2-rt/src/snapshot.rs` (48-byte header, then sections
//! `tag(4) length(u64) data`; the `RAM ` section contains the 32 MiB EE RDRAM).
//! 3D object table: see working notes §3 (address 0x300664, step 0x840).

use crate::skin::Mat4;

/// EE address of the pointer to the 3D object array.
pub const OBJECTS_ARRAY_ADDRESS: u32 = 0x0030_0664;
/// Size of a 3D object.
pub const OBJECT_SIZE: u32 = 0x840;
pub const OBJECTS_MAX_COUNT: u32 = 16;
/// "Active object" byte.
pub const ACTIVE_OFFSET: u32 = 2;
/// Pointer to the table of parts (0x30 bytes per part: header, normal bank +4, position bank +8).
pub const OFFSET_TABLE_PARTS: u32 = 0x1c8;
/// Pointer to the model header M.
pub const MODEL_OFFSET: u32 = 0x1cc;
/// Pointer to the bone table (0x140 bytes per bone, world matrix at +0x90).
pub const OFFSET_TABLE_OS: u32 = 0x320;
pub const OS_SIZE: u32 = 0x140;
pub const OFFSET_MATRIX_OS: u32 = 0x90;
pub const SIZE_PART_RAM: u32 = 0x30;
const RAM_MASK: u32 = 0x01ff_ffff;

pub struct Snapshot {
    pub ram: Vec<u8>,
}

/// One active 3D object of the game.
#[derive(Clone, Copy, Debug)]
pub struct ObjectRam {
    pub index_value: u32,
    pub address_value: u32,
    pub model: u32,
    pub table_parts: u32,
    pub table_os: u32,
}

impl Snapshot {
    /// Role: read the RAM section of a snapshot. Outputs: text error if the format is unknown.
    pub fn open_data(path_value: &std::path::Path) -> Result<Snapshot, String> {
        let d = std::fs::read(path_value).map_err(|e| e.to_string())?;
        if d.len() < 48 || &d[..7] != b"FFXSNAP" {
            return Err("not an FFXSNAP snapshot".into());
        }
        let ram_size = u32::from_le_bytes(d[24..28].try_into().unwrap()) as usize;
        let mut o = 48;
        while o + 12 <= d.len() {
            let tag = &d[o..o + 4];
            let ln = u64::from_le_bytes(d[o + 4..o + 12].try_into().unwrap()) as usize;
            if tag == b"RAM " {
                let start_data = o + 12;
                return d.get(start_data..start_data + ram_size).map(|r| Snapshot { ram: r.to_vec() }).ok_or_else(|| "RAM truncated".into());
            }
            o += 12 + ln;
        }
        Err("RAM section missing".into())
    }
    pub fn u8(&self, a: u32) -> u8 {
        self.ram[(a & RAM_MASK) as usize]
    }
    pub fn u16(&self, a: u32) -> u16 {
        let o = (a & RAM_MASK) as usize;
        u16::from_le_bytes([self.ram[o], self.ram[o + 1]])
    }
    pub fn u32(&self, a: u32) -> u32 {
        let o = (a & RAM_MASK) as usize;
        u32::from_le_bytes(self.ram[o..o + 4].try_into().unwrap())
    }
    pub fn f32(&self, a: u32) -> f32 {
        f32::from_bits(self.u32(a))
    }
    pub fn matrix(&self, a: u32) -> Mat4 {
        let mut m = [[0f32; 4]; 4];
        for (i, line_value) in m.iter_mut().enumerate() {
            for (j, v) in line_value.iter_mut().enumerate() {
                *v = self.f32(a + 16 * i as u32 + 4 * j as u32);
            }
        }
        m
    }
    /// Role: active 3D objects (byte +2 non-zero, model and tables present).
    pub fn active_objects(&self) -> Vec<ObjectRam> {
        let base = self.u32(OBJECTS_ARRAY_ADDRESS);
        if base == 0 {
            return Vec::new();
        }
        (0..OBJECTS_MAX_COUNT)
            .filter_map(|i| {
                let a = base + i * OBJECT_SIZE;
                let o = ObjectRam {
                    index_value: i,
                    address_value: a,
                    model: self.u32(a + MODEL_OFFSET),
                    table_parts: self.u32(a + OFFSET_TABLE_PARTS),
                    table_os: self.u32(a + OFFSET_TABLE_OS),
                };
                (self.u8(a + ACTIVE_OFFSET) != 0 && o.model != 0 && o.table_parts != 0 && o.table_os != 0).then_some(o)
            })
            .collect()
    }
    /// Role: world matrix of bone `os` of an object (record of 0x140 bytes, matrix at +0x90).
    pub fn os_matrix(&self, object: &ObjectRam, os: u16) -> Mat4 {
        self.matrix(object.table_os + os as u32 * OS_SIZE + OFFSET_MATRIX_OS)
    }
    /// Role: address of the position bank (+8) or normal bank (+4) of a part.
    pub fn bank(&self, object: &ObjectRam, part: u16, normals: bool) -> u32 {
        self.u32(object.table_parts + part as u32 * SIZE_PART_RAM + if normals { 4 } else { 8 })
    }
}
