//! Native replay vault, local library and live games.

pub(in crate::views) mod analysis;
mod columns;
mod detail;
mod filters;
mod friend;
mod live;
mod roster;
mod rows;
mod saved;
mod search;
pub(crate) mod slider;
mod slots;
pub(crate) mod starting;
mod tags;
mod validity;
mod watched;

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use faf_domain::protocol::map_generator::{is_generated_map, GENERATED_MAP_PREFIX};
use faf_domain::state::settings::{BrowsingPreferencesPatch, CustomGameView};
use faf_domain::state::*;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{Disableable, Selectable, Sizable, WindowExt};
use gpui_kit::prelude::*;
use gpui_kit::*;

use crate::core::{Core, HeldChanges, Slice, StateChanged};
use crate::i18n::{t, t_args};
use crate::theme::tokens;
use crate::views::{
    maps::vault,
    play::maps::{MapIndex, PreviewCache},
};

const SOURCES: [(ReplaysSection, &str); 3] = [
    (ReplaysSection::Live, "replays.source.live"),
    (ReplaysSection::Online, "replays.source.online"),
    (ReplaysSection::Local, "replays.source.local"),
];
const LOCAL_PAGE: usize = 100;
const LOCAL_BATCH: u32 = 360;

pub struct ReplaysView {
    core: Entity<Core>,
    source: ReplaysSection,
    active: bool,
    held: HeldChanges,
    offline: bool,
    /// The results bar's "Game result" switch, for the online results.
    show_results: bool,
    online_form: search::Form,
    online_query: ReplayQuery,
    online_request: Option<ReplayQuery>,
    online_started: bool,
    local_form: search::Form,
    local_filters: search::LocalFilters,
    local_page: usize,
    local_matches: Vec<usize>,
    local_watched: Vec<usize>,
    local_limit: u32,
    local_game_running: bool,
    local_rescan: Option<Task<()>>,
    live: live::Live,
    watched: Entity<watched::Watched>,
    local_watched_only: bool,
    local_watched_count: usize,
    displayed: Vec<usize>,
    local_by_uid: HashMap<i32, usize>,
    total: usize,
    matching: usize,
    grid: vault::Grid,
    grid_columns: Option<usize>,
    /// A rewind asked for before the rows it is for reached the list, applied
    /// again once they have.
    rewind_pending: std::cell::Cell<bool>,
    page_scroll: ScrollHandle,
    pager_jump: Entity<InputState>,
    columns: columns::Columns,
    row_click: Option<Task<()>>,
    maps: MapIndex,
    art: PreviewCache,
    layout: CustomGameView,
    asked_maps: HashSet<i32>,
    _subscriptions: [Subscription; 4],
}

