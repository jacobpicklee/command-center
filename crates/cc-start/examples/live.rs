//! Runs only the Start module and drives it with real key presses:
//! `cargo run --release -p cc-start --example live`
//!
//! Takes the Win key for under a minute and holds the desktop lock meanwhile. The module runs in a child
//! process, so this one sends the keys as a user would: the panel gets no rights from the sender.
//! Power buttons and app launches are replaced by prints, the config is a temporary file, and nothing but
//! the Win key is pressed unless our own panel has the keyboard.

use cc_core::{Action, App, Ctx, Event, Image, Input, Module, ModuleDef, Part, Result, shot};
use cc_start::{Effects, Power, load_with};
use std::io::BufRead;
use std::os::windows::io::AsRawHandle;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{CloseHandle, HANDLE, HWND, LPARAM, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx};
use windows::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX};
use windows::Win32::System::Threading::{
    OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows::Win32::UI::HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::{AppVisibility, IAppVisibility};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{BOOL, PWSTR, w};

const ESC: u16 = 0x1B;
const ENTER: u16 = 0x0D;
const DOWN: u16 = 0x28;
const F10: u16 = 0x79;
const SHIFT: u16 = 0x10;
const WIN: u16 = 0x5B;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        // On a thread of its own: see the note in `shots.rs`.
        Some("--app") => {
            let config = PathBuf::from(args.get(1).expect("config path"));
            let done = std::thread::spawn(move || app(config)).join();
            std::process::exit(if matches!(done, Ok(Ok(()))) { 0 } else { 1 });
        }
        _ => {
            if let Err(why) = drive() {
                println!("FAILED: {why}");
                std::process::exit(1);
            }
        }
    }
}

// ---- the app under test

fn fake_effects() -> Effects {
    Effects {
        power: |power: Power| {
            println!("power {power:?}");
            Ok(())
        },
        open: |app, admin, _| println!("open {} admin={admin}", app.name),
    }
}

struct Spy(Box<dyn Module>);

impl Module for Spy {
    fn event(&mut self, event: Event) {
        match &event {
            Event::Surface(_, Input::Char(c)) => println!("char {c}"),
            Event::Surface(_, Input::Key { vk, .. }) => println!("key {vk}"),
            Event::Surface(_, Input::Blur) => println!("blur"),
            Event::Message(_) => println!("message"),
            Event::Timer(id) => println!("timer {id}"),
            Event::System(news) => println!("system {news:?}"),
            _ => {}
        }
        self.0.event(event)
    }
    fn action(&mut self, action: Action) -> bool {
        self.0.action(action)
    }
}

fn load(ctx: &Ctx) -> Result<Box<dyn Module>> {
    let module = load_with(ctx, fake_effects())?;
    println!("loaded");
    Ok(Box::new(Spy(module)))
}

static MODULES: &[ModuleDef] =
    &[ModuleDef { id: "start", name: "Start", about: "", listed: true, parts: &[Part { name: "start", load }] }];

fn app(config: PathBuf) -> Result<()> {
    App::with_config(MODULES, |_| {}, config)?.run();
    Ok(())
}

// ---- the driver

/// Released however the run ends.
struct DesktopLock(PathBuf);
impl DesktopLock {
    fn take(target: &Path) -> std::result::Result<DesktopLock, String> {
        let path = target.join("live-desktop.lock");
        for _ in 0..100 {
            if std::fs::create_dir(&path).is_ok() {
                return Ok(DesktopLock(path));
            }
            std::thread::sleep(Duration::from_millis(500));
        }
        Err("someone else holds target\\live-desktop.lock".into())
    }
}
impl Drop for DesktopLock {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir(&self.0);
    }
}

struct Under {
    child: Child,
    lines: Receiver<String>,
    seen: Vec<String>,
}
impl Drop for Under {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Under {
    fn start(config: &Path) -> std::result::Result<Under, String> {
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        let mut child =
            Command::new(exe).arg("--app").arg(config).stdout(Stdio::piped()).spawn().map_err(|e| e.to_string())?;
        let out = child.stdout.take().ok_or("no stdout")?;
        let (send, lines) = channel();
        std::thread::spawn(move || {
            std::io::BufReader::new(out).lines().map_while(|l| l.ok()).for_each(|l| {
                let _ = send.send(l);
            })
        });
        let mut under = Under { child, lines, seen: Vec::new() };
        under.expect("loaded")?;
        Ok(under)
    }

