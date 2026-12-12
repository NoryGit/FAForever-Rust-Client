pub(super) mod format;

use faf_domain::state::tourney::*;
use gpui_kit::component::{Disableable, WindowExt};
use gpui_kit::prelude::*;
use gpui_kit::*;

use crate::core::Core;
use crate::datetime;
use crate::i18n::{t, t_args, t_count};
use crate::theme::tokens;

use super::super::TournamentsView;
use super::form::{load_status, Choices, Dialog, Field, Form, Values};
use super::{actions, button, card, images, muted, row, stack, Manage};

pub(super) fn edit_dialog(panel: &Manage<'_>) -> impl Fn() -> Dialog + 'static {
    let event = panel.event;
    let core = panel.core.clone();
    let id = event.id.clone();
    let draft = draft_of(event);
    let series = series_choices(&panel.state.series);
    move || {
        tournament_form(
            &core,
            Some(id.clone()),
            draft.clone(),
            series.clone(),
            false,
            false,
            None,
        )
    }
}

pub(super) fn render(panel: &Manage<'_>) -> Div {
    let event = panel.event;
    let colors = panel.colors;
    let edit = panel.lists.and_then(|lists| lists.forms.settings.clone());
    stack(colors)
        .child(
            card("tournaments.manage.settings", colors)
                .children(edit)
                .when(event.may_repull_ratings(), |body| {
                    let count = event.players.len() as i64;
                    body.child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(t("tournaments.ratings.repullTitle")),
                    )
                    .child(muted(
                        t_count("tournaments.ratings.repullHint", count),
                        colors,
                    ))
                    .child(
                        actions(colors).child(
                            panel
                                .write_named(
                                    "manage-repull",
                                    t_count("tournaments.ratings.repull", count),
                                    panel.admin(TourneyAdmin::RepullRatings),
                                )
                                .disabled(panel.busy() || count == 0),
                        ),
                    )
                }),
        )
        .when(event.may_edit_format(), |node| {
            node.child(format::render(panel))
        })
        .child(images::render(panel))
}

pub(in crate::views::tournaments) fn open_create(
    core: &Entity<Core>,
    view: WeakEntity<TournamentsView>,
    proposal_only: bool,
    can_propose: bool,
    window: &mut Window,
    cx: &mut App,
) {
    for read in [
        TourneyRead::LoadSeries,
        TourneyRead::LoadPresets,
        TourneyRead::LoadCopySources,
    ] {
        core.read(cx).dispatch(read);
    }
    let draft = TourneyDraft {
        formation: Formation::Open,
        proposal: proposal_only,
        ..TourneyDraft::new()
    };
    show_create(core, view, draft, proposal_only, can_propose, window, cx);
}

fn show_create(
    core: &Entity<Core>,
    view: WeakEntity<TournamentsView>,
    draft: TourneyDraft,
    proposal_only: bool,
    can_propose: bool,
    window: &mut Window,
    cx: &mut App,
) {
    let series = core
        .read(cx)
        .read(|state| series_choices(&state.tourney.series));
    let after = view.clone();
    tournament_form(
        core,
        None,
        draft,
        series,
        proposal_only,
        can_propose,
        Some(view),
    )
    .on_saved(move |_, cx| {
        let _ = after.update(cx, |view, cx| {
            view.list_visible = false;
            cx.notify();
        });
    })
    .open(window, cx);
}

pub(super) fn series_choices(series: &[TourneySeries]) -> Choices {
    std::iter::once((String::new(), t("tournaments.form.seriesNone")))
        .chain(
            series
                .iter()
                .map(|series| (series.id.clone(), series.name.clone())),
        )
        .collect()
}

const RATING_KINDS: &[(&str, &str)] = &[
    ("global", "tournaments.rating.global"),
    ("1v1", "tournaments.rating.ladder"),
    ("2v2", "tournaments.rating.team2v2"),
    ("3v3", "tournaments.rating.team3v3"),
    ("4v4", "tournaments.rating.team4v4"),
    ("rc", "tournaments.rating.combined"),
    ("none", "tournaments.rating.none"),
];

