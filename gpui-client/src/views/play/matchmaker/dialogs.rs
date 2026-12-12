//! Modals owned by the matchmaker surface: faction-change confirmation,
//! map pool with vetoes and large map preview, and the "How it works" explainer.

use std::collections::HashMap;
use std::time::Duration;

use faf_domain::state::maps::{MapListStatus, MatchmakerMapPool, MatchmakerPoolMap};
use faf_domain::state::{LobbyCommand, MapsCommand, MatchmakerQueue, PlayerVeto};
use gpui_kit::component::button::ButtonVariants;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{Disableable, WindowExt};
use gpui_kit::prelude::*;
use gpui_kit::*;

use crate::core::{Core, Slice, StateChanged};
use crate::i18n::{t, t_args};
use crate::theme::tokens;
use crate::views::map_zoom::{zoomable, ZoomState};
use crate::views::play::maps::{large_preview_copy, MapIndex, PreviewCache};
use crate::views::play::PlayView;

use super::model::{
    bracket_title, find_matching_bracket, format_clock_duration, format_map_size, now_millis,
    players_per_match, queue_title, seconds_until, sort_maps_by_size,
};
use super::MatchmakerView;
use crate::i18n::t_count;

const MATCHMAKER_WIKI: &str = "https://wiki.faforever.com/en/Play/Matchmaker";

const EXPLAINER_STEPS: [(&str, &str); 3] = [
    (
        "lobby.matchmaker.explain.step1Title",
        "lobby.matchmaker.explain.step1Body",
    ),
    (
        "lobby.matchmaker.explain.step2Title",
        "lobby.matchmaker.explain.step2Body",
    ),
    (
        "lobby.matchmaker.explain.step3Title",
        "lobby.matchmaker.explain.step3Body",
    ),
];

const EXPLAINER_BLOCKERS: [(&str, &str); 3] = [
    (
        "lobby.matchmaker.explain.stuckPlayersTitle",
        "lobby.matchmaker.explain.stuckPlayersBody",
    ),
    (
        "lobby.matchmaker.explain.stuckBalanceTitle",
        "lobby.matchmaker.explain.stuckBalanceBody",
    ),
    (
        "lobby.matchmaker.explain.stuckPartyTitle",
        "lobby.matchmaker.explain.stuckPartyBody",
    ),
];

const EXPLAINER_SETTINGS: [&str; 5] = [
    "lobby.matchmaker.explain.settingShare",
    "lobby.matchmaker.explain.settingRated",
    "lobby.matchmaker.explain.settingMapPool",
    "lobby.matchmaker.explain.settingTeams",
    "lobby.matchmaker.explain.settingFaction",
];

impl MatchmakerView {
    pub(super) fn open_faction_confirm(
        &mut self,
        pending: Vec<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.pending_factions = Some(pending);
        if window.has_active_dialog(cx) {
            return;
        }
        let parent = cx.weak_entity();
        let on_close_parent = parent.clone();
        self.faction_confirm_open = true;
        window.open_dialog(cx, move |dialog, _, cx| {
            let colors = tokens(cx).clone();
            let confirm_parent = parent.clone();
            let cancel_parent = parent.clone();
            let close_parent = on_close_parent.clone();
            dialog
                .title(t("lobby.matchmaker.factions.confirmTitle"))
                .width(px(440.))
                .on_close(move |_, _, cx| {
                    let _ = close_parent.update(cx, |this, cx| {
                        this.pending_factions = None;
                        this.faction_confirm_open = false;
                        cx.notify();
                    });
                })
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(colors.space(3))
                        .child(
                            div()
                                .text_color(colors.text)
                                .child(t("lobby.matchmaker.factions.confirmBody")),
                        )
                        .child(
                            div()
                                .flex()
                                .justify_end()
                                .gap(colors.space(2))
                                .child(
                                    crate::controls::button("cancel-faction-change")
                                        .h(px(32.))
                                        .label(t("common.cancel"))
                                        .on_click(move |_, window, cx| {
                                            window.close_dialog(cx);
                                            let _ = cancel_parent.update(cx, |this, cx| {
                                                this.pending_factions = None;
                                                this.faction_confirm_open = false;
                                                cx.notify();
                                            });
                                        }),
                                )
                                .child(
                                    crate::controls::button("confirm-faction-change")
                                        .primary()
                                        .h(px(32.))
                                        .label(t("lobby.matchmaker.factions.confirmAction"))
                                        .on_click(move |_, window, cx| {
                                            window.close_dialog(cx);
                                            let _ = confirm_parent.update(cx, |this, cx| {
                                                this.faction_confirm_open = false;
                                                this.confirm_pending_factions(cx);
                                            });
                                        }),
                                ),
                        ),
                )
        });
    }

    pub(super) fn open_map_pool(
        &mut self,
        queue: &MatchmakerQueue,
        player_rating: Option<i32>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if window.has_active_dialog(cx) {
            return;
        }
        let queue_name = queue.queue_name.clone();
        let title = queue_title(queue);
        self.send(
            MapsCommand::LoadMatchmakerPools {
                queue_name: queue_name.clone(),
            },
            cx,
        );
        let modal = cx.new(|cx| {
            MapPoolDialog::new(
                self.core.clone(),
                self.play.clone(),
                queue_name,
                player_rating,
                window,
                cx,
            )
        });
        window.open_dialog(cx, move |dialog, window, cx| {
            let view = modal.read(cx);
            let pool = view.active_pool();
            let count = pool.map_or(0, |pool| pool.maps.len());
            let layout = pool_grid(count, window);
            let maximum = (f32::from(window.viewport_size().width) - 128.).max(236.);
            let minimum = if pool.is_some_and(|pool| pool.veto_tokens_per_player > 0) {
                954.
            } else {
                640.
            };
            let width = (layout.width() + 50.).max(minimum).min(maximum);
            super::super::dialog::surface(dialog, width, 24., cx)
                .title(super::super::dialog::title(
                    t_args("lobby.mapPool.title", &[("queue", &title)]),
                    20.,
                ))
                .child(modal.clone())
        });
    }

    pub(super) fn open_explainer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if window.has_active_dialog(cx) {
            return;
        }
        let modal = cx.new(|cx| ExplainerDialog::new(self.core.clone(), window, cx));
        window.open_dialog(cx, move |dialog, window, _| {
            dialog
                .title(t("lobby.matchmaker.explain.title"))
                .width(px(f32::from(window.viewport_size().width).min(760.) - 40.))
                .child(modal.clone())
        });
    }
}