    fn expect(&mut self, line: &str) -> std::result::Result<(), String> {
        let until = Instant::now() + Duration::from_secs(3);
        loop {
            if let Some(i) = self.seen.iter().position(|l| l == line) {
                self.seen.drain(..=i);
                return Ok(());
            }
            match self.lines.recv_timeout(until.saturating_duration_since(Instant::now())) {
                Ok(l) => self.seen.push(l),
                Err(_) => return Err(format!("the app never said \"{line}\"; it said {:?}", self.seen)),
            }
        }
    }

    fn pid(&self) -> u32 {
        self.child.id()
    }

    /// Our visible panel and menu windows, largest first.
    fn surfaces(&self) -> Vec<(HWND, RECT)> {
        let mut found = windows_of(self.pid(), "CommandCenterSurface");
        found.retain(|(h, _)| unsafe { IsWindowVisible(*h) }.as_bool());
        found.sort_by_key(|(_, r)| -((r.right - r.left) * (r.bottom - r.top)));
        found
    }

    fn private_mb(&self) -> f64 {
        let mut counters = PROCESS_MEMORY_COUNTERS_EX::default();
        let size = size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32;
        let handle = HANDLE(self.child.as_raw_handle());
        let _ = unsafe { GetProcessMemoryInfo(handle, (&raw mut counters).cast(), size) };
        counters.PrivateUsage as f64 / (1024.0 * 1024.0)
    }

    /// Whether the keyboard is ours. Nothing but the Win key is ever sent otherwise.
    fn has_keyboard(&self) -> bool {
        pid_of(unsafe { GetForegroundWindow() }) == self.pid()
    }

    fn press(&self, keys: &[u16]) -> std::result::Result<(), String> {
        if !self.has_keyboard() {
            let front = process_name(unsafe { GetForegroundWindow() });
            return Err(format!("not sending {keys:?}: the keyboard is with {front}"));
        }
        keys.iter().for_each(|&k| key(k, true));
        keys.iter().rev().for_each(|&k| key(k, false));
        std::thread::sleep(Duration::from_millis(60));
        Ok(())
    }

    /// Taps Win and waits for the panel. Returns the time from the key coming up to the first draw, and from
    /// there to the keyboard being ours, if it became ours.
    fn open(&self) -> std::result::Result<(Duration, Option<Duration>), String> {
        key(WIN, true);
        std::thread::sleep(Duration::from_millis(30));
        let up = Instant::now();
        key(WIN, false);
        while up.elapsed() < Duration::from_secs(1) {
            if let Some((panel, _)) = self.surfaces().first() {
                let drawn = up.elapsed();
                // No pause beyond this: what is typed next is typed right after Win.
                let shown = Instant::now();
                while unsafe { GetForegroundWindow() } != *panel && shown.elapsed() < Duration::from_millis(400) {
                    std::thread::yield_now();
                }
                let held = (unsafe { GetForegroundWindow() } == *panel).then(|| shown.elapsed());
                return Ok((drawn, held));
            }
            std::thread::yield_now();
        }
        Err(format!("no panel; the keyboard is with {}", process_name(unsafe { GetForegroundWindow() })))
    }

