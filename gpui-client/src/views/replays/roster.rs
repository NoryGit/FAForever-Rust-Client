use crate::menu::AccessibleMenu;
use faf_domain::state::replays::{LocalReplayPlayer, ReplayPlayer};

use crate::theme::Tokens;

use super::{rows::ReplayItem, *};

#[derive(Default)]
pub(super) struct Member {
    name: String,
    alias: Option<String>,
    faction: Option<i32>,
    country: Option<String>,
    avatar_url: Option<String>,
    avatar_tooltip: Option<String>,
    /// Whether the row keeps an avatar slot, set per side when it renders.
    avatar_slot: bool,
    rating: Option<i32>,
    rating_change: Option<i32>,
    outcome: String,
    start_spot: Option<i32>,
    ai: bool,
}

pub(super) struct Team {
    id: i32,
    members: Vec<Member>,
}

impl From<&ReplayPlayer> for Member {
    fn from(player: &ReplayPlayer) -> Self {
        Self {
            name: player.name.clone(),
            faction: player.faction,
            rating: player.rating,
            rating_change: player.rating_change,
            country: player.country.clone(),
            avatar_url: player.avatar_url.clone(),
            avatar_tooltip: player.avatar_tooltip.clone(),
            outcome: player.outcome.clone(),
            start_spot: player.start_spot,
            ..Self::default()
        }
    }
}

impl From<&LocalReplayPlayer> for Member {
    fn from(player: &LocalReplayPlayer) -> Self {
        Self {
            name: player.name.clone(),
            faction: player.faction,
            rating: player.rating,
            start_spot: player.start_spot,
            ai: player.ai,
            country: player.country.clone(),
            ..Self::default()
        }
    }
}

fn number(team: &str) -> i32 {
    team.parse()
        .unwrap_or(if live::observer(team) { -1 } else { 0 })
}

fn vault_lineup(replay: &VaultReplay) -> Vec<Team> {
    replay
        .teams
        .iter()
        .map(|team| Team {
            id: team.team,
            members: team.players.iter().map(Member::from).collect(),
        })
        .collect()
}

pub(super) fn lineup(
    item: &ReplayItem,
    online: Option<&VaultReplay>,
    local: Option<&LocalReplay>,
) -> Vec<Team> {
    let mut teams = match item {
        ReplayItem::Online(replay) => {
            let mut teams = vault_lineup(replay);
            merge_local(&mut teams, local);
            teams
        }
        ReplayItem::Local(replay) => {
            let mut teams = online.map(vault_lineup).unwrap_or_default();
            merge_local(&mut teams, Some(replay));
            teams
        }
        ReplayItem::Live(game) => {
            let mut teams = online.map(vault_lineup).unwrap_or_default();
            let mut known: HashSet<_> = teams
                .iter()
                .flat_map(|team| &team.members)
                .map(|member| member.name.to_lowercase())
                .collect();
            for (id, names) in &game.teams {
                let id = number(id);
                let members = names
                    .iter()
                    .filter(|name| known.insert(name.to_lowercase()))
                    .map(|name| Member {
                        name: name.clone(),
                        ..Member::default()
                    })
                    .collect::<Vec<_>>();
                if let Some(team) = teams.iter_mut().find(|team| team.id == id) {
                    team.members.extend(members);
                } else {
                    teams.push(Team { id, members });
                }
            }
            teams
        }
    };
    teams.retain(|team| !team.members.is_empty());
    teams.sort_by_key(|team| (team.id < 0, team.id));
    teams
}

