//! Describes a whole key: partition table, FAT32 partition and its files. Everything is laid out
//! in one go, each file in one piece, so the key is written from start to end without going back.
//! One FAT32 partition starts on UEFI PCs (Secure Boot included) and on older BIOS ones.

use crate::error::{Error, Result};
use crate::image::{total, Piece};
use std::collections::{BTreeMap, HashSet};

pub const MAX_FILE: u64 = u32::MAX as u64;
const SECTOR: u64 = 512;
const MIB: u64 = 1 << 20;
/// Sectors before the partition: 1 MiB, the usual alignment.
const FIRST: u64 = MIB / SECTOR;
const MAX_SECTORS: u64 = u32::MAX as u64 - FIRST;
const MBR_CODE: &[u8] = include_bytes!("../boot/mbr.bin");
const VBR_CODE: &[u8] = include_bytes!("../boot/fat32.bin");
/// Places inside VBR_CODE filled in here (see boot/fat32.asm).
const LOADER_LBA: usize = 408;
const LOADER_COUNT: usize = 416;

pub struct FileSpec {
    /// From the root. An empty last part only makes the folder.
    pub path: Vec<String>,
    pub pieces: Vec<Piece>,
    pub modified: [u16; 6],
}

struct Child {
    name: String,
    /// Index in `files`, or in the folder list.
    target: Target,
}
#[derive(Clone, Copy, PartialEq)]
enum Target {
    File(usize),
    Dir(usize),
}
#[derive(Default)]
struct Dir {
    parent: usize,
    children: Vec<Child>,
    /// Lower case name of a subfolder, to its index.
    index: BTreeMap<String, usize>,
}

