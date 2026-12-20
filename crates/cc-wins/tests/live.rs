//! Tests against the real desktop, so they are ignored by default:
//! `cargo test -p cc-wins --test live -- --ignored --nocapture`
//!
//! They only act on windows they started. They do take the focus for a few seconds (and give it
//! back). Optional: `CC_WINS_NOTEPAD` = a classic notepad.exe copy, `CC_WINS_CALC=1` to open the
//! Calculator (skipped if one is already running).

use std::cell::Cell;
use std::ffi::c_void;
use std::io::{BufRead, Write};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use cc_wins::{Tracker, Win, activate, close, icon, minimize};
use windows::Win32::Foundation::{HANDLE, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{DWMWA_CLOAK, DwmSetWindowAttribute};
use windows::Win32::Graphics::Gdi::{
    EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow,
};
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, TH32CS_SNAPTHREAD, THREADENTRY32, Thread32First, Thread32Next,
};
use windows::Win32::System::ProcessStatus::{
    K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX,
};
use windows::Win32::System::Threading::{
    GR_GDIOBJECTS, GR_USEROBJECTS, GetCurrentProcess, GetCurrentThreadId, GetGuiResources, GetProcessHandleCount,
};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{BOOL, PCWSTR, w};

const CHILD_ENV: &str = "CC_WINS_CHILD";

fn title_of_child(pid: u32) -> String {
    format!("cc-wins live test {pid}")
}

fn wide(s: &str) -> Vec<u16> {
    cc_base::wide(s)
}

// ---------------------------------------------------------------- the helper process

unsafe extern "system" fn plain_proc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    if m == WM_CLOSE {
        unsafe {
            let _ = DestroyWindow(h);
        }
        return LRESULT(0);
    }
    unsafe { DefWindowProcW(h, m, w, l) }
}

fn make_window(title: &str, owner: Option<HWND>) -> HWND {
    let class = w!("cc-wins.live");
    let class_icon = unsafe { LoadIconW(None, IDI_APPLICATION) }.expect("icon");
    let wc = WNDCLASSW { lpfnWndProc: Some(plain_proc), lpszClassName: class, hIcon: class_icon, ..Default::default() };
    let title = wide(title);
    unsafe {
        RegisterClassW(&wc);
        let style = WS_OVERLAPPEDWINDOW | WS_VISIBLE;
        CreateWindowExW(
            Default::default(),
            class,
            PCWSTR(title.as_ptr()),
            style,
            200,
            200,
            500,
            300,
            owner,
            None,
            None,
            None,
        )
        .expect("test window")
    }
}

/// Run by the live test as a second process: a window that does what it is told on stdin.
#[test]
#[ignore]
fn child_window() {
    if std::env::var_os(CHILD_ENV).is_none() {
        return;
    }
    let main = make_window(&title_of_child(std::process::id()), None);
    unsafe {
        let shield = LoadIconW(None, IDI_SHIELD).expect("icon");
        SendMessageW(main, WM_SETICON, Some(WPARAM(ICON_BIG as usize)), Some(LPARAM(shield.0 as isize)));
    }
    let thread = unsafe { GetCurrentThreadId() };
    let main_value = main.0 as isize;
    std::thread::spawn(move || {
        let main = HWND(main_value as *mut c_void);
        for line in std::io::stdin().lock().lines().map_while(Result::ok) {
            let mut words = line.split_whitespace();
            let (command, number) =
                (words.next().unwrap_or(""), words.next().and_then(|n| n.parse().ok()).unwrap_or(0));
            match command {
                "flash" | "stopflash" => unsafe {
                    let flags = if command == "flash" { FLASHW_ALL } else { FLASHW_STOP };
                    let info = FLASHWINFO {
                        cbSize: size_of::<FLASHWINFO>() as u32,
                        hwnd: main,
                        dwFlags: flags,
                        uCount: 3,
                        dwTimeout: 0,
                    };
                    let _ = FlashWindowEx(&info);
                },
                // `number` title changes, 200 a second.
                "spam" => {
                    for i in 0..number {
                        let t = wide(&format!("{} #{i}", title_of_child(std::process::id())));
                        unsafe {
                            let _ = SetWindowTextW(main, PCWSTR(t.as_ptr()));
                        }
                        std::thread::sleep(Duration::from_millis(5));
                    }
                }
                // The system hides cloaked windows: the way other virtual desktops are hidden.
                "cloak" => unsafe {
                    let on = BOOL(number);
                    let _ = DwmSetWindowAttribute(main, DWMWA_CLOAK, (&raw const on).cast(), 4);
                },
                "second" => unsafe {
                    let _ = PostThreadMessageW(thread, WM_APP + 4, WPARAM(0), LPARAM(0));
                },
                "dialog" | "hang" | "quit" => unsafe {
                    let n = match command {
                        "dialog" => 1,
                        "hang" => 2,
                        _ => 3,
                    };
                    let _ = PostThreadMessageW(thread, WM_APP + n, WPARAM(number as usize), LPARAM(0));
                },
                _ => {}
            }
        }
        unsafe {
            let _ = PostThreadMessageW(thread, WM_APP + 3, WPARAM(0), LPARAM(0));
        }
    });

    let mut msg = MSG::default();
    let end = Instant::now() + Duration::from_secs(90);
    while Instant::now() < end {
        unsafe {
            MsgWaitForMultipleObjects(None, false, 500, QS_ALLINPUT);
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                match msg.message {
                    m if m == WM_APP + 1 => {
                        make_window("cc-wins live dialog", Some(main));
                    }
                    m if m == WM_APP + 2 => std::thread::sleep(Duration::from_secs(msg.wParam.0 as u64)),
                    m if m == WM_APP + 3 => return,
                    m if m == WM_APP + 4 => {
                        make_window("cc-wins live second", None);
                    }
                    _ => {
                        DispatchMessageW(&msg);
                    }
                }
            }
        }
    }
}

