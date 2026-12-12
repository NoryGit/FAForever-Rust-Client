//! The player card's Maps tab, a port of
//! `ui/src/features/player-card/PlayerMapStatistics.tsx`: the per-map record
//! a host asks for before starting a game, under three header figures.
//!
//! Also home to what the Results tab shares with it: the small map picture
//! (`MapThumbnail` with the vault lookup it needs) and the history bar.

mod ranked;

use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::{Arc, OnceLock};

use faf_domain::state::maps::{base_folder_name, CatalogueMap};
use faf_domain::state::training::OFFICIAL_MAPS;
use faf_domain::state::{PlayerCardProfile, PlayerCardStatus, PlayerMapStat};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{Icon, IconName, Sizable};
use gpui_kit::http_client::Url;
use gpui_kit::prelude::*;
use gpui_kit::*;

use super::parts::{self, Record3, StatTile};
use super::{CardTab, PlayerCard};
use crate::i18n::{t, t_args, t_count};
use crate::theme::tokens;
use crate::views::leaderboard::format;
pub(super) use ranked::win_rate;

/// One row of the table: the picture, the figures and the bar.
const ROW_HEIGHT: f32 = 52.;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SortColumn {
    Map,
    Games,
    Record,
    WinRate,
    LastPlayed,
}

impl SortColumn {
    /// Which way a column sorts on its first click: names alphabetically,
    /// everything else best first.
    fn first_ascending(self) -> bool {
        self == SortColumn::Map
    }
}

pub(super) struct State {
    search: Option<Entity<InputState>>,
    sort: SortColumn,
    ascending: bool,
    vault: VaultIndex,
    _subscriptions: Vec<Subscription>,
}

impl Default for State {
    fn default() -> Self {
        // The order the backend already delivers, so the first render is not
        // a resort of what the fold just sorted.
        Self {
            search: None,
            sort: SortColumn::Games,
            ascending: false,
            vault: VaultIndex::default(),
            _subscriptions: Vec::new(),
        }
    }
}

/// The name a map row reads as: the generated bucket has none of its own.
fn label(entry: &PlayerMapStat) -> String {
    if entry.generated {
        t("playerCard.maps.generated")
    } else {
        entry.map.clone()
    }
}

/// `maps` matching `query`, in the chosen order.
fn sorted_maps<'a>(
    maps: &'a [PlayerMapStat],
    query: &str,
    sort: SortColumn,
    ascending: bool,
) -> Vec<&'a PlayerMapStat> {
    let query = query.trim().to_lowercase();
    let mut rows: Vec<&PlayerMapStat> = maps
        .iter()
        .filter(|entry| query.is_empty() || label(entry).to_lowercase().contains(&query))
        .collect();
    let directed = |ordering: Ordering| {
        if ascending {
            ordering
        } else {
            ordering.reverse()
        }
    };
    rows.sort_by(|a, b| match sort {
        SortColumn::Map => directed(label(a).to_lowercase().cmp(&label(b).to_lowercase())),
        // A map with no recorded date sorts last either way.
        SortColumn::LastPlayed => match (a.last_played.is_empty(), b.last_played.is_empty()) {
            (false, false) => directed(a.last_played.cmp(&b.last_played)),
            (left, right) => left.cmp(&right),
        },
        // A map with nothing decided has no rate to rank, so it stays at the
        // bottom in both directions.
        SortColumn::WinRate => match (win_rate(a.wins, a.losses), win_rate(b.wins, b.losses)) {
            (Some(left), Some(right)) => {
                directed(left.total_cmp(&right)).then_with(|| b.games.cmp(&a.games))
            }
            (left, right) => right.is_some().cmp(&left.is_some()),
        },
        SortColumn::Record => directed(a.wins.cmp(&b.wins)).then_with(|| b.games.cmp(&a.games)),
        SortColumn::Games => directed(a.games.cmp(&b.games)).then_with(|| b.games.cmp(&a.games)),
    });
    rows
}