/// `key_size` in bytes; `label` at most 11 capital letters; `id` any number, the volume serial.
pub fn layout(files: Vec<FileSpec>, key_size: u64, label: &str, id: u32) -> Result<Vec<Piece>> {
    let mut dirs = vec![Dir::default()];
    let mut seen = HashSet::new();
    for (i, f) in files.iter().enumerate() {
        let Some((name, parents)) = f.path.split_last() else { continue };
        if !seen.insert(f.path.join("/").to_lowercase()) {
            return Err(Error::Damaged(format!("{name} appears twice")));
        }
        if total(&f.pieces) > MAX_FILE {
            return Err(Error::CannotSplit(name.clone()));
        }
        let mut at = 0;
        for p in parents {
            let key = p.to_lowercase();
            at = match dirs[at].index.get(&key) {
                Some(&d) => d,
                None => {
                    let d = dirs.len();
                    dirs.push(Dir { parent: at, ..Dir::default() });
                    dirs[at].index.insert(key, d);
                    dirs[at].children.push(Child { name: p.clone(), target: Target::Dir(d) });
                    d
                }
            };
        }
        if !name.is_empty() {
            dirs[at].children.push(Child { name: name.clone(), target: Target::File(i) });
        }
    }

    // Partition: the whole key, minus the last MiB where a GPT backup may live.
    let sectors = (key_size / SECTOR).saturating_sub(FIRST * 2).min(MAX_SECTORS) / FIRST * FIRST;
    let cluster = match sectors * SECTOR {
        0..=8_589_934_592 => 4096,
        0..=17_179_869_184 => 8192,
        0..=34_359_738_368 => 16384,
        _ => 32768u64,
    };
    let per_cluster = cluster / SECTOR;
    let fat_sectors = ((sectors / per_cluster + 2) * 4).div_ceil(SECTOR);
    // Reserved area widened so that the files start on a MiB.
    let data = (32 + 2 * fat_sectors).next_multiple_of(FIRST);
    let reserved = data - 2 * fat_sectors;
    let clusters = sectors.saturating_sub(data) / per_cluster;

    // Clusters are handed out in order: folders, then files.
    let mut next = 2u64;
    let mut take = |bytes: u64| -> (u32, u64) {
        let n = bytes.div_ceil(cluster);
        let first = if n == 0 { 0 } else { next as u32 };
        next += n;
        (first, n)
    };
    let mut dir_at = Vec::new();
    for (i, d) in dirs.iter().enumerate() {
        let extra = if i == 0 { 1 } else { 2 };
        let entries: u64 = d.children.iter().map(|c| 1 + long_entries(&c.name) as u64).sum::<u64>() + extra;
        if entries > 65_536 {
            return Err(Error::Damaged("a folder has too many files".into()));
        }
        dir_at.push(take(entries * 32));
    }
    let file_at: Vec<(u32, u64)> = files.iter().map(|f| take(total(&f.pieces))).collect();
    let used = next - 2;
    if used > clusters || clusters < 65_525 {
        let needed = (used.max(65_525) * cluster + (data + 2 * FIRST) * SECTOR).next_multiple_of(MIB);
        return Err(Error::TooSmall { needed, available: key_size });
    }

    // Allocation table
    let mut fat = Vec::with_capacity(next as usize * 4);
    for v in [0x0FFF_FFF8u32, 0x0FFF_FFFF] {
        fat.extend(v.to_le_bytes());
    }
    for &(first, n) in dir_at.iter().chain(&file_at) {
        for i in 0..n as u32 {
            let v = if i as u64 + 1 == n { 0x0FFF_FFFF } else { first + i + 1 };
            fat.extend(v.to_le_bytes());
        }
    }
    let fat_rest = fat_sectors * SECTOR - fat.len() as u64;

    let loader = files.iter().position(|f| f.path.len() == 1 && ["bootmgr", "ntldr"].iter().any(|n| f.path[0].eq_ignore_ascii_case(n)));
    let loader = loader.map_or((0, 0), |i| {
        let lba = FIRST + data + (file_at[i].0 as u64 - 2) * per_cluster;
        (lba as u32, total(&files[i].pieces).div_ceil(SECTOR) as u16)
    });
    let vbr = boot_sector(sectors as u32, per_cluster as u8, reserved as u16, fat_sectors as u32, label, id, loader);
    let mut info = vec![0u8; 512];
    info[0..4].copy_from_slice(b"RRaA");
    info[484..488].copy_from_slice(b"rrAa");
    info[488..492].copy_from_slice(&((clusters - used) as u32).to_le_bytes());
    info[492..496].copy_from_slice(&(next as u32).to_le_bytes());
    info[510..512].copy_from_slice(&[0x55, 0xAA]);

    let mut out = vec![Piece::Bytes(mbr(sectors as u32, id)), Piece::Zeros((FIRST - 1) * SECTOR)];
    let head = [vbr, info].concat();
    out.push(Piece::Bytes(head.clone()));
    out.push(Piece::Zeros(4 * SECTOR));
    out.push(Piece::Bytes(head));
    out.push(Piece::Zeros((reserved - 8) * SECTOR));
    for _ in 0..2 {
        out.push(Piece::Bytes(fat.clone()));
        out.push(Piece::Zeros(fat_rest));
    }
    let dates: Vec<[u16; 6]> = files.iter().map(|f| f.modified).collect();
    let sizes: Vec<u32> = files.iter().map(|f| total(&f.pieces) as u32).collect();
    let newest = dates.iter().max().copied().unwrap_or([1980, 1, 1, 0, 0, 0]);
    for (i, d) in dirs.iter().enumerate() {
        let mut b = Vec::new();
        if i == 0 {
            b.extend(entry(&padded(label), 0x08, 0, newest, 0, 0));
        } else {
            let parent = if d.parent == 0 { 0 } else { dir_at[d.parent].0 };
            b.extend(entry(b".          ", 0x10, 0, newest, dir_at[i].0, 0));
            b.extend(entry(b"..         ", 0x10, 0, newest, parent, 0));
        }
        let mut short = HashSet::new();
        for c in &d.children {
            let (name, case, long) = short_name(&c.name, &mut short);
            if long {
                b.extend(long_name(&c.name, &name));
            }
            b.extend(match c.target {
                Target::File(f) => entry(&name, 0x20, case, dates[f], file_at[f].0, sizes[f]),
                Target::Dir(d) => entry(&name, 0x10, case, newest, dir_at[d].0, 0),
            });
        }
        let len = b.len() as u64;
        out.push(Piece::Bytes(b));
        out.push(Piece::Zeros(len.next_multiple_of(cluster) - len));
    }
    for f in files {
        let len = total(&f.pieces);
        out.extend(f.pieces);
        out.push(Piece::Zeros(len.next_multiple_of(cluster) - len));
    }
    Ok(out)
}

