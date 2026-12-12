use faf_domain::state::tourney::*;
use gpui_kit::prelude::*;
use gpui_kit::*;

use crate::i18n::{t, t_args, t_count};

use super::super::form::{Dialog, Field, Values};
use super::super::lifecycle::{best_of, TIEBREAKS};
use super::super::{actions, admin, card, muted, Manage};

const BRACKETS: &[(&str, &str)] = &[
    ("single", "tournaments.bracketKind.single"),
    ("double", "tournaments.bracketKind.double"),
    ("swiss", "tournaments.bracketKind.swiss"),
];

fn kind(bracket: BracketKind) -> &'static str {
    match bracket {
        BracketKind::Single => "single",
        BracketKind::Double => "double",
        BracketKind::Swiss => "swiss",
    }
}

pub(in crate::views::tournaments::manage) fn edit_dialog(
    panel: &Manage<'_>,
) -> impl Fn() -> Dialog + 'static {
    let event = panel.event;
    let setup = event.may_edit_team_setup();
    let initial = FormatDraft::of(event);
    let core = panel.core.clone();
    let id = event.id.clone();
    move || {
        let mut fields = Vec::new();
        if !setup {
            fields.push(hint("tournaments.format.reopenFirst"));
        }
        structure_fields(&mut fields, &initial, setup, false);
        extras_fields(&mut fields, &initial, false);
        let id = id.clone();
        let initial = initial.clone();
        Dialog::new(
            &core,
            "tournaments.manage.format",
            "tournaments.format.save",
            fields,
            move |v| {
                Some(TourneyWrite::EditFormat {
                    tournament_id: id.clone(),
                    format: read_format(v, initial.clone(), setup)?,
                })
            },
        )
        .reset_label("tournaments.format.reset")
    }
}

pub(super) fn render(panel: &Manage<'_>) -> Div {
    let event = panel.event;
    let colors = panel.colors;
    let mut result = card("tournaments.manage.format", colors)
        .child(muted(
            t(if event.may_edit_team_setup() {
                "tournaments.format.hint"
            } else {
                "tournaments.format.hintLocked"
            }),
            colors,
        ))
        .children(panel.lists.and_then(|lists| lists.forms.format.clone()));
    if event.competition == Competition::Team && event.bracket_kind != BracketKind::Swiss {
        let count = event.projected_team_count().max(2) as u32;
        let rounds = (u32::BITS - (count - 1).leading_zeros()) as usize;
        let plan = event
            .plan
            .unwrap_or_else(|| MatchPlan::default_for(event.bracket_kind));
        let show = |list: PlanList,
                    label: &str,
                    count: usize,
                    stored: &[Option<i32>],
                    typical: i32,
                    final_bo: i32| {
            let id = event.id.clone();
            let core = panel.core.clone();
            (0..count)
                .map(move |i| {
                    let value = stored
                        .get(i)
                        .copied()
                        .flatten()
                        .unwrap_or(if i + 1 == count { final_bo } else { typical });
                    let round_label = if list == PlanList::GrandFinal {
                        t(label)
                    } else {
                        format!(
                            "{} · {}",
                            t(label),
                            t_args(
                                "tournaments.bracket.round",
                                &[("round", &(i + 1).to_string())]
                            )
                        )
                    };
                    let id = id.clone();
                    let core = core.clone();
                    let caption = round_label.clone();
                    panel.open_named(format!("plan-{list:?}-{i}"), caption, move |window, cx| {
                        let id = id.clone();
                        Dialog::new(
                            &core,
                            "tournaments.form.matchLengths",
                            "tournaments.form.save",
                            vec![best_of("bo", round_label.clone(), value, &BEST_OF_CHOICES)],
                            move |v| {
                                Some(admin(
                                    id.clone(),
                                    TourneyAdmin::PlanRoundBestOf {
                                        list,
                                        index: i as i32,
                                        best_of: v.number("bo")?,
                                    },
                                ))
                            },
                        )
                        .open(window, cx);
                    })
                })
                .collect::<Vec<_>>()
        };
        let controls = match plan {
            MatchPlan::Single {
                early, final_bo, ..
            } => show(
                PlanList::Rounds,
                "tournaments.form.matchLengths",
                rounds,
                &event.plan_lists.rounds,
                early,
                final_bo,
            ),
            MatchPlan::Double {
                wb,
                wb_final,
                lb,
                lb_final,
                gf,
                ..
            } => {
                let mut controls = show(
                    PlanList::Winners,
                    "tournaments.setup.winners",
                    rounds,
                    &event.plan_lists.winners,
                    wb,
                    wb_final,
                );
                controls.extend(show(
                    PlanList::Losers,
                    "tournaments.setup.losers",
                    rounds.saturating_mul(2).saturating_sub(2),
                    &event.plan_lists.losers,
                    lb,
                    lb_final,
                ));
                controls.extend(show(
                    PlanList::GrandFinal,
                    "tournaments.bracket.grandFinal",
                    1,
                    &[],
                    gf,
                    gf,
                ));
                controls
            }
            MatchPlan::Swiss { .. } => Vec::new(),
        };
        result = result.child(actions(colors).children(controls));
    }
    result
}

