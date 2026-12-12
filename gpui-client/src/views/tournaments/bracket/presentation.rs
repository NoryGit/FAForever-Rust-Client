use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet};

use faf_domain::state::tourney::*;

use crate::i18n::{t, t_args};

pub(super) const BYE: &str = "BYE";

pub(super) fn phantom(entry: &TourneyMatch) -> bool {
    [entry.team1.as_deref(), entry.team2.as_deref()].contains(&Some(BYE))
}

pub(in crate::views::tournaments::event_frame::sections) fn bye(entry: &TourneyMatch) -> bool {
    entry.status == MatchStatus::Bye || phantom(entry)
}

pub(super) fn never_played(event: &Tourney, entry: &TourneyMatch) -> bool {
    !matches!(entry.status, MatchStatus::Done | MatchStatus::Bye)
        && event.early_finish.as_ref().is_some_and(|finish| {
            finish
                .unplayed
                .as_ref()
                .is_none_or(|ids| ids.contains(&entry.id))
        })
}

pub(super) fn division(event: &Tourney, entry: &TourneyMatch) -> i32 {
    if entry.division > 0 || event.divisions <= 1 {
        return entry.division;
    }
    let teams = [entry.team1.as_deref(), entry.team2.as_deref()];
    let mut divisions = teams
        .into_iter()
        .flatten()
        .filter_map(|id| event.team(id))
        .map(|team| team.division)
        .filter(|division| *division > 0);
    let first = divisions.next().unwrap_or(0);
    if divisions.all(|division| division == first) {
        first
    } else {
        0
    }
}

pub(in crate::views::tournaments::event_frame::sections) fn division_label(
    division: i32,
) -> String {
    let key = match division {
        1 => "tournaments.bracket.divisionKing",
        2 => "tournaments.bracket.divisionPrince",
        3 => "tournaments.bracket.divisionDuke",
        4 => "tournaments.bracket.divisionBaron",
        5 => "tournaments.bracket.divisionKnight",
        6 => "tournaments.bracket.divisionSquire",
        _ => {
            return t_args(
                "tournaments.bracket.divisionNumber",
                &[("number", &division.to_string())],
            )
        }
    };
    t(key)
}

pub(super) fn column_key(
    event: &Tourney,
    side: BracketSide,
    round: i32,
    deepest: i32,
) -> &'static str {
    match side {
        BracketSide::GrandFinal => "tournaments.bracket.colGrandFinal",
        BracketSide::ThirdPlace => "tournaments.bracket.colThirdPlace",
        BracketSide::Losers if round == deepest => "tournaments.bracket.colLbFinal",
        BracketSide::Losers => "tournaments.bracket.colLbRound",
        BracketSide::Winners
            if event.bracket_kind == BracketKind::Double
                && event.stage_two_plan.is_none()
                && event.playoffs.is_none() =>
        {
            if round == deepest {
                "tournaments.bracket.colWbFinal"
            } else {
                "tournaments.bracket.round"
            }
        }
        BracketSide::Winners if round == deepest => "tournaments.bracket.colFinal",
        BracketSide::Winners if round == deepest - 1 => "tournaments.bracket.colSemi",
        _ => "tournaments.bracket.round",
    }
}

pub(super) fn column_label(event: &Tourney, side: BracketSide, round: i32, deepest: i32) -> String {
    t_args(
        column_key(event, side, round, deepest),
        &[("round", &round.to_string())],
    )
}

pub(super) struct Column<'a> {
    pub side: BracketSide,
    pub round: i32,
    pub matches: Vec<&'a TourneyMatch>,
}

pub(super) fn columns<'a>(
    entries: impl IntoIterator<Item = &'a TourneyMatch>,
) -> Vec<Vec<Column<'a>>> {
    let mut groups = BTreeMap::<_, Vec<_>>::new();
    for entry in entries {
        let group = match entry.bracket {
            // A qualifying bracket is played before the playoffs, so it reads
            // above them, as the web's `groupIntoSides`.
            BracketSide::QualifierWinners => -2,
            BracketSide::QualifierLosers => -1,
            BracketSide::Winners | BracketSide::GrandFinal => 0,
            BracketSide::Losers => 1,
            BracketSide::ThirdPlace => 2,
            BracketSide::Swiss => 3,
            BracketSide::FreeForAll => 4,
            // Never drawn as a tree: the Swiss view lists them under their own tab.
            BracketSide::Decider => 5,
        };
        groups
            .entry((group, entry.bracket == BracketSide::GrandFinal, entry.round))
            .or_default()
            .push(entry);
    }
    let mut sides: Vec<Vec<Column<'a>>> = Vec::new();
    let mut previous = None;
    for ((group, _, round), mut matches) in groups {
        if previous != Some(group) {
            sides.push(Vec::new());
            previous = Some(group);
        }
        matches.sort_by_key(|entry| entry.index);
        sides.last_mut().unwrap().push(Column {
            side: matches[0].bracket,
            round,
            matches,
        });
    }
    sides
}

