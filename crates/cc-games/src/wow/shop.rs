//! The page with the addons, and the workers that ask CurseForge.

use super::addons::{Addons, Busy, Job, Said};
use super::shop_view::{self as view, Offers, Typed, View};
use crate::view::{CARD, WHEEL};
use cc_base::no_panic;
use cc_core::theme::ACCENT;
use cc_core::{Button, Ctx, Id, Input, Page, PageIcon, PageInput, Section, TextField, log};
use cc_play::Error;
use cc_play::addons as service;
use cc_play::wow::{Install, Wow};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

const ENTER: u16 = 0x0D;
const ESC: u16 = 0x1B;
const UP: u16 = 0x26;
const DOWN: u16 = 0x28;

const KEY_SITE: &str = "https://console.curseforge.com/";

pub struct Shop {
    ctx: Ctx,
    pub addons: Addons,
    install: Install,
    games: Vec<Wow>,
    /// The game that runs.
    plays: Option<Wow>,
    icon: PageIcon,
    open: bool,
    game: usize,
    key: TextField,
    search: TextField,
    sure: Option<u32>,
    scroll: f32,
    shown: Option<Rc<View>>,
    /// Whether the overlay lists the page with a mark, and whether Esc is for the page.
    listed: Option<(bool, bool)>,
    /// Ends the updates that are going on.
    stop: Arc<AtomicBool>,
}

impl Drop for Shop {
    fn drop(&mut self) {
        self.stop.store(true, Relaxed);
    }
}

impl Shop {
    pub fn new(ctx: &Ctx, install: Install, games: Vec<Wow>, icon: PageIcon) -> Shop {
        let mut shop = Shop {
            ctx: ctx.clone(),
            addons: Addons::default(),
            install,
            games,
            plays: None,
            icon,
            open: false,
            game: 0,
            key: TextField::secret(),
            search: TextField::default(),
            sure: None,
            scroll: 0.0,
            shown: None,
            listed: None,
            stop: Arc::default(),
        };
        // Nothing here asks anybody but this PC.
        shop.addons.look(&[]);
        shop.carry_out();
        shop
    }

    pub fn plays(&mut self, wow: Option<Wow>) {
        if self.plays != wow {
            self.plays = wow;
            self.show();
        }
    }

    pub fn said(&mut self, said: Said) {
        self.addons.said(said);
        self.carry_out();
    }

    pub fn input(&mut self, input: PageInput) {
        match input {
            PageInput::Opened => {
                self.open = true;
                self.addons.look(&self.games);
            }
            PageInput::Closed => {
                self.open = false;
                self.key = TextField::secret();
                self.search.clear();
                self.addons.forget_found();
                (self.sure, self.scroll) = (None, 0.0);
                // Once more, so that no key stays in what the overlay holds.
                self.publish();
            }
            PageInput::Input(input) => self.user(input),
        }
        self.carry_out();
    }

    // Also for the widget.

    pub fn check(&mut self) {
        self.addons.check(&self.games);
        self.carry_out();
    }

    /// What can be updated now.
    pub fn outdated(&self) -> Vec<(Wow, u32)> {
        let free = self.games.iter().filter(|wow| self.plays != Some(**wow));
        free.flat_map(|wow| self.addons.outdated(*wow).into_iter().map(|id| (*wow, id))).collect()
    }

    pub fn update_all(&mut self) {
        self.addons.update(self.outdated());
        self.carry_out();
    }

    pub fn cancel(&mut self) {
        self.addons.stop();
        self.carry_out();
    }

    // The page.

    fn wow(&self) -> Option<Wow> {
        self.games.get(self.game).copied()
    }

    fn user(&mut self, input: Input) {
        let types_key = self.addons.key() == Some(false);
        match input {
            Input::Wheel { delta, .. } => self.scroll -= delta * WHEEL,
            Input::Click { id, button: Button::Left, .. } => self.click(id),
            Input::Key { vk: ENTER, .. } if types_key => self.save_key(),
            Input::Key { vk: ENTER, .. } => {
                if let Some(wow) = self.wow() {
                    self.addons.search(wow, &self.search.text());
                    self.scroll = 0.0;
                }
            }
            Input::Key { vk: ESC, .. } => {
                self.search.clear();
                self.addons.forget_found();
            }
            Input::Key { vk: UP, .. } => self.scroll -= WHEEL,
            Input::Key { vk: DOWN, .. } => self.scroll += WHEEL,
            Input::Key { .. } | Input::Char(_) if types_key => {
                self.key.input(&input);
            }
            Input::Key { .. } | Input::Char(_) => {
                let before = self.search.text();
                self.search.input(&input);
                if self.search.text() != before {
                    self.addons.forget_found();
                    self.scroll = 0.0;
                }
            }
            _ => {}
        }
    }

    fn save_key(&mut self) {
        if self.addons.busy().is_none() {
            let key = self.key.text();
            self.key = TextField::secret();
            self.addons.try_key(key);
        }
    }