pub(super) fn structure_fields(
    fields: &mut Vec<Field>,
    held: &FormatDraft,
    setup: bool,
    create: bool,
) {
    let key = |form, editor| if create { form } else { editor };
    let team = held.competition == Competition::Team;
    fields.extend(
        [
            Field::options(
                "competition",
                key(
                    "tournaments.form.competition",
                    "tournaments.format.competition",
                ),
                if team { "team" } else { "ffa" },
                &[
                    (
                        "team",
                        key(
                            "tournaments.form.competitionTeam",
                            "tournaments.competition.team",
                        ),
                    ),
                    (
                        "ffa",
                        key(
                            "tournaments.form.competitionFfa",
                            "tournaments.competition.freeForAll",
                        ),
                    ),
                ],
            ),
            Field::text(
                "team-size",
                key("tournaments.form.teamSize", "tournaments.format.teamSize"),
                held.team_size,
            ),
            Field::options(
                "formation",
                key("tournaments.form.formation", "tournaments.format.formation"),
                if held.formation == Formation::Draft {
                    "draft"
                } else {
                    "open"
                },
                &[
                    (
                        "open",
                        key(
                            "tournaments.form.formationOpen",
                            "tournaments.formation.open",
                        ),
                    ),
                    (
                        "draft",
                        key(
                            "tournaments.form.formationDraft",
                            "tournaments.formation.draft",
                        ),
                    ),
                ],
            )
            .when(|v| {
                v.text("competition") != "ffa" && v.number("team-size").is_some_and(|n| n > 1)
            }),
            // Three orders since the service added "snake last"; the web asks
            // with the same select when creating and when editing.
            Field::options(
                "draft-order",
                "tournaments.form.draftOrder",
                held.draft_order.as_wire(),
                &[
                    (DraftOrder::Linear.as_wire(), "tournaments.form.draftLinear"),
                    (DraftOrder::Snake.as_wire(), "tournaments.form.draftSnake"),
                    (
                        DraftOrder::SnakeLast.as_wire(),
                        "tournaments.form.draftSnakeLast",
                    ),
                ],
            )
            .when(|v| {
                v.text("competition") != "ffa"
                    && v.text("formation") == "draft"
                    && v.number("team-size").is_some_and(|n| n > 1)
            }),
        ]
        .map(|field| field.disable_when(move |_| !setup)),
    );
    fields.push(
        Field::options(
            "bracket",
            key("tournaments.form.bracket", "tournaments.format.bracket"),
            kind(held.bracket_kind),
            BRACKETS,
        )
        .when(|v| v.text("competition") != "ffa"),
    );
}

fn swiss(v: &Values) -> bool {
    v.text("competition") != "ffa" && v.text("bracket") == "swiss"
}
fn picking(v: &Values) -> bool {
    v.text("competition") != "ffa" && (!swiss(v) || v.flag("playoffs"))
}

