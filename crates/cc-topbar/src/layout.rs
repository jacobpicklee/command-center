//! Where everything on the bar goes. Pure, in logical pixels.
//!
//! The clock stays in the exact middle and never shrinks. Each side has what is left of its half:
//! - Left: what is playing. The title gets more room than the artist. When one of them gets too short to
//!   read, the artist goes, then the title, and the cover stays.
//! - Right: the status icons always stay. Tray icons that do not fit are left out, hidden ones first.

use cc_core::Rect;
use cc_core::theme::MARGIN;

/// Pills are `HEIGHT` high and start `TOP` below the edge of the screen; the bar ends 2 px below them.
pub const BAR: f32 = 46.0;
const TOP: f32 = 12.0;
const HEIGHT: f32 = 32.0;
const GAP: f32 = 8.0;

/// Space around things inside a pill.
pub const PAD: f32 = 4.0;
pub const TEXT_PAD: f32 = 10.0;
pub const TRAY_CELL: f32 = 24.0;
pub const STATUS_CELL: f32 = 30.0;

pub const COVER: f32 = 20.0;
/// As much space left of the cover as above and below it.
const COVER_PAD: f32 = (HEIGHT - COVER) / 2.0;
const COVER_GAP: f32 = 8.0;
const END_PAD: f32 = 12.0;
/// Between the title and the artist.
const DOT: f32 = 24.0;
const TITLE_MAX: f32 = 300.0;
const ARTIST_MAX: f32 = 180.0;
/// A text narrower than this says nothing.
const MIN_TEXT: f32 = 56.0;

/// Widths of the texts, and what there is to show.
#[derive(Clone, Copy, Debug, Default)]
pub struct Wanted {
    pub media: Option<Texts>,
    pub clock: f32,
    pub chevron: bool,
    pub tray_icons: usize,
    pub status_items: usize,
}

/// The whole widths of the title and the artist. 0 if there is no artist.
#[derive(Clone, Copy, Debug)]
pub struct Texts {
    pub title: f32,
    pub artist: f32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Layout {
    pub media: Option<Song>,
    pub clock: Rect,
    pub tray: Option<Rect>,
    /// How many tray icons fit, counted from the right.
    pub tray_icons: usize,
    pub status: Rect,
}

/// The pill with what is playing.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Song {
    pub pill: Rect,
    pub cover: Rect,
    pub title: Option<Rect>,
    pub dot: Option<Rect>,
    pub artist: Option<Rect>,
    /// Part of the title or the artist is missing.
    pub cut: bool,
}

impl Song {
    /// A cut text loses whole letters, so it ends a little before its place does. Given the widths that are
    /// drawn, this moves up what follows, so the spacing stays even.
    pub fn close_up(mut self, title: f32, artist: f32) -> Song {
        let spare = |r: &mut Rect, drawn: f32| {
            let spare = (r.w - drawn).max(0.0);
            r.w -= spare;
            spare
        };
        let mut moved = self.title.as_mut().map_or(0.0, |r| spare(r, title));
        if let Some(dot) = &mut self.dot {
            dot.x -= moved;
        }
        if let Some(r) = &mut self.artist {
            r.x -= moved;
            moved += spare(r, artist);
        }
        self.pill.w -= moved;
        self
    }
}

pub fn layout(width: f32, w: &Wanted) -> Layout {
    let pill = |x: f32, w: f32| Rect::new(x, TOP, w, HEIGHT);
    let clock_width = w.clock.ceil() + 2.0 * TEXT_PAD;
    let clock = pill(((width - clock_width) / 2.0).floor(), clock_width);

    let media = w.media.and_then(|texts| song(clock.x - GAP - MARGIN, texts));

    let status_width = 2.0 * PAD + w.status_items as f32 * STATUS_CELL;
    let status = pill(width - MARGIN - status_width, status_width);
    let frame = 2.0 * PAD + if w.chevron { TRAY_CELL } else { 0.0 };
    let room = status.x - GAP - clock.right() - GAP - frame;
    let tray_icons = w.tray_icons.min((room / TRAY_CELL).max(0.0) as usize);
    let tray_width = frame + tray_icons as f32 * TRAY_CELL;
    let tray = (room >= 0.0 && (tray_icons > 0 || w.chevron)).then(|| pill(status.x - GAP - tray_width, tray_width));

    Layout { media, clock, tray, tray_icons, status }
}

