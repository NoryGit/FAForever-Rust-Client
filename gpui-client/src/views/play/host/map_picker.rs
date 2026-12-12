use std::hash::{BuildHasher, RandomState};
use std::ops::Range;

use faf_domain::state::maps::MapInstallStatus;
use faf_domain::state::settings::PreferenceList;
use gpui_kit::component::popover::Popover;
use serde_json::{json, Value};

use super::*;
use crate::tab_keys::tab_key_target;

const MAP_FILTERS: &str = "host.maps";
const MOD_SEARCH: &str = "host.mods";
const RANGES: [(&str, i32); 3] = [
    ("lobby.host.filterWidth", 80),
    ("lobby.host.filterHeight", 80),
    ("lobby.host.filterPlayers", 16),
];
const RANKING: [(Ranking, &str); 3] = [
    (Ranking::All, "lobby.host.filterRankedAll"),
    (Ranking::Ranked, "lobby.host.filterRankedOnly"),
    (Ranking::Unranked, "lobby.host.filterUnrankedOnly"),
];

#[derive(Clone, Default)]
pub(in crate::views::play) struct HostFilters {
    pub(super) maps: MapFilters,
    pub(super) mod_search: String,
}

impl HostFilters {
    pub(in crate::views::play) fn from_settings(prefs: &BrowsingPreferences) -> Self {
        let remembered = &prefs.remembered_filters;
        Self {
            maps: remembered
                .get(MAP_FILTERS)
                .and_then(|json| serde_json::from_str::<Value>(json).ok())
                .map(MapFilters::from_json)
                .unwrap_or_default(),
            mod_search: remembered
                .get(MOD_SEARCH)
                .and_then(|json| serde_json::from_str(json).ok())
                .unwrap_or_default(),
        }
    }
}

#[derive(Clone, Default)]
pub(super) struct MapFilters {
    pub map_search: String,
    pub width_km: MapRange,
    pub height_km: MapRange,
    pub player_count: MapRange,
    ranked_filter: Ranking,
    map_tab: MapTab,
}