pub(super) fn extras_fields(fields: &mut Vec<Field>, held: &FormatDraft, create: bool) {
    let stage = held.swiss.stage_two.unwrap_or(StageTwoPlan {
        double: false,
        cut_to: 8,
        best_of: 3,
        final_best_of: 5,
        grand_final: 5,
        handicap: false,
        third_place: false,
    });
    let ffa = held.ffa.clone().unwrap_or(FfaConfig {
        per_match: 6.min(16 / held.team_size.max(1)),
        advance: 1,
        mode: FfaMode::Points,
        rounds: 3,
        cut_to: 0,
        final_size: 0,
    });
    let cuts_on = |v: &Values| swiss(v) && v.flag("cuts");
    let playoffs = |v: &Values| swiss(v) && v.flag("playoffs");
    let bottom = move |v: &Values| playoffs(v) && v.flag("pick") && v.text("pick-mode") == "bottom";
    let points = |v: &Values| v.text("competition") == "ffa" && v.text("ffa-mode") == "points";
    let elimination = |v: &Values| v.text("competition") == "ffa" && v.text("ffa-mode") != "points";
    let deciding = std::iter::once(("0".into(), t("tournaments.extras.decidingSame")))
        .chain(BEST_OF_CHOICES.map(|value| {
            (
                value.to_string(),
                t_args("tournaments.setup.bestOf", &[("count", &value.to_string())]),
            )
        }))
        .collect();
    fields.extend([
        Field::check(
            "cuts",
            "tournaments.extras.cuts",
            held.swiss.cuts.rounds().is_some(),
        )
        .when(swiss),
        hint("tournaments.extras.cutsHint").when(cuts_on),
        Field::text("wins", "tournaments.extras.winCut", held.swiss.cuts.wins)
            .when(|v| swiss(v) && v.flag("cuts")),
        Field::text(
            "losses",
            "tournaments.extras.lossCut",
            held.swiss.cuts.losses,
        )
        .when(|v| swiss(v) && v.flag("cuts")),
        Field::select(
            "deciding",
            t("tournaments.extras.deciding"),
            held.swiss.deciding_best_of,
            deciding,
        )
        .when(cuts_on),
        hint("tournaments.extras.decidingHint").when(cuts_on),
        Field::note(String::new())
            .label_with(|v| {
                let cuts = current_cuts(v);
                let rounds = i64::from(cuts.rounds().unwrap_or(0));
                let teams = 2_i32.pow((cuts.wins.max(cuts.losses) + 1) as u32);
                format!(
                    "{} {}",
                    t_count("tournaments.extras.longest", rounds),
                    t_args(
                        "tournaments.extras.cleanFrom",
                        &[("teams", &teams.to_string())]
                    )
                )
            })
            .when(move |v| cuts_on(v) && current_cuts(v).rounds().is_some()),
        Field::check(
            "playoffs",
            "tournaments.extras.stageTwo",
            held.swiss.stage_two.is_some(),
        )
        .when(swiss),
        hint("tournaments.extras.stageTwoHint").when(playoffs),
        Field::options(
            "stage-bracket",
            "tournaments.extras.bracket",
            if stage.double { "double" } else { "single" },
            &BRACKETS[..2],
        )
        .when(playoffs),
        Field::text("stage-cut", "tournaments.extras.through", stage.cut_to).when(playoffs),
        best_of(
            "stage-bo",
            t("tournaments.extras.playoffMatches"),
            stage.best_of,
            &BEST_OF_CHOICES,
        )
        .when(playoffs),
        best_of(
            "stage-final",
            t("tournaments.extras.playoffFinal"),
            stage.final_best_of,
            &BEST_OF_CHOICES,
        )
        .when(playoffs),
        best_of(
            "stage-gf",
            t("tournaments.bracket.grandFinal"),
            stage.grand_final,
            &BEST_OF_CHOICES,
        )
        .when(move |v| playoffs(v) && v.text("stage-bracket") == "double"),
        Field::check(
            "stage-handicap",
            "tournaments.setup.handicap",
            stage.handicap,
        )
        .when(move |v| playoffs(v) && v.text("stage-bracket") == "double"),
        Field::check(
            "stage-third",
            "tournaments.playoffs.third",
            stage.third_place,
        )
        .when(move |v| playoffs(v) && v.text("stage-bracket") == "single"),
        hint("tournaments.extras.finalReplaced").when(playoffs),
        Field::options(
            "tiebreak",
            "tournaments.playoffs.tiebreak",
            held.tiebreak.as_wire(),
            TIEBREAKS,
        )
        .selected_with(move |v| {
            if bottom(v) {
                "beaten".into()
            } else {
                v.text("tiebreak").into()
            }
        })
        .disable_when(bottom)
        .when(swiss),
        hint("tournaments.extras.tiebreakHint").when(swiss),
        Field::check("pick", "tournaments.extras.pickOn", held.picks.on)
            .when(|v| v.text("competition") != "ffa"),
        Field::note(String::new())
            .label_with(move |v| {
                t(if playoffs(v) {
                    "tournaments.extras.pickWherePlayoffs"
                } else if swiss(v) {
                    "tournaments.extras.pickWhereNothing"
                } else {
                    "tournaments.extras.pickWhereBracket"
                })
            })
            .when(|v| v.text("competition") != "ffa" && v.flag("pick")),
        Field::options(
            "pick-mode",
            "tournaments.extras.whoPicks",
            held.picks.mode.as_wire(),
            &[],
        )
        .choices_with(|v| {
            let cuts = current_cuts(v);
            let record = if cuts.wins > 0 {
                format!("{}-0", cuts.wins)
            } else {
                t("tournaments.playoffs.noLosses")
            };
            let lowest = lowest_record(cuts);
            [
                ("half".into(), t("tournaments.extras.pickHalf")),
                (
                    "unbeaten".into(),
                    t_args("tournaments.extras.pickUnbeaten", &[("record", &record)]),
                ),
                (
                    "bottom".into(),
                    t_args(
                        "tournaments.extras.pickBottom",
                        &[("record", &record), ("lowest", &lowest)],
                    ),
                ),
            ]
            .into()
        })
        .when(move |v| playoffs(v) && v.flag("pick")),
        Field::note(String::new())
            .label_with(move |v| match (playoffs(v), v.text("pick-mode")) {
                (true, "bottom") => t_args(
                    "tournaments.extras.pickWhatBottom",
                    &[("lowest", &lowest_record(current_cuts(v)))],
                ),
                (true, "unbeaten") => t("tournaments.extras.pickWhatUnbeaten"),
                _ => t("tournaments.extras.pickWhatHalf"),
            })
            .when(|v| picking(v) && v.flag("pick")),
        Field::text(
            "pick-minutes",
            "tournaments.playoffs.minutes",
            held.picks.minutes,
        )
        .when(|v| picking(v) && v.flag("pick")),
        hint("tournaments.extras.minutesHint").when(|v| picking(v) && v.flag("pick")),
        Field::heading("tournaments.form.ffaLegend").when(move |v| create && is_ffa(v)),
        Field::select("ffa-per", String::new(), ffa.per_match, Vec::new())
            .label_with(|v| {
                t(if ffa_team_size(v) > 1 {
                    "tournaments.ffa.teamsPerLobby"
                } else {
                    "tournaments.ffa.playersPerLobby"
                })
            })
            .choices_with(|v| {
                let team_size = ffa_team_size(v);
                (2..=16 / team_size)
                    .map(|count| {
                        let value = count.to_string();
                        let label = if team_size > 1 {
                            t_args(
                                "tournaments.ffa.teamsOption",
                                &[
                                    ("count", &value),
                                    ("players", &(count * team_size).to_string()),
                                ],
                            )
                        } else {
                            value.clone()
                        };
                        (value, label)
                    })
                    .collect()
            })
            .selected_with(|v| lobby_size(v).to_string())
            .when(is_ffa),
        Field::options(
            "ffa-mode",
            "tournaments.ffa.mode",
            ffa.mode.as_wire(),
            &[
                ("points", "tournaments.ffa.modePoints"),
                ("elim", "tournaments.ffa.modeKnockout"),
            ],
        )
        .when(is_ffa),
        Field::text("ffa-rounds", "tournaments.ffa.rounds", ffa.rounds).when(points),
        Field::options(
            "ffa-cut-mode",
            "tournaments.ffa.afterEach",
            if ffa.cut_to > 0 { "cut" } else { "all" },
            &[
                ("all", "tournaments.ffa.everyoneContinues"),
                ("cut", "tournaments.ffa.cutToTop"),
            ],
        )
        .when(points),
        Field::text(
            "ffa-cut",
            "tournaments.ffa.cutTo",
            if ffa.cut_to > 0 { ffa.cut_to } else { 8 },
        )
        .when(move |v| points(v) && v.text("ffa-cut-mode") == "cut"),
        Field::options(
            "ffa-end-mode",
            "tournaments.ffa.afterLast",
            if ffa.final_size > 0 {
                "final"
            } else {
                "points"
            },
            &[
                ("points", "tournaments.ffa.highestWins"),
                ("final", "tournaments.ffa.finalLobby"),
            ],
        )
        .when(points),
        Field::text(
            "ffa-final",
            "tournaments.ffa.finalSize",
            if ffa.final_size > 0 {
                ffa.final_size
            } else {
                4
            },
        )
        .when(move |v| points(v) && v.text("ffa-end-mode") == "final"),
        Field::select(
            "ffa-advance",
            t("tournaments.ffa.advancing"),
            ffa.advance,
            Vec::new(),
        )
        .choices_with(move |v| {
            let last = (lobby_size(v) - 1).min(4.max(ffa.advance));
            (1..=last)
                .map(|count| {
                    (
                        count.to_string(),
                        if count == 1 {
                            t("tournaments.ffa.winnerOnly")
                        } else {
                            t_args("tournaments.ffa.topN", &[("count", &count.to_string())])
                        },
                    )
                })
                .collect()
        })
        .selected_with(|v| advance_count(v).to_string())
        .when(elimination),
    ]);
}

