//! Pure Galactic War rules: online commander count, faction mapping, territory
//! ring geometry, cycle age parsing, starfield generation and faction emblems.

use std::sync::OnceLock;
use std::time::{SystemTime, UNIX_EPOCH};

use faf_domain::state::{GalacticWarFaction, GalacticWarStatistics};

use crate::i18n::t;

/// Whatever faction the gateway sends that this client has no glyph or colour for.
pub(super) const UNKNOWN_FACTION: u8 = 5;

/// En dash shown where a figure has no value yet (matches `NO_VALUE` in
/// `GalacticWarPanel.tsx`).
pub(super) const NO_VALUE: &str = "\u{2013}";

pub(super) const SKY_WIDTH: f32 = 1600.0;
pub(super) const SKY_HEIGHT: f32 = 1000.0;
const SKY_SEED: u32 = 0x6a1ac71c;

/// Commanders online: the sum of every faction's online avatars, matching the
/// in-game faction bar rather than raw gateway connections.
pub(super) fn online_commanders(statistics: Option<&GalacticWarStatistics>) -> u32 {
    let Some(stats) = statistics else {
        return 0;
    };
    stats.factions.iter().fold(0_u32, |total, faction| {
        total.saturating_add(faction.num_online_avatars)
    })
}

/// Map a gateway faction name to the game's faction number (1 UEF, 2 Aeon,
/// 3 Cybran, 4 Seraphim, 5 unknown).
pub(super) fn faction_number(name: &str) -> u8 {
    match name.trim().to_ascii_lowercase().as_str() {
        "uef" | "united earth federation" => 1,
        "aeon" | "aeon illuminate" => 2,
        "cybran" | "cybran nation" => 3,
        "seraphim" | "seraphim army" => 4,
        _ => UNKNOWN_FACTION,
    }
}

pub(super) use crate::theme::faction_color_token;

/// Translated full Galactic War faction name, falling back to the gateway's own
/// text when the faction is unknown.
pub(super) fn galactic_war_faction_label(name: &str, fallback: &str) -> String {
    let key = match faction_number(name) {
        1 => Some("lobby.galacticWar.faction.name.uef"),
        2 => Some("lobby.galacticWar.faction.name.aeon"),
        3 => Some("lobby.galacticWar.faction.name.cybran"),
        4 => Some("lobby.galacticWar.faction.name.seraphim"),
        _ => None,
    };
    key.map(t).unwrap_or_else(|| fallback.to_owned())
}

#[derive(Debug, Clone, PartialEq)]
pub(super) struct RingSegment {
    pub name: String,
    pub faction: u8,
    pub color_token: &'static str,
    pub planets: u32,
    /// Fraction of the whole ring, `0.0..=1.0`.
    pub share: f32,
    /// Where this arc starts, as a fraction of the ring.
    pub offset: f32,
}

/// Arcs for the territory ring, in the order the gateway sent them.
/// Returns empty when no planets are held at all rather than dividing by zero.
pub(super) fn ring_segments(factions: &[GalacticWarFaction]) -> Vec<RingSegment> {
    let total: u64 = factions
        .iter()
        .map(|faction| u64::from(faction.num_planets))
        .sum();
    if total == 0 {
        return Vec::new();
    }
    let total_f = total as f64;
    let mut offset = 0.0_f64;
    factions
        .iter()
        .map(|faction| {
            let number = faction_number(&faction.name);
            let share = f64::from(faction.num_planets) / total_f;
            let segment = RingSegment {
                name: faction.name.clone(),
                faction: number,
                color_token: faction_color_token(number),
                planets: faction.num_planets,
                share: share as f32,
                offset: offset as f32,
            };
            offset += share;
            segment
        })
        .collect()
}

pub(super) fn planets_total(segments: &[RingSegment]) -> u32 {
    segments.iter().fold(0_u32, |total, segment| {
        total.saturating_add(segment.planets)
    })
}

/// Bytes rounded to whole megabytes.
pub(super) fn megabytes(bytes: u32) -> u32 {
    ((f64::from(bytes)) / (1024.0 * 1024.0)).round() as u32
}

pub(super) fn now_unix_seconds() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |duration| duration.as_secs() as i64)
}

/// Whole days since `started_at`, or `None` when unreadable or in the future.
/// Handles both ISO 8601 (`2026-01-01T00:00:00.000Z`, offsets) and the
/// gateway's space-separated UTC timestamp (`2026-03-15 22:55:15`).
pub(super) fn cycle_age_in_days(started_at: &str, now_secs: i64) -> Option<i64> {
    let started = parse_gateway_timestamp(started_at)?;
    let elapsed = now_secs - started;
    if elapsed < 0 {
        return None;
    }
    Some(elapsed / 86_400)
}

