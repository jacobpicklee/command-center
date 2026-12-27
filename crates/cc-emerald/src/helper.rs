//! The process that plays. It sends a picture whenever there is a new one, and what the autopilot says with it.
//!
//! When its standard input ends, it keeps the state of the machine and ends too: that happens also when the program is
//! killed.

use crate::engine::Engine;
use crate::saves::Saves;
use crate::status::{EARNED, SIZE, Status};
use crate::{Area, FAILED, FRAME, PICTURE};
use std::io::{Read, Write};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU16, Ordering};
use std::time::{Duration, Instant};
use windows::Win32::System::Threading::{
    GetCurrentProcess, PROCESS_POWER_THROTTLING_CURRENT_VERSION, PROCESS_POWER_THROTTLING_EXECUTION_SPEED,
    PROCESS_POWER_THROTTLING_STATE, ProcessPowerThrottling, SetProcessInformation,
};

/// The game makes 59.73 pictures a second. Every second one is shown.
const FRAMES: u32 = 2;
const STEP: Duration = Duration::from_micros(33_486);
/// Behind by more than this, as after the PC slept, the game does not run faster to catch up.
const LATE: Duration = Duration::from_millis(250);
/// The library may hang, and then nobody else would end this process.
const LAST_WORDS: Duration = Duration::from_secs(5);

/// Runs until the input ends. `files` has the library and the game, and `folder` gets the save.
pub fn run(files: &Path, folder: &Path) -> i32 {
    save_power();
    let told = Arc::new(Told::default());
    let to = told.clone();
    let input = move || {
        listen(&mut std::io::stdin().lock(), &to);
        std::thread::sleep(LAST_WORDS);
        std::process::exit(1);
    };
    if std::thread::Builder::new().name("input".into()).spawn(input).is_err() {
        return 1;
    }
    match play(files, folder, &told) {
        Ok(()) => 0,
        Err(why) => {
            let length = (why.len() as u32).to_le_bytes();
            let _ = say(&[&[FAILED], &length, why.as_bytes()]);
            1
        }
    }
}

/// Asks Windows for the efficient cores, and for no more speed than needed. The fast ones are for whatever is in front.
fn save_power() {
    let state = PROCESS_POWER_THROTTLING_STATE {
        Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
        ControlMask: PROCESS_POWER_THROTTLING_EXECUTION_SPEED,
        StateMask: PROCESS_POWER_THROTTLING_EXECUTION_SPEED,
    };
    let size = size_of_val(&state) as u32;
    // Without it the game runs all the same.
    let _ =
        unsafe { SetProcessInformation(GetCurrentProcess(), ProcessPowerThrottling, (&raw const state).cast(), size) };
}

/// What we were told.
#[derive(Default)]
struct Told {
    stop: AtomicBool,
    /// How many Ultra Balls the game should have been given.
    earned: AtomicU16,
}

/// Until the input ends.
fn listen(input: &mut impl Read, to: &Told) {
    let mut earned = [0; 2];
    while input.read_exact(&mut earned).is_ok() {
        to.earned.store(u16::from_le_bytes(earned), Ordering::Relaxed);
    }
    to.stop.store(true, Ordering::Relaxed);
}

fn play(files: &Path, folder: &Path, told: &Told) -> Result<(), String> {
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
    let mut part = Vec::new();
    let mut due = Instant::now();
    while !told.stop.load(Ordering::Relaxed) {
        engine.run(FRAMES);
        engine.picture(&mut now.1);
        let status = look(engine.memory(), &mut at, &mut now.0, told.earned.load(Ordering::Relaxed));
        if let Some(status) = status
            && saved.replace(status.saves).is_some_and(|before| before != status.saves)
        {
            saves.save(engine.save()).map_err(|e| format!("the game cannot be saved: {e}"))?;
        }
        let changed = Area::between(&before.1, &now.1);
        if now.0 != before.0 || !changed.is_empty() {
            part.clear();
            changed.lines().for_each(|line| part.extend_from_slice(&now.1[line]));
            if say(&[&[FRAME], &now.0, &changed.bytes(), &part]).is_err() {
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

/// Copies the status to `to`, zeros without one, and tells the game what it has earned. The status is always at the same
/// place once the game has made it.
fn look(memory: &mut [u8], at: &mut Option<usize>, to: &mut [u8; SIZE], earned: u16) -> Option<Status> {
    let read = |at: usize| Status::parse(memory.get(at..at + SIZE)?);
    let found = at.and_then(read).or_else(|| {
        *at = Status::find(memory);
        at.and_then(read)
    });
    match at.and_then(|at| memory.get_mut(at..at + SIZE)) {
        Some(bytes) if found.is_some() => {
            bytes[EARNED..EARNED + 2].copy_from_slice(&earned.to_le_bytes());
            to.copy_from_slice(bytes);
        }
        _ => to.fill(0),
    }
    found
}

/// Fails when nobody listens any more.
fn say(parts: &[&[u8]]) -> std::io::Result<()> {
    let mut out = std::io::stdout().lock();
    parts.iter().try_for_each(|part| out.write_all(part))?;
    out.flush()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::status::tests::example;

    #[test]
    fn hears_what_was_earned() {
        let told = Told::default();
        listen(&mut [3, 0, 44, 1, 9].as_slice(), &told);
        assert_eq!(told.earned.load(Ordering::Relaxed), 300, "the last whole number");
        assert!(told.stop.load(Ordering::Relaxed));
    }

    #[test]
    fn tells_the_game_what_was_earned() {
        let mut memory = vec![0; 1024];
        let (mut at, mut seen) = (None, [1; SIZE]);
        assert_eq!(look(&mut memory, &mut at, &mut seen, 300), None);
        assert_eq!((seen, memory.iter().any(|b| *b != 0)), ([0; SIZE], false));
        memory[516..516 + SIZE].copy_from_slice(&example());
        assert!(look(&mut memory, &mut at, &mut seen, 300).is_some());
        let mut expected = example();
        expected[EARNED..].copy_from_slice(&300u16.to_le_bytes());
        assert_eq!((at, seen), (Some(516), expected));
        assert_eq!(memory[516..516 + SIZE], expected);
        assert!(memory[516 + SIZE..].iter().all(|b| *b == 0));
    }
}
