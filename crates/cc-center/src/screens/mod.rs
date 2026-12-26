//! The monitors: brightness for quick settings, the Monitors page, and changes that go back by themselves.
//!
//! Monitors are only asked while one of the two is open. What can leave a screen dark is tried first: another input,
//! turning off, another resolution. Unless the user says to keep it, it goes back, also when this module is unloaded.

mod names;
#[doc(hidden)]
pub mod page;
#[doc(hidden)]
pub mod trial;

use cc_core::{
    Action, Button, Canvas, Ctx, Id, Input, Kind, Page, PageIcon, PageInput, Section, Surface, SurfaceId, log, monitors,
};
use cc_sys::monitors::modes::{self, Mode};
use cc_sys::monitors::vcp::{self, Code};
use cc_sys::monitors::{Answer, Depth, Level, Monitor, Monitors, set_once};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::time::Duration;

pub const PAGE: &str = "monitors";
/// Timer: one second less to say yes.
pub const TICK: u32 = 3;
/// A monitor that comes back from another input or from being off takes a while to listen.
const PATIENCE: Duration = Duration::from_secs(8);

pub enum Msg {
    /// From the service with this number.
    List(u32, Vec<Monitor>),
    Tried(bool),
    WentBack(bool),
    Kept(bool),
}

/// Brightness of one monitor, for quick settings.
#[derive(Clone, Debug, PartialEq)]
pub struct Bright {
    pub name: String,
    /// `None` if the monitor does not say.
    pub level: Option<f32>,
    pub waiting: bool,
    /// It is off or shows another device, because the user wanted that.
    pub away: bool,
}

pub struct Screens {
    ctx: Ctx,
    service: Option<Monitors>,
    /// Counts the services, as one that was dropped may still have news waiting.
    run: u32,
    quick_open: bool,
    page_open: bool,
    view: page::View,
    /// How bright all monitors were when the slider for all was taken.
    held: Option<Vec<f32>>,
    trial: Option<Trial>,
    away: Vec<Away>,
}

/// A setting that the user wanted to stay although the monitor shows nothing of ours any more.
struct Away {
    id: String,
    code: Code,
    back: u8,
}

#[derive(Clone)]
enum Change {
    Setting { id: String, name: String, code: Code, to: u8, back: u8 },
    Mode { device: String, name: String, to: Mode },
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase {
    Starting,
    Asking,
    GoingBack,
    Stuck,
}

struct Trial {
    change: Change,
    /// Top left corner of the monitor on the desktop.
    at: (i32, i32),
    phase: Phase,
    left: u32,
    surface: Option<Surface>,
    /// Set by the first of two: the change was made, or this was dropped. The second one undoes it.
    met: Arc<AtomicBool>,
}

impl Change {
    fn make(&self) -> bool {
        match self {
            Change::Setting { id, code, to, .. } => set_once(id, *code, (*to).into(), Duration::ZERO),
            Change::Mode { device, to, .. } => worked(modes::try_out(device, *to)),
        }
    }

    fn undo(&self, patience: Duration) -> bool {
        match self {
            Change::Setting { id, code, back, .. } => set_once(id, *code, (*back).into(), patience),
            Change::Mode { .. } => worked(modes::undo()),
        }
    }

    fn title(&self) -> String {
        match self {
            Change::Setting { name, code: vcp::POWER, .. } => format!("{name} is off"),
            Change::Setting { name, code, to, .. } => format!("{name} now shows {}", names::value(*code, *to, &[*to])),
            Change::Mode { name, to, .. } => format!("{name}: {}", names::mode(to)),
        }
    }
}

fn worked(result: cc_core::Result<()>) -> bool {
    result.inspect_err(|e| log!("display mode: {e}")).is_ok()
}

impl Drop for Screens {
    fn drop(&mut self) {
        if let Some(trial) = &self.trial {
            let made = trial.met.swap(true, SeqCst);
            if made && trial.phase != Phase::Stuck {
                trial.change.undo(Duration::ZERO);
            }
        }
    }
}

impl Screens {
    pub fn new(ctx: &Ctx) -> Screens {
        let screens = Screens {
            ctx: ctx.clone(),
            service: None,
            run: 0,
            quick_open: false,
            page_open: false,
            view: page::View::default(),
            held: None,
            trial: None,
            away: Vec::new(),
        };
        screens.show();
        screens
    }

    // When to ask the monitors.

    pub fn quick(&mut self, open: bool) {
        if self.quick_open != open {
            self.quick_open = open;
            self.held = None;
            self.start();
        }
    }

