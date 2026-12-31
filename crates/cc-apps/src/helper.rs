//! Reading the app list and icons in a second copy of the program.
//!
//! For both, the shell loads its app database, picture decoders and other programs' icon handlers into whoever asks,
//! and keeps them: several megabytes. So a helper does it, the same exe started with [`ARGUMENT`]. It answers over its
//! standard input and output, stays for a few seconds after the last question, and takes all of that with it.

use std::io::{self, BufReader, BufWriter, Read, Write};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::{Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use cc_base::Image;

use crate::com::Com;
use crate::scan::Entry;
use crate::{App, AppKind, icon, scan};

/// The first argument of the helper. Its program has to call [`serve`] then.
pub const ARGUMENT: &str = "--shell";
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
/// Opening a panel asks for icons in several bursts, and all of them should find the same helper.
const IDLE: Duration = Duration::from_secs(5);
/// The app list takes a second, and much longer right after signing in. A helper that hangs in somebody's icon
/// handler is ended, or nobody would get an icon again.
const PATIENCE: Duration = Duration::from_secs(30);
/// More than this is no answer of ours.
const MOST_APPS: u32 = 10_000;
const MOST_TEXT: u32 = 64 * 1024;
const MOST_PX: u32 = 512;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Ask {
    List,
    App { kind: AppKind, id: String, px: u32 },
    File { path: String, px: u32 },
}

#[derive(Debug)]
pub(crate) enum Failed {
    /// It did not start, so nothing was asked.
    NoHelper(io::Error),
    /// It ended, hung or talked nonsense.
    Broke(io::Error),
}

impl std::fmt::Display for Failed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Failed::NoHelper(e) => write!(f, "the helper did not start: {e}"),
            Failed::Broke(e) => write!(f, "the helper gave no answer: {e}"),
        }
    }
}

/// The app list, read by the helper `exe`.
pub(crate) fn list(exe: &Path) -> Result<Vec<Entry>, Failed> {
    ask(exe, &Ask::List, read_list)
}

/// An icon, read by the helper `exe`. `None` also if the helper failed over it.
pub(crate) fn picture(exe: &Path, what: &Ask) -> Result<Option<Image>, Failed> {
    ask(exe, what, read_image)
}

// Our side.

struct Session {
    input: ChildStdin,
    output: BufReader<ChildStdout>,
}

/// What the thread that ends the helper looks at.
struct Clock {
    child: Option<Child>,
    /// Since when it has been working on a question.
    busy: Option<Instant>,
    used: Option<Instant>,
    minded: bool,
}

/// Held for a whole question, so there is one at a time. Lock it before `CLOCK`.
static SESSION: Mutex<Option<Session>> = Mutex::new(None);
static CLOCK: Mutex<Clock> = Mutex::new(Clock { child: None, busy: None, used: None, minded: false });
static WAKE: Condvar = Condvar::new();

fn clock() -> MutexGuard<'static, Clock> {
    CLOCK.lock().unwrap_or_else(|e| e.into_inner())
}

fn ask<T>(
    exe: &Path,
    what: &Ask,
    read: impl FnOnce(&mut BufReader<ChildStdout>) -> io::Result<T>,
) -> Result<T, Failed> {
    let mut session = SESSION.lock().unwrap_or_else(|e| e.into_inner());
    if session.is_none() {
        *session = Some(start(exe).map_err(Failed::NoHelper)?);
    }
    let Some(open) = session.as_mut() else { return Err(Failed::NoHelper(io::ErrorKind::NotFound.into())) };
    clock().busy = Some(Instant::now());
    WAKE.notify_all();
    let answer =
        write_ask(&mut open.input, what).and_then(|()| open.input.flush()).and_then(|()| read(&mut open.output));
    let child = {
        let mut clock = clock();
        (clock.busy, clock.used) = (None, Some(Instant::now()));
        // Without its pipes it ends by itself, but it may be the one that hangs.
        if answer.is_err() { clock.child.take() } else { None }
    };
    WAKE.notify_all();
    if let Some(mut child) = child {
        *session = None;
        let _ = child.kill();
        let _ = child.wait();
    }
    answer.map_err(Failed::Broke)
}

