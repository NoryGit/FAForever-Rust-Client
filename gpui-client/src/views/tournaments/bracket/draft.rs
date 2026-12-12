use std::cmp::Reverse;

use crate::checkbox::CheckboxText;
use faf_domain::state::settings::NotificationPreferencesPatch;
use faf_domain::state::SettingsCommand;
use gpui_kit::component::checkbox::Checkbox;

use super::*;

pub(in crate::views::tournaments::event_frame) fn shows_draft(
    event: &Tourney,
    organiser: bool,
) -> bool {
    event.formation == Formation::Draft
        && match event.draft {
            Some(_) => matches!(event.status, TourneyStatus::Draft | TourneyStatus::Drafted),
            None => organiser && TourneyPhase::StartDraft.is_legal_from(event.status),
        }
}

pub(super) fn render(
    event: &Tourney,
    app: &faf_domain::AppState,
    d: &DetailContext<'_>,
    organiser: bool,
    cx: &App,
) -> Div {
    let state = &app.tourney;
    let colors = d.colors;
    let content = if let Some(draft) = &event.draft {
        live(event, draft, state, d, organiser, cx)
    } else {
        setup(event, state, d, cx)
    };
    let core = d.core.clone();
    let enabled = app.settings.notifications.draft_turn;
    stack(colors)
        .child(content)
        .child(
            panel(colors)
                .child(heading("draft-rules", t("tournaments.teams.howPlaces")))
                .child(t("tournaments.draft.captainsAreTeams"))
                .child(t(match event.draft_order {
                    DraftOrder::Linear => "tournaments.draft.orderLinear",
                    DraftOrder::Snake => "tournaments.draft.orderSnake",
                    DraftOrder::SnakeLast => "tournaments.draft.orderSnakeLast",
                }))
                .child(numbered(
                    "tournaments.draft.teamOf",
                    "size",
                    event.team_size,
                )),
        )
        .when(event.viewer.logged_in && event.draft.is_some(), |body| {
            body.child(
                Checkbox::new("draft-turn-alerts")
                    .text_label(cx, t("settings.notifications.draftTurn"))
                    .checked(enabled)
                    .on_click(move |enabled: &bool, _, cx| {
                        core.read(cx).dispatch(SettingsCommand::PatchNotifications {
                            patch: Box::new(NotificationPreferencesPatch {
                                draft_turn: Some(*enabled),
                                ..Default::default()
                            }),
                        });
                    }),
            )
        })
}

