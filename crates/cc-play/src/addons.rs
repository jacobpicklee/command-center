//! Addons for World of Warcraft, from CurseForge. Every call blocks, and asks CurseForge only for what was wanted.

mod curse;
mod list;
mod swap;
mod zip;

use crate::net::{Source, Web};
use crate::wow::{Install, Kind, Wow};
use crate::{Error, Result, Token, account, failed, reason, sha1};
use cc_net::Client;
use curse::{Curse, Mod, ModFile};
use list::{Addon, Store};
use std::collections::BTreeSet;
use std::fs::File;
use std::io::Write;
use std::sync::Mutex;
use std::sync::atomic::AtomicBool;
use swap::Place;

/// Where the key is in Credential Manager: `command-center:curseforge:key`.
const KEY: (&str, &str) = ("curseforge", "key");
/// No addon comes near this.
const LONGEST: u64 = 1 << 30;

/// One that is installed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Installed {
    pub id: u32,
    pub name: String,
}

/// What a check found out about one that is installed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Checked {
    pub id: u32,
    pub name: String,
    pub state: State,
    /// Addons it does not work without, and that are not there.
    pub missing: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum State {
    Current,
    /// A newer one, and what it is called.
    Outdated(String),
    /// There is a newer one, but its author wants it to be downloaded by hand, from this page.
    ByHand(Option<String>),
    /// CurseForge has none for this game any more.
    Gone,
}

/// One that a search found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hit {
    pub id: u32,
    pub name: String,
    pub about: String,
}

/// What an addon brings along.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Plan {
    /// In the order to install them: what it needs, then the addon itself.
    pub ids: Vec<u32>,
    /// The names of what it needs.
    pub needs: Vec<String>,
}

pub fn has_key() -> bool {
    account::token(KEY.0, KEY.1).is_ok()
}

/// Tries the key and keeps it if it works.
pub fn set_key(text: &str) -> Result<()> {
    let Some(key) = Token::new(text.trim().into()) else { return failed("This does not look like a key") };
    match (Curse { web: &Client::new()?, key: &key }).try_key() {
        Err(Error::SignedOut) => failed("CurseForge does not take this key"),
        Err(e) => Err(e),
        Ok(()) => account::write(KEY.0, KEY.1, &key),
    }
}

pub fn forget_key() -> Result<()> {
    account::delete(KEY.0, KEY.1)
}

/// The addons of one game, without asking anybody.
pub fn installed(install: &Install, wow: Wow) -> Result<Vec<Installed>> {
    Shelf::of(install, wow).installed()
}

/// Looks for newer ones.
pub fn check(install: &Install, wow: Wow) -> Result<Vec<Checked>> {
    with_curse(|curse, _| Shelf::of(install, wow).check(curse))
}

pub fn search(wow: Wow, text: &str) -> Result<Vec<Hit>> {
    with_curse(|curse, _| hits(curse, wow, text))
}

/// What has to be installed for this one to work.
pub fn plan(install: &Install, wow: Wow, id: u32) -> Result<Plan> {
    with_curse(|curse, _| Shelf::of(install, wow).plan(curse, id))
}

/// Installs the newest file of an addon, or updates it. Not while the game runs.
pub fn update(install: &Install, wow: Wow, id: u32, stop: &AtomicBool) -> Result<()> {
    with_curse(|curse, net| {
        let ready = || not_running(install, wow);
        ready()?;
        Shelf::of(install, wow).update(curse, net, id, stop, &ready)
    })
}

/// Removes the folders of an addon. Its settings stay.
pub fn remove(install: &Install, wow: Wow, id: u32) -> Result<()> {
    not_running(install, wow)?;
    Shelf::of(install, wow).remove(id)
}

fn with_curse<T>(ask: impl FnOnce(&Curse, &dyn Source) -> Result<T>) -> Result<T> {
    let (key, net) = (account::token(KEY.0, KEY.1)?, Client::new()?);
    ask(&Curse { web: &net as &dyn Web, key: &key }, &net)
}

/// The game reads its addons at any time.
fn not_running(install: &Install, wow: Wow) -> Result<()> {
    if install.running()?.games.iter().any(|(_, kind)| *kind == Kind::Game(Some(wow))) {
        return failed(format!("Close {} first", wow.name()));
    }
    Ok(())
}

