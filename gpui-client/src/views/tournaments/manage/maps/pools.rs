use faf_domain::state::tourney::*;
use gpui_kit::component::{Disableable, Selectable};
use gpui_kit::prelude::*;
use gpui_kit::*;

use crate::i18n::{t, t_args};
use crate::theme::tokens;

use super::super::form::{Choices, Dialog, Field, Values};
use super::super::{actions, admin, button, card, muted, row, Manage};

pub(super) fn render(panel: &Manage<'_>) -> Div {
    let event = panel.event;
    let colors = panel.colors;
    let mut body = card("tournaments.manage.mapsStepPool", colors);
    if event.map_db.is_empty() {
        return body.child(muted(t("tournaments.pools.noMapsYet"), colors));
    }
    body = body.child(actions(colors).child(edit_pool(panel, None)));
    if event.map_pools.is_empty() {
        return body.child(muted(t("tournaments.pools.noneYet"), colors));
    }
    body.children(event.map_pools.iter().map(|pool| {
        let tournament_id = event.id.clone();
        let key = if pool.published {
            "tournaments.maps.hide"
        } else {
            "tournaments.maps.publish"
        };
        let copy = event.map_pools.len() > 1;
        let summary = t_args(
            "tournaments.pools.summary",
            &[
                ("maps", &pool.map_ids.len().to_string()),
                (
                    "bo",
                    &pool
                        .best_of
                        .map_or_else(|| t("tournaments.mapblock.none"), |bo| bo.to_string()),
                ),
            ],
        );
        div()
            .id(SharedString::from(format!("organiser-pool-{}", pool.id)))
            .role(Role::Group)
            .aria_label(pool.name.clone())
            .child(
                row(colors, pool.name.clone())
                    .child(muted(summary, colors))
                    .child(edit_pool(panel, Some(pool)))
                    .when(copy, |row| row.child(copy_order(panel, pool)))
                    .child(panel.write(
                        key,
                        TourneyWrite::PublishPool {
                            tournament_id: tournament_id.clone(),
                            pool_id: pool.id.clone(),
                            published: !pool.published,
                        },
                    ))
                    .child(panel.confirm(
                        "tournaments.maps.delete",
                        t("tournaments.maps.delete"),
                        TourneyWrite::DeletePool {
                            tournament_id,
                            pool_id: pool.id.clone(),
                        },
                        true,
                    )),
            )
            .when(!pool.published, |body| {
                body.child(muted(t("tournaments.pools.hiddenHint"), colors))
            })
            .children(pool.publish_at.filter(|_| !pool.published).map(|at| {
                muted(
                    t_args(
                        "tournaments.pools.scheduled",
                        &[("when", &crate::datetime::short_date_time(i64::from(at)))],
                    ),
                    colors,
                )
            }))
    }))
}

