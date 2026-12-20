//! Runs only the dock, with a config of its own.
//!
//! - `live <seconds> [pin id]...`     hides the Windows taskbar for that long, with the guard process active
//! - `live <seconds> --watch`         the same, and prints every change of the work areas and the taskbar,
//!   counts how often a maximized window of ours is resized, and covers one monitor for a while
//! - `live <seconds> --idle`          leaves the taskbar alone; memory and CPU time
//! - `live <seconds> --cycles <n>`    leaves the taskbar alone; memory before and after n loads and unloads
//! - `live --restore`                 puts the taskbar back
//! - `live`                           does nothing: this is how the guard starts it again after a crash
//!
//! Hold `target\live-desktop.lock` while it runs.

use cc_core::{Action, App, Ctx, Event, Module, ModuleDef, Monitor, Part, Result, log, monitors};
use cc_dock::Taskbar;
use cc_shell::{guard, taskbar};
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering::SeqCst};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{FILETIME, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX};
use windows::Win32::System::Threading::*;
use windows::Win32::UI::Shell::{ABM_GETSTATE, APPBARDATA, SHAppBarMessage};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::w;

static SECONDS: AtomicU64 = AtomicU64::new(0);
static CYCLES: AtomicU32 = AtomicU32::new(0);
static IDLE: AtomicU32 = AtomicU32::new(0);

/// In place of the hidden taskbar, for measuring.
struct LeftAlone;
impl Taskbar for LeftAlone {
    fn is_hidden(&self) -> bool {
        true
    }
    fn gives_space(&self) -> bool {
        false
    }
}

static DOCK: [Part; 1] = [Part { name: "dock", load: cc_dock::load }];
static DOCK_ONLY: [Part; 1] = [Part { name: "dock", load: |ctx| cc_dock::load_with(ctx, Box::new(LeftAlone)) }];
static TIMER: [Part; 1] = [Part { name: "timer", load: load_timer }];
const fn defs(dock: &'static [Part]) -> [ModuleDef; 2] {
    [
        ModuleDef { id: "bars", name: "Dock", about: "", parts: dock, listed: true },
        ModuleDef { id: "timer", name: "", about: "", parts: &TIMER, listed: false },
    ]
}
static WITH_TASKBAR: [ModuleDef; 2] = defs(&DOCK);
static WITHOUT_TASKBAR: [ModuleDef; 2] = defs(&DOCK_ONLY);

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let code = match args.first().map(String::as_str) {
        Some("--guard") => guard::run(&args),
        Some("--restore") => i32::from(taskbar::restore().is_err()),
        Some("--maximized") => maximized(),
        Some("--cover") => cover(),
        Some(seconds) => match seconds.parse() {
            Ok(seconds) => i32::from(run(seconds, &args[1..]).inspect_err(|e| println!("{e}")).is_err()),
            Err(_) => 2,
        },
        None => {
            log!("example started without a time, doing nothing");
            0
        }
    };
    std::process::exit(code);
}

fn run(seconds: u64, args: &[String]) -> Result<()> {
    let number_after = |flag: &str| args.iter().position(|a| a == flag).map(|i| args.get(i + 1)?.parse().ok());
    let (cycles, idle) = (number_after("--cycles").flatten(), args.iter().any(|a| a == "--idle"));
    SECONDS.store(seconds, SeqCst);
    CYCLES.store(cycles.unwrap_or(0), SeqCst);
    IDLE.store(idle as u32, SeqCst);

    let path = std::env::temp_dir().join(format!("cc-dock-live-{}.toml", std::process::id()));
    let given: Vec<String> = args.iter().filter(|a| !a.starts_with("--")).map(|a| format!("'{a}'")).collect();
    let stock = ["Microsoft.Windows.Explorer", "MSEdge", "com.squirrel.Discord.Discord", "com.discord.libdiscord"];
    let pins = if given.is_empty() || cycles.is_some() { stock.map(|s| format!("'{s}'")).to_vec() } else { given };
    let keys = "overlay = 'Ctrl+Alt+Shift+F23'\nlauncher = 'Ctrl+Alt+Shift+F22'";
    let text = format!("dock_pins = [{}]\n[hotkeys]\n{keys}\n", pins.join(", "));
    std::fs::write(&path, text).map_err(windows::core::Error::from)?;

    guard::install_crash_handlers();
    if idle || cycles.is_some() {
        let app = App::with_config(&WITHOUT_TASKBAR, |_: Action| {}, path.clone())?;
        app.run();
    } else {
        let app = App::with_config(&WITH_TASKBAR, |_: Action| {}, path.clone())?;
        let guard = guard::Guard::spawn(app.ctx().main_window())?;
        let watch = args.iter().any(|a| a == "--watch").then(Watch::start);
        app.run();
        println!("unloaded, {} MB", memory() / 1e6);
        if let Some(watch) = watch {
            watch.stop();
        }
        drop(guard);
    }
    let _ = std::fs::remove_file(path);
    Ok(())
}

