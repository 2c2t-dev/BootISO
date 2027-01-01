//! Reads the file tree of an ISO 9660 disc image, with its long names (Joliet) when it has them.
//! Discs made before Windows Vista keep their files there.

use crate::error::{Error, Result};
use crate::udf::{read_at, Entry};
use std::fs::File;

const SECTOR: u64 = 2048;
const MAX_FILES: usize = 200_000;
const MAX_DEPTH: usize = 32;

fn u32_at(b: &[u8], o: usize) -> u32 {
    u32::from_le_bytes(b[o..o + 4].try_into().unwrap())
}
fn damaged(what: &str) -> Error {
    Error::Damaged(format!("ISO 9660 {what}"))
}

/// `None` when the image is not an ISO 9660 disc.
pub fn files(file: &File) -> Result<Option<Vec<Entry>>> {
    let (mut root, mut joliet) = (None, false);
    for i in 16..32 {
        let d = match read_at(file, i * SECTOR, SECTOR as usize) {
            Err(Error::Truncated) => break,
            d => d?,
        };
        if &d[1..6] != b"CD001" || d[0] == 255 {
            break;
        }
        let long = d[0] == 2 && matches!(&d[88..91], b"%/@" | b"%/C" | b"%/E");
        if d[0] == 1 || long {
            root = Some((u32_at(&d, 158), u32_at(&d, 166)));
            joliet = long;
        }
        if long {
            break;
        }
    }
    let Some((block, len)) = root else { return Ok(None) };
    let mut out = Vec::new();
    walk(file, joliet, block, len, &mut Vec::new(), &mut out)?;
    Ok(Some(out))
}

fn walk(file: &File, joliet: bool, block: u32, len: u32, path: &mut Vec<String>, out: &mut Vec<Entry>) -> Result<()> {
    if path.len() > MAX_DEPTH || len > 16 << 20 {
        return Err(damaged("folders"));
    }
    let before = out.len();
    let data = read_at(file, block as u64 * SECTOR, len as usize)?;
    // A record never crosses a sector: the end of each one is filled with zeros.
    for sector in data.chunks(SECTOR as usize) {
        let mut at = 0;
        while at < sector.len() && sector[at] != 0 {
            let d = sector.get(at..at + sector[at] as usize).filter(|d| d.len() >= 34).ok_or_else(|| damaged("folder"))?;
            at += d.len();
            let raw = d.get(33..33 + d[32] as usize).ok_or_else(|| damaged("file name"))?;
            // The folder itself, and the one above.
            if raw.len() <= 1 && raw.iter().all(|&c| c < 2) {
                continue;
            }
            let name = if joliet {
                let units: Vec<u16> = raw.chunks_exact(2).map(|c| u16::from_be_bytes([c[0], c[1]])).collect();
                String::from_utf16_lossy(&units)
            } else {
                raw.iter().map(|&c| c as char).collect()
            };
            // Version number: "NAME.EXT;1"
            let name = name.split(';').next().unwrap_or_default().trim_end_matches('.').to_string();
            if name.is_empty() || name.contains(['/', '\\', '\0']) {
                return Err(damaged("file name"));
            }
            let (block, size) = (u32_at(d, 2), u32_at(d, 10));
            let m = &d[18..24];
            path.push(name);
            if d[25] & 2 != 0 {
                walk(file, joliet, block, size, path, out)?;
            } else if d[25] & 0x80 != 0 || out.len() >= MAX_FILES {
                // A file in several parts is over 4 GB: unknown on these discs.
                return Err(damaged("file"));
            } else {
                out.push(Entry {
                    path: path.clone(),
                    size: size as u64,
                    extents: vec![(block as u64 * SECTOR, size as u64)],
                    modified: [1900 + m[0] as u16, m[1] as u16, m[2] as u16, m[3] as u16, m[4] as u16, m[5] as u16],
                });
            }
            path.pop();
        }
    }
    if out.len() == before {
        let path = path.iter().cloned().chain([String::new()]).collect();
        out.push(Entry { path, size: 0, extents: Vec::new(), modified: [1980, 1, 1, 0, 0, 0] });
    }
    Ok(())
}
