//! Only the launcher, on a temporary config with shortcuts nothing else uses.
//!
//! `live` stays up for 60 s: Ctrl+Alt+Shift+F23 opens the panel.
//!
//! `live cycle [picture.png]` opens, types into and closes the panel 50 times and reports memory and
//! timings. It only posts messages to its own panel, never presses Enter, and stops if the user
//! touches the keyboard or mouse while the panel is up.
//!
//! `live launch` starts Character Map through the panel, checks it came to the front, and closes it.
//!
//! The use that `launch` records is taken out again.

use cc_core::{Action, App, Ctx, Event, Image, Module, ModuleDef, Part, Result};
use std::path::PathBuf;
use std::sync::OnceLock;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BitBlt, CAPTUREBLT, CreateCompatibleBitmap, CreateCompatibleDC,
    DIB_RGB_COLORS, DeleteDC, DeleteObject, GetDC, GetDIBits, ReleaseDC, SRCCOPY, SelectObject,
};
use windows::Win32::System::ProcessStatus::{
    K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX,
};
use windows::Win32::System::Threading::{GetCurrentProcess, GetCurrentThreadId, GetProcessHandleCount};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumThreadWindows, FindWindowW, GetClassNameW, GetForegroundWindow, GetWindowRect, IsWindowVisible, PostMessageW,
    WM_CHAR, WM_CLOSE, WM_KEYDOWN,
};
use windows::core::{BOOL, w};

const CYCLES: usize = 50;
const STEP: u32 = 1;
const END: u32 = 2;
const EVERY: Duration = Duration::from_millis(30);
/// No Enter in any of these, ever.
const QUERIES: [&str; 10] = ["disc", "edge", "calc", "note", "term", "desktop", "kill ", "1+2*3", "> dir", "steam"];

static PICTURE: OnceLock<Option<PathBuf>> = OnceLock::new();

fn private_mb() -> f64 {
    let mut c = PROCESS_MEMORY_COUNTERS_EX::default();
    let size = size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32;
    let _ =
        unsafe { K32GetProcessMemoryInfo(GetCurrentProcess(), (&raw mut c).cast::<PROCESS_MEMORY_COUNTERS>(), size) };
    c.PrivateUsage as f64 / (1024.0 * 1024.0)
}

fn handles() -> u32 {
    let mut n = 0;
    let _ = unsafe { GetProcessHandleCount(GetCurrentProcess(), &mut n) };
    n
}

fn last_input() -> u32 {
    let mut info = LASTINPUTINFO { cbSize: size_of::<LASTINPUTINFO>() as u32, dwTime: 0 };
    let _ = unsafe { GetLastInputInfo(&mut info) };
    info.dwTime
}

/// The launcher's panel, if it is up.
fn panel() -> Option<HWND> {
    unsafe extern "system" fn find(hwnd: HWND, out: LPARAM) -> BOOL {
        let mut class = [0u16; 64];
        let length = unsafe { GetClassNameW(hwnd, &mut class) }.max(0) as usize;
        if String::from_utf16_lossy(&class[..length]) == "CommandCenterSurface"
            && unsafe { IsWindowVisible(hwnd) }.as_bool()
        {
            unsafe { *(out.0 as *mut HWND) = hwnd };
            return false.into();
        }
        true.into()
    }
    let mut found = HWND::default();
    let _ = unsafe { EnumThreadWindows(GetCurrentThreadId(), Some(find), LPARAM(&raw mut found as isize)) };
    (!found.is_invalid()).then_some(found)
}

fn post(hwnd: HWND, message: u32, value: usize) {
    let _ = unsafe { PostMessageW(Some(hwnd), message, WPARAM(value), LPARAM(0)) };
}

/// What is on screen where the panel is.
fn photograph(hwnd: HWND) -> Option<Image> {
    let mut r = Default::default();
    unsafe { GetWindowRect(hwnd, &mut r) }.ok()?;
    let (w, h) = (r.right - r.left, r.bottom - r.top);
    let mut info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: w,
            biHeight: -h,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut bgra = vec![0u8; (w * h * 4) as usize];
    unsafe {
        let screen = GetDC(None);
        let dc = CreateCompatibleDC(Some(screen));
        let bitmap = CreateCompatibleBitmap(screen, w, h);
        let before = SelectObject(dc, bitmap.into());
        let copied = BitBlt(dc, 0, 0, w, h, Some(screen), r.left, r.top, SRCCOPY | CAPTUREBLT);
        SelectObject(dc, before);
        GetDIBits(dc, bitmap, 0, h as u32, Some(bgra.as_mut_ptr().cast()), &mut info, DIB_RGB_COLORS);
        let _ = DeleteObject(bitmap.into());
        let _ = DeleteDC(dc);
        ReleaseDC(None, screen);
        copied.ok()?;
    }
    bgra.iter_mut().skip(3).step_by(4).for_each(|a| *a = 255);
    Some(Image { w: w as u32, h: h as u32, bgra })
}

