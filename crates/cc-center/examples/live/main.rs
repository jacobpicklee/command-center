//! Runs only this module, holding the desktop lock.
//!
//! `live [seconds]`  for trying it by hand: Win+N, Win+A
//! `live test`       keys, clicks and toasts of our own; notifications of other programs are left out
//! `live steps X`   one letter each: (l)oad, (u)nload, (n)otifications, (q)uick settings, (s)tock panels, (w)ait 1 s
//! `live memory`     opens each page 50 times, then loads and unloads 50 times
//! `live leaks`      the same in batches: a real leak grows with every batch
//!
//! Prints counts, sizes and times, never what a notification says.

mod support;
mod toasts;

use cc_core::{Action, App, Ctx, Event, Module, ModuleDef, Part, Poster, Result, State, System};
use cc_notify::dnd;
use cc_sys::audio::Audio;
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering::SeqCst};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex};
use std::thread::sleep;
use std::time::{Duration, Instant};
use support::*;
use toasts::{AUMID, TestApp};

/// What was last broadcast. -1 is `None`, -2 is nothing yet.
static UNREAD: AtomicI64 = AtomicI64::new(-2);
static FELL_BACK: AtomicBool = AtomicBool::new(false);
static POSTER: Mutex<Option<Poster>> = Mutex::new(None);

const REMOTE: ModuleDef = ModuleDef {
    id: "remote",
    name: "Remote",
    about: "",
    listed: false,
    parts: &[Part { name: "remote", load: Remote::load }],
};
const CENTER: ModuleDef = ModuleDef { id: "center", name: "Center", about: "", listed: true, parts: &[] };
static REAL: &[ModuleDef] = &[REMOTE, ModuleDef { parts: &[Part { name: "center", load: cc_center::load }], ..CENTER }];
static OWN_ONLY: &[ModuleDef] = &[
    REMOTE,
    ModuleDef { parts: &[Part { name: "center", load: |ctx| cc_center::load_only(ctx, Some(AUMID)) }], ..CENTER },
];

fn main() -> Result<()> {
    let mode = std::env::args().nth(1).unwrap_or_default();
    let _lock = DesktopLock::take();
    let path = std::env::temp_dir().join(format!("cc-center-live-{}.toml", std::process::id()));
    let hotkeys = "[hotkeys]\noverlay = \"Ctrl+Alt+Shift+F23\"\nlauncher = \"Ctrl+Alt+Shift+F24\"\n";
    let center = !matches!(mode.as_str(), "test" | "memory" | "steps" | "leaks");
    let _ = std::fs::write(&path, format!("{hotkeys}[modules]\ncenter = {center}\n"));
    let app = App::with_config(
        if mode == "test" { OWN_ONLY } else { REAL },
        |_| FELL_BACK.store(true, SeqCst),
        path.clone(),
    )?;
    let script = std::thread::spawn(move || {
        let result = std::panic::catch_unwind(|| match mode.as_str() {
            "test" => test(),
            "memory" => memory(),
            "steps" => steps(),
            "leaks" => leaks(),
            seconds => {
                sleep(Duration::from_secs(1));
                println!("idle: {}, unread {}", usage(), UNREAD.load(SeqCst));
                sleep(Duration::from_secs(seconds.parse().unwrap_or(30)).min(Duration::from_secs(55)));
            }
        });
        println!("{}", if result.is_ok() { "done" } else { "FAILED" });
        call(Cmd::Quit);
    });
    app.run();
    let _ = script.join();
    let _ = std::fs::remove_file(path);
    Ok(())
}

enum Cmd {
    Act(Action),
    Center(bool),
    /// As when the top bar is loaded later.
    ModulesChanged,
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
            Event::System(System::Unread(n)) => UNREAD.store(n.map_or(-1, i64::from), SeqCst),
            Event::Message(m) => match *m.downcast::<Cmd>().unwrap() {
                Cmd::Act(action) => self.0.act(action),
                Cmd::Center(on) => self.0.set_module("center", on),
                Cmd::ModulesChanged => self.0.broadcast(System::ModulesChanged),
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
        rx.recv_timeout(Duration::from_secs(10)).expect("the UI thread answers");
    }
    begin.elapsed()
}

fn center_state() -> State {
    let (tx, rx) = channel();
    POSTER.lock().unwrap().as_ref().unwrap().send(Cmd::Ping(tx));
    rx.recv_timeout(Duration::from_secs(10)).expect("the UI thread answers")
}

fn until(what: &str, seconds: f32, done: impl Fn() -> bool) {
    let begin = Instant::now();
    while !done() {
        assert!(begin.elapsed().as_secs_f32() < seconds, "timed out: {what}");
        sleep(Duration::from_millis(5));
    }
    println!("ok: {what} ({:.0?})", begin.elapsed());
}

fn unread(n: i64) -> impl Fn() -> bool {
    move || UNREAD.load(SeqCst) == n
}

