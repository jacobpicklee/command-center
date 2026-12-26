//! World of Warcraft: Forever and Retail. `flow` decides what happens next and `view` how it looks. This connects them
//! with Battle.net, the processes and the windows.
//!
//! Nothing here runs while nothing is under way: a window that comes or goes makes us look. Only between Play and the
//! game's window, during an update, and until everything is closed again, a timer looks too. Windows does not tell
//! when a file that somebody keeps open has grown.

#[doc(hidden)]
pub mod addons;
#[doc(hidden)]
pub mod flow;
#[doc(hidden)]
pub mod line;
mod shop;
#[doc(hidden)]
pub mod shop_view;
#[doc(hidden)]
pub mod view;

use crate::view::CARD;
use cc_base::no_panic;
use cc_core::{Action, Bitmap, Button, Ctx, Id, Image, Input, PageIcon, PageInput, Widget, WidgetInput, log};
use cc_play::wow::{self, ClientLog, Install, Wow};
use cc_wins::Tracker;
use flow::{Effect, Flow, Process, Row, Seen, Window};
use std::rc::Rc;
use std::time::{Duration, Instant, SystemTime};
use view::View;

pub const ID: &str = "wow";

/// What a look was for. If that changed meanwhile, it has to be done again.
type Wants = (bool, Option<Wow>);

/// With when its Battle.net started.
type Log = (SystemTime, ClientLog);

pub enum News {
    /// What is installed, and a picture of it.
    Found(Install, Vec<Wow>, Option<Image>),
    /// Windows changed.
    Windows,
    /// `None` if the look failed.
    Looked(Wants, Option<Seen>, Option<Log>),
    Newest(Wow, Option<String>),
    Addons(addons::Said),
    Failed(String),
    Ended(cc_play::Result<()>),
    Nothing,
}

pub struct Panel {
    ctx: Ctx,
    timer: u32,
    /// `None` without the game: then there is no widget either.
    install: Option<Install>,
    games: Vec<Wow>,
    icon: Option<Bitmap>,
    flow: Flow,
    shop: Option<shop::Shop>,
    tracker: Option<Tracker>,
    /// The windows of the games, to notice when that changes.
    windows: Vec<isize>,
    /// Not here while a look uses it.
    log: Option<Log>,
    looking: bool,
    look_again: bool,
    seen: bool,
    pub shown: Option<Rc<View>>,
}

impl Panel {
    pub fn new(ctx: &Ctx, timer: u32) -> Panel {
        let panel = Panel {
            ctx: ctx.clone(),
            timer,
            install: None,
            games: Vec::new(),
            icon: None,
            flow: Flow::default(),
            shop: None,
            tracker: None,
            windows: Vec::new(),
            log: None,
            looking: false,
            look_again: false,
            seen: false,
            shown: None,
        };
        panel.work(|| {
            let Some(install) = Install::find() else { return News::Nothing };
            let games: Vec<Wow> = Wow::ALL.into_iter().filter(|wow| install.has(*wow)).collect();
            let icon = games.first().and_then(|wow| cc_wins::exe_icon(&install.exe(*wow), 64));
            if games.is_empty() { News::Nothing } else { News::Found(install, games, icon) }
        });
        panel
    }

