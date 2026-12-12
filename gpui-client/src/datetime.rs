//! Dates and times as the player reads them, following
//! `ui/src/shared/format/dates.ts`, `clock.ts` and `systemDate.ts`.
//!
//! Three things come together here:
//! - The instant is shown in the local time zone, asked of the operating
//!   system for that instant, so summer time applies to summer dates.
//! - Words (month and weekday names) follow the client language, never the
//!   system's: an English client must not print German month names because the
//!   host is German. The names are the CLDR ones `Intl` uses in the web client.
//! - A date written only in numbers follows the regional short date order the
//!   system names (`16.09.2026` for a day-first region, whatever the
//!   language), and the language's own order where the system names none.
//!
//! The time of day follows the player's 24- or 12-hour clock (Settings, Chat),
//! which the shell keeps in step through [`set_use_24_hour`].

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;

use crate::i18n::language;

const DAY_SECONDS: i64 = 86_400;

static USE_24_HOUR: AtomicBool = AtomicBool::new(true);

/// Follow the player's clock preference (`settings.chat.use_24_hour_time`).
/// Returns whether it changed, so the caller can redraw.
pub fn set_use_24_hour(value: bool) -> bool {
    USE_24_HOUR.swap(value, Ordering::Relaxed) != value
}

/// The player's clock preference.
pub fn uses_24_hour() -> bool {
    USE_24_HOUR.load(Ordering::Relaxed)
}

/// A moment as a local calendar date and time of day.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LocalTime {
    pub year: i64,
    /// 1 to 12.
    pub month: u32,
    /// 1 to 31.
    pub day: u32,
    pub hour: u32,
    pub minute: u32,
    pub second: u32,
    /// 0 for Sunday to 6 for Saturday.
    pub weekday: u32,
}

impl LocalTime {
    /// The calendar fields of `seconds` shifted by `offset` seconds.
    pub fn at(seconds: i64, offset: i64) -> Self {
        let shifted = seconds + offset;
        let days = shifted.div_euclid(DAY_SECONDS);
        let of_day = shifted.rem_euclid(DAY_SECONDS);
        let (year, month, day) = civil_from_days(days);
        Self {
            year,
            month,
            day,
            hour: (of_day / 3_600) as u32,
            minute: (of_day / 60 % 60) as u32,
            second: (of_day % 60) as u32,
            // 1970-01-01 was a Thursday.
            weekday: (days + 4).rem_euclid(7) as u32,
        }
    }
}

/// `seconds` (Unix time) in the local time zone.
pub fn local(seconds: i64) -> LocalTime {
    LocalTime::at(seconds, local_offset(seconds))
}

/// How far local time is ahead of UTC at `seconds`, in seconds.
pub fn local_offset(seconds: i64) -> i64 {
    // Tests read UTC whatever zone the machine running them is in.
    if cfg!(test) {
        return 0;
    }
    platform::offset(seconds).unwrap_or(0)
}

/// The Unix second of an RFC 3339 instant (`2026-09-16T18:05:00Z`,
/// `2026-09-16 18:05:00.123+02:00`). A bare date is midnight UTC. `None` for
/// anything else.
pub fn parse_instant(value: &str) -> Option<i64> {
    let value = value.trim();
    let date = value.get(..10)?;
    let mut parts = date.split('-');
    let year: i64 = parts.next()?.parse().ok()?;
    let month: u32 = parts.next()?.parse().ok()?;
    let day: u32 = parts.next()?.parse().ok()?;
    if parts.next().is_some() || !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    let mut seconds = days_from_civil(year, month, day) * DAY_SECONDS;
    let rest = &value[10..];
    if rest.is_empty() {
        return Some(seconds);
    }
    let rest = rest.strip_prefix(['T', 't', ' '])?;
    let clock_end = rest
        .find(|c: char| !(c.is_ascii_digit() || c == ':'))
        .unwrap_or(rest.len());
    let mut clock = rest[..clock_end].split(':');
    let hour: i64 = clock.next()?.parse().ok()?;
    let minute: i64 = clock.next()?.parse().ok()?;
    let second: i64 = clock.next().map_or(Some(0), |s| s.parse().ok())?;
    if hour > 23 || minute > 59 || second > 60 {
        return None;
    }
    seconds += hour * 3_600 + minute * 60 + second;
    let mut zone = &rest[clock_end..];
    if let Some(fraction) = zone.strip_prefix('.') {
        let digits = fraction
            .find(|c: char| !c.is_ascii_digit())
            .unwrap_or(fraction.len());
        zone = &fraction[digits..];
    }
    match zone {
        "" | "Z" | "z" => Some(seconds),
        _ => {
            let sign = match zone.as_bytes()[0] {
                b'+' => 1,
                b'-' => -1,
                _ => return None,
            };
            let rest = &zone[1..];
            let hours: i64 = rest.get(..2)?.parse().ok()?;
            let minute_part = rest.get(2..).unwrap_or("");
            let minute_part = minute_part.strip_prefix(':').unwrap_or(minute_part);
            let minutes: i64 = minute_part.get(..2).map_or(Some(0), |m| m.parse().ok())?;
            Some(seconds - sign * (hours * 3_600 + minutes * 60))
        }
    }
}

/// A numeric date in the regional order (`16.09.2026`, `9/16/2026`).
pub fn date(seconds: i64) -> String {
    numeric_date(&local(seconds), language(), system_pattern())
}

/// [`date`] of an RFC 3339 instant, or `fallback` when it does not parse.
/// A bare date (`2026-09-16`) is a calendar day and is not shifted.
pub fn date_of(value: &str, fallback: &str) -> String {
    day_of(value).map_or_else(
        || fallback.to_owned(),
        |at| numeric_date(&at, language(), system_pattern()),
    )
}

/// The local calendar day of an instant, or the day itself for a bare date.
fn day_of(value: &str) -> Option<LocalTime> {
    let seconds = parse_instant(value)?;
    Some(if value.trim().len() == 10 {
        LocalTime::at(seconds, 0)
    } else {
        local(seconds)
    })
}

/// The date with a short month name: `Sep 16, 2026`, `16. Sept. 2026`.
pub fn short_date(seconds: i64) -> String {
    short_date_in(&local(seconds), language())
}

