//! Resolution, refresh rate and rotation. Windows' side of a monitor, not the monitor's own.

use cc_base::wide;
use windows::Win32::Graphics::Gdi::*;
use windows::core::{Error, HRESULT, PCWSTR, Result};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Mode {
    /// Before turning, so a monitor on its side is still 1920 by 1080.
    pub w: u32,
    pub h: u32,
    pub hz: u32,
    /// Quarter turns, 0 to 3.
    pub turn: u8,
}

/// How a monitor is driven now, and every way that Windows offers.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Modes {
    pub now: Mode,
    /// Biggest first.
    pub sizes: Vec<Size>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Size {
    pub w: u32,
    pub h: u32,
    /// Highest first, never empty.
    pub rates: Vec<u32>,
}

impl Modes {
    pub fn rates(&self) -> &[u32] {
        self.sizes.iter().find(|s| (s.w, s.h) == (self.now.w, self.now.h)).map_or(&[], |s| &s.rates)
    }

    /// The mode for another size, with the refresh rate as it is or the closest there is.
    pub fn resized(&self, size: &Size) -> Mode {
        let hz = size.rates.iter().copied().min_by_key(|hz| hz.abs_diff(self.now.hz)).unwrap_or(self.now.hz);
        Mode { w: size.w, h: size.h, hz, ..self.now }
    }
}

/// In `dmDisplayFlags`.
const INTERLACED: u32 = 2;

/// `device` is like `\\.\DISPLAY1`.
pub fn read(device: &str) -> Option<Modes> {
    let device = wide(device);
    let now = from_windows(&settings(&device, ENUM_CURRENT_SETTINGS)?);
    let offered = (0..).map_while(|n| settings(&device, ENUM_DISPLAY_SETTINGS_MODE(n)));
    let usable = offered.filter(|m| {
        m.dmBitsPerPel == 32 && unsafe { m.Anonymous2.dmDisplayFlags } & INTERLACED == 0 && m.dmDisplayFrequency > 1
    });
    // Windows lists them turned like the monitor is now.
    let straight = |m: DEVMODEW| {
        let (w, h) = upright(m.dmPelsWidth, m.dmPelsHeight, now.turn);
        Mode { w, h, hz: m.dmDisplayFrequency, ..now }
    };
    Some(Modes { now, sizes: sort(usable.map(straight)) })
}

/// Swaps width and height for a monitor on its side. Does the same in both directions.
fn upright(w: u32, h: u32, turn: u8) -> (u32, u32) {
    if turn % 2 == 1 { (h, w) } else { (w, h) }
}

fn sort(modes: impl Iterator<Item = Mode>) -> Vec<Size> {
    const SMALLEST: u32 = 600;
    let mut sizes: Vec<Size> = Vec::new();
    for m in modes.filter(|m| m.w.min(m.h) >= SMALLEST) {
        match sizes.iter_mut().find(|s| (s.w, s.h) == (m.w, m.h)) {
            Some(size) if size.rates.contains(&m.hz) => {}
            Some(size) => size.rates.push(m.hz),
            None => sizes.push(Size { w: m.w, h: m.h, rates: vec![m.hz] }),
        }
    }
    sizes.sort_by_key(|s| std::cmp::Reverse((s.w * s.h, s.w)));
    sizes.iter_mut().for_each(|s| s.rates.sort_by_key(|&hz| std::cmp::Reverse(hz)));
    sizes
}

fn settings(device: &[u16], which: ENUM_DISPLAY_SETTINGS_MODE) -> Option<DEVMODEW> {
    let mut m = DEVMODEW { dmSize: size_of::<DEVMODEW>() as u16, ..Default::default() };
    unsafe { EnumDisplaySettingsW(PCWSTR(device.as_ptr()), which, &mut m) }.as_bool().then_some(m)
}

fn from_windows(m: &DEVMODEW) -> Mode {
    let turn = (unsafe { m.Anonymous1.Anonymous2.dmDisplayOrientation }.0 % 4) as u8;
    let (w, h) = upright(m.dmPelsWidth, m.dmPelsHeight, turn);
    Mode { w, h, hz: m.dmDisplayFrequency, turn }
}

