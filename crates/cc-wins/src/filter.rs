//! The taskbar rule as a pure function.

use windows::Win32::UI::WindowsAndMessaging::{WS_EX_APPWINDOW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_WINDOWEDGE};

/// What Windows says about a window. `exe` is the file name, empty while not yet known.
#[derive(Clone, Copy, Debug)]
pub struct Facts<'a> {
    pub top_level: bool,
    pub visible: bool,
    /// Hidden by the system: another virtual desktop, a suspended Store app, a pre-launched ghost.
    pub cloaked: bool,
    pub own_process: bool,
    pub owned: bool,
    /// Carries `ITaskList_Deleted`: the app asked for its button to be removed.
    pub deleted: bool,
    pub ex_style: u32,
    pub class: &'a str,
    pub title: &'a str,
    pub exe: &'a str,
}

const IGNORED_CLASSES: &[&str] = &[
    "Progman",
    "Shell_TrayWnd",
    "Shell_SecondaryTrayWnd",
    "DV2ControlHost",
    "Windows.UI.Composition.DesktopWindowContentBridge",
    "ForegroundStaging",
    "ApplicationManager_DesktopShellWindow",
    "WorkerW",
    "Button",
    "Windows.UI.Input.InputSite.WindowClass",
    "Windows.Internal.Shell.TabProxyWindow",
    "Microsoft-Windows-Sts-ComponentHost-Elevated",
    "SysListView32",
    "XamlExplorerHostIslandWindow_WASDK",
    "Microsoft.UI.Content.PopupWindowSiteBridge",
    "Microsoft.UI.Content.DesktopChildSiteBridge",
    "SysHeader32",
    "#32768",
    "msctls_statusbar32",
    "DirectUIHWND",
    "SHELLDLL_DefView",
    // The stand-in Windows draws over a hung window; the real window stays on the list.
    "Ghost",
];

/// Shell surfaces unless they have a window edge.
const EDGELESS_SHELL_CLASSES: &[&str] =
    &["ApplicationFrameWindow", "Windows.UI.Core.CoreWindow", "StartMenuSizingFrame", "Shell_LightDismissOverlay"];

/// Shell surfaces only when Explorer owns them; other apps may reuse these names.
const EXPLORER_SHELL_CLASSES: &[&str] =
    &["ImmersiveBackgroundWindow", "SearchPane", "NativeHWNDHost", "Shell_CharmWindow", "ImmersiveLauncher"];

const IGNORED_EXES: &[&str] = &["SearchHost.exe"];

/// Whether a window gets a taskbar button.
pub fn belongs(f: &Facts) -> bool {
    let has = |bits: u32| f.ex_style & bits != 0;
    let app_window = has(WS_EX_APPWINDOW.0);

    f.top_level
        && f.visible
        && !f.cloaked
        && !f.own_process
        && !f.deleted
        && !f.title.trim().is_empty()
        && (!f.owned || app_window)
        && (!has(WS_EX_NOACTIVATE.0) || app_window)
        && !has(WS_EX_TOOLWINDOW.0)
        && !IGNORED_CLASSES.contains(&f.class)
        && !(EDGELESS_SHELL_CLASSES.contains(&f.class) && !has(WS_EX_WINDOWEDGE.0))
        && !(EXPLORER_SHELL_CLASSES.contains(&f.class) && f.exe.eq_ignore_ascii_case("explorer.exe"))
        && !IGNORED_EXES.iter().any(|x| f.exe.eq_ignore_ascii_case(x))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app() -> Facts<'static> {
        Facts {
            top_level: true,
            visible: true,
            cloaked: false,
            own_process: false,
            owned: false,
            deleted: false,
            ex_style: WS_EX_WINDOWEDGE.0,
            class: "Notepad",
            title: "a.txt - Notepad",
            exe: "Notepad.exe",
        }
    }

    #[test]
    fn ordinary_window_belongs() {
        assert!(belongs(&app()));
        assert!(belongs(&Facts { ex_style: 0, ..app() }), "no window edge is fine for ordinary classes");
        assert!(belongs(&Facts { exe: "", ..app() }), "exe not yet known");
    }

    #[test]
    fn hidden_things_do_not() {
        for f in [
            Facts { top_level: false, ..app() },
            Facts { visible: false, ..app() },
            Facts { cloaked: true, ..app() },
            Facts { own_process: true, ..app() },
            Facts { deleted: true, ..app() },
            Facts { title: "", ..app() },
            Facts { title: "  ", ..app() },
        ] {
            assert!(!belongs(&f), "{f:?}");
        }
    }

    #[test]
    fn styles_and_owner() {
        let edge = WS_EX_WINDOWEDGE.0;
        let appw = edge | WS_EX_APPWINDOW.0;
        assert!(!belongs(&Facts { owned: true, ..app() }));
        assert!(belongs(&Facts { owned: true, ex_style: appw, ..app() }));
        assert!(!belongs(&Facts { ex_style: edge | WS_EX_NOACTIVATE.0, ..app() }));
        assert!(belongs(&Facts { ex_style: appw | WS_EX_NOACTIVATE.0, ..app() }));
        assert!(!belongs(&Facts { ex_style: edge | WS_EX_TOOLWINDOW.0, ..app() }));
        assert!(!belongs(&Facts { ex_style: appw | WS_EX_TOOLWINDOW.0, ..app() }));
    }

    #[test]
    fn shell_classes_and_processes() {
        assert!(!belongs(&Facts { class: "Progman", ..app() }));
        assert!(!belongs(&Facts { class: "Ghost", ..app() }));
        assert!(belongs(&Facts { class: "ApplicationFrameWindow", ..app() }));
        assert!(!belongs(&Facts { class: "ApplicationFrameWindow", ex_style: 0, ..app() }));
        assert!(!belongs(&Facts { class: "Windows.UI.Core.CoreWindow", ex_style: 0, ..app() }));
        assert!(!belongs(&Facts { class: "NativeHWNDHost", exe: "Explorer.EXE", ..app() }));
        assert!(belongs(&Facts { class: "NativeHWNDHost", exe: "setup.exe", ..app() }));
        assert!(belongs(&Facts { class: "CabinetWClass", exe: "explorer.exe", ..app() }), "File Explorer");
        assert!(!belongs(&Facts { exe: "searchhost.exe", ..app() }));
    }
}