pub(super) fn render(
    card: &mut PlayerCard,
    profile: &PlayerCardProfile,
    window: &mut Window,
    cx: &mut Context<PlayerCard>,
) -> AnyElement {
    let player_id = profile.player_id;
    card.ensure_history(CardTab::Maps, player_id, cx);
    if card.card.map_stats_status == PlayerCardStatus::Failed {
        let error = card.card.map_stats_error.clone();
        return parts::history_failure(&error, player_id, cx);
    }
    match card.history(player_id) {
        None => return loading(cx),
        Some(stats) if stats.total_games == 0 => {
            return parts::empty(t("playerCard.maps.empty"), cx).into_any_element();
        }
        Some(_) => {}
    }
    sync_vault(card, |card| &mut card.maps.vault, cx);
    let search = search_input(card, window, cx);
    let Some(stats) = card.history(player_id) else {
        return loading(cx);
    };
    let query = search.read(cx).value().to_string();
    let colors = tokens(cx).clone();

    let summary = ranked::ranked_record(
        stats,
        Some(ranked::leaderboard_total_games(&profile.ratings)),
    );
    let leaderboard_gap = summary.draws - stats.undecided;
    let note = [
        (stats.unranked > 0)
            .then(|| t_count("playerCard.maps.unrankedNote", stats.unranked.into())),
        (leaderboard_gap > 0)
            .then(|| t_count("playerCard.maps.leaderboardGapNote", leaderboard_gap.into())),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join(" ");
    let most_played = stats
        .maps
        .iter()
        .fold(None::<&PlayerMapStat>, |best, entry| match best {
            Some(best) if entry.games <= best.games => Some(best),
            _ => Some(entry),
        });
    let record = Record3 {
        wins: summary.wins,
        losses: summary.losses,
        draws: summary.draws,
    };
    let tiles = parts::stat_tiles(
        vec![
            StatTile::new(
                t("playerCard.maps.gamesTotal"),
                format::number(stats.total_games.into()),
            )
            .detail(t_args(
                "playerCard.maps.gamesSplit",
                &[
                    ("ranked", &format::number(summary.ranked_games.into())),
                    ("unranked", &format::number(summary.unranked_games.into())),
                ],
            )),
            StatTile::new(t("playerCard.maps.winRate"), rate_text(summary.win_rate))
                .empty(summary.win_rate.is_none())
                .record(record)
                .detail(record_split(record)),
            StatTile::new(
                t("playerCard.maps.distinctMaps"),
                format::number(stats.maps.len() as i64),
            )
            .detail(match most_played {
                Some(entry) => t_args("playerCard.maps.mostPlayed", &[("map", &label(entry))]),
                None => t("common.notAvailable"),
            }),
        ],
        3,
        cx,
    );

    let rows: Rc<Vec<PlayerMapStat>> = Rc::new(
        sorted_maps(&stats.maps, &query, card.maps.sort, card.maps.ascending)
            .into_iter()
            .cloned()
            .collect(),
    );
    let count = rows.len();
    let body = if rows.is_empty() {
        div()
            .py(colors.space(4))
            .text_center()
            .text_color(colors.muted)
            .child(t("playerCard.maps.noMatch"))
            .into_any_element()
    } else {
        let list_height = (count as f32 * ROW_HEIGHT).min(list_room(window));
        // `.player-tab-table`: to the card's edges, onto its foot.
        div()
            .flex()
            .flex_col()
            .mx(-colors.space(4))
            .mb(if note.is_empty() {
                -colors.space(4)
            } else {
                px(-10.)
            })
            .overflow_hidden()
            .rounded_b(colors.radius("lg") - px(1.))
            .child(header_row(card, cx))
            .child(
                uniform_list(
                    "player-card-maps",
                    count,
                    cx.processor(
                        move |card: &mut PlayerCard, range: std::ops::Range<usize>, _, cx| {
                            range
                                .filter_map(|index| rows.get(index))
                                .map(|entry| map_row(&card.maps.vault, entry, cx))
                                .collect::<Vec<_>>()
                        },
                    ),
                )
                .w_full()
                .h(px(list_height)),
            )
            .into_any_element()
    };
    let actions = div()
        .w(px(240.))
        .min_w(px(140.))
        .child(
            Input::new(&search)
                .small()
                .h(px(30.))
                .bg(colors.surface)
                .border_color(colors.border)
                .rounded(colors.radius("md"))
                .text_size(px(12.))
                .prefix(
                    Icon::new(IconName::Search)
                        .size(px(14.))
                        .text_color(colors.muted),
                )
                .cleanable(true)
                .aria_label(t("playerCard.maps.searchAria")),
        )
        .into_any_element();

    div()
        .flex()
        .flex_col()
        .gap(px(12.))
        .children(parts::history_bar(
            stats,
            player_id,
            card.history_full(player_id),
            None,
            cx,
        ))
        .child(tiles)
        .child(parts::tab_card(
            t("playerCard.tab.maps"),
            Some(format::number(count as i64)),
            Some(actions),
            (!note.is_empty()).then_some(note),
            body,
            cx,
        ))
        .into_any_element()
}

fn search_input(
    card: &mut PlayerCard,
    window: &mut Window,
    cx: &mut Context<PlayerCard>,
) -> Entity<InputState> {
    if let Some(search) = &card.maps.search {
        return search.clone();
    }
    let search = cx
        .new(|cx| InputState::new(window, cx).placeholder(t("playerCard.maps.searchPlaceholder")));
    card.maps
        ._subscriptions
        .push(cx.subscribe(&search, |_, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        }));
    card.maps.search = Some(search.clone());
    search
}

