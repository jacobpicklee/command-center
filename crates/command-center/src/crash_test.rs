//! Only in builds with the `crash-test` feature. `CC_CRASH` says what to do five seconds after the start:
//! break the program on purpose, so `tools/live-test.ps1` can check that the desktop recovers, or wear it out
//! or look at each panel once, and write its memory use to `soak.txt` beside the log.

use cc_core::{Action, Ctx, Event, Module, Result};
use std::fmt::Write;
use std::time::Duration;
use windows::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX2};
use windows::Win32::System::Threading::{
    GR_GDIOBJECTS, GR_USEROBJECTS, GetCurrentProcess, GetGuiResources, GetProcessHandleCount,
};

const START: u32 = 1;
const STEP: u32 = 2;

struct CrashTest {
    ctx: Ctx,
    how: String,
    step: usize,
    report: String,
}

pub fn load(ctx: &Ctx) -> Result<Box<dyn Module>> {
    // The copy that replaces a broken one inherits `CC_CRASH`, but has to keep running.
    let replaces = std::fs::remove_file(mark()).is_ok();
    let how = if replaces { String::new() } else { std::env::var("CC_CRASH").unwrap_or_default() };
    if !how.is_empty() {
        ctx.once(START, Duration::from_secs(5));
    }
    Ok(Box::new(CrashTest { ctx: ctx.clone(), how, step: 0, report: String::new() }))
}

impl Module for CrashTest {
    fn event(&mut self, event: Event) {
        match event {
            Event::Timer(START) => self.start(),
            Event::Timer(STEP) if self.how == "open" => self.open_everything(),
            Event::Timer(STEP) if self.how == "idle" => {
                self.record("idle");
                self.ctx.quit();
            }
            Event::Timer(STEP) if self.how == "panels" => self.look_at_panels(),
            Event::Timer(STEP) if self.how == "widgets" => self.look_at_widgets(),
            Event::Timer(STEP) => self.toggle_everything(),
            _ => {}
        }
    }
}

fn mark() -> std::path::PathBuf {
    cc_base::data_dir().join("crash-test.done")
}

impl CrashTest {
    fn start(&mut self) {
        if matches!(self.how.as_str(), "violation" | "stack" | "abort" | "hang") {
            let _ = std::fs::write(mark(), "");
        }
        match self.how.as_str() {
            "violation" => unsafe { std::ptr::null_mut::<u32>().write_volatile(1) },
            "stack" => overflow(0),
            "abort" => std::process::abort(),
            "hang" => loop {
                std::thread::sleep(Duration::from_secs(1));
            },
            "open" => self.ctx.timer(STEP, Duration::from_millis(120)),
            "toggle" => self.ctx.timer(STEP, Duration::from_millis(500)),
            "idle" => self.ctx.once(STEP, Duration::from_secs(5)),
            "panels" => self.ctx.timer(STEP, Duration::from_millis(1500)),
            "widgets" => self.ctx.timer(STEP, Duration::from_millis(700)),
            // Only this module may go; everything else has to keep running.
            _ => panic!("crash test"),
        }
    }

    /// Measures before the first panel, and with each one open and closed again.
    fn look_at_panels(&mut self) {
        const PANELS: [(&str, Action); 7] = [
            ("overlay", Action::Overlay),
            ("launcher", Action::Launcher),
            ("start", Action::Start),
            ("notifications", Action::Notifications),
            ("quick settings", Action::QuickSettings),
            ("player", Action::Player),
            ("clipboard", Action::Clipboard),
        ];
        let (panel, phase) = (self.step / 3, self.step % 3);
        if self.step == 0 {
            self.record("idle");
        }
        let Some((name, action)) = PANELS.get(panel).copied() else {
            self.ctx.cancel(STEP);
            return self.ctx.quit();
        };
        match phase {
            0 => self.ctx.act(action),
            1 => {
                self.record(&format!("{name} open"));
                self.ctx.act(action);
            }
            _ => self.record(&format!("{name} closed")),
        }
        self.step += 1;
    }

    /// Turns the widgets off and on, and then the modules they come from, five times. Measures with and without them.
    fn look_at_widgets(&mut self) {
        const MODULES: [&str; 3] = ["widgets", "games", "music"];
        const ROUND: usize = 2 * MODULES.len();
        match self.step % ROUND {
            0 => self.record("widgets on"),
            1 => self.record("widgets off"),
            _ => {}
        }
        if self.step == 5 * ROUND {
            self.ctx.cancel(STEP);
            return self.ctx.quit();
        }
        self.ctx.set_module(MODULES[self.step / 2 % MODULES.len()], self.step % 2 == 1);
        self.step += 1;
    }

    /// Opens and closes every panel in turn.
    fn open_everything(&mut self) {
        // On its music page, because the page of a game would ask the game's server every time.
        const ACTIONS: [[Action; 2]; 8] = [
            [Action::Page("music"), Action::Overlay],
            [Action::Page("monitors"), Action::Overlay],
            [Action::Launcher; 2],
            [Action::Start; 2],
            [Action::Notifications; 2],
            [Action::QuickSettings; 2],
            [Action::Player; 2],
            [Action::Clipboard; 2],
        ];
        const ROUND: usize = 2 * ACTIONS.len();
        self.measure(8 * ROUND, 40 * ROUND);
        self.ctx.act(ACTIONS[self.step / 2 % ACTIONS.len()][self.step % 2]);
        self.step += 1;
    }

    /// Unloads and loads every module in turn.
    fn toggle_everything(&mut self) {
        let ids: Vec<&str> = self.ctx.modules().iter().map(|m| m.id).collect();
        let round = 2 * ids.len();
        self.measure(2 * round, 10 * round);
        self.ctx.set_module(ids[self.step / 2 % ids.len()], self.step % 2 == 1);
        self.step += 1;
    }

    /// Takes a measurement every `every` steps, and ends the program after `last`.
    fn measure(&mut self, every: usize, last: usize) {
        if !self.step.is_multiple_of(every) {
            return;
        }
        self.record(&format!("{} {:>4}", self.how, self.step));
        if self.step >= last {
            self.ctx.cancel(STEP);
            self.ctx.quit();
        }
    }

    fn record(&mut self, what: &str) {
        let process = unsafe { GetCurrentProcess() };
        let mut memory = PROCESS_MEMORY_COUNTERS_EX2::default();
        let size = size_of::<PROCESS_MEMORY_COUNTERS_EX2>() as u32;
        let _ = unsafe { GetProcessMemoryInfo(process, (&raw mut memory).cast(), size) };
        let mut handles = 0;
        let _ = unsafe { GetProcessHandleCount(process, &mut handles) };
        let [gdi, user] = [GR_GDIOBJECTS, GR_USEROBJECTS].map(|kind| unsafe { GetGuiResources(process, kind) });
        let private = memory.PrivateUsage as f64 / 1_048_576.0;
        let _ = writeln!(self.report, "{what}: {private:5.1} MB, {handles} handles, {gdi} GDI, {user} USER");
        let _ = std::fs::write(cc_base::data_dir().join("soak.txt"), &self.report);
    }
}

#[allow(unconditional_recursion)]
fn overflow(depth: u64) {
    let big = std::hint::black_box([depth; 512]);
    overflow(big[7] + 1);
    std::hint::black_box(big);
}
