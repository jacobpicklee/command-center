//! Friends and who of them is there. Plain data in, pixels out.

use crate::{HEAD, Hint, PAD_X, PAD_Y, WIDTH, head, initial, nothing};
use cc_core::theme::*;
use cc_core::{Canvas, Id, Rect, Style};
use cc_discord::{Friend, Friends, Link, State, Status};

/// Shows or hides those who are not there.
pub const OFFLINE: Id = 10;
/// The first row. A click opens the conversation.
pub const FRIEND: Id = 100;

/// More rows than this scroll.
const MOST: usize = 5;
const ROW: f32 = 34.0;
const LINE: f32 = 26.0;
const OUT: f32 = 8.0;
const GAP: f32 = 4.0;
/// The same whatever it shows, so that nothing on the desktop moves.
pub const SIZE: (f32, f32) = (WIDTH, 2.0 * PAD_Y + HEAD + GAP + MOST as f32 * ROW + LINE);

#[derive(Clone, Debug, PartialEq)]
pub struct View {
    pub friends: Vec<Friend>,
    pub there: usize,
    pub offline: usize,
    pub open: bool,
    /// The first row to show.
    pub top: usize,
    pub hint: Option<Hint>,
}

impl View {
    /// `open`: with those who are not there.
    pub fn new(state: &State, open: bool, top: usize) -> View {
        let friends = if let Friends::On(friends) = &state.friends { &friends[..] } else { &[] };
        let there = friends.iter().filter(|friend| friend.status != Status::Offline).count();
        let offline = friends.len() - there;
        // Somebody who wrote is worth a row either way.
        let shown = |friend: &&Friend| open || friend.status != Status::Offline || friend.unread > 0;
        let friends: Vec<Friend> = friends.iter().filter(shown).cloned().collect();
        let top = top.min(friends.len().saturating_sub(MOST));
        View { friends, there, offline, open, top, hint: Hint::new(&state.link).or_else(|| hint(state)) }
    }

    pub fn friend(&self, id: Id) -> Option<&Friend> {
        self.friends.get(id.checked_sub(FRIEND)? as usize)
    }

    /// Which rows are on the screen, if not all are.
    fn part(&self) -> Option<String> {
        let all = self.friends.len();
        (all > MOST).then(|| format!("{}–{} of {all}", self.top + 1, self.top + MOST))
    }
}

fn hint(state: &State) -> Option<Hint> {
    let (text, button) = match &state.friends {
        Friends::On(_) => return None,
        Friends::Off | Friends::Connecting => ("Connecting…".into(), None),
        Friends::NotAllowed => ("Discord has to allow this once more".into(), Some("Connect")),
        Friends::Failed(why) => (why.clone(), Some("Try again")),
    };
    debug_assert!(state.link == Link::On);
    Some(Hint { text, button })
}

pub fn paint(view: &View, c: &Canvas) {
    let mut r = c.bounds().inset(PAD_X, PAD_Y);
    let mut line = r.take_top(HEAD);
    if view.hint.is_none() {
        c.text(&format!("{} online", view.there), line.take_right(80.0), Style::new(12.0, SUBTEXT0).right());
    }
    head("Friends", &mut line, c);
    if let Some(hint) = &view.hint {
        return hint.fill(r, c);
    }
    let bottom = r.take_bottom(LINE);
    if view.offline > 0 {
        let words = if view.open { "Hide offline".into() } else { format!("Show {} offline", view.offline) };
        c.link(OFFLINE, bottom, &words);
    }
    if let Some(part) = view.part() {
        c.text(&part, bottom, Style::new(11.5, OVERLAY1));
    }
    if view.friends.is_empty() {
        return nothing("Nobody is online", r, c);
    }
    r.take_top(GAP);
    for (i, friend) in view.friends.iter().enumerate().skip(view.top).take(MOST) {
        row(friend, FRIEND + i as Id, r.take_top(ROW), c);
    }
}

