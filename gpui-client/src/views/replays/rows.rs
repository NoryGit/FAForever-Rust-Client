use std::rc::Rc;

use crate::menu::AccessibleMenu;
use faf_domain::state::replays::{OnlineLookup, ReplayDownloadStatus};
use gpui_kit::component::menu::{ContextMenuExt, PopupMenuItem};
use gpui_kit::component::tooltip::Tooltip;

use super::*;
use crate::views::player_menu::PlayerMenu;

#[derive(Clone)]
pub(super) enum ReplayItem {
    Online(VaultReplay),
    Local(LocalReplay),
    Live(Game),
}

impl ReplayItem {
    pub fn title(&self) -> &str {
        match self {
            Self::Online(replay) => &replay.title,
            Self::Local(replay) => search::local_title(replay),
            Self::Live(game) => &game.title,
        }
    }

    pub fn uid(&self) -> Option<i32> {
        match self {
            Self::Online(replay) => Some(replay.uid),
            Self::Local(replay) => replay.uid,
            Self::Live(game) => Some(game.id),
        }
    }

    pub fn path(&self) -> Option<&str> {
        match self {
            Self::Local(replay) => Some(&replay.path),
            _ => None,
        }
    }

    pub fn game_map(&self) -> &str {
        match self {
            Self::Online(replay) => &replay.map,
            Self::Local(replay) => &replay.map,
            Self::Live(game) => &game.map,
        }
    }

    pub fn mod_name(&self) -> &str {
        match self {
            Self::Online(replay) => &replay.mod_name,
            Self::Local(replay) => &replay.mod_name,
            Self::Live(game) => &game.mod_name,
        }
    }

    pub fn rating(&self) -> Option<i32> {
        match self {
            Self::Online(replay) => replay.average_rating,
            Self::Local(replay) => replay.average_rating,
            Self::Live(game) => (game.average_rating > 0).then_some(game.average_rating),
        }
    }

    pub fn length(&self) -> Option<i32> {
        match self {
            Self::Online(replay) => replay.game_duration_seconds.or(replay.duration_seconds),
            Self::Local(replay) => replay.duration_seconds,
            Self::Live(game) => game
                .launched_at
                .filter(|started| *started > 0)
                .map(|timestamp| now_seconds().saturating_sub(timestamp.into()) as i32),
        }
    }

    pub(super) fn timestamp(&self) -> Option<i64> {
        match self {
            Self::Online(replay) => crate::datetime::parse_instant(&replay.start_time),
            Self::Local(replay) => {
                let timestamp = search::local_timestamp(replay);
                (timestamp > 0).then_some(i64::from(timestamp))
            }
            Self::Live(game) => game
                .launched_at
                .filter(|started| *started > 0)
                .map(i64::from),
        }
    }

    fn age(&self) -> Option<String> {
        let started = self.timestamp()?;
        if matches!(self, Self::Live(_)) {
            return Some(crate::datetime::time(started));
        }
        let seconds = now_seconds().saturating_sub(started.max(0) as u64);
        if seconds < 60 {
            return Some(t("replays.card.justNow"));
        }
        if seconds >= 7 * 86_400 {
            return Some(crate::datetime::short_date(started));
        }
        let elapsed = elapsed_text(seconds);
        Some(t_args("replays.card.ago", &[("duration", &elapsed)]))
    }

    /// How long ago a live game started, "0m" in its first minute
    /// (`liveReplayAgeLabel`).
    fn running_since(&self) -> Option<String> {
        let elapsed = elapsed_text(self.length()?.max(0) as u64);
        Some(t_args("replays.card.ago", &[("duration", &elapsed)]))
    }

    pub fn player_count(&self) -> i32 {
        match self {
            Self::Online(replay) => replay
                .teams
                .iter()
                .filter(|team| team.team >= 0)
                .map(|team| team.players.len() as i32)
                .sum(),
            Self::Local(replay) => search::local_player_count(replay),
            Self::Live(game) => live::lineup_count(game),
        }
    }

    pub fn watchable(&self) -> bool {
        match self {
            Self::Online(replay) => replay.replay_available,
            Self::Local(replay) => replay.watchable,
            Self::Live(game) => live::delay(game) == 0,
        }
    }

    pub fn watch(&self) -> ReplayCommand {
        match self {
            Self::Online(replay) => ReplayCommand::WatchVault { uid: replay.uid },
            Self::Local(replay) => ReplayCommand::OpenFile {
                path: replay.path.clone(),
            },
            Self::Live(game) => ReplayCommand::WatchLive(live_target(game)),
        }
    }

    pub(super) fn identity(&self) -> String {
        match self {
            Self::Online(replay) => format!("online-{}", replay.uid),
            Self::Local(replay) => format!("local-{}", replay.path),
            Self::Live(game) => format!("live-{}", game.id),
        }
    }

    pub fn preview_data(&self, state: &AppState, maps: &MapIndex) -> PreviewData {
        self.preview_data_indexed(state, maps, None)
    }

    pub(super) fn preview_data_indexed(
        &self,
        state: &AppState,
        maps: &MapIndex,
        local_by_uid: Option<&HashMap<i32, usize>>,
    ) -> PreviewData {
        let mut map = self.game_map().to_owned();
        let mut small = None;
        let mut large = None;
        let mut resolving = false;
        if let Self::Online(replay) = self {
            if incomplete_vault_map(&map) {
                let local = match local_by_uid {
                    Some(index) => index
                        .get(&replay.uid)
                        .and_then(|&ix| state.replays.local.get(ix))
                        .filter(|local| !incomplete_vault_map(&local.map)),
                    None => state.replays.local.iter().find(|local| {
                        local.uid == Some(replay.uid) && !incomplete_vault_map(&local.map)
                    }),
                };
                if let Some(local) = local {
                    map.clone_from(&local.map);
                }
            }
            if let Some(resolved) = state
                .replays
                .resolved_maps
                .get(&replay.uid)
                .filter(|resolved| incomplete_vault_map(&map) && !resolved.is_empty())
            {
                map.clone_from(resolved);
            }
            resolving = generated_placeholder(&map)
                && replay.replay_available
                && replay.uid > 0
                && !state.replays.resolved_maps.contains_key(&replay.uid)
                && state.auth.mode != AuthMode::Offline;
            if !replay.map_thumbnail_url.is_empty() {
                small = Some(replay.map_thumbnail_url.clone());
            }
        }
        let is_coop = self.mod_name().trim().eq_ignore_ascii_case("coop");
        let mission = if is_coop {
            let name = map
                .rsplit(['/', '\\'])
                .find(|part| !part.is_empty())
                .unwrap_or(&map);
            state
                .coop
                .missions
                .iter()
                .find(|mission| {
                    mission.map_folder_name.eq_ignore_ascii_case(name)
                        || mission.name.eq_ignore_ascii_case(&map)
                })
                .or_else(|| {
                    (map.trim().is_empty() || map.eq_ignore_ascii_case("unknown map"))
                        .then(|| coop_by_title(self.title(), &state.coop.missions))
                        .flatten()
                })
        } else {
            None
        };
        let mut label = if let Some(mission) = mission {
            map.clone_from(&mission.map_folder_name);
            small = Some(mission.thumbnail_url_small.clone());
            large = Some(mission.thumbnail_url_large.clone());
            mission.name.clone()
        } else if is_coop && (map.trim().is_empty() || map.eq_ignore_ascii_case("unknown map")) {
            t("replays.map.coopMission")
        } else if map.is_empty() {
            t(if matches!(self, Self::Local(_)) {
                "replays.local.mapUnavailable"
            } else {
                "replays.list.mapUnavailable"
            })
        } else {
            maps.display_name(&map).to_owned()
        };
        if matches!(self, Self::Live(_)) {
            if let Some(size) = map_size(&map, maps) {
                label = format!("{label} ({size})");
            }
        }
        PreviewData {
            map,
            label,
            small,
            large,
            resolving,
        }
    }
}

fn coop_by_title<'a>(title: &str, missions: &'a [CoopMission]) -> Option<&'a CoopMission> {
    let title = comparable_title(title);
    let mut best = None;
    for mission in missions {
        let name = comparable_title(&mission.name);
        if !name.is_empty() && name == title {
            return Some(mission);
        }
        let length = name.chars().count();
        if length >= 5
            && title.contains(&name)
            && best.is_none_or(|(best_length, _)| length > best_length)
        {
            best = Some((length, mission));
        }
    }
    best.map(|(_, mission)| mission)
}

