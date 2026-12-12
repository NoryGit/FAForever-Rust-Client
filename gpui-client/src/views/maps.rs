//! Map vault and installed map library.

mod analysis;
mod cards;
mod filters;
pub(in crate::views) mod generator;
mod saved;
pub(super) mod vault;

use std::collections::HashSet;
use std::time::Duration;

use faf_domain::protocol::map_generator::is_generated_map;
use faf_domain::protocol::vault_query::MapVaultQuery;
use faf_domain::state::settings::{BrowsingPreferencesPatch, PreferenceList};
use faf_domain::state::{
    CatalogueMap, FilterMemory, GeneratorStatus, InstalledMap, MapGeneratorCommand,
    MapInstallStatus, MapListStatus, MapVisibilityStatus, MapsCommand, MapsSection, NavCommand,
    ReplayCommand, ReplayQuery, ReplaysSection, SettingsCommand, Tab, VaultMap,
};
use faf_domain::AppCommand;
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::{Disableable, Selectable};
use gpui_kit::*;

use crate::core::{Core, Slice, StateChanged};
use crate::i18n::{t, t_args, t_count};
use crate::theme::tokens;
use crate::views::play::maps::{MapIndex, PreviewCache};

use filters::{FilterForm, Filters, Preset, Sort};

const SECTIONS: [(MapsSection, &str); 2] = [
    (MapsSection::Vault, "maps.view.tab.vault"),
    (MapsSection::Installed, "maps.view.tab.installed"),
];
const FILTER_KEYS: [&str; 2] = ["maps.vault", "maps.installed"];
const DEFAULT_PAGE_SIZE: u32 = 36;
/// `--maps-detail-width` in `maps.css`.
const DETAILS_WIDTH: Pixels = px(380.);

#[derive(Clone)]
enum MapItem {
    Vault(CatalogueMap),
    Installed(InstalledMap),
}

impl MapItem {
    fn folder(&self) -> &str {
        match self {
            Self::Vault(map) => &map.folder_name,
            Self::Installed(map) => &map.folder_name,
        }
    }

    fn name(&self) -> &str {
        match self {
            Self::Vault(map) => &map.display_name,
            Self::Installed(map) => &map.display_name,
        }
    }
}

pub struct MapsView {
    core: Entity<Core>,
    section: MapsSection,
    active: bool,
    filter_memory: FilterMemory,
    forms: [FilterForm; 2],
    filters: [Filters; 2],
    advanced: bool,
    catalogue: Vec<CatalogueMap>,
    catalogue_status: MapListStatus,
    browse: Vec<VaultMap>,
    browse_status: MapListStatus,
    browse_query: MapVaultQuery,
    browse_total: Option<i32>,
    browse_pages: Option<i32>,
    installed: Vec<InstalledMap>,
    installed_status: MapListStatus,
    install: MapInstallStatus,
    open_folder_error: Option<String>,
    visibility: MapVisibilityStatus,
    generator: GeneratorStatus,
    dismissed_generator_failure: bool,
    favorites: HashSet<String>,
    installed_folders: HashSet<String>,
    player_id: Option<i32>,
    page_size: u32,
    page: u32,
    total_pages: u32,
    result_total: Option<usize>,
    unfiltered_count: usize,
    /// A map another view asked to see, until the vault tab is on screen.
    vault_request: Option<String>,
    results: Vec<MapItem>,
    results_dirty: bool,
    selected: Option<String>,
    index: MapIndex,
    previews: PreviewCache,
    scroll: UniformListScrollHandle,
    page_scroll: ScrollHandle,
    pager_jump: Entity<InputState>,
    filter_save: Option<Task<()>>,
    _subscriptions: Vec<Subscription>,
}

