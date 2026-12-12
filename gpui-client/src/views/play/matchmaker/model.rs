//! Pure matchmaker, rating-range, countdown, party, map-pool and recent-game
//! rules for the native Play tab's matchmaker surface.

use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

use faf_domain::state::maps::{MatchmakerMapPool, MatchmakerPoolMap};
use faf_domain::state::player_card::{PlayerLeaguePlacement, PlayerRatingSummary};
use faf_domain::state::replays::{ReplayPlayer, ReplayTeam, VaultReplay};
use faf_domain::state::settings::{MAX_PARTY_CHAT_PX, MIN_PARTY_CHAT_PX};
use faf_domain::state::{
    Game, JoinState, MatchmakerQueue, MatchmakingState, PartyMember, PartyState, Player,
    PlayerLobbyRating, PlayerProfile, RatingRange, SocialState,
};
use gpui_kit::http_client::Url;
use gpui_kit::{Image, ImageFormat};

use crate::i18n::{t, t_args};

/// The lobby server's party limit and largest matchmaker team size.
pub(super) const PARTY_CAPACITY: usize = 4;

/// Designed width of the party chat rail when no custom width is stored.
pub(super) const DEFAULT_PARTY_CHAT_WIDTH: f32 = 440.0;

/// The four playable factions in display order (UEF, Cybran, Aeon, Seraphim),
/// matching `MATCHMAKER_FACTIONS` in `MatchmakerFactionPicker.tsx`.
pub(super) const MATCHMAKER_FACTIONS: [&str; 4] = ["UEF", "Cybran", "Aeon", "Seraphim"];

/// Faction display order by game faction id (1 UEF, 3 Cybran, 2 Aeon, 4 Seraphim).
const FACTION_DISPLAY_ORDER: [u8; 4] = [1, 3, 2, 4];

const UNCERTAIN_ABOVE: f64 = 200.0;
const CONFIDENT_BELOW: f64 = 100.0;
const TRUESKILL_BETA: f64 = 240.0;
const SEARCH_EXPANSION_MAX: f64 = 0.25;
const SEARCH_EXPANSION_STEP: f64 = 0.05;
const NEWBIE_MIN_GAMES: i32 = 10;
const NEWBIE_BASE_MEAN: f64 = 500.0;

pub(super) const RATING_GRAPH_DOMAIN: (f64, f64) = (0.0, 2400.0);
pub(super) const RATING_GRAPH_TICKS: [i32; 4] = [0, 800, 1600, 2400];
const RATING_GRAPH_STEPS: usize = 48;
const FULL_PEAK_DENSITY: f64 = 2.5;

const PARTY_CHANNEL_SUFFIX: &str = "'sParty";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum QueueDisplayState {
    Idle,
    Searching,
    Found,
    Launching,
    Cancelled,
}

pub(super) fn state_for_queue(state: &MatchmakingState, queue_name: &str) -> QueueDisplayState {
    match state {
        MatchmakingState::Preparing { queue_names }
        | MatchmakingState::Searching { queue_names } => {
            if queue_names.iter().any(|name| name == queue_name) {
                QueueDisplayState::Searching
            } else {
                QueueDisplayState::Idle
            }
        }
        MatchmakingState::MatchFound { queue_name: active } => {
            if active == queue_name {
                QueueDisplayState::Found
            } else {
                QueueDisplayState::Idle
            }
        }
        MatchmakingState::Launching { queue_name: active } => {
            if active == queue_name {
                QueueDisplayState::Launching
            } else {
                QueueDisplayState::Idle
            }
        }
        MatchmakingState::Cancelled { queue_name: active } => {
            if active.is_none() || active.as_deref() == Some(queue_name) {
                QueueDisplayState::Cancelled
            } else {
                QueueDisplayState::Idle
            }
        }
        MatchmakingState::Idle => QueueDisplayState::Idle,
    }
}

pub(super) fn active_search_queues(state: &MatchmakingState) -> &[String] {
    match state {
        MatchmakingState::Preparing { queue_names }
        | MatchmakingState::Searching { queue_names } => queue_names,
        _ => &[],
    }
}

pub(super) fn queue_title(queue: &MatchmakerQueue) -> String {
    format!("{} vs {}", queue.team_size, queue.team_size)
}

pub(super) fn players_per_match(queue: &MatchmakerQueue) -> i32 {
    queue.team_size * 2
}

pub(super) fn now_millis() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis() as i64)
        .unwrap_or(0)
}

/// Whole seconds until `queue` pops next, never below zero and never above the
/// server's delta. Mirrors `queuePopClock.ts`.
pub(super) fn seconds_until(queue: &MatchmakerQueue, now_ms: i64) -> i64 {
    let delta = i64::from(queue.queue_pop_time_seconds.max(0));
    let Some(at_ms) = parse_rfc3339_ms(&queue.queue_pops_at) else {
        return delta;
    };
    let diff = at_ms - now_ms;
    let remaining = if diff <= 0 { 0 } else { (diff + 999) / 1000 };
    remaining.min(delta)
}

/// Format seconds as `m:ss` (or `h:mm:ss` when an hour or more).
pub(super) fn format_clock_duration(seconds: i64) -> String {
    let clamped = seconds.max(0);
    let hours = clamped / 3600;
    let minutes = (clamped % 3600) / 60;
    let secs = clamped % 60;
    if hours > 0 {
        format!("{hours}:{minutes:02}:{secs:02}")
    } else {
        format!("{minutes}:{secs:02}")
    }
}