struct MapPoolDialog {
    core: Entity<Core>,
    play: WeakEntity<PlayView>,
    queue_name: String,
    player_rating: Option<i32>,
    pools: Vec<MatchmakerMapPool>,
    status: MapListStatus,
    vetoes: Vec<PlayerVeto>,
    active_pool_id: Option<i32>,
    /// One focus per bracket tab, grown as brackets arrive.
    bracket_focus: Vec<FocusHandle>,
    vetoing: bool,
    maps: MapIndex,
    art: PreviewCache,
    _subscription: Subscription,
}

impl MapPoolDialog {
    fn new(
        core: Entity<Core>,
        play: WeakEntity<PlayView>,
        queue_name: String,
        player_rating: Option<i32>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let subscription =
            cx.subscribe_in(&core, window, |this, _, event: &StateChanged, _, cx| {
                if event.touches(Slice::Maps)
                    || event.touches(Slice::Lobby)
                    || event.touches(Slice::MapGenerator)
                    || event.touches(Slice::Install)
                {
                    this.sync(cx);
                    cx.notify();
                }
            });
        cx.on_release(|this: &mut Self, cx| this.art.clear(cx))
            .detach();
        let mut dialog = Self {
            core,
            play,
            queue_name,
            player_rating,
            pools: Vec::new(),
            status: MapListStatus::Idle,
            vetoes: Vec::new(),
            active_pool_id: None,
            bracket_focus: Vec::new(),
            vetoing: false,
            maps: MapIndex::default(),
            art: PreviewCache::default(),
            _subscription: subscription,
        };
        dialog.sync(cx);
        dialog
    }

    fn sync(&mut self, cx: &App) {
        self.core.read(cx).read(|state| {
            let mut pools = state
                .maps
                .matchmaker_pools
                .get(&self.queue_name)
                .cloned()
                .unwrap_or_default();
            pools.sort_by_key(|pool| pool.min_rating.unwrap_or(i32::MIN));
            for pool in &mut pools {
                pool.maps = sort_maps_by_size(&pool.maps);
            }
            self.pools = pools;
            self.status = state.maps.matchmaker_pools_status.clone();
            self.vetoes = state.lobby.vetoes.clone();
            self.maps.refresh(&state.maps.vault);
        });
        let still_present = self
            .active_pool_id
            .is_some_and(|id| self.pools.iter().any(|pool| pool.id == id));
        if !still_present {
            self.active_pool_id = find_matching_bracket(&self.pools, self.player_rating)
                .or_else(|| self.pools.first().map(|pool| pool.id));
        }
    }

    fn veto_map(&self) -> HashMap<(i32, i32), i32> {
        self.vetoes
            .iter()
            .map(|v| {
                (
                    (v.matchmaker_queue_map_pool_id, v.map_pool_map_version_id),
                    v.veto_tokens_applied,
                )
            })
            .collect()
    }