impl MapsView {
    pub fn new(core: Entity<Core>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let (section, active, filters, player_id, page_size, filter_memory) =
            core.read(cx).read(|state| {
                let browsing = &state.settings.browsing;
                let filter_memory = state.settings.general.filter_memory;
                let remember = filter_memory != FilterMemory::Never;
                let mut online = Filters::vault(Preset::parse(&browsing.map_vault_preset));
                online.sort = Sort::parse(&browsing.map_vault_sort).unwrap_or(online.sort);
                let mut local = Filters::installed();
                let player_id = state.auth.player.as_ref().map(|player| player.id);
                let page_size = if browsing.vault_page_size == 0 {
                    DEFAULT_PAGE_SIZE
                } else {
                    browsing.vault_page_size
                };
                if remember {
                    if let Some(raw) = browsing.remembered_filters.get(FILTER_KEYS[0]) {
                        online.restore(raw, true);
                    }
                    if let Some(raw) = browsing.remembered_filters.get(FILTER_KEYS[1]) {
                        local.restore(raw, false);
                    }
                }
                if !remember || online.preset == Preset::Mine && player_id.is_none() {
                    let sort = online.sort;
                    online = Filters::vault(Preset::Featured);
                    online.sort = sort;
                }
                (
                    state.nav.maps_section,
                    state.nav.active_tab == Tab::Maps,
                    [online, local],
                    player_id,
                    page_size,
                    filter_memory,
                )
            });
        let mut form_index = 0;
        let forms = filters.each_ref().map(|value| {
            // The vault searches by name; the installed list filters itself.
            let hint = if form_index == 0 {
                "maps.view.searchByName"
            } else {
                "maps.view.searchInstalledMaps"
            };
            form_index += 1;
            FilterForm::new(value, hint, window, cx)
        });
        let pager_jump = vault::pager_input(window, cx);
        let mut subscriptions = vec![
            cx.subscribe_in(
                &core,
                window,
                |this, _, event: &StateChanged, window, cx| this.refresh(event, window, cx),
            ),
            cx.subscribe_in(&pager_jump, window, |this, input, event, window, cx| {
                if matches!(event, InputEvent::PressEnter { .. })
                    && input.update(cx, |state, cx| {
                        state.marked_text_range(window, cx).is_none()
                    })
                {
                    let raw = input.read(cx).value().to_string();
                    if let Some(target) = vault::parse_jump_page(&raw, Some(this.total_pages)) {
                        this.navigate_page(target, window, cx);
                    }
                    input.update(cx, |state, cx| state.set_value("", window, cx));
                }
            }),
        ];
        for (index, form) in forms.iter().enumerate() {
            for input in form.inputs() {
                subscriptions.push(cx.subscribe_in(
                    input,
                    window,
                    move |this, source, event, window, cx| {
                        this.filter_input(index, source, event, window, cx);
                    },
                ));
            }
        }
        let mut view = Self {
            core,
            section,
            active,
            filter_memory,
            forms,
            filters,
            advanced: false,
            catalogue: Vec::new(),
            catalogue_status: MapListStatus::Idle,
            browse: Vec::new(),
            browse_status: MapListStatus::Idle,
            browse_query: MapVaultQuery::default(),
            browse_total: None,
            browse_pages: None,
            installed: Vec::new(),
            installed_status: MapListStatus::Idle,
            install: MapInstallStatus::Idle,
            open_folder_error: None,
            visibility: MapVisibilityStatus::Idle,
            generator: GeneratorStatus::Idle,
            dismissed_generator_failure: false,
            favorites: HashSet::new(),
            installed_folders: HashSet::new(),
            player_id,
            page_size,
            page: 1,
            total_pages: 1,
            result_total: None,
            unfiltered_count: 0,
            vault_request: None,
            results: Vec::new(),
            results_dirty: true,
            selected: None,
            index: MapIndex::default(),
            previews: PreviewCache::default(),
            scroll: UniformListScrollHandle::new(),
            page_scroll: ScrollHandle::new(),
            pager_jump,
            filter_save: None,
            _subscriptions: subscriptions,
        };
        view.refresh(&StateChanged([Slice::All].into()), window, cx);
        view.send(MapsCommand::LoadVault, cx);
        view.rescan(cx);
        if view.online() {
            view.search(cx);
        }
        view
    }