fn merge_local(teams: &mut Vec<Team>, local: Option<&LocalReplay>) {
    let Some(local) = local else {
        return;
    };
    if teams.is_empty() {
        teams.extend(local.teams.iter().map(|team| Team {
            id: number(&team.team),
            members: team.players.iter().map(Member::from).collect(),
        }));
        return;
    }

    let same_name = |left: &str, right: &str| left.to_lowercase() == right.to_lowercase();
    let mut assigned = HashSet::new();
    for (index, local_team) in local.teams.iter().enumerate() {
        let team_id = number(&local_team.team);
        let target = teams
            .iter()
            .enumerate()
            .filter(|(index, _)| !assigned.contains(index))
            .filter(|(_, team)| (team.id < 0) == (team_id < 0))
            .map(|(index, team)| {
                let overlap = team
                    .members
                    .iter()
                    .filter(|member| {
                        local_team
                            .players
                            .iter()
                            .any(|player| !player.ai && same_name(&member.name, &player.name))
                    })
                    .count();
                (index, overlap)
            })
            .filter(|(_, overlap)| *overlap > 0)
            .max_by_key(|(_, overlap)| *overlap)
            .map(|(index, _)| index)
            .or_else(|| {
                teams
                    .iter()
                    .enumerate()
                    .position(|(index, team)| team.id == team_id && !assigned.contains(&index))
            })
            .or_else(|| {
                (teams.len() == local.teams.len()
                    && !assigned.contains(&index)
                    && (teams[index].id < 0) == (team_id < 0))
                    .then_some(index)
            });
        let Some(target) = target else {
            let members = local_team
                .players
                .iter()
                .filter(|player| player.ai)
                .map(Member::from)
                .collect();
            teams.push(Team {
                id: team_id,
                members,
            });
            assigned.insert(teams.len() - 1);
            continue;
        };
        assigned.insert(target);
        let team = &mut teams[target];
        let mut matched = vec![None; team.members.len()];
        let mut used = HashSet::new();
        for strategy in 0..4 {
            for (member, matched) in team.members.iter().zip(&mut matched) {
                if matched.is_some() {
                    continue;
                }
                *matched = local_team
                    .players
                    .iter()
                    .enumerate()
                    .find_map(|(index, player)| {
                        (!player.ai
                            && !used.contains(&index)
                            && match strategy {
                                0 => same_name(&member.name, &player.name),
                                1 => {
                                    member.start_spot.is_some()
                                        && member.start_spot == player.start_spot
                                }
                                2 => member.rating.is_some() && member.rating == player.rating,
                                _ => true,
                            })
                        .then_some(index)
                    });
                used.extend(*matched);
            }
        }
        for (member, found) in team.members.iter_mut().zip(matched) {
            if let Some(player) = found.map(|index| &local_team.players[index]) {
                if !same_name(&member.name, &player.name) {
                    member.alias = Some(player.name.clone());
                }
                member.rating = member.rating.or(player.rating);
                member.faction = member.faction.or(player.faction);
                if let Some(country) = player
                    .country
                    .as_ref()
                    .filter(|country| !country.is_empty())
                {
                    member.country = Some(country.clone());
                }
                member.start_spot = member.start_spot.or(player.start_spot);
            }
        }
        team.members.extend(
            local_team
                .players
                .iter()
                .filter(|player| player.ai)
                .map(Member::from),
        );
    }
}

/// How one side's game ended, as `ui/src/shared/gameOutcome.ts` reads it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Outcome {
    Victory,
    Defeat,
    Draw,
    Unknown,
}

fn parse_outcome(outcome: &str) -> Outcome {
    match outcome.to_ascii_uppercase().as_str() {
        "WIN" | "VICTORY" => Outcome::Victory,
        "LOSS" | "DEFEAT" => Outcome::Defeat,
        "DRAW" | "MUTUAL_DRAW" => Outcome::Draw,
        _ => Outcome::Unknown,
    }
}

/// One team's result: a victory anywhere in the team wins, then a draw, then
/// a defeat (`teamOutcome`). The server stores an outcome per army, so a
/// team-mate who died in a won game is still recorded as a defeat.
fn team_outcome(members: &[Member]) -> Outcome {
    let kinds: Vec<Outcome> = members
        .iter()
        .map(|member| parse_outcome(&member.outcome))
        .collect();
    [Outcome::Victory, Outcome::Draw, Outcome::Defeat]
        .into_iter()
        .find(|kind| kinds.contains(kind))
        .unwrap_or(Outcome::Unknown)
}

/// Every team's result in order, observers unknown (`gameTeamOutcomes`).
/// When every seated player of two or more teams is recorded as defeated the
/// game was a draw: that is how the server stores one.
pub(super) fn team_outcomes(teams: &[Team]) -> Vec<Outcome> {
    let seated: Vec<&Team> = teams.iter().filter(|team| team.id >= 0).collect();
    let all_defeated = seated.len() >= 2
        && seated.iter().all(|team| {
            !team.members.is_empty()
                && team
                    .members
                    .iter()
                    .all(|member| parse_outcome(&member.outcome) == Outcome::Defeat)
        });
    teams
        .iter()
        .map(|team| match team.id {
            id if id < 0 => Outcome::Unknown,
            _ if all_defeated => Outcome::Draw,
            _ => team_outcome(&team.members),
        })
        .collect()
}

