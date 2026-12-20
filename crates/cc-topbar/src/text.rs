//! Titles, dates and sizes as they appear on the bar.

use windows::Win32::Foundation::SYSTEMTIME;

/// One line of at most `max` characters, ending in "…" if something is missing.
pub fn cut(text: &str, max: usize) -> String {
    let line = one_line(text);
    if line.chars().count() <= max {
        return line;
    }
    let start: String = line.chars().take(max).collect();
    format!("{}…", start.trim_end())
}

pub fn one_line(text: &str) -> String {
    let spaces: String = text.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
    spaces.trim().to_string()
}

const DAYS: [&str; 7] = ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"];
const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];

/// `Dec 20, 03:45`, or `Sunday, 20 December 2026`.
pub fn clock(t: &SYSTEMTIME, long: bool) -> String {
    let month = MONTHS.get((t.wMonth as usize).wrapping_sub(1)).copied().unwrap_or("");
    if long {
        let day = DAYS.get(t.wDayOfWeek as usize).copied().unwrap_or("");
        format!("{day}, {} {month} {}", t.wDay, t.wYear)
    } else {
        format!("{} {:02}, {:02}:{:02}", month.get(..3).unwrap_or(""), t.wDay, t.wHour, t.wMinute)
    }
}

/// Milliseconds until the minute changes, and a little more, as Windows timers can be early.
pub fn until_next_minute(t: &SYSTEMTIME) -> u64 {
    let into = u64::from(t.wSecond) * 1000 + u64::from(t.wMilliseconds);
    60_000u64.saturating_sub(into) + 20
}

/// `931 GB`, `1.8 TB`.
pub fn size(bytes: u64) -> String {
    let gb = bytes as f64 / f64::from(1u32 << 30);
    if gb >= 1000.0 {
        format!("{:.1} TB", gb / 1024.0)
    } else if gb >= 10.0 {
        format!("{gb:.0} GB")
    } else {
        format!("{gb:.1} GB")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cutting_counts_characters() {
        assert_eq!(cut("short", 5), "short");
        assert_eq!(cut("shorter", 5), "short…");
        assert_eq!(cut("four fives", 5), "four…", "no space before the dots");
        assert_eq!(cut("ünïcödé ✓✓", 8), "ünïcödé…");
        assert_eq!(cut("🎵🎵🎵", 2), "🎵🎵…");
        assert_eq!(cut(" two\r\nlines ", 20), "two  lines");
        assert_eq!(cut("", 5), "");
    }

    fn at(w_hour: u16, w_minute: u16, w_second: u16, w_milliseconds: u16) -> SYSTEMTIME {
        SYSTEMTIME {
            wYear: 2026,
            wMonth: 12,
            wDayOfWeek: 0,
            wDay: 20,
            wHour: w_hour,
            wMinute: w_minute,
            wSecond: w_second,
            wMilliseconds: w_milliseconds,
        }
    }

    #[test]
    fn clock_texts() {
        assert_eq!(clock(&at(3, 45, 10, 0), false), "Dec 20, 03:45");
        assert_eq!(clock(&at(3, 45, 10, 0), true), "Sunday, 20 December 2026");
        assert_eq!(clock(&SYSTEMTIME { wDay: 1, wMonth: 5, ..at(23, 0, 0, 0) }, false), "May 01, 23:00");
        assert_eq!(clock(&SYSTEMTIME::default(), false), " 00, 00:00", "a nonsense date does not panic");
    }

    #[test]
    fn the_timer_lands_just_after_the_minute() {
        assert_eq!(until_next_minute(&at(3, 45, 0, 0)), 60_020);
        assert_eq!(until_next_minute(&at(3, 45, 59, 999)), 21);
        assert_eq!(until_next_minute(&at(3, 45, 30, 500)), 29_520);
    }

    #[test]
    fn sizes() {
        let gb = 1u64 << 30;
        let texts = [0, 3 * gb / 2, 931 * gb, 1863 * gb].map(size);
        assert_eq!(texts, ["0.0 GB", "1.5 GB", "931 GB", "1.8 TB"]);
    }
}