/// The map list's tabs in strip order, with their label keys.
const MAP_TABS: [(MapTab, &str); 2] = [
    (MapTab::All, "lobby.host.mapTab.all"),
    (MapTab::Favorites, "lobby.host.mapTab.favorites"),
];

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum MapTab {
    #[default]
    All,
    Favorites,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Ranking {
    #[default]
    All,
    Ranked,
    Unranked,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct MapRange {
    low: Option<i32>,
    high: Option<i32>,
}

impl MapRange {
    fn contains(self, value: i32) -> bool {
        if self == Self::default() {
            return true;
        }
        value > 0
            && self.low.is_none_or(|low| value >= low)
            && self.high.is_none_or(|high| value <= high)
    }
}

pub(super) struct RangeInputs {
    pub low: Entity<InputState>,
    pub high: Entity<InputState>,
}

impl RangeInputs {
    pub fn new(range: MapRange, window: &mut Window, cx: &mut App) -> Self {
        let mut make = |key, value: Option<i32>, cx: &mut App| {
            new_input(
                window,
                cx,
                key,
                value.map(|n| n.to_string()).unwrap_or_default(),
            )
        };
        Self {
            low: make("lobby.host.minRatingPlaceholder", range.low, cx),
            high: make("lobby.host.maxRatingPlaceholder", range.high, cx),
        }
    }

    fn value(&self, max: i32, cx: &App) -> MapRange {
        let read = |input: &Entity<InputState>| {
            input
                .read(cx)
                .value()
                .trim()
                .parse::<i32>()
                .ok()
                .map(|value| value.clamp(1, max))
        };
        MapRange {
            low: read(&self.low),
            high: read(&self.high),
        }
    }
}

impl MapFilters {
    fn from_json(value: Value) -> Self {
        let range = |key: &str| {
            let parse = |bound: &str| {
                value[key][bound]
                    .as_i64()
                    .and_then(|n| i32::try_from(n).ok())
            };
            MapRange {
                low: parse("low"),
                high: parse("high"),
            }
        };
        Self {
            map_search: value["mapSearch"].as_str().unwrap_or_default().to_owned(),
            width_km: range("widthKm"),
            height_km: range("heightKm"),
            player_count: range("playerCount"),
            ranked_filter: match value["rankedFilter"].as_str() {
                Some("ranked") => Ranking::Ranked,
                Some("unranked") => Ranking::Unranked,
                _ => Ranking::All,
            },
            map_tab: if value["mapTab"].as_str() == Some("favorites") {
                MapTab::Favorites
            } else {
                MapTab::All
            },
        }
    }

    fn to_json(&self) -> String {
        let range = |range: MapRange| json!({ "low": range.low, "high": range.high });
        json!({
            "mapSearch": self.map_search,
            "widthKm": range(self.width_km),
            "heightKm": range(self.height_km),
            "playerCount": range(self.player_count),
            "rankedFilter": match self.ranked_filter { Ranking::All => "all", Ranking::Ranked => "ranked", Ranking::Unranked => "unranked" },
            "mapTab": if self.map_tab == MapTab::Favorites { "favorites" } else { "all" },
        }).to_string()
    }

    fn matches(&self, map: &HostMap, query: &str) -> bool {
        let (players, width, height) = map.meta.unwrap_or_default();
        (map.title.to_lowercase().contains(query) || map.folder.to_lowercase().contains(query))
            && self.player_count.contains(players)
            && self.width_km.contains(maps::kilometres(width))
            && self.height_km.contains(maps::kilometres(height))
            && (self.ranked_filter == Ranking::All
                || map.ranked == (self.ranked_filter == Ranking::Ranked))
    }

    fn active(&self) -> usize {
        [self.width_km, self.height_km, self.player_count]
            .into_iter()
            .filter(|range| *range != MapRange::default())
            .count()
            + usize::from(self.ranked_filter != Ranking::All)
    }
}

impl HostEditor {
    fn read_map_filters(&self, cx: &App) -> MapFilters {
        MapFilters {
            map_search: self.search.read(cx).value().to_string(),
            width_km: self.map_ranges[0].value(RANGES[0].1, cx),
            height_km: self.map_ranges[1].value(RANGES[1].1, cx),
            player_count: self.map_ranges[2].value(RANGES[2].1, cx),
            ..self.filters.clone()
        }
    }

    pub(super) fn remember_filters(&self, cx: &App) -> Option<HostFilters> {
        let memory = self
            .core
            .read(cx)
            .read(|state| state.settings.general.filter_memory);
        if memory == FilterMemory::Never {
            return None;
        }
        let filters = HostFilters {
            maps: self.read_map_filters(cx),
            mod_search: self.mod_picker.search.read(cx).value().to_string(),
        };
        if memory == FilterMemory::Restart {
            self.core
                .read(cx)
                .dispatch(SettingsCommand::PatchRememberedFilters {
                    changes: [
                        (MAP_FILTERS.into(), Some(filters.maps.to_json())),
                        (
                            MOD_SEARCH.into(),
                            Some(Value::String(filters.mod_search.clone()).to_string()),
                        ),
                    ]
                    .into(),
                });
        }
        Some(filters)
    }

    fn favorite(&self, folder: &str) -> bool {
        self.favorites.contains(&folder.to_lowercase())
    }

    fn toggle_favorite(&self, folder: &str, cx: &App) {
        let member = self.core.read(cx).read(|state| {
            !state
                .settings
                .browsing
                .favorite_maps
                .iter()
                .any(|map| map.eq_ignore_ascii_case(folder))
        });
        self.core.read(cx).dispatch(SettingsCommand::SetListMember {
            list: PreferenceList::FavoriteMaps,
            value: folder.into(),
            member,
        });
    }

    pub(super) fn chosen_map(&self, cx: &App) -> Option<&HostMap> {
        let filters = self.read_map_filters(cx);
        let query = filters.map_search.trim().to_lowercase();
        let available = || {
            self.catalog
                .iter()
                .filter(|map| filters.matches(map, &query))
        };
        available()
            .find(|map| map.folder.eq_ignore_ascii_case(&self.map))
            .or_else(|| {
                available().find(|map| filters.map_tab == MapTab::All || self.favorite(&map.folder))
            })
            .or_else(|| available().next())
    }

    pub(super) fn maps(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = tokens(cx).clone();
        let filters = self.read_map_filters(cx);
        let query = filters.map_search.trim().to_lowercase();
        let available: Vec<_> = self
            .catalog
            .iter()
            .enumerate()
            .filter(|(_, map)| filters.matches(map, &query))
            .map(|(index, _)| index)
            .collect();
        let favorites = available
            .iter()
            .copied()
            .filter(|&index| self.favorite(&self.catalog[index].folder))
            .collect::<Vec<_>>();
        let total = available.len();
        let stars = favorites.len();
        let entries = if filters.map_tab == MapTab::All {
            available
        } else {
            favorites
        };
        let shown = entries.len();
        let chosen = self.chosen_map(cx).map(|map| map.folder.clone());
        let random_entries = entries.clone();
        let view = cx.weak_entity();
        let active = filters.active();
        let filter_label = t("lobby.host.filter");
        let filter_label = if active > 0 {
            format!("{filter_label} ({active})")
        } else {
            filter_label
        };
        dialog::host_column(&colors)
            .h_full()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(dialog::column_title("lobby.host.map", "maps", &colors))
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(colors.muted)
                            .child(crate::i18n::t_count("lobby.host.mapCount", shown as i64)),
                    ),
            )
            .child(
                div()
                    .id("host-map-tabs")
                    .role(Role::TabList)
                    .aria_label(t("lobby.host.map"))
                    .flex()
                    // The web `.section-tabs` gap between tabs.
                    .gap(px(4.))
                    .border_b_1()
                    .border_color(colors.border)
                    .children(MAP_TABS.into_iter().zip([total, stars]).enumerate().map(
                        |(index, ((tab, key), count))| {
                            let focus = self.map_tab_focus.clone();
                            let selected = filters.map_tab == tab;
                            crate::controls::button(key)
                                .h(px(30.))
                                .flex_1()
                                .ghost()
                                .rounded_none()
                                .border_b_2()
                                .border_color(if selected {
                                    colors.accent
                                } else {
                                    colors.border.opacity(0.)
                                })
                                .label(t_args(key, &[("count", &count.to_string())]))
                                .role(Role::Tab)
                                .selected(selected)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.filters.map_tab = tab;
                                    cx.notify();
                                }))
                                .track_focus(&focus[index])
                                // One Tab stop for the strip; arrows move between the tabs.
                                .tab_index(if selected { 0 } else { -1 })
                                .on_key_down(cx.listener(
                                    move |this, event: &KeyDownEvent, window, cx| {
                                        let Some(next) =
                                            tab_key_target(event, index, MAP_TABS.len())
                                        else {
                                            return;
                                        };
                                        focus[next].focus(window, cx);
                                        this.filters.map_tab = MAP_TABS[next].0;
                                        cx.notify();
                                        cx.stop_propagation();
                                    },
                                ))
                        },
                    )),
            )
            .child(
                div()
                    .flex()
                    .gap(colors.space(1))
                    .child(
                        div().min_w_0().flex_1().child(
                            input(&self.search, "lobby.host.searchMapsAria")
                                .bg(colors.bg)
                                .prefix(crate::theme::icon("search").size(px(13.))),
                        ),
                    )
                    .child(
                        Popover::new("host-map-filters")
                            .open(self.filters_open)
                            .on_open_change(cx.listener(|this, open: &bool, _, cx| {
                                this.filters_open = *open;
                                cx.notify();
                            }))
                            .trigger(
                                crate::controls::button("host-map-filter")
                                    .h(px(32.))
                                    .label(filter_label)
                                    .icon(crate::theme::icon("filter").size(px(13.)))
                                    .aria_expanded(self.filters_open),
                            )
                            .content(move |_, _, cx| {
                                view.update(cx, |editor, cx| editor.map_filter_controls(cx))
                                    .unwrap_or_else(|_| div())
                            }),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .overflow_hidden()
                    .border_1()
                    .border_color(colors.border)
                    .rounded(colors.radius("md"))
                    .bg(colors.bg)
                    .when(shown == 0, |node| {
                        node.child(
                            div()
                                .p(colors.space(3))
                                .text_center()
                                .text_size(px(12.))
                                .text_color(colors.muted)
                                .child(t(
                                    if filters.map_tab == MapTab::Favorites
                                        && self.favorites.is_empty()
                                    {
                                        "lobby.host.noFavoriteMaps"
                                    } else {
                                        "lobby.host.noMaps"
                                    },
                                )),
                        )
                    })
                    .when(shown > 0, |node| {
                        let colors = colors.clone();
                        node.child(
                            div()
                                .id("host-available-maps")
                                .role(Role::ListBox)
                                .aria_label(t("lobby.host.availableMaps"))
                                .flex_1()
                                .min_h_0()
                                .flex()
                                .flex_col()
                                .child(
                                    uniform_list(
                                        "host-map-rows",
                                        shown,
                                        cx.processor(move |this, range: Range<usize>, _, cx| {
                                            range
                                                .filter_map(|index| {
                                                    let map =
                                                        this.catalog.get(*entries.get(index)?)?;
                                                    let folder = map.folder.clone();
                                                    let member = this.favorite(&folder);
                                                    let selected = chosen.as_ref() == Some(&folder);
                                                    let star = t_args(
                                                        if member {
                                                            "lobby.host.unfavorite"
                                                        } else {
                                                            "lobby.host.favorite"
                                                        },
                                                        &[("name", &map.title)],
                                                    );
                                                    let select_folder = folder.clone();
                                                    let metadata = map_metadata(map);
                                                    Some(
                                                        div()
                                                            .w_full()
                                                            .h(px(34.))
                                                            .bg(if selected {
                                                                colors.surface_raised
                                                            } else {
                                                                colors.bg
                                                            })
                                                            .border_b_1()
                                                            .border_color(colors.border)
                                                            .flex()
                                                            .items_center()
                                                            .child(
                                                                crate::controls::button(
                                                                    SharedString::from(format!(
                                                                        "host-map-{index}"
                                                                    )),
                                                                )
                                                                .h(px(33.))
                                                                .rounded_none()
                                                                .flex_1()
                                                                .min_w_0()
                                                                .justify_start()
                                                                .ghost()
                                                                .role(Role::ListBoxOption)
                                                                .selected(selected)
                                                                .accessibility_label(
                                                                    map.title.clone(),
                                                                )
                                                                .child(
                                                                    div()
                                                                        .w_full()
                                                                        .truncate()
                                                                        .text_left()
                                                                        .flex()
                                                                        .items_center()
                                                                        .gap(colors.space(1))
                                                                        .child(
                                                                            div()
                                                                                .flex_1()
                                                                                .min_w_0()
                                                                                .truncate()
                                                                                .child(
                                                                                    map.title
                                                                                        .clone(),
                                                                                ),
                                                                        )
                                                                        .child(
                                                                            div()
                                                                                .text_size(px(11.))
                                                                                .text_color(
                                                                                    colors.muted,
                                                                                )
                                                                                .child(metadata),
                                                                        ),
                                                                )
                                                                .on_click(cx.listener(
                                                                    move |this, _, _, cx| {
                                                                        this.map.clone_from(
                                                                            &select_folder,
                                                                        );
                                                                        cx.notify();
                                                                    },
                                                                )),
                                                            )
                                                            .child(
                                                                crate::controls::button((
                                                                    "host-map-star",
                                                                    index,
                                                                ))
                                                                .ghost()
                                                                .h(px(32.))
                                                                .w(px(32.))
                                                                .icon(
                                                                    crate::theme::icon("star")
                                                                        .size(px(14.)),
                                                                )
                                                                .tooltip(star)
                                                                .selected(member)
                                                                .on_click(cx.listener(
                                                                    move |this, _, _, cx| {
                                                                        this.toggle_favorite(
                                                                            &folder, cx,
                                                                        )
                                                                    },
                                                                )),
                                                            ),
                                                    )
                                                })
                                                .collect()
                                        }),
                                    )
                                    .w_full()
                                    .flex_1()
                                    .min_h_0(),
                                ),
                        )
                    }),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(colors.space(1))
                    .child(
                        button("host-random-map", "lobby.host.randomMap")
                            .icon(crate::theme::icon("refresh").size(px(14.)))
                            .tooltip(t("lobby.host.randomTitle"))
                            .disabled(shown == 0)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let Some(index) = random_entries.get(
                                    RandomState::new().hash_one(0) as usize
                                        % random_entries.len().max(1),
                                ) else {
                                    return;
                                };
                                if let Some(map) = this.catalog.get(*index) {
                                    this.map.clone_from(&map.folder);
                                    cx.notify();
                                }
                            })),
                    )
                    .child(
                        button("host-generate-map", "lobby.host.generateMap")
                            .icon(crate::theme::icon("plus").size(px(14.)))
                            .tooltip(t("lobby.host.generateTitle"))
                            .on_click(
                                cx.listener(|this, _, window, cx| this.open_generator(window, cx)),
                            ),
                    ),
            )
    }

    fn map_filter_controls(&self, cx: &mut Context<Self>) -> Div {
        let colors = tokens(cx).clone();
        let view = cx.weak_entity();
        let ranked = filters::choice_menu(
            "host-rated-filter",
            None,
            self.filters.ranked_filter,
            &RANKING,
            move |ranked, _, cx| {
                let _ = view.update(cx, |this, cx| {
                    this.filters.ranked_filter = ranked;
                    cx.notify();
                });
            },
        );
        div()
            .flex()
            .flex_col()
            .gap(colors.space(2))
            .w(px(240.))
            .child(field("lobby.host.filterRanked", ranked, cx))
            .children(
                self.map_ranges
                    .iter()
                    .zip(RANGES)
                    .map(|(range, (label, _))| {
                        div()
                            .flex()
                            .flex_col()
                            .gap(colors.space(1))
                            .child(div().text_color(colors.muted).child(t(label)))
                            .child(
                                div()
                                    .flex()
                                    .gap(colors.space(1))
                                    .child(div().flex_1().min_w_0().child(
                                        Input::new(&range.low).h(px(32.)).aria_label(format!(
                                            "{} {}",
                                            t(label),
                                            t("lobby.host.minRatingPlaceholder")
                                        )),
                                    ))
                                    .child(div().flex_1().min_w_0().child(
                                        Input::new(&range.high).h(px(32.)).aria_label(format!(
                                            "{} {}",
                                            t(label),
                                            t("lobby.host.maxRatingPlaceholder")
                                        )),
                                    )),
                            )
                    }),
            )
            .child(
                button("reset-host-map-filters", "lobby.host.filterReset").on_click(cx.listener(
                    |this, _, window, cx| {
                        this.filters.ranked_filter = Ranking::All;
                        for input in [&this.search].into_iter().chain(
                            this.map_ranges
                                .iter()
                                .flat_map(|range| [&range.low, &range.high]),
                        ) {
                            input.update(cx, |input, cx| input.set_value("", window, cx));
                        }
                        cx.notify();
                    },
                )),
            )
    }

    fn open_generator(&self, window: &mut Window, cx: &mut Context<Self>) {
        let host = cx.weak_entity();
        let on_generated: crate::views::maps::generator::OnGenerated =
            std::rc::Rc::new(move |maps, window, cx| {
                let Some(first) = maps.into_iter().next() else {
                    return;
                };
                let _ = host.update(cx, |editor, cx| {
                    editor.uncatalogued = Some(first.clone());
                    editor.map.clone_from(&first);
                    editor.filters = MapFilters::default();
                    for input in [&editor.search].into_iter().chain(
                        editor
                            .map_ranges
                            .iter()
                            .flat_map(|range| [&range.low, &range.high]),
                    ) {
                        input.update(cx, |input, cx| input.set_value("", window, cx));
                    }
                    editor.refresh(&StateChanged([Slice::Maps].into()), cx);
                    editor.core.read(cx).dispatch(MapsCommand::LoadInstalled);
                });
            });
        crate::views::maps::generator::open(self.core.clone(), Some(on_generated), window, cx);
    }

    pub(super) fn map_details(
        &mut self,
        map: Option<HostMap>,
        width: f32,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let colors = tokens(cx).clone();
        let title = dialog::column_title("lobby.host.selectedMap", "info", &colors);
        let preview_size = (width - 44.).clamp(100., 260.);
        let mut column = div()
            .id("host-map-details-body")
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .gap(colors.space(3))
            .p(px(10.))
            .bg(colors.bg)
            .rounded(colors.radius("md"))
            .border_1()
            .border_color(colors.border);
        let Some(map) = map else {
            return dialog::host_column(&colors).h_full().child(title).child(
                column
                    .child(
                        div()
                            .size(px(preview_size))
                            .flex()
                            .items_center()
                            .justify_center()
                            .bg(colors.bg)
                            .rounded(colors.radius("md"))
                            .border_1()
                            .border_color(colors.border)
                            .child(
                                crate::theme::icon("maps")
                                    .size(px(32.))
                                    .text_color(colors.muted),
                            ),
                    )
                    .child(t("lobby.host.selectMap")),
            );
        };
        let art = self
            .art
            .image(&self.core, &self.map_index, &map.folder, true, cx);
        let favorite = self.favorite(&map.folder);
        let copy_title = map.title.clone();
        let copied = self.copied_map.as_ref() == Some(&map.folder);
        let copy_folder = map.folder.clone();
        let zoom_map = map.clone();
        let delete_map = map.clone();
        let generated_folder = map.folder.clone();
        let favorite_folder = map.folder.clone();
        let can_generate = is_generated_map(&map.folder) && !map.installed;
        let (installing, generating) = self.core.read(cx).read(|state| {
            (
                matches!(
                    state.maps.install_status,
                    MapInstallStatus::Installing { .. }
                ),
                state.map_generator.status.is_busy(),
            )
        });
        let name_row = div()
            .flex()
            .items_center()
            .gap(colors.space(1))
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(map.title.clone()),
            )
            .child(
                crate::controls::button("copy-host-map-name")
                    .ghost()
                    .h(px(30.))
                    .icon(crate::theme::icon(if copied { "check" } else { "copy" }).size(px(14.)))
                    .tooltip(t(if copied {
                        "lobby.host.mapTitleCopied"
                    } else {
                        "lobby.host.copyMapTitle"
                    }))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(copy_title.clone()));
                        this.copied_map = Some(copy_folder.clone());
                        cx.notify();
                    })),
            )
            .child(
                div()
                    .flex_none()
                    .px(colors.space(1))
                    .text_size(px(11.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .rounded(colors.radius("sm"))
                    .border_1()
                    .border_color(if map.ranked { colors.ok } else { colors.error }.opacity(0.35))
                    .bg(if map.ranked { colors.ok } else { colors.error }.opacity(0.12))
                    .text_color(colors.color(if map.ranked { "ok-text" } else { "error-text" }))
                    .child(
                        t(if map.ranked {
                            "maps.view.ranked"
                        } else {
                            "maps.view.unranked"
                        })
                        .to_uppercase(),
                    ),
            );
        column = column
            .child(
                div()
                    .id("enlarge-host-map")
                    .role(Role::Button)
                    .aria_label(t_args("maps.preview.enlarge", &[("name", &map.title)]))
                    .tab_index(0)
                    .size(px(preview_size))
                    .mx_auto()
                    .flex_none()
                    .bg(colors.bg)
                    .overflow_hidden()
                    .rounded(colors.radius("sm"))
                    .cursor_pointer()
                    .border_1()
                    .border_color(colors.border)
                    .focus_visible(|s| s.border_color(colors.accent))
                    .child(art)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.open_map_zoom(&zoom_map, window, cx)
                    }))
                    .on_key_down(cx.listener({
                        let map = map.clone();
                        move |this, event: &KeyDownEvent, window, cx| {
                            if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                                this.open_map_zoom(&map, window, cx);
                                cx.stop_propagation();
                            }
                        }
                    })),
            )
            .child(name_row)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child({
                        let players = map.meta.map_or(0, |(players, _, _)| players);
                        detail(
                            "lobby.browser.players",
                            if players > 0 {
                                players.to_string()
                            } else {
                                t("common.notAvailable")
                            },
                            cx,
                        )
                    })
                    .child(detail(
                        "lobby.browser.mapSize",
                        map.meta
                            .and_then(|(_, width, height)| maps::dimensions(width, height))
                            .unwrap_or_else(|| t("common.notAvailable")),
                        cx,
                    ))
                    .when(map.version.is_some() || map.author.is_some(), |facts| {
                        facts
                            .child(detail(
                                "lobby.host.mapAuthor",
                                map.author
                                    .unwrap_or_else(|| t("lobby.host.mapAuthorUnknown")),
                                cx,
                            ))
                            .child(detail(
                                "lobby.host.mapVersion",
                                map.version.unwrap_or_else(|| t("common.notAvailable")),
                                cx,
                            ))
                    }),
            )
            .child(div().text_size(px(11.)).text_color(colors.muted).child(
                if map.description.is_empty() {
                    t("lobby.host.noDescription")
                } else {
                    map.description
                },
            ))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap(colors.space(1))
                    .child(
                        button(
                            "host-favorite",
                            if favorite {
                                "lobby.browser.removeFavoriteMap"
                            } else {
                                "lobby.browser.addFavoriteMap"
                            },
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.toggle_favorite(&favorite_folder, cx)
                        })),
                    )
                    .when(can_generate, |row| {
                        row.child(
                            button(
                                "host-regenerate-map",
                                if generating {
                                    "lobby.details.generatingMap"
                                } else {
                                    "lobby.details.generateMap"
                                },
                            )
                            .disabled(generating)
                            .on_click(cx.listener(
                                move |this, _, _, cx| {
                                    crate::views::maps::generator::start_run(
                                        &this.core,
                                        MapGeneratorCommand::GenerateNamed {
                                            map_name: generated_folder.clone(),
                                        },
                                        cx,
                                    );
                                },
                            )),
                        )
                    })
                    .when(map.installed, |row| {
                        row.child(
                            crate::controls::button("host-delete-map")
                                .ghost()
                                .h(px(32.))
                                .icon(crate::theme::icon("trash").size(px(14.)))
                                .tooltip(t("lobby.host.deleteMap"))
                                .disabled(installing)
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.confirm_delete(&delete_map, window, cx)
                                })),
                        )
                    }),
            );
        dialog::host_column(&colors)
            .h_full()
            .child(title)
            .child(column)
    }

    fn open_map_zoom(&mut self, map: &HostMap, window: &mut Window, cx: &mut Context<Self>) {
        use crate::views::map_zoom::{zoomable, ZoomState};
        let view = cx.weak_entity();
        let map = map.clone();
        let zoom = cx.new(|cx| ZoomState::new(map.title.clone(), cx));
        let copied = std::rc::Rc::new(std::cell::Cell::new(false));
        // The web's `MapPreviewDialog`: the map's name with its copy button,
        // the size and players under it, and the square picture.
        window.open_dialog(cx, move |dialog, window, cx| {
            let side = crate::views::map_zoom::preview_side(window, false);
            let possible = view.update(cx, |editor, cx| {
                let art = editor
                    .art
                    .image(&editor.core, &editor.map_index, &map.folder, true, cx);
                let source = maps::large_preview_copy(
                    &editor.core,
                    &map.folder,
                    editor.map_index.find(&map.folder),
                    cx,
                );
                zoomable(&zoom, art, source, px(side), cx)
            });
            let copy_text = map.title.clone();
            let mark = copied.clone();
            let copy = crate::views::map_zoom::copy_name_button(
                "host-map-zoom-copy",
                copied.get(),
                false,
                cx,
            )
            .on_click(move |_, window, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(copy_text.clone()));
                mark.set(true);
                window.refresh();
            });
            let meta = map_metadata(&map);
            let meta = if meta.is_empty() {
                t("lobby.host.playersUnstated")
            } else {
                meta
            };
            crate::views::map_zoom::preview_frame(dialog, side, cx).child(
                div()
                    .flex()
                    .flex_col()
                    .gap(tokens(cx).space(2))
                    .w(px(side))
                    .max_w_full()
                    .child(crate::views::map_zoom::preview_header(
                        map.title.clone(),
                        Some(copy),
                        Some(meta.into_any_element()),
                        cx,
                    ))
                    .children(possible.ok()),
            )
        });
    }

    fn confirm_delete(&self, map: &HostMap, window: &mut Window, cx: &mut Context<Self>) {
        let view = cx.weak_entity();
        let map = map.clone();
        window.open_dialog(cx, move |dialog, _, cx| {
            let gap = tokens(cx).space(2);
            let view = view.clone();
            let folder = map.folder.clone();
            dialog
                .title(t("maps.vault.uninstallTitle"))
                .width(px(400.))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(gap)
                        .child(t_args("maps.vault.uninstallBody", &[("map", &map.title)]))
                        .child(actions(
                            gap,
                            button("cancel-delete-host-map", "common.cancel")
                                .on_click(|_, window, cx| window.close_dialog(cx)),
                            button("confirm-delete-host-map", "maps.vault.uninstallConfirm")
                                .danger()
                                .on_click(move |_, window, cx| {
                                    let _ = view.update(cx, |editor, cx| {
                                        if editor.uncatalogued.as_ref().is_some_and(|current| {
                                            current.eq_ignore_ascii_case(&folder)
                                        }) && !is_generated_map(&folder)
                                        {
                                            editor.uncatalogued = None;
                                        }
                                        editor.core.read(cx).dispatch(MapsCommand::UninstallMap {
                                            folder_name: folder.clone(),
                                        });
                                    });
                                    window.close_dialog(cx);
                                }),
                        )),
                )
        });
    }
}