fn hits(curse: &Curse, wow: Wow, text: &str) -> Result<Vec<Hit>> {
    let found = curse.search(wow, text)?;
    // Also those that only have a beta.
    let fits = found.into_iter().filter(|m| m.newest(wow, 3).is_some());
    Ok(fits.map(|m| Hit { id: m.id, name: m.name, about: m.summary }).collect())
}

/// One change of the list at a time.
static CHANGING: Mutex<()> = Mutex::new(());

/// One game's addons.
struct Shelf {
    wow: Wow,
    place: Place,
    store: Store,
}

impl Shelf {
    fn of(install: &Install, wow: Wow) -> Shelf {
        Shelf { wow, place: Place::new(&install.interface(wow)), store: Store::of_this_pc() }
    }

    fn load(&self) -> Result<Vec<Addon>> {
        self.store.load(self.wow, |folder| self.place.has(folder))
    }

    fn change(&self, change: impl FnOnce(&mut Vec<Addon>)) -> Result<()> {
        let _one = CHANGING.lock().unwrap_or_else(|e| e.into_inner());
        let mut addons = self.load()?;
        change(&mut addons);
        self.store.save(self.wow, addons)
    }

    fn installed(&self) -> Result<Vec<Installed>> {
        let name = |a: &Addon| list::title(self.place.addons(), &a.folders);
        let mut all: Vec<Installed> = self.load()?.iter().map(|a| Installed { id: a.id, name: name(a) }).collect();
        all.sort_by_key(|a| a.name.to_lowercase());
        Ok(all)
    }

    fn check(&self, curse: &Curse) -> Result<Vec<Checked>> {
        let addons = self.load()?;
        if addons.is_empty() {
            return Ok(Vec::new());
        }
        let ids: Vec<u32> = addons.iter().map(|a| a.id).collect();
        let mods = curse.mods(&ids)?;
        let newest = |a: &Addon| mods.get(&a.id).and_then(|m| m.newest(self.wow, a.channel));
        let files = curse.files(&addons.iter().filter_map(newest).collect::<Vec<_>>())?;
        let file = |a: &Addon| files.get(&newest(a)?).filter(|f| f.is_out() && f.is_for(self.wow));

        let missing = |f: &ModFile| f.needs().filter(|id| !ids.contains(id)).collect::<Vec<u32>>();
        let wanted: BTreeSet<u32> = addons.iter().filter_map(file).flat_map(missing).collect();
        let wanted: Vec<u32> = wanted.into_iter().collect();
        let names = if wanted.is_empty() { Default::default() } else { curse.mods(&wanted)? };

        let mut all: Vec<Checked> = addons
            .iter()
            .map(|a| {
                let (theirs, file) = (mods.get(&a.id), file(a));
                let state = match file {
                    None => State::Gone,
                    // One that was taken back can leave us with a newer one.
                    Some(f) if f.id <= a.file => State::Current,
                    Some(f) if f.download_url.is_none() => State::ByHand(theirs.and_then(Mod::page).map(String::from)),
                    Some(f) => State::Outdated(f.display_name.clone()),
                };
                let name = theirs.map(|m| m.name.clone()).filter(|n| !n.is_empty());
                let missing = file.map(missing).unwrap_or_default();
                Checked {
                    id: a.id,
                    name: name.unwrap_or_else(|| list::title(self.place.addons(), &a.folders)),
                    state,
                    // Some name what they need for another game too.
                    missing: missing
                        .iter()
                        .filter_map(|id| names.get(id))
                        .filter(|m| m.newest(self.wow, 3).is_some())
                        .map(|m| m.name.clone())
                        .collect(),
                }
            })
            .collect();
        all.sort_by_key(|a| (!matches!(a.state, State::Outdated(_)), a.name.to_lowercase()));
        Ok(all)
    }

    fn plan(&self, curse: &Curse, id: u32) -> Result<Plan> {
        let here: Vec<u32> = self.load()?.iter().map(|a| a.id).collect();
        let (mut ids, mut names, mut next) = (vec![id], Vec::new(), vec![id]);
        // What it needs may need something too. Not without end, if they need each other.
        for _ in 0..5 {
            let mut mods = curse.mods(&next)?;
            // Some name what they need for another game too.
            mods.retain(|_, m| self.pick(m, None).is_some());
            for need in next.iter().filter(|n| **n != id) {
                if let Some(m) = mods.get(need) {
                    ids.insert(0, *need);
                    names.push(m.name.clone());
                }
            }
            let newest: Vec<u32> = mods.values().filter_map(|m| self.pick(m, None)).collect();
            if newest.is_empty() {
                break;
            }
            let needs: BTreeSet<u32> = curse.files(&newest)?.values().flat_map(ModFile::needs).collect();
            next = needs.into_iter().filter(|n| !here.contains(n) && !ids.contains(n)).collect();
            if next.is_empty() {
                break;
            }
        }
        Ok(Plan { ids, needs: names })
    }