fn hint(key: &str) -> Field {
    Field::note(t(key))
}

pub(super) fn stop_fields(fields: &mut Vec<Field>, stop: i32) {
    let visible = |v: &Values| !is_ffa(v) && !swiss(v);
    let enabled = move |v: &Values| visible(v) && v.flag("stop-on");
    fields.extend([
        Field::check("stop-on", "tournaments.extras.stopOn", stop > 0).when(visible),
        hint("tournaments.extras.stopHint").when(enabled),
        Field::text(
            "stop",
            "tournaments.extras.stopAt",
            if stop > 0 { stop } else { 4 },
        )
        .when(enabled),
        hint("tournaments.extras.stopShown").when(enabled),
    ]);
}

fn current_cuts(v: &Values) -> SwissCuts {
    if v.flag("cuts") {
        SwissCuts {
            wins: v.number("wins").unwrap_or_default().clamp(0, 15),
            losses: v.number("losses").unwrap_or_default().clamp(0, 15),
        }
    } else {
        SwissCuts::default()
    }
}

fn lowest_record(cuts: SwissCuts) -> String {
    if cuts.wins > 0 && cuts.losses > 0 {
        format!("{}-{}", cuts.wins, cuts.losses - 1)
    } else {
        t("tournaments.playoffs.lowestThrough")
    }
}

