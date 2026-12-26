//! Takes real screenshots on a temporary config, into a folder of its own that it deletes. Holds the desktop lock.
//!
//! `live` freezes the screen 40 times and drags over an area of a window of its own, takes every monitor and that
//! window 10 times each, and compares the area with what the window shows. The last areas reach to each of the other
//! monitors, so their sizes show whether places on those are right. The pointer moves by itself for about
//! half a minute; the test ends when somebody else moves it. The clipboard stays as it is.
//!
//! `live hand [seconds]` only waits for the shortcuts, with the real folder and clipboard.
//!
//! Prints private memory and handles.

use cc_core::theme::GREEN;
use cc_core::{Action, App, Capture, Ctx, Event, Image, Kind, Module, ModuleDef, Part, PxRect, Result, Surface};
use cc_screenshots::{Places, load_with};
use std::path::{Path, PathBuf};
use std::time::Duration;
use windows::Win32::Foundation::POINT;
use windows::Win32::System::ProcessStatus::{
    K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX,
};
use windows::Win32::System::Threading::{GetCurrentProcess, GetProcessHandleCount};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    INPUT, INPUT_0, INPUT_MOUSE, MOUSE_EVENT_FLAGS, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, MOUSEEVENTF_RIGHTDOWN,
    MOUSEEVENTF_RIGHTUP, MOUSEINPUT, SendInput,
};
use windows::Win32::UI::WindowsAndMessaging::{GetCursorPos, SetCursorPos};

const STEP: u32 = 1;
const END: u32 = 2;
const EVERY: Duration = Duration::from_millis(60);
const REGIONS: usize = 40;
const OTHERS: usize = 20;
/// The test window, and what is dragged over inside it.
const WINDOW: PxRect = PxRect::new(200, 200, 700, 500);
const AREA: PxRect = PxRect::new(300, 300, 401, 301);

fn folder() -> PathBuf {
    std::env::temp_dir().join(format!("cc-screenshots-live-{}", std::process::id()))
}

static TEST: &[ModuleDef] = &[
    ModuleDef {
        id: "screenshots",
        name: "Screenshots",
        about: "",
        listed: true,
        parts: &[Part {
            name: "screenshots",
            load: |ctx| load_with(ctx, Places { folder: || Ok(folder()), clipboard: false }),
        }],
    },
    ModuleDef {
        id: "driver",
        name: "",
        about: "",
        listed: false,
        parts: &[Part { name: "driver", load: Driver::load }],
    },
];

static HAND: &[ModuleDef] = &[
    ModuleDef {
        id: "screenshots",
        name: "Screenshots",
        about: "",
        listed: true,
        parts: &[Part { name: "screenshots", load: cc_screenshots::load }],
    },
    ModuleDef { id: "clock", name: "", about: "", listed: false, parts: &[Part { name: "clock", load: clock }] },
];

struct Clock(Ctx);

fn clock(ctx: &Ctx) -> Result<Box<dyn Module>> {
    let seconds = std::env::args().nth(2).and_then(|s| s.parse().ok()).unwrap_or(50);
    ctx.once(END, Duration::from_secs(seconds));
    println!("shortcuts that are taken: {:?}", ctx.hotkey_errors());
    Ok(Box::new(Clock(ctx.clone())))
}

impl Module for Clock {
    fn event(&mut self, event: Event) {
        if let Event::Timer(END) = event {
            println!("{}", usage());
            self.0.quit();
        }
    }
}

struct Driver {
    ctx: Ctx,
    /// Something green to take pictures of.
    _window: Surface,
    step: usize,
    round: usize,
    files: usize,
    home: POINT,
    /// Where the test put the pointer last.
    pointer: Option<(i32, i32)>,
}

impl Driver {
    fn load(ctx: &Ctx) -> Result<Box<dyn Module>> {
        let monitor = cc_core::primary().ok_or_else(windows::core::Error::empty)?;
        let mut window = ctx.surface(Kind::Bar, WINDOW, &monitor)?;
        window.draw(|c| c.fill(c.bounds(), 0.0, GREEN));
        let mut home = POINT::default();
        let _ = unsafe { GetCursorPos(&mut home) };
        ctx.once(STEP, Duration::from_millis(500));
        println!("start: {}", usage());
        Ok(Box::new(Driver { ctx: ctx.clone(), _window: window, step: 0, round: 0, files: 0, home, pointer: None }))
    }

    fn go(&mut self, x: i32, y: i32) {
        let _ = unsafe { SetCursorPos(x, y) };
        self.pointer = Some((x, y));
    }

    fn step(&mut self) {
        let mut now = POINT::default();
        let _ = unsafe { GetCursorPos(&mut now) };
        if self.pointer.is_some_and(|p| p != (now.x, now.y)) {
            println!("somebody moved the pointer, so the test ends here");
            // Never leave the frozen screen behind; quitting closes it.
            return self.end();
        }
        if self.round >= REGIONS + OTHERS {
            return self.end();
        }
        let mut wait = EVERY;
        if self.round < REGIONS {
            // Every fourth is cancelled with the right button.
            let cancelled = self.round % 4 == 3 && self.round + 4 < REGIONS;
            match self.step {
                0 => {
                    self.go(AREA.x, AREA.y);
                    self.ctx.act(Action::Capture(Capture::Region));
                    wait = Duration::from_millis(350);
                }
                1 => click(MOUSEEVENTF_LEFTDOWN),
                2 => self.go(AREA.x + 150, AREA.y + 200),
                3 => {
                    let to = self.end_of_drag();
                    self.go(to.0, to.1);
                }
                4 if cancelled => click(MOUSEEVENTF_RIGHTDOWN),
                5 if cancelled => click(MOUSEEVENTF_RIGHTUP),
                4 => {
                    if self.round == 0 {
                        println!("dragging: {}", usage());
                    }
                }
                5 => {}
                6 => {
                    click(MOUSEEVENTF_LEFTUP);
                    self.files += usize::from(!cancelled);
                    wait = Duration::from_millis(250);
                }
                _ => return self.next(),
            }
        } else {
            let what = if self.round.is_multiple_of(2) { Capture::All } else { Capture::Window };
            self.ctx.act(Action::Capture(what));
            self.files += 1;
            self.ctx.once(STEP, Duration::from_millis(900));
            return self.next_round();
        }
        self.step += 1;
        self.ctx.once(STEP, wait);
    }