    fn send(&self, command: impl Into<AppCommand>, cx: &App) {
        self.core.read(cx).dispatch(command);
    }

    fn online(&self) -> bool {
        self.section == MapsSection::Vault
    }

    fn section_index(&self) -> usize {
        usize::from(!self.online())
    }

    fn local_results(&self) -> bool {
        !self.online()
            || self.filters[0].preset == Preset::Favorites
            || self.filters[0].sort == Sort::Downloaded
    }

    fn query(&self) -> MapVaultQuery {
        self.filters[0].query(self.player_id, self.page, self.page_size)
    }

    fn search(&self, cx: &App) {
        if !self.local_results() {
            self.send(
                MapsCommand::SearchVault {
                    query: self.query(),
                },
                cx,
            );
        }
    }

    fn rescan(&self, cx: &App) {
        self.send(MapsCommand::LoadInstalled, cx);
    }

    fn pick_section(&self, section: MapsSection, cx: &App) {
        if self.section != section {
            self.send(NavCommand::SelectMapsSection { section }, cx);
        }
    }

    fn refresh(&mut self, event: &StateChanged, window: &mut Window, cx: &mut Context<Self>) {
        let nav = event.touches(Slice::Nav);
        let maps = event.touches(Slice::Maps);
        let settings = event.touches(Slice::Settings);
        let generator = event.touches(Slice::MapGenerator);
        let auth = event.touches(Slice::Auth);
        let preview = event.touches(Slice::Install) || event.touches(Slice::Session);
        if !(nav || maps || settings || generator || auth || preview) {
            return;
        }
        // Another view asked for one map (`show_in_vault`); searched for once the
        // vault tab is the one on screen.
        if let Some(name) = cx
            .try_global::<VaultRequest>()
            .and_then(|request| request.0.clone())
        {
            cx.set_global(VaultRequest(None));
            self.vault_request = Some(name);
        }

        let mut changed = false;
        let old_section = self.section;
        let was_active = self.active;
        let old_page_size = self.page_size;
        let old_player = self.player_id;
        self.core.read(cx).read(|state| {
            if nav {
                self.section = state.nav.maps_section;
                self.active = state.nav.active_tab == Tab::Maps;
            }
            if settings {
                let browsing = &state.settings.browsing;
                self.filter_memory = state.settings.general.filter_memory;
                self.page_size = match browsing.vault_page_size {
                    0 => DEFAULT_PAGE_SIZE,
                    size => size,
                };
                let favorites: HashSet<_> = browsing
                    .favorite_maps
                    .iter()
                    .map(|folder| folder.to_lowercase())
                    .collect();
                changed |= self.favorites != favorites;
                self.favorites = favorites;
            }
            if auth {
                self.player_id = state.auth.player.as_ref().map(|player| player.id);
            }
            if generator {
                generator::note_status_change(&state.map_generator.status);
                if !matches!(state.map_generator.status, GeneratorStatus::Failed { .. }) {
                    self.dismissed_generator_failure = false;
                }
                self.generator = state.map_generator.status.clone();
            }
            if maps {
                let maps = &state.maps;
                let catalogue_changed = self.index.refresh(&maps.vault);
                if catalogue_changed {
                    self.catalogue.clone_from(&maps.vault);
                }
                let browse_changed = self.browse != maps.browse;
                if browse_changed {
                    self.browse.clone_from(&maps.browse);
                }
                let installed_changed = self.installed != maps.installed;
                if installed_changed {
                    self.installed.clone_from(&maps.installed);
                    self.installed_folders = self
                        .installed
                        .iter()
                        .map(|map| map.folder_name.to_lowercase())
                        .collect();
                }
                changed |= catalogue_changed
                    || browse_changed
                    || installed_changed
                    || self.browse_query != maps.browse_query
                    || self.browse_pages != maps.browse_total_pages
                    || self.browse_total != maps.browse_total_records;
                self.browse_status = maps.browse_status.clone();
                self.browse_query = maps.browse_query.clone();
                self.browse_pages = maps.browse_total_pages;
                self.browse_total = maps.browse_total_records;
                self.installed_status = maps.installed_status.clone();
                self.catalogue_status = maps.vault_status.clone();
                self.install = maps.install_status.clone();
                self.visibility = maps.visibility_status.clone();
            }
        });
        if was_active && !self.active && self.filter_memory == FilterMemory::Never {
            self.reset_unremembered_filters(window, cx);
        }
        if self.active && (old_section != self.section || !was_active) {
            self.selected = None;
            self.page = 1;
            self.scroll.scroll_to_item(0, ScrollStrategy::Top);
            self.rescan(cx);
            self.search(cx);
            changed = true;
        } else if old_page_size != self.page_size || old_player != self.player_id {
            self.page = 1;
            if self.active {
                self.search(cx);
            }
            changed = true;
        }
        if self.active && self.section == MapsSection::Vault {
            if let Some(name) = self.vault_request.take() {
                self.search_vault_for(name, window, cx);
            }
        }
        if changed || (self.active && self.results_dirty) {
            if self.active {
                self.refresh_results();
                self.results_dirty = false;
            } else {
                self.results_dirty = true;
            }
        }
        if self.active || was_active {
            cx.notify();
        }
    }

