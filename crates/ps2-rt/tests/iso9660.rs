//! Tests of the ISO 9660 reader (`ps2_rt::iso9660`).
//!
//! On a small ISO image built by the test: traversal of a subfolder and names with the ";1" suffix.

use ps2_rt::iso9660::{self, Iso};

const SECTOR_VALUE: usize = 2048;

/// ISO 9660 directory record (double LE/BE fields as in the standard).
fn record(name: &[u8], extent: u32, size: u32, flags: u8) -> Vec<u8> {
    let mut r = vec![0u8; 33 + name.len()];
    let len = r.len() + (name.len() % 2 == 0) as usize; // even length
    r[0] = len as u8;
    r[1] = 0;
    r[2..6].copy_from_slice(&extent.to_le_bytes());
    r[6..10].copy_from_slice(&extent.to_be_bytes());
    r[10..14].copy_from_slice(&size.to_le_bytes());
    r[14..18].copy_from_slice(&size.to_be_bytes());
    // Recording date (7 bytes) left at zero: not read by the module.
    r[25] = flags;
    r[28..30].copy_from_slice(&1u16.to_le_bytes());
    r[30..32].copy_from_slice(&1u16.to_be_bytes());
    r[32] = name.len() as u8;
    r[33..33 + name.len()].copy_from_slice(name);
    r.resize(len, 0);
    r
}

/// Builds a minimal ISO 9660 image at `path`:
///   root: [.] [..] DATA/ (folder) ROOT.TXT;1
///   DATA/: [.] [..] FILE.BIN;1
fn build_iso(path: &std::path::Path) {
    use std::io::{Seek, SeekFrom, Write};
    let mut f = std::fs::File::create(path).unwrap();
    let total = 24 * SECTOR_VALUE;
    f.set_len(total as u64).unwrap();

    // Primary volume descriptor, sector 16.
    let mut pvd = vec![0u8; SECTOR_VALUE];
    pvd[0] = 1;
    pvd[1..6].copy_from_slice(b"CD001");
    pvd[6] = 1;
    pvd[40..40 + 12].copy_from_slice(b"TESTVOL     ");
    pvd[80..84].copy_from_slice(&24u32.to_le_bytes());
    pvd[128..130].copy_from_slice(&(SECTOR_VALUE as u16).to_le_bytes());
    let root = record(&[0u8], 20, SECTOR_VALUE as u32, 0x02);
    pvd[156..156 + root.len()].copy_from_slice(&root);
    f.seek(SeekFrom::Start(16 * SECTOR_VALUE as u64)).unwrap();
    f.write_all(&pvd).unwrap();
    // Set terminator of the descriptors, sector 17.
    let mut term = vec![0u8; SECTOR_VALUE];
    term[0] = 255;
    term[1..6].copy_from_slice(b"CD001");
    term[6] = 1;
    f.seek(SeekFrom::Start(17 * SECTOR_VALUE as u64)).unwrap();
    f.write_all(&term).unwrap();

    // Root directory, sector 20.
    let mut dir = Vec::new();
    dir.extend(record(&[0u8], 20, SECTOR_VALUE as u32, 0x02));
    dir.extend(record(&[1u8], 20, SECTOR_VALUE as u32, 0x02));
    dir.extend(record(b"DATA", 21, SECTOR_VALUE as u32, 0x02));
    dir.extend(record(b"ROOT.TXT;1", 22, 11, 0x00));
    f.seek(SeekFrom::Start(20 * SECTOR_VALUE as u64)).unwrap();
    f.write_all(&dir).unwrap();

    // DATA subdirectory, sector 21.
    let mut sub = Vec::new();
    sub.extend(record(&[0u8], 21, SECTOR_VALUE as u32, 0x02));
    sub.extend(record(&[1u8], 20, SECTOR_VALUE as u32, 0x02));
    sub.extend(record(b"FILE.BIN;1", 23, 5, 0x00));
    f.seek(SeekFrom::Start(21 * SECTOR_VALUE as u64)).unwrap();
    f.write_all(&sub).unwrap();

    // Contenus.
    f.seek(SeekFrom::Start(22 * SECTOR_VALUE as u64)).unwrap();
    f.write_all(b"bonjour iso").unwrap();
    f.seek(SeekFrom::Start(23 * SECTOR_VALUE as u64)).unwrap();
    f.write_all(b"\x01\x02\x03\x04\x05").unwrap();
    f.flush().unwrap();
}

#[test]
fn list_under_folder_and_read_sound_file() {
    let dir = std::env::temp_dir().join(format!("iso9660_test_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("mini.iso");
    build_iso(&path);

    let root_value = iso9660::list_root(&path).expect("root of the test image");
    let names_value: Vec<&str> = root_value.iter().map(|e| e.name.as_str()).collect();
    assert_eq!(names_value, vec!["DATA", "ROOT.TXT"], "names without the ;1 suffix");
    assert!(root_value[0].is_dir);

    let mut iso = Iso::open(&path).unwrap();
    let under_value = iso.list_dir("DATA").expect("DATA subfolder");
    let names_value: Vec<&str> = under_value.iter().map(|e| e.name.as_str()).collect();
    assert_eq!(names_value, vec!["FILE.BIN"]);

    assert_eq!(iso.read_file("ROOT.TXT").unwrap(), b"bonjour iso");
    assert_eq!(iso.read_file("DATA/FILE.BIN").unwrap(), vec![1, 2, 3, 4, 5]);
    assert_eq!(iso.read_file("DATA/FILE.BIN;1").unwrap(), vec![1, 2, 3, 4, 5]);
    assert!(matches!(iso.read_file("ABSENT.BIN"), Err(iso9660::IsoError::NotFound(_))));
    std::fs::remove_dir_all(&dir).ok();
}
