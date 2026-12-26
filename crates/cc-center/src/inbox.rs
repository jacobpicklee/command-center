//! The notifications page: a scrolling list above a month calendar.

use crate::calendar::{self, Date, Month};
use crate::locale::Names;
use crate::notes::{self, Item};
use crate::{PAD, WIDTH};
use cc_core::theme::*;
use cc_core::{Bitmap, Canvas, Id, Image, Rect, Style, measure, paragraph_height};
use cc_notify::Access;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::SystemTime;

pub const DND: Id = 1;
pub const CLEAR: Id = 2;
pub const PRIVACY: Id = 3;
pub const RETRY: Id = 4;
/// `CARD + 2 * key` is a card, and one more is its close button.
pub const CARD: Id = 1000;

const HEADER: f32 = 40.0;
const NOTICE: f32 = 28.0;
const MESSAGE: f32 = 112.0;
const LINE: f32 = 17.0;
const GROUP: f32 = 30.0;
const CARD_PAD: f32 = 10.0;
const CARD_GAP: f32 = 6.0;
const LOGO: f32 = 32.0;
const TITLE_LINE: f32 = 18.0;
const ATTRIBUTION: f32 = 18.0;
const TEXT_WIDTH: f32 = WIDTH - 2.0 * PAD - 3.0 * CARD_PAD - LOGO;
/// Everything but the list and the notice.
const FIXED: f32 = 2.0 * PAD + HEADER + LINE + calendar::HEIGHT;

const TITLE: Style = Style::new(13.0, TEXT).bold();
const BODY: Style = Style::new(12.0, SUBTEXT0);
const SMALL: Style = Style::new(11.5, OVERLAY1);

pub struct View {
    pub access: Access,
    /// `None` while unknown.
    pub dnd: Option<bool>,
    pub rows: Vec<Row>,
    pub scroll: f32,
    pub month: Month,
    pub today: Date,
    pub names: Names,
}

pub struct Row {
    y: f32,
    h: f32,
    what: What,
}

enum What {
    Group { name: String, count: usize },
    Card(Card),
}

struct Card {
    key: u32,
    title: String,
    body: String,
    attribution: String,
    age: String,
    logo: Option<Bitmap>,
    initial: Option<char>,
}

/// Measures every card once, so that scrolling only has to draw those in sight.
pub fn rows<'a>(items: impl Iterator<Item = &'a Item>, now: SystemTime, names: &Names) -> Vec<Row> {
    let groups = notes::group(items);
    let mut rows = Vec::new();
    if groups.is_empty() {
        return rows;
    }
    let mut bitmaps: HashMap<*const Image, Option<Bitmap>> = HashMap::new();
    let mut bitmap =
        |logo: &Arc<Image>| bitmaps.entry(Arc::as_ptr(logo)).or_insert_with(|| Bitmap::new(logo).ok()).clone();
    let mut y = 0.0;
    let mut add = |h: f32, gap: f32, what| {
        rows.push(Row { y, h, what });
        y += h + gap;
    };
    for group in &groups {
        let app = group.first().map_or("", |i| i.app.as_str());
        let name = if app.is_empty() { "Other".into() } else { app.to_string() };
        let initial = app.chars().find(|c| c.is_alphanumeric()).and_then(|c| c.to_uppercase().next());
        add(GROUP, 0.0, What::Group { name, count: group.len() });
        for item in group {
            let card = Card {
                key: item.key,
                title: item.title.clone(),
                body: item.body.clone(),
                attribution: item.attribution.clone(),
                age: notes::age(item.time, now, names),
                logo: item.logo.as_ref().and_then(&mut bitmap),
                initial,
            };
            add(card_height(&card), CARD_GAP, What::Card(card));
        }
    }
    rows
}

/// A card without a body may use three lines for its title.
fn title_height(card: &Card) -> f32 {
    paragraph_height(&card.title, TEXT_WIDTH - title_side(card), &TITLE, 3).max(TITLE_LINE)
}