/// A side's name in a roster: observers, the players of a game with one
/// side, or the team by its number.
fn team_label(id: i32, playing: usize) -> String {
    if id < 0 {
        t("replays.roster.observers")
    } else if playing == 1 {
        t(if id == 1 {
            "replays.roster.freeForAll"
        } else {
            "replays.roster.players"
        })
    } else if id > 1 {
        t_args("replays.live.team", &[("team", &(id - 1).to_string())])
    } else {
        t("replays.roster.unassigned")
    }
}

/// The winner for a list row with results shown (`replayWinner`): the
/// winning players of a game with one side, else the winning teams, else
/// "Draw".
pub(super) fn winner_summary(replay: &VaultReplay) -> Option<String> {
    winner_of(vault_lineup(replay))
}

fn winner_of(teams: Vec<Team>) -> Option<String> {
    let teams: Vec<Team> = teams.into_iter().filter(|team| team.id >= 0).collect();
    let winner = |names: Vec<String>| {
        (!names.is_empty())
            .then(|| t_args("replays.vault.winner", &[("winner", &names.join(", "))]))
    };
    if let [team] = teams.as_slice() {
        let names = team
            .members
            .iter()
            .filter(|member| parse_outcome(&member.outcome) == Outcome::Victory)
            .map(|member| member.name.clone())
            .collect();
        if let Some(line) = winner(names) {
            return Some(line);
        }
    }
    let outcomes = team_outcomes(&teams);
    if teams.len() > 1 {
        let names = teams
            .iter()
            .zip(&outcomes)
            .filter(|(_, outcome)| **outcome == Outcome::Victory)
            .map(|(team, _)| team_label(team.id, teams.len()))
            .collect();
        if let Some(line) = winner(names) {
            return Some(line);
        }
    }
    outcomes
        .contains(&Outcome::Draw)
        .then(|| t("replays.roster.draw"))
}

/// Who won, when results are shown: the winning players by name, as
/// `ReplayRoster.tsx`'s summary.
fn winner_line(teams: &[Team]) -> Option<String> {
    let winners: Vec<&str> = teams
        .iter()
        .filter(|team| team.id >= 0)
        .flat_map(|team| &team.members)
        .filter(|member| {
            matches!(
                member.outcome.to_ascii_uppercase().as_str(),
                "WIN" | "VICTORY"
            )
        })
        .map(|member| member.name.as_str())
        .collect();
    (!winners.is_empty())
        .then(|| t_args("replays.vault.winner", &[("winner", &winners.join(", "))]))
}

/// A short muted value with its meaning on hover.
fn labelled(id: SharedString, value: String, label: String, colors: &Tokens) -> Stateful<Div> {
    div()
        .id(id)
        .flex_none()
        .text_color(colors.muted)
        .tooltip(move |window, cx| {
            gpui_kit::component::tooltip::Tooltip::new(label.clone()).build(window, cx)
        })
        .child(value)
}

pub(super) fn counts(teams: &[Team]) -> (usize, usize) {
    teams
        .iter()
        .filter(|team| team.id >= 0)
        .fold((0, 0), |(groups, players), team| {
            (groups + 1, players + team.members.len())
        })
}

#[derive(Clone)]
pub(super) struct PlayerActions {
    pub core: Entity<Core>,
    pub replay_id: Option<i32>,
    pub close_replay: bool,
}