fn comparable_title(value: &str) -> String {
    value
        .split(|ch: char| !ch.is_alphanumeric())
        .filter(|part| !part.is_empty())
        .map(str::to_lowercase)
        .collect::<Vec<_>>()
        .join(" ")
}

fn map_size(map: &str, maps: &MapIndex) -> Option<String> {
    if let Some(decoded) = faf_domain::protocol::map_generator_name::decode(map) {
        return Some(t_args(
            "common.kilometres",
            &[("size", &decoded.size_km().to_string())],
        ));
    }
    let map = maps.find(map)?;
    if map.width <= 0 || map.height <= 0 {
        return None;
    }
    let km = |units: i32| {
        let value = format!("{:.2}", f64::from(units) / 51.2);
        value.trim_end_matches('0').trim_end_matches('.').to_owned()
    };
    Some(if map.width == map.height {
        t_args("common.kilometres", &[("size", &km(map.width))])
    } else {
        t_args(
            "common.kilometresArea",
            &[("width", &km(map.width)), ("height", &km(map.height))],
        )
    })
}

#[derive(Clone)]
pub(super) struct PreviewData {
    pub resolving: bool,
    pub map: String,
    pub label: String,
    small: Option<String>,
    large: Option<String>,
}

impl PreviewData {
    pub fn image(
        &self,
        art: &mut PreviewCache,
        core: &Entity<Core>,
        maps: &MapIndex,
        large: bool,
        cx: &mut App,
    ) -> AnyElement {
        art.image_with_urls(
            core,
            maps,
            &self.map,
            large,
            (self.small.as_deref(), self.large.as_deref()),
            cx,
        )
    }
}

impl PreviewData {
    /// The map behind the detail's title (`.replay-detail-hero-image`).
    pub fn backdrop(
        &self,
        art: &mut PreviewCache,
        core: &Entity<Core>,
        maps: &MapIndex,
        cx: &mut App,
    ) -> AnyElement {
        art.backdrop_with_urls(
            core,
            maps,
            &self.map,
            (self.small.as_deref(), self.large.as_deref()),
            cx,
        )
    }
}

pub(super) fn live_target(game: &Game) -> LiveReplayTarget {
    LiveReplayTarget {
        uid: game.id,
        map: game.map.clone(),
        mod_name: game.mod_name.clone(),
    }
}

/// A stretch of time in its largest units: "12m", "1h 5m", "3d".
pub(super) fn elapsed_text(seconds: u64) -> String {
    let minutes = seconds / 60;
    if minutes < 60 {
        t_args("duration.minutes", &[("minutes", &minutes.to_string())])
    } else if minutes < 1440 {
        t_args(
            "duration.hoursMinutes",
            &[
                ("hours", &(minutes / 60).to_string()),
                ("minutes", &(minutes % 60).to_string()),
            ],
        )
    } else {
        t_args("duration.days", &[("days", &(minutes / 1440).to_string())])
    }
}

struct CardActions<'a> {
    busy: bool,
    tracking: Option<&'a LiveReplayTracking>,
}

const CARD_MIN_WIDTH: f32 = 500.;
const CARD_GAP: f32 = 10.;
/// `.content-inner`'s padding on both sides, 22 px each at 900 px and below.
fn page_horizontal_padding(viewport: f32) -> f32 {
    if viewport <= 900. {
        44.
    } else {
        56.
    }
}

fn card_columns(viewport: f32, rail: f32) -> usize {
    let width =
        viewport - rail - page_horizontal_padding(viewport) - f32::from(crate::scrollbars::GUTTER);
    if viewport <= 700. {
        return 1;
    }
    ((width + CARD_GAP) / (CARD_MIN_WIDTH + CARD_GAP))
        .floor()
        .max(1.) as usize
}

impl ReplaysView {
    fn row_keys(&self, cx: &App) -> Vec<String> {
        self.core.read(cx).read(|state| {
            self.displayed
                .iter()
                .filter_map(|&index| match self.source {
                    ReplaysSection::Online => state
                        .replays
                        .vault
                        .get(index)
                        .map(|replay| format!("online-{}", replay.uid)),
                    ReplaysSection::Local => state
                        .replays
                        .local
                        .get(index)
                        .map(|replay| format!("local-{}", replay.path)),
                    ReplaysSection::Live => state
                        .lobby
                        .live_games
                        .get(index)
                        .map(|game| format!("live-{}", game.id)),
                })
                .collect()
        })
    }

    fn render_row(
        &mut self,
        row: usize,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let tiles = self.layout == CustomGameView::Tiles;
        let (busy, tracking, entries) = self.core.read(cx).read(|state| {
            let entries = self
                .grid
                .row(row)
                .filter_map(|index| {
                    let &index = self.displayed.get(index)?;
                    let item = match self.source {
                        ReplaysSection::Online => {
                            ReplayItem::Online(state.replays.vault.get(index)?.clone())
                        }
                        ReplaysSection::Local => {
                            ReplayItem::Local(state.replays.local.get(index)?.clone())
                        }
                        ReplaysSection::Live => {
                            ReplayItem::Live(state.lobby.live_games.get(index)?.clone())
                        }
                    };
                    let group = if tiles || self.source == ReplaysSection::Live {
                        None
                    } else {
                        let group_by_day = self.groups_by_day();
                        let previous = row
                            .checked_sub(1)
                            .and_then(|row| self.displayed.get(row))
                            .copied();
                        let day = |index: usize| {
                            let time = match self.source {
                                ReplaysSection::Online => crate::datetime::parse_instant(
                                    &state.replays.vault.get(index)?.start_time,
                                ),
                                ReplaysSection::Local => Some(
                                    search::local_timestamp(state.replays.local.get(index)?).into(),
                                )
                                .filter(|timestamp| *timestamp > 0),
                                ReplaysSection::Live => None,
                            };
                            time.map(crate::datetime::short_date)
                        };
                        let date = day(index);
                        result_group(row, group_by_day, date.clone(), previous.and_then(day)).map(
                            |label| {
                                let rows = &self.displayed[row..];
                                let count = if group_by_day {
                                    rows.iter().take_while(|&&index| day(index) == date).count()
                                } else {
                                    rows.len()
                                };
                                (label, count)
                            },
                        )
                    };
                    let preview =
                        item.preview_data_indexed(state, &self.maps, Some(&self.local_by_uid));
                    let mut lookup = None;
                    let teams = if tiles {
                        let online =
                            item.uid()
                                .and_then(|id| match state.replays.online_lookups.get(&id) {
                                    Some(OnlineLookup::Found(replay)) => Some(replay.as_ref()),
                                    None if matches!(item, ReplayItem::Live(_)) => {
                                        lookup = Some(id);
                                        None
                                    }
                                    _ => None,
                                });
                        let local = match &item {
                            ReplayItem::Online(replay) => self
                                .local_by_uid
                                .get(&replay.uid)
                                .and_then(|&ix| state.replays.local.get(ix)),
                            _ => None,
                        };
                        roster::lineup(&item, online, local)
                    } else {
                        Vec::new()
                    };
                    Some((item, preview, teams, lookup, group))
                })
                .collect::<Vec<_>>();
            (
                matches!(state.replays.status, ReplayStatus::Connecting { .. }),
                state.replays.live_tracking.clone(),
                entries,
            )
        });
        let mut cards = Vec::with_capacity(entries.len());
        for (item, preview, teams, lookup, group) in entries {
            if let Some(uid) = lookup.filter(|uid| self.live.asked.insert(*uid)) {
                self.live.queue_lookup(uid, cx);
            }
            let actions = CardActions {
                busy,
                tracking: tracking.as_ref(),
            };
            if tiles {
                cards.push(self.card(item, preview, teams, actions, cx));
            } else {
                let row = self.table_row(item, preview, actions, cx);
                return div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .children(group.map(|(label, count)| {
                        let colors = tokens(cx);
                        div()
                            .flex()
                            .items_end()
                            .justify_between()
                            .min_h(px(30.))
                            .px(px(12.))
                            .pt(px(10.))
                            .pb(px(6.))
                            .border_b_1()
                            .border_color(colors.border)
                            .text_size(px(11.))
                            .child(
                                div()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(label.to_uppercase()),
                            )
                            .child(
                                div()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(colors.subtle)
                                    .child(crate::i18n::t_count(
                                        "replays.list.count",
                                        count as i64,
                                    )),
                            )
                    }))
                    .child(row)
                    .into_any_element();
            }
        }
        self.grid.row_element(cards, cx).into_any_element()
    }

