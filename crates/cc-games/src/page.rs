//! One game's page and widget: hands what happens to `Flow` and `Form`, does what they ask for, and shows the result.

use crate::flow::{Doing, Effect, Flow, Look, Serial, Updated, Work};
use crate::form::{Form, Order, Want, same};
use crate::lists;
use crate::place::{self, Do, Settle};
use crate::text::{KNOWN_FOR, Press, Words};
use crate::view::{self, Body, Main, More, View};
use crate::widget;
use crate::{Msg, TIMERS};
use cc_base::no_panic;
use cc_core::theme::{ACCENT, Color, GREEN};
use cc_core::{
    Action, Bitmap, Button, Callback, Ctx, GameAccount, GameGroup, Games, Id, Image, Input, Page, PageIcon, PageInput,
    PxRect, Section, Widget, WidgetInput, log, primary,
};
use cc_play::{Check, Error, Game, Progress, Running, Status};
use cc_wins::{Bounds, Moved, ProcessWindows};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::time::{Duration, Instant};

const ESC: u16 = 0x1B;
const UP: u16 = 0x26;
const DOWN: u16 = 0x28;

/// Timer: the pause between two starts is over.
const RESTED: u32 = 0;
/// Timer: a starting game's window needs another look, or no longer does.
const PLACE: u32 = 1;
/// Timer: "5 minutes ago" is wrong by now. Only while the page is open.
const MINUTE: u32 = 2;
/// Timer: the last check is too long ago for the widget to say "Up to date".
const FORGET: u32 = 3;

const PANICKED: &str = "Something went wrong here. The log has more.";

/// What reaches a page from other threads. The numbers are those of the work.
pub enum News {
    Icon(Option<Image>),
    Status(Serial, cc_play::Result<Status>),
    Progress(Serial, Progress),
    Checked(Serial, Look),
    Updated(Serial, Updated),
    Started(Serial, cc_play::Result<Running>),
    Ended(Serial),
    Window(Serial, Moved),
    SignedIn {
        form: Serial,
        account: GameAccount,
        new: bool,
        result: cc_play::Result<()>,
    },
    Renamed {
        form: Serial,
        from: String,
        to: GameAccount,
        result: cc_play::Result<()>,
    },
    Removed {
        form: Serial,
        name: String,
        result: cc_play::Result<()>,
    },
    /// Whether the game's folder exists.
    Folder(bool),
    Nothing,
}

enum Sheet {
    Main,
    Form(Box<Form>),
    More,
}

/// The window of a game that is starting.
struct Placing {
    serial: Serial,
    settle: Settle,
    /// Look at this window again then.
    again: Option<(Instant, isize)>,
    _watch: ProcessWindows,
}

pub struct GamePage {
    ctx: Ctx,
    index: usize,
    game: &'static dyn Game,
    words: Words,
    flow: Flow,
    sheet: Sheet,
    open: bool,
    scroll: f32,
    image: Option<Image>,
    /// The same, ready to draw. Only while the page is open.
    icon: Option<Bitmap>,
    rail: PageIcon,
    has_folder: bool,
    listed: Option<Listing>,
    /// On screen now. Row numbers in clicks count from here.
    shown: Option<Rc<View>>,
    /// The widget is on the desktop and nothing fullscreen covers it.
    seen: bool,
    /// As it was last shown, and whether that was with the game's icon.
    widget: Option<(Rc<widget::View>, bool)>,
    widget_scroll: f32,
    /// Ends the check or update that is going on.
    stop: Arc<AtomicBool>,
    /// Kept to hear when they end.
    running: Vec<(Serial, Running)>,
    placing: Vec<Placing>,
    /// Numbers for the work that forms ask for.
    forms: Serial,
}

impl Drop for GamePage {
    fn drop(&mut self) {
        self.stop.store(true, Relaxed);
    }
}

impl GamePage {
    pub fn new(ctx: &Ctx, index: usize, game: &'static dyn Game) -> GamePage {
        let (character, most) = game.characters();
        let mut page = GamePage {
            ctx: ctx.clone(),
            index,
            game,
            words: Words { game: game.name(), character, most },
            flow: Flow::new(Vec::new()),
            sheet: Sheet::Main,
            open: false,
            scroll: 0.0,
            image: None,
            icon: None,
            rail: PageIcon::Glyph('\u{f11b}'),
            has_folder: false,
            listed: None,
            shown: None,
            seen: false,
            widget: None,
            widget_scroll: 0.0,
            stop: Arc::default(),
            running: Vec::new(),
            placing: Vec::new(),
            forms: 0,
        };
        page.flow.set_accounts(page.account_names());
        page
    }