/// Shows `mode` until [`keep`] or [`undo`]. Nothing is saved, and Windows takes it back by itself if this process
/// ends. Slow, and sends messages to every window, so never on the UI thread.
pub fn try_out(device: &str, mode: Mode) -> Result<()> {
    apply(device, mode, CDS_TEST)?;
    apply(device, mode, CDS_FULLSCREEN)
}

/// Makes `mode` the one Windows uses from now on.
pub fn keep(device: &str, mode: Mode) -> Result<()> {
    apply(device, mode, CDS_UPDATEREGISTRY)
}

/// Back to what is saved, on every monitor: turning one can move the others.
pub fn undo() -> Result<()> {
    check(unsafe { ChangeDisplaySettingsExW(PCWSTR::null(), None, None, CDS_TYPE(0), None) })
}

fn apply(device: &str, mode: Mode, flags: CDS_TYPE) -> Result<()> {
    let device = wide(device);
    // From the current settings, so the monitor keeps its place on the desktop.
    let mut m = settings(&device, ENUM_CURRENT_SETTINGS).ok_or_else(Error::empty)?;
    (m.dmPelsWidth, m.dmPelsHeight) = upright(mode.w, mode.h, mode.turn);
    m.dmDisplayFrequency = mode.hz;
    m.Anonymous1.Anonymous2.dmDisplayOrientation = DEVMODE_DISPLAY_ORIENTATION(mode.turn.into());
    m.dmFields = DM_PELSWIDTH | DM_PELSHEIGHT | DM_DISPLAYFREQUENCY | DM_DISPLAYORIENTATION;
    check(unsafe { ChangeDisplaySettingsExW(PCWSTR(device.as_ptr()), Some(&m), None, flags, None) })
}

fn check(result: DISP_CHANGE) -> Result<()> {
    const E_FAIL: HRESULT = HRESULT(0x8000_4005_u32 as i32);
    match result {
        DISP_CHANGE_SUCCESSFUL => Ok(()),
        e => Err(Error::new(E_FAIL, format!("Windows refuses this display mode ({})", e.0))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mode(w: u32, h: u32, hz: u32) -> Mode {
        Mode { w, h, hz, turn: 0 }
    }

    #[test]
    fn biggest_first_and_no_doubles() {
        let list = [mode(1920, 1080, 60), mode(640, 480, 60), mode(400, 300, 60), mode(2560, 1440, 60)];
        let more = [mode(1920, 1080, 60), mode(2560, 1440, 144), mode(2560, 1440, 59), mode(1080, 1920, 60)];
        let sizes = sort(list.into_iter().chain(more));
        let size = |w, h, rates: &[u32]| Size { w, h, rates: rates.into() };
        assert_eq!(sizes[0], size(2560, 1440, &[144, 60, 59]));
        assert_eq!(sizes[1..3], [size(1920, 1080, &[60]), size(1080, 1920, &[60])]);
        assert_eq!(sizes[3..], []);
    }

    #[test]
    fn another_size_keeps_the_rate_if_it_can() {
        let small = Size { w: 1280, h: 720, rates: vec![75, 60, 50] };
        let modes = Modes { now: Mode { turn: 1, ..mode(2560, 1440, 144) }, sizes: vec![small.clone()] };
        assert_eq!(modes.resized(&small), Mode { w: 1280, h: 720, hz: 75, turn: 1 });
        assert_eq!(modes.rates(), [0; 0], "the current size may not be in the list");
        let modes = Modes { now: mode(1280, 720, 60), ..modes };
        assert_eq!(modes.resized(&small).hz, 60);
        assert_eq!(modes.rates(), [75, 60, 50]);
    }

    #[test]
    fn on_its_side() {
        assert_eq!(upright(1080, 1920, 1), (1920, 1080));
        assert_eq!(upright(1080, 1920, 3), (1920, 1080));
        assert_eq!(upright(1920, 1080, 2), (1920, 1080));
    }

    /// Reads whatever this PC has.
    #[test]
    fn the_real_list_has_the_real_mode() {
        if let Some(modes) = read(r"\\.\DISPLAY1") {
            assert!(modes.now.w > 0 && modes.sizes.iter().all(|s| !s.rates.is_empty()));
        }
        assert_eq!(read(r"\\.\DISPLAY999"), None);
    }
}
