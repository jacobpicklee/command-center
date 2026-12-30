//! The Playlists tab of the player: all lists, or the songs of one.

use crate::player::{ERROR, HEIGHT, PAD_X, PAD_Y, ROW, SETTINGS, SMALL, TABS, WIDTH, bar, time};
use cc_core::theme::*;
use cc_core::{Canvas, Id, Look, Rect, Style};
use cc_spotify::{Playlist, Song};

pub const BACK: Id = 20;
pub const PLAY: Id = 21;
pub const SHUFFLE: Id = 22;
/// The liked songs, and after them the playlists.
pub const LIST: Id = 1_000;
pub const SONG: Id = 100_000;
/// The button on a song that puts it into the queue.
pub const ENQUEUE: Id = 200_000;
/// Songs of a list that are shown, at most.
pub const MOST: usize = (ENQUEUE - SONG) as usize;

const AREA: f32 = HEIGHT - 3.0 * PAD_Y - TABS;
/// The name of the open list and its buttons, with the space below.
const HEAD: f32 = 50.0;
const LIKED: &str = "Liked Songs";

pub struct View<'a> {
    pub shown: Shown<'a>,
    /// Soloist is there to play something.
    pub can_play: bool,
    /// It plays here, so that there is a queue to put songs into.
    pub can_enqueue: bool,
    /// The address of the song that plays.
    pub now: &'a str,
    pub error: Option<&'a str>,
    pub scroll: f32,
}

pub enum Shown<'a> {
    SignedOut,
    /// Nothing is known yet. False if asking did not work.
    Nothing {
        loading: bool,
    },
    All(&'a [Playlist]),
    One(One<'a>),
}

pub struct One<'a> {
    pub name: &'a str,
    /// The first ones. More come when they are scrolled to.
    pub songs: &'a [Song],
    /// How many there are in all, once that is known.
    pub total: Option<usize>,
    pub loading: bool,
    /// Soloist can start all of it, also when its songs are not known.
    pub whole: bool,
    /// The song that was clicked and does not play yet.
    pub starting: Option<usize>,
    /// The song that was last put into the queue.
    pub enqueued: Option<usize>,
}

/// What an open list is called.
pub fn liked() -> String {
    LIKED.into()
}

fn rows(shown: &Shown) -> usize {
    match shown {
        Shown::All(lists) => 1 + lists.len(),
        // One more says that others are on their way.
        Shown::One(one) => one.songs.len() + usize::from(one.loading),
        _ => 0,
    }
}

pub fn max_scroll(shown: &Shown, error: bool) -> f32 {
    let head = if matches!(shown, Shown::One(_)) { HEAD } else { 0.0 };
    (rows(shown) as f32 * ROW + head + if error { ERROR } else { 0.0 } - AREA).max(0.0)
}

/// Below the tabs.
pub fn paint(v: &View, c: &Canvas, mut r: Rect) {
    if let Some(error) = v.error {
        c.paragraph(error, r.take_top(ERROR), SMALL.color(RED), 2);
    }
    match &v.shown {
        Shown::SignedOut => {
            let mut r = r.center(r.w, 150.0);
            c.glyph('\u{f0cb9}', r.take_top(48.0), 32.0, OVERLAY0);
            c.text("Your playlists", r.take_top(28.0), Style::new(15.0, TEXT).bold().center());
            c.text("Sign in to Spotify once to see them here", r.take_top(24.0), SMALL.center());
            r.take_top(12.0);
            c.push(SETTINGS, r.take_top(34.0).center(156.0, 34.0), '\u{f013}', "Music page", Look::Primary);
        }
        Shown::Nothing { loading: true } => c.text("Loading…", r.center(r.w, 24.0), SMALL.center()),
        Shown::Nothing { loading: false } => {}
        Shown::All(lists) => list(v, c, r, |c, row, i| match i.checked_sub(1) {
            None => playlist(c, row, LIST, '\u{f004}', LIKED, "Songs you gave a heart"),
            Some(at) => {
                if let Some(one) = lists.get(at) {
                    let songs = count(one.songs);
                    let about = if one.owner.is_empty() { songs } else { format!("{songs} · {}", one.owner) };
                    playlist(c, row, LIST + i as Id, '\u{f0cb8}', &one.name, &about);
                }
            }
        }),
        Shown::One(one) => {
            head(v, one, c, r.take_top(HEAD));
            if one.songs.is_empty() && !one.loading {
                if one.total.is_some() {
                    c.text("No songs in here", r.center(r.w, 24.0), SMALL.center());
                }
                return;
            }
            list(v, c, r, |c, row, i| match one.songs.get(i) {
                Some(each) => song(v, one, c, row, i, each),
                None => c.text("Loading…", row, SMALL.center()),
            });
        }
    }
}

