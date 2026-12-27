//! Our side of the helper process.

use crate::status::{SIZE, Status};
use crate::{Area, FAILED, FRAME, HEIGHT, HELPER, PICTURE, WIDTH};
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
    pub picture: Arc<Image>,
    /// The rest is as in the frame that was taken before.
    pub changed: Area,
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

impl News {
    /// Whether there was none waiting.
    fn add(&mut self, mut frame: Frame) -> bool {
        let missed = self.frame.take();
        if let Some(missed) = &missed {
            frame.changed = frame.changed.with(missed.changed);
        }
        self.frame = Some(frame);
        missed.is_none()
    }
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
            let mut picture = Arc::new(Image { w: WIDTH, h: HEIGHT, bgra: vec![0; PICTURE] });
            let end = loop {
                match read(&mut from, &mut picture) {
                    Ok(Said::Frame(frame)) => {
                        if hold(&to).add(frame) {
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

/// `picture` is the last one, and becomes the new one.
fn read(from: &mut impl Read, picture: &mut Arc<Image>) -> io::Result<Said> {
    let mut kind = [0];
    from.read_exact(&mut kind)?;
    match kind[0] {
        FRAME => {
            let mut status = [0; SIZE];
            from.read_exact(&mut status)?;
            let mut area = [0; 4];
            from.read_exact(&mut area)?;
            let changed = Area::parse(area).ok_or(io::ErrorKind::InvalidData)?;
            if !changed.is_empty() {
                // A copy, if the last one is still shown.
                let bgra = &mut Arc::make_mut(picture).bgra;
                changed.lines().try_for_each(|line| from.read_exact(&mut bgra[line]))?;
            }
            Ok(Said::Frame(Frame { picture: picture.clone(), changed, status: Status::parse(&status) }))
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
        said.extend([0, 0, 240, 160]);
        said.extend(vec![7; PICTURE]);
        said.push(FRAME);
        said.extend([0; SIZE]);
        said.extend([238, 1, 2, 2]);
        said.extend([8; 2 * 2 * 4]);
        said.push(FRAME);
        said.extend(example());
        said.extend([0; 4]);
        said.push(FAILED);
        said.extend(3u32.to_le_bytes());
        said.extend(b"why");
        said.push(77);
        let from = &mut said.as_slice();
        let picture = &mut Arc::new(Image { w: WIDTH, h: HEIGHT, bgra: vec![0; PICTURE] });
        let Ok(Said::Frame(first)) = read(from, picture) else { panic!("a frame") };
        assert_eq!(first.status.as_ref().map(|s| s.level), Some(10));
        assert!(first.picture.bgra.iter().all(|b| *b == 7));
        let Ok(Said::Frame(second)) = read(from, picture) else { panic!("a frame") };
        assert_eq!(second.status, None);
        let line = crate::LINE;
        let eights: Vec<usize> = (0..PICTURE).filter(|at| second.picture.bgra[*at] == 8).collect();
        assert_eq!(eights, (2 * line - 8..2 * line).chain(3 * line - 8..3 * line).collect::<Vec<_>>());
        assert!(first.picture.bgra.iter().all(|b| *b == 7), "somebody may still look at it");
        let Ok(Said::Frame(third)) = read(from, picture) else { panic!("a frame") };
        assert!(third.changed.is_empty() && third.picture == second.picture);

        let mut news = News::default();
        let area = second.changed;
        assert!(news.add(second));
        assert!(!news.add(third));
        assert_eq!(news.frame.map(|f| f.changed), Some(area), "also what was missed");

        let Ok(Said::Failed(why)) = read(from, picture) else { panic!("the end") };
        assert_eq!(why, "why");
        assert!(read(from, picture).is_err(), "nonsense");
        assert!(read(from, picture).is_err(), "nothing");
        let mut outside = vec![FRAME];
        outside.extend(example());
        outside.extend([200, 0, 100, 1]);
        outside.extend([0; 400]);
        assert!(read(&mut outside.as_slice(), picture).is_err());
    }
}