pub(super) fn deepest_round(event: &Tourney, columns: &[Column<'_>], has_losers: bool) -> i32 {
    let own = columns
        .iter()
        .filter(|column| column.side != BracketSide::GrandFinal)
        .map(|column| column.round)
        .max()
        .unwrap_or(1);
    let single_feeder = columns
        .first()
        .is_some_and(|column| column.side == BracketSide::Winners)
        && columns
            .iter()
            .any(|column| column.side == BracketSide::GrandFinal)
        && !has_losers
        && event.bracket_kind != BracketKind::Double
        && !event.playoffs.as_ref().is_some_and(|p| p.double)
        && !event.stage_two_plan.as_ref().is_some_and(|p| p.double);
    own + i32::from(single_feeder)
}

pub(super) fn feeds_forward(columns: &[Column<'_>]) -> bool {
    columns.windows(2).all(|pair| {
        let next: BTreeSet<_> = pair[1]
            .matches
            .iter()
            .map(|entry| entry.id.as_str())
            .collect();
        let mut links = pair[0]
            .matches
            .iter()
            .filter_map(|entry| entry.winner_to.as_ref())
            .peekable();
        links.peek().is_some() && links.all(|link| next.contains(link.match_id.as_str()))
    })
}

pub(super) fn pitches(columns: &[Column<'_>]) -> Vec<f32> {
    let linked = feeds_forward(columns);
    let first = columns.first().map_or(1, |column| column.matches.len());
    columns
        .iter()
        .map(|column| {
            if linked {
                (first as f32 / column.matches.len() as f32).max(1.)
            } else {
                1.
            }
        })
        .collect()
}

pub(super) fn preview_count(event: &Tourney) -> usize {
    let cap = if event.max_teams > 0 {
        event.max_teams as usize
    } else {
        usize::MAX
    };
    let size = if event.competition == Competition::FreeForAll {
        1
    } else {
        event.team_size.max(1) as usize
    };
    let from_teams = if event.status == TourneyStatus::Signup {
        event
            .teams
            .iter()
            .filter(|team| team.player_ids.len() >= size)
            .count()
    } else {
        event.teams.len()
    };
    let from_players = event.players.len() / size;
    let estimate = if from_teams > 0 {
        from_teams
    } else if event.max_teams > 0 {
        cap
    } else {
        from_players
    };
    let count = estimate.min(cap);
    if count >= 2 {
        count
    } else {
        from_players.min(cap)
    }
}

pub(super) fn seed_order(size: usize) -> Vec<usize> {
    let mut order = vec![1];
    while order.len() < size {
        let width = order.len() * 2;
        order = order
            .into_iter()
            .flat_map(|seed| [seed, width + 1 - seed])
            .collect();
    }
    order
}

pub(super) fn swiss_shows_bracket(event: &Tourney) -> bool {
    event
        .playoffs
        .as_ref()
        .is_some_and(|playoffs| playoffs.made || playoffs.built)
}

pub(in crate::views::tournaments::event_frame::sections) fn swiss_divisions(
    event: &Tourney,
) -> i32 {
    if event.bracket_kind == BracketKind::Swiss
        && event.competition == Competition::Team
        && event.divisions > 1
    {
        event.divisions
    } else {
        0
    }
}

pub(in crate::views::tournaments::event_frame::sections) fn division_event(
    event: &Tourney,
    name: i32,
) -> Tourney {
    let mut view = event.clone();
    view.teams.retain(|team| team.division == name);
    view.matches.retain(|entry| division(event, entry) == name);
    view.champion_team_id = if let Some(final_match) = view
        .matches
        .iter()
        .find(|entry| entry.bracket == BracketSide::GrandFinal)
    {
        (final_match.status == MatchStatus::Done)
            .then(|| final_match.winner.clone())
            .flatten()
    } else if event.status == TourneyStatus::Finished {
        view.champion_team_id = None;
        (name == 1)
            .then(|| event.champion_team_id.clone())
            .flatten()
            .or_else(|| view.standings().first().map(|row| row.team_id.clone()))
    } else {
        None
    };
    view
}

pub(super) fn clock(seconds: u64) -> String {
    format!("{}:{:02}", seconds / 60, seconds % 60)
}

pub(super) fn planned_swiss_rounds(event: &Tourney) -> i32 {
    event.swiss_cuts.rounds().unwrap_or_else(|| {
        if event.swiss_rounds > 0 {
            event.swiss_rounds
        } else {
            event
                .teams
                .len()
                .max(2)
                .next_power_of_two()
                .trailing_zeros() as i32
        }
    })
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(in crate::views::tournaments::event_frame::sections) struct Record(pub i32, pub i32);

impl std::fmt::Display for Record {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}-{}", self.0, self.1)
    }
}

pub(in crate::views::tournaments::event_frame::sections) type Records<'a> =
    BTreeMap<&'a str, Record>;

pub(super) fn bye_team(entry: &TourneyMatch) -> Option<&str> {
    [entry.team1.as_deref(), entry.team2.as_deref()]
        .into_iter()
        .flatten()
        .find(|id| *id != BYE)
}

pub(in crate::views::tournaments::event_frame::sections) fn records_before(
    matches: &[TourneyMatch],
    round: i32,
) -> Records<'_> {
    let mut records = Records::new();
    for entry in matches
        .iter()
        .filter(|entry| entry.bracket == BracketSide::Swiss && entry.round < round)
    {
        if bye(entry) {
            if let Some(team) = bye_team(entry) {
                records.entry(team).or_default().0 += 1;
            }
        } else if entry.status == MatchStatus::Done {
            if let Some(team) = entry.winner.as_deref() {
                records.entry(team).or_default().0 += 1;
            }
            if let Some(team) = entry.loser.as_deref() {
                records.entry(team).or_default().1 += 1;
            }
        }
    }
    records
}

pub(in crate::views::tournaments::event_frame::sections) fn record_of(
    records: &Records<'_>,
    id: Option<&str>,
) -> Record {
    id.and_then(|id| records.get(id))
        .copied()
        .unwrap_or_default()
}

pub(super) fn record_pair(records: &Records<'_>, entry: &TourneyMatch) -> (Record, Record) {
    (
        record_of(records, entry.team1.as_deref()),
        record_of(records, entry.team2.as_deref()),
    )
}

pub(super) fn swiss_group(records: &Records<'_>, entry: &TourneyMatch) -> Record {
    let (a, b) = record_pair(records, entry);
    Record(a.0.min(b.0), a.1.max(b.1))
}

pub(super) fn order_swiss(entries: &mut [&TourneyMatch], records: &Records<'_>) {
    entries.sort_by_key(|entry| {
        let Record(wins, losses) = swiss_group(records, entry);
        (bye(entry), Reverse(wins), losses, entry.index)
    });
}

pub(super) fn opening_pairs(event: &Tourney) -> Vec<(String, String)> {
    let mut teams: Vec<_> = event.teams.iter().collect();
    teams.sort_by_key(|team| if team.seed == 0 { 999 } else { team.seed });
    let mut current: Vec<_> = event
        .matches
        .iter()
        .filter(|entry| entry.bracket == BracketSide::Swiss && entry.round == 1)
        .collect();
    current.sort_by_key(|entry| entry.index);
    if !current.is_empty() {
        return current
            .into_iter()
            .filter(|entry| !bye(entry))
            .filter_map(|entry| Some((entry.team1.clone()?, entry.team2.clone()?)))
            .collect();
    }
    let planned = &event.planned_round_one;
    let held: BTreeSet<_> = planned
        .iter()
        .flat_map(|(a, b)| [a.as_str(), b.as_str()])
        .collect();
    if planned.len() == teams.len() / 2
        && held.len() == planned.len() * 2
        && held.iter().all(|id| event.team(id).is_some())
    {
        return planned.clone();
    }
    teams
        .as_chunks::<2>()
        .0
        .iter()
        .map(|[a, b]| (a.id.clone(), b.id.clone()))
        .collect()
}

pub(super) fn pairing_problems<'a>(
    event: &'a Tourney,
    pairs: &'a [(String, String)],
) -> (Vec<&'a str>, Vec<&'a str>) {
    let mut counts = BTreeMap::new();
    for id in pairs.iter().flat_map(|(a, b)| [a.as_str(), b.as_str()]) {
        *counts.entry(id).or_insert(0) += 1;
    }
    let twice = counts
        .iter()
        .filter_map(|(&id, &n)| (n > 1).then_some(id))
        .collect();
    let mut missing: Vec<_> = event
        .teams
        .iter()
        .map(|team| team.id.as_str())
        .filter(|id| !counts.contains_key(id))
        .collect();
    if event.teams.len() % 2 == 1 && missing.len() == 1 {
        missing.clear();
    }
    (twice, missing)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum PoolSource {
    Match,
    Round,
    Semis,
    Default,
}

pub(super) fn round_pool<'a>(
    event: &'a Tourney,
    side: BracketSide,
    round: i32,
    match_id: Option<&str>,
) -> Option<(&'a MapPool, PoolSource)> {
    match_id
        .and_then(|id| event.pool_for_round(&format!("match:{id}")))
        .map(|pool| (pool, PoolSource::Match))
        .or_else(|| {
            event
                .pool_for_round(&format!("{}:{round}", side.as_wire()))
                .map(|pool| (pool, PoolSource::Round))
        })
        .or_else(|| {
            (side == BracketSide::ThirdPlace)
                .then(|| event.pool_for_round(&format!("wb:{}", round - 1)))
                .flatten()
                .map(|pool| (pool, PoolSource::Semis))
        })
        .or_else(|| {
            // Deciders without a pool of their own play the last Swiss round's,
            // as the website does (its `swissLastRoundKey`).
            (side == BracketSide::Decider)
                .then(|| {
                    event
                        .matches
                        .iter()
                        .filter(|entry| entry.bracket == BracketSide::Swiss)
                        .map(|entry| entry.round)
                        .max()
                })
                .flatten()
                .filter(|last| *last > 0)
                .and_then(|last| event.pool_for_round(&format!("sw:{last}")))
                .map(|pool| (pool, PoolSource::Round))
        })
        .or_else(|| {
            event
                .map_pools
                .first()
                .map(|pool| (pool, PoolSource::Default))
        })
}