fn count(songs: usize) -> String {
    if songs == 1 { "1 song".into() } else { format!("{songs} songs") }
}

/// Draws the rows that can be seen, down to the border.
fn list(v: &View, c: &Canvas, r: Rect, draw: impl Fn(&Canvas, Rect, usize)) {
    let view = Rect { h: r.h + PAD_Y - 1.0, ..r };
    let row = Rect { w: r.w - 8.0, h: ROW, ..r };
    let rows = rows(&v.shown);
    c.clipped(view, |c| {
        let first = (v.scroll / ROW).max(0.0) as usize;
        let last = (first + (view.h / ROW) as usize + 2).min(rows);
        for i in first..last {
            draw(c, Rect { y: r.y - v.scroll + i as f32 * ROW, ..row }, i);
        }
    });
    bar(c, view, rows, v.scroll / max_scroll(&v.shown, v.error.is_some()).max(1.0));
}

fn playlist(c: &Canvas, r: Rect, id: Id, glyph: char, name: &str, about: &str) {
    c.button(id, r);
    let mut r = r.inset(6.0, 4.0);
    let tile = r.take_left(34.0).center(34.0, 34.0);
    let liked = id == LIST;
    c.fill(tile, RADIUS_SMALL, if liked { ACCENT } else { MANTLE });
    c.glyph(glyph, tile, 15.0, if liked { CRUST } else { OVERLAY1 });
    r.take_left(12.0);
    c.glyph('\u{f054}', r.take_right(20.0), 10.0, OVERLAY0);
    c.text(name, r.take_top(21.0), Style::new(13.5, TEXT));
    c.text(about, r.take_top(17.0), SMALL);
}

fn head(v: &View, one: &One, c: &Canvas, r: Rect) {
    let mut r = Rect { h: 40.0, ..r };
    let back = r.take_left(32.0).center(32.0, 32.0);
    c.button(BACK, back);
    c.glyph('\u{f053}', back, 13.0, SUBTEXT1);
    r.take_left(8.0);
    let known = one.songs.iter().any(|s| !s.uri.is_empty());
    let allowed = v.can_play && (known || one.whole && one.total != Some(0));
    let play = r.take_right(36.0).center(36.0, 36.0);
    if allowed {
        c.hit(PLAY, play);
    }
    let (back, front) = match allowed {
        true => (if c.is_hover(PLAY) { ACCENT_HOVER } else { ACCENT }, CRUST),
        false => (SURFACE0, OVERLAY0),
    };
    c.fill(play, 18.0, back);
    c.glyph('\u{f04b}', play, 14.0, front);
    r.take_right(6.0);
    let shuffle = r.take_right(36.0).center(36.0, 36.0);
    if allowed {
        c.button(SHUFFLE, shuffle);
    }
    c.glyph('\u{f074}', shuffle, 15.0, if allowed { SUBTEXT0 } else { SURFACE2 });
    r.take_right(8.0);
    c.text(one.name, r.take_top(23.0), Style::new(15.0, TEXT).bold());
    c.text(&one.total.map(count).unwrap_or_default(), r.take_top(17.0), SMALL);
}