    /// Whether the rows stand under the day they were played on.
    fn groups_by_day(&self) -> bool {
        match self.source {
            ReplaysSection::Online => {
                self.online_query.sort_by
                    == faf_domain::protocol::replay_query::ReplaySortField::StartTime
            }
            ReplaysSection::Local => self.local_filters.sort().0 == 0,
            ReplaysSection::Live => false,
        }
    }

    fn table_row(
        &mut self,
        item: ReplayItem,
        preview: PreviewData,
        actions: CardActions<'_>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let colors = tokens(cx).clone();
        let id = item.identity();
        let watched = self.watched.read(cx).contains(&item);
        let title = if item.title().is_empty() {
            preview.label.clone()
        } else {
            item.title().to_owned()
        };
        let empty = || t("common.notAvailable");
        let live = matches!(item, ReplayItem::Live(_));
        let map = preview.image(&mut self.art, &self.core, &self.maps, false, cx);
        let map = div()
            .size(px(if live { 44. } else { 38. }))
            .overflow_hidden()
            .bg(colors.bg)
            .border_1()
            .border_color(colors.border)
            .rounded(colors.radius("sm"))
            .child(map)
            .into_any_element();
        let name = replay_cell(
            title.clone(),
            Some(match &item {
                ReplayItem::Live(game) => {
                    let kind = live::game_type_label(&game.game_type);
                    format!("{} \u{b7} {kind}", preview.label)
                }
                _ => preview.label,
            }),
            px(if live { 13. } else { 14. }),
            &colors,
        );
        let time = item
            .timestamp()
            .map(crate::datetime::time)
            .unwrap_or_else(empty);
        let player_count = item.player_count();
        // The winner under the count with results shown, as the web list does.
        let winner = match &item {
            ReplayItem::Online(replay) if self.show_results => roster::winner_summary(replay),
            _ => None,
        };
        let players = match &item {
            ReplayItem::Live(game) => div()
                .flex()
                .items_baseline()
                .gap(px(3.))
                .child(
                    div()
                        .text_size(px(14.))
                        .font_weight(FontWeight::BOLD)
                        .child(player_count.to_string()),
                )
                .child(
                    div()
                        .text_size(px(11.))
                        .text_color(colors.muted)
                        .child(format!("/ {}", game.max_players)),
                )
                .into_any_element(),
            _ => replay_cell(
                if player_count > 0 {
                    player_count.to_string()
                } else {
                    empty()
                },
                winner,
                px(13.),
                &colors,
            ),
        };
        let rating = item
            .rating()
            .map(|value| value.to_string())
            .unwrap_or_else(empty);
        let rating = if live {
            div()
                .truncate()
                .text_size(px(12.))
                .child(rating)
                .into_any_element()
        } else {
            replay_cell(rating, None, px(13.), &colors)
        };
        let cells = if let ReplayItem::Live(game) = &item {
            let watch = self.card_watch(&item, &id, &actions, false, cx);
            let mods = live_mods(game);
            let mods = div()
                .min_w_0()
                .child(
                    div().flex().child(
                        div()
                            .max_w_full()
                            .truncate()
                            .px(px(6.))
                            .py(px(2.))
                            .rounded(colors.radius("sm"))
                            .bg(colors.surface_hover)
                            .text_size(px(11.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(live::mod_label(item.mod_name())),
                    ),
                )
                .child(
                    div()
                        .mt(px(2.))
                        .truncate()
                        .text_size(px(11.))
                        .text_color(colors.muted)
                        .child(mods),
                )
                .into_any_element();
            [
                map,
                replay_cell(time, item.length().map(duration_text), px(12.), &colors),
                name,
                players,
                rating,
                host_cell(game, &self.core, &colors, cx),
                mods,
                watch,
            ]
        } else {
            let mark = list_action("replay-row-watched", "eye", &colors)
                .when(watched, |button| {
                    button.text_color(colors.text).border_color(colors.text)
                })
                .toggled(watched)
                .tooltip(t(watched::label(watched)))
                .accessibility_label(watched::aria(watched, item.title()))
                .on_click({
                    let item = item.clone();
                    cx.listener(move |view, _, _, cx| {
                        cx.stop_propagation();
                        view.watched
                            .update(cx, |marks, cx| marks.set(&item, !watched, cx));
                    })
                });
            // The web's order: play, save, mark, then delete.
            let play = list_action("replay-row-play", "play", &colors)
                .tooltip(crate::i18n::label("replays.detail.watch"))
                .accessibility_label(t_args("replays.list.watchAria", &[("name", item.title())]))
                .disabled(actions.busy)
                .on_click({
                    let item = item.clone();
                    cx.listener(move |view, _, _, cx| {
                        cx.stop_propagation();
                        view.row_click = None;
                        if !view.playback_busy(cx) {
                            view.watched
                                .update(cx, |marks, cx| marks.set(&item, true, cx));
                            view.send(item.watch(), cx);
                        }
                    })
                });
            let mut action_row = div()
                .id("replay-list-actions")
                .role(Role::Group)
                .aria_label(crate::i18n::label("replays.list.actionsAria"))
                .flex()
                .flex_none()
                .items_center()
                .gap(px(4.))
                .when(item.watchable(), |row| row.child(play));
            let (mod_detail, duration, duration_detail, status, status_detail) = match &item {
                ReplayItem::Online(replay) => {
                    let uid = replay.uid;
                    if replay.replay_available {
                        let downloading = self.core.read(cx).read(|state| matches!(
                            &state.replays.download_status,
                            ReplayDownloadStatus::Downloading { uid: running, .. } if *running == uid
                        ));
                        action_row = action_row.child(
                            list_action("replay-row-download", "download", &colors)
                                .tooltip(crate::i18n::label("replays.detail.download"))
                                .accessibility_label(t_args(
                                    "replays.list.downloadAria",
                                    &[("name", &title)],
                                ))
                                .disabled(downloading)
                                .on_click(cx.listener(move |view, _, _, cx| {
                                    cx.stop_propagation();
                                    view.send(ReplayCommand::DownloadVault { uid }, cx);
                                })),
                        );
                    }
                    action_row = action_row.child(mark);
                    (
                        replay
                            .reviews_count
                            .filter(|count| *count > 0)
                            .and_then(|count| {
                                replay
                                    .reviews_average
                                    .map(|rating| format!("\u{2605} {rating:.1} ({count})"))
                            }),
                        replay
                            .game_duration_seconds
                            .map(duration_text)
                            .unwrap_or_else(empty),
                        replay.duration_seconds.map_or_else(
                            || t("replays.list.realTimeUnavailable"),
                            |seconds| {
                                t_args(
                                    "replays.list.realTimeSuffix",
                                    &[("duration", &duration_text(seconds))],
                                )
                            },
                        ),
                        (!replay.replay_available)
                            .then(|| (t("replays.list.processing"), colors.color("warn-text"))),
                        format!("#{uid}"),
                    )
                }
                ReplayItem::Local(replay) => {
                    let name = title.clone();
                    let row = item.clone();
                    action_row = action_row.child(mark).child(
                        list_action("replay-row-delete", "close", &colors)
                            .tooltip(crate::i18n::label("replays.local.delete"))
                            .accessibility_label(t_args(
                                "replays.local.deleteAria",
                                &[("name", &name)],
                            ))
                            .on_click(cx.listener(move |view, _, window, cx| {
                                cx.stop_propagation();
                                view.row_click = None;
                                detail::open_for_delete(
                                    view.core.clone(),
                                    view.watched.clone(),
                                    row.clone(),
                                    window,
                                    cx,
                                );
                            })),
                    );
                    let recorder = if replay.recorder.is_empty() {
                        t("replays.local.noRecorder")
                    } else {
                        replay.recorder.clone()
                    };
                    let replay_id = replay
                        .uid
                        .filter(|uid| *uid > 0)
                        .map_or_else(|| t("replays.local.noReplayId"), |uid| format!("#{uid}"));
                    (
                        Some(if replay.sim_mods.is_empty() {
                            t("replays.local.noSimMods")
                        } else {
                            crate::i18n::t_count(
                                "replays.local.simModCount",
                                replay.sim_mods.len() as i64,
                            )
                        }),
                        replay
                            .duration_seconds
                            .map(duration_text)
                            .unwrap_or_else(empty),
                        t(if replay.duration_seconds.is_some() {
                            "replays.local.realTime"
                        } else {
                            "replays.local.notRecorded"
                        }),
                        local_status_tone(replay.status, &colors)
                            .map(|tone| (t(search::local_status_label(replay.status)), tone)),
                        format!(
                            "{recorder} \u{b7} {} \u{b7} {replay_id}",
                            vault::format_bytes(replay.file_size_bytes)
                        ),
                    )
                }
                ReplayItem::Live(_) => unreachable!(),
            };
            // A replay that can be watched is the normal case and says
            // nothing about it; only one that cannot spells it out.
            let spoken = match &status {
                Some((status, _)) => format!("{status}, {status_detail}"),
                None => status_detail.clone(),
            };
            let detail_hint = status_detail.clone();
            let summary = div()
                .id("replay-list-status")
                .role(Role::Label)
                .aria_value(spoken)
                .flex_1()
                .min_w_0()
                .text_size(px(11.))
                .text_color(colors.muted)
                .tooltip(move |window, cx| Tooltip::new(detail_hint.clone()).build(window, cx))
                .children(status.map(|(status, tone)| {
                    div()
                        .truncate()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(tone)
                        .child(status)
                }))
                .child(div().truncate().child(status_detail));
            // The day over the rows says the date already.
            let age = match &item {
                ReplayItem::Online(_) if self.groups_by_day() => None,
                _ => item.age(),
            };
            [
                map,
                name,
                div()
                    .min_w_0()
                    .child(
                        div()
                            .truncate()
                            .text_size(px(12.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(colors.muted)
                            .child(live::mod_label(item.mod_name())),
                    )
                    .children(mod_detail.map(|text| replay_detail(text, &colors)))
                    .into_any_element(),
                replay_cell(time, age, px(12.), &colors),
                players,
                rating,
                replay_cell(duration, Some(duration_detail), px(12.), &colors),
                div()
                    .flex()
                    .items_center()
                    .gap(colors.space(2))
                    .child(summary)
                    .child(action_row)
                    .into_any_element(),
            ]
        };
        let (order, fit) = self.column_layout(cx);
        let frame = self.column_frame();
        let mut cells = cells.map(Some);
        let pointer = item.clone();
        let key = item.clone();
        let accessible = cx.weak_entity();
        div()
            .id(SharedString::from(id))
            .role(Role::ListItem)
            .aria_label(t_args("replays.detail.aria", &[("name", &title)]))
            .tab_index(0)
            .flex()
            .relative()
            .min_h(px(if live { 62. } else { 52. }))
            .py(px(6.))
            .px(px(frame.padding))
            .gap(px(frame.gap))
            .items_center()
            .border_b_1()
            .border_color(colors.border)
            // `.replay-list-row.watched`: a line inside the row and a tint.
            .when(watched, |row| {
                row.bg(colors.text.opacity(0.05)).child(
                    div()
                        .absolute()
                        .inset_0()
                        .border_1()
                        .border_color(colors.text),
                )
            })
            .hover(|style| style.bg(colors.surface_raised))
            .focus_visible(|style| style.bg(colors.surface_raised))
            .cursor_pointer()
            .on_click(cx.listener(move |view, event: &ClickEvent, window, cx| {
                view.row_click = None;
                if event.click_count() > 1 {
                    if pointer.watchable() && !view.playback_busy(cx) {
                        view.watched
                            .update(cx, |marks, cx| marks.set(&pointer, true, cx));
                        view.send(pointer.watch(), cx);
                    } else {
                        view.open_detail(pointer.clone(), window, cx);
                    }
                } else if event.is_keyboard() || matches!(pointer, ReplayItem::Live(_)) {
                    view.open_detail(pointer.clone(), window, cx);
                } else {
                    let pointer = pointer.clone();
                    view.row_click = Some(cx.spawn_in(window, async move |view, cx| {
                        cx.background_executor()
                            .timer(std::time::Duration::from_millis(500))
                            .await;
                        let _ = view.update_in(cx, |view, window, cx| {
                            view.open_detail(pointer, window, cx)
                        });
                    }));
                }
            }))
            .on_key_down(cx.listener(move |view, event: &KeyDownEvent, window, cx| {
                if !event.keystroke.modifiers.modified()
                    && matches!(event.keystroke.key.as_str(), "enter" | "space")
                {
                    view.open_detail(key.clone(), window, cx);
                    cx.stop_propagation();
                }
            }))
            .on_a11y_action(AccessibleAction::Click, move |_, window, cx| {
                let item = item.clone();
                let _ = accessible.update(cx, |view, cx| view.open_detail(item, window, cx));
            })
            .children(order.into_iter().map(|column| {
                div()
                    .flex_none()
                    .w(px(fit.drawn[column] as f32))
                    .px(px(frame.cell))
                    .min_w_0()
                    .overflow_hidden()
                    .children(cells[column].take())
            }))
            .into_any_element()
    }

    fn card(
        &mut self,
        item: ReplayItem,
        preview: PreviewData,
        teams: Vec<roster::Team>,
        actions: CardActions<'_>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let colors = tokens(cx).clone();
        let id = item.identity();
        let is_live = matches!(item, ReplayItem::Live(_));
        let watched = self.watched.read(cx).contains(&item);
        let primary = self.card_watch(&item, &id, &actions, true, cx);

        let title = if item.title().is_empty() {
            item.uid().map_or_else(
                || t("common.notAvailable"),
                |uid| t_args("replays.starting.unnamed", &[("uid", &uid.to_string())]),
            )
        } else {
            item.title().to_owned()
        };
        let image = preview.image(&mut self.art, &self.core, &self.maps, false, cx);
        let click = Rc::new(item);
        let pointer = Rc::clone(&click);
        let keyboard = Rc::clone(&click);
        let accessibility_item = Rc::clone(&click);
        let accessible = cx.weak_entity();
        let watched_border = colors.text;
        let card = div()
            .id(SharedString::from(id))
            .role(Role::ListItem)
            .aria_label(t_args("replays.detail.aria", &[("name", &title)]))
            .tab_index(0)
            .w_full()
            .min_w_0()
            .overflow_hidden()
            .flex()
            .items_stretch()
            .gap(colors.space(3))
            .min_h(px(220.))
            .p(colors.space(3))
            .border_1()
            .border_color(if watched {
                watched_border
            } else {
                colors.border
            })
            .rounded(colors.radius("lg"))
            .bg(if watched {
                colors.surface_raised.blend(colors.text.opacity(0.05))
            } else {
                colors.surface
            })
            .cursor_pointer()
            .hover(move |style| {
                style.border_color(if watched {
                    watched_border
                } else {
                    colors.border_strong
                })
            })
            .focus_visible(|style| style.border_color(colors.accent))
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                if event.click_count() > 1 && pointer.watchable() && !this.playback_busy(cx) {
                    this.watched
                        .update(cx, |marks, cx| marks.set(&pointer, true, cx));
                    this.send(pointer.watch(), cx);
                } else {
                    this.open_detail((*pointer).clone(), window, cx);
                }
            }))
            .on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                if !event.keystroke.modifiers.modified()
                    && matches!(event.keystroke.key.as_str(), "enter" | "space")
                {
                    this.open_detail((*keyboard).clone(), window, cx);
                    cx.stop_propagation();
                }
            }))
            .on_a11y_action(AccessibleAction::Click, move |_, window, cx| {
                let item = (*accessibility_item).clone();
                let _ = accessible.update(cx, |this, cx| this.open_detail(item, window, cx));
            });
        let count = click.player_count();
        let rating = click.rating();
        let additional = {
            // The web card's fact grid (`ReplayMetaGrid`): an icon and a value
            // each, the label on hover and for screen readers. The date shows
            // the time of day on hover; the cell has no room for both.
            let started = click.timestamp();
            let (real, game) = match click.as_ref() {
                ReplayItem::Online(replay) => {
                    (replay.duration_seconds, replay.game_duration_seconds)
                }
                ReplayItem::Local(replay) => (replay.duration_seconds, None),
                ReplayItem::Live(_) => (None, None),
            };
            let mut host = None;
            let facts = if let ReplayItem::Live(game) = click.as_ref() {
                // `LiveReplayCards.tsx`: only what is known, the host last
                // across both columns.
                let mods = game.sim_mods.len();
                host = (!game.host.is_empty()).then(|| {
                    (
                        "crown",
                        "replays.column.host",
                        Some(game.host.clone()),
                        None,
                    )
                });
                let mut facts = vec![
                    (
                        "users",
                        "replays.card.players",
                        Some(format!("{count} / {}", game.max_players)),
                        None,
                    ),
                    (
                        "clock",
                        "replays.column.started",
                        Some(
                            click
                                .running_since()
                                .unwrap_or_else(|| t("replays.live.startUnavailable")),
                        ),
                        started.map(crate::datetime::short_date_time),
                    ),
                ];
                if let Some(rating) = rating {
                    facts.push((
                        "activity",
                        "replays.card.averageRating",
                        Some(format!("~{rating}")),
                        None,
                    ));
                }
                facts.push((
                    "mods",
                    "replays.card.featuredMod",
                    Some(live::mod_label(click.mod_name())),
                    None,
                ));
                facts.push((
                    "play",
                    "replays.live.gameType",
                    Some(live::game_type_label(&game.game_type)),
                    None,
                ));
                if mods > 0 {
                    let names: Vec<_> = game.sim_mods.values().cloned().collect();
                    facts.push((
                        "mods",
                        "replays.detail.simMods",
                        Some(crate::i18n::t_count(
                            "replays.live.simModCount",
                            mods as i64,
                        )),
                        Some(names.join(", ")),
                    ));
                }
                facts
            } else {
                vec![
                    (
                        "users",
                        "replays.card.players",
                        Some(count.to_string()),
                        None,
                    ),
                    (
                        "calendar",
                        "replays.card.played",
                        started.map(crate::datetime::short_date),
                        started.map(crate::datetime::short_date_time),
                    ),
                    (
                        "mods",
                        "replays.card.featuredMod",
                        (!click.mod_name().is_empty()).then(|| live::mod_label(click.mod_name())),
                        None,
                    ),
                    (
                        "activity",
                        "replays.card.averageRating",
                        rating.map(|rating| format!("~{rating}")),
                        None,
                    ),
                    (
                        "hourglass",
                        "replays.card.gameTime",
                        game.map(duration_text),
                        None,
                    ),
                    (
                        "clock",
                        "replays.card.realTime",
                        real.map(duration_text),
                        None,
                    ),
                ]
            };
            let card_id = click.identity();
            let render_fact = |ix: usize,
                               (glyph, label, value, detail): (
                &str,
                &str,
                Option<String>,
                Option<String>,
            )| {
                let name = t(label);
                let tip = match detail {
                    Some(detail) => format!("{name}: {detail}"),
                    None => name.clone(),
                };
                let value = value.unwrap_or_else(|| t("common.notAvailable"));
                div()
                    .id(SharedString::from(format!("{card_id}-fact-{ix}")))
                    .role(Role::Label)
                    .aria_label(format!("{name}: {value}"))
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap(px(5.))
                    .tooltip(move |window, cx| {
                        gpui_kit::component::tooltip::Tooltip::new(tip.clone()).build(window, cx)
                    })
                    .child(crate::theme::icon(glyph).size(px(13.)).opacity(0.75))
                    .child(div().min_w_0().truncate().child(value))
            };
            // Matches `.replay-meta-grid`: `66px minmax(0, 1fr)` so dates on
            // the right have enough room without truncating.
            let mut fact_iter = facts.into_iter().enumerate();
            let mut rows = Vec::with_capacity(4);
            while let Some((i1, left)) = fact_iter.next() {
                let right = fact_iter.next();
                rows.push(
                    div()
                        .w_full()
                        .flex()
                        .items_center()
                        .gap(px(10.))
                        .child(div().w(px(66.)).flex_none().child(render_fact(i1, left)))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .children(right.map(|(i2, right)| render_fact(i2, right))),
                        ),
                );
            }
            if let Some(host) = host {
                rows.push(div().w_full().child(render_fact(99, host)));
            }
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(6.))
                .text_size(px(11.))
                .text_color(colors.muted)
                .children(rows)
                .into_any_element()
        };
        let map_name = if preview.label.is_empty() {
            click.game_map()
        } else {
            &preview.label
        };
        let map_size = is_live
            .then(|| {
                self.core.read(cx).read(|state| {
                    crate::views::play::maps::compact_map_size(&self.maps, &preview.map, state)
                })
            })
            .flatten();
        let map_name = match map_size {
            Some(size) => format!("{map_name} ({size})"),
            None => map_name.to_owned(),
        };
        let mut facts = vec![t_args("replays.card.onMap", &[("map", &map_name)])];
        let note = match click.as_ref() {
            ReplayItem::Online(replay) if !replay.replay_available => {
                Some(t("replays.card.notUploaded"))
            }
            ReplayItem::Local(replay) => Some(t(search::local_status_label(replay.status))),
            _ => None,
        };
        if let Some(uid) = click.uid() {
            facts.push(format!("#{uid}"));
        }
        facts.retain(|value| !value.is_empty());
        let metadata = facts.join(" · ");
        let title = div()
            .min_w_0()
            .text_size(px(16.))
            .font_weight(FontWeight::SEMIBOLD)
            .truncate()
            .child(title);
        let reviews = match click.as_ref() {
            ReplayItem::Online(replay) => {
                replay
                    .reviews_count
                    .filter(|&count| count > 0)
                    .map(|count| {
                        let stars =
                            replay.reviews_average.unwrap_or(0.).round().clamp(0., 5.) as usize;
                        div()
                            .text_size(px(12.))
                            .text_color(colors.color("rating"))
                            .child(format!("{} ({count})", "\u{2605}".repeat(stars)))
                    })
            }
            _ => None,
        };
        let name = div()
            .flex()
            .flex_col()
            .min_w_0()
            .flex_1()
            .child(title)
            .child(
                div()
                    .truncate()
                    .text_color(colors.muted)
                    .text_size(px(12.))
                    .child(metadata),
            );
        card.child(
            div()
                .w(px(158.))
                .flex_none()
                .flex()
                .flex_col()
                .items_center()
                .gap(colors.space(2))
                .child(
                    div()
                        .size(px(128.))
                        .flex_none()
                        .rounded(colors.radius("md"))
                        .overflow_hidden()
                        .child(image),
                )
                .children(reviews)
                .child(additional),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(colors.space(3))
                .child(
                    div()
                        .flex()
                        .min_w_0()
                        .items_start()
                        .gap(colors.space(3))
                        .child(name)
                        .child(primary),
                )
                .when(!teams.is_empty(), |node| {
                    node.child(roster::render(
                        teams,
                        false,
                        self.show_results && self.source == ReplaysSection::Online,
                        (!self.offline).then(|| roster::PlayerActions {
                            core: self.core.clone(),
                            replay_id: click.uid(),
                            close_replay: false,
                        }),
                        self.core.read(cx),
                        cx,
                    ))
                })
                .children(note.map(|note| {
                    div()
                        .mt_auto()
                        .pt(colors.space(1))
                        .flex()
                        .justify_end()
                        .text_size(px(11.))
                        .text_color(colors.muted)
                        .child(note)
                })),
        )
        .into_any_element()
    }

    fn card_watch(
        &self,
        item: &ReplayItem,
        id: &str,
        actions: &CardActions<'_>,
        is_card: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if let ReplayItem::Live(game) = item {
            let wait = live::delay(game);
            if wait > 0 {
                let button = live::delay_button(
                    SharedString::from(format!("{id}-delay")),
                    game,
                    actions.tracking,
                    wait,
                    cx,
                )
                .map(|button| {
                    if is_card {
                        button.min_w(px(112.)).h(px(36.)).px(px(18.))
                    } else {
                        button.w_full().min_w(px(92.)).h(px(32.)).text_size(px(11.))
                    }
                });
                // The card opens its details on a click; the menu's is not one.
                return div()
                    .id(SharedString::from(format!("{id}-delay-actions")))
                    .flex_none()
                    .when(!is_card, |actions| actions.w_full())
                    .on_click(|_, _, cx| cx.stop_propagation())
                    .child(live::delay_menu(
                        button,
                        &self.core,
                        game,
                        actions.tracking,
                        actions.busy,
                    ))
                    .into_any_element();
            }
        }
        let label = t("replays.detail.watch");
        let disabled = actions.busy || !item.watchable();
        let item = item.clone();
        let title = if matches!(item, ReplayItem::Live(_)) {
            t_args("replays.live.watchTitle", &[("title", item.title())])
        } else {
            t_args("replays.list.watchAria", &[("name", item.title())])
        };
        crate::controls::button(SharedString::from(format!("{id}-watch")))
            .flex_none()
            .when(is_card, |btn| {
                btn.h(px(36.))
                    .px(px(18.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .icon(crate::theme::icon("play").size(px(15.)))
            })
            .when(!is_card, |btn| btn.w_full().h(px(32.)))
            .label(label)
            .accessibility_label(title.clone())
            .tooltip(title)
            .primary()
            .disabled(disabled)
            .on_click(cx.listener(move |view, _, _, cx| {
                cx.stop_propagation();
                if !view.playback_busy(cx) && item.watchable() {
                    view.watched
                        .update(cx, |marks, cx| marks.set(&item, true, cx));
                    view.send(item.watch(), cx);
                }
            }))
            .into_any_element()
    }

    fn watched_filter(&self, cx: &mut Context<Self>) -> AnyElement {
        vault::button_text(
            "local-watched-only",
            crate::i18n::t_count("replays.local.watchedOnly", self.local_watched_count as i64),
        )
        .icon(crate::theme::icon("eye").size(px(14.)))
        .tooltip(crate::i18n::label("replays.local.watchedOnlyHint"))
        .disabled(!self.local_watched_only && self.local_watched_count == 0)
        .selected(self.local_watched_only)
        .on_click(cx.listener(|view, _, _, cx| {
            view.local_watched_only = !view.local_watched_only;
            view.local_page(0, cx);
        }))
        .into_any_element()
    }

    pub(super) fn body(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let colors = tokens(cx).clone();
        let columns = if self.layout == CustomGameView::Tiles {
            card_columns(
                f32::from(window.viewport_size().width),
                crate::shell::rail_width(window, cx),
            )
        } else {
            1
        };
        if self.grid_columns != Some(columns) {
            let keys = self.row_keys(cx);
            self.grid.sync(columns, keys);
            self.grid_columns = Some(columns);
        }
        if self.rewind_pending.take() {
            self.grid.list.scroll_to(ListOffset::default());
        }
        let (status, playback, warning, more, pages, online_total, lobby) =
            self.core.read(cx).read(|state| {
                let replay = &state.replays;
                let status = match self.source {
                    ReplaysSection::Online => replay.vault_status.clone(),
                    ReplaysSection::Local => replay.local_status.clone(),
                    ReplaysSection::Live => VaultStatus::Ready,
                };
                (
                    status,
                    replay.status.clone(),
                    replay.last_warning.clone(),
                    replay.vault_has_more,
                    replay.vault_total_pages,
                    replay.vault_total_records,
                    state.lobby.status,
                )
            });
        let mut lines = Vec::new();
        // Starting progress and Cancel live in `ReplayStartDialog` and the
        // bottom status bar, and launch failures raise notifications rather
        // than inserting a strip that shifts the replay list down and back up.
        if let Some(warning) = warning.filter(|_| matches!(playback, ReplayStatus::Playing { .. }))
        {
            let key = "replays.status.launchedWarning";
            let message = t_args(key, &[("warning", &warning)]);
            lines.push(
                div()
                    .text_color(colors.warn)
                    .child(if message == key { warning } else { message })
                    .into_any_element(),
            );
        }
        if let VaultStatus::Failed { reason } = &status {
            let key = if self.source == ReplaysSection::Local {
                "replays.local.scanFailed"
            } else {
                "replays.vault.loadFailed"
            };
            lines.push(
                div()
                    .flex()
                    .items_center()
                    .gap(colors.space(2))
                    .text_color(colors.error)
                    .child(format!("{} · {reason}", t(key)))
                    .child(
                        vault::button("replays-retry", "common.retry").on_click(cx.listener(
                            |this, _, _, cx| match this.source {
                                ReplaysSection::Local => this.scan_local(cx),
                                ReplaysSection::Online => this.retry_online(cx),
                                ReplaysSection::Live => {}
                            },
                        )),
                    )
                    .into_any_element(),
            );
        }
        let (empty, hint) = match self.source {
            ReplaysSection::Local if status == VaultStatus::Loading => {
                ("replays.local.scanning", None)
            }
            ReplaysSection::Local if self.local_watched_only => (
                "replays.local.noneWatched",
                Some("replays.local.noneWatchedHint"),
            ),
            ReplaysSection::Local if self.total == 0 => (
                "replays.local.noneFound",
                Some("replays.local.noneFoundHint"),
            ),
            ReplaysSection::Local => (
                "replays.local.noneMatch",
                Some("replays.local.noneMatchHint"),
            ),
            ReplaysSection::Online
                if matches!(status, VaultStatus::Idle | VaultStatus::Loading) =>
            {
                ("replays.vault.searching", None)
            }
            ReplaysSection::Online if self.online_query.page > 1 => ("replays.vault.pastEnd", None),
            ReplaysSection::Online => ("replays.vault.noMatch", None),
            ReplaysSection::Live if lobby != LobbyStatus::Connected => (
                "replays.live.connecting",
                Some("replays.live.connectingHint"),
            ),
            ReplaysSection::Live if self.total == 0 => {
                ("replays.live.noneNow", Some("replays.live.noneNowHint"))
            }
            ReplaysSection::Live => ("replays.live.noneMatch", Some("replays.live.noneMatchHint")),
        };
        let summary = self.summary(pages, online_total);
        let toolbar = div()
            .flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap(colors.space(2))
            .child(div().text_color(colors.muted).child(summary))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(colors.space(2))
                    .when(self.offline, |node| {
                        node.child(vault::button("replays-sign-in", "auth.signIn").on_click(
                            cx.listener(|this, _, _, cx| this.send(AuthCommand::LogoutTest, cx)),
                        ))
                    })
                    .when(self.source == ReplaysSection::Online, |node| {
                        node.child(self.results_toggle(cx))
                            .child(
                                div()
                                    .text_color(colors.muted)
                                    .child(crate::i18n::label("replays.filters.resultsPerPage")),
                            )
                            .child(self.page_size(cx))
                    })
                    .children(
                        (self.source == ReplaysSection::Local).then(|| self.watched_filter(cx)),
                    )
                    .child(self.layout_button(cx)),
            );
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .gap(colors.space(2))
            .children(lines)
            .when(self.source != ReplaysSection::Live, |node| {
                node.child(toolbar)
            })
            .child(
                if self.displayed.is_empty()
                    || (self.source == ReplaysSection::Live && lobby != LobbyStatus::Connected)
                {
                    if self.source == ReplaysSection::Online {
                        div()
                            .id("replay-empty")
                            .role(Role::Status)
                            .aria_label(t(empty))
                            .flex_1()
                            .min_h_0()
                            .text_color(colors.muted)
                            .child(t(empty))
                            .into_any_element()
                    } else {
                        div()
                            .flex_1()
                            .min_h_0()
                            .child(
                                div()
                                    .id("replay-empty")
                                    .role(Role::Status)
                                    .aria_label(t(empty))
                                    .min_h(px(220.))
                                    .flex()
                                    .flex_col()
                                    .items_center()
                                    .justify_center()
                                    .gap(px(6.))
                                    .p(colors.space(4))
                                    .bg(colors.surface)
                                    .border_1()
                                    .border_color(colors.border)
                                    .rounded(colors.radius("lg"))
                                    .child(
                                        crate::theme::icon(
                                            if self.source == ReplaysSection::Live {
                                                "activity"
                                            } else {
                                                "replays"
                                            },
                                        )
                                        .size(px(22.))
                                        .text_color(colors.muted),
                                    )
                                    .child(div().font_weight(FontWeight::SEMIBOLD).child(t(empty)))
                                    .children(hint.map(|key| {
                                        div()
                                            .text_size(px(12.))
                                            .text_color(colors.muted)
                                            .child(t(key))
                                    })),
                            )
                            .into_any_element()
                    }
                } else {
                    let results = div()
                        .id("replay-results")
                        .role(Role::List)
                        .aria_label(crate::i18n::label("replays.list.aria"))
                        .size_full()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_h_0()
                        .when(self.layout == CustomGameView::List, |node| {
                            node.child(self.column_header(cx))
                        })
                        .child(
                            crate::scrollbars::variable(
                                self.grid.list.clone(),
                                list(self.grid.list.clone(), cx.processor(Self::render_row))
                                    .flex_1()
                                    .min_h_0()
                                    .w_full(),
                            )
                            .with_gutter(),
                        );
                    if self.layout == CustomGameView::List {
                        // `.replay-list-wrap.surface-panel`: the header, the rows
                        // and the count in one panel.
                        div()
                            .flex_1()
                            .min_h_0()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .overflow_hidden()
                            .bg(colors.surface)
                            .border_1()
                            .border_color(colors.border)
                            .rounded(colors.radius("lg"))
                            .child(self.column_table(results, cx))
                            .children(self.results_footer(cx).map(|footer| {
                                footer
                                    .flex_none()
                                    .px(px(12.))
                                    .py(px(9.))
                                    .text_size(px(11.))
                                    .bg(colors.surface_raised)
                            }))
                            .into_any_element()
                    } else {
                        results.into_any_element()
                    }
                },
            )
            .when(self.layout == CustomGameView::Tiles, |node| {
                node.children(self.results_footer(cx))
            })
            .children(self.paging(&status, more, pages, cx))
    }

    fn summary(&self, pages: Option<i32>, online_total: Option<i32>) -> String {
        let shown = self.displayed.len().to_string();
        let total = self.total.to_string();
        match self.source {
            ReplaysSection::Online => {
                // The unknown-total text includes the page, not a guessed count.
                if let (Some(total), Some(pages)) = (online_total, pages) {
                    t_args(
                        "replays.vault.resultCount",
                        &[
                            ("shown", &shown),
                            ("total", &total.to_string()),
                            ("pages", &pages.to_string()),
                        ],
                    )
                } else {
                    t_args(
                        "replays.vault.resultCountUnknown",
                        &[
                            ("shown", &shown),
                            ("pages", &self.online_query.page.to_string()),
                        ],
                    )
                }
            }
            ReplaysSection::Local => crate::i18n::t_plural(
                "replays.local.countOfTotal",
                self.matching as i64,
                &[("shown", &self.matching.to_string()), ("total", &total)],
            ),
            ReplaysSection::Live => t_args(
                "replays.live.showing",
                &[
                    ("shown", &shown),
                    ("matching", &self.matching.to_string()),
                    ("total", &total),
                ],
            ),
        }
    }

    fn results_footer(&self, cx: &mut Context<Self>) -> Option<Div> {
        if self.displayed.is_empty()
            || (self.layout == CustomGameView::Tiles && self.source != ReplaysSection::Live)
        {
            return None;
        }
        let shown = self.displayed.len().to_string();
        let colors = tokens(cx).clone();
        let (count, hint) = match self.source {
            ReplaysSection::Online => (
                crate::i18n::t_count("replays.list.count", self.displayed.len() as i64),
                "replays.list.openHint",
            ),
            ReplaysSection::Local => (
                t_args(
                    "replays.local.footerCount",
                    &[("shown", &shown), ("total", &self.matching.to_string())],
                ),
                "replays.list.openHint",
            ),
            ReplaysSection::Live => (
                self.summary(None, None),
                if self
                    .core
                    .read(cx)
                    .read(|state| state.maps.vault_status == MapListStatus::Loading)
                {
                    "replays.live.loadingPreviews"
                } else {
                    "replays.live.selectGame"
                },
            ),
        };
        Some(
            div()
                .flex()
                .flex_wrap()
                .justify_between()
                .items_center()
                .gap(colors.space(2))
                .text_size(px(12.))
                .text_color(colors.muted)
                .child(count)
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(colors.space(2))
                        .child(t(hint))
                        .when(
                            self.source == ReplaysSection::Live
                                && self.displayed.len() < self.matching,
                            |node| {
                                let more = live::BATCH.min(self.matching - self.displayed.len());
                                node.child(
                                    vault::button_text(
                                        "show-more-live-replays",
                                        t_args(
                                            "replays.live.showMore",
                                            &[("count", &more.to_string())],
                                        ),
                                    )
                                    .on_click(cx.listener(
                                        |view, _, _, cx| {
                                            view.live.limit += live::BATCH;
                                            view.rebuild(cx);
                                            cx.notify();
                                        },
                                    )),
                                )
                            },
                        ),
                ),
        )
    }

    /// "Game result": shows every card's outcome and rating changes and
    /// each row's winner, for the results on screen (`OnlineReplayView.tsx`).
    fn results_toggle(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let shown = self.show_results;
        vault::button(
            "replays-results-toggle",
            if shown {
                "replays.detail.hideResults"
            } else {
                "replays.detail.gameResult"
            },
        )
        .icon(crate::theme::icon("eye").size(px(13.)))
        .min_w(px(132.))
        .text_size(px(12.))
        .selected(shown)
        .on_click(cx.listener(|this, _, _, cx| {
            this.show_results = !this.show_results;
            cx.notify();
        }))
    }

    fn page_size(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let size = self.online_query.page_size;
        let weak = cx.weak_entity();
        crate::controls::button("replays-page-size")
            .h(px(34.))
            .w(px(64.))
            .px(px(8.))
            .text_size(px(13.))
            .dropdown_caret(true)
            .font_weight(FontWeight::NORMAL)
            .label(size.to_string())
            .accessibility_label(crate::i18n::label("replays.filters.resultsPerPage"))
            .accessible_menu(move |menu, _, _| {
                [25, 50, 75, 100, 200]
                    .into_iter()
                    .fold(menu, |menu, page_size| {
                        let weak = weak.clone();
                        menu.item(
                            PopupMenuItem::new(page_size.to_string())
                                .checked(size == page_size)
                                .on_click(move |_, _, cx| {
                                    let _ = weak.update(cx, |this, cx| {
                                        this.search_online(
                                            ReplayQuery {
                                                page_size,
                                                page: 1,
                                                ..this.online_query.clone()
                                            },
                                            cx,
                                        )
                                    });
                                }),
                        )
                    })
            })
    }

    fn paging(
        &self,
        status: &VaultStatus,
        more: bool,
        pages: Option<i32>,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let (current_page, total_pages, has_more, disabled, aria_key) = match self.source {
            ReplaysSection::Live => return None,
            ReplaysSection::Online => {
                let busy = matches!(status, VaultStatus::Idle | VaultStatus::Loading);
                let total = pages.and_then(|p| u32::try_from(p).ok()).filter(|&p| p > 0);
                (
                    self.online_query.page.max(1),
                    total,
                    more,
                    busy,
                    "replays.vault.pagesAria",
                )
            }
            ReplaysSection::Local => {
                let total = self.matching.div_ceil(LOCAL_PAGE).max(1) as u32;
                (
                    (self.local_page + 1) as u32,
                    Some(total),
                    false,
                    false,
                    "replays.local.pagesAria",
                )
            }
        };
        vault::pager(
            vault::PagerSpec {
                id: "replay-pages",
                current_page,
                total_pages,
                has_more,
                disabled,
                jump: &self.pager_jump,
                aria_label: t(aria_key),
            },
            cx.weak_entity(),
            |this, page, _, cx| this.change_page(page, cx),
            cx,
        )
    }

    pub(super) fn change_page(&mut self, page: u32, cx: &mut Context<Self>) {
        if self.source == ReplaysSection::Local {
            self.local_page(page.saturating_sub(1) as usize, cx);
        } else {
            self.search_online(
                ReplayQuery {
                    page,
                    ..self.online_query.clone()
                },
                cx,
            );
        }
    }

    pub(super) fn layout_button(&self, cx: &mut Context<Self>) -> AnyElement {
        let colors = tokens(cx).clone();
        let tiles = self.layout == CustomGameView::Tiles;
        div()
            .id("replays-view-switch")
            .role(Role::Group)
            .aria_label(crate::i18n::label("replays.view.aria"))
            .flex()
            .flex_none()
            .h(px(34.))
            .overflow_hidden()
            .bg(colors.surface)
            .border_1()
            .border_color(colors.border)
            .rounded(colors.radius("md"))
            .children(
                [
                    (CustomGameView::Tiles, "grid", "replays.view.tile"),
                    (CustomGameView::List, "list", "replays.view.list"),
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
                            crate::controls::button(SharedString::from(format!("replays-{key}")))
                                .ghost()
                                .w(px(34.))
                                .h_full()
                                .rounded(px(0.))
                                .icon(crate::theme::icon(name).size(px(15.)).text_color(if on {
                                    colors.text
                                } else {
                                    colors.subtle
                                }))
                                .when(on, |button| button.bg(colors.surface_raised))
                                .selected(on)
                                .accessibility_label(t(key))
                                .tooltip(t(key))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    let mut patch = BrowsingPreferencesPatch::default();
                                    if this.source == ReplaysSection::Live {
                                        patch.live_replay_view = Some(layout);
                                    } else {
                                        patch.replays_view = Some(layout);
                                    }
                                    this.patch(patch, cx);
                                })),
                        )
                }),
            )
            .into_any_element()
    }

    pub(super) fn open_detail(
        &mut self,
        item: ReplayItem,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if window.has_active_dialog(cx) {
            return;
        }
        if let ReplayItem::Local(replay) = &item {
            if replay.status == LocalReplayStatus::Unread {
                let index = self.core.read(cx).read(|state| {
                    state
                        .replays
                        .local
                        .iter()
                        .position(|record| record.path == replay.path)
                });
                if let Some(index) = index {
                    let limit = (index + 1) as u32;
                    if limit > self.local_limit {
                        self.local_limit = limit;
                        self.scan_local(cx);
                    }
                }
            }
        }
        if !self.offline {
            if let Some(uid) = item
                .uid()
                .filter(|uid| *uid > 0 && !matches!(item, ReplayItem::Online(_)))
            {
                let known = self.core.read(cx).read(|state| {
                    matches!(
                        state.replays.online_lookups.get(&uid),
                        Some(
                            OnlineLookup::Loading | OnlineLookup::Found(_) | OnlineLookup::Missing
                        )
                    )
                });
                if !known {
                    self.send(ReplayCommand::LookUpOnline { uid }, cx);
                }
            }
        }
        detail::open(self.core.clone(), self.watched.clone(), item, window, cx);
    }
}

