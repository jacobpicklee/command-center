//! A widget with a Pokemon game that plays by itself. It plays while the widget can be seen and is not paused.
//!
//! The emulator and the game are files that do not come with the program. Without them there is no widget.

#[doc(hidden)]
pub mod view;

use cc_core::{Button, Ctx, Event, Image, Input, Module, Result, System, Widget, WidgetInput, WidgetPicture, log};
use cc_emerald::{Frame, Player};
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use view::{SWITCH, State, View};

const ID: &str = "emerald";

/// The argument that makes this program the one that plays, which [`helper`] then is.
pub use cc_emerald::HELPER;

/// Never returns before the program that started it has gone, or does not want it any more.
pub fn helper() -> i32 {
    let Some(files) = std::env::current_exe().ok().as_deref().and_then(Path::parent).map(PathBuf::from) else {
        return 1;
    };
    cc_emerald::helper::run(&files, &cc_base::data_dir().join("emerald"))
}

/// The player has something new.
struct News;

struct Emerald {
    ctx: Ctx,
    exe: PathBuf,
    /// `None` while nobody sees it, while it is paused, and after it failed.
    player: Option<Player>,
    seen: bool,
    view: View,
    /// The newest. The widget looks here when it is drawn.
    picture: Rc<RefCell<Option<Arc<Image>>>>,
}

struct Nothing;
impl Module for Nothing {
    fn event(&mut self, _: Event) {}
}

pub fn load(ctx: &Ctx) -> Result<Box<dyn Module>> {
    let exe = std::env::current_exe()?;
    if !exe.parent().is_some_and(cc_emerald::is_in) {
        log!("no widget: the emulator or the game is not here");
        return Ok(Box::new(Nothing));
    }
    let emerald =
        Emerald { ctx: ctx.clone(), exe, player: None, seen: false, view: View::new(1.0), picture: Rc::default() };
    emerald.show();
    Ok(Box::new(emerald))
}

impl Module for Emerald {
    fn event(&mut self, event: Event) {
        match event {
            Event::Message(m) if m.is::<News>() => self.news(),
            Event::Widget(ID, WidgetInput::Shown { scale }) => {
                self.seen = true;
                self.view.scale = scale;
                if self.player.is_none() && self.view.state == State::Playing {
                    self.play();
                }
                self.show();
            }
            // Nobody sees it, so nothing is drawn. The next time it starts with a new picture.
            Event::Widget(ID, WidgetInput::Hidden) => {
                self.seen = false;
                self.player = None;
                self.picture.replace(None);
            }
            Event::Widget(ID, WidgetInput::Input(Input::Click { id: SWITCH, button: Button::Left, .. })) => {
                self.switch();
            }
            _ => {}
        }
    }
}

impl Emerald {
    fn play(&mut self) {
        self.view.state = State::Playing;
        let changed = self.ctx.poster().callback(|()| News);
        match Player::start(&self.exe, changed) {
            Ok(player) => self.player = Some(player),
            Err(e) => self.stopped(&format!("the emulator does not start: {e}")),
        }
    }

    fn switch(&mut self) {
        match self.view.state {
            State::Playing => {
                self.player = None;
                self.view.state = State::Paused;
            }
            State::Paused | State::Stopped(_) => self.play(),
        }
        self.show();
    }

    fn news(&mut self) {
        // It may be from a player that is gone.
        let Some(player) = &self.player else { return };
        let (frame, ended) = (player.take(), player.ended());
        let before = self.view.clone();
        let mut first = false;
        if let Some(Frame { picture, status }) = frame {
            let image = Arc::new(picture);
            first = self.picture.replace(Some(image.clone())).is_none();
            self.view.status = status.or(self.view.status.take());
            if !first && ended.is_none() && self.view == before {
                let times = self.view.times();
                let picture = WidgetPicture { id: ID, image, at: View::AT, times };
                return self.ctx.broadcast(System::WidgetPicture(picture));
            }
        }
        if let Some(why) = ended {
            self.stopped(&why);
        }
        if first || self.view != before {
            self.show();
        }
    }

    /// Until somebody clicks. Starting it again by itself could go on forever.
    fn stopped(&mut self, why: &str) {
        log!("stopped: {why}");
        self.player = None;
        self.view.state = State::Stopped(why.into());
    }

    fn show(&self) {
        let (view, picture) = (self.view.clone(), self.picture.clone());
        self.ctx.show_widget(Widget {
            id: ID,
            name: "Pokémon Emerald",
            about: "plays by itself",
            size: view.size(),
            paint: Rc::new(move |c| view::paint(&view, picture.borrow().as_deref(), c)),
        });
    }
}
