//! Turns a Windows ISO into a key: one FAT32 partition, and `install.wim` cut in parts under 4 GB.

use crate::error::{Error, Result};
use crate::fat32::{layout, FileSpec, MAX_FILE};
use crate::image::{Image, Piece};
use crate::iso::windows_files;
use crate::udf::read_at;
use crate::wim::{split, Extents};
use std::fs::File;

/// Largest part of a cut archive, the value Microsoft advises.
const PART: u64 = 3800 << 20;

pub struct Options<'a> {
    pub key_size: u64,
    pub label: &'a str,
    pub id: u32,
    /// Content of `autounattend.xml`, when the installation is to be prepared.
    pub answers: Option<Vec<u8>>,
}

pub fn image(iso: File, options: Options) -> Result<Image> {
    let entries = windows_files(&iso)?.ok_or(Error::NotAnImage)?;
    let mut files = Vec::new();
    for e in entries {
        let extents = Extents(&e.extents);
        if e.size <= MAX_FILE {
            files.push(FileSpec { pieces: extents.slice(0, e.size)?, path: e.path, modified: e.modified });
            continue;
        }
        let (name, folder) = e.path.split_last().expect("a file has a name");
        let Some(stem) = name.to_lowercase().strip_suffix(".wim").map(str::to_string) else {
            return Err(Error::CannotSplit(name.clone()));
        };
        let read = |offset: u64, len: usize| -> Result<Vec<u8>> {
            let mut out = Vec::with_capacity(len);
            for p in extents.slice(offset, len as u64)? {
                if let Piece::Source { offset, len } = p {
                    out.extend(read_at(&iso, offset, len as usize)?);
                }
            }
            Ok(out)
        };
        for (i, pieces) in split(read, &extents, PART)?.into_iter().enumerate() {
            let number = if i == 0 { String::new() } else { (i + 1).to_string() };
            let mut path = folder.to_vec();
            path.push(format!("{stem}{number}.swm"));
            files.push(FileSpec { path, pieces, modified: e.modified });
        }
    }
    if let Some(xml) = options.answers {
        files.retain(|f| f.path.len() != 1 || !f.path[0].eq_ignore_ascii_case("autounattend.xml"));
        let modified = files.iter().map(|f| f.modified).max().unwrap_or_default();
        files.push(FileSpec { path: vec!["autounattend.xml".into()], pieces: vec![Piece::Bytes(xml)], modified });
    }
    let pieces = layout(files, options.key_size, options.label, options.id)?;
    Ok(Image::new(iso, pieces))
}