/// [`short_date`] of an RFC 3339 instant, or `fallback`. A bare date is
/// not shifted.
pub fn short_date_of(value: &str, fallback: &str) -> String {
    day_of(value).map_or_else(|| fallback.to_owned(), |at| short_date_in(&at, language()))
}

/// The date with the month written out: `September 16, 2026`,
/// `16. September 2026`. A bare date is not shifted.
pub fn long_date_of(value: &str, fallback: &str) -> String {
    day_of(value).map_or_else(|| fallback.to_owned(), |at| long_date_in(&at, language()))
}

/// The day and short month without the year: `Sep 16`, `16. Sept.`. A bare
/// date is not shifted.
pub fn day_month_of(value: &str, fallback: &str) -> String {
    day_of(value).map_or_else(|| fallback.to_owned(), |at| day_month_in(&at, language()))
}

/// The time of day on the player's clock: `18:05` or `6:05 PM`.
pub fn time(seconds: i64) -> String {
    time_in(&local(seconds), language(), uses_24_hour())
}

/// The time of day on a given clock, for a view that holds its own copy of
/// the preference and redraws when it flips.
pub fn clock(seconds: i64, use_24_hour: bool) -> String {
    time_in(&local(seconds), language(), use_24_hour)
}

/// The numeric date and the time: `16.09.2026 18:05`.
pub fn short_date_time(seconds: i64) -> String {
    short_date_time_on(seconds, uses_24_hour())
}

/// [`short_date_time`] on a given clock.
pub fn short_date_time_on(seconds: i64, use_24_hour: bool) -> String {
    let at = local(seconds);
    format!(
        "{} {}",
        numeric_date(&at, language(), system_pattern()),
        time_in(&at, language(), use_24_hour)
    )
}

/// The time of day with seconds on a given clock: `18:05:09`, `6:05:09 PM`.
pub fn clock_with_seconds(seconds: i64, use_24_hour: bool) -> String {
    let at = local(seconds);
    with_seconds(time_in(&at, language(), use_24_hour), at.second)
}

/// `short` (`18:05`, `6:05 PM`) with the seconds after the minutes.
fn with_seconds(short: String, second: u32) -> String {
    // The minutes are the first two digits after the first colon.
    match short.find(':') {
        Some(colon) => format!(
            "{}:{:02}{}",
            &short[..colon + 3],
            second,
            &short[colon + 3..]
        ),
        None => short,
    }
}

/// The numeric date and the time with seconds, as the web's
/// `Date.toLocaleString(clientIntlTag(), hourCycleOptions())`:
/// `9/16/2026, 6:05:09 PM`, `16.9.2026, 18:05:09`. An RFC 3339 instant, or
/// `fallback` when it does not parse.
///
/// Unlike [`numeric_date`] this follows the interface language only, not the
/// system's date pattern: `toLocaleString` is given the language's tag.
pub fn numeric_date_time_of(value: &str, fallback: &str) -> String {
    parse_instant(value).map_or_else(
        || fallback.to_owned(),
        |seconds| locale_string_in(&local(seconds), language(), uses_24_hour()),
    )
}

/// `toLocaleString` for the six interface languages (`en-US`, `de-DE`,
/// `es-ES`, `fr-FR`, `pl-PL`, `ru-RU`), checked against ICU 78.
fn locale_string_in(at: &LocalTime, language: &str, use_24_hour: bool) -> String {
    let (y, m, d) = (at.year, at.month, at.day);
    let date = match language {
        "de" => format!("{d}.{m}.{y}"),
        "es" => format!("{d}/{m}/{y}"),
        "fr" => format!("{d:02}/{m:02}/{y}"),
        "pl" => format!("{d}.{m:02}.{y}"),
        "ru" => format!("{d:02}.{m:02}.{y}"),
        _ => format!("{m}/{d}/{y}"),
    };
    let time = if use_24_hour && language == "es" {
        // Spanish leaves the 24-hour hour unpadded: `8:05:09`.
        format!("{}:{:02}:{:02}", at.hour, at.minute, at.second)
    } else {
        with_seconds(time_in(at, language, use_24_hour), at.second)
    };
    // French separates the two with a space, the other languages with a comma.
    let separator = if language == "fr" { " " } else { ", " };
    format!("{date}{separator}{time}")
}

/// [`short_date_time`] of an RFC 3339 instant, or `fallback`.
pub fn short_date_time_of(value: &str, fallback: &str) -> String {
    parse_instant(value).map_or_else(|| fallback.to_owned(), short_date_time)
}

/// The date with a short month name and the time: `Sep 16, 2026, 6:05 PM`.
pub fn date_time(seconds: i64) -> String {
    let at = local(seconds);
    format!(
        "{}, {}",
        short_date_in(&at, language()),
        time_in(&at, language(), uses_24_hour())
    )
}

/// The weekday and the date in words: `Wednesday, September 16, 2026`.
pub fn full_date(at: &LocalTime) -> String {
    full_date_in(at, language())
}

/// The month and the year: `September 2026`, `сентябрь 2026 г.`.
pub fn month_title(year: i64, month: u32) -> String {
    month_title_in(year, month, language())
}

/// A span of days as the web's week title writes it with `toLocaleDateString`:
/// `Nov 30 - Dec 6, 2026`, and `9 - Mar 15, 2026` within one month, where the
/// first day drops its month (`9. - 15. März 2026`).
pub fn day_span(first: &LocalTime, last: &LocalTime) -> String {
    day_span_in(first, last, language())
}

fn day_span_in(first: &LocalTime, last: &LocalTime, language: &str) -> String {
    let from = if first.month == last.month {
        match language {
            "de" => format!("{}.", first.day),
            _ => first.day.to_string(),
        }
    } else {
        day_month_in(first, language)
    };
    format!("{from} - {}", short_date_in(last, language))
}

/// The stand-alone name of a month (1 to 12), for a calendar's heading:
/// `September`, `сентябрь`.
pub fn month_name(month: u32) -> &'static str {
    names(language()).months_standalone[month_index(month)]
}