fn start(exe: &Path) -> io::Result<Session> {
    let mut child = Command::new(exe)
        .arg(ARGUMENT)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()?;
    let (Some(input), Some(output)) = (child.stdin.take(), child.stdout.take()) else {
        let _ = child.kill();
        let _ = child.wait();
        return Err(io::Error::other("no pipes"));
    };
    let mut clock = clock();
    clock.child = Some(child);
    if !clock.minded {
        clock.minded =
            std::thread::Builder::new().name("cc-apps-helper".into()).stack_size(128 * 1024).spawn(mind).is_ok();
    }
    Ok(Session { input, output: BufReader::with_capacity(64 * 1024, output) })
}

/// Sleeps until the helper has not been used for [`IDLE`], or has not answered for [`PATIENCE`], and ends it then.
/// It lives as long as one helper.
fn mind() {
    let mut clock = clock();
    loop {
        if clock.child.is_none() {
            break;
        }
        let (since, limit) = match (clock.busy, clock.used) {
            (Some(busy), _) => (busy, PATIENCE),
            (None, Some(used)) => (used, IDLE),
            (None, None) => (Instant::now(), IDLE),
        };
        let left = limit.saturating_sub(since.elapsed());
        if !left.is_zero() {
            clock = WAKE.wait_timeout(clock, left).unwrap_or_else(|e| e.into_inner()).0;
            continue;
        }
        if clock.busy.is_some() {
            // Whoever waits for the answer gets an error now, and cleans up.
            if let Some(child) = &mut clock.child {
                let _ = child.kill();
            }
            clock.busy = None;
            clock.used = Some(Instant::now());
            continue;
        }
        // Somebody who holds it is about to ask.
        let Ok(mut session) = SESSION.try_lock() else {
            clock = WAKE.wait_timeout(clock, Duration::from_millis(100)).unwrap_or_else(|e| e.into_inner()).0;
            continue;
        };
        // Closing its input ends it.
        *session = None;
        let child = clock.child.take();
        clock.minded = false;
        drop(clock);
        drop(session);
        if let Some(mut child) = child {
            let _ = child.wait();
        }
        return;
    }
    clock.minded = false;
}

// The helper's side.

/// The whole job of the helper: answers until its input ends, which is also when the program is killed.
pub fn serve() -> io::Result<()> {
    let _com = Com::init();
    let (input, output) = (io::stdin().lock(), io::stdout().lock());
    serve_on(BufReader::new(input), BufWriter::with_capacity(64 * 1024, output), |what| match what {
        Ask::List => Answer::List(scan::scan().map_err(|e| cc_base::log!("reading the app list: {e}")).ok()),
        Ask::App { kind, id, px } => Answer::Image(icon::of_app(&App { id, name: String::new(), exe: None, kind }, px)),
        Ask::File { path, px } => Answer::Image(icon::of_file(Path::new(&path), px)),
    })
}

enum Answer {
    /// `None` if it could not be read.
    List(Option<Vec<Entry>>),
    Image(Option<Image>),
}

fn serve_on(mut input: impl Read, mut output: impl Write, mut answer: impl FnMut(Ask) -> Answer) -> io::Result<()> {
    loop {
        let what = match read_ask(&mut input) {
            Ok(what) => what,
            Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => return Ok(()),
            Err(e) => return Err(e),
        };
        match cc_base::no_panic(Answer::Image(None), || answer(what.clone())) {
            Answer::List(entries) => write_list(&mut output, entries.as_deref())?,
            // A panic over an icon is no answer to a list.
            Answer::Image(_) if what == Ask::List => write_list(&mut output, None)?,
            Answer::Image(image) => write_image(&mut output, image.as_ref())?,
        }
        output.flush()?;
    }
}

// What goes over the pipes. Numbers are little-endian, text is its length and UTF-8.

fn write_ask(to: &mut impl Write, what: &Ask) -> io::Result<()> {
    match what {
        Ask::List => to.write_all(&[0]),
        Ask::App { kind, id, px } => {
            to.write_all(&[if *kind == AppKind::Shell { 1 } else { 2 }])?;
            to.write_all(&px.to_le_bytes())?;
            write_text(to, id)
        }
        Ask::File { path, px } => {
            to.write_all(&[3])?;
            to.write_all(&px.to_le_bytes())?;
            write_text(to, path)
        }
    }
}

