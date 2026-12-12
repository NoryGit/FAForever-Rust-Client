//! How the Changelog names things: release labels and groups, kinds, the
//! note's title, dates, numbers and failure reasons. Ported from
//! `ui/src/features/changelog/releasePresentation.ts`, the helpers at the top
//! of `ChangelogView.tsx` and `ui/src/shared/plainError.ts`.

use std::time::{SystemTime, UNIX_EPOCH};

use faf_domain::protocol::changelog::{ChangelogBlock, ChangelogRelease};

use crate::i18n::t;

/// Notes whose release date is unverified.
pub const UNDATED_GROUP: &str = "undated";
/// The archive's unverified legacy material.
pub const LEGACY_GROUP: &str = "legacy";
/// Rolling branches have no date and sit above the dated years.
pub const BRANCH_GROUP: &str = "";

/// `legacy-3605` is listed as `3605`; every other id as it is.
pub fn release_label(id: &str) -> String {
    match id.strip_prefix("legacy-") {
        Some(number) if !number.is_empty() && number.bytes().all(|b| b.is_ascii_digit()) => {
            number.to_string()
        }
        _ => id.to_string(),
    }
}

/// The year a release is listed under, or one of the special groups.
pub fn release_group(release: &ChangelogRelease) -> String {
    if release.is_rolling() {
        BRANCH_GROUP.to_string()
    } else if release.kind == "Legacy notes" {
        LEGACY_GROUP.to_string()
    } else if release.year.is_empty() {
        UNDATED_GROUP.to_string()
    } else {
        release.year.clone()
    }
}

/// The catalogue key of a historical release kind.
pub fn historical_kind_key(kind: &str) -> Option<&'static str> {
    Some(match kind {
        "Historical FAF patch" => "changelog.historical.kind.faf",
        "Legacy notes" => "changelog.historical.kind.legacy",
        "Withdrawn patch" => "changelog.historical.kind.withdrawn",
        "Release candidate" => "changelog.historical.kind.candidate",
        "Beta patch" => "changelog.historical.kind.beta",
        _ => return None,
    })
}

/// The upstream kinds, compared without regard to case: they come from the
/// site's post titles ("3837 - Game Patch").
pub fn is_patch(kind: &str) -> bool {
    kind.eq_ignore_ascii_case("game patch")
}

fn is_hotfix(kind: &str) -> bool {
    kind.eq_ignore_ascii_case("hotfix")
}

/// The upstream kind, in the reader's language where the client knows it.
pub fn kind_label(kind: &str) -> String {
    if let Some(key) = historical_kind_key(kind) {
        t(key)
    } else if is_patch(kind) {
        t("changelog.kind.patch")
    } else if is_hotfix(kind) {
        t("changelog.kind.hotfix")
    } else {
        kind.to_string()
    }
}

/// The heading of a year group in the release list.
pub fn group_label(group: &str) -> String {
    match group {
        UNDATED_GROUP => t("changelog.historical.undated"),
        LEGACY_GROUP => t("changelog.historical.legacy"),
        BRANCH_GROUP => t("changelog.branches"),
        year => year.to_string(),
    }
}

/// Years more than two back, and the special archive groups, start folded so
/// the list opens on what is current.
pub fn folded_by_default(group: &str, current_year: i32) -> bool {
    if group == UNDATED_GROUP || group == LEGACY_GROUP {
        return true;
    }
    group
        .parse::<i32>()
        .is_ok_and(|year| year <= current_year - 2)
}

/// The note's own first heading becomes the page title rather than repeating
/// under it. Its trailing date in parentheses is dropped when the release
/// carries a date, because the line under the title prints it already.
/// Returns the title and whether the first block is left out of the note.
pub fn note_title(blocks: &[ChangelogBlock], fallback: &str, has_date: bool) -> (String, bool) {
    let Some(ChangelogBlock::Heading { level: 1, text }) = blocks.first() else {
        return (fallback.to_string(), false);
    };
    let title = if has_date {
        strip_trailing_parenthesis(text)
    } else {
        text.as_str()
    };
    let title = if title.is_empty() { fallback } else { title };
    (title.to_string(), true)
}

/// `"Game version 3836 (May 15, 2026)"` without `" (May 15, 2026)"`; only a
/// final group with no parentheses inside it.
fn strip_trailing_parenthesis(text: &str) -> &str {
    let trimmed = text.trim_end();
    if let Some(inner) = trimmed.strip_suffix(')') {
        if let Some(open) = inner.rfind('(') {
            if !inner[open + 1..].contains(['(', ')']) {
                return inner[..open].trim_end();
            }
        }
    }
    text
}

/// A calendar day as `YYYY-MM-DD`, from an ISO date or an RFC 3339 time.
/// A key for matching and sorting; `crate::datetime` writes it for reading.
pub fn iso_day(value: &str) -> &str {
    let day = value.get(..10).unwrap_or(value);
    let bytes = day.as_bytes();
    let well_formed = bytes.len() == 10
        && bytes[4] == b'-'
        && bytes[7] == b'-'
        && bytes
            .iter()
            .enumerate()
            .all(|(index, byte)| index == 4 || index == 7 || byte.is_ascii_digit());
    if well_formed {
        day
    } else {
        ""
    }
}

/// The year now, in UTC.
pub fn current_year() -> i32 {
    let seconds = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_secs() as i64)
        .unwrap_or(0);
    year_of_day(seconds.div_euclid(86_400))
}

