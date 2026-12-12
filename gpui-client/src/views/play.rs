//! The native Play frame and custom-games browser.

mod browser;
mod columns;
mod coop;
mod dialog;
mod filters;
mod galactic_war;
mod host;
mod join;
pub mod join_progress;
pub(super) mod maps;
mod matchmaker;
pub(crate) mod preview;

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use faf_domain::state::lobby::rating_for_game;
use faf_domain::state::settings::{BrowsingPreferencesPatch, CustomGameBrowserPreferencesPatch};
use faf_domain::state::*;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{Disableable, Selectable, Sizable};
use gpui_kit::prelude::*;
use gpui_kit::*;

use crate::core::{Core, Slice, StateChanged};
use crate::i18n::{t, t_args};
use crate::theme::{tokens, Tokens};
use maps::{MapIndex, PreviewCache};

const SEARCH_KEY: &str = "play.search";
const MODES: [(PlayMode, &str); 4] = [
    (PlayMode::Custom, "lobby.mode.custom"),
    (PlayMode::Matchmaking, "lobby.mode.matchmaking"),
    (PlayMode::Coop, "lobby.mode.coop"),
    (PlayMode::GalacticWar, "lobby.mode.galacticWar"),
];

fn sync_game(games: &mut Vec<Game>, index: usize, game: &Game) -> bool {
    match games.get_mut(index) {
        Some(old) if old == game => return false,
        Some(old) => old.clone_from(game),
        None => games.push(game.clone()),
    }
    true
}

pub struct PlayView {
    core: Entity<Core>,
    mode: PlayMode,
    mode_focus: Vec<FocusHandle>,
    counts: [usize; 4],
    status: LobbyStatus,
    join: JoinState,
    attempts: join::Attempts,
    games: Vec<Game>,
    coop_games: Vec<Game>,
    displayed: Vec<usize>,
    selected: Option<i32>,
    search: Entity<InputState>,
    save_search: Option<Task<()>>,
    preferences: CustomGameBrowserPreferences,
    layout: CustomGameView,
    list: ListState,
    row_ids: Vec<Vec<i32>>,
    columns: usize,
    preferred_columns: u8,
    maps: MapIndex,
    art: PreviewCache,
    mod_ranks: HashMap<String, bool>,
    friends: HashSet<String>,
    foes: HashSet<String>,
    list_width: f32,
    detail_drag: Option<(Pixels, f32)>,
    detail_drag_width: Option<u32>,
    column_drag: Option<[u32; columns::COUNT]>,
    column_resizing: Option<[u32; columns::COUNT]>,
    column_origin: Pixels,
    quick_filters: bool,
    expanded_mods: Option<i32>,
    own_name: String,
    name_colors: faf_domain::state::settings::ChatNameColors,
    colored_names: bool,
    own_profile: Option<PlayerProfile>,
    host_prefill: Option<String>,
    host_filters: Option<host::HostFilters>,
    pending_host_map: Option<String>,
    tab_visible: bool,
    dirty_slices: std::collections::BTreeSet<Slice>,
    matchmaker: Option<Entity<matchmaker::MatchmakerView>>,
    coop: Option<Entity<coop::CoopView>>,
    galactic_war: Option<Entity<galactic_war::GalacticWarView>>,
    _subscriptions: [Subscription; 2],
}

