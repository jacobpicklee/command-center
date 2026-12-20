//! A page in the overlay for each game: accounts, groups, updating and starting.

use cc_core::{Ctx, Event, Module, Result};

struct Games;

pub fn load(_ctx: &Ctx) -> Result<Box<dyn Module>> {
    Ok(Box::new(Games))
}

impl Module for Games {
    fn event(&mut self, _event: Event) {}
}
