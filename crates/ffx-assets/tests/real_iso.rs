//! Tests on the real ISO (ignored if FFX_ISO is not defined).
use ffx_assets::iso::Iso;
use std::path::PathBuf;

fn iso() -> Option<Iso> {
    let p = PathBuf::from(std::env::var_os("FFX_ISO")?);
    Some(Iso::open_data(&p).expect("opening the ISO"))
}

#[test]
fn files_table() {
    let Some(iso) = iso() else { return };
    // 16 255 entries (7 353 files + 8 902 separators), first entries = ISO9660 list
    assert_eq!(iso.inputs.len(), 16255);
    assert_eq!(iso.inputs[0].sector_value, 345); // SCES_504.91
    assert_eq!(iso.inputs[0].disc_size, 4731160); // ISO9660 size of the ELF
    assert_eq!(iso.inputs[1].sector_value, 2656); // SYSTEM.CNF
    assert_eq!(iso.inputs.iter().filter(|e| !e.separator).count(), 7353);
}

#[test]
fn file_compressed_system_cnf() {
    let Some(mut iso) = iso() else { return };
    let e = iso.inputs[13];
    assert!(e.compressed);
    let d = iso.read_data(13).unwrap();
    assert_eq!(d.len(), 56);
    assert!(d.starts_with(b"BOOT2 = cdrom0:\\SCES_504.91"));
}

#[test]
fn elf_identical_a_iso9660() {
    let Some(mut iso) = iso() else { return };
    let d = iso.read_data(0).unwrap();
    assert_eq!(&d[..4], b"\x7fELF");
    assert_eq!(d.len(), 4731160);
}
