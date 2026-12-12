use crate::checkbox::CheckboxText;
use crate::menu::AccessibleMenu;
use std::rc::Rc;

use faf_domain::state::{ReviewKind, ReviewTarget, UploadKind, UploadRequest};
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::Input;
use gpui_kit::component::menu::PopupMenuItem;
use gpui_kit::component::{Disableable, Selectable, Sizable, WindowExt};
use gpui_kit::prelude::*;

use crate::i18n::{t, t_args};
use crate::theme::tokens;

use super::*;

const SUMMARY_OFFSET: Pixels = px(40.);

const TYPE_OPTIONS: [(Option<ModType>, &str); 3] = [
    (None, "mods.view.any"),
    (Some(ModType::Ui), "mods.view.uiMods"),
    (Some(ModType::Sim), "mods.view.simMods"),
];
const INSTALLED_TYPE_OPTIONS: [(Option<ModType>, &str); 3] = [
    (None, "mods.installed.allTypes"),
    TYPE_OPTIONS[1],
    TYPE_OPTIONS[2],
];
const RANK_OPTIONS: [(Option<bool>, &str); 3] = [
    (None, "mods.view.any"),
    (Some(true), "mods.view.rankedSafe"),
    (Some(false), "mods.view.unranked"),
];
const STATE_OPTIONS: [(Option<bool>, &str); 3] = [
    (None, "mods.installed.anyState"),
    (Some(true), "mods.installed.enabled"),
    (Some(false), "mods.installed.disabled"),
];
const INSTALL_OPTIONS: [(Installation, &str); 4] = [
    (Installation::Any, "mods.view.any"),
    (Installation::Installed, "mods.view.installed"),
    (Installation::Available, "mods.view.notInstalled"),
    (Installation::Updates, "mods.view.updatesAvailable"),
];
const SCOPE_OPTIONS: [(Scope, &str); 3] = [
    (Scope::Name, "mods.view.searchIn.name"),
    (Scope::Description, "mods.view.searchIn.description"),
    (Scope::Exact, "mods.view.searchIn.exact"),
];
const DATE_OPTIONS: [(bool, &str); 2] = [
    (true, "mods.view.lastUpdated"),
    (false, "mods.view.uploaded"),
];
const LIBRARY_SORTS: [(LibrarySort, &str); 5] = [
    (LibrarySort::State, "mods.installed.sort.state"),
    (LibrarySort::Name, "mods.view.sort.name"),
    (LibrarySort::Rating, "mods.view.sort.rating"),
    (LibrarySort::Newest, "mods.view.sort.newest"),
    (LibrarySort::Author, "mods.vault.author"),
];
const LIBRARY_CATEGORIES: [(LibraryCategory, &str); 7] = [
    (LibraryCategory::All, "mods.view.preset.all"),
    (LibraryCategory::Favorites, "mods.view.preset.favorites"),
    (LibraryCategory::Enabled, "mods.installed.enabled"),
    (LibraryCategory::Disabled, "mods.installed.disabled"),
    (LibraryCategory::Ui, "mods.installed.uiMods"),
    (LibraryCategory::Sim, "mods.installed.simMods"),
    (LibraryCategory::Updates, "mods.view.updatesAvailable"),
];
const SECTIONS: [(ModsSection, &str); 2] = [
    (ModsSection::Vault, "mods.view.tab.vault"),
    (ModsSection::Installed, "mods.view.tab.installed"),
];

/// `--mods-detail-width` in `mods.css`: 380 px, 320 px at 1100 px and below.
fn detail_width(viewport_width: f32) -> f32 {
    if viewport_width <= 1100. {
        320.
    } else {
        380.
    }
}

impl Render for ModsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let source = vault::source_row(
            SECTIONS
                .into_iter()
                .enumerate()
                .map(|(index, (section, key))| {
                    vault::source_button(("mods-section", index), key, self.section == section, cx)
                        .icon(
                            crate::theme::icon(if section == ModsSection::Vault {
                                "globe"
                            } else {
                                "folder"
                            })
                            .size(px(15.)),
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.send(NavCommand::SelectModsSection { section }, cx);
                        }))
                        .into_any_element()
                })
                .collect::<Vec<_>>(),
            cx,
        )
        .id("mods-sections")
        .role(Role::Group)
        .aria_label(t("mods.view.modLibraryViews"));
        let upload =
            vault::upload_from_disk_button(&self.core, faf_domain::state::UploadKind::Mod, cx);
        let source = source.child(div().flex_1()).child(upload);
        let search = if self.section == ModsSection::Vault {
            self.vault_search(cx)
        } else {
            self.installed_search(cx)
        };
        let body = self.browser(window, cx);
        let results = if self.section == ModsSection::Installed {
            &self.installed_scroll
        } else {
            &self.vault_scroll
        };
        vault::page(
            source,
            search,
            body,
            &self.page_scroll,
            vault::uniform_at_top(results),
            cx,
        )
    }
}

impl ModsView {
    fn vault_search(&self, cx: &mut Context<Self>) -> Div {
        let search_hint = if self.scope == Scope::Description {
            "mods.view.nameDescriptionUid"
        } else {
            "mods.view.anyModName"
        };
        let primary = vec![
            grow(
                vault::field(
                    "mods.view.mod",
                    text_input(&self.fields.search, search_hint, cx),
                    cx,
                ),
                cx,
            ),
            vault::compact(
                vault::field(
                    "mods.view.searchIn",
                    div()
                        .id("mod-search-in-tooltip")
                        .tooltip(|window, cx| {
                            gpui_kit::component::tooltip::Tooltip::new(t("mods.view.searchInHint"))
                                .build(window, cx)
                        })
                        .child(choice(
                            "mods-name-scope",
                            self.scope,
                            &SCOPE_OPTIONS,
                            cx,
                            |this, scope, _, cx| {
                                this.scope = scope;
                                cx.notify();
                            },
                        )),
                    cx,
                ),
                cx,
            )
            .into_any_element(),
            grow(
                vault::field(
                    "mods.view.creator",
                    text_input(&self.fields.creator, "mods.view.anyCreatorUploader", cx),
                    cx,
                ),
                cx,
            ),
            vault::submit("mods-search")
                .when(vault::narrow_search(cx), |button| button.flex_grow(1.))
                .on_click(cx.listener(|this, _, _, cx| this.submit_search(cx)))
                .into_any_element(),
        ];
        let mut secondary: Vec<_> = Category::buttons()
            .enumerate()
            .filter(|(_, (category, _))| *category != Category::Mine || self.player.is_some())
            .map(|(index, (category, key))| {
                let button =
                    vault::preset(("mods-category", index), key, category == self.category);
                let button = match category {
                    Category::Favorites => button
                        .icon(crate::theme::star(true).size(px(14.)))
                        .tooltip(t("mods.view.preset.favoritesTitle")),
                    Category::Mine => button
                        .icon(crate::theme::icon("user").size(px(14.)))
                        .tooltip(t("mods.view.preset.mineTitle")),
                    _ => button,
                };
                button
                    .on_click(cx.listener(move |this, _, _, cx| this.choose_category(category, cx)))
                    .into_any_element()
            })
            .collect();
        // The type, out of More filters and beside the presets: it is the
        // filter people set most, and it narrows whichever preset is chosen
        // rather than replacing it, so it sits right of the divider as a tick,
        // like the replay search's quick filters. Applied at once.
        secondary.push(crate::views::maps::vault::divider(cx).into_any_element());
        for (kind, key) in [
            (ModType::Ui, "mods.view.uiMods"),
            (ModType::Sim, "mods.view.simMods"),
        ] {
            secondary.push(
                Checkbox::new(("mods-quick-type", kind as usize))
                    .search_panel_label(cx, t(key))
                    .checked(self.kind == Some(kind))
                    .on_click(cx.listener(move |this, _: &bool, _, cx| {
                        this.kind = filters::next_kind(this.kind, kind);
                        let name = this.fields.search.read(cx).value().trim().to_owned();
                        let creator = this.fields.creator.read(cx).value().trim().to_owned();
                        this.apply_search(name, creator, cx);
                    }))
                    .into_any_element(),
            );
        }
        secondary.push(div().flex_1().into_any_element());
        secondary.push(
            vault::button("saved-mod-searches", "replays.search.presets")
                .icon(crate::theme::icon("star").size(px(15.)))
                .on_click(cx.listener(|this, _, window, cx| this.open_saved_searches(window, cx)))
                .into_any_element(),
        );
        let hidden = usize::from(self.ranked.is_some())
            + usize::from(self.install_filter != Installation::Any)
            + usize::from(
                !self.fields.rating_min.read(cx).value().is_empty()
                    || !self.fields.rating_max.read(cx).value().is_empty(),
            )
            + usize::from(
                !self.fields.after.read(cx).value().is_empty()
                    || !self.fields.before.read(cx).value().is_empty(),
            );
        secondary.push(
            more("mods-advanced-toggle", self.advanced, hidden)
                .on_click(cx.listener(|this, _, _, cx| {
                    this.advanced = !this.advanced;
                    cx.notify();
                }))
                .into_any_element(),
        );
        secondary.push(
            vault::button("mods-clear", "mods.view.clear")
                .on_click(cx.listener(|this, _, window, cx| this.reset_vault(window, cx, true)))
                .into_any_element(),
        );
        let advanced = if self.advanced {
            vec![
                vault::field(
                    "mods.view.ranking",
                    choice(
                        "mods-filter-ranked",
                        self.ranked,
                        &RANK_OPTIONS,
                        cx,
                        |this, ranked, _, cx| {
                            this.ranked = ranked;
                            cx.notify();
                        },
                    ),
                    cx,
                )
                .into_any_element(),
                vault::field(
                    "mods.view.installation",
                    choice(
                        "mods-filter-installed",
                        self.install_filter,
                        &INSTALL_OPTIONS,
                        cx,
                        |this, install_filter, _, cx| {
                            this.install_filter = install_filter;
                            cx.notify();
                        },
                    ),
                    cx,
                )
                .into_any_element(),
                rating_fields(&self.fields.rating_min, &self.fields.rating_max, cx)
                    .into_any_element(),
                vault::field(
                    "mods.view.dateField",
                    choice(
                        "mods-filter-date",
                        self.date_updated,
                        &DATE_OPTIONS,
                        cx,
                        |this, updated, _, cx| {
                            this.date_updated = updated;
                            cx.notify();
                        },
                    ),
                    cx,
                )
                .into_any_element(),
                narrow(vault::field(
                    "mods.view.after",
                    crate::views::date_input::date_input(
                        "mods-after",
                        &self.fields.after,
                        text_input(&self.fields.after, "mods.view.after", cx),
                        false,
                        cx,
                    ),
                    cx,
                )),
                narrow(vault::field(
                    "mods.view.before",
                    crate::views::date_input::date_input(
                        "mods-before",
                        &self.fields.before,
                        text_input(&self.fields.before, "mods.view.before", cx),
                        false,
                        cx,
                    ),
                    cx,
                )),
            ]
        } else {
            Vec::new()
        };
        vault::search_panel(primary, secondary, advanced, cx)
    }

