//! The SHA-1 of files that did not change since they were last read, so that a check does not read 2 GB each time.

use crate::sha1::{Digest, Stamp, from_hex, to_hex};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::Path;

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Memory(BTreeMap<String, (Stamp, Digest)>);

#[derive(Serialize, Deserialize)]
struct Entry {
    size: u64,
    time: u64,
    sha1: String,
}

impl Memory {
    /// Empty if there is none, or if it cannot be understood.
    pub fn load(path: &Path) -> Memory {
        if fs::metadata(path).map_or(0, |m| m.len()) > 16 << 20 {
            return Memory::default();
        }
        let entries: BTreeMap<String, Entry> =
            fs::read(path).ok().and_then(|bytes| serde_json::from_slice(&bytes).ok()).unwrap_or_default();
        let known =
            |(name, e): (String, Entry)| Some((name, (Stamp { size: e.size, time: e.time }, from_hex(&e.sha1)?)));
        Memory(entries.into_iter().filter_map(known).collect())
    }

    /// Replaces the file in one step.
    pub fn save(&self, path: &Path) -> io::Result<()> {
        let entry = |(name, (stamp, digest)): (&String, &(Stamp, Digest))| {
            (name.clone(), Entry { size: stamp.size, time: stamp.time, sha1: to_hex(digest) })
        };
        let entries: BTreeMap<String, Entry> = self.0.iter().map(entry).collect();
        if let Some(folder) = path.parent() {
            fs::create_dir_all(folder)?;
        }
        let new = path.with_extension("new");
        fs::write(&new, serde_json::to_vec(&entries)?)?;
        fs::rename(&new, path)
    }

    /// `key` is from `paths::key`.
    pub fn get(&self, key: &str, stamp: Stamp) -> Option<Digest> {
        self.0.get(key).filter(|known| known.0 == stamp).map(|known| known.1)
    }

    pub fn set(&mut self, key: String, stamp: Stamp, digest: Digest) {
        self.0.insert(key, (stamp, digest));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::Folder;

    #[test]
    fn saved_and_loaded() {
        let folder = Folder::new();
        let path = folder.path().join("games/test.json");
        assert_eq!(Memory::load(&path), Memory::default());

        let stamp = Stamp { size: 3, time: u64::MAX };
        let mut memory = Memory::default();
        memory.set("A/B".into(), stamp, [7; 20]);
        memory.save(&path).unwrap();
        memory.save(&path).unwrap();
        let loaded = Memory::load(&path);
        assert_eq!(loaded, memory);
        assert_eq!(folder.files(), ["games/test.json"]);

        assert_eq!(loaded.get("A/B", stamp), Some([7; 20]));
        assert_eq!(loaded.get("A/B", Stamp { size: 4, ..stamp }), None);
        assert_eq!(loaded.get("A/B", Stamp { time: 1, ..stamp }), None);
        assert_eq!(loaded.get("C", stamp), None);
    }

    #[test]
    fn nonsense_is_forgotten() {
        let folder = Folder::new();
        let wrong = [&b""[..], b"\0\0\0\0", b"[]", br#"{"A":1}"#, br#"{"A":{"size":1,"time":1,"sha1":"xyz"}}"#];
        for bytes in wrong {
            folder.write("a.json", bytes);
            assert_eq!(Memory::load(&folder.path().join("a.json")), Memory::default());
        }
    }
}
