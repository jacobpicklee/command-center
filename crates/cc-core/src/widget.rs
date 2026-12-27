//! A module's widget on the desktop. The module shows it and hears what happens on it; `cc-widgets` owns the window,
//! draws the frame and knows nothing about what is inside. Neither has to know the other.

use crate::theme::{BASE, BORDER};
use crate::{Canvas, Id, Image, Input, PxRect};
use std::rc::Rc;
use std::sync::Arc;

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

/// A picture that is part of a widget and changes many times a second, as in a game. Drawing the whole widget for it
/// costs ten times as much. Send it as `System::WidgetPicture`. What `Widget::paint` draws there has to be the same, as
/// the widget is drawn as a whole at other times.
#[derive(Clone, Debug, PartialEq)]
pub struct WidgetPicture {
    pub id: &'static str,
    /// Without anything see-through.
    pub image: Arc<Image>,
    /// Its top left in the widget, in logical pixels.
    pub at: (f32, f32),
    /// How many physical pixels each of its pixels is wide and high.
    pub times: u32,
    /// The part of the image that is not as it was the last time, in its own pixels.
    pub changed: PxRect,
}

impl WidgetPicture {
    /// Where the part that changed is in the widget, in physical pixels. `Canvas::pixels` draws it there too.
    pub fn area(&self, scale: f32) -> PxRect {
        let on = |v: f32| (v * scale).round() as i32;
        let (part, times) = (self.changed, self.times as i32);
        let (x, y) = (on(self.at.0) + part.x * times, on(self.at.1) + part.y * times);
        PxRect { x, y, w: part.w * times, h: part.h * times }
    }

    /// Writes that part into the pixels of a surface that is `width` wide. Nothing happens if it does not fit.
    pub fn put(&self, area: PxRect, to: &mut [u8], width: i32) {
        let (part, image) = (self.changed, &self.image);
        let is_part = part.x >= 0 && part.y >= 0 && part.right() <= image.w as i32 && part.bottom() <= image.h as i32;
        let fits = area.x >= 0 && area.y >= 0 && area.w > 0 && area.h > 0 && area.x + area.w <= width;
        let line = width as usize * 4;
        if !is_part || !fits || (area.y + area.h) as usize * line > to.len() {
            return;
        }
        let (times, length) = (self.times as usize, area.w as usize * 4);
        let rows = image.bgra.chunks_exact(image.w as usize * 4).skip(part.y as usize).take(part.h as usize);
        for (y, row) in rows.map(|row| &row[part.x as usize * 4..part.right() as usize * 4]).enumerate() {
            let start = (area.y as usize + y * times) * line + area.x as usize * 4;
            let wide = to[start..start + length].as_chunks_mut::<4>().0.chunks_exact_mut(times);
            wide.zip(row.as_chunks::<4>().0).for_each(|(to, from)| to.fill(*from));
            (1..times).for_each(|below| to.copy_within(start..start + length, start + below * line));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Bitmap, Rect, shot, theme};

    fn picture(at: (f32, f32), times: u32) -> WidgetPicture {
        let bgra = (0..6u8).flat_map(|i| [i * 40, 255 - i * 40, i, 255]).collect();
        let changed = PxRect::new(0, 0, 3, 2);
        WidgetPicture { id: "test", image: Arc::new(Image { w: 3, h: 2, bgra }), at, times, changed }
    }

    #[test]
    fn the_same_as_painted() {
        for (scale, times) in [(1.0, 1), (1.0, 2), (1.25, 2), (1.5, 3)] {
            let picture = picture((3.3, 2.0), times);
            let bitmap = Bitmap::new(&picture.image).unwrap();
            let paint = |with: bool| {
                let draw = |c: &Canvas| {
                    c.fill(c.bounds(), 0.0, theme::BASE);
                    if with {
                        c.pixels(&bitmap, Rect::new(picture.at.0, picture.at.1, 0.0, 0.0), times);
                    }
                };
                shot::render(20.0, 16.0, scale, None, draw).unwrap().0
            };
            let (painted, mut put) = (paint(true), paint(false));
            assert_ne!(painted, put);
            picture.put(picture.area(scale), &mut put.bgra, put.w as i32);
            assert!(painted == put, "scale {scale}, {times} times");
        }
    }

    #[test]
    fn only_what_changed() {
        let mut picture = picture((1.0, 0.0), 2);
        let mut whole = [9; 8 * 5 * 4];
        picture.put(picture.area(1.0), &mut whole, 8);
        picture.changed = PxRect::new(1, 1, 2, 1);
        let mut part = [9; 8 * 5 * 4];
        assert_eq!(picture.area(1.0), PxRect::new(3, 2, 4, 2));
        picture.put(picture.area(1.0), &mut part, 8);
        for (at, (part, whole)) in part.as_chunks::<4>().0.iter().zip(whole.as_chunks::<4>().0).enumerate() {
            let inside = (3..7).contains(&(at % 8)) && (2..4).contains(&(at / 8));
            assert_eq!(*part, if inside { *whole } else { [9; 4] }, "{at}");
        }
        for not_in_it in [PxRect::new(2, 0, 2, 1), PxRect::new(0, 1, 1, 2), PxRect::new(-1, 0, 1, 1), PxRect::default()]
        {
            picture.changed = not_in_it;
            let before = part;
            picture.put(picture.area(1.0), &mut part, 8);
            assert_eq!(part, before);
        }
    }

    #[test]
    fn outside_is_nothing() {
        let mut to = [9; 8 * 5 * 4];
        for at in [(-1.0, 0.0), (6.0, 0.0), (0.0, 4.0)] {
            let picture = picture(at, 1);
            picture.put(picture.area(1.0), &mut to, 8);
        }
        assert_eq!(to, [9; 8 * 5 * 4]);
    }
}
