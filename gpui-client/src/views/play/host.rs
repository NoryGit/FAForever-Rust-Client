mod map_picker;
mod mods;

use faf_domain::protocol::map_generator::is_generated_map;
use faf_domain::state::settings::{FilterMemory, HostGamePreferencesPatch};
use map_picker::{MapFilters, RangeInputs};
use mods::ModPicker;

use crate::checkbox::CheckboxText;
use faf_domain::state::training::OFFICIAL_MAPS;
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::WindowExt;
pub(super) use map_picker::HostFilters;

use super::*;

const FEATURED_MODS: [(&str, &str, &[u8]); 4] = [
    (
        "faf",
        "lobby.host.mod.fafDesc",
        include_bytes!("../../../../ui/public/assets/featured-mods/faf.svg"),
    ),
    (
        "fafbeta",
        "lobby.host.mod.fafbetaDesc",
        include_bytes!("../../../../ui/public/assets/featured-mods/fafbeta.svg"),
    ),
    (
        "fafdevelop",
        "lobby.host.mod.fafdevelopDesc",
        include_bytes!("../../../../ui/public/assets/featured-mods/fafdevelop.svg"),
    ),
    (
        "nomads",
        "lobby.host.mod.nomadsDesc",
        include_bytes!("../../../../ui/public/assets/featured-mods/nomads.svg"),
    ),
];

impl PlayView {
    pub(super) fn open_host(
        &mut self,
        initial_map: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.mode != PlayMode::Custom
            || self.status != LobbyStatus::Connected
            || window.has_active_dialog(cx)
        {
            return;
        }
        let mut prefs = self
            .core
            .read(cx)
            .read(|state| state.settings.browsing.host_game.clone());
        prefs.title = self.host_prefill.clone().unwrap_or_else(|| {
            if !prefs.title.is_empty() {
                prefs.title.clone()
            } else {
                t_args("lobby.host.defaultTitle", &[("player", &self.own_name)])
            }
        });
        self.send(MapsCommand::LoadInstalled, cx);
        self.send(ModsCommand::LoadInstalled, cx);
        let memory = self
            .core
            .read(cx)
            .read(|state| state.settings.general.filter_memory);
        let filters = match memory {
            FilterMemory::Never => HostFilters::default(),
            FilterMemory::Session => self.host_filters.clone().unwrap_or_default(),
            FilterMemory::Restart => self.host_filters.clone().unwrap_or_else(|| {
                self.core
                    .read(cx)
                    .read(|state| HostFilters::from_settings(&state.settings.browsing))
            }),
        };
        let parent = cx.weak_entity();
        let editor = cx.new(|cx| {
            HostEditor::new(
                self.core.clone(),
                parent.clone(),
                prefs,
                initial_map,
                filters,
                window,
                cx,
            )
        });
        let first = std::cell::Cell::new(true);
        window.open_dialog(cx, move |dialog, window, cx| {
            if first.replace(false) {
                editor.read(cx).title.focus_handle(cx).focus(window, cx);
            }
            let on_close = editor.clone();
            dialog::surface(dialog, dialog::host_width(window), 24., cx)
                .title(dialog::title(t("lobby.host.titleCustom"), 20.))
                .overlay_closable(false)
                .on_close(move |_, _, cx| {
                    on_close.update(cx, |editor, cx| {
                        editor.remember(cx);
                        editor.persist_filters(cx);
                    });
                })
                .child(editor.clone())
        });
    }
}

#[derive(Clone)]
struct HostMap {
    folder: String,
    title: String,
    meta: Option<(i32, i32, i32)>,
    description: String,
    author: Option<String>,
    version: Option<String>,
    ranked: bool,
    installed: bool,
}