impl ReplaysView {
    pub fn new(core: Entity<Core>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let online_form = search::Form::new(ReplaysSection::Online, window, cx);
        let local_form = search::Form::new(ReplaysSection::Local, window, cx);
        let live = live::Live::new(&core, window, cx);
        let live_subscription = cx.subscribe_in(&live.search, window, |this, _, event, _, cx| {
            if matches!(event, InputEvent::Change) {
                this.live_filter_changed(cx);
            }
        });
        let state_subscription = cx.subscribe_in(&core, window, |this, _, event, window, cx| {
            this.refresh(event, window, cx);
        });
        let watched = cx.new(|_| watched::Watched::load());
        let watched_subscription = cx.observe(&watched, |view, _, cx| {
            if view.source == ReplaysSection::Local {
                view.core
                    .read(cx)
                    .read(|state| view.refresh_watched(&state.replays.local, cx));
                view.maybe_read_local_headers(cx);
            }
            cx.notify();
        });
        let pager_jump = vault::pager_input(window, cx);
        let jump_subscription =
            cx.subscribe_in(&pager_jump, window, |this, input, event, window, cx| {
                if matches!(event, InputEvent::PressEnter { .. })
                    && input.update(cx, |state, cx| {
                        state.marked_text_range(window, cx).is_none()
                    })
                {
                    let total = match this.source {
                        ReplaysSection::Local => {
                            Some(this.matching.div_ceil(LOCAL_PAGE).max(1) as u32)
                        }
                        ReplaysSection::Online => this.core.read(cx).read(|state| {
                            state
                                .replays
                                .vault_total_pages
                                .and_then(|p| u32::try_from(p).ok())
                                .filter(|&p| p > 0)
                        }),
                        ReplaysSection::Live => None,
                    };
                    let raw = input.read(cx).value().to_string();
                    if let Some(target) = vault::parse_jump_page(&raw, total) {
                        this.change_page(target, cx);
                    }
                    input.update(cx, |state, cx| state.set_value("", window, cx));
                }
            });
        let mut view = Self {
            core,
            source: ReplaysSection::Online,
            active: false,
            held: HeldChanges::default(),
            offline: false,
            show_results: false,
            online_form,
            online_query: ReplayQuery::default(),
            online_request: None,
            online_started: false,
            local_form,
            local_filters: search::LocalFilters::default(),
            local_page: 0,
            local_matches: Vec::new(),
            local_watched: Vec::new(),
            local_limit: LOCAL_BATCH,
            local_game_running: false,
            local_rescan: None,
            live,
            watched,
            local_watched_only: false,
            local_watched_count: 0,
            displayed: Vec::new(),
            local_by_uid: HashMap::new(),
            total: 0,
            matching: 0,
            grid: vault::Grid::default(),
            grid_columns: None,
            rewind_pending: std::cell::Cell::new(false),
            page_scroll: ScrollHandle::new(),
            pager_jump,
            columns: columns::Columns::default(),
            row_click: None,
            maps: MapIndex::default(),
            art: PreviewCache::default(),
            layout: CustomGameView::Tiles,
            asked_maps: HashSet::new(),
            _subscriptions: [
                live_subscription,
                state_subscription,
                watched_subscription,
                jump_subscription,
            ],
        };
        view.refresh(&StateChanged([Slice::All].into()), window, cx);
        if !view.offline {
            view.send(MapsCommand::LoadVault, cx);
            view.send(CoopCommand::LoadCatalog, cx);
            view.send(ReplayCommand::LoadFeaturedMods, cx);
            view.send(LeaderboardCommand::LoadCatalog, cx);
        }
        view
    }

