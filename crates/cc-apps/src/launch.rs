//! Opening apps, files and folders, the way Explorer would.
//!
//! To open anything, the shell loads its search parser, word lists and other programs' menu handlers, and keeps
//! them. That is megabytes in a program that never ends, so a second copy of the program does it and ends.

use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;

use windows::Win32::Foundation::{E_INVALIDARG, ERROR_CANCELLED};
use windows::Win32::UI::Shell::{
    ILFree, SEE_MASK_INVOKEIDLIST, SEE_MASK_NOASYNC, SHELLEXECUTEINFOW, SHGetIDListFromObject,
    SHOpenFolderAndSelectItems, SHParseDisplayName, ShellExecuteExW,
};
use windows::Win32::UI::WindowsAndMessaging::{ASFW_ANY, AllowSetForegroundWindow, SW_SHOWNORMAL};
use windows::core::{Error, HSTRING, PCWSTR, Result, w};

use crate::com::{Com, item_for_app};
use crate::{App, AppKind};

/// The first argument of that second copy.
pub const ARGUMENT: &str = "--open";
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

static HELPER: OnceLock<PathBuf> = OnceLock::new();

/// From now on `exe` opens things, started with [`ARGUMENT`] and what [`open_from_arguments`] wants. It also reads
/// the app list and icons, started with [`crate::SHELL`]. Without this, as in tests and examples, all of that happens
/// right here.
pub fn open_with(exe: PathBuf) {
    let _ = HELPER.set(exe);
}

pub(crate) fn helper() -> Option<&'static Path> {
    HELPER.get().map(PathBuf::as_path)
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Job {
    App {
        kind: AppKind,
        id: String,
        admin: bool,
    },
    /// A file, folder or address, or a program with its parameters.
    Target {
        target: String,
        parameters: String,
        admin: bool,
    },
    InFolder(String),
}

/// Returns at once: the shell can take seconds, and a UAC prompt as long as the user likes. Failures go to the log.
/// `admin` asks to run elevated.
pub fn launch(app: &App, admin: bool) -> Result<()> {
    start(format!("starting {}", app.name), Job::App { kind: app.kind, id: app.id.clone(), admin })
}

/// Opens a file, folder or address with the program for it. Returns at once, like `launch`.
pub fn open(target: &str, parameters: &str, admin: bool) -> Result<()> {
    let job = Job::Target { target: target.into(), parameters: parameters.into(), admin };
    start(format!("opening {target}"), job)
}

/// Opens the folder a file or folder is in, with that one selected. Returns at once, like `launch`.
pub fn show_in_folder(path: &Path) -> Result<()> {
    let path = path.to_string_lossy().into_owned();
    start(format!("showing {path}"), Job::InFolder(path))
}

fn start(what: String, job: Job) -> Result<()> {
    // What opens comes to the front. Only possible while the user's last click or key was for us.
    let _ = unsafe { AllowSetForegroundWindow(ASFW_ANY) };
    let work = move || {
        let done = match HELPER.get() {
            Some(exe) => Command::new(exe)
                .arg(ARGUMENT)
                .args(job.to_arguments())
                .creation_flags(CREATE_NO_WINDOW)
                .spawn()
                .map(drop)
                .map_err(Error::from),
            None => job.run(),
        };
        if let Err(e) = done {
            cc_base::log!("{what}: {e}");
        }
    };
    let spawned = std::thread::Builder::new().name("cc-launch".into()).spawn(|| cc_base::no_panic((), work));
    spawned.map(drop).map_err(|_| Error::from_thread())
}

/// The whole job of the second copy: `arguments` are those after [`ARGUMENT`].
pub fn open_from_arguments(arguments: &[String]) -> Result<()> {
    Job::from_arguments(arguments).ok_or_else(|| Error::from(E_INVALIDARG))?.run()
}