    fn click(&mut self, id: Id) {
        let sure = self.sure.take();
        let Some(wow) = self.wow() else { return };
        let row = |first: Id| self.shown.as_ref()?.rows.get((id - first) as usize).cloned();
        match id {
            view::KEY => {}
            view::GAME..view::KEY => {
                let game = (id - view::GAME) as usize;
                if game < self.games.len() && game != self.game {
                    (self.game, self.scroll) = (game, 0.0);
                    self.addons.forget_found();
                }
            }
            view::SAVE_KEY => self.save_key(),
            view::KEY_SITE => self.open(KEY_SITE),
            view::CHANGE_KEY => self.addons.change_key(),
            view::CHECK => self.addons.check(&self.games),
            view::UPDATE_ALL => {
                let all = self.outdated().into_iter().filter(|(of, _)| *of == wow).collect();
                self.addons.update(all);
            }
            CARD => match self.addons.busy() {
                Some(Busy::Updating { .. }) => self.addons.stop(),
                _ if self.addons.offer().is_some() => self.addons.accept(),
                _ => self.addons.dismiss(),
            },
            view::DO..view::REMOVE => {
                let Some(row) = row(view::DO) else { return };
                match row.offers {
                    Some(Offers::Install) => self.addons.install(wow, row.id),
                    Some(Offers::Update) => self.addons.update(vec![(wow, row.id)]),
                    Some(Offers::Page(url)) => self.open(&url),
                    None => {}
                }
            }
            view::REMOVE..view::END => {
                let Some(row) = row(view::REMOVE).filter(|row| row.installed) else { return };
                if sure == Some(row.id) {
                    self.addons.remove(wow, row.id);
                } else {
                    self.sure = Some(row.id);
                }
            }
            _ => {}
        }
    }

    /// `url` is ours, or was checked by `cc-play`.
    fn open(&self, url: &str) {
        if cfg!(test) {
            return;
        }
        if let Err(e) = std::process::Command::new("explorer.exe").arg(url).spawn() {
            log!("cannot open the browser: {e}");
        }
    }

    // Work.

    fn carry_out(&mut self) {
        for job in self.addons.take_jobs() {
            self.start(job);
        }
        self.show();
    }

    fn start(&mut self, job: Job) {
        match &job {
            Job::Stop => return self.stop.store(true, Relaxed),
            Job::Update(_) => self.stop = Arc::default(),
            _ => {}
        }
        // The tests give the answers. Nothing may reach the real addons, the key or CurseForge from there.
        if cfg!(test) {
            return;
        }
        let (install, stop) = (self.install.clone(), self.stop.clone());
        let now = self.ctx.poster().callback(|i| super::News::Addons(Said::Now(i)));
        self.ctx.worker(move || super::News::Addons(work(&install, job, &stop, &*now)));
    }

    // What shows.

    fn show(&mut self) {
        if self.open || self.listed != Some(self.listing()) {
            self.publish();
        }
    }

    fn listing(&self) -> (bool, bool) {
        let updates = matches!(self.addons.busy(), Some(Busy::Updating { .. }));
        let goes_back = !self.search.is_empty() || self.wow().is_some_and(|wow| self.addons.found(wow).is_some());
        (updates, goes_back)
    }

    fn publish(&mut self) {
        let typed = Typed { game: self.game, key: &self.key, search: &self.search, sure: self.sure };
        let mut view = View::new(&self.addons, &self.games, self.plays, typed);
        self.scroll = self.scroll.round().clamp(0.0, view::max_scroll(&view));
        view.scroll = self.scroll;
        let view = Rc::new(view);
        let listing = self.listing();
        (self.shown, self.listed) = (Some(view.clone()), Some(listing));
        self.ctx.show_page(Page {
            id: super::ID,
            section: Section::Games,
            title: "World of Warcraft".into(),
            icon: self.icon.clone(),
            mark: listing.0.then_some(ACCENT),
            keeps_esc: listing.1,
            paint: Rc::new(move |c| view::paint(&view, c)),
        });
    }
}

/// On a worker. Whatever happens, there is an answer.
fn work(install: &Install, job: Job, stop: &AtomicBool, now: &dyn Fn(usize)) -> Said {
    fn safe<T>(ask: impl FnOnce() -> cc_play::Result<T>) -> cc_play::Result<T> {
        no_panic(Err(Error::Failed("Something went wrong here. The log has more.".into())), ask)
    }
    match job {
        Job::HasKey | Job::Stop => Said::HasKey(no_panic(false, service::has_key)),
        Job::TryKey(key) => Said::KeyTried(safe(|| service::set_key(&key))),
        Job::List(wow) => Said::Listed(wow, safe(|| service::installed(install, wow))),
        Job::Check(games) => {
            Said::Checked(games.into_iter().map(|wow| (wow, safe(|| service::check(install, wow)))).collect())
        }
        Job::Search(wow, text) => {
            let hits = safe(|| service::search(wow, &text));
            Said::Found(wow, text, hits)
        }
        Job::Plan(wow, id, name) => Said::Planned(wow, id, name, safe(|| service::plan(install, wow, id))),
        Job::Update(all) => {
            let one = |(i, (wow, id)): (usize, (Wow, u32))| {
                if stop.load(Relaxed) {
                    return (wow, id, Err(Error::Stopped));
                }
                now(i);
                (wow, id, safe(|| service::update(install, wow, id, stop)))
            };
            Said::Updated(all.into_iter().enumerate().map(one).collect())
        }
        Job::Remove(wow, id) => Said::Removed(wow, id, safe(|| service::remove(install, wow, id))),
    }
}
