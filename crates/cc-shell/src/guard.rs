//! A second, tiny process that outlives a crash of the first and cleans up after it.
//!
//! The app starts `--guard start <pid> <hwnd> <process handle> <event handle>`. That process starts the
//! guard itself, the same without `start`, and ends. Both handles are inherited, so the guard cannot miss
//! an early crash or mistake a reused process id for us. The event means "clean exit". The app in turn
//! watches the guard and replaces it if somebody ends it.

mod child;
mod restart;

use crate::taskbar::{self, saved};
use cc_base::{log, no_panic};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{HANDLE, HWND, LPARAM, WAIT_OBJECT_0, WAIT_TIMEOUT, WPARAM};
use windows::Win32::System::Threading::{
    CreateEventW, INFINITE, SetEvent, TerminateProcess, WaitForMultipleObjects, WaitForSingleObject,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetSystemMetrics, GetWindowThreadProcessId, SM_SHUTTINGDOWN, SMTO_ABORTIFHUNG, SendMessageTimeoutW, WM_NULL,
};
use windows::core::{Error, Owned, Result};

const CHECK_MS: u32 = 5_000;
const MISSES: u32 = 4;
const ANSWER_MS: u32 = 2_000;
/// What a hung app's exit code says.
const HUNG: u32 = 0x1000_0000;

pub use crate::crash::install as install_crash_handlers;

/// The app's side. Drop it last on a clean exit; leaving in any other way counts as a crash.
pub struct Guard {
    clean: Arc<Shared>,
    watcher: Option<JoinHandle<()>>,
}

struct Shared(Owned<HANDLE>);
// A kernel handle may be used and closed on any thread.
unsafe impl Send for Shared {}
unsafe impl Sync for Shared {}

impl Guard {
    /// `main_hwnd` must belong to the UI thread: if it stops answering, the guard ends the process.
    pub fn spawn(main_hwnd: HWND) -> Result<Self> {
        crate::keys::set_ui(main_hwnd);
        let clean = Arc::new(Shared(unsafe { Owned::new(CreateEventW(None, true, false, None)?) }));
        let launcher = Shared(child::start_launcher(main_hwnd.0 as isize, *clean.0)?);
        let (hwnd, event) = (main_hwnd.0 as isize, clean.clone());
        // Built first: if the thread cannot start, dropping this sends the new guard away.
        let mut this = Guard { clean, watcher: None };
        let watcher = thread::Builder::new()
            .name("guard-watch".into())
            .stack_size(128 * 1024)
            .spawn(move || no_panic((), || keep_guarded(hwnd, &event, launcher)))?;
        this.watcher = Some(watcher);
        Ok(this)
    }
}

impl Drop for Guard {
    fn drop(&mut self) {
        // Unwinding out of `main` is a crash, so let the guard see it as one.
        if thread::panicking() {
            return;
        }
        unsafe {
            let _ = SetEvent(*self.clean.0);
        }
        if let Some(watcher) = self.watcher.take() {
            let _ = watcher.join();
        }
    }
}

/// Starts a new guard whenever the current one ends before we do. If guards keep dying there is no
/// safety net left, so the taskbar goes back to normal while we still can.
fn keep_guarded(hwnd: isize, clean: &Shared, mut launcher: Shared) {
    let mut quick_deaths = 0;
    loop {
        let started = Instant::now();
        if !ended(*launcher.0, clean) {
            return;
        }
        // The launcher just handed over; from here on the guard itself is watched.
        match child::launched_guard(*launcher.0) {
            Ok(guard) if !ended(*guard, clean) => return,
            Ok(_) => {}
            Err(e) => log!("no guard was started: {e}"),
        }
        quick_deaths = if started.elapsed() < Duration::from_secs(60) { quick_deaths + 1 } else { 1 };
        log!("the guard process ended, quick deaths: {quick_deaths}");
        let next = if quick_deaths < 5 { child::start_launcher(hwnd, *clean.0) } else { Err(Error::empty()) };
        match next {
            Ok(next) => launcher = Shared(next),
            Err(e) => {
                log!("running without a guard ({e}), so the taskbar goes back to normal");
                if let Err(e) = give_taskbar_back(std::process::id()) {
                    log!("could not restore the taskbar: {e}");
                }
                return;
            }
        }
    }
}

/// Waits for `process` to end. False if we are the ones leaving.
fn ended(process: HANDLE, clean: &Shared) -> bool {
    let event = unsafe { WaitForMultipleObjects(&[*clean.0, process], false, INFINITE) };
    event.0 == WAIT_OBJECT_0.0 + 1
}

/// Entry point of the guard process. `args` may start with `--guard` or just after it.
pub fn run(args: &[String]) -> i32 {
    no_panic(3, || match parse_args(args) {
        Some((true, args)) => child::launch_guard(args),
        Some((false, args)) => App::new(args).watch(),
        None => 2,
    })
}

/// The process being guarded.
struct App {
    pid: u32,
    hwnd: isize,
    process: Owned<HANDLE>,
    clean: Owned<HANDLE>,
}