fn song(v: &View, one: &One, c: &Canvas, r: Rect, i: usize, song: &Song) {
    let allowed = v.can_play && !song.uri.is_empty();
    let starting = one.starting == Some(i);
    let plays = starting || !song.uri.is_empty() && song.uri == v.now;
    if starting {
        c.fill(r, RADIUS_SMALL, SURFACE0);
    } else if allowed {
        c.button(SONG + i as Id, r);
    }
    let (name, rest) = if allowed { (TEXT, OVERLAY1) } else { (OVERLAY1, OVERLAY0) };
    let mut r = r.inset(8.0, 4.0);
    let number = r.take_left(30.0);
    match plays {
        true => c.glyph('\u{f04b}', number, 11.0, ACCENT),
        false => c.text(&(i + 1).to_string(), number, SMALL.color(rest).center()),
    }
    r.take_left(8.0);
    let add = r.take_right(30.0).center(30.0, 30.0);
    if one.enqueued == Some(i) {
        c.glyph('\u{f00c}', add, 12.0, GREEN);
    } else if allowed && v.can_enqueue {
        c.button(ENQUEUE + i as Id, add);
        c.glyph('\u{f067}', add, 12.0, if c.is_hover(ENQUEUE + i as Id) { TEXT } else { OVERLAY1 });
    }
    r.take_right(4.0);
    let length = r.take_right(48.0);
    if song.duration_ms > 0 {
        c.text(&time(song.duration_ms), length, SMALL.color(rest).right());
    }
    r.take_right(8.0);
    let title = if song.title.is_empty() { "Not available" } else { &song.title };
    c.text(title, r.take_top(21.0), Style::new(13.5, if plays { ACCENT } else { name }));
    c.text(&song.artist, r.take_top(17.0), SMALL.color(rest));
}

/// Whether the end of what is loaded is close to what can be seen.
pub fn near_end(loaded: usize, scroll: f32) -> bool {
    loaded as f32 * ROW < scroll + 4.0 * AREA
}

const _: () = assert!(WIDTH > 2.0 * PAD_X + 200.0);

#[cfg(test)]
mod tests {
    use super::*;
    use crate::player;
    use cc_core::shot::render;

    fn songs(count: usize) -> Vec<Song> {
        let uri = |i: usize| if i == 1 { String::new() } else { format!("spotify:track:{i}") };
        (0..count).map(|i| Song { uri: uri(i), title: i.to_string(), ..Default::default() }).collect()
    }

    fn ids(shown: Shown, can_play: bool, scroll: f32) -> Vec<Id> {
        let _ = unsafe { windows::Win32::System::Com::CoInitializeEx(None, Default::default()) };
        let view =
            player::View::Playlists(View { shown, can_play, can_enqueue: can_play, now: "", error: None, scroll });
        let areas = render(WIDTH, player::height(&view), 1.0, None, |c| player::paint(&view, c)).unwrap().1;
        areas.into_iter().map(|a| a.0).filter(|id| *id > player::TAB + 2).collect()
    }

    fn one(songs: &[Song], loading: bool) -> Shown<'_> {
        let total = Some(songs.len());
        Shown::One(One { name: "One", songs, total, loading, whole: false, starting: None, enqueued: None })
    }

    #[test]
    fn only_what_can_be_played_can_be_clicked() {
        let songs = songs(3);
        assert_eq!(ids(one(&songs, false), true, 0.0), [BACK, PLAY, SHUFFLE, SONG, ENQUEUE, SONG + 2, ENQUEUE + 2]);
        assert_eq!(ids(one(&songs, false), false, 0.0), [BACK], "without Soloist");
        assert_eq!(ids(one(&[], true), true, 0.0), [BACK]);
        let closed =
            One { name: "One", songs: &[], total: None, loading: false, whole: true, starting: None, enqueued: None };
        assert_eq!(ids(Shown::One(closed), true, 0.0), [BACK, PLAY, SHUFFLE], "Soloist can play it all the same");
        assert_eq!(ids(Shown::SignedOut, true, 0.0), [SETTINGS]);
    }

    #[test]
    fn both_lists_scroll_to_their_last_entry() {
        let all: Vec<Playlist> =
            (0..40).map(|i| Playlist { id: i.to_string(), name: "x".into(), owner: "".into(), songs: i }).collect();
        let end = max_scroll(&Shown::All(&all), false);
        assert_eq!(ids(Shown::All(&all), true, end).last(), Some(&(LIST + 40)));
        assert_eq!(ids(Shown::All(&all), true, 0.0).first(), Some(&LIST));
        let songs = songs(100);
        let end = max_scroll(&one(&songs, false), false);
        assert_eq!(ids(one(&songs, false), true, end).last(), Some(&(ENQUEUE + 99)));
        assert_eq!(max_scroll(&one(&songs[..3], false), false), 0.0);
    }

    #[test]
    fn more_songs_come_before_the_end_is_seen() {
        assert!(near_end(0, 0.0) && !near_end(50, 0.0));
        assert!(near_end(50, 40.0 * ROW));
    }
}