fn setup(event: &Tourney, state: &TourneyState, d: &DetailContext<'_>, cx: &App) -> Div {
    let colors = d.colors;
    let busy = !ready_write(state);
    let mut eligible = event
        .players
        .iter()
        .filter(|player| !player.pending)
        .collect::<Vec<_>>();
    eligible.sort_by_key(|player| Reverse(player.rating.unwrap_or_default()));
    let automatic = event.captain_mode == CaptainMode::Rating;
    let marked = &event.pending_captains;
    let teams = if automatic {
        event.captain_count.max(0) as usize
    } else {
        marked
            .iter()
            .filter(|id| eligible.iter().any(|player| player.id == **id))
            .count()
    };
    let valid = (2..=64).contains(&teams);
    let preview = if automatic && valid {
        eligible.iter().take(teams).copied().collect()
    } else if !automatic {
        eligible
            .iter()
            .copied()
            .filter(|player| marked.contains(&player.id))
            .collect()
    } else {
        Vec::new()
    };
    let core = d.core.clone();
    let id = event.id.clone();
    let captain_count = event.captain_count;
    let mode = |mode| {
        t(if mode == CaptainMode::Rating {
            "tournaments.draft.modeRating"
        } else {
            "tournaments.draft.modeManual"
        })
    };
    let mut controls = actions(colors).child(pools::choice(
        "draft-captain-mode",
        mode(event.captain_mode),
        t("tournaments.draft.howChosen"),
        event.captain_mode,
        [CaptainMode::Manual, CaptainMode::Rating]
            .into_iter()
            .map(|choice| (choice, mode(choice)))
            .collect(),
        busy,
        move |mode, window, cx| {
            if mode == CaptainMode::Rating && !(2..=64).contains(&captain_count) {
                edit_count(core.clone(), id.clone(), captain_count, window, cx);
            } else {
                core.read(cx).dispatch(TourneyWrite::Administer {
                    tournament_id: id.clone(),
                    change: TourneyAdmin::SetCaptainMode {
                        mode,
                        count: captain_count,
                    },
                });
            }
        },
    ));
    if automatic {
        let core = d.core.clone();
        let id = event.id.clone();
        controls = controls.child(
            button(
                "draft-captain-count",
                if valid {
                    format!("{} · {teams}", t("tournaments.draft.howMany"))
                } else {
                    t("tournaments.draft.howMany")
                },
            )
            .disabled(busy)
            .on_click(move |_, window, cx| {
                edit_count(core.clone(), id.clone(), captain_count, window, cx)
            }),
        );
    } else {
        let core = d.core.clone();
        let id = event.id.clone();
        let choices = eligible
            .iter()
            .map(|player| (player.id.clone(), player.name.clone(), player.rating))
            .collect::<Vec<_>>();
        let marked = marked.clone();
        controls = controls.child(
            button("draft-captain-edit", t("tournaments.draft.captainsHeading"))
                .disabled(busy)
                .on_click(move |_, window, cx| {
                    let form = cx.new(|_| Captains {
                        core: core.clone(),
                        event: id.clone(),
                        rows: choices.clone(),
                        selected: marked.clone(),
                    });
                    window.open_dialog(cx, move |dialog, window, _| {
                        dialog
                            .title(t("tournaments.draft.captainsHeading"))
                            .width(px(460.).min(window.viewport_size().width - px(32.)))
                            .child(form.clone())
                    });
                }),
        );
    }
    let needed = teams.saturating_mul(event.team_size.max(1) as usize);
    let mut body = panel(colors)
        .child(heading("draft-heading", t("tournaments.draft.heading")))
        .child(controls)
        .child(muted(
            t(if automatic {
                "tournaments.draft.howManyHint"
            } else {
                "tournaments.draft.captainsHint"
            }),
            colors,
        ));
    if valid {
        body = body.child(muted(
            t_args(
                "tournaments.draft.bracketPreview",
                &[
                    ("teams", &teams.to_string()),
                    ("size", &event.team_size.to_string()),
                    ("needed", &needed.to_string()),
                ],
            ),
            colors,
        ));
        if eligible.len() < needed {
            body = body.child(muted(
                t_args(
                    if automatic {
                        "tournaments.draft.previewShort"
                    } else {
                        "tournaments.draft.moreNeeded"
                    },
                    &[
                        ("have", &eligible.len().to_string()),
                        ("more", &(needed - eligible.len()).to_string()),
                    ],
                ),
                colors,
            ));
        }
    } else if automatic {
        body = body.child(muted(t("tournaments.draft.previewEnter"), colors));
    }
    if !preview.is_empty() {
        body = body
            .child(heading(
                "draft-captains-preview",
                t("tournaments.draft.captainsHeading"),
            ))
            .child(
                shared::PlayerTable {
                    event,
                    state,
                    players: preview,
                    show_standing: false,
                    show_team: false,
                    action: None,
                }
                .render("draft-captains", px(340.), d.core, cx),
            );
    }
    body.child(
        actions(colors).child(
            confirm(
                "draft-start",
                "tournaments.draft.start",
                t("tournaments.draft.start"),
                TourneyWrite::Advance {
                    tournament_id: event.id.clone(),
                    phase: TourneyPhase::StartDraft,
                    config: None,
                },
                busy || !valid || (automatic && eligible.len() < teams),
                d.core,
            )
            .primary(),
        ),
    )
}

fn edit_count(core: Entity<Core>, id: String, value: i32, window: &mut Window, cx: &mut App) {
    let value = if (2..=64).contains(&value) {
        value.to_string()
    } else {
        String::new()
    };
    shared::ask_text(
        t("tournaments.draft.howMany"),
        value,
        shared::TextOptions {
            numeric: true,
            max_length: Some(2),
            validator: Some(std::rc::Rc::new(|text| {
                text.parse::<i32>()
                    .is_ok_and(|count| (2..=64).contains(&count))
            })),
            ..Default::default()
        },
        window,
        cx,
        move |value, _, cx| {
            if let Ok(count) = value.parse() {
                core.read(cx).dispatch(TourneyWrite::Administer {
                    tournament_id: id.clone(),
                    change: TourneyAdmin::SetCaptainMode {
                        mode: CaptainMode::Rating,
                        count,
                    },
                });
            }
        },
    );
}

