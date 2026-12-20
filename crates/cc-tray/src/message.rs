//! Parses what shell32 puts in `WM_COPYDATA` for the tray.
//!
//! The layout is the same for 32-bit and 64-bit senders: shell32 converts its argument, and handles are always
//! 32 bits wide. Fields are read one by one, so a short message only loses the fields it does not have.

use cc_base::from_wide;

/// `COPYDATASTRUCT::dwData` of `SHAppBarMessage`, `Shell_NotifyIcon` and `Shell_NotifyIconGetRect`.
pub const APP_BAR: usize = 0;
pub const NOTIFY: usize = 1;
pub const RECT: usize = 3;

const SIGNATURE: u32 = 0x3475_3423;
/// `NOTIFYICONDATA` starts after the signature and the `NIM_` value.
const DATA: usize = 8;

const NIF_MESSAGE: u32 = 0x01;
const NIF_ICON: u32 = 0x02;
const NIF_TIP: u32 = 0x04;
const NIF_STATE: u32 = 0x08;
const NIF_INFO: u32 = 0x10;
const NIF_GUID: u32 = 0x20;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Op {
    Add,
    Modify,
    Delete,
    SetFocus,
    SetVersion,
}

/// One `Shell_NotifyIcon` call. Optional fields are those the sender marked as valid.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Notify {
    pub op: Op,
    pub hwnd: u32,
    pub uid: u32,
    pub guid: Option<u128>,
    pub callback: Option<u32>,
    pub icon: Option<u32>,
    pub tip: Option<String>,
    /// `dwState`, `dwStateMask`
    pub state: Option<(u32, u32)>,
    /// Only meaningful for `SetVersion`; otherwise the same bytes are `uTimeout`.
    pub version: u32,
}

pub fn parse_notify(bytes: &[u8]) -> Option<Notify> {
    if u32_at(bytes, 0)? != SIGNATURE {
        return None;
    }
    let op = match u32_at(bytes, 4)? {
        0 => Op::Add,
        1 => Op::Modify,
        2 => Op::Delete,
        3 => Op::SetFocus,
        4 => Op::SetVersion,
        _ => return None,
    };
    let data = bytes.get(DATA..)?;
    let flags = u32_at(data, 12)?;
    let flag = |bit: u32| flags & bit != 0;
    Some(Notify {
        op,
        hwnd: u32_at(data, 4)?,
        uid: u32_at(data, 8)?,
        guid: if flag(NIF_GUID) { guid_at(data, 936) } else { None },
        callback: if flag(NIF_MESSAGE) { u32_at(data, 16) } else { None },
        icon: if flag(NIF_ICON) { u32_at(data, 20) } else { None },
        tip: if flag(NIF_TIP) { Some(text_at(data, 24, 128)) } else { None },
        state: if flag(NIF_STATE) { u32_at(data, 280).zip(u32_at(data, 284)) } else { None },
        version: u32_at(data, 800).unwrap_or(0),
    })
}

/// The same message as a `NIM_MODIFY`, without its balloon.
pub fn as_modify(bytes: &[u8]) -> Option<Vec<u8>> {
    let flags = u32_at(bytes, DATA + 12)? & !NIF_INFO;
    let mut copy = bytes.to_vec();
    copy[4..8].copy_from_slice(&1u32.to_le_bytes());
    copy[DATA + 12..DATA + 16].copy_from_slice(&flags.to_le_bytes());
    Some(copy)
}

/// One of the two messages `Shell_NotifyIconGetRect` sends.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RectQuery {
    /// false: wants left and top. true: wants width and height.
    pub size: bool,
    pub hwnd: u32,
    pub uid: u32,
    pub guid: Option<u128>,
}

pub fn parse_rect(bytes: &[u8]) -> Option<RectQuery> {
    if u32_at(bytes, 0)? != SIGNATURE {
        return None;
    }
    let size = match u32_at(bytes, 4)? {
        1 => false,
        2 => true,
        _ => return None,
    };
    let guid = guid_at(bytes, 24).filter(|&g| g != 0);
    Some(RectQuery { size, hwnd: u32_at(bytes, 16)?, uid: u32_at(bytes, 20)?, guid })
}

/// One `SHAppBarMessage` call: an `APPBARDATA` with 32-bit handles, the `ABM_` value, and where the caller
/// wants the answer.
pub struct AppBarCall {
    bytes: [u8; 64],
    pub hwnd: u32,
    /// A handle for `SHLockShared`, or a pointer if the caller is in the process it calls. 0 if there is none.
    pub memory: u64,
}

const MEMORY: usize = 48;
const MEMORY_PID: usize = 56;

pub fn app_bar_call(bytes: &[u8]) -> Option<AppBarCall> {
    let bytes: [u8; 64] = bytes.try_into().ok()?;
    let memory = u64::from(u32_at(&bytes, MEMORY)?) | u64::from(u32_at(&bytes, MEMORY + 4)?) << 32;
    Some(AppBarCall { bytes, hwnd: u32_at(&bytes, 4)?, memory })
}

impl AppBarCall {
    /// The same call with the answer going to `memory`, which belongs to the process `pid`.
    pub fn with_memory(&self, memory: u64, pid: u32) -> [u8; 64] {
        let mut bytes = self.bytes;
        bytes[MEMORY..MEMORY + 8].copy_from_slice(&memory.to_le_bytes());
        bytes[MEMORY_PID..MEMORY_PID + 4].copy_from_slice(&pid.to_le_bytes());
        bytes
    }
}

fn u32_at(bytes: &[u8], at: usize) -> Option<u32> {
    let field = bytes.get(at..at + 4)?;
    Some(u32::from_le_bytes(field.try_into().ok()?))
}

fn guid_at(bytes: &[u8], at: usize) -> Option<u128> {
    let field = bytes.get(at..at + 16)?;
    Some(u128::from_le_bytes(field.try_into().ok()?))
}

/// Up to `max` UTF-16 units, fewer if the message ends early.
fn text_at(bytes: &[u8], at: usize, max: usize) -> String {
    let end = bytes.len().min(at + max * 2);
    let field = bytes.get(at..end).unwrap_or(&[]);
    let units: Vec<u16> = field.as_chunks().0.iter().map(|c| u16::from_le_bytes(*c)).collect();
    from_wide(&units).replace('\r', "")
}

#[cfg(test)]
#[path = "message_tests.rs"]
mod tests;
