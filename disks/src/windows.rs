//! Physical drives, as Windows numbers them. Listing needs no privilege, opening does.

use crate::{Device, Disk};
use std::fs::{File, OpenOptions};
use std::io;
use std::mem::size_of;
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::AsRawHandle;
use std::time::Duration;
use windows::core::PCWSTR;
use windows::Win32::Foundation::HANDLE;
use windows::Win32::Storage::FileSystem::*;
use windows::Win32::System::Ioctl::*;
use windows::Win32::System::IO::DeviceIoControl;

/// The locked volumes: Windows opens them again as soon as these are closed.
pub struct Guard(#[allow(dead_code)] Vec<File>);

/// `None` if the device does not answer. `answer` is large enough for the longest names.
fn ask(file: &File, code: u32, question: &[u8]) -> Option<Vec<u8>> {
    let mut answer = vec![0u8; 4096];
    let mut len = 0u32;
    // SAFETY: both buffers are alive for the whole call, with their real sizes.
    unsafe {
        DeviceIoControl(
            HANDLE(file.as_raw_handle()),
            code,
            (!question.is_empty()).then_some(question.as_ptr().cast()),
            question.len() as u32,
            Some(answer.as_mut_ptr().cast()),
            answer.len() as u32,
            Some(&mut len),
            None,
        )
        .ok()?;
    }
    answer.truncate(len as usize);
    Some(answer)
}

/// Without any right to the content: enough to ask questions, and allowed to everyone.
fn look(path: &str) -> io::Result<File> {
    OpenOptions::new().access_mode(0).share_mode(FILE_SHARE_READ.0 | FILE_SHARE_WRITE.0).open(path)
}

fn u32_at(b: &[u8], o: usize) -> u32 {
    b.get(o..o + 4).map_or(0, |b| u32::from_le_bytes(b.try_into().unwrap()))
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

/// Letters of the volumes that are, even in part, on this drive.
fn letters(drive: u32) -> Vec<char> {
    // SAFETY: takes nothing, returns bits.
    let present = unsafe { GetLogicalDrives() };
    ('A'..='Z')
        .enumerate()
        .filter(|(i, _)| present & (1 << i) != 0)
        .map(|(_, c)| c)
        .filter(|c| {
            let Ok(volume) = look(&format!(r"\\.\{c}:")) else { return false };
            let Some(b) = ask(&volume, IOCTL_VOLUME_GET_VOLUME_DISK_EXTENTS, &[]) else { return false };
            (0..u32_at(&b, 0) as usize).any(|i| u32_at(&b, 8 + i * size_of::<DISK_EXTENT>()) == drive)
        })
        .collect()
}

fn label(letter: char) -> Option<String> {
    let root = wide(&format!(r"{letter}:\"));
    let mut name = [0u16; 64];
    // SAFETY: `root` ends with a zero, `name` is given with its size.
    unsafe { GetVolumeInformationW(PCWSTR(root.as_ptr()), Some(&mut name), None, None, None, None).ok()? };
    let end = name.iter().position(|&c| c == 0).unwrap_or(name.len());
    Some(String::from_utf16_lossy(&name[..end]))
}

fn used(letter: char) -> Option<u64> {
    let root = wide(&format!(r"{letter}:\"));
    let (mut total, mut free) = (0u64, 0u64);
    // SAFETY: `root` ends with a zero, the numbers outlive the call.
    unsafe { GetDiskFreeSpaceExW(PCWSTR(root.as_ptr()), None, Some(&mut total), Some(&mut free)).ok()? };
    Some(total.saturating_sub(free))
}

fn size(drive: &File) -> u64 {
    // DISK_GEOMETRY_EX: the size follows the 24 bytes of the geometry.
    ask(drive, IOCTL_DISK_GET_DRIVE_GEOMETRY_EX, &[])
        .and_then(|b| b.get(24..32).map(|b| u64::from_le_bytes(b.try_into().unwrap())))
        .unwrap_or(0)
}

pub fn list() -> io::Result<Vec<Disk>> {
    let system = std::env::var("SystemDrive").ok().and_then(|s| s.chars().next()).unwrap_or('C');
    let mut found = Vec::new();
    for n in 0..64 {
        let id = format!(r"\\.\PhysicalDrive{n}");
        let Ok(drive) = look(&id) else { continue };
        // STORAGE_PROPERTY_QUERY for the description of the device: all zeros.
        let Some(b) = ask(&drive, IOCTL_STORAGE_QUERY_PROPERTY, &[0; 12]) else { continue };
        let bus = STORAGE_BUS_TYPE(u32_at(&b, 28) as i32);
        if ![BusTypeUsb, BusTypeSd, BusTypeMmc].contains(&bus) {
            continue;
        }
        let letters = letters(n);
        if letters.contains(&system.to_ascii_uppercase()) {
            continue;
        }
        let text = |at: usize| -> String {
            let at = u32_at(&b, at) as usize;
            let bytes: Vec<u8> = b.get(at..).unwrap_or(&[]).iter().copied().take_while(|&c| c != 0).collect();
            if at == 0 {
                String::new()
            } else {
                String::from_utf8_lossy(&bytes).trim().to_string()
            }
        };
        let sizes: Vec<u64> = letters.iter().filter_map(|&l| used(l)).collect();
        found.push(Disk {
            id,
            name: format!("{} {}", text(12), text(16)).trim().to_string(),
            size: size(&drive),
            key: b.get(10) == Some(&1) || bus != BusTypeUsb,
            volumes: letters.iter().filter_map(|&l| label(l)).filter(|l| !l.is_empty()).collect(),
            used: (!sizes.is_empty()).then(|| sizes.iter().sum()),
        });
    }
    Ok(found)
}

pub fn open(disk: &Disk) -> io::Result<Device> {
    let number: u32 = disk
        .id
        .strip_prefix(r"\\.\PhysicalDrive")
        .and_then(|n| n.parse().ok())
        .ok_or_else(|| io::Error::from(io::ErrorKind::InvalidInput))?;
    let share = FILE_SHARE_READ.0 | FILE_SHARE_WRITE.0;
    // Windows refuses writes over an open volume: each one is locked, then closed.
    let mut volumes = Vec::new();
    for letter in letters(number) {
        let volume = OpenOptions::new().read(true).write(true).share_mode(share).open(format!(r"\\.\{letter}:"))?;
        // An antivirus often looks at a key for a moment.
        let locked = (0..20).any(|i| {
            if i > 0 {
                std::thread::sleep(Duration::from_millis(250));
            }
            ask(&volume, FSCTL_LOCK_VOLUME, &[]).is_some()
        });
        if !locked {
            return Err(io::Error::from(io::ErrorKind::ResourceBusy));
        }
        ask(&volume, FSCTL_DISMOUNT_VOLUME, &[]);
        volumes.push(volume);
    }
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .share_mode(share)
        .custom_flags(FILE_FLAG_NO_BUFFERING.0 | FILE_FLAG_WRITE_THROUGH.0)
        .open(&disk.id)?;
    Ok(Device { file, size: disk.size, guard: Guard(volumes) })
}

pub fn sync(file: &File) -> io::Result<()> {
    file.sync_all()
}

pub fn eject(disk: &Disk) -> io::Result<()> {
    let drive = OpenOptions::new().read(true).share_mode(FILE_SHARE_READ.0 | FILE_SHARE_WRITE.0).open(&disk.id)?;
    ask(&drive, IOCTL_DISK_UPDATE_PROPERTIES, &[]);
    ask(&drive, IOCTL_STORAGE_EJECT_MEDIA, &[]);
    Ok(())
}
