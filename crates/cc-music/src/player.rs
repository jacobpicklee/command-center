//! What the player looks like. Plain data in, pixels out.

use crate::playlists;
use cc_core::theme::*;
use cc_core::{Bitmap, Canvas, Id, Look, Rect, Style, paragraph_height};
use cc_soloist::{Can, Link, Playback, Repeat, Status, Track};

pub const WIDTH: f32 = 372.0;
/// With Spotify in it. Less is enough for everything else.
pub const HEIGHT: f32 = 306.0;
/// The cover's side and corners.
pub const COVER: f32 = 96.0;
pub const COVER_RADIUS: f32 = 8.0;

/// The first of three.
pub const TAB: Id = 1;
pub const SHUFFLE: Id = 4;
pub const PREVIOUS: Id = 5;
pub const TOGGLE: Id = 6;
pub const NEXT: Id = 7;
pub const REPEAT: Id = 8;
pub const MUTE: Id = 9;
pub const VOLUME: Id = 10;
pub const SETTINGS: Id = 11;
pub const RESUME: Id = 12;
pub const SEEK: Id = 13;
pub const LIKE: Id = 14;
pub const QUEUE: Id = 100;

pub(crate) const PAD_X: f32 = 16.0;
pub(crate) const PAD_Y: f32 = 14.0;
pub(crate) const TABS: f32 = 32.0;
const CONTROLS: f32 = 48.0;
/// Of one entry in the queue.
pub const ROW: f32 = 46.0;
const LIST: f32 = HEIGHT - 3.0 * PAD_Y - TABS;
pub(crate) const ERROR: f32 = 34.0;
/// The line that goes back to Spotify, and the space above it.
const RESUME_LINE: f32 = 36.0;
const RESUME_GAP: f32 = 8.0;
pub(crate) const SMALL: Style = Style::new(11.5, OVERLAY1);
const NOTE: Style = Style::new(12.5, SUBTEXT0);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tab {
    #[default]
    Playing,
    Next,
    Playlists,
}

impl Tab {
    pub const ALL: [Tab; 3] = [Tab::Playing, Tab::Next, Tab::Playlists];
}

pub enum View<'a> {
    Spotify(Spotify<'a>),
    Program(Program<'a>),
    Note(Note),
    /// The same below the tabs, as there are playlists to start.
    Idle(Note),
    Playlists(playlists::View<'a>),
}

pub struct Spotify<'a> {
    pub tab: Tab,
    pub playback: &'a Playback,
    /// False while the connection is gone for a moment. Nothing can be clicked then.
    pub live: bool,
    pub plays_here: bool,
    pub can_toggle: bool,
    pub can_jump: bool,
    /// The `queue_id` it is going to.
    pub target: Option<&'a str>,
    pub cover: Option<&'a Bitmap>,
    /// Whether the song is a liked one. `None` if that is not known.
    pub liked: Option<bool>,
    pub position_ms: u64,
    /// 0 to 100.
    pub volume: u8,
    pub error: Option<&'a str>,
    pub scroll: f32,
}

pub struct Program<'a> {
    /// Whether there is anything on the other tabs.
    pub tabs: bool,
    pub title: &'a str,
    pub artist: &'a str,
    pub app: &'a str,
    pub cover: Option<&'a Bitmap>,
    pub playing: bool,
    pub can_previous: bool,
    pub can_next: bool,
    /// What Spotify would go on with.
    pub spotify: Option<&'a Track>,
}

/// Nothing to play, and what to do about it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Note {
    pub title: &'static str,
    pub text: String,
    /// Whether the page in the overlay helps.
    pub button: bool,
}

impl Note {
    /// `device` is what Spotify calls this PC.
    pub fn about(link: &Link, logged_in: bool, device: &str) -> Note {
        let note = |title, text: String, button| Note { title, text, button };
        match link {
            Link::Starting => note("Connecting to Spotify", "This takes a few seconds.".into(), false),
            Link::Missing => note(
                "Soloist was not found",
                "Spotify plays here through a program called soloist.exe. Say where it is on the Music page.".into(),
                true,
            ),
            Link::Failed(why) => note("No connection to Spotify", why.clone(), true),
            Link::On if !logged_in => note(
                "Nobody is signed in",
                format!("Open Spotify on any device in this network and pick “{device}” in its list of devices."),
                true,
            ),
            Link::On => note(
                "Nothing is playing",
                format!(
                    "Start a playlist here, or something in Spotify with “{device}” picked in its list of devices."
                ),
                false,
            ),
        }
    }
}

