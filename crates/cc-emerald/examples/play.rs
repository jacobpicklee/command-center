//! Plays without a window, and prints what happens and what it costs: `cargo run --release -p cc-emerald --example play`
//!
//! `play [seconds] [folder]`
//!
//! The emulator and the game come from `vendor\emerald`. The save goes into a folder of its own, in the temporary one
//! unless another is given, so the real one is safe. Run it twice with the same folder: it goes on where it was, and has
//! the same three Ultra Balls from here.

use cc_emerald::{HELPER, Player, helper};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::sync::mpsc::{RecvTimeoutError, channel};
use std::time::{Duration, Instant};

const FOLDER: &str = "CC_EMERALD_EXAMPLE";

fn main() -> std::io::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let files = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../vendor/emerald");
    if args.first().is_some_and(|arg| arg == HELPER) {
        let folder = std::env::var_os(FOLDER).map(PathBuf::from).unwrap_or_default();
        std::process::exit(helper::run(&files, &folder));
    }
    let seconds = args.first().and_then(|s| s.parse().ok()).unwrap_or(20);
    let folder = args.get(1).map_or_else(|| std::env::temp_dir().join("cc-emerald-example"), PathBuf::from);
    // The helper gets our environment, and nothing else runs here yet.
    unsafe { std::env::set_var(FOLDER, &folder) };

    let started = Instant::now();
    let (sender, news) = channel();
    let player = Player::start(&std::env::current_exe()?, Arc::new(move |()| _ = sender.send(())))?;
    player.earned(3);
    let (mut frames, mut before) = (0u32, None);
    while started.elapsed() < Duration::from_secs(seconds) {
        match news.recv_timeout(Duration::from_millis(100)) {
            Ok(()) => {}
            Err(RecvTimeoutError::Timeout) => continue,
            Err(RecvTimeoutError::Disconnected) => break,
        }
        if let Some(why) = player.ended() {
            println!("ended: {why}");
            break;
        }
        let Some(frame) = player.take() else { continue };
        frames += 1;
        let now = frame.status.map(|s| (s.doing, s.name, s.level, s.hp, s.place, s.foe, s.ultra_balls, s.given));
        if now != before || frames == 1 {
            println!("{:6.2}s  {now:?}", started.elapsed().as_secs_f32());
            before = now;
        }
    }
    println!("{frames} pictures");
    let cost = format!(
        "Get-CimInstance Win32_Process -Filter 'ParentProcessId={}' | Where-Object Name -ne pwsh.exe | \
         ForEach-Object {{ $p = Get-Process -Id $_.ProcessId; '{{0:n1}} MB private, {{1:n2}} s of processor time, {{2}} threads' -f \
         ($p.PrivateMemorySize64/1MB), $p.CPU, $p.Threads.Count }}",
        std::process::id()
    );
    let _ = Command::new("pwsh").args(["-NoProfile", "-Command", &cost]).status();
    let ending = Instant::now();
    drop(player);
    while news.recv_timeout(Duration::from_secs(8)).is_ok() {}
    println!("it ended {} ms after it was told to", ending.elapsed().as_millis());
    for file in std::fs::read_dir(&folder)?.flatten() {
        println!("{}: {} bytes", file.file_name().display(), file.metadata()?.len());
    }
    Ok(())
}
