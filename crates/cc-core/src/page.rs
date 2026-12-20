//! A module's page in the overlay. The module shows it and hears what happens on it; the overlay draws the frame and
//! knows nothing about what is inside. Neither has to know the other.

use crate::theme::Color;
use crate::{Bitmap, Canvas, Id, Input, Rect};
use std::rc::Rc;

/// Show it with `Ctx::show_page`, again after every change.
#[derive(Clone)]
pub struct Page {
    /// Unique in the program. Comes back in `Event::Page`.
    pub id: &'static str,
    pub section: Section,
    pub title: String,
    pub icon: PageIcon,
    /// A dot beside the title, for something that goes on while the page is not open.
    pub mark: Option<Color>,
    /// Esc goes to the page instead of closing the overlay, because there is something to go back from.
    pub keeps_esc: bool,
    /// Draws inside [`Page::AREA`] with ids below [`Page::OVERLAY_IDS`]. Owns a `View` with plain data and calls the
    /// module's `paint(&view, canvas)`.
    pub paint: Rc<dyn Fn(&Canvas)>,
}

/// Where the overlay lists a page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Section {
    Games,
    Program,
}

#[derive(Clone)]
pub enum PageIcon {
    /// A Nerd Font icon.
    Glyph(char),
    /// Drawn 20 logical pixels wide. Make it 40 so it stays sharp on every screen.
    Picture(Bitmap),
}

#[derive(Clone, Debug, PartialEq)]
pub enum PageInput {
    /// The page is on screen now. Load what it needs.
    Opened,
    /// It no longer is. Drop bitmaps and stop what only the page needed.
    Closed,
    /// Clicks, dragging, the wheel and keys, with positions as in [`Page::AREA`]. The overlay redraws hover itself.
    Input(Input),
}

impl Page {
    /// The whole overlay.
    pub const OVERLAY: (f32, f32) = (860.0, 560.0);
    /// The part of it that belongs to the open page.
    pub const AREA: Rect = Rect { x: 228.0, y: 20.0, w: 608.0, h: 520.0 };
    /// The overlay's own ids start here.
    pub const OVERLAY_IDS: Id = 0xFFFF_0000;
}