/// The table's head: every column sorts, first by its natural direction and
/// the other way on a second click.
fn header_row(card: &PlayerCard, cx: &mut Context<PlayerCard>) -> impl IntoElement {
    let colors = tokens(cx).clone();
    let (sort, ascending) = (card.maps.sort, card.maps.ascending);
    let column =
        |column: SortColumn, key: &str, width: Option<f32>, cx: &mut Context<PlayerCard>| {
            let active = sort == column;
            let text = t(key);
            let cell = div()
                .id(SharedString::from(format!("player-card-maps-sort-{key}")))
                .role(Role::Button)
                .aria_label(text.clone())
                .aria_selected(active)
                .flex()
                .items_center()
                .gap(px(5.))
                .cursor_pointer()
                .text_color(if active { colors.text } else { colors.subtle })
                .hover(|style| style.text_color(colors.text))
                .on_click(cx.listener(move |card, _, _, cx| {
                    if card.maps.sort == column {
                        card.maps.ascending = !card.maps.ascending;
                    } else {
                        card.maps.sort = column;
                        card.maps.ascending = column.first_ascending();
                    }
                    cx.notify();
                }))
                .child(text.to_uppercase())
                .when(active, |this| {
                    this.child(
                        Icon::new(if ascending {
                            IconName::ChevronUp
                        } else {
                            IconName::ChevronDown
                        })
                        .size(px(11.)),
                    )
                });
            match width {
                Some(width) => cell.w(px(width)).flex_none().justify_end(),
                None => cell.flex_1().min_w_0(),
            }
        };
    div()
        .flex()
        .items_center()
        .gap(colors.space(3))
        .px(colors.space(4))
        .py(px(7.))
        .bg(colors.sidebar)
        .border_t_1()
        .border_b_1()
        .border_color(colors.border)
        .text_size(px(11.))
        .font_weight(FontWeight::SEMIBOLD)
        .child(column(SortColumn::Map, "playerCard.maps.map", None, cx))
        .child(column(
            SortColumn::Games,
            "playerCard.maps.games",
            Some(82.),
            cx,
        ))
        .child(column(
            SortColumn::Record,
            "playerCard.maps.record",
            Some(100.),
            cx,
        ))
        .child(column(
            SortColumn::WinRate,
            "playerCard.maps.winRate",
            Some(100.),
            cx,
        ))
        .child(column(
            SortColumn::LastPlayed,
            "playerCard.maps.lastPlayed",
            Some(132.),
            cx,
        ))
}

