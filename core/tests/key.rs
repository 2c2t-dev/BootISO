//! Builds a tiny Windows-like key from a hand-made UDF image, and reads it back with other code.

use bootiso_core::image::{total, Image, Piece};
use bootiso_core::{fat32, wim, write, Error};
use std::io::Cursor;
use std::sync::atomic::AtomicBool;

const KEY: u64 = 600 << 20;

fn file(path: &str, content: &[u8]) -> fat32::FileSpec {
    fat32::FileSpec {
        path: path.split('/').map(str::to_string).collect(),
        pieces: vec![Piece::Bytes(content.to_vec())],
        modified: [2026, 12, 31, 23, 59, 58],
    }
}

fn bytes(pieces: Vec<Piece>) -> Vec<u8> {
    let len = total(&pieces) as usize;
    let nothing = std::fs::File::open("Cargo.toml").unwrap();
    let mut out = vec![0; len];
    Image::new(nothing, pieces).read_at(0, &mut out).unwrap();
    out
}

fn u16_at(b: &[u8], o: usize) -> usize {
    u16::from_le_bytes([b[o], b[o + 1]]) as usize
}
fn u32_at(b: &[u8], o: usize) -> usize {
    u32::from_le_bytes(b[o..o + 4].try_into().unwrap()) as usize
}

/// Content of a cluster chain, following the table.
fn chain(key: &[u8], first: usize) -> Vec<u8> {
    let v = &key[1 << 20..];
    let (cluster, reserved, fat) = (v[13] as usize * 512, u16_at(v, 14) * 512, u32_at(v, 36) * 512);
    let mut out = Vec::new();
    let mut c = first;
    while c < 0x0FFF_FFF8 {
        let at = reserved + 2 * fat + (c - 2) * cluster;
        out.extend(&v[at..(at + cluster).min(v.len())]);
        assert_eq!(u32_at(v, reserved + c * 4), u32_at(v, reserved + fat + c * 4), "both tables agree");
        c = u32_at(v, reserved + c * 4);
    }
    out
}

/// Short name (11 characters), first cluster and size of each entry.
fn entries(dir: &[u8]) -> Vec<(String, usize, usize)> {
    dir.chunks(32)
        .take_while(|e| e[0] != 0)
        .filter(|e| e[11] != 0x0F && e[11] & 0x08 == 0)
        .map(|e| (String::from_utf8_lossy(&e[..11]).into(), u16_at(e, 20) << 16 | u16_at(e, 26), u32_at(e, 28)))
        .collect()
}

#[test]
fn files_are_found_through_the_folders() {
    let big: Vec<u8> = (0..20_000u32).map(|i| i as u8).collect();
    let key = bytes(
        fat32::layout(
            vec![file("bootmgr", b"boot"), file("efi/boot/bootx64.efi", &big), file("sources/A long name.xml", b"x"), file("empty", b"")],
            KEY,
            "WINDOWS",
            7,
        )
        .unwrap(),
    );
    assert_eq!(&key[510..512], &[0x55, 0xAA]);
    let root = entries(&chain(&key, 2));
    let find = |list: &[(String, usize, usize)], name: &str| {
        list.iter().find(|e| e.0 == name).unwrap_or_else(|| panic!("{name} in {list:?}")).clone()
    };
    let efi = entries(&chain(&key, find(&root, "EFI        ").1));
    let boot = entries(&chain(&key, find(&efi, "BOOT       ").1));
    let (_, first, size) = find(&boot, "BOOTX64 EFI");
    assert_eq!(chain(&key, first)[..size], big);
    assert_eq!(find(&root, "EMPTY      ").1, 0);
    find(&entries(&chain(&key, find(&root, "SOURCES    ").1)), "ALONGN~1XML");

    // The boot code knows where BOOTMGR is.
    let vbr = &key[1 << 20..];
    assert_eq!(&key[u32_at(vbr, 90 + 408) * 512..][..4], b"boot");
    assert_eq!(u16_at(vbr, 90 + 416), 1);
}

#[test]
fn a_key_too_small_or_a_file_too_big_is_refused() {
    let many = || vec![fat32::FileSpec { path: vec!["a".into()], pieces: vec![Piece::Zeros(700 << 20)], modified: [2026; 6] }];
    assert!(matches!(fat32::layout(many(), KEY, "X", 1), Err(Error::TooSmall { needed, .. }) if needed > 700 << 20));
    let huge = vec![fat32::FileSpec { path: vec!["a".into()], pieces: vec![Piece::Zeros(5 << 30)], modified: [2026; 6] }];
    assert!(matches!(fat32::layout(huge, 32 << 30, "X", 1), Err(Error::CannotSplit(_))));
}

