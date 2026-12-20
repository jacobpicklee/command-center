//! Watching and placing the windows of another process. Safe at any time: it happens on a desktop of its own, which
//! nobody sees and which goes away with the test.

use std::io::{BufRead, Write};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use cc_wins::{Bounds, Moved, ProcessWindows, bounds, main_window, place};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::StationsAndDesktops::{
    CloseDesktop, CreateDesktopW, DESKTOP_CONTROL_FLAGS, HDESK, OpenDesktopW, SetThreadDesktop,
};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{HSTRING, w};

const DESKTOP: &str = "CC_WINS_DESKTOP";
/// GENERIC_ALL
const ALL: u32 = 0x1000_0000;

unsafe extern "system" fn procedure(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe { DefWindowProcW(h, m, w, l) }
}

fn window(class: windows::core::PCWSTR, ex: WINDOW_EX_STYLE, owner: Option<HWND>, at: i32) -> HWND {
    let style = WS_OVERLAPPEDWINDOW | WS_VISIBLE;
    unsafe { CreateWindowExW(ex, class, w!("test"), style, at, at, 300, 200, owner, None, None, None) }.expect("window")
}

/// Run by the test below as a second process: shows a window when told to, and moves it.
#[test]
fn other_process() {
    let Ok(name) = std::env::var(DESKTOP) else { return };
    let work = move || {
        unsafe {
            let desktop = OpenDesktopW(&HSTRING::from(name), DESKTOP_CONTROL_FLAGS(0), false, ALL).expect("desktop");
            SetThreadDesktop(desktop).expect("other desktop");
        }
        let class = w!("cc-wins.process");
        unsafe {
            RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(procedure), lpszClassName: class, ..Default::default() })
        };
        let (send, orders) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            for line in std::io::stdin().lock().lines().map_while(Result::ok) {
                let _ = send.send(line);
            }
        });
        let mut main = None;
        let end = Instant::now() + Duration::from_secs(20);
        while Instant::now() < end {
            pump();
            match orders.recv_timeout(Duration::from_millis(5)).as_deref() {
                Ok("show") => {
                    // None of these three is what the user would call the program's window.
                    window(class, WS_EX_TOOLWINDOW, None, 10);
                    window(w!("#32770"), Default::default(), None, 20);
                    let window_of_ours = window(class, Default::default(), None, 40);
                    window(class, Default::default(), Some(window_of_ours), 30);
                    main = Some(window_of_ours);
                }
                Ok("move") => unsafe {
                    SetWindowPos(main.expect("window"), None, 70, 80, 400, 300, SWP_NOZORDER).expect("moved");
                },
                Ok("maximize") => unsafe {
                    let _ = ShowWindow(main.expect("window"), SW_MAXIMIZE);
                },
                Ok("minimize") => unsafe {
                    let _ = ShowWindow(main.expect("window"), SW_MINIMIZE);
                },
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
                _ => return,
            }
        }
    };
    std::thread::spawn(work).join().expect("the other process");
}

fn pump() {
    let mut msg = MSG::default();
    unsafe {
        while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
            DispatchMessageW(&msg);
        }
    }
}

fn wait(what: &str, mut done: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(10);
    while !done() {
        assert!(Instant::now() < end, "timed out: {what}");
        pump();
        std::thread::sleep(Duration::from_millis(5));
    }
}

struct Other(Child);

impl Other {
    fn tell(&mut self, order: &str) {
        writeln!(self.0.stdin.as_mut().expect("piped"), "{order}").expect("told");
    }
}

impl Drop for Other {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

struct Desktop(HDESK);

impl Drop for Desktop {
    fn drop(&mut self) {
        let _ = unsafe { CloseDesktop(self.0) };
    }
}

#[test]
fn follows_and_places_the_window_of_a_process() {
    if std::env::var_os(DESKTOP).is_some() {
        return;
    }
    let name = format!("cc-wins-test-{}", std::process::id());
    let desktop = unsafe { CreateDesktopW(&HSTRING::from(&name), None, None, DESKTOP_CONTROL_FLAGS(0), ALL, None) };
    let desktop = Desktop(desktop.expect("a desktop of our own"));
    let handle = desktop.0.0 as isize;
    // A thread of its own: the desktop belongs to the thread.
    std::thread::spawn(move || {
        unsafe { SetThreadDesktop(HDESK(handle as *mut _)) }.expect("our desktop");
        steps(&name);
    })
    .join()
    .expect("every step");
}

fn steps(desktop: &str) {
    let exe = std::env::current_exe().expect("our path");
    let mut command = Command::new(exe);
    command.args(["--exact", "other_process"]).env(DESKTOP, desktop).stdin(Stdio::piped()).stdout(Stdio::null());
    let mut other = Other(command.spawn().expect("second process"));
    let pid = other.0.id();

    let news: Arc<Mutex<Vec<Moved>>> = Arc::default();
    let heard = news.clone();
    let watch = ProcessWindows::watch(pid, Arc::new(move |m| heard.lock().unwrap().push(m))).expect("watch");
    assert_eq!(main_window(pid), None, "no window yet");
    assert!(ProcessWindows::watch(0, Arc::new(|_| {})).is_err(), "never every process");

    other.tell("show");
    wait("the window", || !news.lock().unwrap().is_empty());
    let main = main_window(pid).expect("a main window");
    assert_eq!(bounds(main), Some(Bounds { x: 40, y: 40, w: 300, h: 200 }));
    wait("all news of it", || news.lock().unwrap().iter().any(|m| m.hwnd == main));
    assert!(news.lock().unwrap().iter().all(|m| *m == Moved { hwnd: main, by_user: false }), "only the main window");

    let target = Bounds { x: 0, y: 0, w: 500, h: 400 };
    place(main, target);
    wait("placed", || bounds(main) == Some(target));

    news.lock().unwrap().clear();
    other.tell("move");
    wait("moved by itself", || bounds(main) == Some(Bounds { x: 70, y: 80, w: 400, h: 300 }));
    wait("news of that", || news.lock().unwrap().contains(&Moved { hwnd: main, by_user: false }));

    other.tell("maximize");
    wait("maximized", || news.lock().unwrap().contains(&Moved { hwnd: main, by_user: true }));
    other.tell("minimize");
    wait("minimized", || bounds(main).is_none());
    assert_eq!(main_window(pid), Some(main), "still found, to bring it back");

    // Nothing is heard after dropping it.
    drop(watch);
    pump();
    news.lock().unwrap().clear();
    other.tell("move");
    wait("moved again", || bounds(main).is_some() || main_window(pid).is_some());
    std::thread::sleep(Duration::from_millis(100));
    pump();
    assert!(news.lock().unwrap().is_empty());

    drop(other);
    assert_eq!((main_window(pid), bounds(main)), (None, None), "gone");
}
