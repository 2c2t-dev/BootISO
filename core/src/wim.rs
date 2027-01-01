//! Splits a WIM archive into SWM parts that fit on FAT32, without decompressing anything:
//! each part is a new header, resources copied as they are, and a new lookup table.
//! Windows Setup reads `install.swm`, `install2.swm`... by itself.

use crate::error::{Error, Result};
use crate::image::Piece;

const HEADER: usize = 208;
const ENTRY: usize = 50;
const SPANNED: u32 = 0x8;
const RES_FREE: u8 = 0x01;
const RES_METADATA: u8 = 0x02;
const RES_SOLID: u8 = 0x10;

/// Byte ranges of a file inside the ISO, read as one.
pub struct Extents<'a>(pub &'a [(u64, u64)]);

impl Extents<'_> {
    /// The pieces of the ISO that hold `len` bytes from `offset`.
    pub fn slice(&self, mut offset: u64, mut len: u64) -> Result<Vec<Piece>> {
        let mut out = Vec::new();
        for &(start, size) in self.0 {
            if len == 0 {
                break;
            }
            if offset >= size {
                offset -= size;
                continue;
            }
            let n = (size - offset).min(len);
            out.push(Piece::Source { offset: start + offset, len: n });
            len -= n;
            offset = 0;
        }
        if len > 0 {
            return Err(Error::Damaged("WIM: data past the end".into()));
        }
        Ok(out)
    }
}

/// Resource header: size (7 bytes) and flags, offset, uncompressed size.
#[derive(Clone, Copy)]
struct Resource {
    size: u64,
    flags: u8,
    offset: u64,
    original: u64,
}

impl Resource {
    fn parse(b: &[u8]) -> Resource {
        let word = |o: usize| u64::from_le_bytes(b[o..o + 8].try_into().unwrap());
        Resource { size: word(0) & 0xFF_FFFF_FFFF_FFFF, flags: b[7], offset: word(8), original: word(16) }
    }
    fn write(&self, b: &mut [u8]) {
        b[0..8].copy_from_slice(&(self.size | (self.flags as u64) << 56).to_le_bytes());
        b[8..16].copy_from_slice(&self.offset.to_le_bytes());
        b[16..24].copy_from_slice(&self.original.to_le_bytes());
    }
}

/// `read(offset, len)` reads from the archive. Every part is at most `max` bytes.
pub fn split(read: impl Fn(u64, usize) -> Result<Vec<u8>>, extents: &Extents, max: u64) -> Result<Vec<Vec<Piece>>> {
    let damaged = |what: &str| Error::Damaged(format!("WIM: {what}"));
    let header = read(0, HEADER)?;
    if &header[0..8] != b"MSWIM\0\0\0" || u16::from_le_bytes([header[42], header[43]]) != 1 {
        return Err(damaged("header"));
    }
    let table = Resource::parse(&header[48..72]);
    let xml = Resource::parse(&header[72..96]);
    let boot = Resource::parse(&header[96..120]);
    // Both are always stored uncompressed.
    if table.size != table.original || table.size % ENTRY as u64 != 0 || table.size > 256 << 20 || xml.size > 64 << 20 {
        return Err(damaged("tables"));
    }
    let table = read(table.offset, table.size as usize)?;
    let xml_bytes = read(xml.offset, xml.size as usize)?;

    let mut entries = Vec::new();
    for raw in table.chunks_exact(ENTRY) {
        let r = Resource::parse(raw);
        if r.flags & RES_SOLID != 0 {
            return Err(Error::CannotSplit("install.wim".into()));
        }
        if r.flags & RES_FREE == 0 {
            entries.push((r, raw));
        }
    }
    // Folder trees first: all of them must be in the first part. Then in the order of the file.
    entries.sort_by_key(|(r, _)| (r.flags & RES_METADATA == 0, r.offset));

    let fixed = HEADER as u64 + xml_bytes.len() as u64;
    let mut groups: Vec<Vec<(Resource, &[u8])>> = vec![Vec::new()];
    let mut size = fixed;
    for (r, raw) in entries {
        let cost = r.size + ENTRY as u64;
        if fixed + cost > max {
            return Err(Error::CannotSplit("install.wim".into()));
        }
        if size + cost > max {
            if r.flags & RES_METADATA != 0 {
                return Err(Error::CannotSplit("install.wim".into()));
            }
            groups.push(Vec::new());
            size = fixed;
        }
        size += cost;
        groups.last_mut().unwrap().push((r, raw));
    }

    let count = groups.len() as u16;
    let mut parts = Vec::new();
    for (i, group) in groups.iter().enumerate() {
        let mut pieces = vec![Piece::Zeros(0)];
        let mut new_table = Vec::with_capacity(group.len() * ENTRY);
        let mut at = HEADER as u64;
        let mut new_boot = Resource { size: 0, flags: 0, offset: 0, original: 0 };
        for (r, raw) in group {
            let moved = Resource { offset: at, ..*r };
            if boot.size > 0 && r.offset == boot.offset {
                new_boot = moved;
            }
            let mut entry = raw.to_vec();
            moved.write(&mut entry);
            entry[24..26].copy_from_slice(&(i as u16 + 1).to_le_bytes());
            new_table.extend(entry);
            pieces.extend(extents.slice(r.offset, r.size)?);
            at += r.size;
        }
        let mut h = header.clone();
        let flags = u32::from_le_bytes(h[16..20].try_into().unwrap());
        let flags = if count > 1 { flags | SPANNED } else { flags };
        h[16..20].copy_from_slice(&flags.to_le_bytes());
        h[40..42].copy_from_slice(&(i as u16 + 1).to_le_bytes());
        h[42..44].copy_from_slice(&count.to_le_bytes());
        let len = new_table.len() as u64;
        Resource { size: len, flags: RES_METADATA, offset: at, original: len }.write(&mut h[48..72]);
        Resource { offset: at + len, ..xml }.write(&mut h[72..96]);
        new_boot.write(&mut h[96..120]);
        // No integrity table: the copy is checked as a whole after it is written.
        h[124..148].fill(0);
        pieces[0] = Piece::Bytes(h);
        pieces.push(Piece::Bytes(new_table));
        pieces.push(Piece::Bytes(xml_bytes.clone()));
        parts.push(pieces);
    }
    Ok(parts)
}
