use super::*;
use faf_domain::state::PlayerSummary;
use presentation::{
    bye, bye_team, opening_pairs, order_swiss, pairing_problems, planned_swiss_rounds, record_of,
    record_pair, records_before, swiss_group,
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Round {
    All,
    Final,
    /// The deciders teams level on record play for a place in the final.
    Deciders,
    Swiss(i32),
}

struct SwissMatch {
    id: String,
    sides: [String; 2],
    /// Solo entrants with a FAF profile, drawn as the player chip.
    players: [Option<(Option<i32>, PlayerSummary)>; 2],
    score: String,
    status: String,
    record: Option<String>,
    is_bye: bool,
    winner: Option<usize>,
    live: bool,
    replays: Vec<(usize, i32)>,
    owed: i32,
    title: String,
}

pub(super) fn cut_label(cuts: SwissCuts) -> Option<String> {
    let key = match (cuts.wins > 0, cuts.losses > 0) {
        (true, true) => "tournaments.swiss.cutBoth",
        (true, false) => "tournaments.swiss.cutWins",
        (false, true) => "tournaments.swiss.cutLosses",
        _ => return None,
    };
    Some(t_args(
        key,
        &[
            ("wins", &cuts.wins.to_string()),
            ("losses", &cuts.losses.to_string()),
        ],
    ))
}

pub(super) fn render(
    event: &Tourney,
    state: &TourneyState,
    d: &DetailContext<'_>,
    organiser: bool,
    playoffs: bool,
    cx: &App,
) -> Div {
    let colors = d.colors;
    let played = event
        .matches
        .iter()
        .filter(|entry| entry.bracket == BracketSide::Swiss)
        .map(|entry| entry.round)
        .max()
        .unwrap_or(0);
    let planned = planned_swiss_rounds(event).max(played);
    let final_exists = !playoffs
        && event
            .matches
            .iter()
            .any(|entry| entry.bracket == BracketSide::GrandFinal);
    // Teams level on record for a place in the final play for it first. They
    // used to read as a winners bracket and be drawn as a playoff tree.
    let deciders_exist = !playoffs
        && event
            .matches
            .iter()
            .any(|entry| entry.bracket == BracketSide::Decider);
    let latest = if final_exists {
        Round::Final
    } else if deciders_exist {
        Round::Deciders
    } else if played > 0 {
        Round::Swiss(played)
    } else {
        Round::All
    };
    let chosen =
        d.ui.read(cx)
            .bracket
            .swiss_round
            .filter(|round| match round {
                Round::All => true,
                Round::Final => final_exists,
                Round::Deciders => deciders_exist,
                Round::Swiss(number) => *number <= played,
            })
            .unwrap_or(latest);
    let label = |round| match round {
        Round::All => t("tournaments.bracket.allRounds"),
        Round::Final => t("tournaments.swiss.final"),
        Round::Deciders => t("tournaments.bracket.decider"),
        Round::Swiss(round) => numbered("tournaments.bracket.round", "round", round),
    };
    let toolbar = actions(colors)
        .gap(colors.space(3))
        .child(heading(
            "swiss-rounds-heading",
            t(if playoffs {
                "tournaments.swiss.stage"
            } else {
                "tournaments.bracket.swiss"
            }),
        ))
        .children(cut_label(event.swiss_cuts).map(|label| muted(label, colors).text_size(px(12.))))
        .child(div().flex_1());
    let mut body = panel(colors);
    if played > 0 || final_exists || deciders_exist {
        body = body.child(
            toolbar.child(
                actions(colors)
                    .id("swiss-round-nav")
                    .role(Role::Navigation)
                    .aria_label(t("tournaments.bracket.roundNav"))
                    .p(px(2.))
                    .gap(px(2.))
                    .rounded(colors.radius("md"))
                    .bg(colors.bg)
                    .children(
                        std::iter::once(Round::All)
                            .chain((1..=played).map(Round::Swiss))
                            .chain(deciders_exist.then_some(Round::Deciders))
                            .chain(final_exists.then_some(Round::Final))
                            .map(|round| {
                                let ui = d.ui.clone();
                                let id = match round {
                                    Round::All => 0,
                                    Round::Final => usize::MAX,
                                    Round::Deciders => usize::MAX - 1,
                                    Round::Swiss(n) => n as usize,
                                };
                                button(("swiss-round-tab", id), label(round))
                                    .h(px(28.))
                                    .ghost()
                                    .selected(round == chosen)
                                    .when(round == chosen, |tab| tab.bg(colors.surface_hover))
                                    .on_click(move |_, _, cx| {
                                        ui.update(cx, |ui, cx| {
                                            ui.bracket.swiss_round = Some(round);
                                            App::notify(cx, ui.owner.entity_id());
                                        })
                                    })
                            }),
                    )
                    .when(chosen == Round::All && played > 0, |row| {
                        row.child(muted(
                            t_count("tournaments.bracket.roundCount", i64::from(played)),
                            colors,
                        ))
                    }),
            ),
        );
    } else {
        body = body.child(toolbar);
    }
    if final_exists && matches!(chosen, Round::All | Round::Final) {
        body = body.child(round_block(
            event,
            Round::Final,
            label(Round::Final),
            state,
            d,
            organiser,
        ));
    }
    if deciders_exist && matches!(chosen, Round::All | Round::Deciders) {
        body = body.child(round_block(
            event,
            Round::Deciders,
            label(Round::Deciders),
            state,
            d,
            organiser,
        ));
    }
    if chosen == Round::All
        && event.status == TourneyStatus::Running
        && !presentation::swiss_shows_bracket(event)
        && !playoffs
        && !final_exists
    {
        for round in ((played + 1)..=planned).rev() {
            body = body.child(round_block(
                event,
                Round::Swiss(round),
                label(Round::Swiss(round)),
                state,
                d,
                organiser,
            ));
        }
    }
    for round in (1..=played).rev() {
        if chosen == Round::All || chosen == Round::Swiss(round) {
            let title = if event.swiss_cuts.rounds().is_some() {
                label(Round::Swiss(round))
            } else {
                t_args(
                    "tournaments.swiss.roundOf",
                    &[
                        ("round", &round.to_string()),
                        ("total", &planned.to_string()),
                    ],
                )
            };
            body = body.child(round_block(
                event,
                Round::Swiss(round),
                title,
                state,
                d,
                organiser,
            ));
        }
    }
    body.when(
        played == 0 && !final_exists && !deciders_exist && event.status != TourneyStatus::Running,
        |body| body.child(muted(t("tournaments.bracket.notDrawn"), colors)),
    )
}

fn round_block(
    event: &Tourney,
    round: Round,
    title: String,
    state: &TourneyState,
    d: &DetailContext<'_>,
    organiser: bool,
) -> Stateful<Div> {
    let (side, number) = match round {
        Round::Final => (BracketSide::GrandFinal, 1),
        Round::Deciders => (BracketSide::Decider, 1),
        Round::Swiss(number) => (BracketSide::Swiss, number),
        Round::All => unreachable!(),
    };
    let colors = d.colors;
    let mut entries = event
        .matches
        .iter()
        .filter(|entry| {
            entry.bracket == side
                && (matches!(round, Round::Final | Round::Deciders) || entry.round == number)
        })
        .collect::<Vec<_>>();
    let records = records_before(&event.matches, number);
    order_swiss(&mut entries, &records);
    let count = entries.len();
    let best_of = entries
        .first()
        .map(|entry| entry.best_of)
        .unwrap_or_else(|| match event.plan {
            Some(MatchPlan::Swiss {
                best_of,
                final_best_of,
                ..
            }) => {
                if round == Round::Final {
                    final_best_of
                } else {
                    best_of
                }
            }
            _ => 3,
        });
    let mut body = stack(colors)
        .gap(colors.space(2))
        .id((side.as_wire(), number as usize))
        .child(
            actions(colors)
                .child(heading("swiss-round-title", title.to_uppercase()).text_size(px(12.)))
                .child(
                    muted(
                        numbered("tournaments.matches.bestOf", "count", best_of),
                        colors,
                    )
                    .text_size(px(12.)),
                )
                .child(div().flex_1())
                .child(pools::round_tools(
                    event,
                    (side, number),
                    &title,
                    best_of,
                    state,
                    d,
                    organiser,
                )),
        );
    if count == 0 {
        return body
            .child(muted(t("tournaments.swiss.notStarted"), colors))
            .when(organiser && event.veto.enabled, |body| {
                body.child(muted(t("tournaments.swiss.prepHint"), colors))
            });
    }
    let unchecked = entries
        .iter()
        .any(|entry| event.may_set_match_best_of(entry));
    if organiser && unchecked && event.may_set_round_best_of(side, number) {
        let division = event
            .teams
            .first()
            .map(|team| team.division)
            .filter(|num| *num > 0 && event.divisions > 1);
        body = body.child(actions(colors).child(pools::best_of(
            event,
            best_of,
            |best_of| TourneyAdmin::RoundBestOf {
                bracket: side,
                round: number,
                best_of,
                division,
            },
            !ready_write(state),
            d,
        )));
    }
    let grouped = side == BracketSide::Swiss && number > 1 && !d.display.streamer;
    let mut last = None;
    let rows = entries
        .into_iter()
        .map(|entry| {
            let is_bye = bye(entry);
            let record = if is_bye {
                let who = bye_team(entry);
                (grouped).then(|| record_of(&records, who).to_string())
            } else if grouped && entry.team1.is_some() && entry.team2.is_some() {
                let group = swiss_group(&records, entry);
                let (a, b) = record_pair(&records, entry);
                let text = if a != b {
                    Some(format!("{a} {} {b}", t("tournaments.swiss.vs")))
                } else if Some(group) != last {
                    last = Some(group);
                    Some(group.to_string())
                } else {
                    None
                };
                text
            } else {
                None
            };
            let card = elimination::Card::for_match(event, entry, state, d);
            let status = if is_bye {
                t("tournaments.swiss.freeWin")
            } else if never_played(event, entry) {
                t("tournaments.bracket.notPlayed")
            } else if entry.status == MatchStatus::Live && !d.display.masked(entry) {
                t("tournaments.swiss.live")
            } else {
                matches::status(event, entry, d.display)
            };
            let masked = d.display.masked(entry);
            let players = if is_bye {
                [None, None]
            } else {
                card.players.clone()
            };
            let (sides, score) = if is_bye {
                (
                    [name_of(event, bye_team(entry)), String::new()],
                    t("tournaments.swiss.bye"),
                )
            } else if masked {
                (card.sides, t("tournaments.display.hidden"))
            } else if let [Some(a), Some(b)] = card.scores {
                (card.sides, format!("{a} : {b}"))
            } else {
                (card.sides, t("tournaments.swiss.vs"))
            };
            let replays = if masked {
                Vec::new()
            } else {
                entry
                    .replay_ids
                    .iter()
                    .chain(&entry.draw_replay_ids)
                    .enumerate()
                    .filter_map(|(index, id)| {
                        elimination::replay_uid(id).map(|uid| (index + 1, uid))
                    })
                    .collect()
            };
            SwissMatch {
                id: entry.id.clone(),
                sides,
                players,
                score,
                status,
                record,
                is_bye,
                winner: card.winner_slot,
                live: !masked && entry.status == MatchStatus::Live,
                replays,
                owed: if masked {
                    0
                } else {
                    matches::owed(event, entry)
                },
                title: matches::round_label(entry),
            }
        })
        .collect::<Vec<_>>();
    let record_width = if rows
        .iter()
        .any(|row| row.record.as_ref().is_some_and(|r| r.contains(' ')))
    {
        94.
    } else {
        48.
    };
    let palette = colors.clone();
    let ui = d.ui.clone();
    let core = d.core.clone();
    let event_id = event.id.clone();
    body.child(
        uniform_list("swiss-round-matches", count, move |range, _, cx| {
            range
                .map(|i| {
                    let SwissMatch {
                        id,
                        sides,
                        players,
                        score,
                        status,
                        record,
                        is_bye,
                        winner,
                        live,
                        replays,
                        owed,
                        title,
                    } = &rows[i];
                    let is_bye = *is_bye;
                    let ui = ui.clone();
                    let core = core.clone();
                    let event_id = event_id.clone();
                    let title = title.clone();
                    div()
                        .id((
                            ElementId::from("swiss-match"),
                            SharedString::from(id.clone()),
                        ))
                        .role(Role::ListItem)
                        .flex()
                        .h(px(42.))
                        .w_full()
                        .items_center()
                        .gap(palette.space(2))
                        .px(palette.space(2))
                        .border_t_1()
                        .border_color(palette.border)
                        .when(*live, |row| row.bg(palette.warn.opacity(0.08)))
                        .hover(|row| row.bg(palette.surface_hover))
                        .when(grouped, |row| {
                            row.child(div().w(px(record_width)).flex_none().children(
                                record.as_ref().map(|record| {
                                    muted(record.clone(), &palette)
                                        .px(palette.space(1))
                                        .rounded(palette.radius("sm"))
                                        .bg(palette.surface_raised)
                                        .text_size(px(11.))
                                }),
                            ))
                        })
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(palette.space(2))
                                .flex_1()
                                .min_w_0()
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .truncate()
                                        .text_right()
                                        .when(*winner == Some(0), |name| {
                                            name.font_weight(FontWeight::SEMIBOLD)
                                        })
                                        .when(players[0].is_some(), |name| {
                                            name.flex().justify_end()
                                        })
                                        .child(match &players[0] {
                                            Some((faf_id, profile)) => shared::entrant_name(
                                                ("swiss-player", 0usize),
                                                &sides[0],
                                                *faf_id,
                                                Some(profile),
                                                &core,
                                                cx,
                                            ),
                                            None => sides[0].clone().into_any_element(),
                                        }),
                                )
                                .child(
                                    muted(score.clone(), &palette)
                                        .flex_none()
                                        .w(px(66.))
                                        .text_center()
                                        .text_size(px(12.))
                                        .bg(palette.surface_raised)
                                        .rounded(palette.radius("sm"))
                                        .truncate(),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .truncate()
                                        .when(*winner == Some(1), |name| {
                                            name.font_weight(FontWeight::SEMIBOLD)
                                        })
                                        .child(match &players[1] {
                                            Some((faf_id, profile)) => shared::entrant_name(
                                                ("swiss-player", 1usize),
                                                &sides[1],
                                                *faf_id,
                                                Some(profile),
                                                &core,
                                                cx,
                                            ),
                                            None => sides[1].clone().into_any_element(),
                                        }),
                                ),
                        )
                        .child(
                            muted(status.clone(), &palette)
                                .text_size(px(11.))
                                .max_w(px(84.))
                                .truncate(),
                        )
                        .children(elimination::replay_menu(replays, &core))
                        .when(!is_bye, |row| {
                            let id = id.clone();
                            row.child(
                                button(
                                    "swiss-match-details",
                                    if *owed > 0 {
                                        t_count("tournaments.matches.yourVeto", i64::from(*owed))
                                    } else {
                                        t("tournaments.matches.details")
                                    },
                                )
                                .on_click(move |_, window, cx| {
                                    matches::open_details(
                                        core.clone(),
                                        ui.clone(),
                                        event_id.clone(),
                                        id.clone(),
                                        title.clone(),
                                        window,
                                        cx,
                                    )
                                }),
                            )
                        })
                })
                .collect::<Vec<_>>()
        })
        .h(px((42. * count as f32).min(486.))),
    )
}