fn card_height(card: &Card) -> f32 {
    let text = if card.body.is_empty() {
        title_height(card)
    } else {
        TITLE_LINE + 1.0 + paragraph_height(&card.body, TEXT_WIDTH, &BODY, 3)
    };
    let attribution = if card.attribution.is_empty() { 0.0 } else { ATTRIBUTION };
    (text + attribution).max(LOGO) + 2.0 * CARD_PAD
}

/// Space beside the title for the age, or for the close button that replaces it.
fn title_side(card: &Card) -> f32 {
    measure(&card.age, &SMALL).max(20.0) + 8.0
}

fn list_height(v: &View) -> f32 {
    v.rows.last().map_or(MESSAGE, |last| last.y + last.h)
}

fn notice(v: &View) -> f32 {
    if v.access == Access::Failed && !v.rows.is_empty() { NOTICE } else { 0.0 }
}

/// The height that shows everything. Given less, the list scrolls.
pub fn height(v: &View) -> f32 {
    FIXED + notice(v) + list_height(v)
}

/// The space for the list in a panel of height `panel`.
pub fn list_room(v: &View, panel: f32) -> f32 {
    (panel - FIXED - notice(v)).max(0.0)
}

/// How far the list can scroll in a panel of height `panel`.
pub fn max_scroll(v: &View, panel: f32) -> f32 {
    (list_height(v) - list_room(v, panel)).max(0.0)
}

pub fn paint(v: &View, c: &Canvas) {
    c.panel();
    let mut r = c.bounds().inset(PAD, PAD);
    header(v, c, r.take_top(HEADER));
    calendar::paint(c, r.take_bottom(calendar::HEIGHT), v.month, v.today, &v.names);
    let line = r.take_bottom(LINE);
    c.fill(Rect::new(line.x + 10.0, line.y + 10.0, line.w - 20.0, 1.0), 0.0, SURFACE0);

    if v.rows.is_empty() {
        return message(v, c, r);
    }
    if notice(v) > 0.0 {
        let line = r.take_top(NOTICE);
        c.button(RETRY, line);
        c.text("The list could not be updated", line.inset(10.0, 0.0), SMALL.color(RED));
        c.text("Try again", line.inset(10.0, 0.0), SMALL.color(ACCENT).right());
    }
    c.clipped(r, |c| {
        for row in &v.rows {
            let place = Rect::new(r.x, r.y + row.y - v.scroll, r.w, row.h);
            if place.bottom() <= r.y || place.y >= r.bottom() {
                continue;
            }
            match &row.what {
                What::Group { name, count } => group(c, place, name, *count),
                What::Card(card) => paint_card(c, place, card),
            }
        }
    });
    let all = list_height(v);
    if all > r.h && r.h > 0.0 {
        let size = (r.h * r.h / all).max(24.0);
        let at = (r.h - size) * (v.scroll / (all - r.h)).clamp(0.0, 1.0);
        c.fill(Rect::new(r.right() + 5.0, r.y + at, 3.0, size), 1.5, SURFACE2);
    }
}

fn header(v: &View, c: &Canvas, line: Rect) {
    let mut r = line.inset(0.0, 6.0);
    if !v.rows.is_empty() {
        let style = Style::new(12.0, SUBTEXT1).center();
        let button = r.take_right(c.measure("Clear all", &style) + 20.0);
        c.button(CLEAR, button);
        c.text("Clear all", button, style);
        r.take_right(4.0);
    }
    if let Some(on) = v.dnd {
        let button = r.take_right(32.0);
        c.button(DND, button);
        if on {
            c.fill(button, RADIUS_SMALL, if c.is_hover(DND) { ACCENT_HOVER } else { ACCENT });
        }
        c.glyph('\u{f1f6}', button, 14.0, if on { CRUST } else { SUBTEXT0 });
    }
    c.text("Notifications", r.inset(10.0, 0.0), Style::new(16.0, TEXT).bold());
}