fn is_ffa(v: &Values) -> bool {
    v.text("competition") == "ffa"
}

fn ffa_team_size(v: &Values) -> i32 {
    v.number("team-size").unwrap_or(1).clamp(1, 3)
}

fn lobby_size(v: &Values) -> i32 {
    v.number("ffa-per")
        .unwrap_or(2)
        .clamp(2, 16 / ffa_team_size(v))
}

fn advance_count(v: &Values) -> i32 {
    v.number("ffa-advance")
        .unwrap_or(1)
        .clamp(1, lobby_size(v) - 1)
}

pub(super) fn read_format(v: &Values, mut format: FormatDraft, setup: bool) -> Option<FormatDraft> {
    if setup {
        format.competition = Competition::from_wire(v.text("competition"));
        let ffa = format.competition == Competition::FreeForAll;
        format.team_size = v
            .number("team-size")
            .filter(|n| (1..=if ffa { 3 } else { 6 }).contains(n))?;
        format.formation = if ffa || format.team_size == 1 {
            Formation::Solo
        } else {
            Formation::from_wire(v.text("formation"))
        };
        format.draft_order = if format.formation == Formation::Draft {
            DraftOrder::from_wire(v.text("draft-order"))
        } else {
            DraftOrder::Linear
        };
    }
    if format.competition == Competition::FreeForAll {
        let mode = FfaMode::from_wire(v.text("ffa-mode"));
        let mut ffa = format.ffa.unwrap_or_default();
        ffa.per_match = lobby_size(v);
        ffa.mode = mode;
        if mode == FfaMode::Points {
            ffa.rounds = v.number("ffa-rounds").filter(|n| (1..=15).contains(n))?;
            ffa.cut_to = if v.text("ffa-cut-mode") == "cut" {
                v.number("ffa-cut").filter(|n| (2..=64).contains(n))?
            } else {
                0
            };
            ffa.final_size = if v.text("ffa-end-mode") == "final" {
                v.number("ffa-final").filter(|n| (2..=16).contains(n))?
            } else {
                0
            };
        } else {
            ffa.advance = advance_count(v);
        }
        format.ffa = Some(ffa);
        return Some(format);
    }
    format.ffa = None;
    format.bracket_kind = BracketKind::from_wire(v.text("bracket"));
    format.picks.on = picking(v) && v.flag("pick");
    if format.picks.on {
        format.picks.minutes = v.number("pick-minutes").filter(|n| (0..=120).contains(n))?;
        format.picks.mode = if swiss(v) {
            PickMode::from_wire(v.text("pick-mode"))
        } else {
            PickMode::Half
        };
    }
    if swiss(v) {
        format.tiebreak = if format.picks.on && format.picks.mode == PickMode::Bottom {
            SwissTiebreak::Beaten
        } else {
            SwissTiebreak::from_wire(v.text("tiebreak"))
        };
        format.swiss.cuts = if v.flag("cuts") {
            SwissCuts {
                wins: v.number("wins").filter(|n| (0..=15).contains(n))?,
                losses: v.number("losses").filter(|n| (0..=15).contains(n))?,
            }
        } else {
            SwissCuts::default()
        };
        format.swiss.deciding_best_of = if v.flag("cuts") {
            v.number("deciding")?
        } else {
            0
        };
        format.swiss.stage_two = if v.flag("playoffs") {
            Some(StageTwoPlan {
                double: v.text("stage-bracket") == "double",
                cut_to: v.number("stage-cut").filter(|n| (2..=128).contains(n))?,
                best_of: v.number("stage-bo")?,
                final_best_of: v.number("stage-final")?,
                grand_final: v.number("stage-gf")?,
                handicap: v.flag("stage-handicap"),
                third_place: v.flag("stage-third"),
            })
        } else {
            None
        };
    }
    Some(format)
}