/// Parse an RFC 3339 timestamp (`YYYY-MM-DDTHH:MM:SS[.fff](Z|+HH:MM|-HH:MM)`)
/// into Unix epoch milliseconds.
pub(super) fn parse_rfc3339_ms(input: &str) -> Option<i64> {
    let text = input.trim();
    if text.len() < 20 {
        return None;
    }
    let bytes = text.as_bytes();
    if bytes[4] != b'-'
        || bytes[7] != b'-'
        || !matches!(bytes[10], b'T' | b't' | b' ')
        || bytes[13] != b':'
        || bytes[16] != b':'
    {
        return None;
    }
    let year: i64 = text[0..4].parse().ok()?;
    let month: i64 = text[5..7].parse().ok()?;
    let day: i64 = text[8..10].parse().ok()?;
    let hour: i64 = text[11..13].parse().ok()?;
    let minute: i64 = text[14..16].parse().ok()?;
    let second: i64 = text[17..19].parse().ok()?;
    if !(1..=12).contains(&month)
        || !(1..=31).contains(&day)
        || !(0..=23).contains(&hour)
        || !(0..=59).contains(&minute)
        || !(0..=60).contains(&second)
    {
        return None;
    }

    let mut rest = &text[19..];
    let mut millis: i64 = 0;
    if let Some(after_dot) = rest.strip_prefix('.') {
        let digits_len = after_dot
            .bytes()
            .take_while(|byte| byte.is_ascii_digit())
            .count();
        if digits_len == 0 {
            return None;
        }
        let frac = &after_dot[..digits_len];
        let mut scale = 100;
        for byte in frac.bytes().take(3) {
            millis += i64::from(byte - b'0') * scale;
            scale /= 10;
        }
        rest = &after_dot[digits_len..];
    }

    let tz_offset_secs: i64 = if rest.eq_ignore_ascii_case("z") {
        0
    } else if rest.len() == 6
        && matches!(rest.as_bytes()[0], b'+' | b'-')
        && rest.as_bytes()[3] == b':'
    {
        let sign = if rest.as_bytes()[0] == b'+' { 1 } else { -1 };
        let tz_h: i64 = rest[1..3].parse().ok()?;
        let tz_m: i64 = rest[4..6].parse().ok()?;
        sign * (tz_h * 3600 + tz_m * 60)
    } else {
        return None;
    };

    let days = days_from_civil(year, month, day);
    let secs = days * 86_400 + hour * 3_600 + minute * 60 + second - tz_offset_secs;
    Some(secs * 1000 + millis)
}

/// Howard Hinnant's civil-to-days algorithm (days since 1970-01-01).
fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let y = year - if month <= 2 { 1 } else { 0 };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let m = month + if month > 2 { -3 } else { 9 };
    let doy = (153 * m + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

fn rating_key(value: &str) -> String {
    value
        .chars()
        .filter(|ch| ch.is_ascii_alphanumeric())
        .map(|ch| ch.to_ascii_lowercase())
        .collect()
}

fn queue_key_of(queue_name: &str) -> String {
    let raw = rating_key(queue_name);
    if raw == "tmm4v4" {
        "tmm4v4fullshare".to_owned()
    } else {
        raw
    }
}

/// Match a lobby queue identifier to API ratings, overriding with live lobby
/// ratings when available. Mirrors `matchmakerRatings.ts`.
pub(super) fn rating_for_queue(
    ratings: &[PlayerRatingSummary],
    queue_name: &str,
    live: &[PlayerLobbyRating],
) -> Option<PlayerRatingSummary> {
    let key = queue_key_of(queue_name);
    let from_profile = ratings
        .iter()
        .find(|rating| rating_key(&rating.technical_name) == key);
    let from_lobby = live
        .iter()
        .find(|rating| rating_key(&rating.leaderboard) == key);

    let Some(live_rating) = from_lobby else {
        return from_profile.cloned();
    };
    Some(PlayerRatingSummary {
        leaderboard_id: from_profile.map_or(0, |r| r.leaderboard_id),
        technical_name: from_profile
            .map(|r| r.technical_name.clone())
            .unwrap_or_else(|| live_rating.leaderboard.clone()),
        won_games: from_profile.map_or(0, |r| r.won_games),
        update_time: from_profile
            .map(|r| r.update_time.clone())
            .unwrap_or_default(),
        rating: live_rating.rating,
        mean: f64::from(live_rating.mean),
        deviation: f64::from(live_rating.deviation),
        games_played: if live_rating.games_played > 0 {
            live_rating.games_played
        } else {
            from_profile.map_or(0, |r| r.games_played)
        },
    })
}

pub(super) fn placement_for_queue<'a>(
    placements: &'a [PlayerLeaguePlacement],
    queue_name: &str,
) -> Option<&'a PlayerLeaguePlacement> {
    let key = queue_key_of(queue_name);
    placements
        .iter()
        .find(|placement| rating_key(&placement.technical_name) == key)
}

