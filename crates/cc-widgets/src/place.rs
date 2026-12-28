//! Where widgets are. All of it in physical pixels on the desktop.

use cc_core::theme::MARGIN;
use cc_core::{Monitor, PxRect};

/// Between widgets, and above and below them to what bars leave free. To the sides it is [`MARGIN`], in line with the
/// pills on the bar. In logical pixels, like [`REACH`].
const GAP: f32 = 16.0;
/// How near an edge has to come to snap.
const REACH: f32 = 10.0;

/// A widget that needs a place.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Wanted {
    /// Where the user has put its top left corner. `None` takes the first place that is free.
    pub at: Option<(i32, i32)>,
    /// In logical pixels.
    pub size: (f32, f32),
}

/// A place for each of them, in the same order, and which monitor it is on. The places the user chose stay what they
/// are: whoever cannot be there now, because a monitor is gone or another widget has grown, goes back once it can.
pub fn arrange(wanted: &[Wanted], monitors: &[Monitor]) -> Vec<(PxRect, usize)> {
    // From top to bottom, so that a widget that grows pushes down what is below it.
    let mut order: Vec<usize> = (0..wanted.len()).collect();
    order.sort_by_key(|&i| wanted[i].at.map_or((1, 0, 0), |(x, y)| (0, y, x)));
    let mut places = vec![(PxRect::default(), 0); wanted.len()];
    let mut taken = Vec::new();
    for i in order {
        let on = home(&wanted[i], monitors);
        let Some(monitor) = monitors.get(on) else { continue };
        let (w, h) = scaled(wanted[i].size, monitor.scale);
        let (margin, gap) = (px(MARGIN, monitor), px(GAP, monitor));
        let first = (monitor.work.x.saturating_add(margin), monitor.work.y.saturating_add(gap));
        let (x, y) = wanted[i].at.unwrap_or(first);
        let rect = make_room(inside(PxRect::new(x, y, w, h), monitor.work), &taken, monitor);
        taken.push(rect);
        places[i] = (rect, on);
    }
    places
}

/// Where a widget goes that is being dragged to `rect` with the pointer on `monitor`: in line with the `others` and
/// the edges, if it is near enough.
pub fn snap(rect: PxRect, others: &[PxRect], monitor: &Monitor) -> PxRect {
    let (margin, gap, work) = (px(MARGIN, monitor), px(GAP, monitor), monitor.work);
    let (mut xs, mut ys) = (vec![work.x + margin, work.right() - margin - rect.w], vec![work.y + gap]);
    ys.push(work.bottom() - gap - rect.h);
    for o in others {
        xs.extend([o.x, o.right() - rect.w, o.right() + gap, o.x - gap - rect.w]);
        ys.extend([o.y, o.bottom() - rect.h, o.bottom() + gap, o.y - gap - rect.h]);
    }
    let reach = px(REACH, monitor);
    let nearest = |at: i32, lines: &[i32]| {
        let near = lines.iter().copied().filter(|line| line.abs_diff(at) <= reach.unsigned_abs());
        near.min_by_key(|line| line.abs_diff(at)).unwrap_or(at)
    };
    inside(PxRect { x: nearest(rect.x, &xs), y: nearest(rect.y, &ys), ..rect }, work)
}

/// The place for a widget that was let go at `rect`: there, or as near as the `others` allow.
pub fn drop_at(rect: PxRect, others: &[PxRect], monitor: &Monitor) -> PxRect {
    make_room(inside(rect, monitor.work), others, monitor)
}

/// The monitor at a point of the desktop, or the nearest one.
pub fn monitor_at(x: i32, y: i32, monitors: &[Monitor]) -> usize {
    nearest(PxRect::new(x, y, 1, 1), monitors)
}

pub fn scaled((w, h): (f32, f32), scale: f32) -> (i32, i32) {
    ((w * scale).round() as i32, (h * scale).round() as i32)
}

fn px(logical: f32, monitor: &Monitor) -> i32 {
    (logical * monitor.scale).round() as i32
}

/// The monitor a widget belongs to.
fn home(wanted: &Wanted, monitors: &[Monitor]) -> usize {
    let Some((x, y)) = wanted.at else { return 0 };
    let area = |i: usize, m: &Monitor| {
        let (w, h) = scaled(wanted.size, m.scale);
        (overlap(PxRect::new(x, y, w, h), m.rect), std::cmp::Reverse(i))
    };
    let most = monitors.iter().enumerate().map(|(i, m)| (area(i, m), i)).max();
    match most {
        Some(((area, _), i)) if area > 0 => i,
        _ => nearest(PxRect::new(x, y, 1, 1), monitors),
    }
}