enum At {
    /// Waiting for the catalog, then measuring.
    Start,
    Open,
    Type(usize),
    Wait(u32),
    Closed,
    Settle(u32),
    /// `launch`: Enter was pressed, waiting for the window.
    Launched(u32),
}

struct Driver {
    ctx: Ctx,
    at: At,
    ticks: u32,
    cycle: usize,
    before: HWND,
    mine: u32,
    opens: Vec<u64>,
    keys: Vec<u64>,
    peak: f64,
    focus_back: usize,
    focus_taken: usize,
    started: Instant,
    launch: bool,
}

fn spread(name: &str, mut times: Vec<u64>) {
    times.sort_unstable();
    let at = |share: f64| times.get((times.len().saturating_sub(1) as f64 * share) as usize).copied().unwrap_or(0);
    let ms = |us: u64| us as f64 / 1000.0;
    println!(
        "{name}: {} samples, median {:.2} ms, 95% {:.2} ms, worst {:.2} ms",
        times.len(),
        ms(at(0.5)),
        ms(at(0.95)),
        ms(at(1.0))
    );
}

impl Driver {
    fn report_memory(&self, when: &str) {
        println!("{when}: {:.2} MB private, {} handles", private_mb(), handles());
    }

    fn report_launch(&self) {
        let front = unsafe { GetForegroundWindow() };
        let mut class = [0u16; 128];
        let n = unsafe { GetClassNameW(front, &mut class) }.max(0) as usize;
        println!("front window class: {}", String::from_utf16_lossy(&class[..n]));
        let data = std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_default();
        let usage = std::fs::read_to_string(data.join("command-center/usage.txt")).unwrap_or_default();
        println!("usage file: {:?}", usage.trim());
    }

    fn step(&mut self) {
        let query = if self.launch { "charmap" } else { QUERIES[self.cycle % QUERIES.len()] };
        // Someone is at the keyboard: get out of the way.
        if matches!(self.at, At::Type(1..) | At::Wait(_)) && last_input() != self.mine {
            println!("input from the user after {} cycles, stopping", self.cycle);
            self.ctx.act(Action::Launcher);
            return self.ctx.quit();
        }
        match self.at {
            At::Start => {
                self.ticks += 1;
                if self.ticks >= 70 {
                    self.report_memory("loaded, never opened");
                    if self.launch && character_map().is_some() {
                        println!("Character Map is already open, leaving it alone");
                        return self.ctx.quit();
                    }
                    self.at = At::Open;
                }
            }
            At::Open => {
                self.before = unsafe { GetForegroundWindow() };
                self.ctx.act(Action::Launcher);
                self.at = At::Type(0);
                self.ticks = 0;
                // The act happens after this returns; note our own input from the next step on.
                self.mine = last_input();
            }
            At::Type(n) => {
                let Some(hwnd) = panel() else {
                    println!("no panel");
                    return self.ctx.quit();
                };
                if n == 0 {
                    // Opening sends an empty input of its own to get the keyboard.
                    self.mine = last_input();
                    self.opens.push(cc_launcher::last_frame_micros());
                    self.focus_taken += usize::from(unsafe { GetForegroundWindow() } == hwnd);
                } else {
                    let us = cc_launcher::last_frame_micros();
                    if us > 8_000 {
                        println!("slow key {n} of {query:?} in cycle {}: {us} us", self.cycle);
                    }
                    self.keys.push(us);
                }
                match query.chars().nth(n) {
                    Some(c) => {
                        post(hwnd, WM_CHAR, c as usize);
                        self.at = At::Type(n + 1);
                    }
                    None => self.at = At::Wait(0),
                }
            }
            At::Wait(n) => {
                let Some(hwnd) = panel() else { return self.ctx.quit() };
                // Long enough for the file search and the icons.
                if n < 9 {
                    self.at = At::Wait(n + 1);
                    return;
                }
                self.peak = self.peak.max(private_mb());
                if self.cycle == 0
                    && let Some(Some(path)) = PICTURE.get()
                    && let Some(image) = photograph(hwnd)
                {
                    let _ = cc_core::shot::write_png(path, &image);
                }
                if self.launch {
                    println!("panel had the keyboard at Enter: {}", unsafe { GetForegroundWindow() } == hwnd);
                    post(hwnd, WM_KEYDOWN, 0x0D);
                    self.at = At::Launched(0);
                    return;
                }
                post(hwnd, WM_KEYDOWN, 0x1B);
                self.at = At::Closed;
            }
            At::Closed => {
                if panel().is_some() {
                    return;
                }
                self.focus_back += usize::from(unsafe { GetForegroundWindow() } == self.before);
                self.cycle += 1;
                if self.cycle == 1 || self.cycle.is_multiple_of(10) && self.cycle < CYCLES {
                    self.report_memory(&format!("after {} cycles", self.cycle));
                }
                self.at = if self.cycle < CYCLES { At::Open } else { At::Settle(0) };
            }
            At::Launched(n) => match character_map() {
                None if n < 200 => self.at = At::Launched(n + 1),
                None => {
                    println!("Character Map did not appear");
                    println!("panel closed: {}", panel().is_none());
                    self.report_launch();
                    self.ctx.quit();
                }
                // A moment for it to take the front.
                Some(_) if n < 20 => self.at = At::Launched(n + 1),
                Some(window) => {
                    println!("panel closed: {}", panel().is_none());
                    println!("Character Map came to the front: {}", unsafe { GetForegroundWindow() } == window);
                    post(window, WM_CLOSE, 0);
                    self.report_launch();
                    self.ctx.quit();
                }
            },
            At::Settle(n) => {
                if n < 100 {
                    self.at = At::Settle(n + 1);
                    return;
                }
                self.report_memory(&format!("closed, after {CYCLES} cycles"));
                println!("highest while open: {:.2} MB", self.peak);
                println!(
                    "panel took the keyboard {}/{CYCLES}, gave it back {}/{CYCLES}",
                    self.focus_taken, self.focus_back
                );
                println!("first open: {:.2} ms", self.opens.first().copied().unwrap_or(0) as f64 / 1000.0);
                spread("open to drawn", self.opens.clone());
                spread("key to drawn", self.keys.clone());
                println!("run took {:.1} s", self.started.elapsed().as_secs_f32());
                self.ctx.quit();
            }
        }
    }
}