impl PlayerActions {
    fn menu(&self, key: &str, name: String, alias: Option<&str>, detail: bool) -> impl IntoElement {
        use gpui_kit::component::menu::PopupMenuItem;
        let profile_core = self.core.clone();
        let report_core = self.core.clone();
        let replay_id = self.replay_id;
        let close_replay = self.close_replay;
        let mut label = t_args("replays.roster.playerActions", &[("name", &name)]);
        if let Some(alias) = alias.filter(|alias| !alias.eq_ignore_ascii_case(&name)) {
            label.push_str(" · ");
            label.push_str(&t_args("replays.roster.playedAs", &[("name", alias)]));
        }
        crate::controls::button(SharedString::from(format!("replay-player-actions-{key}")))
            .small()
            .ghost()
            .min_w_0()
            .max_w_full()
            .overflow_hidden()
            .when(detail, |button| button.dropdown_caret(true))
            .when(!detail, |button| button.px_0().h(px(20.)))
            .child(div().min_w_0().truncate().child(name.clone()))
            .font_weight(FontWeight::NORMAL)
            .accessibility_label(label.clone())
            .tooltip(label)
            .accessible_menu(move |menu, _, _| {
                let profile_core = profile_core.clone();
                let report_core = report_core.clone();
                let profile_name = name.clone();
                let report_name = name.clone();
                menu.item(PopupMenuItem::new(t("lobby.browser.openProfile")).on_click(
                    move |_, window, cx| {
                        crate::views::leaderboard::player_card::open(
                            &profile_core,
                            None,
                            profile_name.clone(),
                            None,
                            window,
                            cx,
                        );
                    },
                ))
                .separator()
                .item(PopupMenuItem::new(t("chat.menu.reportPlayer")).on_click(
                    move |_, window, cx| {
                        if close_replay {
                            window.close_dialog(cx);
                        }
                        crate::reporting::open_report_by_login(
                            &report_core,
                            report_name.clone(),
                            replay_id,
                            cx,
                        );
                    },
                ))
            })
    }
}

pub(super) fn render(
    mut teams: Vec<Team>,
    detail: bool,
    results: bool,
    actions: Option<PlayerActions>,
    core: &Core,
    cx: &App,
) -> Div {
    core.read(|state| {
        let show_flags = state.settings.appearance.replay_flags;
        for player in teams.iter_mut().flat_map(|team| &mut team.members) {
            if !show_flags {
                player.country = None;
            }
            if player.ai || (!show_flags && !detail) {
                continue;
            }
            let needs_country = show_flags && player.country.as_deref().is_none_or(str::is_empty);
            let needs_avatar = detail && player.avatar_tooltip.as_deref().is_none_or(str::is_empty);
            if !(needs_country || needs_avatar) {
                continue;
            }
            if let Some(profile) = state.social.player(&player.name) {
                if needs_country && !profile.country.is_empty() {
                    player.country = Some(profile.country.clone());
                }
                if needs_avatar && !profile.avatar_url.is_empty() {
                    if player.avatar_url.as_deref().is_none_or(str::is_empty) {
                        player.avatar_url = Some(profile.avatar_url.clone());
                        player.avatar_tooltip = Some(profile.avatar_tooltip.clone());
                    } else if player.avatar_url.as_deref() == Some(profile.avatar_url.as_str()) {
                        player.avatar_tooltip = Some(profile.avatar_tooltip.clone());
                    }
                }
            }
        }
    });
    let colors = tokens(cx).clone();
    let playing = teams.iter().filter(|team| team.id >= 0).count();
    let winner = (results && detail).then(|| winner_line(&teams)).flatten();
    let outcomes = if results {
        team_outcomes(&teams)
    } else {
        vec![Outcome::Unknown; teams.len()]
    };
    let grid = div()
        .flex()
        .flex_wrap()
        .items_start()
        .gap(colors.space(2))
        .children(teams.into_iter().zip(outcomes).map(|(team, outcome)| {
            let observer = team.id < 0;
            let label = team_label(team.id, playing);
            // With results shown each side is a panel tinted by its outcome
            // (`.replay-card-teams[data-results]`, `.replay-detail-team`);
            // a draw or an unrecorded result stays neutral. A game with one
            // side tints each winner's row instead, since the panel would
            // take the winner's colour.
            let sole = playing == 1;
            let tint = (results && !observer && !sole)
                .then_some(outcome)
                .and_then(|outcome| match outcome {
                    Outcome::Victory => Some(colors.ok),
                    Outcome::Defeat => Some(colors.error),
                    _ => None,
                });
            let per_player = results && !observer && sole;
            // A side where anyone shows an avatar keeps the slot on every
            // row, so the names line up; a side without any drops it
            // (`.replay-detail-team:not(:has(.replay-player-avatar > img))`).
            let shows_avatar = |member: &Member| {
                member
                    .avatar_url
                    .as_deref()
                    .is_some_and(|url| !url.is_empty())
            };
            let avatar_slot = detail && team.members.iter().any(shows_avatar);
            let combined = (detail && !observer && playing > 1)
                .then(|| {
                    team.members
                        .iter()
                        .filter_map(|member| member.rating)
                        .reduce(i32::saturating_add)
                })
                .flatten()
                .map(|rating| {
                    t_args(
                        "lobby.browser.teamRating",
                        &[("rating", &rating.to_string())],
                    )
                });
            let count = (detail || playing > 1).then(|| {
                crate::i18n::t_count(
                    if observer {
                        "replays.roster.observerCount"
                    } else {
                        "replays.detail.playerCount"
                    },
                    team.members.len() as i64,
                )
            });
            let team_id = team.id;
            div()
                .flex_1()
                .min_w(px(if detail { 165. } else { 130. }))
                .flex()
                .flex_col()
                .gap(colors.space(1))
                .rounded(colors.radius("sm"))
                .when(detail || (results && !observer), |panel| {
                    panel
                        .px(colors.space(2))
                        .py(colors.space(1))
                        .border_1()
                        .border_color(colors.border)
                        .bg(colors.surface_raised)
                })
                .when_some(tint, |panel, tint| {
                    panel
                        .border_color(tint.opacity(0.4))
                        .bg(colors.surface_raised.blend(tint.opacity(0.04)))
                })
                .child(
                    div()
                        .flex()
                        .justify_between()
                        .gap(colors.space(2))
                        .when(!detail, |header| {
                            header
                                .pb(px(4.))
                                .mb(px(2.))
                                .border_b_1()
                                .border_color(colors.border)
                        })
                        .child(
                            div()
                                .flex()
                                .items_baseline()
                                .gap(colors.space(1))
                                .min_w_0()
                                .child(
                                    div()
                                        .text_size(if detail { px(12.) } else { px(11.) })
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .when(!detail, |title| title.text_color(colors.muted))
                                        .child(if detail { label } else { label.to_uppercase() }),
                                )
                                .children(count.map(|count| {
                                    div()
                                        .text_size(if detail { px(12.) } else { px(11.) })
                                        .text_color(colors.muted)
                                        .child(count)
                                })),
                        )
                        .children(combined.map(|rating| {
                            labelled(
                                SharedString::from(format!("team-rating-{team_id}")),
                                rating,
                                t("replays.roster.combinedRating"),
                                &colors,
                            )
                            .text_size(px(12.))
                        })),
                )
                .children(
                    team.members
                        .into_iter()
                        .enumerate()
                        .map(|(ix, mut member)| {
                            let key = format!("{team_id}-{ix}");
                            let won =
                                per_player && parse_outcome(&member.outcome) == Outcome::Victory;
                            member.avatar_slot = avatar_slot;
                            render_member(
                                member,
                                &key,
                                observer,
                                detail,
                                results,
                                actions.as_ref(),
                                cx,
                            )
                            .when(won, |row| {
                                row.mx(px(-4.))
                                    .px(px(4.))
                                    .rounded(colors.radius("sm"))
                                    .bg(colors.ok.opacity(0.12))
                            })
                        }),
                )
        }));
    div()
        .flex()
        .flex_col()
        .gap(colors.space(2))
        .children(winner.map(|line| {
            div()
                .text_size(px(12.))
                .font_weight(FontWeight::SEMIBOLD)
                .child(line)
        }))
        .child(grid)
}