impl HostMap {
    fn uncatalogued(folder: &str, index: &MapIndex) -> Self {
        let generated = is_generated_map(folder);
        let vault = index.find(folder);
        let decoded = generated
            .then(|| faf_domain::protocol::map_generator_name::decode(folder))
            .flatten();
        Self {
            folder: folder.into(),
            title: index.display_name(folder).into(),
            meta: vault
                .map(|map| (map.max_players, map.width, map.height))
                .or_else(|| {
                    decoded.as_ref().map(|map| {
                        (
                            map.spawn_count as i32,
                            map.map_size as i32,
                            map.map_size as i32,
                        )
                    })
                }),
            description: vault.map(|map| map.description.clone()).unwrap_or_else(|| {
                if generated {
                    t("lobby.host.mapGeneratedDescription")
                } else {
                    String::new()
                }
            }),
            author: vault.and_then(|map| map.author.clone()),
            version: maps::folder_version(folder)
                .map(|version| version.to_string())
                .or_else(|| vault.map(|map| map.version.clone()))
                .or_else(|| decoded.map(|map| map.version)),
            ranked: vault.map_or(generated, |map| map.ranked),
            installed: false,
        }
    }
}

struct HostEditor {
    parent: WeakEntity<PlayView>,
    core: Entity<Core>,
    title: Entity<InputState>,
    password: Entity<InputState>,
    min: Entity<InputState>,
    max: Entity<InputState>,
    search: Entity<InputState>,
    mod_picker: ModPicker,
    map_ranges: [RangeInputs; 3],
    filters: MapFilters,
    filters_open: bool,
    /// The All and Favorites map tabs, for arrow key focus.
    map_tab_focus: [FocusHandle; 2],
    uncatalogued: Option<String>,
    copied_map: Option<String>,
    friends: bool,
    enforce: bool,
    featured: &'static str,
    map: String,
    catalog: Vec<HostMap>,
    art: PreviewCache,
    map_index: MapIndex,
    favorites: HashSet<String>,
    mods: Vec<InstalledMod>,
    presets: Vec<faf_domain::state::mods::ModPreset>,
    connected: bool,
    remembered: bool,
    _subscriptions: Vec<Subscription>,
}

