//! What goes on with one game, and what comes next: checking, updating, waiting, starting, playing. It only decides.
//! [`Effect`]s say what has to be done, and whoever does it reports back with the number that came with it, so an old
//! answer cannot change a new state.

use crate::place;
use crate::rate::Rate;
use cc_play::{Check, Error, Progress, Status};
use std::time::{Duration, Instant};

/// Files that were checked this recently are not checked again before playing.
const FRESH: Duration = Duration::from_secs(5 * 60);
/// Between two starts.
const APART: Duration = Duration::from_secs(2);

/// Names one piece of work.
pub type Serial = u32;

#[derive(Debug, PartialEq)]
pub enum Effect {
    /// Ask the server for its status.
    Status(Serial),
    /// Compare the files. `everything` means to read also those that look unchanged.
    Check {
        serial: Serial,
        account: String,
        everything: bool,
    },
    Update {
        serial: Serial,
        check: Check,
    },
    /// Stop the check or update that is going on.
    Stop,
    Start {
        serial: Serial,
        account: String,
    },
    /// Call [`Flow::rested`] after this long.
    Rest(Duration),
    /// Put the window of this process in its place.
    Place {
        serial: Serial,
        pid: u32,
        spot: usize,
    },
}

/// What a check brings back.
#[derive(Debug)]
pub struct Look {
    pub installed: bool,
    /// A game from this folder runs, whoever started it.
    pub running: bool,
    pub result: cc_play::Result<Check>,
}

#[derive(Debug)]
pub enum Updated {
    Done,
    /// Nothing was touched, because the game runs.
    Running,
    Failed(Error),
}

#[derive(Debug)]
pub enum Work {
    Nothing,
    Checking {
        serial: Serial,
        account: String,
        everything: bool,
        /// Files done, and how many there are. Both 0 until it is known.
        files: (usize, usize),
    },
    Updating {
        serial: Serial,
        step: Option<Progress>,
        rate: Rate,
        /// The user cancelled it and it has not ended yet.
        stopping: bool,
    },
}

/// The last check that worked.
#[derive(Debug)]
pub struct Found {
    pub at: Instant,
    pub check: Check,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Trouble {
    Check(String),
    Update(String),
    /// Nobody is signed in any more, so there is nobody to check for.
    SignedOut,
}

/// What an account is doing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Doing {
    Nothing,
    SignedOut,
    /// Starts as soon as it can.
    Waiting,
    Starting,
    Playing,
}

#[derive(Debug)]
struct Started {
    serial: Serial,
    account: String,
    spot: usize,
    /// Ended before we heard that it had started.
    over: bool,
}

#[derive(Debug)]
struct Player {
    serial: Serial,
    account: String,
    pid: u32,
    spot: usize,
}

#[derive(Debug)]
pub struct Flow {
    serial: Serial,
    effects: Vec<Effect>,
    /// The page is on screen.
    open: bool,
    accounts: Vec<String>,
    signed_out: Vec<String>,
    asking: Option<Serial>,
    status: Option<cc_play::Result<Status>>,
    work: Work,
    found: Option<Found>,
    installed: Option<bool>,
    trouble: Option<Trouble>,
    /// Update as soon as the check that goes on has found something.
    trying_again: bool,
    /// Who plays next, in this order.
    wanted: Vec<String>,
    /// Nothing is in the way of those in `wanted` any more.
    cleared: bool,
    starting: Option<Started>,
    resting: bool,
    playing: Vec<Player>,
    /// Who did not start, and why.
    failed: Vec<(String, String)>,
    /// Why the files were not checked although somebody started. Only told if that failed too.
    unchecked: Option<String>,
}

impl Flow {
    pub fn new(accounts: Vec<String>) -> Flow {
        Flow {
            serial: 0,
            effects: Vec::new(),
            open: false,
            accounts,
            signed_out: Vec::new(),
            asking: None,
            status: None,
            work: Work::Nothing,
            found: None,
            installed: None,
            trouble: None,
            trying_again: false,
            wanted: Vec::new(),
            cleared: false,
            starting: None,
            resting: false,
            playing: Vec::new(),
            failed: Vec::new(),
            unchecked: None,
        }
    }