/// The order a date field is typed in: the regional pattern where the system
/// has one, otherwise the client language's numeric order, as `date` writes
/// dates. The web's `DateInput` reads the same pattern.
fn date_field_tokens(language: &str) -> Vec<Token> {
    if let Some(tokens) = system_pattern() {
        return tokens.to_vec();
    }
    let pattern = match language {
        "de" => "d.M.yyyy",
        "ru" | "pl" => "dd.MM.yyyy",
        "fr" => "dd/MM/yyyy",
        "es" => "d/M/yyyy",
        _ => "M/d/yyyy",
    };
    parse_pattern(pattern).unwrap_or_default()
}

/// What an empty date field shows, as the web's `placeholderFor`:
/// `dd.mm.yyyy`, `mm/dd/yyyy`.
pub fn date_field_placeholder() -> String {
    date_field_placeholder_in(&date_field_tokens(language()))
}

fn date_field_placeholder_in(tokens: &[Token]) -> String {
    tokens
        .iter()
        .map(|token| match token {
            Token::Literal(text) => text.clone(),
            Token::Day(_) => "dd".into(),
            Token::Month(_) => "mm".into(),
            Token::Year(width) => "y".repeat(*width),
        })
        .collect()
}

/// An ISO `yyyy-mm-dd` as a date field shows it, in the regional order;
/// anything else comes back as it is.
pub fn date_field_text(iso: &str) -> String {
    date_field_text_in(iso, &date_field_tokens(language()))
}

fn date_field_text_in(iso: &str, tokens: &[Token]) -> String {
    match parse_iso_date(iso) {
        Some((year, month, day)) => format_date_tokens(tokens, year, month, day),
        None => iso.to_owned(),
    }
}

fn format_date_tokens(tokens: &[Token], year: i64, month: u32, day: u32) -> String {
    tokens
        .iter()
        .map(|token| match token {
            Token::Literal(text) => text.clone(),
            Token::Day(width) => format!("{day:0width$}"),
            Token::Month(width) => format!("{month:0width$}"),
            Token::Year(2) => format!("{:02}", year.rem_euclid(100)),
            Token::Year(_) => year.to_string(),
        })
        .collect()
}

/// The day a date field holds, as `(year, month, day)`: typed in the
/// regional order with any separators (`16.9.26`, `16/09/2026`, a two-digit
/// year being this century's), or as ISO `2026-09-16`. `None` while it is
/// not a whole, real date, as the web's `parseWithTokens`.
pub fn parse_date_field(text: &str) -> Option<(i64, u32, u32)> {
    parse_date_field_in(text, &date_field_tokens(language()))
}

fn parse_date_field_in(text: &str, tokens: &[Token]) -> Option<(i64, u32, u32)> {
    let text = text.trim();
    if let Some(date) = parse_iso_date(text) {
        return Some(date);
    }
    let numbers: Vec<&str> = text
        .split(|c: char| !c.is_ascii_digit())
        .filter(|part| !part.is_empty())
        .collect();
    if numbers.len() != 3 {
        return None;
    }
    let order: Vec<char> = tokens
        .iter()
        .filter_map(|token| match token {
            Token::Day(_) => Some('d'),
            Token::Month(_) => Some('m'),
            Token::Year(_) => Some('y'),
            Token::Literal(_) => None,
        })
        .collect();
    let value = |field: char| order.iter().position(|&f| f == field).map(|i| numbers[i]);
    let year_text = value('y')?;
    let year = match year_text.len() {
        2 => 2000 + year_text.parse::<i64>().ok()?,
        4 => year_text.parse::<i64>().ok()?,
        _ => return None,
    };
    let month = value('m')?.parse::<u32>().ok()?;
    let day = value('d')?.parse::<u32>().ok()?;
    real_date(year, month, day)
}

/// The ISO `yyyy-mm-dd` a date field stands for, or empty when it is empty
/// or not yet a whole date, so a half-typed day filters nothing.
pub fn date_field_value(text: &str) -> String {
    date_field_value_in(text, &date_field_tokens(language()))
}

fn date_field_value_in(text: &str, tokens: &[Token]) -> String {
    parse_date_field_in(text, tokens)
        .map(|(year, month, day)| format!("{year:04}-{month:02}-{day:02}"))
        .unwrap_or_default()
}

/// A strict ISO `yyyy-mm-dd` (one- or two-digit month and day allowed).
fn parse_iso_date(text: &str) -> Option<(i64, u32, u32)> {
    let mut parts = text.split('-');
    let (year, month, day) = (parts.next()?, parts.next()?, parts.next()?);
    if parts.next().is_some()
        || year.len() != 4
        || !(1..=2).contains(&month.len())
        || !(1..=2).contains(&day.len())
        || ![year, month, day]
            .iter()
            .all(|part| part.bytes().all(|b| b.is_ascii_digit()))
    {
        return None;
    }
    real_date(year.parse().ok()?, month.parse().ok()?, day.parse().ok()?)
}

/// `(year, month, day)` when that day exists in the calendar.
fn real_date(year: i64, month: u32, day: u32) -> Option<(i64, u32, u32)> {
    if !(1..=12).contains(&month) || day == 0 {
        return None;
    }
    (civil_from_days(days_from_civil(year, month, day)) == (year, month, day))
        .then_some((year, month, day))
}

/// The short name of a month (1 to 12): `Sep`, `Sept.`.
pub fn month_short(month: u32) -> &'static str {
    names(language()).months_short[month_index(month)]
}

/// The short name of a weekday (0 for Sunday): `Wed`, `Mi.`.
pub fn weekday_short(weekday: u32) -> &'static str {
    names(language()).weekdays_short[weekday as usize % 7]
}

/// "Today" or "Tomorrow" for a day `offset` days from today (0 or 1), with a
/// capital first letter, as the web's `relativeDay` gets them from
/// `Intl.RelativeTimeFormat` with `numeric: "auto"`; `None` for other days.
pub fn relative_day_word(offset: i64) -> Option<String> {
    relative_day_word_in(offset, language())
}

