//! Controls the real Soloist: joins the one that runs, or starts one. **It really plays.**
//!
//! `soloist <path of soloist.exe> [play] [pause] [next] [previous] [here] [seek:<seconds>] [jump:<place in the queue>]
//! [volume:<0 to 100>] [wait:<seconds>] …` does one after the other, with 2 seconds for each.
//!
//! Prints numbers and what state it is in, never what is playing.

use cc_soloist::{Command, Settings, Soloist, State, now_ms};
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::sync::{Arc, Mutex};
use std::thread::sleep;
use std::time::Duration;

fn main() -> std::io::Result<()> {
    let mut args = std::env::args().skip(1);
    let Some(path) = args.next() else {
        println!("soloist <path of soloist.exe> [command] …");
        return Ok(());
    };
    let state = Arc::new(Mutex::new(State::default()));
    let newest = state.clone();
    let soloist = Soloist::start(Settings::new(&path), Arc::new(move |s| *newest.lock().unwrap() = s))?;
    sleep(Duration::from_secs(3));
    report("connected", &state.lock().unwrap());
    for arg in args {
        let (name, number) = arg.split_once(':').unwrap_or((&arg, "0"));
        let number: u64 = number.parse().unwrap_or(0);
        let command = match name {
            "play" => Command::Play,
            "pause" => Command::Pause,
            "next" => Command::Next,
            "previous" => Command::Previous,
            "here" => Command::Activate,
            "seek" => Command::Seek(number * 1000),
            "volume" => Command::Volume(number.min(100) as u8),
            "jump" => match state.lock().unwrap().playback.queue.get(number as usize) {
                Some(track) => Command::SkipTo { index: number as usize, id: track.queue_id.clone() },
                None => {
                    println!("{arg}: the queue is shorter");
                    continue;
                }
            },
            "wait" => {
                sleep(Duration::from_secs(number));
                report(&arg, &state.lock().unwrap());
                continue;
            }
            _ => {
                println!("no such command: {arg}");
                continue;
            }
        };
        soloist.send(command);
        sleep(Duration::from_secs(2));
        report(&arg, &state.lock().unwrap());
    }
    Ok(())
}

fn report(what: &str, state: &State) {
    let p = &state.playback;
    // Enough to see that it is another one.
    let mut track = DefaultHasher::new();
    p.track.uri.hash(&mut track);
    println!(
        "{what:<12} {:?}, signed in {}, here {}, {:?}, track {:04x} at {} of {} s, {} in the queue, volume {}, cover {}, \
         jumping {}, error {:?}",
        state.link,
        p.logged_in,
        p.is_active,
        p.status,
        if p.track.uri.is_empty() { 0 } else { track.finish() as u16 },
        p.position_at(now_ms()) / 1000,
        p.track.duration_ms / 1000,
        p.queue.len(),
        p.volume,
        state.cover.is_some(),
        state.jumping,
        state.error,
    );
}
