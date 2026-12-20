//! The Start menu: opens on the Win key in place of Windows' own.
//!
//! Closed, it keeps the app catalog and its claim on the Win key. Dropping the module drops the claim,
//! and Windows' Start menu is back.

mod icons;
mod input;
mod layout;
mod menu;
mod model;
mod nav;
mod panel;
mod system;
mod view;

use cc_apps::Catalog;
use cc_core::{Action, Ctx, Event, Input, Module, Result, SurfaceId, System};
use cc_shell::keys::{self, Claim, Combo};
use panel::{Grip, Panel};
use std::time::Duration;

pub use nav::Power;
pub use system::Effects;

/// For `examples/shots.rs`, which builds views by hand.
#[doc(hidden)]
pub mod preview {
    pub use crate::input::search_again;
    pub use crate::layout::{HEIGHT, ROW, WIDTH, height};
    pub use crate::model::{Entry, sort};
    pub use crate::nav::Focus;
    pub use crate::view::{View, button_id, id_of, paint};
}

const FOCUS: u32 = 1;
const ENTER_UP: u32 = 2;

enum Msg {
    /// The Win key was tapped.
    Win,
    /// The catalog loaded or changed.
    Apps,
    User(String),
    /// Icons for the panel with this number.
    Icons(u32, Vec<icons::Loaded>),
}

struct Start {
    /// First, so it is dropped first: the Win key is Windows' again before anything else goes.
    _claim: Claim,
    ctx: Ctx,
    effects: Effects,
    catalog: Catalog,
    loaded: bool,
    user: String,
    panel: Option<Panel>,
    /// Counts panels and catalog refreshes, so late icons are recognised.
    number: u32,
}

pub fn load(ctx: &Ctx) -> Result<Box<dyn Module>> {
    load_with(ctx, Effects::default())
}

/// `load` with other hands, for examples that must not restart the PC.
#[doc(hidden)]
pub fn load_with(ctx: &Ctx, effects: Effects) -> Result<Box<dyn Module>> {
    let poster = ctx.poster();
    let catalog = Catalog::start(poster.callback(|()| Msg::Apps))?;
    // Fails the load if it cannot be had, and then Windows' own Start menu stays.
    let claim = keys::claim(&[Combo::WinTap], poster.callback(|_| Msg::Win))?;
    ctx.worker(|| Msg::User(system::user_name()));
    Ok(Box::new(Start {
        _claim: claim,
        ctx: ctx.clone(),
        effects,
        catalog,
        loaded: false,
        user: String::new(),
        panel: None,
        number: 0,
    }))
}

impl Module for Start {
    fn event(&mut self, event: Event) {
        match event {
            Event::Message(m) => {
                if let Ok(m) = m.downcast::<Msg>() {
                    self.message(*m);
                }
            }
            Event::Surface(id, input) => self.input(id, &input),
            Event::Timer(FOCUS) => self.focus(),
            Event::Timer(ENTER_UP) => {
                if !system::enter_is_down() {
                    self.ctx.cancel(ENTER_UP);
                    if let Some(panel) = &mut self.panel {
                        panel.keys.enter_held = false;
                    }
                }
            }
            Event::System(System::DisplayChanged) => self.close(),
            Event::System(System::ConfigChanged) => {
                if let Some(panel) = &mut self.panel {
                    panel.pins_changed(&self.ctx);
                }
            }
            _ => {}
        }
    }

    fn action(&mut self, action: Action) -> bool {
        if action != Action::Start {
            return false;
        }
        self.toggle();
        true
    }
}

impl Start {
    fn message(&mut self, message: Msg) {
        match message {
            Msg::Win => self.toggle(),
            Msg::Apps => {
                self.loaded = true;
                self.number += 1;
                if let Some(panel) = &mut self.panel {
                    panel.apps_changed(&self.ctx, &self.catalog, self.number);
                }
            }
            Msg::User(name) => {
                self.user = name;
                if let Some(panel) = &mut self.panel {
                    panel.view.user = self.user.clone();
                    panel.draw(&self.ctx);
                }
            }
            Msg::Icons(number, loaded) => {
                if let Some(panel) = &mut self.panel {
                    panel.icons_arrived(&self.ctx, number, loaded);
                }
            }
        }
    }

    fn toggle(&mut self) {
        if self.panel.is_some() {
            return self.close();
        }
        self.number += 1;
        match Panel::open(&self.ctx, &self.catalog, self.loaded, &self.user, self.number) {
            Some(panel) => {
                self.panel = Some(panel);
                // Windows' foreground lock can refuse the first try.
                self.ctx.once(FOCUS, Duration::from_millis(40));
            }
            // Better Windows' Start menu than none.
            None => keys::send_native(Combo::WinTap),
        }
    }

    /// Makes sure the panel really has the keyboard, so typing goes into it.
    fn focus(&mut self) {
        let Some(panel) = &mut self.panel else { return };
        match panel.insist_on_focus() {
            Grip::Held => self.ctx.cancel(FOCUS),
            Grip::Trying => self.ctx.once(FOCUS, Duration::from_millis(60)),
            Grip::Refused => self.ctx.timer(FOCUS, Duration::from_millis(250)),
            Grip::Left => self.close(),
        }
    }

    fn close(&mut self) {
        self.ctx.cancel(FOCUS);
        self.ctx.cancel(ENTER_UP);
        self.panel = None;
    }

    fn input(&mut self, surface: SurfaceId, input: &Input) {
        let Some(panel) = &mut self.panel else { return };
        let done = if panel.menu_is(surface) {
            panel.menu_input(&self.ctx, input)
        } else if panel.surface.id() == surface {
            panel.input(&self.ctx, input)
        } else {
            return;
        };
        match done {
            panel::Done::Stay => {
                if panel.keys.enter_held {
                    self.ctx.timer(ENTER_UP, Duration::from_millis(30));
                }
            }
            panel::Done::Close => self.close(),
            panel::Done::Launch { app, admin } => {
                (self.effects.open)(&app, admin, &mut panel.usage);
                self.close();
            }
            panel::Done::Power(power) => {
                self.close();
                if let Err(e) = (self.effects.power)(power) {
                    cc_core::log!("start: {power:?}: {e}");
                }
            }
        }
    }
}