fn tournament_form(
    core: &Entity<Core>,
    id: Option<String>,
    held: TourneyDraft,
    series: Choices,
    proposal_only: bool,
    can_propose: bool,
    starters: Option<WeakEntity<TournamentsView>>,
) -> Dialog {
    let create = id.is_none();
    let title = if create {
        if proposal_only {
            "tournaments.form.proposeTitle"
        } else {
            "tournaments.form.createTitle"
        }
    } else {
        "tournaments.form.editTitle"
    };
    let save = if create {
        if proposal_only {
            "tournaments.form.proposeCreate"
        } else {
            "tournaments.form.create"
        }
    } else {
        "tournaments.form.save"
    };
    let mut fields = Vec::new();
    if proposal_only {
        fields.push(Field::note(t("tournaments.form.proposeIntro")));
    } else if create && can_propose {
        fields.push(Field::options(
            "host-mode",
            "tournaments.form.hostMode",
            if held.proposal { "proposal" } else { "host" },
            &[
                ("host", "tournaments.form.hostMyself"),
                ("proposal", "tournaments.form.proposeIt"),
            ],
        ));
        fields.push(Field::note(t("tournaments.form.proposeIntro")).when(proposing));
    }
    fields.extend([
        Field::text("name", "tournaments.form.name", &held.name),
        Field::area(
            "description",
            "tournaments.form.description",
            &held.description,
        ),
        Field::note(t("tournaments.form.markdownHint")),
        Field::note(t("tournaments.form.pasteHint")),
        Field::area(
            "lobby",
            "tournaments.form.lobbyOptions",
            &held.lobby_options,
        )
        .placeholder("tournaments.form.lobbyOptionsPlaceholder"),
        Field::text("mods", "tournaments.form.mods", &held.mods)
            .placeholder("tournaments.form.modsPlaceholder"),
        Field::heading("tournaments.form.rewardsLegend"),
        Field::select(
            "currency",
            t("tournaments.form.prizeCurrency"),
            held.prize.map_or("", |p| p.currency.as_wire()),
            std::iter::once((String::new(), t("tournaments.form.prizeNone")))
                .chain(
                    [Currency::Usd, Currency::Eur, Currency::Rub]
                        .map(|code| (code.as_wire().into(), code.as_wire().into())),
                )
                .collect(),
        ),
        Field::text(
            "prize",
            "tournaments.form.prizeAmount",
            held.prize.map_or_else(String::new, |p| {
                format!("{:.2}", f64::from(p.amount_cents) / 100.)
            }),
        )
        .when(|v| !v.text("currency").is_empty()),
        Field::note(t("tournaments.form.prizeHint")),
        Field::area("rewards", "tournaments.form.rewards", &held.rewards)
            .placeholder("tournaments.form.rewardsPlaceholder"),
        Field::area("sponsors", "tournaments.form.sponsors", &held.sponsors)
            .placeholder("tournaments.form.sponsorsPlaceholder"),
        Field::heading("tournaments.form.streams"),
    ]);
    for i in 0..10 {
        let stream = held.streams.get(i);
        let url = format!("stream-{i}");
        let info = format!("stream-info-{i}");
        let show = move |v: &Values| {
            i == 0
                || !v.text(&format!("stream-{}", i - 1)).trim().is_empty()
                || !v.text(&format!("stream-{i}")).is_empty()
                || !v.text(&format!("stream-info-{i}")).is_empty()
        };
        fields.push(
            Field::text(
                &url,
                "tournaments.form.streamUrl",
                stream.map_or("", |s| &s.url),
            )
            .when(show),
        );
        fields.push(
            Field::text(
                &info,
                "tournaments.form.streamInfo",
                stream.map_or("", |s| &s.info),
            )
            .placeholder("tournaments.form.streamInfoPlaceholder")
            .when(show),
        );
    }
    fields.extend([
        Field::note(t("tournaments.form.streamHint")),
        Field::heading("tournaments.form.format"),
    ]);
    if create {
        fields.push(
            Field::options(
                "category",
                "tournaments.form.category",
                if held.category == TourneyCategory::Official {
                    "official"
                } else {
                    "community"
                },
                &[
                    ("community", "tournaments.form.categoryCommunity"),
                    ("official", "tournaments.form.categoryOfficial"),
                ],
            )
            .when(move |v| !proposing(v) && !proposal_only),
        );
        let format = format_of(&held);
        format::structure_fields(&mut fields, &format, true, true);
        fields.push(
            Field::heading("tournaments.form.matchLengths")
                .when(|v| v.text("competition") != "ffa"),
        );
        format::plan_fields(&mut fields, held.plan);
        format::extras_fields(&mut fields, &format, true);
        format::stop_fields(&mut fields, held.stop_at_alive);
    } else {
        fields.push(Field::note(t("tournaments.form.formatFixed")));
    }
    fields.extend([
        Field::heading("tournaments.form.fieldLegend"),
        Field::text("min-teams", "tournaments.form.minTeams", held.min_teams),
    ]);
    if create {
        fields.extend([
            Field::text("max-teams", "tournaments.form.maxTeams", held.max_teams),
            Field::options(
                "seeding",
                "tournaments.form.seeding",
                held.seeding.as_wire(),
                &[
                    ("rating", "tournaments.form.seedRating"),
                    ("random", "tournaments.form.seedRandom"),
                    ("manual", "tournaments.form.seedManual"),
                ],
            ),
        ]);
    }
    fields.extend([
        Field::note(t("tournaments.form.teamsHint")),
        Field::select(
            "series",
            t("tournaments.form.series"),
            held.series_id.as_deref().unwrap_or_default(),
            series,
        )
        .live_choices(|core| core.read(|state| series_choices(&state.tourney.series))),
        Field::heading("tournaments.form.dates"),
        Field::date("event-date", "tournaments.form.eventDate", held.event_date),
        Field::day("add-day", "tournaments.form.addDay").when(|_| false),
        Field::days(held.event_days.clone())
            .when(|v| v.date("event-date").is_some_and(|date| date.is_some())),
        Field::date(
            "opens",
            "tournaments.form.signupOpens",
            held.signup_opens_at,
        ),
        Field::date(
            "closes",
            "tournaments.form.signupCloses",
            held.signup_closes_at,
        ),
        Field::date(
            "rating-date",
            "tournaments.form.ratingDate",
            held.rating_date,
        )
        .disable_when(|v| v.text("rating-kind") == "none"),
        Field::note(t("tournaments.form.ratingDateHint")),
        Field::date(
            "checkin",
            "tournaments.form.checkInDeadline",
            held.check_in_deadline,
        ),
        Field::note(t("tournaments.form.checkInHint")),
        Field::heading("tournaments.form.ratingLegend"),
        Field::options(
            "rating-kind",
            "tournaments.form.ratingKind",
            held.rating_kind.as_wire(),
            RATING_KINDS,
        ),
    ]);
    if !create {
        fields.push(Field::note(t("tournaments.form.ratingKindEditHint")));
    }
    let held_is_team = held.team_size > 1 && held.competition == Competition::Team;
    fields.extend([
        Field::number("min-rating", "tournaments.form.minRating", held.rating.min),
        Field::number("max-rating", "tournaments.form.maxRating", held.rating.max),
        Field::number(
            "max-team-rating",
            "tournaments.form.maxTeamRating",
            held.rating.max_team,
        )
        .when(move |v| {
            if create {
                v.text("competition") != "ffa" && v.number("team-size").is_some_and(|n| n > 1)
            } else {
                held_is_team
            }
        }),
        Field::number("rating-cap", "tournaments.form.ratingCap", held.rating.cap),
        Field::options(
            "signup",
            "tournaments.form.signupMode",
            held.signup_mode.as_wire(),
            &[
                ("open", "tournaments.form.signupOpen"),
                ("request", "tournaments.form.signupRequest"),
                ("invite", "tournaments.form.signupInvite"),
            ],
        ),
        Field::note(t("tournaments.form.ratingGateHint")),
        Field::check(
            "player-reporting",
            "tournaments.form.playerReporting",
            held.player_reporting,
        ),
        Field::note(t("tournaments.form.playerReportingHint")),
    ]);
    if create {
        fields.push(
            Field::heading("tournaments.form.vetoLegend").when(|v| v.text("competition") != "ffa"),
        );
        format::veto_fields(&mut fields, held.veto.clone(), true);
        fields.push(
            Field::note(t("tournaments.form.vetoHint")).when(|v| v.text("competition") != "ffa"),
        );
    }
    let initial = held.clone();
    let validation_draft = held.clone();
    let event_id = id.clone();
    let pictures = held.pending_images.clone();
    Dialog::new(core, title, save, fields, move |v| {
        let draft = read_draft(v, &held, create, proposal_only)?;
        if !draft.is_submittable() {
            return None;
        }
        Some(if let Some(id) = &id {
            TourneyWrite::EditInfo {
                tournament_id: id.clone(),
                draft,
            }
        } else {
            TourneyWrite::Create { draft }
        })
    })
    .saving_label("tournaments.form.saving")
    .rich_text(event_id, pictures)
    .top(move |form, _, cx| {
        if let Some(view) = &starters {
            starter_controls(form, view, &initial, proposal_only, can_propose, cx)
        } else {
            div()
        }
    })
    .extra(move |form, _, cx| {
        let colors = tokens(cx);
        let invalid = read_draft(&form.values, &validation_draft, create, proposal_only)
            .and_then(|draft| draft.rejection());
        div().children(invalid.map(|reason| {
            muted(
                t(match reason {
                    DraftRejection::NameRequired => "tournaments.form.nameRequired",
                    DraftRejection::TeamSizeOutOfRange => "tournaments.form.teamSizeOutOfRange",
                    DraftRejection::RatingRangeInverted => "tournaments.form.ratingRangeInverted",
                    DraftRejection::RatingGateWithoutRating => {
                        "tournaments.form.ratingGateWithoutRating"
                    }
                    DraftRejection::SignupWindowInverted => "tournaments.form.signupWindowInverted",
                }),
                colors,
            )
        }))
    })
}

