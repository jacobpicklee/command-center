//! Gunzips a download and takes its SHA-1 while it arrives, without ever holding more than a piece of it.

use crate::sha1::{Digest, Sha1};
use flate2::write::MultiGzDecoder;
use std::io::{self, Write};

/// No game file comes near this. A few MB of gzip can become terabytes.
const LONGEST: u64 = 4 << 30;

#[derive(Debug)]
pub enum Broken {
    /// What arrived is not what the server meant to send.
    Contents,
    /// It cannot be written.
    Disk(io::Error),
}

pub struct Unpacker<W: Write> {
    gunzip: MultiGzDecoder<Target<W>>,
}

struct Target<W> {
    out: W,
    sha1: Sha1,
    left: u64,
    /// The decoder passes errors on, but mixed with its own.
    failed: Option<io::Error>,
}

impl<W: Write> Write for Target<W> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.left = self.left.checked_sub(bytes.len() as u64).ok_or(io::ErrorKind::InvalidData)?;
        if let Err(e) = self.sha1.update(bytes).and_then(|()| self.out.write_all(bytes)) {
            self.failed = Some(e);
            return Err(io::ErrorKind::Other.into());
        }
        Ok(bytes.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl<W: Write> Unpacker<W> {
    pub fn new(out: W) -> io::Result<Unpacker<W>> {
        Unpacker::limited(out, LONGEST)
    }

    fn limited(out: W, left: u64) -> io::Result<Unpacker<W>> {
        let target = Target { out, sha1: Sha1::new()?, left, failed: None };
        Ok(Unpacker { gunzip: MultiGzDecoder::new(target) })
    }

    pub fn push(&mut self, bytes: &[u8]) -> Result<(), Broken> {
        let written = self.gunzip.write_all(bytes);
        self.judge(written)
    }

    /// The SHA-1 of what was unpacked, and where it was written to.
    pub fn finish(mut self) -> Result<(Digest, W), Broken> {
        let finished = self.gunzip.try_finish();
        self.judge(finished)?;
        let mut target = self.gunzip.finish().map_err(|_| Broken::Contents)?;
        let digest = target.sha1.finish().map_err(Broken::Disk)?;
        Ok((digest, target.out))
    }

    fn judge(&mut self, result: io::Result<()>) -> Result<(), Broken> {
        result.map_err(|_| self.gunzip.get_mut().failed.take().map_or(Broken::Contents, Broken::Disk))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sha1;
    use crate::testing::{gzip, noise};

    fn unpack(gzipped: &[u8], piece: usize) -> Result<(Digest, Vec<u8>), Broken> {
        let mut unpacker = Unpacker::new(Vec::new()).unwrap();
        for piece in gzipped.chunks(piece) {
            unpacker.push(piece)?;
        }
        unpacker.finish()
    }

    #[test]
    fn any_piece_size() {
        for contents in [noise(100_000, 1), vec![7; 1_000_000], Vec::new()] {
            for piece in [1000, 4096, 65536] {
                let (digest, out) = unpack(&gzip(&contents), piece).unwrap();
                assert!(out == contents && digest == sha1::of(&contents).unwrap());
            }
        }
        assert_eq!(unpack(&gzip(b"a few bytes"), 1).unwrap().1, b"a few bytes");
    }

    #[test]
    fn damage_is_noticed() {
        let whole = gzip(&noise(50_000, 2));
        let mut flipped = whole.clone();
        flipped[25_000] ^= 1;
        for wrong in [&whole[..whole.len() - 1], &whole[..20_000], &whole[..5], &flipped, b"<html>not gzip</html>"] {
            assert!(matches!(unpack(wrong, 1000), Err(Broken::Contents)), "{} bytes", wrong.len());
        }
    }

    #[test]
    fn it_does_not_unpack_without_end() {
        let mut unpacker = Unpacker::limited(Vec::new(), 1000).unwrap();
        let pushed = unpacker.push(&gzip(&[0; 100_000]));
        assert!(matches!(pushed.and_then(|()| unpacker.finish().map(drop)), Err(Broken::Contents)));
    }

    #[test]
    fn a_full_disk_is_not_a_damaged_download() {
        struct Full;
        impl Write for Full {
            fn write(&mut self, _: &[u8]) -> io::Result<usize> {
                Err(io::Error::from_raw_os_error(112))
            }
            fn flush(&mut self) -> io::Result<()> {
                Ok(())
            }
        }
        let mut unpacker = Unpacker::new(Full).unwrap();
        let pushed = unpacker.push(&gzip(&noise(100_000, 3)));
        assert!(matches!(pushed, Err(Broken::Disk(e)) if e.raw_os_error() == Some(112)));
    }
}