    fn installed_search(&self, cx: &mut Context<Self>) -> Div {
        let primary = vec![
            grow(
                vault::field(
                    "mods.view.mod",
                    text_input(
                        &self.library_search,
                        "mods.installed.searchInstalledMods",
                        cx,
                    ),
                    cx,
                ),
                cx,
            ),
            grow(
                vault::field(
                    "mods.view.creator",
                    text_input(&self.library_creator, "mods.view.anyCreatorUploader", cx),
                    cx,
                ),
                cx,
            ),
        ];
        let mut secondary: Vec<_> = LIBRARY_CATEGORIES
            .into_iter()
            .enumerate()
            .filter(|(_, (category, _))| match category {
                LibraryCategory::Favorites => {
                    self.favorite_count > 0 || self.library_filters.category == *category
                }
                LibraryCategory::Updates => {
                    self.update_count > 0 || self.library_filters.category == *category
                }
                _ => true,
            })
            .map(|(index, (category, key))| {
                vault::preset(
                    ("installed-mod-category", index),
                    key,
                    category == self.library_filters.category,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.library_filters.choose(category);
                    this.refresh_rows(cx);
                    this.installed_scroll.scroll_to_item(0, ScrollStrategy::Top);
                    cx.notify();
                }))
                .into_any_element()
            })
            .collect();
        let mut defaults = LibraryFilters::default();
        defaults.choose(self.library_filters.category);
        let hidden = usize::from(self.library_filters.mod_type != defaults.mod_type)
            + usize::from(self.library_filters.enabled != defaults.enabled)
            + usize::from(self.library_filters.ranked.is_some())
            + usize::from(
                !self.library_rating_min.read(cx).value().is_empty()
                    || !self.library_rating_max.read(cx).value().is_empty(),
            );
        secondary.push(div().flex_1().into_any_element());
        secondary.push(
            more("installed-mod-advanced", self.library_advanced, hidden)
                .on_click(cx.listener(|this, _, _, cx| {
                    this.library_advanced = !this.library_advanced;
                    cx.notify();
                }))
                .into_any_element(),
        );
        secondary.push(
            vault::button("installed-mod-clear", "mods.view.clear")
                .on_click(cx.listener(|this, _, window, cx| this.reset_library(window, cx)))
                .into_any_element(),
        );
        let advanced = if self.library_advanced {
            vec![
                vault::field(
                    "mods.view.type",
                    choice(
                        "installed-mod-filter-type",
                        self.library_filters.mod_type,
                        &INSTALLED_TYPE_OPTIONS,
                        cx,
                        |this, kind, _, cx| {
                            this.library_filters.mod_type = kind;
                            if matches!(
                                this.library_filters.category,
                                LibraryCategory::Ui | LibraryCategory::Sim
                            ) {
                                this.library_filters.category = LibraryCategory::All;
                            }
                            this.refresh_rows(cx);
                            cx.notify();
                        },
                    ),
                    cx,
                )
                .into_any_element(),
                vault::field(
                    "mods.installed.stateLabel",
                    choice(
                        "installed-mod-filter-state",
                        self.library_filters.enabled,
                        &STATE_OPTIONS,
                        cx,
                        |this, enabled, _, cx| {
                            this.library_filters.enabled = enabled;
                            if matches!(
                                this.library_filters.category,
                                LibraryCategory::Enabled | LibraryCategory::Disabled
                            ) {
                                this.library_filters.category = LibraryCategory::All;
                            }
                            this.refresh_rows(cx);
                            cx.notify();
                        },
                    ),
                    cx,
                )
                .into_any_element(),
                vault::field(
                    "mods.view.ranking",
                    choice(
                        "installed-mod-filter-ranked",
                        self.library_filters.ranked,
                        &RANK_OPTIONS,
                        cx,
                        |this, ranked, _, cx| {
                            this.library_filters.ranked = ranked;
                            this.refresh_rows(cx);
                            cx.notify();
                        },
                    ),
                    cx,
                )
                .into_any_element(),
                rating_fields(&self.library_rating_min, &self.library_rating_max, cx)
                    .into_any_element(),
            ]
        } else {
            Vec::new()
        };
        vault::search_panel(primary, secondary, advanced, cx)
    }

    fn browser(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = tokens(cx).clone();
        let installed = self.section == ModsSection::Installed;
        let viewport_width = f32::from(window.viewport_size().width);
        let side_width = detail_width(viewport_width);

        let selected_vault = (!installed)
            .then(|| {
                self.vault_rows
                    .iter()
                    .find(|row| {
                        row.vault.as_ref().is_some_and(|entry| {
                            self.selected_vault.as_deref() == Some(entry.uid.as_str())
                        })
                    })
                    .or_else(|| self.vault_rows.first())
                    .cloned()
            })
            .flatten();
        let show_side = !installed && selected_vault.is_some() && viewport_width > 900.;

        let (columns, card_width, gap) = if !installed {
            let reserved = if show_side {
                px(side_width) + colors.space(4)
            } else {
                px(0.)
            };
            let min_w = if viewport_width <= 700. { 180. } else { 220. };
            let (cols, width) = vault::grid_metrics(window, cx, reserved, min_w, 12.);
            (cols, width, colors.space(3))
        } else if viewport_width <= 700. {
            let (_, width) = vault::grid_metrics(window, cx, px(0.), 360., 8.);
            (1, width, colors.space(2))
        } else {
            let (cols, width) = vault::grid_metrics(window, cx, px(0.), 360., 8.);
            (cols, width, colors.space(2))
        };

        let (row_len, heading) = if installed {
            (self.installed_rows.len(), "mods.view.tab.installed")
        } else {
            (self.vault_rows.len(), "mods.view.tab.vault")
        };
        let empty = row_len == 0;
        let stale = !installed
            && self.category != Category::Favorites
            && self.browse_status == ModListStatus::Loading;

        let list_body = if empty {
            self.empty_browser(cx).into_any_element()
        } else {
            let row_count = row_len.div_ceil(columns.max(1));
            let list_id = if installed {
                "mods-installed-grid"
            } else {
                "mods-vault-grid"
            };
            let scroll = if installed {
                &self.installed_scroll
            } else {
                &self.vault_scroll
            };
            div()
                .id("mod-library-results")
                .role(Role::List)
                .aria_label(t(heading))
                .flex_1()
                .min_h_0()
                .min_w_0()
                .when(stale, |node| node.opacity(0.5))
                .child(
                    uniform_list(
                        list_id,
                        row_count,
                        cx.processor(move |this, range: std::ops::Range<usize>, window, cx| {
                            range
                                .map(|row_ix| {
                                    let rows = if installed {
                                        &this.installed_rows
                                    } else {
                                        &this.vault_rows
                                    };
                                    let start = row_ix * columns;
                                    let end = (start + columns).min(rows.len());
                                    let items = rows[start..end].to_vec();
                                    let cards = items.iter().map(|row| {
                                        if installed {
                                            this.installed_card(row, cx).into_any_element()
                                        } else {
                                            this.vault_card(row, card_width, window, cx)
                                                .into_any_element()
                                        }
                                    });
                                    vault::uniform_grid_row(columns, gap, cards).into_any_element()
                                })
                                .collect()
                        }),
                    )
                    .track_scroll(scroll)
                    .size_full(),
                )
                .into_any_element()
        };

        let pager = (!installed).then(|| self.pager(cx)).flatten();
        let main = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .gap(colors.space(2))
            .when(
                installed
                    || !empty
                    || !matches!(
                        if self.category == Category::Favorites {
                            &self.catalogue_status
                        } else {
                            &self.browse_status
                        },
                        ModListStatus::Failed { .. }
                    ),
                |main| main.child(self.toolbar(cx)),
            )
            .child(list_body)
            .children(pager);

        let workspace = div()
            .flex()
            .flex_1()
            .min_h_0()
            .gap(colors.space(4))
            .child(main)
            .children(selected_vault.as_ref().filter(|_| show_side).map(|row| {
                let preview_h = px((side_width * 10. / 16.).round());
                div()
                    .w(px(side_width))
                    .flex_shrink_0()
                    .flex()
                    .flex_col()
                    .min_h_0()
                    .pt(SUMMARY_OFFSET)
                    .child(self.vault_details(row, preview_h, cx))
            }));

        div()
            .id("mods-panel")
            .role(Role::TabPanel)
            .aria_label(t(heading))
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .gap(colors.space(2))
            .children(self.status(cx))
            .child(workspace)
    }

    fn status(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let status = match self.section {
            ModsSection::Installed => (
                &self.installed_status,
                "mods.installed.scanFailed",
                ModsCommand::LoadInstalled,
            ),
            ModsSection::Vault if self.category == Category::Favorites => (
                &self.catalogue_status,
                "mods.view.vaultFailed",
                ModsCommand::LoadVault,
            ),
            ModsSection::Vault => (
                &self.browse_status,
                "mods.view.searchFailed",
                ModsCommand::SearchVault {
                    query: self.query.clone(),
                },
            ),
        };
        let load_notice = |status: &ModListStatus, key: &str| match status {
            ModListStatus::Failed { reason } => Some((vault::failure_text(key, reason), true)),
            ModListStatus::Cancelled => Some((t("status.activity.cancelled"), false)),
            _ => None,
        };
        let mut parts = Vec::new();
        if self.section == ModsSection::Vault && self.category != Category::Favorites {
            if let Some((message, error)) =
                load_notice(&self.catalogue_status, "mods.view.vaultFailed")
            {
                parts.push(vault::notice(
                    message,
                    error,
                    Some(
                        vault::button("retry-mod-catalogue", "common.retry").on_click(
                            cx.listener(|this, _, _, cx| this.send(ModsCommand::LoadVault, cx)),
                        ),
                    ),
                    cx,
                ));
            }
        }
        if let Some((message, error)) = load_notice(status.0, status.1) {
            parts.push(vault::notice(
                message,
                error,
                Some(
                    vault::button("retry-mod-list", "common.retry").on_click(
                        cx.listener(move |this, _, _, cx| this.send(status.2.clone(), cx)),
                    ),
                ),
                cx,
            ));
        }
        if self.section == ModsSection::Vault
            && *status.0 == ModListStatus::Ready
            && self.vault_rows.is_empty()
            && self.total_pages > 1
        {
            let key = if self.server_received > 0 {
                "mods.view.pageFilteredOut"
            } else {
                "mods.view.pageEmpty"
            };
            let next = self.query.page.saturating_add(1);
            let action = (self.query.page < self.total_pages).then(|| {
                vault::button("mods-empty-next", "mods.view.nextPage")
                    .on_click(cx.listener(move |this, _, _, cx| this.change_page(next, cx)))
            });
            parts.push(vault::notice(t(key), false, action, cx));
        }
        if let ModInstallStatus::Failed { reason } = &self.install_status {
            parts.push(
                status_text(
                    "mod-install-status",
                    t_args(
                        "mods.vault.installFailed",
                        &[("reason", &crate::errors::plain_error(reason))],
                    ),
                    true,
                    cx,
                )
                .into_any_element(),
            );
        }
        if let ModToggleStatus::Failed { reason } = &self.toggle_status {
            parts.push(
                status_text(
                    "mod-toggle-status",
                    t_args(
                        "mods.vault.toggleFailed",
                        &[("reason", &crate::errors::plain_error(reason))],
                    ),
                    true,
                    cx,
                )
                .into_any_element(),
            );
        }
        if self.section == ModsSection::Vault
            && matches!(self.installed_status, ModListStatus::Failed { .. })
        {
            parts.push(vault::notice(
                t("mods.view.detectionUnavailable"),
                false,
                None,
                cx,
            ));
        }
        if self.section == ModsSection::Installed {
            if let Some((key, count)) = self.update_result {
                parts.push(
                    status_text(
                        "mods-update-result",
                        if count > 0 {
                            crate::i18n::t_plural(
                                key,
                                count as i64,
                                &[("count", &count.to_string())],
                            )
                        } else {
                            t(key)
                        },
                        key == "mods.installed.checkFailed",
                        cx,
                    )
                    .into_any_element(),
                );
            }
        }
        parts
    }

    fn toolbar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = tokens(cx).clone();
        let installed = self.section == ModsSection::Installed;
        let preset_label = Category::ALL
            .into_iter()
            .find(|(cat, _)| *cat == self.category)
            .map(|(_, key)| t(key));
        let vault_total_label = if self.applied_install_filter == Installation::Any {
            crate::i18n::t_count("mods.view.resultCount", self.count as i64)
        } else {
            t_args(
                "maps.view.resultCount",
                &[("count", &self.vault_rows.len().to_string())],
            )
        };
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .min_h(px(32.))
            .px(px(2.))
            .gap(colors.space(3))
            .child(if installed {
                div()
                    .flex_1()
                    .flex()
                    .items_baseline()
                    .gap(colors.space(2))
                    .child(
                        crate::theme::icon("folder")
                            .size(px(16.))
                            .text_color(colors.muted),
                    )
                    .child(
                        div()
                            .text_size(px(15.))
                            .font_weight(FontWeight::BOLD)
                            .child(crate::i18n::t_count(
                                "mods.installed.installedCount",
                                self.installed_rows.len() as i64,
                            )),
                    )
                    .child(
                        div()
                            .text_size(px(13.))
                            .text_color(colors.muted)
                            .child(t_args(
                                "mods.installed.activeCount",
                                &[("count", &self.active_count.to_string())],
                            )),
                    )
            } else {
                div()
                    .flex_1()
                    .flex()
                    .items_baseline()
                    .gap(colors.space(2))
                    .child(
                        crate::theme::icon("mods")
                            .size(px(16.))
                            .text_color(colors.muted),
                    )
                    .child(
                        div()
                            .text_size(px(15.))
                            .font_weight(FontWeight::BOLD)
                            .child(vault_total_label),
                    )
                    .children(preset_label.map(|label| {
                        div()
                            .text_size(px(13.))
                            .text_color(colors.muted)
                            .child(label)
                    }))
            })
            .when(installed, |node| {
                node.child(
                    vault::button(
                        "check-mod-updates",
                        if self.checking_updates.is_some() {
                            "mods.installed.checking"
                        } else {
                            "mods.installed.checkUpdates"
                        },
                    )
                    .ghost()
                    .text_color(colors.muted)
                    .icon(crate::theme::icon("download").size(px(15.)))
                    .disabled(
                        self.checking_updates.is_some()
                            || self.catalogue_status == ModListStatus::Loading,
                    )
                    .on_click(cx.listener(|this, _, _, cx| this.check_updates(cx))),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(colors.space(2))
                        .child(
                            div()
                                .text_size(px(12.))
                                .text_color(colors.muted)
                                .child(t("mods.view.sortBy")),
                        )
                        .child(div().min_w(px(150.)).child(choice(
                            "installed-mod-sort",
                            self.library_filters.sort,
                            &LIBRARY_SORTS,
                            cx,
                            |this, sort, _, cx| {
                                this.library_filters.sort = sort;
                                this.refresh_rows(cx);
                                this.installed_scroll.scroll_to_item(0, ScrollStrategy::Top);
                                cx.notify();
                            },
                        ))),
                )
                .when(self.favorite_count > 0, |node| {
                    node.child(
                        vault::button("enable-favorite-mods", "mods.installed.enableFavorites")
                            .icon(crate::theme::star(true).size(px(15.)))
                            .tooltip(t(if self.disabled_favorites == 0 {
                                "mods.installed.favoritesAllOn"
                            } else {
                                "mods.installed.enableFavoritesHint"
                            }))
                            .disabled(self.disabled_favorites == 0 || self.busy())
                            .on_click(cx.listener(|this, _, _, cx| {
                                let uids = this.installed_favorites(cx);
                                this.send(ModsCommand::SetActiveMods { uids }, cx);
                            })),
                    )
                })
                .child(
                    crate::controls::button("rescan-installed-mods")
                        .ghost()
                        .w(px(32.))
                        .h(px(32.))
                        .px_0()
                        .text_color(colors.muted)
                        .icon(crate::theme::icon("refresh").size(px(15.)))
                        .accessibility_label(t("mods.installed.rescan"))
                        .tooltip(t("mods.installed.rescan"))
                        .disabled(self.busy() || self.installed_status == ModListStatus::Loading)
                        .on_click(
                            cx.listener(|this, _, _, cx| this.send(ModsCommand::LoadInstalled, cx)),
                        ),
                )
            })
            .when(!installed, |node| {
                node.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(colors.space(2))
                        .child(
                            div()
                                .text_size(px(12.))
                                .text_color(colors.muted)
                                .child(t("mods.view.sortBy")),
                        )
                        .child(div().min_w(px(150.)).child(choice(
                            "vault-mod-sort",
                            self.query.sort_by,
                            &filters::SORTS,
                            cx,
                            |this, sort, _, cx| {
                                this.sort_vault(sort, cx);
                            },
                        ))),
                )
                .when(self.category != Category::Favorites, |node| {
                    node.child(
                        crate::controls::button("refresh-mod-search")
                            .ghost()
                            .w(px(32.))
                            .h(px(32.))
                            .px_0()
                            .text_color(colors.muted)
                            .icon(crate::theme::icon("refresh").size(px(15.)))
                            .accessibility_label(t("mods.view.refresh"))
                            .tooltip(t("mods.view.refresh"))
                            .disabled(self.browse_status == ModListStatus::Loading)
                            .on_click(cx.listener(|this, _, _, cx| this.request_page(cx))),
                    )
                })
            })
    }

    fn empty_browser(&self, cx: &App) -> impl IntoElement {
        let colors = tokens(cx);
        let (headline, hint) = if self.section == ModsSection::Installed {
            if self.installed_status != ModListStatus::Ready {
                (None, None)
            } else if self.installed_count == 0 {
                (Some("mods.installed.none"), Some("mods.installed.noneHint"))
            } else {
                (
                    Some("mods.installed.noMatch"),
                    Some("mods.installed.noMatchHint"),
                )
            }
        } else if self.total_pages > 1
            || (self.category == Category::Favorites
                && self.catalogue_status != ModListStatus::Ready)
            || (self.category != Category::Favorites && self.browse_status != ModListStatus::Ready)
        {
            (None, None)
        } else if self.category == Category::Mine
            && self.query.search.is_empty()
            && self.query.author.is_empty()
        {
            (Some("mods.view.emptyMine"), Some("mods.view.emptyMineHint"))
        } else if self.catalogue_empty
            && self.query.search.is_empty()
            && self.query.author.is_empty()
        {
            (
                Some("mods.view.emptyVault"),
                Some("mods.view.emptyVaultHint"),
            )
        } else {
            (Some("mods.view.noMatch"), Some("mods.view.noMatchHint"))
        };
        div()
            .flex()
            .flex_col()
            .flex_1()
            .items_center()
            .justify_center()
            .gap(colors.space(2))
            .p(colors.space(4))
            .when(headline.is_some() || hint.is_some(), |node| {
                node.bg(colors.surface)
                    .border_1()
                    .border_color(colors.border)
                    .rounded(colors.radius("lg"))
                    .child(
                        crate::theme::icon("mods")
                            .size(px(22.))
                            .text_color(colors.muted),
                    )
                    .children(
                        headline.map(|key| div().font_weight(FontWeight::SEMIBOLD).child(t(key))),
                    )
                    .children(hint.map(|key| div().text_color(colors.muted).child(t(key))))
            })
    }

    fn pager(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let loading =
            self.category != Category::Favorites && self.browse_status == ModListStatus::Loading;
        vault::pager(
            vault::PagerSpec {
                id: "mods-pagination",
                current_page: self.shown_page,
                total_pages: Some(self.total_pages),
                has_more: false,
                disabled: loading,
                jump: &self.pager_jump,
                aria_label: t("designSystem.pagination.aria"),
            },
            cx.weak_entity(),
            |this, page, _, cx| this.change_page(page, cx),
            cx,
        )
    }

    fn vault_card(
        &self,
        row: &ModRow,
        card_width: Pixels,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let colors = tokens(cx).clone();
        let record = row.vault.as_ref().expect("vault row");
        let uid = record.uid.clone();
        let key: SharedString = uid.clone().into();
        let selected = self.selected_vault.as_deref().map_or_else(
            || {
                self.vault_rows
                    .first()
                    .and_then(|first| first.vault.as_ref())
                    .is_some_and(|first| first.uid == uid)
            },
            |current| current == uid,
        );
        let in_use = row.installed.as_ref().is_some_and(|mod_| mod_.enabled);
        let narrow = f32::from(window.viewport_size().width) <= 900.;

        let (bg, border, hover_bg, hover_border) = match (selected, in_use) {
            (true, true) => {
                let edge = colors.ok.opacity(0.85);
                let fill = colors.surface.blend(colors.ok.opacity(0.12));
                (fill, edge, fill, edge)
            }
            (true, false) => {
                let edge = colors.border_strong.blend(colors.text.opacity(0.45));
                (colors.surface_raised, edge, colors.surface_raised, edge)
            }
            (false, true) => (
                colors.surface.blend(colors.ok.opacity(0.07)),
                colors.ok.opacity(0.55),
                colors.surface.blend(colors.ok.opacity(0.12)),
                colors.ok.opacity(0.75),
            ),
            (false, false) => (
                colors.surface,
                colors.border,
                colors.surface_raised,
                colors.border_strong,
            ),
        };

        // 16:10 cover band matching `.mod-vault-cover`.
        let cover_height = px((f32::from(card_width) * 10. / 16.)
            .clamp(112., 180.)
            .round());
        let updated = if record.updated_at.is_empty() {
            &record.created_at
        } else {
            &record.updated_at
        };

        let select_uid = uid.clone();
        let key_uid = uid.clone();
        let a11y_uid = uid.clone();
        let owner = cx.weak_entity();
        let open_row = row.clone();
        let key_row = row.clone();
        let a11y_row = row.clone();

        let foot_buttons = if let Some(local) = &row.installed {
            let local_remove = local.clone();
            let working = matches!(&self.install_status, ModInstallStatus::Installing { uid: busy, .. } if busy == &local.uid);
            div()
                .flex()
                .items_center()
                .gap(colors.space(2))
                .children(if row.has_update() {
                    self.install_button(row, true, cx)
                        .map(|btn| btn.h(px(30.)).px(px(10.)).into_any_element())
                } else {
                    Some(
                        self.toggle_button("toggle-mod-card", local, px(30.), cx)
                            .into_any_element(),
                    )
                })
                .child(
                    vault::square_icon_button("uninstall-mod-card", "trash", px(30.), true, cx)
                        .tooltip(t(if working {
                            "mods.installed.working"
                        } else {
                            "mods.vault.uninstall"
                        }))
                        .disabled(self.busy())
                        .accessibility_label(t_args(
                            "mods.installed.uninstallNamed",
                            &[("name", &record.display_name)],
                        ))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.confirm_uninstall(local_remove.clone(), window, cx)
                        })),
                )
        } else {
            div().flex().items_center().gap(colors.space(2)).children(
                self.install_button(row, true, cx)
                    .map(|btn| btn.h(px(30.)).px(px(10.))),
            )
        };

        div()
            .id(key)
            .role(Role::ListItem)
            .aria_label(record.display_name.clone())
            .aria_selected(selected)
            .flex()
            .flex_col()
            .size_full()
            .min_w_0()
            .overflow_hidden()
            .rounded(colors.radius("lg"))
            .when(selected, |card| card.border_2())
            .when(!selected, |card| card.border_1())
            .border_color(border)
            .bg(bg)
            .hover(move |style| style.bg(hover_bg).border_color(hover_border))
            .child(
                div()
                    .id("select-mod-card")
                    .role(Role::Button)
                    .aria_label(t_args("mods.vault.view", &[("name", &record.display_name)]))
                    .tab_index(0)
                    .cursor_pointer()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .focus_visible(|style| style.bg(colors.surface_hover))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.selected_vault = Some(select_uid.clone());
                        if narrow {
                            this.open_vault_detail_dialog(open_row.clone(), window, cx);
                        }
                        cx.notify();
                    }))
                    .on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                        if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                            cx.stop_propagation();
                            this.selected_vault = Some(key_uid.clone());
                            if narrow {
                                this.open_vault_detail_dialog(key_row.clone(), window, cx);
                            }
                            cx.notify();
                        }
                    }))
                    .on_a11y_action(AccessibleAction::Click, move |_, window, cx| {
                        let _ = owner.update(cx, |this, cx| {
                            this.selected_vault = Some(a11y_uid.clone());
                            if narrow {
                                this.open_vault_detail_dialog(a11y_row.clone(), window, cx);
                            }
                            cx.notify();
                        });
                    })
                    .child(
                        div()
                            .relative()
                            .w_full()
                            .h(cover_height)
                            .overflow_hidden()
                            .bg(colors.sidebar)
                            .border_b_1()
                            .border_color(colors.border)
                            .child(preview(
                                row.thumbnail_url.as_deref(),
                                &record.display_name,
                                self.offline,
                                px(40.),
                                cx,
                            ))
                            .when(record.recommended, |band| {
                                band.child(vault::featured_badge(t("mods.vault.featured"), cx))
                            }),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .min_w_0()
                            .gap(px(3.))
                            .px(px(12.))
                            .pt(px(12.))
                            .pb(px(6.))
                            .child(
                                div()
                                    .flex()
                                    .items_start()
                                    .justify_between()
                                    .gap(colors.space(2))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .h(px(36.4))
                                            .overflow_hidden()
                                            .line_clamp(2)
                                            .text_size(px(14.))
                                            .font_weight(FontWeight(650.))
                                            .line_height(relative(1.3))
                                            .child(record.display_name.clone()),
                                    )
                                    .when(!record.version.is_empty(), |row| {
                                        row.child(
                                            div()
                                                .flex_none()
                                                .text_size(px(12.))
                                                .text_color(colors.subtle)
                                                .child(t_args(
                                                    "common.version",
                                                    &[("version", &record.version)],
                                                )),
                                        )
                                    }),
                            )
                            .child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .text_color(colors.muted)
                                    .text_size(px(12.))
                                    .child(author_line(&record.author)),
                            ),
                    )
                    .child(
                        div()
                            .mt_auto()
                            .flex()
                            .flex_col()
                            .gap(px(6.))
                            .px(px(12.))
                            .pt(px(2.))
                            .pb(px(12.))
                            .child(
                                div()
                                    .h(px(20.))
                                    .flex()
                                    .items_center()
                                    .gap(px(4.))
                                    .overflow_hidden()
                                    .child(vault::tag_badge(
                                        t(match record.mod_type {
                                            ModType::Ui => "mods.vault.typeBadge.ui",
                                            ModType::Sim => "mods.vault.typeBadge.sim",
                                        }),
                                        match record.mod_type {
                                            ModType::Ui => vault::TagTone::Neutral,
                                            ModType::Sim => vault::TagTone::Accent,
                                        },
                                        cx,
                                    ))
                                    .when(record.mod_type == ModType::Sim, |tags| {
                                        tags.child(vault::tag_badge(
                                            t(if record.ranked {
                                                "mods.vault.state.ranked"
                                            } else {
                                                "mods.vault.state.unranked"
                                            }),
                                            if record.ranked {
                                                vault::TagTone::Ok
                                            } else {
                                                vault::TagTone::Accent
                                            },
                                            cx,
                                        ))
                                    })
                                    .when(in_use, |tags| {
                                        tags.child(
                                            div()
                                                .id("mod-card-in-use")
                                                .tooltip(|window, cx| {
                                                    gpui_kit::component::tooltip::Tooltip::new(t(
                                                        "mods.vault.inUseHint",
                                                    ))
                                                    .build(window, cx)
                                                })
                                                .child(vault::tag_badge(
                                                    t("mods.vault.inUse"),
                                                    vault::TagTone::Ok,
                                                    cx,
                                                )),
                                        )
                                    }),
                            )
                            .child(
                                div()
                                    .h(px(18.))
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(10.))
                                    .text_size(px(12.))
                                    .child(
                                        mod_fact(
                                            "mod-card-updated",
                                            display_date(updated),
                                            t("mods.vault.lastUpdated"),
                                        )
                                        .text_color(colors.subtle),
                                    )
                                    .child(mod_rating(record, cx)),
                            ),
                    ),
            )
            .child(
                div()
                    .flex()
                    .min_h(px(46.))
                    .p(colors.space(2))
                    .items_center()
                    .justify_between()
                    .gap(colors.space(2))
                    .bg(colors.surface.blend(colors.bg.opacity(0.45)))
                    .border_t_1()
                    .border_color(colors.border)
                    .child(self.favorite_icon_button(
                        "favorite-mod-card",
                        &uid,
                        &record.display_name,
                        px(30.),
                        cx,
                    ))
                    .child(foot_buttons),
            )
    }

    fn installed_card(&self, row: &ModRow, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = tokens(cx).clone();
        let local = row.installed.as_ref().expect("installed row");
        let folder = local.folder_name.clone();
        let name = local.display_name.clone();
        let enabled = local.enabled;
        let working = matches!(&self.install_status, ModInstallStatus::Installing { uid, .. } if uid == &local.uid);
        let has_update = row.has_update();

        let (bg, border, hover_bg, hover_border) = if enabled {
            (
                colors.surface.blend(colors.ok.opacity(0.07)),
                colors.ok.opacity(0.55),
                colors.surface.blend(colors.ok.opacity(0.12)),
                colors.ok.opacity(0.75),
            )
        } else {
            (
                colors.surface,
                colors.border,
                colors.surface_raised,
                colors.border_strong,
            )
        };

        let open_row = row.clone();
        let key_row = row.clone();
        let local_remove = local.clone();
        let folder_open = folder.clone();
        let type_version = if local.version.is_empty() {
            t(type_key(local.mod_type))
        } else {
            format!(
                "{} · {}",
                t(type_key(local.mod_type)),
                t_args("common.version", &[("version", &local.version)])
            )
        };

        let update_btn = has_update
            .then_some(row.vault.as_ref())
            .flatten()
            .map(|meta| {
                let cmd = ModsCommand::UpdateMod {
                    uid: meta.uid.clone(),
                    folder_name: local.folder_name.clone(),
                    download_url: meta.download_url.clone(),
                };
                crate::controls::button(SharedString::from(format!(
                    "installed-mod-update-{folder}"
                )))
                .primary()
                .w(px(28.))
                .h(px(28.))
                .px_0()
                .icon(crate::theme::icon("download").size(px(14.)))
                .accessibility_label(format!("{}: {}", t("mods.vault.update"), name))
                .tooltip(t(if working {
                    "mods.installed.working"
                } else {
                    "mods.vault.update"
                }))
                .disabled(self.busy() || meta.download_url.is_empty())
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.start_transfer(cmd.clone(), cx);
                }))
            });

        div()
            .id(SharedString::from(format!("installed-mod-card-{folder}")))
            .role(Role::ListItem)
            .w_full()
            .h(px(76.))
            .min_w_0()
            .p(px(7.))
            .flex()
            .items_center()
            .gap(colors.space(3))
            .bg(bg)
            .border_1()
            .border_color(border)
            .rounded(colors.radius("lg"))
            .hover(move |style| style.bg(hover_bg).border_color(hover_border))
            .child(
                div()
                    .id(SharedString::from(format!("installed-mod-open-{folder}")))
                    .role(Role::Button)
                    .aria_label(t("mods.installed.openDetails"))
                    .tab_index(0)
                    .cursor_pointer()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap(colors.space(3))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.open_installed_detail_dialog(open_row.clone(), window, cx);
                    }))
                    .on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                        if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                            cx.stop_propagation();
                            this.open_installed_detail_dialog(key_row.clone(), window, cx);
                        }
                    }))
                    .child(
                        div()
                            .size(px(60.))
                            .flex_none()
                            .rounded(colors.radius("md"))
                            .border_1()
                            .border_color(colors.border)
                            .bg(colors.sidebar)
                            .overflow_hidden()
                            .child(preview(
                                row.thumbnail_url.as_deref(),
                                &name,
                                self.offline,
                                px(25.),
                                cx,
                            )),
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
                                    .truncate()
                                    .text_size(px(12.))
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(colors.text)
                                    .child(name.clone()),
                            )
                            .child(
                                div()
                                    .truncate()
                                    .text_size(px(12.))
                                    .text_color(colors.muted)
                                    .child(author_line(&local.author)),
                            )
                            .child(
                                div()
                                    .truncate()
                                    .text_size(px(12.))
                                    .text_color(colors.muted)
                                    .child(type_version),
                            ),
                    ),
            )
            .child(
                div()
                    .h_full()
                    .flex_none()
                    .flex()
                    .flex_col()
                    .items_end()
                    .justify_between()
                    .gap(px(6.))
                    .child(div().children(row.vault.as_ref().map(|meta| mod_rating(meta, cx))))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(colors.space(1))
                            .child(self.favorite_icon_button(
                                "favorite-installed-mod-card",
                                &local.uid,
                                &name,
                                px(28.),
                                cx,
                            ))
                            .children(update_btn)
                            .child(self.toggle_button(
                                "toggle-installed-mod-card",
                                local,
                                px(28.),
                                cx,
                            ))
                            .child(
                                vault::square_icon_button(
                                    SharedString::from(format!("installed-mod-folder-{folder}")),
                                    "folder",
                                    px(28.),
                                    false,
                                    cx,
                                )
                                .accessibility_label(t_args(
                                    "common.openFolderNamed",
                                    &[("name", &name)],
                                ))
                                .tooltip(t("common.openFolder"))
                                .on_click(cx.listener(
                                    move |this, _, window, cx| {
                                        this.open_folder(folder_open.clone(), window, cx);
                                    },
                                )),
                            )
                            .child(
                                vault::square_icon_button(
                                    SharedString::from(format!("installed-mod-remove-{folder}")),
                                    "trash",
                                    px(28.),
                                    true,
                                    cx,
                                )
                                .disabled(self.busy())
                                .accessibility_label(t_args(
                                    "mods.installed.uninstallNamed",
                                    &[("name", &name)],
                                ))
                                .tooltip(t(if working {
                                    "mods.installed.working"
                                } else {
                                    "mods.installed.uninstall"
                                }))
                                .on_click(cx.listener(
                                    move |this, _, window, cx| {
                                        this.confirm_uninstall(local_remove.clone(), window, cx);
                                    },
                                )),
                            ),
                    ),
            )
    }

    fn vault_details(
        &self,
        row: &ModRow,
        preview_height: Pixels,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let colors = tokens(cx).clone();
        let record = row.vault.as_ref().expect("vault detail row");
        let name = record.display_name.as_str();
        let active = row.installed.as_ref().is_some_and(|local| local.enabled);
        let update_available = row.has_update();
        let mine = !self.offline && self.player.is_some() && self.player == record.uploader_id;

        let report_name = record.display_name.clone();
        let report_details = vec![
            ("mods.vault.author", record.author.clone()),
            (
                "mods.vault.version",
                t_args("common.version", &[("version", &record.version)]),
            ),
            ("mods.vault.uid", record.uid.clone()),
        ];
        let report = crate::controls::button("report-vault-mod")
            .ghost()
            .w(px(24.))
            .h(px(24.))
            .px_0()
            .flex_none()
            .text_color(colors.muted)
            .icon(crate::theme::icon("flag").size(px(13.)))
            .accessibility_label(t("vault.report.action"))
            .tooltip(t("vault.report.action"))
            .on_click(move |_, window, cx| {
                vault::report::open(
                    "mods.vault.reportKind",
                    report_name.clone(),
                    report_details.clone(),
                    window,
                    cx,
                );
            });

        let rating = if record.reviews > 0 {
            t_args(
                "mods.vault.ratingSummary",
                &[
                    ("rating", &rating_text(Some(record.rating_tenths))),
                    ("reviews", &record.reviews.to_string()),
                ],
            )
        } else {
            t("mods.vault.notRated")
        };
        let updated = if record.updated_at.is_empty() {
            &record.created_at
        } else {
            &record.updated_at
        };
        let facts_groups = vec![vec![
            (
                t("mods.vault.version"),
                if record.version.is_empty() {
                    t("common.notAvailable")
                } else {
                    t_args("common.version", &[("version", &record.version)])
                },
                record.version.is_empty(),
            ),
            (t("mods.vault.reviews"), rating, record.reviews == 0),
            (
                t("mods.vault.published"),
                display_date(&record.created_at),
                record.created_at.is_empty(),
            ),
            (
                t("mods.vault.updated"),
                display_date(updated),
                updated.is_empty(),
            ),
        ]];

        let description = {
            let clean = library::clean_description(&record.description);
            if !clean.is_empty() {
                clean.to_owned()
            } else {
                row.installed
                    .as_ref()
                    .map(|local| library::clean_description(&local.description))
                    .filter(|text| !text.is_empty())
                    .map(str::to_owned)
                    .unwrap_or_else(|| t("mods.vault.noDescription"))
            }
        };

        let starred = self.favorite(&record.uid);
        let fav_uid = record.uid.clone();
        let favorite_row = crate::controls::button("favorite-mod-detail")
            .ghost()
            .w_full()
            .h(px(34.))
            .px(colors.space(3))
            .justify_start()
            .text_color(colors.text)
            .accessibility_label(t_args(
                if starred {
                    "mods.vault.removeFavoriteAria"
                } else {
                    "mods.vault.addFavoriteAria"
                },
                &[("name", name)],
            ))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(colors.space(2))
                    .child(
                        crate::theme::star(starred)
                            .size(px(15.))
                            .text_color(if starred { colors.accent } else { colors.muted }),
                    )
                    .child(div().text_size(px(13.)).child(t(if starred {
                        "mods.vault.favorited"
                    } else {
                        "mods.vault.favorite"
                    }))),
            )
            .on_click(cx.listener(move |this, _, _, cx| this.toggle_favorite(&fav_uid, cx)));

        let reviews_row = (record.mod_id > 0).then(|| {
            let target = ReviewTarget {
                kind: ReviewKind::Mod,
                id: record.mod_id,
                name: record.display_name.clone(),
            };
            vault::detail_action("mod-reviews", "chat", t("mods.vault.reviews"), false, cx)
                .on_click(cx.listener(move |this, _, window, cx| {
                    vault::reviews::open(&this.core, target.clone(), window, cx);
                }))
        });

        let rename_row = mine.then(|| {
            let subject = record.clone();
            let local = row.installed.clone();
            let btn = vault::detail_action(
                "rename-vault-mod",
                "edit",
                t("mods.rename.action"),
                false,
                cx,
            )
            .disabled(self.busy() || local.is_none());
            let btn = if local.is_none() {
                btn.tooltip(t("mods.rename.needsInstall"))
            } else {
                btn
            };
            btn.on_click(cx.listener(move |this, _, window, cx| {
                if let Some(local) = &local {
                    this.rename_mod(subject.clone(), local.clone(), window, cx);
                }
            }))
        });

        let extra_toggle_row = row.installed.as_ref().filter(|_| update_available).map(|local| {
            let uid = local.uid.clone();
            let next_enabled = !local.enabled;
            let toggling = matches!(&self.toggle_status, ModToggleStatus::Toggling { uid: busy } if *busy == local.uid);
            vault::detail_action(
                "toggle-mod-detail-secondary",
                if local.enabled { "close" } else { "check" },
                t(if toggling {
                    "mods.vault.toggling"
                } else if local.enabled {
                    "mods.vault.disable"
                } else {
                    "mods.vault.enable"
                }),
                false,
                cx,
            )
            .disabled(self.busy())
            .on_click(cx.listener(move |this, _, _, cx| {
                this.send(
                    ModsCommand::ToggleMod {
                        uid: uid.clone(),
                        enabled: next_enabled,
                    },
                    cx,
                );
            }))
        });

        let open_folder_row = row.installed.as_ref().map(|local| {
            let folder = local.folder_name.clone();
            vault::detail_action(
                "open-installed-mod-folder",
                "folder",
                t("common.openFolder"),
                false,
                cx,
            )
            .accessibility_label(t_args(
                "common.openFolderNamed",
                &[("name", &local.display_name)],
            ))
            .on_click(cx.listener(move |this, _, window, cx| {
                this.open_folder(folder.clone(), window, cx);
            }))
        });

        let uninstall_row = row.installed.as_ref().map(|local| {
            let local = local.clone();
            vault::detail_action(
                "uninstall-mod",
                "trash",
                t("mods.vault.uninstall"),
                true,
                cx,
            )
            .accessibility_label(t_args(
                "mods.installed.uninstallNamed",
                &[("name", &local.display_name)],
            ))
            .disabled(self.busy())
            .on_click(cx.listener(move |this, _, window, cx| {
                this.confirm_uninstall(local.clone(), window, cx);
            }))
        });

        let primary_footer = if update_available {
            self.install_button(row, false, cx)
                .map(|btn| {
                    btn.w_full()
                        .h(px(36.))
                        .icon(crate::theme::icon("download").size(px(15.)))
                        .into_any_element()
                })
                .unwrap_or_else(|| div().into_any_element())
        } else if let Some(local) = &row.installed {
            let uid = local.uid.clone();
            let next_enabled = !local.enabled;
            let toggling = matches!(&self.toggle_status, ModToggleStatus::Toggling { uid: busy } if *busy == local.uid);
            let btn = vault::button(
                "toggle-mod",
                if toggling {
                    "mods.vault.toggling"
                } else if local.enabled {
                    "mods.vault.disable"
                } else {
                    "mods.vault.enable"
                },
            )
            .w_full()
            .h(px(36.))
            .icon(crate::theme::icon(if local.enabled { "close" } else { "check" }).size(px(15.)))
            .disabled(self.busy())
            .on_click(cx.listener(move |this, _, _, cx| {
                this.send(
                    ModsCommand::ToggleMod {
                        uid: uid.clone(),
                        enabled: next_enabled,
                    },
                    cx,
                );
            }));
            if local.enabled {
                btn.into_any_element()
            } else {
                btn.primary().into_any_element()
            }
        } else {
            self.install_button(row, false, cx)
                .map(|btn| {
                    btn.w_full()
                        .h(px(36.))
                        .icon(crate::theme::icon("download").size(px(15.)))
                        .into_any_element()
                })
                .unwrap_or_else(|| div().into_any_element())
        };

        div()
            .id("mod-detail")
            .role(Role::Region)
            .aria_label(record.display_name.clone())
            .flex()
            .flex_col()
            .w_full()
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .bg(colors.surface)
            .border_1()
            .border_color(colors.border)
            .rounded(colors.radius("lg"))
            .child(
                div()
                    .w_full()
                    .h(preview_height)
                    .flex_none()
                    .bg(colors.sidebar)
                    .border_b_1()
                    .border_color(colors.border)
                    .overflow_hidden()
                    .child(preview(
                        row.thumbnail_url.as_deref(),
                        name,
                        self.offline,
                        px(40.),
                        cx,
                    )),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .p(colors.space(4))
                    .child(
                        div()
                            .flex()
                            .items_start()
                            .gap(colors.space(2))
                            .child(
                                div()
                                    .id("mod-detail-heading")
                                    .role(Role::Heading)
                                    .aria_label(record.display_name.clone())
                                    .flex_1()
                                    .min_w_0()
                                    .text_size(px(20.))
                                    .font_weight(FontWeight::BOLD)
                                    .line_height(relative(1.25))
                                    .child(record.display_name.clone()),
                            )
                            .child(report),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(2.))
                            .text_size(px(12.))
                            .text_color(colors.muted)
                            .child(if record.author.is_empty() {
                                t("mods.vault.unknownAuthor")
                            } else {
                                t_args("mods.vault.authoredBy", &[("author", &record.author)])
                            })
                            .when(!record.uploader.is_empty(), |byline| {
                                byline.child(t_args(
                                    "mods.vault.uploadedBy",
                                    &[("uploader", &record.uploader)],
                                ))
                            }),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap(px(4.))
                            .pt(px(2.))
                            .child(vault::tag_badge(
                                t(type_key(record.mod_type)),
                                match record.mod_type {
                                    ModType::Ui => vault::TagTone::Neutral,
                                    ModType::Sim => vault::TagTone::Accent,
                                },
                                cx,
                            ))
                            .when(record.mod_type == ModType::Sim, |tags| {
                                tags.child(vault::tag_badge(
                                    t(if record.ranked {
                                        "mods.vault.state.ranked"
                                    } else {
                                        "mods.vault.state.unranked"
                                    }),
                                    if record.ranked {
                                        vault::TagTone::Ok
                                    } else {
                                        vault::TagTone::Accent
                                    },
                                    cx,
                                ))
                            })
                            .when(record.recommended, |tags| {
                                tags.child(vault::tag_badge(
                                    t("mods.vault.featured"),
                                    vault::TagTone::Accent,
                                    cx,
                                ))
                            })
                            .when(active, |tags| {
                                tags.child(
                                    div()
                                        .id("mod-detail-in-use")
                                        .tooltip(|window, cx| {
                                            gpui_kit::component::tooltip::Tooltip::new(t(
                                                "mods.vault.inUseHint",
                                            ))
                                            .build(window, cx)
                                        })
                                        .child(vault::tag_badge(
                                            t("mods.vault.inUse"),
                                            vault::TagTone::Ok,
                                            cx,
                                        )),
                                )
                            }),
                    ),
            )
            .child(vault::facts_strip(facts_groups, cx))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(colors.space(4))
                    .p(colors.space(4))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(4.))
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .font_weight(FontWeight(650.))
                                    .text_color(colors.subtle)
                                    .child(t("mods.vault.description").to_uppercase()),
                            )
                            .child(
                                div()
                                    .text_size(px(12.5))
                                    .line_height(relative(1.45))
                                    .text_color(colors.muted)
                                    .child(description),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(colors.space(2))
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(2.))
                                    .child(favorite_row)
                                    .children(reviews_row)
                                    .children(rename_row)
                                    .children(extra_toggle_row)
                                    .children(open_folder_row)
                                    .children(uninstall_row),
                            )
                            .child(primary_footer),
                    ),
            )
    }

    fn open_vault_detail_dialog(&self, row: ModRow, window: &mut Window, cx: &mut Context<Self>) {
        let parent = cx.entity();
        let uid = row
            .vault
            .as_ref()
            .map(|r| r.uid.clone())
            .unwrap_or_default();
        let heading = row
            .vault
            .as_ref()
            .map(|r| r.display_name.clone())
            .unwrap_or_default();
        let fallback = row;
        window.open_dialog(cx, move |dialog, window, cx| {
            let width = (f32::from(window.viewport_size().width) - 32.).min(428.);
            let height = (window.viewport_size().height - px(140.))
                .max(px(240.))
                .min(px(640.));
            let content = parent.update(cx, |this, cx| {
                let current = this
                    .vault_rows
                    .iter()
                    .find(|r| r.vault.as_ref().is_some_and(|v| v.uid == uid))
                    .cloned()
                    .unwrap_or_else(|| fallback.clone());
                div()
                    .max_h(height)
                    .flex()
                    .flex_col()
                    .child(this.vault_details(&current, px(210.), cx))
            });
            dialog
                .title(heading.clone())
                .width(px(width))
                .child(content)
        });
    }

    fn open_installed_detail_dialog(
        &self,
        row: ModRow,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let parent = cx.entity();
        let folder = row
            .installed
            .as_ref()
            .map(|m| m.folder_name.clone())
            .unwrap_or_default();
        let heading = row
            .installed
            .as_ref()
            .map(|m| m.display_name.clone())
            .unwrap_or_default();
        let fallback = row;
        window.open_dialog(cx, move |dialog, window, cx| {
            let viewport_w = f32::from(window.viewport_size().width);
            let width = (viewport_w - 32.).min(720.);
            let height = (window.viewport_size().height - px(140.))
                .max(px(260.))
                .min(px(660.));
            let stacked = viewport_w <= 720.;
            let content = parent.update(cx, |this, cx| {
                let current = this
                    .installed_rows
                    .iter()
                    .find(|r| {
                        r.installed
                            .as_ref()
                            .is_some_and(|m| m.folder_name == folder)
                    })
                    .cloned()
                    .unwrap_or_else(|| fallback.clone());
                this.installed_detail_body(&current, stacked, height, cx)
            });
            dialog
                .title(heading.clone())
                .width(px(width))
                .child(content)
        });
    }

    fn installed_detail_body(
        &self,
        row: &ModRow,
        stacked: bool,
        max_height: Pixels,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let colors = tokens(cx).clone();
        let local = row.installed.as_ref().expect("installed detail row");
        let meta = row.vault.as_ref();
        let update_available = row.has_update();
        let version_value = if local.version.is_empty() {
            t("common.notAvailable")
        } else if let Some(vault_meta) = meta.filter(|_| update_available) {
            format!(
                "{} -> {}",
                t_args("common.version", &[("version", &local.version)]),
                t_args("common.version", &[("version", &vault_meta.version)])
            )
        } else {
            t_args("common.version", &[("version", &local.version)])
        };
        let mut facts = vec![
            (
                t("mods.vault.version"),
                version_value,
                local.version.is_empty(),
            ),
            (
                t("mods.installed.stateLabel"),
                t(if local.enabled {
                    "mods.installed.enabled"
                } else {
                    "mods.installed.disabled"
                }),
                false,
            ),
        ];
        if let Some(vault_meta) = meta {
            let rating = if vault_meta.reviews > 0 {
                t_args(
                    "mods.vault.ratingSummary",
                    &[
                        ("rating", &rating_text(Some(vault_meta.rating_tenths))),
                        ("reviews", &vault_meta.reviews.to_string()),
                    ],
                )
            } else {
                t("mods.vault.notRated")
            };
            let updated = if vault_meta.updated_at.is_empty() {
                &vault_meta.created_at
            } else {
                &vault_meta.updated_at
            };
            facts.push((t("mods.vault.reviews"), rating, vault_meta.reviews == 0));
            facts.push((
                t("mods.vault.updated"),
                display_date(updated),
                updated.is_empty(),
            ));
        }

        let description = meta
            .map(|r| library::clean_description(&r.description))
            .filter(|s| !s.is_empty())
            .or_else(|| {
                let s = library::clean_description(&local.description);
                (!s.is_empty()).then_some(s)
            })
            .map(str::to_owned)
            .unwrap_or_else(|| t("mods.vault.noDescription"));

        let view_in_vault = meta.map(|vault_meta| {
            let name = vault_meta.display_name.clone();
            vault::detail_action(
                "show-mod-in-vault",
                "globe",
                t("mods.installed.viewInVault"),
                false,
                cx,
            )
            .on_click(cx.listener(move |this, _, window, cx| {
                this.open_vault_search = Some(name.clone());
                this.send(
                    NavCommand::SelectModsSection {
                        section: ModsSection::Vault,
                    },
                    cx,
                );
                window.close_dialog(cx);
            }))
        });

        let publish_row = (!self.offline).then(|| {
            let request = UploadRequest {
                kind: UploadKind::Mod,
                folder_name: local.folder_name.clone(),
                display_name: local.display_name.clone(),
                ranked: false,
                source_path: None,
                rename_to: String::new(),
            };
            vault::detail_action(
                "publish-installed-mod",
                "upload",
                t("mods.installed.publish"),
                false,
                cx,
            )
            .disabled(self.busy())
            .on_click(cx.listener(move |this, _, window, cx| {
                window.close_dialog(cx);
                vault::uploads::open(&this.core, request.clone(), window, cx);
            }))
        });

        let folder = local.folder_name.clone();
        let open_folder_row = vault::detail_action(
            "open-installed-mod-folder",
            "folder",
            t("common.openFolder"),
            false,
            cx,
        )
        .on_click(cx.listener(move |this, _, window, cx| {
            this.open_folder(folder.clone(), window, cx);
        }));

        let local_remove = local.clone();
        let uninstall_row = vault::detail_action(
            "uninstall-mod",
            "trash",
            t("mods.vault.uninstall"),
            true,
            cx,
        )
        .disabled(self.busy())
        .on_click(cx.listener(move |this, _, window, cx| {
            window.close_dialog(cx);
            this.confirm_uninstall(local_remove.clone(), window, cx);
        }));

        let primary_footer = if update_available {
            self.install_button(row, false, cx)
                .map(|btn| {
                    btn.w_full()
                        .h(px(36.))
                        .icon(crate::theme::icon("download").size(px(15.)))
                        .into_any_element()
                })
                .unwrap_or_else(|| div().into_any_element())
        } else {
            let uid = local.uid.clone();
            let next_enabled = !local.enabled;
            let toggling = matches!(&self.toggle_status, ModToggleStatus::Toggling { uid: busy } if *busy == local.uid);
            let btn = vault::button(
                "toggle-installed-mod-detail",
                if toggling {
                    "mods.vault.toggling"
                } else if local.enabled {
                    "mods.vault.disable"
                } else {
                    "mods.vault.enable"
                },
            )
            .w_full()
            .h(px(36.))
            .icon(crate::theme::icon(if local.enabled { "close" } else { "check" }).size(px(15.)))
            .disabled(self.busy())
            .on_click(cx.listener(move |this, _, _, cx| {
                this.send(
                    ModsCommand::ToggleMod {
                        uid: uid.clone(),
                        enabled: next_enabled,
                    },
                    cx,
                );
            }));
            if local.enabled {
                btn.into_any_element()
            } else {
                btn.primary().into_any_element()
            }
        };

        let preview_box = div()
            .size(px(220.))
            .flex_none()
            .rounded(colors.radius("md"))
            .border_1()
            .border_color(colors.border)
            .bg(colors.sidebar)
            .overflow_hidden()
            .child(preview(
                row.thumbnail_url.as_deref(),
                &local.display_name,
                self.offline,
                px(34.),
                cx,
            ));

        let body_col = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(colors.space(4))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(
                        div()
                            .text_size(px(20.))
                            .font_weight(FontWeight::BOLD)
                            .line_height(relative(1.25))
                            .child(local.display_name.clone()),
                    )
                    .child(div().text_size(px(12.)).text_color(colors.muted).child(
                        if local.author.is_empty() {
                            t("mods.vault.unknownAuthor")
                        } else {
                            t_args("mods.vault.authoredBy", &[("author", &local.author)])
                        },
                    ))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap(px(4.))
                            .child(vault::tag_badge(
                                t(type_key(local.mod_type)),
                                match local.mod_type {
                                    ModType::Ui => vault::TagTone::Neutral,
                                    ModType::Sim => vault::TagTone::Accent,
                                },
                                cx,
                            ))
                            .when(local.enabled, |tags| {
                                tags.child(vault::tag_badge(
                                    t("mods.vault.inUse"),
                                    vault::TagTone::Ok,
                                    cx,
                                ))
                            })
                            .when(update_available, |tags| {
                                tags.child(vault::tag_badge(
                                    t("mods.view.updatesAvailable"),
                                    vault::TagTone::Accent,
                                    cx,
                                ))
                            }),
                    ),
            )
            .child(
                div()
                    .rounded(colors.radius("md"))
                    .overflow_hidden()
                    .child(vault::facts_strip(vec![facts], cx)),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(colors.space(2))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(2.))
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .font_weight(FontWeight(650.))
                                    .text_color(colors.subtle)
                                    .child(t("mods.installed.folder").to_uppercase()),
                            )
                            .child(div().text_size(px(12.)).child(local.folder_name.clone())),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(2.))
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .font_weight(FontWeight(650.))
                                    .text_color(colors.subtle)
                                    .child(t("mods.installed.uid").to_uppercase()),
                            )
                            .child(
                                div()
                                    .text_size(px(12.))
                                    .text_color(colors.muted)
                                    .child(local.uid.clone()),
                            ),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .child(
                        div()
                            .text_size(px(11.))
                            .font_weight(FontWeight(650.))
                            .text_color(colors.subtle)
                            .child(t("mods.vault.description").to_uppercase()),
                    )
                    .child(
                        div()
                            .text_size(px(12.5))
                            .line_height(relative(1.45))
                            .text_color(colors.muted)
                            .child(description),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(colors.space(2))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(2.))
                            .children(view_in_vault)
                            .children(publish_row)
                            .child(open_folder_row)
                            .child(uninstall_row),
                    )
                    .child(primary_footer),
            );

        div()
            .id("installed-mod-detail-scroll")
            .max_h(max_height)
            .overflow_y_scroll()
            .flex()
            .when(stacked, |d| d.flex_col())
            .items_start()
            .gap(colors.space(4))
            .child(preview_box)
            .child(body_col)
    }

    fn install_button(&self, row: &ModRow, short: bool, cx: &mut Context<Self>) -> Option<Button> {
        let record = row.vault.as_ref()?;
        let (label, command) = match row.installed.as_ref() {
            Some(local) if row.has_update() => (
                if short {
                    "mods.vault.update"
                } else {
                    "mods.vault.installUpdate"
                },
                ModsCommand::UpdateMod {
                    uid: record.uid.clone(),
                    folder_name: local.folder_name.clone(),
                    download_url: record.download_url.clone(),
                },
            ),
            None => (
                if short {
                    "mods.vault.install"
                } else {
                    "mods.vault.installMod"
                },
                ModsCommand::InstallMod {
                    uid: record.uid.clone(),
                    download_url: record.download_url.clone(),
                },
            ),
            Some(_) => return None,
        };
        let working = matches!(&self.install_status, ModInstallStatus::Installing { uid: busy, .. } if *busy == record.uid);
        Some(
            vault::button(
                if short {
                    "install-mod-card"
                } else {
                    "install-mod"
                },
                if working { "mods.vault.busy" } else { label },
            )
            .primary()
            .disabled(self.busy() || record.download_url.is_empty())
            .on_click(cx.listener(move |this, _, _, cx| {
                this.start_transfer(command.clone(), cx);
            })),
        )
    }

    fn toggle_button(
        &self,
        id: &'static str,
        local: &InstalledMod,
        height: Pixels,
        cx: &mut Context<Self>,
    ) -> Button {
        let uid = local.uid.clone();
        let enabled = !local.enabled;
        let toggling = matches!(&self.toggle_status, ModToggleStatus::Toggling { uid: busy } if *busy == local.uid);
        let label = t(if toggling {
            "mods.vault.toggling"
        } else if enabled {
            "mods.vault.enable"
        } else {
            "mods.vault.disable"
        });
        crate::controls::button(id)
            .h(height)
            .px(px(10.))
            .label(label.clone())
            .accessibility_label(format!("{label}: {}", local.display_name))
            .disabled(self.busy())
            .on_click(cx.listener(move |this, _, _, cx| {
                this.send(
                    ModsCommand::ToggleMod {
                        uid: uid.clone(),
                        enabled,
                    },
                    cx,
                );
            }))
    }

    fn favorite_icon_button(
        &self,
        id: &'static str,
        uid: &str,
        name: &str,
        size: Pixels,
        cx: &mut Context<Self>,
    ) -> Button {
        let colors = tokens(cx);
        let favorite = self.favorite(uid);
        let uid = uid.to_owned();
        crate::controls::button(id)
            .ghost()
            .w(size)
            .h(size)
            .px_0()
            .rounded(colors.radius("sm"))
            .selected(favorite)
            .tooltip(t(if favorite {
                "mods.vault.removeFavorite"
            } else {
                "mods.vault.addFavorite"
            }))
            .accessibility_label(t_args(
                if favorite {
                    "mods.vault.removeFavoriteAria"
                } else {
                    "mods.vault.addFavoriteAria"
                },
                &[("name", name)],
            ))
            .child(
                crate::theme::star(favorite)
                    .size(px(15.))
                    .text_color(if favorite {
                        colors.accent
                    } else {
                        colors.muted
                    }),
            )
            .on_click(cx.listener(move |this, _, _, cx| this.toggle_favorite(&uid, cx)))
    }

    fn confirm_uninstall(
        &self,
        installed: InstalledMod,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let core = self.core.clone();
        window.open_dialog(cx, move |dialog, _, cx| {
            let colors = tokens(cx).clone();
            let core = core.clone();
            let uid = installed.uid.clone();
            let folder_name = installed.folder_name.clone();
            let body = t_args(
                "mods.vault.confirmUninstallBody",
                &[("name", &installed.display_name)],
            );
            let body = if body == "mods.vault.confirmUninstallBody" {
                installed.display_name.clone()
            } else {
                body
            };
            dialog
                .title(t("mods.vault.confirmUninstall"))
                .width(px(430.))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(colors.space(4))
                        .child(body)
                        .child(
                            div()
                                .flex()
                                .justify_end()
                                .gap(colors.space(2))
                                .child(
                                    vault::button("cancel-mod-removal", "mods.vault.cancel")
                                        .on_click(|_, window, cx| window.close_dialog(cx)),
                                )
                                .child(
                                    vault::button(
                                        "confirm-mod-removal",
                                        "mods.vault.confirmUninstallAction",
                                    )
                                    .danger()
                                    .on_click(
                                        move |_, window, cx| {
                                            let can_remove = core.read(cx).read(|state| {
                                                !matches!(
                                                    state.mods.install_status,
                                                    ModInstallStatus::Installing { .. }
                                                ) && !matches!(
                                                    state.mods.toggle_status,
                                                    ModToggleStatus::Toggling { .. }
                                                ) && state.mods.installed.iter().any(|mod_| {
                                                    mod_.folder_name == folder_name
                                                        && mod_.uid == uid
                                                })
                                            });
                                            if can_remove {
                                                core.read(cx).dispatch(ModsCommand::UninstallMod {
                                                    folder_name: folder_name.clone(),
                                                    uid: uid.clone(),
                                                });
                                            }
                                            window.close_dialog(cx);
                                        },
                                    ),
                                ),
                        ),
                )
        });
    }
}