fn proposing(v: &Values) -> bool {
    v.text("host-mode") == "proposal"
}

fn read_draft(
    v: &Values,
    held: &TourneyDraft,
    create: bool,
    proposal_only: bool,
) -> Option<TourneyDraft> {
    let mut next = held.clone();
    next.name = v.text("name").trim().into();
    next.description = v.text("description").into();
    next.rewards = v.text("rewards").into();
    next.sponsors = v.text("sponsors").into();
    next.lobby_options = v.text("lobby").into();
    next.mods = v.text("mods").into();
    next.series_id = (!v.text("series").is_empty()).then(|| v.text("series").to_owned());
    next.event_date = v.date("event-date")?;
    next.event_days = if next.event_date.is_some() {
        event_days(v.list("days").iter().map(String::as_str))?
    } else {
        Vec::new()
    };
    if let Some(day) = next.event_days.first() {
        let instant = super::form::local_input(next.event_date);
        let time = instant.get(11..).unwrap_or("00:00");
        next.event_date = Some(super::form::local_seconds(&format!("{day} {time}"))?);
        if next.event_days.len() == 1 {
            next.event_days.clear();
        }
    }
    next.signup_opens_at = v.date("opens")?;
    next.signup_closes_at = v.date("closes")?;
    next.check_in_deadline = v.date("checkin")?;
    next.rating_date = v.date("rating-date")?;
    next.min_teams = v.optional_number("min-teams")?.unwrap_or(0).max(0);
    next.signup_mode = SignupMode::from_wire(v.text("signup"));
    next.player_reporting = v.flag("player-reporting");
    next.rating_kind = RatingKind::from_wire(v.text("rating-kind"));
    next.rating = RatingGate {
        min: v.optional_number("min-rating")?,
        max: v.optional_number("max-rating")?,
        max_team: v.optional_number("max-team-rating")?,
        cap: v.optional_number("rating-cap")?,
    };
    next.prize = if let Some(currency) = Currency::from_wire(v.text("currency")) {
        let amount = v
            .text("prize")
            .trim()
            .replace(',', ".")
            .parse::<f64>()
            .ok()?;
        let cents = (amount * 100.).round();
        if !(1. ..=f64::from(i32::MAX)).contains(&cents) {
            return None;
        }
        Some(Prize {
            currency,
            amount_cents: cents as i32,
        })
    } else {
        None
    };
    next.streams = (0..10)
        .filter_map(|i| {
            let url = v.text(&format!("stream-{i}")).trim();
            (!url.is_empty()).then_some((i, url))
        })
        .map(|(i, url)| {
            let parsed = reqwest::Url::parse(url).ok()?;
            if !matches!(parsed.scheme(), "http" | "https") || !parsed.has_host() {
                return None;
            }
            Some(Stream {
                url: url.into(),
                info: v.text(&format!("stream-info-{i}")).trim().into(),
            })
        })
        .collect::<Option<_>>()?;
    if create {
        let format = format::read_format(v, format_of(held), true)?;
        next.proposal = proposal_only || proposing(v);
        next.category = if next.proposal {
            TourneyCategory::Community
        } else {
            TourneyCategory::from_wire(v.text("category"))
        };
        next.max_teams = v.optional_number("max-teams")?.unwrap_or(0).max(0);
        next.seeding = Seeding::from_wire(v.text("seeding"));
        next.competition = format.competition;
        next.team_size = format.team_size;
        next.formation = format.formation;
        next.bracket_kind = format.bracket_kind;
        next.draft_order = format.draft_order;
        next.swiss = format.swiss;
        next.picks = format.picks;
        next.tiebreak = format.tiebreak;
        next.plan = format::read_plan(v, &format);
        next.ffa = format.ffa;
        next.stop_at_alive = if format.competition == Competition::Team
            && format.bracket_kind != BracketKind::Swiss
        {
            if v.flag("stop-on") {
                v.number("stop").filter(|n| *n >= 2)?
            } else {
                0
            }
        } else {
            0
        };
        next.veto = format::read_veto(v);
        if format.competition == Competition::FreeForAll {
            next.veto.enabled = false;
        }
    }
    Some(next)
}

