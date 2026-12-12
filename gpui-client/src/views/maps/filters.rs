use crate::menu::AccessibleMenu;
use std::collections::HashMap;
use std::rc::Rc;

use faf_domain::protocol::vault_query::MapSortField;
use faf_domain::state::maps::base_folder_name;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::menu::PopupMenuItem;
use gpui_kit::component::Sizable;
use gpui_kit::prelude::FluentBuilder;
use serde_json::{json, Value};

use super::*;
use crate::views::date_input;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Preset {
    Featured,
    Favorites,
    Mine,
    All,
    Rating,
    Newest,
    Played,
    Ranked,
    Custom,
    BuiltIn,
}

const VAULT_PRESETS: [Preset; 7] = [
    Preset::Featured,
    Preset::Favorites,
    Preset::Mine,
    Preset::All,
    Preset::Rating,
    Preset::Newest,
    Preset::Played,
];
const INSTALLED_PRESETS: [Preset; 5] = [
    Preset::All,
    Preset::Favorites,
    Preset::Ranked,
    Preset::Custom,
    Preset::BuiltIn,
];

impl Preset {
    pub fn parse(value: &str) -> Self {
        VAULT_PRESETS
            .into_iter()
            .chain(INSTALLED_PRESETS)
            .find(|preset| preset.value() == value)
            .unwrap_or(Self::Featured)
    }

    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Featured => "maps.view.preset.recommended",
            Self::Favorites => "maps.view.preset.favorites",
            Self::Mine => "maps.view.preset.mine",
            Self::All => "maps.view.preset.all",
            Self::Rating => "maps.view.preset.rating",
            Self::Newest => "maps.view.preset.newest",
            Self::Played => "maps.view.preset.played",
            Self::Ranked => "maps.view.ranked",
            Self::Custom => "maps.view.preset.custom",
            Self::BuiltIn => "maps.view.preset.builtin",
        }
    }

    pub fn value(self) -> &'static str {
        match self {
            Self::Featured => "recommended",
            Self::Favorites => "favorites",
            Self::Mine => "mine",
            Self::All => "all",
            Self::Rating => "rating",
            Self::Newest => "newest",
            Self::Played => "played",
            Self::Ranked => "ranked",
            Self::Custom => "custom",
            Self::BuiltIn => "builtin",
        }
    }

    fn sort(self) -> Sort {
        match self {
            Self::Newest | Self::Mine => Sort::Newest,
            Self::Played => Sort::Played,
            Self::All => Sort::Name,
            _ => Sort::Rating,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Sort {
    Rating,
    Newest,
    Played,
    Name,
    Size,
    Downloaded,
    Players,
}

const VAULT_SORTS: [Sort; 6] = [
    Sort::Rating,
    Sort::Newest,
    Sort::Played,
    Sort::Name,
    Sort::Size,
    Sort::Downloaded,
];
const INSTALLED_SORTS: [Sort; 6] = [
    Sort::Name,
    Sort::Size,
    Sort::Players,
    Sort::Newest,
    Sort::Rating,
    Sort::Downloaded,
];

impl Sort {
    pub fn parse(value: &str) -> Option<Self> {
        VAULT_SORTS
            .into_iter()
            .chain(INSTALLED_SORTS)
            .find(|sort| sort.value() == value)
    }

    pub fn value(self) -> &'static str {
        match self {
            Self::Rating => "rating",
            Self::Newest => "newest",
            Self::Played => "played",
            Self::Name => "name",
            Self::Size => "size",
            Self::Downloaded => "downloaded",
            Self::Players => "players",
        }
    }

    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Rating => "maps.view.preset.rating",
            Self::Newest => "maps.view.preset.newest",
            Self::Played => "maps.view.preset.played",
            Self::Name => "maps.view.sort.name",
            Self::Size => "maps.view.sort.size",
            Self::Downloaded => "maps.view.sort.downloaded",
            Self::Players => "maps.view.sort.players",
        }
    }

    fn field(self) -> MapSortField {
        match self {
            Self::Newest => MapSortField::Newest,
            Self::Played => MapSortField::Played,
            Self::Name => MapSortField::Name,
            Self::Size => MapSortField::Size,
            _ => MapSortField::Rating,
        }
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum Installation {
    #[default]
    Any,
    Installed,
    Available,
}

impl Installation {
    pub fn matches(self, installed: bool) -> bool {
        match self {
            Self::Any => true,
            Self::Installed => installed,
            Self::Available => !installed,
        }
    }

    pub fn is_any(self) -> bool {
        self == Self::Any
    }
}

#[derive(Clone)]
pub(super) struct Filters {
    pub preset: Preset,
    pub sort: Sort,
    pub install_filter: Installation,
    query: MapVaultQuery,
}

impl Filters {
    pub fn vault(preset: Preset) -> Self {
        Self {
            preset,
            sort: preset.sort(),
            install_filter: Installation::Any,
            query: MapVaultQuery::default(),
        }
    }

    pub fn installed() -> Self {
        Self::vault(Preset::All)
    }

    pub fn query(&self, player_id: Option<i32>, page: u32, size: u32) -> MapVaultQuery {
        let own = self.preset == Preset::Mine;
        MapVaultQuery {
            author_id: player_id.filter(|_| own),
            include_hidden: own || self.query.include_hidden,
            recommended: self.preset == Preset::Featured,
            sort_by: self.sort.field(),
            sort_descending: self.sort != Sort::Name,
            page,
            page_size: size,
            ..self.query.clone()
        }
    }

    pub fn restore(&mut self, raw: &str, online: bool) {
        let Ok(value) = serde_json::from_str::<Value>(raw) else {
            return;
        };
        let fields = if online {
            &value
        } else {
            if let Some(preset) = value["preset"].as_str().map(Preset::parse) {
                if INSTALLED_PRESETS.contains(&preset) {
                    self.preset = preset;
                }
            }
            &value["draft"]
        };
        self.restore_fields(fields, online);
    }

    fn restore_fields(&mut self, fields: &Value, online: bool) {
        let text = |key: &str| fields[key].as_str().unwrap_or_default().to_string();
        let int = |key: &str| {
            fields[key]
                .as_i64()
                .and_then(|value| i32::try_from(value).ok())
        };
        let rating = |key: &str| {
            fields[key]
                .as_f64()
                .map(|rating| (rating * 10.).round() as i32)
        };
        self.query.search = text("search");
        self.query.author = text("author");
        self.query.after = text("createdAfter");
        self.query.before = text("createdBefore");
        self.query.include_hidden = fields["showHidden"].as_bool().unwrap_or(false);
        self.query.min_players = int("minimumPlayers");
        self.query.max_players = int("maximumPlayers");
        self.query.min_rating_tenths = rating("minimumRating");
        self.query.max_rating_tenths = rating("maximumRating");
        self.query.width = int("width").unwrap_or_default();
        self.query.height = int("height").unwrap_or_default();
        self.query.ranked = match fields["ranked"].as_str() {
            Some("ranked") => Some(true),
            Some("unranked") => Some(false),
            _ => None,
        };
        if online {
            self.sort = fields["sort"]
                .as_str()
                .and_then(Sort::parse)
                .filter(|sort| VAULT_SORTS.contains(sort))
                .unwrap_or(self.sort);
            self.install_filter = match fields["installFilter"].as_str() {
                Some("installed") => Installation::Installed,
                Some("available") => Installation::Available,
                _ => Installation::Any,
            };
        }
    }

    pub fn encode(&self, online: bool) -> Value {
        let query = &self.query;
        let fields = json!({
            "search": query.search, "author": query.author,
            "sort": self.sort.value(),
            "ranked": match query.ranked { Some(true) => "ranked", Some(false) => "unranked", None => "all" },
            "installFilter": match self.install_filter { Installation::Any => "all", Installation::Installed => "installed", Installation::Available => "available" },
            "createdAfter": query.after, "createdBefore": query.before,
            "showHidden": query.include_hidden,
            "minimumPlayers": query.min_players, "maximumPlayers": query.max_players,
            "minimumRating": query.min_rating_tenths.map(|value| f64::from(value) / 10.),
            "maximumRating": query.max_rating_tenths.map(|value| f64::from(value) / 10.),
            "width": query.width, "height": query.height,
        });
        if online {
            fields
        } else {
            json!({ "draft": fields, "preset": self.preset.value() })
        }
    }

    pub fn from_saved(raw: &str) -> Option<Self> {
        let value = serde_json::from_str::<Value>(raw).ok()?;
        let category = value["category"].as_str()?;
        let preset = VAULT_PRESETS
            .into_iter()
            .find(|preset| preset.value() == category)?;
        (value["version"].as_u64() == Some(1) && value["filters"].is_object()).then(|| {
            let mut filters = Self::vault(preset);
            filters.restore_fields(&value["filters"], true);
            filters
        })
    }

    pub fn installed_results(
        &self,
        installed: &[InstalledMap],
        index: &MapIndex,
        favorites: &HashSet<String>,
    ) -> Vec<InstalledMap> {
        let query = &self.query;
        let name = query.search.to_lowercase();
        let author = query.author.to_lowercase();
        let mut results: Vec<_> = installed
            .iter()
            .filter_map(|map| {
                let meta = index.find(&map.folder_name);
                let official = official_map(&map.folder_name);
                let ranked = meta.map_or(official, |map| map.ranked);
                let by_preset = match self.preset {
                    Preset::Favorites => favorites.contains(&map.folder_name.to_lowercase()),
                    Preset::Ranked => ranked,
                    Preset::Custom => !official,
                    Preset::BuiltIn => official,
                    _ => true,
                };
                let author_matches = author.is_empty()
                    || meta
                        .and_then(|map| map.author.as_deref())
                        .is_some_and(|name| name.to_lowercase().contains(&author));
                let name_matches = name.is_empty()
                    || [
                        &*map.display_name,
                        &*map.folder_name,
                        map.description.as_deref().unwrap_or(""),
                    ]
                    .into_iter()
                    .chain(
                        meta.into_iter()
                            .flat_map(|map| [map.display_name.as_str(), map.description.as_str()]),
                    )
                    .any(|text| text.to_lowercase().contains(&name));
                let players = known(map.max_players, meta.map(|map| map.max_players));
                let width = known(map.width, meta.map(|map| map.width));
                let height = known(map.height, meta.map(|map| map.height));
                let rating_matches =
                    if query.min_rating_tenths.is_some() || query.max_rating_tenths.is_some() {
                        meta.is_some_and(|map| {
                            map.reviews > 0
                                && between(
                                    map.rating_tenths,
                                    query.min_rating_tenths,
                                    query.max_rating_tenths,
                                )
                        })
                    } else {
                        true
                    };
                (by_preset
                    && author_matches
                    && name_matches
                    && rating_matches
                    && query.ranked.is_none_or(|value| value == ranked)
                    && between(players, query.min_players, query.max_players)
                    && (query.width == 0 || query.width == width)
                    && (query.height == 0 || query.height == height))
                    .then_some((map, meta, players, i64::from(width) * i64::from(height)))
            })
            .collect();
        results.sort_by(
            |(left, left_meta, left_players, left_size),
             (right, right_meta, right_players, right_size)| {
                let order = match self.sort {
                    Sort::Size => right_size.cmp(left_size),
                    Sort::Players => right_players.cmp(left_players),
                    Sort::Newest => right_meta
                        .map(|map| &map.created_at)
                        .cmp(&left_meta.map(|map| &map.created_at)),
                    Sort::Rating => right_meta
                        .map(|map| map.rating_tenths)
                        .cmp(&left_meta.map(|map| map.rating_tenths)),
                    Sort::Downloaded => right.installed_at.cmp(&left.installed_at),
                    _ => std::cmp::Ordering::Equal,
                };
                order.then_with(|| {
                    left.display_name
                        .to_lowercase()
                        .cmp(&right.display_name.to_lowercase())
                })
            },
        );
        results.into_iter().map(|(map, ..)| map.clone()).collect()
    }

    pub fn catalogue_results(
        &self,
        catalogue: &[CatalogueMap],
        index: &MapIndex,
        installed: &[InstalledMap],
        favorites: &HashSet<String>,
        query: &MapVaultQuery,
    ) -> Vec<CatalogueMap> {
        let downloaded = self.sort == Sort::Downloaded;
        let mut dates = HashMap::new();
        if downloaded {
            for map in installed {
                if let Some(record) = index.find(&map.folder_name) {
                    let date = map.installed_at.as_deref().unwrap_or_default();
                    dates
                        .entry(record.version_id)
                        .and_modify(|current: &mut &str| *current = (*current).max(date))
                        .or_insert(date);
                }
            }
        }
        let search = query_text(&query.search);
        let author = query_text(&query.author);
        let mut results: Vec<_> = catalogue
            .iter()
            .filter(|map| {
                (self.preset != Preset::Favorites
                    || favorites.contains(&map.folder_name.to_lowercase()))
                    && (!downloaded || dates.contains_key(&map.version_id))
                    && (query.include_hidden || !map.hidden)
                    && (!query.recommended || downloaded || map.recommended)
                    && map.display_name.to_lowercase().contains(&search)
                    && (query.author.is_empty()
                        || map
                            .author
                            .as_ref()
                            .is_some_and(|name| name.to_lowercase().contains(&author)))
                    && query.author_id.is_none_or(|id| map.author_id == Some(id))
                    && query.ranked.is_none_or(|ranked| map.ranked == ranked)
                    && ((query.min_rating_tenths.is_none() && query.max_rating_tenths.is_none())
                        || (map.reviews > 0
                            && between(
                                map.rating_tenths,
                                query.min_rating_tenths,
                                query.max_rating_tenths,
                            )))
                    && between(map.max_players, query.min_players, query.max_players)
                    && (query.width == 0 || query.width == map.width)
                    && (query.height == 0 || query.height == map.height)
                    && date_matches(&map.created_at, &query.after, &query.before)
            })
            .cloned()
            .collect();
        results.sort_by(|left, right| {
            let order = match self.sort {
                Sort::Rating => rating_lower_bound(right).total_cmp(&rating_lower_bound(left)),
                Sort::Newest => right.created_at.cmp(&left.created_at),
                Sort::Played => right.games_played.cmp(&left.games_played),
                Sort::Size => right.width.cmp(&left.width),
                Sort::Downloaded => dates[&right.version_id].cmp(dates[&left.version_id]),
                _ => std::cmp::Ordering::Equal,
            };
            order
                .then_with(|| {
                    left.display_name
                        .to_lowercase()
                        .cmp(&right.display_name.to_lowercase())
                })
                .then_with(|| {
                    base_folder_name(&left.folder_name).cmp(&base_folder_name(&right.folder_name))
                })
        });
        results
    }
}

fn query_text(text: &str) -> String {
    text.trim()
        .replace(['"', '\\', '*', ';', '(', ')', ',', '\''], "")
        .to_lowercase()
}

fn date_matches(timestamp: &str, after: &str, before: &str) -> bool {
    if after.is_empty() && before.is_empty() {
        return true;
    }
    timestamp.get(..10).is_some_and(|date| {
        (after.is_empty() || date >= after) && (before.is_empty() || date <= before)
    })
}

pub(super) fn known(value: i32, backup: Option<i32>) -> i32 {
    if value > 0 {
        value
    } else {
        backup.unwrap_or_default()
    }
}

fn between(value: i32, min: Option<i32>, max: Option<i32>) -> bool {
    min.is_none_or(|min| value >= min) && max.is_none_or(|max| value <= max)
}

fn rating_lower_bound(map: &VaultMap) -> f64 {
    if map.reviews <= 0 {
        return -1.;
    }
    let count = f64::from(map.reviews);
    let share = (f64::from(map.rating_tenths).clamp(10., 50.) - 10.) / 40.;
    let z = 1.96_f64;
    let spread = z * ((share * (1. - share) + z.powi(2) / (4. * count)) / count).sqrt();
    (share + z.powi(2) / (2. * count) - spread) / (1. + z.powi(2) / count)
}

pub(super) struct FilterForm {
    name: Entity<InputState>,
    author: Entity<InputState>,
    after: Entity<InputState>,
    before: Entity<InputState>,
    min_players: Entity<InputState>,
    max_players: Entity<InputState>,
    min_rating: Entity<InputState>,
    max_rating: Entity<InputState>,
    ranked: Option<bool>,
    installation: Installation,
    show_hidden: bool,
    width: i32,
    height: i32,
}

impl FilterForm {
    pub fn new(value: &Filters, name_hint: &str, window: &mut Window, cx: &mut App) -> Self {
        let query = &value.query;
        let input = |window: &mut Window, cx: &mut App, key, value: String| {
            vault::input(window, cx, key, value)
        };
        let int = |value: Option<i32>| value.map(|value| value.to_string()).unwrap_or_default();
        let rating = |value: Option<i32>| value.map(rating_text).unwrap_or_default();
        Self {
            name: input(window, cx, name_hint, query.search.clone()),
            author: input(window, cx, "maps.view.anyAuthor", query.author.clone()),
            after: date_input::date_state(&query.after, window, cx),
            before: date_input::date_state(&query.before, window, cx),
            min_players: input(
                window,
                cx,
                "lobby.host.minRatingPlaceholder",
                int(query.min_players),
            ),
            max_players: input(
                window,
                cx,
                "lobby.host.maxRatingPlaceholder",
                int(query.max_players),
            ),
            min_rating: input(
                window,
                cx,
                "lobby.host.minRatingPlaceholder",
                rating(query.min_rating_tenths),
            ),
            max_rating: input(
                window,
                cx,
                "lobby.host.maxRatingPlaceholder",
                rating(query.max_rating_tenths),
            ),
            ranked: query.ranked,
            installation: value.install_filter,
            show_hidden: query.include_hidden,
            width: query.width,
            height: query.height,
        }
    }

    pub fn inputs(&self) -> [&Entity<InputState>; 8] {
        [
            &self.name,
            &self.author,
            &self.after,
            &self.before,
            &self.min_players,
            &self.max_players,
            &self.min_rating,
            &self.max_rating,
        ]
    }

    fn clear(&mut self, window: &mut Window, cx: &mut App) {
        for input in self.inputs() {
            input.update(cx, |input, cx| input.set_value("", window, cx));
        }
        self.ranked = None;
        self.installation = Installation::Any;
        self.show_hidden = false;
        self.width = 0;
        self.height = 0;
    }

    pub fn restore(&mut self, filters: &Filters, window: &mut Window, cx: &mut App) {
        let query = &filters.query;
        self.ranked = query.ranked;
        self.installation = filters.install_filter;
        self.show_hidden = query.include_hidden;
        self.width = query.width;
        self.height = query.height;
        let number =
            |value: Option<i32>, format: fn(i32) -> String| value.map(format).unwrap_or_default();
        let values = [
            query.search.clone(),
            query.author.clone(),
            crate::datetime::date_field_text(&query.after),
            crate::datetime::date_field_text(&query.before),
            number(query.min_players, |value| value.to_string()),
            number(query.max_players, |value| value.to_string()),
            number(query.min_rating_tenths, rating_text),
            number(query.max_rating_tenths, rating_text),
        ];
        for (input, value) in self.inputs().into_iter().zip(values) {
            input.update(cx, |input, cx| input.set_value(value, window, cx));
        }
    }

    pub fn apply(&self, filters: &mut Filters, cx: &App) {
        let read = |input: &Entity<InputState>| input.read(cx).value().trim().to_string();
        let int = |input: &Entity<InputState>, range: std::ops::RangeInclusive<i32>| {
            read(input)
                .parse::<i32>()
                .ok()
                .filter(|value| range.contains(value))
        };
        let rating = |input: &Entity<InputState>| {
            read(input)
                .replace(',', ".")
                .parse::<f64>()
                .ok()
                .filter(|value| (0.0..=5.0).contains(value))
                .map(|value| (value * 10.).round() as i32)
        };
        filters.query.search = read(&self.name);
        filters.query.author = read(&self.author);
        filters.query.after = date_input::date_value(&self.after, cx);
        filters.query.before = date_input::date_value(&self.before, cx);
        filters.query.min_players = int(&self.min_players, 1..=16);
        filters.query.max_players = int(&self.max_players, 1..=16);
        filters.query.min_rating_tenths = rating(&self.min_rating);
        filters.query.max_rating_tenths = rating(&self.max_rating);
        filters.query.ranked = self.ranked;
        filters.query.include_hidden = self.show_hidden;
        filters.query.width = self.width;
        filters.query.height = self.height;
        filters.install_filter = self.installation;
    }

    fn count(&self, cx: &App) -> usize {
        let filled = |input: &Entity<InputState>| !input.read(cx).value().trim().is_empty();
        [
            self.ranked.is_some(),
            !self.installation.is_any(),
            self.show_hidden,
            self.width > 0,
            self.height > 0,
            filled(&self.after) || filled(&self.before),
            filled(&self.min_players) || filled(&self.max_players),
            filled(&self.min_rating) || filled(&self.max_rating),
        ]
        .into_iter()
        .filter(|flag| *flag)
        .count()
    }
}

pub(super) fn rating_text(tenths: i32) -> String {
    format!("{:.1}", f64::from(tenths) / 10.)
}

const MAP_SIZES: [i32; 8] = [0, 64, 128, 256, 512, 1024, 2048, 4096];

fn input_control(state: &Entity<InputState>, label: &str, cx: &App) -> Input {
    Input::new(state)
        .small()
        .min_h(px(34.))
        // The search panel's fields sit on the page colour (`.search-panel-control`).
        .bg(tokens(cx).bg)
        // The web search panel field: 34 px, 13 px text.
        .text_size(px(13.))
        .aria_label(t(label))
}

fn filter_input(key: &str, state: &Entity<InputState>, cx: &App) -> Div {
    vault::field(key, input_control(state, key, cx), cx)
}

/// A date filter in the regional format with its calendar button.
fn date_filter(id: &'static str, key: &str, state: &Entity<InputState>, cx: &App) -> Div {
    let control = date_input::date_input(id, state, input_control(state, key, cx), false, cx);
    vault::field(key, control, cx)
}

fn range(key: &str, lower: &Entity<InputState>, upper: &Entity<InputState>, cx: &App) -> Div {
    let title = t(key);
    let control = |state: &Entity<InputState>, bound| {
        Input::new(state)
            .small()
            .min_h(px(34.))
            .bg(tokens(cx).bg)
            // The web search panel field: 34 px, 13 px text.
            .text_size(px(13.))
            .aria_label(format!("{title} · {}", t(bound)))
    };
    vault::field(
        key,
        div()
            .flex()
            .gap(tokens(cx).space(1))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(control(lower, "lobby.host.minRatingPlaceholder")),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(control(upper, "lobby.host.maxRatingPlaceholder")),
            ),
        cx,
    )
    .w(px(148.))
}