/// Ends the run in time, and drives the measurements.
struct Timer {
    ctx: Ctx,
    started: Instant,
    cpu: Duration,
    left: u32,
}

const END: u32 = 1;
const MEASURE: u32 = 2;
const CYCLE: u32 = 3;

fn load_timer(ctx: &Ctx) -> Result<Box<dyn Module>> {
    ctx.once(END, Duration::from_secs(SECONDS.load(SeqCst)));
    ctx.once(MEASURE, Duration::from_secs(4));
    Ok(Box::new(Timer { ctx: ctx.clone(), started: Instant::now(), cpu: cpu(), left: CYCLES.load(SeqCst) }))
}

impl Module for Timer {
    fn event(&mut self, event: Event) {
        match event {
            Event::Timer(END) => {
                if IDLE.load(SeqCst) == 1 {
                    let (cpu, time) = (cpu() - self.cpu, self.started.elapsed());
                    println!("{cpu:?} of CPU time in {time:?} idle");
                }
                report("at the end");
                self.ctx.quit();
            }
            Event::Timer(MEASURE) => {
                report("loaded, after 4 s");
                (self.cpu, self.started) = (cpu(), Instant::now());
                if self.left > 0 {
                    self.ctx.once(CYCLE, Duration::from_millis(100));
                }
            }
            Event::Timer(CYCLE) => {
                let on = self.ctx.modules()[0].state == cc_core::State::On;
                self.ctx.set_module("bars", !on);
                if on {
                    return self.ctx.once(CYCLE, Duration::from_millis(100));
                }
                self.left -= 1;
                if self.left == 0 {
                    // As long after the last load as the first measurement.
                    self.ctx.once(END, Duration::from_secs(4));
                } else {
                    // Long enough for the apps and icons to load.
                    self.ctx.once(CYCLE, Duration::from_millis(900));
                }
                if self.left.is_multiple_of(10) {
                    report(&format!("{} cycles to go", self.left));
                }
            }
            _ => {}
        }
    }
}

fn report(when: &str) {
    let mut handles = 0;
    let _ = unsafe { GetProcessHandleCount(GetCurrentProcess(), &mut handles) };
    let gdi = unsafe { GetGuiResources(GetCurrentProcess(), GR_GDIOBJECTS) };
    let user = unsafe { GetGuiResources(GetCurrentProcess(), GR_USEROBJECTS) };
    println!("{when}: {:.2} MB private, {handles} handles, {gdi} GDI, {user} USER", memory() / 1e6);
}

fn memory() -> f64 {
    let mut m = PROCESS_MEMORY_COUNTERS_EX::default();
    let size = size_of_val(&m) as u32;
    let _ = unsafe { GetProcessMemoryInfo(GetCurrentProcess(), (&raw mut m).cast(), size) };
    m.PrivateUsage as f64
}

fn cpu() -> Duration {
    let mut t = [FILETIME::default(); 4];
    let [a, b, kernel, user] = &mut t;
    let _ = unsafe { GetProcessTimes(GetCurrentProcess(), a, b, kernel, user) };
    let ticks = |t: &FILETIME| ((t.dwHighDateTime as u64) << 32) + t.dwLowDateTime as u64;
    Duration::from_nanos((ticks(&t[2]) + ticks(&t[3])) * 100)
}

// Watching what happens to the desktop.

struct Watch {
    stop: std::sync::mpsc::Sender<()>,
    thread: std::thread::JoinHandle<()>,
    maximized: std::process::Child,
}

impl Watch {
    fn start() -> Watch {
        let me = std::env::current_exe().expect("own path");
        let maximized = std::process::Command::new(&me).arg("--maximized").spawn().expect("a window");
        std::thread::sleep(Duration::from_millis(700));
        let (stop, stopped) = std::sync::mpsc::channel();
        let thread = std::thread::spawn(move || {
            let (start, mut before, mut cover) = (Instant::now(), String::new(), None);
            while stopped.recv_timeout(Duration::from_millis(1)).is_err() {
                let ms = start.elapsed().as_millis();
                if cover.is_none() && ms > 7_000 {
                    cover = std::process::Command::new(&me).arg("--cover").spawn().ok();
                }
                let now = desktop();
                if now != before {
                    println!("{ms:>6} ms  {now}");
                    before = now;
                }
            }
        });
        Watch { stop, thread, maximized }
    }

    fn stop(mut self) {
        std::thread::sleep(Duration::from_millis(1500));
        let _ = self.stop.send(());
        let _ = self.thread.join();
        // It prints what it saw and ends when asked.
        unsafe {
            if let Ok(h) = FindWindowW(w!("cc-dock-maximized"), None) {
                let _ = PostMessageW(Some(h), WM_CLOSE, WPARAM(0), LPARAM(0));
            }
        }
        let _ = self.maximized.wait();
    }
}