fn mbr(sectors: u32, id: u32) -> Vec<u8> {
    let mut b = vec![0u8; 512];
    b[..MBR_CODE.len()].copy_from_slice(MBR_CODE);
    b[440..444].copy_from_slice(&id.to_le_bytes());
    // Active, FAT32 with LBA addresses. The old cylinder fields are set to "too far to say".
    b[446..454].copy_from_slice(&[0x80, 0xFE, 0xFF, 0xFF, 0x0C, 0xFE, 0xFF, 0xFF]);
    b[454..458].copy_from_slice(&(FIRST as u32).to_le_bytes());
    b[458..462].copy_from_slice(&sectors.to_le_bytes());
    b[510..512].copy_from_slice(&[0x55, 0xAA]);
    b
}

fn boot_sector(sectors: u32, per_cluster: u8, reserved: u16, fat_sectors: u32, label: &str, id: u32, loader: (u32, u16)) -> Vec<u8> {
    let mut b = vec![0u8; 512];
    b[0..3].copy_from_slice(&[0xEB, 0x58, 0x90]);
    b[3..11].copy_from_slice(b"MSDOS5.0");
    b[11..13].copy_from_slice(&512u16.to_le_bytes());
    b[13] = per_cluster;
    b[14..16].copy_from_slice(&reserved.to_le_bytes());
    b[16] = 2;
    b[21] = 0xF8;
    b[24..26].copy_from_slice(&63u16.to_le_bytes());
    b[26..28].copy_from_slice(&255u16.to_le_bytes());
    b[28..32].copy_from_slice(&(FIRST as u32).to_le_bytes());
    b[32..36].copy_from_slice(&sectors.to_le_bytes());
    b[36..40].copy_from_slice(&fat_sectors.to_le_bytes());
    b[44..48].copy_from_slice(&2u32.to_le_bytes());
    b[48..50].copy_from_slice(&1u16.to_le_bytes());
    b[50..52].copy_from_slice(&6u16.to_le_bytes());
    b[64] = 0x80;
    b[66] = 0x29;
    b[67..71].copy_from_slice(&id.to_le_bytes());
    b[71..82].copy_from_slice(&padded(label));
    b[82..90].copy_from_slice(b"FAT32   ");
    let code = &mut b[90..90 + VBR_CODE.len()];
    code.copy_from_slice(VBR_CODE);
    code[LOADER_LBA..LOADER_LBA + 4].copy_from_slice(&loader.0.to_le_bytes());
    code[LOADER_COUNT..LOADER_COUNT + 2].copy_from_slice(&loader.1.to_le_bytes());
    b[510..512].copy_from_slice(&[0x55, 0xAA]);
    b
}

fn padded(label: &str) -> [u8; 11] {
    let mut out = *b"           ";
    for (o, c) in out.iter_mut().zip(label.bytes()) {
        *o = if c.is_ascii_alphanumeric() || c == b' ' || c == b'_' || c == b'-' { c.to_ascii_uppercase() } else { b'_' };
    }
    out
}

fn entry(name: &[u8; 11], attributes: u8, case: u8, at: [u16; 6], cluster: u32, size: u32) -> [u8; 32] {
    let [y, mo, d, h, mi, s] = at;
    let date = (y.clamp(1980, 2107) - 1980) << 9 | mo.clamp(1, 12) << 5 | d.clamp(1, 31);
    let time = (h.min(23) << 11) | (mi.min(59) << 5) | (s.min(59) / 2);
    let mut e = [0u8; 32];
    e[0..11].copy_from_slice(name);
    e[11] = attributes;
    e[12] = case;
    e[14..16].copy_from_slice(&time.to_le_bytes());
    e[16..18].copy_from_slice(&date.to_le_bytes());
    e[18..20].copy_from_slice(&date.to_le_bytes());
    e[20..22].copy_from_slice(&((cluster >> 16) as u16).to_le_bytes());
    e[22..24].copy_from_slice(&time.to_le_bytes());
    e[24..26].copy_from_slice(&date.to_le_bytes());
    e[26..28].copy_from_slice(&(cluster as u16).to_le_bytes());
    e[28..32].copy_from_slice(&size.to_le_bytes());
    e
}