    fn wait_surfaces(&self, count: usize) -> std::result::Result<(), String> {
        let until = Instant::now() + Duration::from_secs(1);
        while self.surfaces().len() != count {
            if Instant::now() > until {
                return Err(format!("expected {count} windows, have {}", self.surfaces().len()));
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        Ok(())
    }

    fn close_with_win(&mut self) -> std::result::Result<(), String> {
        while self.lines.try_recv().is_ok() {}
        self.seen.clear();
        tap_win();
        let first = self.wait_surfaces(0);
        if first.is_ok() {
            return Ok(());
        }
        let held: Vec<u16> = [SHIFT, 0x11, 0x12, WIN, ENTER, F10]
            .into_iter()
            .filter(|&k| unsafe { GetAsyncKeyState(k.into()) } < 0)
            .collect();
        let said: Vec<String> = self.lines.try_iter().collect();
        let front = process_name(unsafe { GetForegroundWindow() });
        println!("a Win tap did not close the panel: front {front}, keys held {held:?}, app said {said:?}");
        tap_win();
        println!("...a second tap: {:?}", self.wait_surfaces(0));
        first
    }
}

fn drive() -> std::result::Result<(), String> {
    let began = Instant::now();
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok().map_err(|e| e.to_string())?;
    }
    let target = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target");
    let temp = std::env::temp_dir().join(format!("cc-start-live-{}.toml", std::process::id()));
    let settings = "dock_pins = [\"Microsoft.WindowsCalculator_8wekyb3d8bbwe!App\", \
                    \"Microsoft.WindowsNotepad_8wekyb3d8bbwe!App\", \"Microsoft.Windows.Explorer\", \
                    \"windows.immersivecontrolpanel_cw5n1h2txyewy!microsoft.windows.immersivecontrolpanel\"]\n\
                    [hotkeys]\noverlay = \"Ctrl+Alt+Shift+F23\"\nlauncher = \"Ctrl+Alt+Shift+F24\"\n";
    std::fs::write(&temp, settings).map_err(|e| e.to_string())?;
    let _lock = DesktopLock::take(&target)?;
    // Whatever goes wrong, this process is gone before the lock is a minute old.
    std::thread::spawn(|| {
        std::thread::sleep(Duration::from_secs(58));
        println!("FAILED: out of time");
        std::process::exit(2);
    });

    println!("in front at the start: {}", process_name(unsafe { GetForegroundWindow() }));

    let mut app = Under::start(&temp)?;
    std::thread::sleep(Duration::from_millis(1500));
    let idle = app.private_mb();

    // The keyboard, twenty times over.
    let (mut focused, mut typed, mut returned) = (0, 0, 0);
    let (mut times, mut focus_times) = (Vec::new(), Vec::new());
    for _ in 0..20 {
        let before = unsafe { GetForegroundWindow() };
        let (drawn, held) = app.open()?;
        times.push(drawn.as_secs_f64() * 1000.0);
        if let Some(held) = held {
            focused += 1;
            focus_times.push(held.as_secs_f64() * 1000.0);
            app.seen.clear();
            app.press(&[u16::from(b'A')])?;
            app.press(&[u16::from(b'B')])?;
            app.press(&[u16::from(b'C')])?;
            if ["char a", "char b", "char c"].iter().all(|l| app.expect(l).is_ok()) {
                typed += 1;
            }
        }
        app.close_with_win()?;
        std::thread::sleep(Duration::from_millis(60));
        returned += usize::from(unsafe { GetForegroundWindow() } == before);
    }
    let first = times.first().copied().unwrap_or_default();
    times.sort_by(f64::total_cmp);
    focus_times.sort_by(f64::total_cmp);
    println!("panel got the keyboard:                   {focused}/20");
    println!("\"abc\" typed right after Win arrived:      {typed}/20");
    println!("the previous window got it back:          {returned}/20");
    println!(
        "Win up to first draw, ms: first open {first:.1}, median {:.1}, min {:.1}, max {:.1}",
        times.get(times.len() / 2).copied().unwrap_or_default(),
        times.first().copied().unwrap_or_default(),
        times.last().copied().unwrap_or_default(),
    );
    println!("first draw to keyboard, ms: max {:.1}", focus_times.last().copied().unwrap_or_default());
    if focused < 20 {
        return Err("the panel did not always get the keyboard, so the rest is skipped".into());
    }

    // Pictures of the real thing, and the menu.
    app.open()?;
    std::thread::sleep(Duration::from_millis(700));
    capture(&app, &target.join("shots/cc-start-live.png"))?;
    app.press(&[DOWN])?;
    app.press(&[SHIFT, F10])?;
    app.wait_surfaces(2)?;
    std::thread::sleep(Duration::from_millis(200));
    app.press(&[DOWN])?;
    capture(&app, &target.join("shots/cc-start-live-menu.png"))?;
    println!("menu opened, panel stayed");
    app.press(&[ESC])?;
    app.wait_surfaces(1)?;
    app.seen.clear();
    app.press(&[u16::from(b'X')])?;
    app.expect("char x")?;
    println!("Esc closed the menu only, typing works again");
    app.press(&[ESC])?;
    app.wait_surfaces(1)?;
    app.press(&[ESC])?;
    app.wait_surfaces(0)?;
    println!("Esc cleared the search, then closed");

    // Unpin through the menu: the first pin goes, and the dock keeps it.
    app.open()?;
    app.press(&[DOWN])?;
    app.press(&[SHIFT, F10])?;
    app.wait_surfaces(2)?;
    for _ in 0..3 {
        app.press(&[DOWN])?;
    }
    app.press(&[ENTER])?;
    app.wait_surfaces(1)?;
    std::thread::sleep(Duration::from_millis(200));
    let saved = std::fs::read_to_string(&temp).map_err(|e| e.to_string())?;
    let pins = saved.lines().skip_while(|l| !l.starts_with("start_pins")).take(6).collect::<Vec<_>>().join(" ");
    println!("after Unpin from Start: {pins}");
    if !app.has_keyboard() {
        return Err("the panel lost the keyboard after the menu".into());
    }
    app.close_with_win()?;

    // Clicking somewhere else: a window of our own stands in for it.
    app.open()?;
    let elsewhere = other_window()?;
    app.wait_surfaces(0)?;
    println!("another window taking the keyboard closed the panel");
    unsafe {
        let _ = DestroyWindow(elsewhere);
    }
    std::thread::sleep(Duration::from_millis(150));
    app.open()?;
    app.press(&[DOWN])?;
    app.press(&[SHIFT, F10])?;
    app.wait_surfaces(2)?;
    let elsewhere = other_window()?;
    app.wait_surfaces(0)?;
    println!("...and with the menu open it closed both");
    unsafe {
        let _ = DestroyWindow(elsewhere);
    }
    std::thread::sleep(Duration::from_millis(150));

    let before_cycles = app.private_mb();
    for _ in 0..50 {
        app.open()?;
        std::thread::sleep(Duration::from_millis(90));
        app.close_with_win()?;
        std::thread::sleep(Duration::from_millis(30));
    }
    std::thread::sleep(Duration::from_millis(1500));
    println!(
        "private MB: idle before first open {idle:.1}, after the tests {before_cycles:.1}, after 50 more {:.1}",
        app.private_mb()
    );

    // A normal quit, then Windows' own Start must be back.
    for (main, _) in windows_of(app.pid(), "CommandCenterMain") {
        let _ = unsafe { PostMessageW(Some(main), WM_CLOSE, WPARAM(0), LPARAM(0)) };
    }
    let status = app.child.wait().map_err(|e| e.to_string())?;
    println!("app quit with {status}");
    // Opening stock Start on a machine nobody is using can leave its hidden window in front, which spoils
    // whatever runs next. So it can be left out.
    if std::env::args().any(|a| a == "--no-stock") {
        let _ = std::fs::remove_file(&temp);
        println!("done in {:.0} s", began.elapsed().as_secs_f64());
        return Ok(());
    }
    println!("stock Start after quitting: {}", stock_start());

    // Killed outright.
    let mut app = Under::start(&temp)?;
    let _ = app.child.kill();
    let _ = app.child.wait();
    std::thread::sleep(Duration::from_millis(200));
    println!("stock Start after killing it: {}", stock_start());

    let _ = std::fs::remove_file(&temp);
    println!("done in {:.0} s", began.elapsed().as_secs_f64());
    Ok(())
}

fn is_stock_start(front: &str) -> bool {
    ["StartMenuExperienceHost.exe", "SearchHost.exe"].iter().any(|n| front.eq_ignore_ascii_case(n))
}

/// What Windows itself says about its Start menu.
fn launcher_visible() -> bool {
    unsafe {
        CoCreateInstance::<_, IAppVisibility>(&AppVisibility, None, CLSCTX_INPROC_SERVER)
            .and_then(|v| v.IsLauncherVisible())
            .is_ok_and(|v| v.as_bool())
    }
}

/// Taps Win, says what Windows did with it, and taps again to close.
fn stock_start() -> String {
    let front = || process_name(unsafe { GetForegroundWindow() });
    let before = front();
    if is_stock_start(&before) {
        return format!("not checked: {before} already had the keyboard");
    }
    tap_win();
    let until = Instant::now() + Duration::from_millis(2500);
    let mut visible = false;
    while Instant::now() < until && !visible {
        visible = launcher_visible();
        std::thread::sleep(Duration::from_millis(30));
    }
    std::thread::sleep(Duration::from_millis(200));
    let answered = front();
    if visible || is_stock_start(&answered) {
        tap_win();
        std::thread::sleep(Duration::from_millis(700));
    }
    format!("in front {before} -> {answered}, IsLauncherVisible {visible}, after closing {}", front())
}

fn key(vk: u16, down: bool) {
    let mut flags = if down { KEYBD_EVENT_FLAGS(0) } else { KEYEVENTF_KEYUP };
    if matches!(vk, WIN | DOWN) {
        flags |= KEYEVENTF_EXTENDEDKEY;
    }
    let ki = KEYBDINPUT { wVk: VIRTUAL_KEY(vk), dwFlags: flags, ..Default::default() };
    let input = INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki } };
    unsafe { SendInput(&[input], size_of::<INPUT>() as i32) };
}

