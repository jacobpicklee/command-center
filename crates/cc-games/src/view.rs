//! What a game's page looks like. Plain data in, pixels out. Positions are those of the whole overlay, inside
//! `Page::AREA`.

use crate::flow::{Doing, Flow};
use crate::form::Form;
use crate::sheet;
use crate::text::{self, Card, Words};
use cc_core::theme::{
    ACCENT, GREEN, MANTLE, OVERLAY1, PEACH, RADIUS_SMALL, RED, SUBTEXT0, SURFACE0, SURFACE1, SURFACE2, TEXT,
};
use cc_core::{Bitmap, Canvas, GameAccount, Id, Look, Page, Rect, Style, paragraph_height};
use std::time::Instant;

pub const MORE: Id = 1;
/// The button on the card.
pub const CARD: Id = 2;
pub const ADD_ACCOUNT: Id = 3;
pub const CHECK_AGAIN: Id = 4;
pub const BACK: Id = 10;
pub const SAVE: Id = 11;
pub const REMOVE: Id = 12;
pub const CHECK_ALL: Id = 13;
pub const OPEN_FOLDER: Id = 14;
/// Of a form, plus its number there.
pub const FIELD: Id = 0x100;
pub const SLOT: Id = 0x200;
/// Of a row, plus its number.
pub const ACCOUNT: Id = 0x1_0000;
pub const ACCOUNT_PLAY: Id = 0x2_0000;
/// One past the last of them.
pub const END: Id = 0x3_0000;

/// One notch of the wheel.
pub const WHEEL: f32 = 60.0;

pub const SMALL: Style = Style::new(11.5, OVERLAY1);
pub const NAME: Style = Style::new(14.0, TEXT);
pub const HEAD: Style = Style::new(12.0, ACCENT).bold();

const ROW: f32 = 46.0;

#[derive(Clone)]
pub struct View {
    pub words: Words,
    pub body: Body,
}

#[derive(Clone)]
pub enum Body {
    Main(Box<Main>),
    /// `locked` means that what is edited is in use right now.
    Form {
        form: Box<Form>,
        locked: bool,
    },
    More(More),
}

/// The small page behind "...".
#[derive(Clone, Debug, Default)]
pub struct More {
    pub folder: String,
    pub installed: bool,
    pub can_check: bool,
}

