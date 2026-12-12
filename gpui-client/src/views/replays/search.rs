use crate::checkbox::CheckboxText;
use crate::menu::AccessibleMenu;
use faf_domain::protocol::replay_query::{login_matches, ReplaySortField};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::menu::PopupMenuItem;
use gpui_kit::component::slider::{SliderEvent, SliderState, SliderValue};
use serde_json::{json, Value};

use super::*;
use crate::views::date_input;

const SHORT_GAME_MINUTES: i32 = 5;
const ALL_TIME_AFTER: &str = "2010-01-01";

#[derive(Clone, Copy, PartialEq, Eq)]
enum Field {
    Player,
    Map,
    Title,
    Id,
    Mod,
    RatingMin,
    RatingMax,
    Slot,
    After,
    Before,
    Host,
    MapAuthor,
    DurationMin,
    DurationMax,
    PlayersMin,
    PlayersMax,
    SizeMin,
    SizeMax,
    ReviewMin,
    ReviewMax,
    SlotsMin,
    SlotsMax,
    Recorder,
    SimMod,
    Note,
    Tags,
}

impl Field {
    fn label(self) -> &'static str {
        match self {
            Self::Player => "replays.search.player",
            Self::Map => "replays.search.map",
            Self::Title => "replays.search.gameTitle",
            Self::Id => "replays.search.replayId",
            Self::Mod => "replays.search.mod",
            Self::RatingMin => "training.contribute.ratingMin",
            Self::RatingMax => "training.contribute.ratingMax",
            Self::Slot => "replays.search.slot",
            Self::After => "replays.search.playedAfter",
            Self::Before => "replays.search.playedBefore",
            Self::Host => "replays.filters.host",
            Self::MapAuthor => "replays.filters.mapAuthor",
            Self::DurationMin | Self::DurationMax => "replays.filters.duration",
            Self::PlayersMin | Self::PlayersMax => "replays.filters.playerCount",
            Self::SizeMin | Self::SizeMax => "replays.filters.mapSize",
            Self::ReviewMin | Self::ReviewMax => "replays.filters.reviewScore",
            Self::SlotsMin | Self::SlotsMax => "replays.filters.mapSlots",
            Self::Recorder => "replays.search.recorder",
            Self::SimMod => "replays.search.simMod",
            Self::Note => "replays.search.noteOrTag",
            Self::Tags => "replays.notes.tags",
        }
    }

    fn is_date(self) -> bool {
        matches!(self, Self::After | Self::Before)
    }

    fn placeholder(self) -> &'static str {
        match self {
            Self::Player => "replays.search.anyPlayer",
            Self::Map => "replays.search.anyMap",
            Self::Title => "replays.search.anyTitle",
            Self::Mod => "replays.search.anyMod",
            Self::Tags => "replays.notes.tagsPlaceholder",
            Self::Slot => "replays.search.anySlot",
            Self::RatingMin
            | Self::DurationMin
            | Self::PlayersMin
            | Self::SizeMin
            | Self::ReviewMin
            | Self::SlotsMin => "replays.range.min",
            Self::RatingMax
            | Self::DurationMax
            | Self::PlayersMax
            | Self::SizeMax
            | Self::ReviewMax
            | Self::SlotsMax => "replays.range.max",
            _ => self.label(),
        }
    }
}

pub(super) const ONLINE_SORTS: [(ReplaySortField, &str); 8] = [
    (ReplaySortField::StartTime, "replays.search.sort.datePlayed"),
    (ReplaySortField::EndTime, "replays.search.sort.dateFinished"),
    (ReplaySortField::Duration, "replays.search.sort.duration"),
    (
        ReplaySortField::ReviewScore,
        "replays.search.sort.reviewScore",
    ),
    (ReplaySortField::Title, "replays.search.sort.gameTitle"),
    (ReplaySortField::Id, "replays.search.sort.replayId"),
    (
        ReplaySortField::VictoryCondition,
        "replays.search.sort.victoryCondition",
    ),
    (
        ReplaySortField::AverageRating,
        "replays.search.sort.averageRating",
    ),
];

pub(super) const LOCAL_SORTS: [&str; 5] = [
    "replays.search.sort.datePlayed",
    "replays.search.sort.gameTitle",
    "replays.search.sort.mapName",
    "replays.search.sort.playerCount",
    "replays.search.sort.fileSize",
];

pub(super) const LOCAL_SORT_VALUES: [&str; 5] = ["date", "title", "map", "players", "size"];

pub(super) const LOCAL_MODES: [(&str, &str); 4] = [
    ("", "replays.search.mode.any"),
    ("custom", "replays.search.mode.custom"),
    ("ladder_1v1", "lobby.host.mod.ladder1v1"),
    ("coop", "replays.search.mode.coop"),
];

const LOCAL_STATUSES: [Option<LocalReplayStatus>; 6] = [
    None,
    Some(LocalReplayStatus::Complete),
    Some(LocalReplayStatus::Incomplete),
    Some(LocalReplayStatus::Legacy),
    Some(LocalReplayStatus::Broken),
    Some(LocalReplayStatus::Unread),
];

pub(super) fn local_status_label(status: LocalReplayStatus) -> &'static str {
    match status {
        LocalReplayStatus::Complete => "replays.local.status.complete",
        LocalReplayStatus::Incomplete => "replays.local.status.incomplete",
        LocalReplayStatus::Legacy => "replays.local.status.legacy",
        LocalReplayStatus::Broken => "replays.local.status.broken",
        LocalReplayStatus::Unread => "replays.local.status.unread",
    }
}

pub(super) fn status_filter_label(status: LocalReplayStatus) -> &'static str {
    match status {
        LocalReplayStatus::Complete => "replays.search.status.complete",
        LocalReplayStatus::Incomplete => "replays.search.status.incomplete",
        LocalReplayStatus::Legacy => "replays.search.status.legacy",
        LocalReplayStatus::Broken => "replays.search.status.broken",
        LocalReplayStatus::Unread => "replays.local.status.unread",
    }
}

pub(super) struct Form {
    inputs: Vec<(Field, Entity<InputState>)>,
    pub advanced: bool,
    sort: usize,
    status: usize,
    descending: bool,
    exact: bool,
    only: bool,
    min_duration: Option<i32>,
    game_mode: usize,
    pub(super) featured_mods: Vec<String>,
    pub(super) leaderboards: Vec<String>,
    pub(super) factions: Vec<String>,
    pub(super) victory: Vec<String>,
    pub(super) ranked_map_only: bool,
    sliders: Vec<(Field, Entity<SliderState>)>,
    online: bool,
}

