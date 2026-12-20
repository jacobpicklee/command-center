//! Only the Games pages, in a frame that stands in for the overlay, on a temporary config.
//!
//! `live` stays for 50 s, and Ctrl+Alt+Shift+F23 brings the page back after it has closed. `live 120` stays longer.
//!
//! `live 120 Ash Birch` lists these accounts, and a group of all of them. They have to be in Credential Manager
//! already. Opening the page then asks the game's server and checks the installed files. **Play, Update, Remove and
//! adding an account do what they say, with the real game.** Games that were started go on when this ends.
//!
//! Prints private memory and handles every 10 s, and whether the page is open.

use cc_core::{
    Action, App, Ctx, Event, Input, Kind, Module, ModuleDef, Page, PageInput, Part, PxRect, Result, Surface, System,
    primary,
};
use std::time::Duration;
use windows::Win32::System::ProcessStatus::{
    K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX,
};
use windows::Win32::System::Threading::{GetCurrentProcess, GetProcessHandleCount};

const END: u32 = 1;
const REPORT: u32 = 2;
const ESC: u16 = 0x1B;

static MODULES: &[ModuleDef] = &[
    ModuleDef {
        id: "games",
        name: "Games",
        about: "",
        listed: true,
        parts: &[Part { name: "games", load: cc_games::load }],
    },
    ModuleDef { id: "frame", name: "", about: "", listed: false, parts: &[Part { name: "frame", load: Frame::load }] },
];

/// Shows the first page in a panel of the overlay's size.
struct Frame {
    ctx: Ctx,
    panel: Option<(Surface, &'static str)>,
}

impl Frame {
    fn load(ctx: &Ctx) -> Result<Box<dyn Module>> {
        ctx.once(END, Duration::from_secs(seconds()));
        ctx.timer(REPORT, Duration::from_secs(10));
        let mut frame = Frame { ctx: ctx.clone(), panel: None };
        frame.open()?;
        frame.report();
        Ok(Box::new(frame))
    }

    fn open(&mut self) -> Result<()> {
        let (Some(page), Some(monitor)) = (self.ctx.pages().into_iter().next(), primary()) else { return Ok(()) };
        let px = |logical: f32| (logical * monitor.scale).round() as i32;
        let (w, h) = (px(Page::OVERLAY.0), px(Page::OVERLAY.1));
        let (x, y) = (monitor.work.x + (monitor.work.w - w) / 2, monitor.work.y + (monitor.work.h - h) / 2);
        self.panel = Some((self.ctx.surface(Kind::Panel, PxRect::new(x, y, w, h), &monitor)?, page.id));
        self.ctx.page_input(page.id, PageInput::Opened);
        self.draw();
        Ok(())
    }

    fn close(&mut self) {
        if let Some((_, id)) = self.panel.take() {
            self.ctx.page_input(id, PageInput::Closed);
        }
    }

    fn page(&self) -> Option<Page> {
        let id = self.panel.as_ref()?.1;
        self.ctx.pages().into_iter().find(|p| p.id == id)
    }

    fn draw(&mut self) {
        let Some(page) = self.page() else { return };
        let ctx = self.ctx.clone();
        if let Some((surface, _)) = &mut self.panel {
            surface.draw(|c| {
                c.panel();
                ctx.paint_page(&page, c);
            });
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
        let open = if self.panel.is_some() { "open" } else { "closed" };
        println!("{open}: {mb:.1} MB private, {handles} handles");
    }
}

impl Module for Frame {
    fn event(&mut self, event: Event) {
        match event {
            Event::Surface(_, Input::Hover(_)) | Event::System(System::PagesChanged) => self.draw(),
            Event::Surface(_, Input::Blur) => self.close(),
            Event::Surface(_, Input::Key { vk: ESC, .. }) if self.page().is_none_or(|p| !p.keeps_esc) => self.close(),
            Event::Surface(id, input) => match &self.panel {
                Some((surface, page)) if surface.id() == id => self.ctx.page_input(page, PageInput::Input(input)),
                _ => {}
            },
            Event::System(System::DisplayChanged) => self.close(),
            Event::Timer(REPORT) => self.report(),
            Event::Timer(END) => self.ctx.quit(),
            _ => {}
        }
    }

    fn action(&mut self, action: Action) -> bool {
        if action != Action::Overlay {
            return false;
        }
        if self.panel.is_some() {
            self.close();
        } else if let Err(e) = self.open() {
            println!("no panel: {e}");
        }
        true
    }
}

fn seconds() -> u64 {
    std::env::args().nth(1).and_then(|s| s.parse().ok()).unwrap_or(50)
}

/// A TOML string. Names may contain anything.
fn quoted(name: &str) -> String {
    format!("{name:?}")
}

fn main() -> Result<()> {
    let names: Vec<String> = std::env::args().skip(2).map(|n| quoted(&n)).collect();
    let game = cc_play::GAMES[0].id();
    // Shortcuts the installed copy does not hold.
    let mut config = String::from("[hotkeys]\noverlay = \"Ctrl+Alt+Shift+F23\"\nlauncher = \"Ctrl+Alt+Shift+F24\"\n\n");
    for name in &names {
        config += &format!("[[games.accounts]]\ngame = \"{game}\"\nname = {name}\n\n");
    }
    if names.len() > 1 {
        config += &format!("[[games.groups]]\ngame = \"{game}\"\nname = \"All\"\naccounts = [{}]\n", names.join(", "));
    }
    let path = std::env::temp_dir().join("cc-games-live.toml");
    std::fs::write(&path, config)?;
    App::with_config(MODULES, |_| {}, path.clone())?.run();
    Ok(std::fs::remove_file(path)?)
}
