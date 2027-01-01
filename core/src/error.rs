use std::{fmt, io};

pub type Result<T> = std::result::Result<T, Error>;

/// What can go wrong, by what the user can do about it.
#[derive(Debug)]
pub enum Error {
    /// The file is not a disk image we know how to put on a key.
    NotAnImage,
    /// The file ends before what it announces: interrupted download.
    Truncated,
    /// Something inside the image is not as expected.
    Damaged(String),
    /// A file over 4 GB that cannot be split (compressed ESD).
    CannotSplit(String),
    /// The key is smaller than what has to be written.
    TooSmall {
        needed: u64,
        available: u64,
    },
    /// What was read back differs from what was written.
    Mismatch {
        offset: u64,
    },
    Cancelled,
    /// Reading the image failed.
    Source(io::Error),
    /// Writing to or reading from the key failed.
    Device(io::Error),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Error::NotAnImage => write!(f, "not a bootable disk image"),
            Error::Truncated => write!(f, "the image is incomplete"),
            Error::Damaged(what) => write!(f, "the image is damaged: {what}"),
            Error::CannotSplit(name) => write!(f, "{name} is over 4 GB and cannot be split"),
            Error::TooSmall { needed, available } => {
                write!(f, "the key is too small: {needed} bytes needed, {available} available")
            }
            Error::Mismatch { offset } => write!(f, "the key does not hold what was written, at byte {offset}"),
            Error::Cancelled => write!(f, "cancelled"),
            Error::Source(e) => write!(f, "cannot read the image: {e}"),
            Error::Device(e) => write!(f, "cannot access the key: {e}"),
        }
    }
}

impl std::error::Error for Error {}

pub(crate) fn source(e: io::Error) -> Error {
    match e.kind() {
        io::ErrorKind::UnexpectedEof => Error::Truncated,
        _ => Error::Source(e),
    }
}