pub(super) fn division_label(division: &str) -> String {
    let key = division.trim().to_ascii_lowercase();
    if key.is_empty() {
        return t("leagues.division.none");
    }
    let catalog_key = match key.as_str() {
        "bronze" => Some("leagues.division.bronze"),
        "silver" => Some("leagues.division.silver"),
        "gold" => Some("leagues.division.gold"),
        "diamond" => Some("leagues.division.diamond"),
        "master" => Some("leagues.division.master"),
        "grandmaster" => Some("leagues.division.grandmaster"),
        _ => None,
    };
    if let Some(catalog_key) = catalog_key {
        return t(catalog_key);
    }
    key.split(['_', '-'])
        .filter(|part| !part.is_empty())
        .map(|part| {
            let mut chars = part.chars();
            match chars.next() {
                Some(first) => format!("{}{}", first.to_ascii_uppercase(), chars.as_str()),
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

pub(super) fn placement_label(placement: Option<&PlayerLeaguePlacement>) -> Option<String> {
    let placement = placement?;
    if placement.division.trim().is_empty() {
        return None;
    }
    let name = division_label(&placement.division);
    let numeral = placement.subdivision.trim();
    if numeral.is_empty() {
        Some(name)
    } else {
        Some(t_args(
            "leagues.tier",
            &[("division", &name), ("subdivision", numeral)],
        ))
    }
}

fn windows_for<'a>(
    queue: &'a MatchmakerQueue,
    rating: Option<&PlayerRatingSummary>,
) -> &'a [RatingRange] {
    if let Some(rating) = rating {
        if rating.mean.is_finite()
            && rating.deviation.is_finite()
            && rating.deviation <= UNCERTAIN_ABOVE
        {
            return if rating.deviation < CONFIDENT_BELOW {
                &queue.boundary_80s
            } else {
                &queue.boundary_75s
            };
        }
    }
    if !queue.boundary_80s.is_empty() {
        &queue.boundary_80s
    } else {
        &queue.boundary_75s
    }
}

fn matchmaking_mean(rating: &PlayerRatingSummary) -> Option<f64> {
    if !rating.mean.is_finite() {
        return None;
    }
    let games = rating.games_played;
    if games > NEWBIE_MIN_GAMES {
        Some(rating.mean)
    } else {
        Some(
            (f64::from(NEWBIE_MIN_GAMES - games) * NEWBIE_BASE_MEAN
                + f64::from(games) * rating.mean)
                / f64::from(NEWBIE_MIN_GAMES),
        )
    }
}

pub(super) fn match_reach(deviation: f64, expansion: f64) -> f64 {
    let c2 = 2.0 * TRUESKILL_BETA * TRUESKILL_BETA + 2.0 * deviation * deviation;
    let self_quality = ((2.0 * TRUESKILL_BETA * TRUESKILL_BETA) / c2).sqrt();
    let ratio = 0.8 - expansion / self_quality;
    if ratio <= 0.0 {
        return f64::INFINITY;
    }
    (-2.0 * c2 * ratio.ln()).sqrt()
}

pub(super) fn match_reaches(rating: &PlayerRatingSummary) -> Option<(f64, f64, f64)> {
    if !rating.deviation.is_finite() {
        return None;
    }
    let now = match_reach(rating.deviation, 0.0);
    let waited = match_reach(rating.deviation, SEARCH_EXPANSION_MAX);
    let per_pop = (waited - now) / (SEARCH_EXPANSION_MAX / SEARCH_EXPANSION_STEP);
    Some((now, waited, per_pop))
}

/// Queued searches that could match with you, or `None` when no honest answer
/// can be given. Mirrors `playersInRatingRange` in `queueRatingRange.ts`.
pub(super) fn players_in_rating_range(
    queue: &MatchmakerQueue,
    rating: Option<&PlayerRatingSummary>,
    own_searches: usize,
) -> Option<usize> {
    let rating = rating?;
    if !rating.mean.is_finite()
        || !rating.deviation.is_finite()
        || rating.deviation > UNCERTAIN_ABOVE
    {
        return None;
    }
    let windows = windows_for(queue, Some(rating));
    if windows.is_empty() {
        return None;
    }
    let in_range = if queue.team_size == 1 {
        let mean = matchmaking_mean(rating)?;
        let (_, waited, _) = match_reaches(rating)?;
        windows
            .iter()
            .filter(|window| {
                let middle = (f64::from(window.min) + f64::from(window.max)) / 2.0;
                (middle - mean).abs() <= waited
            })
            .count()
    } else {
        let mean = rating.mean;
        windows
            .iter()
            .filter(|window| f64::from(window.min) < mean && mean < f64::from(window.max))
            .count()
    };
    Some(in_range.saturating_sub(own_searches))
}

#[derive(Debug, Clone, PartialEq)]
pub(super) struct RatingGraphPoint {
    pub rating: f64,
    pub value: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub(super) struct QueueRatingGraph {
    pub points: Vec<RatingGraphPoint>,
    pub marker: Option<RatingGraphPoint>,
}

/// Smooth Gaussian density curve across `[0, 2400]` for a queue's waiting
/// searches. Mirrors `queueRatingGraph` in `queueRatingRange.ts`.
pub(super) fn queue_rating_graph(
    queue: &MatchmakerQueue,
    rating: Option<&PlayerRatingSummary>,
) -> Option<QueueRatingGraph> {
    let windows = windows_for(queue, rating);
    let (from, to) = RATING_GRAPH_DOMAIN;
    let clamp = |value: f64| value.clamp(from, to);

    let centres: Vec<f64> = windows
        .iter()
        .filter_map(|window| {
            let middle = (f64::from(window.min) + f64::from(window.max)) / 2.0;
            middle.is_finite().then(|| clamp(middle))
        })
        .collect();
    if centres.is_empty() {
        return None;
    }

    let raw_density = |target: f64| -> f64 {
        centres
            .iter()
            .map(|&centre| {
                let distance = (target - centre) / TRUESKILL_BETA;
                (-0.5 * distance * distance).exp()
            })
            .sum()
    };

    let sample_ratings: Vec<f64> = (0..=RATING_GRAPH_STEPS)
        .map(|step| from + ((to - from) * step as f64) / RATING_GRAPH_STEPS as f64)
        .collect();
    let raw_samples: Vec<f64> = sample_ratings.iter().map(|&r| raw_density(r)).collect();
    let peak = raw_samples
        .iter()
        .copied()
        .fold(FULL_PEAK_DENSITY, f64::max);

    let points = sample_ratings
        .into_iter()
        .zip(raw_samples)
        .map(|(sample_rating, raw)| RatingGraphPoint {
            rating: sample_rating,
            value: raw / peak,
        })
        .collect();

    let marker = if players_in_rating_range(queue, rating, 0).is_some() {
        rating.map(|r| {
            let marker_rating = clamp(r.mean);
            RatingGraphPoint {
                rating: marker_rating,
                value: (raw_density(marker_rating) / peak).min(1.0),
            }
        })
    } else {
        None
    };

    Some(QueueRatingGraph { points, marker })
}

fn is_matchmaker_lobby(game: &Game) -> bool {
    game.game_type.eq_ignore_ascii_case("matchmaker") && game.launched_at.is_none()
}

/// Everybody seated in a running game or a non-matchmaker open lobby.
/// Mirrors `playersInGames` in `partyReadiness.ts`.
#[cfg(test)]
pub(super) fn players_in_games(open_games: &[Game], live_games: &[Game]) -> HashSet<String> {
    open_games
        .iter()
        .filter(|game| !is_matchmaker_lobby(game))
        .chain(live_games.iter())
        .flat_map(|game| game.teams.values().flatten().cloned())
        .collect()
}

pub(super) fn members_in_game(
    open_games: &[Game],
    live_games: &[Game],
    party: &PartyState,
    players: &[PlayerProfile],
    own_id: Option<i32>,
    own_name: &str,
    join: &JoinState,
) -> Vec<String> {
    let ids: Vec<i32> = if !party.members.is_empty() {
        party
            .members
            .iter()
            .map(|member| member.player_id)
            .collect()
    } else {
        own_id.into_iter().collect()
    };
    let in_any_game = |name: &str| {
        open_games
            .iter()
            .filter(|game| !is_matchmaker_lobby(game))
            .chain(live_games.iter())
            .any(|game| game.teams.values().flatten().any(|seated| seated == name))
    };
    let mut names = Vec::new();
    let self_busy = matches!(join, JoinState::Launched { .. } | JoinState::InGame)
        || (own_id.is_some() && in_any_game(own_name));
    if self_busy {
        names.push(own_name.to_owned());
    }
    for id in ids {
        if Some(id) == own_id {
            continue;
        }
        if let Some(player) = players.iter().find(|entry| entry.id == id) {
            if in_any_game(&player.login) {
                names.push(player.login.clone());
            }
        }
    }
    names
}

pub(super) fn party_member_name(
    member: &PartyMember,
    players: &[PlayerProfile],
    own_id: Option<i32>,
    own_name: &str,
) -> String {
    if let Some(login) = players
        .iter()
        .find(|player| player.id == member.player_id)
        .map(|player| player.login.as_str())
        .filter(|login| !login.is_empty())
    {
        return login.to_owned();
    }
    if Some(member.player_id) == own_id && !own_name.is_empty() {
        return own_name.to_owned();
    }
    member.name.clone()
}

/// The IRC room for a multi-player party, or `None` for solo or unresolved owner.
/// Mirrors `partyChatChannel` in `ui/src/shared/partyChat.ts`.
pub(super) fn party_chat_channel(
    party: &PartyState,
    social: &SocialState,
    self_player: Option<&Player>,
) -> Option<String> {
    if party.members.len() < 2 {
        return None;
    }
    let owner_id = party.owner_id?;
    if !party
        .members
        .iter()
        .any(|member| member.player_id == owner_id)
    {
        return None;
    }
    let login = social
        .players
        .iter()
        .find(|player| player.id == owner_id)
        .map(|player| player.login.as_str())
        .filter(|login| !login.is_empty())
        .or_else(|| {
            self_player
                .filter(|player| player.id == owner_id)
                .map(|player| player.name.as_str())
                .filter(|name| !name.is_empty())
        })?
        .trim();
    if login.is_empty()
        || login
            .chars()
            .any(|ch| ch.is_whitespace() || ch == ',' || ch == ':')
    {
        return None;
    }
    Some(format!("#{login}{PARTY_CHANNEL_SUFFIX}"))
}

pub(super) fn party_channel_label(channel: &str) -> String {
    if let Some(prefix) = channel.strip_suffix(PARTY_CHANNEL_SUFFIX) {
        format!("{prefix}'s Party")
    } else {
        channel.to_owned()
    }
}

pub(super) fn faction_id_from_name(name: &str) -> Option<u8> {
    match name.trim().to_ascii_lowercase().as_str() {
        "uef" | "united earth federation" => Some(1),
        "aeon" | "aeon illuminate" => Some(2),
        "cybran" | "cybran nation" => Some(3),
        "seraphim" | "seraphim army" => Some(4),
        "random" => Some(5),
        _ => None,
    }
}

pub(super) fn faction_label(id: u8) -> String {
    match id {
        1 => t("factions.uef"),
        2 => t("factions.aeon"),
        3 => t("factions.cybran"),
        4 => t("factions.seraphim"),
        5 => t("factions.random"),
        _ => t("factions.unknown"),
    }
}

pub(super) fn faction_label_from_name(name: &str) -> String {
    faction_id_from_name(name)
        .map(faction_label)
        .unwrap_or_else(|| name.to_owned())
}

pub(super) fn faction_color_token(id: u8) -> &'static str {
    match id {
        1 => "faction-uef",
        2 => "faction-aeon",
        3 => "faction-cybran",
        4 => "faction-seraphim",
        _ => "muted",
    }
}

pub(super) fn order_faction_names(names: &[String]) -> Vec<String> {
    let rank = |name: &str| {
        faction_id_from_name(name)
            .and_then(|id| FACTION_DISPLAY_ORDER.iter().position(|&item| item == id))
            .unwrap_or(FACTION_DISPLAY_ORDER.len())
    };
    let mut ordered = names.to_vec();
    ordered.sort_by_key(|name| rank(name));
    ordered
}

/// Toggle one faction in `selected`, returning `None` if removing it would
/// leave the selection empty.
pub(super) fn toggle_faction(selected: &[String], faction: &str) -> Option<Vec<String>> {
    let exists = selected
        .iter()
        .any(|item| item.eq_ignore_ascii_case(faction));
    let next: Vec<String> = if exists {
        selected
            .iter()
            .filter(|item| !item.eq_ignore_ascii_case(faction))
            .cloned()
            .collect()
    } else {
        let mut list = selected.to_vec();
        list.push(faction.to_owned());
        list
    };
    (!next.is_empty()).then_some(next)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum QueueBoard {
    OneVOne,
    TwoVTwo,
    ThreeVThree,
    FourVFour,
}

impl QueueBoard {
    pub const ALL: [Self; 4] = [
        Self::OneVOne,
        Self::TwoVTwo,
        Self::ThreeVThree,
        Self::FourVFour,
    ];

    pub const fn label(self) -> &'static str {
        match self {
            Self::OneVOne => "1v1",
            Self::TwoVTwo => "2v2",
            Self::ThreeVThree => "3v3",
            Self::FourVFour => "4v4",
        }
    }

    const fn boards(self) -> &'static [&'static str] {
        match self {
            Self::OneVOne => &["ladder_1v1", "ladder1v1"],
            Self::TwoVTwo => &["tmm_2v2", "tmm2v2", "ladder2v2"],
            Self::ThreeVThree => &["tmm_3v3", "tmm3v3", "ladder3v3"],
            Self::FourVFour => &[
                "tmm_4v4",
                "tmm4v4",
                "tmm_4v4_full_share",
                "ladder4v4",
                "4v4_full_share",
            ],
        }
    }
}

pub(super) fn invite_queue_rating(player: &PlayerProfile, queue: QueueBoard) -> Option<i32> {
    let boards = queue.boards();
    player
        .ratings
        .iter()
        .find(|rating| boards.contains(&rating.leaderboard.as_str()))
        .map(|rating| rating.rating)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum InviteSortKey {
    Name,
    Queue(QueueBoard),
}

impl InviteSortKey {
    pub const fn first_descending(self) -> bool {
        matches!(self, Self::Queue(_))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct InviteSort {
    pub key: InviteSortKey,
    pub descending: bool,
}

impl InviteSort {
    pub fn cycle(current: Option<Self>, key: InviteSortKey) -> Option<Self> {
        let first = key.first_descending();
        match current {
            Some(existing) if existing.key == key => {
                if existing.descending == first {
                    Some(Self {
                        key,
                        descending: !first,
                    })
                } else {
                    None
                }
            }
            _ => Some(Self {
                key,
                descending: first,
            }),
        }
    }
}

pub(super) struct InviteFilter<'a> {
    pub self_id: Option<i32>,
    pub party_member_ids: &'a HashSet<i32>,
    pub query: &'a str,
    pub country: &'a str,
    pub clan: &'a str,
    pub rating_ranges: &'a HashMap<QueueBoard, (Option<i32>, Option<i32>)>,
    pub sort: Option<InviteSort>,
}

pub(super) fn filter_and_sort_invite_candidates<'a>(
    players: &'a [PlayerProfile],
    friends: &HashSet<String>,
    filter: &InviteFilter<'_>,
) -> Vec<&'a PlayerProfile> {
    let normalized = filter.query.trim().to_lowercase();
    let mut candidates: Vec<_> = players
        .iter()
        .filter(|player| {
            Some(player.id) != filter.self_id && !filter.party_member_ids.contains(&player.id)
        })
        .filter(|player| {
            filter.country == "*" || player.country.eq_ignore_ascii_case(filter.country)
        })
        .filter(|player| {
            filter.clan == "*"
                || (filter.clan.is_empty() && player.clan.is_empty())
                || player.clan == filter.clan
        })
        .filter(|player| {
            QueueBoard::ALL.iter().all(|&queue| {
                let Some(&(low, high)) = filter.rating_ranges.get(&queue) else {
                    return true;
                };
                if low.is_none() && high.is_none() {
                    return true;
                }
                let Some(rating) = invite_queue_rating(player, queue) else {
                    return false;
                };
                low.is_none_or(|min| rating >= min) && high.is_none_or(|max| rating <= max)
            })
        })
        .filter_map(|player| {
            let name = player.login.to_lowercase();
            if !normalized.is_empty() && !name.contains(&normalized) {
                return None;
            }
            let friend = filter.sort.is_none() && friends.contains(&name);
            Some((player, name, friend))
        })
        .collect();

    candidates.sort_by(
        |(left, left_name, left_friend), (right, right_name, right_friend)| {
            let by_name = left_name
                .cmp(right_name)
                .then_with(|| left.login.cmp(&right.login));
            let Some(sort) = filter.sort else {
                return right_friend.cmp(left_friend).then(by_name);
            };
            let comparison = match sort.key {
                InviteSortKey::Name => by_name,
                InviteSortKey::Queue(queue) => {
                    match (
                        invite_queue_rating(left, queue),
                        invite_queue_rating(right, queue),
                    ) {
                        (None, None) => return by_name,
                        (None, Some(_)) => return Ordering::Greater,
                        (Some(_), None) => return Ordering::Less,
                        (Some(l), Some(r)) => l.cmp(&r),
                    }
                }
            };
            let ordered = if sort.descending {
                comparison.reverse()
            } else {
                comparison
            };
            ordered.then(by_name)
        },
    );

    candidates
        .into_iter()
        .map(|(player, _, _)| player)
        .collect()
}

/// Smallest maps first (by area, width, display name). Mirrors `sortMapsBySize`.
pub(super) fn sort_maps_by_size(maps: &[MatchmakerPoolMap]) -> Vec<MatchmakerPoolMap> {
    let km = |value: i32| {
        let v = f64::from(value);
        if value > 64 {
            v / 51.2
        } else {
            v
        }
    };
    let mut sorted = maps.to_vec();
    sorted.sort_by(|left, right| {
        let left_area = km(left.width) * km(left.height);
        let right_area = km(right.width) * km(right.height);
        left_area
            .total_cmp(&right_area)
            .then_with(|| km(left.width).total_cmp(&km(right.width)))
            .then_with(|| {
                left.display_name
                    .to_lowercase()
                    .cmp(&right.display_name.to_lowercase())
            })
    });
    sorted
}

pub(super) fn find_matching_bracket(
    pools: &[MatchmakerMapPool],
    player_rating: Option<i32>,
) -> Option<i32> {
    let rating = player_rating?;
    pools
        .iter()
        .find(|pool| {
            pool.min_rating.is_none_or(|min| rating >= min)
                && pool.max_rating.is_none_or(|max| rating < max)
        })
        .map(|pool| pool.id)
}

pub(super) fn bracket_title(pool: &MatchmakerMapPool) -> String {
    match (pool.min_rating, pool.max_rating) {
        (None, None) => t("lobby.mapPool.anyRating"),
        (None, Some(max)) => t_args("lobby.mapPool.ratingBelow", &[("rating", &max.to_string())]),
        (Some(min), None) => t_args("lobby.mapPool.ratingAbove", &[("rating", &min.to_string())]),
        (Some(min), Some(max)) => t_args(
            "lobby.mapPool.ratingBetween",
            &[("from", &min.to_string()), ("to", &max.to_string())],
        ),
    }
}

pub(super) fn format_map_size(width: i32, height: i32) -> String {
    let normalize = |value: i32| {
        let km = if value > 64 {
            f64::from(value) / 51.2
        } else {
            f64::from(value)
        };
        let rounded = (km * 100.0).round() / 100.0;
        if (rounded - rounded.round()).abs() < 0.005 {
            format!("{}", rounded.round() as i64)
        } else {
            format!("{rounded:.1}")
                .trim_end_matches('0')
                .trim_end_matches('.')
                .to_owned()
        }
    };
    t_args(
        "common.kilometresArea",
        &[("width", &normalize(width)), ("height", &normalize(height))],
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum OutcomeKind {
    Victory,
    Defeat,
    Draw,
    Unknown,
}

impl OutcomeKind {
    pub fn parse(raw: &str) -> Self {
        match raw.trim().to_ascii_uppercase().as_str() {
            "VICTORY" => Self::Victory,
            "DEFEAT" => Self::Defeat,
            "DRAW" | "MUTUAL_DRAW" => Self::Draw,
            _ => Self::Unknown,
        }
    }

    pub fn label(self) -> String {
        match self {
            Self::Victory => t("replays.roster.victory"),
            Self::Defeat => t("replays.roster.defeat"),
            Self::Draw => t("replays.roster.draw"),
            Self::Unknown => t("lobby.matchmaker.recent.noResult"),
        }
    }
}

pub(super) fn game_team_outcomes(teams: &[ReplayTeam]) -> Vec<OutcomeKind> {
    let seated: Vec<&ReplayTeam> = teams.iter().filter(|team| team.team >= 0).collect();
    let all_defeated = seated.len() >= 2
        && seated.iter().all(|team| {
            !team.players.is_empty()
                && team
                    .players
                    .iter()
                    .all(|player| OutcomeKind::parse(&player.outcome) == OutcomeKind::Defeat)
        });
    teams
        .iter()
        .map(|team| {
            if team.team < 0 {
                return OutcomeKind::Unknown;
            }
            if all_defeated {
                return OutcomeKind::Draw;
            }
            let kinds: Vec<OutcomeKind> = team
                .players
                .iter()
                .map(|player| OutcomeKind::parse(&player.outcome))
                .filter(|kind| *kind != OutcomeKind::Unknown)
                .collect();
            if kinds.contains(&OutcomeKind::Victory) {
                OutcomeKind::Victory
            } else if kinds.contains(&OutcomeKind::Draw) {
                OutcomeKind::Draw
            } else if kinds.contains(&OutcomeKind::Defeat) {
                OutcomeKind::Defeat
            } else {
                OutcomeKind::Unknown
            }
        })
        .collect()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct RecentGameSide {
    pub me: Option<ReplayPlayer>,
    pub outcome: OutcomeKind,
    pub mode: String,
    pub opponents: Vec<String>,
}

pub(super) fn recent_game_side(replay: &VaultReplay, player_name: &str) -> RecentGameSide {
    let own_index = replay.teams.iter().position(|team| {
        team.players
            .iter()
            .any(|player| player.name.eq_ignore_ascii_case(player_name))
    });
    let own = own_index.map(|index| &replay.teams[index]);
    let me = own.and_then(|team| {
        team.players
            .iter()
            .find(|player| player.name.eq_ignore_ascii_case(player_name))
            .cloned()
    });
    let per_team = own
        .map(|team| team.players.len())
        .or_else(|| replay.teams.first().map(|team| team.players.len()))
        .unwrap_or(0);
    let outcomes = game_team_outcomes(&replay.teams);
    let outcome = own_index
        .and_then(|index| outcomes.get(index).copied())
        .unwrap_or(OutcomeKind::Unknown);
    let opponents = replay
        .teams
        .iter()
        .enumerate()
        .filter(|(index, _)| Some(*index) != own_index)
        .flat_map(|(_, team)| team.players.iter().map(|player| player.name.clone()))
        .collect();
    RecentGameSide {
        me,
        outcome,
        mode: if per_team > 0 {
            format!("{per_team}v{per_team}")
        } else {
            String::new()
        },
        opponents,
    }
}

pub(super) fn format_signed_rating(change: i32) -> String {
    if change > 0 {
        format!("+{change}")
    } else {
        change.to_string()
    }
}

/// Compact age or calendar date for recent matchmaker games.
pub(super) fn format_age_or_date(iso: &str, now_ms: i64) -> String {
    let Some(ts_ms) = parse_rfc3339_ms(iso) else {
        return iso.get(..10).unwrap_or(iso).to_owned();
    };
    let delta_secs = ((now_ms - ts_ms) / 1000).max(0);
    if delta_secs < 60 {
        return t("common.now");
    }
    let minutes = delta_secs / 60;
    if minutes < 60 {
        return format!("{minutes}m");
    }
    let hours = minutes / 60;
    if hours < 24 {
        return format!("{hours}h");
    }
    let days = hours / 24;
    if days < 14 {
        return format!("{days}d");
    }
    crate::datetime::short_date(ts_ms.div_euclid(1_000))
}

pub(super) fn party_chat_width(stored: u32) -> f32 {
    if stored > 0 {
        stored.clamp(MIN_PARTY_CHAT_PX, MAX_PARTY_CHAT_PX) as f32
    } else {
        DEFAULT_PARTY_CHAT_WIDTH
    }
}

pub(super) fn with_party_chat_resized(width: f32, delta: f32) -> u32 {
    (width - delta)
        .round()
        .clamp(MIN_PARTY_CHAT_PX as f32, MAX_PARTY_CHAT_PX as f32) as u32
}

/// Bundled unlisted division badge, matching Java's `leagueUnlistedDivision.png`.
pub(super) fn unlisted_division_image() -> Arc<Image> {
    static ART: OnceLock<Arc<Image>> = OnceLock::new();
    ART.get_or_init(|| {
        Arc::new(Image::from_bytes(
            ImageFormat::Png,
            include_bytes!("../../../../../ui/public/images/league-unlisted-division.png").to_vec(),
        ))
    })
    .clone()
}

pub(super) fn secure_image_url(raw: &str) -> Option<String> {
    let mut url = Url::parse(raw.trim()).ok()?;
    if url.scheme() == "http" {
        url.set_scheme("https").ok()?;
    }
    (url.scheme() == "https").then(|| url.into())
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, HashMap, HashSet};

    use faf_domain::state::maps::{MatchmakerMapPool, MatchmakerPoolMap};
    use faf_domain::state::player_card::{PlayerLeaguePlacement, PlayerRatingSummary};
    use faf_domain::state::replays::{ReplayPlayer, ReplayTeam, VaultReplay};
    use faf_domain::state::{
        Game, JoinState, MatchmakerQueue, MatchmakingState, PartyMember, PartyState, Player,
        PlayerLobbyRating, PlayerProfile, RatingRange, SocialState,
    };

    use super::{
        bracket_title, filter_and_sort_invite_candidates, find_matching_bracket,
        format_clock_duration, format_map_size, invite_queue_rating, match_reach, members_in_game,
        order_faction_names, parse_rfc3339_ms, party_channel_label, party_chat_channel,
        party_chat_width, placement_for_queue, players_in_games, players_in_rating_range,
        queue_rating_graph, queue_title, rating_for_queue, recent_game_side, seconds_until,
        sort_maps_by_size, state_for_queue, toggle_faction, with_party_chat_resized, InviteFilter,
        InviteSort, InviteSortKey, OutcomeKind, QueueBoard, QueueDisplayState, RATING_GRAPH_DOMAIN,
    };

    fn sample_queue() -> MatchmakerQueue {
        MatchmakerQueue {
            queue_name: "ladder1v1".into(),
            team_size: 1,
            num_players: 3,
            queue_pop_time_seconds: 60,
            queue_pops_at: String::new(),
            boundary_80s: vec![
                RatingRange {
                    min: 800,
                    max: 1200,
                },
                RatingRange {
                    min: 1100,
                    max: 1500,
                },
                RatingRange {
                    min: 1600,
                    max: 2000,
                },
            ],
            boundary_75s: vec![
                RatingRange {
                    min: 700,
                    max: 1300,
                },
                RatingRange {
                    min: 1000,
                    max: 1600,
                },
                RatingRange {
                    min: 1500,
                    max: 2100,
                },
            ],
        }
    }

    fn sample_rating(mean: f64, deviation: f64) -> PlayerRatingSummary {
        PlayerRatingSummary {
            leaderboard_id: 1,
            technical_name: "ladder_1v1".into(),
            rating: (mean - 3.0 * deviation) as i32,
            mean,
            deviation,
            games_played: 100,
            won_games: 50,
            update_time: String::new(),
        }
    }

    #[test]
    fn rating_range_and_density_graph_match_web_rules() {
        let queue = sample_queue();
        assert_eq!(match_reach(60.0, 0.0).round() as i32, 234);
        assert_eq!(match_reach(60.0, 0.25).round() as i32, 387);
        assert_eq!(
            players_in_rating_range(&queue, Some(&sample_rating(1150.0, 60.0)), 0),
            Some(2)
        );
        assert_eq!(
            players_in_rating_range(&queue, Some(&sample_rating(1050.0, 60.0)), 0),
            Some(2)
        );
        assert_eq!(
            players_in_rating_range(&queue, Some(&sample_rating(1150.0, 60.0)), 1),
            Some(1)
        );
        assert_eq!(
            players_in_rating_range(&queue, Some(&sample_rating(1150.0, 60.0)), 5),
            Some(0)
        );
        assert_eq!(
            players_in_rating_range(&queue, Some(&sample_rating(1150.0, 201.0)), 0),
            None
        );

        let mut team = sample_queue();
        team.team_size = 2;
        team.queue_name = "tmm2v2".into();
        assert_eq!(
            players_in_rating_range(&team, Some(&sample_rating(1050.0, 60.0)), 0),
            Some(1)
        );
        assert_eq!(
            players_in_rating_range(&team, Some(&sample_rating(1050.0, 150.0)), 0),
            Some(2)
        );

        let graph = queue_rating_graph(&queue, Some(&sample_rating(1150.0, 60.0))).unwrap();
        assert_eq!(graph.points.first().unwrap().rating, RATING_GRAPH_DOMAIN.0);
        assert_eq!(graph.points.last().unwrap().rating, RATING_GRAPH_DOMAIN.1);
        assert!(graph.marker.as_ref().unwrap().rating == 1150.0);
        assert!(graph.marker.as_ref().unwrap().value > 0.5);
    }

    #[test]
    fn countdown_clamps_between_zero_and_server_delta() {
        let mut queue = sample_queue();
        queue.queue_pop_time_seconds = 90;
        queue.queue_pops_at = "2026-11-25T12:01:30Z".into();
        let target = parse_rfc3339_ms("2026-11-25T12:01:30Z").unwrap();
        assert_eq!(seconds_until(&queue, target - 45_000), 45);
        assert_eq!(seconds_until(&queue, target - 120_000), 90);
        assert_eq!(seconds_until(&queue, target + 5_000), 0);
        assert_eq!(format_clock_duration(95), "1:35");
        assert_eq!(format_clock_duration(0), "0:00");
    }

    #[test]
    fn queue_ratings_prefer_live_lobby_and_map_tmm4v4_full_share() {
        let profile = vec![PlayerRatingSummary {
            leaderboard_id: 4,
            technical_name: "tmm_4v4_full_share".into(),
            rating: 1100,
            mean: 1300.0,
            deviation: 65.0,
            games_played: 42,
            won_games: 20,
            update_time: "2026-10-01T00:00:00Z".into(),
        }];
        let live = vec![PlayerLobbyRating {
            leaderboard: "tmm_4v4_full_share".into(),
            rating: 1125,
            mean: 1320,
            deviation: 64,
            games_played: 0,
        }];
        let resolved = rating_for_queue(&profile, "tmm4v4", &live).unwrap();
        assert_eq!(resolved.rating, 1125);
        assert_eq!(resolved.games_played, 42);
        assert_eq!(resolved.won_games, 20);

        let placements = vec![PlayerLeaguePlacement {
            technical_name: "tmm_4v4_full_share".into(),
            season_number: 12,
            division: "gold".into(),
            subdivision: "II".into(),
            score: 10,
            highest_score: 20,
            games_played: 42,
            image_url: String::new(),
        }];
        assert!(placement_for_queue(&placements, "tmm4v4").is_some());
    }

    #[test]
    fn queue_display_state_and_factions_preserve_invariants() {
        let preparing = MatchmakingState::Preparing {
            queue_names: vec!["ladder1v1".into()],
        };
        assert_eq!(
            state_for_queue(&preparing, "ladder1v1"),
            QueueDisplayState::Searching
        );
        assert_eq!(
            state_for_queue(&preparing, "tmm2v2"),
            QueueDisplayState::Idle
        );
        let cancelled = MatchmakingState::Cancelled { queue_name: None };
        assert_eq!(
            state_for_queue(&cancelled, "tmm2v2"),
            QueueDisplayState::Cancelled
        );
        assert_eq!(queue_title(&sample_queue()), "1 vs 1");

        let only_uef = vec!["UEF".to_owned()];
        assert!(toggle_faction(&only_uef, "UEF").is_none());
        let with_cybran = toggle_faction(&only_uef, "Cybran").unwrap();
        assert_eq!(with_cybran, vec!["UEF", "Cybran"]);
        assert_eq!(
            order_faction_names(&[
                "Seraphim".into(),
                "Aeon".into(),
                "Cybran".into(),
                "UEF".into()
            ]),
            vec!["UEF", "Cybran", "Aeon", "Seraphim"]
        );
    }

    #[test]
    fn party_chat_channel_and_readiness_rules() {
        let mut social = SocialState::default();
        social.players.push(PlayerProfile {
            id: 2,
            login: "Stormlord".into(),
            ..Default::default()
        });
        let solo = PartyState {
            owner_id: Some(2),
            members: vec![PartyMember {
                player_id: 2,
                name: "Stormlord".into(),
                factions: vec![],
            }],
        };
        assert_eq!(party_chat_channel(&solo, &social, None), None);

        let duo = PartyState {
            owner_id: Some(2),
            members: vec![
                PartyMember {
                    player_id: 2,
                    name: "Player 2".into(),
                    factions: vec![],
                },
                PartyMember {
                    player_id: 7,
                    name: "Me".into(),
                    factions: vec![],
                },
            ],
        };
        assert_eq!(
            party_chat_channel(&duo, &social, None).as_deref(),
            Some("#Stormlord'sParty")
        );
        assert_eq!(
            party_channel_label("#Stormlord'sParty"),
            "#Stormlord's Party"
        );

        let me = Player {
            id: 7,
            name: "Me".into(),
            roles: vec![],
        };
        let mm_lobby = Game {
            id: 10,
            title: "MM".into(),
            host: "Stormlord".into(),
            players: 1,
            max_players: 2,
            map: "scmp_009".into(),
            mod_name: "faf".into(),
            average_rating: 1200,
            rating_type: "ladder_1v1".into(),
            password_protected: false,
            visibility: "public".into(),
            game_type: "matchmaker".into(),
            launched_at: None,
            hosted_at: None,
            rating_min: None,
            rating_max: None,
            enforce_rating_range: false,
            teams: BTreeMap::from([("1".into(), vec!["Stormlord".into()])]),
            sim_mods: Default::default(),
        };
        // Unlaunched matchmaker lobbies must not block searching (#443).
        assert!(players_in_games(&[mm_lobby], &[]).is_empty());
        assert_eq!(
            members_in_game(
                &[],
                &[],
                &duo,
                &social.players,
                Some(me.id),
                &me.name,
                &JoinState::InGame
            ),
            vec!["Me"]
        );
    }

    #[test]
    fn map_pool_brackets_sorting_and_recent_outcomes() {
        let pools = vec![
            MatchmakerMapPool {
                id: 1,
                name: "Low".into(),
                min_rating: None,
                max_rating: Some(1000),
                veto_tokens_per_player: 2,
                max_tokens_per_map: 1,
                minimum_maps_after_veto: 1,
                maps: vec![],
            },
            MatchmakerMapPool {
                id: 2,
                name: "High".into(),
                min_rating: Some(1000),
                max_rating: None,
                veto_tokens_per_player: 2,
                max_tokens_per_map: 1,
                minimum_maps_after_veto: 1,
                maps: vec![],
            },
        ];
        assert_eq!(find_matching_bracket(&pools, Some(1000)), Some(2));
        assert_eq!(find_matching_bracket(&pools, Some(999)), Some(1));
        assert_eq!(find_matching_bracket(&pools, None), None);
        assert!(!bracket_title(&pools[0]).is_empty());

        let maps = vec![
            MatchmakerPoolMap {
                assignment_id: 1,
                display_name: "Big".into(),
                folder_name: "big".into(),
                max_players: 8,
                width: 1024,
                height: 1024,
                thumbnail_url: String::new(),
            },
            MatchmakerPoolMap {
                assignment_id: 2,
                display_name: "Small".into(),
                folder_name: "small".into(),
                max_players: 2,
                width: 256,
                height: 256,
                thumbnail_url: String::new(),
            },
        ];
        let sorted = sort_maps_by_size(&maps);
        assert_eq!(sorted[0].display_name, "Small");
        assert!(format_map_size(512, 512).contains("10"));

        let replay = VaultReplay {
            uid: 1,
            title: "Ladder".into(),
            map: "scmp_009".into(),
            map_thumbnail_url: String::new(),
            mod_name: "faf".into(),
            start_time: "2026-11-25T10:00:00Z".into(),
            end_time: String::new(),
            replay_available: true,
            duration_seconds: Some(600),
            game_duration_seconds: Some(600),
            teams: vec![
                ReplayTeam {
                    team: 2,
                    players: vec![ReplayPlayer {
                        name: "Ada".into(),
                        avatar_url: None,
                        avatar_tooltip: None,
                        faction: Some(1),
                        rating: Some(1200),
                        rating_change: Some(7),
                        outcome: "DEFEAT".into(),
                        score: None,
                        country: None,
                        start_spot: None,
                    }],
                },
                ReplayTeam {
                    team: 3,
                    players: vec![ReplayPlayer {
                        name: "Bob".into(),
                        avatar_url: None,
                        avatar_tooltip: None,
                        faction: Some(2),
                        rating: Some(1200),
                        rating_change: Some(-7),
                        outcome: "DEFEAT".into(),
                        score: None,
                        country: None,
                        start_spot: None,
                    }],
                },
            ],
            average_rating: Some(1200),
            quality: Some(90),
            reviews_average: None,
            reviews_count: None,
            game_version: None,
            validity: "VALID".into(),
            victory_condition: String::new(),
        };
        let side = recent_game_side(&replay, "ada");
        assert_eq!(side.outcome, OutcomeKind::Draw);
        assert_eq!(side.mode, "1v1");
        assert_eq!(side.opponents, vec!["Bob"]);
    }

    #[test]
    fn invite_filtering_sorting_and_chat_width_clamping() {
        let players = vec![
            PlayerProfile {
                id: 1,
                login: "Zara".into(),
                country: "de".into(),
                clan: "BC".into(),
                ratings: vec![PlayerLobbyRating {
                    leaderboard: "ladder_1v1".into(),
                    rating: 1400,
                    mean: 1600,
                    deviation: 60,
                    games_played: 50,
                }],
                ..Default::default()
            },
            PlayerProfile {
                id: 2,
                login: "Alice".into(),
                country: "us".into(),
                clan: String::new(),
                ratings: vec![PlayerLobbyRating {
                    leaderboard: "ladder_1v1".into(),
                    rating: 1100,
                    mean: 1300,
                    deviation: 60,
                    games_played: 20,
                }],
                ..Default::default()
            },
        ];
        assert_eq!(
            invite_queue_rating(&players[0], QueueBoard::OneVOne),
            Some(1400)
        );
        let friends = HashSet::from(["zara".to_owned()]);
        let empty = HashSet::new();
        let ranges = HashMap::new();
        // Default order puts friends first.
        let ordered = filter_and_sort_invite_candidates(
            &players,
            &friends,
            &InviteFilter {
                self_id: None,
                party_member_ids: &empty,
                query: "",
                country: "*",
                clan: "*",
                rating_ranges: &ranges,
                sort: None,
            },
        );
        assert_eq!(ordered[0].login, "Zara");
        // Cycle name sort: asc -> desc -> None.
        let s1 = InviteSort::cycle(None, InviteSortKey::Name);
        assert_eq!(
            s1,
            Some(InviteSort {
                key: InviteSortKey::Name,
                descending: false
            })
        );
        let ordered_name = filter_and_sort_invite_candidates(
            &players,
            &friends,
            &InviteFilter {
                self_id: None,
                party_member_ids: &empty,
                query: "",
                country: "*",
                clan: "*",
                rating_ranges: &ranges,
                sort: s1,
            },
        );
        assert_eq!(ordered_name[0].login, "Alice");
        let s2 = InviteSort::cycle(s1, InviteSortKey::Name);
        assert_eq!(
            s2,
            Some(InviteSort {
                key: InviteSortKey::Name,
                descending: true
            })
        );
        assert_eq!(InviteSort::cycle(s2, InviteSortKey::Name), None);

        assert_eq!(party_chat_width(0), 440.0);
        assert_eq!(with_party_chat_resized(440.0, -100.0), 540);
        assert_eq!(with_party_chat_resized(440.0, 500.0), 260);
    }
}