/// A live game's host with the player menu on either button, as the web's
/// `LivePlayerName`: a name in a table cell does not say it has one.
fn host_cell(
    game: &Game,
    core: &Entity<Core>,
    colors: &crate::theme::Tokens,
    cx: &App,
) -> AnyElement {
    if game.host.is_empty() {
        return replay_cell(t("common.notAvailable"), None, px(12.), colors);
    }
    let color = core
        .read(cx)
        .read(|state| roster::player_name_color(state, &game.host, colors));
    let menu = PlayerMenu::new(core, game.host.clone());
    let right = menu.clone();
    div()
        .id(("live-host", game.id as usize))
        .flex()
        .min_w_0()
        .child(
            crate::controls::button(("live-host-name", game.id as usize))
                .link()
                .compact()
                .h(px(18.))
                .min_w_0()
                .text_size(px(12.))
                .text_color(color)
                .label(game.host.clone())
                .accessible_menu(move |popup, _, cx| menu.build(popup, cx)),
        )
        .context_menu(move |popup, _, cx| right.build(popup, cx))
        .into_any_element()
}

/// `.replay-list-cell`: a strong first line at its column's size, and a small
/// muted one under it.
fn replay_cell(
    primary: String,
    secondary: Option<String>,
    size: Pixels,
    colors: &crate::theme::Tokens,
) -> AnyElement {
    div()
        .min_w_0()
        .child(
            div()
                .truncate()
                .text_size(size)
                .font_weight(FontWeight::SEMIBOLD)
                .child(primary),
        )
        .children(secondary.map(|text| replay_detail(text, colors)))
        .into_any_element()
}

