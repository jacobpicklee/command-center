//! Where everything on the bar goes. Pure, in logical pixels.
//!
//! The clock stays in the exact middle and never shrinks. Each side has what is left of its half:
//! - Left: the longer title shrinks first, then both. When they get too short to read, the media title
//!   goes, then the window, then the media buttons.
//! - Right: the status icons always stay. Tray icons that do not fit are left out, hidden ones first.

use cc_core::Rect;

/// Pills are `HEIGHT` high and start `TOP` below the edge of the screen; the bar ends 2 px below them.
pub const BAR: f32 = 46.0;
const TOP: f32 = 12.0;
const HEIGHT: f32 = 32.0;
const MARGIN: f32 = 12.0;
const GAP: f32 = 8.0;
/// A title narrower than this says nothing.
const MIN_TITLE: f32 = 56.0;

/// Space around things inside a pill.
pub const PAD: f32 = 4.0;
pub const TEXT_PAD: f32 = 10.0;
pub const MEDIA_BUTTON: f32 = 26.0;
pub const WINDOW_ICON: f32 = 16.0 + 8.0;
pub const TRAY_CELL: f32 = 24.0;
pub const STATUS_CELL: f32 = 30.0;

/// Widths of the texts, and what there is to show.
#[derive(Clone, Copy, Debug, Default)]
pub struct Wanted {
    pub media: Option<f32>,
    pub window: Option<f32>,
    pub clock: f32,
    pub chevron: bool,
    pub tray_icons: usize,
    pub status_items: usize,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Layout {
    /// Without space for a title, only the buttons are shown.
    pub media: Option<Rect>,
    pub window: Option<Rect>,
    pub clock: Rect,
    pub tray: Option<Rect>,
    /// How many tray icons fit, counted from the right.
    pub tray_icons: usize,
    pub status: Rect,
}

const MEDIA_BUTTONS: f32 = 2.0 * PAD + 3.0 * MEDIA_BUTTON;
const MEDIA_TITLE: f32 = MEDIA_BUTTONS + TEXT_PAD;
const WINDOW: f32 = 2.0 * TEXT_PAD + WINDOW_ICON;

pub fn layout(width: f32, w: &Wanted) -> Layout {
    let pill = |x: f32, w: f32| Rect::new(x, TOP, w, HEIGHT);
    let clock_width = w.clock.ceil() + 2.0 * TEXT_PAD;
    let clock = pill(((width - clock_width) / 2.0).floor(), clock_width);

    let (media, window) = left(clock.x - GAP - MARGIN, w.media.map(f32::ceil), w.window.map(f32::ceil));
    let media = media.map(|w| pill(MARGIN, w));
    let window = window.map(|w| pill(media.map_or(MARGIN, |m| m.right() + GAP), w));

    let status_width = 2.0 * PAD + w.status_items as f32 * STATUS_CELL;
    let status = pill(width - MARGIN - status_width, status_width);
    let frame = 2.0 * PAD + if w.chevron { TRAY_CELL } else { 0.0 };
    let room = status.x - GAP - clock.right() - GAP - frame;
    let tray_icons = w.tray_icons.min((room / TRAY_CELL).max(0.0) as usize);
    let tray_width = frame + tray_icons as f32 * TRAY_CELL;
    let tray = (room >= 0.0 && (tray_icons > 0 || w.chevron)).then(|| pill(status.x - GAP - tray_width, tray_width));

    Layout { media, window, clock, tray, tray_icons, status }
}

/// The widths of the media and window pills, given the widths of their titles.
fn left(room: f32, media: Option<f32>, window: Option<f32>) -> (Option<f32>, Option<f32>) {
    let readable = |got: f32, wanted: f32| got >= wanted.min(MIN_TITLE);
    match (media, window) {
        (Some(m), Some(w)) => {
            let (got_m, got_w) = share(room - MEDIA_TITLE - GAP - WINDOW, m, w);
            if readable(got_m, m) && readable(got_w, w) {
                return (Some(MEDIA_TITLE + got_m), Some(WINDOW + got_w));
            }
            let got_w = w.min(room - MEDIA_BUTTONS - GAP - WINDOW);
            if readable(got_w, w) {
                return (Some(MEDIA_BUTTONS), Some(WINDOW + got_w));
            }
            left(room, media, None)
        }
        (Some(m), None) => {
            let got = m.min(room - MEDIA_TITLE);
            let width = if readable(got, m) { MEDIA_TITLE + got } else { MEDIA_BUTTONS };
            ((width <= room).then_some(width), None)
        }
        (None, Some(w)) => {
            let got = w.min(room - WINDOW);
            (None, readable(got, w).then_some(WINDOW + got))
        }
        (None, None) => (None, None),
    }
}

/// Splits `room` so that the longer one gives way first.
fn share(room: f32, a: f32, b: f32) -> (f32, f32) {
    let half = (room / 2.0).floor();
    if a + b <= room {
        (a, b)
    } else if a <= half {
        (a, room - a)
    } else if b <= half {
        (room - b, b)
    } else {
        (half, half)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 25 and 36 characters of 14 px text, and the short date.
    const FULL: Wanted =
        Wanted { media: Some(219.0), window: Some(311.0), clock: 110.0, chevron: true, tray_icons: 5, status_items: 4 };

    #[test]
    fn everything_has_its_full_size_on_wide_monitors() {
        for width in [2560.0, 1920.0] {
            let l = layout(width, &FULL);
            let (media, window) = (l.media.unwrap(), l.window.unwrap());
            assert_eq!((media.x, media.w), (12.0, MEDIA_TITLE + 219.0));
            assert_eq!(window.w, WINDOW + 311.0);
            assert_eq!(window.x, media.right() + GAP);
            assert_eq!(l.clock.x + l.clock.w / 2.0, width / 2.0);
            assert_eq!(l.tray_icons, 5);
            assert_eq!(l.status.right(), width - 12.0);
            assert_eq!((l.clock.y, l.clock.bottom()), (12.0, BAR - 2.0));
        }
    }

    #[test]
    fn portrait_keeps_both_titles_but_shorter() {
        let l = layout(1080.0, &FULL);
        let (media, window) = (l.media.unwrap(), l.window.unwrap());
        assert!(media.w - MEDIA_TITLE > 100.0 && window.w - WINDOW > 100.0);
        assert!((0.0..2.0).contains(&(l.clock.x - GAP - window.right())), "the space is used");
        // With nothing playing, the window has room for its whole title.
        assert_eq!(layout(1080.0, &Wanted { media: None, ..FULL }).window.unwrap().w, WINDOW + 311.0);
        // A short title keeps its size and the long one gives way.
        let short = layout(1080.0, &Wanted { media: Some(40.0), ..FULL });
        assert_eq!(short.media.unwrap().w, MEDIA_TITLE + 40.0);
    }

    #[test]
    fn what_goes_first_on_the_left() {
        let shown = |room| {
            let (m, w) = left(room, Some(200.0), Some(300.0));
            (m.is_some_and(|m| m > MEDIA_BUTTONS), w.is_some(), m.is_some())
        };
        assert_eq!(shown(800.0), (true, true, true));
        assert_eq!(shown(250.0), (false, true, true), "media title first");
        assert_eq!(shown(180.0), (true, false, true), "then the window, which leaves room for the media title");
        assert_eq!(shown(100.0), (false, false, true));
        assert_eq!(shown(50.0), (false, false, false));
    }

    #[test]
    fn nothing_overlaps_at_any_width() {
        for width in (700..2600).step_by(7) {
            for clock in [110.0, 244.0] {
                for tray_icons in [0, 3, 60] {
                    for (media, window) in [(None, None), (Some(219.0), Some(311.0)), (Some(20.0), None)] {
                        let wanted = Wanted { media, window, clock, tray_icons, ..FULL };
                        let l = layout(width as f32, &wanted);
                        let pills = [l.media, l.window, Some(l.clock), l.tray, Some(l.status)];
                        let pills: Vec<Rect> = pills.into_iter().flatten().collect();
                        assert!(pills.windows(2).all(|p| p[0].right() + GAP <= p[1].x), "{width}: {pills:?}");
                        assert!(pills[0].x >= MARGIN && l.status.right() == width as f32 - MARGIN);
                        assert!(pills.iter().all(|p| p.x.fract() == 0.0 && p.w.fract() == 0.0), "sharp edges");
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
