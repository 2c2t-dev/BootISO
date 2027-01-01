//! UDisks does everything here: it is on every desktop, asks for the password itself, and also
//! answers from inside a Flatpak.

use crate::{Device, Disk};
use std::collections::HashMap;
use std::ffi::CString;
use std::fs::File;
use std::io;
use std::os::fd::{AsRawFd, OwnedFd};
use std::os::unix::ffi::OsStringExt;
use zbus::blocking::{fdo::ObjectManagerProxy, Connection, Proxy};
use zbus::zvariant::{OwnedObjectPath, OwnedValue, Value};

const NAME: &str = "org.freedesktop.UDisks2";
const BLOCK: &str = "org.freedesktop.UDisks2.Block";
const DRIVE: &str = "org.freedesktop.UDisks2.Drive";
const PARTITION: &str = "org.freedesktop.UDisks2.Partition";
const FILES: &str = "org.freedesktop.UDisks2.Filesystem";
const LOCKED: &str = "org.freedesktop.UDisks2.Encrypted";

type Properties = HashMap<String, OwnedValue>;
type Object = HashMap<String, Properties>;
type Objects = HashMap<OwnedObjectPath, Object>;
type NoOptions = HashMap<&'static str, Value<'static>>;

pub struct Guard;

fn failed(e: zbus::Error) -> io::Error {
    let kind = match &e {
        zbus::Error::MethodError(name, ..) if name.contains("NotAuthorized") => io::ErrorKind::PermissionDenied,
        zbus::Error::MethodError(name, ..) if name.contains("DeviceBusy") => io::ErrorKind::ResourceBusy,
        _ => io::ErrorKind::Other,
    };
    io::Error::new(kind, e.to_string())
}

fn objects(bus: &Connection) -> io::Result<Objects> {
    let manager = ObjectManagerProxy::builder(bus)
        .destination(NAME)
        .and_then(|b| b.path("/org/freedesktop/UDisks2"))
        .and_then(|b| b.build())
        .map_err(failed)?;
    let all = manager.get_managed_objects().map_err(|e| failed(e.into()))?;
    Ok(all.into_iter().map(|(p, o)| (p, o.into_iter().map(|(n, v)| (n.to_string(), v)).collect())).collect())
}

fn get<T: TryFrom<OwnedValue>>(object: &Object, interface: &str, name: &str) -> Option<T> {
    object.get(interface)?.get(name)?.try_clone().ok()?.try_into().ok()
}

fn mounts(object: &Object) -> Vec<Vec<u8>> {
    let mut all: Vec<Vec<u8>> = get(object, FILES, "MountPoints").unwrap_or_default();
    all.iter_mut().for_each(|m| m.retain(|&c| c != 0));
    all
}

/// The disk itself and its partitions.
fn volumes<'a>(objects: &'a Objects, disk: &'a OwnedObjectPath) -> impl Iterator<Item = (&'a OwnedObjectPath, &'a Object)> {
    objects.iter().filter(move |(path, object)| *path == disk || get::<OwnedObjectPath>(object, PARTITION, "Table").as_ref() == Some(disk))
}

/// The disks that may be offered, with their UDisks path.
fn candidates(objects: &Objects) -> Vec<(OwnedObjectPath, Disk)> {
    let mut found = Vec::new();
    for (path, object) in objects {
        if object.contains_key(PARTITION) || get(object, BLOCK, "ReadOnly").unwrap_or(true) {
            continue;
        }
        let Some(drive) = get::<OwnedObjectPath>(object, BLOCK, "Drive").and_then(|d| objects.get(&d)) else { continue };
        let bus: String = get(drive, DRIVE, "ConnectionBus").unwrap_or_default();
        let removable = get(drive, DRIVE, "MediaRemovable").unwrap_or(false);
        if !matches!(bus.as_str(), "usb" | "sdio") || get(drive, DRIVE, "Optical").unwrap_or(false) {
            continue;
        }
        let (mut names, mut used, mut system) = (Vec::new(), None, false);
        let parts = volumes(objects, path).count();
        for (volume_path, volume) in volumes(objects, path) {
            // The disk itself may still carry the name of an image it once held.
            let label: String = get(volume, BLOCK, "IdLabel").unwrap_or_default();
            if !label.is_empty() && (parts == 1 || volume_path != path) {
                names.push(label);
            }
            let mounts = mounts(volume);
            // A system started from a USB disk: everything it uses is outside these folders.
            system |= mounts.iter().any(|m| !["/run/media/", "/media/", "/mnt/"].iter().any(|p| m.starts_with(p.as_bytes())));
            if let Some(m) = mounts.first() {
                used = Some(used.unwrap_or(0) + bytes_used(m));
            }
        }
        if system {
            continue;
        }
        names.sort();
        let text = |name| get::<String>(drive, DRIVE, name).unwrap_or_default().trim().to_string();
        let device: Vec<u8> = get(object, BLOCK, "Device").unwrap_or_default();
        let id = String::from_utf8_lossy(&device).trim_end_matches('\0').to_string();
        found.push((
            path.clone(),
            Disk {
                id,
                name: format!("{} {}", text("Vendor"), text("Model")).trim().to_string(),
                size: get(object, BLOCK, "Size").unwrap_or(0),
                key: removable || bus == "sdio",
                volumes: names,
                used,
            },
        ));
    }
    found
}

