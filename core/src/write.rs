//! Writes an image to a key, then reads everything back.

use crate::error::{Error, Result};
use crate::image::Image;
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::io::{Read, Seek, SeekFrom, Write};
use std::sync::atomic::{AtomicBool, Ordering};

/// Size of a write, and of what is held back until the end.
pub const CHUNK: usize = 4 << 20;
/// Raw devices want whole blocks, at addresses and in memory alike.
const ALIGN: usize = 4096;

#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Step {
    Copy,
    Check,
}

/// Memory placed on a block boundary.
struct Buffer {
    raw: Vec<u8>,
    start: usize,
}
impl Buffer {
    fn new() -> Buffer {
        let raw = vec![0u8; CHUNK + ALIGN];
        let start = raw.as_ptr().align_offset(ALIGN);
        Buffer { raw, start }
    }
    fn get(&mut self) -> &mut [u8] {
        &mut self.raw[self.start..self.start + CHUNK]
    }
}

/// `sync` must send what the system still holds in memory to the key, and forget it.
pub fn write<D: Read + Write + Seek>(
    image: &mut Image,
    device: &mut D,
    key_size: u64,
    mut sync: impl FnMut(&mut D) -> std::io::Result<()>,
    cancel: &AtomicBool,
    mut progress: impl FnMut(Step, u64, u64),
) -> Result<()> {
    let len = image.len().next_multiple_of(ALIGN as u64);
    if len > key_size {
        return Err(Error::TooSmall { needed: len, available: key_size });
    }
    let check_cancel = || if cancel.load(Ordering::Relaxed) { Err(Error::Cancelled) } else { Ok(()) };
    let mut buffer = Buffer::new();

    // Old partition tables go first, at both ends: a key left half-written must look empty,
    // not like a working key, and no system must try to open it meanwhile.
    let tail = (key_size / ALIGN as u64 * ALIGN as u64).saturating_sub(1 << 20);
    buffer.get().fill(0);
    put(device, 0, &buffer.get()[..CHUNK.min(key_size as usize / ALIGN * ALIGN)])?;
    if tail >= len {
        put(device, tail, &buffer.get()[..1 << 20])?;
    }

    let chunks = len.div_ceil(CHUNK as u64);
    let size = |i: u64| (len - i * CHUNK as u64).min(CHUNK as u64) as usize;
    let mut sums = vec![[0u8; 32]; chunks as usize];
    let mut done = 0;
    progress(Step::Copy, 0, len);
    // The first chunk holds the partition table: it is written last.
    for i in (1..chunks).chain([0]) {
        check_cancel()?;
        let b = &mut buffer.get()[..size(i)];
        image.read_at(i * CHUNK as u64, b)?;
        sums[i as usize] = Sha256::digest(&*b).into();
        put(device, i * CHUNK as u64, b)?;
        done += b.len() as u64;
        progress(Step::Copy, done, len);
    }
    sync(device).map_err(Error::Device)?;

    done = 0;
    progress(Step::Check, 0, len);
    for i in 0..chunks {
        check_cancel()?;
        let b = &mut buffer.get()[..size(i)];
        device.seek(SeekFrom::Start(i * CHUNK as u64)).map_err(Error::Device)?;
        device.read_exact(b).map_err(Error::Device)?;
        if sums[i as usize] != <[u8; 32]>::from(Sha256::digest(&*b)) {
            return Err(Error::Mismatch { offset: i * CHUNK as u64 });
        }
        done += b.len() as u64;
        progress(Step::Check, done, len);
    }
    Ok(())
}

fn put<D: Write + Seek>(device: &mut D, at: u64, data: &[u8]) -> Result<()> {
    device.seek(SeekFrom::Start(at)).and_then(|_| device.write_all(data)).map_err(Error::Device)
}