    fn send_vetoes(&self, map: HashMap<(i32, i32), i32>, cx: &App) {
        let mut vetoes: Vec<PlayerVeto> = map
            .into_iter()
            .filter(|(_, tokens)| *tokens > 0)
            .map(|((pool_id, assignment_id), tokens)| PlayerVeto {
                matchmaker_queue_map_pool_id: pool_id,
                map_pool_map_version_id: assignment_id,
                veto_tokens_applied: tokens,
            })
            .collect();
        vetoes.sort_by_key(|v| (v.matchmaker_queue_map_pool_id, v.map_pool_map_version_id));
        self.core
            .read(cx)
            .dispatch(LobbyCommand::SetPlayerVetoes { vetoes });
    }

    fn toggle_veto(
        &self,
        pool_id: i32,
        veto_tokens_per_player: i32,
        max_tokens_per_map: i32,
        assignment_id: i32,
        cx: &App,
    ) {
        if veto_tokens_per_player <= 0 {
            return;
        }
        let mut map = self.veto_map();
        let key = (pool_id, assignment_id);
        let current = map.get(&key).copied().unwrap_or(0);
        if current > 0 {
            map.remove(&key);
            self.send_vetoes(map, cx);
            return;
        }
        let used: i32 = map
            .iter()
            .filter(|((id, _), _)| *id == pool_id)
            .map(|(_, tokens)| *tokens)
            .sum();
        let per_map_cap = if max_tokens_per_map > 0 {
            max_tokens_per_map
        } else {
            1
        };
        let add = per_map_cap.min(veto_tokens_per_player - used);
        if add > 0 {
            map.insert(key, add);
            self.send_vetoes(map, cx);
        }
    }

    fn reset_vetoes(&self, pool_id: i32, cx: &App) {
        let mut map = self.veto_map();
        map.retain(|(id, _), _| *id != pool_id);
        self.send_vetoes(map, cx);
    }
}

const POOL_GAP: f32 = 10.;

#[cfg(test)]
use std::prelude::rust_2021::test;

struct PoolGrid {
    columns: usize,
    tile: f32,
    compact: bool,
}

impl PoolGrid {
    fn width(&self) -> f32 {
        self.columns as f32 * self.tile + (self.columns - 1) as f32 * POOL_GAP
    }
}

fn pool_grid(count: usize, window: &Window) -> PoolGrid {
    let size = window.viewport_size();
    let width = (f32::from(size.width) - 178.).max(64.);
    let height = (f32::from(size.height) - 260.).max(93.);
    fit_pool_grid(count, width, height)
}

fn fit_pool_grid(count: usize, width: f32, height: f32) -> PoolGrid {
    let count = count.max(1);
    let largest = |compact| {
        let foot = if compact { 29. } else { 45. };
        let mut best = PoolGrid {
            columns: 1,
            tile: f32::NEG_INFINITY,
            compact,
        };
        let mut fewest_holes = usize::MAX;
        for columns in 1..=count {
            let rows = count.div_ceil(columns);
            let horizontal = (width - (columns - 1) as f32 * POOL_GAP) / columns as f32;
            let vertical = (height - (rows - 1) as f32 * POOL_GAP) / rows as f32 - foot;
            let tile = horizontal.min(vertical).min(220.).floor();
            let holes = rows * columns - count;
            if tile > best.tile || (tile == best.tile && holes <= fewest_holes) {
                best = PoolGrid {
                    columns,
                    tile,
                    compact,
                };
                fewest_holes = holes;
            }
        }
        best
    };
    let full = largest(false);
    if full.tile >= 128. {
        return full;
    }
    let compact = largest(true);
    if compact.tile >= 64. {
        return compact;
    }
    let columns = ((width + POOL_GAP) / (64. + POOL_GAP)) as usize;
    PoolGrid {
        columns: columns.clamp(1, count),
        tile: 64.,
        compact: true,
    }
}