// ---------------------------------------------------------------- the test

struct Owned(Child);

impl Owned {
    fn tell(&mut self, command: &str) {
        let stdin = self.0.stdin.as_mut().expect("piped");
        let _ = writeln!(stdin, "{command}").and_then(|()| stdin.flush());
    }
}

impl Drop for Owned {
    fn drop(&mut self) {
        // Only ever a process this test started.
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[derive(Default)]
struct Checks {
    failed: Vec<String>,
}

impl Checks {
    fn check(&mut self, name: &str, ok: bool) {
        println!("{} {name}", if ok { "ok  " } else { "FAIL" });
        if !ok {
            self.failed.push(name.into());
        }
    }
}

thread_local! {
    static TIMERS_SEEN: Cell<usize> = const { Cell::new(0) };
}

fn pump_for(time: Duration) {
    pump_until(time, || false);
}

/// Pumps messages until `done` or the time is up. Returns whether `done` came true.
fn pump_until(time: Duration, mut done: impl FnMut() -> bool) -> bool {
    let end = Instant::now() + time;
    loop {
        let mut msg = MSG::default();
        unsafe {
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                if msg.message == WM_TIMER {
                    TIMERS_SEEN.set(TIMERS_SEEN.get() + 1);
                }
                DispatchMessageW(&msg);
            }
        }
        if done() {
            return true;
        }
        if Instant::now() >= end {
            return false;
        }
        unsafe { MsgWaitForMultipleObjects(None, false, 10, QS_ALLINPUT) };
    }
}

fn hwnd(h: isize) -> HWND {
    HWND(h as *mut c_void)
}

fn pid_of(h: isize) -> u32 {
    let mut pid = 0;
    unsafe { GetWindowThreadProcessId(hwnd(h), Some(&mut pid)) };
    pid
}

fn foreground() -> isize {
    unsafe { GetForegroundWindow() }.0 as isize
}

fn find(t: &Tracker, h: isize) -> Option<Win> {
    t.windows().into_iter().find(|w| w.hwnd == h)
}

fn monitors() -> Vec<(isize, RECT)> {
    unsafe extern "system" fn add(m: HMONITOR, _: HDC, _: *mut RECT, list: LPARAM) -> BOOL {
        let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        unsafe {
            let _ = GetMonitorInfoW(m, &mut info);
            (*(list.0 as *mut Vec<(isize, RECT)>)).push((m.0 as isize, info.rcWork));
        }
        BOOL(1)
    }
    let mut list: Vec<(isize, RECT)> = Vec::new();
    unsafe {
        let _ = EnumDisplayMonitors(None, None, Some(add), LPARAM(&raw mut list as isize));
    }
    list
}

fn system_icon(id: PCWSTR) -> Option<cc_base::Image> {
    cc_base::Image::from_hicon(unsafe { LoadIconW(None, id) }.ok()?)
}

/// Open, minimize, restore, move across monitors: the same for every window of ours.
fn exercise(c: &mut Checks, t: &Tracker, name: &str, h: isize) {
    let second = Duration::from_secs(2);
    let started = Instant::now();
    activate(h);
    let took = started.elapsed();
    let ok = pump_until(second, || t.active() == Some(h) && foreground() == h);
    c.check(&format!("{name}: activate from the background ({took:?} in the call)"), ok);

    minimize(h);
    let ok = pump_until(second, || find(t, h).is_some_and(|w| w.minimized) && t.active() != Some(h));
    c.check(&format!("{name}: minimize is reported, not active"), ok);

    activate(h);
    let ok = pump_until(second, || find(t, h).is_some_and(|w| !w.minimized) && foreground() == h);
    c.check(&format!("{name}: activate restores a minimized window"), ok && t.active() == Some(h));

    let home = unsafe { MonitorFromWindow(hwnd(h), MONITOR_DEFAULTTONEAREST) }.0 as isize;
    let mut before = RECT::default();
    unsafe {
        let _ = GetWindowRect(hwnd(h), &mut before);
    }
    let flags = SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS;
    for (monitor, work) in monitors().into_iter().filter(|m| m.0 != home) {
        unsafe {
            let _ = SetWindowPos(hwnd(h), None, work.left + 60, work.top + 60, 0, 0, flags);
        }
        let started = Instant::now();
        let ok = pump_until(second, || find(t, h).is_some_and(|w| w.monitor == monitor));
        c.check(&format!("{name}: move to monitor {monitor:#x} noticed ({:?})", started.elapsed()), ok);
    }
    unsafe {
        let _ = SetWindowPos(hwnd(h), None, before.left, before.top, 0, 0, flags);
    }
    pump_for(Duration::from_millis(300));
}

#[test]
#[ignore]
fn live() {
    unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.ok().expect("COM");
    let previous = foreground();
    let second = Duration::from_secs(2);
    let mut c = Checks::default();

    let calls = Arc::new(AtomicUsize::new(0));
    let counter = calls.clone();
    let started = Instant::now();
    let t = Tracker::start(Arc::new(move |()| {
        counter.fetch_add(1, Ordering::Relaxed);
    }))
    .expect("tracker");
    println!("listed {} windows in {:?}", t.windows().len(), started.elapsed());
    for w in t.windows() {
        println!("     {:#x} {:?} {} {:?}", w.hwnd, w.title, w.exe.display(), w.aumid);
    }

    let mine = make_window("cc-wins our own window", None);
    pump_for(Duration::from_millis(400));
    c.check("our own process's window is not listed", find(&t, mine.0 as isize).is_none());
    unsafe {
        let _ = DestroyWindow(mine);
    }

    // ---- a window of another process
    let mut child = Owned(
        Command::new(std::env::current_exe().expect("exe"))
            .args(["--ignored", "--exact", "child_window", "--nocapture"])
            .env(CHILD_ENV, "1")
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .spawn()
            .expect("child"),
    );
    let pid = child.0.id();
    let title = title_of_child(pid);
    let mut h = 0;
    pump_until(Duration::from_secs(5), || {
        h = t.windows().iter().find(|w| w.title == title).map_or(0, |w| w.hwnd);
        h != 0
    });
    assert!(h != 0 && pid_of(h) == pid, "the child's window did not appear");
    let w = find(&t, h).expect("listed");
    c.check("child: listed with its exe", Some(w.exe) == std::env::current_exe().ok() && w.aumid.is_none());
    exercise(&mut c, &t, "child", h);

    // ---- flashing
    activate(previous);
    pump_for(Duration::from_millis(500));
    child.tell("flash");
    let ok = pump_until(second, || find(&t, h).is_some_and(|w| w.flashing));
    c.check("flash is reported", ok);
    pump_for(Duration::from_secs(2));
    c.check("flashing stays until looked at", find(&t, h).is_some_and(|w| w.flashing));
    child.tell("stopflash");
    pump_for(Duration::from_millis(600));
    println!("     after FLASHW_STOP without activation: flashing = {:?}", find(&t, h).map(|w| w.flashing));
    activate(h);
    let ok = pump_until(second, || find(&t, h).is_some_and(|w| !w.flashing) && t.active() == Some(h));
    c.check("activating clears flashing", ok);

    // ---- many title changes
    pump_for(Duration::from_millis(500));
    let before = calls.load(Ordering::Relaxed);
    child.tell("spam 400");
    let started = Instant::now();
    pump_until(Duration::from_secs(8), || find(&t, h).is_some_and(|w| w.title.ends_with("#399")));
    let seconds = started.elapsed().as_secs_f64();
    let n = calls.load(Ordering::Relaxed) - before;
    c.check(&format!("400 titles in {seconds:.1}s gave {n} callbacks"), n > 3 && (n as f64) <= seconds * 10.0 + 1.0);
    c.check("the last title is kept", find(&t, h).is_some_and(|w| w.title.ends_with("#399")));
    pump_for(Duration::from_millis(500));
    TIMERS_SEEN.set(0);
    let before = calls.load(Ordering::Relaxed);
    pump_for(Duration::from_millis(1500));
    let (timers, extra) = (TIMERS_SEEN.get(), calls.load(Ordering::Relaxed) - before);
    println!("     idle 1.5s: {timers} WM_TIMER on this thread, {extra} callbacks (other apps may add some)");

    // ---- a dialog
    child.tell("dialog");
    pump_for(Duration::from_millis(700));
    let dialog = unsafe { FindWindowW(w!("cc-wins.live"), w!("cc-wins live dialog")) }.map_or(0, |d| d.0 as isize);
    c.check("an owned dialog gets no button", dialog != 0 && find(&t, dialog).is_none());
    activate(previous);
    pump_for(Duration::from_millis(400));
    activate(h);
    let ok = pump_until(second, || foreground() == dialog && t.active() == Some(h));
    c.check("activating the app focuses its dialog, and the app is the active one", ok);
    close(dialog);
    pump_for(Duration::from_millis(500));

    let image = icon(h, 24);
    c.check("child: the icon the window set", image.is_some() && image == system_icon(IDI_SHIELD));

    // ---- our own window in front
    activate(h);
    c.check("the helper is active again", pump_until(second, || t.active() == Some(h)));
    let mine = make_window("cc-wins our own window", None);
    pump_for(Duration::from_millis(300));
    activate(mine.0 as isize);
    pump_for(Duration::from_millis(500));
    let kept = foreground() == mine.0 as isize && t.active() == Some(h);
    c.check("while our own window has the focus, the app before it stays active", kept);
    unsafe {
        let _ = DestroyWindow(mine);
    }

    // ---- cloaked, as on another virtual desktop
    child.tell("second");
    let place = |t: &Tracker, title: &str| t.windows().iter().position(|w| w.title.starts_with(title));
    let ok = pump_until(second, || place(&t, "cc-wins live second").is_some());
    c.check("a second window of the app is listed", ok);
    child.tell("cloak 1");
    c.check("a cloaked window is left out", pump_until(second, || find(&t, h).is_none()));
    child.tell("cloak 0");
    let ok = pump_until(second, || find(&t, h).is_some());
    let order = place(&t, "cc-wins live test") < place(&t, "cc-wins live second");
    c.check("uncloaked, it returns to its old place", ok && order);
    let other = unsafe { FindWindowW(w!("cc-wins.live"), w!("cc-wins live second")) };
    close(other.map_or(0, |w| w.0 as isize));
    pump_for(Duration::from_millis(300));

    // ---- a window that does not respond
    activate(previous);
    pump_for(Duration::from_millis(300));
    child.tell("hang 16");
    pump_for(Duration::from_millis(200));
    unsafe {
        // Something in its queue, so that Windows notices it is not being read.
        let _ = PostMessageW(Some(hwnd(h)), WM_NULL, WPARAM(0), LPARAM(0));
    }
    pump_for(Duration::from_millis(5500));
    c.check("child is hung", unsafe { IsHungAppWindow(hwnd(h)) }.as_bool());
    c.check("hung window stays listed", find(&t, h).is_some());
    let started = Instant::now();
    let image = icon(h, 24);
    let took = started.elapsed();
    let ok = image == system_icon(IDI_APPLICATION) && took < Duration::from_millis(100);
    c.check(&format!("hung window: its class icon instead, in {took:?}"), ok);

    for round in ["hung", "hung, minimized"] {
        activate(previous);
        pump_for(Duration::from_millis(300));
        if round == "hung, minimized" {
            let started = Instant::now();
            minimize(h);
            let took = started.elapsed();
            let ok = pump_until(second, || find(&t, h).is_some_and(|w| w.minimized));
            c.check(&format!("{round}: minimize works and is reported ({took:?})"), ok);
            pump_for(Duration::from_millis(300));
        }
        let started = Instant::now();
        activate(h);
        let took = started.elapsed();
        pump_for(Duration::from_millis(700));
        let front = foreground();
        let mut class = [0u16; 64];
        unsafe { GetClassNameW(hwnd(front), &mut class) };
        let class = cc_base::from_wide(&class);
        let iconic = unsafe { IsIconic(hwnd(h)) }.as_bool();
        println!("     {round}: foreground class {class:?}, iconic {iconic}, activate took {took:?}");
        let forward = front == h || class == "Ghost";
        c.check(&format!("{round}: brought forward"), forward && took < Duration::from_millis(100));
        let listed = find(&t, h).is_some_and(|w| !w.minimized);
        c.check(&format!("{round}: reported restored and active"), listed && t.active() == Some(h));
        c.check(
            &format!("{round}: still listed once"),
            t.windows().iter().filter(|w| pid_of(w.hwnd) == pid).count() == 1,
        );
    }

    // ---- recovery, then close
    pump_until(Duration::from_secs(8), || !unsafe { IsHungAppWindow(hwnd(h)) }.as_bool());
    pump_for(Duration::from_millis(500));
    c.check("recovered: restored, as last asked", !unsafe { IsIconic(hwnd(h)) }.as_bool());
    close(h);
    c.check("close removes the window", pump_until(Duration::from_secs(4), || find(&t, h).is_none()));
    drop(child);

    match std::env::var_os("CC_WINS_NOTEPAD") {
        Some(exe) => notepad(&mut c, &t, std::path::Path::new(&exe)),
        None => println!("skip Notepad (CC_WINS_NOTEPAD not set)"),
    }
    if std::env::var_os("CC_WINS_CALC").is_some() {
        calculator(&mut c, &t);
    }

    activate(previous);
    pump_for(Duration::from_millis(300));
    c.check("the user's window has the focus again", foreground() == previous);
    assert!(c.failed.is_empty(), "failed: {:#?}", c.failed);
}

fn notepad(c: &mut Checks, t: &Tracker, exe: &std::path::Path) {
    let file = std::env::temp_dir().join(format!("cc-wins-{}.txt", std::process::id()));
    std::fs::write(&file, "cc-wins live test").expect("temp file");
    let process = Owned(Command::new(exe).arg(&file).spawn().expect("notepad"));
    let pid = process.0.id();
    let mut h = 0;
    pump_until(Duration::from_secs(5), || {
        h = t.windows().iter().find(|w| pid_of(w.hwnd) == pid).map_or(0, |w| w.hwnd);
        h != 0
    });
    c.check("Notepad appears", h != 0);
    if h != 0 {
        // It opens as "Untitled" and takes the file's name once loaded.
        let ok = pump_until(Duration::from_secs(3), || find(t, h).is_some_and(|w| w.title.contains("cc-wins-")));
        c.check("Notepad: the new title arrives", ok);
        let w = find(t, h).expect("listed");
        println!("     {:?} {} {:?}", w.title, w.exe.display(), w.aumid);
        c.check("Notepad: exe", w.exe.file_name() == exe.file_name());
        exercise(c, t, "Notepad", h);
        c.check("Notepad: icon", icon(h, 24).is_some());
        close(h);
        c.check("Notepad: close", pump_until(Duration::from_secs(4), || find(t, h).is_none()));
    }
    drop(process);
    let _ = std::fs::remove_file(file);
}

fn calculator(c: &mut Checks, t: &Tracker) {
    let running = || {
        let out = Command::new("tasklist").args(["/FI", "IMAGENAME eq CalculatorApp.exe", "/NH"]).output();
        out.is_ok_and(|o| String::from_utf8_lossy(&o.stdout).contains("CalculatorApp"))
    };
    if running() {
        println!("skip Calculator: the user has one open");
        return;
    }
    let before: Vec<isize> = t.windows().iter().map(|w| w.hwnd).collect();
    let is_calc = |w: &Win| w.aumid.as_deref().is_some_and(|a| a.contains("WindowsCalculator"));
    let _ =
        Command::new("explorer.exe").arg("shell:AppsFolder\\Microsoft.WindowsCalculator_8wekyb3d8bbwe!App").status();
    let mut h = 0;
    pump_until(Duration::from_secs(8), || {
        h = t.windows().iter().find(|w| is_calc(w) && !before.contains(&w.hwnd)).map_or(0, |w| w.hwnd);
        h != 0
    });
    c.check("Calculator appears with its AUMID", h != 0);
    if h == 0 {
        return;
    }
    let app_exe = |w: &Win| w.exe.file_name().is_some_and(|n| n.eq_ignore_ascii_case("CalculatorApp.exe"));
    let ok = pump_until(Duration::from_secs(3), || find(t, h).is_some_and(|w| app_exe(&w)));
    let w = find(t, h).expect("listed");
    println!("     {:?} {} {:?}", w.title, w.exe.display(), w.aumid);
    c.check("Calculator: the app's exe, not ApplicationFrameHost", ok);
    exercise(c, t, "Calculator", h);
    println!("     Calculator icon from the window: {:?}", icon(h, 24).map(|i| (i.w, i.h)));

    minimize(h);
    pump_for(Duration::from_secs(2));
    c.check("Calculator: stays listed while minimized", find(t, h).is_some_and(|w| w.minimized && app_exe(&w)));
    // A tracker that starts now finds the app's process while its window is detached from the frame.
    let late = Tracker::start(Arc::new(|()| {})).expect("second tracker");
    let w = find(&late, h);
    c.check("Calculator: exe found for an already minimized app", w.is_some_and(|w| app_exe(&w) && is_calc(&w)));
    drop(late);
    activate(h);
    pump_for(Duration::from_millis(700));
    c.check("Calculator: restored", find(t, h).is_some_and(|w| !w.minimized) && t.active() == Some(h));
    close(h);
    c.check("Calculator: close", pump_until(Duration::from_secs(4), || find(t, h).is_none()));
}

// ---------------------------------------------------------------- leaks

/// Handles, threads, private bytes, USER and GDI objects of this process.
fn usage() -> [usize; 5] {
    unsafe {
        let me = GetCurrentProcess();
        let mut handles = 0u32;
        let _ = GetProcessHandleCount(me, &mut handles);
        let mut threads = 0;
        if let Ok(snapshot) = CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0) {
            let mut entry = THREADENTRY32 { dwSize: size_of::<THREADENTRY32>() as u32, ..Default::default() };
            let mut more = Thread32First(snapshot, &mut entry).is_ok();
            while more {
                if entry.th32OwnerProcessID == std::process::id() {
                    threads += 1;
                }
                more = Thread32Next(snapshot, &mut entry).is_ok();
            }
            let _ = windows::Win32::Foundation::CloseHandle(HANDLE(snapshot.0));
        }
        let mut memory = PROCESS_MEMORY_COUNTERS_EX::default();
        let size = size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32;
        let _ = K32GetProcessMemoryInfo(me, (&raw mut memory).cast::<PROCESS_MEMORY_COUNTERS>(), size);
        let user = GetGuiResources(me, GR_USEROBJECTS) as usize;
        let gdi = GetGuiResources(me, GR_GDIOBJECTS) as usize;
        [handles as usize, threads, memory.PrivateUsage, user, gdi]
    }
}

