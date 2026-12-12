use crate::checkbox::CheckboxText;
use faf_domain::state::tourney::{
    BracketSide, MatchReport, MatchStatus, MatchVeto, PoolAction, TourneyAdmin, TourneyFaction,
    TourneyMatch, TourneyStatus, VetoChoice,
};
use faf_domain::state::{HostGameConfig, LobbyCommand, NavCommand, PlayMode, ReplayCommand, Tab};
use gpui_kit::component::button::ButtonVariants;
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{Selectable, Sizable, WindowExt};

use super::super::turn;
use super::*;
use crate::core::{Slice, StateChanged};
use crate::i18n::{t_args, t_count};
use crate::theme::tokens;

pub(super) fn render(event: &Tourney, d: &DetailContext<'_>) -> Div {
    let colors = d.colors;
    let mut rows = event
        .matches
        .iter()
        .filter(|m| {
            m.bracket != BracketSide::FreeForAll
                && m.status != MatchStatus::Bye
                && m.team1.as_deref() != Some("BYE")
                && m.team2.as_deref() != Some("BYE")
        })
        .collect::<Vec<_>>();
    if rows.is_empty() {
        return muted(t("tournaments.matches.none"), colors);
    }
    rows.sort_by_key(|m| (m.round, m.bracket.as_wire(), m.index));
    let mine = event.viewer.member_team_id.as_deref();
    let own = rows
        .iter()
        .copied()
        .filter(|m| {
            mine.is_some_and(|id| {
                m.opponent_of(id).is_some()
                    || [m.team1.as_deref(), m.team2.as_deref()].contains(&Some(id))
            })
        })
        .collect::<Vec<_>>();
    let mut pending = Vec::new();
    let mut waiting = Vec::new();
    let mut done = Vec::new();
    for m in rows {
        if m.status == MatchStatus::Done {
            done.push(m);
        } else if m.team1.is_some() && m.team2.is_some() {
            pending.push(m);
        } else {
            waiting.push(m);
        }
    }
    done.sort_by_key(|m| (std::cmp::Reverse(m.round), m.bracket.as_wire(), m.index));
    stack(colors).gap(colors.space(4)).children(
        [
            ("tournaments.matches.mine", own, None),
            (
                "tournaments.matches.upcoming",
                pending,
                Some("tournaments.matches.upcomingEmpty"),
            ),
            ("tournaments.matches.undecided", waiting, None),
            (
                "tournaments.matches.finished",
                done,
                Some("tournaments.matches.finishedEmpty"),
            ),
        ]
        .into_iter()
        .filter(|(_, rows, empty)| !rows.is_empty() || empty.is_some())
        .map(|(key, rows, empty)| match_table(key, rows, empty, event, d)),
    )
}

