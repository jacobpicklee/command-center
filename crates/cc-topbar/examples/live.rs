//! Runs only the top bar, with a config file of its own. Hold the desktop lock.
//!
//! `live idle <seconds>`   memory, CPU time and redraws while nothing happens
//! `live cycles <count>`   the same after loading and unloading that often
//! `live steps`            drives every item of the bar with posted clicks, shows the pill of a test song,
//!                         and opens a fullscreen window
//! `live tray <exe>`       hovers and clicks one tray icon with the real mouse. `<exe>` is a copy of this
//!                         program whose name sorts last, so its icon is the rightmost one
//! `live icon`             what that copy runs
//!
//! Put `tray` behind any of the first three to have the tray as well.
//! Without it, the tray service fails to start, as it would if another one were running in the process.
//!
//! Pictures go to `target/shots/live-*.png`.

mod desktop;

use cc_core::{
    Action, App, Ctx, Event, Image, Module, ModuleDef, Part, Playing, Poster, PxRect, Result, System, monitors,
};
use cc_topbar::DRAWS;
use desktop::*;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
use std::time::Instant;
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::w;

static MODULES: &[ModuleDef] = &[
    ModuleDef {
        id: "bars",
        name: "Bars",
        about: "",
        listed: true,
        parts: &[Part { name: "top bar", load: cc_topbar::load }],
    },
    ModuleDef {
        id: "driver",
        name: "",
        about: "",
        listed: false,
        parts: &[Part { name: "driver", load: Driver::load }],
    },
];

/// What the script asks for that only the UI thread can do.
enum Do {
    Load(bool),
    Unread(u32),
    Playing(Option<Playing>),
    Mark,
    Quit,
}

struct Driver(Ctx);

impl Driver {
    fn load(ctx: &Ctx) -> Result<Box<dyn Module>> {
        let (poster, main) = (ctx.poster(), ctx.main_window().0 as isize);
        std::thread::spawn(move || {
            let args: Vec<String> = std::env::args().skip(1).collect();
            let number = || args.get(1).and_then(|a| a.parse().ok()).unwrap_or(10);
            match args.first().map(String::as_str) {
                Some("cycles") => cycles(&poster, number()),
                Some("steps") => steps(&poster, HWND(main as *mut _)),
                Some("tray") => tray(args.get(1).map(String::as_str).unwrap_or_default()),
                _ => idle(number()),
            }
            poster.send(Do::Quit);
        });
        Ok(Box::new(Driver(ctx.clone())))
    }
}

impl Module for Driver {
    fn event(&mut self, event: Event) {
        let Event::Message(m) = event else { return };
        match m.downcast::<Do>().map(|m| *m) {
            Ok(Do::Load(on)) => self.0.set_module("bars", on),
            Ok(Do::Unread(n)) => self.0.broadcast(System::Unread(Some(n))),
            Ok(Do::Playing(playing)) => self.0.broadcast(System::Playing(playing)),
            Ok(Do::Mark) => _ = LOADED.fetch_add(1, Relaxed),
            Ok(Do::Quit) => self.0.quit(),
            Err(_) => {}
        }
    }
}

static ASKED: AtomicU32 = AtomicU32::new(0);
/// Counts the marks the UI thread has reached.
static LOADED: AtomicU32 = AtomicU32::new(0);

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().collect();
    if args.get(1).is_some_and(|a| a == "icon") {
        return tray_app();
    }
    let before: Vec<PxRect> = monitors().iter().map(|m| m.work).collect();
    let with_tray = args.iter().skip(1).any(|a| a == "tray");
    if !with_tray {
        block_tray();
    }

    let path = std::env::temp_dir().join(format!("cc-topbar-live-{}.toml", std::process::id()));
    let _ = std::fs::write(&path, config());
    let asked = |action: Action| {
        ASKED.fetch_add(1, Relaxed);
        println!("asked for {action:?}");
    };
    App::with_config(MODULES, asked, path.clone())?.run();
    let _ = std::fs::remove_file(path);

    pause(500);
    let after: Vec<PxRect> = monitors().iter().map(|m| m.work).collect();
    println!("work areas {}", if before == after { "as before".into() } else { format!("{before:?} -> {after:?}") });
    Ok(())
}

