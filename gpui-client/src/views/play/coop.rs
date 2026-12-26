//! Native Co-op view inside the Play tab: open co-op games browser (tiles and
//! list), campaign and mission selector, mission briefing, and fastest-run
//! record board.

mod host;
pub(super) mod model;

use crate::menu::AccessibleMenu;
use gpui_kit::component::scroll::ScrollableElement;
use std::cmp::Ordering;
use std::collections::HashSet;

use crate::checkbox::Checkbox;
use crate::controls::Button;
use faf_domain::state::lobby::{title_marks_exp_java_adapter, title_marks_go_adapter};
use faf_domain::state::settings::{BrowsingPreferencesPatch, CustomGameBrowserPreferencesPatch};
use faf_domain::state::{
    AuthCommand, CoopCommand, CoopMission, CoopResult, CoopScenario, CoopState, CoopStatus,
    CustomGameBrowserPreferences, CustomGameSort, CustomGameView, Game, JoinState, LobbyCommand,
    LobbyStatus, ReplayCommand, SettingsCommand, PLAYER_COUNT_OPTIONS,
};
use gpui_kit::component::button::ButtonVariants;
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::menu::PopupMenuItem;
use gpui_kit::component::{Disableable, Selectable};
use gpui_kit::prelude::*;
use gpui_kit::*;

use crate::core::{Core, HeldChanges, Slice, StateChanged};
use crate::i18n::{t, t_args};
use crate::theme::{icon, tokens};

use super::filters;
use super::maps::{MapIndex, PreviewCache};
use super::{button, input, quick_filters_button, quick_filters_row, PlayView};
use model::{
    coop_empty_reason, coop_failure_action, display_scenario_option_label, format_duration,
    format_short_date, is_open_coop_game, joinable_coop_game, plain_error, sort_coop_missions,
    sort_coop_scenarios, translate_coop_mission_description, translate_coop_mission_name,
    CoopEmptyReason, CoopFailureAction, NO_CAMPAIGN,
};

const TILE_HEIGHT: f32 = 120.;
const AUTO_TILE_WIDTH: f32 = 340.;
const MIN_TILE_WIDTH: f32 = 244.;
const STACK_AT: f32 = 900.;
const DETAIL_MIN_WIDTH: f32 = 560.;
const DETAIL_MAX_WIDTH: f32 = 660.;

const SORTS: [(CustomGameSort, &str); 6] = [
    (CustomGameSort::Players, "lobby.toolbar.sort.players"),
    (CustomGameSort::Rating, "lobby.toolbar.sort.rating"),
    (CustomGameSort::Map, "lobby.toolbar.sort.map"),
    (CustomGameSort::Host, "lobby.toolbar.sort.host"),
    (CustomGameSort::Age, "lobby.toolbar.sort.age"),
    (CustomGameSort::Title, "lobby.browser.column.game"),
];

pub(super) struct CoopView {
    core: Entity<Core>,
    play: WeakEntity<PlayView>,
    search: Entity<InputState>,
    coop: CoopState,
    status: LobbyStatus,
    join: JoinState,
    games: Vec<Game>,
    displayed: Vec<usize>,
    selected_game_id: Option<i32>,
    selected_scenario_id: Option<i32>,
    preferences: CustomGameBrowserPreferences,
    quick_filters: bool,
    layout: CustomGameView,
    preferred_columns: u8,
    columns: usize,
    list: ListState,
    row_ids: Vec<Vec<i32>>,
    maps: MapIndex,
    art: PreviewCache,
    foes: HashSet<String>,
    visible: bool,
    held: HeldChanges,
    filter_dirty: bool,
    _subscriptions: [Subscription; 2],
}

impl CoopView {
    pub fn new(
        core: Entity<Core>,
        play: WeakEntity<PlayView>,
        search: Entity<InputState>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let search_sub = cx.subscribe_in(&search, window, |this, _, event, _, cx| {
            if matches!(event, InputEvent::Change) {
                if !this.visible {
                    this.filter_dirty = true;
                    return;
                }
                this.filter(cx);
                cx.notify();
            }
        });
        let core_sub = cx.subscribe_in(&core, window, |this, _, event: &StateChanged, _, cx| {
            this.refresh(event, cx);
        });
        let mut view = Self {
            core,
            play,
            search,
            coop: CoopState::default(),
            status: LobbyStatus::Disconnected,
            join: JoinState::Idle,
            games: Vec::new(),
            displayed: Vec::new(),
            selected_game_id: None,
            selected_scenario_id: None,
            preferences: CustomGameBrowserPreferences::default(),
            quick_filters: false,
            layout: CustomGameView::default(),
            preferred_columns: 0,
            columns: 1,
            list: ListState::new(0, ListAlignment::Top, px(160.)),
            row_ids: Vec::new(),
            maps: MapIndex::default(),
            art: PreviewCache::default(),
            foes: HashSet::new(),
            visible: true,
            held: HeldChanges::default(),
            filter_dirty: false,
            _subscriptions: [search_sub, core_sub],
        };
        view.send(CoopCommand::LoadCatalog, cx);
        view.refresh(&StateChanged([Slice::All].into()), cx);
        view
    }

    pub(super) fn open_host(
        &mut self,
        mission: Option<i32>,
        title: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let initial_mission = mission.or(self.coop.selected_mission_id);
        host::open_host_coop(self.core.clone(), initial_mission, title, window, cx);
    }

    fn send(&self, command: impl Into<faf_domain::AppCommand>, cx: &App) {
        self.core.read(cx).dispatch(command);
    }

    fn patch(&self, patch: BrowsingPreferencesPatch, cx: &App) {
        self.send(
            SettingsCommand::PatchBrowsing {
                patch: Box::new(patch),
            },
            cx,
        );
    }

    fn patch_browser(&self, change: CustomGameBrowserPreferencesPatch, cx: &App) {
        self.patch(
            BrowsingPreferencesPatch {
                custom_games_browser: Some(change),
                ..Default::default()
            },
            cx,
        );
    }

    pub(super) fn set_visible(&mut self, visible: bool, cx: &mut Context<Self>) {
        if self.visible == visible {
            return;
        }
        self.visible = visible;
        if visible {
            let mut changed = false;
            if let Some(held) = self.held.take() {
                self.refresh(&held, cx);
                changed = true;
            }
            if self.filter_dirty {
                self.filter_dirty = false;
                self.filter(cx);
                changed = true;
            }
            if changed {
                cx.notify();
            }
        }
    }