    pub fn id(&self) -> &'static str {
        self.game.id()
    }

    // What happens.

    pub fn config_changed(&mut self) {
        self.flow.set_accounts(self.account_names());
        self.show();
    }

    pub fn timer(&mut self, timer: u32) {
        match timer {
            RESTED => {
                self.flow.rested(Instant::now());
                self.carry_out();
            }
            PLACE => self.place_again(),
            // Only the page's words change, and only if somebody sees them.
            MINUTE if self.open => self.show(),
            FORGET => self.show(),
            _ => {}
        }
    }

    pub fn news(&mut self, news: News) {
        let now = Instant::now();
        match news {
            News::Icon(image) => {
                let small = image.as_ref().and_then(|i| i.fit(40)).and_then(|i| Bitmap::new(&i).ok());
                if let Some(small) = small {
                    self.rail = PageIcon::Picture(small);
                }
                self.image = image;
            }
            News::Status(serial, status) => self.flow.got_status(serial, status),
            News::Progress(serial, progress) => {
                self.flow.progress(serial, progress, now);
                // Comes several times a second.
                if !self.open && !self.seen {
                    return;
                }
            }
            News::Checked(serial, look) => {
                self.flow.checked(serial, look, now);
                self.ctx.once(self.timer_id(FORGET), KNOWN_FOR);
            }
            News::Updated(serial, result) => {
                self.flow.updated(serial, result, now);
                self.ctx.once(self.timer_id(FORGET), KNOWN_FOR);
            }
            News::Started(serial, result) => {
                let pid = result.as_ref().map(Running::pid).map_err(Error::clone);
                self.running.extend(result.ok().map(|running| (serial, running)));
                self.flow.started(serial, pid);
                // It may have ended before this arrived.
                let flow = &self.flow;
                self.running.retain(|(s, _)| flow.plays(*s));
            }
            News::Ended(serial) => {
                self.flow.ended(serial);
                self.running.retain(|(s, _)| *s != serial);
                self.placing.retain(|p| p.serial != serial);
            }
            News::Window(serial, moved) => return self.window(serial, moved),
            News::SignedIn { form, account, new, result } => {
                if result.is_ok() {
                    let name = account.name.clone();
                    if new {
                        self.change(|games| lists::add_account(games, account));
                    }
                    self.flow.signed_in(&name);
                }
                self.form_ended(form, result);
            }
            News::Renamed { form, from, to, result } => {
                if result.is_ok() {
                    self.change_account(&from, to);
                }
                self.form_ended(form, result);
            }
            News::Removed { form, name, result } => {
                if result.is_ok() {
                    let id = self.id();
                    self.change(|games| lists::remove_account(games, id, &name));
                }
                self.form_ended(form, result);
            }
            News::Folder(exists) => self.has_folder = exists,
            News::Nothing => return,
        }
        self.carry_out();
    }

    pub fn input(&mut self, input: PageInput) {
        match input {
            PageInput::Opened => {
                self.open = true;
                self.ctx.timer(self.timer_id(MINUTE), Duration::from_secs(60));
                self.flow.opened();
            }
            PageInput::Closed => {
                self.open = false;
                self.ctx.cancel(self.timer_id(MINUTE));
                self.flow.closed(self.seen);
                match &mut self.sheet {
                    Sheet::Form(form) => form.hidden(),
                    _ => self.sheet = Sheet::Main,
                }
                self.scroll = 0.0;
                // Once more, so that neither the icon nor a password stays in what the overlay holds.
                self.publish();
            }
            PageInput::Input(input) => self.user(input),
        }
        self.carry_out();
    }

    pub fn widget_input(&mut self, input: WidgetInput) {
        match input {
            WidgetInput::Shown { .. } => {
                self.seen = true;
                self.widget = None;
            }
            WidgetInput::Hidden => self.seen = false,
            WidgetInput::Input(Input::Wheel { delta, .. }) => self.widget_scroll -= delta * view::WHEEL,
            WidgetInput::Input(Input::Click { id, button: Button::Left, .. }) => self.widget_click(id),
            WidgetInput::Input(_) => return,
        }
        self.carry_out();
    }

    /// Playing and updating happen here. Everything else opens the page.
    fn widget_click(&mut self, id: Id) {
        let Some((widget, _)) = self.widget.clone() else { return };
        let row = |first: Id| (id - first) as usize;
        match id {
            view::CHECK_AGAIN => self.flow.check(false),
            view::CARD => {
                if let Some(button) = widget.card.as_ref().and_then(|c| c.button) {
                    self.press(button.press);
                }
            }
            view::ADD_ACCOUNT => {
                self.sheet = Sheet::Form(Box::new(Form::new_account()));
                self.ctx.act(Action::Page(self.id()));
            }
            widget::SETUP => self.ctx.act(Action::Page(self.id())),
            view::ACCOUNT_PLAY..view::GROUP => {
                let Some(account) = widget.accounts.get(row(view::ACCOUNT_PLAY)) else { return };
                self.play_account(&account.name);
                if self.flow.doing(&account.name) == Doing::SignedOut {
                    self.ctx.act(Action::Page(self.id()));
                }
            }
            view::GROUP_PLAY..view::END => {
                let Some(group) = widget.groups.get(row(view::GROUP_PLAY)) else { return };
                self.play_group(&group.name);
            }
            _ => {}
        }
    }

    fn user(&mut self, input: Input) {
        if let Input::Wheel { delta, .. } = input {
            return self.scroll_by(-delta * view::WHEEL);
        }
        if let Sheet::Form(form) = &mut self.sheet {
            let accounts = match self.shown.as_ref().map(|v| &v.body) {
                Some(Body::Form { accounts, .. }) => accounts.as_slice(),
                _ => &[],
            };
            return match form.input(&input, accounts) {
                Some(Want::Back) => self.sheet = Sheet::Main,
                Some(Want::Submit) => self.submit(),
                Some(Want::Remove) => self.remove(),
                None => {}
            };
        }
        match input {
            Input::Click { id, button: Button::Left, .. } => self.click(id),
            Input::Key { vk: ESC, .. } => self.sheet = Sheet::Main,
            Input::Key { vk: UP, .. } => self.scroll_by(-view::WHEEL),
            Input::Key { vk: DOWN, .. } => self.scroll_by(view::WHEEL),
            _ => {}
        }
    }

    fn scroll_by(&mut self, by: f32) {
        let scroll = match &mut self.sheet {
            Sheet::Main => &mut self.scroll,
            Sheet::Form(form) => &mut form.scroll,
            Sheet::More => return,
        };
        // `show` keeps it within what there is.
        *scroll += by;
    }

    fn click(&mut self, id: Id) {
        let row = |first: Id| (id - first) as usize;
        match id {
            view::MORE => {
                self.sheet = Sheet::More;
                self.look_for_folder();
            }
            view::BACK => self.sheet = Sheet::Main,
            view::ADD_ACCOUNT => self.sheet = Sheet::Form(Box::new(Form::new_account())),
            view::NEW_GROUP => self.sheet = Sheet::Form(Box::new(Form::new_group())),
            view::CHECK_AGAIN => self.flow.check(false),
            view::CHECK_ALL => {
                self.flow.check(true);
                self.sheet = Sheet::Main;
            }
            view::OPEN_FOLDER => self.open_folder(),
            view::CARD => {
                if let Some(button) = self.main().and_then(|m| m.card.as_ref()?.button) {
                    self.press(button.press);
                }
            }
            view::ACCOUNT..view::ACCOUNT_PLAY => {
                if let Some(name) = self.account_at(row(view::ACCOUNT)) {
                    self.edit_account(&name);
                }
            }
            view::ACCOUNT_PLAY..view::GROUP => {
                if let Some(name) = self.account_at(row(view::ACCOUNT_PLAY)) {
                    self.play_account(&name);
                }
            }
            view::GROUP..view::GROUP_PLAY => {
                if let Some(group) = self.group_at(row(view::GROUP)) {
                    self.sheet = Sheet::Form(Box::new(Form::group(&group.name, &group.accounts)));
                }
            }
            view::GROUP_PLAY..view::END => {
                if let Some(group) = self.group_at(row(view::GROUP_PLAY)) {
                    self.play_group(&group.name);
                }
            }
            _ => {}
        }
    }

    // What both the page and the widget offer.

    fn press(&mut self, press: Press) {
        match press {
            Press::Cancel => self.flow.cancel_update(),
            Press::Update => self.flow.update(),
            Press::TryAgain => self.flow.try_again(),
            Press::Check => self.flow.check(false),
            Press::Dismiss => self.flow.dismiss(),
        }
    }

    /// What the end of an account's row does now.
    fn play_account(&mut self, name: &str) {
        match self.flow.doing(name) {
            Doing::Nothing => self.flow.play([name], Instant::now()),
            Doing::Waiting => self.flow.take_back([name]),
            Doing::Playing => self.bring_to_front(name),
            Doing::SignedOut => self.edit_account(name),
            Doing::Starting => {}
        }
    }

    fn play_group(&mut self, name: &str) {
        let Some(group) = self.groups().into_iter().find(|g| g.name == name) else { return };
        let accounts = group.accounts.iter().map(String::as_str);
        if accounts.clone().any(|a| self.flow.doing(a) == Doing::Waiting) {
            self.flow.take_back(accounts);
        } else {
            self.flow.play(accounts, Instant::now());
        }
    }

    fn main(&self) -> Option<&Main> {
        match &self.shown.as_ref()?.body {
            Body::Main(main) => Some(main),
            _ => None,
        }
    }

    fn account_at(&self, row: usize) -> Option<String> {
        Some(self.main()?.accounts.get(row)?.name.clone())
    }

    fn group_at(&self, row: usize) -> Option<GameGroup> {
        let name = &self.main()?.groups.get(row)?.name;
        self.groups().into_iter().find(|g| g.name == *name)
    }

    fn edit_account(&mut self, name: &str) {
        let Some(account) = self.accounts().into_iter().find(|a| a.name == name) else { return };
        self.sheet = Sheet::Form(Box::new(match self.flow.doing(name) {
            Doing::SignedOut => Form::sign_in(name),
            _ => Form::account(name, account.slot, self.words),
        }));
    }

    fn bring_to_front(&self, account: &str) {
        if let Some(window) = self.flow.pid_of(account).and_then(cc_wins::main_window) {
            cc_wins::activate(window);
        }
    }

    // Forms.

    /// Whether what the form edits must stay as it is for now.
    fn locked(&self, form: &Form) -> bool {
        let starts = |name: &str| matches!(self.flow.doing(name), Doing::Waiting | Doing::Starting);
        !form.is_group() && form.existing().is_some_and(starts)
    }

    fn submit(&mut self) {
        let taken = match &self.sheet {
            Sheet::Form(form) if self.locked(form) => return,
            Sheet::Form(form) if form.is_group() => self.groups().into_iter().map(|g| g.name).collect(),
            _ => self.account_names(),
        };
        let words = self.words;
        let Sheet::Form(form) = &mut self.sheet else { return };
        let Some(order) = form.submit(&taken, words) else { return };
        let (game, id) = (self.game, self.id());
        match order {
            Order::SignIn { name, user, password, slot, new } => {
                let account = GameAccount { game: id.into(), name: name.clone(), slot };
                self.form_work(
                    move || cc_play::add_account(game, &name, &user, &password),
                    move |form, result| News::SignedIn { form, account, new, result },
                );
            }
            Order::Account { from, to, slot } => {
                let account = GameAccount { game: id.into(), name: to.clone(), slot };
                if same(&from, &to) {
                    // Its token is found under the new name as well.
                    self.change_account(&from, account);
                    self.sheet = Sheet::Main;
                    return;
                }
                let old = from.clone();
                self.form_work(
                    move || cc_play::rename_account(game, &old, &to),
                    move |form, result| News::Renamed { form, from, to: account, result },
                );
            }
            Order::Group { from, name, accounts } => {
                let group = GameGroup { game: id.into(), name, accounts };
                self.change(|games| lists::save_group(games, from.as_deref(), group));
                self.sheet = Sheet::Main;
            }
        }
    }

    fn remove(&mut self) {
        let Sheet::Form(form) = &self.sheet else { return };
        let Some(name) = form.existing().map(String::from).filter(|_| !self.locked(form)) else { return };
        let (game, id) = (self.game, self.id());
        if form.is_group() {
            self.change(|games| lists::remove_group(games, id, &name));
            self.sheet = Sheet::Main;
            return;
        }
        let gone = name.clone();
        self.form_work(
            move || cc_play::remove_account(game, &gone),
            move |form, result| News::Removed { form, name, result },
        );
    }

    /// Runs `work` for the open form, which waits for it.
    fn form_work(
        &mut self,
        work: impl FnOnce() -> cc_play::Result<()> + Send + 'static,
        done: impl FnOnce(Serial, cc_play::Result<()>) -> News + Send + 'static,
    ) {
        self.forms += 1;
        let serial = self.forms;
        if let Sheet::Form(form) = &mut self.sheet {
            form.busy = Some(serial);
        }
        self.work(move || done(serial, no_panic(Err(Error::Failed(PANICKED.into())), work)));
    }

    /// Whatever the work did stays done, also if the user has left the form meanwhile.
    fn form_ended(&mut self, serial: Serial, result: cc_play::Result<()>) {
        if let Sheet::Form(form) = &mut self.sheet
            && form.busy == Some(serial)
        {
            match result {
                Ok(()) => self.sheet = Sheet::Main,
                Err(why) => form.failed(why.to_string()),
            }
        }
    }

    // The config.

    fn accounts(&self) -> Vec<GameAccount> {
        let config = self.ctx.config();
        config.games.accounts.iter().filter(|a| a.game == self.id()).cloned().collect()
    }

    fn account_names(&self) -> Vec<String> {
        self.accounts().into_iter().map(|a| a.name).collect()
    }

    fn groups(&self) -> Vec<GameGroup> {
        self.ctx.config().games.groups.iter().filter(|g| g.game == self.id()).cloned().collect()
    }

    fn change(&mut self, change: impl FnOnce(&mut Games)) {
        self.ctx.update_config(|config| change(&mut config.games));
        self.flow.set_accounts(self.account_names());
    }

    fn change_account(&mut self, from: &str, to: GameAccount) {
        self.flow.renamed(from, &to.name);
        self.change(|games| lists::change_account(games, from, to));
    }

    // Work.

    /// Runs `job` on a worker and gets its news. `job` must not panic, or nobody hears of its end.
    fn work(&self, job: impl FnOnce() -> News + Send + 'static) {
        // The tests give the answers. Nothing may reach the real game or its server from there.
        if cfg!(test) {
            return;
        }
        let index = self.index;
        self.ctx.worker(move || Msg(index, job()));
    }

    /// Does what `flow` asks for, and shows where that leads.
    fn carry_out(&mut self) {
        for effect in self.flow.take_effects() {
            self.effect(effect);
        }
        self.show();
    }

    fn effect(&mut self, effect: Effect) {
        let game = self.game;
        match effect {
            Effect::Status(serial) => self.work(move || {
                let failed = Err(Error::Failed(PANICKED.into()));
                News::Status(serial, no_panic(failed, || cc_play::status(game)))
            }),
            Effect::Stop => self.stop.store(true, Relaxed),
            Effect::Check { serial, account, everything } => {
                let (stop, progress) = self.begin(serial);
                self.work(move || {
                    let failed =
                        || Look { installed: true, running: false, result: Err(Error::Failed(PANICKED.into())) };
                    News::Checked(serial, no_panic(failed(), || look(game, &account, everything, &stop, &progress)))
                });
            }
            Effect::Update { serial, check } => {
                let (stop, progress) = self.begin(serial);
                self.work(move || {
                    let failed = Updated::Failed(Error::Failed(PANICKED.into()));
                    News::Updated(serial, no_panic(failed, || update(game, &check, &stop, &progress)))
                });
            }
            Effect::Start { serial, account } => {
                let slot = self.accounts().into_iter().find(|a| a.name == account).and_then(|a| a.slot);
                let index = self.index;
                let on_exit = self.ctx.poster().callback(move |_pid: u32| Msg(index, News::Ended(serial)));
                self.work(move || {
                    let failed = Err(Error::Failed(PANICKED.into()));
                    News::Started(serial, no_panic(failed, || cc_play::start(game, &account, slot, on_exit)))
                });
            }
            Effect::Rest(time) => self.ctx.once(self.timer_id(RESTED), time),
            Effect::Place { serial, pid, spot } => self.follow(serial, pid, spot),
        }
    }

    /// What the next check or update needs: how to stop it, and where its progress goes.
    fn begin(&mut self, serial: Serial) -> (Arc<AtomicBool>, Callback<Progress>) {
        self.stop = Arc::default();
        let index = self.index;
        (self.stop.clone(), self.ctx.poster().callback(move |p| Msg(index, News::Progress(serial, p))))
    }

    fn timer_id(&self, timer: u32) -> u32 {
        self.index as u32 * TIMERS + timer
    }

    fn look_for_folder(&mut self) {
        self.has_folder = false;
        let game = self.game;
        self.work(move || News::Folder(game.folder().is_some_and(|f| f.is_dir())));
    }

    fn open_folder(&self) {
        let Some(folder) = self.game.folder() else { return };
        self.work(move || {
            if let Err(e) = std::process::Command::new("explorer.exe").arg(folder).spawn() {
                log!("cannot open the folder: {e}");
            }
            News::Nothing
        });
    }

    // Windows of games that are starting.

    fn follow(&mut self, serial: Serial, pid: u32, spot: usize) {
        let Some(monitor) = primary() else { return };
        let index = self.index;
        let news = self.ctx.poster().callback(move |moved: Moved| Msg(index, News::Window(serial, moved)));
        let watch = match ProcessWindows::watch(pid, news) {
            Ok(watch) => watch,
            Err(e) => return log!("cannot place the game's window: {e}"),
        };
        let settle = Settle::new(place::spot(monitor.work, spot), Instant::now());
        self.placing.push(Placing { serial, settle, again: None, _watch: watch });
        // It may have been faster than we were.
        if let Some(window) = cc_wins::main_window(pid) {
            self.put(serial, window);
        }
        self.wait_for_windows();
    }

    fn window(&mut self, serial: Serial, moved: Moved) {
        if moved.by_user {
            self.placing.retain(|p| p.serial != serial);
        } else {
            self.put(serial, moved.hwnd);
        }
        self.wait_for_windows();
    }

    fn put(&mut self, serial: Serial, window: isize) {
        let Some(placing) = self.placing.iter_mut().find(|p| p.serial == serial) else { return };
        // Minimized: there is nothing to place until it comes back.
        let Some(Bounds { x, y, w, h }) = cc_wins::bounds(window) else { return };
        let now = Instant::now();
        placing.again = None;
        match placing.settle.seen(PxRect::new(x, y, w, h), now) {
            Do::Place => {
                let PxRect { x, y, w, h } = placing.settle.target;
                cc_wins::place(window, Bounds { x, y, w, h });
            }
            Do::Later(wait) => placing.again = Some((now + wait, window)),
            Do::Nothing => {}
        }
    }

    fn place_again(&mut self) {
        let now = Instant::now();
        self.placing.retain(|p| !p.settle.is_over(now));
        let due = self.placing.iter().filter_map(|p| p.again.filter(|(at, _)| *at <= now).map(|(_, w)| (p.serial, w)));
        for (serial, window) in due.collect::<Vec<_>>() {
            self.put(serial, window);
        }
        self.wait_for_windows();
    }

    /// The timer only runs while there is something to wait for.
    fn wait_for_windows(&self) {
        let next =
            self.placing.iter().map(|p| p.again.map_or(p.settle.ends(), |(at, _)| at.min(p.settle.ends()))).min();
        match next {
            Some(at) => self.ctx.once(self.timer_id(PLACE), at.saturating_duration_since(Instant::now())),
            None => self.ctx.cancel(self.timer_id(PLACE)),
        }
    }

    // What shows.

    /// While the page is closed, only what the overlay lists of it counts.
    pub fn show(&mut self) {
        if self.open || self.listed.as_ref() != Some(&self.listing()) {
            self.publish();
        }
        self.show_widget();
    }

    /// While nobody sees the widget, it only has to be there for `cc-widgets` to find.
    fn show_widget(&mut self) {
        if !self.seen && self.widget.is_some() {
            return;
        }
        let mut view = widget::View::new(&self.flow, &self.accounts(), &self.groups(), self.words, Instant::now());
        self.widget_scroll = self.widget_scroll.round().clamp(0.0, view.max_scroll());
        view.scroll = self.widget_scroll;
        let icon = match &self.rail {
            PageIcon::Picture(icon) => Some(icon.clone()),
            PageIcon::Glyph(_) => None,
        };
        if self.widget.as_ref().is_some_and(|(old, had_icon)| **old == view && *had_icon == icon.is_some()) {
            return;
        }
        let view = Rc::new(view);
        self.widget = Some((view.clone(), icon.is_some()));
        self.ctx.show_widget(Widget {
            id: self.id(),
            name: self.words.game,
            about: "play and update",
            size: view.size(),
            paint: Rc::new(move |c| widget::paint(&view, icon.as_ref(), c)),
        });
    }

    fn listing(&self) -> Listing {
        let mark = match () {
            _ if self.flow.is_updating() => Some(ACCENT),
            _ if self.flow.playing() > 0 => Some(GREEN),
            _ => None,
        };
        Listing {
            mark,
            picture: matches!(self.rail, PageIcon::Picture(_)),
            keeps_esc: !matches!(self.sheet, Sheet::Main),
        }
    }

    fn publish(&mut self) {
        let view = Rc::new(self.view());
        let listing = self.listing();
        self.shown = Some(view.clone());
        self.ctx.show_page(Page {
            id: self.id(),
            section: Section::Games,
            title: self.words.game.into(),
            icon: self.rail.clone(),
            mark: listing.mark,
            keeps_esc: listing.keeps_esc,
            paint: Rc::new(move |c| view::paint(&view, c)),
        });
        self.listed = Some(listing);
    }

    fn view(&mut self) -> View {
        let body = match &self.sheet {
            Sheet::Main => {
                let mut main = Main::new(&self.flow, &self.accounts(), &self.groups(), self.words, Instant::now());
                main.scroll = self.scroll;
                if !self.open {
                    self.icon = None;
                } else if self.icon.is_none() {
                    self.icon = self.image.as_ref().and_then(|i| Bitmap::new(i).ok());
                }
                main.icon = self.icon.clone();
                Body::Main(Box::new(main))
            }
            Sheet::Form(form) => {
                Body::Form { form: form.clone(), accounts: self.account_names(), locked: self.locked(form) }
            }
            Sheet::More => Body::More(More {
                folder: self.game.folder().map(|f| f.display().to_string()).unwrap_or_default(),
                installed: self.has_folder,
                can_check: matches!(self.flow.work(), Work::Nothing) && !self.accounts().is_empty(),
            }),
        };
        let mut view = View { words: self.words, body };
        // Keeps it within what there is, also after that became less.
        let most = view::max_scroll(&view);
        let fit = |scroll: &mut f32| *scroll = scroll.round().clamp(0.0, most);
        match (&mut view.body, &mut self.sheet) {
            (Body::Main(main), _) => {
                fit(&mut main.scroll);
                self.scroll = main.scroll;
            }
            (Body::Form { form, .. }, Sheet::Form(own)) => {
                fit(&mut form.scroll);
                own.scroll = form.scroll;
            }
            _ => {}
        }
        view
    }
}

