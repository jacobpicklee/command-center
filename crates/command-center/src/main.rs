//! command-center: bars, launcher, Start menu and notification center for Windows 11.
//!
//! - no arguments: run
//! - `--quit`: end the running copy normally
//! - `--restore`: put the Windows taskbar back, whatever state things are in
//! - `--open ...`: used by the program itself, see `cc_apps::open_with`
//! - `--shell`: used by the program itself, see `cc_apps::serve`
//! - `--discord-friends`: used by the program itself, see `cc_discord::helper`
//! - `--emerald`: used by the program itself, see `cc_emerald::helper`
//! - `--guard ...`: used by the program itself, see `cc_shell::guard`
#![windows_subsystem = "windows"]

#[cfg(feature = "crash-test")]
mod crash_test;
mod overlay;
mod windows_bits;

use cc_base::log;
use cc_core::{Action, App, Ctx, Event, Module, ModuleDef, Part, Result, System};
use cc_shell::{guard, keys, taskbar};

static MODULES: &[ModuleDef] = &[
    ModuleDef {
        id: "overlay",
        name: "Overlay",
        about: "",
        listed: false,
        parts: &[Part { name: "overlay", load: overlay::load }, Part { name: "autostart", load: Autostart::load }],
    },
    ModuleDef {
        id: "bars",
        name: "Bars",
        about: "top bar, tray and dock",
        listed: true,
        parts: &[Part { name: "top bar", load: cc_topbar::load }, Part { name: "dock", load: cc_dock::load }],
    },
    ModuleDef {
        id: "launcher",
        name: "Launcher",
        about: "search with Ctrl+Tab",
        listed: true,
        parts: &[Part { name: "launcher", load: cc_launcher::load }],
    },
    ModuleDef {
        id: "start",
        name: "Start",
        about: "Start menu on the Win key",
        listed: true,
        parts: &[Part { name: "Start menu", load: cc_start::load }],
    },
    ModuleDef {
        id: "center",
        name: "Center",
        about: "notifications, quick settings, monitors",
        listed: true,
        parts: &[
            Part { name: "center", load: cc_center::load },
            Part { name: "PC widget", load: cc_center::gauges::load },
        ],
    },
    ModuleDef {
        id: "music",
        name: "Music",
        about: "Spotify on the top bar",
        listed: true,
        parts: &[Part { name: "music", load: cc_music::load }],
    },
    ModuleDef {
        id: "games",
        name: "Games",
        about: "play and update games",
        listed: true,
        parts: &[
            Part { name: "games", load: cc_games::load },
            Part { name: "Emerald widget", load: cc_games::emerald::load },
        ],
    },
    ModuleDef {
        id: "discord",
        name: "Discord",
        about: "friends, messages and servers on the desktop",
        listed: true,
        parts: &[Part { name: "Discord", load: cc_chat::load }],
    },
    ModuleDef {
        id: "screenshots",
        name: "Screenshots",
        about: "PrtSc, with Ctrl for an area",
        listed: true,
        parts: &[Part { name: "screenshots", load: cc_screenshots::load }],
    },
    ModuleDef {
        id: "clipboard",
        name: "Clipboard",
        about: "what you copied, on Win+V",
        listed: true,
        parts: &[Part { name: "clipboard", load: cc_clipboard::load }],
    },
    ModuleDef {
        id: "switcher",
        name: "Switcher",
        about: "open windows, on Alt+Tab",
        listed: true,
        parts: &[Part { name: "switcher", load: cc_switcher::load }],
    },
    ModuleDef {
        id: "widgets",
        name: "Widgets",
        about: "games, music, Discord and this PC",
        listed: true,
        parts: &[Part { name: "widgets", load: cc_widgets::load }],
    },
    ModuleDef {
        id: "remote",
        name: "Remote",
        about: "a page for your phone, through Tailscale",
        listed: true,
        parts: &[Part { name: "remote", load: cc_remote::load }],
    },
    #[cfg(feature = "crash-test")]
    ModuleDef {
        id: "crash-test",
        name: "Crash test",
        about: "",
        listed: false,
        parts: &[Part { name: "crash test", load: crash_test::load }],
    },
];

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let code = match args.first().map(String::as_str) {
        Some("--guard") => guard::run(&args),
        Some(cc_chat::HELPER) => cc_chat::helper(),
        Some(cc_games::emerald::HELPER) => cc_games::emerald::helper(),
        Some(cc_apps::OPEN) => report(cc_apps::open_from_arguments(args.get(1..).unwrap_or_default())),
        Some(cc_apps::SHELL) => i32::from(cc_apps::serve().is_err()),
        Some("--restore") => report(taskbar::restore()),
        Some("--quit") => i32::from(!windows_bits::ask_to_quit()),
        _ => report(run()),
    };
    std::process::exit(code);
}

fn report(result: Result<()>) -> i32 {
    match result {
        Ok(()) => 0,
        Err(e) => {
            log!("stopped: {e}");
            1
        }
    }
}

fn run() -> Result<()> {
    let Some(_only) = windows_bits::only_instance() else { return Ok(()) };
    guard::install_crash_handlers();
    // If an earlier run was cut off, start from a normal desktop even when no module needs the taskbar.
    // Explorer may still be starting at login; the dock then picks up the saved state itself.
    if let Err(e) = taskbar::restore() {
        log!("taskbar not restored at start: {e}");
    }
    if let Ok(exe) = std::env::current_exe() {
        cc_apps::open_with(exe);
    }
    let app = App::new(MODULES, stock_windows)?;
    let guard = guard::Guard::spawn(app.ctx().main_window())
        // Without it the program still restores everything on exit and on crashes, just not when killed.
        .inspect_err(|e| log!("running without a guard: {e}"));
    app.run();
    drop(guard);
    Ok(())
}

/// What Windows itself does when no module of ours answers.
fn stock_windows(action: Action) {
    match action {
        Action::Start => keys::send_native(keys::Combo::WinTap),
        Action::Notifications => keys::send_native(keys::Combo::WinN),
        Action::QuickSettings => keys::send_native(keys::Combo::WinA),
        Action::Clipboard => keys::send_native(keys::Combo::WinV),
        Action::Overlay
        | Action::Launcher
        | Action::Player
        | Action::PlayPause
        | Action::NextTrack
        | Action::Capture(_)
        | Action::Page(_) => {}
    }
}

/// Keeps the login entry in step with the setting.
struct Autostart {
    ctx: Ctx,
    current: bool,
}

impl Autostart {
    fn load(ctx: &Ctx) -> Result<Box<dyn Module>> {
        let current = ctx.config().start_with_windows;
        // Written again on every start, in case the exe has moved.
        if current {
            windows_bits::set_autostart(true);
        }
        Ok(Box::new(Autostart { ctx: ctx.clone(), current }))
    }
}

impl Module for Autostart {
    fn event(&mut self, event: Event) {
        if let Event::System(System::Resumed) = event {
            keys::renew();
        }
        if let Event::System(System::ConfigChanged) = event {
            let wanted = self.ctx.config().start_with_windows;
            if wanted != self.current {
                self.current = wanted;
                windows_bits::set_autostart(wanted);
            }
        }
    }
}