    /// The far corner of the test area, or in the last rounds the middle of another monitor.
    fn end_of_drag(&self) -> (i32, i32) {
        let others: Vec<_> = cc_core::monitors().into_iter().filter(|m| !m.primary).collect();
        match others.get(REGIONS.wrapping_sub(self.round + 1)) {
            Some(m) => {
                let to = (m.rect.x + m.rect.w / 2, m.rect.y + m.rect.h / 2);
                let (w, h) = ((to.0 - AREA.x).abs() + 1, (to.1 - AREA.y).abs() + 1);
                println!("across monitors, scale {}: expected {w} x {h}", m.scale);
                to
            }
            None => (AREA.right() - 1, AREA.bottom() - 1),
        }
    }

    fn next(&mut self) {
        self.next_round();
        self.ctx.once(STEP, EVERY);
    }

    fn next_round(&mut self) {
        self.step = 0;
        self.round += 1;
        if self.round == 1 || self.round.is_multiple_of(10) {
            println!("after {}: {}", self.round, usage());
        }
    }

    fn end(&mut self) {
        let _ = unsafe { SetCursorPos(self.home.x, self.home.y) };
        self.pointer = None;
        self.step = 0;
        self.round = usize::MAX;
        println!("expected files: {}", self.files);
        // Until the confirmation is gone.
        self.ctx.once(END, Duration::from_secs(6));
    }
}

impl Module for Driver {
    fn event(&mut self, event: Event) {
        match event {
            Event::Timer(STEP) if self.round != usize::MAX => self.step(),
            Event::Timer(END) => {
                println!("end: {}", usage());
                self.ctx.quit();
            }
            _ => {}
        }
    }
}

fn click(what: MOUSE_EVENT_FLAGS) {
    let mi = MOUSEINPUT { dwFlags: what, ..Default::default() };
    let input = INPUT { r#type: INPUT_MOUSE, Anonymous: INPUT_0 { mi } };
    unsafe { SendInput(&[input], size_of::<INPUT>() as i32) };
}

fn usage() -> String {
    let mut memory = PROCESS_MEMORY_COUNTERS_EX::default();
    let mut handles = 0;
    unsafe {
        let size = size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32;
        let process = GetCurrentProcess();
        let _ = K32GetProcessMemoryInfo(process, (&raw mut memory).cast::<PROCESS_MEMORY_COUNTERS>(), size);
        let _ = GetProcessHandleCount(process, &mut handles);
    }
    format!("{:.1} MB private, {handles} handles", memory.PrivateUsage as f64 / (1024.0 * 1024.0))
}

/// Counts the files, and looks at the first one, which has to show nothing but the test window.
fn check(folder: &Path) -> std::io::Result<()> {
    let mut files: Vec<PathBuf> = std::fs::read_dir(folder)?.flatten().map(|f| f.path()).collect();
    files.sort();
    println!("files: {}", files.len());
    let mut sizes: Vec<_> = files.iter().filter_map(|f| png_size(f)).collect();
    sizes.sort();
    sizes.dedup();
    println!("sizes: {sizes:?}");
    match files.first().and_then(|f| Image::from_file(f, 10_000).ok()) {
        Some(image) => {
            let first = image.bgra.first_chunk::<4>().copied().unwrap_or_default();
            let even = image.bgra.as_chunks::<4>().0.iter().all(|p| *p == first);
            let size = (image.w as i32, image.h as i32) == (AREA.w, AREA.h);
            println!("size right: {size}, only the window: {even}, its colour: {first:?}");
        }
        None => println!("the first file cannot be read"),
    }
    Ok(())
}

/// From the header.
fn png_size(file: &Path) -> Option<(u32, u32)> {
    let bytes = std::fs::read(file).ok()?;
    let number = |at: usize| Some(u32::from_be_bytes(bytes.get(at..at + 4)?.try_into().ok()?));
    Some((number(16)?, number(20)?))
}

/// The desktop lock, given back on every way out.
struct Lock(PathBuf);

impl Drop for Lock {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir(&self.0);
    }
}

fn main() -> Result<()> {
    let lock = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/live-desktop.lock");
    if std::fs::create_dir(&lock).is_err() {
        println!("somebody else holds target\\live-desktop.lock");
        return Ok(());
    }
    let _lock = Lock(lock);
    let hand = std::env::args().nth(1).is_some_and(|a| a == "hand");
    let config = std::env::temp_dir().join("cc-screenshots-live.toml");
    let hotkeys = "[hotkeys]\noverlay = \"Ctrl+Alt+Shift+F23\"\nlauncher = \"Ctrl+Alt+Shift+F24\"\n";
    std::fs::write(&config, hotkeys)?;
    std::fs::create_dir_all(folder())?;
    App::with_config(if hand { HAND } else { TEST }, |_| {}, config.clone())?.run();
    if !hand {
        check(&folder())?;
    }
    std::fs::remove_dir_all(folder())?;
    Ok(std::fs::remove_file(config)?)
}
