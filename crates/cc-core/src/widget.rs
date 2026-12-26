//! A module's widget on the desktop. The module shows it and hears what happens on it; `cc-widgets` owns the window,
//! draws the frame and knows nothing about what is inside. Neither has to know the other.

use crate::theme::{BASE, BORDER};
use crate::{Canvas, Id, Input};
use std::rc::Rc;

/// Show it with `Ctx::show_widget`, again after every change.
#[derive(Clone)]
pub struct Widget {
    /// Unique in the program, and the same after every start: its place is saved under it. Comes back in
    /// `Event::Widget`.
    pub id: &'static str,
    pub name: &'static str,
    pub about: &'static str,
    /// In logical pixels. It may change.
    pub size: (f32, f32),
    /// Draws the inside, on a canvas of that size, with ids below [`Widget::FRAME_IDS`]. Owns a `View` with plain
    /// data and calls the module's `paint(&view, canvas)`.
    pub paint: Rc<dyn Fn(&Canvas)>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum WidgetInput {
    /// It is on the desktop now, or on a monitor with another scale. Load what it needs and show it again.
    Shown { scale: f32 },
    /// It is turned off, or something fullscreen covers it. Drop bitmaps and stop what only the widget needed.
    Hidden,
    /// Clicks, dragging and the wheel. Hover redraws by itself.
    Input(Input),
}

impl Widget {
    /// The ids of the frame start here. Everything that is not clickable moves the widget.
    pub const FRAME_IDS: Id = 0xFFFF_0000;
    const RADIUS: f32 = 16.0;

    /// What is behind every widget.
    pub fn paint_frame(c: &Canvas) {
        c.fill(c.bounds(), Self::RADIUS, BASE);
        c.outline(c.bounds(), Self::RADIUS, BORDER);
    }
}
