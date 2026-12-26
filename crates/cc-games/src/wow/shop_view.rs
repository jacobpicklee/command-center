//! What the page with the addons looks like. Plain data in, pixels out. Positions are those of the whole overlay,
//! inside `Page::AREA`.

use super::addons::{Addons, Busy, Is};
use crate::text::{Card, CardButton, Press, count};
use crate::view::{HEAD, NAME, SMALL, paint_card, scrollbar};
use cc_core::theme::{ACCENT, OVERLAY1, PEACH, RADIUS_SMALL, RED, SUBTEXT0, SURFACE0, TEXT};
use cc_core::{Canvas, Color, Id, Look, Page, Rect, Style, TextField};
use cc_play::addons::State;
use cc_play::wow::Wow;

/// Of a game's tab, plus its number.
pub const GAME: Id = 20;
pub const KEY: Id = 30;
pub const SAVE_KEY: Id = 31;
pub const KEY_SITE: Id = 32;
pub const CHANGE_KEY: Id = 33;
pub const SEARCH: Id = 34;
pub const CHECK: Id = 35;
pub const UPDATE_ALL: Id = 36;
/// Of a row, plus its number.
pub const DO: Id = 0x1_0000;
pub const REMOVE: Id = 0x2_0000;
pub const END: Id = 0x3_0000;

const ROW: f32 = 46.0;

#[derive(Clone, Debug, Default)]
pub struct View {
    pub games: Vec<&'static str>,
    pub game: usize,
    pub status: String,
    pub key: Option<Key>,
    pub search: TextField,
    pub card: Option<Card>,
    pub head: String,
    pub rows: Vec<Row>,
    /// Instead of rows.
    pub empty: String,
    pub foot: String,
    pub updates: usize,
    /// Nothing else goes on.
    pub free: bool,
    pub scroll: f32,
}

/// The key has to be typed first.
#[derive(Clone, Debug, Default)]
pub struct Key {
    pub field: TextField,
    pub error: String,
    pub busy: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub id: u32,
    pub name: String,
    pub about: String,
    pub color: Color,
    pub offers: Option<Offers>,
    pub installed: bool,
    /// "Remove" was pressed once.
    pub sure: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Offers {
    Install,
    Update,
    /// Opens this address.
    Page(String),
}

/// What the user has typed and chosen.
pub struct Typed<'a> {
    pub game: usize,
    pub key: &'a TextField,
    pub search: &'a TextField,
    /// The addon that "Remove" was pressed for.
    pub sure: Option<u32>,
}

impl View {
    /// `plays` is the game that runs. Its addons have to stay as they are.
    pub fn new(addons: &Addons, games: &[Wow], plays: Option<Wow>, typed: Typed) -> View {
        let names = games.iter().map(|w| w.name()).collect();
        let Some(&wow) = games.get(typed.game) else { return View::default() };
        let mut view = View { games: names, game: typed.game, search: typed.search.clone(), ..View::default() };
        if addons.key() == Some(false) {
            view.status = "Addons from CurseForge".into();
            view.key = Some(Key {
                field: typed.key.clone(),
                error: addons.key_error().unwrap_or_default().into(),
                busy: addons.busy().is_some(),
            });
            return view;
        }
        let updates = addons.outdated(wow).len();
        let locked = plays == Some(wow);
        view.free = addons.busy().is_none();
        view.updates = if locked { 0 } else { updates };
        view.status = match addons.addons(wow).len() {
            0 => "No addons".into(),
            n if updates > 0 => format!("{}, {}", count(n, "addon"), count(updates, "update")),
            n => count(n, "addon"),
        };
        view.card = card(addons);
        view.foot = match () {
            _ if locked => format!("Close {} to change its addons", wow.name()),
            _ if addons.busy() == Some(&Busy::Checking) => "Asking CurseForge".into(),
            _ if !addons.is_checked(wow) => "Not checked for updates yet".into(),
            _ if updates == 0 => "Everything is up to date".into(),
            _ => String::new(),
        };
        let can = view.free && !locked;
        let wanted = typed.search.text().trim().to_lowercase();
        if let Some((text, hits)) = addons.found(wow) {
            view.head = format!("On CurseForge: {text}");
            view.empty = format!("CurseForge has nothing like that for {}.", wow.name());
            view.rows = hits
                .iter()
                .map(|hit| {
                    let installed = addons.addons(wow).iter().any(|a| a.id == hit.id);
                    let busy = addons.busy() == Some(&Busy::Planning(hit.id));
                    Row {
                        id: hit.id,
                        name: hit.name.clone(),
                        about: match () {
                            _ if busy => "Looking what it needs".into(),
                            _ if installed => "Installed".into(),
                            _ => hit.about.clone(),
                        },
                        color: OVERLAY1,
                        offers: (can && !installed).then_some(Offers::Install),
                        installed: false,
                        sure: false,
                    }
                })
                .collect();
            return view;
        }
        view.head = "Installed".into();
        view.empty = match wanted.as_str() {
            "" => "Search for an addon above to install it.".into(),
            _ => "None of yours. Press Enter to search CurseForge.".into(),
        };
        let fits = |name: &str| wanted.is_empty() || name.to_lowercase().contains(&wanted);
        view.rows = addons
            .addons(wow)
            .iter()
            .filter(|a| fits(&a.name))
            .map(|a| {
                let (mut about, mut color, offers) = match &a.is {
                    Is::Unknown => (String::new(), OVERLAY1, None),
                    Is::Known(State::Current) => ("Up to date".into(), OVERLAY1, None),
                    Is::Known(State::Outdated(to)) => (format!("New: {to}"), ACCENT, Some(Offers::Update)),
                    Is::Known(State::ByHand(page)) => {
                        let text = "New, but its author only allows downloads on the website";
                        (text.into(), PEACH, page.clone().map(Offers::Page))
                    }
                    Is::Known(State::Gone) => ("No longer on CurseForge for this game".into(), PEACH, None),
                    Is::Failed(why) => (why.clone(), RED, Some(Offers::Update)),
                };
                if !a.missing.is_empty() {
                    (about, color) = (format!("Needs {}", a.missing.join(", ")), PEACH);
                }
                let opens = matches!(offers, Some(Offers::Page(_)));
                Row {
                    id: a.id,
                    name: a.name.clone(),
                    about,
                    color,
                    offers: offers.filter(|_| can || opens),
                    installed: can,
                    sure: typed.sure == Some(a.id),
                }
            })
            .collect();
        view
    }
}