fn parse_gateway_timestamp(raw: &str) -> Option<i64> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let (date_str, rest) = trimmed.split_once(['T', 't', ' '])?;
    let mut date_parts = date_str.split('-');
    let year: i64 = date_parts.next()?.parse().ok()?;
    let month: u32 = date_parts.next()?.parse().ok()?;
    let day: u32 = date_parts.next()?.parse().ok()?;
    if date_parts.next().is_some() || !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }

    // Split optional timezone suffix (`Z`, `+HH:MM`, `-HH:MM`).
    let (time_and_frac, tz_offset_secs) = if let Some(stripped) =
        rest.strip_suffix('Z').or_else(|| rest.strip_suffix('z'))
    {
        (stripped, 0_i64)
    } else if let Some(pos) = rest.rfind(['+', '-']) {
        let sign = if rest.as_bytes()[pos] == b'-' {
            -1_i64
        } else {
            1_i64
        };
        let tz = &rest[pos + 1..];
        let (tz_h, tz_m) = match tz.split_once(':') {
            Some((h, m)) => (h.parse::<i64>().ok()?, m.parse::<i64>().ok()?),
            None if tz.len() == 4 => (tz[..2].parse::<i64>().ok()?, tz[2..].parse::<i64>().ok()?),
            None => return None,
        };
        if tz_h > 23 || tz_m > 59 {
            return None;
        }
        (&rest[..pos], sign * (tz_h * 3600 + tz_m * 60))
    } else {
        (rest, 0_i64)
    };

    let time_core = time_and_frac.split('.').next()?;
    let mut time_parts = time_core.split(':');
    let hour: i64 = time_parts.next()?.parse().ok()?;
    let minute: i64 = time_parts.next()?.parse().ok()?;
    let second: i64 = time_parts
        .next()
        .map(|s| s.parse::<i64>().ok())
        .unwrap_or(Some(0))?;
    if time_parts.next().is_some()
        || !(0..=23).contains(&hour)
        || !(0..=59).contains(&minute)
        || !(0..=60).contains(&second)
    {
        return None;
    }

    let days = crate::datetime::days_from_civil(year, month, day);
    Some(days * 86_400 + hour * 3600 + minute * 60 + second - tz_offset_secs)
}

#[derive(Debug, Clone, Copy)]
pub(super) struct Star {
    pub x: f32,
    pub y: f32,
    pub r: f32,
    pub opacity: f32,
}

pub(super) struct Sky {
    pub faint: Vec<Star>,
    pub bright: Vec<Star>,
}

/// Deterministic seeded night sky matching `GalacticWarStarfield.tsx`.
pub(super) fn sky() -> &'static Sky {
    static SKY: OnceLock<Sky> = OnceLock::new();
    SKY.get_or_init(build_sky)
}

fn build_sky() -> Sky {
    let mut state = SKY_SEED;
    let mut next = || -> f32 {
        state = state.wrapping_add(0x6d2b79f5);
        let mut t = state;
        t = (t ^ (t >> 15)).wrapping_mul(t | 1);
        t ^= t.wrapping_add((t ^ (t >> 7)).wrapping_mul(t | 61));
        ((t ^ (t >> 14)) as f64 / 4_294_967_296.0) as f32
    };
    let gaussian =
        |next: &mut dyn FnMut() -> f32| -> f32 { (next() + next() + next() + next() - 2.0) / 2.0 };

    let mut faint = Vec::with_capacity(480);
    for _ in 0..260 {
        faint.push(Star {
            x: next() * SKY_WIDTH,
            y: next() * SKY_HEIGHT,
            r: 0.5 + next() * 0.8,
            opacity: 0.3 + next() * 0.5,
        });
    }
    for _ in 0..220 {
        let along = next();
        let across = gaussian(&mut next) * 130.0;
        faint.push(Star {
            x: along * SKY_WIDTH + across * 0.35,
            y: SKY_HEIGHT * 0.88 - along * SKY_HEIGHT * 0.7 + across,
            r: 0.45 + next() * 0.7,
            opacity: 0.25 + next() * 0.45,
        });
    }
    let mut bright = Vec::with_capacity(18);
    for _ in 0..18 {
        bright.push(Star {
            x: next() * SKY_WIDTH,
            y: next() * SKY_HEIGHT,
            r: 1.1 + next() * 0.9,
            opacity: 0.7 + next() * 0.3,
        });
    }
    Sky { faint, bright }
}