/// The hidden icons of the real config, and shortcuts nobody uses.
fn config() -> String {
    let real = std::fs::read_to_string(cc_base::config_dir().join("config.toml")).unwrap_or_default();
    let hidden = real.split_once("hidden_tray_icons = [").and_then(|(_, rest)| rest.split_once(']'));
    let hidden = hidden.map_or("", |(list, _)| list);
    format!(
        "hidden_tray_icons = [{hidden}]\n[hotkeys]\noverlay = \"Ctrl+Alt+Shift+F23\"\nlauncher = \"Ctrl+Alt+Shift+F24\"\n"
    )
}

fn picture(name: &str, r: PxRect) {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/shots");
    let _ = std::fs::create_dir_all(&dir);
    capture(&dir.join(format!("live-{name}.png")), r);
}

/// The top of the monitor a bar is on.
fn top(bar: PxRect, height: i32) -> PxRect {
    PxRect { h: height, ..bar }
}

fn report(what: &str) -> Usage {
    let u = usage();
    println!(
        "{what}: {:.1} MB private, {:.0} ms CPU, {} handles, {} GDI, {} USER, {} redraws",
        u.private_kb as f64 / 1024.0,
        u.cpu_ms,
        u.handles,
        u.gdi,
        u.user,
        DRAWS.load(Relaxed)
    );
    u
}

fn idle(seconds: u64) {
    pause(5000);
    for (i, (_, r)) in bars().into_iter().enumerate() {
        picture(&format!("bar-{i}"), top(r, r.h + 8));
    }
    let start = report("settled");
    pause(seconds * 1000);
    let end = report(&format!("after {seconds} s more"));
    println!("CPU while idle: {:.1} ms in {seconds} s", end.cpu_ms - start.cpu_ms);
}

/// Waits until the UI thread has done everything sent before.
fn loaded(p: &Poster) {
    let seen = LOADED.load(Relaxed);
    p.send(Do::Mark);
    while LOADED.load(Relaxed) == seen {
        pause(5);
    }
}

fn cycles(p: &Poster, count: u64) {
    pause(1500);
    report("before");
    for i in 1..=count {
        p.send(Do::Load(false));
        p.send(Do::Load(true));
        p.send(Do::Playing(Some(song(true))));
        loaded(p);
        // The first draw and the icons.
        pause(120);
        if i % 10 == 0 {
            report(&format!("after {i}"));
        }
    }
    pause(2000);
    report("2 s later");
    p.send(Do::Load(false));
    pause(1000);
    report("unloaded");
}

/// Middles of the items on the right, from the right edge of the bar.
const BELL: i32 = 31;
const VOLUME: i32 = 61;
const NETWORK: i32 = 91;
const DISKS: i32 = 121;
/// The rightmost tray icon.
const LAST_ICON: i32 = 164;
const Y: i32 = 28;
/// On the cover of the pill, from the left edge of the bar.
const PILL: i32 = 28;

/// A made-up song with a plain cover.
fn song(playing: bool) -> Playing {
    let cover = Image { w: 64, h: 64, bgra: [90, 130, 230, 255].repeat(64 * 64) };
    Playing {
        title: "A test song with a title that goes on long enough to be cut off at the end".into(),
        artist: "A test band".into(),
        playing,
        cover: Some(Arc::new(cover)),
    }
}