struct Captains {
    core: Entity<Core>,
    event: String,
    rows: Vec<(String, String, Option<i32>)>,
    selected: Vec<String>,
}

impl Render for Captains {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = crate::theme::tokens(cx);
        let rows = self.rows.clone();
        let picked = self.selected.clone();
        let len = rows.len();
        let entity = cx.entity();
        let palette = colors.clone();
        stack(colors)
            .child(muted(t("tournaments.draft.captainsHint"), colors))
            .child(
                uniform_list("draft-captain-rows", len, move |range, _, cx| {
                    range
                        .map(|index| {
                            let (id, name, rating) = &rows[index];
                            let chosen = picked.contains(id);
                            let id = id.clone();
                            let form = entity.clone();
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .h(px(38.))
                                .border_b_1()
                                .border_color(palette.border)
                                .child(
                                    Checkbox::new(("draft-pick-captain", index))
                                        .text_label(cx, name.clone())
                                        .checked(chosen)
                                        .on_click(move |checked: &bool, _, cx| {
                                            form.update(cx, |form, cx| {
                                                form.selected.retain(|other| other != &id);
                                                if *checked {
                                                    form.selected.push(id.clone());
                                                }
                                                cx.notify();
                                            })
                                        }),
                                )
                                .child(muted(
                                    rating.map_or_else(
                                        || t("tournaments.standings.unplaced"),
                                        |rating| rating.to_string(),
                                    ),
                                    &palette,
                                ))
                        })
                        .collect::<Vec<_>>()
                })
                .h(px((len as f32 * 38.).min(f32::from(
                    (window.viewport_size().height - px(250.)).max(px(120.)),
                )))),
            )
            .child(
                actions(colors).child(
                    button("draft-save-captains", t("tournaments.draft.saveCaptains"))
                        .primary()
                        .on_click(cx.listener(|this, _, window, cx| {
                            let allowed = this.core.read(cx).read(|state| {
                                state.tourney.pending.is_none()
                                    && state.tourney.open_event().is_some_and(|event| {
                                        event.id == this.event
                                            && shows_draft(event, event.viewer.organiser)
                                            && event.draft.is_none()
                                    })
                            });
                            if allowed {
                                this.core.read(cx).dispatch(TourneyWrite::SetCaptains {
                                    tournament_id: this.event.clone(),
                                    player_ids: this.selected.clone(),
                                });
                                window.close_dialog(cx);
                            }
                        })),
                ),
            )
    }
}