    /// Starts again with what is open now.
    fn start(&mut self) {
        self.service = None;
        self.run += 1;
        let depth = match (self.page_open, self.quick_open) {
            (true, _) => Depth::Everything,
            (false, true) => Depth::Brightness,
            (false, false) => return,
        };
        let run = self.run;
        let news = self.ctx.poster().callback(move |list| crate::Msg::Screens(Msg::List(run, list)));
        self.service = Monitors::start(depth, news).inspect_err(|e| log!("no monitors: {e}")).ok();
    }

    pub fn message(&mut self, message: Msg) {
        match message {
            Msg::List(run, list) if run == self.run => {
                self.view.list = merge(&self.view.list, list);
            }
            Msg::List(..) => return,
            Msg::Tried(ok) => self.tried(ok),
            Msg::WentBack(ok) => self.went_back(ok),
            Msg::Kept(ok) => {
                if !ok {
                    self.view.note = Some("Windows did not save the new mode.".into());
                }
                self.start();
            }
        }
        self.show();
    }

    fn set(&self, id: &str, level: &Level, share: f32) {
        let value = level.at(share);
        if let Some(service) = &self.service
            && value != level.now
        {
            service.set(id, level.code, value);
        }
    }

    // Quick settings.

    pub fn bright(&self) -> Vec<Bright> {
        let bright = |m: &Monitor| Bright {
            name: m.name.clone(),
            level: m.level(vcp::BRIGHTNESS).map(Level::share),
            waiting: m.answer == Answer::Waiting,
            away: self.away.iter().any(|a| a.id == m.id),
        };
        self.view.list.iter().take(page::MOST_MONITORS).map(bright).collect()
    }

    /// Of the monitor at this place in `bright`.
    pub fn set_bright(&self, place: usize, share: f32) {
        if let Some(m) = self.view.list.get(place)
            && let Some(level) = m.level(vcp::BRIGHTNESS)
        {
            self.set(&m.id, level, share);
        }
    }

    /// The slider for all monitors. They keep their differences for as long as it is held.
    pub fn set_all(&mut self, share: f32) {
        let here = |m: &&Monitor| self.away.iter().all(|a| a.id != m.id);
        let levels = self.view.list.iter().filter(here).filter_map(|m| Some((m, m.level(vcp::BRIGHTNESS)?)));
        let now: Vec<f32> = levels.clone().map(|(_, level)| level.share()).collect();
        let held = self.held.take().filter(|h| h.len() == now.len()).unwrap_or(now);
        for ((m, level), share) in levels.zip(together(&held, share)) {
            self.set(&m.id, level, share);
        }
        self.held = Some(held);
    }

    pub fn let_go(&mut self) {
        self.held = None;
    }

    pub fn bring_back(&mut self, place: usize) {
        if let Some(id) = self.view.list.get(place).map(|m| m.id.clone()) {
            self.return_to_us(&id);
        }
    }

    // The page.

    fn show(&self) {
        let view = page::View { away: self.away.iter().map(|a| a.id.clone()).collect(), ..self.view.clone() };
        self.ctx.show_page(Page {
            id: PAGE,
            section: Section::Program,
            title: "Monitors".into(),
            icon: PageIcon::Glyph('\u{f0379}'),
            mark: None,
            keeps_esc: false,
            paint: Rc::new(move |c: &Canvas| page::paint(&view, c)),
        });
    }

    /// Returns the page of Windows' settings that was asked for.
    pub fn page(&mut self, input: PageInput) -> Option<&'static str> {
        match input {
            PageInput::Opened => {
                self.page_open = true;
                self.start();
            }
            PageInput::Closed => {
                self.page_open = false;
                self.start();
                // Brightness stays, so quick settings opens without gaps.
                self.view = page::View { list: std::mem::take(&mut self.view.list), ..Default::default() };
                self.view.list.iter_mut().for_each(forget);
            }
            PageInput::Input(input) => {
                let wanted = self.input(input)?;
                self.show();
                return wanted;
            }
        }
        self.show();
        None
    }

