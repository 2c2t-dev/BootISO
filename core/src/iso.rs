//! Tells what a file is before anything is erased.

use crate::error::{source, Error, Result};
use crate::posready;
use crate::udf::{read_at, Entry, Udf};
use serde::Serialize;
use std::fs::File;

#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    /// Windows installer: its files are laid out on a FAT32 key.
    Windows,
    /// Windows Embedded POSReady 2009: older installer, older PCs, nothing to choose beforehand.
    Posready,
    /// Image made to be copied as it is (nearly all Linux ISO files, and `.img` files).
    Raw,
    /// A disc that only starts from a CD or DVD drive.
    DiscOnly,
}

#[derive(Debug, Clone, Serialize)]
pub struct Info {
    pub kind: Kind,
    pub size: u64,
    pub label: String,
}

pub fn inspect(file: &File) -> Result<Info> {
    let size = file.metadata().map_err(source)?.len();
    if size < 1 << 20 {
        return Err(Error::NotAnImage);
    }
    let volume = read_at(file, 0x8000, 2048)?;
    let is_iso = &volume[1..6] == b"CD001";
    let mut label = String::new();
    if is_iso {
        label = String::from_utf8_lossy(&volume[40..72]).trim_matches([' ', '\0']).to_string();
        let blocks = u32::from_le_bytes(volume[80..84].try_into().unwrap()) as u64;
        if blocks * 2048 > size {
            return Err(Error::Truncated);
        }
    }
    let kind = if windows_files(file)?.is_some() {
        Kind::Windows
    } else if posready::files(file)?.is_some() {
        Kind::Posready
    } else {
        let mbr = read_at(file, 0, 512)?;
        let has_partition = (446..510).step_by(16).any(|o| mbr[o + 4] != 0 && mbr[o + 12..o + 16] != [0; 4]);
        match (mbr[510..512] == [0x55, 0xAA] && has_partition, is_iso) {
            (true, _) => Kind::Raw,
            (false, true) => Kind::DiscOnly,
            (false, false) => return Err(Error::NotAnImage),
        }
    };
    Ok(Info { kind, size, label })
}

/// The files of a Windows installer, or `None` if this is something else.
pub(crate) fn windows_files(file: &File) -> Result<Option<Vec<Entry>>> {
    let Some(files) = Udf::files(file)? else { return Ok(None) };
    let has = |p: &str| files.iter().any(|f| f.is(p));
    let installer = ["wim", "esd", "swm"].iter().any(|e| has(&format!("sources/install.{e}")));
    Ok((installer && has("sources/boot.wim")).then_some(files))
}
