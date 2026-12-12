use faf_domain::state::PlayerSummary;
use gpui_kit::component::scroll::ScrollableElement;

use super::*;

struct Row {
    id: String,
    place: String,
    name: String,
    player: Option<(Option<i32>, Option<PlayerSummary>)>,
    champion: bool,
    numeric: Vec<String>,
    result: String,
}

pub(super) fn render(event: &Tourney, state: &TourneyState, d: &DetailContext<'_>) -> Div {
    let colors = d.colors;
    if d.display.streamer {
        return panel(colors).child(muted(t("tournaments.display.standingsHidden"), colors));
    }
    if event.imported && (!event.imported_groups.is_empty() || !event.imported_standings.is_empty())
    {
        let mut body = stack(colors);
        for (index, group) in event.imported_groups.iter().enumerate() {
            let columns = [
                "tournaments.standings.winLoss",
                "tournaments.standings.games",
            ];
            let rows = group
                .rows
                .iter()
                .enumerate()
                .map(|(index, row)| Row {
                    id: index.to_string(),
                    place: (index + 1).to_string(),
                    name: row.name.clone(),
                    player: None,
                    champion: false,
                    numeric: vec![
                        format!("{}–{}", row.wins, row.losses),
                        format!("{}–{}", row.games_won, row.games_lost),
                    ],
                    result: String::new(),
                })
                .collect();
            body = body.child(table(
                ("imported-group", index),
                group.name.clone(),
                "tournaments.standings.player",
                &columns,
                None,
                rows,
                d,
            ));
        }
        if !event.imported_standings.is_empty() {
            let rows = event
                .imported_standings
                .iter()
                .enumerate()
                .map(|(index, row)| Row {
                    id: index.to_string(),
                    place: row.rank.to_string(),
                    name: row.name.clone(),
                    player: None,
                    champion: false,
                    numeric: Vec::new(),
                    result: String::new(),
                })
                .collect();
            body = body.child(
                table(
                    "imported-final",
                    t("tournaments.standings.finalPlacings"),
                    "tournaments.standings.player",
                    &[],
                    None,
                    rows,
                    d,
                )
                .child(muted(t("tournaments.standings.placingsNote"), colors)),
            );
        }
        return body;
    }

    let rows = event.standings();
    if event.standings_kind() == StandingsKind::None || rows.is_empty() {
        return panel(colors).child(muted(t("tournaments.standings.none"), colors));
    }
    if event.standings_kind() != StandingsKind::Swiss {
        return from_standings(
            "standings-main",
            t("tournaments.section.standings"),
            event,
            rows,
            state,
            d,
        );
    }

    let mut body = stack(colors);
    let divisions = presentation::swiss_divisions(event);
    if divisions > 0 {
        body = body.children(tiebreak(event, colors));
        for number in 1..=divisions {
            let own = presentation::division_event(event, number);
            let rows = own.standings();
            if !rows.is_empty() {
                body = body.child(from_standings(
                    ("swiss-standings-division", number as usize),
                    division_label(number),
                    &own,
                    rows,
                    state,
                    d,
                ));
            }
        }
        return body;
    }
    if let Some(playoffs) = event
        .playoffs
        .as_ref()
        .filter(|p| p.built && !p.field.is_empty())
    {
        let mut view = event.clone();
        view.bracket_kind = if playoffs.double {
            BracketKind::Double
        } else {
            BracketKind::Single
        };
        view.teams.retain(|team| playoffs.field.contains(&team.id));
        view.matches
            .retain(|entry| entry.bracket != BracketSide::Swiss);
        let rows = view.standings();
        if !rows.is_empty() {
            body = body.child(from_standings(
                "playoff-standings",
                t("tournaments.standings.playoffTitle"),
                &view,
                rows,
                state,
                d,
            ));
        }
    }
    let cut_to = event
        .playoffs
        .as_ref()
        .map(|p| p.cut_to)
        .or_else(|| event.stage_two_plan.as_ref().map(|p| p.cut_to))
        .unwrap_or(0);
    body.children(swiss::cut_label(event.swiss_cuts).map(|note| muted(note, colors)))
        .when(cut_to > 0, |body| {
            body.child(muted(
                numbered("tournaments.standings.throughToPlayoffs", "count", cut_to),
                colors,
            ))
        })
        .children(tiebreak(event, colors))
        .child(from_standings(
            "swiss-standings",
            t("tournaments.standings.swissTitle"),
            event,
            rows,
            state,
            d,
        ))
}

