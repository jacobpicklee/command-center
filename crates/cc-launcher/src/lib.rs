//! The search panel behind Ctrl+Tab: apps, files, a calculator, a few commands and the web.
//! Loaded but closed it holds only the app catalog and the usage counts; everything else lives in
//! [`panel::Panel`] and goes when the panel does.

mod answer;
mod calc;
mod files;
mod icons;
mod list;
mod panel;
mod rank;
mod run;
#[doc(hidden)]
pub mod view;
mod web;
mod worker;

use cc_apps::{Catalog, Usage};
use cc_core::{Action, Ctx, Event, Module, Result, System};
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::time::Instant;

enum Msg {
    /// The app catalog loaded or changed.
    Apps,
    Icon(icons::Loaded),
    /// The number of the query they answer.
    Files(u64, Vec<files::FileHit>),
    Processes(Vec<cc_sys::processes::Proc>),
}

/// Timer: the typing has paused, ask for files.
const SEARCH: u32 = 1;

static LAST_FRAME: AtomicU64 = AtomicU64::new(0);

/// How long the last key, or opening, took from arriving here to the finished draw, for
/// `examples/live.rs`.
#[doc(hidden)]
pub fn last_frame_micros() -> u64 {
    LAST_FRAME.load(Relaxed)
}

struct Launcher {
    ctx: Ctx,
    catalog: Catalog,
    /// False until the catalog's first load.
    loaded: bool,
    usage: Usage,
    panel: Option<Box<panel::Panel>>,
    /// Counts queries, so a late answer to an old one is dropped.
    query: u64,
}

pub fn load(ctx: &Ctx) -> Result<Box<dyn Module>> {
    let catalog = Catalog::start(ctx.poster().callback(|()| Msg::Apps))?;
    let launcher = Launcher { ctx: ctx.clone(), catalog, loaded: false, usage: Usage::load(), panel: None, query: 0 };
    Ok(Box::new(launcher))
}

impl Module for Launcher {
    fn event(&mut self, event: Event) {
        match event {
            Event::Surface(id, input) if self.panel.as_ref().is_some_and(|p| p.id() == id) => {
                let started = Instant::now();
                let typing = matches!(input, cc_core::Input::Char(_) | cc_core::Input::Key { .. });
                self.input(input);
                if typing {
                    LAST_FRAME.store(started.elapsed().as_micros() as u64, Relaxed);
                }
            }
            Event::Message(message) => {
                if let Ok(message) = message.downcast::<Msg>() {
                    self.message(*message);
                }
            }
            Event::Timer(SEARCH) => self.search_files(),
            Event::System(System::DisplayChanged) => self.close(),
            _ => {}
        }
    }

    fn action(&mut self, action: Action) -> bool {
        if action != Action::Launcher {
            return false;
        }
        if self.panel.is_some() {
            self.close();
        } else {
            let started = Instant::now();
            self.open();
            LAST_FRAME.store(started.elapsed().as_micros() as u64, Relaxed);
        }
        true
    }
}
