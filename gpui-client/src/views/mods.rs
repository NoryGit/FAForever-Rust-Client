//! The native Mods vault and installed-mod library.

mod desktop;
mod filters;
mod library;
mod render;
mod saved;

use std::collections::HashSet;
use std::time::Duration;

use faf_domain::protocol::vault_query::{ModSortField, ModVaultQuery};
use faf_domain::state::settings::{BrowsingPreferencesPatch, FilterMemory, PreferenceList};
use faf_domain::state::{
    InstalledMod, ModInstallStatus, ModListStatus, ModToggleStatus, ModType, ModsCommand,
    ModsSection, NavCommand, SettingsCommand, Tab, VaultMod,
};
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::*;

use crate::core::{Core, Slice, StateChanged};
use crate::views::maps::vault;

use self::filters::{Category, Installation, LibraryCategory, LibraryFilters, LibrarySort, Scope};
use self::library::{CounterpartCache, ModRow};

const SEARCH_KEY: &str = "mods.vault";
const DEFAULT_PAGE_SIZE: u32 = 36;

struct VaultInputs {
    search: Entity<InputState>,
    creator: Entity<InputState>,
    after: Entity<InputState>,
    before: Entity<InputState>,
    rating_min: Entity<InputState>,
    rating_max: Entity<InputState>,
}