fn render_member(
    member: Member,
    key: &str,
    observer: bool,
    detail: bool,
    results: bool,
    actions: Option<&PlayerActions>,
    cx: &App,
) -> Div {
    let colors = tokens(cx).clone();
    let faction = member
        .faction
        .filter(|_| !observer)
        .and_then(|id| super::analysis::icons::faction_icon(id, px(16.), cx));
    // Each value names itself on hover, as the web roster's titles do.
    let mut stats: Vec<Stateful<Div>> = Vec::new();
    if let Some(rating) = member.rating {
        stats.push(labelled(
            SharedString::from(format!("player-rating-{key}")),
            rating.to_string(),
            t("replays.roster.rating"),
            &colors,
        ));
    }
    if detail && !observer {
        if let Some(slot) = member.start_spot.filter(|slot| *slot > 0) {
            stats.push(labelled(
                SharedString::from(format!("player-slot-{key}")),
                t_args("replays.roster.slot", &[("slot", &slot.to_string())]),
                t("replays.roster.slotHint"),
                &colors,
            ));
        }
    }
    if results && !observer {
        // A card says the result with its tint alone (`ReplayCardRoster`);
        // the detail also names it per player.
        if detail {
            let outcome = match parse_outcome(&member.outcome) {
                Outcome::Victory => "replays.roster.victory",
                Outcome::Defeat => "replays.roster.defeat",
                Outcome::Draw => "replays.roster.draw",
                Outcome::Unknown => "replays.roster.unknownResult",
            };
            stats.push(
                div()
                    .id(SharedString::from(format!("player-outcome-{key}")))
                    .flex_none()
                    .text_color(colors.muted)
                    .child(t(outcome)),
            );
        }
        if let Some(change) = member.rating_change {
            // Gains and losses in the status text colours
            // (`.replay-player-rating-change.positive` and `.negative`).
            let tone = match change.signum() {
                1 => colors.color("ok-text"),
                -1 => colors.color("error-text"),
                _ => colors.muted,
            };
            stats.push(
                labelled(
                    SharedString::from(format!("player-change-{key}")),
                    if change == 0 {
                        "0".into()
                    } else {
                        format!("{change:+}")
                    },
                    t("replays.roster.ratingChange"),
                    &colors,
                )
                .text_color(tone)
                .font_weight(FontWeight::SEMIBOLD),
            );
        }
    }
    let alias = member.alias.as_deref();
    let alias_label = alias
        .filter(|_| detail)
        .map(|alias| t_args("replays.roster.playedAs", &[("name", alias)]));
    // An empty slot when this player has none (`.replay-player-avatar`).
    let avatar = member.avatar_slot.then(|| {
        let url = member.avatar_url.filter(|url| !url.is_empty());
        let tooltip = member.avatar_tooltip.filter(|tooltip| !tooltip.is_empty());
        div()
            .id(SharedString::from(format!("replay-avatar-{key}")))
            .flex_none()
            .w(px(36.))
            .h(px(18.))
            .rounded(colors.radius("sm"))
            .overflow_hidden()
            .when_some(url.as_ref().and(tooltip), |slot, tooltip| {
                slot.tooltip(move |window, cx| {
                    gpui_kit::component::tooltip::Tooltip::new(tooltip.clone()).build(window, cx)
                })
            })
            .children(url.map(|url| crate::avatar::avatar(url, 36., 18.)))
    });
    div()
        .flex()
        .min_w_0()
        .min_h(px(22.))
        .items_center()
        .gap(px(6.))
        .text_size(px(13.))
        .children(avatar)
        .when(observer, |row| {
            let label = t("replays.roster.observer");
            row.child(
                div()
                    .id(SharedString::from(format!("player-observer-{key}")))
                    .role(Role::Image)
                    .aria_label(label.clone())
                    .flex_none()
                    .text_color(colors.muted)
                    .tooltip(move |window, cx| {
                        gpui_kit::component::tooltip::Tooltip::new(label.clone()).build(window, cx)
                    })
                    .child(crate::theme::icon("eye").size(px(13.))),
            )
        })
        .children(faction.map(|icon| div().flex_none().child(icon)))
        .children(member.country.and_then(|country| {
            let flag = crate::flags::flag(&country)?;
            let label = crate::countries::country_label(&country);
            Some(
                div()
                    .id(SharedString::from(format!("replay-country-{key}")))
                    .role(Role::Image)
                    .aria_label(label.clone())
                    .flex_none()
                    .tooltip(move |window, cx| {
                        gpui_kit::component::tooltip::Tooltip::new(label.clone()).build(window, cx)
                    })
                    .child(img(flag).size(px(16.)).object_fit(ObjectFit::Contain)),
            )
        }))
        .child(
            div()
                .min_w_0()
                .flex_1()
                .flex()
                .gap(colors.space(1))
                .child(
                    if let Some(actions) =
                        actions.filter(|_| !member.ai && !member.name.trim().is_empty())
                    {
                        // The menu wraps the button in an element of its own
                        // that never shrinks below the whole name, so a long
                        // name ran over the rating beside it. A block that may
                        // shrink hands its width down, and the button cuts
                        // the name with an ellipsis.
                        div()
                            .min_w_0()
                            .overflow_hidden()
                            .child(actions.menu(key, member.name, alias, detail))
                            .into_any_element()
                    } else {
                        div()
                            .min_w_0()
                            .truncate()
                            .when(member.ai, |node| node.text_color(colors.muted))
                            .child(member.name)
                            .into_any_element()
                    },
                )
                .children(alias_label.map(|alias| {
                    div()
                        .flex_none()
                        .text_color(colors.muted)
                        .child(format!("({alias})"))
                })),
        )
        .children(stats)
}