fn replay_detail(text: String, colors: &crate::theme::Tokens) -> Div {
    div()
        .mt(px(2.))
        .truncate()
        .text_size(px(11.))
        .text_color(colors.muted)
        .child(text)
}

/// `.replay-list-icon-action`.
fn list_action(
    id: &'static str,
    icon: &str,
    colors: &crate::theme::Tokens,
) -> crate::controls::Button {
    crate::controls::button(id)
        .w(px(28.))
        .h(px(28.))
        .px_0()
        .flex_none()
        .rounded(colors.radius("sm"))
        .text_color(colors.subtle)
        .icon(crate::theme::icon(icon).size(px(14.)))
}

/// The colour of a local replay's status, or nothing for one that is fine.
fn local_status_tone(status: LocalReplayStatus, colors: &crate::theme::Tokens) -> Option<Hsla> {
    match status {
        LocalReplayStatus::Complete => None,
        LocalReplayStatus::Incomplete | LocalReplayStatus::Legacy => {
            Some(colors.color("warn-text"))
        }
        LocalReplayStatus::Broken => Some(colors.color("error-text")),
        LocalReplayStatus::Unread => Some(colors.muted),
    }
}

fn result_group(
    row: usize,
    by_day: bool,
    date: Option<String>,
    previous: Option<String>,
) -> Option<String> {
    if by_day && (row == 0 || date != previous) {
        Some(date.unwrap_or_else(|| t("replays.list.unknownDate")))
    } else {
        (row == 0 && !by_day).then(|| t("replays.list.results"))
    }
}