/// A WIM with one folder tree and three files of 1000 bytes, the tree stored last.
fn archive(solid: bool) -> Vec<u8> {
    let mut w = vec![0u8; 208];
    let mut table = Vec::new();
    for (i, flags) in [(1u8, 0u8), (2, 0), (3, 0), (4, 2)] {
        let mut e = [0u8; 50];
        e[..8].copy_from_slice(&(1000u64 | (flags as u64 | if solid { 0x10 } else { 0 }) << 56).to_le_bytes());
        e[8..16].copy_from_slice(&(w.len() as u64).to_le_bytes());
        e[16..24].copy_from_slice(&1000u64.to_le_bytes());
        e[24] = 1;
        e[30] = i;
        table.extend(e);
        w.extend([i; 1000]);
    }
    let mut resource = |at: usize, content: &[u8]| {
        let offset = w.len() as u64;
        w[at..at + 8].copy_from_slice(&(content.len() as u64 | 2 << 56).to_le_bytes());
        w[at + 8..at + 16].copy_from_slice(&offset.to_le_bytes());
        w[at + 16..at + 24].copy_from_slice(&(content.len() as u64).to_le_bytes());
        w.extend(content);
    };
    resource(48, &table);
    resource(72, b"<WIM/>");
    w[..8].copy_from_slice(b"MSWIM\0\0\0");
    w[40..44].copy_from_slice(&[1, 0, 1, 0]);
    w
}

fn split(source: &[u8], max: u64) -> bootiso_core::Result<Vec<Vec<u8>>> {
    let path = std::env::temp_dir().join(format!("bootiso-{}-{max}.wim", std::process::id()));
    std::fs::write(&path, source).unwrap();
    // Cut in two extents, as a large file is in an ISO.
    let extents = [(0, 1500), (1500, source.len() as u64 - 1500)];
    let parts = wim::split(|o, n| Ok(source[o as usize..o as usize + n].to_vec()), &wim::Extents(&extents), max)?;
    let out = parts
        .into_iter()
        .map(|p| {
            let mut b = vec![0; total(&p) as usize];
            Image::new(std::fs::File::open(&path).unwrap(), p).read_at(0, &mut b).unwrap();
            b
        })
        .collect();
    std::fs::remove_file(path).unwrap();
    Ok(out)
}

#[test]
fn an_archive_is_cut_without_losing_anything() {
    let parts = split(&archive(false), 2500).unwrap();
    assert_eq!(parts.len(), 2);
    let mut seen = Vec::new();
    for (i, p) in parts.iter().enumerate() {
        assert!(p.len() <= 2500);
        assert_eq!((u16_at(p, 40), u16_at(p, 42)), (i + 1, 2));
        let (table, len) = (u32_at(p, 56), u32_at(p, 48));
        for e in p[table..table + len].chunks(50) {
            let at = u32_at(e, 8);
            assert_eq!(p[at..at + 1000], [e[30]; 1000]);
            seen.push(e[30]);
        }
        assert!(p.ends_with(b"<WIM/>"));
    }
    // The folder tree comes first, whatever its place in the original.
    assert_eq!(seen, [4, 1, 2, 3]);
    assert!(matches!(split(&archive(true), 2500), Err(Error::CannotSplit(_))));
    assert!(matches!(split(&archive(false), 1100), Err(Error::CannotSplit(_))));
}

fn small_image() -> Image {
    let content: Vec<u8> = (0..9_000_000u32).map(|i| (i / 7) as u8).collect();
    Image::new(std::fs::File::open("Cargo.toml").unwrap(), vec![Piece::Bytes(content)])
}

#[test]
fn what_is_written_is_checked_and_old_tables_go() {
    let size = 16u64 << 20;
    let mut key = Cursor::new(vec![0xEE; size as usize]);
    write::write(&mut small_image(), &mut key, size, |_| Ok(()), &AtomicBool::new(false), |_, _, _| {}).unwrap();
    let key = key.into_inner();
    assert_eq!(key[8_999_999], (8_999_999u32 / 7) as u8);
    assert!(key[key.len() - 512..].iter().all(|&b| b == 0), "the backup table is erased");

    // A key that loses data once written.
    let mut key = Cursor::new(vec![0; size as usize]);
    let lose = |k: &mut Cursor<Vec<u8>>| {
        k.get_mut()[5_000_000] ^= 1;
        Ok(())
    };
    let result = write::write(&mut small_image(), &mut key, size, lose, &AtomicBool::new(false), |_, _, _| {});
    assert!(matches!(result, Err(Error::Mismatch { offset: 4_194_304 })));

    // Stopped on the way: nothing at the start, so the key does not pass for a good one.
    let (mut key, stop) = (Cursor::new(vec![0xEE; size as usize]), AtomicBool::new(false));
    let result = write::write(
        &mut small_image(),
        &mut key,
        size,
        |_| Ok(()),
        &stop,
        |_, done, _| stop.store(done > 0, std::sync::atomic::Ordering::Relaxed),
    );
    assert!(matches!(result, Err(Error::Cancelled)));
    assert!(key.get_ref()[..512].iter().all(|&b| b == 0));
}
