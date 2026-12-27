//! The conversation with one friend, in a panel. Plain data in, pixels out.

use crate::{friends, initial};
use cc_core::theme::*;
use cc_core::{Canvas, Id, Rect, Style, TextField, measure, paragraph_height};
use cc_discord::{Chat, Friend, Said};

pub const SIZE: (f32, f32) = (crate::WIDTH, 460.0);
pub const FIELD: Id = 1;
pub const LIST: Id = 2;
pub const CLOSE: Id = 3;

const PAD: f32 = 14.0;
const TEXT_STYLE: Style = Style::new(13.0, TEXT);
const SMALL: Style = Style::new(11.0, OVERLAY1);
/// Discord allows 2000 characters, which is about this many lines.
const LINES: usize = 80;
const BUBBLE: f32 = 250.0;
const IN: (f32, f32) = (11.0, 7.0);

pub struct View<'a> {
    pub friend: &'a Friend,
    pub chat: &'a Chat,
    pub field: &'a TextField,
    /// How far up it is scrolled.
    pub scroll: f32,
}

/// Where the messages are.
fn list() -> Rect {
    let mut r = Rect::new(0.0, 0.0, SIZE.0, SIZE.1).inset(PAD, PAD);
    r.take_top(40.0);
    r.take_bottom(40.0 + 24.0);
    r
}

fn height(said: &Said) -> f32 {
    2.0 * IN.1 + paragraph_height(&said.text, BUBBLE - 2.0 * IN.0, &TEXT_STYLE, LINES) + 18.0
}

pub fn max_scroll(chat: &Chat) -> f32 {
    (chat.said.iter().map(height).sum::<f32>() - list().h).max(0.0)
}

pub fn paint(view: &View, c: &Canvas) {
    c.panel();
    let mut r = c.bounds().inset(PAD, PAD);
    let mut top = r.take_top(32.0);
    let place = top.take_left(28.0).center(28.0, 28.0);
    initial(&view.friend.name, place, c);
    friends::dot(view.friend.status, place, BASE, c);
    top.take_left(10.0);
    let close = top.take_right(28.0).center(28.0, 28.0);
    c.button(CLOSE, close);
    c.glyph('\u{f00d}', close, 13.0, SUBTEXT0);
    top.take_right(6.0);
    c.text(friends::word(view.friend.status), top.take_right(56.0), SMALL.right());
    c.text(&view.friend.name, top, Style::new(15.0, TEXT).bold());

    let mut below = r.take_bottom(24.0);
    below.take_top(6.0);
    match &view.chat.error {
        Some(error) => c.text(error, below, SMALL.color(RED)),
        None if view.chat.sending => c.text("Sending…", below, SMALL),
        None => c.text("Also in your messages on Discord. Enter sends", below, SMALL),
    }
    c.entry(FIELD, r.take_bottom(40.0), view.field, "Write a message", true);

    let area = list();
    c.hit(LIST, area);
    if view.chat.said.is_empty() {
        let words = if view.chat.loading { "Loading…" } else { "No messages here yet. Older ones are in Discord" };
        return c.text(words, area, SMALL.center());
    }
    let content: f32 = view.chat.said.iter().map(height).sum();
    c.clipped(area, |c| {
        // The newest is at the bottom, next to the field.
        let mut y = area.bottom() - content + view.scroll;
        if content < area.h {
            y = area.bottom() - content;
        }
        for said in &view.chat.said {
            let h = height(said);
            if y + h > area.y && y < area.bottom() {
                bubble(said, Rect::new(area.x, y, area.w, h), c);
            }
            y += h;
        }
    });
}

fn bubble(said: &Said, r: Rect, c: &Canvas) {
    let widest = said.text.lines().map(|line| measure(line, &TEXT_STYLE)).fold(0.0, f32::max);
    let w = (widest.ceil() + 2.0 + 2.0 * IN.0).min(BUBBLE);
    let x = if said.mine { r.right() - w } else { r.x };
    let place = Rect::new(x, r.y, w, r.h - 18.0);
    let (back, front) = if said.mine { (ACCENT, CRUST) } else { (SURFACE0, TEXT) };
    c.fill(place, 12.0, back);
    c.paragraph(&said.text, place.inset(IN.0, IN.1), TEXT_STYLE.color(front), LINES);
    let at = Rect::new(r.x + 2.0, place.bottom(), r.w - 4.0, 15.0);
    c.text(&said.at, at, if said.mine { SMALL.right() } else { SMALL });
}

#[cfg(test)]
mod tests {
    use super::*;
    use cc_core::shot::render;
    use cc_discord::Status;

    #[test]
    fn long_conversations_scroll_and_stay_inside() {
        let _ = unsafe { windows::Win32::System::Com::CoInitializeEx(None, Default::default()) };
        let friend = Friend { id: "1".into(), name: "A".into(), status: Status::Online, unread: 0 };
        let said = |n: usize| Said {
            id: n.to_string(),
            mine: n.is_multiple_of(2),
            text: "word ".repeat(n * 9),
            at: "1".into(),
        };
        let chat = |count| Chat {
            with: "1".into(),
            said: (1..=count).map(said).collect(),
            loading: false,
            sending: false,
            error: None,
        };
        assert_eq!(max_scroll(&chat(1)), 0.0);
        assert!(max_scroll(&chat(20)) > 1000.0);
        for scroll in [0.0, max_scroll(&chat(20))] {
            let view = View { friend: &friend, chat: &chat(20), field: &TextField::default(), scroll };
            let areas = render(SIZE.0, SIZE.1, 1.0, None, |c| paint(&view, c)).unwrap().1;
            assert_eq!(areas.iter().map(|area| area.0).collect::<Vec<_>>(), [CLOSE, FIELD, LIST]);
        }
    }
}