    fn refresh(&mut self, event: &StateChanged, cx: &mut Context<Self>) {
        if !self.visible {
            self.held.hold(event);
            return;
        }
        let coop = event.touches(Slice::Coop);
        let lobby = event.touches(Slice::Lobby);
        let maps = event.touches(Slice::Maps);
        let social = event.touches(Slice::Social);
        let settings = event.touches(Slice::Settings);
        let preview = event.touches(Slice::MapGenerator) || event.touches(Slice::Install);
        if !(coop || lobby || maps || social || settings || preview) {
            return;
        }

        self.core.read(cx).read(|state| {
            if coop {
                self.coop = state.coop.clone();
            }
            if lobby {
                self.status = state.lobby.status;
                self.join = state.lobby.join.clone();
                self.games = state
                    .lobby
                    .games
                    .iter()
                    .filter(|game| is_open_coop_game(game))
                    .cloned()
                    .collect();
            }
            if maps {
                self.maps.refresh(&state.maps.vault);
            }
            if social {
                self.foes = state
                    .social
                    .foes
                    .iter()
                    .map(|name| name.to_lowercase())
                    .collect();
            }
            if settings {
                if self.layout != state.settings.browsing.custom_games_view {
                    self.list.remeasure();
                }
                self.preferences = state.settings.browsing.custom_games_browser.clone();
                self.layout = state.settings.browsing.custom_games_view;
                self.preferred_columns = state.settings.appearance.game_tile_columns;
            }
        });

        if coop {
            self.sync_scenario_and_mission(cx);
        }
        if lobby || maps || settings || social {
            self.filter(cx);
        }
        cx.notify();
    }

    fn sync_scenario_and_mission(&mut self, cx: &App) {
        let scenarios = sort_coop_scenarios(&self.coop.scenarios);
        let has_orphans = self.coop.missions.iter().any(|m| m.scenario_id.is_none());
        if self.selected_scenario_id.is_none() && (!scenarios.is_empty() || has_orphans) {
            let from_mission = self
                .coop
                .selected_mission()
                .map(|mission| mission.scenario_id.unwrap_or(NO_CAMPAIGN));
            self.selected_scenario_id = from_mission
                .or_else(|| scenarios.first().map(|scenario| scenario.id))
                .or_else(|| has_orphans.then_some(NO_CAMPAIGN));
        }
        let active = self.active_scenario_id(&scenarios, has_orphans);
        let missions = self.missions_in_scenario(active);
        if let Some(first) = missions.first() {
            let current_in_scenario = missions
                .iter()
                .any(|mission| Some(mission.id) == self.coop.selected_mission_id);
            if !current_in_scenario {
                self.send(
                    CoopCommand::SelectMission {
                        mission_id: first.id,
                    },
                    cx,
                );
            }
        }
    }

    fn active_scenario_id(&self, scenarios: &[CoopScenario], has_orphans: bool) -> Option<i32> {
        let valid = |id: i32| {
            (id == NO_CAMPAIGN && has_orphans) || scenarios.iter().any(|scenario| scenario.id == id)
        };
        self.selected_scenario_id
            .filter(|&id| valid(id))
            .or_else(|| scenarios.first().map(|scenario| scenario.id))
            .or_else(|| has_orphans.then_some(NO_CAMPAIGN))
    }

    fn missions_in_scenario(&self, scenario_id: Option<i32>) -> Vec<CoopMission> {
        let Some(scenario_id) = scenario_id else {
            return Vec::new();
        };
        let matching: Vec<CoopMission> = self
            .coop
            .missions
            .iter()
            .filter(|mission| {
                if scenario_id == NO_CAMPAIGN {
                    mission.scenario_id.is_none()
                } else {
                    mission.scenario_id == Some(scenario_id)
                }
            })
            .cloned()
            .collect();
        sort_coop_missions(&matching)
    }

    fn filter(&mut self, cx: &App) {
        let value = self.search.read(cx).value();
        let query = value.trim().to_lowercase();
        let prefs = &self.preferences;
        self.displayed = self
            .games
            .iter()
            .enumerate()
            .filter_map(|(index, game)| {
                let map = self.maps.display_name(&game.map);
                if !query.is_empty()
                    && ![&*game.title, &game.host, &game.map, map, &game.mod_name]
                        .into_iter()
                        .any(|field| field.to_lowercase().contains(&query))
                {
                    return None;
                }
                let matches = |rule| filters::matches_rule(game, map, rule);
                let keep = prefs.allow_rules.iter().any(matches)
                    || !(prefs.hide_private && game.password_protected
                        || prefs.hide_modded && !game.sim_mods.is_empty()
                        || prefs.hide_foes && self.foes.contains(&game.host.to_lowercase())
                        || prefs.apply_filters && prefs.rules.iter().any(matches));
                keep.then_some(index)
            })
            .collect();
        self.displayed.sort_by(|&left, &right| {
            let order = compare(prefs.sort, &self.games[left], &self.games[right]);
            if prefs.sort_reversed {
                order.reverse()
            } else {
                order
            }
        });
        self.sync_rows();
    }

    fn sync_rows(&mut self) {
        let columns = if self.layout == CustomGameView::Tiles {
            self.columns
        } else {
            1
        };
        let rows: Vec<Vec<i32>> = self
            .displayed
            .chunks(columns)
            .map(|row| row.iter().map(|&index| self.games[index].id).collect())
            .collect();
        let shared = self.row_ids.len().min(rows.len());
        let mut index = 0;
        while index < shared {
            if self.row_ids[index] == rows[index] {
                index += 1;
                continue;
            }
            let start = index;
            while index < shared && self.row_ids[index] != rows[index] {
                index += 1;
            }
            self.list.splice(start..index, index - start);
        }
        if self.row_ids.len() != rows.len() {
            self.list
                .splice(shared..self.row_ids.len(), rows.len() - shared);
        }
        self.row_ids = rows;
    }

    fn clear_filters(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.search
            .update(cx, |state, cx| state.set_value("", window, cx));
        self.filter(cx);
        cx.notify();
        self.patch_browser(
            CustomGameBrowserPreferencesPatch {
                hide_private: Some(false),
                hide_modded: Some(false),
                hide_foes: Some(false),
                apply_filters: Some(false),
                ..Default::default()
            },
            cx,
        );
    }

    fn sort_by(&self, sort: CustomGameSort, cx: &App) {
        self.patch_browser(
            CustomGameBrowserPreferencesPatch {
                sort: Some(sort),
                sort_reversed: Some(
                    self.preferences.sort == sort && !self.preferences.sort_reversed,
                ),
                ..Default::default()
            },
            cx,
        );
    }