fn match_table(
    key: &'static str,
    matches: Vec<&TourneyMatch>,
    empty: Option<&str>,
    event: &Tourney,
    d: &DetailContext<'_>,
) -> Div {
    let colors = d.colors;
    let len = matches.len();
    let body = stack(colors).gap(colors.space(2)).child(
        div()
            .flex()
            .gap(colors.space(1))
            .text_size(px(13.))
            .font_weight(FontWeight::SEMIBOLD)
            .child(t(key).to_uppercase())
            .child(muted(format!("({len})"), colors)),
    );
    if len == 0 {
        return body.children(empty.map(|key| muted(t(key), colors)));
    }

    let narrow = d.narrow;
    let widths = if narrow {
        [64., 105., 52., 100.]
    } else {
        [96., 150., 72., 200.]
    };
    let cell = move |index: usize| {
        let cell = div().min_w_0().px(px(8.));
        match index {
            0 => cell.w(px(widths[0])).flex_none(),
            3..=5 => cell.w(px(widths[index - 2])).flex_none(),
            _ => cell.flex_1(),
        }
    };
    let header = div()
        .flex()
        .items_center()
        .h(px(24.))
        .border_b_1()
        .border_color(colors.border_strong)
        .text_size(px(11.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(colors.muted)
        .children(
            [
                "tournaments.matches.round",
                "tournaments.matches.team1",
                "tournaments.matches.team2",
                "tournaments.matches.status",
                "tournaments.matches.result",
            ]
            .into_iter()
            .enumerate()
            .map(|(index, key)| cell(index).truncate().child(t(key).to_uppercase())),
        )
        .child(
            cell(5)
                .id((key, 2usize))
                .role(Role::ColumnHeader)
                .aria_label(t("tournaments.matches.actions")),
        );
    let rows = matches
        .into_iter()
        .map(|entry| {
            let state = status_key(event, entry, d.display);
            let mine = event.viewer.member_team_id.as_deref().is_some_and(|id| {
                [entry.team1.as_deref(), entry.team2.as_deref()].contains(&Some(id))
            });
            (
                entry.id.clone(),
                match_table_label(event, entry),
                match_slot(event, entry, d.display, 1, entry.team1.as_deref()),
                match_slot(event, entry, d.display, 2, entry.team2.as_deref()),
                state,
                match_score(entry, d.display).unwrap_or_else(|| "N/A".into()),
                owed(event, entry),
                mine,
            )
        })
        .collect::<Vec<_>>();
    let palette = colors.clone();
    let ui = d.ui.clone();
    let core = d.core.clone();
    let event_id = event.id.clone();
    let list = uniform_list((key, 1usize), len, move |range, _, _| {
        range
            .map(|index| {
                let (id, round, left, right, state, score, owed, mine) = &rows[index];
                let ink = match *state {
                    "tournaments.matches.stateReady" => palette.color("friend"),
                    "tournaments.matches.stateDone" => palette.color("ok-text"),
                    "tournaments.matches.stateLive" | "tournaments.display.played" => {
                        palette.color("error-text")
                    }
                    "tournaments.matches.stateVetoes" => palette.text,
                    _ => palette.muted,
                };
                let details = |button_id, label| {
                    let id = id.clone();
                    let ui = ui.clone();
                    let core = core.clone();
                    let event_id = event_id.clone();
                    let title = round.clone();
                    button(button_id, label).on_click(move |_, window, cx| {
                        open_details(
                            core.clone(),
                            ui.clone(),
                            event_id.clone(),
                            id.clone(),
                            title.clone(),
                            window,
                            cx,
                        );
                    })
                };
                div()
                    .id(("tourney-match-table-row", index))
                    .role(Role::Row)
                    .flex()
                    .w_full()
                    .h(px(44.))
                    .items_center()
                    .when(index > 0, |row| {
                        row.border_t_1().border_color(palette.border)
                    })
                    .when(*mine, |row| row.bg(palette.surface_raised))
                    .text_size(px(13.))
                    .child(
                        cell(0)
                            .text_color(palette.muted)
                            .truncate()
                            .child(round.clone()),
                    )
                    .child(cell(1).truncate().child(left.clone()))
                    .child(cell(2).truncate().child(right.clone()))
                    .child(
                        cell(3).flex().child(
                            div()
                                .min_w_0()
                                .truncate()
                                .border_1()
                                .border_color(ink)
                                .rounded(palette.radius("sm"))
                                .px(palette.space(2))
                                .text_color(ink)
                                .text_size(px(11.))
                                .font_weight(FontWeight::BOLD)
                                .child(t(state).to_uppercase()),
                        ),
                    )
                    .child(
                        cell(4)
                            .text_color(palette.muted)
                            .truncate()
                            .child(score.clone()),
                    )
                    .child(
                        cell(5)
                            .flex()
                            .justify_end()
                            .items_center()
                            .gap(palette.space(1))
                            .when(*owed > 0 && !narrow, |actions| {
                                actions.child(
                                    details(
                                        "veto",
                                        t_count("tournaments.matches.yourVeto", i64::from(*owed)),
                                    )
                                    .primary(),
                                )
                            })
                            .child(details(
                                "details",
                                if *owed > 0 && narrow {
                                    t_count("tournaments.matches.yourVeto", i64::from(*owed))
                                } else {
                                    t("tournaments.matches.details")
                                },
                            )),
                    )
            })
            .collect::<Vec<_>>()
    })
    .w_full()
    .h(px((len as f32 * 44.).min(440.)));
    body.child(
        div()
            .id((key, 0usize))
            .role(Role::Table)
            .child(header)
            .child(list),
    )
}

pub(super) fn vetoes(
    event: &Tourney,
    d: &DetailContext<'_>,
    organiser: bool,
    cx: &Context<TournamentsView>,
) -> Div {
    let colors = d.colors;
    let all = event
        .matches
        .iter()
        .filter(|m| has_veto(event, m))
        .collect::<Vec<_>>();
    if all.is_empty() {
        return panel(colors).child(muted(t("tournaments.vetoes.empty"), colors));
    }
    let mine = event
        .viewer
        .member_team_id
        .as_deref()
        .filter(|_| !organiser && !event.viewer.caster);
    let own = all
        .iter()
        .copied()
        .filter(|m| mine.is_some() && (m.team1.as_deref() == mine || m.team2.as_deref() == mine))
        .collect::<Vec<_>>();
    let show_all = mine.is_none() || d.ui.read(cx).show_all_vetoes;
    let header = mine.map(|_| {
        panel(colors).child(
            actions(colors).children(
                [
                    (false, "tournaments.vetoes.mine", own.len()),
                    (true, "tournaments.vetoes.all", all.len()),
                ]
                .map(|(all, key, count)| {
                    let ui = d.ui.clone();
                    button(key, t_count(key, count as i64))
                        .selected(show_all == all)
                        .on_click(move |_, _, cx| {
                            ui.update(cx, |ui, cx| {
                                ui.show_all_vetoes = all;
                                App::notify(cx, ui.owner.entity_id());
                            })
                        })
                }),
            ),
        )
    });
    let total = all.len();
    let selected = if show_all { all } else { own };
    let (mut open, mut settled): (Vec<_>, Vec<_>) = selected
        .into_iter()
        .partition(|m| m.status != MatchStatus::Done && !veto_settled(event, m));
    for rows in [&mut open, &mut settled] {
        rows.sort_by_key(|m| (std::cmp::Reverse(m.round), m.index));
    }
    stack(colors)
        .children(header)
        .when(open.is_empty() && settled.is_empty(), |p| {
            p.child(
                panel(colors)
                    .child(muted(t("tournaments.vetoes.emptyMine"), colors))
                    .when(!show_all && total > 0, |p| {
                        p.child(muted(
                            t_args(
                                "tournaments.vetoes.emptyMineOthers",
                                &[("count", &total.to_string())],
                            ),
                            colors,
                        ))
                    }),
            )
        })
        .when(!open.is_empty(), |p| {
            p.child(match_list(
                "tournaments.vetoes.pending",
                open,
                None,
                event,
                d,
            ))
        })
        .when(!settled.is_empty(), |p| {
            p.child(match_list(
                "tournaments.vetoes.settled",
                settled,
                None,
                event,
                d,
            ))
        })
        .children(veto_statistics(event, d))
}

fn match_list(
    key: &'static str,
    matches: Vec<&TourneyMatch>,
    empty: Option<&str>,
    event: &Tourney,
    d: &DetailContext<'_>,
) -> Div {
    let colors = d.colors;
    let len = matches.len();
    let mut body = panel(colors).child(heading((key, 0usize), format!("{} · {len}", t(key))));
    if len == 0 {
        return body.children(empty.map(|key| muted(t(key), colors)));
    }
    let rows = matches
        .into_iter()
        .map(|m| {
            (
                m.id.clone(),
                event_match_label(event, m),
                matchup(event, m, d.display),
                veto_tag(key, m)
                    .map(|tag| present::join_facts([t(tag), status(event, m, d.display)]))
                    .unwrap_or_else(|| status(event, m, d.display)),
                owed(event, m),
            )
        })
        .collect::<Vec<_>>();
    let palette = colors.clone();
    let ui = d.ui.clone();
    let core = d.core.clone();
    let event_id = event.id.clone();
    body = body.child(
        div()
            .flex()
            .items_center()
            .gap(colors.space(2))
            .text_color(colors.muted)
            .child(div().w(px(108.)).child(t("tournaments.matches.round")))
            .child(div().flex_1().child(t("tournaments.matches.result")))
            .child(div().w(px(132.)).child(t("tournaments.matches.status")))
            .child(
                div()
                    .id((key, 2usize))
                    .role(Role::ColumnHeader)
                    .aria_label(t("tournaments.matches.actions"))
                    .w(px(112.)),
            ),
    );
    body = body.child(
        div().id((key, 1usize)).role(Role::List).child(
            uniform_list("match-rows", len, move |range, _, _| {
                range
                    .map(|i| {
                        let (id, round, matchup, state, owed) = &rows[i];
                        let id = id.clone();
                        let ui = ui.clone();
                        let core = core.clone();
                        let event_id = event_id.clone();
                        let title = round.clone();
                        div()
                            .id((ElementId::from("match"), SharedString::from(id.clone())))
                            .role(Role::ListItem)
                            .flex()
                            .w_full()
                            .h(px(42.))
                            .items_center()
                            .gap(palette.space(2))
                            .border_t_1()
                            .border_color(palette.border)
                            .child(muted(round.clone(), &palette).w(px(108.)).truncate())
                            .child(div().flex_1().min_w_0().truncate().child(matchup.clone()))
                            .child(muted(state.clone(), &palette).w(px(132.)).truncate())
                            .child(
                                div().min_w(px(112.)).flex().justify_end().child(
                                    button(
                                        "details",
                                        if *owed > 0 {
                                            t_count(
                                                "tournaments.matches.yourVeto",
                                                i64::from(*owed),
                                            )
                                        } else {
                                            t("tournaments.matches.details")
                                        },
                                    )
                                    .on_click(
                                        move |_, window, cx| {
                                            open_details(
                                                core.clone(),
                                                ui.clone(),
                                                event_id.clone(),
                                                id.clone(),
                                                title.clone(),
                                                window,
                                                cx,
                                            );
                                        },
                                    ),
                                ),
                            )
                    })
                    .collect::<Vec<_>>()
            })
            .h(px((len as f32 * 42.).min(420.))),
        ),
    );
    body
}

fn detail(
    event: &Tourney,
    m: &TourneyMatch,
    state: &TourneyState,
    d: &DetailContext<'_>,
    organiser: bool,
    (armed, cx): (Option<&ArmedVeto>, &Context<MatchDetails>),
) -> Div {
    let colors = d.colors;
    let owner = d.ui.read(cx).owner.clone();
    let mut body = stack(colors)
        .child(
            actions(colors)
                .child(muted(status(event, m, d.display), colors).flex_1())
                .child(
                    button("close-match", t("common.close"))
                        .on_click(|_, window, cx| window.close_dialog(cx)),
                ),
        )
        .child(
            div()
                .text_size(px(17.))
                .font_weight(FontWeight::SEMIBOLD)
                .child(matchup(event, m, d.display)),
        );
    let busy = match_busy(state, m);
    if d.display.streamer
        && (1..=2)
            .any(|slot| feeder(event, m, slot).is_some_and(|(source, _)| d.display.masked(source)))
    {
        let event_id = event.id.clone();
        let id = m.id.clone();
        let owner = owner.clone();
        body = body.child(
            actions(colors).child(
                button(
                    "tourney-reveal-matchup",
                    t(if d.display.matchup_shown(&event.id, m) {
                        "tournaments.display.hideMatchup"
                    } else {
                        "tournaments.display.showMatchup"
                    }),
                )
                .on_click(move |_, _, cx| {
                    let _ = owner.update(cx, |view, cx| {
                        view.display.toggle_matchup(&event_id, &id, cx);
                        cx.notify();
                    });
                }),
            ),
        );
    }
    for (slot, id) in [(1, m.team1.as_deref()), (2, m.team2.as_deref())] {
        let hidden = feeder(event, m, slot).is_some_and(|(source, _)| d.display.masked(source))
            && !d.display.matchup_shown(&event.id, m);
        if let Some(team) = id.filter(|_| !hidden).and_then(|id| event.team(id)) {
            let players = event.members(team);
            let won =
                m.status == MatchStatus::Done && m.winner.as_deref() == Some(team.id.as_str());
            body = body.child(
                actions(colors)
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(team.display_name(&event.players)),
                    )
                    .children(
                        team.captain_id
                            .as_deref()
                            .and_then(|id| event.player(id))
                            .map(|captain| {
                                muted(
                                    format!(
                                        "{} · {}",
                                        t("tournaments.matches.captain"),
                                        captain.name
                                    ),
                                    colors,
                                )
                            }),
                    )
                    .when(won, |row| {
                        row.child(present::badge(
                            t("tournaments.matches.winner"),
                            colors.ok,
                            colors,
                        ))
                    }),
            );
            if players.is_empty() {
                body = body.child(muted(t("tournaments.matches.noPlayers"), colors));
            } else {
                body = body.child(
                    shared::PlayerTable {
                        event,
                        state,
                        players,
                        show_standing: false,
                        show_team: false,
                        action: None,
                    }
                    .render(
                        ("tourney-match-team", slot as usize).1.to_string(),
                        px(180.),
                        d.core,
                        cx,
                    ),
                );
            }
        }
    }
    if organiser && event.may_set_match_best_of(m) {
        let choices = [1, 3, 5, 7]
            .into_iter()
            .map(|best_of| {
                (
                    t_args(
                        "tournaments.matches.bestOf",
                        &[("count", &best_of.to_string())],
                    ),
                    admin(
                        event,
                        TourneyAdmin::MatchBestOf {
                            match_id: m.id.clone(),
                            best_of,
                        },
                    ),
                )
            })
            .collect();
        body = body.child(
            actions(colors).child(
                teams::choose_button(
                    "best-of",
                    "tournaments.matches.setBestOf",
                    t("tournaments.matches.setBestOf"),
                    choices,
                    busy,
                    d.core,
                )
                .tooltip(t("tournaments.matches.setBestOfHint")),
            ),
        );
    }
    if organiser
        && !d.display.masked(m)
        && matches!(m.status, MatchStatus::Waiting | MatchStatus::Ready)
        && !m.has_games()
    {
        body = body.child(slot_controls(event, m, d, busy));
    }
    if organiser
        && m.is_playable()
        && m.status != MatchStatus::Done
        && event.veto.enabled
        && !event.map_pools.is_empty()
    {
        let pool_of = |key: &str| {
            event
                .pool_assign
                .iter()
                .find(|assigned| assigned.round == key)
                .and_then(|assigned| {
                    event
                        .map_pools
                        .iter()
                        .find(|pool| pool.id == assigned.pool_id)
                })
        };
        let round_pool = pool_of(&format!("{}:{}", m.bracket.as_wire(), m.round))
            .map_or_else(|| "-".to_owned(), |pool| pool.name.clone());
        let own_pool = pool_of(&format!("match:{}", m.id));
        let choices = std::iter::once((
            t_args("tournaments.matches.poolOfRound", &[("pool", &round_pool)]),
            String::new(),
        ))
        .chain(event.map_pools.iter().map(|pool| {
            (
                t_args(
                    "tournaments.matches.poolOption",
                    &[
                        ("name", &pool.name),
                        ("bo", &pool.best_of.unwrap_or(1).to_string()),
                        ("count", &pool.map_ids.len().to_string()),
                    ],
                ),
                pool.id.clone(),
            )
        }))
        .map(|(label, pool_id)| {
            (
                label,
                TourneyWrite::AssignPool {
                    tournament_id: event.id.clone(),
                    round_key: format!("match:{}", m.id),
                    pool_id,
                },
            )
        })
        .collect();
        body = body
            .child(actions(colors).child(teams::choose_button(
                "match-pool",
                "tournaments.matches.poolLabel",
                t("tournaments.matches.poolLabel"),
                choices,
                busy,
                d.core,
            )))
            .children(
                own_pool
                    .filter(|pool| pool.best_of.unwrap_or(1) != m.best_of)
                    .map(|_| {
                        div().text_color(colors.color("warn-text")).child(t_args(
                            "tournaments.matches.poolLengthDiffers",
                            &[("bo", &m.best_of.to_string())],
                        ))
                    }),
            )
            .when(m.veto.as_ref().is_some_and(|run| run.step_index > 0), |p| {
                p.child(muted(t("tournaments.matches.poolVetoStarted"), colors))
            });
    }
    for (key, ids) in [
        ("tournaments.matches.replays", &m.replay_ids),
        ("tournaments.matches.drawReplays", &m.draw_replay_ids),
    ] {
        if ids.is_empty() || d.display.masked(m) {
            continue;
        }
        body = body.child(
            actions(colors)
                .id(key)
                .child(muted(t(key), colors))
                .children(ids.iter().enumerate().filter_map(|(i, id)| {
                    let uid = id
                        .chars()
                        .filter(char::is_ascii_digit)
                        .collect::<String>()
                        .parse::<i32>()
                        .ok()
                        .filter(|&n| n > 0)?;
                    let core = d.core.clone();
                    Some(
                        button(("watch-replay", i), uid.to_string())
                            .accessibility_label(t("tournaments.matches.watchReplay"))
                            .on_click(move |_, _, cx| {
                                core.read(cx).dispatch(ReplayCommand::WatchVault { uid })
                            }),
                    )
                })),
        );
    }
    if has_veto(event, m) {
        body = body.child(if d.display.masked(m) {
            muted(t("tournaments.display.vetoHidden"), colors)
        } else {
            veto_panel(event, m, state, d, organiser, armed, cx)
        });
    }
    if let Some(report) = m.pending_report.as_ref().filter(|_| !d.display.masked(m)) {
        let score = format!("{}–{}", report.score1, report.score2);
        let text = t_args(
            "tournaments.match.awaiting",
            &[("who", &report.by_name), ("score", &score)],
        );
        let may_answer =
            event.may_confirm(m) && (!d.display.player_view || !event.viewer.organiser);
        body = body.child(actions(colors).child(muted(text.clone(), colors)).when(
            may_answer,
            |p| {
                p.children(
                    [
                        (true, "tournaments.match.confirm"),
                        (false, "tournaments.match.reject"),
                    ]
                    .map(|(accept, key)| {
                        confirm(
                            key,
                            key,
                            text.clone(),
                            TourneyWrite::AnswerReport {
                                tournament_id: event.id.clone(),
                                match_id: m.id.clone(),
                                accept,
                            },
                            busy,
                            d.core,
                        )
                    }),
                )
            },
        ));
    }
    let report_as_organiser = organiser && event.may_report(m);
    let submit_as_player = event.may_submit(m) && (!event.viewer.organiser || organiser);
    if !d.display.masked(m) && (report_as_organiser || submit_as_player) {
        let core = d.core.clone();
        let entry = m.clone();
        let event_id = event.id.clone();
        body = body.child(
            actions(colors).child(
                button(
                    "report-match",
                    t(if busy {
                        "tournaments.match.reporting"
                    } else if !report_as_organiser {
                        "tournaments.match.submitScore"
                    } else if m.status == MatchStatus::Done {
                        "tournaments.match.correct"
                    } else {
                        "tournaments.match.report"
                    }),
                )
                .primary()
                .disabled(busy)
                .on_click(move |_, window, cx| {
                    open_report(
                        core.clone(),
                        event_id.clone(),
                        entry.clone(),
                        report_as_organiser,
                        window,
                        cx,
                    );
                }),
            ),
        );
    }
    if may_host(event, m, organiser) {
        let title = host_title(event, m);
        let core = d.core.clone();
        body = body.child(
            actions(colors).child(
                button("host-match", t("tournaments.match.host"))
                    .tooltip(t("tournaments.match.hostHint"))
                    .on_click(move |_, window, cx| {
                        window.close_dialog(cx);
                        host_match(&core, title.clone(), cx);
                    }),
            ),
        );
    }
    if may_open_chat(event, m, organiser) {
        let event_id = event.id.clone();
        let match_id = m.id.clone();
        body = body.child(actions(colors).child(
            button("chat-match", t("tournaments.chat.matchChat")).on_click(move |_, window, cx| {
                window.close_dialog(cx);
                open_match_chat(&owner, &event_id, &match_id, cx);
            }),
        ));
    }
    body
}

/// Open the Play tab's host form prefilled for a bracket match.
pub(super) fn host_match(core: &Entity<Core>, title: String, cx: &mut App) {
    let core = core.read(cx);
    let mode = core.dispatch_and_wait(LobbyCommand::SetPlayMode {
        mode: PlayMode::Custom,
    });
    let navigate = core.dispatch_and_wait(NavCommand::Select { tab: Tab::Play });
    let prefill = core.dispatch_and_wait(LobbyCommand::PrepareHost { title });
    cx.spawn(async move |_| {
        if mode.await.is_ok() && navigate.await.is_ok() {
            let _ = prefill.await;
        }
    })
    .detach();
}

/// Switch the event to its Chat section with this match's room open.
pub(super) fn open_match_chat(
    owner: &WeakEntity<TournamentsView>,
    event_id: &str,
    match_id: &str,
    cx: &mut App,
) {
    let read = TourneyRead::OpenRoom {
        tournament_id: event_id.to_owned(),
        room_id: format!("match:{match_id}"),
    };
    let _ = owner.update(cx, |view, cx| {
        view.frame.open_section(Section::Chat);
        view.dispatch(read, cx);
        cx.notify();
    });
}

/// Who may host this match: its two sides and whoever runs the event.
pub(super) fn may_host(event: &Tourney, m: &TourneyMatch, organiser: bool) -> bool {
    m.is_playable() && event.status == TourneyStatus::Running && (own_match(event, m) || organiser)
}

/// Who may open this match's chat room.
pub(super) fn may_open_chat(event: &Tourney, m: &TourneyMatch, organiser: bool) -> bool {
    event.viewer.logged_in
        && (own_match(event, m) || organiser || event.viewer.caster)
        && m.team1.is_some()
        && m.team2.is_some()
}

fn own_match(event: &Tourney, m: &TourneyMatch) -> bool {
    event
        .viewer
        .member_team_id
        .as_deref()
        .is_some_and(|id| [m.team1.as_deref(), m.team2.as_deref()].contains(&Some(id)))
}

pub(super) fn open_details(
    core: Entity<Core>,
    ui: Entity<DetailUi>,
    event_id: String,
    match_id: String,
    title: String,
    window: &mut Window,
    cx: &mut App,
) {
    open_match_dialog(core, ui, event_id, match_id, (title, false), window, cx);
}

pub(super) fn open_match_dialog(
    core: Entity<Core>,
    ui: Entity<DetailUi>,
    event_id: String,
    match_id: String,
    (title, veto_only): (String, bool),
    window: &mut Window,
    cx: &mut App,
) {
    let owner = ui.read(cx).owner.clone();
    let view = cx.new(|cx| {
        let core_updates = cx.subscribe(&core, |_, _, event: &StateChanged, cx| {
            if event.touches(Slice::Tourney) {
                cx.notify();
            }
        });
        let display_updates = owner
            .upgrade()
            .map(|owner| cx.observe(&owner, |_, _, cx| cx.notify()));
        MatchDetails {
            core,
            ui,
            owner,
            event_id,
            match_id,
            armed: None,
            veto_only,
            _core_updates: core_updates,
            _display_updates: display_updates,
        }
    });
    window.open_dialog(cx, move |dialog, window, _| {
        dialog
            .title(title.clone())
            .width(px(680.).min(window.viewport_size().width - px(32.)))
            .child(view.clone())
    });
}

fn slot_controls(event: &Tourney, entry: &TourneyMatch, d: &DetailContext<'_>, busy: bool) -> Div {
    let colors = d.colors;
    panel(colors)
        .child(heading(
            "tourney-match-slot-heading",
            t("tournaments.matches.slotsSummary"),
        ))
        .child(muted(t("tournaments.matches.slotsHint"), colors))
        .children(
            [(1, entry.team1.as_deref()), (2, entry.team2.as_deref())].map(|(slot, current)| {
                let label = t_args(
                    "tournaments.matches.slotLabel",
                    &[("number", &slot.to_string())],
                );
                let change = |team_id: Option<String>| {
                    admin(
                        event,
                        TourneyAdmin::SetMatchTeam {
                            match_id: entry.id.clone(),
                            slot,
                            team_id,
                        },
                    )
                };
                let choices = std::iter::once((t("tournaments.matches.slotEmpty"), None))
                    .chain(
                        event
                            .teams
                            .iter()
                            .filter(|team| entry.division == 0 || team.division == entry.division)
                            .map(|team| (name_of(event, Some(&team.id)), Some(team.id.clone()))),
                    )
                    .filter(|(_, id)| id.as_deref() != current)
                    .map(|(name, id)| (name, change(id)))
                    .collect::<Vec<_>>();
                actions(colors)
                    .id(("match-slot", slot as usize))
                    .child(
                        div()
                            .flex_1()
                            .child(format!("{label} · {}", name_of(event, current))),
                    )
                    .child(teams::choose_button(
                        "replace-slot",
                        "tournaments.matches.slotsSummary",
                        label,
                        choices,
                        busy,
                        d.core,
                    ))
                    .child(confirm(
                        "slot-bye",
                        "tournaments.matches.slotBye",
                        t("tournaments.matches.slotByeConfirm"),
                        change(Some("BYE".into())),
                        busy,
                        d.core,
                    ))
            }),
        )
}

struct MatchDetails {
    core: Entity<Core>,
    ui: Entity<DetailUi>,
    owner: WeakEntity<TournamentsView>,
    event_id: String,
    match_id: String,
    armed: Option<ArmedVeto>,
    veto_only: bool,
    _core_updates: Subscription,
    _display_updates: Option<Subscription>,
}

#[derive(Clone, PartialEq, Eq)]
enum ArmedVeto {
    Map(i32, PoolAction, String, String),
    Faction(i32, i32, TourneyFaction),
}

fn arm_or_confirm(armed: &mut Option<ArmedVeto>, choice: &ArmedVeto) -> bool {
    if armed.as_ref() == Some(choice) {
        *armed = None;
        true
    } else {
        *armed = Some(choice.clone());
        false
    }
}

impl MatchDetails {
    fn arm_veto(&mut self, choice: &ArmedVeto, command: &TourneyWrite, cx: &mut Context<Self>) {
        let display = self.owner.upgrade().map(|owner| &owner.read(cx).display);
        let valid = self.core.read(cx).read(|state| {
            let state = &state.tourney;
            let Some(event) = state.open_event().filter(|event| event.id == self.event_id) else {
                return false;
            };
            let Some(entry) = event.matches.iter().find(|entry| entry.id == self.match_id) else {
                return false;
            };
            let Some(display) = display else { return false };
            if match_busy(state, entry)
                || event.status != TourneyStatus::Running
                || entry.status == MatchStatus::Done
                || display.masked(entry)
            {
                return false;
            }
            let organiser = event.viewer.organiser && !display.player_view;
            match choice {
                ArmedVeto::Map(step, action, team, map) => {
                    event.veto.enabled
                        && event.may_veto(entry)
                        && (organiser || turn::map_turn(event, entry).is_some())
                        && entry.veto.as_ref().is_some_and(|run| {
                            run.step_index == *step
                                && run.remaining.contains(map)
                                && run.current_turn().is_some_and(|turn| {
                                    turn.team_id == *team && turn.action == *action
                                })
                        })
                }
                ArmedVeto::Faction(number, index, faction) => {
                    event.faction_veto_on()
                        && entry.faction_veto.as_ref().is_some_and(|run| {
                            run.games.iter().any(|game| {
                                game.game == *number
                                    && game.result.is_none()
                                    && game.next.is_some_and(|next| next.index == *index)
                                    && game.mine.as_ref().is_none_or(|mine| {
                                        !mine.bans.contains(faction)
                                            && !mine.picks.contains(faction)
                                    })
                            })
                        })
                }
            }
        });
        if !valid {
            self.armed = None;
            cx.notify();
            return;
        }
        if arm_or_confirm(&mut self.armed, choice) {
            self.core.read(cx).dispatch(command.clone());
        }
        cx.notify();
    }
}

impl Render for MatchDetails {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = tokens(cx);
        let body = self.owner.upgrade().and_then(|owner| {
            let display = &owner.read(cx).display;
            self.core.read(cx).read(|state| {
                let s = &state.tourney;
                let event = s.open_event().filter(|event| event.id == self.event_id)?;
                let m = event.matches.iter().find(|m| m.id == self.match_id)?;
                let d = DetailContext {
                    core: &self.core,
                    display,
                    ui: &self.ui,
                    narrow: false,
                    narrow_rules: false,
                    colors,
                };
                let organiser = event.viewer.organiser && !display.player_view;
                if self.veto_only {
                    return Some(if display.masked(m) {
                        muted(t("tournaments.display.vetoHidden"), colors)
                    } else {
                        veto_panel(event, m, s, &d, organiser, self.armed.as_ref(), cx)
                    });
                }
                Some(detail(
                    event,
                    m,
                    s,
                    &d,
                    organiser,
                    (self.armed.as_ref(), cx),
                ))
            })
        });
        div()
            .id("tourney-match-dialog-scroll")
            .overflow_y_scroll()
            .max_h((window.viewport_size().height - px(180.)).max(px(160.)))
            .child(body.unwrap_or_else(|| muted(t("tournaments.matches.none"), colors)))
    }
}

