//! Starting things that are not apps. The shell can take seconds, so it works on its own thread.

use std::path::PathBuf;
use windows::Win32::Foundation::{CloseHandle, E_ACCESSDENIED, ERROR_CANCELLED};
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoInitializeEx, CoUninitialize};
use windows::Win32::System::Threading::{
    CREATE_BREAKAWAY_FROM_JOB, CREATE_NEW_CONSOLE, CreateProcessW, PROCESS_CREATION_FLAGS, PROCESS_INFORMATION,
    STARTUPINFOW,
};
use windows::Win32::UI::Shell::{
    ILFree, SEE_MASK_NOASYNC, SHELLEXECUTEINFOW, SHOpenFolderAndSelectItems, SHParseDisplayName, ShellExecuteExW,
};
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
use windows::core::{HSTRING, PCWSTR, PWSTR, Result, w};

fn on_thread(what: String, job: impl FnOnce() -> Result<()> + Send + 'static) {
    let spawned = std::thread::Builder::new().name("cc-run".into()).spawn(move || {
        cc_base::no_panic((), || unsafe {
            let com = CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE);
            // Saying no to the UAC prompt is an answer, not an error.
            if let Err(e) = job()
                && e.code() != ERROR_CANCELLED.to_hresult()
            {
                cc_core::log!("{what}: {e}");
            }
            if com.is_ok() {
                CoUninitialize();
            }
        })
    });
    if let Err(e) = spawned {
        cc_core::log!("no thread to start with: {e}");
    }
}

/// The shell's own "open", for files, folders and URLs. Inherits none of our handles.
fn shell_open(file: &str, parameters: &str, admin: bool) -> Result<()> {
    let (file, parameters) = (HSTRING::from(file), HSTRING::from(parameters));
    let mut info = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOASYNC,
        lpVerb: if admin { w!("runas") } else { PCWSTR::null() },
        lpFile: PCWSTR(file.as_ptr()),
        lpParameters: PCWSTR(parameters.as_ptr()),
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    };
    unsafe { ShellExecuteExW(&mut info) }
}

pub fn open(target: &str) {
    let target = target.to_string();
    on_thread(format!("opening {target}"), move || shell_open(&target, "", false));
}

/// Opens the folder a file is in, with the file selected.
pub fn show_in_folder(path: &str) {
    let what = format!("showing {path}");
    let path = HSTRING::from(path);
    on_thread(what, move || unsafe {
        let mut item = std::ptr::null_mut();
        SHParseDisplayName(&path, None, &mut item, 0, None)?;
        let shown = SHOpenFolderAndSelectItems(item, None, 0);
        ILFree(Some(item));
        shown
    });
}

fn cmd_exe() -> PathBuf {
    let system = std::env::var_os("SystemRoot").map(PathBuf::from).unwrap_or_else(|| r"C:\Windows".into());
    system.join(r"System32\cmd.exe")
}

/// `/s` makes cmd strip the outer quotes and keep everything inside as typed.
fn arguments(command: &str) -> String {
    if command.is_empty() { String::new() } else { format!("/s /k \"{command}\"") }
}

/// Runs `command` in a command window that stays open.
pub fn command(command: &str, admin: bool) {
    let cmd = cmd_exe();
    let cmd = cmd.to_string_lossy().into_owned();
    let arguments = arguments(command);
    on_thread(format!("running {command}"), move || {
        if admin {
            return shell_open(&cmd, &arguments, true);
        }
        // Out of any job we are in, so it outlives us; not every job allows that.
        let flags = CREATE_NEW_CONSOLE | CREATE_BREAKAWAY_FROM_JOB;
        match start(&cmd, &arguments, flags) {
            Err(e) if e.code() == E_ACCESSDENIED => start(&cmd, &arguments, CREATE_NEW_CONSOLE),
            other => other,
        }
    });
}

fn start(program: &str, arguments: &str, flags: PROCESS_CREATION_FLAGS) -> Result<()> {
    let application = HSTRING::from(program);
    let mut line = cc_base::wide(&format!("\"{program}\" {arguments}"));
    let folder = std::env::var_os("USERPROFILE").map(HSTRING::from);
    let folder = folder.as_ref().map_or(PCWSTR::null(), |f| PCWSTR(f.as_ptr()));
    let startup = STARTUPINFOW { cb: size_of::<STARTUPINFOW>() as u32, ..Default::default() };
    let mut process = PROCESS_INFORMATION::default();
    unsafe {
        CreateProcessW(
            &application,
            Some(PWSTR(line.as_mut_ptr())),
            None,
            None,
            false,
            flags,
            None,
            folder,
            &startup,
            &mut process,
        )?;
        let _ = CloseHandle(process.hThread);
        let _ = CloseHandle(process.hProcess);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::System::Threading::CREATE_NO_WINDOW;

    /// Runs the command line `command` builds, without a window and ending instead of staying.
    #[test]
    fn cmd_gets_the_command_as_typed() {
        let out = std::env::temp_dir().join(format!("cc launcher test {}.txt", std::process::id()));
        let command = format!("echo \"a b\" & echo c^&d> \"{}\"", out.display());
        let arguments = arguments(&command).replacen("/k", "/c", 1);
        start(&cmd_exe().to_string_lossy(), &arguments, CREATE_NO_WINDOW).unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        let written = loop {
            match std::fs::read_to_string(&out) {
                Ok(text) if text.ends_with('\n') => break text,
                _ => assert!(std::time::Instant::now() < deadline, "cmd wrote nothing"),
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        };
        assert_eq!(written.trim(), "c&d");
        let _ = std::fs::remove_file(out);
        assert_eq!(super::arguments(""), "");
    }
}