fn card(addons: &Addons) -> Option<Card> {
    let button = |glyph, word| Some(CardButton { press: Press::Dismiss, glyph, word, on: true });
    if let Some((name, now, of)) = addons.now() {
        let stopping = matches!(addons.busy(), Some(Busy::Updating { stopping: true, .. }));
        return Some(Card {
            title: if of == 1 { format!("Installing {name}") } else { format!("Updating {name}") },
            side: format!("{now} of {of}"),
            bar: Some((now - 1) as f32 / of as f32),
            button: button('\u{f00d}', "Cancel").filter(|_| !stopping),
            ..Card::default()
        });
    }
    if let Some(offer) = addons.offer() {
        return Some(Card {
            title: format!("{} needs more", offer.name),
            detail: format!("It does not work without {}.", offer.plan.needs.join(", ")),
            button: button('\u{f019}', "Install all"),
            ..Card::default()
        });
    }
    addons.trouble().map(|why| Card {
        title: "That did not work".into(),
        detail: why.into(),
        button: button('\u{f00c}', "OK"),
        bad: true,
        ..Card::default()
    })
}

struct Room {
    top: Rect,
    search: Rect,
    card: Rect,
    list: Rect,
    foot: Rect,
}

impl Room {
    fn of(view: &View) -> Room {
        let mut r = Page::AREA;
        let top = r.take_top(56.0);
        let foot = r.take_bottom(44.0);
        r.take_top(12.0);
        let search = r.take_top(40.0);
        r.take_top(10.0);
        let card = r.take_top(view.card.as_ref().map_or(0.0, |card| crate::view::card_height(card, r.w)));
        if view.card.is_some() {
            r.take_top(10.0);
        }
        r.take_bottom(4.0);
        Room { top, search, card, list: r, foot }
    }
}

fn content(view: &View) -> f32 {
    32.0 + view.rows.len().max(1) as f32 * ROW
}

pub fn max_scroll(view: &View) -> f32 {
    if view.key.is_some() { 0.0 } else { (content(view) - Room::of(view).list.h).max(0.0).ceil() }
}