#[cfg(test)]
mod tests {
    use faf_domain::state::replays::LocalReplayTeam;

    use super::{merge_local, team_outcomes, winner_of, Member, Outcome, Team};
    use crate::i18n::{t, t_args};

    fn side(id: i32, players: &[(&str, &str)]) -> Team {
        Team {
            id,
            members: players
                .iter()
                .map(|(name, outcome)| Member {
                    name: (*name).into(),
                    outcome: (*outcome).into(),
                    ..Member::default()
                })
                .collect(),
        }
    }

    #[test]
    fn a_team_wins_when_any_member_won_and_observers_have_no_result() {
        let teams = vec![
            side(2, &[("A", "VICTORY"), ("B", "DEFEAT")]),
            side(3, &[("C", "DEFEAT"), ("D", "DEFEAT")]),
            side(-1, &[("Watcher", "")]),
        ];
        assert_eq!(
            team_outcomes(&teams),
            [Outcome::Victory, Outcome::Defeat, Outcome::Unknown]
        );
        let team = t_args("replays.live.team", &[("team", "1")]);
        assert_eq!(
            winner_of(teams),
            Some(t_args("replays.vault.winner", &[("winner", &team)]))
        );
    }

    #[test]
    fn everyone_defeated_on_two_sides_is_a_draw_but_an_unknown_result_is_not() {
        let drawn = vec![side(2, &[("A", "DEFEAT")]), side(3, &[("B", "DEFEAT")])];
        assert_eq!(team_outcomes(&drawn), [Outcome::Draw, Outcome::Draw]);
        assert_eq!(winner_of(drawn), Some(t("replays.roster.draw")));
        let unrated = vec![side(2, &[("A", "DEFEAT")]), side(3, &[("B", "")])];
        assert_eq!(team_outcomes(&unrated), [Outcome::Defeat, Outcome::Unknown]);
        assert_eq!(winner_of(unrated), None);
    }

