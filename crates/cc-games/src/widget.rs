//! What a game's widget on the desktop looks like: playing and updating, without the setup. Plain data in, pixels out.

use crate::flow::{Doing, Flow};
use crate::text::{self, Card, Words};
use crate::view::{ACCOUNT_PLAY, ADD_ACCOUNT, AccountRow, CARD, CHECK_AGAIN, GROUP_PLAY, GroupPlay, GroupRow, SMALL};
use crate::view::{paint_card, scrollbar};
use cc_core::theme::{ACCENT, GREEN, MANTLE, PEACH, RED, SUBTEXT0, TEXT};
use cc_core::{Bitmap, Canvas, Color, GameAccount, GameGroup, Id, Look, Rect, Style, paragraph_height};
use std::time::Instant;

/// Opens the game's page in the overlay.
pub const SETUP: Id = 20;

pub const WIDTH: f32 = 340.0;
const PAD_X: f32 = 16.0;
const PAD_Y: f32 = 14.0;
const HEAD: f32 = 24.0;
const GAP: f32 = 8.0;
const ROW: f32 = 48.0;
/// More rows than this scroll. The half shows that there are more.
const MOST_ROWS: f32 = 6.5;
const CARD_PAD: f32 = 12.0;
const CARD_TITLE: f32 = 20.0;
const CARD_LINES: usize = 3;
const CARD_BUTTON: f32 = 32.0;
const EMPTY: f32 = 84.0;

#[derive(Clone, Debug, PartialEq)]
pub struct View {
    pub title: &'static str,
    /// At the top right.
    pub status: String,
    /// A click on the status checks the files.
    pub can_check: bool,
    pub card: Option<Card>,
    pub groups: Vec<GroupRow>,
    pub accounts: Vec<AccountRow>,
    pub can_play: bool,
    pub scroll: f32,
}

impl View {
    /// `accounts` and `groups` are those of this game.
    pub fn new(flow: &Flow, accounts: &[GameAccount], groups: &[GameGroup], words: Words, now: Instant) -> View {
        let account = |a: &GameAccount| {
            let doing = flow.doing(&a.name);
            let about = if doing == Doing::SignedOut { "Signed out".into() } else { text::character(a.slot, words) };
            AccountRow { name: a.name.clone(), about, doing }
        };
        let group = |g: &GameGroup| {
            let (play, playing) = GroupPlay::of(flow, g);
            GroupRow { name: g.name.clone(), about: text::group_in_short(g.accounts.len(), playing, words), play }
        };
        let (status, can_check) = text::brief(flow, now);
        View {
            title: words.game,
            status,
            can_check,
            card: text::card(flow),
            groups: groups.iter().map(group).collect(),
            accounts: accounts.iter().map(account).collect(),
            can_play: flow.can_play(),
            scroll: 0.0,
        }
    }

    fn rows(&self) -> usize {
        self.groups.len() + self.accounts.len()
    }

    /// How high the list is, with a gap above every row.
    fn content(&self) -> f32 {
        self.rows() as f32 * (GAP + ROW)
    }

    fn list(&self) -> f32 {
        if self.accounts.is_empty() { EMPTY } else { self.content().min(MOST_ROWS * (GAP + ROW)) }
    }

    pub fn max_scroll(&self) -> f32 {
        if self.accounts.is_empty() { 0.0 } else { self.content() - self.list() }
    }

    pub fn size(&self) -> (f32, f32) {
        let card = self.card.as_ref().map_or(0.0, |card| 10.0 + card_height(card));
        (WIDTH, (2.0 * PAD_Y + HEAD + card + self.list()).ceil())
    }
}

fn card_height(card: &Card) -> f32 {
    if card.bar.is_some() {
        return 76.0;
    }
    let text = paragraph_height(&card.detail, WIDTH - 2.0 * (PAD_X + CARD_PAD), &SMALL, CARD_LINES);
    let button = if card.button.is_some() { 10.0 + CARD_BUTTON } else { 0.0 };
    2.0 * CARD_PAD + CARD_TITLE + 3.0 + text + button
}

pub fn paint(view: &View, icon: Option<&Bitmap>, c: &Canvas) {
    let mut r = c.bounds().inset(PAD_X, PAD_Y);
    head(view, icon, r.take_top(HEAD), c);
    if let Some(card) = &view.card {
        r.take_top(10.0);
        paint_note(card, r.take_top(card_height(card)), c);
    }
    if view.accounts.is_empty() {
        r.take_top(GAP);
        c.text("Add an account to play", r.take_top(32.0), Style::new(13.0, SUBTEXT0));
        c.push(ADD_ACCOUNT, Rect { w: 150.0, h: 34.0, ..r }, '\u{f067}', "Add account", Look::Primary);
        return;
    }
    let scrolls = view.max_scroll() > 0.0;
    // One button stands out, and what the card asks for comes first.
    let mut primary = view.card.as_ref().is_none_or(|card| card.bar.is_some() || card.button.is_none());
    r.take_top(GAP);
    c.clipped(r, |c| {
        let mut row = Rect { y: r.y - view.scroll, h: ROW, w: r.w - if scrolls { 10.0 } else { 0.0 }, ..r };
        for (i, group) in view.groups.iter().enumerate() {
            let end = End::of_group(group.play, view.can_play);
            paint_row(c, row, '\u{f0c0}', &group.name, &group.about, GROUP_PLAY + i as Id, end, &mut primary);
            row.y += ROW + GAP;
        }
        for (i, account) in view.accounts.iter().enumerate() {
            let end = End::of_account(account.doing, view.can_play);
            paint_row(c, row, '\u{f007}', &account.name, &account.about, ACCOUNT_PLAY + i as Id, end, &mut primary);
            row.y += ROW + GAP;
        }
    });
    scrollbar(c, r, view.content() - GAP, view.scroll);
}