impl PlayView {
    pub fn new(core: Entity<Core>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let saved_search = core.read(cx).read(|state| {
            state
                .settings
                .browsing
                .remembered_filters
                .get(SEARCH_KEY)
                .and_then(|raw| serde_json::from_str::<String>(raw).ok())
                .unwrap_or_default()
        });
        let search = new_input(window, cx, "lobby.toolbar.searchPlaceholder", saved_search);
        let search_subscription = cx.subscribe_in(&search, window, |this, _, event, _, cx| {
            if matches!(event, InputEvent::Change) {
                this.filter(cx);
                this.save_search = Some(cx.spawn(async move |this, cx| {
                    cx.background_executor()
                        .timer(Duration::from_millis(300))
                        .await;
                    let _ = this.update(cx, |this, cx| this.persist_search(cx));
                }));
                cx.notify();
            }
        });
        let core_subscription = cx.subscribe_in(
            &core,
            window,
            |this, _, event: &StateChanged, window, cx| {
                this.refresh(event, window, cx);
            },
        );
        let mut view = Self {
            core,
            mode: PlayMode::Custom,
            mode_focus: MODES.iter().map(|_| cx.focus_handle()).collect(),
            counts: [0; 4],
            status: LobbyStatus::Disconnected,
            join: JoinState::Idle,
            attempts: join::Attempts::default(),
            games: Vec::new(),
            coop_games: Vec::new(),
            displayed: Vec::new(),
            selected: None,
            search,
            save_search: None,
            preferences: Default::default(),
            layout: CustomGameView::default(),
            list: ListState::new(0, ListAlignment::Top, px(160.0)),
            row_ids: Vec::new(),
            columns: 1,
            preferred_columns: 0,
            maps: MapIndex::default(),
            art: PreviewCache::default(),
            mod_ranks: HashMap::new(),
            name_colors: Default::default(),
            colored_names: false,
            friends: HashSet::new(),
            foes: HashSet::new(),
            list_width: 0.,
            detail_drag: None,
            detail_drag_width: None,
            column_drag: None,
            column_resizing: None,
            column_origin: px(0.),
            quick_filters: false,
            expanded_mods: None,
            own_name: String::new(),
            own_profile: None,
            host_prefill: None,
            host_filters: None,
            pending_host_map: None,
            tab_visible: true,
            dirty_slices: std::collections::BTreeSet::new(),
            matchmaker: None,
            coop: None,
            galactic_war: None,
            _subscriptions: [search_subscription, core_subscription],
        };
        for command in [MapsCommand::LoadInstalled, MapsCommand::LoadVault] {
            view.send(command, cx);
        }
        for command in [ModsCommand::LoadInstalled, ModsCommand::LoadVault] {
            view.send(command, cx);
        }
        view.refresh(&StateChanged([Slice::All].into()), window, cx);
        view
    }

    fn sync_child_visibility(&self, cx: &mut Context<Self>) {
        if let Some(matchmaker) = &self.matchmaker {
            let visible = self.tab_visible && self.mode == PlayMode::Matchmaking;
            matchmaker.update(cx, |view, cx| view.set_visible(visible, cx));
        }
        if let Some(coop) = &self.coop {
            let visible = self.tab_visible && self.mode == PlayMode::Coop;
            coop.update(cx, |view, cx| view.set_visible(visible, cx));
        }
        if let Some(galactic_war) = &self.galactic_war {
            let visible = self.tab_visible && self.mode == PlayMode::GalacticWar;
            galactic_war.update(cx, |view, cx| view.set_visible(visible, cx));
        }
    }