impl App {
    fn new([pid, hwnd, process, clean]: [isize; 4]) -> App {
        let handle = |h: isize| unsafe { Owned::new(HANDLE(h as _)) };
        App { pid: pid as u32, hwnd, process: handle(process), clean: handle(clean) }
    }

    fn watch(&self) -> i32 {
        let mut misses = 0;
        loop {
            let event = unsafe { WaitForMultipleObjects(&[*self.clean, *self.process], false, CHECK_MS) };
            if event == WAIT_OBJECT_0 {
                return self.after_clean_exit();
            } else if event.0 == WAIT_OBJECT_0.0 + 1 {
                break;
            } else if event != WAIT_TIMEOUT {
                return 4; // bad handles; the app starts another guard
            }
            misses = if self.answers() { 0 } else { misses + 1 };
            if misses >= MISSES {
                log!("{} stopped answering, ending it", self.pid);
                unsafe {
                    let _ = TerminateProcess(*self.process, HUNG);
                }
                self.wait(5_000);
                break;
            }
        }
        log!("{} did not exit cleanly", self.pid);
        self.bring_taskbar_back();
        restart::app();
        0
    }

    /// A clean exit restored the taskbar itself. If it did not, do it once the process is gone.
    fn after_clean_exit(&self) -> i32 {
        self.wait(10_000);
        if saved::read(&saved::path()).is_some_and(|s| s.pid == self.pid || s.pid == saved::NOBODY) {
            self.wait(INFINITE);
            self.bring_taskbar_back();
        }
        0
    }

    fn wait(&self, ms: u32) {
        unsafe { WaitForSingleObject(*self.process, ms) };
    }

    /// Also false when the window is gone although the process lives on: its UI is dead.
    fn answers(&self) -> bool {
        let hwnd = HWND(self.hwnd as _);
        let mut pid = 0;
        unsafe {
            GetWindowThreadProcessId(hwnd, Some(&mut pid));
            pid == self.pid
                && SendMessageTimeoutW(hwnd, WM_NULL, WPARAM(0), LPARAM(0), SMTO_ABORTIFHUNG, ANSWER_MS, None).0 != 0
        }
    }

    /// Explorer may be down or frozen too, so keep trying for a minute. After that the state file stays
    /// for the next start.
    fn bring_taskbar_back(&self) {
        for attempt in 0..60 {
            match give_taskbar_back(self.pid) {
                Ok(()) => return log!("taskbar is back, attempt {}", attempt + 1),
                Err(e) if attempt % 20 == 0 => log!("could not restore the taskbar yet: {e}"),
                Err(_) => {}
            }
            thread::sleep(Duration::from_secs(1));
        }
    }
}

/// Restores the taskbar on behalf of the app `pid`, unless another running instance has it.
pub(crate) fn give_taskbar_back(pid: u32) -> Result<()> {
    if may_restore(saved::read(&saved::path()).map(|s| s.pid), pid, taskbar::has_owner()) {
        taskbar::restore()
    } else {
        Ok(())
    }
}

fn may_restore(saved_by: Option<u32>, app: u32, has_owner: bool) -> bool {
    // `NOBODY`: a restore began and did not finish.
    saved_by == Some(app) || saved_by == Some(saved::NOBODY) || !has_owner
}

fn shutting_down() -> bool {
    unsafe { GetSystemMetrics(SM_SHUTTINGDOWN) != 0 }
}

/// The numbers, and whether this process is only the launcher.
fn parse_args(args: &[String]) -> Option<(bool, [isize; 4])> {
    let args = args.strip_prefix(&["--guard".to_string()]).unwrap_or(args);
    let (launcher, args) = match args.strip_prefix(&[child::START.to_string()]) {
        Some(rest) => (true, rest),
        None => (false, args),
    };
    let mut out = [0; 4];
    if args.len() != out.len() {
        return None;
    }
    for (o, a) in out.iter_mut().zip(args) {
        *o = a.parse().ok().filter(|&n: &isize| n != 0)?;
    }
    Some((launcher, out))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arguments() {
        let args = |s: &str| s.split_whitespace().map(String::from).collect::<Vec<_>>();
        assert_eq!(parse_args(&args("--guard 12 34 56 78")), Some((false, [12, 34, 56, 78])));
        assert_eq!(parse_args(&args("--guard start 12 34 56 78")), Some((true, [12, 34, 56, 78])));
        assert_eq!(parse_args(&args("12 -34 56 78")), Some((false, [12, -34, 56, 78])));
        for bad in ["", "--guard", "--guard 1 2", "--guard 1 2 3 4 5", "--guard 1 2 3 x", "--guard 0 2 3 4"] {
            assert_eq!(parse_args(&args(bad)), None, "{bad}");
        }
    }

    #[test]
    fn only_the_dead_apps_taskbar_is_restored() {
        assert!(may_restore(Some(5), 5, true), "hung app that will not die still owns it");
        assert!(may_restore(Some(5), 5, false));
        assert!(may_restore(Some(saved::NOBODY), 5, true), "half restored");
        assert!(may_restore(Some(9), 5, false), "stale file of an even older run");
        assert!(may_restore(None, 5, false));
        assert!(!may_restore(Some(9), 5, true), "another instance is alive");
        assert!(!may_restore(None, 5, true));
    }
}