fn edit_pool(panel: &Manage<'_>, pool: Option<&MapPool>) -> gpui_kit::component::button::Button {
    let core = panel.core.clone();
    let id = panel.event.id.clone();
    let held = pool.cloned();
    let maps: Choices = panel
        .event
        .map_db
        .iter()
        .map(|map| (map.id.clone(), map.name.clone()))
        .collect();
    let key = if pool.is_some() {
        "tournaments.maps.edit"
    } else {
        "tournaments.pools.add"
    };
    panel.dialog_button(key, move || {
        let id = id.clone();
        let held = held.clone();
        let template = held.as_ref();
        let mut fields = vec![
            Field::text(
                "name",
                "tournaments.pools.name",
                template.map_or("", |pool| &pool.name),
            ),
            Field::ordered_multi(
                "maps",
                "tournaments.pools.maps",
                maps.clone(),
                template.map_or_else(Vec::new, |pool| pool.map_ids.clone()),
            ),
            Field::select(
                "best",
                t("tournaments.pools.bestOf"),
                template
                    .and_then(|pool| pool.best_of)
                    .map_or_else(String::new, |n| n.to_string()),
                std::iter::once((String::new(), t("tournaments.maps.optional")))
                    .chain(BEST_OF_CHOICES.map(|n| {
                        let s = n.to_string();
                        (s.clone(), t_args("tournaments.pools.bo", &[("count", &s)]))
                    }))
                    .collect(),
            ),
        ];
        if !template.is_some_and(|pool| pool.published) {
            fields.push(Field::date(
                "schedule",
                "tournaments.pools.publishAt",
                template.and_then(|pool| pool.publish_at),
            ));
            fields.push(Field::note(t("tournaments.pools.publishAtHint")));
            fields.push(Field::note(t("tournaments.pools.publishAtExplain")));
        } else {
            fields.push(Field::note(t("tournaments.pools.publishAtPublished")));
        }
        let steps = [PoolAction::Ban, PoolAction::Pick]
            .into_iter()
            .flat_map(|action| {
                [PoolSide::A, PoolSide::B].map(|team| {
                    let label = t(if action == PoolAction::Ban {
                        "tournaments.pools.ban"
                    } else {
                        "tournaments.pools.pick"
                    });
                    let team_label = t(if team == PoolSide::A {
                        "tournaments.pools.teamA"
                    } else {
                        "tournaments.pools.teamB"
                    });
                    (
                        step_value(PoolStep { action, team }),
                        format!("{label} · {team_label}"),
                    )
                })
            })
            .collect::<Choices>();
        fields.push(Field::steps(
            steps,
            template.map_or_else(Vec::new, |pool| {
                pool.sequence.iter().copied().map(step_value).collect()
            }),
        ));
        let validation = held.clone();
        Dialog::new(
            &core,
            "tournaments.pools.heading",
            "tournaments.pools.save",
            fields,
            move |v| {
                let pool = read_pool(v, held.as_ref())?;
                pool.rejection().is_none().then(|| TourneyWrite::SavePool {
                    tournament_id: id.clone(),
                    pool,
                })
            },
        )
        .cancel_label("tournaments.pools.cancel")
        .extra(move |form, _, cx| {
            div().children(
                read_pool(&form.values, validation.as_ref())
                    .and_then(|draft| draft.rejection())
                    .map(|reason| {
                        muted(
                            match reason {
                                PoolRejection::NameRequired => t("tournaments.pools.nameRequired"),
                                PoolRejection::MapsRequired => t("tournaments.pools.mapsRequired"),
                                PoolRejection::StepCountWrong { wanted, got } => t_args(
                                    "tournaments.pools.stepCountWrong",
                                    &[("wanted", &wanted.to_string()), ("got", &got.to_string())],
                                ),
                                PoolRejection::PickCountWrong { wanted, got } => t_args(
                                    "tournaments.pools.pickCountWrong",
                                    &[("wanted", &wanted.to_string()), ("got", &got.to_string())],
                                ),
                            },
                            tokens(cx),
                        )
                    }),
            )
        })
    })
}

fn step_value(step: PoolStep) -> String {
    format!("{}:{}", step.action.as_wire(), step.team.as_wire())
}

fn read_pool(v: &Values, held: Option<&MapPool>) -> Option<PoolDraft> {
    let map_ids = v.list("maps").to_vec();
    let sequence = v
        .list("steps")
        .iter()
        .map(|key| {
            let (action, team) = key.split_once(':')?;
            Some(PoolStep {
                action: PoolAction::from_wire(action),
                team: PoolSide::from_wire(team),
            })
        })
        .collect::<Option<_>>()?;
    let publish_at = if held.is_some_and(|pool| pool.published) {
        held.and_then(|pool| pool.publish_at)
    } else {
        v.date("schedule")?
    };
    Some(PoolDraft {
        id: held.map_or_else(String::new, |pool| pool.id.clone()),
        name: v.text("name").trim().to_string(),
        best_of: v.optional_number("best")?,
        map_ids,
        sequence,
        publish_at,
    })
}

fn copy_targets<'a>(
    source: &MapPool,
    pools: &'a [MapPool],
) -> (Vec<&'a MapPool>, Vec<&'a MapPool>) {
    pools
        .iter()
        .filter(|pool| pool.id != source.id)
        .partition(|pool| pool.map_ids.len() == source.map_ids.len())
}