    fn request_join(&self, id: i32, window: &mut Window, cx: &mut App) {
        let _ = self
            .play
            .update(cx, |play, cx| play.request_join(id, window, cx));
    }

    fn toolbar(
        &self,
        selected_mission: Option<i32>,
        compact: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let gap = tokens(cx).space(2);
        let surface = tokens(cx).surface;
        let current_sort = self.preferences.sort;
        let sort_menu = crate::controls::button("coop-game-sort")
            .h(px(34.))
            .bg(surface)
            .label(t(SORTS
                .iter()
                .find(|(sort, _)| *sort == current_sort)
                .unwrap()
                .1))
            .widest(SORTS.iter().map(|(_, key)| t(key)))
            .px(px(10.))
            .dropdown_caret(true)
            .font_weight(FontWeight::NORMAL)
            .accessible_menu({
                let view = cx.weak_entity();
                move |menu, _, _| {
                    SORTS.iter().fold(menu, |menu, &(sort, key)| {
                        let view = view.clone();
                        menu.item(
                            PopupMenuItem::new(t(key))
                                .checked(current_sort == sort)
                                .on_click(move |_, _, cx| {
                                    let _ = view.update(cx, |this, cx| this.sort_by(sort, cx));
                                }),
                        )
                    })
                }
            });
        let count = if self.preferences.apply_filters {
            self.preferences.rules.len()
        } else {
            0
        };
        let filter_label = if count > 0 {
            format!("{} ({count})", t("lobby.toolbar.filters"))
        } else {
            t("lobby.toolbar.filters")
        };
        let tiles = self.layout == CustomGameView::Tiles;
        type FilterToggle = (
            &'static str,
            &'static str,
            bool,
            fn(bool) -> CustomGameBrowserPreferencesPatch,
        );
        let toggles: [FilterToggle; 4] = [
            (
                "private",
                "lobby.toolbar.hidePrivate",
                self.preferences.hide_private,
                |value| CustomGameBrowserPreferencesPatch {
                    hide_private: Some(value),
                    ..Default::default()
                },
            ),
            (
                "mods",
                "lobby.toolbar.hideModded",
                self.preferences.hide_modded,
                |value| CustomGameBrowserPreferencesPatch {
                    hide_modded: Some(value),
                    ..Default::default()
                },
            ),
            (
                "foes",
                "lobby.toolbar.hideFoes",
                self.preferences.hide_foes,
                |value| CustomGameBrowserPreferencesPatch {
                    hide_foes: Some(value),
                    ..Default::default()
                },
            ),
            (
                "apply",
                "lobby.toolbar.applyFilters",
                self.preferences.apply_filters,
                |value| CustomGameBrowserPreferencesPatch {
                    apply_filters: Some(value),
                    ..Default::default()
                },
            ),
        ];

        let colors = tokens(cx).clone();
        let active = toggles.iter().filter(|(_, _, checked, _)| *checked).count();
        let search = div().child(
            input(&self.search, "lobby.toolbar.searchAria")
                .text_size(px(13.))
                .min_h(px(34.))
                .px(px(10.))
                .gap(px(8.))
                .bg(surface)
                .prefix(icon("search").size(px(15.)).text_color(colors.muted)),
        );
        let checks = toggles
            .into_iter()
            .map(|(id, label, checked, change)| {
                div()
                    .text_size(px(12.))
                    .text_color(colors.muted)
                    .child(
                        Checkbox::new(SharedString::from(format!("coop-filter-{id}")))
                            .text_label(cx, t(label))
                            .checked(checked)
                            .on_click(cx.listener(move |this, value: &bool, _, cx| {
                                this.patch_browser(change(*value), cx);
                            })),
                    )
                    .into_any_element()
            })
            .collect::<Vec<_>>();
        let (inline_search, stacked_search) = if compact {
            (None, Some(search.w_full()))
        } else {
            (
                Some(
                    search
                        .flex_grow(1.)
                        .flex_shrink(1.)
                        .flex_basis(px(180.))
                        .min_w(px(140.)),
                ),
                None,
            )
        };
        let (inline_checks, folded_checks) = if compact {
            (None, self.quick_filters.then_some(checks))
        } else {
            (Some(checks), None)
        };
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(gap)
            .child(
                crate::controls::button("coop-host-game")
                    .primary()
                    .h(px(34.))
                    .px(px(12.))
                    .icon(icon("plus").size(px(16.)))
                    .label(crate::i18n::label("lobby.toolbar.hostGame"))
                    .disabled(self.status != LobbyStatus::Connected)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.open_host(selected_mission, None, window, cx)
                    })),
            )
            .children(inline_search)
            .children(inline_checks.into_iter().flatten())
            .when(compact, |bar| {
                bar.child(
                    quick_filters_button("coop-quick-filters", self.quick_filters, active)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.quick_filters = !this.quick_filters;
                            cx.notify();
                        })),
                )
            })
            .child(
                crate::controls::button("coop-manage-filters")
                    .h(px(34.))
                    .px(px(12.))
                    .icon(icon("filter").size(px(15.)))
                    .label(filter_label)
                    .on_click(cx.listener(|this, _, window, cx| {
                        let _ = this
                            .play
                            .update(cx, |play, cx| play.open_filters(window, cx));
                    })),
            )
            .child(sort_menu)
            .child(
                div()
                    .id("coop-view-switch")
                    .role(Role::Group)
                    .aria_label(crate::i18n::label("lobby.toolbar.viewAria"))
                    .flex()
                    .h(px(34.))
                    .overflow_hidden()
                    .bg(colors.surface)
                    .border_1()
                    .border_color(colors.border)
                    .rounded(colors.radius("md"))
                    .children(
                        [
                            (CustomGameView::Tiles, "grid", "lobby.toolbar.tileView"),
                            (CustomGameView::List, "list", "lobby.toolbar.listView"),
                        ]
                        .into_iter()
                        .enumerate()
                        .map(|(index, (layout, name, key))| {
                            let on = tiles == (layout == CustomGameView::Tiles);
                            div()
                                .h_full()
                                .flex()
                                .when(index > 0, |node| {
                                    node.border_l_1().border_color(colors.border)
                                })
                                .child(
                                    crate::controls::button(SharedString::from(format!(
                                        "coop-{key}"
                                    )))
                                    .ghost()
                                    .w(px(34.))
                                    .h_full()
                                    .rounded(px(0.))
                                    .icon(icon(name).size(px(15.)).text_color(if on {
                                        colors.text
                                    } else {
                                        colors.subtle
                                    }))
                                    .when(on, |button| button.bg(colors.surface_raised))
                                    .accessibility_label(t(key))
                                    .tooltip(t(key))
                                    .selected(on)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.patch(
                                            BrowsingPreferencesPatch {
                                                custom_games_view: Some(layout),
                                                ..Default::default()
                                            },
                                            cx,
                                        )
                                    })),
                                )
                        }),
                    ),
            )
            .child(
                crate::controls::button("coop-refresh-catalog")
                    .w(px(34.))
                    .h(px(34.))
                    .icon(icon("refresh").size(px(15.)))
                    .accessibility_label(crate::i18n::label("lobby.coop.refresh"))
                    .tooltip(crate::i18n::label("lobby.coop.refresh"))
                    .on_click(
                        cx.listener(|this, _, _, cx| this.send(CoopCommand::RefreshCatalog, cx)),
                    ),
            )
            .children(stacked_search)
            .children(folded_checks.map(quick_filters_row))
    }

    fn render_games_pane(
        &mut self,
        selected_mission: Option<i32>,
        displayed_games: &[Game],
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let colors = tokens(cx).clone();
        let connected = self.status == LobbyStatus::Connected;
        let joinable = joinable_coop_game(displayed_games, self.selected_game_id).cloned();
        let join_busy = !matches!(self.join, JoinState::Idle | JoinState::Failed { .. });
        let joining_this = matches!(
            (&self.join, &joinable),
            (JoinState::Joining { id, .. }, Some(game)) if *id == game.id
        );

        let body = if displayed_games.is_empty() {
            self.render_games_empty(selected_mission, cx)
                .into_any_element()
        } else {
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_h_0()
                .min_w_0()
                .when(self.layout == CustomGameView::List, |node| {
                    node.child(self.list_header(cx))
                })
                .child(crate::scrollbars::variable(
                    self.list.clone(),
                    list(self.list.clone(), cx.processor(Self::browser_row))
                        .flex_1()
                        .min_h_0()
                        .w_full(),
                ))
                .into_any_element()
        };

        div()
            .id("coop-games-pane")
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .min_h(px(240.))
            .overflow_hidden()
            .p(colors.space(3))
            .bg(colors.surface)
            .border_1()
            .border_color(colors.border)
            .rounded(colors.radius("md"))
            .child(
                div()
                    .id("coop-game-browser")
                    .role(Role::List)
                    .aria_label(crate::i18n::label("lobby.coop.openGames"))
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .child(body),
            )
            .when_some(joinable, |node, game| {
                let id = game.id;
                let title = game.title.clone();
                let join_label = t(if joining_this {
                    "lobby.details.joining"
                } else {
                    "lobby.details.joinGame"
                });
                node.child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(colors.space(3))
                        .mt(colors.space(3))
                        .pt(colors.space(3))
                        .border_t_1()
                        .border_color(colors.border)
                        .child(
                            div()
                                .min_w_0()
                                .flex_1()
                                .truncate()
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(title.clone()),
                        )
                        .child(
                            crate::controls::button("coop-join-selected")
                                .primary()
                                .h(px(32.))
                                .icon(icon("play").size(px(14.)))
                                .label(join_label)
                                .accessibility_label(t_args(
                                    "lobby.coop.joinNamed",
                                    &[("title", &title)],
                                ))
                                .when(join_busy && !joining_this, |button| {
                                    button
                                        .tooltip(crate::i18n::label("lobby.details.alreadyInGame"))
                                })
                                .disabled(!connected || join_busy)
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.request_join(id, window, cx)
                                })),
                        ),
                )
            })
    }

    fn render_games_empty(
        &self,
        selected_mission: Option<i32>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let colors = tokens(cx).clone();
        let reason = coop_empty_reason(self.status, self.games.len());
        let (icon_name, title, hint, action): (&str, &str, Option<&str>, Option<Button>) =
            match reason {
                CoopEmptyReason::Disconnected => (
                    "globe",
                    "lobby.browser.disconnected",
                    Some("lobby.browser.disconnectedHint"),
                    Some(
                        button("coop-reconnect", "status.reconnect")
                            .primary()
                            .on_click(
                                cx.listener(|this, _, _, cx| this.send(LobbyCommand::Connect, cx)),
                            ),
                    ),
                ),
                CoopEmptyReason::Connecting => ("refresh", "lobby.browser.connecting", None, None),
                CoopEmptyReason::Filtered => (
                    "search",
                    "lobby.browser.noMatch",
                    Some("lobby.browser.noMatchHint"),
                    Some(
                        button("coop-clear-filters", "lobby.browser.clearFilters").on_click(
                            cx.listener(|this, _, window, cx| this.clear_filters(window, cx)),
                        ),
                    ),
                ),
                CoopEmptyReason::None => (
                    "users",
                    "lobby.coop.noOpenGames",
                    Some("lobby.coop.hostToPlay"),
                    Some(
                        button("coop-empty-host", "lobby.toolbar.hostGame")
                            .primary()
                            .icon(icon("plus").size(px(14.)))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.open_host(selected_mission, None, window, cx)
                            })),
                    ),
                ),
            };
        div()
            .id("coop-games-empty")
            .role(Role::Status)
            .aria_label(t(title))
            .flex()
            .flex_1()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(3.))
            .p(colors.space(4))
            .text_center()
            .child(icon(icon_name).size(px(24.)).text_color(colors.subtle))
            .child(
                div()
                    .mt(px(7.))
                    .text_size(px(14.))
                    .font_weight(FontWeight::BOLD)
                    .child(t(title)),
            )
            .children(hint.map(|key| {
                div()
                    .text_size(px(12.))
                    .text_color(colors.subtle)
                    .child(t(key))
            }))
            .children(action.map(|action| div().mt(colors.space(2)).child(action)))
    }

    fn list_header(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = tokens(cx).clone();
        div()
            .flex()
            .gap(colors.space(2))
            .px(colors.space(2))
            .pb(colors.space(1))
            .border_b_1()
            .border_color(colors.border)
            .children(
                [
                    (CustomGameSort::Title, "lobby.browser.column.game", 2.),
                    (CustomGameSort::Host, "lobby.browser.hostedBy", 1.),
                    (CustomGameSort::Map, "lobby.browser.column.map", 1.),
                    (CustomGameSort::Players, "lobby.browser.column.players", 0.7),
                    (CustomGameSort::Rating, "lobby.browser.column.rating", 0.7),
                ]
                .into_iter()
                .enumerate()
                .map(|(index, (sort, key, weight))| {
                    let arrow = if !self.preferences.sort_reversed
                        ^ !matches!(sort, CustomGameSort::Players | CustomGameSort::Rating)
                    {
                        " ↓"
                    } else {
                        " ↑"
                    };
                    let label = if sort == self.preferences.sort {
                        format!("{}{arrow}", t(key))
                    } else {
                        t(key)
                    };
                    div()
                        .flex_basis(px(0.))
                        .flex_grow(weight)
                        .min_w_0()
                        .overflow_hidden()
                        .child(
                            crate::controls::button(("coop-game-column", index))
                                .h(px(32.))
                                .ghost()
                                .label(label)
                                .on_click(
                                    cx.listener(move |this, _, _, cx| this.sort_by(sort, cx)),
                                ),
                        )
                }),
            )
    }

    fn browser_row(
        &mut self,
        index: usize,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let colors = tokens(cx).clone();
        let tiles = self.layout == CustomGameView::Tiles;
        let slots = if tiles { self.columns } else { 1 };
        let start = index * slots;
        let end = (start + slots).min(self.displayed.len());
        let Some(row) = self.displayed.get(start..end) else {
            return div().into_any_element();
        };
        let games: Vec<_> = row.iter().map(|&idx| self.games[idx].clone()).collect();
        div()
            .w_full()
            .flex()
            .gap(colors.space(2))
            .pb(colors.space(2))
            .children(games.iter().map(|game| self.game_item(game, tiles, cx)))
            .children((games.len()..slots).map(|_| div().flex_1()))
            .into_any_element()
    }

    fn game_item(&mut self, game: &Game, tile: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = tokens(cx).clone();
        let id = game.id;
        let active = self.selected_game_id == Some(id);
        let map = self.maps.display_name(&game.map).to_string();
        let players = format!("{} / {}", playing_count(game), game.max_players);
        let rating = t_args(
            "lobby.browser.tileRating",
            &[("rating", &game.average_rating.to_string())],
        );
        let host = t_args("lobby.details.host", &[("name", &game.host)]);
        let view = cx.weak_entity();
        let row = div()
            .id(("coop-game", id as usize))
            .role(Role::ListItem)
            .aria_selected(active)
            .aria_label(t_args(
                "lobby.browser.tileAria",
                &[("title", &game.title), ("host", &game.host)],
            ))
            .tab_index(0)
            .flex_1()
            .min_w_0()
            .overflow_hidden()
            .cursor_pointer()
            .border_1()
            .border_color(if active { colors.accent } else { colors.border })
            .rounded(colors.radius("md"))
            .bg(if active {
                colors.surface_raised
            } else {
                colors.surface
            })
            .hover(|style| style.bg(colors.surface_hover))
            .focus_visible(|style| style.border_color(colors.accent).bg(colors.surface_hover))
            .on_a11y_action(AccessibleAction::Click, move |_, _, cx| {
                let _ = view.update(cx, |this, cx| {
                    this.selected_game_id = Some(id);
                    cx.notify();
                });
            })
            .on_click(cx.listener(move |this, click: &ClickEvent, window, cx| {
                this.selected_game_id = Some(id);
                if click.click_count() == 2 {
                    this.request_join(id, window, cx);
                }
                cx.notify();
            }))
            .on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                match event.keystroke.key.as_str() {
                    "enter" => {
                        this.selected_game_id = Some(id);
                        this.request_join(id, window, cx);
                    }
                    "space" => {
                        this.selected_game_id = Some(id);
                        cx.notify();
                    }
                    _ => return,
                }
                cx.stop_propagation();
            }));

        if tile {
            let art = self.art.image(&self.core, &self.maps, &game.map, false, cx);
            row.flex()
                .h(px(TILE_HEIGHT))
                .child(
                    div()
                        .w(px(TILE_HEIGHT))
                        .h_full()
                        .flex_none()
                        .overflow_hidden()
                        .border_r_1()
                        .border_color(colors.border)
                        .child(art),
                )
                .child(
                    div()
                        .flex()
                        .flex_1()
                        .min_w_0()
                        .flex_col()
                        .gap(colors.space(1))
                        .p(colors.space(2))
                        .child(
                            div()
                                .truncate()
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(game.title.clone()),
                        )
                        .child(div().truncate().text_color(colors.muted).child(map))
                        .child(
                            div()
                                .truncate()
                                .text_size(px(11.))
                                .text_color(colors.muted)
                                .child(host),
                        )
                        .children(game_tags(game, cx))
                        .child(
                            div()
                                .flex()
                                .mt_auto()
                                .justify_between()
                                .items_center()
                                .text_size(px(12.))
                                .child(players)
                                .child(rating),
                        ),
                )
                .into_any_element()
        } else {
            row.flex()
                .items_center()
                .gap(colors.space(2))
                .px(colors.space(2))
                .h(px(40.))
                .child(list_cell(game.title.clone(), 2.).font_weight(FontWeight::SEMIBOLD))
                .child(list_cell(game.host.clone(), 1.))
                .child(list_cell(map, 1.))
                .child(list_cell(players, 0.7))
                .child(list_cell(rating, 0.7))
                .into_any_element()
        }
    }

    fn render_detail_pane(
        &self,
        scenarios: &[CoopScenario],
        active_scenario_id: Option<i32>,
        missions_in_scenario: &[CoopMission],
        selected_mission: Option<&CoopMission>,
        width: Option<f32>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let colors = tokens(cx).clone();
        let has_orphans = self.coop.missions.iter().any(|m| m.scenario_id.is_none());
        let active_scenario_label = match active_scenario_id {
            Some(NO_CAMPAIGN) => t("lobby.coop.withoutCampaign"),
            Some(id) => scenarios
                .iter()
                .find(|scenario| scenario.id == id)
                .map(display_scenario_option_label)
                .unwrap_or_else(|| t("lobby.coop.campaign")),
            None => t("lobby.coop.campaign"),
        };
        let selected_mission_label = selected_mission
            .map(|mission| translate_coop_mission_name(&mission.map_folder_name, &mission.name))
            .unwrap_or_else(|| t("lobby.coop.selectMission"));

        let scenario_choices: Vec<(i32, String)> = scenarios
            .iter()
            .map(|scenario| (scenario.id, display_scenario_option_label(scenario)))
            .chain(has_orphans.then(|| (NO_CAMPAIGN, t("lobby.coop.withoutCampaign"))))
            .collect();
        let mission_choices: Vec<(i32, String)> = missions_in_scenario
            .iter()
            .map(|mission| {
                (
                    mission.id,
                    translate_coop_mission_name(&mission.map_folder_name, &mission.name),
                )
            })
            .collect();

        let weak_scenario = cx.weak_entity();
        let scenario_picker = crate::controls::button("coop-scenario-select")
            .bg(tokens(cx).bg)
            .px(px(8.))
            .text_size(px(13.))
            .w_full()
            .h(px(34.))
            .label(active_scenario_label)
            .dropdown_caret(true)
            .font_weight(FontWeight::NORMAL)
            .disabled(scenario_choices.is_empty())
            .accessible_menu(move |menu, _, _| {
                scenario_choices.iter().fold(menu, |menu, (id, label)| {
                    let id = *id;
                    let view = weak_scenario.clone();
                    menu.item(
                        PopupMenuItem::new(label.clone())
                            .checked(active_scenario_id == Some(id))
                            .on_click(move |_, _, cx| {
                                let _ = view.update(cx, |this, cx| {
                                    this.selected_scenario_id = Some(id);
                                    this.sync_scenario_and_mission(cx);
                                    cx.notify();
                                });
                            }),
                    )
                })
            });

        let selected_id = selected_mission.map(|mission| mission.id);
        let weak_mission = cx.weak_entity();
        let mission_picker = crate::controls::button("coop-mission-select")
            .bg(tokens(cx).bg)
            .px(px(8.))
            .text_size(px(13.))
            .w_full()
            .h(px(34.))
            .label(selected_mission_label)
            .dropdown_caret(true)
            .font_weight(FontWeight::NORMAL)
            .disabled(mission_choices.is_empty())
            .accessible_menu(move |menu, _, _| {
                mission_choices.iter().fold(menu, |menu, (id, label)| {
                    let id = *id;
                    let view = weak_mission.clone();
                    menu.item(
                        PopupMenuItem::new(label.clone())
                            .checked(selected_id == Some(id))
                            .on_click(move |_, _, cx| {
                                let _ = view.update(cx, |this, cx| {
                                    this.send(CoopCommand::SelectMission { mission_id: id }, cx);
                                });
                            }),
                    )
                })
            });

        let mut pane = div()
            .id("coop-detail-pane")
            .flex()
            .flex_col()
            .min_h(px(260.))
            .min_w_0()
            .overflow_hidden()
            .p(px(14.))
            .gap(colors.space(3))
            .bg(colors.surface)
            .border_1()
            .border_color(colors.border)
            .rounded(colors.radius("lg"));

        if let Some(fixed) = width {
            pane = pane.w(px(fixed)).flex_none();
        } else {
            pane = pane.w_full().flex_none();
        }

        pane.child(
            div()
                .flex()
                .flex_wrap()
                .gap(colors.space(2))
                .child(picker_field("lobby.coop.campaign", scenario_picker, cx))
                .child(picker_field("lobby.coop.mission", mission_picker, cx)),
        )
        .child(match selected_mission {
            Some(mission) => self.render_mission_detail(mission, cx).into_any_element(),
            None => div()
                .text_color(colors.muted)
                .child(crate::i18n::label("lobby.coop.selectAbove"))
                .into_any_element(),
        })
    }

    fn render_mission_detail(
        &self,
        mission: &CoopMission,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let colors = tokens(cx).clone();
        let description =
            translate_coop_mission_description(&mission.map_folder_name, &mission.description);
        let player_count = self.coop.player_count;
        let leaderboard = self.coop.leaderboard.clone();
        let leaderboard_len = leaderboard.len();

        div()
            .id("coop-mission-leaderboard")
            .when(
                matches!(self.coop.leaderboard_status, CoopStatus::Failed { .. }),
                |section| {
                    section
                        .role(Role::Group)
                        .aria_description(crate::i18n::label("lobby.coop.leaderboardFailed"))
                },
            )
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .gap(colors.space(2))
            .when(!description.is_empty(), |node| {
                node.child(crate::scrollbars::panel(
                    div()
                        .id("coop-mission-brief")
                        .max_h(px(160.))
                        .overflow_y_scroll()
                        .mt(px(10.))
                        .mb(px(12.))
                        .text_size(px(13.))
                        .line_height(relative(1.5))
                        .child(description),
                    None,
                ))
            })
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(colors.space(2))
                    .pt(colors.space(1))
                    .child(
                        div()
                            .id("coop-fastest-heading")
                            .role(Role::Heading)
                            .aria_level(3)
                            .aria_label(crate::i18n::label("lobby.coop.fastest"))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(crate::i18n::label("lobby.coop.fastest")),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(colors.space(2))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(4.))
                                    .text_size(px(11.))
                                    .text_color(colors.muted)
                                    .child(icon("users").size(px(13.)).text_color(colors.muted))
                                    .child(format!("{}:", t("lobby.coop.column.players"))),
                            )
                            .child(
                                div()
                                    .id("coop-player-count-group")
                                    .role(Role::Group)
                                    .aria_label(crate::i18n::label("lobby.coop.teamSizeAria"))
                                    .flex()
                                    .items_center()
                                    .gap(px(2.))
                                    .p(px(2.))
                                    .bg(colors.surface_raised)
                                    .border_1()
                                    .border_color(colors.border)
                                    .rounded(colors.radius("sm"))
                                    .children(PLAYER_COUNT_OPTIONS.into_iter().map(|count| {
                                        let active = player_count == count;
                                        let label = if count == 0 {
                                            t("lobby.coop.anyCount")
                                        } else {
                                            count.to_string()
                                        };
                                        div()
                                            .id(("coop-team-size", count as usize))
                                            .role(Role::Button)
                                            .aria_label(if count == 0 {
                                                t("lobby.coop.anyCount")
                                            } else {
                                                crate::i18n::t_count(
                                                    "lobby.coop.teamSizeTitle",
                                                    i64::from(count),
                                                )
                                            })
                                            .cursor_pointer()
                                            .px(px(8.))
                                            .py(px(3.))
                                            .rounded(colors.radius("sm"))
                                            .text_size(px(11.))
                                            .font_weight(if active {
                                                FontWeight::SEMIBOLD
                                            } else {
                                                FontWeight::MEDIUM
                                            })
                                            .bg(if active {
                                                colors.surface
                                            } else {
                                                colors.surface.opacity(0.)
                                            })
                                            .text_color(if active {
                                                colors.text
                                            } else {
                                                colors.muted
                                            })
                                            .hover(|s| {
                                                s.bg(colors.surface_hover).text_color(colors.text)
                                            })
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.send(
                                                    CoopCommand::SetPlayerCount {
                                                        player_count: count,
                                                    },
                                                    cx,
                                                );
                                            }))
                                            .child(label)
                                    })),
                            ),
                    ),
            )
            .children(match &self.coop.leaderboard_status {
                CoopStatus::Failed { reason, kind } => Some(
                    self.render_failure(
                        "coop-leaderboard-failure",
                        t("lobby.coop.recordsFailed"),
                        reason,
                        *kind,
                        move |this, cx| this.send(CoopCommand::SetPlayerCount { player_count }, cx),
                        cx,
                    )
                    .into_any_element(),
                ),
                CoopStatus::Loading => Some(
                    div()
                        .text_color(colors.muted)
                        .child(crate::i18n::label("lobby.coop.loadingRecords"))
                        .into_any_element(),
                ),
                _ => None,
            })
            .when(
                self.coop.leaderboard_status == CoopStatus::Ready && leaderboard.is_empty(),
                |node| {
                    node.child(
                        div()
                            .text_color(colors.muted)
                            .child(crate::i18n::label("lobby.coop.noRecords")),
                    )
                },
            )
            .when(!leaderboard.is_empty(), |node| {
                let core = self.core.clone();
                node.child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_h_0()
                        .child(board_header(cx))
                        .child(crate::scrollbars::uniform(
                            uniform_list(
                                "coop-leaderboard-rows",
                                leaderboard_len,
                                move |range: std::ops::Range<usize>, _, cx| {
                                    range
                                        .filter_map(|index| {
                                            let entry = leaderboard.get(index)?;
                                            Some(board_row(entry, &core, cx))
                                        })
                                        .collect()
                                },
                            )
                            .flex_1()
                            .min_h(px(140.))
                            .w_full(),
                            None,
                        )),
                )
            })
    }

    fn render_failure(
        &self,
        id: &'static str,
        title: String,
        reason: &str,
        kind: faf_domain::state::RequestFailureKind,
        on_retry: impl Fn(&mut Self, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let colors = tokens(cx).clone();
        let action = coop_failure_action(kind);
        let summary = plain_error(reason);
        div()
            .id(id)
            .role(Role::Alert)
            .aria_label(format!("{title}: {summary}"))
            .flex()
            .items_center()
            .gap(colors.space(2))
            .p(colors.space(3))
            .bg(colors.surface)
            .border_1()
            .border_color(colors.error)
            .text_color(colors.color("error-text"))
            .rounded(colors.radius("md"))
            .child(icon("activity").size(px(18.)).text_color(colors.error))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(div().font_weight(FontWeight::SEMIBOLD).child(title))
                    .child(div().text_size(px(12.)).child(summary)),
            )
            .when(action == CoopFailureAction::SignOut, |node| {
                node.child(
                    button("coop-error-signout", "lobby.coop.signOut")
                        .icon(icon("logout").size(px(14.)))
                        .on_click(cx.listener(|this, _, _, cx| this.send(AuthCommand::Logout, cx))),
                )
            })
            .when(action == CoopFailureAction::Retry, |node| {
                node.child(
                    button("coop-error-retry", "lobby.coop.retry")
                        .icon(icon("refresh").size(px(14.)))
                        .on_click(cx.listener(move |this, _, _, cx| on_retry(this, cx))),
                )
            })
    }
}