    /// `None` if nothing looks different.
    fn input(&mut self, input: Input) -> Option<Option<&'static str>> {
        match input {
            Input::Down { id: Some(id), button: Button::Left, x, .. } | Input::Drag { id, x, .. } => {
                let code = page::level_of(id)?;
                let track = page::track(&self.view, code)?;
                self.set_level(code, |_| Canvas::slider_value(track, x));
                return None;
            }
            Input::Wheel { id, delta } => {
                if let Some(code) = id.and_then(page::level_of) {
                    self.set_level(code, |now| now + delta * 0.02);
                    return None;
                }
                let most = self.view.most_scroll();
                self.view.scroll = (self.view.scroll as f32 - delta.signum() * 2.0).clamp(0.0, most as f32) as usize;
            }
            Input::Click { id, button: Button::Left, .. } => return Some(self.click(id)),
            _ => return None,
        }
        Some(None)
    }

    fn set_level(&self, code: Code, share: impl Fn(f32) -> f32) {
        if let Some(m) = self.view.monitor()
            && let Some(level) = m.level(code)
        {
            self.set(&m.id, level, share(level.share()));
        }
    }

    fn click(&mut self, id: Id) -> Option<&'static str> {
        let armed = self.view.armed.take();
        self.view.note = None;
        if let Some((code, value)) = page::choice_of(id) {
            self.choose(code, value);
            return None;
        }
        let m = self.view.monitor().cloned()?;
        let place = |first: Id| (id - first) as usize;
        let modes = m.modes.as_ref();
        match id {
            page::WINDOWS => return Some("ms-settings:display"),
            page::NIGHT_LIGHT => return Some("ms-settings:nightlight"),
            page::AGAIN => self.start(),
            page::BRING_BACK => self.return_to_us(&m.id),
            page::TURN_OFF => {
                let (to, back) = (vcp::POWER_OFF, vcp::POWER_ON);
                let change = Change::Setting { id: m.id.clone(), name: m.name.clone(), code: vcp::POWER, to, back };
                self.attempt(change, m.at);
            }
            page::TAB..page::MONITOR => {
                if let Some(&tab) = page::TABS.get(place(page::TAB)) {
                    (self.view.tab, self.view.scroll) = (tab, 0);
                }
            }
            page::MONITOR..page::TURN => {
                (self.view.chosen, self.view.scroll) =
                    (self.view.list.get(place(page::MONITOR)).map(|m| m.id.clone()), 0);
            }
            page::TURN..page::RESET => {
                self.change_mode(&m, modes.map(|now| Mode { turn: (id - page::TURN).min(3) as u8, ..now.now }));
            }
            page::RESET..page::LEVEL => {
                let code = (id - page::RESET) as Code;
                if armed != Some(code) {
                    self.view.armed = Some(code);
                } else if let Some(service) = &self.service {
                    service.set(&m.id, code, 1);
                }
            }
            page::SIZE..page::RATE => {
                let size = modes.and_then(|now| Some(now.resized(now.sizes.get(place(page::SIZE))?)));
                self.change_mode(&m, size);
            }
            page::RATE..page::CHOICE => {
                self.change_mode(&m, modes.map(|now| Mode { hz: id - page::RATE, ..now.now }));
            }
            _ => {}
        }
        None
    }

    fn choose(&mut self, code: Code, value: u8) {
        let Some(m) = self.view.monitor().cloned() else { return };
        let Some(choice) = m.choice(code).filter(|c| c.now != Some(value) && c.values.contains(&value)) else { return };
        if code != vcp::INPUT {
            if let Some(service) = &self.service {
                service.set(&m.id, code, value.into());
            }
        } else if self.away.iter().any(|a| a.id == m.id && a.code == code && a.back == value) {
            self.return_to_us(&m.id);
        } else if let Some(back) = choice.now {
            self.attempt(Change::Setting { id: m.id, name: m.name, code, to: value, back }, m.at);
        } else {
            self.view.note =
                Some("The monitor does not say which input it uses, so there would be no way back.".into());
        }
    }

    fn change_mode(&mut self, m: &Monitor, to: Option<Mode>) {
        let now = m.modes.as_ref().map(|modes| modes.now);
        if let Some(to) = to.filter(|to| Some(*to) != now) {
            self.attempt(Change::Mode { device: m.device.clone(), name: m.name.clone(), to }, m.at);
        }
    }

    // Changes that may leave a screen dark.

    fn attempt(&mut self, change: Change, at: (i32, i32)) {
        if self.trial.is_some() {
            return;
        }
        let met = Arc::new(AtomicBool::new(false));
        let (made, second) = (change.clone(), met.clone());
        self.trial = Some(Trial { change, at, phase: Phase::Starting, left: trial::SECONDS, surface: None, met });
        self.ctx.worker(move || {
            let ok = made.make();
            if second.swap(true, SeqCst) && ok {
                made.undo(PATIENCE);
            }
            crate::Msg::Screens(Msg::Tried(ok))
        });
    }

    fn tried(&mut self, ok: bool) {
        if !ok {
            self.trial = None;
            self.view.note = Some("That did not work. Nothing has changed.".into());
            return;
        }
        if let Some(trial) = &mut self.trial {
            trial.phase = Phase::Asking;
            self.ctx.timer(TICK, Duration::from_secs(1));
            self.ask();
        }
    }

    /// Opens the question where it can be seen now, or opens it there again.
    fn ask(&mut self) {
        let Some(trial) = &mut self.trial else { return };
        if !matches!(trial.phase, Phase::Asking | Phase::Stuck) {
            return;
        }
        trial.surface = None;
        let all = monitors();
        let visible = matches!(trial.change, Change::Mode { .. });
        if let Some(monitor) = trial::place(&all, trial.at, visible) {
            match self.ctx.surface(Kind::Bar, trial::rect(monitor), monitor) {
                Ok(surface) => trial.surface = Some(surface),
                // Then it just goes back.
                Err(e) => log!("cannot ask whether to keep a change: {e}"),
            }
        }
        self.draw_question();
    }

    fn draw_question(&mut self) {
        if let Some(Trial { surface: Some(surface), change, phase, left, .. }) = &mut self.trial {
            let view = trial::View { title: change.title(), left: (*phase != Phase::Stuck).then_some(*left) };
            surface.draw(|c| trial::paint(&view, c));
        }
    }

    pub fn tick(&mut self) {
        let Some(trial) = &mut self.trial else { return self.ctx.cancel(TICK) };
        trial.left = trial.left.saturating_sub(1);
        if trial.left == 0 { self.go_back() } else { self.draw_question() }
    }

    /// False if the surface is not one of ours.
    pub fn surface(&mut self, id: SurfaceId, input: &Input) -> bool {
        let Some(trial) = self.trial.as_ref().filter(|t| t.surface.as_ref().is_some_and(|s| s.id() == id)) else {
            return false;
        };
        match *input {
            Input::Click { id: trial::KEEP, button: Button::Left, .. } => self.keep(),
            Input::Click { id: trial::BACK, button: Button::Left, .. } if trial.phase == Phase::Stuck => {
                // The page and quick settings still offer to try again.
                self.stay_away();
                self.trial = None;
            }
            Input::Click { id: trial::BACK, button: Button::Left, .. } => self.go_back(),
            _ => self.draw_question(),
        }
        self.show();
        true
    }

    pub fn displays_changed(&mut self) {
        self.ask();
    }

    fn keep(&mut self) {
        self.ctx.cancel(TICK);
        self.stay_away();
        match self.trial.take().map(|t| t.change) {
            Some(Change::Mode { device, to, .. }) => {
                self.ctx.worker(move || crate::Msg::Screens(Msg::Kept(worked(modes::keep(&device, to)))));
            }
            _ => self.start(),
        }
    }

    /// Remembers how to get the monitor of this trial back.
    fn stay_away(&mut self) {
        if let Some(Trial { change: Change::Setting { id, code, back, .. }, .. }) = &self.trial
            && !self.away.iter().any(|a| a.id == *id && a.code == *code)
        {
            self.away.push(Away { id: id.clone(), code: *code, back: *back });
        }
    }

    fn go_back(&mut self) {
        self.ctx.cancel(TICK);
        let Some(trial) = &mut self.trial else { return };
        (trial.phase, trial.surface) = (Phase::GoingBack, None);
        let change = trial.change.clone();
        self.ctx.worker(move || crate::Msg::Screens(Msg::WentBack(change.undo(PATIENCE))));
    }

    fn went_back(&mut self, ok: bool) {
        if ok {
            if let Some(Trial { change: Change::Setting { id, code, .. }, .. }) = self.trial.take() {
                self.away.retain(|a| a.id != id || a.code != code);
            }
            self.start();
        } else if let Some(trial) = &mut self.trial {
            trial.phase = Phase::Stuck;
            self.ask();
        }
    }

    /// Undoes what [`Screens::stay_away`] remembered.
    fn return_to_us(&mut self, id: &str) {
        let Some(m) = self.view.list.iter().find(|m| m.id == id) else { return };
        // Power first: without it, the monitor may not listen to anything else.
        let mut first = None;
        for a in self.away.iter().filter(|a| a.id == id) {
            if first.is_none() || a.code == vcp::POWER {
                first = Some(a);
            }
        }
        if let (Some(away), None) = (first, &self.trial) {
            let (code, back) = (away.code, away.back);
            let change = Change::Setting { id: id.into(), name: m.name.clone(), code, to: back, back };
            let (at, met) = (m.at, Arc::new(AtomicBool::new(true)));
            self.trial = Some(Trial { change, at, phase: Phase::Asking, left: 0, surface: None, met });
            self.go_back();
        }
    }

    /// Opens the page.
    pub fn open(&self) {
        self.ctx.act(Action::Page(PAGE));
    }
}

