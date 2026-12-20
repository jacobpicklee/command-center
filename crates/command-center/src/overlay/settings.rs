//! The Settings page, and the list of hidden tray icons behind it.

use super::view::*;
use cc_core::theme::*;
use cc_core::{Canvas, Id, Rect, Style};

const NAME_WIDTH: f32 = 180.0;
const ICON_ROW: f32 = 36.0;
/// Rows of hidden icons that fit on the page, two to a row.
const ICON_ROWS: usize = 12;

/// How many rows the list of `count` hidden icons can be scrolled.
pub fn most_scroll(count: usize) -> usize {
    count.div_ceil(2).saturating_sub(ICON_ROWS)
}

pub fn paint(v: &View, c: &Canvas, mut r: Rect) {
    if v.sub == Sub::Hidden {
        return hidden(v, c, r);
    }
    header(c, &mut r, "Settings", "Shortcuts, startup and the tray");
    for (id, name, about, key) in [
        (OVERLAY_KEY, "Overlay shortcut", "opens this window", &v.overlay_key),
        (LAUNCHER_KEY, "Search shortcut", "opens the search", &v.launcher_key),
    ] {
        let recording = v.sub == Sub::Recording(id);
        if recording {
            c.fill(Rect { h: ROW, ..r }, RADIUS_SMALL, SURFACE0);
        }
        let mut line = row(c, &mut r, id, ROW);
        if recording {
            let style = SMALL.color(ACCENT).right();
            let text = "press keys, or Esc";
            c.text(text, line.take_right(c.measure(text, &style) + 4.0), style);
        } else {
            let style = Style::new(12.0, SUBTEXT1).center();
            let cap = line.take_right(c.measure(key, &style) + 20.0);
            let back = if c.is_hover(id) { SURFACE1 } else { SURFACE0 };
            c.fill(cap.center(cap.w, 24.0), RADIUS_SMALL, back);
            c.text(key, cap, style);
        }
        named(c, line, name, about);
    }
    for error in &v.errors {
        c.text(error, r.take_top(20.0).inset(14.0, 0.0), SMALL.color(RED));
    }

    let mut line = row(c, &mut r, AUTOSTART, ROW);
    c.switch(AUTOSTART, line.take_right(40.0), v.autostart);
    named(c, line, "Start with Windows", "after you sign in");

    let mut line = row(c, &mut r, HIDDEN, ROW);
    c.glyph('\u{f054}', line.take_right(14.0), 11.0, OVERLAY1);
    line.take_right(10.0);
    c.text(&v.hidden.len().to_string(), line.take_right(40.0), SMALL.right());
    named(c, line, "Hidden tray icons", "kept off the top bar");
}

fn named(c: &Canvas, mut line: Rect, name: &str, about: &str) {
    c.text(name, line.take_left(NAME_WIDTH), NAME);
    c.text(about, line, SMALL);
}

fn hidden(v: &View, c: &Canvas, mut r: Rect) {
    let mut top = r.take_top(34.0);
    let back = top.take_left(28.0).center(28.0, 28.0);
    c.button(BACK, back);
    c.glyph('\u{f053}', back, 12.0, SUBTEXT0);
    top.take_left(10.0);
    c.text("Hidden tray icons", top, Style::new(19.0, TEXT).bold());
    let about = if v.hidden.is_empty() {
        "None. Middle-click a tray icon to hide it."
    } else {
        "Click one to show it on the bar again."
    };
    c.text(about, r.take_top(22.0), Style::new(12.0, OVERLAY1));
    r.take_top(14.0);

    let most = most_scroll(v.hidden.len());
    let first = v.scroll.min(most);
    let mut list = r.take_top(ICON_ROWS as f32 * ICON_ROW);
    if most > 0 {
        let bar = list.take_right(4.0);
        list.take_right(6.0);
        let rows = (most + ICON_ROWS) as f32;
        c.fill(bar, 2.0, SURFACE0);
        let thumb = Rect { y: bar.y + bar.h * first as f32 / rows, h: bar.h * ICON_ROWS as f32 / rows, ..bar };
        c.fill(thumb, 2.0, SURFACE2);
    }
    let half = list.w / 2.0;
    for (i, name) in v.hidden.iter().enumerate().skip(first * 2).take(ICON_ROWS * 2) {
        let at = i - first * 2;
        let cell = Rect::new(list.x + (at % 2) as f32 * half, list.y + (at / 2) as f32 * ICON_ROW, half, ICON_ROW);
        let id = ICON + i as Id;
        c.button(id, cell.inset(2.0, 2.0));
        let color = if c.is_hover(id) { TEXT } else { SUBTEXT0 };
        c.text(name, cell.inset(14.0, 0.0), Style::new(12.5, color));
    }
}