fn tap_win() {
    key(WIN, true);
    std::thread::sleep(Duration::from_millis(30));
    key(WIN, false);
}

fn pid_of(window: HWND) -> u32 {
    let mut pid = 0;
    unsafe { GetWindowThreadProcessId(window, Some(&mut pid)) };
    pid
}

fn process_name(window: HWND) -> String {
    let mut name = [0u16; 512];
    let mut len = name.len() as u32;
    unsafe {
        let Ok(process) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid_of(window)) else {
            return "(unknown)".into();
        };
        let _ = QueryFullProcessImageNameW(process, PROCESS_NAME_WIN32, PWSTR(name.as_mut_ptr()), &mut len);
        let _ = CloseHandle(process);
    }
    let path = String::from_utf16_lossy(&name[..len as usize]);
    path.rsplit('\\').next().unwrap_or_default().to_owned()
}

fn windows_of(pid: u32, class: &str) -> Vec<(HWND, RECT)> {
    struct Search<'a> {
        pid: u32,
        class: &'a str,
        found: Vec<(HWND, RECT)>,
    }
    unsafe extern "system" fn each(window: HWND, search: LPARAM) -> BOOL {
        let search = unsafe { &mut *(search.0 as *mut Search) };
        if pid_of(window) == search.pid {
            let mut name = [0u16; 64];
            let len = unsafe { GetClassNameW(window, &mut name) }.max(0) as usize;
            if String::from_utf16_lossy(&name[..len]) == search.class {
                let mut rect = RECT::default();
                let _ = unsafe { GetWindowRect(window, &mut rect) };
                search.found.push((window, rect));
            }
        }
        true.into()
    }
    let mut search = Search { pid, class, found: Vec::new() };
    let _ = unsafe { EnumWindows(Some(each), LPARAM(&raw mut search as isize)) };
    search.found
}

