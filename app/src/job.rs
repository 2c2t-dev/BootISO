//! Making a key, from an ISO file already on the disk.

use bootiso_core::{image::Image, iso, posready, windows, write, Error};
use bootiso_disks::{self as disks, Disk};
use serde::{Deserialize, Serialize};
use std::fs::File;
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Job {
    pub source: PathBuf,
    pub disk: Disk,
    pub answers: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Step {
    Download,
    Open,
    Copy,
    Check,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct Progress {
    pub step: Step,
    pub done: u64,
    pub total: u64,
}

/// What the interface explains, each with its own words and its own way out.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "reason", rename_all = "snake_case")]
pub enum Failure {
    Cancelled,
    /// The user, or the system, refused to open the key.
    Denied,
    /// Another program uses the key.
    Busy,
    Unplugged,
    TooSmall {
        needed: u64,
        available: u64,
    },
    /// The key does not give back what was written.
    BadKey,
    BadImage {
        detail: String,
    },
    Network {
        detail: String,
    },
    Other {
        detail: String,
    },
}

pub type Outcome = Result<(), Failure>;

fn from_core(e: Error, disk: &Disk) -> Failure {
    match e {
        Error::Cancelled => Failure::Cancelled,
        Error::TooSmall { needed, available } => Failure::TooSmall { needed, available },
        Error::Mismatch { .. } => Failure::BadKey,
        Error::Device(e) => {
            if disks::list().is_ok_and(|all| !all.iter().any(|d| d.same_as(disk))) {
                Failure::Unplugged
            } else {
                Failure::Other { detail: e.to_string() }
            }
        }
        Error::Source(e) => Failure::Other { detail: e.to_string() },
        e => Failure::BadImage { detail: e.to_string() },
    }
}

fn from_open(e: std::io::Error) -> Failure {
    match e.kind() {
        std::io::ErrorKind::PermissionDenied => Failure::Denied,
        std::io::ErrorKind::ResourceBusy => Failure::Busy,
        std::io::ErrorKind::NotFound => Failure::Unplugged,
        _ => Failure::Other { detail: e.to_string() },
    }
}

pub fn run(job: &Job, cancel: &AtomicBool, mut progress: impl FnMut(Progress)) -> Outcome {
    let core = |e| from_core(e, &job.disk);
    // Everything that can fail for lack of room or because of the image fails before the key is touched.
    let file = File::open(&job.source).map_err(|e| Failure::Other { detail: e.to_string() })?;
    let info = iso::inspect(&file).map_err(core)?;
    let id = SystemTime::now().duration_since(UNIX_EPOCH).map_or(1, |d| d.as_nanos() as u32) | 1;
    let options = windows::Options { key_size: job.disk.size, label: "WINDOWS", id, answers: job.answers.clone().map(String::into_bytes) };
    let mut image = match info.kind {
        iso::Kind::Windows => windows::image(file, options).map_err(core)?,
        iso::Kind::Posready => posready::image(file, options).map_err(core)?,
        iso::Kind::Raw => Image::whole(file).map_err(core)?,
        iso::Kind::DiscOnly => return Err(Failure::BadImage { detail: "disc only".into() }),
    };
    if image.len() > job.disk.size {
        return Err(Failure::TooSmall { needed: image.len(), available: job.disk.size });
    }
    progress(Progress { step: Step::Open, done: 0, total: 0 });
    let mut device = disks::open(&job.disk).map_err(from_open)?;
    let size = device.size;
    write::write(
        &mut image,
        &mut device,
        size,
        |d| d.sync(),
        cancel,
        |step, done, total| {
            let step = match step {
                write::Step::Copy => Step::Copy,
                write::Step::Check => Step::Check,
            };
            progress(Progress { step, done, total })
        },
    )
    .map_err(core)?;
    drop(device);
    disks::eject(&job.disk);
    Ok(())
}