    #[test]
    fn a_free_for_all_names_its_winning_players() {
        let teams = vec![side(
            1,
            &[("A", "DEFEAT"), ("B", "VICTORY"), ("C", "DEFEAT")],
        )];
        assert_eq!(
            winner_of(teams),
            Some(t_args("replays.vault.winner", &[("winner", "B")]))
        );
    }
    use faf_domain::state::replays::{LocalReplay, LocalReplayPlayer, LocalReplayStatus};

    #[test]
    fn replay_roster_enriches_renamed_players_and_keeps_local_ai() {
        let local = LocalReplay {
            path: "test.fafreplay".into(),
            file_name: "test.fafreplay".into(),
            uid: Some(42),
            map: String::new(),
            mod_name: "faf".into(),
            title: String::new(),
            recorder: String::new(),
            start_time: None,
            duration_seconds: None,
            modified_time: 1,
            file_size_bytes: 100,
            num_players: 2,
            average_rating: None,
            sim_mods: Vec::new(),
            status: LocalReplayStatus::Complete,
            watchable: true,
            game_version: None,
            teams: vec![LocalReplayTeam {
                team: "3".into(),
                players: vec![
                    LocalReplayPlayer {
                        name: "OldName".into(),
                        faction: Some(3),
                        rating: Some(1500),
                        ai: false,
                        country: Some("de".into()),
                        start_spot: Some(5),
                    },
                    LocalReplayPlayer {
                        name: "AI".into(),
                        faction: Some(1),
                        rating: None,
                        ai: true,
                        country: None,
                        start_spot: Some(6),
                    },
                ],
            }],
        };
        let mut teams = vec![Team {
            id: 2,
            members: vec![Member {
                name: "NewName".into(),
                rating: Some(1500),
                ..Member::default()
            }],
        }];
        merge_local(&mut teams, Some(&local));
        assert_eq!(teams[0].members.len(), 2);
        let human = &teams[0].members[0];
        assert_eq!(human.name, "NewName");
        assert_eq!(human.alias.as_deref(), Some("OldName"));
        assert_eq!(human.faction, Some(3));
        assert_eq!(human.start_spot, Some(5));
        assert_eq!(human.country.as_deref(), Some("de"));
        assert!(teams[0].members[1].ai);
    }
}