pub(super) fn plan_fields(fields: &mut Vec<Field>, plan: Option<MatchPlan>) {
    for bracket in [BracketKind::Single, BracketKind::Double, BracketKind::Swiss] {
        let which = kind(bracket);
        let mut controls = Vec::new();
        let plan = plan
            .filter(|plan| plan.kind() == bracket)
            .unwrap_or_else(|| MatchPlan::default_for(bracket));
        let bo = |id, key, value| best_of(id, t(key), value, &BEST_OF_CHOICES);
        match plan {
            MatchPlan::Single {
                early,
                semi,
                final_bo,
                third_place,
            } => controls.extend([
                bo("early", "tournaments.form.planEarly", early),
                bo("semi", "tournaments.form.planSemi", semi),
                bo("final", "tournaments.form.planFinal", final_bo),
                Field::check("third", "tournaments.form.planThirdPlace", third_place),
            ]),
            MatchPlan::Double {
                wb,
                wb_final,
                lb,
                lb_final,
                gf,
                lb_handicap,
            } => controls.extend([
                bo("wb", "tournaments.form.planWb", wb),
                bo("wbf", "tournaments.form.planWbFinal", wb_final),
                bo("lb", "tournaments.form.planLb", lb),
                bo("lbf", "tournaments.form.planLbFinal", lb_final),
                bo("gf", "tournaments.form.planGf", gf),
                Field::check("handicap", "tournaments.form.planHandicap", lb_handicap),
            ]),
            MatchPlan::Swiss {
                best_of: match_bo,
                final_match,
                final_best_of,
                fast,
            } => controls.extend([
                best_of(
                    "sw-bo",
                    t("tournaments.form.planSwissEach"),
                    match_bo,
                    &[1, 3],
                ),
                Field::check("sw-final", "tournaments.form.planSwissFinal", final_match),
                bo("sw-fbo", "tournaments.form.planFinal", final_best_of),
                Field::check("sw-fast", "tournaments.form.planSwissFast", fast),
            ]),
        }
        fields.extend(controls.into_iter().map(move |field| {
            field.when(move |v| v.text("competition") != "ffa" && v.text("bracket") == which)
        }));
    }
}