pub(super) fn host_title(event: &Tourney, m: &TourneyMatch) -> String {
    let tag = match m.bracket {
        BracketSide::Losers => format!("LR{}", m.round),
        BracketSide::Swiss => format!("SR{}", m.round),
        BracketSide::GrandFinal => "GF".into(),
        BracketSide::ThirdPlace => "3rd".into(),
        _ => format!("R{}", m.round),
    };
    let tag = if event.bracket_kind == faf_domain::state::tourney::BracketKind::Swiss
        && (event.playoffs.is_some() || event.stage_two_plan.is_some())
        && matches!(m.bracket, BracketSide::Winners | BracketSide::Losers)
    {
        format!("PO {tag}")
    } else {
        tag
    };
    let side = |id: Option<&str>| {
        id.and_then(|id| event.team(id))
            .map(|team| team.display_name(&event.players))
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| t("tournaments.match.undecided"))
    };
    let pairing = format!(
        "{tag}: {} vs {}",
        side(m.team1.as_deref()),
        side(m.team2.as_deref())
    );
    let title = format!("{} {pairing}", event.name.trim())
        .trim_start()
        .to_owned();
    let limit = HostGameConfig::MAX_TITLE_CHARS;
    if title.chars().count() <= limit {
        title
    } else {
        pairing.chars().take(limit).collect()
    }
}

