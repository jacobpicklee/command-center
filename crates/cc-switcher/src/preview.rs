//! Live pictures of windows. Windows draws them itself on top of ours, so they cost next to no memory, and nothing of
//! ours can be on top of them.

use cc_core::PxRect;
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Dwm::{
    DWM_THUMBNAIL_PROPERTIES, DWM_TNP_RECTDESTINATION, DWM_TNP_VISIBLE, DwmQueryThumbnailSourceSize,
    DwmRegisterThumbnail, DwmUnregisterThumbnail, DwmUpdateThumbnailProperties,
};
use windows::Win32::UI::WindowsAndMessaging::{GetWindowPlacement, IsIconic, WINDOWPLACEMENT};

/// Drop it before the window it is shown on.
pub struct Preview {
    of: HWND,
    handle: Option<isize>,
}

impl Preview {
    /// Hidden until it has a place.
    pub fn new(on: HWND, of: isize) -> Preview {
        let of = HWND(of as *mut _);
        Preview { of, handle: unsafe { DwmRegisterThumbnail(on, of) }.ok() }
    }

    /// The size of the picture in physical pixels, if there is one.
    pub fn size(&self) -> Option<(f32, f32)> {
        let size = unsafe { DwmQueryThumbnailSourceSize(self.handle?) }.ok()?;
        (size.cx > 0 && size.cy > 0 && !self.is_stub(size.cy)).then_some((size.cx as f32, size.cy as f32))
    }

    /// Of a window that was never open, Windows has only the few pixels of its minimized title.
    fn is_stub(&self, height: i32) -> bool {
        let mut place = WINDOWPLACEMENT { length: size_of::<WINDOWPLACEMENT>() as u32, ..Default::default() };
        unsafe {
            IsIconic(self.of).as_bool()
                && GetWindowPlacement(self.of, &mut place).is_ok()
                && height * 2 < place.rcNormalPosition.bottom - place.rcNormalPosition.top
        }
    }

    /// `at` is in physical pixels from the top left of the window it is on. `None` hides it.
    pub fn place(&self, at: Option<PxRect>) {
        let Some(handle) = self.handle else { return };
        let mut to = DWM_THUMBNAIL_PROPERTIES { dwFlags: DWM_TNP_VISIBLE, ..Default::default() };
        if let Some(at) = at {
            to.dwFlags |= DWM_TNP_RECTDESTINATION;
            to.rcDestination = at.into();
            to.fVisible = true.into();
        }
        // Fails once the window is gone, and then there is nothing to show.
        let _ = unsafe { DwmUpdateThumbnailProperties(handle, &to) };
    }
}

impl Drop for Preview {
    fn drop(&mut self) {
        if let Some(handle) = self.handle {
            let _ = unsafe { DwmUnregisterThumbnail(handle) };
        }
    }
}