fn relative_day_word_in(offset: i64, language: &str) -> Option<String> {
    // CLDR's relative day words (`day-narrow` and `day` agree for these).
    let (today, tomorrow) = match language {
        "de" => ("heute", "morgen"),
        "fr" => ("aujourd\u{2019}hui", "demain"),
        "ru" => ("сегодня", "завтра"),
        "es" => ("hoy", "mañana"),
        "pl" => ("dzisiaj", "jutro"),
        _ => ("today", "tomorrow"),
    };
    let word = match offset {
        0 => today,
        1 => tomorrow,
        _ => return None,
    };
    let mut letters = word.chars();
    letters
        .next()
        .map(|first| first.to_uppercase().chain(letters).collect())
}

fn month_index(month: u32) -> usize {
    (month.clamp(1, 12) - 1) as usize
}

struct Names {
    /// Format context: the form used inside a date ("16 сентября").
    months: [&'static str; 12],
    /// Stand-alone: the form used on its own or with the year ("сентябрь").
    months_standalone: [&'static str; 12],
    months_short: [&'static str; 12],
    weekdays: [&'static str; 7],
    weekdays_short: [&'static str; 7],
}

const EN: Names = Names {
    months: [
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
    ],
    months_standalone: [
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
    ],
    months_short: [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ],
    weekdays: [
        "Sunday",
        "Monday",
        "Tuesday",
        "Wednesday",
        "Thursday",
        "Friday",
        "Saturday",
    ],
    weekdays_short: ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"],
};

const DE: Names = Names {
    months: [
        "Januar",
        "Februar",
        "März",
        "April",
        "Mai",
        "Juni",
        "Juli",
        "August",
        "September",
        "Oktober",
        "November",
        "Dezember",
    ],
    months_standalone: [
        "Januar",
        "Februar",
        "März",
        "April",
        "Mai",
        "Juni",
        "Juli",
        "August",
        "September",
        "Oktober",
        "November",
        "Dezember",
    ],
    months_short: [
        "Jan.", "Feb.", "März", "Apr.", "Mai", "Juni", "Juli", "Aug.", "Sept.", "Okt.", "Nov.",
        "Dez.",
    ],
    weekdays: [
        "Sonntag",
        "Montag",
        "Dienstag",
        "Mittwoch",
        "Donnerstag",
        "Freitag",
        "Samstag",
    ],
    weekdays_short: ["So.", "Mo.", "Di.", "Mi.", "Do.", "Fr.", "Sa."],
};

const FR: Names = Names {
    months: [
        "janvier",
        "février",
        "mars",
        "avril",
        "mai",
        "juin",
        "juillet",
        "août",
        "septembre",
        "octobre",
        "novembre",
        "décembre",
    ],
    months_standalone: [
        "janvier",
        "février",
        "mars",
        "avril",
        "mai",
        "juin",
        "juillet",
        "août",
        "septembre",
        "octobre",
        "novembre",
        "décembre",
    ],
    months_short: [
        "janv.", "févr.", "mars", "avr.", "mai", "juin", "juil.", "août", "sept.", "oct.", "nov.",
        "déc.",
    ],
    weekdays: [
        "dimanche", "lundi", "mardi", "mercredi", "jeudi", "vendredi", "samedi",
    ],
    weekdays_short: ["dim.", "lun.", "mar.", "mer.", "jeu.", "ven.", "sam."],
};

const RU: Names = Names {
    months: [
        "января",
        "февраля",
        "марта",
        "апреля",
        "мая",
        "июня",
        "июля",
        "августа",
        "сентября",
        "октября",
        "ноября",
        "декабря",
    ],
    months_standalone: [
        "январь",
        "февраль",
        "март",
        "апрель",
        "май",
        "июнь",
        "июль",
        "август",
        "сентябрь",
        "октябрь",
        "ноябрь",
        "декабрь",
    ],
    months_short: [
        "янв.",
        "февр.",
        "мар.",
        "апр.",
        "мая",
        "июн.",
        "июл.",
        "авг.",
        "сент.",
        "окт.",
        "нояб.",
        "дек.",
    ],
    weekdays: [
        "воскресенье",
        "понедельник",
        "вторник",
        "среда",
        "четверг",
        "пятница",
        "суббота",
    ],
    weekdays_short: ["вс", "пн", "вт", "ср", "чт", "пт", "сб"],
};

const ES: Names = Names {
    months: [
        "enero",
        "febrero",
        "marzo",
        "abril",
        "mayo",
        "junio",
        "julio",
        "agosto",
        "septiembre",
        "octubre",
        "noviembre",
        "diciembre",
    ],
    months_standalone: [
        "enero",
        "febrero",
        "marzo",
        "abril",
        "mayo",
        "junio",
        "julio",
        "agosto",
        "septiembre",
        "octubre",
        "noviembre",
        "diciembre",
    ],
    months_short: [
        "ene", "feb", "mar", "abr", "may", "jun", "jul", "ago", "sept", "oct", "nov", "dic",
    ],
    weekdays: [
        "domingo",
        "lunes",
        "martes",
        "miércoles",
        "jueves",
        "viernes",
        "sábado",
    ],
    weekdays_short: ["dom", "lun", "mar", "mié", "jue", "vie", "sáb"],
};

const PL: Names = Names {
    months: [
        "stycznia",
        "lutego",
        "marca",
        "kwietnia",
        "maja",
        "czerwca",
        "lipca",
        "sierpnia",
        "września",
        "października",
        "listopada",
        "grudnia",
    ],
    months_standalone: [
        "styczeń",
        "luty",
        "marzec",
        "kwiecień",
        "maj",
        "czerwiec",
        "lipiec",
        "sierpień",
        "wrzesień",
        "październik",
        "listopad",
        "grudzień",
    ],
    months_short: [
        "sty", "lut", "mar", "kwi", "maj", "cze", "lip", "sie", "wrz", "paź", "lis", "gru",
    ],
    weekdays: [
        "niedziela",
        "poniedziałek",
        "wtorek",
        "środa",
        "czwartek",
        "piątek",
        "sobota",
    ],
    weekdays_short: ["niedz.", "pon.", "wt.", "śr.", "czw.", "pt.", "sob."],
};

fn names(language: &str) -> &'static Names {
    match language {
        "de" => &DE,
        "fr" => &FR,
        "ru" => &RU,
        "es" => &ES,
        "pl" => &PL,
        _ => &EN,
    }
}

fn short_date_in(at: &LocalTime, language: &str) -> String {
    let month = names(language).months_short[month_index(at.month)];
    let (day, year) = (at.day, at.year);
    match language {
        "de" => format!("{day}. {month} {year}"),
        "ru" => format!("{day} {month} {year} г."),
        "fr" | "es" | "pl" => format!("{day} {month} {year}"),
        _ => format!("{month} {day}, {year}"),
    }
}

fn long_date_in(at: &LocalTime, language: &str) -> String {
    let month = names(language).months[month_index(at.month)];
    let (day, year) = (at.day, at.year);
    match language {
        "de" => format!("{day}. {month} {year}"),
        "ru" => format!("{day} {month} {year} г."),
        "es" => format!("{day} de {month} de {year}"),
        "fr" | "pl" => format!("{day} {month} {year}"),
        _ => format!("{month} {day}, {year}"),
    }
}

fn day_month_in(at: &LocalTime, language: &str) -> String {
    let month = names(language).months_short[month_index(at.month)];
    let day = at.day;
    match language {
        "de" => format!("{day}. {month}"),
        "fr" | "ru" | "es" | "pl" => format!("{day} {month}"),
        _ => format!("{month} {day}"),
    }
}

fn full_date_in(at: &LocalTime, language: &str) -> String {
    let names = names(language);
    let weekday = names.weekdays[at.weekday as usize % 7];
    let month = names.months[month_index(at.month)];
    let (day, year) = (at.day, at.year);
    match language {
        "de" => format!("{weekday}, {day}. {month} {year}"),
        "fr" => format!("{weekday} {day} {month} {year}"),
        "ru" => format!("{weekday}, {day} {month} {year} г."),
        "es" => format!("{weekday}, {day} de {month} de {year}"),
        "pl" => format!("{weekday}, {day} {month} {year}"),
        _ => format!("{weekday}, {month} {day}, {year}"),
    }
}

fn month_title_in(year: i64, month: u32, language: &str) -> String {
    let name = names(language).months_standalone[month_index(month)];
    match language {
        "ru" => format!("{name} {year} г."),
        "es" => format!("{name} de {year}"),
        _ => format!("{name} {year}"),
    }
}

fn time_in(at: &LocalTime, language: &str, use_24_hour: bool) -> String {
    let minute = at.minute;
    if use_24_hour {
        return format!("{:02}:{minute:02}", at.hour);
    }
    let hour = (at.hour + 11) % 12 + 1;
    let morning = at.hour < 12;
    let period = match (language, morning) {
        ("es", true) => "a. m.",
        ("es", false) => "p. m.",
        (_, true) => "AM",
        (_, false) => "PM",
    };
    format!("{hour}:{minute:02} {period}")
}

/// A field of a numeric date pattern, or the text between fields.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Token {
    Day(usize),
    Month(usize),
    Year(usize),
    Literal(String),
}

/// A Windows short date pattern (`dd.MM.yyyy`, `M/d/yyyy`) as tokens, or
/// `None` for one that is not purely numeric: a day or month written as a
/// name, an era, or a field missing or repeated.
fn parse_pattern(pattern: &str) -> Option<Vec<Token>> {
    let chars: Vec<char> = pattern.chars().collect();
    let mut tokens: Vec<Token> = Vec::new();
    let push_literal = |tokens: &mut Vec<Token>, text: &str| {
        if let Some(Token::Literal(last)) = tokens.last_mut() {
            last.push_str(text);
        } else {
            tokens.push(Token::Literal(text.to_owned()));
        }
    };
    let mut index = 0;
    while index < chars.len() {
        let c = chars[index];
        if c == '\'' {
            let end = chars[index + 1..].iter().position(|&x| x == '\'')? + index + 1;
            let text: String = if end == index + 1 {
                "'".into()
            } else {
                chars[index + 1..end].iter().collect()
            };
            push_literal(&mut tokens, &text);
            index = end + 1;
            continue;
        }
        if matches!(c, 'd' | 'M' | 'y' | 'g') {
            let run = chars[index..].iter().take_while(|&&x| x == c).count();
            index += run;
            match c {
                'g' => return None,
                'y' => tokens.push(Token::Year(if run <= 2 { 2 } else { 4 })),
                _ if run > 2 => return None,
                'd' => tokens.push(Token::Day(run)),
                _ => tokens.push(Token::Month(run)),
            }
            continue;
        }
        push_literal(&mut tokens, &c.to_string());
        index += 1;
    }
    let count = |f: fn(&Token) -> bool| tokens.iter().filter(|t| f(t)).count();
    let complete = count(|t| matches!(t, Token::Day(_))) == 1
        && count(|t| matches!(t, Token::Month(_))) == 1
        && count(|t| matches!(t, Token::Year(_))) == 1;
    complete.then_some(tokens)
}

fn system_pattern() -> Option<&'static [Token]> {
    // Tests read the language's own order whatever region the machine is in.
    if cfg!(test) {
        return None;
    }
    static PATTERN: OnceLock<Option<Vec<Token>>> = OnceLock::new();
    PATTERN
        .get_or_init(|| platform::short_date_pattern().and_then(|p| parse_pattern(&p)))
        .as_deref()
}

fn numeric_date(at: &LocalTime, language: &str, pattern: Option<&[Token]>) -> String {
    if let Some(tokens) = pattern {
        return tokens
            .iter()
            .map(|token| match token {
                Token::Literal(text) => text.clone(),
                Token::Day(width) => format!("{:0width$}", at.day),
                Token::Month(width) => format!("{:0width$}", at.month),
                Token::Year(2) => format!("{:02}", at.year.rem_euclid(100)),
                Token::Year(_) => at.year.to_string(),
            })
            .collect();
    }
    let (y, m, d) = (at.year, at.month, at.day);
    match language {
        "de" => format!("{d}.{m}.{y}"),
        "ru" | "pl" => format!("{d:02}.{m:02}.{y}"),
        "fr" => format!("{d:02}/{m:02}/{y}"),
        "es" => format!("{d}/{m}/{y}"),
        _ => format!("{m}/{d}/{y}"),
    }
}

/// Days since 1970-01-01 to a proleptic Gregorian date (Howard Hinnant's
/// `civil_from_days`).
pub fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let month = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let year = yoe + era * 400 + i64::from(month <= 2);
    (year, month, day)
}

/// A proleptic Gregorian date to days since 1970-01-01.
pub fn days_from_civil(year: i64, month: u32, day: u32) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let yoe = year.rem_euclid(400);
    let month = i64::from(month);
    let doy = (153 * (if month > 2 { month - 3 } else { month + 9 }) + 2) / 5 + i64::from(day) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

#[cfg(windows)]
mod platform {
    use std::collections::HashMap;
    use std::ffi::c_void;
    use std::sync::{OnceLock, RwLock};
    use std::time::{Duration, Instant};

