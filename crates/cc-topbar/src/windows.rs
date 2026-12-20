//! Which window each bar names.

use cc_core::Image;
use cc_wins::Win;
use windows::Win32::Foundation::{HWND, LPARAM};
use windows::Win32::UI::WindowsAndMessaging::EnumWindows;
use windows::core::BOOL;

/// Windows by when they were last active, newest first.
#[derive(Default)]
pub struct Recent(Vec<isize>);

impl Recent {
    /// Nobody tells what was active before we started, but windows lie on top of each other in that order.
    pub fn from_desktop() -> Recent {
        unsafe extern "system" fn add(hwnd: HWND, list: LPARAM) -> BOOL {
            let list = unsafe { &mut *(list.0 as *mut Vec<isize>) };
            list.push(hwnd.0 as isize);
            true.into()
        }
        let mut list = Vec::new();
        let _ = unsafe { EnumWindows(Some(add), LPARAM(&raw mut list as isize)) };
        Recent(list)
    }

    pub fn update(&mut self, open: &[Win], active: Option<isize>) {
        if let Some(active) = active {
            self.0.retain(|h| *h != active);
            self.0.insert(0, active);
        }
        self.0.retain(|h| open.iter().any(|w| w.hwnd == *h));
    }

    /// The active window on `monitor`, or the last one there that still shows.
    pub fn on<'a>(&self, monitor: isize, open: &'a [Win]) -> Option<&'a Win> {
        let mut windows = self.0.iter().filter_map(|h| open.iter().find(|w| w.hwnd == *h));
        windows.find(|w| w.monitor == monitor && !w.minimized)
    }
}

/// Blocks, so call it from a worker. Store apps often set no icon on their window, but the shell knows it by
/// the app's id.
pub fn icon(hwnd: isize, aumid: Option<String>, px: u32) -> Option<Image> {
    cc_wins::icon(hwnd, px).or_else(|| {
        let app = cc_apps::App { id: aumid?, name: String::new(), exe: None, kind: cc_apps::AppKind::Shell };
        cc_apps::icon(&app, px)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn win(hwnd: isize, monitor: isize) -> Win {
        Win {
            hwnd,
            title: String::new(),
            exe: Default::default(),
            aumid: None,
            monitor,
            minimized: false,
            flashing: false,
        }
    }

    #[test]
    fn each_monitor_keeps_its_last_active_window() {
        let mut open = vec![win(1, 10), win(2, 10), win(3, 20)];
        let mut recent = Recent::default();
        let on = |r: &Recent, monitor, open: &[Win]| r.on(monitor, open).map(|w| w.hwnd);
        for active in [Some(1), Some(2), Some(3), None] {
            recent.update(&open, active);
        }
        assert_eq!((on(&recent, 10, &open), on(&recent, 20, &open), on(&recent, 30, &open)), (Some(2), Some(3), None));
        open[1].minimized = true;
        assert_eq!(on(&recent, 10, &open), Some(1), "the one before a minimized window");
        open[1].minimized = false;
        open[1].monitor = 20;
        assert_eq!(on(&recent, 20, &open), Some(3), "moving a window does not make it active");
        open.remove(2);
        recent.update(&open, None);
        assert_eq!((on(&recent, 10, &open), on(&recent, 20, &open)), (Some(1), Some(2)));
        assert_eq!(recent.0.len(), 2, "closed windows are forgotten");
    }
}
