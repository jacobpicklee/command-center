//! Whether a fullscreen program covers the monitor a bar or a widget is on.
//!
//! Explorer has a notice for bars about this (`ABN_FULLSCREENAPP`), but for the same program it comes at some
//! times and not at others. So this looks at the windows, from front to back, until one of them decides.

use crate::PxRect;
use cc_base::no_panic;
use windows::Win32::Foundation::{HWND, LPARAM, RECT};
use windows::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, HMONITOR, MONITOR_DEFAULTTONEAREST, MONITOR_DEFAULTTONULL, MONITORINFO, MonitorFromWindow,
};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::BOOL;

/// Nothing a program shows is behind these.
pub const DESKTOP: [&str; 2] = ["Progman", "WorkerW"];
/// Alt+Tab and Task View.
const SWITCHER: &str = "XamlExplorerHostIslandWindow";
/// Parts of Windows that can cover everything for a moment, such as Alt+Tab and Start.
const SHELL: [&str; 2] = [SWITCHER, "Windows.UI.Core.CoreWindow"];

/// A window that can be seen.
struct Facts<'a> {
    class: &'a str,
    rect: PxRect,
    style: WINDOW_STYLE,
    ex_style: WINDOW_EX_STYLE,
    /// Most of it is on our monitor.
    here: bool,
    focused: bool,
    /// Belongs to another visible window, as dialogs do.
    owned: bool,
}

/// Whether the window in front is a fullscreen program, or Alt+Tab of Windows. For a keyboard hook, so it allocates
/// nothing and waits for nobody.
pub fn fullscreen_in_front() -> bool {
    unsafe {
        let front = GetForegroundWindow();
        if front.is_invalid() {
            return false;
        }
        let monitor = MonitorFromWindow(front, MONITOR_DEFAULTTONEAREST);
        let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        if !GetMonitorInfoW(monitor, &mut info).as_bool() {
            return false;
        }
        let mut class = ClassName::default();
        let facts = Facts::of(front, monitor, front, &mut class);
        facts.is_some_and(|f| f.class == SWITCHER || f.covered(info.rcMonitor.into()) == Some(true))
    }
}

/// Looks at the windows as they are now.
pub fn covers_monitor_of(bar: HWND) -> bool {
    let monitor = unsafe { MonitorFromWindow(bar, MONITOR_DEFAULTTONEAREST) };
    let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
    if !unsafe { GetMonitorInfoW(monitor, &mut info) }.as_bool() {
        return false;
    }
    let mut search =
        Search { monitor, rect: info.rcMonitor.into(), front: unsafe { GetForegroundWindow() }, answer: None };
    // Reports an error when `look` stops it early.
    let _ = unsafe { EnumWindows(Some(look), LPARAM(&raw mut search as isize)) };
    search.answer.unwrap_or(false)
}

struct Search {
    monitor: HMONITOR,
    rect: PxRect,
    front: HWND,
    answer: Option<bool>,
}

unsafe extern "system" fn look(h: HWND, search: LPARAM) -> BOOL {
    no_panic(BOOL(0), || {
        // SAFETY: the `Search` in `covers_monitor_of`, alive for the whole EnumWindows call.
        let search = unsafe { &mut *(search.0 as *mut Search) };
        search.answer = search.ask(h);
        search.answer.is_none().into()
    })
}

impl Search {
    fn ask(&self, h: HWND) -> Option<bool> {
        if !can_be_seen(h) {
            return None;
        }
        Facts::of(h, self.monitor, self.front, &mut ClassName::default())?.covered(self.rect)
    }
}

/// Unless something is in front of it.
pub fn can_be_seen(h: HWND) -> bool {
    unsafe { IsWindowVisible(h).as_bool() && !IsIconic(h).as_bool() && !is_cloaked(h) }
}

/// Cut off after 63 characters.
pub fn class_name(h: HWND) -> String {
    ClassName::default().of(h).to_string()
}

/// On another virtual desktop, or a Store app that is not really open.
fn is_cloaked(h: HWND) -> bool {
    let mut cloaked = 0u32;
    let got = unsafe { DwmGetWindowAttribute(h, DWMWA_CLOAKED, (&raw mut cloaked).cast(), 4) };
    got.is_ok() && cloaked != 0
}

/// The names that matter here are short and plain ASCII.
struct ClassName([u8; 64]);

impl Default for ClassName {
    fn default() -> ClassName {
        ClassName([0; 64])
    }
}

impl ClassName {
    fn of(&mut self, h: HWND) -> &str {
        let mut wide = [0u16; 64];
        let length = unsafe { GetClassNameW(h, &mut wide) }.max(0) as usize;
        for (to, &from) in self.0.iter_mut().zip(&wide) {
            *to = u8::try_from(from).ok().filter(u8::is_ascii).unwrap_or(b'?');
        }
        self.0.get(..length).and_then(|name| str::from_utf8(name).ok()).unwrap_or_default()
    }
}