impl Render for CoopView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = tokens(cx).clone();
        let viewport_width = f32::from(window.viewport_size().width);
        let stacked = viewport_width <= STACK_AT;
        let rail = crate::shell::rail_width(window, cx);
        let detail_width = if stacked {
            None
        } else {
            // `minmax(0, 1fr) minmax(560px, 660px)`: the record board takes
            // its full width first, the games what is left.
            Some((viewport_width - rail - 68.).clamp(DETAIL_MIN_WIDTH, DETAIL_MAX_WIDTH))
        };
        let games_width = if let Some(detail) = detail_width {
            (viewport_width - rail - detail - 48.).max(240.)
        } else {
            (viewport_width - rail - 36.).max(240.)
        };
        let columns = if self.preferred_columns == 0 {
            ((games_width / AUTO_TILE_WIDTH) as usize).max(1)
        } else {
            let fit = ((games_width / MIN_TILE_WIDTH) as usize).max(1);
            usize::from(self.preferred_columns).min(fit)
        };
        if columns != self.columns {
            self.columns = columns;
            self.sync_rows();
        }

        let scenarios = sort_coop_scenarios(&self.coop.scenarios);
        let has_orphans = self.coop.missions.iter().any(|m| m.scenario_id.is_none());
        let active_scenario_id = self.active_scenario_id(&scenarios, has_orphans);
        let missions_in_scenario = self.missions_in_scenario(active_scenario_id);
        let selected_mission = self
            .coop
            .selected_mission()
            .cloned()
            .or_else(|| missions_in_scenario.first().cloned());
        let selected_mission_id = selected_mission.as_ref().map(|mission| mission.id);
        let displayed_games: Vec<Game> = self
            .displayed
            .iter()
            .filter_map(|&idx| self.games.get(idx).cloned())
            .collect();

        let catalog_banner = match &self.coop.catalog_status {
            CoopStatus::Failed { reason, kind } => Some(
                self.render_failure(
                    "coop-catalog-failure",
                    t("lobby.coop.loadFailed"),
                    reason,
                    *kind,
                    |this, cx| this.send(CoopCommand::LoadCatalog, cx),
                    cx,
                )
                .into_any_element(),
            ),
            _ => None,
        };

        let games_pane = self.render_games_pane(selected_mission_id, &displayed_games, cx);
        let detail_pane = self.render_detail_pane(
            &scenarios,
            active_scenario_id,
            &missions_in_scenario,
            selected_mission.as_ref(),
            detail_width,
            cx,
        );

        let content = if stacked {
            div()
                .id("coop-stacked-scroll")
                .flex_1()
                .min_h_0()
                .overflow_y_scrollbar()
                .flex()
                .flex_col()
                .gap(colors.space(3))
                .child(games_pane)
                .child(detail_pane)
                .into_any_element()
        } else {
            div()
                .flex()
                .flex_1()
                .min_h_0()
                .gap(colors.space(3))
                .child(games_pane)
                .child(detail_pane)
                .into_any_element()
        };

        div()
            .id("coop-panel")
            .flex()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .flex_col()
            .gap(colors.space(3))
            .children(catalog_banner)
            .child(self.toolbar(selected_mission_id, stacked, cx))
            .child(content)
    }
}