    fn refresh(&mut self, event: &StateChanged, window: &mut Window, cx: &mut Context<Self>) {
        let nav = event.touches(Slice::Nav) || event.touches(Slice::Auth);
        let mut replays = event.touches(Slice::Replays);
        let mut maps = event.touches(Slice::Maps);
        let mut settings = event.touches(Slice::Settings);
        let mut lobby = event.touches(Slice::Lobby);
        let mut social = event.touches(Slice::Social);
        let mut mods = event.touches(Slice::Mods);
        let other_relevant = event.touches(Slice::Leaderboard)
            || event.touches(Slice::Install)
            || event.touches(Slice::Coop)
            || event.touches(Slice::MapGenerator);

        let was_active = self.active;
        if !nav && !was_active {
            self.held.hold(event);
            return;
        }

        let next_active = if nav {
            self.core
                .read(cx)
                .read(|state| state.nav.active_tab == Tab::Replays)
        } else {
            was_active
        };

        if !next_active {
            self.held.hold(event);
            if was_active {
                self.active = false;
                self.row_click = None;
                self.local_game_running = false;
                self.local_rescan = None;
                self.live.set_active(false, &self.core, window, cx);
                cx.notify();
            }
            return;
        }

        let became_active = !was_active && next_active;
        let mut flushed_other = false;
        if let Some(held) = became_active.then(|| self.held.take()).flatten() {
            replays |= held.touches(Slice::Replays);
            maps |= held.touches(Slice::Maps);
            settings |= held.touches(Slice::Settings);
            lobby |= held.touches(Slice::Lobby);
            social |= held.touches(Slice::Social);
            mods |= held.touches(Slice::Mods);
            flushed_other = held.touches(Slice::Leaderboard)
                || held.touches(Slice::Install)
                || held.touches(Slice::Coop)
                || held.touches(Slice::MapGenerator);
        }

        let local_lobby = lobby && next_active && self.source == ReplaysSection::Local;
        let live = self.source == ReplaysSection::Live && (lobby || social || mods);
        let roster_flags_changed = social
            && self
                .core
                .read(cx)
                .read(|state| state.settings.appearance.replay_flags);
        if !(nav
            || became_active
            || replays
            || maps
            || settings
            || live
            || local_lobby
            || roster_flags_changed
            || other_relevant
            || flushed_other)
        {
            return;
        }
        let previous = self.source;
        let mut maps_changed = false;
        let (active, executed, game_running) = self.core.read(cx).read(|state| {
            if nav {
                self.offline = state.auth.mode == AuthMode::Offline;
                self.source = if self.offline {
                    ReplaysSection::Local
                } else {
                    state.nav.replays_section
                };
            }
            if maps {
                maps_changed = self.maps.refresh(&state.maps.vault);
            }
            if replays {
                self.local_by_uid.clear();
                for (ix, local) in state.replays.local.iter().enumerate() {
                    if let Some(uid) = local.uid {
                        self.local_by_uid.entry(uid).or_insert(ix);
                    }
                }
            }
            if self.source == ReplaysSection::Live && (nav || mods) {
                self.live.mod_ranks = state
                    .mods
                    .vault
                    .iter()
                    .map(|entry| (entry.uid.to_ascii_lowercase(), entry.ranked))
                    .collect();
            }
            self.layout = if self.source == ReplaysSection::Live {
                state.settings.browsing.live_replay_view
            } else {
                state.settings.browsing.replays_view
            };
            (
                next_active,
                (replays && state.replays.vault_query != self.online_query)
                    .then(|| state.replays.vault_query.clone()),
                matches!(
                    state.lobby.join,
                    JoinState::Launched { .. } | JoinState::InGame
                ),
            )
        });
        self.active = active;
        if previous != self.source || !active {
            self.row_click = None;
        }
        if nav {
            self.live.set_active(
                active && self.source == ReplaysSection::Live,
                &self.core,
                window,
                cx,
            );
        }
        if let Some(query) = executed {
            let mut prior_filters = self.online_query.clone();
            prior_filters.page = query.page;
            prior_filters.page_size = query.page_size;
            if prior_filters != query && self.online_request.as_ref() != Some(&query) {
                self.online_form.sync_online(&query, window, cx);
            }
            self.online_query = query;
            self.online_request = None;
            if self.source == ReplaysSection::Online {
                self.rewind();
            }
        }
        if active && (nav || replays) {
            match self.source {
                ReplaysSection::Local if nav && (!was_active || previous != self.source) => {
                    self.scan_local(cx)
                }
                ReplaysSection::Online if nav && !self.online_started => {
                    self.online_started = true;
                    // Navigation and a map/player search can arrive in the same
                    // dispatch. Give the already-executed search first claim.
                    cx.defer_in(window, |this, window, cx| this.start_online(window, cx));
                }
                ReplaysSection::Online if replays => self.resolve_online_maps(cx),
                _ => {}
            }
        }
        if active && self.source == ReplaysSection::Local {
            if game_running {
                self.local_rescan = None;
            } else if local_lobby && self.local_game_running {
                self.local_rescan = Some(cx.spawn(async |view, cx| {
                    cx.background_executor()
                        .timer(std::time::Duration::from_secs(2))
                        .await;
                    let _ = view.update(cx, |view, cx| view.scan_local(cx));
                }));
            }
            self.local_game_running = game_running;
        } else {
            self.local_game_running = false;
            self.local_rescan = None;
        }
        if previous != self.source {
            self.rewind();
        }
        let results_changed = previous != self.source
            || match self.source {
                ReplaysSection::Online => replays,
                ReplaysSection::Local => {
                    replays
                        || (maps_changed && self.local_filters.uses_map_names())
                        || (settings && self.local_filters.uses_notes())
                }
                ReplaysSection::Live => live || maps_changed,
            };
        if results_changed {
            self.rebuild(cx);
        } else if self.source == ReplaysSection::Local && (maps_changed || settings) {
            // Map labels and layout can change without affecting the sorted order.
            self.grid_columns = None;
        }
        if active && self.source == ReplaysSection::Local && replays {
            self.maybe_read_local_headers(cx);
        }
        if active || was_active {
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

    fn start_online(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.source != ReplaysSection::Online {
            self.online_started = false;
            return;
        }
        let initial = self.core.read(cx).read(|state| {
            if state.replays.vault_status != VaultStatus::Idle {
                return None;
            }
            let player = state
                .auth
                .player
                .as_ref()
                .map(|player| player.name.clone())
                .unwrap_or_else(|| state.settings.browsing.replay_vault_player.clone());
            let after = if player.is_empty() {
                String::new()
            } else {
                filters::near_date(365)
            };
            Some(ReplayQuery {
                player,
                after,
                ..ReplayQuery::default()
            })
        });
        if let Some(query) = initial {
            self.online_form.sync_online(&query, window, cx);
            self.search_online(query, cx);
        } else {
            self.resolve_online_maps(cx);
        }
    }

    fn resolve_online_maps(&mut self, cx: &App) {
        let uids: Vec<_> = self.core.read(cx).read(|state| {
            state
                .replays
                .vault
                .iter()
                .filter(|replay| {
                    replay.replay_available
                        && incomplete_vault_map(&replay.map)
                        && !state.replays.resolved_maps.contains_key(&replay.uid)
                        && self.asked_maps.insert(replay.uid)
                })
                .map(|replay| replay.uid)
                .collect()
        });
        if !uids.is_empty() {
            self.send(ReplayCommand::ResolveMaps { uids }, cx);
        }
    }

    fn run_search(&mut self, cx: &mut Context<Self>) {
        let query = self.online_draft(cx);
        if query.player
            != self
                .core
                .read(cx)
                .read(|state| state.settings.browsing.replay_vault_player.clone())
        {
            self.patch(
                BrowsingPreferencesPatch {
                    replay_vault_player: Some(query.player.clone()),
                    ..Default::default()
                },
                cx,
            );
        }
        self.search_online(query, cx);
    }

    fn online_draft(&self, cx: &App) -> ReplayQuery {
        let tags = self.online_form.tags(cx);
        ReplayQuery {
            replay_ids: self.ids_with_tags(&tags, cx),
            ..self.online_form.query(&self.online_query, cx)
        }
    }

    fn ids_with_tags(&self, tags: &[String], cx: &App) -> Vec<String> {
        if tags.is_empty() {
            return Vec::new();
        }
        let ids: Vec<_> = self.core.read(cx).read(|state| {
            state
                .settings
                .social
                .replay_notes
                .iter()
                .filter(|note| {
                    note.replay_id > 0
                        && note
                            .tags
                            .iter()
                            .any(|tag| tags.contains(&tag.to_lowercase()))
                })
                .map(|note| note.replay_id.to_string())
                .collect()
        });
        if ids.is_empty() {
            vec![String::from("0")]
        } else {
            ids
        }
    }

    fn search_online(&mut self, query: ReplayQuery, cx: &App) {
        self.online_request = Some(query.clone());
        self.send(
            ReplayCommand::SearchVault {
                query: Box::new(query),
            },
            cx,
        );
    }

    fn retry_online(&mut self, cx: &App) {
        self.search_online(
            self.online_request
                .clone()
                .unwrap_or_else(|| self.online_query.clone()),
            cx,
        );
    }

    fn form_mut(&mut self, online: bool) -> &mut search::Form {
        if online {
            &mut self.online_form
        } else {
            &mut self.local_form
        }
    }

    fn clear_form(&mut self, online: bool, window: &mut Window, cx: &mut Context<Self>) {
        if online {
            let query = ReplayQuery {
                page_size: self.online_query.page_size,
                ..Default::default()
            };
            self.online_form.sync_online(&query, window, cx);
            self.search_online(query, cx);
        } else {
            self.local_form.clear_local(window, cx);
            self.apply_local_search(cx);
        }
    }

    fn apply_local_search(&mut self, cx: &mut Context<Self>) {
        self.local_filters = self.local_form.local_filters(cx);
        self.local_page = 0;
        self.rebuild(cx);
        self.rewind();
        self.maybe_read_local_headers(cx);
        cx.notify();
    }

    fn scan_local(&self, cx: &App) {
        self.send(
            ReplayCommand::LoadLocal {
                limit: self.local_limit,
            },
            cx,
        );
    }

    fn local_page(&mut self, page: usize, cx: &mut Context<Self>) {
        self.local_page = page;
        self.show_local_page();
        self.rewind();
        self.maybe_read_local_headers(cx);
        cx.notify();
    }

    fn show_local_page(&mut self) {
        let matches = if self.local_watched_only {
            &self.local_watched
        } else {
            &self.local_matches
        };
        self.matching = matches.len();
        let (page, rows) = local_page_rows(matches, self.local_page);
        self.local_page = page;
        self.displayed = rows.to_vec();
        self.grid_columns = None;
    }

    fn refresh_watched(&mut self, local: &[LocalReplay], cx: &App) {
        let watched = self.watched.read(cx);
        self.local_watched.clear();
        self.local_watched.extend(
            self.local_matches
                .iter()
                .copied()
                .filter(|&i| local.get(i).is_some_and(|row| watched.contains_local(row))),
        );
        self.local_watched_count = self.local_watched.len();
        self.show_local_page();
    }

    fn maybe_read_local_headers(&mut self, cx: &App) {
        let next = self.core.read(cx).read(|state| {
            if state.replays.local_status != VaultStatus::Ready {
                return None;
            }
            let unread_depth = self
                .displayed
                .iter()
                .filter(|&&index| {
                    state
                        .replays
                        .local
                        .get(index)
                        .is_some_and(|replay| replay.status == LocalReplayStatus::Unread)
                })
                .max()
                .map_or(0, |index| *index + 1);
            next_local_limit(
                self.local_limit,
                self.total as u32,
                unread_depth as u32,
                (self.local_page + 1) * LOCAL_PAGE >= self.matching,
            )
        });
        if let Some(next) = next {
            self.local_limit = next;
            self.scan_local(cx);
        }
    }

    fn pick_file(&self, window: &mut Window, cx: &mut Context<Self>) {
        if self.playback_busy(cx) {
            return;
        }
        let start = self.core.read(cx).read(|state| {
            let path = Path::new(&state.replays.local.first()?.path);
            path.parent().map(Path::to_path_buf)
        });
        let mut pick = crate::file_picker::Pick::file(t("replays.search.openFile"))
            .filter(t("replays.source.aria"), &["fafreplay", "scfareplay"]);
        pick.start = start;
        crate::file_picker::pick(pick, window, cx, |view, path, _, cx| {
            if valid_replay_path(&path) && !view.playback_busy(cx) {
                if let Some(path) = path.to_str() {
                    view.send(
                        ReplayCommand::OpenFile {
                            path: path.to_owned(),
                        },
                        cx,
                    );
                }
            }
        });
    }

    fn playback_busy(&self, cx: &App) -> bool {
        self.core
            .read(cx)
            .read(|state| matches!(state.replays.status, ReplayStatus::Connecting { .. }))
    }

    fn rebuild(&mut self, cx: &App) {
        self.grid_columns = None;
        self.core.read(cx).read(|state| match self.source {
            ReplaysSection::Online => {
                self.total = state.replays.vault.len();
                self.matching = self.total;
                self.displayed = (0..self.total).collect();
            }
            ReplaysSection::Local => {
                self.total = state.replays.local.len();
                self.local_matches = self.local_filters.indices(
                    &state.replays.local,
                    &self.maps,
                    &state.settings.social,
                );
                self.refresh_watched(&state.replays.local, cx);
            }
            ReplaysSection::Live => {
                self.total = state.lobby.live_games.len();
                let indices =
                    self.live
                        .indices(&state.lobby.live_games, &state.social.friends, &self.maps);
                self.matching = indices.len();
                self.displayed = indices.into_iter().take(self.live.limit).collect();
            }
        });
    }

    fn rewind(&self) {
        self.rewind_pending.set(true);
        self.grid.list.scroll_to(ListOffset {
            item_ix: 0,
            offset_in_item: px(0.),
        });
    }

    fn sources(&self, cx: &mut Context<Self>) -> impl IntoElement {
        vault::source_row(
            SOURCES
                .into_iter()
                .filter(|(source, _)| !self.offline || *source == ReplaysSection::Local)
                .map(|(source, key)| {
                    vault::source_button(key, key, self.source == source, cx)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.send(NavCommand::SelectReplaysSection { section: source }, cx)
                        }))
                        .into_any_element()
                })
                .collect::<Vec<_>>(),
            cx,
        )
        .id("replay-sources")
        .role(Role::Group)
        .aria_label(t("replays.source.aria"))
    }
}

