//! Icons for the rows on screen: loaded on a worker, kept only while the panel is open, never many.

use crate::answer::Target;
use crate::view::Picture;
use crate::worker;
use cc_apps::App;
use cc_core::{Bitmap, Image};
use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::mpsc::Sender;

const MOST: usize = 64;

#[derive(Clone, Debug)]
pub enum Source {
    App(App),
    File(PathBuf),
}

impl Source {
    /// What a row shows, if not a glyph.
    pub fn of(target: &Target) -> Option<Source> {
        match target {
            Target::App(app) => Some(Source::App(app.clone())),
            Target::File(file) => Some(Source::File(file.path.clone().into())),
            Target::Process(process) => Some(Source::File(process.path.clone())),
            _ => None,
        }
    }

    pub fn key(&self) -> String {
        match self {
            Source::App(app) => app.id.clone(),
            Source::File(path) => path.to_string_lossy().into_owned(),
        }
    }

    fn load(&self, px: u32) -> Option<Image> {
        match self {
            Source::App(app) => cc_apps::icon(app, px),
            Source::File(path) => cc_apps::icon_for_file(path, px),
        }
    }
}

pub type Loaded = (String, Option<Image>);

#[derive(Default)]
pub struct Icons {
    /// Oldest first. `None` is a picture the shell does not have.
    map: VecDeque<(String, Option<Bitmap>)>,
    asked: Vec<String>,
    jobs: Option<Sender<Vec<Source>>>,
}

impl Icons {
    pub fn new(px: u32, done: impl Fn(Loaded) + Send + 'static) -> Icons {
        let jobs = worker::start("cc-icons", move |_: &mut (), source: Source| {
            done((source.key(), source.load(px)));
        });
        Icons { jobs, ..Default::default() }
    }

    /// Call with the rows on screen; asks for those not there yet.
    pub fn want(&mut self, visible: impl Iterator<Item = Source>) {
        let missing: Vec<Source> = visible.filter(|s| self.find(&s.key()).is_none()).collect();
        let keys: Vec<String> = missing.iter().map(Source::key).collect();
        // Only for something new: sending again would load what is being loaded twice.
        if keys.iter().any(|k| !self.asked.contains(k)) {
            self.asked = keys;
            if let Some(jobs) = &self.jobs {
                let _ = jobs.send(missing);
            }
        }
    }

    pub fn put(&mut self, (key, image): Loaded) {
        self.asked.retain(|k| k != &key);
        if self.find(&key).is_none() {
            self.map.push_back((key, image.and_then(|i| Bitmap::new(&i).ok())));
            if self.map.len() > MOST {
                self.map.pop_front();
            }
        }
    }

    fn find(&self, key: &str) -> Option<&Option<Bitmap>> {
        self.map.iter().find(|(k, _)| k == key).map(|(_, v)| v)
    }

    pub fn picture(&self, target: &Target) -> Picture {
        let glyph = match target {
            Target::App(_) => '\u{f2d0}',
            Target::File(file) if file.folder => '\u{f07b}',
            Target::File(_) => '\u{f15b}',
            Target::Process(_) => '\u{f013}',
            Target::System(sys) => sys_glyph(*sys),
            Target::Calc(_) => '\u{f1ec}',
            Target::Command(_) => '\u{f120}',
            Target::Url(_) => '\u{f0ac}',
            Target::Search(_) => '\u{f1a0}',
        };
        let Some(source) = Source::of(target) else { return Picture::Glyph(glyph) };
        match self.find(&source.key()) {
            Some(Some(bitmap)) => Picture::Icon(bitmap.clone()),
            Some(None) => Picture::Glyph(glyph),
            None => Picture::Blank,
        }
    }
}

fn sys_glyph(sys: crate::answer::Sys) -> char {
    use crate::answer::Sys;
    match sys {
        Sys::Lock => '\u{f023}',
        Sys::Sleep => '\u{f186}',
        Sys::Restart => '\u{f021}',
        Sys::ShutDown => '\u{f011}',
        Sys::SignOut => '\u{f08b}',
        Sys::EmptyBin => '\u{f1f8}',
    }
}