fn event_days(values: impl IntoIterator<Item = impl AsRef<str>>) -> Option<Vec<String>> {
    let mut days = Vec::new();
    for day in values {
        let day = day.as_ref();
        let stamp = datetime::parse_instant(day)?;
        let date = datetime::LocalTime::at(stamp, 0);
        if day != format!("{:04}-{:02}-{:02}", date.year, date.month, date.day) {
            return None;
        }
        days.push(day.to_string());
    }
    days.sort();
    days.dedup();
    Some(days)
}

fn draft_of(event: &Tourney) -> TourneyDraft {
    let format = FormatDraft::of(event);
    TourneyDraft {
        swiss: format.swiss,
        picks: format.picks,
        tiebreak: format.tiebreak,
        stop_at_alive: event.stop_at_alive,
        ffa: format.ffa,
        name: event.name.clone(),
        description: event.description.clone(),
        rewards: event.rewards.clone(),
        sponsors: event.sponsors.clone(),
        lobby_options: event.lobby_options.clone(),
        mods: event.mods.clone(),
        prize: event.prize,
        streams: event.streams.clone(),
        series_id: event.series_id.clone(),
        plan: event.plan,
        veto: event.veto.clone(),
        min_teams: event.min_teams,
        draft_order: event.draft_order,
        category: event.category,
        competition: event.competition,
        team_size: event.team_size,
        formation: event.formation,
        bracket_kind: event.bracket_kind,
        seeding: event.seeding,
        rating_kind: event.rating_kind,
        signup_mode: event.signup_mode,
        event_date: event.event_date,
        signup_opens_at: event.signup_opens_at,
        signup_closes_at: event.signup_closes_at,
        rating_date: event.rating_date,
        rating: event.rating.clone(),
        max_teams: event.max_teams,
        player_reporting: event.player_reporting,
        check_in_deadline: event.check_in_deadline,
        event_days: event.event_days.clone(),
        ..TourneyDraft::default()
    }
}

