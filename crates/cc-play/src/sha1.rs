//! SHA-1 through Windows. It finds files that changed; whom to trust is HTTPS' job.

use crate::progress::Halt;
use crate::{Error, Result, reason};
use std::fs::File;
use std::io::{self, Read};
use std::os::windows::fs::MetadataExt;
use std::path::Path;
use windows::Win32::Security::Cryptography::{
    BCRYPT_HASH_HANDLE, BCRYPT_SHA1_ALG_HANDLE, BCryptCreateHash, BCryptDestroyHash, BCryptFinishHash, BCryptHashData,
};

pub type Digest = [u8; 20];

pub struct Sha1(BCRYPT_HASH_HANDLE);

impl Sha1 {
    pub fn new() -> io::Result<Sha1> {
        let mut hash = BCRYPT_HASH_HANDLE::default();
        unsafe { BCryptCreateHash(BCRYPT_SHA1_ALG_HANDLE, &mut hash, None, None, 0) }.ok()?;
        Ok(Sha1(hash))
    }

    pub fn update(&mut self, bytes: &[u8]) -> io::Result<()> {
        Ok(unsafe { BCryptHashData(self.0, bytes, 0) }.ok()?)
    }

    /// Call it once, at the end.
    pub fn finish(&mut self) -> io::Result<Digest> {
        let mut digest = [0; 20];
        unsafe { BCryptFinishHash(self.0, &mut digest, 0) }.ok()?;
        Ok(digest)
    }
}

impl Drop for Sha1 {
    fn drop(&mut self) {
        let _ = unsafe { BCryptDestroyHash(self.0) };
    }
}

pub fn of(bytes: &[u8]) -> io::Result<Digest> {
    let mut sha1 = Sha1::new()?;
    sha1.update(bytes)?;
    sha1.finish()
}

pub fn to_hex(digest: &Digest) -> String {
    digest.iter().map(|b| format!("{b:02x}")).collect()
}

pub fn from_hex(text: &str) -> Option<Digest> {
    if text.len() != 40 || !text.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let mut digest = [0; 20];
    for (i, byte) in digest.iter_mut().enumerate() {
        *byte = u8::from_str_radix(text.get(i * 2..i * 2 + 2)?, 16).ok()?;
    }
    Some(digest)
}

/// What a file looks like without reading it: size, and when it was last written.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stamp {
    pub size: u64,
    pub time: u64,
}

impl Stamp {
    pub fn of(metadata: &std::fs::Metadata) -> Stamp {
        Stamp { size: metadata.len(), time: metadata.last_write_time() }
    }
}

/// Reads a file through `buffer`. The stamp is `None` if somebody wrote to it meanwhile.
pub fn of_file(path: &Path, buffer: &mut [u8], halt: &Halt) -> Result<(Digest, Option<Stamp>)> {
    let why = |e: io::Error| {
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        Error::Failed(format!("Cannot read {name}: {}", reason(&e)))
    };
    let mut file = File::open(path).map_err(why)?;
    let before = Stamp::of(&file.metadata().map_err(why)?);
    let mut sha1 = Sha1::new().map_err(why)?;
    loop {
        if halt.is_set() {
            return Err(Error::Stopped);
        }
        match file.read(buffer) {
            Ok(0) => break,
            Ok(n) => sha1.update(&buffer[..n]).map_err(why)?,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(why(e)),
        }
    }
    let after = Stamp::of(&file.metadata().map_err(why)?);
    Ok((sha1.finish().map_err(why)?, (before == after).then_some(after)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::Folder;
    use std::sync::atomic::AtomicBool;

    const ABC: &str = "a9993e364706816aba3e25717850c26c9cd0d89d";

    #[test]
    fn known_digests() {
        assert_eq!(to_hex(&of(b"abc").unwrap()), ABC);
        assert_eq!(to_hex(&of(b"").unwrap()), "da39a3ee5e6b4b0d3255bfef95601890afd80709");
    }

    #[test]
    fn hex() {
        assert_eq!(from_hex(ABC), Some(of(b"abc").unwrap()));
        assert_eq!(from_hex(&ABC.to_uppercase()), from_hex(ABC));
        for wrong in ["", "a9", &ABC[1..], &ABC.replace('a', "g"), &format!("+{}", &ABC[1..]), &"é".repeat(20)] {
            assert_eq!(from_hex(wrong), None, "{wrong}");
        }
    }

    #[test]
    fn a_file_in_pieces() {
        let folder = Folder::new();
        folder.write("a", b"abc");
        let (digest, stamp) =
            of_file(&folder.path().join("a"), &mut [0; 2], &Halt::new(&AtomicBool::new(false))).unwrap();
        assert_eq!(to_hex(&digest), ABC);
        assert_eq!(stamp.unwrap().size, 3);
        let stopped = of_file(&folder.path().join("a"), &mut [0; 2], &Halt::new(&AtomicBool::new(true)));
        assert_eq!(stopped, Err(Error::Stopped));
    }
}
