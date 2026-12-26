//! The widget of World of Warcraft without a window: prints what its rows say whenever that changes, and private memory
//! and handles every 10 s.
//!
//! `wow` watches for 60 s, `wow 300` longer. `wow 300 forever` or `wow 300 retail` also presses Play once. **That opens
//! Battle.net and the real game.** The rest is as in the program: a WoW without a window for 30 s is ended, and
//! Battle.net is closed after playing if this opened it. Quit command-center first, or two of them do that.

use cc_core::{App, Button, Ctx, Event, Input, Module, ModuleDef, Part, Result, System, WidgetInput};
use cc_games::wow::{News, Panel, view};
use std::time::{Duration, Instant};
use windows::Win32::System::ProcessStatus::{
    K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX,
};
use windows::Win32::System::Threading::{GetCurrentProcess, GetProcessHandleCount};

const END: u32 = 1;
const REPORT: u32 = 2;
const PANEL: u32 = 3;
const PLAY: u32 = 4;

static MODULES: &[ModuleDef] =
    &[ModuleDef { id: "wow", name: "", about: "", listed: false, parts: &[Part { name: "wow", load: Watch::load }] }];

struct Watch {
    ctx: Ctx,
    panel: Panel,
    start: Instant,
    said: String,
}

impl Watch {
    fn load(ctx: &Ctx) -> Result<Box<dyn Module>> {
        let seconds = std::env::args().nth(1).and_then(|s| s.parse().ok()).unwrap_or(60);
        ctx.once(END, Duration::from_secs(seconds));
        ctx.timer(REPORT, Duration::from_secs(10));
        ctx.once(PLAY, Duration::from_secs(3));
        let mut panel = Panel::new(ctx, PANEL);
        panel.input(WidgetInput::Shown { scale: 1.0 });
        Ok(Box::new(Watch { ctx: ctx.clone(), panel, start: Instant::now(), said: String::new() }))
    }

    fn play(&mut self) {
        let row = match std::env::args().nth(2).as_deref() {
            Some("forever") => 0,
            Some("retail") => 1,
            _ => return,
        };
        let click = Input::Click { id: view::PLAY + row, button: Button::Left, x: 0.0, y: 0.0, double: false };
        self.panel.input(WidgetInput::Input(click));
    }

    fn say(&mut self) {
        let Some(view) = &self.panel.shown else { return };
        let mut said: Vec<String> = view.rows.iter().map(|(wow, row)| format!("{}: {row:?}", wow.name())).collect();
        said.extend(view.card.iter().map(|card| format!("{}. {}", card.title, card.detail)));
        let said = said.join(", ");
        if said != self.said {
            println!("{:6.1} s  {said}", self.start.elapsed().as_secs_f32());
            self.said = said;
        }
    }

    fn report(&self) {
        let mut memory = PROCESS_MEMORY_COUNTERS_EX::default();
        let mut handles = 0;
        unsafe {
            let size = size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32;
            let process = GetCurrentProcess();
            let _ = K32GetProcessMemoryInfo(process, (&raw mut memory).cast::<PROCESS_MEMORY_COUNTERS>(), size);
            let _ = GetProcessHandleCount(process, &mut handles);
        }
        let mb = memory.PrivateUsage as f64 / (1024.0 * 1024.0);
        println!("{:6.1} s  {mb:.1} MB private, {handles} handles", self.start.elapsed().as_secs_f32());
    }
}

impl Module for Watch {
    fn event(&mut self, event: Event) {
        match event {
            Event::Message(m) => {
                if let Ok(news) = m.downcast::<News>() {
                    self.panel.news(*news);
                }
            }
            Event::Timer(PANEL) | Event::System(System::Resumed) => self.panel.look(),
            Event::Timer(PLAY) => self.play(),
            Event::Timer(REPORT) => self.report(),
            Event::Timer(END) => self.ctx.quit(),
            _ => {}
        }
        self.say();
    }
}

fn main() -> Result<()> {
    // Shortcuts the installed copy does not hold.
    let config = "[hotkeys]\noverlay = \"Ctrl+Alt+Shift+F23\"\nlauncher = \"Ctrl+Alt+Shift+F24\"\n";
    let path = std::env::temp_dir().join("cc-games-wow-live.toml");
    std::fs::write(&path, config)?;
    App::with_config(MODULES, |_| {}, path.clone())?.run();
    Ok(std::fs::remove_file(path)?)
}