fn plain(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b"!#$%&'()-@^_`{}~".contains(&b)
}

/// The name as an 8.3 one, with the "lower case" bits, when it says everything.
fn as_short(name: &str) -> Option<([u8; 11], u8)> {
    let (base, ext) = name.rsplit_once('.').unwrap_or((name, ""));
    if base.is_empty() || base.len() > 8 || ext.len() > 3 || (ext.is_empty() && name.contains('.')) {
        return None;
    }
    let mut out = *b"           ";
    let mut case = 0;
    for (part, at, bit) in [(base, 0, 0x08), (ext, 8, 0x10)] {
        if !part.bytes().all(plain) {
            return None;
        }
        let (lower, upper) = (part.bytes().any(|c| c.is_ascii_lowercase()), part.bytes().any(|c| c.is_ascii_uppercase()));
        if lower && upper {
            return None;
        }
        if lower {
            case |= bit;
        }
        for (i, c) in part.bytes().enumerate() {
            out[at + i] = c.to_ascii_uppercase();
        }
    }
    Some((out, case))
}

/// Number of extra entries that hold the long name.
fn long_entries(name: &str) -> usize {
    if as_short(name).is_some() {
        0
    } else {
        name.encode_utf16().count().div_ceil(13)
    }
}

fn short_name(name: &str, taken: &mut HashSet<[u8; 11]>) -> ([u8; 11], u8, bool) {
    if let Some((n, case)) = as_short(name) {
        // Names made up below always hold a "~": a clash would need the ISO to hold one too.
        taken.insert(n);
        return (n, case, false);
    }
    // "Setup": only the case needs the long name, old loaders look for SETUP.
    if let Some((n, _)) = as_short(&name.to_ascii_uppercase()) {
        taken.insert(n);
        return (n, 0, true);
    }
    let clean = |s: &str, max: usize| -> Vec<u8> {
        s.bytes().filter(|&c| plain(c) && c != b'~').map(|c| c.to_ascii_uppercase()).take(max).collect()
    };
    let (base, ext) = name.rsplit_once('.').unwrap_or((name, ""));
    let (base, ext) = (clean(base, 8), clean(ext, 3));
    for i in 1u32.. {
        let tail = format!("~{i}");
        let mut n = *b"           ";
        let keep = base.len().min(8 - tail.len());
        n[..keep].copy_from_slice(&base[..keep]);
        n[keep..keep + tail.len()].copy_from_slice(tail.as_bytes());
        n[8..8 + ext.len()].copy_from_slice(&ext);
        if taken.insert(n) {
            return (n, 0, true);
        }
    }
    unreachable!()
}

fn long_name(name: &str, short: &[u8; 11]) -> Vec<u8> {
    let sum = short.iter().fold(0u8, |s, &c| s.rotate_right(1).wrapping_add(c));
    let mut units: Vec<u16> = name.encode_utf16().collect();
    let count = units.len().div_ceil(13);
    if units.len() % 13 != 0 {
        units.push(0);
    }
    units.resize(count * 13, 0xFFFF);
    let mut out = Vec::new();
    for i in (0..count).rev() {
        let mut e = [0u8; 32];
        e[0] = (i as u8 + 1) | if i + 1 == count { 0x40 } else { 0 };
        e[11] = 0x0F;
        e[13] = sum;
        let places = (1..11).step_by(2).chain((14..26).step_by(2)).chain((28..32).step_by(2));
        for (at, u) in places.zip(&units[i * 13..]) {
            e[at..at + 2].copy_from_slice(&u.to_le_bytes());
        }
        out.extend(e);
    }
    out
}
