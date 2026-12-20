//! Finding a Soloist that already runs, and what starting one takes.

use crate::Settings;
use crate::process::{Child, Piped, raw, wait};
use std::ffi::OsString;
use std::fs;
use std::io::{ErrorKind, Read, Write};
use std::net::{IpAddr, SocketAddr};
use std::os::windows::io::{FromRawHandle, OwnedHandle};
use std::path::{Path, PathBuf};
use std::time::Duration;
use windows::Win32::Foundation::{ERROR_ACCESS_DENIED, HANDLE, STILL_ACTIVE};
use windows::Win32::Storage::FileSystem::{
    FILE_NOTIFY_CHANGE_FILE_NAME, FILE_NOTIFY_CHANGE_LAST_WRITE, FILE_NOTIFY_CHANGE_SIZE, FindCloseChangeNotification,
    FindFirstChangeNotificationW, FindNextChangeNotification,
};
use windows::Win32::System::Threading::{
    GetExitCodeProcess, OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows::core::{HSTRING, PWSTR};

/// For starting, and for taking a key.
pub const LIMIT: Duration = Duration::from_secs(6);

pub type Arguments = dyn Fn(&Settings) -> Vec<OsString> + Send + Sync;

pub fn arguments(settings: &Settings, volume: Option<u8>) -> Vec<OsString> {
    let mut args: Vec<OsString> = vec!["--device-name".into(), settings.device.trim().into()];
    args.extend(["--data-dir".into(), settings.data_dir.clone().into()]);
    args.extend(["--ws".into(), "127.0.0.1:0".into()]);
    if let Some(volume) = volume {
        args.extend(["--initial-volume".into(), volume.to_string().into()]);
    }
    args
}

pub fn key_arguments(settings: &Settings) -> Vec<OsString> {
    vec!["setup-api-key".into(), "--data-dir".into(), settings.data_dir.clone().into()]
}

pub fn check(settings: &Settings) -> Result<(), String> {
    let device = settings.device.trim();
    if device.is_empty() || device.chars().count() > 100 || device.contains(char::is_control) {
        return Err("The device name needs 1 to 100 characters.".into());
    }
    if !settings.data_dir.is_absolute() || settings.data_dir.to_string_lossy().contains(char::is_control) {
        return Err("The Soloist data directory must be a full Windows path.".into());
    }
    Ok(())
}

/// `None` if it is not there.
pub fn find_executable(name: &str) -> Option<PathBuf> {
    let name = name.trim();
    if name.is_empty() || name.contains(char::is_control) {
        return None;
    }
    let path = Path::new(name);
    let found = if path.is_absolute() || path.components().count() > 1 {
        Some(path.to_path_buf()).filter(|p| p.is_file())
    } else {
        let folders = std::env::var_os("PATH")?;
        std::env::split_paths(&folders)
            .flat_map(|folder| [folder.join(path), folder.join(path).with_extension("exe")])
            .find(|p| p.is_file())
    };
    fs::canonicalize(found?).ok()
}

fn read_small_file(path: &Path) -> Result<Option<String>, String> {
    let file = match fs::File::open(path) {
        Ok(file) => file,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err("Could not read Soloist runtime files. Check data directory permissions.".into()),
    };
    let mut value = String::new();
    file.take(257)
        .read_to_string(&mut value)
        .map_err(|_| "A Soloist runtime file contains invalid text.".to_string())?;
    if value.len() > 256 {
        return Err("A Soloist runtime file is unexpectedly large.".into());
    }
    Ok(Some(value.trim().into()))
}

/// Who says to be the Soloist of this folder. The file stays behind when that one is killed.
pub fn read_pid(folder: &Path) -> Result<Option<u32>, String> {
    let Some(value) = read_small_file(&folder.join("soloist.pid"))? else { return Ok(None) };
    match value.parse() {
        Ok(pid @ 1..) => Ok(Some(pid)),
        _ => Err("Soloist's PID file is invalid. Restart Soloist. Retrying automatically.".into()),
    }
}

pub fn read_endpoint(folder: &Path) -> Result<Option<SocketAddr>, String> {
    let Some(port) = read_small_file(&folder.join("ws.port"))? else { return Ok(None) };
    let Some(address) = read_small_file(&folder.join("ws.addr"))? else { return Ok(None) };
    let port = port.parse::<u16>().ok().filter(|port| *port != 0);
    let port = port.ok_or("Soloist's local API port is invalid. Restart Soloist. Retrying automatically.")?;
    let address: IpAddr = address.parse().map_err(|_| "Soloist's local API address is invalid.")?;
    if !address.is_loopback() {
        return Err("Only a loopback API is allowed. Restart Soloist with --ws 127.0.0.1:0.".into());
    }
    Ok(Some(SocketAddr::new(address, port)))
}

/// Whether `pid` is alive and runs `executable`. The handle can only ask: that process is not ours to end.
pub fn runs(pid: u32, executable: &Path) -> Result<bool, String> {
    let mut name = vec![0u16; 32 * 1024];
    let mut length = name.len() as u32;
    unsafe {
        let process = match OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) {
            Ok(process) => OwnedHandle::from_raw_handle(process.0),
            Err(e) if e.code() == ERROR_ACCESS_DENIED.to_hresult() => {
                return Err("Could not verify the existing Soloist process. Run both programs as the same user.".into());
            }
            Err(_) => return Ok(false),
        };
        let mut code = 0;
        if GetExitCodeProcess(raw(&process), &mut code).is_err() || code != STILL_ACTIVE.0 as u32 {
            return Ok(false);
        }
        QueryFullProcessImageNameW(raw(&process), PROCESS_NAME_WIN32, PWSTR(name.as_mut_ptr()), &mut length)
            .map_err(|_| "Could not verify the existing Soloist executable.")?;
    }
    let actual = String::from_utf16_lossy(name.get(..length as usize).unwrap_or_default());
    let actual =
        fs::canonicalize(actual).map_err(|_| "Could not verify the existing Soloist executable path.".to_string())?;
    if actual.to_string_lossy().eq_ignore_ascii_case(&executable.to_string_lossy()) {
        return Ok(true);
    }
    if actual.file_name().is_some_and(|name| name.eq_ignore_ascii_case("soloist.exe")) {
        return Err(
            "This data directory belongs to Soloist at a different executable path. Select that executable or \
                    stop that instance first."
                .into(),
        );
    }
    Ok(false) // the number belongs to another program by now
}