pub(super) fn read_plan(v: &Values, format: &FormatDraft) -> Option<MatchPlan> {
    if format.competition == Competition::FreeForAll {
        return None;
    }
    Some(match format.bracket_kind {
        BracketKind::Single => MatchPlan::Single {
            early: v.number("early")?,
            semi: v.number("semi")?,
            final_bo: v.number("final")?,
            third_place: v.flag("third"),
        },
        BracketKind::Double => MatchPlan::Double {
            wb: v.number("wb")?,
            wb_final: v.number("wbf")?,
            lb: v.number("lb")?,
            lb_final: v.number("lbf")?,
            gf: v.number("gf")?,
            lb_handicap: v.flag("handicap"),
        },
        BracketKind::Swiss => MatchPlan::Swiss {
            best_of: v.number("sw-bo")?,
            final_match: v.flag("sw-final") && format.swiss.stage_two.is_none(),
            final_best_of: v.number("sw-fbo")?,
            fast: v.flag("sw-fast"),
        },
    })
}

pub(in crate::views::tournaments::manage) fn veto_fields(
    fields: &mut Vec<Field>,
    held: VetoConfig,
    create: bool,
) {
    fields.extend([
        Field::check("veto", "tournaments.form.vetoEnabled", held.enabled)
            .when(move |v| !create || v.text("competition") != "ffa"),
        Field::options(
            "veto-mode",
            "tournaments.form.vetoMode",
            held.mode.as_wire(),
            &[
                ("upfront", "tournaments.form.vetoUpfront"),
                ("continuous", "tournaments.form.vetoContinuous"),
            ],
        )
        .when(move |v| (!create || v.text("competition") != "ffa") && v.flag("veto")),
        Field::options(
            "team-a",
            "tournaments.veto.teamARule",
            held.team_a.as_wire(),
            &[
                ("lowerA", "tournaments.veto.teamALowerA"),
                ("lowerB", "tournaments.veto.teamALowerB"),
                ("random", "tournaments.veto.teamARandom"),
                ("manual", "tournaments.veto.teamAManual"),
            ],
        )
        .when(move |v| (!create || v.text("competition") != "ffa") && v.flag("veto")),
        hint("tournaments.veto.teamARuleHint")
            .when(move |v| (!create || !is_ffa(v)) && v.flag("veto")),
        Field::check("reveal", "tournaments.veto.revealBans", held.reveal_bans)
            .when(move |v| (!create || v.text("competition") != "ffa") && v.flag("veto")),
    ]);
}

pub(in crate::views::tournaments::manage) fn read_veto(v: &Values) -> VetoConfig {
    VetoConfig {
        enabled: v.flag("veto"),
        mode: VetoMode::from_wire(v.text("veto-mode")),
        team_a: VetoTeamA::from_wire(v.text("team-a")),
        reveal_bans: v.flag("reveal"),
    }
}

#[cfg(test)]
mod tests {
    use super::{read_format, Competition, FormatDraft, Tourney, Values};

    #[test]
    fn manage_ffa_choices_fit_the_lobby_and_clear_disabled_cuts() {
        let values = Values::with_text(&[
            ("competition", "ffa"),
            ("team-size", "3"),
            ("ffa-per", "6"),
            ("ffa-mode", "points"),
            ("ffa-rounds", "3"),
            ("ffa-cut-mode", "all"),
            ("ffa-cut", "8"),
            ("ffa-end-mode", "final"),
            ("ffa-final", "4"),
        ]);
        let current = FormatDraft::of(&Tourney::default());
        let format = read_format(&values, current, true).unwrap();
        assert_eq!(format.competition, Competition::FreeForAll);
        let ffa = format.ffa.unwrap();
        assert_eq!((ffa.per_match, ffa.cut_to, ffa.final_size), (5, 0, 4));
    }
}