/// A small window of this process that takes the keyboard. Like the module, it sends an empty mouse input
/// first: only the process that sent the last input may take the foreground.
fn other_window() -> std::result::Result<HWND, String> {
    unsafe {
        let style = WS_POPUP | WS_VISIBLE | WS_BORDER;
        let window = CreateWindowExW(
            WS_EX_TOOLWINDOW,
            w!("STATIC"),
            w!("cc-start test"),
            style,
            40,
            80,
            160,
            60,
            None,
            None,
            None,
            None,
        )
        .map_err(|e| e.to_string())?;
        let nothing = INPUT { r#type: INPUT_MOUSE, ..Default::default() };
        SendInput(&[nothing], size_of::<INPUT>() as i32);
        if !SetForegroundWindow(window).as_bool() {
            let _ = DestroyWindow(window);
            return Err("the test window could not take the keyboard".into());
        }
        let until = Instant::now() + Duration::from_millis(150);
        let mut message = MSG::default();
        while Instant::now() < until {
            while PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
                DispatchMessageW(&message);
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        Ok(window)
    }
}

/// A picture of the screen where our windows are, and nowhere else.
fn capture(app: &Under, path: &Path) -> std::result::Result<(), String> {
    let surfaces = app.surfaces();
    let Some(mut all) = surfaces.first().map(|s| s.1) else { return Err("nothing to capture".into()) };
    for (_, r) in &surfaces {
        all = RECT {
            left: all.left.min(r.left),
            top: all.top.min(r.top),
            right: all.right.max(r.right),
            bottom: all.bottom.max(r.bottom),
        };
    }
    let (w, h) = (all.right - all.left, all.bottom - all.top);
    let info = BITMAPINFO {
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
    let bgra = unsafe {
        let screen = GetDC(None);
        let dc = CreateCompatibleDC(Some(screen));
        let mut bits = std::ptr::null_mut();
        let bitmap =
            CreateDIBSection(Some(dc), &info, DIB_RGB_COLORS, &mut bits, None, 0).map_err(|e| e.to_string())?;
        let old = SelectObject(dc, bitmap.into());
        let copied = BitBlt(dc, 0, 0, w, h, Some(screen), all.left, all.top, SRCCOPY | CAPTUREBLT);
        let mut bgra = std::slice::from_raw_parts(bits as *const u8, (w * h * 4) as usize).to_vec();
        bgra.iter_mut().skip(3).step_by(4).for_each(|a| *a = 255);
        SelectObject(dc, old);
        let _ = DeleteObject(bitmap.into());
        let _ = DeleteDC(dc);
        ReleaseDC(None, screen);
        copied.map_err(|e| e.to_string())?;
        bgra
    };
    shot::write_png(path, &Image { w: w as u32, h: h as u32, bgra }).map_err(|e| e.to_string())
}