fn format_of(draft: &TourneyDraft) -> FormatDraft {
    FormatDraft {
        swiss: draft.swiss,
        picks: draft.picks,
        tiebreak: draft.tiebreak,
        ffa: draft.ffa.clone(),
        competition: draft.competition,
        team_size: draft.team_size,
        formation: draft.formation,
        bracket_kind: draft.bracket_kind,
        draft_order: draft.draft_order,
    }
}

fn template_draft(event: &Tourney) -> TourneyDraft {
    TourneyDraft {
        event_date: None,
        signup_opens_at: None,
        signup_closes_at: None,
        rating_date: None,
        check_in_deadline: None,
        event_days: Vec::new(),
        ..draft_of(event)
    }
}

fn preset_draft(mut draft: TourneyDraft, preset: &TourneyPreset) -> TourneyDraft {
    let Some(event) = preset.apply.as_ref().filter(|_| preset.allowed) else {
        return draft;
    };
    let format = FormatDraft::of(event);
    draft.preset_id = Some(preset.id.clone());
    draft.category = TourneyCategory::Official;
    draft.competition = event.competition;
    draft.team_size = event.team_size;
    draft.formation = event.formation;
    draft.bracket_kind = event.bracket_kind;
    draft.seeding = event.seeding;
    draft.rating_kind = event.rating_kind;
    draft.max_teams = event.max_teams;
    draft.signup_mode = event.signup_mode;
    draft.player_reporting = event.player_reporting;
    draft.plan = event.plan;
    draft.swiss = format.swiss;
    draft.picks = format.picks;
    draft.tiebreak = format.tiebreak;
    draft
}

