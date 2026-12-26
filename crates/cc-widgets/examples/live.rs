//! Two invented widgets on the real desktop, on a temporary config: `cargo run -p cc-widgets --example live`
//!
//! Without arguments it clicks and drags them with messages to its own windows, covers the main monitor for two
//! seconds with a window of its own, turns them off and on 200 times, and prints memory and handles. About 20 s.
//!
//! `desktop` also presses Win+D, so all windows are gone for a second. Everything else needs them to be there.
//! `hand` only shows them, for 50 s: move them, press Win+D, restart Explorer, change the scale.

use cc_core::{App, Canvas, Ctx, Event, Id, Input, Module, ModuleDef, Part, Result, Style, Widget, WidgetInput, theme};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::thread::sleep;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{HWND, LPARAM, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
use windows::Win32::System::ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX};
use windows::Win32::System::Threading::{
    GR_GDIOBJECTS, GR_USEROBJECTS, GetCurrentProcess, GetGuiResources, GetProcessHandleCount,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    INPUT, INPUT_0, INPUT_KEYBOARD, KEYBD_EVENT_FLAGS, KEYBDINPUT, KEYEVENTF_KEYUP, SendInput, VIRTUAL_KEY, VK_D,
    VK_LWIN,
};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::w;

const SIZES: [(&str, (f32, f32)); 2] = [("one", (340.0, 220.0)), ("two", (340.0, 136.0))];
const BUTTON: Id = 1;

static MODULES: &[ModuleDef] = &[
    ModuleDef { id: "games", name: "", about: "", listed: true, parts: &[Part { name: "source", load: Source::load }] },
    ModuleDef {
        id: "widgets",
        name: "",
        about: "",
        listed: true,
        parts: &[Part { name: "widgets", load: cc_widgets::load }],
    },
];

/// What the widgets' module heard.
static HEARD: Mutex<Vec<String>> = Mutex::new(Vec::new());
static FAILED: AtomicBool = AtomicBool::new(false);

enum Msg {
    /// Turn the Widgets module off or on.
    Widgets(bool),
    Quit,
}

struct Source(Ctx);

impl Source {
    fn load(ctx: &Ctx) -> Result<Box<dyn Module>> {
        for (id, size) in SIZES {
            ctx.show_widget(Widget { id, name: id, about: "", size, paint: Rc::new(paint) });
        }
        let post = ctx.poster();
        std::thread::spawn(move || {
            let failed = std::panic::catch_unwind(|| script(&|on| post.send(Msg::Widgets(on)))).is_err();
            FAILED.store(failed, SeqCst);
            post.send(Msg::Quit);
            // Long enough to put everything back.
            sleep(Duration::from_secs(2));
            if failed {
                unlock();
                std::process::exit(1);
            }
        });
        Ok(Box::new(Source(ctx.clone())))
    }
}

impl Module for Source {
    fn event(&mut self, event: Event) {
        match event {
            Event::Message(m) => match m.downcast::<Msg>().map(|m| *m) {
                Ok(Msg::Widgets(on)) => self.0.set_module("widgets", on),
                Ok(Msg::Quit) => self.0.quit(),
                Err(_) => {}
            },
            Event::Widget(id, input) => {
                let what = match input {
                    WidgetInput::Shown { .. } => "shown",
                    WidgetInput::Hidden => "hidden",
                    WidgetInput::Input(Input::Click { id: BUTTON, .. }) => "click",
                    WidgetInput::Input(_) => return,
                };
                HEARD.lock().unwrap().push(format!("{id} {what}"));
            }
            _ => {}
        }
    }
}

fn paint(c: &Canvas) {
    let button = c.bounds().center(120.0, 34.0);
    c.push(BUTTON, button, '\u{f04b}', "Test", cc_core::Look::Primary);
    c.text("A test widget", c.bounds().inset(16.0, 0.0).take_top(40.0), Style::new(13.0, theme::TEXT));
}

fn lock() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/live-desktop.lock")
}
fn unlock() {
    let _ = std::fs::remove_dir(lock());
}

fn config() -> PathBuf {
    std::env::temp_dir().join("cc-widgets-live.toml")
}

fn main() -> Result<()> {
    if std::fs::create_dir(lock()).is_err() {
        eprintln!("someone else holds the desktop lock");
        std::process::exit(3);
    }
    // A run that hangs ends all the same, and its windows with it.
    std::thread::spawn(|| {
        sleep(Duration::from_secs(58));
        eprintln!("out of time");
        unlock();
        std::process::exit(2);
    });
    let path = config();
    std::fs::write(&path, "[hotkeys]\noverlay = \"Ctrl+Alt+Shift+F23\"\nlauncher = \"Ctrl+Alt+Shift+F24\"\n")?;
    let app = App::with_config(MODULES, |_| {}, path.clone());
    if let Ok(app) = app {
        app.run();
    }
    unlock();
    std::fs::remove_file(path)?;
    if FAILED.load(SeqCst) {
        std::process::exit(1);
    }
    Ok(())
}