fn map_row(vault: &VaultIndex, entry: &PlayerMapStat, cx: &App) -> AnyElement {
    let colors = tokens(cx).clone();
    let rate = win_rate(entry.wins, entry.losses);
    let record = Record3 {
        wins: entry.wins,
        losses: entry.losses,
        draws: entry.draws,
    };
    let name = label(entry);
    div()
        .id(SharedString::from(format!("player-card-map-{name}")))
        .h(px(ROW_HEIGHT))
        .flex()
        .items_center()
        .gap(colors.space(3))
        .px(colors.space(4))
        .border_b_1()
        .border_color(colors.border)
        .text_size(px(12.))
        .hover(|style| style.bg(colors.surface_hover.opacity(0.55)))
        .child(
            div()
                .flex()
                .flex_1()
                .min_w_0()
                .items_center()
                .gap(px(8.))
                .child(map_art(vault, &entry.map, entry.generated, false, 36., cx))
                .child(div().min_w_0().truncate().child(name.clone())),
        )
        .tooltip(parts::tip(name))
        .child(
            div()
                .w(px(82.))
                .flex_none()
                .flex()
                .justify_end()
                .child(format::number(entry.games.into())),
        )
        .child(
            div()
                .w(px(100.))
                .flex_none()
                .flex()
                .justify_end()
                .child(parts::record_text(record, " / ", cx)),
        )
        .child(
            div()
                .w(px(100.))
                .flex_none()
                .flex()
                .flex_col()
                .items_end()
                .gap(px(3.))
                .child(
                    div()
                        .text_color(if rate.is_none() {
                            colors.muted
                        } else {
                            colors.text
                        })
                        .child(rate_text(rate)),
                )
                .child(parts::record_bar(record, 4., cx).w(px(64.))),
        )
        .child(
            div()
                .w(px(132.))
                .flex_none()
                .flex()
                .justify_end()
                .text_color(colors.muted)
                .child(if entry.last_played.is_empty() {
                    "\u{2013}".to_string()
                } else {
                    format::date_time(&entry.last_played)
                }),
        )
        .into_any_element()
}

/// A rate as the record tiles show it, unrounded to one place: "52.5%".
pub(super) fn rate_text(rate: Option<f64>) -> String {
    match rate {
        Some(rate) => format!("{}%", format::decimal(rate)),
        None => "\u{2013}".into(),
    }
}

/// "Won 12 · Lost 9 · Drawn 1".
pub(super) fn record_split(record: Record3) -> String {
    t_args(
        "playerCard.maps.recordSplit",
        &[
            ("wins", &format::number(record.wins.into())),
            ("losses", &format::number(record.losses.into())),
            ("draws", &format::number(record.draws.into())),
        ],
    )
}

/// While the history is read, at the card's full height so the tab does not
/// open short and then jump.
pub(super) fn loading(cx: &App) -> AnyElement {
    let colors = tokens(cx);
    div()
        .id("player-card-history-loading")
        .role(Role::Status)
        .min_h(px(240.))
        .p(colors.space(4))
        .text_color(colors.muted)
        .child(t("playerCard.maps.loading"))
        .into_any_element()
}

/// How tall a table may be inside the card's content area: what the tab's
/// figures and the card's head leave of it.
pub(super) fn list_room(window: &Window) -> f32 {
    (super::content_height(window) - 300.).max(220.)
}

// ---- Map pictures (`MapThumbnail`, `mapThumbnailCandidates`).

/// The map catalogue, indexed for the lookups a picture needs: by folder, by
/// folder without its version, and by display name.
#[derive(Default)]
pub(super) struct VaultIndex {
    records: Vec<CatalogueMap>,
    folders: HashMap<String, usize>,
    bases: HashMap<String, usize>,
    names: HashMap<String, usize>,
}

impl VaultIndex {
    fn matches(&self, vault: &[CatalogueMap]) -> bool {
        self.records.len() == vault.len()
            && self
                .records
                .iter()
                .zip(vault)
                .all(|(held, new)| std::ptr::eq(&**held, &**new))
    }

    fn rebuild(&mut self, vault: Vec<CatalogueMap>) {
        self.folders.clear();
        self.bases.clear();
        self.names.clear();
        for (index, map) in vault.iter().enumerate() {
            self.folders
                .entry(map.folder_name.to_lowercase())
                .or_insert(index);
            self.bases
                .entry(base_folder_name(&map.folder_name))
                .or_insert(index);
            self.names
                .entry(map.display_name.trim().to_lowercase())
                .or_insert(index);
        }
        self.records = vault;
    }