    fn refresh_results(&mut self) {
        let current = &self.filters[self.section_index()];
        let page_size = self.page_size as usize;
        let (mut results, before_install_filter) = if !self.online() {
            let local = current.installed_results(&self.installed, &self.index, &self.favorites);
            (
                local
                    .into_iter()
                    .map(MapItem::Installed)
                    .collect::<Vec<_>>(),
                0,
            )
        } else {
            let query = self.query();
            let local = self.local_results();
            let catalogue;
            let source: &[CatalogueMap] = if local {
                catalogue = current.catalogue_results(
                    &self.catalogue,
                    &self.index,
                    &self.installed,
                    &self.favorites,
                    &query,
                );
                &catalogue
            } else {
                catalogue = self
                    .browse
                    .iter()
                    .cloned()
                    .map(CatalogueMap::from)
                    .collect();
                &catalogue
            };
            let shown = source
                .iter()
                .filter(|map| query.include_hidden || !map.hidden)
                .filter(|map| {
                    current
                        .install_filter
                        .matches(is_installed(&map.folder_name, &self.installed_folders))
                })
                .cloned()
                .map(MapItem::Vault)
                .collect::<Vec<_>>();
            (shown, source.len())
        };
        self.unfiltered_count = before_install_filter;
        if self.local_results() {
            self.result_total = Some(results.len());
            self.total_pages = (results.len().div_ceil(page_size) as u32).max(1);
            self.page = self.page.clamp(1, self.total_pages);
            results = results
                .into_iter()
                .skip((self.page as usize - 1) * page_size)
                .take(page_size)
                .collect();
        } else {
            let mut existing = self.browse_query.clone();
            existing.page = self.page;
            let same_query = existing == self.query();
            self.total_pages = self.browse_pages.filter(|_| same_query).unwrap_or(1).max(1) as u32;
            self.result_total = self
                .browse_total
                .filter(|_| same_query && current.install_filter.is_any())
                .and_then(|value| usize::try_from(value).ok());
        }
        self.results = results;
    }

    fn wide(window: &Window) -> bool {
        // Beside the results above 900 px, as `.maps-vault-layout` is.
        window.viewport_size().width > px(900.)
    }

