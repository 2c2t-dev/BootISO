//! Builds a key into a plain file: `cargo run --release --example key -- image.iso key.img 32`
//! (size in GB). Never opens a real disk: the output has to be a new file.

use bootiso_core::{image::Image, iso, windows, write};
use std::fs::{File, OpenOptions};
use std::sync::atomic::AtomicBool;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().collect();
    let key_size = args[3].parse::<u64>()? * 1_000_000_000 / 1_048_576 * 1_048_576;
    let answers = args.get(4).map(std::fs::read).transpose()?;
    let file = File::open(&args[1])?;
    let info = iso::inspect(&file)?;
    println!("{info:?}");
    let mut image = match info.kind {
        iso::Kind::Windows => windows::image(file, windows::Options { key_size, label: "WINDOWS", id: 0x1234_5678, answers })?,
        _ => Image::whole(file)?,
    };
    let mut key = OpenOptions::new().read(true).write(true).create_new(true).open(&args[2])?;
    key.set_len(key_size)?;
    let mut last = 0;
    write::write(
        &mut image,
        &mut key,
        key_size,
        |k| k.sync_all(),
        &AtomicBool::new(false),
        |step, done, total| {
            let percent = done * 10 / total.max(1);
            if percent != last {
                last = percent;
                println!("{step:?} {}0 %", percent);
            }
        },
    )?;
    Ok(())
}