fn tiebreak(event: &Tourney, colors: &Tokens) -> Option<Div> {
    (event.swiss_tiebreak == SwissTiebreak::Beaten)
        .then(|| muted(t("tournaments.playoffs.tiebreakBeaten"), colors))
}

fn from_standings(
    id: impl Into<ElementId>,
    title: String,
    event: &Tourney,
    rows: Vec<Standing>,
    state: &TourneyState,
    d: &DetailContext<'_>,
) -> Div {
    let kind = event.standings_kind();
    let beaten = kind == StandingsKind::Swiss && rows.iter().any(|row| row.beaten.is_some());
    let columns = match kind {
        StandingsKind::Swiss => {
            let mut keys = vec![
                "tournaments.standings.wins",
                "tournaments.standings.losses",
                "tournaments.standings.gameDiff",
            ];
            if beaten {
                keys.push("tournaments.standings.beaten");
            }
            keys
        }
        StandingsKind::Points => vec!["tournaments.standings.points"],
        _ => Vec::new(),
    };
    let cuts = event.swiss_cuts;
    // A team an organiser withdrew from the Swiss keeps its row and record and
    // says why it plays no more rounds, as the web's `StandingsTable`.
    let withdrawn_after = |team_id: &str| event.team(team_id).and_then(|team| team.withdrawn_after);
    let with_status = kind == StandingsKind::Swiss
        && (cuts.rounds().is_some()
            || rows
                .iter()
                .any(|row| withdrawn_after(&row.team_id).is_some()));
    let last_col = if with_status {
        Some("tournaments.standings.status")
    } else if matches!(kind, StandingsKind::Swiss | StandingsKind::Points) {
        None
    } else {
        Some("tournaments.standings.result")
    };
    let rows = rows
        .into_iter()
        .map(|row| {
            let mut numeric = Vec::new();
            if kind == StandingsKind::Swiss {
                numeric.extend([
                    row.wins.to_string(),
                    row.losses.to_string(),
                    if row.game_diff > 0 {
                        format!("+{}", row.game_diff)
                    } else {
                        row.game_diff.to_string()
                    },
                ]);
                if beaten {
                    numeric.push(row.beaten.unwrap_or(0).to_string());
                }
            } else if kind == StandingsKind::Points {
                numeric.push(row.wins.to_string());
            }
            let player = (event.team_size == 1)
                .then(|| event.team(&row.team_id))
                .flatten()
                .and_then(|team| team.player_ids.first())
                .and_then(|id| event.player(id));
            let name = player.map_or_else(
                || name_of(event, Some(&row.team_id)),
                |player| player.name.clone(),
            );
            let champion = row.outcome == StandingOutcome::Champion;
            let result = if let Some(round) = withdrawn_after(&row.team_id).filter(|_| with_status)
            {
                t_args(
                    "tournaments.standings.withdrawn",
                    &[("round", &round.to_string())],
                )
            } else if with_status {
                cut_status(cuts, &row)
            } else {
                outcome(&row.outcome)
            };
            Row {
                id: row.team_id,
                place: row
                    .place
                    .map_or_else(|| t("tournaments.standings.unplaced"), |n| n.to_string()),
                name,
                player: player.map(|player| (player.faf_id, state.profile_of(player).cloned())),
                champion,
                numeric,
                result,
            }
        })
        .collect();
    table(
        id,
        title,
        if event.team_size == 1 {
            "tournaments.standings.player"
        } else {
            "tournaments.standings.team"
        },
        &columns,
        last_col,
        rows,
        d,
    )
}