fn starter_controls(
    form: &Form,
    view: &WeakEntity<TournamentsView>,
    initial: &TourneyDraft,
    proposal_only: bool,
    can_propose: bool,
    cx: &mut Context<Form>,
) -> Div {
    let colors = tokens(cx).clone();
    let copy = form.core.read(cx).read(|state| {
        let state = &state.tourney;
        (
            state.copy_sources.clone(),
            state.copy_sources_status.clone(),
            state.template.clone(),
            state.template_status.clone(),
            state.presets.clone(),
        )
    });
    let requested = form.values.text("requested-template");
    let core = form.core.clone();
    let busy = form.busy(cx);
    let mut content = stack(&colors);
    if !copy.0.is_empty() {
        content = content.child(
            card("tournaments.create.copyLegend", &colors)
                .child(muted(t("tournaments.create.copyHint"), &colors))
                .children(copy.0.into_iter().map(|source| {
                    let tournament_id = source.id.clone();
                    let core = core.clone();
                    row(&colors, source.name).child(
                        button(
                            SharedString::from(format!("template-{}", source.id)),
                            t("tournaments.create.fill"),
                        )
                        .disabled(busy || matches!(copy.3, TourneyLoadStatus::Loading))
                        .on_click(cx.listener(move |form, _, _, cx| {
                            form.set("requested-template", tournament_id.clone(), cx);
                            core.read(cx).dispatch(TourneyRead::LoadTemplate {
                                tournament_id: tournament_id.clone(),
                            });
                        })),
                    )
                })),
        );
    }
    content = content.children(load_status(&copy.1, &colors));
    if !requested.is_empty() {
        content = content.children(load_status(&copy.3, &colors));
        if let Some(template) = copy.2.filter(|template| {
            template.id == requested && matches!(copy.3, TourneyLoadStatus::Ready)
        }) {
            let core = core.clone();
            let view = view.clone();
            let draft = template_draft(&template);
            content = content.child(
                actions(&colors).child(
                    button("apply-tournament-template", t("tournaments.create.fill"))
                        .disabled(busy)
                        .label(t_args(
                            "tournaments.create.filled",
                            &[("name", &template.name)],
                        ))
                        .on_click(move |_, window, cx| {
                            replace_create(
                                &core,
                                view.clone(),
                                draft.clone(),
                                proposal_only,
                                can_propose,
                                window,
                                cx,
                            )
                        }),
                ),
            );
        }
    }
    let blank = TourneyDraft {
        proposal: proposal_only,
        ..TourneyDraft::new()
    };
    if !requested.is_empty() || initial != &blank {
        let core = core.clone();
        let view = view.clone();
        content = content.child(
            actions(&colors).child(
                button("start-blank", t("tournaments.create.startBlank"))
                    .disabled(busy)
                    .on_click(move |_, window, cx| {
                        replace_create(
                            &core,
                            view.clone(),
                            blank.clone(),
                            proposal_only,
                            can_propose,
                            window,
                            cx,
                        );
                    }),
            ),
        );
    }
    if !copy.4.is_empty() && !proposal_only && !proposing(&form.values) {
        let reset_core = core.clone();
        let reset_view = view.clone();
        let held = initial.clone();
        let valid = read_draft(&form.values, initial, true, proposal_only).is_some();
        let reset = button(
            "clear-tournament-preset",
            t("tournaments.create.presetNone"),
        )
        .disabled(busy || initial.preset_id.is_none())
        .on_click(cx.listener(move |form, _, window, cx| {
            if let Some(mut current) = read_draft(&form.values, &held, true, proposal_only) {
                current.preset_id = None;
                current.pending_images = form.pending_images();
                replace_create(
                    &reset_core,
                    reset_view.clone(),
                    current,
                    proposal_only,
                    can_propose,
                    window,
                    cx,
                );
            }
        }));
        content = content.child(
            card("tournaments.create.presetLegend", &colors)
                .child(actions(&colors).child(reset))
                .children(copy.4.into_iter().map(|preset| {
                    let initial = initial.clone();
                    let core = core.clone();
                    let view = view.clone();
                    let allowed = preset.allowed && preset.apply.is_some();
                    let selected = initial.preset_id.as_deref() == Some(&preset.id);
                    let detail = if allowed {
                        None
                    } else {
                        Some(t_args(
                            "tournaments.create.presetRestricted",
                            &[("name", &preset.name)],
                        ))
                    };
                    let summary = preset.blurb.clone();
                    let notes = preset.notes.clone();
                    let caption = if allowed {
                        preset.name.clone()
                    } else {
                        t_args(
                            "tournaments.create.presetRestrictedOption",
                            &[("name", &preset.name)],
                        )
                    };
                    stack(&colors)
                        .child(
                            row(&colors, caption).child(
                                button(
                                    SharedString::from(format!("preset-{}", preset.id)),
                                    t("tournaments.create.fill"),
                                )
                                .disabled(busy || !allowed || selected || !valid)
                                .on_click(cx.listener(
                                    move |form, _, window, cx| {
                                        if let Some(mut current) =
                                            read_draft(&form.values, &initial, true, proposal_only)
                                        {
                                            current.pending_images = form.pending_images();
                                            replace_create(
                                                &core,
                                                view.clone(),
                                                preset_draft(current, &preset),
                                                proposal_only,
                                                can_propose,
                                                window,
                                                cx,
                                            );
                                        }
                                    },
                                )),
                            ),
                        )
                        .children(detail.map(|text| muted(text, &colors)))
                        .when(selected, |card| {
                            card.when(!summary.is_empty(), |card| card.child(summary))
                                .children(notes.into_iter().map(|note| muted(note, &colors)))
                                .child(muted(t("tournaments.create.presetEditable"), &colors))
                        })
                })),
        );
    }
    content
}

