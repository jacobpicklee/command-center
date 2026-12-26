//! What is known about the addons, and what is done with them. One thing at a time. It only decides: a [`Job`] says
//! what a worker has to do, and [`Said`] what came of it.

use crate::text::count;
use cc_play::Error;
use cc_play::addons::{Checked, Hit, Installed, Plan, State};
use cc_play::wow::Wow;

#[derive(Clone, PartialEq)]
pub enum Job {
    HasKey,
    /// Not `Debug`, as this is the key.
    TryKey(String),
    List(Wow),
    Check(Vec<Wow>),
    Search(Wow, String),
    Plan(Wow, u32, String),
    Update(Vec<(Wow, u32)>),
    Stop,
    Remove(Wow, u32),
}

pub enum Said {
    HasKey(bool),
    KeyTried(cc_play::Result<()>),
    Listed(Wow, cc_play::Result<Vec<Installed>>),
    Checked(Vec<(Wow, cc_play::Result<Vec<Checked>>)>),
    Found(Wow, String, cc_play::Result<Vec<Hit>>),
    Planned(Wow, u32, String, cc_play::Result<Plan>),
    /// This one of the updates is next.
    Now(usize),
    Updated(Vec<(Wow, u32, cc_play::Result<()>)>),
    Removed(Wow, u32, cc_play::Result<()>),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Busy {
    TryingKey,
    Checking,
    Searching,
    /// Looking what an addon needs.
    Planning(u32),
    Updating {
        all: Vec<(Wow, u32)>,
        now: usize,
        stopping: bool,
    },
    Removing(u32),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Is {
    /// Nobody has asked yet.
    Unknown,
    Known(State),
    Failed(String),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Addon {
    pub id: u32,
    pub name: String,
    pub is: Is,
    pub missing: Vec<String>,
}

/// An addon that needs others: the user decides.
#[derive(Clone, Debug, PartialEq)]
pub struct Offer {
    pub wow: Wow,
    pub name: String,
    pub plan: Plan,
}

#[derive(Default)]
struct Shelf {
    addons: Vec<Addon>,
    checked: bool,
}

#[derive(Default)]
pub struct Addons {
    jobs: Vec<Job>,
    /// `None` until Credential Manager was asked.
    key: Option<bool>,
    key_error: Option<String>,
    forever: Shelf,
    retail: Shelf,
    busy: Option<Busy>,
    trouble: Option<String>,
    found: Option<(Wow, String, Vec<Hit>)>,
    offer: Option<Offer>,
}

impl Addons {
    pub fn take_jobs(&mut self) -> Vec<Job> {
        std::mem::take(&mut self.jobs)
    }

    // What there is to show.

    pub fn key(&self) -> Option<bool> {
        self.key
    }
    pub fn key_error(&self) -> Option<&str> {
        self.key_error.as_deref()
    }
    pub fn busy(&self) -> Option<&Busy> {
        self.busy.as_ref()
    }
    pub fn trouble(&self) -> Option<&str> {
        self.trouble.as_deref()
    }
    pub fn offer(&self) -> Option<&Offer> {
        self.offer.as_ref()
    }
    pub fn addons(&self, wow: Wow) -> &[Addon] {
        &self.shelf(wow).addons
    }
    pub fn is_checked(&self, wow: Wow) -> bool {
        self.shelf(wow).checked
    }
    pub fn found(&self, wow: Wow) -> Option<(&str, &[Hit])> {
        self.found.as_ref().filter(|(of, ..)| *of == wow).map(|(_, text, hits)| (text.as_str(), hits.as_slice()))
    }

    /// The addons that have an update, or whose update did not work.
    pub fn outdated(&self, wow: Wow) -> Vec<u32> {
        let has = |a: &&Addon| matches!(a.is, Is::Known(State::Outdated(_)) | Is::Failed(_));
        self.addons(wow).iter().filter(has).map(|a| a.id).collect()
    }

    /// `12 addon updates`, or nothing.
    pub fn about(&self, wow: Wow) -> String {
        match self.outdated(wow).len() {
            0 => String::new(),
            n => count(n, "addon update"),
        }
    }

    /// The name of the one that is updated now, its place among all, and how many these are.
    pub fn now(&self) -> Option<(&str, usize, usize)> {
        let Some(Busy::Updating { all, now, .. }) = &self.busy else { return None };
        let (wow, id) = *all.get(*now)?;
        let hits = self.found.iter().flat_map(|(_, _, hits)| hits).map(|h| (h.id, h.name.as_str()));
        let mut names = self.addons(wow).iter().map(|a| (a.id, a.name.as_str())).chain(hits);
        Some((names.find(|(of, _)| *of == id).map_or("", |(_, name)| name), *now + 1, all.len()))
    }

    // What the user does.

    /// On screen for the first time, or again.
    pub fn look(&mut self, games: &[Wow]) {
        self.jobs.push(Job::HasKey);
        if self.busy.is_none() {
            self.jobs.extend(games.iter().map(|wow| Job::List(*wow)));
        }
    }

    pub fn try_key(&mut self, key: String) {
        if !key.trim().is_empty() {
            self.key_error = None;
            self.begin(Busy::TryingKey, Job::TryKey(key));
        }
    }

    /// Another key is to be typed. The old one works until then.
    pub fn change_key(&mut self) {
        if self.busy.is_none() {
            (self.key, self.key_error) = (Some(false), None);
        }
    }

    pub fn check(&mut self, games: &[Wow]) {
        self.begin(Busy::Checking, Job::Check(games.to_vec()));
    }

    pub fn search(&mut self, wow: Wow, text: &str) {
        let text = text.trim();
        if !text.is_empty() {
            self.begin(Busy::Searching, Job::Search(wow, text.into()));
        }
    }

    pub fn forget_found(&mut self) {
        (self.found, self.offer) = (None, None);
    }

    /// Asks what it needs first.
    pub fn install(&mut self, wow: Wow, id: u32) {
        let name = self.found.iter().flat_map(|(_, _, hits)| hits).find(|h| h.id == id).map(|h| h.name.clone());
        self.begin(Busy::Planning(id), Job::Plan(wow, id, name.unwrap_or_default()));
    }

    /// Yes to what [`Addons::offer`] says.
    pub fn accept(&mut self) {
        if let Some(offer) = self.offer.take() {
            self.update(offer.plan.ids.iter().map(|id| (offer.wow, *id)).collect());
        }
    }

    pub fn update(&mut self, all: Vec<(Wow, u32)>) {
        if !all.is_empty() {
            self.begin(Busy::Updating { all: all.clone(), now: 0, stopping: false }, Job::Update(all));
        }
    }

    /// The one that is being updated is left as it was.
    pub fn stop(&mut self) {
        if let Some(Busy::Updating { stopping, .. }) = &mut self.busy {
            *stopping = true;
            self.jobs.push(Job::Stop);
        }
    }

    pub fn remove(&mut self, wow: Wow, id: u32) {
        self.begin(Busy::Removing(id), Job::Remove(wow, id));
    }

    pub fn dismiss(&mut self) {
        (self.trouble, self.offer) = (None, None);
    }

    fn begin(&mut self, busy: Busy, job: Job) {
        if self.busy.is_none() {
            self.dismiss();
            self.busy = Some(busy);
            self.jobs.push(job);
        }
    }

    // What came of it.

    pub fn said(&mut self, said: Said) {
        if !matches!(said, Said::HasKey(_) | Said::Listed(..) | Said::Now(_)) {
            self.busy = None;
        }
        match said {
            Said::HasKey(has) => self.key = Some(has),
            Said::KeyTried(Ok(())) => (self.key, self.key_error) = (Some(true), None),
            Said::KeyTried(Err(why)) => self.key_error = Some(why.to_string()),
            Said::Listed(wow, Ok(all)) => self.listed(wow, all),
            Said::Listed(_, Err(why)) => self.failed(why),
            Said::Checked(games) => {
                for (wow, result) in games {
                    match result {
                        Ok(all) => {
                            let addon = |c: Checked| {
                                let is = Is::Known(c.state);
                                Addon { id: c.id, name: c.name, is, missing: c.missing }
                            };
                            let addons = all.into_iter().map(addon).collect();
                            *self.shelf_mut(wow) = Shelf { addons, checked: true };
                        }
                        Err(why) => self.failed(why),
                    }
                }
            }
            Said::Found(wow, text, Ok(hits)) => self.found = Some((wow, text, hits)),
            Said::Found(_, _, Err(why)) => self.failed(why),
            Said::Planned(wow, id, _, Ok(plan)) if plan.needs.is_empty() => self.update(vec![(wow, id)]),
            Said::Planned(wow, _, name, Ok(plan)) => self.offer = Some(Offer { wow, name, plan }),
            Said::Planned(_, _, _, Err(why)) => self.failed(why),
            Said::Now(next) => {
                if let Some(Busy::Updating { now, .. }) = &mut self.busy {
                    *now = next;
                }
            }
            Said::Updated(all) => self.updated(all),
            Said::Removed(wow, id, Ok(())) => self.shelf_mut(wow).addons.retain(|a| a.id != id),
            Said::Removed(_, _, Err(why)) => self.failed(why),
        }
    }

    fn failed(&mut self, why: Error) {
        match why {
            Error::Stopped => {}
            Error::SignedOut => {
                self.key = Some(false);
                self.key_error = Some("CurseForge does not take the key any more".into());
            }
            why => self.trouble = Some(why.to_string()),
        }
    }

    /// What was known about them still is.
    fn listed(&mut self, wow: Wow, all: Vec<Installed>) {
        let shelf = self.shelf_mut(wow);
        let mut old = std::mem::take(&mut shelf.addons);
        for new in all {
            let known = old.iter().position(|a| a.id == new.id).map(|i| old.swap_remove(i));
            shelf.addons.push(known.unwrap_or(Addon {
                id: new.id,
                name: new.name,
                is: Is::Unknown,
                missing: Vec::new(),
            }));
        }
        shelf.sort();
    }

    fn updated(&mut self, all: Vec<(Wow, u32, cc_play::Result<()>)>) {
        let mut wrong = Vec::new();
        for (wow, id, result) in all {
            let hit = self.found.iter().flat_map(|(_, _, hits)| hits).find(|h| h.id == id).map(|h| h.name.clone());
            let shelf = self.shelf_mut(wow);
            let known = shelf.addons.iter().position(|a| a.id == id);
            match (result, known) {
                (Ok(()), Some(i)) => shelf.addons[i].is = Is::Known(State::Current),
                (Ok(()), None) => {
                    let is = Is::Known(State::Current);
                    shelf.addons.push(Addon { id, name: hit.unwrap_or_default(), is, missing: Vec::new() });
                    // For its name, if nobody has searched for it.
                    self.jobs.push(Job::List(wow));
                }
                (Err(Error::Stopped), _) => {}
                (Err(Error::SignedOut), _) => return self.failed(Error::SignedOut),
                (Err(why), Some(i)) => {
                    shelf.addons[i].is = Is::Failed(why.to_string());
                    wrong.push((shelf.addons[i].name.clone(), why));
                }
                (Err(why), None) => wrong.push((hit.unwrap_or_else(|| "An addon".into()), why)),
            }
            self.shelf_mut(wow).sort();
        }
        self.trouble = match wrong.as_slice() {
            [] => None,
            [(name, why)] => Some(format!("{name}: {why}")),
            more => Some(format!("{} were not updated. The list says why.", count(more.len(), "addon"))),
        };
    }

    fn shelf(&self, wow: Wow) -> &Shelf {
        match wow {
            Wow::Forever => &self.forever,
            Wow::Retail => &self.retail,
        }
    }

    fn shelf_mut(&mut self, wow: Wow) -> &mut Shelf {
        match wow {
            Wow::Forever => &mut self.forever,
            Wow::Retail => &mut self.retail,
        }
    }
}

impl Shelf {
    /// Those that need something first.
    fn sort(&mut self) {
        let done = |a: &Addon| !matches!(a.is, Is::Known(State::Outdated(_)) | Is::Failed(_));
        self.addons.sort_by_key(|a| (done(a), a.name.to_lowercase()));
    }
}

#[cfg(test)]
#[path = "addons_tests.rs"]
mod tests;
