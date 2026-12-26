//! What several tests need: a folder of their own, and a server in memory.

use crate::net::Source;
use crate::{GameFile, Progress, sha1};
use cc_base::Callback;
use cc_net::Error;
use std::collections::HashMap;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

/// What would be in the log.
pub static NOTES: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// An empty folder that goes with the value.
pub struct Folder(PathBuf);

impl Folder {
    pub fn new() -> Folder {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let name = format!("cc-play-test-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed));
        let path = std::env::temp_dir().join(name);
        fs::create_dir(&path).unwrap();
        Folder(path)
    }
    pub fn path(&self) -> &Path {
        &self.0
    }
    pub fn write(&self, path: &str, contents: &[u8]) {
        let full = self.0.join(path);
        fs::create_dir_all(full.parent().unwrap()).unwrap();
        fs::write(full, contents).unwrap();
    }
    pub fn read(&self, path: &str) -> Option<Vec<u8>> {
        fs::read(self.0.join(path)).ok()
    }
    /// A junction, which needs no special rights.
    pub fn link(&self, name: &str, to: &Path) {
        let made =
            std::process::Command::new("cmd").args(["/c", "mklink", "/J"]).arg(self.0.join(name)).arg(to).output();
        assert!(made.unwrap().status.success());
    }
    /// Every file in it, with forward slashes, sorted.
    pub fn files(&self) -> Vec<String> {
        fn walk(folder: &Path, root: &Path, all: &mut Vec<String>) {
            for entry in fs::read_dir(folder).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    walk(&path, root, all);
                } else {
                    all.push(path.strip_prefix(root).unwrap().to_string_lossy().replace('\\', "/"));
                }
            }
        }
        let mut all = Vec::new();
        walk(&self.0, &self.0, &mut all);
        all.sort();
        all
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

pub fn file(path: &str, contents: &[u8]) -> GameFile {
    GameFile { path: path.into(), sha1: sha1::of(contents).unwrap(), url: format!("https://files.test/{path}") }
}

pub fn gzip(contents: &[u8]) -> Vec<u8> {
    let mut gzip = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
    gzip.write_all(contents).unwrap();
    gzip.finish().unwrap()
}

/// Bytes that do not compress, so that a file takes several pieces.
pub fn noise(length: usize, seed: u32) -> Vec<u8> {
    let mut x = seed | 1;
    let mut next = || {
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        x as u8
    };
    (0..length).map(|_| next()).collect()
}

/// Called before each piece, with the address and how much was sent.
type OnPiece = Box<dyn Fn(&str, usize) -> cc_net::Result<()> + Sync + Send>;

/// Serves files from memory, in pieces of 1000 bytes.
#[derive(Default)]
pub struct Server {
    /// The answers for each address, in order. The last one stays.
    files: HashMap<String, Mutex<Vec<Vec<u8>>>>,
    downloads: Mutex<Vec<String>>,
    pub on_piece: Option<OnPiece>,
}

impl Server {
    pub fn new(files: &[(&str, &[u8])]) -> Server {
        let mut server = Server::default();
        for (path, contents) in files {
            server.answer(path, vec![gzip(contents)]);
        }
        server
    }
    pub fn answer(&mut self, path: &str, bodies: Vec<Vec<u8>>) {
        self.files.insert(format!("https://files.test/{path}"), Mutex::new(bodies));
    }
    /// One file at any address, as it is.
    pub fn at(&mut self, url: &str, body: Vec<u8>) {
        self.files.insert(url.into(), Mutex::new(vec![body]));
    }
    /// What was asked for since the last call, sorted.
    pub fn downloaded(&self) -> Vec<String> {
        let mut all = std::mem::take(&mut *self.downloads.lock().unwrap());
        all.sort();
        all
    }
}

impl Source for Server {
    fn size(&self, url: &str) -> cc_net::Result<u64> {
        let bodies = self.files.get(url).ok_or(Error::Status(404))?.lock().unwrap();
        Ok(bodies[0].len() as u64)
    }

    /// An address with `moved/` in it leads to the same one without.
    fn moved_to(&self, url: &str) -> cc_net::Result<Option<String>> {
        Ok(url.contains("moved/").then(|| url.replace("moved/", "")))
    }

    fn download(
        &self,
        url: &str,
        stop: &AtomicBool,
        sink: &mut dyn FnMut(&[u8]) -> Result<(), String>,
    ) -> cc_net::Result<()> {
        self.downloads.lock().unwrap().push(url.trim_start_matches("https://files.test/").into());
        let body = {
            let mut bodies = self.files.get(url).ok_or(Error::Status(404))?.lock().unwrap();
            if bodies.len() > 1 { bodies.remove(0) } else { bodies[0].clone() }
        };
        for (i, piece) in body.chunks(1000).enumerate() {
            if let Some(on_piece) = &self.on_piece {
                on_piece(url, i * 1000)?;
            }
            if stop.load(Ordering::Relaxed) {
                return Err(Error::Stopped);
            }
            sink(piece).map_err(Error::Refused)?;
        }
        Ok(())
    }
}

/// A callback, and what it was told.
pub fn listen() -> (Callback<Progress>, Arc<Mutex<Vec<Progress>>>) {
    let heard = Arc::new(Mutex::new(Vec::new()));
    let copy = heard.clone();
    (Arc::new(move |p| copy.lock().unwrap().push(p)), heard)
}