fn character_map() -> Option<HWND> {
    unsafe { FindWindowW(None, w!("Character Map")) }.ok()
}

impl Module for Driver {
    fn event(&mut self, event: Event) {
        match event {
            Event::Timer(STEP) => self.step(),
            Event::Timer(END) => self.ctx.quit(),
            _ => {}
        }
    }
}

fn load_driver(ctx: &Ctx) -> Result<Box<dyn Module>> {
    let mode = std::env::args().nth(1).unwrap_or_default();
    if mode == "cycle" || mode == "launch" {
        ctx.timer(STEP, EVERY);
        ctx.once(END, Duration::from_secs(58));
    } else {
        println!("Ctrl+Alt+Shift+F23 opens the launcher; quitting after 60 s");
        ctx.once(END, Duration::from_secs(60));
    }
    Ok(Box::new(Driver {
        ctx: ctx.clone(),
        at: At::Start,
        ticks: 0,
        cycle: 0,
        before: HWND::default(),
        mine: 0,
        opens: Vec::new(),
        keys: Vec::new(),
        peak: 0.0,
        focus_back: 0,
        focus_taken: 0,
        started: Instant::now(),
        launch: mode == "launch",
    }))
}

static DEFS: &[ModuleDef] = &[
    ModuleDef {
        id: "launcher",
        name: "Launcher",
        about: "search",
        listed: true,
        parts: &[Part { name: "launcher", load: cc_launcher::load }],
    },
    ModuleDef {
        id: "driver",
        name: "Driver",
        about: "",
        listed: false,
        parts: &[Part { name: "driver", load: load_driver }],
    },
];

fn main() -> Result<()> {
    let _ = PICTURE.set(std::env::args().nth(2).map(PathBuf::from));
    // `launch` records a use; the real counts are put back afterwards.
    let data = std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_default().join("command-center");
    let usage = data.join("usage.txt");
    let usage_before = std::fs::read(&usage).ok();
    let logged = std::fs::metadata(data.join("log.txt")).map_or(0, |m| m.len() as usize);
    let config = std::env::temp_dir().join(format!("cc-launcher-live-{}.toml", std::process::id()));
    let keys = "[hotkeys]\noverlay = \"Ctrl+Alt+Shift+F24\"\nlauncher = \"Ctrl+Alt+Shift+F23\"\n";
    if std::fs::write(&config, keys).is_err() {
        return Err(windows::core::Error::from_thread());
    }
    let app = App::with_config(DEFS, |_| {}, config.clone())?;
    app.run();
    if std::env::args().nth(1).as_deref() == Some("launch") {
        match usage_before {
            Some(before) => drop(std::fs::write(&usage, before)),
            None => drop(std::fs::remove_file(&usage)),
        }
    }
    let log = std::fs::read(data.join("log.txt")).unwrap_or_default();
    let new = String::from_utf8_lossy(log.get(logged..).unwrap_or(&log));
    println!("log: {}", if new.trim().is_empty() { "nothing new" } else { new.trim() });
    let _ = std::fs::remove_file(config);
    Ok(())
}