fn map_metadata(map: &HostMap) -> String {
    let (players, width, height) = map.meta.unwrap_or_default();
    let parts: Vec<_> = (players > 0)
        .then(|| crate::i18n::t_count("lobby.host.mapPlayersShort", i64::from(players)))
        .into_iter()
        .chain(maps::dimensions(width, height))
        .collect();
    if parts.is_empty() {
        t("lobby.host.playersUnstated")
    } else {
        parts.join(" · ")
    }
}

fn detail(label: &str, value: String, cx: &App) -> Div {
    div()
        .flex()
        .justify_between()
        .items_baseline()
        .gap(tokens(cx).space(2))
        .text_size(px(11.))
        .child(div().text_color(tokens(cx).muted).child(t(label)))
        .child(
            div()
                .text_right()
                .font_weight(FontWeight::SEMIBOLD)
                .child(value),
        )
}

#[cfg(test)]
use std::prelude::rust_2021::test;

#[cfg(test)]
#[test]
fn host_map_ranges_are_inclusive_and_unknown_sizes_require_unbounded_filters() {
    let range = MapRange {
        low: Some(10),
        high: Some(20),
    };
    assert!(range.contains(10));
    assert!(range.contains(20));
    assert!(!range.contains(9));
    assert!(!range.contains(21));
    assert!(!range.contains(0));
    assert!(MapRange::default().contains(0));

    let map = HostMap {
        folder: "test_map.v0001".into(),
        title: "Test Map".into(),
        meta: Some((8, 512, 1024)),
        description: String::new(),
        author: None,
        version: None,
        ranked: true,
        installed: true,
    };
    let filters = MapFilters {
        width_km: range,
        height_km: MapRange {
            low: None,
            high: Some(20),
        },
        player_count: MapRange {
            low: Some(8),
            high: None,
        },
        ranked_filter: Ranking::Ranked,
        ..Default::default()
    };
    assert_eq!(filters.active(), 4);
    assert!(filters.matches(&map, "test_map"));
    assert!(!filters.matches(
        &HostMap {
            ranked: false,
            ..map
        },
        "test_map"
    ));
}