/// The pill at the left, at most `room` wide.
fn song(room: f32, texts: Texts) -> Option<Song> {
    let alone = COVER + 2.0 * COVER_PAD;
    if room < alone {
        return None;
    }
    let (title, artist) = (texts.title.ceil(), texts.artist.ceil());
    let space = room - COVER_PAD - COVER - COVER_GAP - END_PAD;
    let (got_title, got_artist) = share(space, title.min(TITLE_MAX), artist.min(ARTIST_MAX));

    let cell = |x: f32, w: f32| (w > 0.0).then(|| Rect::new(x, TOP, w, HEIGHT));
    let title_cell = cell(MARGIN + COVER_PAD + COVER + COVER_GAP, got_title);
    let dot = title_cell.filter(|_| got_artist > 0.0).and_then(|t| cell(t.right(), DOT));
    let artist_cell = dot.and_then(|d| cell(d.right(), got_artist));
    let end = artist_cell.or(title_cell).map(|last| last.right() + END_PAD);
    Some(Song {
        pill: Rect::new(MARGIN, TOP, end.map_or(alone, |end| end - MARGIN), HEIGHT),
        cover: Rect::new(MARGIN + COVER_PAD, TOP + COVER_PAD, COVER, COVER),
        title: title_cell,
        dot,
        artist: artist_cell,
        cut: got_title < title || got_artist < artist,
    })
}

