//! Discord's named pipe, opened so that a read can give up. A plain file would block a write for as long as a read waits.

use crate::signal::{Signal, Signals, wait};
use crate::{Error, Result, frame};
use serde_json::Value;
use std::fs::{File, OpenOptions};
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{ERROR_IO_PENDING, ERROR_OPERATION_ABORTED, HANDLE};
use windows::Win32::Storage::FileSystem::{FILE_FLAG_OVERLAPPED, ReadFile, SECURITY_IDENTIFICATION, WriteFile};
use windows::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};
use windows::Win32::System::Pipes::GetNamedPipeServerProcessId;
use windows::Win32::System::Threading::{
    OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows::core::PWSTR;

pub struct Pipe {
    file: File,
    done: Signal,
    signals: Signals,
    bytes: Vec<u8>,
}

impl Pipe {
    /// Discord takes the first free number, so another program may sit on a lower one.
    pub fn open(signals: Signals) -> Result<Pipe> {
        let mut found = Error::NotRunning;
        for number in 0..10 {
            let Ok(file) = OpenOptions::new()
                .read(true)
                .write(true)
                .custom_flags(FILE_FLAG_OVERLAPPED.0)
                .security_qos_flags(SECURITY_IDENTIFICATION.0)
                .open(format!(r"\\.\pipe\discord-ipc-{number}"))
            else {
                continue;
            };
            match server(&file) {
                // Any program can take that name, and it would be handed a token.
                Some(name) if !is_discord(&name) => found = Error::Stranger(name),
                None => found = Error::Stranger("An unknown program".into()),
                Some(_) => {
                    let done = Signal::new(true).map_err(broken)?;
                    return Ok(Pipe { file, done, signals, bytes: Vec::new() });
                }
            }
        }
        Err(found)
    }

    /// With `wakes`, `TimedOut` also when there is something else to do.
    pub fn frame(&mut self, until: Option<Instant>, wakes: bool) -> Result<(u32, Value)> {
        loop {
            if let Some(frame) = frame::take(&mut self.bytes)? {
                return Ok(frame);
            }
            let mut piece = [0u8; 4096];
            let read =
                self.run(until, wakes, |file, wait| unsafe { ReadFile(file, Some(&mut piece), None, Some(wait)) })?;
            if read == 0 {
                return Err(Error::Closed("the pipe ended".into()));
            }
            self.bytes.extend_from_slice(piece.get(..read).unwrap_or_default());
        }
    }

    pub fn write(&mut self, bytes: &[u8]) -> Result<()> {
        let until = Some(Instant::now() + Duration::from_secs(5));
        let written = self.run(until, false, |file, wait| unsafe { WriteFile(file, Some(bytes), None, Some(wait)) })?;
        if written == bytes.len() { Ok(()) } else { Err(Error::Closed("it took half a message".into())) }
    }

    /// Starts a read or write and waits for it. It has always ended when this returns, so Windows never touches the
    /// buffer or `state` afterwards.
    fn run(
        &self,
        until: Option<Instant>,
        wakes: bool,
        start: impl FnOnce(HANDLE, *mut OVERLAPPED) -> windows::core::Result<()>,
    ) -> Result<usize> {
        let (file, done) = (HANDLE(self.file.as_raw_handle()), self.done.handle());
        let mut state = OVERLAPPED { hEvent: done, ..Default::default() };
        if let Err(error) = start(file, &mut state)
            && error.code() != ERROR_IO_PENDING.to_hresult()
        {
            return Err(broken(error));
        }
        let (stop, wake) = (self.signals.stop.handle(), self.signals.wake.handle());
        let handles = [done, stop, wake];
        let handles = if wakes { &handles[..] } else { &handles[..2] };
        let ended = wait(handles, until);
        if ended != Some(0) {
            let _ = unsafe { CancelIoEx(file, Some(&state)) };
        }
        let mut moved = 0;
        match unsafe { GetOverlappedResult(file, &state, &mut moved, true) } {
            Ok(()) => Ok(moved as usize),
            Err(error) if error.code() == ERROR_OPERATION_ABORTED.to_hresult() => {
                Err(if ended == Some(1) { Error::Stopped } else { Error::TimedOut })
            }
            Err(error) => Err(broken(error)),
        }
    }
}

fn broken(error: windows::core::Error) -> Error {
    Error::Closed(error.message())
}

/// The file name of the program at the other end.
fn server(file: &File) -> Option<String> {
    let mut id = 0;
    unsafe { GetNamedPipeServerProcessId(HANDLE(file.as_raw_handle()), &mut id) }.ok()?;
    let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, id) }.ok()?;
    let _process = unsafe { OwnedHandle::from_raw_handle(process.0) };
    let mut path = [0u16; 1024];
    let mut length = path.len() as u32;
    unsafe { QueryFullProcessImageNameW(process, PROCESS_NAME_WIN32, PWSTR(path.as_mut_ptr()), &mut length) }.ok()?;
    let path = String::from_utf16_lossy(path.get(..length as usize)?);
    path.rsplit('\\').next().map(str::to_owned)
}

/// Whether this is the file name or path of a Discord.
pub fn is_discord(exe: impl AsRef<std::path::Path>) -> bool {
    let name = exe.as_ref().file_name().and_then(|name| name.to_str()).unwrap_or_default();
    ["Discord.exe", "DiscordPTB.exe", "DiscordCanary.exe", "DiscordDevelopment.exe"]
        .iter()
        .any(|discord| discord.eq_ignore_ascii_case(name))
}