fn script(widgets: &dyn Fn(bool)) {
    let mode = std::env::args().nth(1).unwrap_or_default();
    until("two widgets", 5.0, || ours().len() == 2 && heard("one shown") == 1 && heard("two shown") == 1);
    if mode == "hand" {
        return sleep(Duration::from_secs(50));
    }
    until("in front of the desktop only", 2.0, in_place);
    println!("both open: {}", usage());

    // While the desktop is showing, Windows puts new windows behind it, and nothing can cover a widget.
    let other = window(WS_OVERLAPPEDWINDOW, 500, 300);
    let _ = wait(0.5, || false);
    let showing = behind_desktop(other);
    assert!(!showing || mode == "desktop", "the desktop is showing, press Win+D first");
    if showing {
        toggle_desktop(other);
    }

    let first = ours()[0];
    let (w, h) = size(first);
    click(first, w / 2, h / 2);
    until("a click on a button", 2.0, || heard("one click") + heard("two click") == 1);
    assert!(in_place(), "a click brings nothing to the front");

    let before = rect(first);
    drag(first, (10, 10), (210, 110));
    until("a widget moves", 2.0, || rect(first).left > before.left + 100);
    until("still in front of the desktop only", 2.0, in_place);
    until("the new place is in the config", 2.0, || {
        std::fs::read_to_string(config()).is_ok_and(|c| c.contains("[[widgets.places]]"))
    });
    let moved = places();

    let shown = heard("one shown");
    let cover = cover();
    until("covered", 3.0, || heard("one hidden") == 1);
    let _ = unsafe { DestroyWindow(cover) };
    until("no longer covered", 3.0, || heard("one shown") == shown + 1);

    if mode == "desktop" {
        for _ in 0..2 {
            toggle_desktop(other);
        }
    }

    for round in 0..=200 {
        if round % 50 == 0 {
            println!("after {round:>3} times off and on: {}", usage());
        }
        for (on, count) in [(false, 0), (true, 2)] {
            widgets(on);
            wait(5.0, || ours().len() == count).expect("turning them off and on");
        }
    }
    until("in place after all that", 2.0, in_place);
    until("at the places they were dragged to", 2.0, || places() == moved);
    if showing {
        toggle_desktop(other);
    }
    let _ = unsafe { DestroyWindow(other) };
    widgets(false);
    until("none left", 2.0, || ours().is_empty());
    println!("both off:  {}", usage());
}

/// Presses Win+D. The other window shows that this did something.
fn toggle_desktop(other: HWND) {
    let before = behind_desktop(other);
    win_d();
    let what = if before { "Win+D brings the windows back" } else { "Win+D shows the desktop" };
    until(what, 3.0, || behind_desktop(other) != before);
    until("the widgets are in front of the desktop only", 2.0, in_place);
    let _ = wait(1.0, || false);
    assert!(in_place(), "and they stay there");
}

fn heard(what: &str) -> usize {
    HEARD.lock().unwrap().iter().filter(|h| *h == what).count()
}

fn wait(seconds: f32, done: impl Fn() -> bool) -> std::result::Result<Duration, ()> {
    let begin = Instant::now();
    while !done() {
        if begin.elapsed().as_secs_f32() > seconds {
            return Err(());
        }
        pump();
        sleep(Duration::from_millis(5));
    }
    Ok(begin.elapsed())
}

fn until(what: &str, seconds: f32, done: impl Fn() -> bool) {
    match wait(seconds, done) {
        Ok(time) => println!("ok: {what} ({time:.0?})"),
        Err(()) => panic!("timed out: {what}"),
    }
}

/// For the window of this thread.
fn pump() {
    let mut msg = MSG::default();
    while unsafe { PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE) }.as_bool() {
        unsafe { DispatchMessageW(&msg) };
    }
}

/// Our visible widgets, as they lie from front to back.
fn ours() -> Vec<HWND> {
    let mut found = Vec::new();
    let mut last = None;
    while let Ok(hwnd) = unsafe { FindWindowExW(None, last, w!("CommandCenterSurface"), None) } {
        last = Some(hwnd);
        if is_ours(hwnd) && unsafe { IsWindowVisible(hwnd) }.as_bool() {
            found.push(hwnd);
        }
    }
    found
}

fn places() -> Vec<(i32, i32)> {
    let mut all: Vec<_> = ours().into_iter().map(rect).map(|r| (r.left, r.top)).collect();
    all.sort();
    all
}

fn is_ours(hwnd: HWND) -> bool {
    let mut pid = 0;
    unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
    pid == std::process::id()
}