fn test() {
    let before = foreground();
    let clicks = Arc::new(Mutex::new(Vec::new()));
    let app = TestApp::register(clicks.clone()).unwrap();
    println!("stock before: {}", stock_panels());

    call(Cmd::Center(true));
    assert_eq!(center_state(), State::On);
    until("own list arrives", 10.0, unread(0));
    app.show("launch='one'", "<text>Robin</text><text>Are we still on for tonight?</text>").unwrap();
    app.show("launch='two'", "<text>Finished</text>").unwrap();
    app.show("launch='three'", "<text>Third</text><text>a\nb</text><text placement='attribution'>via test</text>")
        .unwrap();
    until("three toasts are counted", 10.0, unread(3));
    UNREAD.store(-2, SeqCst);
    call(Cmd::ModulesChanged);
    until("a bar loaded later is told too", 0.5, unread(3));

    press(VK_N);
    until("Win+N opens", 1.0, || panels().len() == 1);
    let panel = panels()[0];
    until("it has the keyboard", 1.0, || foreground() == panel);
    let size = rect(panel);
    println!("    at {},{}, {} x {}", size.x, size.y, size.w, size.h);
    sleep(Duration::from_millis(200));
    save_screen(panel, "cc-center-live-inbox.png");

    // The newest card is the first: below the header (14 + 40) and its group's name (30).
    let first = (84 + 17) as f32;
    click(panel, 347.0, first);
    until("the close button is counted at once", 0.3, unread(2));
    until("and Windows removed it", 5.0, || app.count() == 2);
    sleep(Duration::from_millis(1500));
    assert_eq!((UNREAD.load(SeqCst), panels().len()), (2, 1), "it does not come back");
    click(panel, 150.0, first);
    until("clicking a card closes the panel", 5.0, || panels().is_empty());
    assert_eq!(*clicks.lock().unwrap(), ["two"], "its app got the click");
    until("and the notification", 5.0, unread(1));

    call(Cmd::Act(Action::Notifications));
    assert_eq!(panels().len(), 1);
    press(VK_A);
    until("Win+A switches", 1.0, || panels().first().is_some_and(|&p| rect(p).h != size.h) && panels().len() == 1);
    for _ in 0..10 {
        press(VK_N);
        sleep(Duration::from_millis(80));
        press(VK_A);
        sleep(Duration::from_millis(80));
        assert_eq!(panels().len(), 1, "switching keeps exactly one panel");
        assert_eq!(panels()[0], foreground(), "with the keyboard");
    }
    println!("ok: switched 20 times");
    volume_test();
    press(VK_A);
    until("Win+A closes", 1.0, || panels().is_empty());
    for round in 0..10 {
        let before = foreground();
        press(if round % 2 == 0 { VK_N } else { VK_A });
        until("opens", 1.0, || panels().first().is_some_and(|&p| p == foreground()));
        press(if round % 2 == 0 { VK_N } else { VK_A });
        until("closes", 1.0, || panels().is_empty());
        sleep(Duration::from_millis(100));
        let after = foreground();
        // 0 while Windows is between two windows.
        assert!(before == 0 || before == after, "{} had the keyboard, {} got it", program(before), program(after));
    }
    press(VK_N);
    until("Win+N opens", 1.0, || panels().len() == 1);
    key(panels()[0], VK_ESCAPE);
    until("Esc closes", 1.0, || panels().is_empty());

    call(Cmd::Act(Action::Notifications));
    click(panels()[0], 326.0, 34.0);
    until("Clear all", 5.0, || UNREAD.load(SeqCst) == 0 && app.count() == 0);
    activate(before);
    until("another window closes it", 1.0, || panels().is_empty());

    settings_test();
    dnd_test();

    call(Cmd::Act(Action::QuickSettings));
    call(Cmd::Center(false));
    assert!(panels().is_empty() && unread(-1)(), "unloaded while open");
    assert!(!FELL_BACK.load(SeqCst));
    println!("stock after: {}", stock_panels());
    activate(before);
}

/// At most 2% away from where it was, and for less than a second.
fn volume_test() {
    let audio = Audio::start(Arc::new(|_| {})).unwrap();
    until("sound answers", 2.0, || !audio.state().devices.is_empty());
    let original = audio.state();
    if original.muted || !(0.05..0.95).contains(&original.volume) {
        return println!("--: volume not tested, as it is muted or near an end");
    }
    let reached = |v: f32| (audio.state().volume - v).abs() < 0.004;
    let percent = (original.volume * 100.0).round() / 100.0;
    let (panel, track) = (panels()[0], (60.0, 252.0));
    let at = |v: f32| track.0 + track.1 * v;
    drag(panel, (at(percent), 208.0), (at(percent + 0.01), 208.0));
    until("dragging the slider sets the volume", 1.0, || {
        (audio.state().volume - percent).abs() < 0.02 && audio.state() != original
    });
    let now = audio.state().volume;
    key(panel, if now > original.volume { VK_LEFT } else { VK_RIGHT });
    let step = if now > original.volume { -0.02 } else { 0.02 };
    until("so do the arrow keys", 1.0, || reached((now * 100.0).round() / 100.0 + step));
    audio.set_volume(original.volume);
    until("put back", 1.0, || (audio.state().volume - original.volume).abs() < 0.001);
    sleep(Duration::from_millis(500));
    assert!((audio.state().volume - original.volume).abs() < 0.001, "and it stays");
}