fn outcome(outcome: &StandingOutcome) -> String {
    t(match outcome {
        StandingOutcome::Champion => "tournaments.standings.champion",
        StandingOutcome::StillIn => "tournaments.standings.stillIn",
        StandingOutcome::LostFinal => "tournaments.standings.lostFinal",
        StandingOutcome::WonThirdPlace => "tournaments.standings.wonThirdPlace",
        StandingOutcome::LostThirdPlace => "tournaments.standings.lostThirdPlace",
        StandingOutcome::Placed => "tournaments.standings.placed",
        StandingOutcome::Swiss => return String::new(),
        StandingOutcome::OutIn { bracket, round } => {
            let key = match bracket {
                BracketSide::Winners => "tournaments.bracket.winners",
                BracketSide::Losers => "tournaments.bracket.losers",
                BracketSide::GrandFinal => "tournaments.bracket.grandFinal",
                BracketSide::ThirdPlace => "tournaments.bracket.thirdPlace",
                BracketSide::Swiss => "tournaments.bracket.swiss",
                BracketSide::FreeForAll => "tournaments.bracket.freeForAll",
                BracketSide::Decider => "tournaments.bracket.decider",
                BracketSide::QualifierWinners => "tournaments.bracket.qualifierWinners",
                BracketSide::QualifierLosers => "tournaments.bracket.qualifierLosers",
            };
            return t_args(
                "tournaments.standings.outIn",
                &[("round", &t(key)), ("number", &round.to_string())],
            );
        }
    })
}

