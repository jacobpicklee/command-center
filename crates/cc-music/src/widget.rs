//! What is playing, as a widget on the desktop. Plain data in, pixels out.

use crate::player::{self, NEXT, Note, PREVIOUS, SEEK, SETTINGS, TOGGLE};
use cc_core::theme::*;
use cc_core::{Bitmap, Canvas, Id, Look, Rect, Style};

pub const SIZE: (f32, f32) = (340.0, 136.0);
/// The cover's side and corners.
pub const COVER: f32 = 104.0;
pub const COVER_RADIUS: f32 = 10.0;
/// Opens the player, which has the queue and the volume.
pub const PLAYER: Id = 20;

const PAD: f32 = 16.0;
const CONTROLS: f32 = 34.0;
const TIMES: Style = Style::new(11.0, OVERLAY1);

#[derive(Clone, Debug, PartialEq)]
pub enum View {
    Song(Song),
    Note(Note),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Song {
    pub title: String,
    pub artist: String,
    pub from: From,
    pub playing: bool,
    pub can_toggle: bool,
    pub can_previous: bool,
    pub can_next: bool,
    pub error: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum From {
    Spotify {
        position_ms: u64,
        duration_ms: u64,
        can_seek: bool,
    },
    /// Another program, with this name. Windows does not say how far it is.
    Program(String),
}

/// Beside the cover.
fn column() -> Rect {
    let mut r = Rect::new(0.0, 0.0, SIZE.0, SIZE.1).inset(PAD, PAD);
    r.take_left(COVER + 16.0);
    r
}

/// The line with the seek bar and the times.
fn time_line() -> Rect {
    let mut r = column();
    r.take_bottom(CONTROLS + 2.0);
    r.take_bottom(18.0)
}

/// Where the seek bar is, also for turning a click on it into a time.
pub fn seek_area(duration_ms: u64) -> Rect {
    // From an hour on, the times need more room.
    let side = if duration_ms >= 3_600_000 { 62.0 } else { 38.0 };
    time_line().inset(side, 0.0)
}

pub fn paint(view: &View, cover: Option<&Bitmap>, c: &Canvas) {
    match view {
        View::Song(song) => paint_song(song, cover, c),
        View::Note(note) => paint_note(note, c),
    }
}

fn paint_song(song: &Song, cover: Option<&Bitmap>, c: &Canvas) {
    let place = Rect::new(PAD, PAD, COVER, COVER);
    match cover {
        Some(cover) => c.bitmap(cover, place, 1.0),
        None => {
            c.fill(place, COVER_RADIUS, SURFACE0);
            c.glyph('\u{f001}', place, 34.0, OVERLAY0);
        }
    }

    let mut r = column();
    let mut line = r.take_top(20.0);
    // The space around it belongs to it too.
    let open = line.take_right(20.0);
    c.button(PLAYER, Rect::new(open.x - 2.0, open.y - 2.0, 24.0, 24.0));
    let (glyph, color) = match song.from {
        From::Spotify { .. } => ('\u{f1bc}', GREEN),
        From::Program(_) => ('\u{f001}', SUBTEXT0),
    };
    c.glyph(glyph, open, 16.0, color);
    line.take_right(8.0);
    c.text(&song.title, line, Style::new(14.5, TEXT).bold());
    match &song.error {
        Some(error) => c.text(error, r.take_top(19.0), Style::new(11.5, RED)),
        None => c.text(&song.artist, r.take_top(19.0), Style::new(12.5, SUBTEXT0)),
    }

    match &song.from {
        From::Spotify { position_ms, duration_ms, can_seek } => {
            c.text(&player::time(*position_ms), time_line(), TIMES);
            c.text(&player::time(*duration_ms), time_line(), TIMES.right());
            let done = if *duration_ms == 0 { 0.0 } else { *position_ms as f32 / *duration_ms as f32 };
            let bar = seek_area(*duration_ms);
            if *can_seek && (c.is_hover(SEEK) || c.is_pressed(SEEK)) {
                c.slider(SEEK, bar, done);
            } else {
                if *can_seek {
                    c.hit(SEEK, bar);
                }
                c.progress(bar.center(bar.w, 4.0), done);
            }
        }
        From::Program(app) if *app != song.title => c.text(app, time_line(), TIMES),
        From::Program(_) => {}
    }

    let row = r.take_bottom(CONTROLS);
    let middle = row.x + row.w / 2.0;
    let at = |dx: f32| Rect::new(middle + dx - CONTROLS / 2.0, row.y, CONTROLS, CONTROLS);
    for (id, dx, glyph, can) in
        [(PREVIOUS, -48.0, '\u{f048}', song.can_previous), (NEXT, 48.0, '\u{f051}', song.can_next)]
    {
        if can {
            c.button(id, at(dx));
        }
        c.glyph(glyph, at(dx), 16.0, if can { TEXT } else { SURFACE2 });
    }
    let (back, front) = match song.can_toggle {
        true => (if c.is_hover(TOGGLE) { ACCENT_HOVER } else { ACCENT }, CRUST),
        false => (SURFACE0, OVERLAY0),
    };
    if song.can_toggle {
        c.hit(TOGGLE, at(0.0));
    }
    c.fill(at(0.0), CONTROLS / 2.0, back);
    c.glyph(if song.playing { '\u{f04c}' } else { '\u{f04b}' }, at(0.0), 14.0, front);
}

fn paint_note(note: &Note, c: &Canvas) {
    let mut r = c.bounds().inset(PAD, 14.0);
    let mut line = r.take_top(22.0);
    c.glyph('\u{f1bc}', line.take_right(20.0), 16.0, OVERLAY0);
    c.text(note.title, line, Style::new(14.5, TEXT).bold());
    r.take_top(2.0);
    if note.button {
        let button = r.take_bottom(28.0);
        c.push(SETTINGS, Rect { w: 130.0, ..button }, '\u{f013}', "Music page", Look::Primary);
    }
    c.paragraph(&note.text, r, Style::new(12.0, SUBTEXT0), 3);
}

#[cfg(test)]
mod tests {
    use super::*;
    use cc_core::shot::render;
    use cc_soloist::Link;

    fn song(can: bool, from: From) -> View {
        let (title, artist) = ("Title".into(), "Artist".into());
        View::Song(Song {
            title,
            artist,
            from,
            playing: true,
            can_toggle: can,
            can_previous: can,
            can_next: can,
            error: None,
        })
    }

    fn areas(view: &View) -> Vec<(Id, Rect)> {
        let _ = unsafe { windows::Win32::System::Com::CoInitializeEx(None, Default::default()) };
        render(SIZE.0, SIZE.1, 1.0, None, |c| paint(view, None, c)).unwrap().1
    }

    #[test]
    fn controls_are_inside_and_do_not_overlap() {
        for duration_ms in [200_000, 4_000_000] {
            let areas = areas(&song(true, From::Spotify { position_ms: 0, duration_ms, can_seek: true }));
            assert_eq!(areas.len(), 5, "{areas:?}");
            assert_eq!(areas.iter().find(|a| a.0 == SEEK).unwrap().1, seek_area(duration_ms));
            for (i, (a, ra)) in areas.iter().enumerate() {
                assert!(ra.x > 0.0 && ra.y > 0.0 && ra.right() < SIZE.0 && ra.bottom() < SIZE.1, "{a}");
                for (b, rb) in &areas[i + 1..] {
                    let both = ra.intersect(rb);
                    assert!(both.w * both.h == 0.0, "{a} and {b}");
                }
            }
        }
    }

    #[test]
    fn only_what_works_can_be_clicked() {
        let ids = |view: &View| areas(view).into_iter().map(|a| a.0).collect::<Vec<_>>();
        assert_eq!(ids(&song(false, From::Spotify { position_ms: 0, duration_ms: 0, can_seek: false })), [PLAYER]);
        assert_eq!(ids(&song(true, From::Program("app".into()))), [PLAYER, PREVIOUS, NEXT, TOGGLE]);
        assert_eq!(ids(&View::Note(Note::about(&Link::Missing, false, "pc"))), [SETTINGS]);
        assert!(ids(&View::Note(Note::about(&Link::On, true, "pc"))).is_empty());
    }
}