impl MapPoolDialog {
    fn open_preview(&self, map: &MatchmakerPoolMap, window: &mut Window, cx: &mut Context<Self>) {
        let map = map.clone();
        let view = cx.weak_entity();
        let play = self.play.clone();
        let zoom = cx.new(|cx| ZoomState::new(map.display_name.clone(), cx));
        let copied = std::rc::Rc::new(std::cell::Cell::new(false));
        // The web's `MapPreviewDialog` with "Host a game on this map" as its
        // action; the close button is the only way back, as there.
        window.open_dialog(cx, move |dialog, window, cx| {
            let side = crate::views::map_zoom::preview_side(window, false);
            let folder = map.folder_name.clone();
            let picture = view
                .update(cx, |this, cx| {
                    let art = this.art.image(&this.core, &this.maps, &folder, true, cx);
                    let copy = large_preview_copy(&this.core, &folder, this.maps.find(&folder), cx);
                    zoomable(&zoom, art, copy, px(side), cx)
                })
                .ok();
            let play = play.clone();
            let colors = tokens(cx).clone();
            let copy_text = map.display_name.clone();
            let mark = copied.clone();
            let copy = crate::views::map_zoom::copy_name_button(
                "map-pool-copy-name",
                copied.get(),
                false,
                cx,
            )
            .on_click(move |_, window, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(copy_text.clone()));
                mark.set(true);
                window.refresh();
            });
            let meta = format!(
                "{} · {}",
                format_map_size(map.width, map.height),
                t_count("maps.view.playerCount", i64::from(map.max_players.max(0))),
            );
            crate::views::map_zoom::preview_frame(dialog, side, cx).child(
                div()
                    .flex()
                    .flex_col()
                    .gap(colors.space(2))
                    .w(px(side))
                    .max_w_full()
                    .child(crate::views::map_zoom::preview_header(
                        map.display_name.clone(),
                        Some(copy),
                        Some(meta.into_any_element()),
                        cx,
                    ))
                    .children(picture)
                    .child(
                        div().flex().justify_end().pt(colors.space(2)).child(
                            crate::controls::button("map-pool-host-map")
                                .primary()
                                .label(t("lobby.mapPool.hostOnMap"))
                                .on_click(move |_, window, cx| {
                                    window.close_dialog(cx);
                                    window.close_dialog(cx);
                                    let _ = play.update(cx, |play, cx| {
                                        play.host_on_map(folder.clone(), window, cx);
                                    });
                                }),
                        ),
                    ),
            )
        });
    }

    fn active_pool(&self) -> Option<&MatchmakerMapPool> {
        self.active_pool_id
            .and_then(|id| self.pools.iter().find(|pool| pool.id == id))
            .or_else(|| self.pools.first())
    }
}

#[cfg(test)]
#[test]
fn map_pool_grid_fits_before_falling_back_to_scroll() {
    for (width, height) in [(1000., 380.), (1820., 780.), (2460., 1140.)] {
        for count in 1_usize..=36 {
            let grid = fit_pool_grid(count, width, height);
            let rows = count.div_ceil(grid.columns) as f32;
            let foot = if grid.compact { 29. } else { 45. };
            assert!(grid.width() <= width);
            assert!(rows * (grid.tile + foot) + (rows - 1.) * POOL_GAP <= height);
        }
    }

    let wide = fit_pool_grid(12, 2400., 1200.);
    assert_eq!(wide.tile, 220.);
    assert_eq!(wide.columns, 6);
    assert!(!wide.compact);

    let dense = fit_pool_grid(30, 1000., 380.);
    assert!(dense.compact);
    assert!(dense.tile < 128.);

    let overflowing = fit_pool_grid(200, 600., 300.);
    assert_eq!(overflowing.tile, 64.);
    assert!(overflowing.width() <= 600.);
}