impl Job {
    fn to_arguments(&self) -> Vec<String> {
        let who = |admin: bool| String::from(if admin { "admin" } else { "user" });
        match self {
            Job::App { kind: AppKind::Shell, id, admin } => vec!["app".into(), who(*admin), id.clone()],
            Job::App { kind: AppKind::Shortcut, id, admin } => vec!["shortcut".into(), who(*admin), id.clone()],
            Job::Target { target, parameters, admin } => {
                vec!["target".into(), who(*admin), target.clone(), parameters.clone()]
            }
            Job::InFolder(path) => vec!["folder".into(), who(false), path.clone()],
        }
    }

    fn from_arguments(arguments: &[String]) -> Option<Job> {
        let [what, who, target, rest @ ..] = arguments else { return None };
        let (admin, target) = (who == "admin", target.clone());
        Some(match (what.as_str(), rest) {
            ("app", []) => Job::App { kind: AppKind::Shell, id: target, admin },
            ("shortcut", []) => Job::App { kind: AppKind::Shortcut, id: target, admin },
            ("target", [parameters]) => Job::Target { target, parameters: parameters.clone(), admin },
            ("folder", []) => Job::InFolder(target),
            _ => return None,
        })
    }

    fn run(self) -> Result<()> {
        let _com = Com::init();
        let done = match self {
            Job::App { kind, id, admin } => run_app(kind, id, admin),
            Job::Target { target, parameters, admin } => run_target(&target, &parameters, admin),
            Job::InFolder(path) => select(&path),
        };
        // Saying no to the UAC prompt is an answer, not an error.
        done.or_else(|e| if e.code() == ERROR_CANCELLED.to_hresult() { Ok(()) } else { Err(e) })
    }
}

/// No inherited handles, and nothing ties the new process's life to ours. NOASYNC, as this thread ends as soon as the
/// call returns.
fn info(admin: bool) -> SHELLEXECUTEINFOW {
    SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOASYNC,
        lpVerb: if admin { w!("runas") } else { PCWSTR::null() },
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    }
}

fn run_app(kind: AppKind, id: String, admin: bool) -> Result<()> {
    let item = item_for_app(&App { id, name: String::new(), exe: None, kind })?;
    let pidl = unsafe { SHGetIDListFromObject(&item)? };
    let mut info =
        SHELLEXECUTEINFOW { fMask: SEE_MASK_INVOKEIDLIST | SEE_MASK_NOASYNC, lpIDList: pidl.cast(), ..info(admin) };
    let result = unsafe { ShellExecuteExW(&mut info) };
    unsafe { ILFree(Some(pidl)) };
    result
}

fn run_target(target: &str, parameters: &str, admin: bool) -> Result<()> {
    let (target, parameters) = (HSTRING::from(target), HSTRING::from(parameters));
    let mut info =
        SHELLEXECUTEINFOW { lpFile: PCWSTR(target.as_ptr()), lpParameters: PCWSTR(parameters.as_ptr()), ..info(admin) };
    unsafe { ShellExecuteExW(&mut info) }
}

fn select(path: &str) -> Result<()> {
    let mut item = std::ptr::null_mut();
    unsafe {
        SHParseDisplayName(&HSTRING::from(path), None, &mut item, 0, None)?;
        let shown = SHOpenFolderAndSelectItems(item, None, 0);
        ILFree(Some(item));
        shown
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn jobs_survive_the_trip_through_arguments() {
        let text = |s: &str| s.to_string();
        for job in [
            Job::App { kind: AppKind::Shell, id: text("Some.App_hash!App"), admin: true },
            Job::App { kind: AppKind::Shortcut, id: text(r"C:\Start Menu\An app.lnk"), admin: false },
            Job::Target { target: text("cmd.exe"), parameters: text("/s /k \"echo \"a b\"\""), admin: true },
            Job::Target { target: text("https://example.com/?a=\"b\"&c"), parameters: String::new(), admin: false },
            Job::InFolder(text(r"C:\a folder\")),
        ] {
            assert_eq!(Job::from_arguments(&job.to_arguments()), Some(job));
        }
    }

    #[test]
    fn anything_else_is_refused() {
        for arguments in ["", "app", "app user", "app user id more", "target user x", "other user x"] {
            let arguments: Vec<String> = arguments.split(' ').map(String::from).collect();
            assert_eq!(Job::from_arguments(&arguments), None, "{arguments:?}");
        }
    }
}
