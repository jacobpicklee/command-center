//! Tries the updating against the real server, in a release build. Needs an account that is signed in.
//!
//! `fetch <account>`                     compares the installed game with the server's list. Changes nothing
//! `fetch <account> <folder>`            installs the game below another folder, or repairs it there
//! `fetch <account> <folder> <seconds>`  stops after that long, so that the next run has to go on
//!
//! Prints counts, sizes and times.

use cc_play::{Error, GAMES, Progress, check, status, update};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::SeqCst};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};
use windows::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX};
use windows::Win32::System::Threading::GetCurrentProcess;

fn main() -> cc_play::Result<()> {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let account = arguments.first().expect("the name of an account");
    if let Some(folder) = arguments.get(1) {
        assert!(Path::new(folder).is_absolute(), "a full path");
        // The game's folder and what we remember about it are both below this one.
        unsafe { std::env::set_var("LOCALAPPDATA", folder) };
    }
    let seconds = arguments.get(2).map(|s| s.parse().expect("a number of seconds"));
    let game = GAMES[0];
    println!("{:?}", status(game)?);

    let (begin, before, most) = (Instant::now(), memory(), Arc::new(AtomicU64::new(0)));
    let peak = most.clone();
    let told = Arc::new(AtomicU64::new(0));
    let progress: cc_base::Callback<Progress> = Arc::new(move |progress| {
        peak.fetch_max(memory(), SeqCst);
        let second = begin.elapsed().as_secs();
        if told.swap(second, SeqCst) != second || progress == Progress::Installing {
            println!("{second:3} s {progress:?}");
        }
    });
    let stop = Arc::new(AtomicBool::new(false));
    let (done, finished) = mpsc::channel::<()>();
    let late = stop.clone();
    let timer = seconds.map(|seconds| {
        std::thread::spawn(move || {
            let _ = finished.recv_timeout(Duration::from_secs(seconds));
            late.store(true, SeqCst);
        })
    });

    let found = check(game, account, &stop, &progress)?;
    let mb = |bytes: u64| bytes as f32 / 1048576.0;
    let (outdated, bytes) = (found.outdated.len(), mb(found.bytes));
    println!("{} files, {outdated} to fetch, {bytes:.1} MB, {:.1?}", found.files, begin.elapsed());
    found.outdated.iter().take(10).for_each(|file| println!("  {}", file.path));
    if arguments.len() > 1 {
        let asked = Instant::now();
        match update(game, &found, &stop, &progress) {
            Err(Error::Stopped) => println!("stopped"),
            other => other?,
        }
        println!("{:.1?}", asked.elapsed());
    }
    drop(done);
    let _ = timer.map(|timer| timer.join());
    println!(
        "memory: {:.1} MB before, {:.1} MB at most, {:.1} MB after",
        mb(before),
        mb(most.load(SeqCst)),
        mb(memory())
    );
    Ok(())
}

/// Private bytes.
fn memory() -> u64 {
    let mut m = PROCESS_MEMORY_COUNTERS_EX::default();
    let size = size_of_val(&m) as u32;
    let _ = unsafe { GetProcessMemoryInfo(GetCurrentProcess(), (&raw mut m).cast(), size) };
    m.PrivateUsage as u64
}