pub struct ModsView {
    core: Entity<Core>,
    section: ModsSection,
    active: bool,
    offline: bool,
    player: Option<i32>,
    memory: FilterMemory,
    page_size: u32,
    category: Category,
    query: ModVaultQuery,
    scope: Scope,
    kind: Option<ModType>,
    ranked: Option<bool>,
    install_filter: Installation,
    applied_install_filter: Installation,
    date_updated: bool,
    advanced: bool,
    fields: VaultInputs,
    library_search: Entity<InputState>,
    library_creator: Entity<InputState>,
    library_rating_min: Entity<InputState>,
    library_rating_max: Entity<InputState>,
    library_filters: LibraryFilters,
    library_advanced: bool,
    compact_detail: bool,
    open_vault_search: Option<String>,
    vault_rows: Vec<ModRow>,
    installed_rows: Vec<ModRow>,
    selected_vault: Option<String>,
    selected_installed: Option<String>,
    counterparts: CounterpartCache,
    vault_scroll: UniformListScrollHandle,
    installed_scroll: UniformListScrollHandle,
    page_scroll: ScrollHandle,
    pager_jump: Entity<InputState>,
    total_pages: u32,
    shown_page: u32,
    count: usize,
    server_received: usize,
    catalogue_empty: bool,
    installed_count: usize,
    active_count: usize,
    update_count: usize,
    favorite_count: usize,
    disabled_favorites: usize,
    favorites: HashSet<String>,
    catalogue_status: ModListStatus,
    browse_status: ModListStatus,
    installed_status: ModListStatus,
    install_status: ModInstallStatus,
    toggle_status: ModToggleStatus,
    checking_updates: Option<bool>,
    update_result: Option<(&'static str, usize)>,
    update_note_timer: Option<Task<()>>,
    _subscriptions: Vec<Subscription>,
}

impl ModsView {
    pub fn new(core: Entity<Core>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let (
            active,
            section,
            player,
            memory,
            page_size,
            saved_category,
            saved_sort,
            previous,
            remembered,
        ) = core.read(cx).read(|state| {
            let browsing = &state.settings.browsing;
            (
                state.nav.active_tab == Tab::Mods,
                state.nav.mods_section,
                state.auth.player.as_ref().map(|player| player.id),
                state.settings.general.filter_memory,
                page_size(browsing.vault_page_size),
                Category::from_wire(&browsing.mod_vault_preset),
                filters::SORTS
                    .into_iter()
                    .map(|(sort, _)| sort)
                    .find(|sort| filters::sort_wire(*sort) == browsing.mod_vault_sort),
                state.mods.browse_query.clone(),
                browsing.remembered_filters.get(SEARCH_KEY).cloned(),
            )
        });
        let category = if memory == FilterMemory::Never
            || (player.is_none() && saved_category == Category::Mine)
        {
            Category::Featured
        } else {
            saved_category
        };
        let (mut query, mut install_filter) =
            if memory != FilterMemory::Never && previous != ModVaultQuery::default() {
                (previous, Installation::Any)
            } else {
                (ModVaultQuery::default(), Installation::Any)
            };
        if memory == FilterMemory::Restart {
            if let Some(filters) = remembered.as_deref().and_then(filters::read_remembered) {
                query = filters.0;
                install_filter = filters.1;
            }
        }
        let sort = saved_sort.unwrap_or_else(|| category.sort());
        query.sort_by = sort;
        query.sort_descending = sort != ModSortField::Name;
        query.page_size = page_size;
        query.recommended = category == Category::Featured;
        query.uploader_id = (category == Category::Mine).then_some(player).flatten();
        let installed_kind = match query.mod_type.as_str() {
            "ui" if category != Category::Ui => Some(ModType::Ui),
            "sim" => Some(ModType::Sim),
            _ => None,
        };
        let fields = VaultInputs {
            search: vault::input(window, cx, "mods.view.anyModName", query.search.clone()),
            creator: vault::input(
                window,
                cx,
                "mods.view.anyCreatorUploader",
                query.author.clone(),
            ),
            after: crate::views::date_input::date_state(&query.after, window, cx),
            before: crate::views::date_input::date_state(&query.before, window, cx),
            rating_min: vault::input(
                window,
                cx,
                "lobby.host.minRating",
                rating_text(query.min_rating_tenths),
            ),
            rating_max: vault::input(
                window,
                cx,
                "lobby.host.maxRating",
                rating_text(query.max_rating_tenths),
            ),
        };
        let library_search = vault::input(window, cx, "mods.installed.searchInstalledMods", "");
        let library_creator = vault::input(window, cx, "mods.view.anyCreatorUploader", "");
        let library_rating_min = vault::input(window, cx, "lobby.host.minRating", "");
        let library_rating_max = vault::input(window, cx, "lobby.host.maxRating", "");
        let pager_jump = vault::pager_input(window, cx);
        let mut subscriptions = vec![
            cx.subscribe_in(&core, window, Self::state_changed),
            cx.subscribe_in(&pager_jump, window, |this, input, event, window, cx| {
                if matches!(event, InputEvent::PressEnter { .. })
                    && input.update(cx, |state, cx| {
                        state.marked_text_range(window, cx).is_none()
                    })
                {
                    let raw = input.read(cx).value().to_string();
                    if let Some(target) = vault::parse_jump_page(&raw, Some(this.total_pages)) {
                        this.change_page(target, cx);
                    }
                    input.update(cx, |state, cx| state.set_value("", window, cx));
                }
            }),
        ];
        for input in [
            &fields.search,
            &fields.creator,
            &fields.after,
            &fields.before,
            &fields.rating_min,
            &fields.rating_max,
        ] {
            subscriptions.push(cx.subscribe_in(
                input,
                window,
                |this, source, event, window, cx| match event {
                    InputEvent::PressEnter { .. }
                        if source.update(cx, |input, cx| {
                            input.marked_text_range(window, cx).is_none()
                        }) =>
                    {
                        this.submit_search(cx)
                    }
                    InputEvent::Change => cx.notify(),
                    _ => {}
                },
            ));
        }
        for input in [
            &library_search,
            &library_creator,
            &library_rating_min,
            &library_rating_max,
        ] {
            subscriptions.push(cx.subscribe(input, |this, _, event, cx| {
                if matches!(event, InputEvent::Change) {
                    this.refresh_rows(cx);
                    cx.notify();
                }
            }));
        }
        let mut view = Self {
            core,
            section,
            active,
            offline: false,
            player,
            memory,
            page_size,
            category,
            scope: Scope::from_query(&query),
            kind: installed_kind,
            ranked: query.ranked,
            install_filter,
            applied_install_filter: install_filter,
            date_updated: query.date_field_updated,
            query,
            advanced: false,
            fields,
            library_search,
            library_creator,
            library_rating_min,
            library_rating_max,
            library_filters: LibraryFilters::default(),
            library_advanced: false,
            compact_detail: false,
            open_vault_search: None,
            vault_rows: Vec::new(),
            installed_rows: Vec::new(),
            selected_vault: None,
            selected_installed: None,
            counterparts: CounterpartCache::default(),
            vault_scroll: UniformListScrollHandle::new(),
            installed_scroll: UniformListScrollHandle::new(),
            page_scroll: ScrollHandle::new(),
            pager_jump,
            total_pages: 1,
            shown_page: 1,
            count: 0,
            server_received: 0,
            catalogue_empty: true,
            installed_count: 0,
            active_count: 0,
            update_count: 0,
            favorite_count: 0,
            disabled_favorites: 0,
            favorites: HashSet::new(),
            catalogue_status: ModListStatus::Idle,
            browse_status: ModListStatus::Idle,
            installed_status: ModListStatus::Idle,
            install_status: ModInstallStatus::Idle,
            toggle_status: ModToggleStatus::Idle,
            checking_updates: None,
            update_result: None,
            update_note_timer: None,
            _subscriptions: subscriptions,
        };
        view.refresh_status(cx);
        view.refresh_rows(cx);
        view.load_section(cx);
        view
    }