    pub fn news(&mut self, news: News) {
        let now = Instant::now();
        match news {
            News::Found(install, games, icon) => {
                self.icon = icon.and_then(|i| i.fit(40)).and_then(|i| Bitmap::new(&i).ok());
                let rail = self.icon.clone().map_or(PageIcon::Glyph('\u{f11b}'), PageIcon::Picture);
                self.shop = Some(shop::Shop::new(&self.ctx, install.clone(), games.clone(), rail));
                (self.install, self.games) = (Some(install), games);
                // Without it, the state is only right after a click.
                self.tracker = Tracker::start(self.ctx.poster().callback(|()| News::Windows))
                    .inspect_err(|e| log!("cannot follow the windows of WoW: {e}"))
                    .ok();
                self.windows = self.game_windows();
                self.look();
            }
            News::Windows => {
                let windows = self.game_windows();
                if windows != self.windows {
                    self.windows = windows;
                    self.look();
                }
                return;
            }
            News::Looked(wants, seen, log) => {
                self.looking = false;
                self.log = log.filter(|_| self.flow.wants().0);
                if wants != self.flow.wants() {
                    self.look_again = false;
                    return self.look();
                }
                if let Some(seen) = seen {
                    self.flow.saw(seen, now);
                }
            }
            News::Newest(wow, newest) => self.flow.told_newest(wow, newest),
            News::Addons(said) => {
                if let Some(shop) = &mut self.shop {
                    shop.said(said);
                }
            }
            News::Failed(why) => self.flow.failed(&why),
            News::Ended(result) => {
                if let Err(e) = result {
                    self.flow.not_ended(&e.to_string());
                }
                self.look();
            }
            News::Nothing => return,
        }
        self.carry_out();
        if !self.looking && std::mem::take(&mut self.look_again) {
            self.look();
        }
    }

    pub fn page(&mut self, input: PageInput) {
        if let Some(shop) = &mut self.shop {
            shop.input(input);
        }
        self.carry_out();
    }

    fn press_line(&mut self) {
        let end = self.shown.as_ref().and_then(|v| v.line.as_ref()?.end);
        let (Some(shop), Some((press, _))) = (&mut self.shop, end) else { return };
        match press {
            line::Press::Page => self.ctx.act(Action::Page(ID)),
            line::Press::Check => shop.check(),
            line::Press::Update => shop.update_all(),
            line::Press::Cancel => shop.cancel(),
        }
    }

    pub fn input(&mut self, input: WidgetInput) {
        match input {
            WidgetInput::Shown { .. } => {
                (self.seen, self.shown) = (true, None);
                self.look();
            }
            WidgetInput::Hidden => self.seen = false,
            WidgetInput::Input(Input::Click { id, button: Button::Left, .. }) => self.click(id),
            WidgetInput::Input(_) => return,
        }
        self.carry_out();
    }

    fn click(&mut self, id: Id) {
        if id == CARD {
            return self.flow.dismiss();
        }
        if id == view::ADDONS {
            return self.press_line();
        }
        let row = id.checked_sub(view::PLAY).and_then(|i| self.games.get(i as usize));
        let Some(&wow) = row else { return };
        match self.flow.row(wow) {
            Row::Play | Row::Playing => self.flow.play(wow, Instant::now()),
            Row::Busy(_) => self.flow.cancel(),
            Row::Frozen => self.flow.force_close(wow),
            Row::Blocked(_) => {}
        }
    }

    fn game_windows(&self) -> Vec<isize> {
        let (Some(install), Some(tracker)) = (&self.install, &self.tracker) else { return Vec::new() };
        tracker.windows().iter().filter(|w| install.owns(&w.exe)).map(|w| w.hwnd).collect()
    }

    /// `job` must not panic, or nobody hears of its end.
    fn work(&self, job: impl FnOnce() -> News + Send + 'static) {
        // Nothing may reach the real game from a test.
        if !cfg!(test) {
            self.ctx.worker(job);
        }
    }

    /// Looks what runs, on a worker. One at a time, as they share the log.
    pub fn look(&mut self) {
        let Some(install) = self.install.clone() else { return };
        if std::mem::replace(&mut self.looking, true) {
            self.look_again = true;
            return;
        }
        let (wants, log) = (self.flow.wants(), self.log.take());
        self.work(move || {
            let nothing = News::Looked(wants, None, None);
            no_panic(nothing, move || match look(&install, wants, log) {
                Ok((seen, log)) => News::Looked(wants, Some(seen), log),
                Err(why) => {
                    log!("cannot look for WoW: {why}");
                    News::Looked(wants, None, None)
                }
            })
        });
    }