    fn refresh(&mut self, event: &StateChanged, window: &mut Window, cx: &mut Context<Self>) {
        let nav = event.touches(Slice::Nav);
        let mut lobby = event.touches(Slice::Lobby);
        let mut maps = event.touches(Slice::Maps);
        let mut mods = event.touches(Slice::Mods);
        let mut social = event.touches(Slice::Social);
        let mut auth = event.touches(Slice::Auth);
        let mut settings = event.touches(Slice::Settings);
        let mut galactic = event.touches(Slice::GalacticWar);
        let mut preview = event.touches(Slice::MapGenerator) || event.touches(Slice::Install);
        if !(nav || lobby || maps || mods || social || auth || settings || galactic || preview) {
            return;
        }

        let was_visible = self.tab_visible;
        if nav {
            self.tab_visible = self
                .core
                .read(cx)
                .read(|state| state.nav.active_tab == faf_domain::state::Tab::Play);
        }

        if !self.tab_visible {
            for slice in [
                Slice::Lobby,
                Slice::Maps,
                Slice::Mods,
                Slice::Social,
                Slice::Auth,
                Slice::Settings,
                Slice::GalacticWar,
                Slice::MapGenerator,
                Slice::Install,
            ] {
                if event.touches(slice) {
                    self.dirty_slices.insert(slice);
                }
            }
            if was_visible {
                self.sync_child_visibility(cx);
            }
            // Keep lightweight join-state transitions working even when off-tab.
            if lobby {
                let previous_join = self.join.clone();
                let next_join = self.core.read(cx).read(|state| {
                    self.mode = state.lobby.play_mode;
                    self.status = state.lobby.status;
                    state.lobby.join.clone()
                });
                if previous_join != next_join {
                    self.join = next_join;
                    if let JoinState::Failed { id, .. } = self.join {
                        self.selected = Some(id);
                    }
                    self.show_join_change(&previous_join, window, cx);
                }
            }
            return;
        }

        // Flush slices deferred while the Play tab was hidden.
        let became_visible = !was_visible && self.tab_visible;
        if became_visible && !self.dirty_slices.is_empty() {
            lobby |= self.dirty_slices.contains(&Slice::Lobby);
            maps |= self.dirty_slices.contains(&Slice::Maps);
            mods |= self.dirty_slices.contains(&Slice::Mods);
            social |= self.dirty_slices.contains(&Slice::Social);
            auth |= self.dirty_slices.contains(&Slice::Auth);
            settings |= self.dirty_slices.contains(&Slice::Settings);
            galactic |= self.dirty_slices.contains(&Slice::GalacticWar);
            preview |= self.dirty_slices.contains(&Slice::MapGenerator)
                || self.dirty_slices.contains(&Slice::Install);
            self.dirty_slices.clear();
        }
        if !(became_visible
            || lobby
            || maps
            || mods
            || social
            || auth
            || settings
            || galactic
            || preview)
        {
            return;
        }

        let was_custom = self.mode == PlayMode::Custom;
        let mut custom_changed = false;
        let previous_join = self.join.clone();
        let old_prefill = self.host_prefill.clone();
        self.core.read(cx).read(|state| {
            if lobby {
                self.mode = state.lobby.play_mode;
                self.status = state.lobby.status;
                self.join = state.lobby.join.clone();
                self.host_prefill = state.lobby.host_prefill.clone();
                // Most lobby broadcasts only change presences or queues.
                // Keep both lists current for joins, including in other modes.
                let mut custom = 0;
                let mut coop = 0;
                for game in &state.lobby.games {
                    if browser::matchmaker_game(game) {
                        continue;
                    }
                    if browser::coop_game(game) {
                        sync_game(&mut self.coop_games, coop, game);
                        coop += 1;
                    } else {
                        custom_changed |= sync_game(&mut self.games, custom, game);
                        custom += 1;
                    }
                }
                custom_changed |= custom != self.games.len();
                self.games.truncate(custom);
                self.coop_games.truncate(coop);
                self.counts[0] = self.games.len();
                self.counts[2] = self.coop_games.len();
                self.counts[1] = state
                    .lobby
                    .matchmaker_queues
                    .iter()
                    .map(|queue| queue.num_players.max(0) as usize)
                    .sum();
            }
            if maps {
                self.maps.refresh(&state.maps.vault);
            }
            if mods {
                self.mod_ranks = state
                    .mods
                    .vault
                    .iter()
                    .map(|entry| (entry.uid.to_ascii_lowercase(), entry.ranked))
                    .collect();
            }
            if social || auth {
                self.friends = state
                    .social
                    .friends
                    .iter()
                    .map(|name| name.to_lowercase())
                    .collect();
                self.foes = state
                    .social
                    .foes
                    .iter()
                    .map(|name| name.to_lowercase())
                    .collect();
                self.own_name = state
                    .auth
                    .player
                    .as_ref()
                    .map(|p| p.name.clone())
                    .unwrap_or_default();
                self.own_profile = state
                    .auth
                    .player
                    .as_ref()
                    .and_then(|player| {
                        state
                            .social
                            .players
                            .iter()
                            .find(|profile| profile.id == player.id)
                    })
                    .cloned();
            }
            if settings {
                if self.layout != state.settings.browsing.custom_games_view {
                    self.list.remeasure();
                }
                let prefs = &state.settings.browsing.custom_games_browser;
                if self.preferences.column_widths != prefs.column_widths
                    || self
                        .column_drag
                        .is_some_and(|widths| widths.as_slice() == prefs.column_widths)
                {
                    self.column_drag = None;
                }
                self.preferences = state.settings.browsing.custom_games_browser.clone();
                self.layout = state.settings.browsing.custom_games_view;
                self.preferred_columns = state.settings.appearance.game_tile_columns;
                self.name_colors = state.settings.chat.name_colors.clone();
                self.colored_names = state.settings.chat.colored_names;
            }
            if galactic {
                self.counts[3] = state.galactic_war.statistics.as_ref().map_or(0, |stats| {
                    stats
                        .factions
                        .iter()
                        .map(|faction| faction.num_online_avatars as usize)
                        .sum()
                });
            }
        });
        if lobby && previous_join != self.join {
            if let JoinState::Failed { id, .. } = self.join {
                self.selected = Some(id);
            }
            self.show_join_change(&previous_join, window, cx);
        }
        self.sync_child_visibility(cx);
        if self.status == LobbyStatus::Connected {
            if self.mode == PlayMode::Custom {
                if let Some(folder) = self.pending_host_map.take() {
                    cx.defer_in(window, move |this, window, cx| {
                        this.open_host(Some(folder), window, cx);
                    });
                } else if self.host_prefill.is_some() && old_prefill != self.host_prefill {
                    // The shell may be creating this view in the same dispatch.
                    cx.defer_in(window, |this, window, cx| {
                        this.open_host(None, window, cx);
                    });
                }
            } else if self.mode == PlayMode::Coop
                && self.host_prefill.is_some()
                && old_prefill != self.host_prefill
            {
                let title = self.host_prefill.clone();
                cx.defer_in(window, move |this, window, cx| {
                    // Created here if Co-op has not been drawn yet, so the
                    // request is not lost.
                    let coop = this.coop_view(window, cx);
                    coop.update(cx, |view, cx| view.open_host(None, title, window, cx));
                });
            }
        }
        if self.mode == PlayMode::Custom
            && (!was_custom
                || became_visible
                || custom_changed
                || maps
                || mods
                || settings
                || social
                || auth)
        {
            self.filter(cx);
        }
        cx.notify();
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

    fn persist_search(&self, cx: &App) {
        let value = self.search.read(cx).value();
        let encoded = serde_json::Value::from(value.as_ref()).to_string();
        self.send(SettingsCommand::remember_filter(SEARCH_KEY, encoded), cx);
    }

    pub(super) fn host_on_map(
        &mut self,
        folder_name: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.mode == PlayMode::Custom {
            self.open_host(Some(folder_name), window, cx);
        } else {
            self.pending_host_map = Some(folder_name);
            self.send(
                LobbyCommand::SetPlayMode {
                    mode: PlayMode::Custom,
                },
                cx,
            );
        }
    }

    /// The Co-op view, created on first use.
    fn coop_view(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Entity<coop::CoopView> {
        if let Some(view) = &self.coop {
            return view.clone();
        }
        let core = self.core.clone();
        let play = cx.weak_entity();
        let search = self.search.clone();
        let view = cx.new(|cx| coop::CoopView::new(core, play, search, window, cx));
        self.coop = Some(view.clone());
        view
    }

    fn game(&self, id: i32) -> Option<&Game> {
        self.games
            .iter()
            .chain(&self.coop_games)
            .find(|game| game.id == id)
    }

    fn join_block(&self, game: &Game) -> Option<&'static str> {
        preview::join_block(game, &self.join, &self.own_name, self.own_profile.as_ref())
    }

    fn mode_tabs(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = tokens(cx).clone();
        div()
            .id("play-modes")
            .role(Role::TabList)
            .aria_label(t("lobby.mode.aria"))
            .flex()
            .flex_wrap()
            .gap(px(4.))
            .border_b_1()
            .border_color(colors.border)
            .children(MODES.iter().enumerate().map(|(index, &(mode, key))| {
                let active = self.mode == mode;
                let label = t(key);
                let mut focus = self.mode_focus[index].clone();
                focus = focus.tab_stop(active);
                let next_focus = self.mode_focus.clone();
                let count = self.counts[index].to_string();
                let core = self.core.clone();
                div()
                    .id(("play-mode", index))
                    .role(Role::Tab)
                    .aria_label(format!("{label} ({count})"))
                    .aria_selected(active)
                    .track_focus(&focus)
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .px(px(14.))
                    .h(px(42.))
                    .mb(px(-1.))
                    .text_size(px(13.))
                    .font_weight(FontWeight(550.))
                    .border_b_2()
                    .border_color(if active {
                        colors.text
                    } else {
                        colors.text.opacity(0.)
                    })
                    .text_color(if active { colors.text } else { colors.muted })
                    .hover(|style| style.text_color(colors.text))
                    .focus_visible(|style| {
                        style.bg(colors.surface_hover).border_color(colors.accent)
                    })
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.send(LobbyCommand::SetPlayMode { mode }, cx)
                    }))
                    .on_a11y_action(AccessibleAction::Click, move |_, _, cx| {
                        core.read(cx).dispatch(LobbyCommand::SetPlayMode { mode });
                    })
                    .on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                        if event.keystroke.modifiers.modified() {
                            return;
                        }
                        let next = match event.keystroke.key.as_str() {
                            "left" => (index + MODES.len() - 1) % MODES.len(),
                            "right" => (index + 1) % MODES.len(),
                            "home" => 0,
                            "end" => MODES.len() - 1,
                            "enter" | "space" => index,
                            _ => return,
                        };
                        next_focus[next].focus(window, cx);
                        this.send(
                            LobbyCommand::SetPlayMode {
                                mode: MODES[next].0,
                            },
                            cx,
                        );
                        cx.stop_propagation();
                    }))
                    .child(label)
                    .child(
                        div()
                            .min_w(px(20.))
                            .h(px(18.))
                            .px(px(5.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .bg(colors.surface_raised)
                            .rounded(colors.radius("sm") - px(2.))
                            .text_size(px(11.))
                            .text_color(colors.muted)
                            .child(count),
                    )
            }))
    }
}

