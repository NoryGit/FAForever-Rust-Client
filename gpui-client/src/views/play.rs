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
pub(crate) use maps::trim_local_previews;
mod matchmaker;
pub(crate) mod preview;

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use crate::controls::Button;
use faf_domain::state::lobby::rating_for_game;
use faf_domain::state::settings::{BrowsingPreferencesPatch, CustomGameBrowserPreferencesPatch};
use faf_domain::state::*;
use gpui_kit::component::button::ButtonVariants;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{Disableable, Selectable, Sizable};
use gpui_kit::prelude::*;
use gpui_kit::*;

use crate::core::{Core, HeldChanges, Slice, StateChanged};
use crate::i18n::{t, t_args};
use crate::tab_keys::tab_key_target;
use crate::theme::{luminance, tokens, Tokens};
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

/// Whether the custom games have to be filtered now. A change that arrives in
/// another mode is remembered: the mode can also switch while the tab is
/// hidden, so the switch itself is not always seen when the list returns.
fn filter_due(stale: &mut bool, changed: bool, custom_mode: bool) -> bool {
    *stale |= changed;
    custom_mode && std::mem::take(stale)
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
    /// Indices into `games`, only valid while `displayed_stale` is off.
    displayed: Vec<usize>,
    /// Something the list is filtered from changed since `displayed` was built.
    displayed_stale: bool,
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
    /// The empty panel was asked for from the toolbar, so it stays where it
    /// would otherwise step aside for the list.
    empty_detail_kept: bool,
    /// Whether the panel is off screen, folded or stepped aside.
    detail_away: bool,
    /// Open while a game's own menu is, so its lineup does not cover it.
    game_menu: Option<Subscription>,
    hover_cards: browser::HoverCards,
    /// Holds a stepped-aside panel back for the double-click interval after a
    /// pick, so the second click still lands on the row.
    detail_reveal: Option<Task<()>>,
    column_drag: Option<[u32; columns::COUNT]>,
    column_resizing: Option<[u32; columns::COUNT]>,
    column_origin: Pixels,
    open_slots_only: bool,
    within_rating_only: bool,
    friends_only: bool,
    featured_mod: Option<String>,
    expanded_mods: Option<i32>,
    own_name: String,
    name_colors: faf_domain::state::settings::ChatNameColors,
    colored_names: bool,
    own_profile: Option<PlayerProfile>,
    host_prefill: Option<String>,
    host_filters: Option<host::HostFilters>,
    pending_host_map: Option<String>,
    tab_visible: bool,
    /// Off-tab updates mutated `mode`, `status`, or `join` without redrawing;
    /// force a repaint once the tab becomes visible again.
    dirty_while_hidden: bool,
    detail_fingerprint: u64,
    held: HeldChanges,
    matchmaker: Option<Entity<matchmaker::MatchmakerView>>,
    coop: Option<Entity<coop::CoopView>>,
    galactic_war: Option<Entity<galactic_war::GalacticWarView>>,
    /// Redraws the custom games once a minute so the lobby ages move on in a
    /// list nothing else changes, as the web's once-a-minute clock does.
    _clock: Task<()>,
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
            displayed_stale: true,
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
            empty_detail_kept: false,
            detail_away: false,
            game_menu: None,
            hover_cards: Default::default(),
            detail_reveal: None,
            column_drag: None,
            column_resizing: None,
            column_origin: px(0.),
            open_slots_only: false,
            within_rating_only: false,
            friends_only: false,
            featured_mod: None,
            expanded_mods: None,
            own_name: String::new(),
            own_profile: None,
            host_prefill: None,
            host_filters: None,
            pending_host_map: None,
            tab_visible: true,
            dirty_while_hidden: false,
            detail_fingerprint: 0,
            held: HeldChanges::default(),
            matchmaker: None,
            coop: None,
            galactic_war: None,
            _clock: cx.spawn(async move |this, cx| loop {
                cx.background_executor()
                    .timer(Duration::from_secs(60))
                    .await;
                let alive = this.update(cx, |this, cx| {
                    if this.tab_visible && this.mode == PlayMode::Custom {
                        cx.notify();
                    }
                });
                if alive.is_err() {
                    break;
                }
            }),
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
            self.dismiss_hover_card(cx);
            self.held.hold(event);
            if was_visible {
                self.sync_child_visibility(cx);
            }
            // Keep lightweight join-state transitions working even when off-tab.
            if lobby {
                let join_changed = self.core.read(cx).read(|state| {
                    if self.mode != state.lobby.play_mode {
                        self.mode = state.lobby.play_mode;
                        self.dirty_while_hidden = true;
                    }
                    if self.status != state.lobby.status {
                        self.status = state.lobby.status;
                        self.dirty_while_hidden = true;
                    }
                    (self.join != state.lobby.join).then(|| state.lobby.join.clone())
                });
                if let Some(next_join) = join_changed {
                    let previous_join = std::mem::replace(&mut self.join, next_join);
                    self.dirty_while_hidden = true;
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
        if let Some(held) = became_visible.then(|| self.held.take()).flatten() {
            lobby |= held.touches(Slice::Lobby);
            maps |= held.touches(Slice::Maps);
            mods |= held.touches(Slice::Mods);
            social |= held.touches(Slice::Social);
            auth |= held.touches(Slice::Auth);
            settings |= held.touches(Slice::Settings);
            galactic |= held.touches(Slice::GalacticWar);
            preview |= held.touches(Slice::MapGenerator) || held.touches(Slice::Install);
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

        let mut custom_changed = false;
        let mut maps_changed = false;
        let mut mods_changed = false;
        let mut social_changed = false;
        let mut settings_changed = false;
        let mut ui_changed = preview || std::mem::take(&mut self.dirty_while_hidden);
        let previous_join = self.join.clone();
        let old_prefill = self.host_prefill.clone();
        self.core.read(cx).read(|state| {
            if lobby {
                if self.mode != state.lobby.play_mode {
                    self.mode = state.lobby.play_mode;
                    ui_changed = true;
                }
                if self.status != state.lobby.status {
                    self.status = state.lobby.status;
                    ui_changed = true;
                }
                if self.join != state.lobby.join {
                    self.join = state.lobby.join.clone();
                    ui_changed = true;
                }
                if self.host_prefill != state.lobby.host_prefill {
                    self.host_prefill = state.lobby.host_prefill.clone();
                    ui_changed = true;
                }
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
                let next_counts = [
                    self.games.len(),
                    state
                        .lobby
                        .matchmaker_queues
                        .iter()
                        .map(|queue| queue.num_players.max(0) as usize)
                        .sum(),
                    self.coop_games.len(),
                ];
                if self.counts[..3] != next_counts {
                    self.counts[..3].copy_from_slice(&next_counts);
                    ui_changed = true;
                }
            }
            if maps {
                maps_changed = self.maps.refresh(&state.maps.vault);
                ui_changed |= maps_changed;
            }
            if mods {
                let next_ranks: HashMap<String, bool> = state
                    .mods
                    .vault
                    .iter()
                    .map(|entry| (entry.uid.to_ascii_lowercase(), entry.ranked))
                    .collect();
                if self.mod_ranks != next_ranks {
                    self.mod_ranks = next_ranks;
                    mods_changed = true;
                    ui_changed = true;
                }
            }
            if social || auth {
                let friends_changed = self.friends.len() != state.social.friends.len()
                    || state
                        .social
                        .friends
                        .iter()
                        .any(|name| !self.friends.contains(&name.to_lowercase()));
                if friends_changed {
                    self.friends = state
                        .social
                        .friends
                        .iter()
                        .map(|name| name.to_lowercase())
                        .collect();
                    social_changed = true;
                }
                let foes_changed = self.foes.len() != state.social.foes.len()
                    || state
                        .social
                        .foes
                        .iter()
                        .any(|name| !self.foes.contains(&name.to_lowercase()));
                if foes_changed {
                    self.foes = state
                        .social
                        .foes
                        .iter()
                        .map(|name| name.to_lowercase())
                        .collect();
                    social_changed = true;
                }
                let next_own_name = state
                    .auth
                    .player
                    .as_ref()
                    .map(|p| p.name.as_str())
                    .unwrap_or_default();
                if self.own_name != next_own_name {
                    self.own_name = next_own_name.to_owned();
                    social_changed = true;
                }
                let next_profile = state.auth.player.as_ref().and_then(|player| {
                    self.core
                        .read(cx)
                        .directory
                        .player(&state.social.players, player.id)
                });
                if self.own_profile.as_ref() != next_profile {
                    self.own_profile = next_profile.cloned();
                    social_changed = true;
                }
                ui_changed |= social_changed;
            }
            if settings {
                if self.layout != state.settings.browsing.custom_games_view {
                    self.list.remeasure();
                    settings_changed = true;
                }
                let prefs = &state.settings.browsing.custom_games_browser;
                if self.preferences.column_widths != prefs.column_widths
                    || self
                        .column_drag
                        .is_some_and(|widths| widths.as_slice() == prefs.column_widths)
                {
                    self.column_drag = None;
                }
                if self.preferences != *prefs
                    || self.layout != state.settings.browsing.custom_games_view
                    || self.preferred_columns != state.settings.appearance.game_tile_columns
                    || self.name_colors != state.settings.chat.name_colors
                    || self.colored_names != state.settings.chat.colored_names
                {
                    self.preferences = state.settings.browsing.custom_games_browser.clone();
                    self.layout = state.settings.browsing.custom_games_view;
                    self.preferred_columns = state.settings.appearance.game_tile_columns;
                    self.name_colors = state.settings.chat.name_colors.clone();
                    self.colored_names = state.settings.chat.colored_names;
                    settings_changed = true;
                }
                ui_changed |= settings_changed;
            }
            if galactic {
                let next_galactic = state.galactic_war.statistics.as_ref().map_or(0, |stats| {
                    stats
                        .factions
                        .iter()
                        .map(|faction| faction.num_online_avatars as usize)
                        .sum()
                });
                if self.counts[3] != next_galactic {
                    self.counts[3] = next_galactic;
                    ui_changed = true;
                }
            }
            // The detail panel reads live player profiles (ratings/flags) and
            // player notes for the selected game's roster directly from state.
            if (social || settings) && self.mode == PlayMode::Custom {
                if let Some(game) = self
                    .selected
                    .and_then(|id| self.games.iter().find(|game| game.id == id))
                {
                    use std::hash::{DefaultHasher, Hash, Hasher};
                    let mut hasher = DefaultHasher::new();
                    game.id.hash(&mut hasher);
                    for name in std::iter::once(&game.host).chain(game.teams.values().flatten()) {
                        if let Some(profile) = state.social.player(name) {
                            profile.id.hash(&mut hasher);
                            profile.country.hash(&mut hasher);
                            profile.clan.hash(&mut hasher);
                            profile.avatar_url.hash(&mut hasher);
                            profile.global_rating.hash(&mut hasher);
                            for rating in &profile.ratings {
                                rating.leaderboard.hash(&mut hasher);
                                rating.rating.hash(&mut hasher);
                                rating.games_played.hash(&mut hasher);
                            }
                            state
                                .settings
                                .social
                                .note_for(profile.id)
                                .map(|entry| entry.note.as_str())
                                .hash(&mut hasher);
                        }
                    }
                    let next_fp = hasher.finish();
                    if self.detail_fingerprint != next_fp {
                        self.detail_fingerprint = next_fp;
                        ui_changed = true;
                    }
                }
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
        let list_changed = custom_changed
            || maps_changed
            || mods_changed
            || settings_changed
            || social_changed
            || auth;
        if filter_due(
            &mut self.displayed_stale,
            list_changed,
            self.mode == PlayMode::Custom,
        ) {
            self.filter(cx);
            ui_changed = true;
        }
        if ui_changed || custom_changed {
            cx.notify();
        }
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
                        let Some(next) = tab_key_target(event, index, MODES.len()) else {
                            return;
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
        if self.mode != PlayMode::Custom {
            self.dismiss_hover_card(cx);
        }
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
        // Keep the full resize target, but only paint the centered grip.
        .py(px(10.))
        .opacity(0.)
        .hover(|style| style.opacity(1.))
        .active(|style| style.opacity(1.))
        .focus_visible(|style| style.opacity(1.))
        .child(
            div()
                .w(px(2.))
                .h_full()
                .rounded_full()
                .bg(colors.border_strong),
        )
        .tooltip(move |window, cx| {
            gpui_kit::component::tooltip::Tooltip::new(name.clone()).build(window, cx)
        })
}

fn split_nudge(key: &str) -> Option<f32> {
    match key {
        "left" | "up" => Some(-16.),
        "right" | "down" => Some(16.),
        _ => None,
    }
}

/// A ground for a button that lies on a picture. Buttons are see-through, and
/// disabled ones faded, so that only their text would stand on the map.
fn on_picture(action: impl IntoElement, colors: &Tokens) -> Div {
    div()
        .bg(colors.bg)
        .rounded(colors.radius("md"))
        .child(action)
}

fn button(id: impl Into<ElementId>, key: &'static str) -> Button {
    crate::controls::button(id)
        .h(px(32.))
        .px(px(12.))
        .label(crate::i18n::label(key))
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

#[cfg(test)]
mod tests {
    use super::filter_due;
    use std::prelude::rust_2021::test;

    #[test]
    fn a_change_missed_in_another_mode_is_filtered_on_return() {
        let mut stale = false;
        // The games change while Co-op is on screen.
        assert!(!filter_due(&mut stale, true, false));
        // The mode became Custom while the tab was hidden: nothing else is new.
        assert!(filter_due(&mut stale, false, true));
        // Coming back again without a change filters nothing.
        assert!(!filter_due(&mut stale, false, true));
        assert!(filter_due(&mut stale, true, true));
    }
}