    fn carry_out(&mut self) {
        for effect in self.flow.take_effects() {
            self.effect(effect);
        }
        match self.flow.again() {
            Some(wait) => self.ctx.once(self.timer, wait),
            None => self.ctx.cancel(self.timer),
        }
        let plays = |wow: &&Wow| matches!(self.flow.row(**wow), Row::Playing | Row::Frozen);
        let plays = self.games.iter().find(plays).copied();
        if let Some(shop) = &mut self.shop {
            shop.plays(plays);
        }
        self.show();
    }

    fn effect(&mut self, effect: Effect) {
        let Some(install) = self.install.clone() else { return };
        let or_failed =
            |result: cc_play::Result<()>| result.map_or_else(|e| News::Failed(e.to_string()), |()| News::Nothing);
        match effect {
            Effect::Look => self.look(),
            Effect::AskNewest(wow) => self.work(move || {
                let newest = no_panic(None, || {
                    install.newest(wow).inspect_err(|e| log!("cannot ask for the newest WoW: {e}")).ok()
                });
                News::Newest(wow, newest)
            }),
            Effect::StartClient => self.work(move || or_failed(install.start_client())),
            Effect::Launch(wow) => self.work(move || or_failed(install.launch(wow))),
            Effect::End(id) => {
                log!("ending process {} of WoW", id.pid);
                self.work(move || News::Ended(wow::end(id)));
            }
            Effect::ToFront(window) => cc_wins::activate(window),
            Effect::Minimize(window) => cc_wins::minimize(window),
            Effect::Close(window) => cc_wins::close(window),
        }
    }

    /// While nobody sees the widget, it only has to be there for `cc-widgets` to find.
    fn show(&mut self) {
        if self.games.is_empty() || !self.seen && self.shown.is_some() {
            return;
        }
        let mut view = View::new(&self.flow, &self.games);
        if let Some(shop) = &self.shop {
            view.about = self.games.iter().map(|wow| shop.addons.about(*wow)).collect();
            view.line = Some(line::Line::new(&shop.addons, &self.games, shop.outdated().len()));
        }
        if self.shown.as_ref().is_some_and(|old| **old == view) {
            return;
        }
        let view = Rc::new(view);
        self.shown = Some(view.clone());
        let icon = self.icon.clone();
        self.ctx.show_widget(Widget {
            id: ID,
            name: "World of Warcraft",
            about: "update and play",
            size: view.size(),
            paint: Rc::new(move |c| view::paint(&view, icon.as_ref(), c)),
        });
    }
}

/// On a worker.
fn look(install: &Install, (reads, wow): Wants, log: Option<Log>) -> cc_play::Result<(Seen, Option<Log>)> {
    let running = install.running()?;
    let process = |(id, kind): (wow::Id, _)| {
        let window = cc_wins::main_window(id.pid);
        Process { id, kind, window, hung: window.is_some_and(cc_wins::is_hung) }
    };
    let client = (!running.client.is_empty()).then(|| {
        let window = running.client.iter().find_map(|id| cc_wins::main_window(id.pid));
        Window { window, minimized: window.is_some_and(cc_wins::is_minimized) }
    });
    let since = running.client.iter().map(wow::Id::started).min();
    // Battle.net may have been replaced by another one since the last look.
    let mut log = log.filter(|(of, _)| reads && Some(*of) == since);
    if reads && log.is_none() {
        // The time of a file is less exact than that of a process.
        let find = |since: SystemTime| ClientLog::find(since.checked_sub(Duration::from_secs(1))?);
        log = since.and_then(|since| Some((since, find(since)?)));
    }
    let log = log.and_then(|mut log| log.1.read().then_some(log));
    let seen = Seen {
        games: running.games.into_iter().map(process).collect(),
        client,
        says: log.as_ref().map(|(_, log)| log.client.clone()),
        build: wow.and_then(|wow| install.build(wow)),
    };
    Ok((seen, log))
}

#[cfg(test)]
#[path = "panel_tests.rs"]
mod tests;