fn type_key(kind: ModType) -> &'static str {
    match kind {
        ModType::Ui => "mods.vault.uiMod",
        ModType::Sim => "mods.vault.simMod",
    }
}

fn mod_rating(record: &VaultMod, cx: &App) -> Stateful<Div> {
    let colors = tokens(cx);
    let rated = record.reviews > 0;
    let score = rating_text(Some(record.rating_tenths));
    let hint = if rated {
        t_args(
            "mods.vault.ratingTooltip",
            &[("rating", &score), ("reviews", &record.reviews.to_string())],
        )
    } else {
        t("mods.vault.noReviews")
    };
    div()
        .id("mod-card-rating")
        .role(Role::Label)
        .aria_value(hint.clone())
        .tooltip(move |window, cx| {
            gpui_kit::component::tooltip::Tooltip::new(hint.clone()).build(window, cx)
        })
        .flex()
        .flex_none()
        .items_center()
        .gap(px(4.))
        .text_size(px(12.))
        .font_weight(if rated {
            FontWeight(650.)
        } else {
            FontWeight::MEDIUM
        })
        .text_color(if rated { colors.text } else { colors.subtle })
        .child(
            crate::theme::star(rated)
                .size(px(12.))
                .text_color(if rated {
                    colors.color("rating")
                } else {
                    colors.subtle
                }),
        )
        .child(if rated { score } else { "\u{2013}".into() })
        .when(rated, |chip| {
            chip.child(
                div()
                    .text_color(colors.muted)
                    .font_weight(FontWeight::MEDIUM)
                    .child(format!("({})", record.reviews)),
            )
        })
}