/// Behind the last widget comes the desktop, and between them nothing that can be seen.
fn in_place() -> bool {
    let widgets = ours();
    // Windows can make a window topmost that is put behind a topmost one.
    let topmost = |&h: &HWND| unsafe { GetWindowLongPtrW(h, GWL_EXSTYLE) } as u32 & WS_EX_TOPMOST.0 != 0;
    if widgets.iter().any(topmost) {
        return false;
    }
    let Some(&first) = widgets.first() else { return false };
    let mut next = first;
    while let Ok(hwnd) = unsafe { GetWindow(next, GW_HWNDNEXT) } {
        next = hwnd;
        if widgets.contains(&hwnd) || !can_be_seen(hwnd) {
            continue;
        }
        let mut class = [0u16; 64];
        let n = unsafe { GetClassNameW(hwnd, &mut class) } as usize;
        return matches!(String::from_utf16_lossy(&class[..n]).as_str(), "Progman" | "WorkerW");
    }
    false
}

fn behind_desktop(hwnd: HWND) -> bool {
    let mut next = hwnd;
    while let Ok(hwnd) = unsafe { GetWindow(next, GW_HWNDPREV) } {
        next = hwnd;
        let mut class = [0u16; 64];
        let n = unsafe { GetClassNameW(hwnd, &mut class) } as usize;
        if can_be_seen(hwnd) && matches!(String::from_utf16_lossy(&class[..n]).as_str(), "Progman" | "WorkerW") {
            return true;
        }
    }
    unsafe { IsIconic(hwnd) }.as_bool()
}

fn can_be_seen(hwnd: HWND) -> bool {
    let mut cloaked = 0u32;
    let _ = unsafe { DwmGetWindowAttribute(hwnd, DWMWA_CLOAKED, (&raw mut cloaked).cast(), 4) };
    let (w, h) = size(hwnd);
    let shows = unsafe { IsWindowVisible(hwnd).as_bool() && !IsIconic(hwnd).as_bool() };
    shows && cloaked == 0 && w > 0 && h > 0
}

fn rect(hwnd: HWND) -> RECT {
    let mut r = RECT::default();
    let _ = unsafe { GetWindowRect(hwnd, &mut r) };
    r
}
fn size(hwnd: HWND) -> (i32, i32) {
    let r = rect(hwnd);
    (r.right - r.left, r.bottom - r.top)
}

// Messages go straight to our own window, so nothing else can get them.

fn post(hwnd: HWND, message: u32, (x, y): (i32, i32)) {
    let at = (x & 0xffff) | (y << 16);
    let _ = unsafe { PostMessageW(Some(hwnd), message, WPARAM(0), LPARAM(at as isize)) };
}
fn click(hwnd: HWND, x: i32, y: i32) {
    [WM_MOUSEMOVE, WM_LBUTTONDOWN, WM_LBUTTONUP].into_iter().for_each(|m| post(hwnd, m, (x, y)));
}
/// The second place is counted from where the window is at first.
fn drag(hwnd: HWND, from: (i32, i32), to: (i32, i32)) {
    post(hwnd, WM_LBUTTONDOWN, from);
    post(hwnd, WM_MOUSEMOVE, to);
    // The window has followed, so the pointer is at the same place in it again.
    post(hwnd, WM_LBUTTONUP, from);
}

/// Fills the main monitor like a game does, without taking the keyboard.
fn cover() -> HWND {
    let (w, h) = unsafe { (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)) };
    window(WS_POPUP, w, h)
}

fn window(style: WINDOW_STYLE, w: i32, h: i32) -> HWND {
    let style = style | WS_VISIBLE;
    let title = w!("command-center test");
    unsafe { CreateWindowExW(WINDOW_EX_STYLE(0), w!("Static"), title, style, 0, 0, w, h, None, None, None, None) }
        .expect("a window")
}

fn win_d() {
    let key = |vk: VIRTUAL_KEY, up: bool| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: vk,
                dwFlags: if up { KEYEVENTF_KEYUP } else { KEYBD_EVENT_FLAGS(0) },
                ..Default::default()
            },
        },
    };
    let keys = [key(VK_LWIN, false), key(VK_D, false), key(VK_D, true), key(VK_LWIN, true)];
    unsafe { SendInput(&keys, size_of::<INPUT>() as i32) };
}

fn usage() -> String {
    unsafe {
        let process = GetCurrentProcess();
        let mut m = PROCESS_MEMORY_COUNTERS_EX::default();
        let size = size_of_val(&m) as u32;
        let _ = K32GetProcessMemoryInfo(process, (&raw mut m).cast(), size);
        let mut handles = 0;
        let _ = GetProcessHandleCount(process, &mut handles);
        let (gdi, user) = (GetGuiResources(process, GR_GDIOBJECTS), GetGuiResources(process, GR_USEROBJECTS));
        format!("{:5.1} MB, {handles} handles, {gdi} GDI, {user} user", m.PrivateUsage as f32 / 1048576.0)
    }
}