impl HostEditor {
    fn new(
        core: Entity<Core>,
        parent: WeakEntity<PlayView>,
        prefs: HostGamePreferences,
        initial_map: Option<String>,
        filters: HostFilters,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.on_release(|this: &mut Self, cx| this.art.clear(cx))
            .detach();
        let title = new_input(
            window,
            cx,
            "lobby.host.gameTitle",
            prefs
                .title
                .chars()
                .take(HostGameConfig::MAX_TITLE_CHARS)
                .collect(),
        );
        let password = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(t("lobby.host.password"))
                .default_value(if prefs.password_enabled {
                    prefs.password
                } else {
                    String::new()
                })
                .masked(true)
        });
        let min = new_input(
            window,
            cx,
            "lobby.host.minRatingPlaceholder",
            prefs.rating_min.map(|n| n.to_string()).unwrap_or_default(),
        );
        let max = new_input(
            window,
            cx,
            "lobby.host.maxRatingPlaceholder",
            prefs.rating_max.map(|n| n.to_string()).unwrap_or_default(),
        );
        let search = new_input(
            window,
            cx,
            "lobby.host.searchMapsPlaceholder",
            filters.maps.map_search.clone(),
        );
        let mod_picker = ModPicker::new(filters.mod_search, window, cx);
        let map_ranges = [
            filters.maps.width_km,
            filters.maps.height_km,
            filters.maps.player_count,
        ]
        .map(|range| RangeInputs::new(range, window, cx));
        let mut subscriptions: Vec<_> =
            [&title, &password, &min, &max, &search, &mod_picker.search]
                .into_iter()
                .chain(
                    map_ranges
                        .iter()
                        .flat_map(|range| [&range.low, &range.high]),
                )
                .map(|input| {
                    let settle = input == &mod_picker.search;
                    cx.subscribe(input, move |this, _, event, cx| {
                        if matches!(event, InputEvent::Change) {
                            if settle {
                                this.mod_picker.held.clear();
                            }
                            cx.notify();
                        }
                    })
                })
                .collect();
        subscriptions.push(cx.subscribe(&core, |this, _, event: &StateChanged, cx| {
            if event.touches(Slice::Maps)
                || event.touches(Slice::Mods)
                || event.touches(Slice::Settings)
                || (event.touches(Slice::Lobby)
                    && this.connected
                        != this
                            .core
                            .read(cx)
                            .read(|state| state.lobby.status == LobbyStatus::Connected))
            {
                this.refresh(event, cx);
            }
            if event.touches(Slice::MapGenerator) || event.touches(Slice::Install) {
                cx.notify();
            }
        }));
        let mut this = Self {
            parent,
            core,
            title,
            password,
            min,
            max,
            search,
            mod_picker,
            map_ranges,
            filters: filters.maps,
            filters_open: false,
            map_tab_focus: [cx.focus_handle(), cx.focus_handle()],
            uncatalogued: initial_map
                .clone()
                .or_else(|| (!prefs.map.is_empty()).then(|| prefs.map.clone())),
            copied_map: None,
            friends: prefs.visibility == "friends",
            enforce: prefs.enforce_rating_range,
            featured: FEATURED_MODS
                .iter()
                .find(|(id, _, _)| *id == prefs.featured_mod)
                .map_or("faf", |(id, _, _)| *id),
            map: initial_map.unwrap_or(prefs.map),
            catalog: Vec::new(),
            art: PreviewCache::default(),
            map_index: MapIndex::default(),
            favorites: HashSet::new(),
            mods: Vec::new(),
            presets: Vec::new(),
            connected: false,
            remembered: false,
            _subscriptions: subscriptions,
        };
        this.refresh(&StateChanged([Slice::All].into()), cx);
        this
    }

    fn refresh(&mut self, event: &StateChanged, cx: &mut Context<Self>) {
        self.core.read(cx).read(|state| {
            self.connected = state.lobby.status == LobbyStatus::Connected;
            if event.touches(Slice::Settings) {
                self.favorites = state
                    .settings
                    .browsing
                    .favorite_maps
                    .iter()
                    .map(|folder| folder.to_lowercase())
                    .collect();
                self.presets = state.settings.browsing.mod_presets.clone();
            }
            if event.touches(Slice::Mods) {
                self.mods.clone_from(&state.mods.installed);
            }
            if event.touches(Slice::Maps) || event.touches(Slice::Settings) {
                self.map_index.refresh(&state.maps.vault);
                let mut catalog: Vec<_> = OFFICIAL_MAPS
                    .into_iter()
                    .map(|(folder, title)| HostMap {
                        folder: folder.into(),
                        title: title.into(),
                        meta: maps::official_metadata(folder),
                        description: t("lobby.host.mapOfficialDescription"),
                        author: None,
                        version: Some("1.0".into()),
                        ranked: true,
                        installed: false,
                    })
                    .collect();
                let mut seen: HashSet<_> = catalog
                    .iter()
                    .map(|map| map.folder.to_lowercase())
                    .collect();
                let mut hidden = HashSet::new();
                for map in &state.maps.installed {
                    let key = map.folder_name.to_lowercase();
                    let vault = self.map_index.find(&map.folder_name);
                    let scenario = map
                        .map_type
                        .as_deref()
                        .filter(|kind| !kind.is_empty())
                        .or_else(|| vault.map(|map| map.map_type.as_str()));
                    if scenario.is_some_and(|kind| {
                        !kind.is_empty() && !kind.eq_ignore_ascii_case("skirmish")
                    }) {
                        hidden.insert(key);
                        continue;
                    }
                    if !seen.insert(key) {
                        continue;
                    }
                    let max = if map.max_players > 0 {
                        map.max_players
                    } else {
                        vault.map_or(0, |map| map.max_players)
                    };
                    let width = if map.width > 0 {
                        map.width
                    } else {
                        vault.map_or(0, |map| map.width)
                    };
                    let height = if map.height > 0 {
                        map.height
                    } else {
                        vault.map_or(0, |map| map.height)
                    };
                    catalog.push(HostMap {
                        folder: map.folder_name.clone(),
                        title: vault.map_or_else(
                            || map.display_name.clone(),
                            |map| map.display_name.clone(),
                        ),
                        meta: (max > 0 || width > 0 || height > 0).then_some((max, width, height)),
                        author: vault.and_then(|map| map.author.clone()),
                        version: map
                            .version
                            .clone()
                            .filter(|version| !version.is_empty())
                            .or_else(|| {
                                maps::folder_version(&map.folder_name)
                                    .map(|version| version.to_string())
                            })
                            .or_else(|| vault.map(|map| map.version.clone())),
                        ranked: vault.map_or(
                            is_generated_map(&map.folder_name)
                                || maps::official_map(&map.folder_name).is_some(),
                            |map| map.ranked,
                        ),
                        installed: true,
                        description: map
                            .description
                            .clone()
                            .filter(|value| !value.is_empty())
                            .or_else(|| vault.map(|map| map.description.clone()))
                            .unwrap_or_default(),
                    });
                }
                for folder in self
                    .favorites
                    .iter()
                    .filter(|folder| is_generated_map(folder))
                    .chain(self.uncatalogued.iter())
                {
                    let key = folder.to_lowercase();
                    if folder.is_empty() || hidden.contains(&key) || !seen.insert(key) {
                        continue;
                    }
                    catalog.push(HostMap::uncatalogued(folder, &self.map_index));
                }
                catalog.sort_by_cached_key(|map| map.title.to_lowercase());
                if !catalog
                    .iter()
                    .any(|map| map.folder.eq_ignore_ascii_case(&self.map))
                {
                    self.map.clear();
                }
                self.catalog = catalog;
            }
        });
        cx.notify();
    }

    fn admission(&self, cx: &App) -> Result<HostGameConfig, String> {
        let read_rating = |input: &Entity<InputState>| {
            let value = input.read(cx).value();
            match value.trim() {
                "" => Ok(None),
                digits => digits.parse::<i32>().map(Some).map_err(|_| rating_bounds()),
            }
        };
        let password = self.password.read(cx).value().to_string();
        HostGameConfig {
            title: self.title.read(cx).value().to_string(),
            mod_name: self.featured.into(),
            visibility: if self.friends { "friends" } else { "public" }.into(),
            map: self
                .chosen_map(cx)
                .map(|map| map.folder.clone())
                .unwrap_or_default(),
            password: (!password.is_empty()).then_some(password),
            enforce_rating_range: self.enforce,
            rating_min: self
                .enforce
                .then(|| read_rating(&self.min))
                .transpose()?
                .flatten(),
            rating_max: self
                .enforce
                .then(|| read_rating(&self.max))
                .transpose()?
                .flatten(),
        }
        .validated()
        .map_err(|reason| {
            if reason.starts_with("Rating limits") {
                return rating_bounds();
            }
            // The domain validates the form. Translate its current error messages at the edge.
            let key = match reason.as_str() {
                "Game title is required." => "lobby.host.error.title",
                "Game title must contain printable ASCII characters only." => {
                    "lobby.host.error.titleAscii"
                }
                "Password must contain printable ASCII characters only." => {
                    "lobby.host.error.passwordAscii"
                }
                "Minimum rating cannot be greater than maximum rating." => {
                    "lobby.host.error.ratingOrder"
                }
                "Map is required." => "lobby.host.error.selectMap",
                _ => return reason,
            };
            t(key)
        })
    }

    fn remember(&mut self, cx: &App) {
        if self.remembered {
            return;
        }
        self.remembered = true;
        let password = self.password.read(cx).value().to_string();
        let preferences = HostGamePreferencesPatch {
            title: Some(self.title.read(cx).value().to_string()),
            featured_mod: Some(self.featured.into()),
            visibility: Some(if self.friends { "friends" } else { "public" }.into()),
            map: Some(
                self.chosen_map(cx)
                    .map(|map| map.folder.clone())
                    .unwrap_or_default(),
            ),
            password_enabled: Some(!password.is_empty()),
            password: Some(password),
            enforce_rating_range: Some(self.enforce),
            rating_min: Some(self.min.read(cx).value().trim().parse().ok()),
            rating_max: Some(self.max.read(cx).value().trim().parse().ok()),
        };
        let core = self.core.read(cx);
        core.dispatch(SettingsCommand::PatchBrowsing {
            patch: Box::new(BrowsingPreferencesPatch {
                host_game: Some(preferences),
                ..Default::default()
            }),
        });
        core.dispatch(LobbyCommand::ClearHostPrefill);
    }

    fn persist_filters(&self, cx: &mut App) {
        let filters = self.remember_filters(cx);
        let _ = self
            .parent
            .update(cx, |play, _| play.host_filters = filters);
    }

    fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.remembered || !self.connected {
            return;
        }
        if let Ok(config) = self.admission(cx) {
            self.persist_filters(cx);
            self.remembered = true;
            let core = self.core.read(cx);
            core.dispatch(LobbyCommand::ClearHostPrefill);
            core.dispatch(LobbyCommand::Host { config });
            window.close_dialog(cx);
        }
    }
}

