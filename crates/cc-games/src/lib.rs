//! For each game a page in the overlay, with accounts, groups, updating and starting, and a widget on the desktop for
//! playing and updating.
//!
//! `flow` decides what happens next, `form` what was typed, `place` where windows go, `text` what it is called, and
//! `view` and `widget` how it looks. None of them knows about threads or windows. `page` connects them.

#[doc(hidden)]
pub mod flow;
#[doc(hidden)]
pub mod form;
mod lists;
mod page;
mod place;
mod rate;
mod sheet;
#[doc(hidden)]
pub mod text;
#[doc(hidden)]
pub mod view;
#[doc(hidden)]
pub mod widget;

#[cfg(test)]
mod flow_tests;

use cc_core::{Ctx, Event, Image, Module, Result, System, log};
use page::{GamePage, News};

struct Games {
    pages: Vec<GamePage>,
}

/// For the game with this number in `cc_play::GAMES`.
struct Msg(usize, News);

/// Timers of one game.
const TIMERS: u32 = 8;

pub fn load(ctx: &Ctx) -> Result<Box<dyn Module>> {
    let pages = cc_play::GAMES.iter().enumerate().map(|(i, &game)| {
        let icon = game.icon();
        ctx.worker(move || {
            let image = Image::from_bytes(icon, 64).inspect_err(|e| log!("no icon: {e}")).ok();
            Msg(i, News::Icon(image))
        });
        let mut page = GamePage::new(ctx, i, game);
        page.show();
        page
    });
    Ok(Box::new(Games { pages: pages.collect() }))
}

impl Module for Games {
    fn event(&mut self, event: Event) {
        match event {
            Event::Message(m) => {
                if let Ok(m) = m.downcast::<Msg>() {
                    let Msg(i, news) = *m;
                    if let Some(page) = self.pages.get_mut(i) {
                        page.news(news);
                    }
                }
            }
            Event::Timer(id) => {
                if let Some(page) = self.pages.get_mut((id / TIMERS) as usize) {
                    page.timer(id % TIMERS);
                }
            }
            Event::Page(id, input) => {
                if let Some(page) = self.pages.iter_mut().find(|p| p.id() == id) {
                    page.input(input);
                }
            }
            Event::Widget(id, input) => {
                if let Some(page) = self.pages.iter_mut().find(|p| p.id() == id) {
                    page.widget_input(input);
                }
            }
            // What was up to date before the PC slept may no longer be.
            Event::System(System::Resumed) => self.pages.iter_mut().for_each(GamePage::show),
            Event::System(System::ConfigChanged) => self.pages.iter_mut().for_each(GamePage::config_changed),
            _ => {}
        }
    }
}