fn replace_create(
    core: &Entity<Core>,
    view: WeakEntity<TournamentsView>,
    draft: TourneyDraft,
    proposal_only: bool,
    can_propose: bool,
    window: &mut Window,
    cx: &mut App,
) {
    let core = core.clone();
    window.close_dialog(cx);
    window.defer(cx, move |window, cx| {
        show_create(&core, view, draft, proposal_only, can_propose, window, cx)
    });
}

#[cfg(test)]
mod tests {
    use faf_domain::state::tourney::{
        BracketKind, Seeding, SignupMode, Tourney, TourneyDraft, TourneyPreset,
    };

    use super::{draft_of, event_days, preset_draft, template_draft};

    #[test]
    fn manage_schedule_preserves_the_local_time_on_the_earliest_day() {
        let values = super::Values::with_text(&[
            ("name", "Weekend Cup"),
            ("event-date", "2026-12-12 18:30"),
        ])
        .with_list("days", &["2026-12-12", "2026-12-11"]);
        let draft = super::read_draft(&values, &TourneyDraft::new(), false, false).unwrap();
        assert_eq!(draft.event_days, ["2026-12-11", "2026-12-12"]);
        assert_eq!(
            super::super::form::local_input(draft.event_date),
            "2026-12-11 18:30:00"
        );

        let remaining = values.with_list("days", &["2026-12-12"]);
        let draft = super::read_draft(&remaining, &TourneyDraft::new(), false, false).unwrap();
        assert!(draft.event_days.is_empty());
        assert_eq!(
            super::super::form::local_input(draft.event_date),
            "2026-12-12 18:30:00"
        );
    }