impl Facts<'_> {
    /// `None` if the window is gone.
    fn of(h: HWND, monitor: HMONITOR, front: HWND, class: &mut ClassName) -> Option<Facts<'_>> {
        unsafe {
            let mut rect = RECT::default();
            GetWindowRect(h, &mut rect).ok()?;
            Some(Facts {
                class: class.of(h),
                rect: rect.into(),
                style: WINDOW_STYLE(GetWindowLongPtrW(h, GWL_STYLE) as u32),
                ex_style: WINDOW_EX_STYLE(GetWindowLongPtrW(h, GWL_EXSTYLE) as u32),
                here: MonitorFromWindow(h, MONITOR_DEFAULTTONULL) == monitor,
                focused: h == front,
                owned: GetWindow(h, GW_OWNER).is_ok_and(|o| IsWindowVisible(o).as_bool()),
            })
        }
    }

    /// Whether `monitor` is covered, going by this window. `None` if that depends on what is behind it.
    fn covered(&self, monitor: PxRect) -> Option<bool> {
        if DESKTOP.contains(&self.class) {
            return Some(false);
        }
        if SHELL.contains(&self.class) || self.rect.w <= 0 || self.rect.h <= 0 {
            return None;
        }
        let overlay = self.ex_style & (WS_EX_NOACTIVATE | WS_EX_TRANSPARENT | WS_EX_TOOLWINDOW) != WINDOW_EX_STYLE(0);
        if self.covers(monitor) && (self.focused || !overlay) {
            return Some(true);
        }
        // Something on top that does not take over, such as a small video or a dialog.
        let on_top = overlay || self.owned || self.ex_style.contains(WS_EX_TOPMOST);
        (self.here && !on_top).then_some(false)
    }

    fn covers(&self, monitor: PxRect) -> bool {
        let r = self.rect;
        // A maximized window sticks out on all sides. It covers the monitor while no bar has reserved space.
        let maximized = self.style.contains(WS_MAXIMIZE | WS_CAPTION) && r != monitor;
        !maximized
            && r.x <= monitor.x
            && r.y <= monitor.y
            && r.right() >= monitor.right()
            && r.bottom() >= monitor.bottom()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MONITOR: PxRect = PxRect::new(0, 0, 2560, 1440);
    const SMALL: PxRect = PxRect::new(800, 300, 1000, 900);

    const GAME: Facts = Facts {
        class: "Game",
        rect: MONITOR,
        style: WS_POPUP,
        ex_style: WINDOW_EX_STYLE(0),
        here: true,
        focused: false,
        owned: false,
    };
    const PROGRAM: Facts = Facts { class: "Program", rect: SMALL, style: WS_OVERLAPPEDWINDOW, ..GAME };
    const DESK: Facts = Facts { class: "Progman", ..GAME };

    fn covered(front_to_back: &[&Facts]) -> bool {
        front_to_back.iter().find_map(|w| w.covered(MONITOR)).unwrap_or(false)
    }

    #[test]
    fn the_frontmost_program_decides() {
        assert!(covered(&[&GAME, &PROGRAM, &DESK]));
        assert!(!covered(&[&PROGRAM, &GAME, &DESK]));
        assert!(!covered(&[&DESK, &GAME]));
        assert!(!covered(&[]));
    }

    #[test]
    fn programs_on_other_monitors_do_not_matter() {
        let elsewhere = Facts { rect: PxRect::new(2553, 0, 1000, 900), here: false, focused: true, ..PROGRAM };
        assert!(covered(&[&elsewhere, &GAME]));
        let game_elsewhere = Facts { rect: PxRect::new(2560, 0, 1920, 1080), here: false, ..GAME };
        assert!(!covered(&[&game_elsewhere, &DESK]));
        // One window over several monitors covers each of them.
        assert!(covered(&[&Facts { rect: PxRect::new(-1920, -400, 5560, 1920), here: false, ..GAME }]));
    }

    #[test]
    fn what_floats_on_top_does_not_matter() {
        let video = Facts { ex_style: WS_EX_TOPMOST, ..PROGRAM };
        let dialog = Facts { owned: true, ..PROGRAM };
        let tip = Facts { ex_style: WS_EX_TOOLWINDOW, ..PROGRAM };
        let alt_tab = Facts { class: SHELL[0], focused: true, ..GAME };
        let staging = Facts { rect: PxRect::default(), focused: true, ..PROGRAM };
        for w in [&video, &dialog, &tip, &alt_tab, &staging] {
            assert!(covered(&[w, &GAME]));
            assert!(!covered(&[w, &PROGRAM, &GAME]));
        }
    }

    #[test]
    fn an_overlay_is_no_fullscreen_program() {
        for ex_style in [WS_EX_NOACTIVATE, WS_EX_TRANSPARENT, WS_EX_TOOLWINDOW] {
            let overlay = Facts { ex_style: ex_style | WS_EX_TOPMOST, ..GAME };
            assert!(!covered(&[&overlay, &PROGRAM]));
            assert!(covered(&[&overlay, &GAME]));
            // Unless it is what is being used.
            assert!(covered(&[&Facts { focused: true, ..overlay }, &PROGRAM]));
        }
    }

    #[test]
    fn maximized_is_not_fullscreen() {
        let maximized = Facts {
            rect: PxRect::new(-8, -8, 2576, 1456),
            style: WS_OVERLAPPEDWINDOW | WS_MAXIMIZE,
            focused: true,
            ..PROGRAM
        };
        assert!(!covered(&[&maximized, &GAME]));
        // Some programs keep the frame in fullscreen, but then they fit exactly.
        assert!(covered(&[&Facts { rect: MONITOR, ..maximized }]));
        assert!(covered(&[&Facts { style: WS_POPUP | WS_MAXIMIZE, ..maximized }]));
    }
}