fn mod_fact(id: &'static str, value: String, hint: String) -> Stateful<Div> {
    div()
        .id(id)
        .role(Role::Label)
        .aria_value(hint.clone())
        .tooltip(move |window, cx| {
            gpui_kit::component::tooltip::Tooltip::new(hint.clone()).build(window, cx)
        })
        .child(value)
}

fn author_line(author: &str) -> String {
    if author.is_empty() {
        t("mods.vault.unknownAuthor")
    } else {
        t_args("mods.vault.byAuthor", &[("author", author)])
    }
}

fn display_date(value: &str) -> String {
    crate::datetime::short_date_of(value, &t("common.notAvailable"))
}

fn grow(node: Div, cx: &App) -> AnyElement {
    vault::grow(node, cx).into_any_element()
}

fn narrow(node: Div) -> AnyElement {
    node.w(px(126.)).into_any_element()
}

fn text_input(input: &Entity<InputState>, key: &str, cx: &App) -> Input {
    Input::new(input)
        .small()
        .min_h(px(34.))
        .bg(tokens(cx).bg)
        .text_size(px(13.))
        .aria_label(t(key))
}

fn rating_fields(min: &Entity<InputState>, max: &Entity<InputState>, cx: &App) -> Div {
    vault::field(
        "mods.view.reviewScore",
        div()
            .flex()
            .gap(tokens(cx).space(2))
            .child(
                div()
                    .w(px(120.))
                    .child(text_input(min, "lobby.host.minRating", cx)),
            )
            .child(
                div()
                    .w(px(120.))
                    .child(text_input(max, "lobby.host.maxRating", cx)),
            ),
        cx,
    )
}

