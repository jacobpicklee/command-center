//! What is playing, and the player. Spotify through Soloist first, and otherwise what Windows says is playing.

use cc_core::{Ctx, Event, Module, Result};

struct Music;

pub fn load(_ctx: &Ctx) -> Result<Box<dyn Module>> {
    Ok(Box::new(Music))
}

impl Module for Music {
    fn event(&mut self, _event: Event) {}
}
