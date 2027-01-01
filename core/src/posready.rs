//! Turns the disc of Windows Embedded POSReady 2009 into a key. Its installer runs in Windows PE
//! 2005, which starts from a key as well as from a disc: the loader only looks for the system in
//! another folder, `MININT` instead of `I386`, and must be called `NTLDR`. The installer itself
//! still reads `I386`, so the key holds both.

use crate::error::{Error, Result};
use crate::fat32::{layout, FileSpec};
use crate::image::Image;
use crate::udf::Entry;
use crate::wim::Extents;
use crate::{iso9660, windows::Options};
use std::fs::File;

pub(crate) fn files(iso: &File) -> Result<Option<Vec<Entry>>> {
    let Some(files) = iso9660::files(iso)? else { return Ok(None) };
    let has = |p: &str| files.iter().any(|f| f.is(p));
    let wanted = ["i386/setupldr.bin", "i386/ntdetect.com", "i386/system32/winpeshl.ini", "setup/setuplauncher.exe"];
    Ok(wanted.iter().all(|p| has(p)).then_some(files))
}

pub fn image(iso: File, options: Options) -> Result<Image> {
    let entries = files(&iso)?.ok_or(Error::NotAnImage)?;
    let mut files = Vec::new();
    for e in entries {
        let extents = Extents(&e.extents);
        let mut add = |path: Vec<String>| -> Result<()> {
            files.push(FileSpec { path, pieces: extents.slice(0, e.size)?, modified: e.modified });
            Ok(())
        };
        if e.is("i386/setupldr.bin") {
            add(vec!["NTLDR".into()])?;
        }
        if e.is("i386/ntdetect.com") {
            add(vec!["NTDETECT.COM".into()])?;
        }
        if e.path.len() > 1 && e.path[0].eq_ignore_ascii_case("i386") {
            let mut path = e.path.clone();
            path[0] = "MININT".into();
            add(path)?;
        }
        add(e.path.clone())?;
    }
    let pieces = layout(files, options.key_size, options.label, options.id)?;
    Ok(Image::new(iso, pieces))
}