pub(super) fn event_match_label(event: &Tourney, entry: &TourneyMatch) -> String {
    use faf_domain::state::tourney::BracketKind;
    let two_stage = event.bracket_kind == BracketKind::Swiss
        && (event.playoffs.is_some() || event.stage_two_plan.is_some());
    if !two_stage {
        return round_label(entry);
    }
    let double = event
        .playoffs
        .as_ref()
        .map(|p| p.double)
        .or_else(|| event.stage_two_plan.as_ref().map(|p| p.double))
        .unwrap_or_default();
    match entry.bracket {
        BracketSide::ThirdPlace => t("tournaments.playoffs.thirdLabel"),
        BracketSide::GrandFinal if !double => t("tournaments.swiss.final"),
        BracketSide::Winners
            if !double
                && !event.matches.iter().any(|other| {
                    other.bracket == BracketSide::Winners && other.round > entry.round
                }) =>
        {
            t("tournaments.playoffs.finalLabel")
        }
        BracketSide::Winners | BracketSide::Losers => {
            format!(
                "{} · {}",
                t("tournaments.swiss.playoffs"),
                round_label(entry)
            )
        }
        _ => round_label(entry),
    }
}

pub(super) fn round_label(m: &TourneyMatch) -> String {
    match m.bracket {
        BracketSide::GrandFinal => t("tournaments.bracket.grandFinal"),
        BracketSide::ThirdPlace => t("tournaments.bracket.thirdPlace"),
        BracketSide::Decider => t("tournaments.bracket.decider"),
        side @ (BracketSide::QualifierWinners | BracketSide::QualifierLosers) => {
            crate::views::tournaments::shared::qualifier_round(side, m.round)
        }
        _ => t_args(
            "tournaments.bracket.round",
            &[("round", &m.round.to_string())],
        ),
    }
}

pub(super) fn feeder<'a>(
    event: &'a Tourney,
    m: &TourneyMatch,
    slot: i32,
) -> Option<(&'a TourneyMatch, &'static str)> {
    event.matches.iter().find_map(|source| {
        [
            (&source.winner_to, "tournaments.matches.winnerOf"),
            (&source.loser_to, "tournaments.matches.loserOf"),
        ]
        .into_iter()
        .find(|(link, _)| {
            link.as_ref()
                .is_some_and(|link| link.match_id == m.id && link.slot == slot)
        })
        .map(|(_, key)| (source, key))
    })
}

pub(super) fn matchup(event: &Tourney, m: &TourneyMatch, display: &TourneyDisplay) -> String {
    let name = |id: Option<&str>| {
        (display
            .show_players
            .then(|| shared::display::players_label(event, id))
            .flatten())
        .unwrap_or_else(|| name_of(event, id))
    };
    if m.bracket == BracketSide::FreeForAll {
        return m
            .entrants
            .iter()
            .map(|id| name(Some(id.as_str())))
            .collect::<Vec<_>>()
            .join(" · ");
    }
    let score = match_score(m, display).unwrap_or_else(|| t("tournaments.swiss.vs"));
    format!(
        "{}  {score}  {}",
        match_slot(event, m, display, 1, m.team1.as_deref()),
        match_slot(event, m, display, 2, m.team2.as_deref()),
    )
}

fn match_slot(
    event: &Tourney,
    entry: &TourneyMatch,
    display: &TourneyDisplay,
    slot: i32,
    id: Option<&str>,
) -> String {
    if let Some((source, key)) = feeder(event, entry, slot) {
        if id.is_none() || (display.masked(source) && !display.matchup_shown(&event.id, entry)) {
            return t_args(key, &[("match", &match_table_label(event, source))]);
        }
    }
    (display
        .show_players
        .then(|| shared::display::players_label(event, id))
        .flatten())
    .unwrap_or_else(|| name_of(event, id))
}

fn match_table_label(event: &Tourney, entry: &TourneyMatch) -> String {
    use faf_domain::state::tourney::BracketKind;
    if matches!(
        entry.bracket,
        BracketSide::GrandFinal | BracketSide::ThirdPlace
    ) || (event.bracket_kind == BracketKind::Swiss
        && (event.playoffs.is_some() || event.stage_two_plan.is_some()))
    {
        return event_match_label(event, entry);
    }
    let round_match = format!("R{} M{}", entry.round, entry.index + 1);
    let division = if entry.division > 0 {
        format!("D{} ", entry.division)
    } else {
        String::new()
    };
    let side = match entry.bracket {
        BracketSide::Losers => "LB ",
        BracketSide::Winners if event.bracket_kind == BracketKind::Double => "WB ",
        _ => "",
    };
    format!("{division}{side}{round_match}")
}

