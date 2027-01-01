//! USB keys, on the three systems. Only what the user plugged in is ever listed: never the disk
//! the system runs from, never an internal one.
//!
//! The application itself runs without any privilege. Linux (UDisks) and macOS (authopen) hand
//! over the opened key after asking for the password themselves. Windows has nothing of the kind:
//! there, [`open`] only works in the elevated copy of the application.

use serde::{Deserialize, Serialize};
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom, Write};

#[cfg_attr(target_os = "linux", path = "linux.rs")]
#[cfg_attr(target_os = "macos", path = "macos.rs")]
#[cfg_attr(windows, path = "windows.rs")]
mod system;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Disk {
    /// How the system calls it. Another key can get the same one later: see [`Disk::same_as`].
    pub id: String,
    /// Maker and model, as told by the key. May be empty.
    pub name: String,
    pub size: u64,
    /// A key or a memory card. `false`: an external hard disk or SSD, likely to hold a lot.
    pub key: bool,
    /// Names of the volumes it holds.
    pub volumes: Vec<String>,
    /// Bytes in use, when a volume is open.
    pub used: Option<u64>,
}

impl Disk {
    /// Still the key the user chose, and not another one plugged in its place.
    pub fn same_as(&self, other: &Disk) -> bool {
        self.id == other.id && self.name == other.name && self.size == other.size
    }
}

pub fn list() -> io::Result<Vec<Disk>> {
    let mut disks = system::list()?;
    disks.retain(|d| d.size > 0);
    disks.sort_by(|a, b| (!a.key, &a.id).cmp(&(!b.key, &b.id)));
    Ok(disks)
}

/// A key opened for writing. Its volumes are closed, and stay so until it is dropped.
pub struct Device {
    file: File,
    pub size: u64,
    #[allow(dead_code)]
    guard: system::Guard,
}

impl Device {
    /// Sends everything to the key, and makes the next reads come from it.
    pub fn sync(&mut self) -> io::Result<()> {
        system::sync(&self.file)
    }
}

impl Read for Device {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.file.read(buf)
    }
}
impl Write for Device {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.file.write(buf)
    }
    fn flush(&mut self) -> io::Result<()> {
        self.file.flush()
    }
}
impl Seek for Device {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        self.file.seek(to)
    }
}

/// Opens a key returned by [`list`], after checking that it is still the same one.
/// `PermissionDenied` means that the user said no, or that the system did.
pub fn open(disk: &Disk) -> io::Result<Device> {
    if !list()?.iter().any(|d| d.same_as(disk)) {
        return Err(io::Error::new(io::ErrorKind::NotFound, "the key is no longer there"));
    }
    system::open(disk)
}

/// Lets the user unplug the key. Not being able to is no failure: everything is already written.
pub fn eject(disk: &Disk) {
    let _ = system::eject(disk);
}
