//! What the panel looks like. The previews are not in here: Windows draws them on top.

use crate::layout::{FIELD, INSIDE, Layout, preview};
use cc_core::theme::{ACCENT, MANTLE, OVERLAY1, RADIUS_SMALL, SUBTEXT1, SURFACE0, SURFACE1, TEXT};
use cc_core::{Bitmap, Canvas, Id, Rect, Style, TextField};

/// Plus the place of the tile.
pub const TILE: Id = 1_000;
pub const CLOSE: Id = 1_000_000;

/// The icon beside the title, and the one in place of a preview.
pub const SMALL: f32 = 18.0;
pub const LARGE: f32 = 48.0;

pub struct Tile {
    pub icon: Option<Bitmap>,
    pub title: String,
    /// Characters of the title to mark.
    pub hits: Vec<usize>,
    /// Without a preview, the large icon goes there as soon as it is loaded.
    pub instead: Option<Option<Bitmap>>,
}

pub struct View {
    /// Only once something is typed.
    pub field: Option<TextField>,
    pub tiles: Vec<Tile>,
    pub selected: usize,
    /// The tile under the pointer has a button to close its window.
    pub pointed: Option<usize>,
    pub layout: Layout,
}

pub fn paint(v: &View, c: &Canvas) {
    c.panel();
    if let Some(field) = &v.field {
        let mut r = Rect { h: FIELD, ..v.layout.field };
        r.take_left(14.0);
        c.glyph('\u{f002}', r.take_left(32.0), 16.0, ACCENT);
        r.take_left(12.0);
        r.take_right(16.0);
        field.draw(c, r, 18.0, "", true);
        c.fill(Rect::new(1.0, FIELD, v.layout.size.0 - 2.0, 1.0), 0.0, SURFACE0);
    }
    if v.tiles.is_empty() {
        let mut r = c.bounds();
        r.take_top(v.layout.field.h);
        let text = if v.field.is_some() { "Nothing found" } else { "No open windows" };
        c.text(text, r, Style::new(13.0, OVERLAY1).center());
    }
    for (i, tile) in v.tiles.iter().enumerate() {
        if let Some(r) = v.layout.visible(i) {
            paint_tile(v, i, tile, r, c);
        }
    }
}

fn paint_tile(v: &View, i: usize, tile: &Tile, r: Rect, c: &Canvas) {
    let selected = i == v.selected;
    c.hit(TILE + i as Id, r);
    if selected {
        c.fill(r, RADIUS_SMALL, SURFACE0);
        c.outline(r, RADIUS_SMALL, ACCENT);
    }
    let picture = preview(r);
    let mut head = Rect::new(picture.x + 2.0, r.y, picture.w - 2.0, picture.y - r.y);
    let icon = head.take_left(SMALL).center(SMALL, SMALL);
    if let Some(bitmap) = &tile.icon {
        c.bitmap(bitmap, icon, 1.0);
    }
    head.take_left(INSIDE);
    if v.pointed == Some(i) {
        let id = CLOSE + i as Id;
        let button = head.take_right(24.0).center(24.0, 24.0);
        c.hit(id, button);
        c.fill(button, RADIUS_SMALL, if c.is_hover(id) || selected { SURFACE1 } else { SURFACE0 });
        c.glyph('\u{f00d}', button, 12.0, if c.is_hover(id) { TEXT } else { SUBTEXT1 });
        head.take_right(6.0);
    }
    let style = Style::new(12.5, if selected { TEXT } else { SUBTEXT1 });
    c.text_marked(&tile.title, head, style, &tile.hits, ACCENT);
    if let Some(icon) = &tile.instead {
        c.fill(picture, RADIUS_SMALL, MANTLE);
        if let Some(bitmap) = icon {
            let size = LARGE.min(picture.h - 2.0 * INSIDE);
            c.bitmap(bitmap, picture.center(size, size), 1.0);
        }
    }
}