    fn send(&self, command: impl Into<faf_domain::AppCommand>, cx: &App) {
        self.core.read(cx).dispatch(command);
    }

    fn state_changed(
        &mut self,
        _: &Entity<Core>,
        event: &StateChanged,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let nav = event.touches(Slice::Nav);
        let mods = event.touches(Slice::Mods);
        let settings = event.touches(Slice::Settings);
        let auth = event.touches(Slice::Auth);
        let session = event.touches(Slice::Session);
        if !(nav || mods || settings || auth || session) {
            return;
        }
        let (active, section, memory, page_size, player, offline) =
            self.core.read(cx).read(|state| {
                (
                    state.nav.active_tab == Tab::Mods,
                    state.nav.mods_section,
                    state.settings.general.filter_memory,
                    page_size(state.settings.browsing.vault_page_size),
                    state.auth.player.as_ref().map(|player| player.id),
                    state.session.offline_auth,
                )
            });
        let entering = active && (!self.active || self.section != section);
        let leaving = self.active && (!active || self.section != section);
        let page_size_changed = self.page_size != page_size;
        let player_changed = self.player != player;
        let mine_changed = player_changed && self.category == Category::Mine;
        self.memory = memory;
        self.page_size = page_size;
        self.player = player;
        self.offline = offline;
        if leaving {
            self.compact_detail = false;
        }
        if leaving && self.memory == FilterMemory::Never {
            match self.section {
                ModsSection::Vault => self.reset_vault(window, cx, false),
                ModsSection::Installed => self.reset_library(window, cx),
            }
        }
        self.active = active;
        self.section = section;
        // Another view asked for one exact mod (`show_in_vault`).
        if let Some(name) = cx
            .try_global::<VaultRequest>()
            .and_then(|request| request.0.clone())
        {
            cx.set_global(VaultRequest(None));
            self.open_vault_search = Some(name);
        }
        if active && !entering && self.section == ModsSection::Vault {
            if let Some(search) = self.open_vault_search.take() {
                self.focus_vault(search, window, cx);
            }
        }
        if mods {
            self.refresh_status(cx);
        }
        if mine_changed {
            if player.is_none() {
                self.category = Category::Featured;
                self.query.recommended = true;
            }
            self.query.uploader_id = player;
            self.query.page = 1;
        }
        if page_size_changed {
            self.query.page_size = page_size;
            self.query.page = 1;
        }
        if entering {
            if self.section == ModsSection::Vault {
                if let Some(search) = self.open_vault_search.take() {
                    self.focus_vault(search, window, cx);
                }
            }
            self.load_section(cx);
        } else if active
            && self.section == ModsSection::Vault
            && (page_size_changed || mine_changed)
        {
            self.request_page(cx);
        }
        if active {
            self.refresh_rows(cx);
            if mods {
                self.finish_update_check(false, cx);
            }
            cx.notify();
        }
    }

