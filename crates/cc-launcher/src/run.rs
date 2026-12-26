//! Opening things that are not apps.

use std::path::{Path, PathBuf};
use windows::Win32::Foundation::{CloseHandle, E_ACCESSDENIED};
use windows::Win32::System::Threading::{
    CREATE_BREAKAWAY_FROM_JOB, CREATE_NEW_CONSOLE, CreateProcessW, PROCESS_CREATION_FLAGS, PROCESS_INFORMATION,
    STARTUPINFOW,
};
use windows::Win32::UI::WindowsAndMessaging::{ASFW_ANY, AllowSetForegroundWindow};
use windows::core::{HSTRING, PCWSTR, PWSTR, Result};

pub fn open(target: &str) {
    report("opening", target, cc_apps::open(target, "", false));
}

pub fn show_in_folder(path: &str) {
    report("showing", path, cc_apps::show_in_folder(Path::new(path)));
}

fn report(doing: &str, what: &str, done: Result<()>) {
    if let Err(e) = done {
        cc_core::log!("{doing} {what}: {e}");
    }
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
    if admin {
        return report("running", command, cc_apps::open(&cmd, &arguments, true));
    }
    // So that its window may come to the front.
    let _ = unsafe { AllowSetForegroundWindow(ASFW_ANY) };
    let what = command.to_string();
    let work = move || {
        // Out of any job we are in, so it outlives us; not every job allows that.
        let flags = CREATE_NEW_CONSOLE | CREATE_BREAKAWAY_FROM_JOB;
        let done = match start(&cmd, &arguments, flags) {
            Err(e) if e.code() == E_ACCESSDENIED => start(&cmd, &arguments, CREATE_NEW_CONSOLE),
            other => other,
        };
        report("running", &what, done);
    };
    // Virus scanners can hold up a new process for longer than a click may take.
    let spawned = std::thread::Builder::new().name("cc-run".into()).spawn(|| cc_base::no_panic((), work));
    if let Err(e) = spawned {
        cc_core::log!("running {command}: {e}");
    }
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
