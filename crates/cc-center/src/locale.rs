//! What Windows knows about the user's calendar: names, the first day of the week and the local date.

use crate::calendar::Date;
use std::time::{SystemTime, UNIX_EPOCH};
use windows::Win32::Foundation::{FILETIME, SYSTEMTIME};
use windows::Win32::Globalization::{
    GetLocaleInfoEx, LOCALE_IFIRSTDAYOFWEEK, LOCALE_SABBREVMONTHNAME1, LOCALE_SMONTHNAME1, LOCALE_SSHORTESTDAYNAME1,
};
use windows::Win32::System::SystemInformation::GetLocalTime;
use windows::Win32::System::Time::{FileTimeToSystemTime, SystemTimeToTzSpecificLocalTime};
use windows::core::PCWSTR;

pub struct Names {
    /// 0 is Monday.
    pub first_day: u32,
    /// As short as they come, Monday first.
    pub days: [String; 7],
    pub months: [String; 12],
    pub short_months: [String; 12],
}

impl Names {
    /// In the user's regional format.
    pub fn read() -> Names {
        Names {
            first_day: info(LOCALE_IFIRSTDAYOFWEEK).parse().unwrap_or(0) % 7,
            days: std::array::from_fn(|i| info(LOCALE_SSHORTESTDAYNAME1 + i as u32)),
            months: std::array::from_fn(|i| info(LOCALE_SMONTHNAME1 + i as u32)),
            short_months: std::array::from_fn(|i| info(LOCALE_SABBREVMONTHNAME1 + i as u32)),
        }
    }
}

fn info(what: u32) -> String {
    let mut text = [0u16; 80]; // Windows' own limit
    // No name means the user's locale. The returned length includes the NUL.
    let len = unsafe { GetLocaleInfoEx(PCWSTR::null(), what, Some(&mut text)) };
    String::from_utf16_lossy(&text[..(len - 1).clamp(0, 80) as usize])
}

pub fn today() -> Date {
    date(unsafe { GetLocalTime() })
}

/// The local date of a moment.
pub fn date_of(time: SystemTime) -> Option<Date> {
    // Windows counts 100 ns steps since 1601.
    let ticks = time.duration_since(UNIX_EPOCH).ok()?.as_nanos() / 100 + 116_444_736_000_000_000;
    let file = FILETIME { dwLowDateTime: ticks as u32, dwHighDateTime: (ticks >> 32) as u32 };
    let (mut utc, mut local) = (SYSTEMTIME::default(), SYSTEMTIME::default());
    unsafe {
        FileTimeToSystemTime(&file, &mut utc).ok()?;
        SystemTimeToTzSpecificLocalTime(None, &utc, &mut local).ok()?;
    }
    Some(date(local))
}

fn date(t: SYSTEMTIME) -> Date {
    Date { year: t.wYear as i32, month: t.wMonth as u32, day: t.wDay as u32 }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_answers() {
        let names = Names::read();
        assert!(names.first_day < 7);
        let mut all = names.days.iter().chain(&names.months).chain(&names.short_months);
        assert!(all.all(|n| !n.is_empty() && !n.contains('\0')));
        let today = today();
        assert!((1..=12).contains(&today.month) && (1..=31).contains(&today.day));
        assert_eq!(date_of(SystemTime::now()), Some(today));
    }
}