    /// What has to be done now. Empty afterwards.
    pub fn take_effects(&mut self) -> Vec<Effect> {
        std::mem::take(&mut self.effects)
    }

    // What the user does.

    pub fn opened(&mut self) {
        self.open = true;
        if self.asking.is_none() {
            let serial = self.number();
            self.asking = Some(serial);
            self.effects.push(Effect::Status(serial));
        }
        self.check_if_idle();
    }

    /// An update goes on without the page. A check only does if somebody waits for it, or still sees it elsewhere.
    pub fn closed(&mut self, seen_elsewhere: bool) {
        self.open = false;
        if !seen_elsewhere && matches!(self.work, Work::Checking { .. }) && self.wanted.is_empty() {
            self.work = Work::Nothing;
            self.trying_again = false;
            self.effects.push(Effect::Stop);
        }
    }

    pub fn check(&mut self, everything: bool) {
        if !matches!(self.work, Work::Nothing) {
            return;
        }
        self.trouble = None;
        self.unchecked = None;
        let Some(account) = self.accounts.iter().find(|a| !self.signed_out.contains(a)).cloned() else {
            self.trouble = (!self.accounts.is_empty()).then_some(Trouble::SignedOut);
            self.wanted.clear();
            return;
        };
        let serial = self.number();
        self.work = Work::Checking { serial, account: account.clone(), everything, files: (0, 0) };
        self.effects.push(Effect::Check { serial, account, everything });
    }

    /// Downloads what the last check found. Not while one of ours plays: its files are in use.
    pub fn update(&mut self) {
        let check = self.found.as_ref().map(|f| &f.check).filter(|c| !c.outdated.is_empty()).cloned();
        let (Work::Nothing, Some(check), true) = (&self.work, check, self.playing.is_empty()) else { return };
        if self.starting.is_some() {
            return;
        }
        self.trouble = None;
        let serial = self.number();
        self.work = Work::Updating { serial, step: None, rate: Rate::default(), stopping: false };
        self.effects.push(Effect::Update { serial, check });
    }

    /// After an update that failed. There may be yet another version by now, so it begins with a check.
    pub fn try_again(&mut self) {
        if self.can_update() {
            self.trying_again = true;
            self.check(false);
        }
    }

    /// Whoever waited for the update no longer does.
    pub fn cancel_update(&mut self) {
        if let Work::Updating { step, stopping, .. } = &mut self.work
            && !*stopping
            && *step != Some(Progress::Installing)
        {
            *stopping = true;
            self.wanted.clear();
            self.effects.push(Effect::Stop);
        }
    }

