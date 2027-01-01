//! Exercise the same preflight used by Quick Load, with an empty runtime.
//! Keep this isolated because snapshot_load_bytes restores process globals.
use ps2_rt::{
    snapshot::{validate_layout, HEADER_LEN},
    Ctx,
};
use std::fs;

#[test]
fn detect_damaged_layout_before_overwriting_the_session() {
    let path = std::env::temp_dir().join(format!(
        "sinner-layout-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let name = path.to_str().unwrap();
    let mut ctx = Ctx::new();
    ctx.pc = 0x1234;
    ctx.ram[5] = 7;
    ctx.snapshot_save(name).unwrap();
    let mut data = fs::read(&path).unwrap();
    fs::remove_file(&path).unwrap();
    let count = validate_layout(&data).unwrap();
    ctx.pc = 0x4567;
    ctx.ram[5] = 8;
    // Sinner's optional field travels with the file, including after export.
    assert_eq!(&data[40..48], &[0; 8]);
    let crc = crc32fast::hash(&data[HEADER_LEN..]);
    data[40..44].copy_from_slice(b"SNR1");
    data[44..48].copy_from_slice(&crc.to_le_bytes());
    assert_eq!(validate_layout(&data).unwrap(), count);
    for index in [40, 44, 1 << 20, data.len() - 128] {
        data[index] ^= 1;
        assert!(validate_layout(&data).is_err());
        assert!(ctx.snapshot_load_bytes(name, &data).is_err());
        assert_eq!((ctx.pc, ctx.ram[5]), (0x4567, 8));
        data[index] ^= 1;
    }
    ctx.snapshot_load_bytes(name, &data).unwrap();
    assert_eq!((ctx.pc, ctx.ram[5]), (0x1234, 7));
    ctx.pc = 0x4567;
    ctx.ram[5] = 8;
    data[40..48].fill(0);
    let end = data.len() - 12;
    assert!(validate_layout(&data[..HEADER_LEN - 1]).is_err());
    for offset in [
        0,
        8,
        12,
        16,
        24,
        28,
        32,
        36,
        HEADER_LEN,
        HEADER_LEN + 11,
        end,
        end + 4,
    ] {
        data[offset] ^= 2;
        assert!(
            validate_layout(&data).is_err(),
            "accepted damage at byte {offset}"
        );
        assert!(ctx.snapshot_load_bytes(name, &data).is_err());
        assert_eq!((ctx.pc, ctx.ram[5]), (0x4567, 8));
        data[offset] ^= 2;
    }
    // Preserve the declared length to distinguish trailing bytes, a nonempty
    // END and a missing END from an incomplete write at the filesystem level.
    data.push(0);
    let size = data.len() as u64;
    data[16..24].copy_from_slice(&size.to_le_bytes());
    assert!(validate_layout(&data).is_err());
    data[end + 4] = 1;
    assert!(validate_layout(&data).is_err());
    data.truncate(end);
    data[16..24].copy_from_slice(&(end as u64).to_le_bytes());
    assert!(validate_layout(&data).is_err());

    // Append a valid, empty alarm list. Older files can omit it.
    ps2_rt::snapshot::put_block(&mut data, b"ALRM", &[0; 12]);
    ps2_rt::snapshot::put_block(&mut data, b"END ", &[]);
    let size = data.len() as u64;
    data[16..24].copy_from_slice(&size.to_le_bytes());
    data[36..40].copy_from_slice(&((count + 1) as u32).to_le_bytes());
    assert_eq!(validate_layout(&data).unwrap(), count + 1);
    ctx.snapshot_load_bytes(name, &data).unwrap();
    assert_eq!((ctx.pc, ctx.ram[5]), (0x1234, 7));

    // The default native state already contains PADM.
    data[end..end + 4].copy_from_slice(b"PADM");
    assert!(validate_layout(&data).is_err());
}