/// Space kept free at the bottom of each monitor, the taskbar, and each dock: its size, whether it is above
/// everything, and whether the window in the middle of its place is the dock.
fn desktop() -> String {
    let mut state = APPBARDATA { cbSize: size_of::<APPBARDATA>() as u32, ..Default::default() };
    let state = unsafe { SHAppBarMessage(ABM_GETSTATE, &mut state) };
    let free: Vec<i32> = monitors().iter().map(|m: &Monitor| m.rect.bottom() - m.work.bottom()).collect();
    let find = |class, after| unsafe { FindWindowExW(None, after, class, None) }.ok();
    let shown = |class| {
        let (mut n, mut after) = (0, None);
        while let Some(h) = find(class, after) {
            n += unsafe { IsWindowVisible(h) }.as_bool() as u32;
            after = Some(h);
        }
        n
    };
    let (mut docks, mut after) = (Vec::new(), None);
    while let Some(h) = find(w!("CommandCenterSurface"), after) {
        after = Some(h);
        if unsafe { IsWindowVisible(h) }.as_bool() {
            let mut r = Default::default();
            let _ = unsafe { GetWindowRect(h, &mut r) };
            let top = unsafe { GetWindowLongW(h, GWL_EXSTYLE) } as u32 & WS_EX_TOPMOST.0 != 0;
            let middle = windows::Win32::Foundation::POINT { x: (r.left + r.right) / 2, y: (r.top + r.bottom) / 2 };
            let seen = unsafe { WindowFromPoint(middle) } == h;
            docks.push(format!("{}x{}@{},{} top={top} seen={seen}", r.right - r.left, r.bottom - r.top, r.left, r.top));
        }
    }
    docks.sort();
    let (main, others) = (shown(w!("Shell_TrayWnd")), shown(w!("Shell_SecondaryTrayWnd")));
    format!("free {free:?} state {state} taskbars {main}+{others} docks {docks:?}")
}

/// A maximized window on the last monitor that counts how often it is resized.
fn maximized() -> i32 {
    static SIZES: std::sync::Mutex<Vec<(u128, i32)>> = std::sync::Mutex::new(Vec::new());
    static START: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
    unsafe extern "system" fn procedure(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
        match m {
            WM_SIZE => {
                let at = START.get_or_init(Instant::now).elapsed().as_millis();
                SIZES.lock().unwrap().push((at, (lp.0 >> 16) as i32 & 0xffff));
            }
            WM_DESTROY => unsafe { PostQuitMessage(0) },
            WM_TIMER => {
                let _ = unsafe { DestroyWindow(h) };
            }
            _ => {}
        }
        unsafe { DefWindowProcW(h, m, wp, lp) }
    }
    window(w!("cc-dock-maximized"), Some(procedure), WS_OVERLAPPEDWINDOW, SW_SHOWMAXIMIZED, 58);
    println!("heights of the maximized window (ms, px): {:?}", SIZES.lock().unwrap());
    0
}

/// Covers the last monitor, as a game or a video does, for four seconds.
fn cover() -> i32 {
    unsafe extern "system" fn procedure(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
        match m {
            WM_DESTROY => unsafe { PostQuitMessage(0) },
            // Someone goes on working on another monitor while the video plays.
            WM_TIMER if wp.0 == 2 => unsafe {
                let _ = KillTimer(Some(h), 2);
                let (class, style) = (w!("cc-dock-cover"), WS_OVERLAPPEDWINDOW | WS_VISIBLE);
                if let Ok(other) = CreateWindowExW(
                    Default::default(),
                    class,
                    w!("other"),
                    style,
                    300,
                    300,
                    300,
                    200,
                    None,
                    None,
                    None,
                    None,
                ) {
                    cc_wins::activate(other.0 as isize);
                    println!("        other window in front: {}", GetForegroundWindow() == other);
                }
            },
            WM_TIMER => {
                let _ = unsafe { DestroyWindow(h) };
            }
            _ => {}
        }
        unsafe { DefWindowProcW(h, m, wp, lp) }
    }
    println!("        covering the last monitor");
    window(w!("cc-dock-cover"), Some(procedure), WS_POPUP, SW_SHOW, 4);
    println!("        uncovered");
    0
}

fn window(class: windows::core::PCWSTR, procedure: WNDPROC, style: WINDOW_STYLE, show: SHOW_WINDOW_CMD, seconds: u32) {
    use windows::Win32::UI::HiDpi::*;
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        RegisterClassW(&WNDCLASSW { lpfnWndProc: procedure, lpszClassName: class, ..Default::default() });
        let Some(m) = monitors().pop() else { return };
        let (x, y, w, h) = (m.rect.x, m.rect.y, m.rect.w, m.rect.h);
        let Ok(hwnd) = CreateWindowExW(Default::default(), class, class, style, x, y, w, h, None, None, None, None)
        else {
            return;
        };
        let _ = ShowWindow(hwnd, show);
        cc_wins::activate(hwnd.0 as isize);
        println!("        in front: {}", GetForegroundWindow() == hwnd);
        SetTimer(Some(hwnd), 1, seconds * 1000, None);
        if seconds < 10 {
            SetTimer(Some(hwnd), 2, 2_000, None);
        }
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
            DispatchMessageW(&msg);
        }
    }
}