/// Official faction emblem SVG bytes (from `ui/src/shared/components/FactionIcon.tsx`)
/// filled with `currentColor` for `gpui_kit::component::Icon::default().data(...)`.
pub(in crate::views::play) fn faction_emblem_svg(faction: u8) -> Option<&'static [u8]> {
    const UEF: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 1.5 45 55" fill="currentColor"><path d="M9 34.5 3.4 28.9 9 23.3l5.6 5.6L9 34.5Zm6.7 6.7-5.6-5.6 5.6-5.6 5.6 5.6-5.6 5.6Zm6.7 6.7-5.6-5.6 5.6-5.6 5.6 5.6-5.6 5.6Zm6.7-6.7-5.6-5.6 5.6-5.6 5.6 5.6-5.6 5.6Zm6.7-6.7-5.6-5.6 5.6-5.6 5.6 5.6-5.6 5.6ZM22.4 34.5 10.1 22.3 22.4 10l12.3 12.3-12.3 12.2Z"/></svg>"#;
    const AEON: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 1 47 56" fill="currentColor"><path d="M23.2 28.7c-3.4 0-6.1-4.9-6.1-10.9 0-3.6 1-6.8 2.5-8.8C13.5 11.6 9 20.5 9 31.1h.4c5.3 0 9.7 3.7 10.7 8.7.4-3.4 1.7-5.9 3.1-5.9s2.7 2.5 3.1 5.9c1-5 5.4-8.7 10.7-8.7h.4c0-10.6-4.5-19.5-10.6-22.1 1.5 2 2.5 5.2 2.5 8.8 0 6-2.7 10.9-6.1 10.9Zm0 7.8c-1 0-1.9 2.7-1.9 6.1s.8 6.1 1.9 6.1 1.9-2.7 1.9-6.1-.9-6.1-1.9-6.1Z"/></svg>"#;
    const CYBRAN: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 2.75 25 27" fill="currentColor"><path d="m12.4 14.9-2.5 4.3h5l-2.5-4.3Zm4.3 4.8 6.5 3.7-3.3-5.6-.7.4-1-1.8 1.7-3h-3.5l-1-1.8.8-.4-3.3-5.7v7.5l3.8 6.7Zm-8.2.9L2 24.3h6.5v-.8h2.1l1.8 3 1.7-3h2.1v.8h6.5l-6.5-3.7H8.5Zm3.3-7.6V5.5l-3.2 5.7.7.4-1 1.8H4.8l1.7 3-1 1.8-.8-.4-3.2 5.6L8 19.7l3.8-6.7Z"/></svg>"#;
    const SERAPHIM: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 2.75 48 56" fill="currentColor"><path d="M18.7 35.7c1.1-1.9 3-3.1 5-3.1s3.9 1.2 5 3.1c-.9-3.7-2.8-6.3-5-6.3s-4.1 2.6-5 6.3Zm10.2 5.3c0-3.6-2.3-6.6-5.2-6.6s-5.1 3-5.1 6.6 2.3 6.6 5.1 6.6 5.2-3 5.2-6.6Zm-1 6.3c1.5-1.5 2.5-3.9 2.5-6.5 0-.9-.1-1.8-.3-2.6 0-.7.2-2.2-.4-4.4-.6-2.2-2-3.8-2.8-4.7 1.3-.3 2.4-1.4 3.2-2.7.8-1.4 1.7-3.5 2-7.1.3-3.6-.7-8.3-1.2-10 1.2 1.5 2.9 4.4 4 7.2 1.1 2.7 2.3 7 2.7 10 .5 3 .6 4.9.2 6.9-1.4-.8-2.3-.2-2.7.1-.4.3-1.2 1.2-1.6 2.3-.4 1.1-.6 2.7-.4 3.9.2 1.2.7 1.5 1.1 1.5s1.1-.2 2.6-2c1.5-1.7 2.6-3.8 3-4.9.4-1.1 1-2.8 1.5-4.7.4 3.5-.3 6.9-1.2 9.2-.9 2.4-2.2 4.8-5 7.8-2.7 3.1-5.6 4.9-8.6 5.6.4-.6.8-1.5 1-2.3.3-.9.3-1.8.4-2.6Zm-8.3 0c-1.5-1.5-2.6-3.9-2.6-6.5 0-1 .2-2 .4-2.9-.1-1.3 0-2.1.2-3.2.2-1.1.7-2.4 1.1-3.2-2.5-.8-3.7-2.3-4.4-4-.7-1.6-.9-4.3-.8-6.6.1-2.4.5-4 1-5.5-1.4 1.7-3 4.4-3.7 6-.7 1.7-1.4 4.3-1.6 6.2-.2 1.9-.2 3.7.4 5.8 1.5-.9 2.4-.2 2.7.1.4.3 1.2 1.3 1.7 2.5.4 1.3.5 2.5.3 3.7-.2 1.1-.7 1.4-1.1 1.4s-1.1-.2-2.6-1.9c-1.5-1.8-2.6-3.9-3-5-.4-1-.9-2.5-1.3-4.5-.5 3.4 0 6.1 1 9 1.1 2.9 3.3 5.8 5 7.8 1.7 2 4.6 4.5 8.6 5.6-.5-.9-.7-1.5-1-2.5-.2-.9-.3-1.7-.3-2.4Z"/></svg>"#;
    match faction {
        1 => Some(UEF),
        2 => Some(AEON),
        3 => Some(CYBRAN),
        4 => Some(SERAPHIM),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use faf_domain::state::{GalacticWarFaction, GalacticWarSeason, GalacticWarStatistics};

    use super::{
        cycle_age_in_days, faction_emblem_svg, faction_number, megabytes, online_commanders,
        planets_total, ring_segments, sky, UNKNOWN_FACTION,
    };

    fn faction(name: &str, planets: u32, online: u32) -> GalacticWarFaction {
        GalacticWarFaction {
            id: 0,
            name: name.into(),
            long_name: name.into(),
            num_avatars: 0,
            num_alive_avatars: 0,
            num_online_avatars: online,
            num_planets: planets,
        }
    }

    #[test]
    fn online_commanders_sums_faction_online_avatars_not_gateway_connections() {
        let stats = GalacticWarStatistics {
            season: GalacticWarSeason {
                num_online_players: 6,
                ..Default::default()
            },
            factions: vec![
                faction("UEF", 0, 1),
                faction("Aeon", 0, 0),
                faction("Cybran", 0, 0),
                faction("Seraphim", 0, 0),
            ],
            ..Default::default()
        };
        assert_eq!(online_commanders(Some(&stats)), 1);
        assert_eq!(online_commanders(None), 0);
        assert_eq!(
            online_commanders(Some(&GalacticWarStatistics::default())),
            0
        );
    }

    #[test]
    fn faction_identity_maps_by_name_with_fallback() {
        assert_eq!(faction_number("UEF"), 1);
        assert_eq!(faction_number("Aeon"), 2);
        assert_eq!(faction_number("Cybran"), 3);
        assert_eq!(faction_number(" seraphim "), 4);
        assert_eq!(faction_number("Nomads"), UNKNOWN_FACTION);
        assert_eq!(faction_number(""), UNKNOWN_FACTION);
        for id in 1..=4 {
            assert!(faction_emblem_svg(id).is_some());
        }
        assert!(faction_emblem_svg(UNKNOWN_FACTION).is_none());
    }

    #[test]
    fn territory_ring_sizes_arcs_and_handles_empty_seasons() {
        let segments = ring_segments(&[faction("UEF", 30, 0), faction("Aeon", 10, 0)]);
        assert_eq!(segments.len(), 2);
        assert!((segments[0].share - 0.75).abs() < 1e-6);
        assert!((segments[1].share - 0.25).abs() < 1e-6);
        assert!((segments[0].offset - 0.0).abs() < 1e-6);
        assert!((segments[1].offset - 0.75).abs() < 1e-6);
        assert_eq!(planets_total(&segments), 40);

        let ordered = ring_segments(&[faction("Seraphim", 1, 0), faction("UEF", 1, 0)]);
        assert_eq!(ordered[0].name, "Seraphim");
        assert_eq!(ordered[0].color_token, "faction-seraphim");
        assert_eq!(ordered[1].name, "UEF");
        assert_eq!(ordered[1].color_token, "faction-uef");

        let four = ring_segments(&[
            faction("UEF", 254, 0),
            faction("Aeon", 245, 0),
            faction("Cybran", 249, 0),
            faction("Seraphim", 252, 0),
        ]);
        let sum: f32 = four.iter().map(|s| s.share).sum();
        assert!((sum - 1.0).abs() < 1e-5);

        assert!(ring_segments(&[faction("UEF", 0, 0), faction("Aeon", 0, 0)]).is_empty());
        assert!(ring_segments(&[]).is_empty());
    }

    #[test]
    fn cycle_age_parses_iso_and_gateway_timestamps() {
        // 2026-01-01T00:00:00Z is 1767225600
        let jan1 = 1_767_225_600_i64;
        assert_eq!(
            cycle_age_in_days("2026-01-01T00:00:00.000Z", jan1 + 10 * 86_400 + 3600),
            Some(10)
        );
        assert_eq!(
            cycle_age_in_days("2026-01-01 00:00:00", jan1 + 5 * 86_400),
            Some(5)
        );
        assert_eq!(
            cycle_age_in_days("2026-01-01T00:00:00.000Z", jan1 - 1),
            None
        );
        assert_eq!(cycle_age_in_days("", jan1), None);
        assert_eq!(cycle_age_in_days("not-a-date", jan1), None);
        assert_eq!(megabytes(12_582_912), 12);
    }

    #[test]
    fn starfield_is_deterministic() {
        let s = sky();
        assert_eq!(s.faint.len(), 480);
        assert_eq!(s.bright.len(), 18);
        assert!(s.bright[0].r >= 1.1);
    }
}
