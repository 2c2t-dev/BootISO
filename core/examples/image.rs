//! Writes the image of a key into a file: image <iso> <out> <key size in MiB>. To try a key in a virtual machine.
use bootiso_core::{iso, posready, windows};
use std::io::Write;

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let file = std::fs::File::open(&a[1]).unwrap();
    let info = iso::inspect(&file).unwrap();
    println!("{info:?}");
    let options = windows::Options { key_size: a[3].parse::<u64>().unwrap() << 20, label: "BOOTISO", id: 0x1234_5678, answers: None };
    let mut image = match info.kind {
        iso::Kind::Windows => windows::image(file, options),
        iso::Kind::Posready => posready::image(file, options),
        _ => panic!("copied as it is"),
    }
    .unwrap();
    let mut out = std::fs::File::create(&a[2]).unwrap();
    let (mut at, mut buf) = (0, vec![0; 4 << 20]);
    while at < image.len() {
        let n = (image.len() - at).min(buf.len() as u64) as usize;
        image.read_at(at, &mut buf[..n]).unwrap();
        out.write_all(&buf[..n]).unwrap();
        at += n as u64;
    }
    out.set_len(options_size(&a)).unwrap();
}
fn options_size(a: &[String]) -> u64 {
    a[3].parse::<u64>().unwrap() << 20
}