    fn by_folder(&self, folder: &str) -> Option<&CatalogueMap> {
        let normalized = normalized_folder(folder);
        self.folders
            .get(&normalized)
            .or_else(|| self.bases.get(&base_folder_name(&normalized)))
            .map(|&index| &self.records[index])
    }

    fn by_name(&self, name: &str) -> Option<&CatalogueMap> {
        self.by_folder(name).or_else(|| {
            self.names
                .get(&name.trim().to_lowercase())
                .map(|&index| &self.records[index])
        })
    }
}

/// Bring `index` up to date with the catalogue in the state.
pub(super) fn sync_vault(
    card: &mut PlayerCard,
    index: impl Fn(&mut PlayerCard) -> &mut VaultIndex,
    cx: &App,
) {
    let held = std::mem::take(index(card));
    let stale = card.read(cx, |state| !held.matches(&state.maps.vault));
    *index(card) = held;
    if stale {
        let vault = card.read(cx, |state| state.maps.vault.clone());
        index(card).rebuild(vault);
    }
}

/// A map name as a folder: the last path part, without a scenario file or
/// archive extension, lower case (`normalizeMapName`).
fn normalized_folder(name: &str) -> String {
    let trimmed = name.trim().replace('\\', "/");
    let mut parts = trimmed.rsplit('/').filter(|part| !part.is_empty());
    let last = parts.next().unwrap_or_default().to_lowercase();
    if let Some(stem) = last.strip_suffix("_scenario.lua") {
        return parts
            .next()
            .map(str::to_lowercase)
            .unwrap_or_else(|| stem.to_owned());
    }
    last.strip_suffix(".zip")
        .or_else(|| last.strip_suffix(".fafmap"))
        .map(str::to_owned)
        .unwrap_or(last)
}

fn official_folder(name: &str) -> Option<&'static str> {
    let folder = base_folder_name(&normalized_folder(name));
    OFFICIAL_MAPS
        .into_iter()
        .find(|&(key, label)| key == folder || label.eq_ignore_ascii_case(name.trim()))
        .map(|(key, _)| key)
}

/// The preview service's small picture of a folder.
fn preview_url(folder: &str) -> Option<String> {
    if folder.is_empty() {
        return None;
    }
    let mut url = Url::parse("https://content.faforever.com/maps/previews/").ok()?;
    url.path_segments_mut()
        .ok()?
        .pop_if_empty()
        .push("small")
        .push(&format!("{folder}.png"));
    Some(url.into())
}

use crate::urls::upgraded_https as secure_url;

/// Where a map's small picture may be, best first. `map` is a folder when
/// `by_folder` (the results list, which prefers the preview service's clean
/// picture), else a display name (the map record).
fn picture_sources(vault: &VaultIndex, map: &str, by_folder: bool) -> Vec<String> {
    let record = if by_folder {
        vault.by_folder(map)
    } else {
        vault.by_name(map)
    };
    let official = official_folder(map).and_then(preview_url);
    let normalized = normalized_folder(map);
    let base = base_folder_name(&normalized);
    let from_record = record.and_then(|record| secure_url(&record.thumbnail_url));
    let record_folder = record.and_then(|record| preview_url(&record.folder_name.to_lowercase()));
    let candidates = if by_folder {
        vec![
            official,
            preview_url(&normalized),
            (base != normalized).then(|| preview_url(&base)).flatten(),
            from_record,
        ]
    } else {
        vec![
            from_record,
            official,
            record_folder,
            preview_url(&normalized),
        ]
    };
    let mut seen = HashSet::new();
    candidates
        .into_iter()
        .flatten()
        .filter(|url| seen.insert(url.clone()))
        .collect()
}