fn choose<T: Copy + Eq + 'static>(
    id: &'static str,
    current: T,
    choices: Vec<(T, String)>,
    action: impl Fn(T, &mut Window, &mut App) + 'static,
    cx: &App,
) -> impl IntoElement {
    let action = Rc::new(action);
    let label = choices
        .iter()
        .find(|(value, _)| *value == current)
        .map(|(_, label)| label.clone())
        .unwrap_or_else(|| t("maps.view.any"));
    vault::field_select(id, label, cx).accessible_menu(move |menu, _, _| {
        choices.iter().fold(menu, |menu, (value, label)| {
            let value = *value;
            let action = action.clone();
            menu.item(
                PopupMenuItem::new(label.clone())
                    .checked(value == current)
                    .on_click(move |_, window, cx| action(value, window, cx)),
            )
        })
    })
}

pub(super) fn kilometres(units: i32) -> String {
    format!("{:.2}", f64::from(units) / 51.2)
        .trim_end_matches('0')
        .trim_end_matches('.')
        .to_string()
}

impl MapsView {
    pub(super) fn reset_unremembered_filters(&mut self, window: &mut Window, cx: &mut App) {
        let sort = self.filters[0].sort;
        self.filters = [Filters::vault(Preset::Featured), Filters::installed()];
        self.filters[0].sort = sort;
        for form in &mut self.forms {
            form.clear(window, cx);
        }
        self.persist_preset_sort(Some(Preset::Featured), sort.value(), cx);
    }