    fn load_section(&self, cx: &App) {
        self.send(ModsCommand::LoadVault, cx);
        self.send(ModsCommand::LoadInstalled, cx);
        if self.section == ModsSection::Vault {
            self.request_page(cx);
        }
    }

    fn refresh_status(&mut self, cx: &App) {
        self.core.read(cx).read(|state| {
            self.offline = state.session.offline_auth;
            self.catalogue_status = state.mods.vault_status.clone();
            self.browse_status = state.mods.browse_status.clone();
            self.installed_status = state.mods.installed_status.clone();
            self.install_status = state.mods.install_status.clone();
            self.toggle_status = state.mods.toggle_status.clone();
        });
    }

    fn refresh_rows(&mut self, cx: &App) {
        let library_search = self.library_search.read(cx).value().trim().to_lowercase();
        let library_creator = self.library_creator.read(cx).value().trim().to_lowercase();
        let library_min = filters::rating_input(&self.library_rating_min.read(cx).value());
        let library_max = filters::rating_input(&self.library_rating_max.read(cx).value());

        self.core.read(cx).read(|state| {
            let mods = &state.mods;
            self.favorites = state
                .settings
                .browsing
                .favorite_mods
                .iter()
                .map(|uid| uid.trim().to_lowercase())
                .collect();
            self.catalogue_empty = mods.vault.is_empty();
            self.counterparts.sync(&mods.vault, &mods.installed);
            if self.section == ModsSection::Installed {
                self.installed_count = mods.installed.len();
                self.active_count = 0;
                self.update_count = 0;
                self.favorite_count = 0;
                self.disabled_favorites = 0;
                self.installed_rows.clear();
                for entry in &mods.installed {
                    let related = self.counterparts.vault_for(entry, &mods.vault);
                    let favorite = self.favorites.contains(&entry.uid.to_lowercase());
                    let has_update = related.is_some_and(|latest| {
                        library::newer_version(&entry.version, &latest.version)
                    });
                    self.active_count += usize::from(entry.enabled);
                    self.update_count += usize::from(has_update);
                    self.favorite_count += usize::from(favorite);
                    self.disabled_favorites += usize::from(favorite && !entry.enabled);
                    if (self.library_filters.category == LibraryCategory::Favorites && !favorite)
                        || (self.library_filters.category == LibraryCategory::Updates
                            && !has_update)
                        || self
                            .library_filters
                            .enabled
                            .is_some_and(|enabled| enabled != entry.enabled)
                        || self
                            .library_filters
                            .mod_type
                            .is_some_and(|kind| kind != entry.mod_type)
                        || self.library_filters.ranked.is_some_and(|ranked| {
                            ranked != related.is_some_and(|record| record.ranked)
                        })
                        || ((library_min.is_some() || library_max.is_some())
                            && !related.is_some_and(|record| {
                                filters::in_rating_range(record, library_min, library_max)
                            }))
                    {
                        continue;
                    }
                    if !library_creator.is_empty()
                        && !entry.author.to_lowercase().contains(&library_creator)
                        && !related.is_some_and(|record| {
                            record.author.to_lowercase().contains(&library_creator)
                                || record.uploader.to_lowercase().contains(&library_creator)
                        })
                    {
                        continue;
                    }
                    if !library_search.is_empty()
                        && ![
                            &entry.display_name,
                            &entry.author,
                            &entry.description,
                            &entry.uid,
                            &entry.folder_name,
                        ]
                        .into_iter()
                        .any(|text| text.to_lowercase().contains(&library_search))
                        && !related.is_some_and(|record| {
                            [&record.display_name, &record.description]
                                .into_iter()
                                .any(|text| text.to_lowercase().contains(&library_search))
                        })
                    {
                        continue;
                    }
                    self.installed_rows
                        .push(ModRow::new(related.cloned(), Some(entry.clone())));
                }
                self.installed_rows.sort_by_cached_key(|row| {
                    let installed = row.installed.as_ref().expect("installed row");
                    let name = installed.display_name.to_lowercase();
                    let (first, text) = match self.library_filters.sort {
                        LibrarySort::State => (i32::from(!installed.enabled), String::new()),
                        LibrarySort::Name => (0, String::new()),
                        LibrarySort::Rating => (
                            -row.vault.as_ref().map_or(0, |mod_| mod_.rating_tenths),
                            String::new(),
                        ),
                        LibrarySort::Newest => (
                            0,
                            row.vault
                                .as_ref()
                                .map_or(String::new(), |mod_| mod_.created_at.clone()),
                        ),
                        LibrarySort::Author => (0, installed.author.to_lowercase()),
                    };
                    (first, text, name)
                });
                if self.library_filters.sort == LibrarySort::Newest {
                    self.installed_rows.reverse();
                }
                if self.selected_installed.as_ref().is_some_and(|folder| {
                    !self.installed_rows.iter().any(|row| {
                        row.installed
                            .as_ref()
                            .is_some_and(|entry| &entry.folder_name == folder)
                    })
                }) {
                    self.selected_installed = None;
                }
                return;
            }

            let local = self.category == Category::Favorites;
            let source = if local {
                filters::favorite_page(
                    mods.vault
                        .iter()
                        .filter(|record| self.favorites.contains(&record.uid.to_lowercase())),
                    &self.query,
                )
            } else {
                let mut returned_query = mods.browse_query.clone();
                returned_query.page = self.query.page;
                if returned_query == self.query {
                    mods.browse.iter().collect()
                } else {
                    Vec::new()
                }
            };
            self.server_received = source.len();
            let records = source.into_iter().filter_map(|record| {
                let installed =
                    self.counterparts
                        .installed_for(record, &mods.vault, &mods.installed);
                self.applied_install_filter
                    .matches(installed, record)
                    .then_some((record, installed))
            });
            self.vault_rows.clear();
            if local {
                let records: Vec<_> = records.collect();
                let limit = self.page_size as usize;
                self.total_pages = records.len().div_ceil(limit).max(1) as u32;
                self.shown_page = self.query.page.clamp(1, self.total_pages);
                self.count = records.len();
                self.vault_rows.extend(
                    records
                        .into_iter()
                        .skip((self.shown_page as usize - 1) * limit)
                        .take(limit)
                        .map(vault_row),
                );
            } else {
                let mut returned_query = mods.browse_query.clone();
                returned_query.page = self.query.page;
                let current = returned_query == self.query;
                self.total_pages = if current {
                    mods.browse_total_pages.unwrap_or(1).max(1) as u32
                } else {
                    1
                };
                self.shown_page = if current {
                    mods.browse_query.page.clamp(1, self.total_pages)
                } else {
                    1
                };
                self.vault_rows.extend(records.map(vault_row));
                self.count = if current && self.applied_install_filter == Installation::Any {
                    mods.browse_total_records
                        .map_or(self.vault_rows.len(), |total| total.max(0) as usize)
                } else {
                    self.vault_rows.len()
                };
            }
            if self.selected_vault.as_ref().is_none_or(|uid| {
                !self
                    .vault_rows
                    .iter()
                    .any(|row| row.vault.as_ref().is_some_and(|record| &record.uid == uid))
            }) {
                self.selected_vault = self
                    .vault_rows
                    .first()
                    .and_then(|row| row.vault.as_ref().map(|record| record.uid.clone()));
            }
        });
    }