impl Render for ReplaysView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let source = self.sources(cx);
        let search = match self.source {
            ReplaysSection::Online => self.online_form.render(&self.core, true, false, cx),
            ReplaysSection::Local => {
                self.local_form
                    .render(&self.core, false, self.playback_busy(cx), cx)
            }
            ReplaysSection::Live => self.live_panel(cx),
        };
        let body = self.body(window, cx);
        vault::page(
            source,
            search,
            body,
            &self.page_scroll,
            vault::list_at_top(&self.grid.list),
            cx,
        )
    }
}

fn local_page_rows(matches: &[usize], requested: usize) -> (usize, &[usize]) {
    let page = requested.min(matches.len().saturating_sub(1) / LOCAL_PAGE);
    (
        page,
        matches.chunks(LOCAL_PAGE).nth(page).unwrap_or_default(),
    )
}

fn next_local_limit(limit: u32, total: u32, unread_depth: u32, at_end: bool) -> Option<u32> {
    (limit < total && (unread_depth > limit || at_end)).then(|| {
        unread_depth
            .max(limit.saturating_add(LOCAL_BATCH))
            .min(total)
    })
}

fn now_seconds() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs())
}

fn valid_replay_path(path: &Path) -> bool {
    path.extension()
        .and_then(|value| value.to_str())
        .is_some_and(|extension| {
            extension.eq_ignore_ascii_case("fafreplay")
                || extension.eq_ignore_ascii_case("scfareplay")
        })
}

