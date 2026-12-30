//! Tests of the "host folder" memory card (mcserv, libmc client 0x78c000).
//!
//! The structures are those of ps2sdk (common/include/libmc-common.h):
//!   mcDescParam_t  : fd@0 port@4 slot@8 size@12 offset@16 origin@20 buffer@24 param@28 data[16]@32
//!   name_param     : port@0 slot@4 flags@8 maxent@12 ptr@16 name@20
//!
//! These structures are written into the RAM of a real Ctx (as the game does in its
//! buffer 0x78c080 / 0x78c0b0), then Mc::handle is called, exactly as
//! lib.rs does in the block of client 0x78c000.

use ps2_rt::memcard::{Mc, Mem, FNO_CLOSE, FNO_DELETE, FNO_FLUSH, FNO_GET_DIR, FNO_GET_INFO, FNO_INIT, FNO_OPEN, FNO_READ, FNO_SEEK, FNO_WRITE};
use ps2_rt::Ctx;

// Working slots in the simulated EE RAM.
const DESC: u32 = 0x0010_0000;
const NAME: u32 = 0x0011_0000;
const DATA: u32 = 0x0012_0000;
const PARAM: u32 = 0x0013_0000;
const RECV: u32 = 0x0014_0000;
const OUT_TYPE: u32 = 0x0015_0000;

// Globals of the game's libmc: output pointers of sceMcGetInfo.
const G_TYPE_PTR: u32 = 0x0078_c028;
const G_FREE_PTR: u32 = 0x0078_c02c;
const G_FMT_PTR: u32 = 0x0078_c030;

// ps2sdk open modes (fcntl).
const O_RDWR: u32 = 0x0003;
const O_CREATE: u32 = 0x0200;

fn w32(m: &mut dyn Mem, a: u32, v: u32) {
    m.mc_wr(a, &v.to_le_bytes());
}

fn r32(m: &dyn Mem, a: u32) -> u32 {
    let b = m.mc_rd(a, 4);
    u32::from_le_bytes([b[0], b[1], b[2], b[3]])
}

/// Writes a mcDescParam_t at DESC.
fn desc(m: &mut dyn Mem, fd: u32, port: u32, slot: u32, size: u32, origin: u32, buffer: u32, param: u32) {
    w32(m, DESC, fd);
    w32(m, DESC + 4, port);
    w32(m, DESC + 8, slot);
    w32(m, DESC + 12, size);
    w32(m, DESC + 16, 0); // offset
    w32(m, DESC + 20, origin);
    w32(m, DESC + 24, buffer);
    w32(m, DESC + 28, param);
}

/// Writes a name_param (port, slot, flags, maxent, pointer, name) at NAME.
fn name_param(m: &mut dyn Mem, port: u32, slot: u32, flags: u32, maxent: u32, ptr: u32, name: &str) {
    w32(m, NAME, port);
    w32(m, NAME + 4, slot);
    w32(m, NAME + 8, flags);
    w32(m, NAME + 12, maxent);
    w32(m, NAME + 16, ptr);
    let mut buf = [0u8; 1024];
    let b = name.as_bytes();
    buf[..b.len()].copy_from_slice(b);
    m.mc_wr(NAME + 20, &buf);
}