    fn request_page(&self, cx: &App) {
        if self.category != Category::Favorites {
            self.send(
                ModsCommand::SearchVault {
                    query: self.query.clone(),
                },
                cx,
            );
        }
    }

    fn change_page(&mut self, page: u32, cx: &mut Context<Self>) {
        self.compact_detail = false;
        self.query.page = page.clamp(1, self.total_pages);
        self.request_page(cx);
        self.refresh_rows(cx);
        self.vault_scroll.scroll_to_item(0, ScrollStrategy::Top);
        cx.notify();
    }

    fn submit_search(&mut self, cx: &mut Context<Self>) {
        let name = self.fields.search.read(cx).value().trim().to_owned();
        let creator = self.fields.creator.read(cx).value().trim().to_owned();
        if (self.category == Category::Featured && (!name.is_empty() || !creator.is_empty()))
            || (self.category == Category::Ui && self.kind == Some(ModType::Sim))
        {
            self.set_category(Category::All, cx);
        }
        self.apply_search(name, creator, cx);
    }

    fn apply_search(&mut self, name: String, creator: String, cx: &mut Context<Self>) {
        self.compact_detail = false;
        self.query = self.draft_query(name, creator, cx);
        self.applied_install_filter = self.install_filter;
        self.request_page(cx);
        self.refresh_rows(cx);
        self.remember_search(cx);
        self.vault_scroll.scroll_to_item(0, ScrollStrategy::Top);
        cx.notify();
    }