    /// Starts these accounts one after the other, after whatever has to happen before. Those that already play, wait
    /// or have to sign in are skipped.
    pub fn play<'a>(&mut self, accounts: impl IntoIterator<Item = &'a str>, now: Instant) {
        self.dismiss();
        for name in accounts {
            if self.accounts.iter().any(|a| a == name) && self.doing(name) == Doing::Nothing {
                self.wanted.push(name.to_string());
            }
        }
        self.go_on(now);
    }

    /// These no longer wait.
    pub fn take_back<'a>(&mut self, accounts: impl IntoIterator<Item = &'a str>) {
        let names: Vec<&str> = accounts.into_iter().collect();
        self.wanted.retain(|w| !names.contains(&w.as_str()));
    }

    /// The user has read why somebody did not start.
    pub fn dismiss(&mut self) {
        self.failed.clear();
    }

    // What happens to accounts.

    pub fn set_accounts(&mut self, accounts: Vec<String>) {
        self.accounts = accounts;
        self.wanted.retain(|w| self.accounts.contains(w));
        self.signed_out.retain(|s| self.accounts.contains(s));
        if self.accounts.is_empty() {
            self.trouble = None;
        }
    }

    pub fn renamed(&mut self, from: &str, to: &str) {
        let waiting = self.wanted.iter_mut().chain(&mut self.signed_out).chain(&mut self.accounts);
        let busy =
            self.playing.iter_mut().map(|p| &mut p.account).chain(self.starting.as_mut().map(|s| &mut s.account));
        waiting.chain(busy).filter(|name| *name == from).for_each(|name| *name = to.to_string());
    }

    /// The account is new, or its token is.
    pub fn signed_in(&mut self, account: &str) {
        self.signed_out.retain(|s| s != account);
        self.failed.retain(|(name, _)| name != account);
        if self.trouble == Some(Trouble::SignedOut) {
            self.trouble = None;
        }
        if self.open {
            self.check_if_idle();
        }
    }

    // What the workers report.

    pub fn got_status(&mut self, serial: Serial, status: cc_play::Result<Status>) {
        if self.asking == Some(serial) {
            self.asking = None;
            self.status = Some(status);
        }
    }

    pub fn progress(&mut self, serial: Serial, progress: Progress, now: Instant) {
        match &mut self.work {
            Work::Checking { serial: s, files, .. } if *s == serial => {
                if let Progress::Checking { done, of } = progress {
                    *files = (done, of);
                }
            }
            Work::Updating { serial: s, step, rate, .. } if *s == serial => {
                if let Progress::Downloading { bytes, .. } = progress {
                    rate.add(now, bytes);
                }
                *step = Some(progress);
            }
            _ => {}
        }
    }

    pub fn checked(&mut self, serial: Serial, look: Look, now: Instant) {
        let (account, everything) = match &self.work {
            Work::Checking { serial: s, account, everything, .. } if *s == serial => (account.clone(), *everything),
            _ => return,
        };
        self.work = Work::Nothing;
        self.installed = Some(look.installed);
        // A game that runs cannot be updated, so there is nothing to wait for.
        self.cleared = look.running;
        let trying_again = std::mem::take(&mut self.trying_again);
        match look.result {
            Ok(check) => {
                self.found = Some(Found { at: now, check });
                if trying_again {
                    self.update();
                }
            }
            Err(Error::Stopped) => self.wanted.clear(),
            Err(Error::SignedOut) => {
                self.sign_out(&account);
                self.trying_again = trying_again;
                // Another account may do. Without one, `check` says so.
                return self.check(everything);
            }
            Err(Error::Failed(why)) if !self.wanted.is_empty() && (look.installed || look.running) => {
                self.unchecked = Some(why);
                self.cleared = true;
            }
            Err(Error::Failed(why)) => {
                self.trouble = Some(Trouble::Check(why));
                self.wanted.clear();
            }
        }
        self.go_on(now);
    }

    pub fn updated(&mut self, serial: Serial, result: Updated, now: Instant) {
        if !matches!(&self.work, Work::Updating { serial: s, .. } if *s == serial) {
            return;
        }
        self.work = Work::Nothing;
        match result {
            Updated::Done => {
                self.installed = Some(true);
                if let Some(found) = &mut self.found {
                    found.check.outdated.clear();
                    found.check.bytes = 0;
                    found.at = now;
                }
            }
            Updated::Running if !self.wanted.is_empty() => self.cleared = true,
            Updated::Running => {
                self.trouble = Some(Trouble::Update("The game is running. Close it to update.".into()));
            }
            // Whoever waits now pressed Play after that.
            Updated::Failed(Error::Stopped) => {}
            Updated::Failed(why) => {
                self.trouble = Some(Trouble::Update(why.to_string()));
                self.wanted.clear();
            }
        }
        self.go_on(now);
    }

    /// With the process id, if it worked.
    pub fn started(&mut self, serial: Serial, result: cc_play::Result<u32>) {
        let Some(Started { account, spot, over, .. }) = self.starting.take_if(|s| s.serial == serial) else { return };
        match result {
            Ok(_) if over => self.failed.push((account, "The game ended right away".into())),
            Ok(pid) => {
                self.playing.push(Player { serial, account, pid, spot });
                self.effects.push(Effect::Place { serial, pid, spot });
            }
            Err(why) => {
                if why == Error::SignedOut {
                    self.sign_out(&account);
                }
                self.failed.push((account, why.to_string()));
            }
        }
        if !self.wanted.is_empty() {
            self.resting = true;
            self.effects.push(Effect::Rest(APART));
        } else {
            self.cleared = false;
        }
    }

    pub fn rested(&mut self, now: Instant) {
        self.resting = false;
        self.go_on(now);
    }

    pub fn ended(&mut self, serial: Serial) {
        if let Some(starting) = self.starting.as_mut().filter(|s| s.serial == serial) {
            starting.over = true;
        }
        self.playing.retain(|p| p.serial != serial);
    }

    // What shows.

    pub fn doing(&self, account: &str) -> Doing {
        if self.playing.iter().any(|p| p.account == account) {
            Doing::Playing
        } else if self.starting.as_ref().is_some_and(|s| s.account == account) {
            Doing::Starting
        } else if self.wanted.iter().any(|w| w == account) {
            Doing::Waiting
        } else if self.signed_out.iter().any(|s| s == account) {
            Doing::SignedOut
        } else {
            Doing::Nothing
        }
    }

    /// Whether pressing Play does something. Nothing is downloaded by it that the user has not asked for.
    pub fn can_play(&self) -> bool {
        self.installed != Some(false) || self.is_updating()
    }

    pub fn can_update(&self) -> bool {
        matches!(self.work, Work::Nothing) && self.playing.is_empty() && self.starting.is_none()
    }

    pub fn is_updating(&self) -> bool {
        matches!(self.work, Work::Updating { .. })
    }

    pub fn playing(&self) -> usize {
        self.playing.len()
    }

    pub fn plays(&self, serial: Serial) -> bool {
        self.playing.iter().any(|p| p.serial == serial)
    }

    pub fn pid_of(&self, account: &str) -> Option<u32> {
        self.playing.iter().find(|p| p.account == account).map(|p| p.pid)
    }

    pub fn accounts(&self) -> &[String] {
        &self.accounts
    }

    pub fn work(&self) -> &Work {
        &self.work
    }

    pub fn found(&self) -> Option<&Found> {
        self.found.as_ref()
    }

    pub fn installed(&self) -> Option<bool> {
        self.installed
    }

    pub fn trouble(&self) -> Option<&Trouble> {
        self.trouble.as_ref()
    }

    pub fn status(&self) -> Option<&cc_play::Result<Status>> {
        self.status.as_ref()
    }

    pub fn failed(&self) -> &[(String, String)] {
        &self.failed
    }

    pub fn unchecked(&self) -> Option<&str> {
        self.unchecked.as_deref()
    }

    // What comes next.

    fn number(&mut self) -> Serial {
        self.serial += 1;
        self.serial
    }

    fn sign_out(&mut self, account: &str) {
        self.wanted.retain(|w| w != account);
        if !self.signed_out.iter().any(|s| s == account) {
            self.signed_out.push(account.to_string());
        }
    }

    fn check_if_idle(&mut self) {
        if matches!(self.work, Work::Nothing) && self.starting.is_none() && self.wanted.is_empty() {
            self.check(false);
        }
    }

    /// Brings whoever waits one step closer to playing.
    fn go_on(&mut self, now: Instant) {
        if self.wanted.is_empty() {
            self.cleared = false;
            return;
        }
        if self.starting.is_some() || self.resting || self.is_updating() {
            return;
        }
        if !self.cleared && self.playing.is_empty() {
            if matches!(self.work, Work::Checking { .. }) {
                return;
            }
            // After an update that failed, what was found before it may be wrong.
            let fresh = |f: &&Found| now.saturating_duration_since(f.at) < FRESH && self.trouble.is_none();
            match self.found.as_ref().filter(fresh) {
                None => return self.check(false),
                // 1.7 GB is too much to load only because somebody pressed Play. The page offers it.
                Some(_) if self.installed == Some(false) => return self.wanted.clear(),
                Some(found) if !found.check.outdated.is_empty() => return self.update(),
                Some(_) => {}
            }
            self.cleared = true;
        }
        let account = self.wanted.remove(0);
        let taken: Vec<usize> = self.playing.iter().map(|p| p.spot).collect();
        let (serial, spot) = (self.number(), place::free(&taken));
        self.starting = Some(Started { serial, account: account.clone(), spot, over: false });
        self.effects.push(Effect::Start { serial, account });
    }
}
