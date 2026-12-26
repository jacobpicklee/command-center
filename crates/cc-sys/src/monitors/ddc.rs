//! Talking to one monitor over its cable (DDC/CI). Every call takes about 60 ms, so never on the UI thread.

use cc_base::log;
use std::thread::sleep;
use std::time::Duration;
use windows::Win32::Devices::Display::{
    CapabilitiesRequestAndCapabilitiesReply, DestroyPhysicalMonitors, GetCapabilitiesStringLength,
    GetNumberOfPhysicalMonitorsFromHMONITOR, GetPhysicalMonitorsFromHMONITOR, GetVCPFeatureAndVCPFeatureReply,
    PHYSICAL_MONITOR, SetVCPFeature,
};
use windows::Win32::Foundation::HANDLE;
use windows::Win32::Graphics::Gdi::HMONITOR;
use windows::core::{Error, Result};

use super::vcp::Code;

/// Monitors miss a question now and then.
const TRIES: usize = 3;
const PAUSE: Duration = Duration::from_millis(50);
/// Far more than any monitor says about itself.
const LONGEST: u32 = 16 * 1024;

/// Dropping it closes the monitor. Its settings stay as they are.
pub struct Ddc {
    all: Vec<PHYSICAL_MONITOR>,
    handle: HANDLE,
}

/// What a monitor answered: the value now, and the highest one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Reply {
    pub now: u16,
    pub most: u16,
}

impl Ddc {
    /// `nth` counts the monitors that show the same picture.
    pub fn open(monitor: isize, nth: usize) -> Result<Ddc> {
        let monitor = HMONITOR(monitor as *mut _);
        let mut count = 0;
        unsafe { GetNumberOfPhysicalMonitorsFromHMONITOR(monitor, &mut count) }?;
        let mut all = vec![PHYSICAL_MONITOR::default(); count.min(16) as usize];
        unsafe { GetPhysicalMonitorsFromHMONITOR(monitor, &mut all) }?;
        let handle = all.get(nth).map(|m| m.hPhysicalMonitor);
        let mut ddc = Ddc { all, handle: HANDLE::default() };
        ddc.handle = handle.ok_or_else(Error::empty)?;
        Ok(ddc)
    }

    pub fn read(&self, code: Code) -> Option<Reply> {
        attempt(|| {
            let (mut now, mut most) = (0, 0);
            let ok = unsafe { GetVCPFeatureAndVCPFeatureReply(self.handle, code, None, &mut now, Some(&mut most)) };
            (ok != 0).then_some(Reply { now: now as u16, most: most as u16 })
        })
    }

    pub fn write(&self, code: Code, value: u16) -> bool {
        attempt(|| (unsafe { SetVCPFeature(self.handle, code, value.into()) } != 0).then_some(())).is_some()
    }

    /// The monitor's own description of what it can do. Takes a second or more.
    pub fn capabilities(&self) -> Option<String> {
        attempt(|| {
            let mut length = 0;
            if unsafe { GetCapabilitiesStringLength(self.handle, &mut length) } == 0 {
                return None;
            }
            let mut text = vec![0; length.min(LONGEST) as usize];
            let ok =
                !text.is_empty() && unsafe { CapabilitiesRequestAndCapabilitiesReply(self.handle, &mut text) } != 0;
            ok.then(|| String::from_utf8_lossy(&text).trim_end_matches('\0').to_string())
        })
    }
}

impl Drop for Ddc {
    fn drop(&mut self) {
        if let Err(e) = unsafe { DestroyPhysicalMonitors(&self.all) } {
            log!("cannot close a monitor: {e}");
        }
    }
}

fn attempt<T>(mut f: impl FnMut() -> Option<T>) -> Option<T> {
    (0..TRIES).find_map(|n| {
        if n > 0 {
            sleep(PAUSE);
        }
        f()
    })
}