pub fn height(view: &View) -> f32 {
    match view {
        View::Spotify(_) | View::Playlists(_) | View::Idle(_) | View::Program(Program { tabs: true, .. }) => HEIGHT,
        View::Program(v) => {
            let resume = if v.spotify.is_some() { RESUME_GAP + RESUME_LINE } else { 0.0 };
            2.0 * PAD_Y + COVER + 12.0 + CONTROLS + resume
        }
        View::Note(note) => {
            let text = paragraph_height(&note.text, WIDTH - 2.0 * PAD_X, &NOTE, 5);
            2.0 * PAD_Y + 28.0 + text + 6.0 + if note.button { 46.0 } else { 0.0 }
        }
    }
}

pub fn max_scroll(entries: usize, error: bool) -> f32 {
    (entries as f32 * ROW - LIST + if error { ERROR } else { 0.0 }).max(0.0)
}

pub fn paint(view: &View, c: &Canvas) {
    c.panel();
    let mut r = c.bounds().inset(PAD_X, PAD_Y);
    let tab = match view {
        View::Spotify(v) => Some(v.tab),
        View::Playlists(_) => Some(Tab::Playlists),
        View::Idle(_) | View::Program(Program { tabs: true, .. }) => Some(Tab::Playing),
        _ => None,
    };
    if let Some(tab) = tab {
        c.tabs(TAB, r.take_top(TABS), &["Playing", "Up next", "Playlists"], tab as usize);
        r.take_top(PAD_Y);
    }
    match view {
        View::Spotify(v) if v.tab == Tab::Next => queue(v, c, r),
        View::Spotify(v) => playing(v, c, r),
        View::Playlists(v) => playlists::paint(v, c, r),
        View::Program(v) => {
            // A player without a title is named after its program already.
            let app = if v.app == v.title { "" } else { v.app };
            head(c, r.take_top(COVER), v.cover, [v.title, v.artist, app], None, None);
            r.take_top(12.0);
            let cells = cells(r.take_top(CONTROLS));
            button(c, PREVIOUS, cells[1], '\u{f048}', 17.0, v.can_previous, TEXT);
            toggle(c, cells[2], v.playing, true);
            button(c, NEXT, cells[3], '\u{f051}', 17.0, v.can_next, TEXT);
            if let Some(track) = v.spotify {
                r.take_top(RESUME_GAP);
                resume(track, c, r.take_top(RESUME_LINE));
            }
        }
        View::Note(note) | View::Idle(note) => {
            c.text(note.title, r.take_top(24.0), Style::new(15.0, TEXT).bold());
            r.take_top(4.0);
            if note.button {
                let button = r.take_bottom(34.0);
                c.push(SETTINGS, Rect { w: 156.0, ..button }, '\u{f013}', "Music page", Look::Primary);
            }
            c.paragraph(&note.text, r, NOTE, 5);
        }
    }
}

fn head(
    c: &Canvas,
    mut r: Rect,
    cover: Option<&Bitmap>,
    [title, artist, last]: [&str; 3],
    error: Option<&str>,
    liked: Option<bool>,
) {
    let place = r.take_left(COVER);
    match cover {
        Some(cover) => c.bitmap(cover, place, 1.0),
        None => {
            c.fill(place, COVER_RADIUS, SURFACE0);
            c.glyph('\u{f001}', place, 30.0, OVERLAY0);
        }
    }
    r.take_left(16.0);
    let mut r = r.inset(0.0, if error.is_some() { 5.0 } else { 10.0 });
    let mut top = r.take_top(26.0);
    if let Some(liked) = liked {
        let heart = top.take_right(26.0);
        c.button(LIKE, heart);
        let (glyph, color) = if liked { ('\u{f004}', ACCENT) } else { ('\u{f08a}', OVERLAY1) };
        c.glyph(glyph, heart, 15.0, color);
        top.take_right(6.0);
    }
    c.text(title, top, Style::new(17.0, TEXT).bold());
    c.text(artist, r.take_top(24.0), Style::new(13.5, SUBTEXT1));
    match error {
        Some(error) => drop(c.paragraph(error, r, SMALL.color(RED), 2)),
        None => c.text(last, r.take_top(20.0), Style::new(12.0, OVERLAY1)),
    }
}

