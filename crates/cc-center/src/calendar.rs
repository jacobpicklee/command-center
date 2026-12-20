//! Dates, the month grid and its picture. Plain arithmetic on the Gregorian calendar.

use crate::locale::Names;
use cc_core::theme::*;
use cc_core::{Canvas, Id, Rect, Style};

pub const PREVIOUS: Id = 10;
pub const NEXT: Id = 11;
pub const THIS_MONTH: Id = 12;

const TITLE: f32 = 34.0;
const DAY_NAMES: f32 = 24.0;
const WEEK: f32 = 28.0;
/// Always six weeks, so the panel does not change size from month to month.
pub const HEIGHT: f32 = TITLE + DAY_NAMES + 6.0 * WEEK;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Date {
    pub year: i32,
    /// 1 to 12.
    pub month: u32,
    pub day: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Month {
    pub year: i32,
    pub month: u32,
}

impl Month {
    pub fn of(date: Date) -> Month {
        Month { year: date.year, month: date.month }
    }

    pub fn plus(self, months: i32) -> Month {
        let n = self.year * 12 + self.month as i32 - 1 + months;
        Month { year: n.div_euclid(12), month: n.rem_euclid(12) as u32 + 1 }
    }

    pub fn days(self) -> u32 {
        match self.month {
            4 | 6 | 9 | 11 => 30,
            2 if self.year % 4 == 0 && (self.year % 100 != 0 || self.year % 400 == 0) => 29,
            2 => 28,
            _ => 31,
        }
    }

    /// The weekday of the first, 0 is Monday. Sakamoto's method.
    fn starts_on(self) -> u32 {
        const SHIFT: [i32; 12] = [0, 3, 2, 5, 0, 3, 5, 1, 4, 6, 2, 4];
        let y = if self.month < 3 { self.year - 1 } else { self.year };
        let from_monday = y + y.div_euclid(4) - y.div_euclid(100) + y.div_euclid(400);
        (from_monday + SHIFT[(self.month as usize - 1) % 12]).rem_euclid(7) as u32
    }

    /// Six weeks starting on `first_day` (0 is Monday) that contain the whole month.
    pub fn grid(self, first_day: u32) -> [Date; 42] {
        let lead = (self.starts_on() + 7 - first_day % 7) % 7;
        let (before, after) = (self.plus(-1), self.plus(1));
        std::array::from_fn(|i| {
            let i = i as u32;
            let (month, day) = if i < lead {
                (before, before.days() - lead + i + 1)
            } else if i - lead < self.days() {
                (self, i - lead + 1)
            } else {
                (after, i - lead - self.days() + 1)
            };
            Date { year: month.year, month: month.month, day }
        })
    }
}

pub fn paint(c: &Canvas, mut r: Rect, month: Month, today: Date, names: &Names) {
    let mut top = r.take_top(TITLE);
    for (id, glyph) in [(NEXT, '\u{f054}'), (PREVIOUS, '\u{f053}')] {
        let button = top.take_right(32.0).center(28.0, 28.0);
        c.button(id, button);
        c.glyph(glyph, button, 11.0, SUBTEXT0);
    }
    let title = format!("{} {}", names.months[(month.month as usize - 1) % 12], month.year);
    let style = Style::new(14.0, TEXT).bold();
    if month != Month::of(today) {
        let width = c.measure(&title, &style) + 20.0;
        c.button(THIS_MONTH, Rect { w: width.min(top.w), ..top }.inset(0.0, 3.0));
    }
    c.text(&title, top.inset(10.0, 0.0), style);

    // Whole pixels, so every column is equally wide.
    let column = (r.w / 7.0).floor();
    let left = r.x + ((r.w - 7.0 * column) / 2.0).floor();
    let cell = |r: &Rect, i: usize| Rect::new(left + i as f32 * column, r.y, column, r.h);
    let line = r.take_top(DAY_NAMES);
    for i in 0..7 {
        let name = &names.days[(names.first_day as usize + i) % 7];
        c.text(name, cell(&line, i), Style::new(11.5, OVERLAY1).center());
    }
    let grid = month.grid(names.first_day);
    for week in grid.chunks(7) {
        let line = r.take_top(WEEK);
        for (i, date) in week.iter().enumerate() {
            let cell = cell(&line, i);
            let mut style = Style::new(12.5, SUBTEXT1).center();
            if *date == today {
                c.fill(cell.center(30.0, 24.0), RADIUS_SMALL, ACCENT);
                style = style.color(CRUST).bold();
            } else if date.month != month.month {
                style = style.color(SURFACE2);
            }
            c.text(&date.day.to_string(), cell, style);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const fn month(year: i32, month: u32) -> Month {
        Month { year, month }
    }

    #[test]
    fn months_wrap_around_the_year() {
        assert_eq!(month(2026, 12).plus(1), month(2027, 1));
        assert_eq!(month(2026, 1).plus(-1), month(2025, 12));
        assert_eq!(month(2026, 5).plus(-29), month(2023, 12));
    }

    #[test]
    fn leap_years() {
        let february = |y| month(y, 2).days();
        assert_eq!([2023, 2024, 1900, 2000].map(february), [28, 29, 28, 29]);
    }

    #[test]
    fn known_weekdays() {
        // Tuesday, Thursday, Saturday, Thursday.
        let known = [month(2026, 12), month(2026, 1), month(2000, 1), month(2024, 2)];
        assert_eq!(known.map(Month::starts_on), [1, 3, 5, 3]);
    }

    #[test]
    fn grids() {
        let monday_first = month(2026, 12).grid(0);
        assert_eq!(monday_first[0], Date { year: 2026, month: 11, day: 30 });
        assert_eq!(monday_first[1], Date { year: 2026, month: 12, day: 1 });
        assert_eq!(monday_first[41], Date { year: 2027, month: 1, day: 10 });
        assert_eq!(month(2026, 12).grid(6)[0].day, 29);
        // Starts exactly on the first day of the week.
        assert_eq!(month(2026, 6).grid(0)[0].day, 1);
        for m in 1..=12 {
            for first in 0..7 {
                let grid = month(2025, m).grid(first);
                assert_eq!(grid.iter().filter(|d| d.month == m).count() as u32, month(2025, m).days());
            }
        }
    }
}
