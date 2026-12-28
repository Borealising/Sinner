use super::*;
use std::path::PathBuf;

fn trial(name_value: &str, content_value: &[u8]) -> (PathBuf, PathBuf) {
    let d = std::env::temp_dir().join(format!("p2s-{}-{name_value}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    let e = d.join("e.p2s");
    std::fs::write(&e, content_value).unwrap();
    (e, d.join("s.ffxsnap"))
}

#[test]
fn crc_known() {
    assert_eq!(crc32(b"123456789"), 0xcbf4_3926);
}

#[test]
fn p2s_step() {
    for (i, c) in [&b""[..], b"bonjour", b"PK\x03\x04", b"PK\x03\x04PK\x05\x06\0\0\0\0\xff\xff\xff\xff\0\0\0\0\xff\xff\xff\xff\0\0"].iter().enumerate() {
        let (e, s) = trial(&format!("n{i}"), c);
        assert!(convert(&e, &s).is_err());
        assert!(thumbnail(&e).is_none());
        assert!(!s.exists());
        std::fs::remove_dir_all(e.parent().unwrap()).unwrap();
    }
}

/// `P2S_ESSAI=<valid state>`: thousands of damaged versions must neither crash nor produce a wrong output.
#[test]
#[ignore]
fn damaged_value() {
    let good = std::fs::read(std::env::var("P2S_TEST").unwrap()).unwrap();
    std::panic::set_hook(Box::new(|i| eprintln!("PANIQUE {i}")));
    let mut x = 0x9e37_79b9_7f4a_7c15u64;
    let mut random_value = |n: usize| {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        (x % n as u64) as usize
    };
    let (mut ok, mut errors_value) = (0, 0);
    for turn in 0..1500 {
        let mut d = good.clone();
        match turn % 4 {
            0 => d.truncate(random_value(good.len())),
            // central directory and end of archive
            1 => (0..1 + random_value(4)).for_each(|_| {
                let p = good.len() - 1 - random_value(1500);
                d[p] = random_value(256) as u8;
            }),
            // local headers and start of the zstd frames
            2 => (0..1 + random_value(8)).for_each(|_| {
                let p = random_value(4000);
                d[p] = random_value(256) as u8;
            }),
            _ => (0..1 + random_value(16)).for_each(|_| {
                let p = random_value(good.len());
                d[p] ^= 1 << random_value(8);
            }),
        }
        let (e, s) = trial("damaged", &d);
        let _ = thumbnail(&e);
        match convert(&e, &s) {
            Ok(()) => ok += 1,
            Err(m) => {
                assert!(!m.is_empty() && !s.exists(), "{m}");
                errors_value += 1;
            }
        }
        let _ = std::fs::remove_file(&s);
        assert_eq!(std::fs::read_dir(e.parent().unwrap()).unwrap().count(), 1, "temporary file left behind");
    }
    println!("damaged: {errors_value} rejected, {ok} accepted (bytes without effect)");
}

#[test]
fn alarms_removed() {
    let block_value = |t: &[u8], n: usize| [t, &(n as u64).to_le_bytes(), &vec![7u8; n]].concat();
    let file_value = |blocks: &[Vec<u8>]| {
        let mut d = vec![0u8; 48];
        d.extend(blocks.concat());
        let t = d.len() as u64;
        d[16..24].copy_from_slice(&t.to_le_bytes());
        d[36..40].copy_from_slice(&(blocks.len() as u32).to_le_bytes());
        d
    };
    let (e, _) = trial("alarms", &file_value(&[block_value(b"PADM", 3), block_value(b"ALRM", 9), block_value(b"END ", 0)]));
    adjust_blocks(&e, &[]).unwrap();
    assert_eq!(std::fs::read(&e).unwrap(), file_value(&[block_value(b"PADM", 3), block_value(b"END ", 0)]));
    adjust_blocks(&e, &block_value(b"SONP", 7)[12..]).unwrap();
    assert_eq!(std::fs::read(&e).unwrap(), file_value(&[block_value(b"SONP", 7), block_value(b"PADM", 3), block_value(b"END ", 0)]));
    std::fs::remove_dir_all(e.parent().unwrap()).unwrap();
}

/// `P2S_LISTE=<file of paths>`: each state has a PNG thumbnail.
#[test]
#[ignore]
fn thumbnails_real() {
    for p in std::fs::read_to_string(std::env::var("P2S_LIST").unwrap()).unwrap().lines() {
        let v = thumbnail(Path::new(p)).unwrap_or_else(|| panic!("{p}"));
        assert!(v.len() > 1000, "{p}");
    }
}