fn duration_text(seconds: i32) -> String {
    let seconds = seconds.max(0);
    let hours = seconds / 3600;
    let minutes = seconds / 60 % 60;
    if hours == 0 {
        format!("{minutes}:{:02}", seconds % 60)
    } else {
        format!("{hours}:{minutes:02}:{:02}", seconds % 60)
    }
}

fn incomplete_vault_map(map: &str) -> bool {
    let map = map.trim();
    let name = map.to_ascii_lowercase();
    map.is_empty() || name == "unknown map" || generated_placeholder(map)
}

fn generated_placeholder(map: &str) -> bool {
    let name = map.trim().to_ascii_lowercase();
    name == "neroxis map generator"
        || (name.starts_with(GENERATED_MAP_PREFIX) && !is_generated_map(map.trim()))
}

#[cfg(test)]
mod tests {
    use super::next_local_limit;

    #[test]
    fn local_pages_preserve_sorted_indices_and_clamp_after_filtering() {
        use super::{local_page_rows, LOCAL_PAGE};
        let indices: Vec<_> = (0..2 * LOCAL_PAGE + 1).rev().collect();
        assert_eq!(
            local_page_rows(&indices, 1),
            (1, &indices[LOCAL_PAGE..2 * LOCAL_PAGE])
        );
        assert_eq!(
            local_page_rows(&indices, 9),
            (2, &indices[2 * LOCAL_PAGE..])
        );
        assert_eq!(
            local_page_rows(&indices[..LOCAL_PAGE], 2),
            (0, &indices[..LOCAL_PAGE])
        );
        assert_eq!(local_page_rows(&[], 3), (0, &[][..]));
    }

    #[test]
    fn local_replay_scanning_reads_ahead_when_a_filter_hides_unread_files() {
        assert_eq!(next_local_limit(360, 1200, 0, true), Some(720));
        assert_eq!(next_local_limit(360, 1200, 999, false), Some(999));
        assert_eq!(next_local_limit(360, 400, 400, false), Some(400));
        assert_eq!(next_local_limit(360, 1200, 359, false), None);
        assert_eq!(next_local_limit(360, 359, 359, true), None);
    }
}
