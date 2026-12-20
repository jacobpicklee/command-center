//! Runs only this module, holding the desktop lock.
//!
//! `live [seconds] [path]`  for trying it by hand, with the real Soloist; the path of `soloist.exe` if not on PATH.
//!                          Opens the player once
//! `live test`              against a silent media session of our own, without Soloist. Nothing else may be playing
//! `live memory`            opens the player 100 times, then loads and unloads the module 20 times, without Soloist
//!
//! Prints counts, sizes and times, never what is playing.

mod support;

use cc_core::{Action, App, Ctx, Event, Module, ModuleDef, Part, Playing, Poster, Result, State, System};
use cc_soloist::Settings;
use std::sync::atomic::{AtomicU32, Ordering::SeqCst};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex};
use std::thread::sleep;
use std::time::{Duration, Instant};
use support::*;
use windows::Foundation::TypedEventHandler;
use windows::Media::Playback::MediaPlayer;
use windows::Media::{MediaPlaybackStatus, MediaPlaybackType, SystemMediaTransportControls};

const ARTIST: &str = "cc-music test";

/// The last broadcast.
static PLAYING: Mutex<Option<Playing>> = Mutex::new(None);
static POSTER: Mutex<Option<Poster>> = Mutex::new(None);

const REMOTE: ModuleDef = ModuleDef {
    id: "remote",
    name: "Remote",
    about: "",
    listed: false,
    parts: &[Part { name: "remote", load: Remote::load }],
};
const MUSIC: ModuleDef = ModuleDef { id: "music", name: "Music", about: "", listed: true, parts: &[] };
static REAL: &[ModuleDef] = &[REMOTE, ModuleDef { parts: &[Part { name: "music", load: cc_music::load }], ..MUSIC }];
static APART: &[ModuleDef] =
    &[REMOTE, ModuleDef { parts: &[Part { name: "music", load: |ctx| cc_music::load_with(ctx, apart) }], ..MUSIC }];

/// Finds no Soloist, not even one that is running.
fn apart(_: &str) -> Settings {
    let folder = std::env::temp_dir().join(format!("cc-music-live-{}", std::process::id()));
    Settings {
        executable: "there-is-no-such-soloist.exe".into(),
        volume_file: folder.join("volume.txt"),
        data_dir: folder,
        device: "cc-music test".into(),
    }
}

fn main() -> Result<()> {
    let mode = std::env::args().nth(1).unwrap_or_default();
    let _lock = DesktopLock::take();
    let path = std::env::temp_dir().join(format!("cc-music-live-{}.toml", std::process::id()));
    let soloist = std::env::args().nth(2).unwrap_or_else(|| "soloist.exe".into());
    let hotkeys = "[hotkeys]\noverlay = \"Ctrl+Alt+Shift+F23\"\nlauncher = \"Ctrl+Alt+Shift+F24\"\n";
    std::fs::write(&path, format!("{hotkeys}[music]\nsoloist = '{soloist}'\n"))?;
    let modules = if matches!(mode.as_str(), "test" | "memory") { APART } else { REAL };
    let app = App::with_config(modules, |_| {}, path.clone())?;
    let script = std::thread::spawn(move || {
        let result = std::panic::catch_unwind(|| match mode.as_str() {
            "test" => test().expect("a media session of our own"),
            "memory" => memory(),
            seconds => {
                sleep(Duration::from_secs(2));
                println!("closed: {}", usage());
                call(Cmd::Act(Action::Player));
                println!("open:   {}", usage());
                sleep(Duration::from_secs(seconds.parse().unwrap_or(30).min(50)));
                println!("end:    {}", usage());
            }
        });
        println!("{}", if result.is_ok() { "done" } else { "FAILED" });
        call(Cmd::Music(false));
        call(Cmd::Quit);
    });
    app.run();
    let _ = script.join();
    println!("after unloading, nothing plays: {}", PLAYING.lock().unwrap().is_none());
    let _ = std::fs::remove_dir_all(apart("").data_dir);
    let _ = std::fs::remove_file(path);
    Ok(())
}

