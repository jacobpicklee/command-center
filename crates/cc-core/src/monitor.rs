use crate::PxRect;
use windows::Win32::Foundation::{LPARAM, POINT, RECT};
use windows::Win32::Graphics::Gdi::{
    EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint,
};
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::WindowsAndMessaging::{GetCursorPos, MONITORINFOF_PRIMARY};
use windows::core::BOOL;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Monitor {
    /// HMONITOR, comparable with `cc_wins::Win::monitor`. Changes when displays change.
    pub handle: isize,
    pub rect: PxRect,
    /// Without the space reserved by bars.
    pub work: PxRect,
    /// 1.0 at 100%.
    pub scale: f32,
    pub primary: bool,
}

/// All monitors, primary first, then left to right.
pub fn monitors() -> Vec<Monitor> {
    unsafe extern "system" fn add(m: HMONITOR, _: HDC, _: *mut RECT, list: LPARAM) -> BOOL {
        let list = unsafe { &mut *(list.0 as *mut Vec<Monitor>) };
        list.extend(describe(m));
        true.into()
    }
    let mut list: Vec<Monitor> = Vec::new();
    unsafe {
        let _ = EnumDisplayMonitors(None, None, Some(add), LPARAM(&raw mut list as isize));
    }
    list.sort_by_key(|m| (!m.primary, m.rect.x, m.rect.y));
    list
}

pub fn primary() -> Option<Monitor> {
    monitors().into_iter().next()
}

pub fn at_cursor() -> Option<Monitor> {
    let mut p = POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut p);
        describe(MonitorFromPoint(p, MONITOR_DEFAULTTONEAREST))
    }
}

fn describe(m: HMONITOR) -> Option<Monitor> {
    let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
    if !unsafe { GetMonitorInfoW(m, &mut info) }.as_bool() {
        return None;
    }
    let (mut dx, mut dy) = (96, 96);
    let _ = unsafe { GetDpiForMonitor(m, MDT_EFFECTIVE_DPI, &mut dx, &mut dy) };
    Some(Monitor {
        handle: m.0 as isize,
        rect: info.rcMonitor.into(),
        work: info.rcWork.into(),
        scale: dx as f32 / 96.0,
        primary: info.dwFlags & MONITORINFOF_PRIMARY != 0,
    })
}
