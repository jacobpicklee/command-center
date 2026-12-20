//! The picture of the current track. Only the newest wanted one is loaded, and only one at a time.

use crate::process::join;
use crate::{COVER, log};
use cc_base::{Image, keep_mta, no_panic};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::{self, JoinHandle};

const MOST: usize = 4 * 1024 * 1024;

/// Blocks. Gives up soon after the flag is set.
pub type Load = dyn Fn(&str, &AtomicBool) -> Option<Image> + Send + Sync;

pub struct Covers {
    load: Arc<Load>,
    /// Hands the picture to the thread that owns this, for [`Covers::loaded`].
    done: Arc<dyn Fn(Option<Image>) + Send + Sync>,
    wanted: Option<String>,
    loading: Option<(Arc<AtomicBool>, JoinHandle<()>)>,
}

impl Covers {
    pub fn new(load: Arc<Load>, done: Arc<dyn Fn(Option<Image>) + Send + Sync>) -> Covers {
        Covers { load, done, wanted: None, loading: None }
    }

    /// False if this is already the one.
    pub fn want(&mut self, url: Option<&str>) -> bool {
        if self.wanted.as_deref() == url {
            return false;
        }
        self.wanted = url.map(str::to_owned);
        match &self.loading {
            Some((stop, _)) => stop.store(true, Ordering::Relaxed),
            None => self.start(),
        }
        true
    }

    /// Takes what `done` got. `None` if there is no picture, or if by now another one is wanted.
    pub fn loaded(&mut self, image: Option<Image>) -> Option<Arc<Image>> {
        let (stop, thread) = self.loading.take()?;
        let _ = thread.join(); // it has nothing left to do
        if stop.load(Ordering::Relaxed) {
            self.start();
            return None;
        }
        image.map(Arc::new)
    }

    fn start(&mut self) {
        let Some(url) = self.wanted.clone().filter(|url| allowed(url)) else { return };
        let stop = Arc::new(AtomicBool::new(false));
        let (load, done, stopped) = (self.load.clone(), self.done.clone(), stop.clone());
        let thread = thread::Builder::new().name("soloist-cover".into()).spawn(move || {
            done(no_panic(None, || load(&url, &stopped)));
        });
        self.loading = thread.map(|thread| (stop, thread)).ok();
    }
}

impl Drop for Covers {
    fn drop(&mut self) {
        if let Some((stop, thread)) = self.loading.take() {
            stop.store(true, Ordering::Relaxed);
            join(thread, 500);
        }
    }
}

/// Spotify's own pictures, and nothing else that Soloist may name.
fn allowed(url: &str) -> bool {
    url.starts_with("https://i.scdn.co/image/")
}

pub fn load(url: &str, stop: &AtomicBool) -> Option<Image> {
    keep_mta();
    let mut bytes = Vec::new();
    let loaded = cc_net::Client::new().and_then(|client| {
        client.download(url, stop, &mut |piece| {
            if bytes.len() + piece.len() > MOST {
                return Err("The cover is too big".into());
            }
            bytes.extend_from_slice(piece);
            Ok(())
        })
    });
    match loaded {
        Ok(()) => {}
        Err(cc_net::Error::Stopped) => return None,
        Err(e) => {
            log!("no cover: {e}");
            return None;
        }
    }
    Image::from_bytes(&bytes, COVER).map(|image| image.square()).inspect_err(|e| log!("no cover: {e}")).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_from_spotify() {
        assert!(allowed("https://i.scdn.co/image/ab67616d"));
        let others = [
            "http://i.scdn.co/image/a",
            "https://i.scdn.co.example.com/image/a",
            "https://i.scdn.co/b",
            "file:///C:/a",
        ];
        for url in others {
            assert!(!allowed(url), "{url}");
        }
    }
}