impl Render for PlayView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let panel = match self.mode {
            PlayMode::Custom => self.browser(window, cx).into_any_element(),
            PlayMode::Matchmaking => {
                let view = self.matchmaker.get_or_insert_with(|| {
                    let core = self.core.clone();
                    let play = cx.weak_entity();
                    cx.new(|cx| matchmaker::MatchmakerView::new(core, play, window, cx))
                });
                view.clone().into_any_element()
            }
            PlayMode::Coop => self.coop_view(window, cx).into_any_element(),
            PlayMode::GalacticWar => {
                let view = self.galactic_war.get_or_insert_with(|| {
                    let core = self.core.clone();
                    cx.new(|cx| galactic_war::GalacticWarView::new(core, window, cx))
                });
                view.clone().into_any_element()
            }
        };
        div()
            .id("play")
            .size_full()
            .min_h_0()
            .min_w_0()
            .overflow_hidden()
            .pt(crate::theme::page_padding(cx))
            .px(crate::theme::page_padding(cx))
            .pb(px(18.))
            .flex()
            .flex_col()
            .gap(px(14.))
            .text_size(px(13.))
            .child(self.mode_tabs(cx))
            .child(
                div()
                    .id("play-panel")
                    .role(Role::TabPanel)
                    .aria_label(t(MODES
                        .iter()
                        .find(|(mode, _)| *mode == self.mode)
                        .unwrap()
                        .1))
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .child(panel),
            )
    }
}

