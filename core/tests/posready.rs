//! A hand-made ISO 9660 disc with long names, turned into a key that starts Windows PE 2005.

use bootiso_core::{iso, iso9660, posready, windows::Options};
use std::fs::File;

const FILES: [(&str, &str); 4] =
    [("I386", "setupldr.bin"), ("I386", "ntdetect.com"), ("I386/system32", "winpeshl.ini"), ("Setup", "SetupLauncher.exe")];

fn wide(s: &str) -> Vec<u8> {
    s.encode_utf16().flat_map(u16::to_be_bytes).collect()
}
fn record(name: &[u8], block: u32, size: u32, folder: bool) -> Vec<u8> {
    let mut r = vec![0u8; (33 + name.len()).next_multiple_of(2)];
    r[0] = r.len() as u8;
    r[2..6].copy_from_slice(&block.to_le_bytes());
    r[10..14].copy_from_slice(&size.to_le_bytes());
    r[18..24].copy_from_slice(&[108, 12, 1, 16, 0, 0]);
    r[25] = if folder { 2 } else { 0 };
    r[32] = name.len() as u8;
    r[33..33 + name.len()].copy_from_slice(name);
    r
}

/// Blocks: 16 to 18 volume, 20 root, 21 I386, 22 system32, 23 Setup, 30 and on the files.
fn disc() -> File {
    let mut d = vec![0u8; 600 * 2048];
    let mut put = |block: usize, content: &[u8]| d[block * 2048..][..content.len()].copy_from_slice(content);
    for (block, kind) in [(16, 1u8), (17, 2), (18, 255)] {
        let mut v = vec![0u8; 2048];
        v[0] = kind;
        v[1..6].copy_from_slice(b"CD001");
        v[80..84].copy_from_slice(&600u32.to_le_bytes());
        if kind == 2 {
            v[88..91].copy_from_slice(b"%/E");
        }
        v[156..190].copy_from_slice(&record(&[0], 20, 2048, true));
        put(block, &v);
    }
    let dots = [record(&[0], 20, 2048, true), record(&[1], 20, 2048, true)].concat();
    let folder = |list: &[Vec<u8>]| [dots.clone(), list.concat()].concat();
    let file = |i: usize| record(&wide(&format!("{};1", FILES[i].1)), 30 + i as u32, 1000, false);
    put(20, &folder(&[record(&wide("I386"), 21, 2048, true), record(&wide("Setup"), 23, 2048, true)]));
    put(21, &folder(&[file(0), file(1), record(&wide("system32"), 22, 2048, true)]));
    put(22, &folder(&[file(2)]));
    put(23, &folder(&[file(3)]));
    for i in 0..4 {
        put(30 + i, &[i as u8 + 1; 1000]);
    }
    let path = std::env::temp_dir().join(format!("bootiso-posready-{}.iso", std::process::id()));
    std::fs::write(&path, d).unwrap();
    let file = File::open(&path).unwrap();
    // Still readable through the open file, except on Windows where it stays in the temporary folder.
    let _ = std::fs::remove_file(path);
    file
}

#[test]
fn the_loader_finds_its_system() {
    let disc = disc();
    let files = iso9660::files(&disc).unwrap().unwrap();
    let names: Vec<String> = files.iter().map(|f| f.path.join("/")).collect();
    assert_eq!(names, FILES.map(|(folder, name)| format!("{folder}/{name}")));
    assert_eq!(files[0].modified, [2008, 12, 1, 16, 0, 0]);
    assert_eq!(iso::inspect(&disc).unwrap().kind, iso::Kind::Posready);

    let size = 600 << 20;
    let mut image = posready::image(disc, Options { key_size: size, label: "WINDOWS", id: 7, answers: None }).unwrap();
    let mut sector = [0u8; 512];
    image.read_at(1 << 20, &mut sector).unwrap();
    // The boot code loads NTLDR, which is the loader of the disc.
    let loader = u32::from_le_bytes(sector[498..502].try_into().unwrap()) as u64;
    image.read_at(loader * 512, &mut sector).unwrap();
    assert_eq!(sector, [1; 512]);
    let mut key = vec![0u8; image.len() as usize];
    image.read_at(0, &mut key).unwrap();
    for name in [b"NTLDR      ", b"NTDETECTCOM", b"MININT     ", b"I386       ", b"SETUP      "] {
        assert!(key.chunks(32).any(|e| e.starts_with(name)), "{}", String::from_utf8_lossy(name));
    }
}