/// Never repeats what Soloist wrote: that can hold credentials or account details.
pub fn why_it_ended(code: u32, stderr: &str) -> String {
    let text = stderr.to_ascii_lowercase();
    let has = |words: &[&str]| words.iter().any(|w| text.contains(w));
    let hint = if has(&["api key", "api-key", "api_key"]) {
        "Set your Soloist API key. Retrying automatically."
    } else if has(&["expir"]) {
        "Download a current Soloist build. Retrying automatically."
    } else if has(&["already running", "lock"]) {
        "Another Soloist instance may be using this data directory."
    } else {
        "Check the API key, installed build, and data directory."
    };
    format!("Soloist exited with code {}. {hint}", code as i32)
}

/// Ready after something happened to a file of one folder.
pub struct Changes(HANDLE);

impl Changes {
    pub fn of(folder: &Path) -> windows::core::Result<Changes> {
        let what = FILE_NOTIFY_CHANGE_FILE_NAME | FILE_NOTIFY_CHANGE_LAST_WRITE | FILE_NOTIFY_CHANGE_SIZE;
        unsafe { FindFirstChangeNotificationW(&HSTRING::from(folder), false, what) }.map(Changes)
    }

    pub fn handle(&self) -> HANDLE {
        self.0
    }

    /// Call it when the handle was ready, and before looking at the files, or a change in between is missed.
    pub fn again(&self) {
        let _ = unsafe { FindNextChangeNotification(self.0) };
    }
}

impl Drop for Changes {
    fn drop(&mut self) {
        let _ = unsafe { FindCloseChangeNotification(self.0) };
    }
}

pub fn set_up_key(settings: &Settings, arguments: &Arguments, key: &str) -> Result<(), String> {
    check(settings)?;
    let key = key.trim();
    if key.is_empty() || key.len() > 2048 || key.contains(char::is_control) {
        return Err("Enter a valid Soloist API key on one line.".into());
    }
    let exe = find_executable(&settings.executable).ok_or("Soloist was not found. Choose the path of soloist.exe.")?;
    fs::create_dir_all(&settings.data_dir).map_err(|e| format!("Could not open the Soloist data directory: {e}"))?;
    let (child, mut stdin) = Child::start(&exe, &arguments(settings), Piped::Stdin)
        .map_err(|e| format!("Could not start Soloist key setup: {e}"))?;
    // Fits into the pipe, so this does not wait for Soloist to read it.
    let sent = stdin.write_all(format!("{key}\n").as_bytes());
    drop(stdin);
    sent.map_err(|_| "Could not send the API key to Soloist.")?;
    wait(&[child.handle()], Some(LIMIT)).ok_or("Soloist API key setup timed out after six seconds.")?;
    match child.exit_code() {
        Some(0) => Ok(()),
        _ => Err("Soloist API key setup failed. Check the installed build and the key.".into()),
    }
}

#[cfg(test)]
#[path = "start_tests.rs"]
mod tests;