/// Five places for buttons, the third in the middle.
fn cells(row: Rect) -> [Rect; 5] {
    let middle = row.x + row.w / 2.0;
    [-2.0, -1.0, 0.0, 1.0, 2.0].map(|i| Rect::new(middle + i * 60.0 - 20.0, row.y, 40.0, row.h))
}

fn button(c: &Canvas, id: Id, cell: Rect, glyph: char, size: f32, allowed: bool, color: Color) {
    if allowed {
        let side = cell.h.min(40.0);
        c.button(id, cell.center(side, side));
    }
    c.glyph(glyph, cell, size, if allowed { color } else { SURFACE2 });
}

fn toggle(c: &Canvas, cell: Rect, playing: bool, allowed: bool) {
    let circle = cell.center(44.0, 44.0);
    let (back, front) = match allowed {
        true => (if c.is_hover(TOGGLE) { ACCENT_HOVER } else { ACCENT }, CRUST),
        false => (SURFACE0, OVERLAY0),
    };
    if allowed {
        c.hit(TOGGLE, circle);
    }
    c.fill(circle, 22.0, back);
    c.glyph(if playing { '\u{f04c}' } else { '\u{f04b}' }, circle, 17.0, front);
}

/// A slider, or a grey line of the same length if it cannot be moved.
fn slider(c: &Canvas, id: Id, r: Rect, value: f32, allowed: bool) {
    if allowed {
        return c.slider(id, r, value);
    }
    let track = r.center(r.w, 6.0);
    c.fill(track, 3.0, SURFACE0);
    let filled = track.w * value.clamp(0.0, 1.0);
    if filled > 0.0 {
        c.fill(Rect { w: filled.max(6.0), ..track }, 3.0, SURFACE2);
    }
}

fn playing(v: &Spotify, c: &Canvas, mut r: Rect) {
    let Spotify { playback, live, .. } = *v;
    let can = |what| live && playback.can(what);
    let track = &playback.track;
    let elsewhere = live && !playback.is_active && playback.status == Status::Playing;
    let last = if elsewhere { "Playing on another device" } else { &track.album };
    head(c, r.take_top(COVER), v.cover, [&track.title, &track.artist, last], v.error, v.liked);
    r.take_top(12.0);

    let done = if track.duration_ms == 0 { 0.0 } else { v.position_ms as f32 / track.duration_ms as f32 };
    slider(c, SEEK, r.take_top(16.0), done, can(Can::Seek) && track.duration_ms > 0);
    let times = r.take_top(18.0);
    c.text(&time(v.position_ms), times, SMALL);
    c.text(&time(track.duration_ms), times, SMALL.right());

    r.take_top(4.0);
    let cells = cells(r.take_top(CONTROLS));
    let repeats = playback.repeat != Repeat::Off;
    let lit = |on: bool| if on { ACCENT } else { SUBTEXT0 };
    button(c, SHUFFLE, cells[0], '\u{f074}', 15.0, can(Can::Shuffle), lit(playback.shuffle));
    button(c, PREVIOUS, cells[1], '\u{f048}', 17.0, can(Can::Previous), TEXT);
    toggle(c, cells[2], v.plays_here, v.can_toggle);
    button(c, NEXT, cells[3], '\u{f051}', 17.0, can(Can::Next), TEXT);
    let glyph = if playback.repeat == Repeat::Track { '\u{f0458}' } else { '\u{f0456}' };
    button(c, REPEAT, cells[4], glyph, 19.0, can(Can::Repeat), lit(repeats));
    // The colour alone says too little to people who cannot tell it apart.
    for (on, what, cell) in [(playback.shuffle, Can::Shuffle, cells[0]), (repeats, Can::Repeat, cells[4])] {
        if on {
            let dot = Rect::new(cell.x + cell.w / 2.0 - 2.0, cell.bottom() - 10.0, 4.0, 4.0);
            c.fill(dot, 2.0, if can(what) { ACCENT } else { SURFACE2 });
        }
    }

    r.take_top(10.0);
    let mut r = r.take_top(28.0);
    let allowed = live && playback.logged_in;
    let icon = r.take_left(20.0).center(28.0, 28.0);
    let glyph = match v.volume {
        0 => '\u{f075f}',
        1..=33 => '\u{f057f}',
        34..=66 => '\u{f0580}',
        _ => '\u{f057e}',
    };
    button(c, MUTE, icon, glyph, 18.0, allowed, SUBTEXT0);
    let style = Style::new(12.0, if allowed { SUBTEXT0 } else { OVERLAY0 }).right();
    c.text(&format!("{}%", v.volume), r.take_right(40.0), style);
    slider(c, VOLUME, r.inset(10.0, 0.0), f32::from(v.volume) / 100.0, allowed);
}