impl Form {
    pub fn new(source: ReplaysSection, window: &mut Window, cx: &mut Context<ReplaysView>) -> Self {
        let mut fields = vec![Field::Player, Field::Map, Field::Title, Field::Id];
        match source {
            ReplaysSection::Online => fields.extend([
                Field::RatingMin,
                Field::RatingMax,
                Field::Slot,
                Field::After,
                Field::Before,
                Field::Host,
                Field::MapAuthor,
                Field::DurationMin,
                Field::DurationMax,
                Field::PlayersMin,
                Field::PlayersMax,
                Field::SizeMin,
                Field::SizeMax,
                Field::ReviewMin,
                Field::ReviewMax,
                Field::SlotsMin,
                Field::SlotsMax,
                Field::Tags,
            ]),
            ReplaysSection::Local => fields.extend([
                Field::Mod,
                Field::RatingMin,
                Field::RatingMax,
                Field::Slot,
                Field::After,
                Field::Before,
                Field::Recorder,
                Field::SimMod,
                Field::Note,
                Field::Tags,
            ]),
            ReplaysSection::Live => unreachable!(),
        }
        let inputs =
            fields
                .into_iter()
                .map(|field| {
                    let input = if field.is_date() {
                        date_input::date_state("", window, cx)
                    } else {
                        vault::input(window, cx, field.placeholder(), "")
                    };
                    cx.subscribe_in(&input, window, move |this, input, event, window, cx| {
                        match event {
                            InputEvent::PressEnter { .. }
                                if input.update(cx, |state, cx| {
                                    state.marked_text_range(window, cx).is_none()
                                }) =>
                            {
                                if source == ReplaysSection::Online {
                                    this.run_search(cx);
                                } else {
                                    this.apply_local_search(cx);
                                }
                            }
                            InputEvent::Change => {
                                let online = source == ReplaysSection::Online;
                                this.form_mut(online).sync_sliders(Some(field), window, cx);
                                cx.notify();
                            }
                            _ => {}
                        }
                    })
                    .detach();
                    (field, input)
                })
                .collect();
        let ranges: &[Field] = if source == ReplaysSection::Online {
            &[
                Field::RatingMin,
                Field::DurationMin,
                Field::PlayersMin,
                Field::SizeMin,
                Field::ReviewMin,
            ]
        } else {
            &[Field::RatingMin]
        };
        let sliders = ranges
            .iter()
            .filter_map(|&low| {
                let (high, min, max, step, _) = range_spec(low)?;
                let state = cx.new(|_| {
                    SliderState::new()
                        .min(min)
                        .max(max)
                        .step(step)
                        .default_value(SliderValue::Range(min, max))
                });
                cx.subscribe_in(
                    &state,
                    window,
                    move |this, _, event: &SliderEvent, window, cx| {
                        let SliderEvent::Change(value) = event else {
                            return;
                        };
                        let online = source == ReplaysSection::Online;
                        let (from, to) = (value.start(), value.end());
                        let form = this.form_mut(online);
                        form.set_text(
                            low,
                            if from <= min {
                                String::new()
                            } else {
                                number_text(from)
                            },
                            window,
                            cx,
                        );
                        form.set_text(
                            high,
                            if to >= max {
                                String::new()
                            } else {
                                number_text(to)
                            },
                            window,
                            cx,
                        );
                        cx.notify();
                    },
                )
                .detach();
                Some((low, state))
            })
            .collect();
        Self {
            inputs,
            sliders,
            online: source == ReplaysSection::Online,
            advanced: false,
            sort: 0,
            status: 0,
            descending: true,
            exact: true,
            only: false,
            min_duration: None,
            game_mode: 0,
            featured_mods: Vec::new(),
            leaderboards: Vec::new(),
            factions: Vec::new(),
            victory: Vec::new(),
            ranked_map_only: false,
        }
    }

    pub fn sync_online(&mut self, query: &ReplayQuery, window: &mut Window, cx: &mut App) {
        fn number(value: Option<impl ToString>) -> String {
            value.map_or_else(String::new, |value| value.to_string())
        }
        self.featured_mods.clone_from(&query.featured_mods);
        self.leaderboards.clone_from(&query.leaderboards);
        self.factions = query.factions.iter().map(ToString::to_string).collect();
        self.victory.clone_from(&query.victory_conditions);
        self.ranked_map_only = query.ranked_map_only;
        for (field, input) in &self.inputs {
            let value = match field {
                Field::Player => query.player.clone(),
                Field::Map => query.map.clone(),
                Field::Title => query.title.clone(),
                Field::Id => query.replay_id.clone(),
                Field::Mod => query.featured_mods.join(", "),
                Field::RatingMin => query
                    .min_rating
                    .map(|value| value.to_string())
                    .unwrap_or_default(),
                Field::RatingMax => query
                    .max_rating
                    .map(|value| value.to_string())
                    .unwrap_or_default(),
                Field::Slot => query
                    .player_slot
                    .map(|value| value.to_string())
                    .unwrap_or_default(),
                Field::After => crate::datetime::date_field_text(&query.after),
                Field::Before => crate::datetime::date_field_text(&query.before),
                Field::Host => query.host.clone(),
                Field::MapAuthor => query.map_author.clone(),
                Field::DurationMin => number(query.min_duration_minutes),
                Field::DurationMax => number(query.max_duration_minutes),
                Field::PlayersMin => number(query.min_players),
                Field::PlayersMax => number(query.max_players),
                Field::SizeMin => number(query.map_min_size_km),
                Field::SizeMax => number(query.map_max_size_km),
                Field::ReviewMin => number(query.min_review_score),
                Field::ReviewMax => number(query.max_review_score),
                Field::SlotsMin => number(query.map_min_players),
                Field::SlotsMax => number(query.map_max_players),
                Field::Tags if !query.replay_ids.is_empty() => continue,
                _ => String::new(),
            };
            if input.read(cx).value().as_ref() != value {
                input.update(cx, |state, cx| state.set_value(value, window, cx));
            }
        }
        self.sort = ONLINE_SORTS
            .iter()
            .position(|(value, _)| *value == query.sort_by)
            .unwrap_or(0);
        self.exact = query.exact_player;
        self.descending = query.sort_descending;
        self.only = query.only_ranked;
        self.sync_sliders(None, window, cx);
    }

    pub fn clear_local(&mut self, window: &mut Window, cx: &mut App) {
        for (_, input) in &self.inputs {
            input.update(cx, |state, cx| state.set_value("", window, cx));
        }
        self.sort = 0;
        self.status = 0;
        self.descending = true;
        self.exact = true;
        self.only = false;
        self.min_duration = None;
        self.game_mode = 0;
        self.sync_sliders(None, window, cx);
    }

    pub(super) fn set_column_sort(&mut self, sort: usize, descending: bool) {
        self.descending = if self.sort == sort {
            !self.descending
        } else {
            descending
        };
        self.sort = sort;
    }

    pub(super) fn player(&self, cx: &App) -> String {
        self.value(Field::Player, cx)
    }

    /// A field's text, trimmed; a date field's ISO day, or empty while it
    /// holds no whole day.
    fn value(&self, field: Field, cx: &App) -> String {
        self.inputs
            .iter()
            .find(|(key, _)| *key == field)
            .map(|(_, input)| {
                let text = input.read(cx).value().trim().to_owned();
                if field.is_date() {
                    crate::datetime::date_field_value(&text)
                } else {
                    text
                }
            })
            .unwrap_or_default()
    }

    pub fn tags(&self, cx: &App) -> Vec<String> {
        split(&self.value(Field::Tags, cx))
    }

    pub fn set_tags(&self, tags: &[String], window: &mut Window, cx: &mut App) {
        if let Some((_, input)) = self.inputs.iter().find(|(field, _)| *field == Field::Tags) {
            input.update(cx, |input, cx| input.set_value(tags.join(", "), window, cx));
        }
    }

    pub fn query(&self, base: &ReplayQuery, cx: &App) -> ReplayQuery {
        ReplayQuery {
            player: self.value(Field::Player, cx),
            map: self.value(Field::Map, cx),
            title: self.value(Field::Title, cx),
            replay_id: self.value(Field::Id, cx).trim_start_matches('#').to_owned(),
            featured_mods: self.featured_mods.clone(),
            leaderboards: self.leaderboards.clone(),
            factions: self
                .factions
                .iter()
                .filter_map(|value| value.parse().ok())
                .collect(),
            victory_conditions: self.victory.clone(),
            ranked_map_only: self.ranked_map_only,
            map_author: self.value(Field::MapAuthor, cx),
            min_players: self.bound(Field::PlayersMin, 1, 16, cx),
            max_players: self.bound(Field::PlayersMax, 1, 16, cx),
            map_min_size_km: self.bound(Field::SizeMin, 0, 40, cx),
            map_max_size_km: self.bound(Field::SizeMax, 0, 40, cx),
            map_min_players: self.bound(Field::SlotsMin, 2, 16, cx),
            map_max_players: self.bound(Field::SlotsMax, 2, 16, cx),
            min_review_score: self.bound(Field::ReviewMin, 0., 5., cx),
            max_review_score: self.bound(Field::ReviewMax, 0., 5., cx),
            max_duration_minutes: self.bound(Field::DurationMax, 0, 60, cx),
            min_rating: self.value(Field::RatingMin, cx).parse().ok(),
            max_rating: self.value(Field::RatingMax, cx).parse().ok(),
            player_slot: self
                .value(Field::Slot, cx)
                .parse()
                .ok()
                .filter(|value| *value > 0),
            exact_player: self.exact,
            only_ranked: self.only,
            min_duration_minutes: self
                .bound(Field::DurationMin, 0, 60, cx)
                .or(self.min_duration),
            after: self.value(Field::After, cx),
            before: self.value(Field::Before, cx),
            host: self.value(Field::Host, cx),
            sort_by: ONLINE_SORTS[self.sort].0,
            sort_descending: self.descending,
            page: 1,
            ..base.clone()
        }
    }

