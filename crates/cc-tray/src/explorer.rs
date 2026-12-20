//! Explorer's own tray window, and passing messages on to it.

use crate::owner::{exe_name, pid_of};
use std::cell::Cell;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{
    FindWindowExW, ISMEX_NOSEND, ISMEX_SEND, InSendMessageEx, PostMessageW, SMTO_ABORTIFHUNG, SMTO_ERRORONEXIT,
    SendMessageTimeoutW, SendNotifyMessageW,
};
use windows::core::{PCWSTR, w};

pub const TRAY_CLASS: PCWSTR = w!("Shell_TrayWnd");

/// shell32 itself gives up on the tray after a few seconds, so we must answer before that.
const TIMEOUT_MS: u32 = 3000;

/// Finds the window again when Explorer restarts. It does not matter whether the window is visible.
#[derive(Default)]
pub struct Explorer {
    window: Cell<HWND>,
    pid: Cell<u32>,
}

impl Explorer {
    pub fn window(&self) -> Option<HWND> {
        let known = self.window.get();
        // The process is compared too, because Windows reuses window handles.
        if !known.is_invalid() && pid_of(known) == self.pid.get() {
            return Some(known);
        }
        let found = find();
        self.window.set(found.unwrap_or_default());
        self.pid.set(found.map_or(0, pid_of));
        found
    }

    /// Sends and waits for the answer. `None`: Explorer is not there, hung, or ended meanwhile.
    pub fn send(&self, msg: u32, w: WPARAM, l: LPARAM) -> Option<isize> {
        send(self.window()?, msg, w, l, TIMEOUT_MS)
    }

    /// Passes on a message the way it reached us, so a posted one stays posted.
    pub fn pass_on(&self, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
        let Some(to) = self.window() else { return LRESULT(0) };
        match unsafe { InSendMessageEx(None) } {
            ISMEX_NOSEND => _ = unsafe { PostMessageW(Some(to), msg, w, l) },
            how if how & ISMEX_SEND != 0 => return LRESULT(self.send(msg, w, l).unwrap_or(0)),
            _ => _ = unsafe { SendNotifyMessageW(to, msg, w, l) },
        }
        LRESULT(0)
    }
}

fn send(to: HWND, msg: u32, w: WPARAM, l: LPARAM, timeout_ms: u32) -> Option<isize> {
    let mut answer = 0;
    // Without SMTO_BLOCK, so other programs' messages to us still come in while we wait. Explorer's own
    // threads use the tray as well and would otherwise wait for each other.
    let flags = SMTO_ABORTIFHUNG | SMTO_ERRORONEXIT;
    let ok = unsafe { SendMessageTimeoutW(to, msg, w, l, flags, timeout_ms, Some(&mut answer)) };
    (ok.0 != 0).then_some(answer as isize)
}

fn find() -> Option<HWND> {
    let mut last = None;
    loop {
        last = Some(unsafe { FindWindowExW(None, last, TRAY_CLASS, PCWSTR::null()) }.ok()?);
        // Other tray hosts use the same class, and so do we.
        if exe_name(pid_of(last?)).as_deref() == Some("explorer.exe") {
            return last;
        }
    }
}

#[cfg(test)]
#[path = "explorer_tests.rs"]
mod tests;