    #[test]
    fn manage_template_copies_settings_without_dates() {
        let event = Tourney {
            name: "Cup".into(),
            seeding: Seeding::Manual,
            signup_mode: SignupMode::Invite,
            event_date: Some(100),
            rating_date: Some(101),
            check_in_deadline: Some(102),
            signup_opens_at: Some(103),
            signup_closes_at: Some(104),
            event_days: vec!["2026-11-27".into()],
            player_reporting: false,
            max_teams: 12,
            ..Default::default()
        };
        let edit = draft_of(&event);
        assert_eq!(edit.event_date, event.event_date);
        assert_eq!(edit.event_days, event.event_days);
        assert!(!edit.player_reporting);
        let copied = template_draft(&event);
        assert_eq!(copied.name, "Cup");
        assert_eq!(copied.seeding, Seeding::Manual);
        assert_eq!(copied.signup_mode, SignupMode::Invite);
        assert_eq!(copied.max_teams, 12);
        assert!(copied.event_days.is_empty());
        assert_eq!(
            [
                copied.event_date,
                copied.rating_date,
                copied.check_in_deadline,
                copied.signup_opens_at,
                copied.signup_closes_at
            ],
            [None; 5]
        );
    }

    #[test]
    fn manage_preset_preserves_event_details() {
        let initial = TourneyDraft {
            name: "Edition 2".into(),
            event_date: Some(123),
            ..TourneyDraft::new()
        };
        let preset = TourneyPreset {
            id: "invitational".into(),
            name: String::new(),
            blurb: String::new(),
            notes: Vec::new(),
            allowed: true,
            apply: Some(Box::new(Tourney {
                bracket_kind: BracketKind::Swiss,
                team_size: 1,
                signup_mode: SignupMode::Invite,
                ..Default::default()
            })),
        };
        let draft = preset_draft(initial, &preset);
        assert_eq!(draft.preset_id.as_deref(), Some("invitational"));
        assert_eq!(draft.name, "Edition 2");
        assert_eq!(draft.event_date, Some(123));
        assert_eq!(draft.bracket_kind, BracketKind::Swiss);
        assert_eq!(draft.team_size, 1);
        assert_eq!(draft.signup_mode, SignupMode::Invite);
    }

    #[test]
    fn manage_event_days_sorts_and_checks_calendar_dates() {
        assert_eq!(
            event_days(["2026-12-01", "2026-11-27", "2026-11-27"]).unwrap(),
            ["2026-11-27", "2026-12-01"]
        );
        assert!(event_days(["2026-02-30"]).is_none());
    }
}