    fn bound<T: std::str::FromStr + PartialOrd>(
        &self,
        field: Field,
        min: T,
        max: T,
        cx: &App,
    ) -> Option<T> {
        self.value(field, cx)
            .parse()
            .ok()
            .filter(|value| *value >= min && *value <= max)
    }

    pub fn local_filters(&self, cx: &App) -> LocalFilters {
        LocalFilters {
            query: self.query(&ReplayQuery::default(), cx),
            recorder: self.value(Field::Recorder, cx).to_lowercase(),
            sim_mod: self.value(Field::SimMod, cx).to_lowercase(),
            note: self.value(Field::Note, cx).to_lowercase(),
            tags: self.tags(cx),
            mode: LOCAL_MODES[self.game_mode].0,
            featured_mod: self.value(Field::Mod, cx).to_lowercase(),
            watchable: self.only,
            status: LOCAL_STATUSES[self.status],
            sort: self.sort,
        }
    }

    pub fn render(
        &self,
        core: &Entity<Core>,
        online: bool,
        busy: bool,
        cx: &mut Context<ReplaysView>,
    ) -> Div {
        let colors = tokens(cx).clone();
        let mut primary = Vec::new();
        let mut second = Vec::new();
        let mut extra = Vec::new();
        for field in [Field::Player, Field::Map, Field::Id] {
            primary.push(self.input_field(field, cx));
        }
        let rating_label = if online {
            "replays.search.ratingPerPlayer"
        } else {
            "replays.search.rating"
        };
        let mut sliders = Vec::new();
        if online {
            let mut choices = self.online_choices(core, false, cx).into_iter();
            primary.extend(choices.next().map(|choice| {
                div()
                    .w(px(164.))
                    .flex_none()
                    .child(choice)
                    .into_any_element()
            }));
            primary.push(self.date_pair(cx));
            primary.extend(choices.map(|choice| {
                div()
                    .w(px(164.))
                    .flex_none()
                    .child(choice)
                    .into_any_element()
            }));
            sliders.push(self.slider_field(Field::RatingMin, rating_label, cx));
            for low in [
                Field::DurationMin,
                Field::PlayersMin,
                Field::SizeMin,
                Field::ReviewMin,
            ] {
                sliders.push(self.slider_field(low, low.label(), cx));
            }
            extra.extend(self.online_notes(cx));
        } else {
            primary.push(
                vault::field("replays.search.gameMode", self.mode_menu(cx), cx)
                    .w(px(165.))
                    .into_any_element(),
            );
            primary.push(self.slider_field(Field::RatingMin, rating_label, cx));
            primary.push(
                vault::field("replays.search.status", self.status_menu(cx), cx)
                    .w(px(150.))
                    .into_any_element(),
            );
        }
        let sort = vault::field("replays.search.sortBy", self.sort_menu(online, cx), cx)
            .w(px(165.))
            .into_any_element();
        let direction = vault::button(
            "replays-direction",
            if self.descending {
                "replays.search.descending"
            } else {
                "replays.search.ascending"
            },
        )
        .w(px(34.))
        .label(if self.descending {
            "\u{2193}"
        } else {
            "\u{2191}"
        })
        .accessibility_label(t(if self.descending {
            "replays.search.descendingAria"
        } else {
            "replays.search.ascendingAria"
        }))
        .tooltip(t(if self.descending {
            "replays.search.descending"
        } else {
            "replays.search.ascending"
        }))
        .on_click(cx.listener(move |this, _, _, cx| {
            let form = this.form_mut(online);
            form.descending = !form.descending;
            if online {
                this.run_search(cx);
            } else {
                this.apply_local_search(cx);
            }
        }))
        .into_any_element();
        if online {
            primary.push(
                div()
                    .flex()
                    .flex_none()
                    .items_end()
                    .gap(colors.space(2))
                    .child(sort)
                    .child(direction)
                    .into_any_element(),
            );
        } else {
            primary.push(sort);
            second.push(direction);
        }
        // Local filters apply on Search, which sits after the direction
        // button on the second row, as in the web panel.
        if !online {
            second.push(
                vault::submit("replays-local-submit")
                    .when(vault::narrow_search(cx), |button| button.flex_grow(1.))
                    .label(t("replays.search.submit"))
                    .on_click(cx.listener(|this, _, _, cx| this.apply_local_search(cx)))
                    .into_any_element(),
            );
        }
        if self.advanced {
            let fields: &[_] = if online {
                &[Field::Slot, Field::Title, Field::Host, Field::MapAuthor]
            } else {
                &[
                    Field::Slot,
                    Field::Title,
                    Field::Note,
                    Field::Recorder,
                    Field::Mod,
                    Field::SimMod,
                    Field::After,
                    Field::Before,
                ]
            };
            extra.extend(fields.iter().map(|&field| self.input_field(field, cx)));
            extra.push(self.tag_choices(core, online, cx));
            if online {
                extra.push(self.range(
                    Field::SlotsMin,
                    Field::SlotsMax,
                    Field::SlotsMin.label(),
                    cx,
                ));
                extra.extend(self.online_choices(core, true, cx));
            }
            extra.push(
                div()
                    .id("replays-exact-hint")
                    .tooltip(|window, cx| {
                        gpui_kit::component::tooltip::Tooltip::new(t(
                            "replays.search.exactPlayerHint",
                        ))
                        .build(window, cx)
                    })
                    .child(
                        Checkbox::new("replays-exact")
                            .text_label(
                                cx,
                                t(if online {
                                    "replays.filters.exactPlayerName"
                                } else {
                                    "replays.search.exactPlayer"
                                }),
                            )
                            .checked(self.exact)
                            .on_click(cx.listener(move |this, checked: &bool, _, cx| {
                                this.form_mut(online).exact = *checked;
                                cx.notify();
                            })),
                    )
                    .into_any_element(),
            );
            extra.push(
                Checkbox::new("replays-only")
                    .text_label(
                        cx,
                        t(if online {
                            "replays.filters.rankedGamesOnly"
                        } else {
                            "replays.search.watchableOnly"
                        }),
                    )
                    .checked(self.only)
                    .on_click(cx.listener(move |this, checked: &bool, _, cx| {
                        this.form_mut(online).only = *checked;
                        cx.notify();
                    }))
                    .into_any_element(),
            );
            if online {
                extra.push(
                    Checkbox::new("replays-ranked-map")
                        .text_label(cx, t("replays.filters.rankedMapsOnly"))
                        .checked(self.ranked_map_only)
                        .on_click(cx.listener(|this, checked: &bool, _, cx| {
                            this.online_form.ranked_map_only = *checked;
                            cx.notify();
                        }))
                        .into_any_element(),
                );
            }
        }
        // The presets, then the switches after a hairline, then the panel's
        // own controls pushed to the end, as the web panel's secondary row.
        let mut presets = self.presets(core, online, cx);
        if online {
            presets.push(super::friend::trigger(cx));
        }
        presets.push(
            vault::button("replays-saved-searches", "replays.search.presets")
                .icon(crate::theme::icon("star").size(px(15.)))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.open_saved_searches(online, window, cx)
                }))
                .into_any_element(),
        );
        presets.push(vault::divider(cx).into_any_element());
        if online {
            presets.extend(self.quick_filters(cx));
        } else {
            presets.push(
                Checkbox::new("replays-short")
                    .text_label(cx, t("replays.search.hideShort"))
                    .checked(self.min_duration.is_some())
                    .on_click(cx.listener(|this, checked: &bool, _, cx| {
                        this.local_form.min_duration = checked.then_some(SHORT_GAME_MINUTES);
                        this.apply_local_search(cx);
                    }))
                    .into_any_element(),
            );
        }
        let mut actions = vec![
            vault::button("replays-advanced", "replays.search.moreFilters")
                .icon(crate::theme::icon("filter").size(px(15.)))
                .label(self.advanced_label(online, cx))
                .selected(self.advanced)
                .on_click(cx.listener(move |this, _, _, cx| {
                    let form = this.form_mut(online);
                    form.advanced = !form.advanced;
                    cx.notify();
                }))
                .into_any_element(),
            vault::button("replays-clear", "replays.search.clear")
                .on_click(
                    cx.listener(move |this, _, window, cx| this.clear_form(online, window, cx)),
                )
                .into_any_element(),
        ];
        if !online {
            actions.push(
                vault::button("replays-refresh", "replays.search.refresh")
                    .icon(crate::theme::icon("refresh").size(px(15.)))
                    .on_click(cx.listener(|this, _, _, cx| this.scan_local(cx)))
                    .into_any_element(),
            );
            actions.push(
                vault::button("replays-open-file", "replays.search.openFile")
                    .primary()
                    .disabled(busy)
                    .on_click(cx.listener(|this, _, window, cx| this.pick_file(window, cx)))
                    .into_any_element(),
            );
        }
        let mut rows = Vec::new();
        if online {
            primary = vec![div()
                .w_full()
                .min_w_0()
                .flex()
                .items_start()
                .gap(colors.space(3))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_wrap()
                        .items_end()
                        .gap(colors.space(2))
                        .children(primary),
                )
                .child(
                    div().pt(px(20.)).flex_none().child(
                        vault::submit("replays-submit")
                            .label(t("replays.search.submit"))
                            .on_click(cx.listener(|this, _, _, cx| this.run_search(cx))),
                    ),
                )
                .into_any_element()];
        } else {
            rows.push(
                div()
                    .w_full()
                    .flex()
                    .flex_wrap()
                    .items_end()
                    .gap(colors.space(2))
                    .children(second)
                    .into_any_element(),
            );
        }
        if !sliders.is_empty() {
            rows.push(
                div()
                    .w_full()
                    .flex()
                    .flex_wrap()
                    .gap_x(colors.space(4))
                    .gap_y(colors.space(3))
                    .children(sliders)
                    .into_any_element(),
            );
        }
        rows.push(
            div()
                .w_full()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(colors.space(2))
                .children(presets)
                .child(div().flex_1())
                // On the right edge, on whichever line they wrap to: the web
                // gives the first control after the spacer `margin-left: auto`.
                .child(
                    div()
                        .ml_auto()
                        .flex()
                        .items_center()
                        .gap(colors.space(2))
                        .children(actions),
                )
                .into_any_element(),
        );
        vault::search_panel(primary, rows, extra, cx)
    }

    /// One slider for a pair of bounds, as the web `RangeSlider`: the label
    /// and what is chosen ("Any", "From 1200", "1200 to 1800") over the track.
    fn slider_field(&self, low: Field, label: &str, cx: &App) -> AnyElement {
        let colors = tokens(cx);
        let Some((high, min, max, _, unit)) = range_spec(low) else {
            return div().into_any_element();
        };
        let Some((_, state)) = self.sliders.iter().find(|(field, _)| *field == low) else {
            return div().into_any_element();
        };
        let from = self.number(low, cx).filter(|value| *value > min);
        let to = self.number(high, cx).filter(|value| *value < max);
        let text = |value: f32| unit_text(value, unit);
        let readout = match (from, to) {
            (None, None) => None,
            (Some(a), Some(b)) if a == b => Some(text(a)),
            (Some(a), None) => Some(t_args("common.rangeFrom", &[("low", &text(a))])),
            (None, Some(b)) => Some(t_args("common.rangeUpTo", &[("high", &text(b))])),
            (Some(a), Some(b)) => Some(t_args(
                "common.rangeBetween",
                &[("low", &text(a)), ("high", &text(b))],
            )),
        };
        let unbounded = readout.is_none();
        div()
            .w(px(if self.online { 260. } else { 220. }))
            .max_w(relative(1.))
            .flex_none()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(3.))
            .child(
                div()
                    .flex()
                    .items_baseline()
                    .justify_between()
                    .gap(colors.space(2))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(4.))
                            .min_w_0()
                            .child(vault::label(label, cx))
                            .when(self.online && low == Field::PlayersMin, |row| {
                                row.child(local_filter_hint(!unbounded, cx))
                            }),
                    )
                    .child(
                        div()
                            .flex_none()
                            .text_size(px(12.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(if readout.is_some() {
                                colors.text
                            } else {
                                colors.subtle
                            })
                            .child(readout.unwrap_or_else(|| t("common.any"))),
                    ),
            )
            .child(div().h(px(34.)).mx(px(4.)).flex().items_center().child(
                super::slider::ReplaySlider {
                    state: state.clone(),
                    label: t(label),
                    unbounded,
                },
            ))
            .into_any_element()
    }

    /// "Date played": both bounds in one field, as the web panel has them.
    fn date_pair(&self, cx: &App) -> AnyElement {
        vault::field(
            "replays.search.datePlayed",
            div()
                .flex()
                .gap(tokens(cx).space(1))
                .child(
                    div().w(px(150.)).child(
                        self.control(Field::After, cx)
                            .aria_label(t("replays.filters.playedAfter")),
                    ),
                )
                .child(
                    div().w(px(150.)).child(
                        self.control(Field::Before, cx)
                            .aria_label(t("replays.filters.playedBefore")),
                    ),
                ),
            cx,
        )
        .flex_none()
        .into_any_element()
    }

    fn number(&self, field: Field, cx: &App) -> Option<f32> {
        self.value(field, cx).trim().parse().ok()
    }

    fn set_text(&self, field: Field, text: String, window: &mut Window, cx: &mut App) {
        if let Some((_, input)) = self.inputs.iter().find(|(key, _)| *key == field) {
            if input.read(cx).value().as_ref() != text {
                input.update(cx, |state, cx| state.set_value(text, window, cx));
            }
        }
    }

    /// Puts each slider where its two fields say, after the fields changed
    /// some other way (a preset, Clear, a saved search, typing).
    fn sync_sliders(&self, changed: Option<Field>, window: &mut Window, cx: &mut App) {
        for (low, slider) in &self.sliders {
            let Some((high, min, max, _, _)) = range_spec(*low) else {
                continue;
            };
            if changed.is_some_and(|field| field != *low && field != high) {
                continue;
            }
            let from = self.number(*low, cx).unwrap_or(min).clamp(min, max);
            let to = self.number(high, cx).unwrap_or(max).clamp(min, max);
            let value = SliderValue::Range(from.min(to), to.max(from));
            if slider.read(cx).value() != value {
                slider.update(cx, |state, cx| state.set_value(value, window, cx));
            }
        }
    }

    fn quick_filters(&self, cx: &mut Context<ReplaysView>) -> Vec<AnyElement> {
        let after = self.value(Field::After, cx);
        let short = self.bound(Field::DurationMin, 0, 60, cx) == Some(SHORT_GAME_MINUTES);
        vec![
            Checkbox::new("replays-recent-only")
                .search_panel_label(cx, t("replays.search.recentOnly"))
                .tooltip(t("replays.search.recentOnlyHint"))
                .checked(!after.is_empty() && after != ALL_TIME_AFTER)
                .on_click(cx.listener(|view, checked: &bool, window, cx| {
                    let mut query = view.online_draft(cx);
                    query.after = if *checked {
                        filters::near_date(365)
                    } else {
                        ALL_TIME_AFTER.into()
                    };
                    view.online_form.sync_online(&query, window, cx);
                    view.run_search(cx);
                }))
                .into_any_element(),
            // Beside "Recent only", as `VaultSearch.tsx` has it: both narrow
            // the search already on screen. More filters keeps its copy.
            Checkbox::new("replays-online-exact-quick")
                .search_panel_label(cx, t("replays.search.exactPlayer"))
                .tooltip(t("replays.search.exactPlayerHint"))
                .checked(self.exact)
                .on_click(cx.listener(|view, checked: &bool, _, cx| {
                    view.online_form.exact = *checked;
                    view.run_search(cx);
                }))
                .into_any_element(),
            Checkbox::new("replays-online-hide-short")
                .search_panel_label(cx, t("replays.search.hideShort"))
                .tooltip(t_args(
                    "replays.search.hideShortHint",
                    &[("minutes", &SHORT_GAME_MINUTES.to_string())],
                ))
                .checked(short)
                .on_click(cx.listener(|view, checked: &bool, window, cx| {
                    let mut query = view.online_draft(cx);
                    query.min_duration_minutes = checked.then_some(SHORT_GAME_MINUTES);
                    view.online_form.sync_online(&query, window, cx);
                    view.run_search(cx);
                }))
                .into_any_element(),
        ]
    }

    fn control(&self, field: Field, cx: &App) -> Input {
        let input = &self
            .inputs
            .iter()
            .find(|(key, _)| *key == field)
            .expect("filter input")
            .1;
        let control = Input::new(input)
            .small()
            .min_h(px(34.))
            // The search panel's fields sit on the page colour.
            .bg(tokens(cx).bg)
            // The web search panel field: 34 px, 13 px text.
            .text_size(px(13.))
            .aria_label(t(field.label()));
        match field {
            Field::After => date_input::date_input("replays-after", input, control, false, cx),
            Field::Before => date_input::date_input("replays-before", input, control, false, cx),
            _ => control,
        }
    }

    fn input_field(&self, field: Field, cx: &App) -> AnyElement {
        let labelled = if field == Field::Slot {
            super::slots::field(self.control(field, cx), cx)
        } else {
            vault::field(field.label(), self.control(field, cx), cx)
        };
        let hint = match field {
            Field::Player => Some("replays.search.playerTooltip"),
            Field::Title => Some("replays.search.titleTooltip"),
            _ => None,
        };
        let labelled = labelled
            .id(SharedString::from(format!(
                "replay-search-field-{}",
                field.label()
            )))
            .when_some(hint, |node, key| {
                node.tooltip(move |window, cx| {
                    gpui_kit::component::tooltip::Tooltip::new(t(key)).build(window, cx)
                })
            });
        match field {
            Field::Id => labelled.w(px(140.)).flex_none().into_any_element(),
            Field::Player | Field::Map => labelled
                .flex_grow(1.)
                .flex_shrink(1.)
                .flex_basis(px(180.))
                .min_w(px(150.))
                .max_w(px(420.))
                .into_any_element(),
            _ => labelled.min_w(px(128.)).flex_1().into_any_element(),
        }
    }

    fn range(&self, low: Field, high: Field, label: &str, cx: &App) -> AnyElement {
        let endpoint = |field, key| {
            let name = t(label);
            let caption = t_args(key, &[("label", &name)]);
            let input = self
                .inputs
                .iter()
                .find(|(id, _)| *id == field)
                .expect("range input");
            div().min_w_0().flex_1().child(
                Input::new(&input.1)
                    .small()
                    .min_h(px(34.))
                    .bg(tokens(cx).bg)
                    // The web search panel field: 34 px, 13 px text.
                    .text_size(px(13.))
                    .aria_label(caption),
            )
        };
        vault::field(
            label,
            div()
                .flex()
                .gap(tokens(cx).space(1))
                .child(endpoint(low, "replays.range.minAria"))
                .child(endpoint(high, "replays.range.maxAria")),
            cx,
        )
        .min_w(px(136.))
        .flex_1()
        .into_any_element()
    }

    fn online_choices(
        &self,
        core: &Entity<Core>,
        advanced: bool,
        cx: &mut Context<ReplaysView>,
    ) -> Vec<AnyElement> {
        use super::filters::{choices, options, toggle, COOP, FACTIONS, GAME_TYPES, VICTORIES};
        if advanced {
            return vec![
                choices(
                    "replays-factions",
                    "replays.filters.faction",
                    "replays.filters.anyTag",
                    options(FACTIONS),
                    &self.factions,
                    |view, value, _, cx| {
                        toggle(&mut view.online_form.factions, value);
                        cx.notify();
                    },
                    cx,
                ),
                choices(
                    "replays-victory",
                    "replays.filters.victoryCondition",
                    "replays.filters.anyTag",
                    options(VICTORIES),
                    &self.victory,
                    |view, value, _, cx| {
                        toggle(&mut view.online_form.victory, value);
                        cx.notify();
                    },
                    cx,
                ),
            ];
        }

        let (mut modes, types) = core.read(cx).read(|state| {
            let modes = state
                .leaderboard
                .rating_leaderboards
                .iter()
                .map(|board| board.technical_name.clone())
                .collect::<Vec<_>>();
            let types = GAME_TYPES
                .iter()
                .copied()
                .filter(|(id, _)| {
                    state.replays.featured_mods.is_empty()
                        || state.replays.featured_mods.iter().any(|value| value == id)
                })
                .collect::<Vec<_>>();
            (modes, types)
        });
        modes.retain(|name| name != "global" && name != COOP);
        let modes = std::iter::once(("global".into(), t("replays.search.mode.custom")))
            .chain(modes.into_iter().map(|name| {
                let label = crate::views::leaderboard::format::leaderboard_label(&name);
                (name, label)
            }))
            .chain(std::iter::once((
                COOP.into(),
                t("replays.search.mode.coop"),
            )))
            .collect();
        let mut selected_modes = self.leaderboards.clone();
        if self.featured_mods.iter().any(|value| value == COOP) {
            selected_modes.push(COOP.into());
        }
        let selected_types = self
            .featured_mods
            .iter()
            .filter(|value| value.as_str() != COOP)
            .cloned()
            .collect::<Vec<_>>();
        vec![
            choices(
                "replays-game-mode",
                "replays.search.gameMode",
                "replays.search.mode.any",
                modes,
                &selected_modes,
                |view, value, _, cx| {
                    let form = &mut view.online_form;
                    match value {
                        None => {
                            form.leaderboards.clear();
                            form.featured_mods.retain(|value| value != COOP);
                        }
                        Some(COOP) => toggle(&mut form.featured_mods, value),
                        _ => toggle(&mut form.leaderboards, value),
                    }
                    cx.notify();
                },
                cx,
            ),
            choices(
                "replays-game-type",
                "lobby.host.gameType",
                "replays.live.anyType",
                options(&types),
                &selected_types,
                |view, value, _, cx| {
                    let mods = &mut view.online_form.featured_mods;
                    if value.is_none() {
                        mods.retain(|entry| entry == COOP);
                    } else {
                        toggle(mods, value);
                    }
                    cx.notify();
                },
                cx,
            ),
        ]
    }

    fn tag_choices(
        &self,
        core: &Entity<Core>,
        online: bool,
        cx: &mut Context<ReplaysView>,
    ) -> AnyElement {
        let choices = core.read(cx).read(|state| {
            let mut tags = std::collections::BTreeMap::new();
            for note in &state.settings.social.replay_notes {
                if !online || note.replay_id > 0 {
                    for tag in &note.tags {
                        tags.entry(tag.to_lowercase())
                            .or_insert_with(|| tag.clone());
                    }
                }
            }
            tags.into_iter().collect()
        });
        let manage_core = core.clone();
        filters::choices_with_action(
            "replays-tag-filter",
            "replays.filters.yourTags",
            "replays.filters.anyTag",
            choices,
            &self.tags(cx),
            move |view, value, window, cx| {
                let form = view.form_mut(online);
                let mut tags = form.tags(cx);
                filters::toggle(&mut tags, value);
                form.set_tags(&tags, window, cx);
                cx.notify();
            },
            Some((
                "replays.tags.manage",
                std::rc::Rc::new(move |window: &mut Window, cx: &mut App| {
                    super::tags::open(manage_core.clone(), window, cx)
                }),
            )),
            cx,
        )
    }

    fn online_notes(&self, cx: &App) -> Vec<AnyElement> {
        let query = self.query(&ReplayQuery::default(), cx);
        let mut notes = Vec::new();
        if query.sort_by == ReplaySortField::AverageRating {
            notes.push("replays.search.sort.averageRatingNote");
        }
        notes
            .into_iter()
            .map(|key| {
                div()
                    .w_full()
                    .text_size(px(12.))
                    .text_color(tokens(cx).muted)
                    .child(t(key))
                    .into_any_element()
            })
            .collect()
    }

    fn advanced_label(&self, online: bool, cx: &App) -> String {
        if self.advanced {
            return t("replays.search.fewerFilters");
        }
        let fields: &[_] = if online {
            &[Field::Slot, Field::Title, Field::Host, Field::MapAuthor]
        } else {
            &[
                Field::Slot,
                Field::Title,
                Field::Note,
                Field::Recorder,
                Field::Mod,
                Field::SimMod,
                Field::After,
                Field::Before,
            ]
        };
        let mut count = fields
            .iter()
            .filter(|&&field| !self.value(field, cx).is_empty())
            .count();
        count += [!self.exact, self.only, !self.tags(cx).is_empty()]
            .into_iter()
            .filter(|active| *active)
            .count();
        if online {
            count += [
                !self.factions.is_empty(),
                !self.victory.is_empty(),
                self.ranked_map_only,
                !self.value(Field::SlotsMin, cx).is_empty()
                    || !self.value(Field::SlotsMax, cx).is_empty(),
            ]
            .into_iter()
            .filter(|active| *active)
            .count();
        }
        if count == 0 {
            t("replays.search.moreFilters")
        } else {
            t_args(
                "replays.search.moreFiltersCount",
                &[("count", &count.to_string())],
            )
        }
    }

    fn presets(
        &self,
        core: &Entity<Core>,
        online: bool,
        cx: &mut Context<ReplaysView>,
    ) -> Vec<AnyElement> {
        let player = core
            .read(cx)
            .read(|state| state.auth.player.as_ref().map(|player| player.name.clone()));
        let second = if online {
            "replays.search.preset.bestReviewed"
        } else {
            "replays.search.preset.lastYear"
        };
        let query = self.query(&ReplayQuery::default(), cx);
        let recent = filters::near_date(365);
        let best_reviewed = filters::near_date(1095);
        let current = if player
            .as_ref()
            .is_some_and(|name| query.player.eq_ignore_ascii_case(name))
            && query.exact_player
            && (!online || query.after == recent)
        {
            2
        } else if (!online && query.player.is_empty() && query.after == recent)
            || (online
                && query.player.is_empty()
                && query.after == best_reviewed
                && query.min_review_score == Some(4.)
                && query.sort_by == ReplaySortField::ReviewScore
                && query.sort_descending)
        {
            1
        } else if query.player.is_empty()
            && query.after.is_empty()
            && query.sort_by == ReplaySortField::StartTime
            && query.sort_descending
            && (!online || query.min_review_score.is_none())
        {
            0
        } else {
            usize::MAX
        };
        [
            "replays.search.preset.newest",
            second,
            "replays.search.preset.myReplays",
        ]
        .into_iter()
        .enumerate()
        .map(|(index, key)| {
            let player = player.clone();
            vault::button(("replays-preset", index), key)
                .selected(current == index)
                .when(current == index, |button| button.primary())
                .disabled(index == 2 && player.is_none())
                .on_click(cx.listener(move |view, _, window, cx| {
                    if online {
                        let mut query = view.online_draft(cx);
                        query.player = if index == 2 {
                            player.clone().unwrap_or_default()
                        } else {
                            String::new()
                        };
                        query.player_slot = None;
                        query.exact_player = true;
                        query.min_review_score = (index == 1).then_some(4.);
                        query.sort_by = if index == 1 {
                            ReplaySortField::ReviewScore
                        } else {
                            ReplaySortField::StartTime
                        };
                        query.sort_descending = true;
                        query.after = match index {
                            1 => filters::near_date(1095),
                            2 => filters::near_date(365),
                            _ => String::new(),
                        };
                        view.online_form.sync_online(&query, window, cx);
                        view.run_search(cx);
                    } else {
                        let mut query = view.local_form.encode_local(cx);
                        query["player"] = json!(if index == 2 {
                            player.as_deref().unwrap_or("")
                        } else {
                            ""
                        });
                        query["exactPlayer"] = json!(true);
                        query["playerSlot"] = Value::Null;
                        query["after"] = json!(if index == 1 {
                            filters::near_date(365)
                        } else {
                            String::new()
                        });
                        query["sortBy"] = json!("date");
                        query["sortDescending"] = json!(true);
                        view.local_form.restore_local(&query, window, cx);
                        view.apply_local_search(cx);
                    }
                }))
                .into_any_element()
        })
        .collect()
    }

    fn sort_menu(&self, online: bool, cx: &mut Context<ReplaysView>) -> impl IntoElement {
        let keys: Vec<_> = if online {
            ONLINE_SORTS.iter().map(|(_, key)| *key).collect()
        } else {
            LOCAL_SORTS.to_vec()
        };
        let current = self.sort;
        let weak = cx.weak_entity();
        vault::field_select("replays-order", t(keys[current]), cx).accessible_menu(
            move |menu, _, _| {
                keys.iter().enumerate().fold(menu, |menu, (index, key)| {
                    let weak = weak.clone();
                    menu.item(
                        PopupMenuItem::new(t(key))
                            .checked(index == current)
                            .on_click(move |_, _, cx| {
                                let _ = weak.update(cx, |this, cx| {
                                    this.form_mut(online).sort = index;
                                    cx.notify();
                                });
                            }),
                    )
                })
            },
        )
    }

    fn status_menu(&self, cx: &mut Context<ReplaysView>) -> impl IntoElement {
        let current = self.status;
        let label = |status: Option<LocalReplayStatus>| {
            status.map_or("replays.search.status.all", status_filter_label)
        };
        let weak = cx.weak_entity();
        vault::field_select("replays-file-status", t(label(LOCAL_STATUSES[current])), cx)
            .accessible_menu(move |menu, _, _| {
                LOCAL_STATUSES
                    .iter()
                    .enumerate()
                    .fold(menu, |menu, (index, status)| {
                        let weak = weak.clone();
                        menu.item(
                            PopupMenuItem::new(t(label(*status)))
                                .checked(index == current)
                                .on_click(move |_, _, cx| {
                                    let _ = weak.update(cx, |this, cx| {
                                        this.local_form.status = index;
                                        cx.notify();
                                    });
                                }),
                        )
                    })
            })
    }

    fn mode_menu(&self, cx: &mut Context<ReplaysView>) -> impl IntoElement {
        let current = self.game_mode;
        let weak = cx.weak_entity();
        vault::field_select("replays-local-mode", t(LOCAL_MODES[current].1), cx).accessible_menu(
            move |menu, _, _| {
                LOCAL_MODES
                    .iter()
                    .enumerate()
                    .fold(menu, |menu, (index, (_, label))| {
                        let weak = weak.clone();
                        menu.item(
                            PopupMenuItem::new(t(label))
                                .checked(index == current)
                                .on_click(move |_, _, cx| {
                                    let _ = weak.update(cx, |view, cx| {
                                        view.local_form.game_mode = index;
                                        cx.notify();
                                    });
                                }),
                        )
                    })
            },
        )
    }

    pub fn encode_local(&self, cx: &App) -> Value {
        let mut query = json!(self.query(&ReplayQuery::default(), cx));
        // Keep the local archive format readable by the web client.
        let values = query
            .as_object_mut()
            .expect("the replay query is an object");
        values.retain(|key, _| {
            matches!(
                key.as_str(),
                "player"
                    | "exactPlayer"
                    | "playerSlot"
                    | "map"
                    | "replayId"
                    | "title"
                    | "minRating"
                    | "maxRating"
                    | "minDurationMinutes"
                    | "after"
                    | "before"
                    | "sortDescending"
            )
        });
        values.extend([
            ("mod".into(), json!(self.value(Field::Mod, cx))),
            ("gameMode".into(), json!(LOCAL_MODES[self.game_mode].0)),
            ("note".into(), json!(self.value(Field::Note, cx))),
            ("tags".into(), json!(split(&self.value(Field::Tags, cx)))),
            ("recorder".into(), json!(self.value(Field::Recorder, cx))),
            ("simMod".into(), json!(self.value(Field::SimMod, cx))),
            (
                "status".into(),
                LOCAL_STATUSES[self.status].map_or_else(|| json!("all"), |status| json!(status)),
            ),
            ("onlyWatchable".into(), json!(self.only)),
            ("sortBy".into(), json!(LOCAL_SORT_VALUES[self.sort])),
        ]);
        query
    }

    pub fn restore_local(&mut self, record: &Value, window: &mut Window, cx: &mut App) {
        for (field, input) in &self.inputs {
            let key = match field {
                Field::Player => "player",
                Field::Map => "map",
                Field::Title => "title",
                Field::Id => "replayId",
                Field::Mod => "mod",
                Field::RatingMin => "minRating",
                Field::RatingMax => "maxRating",
                Field::Slot => "playerSlot",
                Field::After => "after",
                Field::Before => "before",
                Field::Recorder => "recorder",
                Field::SimMod => "simMod",
                Field::Note => "note",
                Field::Tags => "tags",
                _ => continue,
            };
            let value = match &record[key] {
                Value::String(value) => value.clone(),
                Value::Number(number) => number.to_string(),
                Value::Array(values) => values
                    .iter()
                    .filter_map(Value::as_str)
                    .collect::<Vec<_>>()
                    .join(", "),
                _ => String::new(),
            };
            input.update(cx, |state, cx| state.set_value(value, window, cx));
        }
        self.sort = LOCAL_SORT_VALUES
            .iter()
            .position(|&sort| record["sortBy"].as_str() == Some(sort))
            .unwrap_or(0);
        let status = serde_json::from_value::<LocalReplayStatus>(record["status"].clone()).ok();
        self.status = LOCAL_STATUSES
            .iter()
            .position(|&candidate| candidate == status)
            .unwrap_or(0);
        self.game_mode = LOCAL_MODES
            .iter()
            .position(|(mode, _)| record["gameMode"].as_str() == Some(mode))
            .unwrap_or(0);
        self.descending = record["sortDescending"].as_bool().unwrap_or(true);
        self.exact = record["exactPlayer"].as_bool().unwrap_or(true);
        self.only = record["onlyWatchable"].as_bool().unwrap_or(false);
        self.min_duration = record["minDurationMinutes"]
            .as_i64()
            .and_then(|value| i32::try_from(value).ok())
            .filter(|value| *value > 0);
    }
}