/// What stands in for an empty list.
fn message(v: &View, c: &Canvas, r: Rect) {
    let (text, button) = match v.access {
        Access::Pending => ("Reading notifications\u{2026}", None),
        Access::Allowed => ("No new notifications", None),
        Access::Denied => ("Notification access is off in Windows", Some((PRIVACY, "Open settings"))),
        Access::Failed => ("Notifications could not be read", Some((RETRY, "Try again"))),
    };
    let mut r = r.center(r.w, if button.is_some() { 94.0 } else { 58.0 });
    let glyph = if button.is_some() { '\u{f071}' } else { '\u{f0f3}' };
    c.glyph(glyph, r.take_top(32.0), 20.0, SURFACE2);
    c.text(text, r.take_top(26.0), Style::new(12.5, SUBTEXT0).center());
    if let Some((id, label)) = button {
        let style = Style::new(12.0, TEXT).center();
        let place = Rect { y: r.y + 3.0, ..r }.center(c.measure(label, &style) + 28.0, 28.0);
        c.hit(id, place);
        c.fill(place, RADIUS_SMALL, if c.is_hover(id) { SURFACE1 } else { SURFACE0 });
        c.text(label, place, style);
    }
}

fn group(c: &Canvas, r: Rect, name: &str, count: usize) {
    let mut r = Rect { y: r.y + 1.0, ..r }.inset(10.0, 0.0);
    if count > 1 {
        c.text(&count.to_string(), r.take_right(36.0), SMALL.right());
    }
    c.text(name, r, Style::new(12.0, ACCENT).bold());
}

fn paint_card(c: &Canvas, r: Rect, card: &Card) {
    let (id, close) = (CARD + 2 * card.key, CARD + 2 * card.key + 1);
    let hover = c.is_hover(id) || c.is_hover(close);
    c.hit(id, r);
    let back = if c.is_pressed(id) {
        SURFACE1
    } else if hover {
        SURFACE0
    } else {
        MANTLE
    };
    c.fill(r, RADIUS_SMALL, back);
    let mut inner = r.inset(CARD_PAD, CARD_PAD);
    let logo = Rect { h: LOGO, ..inner.take_left(LOGO) };
    if let Some(bitmap) = &card.logo {
        c.bitmap(bitmap, logo, 1.0);
    } else {
        c.fill(logo, RADIUS_SMALL, SURFACE1);
        match card.initial {
            Some(letter) => c.text(&letter.to_string(), logo, Style::new(15.0, SUBTEXT1).bold().center()),
            None => c.glyph('\u{f0f3}', logo, 14.0, SUBTEXT1),
        }
    }
    inner.take_left(CARD_PAD);
    if !card.attribution.is_empty() {
        let line = inner.take_bottom(ATTRIBUTION);
        c.text(&card.attribution, Rect { y: line.y + 2.0, ..line }, Style::new(11.0, OVERLAY1));
    }
    let top = Rect { h: TITLE_LINE, ..inner };
    // One line on its own looks better beside the middle of the logo than beside its top.
    let shift = if card.body.is_empty() { ((inner.h - title_height(card)) / 2.0).max(0.0).round() } else { 0.0 };
    if hover {
        let button = Rect::new(r.right() - 29.0, r.y + 6.0, 23.0, 22.0);
        c.hit(close, button);
        if c.is_hover(close) {
            c.fill(button, RADIUS_SMALL, SURFACE2);
        }
        c.glyph('\u{f00d}', button, 13.0, if c.is_hover(close) { RED } else { SUBTEXT0 });
    } else {
        c.text(&card.age, Rect { y: top.y + shift, ..top }, SMALL.right());
    }
    let title_width = inner.w - title_side(card);
    if card.body.is_empty() {
        c.paragraph(&card.title, Rect { y: inner.y + shift, w: title_width, ..inner }, TITLE, 3);
    } else {
        c.text(&card.title, Rect { w: title_width, ..top }, TITLE);
        c.paragraph(&card.body, Rect { y: top.bottom() + 1.0, ..inner }, BODY, 3);
    }
}