    pub(super) fn persist_preset_sort(&self, preset: Option<Preset>, sort: &str, cx: &App) {
        self.send(
            SettingsCommand::PatchBrowsing {
                patch: Box::new(BrowsingPreferencesPatch {
                    map_vault_preset: preset.map(|preset| preset.value().to_string()),
                    map_vault_sort: Some(sort.to_string()),
                    ..Default::default()
                }),
            },
            cx,
        );
    }

    pub(super) fn filter_input(
        &mut self,
        index: usize,
        input: &Entity<InputState>,
        event: &InputEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.active || index != self.section_index() {
            return;
        }
        let submit = matches!(event, InputEvent::PressEnter { .. })
            && input.update(cx, |input, cx| {
                input.marked_text_range(window, cx).is_none()
            });
        if submit {
            self.submit_search(window, cx);
        } else if matches!(event, InputEvent::Change) {
            if !self.online() {
                self.apply_filter(window, cx);
            }
            cx.notify();
        }
    }

    /// Searches the vault for the map another view asked to see (`show_in_vault`).
    pub(super) fn search_vault_for(
        &mut self,
        name: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.forms[0]
            .name
            .update(cx, |input, cx| input.set_value(name, window, cx));
        self.submit_search(window, cx);
    }

    fn submit_search(&mut self, window: &Window, cx: &mut Context<Self>) {
        let form = &self.forms[0];
        if self.online()
            && self.filters[0].preset == Preset::Featured
            && (!form.name.read(cx).value().trim().is_empty()
                || !form.author.read(cx).value().trim().is_empty())
        {
            self.filters[0].preset = Preset::All;
            self.filters[0].sort = Preset::All.sort();
            self.persist_preset_sort(Some(Preset::All), "", cx);
        }
        self.apply_filter(window, cx);
    }