    fn draft_query(&self, name: String, creator: String, cx: &App) -> ModVaultQuery {
        let uploader_id = if self.category == Category::Mine {
            self.player
        } else {
            None
        };
        let mod_type = match (self.category, self.kind) {
            (Category::Ui, _) | (_, Some(ModType::Ui)) => "ui".into(),
            (_, Some(ModType::Sim)) => "sim".into(),
            _ => String::new(),
        };
        ModVaultQuery {
            search: name,
            author: creator,
            exact_name: self.scope == Scope::Exact,
            search_descriptions: self.scope == Scope::Description,
            recommended: self.category == Category::Featured,
            uploader_id,
            mod_type,
            ranked: self.ranked,
            min_rating_tenths: filters::rating_input(&self.fields.rating_min.read(cx).value()),
            max_rating_tenths: filters::rating_input(&self.fields.rating_max.read(cx).value()),
            date_field_updated: self.date_updated,
            after: crate::views::date_input::date_value(&self.fields.after, cx),
            before: crate::views::date_input::date_value(&self.fields.before, cx),
            sort_by: self.query.sort_by,
            sort_descending: self.query.sort_descending,
            page: 1,
            page_size: self.page_size,
        }
    }

    fn set_category(&mut self, category: Category, cx: &App) {
        self.category = category;
        self.query.sort_by = category.sort();
        self.query.sort_descending = category.sort() != ModSortField::Name;
        if self.memory != FilterMemory::Never {
            self.patch_browsing(
                BrowsingPreferencesPatch {
                    mod_vault_preset: Some(category.wire().into()),
                    mod_vault_sort: Some(String::new()),
                    ..Default::default()
                },
                cx,
            );
        }
    }

    fn choose_category(&mut self, category: Category, cx: &mut Context<Self>) {
        self.set_category(category, cx);
        let name = self.fields.search.read(cx).value().trim().to_owned();
        let creator = self.fields.creator.read(cx).value().trim().to_owned();
        self.apply_search(name, creator, cx);
    }