    #[repr(C)]
    #[derive(Default)]
    struct SystemTime {
        year: u16,
        month: u16,
        day_of_week: u16,
        day: u16,
        hour: u16,
        minute: u16,
        second: u16,
        milliseconds: u16,
    }

    #[repr(C)]
    struct FileTime {
        low: u32,
        high: u32,
    }

    unsafe extern "system" {
        fn FileTimeToSystemTime(file_time: *const FileTime, system_time: *mut SystemTime) -> i32;
        fn SystemTimeToTzSpecificLocalTime(
            zone: *const c_void,
            universal: *const SystemTime,
            local: *mut SystemTime,
        ) -> i32;
        fn GetLocaleInfoEx(locale: *const u16, kind: u32, data: *mut u16, length: i32) -> i32;
    }

    /// From `winnls.h`.
    const LOCALE_SSHORTDATE: u32 = 0x0000_001F;
    /// Seconds from 1601-01-01 (the FILETIME epoch) to 1970-01-01.
    const EPOCH_GAP: i64 = 11_644_473_600;
    /// Bucket size for caching local timezone offsets (15 minutes covers all
    /// DST transitions worldwide, including half- and quarter-hour offsets).
    const OFFSET_BUCKET_SECS: i64 = 900;
    /// Refresh the timezone offset cache periodically so OS timezone changes
    /// are picked up without restarting the client.
    const OFFSET_CACHE_TTL: Duration = Duration::from_secs(60);
    const OFFSET_CACHE_MAX_ENTRIES: usize = 512;