/// The civil year of a day counted from 1970-01-01 (Howard Hinnant's
/// `civil_from_days`).
fn year_of_day(days: i64) -> i32 {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + i64::from(month <= 2)) as i32
}

/// A number the way the reader sees it: whole numbers without a fraction,
/// others to at most three decimals, trailing zeros dropped.
pub fn format_number(value: f64) -> String {
    if !value.is_finite() {
        return t("common.notAvailable");
    }
    let rounded = (value * 1000.0).round() / 1000.0;
    if rounded.fract() == 0.0 {
        return format!("{}", rounded as i64);
    }
    let text = format!("{rounded:.3}");
    text.trim_end_matches('0').trim_end_matches('.').to_string()
}

/// Presentation-only replacements for links in the archived notes whose
/// original address is gone or insecure.
pub fn changelog_link_target(url: &str) -> String {
    match url {
        "http://i.imgur.com/vJ17e3e.jpg" => "https://i.imgur.com/vJ17e3e.jpg".into(),
        "http://i.imgur.com/PDUhDx6.jpg" => "https://i.imgur.com/PDUhDx6.jpg".into(),
        "http://www.faforever.com/forums/viewtopic.php?f=36&t=1448" => {
            "https://web.archive.org/web/*/http://www.faforever.com/forums/viewtopic.php?f=36&t=1448"
                .into()
        }
        other => other.to_string(),
    }
}

/// The address a note's link opens, when it is one the client may open: an
/// `https://` address without whitespace or control characters.
pub fn openable_link(url: &str) -> Option<String> {
    let target = changelog_link_target(url);
    let rest = target.strip_prefix("https://")?;
    let host = rest.split(['/', '?', '#']).next()?;
    let clean = !target
        .chars()
        .any(|ch| ch.is_whitespace() || ch.is_control() || ch == '\\');
    (clean && !host.is_empty() && !host.contains('@')).then_some(target)
}

pub use crate::errors::plain_error;

#[cfg(test)]
mod tests {
    use super::*;

    fn release(id: &str, kind: &str, year: &str) -> ChangelogRelease {
        ChangelogRelease {
            id: id.into(),
            kind: kind.into(),
            date: String::new(),
            year: year.into(),
            source_url: String::new(),
            web_url: String::new(),
        }
    }

    #[test]
    fn legacy_ids_are_listed_by_their_number() {
        assert_eq!(release_label("legacy-3605"), "3605");
        assert_eq!(release_label("3837"), "3837");
        assert_eq!(release_label("fafbeta"), "fafbeta");
        assert_eq!(release_label("legacy-x"), "legacy-x");
    }

    #[test]
    fn releases_group_by_year_branch_and_archive() {
        assert_eq!(
            release_group(&release("3837", "Game Patch", "2026")),
            "2026"
        );
        assert_eq!(
            release_group(&release("fafbeta", "fafbeta", "")),
            BRANCH_GROUP
        );
        assert_eq!(
            release_group(&release("legacy-3605", "Legacy notes", "")),
            LEGACY_GROUP
        );
        assert_eq!(
            release_group(&release("3600", "Historical FAF patch", "")),
            UNDATED_GROUP
        );
    }

    #[test]
    fn old_years_and_archive_groups_start_folded() {
        assert!(folded_by_default("2024", 2026));
        assert!(!folded_by_default("2025", 2026));
        assert!(folded_by_default(UNDATED_GROUP, 2026));
        assert!(folded_by_default(LEGACY_GROUP, 2026));
        assert!(!folded_by_default(BRANCH_GROUP, 2026));
    }

    #[test]
    fn the_first_heading_becomes_the_title_without_its_date() {
        let blocks = vec![ChangelogBlock::Heading {
            level: 1,
            text: "Game version 3836 (May 15, 2026)".into(),
        }];
        assert_eq!(
            note_title(&blocks, "3836", true),
            ("Game version 3836".to_string(), true)
        );
        assert_eq!(
            note_title(&blocks, "3836", false),
            ("Game version 3836 (May 15, 2026)".to_string(), true)
        );
        let second = vec![ChangelogBlock::Heading {
            level: 2,
            text: "Balance".into(),
        }];
        assert_eq!(
            note_title(&second, "3836", true),
            ("3836".to_string(), false)
        );
    }

    #[test]
    fn days_and_years_are_read_from_iso_text() {
        assert_eq!(iso_day("2026-08-14"), "2026-08-14");
        assert_eq!(iso_day("2026-08-14T10:00:00Z"), "2026-08-14");
        assert_eq!(iso_day("soon"), "");
        assert_eq!(year_of_day(0), 1970);
        assert_eq!(year_of_day(20_454), 2026);
        assert_eq!(year_of_day(-1), 1969);
    }

    #[test]
    fn numbers_drop_needless_decimals() {
        assert_eq!(format_number(3000.0), "3000");
        assert_eq!(format_number(3.4), "3.4");
        assert_eq!(format_number(0.12345), "0.123");
        assert_eq!(format_number(-2.0), "-2");
    }

    #[test]
    fn only_https_links_open() {
        assert_eq!(
            openable_link("http://i.imgur.com/vJ17e3e.jpg").as_deref(),
            Some("https://i.imgur.com/vJ17e3e.jpg")
        );
        assert!(openable_link("https://github.com/FAForever/fa/pull/1").is_some());
        assert!(openable_link("http://example.com").is_none());
        assert!(openable_link("https://a b").is_none());
    }
}
