//! The parts of `cc_net::Client` used here, so that tests can answer instead of a server.

use cc_net::{Client, Header, Response, Result};
use std::sync::atomic::AtomicBool;

/// Short questions and answers.
pub trait Web {
    fn get(&self, url: &str, headers: &[Header], most: usize) -> Result<Response>;
    fn post(&self, url: &str, headers: &[Header], body: &[u8], most: usize) -> Result<Response>;
}

/// Where the gzipped files come from. Several threads use it at once.
pub trait Source: Sync {
    fn size(&self, url: &str) -> Result<u64>;
    /// Where the server sends us instead, if it does.
    fn moved_to(&self, url: &str) -> Result<Option<String>>;
    fn download(
        &self,
        url: &str,
        stop: &AtomicBool,
        sink: &mut dyn FnMut(&[u8]) -> std::result::Result<(), String>,
    ) -> Result<()>;
}

impl Web for Client {
    fn get(&self, url: &str, headers: &[Header], most: usize) -> Result<Response> {
        self.get(url, headers, most)
    }
    fn post(&self, url: &str, headers: &[Header], body: &[u8], most: usize) -> Result<Response> {
        self.post(url, headers, body, most)
    }
}

impl Source for Client {
    fn size(&self, url: &str) -> Result<u64> {
        self.size(url)
    }
    fn moved_to(&self, url: &str) -> Result<Option<String>> {
        self.moved_to(url)
    }
    fn download(
        &self,
        url: &str,
        stop: &AtomicBool,
        sink: &mut dyn FnMut(&[u8]) -> std::result::Result<(), String>,
    ) -> Result<()> {
        self.download(url, stop, sink)
    }
}