fn read_ask(from: &mut impl Read) -> io::Result<Ask> {
    let kind = match read_byte(from)? {
        0 => return Ok(Ask::List),
        1 => Some(AppKind::Shell),
        2 => Some(AppKind::Shortcut),
        3 => None,
        _ => return Err(io::ErrorKind::InvalidData.into()),
    };
    let (px, text) = (read_number(from)?, read_text(from)?);
    Ok(match kind {
        Some(kind) => Ask::App { kind, id: text, px },
        None => Ask::File { path: text, px },
    })
}

fn write_list(to: &mut impl Write, entries: Option<&[Entry]>) -> io::Result<()> {
    let Some(entries) = entries else { return to.write_all(&[0]) };
    to.write_all(&[1])?;
    to.write_all(&(entries.len() as u32).to_le_bytes())?;
    for entry in entries {
        let exe = entry.app.exe.as_deref().map(|exe| exe.to_string_lossy()).unwrap_or_default();
        to.write_all(&[u8::from(entry.app.kind == AppKind::Shell), u8::from(entry.has_args)])?;
        [&entry.app.id, &entry.app.name, &*exe, &entry.aumid].into_iter().try_for_each(|text| write_text(to, text))?;
    }
    Ok(())
}

fn read_list(from: &mut impl Read) -> io::Result<Vec<Entry>> {
    if read_byte(from)? != 1 {
        return Err(io::Error::other("the helper could not read the app list"));
    }
    let count = read_number(from)?;
    if count > MOST_APPS {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut entries = Vec::with_capacity(count as usize);
    for _ in 0..count {
        let (shell, has_args) = (read_byte(from)? != 0, read_byte(from)? != 0);
        let (id, name, exe, aumid) = (read_text(from)?, read_text(from)?, read_text(from)?, read_text(from)?);
        let kind = if shell { AppKind::Shell } else { AppKind::Shortcut };
        let exe = (!exe.is_empty()).then(|| PathBuf::from(exe));
        entries.push(Entry { app: App { id, name, exe, kind }, aumid, has_args });
    }
    Ok(entries)
}

fn write_image(to: &mut impl Write, image: Option<&Image>) -> io::Result<()> {
    let fits = |i: &&Image| i.w > 0 && i.h > 0 && i.bgra.len() == i.w as usize * i.h as usize * 4;
    let Some(image) = image.filter(fits) else { return to.write_all(&[0; 8]) };
    to.write_all(&image.w.to_le_bytes())?;
    to.write_all(&image.h.to_le_bytes())?;
    to.write_all(&image.bgra)
}

fn read_image(from: &mut impl Read) -> io::Result<Option<Image>> {
    let (w, h) = (read_number(from)?, read_number(from)?);
    if w == 0 || h == 0 {
        return Ok(None);
    }
    if w > MOST_PX || h > MOST_PX {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut bgra = vec![0; w as usize * h as usize * 4];
    from.read_exact(&mut bgra)?;
    Ok(Some(Image { w, h, bgra }))
}

fn write_text(to: &mut impl Write, text: &str) -> io::Result<()> {
    to.write_all(&(text.len() as u32).to_le_bytes())?;
    to.write_all(text.as_bytes())
}

fn read_text(from: &mut impl Read) -> io::Result<String> {
    let length = read_number(from)?;
    if length > MOST_TEXT {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut text = vec![0; length as usize];
    from.read_exact(&mut text)?;
    String::from_utf8(text).map_err(|_| io::ErrorKind::InvalidData.into())
}

fn read_byte(from: &mut impl Read) -> io::Result<u8> {
    let mut byte = [0];
    from.read_exact(&mut byte)?;
    Ok(byte[0])
}

fn read_number(from: &mut impl Read) -> io::Result<u32> {
    let mut number = [0; 4];
    from.read_exact(&mut number)?;
    Ok(u32::from_le_bytes(number))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(id: &str, exe: Option<&str>, kind: AppKind, has_args: bool) -> Entry {
        let app = App { id: id.into(), name: format!("Name of {id}"), exe: exe.map(PathBuf::from), kind };
        Entry { app, aumid: if has_args { String::new() } else { format!("aumid.{id}") }, has_args }
    }

    fn asks() -> [Ask; 4] {
        [
            Ask::List,
            Ask::App { kind: AppKind::Shell, id: "Some.App_1234!App".into(), px: 48 },
            Ask::App { kind: AppKind::Shortcut, id: r"C:\Start Menu\Ünïcode\tab\there.lnk".into(), px: 32 },
            Ask::File { path: r"C:\a\b.txt".into(), px: 24 },
        ]
    }

    #[test]
    fn questions_arrive_as_they_were_asked() {
        let mut sent = Vec::new();
        asks().iter().for_each(|ask| write_ask(&mut sent, ask).unwrap());
        let from = &mut sent.as_slice();
        for ask in asks() {
            assert_eq!(read_ask(from).unwrap(), ask);
        }
        assert_eq!(read_ask(from).unwrap_err().kind(), io::ErrorKind::UnexpectedEof);
        assert!(read_ask(&mut [9].as_slice()).is_err(), "nonsense");
    }

    #[test]
    fn the_helper_answers_each_question_and_ends_with_its_input() {
        let entries = vec![
            entry("one", Some(r"C:\Program Files\One\one.exe"), AppKind::Shell, false),
            entry(r"C:\links\two.lnk", None, AppKind::Shortcut, true),
        ];
        let image = Image { w: 2, h: 1, bgra: vec![1, 2, 3, 4, 5, 6, 7, 8] };
        let mut sent = Vec::new();
        asks().iter().for_each(|ask| write_ask(&mut sent, ask).unwrap());
        let mut answers = Vec::new();
        let answer = |ask: Ask| match ask {
            Ask::List => Answer::List(Some(entries.clone())),
            Ask::App { px: 48, .. } => Answer::Image(Some(image.clone())),
            Ask::App { .. } => panic!("an icon handler that fails"),
            Ask::File { .. } => Answer::Image(None),
        };
        serve_on(sent.as_slice(), &mut answers, answer).unwrap();

        let from = &mut answers.as_slice();
        let list = read_list(from).unwrap();
        assert_eq!(list.len(), 2);
        for (got, sent) in list.iter().zip(&entries) {
            assert_eq!((&got.app, &got.aumid, got.has_args), (&sent.app, &sent.aumid, sent.has_args));
        }
        assert_eq!(read_image(from).unwrap(), Some(image));
        assert_eq!(read_image(from).unwrap(), None, "the one that panicked");
        assert_eq!(read_image(from).unwrap(), None);
        assert!(from.is_empty());
    }

    #[test]
    fn a_list_that_could_not_be_read_is_an_error() {
        let mut answers = Vec::new();
        let mut sent = Vec::new();
        write_ask(&mut sent, &Ask::List).unwrap();
        write_ask(&mut sent, &Ask::List).unwrap();
        let mut first = true;
        let answer = |_| if std::mem::take(&mut first) { Answer::List(None) } else { panic!("in the middle of it") };
        serve_on(sent.as_slice(), &mut answers, answer).unwrap();
        let from = &mut answers.as_slice();
        assert!(read_list(from).is_err());
        assert!(read_list(from).is_err());
        assert!(from.is_empty());
    }

    #[test]
    fn answers_that_are_not_ours_are_refused() {
        let too_many = [&[1u8][..], &(MOST_APPS + 1).to_le_bytes()].concat();
        assert!(read_list(&mut too_many.as_slice()).is_err());
        let too_large = [(MOST_PX + 1).to_le_bytes(), 1u32.to_le_bytes()].concat();
        assert!(read_image(&mut too_large.as_slice()).is_err());
        let cut_off = [2u32.to_le_bytes(), 2u32.to_le_bytes()].concat();
        assert!(read_image(&mut cut_off.as_slice()).is_err());
        assert!(read_text(&mut (MOST_TEXT + 1).to_le_bytes().as_slice()).is_err());
        assert!(read_text(&mut [&2u32.to_le_bytes()[..], &[0xff, 0xff]].concat().as_slice()).is_err());
        // One that does not fit its own size is not sent at all.
        let mut sent = Vec::new();
        write_image(&mut sent, Some(&Image { w: 2, h: 2, bgra: vec![0; 3] })).unwrap();
        assert_eq!(sent, [0; 8]);
    }
}