fn live(
    event: &Tourney,
    draft: &Draft,
    state: &TourneyState,
    d: &DetailContext<'_>,
    organiser: bool,
    cx: &App,
) -> Div {
    let colors = d.colors;
    let may_pick = event.may_pick() && (organiser || !event.viewer.organiser);
    let busy = !ready_write(state);
    let mut banner = panel(colors)
        .when(may_pick, |card| card.border_color(colors.accent))
        .child(heading("draft-heading", t("tournaments.draft.heading")));
    if draft.auction {
        // A bounty auction has no pick order to walk: the captains bid on the
        // website and the teams here fill as players are sold. It used to read
        // as a draft already finished (the web's `LiveDraft`).
        banner = banner.child(muted(t("tournaments.draft.auction"), colors));
        if let Some(url) =
            crate::views::tournaments::event_frame::event_link(&state.asset_base, &event.id)
        {
            banner = banner.child(
                actions(colors).child(
                    crate::controls::button("draft-auction-website")
                        .label(t("tournaments.manage.open"))
                        .icon(gpui_kit::component::IconName::ExternalLink)
                        .on_click(move |_, _, cx| cx.open_url(&url)),
                ),
            );
        }
    } else if let Some(turn) = event.draft_turn() {
        let line = t_args(
            "tournaments.draft.onTheClock",
            &[("team", &name_of(event, Some(turn)))],
        );
        banner = banner
            .child(heading(
                "draft-current",
                if may_pick {
                    format!("{line} · {}", t("tournaments.draft.yours"))
                } else {
                    line
                },
            ))
            .child(muted(
                numbered("tournaments.draft.remaining", "count", draft.remaining()),
                colors,
            ));
        let next = draft
            .order
            .iter()
            .skip(draft.current.max(0) as usize + 1)
            .take(3)
            .map(|team| name_of(event, Some(team)))
            .collect::<Vec<_>>()
            .join(" → ");
        if !next.is_empty() {
            banner = banner.child(muted(
                t_args("tournaments.draft.upNext", &[("teams", &next)]),
                colors,
            ));
        }
    } else {
        banner = banner.child(muted(t("tournaments.draft.finished"), colors));
    }
    if event.may_undo_pick() && (organiser || !event.viewer.organiser) {
        banner = banner.child(actions(colors).child(write(
            "draft-undo",
            "tournaments.draft.undo",
            TourneyWrite::DraftUndo {
                tournament_id: event.id.clone(),
            },
            busy,
            d.core,
        )));
    }
    let mut teams = event.teams.iter().collect::<Vec<_>>();
    teams.sort_by_key(|team| {
        (
            draft
                .order
                .iter()
                .position(|id| id == &team.id)
                .unwrap_or(usize::MAX),
            team.seed,
        )
    });
    let core = d.core.clone();
    let tournament_id = event.id.clone();
    let pick = may_pick.then(|| shared::PlayerTableAction {
        heading: t("tournaments.draft.pick"),
        render: std::rc::Rc::new(move |player, _, _| {
            let core = core.clone();
            let command = TourneyWrite::DraftPickPlayer {
                tournament_id: tournament_id.clone(),
                player_id: player.id.clone(),
            };
            button("draft-pick-player", t("tournaments.draft.pick"))
                .disabled(busy)
                .on_click(move |_, _, cx| core.read(cx).dispatch(command.clone()))
                .into_any_element()
        }),
    });
    let pool = event.undrafted();
    let reserves = event
        .subs
        .iter()
        .filter_map(|id| event.player(id))
        .collect::<Vec<_>>();
    let teams = div()
        .flex()
        .flex_wrap()
        .gap(colors.space(3))
        .children(teams.into_iter().map(|team| {
            let picking = event.draft_turn() == Some(&team.id);
            div()
                .flex_basis(px(220.))
                .flex_grow(1.)
                .min_w_0()
                .max_w_full()
                .child(
                    teams::team_card(event, state, team, d, organiser, cx)
                        .when(picking, |card| {
                            card.border_color(colors.accent)
                                .child(muted(t("tournaments.draft.picking"), colors))
                        })
                        .children(
                            (team.player_ids.len()..event.team_size.max(0) as usize)
                                .map(|_| muted(t("tournaments.draft.openPlace"), colors)),
                        ),
                )
        }));
    let mut available =
        panel(colors).child(heading("draft-available", t("tournaments.draft.pool")));
    available = if pool.is_empty() {
        available.child(muted(t("tournaments.draft.poolEmpty"), colors))
    } else {
        available.child(
            shared::PlayerTable {
                event,
                state,
                players: pool,
                show_standing: false,
                show_team: false,
                action: pick,
            }
            .render("draft-players", px(420.), d.core, cx),
        )
    };
    let mut extra = stack(colors).child(banner).child(available);
    if !reserves.is_empty() {
        extra = extra.child(
            panel(colors)
                .child(heading("draft-reserves", t("tournaments.teams.reserves")))
                .child(muted(t("tournaments.teams.freeAgentsReserve"), colors))
                .child(
                    shared::PlayerTable {
                        event,
                        state,
                        players: reserves,
                        show_standing: false,
                        show_team: false,
                        action: None,
                    }
                    .render("draft-reserve-players", px(260.), d.core, cx),
                ),
        );
    }
    div()
        .flex()
        .items_start()
        .gap(colors.space(3))
        .when(d.narrow, |body| body.flex_col())
        .child(
            teams
                .flex_1()
                .min_w_0()
                .when(d.narrow, |teams| teams.w_full()),
        )
        .child(extra.when(!d.narrow, |state| state.flex_none().w(px(288.))))
}