fn head(view: &View, icon: Option<&Bitmap>, mut r: Rect, c: &Canvas) {
    let place = r.take_left(22.0);
    match icon {
        Some(icon) => c.bitmap(icon, place.center(22.0, 22.0), 1.0),
        None => c.glyph('\u{f11b}', place, 17.0, PEACH),
    }
    r.take_left(8.0);
    let setup = r.take_right(HEAD);
    c.button(SETUP, setup);
    c.glyph('\u{f013}', setup, 13.0, if c.is_hover(SETUP) { TEXT } else { SUBTEXT0 });
    r.take_right(8.0);
    let status = if view.can_check && c.is_hover(CHECK_AGAIN) { text::CHECK } else { &view.status };
    if !status.is_empty() {
        let side = r.take_right(c.measure(status, &SMALL) + 8.0);
        match view.can_check {
            true => c.link(CHECK_AGAIN, side, status),
            false => c.text(status, side, SMALL.right()),
        }
        r.take_right(8.0);
    }
    c.text(view.title, r, Style::new(14.0, TEXT).bold());
}

/// Like the card on the page, but with the button below the text.
fn paint_note(card: &Card, r: Rect, c: &Canvas) {
    if card.bar.is_some() {
        return paint_card(card, r, c);
    }
    c.fill(r, 8.0, MANTLE);
    let mut r = r.inset(CARD_PAD, CARD_PAD);
    let title = Style::new(13.5, if card.bad { RED } else { TEXT }).bold();
    c.text(&card.title, r.take_top(CARD_TITLE), title);
    r.take_top(3.0);
    if let Some(b) = card.button {
        let place = r.take_bottom(CARD_BUTTON);
        let w = c.measure(b.word, &Style::new(13.0, TEXT).bold()) + 44.0;
        c.push(CARD, Rect { w, ..place }, b.glyph, b.word, if b.on { Look::Primary } else { Look::Off });
    }
    c.paragraph(&card.detail, r, SMALL, CARD_LINES);
}

/// What is at the right end of a row.
#[derive(Clone, Copy)]
enum End {
    Play,
    /// There is a Play button, but not for now.
    NoPlay,
    /// A word, and what a click does instead of it.
    Says(&'static str, Color, Option<(char, &'static str)>),
    SignIn,
}

impl End {
    fn of_account(doing: Doing, can_play: bool) -> End {
        match doing {
            Doing::Nothing if can_play => End::Play,
            Doing::Nothing => End::NoPlay,
            Doing::SignedOut => End::SignIn,
            Doing::Waiting => End::WAITING,
            Doing::Starting => End::STARTING,
            Doing::Playing => End::Says("Playing", GREEN, Some(('\u{f2d0}', "Show"))),
        }
    }

    fn of_group(play: GroupPlay, can_play: bool) -> End {
        match play {
            GroupPlay::Play if can_play => End::Play,
            GroupPlay::Play | GroupPlay::Nobody => End::NoPlay,
            GroupPlay::Waiting => End::WAITING,
            GroupPlay::Starting => End::STARTING,
            GroupPlay::Playing => End::Says("Playing", GREEN, None),
        }
    }

    const WAITING: End = End::Says("Waiting", ACCENT, Some(('\u{f00d}', "Cancel")));
    const STARTING: End = End::Says("Starting", ACCENT, None);
}

fn paint_row(c: &Canvas, r: Rect, glyph: char, name: &str, about: &str, id: Id, end: End, primary: &mut bool) {
    c.fill(r, 8.0, MANTLE);
    let mut r = r.inset(12.0, 6.0);
    c.glyph(glyph, r.take_left(18.0), 14.0, SUBTEXT0);
    r.take_left(10.0);
    let mut side = r.take_right(88.0).center(88.0, 28.0);
    r.take_right(8.0);
    let narrow = Rect { x: side.right() - 76.0, w: 76.0, ..side };
    match end {
        End::Play => {
            let look = if std::mem::take(primary) { Look::Primary } else { Look::Plain };
            c.push(id, narrow, '\u{f04b}', "Play", look);
        }
        End::NoPlay => c.push(id, narrow, '\u{f04b}', "Play", Look::Off),
        End::SignIn => c.push(id, side, '\u{f084}', "Sign in", Look::Plain),
        End::Says(_, _, Some((glyph, word))) if c.is_hover(id) => c.push(id, side, glyph, word, Look::Plain),
        End::Says(word, color, click) => {
            if click.is_some() {
                c.hit(id, side);
            }
            let style = Style::new(12.0, color).right();
            c.text(word, side, style);
            side.take_right(c.measure(word, &style) + 7.0);
            c.fill(side.take_right(7.0).center(7.0, 7.0), 3.5, color);
        }
    }
    c.text(name, r.take_top(19.0), Style::new(13.5, TEXT));
    let signed_out = matches!(end, End::SignIn);
    c.text(about, r, if signed_out { SMALL.color(PEACH) } else { SMALL });
}

#[cfg(test)]
#[path = "widget_tests.rs"]
mod tests;
