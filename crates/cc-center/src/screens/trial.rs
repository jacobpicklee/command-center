//! The small window that asks whether to keep a change after which nothing may be visible any more. Without an answer
//! the change goes away again.

use cc_core::theme::*;
use cc_core::{Canvas, Id, Look, Monitor, PxRect, Rect, Style};

pub const KEEP: Id = 1;
pub const BACK: Id = 2;
pub const SECONDS: u32 = 15;

pub const WIDTH: f32 = 420.0;
pub const HEIGHT: f32 = 138.0;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct View {
    /// What changed, as a sentence.
    pub title: String,
    /// Seconds until it goes back. `None` once that has failed.
    pub left: Option<u32>,
}

pub fn paint(v: &View, c: &Canvas) {
    c.panel();
    let mut r = c.bounds().inset(20.0, 16.0);
    c.text(&v.title, r.take_top(24.0), Style::new(14.5, TEXT).bold());
    let mut buttons = r.take_bottom(36.0);
    let text = match v.left {
        Some(1) => "Goes back in 1 second.".into(),
        Some(n) => format!("Goes back in {n} seconds."),
        None => "It did not come back. Use the buttons on the monitor.".into(),
    };
    c.text(&text, Rect { h: 24.0, ..r }, Style::new(12.5, SUBTEXT0));
    if v.left.is_some() {
        c.push(KEEP, buttons.take_left(120.0), '\u{f00c}', "Keep", Look::Primary);
        buttons.take_left(8.0);
        c.push(BACK, buttons.take_left(120.0), '\u{f0e2}', "Go back", Look::Plain);
    } else {
        c.push(BACK, buttons.take_left(120.0), '\u{f00c}', "OK", Look::Plain);
    }
}

/// Where to ask. After a new resolution that is the monitor itself: who can read it there can keep it. A monitor that
/// was switched away shows nothing, so then it is another one, if there is one.
pub fn place(monitors: &[Monitor], changed: (i32, i32), visible: bool) -> Option<&Monitor> {
    let holds = |m: &&Monitor| {
        let r = m.rect;
        (r.x..r.right()).contains(&changed.0) && (r.y..r.bottom()).contains(&changed.1)
    };
    let own = monitors.iter().find(holds);
    let other = monitors.iter().find(|m| !holds(m));
    if visible { own.or(other) } else { other.or(own) }
}

pub fn rect(monitor: &Monitor) -> PxRect {
    let px = |v: f32| (v * monitor.scale).round() as i32;
    let (work, w, h) = (monitor.work, px(WIDTH), px(HEIGHT));
    PxRect::new(work.x + (work.w - w) / 2, work.y + (work.h - h) / 3, w, h)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn asks_where_it_can_be_seen() {
        let monitor = |x, w, primary| {
            let rect = PxRect::new(x, 0, w, 1000);
            Monitor { handle: 0, rect, work: rect, scale: 1.0, primary }
        };
        let (main, left) = (monitor(0, 2000, true), monitor(-1000, 1000, false));
        let both = [main, left];
        assert_eq!(place(&both, (0, 0), true), Some(&main));
        assert_eq!(place(&both, (0, 0), false), Some(&left));
        assert_eq!(place(&both, (-1000, 0), false), Some(&main));
        assert_eq!(place(&both, (9999, 0), true), Some(&main), "the monitor has gone");
        assert_eq!(place(&both[..1], (0, 0), false), Some(&main), "there is no other");
        assert_eq!(place(&[], (0, 0), true), None);
        assert_eq!(rect(&left), PxRect::new(-710, 287, 420, 138));
    }
}
