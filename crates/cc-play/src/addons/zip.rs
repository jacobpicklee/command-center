//! Unpacks the zip of an addon. It comes from a stranger, so nothing in it may lead out of the folder it is unpacked
//! into, and it may not fill the disk. What addons do not need, such as encryption or more than 4 GB, is refused.

use crate::{Error, Result, failed, paths, reason};
use flate2::Crc;
use flate2::read::DeflateDecoder;
use std::collections::{BTreeSet, HashSet};
use std::fs::{self, File};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

/// The largest addons have some ten thousand files and a few hundred MB.
const MOST_FILES: usize = 60_000;
const MOST_BYTES: u64 = 3 << 30;
const LONGEST_LIST: u64 = 32 << 20;

struct Entry {
    path: String,
    deflated: bool,
    crc: u32,
    packed: u64,
    size: u64,
    at: u64,
}

/// Returns the top folders that are in it now. `to` has to be empty. After an error it holds a part of them.
pub fn unpack(zip: &mut File, to: &Path, stop: &AtomicBool) -> Result<Vec<String>> {
    let entries = list(zip).map_err(broken)?;
    check(&entries)?;
    let mut folders = BTreeSet::new();
    for entry in &entries {
        if stop.load(Relaxed) {
            return Err(Error::Stopped);
        }
        paths::make_folders(to, &entry.path)?;
        let out = File::create_new(paths::join(to, &entry.path));
        let mut out = out.or_else(|e| failed(format!("Cannot write the addon: {}", reason(&e))))?;
        write(zip, entry, &mut out)?;
        folders.extend(entry.path.split('/').next().map(String::from));
    }
    if folders.is_empty() { failed("There is no addon in the download") } else { Ok(folders.into_iter().collect()) }
}

fn broken(e: io::Error) -> Error {
    Error::Failed(match e.kind() {
        io::ErrorKind::InvalidData | io::ErrorKind::UnexpectedEof => {
            "The download is not a zip that can be read".into()
        }
        _ => format!("Cannot read the download: {}", reason(&e)),
    })
}

fn check(entries: &[Entry]) -> Result<()> {
    if entries.iter().map(|e| e.size).sum::<u64>() > MOST_BYTES {
        return failed("The addon is far larger than any addon should be");
    }
    let mut names = HashSet::new();
    for entry in entries {
        if entry.path.encode_utf16().count() > 200 || !entry.path.split('/').all(paths::is_name) {
            return failed("The addon has a file whose name is not allowed");
        }
        if !names.insert(paths::key(&entry.path)) {
            return failed("The addon has a file twice");
        }
    }
    Ok(())
}

fn number(bytes: &[u8], at: usize, length: usize) -> io::Result<u64> {
    let bytes = bytes.get(at..at + length).ok_or(io::ErrorKind::InvalidData)?;
    Ok(bytes.iter().rev().fold(0, |n, b| n << 8 | u64::from(*b)))
}