fn player_color_for_panel(mut color: Hsla, colors: &Tokens) -> Hsla {
    if colors.is_dark() {
        return color;
    }

    // Chat colors can be configured for a dark surface. On light Play
    // panels, keep their hue and saturation, lowering lightness for contrast.
    let background = [colors.surface, colors.surface_hover, colors.surface_raised]
        .into_iter()
        .map(luminance)
        .fold(1., f32::min);
    let limit = (background + 0.05) / 4.5 - 0.05;
    if luminance(color) <= limit {
        return color;
    }
    let mut low = 0.;
    let mut high = color.l;
    for _ in 0..8 {
        color.l = (low + high) / 2.;
        if luminance(color) <= limit {
            low = color.l;
        } else {
            high = color.l;
        }
    }
    color.l = low;
    color
}

fn luminance(color: Hsla) -> f32 {
    let rgb = color.to_rgb();
    let linear = |channel: f32| {
        if channel <= 0.04045 {
            channel / 12.92
        } else {
            ((channel + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * linear(rgb.r) + 0.7152 * linear(rgb.g) + 0.0722 * linear(rgb.b)
}

fn quick_filters_button(id: &'static str, expanded: bool, active: usize) -> Button {
    let label = t("lobby.toolbar.quickFilters");
    let label = if active > 0 {
        format!("{label} ({active})")
    } else {
        label
    };
    let chevron = if expanded {
        "chevronDown"
    } else {
        "chevronRight"
    };
    crate::controls::button(id)
        .h(px(34.))
        .icon(crate::theme::icon(chevron).size(px(14.)))
        .label(label)
        .aria_expanded(expanded)
}

fn quick_filters_row(checks: Vec<AnyElement>) -> Div {
    div()
        .w_full()
        .flex()
        .flex_wrap()
        .items_center()
        .gap_x(px(12.))
        .gap_y(px(4.))
        .children(checks)
}

fn actions(gap: Pixels, cancel: Button, confirm: Button) -> Div {
    div()
        .flex()
        .flex_wrap()
        .justify_end()
        .gap(gap)
        .child(cancel)
        .child(confirm)
}

fn split_handle(id: &'static str, key: &str, width: f32, cx: &App) -> Stateful<Div> {
    let colors = tokens(cx);
    let name = t(key);
    div()
        .id(id)
        .role(Role::Splitter)
        .aria_label(name.clone())
        .aria_numeric_value(f64::from(width))
        .tab_index(0)
        .w(colors.space(3))
        .h_full()
        .flex_none()
        .cursor_col_resize()
        .flex()
        .items_center()
        .justify_center()
        .hover(|style| style.bg(colors.surface_hover))
        .focus_visible(|style| style.bg(colors.accent.opacity(0.25)))
        .tooltip(move |window, cx| {
            gpui_kit::component::tooltip::Tooltip::new(name.clone()).build(window, cx)
        })
        .child(div().w(px(1.)).h_full().bg(colors.border))
}

fn split_nudge(key: &str) -> Option<f32> {
    match key {
        "left" | "up" => Some(-16.),
        "right" | "down" => Some(16.),
        _ => None,
    }
}

fn button(id: impl Into<ElementId>, key: &str) -> Button {
    crate::controls::button(id).h(px(32.)).label(t(key))
}

fn new_input(window: &mut Window, cx: &mut App, key: &str, value: String) -> Entity<InputState> {
    cx.new(|cx| {
        InputState::new(window, cx)
            .placeholder(t(key))
            .default_value(value)
    })
}

fn input(state: &Entity<InputState>, key: &str) -> Input {
    Input::new(state)
        .small()
        .min_h(px(32.))
        .text_size(crate::text_scale::body())
        .aria_label(t(key))
}