fn copy_order(panel: &Manage<'_>, source: &MapPool) -> gpui_kit::component::button::Button {
    let core = panel.core.clone();
    let id = panel.event.id.clone();
    let source_id = source.id.clone();
    let (eligible, other) = copy_targets(source, &panel.event.map_pools);
    let source_name = source.name.clone();
    let source_bo = source.best_of;
    let has_order = !source.sequence.is_empty();
    let labels: Choices = eligible
        .into_iter()
        .map(|pool| {
            let details = if pool.sequence.is_empty() {
                t("tournaments.pools.noOrderYet")
            } else {
                t_args(
                    "tournaments.pools.bo",
                    &[("count", &pool.best_of.unwrap_or(1).to_string())],
                )
            };
            (pool.id.clone(), format!("{} ({details})", pool.name))
        })
        .collect();
    let other = other
        .into_iter()
        .map(|pool| pool.name.clone())
        .collect::<Vec<_>>()
        .join(", ");
    panel.dialog_button("tournaments.pools.copyOrder", move || {
        let id = id.clone();
        let all_id = id.clone();
        let source_id = source_id.clone();
        let all = admin(
            all_id,
            TourneyAdmin::CopyPoolOrder {
                source_id: source_id.clone(),
                targets: None,
            },
        );
        let has_targets = has_order && !labels.is_empty();
        let details = if has_order {
            t_args(
                "tournaments.pools.bo",
                &[("count", &source_bo.unwrap_or(1).to_string())],
            )
        } else {
            t("tournaments.pools.noOrderYet")
        };
        let mut fields = vec![
            Field::note(t("tournaments.pools.copyHint")),
            Field::note(format!("{source_name} ({details})")),
        ];
        if has_targets {
            fields.push(Field::multi(
                "targets",
                "tournaments.pools.copyTitle",
                labels.clone(),
                Vec::new(),
            ));
        } else {
            fields.push(Field::note(t("tournaments.pools.copyNone")));
        }
        if !other.is_empty() {
            fields.push(Field::note(t_args(
                "tournaments.pools.copyIneligible",
                &[("pools", &other), ("names", &other)],
            )));
        }
        Dialog::new(
            &core,
            "tournaments.pools.copyTitle",
            "tournaments.pools.copySelected",
            fields,
            move |v| {
                let picked = v.list("targets");
                (!picked.is_empty()).then(|| {
                    admin(
                        id.clone(),
                        TourneyAdmin::CopyPoolOrder {
                            source_id: source_id.clone(),
                            targets: Some(picked.to_vec()),
                        },
                    )
                })
            },
        )
        .cancel_label("tournaments.pools.cancel")
        .extra(move |form, _, cx| {
            let command = all.clone();
            div().when(has_targets, |d| {
                d.child(
                    button("organiser-copy-all-orders", t("tournaments.pools.copyAll"))
                        .disabled(form.busy(cx))
                        .on_click(cx.listener(move |form, _, window, cx| {
                            form.run(command.clone(), window, cx)
                        })),
                )
            })
        })
    })
}

pub(super) fn assignments(panel: &Manage<'_>) -> Div {
    let event = panel.event;
    let colors = panel.colors;
    let body = card("tournaments.manage.mapsStepAssign", colors);
    if event.map_pools.is_empty() {
        return body.child(muted(t("tournaments.pools.none"), colors));
    }
    let plan = event.round_plan();
    if plan.keys.is_empty() {
        return body.child(muted(
            t(if event.competition == Competition::FreeForAll {
                "tournaments.pools.noRoundsFfa"
            } else {
                "tournaments.pools.noRoundsYet"
            }),
            colors,
        ));
    }
    body.when(plan.projected, |body| {
        body.child(muted(
            t_args(
                "tournaments.pools.projected",
                &[("count", &plan.teams.to_string())],
            ),
            colors,
        ))
    })
    .child(actions(colors).children(event.map_pools.iter().map(|pool| {
        let rounds = plan
            .keys
            .iter()
            .filter(|round| {
                event
                    .pool_for_round(&round.key)
                    .is_none_or(|other| other.id != pool.id)
            })
            .map(|round| round.key.clone())
            .collect::<Vec<_>>();
        let core = panel.core.clone();
        let id = event.id.clone();
        let pool_id = pool.id.clone();
        let label = format!("{} · {}", t("tournaments.pools.everyRound"), pool.name);
        button(SharedString::from(format!("assign-all-{}", pool.id)), label)
            .disabled(panel.busy() || rounds.is_empty())
            .on_click(move |_, _, cx| {
                let core = core.clone();
                let id = id.clone();
                let pool_id = pool_id.clone();
                let rounds = rounds.clone();
                cx.spawn(async move |cx| {
                    for round_key in rounds {
                        let result = cx
                            .update(|cx| {
                                core.read(cx).dispatch_and_wait(TourneyWrite::AssignPool {
                                    tournament_id: id.clone(),
                                    round_key,
                                    pool_id: pool_id.clone(),
                                })
                            })
                            .await;
                        if result.is_err()
                            || cx.update(|cx| {
                                core.read(cx)
                                    .read(|state| state.tourney.action_error.is_some())
                            })
                        {
                            break;
                        }
                    }
                })
                .detach();
            })
    })))
    .children(plan.keys.into_iter().map(|round| {
        let title = round_key_label(&round);
        let held = event
            .pool_for_round(&round.key)
            .map(|pool| pool.id.as_str());
        row(colors, title.clone())
            .id(SharedString::from(format!("assign-{}", round.key)))
            .children(event.map_pools.iter().map(|pool| {
                let selected = held == Some(&pool.id);
                panel
                    .write_named(
                        format!("assign-{}-{}", round.key, pool.id),
                        pool.name.clone(),
                        TourneyWrite::AssignPool {
                            tournament_id: event.id.clone(),
                            round_key: round.key.clone(),
                            pool_id: if selected {
                                String::new()
                            } else {
                                pool.id.clone()
                            },
                        },
                    )
                    .selected(selected)
                    .toggled(selected)
            }))
            .when(event.map_pools.len() > 1, |row| {
                row.child(combine(panel, title))
            })
    }))
}

