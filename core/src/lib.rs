//! Everything that makes a bootable key, without asking anything from the host system:
//! no mount, no format tool, no administrator command. A key is first described as an
//! [`image::Image`], then written and checked by [`write`].

pub mod error;
pub mod fat32;
pub mod image;
pub mod iso;
pub mod iso9660;
pub mod posready;
pub mod udf;
pub mod wim;
pub mod windows;
pub mod write;

pub use error::{Error, Result};