fn steps(p: &Poster, main: HWND) {
    pause(1500);
    let all = bars();
    println!("{} bars at {:?}", all.len(), all.iter().map(|b| b.1).collect::<Vec<_>>());
    let primary = monitors()[0].rect;
    let Some(&(bar, r)) = all.iter().find(|b| b.1.x == primary.x) else { return };

    posted_click(bar, r.w / 2, Y);
    pause(150);
    picture("long-date", top(r, 60));
    posted_click(bar, r.w / 2, Y);

    let started = Instant::now();
    posted_click(bar, r.w - DISKS, Y);
    while windows_of("CommandCenterSurface").len() == all.len() && started.elapsed().as_secs() < 5 {
        pause(2);
    }
    println!("disk popup open after {:?}", started.elapsed());
    pause(200);
    picture("disks", PxRect { x: r.right() - 500, w: 500, ..top(r, 320) });
    posted_click(bar, r.w - DISKS, Y);
    pause(200);
    println!("popup closed by a second click: {}", windows_of("CommandCenterSurface").len() == all.len());

    posted_click(bar, r.w - NETWORK, Y);
    posted_click(bar, r.w - VOLUME, Y);
    posted_click(bar, r.w - BELL, Y);
    posted_click(bar, r.w / 4, Y); // outside the pills
    pause(200);
    println!("actions asked for: {} of 3", ASKED.load(Relaxed));

    p.send(Do::Unread(3));
    pause(100);
    picture("unread", PxRect { x: r.right() - 500, w: 500, ..top(r, 60) });
    p.send(Do::Unread(0));

    volume(bar, r);
    pill(p, bar, r);

    // News that should change nothing: not the bars, not the reserved space, and no redraw.
    let (work, draws) = (monitors().iter().map(|m| m.work).collect::<Vec<_>>(), DRAWS.load(Relaxed));
    let _ = unsafe { PostMessageW(Some(main), WM_TIMECHANGE, Default::default(), Default::default()) };
    let _ = unsafe { PostMessageW(Some(main), WM_DISPLAYCHANGE, Default::default(), Default::default()) };
    pause(300);
    println!("after display and time news: same bars {}, {} redraws", bars() == all, DRAWS.load(Relaxed) - draws);
    for (hwnd, _) in &all {
        let created = unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) };
        post(*hwnd, created, 0, 0, 0);
    }
    pause(1000);
    println!("after TaskbarCreated: same bars {}", bars() == all);
    for _ in 0..3 {
        let now: Vec<PxRect> = monitors().iter().map(|m| m.work).collect();
        println!("  same work areas {}: {now:?}", now == work);
        pause(700);
    }

    fullscreen(p);
}

/// The pill while a song plays, is paused and is gone, and its two clicks.
fn pill(p: &Poster, bar: HWND, r: PxRect) {
    let left = |name: &str| picture(name, PxRect { w: r.w / 2, ..top(r, 60) });
    p.send(Do::Playing(Some(song(true))));
    pause(150);
    left("playing");
    let before = ASKED.load(Relaxed);
    posted_click(bar, PILL, Y);
    posted_middle_click(bar, PILL, Y);
    pause(200);
    println!("player and play or pause asked for: {} of 2", ASKED.load(Relaxed) - before);

    p.send(Do::Playing(Some(song(false))));
    pause(150);
    left("paused");

    p.send(Do::Playing(None));
    pause(150);
    left("nothing-playing");
    let before = ASKED.load(Relaxed);
    posted_click(bar, PILL, Y);
    pause(200);
    println!("nothing to click where the pill was: {}", ASKED.load(Relaxed) == before);
}

/// One notch down and up again.
fn volume(bar: HWND, r: PxRect) {
    let audio = cc_sys::audio::Audio::start(std::sync::Arc::new(|_| {})).expect("audio");
    pause(500);
    let before = audio.state();
    if before.muted || before.volume < 0.03 {
        return println!("volume left alone: {} muted {}", before.volume, before.muted);
    }
    for (notch, name) in [(-120i32, "down"), (120, "up")] {
        post(bar, WM_MOUSEMOVE, 0, r.w - VOLUME, Y);
        post(bar, WM_MOUSEWHEEL, (notch as u16 as usize) << 16, r.x + r.w - VOLUME, Y);
        pause(60);
        picture(&format!("wheel-{name}"), PxRect { x: r.right() - 500, w: 500, ..top(r, 60) });
        pause(240);
        println!("wheel {name}: {:.3} -> {:.3}", before.volume, audio.state().volume);
    }
    let off = (audio.state().volume - before.volume).abs();
    if off > 0.0001 {
        audio.set_volume(before.volume);
        pause(200);
    }
    println!("volume back within {off:.5}, then set to {:.3}", audio.state().volume);
}