#[derive(Clone, Default)]
pub struct Main {
    /// Only while the page is open.
    pub icon: Option<Bitmap>,
    pub status: String,
    pub closed: Option<String>,
    pub notice: Option<String>,
    pub card: Option<Card>,
    pub accounts: Vec<AccountRow>,
    pub can_play: bool,
    pub updating: bool,
    pub foot: String,
    pub check_again: bool,
    pub scroll: f32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AccountRow {
    pub name: String,
    pub doing: Doing,
}

impl AccountRow {
    pub fn new(flow: &Flow, account: &GameAccount) -> AccountRow {
        AccountRow { name: account.name.clone(), doing: flow.doing(&account.name) }
    }
}

impl Main {
    /// `accounts` are those of this game.
    pub fn new(flow: &Flow, accounts: &[GameAccount], words: Words, now: Instant) -> Main {
        let (closed, notice) = text::news(flow);
        let (foot, check_again) = text::foot(flow, now);
        Main {
            icon: None,
            status: text::status(flow, words),
            closed,
            notice,
            card: text::card(flow),
            accounts: accounts.iter().map(|a| AccountRow::new(flow, a)).collect(),
            can_play: flow.can_play(),
            updating: flow.is_updating(),
            foot,
            check_again: check_again && !accounts.is_empty(),
            scroll: 0.0,
        }
    }
}

/// How far the page scrolls at most.
pub fn max_scroll(view: &View) -> f32 {
    match &view.body {
        Body::Main(main) => {
            let room = Room::of(main);
            (content(main) - room.list.h).max(0.0).ceil()
        }
        Body::Form { .. } | Body::More(_) => 0.0,
    }
}

pub fn paint(view: &View, c: &Canvas) {
    match &view.body {
        Body::Main(main) => paint_main(main, view.words, c),
        Body::Form { form, locked } => sheet::paint_form(form, *locked, view.words, c),
        Body::More(more) => sheet::paint_more(more, view.words, c),
    }
}

/// Where the parts of the page are.
struct Room {
    top: Rect,
    closed: Rect,
    notice: Rect,
    card: Rect,
    list: Rect,
    foot: Rect,
}

const DETAIL_LINES: usize = 3;
const NEWS_LINES: usize = 2;
const CLOSED: Style = Style::new(12.0, PEACH);

impl Room {
    fn of(main: &Main) -> Room {
        let mut r = Page::AREA;
        let top = r.take_top(56.0);
        let foot = r.take_bottom(33.0);
        let mut line = |text: &Option<String>, style: Style| match text {
            Some(text) => {
                r.take_top(6.0);
                r.take_top(paragraph_height(text, r.w, &style, NEWS_LINES))
            }
            None => Rect { h: 0.0, ..r },
        };
        let closed = line(&main.closed, CLOSED);
        let notice = line(&main.notice, SMALL);
        r.take_top(14.0);
        let card = r.take_top(main.card.as_ref().map_or(0.0, |card| card_height(card, r.w)));
        if main.card.is_some() {
            r.take_top(10.0);
        }
        r.take_bottom(4.0);
        Room { top, closed, notice, card, list: r, foot }
    }
}

fn detail_width(card: &Card, w: f32) -> f32 {
    w - 32.0 - if card.button.is_some() { 142.0 } else { 0.0 }
}

pub fn card_height(card: &Card, w: f32) -> f32 {
    match card.bar {
        Some(_) => 76.0,
        None => 48.0 + paragraph_height(&card.detail, detail_width(card, w), &SMALL, DETAIL_LINES),
    }
}

/// How high the list is.
fn content(main: &Main) -> f32 {
    32.0 + if main.accounts.is_empty() { 120.0 } else { main.accounts.len() as f32 * ROW }
}

fn paint_main(main: &Main, words: Words, c: &Canvas) {
    let room = Room::of(main);
    let mut top = room.top;
    let icon = top.take_left(52.0).center(52.0, 52.0);
    if let Some(bitmap) = &main.icon {
        c.bitmap(bitmap, icon, 1.0);
    }
    top.take_left(14.0);
    let more = top.take_right(36.0).center(36.0, 36.0);
    c.hit(MORE, more);
    c.fill(more, RADIUS_SMALL, if c.is_hover(MORE) { SURFACE1 } else { SURFACE0 });
    c.glyph('\u{f141}', more, 14.0, SUBTEXT0);
    top.take_right(8.0);
    let mut title = top.inset(0.0, 4.0);
    c.text(words.game, title.take_top(28.0), Style::new(19.0, TEXT).bold());
    c.text(&main.status, title.take_top(20.0), Style::new(12.0, OVERLAY1));

    if let Some(closed) = &main.closed {
        c.paragraph(closed, room.closed, CLOSED, NEWS_LINES);
    }
    if let Some(notice) = &main.notice {
        c.paragraph(notice, room.notice, SMALL, NEWS_LINES);
    }
    if let Some(card) = &main.card {
        paint_card(card, room.card, c);
    }
    let scrolls = content(main) > room.list.h;
    let list = Rect { y: room.list.y - main.scroll, w: room.list.w - if scrolls { 12.0 } else { 0.0 }, ..room.list };
    c.clipped(room.list, |c| paint_list(main, list, words, c));
    scrollbar(c, room.list, content(main), main.scroll);

    let mut foot = room.foot;
    c.fill(foot.take_top(1.0), 0.0, SURFACE0);
    let foot = Rect { y: foot.bottom() - 26.0, h: 26.0, ..foot };
    c.text(&main.foot, foot, SMALL);
    if main.check_again {
        c.link(CHECK_AGAIN, foot, "Check again");
    }
}

pub fn paint_card(card: &Card, r: Rect, c: &Canvas) {
    c.fill(r, 8.0, MANTLE);
    let title = Style::new(13.5, if card.bad { RED } else { TEXT });
    let mut inner = r.inset(16.0, 12.0);
    let Some(bar) = card.bar else {
        let mut text = Rect { w: detail_width(card, r.w), ..inner };
        c.text(&card.title, text.take_top(20.0), title.bold());
        text.take_top(3.0);
        c.paragraph(&card.detail, Rect { h: 100.0, ..text }, SMALL, DETAIL_LINES);
        if let Some(b) = card.button {
            let w = c.measure(b.word, &Style::new(13.0, TEXT).bold()) + 44.0;
            let side = inner.take_right(130.0);
            let place = Rect { x: side.right() - w, w, ..side.center(side.w, 34.0) };
            c.push(CARD, place, b.glyph, b.word, if b.on { Look::Primary } else { Look::Off });
        }
        return;
    };
    let mut line = inner.take_top(24.0);
    if let Some(b) = card.button {
        c.link(CARD, line.take_right(60.0), b.word);
    }
    c.text(&card.title, line, title);
    inner.take_top(4.0);
    c.progress(inner.take_top(6.0), bar);
    let line = inner.take_top(22.0);
    c.text(&card.detail, line, SMALL);
    c.text(&card.side, line, SMALL.right());
}

fn paint_list(main: &Main, mut r: Rect, words: Words, c: &Canvas) {
    let head = r_take(&mut r, 32.0);
    c.text("Accounts", head, HEAD);
    c.link(ADD_ACCOUNT, head, "+ Add account");
    if main.accounts.is_empty() {
        let text = format!("Add an account to install {}, keep it up to date and play.", words.game);
        c.paragraph(&text, r_take(&mut r, 40.0).inset(0.0, 8.0), Style::new(13.0, SUBTEXT0), 2);
    }
    for (i, account) in main.accounts.iter().enumerate() {
        paint_account(account, i as Id, r_take(&mut r, ROW), main, c);
    }
}

/// Like `take_top`, but the list goes on below what is visible.
fn r_take(r: &mut Rect, h: f32) -> Rect {
    let part = Rect { h, ..*r };
    r.y += h;
    part
}

fn paint_account(account: &AccountRow, i: Id, full: Rect, main: &Main, c: &Canvas) {
    let (edit, play) = (ACCOUNT + i, ACCOUNT_PLAY + i);
    let mut row = full.inset(16.0, 0.0);
    c.hit(edit, full);
    let mut end = row.take_right(84.0);
    let button = Rect::new(end.x, full.y, full.right() - end.x, full.h);
    let over = c.is_hover(play);
    if over || c.is_hover(edit) {
        c.fill(full, RADIUS_SMALL, SURFACE0);
    }
    let word = |text: &str| {
        c.hit(play, button);
        c.text(text, end, Style::new(12.5, if over { ACCENT } else { TEXT }).right());
    };
    match account.doing {
        Doing::Playing => word("Show"),
        Doing::SignedOut => word("Sign in"),
        Doing::Waiting if over => word("Cancel"),
        Doing::Waiting => {
            c.hit(play, button);
            c.glyph('\u{f017}', end.take_right(14.0), 13.0, SUBTEXT0);
        }
        Doing::Starting => c.glyph('\u{f017}', end.take_right(14.0), 13.0, SURFACE2),
        Doing::Nothing => {
            if main.can_play {
                c.hit(play, button);
            }
            let color = match () {
                _ if over => ACCENT,
                _ if main.can_play && !main.updating => SUBTEXT0,
                _ => SURFACE2,
            };
            c.glyph('\u{f04b}', end.take_right(14.0), 13.0, color);
        }
    }
    let dot = match account.doing {
        Doing::Playing => GREEN,
        Doing::Starting | Doing::Waiting => ACCENT,
        Doing::SignedOut => PEACH,
        Doing::Nothing if c.is_hover(edit) || over => SURFACE2,
        Doing::Nothing => SURFACE1,
    };
    c.fill(row.take_left(20.0).center(8.0, 8.0), 4.0, dot);
    row.take_left(6.0);
    c.text(&account.name, row.take_left(200.0), NAME);
    row.take_left(8.0);
    c.text(
        text::account(account.doing),
        row,
        if account.doing == Doing::SignedOut { SMALL.color(PEACH) } else { SMALL },
    );
}

/// A thin line at the right edge, only if there is more than fits.
pub fn scrollbar(c: &Canvas, list: Rect, content: f32, scroll: f32) {
    if content <= list.h {
        return;
    }
    let h = (list.h * list.h / content).max(24.0);
    let y = list.y + (list.h - h) * (scroll / (content - list.h)).clamp(0.0, 1.0);
    c.fill(Rect::new(list.right() - 3.0, y, 3.0, h), 1.5, SURFACE2);
}

#[cfg(test)]
#[path = "view_tests.rs"]
mod tests;