    struct OffsetCache {
        refreshed_at: Instant,
        entries: HashMap<i64, Option<i64>>,
    }

    fn offset_cache() -> &'static RwLock<OffsetCache> {
        static CACHE: OnceLock<RwLock<OffsetCache>> = OnceLock::new();
        CACHE.get_or_init(|| {
            RwLock::new(OffsetCache {
                refreshed_at: Instant::now(),
                entries: HashMap::new(),
            })
        })
    }

    fn query_offset(seconds: i64) -> Option<i64> {
        let ticks = u64::try_from(seconds.checked_add(EPOCH_GAP)?)
            .ok()?
            .checked_mul(10_000_000)?;
        let file_time = FileTime {
            low: ticks as u32,
            high: (ticks >> 32) as u32,
        };
        let mut universal = SystemTime::default();
        let mut local = SystemTime::default();
        // Sound: both structures are valid for writing and match the C
        // layouts; a null zone means the current time zone.
        let ok = unsafe {
            FileTimeToSystemTime(&file_time, &mut universal) != 0
                && SystemTimeToTzSpecificLocalTime(std::ptr::null(), &universal, &mut local) != 0
        };
        if !ok {
            return None;
        }
        let as_seconds = |t: &SystemTime| {
            super::days_from_civil(i64::from(t.year), u32::from(t.month), u32::from(t.day))
                * super::DAY_SECONDS
                + i64::from(t.hour) * 3_600
                + i64::from(t.minute) * 60
                + i64::from(t.second)
        };
        Some(as_seconds(&local) - as_seconds(&universal))
    }

    /// The local offset at `seconds`, from the system's time zone rules for
    /// that instant (so a summer date gets summer time).
    pub fn offset(seconds: i64) -> Option<i64> {
        let bucket = seconds.div_euclid(OFFSET_BUCKET_SECS);
        let now = Instant::now();
        let cache = offset_cache();
        if let Ok(guard) = cache.read() {
            if now.duration_since(guard.refreshed_at) < OFFSET_CACHE_TTL {
                if let Some(&cached) = guard.entries.get(&bucket) {
                    return cached;
                }
            }
        }
        let computed = query_offset(bucket * OFFSET_BUCKET_SECS);
        if let Ok(mut guard) = cache.write() {
            if now.duration_since(guard.refreshed_at) >= OFFSET_CACHE_TTL
                || guard.entries.len() >= OFFSET_CACHE_MAX_ENTRIES
            {
                guard.entries.clear();
                guard.refreshed_at = now;
            }
            guard.entries.insert(bucket, computed);
        }
        computed
    }

    /// The user's regional short date pattern (`dd.MM.yyyy`).
    pub fn short_date_pattern() -> Option<String> {
        let mut buffer = [0u16; 128];
        // Sound: a null locale name is `LOCALE_NAME_USER_DEFAULT`, the buffer
        // is writable for the length passed, and the call writes at most that
        // many units, the terminating null included.
        let written = unsafe {
            GetLocaleInfoEx(
                std::ptr::null(),
                LOCALE_SSHORTDATE,
                buffer.as_mut_ptr(),
                buffer.len() as i32,
            )
        };
        let length = usize::try_from(written).ok()?.checked_sub(1)?;
        let pattern = String::from_utf16(&buffer[..length]).ok()?;
        (!pattern.trim().is_empty()).then_some(pattern)
    }
}

#[cfg(not(windows))]
mod platform {
    /// Not wired up outside Windows yet: times show in UTC there.
    pub fn offset(_seconds: i64) -> Option<i64> {
        None
    }

    /// Outside Windows the language's own order applies.
    pub fn short_date_pattern() -> Option<String> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(value: &str) -> LocalTime {
        LocalTime::at(parse_instant(value).unwrap(), 0)
    }