fn cut_status(cuts: SwissCuts, row: &Standing) -> String {
    if cuts.wins > 0 && row.wins >= cuts.wins {
        return t("tournaments.standings.qualified");
    }
    if cuts.losses > 0 && row.losses >= cuts.losses {
        return t("tournaments.standings.eliminated");
    }
    [
        (cuts.wins > 0).then(|| {
            t_count(
                "tournaments.standings.moreWins",
                i64::from(cuts.wins - row.wins),
            )
        }),
        (cuts.losses > 0).then(|| {
            t_count(
                "tournaments.standings.lossesLeft",
                i64::from(cuts.losses - row.losses),
            )
        }),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join(" · ")
}

fn table(
    id: impl Into<ElementId>,
    title: String,
    name_key: &str,
    metrics: &[&str],
    result_key: Option<&'static str>,
    rows: Vec<Row>,
    d: &DetailContext<'_>,
) -> Div {
    let colors = d.colors;
    let core = d.core.clone();
    let len = rows.len();
    let result_width = result_key.map_or(0., |_| {
        let longest = rows
            .iter()
            .map(|row| row.result.chars().count())
            .max()
            .unwrap_or(0);
        (longest as f32 * 7.5 + 12.).clamp(148., 300.)
    });
    let width = 210. + metrics.len() as f32 * 74. + result_width;
    let palette = colors.clone();
    let cell = |text: String, width| div().w(px(width)).flex_none().truncate().child(text);
    let labels = div()
        .flex()
        .items_center()
        .gap(colors.space(2))
        .h(px(32.))
        .px(colors.space(2))
        .bg(colors.surface_raised)
        .text_size(px(12.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(colors.muted)
        .child(cell(t("tournaments.standings.place"), 54.))
        .child(div().flex_1().min_w_0().child(t(name_key)))
        .children(metrics.iter().map(|key| {
            cell(t(key), 66.)
                .text_right()
                .id(SharedString::from((*key).to_owned()))
                .role(Role::ColumnHeader)
                .aria_label(t(key))
                .when(*key == "tournaments.standings.beaten", |cell| {
                    cell.tooltip(|window, cx| {
                        gpui_kit::component::tooltip::Tooltip::new(t(
                            "tournaments.standings.beatenHint",
                        ))
                        .build(window, cx)
                    })
                })
        }))
        .children(result_key.map(|key| cell(t(key), result_width)));
    panel(colors).child(
        div()
            .id(id)
            .role(Role::Table)
            .aria_label(title.clone())
            .flex()
            .flex_col()
            .gap(colors.space(2))
            .child(heading("standings-heading", title))
            .child(
                div()
                    .min_w_0()
                    .child(
                        div()
                            .min_w(px(width))
                            .flex()
                            .flex_col()
                            .child(labels)
                            .child(
                                uniform_list("standings-rows", len, move |range, _, cx| {
                                    range
                                        .map(|index| {
                                            let row = &rows[index];
                                            let medal = match row.place.as_str() {
                                                "1" => Some(palette.color("league-gold")),
                                                "2" => Some(palette.color("league-silver")),
                                                "3" => Some(palette.color("league-bronze")),
                                                _ => None,
                                            };
                                            div()
                                                .id((
                                                    ElementId::from("standing"),
                                                    SharedString::from(row.id.clone()),
                                                ))
                                                .role(Role::Row)
                                                .aria_label(
                                                    [row.place.as_str(), row.name.as_str()]
                                                        .into_iter()
                                                        .chain(
                                                            row.numeric.iter().map(String::as_str),
                                                        )
                                                        .chain(std::iter::once(row.result.as_str()))
                                                        .filter(|value| !value.is_empty())
                                                        .collect::<Vec<_>>()
                                                        .join(" · "),
                                                )
                                                .flex()
                                                .items_center()
                                                .w_full()
                                                .h(px(38.))
                                                .px(palette.space(2))
                                                .gap(palette.space(2))
                                                .border_t_1()
                                                .border_color(palette.border)
                                                .hover(|row| row.bg(palette.surface_hover))
                                                .child(
                                                    div().w(px(54.)).flex_none().child(
                                                        div()
                                                            .flex()
                                                            .items_center()
                                                            .justify_center()
                                                            .w(px(24.))
                                                            .h(px(22.))
                                                            .rounded(palette.radius("sm"))
                                                            .text_color(palette.muted)
                                                            .when_some(medal, |rank, tone| {
                                                                rank.text_color(tone)
                                                                    .bg(tone.opacity(0.12))
                                                                    .font_weight(
                                                                        FontWeight::SEMIBOLD,
                                                                    )
                                                            })
                                                            .child(row.place.clone()),
                                                    ),
                                                )
                                                .child(
                                                    div()
                                                        .flex_1()
                                                        .min_w_0()
                                                        .truncate()
                                                        .when(row.champion, |cell| {
                                                            cell.font_weight(FontWeight::SEMIBOLD)
                                                        })
                                                        .child(
                                                            if let Some((faf_id, profile)) =
                                                                &row.player
                                                            {
                                                                shared::entrant_name(
                                                                    "standing-player",
                                                                    &row.name,
                                                                    *faf_id,
                                                                    profile.as_ref(),
                                                                    &core,
                                                                    cx,
                                                                )
                                                            } else {
                                                                div()
                                                                    .truncate()
                                                                    .child(row.name.clone())
                                                                    .into_any_element()
                                                            },
                                                        ),
                                                )
                                                .children(row.numeric.iter().map(|value| {
                                                    cell(value.clone(), 66.).text_right()
                                                }))
                                                .children(result_key.map(|_| {
                                                    cell(row.result.clone(), result_width)
                                                }))
                                        })
                                        .collect::<Vec<_>>()
                                })
                                .h(px((len as f32 * 38.).min(456.))),
                            ),
                    )
                    .overflow_x_scrollbar()
                    .id("standings-scroll"),
            ),
    )
}
