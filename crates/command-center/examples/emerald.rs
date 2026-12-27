//! The Emerald widget on the real desktop, with a config and a save of its own:
//! `cargo run --release -p command-center --example emerald`
//!
//! Plays for 15 s and prints what that costs, saves a picture of the widget, pauses it, then turns the widgets off and on
//! 20 times and looks for leaks and helpers that stayed. About 35 s. `hand` only shows it, for 50 s.
//!
//! The emulator and the game come from `vendor\emerald`.

use cc_core::{App, Button, Ctx, Event, Input, Module, ModuleDef, Part, Result, System, Widget, WidgetInput, shot};
use cc_games::emerald::{self, view::SWITCH};
use std::path::{Path, PathBuf};
use std::process::{Command, exit};
use std::thread::sleep;
use std::time::Duration;

static MODULES: &[ModuleDef] = &[
    ModuleDef {
        id: "games",
        name: "",
        about: "",
        listed: true,
        parts: &[Part { name: "widget", load: emerald::load }],
    },
    ModuleDef {
        id: "widgets",
        name: "",
        about: "",
        listed: true,
        parts: &[Part { name: "widgets", load: cc_widgets::load }],
    },
    ModuleDef { id: "center", name: "", about: "", listed: true, parts: &[Part { name: "test", load: Test::load }] },
];

enum Msg {
    Widgets(bool),
    Click,
    Picture(&'static str),
    Quit,
}

struct Test(Ctx, u32);

impl Test {
    fn load(ctx: &Ctx) -> Result<Box<dyn Module>> {
        let post = ctx.poster();
        std::thread::spawn(move || {
            script(&|msg| post.send(msg));
            post.send(Msg::Quit);
        });
        Ok(Box::new(Test(ctx.clone(), 0)))
    }
}

impl Module for Test {
    fn event(&mut self, event: Event) {
        match event {
            Event::System(System::WidgetsChanged | System::WidgetPicture(_)) => self.1 += 1,
            Event::Message(m) => match m.downcast::<Msg>().map(|m| *m) {
                Ok(Msg::Widgets(on)) => self.0.set_module("widgets", on),
                Ok(Msg::Click) => {
                    let click = Input::Click { id: SWITCH, button: Button::Left, x: 0.0, y: 0.0, double: false };
                    self.0.widget_input("emerald", WidgetInput::Input(click));
                }
                Ok(Msg::Picture(name)) => {
                    println!("drawn {} times", self.1);
                    if let Some(widget) = self.0.widgets().first() {
                        let path = root().join(format!("target/shots/command-center-emerald-{name}.png"));
                        let (w, h) = widget.size;
                        let drawn = shot::png(&path, w, h, None, shot::DESKTOP, |c| {
                            Widget::paint_frame(c);
                            self.0.paint_widget(widget, c);
                        });
                        println!("{}: {drawn:?}", path.display());
                    }
                }
                Ok(Msg::Quit) => self.0.quit(),
                Err(_) => {}
            },
            _ => {}
        }
    }
}

fn script(tell: &dyn Fn(Msg)) {
    let wait = |ms| sleep(Duration::from_millis(ms));
    if std::env::args().nth(1).as_deref() == Some("hand") {
        return wait(50_000);
    }
    wait(1000);
    cost("started");
    wait(15_000);
    cost("15 s later");
    tell(Msg::Picture("playing"));
    tell(Msg::Click);
    wait(1000);
    tell(Msg::Picture("paused"));
    cost("paused");
    tell(Msg::Click);
    for round in 0..20 {
        tell(Msg::Widgets(false));
        wait(150);
        tell(Msg::Widgets(true));
        wait(350);
        if round == 4 {
            cost("off and on 5 times");
        }
    }
    cost("off and on 20 times");
    tell(Msg::Widgets(false));
    wait(500);
    cost("off");
}

/// Of this process and the helpers.
fn cost(when: &str) {
    println!("{when}:");
    let ask = format!(
        "$all = @({0}) + @((Get-CimInstance Win32_Process -Filter 'ParentProcessId={0}').ProcessId); \
         Get-Process -Id $all -ErrorAction SilentlyContinue | Where-Object Name -eq emerald | ForEach-Object {{ \
         '  {{0,-5}} {{1:n1}} MB, {{2:n2}} s of processor time, {{3}} handles, {{4}} threads' -f \
         $(if ($_.Id -eq {0}) {{ 'we' }} else {{ 'game' }}), \
         ($_.PrivateMemorySize64/1MB), $_.CPU, $_.HandleCount, $_.Threads.Count }}",
        std::process::id()
    );
    let _ = Command::new("pwsh").args(["-NoProfile", "-Command", &ask]).status();
}

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn main() -> Result<()> {
    if std::env::args().nth(1).as_deref() == Some(emerald::HELPER) {
        exit(emerald::helper());
    }
    let exe = std::env::current_exe()?;
    for file in ["emerald.dll", "emerald.gba", "emerald.sav"] {
        std::fs::copy(root().join("vendor/emerald").join(file), exe.with_file_name(file))?;
    }
    let own = std::env::temp_dir().join("command-center-emerald");
    let _ = std::fs::remove_dir_all(&own);
    std::fs::create_dir_all(&own)?;
    std::fs::create_dir_all(root().join("target/shots"))?;
    // Where the save and the log go, also for the helper. Nothing else runs here yet.
    unsafe { std::env::set_var("LOCALAPPDATA", &own) };
    let config = own.join("config.toml");
    std::fs::write(&config, "[hotkeys]\noverlay = \"Ctrl+Alt+Shift+F23\"\nlauncher = \"Ctrl+Alt+Shift+F24\"\n")?;

    let lock = root().join("target/live-desktop.lock");
    if std::fs::create_dir(&lock).is_err() {
        eprintln!("someone else holds the desktop lock");
        exit(3);
    }
    // A run that hangs ends all the same, and its window with it.
    let held = lock.clone();
    std::thread::spawn(move || {
        sleep(Duration::from_secs(70));
        eprintln!("out of time");
        let _ = std::fs::remove_dir(held);
        exit(2);
    });
    if let Ok(app) = App::with_config(MODULES, |_| {}, config) {
        app.run();
    }
    std::fs::remove_dir(lock)?;
    println!("log: {}", std::fs::read_to_string(own.join("command-center/log.txt")).unwrap_or_default());
    std::fs::remove_dir_all(own)?;
    Ok(())
}