fn match_score(m: &TourneyMatch, display: &TourneyDisplay) -> Option<String> {
    let display_score = |value: Option<i32>| {
        value.map_or_else(
            || "0".into(),
            |v| {
                if v < 0 {
                    t("tournaments.match.forfeitShort")
                } else {
                    v.to_string()
                }
            },
        )
    };
    if display.masked(m) {
        Some(t("tournaments.display.hidden"))
    } else if m.score1.is_none() && m.score2.is_none() {
        None
    } else {
        Some(format!(
            "{}–{}",
            display_score(m.score1),
            display_score(m.score2)
        ))
    }
}

pub(super) fn status(event: &Tourney, m: &TourneyMatch, display: &TourneyDisplay) -> String {
    t(status_key(event, m, display))
}

fn status_key(event: &Tourney, m: &TourneyMatch, display: &TourneyDisplay) -> &'static str {
    if display.masked(m) {
        "tournaments.display.played"
    } else if event.status == TourneyStatus::Finished && m.status != MatchStatus::Done {
        "tournaments.matches.stateNotPlayed"
    } else if m.status == MatchStatus::Done {
        "tournaments.matches.stateDone"
    } else if m.team1.is_none() || m.team2.is_none() {
        "tournaments.matches.stateWaiting"
    } else if has_veto(event, m) && !veto_settled(event, m) {
        "tournaments.matches.stateVetoes"
    } else if m.status == MatchStatus::Live {
        "tournaments.matches.stateLive"
    } else {
        "tournaments.matches.stateReady"
    }
}

pub(super) fn has_veto(event: &Tourney, m: &TourneyMatch) -> bool {
    (event.veto.enabled && m.veto.is_some())
        || (event.faction_veto_on() && m.faction_veto.is_some())
}

pub(super) fn match_busy(state: &TourneyState, m: &TourneyMatch) -> bool {
    state.is_busy_with(&m.id) || (state.pending.is_some() && state.busy_match_id().is_none())
}

fn veto_settled(event: &Tourney, m: &TourneyMatch) -> bool {
    (!event.veto.enabled || m.veto.as_ref().is_none_or(|run| run.done))
        && (!event.faction_veto_on() || m.faction_veto.as_ref().is_none_or(|run| run.is_settled()))
}

/// A turn the reader is waiting on: the other captain's pick, the next draft step.
const TURN_REFRESH: std::time::Duration = std::time::Duration::from_secs(5);
/// A veto somebody else is running, which a spectator may be following.
const WATCH_REFRESH: std::time::Duration = std::time::Duration::from_secs(30);

/// How often the open event is read again, or `None` for not at all: the
/// web's `tourneyRefreshDelay`. The service has no push stream, so a captain
/// saw the other side's ban or pick only after a restart. The draft and a
/// veto the reader takes part in (or runs as an organiser) are read every
/// 5 s, one between two other teams every 30 s.
pub(in crate::views::tournaments) fn refresh_delay(event: &Tourney) -> Option<std::time::Duration> {
    if event.status == TourneyStatus::Draft {
        return Some(TURN_REFRESH);
    }
    // Both sides known: a later round's veto exists before anybody can act on it.
    let mut running = event.matches.iter().filter(|m| {
        m.team1.is_some() && m.team2.is_some() && has_veto(event, m) && !veto_finished(event, m)
    });
    let team = event.viewer.member_team_id.as_deref();
    let first = running.next()?;
    let plays = |m: &TourneyMatch| {
        team.is_some_and(|team| {
            m.team1.as_deref() == Some(team) || m.team2.as_deref() == Some(team)
        })
    };
    let involved = event.viewer.organiser || plays(first) || running.any(plays);
    Some(if involved {
        TURN_REFRESH
    } else {
        WATCH_REFRESH
    })
}

/// The web's `vetoSettled`: a finished match, or every run it has over.
fn veto_finished(event: &Tourney, m: &TourneyMatch) -> bool {
    m.status == MatchStatus::Done || veto_settled(event, m)
}

pub(super) fn owed(event: &Tourney, m: &TourneyMatch) -> i32 {
    if m.status == MatchStatus::Done {
        return 0;
    }
    i32::from(turn::map_turn(event, m).is_some())
        + m.faction_veto
            .as_ref()
            .filter(|_| event.faction_veto_on())
            .map_or(0, |run| run.games_owed())
}

fn admin(event: &Tourney, change: TourneyAdmin) -> TourneyWrite {
    TourneyWrite::Administer {
        tournament_id: event.id.clone(),
        change,
    }
}

