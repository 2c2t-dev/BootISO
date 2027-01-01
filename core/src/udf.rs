//! Reads the file tree of a UDF disc image (UDF 1.02 to 2.01, single partition).
//! Microsoft's ISO files keep everything there: their ISO 9660 part only holds a "readme".

use crate::error::{source, Error, Result};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};

const SECTOR: u64 = 2048;
/// A real Windows ISO has about a thousand files: this only stops a crafted image.
const MAX_FILES: usize = 200_000;
const MAX_DEPTH: usize = 32;

#[derive(Debug, Clone)]
pub struct Entry {
    /// Path parts, from the root. The last one is empty for an empty folder (ISO 9660 only).
    pub path: Vec<String>,
    pub size: u64,
    /// Where the content is in the ISO: offset and length in bytes.
    pub extents: Vec<(u64, u64)>,
    pub modified: [u16; 6],
}

impl Entry {
    pub fn is(&self, path: &str) -> bool {
        self.path.join("/").eq_ignore_ascii_case(path)
    }
}

pub struct Udf<'a> {
    file: &'a File,
    partition: u64,
}

struct Node {
    is_dir: bool,
    size: u64,
    extents: Vec<(u64, u64)>,
    modified: [u16; 6],
}

fn u16_at(b: &[u8], o: usize) -> u16 {
    u16::from_le_bytes([b[o], b[o + 1]])
}
fn u32_at(b: &[u8], o: usize) -> u32 {
    u32::from_le_bytes(b[o..o + 4].try_into().unwrap())
}
fn u64_at(b: &[u8], o: usize) -> u64 {
    u64::from_le_bytes(b[o..o + 8].try_into().unwrap())
}
fn damaged(what: &str) -> Error {
    Error::Damaged(format!("UDF {what}"))
}

pub(crate) fn read_at(mut file: &File, offset: u64, len: usize) -> Result<Vec<u8>> {
    let mut buf = vec![0; len];
    file.seek(SeekFrom::Start(offset)).map_err(source)?;
    file.read_exact(&mut buf).map_err(source)?;
    Ok(buf)
}

impl<'a> Udf<'a> {
    /// `None` when the image has no UDF file system.
    pub fn files(file: &'a File) -> Result<Option<Vec<Entry>>> {
        let anchor = match read_at(file, 256 * SECTOR, 512) {
            Ok(a) if u16_at(&a, 0) == 2 => a,
            Ok(_) | Err(Error::Truncated) => return Ok(None),
            Err(e) => return Err(e),
        };
        let (len, start) = (u32_at(&anchor, 16) as u64, u32_at(&anchor, 20) as u64);
        let (mut partition, mut root) = (None, None);
        for i in 0..(len / SECTOR).min(64) {
            let d = read_at(file, (start + i) * SECTOR, SECTOR as usize)?;
            match u16_at(&d, 0) {
                5 => partition = Some(u32_at(&d, 188) as u64),
                6 => root = Some(u32_at(&d, 252) as u64),
                8 => break,
                _ => {}
            }
        }
        let (Some(partition), Some(set)) = (partition, root) else {
            return Err(damaged("volume"));
        };
        let udf = Udf { file, partition };
        let set = read_at(file, (partition + set) * SECTOR, 512)?;
        if u16_at(&set, 0) != 256 {
            return Err(damaged("file set"));
        }
        let mut out = Vec::new();
        udf.walk(u32_at(&set, 404) as u64, &mut Vec::new(), &mut out)?;
        Ok(Some(out))
    }

    fn node(&self, block: u64) -> Result<Node> {
        let base = (self.partition + block) * SECTOR;
        let b = read_at(self.file, base, SECTOR as usize)?;
        let (modified, areas) = match u16_at(&b, 0) {
            261 => (84, 168),
            266 => (92, 208),
            _ => return Err(damaged("file entry")),
        };
        let size = u64_at(&b, 56);
        let at = areas + 8 + u32_at(&b, areas) as usize;
        let len = u32_at(&b, areas + 4) as usize;
        if at.checked_add(len).is_none_or(|end| end > b.len()) {
            return Err(damaged("file entry"));
        }
        let mut extents = Vec::new();
        let step = match u16_at(&b, 34) & 7 {
            0 => 8,
            1 => 16,
            3 => {
                extents.push((base + at as u64, size));
                0
            }
            _ => return Err(damaged("allocation")),
        };
        if step > 0 {
            let mut left = size;
            for ad in b[at..at + len].chunks_exact(step) {
                let raw = u32_at(ad, 0);
                let n = ((raw & 0x3FFF_FFFF) as u64).min(left);
                if n == 0 {
                    break;
                }
                // Holes and continued lists do not exist on a mastered disc.
                if raw >> 30 != 0 {
                    return Err(damaged("allocation"));
                }
                extents.push(((self.partition + u32_at(ad, 4) as u64) * SECTOR, n));
                left -= n;
            }
            if left > 0 {
                return Err(damaged("allocation"));
            }
        }
        let m = &b[modified..modified + 12];
        Ok(Node {
            is_dir: b[27] == 4,
            size,
            extents,
            modified: [u16_at(m, 2), m[4] as u16, m[5] as u16, m[6] as u16, m[7] as u16, m[8] as u16],
        })
    }

    fn walk(&self, block: u64, path: &mut Vec<String>, out: &mut Vec<Entry>) -> Result<()> {
        if path.len() > MAX_DEPTH {
            return Err(damaged("folders"));
        }
        let dir = self.node(block)?;
        if !dir.is_dir || dir.size > 16 << 20 {
            return Err(damaged("folder"));
        }
        let mut data = Vec::new();
        for (offset, len) in &dir.extents {
            data.extend(read_at(self.file, *offset, *len as usize)?);
        }
        let mut at = 0;
        while at + 38 <= data.len() {
            let d = &data[at..];
            if u16_at(d, 0) != 257 {
                return Err(damaged("folder"));
            }
            let (flags, name_len, extra) = (d[18], d[19] as usize, u16_at(d, 36) as usize);
            let name = d.get(38 + extra..38 + extra + name_len).ok_or_else(|| damaged("folder"))?;
            at += (38 + extra + name_len).div_ceil(4) * 4;
            // Deleted entry, or link to the parent folder.
            if flags & 0b1100 != 0 {
                continue;
            }
            let name = decode(name);
            if name.is_empty() || name == "." || name == ".." || name.contains(['/', '\\', '\0']) {
                return Err(damaged("file name"));
            }
            let child = u32_at(d, 24) as u64;
            path.push(name);
            if flags & 0b10 != 0 {
                self.walk(child, path, out)?;
            } else {
                let n = self.node(child)?;
                out.push(Entry { path: path.clone(), size: n.size, extents: n.extents, modified: n.modified });
                if out.len() > MAX_FILES {
                    return Err(damaged("folders"));
                }
            }
            path.pop();
        }
        Ok(())
    }
}

/// OSTA compressed Unicode: 8 or 16 bits per character, told by the first byte.
fn decode(b: &[u8]) -> String {
    match b.split_first() {
        Some((16, rest)) => {
            let units: Vec<u16> = rest.chunks_exact(2).map(|c| u16::from_be_bytes([c[0], c[1]])).collect();
            String::from_utf16_lossy(&units)
        }
        Some((_, rest)) => rest.iter().map(|&c| c as char).collect(),
        None => String::new(),
    }
}