    fn sort_vault(&mut self, sort: ModSortField, cx: &mut Context<Self>) {
        self.compact_detail = false;
        self.query.sort_by = sort;
        self.query.sort_descending = sort != ModSortField::Name;
        self.query.page = 1;
        self.patch_browsing(
            BrowsingPreferencesPatch {
                mod_vault_sort: Some(filters::sort_wire(sort).into()),
                ..Default::default()
            },
            cx,
        );
        self.request_page(cx);
        self.refresh_rows(cx);
        self.remember_search(cx);
        self.vault_scroll.scroll_to_item(0, ScrollStrategy::Top);
        cx.notify();
    }

    fn reset_vault(&mut self, window: &mut Window, cx: &mut Context<Self>, submit: bool) {
        self.scope = Scope::Name;
        self.kind = None;
        self.ranked = None;
        self.install_filter = Installation::Any;
        self.applied_install_filter = Installation::Any;
        self.date_updated = true;
        self.advanced = false;
        for input in [
            &self.fields.search,
            &self.fields.creator,
            &self.fields.after,
            &self.fields.before,
            &self.fields.rating_min,
            &self.fields.rating_max,
        ] {
            input.update(cx, |state, cx| state.set_value("", window, cx));
        }
        if submit {
            self.set_category(Category::Featured, cx);
            self.apply_search(String::new(), String::new(), cx);
        } else {
            self.category = Category::Featured;
            self.query = ModVaultQuery {
                recommended: true,
                sort_by: self.query.sort_by,
                sort_descending: self.query.sort_descending,
                page_size: self.page_size,
                ..ModVaultQuery::default()
            };
        }
    }

    fn reset_library(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.library_filters = LibraryFilters::default();
        self.library_advanced = false;
        for input in [
            &self.library_search,
            &self.library_creator,
            &self.library_rating_min,
            &self.library_rating_max,
        ] {
            input.update(cx, |state, cx| state.set_value("", window, cx));
        }
        self.refresh_rows(cx);
        self.installed_scroll.scroll_to_item(0, ScrollStrategy::Top);
        cx.notify();
    }

    fn patch_browsing(&self, patch: BrowsingPreferencesPatch, cx: &App) {
        self.send(
            SettingsCommand::PatchBrowsing {
                patch: Box::new(patch),
            },
            cx,
        );
    }

    fn remember_search(&self, cx: &App) {
        if self.memory != FilterMemory::Restart {
            return;
        }
        let encoded = filters::remembered(&self.query, self.kind, self.applied_install_filter);
        self.send(SettingsCommand::remember_filter(SEARCH_KEY, encoded), cx);
    }

    fn focus_vault(&mut self, name: String, window: &mut Window, cx: &mut Context<Self>) {
        self.reset_vault(window, cx, false);
        self.set_category(Category::All, cx);
        self.scope = Scope::Exact;
        self.fields
            .search
            .update(cx, |state, cx| state.set_value(name.clone(), window, cx));
        self.apply_search(name, String::new(), cx);
    }

    fn installed_favorites(&self, cx: &App) -> Vec<String> {
        self.core.read(cx).read(|state| {
            state
                .mods
                .installed
                .iter()
                .filter(|record| {
                    let uid = record.uid.trim().to_lowercase();
                    record.enabled
                        || state
                            .settings
                            .browsing
                            .favorite_mods
                            .iter()
                            .any(|star| star.trim().to_lowercase() == uid)
                })
                .map(|record| record.uid.clone())
                .collect()
        })
    }

    fn favorite(&self, uid: &str) -> bool {
        self.favorites.contains(&uid.trim().to_lowercase())
    }

    fn toggle_favorite(&self, uid: &str, cx: &App) {
        self.send(
            SettingsCommand::SetListMember {
                list: PreferenceList::FavoriteMods,
                value: uid.into(),
                member: !self.favorite(uid),
            },
            cx,
        );
    }

    fn busy(&self) -> bool {
        matches!(self.install_status, ModInstallStatus::Installing { .. })
            || matches!(self.toggle_status, ModToggleStatus::Toggling { .. })
    }

    fn start_transfer(&mut self, command: ModsCommand, cx: &App) {
        if self.busy() {
            return;
        }
        self.send(command, cx);
    }