/// How wide the title and the artist get in `space`. 0 leaves one out.
fn share(space: f32, title: f32, artist: f32) -> (f32, f32) {
    let readable = |got: f32, wanted: f32| got >= wanted.min(MIN_TEXT);
    if artist > 0.0 {
        let both = space - DOT;
        // The artist is sure of a third, and has more if the title leaves it.
        let got_artist = artist.min((both / 3.0).floor().max(both - title));
        let got_title = title.min(both - got_artist);
        if readable(got_title, title) && readable(got_artist, artist) {
            return (got_title, got_artist);
        }
    }
    let got = title.min(space);
    (if readable(got, title) { got } else { 0.0 }, 0.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SONG: Texts = Texts { title: 210.0, artist: 120.0 };
    const LONG: Texts = Texts { title: 900.0, artist: 700.0 };
    /// A song, the short date and a full right side.
    const FULL: Wanted = Wanted { media: Some(SONG), clock: 110.0, chevron: true, tray_icons: 5, status_items: 4 };
    const ALONE: f32 = COVER + 2.0 * COVER_PAD;

    fn widths(s: Song) -> (f32, f32) {
        (s.title.map_or(0.0, |r| r.w), s.artist.map_or(0.0, |r| r.w))
    }

    #[test]
    fn everything_has_its_full_size_on_wide_monitors() {
        for width in [2560.0, 1920.0] {
            let l = layout(width, &FULL);
            let song = l.media.unwrap();
            assert_eq!((song.pill.x, widths(song), song.cut), (12.0, (210.0, 120.0), false));
            assert_eq!(song.pill.right(), song.artist.unwrap().right() + END_PAD);
            assert_eq!((song.cover.x - song.pill.x, song.cover.y - song.pill.y), (COVER_PAD, COVER_PAD));
            assert_eq!((song.pill.y, song.pill.bottom()), (12.0, BAR - 2.0));
            assert_eq!(l.clock.x + l.clock.w / 2.0, width / 2.0);
            assert_eq!(l.tray_icons, 5);
            assert_eq!(l.status.right(), width - 12.0);
            assert_eq!((l.clock.y, l.clock.bottom()), (12.0, BAR - 2.0));
        }
    }

    #[test]
    fn very_long_texts_stop_growing_and_are_cut() {
        let song = layout(2560.0, &Wanted { media: Some(LONG), ..FULL }).media.unwrap();
        assert_eq!((widths(song), song.cut), ((TITLE_MAX, ARTIST_MAX), true));
    }

    #[test]
    fn portrait_keeps_both_but_shorter() {
        let l = layout(1080.0, &Wanted { media: Some(LONG), ..FULL });
        let song = l.media.unwrap();
        let (title, artist) = widths(song);
        assert!(title >= 2.0 * artist - 1.0 && artist > 100.0, "{title} {artist}");
        assert!((0.0..2.0).contains(&(l.clock.x - GAP - song.pill.right())), "the space is used");
        assert!(song.cut);
    }

    #[test]
    fn what_one_leaves_the_other_gets() {
        let got = |title, artist| share(324.0, title, artist);
        assert_eq!(got(100.0, 80.0), (100.0, 80.0));
        assert_eq!(got(300.0, 40.0), (260.0, 40.0), "a short artist stays whole");
        assert_eq!(got(90.0, 300.0), (90.0, 210.0), "so does a short title");
        assert_eq!(got(300.0, 180.0), (200.0, 100.0));
    }

    #[test]
    fn what_goes_first() {
        let texts = Texts { title: 200.0, artist: 150.0 };
        let shown = |room| song(room, texts).map(|s| (s.title.is_some(), s.artist.is_some(), s.cut));
        assert_eq!(shown(800.0), Some((true, true, false)));
        assert_eq!(shown(300.0), Some((true, true, true)));
        assert_eq!(shown(150.0), Some((true, false, true)), "the artist first");
        assert_eq!(shown(90.0), Some((false, false, true)), "then the title");
        assert_eq!(shown(ALONE - 1.0), None);
        assert_eq!(song(90.0, texts).unwrap().pill.w, ALONE, "the cover stays");
        // Short texts are readable however short they are.
        assert!(!song(ALONE + 60.0, Texts { title: 20.0, artist: 0.0 }).unwrap().cut);
    }

    #[test]
    fn what_follows_a_cut_text_moves_up() {
        let s = song(400.0, LONG).unwrap();
        let (title, artist) = widths(s);
        let closed = s.close_up(title - 7.0, artist - 3.0);
        assert_eq!(widths(closed), (title - 7.0, artist - 3.0));
        assert_eq!(closed.dot.unwrap().x, closed.title.unwrap().right());
        assert_eq!(closed.artist.unwrap().x, closed.dot.unwrap().right());
        assert_eq!(closed.pill.right(), closed.artist.unwrap().right() + END_PAD);
        assert_eq!(s.close_up(title, artist), s, "whole texts fill their places");
        let cover_only = song(ALONE, LONG).unwrap();
        assert_eq!(cover_only.close_up(0.0, 0.0), cover_only);
    }

    #[test]
    fn no_artist_no_dot() {
        let s = song(500.0, Texts { title: 100.0, artist: 0.0 }).unwrap();
        assert_eq!((s.dot, s.artist, s.cut), (None, None, false));
        assert_eq!(s.pill.right(), s.title.unwrap().right() + END_PAD);
    }

    #[test]
    fn nothing_overlaps_at_any_width() {
        let short = Texts { title: 20.0, artist: 0.0 };
        for width in (700..2600).step_by(7) {
            for clock in [110.0, 244.0] {
                for tray_icons in [0, 3, 60] {
                    for media in [None, Some(SONG), Some(LONG), Some(short)] {
                        let wanted = Wanted { media, clock, tray_icons, ..FULL };
                        let l = layout(width as f32, &wanted);
                        let pills = [l.media.map(|s| s.pill), Some(l.clock), l.tray, Some(l.status)];
                        let pills: Vec<Rect> = pills.into_iter().flatten().collect();
                        assert!(pills.windows(2).all(|p| p[0].right() + GAP <= p[1].x), "{width}: {pills:?}");
                        assert!(pills[0].x >= MARGIN && l.status.right() == width as f32 - MARGIN);
                        assert!(pills.iter().all(|p| p.x.fract() == 0.0 && p.w.fract() == 0.0), "sharp edges");
                        if let Some(s) = l.media {
                            let inside = [Some(s.cover), s.title, s.dot, s.artist];
                            let inside: Vec<Rect> = inside.into_iter().flatten().collect();
                            assert!(inside.windows(2).all(|p| p[0].right() <= p[1].x), "{width}: {inside:?}");
                            assert!(inside.iter().all(|r| r.x >= s.pill.x && r.right() <= s.pill.right()));
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn the_tray_takes_what_fits() {
        let portrait = layout(1080.0, &Wanted { tray_icons: 30, ..FULL });
        assert!((10..14).contains(&portrait.tray_icons), "{}", portrait.tray_icons);
        assert_eq!(layout(2560.0, &Wanted { tray_icons: 30, ..FULL }).tray_icons, 30);
        let empty = Wanted { tray_icons: 0, chevron: false, ..FULL };
        assert_eq!(layout(1080.0, &empty).tray, None);
        let all_hidden = layout(1080.0, &Wanted { tray_icons: 0, ..FULL });
        assert_eq!(all_hidden.tray.unwrap().w, 2.0 * PAD + TRAY_CELL, "the chevron is still there");
    }
}
