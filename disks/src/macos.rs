//! `diskutil` lists and closes, `authopen` opens: it asks for the password or the fingerprint,
//! then sends the opened disk through a socket.

use crate::{Device, Disk};
use plist::{Dictionary, Value};
use std::fs::File;
use std::io;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::net::UnixStream;
use std::process::{Command, Stdio};

pub struct Guard;

fn diskutil(args: &[&str]) -> io::Result<Vec<u8>> {
    let out = Command::new("/usr/sbin/diskutil").args(args).output()?;
    if !out.status.success() {
        let text = String::from_utf8_lossy(&out.stderr).trim().to_string();
        return Err(io::Error::new(io::ErrorKind::ResourceBusy, text));
    }
    Ok(out.stdout)
}

fn info(name: &str) -> io::Result<Dictionary> {
    plist::from_bytes(&diskutil(&["info", "-plist", name])?).map_err(io::Error::other)
}

fn text<'a>(d: &'a Dictionary, key: &str) -> &'a str {
    d.get(key).and_then(Value::as_string).unwrap_or("").trim()
}
fn yes(d: &Dictionary, key: &str) -> bool {
    d.get(key).and_then(Value::as_boolean).unwrap_or(false)
}
fn number(d: &Dictionary, key: &str) -> u64 {
    d.get(key).and_then(Value::as_unsigned_integer).unwrap_or(0)
}

pub fn list() -> io::Result<Vec<Disk>> {
    let all: Dictionary = plist::from_bytes(&diskutil(&["list", "-plist", "physical"])?).map_err(io::Error::other)?;
    let mut found = Vec::new();
    for disk in all.get("AllDisksAndPartitions").and_then(Value::as_array).into_iter().flatten() {
        let Some(disk) = disk.as_dictionary() else { continue };
        let id = text(disk, "DeviceIdentifier");
        // Unplugged in the meantime: not an error.
        let Ok(d) = info(id) else { continue };
        if !yes(&d, "RemovableMediaOrExternalDevice")
            || !yes(&d, "WritableMedia")
            || !matches!(text(&d, "BusProtocol"), "USB" | "Secure Digital")
        {
            continue;
        }
        let (mut volumes, mut used, mut system) = (Vec::new(), None, false);
        let parts = disk.get("Partitions").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_dictionary);
        for part in parts.chain([disk]) {
            let name = text(part, "VolumeName");
            // Every GPT disk made by a Mac has a hidden partition of this name.
            if !name.is_empty() && name != "EFI" {
                volumes.push(name.to_string());
            }
            let mount = text(part, "MountPoint");
            system |= !mount.is_empty() && !mount.starts_with("/Volumes/");
            if mount.starts_with("/Volumes/") {
                if let Ok(v) = info(text(part, "DeviceIdentifier")) {
                    used = Some(used.unwrap_or(0) + number(&v, "TotalSize").saturating_sub(number(&v, "FreeSpace")));
                }
            }
        }
        if system {
            continue;
        }
        found.push(Disk {
            id: id.to_string(),
            name: text(&d, "MediaName").to_string(),
            size: number(&d, "TotalSize"),
            key: yes(&d, "RemovableMedia"),
            volumes,
            used,
        });
    }
    Ok(found)
}

pub fn open(disk: &Disk) -> io::Result<Device> {
    diskutil(&["unmountDisk", &disk.id])?;
    // The "r" device goes straight to the key, without the system's cache.
    let path = format!("/dev/r{}", disk.id);
    let (ours, theirs) = UnixStream::pair()?;
    let mut child = Command::new("/usr/libexec/authopen")
        .args(["-stdoutpipe", "-o", &libc::O_RDWR.to_string(), &path])
        .stdin(Stdio::null())
        .stdout(Stdio::from(OwnedFd::from(theirs)))
        .stderr(Stdio::null())
        .spawn()?;
    let received = receive(&ours);
    child.wait()?;
    let file = received?.ok_or_else(|| io::Error::from(io::ErrorKind::PermissionDenied))?;
    Ok(Device { file, size: disk.size, guard: Guard })
}

/// The file sent over the socket, or `None` if the other side closed it without sending any.
fn receive(socket: &UnixStream) -> io::Result<Option<File>> {
    let mut byte = [0u8; 64];
    let mut control = [0u64; 8];
    // SAFETY: the buffers outlive the call, and their sizes are the real ones. The descriptor
    // read back is ours alone.
    unsafe {
        let mut part = libc::iovec { iov_base: byte.as_mut_ptr().cast(), iov_len: byte.len() };
        let mut message: libc::msghdr = std::mem::zeroed();
        message.msg_iov = &mut part;
        message.msg_iovlen = 1;
        message.msg_control = control.as_mut_ptr().cast();
        message.msg_controllen = std::mem::size_of_val(&control) as _;
        loop {
            let n = libc::recvmsg(socket.as_raw_fd(), &mut message, 0);
            if n >= 0 {
                break;
            }
            let e = io::Error::last_os_error();
            if e.kind() != io::ErrorKind::Interrupted {
                return Err(e);
            }
        }
        let header = libc::CMSG_FIRSTHDR(&message);
        if header.is_null() || (*header).cmsg_level != libc::SOL_SOCKET || (*header).cmsg_type != libc::SCM_RIGHTS {
            return Ok(None);
        }
        let fd = std::ptr::read_unaligned(libc::CMSG_DATA(header).cast::<libc::c_int>());
        Ok(Some(File::from(OwnedFd::from_raw_fd(fd))))
    }
}

pub fn sync(file: &File) -> io::Result<()> {
    // DKIOCSYNCHRONIZECACHE: empties the memory of the key itself. Not every key has one.
    const SYNC: libc::c_ulong = 0x2000_6416;
    // SAFETY: this call takes no argument.
    unsafe { libc::ioctl(file.as_raw_fd(), SYNC) };
    Ok(())
}

pub fn eject(disk: &Disk) -> io::Result<()> {
    diskutil(&["eject", &disk.id]).map(drop)
}