fn root(tag: &str) -> std::path::PathBuf {
    let p = std::env::temp_dir().join(format!(
        "t15mc-{}-{}-{}",
        tag,
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let _ = std::fs::remove_dir_all(&p);
    p
}

/// sceMcInit (fno 0xfe): recv = {0, mcserv, mcman}, versions accepted by libmc.
#[test]
fn memcard_init_announce_versions_mcserv_and_mcman() {
    let r = root("init");
    let mut mc = Mc::new(r.clone());
    let mut c = Ctx::new();
    desc(&mut c, 0, 0, 0, 0, 0, 0, 0);
    let res = mc.handle(&mut c, DESC, RECV, FNO_INIT);
    assert_eq!(res, 0);
    assert_eq!(r32(&c, RECV), 0);
    let vserv = r32(&c, RECV + 4);
    let vman = r32(&c, RECV + 8);
    assert!(vserv >= 0x205, "mcserv {vserv:#x} < 0x205 (libmc would refuse the bind)");
    assert!(vman >= 0x206, "mcman {vman:#x} < 0x206");
    let _ = std::fs::remove_dir_all(&r);
}

/// sceMcGetInfo (fno 0x01): formatted PS2 card, free space > 0, result read
/// from mcEndParam2_t (type@0, free@4, formatted@144) and from the libmc pointers.
#[test]
fn memcard_get_info_says_map_ps2_formatted() {
    let r = root("info");
    let mut mc = Mc::new(r.clone());
    let mut c = Ctx::new();
    w32(&mut c, G_TYPE_PTR, OUT_TYPE);
    w32(&mut c, G_FREE_PTR, OUT_TYPE + 4);
    w32(&mut c, G_FMT_PTR, OUT_TYPE + 8);
    // port @4, slot @8 (mcDescParam_t), param @28.
    desc(&mut c, 0, 0, 0, 0, 0, 0, PARAM);
    let res = mc.handle(&mut c, DESC, RECV, FNO_GET_INFO);
    assert_eq!(res, 0, "card present -> 0");
    assert_eq!(r32(&c, OUT_TYPE), 2, "type = sceMcTypePS2");
    let free = r32(&c, OUT_TYPE + 4);
    assert!(free > 0 && free <= 0x1f00, "free clusters {free}");
    assert_eq!(r32(&c, OUT_TYPE + 8), 1, "formatted = 1");
    assert_eq!(r32(&c, PARAM), 2);
    assert_eq!(r32(&c, PARAM + 4), free);
    assert_eq!(r32(&c, PARAM + 144), 1);

    // Slot inexistant -> -4.
    desc(&mut c, 0, 0, 1, 0, 0, 0, PARAM);
    assert_eq!(mc.handle(&mut c, DESC, RECV, FNO_GET_INFO), -4);
    let _ = std::fs::remove_dir_all(&r);
}

/// sceMcOpen on a missing file, without a creation flag: -4 (sceMcResNoEntry).
#[test]
fn memcard_open_file_absent_return_it_less4() {
    let r = root("openabs");
    let mut mc = Mc::new(r.clone());
    let mut c = Ctx::new();
    name_param(&mut c, 0, 0, O_RDWR, 0, 0, "/BESCES-50491SAVE/absent.bin");
    assert_eq!(mc.handle(&mut c, NAME, RECV, FNO_OPEN), -4);
    assert!(!r.join("BESCES-50491SAVE/absent.bin").exists());
    let _ = std::fs::remove_dir_all(&r);
}

/// Full round trip: folder creation (Open flags 0x40), Open + creation
/// flags, Write, Close, re-Open, Read, and verification of the host file.
#[test]
fn memcard_go_return_value_write_then_read() {
    let r = root("rw");
    let mut mc = Mc::new(r.clone());
    let mut c = Ctx::new();

    // mkdir (libmc mcMkDir = open with flags 0x40).
    name_param(&mut c, 0, 0, 0x40, 0, 0, "/BESCES-50491SAVE");
    assert_eq!(mc.handle(&mut c, NAME, RECV, FNO_OPEN), 0, "mkdir");
    assert!(r.join("BESCES-50491SAVE").is_dir());

    // Content to write: 64 well-identified bytes.
    let payload: Vec<u8> = (0..64u32).map(|i| (i * 7 + 3) as u8).collect();
    c.mc_wr(DATA, &payload);

    // Open with creation.
    name_param(&mut c, 0, 0, O_RDWR | O_CREATE, 0, 0, "/BESCES-50491SAVE/save.bin");
    let fd = mc.handle(&mut c, NAME, RECV, FNO_OPEN);
    assert_eq!(fd, 0, "first descriptor");
    // Write : size@12, origin@20, buffer@24, data@32.
    desc(&mut c, fd as u32, 0, 0, 64, 0, DATA, 0);
    assert_eq!(mc.handle(&mut c, DESC, RECV, FNO_WRITE), 64);
    desc(&mut c, fd as u32, 0, 0, 0, 0, 0, 0);
    assert_eq!(mc.handle(&mut c, DESC, RECV, FNO_CLOSE), 0);

    let host = r.join("BESCES-50491SAVE/save.bin");
    assert_eq!(std::fs::read(&host).unwrap(), payload, "host file written");

    // Read back: Open + Read into a blank EE buffer.
    c.mc_wr(DATA, &[0u8; 64]);
    name_param(&mut c, 0, 0, O_RDWR, 0, 0, "/BESCES-50491SAVE/save.bin");
    let fd = mc.handle(&mut c, NAME, RECV, FNO_OPEN);
    assert!(fd >= 0, "reouverture fd={fd}");
    desc(&mut c, fd as u32, 0, 0, 64, 0, DATA, PARAM);
    assert_eq!(mc.handle(&mut c, DESC, RECV, FNO_READ), 64);
    assert_eq!(c.mc_rd(DATA, 64), payload, "data read back at the EE address of the packet");
    let _ = std::fs::remove_dir_all(&r);
}

/// Seek + partial read (origin 0/1/2) and deletion.
#[test]
fn memcard_seek_then_read_then_delete() {
    let r = root("seek");
    let mut mc = Mc::new(r.clone());
    let mut c = Ctx::new();
    c.mc_wr(DATA, b"ABCDEFGH");
    name_param(&mut c, 0, 0, O_RDWR | O_CREATE, 0, 0, "/f.bin");
    let fd = mc.handle(&mut c, NAME, RECV, FNO_OPEN) as u32;
    desc(&mut c, fd, 0, 0, 8, 0, DATA, 0);
    assert_eq!(mc.handle(&mut c, DESC, RECV, FNO_WRITE), 8);
    // Seek from the start to 4.
    desc(&mut c, fd, 0, 0, 0, 0, 0, 0);
    w32(&mut c, DESC + 16, 4); // offset
    w32(&mut c, DESC + 20, 0); // origin = SET
    assert_eq!(mc.handle(&mut c, DESC, RECV, FNO_SEEK), 4);
    c.mc_wr(DATA, &[0u8; 4]);
    desc(&mut c, fd, 0, 0, 4, 0, DATA, PARAM);
    assert_eq!(mc.handle(&mut c, DESC, RECV, FNO_READ), 4);
    assert_eq!(c.mc_rd(DATA, 4), b"EFGH".to_vec());
    desc(&mut c, fd, 0, 0, 0, 0, 0, 0);
    assert_eq!(mc.handle(&mut c, DESC, RECV, FNO_CLOSE), 0);
    name_param(&mut c, 0, 0, 0, 0, 0, "/f.bin");
    assert_eq!(mc.handle(&mut c, NAME, RECV, FNO_DELETE), 0);
    assert!(!r.join("f.bin").exists());
    name_param(&mut c, 0, 0, 0, 0, 0, "/f.bin");
    assert_eq!(mc.handle(&mut c, NAME, RECV, FNO_DELETE), -4);
    let _ = std::fs::remove_dir_all(&r);
}

/// sceMcGetDir (fno 0x0d): "." , ".." then the folder's entries, 64 bytes
/// each (name at +32). mode/maxent are at offsets 8 and 12 of the name_param.
#[test]
fn memcard_get_dir_list_folder() {
    let r = root("getdir");
    std::fs::create_dir_all(r.join("BESCES-50491SAVE")).unwrap();
    std::fs::write(r.join("BESCES-50491SAVE/save.bin"), vec![0u8; 300]).unwrap();
    let mut mc = Mc::new(r.clone());
    let mut c = Ctx::new();
    // Search for everything under /BESCES-50491SAVE ("*").
    name_param(&mut c, 0, 0, 0, 8, PARAM, "/BESCES-50491SAVE/*");
    let n = mc.handle(&mut c, NAME, RECV, FNO_GET_DIR);
    assert_eq!(n, 3, "., .., save.bin");
    let names: Vec<String> = (0..n as u32)
        .map(|k| {
            let e = c.mc_rd(PARAM + k * 64, 64);
            let nm = &e[32..64];
            let end = nm.iter().position(|&b| b == 0).unwrap_or(32);
            String::from_utf8_lossy(&nm[..end]).to_string()
        })
        .collect();
    assert_eq!(names[0], ".");
    assert_eq!(names[1], "..");
    assert_eq!(names[2], "save.bin");
    // Size and attribute of the file (entry 2: "." and ".." are at 0 and 1).
    assert_eq!(r32(&c, PARAM + 2 * 64 + 16), 300, "FileSizeByte");
    let attr = r32(&c, PARAM + 2 * 64 + 20) & 0xffff;
    assert_ne!(attr & 0x0010, 0, "attribute \"file\" (0x10)");
    // A second call without mode 0 continues (cursor): here exhausted -> 0.
    name_param(&mut c, 0, 0, 1, 8, PARAM, "/BESCES-50491SAVE/*");
    assert_eq!(mc.handle(&mut c, NAME, RECV, FNO_GET_DIR), 0);
    // Pattern of the game's saves: neither "." nor "..", otherwise the card read fails in the menu.
    name_param(&mut c, 0, 0, 0, 1, PARAM, "/BESCES-50491FF0906??");
    assert_eq!(mc.handle(&mut c, NAME, RECV, FNO_GET_DIR), 0, "card without saves");
    std::fs::create_dir_all(r.join("BESCES-50491FF090600")).unwrap();
    name_param(&mut c, 0, 0, 0, 1, PARAM, "/BESCES-50491FF0906??");
    assert_eq!(mc.handle(&mut c, NAME, RECV, FNO_GET_DIR), 1);
    assert!(c.mc_rd(PARAM, 64)[32..].starts_with(b"BESCES-50491FF090600"));
    // Missing folder -> -4 (folder name error, as in ps2sdk).
    name_param(&mut c, 0, 0, 0, 8, PARAM, "/INEXXISTANT/*");
    assert_eq!(mc.handle(&mut c, NAME, RECV, FNO_GET_DIR), -4, "folder absent = -4");
    let _ = std::fs::remove_dir_all(&r);
}

/// End to end: the host folder is a REAL memory card (FFX_MC_DIR).
/// A save is written in the FFX format (BASCUS folder / BESCES file),
/// the files on disk are checked, then read back by the same path.
#[test]
fn memcard_e2e_save_disc_written_then_reread() {
    let dir = std::path::PathBuf::from(
        std::env::var("FFX_MC_E2E_DIR").unwrap_or_else(|_| "./memcard_e2e".to_string()),
    );
    let _ = std::fs::remove_dir_all(&dir);
    let mut mc = Mc::new(dir.clone());
    let mut c = Ctx::new();

    // INIT + GET_INFO: formatted PS2 card, present, with free space.
    desc(&mut c, 0, 0, 0, 0, 0, 0, 0);
    assert_eq!(mc.handle(&mut c, DESC, RECV, FNO_INIT), 0);
    assert_eq!(r32(&c, RECV + 4) >= 0x205, true, "version mcserv");
    w32(&mut c, G_TYPE_PTR, OUT_TYPE);
    w32(&mut c, G_FREE_PTR, OUT_TYPE + 4);
    w32(&mut c, G_FMT_PTR, OUT_TYPE + 8);
    desc(&mut c, 0, 0, 0, 0, 0, 0, PARAM);
    assert_eq!(mc.handle(&mut c, DESC, RECV, FNO_GET_INFO), 0);
    assert_eq!(r32(&c, OUT_TYPE), 2, "type PS2");
    assert_eq!(r32(&c, OUT_TYPE + 8), 1, "formatted");
    assert!(r32(&c, OUT_TYPE + 4) > 0, "free clusters");

    // The game's exact names (string read from EE RAM: "BESCES-50491FF0906%02d"):
    // folder /BESCES-50491, file BESCES-50491FF090600 for slot 00.
    let folder_value = "/BESCES-50491";
    let file_value = "/BESCES-50491/BESCES-50491FF090600";
    name_param(&mut c, 0, 0, 0x40, 0, 0, folder_value);
    assert_eq!(mc.handle(&mut c, NAME, RECV, FNO_OPEN), 0, "mkdir BESCES-50491");
    assert!(dir.join("BESCES-50491").is_dir());

    // Write of a 512-byte save image.
    let payload: Vec<u8> = (0..512u32).map(|i| (i.wrapping_mul(37).wrapping_add(11)) as u8).collect();
    c.mc_wr(DATA, &payload);
    name_param(&mut c, 0, 0, O_RDWR | O_CREATE, 0, 0, file_value);
    let fd = mc.handle(&mut c, NAME, RECV, FNO_OPEN);
    assert!(fd >= 0, "open creation fd={fd}");
    desc(&mut c, fd as u32, 0, 0, 512, 0, DATA, 0);
    assert_eq!(mc.handle(&mut c, DESC, RECV, FNO_WRITE), 512, "write");
    // FLUSH then CLOSE must make the file visible on disk.
    desc(&mut c, fd as u32, 0, 0, 0, 0, 0, 0);
    assert_eq!(mc.handle(&mut c, DESC, RECV, FNO_FLUSH), 0, "flush");
    assert_eq!(mc.handle(&mut c, DESC, RECV, FNO_CLOSE), 0, "close");
    let disc = dir.join("BESCES-50491/BESCES-50491FF090600");
    assert_eq!(std::fs::read(&disc).unwrap(), payload, "real file written and flushed");

    // GetDir must announce the save to the "Load game" menu.
    name_param(&mut c, 0, 0, 0, 8, PARAM, "/BESCES-50491/*");
    let n = mc.handle(&mut c, NAME, RECV, FNO_GET_DIR);
    assert_eq!(n, 3, "., .., BESCES");
    let e = c.mc_rd(PARAM + 2 * 64, 64);
    assert!(e[32..].starts_with(b"BESCES-50491FF090600"), "getdir entry");
    assert_eq!(r32(&c, PARAM + 2 * 64 + 16), 512, "getdir size");

    // Read back by the same path.
    c.mc_wr(DATA, &[0u8; 512]);
    name_param(&mut c, 0, 0, O_RDWR, 0, 0, file_value);
    let fd2 = mc.handle(&mut c, NAME, RECV, FNO_OPEN);
    assert!(fd2 >= 0, "reopen");
    desc(&mut c, fd2 as u32, 0, 0, 512, 0, DATA, PARAM);
    assert_eq!(mc.handle(&mut c, DESC, RECV, FNO_READ), 512, "read");
    assert_eq!(c.mc_rd(DATA, 512), payload, "identity after a disk round trip");
    desc(&mut c, fd2 as u32, 0, 0, 0, 0, 0, 0);
    assert_eq!(mc.handle(&mut c, DESC, RECV, FNO_CLOSE), 0);

    // Deletion and cleanup (FFX_MC_E2E_KEEP=1 keeps the written card
    // as file evidence for the report).
    let keep = std::env::var("FFX_MC_E2E_KEEP").is_ok();
    if !keep {
        name_param(&mut c, 0, 0, 0, 0, 0, file_value);
        assert_eq!(mc.handle(&mut c, NAME, RECV, FNO_DELETE), 0, "delete file");
        name_param(&mut c, 0, 0, 0, 0, 0, folder_value);
        assert_eq!(mc.handle(&mut c, NAME, RECV, FNO_DELETE), 0, "delete folder");
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// The old mcserv numbers (0x70..0x80) and the priority change
/// (0x14) are accepted: libmc may choose the old protocol after INIT.
#[test]
fn memcard_old_protocol_and_priority() {
    let r = root("old");
    let mut mc = Mc::new(r.clone());
    let mut c = Ctx::new();
    desc(&mut c, 0, 0, 0, 0, 0, 0, 0);
    assert_eq!(mc.handle(&mut c, DESC, RECV, 0x70), 0, "old INIT");
    assert_eq!(r32(&c, RECV + 4) >= 0x205, true);
    w32(&mut c, G_TYPE_PTR, OUT_TYPE);
    w32(&mut c, G_FREE_PTR, OUT_TYPE + 4);
    w32(&mut c, G_FMT_PTR, OUT_TYPE + 8);
    desc(&mut c, 0, 0, 0, 0, 0, 0, PARAM);
    assert_eq!(mc.handle(&mut c, DESC, RECV, 0x78), 0, "old GET_INFO");
    assert_eq!(r32(&c, OUT_TYPE), 2);
    assert_eq!(mc.handle(&mut c, DESC, RECV, 0x14), 0, "CHG_PRIORITY");
    assert_eq!(mc.last_cmd(), 0x00, "priority does not change the sync command");
    let _ = std::fs::remove_dir_all(&r);
}


/// Regression n05_memcard: a write in the middle or a header rewrite at offset 0 must NOT
/// truncate the end of the file (PS2/mcserv).
#[test]
fn memcard_write_middle_truncate_not() {
    let dir = std::path::PathBuf::from("./memcard_noshrink");
    let _ = std::fs::remove_dir_all(&dir);
    let mut mc = Mc::new(dir.clone());
    let mut c = Ctx::new();
    desc(&mut c, 0, 0, 0, 0, 0, 0, 0);
    assert_eq!(mc.handle(&mut c, DESC, RECV, FNO_INIT), 0);
    name_param(&mut c, 0, 0, O_RDWR | O_CREATE, 0, 0, "/save.bin");
    let fd = mc.handle(&mut c, NAME, RECV, FNO_OPEN);
    assert!(fd >= 0);
    let body: Vec<u8> = (0..512u32).map(|i| (i.wrapping_mul(13).wrapping_add(7)) as u8).collect();
    c.mc_wr(DATA, &body);
    desc(&mut c, fd as u32, 0, 0, 512, 0, DATA, 0);
    assert_eq!(mc.handle(&mut c, DESC, RECV, FNO_WRITE), 512);
    let hdr = [0xABu8; 16];
    c.mc_wr(DATA, &hdr);
    desc(&mut c, fd as u32, 0, 0, 0, 0, 0, 0);
    assert_eq!(mc.handle(&mut c, DESC, RECV, FNO_SEEK), 0);
    desc(&mut c, fd as u32, 0, 0, 16, 0, DATA, 0);
    assert_eq!(mc.handle(&mut c, DESC, RECV, FNO_WRITE), 16);
    desc(&mut c, fd as u32, 0, 0, 0, 0, 0, 0);
    let _ = mc.handle(&mut c, DESC, RECV, FNO_FLUSH);
    let _ = mc.handle(&mut c, DESC, RECV, FNO_CLOSE);
    let disc = std::fs::read(dir.join("save.bin")).unwrap();
    assert_eq!(disc.len(), 512, "size kept after header rewrite");
    assert_eq!(&disc[0..16], &hdr[..], "header rewritten");
    assert_eq!(&disc[16..512], &body[16..512], "body intact");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn memcard_rewind_abandons_pending_writes() {
    use ps2_rt::memcard::{rpc_call, RES_NO_ENTRY};
    use std::fs;
    // The runtime owns a process-wide card. Give this test its own card before
    // the first RPC, without changing the environment of any concurrent tests.
    let Some(folder) = std::env::var_os("FFX_TEST_REWIND_DIR") else {
        let dir = root("rewind");
        fs::create_dir_all(&dir).unwrap();
        let result = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "memcard_rewind_abandons_pending_writes"])
            .env("FFX_TEST_REWIND_DIR", &dir).env("FFX_MC_DIR", &dir)
            .status().unwrap();
        let ran = dir.join("quick.ffxsnap").is_file();
        fs::remove_dir_all(&dir).unwrap();
        assert!(result.success() && ran);
        return;
    };
    let dir = std::path::PathBuf::from(folder);
    let target = dir.join("slot");
    let snapshot = dir.join("quick.ffxsnap");
    let path = snapshot.to_str().unwrap();
    let mut ctx = Ctx::new();
    ctx.vblank_frames = 42;
    ctx.snapshot_save(path).unwrap();
    fs::write(&target, b"complete").unwrap();

    let begin = |c: &mut Ctx, data: &[u8]| {
        name_param(c, 0, 0, O_RDWR | O_CREATE | 0x400, 0, 0, "/slot");
        let fd = rpc_call(c, NAME, RECV, FNO_OPEN);
        assert!(fd >= 0);
        c.mc_wr(DATA, data);
        desc(c, fd as u32, 0, 0, data.len() as u32, 0, DATA, 0);
        assert_eq!(rpc_call(c, DESC, RECV, FNO_WRITE), data.len() as i32);
        fd as u32
    };
    let fd = begin(&mut ctx, b"part");
    ctx.vblank_frames = 84;
    assert_eq!(ctx.snapshot_save(path).unwrap_err().kind(), std::io::ErrorKind::WouldBlock);
    assert!(ctx.snapshot_load(dir.join("missing").to_str().unwrap()).is_err());
    assert!(dir.join("slot.new").exists(), "a failed load leaves the pending write alone");

    ctx.snapshot_load(path).unwrap();
    assert_eq!(ctx.vblank_frames, 42);
    desc(&mut ctx, fd, 0, 0, 0, 0, 0, 0);
    assert_eq!(rpc_call(&mut ctx, DESC, RECV, FNO_CLOSE), RES_NO_ENTRY);
    assert!(!dir.join("slot.new").exists());
    assert_eq!(fs::read(&target).unwrap(), b"complete");

    let next = begin(&mut ctx, b"new");
    assert_ne!(fd, next);
    desc(&mut ctx, next, 0, 0, 0, 0, 0, 0);
    assert_eq!(rpc_call(&mut ctx, DESC, RECV, FNO_CLOSE), 0);
    assert_eq!(fs::read(&target).unwrap(), b"new");
}