/// How a slider's values read.
#[derive(Clone, Copy)]
enum Unit {
    Plain,
    Minutes,
    Kilometres,
    Stars,
}

/// The ranges the web panel draws as sliders: the high field, the scale's
/// ends and step, and how a value reads (`VaultSearch.tsx`,
/// `AdvancedReplayFilters.tsx`).
fn range_spec(low: Field) -> Option<(Field, f32, f32, f32, Unit)> {
    Some(match low {
        Field::RatingMin => (Field::RatingMax, -1000., 4000., 50., Unit::Plain),
        Field::DurationMin => (Field::DurationMax, 0., 60., 1., Unit::Minutes),
        Field::PlayersMin => (Field::PlayersMax, 1., 16., 1., Unit::Plain),
        Field::SizeMin => (Field::SizeMax, 0., 40., 1., Unit::Kilometres),
        Field::ReviewMin => (Field::ReviewMax, 0., 5., 0.5, Unit::Stars),
        _ => return None,
    })
}

#[derive(Default)]
pub(super) struct LocalFilters {
    query: ReplayQuery,
    recorder: String,
    sim_mod: String,
    note: String,
    tags: Vec<String>,
    mode: &'static str,
    featured_mod: String,
    watchable: bool,
    status: Option<LocalReplayStatus>,
    sort: usize,
}