/// What the overlay shows of a page that is not open.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Listing {
    mark: Option<Color>,
    picture: bool,
    keeps_esc: bool,
}

// On workers.

fn look(game: &dyn Game, account: &str, everything: bool, stop: &AtomicBool, progress: &Callback<Progress>) -> Look {
    if everything {
        cc_play::forget_checked(game);
    }
    let running = cc_play::is_running(game);
    let result = cc_play::check(game, account, stop, progress);
    Look { installed: is_installed(game), running, result }
}

fn update(game: &dyn Game, check: &Check, stop: &AtomicBool, progress: &Callback<Progress>) -> Updated {
    if cc_play::is_running(game) {
        return Updated::Running;
    }
    match cc_play::update(game, check, stop, progress) {
        Ok(()) => Updated::Done,
        Err(why) => Updated::Failed(why),
    }
}

/// The folder alone says nothing: it stays when the game goes, and keeps the user's own files.
fn is_installed(game: &dyn Game) -> bool {
    let Some(files) = game.folder().and_then(|f| std::fs::read_dir(f).ok()) else { return false };
    files.flatten().any(|f| f.path().extension().is_some_and(|e| e.eq_ignore_ascii_case("exe")))
}

#[cfg(test)]
#[path = "page_tests.rs"]
mod tests;