    #[test]
    fn numeric_date_times_match_the_web_locale_string() {
        // `new Date(...).toLocaleString(tag, { hourCycle })` in Node (ICU 78)
        // for the three instants, 24-hour then 12-hour.
        let instants = [
            at("2026-09-06T08:05:09Z"),
            at("2026-12-16T00:07:03Z"),
            at("2026-12-16T15:07:03Z"),
        ];
        let expected: [(&str, [&str; 3], [&str; 3]); 6] = [
            (
                "en",
                [
                    "9/6/2026, 08:05:09",
                    "12/16/2026, 00:07:03",
                    "12/16/2026, 15:07:03",
                ],
                [
                    "9/6/2026, 8:05:09 AM",
                    "12/16/2026, 12:07:03 AM",
                    "12/16/2026, 3:07:03 PM",
                ],
            ),
            (
                "de",
                [
                    "6.9.2026, 08:05:09",
                    "16.12.2026, 00:07:03",
                    "16.12.2026, 15:07:03",
                ],
                [
                    "6.9.2026, 8:05:09 AM",
                    "16.12.2026, 12:07:03 AM",
                    "16.12.2026, 3:07:03 PM",
                ],
            ),
            (
                "es",
                [
                    "6/9/2026, 8:05:09",
                    "16/12/2026, 0:07:03",
                    "16/12/2026, 15:07:03",
                ],
                [
                    "6/9/2026, 8:05:09 a. m.",
                    "16/12/2026, 12:07:03 a. m.",
                    "16/12/2026, 3:07:03 p. m.",
                ],
            ),
            (
                "fr",
                [
                    "06/09/2026 08:05:09",
                    "16/12/2026 00:07:03",
                    "16/12/2026 15:07:03",
                ],
                [
                    "06/09/2026 8:05:09 AM",
                    "16/12/2026 12:07:03 AM",
                    "16/12/2026 3:07:03 PM",
                ],
            ),
            (
                "pl",
                [
                    "6.09.2026, 08:05:09",
                    "16.12.2026, 00:07:03",
                    "16.12.2026, 15:07:03",
                ],
                [
                    "6.09.2026, 8:05:09 AM",
                    "16.12.2026, 12:07:03 AM",
                    "16.12.2026, 3:07:03 PM",
                ],
            ),
            (
                "ru",
                [
                    "06.09.2026, 08:05:09",
                    "16.12.2026, 00:07:03",
                    "16.12.2026, 15:07:03",
                ],
                [
                    "06.09.2026, 8:05:09 AM",
                    "16.12.2026, 12:07:03 AM",
                    "16.12.2026, 3:07:03 PM",
                ],
            ),
        ];
        for (language, day, twelve) in expected {
            for (index, instant) in instants.iter().enumerate() {
                assert_eq!(locale_string_in(instant, language, true), day[index]);
                assert_eq!(locale_string_in(instant, language, false), twelve[index]);
            }
        }
    }

    #[test]
    fn names_today_and_tomorrow_in_each_language_and_no_other_day() {
        assert_eq!(relative_day_word_in(0, "en").as_deref(), Some("Today"));
        assert_eq!(relative_day_word_in(1, "en").as_deref(), Some("Tomorrow"));
        assert_eq!(relative_day_word_in(1, "de").as_deref(), Some("Morgen"));
        assert_eq!(
            relative_day_word_in(0, "fr").as_deref(),
            Some("Aujourd\u{2019}hui")
        );
        assert_eq!(relative_day_word_in(1, "ru").as_deref(), Some("Завтра"));
        assert_eq!(relative_day_word_in(1, "es").as_deref(), Some("Mañana"));
        assert_eq!(relative_day_word_in(0, "pl").as_deref(), Some("Dzisiaj"));
        assert_eq!(relative_day_word_in(2, "en"), None);
        assert_eq!(relative_day_word_in(-1, "de"), None);
    }