fn veto_panel(
    event: &Tourney,
    m: &TourneyMatch,
    state: &TourneyState,
    d: &DetailContext<'_>,
    organiser: bool,
    armed: Option<&ArmedVeto>,
    cx: &Context<MatchDetails>,
) -> Div {
    let colors = d.colors;
    let busy = match_busy(state, m);
    let closed = m.status == MatchStatus::Done || event.status != TourneyStatus::Running;
    let mut body = stack(colors);
    if let Some(run) = m.veto.as_ref().filter(|_| event.veto.enabled) {
        let current = run.current_turn();
        let can_act =
            !closed && event.may_veto(m) && (organiser || turn::map_turn(event, m).is_some());
        let label = if run.done {
            t("tournaments.veto.finished")
        } else if closed {
            t("tournaments.veto.closed")
        } else if let Some(next) = &current {
            t_args(
                if next.action == PoolAction::Ban {
                    "tournaments.veto.turnBan"
                } else {
                    "tournaments.veto.turnPick"
                },
                &[("team", &name_of(event, Some(&next.team_id)))],
            )
        } else {
            t("tournaments.veto.waitingForSides")
        };
        let label = match &current {
            Some(_) if !closed => present::join_facts([
                t_args(
                    "tournaments.veto.step",
                    &[
                        ("step", &(run.step_index + 1).to_string()),
                        ("total", &run.sequence.len().to_string()),
                    ],
                ),
                label,
            ]),
            _ => label,
        };
        let legend = run
            .team_a
            .as_deref()
            .zip(run.team_b.as_deref())
            .map(|(a, b)| {
                actions(colors)
                    .child(present::badge(
                        t_args(
                            "tournaments.veto.teamA",
                            &[("team", &name_of(event, Some(a)))],
                        ),
                        colors.text,
                        colors,
                    ))
                    .child(present::badge(
                        t_args(
                            "tournaments.veto.teamB",
                            &[("team", &name_of(event, Some(b)))],
                        ),
                        colors.text,
                        colors,
                    ))
            });
        let acting = current.as_ref().filter(|_| can_act).map(|next| {
            let who = if event.viewer.member_team_id.as_deref() == Some(next.team_id.as_str()) {
                t("tournaments.veto.yours")
            } else {
                t_args(
                    "tournaments.veto.actingFor",
                    &[("team", &name_of(event, Some(&next.team_id)))],
                )
            };
            let what = t(if next.action == PoolAction::Ban {
                "tournaments.veto.chooseBan"
            } else {
                "tournaments.veto.choosePick"
            });
            div()
                .flex()
                .flex_wrap()
                .gap_x(colors.space(1))
                .child(div().font_weight(FontWeight::SEMIBOLD).child(who))
                .child(what)
        });
        let map_panel = panel(colors)
            .child(heading("tourney-veto-maps", t("tournaments.veto.maps")))
            .children(
                super::bracket::match_pool_name(event, m, organiser)
                    .map(|name| muted(name, colors)),
            )
            .children(legend)
            .child(muted(label, colors))
            .children(acting)
            .when(
                organiser && event.may_set_veto_sides(m) && run.team_a.is_none(),
                |p| p.child(muted(t("tournaments.veto.chooseSides"), colors)),
            )
            .when(organiser && event.may_set_veto_sides(m), |p| {
                p.child(
                    actions(colors).children(
                        [m.team1.as_deref(), m.team2.as_deref()]
                            .into_iter()
                            .flatten()
                            .enumerate()
                            .map(|(i, team_id)| {
                                let core = d.core.clone();
                                let command = TourneyWrite::VetoSetSides {
                                    tournament_id: event.id.clone(),
                                    match_id: m.id.clone(),
                                    team_a: team_id.to_owned(),
                                };
                                button(
                                    ("veto-side", i),
                                    t_args(
                                        "tournaments.veto.makeTeamA",
                                        &[("team", &name_of(event, Some(team_id)))],
                                    ),
                                )
                                .disabled(busy)
                                .on_click(move |_, _, cx| core.read(cx).dispatch(command.clone()))
                            }),
                    ),
                )
            })
            .when(!run.remaining.is_empty() && !run.done, |p| {
                p.child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(t("tournaments.veto.remaining")),
                )
                .child(actions(colors).children(
                    run.remaining.iter().enumerate().map(|(i, map_id)| {
                        let name = maps::map_name(event, map_id);
                        if let Some(turn) = current.as_ref().filter(|_| can_act) {
                            let command = TourneyWrite::VetoAct {
                                tournament_id: event.id.clone(),
                                match_id: m.id.clone(),
                                map_id: map_id.clone(),
                            };
                            let key = ArmedVeto::Map(
                                run.step_index,
                                turn.action,
                                turn.team_id.clone(),
                                map_id.clone(),
                            );
                            let selected = armed == Some(&key);
                            let label = if selected {
                                let prompt = t(if turn.action == PoolAction::Ban {
                                    "tournaments.veto.confirmBan"
                                } else {
                                    "tournaments.veto.confirmPick"
                                });
                                format!("{name} · {prompt}")
                            } else {
                                name
                            };
                            button(("veto-map", i), label)
                                .selected(selected)
                                .disabled(busy)
                                .on_click(cx.listener(move |view, _, _, cx| {
                                    view.arm_veto(&key, &command, cx)
                                }))
                                .into_any_element()
                        } else {
                            present::badge(name, colors.muted, colors).into_any_element()
                        }
                    }),
                ))
            })
            .when(!run.banned.is_empty(), |p| {
                p.child(muted(
                    format!(
                        "{} · {}",
                        t("tournaments.veto.banned"),
                        run.banned
                            .iter()
                            .map(|entry| maps::map_name(event, &entry.map))
                            .collect::<Vec<_>>()
                            .join(", ")
                    ),
                    colors,
                ))
            })
            .child(veto_games(event, m, run, colors))
            .children(veto_log(event, run, colors))
            .when(organiser && !closed && run.step_index > 0, |p| {
                p.child(actions(colors).child(confirm(
                    "veto-undo",
                    "tournaments.veto.undo",
                    t("tournaments.veto.undo"),
                    TourneyWrite::VetoUndo {
                        tournament_id: event.id.clone(),
                        match_id: m.id.clone(),
                    },
                    busy,
                    d.core,
                )))
            });
        body = body.child(map_panel);
    }
    if let Some(run) = m.faction_veto.as_ref().filter(|_| event.faction_veto_on()) {
        let factions_only = m.veto.is_none() || !event.veto.enabled;
        let own_slot = event.viewer.member_team_id.as_deref().and_then(|mine| {
            if m.team1.as_deref() == Some(mine) {
                Some(1)
            } else if m.team2.as_deref() == Some(mine) {
                Some(2)
            } else {
                None
            }
        });
        body = body.child(
            panel(colors)
                .child(heading(
                    "tourney-faction-veto",
                    t("tournaments.faction.adminTitle"),
                ))
                .when(factions_only, |p| {
                    p.child(muted(t("tournaments.faction.onlyTitle"), colors))
                })
                .children(run.games.iter().map(|game| {
                    let number = game.game.to_string();
                    let mut line = stack(colors)
                        .id(("faction-veto-game", game.game as usize))
                        .child(
                            actions(colors)
                                .child(
                                    div().font_weight(FontWeight::SEMIBOLD).child(t_args(
                                        "tournaments.veto.game",
                                        &[("game", &number)],
                                    )),
                                )
                                .when(factions_only, |row| {
                                    row.child(muted(
                                        t_args("tournaments.faction.nthMap", &[("game", &number)]),
                                        colors,
                                    ))
                                }),
                        );
                    if let Some(result) = game.result {
                        line = line.child(div().child(format!(
                            "{} · {}",
                            faction_name(result.team1),
                            faction_name(result.team2)
                        )));
                    } else if closed {
                        line = line.child(muted(t("tournaments.faction.closed"), colors));
                    } else if let Some(step) = game.next {
                        let key = if step.action == PoolAction::Ban {
                            "tournaments.faction.ban"
                        } else {
                            "tournaments.faction.pick"
                        };
                        line = line
                            .child(
                                div()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(t("tournaments.faction.yourTurn")),
                            )
                            .child(muted(
                                format!(
                                    "{} {}",
                                    t(key),
                                    t_args(
                                        "tournaments.faction.ordinal",
                                        &[
                                            ("index", &step.index.to_string()),
                                            ("of", &step.of.to_string()),
                                        ]
                                    )
                                ),
                                colors,
                            ))
                            .child(actions(colors).children(TourneyFaction::ALL.map(|faction| {
                                let used = game.mine.as_ref().is_some_and(|mine| {
                                    mine.bans.contains(&faction) || mine.picks.contains(&faction)
                                });
                                let command = TourneyWrite::FactionVeto {
                                    tournament_id: event.id.clone(),
                                    match_id: m.id.clone(),
                                    game: game.game,
                                    faction,
                                };
                                let label = faction_name(faction);
                                let key = ArmedVeto::Faction(game.game, step.index, faction);
                                let selected = armed == Some(&key);
                                button(
                                    faction.as_wire(),
                                    if selected {
                                        t_args(
                                            "tournaments.faction.confirm",
                                            &[("faction", &label)],
                                        )
                                    } else {
                                        label
                                    },
                                )
                                .selected(selected)
                                .disabled(busy || used)
                                .on_click(cx.listener(
                                    move |view, _, _, cx| view.arm_veto(&key, &command, cx),
                                ))
                            })))
                            .child(muted(
                                format!(
                                    "{} {}",
                                    t(if step.action == PoolAction::Ban {
                                        "tournaments.faction.noteBan"
                                    } else {
                                        "tournaments.faction.notePick"
                                    }),
                                    t("tournaments.faction.secret")
                                ),
                                colors,
                            ));
                    } else if own_slot.is_some_and(|slot| {
                        (if slot == 1 {
                            game.team1_done
                        } else {
                            game.team2_done
                        }) && !(game.team1_done && game.team2_done)
                    }) {
                        line = line.child(muted(t("tournaments.faction.youreDone"), colors));
                    } else {
                        let waiting = [
                            (game.team1_done, m.team1.as_deref()),
                            (game.team2_done, m.team2.as_deref()),
                        ]
                        .into_iter()
                        .filter(|(done, _)| !*done)
                        .map(|(_, id)| name_of(event, id))
                        .collect::<Vec<_>>();
                        line = line.child(muted(
                            if waiting.is_empty() {
                                t("tournaments.faction.resolving")
                            } else {
                                t_args(
                                    "tournaments.faction.waitingOn",
                                    &[("teams", &waiting.join(", "))],
                                )
                            },
                            colors,
                        ));
                    }
                    if organiser && !closed && (game.team1_done || game.team2_done) {
                        let reset = |slot: Option<i32>, team: &str| {
                            (
                                admin(
                                    event,
                                    TourneyAdmin::FactionReset {
                                        match_id: m.id.clone(),
                                        game: game.game,
                                        slot,
                                    },
                                ),
                                t_args(
                                    "tournaments.faction.resetConfirm",
                                    &[("team", team), ("game", &game.game.to_string())],
                                ),
                            )
                        };
                        let sides = [
                            (1, game.team1_done, m.team1.as_deref()),
                            (2, game.team2_done, m.team2.as_deref()),
                        ];
                        line = line.child(
                            actions(colors)
                                .children(sides.into_iter().filter(|(_, done, _)| *done).map(
                                    |(slot, _, id)| {
                                        let team = name_of(event, id);
                                        let (command, question) = reset(Some(slot), &team);
                                        let core = d.core.clone();
                                        button(
                                            ("reset-faction-side", slot as usize),
                                            t_args("tournaments.faction.reset", &[("team", &team)]),
                                        )
                                        .disabled(busy)
                                        .on_click(
                                            move |_, window, cx| {
                                                let core = core.clone();
                                                let command = command.clone();
                                                shared::ask_confirm(
                                                    question.clone(),
                                                    false,
                                                    window,
                                                    cx,
                                                    move |_, cx| {
                                                        core.read(cx).dispatch(command.clone())
                                                    },
                                                );
                                            },
                                        )
                                    },
                                ))
                                .child({
                                    let (command, question) =
                                        reset(None, &t("tournaments.faction.bothSides"));
                                    confirm(
                                        "reset-factions",
                                        "tournaments.faction.resetBoth",
                                        question,
                                        command,
                                        busy,
                                        d.core,
                                    )
                                }),
                        );
                    }
                    line
                })),
        );
    }
    body
}

/// In the vetoes lists, a finished veto is a Result and a match that ended
/// without one is Closed. The web client's tags in `VetoesPanel`.
fn veto_tag(list: &str, m: &TourneyMatch) -> Option<&'static str> {
    if !list.starts_with("tournaments.vetoes.") {
        return None;
    }
    if m.veto.as_ref().is_some_and(|run| run.done) {
        Some("tournaments.vetoes.resultTag")
    } else if m.status == MatchStatus::Done {
        Some("tournaments.vetoes.closedTag")
    } else {
        None
    }
}

/// The series game by game: its map, "Map not picked yet", or the decider.
/// Without a faction veto only the games that have a map are listed. The web
/// client's games list in `VetoPanel`.
fn veto_games(event: &Tourney, m: &TourneyMatch, run: &MatchVeto, colors: &Tokens) -> Div {
    let map_of = |game: i32| {
        run.picks
            .iter()
            .find(|choice| choice.game == Some(game))
            .map(|choice| (choice.map.as_str(), false))
            .or_else(|| {
                run.decider
                    .as_ref()
                    .filter(|decider| decider.game == game)
                    .map(|decider| (decider.map.as_str(), true))
            })
    };
    let factions = m.faction_veto.as_ref().filter(|_| event.faction_veto_on());
    let count = m
        .best_of
        .max(run.picks.len() as i32 + i32::from(run.decider.is_some()))
        .max(factions.map_or(0, |run| run.games.len() as i32));
    let games = (1..=count)
        .filter(|game| map_of(*game).is_some() || factions.is_some())
        .collect::<Vec<_>>();
    stack(colors)
        .when(!games.is_empty(), |p| {
            p.child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(t("tournaments.veto.picked")),
            )
        })
        .children(games.into_iter().map(|game| {
            let label = t_args("tournaments.veto.game", &[("game", &game.to_string())]);
            let row = actions(colors).child(muted(label, colors).w(px(72.)));
            match map_of(game) {
                Some((map, decider)) => {
                    row.child(div().child(maps::map_name(event, map)))
                        .when(decider, |row| {
                            row.child(present::badge(
                                t("tournaments.veto.logDecider"),
                                colors.muted,
                                colors,
                            ))
                        })
                }
                None => row.child(muted(t("tournaments.veto.notPickedYet"), colors)),
            }
        }))
}

