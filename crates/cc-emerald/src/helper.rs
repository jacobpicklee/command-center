//! The process that plays. It sends a picture whenever there is a new one, and what the autopilot says with it.
//!
//! When its standard input ends, it keeps the state of the machine and ends too: that happens also when the program is
//! killed.

use crate::engine::Engine;
use crate::saves::Saves;
use crate::status::{SIZE, Status};
use crate::{FAILED, FRAME, PICTURE};
use std::io::{Read, Write};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// The game makes 59.73 pictures a second. Every second one is shown.
const FRAMES: u32 = 2;
const STEP: Duration = Duration::from_micros(33_486);
/// Behind by more than this, as after the PC slept, the game does not run faster to catch up.
const LATE: Duration = Duration::from_millis(250);
/// The library may hang, and then nobody else would end this process.
const LAST_WORDS: Duration = Duration::from_secs(5);

/// Runs until the input ends. `files` has the library and the game, and `folder` gets the save.
pub fn run(files: &Path, folder: &Path) -> i32 {
    let stop = Arc::new(AtomicBool::new(false));
    let told = stop.clone();
    let input = move || {
        let _ = std::io::stdin().lock().read_to_end(&mut Vec::new());
        told.store(true, Ordering::Relaxed);
        std::thread::sleep(LAST_WORDS);
        std::process::exit(1);
    };
    if std::thread::Builder::new().name("input".into()).spawn(input).is_err() {
        return 1;
    }
    match play(files, folder, &stop) {
        Ok(()) => 0,
        Err(why) => {
            let length = (why.len() as u32).to_le_bytes();
            let _ = say(&[&[FAILED], &length, why.as_bytes()]);
            1
        }
    }
}

fn play(files: &Path, folder: &Path, stop: &AtomicBool) -> Result<(), String> {
    let mut saves = Saves::open(folder, files)?;
    let mut engine = Engine::open(files)?;
    if !saves.saved().is_empty() && !engine.use_save(saves.saved()) {
        return Err("the save does not fit the game".into());
    }
    if let Some(state) = saves.take_state()
        && !engine.use_state(&state)
    {
        // It may have changed something before it noticed.
        engine.use_save(saves.saved());
    }
    let mut at = None;
    let mut saved = None;
    let mut before: Box<Frame> = Box::new(([0; SIZE], [0; PICTURE]));
    let mut now = before.clone();
    let mut due = Instant::now();
    while !stop.load(Ordering::Relaxed) {
        engine.run(FRAMES);
        engine.picture(&mut now.1);
        let status = look(engine.memory(), &mut at, &mut now.0);
        if let Some(status) = status
            && saved.replace(status.saves).is_some_and(|before| before != status.saves)
        {
            saves.save(engine.save()).map_err(|e| format!("the game cannot be saved: {e}"))?;
        }
        if now != before {
            if say(&[&[FRAME], &now.0, &now.1]).is_err() {
                break;
            }
            std::mem::swap(&mut now, &mut before);
        }
        due += STEP;
        match due.checked_duration_since(Instant::now()) {
            // Precise enough for this. Waiting for the input at the same time would not be.
            Some(rest) => std::thread::sleep(rest),
            None if due.elapsed() > LATE => due = Instant::now(),
            None => {}
        }
    }
    saves.save(engine.save()).map_err(|e| e.to_string())?;
    if let Some(state) = engine.state() {
        saves.keep_state(&state).map_err(|e| e.to_string())?;
    }
    Ok(())
}

type Frame = ([u8; SIZE], [u8; PICTURE]);

/// Copies the status to `to`, zeros without one. It is always at the same place once the game has made it.
fn look(memory: &[u8], at: &mut Option<usize>, to: &mut [u8; SIZE]) -> Option<Status> {
    let read = |at: usize| memory.get(at..at + SIZE).and_then(|bytes| Some((bytes, Status::parse(bytes)?)));
    let found = at.and_then(read).or_else(|| {
        *at = Status::find(memory);
        at.and_then(read)
    });
    match found {
        Some((bytes, status)) => {
            to.copy_from_slice(bytes);
            Some(status)
        }
        None => {
            to.fill(0);
            None
        }
    }
}

/// Fails when nobody listens any more.
fn say(parts: &[&[u8]]) -> std::io::Result<()> {
    let mut out = std::io::stdout().lock();
    parts.iter().try_for_each(|part| out.write_all(part))?;
    out.flush()
}