impl LocalFilters {
    pub fn uses_notes(&self) -> bool {
        !self.note.is_empty() || !self.tags.is_empty()
    }

    pub fn uses_map_names(&self) -> bool {
        self.sort == 2 || !self.query.map.is_empty()
    }

    pub fn sort(&self) -> (usize, bool) {
        (self.sort, self.query.sort_descending)
    }

    pub fn indices(
        &self,
        replays: &[LocalReplay],
        maps: &MapIndex,
        social: &faf_domain::state::settings::SocialPreferences,
    ) -> Vec<usize> {
        let query = &self.query;
        let map = query.map.to_lowercase();
        let title = query.title.to_lowercase();
        let players = query.player_names();
        let after = valid_date(&query.after);
        let before = valid_date(&query.before);
        let date_matters = after.is_some() || before.is_some();
        let filter_notes = self.uses_notes();
        let mut game_notes = HashMap::new();
        let mut file_notes = HashMap::new();
        if filter_notes {
            // Preserve replay_note_for's first-match and game-before-path semantics.
            for note in &social.replay_notes {
                if note.replay_id > 0 {
                    game_notes.entry(note.replay_id).or_insert(note);
                } else if let Some(path) = note.path.as_deref() {
                    file_notes.entry(path).or_insert(note);
                }
            }
        }
        let mut indices: Vec<_> = replays
            .iter()
            .enumerate()
            .filter_map(|(index, replay)| {
                let date = date_matters.then(|| local_iso_date(local_timestamp(replay).into()));
                let matches_note = !filter_notes
                    || (match replay.uid {
                        Some(uid) if uid > 0 => game_notes.get(&uid),
                        _ if !replay.path.is_empty() => {
                            file_notes.get(normalize_replay_path(&replay.path).as_str())
                        }
                        _ => None,
                    })
                    .is_some_and(|record| {
                        (self.note.is_empty() || {
                            let text = format!("{} {}", record.comment, record.tags.join(" "))
                                .to_lowercase();
                            self.note.split_whitespace().all(|word| text.contains(word))
                        }) && (self.tags.is_empty()
                            || record
                                .tags
                                .iter()
                                .any(|tag| self.tags.contains(&tag.to_lowercase())))
                    });
                let coop = replay.mod_name.eq_ignore_ascii_case("coop");
                let ladder = replay.mod_name.eq_ignore_ascii_case("ladder1v1");
                let matches_mode = match self.mode {
                    "coop" => coop,
                    "ladder_1v1" => ladder,
                    "custom" => !coop && !ladder,
                    _ => true,
                };
                let matches = matches_local_lineup(
                    &replay.teams,
                    &players,
                    query.exact_player,
                    query.player_slot,
                ) && matches_note
                    && matches_mode
                    && (!self.watchable || replay.watchable)
                    && self.status.is_none_or(|status| status == replay.status)
                    && (title.is_empty() || local_title(replay).to_lowercase().contains(&title))
                    && (map.is_empty()
                        || replay.map.to_lowercase().contains(&map)
                        || maps.display_name(&replay.map).to_lowercase().contains(&map))
                    && (self.recorder.is_empty()
                        || replay.recorder.to_lowercase().contains(&self.recorder))
                    && (self.sim_mod.is_empty()
                        || replay
                            .sim_mods
                            .iter()
                            .any(|value| value.to_lowercase().contains(&self.sim_mod)))
                    && (query.replay_id.is_empty()
                        || replay
                            .uid
                            .is_some_and(|uid| uid.to_string().contains(&query.replay_id)))
                    && (self.featured_mod.is_empty()
                        || replay.mod_name.to_lowercase().contains(&self.featured_mod))
                    && query.min_rating.is_none_or(|min| {
                        replay.average_rating.is_some_and(|rating| rating >= min)
                    })
                    && query.max_rating.is_none_or(|max| {
                        replay.average_rating.is_some_and(|rating| rating <= max)
                    })
                    && query.min_duration_minutes.is_none_or(|min| {
                        replay
                            .duration_seconds
                            .is_none_or(|duration| duration >= min * 60)
                    })
                    && date.is_none_or(|date| {
                        after.is_none_or(|after| date.as_str() >= after)
                            && before.is_none_or(|before| date.as_str() <= before)
                    });
                matches.then_some(index)
            })
            .collect();
        if matches!(self.sort, 1 | 2) {
            let key = |&i: &usize| {
                let replay = &replays[i];
                if self.sort == 1 {
                    local_title(replay)
                } else {
                    maps.display_name(&replay.map)
                }
                .to_lowercase()
            };
            // Reverse the key to preserve the original order of ties.
            if query.sort_descending {
                indices.sort_by_cached_key(|i| std::cmp::Reverse(key(i)));
            } else {
                indices.sort_by_cached_key(key);
            }
            return indices;
        }
        indices.sort_by(|&a, &b| {
            let (left, right) = (&replays[a], &replays[b]);
            let order = match self.sort {
                3 => local_player_count(left).cmp(&local_player_count(right)),
                4 => left.file_size_bytes.cmp(&right.file_size_bytes),
                _ => local_timestamp(left).cmp(&local_timestamp(right)),
            };
            if query.sort_descending {
                order.reverse()
            } else {
                order
            }
        });
        indices
    }
}