#[test]
#[ignore]
fn start_drop_cycles() {
    unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.ok().expect("COM");
    let cycle = || {
        let t = Tracker::start(Arc::new(|()| {})).expect("tracker");
        pump_for(Duration::from_millis(30));
        for w in t.windows() {
            let _ = icon(w.hwnd, 24);
        }
        drop(t);
        pump_for(Duration::from_millis(5));
    };
    let print = |label: &str, [h, t, m, u, g]: [usize; 5]| {
        println!("{label}: handles {h}, threads {t}, private {} KB, USER {u}, GDI {g}", m / 1024);
    };
    (0..10).for_each(|_| cycle());
    print("after 10 warm-up cycles", usage());
    // Windows loads a few things once, at no fixed moment; a leak keeps growing batch after batch.
    let batches: Vec<[usize; 5]> = (1..=5)
        .map(|batch| {
            (0..100).for_each(|_| cycle());
            let now = usage();
            print(&format!("after {batch}00 more"), now);
            now
        })
        .collect();
    let (middle, last) = (batches[2], batches[4]);
    assert!(last[0] <= middle[0] + 3, "handles grow");
    assert!(last[1] <= middle[1] + 1, "threads grow");
    assert!(last[2] <= middle[2] + 256 * 1024, "private memory grows");
    assert!(last[3] <= middle[3] + 2 && last[4] <= middle[4] + 2, "USER or GDI objects grow");
}