/// Which bars a fullscreen window covers, in the situations that matter.
fn fullscreen(p: &Poster) {
    let list = monitors();
    let Some(m) = list.iter().find(|m| m.rect.h > m.rect.w).or(list.last()) else { return };
    let say = |what: &str, full: &Fullscreen| {
        let line: Vec<String> = bars()
            .iter()
            .map(|(h, r)| {
                let place = if above(*h, full.0) { "above" } else { "BELOW" };
                let here = if r.x == m.rect.x { " (its monitor)" } else { "" };
                format!("{place}{here}")
            })
            .collect();
        println!("{what}: in front {}, bars {}", full.in_front(), line.join(", "));
    };
    let full = Fullscreen::open(m.rect);
    pause(900);
    say("fullscreen window opened", &full);
    picture("fullscreen", PxRect { h: 60, ..m.rect });

    // The focus goes to another monitor, the fullscreen window stays.
    let other = list.iter().find(|o| o.rect != m.rect).map(|o| o.rect).unwrap_or(m.rect);
    let small = Fullscreen::open(PxRect::new(other.x + 200, other.y + 200, 300, 200));
    pause(900);
    say("focus moved to another monitor", &full);
    drop(small);
    full.focus();
    pause(600);
    say("focus back", &full);

    p.send(Do::Load(false));
    p.send(Do::Load(true));
    loaded(p);
    pause(900);
    say("bars loaded again meanwhile", &full);
    drop(full);
    pause(600);
    let top: Vec<bool> =
        bars().iter().map(|b| unsafe { GetWindowLongPtrW(b.0, GWL_EXSTYLE) } as u32 & WS_EX_TOPMOST.0 != 0).collect();
    println!("fullscreen window closed: bars on top again {top:?}");
}

fn tray(exe: &str) {
    let mut app = match std::process::Command::new(exe).arg("icon").spawn() {
        Ok(app) => app,
        Err(e) => return println!("cannot start {exe}: {e}"),
    };
    pause(4000);
    let primary = monitors()[0].rect;
    if let Some(&(_, r)) = bars().iter().find(|b| b.1.x == primary.x) {
        tray_steps(r);
    }
    let _ = app.kill();
    pause(700);
    let corner = PxRect { x: primary.right() - 900, w: 900, ..top(primary, 60) };
    picture("tray-killed", corner);
    for (i, (_, r)) in bars().into_iter().enumerate() {
        picture(&format!("tray-bar-{i}"), top(r, 54));
    }
    report("at the end");
}

fn tray_steps(r: PxRect) {
    let corner = |name: &str| picture(name, PxRect { x: r.right() - 900, w: 900, ..top(r, 200) });
    let (x, y) = (r.right() - LAST_ICON, r.y + Y);
    let draws = DRAWS.load(Relaxed);
    pause(3000);
    println!("{} redraws in 3 s with one icon that changes every second", DRAWS.load(Relaxed) - draws);

    let mouse = Mouse::take();
    mouse.go(x, y);
    pause(1800);
    corner("tray-tip");
    mouse.click(MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP);
    mouse.click(MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP);
    pause(700);
    mouse.click(MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP);
    pause(700);
    corner("tray-menu");
    // The clock: the click closes the menu, and also switches to the long date.
    mouse.go(r.x + r.w / 2, y);
    mouse.click(MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP);
    pause(400);
    mouse.go(x, y);
    mouse.click(MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP);
    pause(400);
    corner("tray-hidden");
    drop(mouse);
    pause(100);
    // The chevron is the first thing in the pill, so find it by trying: one icon fewer is visible now.
    println!("config has it hidden: {}", own_config().contains("zz"));
}

fn own_config() -> String {
    let path = std::env::temp_dir().join(format!("cc-topbar-live-{}.toml", std::process::id()));
    std::fs::read_to_string(path).unwrap_or_default()
}