/// Every ban and pick in the order they were made, then the decider, the last
/// map standing. The web client's `vetoLog`.
fn veto_log(event: &Tourney, run: &MatchVeto, colors: &Tokens) -> Option<Div> {
    let mut log: Vec<(PoolAction, &VetoChoice)> = Vec::new();
    let (mut bans, mut picks) = (run.banned.iter(), run.picks.iter());
    let walked = if run.done {
        run.sequence.len()
    } else {
        (run.step_index.max(0) as usize).min(run.sequence.len())
    };
    for step in &run.sequence[..walked] {
        let choice = if step.action == PoolAction::Ban {
            bans.next()
        } else {
            picks.next()
        };
        if let Some(choice) = choice {
            log.push((step.action, choice));
        }
    }
    log.extend(bans.map(|choice| (PoolAction::Ban, choice)));
    log.extend(picks.map(|choice| (PoolAction::Pick, choice)));
    if log.is_empty() && run.decider.is_none() {
        return None;
    }
    let row = |number: String, act: String, by: String, map: String| {
        actions(colors)
            .child(muted(number, colors).w(px(20.)))
            .child(div().w(px(64.)).child(act))
            .child(muted(by, colors).w(px(120.)).truncate())
            .child(div().flex_1().child(map))
    };
    Some(
        stack(colors)
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(t("tournaments.veto.log")),
            )
            .children(log.into_iter().enumerate().map(|(i, (action, choice))| {
                let mut map = maps::map_name(event, &choice.map);
                if let Some(game) = choice.game.filter(|_| action == PoolAction::Pick) {
                    map = format!(
                        "{map} ({})",
                        t_args("tournaments.veto.game", &[("game", &game.to_string())])
                    );
                }
                row(
                    (i + 1).to_string(),
                    t(if action == PoolAction::Ban {
                        "tournaments.veto.logBan"
                    } else {
                        "tournaments.veto.logPick"
                    }),
                    name_of(event, Some(&choice.by)),
                    map,
                )
            }))
            .children(run.decider.as_ref().map(|decider| {
                row(
                    "★".into(),
                    t("tournaments.veto.logDecider"),
                    t("tournaments.veto.lastStanding"),
                    maps::map_name(event, &decider.map),
                )
            })),
    )
}

fn faction_name(faction: TourneyFaction) -> String {
    t(match faction {
        TourneyFaction::Uef => "tournaments.faction.uef",
        TourneyFaction::Aeon => "tournaments.faction.aeon",
        TourneyFaction::Cybran => "tournaments.faction.cybran",
        TourneyFaction::Seraphim => "tournaments.faction.seraphim",
    })
}

fn veto_statistics(event: &Tourney, d: &DetailContext<'_>) -> Option<Div> {
    if d.display.streamer {
        return None;
    }
    let mut bans = std::collections::BTreeMap::new();
    let mut picks = std::collections::BTreeMap::new();
    for run in event.matches.iter().filter_map(|m| m.veto.as_ref()) {
        for choice in &run.banned {
            *bans.entry(choice.map.as_str()).or_insert(0usize) += 1;
        }
        for id in run
            .picks
            .iter()
            .map(|p| p.map.as_str())
            .chain(run.decider.iter().map(|p| p.map.as_str()))
        {
            *picks.entry(id).or_insert(0usize) += 1;
        }
    }
    if bans.is_empty() && picks.is_empty() {
        return None;
    }
    Some(
        panel(d.colors)
            .child(heading(
                "tourney-veto-stats",
                t("tournaments.vetoes.statsTitle"),
            ))
            .children(
                [
                    ("tournaments.vetoes.mostBanned", bans),
                    ("tournaments.vetoes.mostPlayed", picks),
                ]
                .into_iter()
                .filter(|(_, rows)| !rows.is_empty())
                .map(|(key, rows)| {
                    let mut rows = rows.into_iter().collect::<Vec<_>>();
                    rows.sort_by_key(|(_, count)| std::cmp::Reverse(*count));
                    stack(d.colors)
                        .child(div().font_weight(FontWeight::SEMIBOLD).child(t(key)))
                        .children(rows.into_iter().take(5).map(|(id, count)| {
                            muted(format!("{} · {count}", maps::map_name(event, id)), d.colors)
                        }))
                }),
            ),
    )
}

/// Opens the score dialog: the organiser's `report`, which takes a forfeit, a
/// named winner and replay ids without demanding one per game, or the player's
/// `report_submit`, a running total with one replay id per new game that
/// counts once the other side confirms it. The web client's
/// `MatchReportDialog` and `ScoreSubmitDialog`.
pub(super) fn open_report(
    core: Entity<Core>,
    event_id: String,
    entry: TourneyMatch,
    organiser: bool,
    window: &mut Window,
    cx: &mut App,
) {
    let (names, mine) = core.read(cx).read(|state| {
        let event = state
            .tourney
            .open_event()
            .filter(|event| event.id == event_id);
        let name = |id: &Option<String>| {
            event
                .zip(id.as_deref())
                .and_then(|(event, id)| event.team(id).map(|team| (event, team)))
                .map(|(event, team)| team.display_name(&event.players))
                .filter(|name| !name.is_empty())
                .unwrap_or_else(|| t("tournaments.bracket.tbd"))
        };
        (
            [name(&entry.team1), name(&entry.team2)],
            event.and_then(|event| event.viewer.member_team_id.clone()),
        )
    });
    let floors = if organiser {
        [0, 0]
    } else {
        [
            entry
                .score1
                .unwrap_or(if entry.handicap > 0 { 1 } else { 0 }),
            entry.score2.unwrap_or(0),
        ]
    };
    let editor = cx.new(|cx| {
        let values = if organiser {
            [
                entry.score1.unwrap_or_default().max(0).to_string(),
                entry.score2.unwrap_or_default().max(0).to_string(),
                entry.replay_ids.join(", "),
                entry.draw_replay_ids.join(", "),
            ]
        } else {
            [
                floors[0].to_string(),
                floors[1].to_string(),
                String::new(),
                String::new(),
            ]
        };
        let placeholders = ["", "", "21534001, 21534050", "21534010"];
        let fields = [0, 1, 2, 3].map(|i| {
            let value = values[i].clone();
            let placeholder = placeholders[i];
            cx.new(|cx| {
                InputState::new(window, cx)
                    .default_value(value)
                    .placeholder(placeholder)
            })
        });
        let subscriptions = fields
            .iter()
            .map(|field| cx.subscribe(field, |_, _, _: &InputEvent, cx| cx.notify()))
            .collect();
        ReportEditor {
            core,
            event_id,
            entry,
            organiser,
            names,
            mine,
            floors,
            fields,
            games: Vec::new(),
            drawn: false,
            winner: None,
            forfeit: None,
            submitted: false,
            _subscriptions: subscriptions,
        }
    });
    let title = t(if organiser {
        "tournaments.match.report"
    } else {
        "tournaments.submit.title"
    });
    window.open_dialog(cx, move |dialog, window, _| {
        dialog
            .title(title.clone())
            .width(px(480.).min(window.viewport_size().width - px(32.)))
            .child(editor.clone())
    });
}

struct ReportEditor {
    core: Entity<Core>,
    event_id: String,
    entry: TourneyMatch,
    organiser: bool,
    /// The two sides' names, for the score fields and the team buttons.
    names: [String; 2],
    /// The viewer's team, to tell their own unanswered submission apart.
    mine: Option<String>,
    /// The lowest score each side may give: the confirmed one for a player.
    floors: [i32; 2],
    /// Scores, the organiser's replay ids and drawn replay ids.
    fields: [Entity<InputState>; 4],
    /// The player's replay id fields, one per new game, kept by index so
    /// lowering a score does not throw away what was pasted.
    games: Vec<Entity<InputState>>,
    /// Whether the player attaches replays of drawn games.
    drawn: bool,
    winner: Option<usize>,
    forfeit: Option<usize>,
    submitted: bool,
    _subscriptions: Vec<Subscription>,
}

/// Replay ids out of free text: runs of digits, split at commas, spaces and
/// line breaks.
fn replay_ids_of(text: &str) -> Vec<String> {
    text.split([',', ' ', '\n'])
        .filter_map(|value| {
            let digits = value
                .chars()
                .filter(char::is_ascii_digit)
                .collect::<String>();
            (!digits.is_empty()).then_some(digits)
        })
        .collect()
}

impl ReportEditor {
    fn score(&self, i: usize, cx: &App) -> Option<i32> {
        self.fields[i].read(cx).value().trim().parse::<i32>().ok()
    }

    /// How many new games the player's score adds, bounded by the series so a
    /// typed 1000 does not build a thousand fields.
    fn fresh(&self, cx: &App) -> usize {
        let added = self.score(0, cx).unwrap_or(self.floors[0])
            + self.score(1, cx).unwrap_or(self.floors[1])
            - self.floors[0]
            - self.floors[1];
        added.clamp(0, self.entry.best_of.max(0)) as usize
    }