impl Render for HostEditor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = tokens(cx).clone();
        let featured = dialog::host_column(&colors)
            .child(dialog::column_title("lobby.host.gameType", "play", &colors))
            .child(
                div()
                    .id("host-featured-mods")
                    .role(Role::ListBox)
                    .aria_label(t("lobby.host.featuredMod"))
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .gap(px(6.))
                    .p(px(6.))
                    .bg(colors.bg)
                    .border_1()
                    .border_color(colors.border)
                    .rounded(colors.radius("md"))
                    .children(FEATURED_MODS.map(|(id, desc, mark)| {
                        let active = self.featured == id;
                        crate::controls::button(SharedString::from(format!(
                            "host-featured-mod-{id}"
                        )))
                        .w_full()
                        .min_h(px(52.))
                        .bg(if active {
                            colors.surface_raised
                        } else {
                            colors.surface
                        })
                        .role(Role::ListBoxOption)
                        .accessibility_label(browser::featured_mod(id))
                        .py(colors.space(2))
                        .justify_start()
                        .rounded(colors.radius("md"))
                        .selected(active)
                        .when(active, |button| button.border_color(colors.accent))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(colors.space(2))
                                .w_full()
                                .text_left()
                                .child(
                                    gpui_kit::component::Icon::default()
                                        .data(mark)
                                        .size(px(30.))
                                        .text_color(if active {
                                            colors.accent
                                        } else {
                                            colors.muted
                                        }),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .flex()
                                        .flex_col()
                                        .gap(px(2.))
                                        .child(
                                            div()
                                                .flex()
                                                .flex_wrap()
                                                .justify_between()
                                                .child(browser::featured_mod(id))
                                                .when(id == "faf", |row| {
                                                    row.child(
                                                        div()
                                                            .text_size(px(11.))
                                                            .text_color(colors.muted)
                                                            .child(t("lobby.host.defaultBadge")),
                                                    )
                                                }),
                                        )
                                        .child(
                                            div()
                                                .text_size(px(11.))
                                                .text_color(colors.muted)
                                                .child(t(desc)),
                                        ),
                                ),
                        )
                        .on_click(cx.listener(move |host, _, _, cx| {
                            host.featured = id;
                            cx.notify();
                        }))
                    })),
            );
        let panel_width = dialog::host_width(window);
        let grid_height = dialog::host_grid_height(window);
        let narrow = panel_width < 1046.;
        let single = panel_width < 640.;
        let column_height = if narrow { 340. } else { grid_height };
        let row_width = panel_width - 50.;
        let left = if single {
            row_width
        } else if narrow {
            (row_width - 12.) / 2.
        } else {
            ((row_width - 996.) * 0.35 + 200.).clamp(200., 245.)
        };
        let right = if narrow {
            left
        } else {
            ((row_width - 996.) * 0.35 + 240.).clamp(240., 310.)
        };
        let middle = row_width - left - right - 36.;
        let maps_width = if narrow {
            left
        } else {
            (middle / 2.).max(280.)
        };
        let mods_width = if narrow { left } else { middle - maps_width };
        let error = self.admission(cx).err();
        let selected = self.chosen_map(cx).cloned();
        let details = self.map_details(selected, right, cx);
        div()
            .flex()
            .flex_col()
            .gap(colors.space(3))
            .child(
                div()
                    .id("host-dialog-body")
                    .max_h(px(
                        (f32::from(window.viewport_size().height) - 180.).max(160.)
                    ))
                    .overflow_y_scroll()
                    .flex()
                    .flex_col()
                    .gap(colors.space(3))
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(colors.muted)
                            .child(t("lobby.host.subtitle")),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(colors.space(3))
                            .px(colors.space(3))
                            .py(colors.space(2))
                            .rounded(colors.radius("lg"))
                            .border_1()
                            .border_color(colors.border)
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(190.))
                                    .max_w(px(580.))
                                    .flex()
                                    .items_center()
                                    .gap(colors.space(2))
                                    .child(
                                        div()
                                            .text_size(px(11.))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(colors.muted)
                                            .child(t("lobby.host.gameTitle").to_uppercase()),
                                    )
                                    .child(div().flex_1().min_w_0().child(
                                        input(&self.title, "lobby.host.gameTitle").bg(colors.bg),
                                    )),
                            )
                            .child(
                                div()
                                    .id("host-password-hint")
                                    .w(px(120.))
                                    .tooltip(|window, cx| {
                                        gpui_kit::component::tooltip::Tooltip::new(t(
                                            "lobby.host.passwordHint",
                                        ))
                                        .build(window, cx)
                                    })
                                    .child(
                                        input(&self.password, "lobby.host.passwordAria")
                                            .bg(colors.bg),
                                    ),
                            )
                            .child(
                                Checkbox::new("host-friends-only")
                                    .text_label(cx, t("lobby.host.onlyFriends"))
                                    .checked(self.friends)
                                    .on_click(cx.listener(|this, value: &bool, _, cx| {
                                        this.friends = *value;
                                        cx.notify();
                                    })),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(colors.space(1))
                                    .child(
                                        Checkbox::new("host-enforce-rating")
                                            .text_label(cx, t("lobby.host.enforceRating"))
                                            .checked(self.enforce)
                                            .on_click(cx.listener(|this, value: &bool, _, cx| {
                                                this.enforce = *value;
                                                cx.notify();
                                            })),
                                    )
                                    .child(
                                        div().w(px(58.)).child(
                                            input(&self.min, "lobby.host.minRating")
                                                .bg(colors.bg)
                                                .disabled(!self.enforce),
                                        ),
                                    )
                                    .child(
                                        div().w(px(58.)).child(
                                            input(&self.max, "lobby.host.maxRating")
                                                .bg(colors.bg)
                                                .disabled(!self.enforce),
                                        ),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap(colors.space(3))
                            .child(featured.w(px(left)).h(px(column_height)))
                            .child(
                                div()
                                    .w(px(mods_width))
                                    .h(px(column_height))
                                    .child(self.mods(cx)),
                            )
                            .child(
                                div()
                                    .w(px(maps_width))
                                    .h(px(column_height))
                                    .child(self.maps(cx)),
                            )
                            .child(div().w(px(right)).h(px(column_height)).child(details)),
                    ),
            )
            .child(
                dialog::footer(&colors)
                    .children(error.clone().map(|message| {
                        div()
                            .id("host-config-error")
                            .role(Role::Alert)
                            .aria_label(message.clone())
                            .flex_1()
                            .text_color(colors.error)
                            .child(message)
                    }))
                    .child(
                        button("cancel-host-game", "lobby.host.cancel").on_click(cx.listener(
                            |this, _, window, cx| {
                                this.remember(cx);
                                this.persist_filters(cx);
                                window.close_dialog(cx);
                            },
                        )),
                    )
                    .child(
                        button("submit-host-game", "lobby.host.submit")
                            .primary()
                            .disabled(error.is_some() || !self.connected)
                            .on_click(cx.listener(|this, _, window, cx| this.submit(window, cx))),
                    ),
            )
    }
}

fn field(key: &str, control: impl IntoElement, cx: &App) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(tokens(cx).space(1))
        .child(
            div()
                .text_size(px(11.))
                .text_color(tokens(cx).muted)
                .child(t(key)),
        )
        .child(control)
}

fn rating_bounds() -> String {
    t_args(
        "lobby.host.error.ratingBounds",
        &[
            ("min", &HostGameConfig::MIN_RATING.to_string()),
            ("max", &HostGameConfig::MAX_RATING.to_string()),
        ],
    )
}