    #[test]
    fn reads_rfc3339_with_and_without_offsets() {
        let base = parse_instant("2026-09-16T18:05:00Z").unwrap();
        assert_eq!(parse_instant("2026-09-16T20:05:00+02:00"), Some(base));
        assert_eq!(parse_instant("2026-09-16 13:05:00.250-05:00"), Some(base));
        assert_eq!(parse_instant("2026-09-16T18:05Z"), Some(base));
        assert_eq!(
            parse_instant("2026-09-16"),
            Some(base - 18 * 3_600 - 5 * 60)
        );
        assert_eq!(parse_instant("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(parse_instant("not a date"), None);
        assert_eq!(parse_instant("2026-13-01"), None);
        assert_eq!(parse_instant(""), None);
    }

    #[test]
    fn converts_days_both_ways() {
        for days in [-800_000, -1, 0, 1, 20_000, 2_000_000] {
            let (y, m, d) = civil_from_days(days);
            assert_eq!(days_from_civil(y, m, d), days);
        }
        assert_eq!(civil_from_days(0), (1970, 1, 1));
        assert_eq!(civil_from_days(days_from_civil(2024, 2, 29)), (2024, 2, 29));
    }

    #[test]
    fn shifts_into_the_local_day_and_names_the_weekday() {
        let seconds = parse_instant("2026-09-16T23:30:00Z").unwrap();
        let ahead = LocalTime::at(seconds, 2 * 3_600);
        assert_eq!((ahead.month, ahead.day, ahead.hour), (9, 17, 1));
        assert_eq!(ahead.weekday, 4);
        let behind = LocalTime::at(seconds, -10 * 3_600);
        assert_eq!((behind.day, behind.hour, behind.weekday), (16, 13, 3));
    }

    #[test]
    fn writes_short_and_full_dates_in_each_language() {
        let day = at("2026-09-16T18:05:00Z");
        let cases = [
            ("en", "Sep 16, 2026", "Wednesday, September 16, 2026"),
            ("de", "16. Sept. 2026", "Mittwoch, 16. September 2026"),
            ("fr", "16 sept. 2026", "mercredi 16 septembre 2026"),
            ("ru", "16 сент. 2026 г.", "среда, 16 сентября 2026 г."),
            ("es", "16 sept 2026", "miércoles, 16 de septiembre de 2026"),
            ("pl", "16 wrz 2026", "środa, 16 września 2026"),
        ];
        for (language, short, full) in cases {
            assert_eq!(short_date_in(&day, language), short);
            assert_eq!(full_date_in(&day, language), full);
        }
        assert_eq!(long_date_in(&day, "en"), "September 16, 2026");
        assert_eq!(long_date_in(&day, "de"), "16. September 2026");
        assert_eq!(long_date_in(&day, "es"), "16 de septiembre de 2026");
        assert_eq!(day_month_in(&day, "en"), "Sep 16");
        assert_eq!(day_month_in(&day, "de"), "16. Sept.");
        assert_eq!(day_month_in(&day, "ru"), "16 сент.");
        assert_eq!(month_title_in(2026, 9, "ru"), "сентябрь 2026 г.");
        assert_eq!(month_title_in(2026, 9, "pl"), "wrzesień 2026");
        assert_eq!(month_title_in(2026, 9, "es"), "septiembre de 2026");
        assert_eq!(month_title_in(2026, 3, "de"), "März 2026");
    }

    #[test]
    fn reads_and_writes_date_fields_in_the_regional_order() {
        let german = date_field_tokens("de");
        let english = date_field_tokens("en");
        assert_eq!(date_field_placeholder_in(&german), "dd.mm.yyyy");
        assert_eq!(date_field_placeholder_in(&english), "mm/dd/yyyy");
        assert_eq!(date_field_text_in("2026-09-06", &german), "6.9.2026");
        assert_eq!(date_field_text_in("2026-09-06", &english), "9/6/2026");
        assert_eq!(date_field_text_in("not a date", &german), "not a date");
        let ru = parse_pattern("dd.MM.yy").unwrap();
        assert_eq!(date_field_text_in("2026-09-06", &ru), "06.09.26");

        for typed in ["16.9.26", "16/09/2026", " 16 9 2026 ", "2026-09-16"] {
            assert_eq!(date_field_value_in(typed, &german), "2026-09-16", "{typed}");
        }
        assert_eq!(date_field_value_in("9/16/2026", &english), "2026-09-16");
        for unfinished in [
            "",
            "16.9.",
            "31.2.2026",
            "16.13.2026",
            "16.9.202",
            "2026-9-160",
        ] {
            assert_eq!(date_field_value_in(unfinished, &german), "", "{unfinished}");
        }
        assert_eq!(
            parse_date_field_in("29.2.2028", &german),
            Some((2028, 2, 29))
        );
        assert_eq!(parse_date_field_in("29.2.2026", &german), None);
    }

    #[test]
    fn writes_a_span_of_days_in_each_language() {
        let (nov_30, dec_6) = (at("2026-11-30T12:00:00Z"), at("2026-12-06T12:00:00Z"));
        let (mar_9, mar_15) = (at("2026-03-09T12:00:00Z"), at("2026-03-15T12:00:00Z"));
        let cases = [
            ("en", "Nov 30 - Dec 6, 2026", "9 - Mar 15, 2026"),
            ("de", "30. Nov. - 6. Dez. 2026", "9. - 15. März 2026"),
            ("fr", "30 nov. - 6 déc. 2026", "9 - 15 mars 2026"),
            ("es", "30 nov - 6 dic 2026", "9 - 15 mar 2026"),
            ("pl", "30 lis - 6 gru 2026", "9 - 15 mar 2026"),
        ];
        for (language, across, within) in cases {
            assert_eq!(day_span_in(&nov_30, &dec_6, language), across);
            assert_eq!(day_span_in(&mar_9, &mar_15, language), within);
        }
        let new_year = day_span_in(
            &at("2026-12-28T12:00:00Z"),
            &at("2027-01-03T12:00:00Z"),
            "en",
        );
        assert_eq!(new_year, "Dec 28 - Jan 3, 2027");
    }

    #[test]
    fn follows_the_clock_preference() {
        let evening = at("2026-09-16T18:05:00Z");
        let midnight = at("2026-09-16T00:07:00Z");
        let noon = at("2026-09-16T12:00:00Z");
        assert_eq!(time_in(&evening, "en", true), "18:05");
        assert_eq!(time_in(&evening, "en", false), "6:05 PM");
        assert_eq!(time_in(&midnight, "de", false), "12:07 AM");
        assert_eq!(time_in(&noon, "en", false), "12:00 PM");
        assert_eq!(time_in(&evening, "es", false), "6:05 p. m.");
        assert_eq!(time_in(&midnight, "fr", true), "00:07");
    }

    #[test]
    fn numeric_dates_follow_the_regional_pattern_first() {
        let day = at("2026-09-06T10:00:00Z");
        let german = parse_pattern("dd.MM.yyyy").unwrap();
        assert_eq!(numeric_date(&day, "en", Some(&german)), "06.09.2026");
        let american = parse_pattern("M/d/yyyy").unwrap();
        assert_eq!(numeric_date(&day, "de", Some(&american)), "9/6/2026");
        let short_year = parse_pattern("yy-MM-dd").unwrap();
        assert_eq!(numeric_date(&day, "en", Some(&short_year)), "26-09-06");
        let quoted = parse_pattern("d 'de' M yyyy").unwrap();
        assert_eq!(numeric_date(&day, "en", Some(&quoted)), "6 de 9 2026");
        assert_eq!(numeric_date(&day, "en", None), "9/6/2026");
        assert_eq!(numeric_date(&day, "de", None), "6.9.2026");
        assert_eq!(numeric_date(&day, "ru", None), "06.09.2026");
    }

    #[test]
    fn rejects_patterns_with_names_eras_or_missing_fields() {
        assert!(parse_pattern("dd MMM yyyy").is_none());
        assert!(parse_pattern("dddd, d.M.yyyy").is_none());
        assert!(parse_pattern("gg yyyy/M/d").is_none());
        assert!(parse_pattern("MM/yyyy").is_none());
        assert!(parse_pattern("d/M/yyyy 'unclosed").is_none());
    }

    #[test]
    fn every_language_has_every_name() {
        for language in ["en", "de", "fr", "ru", "es", "pl"] {
            let names = names(language);
            for list in [&names.months, &names.months_standalone, &names.months_short] {
                assert!(list.iter().all(|name| !name.is_empty()));
            }
            assert!(names.weekdays.iter().all(|name| !name.is_empty()));
            assert!(names.weekdays_short.iter().all(|name| !name.is_empty()));
        }
    }
}