/// The monitor that is the shortest way from `r`. The first one of several.
fn nearest(r: PxRect, monitors: &[Monitor]) -> usize {
    let away = |from: i32, start: i32, end: i32| {
        let (from, start, end) = (i64::from(from), i64::from(start), i64::from(end));
        (start - from).max(from - (end - 1)).max(0)
    };
    let far = |m: &Monitor| {
        let (dx, dy) = (away(r.x, m.rect.x, m.rect.right()), away(r.y, m.rect.y, m.rect.bottom()));
        dx + dy
    };
    monitors.iter().enumerate().min_by_key(|(_, m)| far(m)).map_or(0, |(i, _)| i)
}

/// Moved so that all of it is in `work`, or its top left if it is too large.
fn inside(r: PxRect, work: PxRect) -> PxRect {
    let fit = |at: i32, size: i32, start: i32, room: i32| at.min(start + room - size).max(start);
    PxRect { x: fit(r.x, r.w, work.x, work.w), y: fit(r.y, r.h, work.y, work.h), ..r }
}

/// In pixels. Coordinates come from a file that anybody can edit, so they may be anything.
fn overlap(a: PxRect, b: PxRect) -> i64 {
    let side = |a: i32, aw: i32, b: i32, bw: i32| {
        let (a, aw, b, bw) = (i64::from(a), i64::from(aw), i64::from(b), i64::from(bw));
        ((a + aw).min(b + bw) - a.max(b)).max(0)
    };
    side(a.x, a.w, b.x, b.w) * side(a.y, a.h, b.y, b.h)
}