/// A map's small picture, `size` square: the generator's mark for a generated
/// map, else the first of its pictures that loads, else a placeholder.
pub(super) fn map_art(
    vault: &VaultIndex,
    map: &str,
    generated: bool,
    by_folder: bool,
    size: f32,
    cx: &App,
) -> AnyElement {
    let colors = tokens(cx).clone();
    let frame = div()
        .size(px(size))
        .flex_none()
        .overflow_hidden()
        .rounded(colors.radius("sm"))
        .border_1()
        .border_color(colors.border)
        .bg(colors.surface_raised);
    if generated {
        return frame
            .child(
                img(ImageSource::from(generated_placeholder()))
                    .size_full()
                    .object_fit(ObjectFit::Cover),
            )
            .into_any_element();
    }
    let placeholder: Rc<dyn Fn() -> AnyElement> = {
        let color = colors.subtle;
        let icon = (size * 0.45).round();
        Rc::new(move || {
            div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .child(svg().path("icons/map.svg").size(px(icon)).text_color(color))
                .into_any_element()
        })
    };
    let sources: Vec<ImageSource> = picture_sources(vault, map, by_folder)
        .into_iter()
        .map(ImageSource::from)
        .collect();
    frame
        .child(picture_chain(&sources, placeholder))
        .into_any_element()
}

fn picture_chain(sources: &[ImageSource], placeholder: Rc<dyn Fn() -> AnyElement>) -> AnyElement {
    let Some((source, rest)) = sources.split_first() else {
        return placeholder();
    };
    let rest = rest.to_vec();
    crate::http::pictures::img(source.clone())
        .size_full()
        .object_fit(ObjectFit::Cover)
        .with_loading({
            let placeholder = placeholder.clone();
            move || placeholder()
        })
        .with_fallback(move || picture_chain(&rest, placeholder.clone()))
        .into_any_element()
}

/// The picture every generated map shows before it is drawn.
fn generated_placeholder() -> Arc<Image> {
    static ART: OnceLock<Arc<Image>> = OnceLock::new();
    ART.get_or_init(|| {
        Arc::new(Image::from_bytes(
            ImageFormat::Png,
            include_bytes!("../../../../../ui/public/assets/mapgen-placeholder.png").to_vec(),
        ))
    })
    .clone()
}

#[cfg(test)]
mod tests {
    use super::*;
    // `gpui_kit::*` brings GPUI's own `test` attribute; the standard one is meant.
    use std::prelude::rust_2021::test;

    fn map(name: &str, games: i32, wins: i32, losses: i32, last: &str) -> PlayerMapStat {
        PlayerMapStat {
            map: name.into(),
            generated: false,
            games,
            wins,
            losses,
            draws: 0,
            last_played: last.into(),
        }
    }

    #[test]
    fn map_record_sorts_undecided_and_undated_maps_last_both_ways() {
        let maps = [
            map("Alpha", 5, 3, 2, "2026-01-02T00:00:00Z"),
            map("Beta", 9, 0, 0, ""),
            map("Gamma", 2, 2, 0, "2026-03-04T00:00:00Z"),
        ];
        let names =
            |rows: Vec<&PlayerMapStat>| rows.iter().map(|m| m.map.clone()).collect::<Vec<_>>();
        assert_eq!(
            names(sorted_maps(&maps, "", SortColumn::Games, false)),
            ["Beta", "Alpha", "Gamma"]
        );
        assert_eq!(
            names(sorted_maps(&maps, "", SortColumn::WinRate, false)),
            ["Gamma", "Alpha", "Beta"]
        );
        assert_eq!(
            names(sorted_maps(&maps, "", SortColumn::WinRate, true)),
            ["Alpha", "Gamma", "Beta"]
        );
        assert_eq!(
            names(sorted_maps(&maps, "", SortColumn::LastPlayed, true)),
            ["Alpha", "Gamma", "Beta"]
        );
        assert_eq!(
            names(sorted_maps(&maps, "", SortColumn::LastPlayed, false)),
            ["Gamma", "Alpha", "Beta"]
        );
        assert_eq!(
            names(sorted_maps(&maps, "amm", SortColumn::Map, true)),
            ["Gamma"]
        );
    }

    #[test]
    fn map_pictures_prefer_the_preview_service_for_a_folder() {
        let sources = picture_sources(&VaultIndex::default(), "canis_river.v0003", true);
        assert_eq!(
            sources,
            [
                "https://content.faforever.com/maps/previews/small/canis_river.v0003.png",
                "https://content.faforever.com/maps/previews/small/canis_river.png",
            ]
        );
        let official = picture_sources(&VaultIndex::default(), "Seton's Clutch", false);
        assert_eq!(
            official[0],
            "https://content.faforever.com/maps/previews/small/scmp_009.png"
        );
    }
}
