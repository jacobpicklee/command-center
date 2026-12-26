//! The process with the switcher.

use super::windows_of_ours::TITLE;
use cc_core::{App, Ctx, Event, Module, ModuleDef, Part, Result};
use std::path::PathBuf;
use std::time::Duration;

static OURS: &[ModuleDef] = &[
    ModuleDef {
        id: "switcher",
        name: "Switcher",
        about: "",
        listed: true,
        parts: &[Part { name: "switcher", load: |ctx| cc_switcher::load_with(ctx, |w| w.title.starts_with(TITLE)) }],
    },
    HELPER,
];
static ALL: &[ModuleDef] = &[
    ModuleDef {
        id: "switcher",
        name: "Switcher",
        about: "",
        listed: true,
        parts: &[Part { name: "switcher", load: cc_switcher::load }],
    },
    HELPER,
];
const HELPER: ModuleDef =
    ModuleDef { id: "helper", name: "", about: "", listed: false, parts: &[Part { name: "helper", load: helper }] };

const TOGGLE: u32 = 1;

/// Hangs or turns the switcher off and on when it is told to, and ends the program with the one that started it.
struct Helper(Ctx, usize);

enum Msg {
    Hang(u64),
    /// How often off or on.
    Toggle(usize),
    Quit,
}

fn helper(ctx: &Ctx) -> Result<Box<dyn Module>> {
    let tell = ctx.poster().callback(|m: Msg| m);
    std::thread::spawn(move || {
        for line in std::io::stdin().lines().map_while(|l| l.ok()) {
            if let Some(ms) = line.strip_prefix("hang ").and_then(|ms| ms.parse().ok()) {
                tell(Msg::Hang(ms));
            }
            if let Some(times) = line.strip_prefix("toggle ").and_then(|n| n.parse::<usize>().ok()) {
                tell(Msg::Toggle(2 * times));
            }
        }
        tell(Msg::Quit);
    });
    // The guard does this in the real program.
    cc_shell::keys::set_ui(ctx.main_window());
    println!("ready");
    Ok(Box::new(Helper(ctx.clone(), 0)))
}

impl Module for Helper {
    fn event(&mut self, event: Event) {
        if let Event::Timer(TOGGLE) = event {
            if self.1 == 0 {
                self.0.cancel(TOGGLE);
                return println!("toggled");
            }
            self.1 -= 1;
            return self.0.set_module("switcher", self.1.is_multiple_of(2));
        }
        let Event::Message(m) = event else { return };
        match m.downcast::<Msg>().map(|m| *m) {
            Ok(Msg::Hang(ms)) => {
                std::thread::sleep(Duration::from_millis(ms));
                println!("awake");
            }
            Ok(Msg::Toggle(times)) => {
                self.1 = times;
                self.0.timer(TOGGLE, Duration::from_millis(60));
            }
            Ok(Msg::Quit) => self.0.quit(),
            Err(_) => {}
        }
    }
}

pub fn run(config: PathBuf, all: bool) -> std::result::Result<(), String> {
    let app = App::with_config(if all { ALL } else { OURS }, |_| {}, config).map_err(|e| e.to_string())?;
    app.run();
    Ok(())
}
