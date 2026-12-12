//! Calendar arithmetic, a port of `ui/src/features/events/calendarGrid.ts`:
//! which days a view covers, and which day a thing is on.
//!
//! The crate has no date library, so a day is a plain count of days since
//! 1970-01-01 and the conversion to and from a civil date is the integer
//! algorithm from Howard Hinnant's "chrono-Compatible Low-Level Date
//! Algorithms". Day counts are calendar days; [`local_day`] puts an instant
//! on the reader's local day, as the web client does for timed entries and
//! for "today".

use faf_domain::state::{CalendarView, WeekStart};

/// Seconds in a day.
pub const DAY_SECONDS: i64 = 86_400;

/// Days per week, named because the arithmetic reads better with it.
const WEEK: i64 = 7;

pub use crate::datetime::{civil_from_days, days_from_civil};

/// The weekday of a day count, 0 for Sunday to 6 for Saturday.
pub fn weekday(days: i64) -> u32 {
    // 1970-01-01 was a Thursday.
    (days + 4).rem_euclid(WEEK) as u32
}

fn is_leap(year: i64) -> bool {
    (year % 4 == 0 && year % 100 != 0) || year % 400 == 0
}

/// How many days `month` (1 to 12) of `year` has.
pub fn days_in_month(year: i64, month: u32) -> u32 {
    match month {
        2 if is_leap(year) => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

/// The day a Unix second falls on, in UTC.
pub fn day_of_seconds(seconds: i64) -> i64 {
    seconds.div_euclid(DAY_SECONDS)
}

/// The day a Unix second falls on in the local time zone.
pub fn local_day(seconds: i64) -> i64 {
    day_of_seconds(seconds + crate::datetime::local_offset(seconds))
}

/// ISO `YYYY-MM-DD` of a day count.
pub fn iso_day(days: i64) -> String {
    let (year, month, day) = civil_from_days(days);
    format!("{year:04}-{month:02}-{day:02}")
}

/// Parse a strict ISO `YYYY-MM-DD`, or `None` if it is not one. Rejects the
/// 31st of February rather than rolling over into March.
pub fn parse_iso_day(value: &str) -> Option<i64> {
    let value = value.trim();
    let bytes = value.as_bytes();
    if bytes.len() != 10 || bytes[4] != b'-' || bytes[7] != b'-' {
        return None;
    }
    let digits = |range: std::ops::Range<usize>| -> Option<u32> {
        let part = &value[range];
        part.bytes()
            .all(|byte| byte.is_ascii_digit())
            .then(|| part.parse().ok())
            .flatten()
    };
    let year = i64::from(digits(0..4)?);
    let month = digits(5..7)?;
    let day = digits(8..10)?;
    if !(1..=12).contains(&month) || day == 0 || day > days_in_month(year, month) {
        return None;
    }
    Some(days_from_civil(year, month, day))
}

/// The day the view is drawn around. An empty or unreadable anchor is today,
/// which is what the slice's empty string means.
pub fn resolve_anchor(anchor: &str, now: i64) -> i64 {
    parse_iso_day(anchor).unwrap_or_else(|| local_day(now))
}

/// How far into the week a day is, counting from the configured first day.
pub fn weekday_offset(days: i64, week_start: WeekStart) -> i64 {
    let sunday_based = i64::from(weekday(days));
    match week_start {
        WeekStart::Sunday => sunday_based,
        WeekStart::Monday => (sunday_based + 6) % WEEK,
    }
}

/// The day `months` after `days`, clamped to the end of the target month, so
/// paging forward from the 31st of March lands on the 30th of April.
pub fn add_months(days: i64, months: i64) -> i64 {
    let (year, month, day) = civil_from_days(days);
    let index = year * 12 + i64::from(month) - 1 + months;
    let (year, month) = (index.div_euclid(12), (index.rem_euclid(12) + 1) as u32);
    days_from_civil(year, month, day.min(days_in_month(year, month)))
}

/// The month a day is in, as a running count (`year * 12 + month - 1`), so two
/// months can be compared and subtracted.
pub fn month_index(days: i64) -> i64 {
    let (year, month, _) = civil_from_days(days);
    year * 12 + i64::from(month) - 1
}

/// The seven days of the week containing `days`.
pub fn week_days(days: i64, week_start: WeekStart) -> [i64; 7] {
    let first = days - weekday_offset(days, week_start);
    std::array::from_fn(|index| first + index as i64)
}

/// The squares of the month grid containing `days`: always six whole weeks,
/// so nothing under the grid moves when the month changes.
pub fn month_grid(days: i64, week_start: WeekStart) -> [i64; 42] {
    let (year, month, _) = civil_from_days(days);
    let first_of_month = days_from_civil(year, month, 1);
    let first = first_of_month - weekday_offset(first_of_month, week_start);
    std::array::from_fn(|index| first + index as i64)
}

/// The window a view covers, from local midnight to local midnight, in Unix
/// seconds, as `[from, to)`. This bounds
/// recurrence expansion; the upcoming list gets a year from the start of today.
pub fn view_window(view: CalendarView, anchor: i64, week_start: WeekStart, now: i64) -> (i64, i64) {
    let (first, last) = match view {
        CalendarView::Week => {
            let days = week_days(anchor, week_start);
            (days[0], days[6])
        }
        CalendarView::Month => {
            let squares = month_grid(anchor, week_start);
            (squares[0], squares[41])
        }
        CalendarView::Upcoming => {
            let today = local_day(now);
            (today, today + 365)
        }
    };
    // The local midnights that bound those days, as instants.
    let midnight = |day: i64| {
        let naive = day * DAY_SECONDS;
        naive - crate::datetime::local_offset(naive - crate::datetime::local_offset(naive))
    };
    (midnight(first), midnight(last + 1))
}

/// A Unix second shifted by whole calendar months, keeping the time of day and
/// clamping the day to the end of the target month.
pub fn add_months_seconds(seconds: i64, months: i64) -> i64 {
    let day = day_of_seconds(seconds);
    add_months(day, months) * DAY_SECONDS + seconds.rem_euclid(DAY_SECONDS)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::rust_2021::test;

    fn day(value: &str) -> i64 {
        parse_iso_day(value).expect(value)
    }

    #[test]
    fn converts_civil_dates_both_ways() {
        assert_eq!(days_from_civil(1970, 1, 1), 0);
        assert_eq!(days_from_civil(2000, 3, 1), 11_017);
        assert_eq!(civil_from_days(0), (1970, 1, 1));
        assert_eq!(civil_from_days(-1), (1969, 12, 31));
        for days in [-800_000, -1, 0, 59, 60, 10_000, 20_513, 2_932_896] {
            let (y, m, d) = civil_from_days(days);
            assert_eq!(days_from_civil(y, m, d), days);
        }
    }

    #[test]
    fn knows_the_weekday() {
        assert_eq!(weekday(0), 4);
        // The 8th of March 2026 is a Sunday, the 9th a Monday.
        assert_eq!(weekday(day("2026-03-08")), 0);
        assert_eq!(weekday(day("2026-03-09")), 1);
        assert_eq!(weekday(-1), 3);
    }

    #[test]
    fn pads_the_month_and_the_day() {
        assert_eq!(iso_day(days_from_civil(2026, 3, 1)), "2026-03-01");
        assert_eq!(iso_day(days_from_civil(2026, 12, 25)), "2026-12-25");
    }

    #[test]
    fn reads_a_utc_day_from_seconds() {
        let midnight = day("2026-01-01") * DAY_SECONDS;
        assert_eq!(iso_day(day_of_seconds(midnight)), "2026-01-01");
        assert_eq!(iso_day(day_of_seconds(midnight - 1)), "2025-12-31");
    }

    #[test]
    fn accepts_an_iso_day_and_rejects_anything_else() {
        assert_eq!(iso_day(day("2026-03-14")), "2026-03-14");
        assert_eq!(parse_iso_day(""), None);
        assert_eq!(parse_iso_day("14.03.2026"), None);
        assert_eq!(parse_iso_day("2026-3-14"), None);
        assert_eq!(parse_iso_day("2026-+3-14"), None);
    }

    #[test]
    fn rejects_a_day_that_does_not_exist_rather_than_rolling_over() {
        assert_eq!(parse_iso_day("2026-02-31"), None);
        assert_eq!(parse_iso_day("2026-02-29"), None);
        assert!(parse_iso_day("2028-02-29").is_some());
        assert_eq!(parse_iso_day("2026-13-01"), None);
    }

    #[test]
    fn falls_back_to_today_which_is_what_the_empty_anchor_means() {
        let now = day("2026-09-08") * DAY_SECONDS + 15 * 3_600;
        assert_eq!(iso_day(resolve_anchor("", now)), "2026-09-08");
        assert_eq!(iso_day(resolve_anchor("nonsense", now)), "2026-09-08");
        assert_eq!(iso_day(resolve_anchor("2026-03-14", now)), "2026-03-14");
    }

    #[test]
    fn counts_the_offset_from_the_configured_first_day() {
        let sunday = day("2026-03-08");
        let monday = day("2026-03-09");
        assert_eq!(weekday_offset(sunday, WeekStart::Monday), 6);
        assert_eq!(weekday_offset(sunday, WeekStart::Sunday), 0);
        assert_eq!(weekday_offset(monday, WeekStart::Monday), 0);
        assert_eq!(weekday_offset(monday, WeekStart::Sunday), 1);
    }

    #[test]
    fn starts_the_week_on_the_configured_day() {
        let wednesday = day("2026-03-11");
        assert_eq!(
            iso_day(week_days(wednesday, WeekStart::Monday)[0]),
            "2026-03-09"
        );
        assert_eq!(
            iso_day(week_days(wednesday, WeekStart::Sunday)[0]),
            "2026-03-08"
        );
    }

    #[test]
    fn is_always_six_whole_weeks_starting_on_the_configured_day() {
        let squares = month_grid(day("2026-03-14"), WeekStart::Monday);
        assert_eq!(iso_day(squares[0]), "2026-02-23");
        assert_eq!(iso_day(squares[41]), "2026-04-05");
    }

    #[test]
    fn does_not_skip_a_month_when_paging_from_a_31st() {
        assert_eq!(iso_day(add_months(day("2026-03-31"), 1)), "2026-04-30");
        assert_eq!(iso_day(add_months(day("2026-03-31"), -1)), "2026-02-28");
        assert_eq!(iso_day(add_months(day("2026-01-15"), -1)), "2025-12-15");
        assert_eq!(iso_day(add_months(day("2026-11-30"), 14)), "2028-01-30");
    }

    #[test]
    fn covers_exactly_the_week_on_screen() {
        let anchor = day("2026-03-11");
        let (from, to) = view_window(CalendarView::Week, anchor, WeekStart::Monday, 0);
        assert_eq!(from, day("2026-03-09") * DAY_SECONDS);
        assert_eq!(to, day("2026-03-16") * DAY_SECONDS);
    }

    #[test]
    fn covers_the_whole_grid_not_the_whole_month() {
        let anchor = day("2026-03-14");
        let (from, to) = view_window(CalendarView::Month, anchor, WeekStart::Monday, 0);
        assert_eq!(from, day("2026-02-23") * DAY_SECONDS);
        assert_eq!(to, day("2026-04-06") * DAY_SECONDS);
    }

    #[test]
    fn starts_upcoming_at_the_beginning_of_today_not_at_this_minute() {
        let now = day("2026-09-08") * DAY_SECONDS + 15 * 3_600;
        let (from, to) = view_window(CalendarView::Upcoming, 0, WeekStart::Monday, now);
        assert_eq!(from, day("2026-09-08") * DAY_SECONDS);
        assert_eq!(to, from + 366 * DAY_SECONDS);
    }

    #[test]
    fn shifts_seconds_by_months_keeping_the_time_of_day() {
        let start = day("2026-01-31") * DAY_SECONDS + 19 * 3_600;
        assert_eq!(
            add_months_seconds(start, 1),
            day("2026-02-28") * DAY_SECONDS + 19 * 3_600
        );
        assert_eq!(
            add_months_seconds(start, 2),
            day("2026-03-31") * DAY_SECONDS + 19 * 3_600
        );
    }
}