impl Render for MapPoolDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = tokens(cx).clone();
        let active_pool = self.active_pool().cloned();
        while self.bracket_focus.len() < self.pools.len() {
            self.bracket_focus.push(cx.focus_handle());
        }
        let bracket_focus = self.bracket_focus.clone();
        let bracket_ids: Vec<i32> = self.pools.iter().map(|pool| pool.id).collect();
        let layout = pool_grid(
            active_pool.as_ref().map_or(0, |pool| pool.maps.len()),
            window,
        );
        let vetoes = self.veto_map();
        let token_limit = active_pool
            .as_ref()
            .map_or(0, |pool| pool.veto_tokens_per_player);
        let tokens_used: i32 = active_pool.as_ref().map_or(0, |pool| {
            vetoes
                .iter()
                .filter(|((pool_id, _), _)| *pool_id == pool.id)
                .map(|(_, count)| *count)
                .sum()
        });
        let per_map_cap = active_pool
            .as_ref()
            .filter(|pool| pool.max_tokens_per_map > 0)
            .map(|pool| pool.max_tokens_per_map);

        let grid_height = (f32::from(window.viewport_size().height) - 260.).max(93.);

        let body = match &self.status {
            MapListStatus::Loading if self.pools.is_empty() => div()
                .py(px(18.))
                .text_size(px(12.))
                .flex()
                .items_center()
                .justify_center()
                .text_color(colors.muted)
                .child(t("lobby.mapPool.loading"))
                .into_any_element(),
            MapListStatus::Failed { reason } => div()
                .py(px(18.))
                .text_size(px(12.))
                .flex()
                .items_center()
                .justify_center()
                .text_color(colors.error)
                .child(t_args("lobby.mapPool.failed", &[("reason", reason)]))
                .into_any_element(),
            _ => {
                match active_pool.as_ref() {
                    None => div()
                        .py(px(18.))
                        .text_size(px(12.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_color(colors.muted)
                        .child(t("lobby.mapPool.empty"))
                        .into_any_element(),
                    Some(pool) if pool.maps.is_empty() => div()
                        .py(px(18.))
                        .text_size(px(12.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_color(colors.muted)
                        .child(t("lobby.mapPool.empty"))
                        .into_any_element(),
                    Some(pool) => {
                        let pool_id = pool.id;
                        let veto_tokens_per_player = pool.veto_tokens_per_player;
                        let max_tokens_per_map = pool.max_tokens_per_map;
                        let can_veto = token_limit > 0;
                        div()
                        .id("map-pool-grid")
                        .max_h(px(grid_height))
                        .overflow_y_scroll()
                        .flex()
                        .flex_wrap()
                        .w(px(layout.width()))
                        .mx_auto()
                        .gap(px(POOL_GAP))
                        .children(pool.maps.iter().map(|map| {
                            let applied = vetoes
                                .get(&(pool_id, map.assignment_id))
                                .copied()
                                .unwrap_or(0);
                            let full_ban = per_map_cap.is_some_and(|cap| applied >= cap);
                            let art =
                                self.art
                                    .image(&self.core, &self.maps, &map.folder_name, false, cx);
                            let meta = format!(
                                "{} · {}",
                                format_map_size(map.width, map.height),
                                t_count("maps.view.playerCount", i64::from(map.max_players.max(0)))
                            );
                            let click_map = map.clone();
                            let vetoing = self.vetoing && can_veto;
                            let limit_reached =
                                vetoing && applied == 0 && tokens_used >= token_limit;
                            let hint = if !vetoing {
                                t("lobby.mapPool.previewHint")
                            } else if applied > 0 {
                                t("lobby.mapPool.removeVetoHint")
                            } else if limit_reached {
                                t_args(
                                    "lobby.mapPool.vetoLimitReached",
                                    &[("limit", &token_limit.to_string())],
                                )
                            } else {
                                t("lobby.mapPool.vetoMapHint")
                            };
                            let activate = move |this: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
                                if vetoing {
                                    this.toggle_veto(
                                        pool_id,
                                        veto_tokens_per_player,
                                        max_tokens_per_map,
                                        click_map.assignment_id,
                                        cx,
                                    );
                                } else {
                                    this.open_preview(&click_map, window, cx);
                                }
                            };
                            let click = activate.clone();
                            let key = activate.clone();
                            let view = cx.weak_entity();
                            div()
                                .id(("pool-map", map.assignment_id as usize))
                                .role(Role::Button)
                                .aria_label(map.display_name.clone())
                                .aria_description(hint.clone())
                                .tooltip(move |window, cx| {
                                    Tooltip::new(hint.clone()).build(window, cx)
                                })
                                .w(px(layout.tile))
                                .bg(colors.surface_raised)
                                .border_1()
                                .border_color(if full_ban {
                                    colors.error
                                } else if applied > 0 {
                                    colors.error.opacity(0.55)
                                } else {
                                    colors.border
                                })
                                .rounded(colors.radius("md"))
                                .overflow_hidden()
                                .when(!limit_reached, |tile| {
                                    tile.tab_index(0)
                                        .cursor_pointer()
                                        .hover(|s| s.border_color(colors.border_strong))
                                        .focus_visible(|s| s.border_color(colors.accent))
                                        .on_click(
                                            cx.listener(move |this, _, window, cx| click(this, window, cx)),
                                        )
                                        .on_key_down(cx.listener(
                                            move |this, event: &KeyDownEvent, window, cx| {
                                                if matches!(
                                                    event.keystroke.key.as_str(),
                                                    "enter" | "space"
                                                ) {
                                                    key(this, window, cx);
                                                    cx.stop_propagation();
                                                }
                                            },
                                        ))
                                        .on_a11y_action(AccessibleAction::Click, move |_, window, cx| {
                                            let _ = view.update(cx, |this, cx| activate(this, window, cx));
                                        })
                                })
                                .flex()
                                .flex_col()
                                .child(
                                    div()
                                        .relative()
                                        .w_full()
                                        .h(px(layout.tile - 2.))
                                        .child(
                                            div()
                                                .size_full()
                                                .when(full_ban, |art| art.opacity(0.5))
                                                .child(art),
                                        )
                                        .when(applied > 0, |el| {
                                            el.child(
                                                div()
                                                    .absolute()
                                                    .top(px(layout.tile * 0.5 - 12.))
                                                    .left(px(0.))
                                                    .right(px(0.))
                                                    .px(colors.space(1))
                                                    .py(colors.space(1))
                                                    .border_y_1()
                                                    .border_color(colors.error.opacity(0.6))
                                                    .bg(colors.bg.opacity(0.82))
                                                    .text_center()
                                                    .text_size(px(11.))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(colors.color("error-text"))
                                                    .child(
                                                        t(if full_ban {
                                                            "lobby.mapPool.banned"
                                                        } else {
                                                            "lobby.mapPool.partlyBanned"
                                                        })
                                                        .to_uppercase(),
                                                    ),
                                            )
                                        }),
                                )
                                .child(
                                    div()
                                        .h(px(if layout.compact { 29. } else { 45. }))
                                        .px(colors.space(2))
                                        .py(px(5.))
                                        .flex()
                                        .flex_col()
                                        .gap(px(2.))
                                        .child(
                                            div()
                                                .truncate()
                                                .text_size(px(if layout.compact {
                                                    11.
                                                } else {
                                                    12.
                                                }))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .child(map.display_name.clone()),
                                        )
                                        .when(!layout.compact, |foot| {
                                            foot.child(
                                                div()
                                                    .truncate()
                                                    .text_size(px(11.))
                                                    .text_color(colors.muted)
                                                    .child(meta),
                                            )
                                        }),
                                )
                        }))
                        .into_any_element()
                    }
                }
            }
        };

        div()
            .id(SharedString::from(format!(
                "map-pool-modal-{}",
                self.queue_name
            )))
            .flex()
            .flex_col()
            .gap(colors.space(3))
            .child(
                div()
                    .text_size(px(12.))
                    .text_color(colors.muted)
                    .child(t("lobby.mapPool.subtitle")),
            )
            .when(self.pools.len() > 1, |el| {
                el.child(
                    div()
                        .id("map-pool-brackets")
                        .role(Role::TabList)
                        .aria_label(t("lobby.mapPool.brackets"))
                        .flex()
                        .flex_wrap()
                        .gap(colors.space(1))
                        .border_b_1()
                        .border_color(colors.border)
                        .children(self.pools.iter().enumerate().map(|(index, pool)| {
                            let id = pool.id;
                            let active = active_pool.as_ref().is_some_and(|p| p.id == id);
                            let label = bracket_title(pool);
                            let focus = bracket_focus[index].clone().tab_stop(active);
                            let next_focus = bracket_focus.clone();
                            let ids = bracket_ids.clone();
                            let weak = cx.weak_entity();
                            div()
                                .id(("pool-bracket", id as usize))
                                .role(Role::Tab)
                                .aria_label(label.clone())
                                .aria_selected(active)
                                .track_focus(&focus)
                                .focus_visible(|style| style.bg(colors.surface_hover))
                                .on_key_down(cx.listener(
                                    move |this, event: &KeyDownEvent, window, cx| {
                                        let Some(next) = crate::tab_keys::tab_key_target(
                                            event,
                                            index,
                                            ids.len(),
                                        ) else {
                                            return;
                                        };
                                        next_focus[next].focus(window, cx);
                                        this.active_pool_id = Some(ids[next]);
                                        cx.notify();
                                        cx.stop_propagation();
                                    },
                                ))
                                .on_a11y_action(AccessibleAction::Click, move |_, _, cx| {
                                    let _ = weak.update(cx, |this, cx| {
                                        this.active_pool_id = Some(id);
                                        cx.notify();
                                    });
                                })
                                .px(colors.space(3))
                                .py(colors.space(1))
                                .border_b_2()
                                .border_color(if active {
                                    colors.accent
                                } else {
                                    colors.accent.opacity(0.)
                                })
                                .text_size(px(12.))
                                .text_color(if active { colors.text } else { colors.muted })
                                .cursor_pointer()
                                .hover(|s| s.bg(colors.surface_hover))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.active_pool_id = Some(id);
                                    cx.notify();
                                }))
                                .child(label)
                        })),
                )
            })
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(colors.space(2))
                    .child(
                        div().font_weight(FontWeight::SEMIBOLD).child(
                            active_pool
                                .as_ref()
                                .map(bracket_title)
                                .unwrap_or_else(|| t("lobby.mapPool.noBracket")),
                        ),
                    )
                    .child(if token_limit <= 0 {
                        div()
                            .text_size(px(12.))
                            .text_color(colors.muted)
                            .child(t("lobby.mapPool.noVetoesAvailable"))
                            .into_any_element()
                    } else {
                        div()
                            .flex()
                            .items_center()
                            .gap(colors.space(2))
                            .when(self.vetoing, |el| {
                                el.child(
                                    div()
                                        .id("map-pool-veto-count")
                                        .role(Role::Status)
                                        .aria_label(t_args(
                                            "lobby.mapPool.vetoesUsedAria",
                                            &[
                                                ("used", &tokens_used.to_string()),
                                                ("limit", &token_limit.to_string()),
                                            ],
                                        ))
                                        .flex()
                                        .items_center()
                                        .gap(px(4.))
                                        .children((0..token_limit).map(|index| {
                                            div()
                                                .w(px(8.))
                                                .h(px(8.))
                                                .rounded(colors.radius("pill"))
                                                .bg(if index < tokens_used {
                                                    colors.error
                                                } else {
                                                    colors.border_strong
                                                })
                                        }))
                                        .child(
                                            div()
                                                .ml(px(4.))
                                                .text_size(px(12.))
                                                .text_color(colors.muted)
                                                .child(format!(
                                                    "{tokens_used} / {token_limit} {}",
                                                    t("lobby.mapPool.vetoes")
                                                )),
                                        ),
                                )
                            })
                            .child({
                                let btn = crate::controls::button("map-pool-veto-mode")
                                    .h(px(30.))
                                    .label(t(if self.vetoing {
                                        "lobby.mapPool.doneVetoing"
                                    } else {
                                        "lobby.mapPool.assignVetoes"
                                    }))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.vetoing = !this.vetoing;
                                        cx.notify();
                                    }));
                                if self.vetoing {
                                    btn.primary()
                                } else {
                                    btn
                                }
                            })
                            .into_any_element()
                    }),
            )
            .child(body)
            .child(
                super::super::dialog::footer(&colors)
                    .justify_between()
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(200.))
                            .text_size(px(12.))
                            .text_color(colors.muted)
                            .child(t(if token_limit > 0 {
                                "lobby.mapPool.vetoHint"
                            } else {
                                "lobby.mapPool.noVetoesAvailable"
                            })),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(colors.space(2))
                            .when_some(
                                active_pool.as_ref().filter(|_| token_limit > 0),
                                |el, pool| {
                                    let pool_id = pool.id;
                                    el.child(
                                        crate::controls::button("map-pool-reset-vetoes")
                                            .h(px(32.))
                                            .label(t("lobby.mapPool.reset"))
                                            .disabled(tokens_used == 0)
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.reset_vetoes(pool_id, cx);
                                            })),
                                    )
                                },
                            )
                            .child(
                                crate::controls::button("map-pool-close")
                                    .primary()
                                    .h(px(32.))
                                    .label(t("common.close"))
                                    .on_click(|_, window, cx| window.close_dialog(cx)),
                            ),
                    ),
            )
            .into_any_element()
    }
}