fn combine(panel: &Manage<'_>, round: String) -> gpui_kit::component::button::Button {
    let core = panel.core.clone();
    let id = panel.event.id.clone();
    let pools: Vec<_> = panel
        .event
        .map_pools
        .iter()
        .map(|pool| (pool.id.clone(), pool.name.clone(), pool.map_ids.clone()))
        .collect();
    panel.dialog_button("tournaments.pools.combine", move || {
        let id = id.clone();
        let pools = pools.clone();
        let name = t_args("tournaments.pools.combinedName", &[("round", &round)]);
        let fields = vec![
            Field::note(t("tournaments.pools.combineHint")),
            Field::multi(
                "pools",
                "tournaments.pools.heading",
                pools
                    .iter()
                    .map(|(id, name, _)| (id.clone(), name.clone()))
                    .collect(),
                Vec::new(),
            ),
        ];
        Dialog::new(
            &core,
            "tournaments.pools.combineTitle",
            "tournaments.pools.combineAction",
            fields,
            move |v| {
                if v.list("pools").len() < 2 {
                    return None;
                }
                let mut map_ids = Vec::new();
                for id in v.list("pools") {
                    for map in &pools.iter().find(|pool| &pool.0 == id)?.2 {
                        if !map_ids.contains(map) {
                            map_ids.push(map.clone());
                        }
                    }
                }
                Some(TourneyWrite::SavePool {
                    tournament_id: id.clone(),
                    pool: PoolDraft {
                        name: name.clone(),
                        map_ids,
                        ..Default::default()
                    },
                })
            },
        )
    })
}

fn round_key_label(round: &RoundKey) -> String {
    let key = match round.bracket {
        BracketSide::GrandFinal => "tournaments.pools.roundGrandFinal",
        BracketSide::ThirdPlace => "tournaments.bracket.thirdPlace",
        BracketSide::Swiss => "tournaments.pools.roundSwiss",
        // Neither is the end of the event, so neither gets the final's names.
        BracketSide::Decider => "tournaments.bracket.decider",
        BracketSide::QualifierWinners | BracketSide::QualifierLosers => {
            return crate::views::tournaments::shared::qualifier_round(round.bracket, round.round);
        }
        BracketSide::Losers if round.round == round.last_round => {
            "tournaments.pools.roundLosersFinal"
        }
        BracketSide::Losers => "tournaments.pools.roundLosers",
        BracketSide::Winners if round.round == round.last_round => "tournaments.pools.roundFinal",
        BracketSide::Winners if round.round == round.last_round - 1 => {
            "tournaments.pools.roundSemi"
        }
        BracketSide::Winners if round.round == round.last_round - 2 => {
            "tournaments.pools.roundQuarter"
        }
        _ => "tournaments.bracket.round",
    };
    t_args(key, &[("round", &round.round.to_string())])
}

#[cfg(test)]
mod tests {
    use super::{copy_targets, MapPool};

    #[test]
    fn manage_pool_validates_the_steps_the_organiser_added() {
        let values = || {
            super::Values::with_text(&[("name", "Quarter-finals"), ("best", "3")])
                .with_list("maps", &["map-a", "map-b", "map-c"])
        };
        let incomplete = super::read_pool(&values().with_list("steps", &["pick:A"]), None).unwrap();
        assert_eq!(
            incomplete.rejection(),
            Some(super::PoolRejection::StepCountWrong { wanted: 2, got: 1 })
        );
        let complete =
            super::read_pool(&values().with_list("steps", &["pick:A", "pick:B"]), None).unwrap();
        assert_eq!(complete.rejection(), None);
        assert_eq!(super::step_value(complete.sequence[1]), "pick:B");
        assert!(super::read_pool(&values(), None)
            .unwrap()
            .sequence
            .is_empty());
    }

    #[test]
    fn manage_pool_order_only_copies_to_other_pools_of_the_same_size() {
        let pools = [
            pool("source", &["a"]),
            pool("same", &["b"]),
            pool("different", &["a", "b"]),
        ];
        let (eligible, other) = copy_targets(&pools[0], &pools);
        assert_eq!(eligible, [&pools[1]]);
        assert_eq!(other, [&pools[2]]);
    }

    fn pool(id: &str, map_ids: &[&str]) -> MapPool {
        MapPool {
            id: id.into(),
            name: id.into(),
            map_ids: map_ids.iter().map(ToString::to_string).collect(),
            sequence: Vec::new(),
            best_of: None,
            published: false,
            publish_at: None,
        }
    }
}