fn number_text(value: f32) -> String {
    if value.fract() == 0. {
        format!("{}", value as i64)
    } else {
        format!("{value:.1}")
    }
}

fn unit_text(value: f32, unit: Unit) -> String {
    let number = number_text(value);
    match unit {
        Unit::Plain => number,
        Unit::Minutes => format!("{number} min"),
        Unit::Kilometres => format!("{number} km"),
        Unit::Stars => format!("{number}\u{2605}"),
    }
}

fn split(value: &str) -> Vec<String> {
    value
        .split(',')
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_lowercase)
        .collect()
}

pub(super) fn local_timestamp(replay: &LocalReplay) -> u32 {
    replay.start_time.unwrap_or(replay.modified_time)
}

pub(super) fn local_title(replay: &LocalReplay) -> &str {
    if replay.title.is_empty() {
        &replay.file_name
    } else {
        &replay.title
    }
}

fn matches_local_lineup(
    teams: &[faf_domain::state::replays::LocalReplayTeam],
    names: &[&str],
    exact: bool,
    slot: Option<i32>,
) -> bool {
    let players = || teams.iter().flat_map(|team| &team.players);
    if names.is_empty() {
        return slot.is_none_or(|slot| players().any(|player| player.start_spot == Some(slot)));
    }
    names.iter().enumerate().all(|(index, name)| {
        players().any(|player| {
            login_matches(&player.name, name, exact)
                && (index > 0 || slot.is_none_or(|slot| player.start_spot == Some(slot)))
        })
    })
}