fn picker_field(label_key: &str, control: impl IntoElement, cx: &App) -> Div {
    let colors = tokens(cx);
    div()
        .flex_1()
        .min_w(px(180.))
        .flex()
        .flex_col()
        .gap(px(4.))
        .child(
            div()
                .text_size(px(11.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(colors.muted)
                .child(t(label_key).to_uppercase()),
        )
        .child(control)
}

fn board_header(cx: &App) -> impl IntoElement {
    let colors = tokens(cx);
    let columns = [
        ("#".to_owned(), 5.0_f32),
        (t("lobby.coop.column.time"), 11.0),
        (t("lobby.coop.column.players"), 10.0),
        (t("lobby.coop.column.team"), 34.0),
        (t("lobby.coop.column.secondary"), 12.0),
        (t("lobby.coop.column.played"), 16.0),
        (t("lobby.coop.column.replay"), 12.0),
    ];
    div()
        .w_full()
        .flex()
        .items_center()
        .py(px(5.))
        .border_b_1()
        .border_color(colors.border)
        .children(columns.into_iter().map(|(label, share)| {
            div()
                .min_w_0()
                .flex_basis(px(0.))
                .flex_grow(share)
                .px(px(8.))
                .truncate()
                .text_size(px(11.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(colors.muted)
                .child(label.to_uppercase())
        }))
}

fn board_row(result: &CoopResult, core: &Entity<Core>, cx: &App) -> impl IntoElement {
    let colors = tokens(cx).clone();
    let team_text = if result.players.is_empty() {
        t("lobby.coop.unknownPlayers")
    } else {
        result.players.join(", ")
    };
    let team_muted = result.players.is_empty();
    let secondary = if result.secondary_objectives {
        t("lobby.coop.yes")
    } else {
        t("lobby.coop.no")
    };
    let played = result
        .played_at
        .map(format_short_date)
        .unwrap_or_else(|| t("common.unknown"));
    let played_muted = result.played_at.is_none();
    let replay_cell = match result.replay_id {
        Some(uid) => {
            let core = core.clone();
            div()
                .id(("coop-watch-replay", result.id as usize))
                .role(Role::Button)
                .aria_label(crate::i18n::label("lobby.coop.watchRunTitle"))
                .cursor_pointer()
                .flex()
                .items_center()
                .gap(px(4.))
                .px(px(6.))
                .py(px(2.))
                .rounded(colors.radius("sm"))
                .bg(colors.surface_raised)
                .border_1()
                .border_color(colors.border)
                .text_size(px(12.))
                .font_weight(FontWeight(550.))
                .text_color(colors.accent)
                .hover(|s| s.border_color(colors.accent).bg(colors.surface))
                .on_click(move |_, _, cx| {
                    core.read(cx).dispatch(ReplayCommand::WatchVault { uid });
                })
                .child(icon("play").size(px(11.)).text_color(colors.accent))
                .child(crate::i18n::label("lobby.coop.watch"))
                .into_any_element()
        }
        None => div()
            .text_size(px(11.))
            .text_color(colors.subtle)
            .truncate()
            .child(crate::i18n::label("lobby.coop.noReplay"))
            .into_any_element(),
    };

    div()
        .id(("coop-record-row", result.id as usize))
        .role(Role::ListItem)
        .aria_label(format!(
            "#{} {} {}",
            result.ranking,
            format_duration(result.duration_seconds),
            team_text
        ))
        .w_full()
        .h(px(32.))
        .flex()
        .items_center()
        .text_size(px(12.))
        .border_b_1()
        .border_color(colors.border)
        .child(board_cell(result.ranking.to_string(), 5.0))
        .child(
            board_cell(format_duration(result.duration_seconds), 11.0)
                .font_family(colors.mono_font_family.clone()),
        )
        .child(board_cell(result.player_count.to_string(), 10.0))
        .child(board_cell(team_text, 34.0).when(team_muted, |node| node.text_color(colors.muted)))
        .child(board_cell(secondary, 12.0))
        .child(board_cell(played, 16.0).when(played_muted, |node| node.text_color(colors.muted)))
        .child(
            div()
                .min_w_0()
                .flex_basis(px(0.))
                .flex_grow(12.0)
                .px(px(8.))
                .flex()
                .items_center()
                .child(replay_cell),
        )
}

fn board_cell(value: String, share: f32) -> Div {
    div()
        .min_w_0()
        .flex_basis(px(0.))
        .flex_grow(share)
        .px(px(8.))
        .truncate()
        .child(value)
}

fn game_tags(game: &Game, cx: &App) -> Option<Div> {
    let colors = tokens(cx);
    let mut tags = Vec::new();
    if game.password_protected {
        tags.push(("lobby.browser.private", colors.muted));
    }
    if title_marks_go_adapter(&game.title) {
        tags.push(("lobby.browser.goAdapter", colors.muted));
    }
    if title_marks_exp_java_adapter(&game.title) {
        tags.push(("lobby.browser.expJavaAdapter", colors.muted));
    }
    (!tags.is_empty()).then(|| {
        div()
            .flex()
            .flex_nowrap()
            .overflow_hidden()
            .gap(colors.space(1))
            .children(tags.into_iter().map(|(key, color)| {
                div()
                    .text_size(px(11.))
                    .text_color(color)
                    .px(colors.space(1))
                    .bg(colors.surface_raised)
                    .rounded(colors.radius("sm"))
                    .child(t(key))
            }))
    })
}

fn list_cell(value: String, weight: f32) -> Div {
    div()
        .min_w_0()
        .flex_basis(px(0.))
        .flex_grow(weight)
        .truncate()
        .child(value)
}

fn compare(sort: CustomGameSort, left: &Game, right: &Game) -> Ordering {
    let alphabetical = |left: &str, right: &str| left.to_lowercase().cmp(&right.to_lowercase());
    match sort {
        CustomGameSort::Players => right.players.cmp(&left.players),
        CustomGameSort::Rating => right.average_rating.cmp(&left.average_rating),
        CustomGameSort::Map => alphabetical(&left.map, &right.map),
        CustomGameSort::Host => alphabetical(&left.host, &right.host),
        CustomGameSort::Age => right.hosted_at.cmp(&left.hosted_at),
        CustomGameSort::Title => alphabetical(&left.title, &right.title),
    }
}

fn playing_count(game: &Game) -> i32 {
    if game.teams.is_empty() {
        return game.players;
    }
    game.teams
        .iter()
        .filter(|(id, _)| !matches!(id.as_str(), "-1" | "null"))
        .map(|(_, players)| players.len() as i32)
        .sum()
}