pub(super) fn round_one_button(
    event: &Tourney,
    state: &TourneyState,
    d: &DetailContext<'_>,
) -> Div {
    let core = d.core.clone();
    let event_id = event.id.clone();
    panel(d.colors).child(
        actions(d.colors).child(
            button("swiss-round-one-editor", t("tournaments.roundOne.title"))
                .disabled(!ready_write(state))
                .on_click(move |_, window, cx| {
                    let pairs = core.read(cx).read(|state| {
                        state
                            .tourney
                            .open_event()
                            .filter(|event| event.id == event_id)
                            .map(opening_pairs)
                    });
                    let Some(pairs) = pairs else { return };
                    let form = cx.new(|cx| {
                        let updates =
                            cx.subscribe(&core, |_, _, change: &crate::core::StateChanged, cx| {
                                if change.touches(crate::core::Slice::Tourney) {
                                    cx.notify();
                                }
                            });
                        RoundOne {
                            core: core.clone(),
                            id: event_id.clone(),
                            pairs,
                            _updates: updates,
                        }
                    });
                    window.open_dialog(cx, move |dialog, window, _| {
                        dialog
                            .title(t("tournaments.roundOne.title"))
                            .width(px(560.).min(window.viewport_size().width - px(32.)))
                            .child(form.clone())
                    });
                }),
        ),
    )
}