/// A service that has just started knows nothing yet. What was known before stays until it does.
fn merge(before: &[Monitor], now: Vec<Monitor>) -> Vec<Monitor> {
    let keep = |m: Monitor| match before.iter().find(|b| b.id == m.id) {
        Some(b) if m.answer == Answer::Waiting && b.answer == Answer::Yes => {
            Monitor { answer: b.answer, levels: b.levels.clone(), choices: b.choices.clone(), ..m }
        }
        _ => m,
    };
    now.into_iter().map(keep).collect()
}

/// All but what quick settings shows.
fn forget(m: &mut Monitor) {
    m.levels.retain(|l| l.code == vcp::BRIGHTNESS);
    m.choices.clear();
    (m.modes, m.complete) = (None, false);
}

/// Moves all so that their average is `target`. The order stays, and the ends are reached together.
fn together(from: &[f32], target: f32) -> Vec<f32> {
    let average = from.iter().sum::<f32>() / from.len().max(1) as f32;
    let target = target.clamp(0.0, 1.0);
    let moved = |v: f32| {
        if target >= average {
            let room = 1.0 - average;
            if room <= 0.0 { v } else { v + (1.0 - v) * (target - average) / room }
        } else {
            v * target / average
        }
    };
    from.iter().map(|&v| moved(v)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_monitors_move_together() {
        let near = |a: Vec<f32>, b: [f32; 3]| a.iter().zip(b).all(|(a, b)| (a - b).abs() < 0.001);
        let from = [0.2, 0.4, 0.6];
        assert!(near(together(&from, 0.4), from), "nothing moved");
        assert!(near(together(&from, 0.7), [0.6, 0.7, 0.8]));
        assert!(near(together(&from, 0.2), [0.1, 0.2, 0.3]));
        assert!(near(together(&from, 1.0), [1.0; 3]));
        assert!(near(together(&from, -3.0), [0.0; 3]));
        assert!(near(together(&[0.0; 3], 0.5), [0.5; 3]) && near(together(&[0.0; 3], 0.0), [0.0; 3]));
        assert!(near(together(&[1.0; 3], 1.0), [1.0; 3]) && near(together(&[1.0; 3], 0.5), [0.5; 3]));
        assert!(together(&[], 0.5).is_empty());
    }

    #[test]
    fn what_was_known_stays_until_there_is_news() {
        let level = |now| Level { code: vcp::BRIGHTNESS, now, most: 100 };
        let monitor = |id: &str, answer, levels| Monitor { id: id.into(), answer, levels, ..Default::default() };
        let before = [monitor("a", Answer::Yes, vec![level(5)]), monitor("gone", Answer::Yes, vec![level(9)])];
        let waiting =
            merge(&before, vec![monitor("a", Answer::Waiting, vec![]), monitor("b", Answer::Waiting, vec![])]);
        assert_eq!((waiting.len(), &waiting[0].levels, waiting[0].answer), (2, &vec![level(5)], Answer::Yes));
        assert_eq!(waiting[1].answer, Answer::Waiting);
        assert!(merge(&before, vec![monitor("a", Answer::No, vec![])])[0].levels.is_empty());
        assert_eq!(merge(&before, vec![monitor("a", Answer::Yes, vec![level(7)])])[0].levels, [level(7)]);
    }

    #[test]
    fn little_is_kept_while_closed() {
        let level = |code| Level { code, now: 1, most: 2 };
        let mut m = Monitor { levels: vec![level(vcp::CONTRAST), level(vcp::BRIGHTNESS)], ..Default::default() };
        m.modes = Some(Default::default());
        forget(&mut m);
        assert_eq!((m.levels, m.modes), (vec![level(vcp::BRIGHTNESS)], None));
    }

    #[test]
    fn titles() {
        let set = |code, to| Change::Setting { id: "x".into(), name: "M2700EXA".into(), code, to, back: 1 };
        assert_eq!(set(vcp::POWER, vcp::POWER_OFF).title(), "M2700EXA is off");
        assert_eq!(set(vcp::INPUT, 0x0F).title(), "M2700EXA now shows DisplayPort");
        let to = Mode { w: 1920, h: 1080, hz: 60, turn: 0 };
        assert_eq!(Change::Mode { device: "x".into(), name: "A".into(), to }.title(), "A: 1920 x 1080 at 60 Hz");
    }
}
