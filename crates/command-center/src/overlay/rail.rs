//! The left side: every page there is, and the program's memory and way out.

use super::nav::Tab;
use super::view::*;
use cc_core::theme::*;
use cc_core::{Canvas, Id, Page, PageIcon, Rect, Section, Style};

pub const WIDTH: f32 = 204.0;
const ENTRY: f32 = 38.0;
const HEADING: f32 = 26.0;
/// Between the games and the program's own pages.
const GAP: f32 = 14.0;

pub fn paint(v: &View, c: &Canvas) {
    let h = Page::OVERLAY.1;
    // Rounded like the panel on the left, straight where the page begins.
    c.fill(Rect::new(1.0, 1.0, WIDTH + 12.0, h - 2.0), RADIUS - 1.0, MANTLE);
    c.fill(Rect::new(WIDTH, 1.0, 14.0, h - 2.0), 0.0, BASE);

    let mut r = Rect::new(0.0, 0.0, WIDTH, h).inset(10.0, 14.0);
    c.text("command center", r.take_top(34.0).inset(10.0, 0.0), Style::new(14.5, TEXT).bold());
    let foot = r.take_bottom(30.0);
    r.take_top(8.0);
    list(v, c, r);

    c.text(&format!("{:.0} MB", v.memory_mb), foot.inset(10.0, 0.0), SMALL);
    let quit = Rect { x: foot.right() - 56.0, w: 56.0, ..foot };
    c.button(QUIT, quit);
    let color = if c.is_hover(QUIT) { TEXT } else { SUBTEXT0 };
    c.text("Quit", quit.inset(10.0, 0.0), Style::new(12.5, color).right());
}

fn list(v: &View, c: &Canvas, mut r: Rect) {
    let pages = |section| v.pages.iter().enumerate().filter(move |(_, p)| p.section == section);
    let page = |c: &Canvas, r: &mut Rect, i: usize, p: &Entry| {
        let on = v.tab == Tab::Page(p.id);
        entry(c, r, PAGE + i as Id, on, &p.icon, &p.title, p.mark);
    };
    let own = |c: &Canvas, r: &mut Rect, id, tab, glyph, title| {
        entry(c, r, id, v.tab == tab, &PageIcon::Glyph(glyph), title, None);
    };

    if pages(Section::Games).next().is_some() {
        // Modules and Settings stay in reach, however many games there are.
        let program = HEADING + (2 + pages(Section::Program).count()) as f32 * ENTRY;
        let games = ((r.h - program - HEADING - GAP) / ENTRY).max(0.0) as usize;
        heading(c, &mut r, "Games");
        for (i, p) in pages(Section::Games).take(games) {
            page(c, &mut r, i, p);
        }
        r.take_top(GAP);
    }
    heading(c, &mut r, "Program");
    own(c, &mut r, MODULES_TAB, Tab::Modules, '\u{f12e}', "Modules");
    for (i, p) in pages(Section::Program) {
        page(c, &mut r, i, p);
    }
    own(c, &mut r, SETTINGS_TAB, Tab::Settings, '\u{f013}', "Settings");
}

fn heading(c: &Canvas, r: &mut Rect, text: &str) {
    c.text(text, r.take_top(HEADING).inset(10.0, 0.0), SMALL);
}

fn entry(c: &Canvas, r: &mut Rect, id: Id, on: bool, icon: &PageIcon, title: &str, mark: Option<Color>) {
    // Whole or not at all, so nothing lands on the bottom line.
    if r.h < ENTRY {
        return;
    }
    let line = r.take_top(ENTRY);
    c.hit(id, line);
    if on {
        c.fill(line, RADIUS_SMALL, SURFACE0);
    } else if c.is_hover(id) {
        c.fill(line, RADIUS_SMALL, SURFACE0.alpha(0.5));
    }
    let color = if on || c.is_hover(id) { TEXT } else { SUBTEXT0 };
    let mut inner = line.inset(10.0, 0.0);
    let at = inner.take_left(20.0);
    match icon {
        PageIcon::Glyph(glyph) => c.glyph(*glyph, at, 14.0, color),
        PageIcon::Picture(bitmap) => c.bitmap(bitmap, at.center(20.0, 20.0), 1.0),
    }
    inner.take_left(10.0);
    if let Some(mark) = mark {
        c.fill(inner.take_right(8.0).center(8.0, 8.0), 4.0, mark);
        inner.take_right(4.0);
    }
    c.text(title, inner, Style::new(13.0, color));
}
