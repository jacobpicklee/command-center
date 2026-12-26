//! What comes next for World of Warcraft: cleaning up, waiting for Battle.net, updating, starting, and closing
//! Battle.net afterwards. It only decides, from what [`Seen`] says. [`Effect`]s say what has to be done.

use cc_play::wow::{Client, Id, Kind, Wow};
use std::time::{Duration, Instant};

const fn secs(n: u64) -> Duration {
    Duration::from_secs(n)
}

/// A game without a window for this long is left over. One that starts has its window after about ten seconds.
const LEFT_OVER: Duration = secs(30);
/// A window that does not react for this long is frozen. While the game loads, it does not for some seconds.
const FROZEN: Duration = secs(20);
/// One that we started gets more time, as nothing else can have gone wrong with it yet.
const STARTS: Duration = secs(120);
/// Battle.net signs in within 22 seconds. After this, it wants something.
const SIGNS_IN: Duration = secs(45);
/// For Battle.net to begin an update by itself, or to start the game it was asked for.
const REACTS: Duration = secs(45);
/// For the log of a Battle.net that the user opened.
const TELLS: Duration = secs(5);
/// For Battle.net to appear or to go.
const COMES: Duration = secs(20);

#[derive(Clone, Debug, PartialEq)]
pub enum Effect {
    /// Look what runs, and report it with [`Flow::saw`].
    Look,
    /// Ask the server for the newest build, and report it with [`Flow::told_newest`].
    AskNewest(Wow),
    StartClient,
    Launch(Wow),
    End(Id),
    ToFront(isize),
    Minimize(isize),
    Close(isize),
}