fn live_mods(game: &Game) -> String {
    let mut names = game.sim_mods.values().collect::<Vec<_>>();
    names.sort_unstable();
    match names.as_slice() {
        [] => t("replays.live.noSimMods"),
        [name] => (*name).clone(),
        [name, rest @ ..] => t_args(
            "replays.live.moreSimMods",
            &[("first", name), ("count", &rest.len().to_string())],
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn replay_cards_allow_room_for_thumbnails_and_team_rosters() {
        assert_eq!(card_columns(670., 64.), 1);
        // The second card needs 16 more pixels than an overlay scrollbar.
        assert_eq!(card_columns(1276., 210.), 1);
        assert_eq!(card_columns(1291., 210.), 1);
        assert_eq!(card_columns(1292., 210.), 2);
        assert_eq!(card_columns(1840., 184.), 3);
    }

    fn mission(id: i32, name: &str, map_folder_name: &str) -> CoopMission {
        CoopMission {
            id,
            name: name.into(),
            map_folder_name: map_folder_name.into(),
            description: String::new(),
            version: 1,
            download_url: String::new(),
            thumbnail_url_small: String::new(),
            thumbnail_url_large: String::new(),
            scenario_id: None,
            order: 0,
        }
    }

    #[::core::prelude::v1::test]
    fn coop_replay_uses_file_map_before_longest_matching_mission_title() {
        let mut state = AppState::default();
        state.coop.missions = vec![
            mission(1, "Target", "short"),
            mission(2, "Prime Target", "prime"),
            mission(3, "The Hunt", "hunt"),
            mission(4, "Bug", "bug"),
        ];
        let replay = ReplayItem::Online(VaultReplay {
            uid: 42,
            title: "Operation Prime-Target 3/4".into(),
            map: "unknown map".into(),
            map_thumbnail_url: String::new(),
            mod_name: "coop".into(),
            start_time: String::new(),
            end_time: String::new(),
            replay_available: true,
            duration_seconds: None,
            game_duration_seconds: None,
            teams: vec![],
            average_rating: None,
            quality: None,
            reviews_average: None,
            reviews_count: None,
            game_version: None,
            validity: String::new(),
            victory_condition: String::new(),
            leaderboard: String::new(),
        });
        let index = MapIndex::default();
        assert_eq!(replay.preview_data(&state, &index).label, "Prime Target");
        state.replays.resolved_maps.insert(42, "hunt".into());
        assert_eq!(replay.preview_data(&state, &index).label, "The Hunt");
        assert!(coop_by_title("Practice debugging", &state.coop.missions).is_none());
        assert_eq!(
            coop_by_title("target!", &state.coop.missions).map(|mission| mission.id),
            Some(1)
        );
    }

    #[::core::prelude::v1::test]
    fn replay_result_groups_only_repeat_when_the_day_changes() {
        assert_eq!(
            result_group(0, true, None, None),
            Some(t("replays.list.unknownDate"))
        );
        assert_eq!(
            result_group(1, true, Some("Today".into()), Some("Today".into())),
            None
        );
        assert_eq!(
            result_group(2, true, Some("Today".into()), Some("Yesterday".into())),
            Some("Today".into())
        );
        assert_eq!(
            result_group(0, false, None, None),
            Some(t("replays.list.results"))
        );
        assert_eq!(result_group(1, false, Some("Today".into()), None), None);
    }
}