pub fn paint(view: &View, c: &Canvas) {
    let room = Room::of(view);
    let mut top = room.top;
    if view.games.len() > 1 && view.key.is_none() {
        c.tabs(GAME, top.take_right(200.0).center(200.0, 34.0), &view.games, view.game);
    }
    c.text("World of Warcraft", top.take_top(34.0), Style::new(19.0, TEXT).bold());
    c.text(&view.status, top.take_top(22.0), Style::new(12.0, OVERLAY1));
    if let Some(key) = &view.key {
        return paint_key(key, c);
    }
    c.entry(SEARCH, room.search, &view.search, "Filter, or press Enter to search CurseForge", true);
    if let Some(card) = &view.card {
        paint_card(card, room.card, c);
    }
    let scrolls = content(view) > room.list.h;
    let list = Rect { y: room.list.y - view.scroll, w: room.list.w - if scrolls { 12.0 } else { 0.0 }, ..room.list };
    c.clipped(room.list, |c| paint_list(view, list, c));
    scrollbar(c, room.list, content(view), view.scroll);

    let mut foot = room.foot;
    c.fill(foot.take_top(1.0), 0.0, SURFACE0);
    foot.take_top(9.0);
    if view.updates > 0 {
        let text = if view.updates == 1 { "Update 1".into() } else { format!("Update all {}", view.updates) };
        let look = if view.free { Look::Primary } else { Look::Off };
        c.push(UPDATE_ALL, foot.take_left(140.0), '\u{f019}', &text, look);
        foot.take_left(14.0);
    }
    c.link(CHANGE_KEY, foot.take_right(80.0), "Change key");
    if view.free {
        c.link(CHECK, foot.take_right(110.0), "Check for updates");
    }
    c.text(&view.foot, foot, SMALL);
}

fn paint_list(view: &View, mut r: Rect, c: &Canvas) {
    let mut next = |h: f32| {
        let part = Rect { h, ..r };
        r.y += h;
        part
    };
    c.text(&view.head, next(32.0), HEAD);
    if view.rows.is_empty() {
        c.text(&view.empty, next(ROW), Style::new(13.0, SUBTEXT0));
    }
    for (i, row) in view.rows.iter().enumerate() {
        paint_row(row, i as Id, next(ROW), c);
    }
}

fn paint_row(row: &Row, i: Id, full: Rect, c: &Canvas) {
    let over = c.is_hover(DO + i) || c.is_hover(REMOVE + i);
    if over {
        c.fill(full, RADIUS_SMALL, SURFACE0);
    }
    let mut r = full.inset(12.0, 5.0);
    if row.installed {
        let width = if row.sure { 110.0 } else { 26.0 };
        let place = r.take_right(width);
        c.hit(REMOVE + i, place);
        let color = if c.is_hover(REMOVE + i) || row.sure { RED } else { SUBTEXT0 };
        if row.sure {
            c.text("Click to remove", place, Style::new(12.0, color).bold().right());
        } else {
            c.glyph('\u{f014}', place, 13.0, color);
        }
        r.take_right(10.0);
    }
    if let Some(offers) = &row.offers {
        let (glyph, word) = match offers {
            Offers::Install => ('\u{f019}', "Install"),
            Offers::Update => ('\u{f019}', "Update"),
            Offers::Page(_) => ('\u{f08e}', "Website"),
        };
        c.push(DO + i, r.take_right(100.0).center(100.0, 28.0), glyph, word, Look::Plain);
        r.take_right(12.0);
    }
    if row.about.is_empty() {
        return c.text(&row.name, r, NAME);
    }
    c.text(&row.name, r.take_top(20.0), NAME);
    c.text(&row.about, r, SMALL.color(row.color));
}

fn paint_key(key: &Key, c: &Canvas) {
    let mut r = Page::AREA;
    r.take_top(72.0);
    let about = "Updating and installing addons needs a key of your own from CurseForge. It is free. Windows Credential \
                 Manager keeps it, and only CurseForge gets to see it.";
    let height = c.paragraph(about, r, Style::new(13.0, SUBTEXT0), 3);
    r.take_top(height + 14.0);
    c.text("Key", r.take_top(24.0), Style::new(12.0, SUBTEXT0));
    c.entry(KEY, r.take_top(40.0).take_left(460.0), &key.field, "", !key.busy);
    r.take_top(8.0);
    if !key.error.is_empty() {
        let height = c.paragraph(&key.error, r, Style::new(12.0, RED), 3);
        r.take_top(height);
    }
    r.take_top(10.0);
    let mut line = r.take_top(36.0);
    let (glyph, word, look) =
        if key.busy { ('\u{f017}', "One moment", Look::Off) } else { ('\u{f00c}', "Save", Look::Primary) };
    c.push(SAVE_KEY, line.take_left(120.0), glyph, word, look);
    line.take_left(10.0);
    c.push(KEY_SITE, line.take_left(160.0), '\u{f08e}', "Where to get one", Look::Plain);
}