/// The files that belong into folders. Loose ones beside them are not part of an addon.
fn list(zip: &mut File) -> io::Result<Vec<Entry>> {
    let wrong = || io::Error::from(io::ErrorKind::InvalidData);
    let length = zip.metadata()?.len();
    // The end of the list is at the end of the file, before a comment of up to 64 KB.
    let tail_at = length.saturating_sub(22 + 0xFFFF);
    let mut tail = Vec::new();
    zip.seek(SeekFrom::Start(tail_at))?;
    zip.take(22 + 0xFFFF).read_to_end(&mut tail)?;
    let end = tail.windows(4).rposition(|w| w == b"PK\x05\x06").ok_or_else(wrong)?;
    let end = tail.get(end..).ok_or_else(wrong)?;
    let (count, size, at) = (number(end, 10, 2)?, number(end, 12, 4)?, number(end, 16, 4)?);
    if count == 0xFFFF || count as usize > MOST_FILES || size > LONGEST_LIST || at + size > length {
        return Err(wrong());
    }
    let mut list = vec![0; size as usize];
    zip.seek(SeekFrom::Start(at))?;
    zip.read_exact(&mut list)?;

    let (mut entries, mut at) = (Vec::new(), 0);
    for _ in 0..count {
        let head = list.get(at..).filter(|h| h.starts_with(b"PK\x01\x02")).ok_or_else(wrong)?;
        let (flags, method) = (number(head, 8, 2)?, number(head, 10, 2)?);
        let name_length = number(head, 28, 2)? as usize;
        let name = head.get(46..46 + name_length).ok_or_else(wrong)?;
        // Some programs on Windows write the wrong slash, and names in whatever the PC uses.
        let path = match std::str::from_utf8(name) {
            Ok(name) => name.replace('\\', "/"),
            Err(_) => name.iter().map(|b| if *b == b'\\' { '/' } else { char::from(*b) }).collect(),
        };
        let entry = Entry {
            deflated: method == 8,
            crc: number(head, 16, 4)? as u32,
            packed: number(head, 20, 4)?,
            size: number(head, 24, 4)?,
            at: number(head, 42, 4)?,
            path,
        };
        at += 46 + name_length + (number(head, 30, 2)? + number(head, 32, 2)?) as usize;
        let is_file = !entry.path.ends_with('/');
        if !is_file || !entry.path.contains('/') || entry.path.starts_with("__MACOSX/") {
            continue;
        }
        if flags & 1 != 0 || !matches!(method, 0 | 8) || entry.at + entry.packed > length {
            return Err(wrong());
        }
        entries.push(entry);
    }
    Ok(entries)
}

fn write(zip: &mut File, entry: &Entry, out: &mut File) -> Result<()> {
    let mut start = || {
        let mut head = [0; 30];
        zip.seek(SeekFrom::Start(entry.at))?;
        zip.read_exact(&mut head)?;
        if !head.starts_with(b"PK\x03\x04") {
            return Err(io::Error::from(io::ErrorKind::InvalidData));
        }
        // These lengths can differ from those in the list.
        zip.seek(SeekFrom::Current((number(&head, 26, 2)? + number(&head, 28, 2)?) as i64))
    };
    start().map_err(broken)?;
    let packed = zip.take(entry.packed);
    let mut from: Box<dyn Read> = if entry.deflated { Box::new(DeflateDecoder::new(packed)) } else { Box::new(packed) };
    let (mut crc, mut left, mut buffer) = (Crc::new(), entry.size, [0; 16 * 1024]);
    loop {
        let n = from.read(&mut buffer).map_err(broken)?;
        if n == 0 {
            break;
        }
        // More than it said, so that the limit above means something.
        left = left.checked_sub(n as u64).ok_or_else(|| broken(io::ErrorKind::InvalidData.into()))?;
        crc.update(&buffer[..n]);
        out.write_all(&buffer[..n]).or_else(|e| failed(format!("Cannot write the addon: {}", reason(&e))))?;
    }
    if left != 0 || crc.sum() != entry.crc { Err(broken(io::ErrorKind::InvalidData.into())) } else { Ok(()) }
}

