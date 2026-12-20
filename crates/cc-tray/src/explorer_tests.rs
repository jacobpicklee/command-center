//! Against windows of our own on other threads, standing in for an Explorer in trouble.

use super::*;
use std::sync::mpsc;
use std::time::{Duration, Instant};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DestroyWindow, DispatchMessageW, GetMessageW, HWND_MESSAGE, MSG, WM_GETTEXTLENGTH, WM_NULL,
};

/// A message-only window with a 6-letter title. It stops answering after `busy` was sent.
fn stand_in() -> (HWND, mpsc::Sender<Duration>) {
    let (made, window) = mpsc::channel();
    let (busy, wait) = mpsc::channel::<Duration>();
    std::thread::spawn(move || unsafe {
        let parent = Some(HWND_MESSAGE);
        let h = CreateWindowExW(
            Default::default(),
            w!("STATIC"),
            w!("answer"),
            Default::default(),
            0,
            0,
            0,
            0,
            parent,
            None,
            None,
            None,
        )
        .unwrap();
        made.send(h.0 as usize).unwrap();
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            if let Ok(time) = wait.try_recv() {
                std::thread::sleep(time);
                let _ = DestroyWindow(h);
                return;
            }
            DispatchMessageW(&msg);
        }
    });
    (HWND(window.recv().unwrap() as *mut _), busy)
}

fn ask(to: HWND, timeout_ms: u32) -> Option<isize> {
    send(to, WM_GETTEXTLENGTH, WPARAM(0), LPARAM(0), timeout_ms)
}

#[test]
fn returns_the_answer() {
    let (window, _busy) = stand_in();
    assert_eq!(ask(window, 1000), Some(6));
}

#[test]
fn gives_up_on_a_busy_window_and_notices_its_end() {
    let (window, busy) = stand_in();
    busy.send(Duration::from_millis(600)).unwrap();
    unsafe { PostMessageW(Some(window), WM_NULL, WPARAM(0), LPARAM(0)) }.unwrap();
    std::thread::sleep(Duration::from_millis(50));
    let started = Instant::now();
    assert_eq!(ask(window, 200), None);
    assert!(started.elapsed() < Duration::from_millis(400));
    // Explorer ends while we wait: no need to sit out the whole timeout.
    assert_eq!(ask(window, 5000), None);
    assert!(started.elapsed() < Duration::from_millis(2000));
    assert_eq!(ask(window, 5000), None);
}

#[test]
fn finds_the_real_tray() {
    let explorer = Explorer::default();
    let Some(window) = explorer.window() else { return };
    assert_eq!(exe_name(pid_of(window)).as_deref(), Some("explorer.exe"));
    assert_eq!(explorer.window(), Some(window));
    // A handle that was reused by another program must not be trusted.
    explorer.pid.set(1);
    assert_eq!(explorer.window(), Some(window));
}