/// `rect`, or the nearest place beside what is in its way. If there is none, it lies on top.
fn make_room(rect: PxRect, taken: &[PxRect], monitor: &Monitor) -> PxRect {
    let free = |r: &PxRect| taken.iter().all(|t| overlap(*r, *t) == 0);
    if free(&rect) {
        return rect;
    }
    let gap = px(GAP, monitor);
    let (mut xs, mut ys) = (vec![rect.x], vec![rect.y]);
    for t in taken {
        xs.extend([t.right() + gap, t.x - gap - rect.w]);
        ys.extend([t.bottom() + gap, t.y - gap - rect.h]);
    }
    let all = ys.iter().flat_map(|&y| xs.iter().map(move |&x| PxRect { x, y, ..rect }));
    let there = all.filter(|r| free(r) && inside(*r, monitor.work) == *r);
    there.min_by_key(|r| r.x.abs_diff(rect.x) + r.y.abs_diff(rect.y)).unwrap_or(rect)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// With a bar of 40 at the top.
    fn monitor(x: i32, y: i32, w: i32, h: i32, scale: f32) -> Monitor {
        let (rect, work) = (PxRect::new(x, y, w, h), PxRect::new(x, y + 40, w, h - 40));
        Monitor { handle: 0, rect, work, scale, primary: x == 0 }
    }
    fn main() -> Monitor {
        monitor(0, 0, 1920, 1080, 1.0)
    }
    fn left() -> Monitor {
        monitor(-2560, 0, 2560, 1440, 2.0)
    }
    fn at(x: i32, y: i32, w: f32, h: f32) -> Wanted {
        Wanted { at: Some((x, y)), size: (w, h) }
    }
    fn anywhere(w: f32, h: f32) -> Wanted {
        Wanted { at: None, size: (w, h) }
    }
    fn rects(wanted: &[Wanted], monitors: &[Monitor]) -> Vec<PxRect> {
        arrange(wanted, monitors).into_iter().map(|p| p.0).collect()
    }

    #[test]
    fn new_widgets_line_up_at_the_top_left() {
        let places = rects(&[anywhere(340.0, 220.0), anywhere(340.0, 136.0)], &[main(), left()]);
        assert_eq!(places, [PxRect::new(12, 56, 340, 220), PxRect::new(12, 292, 340, 136)]);
        // Below each other only as far as there is room.
        let places = rects(&[anywhere(340.0, 600.0), anywhere(340.0, 500.0)], &[main()]);
        assert_eq!(places[1], PxRect::new(368, 56, 340, 500));
        // Whoever has a place keeps it.
        let places = rects(&[anywhere(340.0, 220.0), at(12, 56, 340.0, 136.0)], &[main()]);
        assert_eq!(places, [PxRect::new(12, 208, 340, 220), PxRect::new(12, 56, 340, 136)]);
    }

    #[test]
    fn a_place_on_another_monitor_uses_its_scale() {
        let places = arrange(&[at(-1000, 500, 340.0, 136.0)], &[main(), left()]);
        assert_eq!(places, [(PxRect::new(-1000, 500, 680, 272), 1)]);
    }

    #[test]
    fn what_would_be_off_screen_is_moved_onto_it() {
        // The monitor on the left is gone.
        assert_eq!(rects(&[at(-1000, 500, 340.0, 136.0)], &[main()]), [PxRect::new(0, 500, 340, 136)]);
        // The resolution is lower than it was.
        assert_eq!(rects(&[at(2000, 1300, 340.0, 136.0)], &[main()]), [PxRect::new(1580, 944, 340, 136)]);
        // Under the bar.
        assert_eq!(rects(&[at(100, 0, 340.0, 136.0)], &[main()]), [PxRect::new(100, 40, 340, 136)]);
        for (x, y) in [(i32::MIN, i32::MIN), (i32::MAX, i32::MAX), (i32::MIN, i32::MAX)] {
            for r in rects(&[at(x, y, 340.0, 136.0), at(x, y, 340.0, 136.0)], &[main(), left()]) {
                assert!(overlap(r, main().rect) + overlap(r, left().rect) > 0, "{r:?}");
            }
        }
        // Larger than the monitor: its top left shows.
        assert_eq!(rects(&[at(50, 60, 3000.0, 2000.0)], &[main()]), [PxRect::new(0, 40, 3000, 2000)]);
        // No monitor at all, as during a change of displays.
        assert_eq!(rects(&[at(0, 0, 340.0, 136.0)], &[]), [PxRect::default()]);
    }

    #[test]
    fn two_that_end_up_at_the_same_place_do_not_cover_each_other() {
        let places = rects(&[at(-1000, 500, 340.0, 136.0), at(0, 500, 340.0, 136.0)], &[main()]);
        assert_eq!(overlap(places[0], places[1]), 0, "{places:?}");
    }

    #[test]
    fn a_widget_that_grows_pushes_and_lets_go_again() {
        let wanted = |h| [at(24, 60, 340.0, h), at(24, 296, 340.0, 136.0)];
        assert_eq!(rects(&wanted(220.0), &[main()])[1].y, 296);
        assert_eq!(rects(&wanted(300.0), &[main()])[1].y, 60 + 300 + 16);
        assert_eq!(rects(&wanted(220.0), &[main()])[1].y, 296);
        // At the bottom there is nothing below, so it goes to the side.
        let places = rects(&[at(24, 500, 340.0, 420.0), at(24, 930, 340.0, 136.0)], &[main()]);
        assert_eq!((places[0].y, overlap(places[0], places[1])), (500, 0));
    }

    #[test]
    fn edges_snap_when_they_are_near() {
        let other = PxRect::new(400, 300, 340, 220);
        let to = |x, y| {
            let r = snap(PxRect::new(x, y, 340, 136), &[other], &main());
            (r.x, r.y)
        };
        assert_eq!(to(900, 700), (900, 700), "nothing near");
        assert_eq!(to(9, 63), (12, 56), "the corner");
        assert_eq!(to(1920 - 340 - 20, 1080 - 136 - 8), (1568, 928));
        assert_eq!(to(406, 530), (400, 536), "below the other, in line with it");
        assert_eq!(to(750, 391), (756, 384), "beside it, with the lower edges in line");
        assert_eq!(to(-300, -50), (0, 40), "it stays on the screen");
    }

    #[test]
    fn dropped_on_another_it_goes_beside_it() {
        let other = PxRect::new(400, 300, 340, 220);
        let drop = |x, y| drop_at(PxRect::new(x, y, 340, 136), &[other], &main());
        assert_eq!(drop(420, 480), PxRect::new(420, 536, 340, 136));
        assert_eq!(drop(700, 350), PxRect::new(756, 350, 340, 136));
        assert_eq!(drop(400, 520), PxRect::new(400, 520, 340, 136), "touching is fine");
        // Nowhere to go.
        let wall = PxRect::new(0, 40, 1920, 1040);
        assert_eq!(drop_at(PxRect::new(5, 50, 340, 136), &[wall], &main()), PxRect::new(5, 50, 340, 136));
    }

    #[test]
    fn the_monitor_under_the_pointer() {
        let monitors = [main(), left()];
        let on = |x, y| monitor_at(x, y, &monitors);
        assert_eq!((on(0, 0), on(-1, 0), on(1919, 1079), on(-100, 1439)), (0, 1, 0, 1));
        assert_eq!((on(5000, 5000), on(-9000, 0)), (0, 1), "outside of all of them");
    }
}