    /// A new one is a release, unless there is none.
    fn pick(&self, theirs: &Mod, installed: Option<&Addon>) -> Option<u32> {
        match installed {
            Some(a) => theirs.newest(self.wow, a.channel),
            None => (1..=3).find_map(|channel| theirs.newest(self.wow, channel)),
        }
    }

    fn update(
        &self,
        curse: &Curse,
        net: &dyn Source,
        id: u32,
        stop: &AtomicBool,
        ready: &dyn Fn() -> Result<()>,
    ) -> Result<()> {
        let addons = self.load()?;
        let old = addons.iter().find(|a| a.id == id);
        let mods = curse.mods(&[id])?;
        let Some(theirs) = mods.get(&id) else { return failed("CurseForge does not have it any more") };
        let Some(newest) = self.pick(theirs, old) else {
            return failed(format!("There is none for {}", self.wow.name()));
        };
        let files = curse.files(&[newest])?;
        let Some(file) = files.get(&newest).filter(|f| f.mod_id == id && f.is_out() && f.is_for(self.wow)) else {
            return failed("CurseForge does not offer the file any more");
        };
        if old.is_some_and(|a| a.file >= file.id) {
            return Ok(());
        }
        let Some(url) = &file.download_url else {
            return failed("Its author only allows downloads on CurseForge's website");
        };

        let path = self.place.prepare()?;
        let mut zip = download(net, file, url, &path, stop)?;
        ready()?;
        let others: Vec<String> = addons.iter().filter(|a| a.id != id).flat_map(|a| a.folders.clone()).collect();
        let folders = self.place.replace(&mut zip, old.map_or(&[], |a| &a.folders), &others, stop)?;
        let channel = old.map_or(file.release_type.clamp(1, 3), |a| a.channel);
        self.change(|addons| {
            addons.retain(|a| a.id != id);
            addons.push(Addon { id, file: file.id, folders, channel });
        })
    }

    fn remove(&self, id: u32) -> Result<()> {
        let addons = self.load()?;
        let Some(addon) = addons.iter().find(|a| a.id == id) else { return Ok(()) };
        // Some share a folder.
        let others: Vec<&String> = addons.iter().filter(|a| a.id != id).flat_map(|a| &a.folders).collect();
        let own: Vec<String> = addon.folders.iter().filter(|f| !others.contains(f)).cloned().collect();
        self.place.remove(&own)?;
        self.change(|addons| addons.retain(|a| a.id != id))
    }
}

/// Fetches the file, and compares its SHA-1 before anybody looks into it.
fn download(net: &dyn Source, file: &ModFile, url: &str, path: &std::path::Path, stop: &AtomicBool) -> Result<File> {
    let Some(expected) = file.sha1() else { return failed("CurseForge does not say how to check the download") };
    let not_theirs = || Error::Failed("CurseForge names an address that is not its own".into());
    let mut url = curse::download_address(url).ok_or_else(not_theirs)?;
    for _ in 0..3 {
        match net.moved_to(&url)? {
            Some(next) => url = curse::download_address(&next).ok_or_else(not_theirs)?,
            None => break,
        }
    }
    let disk = |e: std::io::Error| Error::Failed(format!("Cannot save the download: {}", reason(&e)));
    let mut out = File::options().read(true).write(true).create(true).truncate(true).open(path).map_err(disk)?;
    let (mut hash, mut length) = (sha1::Sha1::new().map_err(disk)?, 0);
    net.download(&url, stop, &mut |piece| {
        length += piece.len() as u64;
        if length > LONGEST {
            return Err("The download is far larger than any addon should be".into());
        }
        hash.update(piece).and_then(|()| out.write_all(piece)).map_err(|e| disk(e).to_string())
    })?;
    if hash.finish().map_err(disk)? != expected {
        return failed("The download is damaged. Try again.");
    }
    Ok(out)
}

#[cfg(test)]
#[path = "addons/tests.rs"]
mod tests;