/// Removes a folder of ours that may not be there.
pub fn clear(folder: &Path) -> Result<()> {
    match fs::remove_dir_all(folder) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => {
            failed(format!("Cannot clear the folder for downloads: {}", reason(&e)))
        }
        _ => Ok(()),
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::testing::{Folder, noise};
    use flate2::write::DeflateEncoder;

    /// A zip as any program would write it. Names ending in `/` are folders.
    pub fn zip(files: &[(&str, &[u8])]) -> Vec<u8> {
        let (mut all, mut list) = (Vec::new(), Vec::new());
        for (i, (name, contents)) in files.iter().enumerate() {
            let deflated = i % 2 == 0;
            let packed = if deflated {
                let mut encoder = DeflateEncoder::new(Vec::new(), flate2::Compression::fast());
                encoder.write_all(contents).unwrap();
                encoder.finish().unwrap()
            } else {
                contents.to_vec()
            };
            let mut crc = Crc::new();
            crc.update(contents);
            let at = all.len() as u32;
            let mut common = vec![20, 0, 0, 0, if deflated { 8 } else { 0 }, 0, 0, 0, 0, 0];
            for n in [crc.sum(), packed.len() as u32, contents.len() as u32] {
                common.extend(n.to_le_bytes());
            }
            common.extend((name.len() as u16).to_le_bytes());
            common.extend([0, 0]);
            all.extend(b"PK\x03\x04");
            all.extend(&common);
            all.extend(name.as_bytes());
            all.extend(&packed);
            list.extend(b"PK\x01\x02\x14\x00");
            list.extend(&common);
            list.extend([0; 10]);
            list.extend(at.to_le_bytes());
            list.extend(name.as_bytes());
        }
        let (at, count) = (all.len() as u32, files.len() as u16);
        all.extend(&list);
        all.extend(b"PK\x05\x06\0\0\0\0");
        all.extend(count.to_le_bytes());
        all.extend(count.to_le_bytes());
        all.extend((list.len() as u32).to_le_bytes());
        all.extend(at.to_le_bytes());
        all.extend([0, 0]);
        all
    }

    fn unpacked(bytes: &[u8]) -> (Folder, Result<Vec<String>>) {
        let folder = Folder::new();
        folder.write("a.zip", bytes);
        fs::create_dir(folder.path().join("to")).unwrap();
        let mut file = File::open(folder.path().join("a.zip")).unwrap();
        let result = unpack(&mut file, &folder.path().join("to"), &AtomicBool::new(false));
        (folder, result)
    }

    #[test]
    fn folders_come_out_and_loose_files_do_not() {
        let big = noise(100_000, 5);
        let zip = zip(&[
            ("A/", b""),
            ("A/A.toc", b"## Title: A"),
            ("A/media/big.blp", &big),
            (r"B\B.toc", b""),
            ("README.md", b"hello"),
            ("__MACOSX/x", b""),
        ]);
        let (folder, result) = unpacked(&zip);
        assert_eq!(result, Ok(vec!["A".to_string(), "B".into()]));
        assert_eq!(folder.files(), ["a.zip", "to/A/A.toc", "to/A/media/big.blp", "to/B/B.toc"]);
        assert_eq!(folder.read("to/A/media/big.blp"), Some(big));
    }

    #[test]
    fn nothing_gets_out() {
        for name in ["../x", "A/../../x", "/x/y", "C:/x", "A/..", r"..\x", "A/b:c", "A/NUL", "A//b", "A/x. "] {
            let (folder, result) = unpacked(&zip(&[("A/fine", b""), (name, b"bad")]));
            assert!(result.is_err(), "{name}");
            assert_eq!(folder.files(), ["a.zip"], "{name}");
        }
        assert!(unpacked(&zip(&[("A/x", b""), ("a/X", b"")])).1.is_err(), "twice");
        assert!(unpacked(&zip(&[("A/x", b""), ("A/x/y", b"")])).1.is_err(), "a file is no folder");
    }

    #[test]
    fn damage_is_noticed() {
        let whole = zip(&[("A/a", &noise(5000, 1)), ("A/b", &noise(5000, 2))]);
        assert!(unpacked(&whole).1.is_ok());
        for at in [2000, 8000] {
            let mut flipped = whole.clone();
            flipped[at] ^= 1;
            assert!(unpacked(&flipped).1.is_err(), "{at}");
        }
        for wrong in [&whole[..whole.len() - 30], &whole[100..], b"", b"<html>", b"PK\x05\x06"] {
            assert!(unpacked(wrong).1.is_err());
        }
        assert!(unpacked(&zip(&[("only.txt", b"")])).1.is_err());
        // It says that it is smaller than it is.
        let mut bomb = zip(&[("A/a", &[0; 100_000])]);
        let list = bomb.windows(4).rposition(|w| w == b"PK\x01\x02").unwrap();
        bomb[list + 24..list + 28].copy_from_slice(&10u32.to_le_bytes());
        assert!(unpacked(&bomb).1.is_err());
    }

    #[test]
    fn any_nonsense_is_only_an_error() {
        let whole = zip(&[("A/a", b"some text"), ("A/b", b"more")]);
        for i in 0..whole.len() {
            for value in [0, 0xFF] {
                let mut bytes = whole.clone();
                bytes[i] = value;
                let _ = unpacked(&bytes);
            }
        }
    }
}