/// What runs.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Seen {
    pub games: Vec<Process>,
    /// Battle.net, if it runs.
    pub client: Option<Window>,
    /// What Battle.net says. `None` if its log cannot be read, or was not.
    pub says: Option<Client>,
    /// The build that is installed of the game that somebody wants to play.
    pub build: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Process {
    pub id: Id,
    pub kind: Kind,
    pub window: Option<isize>,
    pub hung: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Window {
    pub window: Option<isize>,
    pub minimized: bool,
}

/// Which part of the way to a running game this is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Looking,
    CleaningUp,
    SigningIn,
    /// Battle.net wants the user to do something about that.
    SignIn,
    Updating,
    /// Battle.net does not begin by itself.
    StartUpdate,
    Starting,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Row {
    Play,
    /// Another game runs or is about to.
    Blocked(&'static str),
    Busy(Step),
    Playing,
    /// Its window does not react.
    Frozen,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Trouble {
    pub title: String,
    pub why: String,
}

/// Somebody pressed Play.
#[derive(Debug)]
struct Wish {
    wow: Wow,
    step: Step,
    /// When `step` began.
    since: Instant,
    /// `None` while the server is asked. Then the newest build, if it said so.
    newest: Option<Option<String>>,
    asked_client: bool,
    /// Battle.net is ready and has nothing to do with this game since then.
    idle: Option<Instant>,
}

#[derive(Debug, Default)]
pub struct Flow {
    effects: Vec<Effect>,
    seen: Seen,
    wish: Option<Wish>,
    /// Games and helpers without a window, since when, and whether they were ended already.
    without: Vec<(Id, Instant, bool)>,
    /// The one that was started last, which may take longer.
    started: Option<Instant>,
    /// We started Battle.net, so we close it.
    ours: bool,
    /// Battle.net was asked to close.
    closing: Option<Instant>,
    /// The game that is played does not react, since when, and whether that is too long.
    hung: Option<(Id, Instant, bool)>,
    /// "Force close" was pressed for this one.
    force: Option<Id>,
    trouble: Option<Trouble>,
}

impl Flow {
    pub fn take_effects(&mut self) -> Vec<Effect> {
        std::mem::take(&mut self.effects)
    }

    // What the user does.

    /// Starts the game, or brings it to the front.
    pub fn play(&mut self, wow: Wow, now: Instant) {
        self.trouble = None;
        if let Some(p) = self.playing().filter(|p| p.kind == Kind::Game(Some(wow))) {
            let window = p.window;
            self.effects.extend(window.map(Effect::ToFront));
            self.effects.push(Effect::Look);
        } else if self.wish.is_none() {
            self.wish =
                Some(Wish { wow, step: Step::Looking, since: now, newest: None, asked_client: false, idle: None });
            self.effects.extend([Effect::AskNewest(wow), Effect::Look]);
        }
    }

    /// Too late once Battle.net has been asked to start it.
    pub fn cancel(&mut self) {
        if self.wish.as_ref().is_some_and(|w| w.step != Step::Starting) {
            self.wish = None;
            self.effects.push(Effect::Look);
        }
    }

    /// Only if it still does not react when we look again.
    pub fn force_close(&mut self, wow: Wow) {
        self.force = self.playing().filter(|p| p.kind == Kind::Game(Some(wow)) && self.is_frozen()).map(|p| p.id);
        self.effects.push(Effect::Look);
    }

    pub fn dismiss(&mut self) {
        self.trouble = None;
    }

    // What is reported.

    /// Nobody waits for the server's answer if there is none.
    pub fn told_newest(&mut self, wow: Wow, newest: Option<String>) {
        if let Some(wish) = self.wish.as_mut().filter(|w| w.wow == wow) {
            wish.newest = Some(newest);
            self.effects.push(Effect::Look);
        }
    }

    /// Battle.net could not be started or asked.
    pub fn failed(&mut self, why: &str) {
        self.give_up("That did not work", why);
    }

    pub fn not_ended(&mut self, why: &str) {
        self.trouble = Some(Trouble { title: "WoW does not close".into(), why: why.into() });
    }

    pub fn saw(&mut self, seen: Seen, now: Instant) {
        self.seen = seen;
        if self.seen.client.is_none() {
            // It has gone, or is not there yet.
            self.closing = None;
            self.ours &= self.wish.as_ref().is_some_and(|w| w.asked_client);
        }
        self.clean_up(now);
        self.hung = self.playing().filter(|p| p.hung).map(|p| {
            let since = self.hung.filter(|(id, ..)| *id == p.id).map_or(now, |(_, since, _)| since);
            (p.id, since, now.saturating_duration_since(since) >= FROZEN)
        });
        if let Some(id) = self.force.take()
            && self.seen.games.iter().any(|p| p.id == id && p.hung)
        {
            self.effects.push(Effect::End(id));
        }
        if self.wish.is_some() {
            self.go_on(now);
        }
        if self.wish.is_none() {
            self.close_client(now);
        }
    }

    // What shows.

    pub fn row(&self, wow: Wow) -> Row {
        if let Some(wish) = &self.wish {
            return if wish.wow == wow { Row::Busy(wish.step) } else { Row::Blocked("") };
        }
        match self.playing() {
            None => Row::Play,
            Some(p) if p.kind != Kind::Game(Some(wow)) => Row::Blocked(name(p.kind)),
            Some(_) if self.is_frozen() => Row::Frozen,
            Some(_) => Row::Playing,
        }
    }

    pub fn trouble(&self) -> Option<&Trouble> {
        self.trouble.as_ref()
    }

    /// Whether [`Seen::says`] and [`Seen::build`] matter, and for which game.
    pub fn wants(&self) -> (bool, Option<Wow>) {
        (self.wish.is_some() || self.ours, self.wish.as_ref().map(|w| w.wow))
    }

    /// When to look again. `None` while nothing is under way.
    pub fn again(&self) -> Option<Duration> {
        match &self.wish {
            Some(Wish { step: Step::Updating | Step::StartUpdate, .. }) => Some(secs(2)),
            Some(_) => Some(Duration::from_millis(500)),
            None if !self.without.is_empty() => Some(secs(5)),
            None if self.closing.is_some() => Some(secs(1)),
            None if self.hung.is_some() => Some(secs(5)),
            None if self.ours && self.playing().is_none() => Some(secs(10)),
            None => None,
        }
    }

    // What comes next.

    fn all_games(&self) -> impl Iterator<Item = &Process> {
        self.seen.games.iter().filter(|p| matches!(p.kind, Kind::Game(_)))
    }

    fn playing(&self) -> Option<&Process> {
        self.all_games().find(|p| p.window.is_some())
    }

    fn is_frozen(&self) -> bool {
        self.hung.is_some_and(|(_, _, too_long)| too_long)
    }

    fn client_window(&self) -> Option<isize> {
        self.seen.client.and_then(|c| c.window)
    }

    fn step(&mut self, step: Step, now: Instant) {
        if let Some(wish) = self.wish.as_mut().filter(|w| w.step != step) {
            (wish.step, wish.since) = (step, now);
        }
    }

    /// Battle.net is the user's now, to see what it wants.
    fn give_up(&mut self, title: &str, why: &str) {
        self.wish = None;
        self.ours = false;
        self.trouble = Some(Trouble { title: title.into(), why: why.into() });
        self.effects.extend(self.client_window().map(Effect::ToFront));
    }

    /// Ends what is left over. A helper is, once its game has gone.
    fn clean_up(&mut self, now: Instant) {
        let games = self.all_games().count();
        let starts = self.started.is_some_and(|at| now.saturating_duration_since(at) < STARTS);
        let is_left = |p: &&Process| p.window.is_none() && (matches!(p.kind, Kind::Game(_)) || games == 0);
        let left: Vec<Id> = self.seen.games.iter().filter(is_left).map(|p| p.id).collect();
        self.without.retain(|(id, ..)| left.contains(id));
        for id in left {
            if !self.without.iter().any(|(known, ..)| *known == id) {
                self.without.push((id, now, false));
            }
        }
        for (id, since, ended) in &mut self.without {
            if !*ended && !starts && now.saturating_duration_since(*since) >= LEFT_OVER {
                *ended = true;
                self.effects.push(Effect::End(*id));
            }
        }
    }

    fn go_on(&mut self, now: Instant) {
        let Some(Wish { wow, step, since, asked_client, idle, .. }) = self.wish else { return };
        let newest = self.wish.as_ref().and_then(|w| w.newest.clone());
        let waited = now.saturating_duration_since(since);
        if let Some(p) = self.playing() {
            // Also if somebody else was faster, or pressed Play in Battle.net.
            let (kind, window, client) = (p.kind, p.window, self.seen.client);
            self.wish = None;
            self.started = None;
            if kind == Kind::Game(Some(wow)) {
                if step != Step::Starting {
                    self.effects.extend(window.map(Effect::ToFront));
                }
                // The user may have opened it meanwhile, for signing in. It is out of the way now.
                if self.ours && client.is_some_and(|c| !c.minimized) {
                    self.effects.extend(self.client_window().map(Effect::Minimize));
                }
            }
            return;
        }
        if step == Step::Starting {
            let limit = if self.all_games().next().is_some() { STARTS } else { REACTS };
            if waited >= limit {
                self.started = None;
                self.give_up("Battle.net did not start the game", "Press Play there. It may say why.");
            }
            return;
        }
        if self.all_games().next().is_some() {
            if step == Step::CleaningUp && waited >= LEFT_OVER + secs(15) {
                return self
                    .give_up("An old WoW does not close", "Restart the PC if Task Manager cannot end it either.");
            }
            return self.step(Step::CleaningUp, now);
        }
        let Some(newest) = newest else { return self.step(Step::Looking, now) };

        let says = self.seen.says.clone();
        if self.seen.client.is_none() || self.closing.is_some() || says.as_ref().is_some_and(|s| s.closing) {
            if !asked_client && self.seen.client.is_none() {
                self.ours = true;
                self.effects.push(Effect::StartClient);
                if let Some(wish) = &mut self.wish {
                    wish.asked_client = true;
                }
            } else if step == Step::SigningIn && waited >= COMES {
                return self.give_up("Battle.net does not open", "Open it yourself and try again.");
            }
            return self.step(Step::SigningIn, now);
        }
        let Some(says) = says else {
            let limit = if self.ours { SIGNS_IN } else { TELLS };
            if step == Step::SigningIn && waited >= limit {
                return self.give_up("Press Play in Battle.net", "What it does cannot be read from here.");
            }
            return self.step(Step::SigningIn, now);
        };
        if says.several {
            let why = "In Battle.net, turn off multiple instances under Settings > App, close it and try again.";
            return self.give_up("Battle.net allows several copies", why);
        }
        if !says.is_ready() {
            if step == Step::SignIn {
                return;
            }
            if step == Step::SigningIn && waited >= SIGNS_IN {
                self.effects.extend(self.client_window().map(Effect::ToFront));
                return self.step(Step::SignIn, now);
            }
            return self.step(Step::SigningIn, now);
        }
        if idle.is_none() && self.ours {
            self.effects.extend(self.client_window().map(Effect::Minimize));
        }
        let product = wow.product();
        let idle = idle.filter(|_| !says.updates(product)).unwrap_or(now);
        if let Some(wish) = &mut self.wish {
            wish.idle = Some(idle);
        }
        if says.failed(product) {
            return self.give_up("The update did not work", "Battle.net says why.");
        }
        if says.updates(product) {
            return self.step(Step::Updating, now);
        }
        if newest.is_some_and(|newest| self.seen.build.as_ref().is_some_and(|build| *build != newest)) {
            if step == Step::StartUpdate {
                return;
            }
            if now.saturating_duration_since(idle) >= REACTS {
                self.effects.extend(self.client_window().map(Effect::ToFront));
                return self.step(Step::StartUpdate, now);
            }
            return self.step(Step::Updating, now);
        }
        self.effects.push(Effect::Launch(wow));
        self.started = Some(now);
        self.step(Step::Starting, now);
    }

    /// Once nobody plays any more, unless it has something to do or the user has opened it.
    fn close_client(&mut self, now: Instant) {
        if let Some(asked) = self.closing {
            if now.saturating_duration_since(asked) >= COMES {
                (self.closing, self.ours) = (None, false);
            }
            return;
        }
        let Some(client) = self.seen.client.filter(|_| self.ours && self.all_games().next().is_none()) else { return };
        if self.seen.says.as_ref().is_some_and(Client::updates_anything) {
            return;
        }
        match client.window {
            Some(window) if client.minimized => {
                self.closing = Some(now);
                self.effects.push(Effect::Close(window));
            }
            _ => self.ours = false,
        }
    }
}

fn name(kind: Kind) -> &'static str {
    match kind {
        Kind::Game(Some(wow)) => wow.name(),
        _ => "Another WoW",
    }
}

#[cfg(test)]
#[path = "flow_tests.rs"]
mod tests;