fn test() -> Result<()> {
    let pressed = Arc::new(AtomicU32::new(0));
    let player = MediaPlayer::new()?;
    player.CommandManager()?.SetIsEnabled(false)?;
    let controls = player.SystemMediaTransportControls()?;
    controls.SetIsEnabled(true)?;
    controls.SetIsPlayEnabled(true)?;
    controls.SetIsPauseEnabled(true)?;
    controls.SetIsNextEnabled(true)?;
    let count = pressed.clone();
    controls.ButtonPressed(&TypedEventHandler::new(move |_, _| {
        count.fetch_add(1, SeqCst);
        Ok(())
    }))?;
    name(&controls, "First song")?;
    controls.SetPlaybackStatus(MediaPlaybackStatus::Playing)?;
    sleep(Duration::from_secs(2));

    let ours = || PLAYING.lock().unwrap().clone().filter(|p| p.artist == ARTIST);
    if ours().is_none() {
        println!("another program is the current one; nothing tested");
        return player.Close();
    }
    until("the title is broadcast", 2.0, || ours().is_some_and(|p| p.title == "First song" && p.playing));
    name(&controls, "Second song")?;
    until("the next title", 3.0, || ours().is_some_and(|p| p.title == "Second song"));

    call(Cmd::Act(Action::PlayPause));
    until("pausing reaches the player", 2.0, || pressed.load(SeqCst) == 1);
    controls.SetPlaybackStatus(MediaPlaybackStatus::Paused)?;
    until("paused is broadcast", 2.0, || ours().is_some_and(|p| !p.playing));

    println!("opened in {:.1?}", call(Cmd::Act(Action::Player)));
    until("the player is there", 2.0, || panels().len() == 1);
    let window = panels()[0];
    // Where the button for the next track is, at any scale.
    let (w, h) = size(window);
    let scale = w as f32 / cc_music::player::WIDTH;
    click(window, w as f32 / 2.0 + 60.0 * scale, h as f32 - 38.0 * scale);
    until("next reaches the player", 2.0, || pressed.load(SeqCst) == 2);
    escape(window);
    until("Esc closes it", 2.0, || panels().is_empty());
    for _ in 0..2 {
        call(Cmd::Act(Action::Player));
    }
    until("the same action opens and closes it", 2.0, || panels().is_empty());

    player.Close()?;
    until("nothing plays after closing", 4.0, || ours().is_none());
    Ok(())
}

fn name(controls: &SystemMediaTransportControls, title: &str) -> Result<()> {
    let display = controls.DisplayUpdater()?;
    display.SetType(MediaPlaybackType::Music)?;
    let music = display.MusicProperties()?;
    music.SetTitle(&title.into())?;
    music.SetArtist(&ARTIST.into())?;
    display.Update()
}

fn memory() {
    sleep(Duration::from_secs(2));
    println!("start:     {}", usage());
    for round in 1..=4 {
        for _ in 0..50 {
            call(Cmd::Act(Action::Player));
        }
        println!("opened {:3}: {}", round * 25, usage());
    }
    for round in 1..=4 {
        for _ in 0..5 {
            call(Cmd::Music(false));
            call(Cmd::Music(true));
        }
        println!("loaded {:3}: {}", round * 5, usage());
    }
}

enum Cmd {
    Act(Action),
    Music(bool),
    Ping(Sender<State>),
    Quit,
}

/// Carries out on the UI thread what the script asks for.
struct Remote(Ctx);

impl Remote {
    fn load(ctx: &Ctx) -> Result<Box<dyn Module>> {
        *POSTER.lock().unwrap() = Some(ctx.poster());
        Ok(Box::new(Remote(ctx.clone())))
    }
}

impl Module for Remote {
    fn event(&mut self, event: Event) {
        match event {
            Event::System(System::Playing(playing)) => *PLAYING.lock().unwrap() = playing,
            Event::Message(m) => match *m.downcast::<Cmd>().unwrap() {
                Cmd::Act(action) => self.0.act(action),
                Cmd::Music(on) => self.0.set_module("music", on),
                Cmd::Ping(answer) => drop(answer.send(self.0.modules()[0].state.clone())),
                Cmd::Quit => self.0.quit(),
            },
            _ => {}
        }
    }
}

/// Waits until it is done, and returns how long the UI thread took.
fn call(cmd: Cmd) -> Duration {
    let poster = loop {
        if let Some(poster) = POSTER.lock().unwrap().clone() {
            break poster;
        }
        sleep(Duration::from_millis(10));
    };
    let begin = Instant::now();
    let quit = matches!(cmd, Cmd::Quit);
    poster.send(cmd);
    if !quit {
        // What a module asks for is carried out right after its event, so before the next message.
        let (tx, rx) = channel();
        poster.send(Cmd::Ping(tx));
        let state = rx.recv_timeout(Duration::from_secs(10)).expect("the UI thread answers");
        assert!(!matches!(state, State::Failed(_)), "{state:?}");
    }
    begin.elapsed()
}

fn until(what: &str, seconds: f32, done: impl Fn() -> bool) {
    let begin = Instant::now();
    while !done() {
        assert!(begin.elapsed().as_secs_f32() < seconds, "timed out: {what}");
        sleep(Duration::from_millis(5));
    }
    println!("ok: {what} ({:.0?})", begin.elapsed());
}