/// The player count is the one filter the API cannot answer: the client
/// applies it to the pages it reads, so a page can come back short and the
/// total unknown. The web says so in a paragraph under the form whenever the
/// filter is set; here it is the tooltip of an info mark beside the field,
/// lit while the filter holds a value, so the form does not grow a block of
/// text few will read.
fn local_filter_hint(active: bool, cx: &App) -> AnyElement {
    let colors = tokens(cx);
    let note = t("replays.filters.localFilterNote");
    let tip = note.clone();
    div()
        .id("replay-player-count-hint")
        .role(Role::Image)
        .aria_label(note)
        .flex_none()
        .text_color(if active { colors.text } else { colors.subtle })
        .tooltip(move |window, cx| {
            gpui_kit::component::tooltip::Tooltip::new(tip.clone()).build(window, cx)
        })
        .child(crate::theme::icon("info").size(px(13.)))
        .into_any_element()
}

pub(super) fn local_player_count(replay: &LocalReplay) -> i32 {
    if replay.num_players != 0 {
        replay.num_players
    } else {
        replay
            .teams
            .iter()
            .map(|team| team.players.len() as i32)
            .sum()
    }
}

fn valid_date(value: &str) -> Option<&str> {
    if value.len() != 10 {
        return None;
    }
    let seconds = crate::datetime::parse_instant(&format!("{value}T00:00:00Z"))?;
    (iso_date(seconds.try_into().ok()?) == value).then_some(value)
}