fn row(friend: &Friend, id: Id, r: Rect, c: &Canvas) {
    c.button(id, r.inset(-OUT, 1.0));
    let mut r = r;
    let there = friend.status != Status::Offline;
    let place = r.take_left(24.0).center(24.0, 24.0);
    initial(&friend.name, place, c);
    dot(friend.status, place, if c.is_hover(id) { SURFACE0 } else { BASE }, c);
    r.take_left(10.0);
    if friend.unread > 0 {
        let count = if friend.unread > 9 { "9+".into() } else { friend.unread.to_string() };
        let place = r.take_right(20.0).center(20.0, 18.0);
        c.fill(place, 9.0, ACCENT);
        c.text(&count, place, Style::new(11.0, CRUST).bold().center());
        r.take_right(8.0);
    } else if there {
        let words = word(friend.status);
        c.text(words, r.take_right(60.0), Style::new(11.5, OVERLAY1).right());
    }
    let style = Style::new(13.0, if there { TEXT } else { OVERLAY1 });
    c.text(&friend.name, r, if friend.unread > 0 { style.bold() } else { style });
}

/// At the lower right of the picture `r`, cut out of it.
pub fn dot(status: Status, r: Rect, back: Color, c: &Canvas) {
    let place = Rect::new(r.right() - 9.0, r.bottom() - 9.0, 11.0, 11.0);
    c.fill(place, 5.5, back);
    let inner = place.inset(2.0, 2.0);
    c.fill(inner, 3.5, color(status));
    // Not by colour alone.
    if status == Status::Offline {
        c.fill(inner.inset(2.0, 2.0), 1.5, back);
    }
}

fn color(status: Status) -> Color {
    match status {
        Status::Online => GREEN,
        Status::Idle => YELLOW,
        Status::Busy => RED,
        Status::Offline => OVERLAY0,
    }
}

pub fn word(status: Status) -> &'static str {
    match status {
        Status::Online => "",
        Status::Idle => "Idle",
        Status::Busy => "Busy",
        Status::Offline => "Offline",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cc_core::shot::render;

    fn state(there: usize, offline: usize) -> State {
        let friend = |n: usize| Friend {
            id: n.to_string(),
            name: format!("F{n}"),
            status: if n < there { Status::Online } else { Status::Offline },
            unread: 0,
        };
        let friends = Friends::On((0..there + offline).map(friend).collect());
        State { link: Link::On, friends, ..State::default() }
    }

    fn ids(view: &View) -> Vec<Id> {
        let _ = unsafe { windows::Win32::System::Com::CoInitializeEx(None, Default::default()) };
        let (w, h) = SIZE;
        let areas = render(w, h, 1.0, None, |c| paint(view, c)).unwrap().1;
        for (id, r) in &areas {
            assert!(r.x > 0.0 && r.y > 0.0 && r.right() < w && r.bottom() < h, "{id}: {r:?}");
        }
        areas.into_iter().map(|area| area.0).collect()
    }

    #[test]
    fn offline_friends_are_one_click_away() {
        assert_eq!(ids(&View::new(&state(2, 3), false, 0)), [OFFLINE, FRIEND, FRIEND + 1]);
        assert_eq!(ids(&View::new(&state(1, 2), true, 0)), [OFFLINE, FRIEND, FRIEND + 1, FRIEND + 2]);
        assert_eq!(ids(&View::new(&state(0, 2), false, 0)), [OFFLINE]);
        assert!(ids(&View::new(&state(0, 0), false, 0)).is_empty());
    }

    #[test]
    fn many_friends_scroll_and_keep_their_ids() {
        let view = View::new(&state(30, 0), false, 28);
        assert_eq!((view.top, view.part().as_deref()), (25, Some("26–30 of 30")));
        let ids = ids(&view);
        assert_eq!((ids.len(), ids[0]), (MOST, FRIEND + 25));
        assert_eq!(view.friend(ids[0]).unwrap().name, "F25");
        assert_eq!(View::new(&state(MOST, 0), false, 1).part(), None);
    }

    #[test]
    fn a_message_brings_an_offline_friend_up() {
        let mut state = state(1, 2);
        if let Friends::On(friends) = &mut state.friends {
            friends[2].unread = 3;
        }
        let view = View::new(&state, false, 0);
        assert_eq!(view.friends.iter().map(|f| f.name.as_str()).collect::<Vec<_>>(), ["F0", "F2"]);
    }

    #[test]
    fn a_button_where_a_click_helps() {
        let with = |friends| View::new(&State { friends, ..state(0, 0) }, false, 0);
        assert_eq!(ids(&with(Friends::NotAllowed)), [crate::CONNECT]);
        assert_eq!(ids(&with(Friends::Failed("no".into()))), [crate::CONNECT]);
        assert!(ids(&with(Friends::Connecting)).is_empty());
        assert!(ids(&View::new(&State::default(), false, 0)).is_empty());
    }
}
