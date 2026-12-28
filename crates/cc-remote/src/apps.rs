//! Processes, as the programs a person knows.

use cc_sys::processes::Proc;
use serde::Serialize;
use std::path::{Path, PathBuf};

/// Every process of one exe.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct App {
    /// The path of the exe.
    pub id: String,
    pub name: String,
    pub memory: u64,
    pub processes: u32,
    /// Has a window that can be asked to close.
    pub window: bool,
}

fn same(a: &Path, b: &Path) -> bool {
    a.as_os_str().eq_ignore_ascii_case(b.as_os_str())
}

/// Whether the phone may see and end it. `windows` is the folder of Windows.
fn offered(exe: &Path, window: bool, windows: &Path) -> bool {
    let name = exe.file_name().unwrap_or_default();
    // Tailscale disconnects without its tray icon, and the phone could not undo that.
    if name.eq_ignore_ascii_case("tailscale-ipn.exe") {
        return false;
    }
    // Parts of Windows: only those that somebody has opened, such as Notepad. Start and the like are never.
    let lower = |p: &Path| PathBuf::from(p.to_string_lossy().to_lowercase());
    match lower(exe).strip_prefix(lower(windows)) {
        Ok(inside) => window && !inside.starts_with("systemapps"),
        Err(_) => true,
    }
}

/// The biggest first. `open` has the exe of each window.
pub fn group(procs: &[Proc], open: &[PathBuf], windows: &Path, mut name: impl FnMut(&Path) -> String) -> Vec<App> {
    let mut apps: Vec<App> = Vec::new();
    for p in procs {
        let known = apps.iter_mut().find(|a| same(a.id.as_ref(), &p.path));
        if let Some(app) = known {
            app.memory += p.memory;
            app.processes += 1;
            continue;
        }
        let window = open.iter().any(|exe| same(exe, &p.path));
        if offered(&p.path, window, windows) {
            let id = p.path.to_string_lossy().into_owned();
            apps.push(App { id, name: name(&p.path), memory: p.memory, processes: 1, window });
        }
    }
    apps.sort_by(|a, b| b.memory.cmp(&a.memory).then_with(|| a.id.cmp(&b.id)));
    apps
}

/// The processes of an app, the oldest first: that one would start the others again.
pub fn members<'a>(procs: &'a [Proc], app: &App) -> Vec<&'a Proc> {
    let mut found: Vec<&Proc> = procs.iter().filter(|p| same(&p.path, app.id.as_ref())).collect();
    found.sort_by_key(|p| p.started);
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    fn proc(pid: u32, path: &str, memory: u64) -> Proc {
        let name = Path::new(path).file_name().unwrap().to_string_lossy().into_owned();
        Proc { pid, name, path: path.into(), memory, started: 100 - u64::from(pid) }
    }

    fn apps(procs: &[Proc], open: &[&str]) -> Vec<App> {
        let open: Vec<PathBuf> = open.iter().map(PathBuf::from).collect();
        group(procs, &open, Path::new(r"C:\WINDOWS"), |p| p.file_stem().unwrap().to_string_lossy().into_owned())
    }

    #[test]
    fn processes_of_one_exe_are_one_app() {
        let procs = [
            proc(1, r"C:\a\chat.exe", 10),
            proc(2, r"C:\b\game.exe", 25),
            proc(3, r"C:\A\Chat.exe", 20),
            proc(4, r"C:\other\chat.exe", 1),
        ];
        let found = apps(&procs, &[r"c:\a\chat.exe"]);
        let short: Vec<_> = found.iter().map(|a| (a.name.as_str(), a.memory, a.processes, a.window)).collect();
        assert_eq!(short, [("chat", 30, 2, true), ("game", 25, 1, false), ("chat", 1, 1, false)]);
        let pids: Vec<u32> = members(&procs, &found[0]).iter().map(|p| p.pid).collect();
        assert_eq!(pids, [3, 1], "the oldest first, and not the other chat");
    }

    #[test]
    fn leaves_out_windows_itself_and_tailscale() {
        let procs = [
            proc(1, r"C:\Windows\System32\notepad.exe", 1),
            proc(2, r"C:\Windows\System32\RuntimeBroker.exe", 1),
            proc(3, r"C:\Windows\SystemApps\Start\Start.exe", 1),
            proc(4, r"C:\Program Files\Tailscale\Tailscale-IPN.exe", 1),
            proc(5, r"C:\WindowsApps\thing.exe", 1),
        ];
        let open = [procs[0].path.to_str().unwrap(), procs[2].path.to_str().unwrap(), procs[3].path.to_str().unwrap()];
        let mut names: Vec<_> = apps(&procs, &open).into_iter().map(|a| a.name).collect();
        names.sort();
        assert_eq!(names, ["notepad", "thing"]);
    }
}