struct ExplainerDialog {
    core: Entity<Core>,
    queues: Vec<MatchmakerQueue>,
    _subscription: Subscription,
    _tick: Task<()>,
}

impl ExplainerDialog {
    fn new(core: Entity<Core>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let subscription =
            cx.subscribe_in(&core, window, |this, _, event: &StateChanged, _, cx| {
                if event.touches(Slice::Lobby) {
                    this.sync(cx);
                    cx.notify();
                }
            });
        let tick = cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(Duration::from_secs(1)).await;
            if this.update(cx, |_, cx| cx.notify()).is_err() {
                break;
            }
        });
        let mut dialog = Self {
            core,
            queues: Vec::new(),
            _subscription: subscription,
            _tick: tick,
        };
        dialog.sync(cx);
        dialog
    }

    fn sync(&mut self, cx: &App) {
        self.core.read(cx).read(|state| {
            let mut queues = state.lobby.matchmaker_queues.clone();
            queues.sort_by(|left, right| {
                left.team_size
                    .cmp(&right.team_size)
                    .then_with(|| left.queue_name.cmp(&right.queue_name))
            });
            self.queues = queues;
        });
    }
}

impl Render for ExplainerDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = tokens(cx).clone();
        let now = now_millis();
        let body_max_h = (f32::from(window.viewport_size().height) * 0.6).clamp(260., 540.);

        div()
            .flex()
            .flex_col()
            .gap(colors.space(3))
            .child(
                div()
                    .text_size(px(12.))
                    .text_color(colors.muted)
                    .child(t("lobby.matchmaker.explain.lede")),
            )
            .child(
                div()
                    .id("matchmaker-explainer-body")
                    .max_h(px(body_max_h))
                    .overflow_y_scroll()
                    .flex()
                    .flex_col()
                    .gap(colors.space(4))
                    // 1. How you get matched
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(colors.space(2))
                            .child(
                                div()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(t("lobby.matchmaker.explain.howTitle")),
                            )
                            .child(div().flex().flex_wrap().gap(colors.space(2)).children(
                                EXPLAINER_STEPS.iter().enumerate().map(
                                    |(ix, &(title_key, body_key))| {
                                        div()
                                            .flex_1()
                                            .min_w(px(180.))
                                            .p(colors.space(3))
                                            .bg(colors.surface_raised)
                                            .border_1()
                                            .border_color(colors.border)
                                            .rounded(colors.radius("sm"))
                                            .flex()
                                            .flex_col()
                                            .gap(px(4.))
                                            .child(
                                                div()
                                                    .text_size(px(11.))
                                                    .text_color(colors.muted)
                                                    .child(format!("{}", ix + 1)),
                                            )
                                            .child(
                                                div()
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .child(t(title_key)),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(12.))
                                                    .text_color(colors.muted)
                                                    .child(t(body_key)),
                                            )
                                    },
                                ),
                            ))
                            .child(
                                div()
                                    .text_size(px(12.))
                                    .text_color(colors.muted)
                                    .child(t("lobby.matchmaker.explain.ratingNote")),
                            ),
                    )
                    // 2. Why nothing starts yet
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(colors.space(2))
                            .child(
                                div()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(t("lobby.matchmaker.explain.stuckTitle")),
                            )
                            .child(div().flex().flex_wrap().gap(colors.space(2)).children(
                                EXPLAINER_BLOCKERS.iter().map(|&(title_key, body_key)| {
                                    div()
                                        .flex_1()
                                        .min_w(px(180.))
                                        .p(colors.space(3))
                                        .bg(colors.surface_raised)
                                        .border_1()
                                        .border_color(colors.border)
                                        .rounded(colors.radius("sm"))
                                        .flex()
                                        .flex_col()
                                        .gap(px(4.))
                                        .child(
                                            div()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .child(t(title_key)),
                                        )
                                        .child(
                                            div()
                                                .text_size(px(12.))
                                                .text_color(colors.muted)
                                                .child(t(body_key)),
                                        )
                                }),
                            ))
                            .child(
                                div()
                                    .text_size(px(12.))
                                    .text_color(colors.muted)
                                    .child(t("lobby.matchmaker.explain.stuckWait")),
                            ),
                    )
                    // 3. The queues right now
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(colors.space(2))
                            .child(
                                div()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(t("lobby.matchmaker.explain.queuesTitle")),
                            )
                            .child(if self.queues.is_empty() {
                                div()
                                    .text_size(px(12.))
                                    .text_color(colors.muted)
                                    .child(t("lobby.matchmaker.explain.noQueues"))
                                    .into_any_element()
                            } else {
                                div()
                                    .border_1()
                                    .border_color(colors.border)
                                    .rounded(colors.radius("sm"))
                                    .overflow_hidden()
                                    .flex()
                                    .flex_col()
                                    .child(
                                        div()
                                            .px(colors.space(3))
                                            .py(colors.space(2))
                                            .bg(colors.surface_raised)
                                            .border_b_1()
                                            .border_color(colors.border)
                                            .flex()
                                            .text_size(px(12.))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .child(t("lobby.matchmaker.explain.colQueue")),
                                            )
                                            .child(
                                                div().flex_1().child(t(
                                                    "lobby.matchmaker.explain.colWaiting",
                                                )),
                                            )
                                            .child(
                                                div()
                                                    .w(px(110.))
                                                    .child(t("lobby.matchmaker.explain.colNext")),
                                            ),
                                    )
                                    .children(self.queues.iter().map(|queue| {
                                        let needed = players_per_match(queue);
                                        let enough = queue.num_players >= needed;
                                        div()
                                            .px(colors.space(3))
                                            .py(colors.space(2))
                                            .border_b_1()
                                            .border_color(colors.border)
                                            .flex()
                                            .text_size(px(12.))
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .child(queue_title(queue)),
                                            )
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .text_color(if enough {
                                                        colors.ok
                                                    } else {
                                                        colors.text
                                                    })
                                                    .child(t_args(
                                                        "lobby.matchmaker.explain.waiting",
                                                        &[
                                                            (
                                                                "waiting",
                                                                &queue.num_players.to_string(),
                                                            ),
                                                            ("players", &needed.to_string()),
                                                        ],
                                                    )),
                                            )
                                            .child(div().w(px(110.)).child(format_clock_duration(
                                                seconds_until(queue, now),
                                            )))
                                    }))
                                    .into_any_element()
                            }),
                    )
                    // 4. Fixed settings
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(colors.space(2))
                            .child(
                                div()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(t("lobby.matchmaker.explain.settingsTitle")),
                            )
                            .child(div().flex().flex_wrap().gap(colors.space(1)).children(
                                EXPLAINER_SETTINGS.iter().map(|&key| {
                                    div()
                                        .px(colors.space(2))
                                        .py(px(4.))
                                        .bg(colors.surface_raised)
                                        .border_1()
                                        .border_color(colors.border)
                                        .rounded(colors.radius("pill"))
                                        .text_size(px(12.))
                                        .child(format!("✓ {}", t(key)))
                                }),
                            )),
                    ),
            )
            .child(
                div()
                    .flex()
                    .justify_between()
                    .gap(colors.space(2))
                    .child(
                        crate::controls::button("explainer-wiki")
                            .h(px(32.))
                            .label(t("lobby.matchmaker.explain.wiki"))
                            .on_click(|_, _, cx| cx.open_url(MATCHMAKER_WIKI)),
                    )
                    .child(
                        crate::controls::button("explainer-close")
                            .primary()
                            .h(px(32.))
                            .label(t("lobby.matchmaker.explain.close"))
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    ),
            )
    }
}