fn bytes_used(mount: &[u8]) -> u64 {
    let Ok(path) = CString::new(std::ffi::OsString::from_vec(mount.to_vec()).into_vec()) else { return 0 };
    // SAFETY: `path` ends with a zero, and `s` is plain numbers.
    unsafe {
        let mut s: libc::statvfs = std::mem::zeroed();
        if libc::statvfs(path.as_ptr(), &mut s) != 0 {
            return 0;
        }
        s.f_blocks.saturating_sub(s.f_bfree) as u64 * s.f_frsize as u64
    }
}

pub fn list() -> io::Result<Vec<Disk>> {
    let bus = Connection::system().map_err(failed)?;
    Ok(candidates(&objects(&bus)?).into_iter().map(|(_, d)| d).collect())
}

pub fn open(disk: &Disk) -> io::Result<Device> {
    let bus = Connection::system().map_err(failed)?;
    let objects = objects(&bus)?;
    let (path, _) =
        candidates(&objects).into_iter().find(|(_, d)| d.same_as(disk)).ok_or_else(|| io::Error::from(io::ErrorKind::NotFound))?;
    for (volume, object) in volumes(&objects, &path) {
        let call = |interface: &'static str, method: &'static str| -> io::Result<()> {
            let proxy = Proxy::new(&bus, NAME, volume.clone(), interface).map_err(failed)?;
            proxy.call::<_, _, ()>(method, &(NoOptions::new(),)).map_err(failed)
        };
        for _ in mounts(object) {
            call(FILES, "Unmount")?;
        }
        if get::<OwnedObjectPath>(object, LOCKED, "CleartextDevice").is_some_and(|p| p.as_str() != "/") {
            call(LOCKED, "Lock")?;
        }
    }
    // Alone on the key, and straight to it: the progress shown is what is really written.
    let options: NoOptions = HashMap::from([("flags", Value::from(libc::O_EXCL | libc::O_DIRECT | libc::O_CLOEXEC))]);
    let block = Proxy::new(&bus, NAME, path, BLOCK).map_err(failed)?;
    let fd: zbus::zvariant::OwnedFd = block.call("OpenDevice", &("rw", options)).map_err(failed)?;
    Ok(Device { file: File::from(OwnedFd::from(fd)), size: disk.size, guard: Guard })
}

pub fn sync(file: &File) -> io::Result<()> {
    file.sync_all()?;
    // SAFETY: only a hint about an open file.
    unsafe { libc::posix_fadvise(file.as_raw_fd(), 0, 0, libc::POSIX_FADV_DONTNEED) };
    Ok(())
}

pub fn eject(disk: &Disk) -> io::Result<()> {
    let bus = Connection::system().map_err(failed)?;
    let objects = objects(&bus)?;
    for (path, d) in candidates(&objects) {
        if d.id != disk.id || d.size != disk.size {
            continue;
        }
        // The desktop may have opened the new volumes already.
        for (volume, object) in volumes(&objects, &path) {
            if !mounts(object).is_empty() {
                let proxy = Proxy::new(&bus, NAME, volume.clone(), FILES).map_err(failed)?;
                proxy.call::<_, _, ()>("Unmount", &(NoOptions::new(),)).map_err(failed)?;
            }
        }
        if let Some(drive) = get::<OwnedObjectPath>(&objects[&path], BLOCK, "Drive") {
            let proxy = Proxy::new(&bus, NAME, drive, DRIVE).map_err(failed)?;
            proxy.call::<_, _, ()>("Eject", &(NoOptions::new(),)).map_err(failed)?;
        }
    }
    Ok(())
}