/// Spotify is paused while another program plays. One click, and it goes on.
fn resume(track: &Track, c: &Canvas, line: Rect) {
    c.button(RESUME, line);
    let mut r = line.inset(8.0, 0.0);
    c.glyph('\u{f04b}', r.take_left(16.0), 11.0, ACCENT);
    r.take_left(8.0);
    c.text("Spotify", r.take_right(56.0), SMALL.right());
    r.take_right(8.0);
    let text =
        if track.artist.is_empty() { track.title.clone() } else { format!("{} · {}", track.title, track.artist) };
    c.text(&text, r, Style::new(12.5, SUBTEXT1));
}

fn queue(v: &Spotify, c: &Canvas, mut r: Rect) {
    if let Some(error) = v.error {
        c.paragraph(error, r.take_top(ERROR), SMALL.color(RED), 2);
    }
    let list = &v.playback.queue;
    if list.is_empty() {
        let mut middle = r.center(r.w, 44.0);
        c.text("Nothing comes next", middle.take_top(24.0), Style::new(14.0, TEXT).center());
        c.text("Start an album or a playlist", middle, SMALL.center());
        return;
    }
    // Down to the border, so that there is more to see below.
    let view = Rect { h: r.h + PAD_Y - 1.0, ..r };
    let row = Rect { w: r.w - 8.0, h: ROW, ..r };
    c.clipped(view, |c| {
        let first = (v.scroll / ROW).max(0.0) as usize;
        let count = (view.h / ROW) as usize + 2;
        for (i, track) in list.iter().enumerate().skip(first).take(count) {
            entry(v, c, Rect { y: r.y - v.scroll + i as f32 * ROW, ..row }, i, track);
        }
    });
    bar(c, view, list.len(), v.scroll / max_scroll(list.len(), v.error.is_some()).max(1.0));
}

/// Where a list with this many rows is, 0 to 1, if not all of them fit into `view`.
pub(crate) fn bar(c: &Canvas, view: Rect, rows: usize, far: f32) {
    let all = rows as f32 * ROW + PAD_Y;
    if all > view.h {
        let h = (view.h * view.h / all).max(24.0);
        let y = view.y + far.clamp(0.0, 1.0) * (view.h - PAD_Y + 1.0 - h);
        c.fill(Rect::new(view.right() - 3.0, y, 3.0, h), 1.5, SURFACE1);
    }
}

fn entry(v: &Spotify, c: &Canvas, r: Rect, i: usize, track: &Track) {
    let target = v.target.is_some_and(|id| id == track.queue_id);
    if target {
        c.fill(r, RADIUS_SMALL, SURFACE0);
    } else if v.can_jump {
        c.button(QUEUE + i as Id, r);
    }
    let (name, rest) = if target || v.can_jump { (TEXT, OVERLAY1) } else { (OVERLAY1, OVERLAY0) };
    let mut r = r.inset(8.0, 4.0);
    let number = r.take_left(24.0);
    match target {
        true => c.glyph('\u{f04b}', number, 11.0, ACCENT),
        false => c.text(&(i + 1).to_string(), number, SMALL.color(rest).center()),
    }
    r.take_left(8.0);
    c.text(&time(track.duration_ms), r.take_right(52.0), SMALL.color(rest).right());
    r.take_right(8.0);
    c.text(&track.title, r.take_top(21.0), Style::new(13.5, if target { ACCENT } else { name }));
    c.text(&track.artist, r.take_top(17.0), SMALL.color(rest));
}