struct RoundOne {
    core: Entity<Core>,
    id: String,
    pairs: Vec<(String, String)>,
    _updates: Subscription,
}

impl Render for RoundOne {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = crate::theme::tokens(cx);
        self.core.read(cx).read(|state| {
            let s = &state.tourney;
            let Some(event) = s.open_event().filter(|event| {
                event.id == self.id
                    && event.viewer.organiser
                    && (event.status == TourneyStatus::Drafted || event.round_one_open)
            }) else {
                return div().child(muted(t("tournaments.bracket.notDrawn"), colors));
            };
            let eligible = |id: &str| event.team(id).is_some();
            let (twice, missing) = pairing_problems(event, &self.pairs);
            let names = |ids: &[&str]| {
                ids.iter()
                    .map(|id| name_of(event, Some(id)))
                    .collect::<Vec<_>>()
                    .join(", ")
            };
            let warning = |key, ids: &[&str]| {
                (!ids.is_empty()).then(|| {
                    div()
                        .text_color(colors.color("warn-text"))
                        .child(t_args(key, &[("names", &names(ids))]))
                })
            };
            let bye = (event.teams.len() % 2 == 1)
                .then(|| {
                    event.teams.iter().find(|team| {
                        !self
                            .pairs
                            .iter()
                            .any(|(a, b)| a == &team.id || b == &team.id)
                    })
                })
                .flatten();
            let options = event
                .teams
                .iter()
                .map(|team| (team.id.clone(), name_of(event, Some(&team.id))))
                .collect::<Vec<_>>();
            let busy = !ready_write(s);
            let entity = cx.entity();
            let make_choice = |row: usize, side: usize, team: &String| {
                let entity = entity.clone();
                pools::choice(
                    ("swiss-opening-team", row * 2 + side),
                    name_of(event, Some(team)),
                    numbered("tournaments.mapblock.gameLabel", "number", row as i32 + 1),
                    team.clone(),
                    options.clone(),
                    busy,
                    move |id, _, cx| {
                        entity.update(cx, |form, cx| {
                            let pair = &mut form.pairs[row];
                            if side == 0 {
                                pair.0 = id;
                            } else {
                                pair.1 = id;
                            }
                            cx.notify();
                        });
                    },
                )
            };
            let pairs = self.pairs.clone();
            let valid = !pairs.is_empty()
                && twice.is_empty()
                && missing.is_empty()
                && pairs.iter().all(|(a, b)| eligible(a) && eligible(b))
                && pairs.len() == event.teams.len() / 2;
            let commit = |key, pairs: Option<Vec<(String, String)>>, disabled: bool| {
                let core = self.core.clone();
                let command = admin(event, TourneyAdmin::SwissRound1 { pairs });
                button(key, t(key))
                    .disabled(disabled)
                    .on_click(move |_, window, cx| {
                        core.read(cx).dispatch(command.clone());
                        window.close_dialog(cx);
                    })
            };
            stack(colors)
                .child(muted(
                    t(if event.status == TourneyStatus::Drafted {
                        "tournaments.roundOne.introDrafted"
                    } else {
                        "tournaments.roundOne.introRunning"
                    }),
                    colors,
                ))
                .child(
                    div()
                        .id("swiss-opening-pairs")
                        .overflow_y_scroll()
                        .max_h((window.viewport_size().height - px(300.)).max(px(140.)))
                        .child(stack(colors).children(self.pairs.iter().enumerate().map(
                            |(row, (a, b))| {
                                actions(colors)
                                    .child(make_choice(row, 0, a))
                                    .child(muted(t("tournaments.swiss.vs"), colors))
                                    .child(make_choice(row, 1, b))
                            },
                        ))),
                )
                .children(bye.map(|team| {
                    muted(
                        t_args(
                            "tournaments.roundOne.bye",
                            &[("name", &name_of(event, Some(&team.id)))],
                        ),
                        colors,
                    )
                }))
                .children(warning("tournaments.roundOne.twice", &twice))
                .children(warning("tournaments.roundOne.missing", &missing))
                .child(
                    actions(colors)
                        .child(
                            commit("tournaments.roundOne.save", Some(pairs), busy || !valid)
                                .primary(),
                        )
                        .child(commit("tournaments.roundOne.shuffle", None, busy)),
                )
        })
    }
}