fn more(id: &'static str, expanded: bool, count: usize) -> Button {
    let label = if expanded {
        t("designSystem.searchPanel.fewer")
    } else if count != 0 {
        t_args(
            "designSystem.searchPanel.moreCount",
            &[("count", &count.to_string())],
        )
    } else {
        t("designSystem.searchPanel.more")
    };
    crate::controls::button(id)
        .h(px(34.))
        .icon(crate::theme::icon("filter").size(px(15.)))
        .label(label)
        .aria_expanded(expanded)
}

fn choice<T: Copy + PartialEq + 'static>(
    id: &'static str,
    selected: T,
    options: &'static [(T, &'static str)],
    cx: &mut Context<ModsView>,
    select: impl Fn(&mut ModsView, T, &mut Window, &mut Context<ModsView>) + 'static,
) -> impl IntoElement {
    let owner = cx.weak_entity();
    let select = Rc::new(select);
    let key = options
        .iter()
        .find(|(value, _)| *value == selected)
        .unwrap_or(&options[0])
        .1;
    vault::field_select(id, t(key), cx).accessible_menu(move |menu, _, _| {
        options.iter().fold(menu, |menu, &(value, label)| {
            let owner = owner.clone();
            let select = select.clone();
            menu.item(
                PopupMenuItem::new(t(label))
                    .checked(value == selected)
                    .on_click(move |_, window, cx| {
                        let _ = owner.update(cx, |this, cx| select(this, value, window, cx));
                    }),
            )
        })
    })
}

fn status_text(id: &'static str, message: String, error: bool, cx: &App) -> Stateful<Div> {
    let palette = tokens(cx);
    div()
        .id(id)
        .role(if error { Role::Alert } else { Role::Status })
        .aria_label(message.clone())
        .text_color(if error { palette.error } else { palette.muted })
        .child(message)
}

fn preview(
    url: Option<&str>,
    name: &str,
    offline: bool,
    placeholder_size: Pixels,
    cx: &App,
) -> impl IntoElement {
    let colors = tokens(cx);
    let subtle = colors.subtle;
    let fallback = move || {
        div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .child(
                crate::theme::icon("mods")
                    .size(placeholder_size)
                    .text_color(subtle),
            )
            .into_any_element()
    };
    let art = (!offline).then_some(url).flatten().map(str::to_owned);
    div()
        .id("mod-preview")
        .role(Role::Image)
        .aria_label(t_args("mods.vault.preview", &[("name", name)]))
        .size_full()
        .overflow_hidden()
        .child(match art {
            Some(url) => crate::http::pictures::img(url)
                .size_full()
                .object_fit(ObjectFit::Contain)
                .with_loading(fallback)
                .with_fallback(fallback)
                .into_any_element(),
            None => fallback(),
        })
}
