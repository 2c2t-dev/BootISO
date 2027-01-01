//! A disk image that is never stored: a list of pieces, taken from the ISO file or from memory.

use crate::error::{source, Result};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};

#[derive(Debug, Clone)]
pub enum Piece {
    Bytes(Vec<u8>),
    Zeros(u64),
    /// Part of the ISO file.
    Source {
        offset: u64,
        len: u64,
    },
}

impl Piece {
    pub fn len(&self) -> u64 {
        match self {
            Piece::Bytes(b) => b.len() as u64,
            Piece::Zeros(n) => *n,
            Piece::Source { len, .. } => *len,
        }
    }
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

pub fn total(pieces: &[Piece]) -> u64 {
    pieces.iter().map(Piece::len).sum()
}

pub struct Image {
    file: File,
    pieces: Vec<Piece>,
    starts: Vec<u64>,
    len: u64,
}

impl Image {
    pub fn new(file: File, list: Vec<Piece>) -> Image {
        // Neighbours in the ISO are read in one go.
        let mut pieces: Vec<Piece> = Vec::with_capacity(list.len());
        for p in list.into_iter().filter(|p| !p.is_empty()) {
            match (pieces.last_mut(), &p) {
                (Some(Piece::Source { offset, len }), Piece::Source { offset: next, len: more }) if *offset + *len == *next => {
                    *len += more;
                }
                _ => pieces.push(p),
            }
        }
        let mut starts = Vec::with_capacity(pieces.len());
        let mut len = 0;
        for p in &pieces {
            starts.push(len);
            len += p.len();
        }
        Image { file, pieces, starts, len }
    }

    /// The ISO as it is, for images made to be copied byte for byte.
    pub fn whole(file: File) -> Result<Image> {
        let len = file.metadata().map_err(source)?.len();
        Ok(Image::new(file, vec![Piece::Source { offset: 0, len }]))
    }

    pub fn len(&self) -> u64 {
        self.len
    }
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// Fills `buf` from `offset`. Past the end, the image reads as zeros.
    pub fn read_at(&mut self, offset: u64, buf: &mut [u8]) -> Result<()> {
        let mut done = 0;
        let mut i = self.starts.partition_point(|&s| s <= offset).saturating_sub(1);
        while done < buf.len() {
            let Some(piece) = self.pieces.get(i) else {
                buf[done..].fill(0);
                break;
            };
            let within = offset + done as u64 - self.starts[i];
            let n = (piece.len() - within.min(piece.len())).min((buf.len() - done) as u64) as usize;
            let out = &mut buf[done..done + n];
            match piece {
                Piece::Bytes(b) => out.copy_from_slice(&b[within as usize..within as usize + n]),
                Piece::Zeros(_) => out.fill(0),
                Piece::Source { offset, .. } => {
                    self.file.seek(SeekFrom::Start(offset + within)).map_err(source)?;
                    self.file.read_exact(out).map_err(source)?;
                }
            }
            done += n;
            i += 1;
        }
        Ok(())
    }
}