    fn check_updates(&mut self, cx: &mut Context<Self>) {
        self.checking_updates = Some(false);
        self.update_result = None;
        self.send(ModsCommand::ReloadVault, cx);
        // The core batches slice notifications. A fast offline failure or a
        // cached response can finish before this view has rendered Loading.
        self.update_note_timer = Some(cx.spawn(async move |view, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(300))
                .await;
            let _ = view.update(cx, |this, cx| {
                this.refresh_status(cx);
                this.refresh_rows(cx);
                this.finish_update_check(true, cx);
            });
        }));
        cx.notify();
    }

    fn finish_update_check(&mut self, coalesced: bool, cx: &mut Context<Self>) {
        let Some(started) = self.checking_updates else {
            return;
        };
        if self.catalogue_status == ModListStatus::Loading {
            self.checking_updates = Some(true);
            return;
        }
        if !started && !coalesced {
            return;
        }
        self.checking_updates = None;
        self.update_result = match &self.catalogue_status {
            ModListStatus::Failed { .. } => Some(("mods.installed.checkFailed", 0)),
            ModListStatus::Ready if self.update_count > 0 => {
                self.library_filters.choose(LibraryCategory::Updates);
                self.refresh_rows(cx);
                Some(("mods.installed.checkFound", self.update_count))
            }
            ModListStatus::Ready => Some(("mods.installed.checkNone", 0)),
            _ => None,
        };
        if self.update_result.is_some() {
            self.update_note_timer = Some(cx.spawn(async move |this, cx| {
                cx.background_executor().timer(Duration::from_secs(6)).await;
                let _ = this.update(cx, |this, cx| {
                    this.update_result = None;
                    cx.notify();
                });
            }));
        }
    }
}

fn page_size(value: u32) -> u32 {
    if value == 0 {
        DEFAULT_PAGE_SIZE
    } else {
        value
    }
}

fn rating_text(value: Option<i32>) -> String {
    value
        .map(|value| format!("{:.1}", f64::from(value) / 10.0))
        .unwrap_or_default()
}

fn vault_row((record, installed): (&VaultMod, Option<&InstalledMod>)) -> ModRow {
    ModRow::new(Some(record.clone()), installed.cloned())
}

/// A mod another view asked to see in the vault, picked up by `ModsView`.
#[derive(Default)]
struct VaultRequest(Option<String>);

impl Global for VaultRequest {}

/// Opens the Mods tab on the vault, searching for exactly this mod, as the
/// web client's `requestModVaultFocus`: from a lobby's or a replay's mod list.
pub fn show_in_vault(core: &Entity<Core>, name: impl Into<String>, cx: &mut App) {
    cx.set_global(VaultRequest(Some(name.into())));
    let core = core.read(cx);
    core.dispatch(NavCommand::Select { tab: Tab::Mods });
    core.dispatch(NavCommand::SelectModsSection {
        section: ModsSection::Vault,
    });
}

/// A mod's name as a small button that opens it in the vault, as the web
/// client's `replay-sim-mod` chips. `in_dialog` closes the dialog it sits in
/// first, so the vault is not left behind it.
pub fn vault_link(
    core: &Entity<Core>,
    id: impl Into<ElementId>,
    name: String,
    in_dialog: bool,
) -> gpui_kit::component::button::Button {
    use gpui_kit::component::button::ButtonVariants;
    use gpui_kit::component::{Sizable, WindowExt};
    let core = core.clone();
    let target = name.clone();
    crate::controls::button(id)
        .ghost()
        .small()
        .h(px(28.))
        .label(name.clone())
        .tooltip(crate::i18n::t_args(
            "lobby.details.openModInVault",
            &[("mod", &name)],
        ))
        .on_click(move |_, window, cx| {
            if in_dialog && window.has_active_dialog(cx) {
                window.close_dialog(cx);
            }
            show_in_vault(&core, target.clone(), cx);
        })
}
