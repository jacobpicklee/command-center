//! Our side of the helper process.

use crate::status::{SIZE, Status};
use crate::{FAILED, FRAME, HEIGHT, HELPER, PICTURE, WIDTH};
use cc_base::{Callback, Image};
use std::io::{self, BufReader, Read, Write};
use std::os::windows::process::CommandExt;
use std::path::Path;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use windows::Win32::System::Threading::{BELOW_NORMAL_PRIORITY_CLASS, CREATE_NO_WINDOW};

const MOST_TEXT: u64 = 500;

pub struct Frame {
    /// [`WIDTH`] by [`HEIGHT`].
    pub picture: Image,
    /// `None` while the game starts.
    pub status: Option<Status>,
}

/// The game, running. It ends when this is dropped, and goes on from there the next time.
pub struct Player {
    /// Closed, it tells the helper to end.
    input: ChildStdin,
    news: Arc<Mutex<News>>,
}

#[derive(Default)]
struct News {
    /// Only the newest. If we are slow, we skip some.
    frame: Option<Frame>,
    end: Option<String>,
}

impl Player {
    /// `exe` is the program that is the helper with [`HELPER`]. `changed` is called on another thread when there is
    /// something to take, and not again before it was taken.
    pub fn start(exe: &Path, changed: Callback<()>) -> io::Result<Player> {
        let mut child = Command::new(exe)
            .arg(HELPER)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            // Whatever else runs on this PC matters more.
            .creation_flags(CREATE_NO_WINDOW.0 | BELOW_NORMAL_PRIORITY_CLASS.0)
            .spawn()?;
        let (Some(input), Some(output)) = (child.stdin.take(), child.stdout.take()) else {
            return Err(io::Error::other("no pipes"));
        };
        let news = Arc::new(Mutex::new(News::default()));
        let to = news.clone();
        // It ends with the helper.
        std::thread::Builder::new().name("emerald".into()).stack_size(256 * 1024).spawn(move || {
            let mut from = BufReader::new(output);
            let end = loop {
                match read(&mut from) {
                    Ok(Said::Frame(frame)) => {
                        if hold(&to).frame.replace(frame).is_none() {
                            changed(());
                        }
                    }
                    Ok(Said::Failed(why)) => break why,
                    Err(_) => break how_it_ended(&mut child),
                }
            };
            hold(&to).end = Some(end);
            changed(());
            let _ = child.wait();
        })?;
        Ok(Player { input, news })
    }

    /// How many Ultra Balls were earned since the game began. It gets those that it did not get yet.
    pub fn earned(&self, balls: u16) {
        // If the helper is gone, `ended` says so.
        let _ = (&self.input).write_all(&balls.to_le_bytes());
    }

    /// The newest picture, if it was not taken yet.
    pub fn take(&self) -> Option<Frame> {
        hold(&self.news).frame.take()
    }

    /// Why it has ended without being asked to.
    pub fn ended(&self) -> Option<String> {
        hold(&self.news).end.clone()
    }
}

fn hold(news: &Mutex<News>) -> MutexGuard<'_, News> {
    news.lock().unwrap_or_else(PoisonError::into_inner)
}

fn how_it_ended(child: &mut Child) -> String {
    match child.wait() {
        Ok(status) => format!("the emulator stopped ({status})"),
        Err(e) => format!("the emulator stopped ({e})"),
    }
}

enum Said {
    Frame(Frame),
    Failed(String),
}

fn read(from: &mut impl Read) -> io::Result<Said> {
    let mut kind = [0];
    from.read_exact(&mut kind)?;
    match kind[0] {
        FRAME => {
            let mut status = [0; SIZE];
            from.read_exact(&mut status)?;
            let mut bgra = vec![0; PICTURE];
            from.read_exact(&mut bgra)?;
            Ok(Said::Frame(Frame { picture: Image { w: WIDTH, h: HEIGHT, bgra }, status: Status::parse(&status) }))
        }
        FAILED => {
            let mut length = [0; 4];
            from.read_exact(&mut length)?;
            let mut text = Vec::new();
            from.take(MOST_TEXT.min(u32::from_le_bytes(length).into())).read_to_end(&mut text)?;
            Ok(Said::Failed(String::from_utf8_lossy(&text).into_owned()))
        }
        _ => Err(io::ErrorKind::InvalidData.into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::status::tests::example;

    #[test]
    fn reads_what_the_helper_says() {
        let mut said = vec![FRAME];
        said.extend(example());
        said.extend(vec![7; PICTURE]);
        said.push(FRAME);
        said.extend([0; SIZE]);
        said.extend(vec![8; PICTURE]);
        said.push(FAILED);
        said.extend(3u32.to_le_bytes());
        said.extend(b"why");
        said.push(77);
        let from = &mut said.as_slice();
        let Ok(Said::Frame(frame)) = read(from) else { panic!("a frame") };
        assert_eq!(frame.status.map(|s| s.level), Some(10));
        assert_eq!((frame.picture.bgra.len(), frame.picture.bgra[0]), (PICTURE, 7));
        let Ok(Said::Frame(frame)) = read(from) else { panic!("a frame") };
        assert_eq!(frame.status, None);
        let Ok(Said::Failed(why)) = read(from) else { panic!("the end") };
        assert_eq!(why, "why");
        assert!(read(from).is_err(), "nonsense");
        assert!(read(from).is_err(), "nothing");
    }
}