fn settings_test() {
    if settings_window().is_some() {
        return println!("--: Settings is already open, so not tested");
    }
    call(Cmd::Act(Action::QuickSettings));
    click(panels()[0], 280.0, 148.0);
    until("the Settings tile opens Settings in front", 8.0, || settings_window().is_some_and(|w| w == foreground()));
    until("and closes the panel", 2.0, || panels().is_empty());
    sleep(Duration::from_millis(500));
    if let Some(window) = settings_window() {
        close_window(window);
    }
    until("Settings closed again", 3.0, || settings_window().is_none());
}

fn dnd_test() {
    if dnd::get() != Some(false) {
        return println!("--: do not disturb is on or unknown, so not tested");
    }
    call(Cmd::Act(Action::QuickSettings));
    let panel = panels()[0];
    click(panel, 280.0, 82.0);
    let on = std::panic::catch_unwind(|| until("do not disturb on", 3.0, || dnd::get() == Some(true)));
    sleep(Duration::from_millis(300));
    click(panel, 280.0, 82.0);
    let off = std::panic::catch_unwind(|| until("and off", 3.0, || dnd::get() == Some(false)));
    if off.is_err() {
        let _ = dnd::set(false);
        sleep(Duration::from_secs(1));
    }
    assert!(on.is_ok() && off.is_ok());
    call(Cmd::Act(Action::QuickSettings));
}

/// Prints what each step leaves behind.
fn steps() {
    for step in std::env::args().nth(2).unwrap_or_default().chars() {
        match step {
            'l' => drop(call(Cmd::Center(true))),
            'u' => drop(call(Cmd::Center(false))),
            'n' => drop(call(Cmd::Act(Action::Notifications))),
            'q' => drop(call(Cmd::Act(Action::QuickSettings))),
            's' => println!("{}", stock_panels()),
            _ => sleep(Duration::from_secs(1)),
        }
        sleep(Duration::from_millis(300));
        println!("{step}: {}", usage());
    }
}

fn leaks() {
    for batch in 1..=5 {
        for _ in 0..50 {
            call(Cmd::Center(true));
            sleep(Duration::from_millis(50));
            call(Cmd::Center(false));
        }
        sleep(Duration::from_millis(1500));
        println!("loaded {:>3} times: {}", batch * 50, usage());
    }
    call(Cmd::Center(true));
    sleep(Duration::from_secs(2));
    for batch in 1..=5 {
        for i in 0..50 {
            call(Cmd::Act(if i % 2 == 0 { Action::QuickSettings } else { Action::Notifications }));
            sleep(Duration::from_millis(60));
        }
        if !panels().is_empty() {
            call(Cmd::Act(Action::Notifications));
        }
        sleep(Duration::from_millis(1500));
        println!("opened {:>3} times: {}", batch * 50, usage());
    }
}

fn memory() {
    let before = foreground();
    println!("nothing loaded:         {}", usage());
    call(Cmd::Center(true));
    until("list arrives", 10.0, || UNREAD.load(SeqCst) != -2);
    sleep(Duration::from_secs(2));
    println!("loaded, {:>3} notes:      {}", UNREAD.load(SeqCst), usage());
    for action in [Action::Notifications, Action::QuickSettings] {
        let (mut opening, mut closing) = (Vec::new(), Vec::new());
        for round in 0..50 {
            opening.push(call(Cmd::Act(action)));
            // Long enough for the services to answer in some rounds and not in others.
            sleep(Duration::from_millis(if round % 5 == 0 { 250 } else { 40 }));
            if round == 45 {
                println!("{action:?} open: {}", usage());
            }
            if !panels().is_empty() {
                closing.push(call(Cmd::Act(action)));
            }
        }
        let show = |mut t: Vec<Duration>| {
            let first = t[0];
            t.sort();
            format!("first {first:.1?}, median {:.1?}, worst {:.1?}", t[t.len() / 2], t[t.len() - 1])
        };
        println!("  opening: {}\n  closing: {}", show(opening), show(closing));
        sleep(Duration::from_millis(1500));
        println!("{action:?} 50 times: {}", usage());
    }
    for round in 1..=50 {
        call(Cmd::Center(false));
        call(Cmd::Center(true));
        if round % 10 == 0 {
            let page = if round % 20 == 0 { Action::QuickSettings } else { Action::Notifications };
            call(Cmd::Act(page));
            sleep(Duration::from_millis(100));
            if !panels().is_empty() {
                call(Cmd::Act(page));
            }
        }
        sleep(Duration::from_millis(60));
        if round % 25 == 0 {
            sleep(Duration::from_millis(1500));
            println!("loaded {round} times:       {}", usage());
        }
    }
    assert_eq!(center_state(), State::On);
    call(Cmd::Center(false));
    sleep(Duration::from_millis(2500));
    println!("unloaded:               {}", usage());
    println!("stock after: {}", stock_panels());
    activate(before);
}