    fn navigate_page(&mut self, page: u32, _window: &Window, cx: &mut Context<Self>) {
        self.page = page.clamp(1, self.total_pages);
        self.selected = None;
        self.scroll.scroll_to_item(0, ScrollStrategy::Top);
        self.search(cx);
        self.refresh_results();
        cx.notify();
    }

    fn apply_filter(&mut self, window: &Window, cx: &mut Context<Self>) {
        let index = self.section_index();
        self.forms[index].apply(&mut self.filters[index], cx);
        self.navigate_page(1, window, cx);
        self.store_filters(cx);
    }

    fn store_filters(&mut self, cx: &mut Context<Self>) {
        if !self
            .core
            .read(cx)
            .read(|state| state.settings.general.filter_memory == FilterMemory::Restart)
        {
            return;
        }
        self.filter_save = Some(cx.spawn(async move |owner, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(250))
                .await;
            let _ = owner.update(cx, |view, cx| {
                if !view
                    .core
                    .read(cx)
                    .read(|state| state.settings.general.filter_memory == FilterMemory::Restart)
                {
                    return;
                }
                let changes = FILTER_KEYS
                    .into_iter()
                    .enumerate()
                    .map(|(index, key)| {
                        (
                            key.to_owned(),
                            Some(view.filters[index].encode(index == 0).to_string()),
                        )
                    })
                    .collect();
                view.send(SettingsCommand::PatchRememberedFilters { changes }, cx);
            });
        }));
    }

    fn install_map(&mut self, folder: String, url: String, cx: &App) {
        self.send(
            MapsCommand::InstallMap {
                folder_name: folder,
                download_url: url,
            },
            cx,
        );
    }

    fn favorite(&mut self, map: MapItem, cx: &App) {
        let folder = map.folder().to_lowercase();
        let starred = self.core.read(cx).read(|state| {
            state
                .settings
                .browsing
                .favorite_maps
                .iter()
                .any(|value| value.eq_ignore_ascii_case(&folder))
        });
        self.send(
            SettingsCommand::SetListMember {
                list: PreferenceList::FavoriteMaps,
                value: folder.clone(),
                member: !starred,
            },
            cx,
        );
        if !starred && !self.has_map(&folder) && !is_generated_map(&folder) {
            if let MapItem::Vault(map) = map {
                if !map.download_url.is_empty() {
                    self.install_map(map.folder_name.clone(), map.download_url.clone(), cx);
                }
            }
        }
    }

    fn has_map(&self, folder: &str) -> bool {
        is_installed(folder, &self.installed_folders)
    }

    fn replay_search(&self, name: String, cx: &App) {
        self.send(
            ReplayCommand::SearchVault {
                query: Box::new(ReplayQuery {
                    map: name,
                    ..Default::default()
                }),
            },
            cx,
        );
        self.send(
            NavCommand::SelectReplaysSection {
                section: ReplaysSection::Online,
            },
            cx,
        );
        self.send(NavCommand::Select { tab: Tab::Replays }, cx);
    }
}

fn official_map(folder: &str) -> bool {
    faf_domain::state::training::official_map_name(folder).is_some()
}

fn is_installed(folder: &str, installed: &HashSet<String>) -> bool {
    official_map(folder) || installed.contains(&folder.to_lowercase())
}

/// A map another view asked to see in the vault, picked up by `MapsView`.
#[derive(Default)]
struct VaultRequest(Option<String>);

impl Global for VaultRequest {}

/// Opens the Maps tab on the vault, searching for this map by name: from a
/// lobby preview or a replay.
pub fn show_in_vault(core: &Entity<Core>, name: impl Into<String>, cx: &mut App) {
    cx.set_global(VaultRequest(Some(name.into())));
    let core = core.read(cx);
    core.dispatch(NavCommand::Select { tab: Tab::Maps });
    core.dispatch(NavCommand::SelectMapsSection {
        section: MapsSection::Vault,
    });
}