    fn choose_preset(&mut self, preset: Preset, window: &Window, cx: &mut Context<Self>) {
        let index = self.section_index();
        self.filters[index].preset = preset;
        if self.online() || preset == Preset::All {
            self.filters[index].sort = preset.sort();
        }
        if self.online() {
            self.persist_preset_sort(Some(preset), "", cx);
        }
        self.navigate_page(1, window, cx);
        self.store_filters(cx);
    }

    fn reset_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let index = self.section_index();
        self.forms[index].clear(window, cx);
        self.filters[index] = if self.online() {
            self.persist_preset_sort(Some(Preset::Featured), "", cx);
            Filters::vault(Preset::Featured)
        } else {
            Filters::installed()
        };
        self.navigate_page(1, window, cx);
        self.store_filters(cx);
    }

    pub(super) fn sort_control(&self, cx: &mut Context<Self>) -> Div {
        let choices = if self.online() {
            VAULT_SORTS
        } else {
            INSTALLED_SORTS
        };
        let choices = choices
            .into_iter()
            .map(|sort| (sort, t(sort.label())))
            .collect();
        let owner = cx.weak_entity();
        let control = choose(
            "maps-sort",
            self.filters[self.section_index()].sort,
            choices,
            move |sort, window, cx| {
                let _ = owner.update(cx, |view, cx| {
                    let index = view.section_index();
                    view.filters[index].sort = sort;
                    if view.online() {
                        view.persist_preset_sort(None, sort.value(), cx);
                    }
                    view.navigate_page(1, window, cx);
                    view.store_filters(cx);
                });
            },
            cx,
        );
        // As wide as its longest choice needs, never narrower than 150 px
        // (`.maps-summary-sort select`).
        let control = div().min_w(px(150.)).child(control);
        div()
            .flex()
            .items_center()
            .gap(tokens(cx).space(2))
            .child(
                div()
                    .text_size(px(12.))
                    .text_color(tokens(cx).muted)
                    .child(t("maps.view.sortBy")),
            )
            .child(control)
    }

    fn change_draft<T: Copy + 'static>(
        cx: &Context<Self>,
        change: impl Fn(&mut FilterForm, T) + 'static,
    ) -> impl Fn(T, &mut Window, &mut App) + 'static {
        let owner = cx.weak_entity();
        move |value, window, cx| {
            let _ = owner.update(cx, |view, cx| {
                let index = view.section_index();
                change(&mut view.forms[index], value);
                if !view.online() {
                    view.apply_filter(window, cx);
                }
                cx.notify();
            });
        }
    }

    pub(super) fn filter_panel(&self, cx: &mut Context<Self>) -> Div {
        let index = self.section_index();
        let form = &self.forms[index];
        let online = self.online();
        let primary = vec![
            vault::grow(filter_input("maps.view.map", &form.name, cx), cx).into_any_element(),
            vault::grow(filter_input("maps.view.author", &form.author, cx), cx).into_any_element(),
        ];
        // The installed list filters as it is typed into; only the vault
        // has a Search button, as in the web panel.
        let mut primary = primary;
        if online {
            primary.push(
                vault::submit("maps-submit")
                    .when(vault::narrow_search(cx), |button| button.flex_grow(1.))
                    .on_click(cx.listener(|view, _, window, cx| view.submit_search(window, cx)))
                    .into_any_element(),
            );
        }
        let presets: &[Preset] = if online {
            &VAULT_PRESETS
        } else {
            &INSTALLED_PRESETS
        };
        let mut secondary: Vec<_> = presets
            .iter()
            .filter(|preset| **preset != Preset::Mine || self.player_id.is_some())
            .map(|&preset| {
                let favorites = self.favorites.len() as i64;
                let title = match preset {
                    Preset::Favorites if online => Some(t_args(
                        "maps.view.preset.favoritesTitle",
                        &[("count", &favorites.to_string())],
                    )),
                    Preset::Favorites => {
                        Some(crate::i18n::t_count("maps.view.showFavorites", favorites))
                    }
                    Preset::Mine => Some(t("maps.view.preset.mineTitle")),
                    _ => None,
                };
                let button = vault::preset(
                    SharedString::from(format!("maps-preset-{}", preset.value())),
                    preset.label(),
                    self.filters[index].preset == preset,
                );
                let button = match preset {
                    Preset::Favorites => button.icon(crate::theme::star(true).size(px(14.))),
                    Preset::Mine => button.icon(crate::theme::icon("user").size(px(14.))),
                    _ => button,
                };
                let button = match title {
                    Some(title) => button.tooltip(title),
                    None => button,
                };
                button
                    .on_click(cx.listener(move |view, _, window, cx| {
                        view.choose_preset(preset, window, cx)
                    }))
                    .into_any_element()
            })
            .collect();
        let count = form.count(cx);
        let label = if self.advanced {
            t("designSystem.searchPanel.fewer")
        } else if count == 0 {
            t("designSystem.searchPanel.more")
        } else {
            t_args(
                "designSystem.searchPanel.moreCount",
                &[("count", &count.to_string())],
            )
        };
        secondary.push(div().flex_1().into_any_element());
        if online {
            secondary.push(
                vault::button("maps-saved-searches", "replays.search.presets")
                    .icon(crate::theme::icon("star").size(px(15.)))
                    .on_click(
                        cx.listener(|view, _, window, cx| view.open_saved_searches(window, cx)),
                    )
                    .into_any_element(),
            );
        }
        secondary.push(
            vault::button("maps-more-filters", "designSystem.searchPanel.more")
                .icon(crate::theme::icon("filter").size(px(15.)))
                .label(label)
                .selected(self.advanced)
                .on_click(cx.listener(|view, _, _, cx| {
                    view.advanced = !view.advanced;
                    cx.notify();
                }))
                .into_any_element(),
        );
        secondary.push(
            vault::button("maps-clear", "maps.view.clear")
                .on_click(cx.listener(|view, _, window, cx| view.reset_search(window, cx)))
                .into_any_element(),
        );
        let advanced = if self.advanced {
            self.advanced_fields(cx)
        } else {
            Vec::new()
        };
        vault::search_panel(primary, secondary, advanced, cx)
    }

    fn advanced_fields(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let form = &self.forms[self.section_index()];
        let ranking = choose(
            "maps-rank-filter",
            form.ranked,
            vec![
                (None, t("maps.view.any")),
                (Some(true), t("maps.view.ranked")),
                (Some(false), t("maps.view.unranked")),
            ],
            Self::change_draft(cx, |form, value| form.ranked = value),
            cx,
        );
        let size_options = MAP_SIZES
            .into_iter()
            .map(|size| {
                (
                    size,
                    if size == 0 {
                        t("maps.view.any")
                    } else {
                        t_args("common.kilometres", &[("size", &kilometres(size))])
                    },
                )
            })
            .collect::<Vec<_>>();
        let width = choose(
            "maps-width-filter",
            form.width,
            size_options.clone(),
            Self::change_draft(cx, |form, value| form.width = value),
            cx,
        );
        let height = choose(
            "maps-height-filter",
            form.height,
            size_options,
            Self::change_draft(cx, |form, value| form.height = value),
            cx,
        );
        let mut fields = vec![
            vault::field("maps.view.ranking", ranking, cx).into_any_element(),
            range(
                "maps.view.reviewScore",
                &form.min_rating,
                &form.max_rating,
                cx,
            )
            .into_any_element(),
            range(
                "maps.view.playerSlots",
                &form.min_players,
                &form.max_players,
                cx,
            )
            .into_any_element(),
            vault::field("maps.view.width", width, cx).into_any_element(),
            vault::field("maps.view.height", height, cx).into_any_element(),
        ];
        if self.online() {
            let installation = choose(
                "maps-install-filter",
                form.installation,
                vec![
                    (Installation::Any, t("maps.view.any")),
                    (Installation::Installed, t("maps.view.installed")),
                    (Installation::Available, t("maps.view.notInstalled")),
                ],
                Self::change_draft(cx, |form, value| form.installation = value),
                cx,
            );
            fields
                .push(vault::field("maps.view.installation", installation, cx).into_any_element());
            fields.push(
                date_filter("maps-after", "maps.view.uploadedAfter", &form.after, cx)
                    .w(px(126.))
                    .into_any_element(),
            );
            fields.push(
                date_filter("maps-before", "maps.view.uploadedBefore", &form.before, cx)
                    .w(px(126.))
                    .into_any_element(),
            );
            if self.filters[0].preset != Preset::Mine {
                let hidden = choose(
                    "maps-hidden-filter",
                    form.show_hidden,
                    vec![
                        (false, t("maps.view.withdrawnExclude")),
                        (true, t("maps.view.withdrawnInclude")),
                    ],
                    Self::change_draft(cx, |form, value| form.show_hidden = value),
                    cx,
                );
                let hidden = div()
                    .id("maps-hidden-filter-tip")
                    .tooltip(|window, cx| {
                        gpui_kit::component::tooltip::Tooltip::new(t("maps.view.withdrawnTitle"))
                            .build(window, cx)
                    })
                    .child(hidden);
                fields.push(vault::field("maps.view.withdrawn", hidden, cx).into_any_element());
            }
        }
        fields
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use faf_domain::state::maps::{CatalogueMap, InstalledMap, VaultMap};
    use serde_json::json;
    // `gpui_kit::*` brings GPUI's own `test` attribute; the standard one is meant.
    use std::prelude::rust_2021::test;

    use super::{
        between, date_matches, known, query_text, rating_lower_bound, Filters, Installation,
        Preset, Sort,
    };
    use crate::views::play::maps::MapIndex;

    fn vault_map(id: i32, name: &str) -> VaultMap {
        VaultMap {
            map_id: id,
            version_id: id,
            display_name: name.into(),
            author: Some("Mapper".into()),
            author_id: Some(7),
            folder_name: format!("{}.v0001", name.to_lowercase().replace(' ', "_")),
            version: "1".into(),
            description: String::new(),
            map_type: "skirmish".into(),
            max_players: 4,
            width: 512,
            height: 512,
            games_played: 0,
            version_games_played: 0,
            ranked: true,
            hidden: false,
            recommended: false,
            rating_tenths: 40,
            reviews: 10,
            created_at: "2024-05-01T12:00:00Z".into(),
            download_url: String::new(),
            thumbnail_url: String::new(),
            thumbnail_url_large: String::new(),
        }
    }

    fn installed_map(folder: &str, name: &str, players: i32) -> InstalledMap {
        InstalledMap {
            folder_name: folder.into(),
            display_name: name.into(),
            max_players: players,
            width: 0,
            height: 0,
            version: None,
            description: None,
            installed_at: None,
            map_type: None,
        }
    }

    fn names(maps: &[CatalogueMap]) -> Vec<&str> {
        maps.iter().map(|map| map.display_name.as_str()).collect()
    }

    #[test]
    fn presets_and_sorts_read_back_what_they_write() {
        for preset in [
            Preset::Featured,
            Preset::Mine,
            Preset::Ranked,
            Preset::BuiltIn,
        ] {
            assert!(Preset::parse(preset.value()) == preset);
        }
        assert!(Preset::parse("something else") == Preset::Featured);
        assert!(Sort::parse("players") == Some(Sort::Players));
        assert!(Sort::parse("").is_none());
        assert!(Filters::vault(Preset::Newest).sort == Sort::Newest);
        assert!(Filters::vault(Preset::All).sort == Sort::Name);
        assert!(Filters::vault(Preset::Featured).sort == Sort::Rating);
        assert!(Installation::Available.matches(false));
        assert!(!Installation::Installed.matches(false));
    }

    #[test]
    fn the_vault_query_follows_the_preset() {
        let mine = Filters::vault(Preset::Mine).query(Some(7), 2, 30);
        assert_eq!(mine.author_id, Some(7));
        assert!(mine.include_hidden);
        assert!(!mine.recommended);
        assert!(mine.sort_descending);
        assert_eq!((mine.page, mine.page_size), (2, 30));

        let featured = Filters::vault(Preset::Featured).query(Some(7), 1, 30);
        assert_eq!(featured.author_id, None);
        assert!(featured.recommended);

        let all = Filters::vault(Preset::All).query(None, 1, 30);
        assert!(!all.sort_descending, "names sort from A");
    }

    #[test]
    fn saved_filters_round_trip_online_and_offline() {
        let mut filters = Filters::vault(Preset::Featured);
        filters.restore(
            &json!({
                "search": "seton", "author": "mapper", "sort": "played",
                "ranked": "unranked", "installFilter": "available",
                "createdAfter": "2024-01-01", "showHidden": true,
                "minimumPlayers": 4, "maximumRating": 4.5, "width": 1024,
            })
            .to_string(),
            true,
        );
        assert!(filters.sort == Sort::Played);
        assert!(filters.install_filter == Installation::Available);
        let encoded = filters.encode(true);
        assert_eq!(encoded["search"], "seton");
        assert_eq!(encoded["ranked"], "unranked");
        assert_eq!(encoded["maximumRating"], 4.5);
        assert_eq!(encoded["minimumPlayers"], 4);

        let mut again = Filters::vault(Preset::Featured);
        again.restore(&encoded.to_string(), true);
        assert_eq!(again.encode(true), encoded);

        // Offline keeps its own preset beside the draft, and never takes a
        // vault-only one or a vault sort.
        let mut offline = Filters::installed();
        offline.restore(
            &json!({ "preset": "builtin", "draft": { "search": "x", "sort": "played" } })
                .to_string(),
            false,
        );
        assert!(offline.preset == Preset::BuiltIn);
        assert!(offline.sort == Sort::Name);
        assert_eq!(offline.encode(false)["draft"]["search"], "x");
        let mut vault_only = Filters::installed();
        vault_only.restore(&json!({ "preset": "mine", "draft": {} }).to_string(), false);
        assert!(vault_only.preset == Preset::All);
        // Unreadable text changes nothing.
        vault_only.restore("{", false);
        assert!(vault_only.preset == Preset::All);
    }

    #[test]
    fn saved_searches_need_a_known_vault_category_and_version() {
        let saved = |category: &str, version: u64| {
            json!({ "category": category, "version": version, "filters": { "search": "a" } })
                .to_string()
        };
        let filters = Filters::from_saved(&saved("newest", 1)).expect("a saved search");
        assert!(filters.preset == Preset::Newest);
        assert_eq!(filters.encode(true)["search"], "a");
        assert!(Filters::from_saved(&saved("newest", 2)).is_none());
        assert!(Filters::from_saved(&saved("builtin", 1)).is_none());
        assert!(Filters::from_saved("not json").is_none());
    }

    #[test]
    fn small_helpers() {
        assert_eq!(query_text(" \"Seton's\" (Clutch); "), "setons clutch");
        assert!(date_matches("2024-05-01T12:00:00Z", "", ""));
        assert!(date_matches(
            "2024-05-01T12:00:00Z",
            "2024-05-01",
            "2024-05-01"
        ));
        assert!(!date_matches("2024-05-01T12:00:00Z", "2024-05-02", ""));
        assert!(!date_matches("soon", "2024-05-02", ""));
        assert_eq!(known(8, Some(4)), 8);
        assert_eq!(known(0, Some(4)), 4);
        assert_eq!(known(0, None), 0);
        assert!(between(4, Some(2), Some(4)));
        assert!(!between(5, None, Some(4)));
        assert!(between(5, None, None));
    }

    #[test]
    fn many_reviews_outrank_a_few_at_the_same_score() {
        let mut few = vault_map(1, "Few");
        few.reviews = 2;
        let mut many = vault_map(2, "Many");
        many.reviews = 200;
        let mut none = vault_map(3, "None");
        none.reviews = 0;
        assert!(rating_lower_bound(&many) > rating_lower_bound(&few));
        assert_eq!(rating_lower_bound(&none), -1.);
        let mut perfect = vault_map(4, "Perfect");
        perfect.rating_tenths = 50;
        perfect.reviews = 200;
        assert!(rating_lower_bound(&perfect) > rating_lower_bound(&many));
    }

    #[test]
    fn catalogue_results_filter_and_sort() {
        let mut hidden = vault_map(1, "Hidden");
        hidden.hidden = true;
        let mut small = vault_map(2, "Small");
        small.max_players = 2;
        small.games_played = 50;
        let mut busy = vault_map(3, "Busy");
        busy.games_played = 500;
        let mut unranked = vault_map(4, "Unranked");
        unranked.ranked = false;
        let catalogue: Vec<CatalogueMap> = [hidden, small, busy, unranked]
            .into_iter()
            .map(CatalogueMap::from)
            .collect();
        let index = MapIndex::default();
        let none = HashSet::new();

        let mut filters = Filters::vault(Preset::Played);
        let mut query = filters.query(None, 1, 30);
        query.min_players = Some(4);
        query.ranked = Some(true);
        let results = filters.catalogue_results(&catalogue, &index, &[], &none, &query);
        assert_eq!(names(&results), ["Busy"]);

        let query = filters.query(None, 1, 30);
        let results = filters.catalogue_results(&catalogue, &index, &[], &none, &query);
        assert_eq!(names(&results), ["Busy", "Small", "Unranked"]);

        filters.preset = Preset::Favorites;
        let favorites = HashSet::from(["small.v0001".to_string()]);
        let results = filters.catalogue_results(&catalogue, &index, &[], &favorites, &query);
        assert_eq!(names(&results), ["Small"]);
    }

    #[test]
    fn installed_results_filter_by_preset_and_sort_by_name() {
        let installed = [
            installed_map("zeta.v0001", "Zeta", 6),
            installed_map("alpha.v0001", "alpha", 2),
            installed_map("scmp_009", "Seton's Clutch", 8),
        ];
        let index = MapIndex::default();
        let none = HashSet::new();
        let shown = |filters: &Filters| -> Vec<String> {
            filters
                .installed_results(&installed, &index, &none)
                .into_iter()
                .map(|map| map.display_name)
                .collect()
        };

        let all = Filters::installed();
        assert_eq!(shown(&all), ["alpha", "Seton's Clutch", "Zeta"]);

        let mut built_in = Filters::installed();
        built_in.preset = Preset::BuiltIn;
        assert_eq!(shown(&built_in), ["Seton's Clutch"]);

        let mut custom = Filters::installed();
        custom.preset = Preset::Custom;
        assert_eq!(shown(&custom), ["alpha", "Zeta"]);

        let mut by_players = Filters::installed();
        by_players.sort = Sort::Players;
        assert_eq!(shown(&by_players), ["Seton's Clutch", "Zeta", "alpha"]);
    }
}