pub(super) fn local_iso_date(timestamp: i64) -> String {
    let local = crate::datetime::local(timestamp);
    format!("{:04}-{:02}-{:02}", local.year, local.month, local.day)
}

pub(super) fn iso_date(timestamp: u64) -> String {
    let (year, month, day) = crate::datetime::civil_from_days((timestamp / 86_400) as i64);
    format!("{year:04}-{month:02}-{day:02}")
}

#[cfg(test)]
mod tests {
    use super::{matches_local_lineup, range_spec, unit_text, valid_date, Field, Unit};
    use faf_domain::state::replays::{LocalReplayPlayer, LocalReplayTeam};

    #[test]
    fn local_sort_keeps_ties_and_note_lookup_matches_the_domain() {
        use super::{LocalFilters, LocalReplay, LocalReplayStatus, MapIndex};
        use faf_domain::state::{normalize_replay_path, ReplayNote, SocialPreferences};
        let row = |name: &str, uid| LocalReplay {
            path: r"archive\one.fafreplay".into(),
            file_name: name.into(),
            uid,
            map: name.into(),
            title: name.into(),
            mod_name: "faf".into(),
            recorder: String::new(),
            start_time: None,
            duration_seconds: None,
            modified_time: 0,
            file_size_bytes: 0,
            num_players: 0,
            teams: vec![],
            average_rating: None,
            sim_mods: vec![],
            status: LocalReplayStatus::Complete,
            watchable: true,
            game_version: None,
        };
        let rows = [
            row("bravo", Some(42)),
            row("Alpha", None),
            row("BRAVO", Some(7)),
        ];
        let maps = MapIndex::default();
        let mut social = SocialPreferences::default();
        let mut filter = LocalFilters::default();
        for sort in [1, 2] {
            filter.sort = sort;
            filter.query.sort_descending = false;
            assert_eq!(filter.indices(&rows, &maps, &social), [1, 0, 2]);
            filter.query.sort_descending = true;
            assert_eq!(filter.indices(&rows, &maps, &social), [0, 2, 1]);
        }
        let note = |replay_id, path, text: &str| ReplayNote {
            replay_id,
            path,
            comment: text.into(),
            tags: vec![],
        };
        social.replay_notes = vec![
            note(42, None, "good"),
            note(42, None, "duplicate"),
            note(
                0,
                Some(normalize_replay_path("archive/one.fafreplay")),
                "good",
            ),
        ];
        for term in ["good", "duplicate"] {
            filter.note = term.into();
            let expected: Vec<_> = [0, 2, 1]
                .into_iter()
                .filter(|&i| {
                    let row: &LocalReplay = &rows[i];
                    social
                        .replay_note_for(row.uid.unwrap_or_default(), Some(&row.path))
                        .is_some_and(|note| note.comment == term)
                })
                .collect();
            assert_eq!(filter.indices(&rows, &maps, &social), expected);
        }
    }

    #[test]
    fn local_replay_slot_narrows_only_the_first_search_name() {
        let player = |name: &str, slot| LocalReplayPlayer {
            name: name.into(),
            faction: None,
            rating: None,
            ai: false,
            country: None,
            start_spot: Some(slot),
        };
        let teams = [LocalReplayTeam {
            team: "2".into(),
            players: vec![player("Alpha", 2), player("Bravo", 7)],
        }];
        assert!(matches_local_lineup(
            &teams,
            &["ALPHA", "bravo"],
            true,
            Some(2)
        ));
        assert!(!matches_local_lineup(
            &teams,
            &["ALPHA", "bravo"],
            true,
            Some(7)
        ));
        assert!(!matches_local_lineup(&teams, &["alp"], true, None));
        assert!(matches_local_lineup(&teams, &["alp"], false, Some(2)));
        assert!(matches_local_lineup(&teams, &[], true, Some(7)));
        assert!(!matches_local_lineup(&teams, &[], true, Some(1)));
    }

    #[test]
    fn replay_sliders_read_like_the_web_range_slider() {
        assert_eq!(unit_text(1250., Unit::Plain), "1250");
        assert_eq!(unit_text(-50., Unit::Plain), "-50");
        assert_eq!(unit_text(30., Unit::Minutes), "30 min");
        assert_eq!(unit_text(20., Unit::Kilometres), "20 km");
        assert_eq!(unit_text(3.5, Unit::Stars), "3.5\u{2605}");
        let (high, min, max, step, _) = range_spec(Field::ReviewMin).expect("review range");
        assert!(high == Field::ReviewMax && min == 0. && max == 5. && step == 0.5);
        assert!(range_spec(Field::SlotsMin).is_none());
    }

    #[test]
    fn local_replay_dates_require_real_calendar_days() {
        assert_eq!(valid_date("2024-02-29"), Some("2024-02-29"));
        assert_eq!(valid_date("2026-02-29"), None);
        assert_eq!(valid_date("2026-11-28T00:00:00Z"), None);
        assert_eq!(valid_date(""), None);
    }
}