    fn report(&self, cx: &App) -> Option<MatchReport> {
        if self.submitted {
            return None;
        }
        let text = |i: usize| self.fields[i].read(cx).value().to_string();
        let teams = [&self.entry.team1, &self.entry.team2];
        let (replay_ids, draw_replay_ids) = if self.organiser {
            (replay_ids_of(&text(2)), replay_ids_of(&text(3)))
        } else {
            let games = self
                .games
                .iter()
                .take(self.fresh(cx))
                .map(|field| {
                    field
                        .read(cx)
                        .value()
                        .chars()
                        .filter(char::is_ascii_digit)
                        .take(24)
                        .collect::<String>()
                })
                .collect::<Vec<_>>();
            let drawn = if self.drawn {
                replay_ids_of(&text(3)).into_iter().take(10).collect()
            } else {
                Vec::new()
            };
            (games, drawn)
        };
        let report = MatchReport {
            match_id: self.entry.id.clone(),
            score1: self.score(0, cx)?,
            score2: self.score(1, cx)?,
            replay_ids,
            draw_replay_ids,
            winner: self.winner.and_then(|i| teams[i].clone()),
            forfeit: self.forfeit.and_then(|i| teams[i].clone()),
        };
        self.core.read(cx).read(|state| {
            let event = state
                .tourney
                .open_event()
                .filter(|event| event.id == self.event_id)?;
            let entry = event
                .matches
                .iter()
                .find(|entry| entry.id == self.entry.id)?;
            (ready_write(&state.tourney)
                && if self.organiser {
                    event.may_report(entry) && report.is_submittable(entry)
                } else {
                    event.may_submit(entry) && report.is_player_submittable(entry)
                })
            .then_some(report)
        })
    }

    fn busy(&self, cx: &App) -> bool {
        self.core
            .read(cx)
            .read(|state| !ready_write(&state.tourney))
    }

    fn field(
        &self,
        key: &str,
        input: &Entity<InputState>,
        hint: Option<&str>,
        colors: &Tokens,
    ) -> Div {
        stack(colors)
            .child(div().child(t(key)))
            .child(
                Input::new(input)
                    .small()
                    .min_h(px(32.))
                    .text_size(crate::text_scale::body())
                    .aria_label(t(key)),
            )
            .children(hint.map(|hint| muted(t(hint), colors)))
    }

    fn team_choice(&self, winner: bool, cx: &Context<Self>) -> Stateful<Div> {
        let colors = tokens(cx);
        let (key, selected) = if winner {
            ("tournaments.report.winner", self.winner)
        } else {
            ("tournaments.report.forfeit", self.forfeit)
        };
        actions(colors)
            .id(key)
            .child(muted(t(key), colors))
            .children(self.names.iter().enumerate().map(|(i, name)| {
                button(("report-team", i), name.clone())
                    .selected(selected == Some(i))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let field = if winner {
                            &mut this.winner
                        } else {
                            &mut this.forfeit
                        };
                        *field = if *field == Some(i) { None } else { Some(i) };
                        cx.notify();
                    }))
            }))
    }
}

impl Render for ReportEditor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = tokens(cx).clone();
        let fresh = if self.organiser { 0 } else { self.fresh(cx) };
        while self.games.len() < fresh {
            let game = self.floors[0] + self.floors[1] + self.games.len() as i32 + 1;
            let placeholder = t_args(
                "tournaments.submit.replayFor",
                &[("game", &game.to_string())],
            );
            let field = cx.new(|cx| InputState::new(window, cx).placeholder(placeholder));
            self._subscriptions
                .push(cx.subscribe(&field, |_, _, _: &InputEvent, cx| cx.notify()));
            self.games.push(field);
        }
        let enabled = self.report(cx).is_some();
        let busy = self.busy(cx);
        let pending = self.entry.pending_report.clone();
        let score = |a: i32, b: i32| format!("{a}–{b}");
        let mut body = stack(&colors).child(muted(
            t_args(
                "tournaments.report.bestOf",
                &[("count", &self.entry.best_of.to_string())],
            ),
            &colors,
        ));
        if self.organiser {
            if let Some(report) = pending {
                let who = if report.by_name.is_empty() {
                    if self.entry.team1.as_deref() == Some(report.by_team.as_str()) {
                        self.names[0].clone()
                    } else {
                        self.names[1].clone()
                    }
                } else {
                    report.by_name.clone()
                };
                body = body.child(
                    actions(&colors)
                        .child(div().flex_1().child(t_args(
                            "tournaments.report.pending",
                            &[
                                ("score", &score(report.score1, report.score2)),
                                ("who", &who),
                            ],
                        )))
                        .children(
                            [
                                (true, "tournaments.report.acceptPending"),
                                (false, "tournaments.report.rejectPending"),
                            ]
                            .map(|(accept, key)| {
                                let button = button(key, t(key)).disabled(busy).on_click(
                                    cx.listener(move |this, _, window, cx| {
                                        this.submitted = true;
                                        this.core.read(cx).dispatch(TourneyWrite::AnswerReport {
                                            tournament_id: this.event_id.clone(),
                                            match_id: this.entry.id.clone(),
                                            accept,
                                        });
                                        window.close_dialog(cx);
                                    }),
                                );
                                if accept {
                                    button.primary()
                                } else {
                                    button
                                }
                            }),
                        ),
                );
            }
        } else {
            body = body.child(muted(
                format!(
                    "{} {}",
                    t_args(
                        "tournaments.submit.confirmed",
                        &[("score", &score(self.floors[0], self.floors[1]))],
                    ),
                    t("tournaments.submit.intro")
                ),
                &colors,
            ));
            if let Some(report) =
                pending.filter(|report| self.mine.as_deref() == Some(report.by_team.as_str()))
            {
                body = body.child(div().text_color(colors.color("warn-text")).child(t_args(
                    "tournaments.submit.yoursPending",
                    &[("score", &score(report.score1, report.score2))],
                )));
            }
        }
        body = body.child(div().flex().gap(colors.space(2)).children((0..2).map(|i| {
            stack(&colors)
                .flex_1()
                .child(div().truncate().child(self.names[i].clone()))
                .child(
                    Input::new(&self.fields[i])
                        .small()
                        .min_h(px(32.))
                        .text_size(crate::text_scale::body())
                        .aria_label(format!(
                            "{}: {}",
                            t(["tournaments.matches.team1", "tournaments.matches.team2"][i]),
                            self.names[i]
                        )),
                )
        })));
        if self.organiser {
            let bare_forfeit = self.forfeit.is_some()
                && self.winner.is_none()
                && self.score(0, cx) == Some(0)
                && self.score(1, cx) == Some(0);
            body = body
                .child(self.team_choice(false, cx))
                .when(bare_forfeit, |p| {
                    p.child(muted(t("tournaments.report.forfeitHint"), &colors))
                })
                .child(self.team_choice(true, cx))
                .child(muted(t("tournaments.report.winnerHint"), &colors))
                .child(self.field(
                    "tournaments.report.replayIds",
                    &self.fields[2],
                    Some("tournaments.report.replayIdsHint"),
                    &colors,
                ))
                .child(self.field(
                    "tournaments.report.drawReplayIds",
                    &self.fields[3],
                    Some("tournaments.report.drawReplayIdsHint"),
                    &colors,
                ));
        } else {
            body = if fresh == 0 {
                body.child(muted(t("tournaments.submit.raise"), &colors))
            } else {
                body.child(
                    stack(&colors)
                        .child(div().child(t("tournaments.report.replayIds")))
                        .children(self.games.iter().take(fresh).enumerate().map(|(i, field)| {
                            let game = self.floors[0] + self.floors[1] + i as i32 + 1;
                            Input::new(field)
                                .small()
                                .min_h(px(32.))
                                .text_size(crate::text_scale::body())
                                .aria_label(t_args(
                                    "tournaments.submit.replayFor",
                                    &[("game", &game.to_string())],
                                ))
                        }))
                        .child(muted(t("tournaments.submit.replayHint"), &colors)),
                )
            };
            body = body
                .child(
                    Checkbox::new("report-drawn")
                        .text_label(cx, t("tournaments.submit.draw"))
                        .checked(self.drawn)
                        .on_click(cx.listener(|this, checked: &bool, _, cx| {
                            this.drawn = *checked;
                            cx.notify();
                        })),
                )
                .when(self.drawn, |p| {
                    p.child(self.field(
                        "tournaments.report.drawReplayIds",
                        &self.fields[3],
                        Some("tournaments.report.drawReplayIdsHint"),
                        &colors,
                    ))
                });
        }
        let send = t(if busy {
            "tournaments.match.reporting"
        } else if self.organiser {
            "tournaments.match.submit"
        } else {
            "tournaments.submit.go"
        });
        body.child(
            actions(&colors)
                .justify_end()
                .child(
                    button("cancel-match-report", t("common.cancel"))
                        .on_click(|_, window, cx| window.close_dialog(cx)),
                )
                .child(
                    button("send-match-report", send)
                        .primary()
                        .disabled(!enabled)
                        .on_click(cx.listener(|this, _, window, cx| {
                            if let Some(report) = this.report(cx) {
                                this.submitted = true;
                                let tournament_id = this.event_id.clone();
                                this.core.read(cx).dispatch(if this.organiser {
                                    TourneyWrite::DecideReport {
                                        tournament_id,
                                        report,
                                    }
                                } else {
                                    TourneyWrite::SubmitReport {
                                        tournament_id,
                                        report,
                                    }
                                });
                                window.close_dialog(cx);
                            }
                        })),
                ),
        )
    }
}

#[cfg(test)]
mod remainder_tests {
    use super::*;
    use std::prelude::rust_2021::test;

    #[test]
    fn tournament_veto_requires_the_same_choice_at_the_same_step() {
        let map = |step, id: &str| ArmedVeto::Map(step, PoolAction::Ban, "team".into(), id.into());
        let mut armed = None;
        assert!(!arm_or_confirm(&mut armed, &map(0, "a")));
        assert!(!arm_or_confirm(&mut armed, &map(0, "b")));
        assert!(!arm_or_confirm(&mut armed, &map(1, "b")));
        assert!(arm_or_confirm(&mut armed, &map(1, "b")));
        assert!(armed.is_none());
    }
}

#[cfg(test)]
mod report_tests {
    use super::replay_ids_of;
    use std::prelude::rust_2021::test;

    #[test]
    fn replay_ids_are_runs_of_digits() {
        assert_eq!(
            replay_ids_of("21534001, 21534050\n#21534060 x"),
            ["21534001", "21534050", "21534060"]
        );
        assert!(replay_ids_of(" , ").is_empty());
    }
}