/// `1:05`, or `1:01:05` from an hour on.
pub fn time(ms: u64) -> String {
    let s = ms / 1000;
    let (h, m, s) = (s / 3600, s / 60 % 60, s % 60);
    if h > 0 { format!("{h}:{m:02}:{s:02}") } else { format!("{m}:{s:02}") }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cc_core::shot::render;

    #[test]
    fn times() {
        for (ms, text) in [(0, "0:00"), (999, "0:00"), (65_000, "1:05"), (3_665_000, "1:01:05"), (600_000, "10:00")] {
            assert_eq!(time(ms), text);
        }
    }

    #[test]
    fn notes_say_what_to_do() {
        let note = |link: Link, logged_in| Note::about(&link, logged_in, "this-pc");
        assert!(note(Link::Missing, false).button);
        assert!(note(Link::Failed("Why".into()), false).text.contains("Why"));
        assert!(note(Link::On, false).text.contains("this-pc"));
        assert!(note(Link::On, false).button && !note(Link::On, true).button);
        assert!(!note(Link::Starting, false).button);
    }

    /// The clickable areas, with everything allowed or nothing.
    fn areas(tab: Tab, allowed: bool, entries: usize, scroll: f32) -> Vec<(Id, Rect)> {
        let _ = unsafe { windows::Win32::System::Com::CoInitializeEx(None, Default::default()) };
        let names = ["play", "pause", "skip_next", "skip_prev", "seek", "shuffle", "set_repeat"];
        let track = |id: String| Track { queue_id: id, duration_ms: 200_000, ..Default::default() };
        let playback = Playback {
            logged_in: allowed,
            is_active: true,
            track: track("now".into()),
            queue: (0..entries).map(|i| track(i.to_string())).collect(),
            available_actions: names.iter().filter(|_| allowed).map(|n| n.to_string()).collect(),
            ..Default::default()
        };
        let view = View::Spotify(Spotify {
            tab,
            playback: &playback,
            live: true,
            plays_here: true,
            can_toggle: allowed,
            can_jump: allowed,
            target: None,
            cover: None,
            liked: allowed.then_some(true),
            position_ms: 0,
            volume: 50,
            error: None,
            scroll,
        });
        render(WIDTH, height(&view), 1.0, None, |c| paint(&view, c)).unwrap().1
    }

    #[test]
    fn controls_do_not_overlap() {
        let areas = areas(Tab::Playing, true, 0, 0.0);
        assert_eq!(areas.len(), 12, "{areas:?}");
        for (i, (a, ra)) in areas.iter().enumerate() {
            assert!(ra.x >= 0.0 && ra.right() <= WIDTH && ra.bottom() <= HEIGHT, "{a}");
            for (b, rb) in &areas[i + 1..] {
                let both = ra.intersect(rb);
                assert!(both.w <= 0.5 || both.h <= 0.5, "{a} and {b}");
            }
        }
    }

    #[test]
    fn what_is_not_allowed_cannot_be_clicked() {
        let ids = |tab| areas(tab, false, 5, 0.0).iter().map(|a| a.0).collect::<Vec<_>>();
        assert_eq!(ids(Tab::Playing), [TAB, TAB + 1, TAB + 2]);
        assert_eq!(ids(Tab::Next), [TAB, TAB + 1, TAB + 2]);
    }

    #[test]
    fn the_queue_scrolls_to_its_last_entry() {
        let rows = |scroll| {
            let ids = areas(Tab::Next, true, 100, scroll).into_iter().map(|a| a.0);
            ids.filter(|id| *id >= QUEUE).map(|id| id - QUEUE).collect::<Vec<_>>()
        };
        assert_eq!(rows(0.0), [0, 1, 2, 3, 4, 5]);
        // Two pixels of the sixth from below still show.
        let last = rows(max_scroll(100, false));
        assert_eq!((last.first(), last.last()), (Some(&94), Some(&99)));
        assert_eq!(max_scroll(4, false), 0.0);
    }
}
