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

/// `text`, or as much of its start as `fits` with "…" behind it.
pub fn shorten(text: &str, fits: impl Fn(&str) -> bool) -> String {
    if fits(text) {
        return text.to_string();
    }
    let ends: Vec<usize> = text.char_indices().map(|(i, _)| i).collect();
    let cut = |end: usize| format!("{}…", text[..end].trim_end());
    let fitting = ends.partition_point(|&end| fits(&cut(end)));
    cut(ends.get(fitting.saturating_sub(1)).copied().unwrap_or(0))
}

/// The title and the artist in full, on the four lines a tip has. `fits` says whether a line is narrow
/// enough; what is left over stays in the last line of each, where the tip cuts it.
pub fn whole(title: &str, artist: &str, fits: impl Fn(&str) -> bool) -> String {
    let artist = one_line(artist);
    let under = if artist.is_empty() { Vec::new() } else { wrap(&artist, 2, &fits) };
    let mut lines = wrap(&one_line(title), 4 - under.len(), &fits);
    lines.extend(under);
    lines.join("\n")
}

/// At most `max` lines, broken at spaces where there are any.
fn wrap(text: &str, max: usize, fits: impl Fn(&str) -> bool) -> Vec<String> {
    let mut rest = text;
    let mut lines = Vec::new();
    while lines.len() + 1 < max && !rest.is_empty() && !fits(rest) {
        let ends: Vec<usize> = rest.char_indices().map(|(i, c)| i + c.len_utf8()).collect();
        // The longest start that fits, and at least one character.
        let fitting = ends.partition_point(|&end| fits(&rest[..end]));
        let Some(&end) = ends.get(fitting.saturating_sub(1)) else { break };
        let (head, tail) = rest.split_at(end);
        let at = if tail.starts_with(' ') { end } else { head.rfind(' ').unwrap_or(end) };
        let (line, more) = rest.split_at(at);
        lines.push(line.trim_end().to_string());
        rest = more.trim_start();
    }
    if !rest.is_empty() {
        lines.push(rest.to_string());
    }
    lines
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

    #[test]
    fn shortening_keeps_what_fits() {
        let fits = |line: &str| line.chars().count() <= 5;
        assert_eq!(shorten("short", fits), "short");
        assert_eq!(shorten("shorter", fits), "shor…");
        assert_eq!(shorten("one two", fits), "one…", "no space before the dots");
        assert_eq!(shorten("ünïcödé", fits), "ünïc…");
        assert_eq!(shorten("abc", |_| false), "…");
        assert_eq!(shorten("", |_| false), "…");
    }

    #[test]
    fn a_tip_has_both_in_full() {
        let fits = |line: &str| line.chars().count() <= 10;
        assert_eq!(whole("Short", "A band", fits), "Short\nA band");
        assert_eq!(whole("Short", " ", fits), "Short");
        assert_eq!(whole("one two three four", "A band", fits), "one two\nthree four\nA band");
        assert_eq!(whole("abcdefghijklm", "", fits), "abcdefghij\nklm", "a word longer than a line");
        assert_eq!(whole("ünïcödé ✓✓✓✓", "", fits), "ünïcödé\n✓✓✓✓");
        let long = "word ".repeat(20);
        let tip = whole(&long, &long, fits);
        assert_eq!(tip.lines().count(), 4, "the rest stays in the last lines");
        assert_eq!(tip.split_whitespace().count(), 40, "nothing is lost");
        assert_eq!(whole("abc", "", |_| false), "a\nb\nc", "it ends even if nothing fits");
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
