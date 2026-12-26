use crate::controls::Button;
use faf_domain::state::{ReviewKind, ReviewTarget, UploadKind};
use gpui_kit::component::button::ButtonVariants;
use gpui_kit::component::WindowExt;
use gpui_kit::prelude::*;

use super::filters::{kilometres, known, rating_text};
use super::*;

const SUMMARY_OFFSET: Pixels = px(40.);

impl Render for MapsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let source = vault::source_row(
            SECTIONS.into_iter().map(|(section, label)| {
                let tab = vault::source_button(
                    SharedString::from(format!("map-section-{label}")),
                    label,
                    self.section == section,
                    cx,
                )
                .icon(
                    crate::theme::icon(if section == MapsSection::Vault {
                        "globe"
                    } else {
                        "folder"
                    })
                    .size(px(15.)),
                )
                .on_click(cx.listener(move |this, _, _, cx| this.pick_section(section, cx)));
                vault::source_tab(tab, self.section == section, cx)
            }),
            cx,
        )
        .id("map-sections")
        .role(Role::Group)
        .aria_label(crate::i18n::label("maps.view.mapLibraryViews"));
        let upload = vault::upload_from_disk_button(&self.core, UploadKind::Map, cx);
        let source = source.child(div().flex_1()).child(upload);
        let search = self.filter_panel(cx);
        let body = self.results_area(window, cx);
        vault::page(
            source,
            search,
            body,
            self.online() && Self::wide(window) && !self.results.is_empty(),
            &self.page_scroll,
            vault::uniform_at_top(&self.scroll),
            cx,
        )
    }
}

impl MapsView {
    fn results_area(&mut self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = tokens(cx).clone();
        let online = self.online();
        let wide = Self::wide(window);
        let viewport_w = f32::from(window.viewport_size().width);
        let state = if !online {
            (&self.installed_status, "maps.view.scanFailed")
        } else if self.local_results() {
            (&self.catalogue_status, "maps.view.vaultFailed")
        } else {
            (&self.browse_status, "maps.view.searchFailed")
        };
        let load_notice = |status: &MapListStatus, key: &str| match status {
            MapListStatus::Failed { reason } => Some((vault::failure_text(key, reason), true)),
            MapListStatus::Cancelled => Some((t("status.activity.cancelled"), false)),
            _ => None,
        };
        let mut notices = Vec::new();
        if online && !self.local_results() {
            if let Some((message, error)) =
                load_notice(&self.catalogue_status, "maps.view.vaultFailed")
            {
                notices.push(notice(
                    message,
                    error,
                    Some(
                        vault::button("maps-retry-catalogue", "common.retry").on_click(
                            cx.listener(|view, _, _, cx| view.send(MapsCommand::LoadVault, cx)),
                        ),
                    ),
                    cx,
                ));
            }
        }
        let list_status = state.0;
        let failed = matches!(list_status, MapListStatus::Failed { .. });
        if let Some((message, error)) = load_notice(list_status, state.1) {
            let retry = vault::button("maps-retry", "common.retry").on_click(cx.listener(
                |view, _, _, cx| {
                    if !view.online() {
                        view.rescan(cx);
                    } else if view.local_results() {
                        view.send(MapsCommand::LoadVault, cx);
                    } else {
                        view.search(cx);
                    }
                },
            ));
            notices.push(notice(message, error, Some(retry), cx));
        }
        if online && matches!(self.installed_status, MapListStatus::Failed { .. }) {
            notices.push(notice(t("maps.view.detectionUnavailable"), false, None, cx));
        }
        if let MapInstallStatus::Failed { reason } = &self.install {
            notices.push(notice(
                t_args(
                    "maps.vault.operationFailed",
                    &[("reason", &crate::errors::plain_error(reason))],
                ),
                true,
                None,
                cx,
            ));
        }
        if let MapVisibilityStatus::Failed { reason } = &self.visibility {
            notices.push(notice(reason.clone(), true, None, cx));
        }
        if let Some(reason) = &self.open_folder_error {
            notices.push(notice(
                reason.clone(),
                true,
                Some(
                    vault::button("maps-dismiss-folder-error", "common.dismiss").on_click(
                        cx.listener(|view, _, _, cx| {
                            view.open_folder_error = None;
                            cx.notify();
                        }),
                    ),
                ),
                cx,
            ));
        }
        if let Some(line) = self.generator_notice(cx) {
            notices.push(line);
        }
        if online
            && *list_status == MapListStatus::Ready
            && self.results.is_empty()
            && self.total_pages > 1
        {
            let key = if self.unfiltered_count > 0 {
                "maps.view.pageFilteredOut"
            } else {
                "maps.view.pageEmpty"
            };
            let next = self.page.saturating_add(1);
            let action = (self.page < self.total_pages).then(|| {
                vault::button("maps-empty-next", "maps.view.nextPage").on_click(
                    cx.listener(move |view, _, window, cx| view.navigate_page(next, window, cx)),
                )
            });
            notices.push(notice(t(key), false, action, cx));
        }

        let selected = online
            .then(|| {
                self.results
                    .iter()
                    .find(|map| self.selected.as_deref() == Some(map.folder()))
                    .or_else(|| self.results.first())
                    .cloned()
            })
            .flatten();
        let show_side = online && wide && selected.is_some();

        let (columns, card_width, gap) = if online {
            let reserved = if show_side {
                DETAILS_WIDTH + colors.space(4)
            } else {
                px(0.)
            };
            let min_w = if viewport_w <= 700. { 180. } else { 220. };
            let (cols, width) = vault::grid_metrics(window, cx, reserved, min_w, 12.);
            (cols, width, colors.space(3))
        } else if viewport_w <= 700. {
            let (_, width) = vault::grid_metrics(window, cx, px(0.), 300., 8.);
            (1, width, colors.space(2))
        } else {
            let (cols, width) = vault::grid_metrics(window, cx, px(0.), 300., 8.);
            (cols, width, colors.space(2))
        };

        let toolbar = self.results_toolbar(cx);
        let paging = self.pagination(cx);
        let stale =
            online && !self.local_results() && matches!(self.browse_status, MapListStatus::Loading);
        let body = if self.results.is_empty() {
            self.empty_results(cx).into_any_element()
        } else {
            let row_count = self.results.len().div_ceil(columns.max(1));
            let list_id = if online {
                "maps-vault-grid"
            } else {
                "maps-installed-grid"
            };
            div()
                .id("maps-results")
                .role(Role::List)
                .aria_label(crate::i18n::label("nav.tab.maps.label"))
                .min_h_0()
                .flex_1()
                .when(stale, |node| node.opacity(0.5))
                .child(
                    crate::scrollbars::uniform(
                        uniform_list(
                            list_id,
                            row_count,
                            cx.processor(move |view, range: std::ops::Range<usize>, window, cx| {
                                if online
                                    && !view.core.read(cx).read(|state| state.session.offline_auth)
                                {
                                    crate::http::pictures::ahead(
                                        list_id,
                                        range.clone(),
                                        columns,
                                        view.results.len(),
                                        window,
                                        cx,
                                        |index| match view.results.get(index)? {
                                            MapItem::Vault(map) => {
                                                crate::views::play::maps::predicted_url(
                                                    &map.folder_name,
                                                    &map.thumbnail_url,
                                                )
                                            }
                                            MapItem::Installed(_) => None,
                                        },
                                    );
                                }
                                range
                                    .map(|row_ix| {
                                        let start = row_ix * columns;
                                        let end = (start + columns).min(view.results.len());
                                        let items = view.results[start..end].to_vec();
                                        let cards = items.iter().map(|item| {
                                            if online {
                                                view.vault_card(item, card_width, window, cx)
                                            } else {
                                                view.installed_card(item, cx)
                                            }
                                        });
                                        vault::uniform_grid_row(columns, gap, cards)
                                            .into_any_element()
                                    })
                                    .collect()
                            }),
                        )
                        .track_scroll(&self.scroll)
                        .size_full(),
                        Some(&self.scroll),
                    )
                    .with_gutter(),
                )
                .into_any_element()
        };

        let inspector = selected.as_ref().filter(|_| show_side).map(|map| {
            div()
                .w(DETAILS_WIDTH)
                .flex_none()
                .flex()
                .flex_col()
                .min_h_0()
                .pt(SUMMARY_OFFSET)
                .child(self.details(map, false, cx))
        });

        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .gap(colors.space(3))
            .children(notices)
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .gap(colors.space(4))
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .flex()
                            .flex_col()
                            .gap(colors.space(2))
                            .when(!(failed && self.results.is_empty()), |column| {
                                column.child(toolbar)
                            })
                            .child(body)
                            .children(paging),
                    )
                    .children(inspector),
            )
    }

    fn results_toolbar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = tokens(cx).clone();
        let online = self.online();
        let busy = matches!(self.browse_status, MapListStatus::Loading);
        let count_label = self
            .result_total
            .map(|total| t_count("lobby.host.mapCount", total as i64))
            .unwrap_or_else(|| {
                t_args(
                    "maps.view.resultCount",
                    &[("count", &self.results.len().to_string())],
                )
            });
        let preset = self.filters[self.section_index()].preset;
        let show_preset = online || preset != Preset::All;
        let refresh = if online {
            (!self.local_results()).then(|| {
                crate::controls::button("maps-refresh")
                    .ghost()
                    .w(px(32.))
                    .h(px(32.))
                    .px_0()
                    .text_color(colors.muted)
                    .icon(crate::theme::icon("refresh").size(px(15.)))
                    .accessibility_label(crate::i18n::label("maps.view.refresh"))
                    .tooltip(crate::i18n::label("maps.view.refresh"))
                    .disabled(busy)
                    .on_click(cx.listener(|view, _, _, cx| view.search(cx)))
            })
        } else {
            Some(
                crate::controls::button("maps-rescan")
                    .ghost()
                    .w(px(32.))
                    .h(px(32.))
                    .px_0()
                    .text_color(colors.muted)
                    .icon(crate::theme::icon("refresh").size(px(15.)))
                    .accessibility_label(crate::i18n::label("maps.view.rescan"))
                    .tooltip(crate::i18n::label("maps.view.rescan"))
                    .disabled(matches!(self.installed_status, MapListStatus::Loading))
                    .on_click(cx.listener(|view, _, _, cx| view.rescan(cx))),
            )
        };
        let cleanup = (!online).then(|| {
            vault::button("maps-clear-generated", "maps.view.clearGenerated")
                .ghost()
                .text_color(colors.muted)
                .disabled(
                    self.generator.is_busy()
                        || !self.installed.iter().any(|map| {
                            is_generated_map(&map.folder_name)
                                && !self.favorites.contains(&map.folder_name.to_lowercase())
                        }),
                )
                .on_click(cx.listener(|view, _, _, cx| view.send(MapGeneratorCommand::CleanUp, cx)))
        });
        div()
            .flex()
            .items_center()
            .flex_wrap()
            .min_h(px(32.))
            .px(px(2.))
            .gap(colors.space(3))
            .child(
                div()
                    .flex()
                    .items_baseline()
                    .gap(colors.space(2))
                    .child(
                        crate::theme::icon(if online { "maps" } else { "folder" })
                            .size(px(16.))
                            .text_color(colors.muted),
                    )
                    .child(
                        div()
                            .text_size(px(15.))
                            .font_weight(FontWeight::BOLD)
                            .text_color(colors.text)
                            .child(count_label),
                    )
                    .when(show_preset, |row| {
                        row.child(
                            div()
                                .text_size(px(13.))
                                .text_color(colors.muted)
                                .child(t(preset.label())),
                        )
                    }),
            )
            .child(div().flex_1())
            .child(self.sort_control(cx))
            .children(cleanup)
            .children(refresh)
    }

    fn empty_results(&self, cx: &App) -> Div {
        let colors = tokens(cx);
        let (title, hint) = if !self.online() {
            if self.installed_status != MapListStatus::Ready {
                ("", "")
            } else if self.installed.is_empty() {
                ("maps.view.noneInstalled", "maps.view.noneInstalledHint")
            } else {
                (
                    "maps.view.noInstalledMatch",
                    "maps.view.noInstalledMatchHint",
                )
            }
        } else if self.total_pages > 1
            || self.browse_status != MapListStatus::Ready && !self.local_results()
            || self.local_results() && self.catalogue_status != MapListStatus::Ready
        {
            ("", "")
        } else if self.filters[0].preset == Preset::Mine {
            ("maps.view.emptyMine", "maps.view.emptyMineHint")
        } else if self.catalogue_status == MapListStatus::Ready && self.catalogue.is_empty() {
            ("maps.view.emptyVault", "maps.view.emptyVaultHint")
        } else {
            ("maps.view.noMatch", "maps.view.noMatchHint")
        };
        div()
            .flex()
            .flex_col()
            .flex_1()
            .items_center()
            .justify_center()
            .gap(colors.space(2))
            .p(colors.space(4))
            .when(!title.is_empty(), |node| {
                node.bg(colors.surface)
                    .border_1()
                    .border_color(colors.border)
                    .rounded(colors.radius("lg"))
                    .child(
                        crate::theme::icon("maps")
                            .size(px(22.))
                            .text_color(colors.muted),
                    )
                    .child(
                        div()
                            .text_color(colors.text)
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_size(px(14.))
                            .child(t(title)),
                    )
            })
            .when(!hint.is_empty(), |node| {
                node.child(
                    div()
                        .text_color(colors.muted)
                        .text_size(px(13.))
                        .child(t(hint)),
                )
            })
    }

    fn pagination(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let busy = self.online()
            && !self.local_results()
            && matches!(self.browse_status, MapListStatus::Loading);
        vault::pager(
            vault::PagerSpec {
                id: "maps-pagination",
                current_page: self.page,
                total_pages: Some(self.total_pages),
                has_more: false,
                disabled: busy,
                jump: &self.pager_jump,
                aria_label: t("designSystem.pagination.aria"),
            },
            cx.weak_entity(),
            |view, page, window, cx| view.navigate_page(page, window, cx),
            cx,
        )
    }

    fn generator_notice(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if let GeneratorStatus::Failed { reason } = &self.generator {
            if self.dismissed_generator_failure {
                return None;
            }
            let retry = generator::command_of_current_run().map(|command| {
                vault::button("maps-generator-retry", "common.retry").on_click(cx.listener(
                    move |view, _, _, cx| {
                        view.dismissed_generator_failure = false;
                        generator::start_run(&view.core, command.clone(), cx);
                    },
                ))
            });
            let dismiss = vault::button("maps-generator-dismiss", "common.dismiss").on_click(
                cx.listener(|view, _, _, cx| {
                    view.dismissed_generator_failure = true;
                    cx.notify();
                }),
            );
            return Some(generator::failure_notice(
                "maps-generator-failure",
                reason,
                retry,
                Some(dismiss),
            ));
        }
        None
    }

    fn vault_card(
        &mut self,
        item: &MapItem,
        card_width: Pixels,
        _window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let colors = tokens(cx).clone();
        let art = self.image(item, false, cx);
        let map = self.info(item);
        let folder = item.folder().to_owned();
        let installed = self.has_map(&folder);
        let active = self.selected.as_deref().map_or_else(
            || {
                self.results
                    .first()
                    .is_some_and(|first| first.folder() == folder)
            },
            |selected| selected == folder,
        );
        let select = item.clone();
        let keyboard_select = item.clone();
        let reader_select = item.clone();
        let owner = cx.weak_entity();
        let tip = |id: String, label: String| {
            div().id(SharedString::from(id)).tooltip(move |window, cx| {
                gpui_kit::component::tooltip::Tooltip::new(label.clone()).build(window, cx)
            })
        };
        let rating = (map.reviews > 0).then(|| map_rating_chip(&folder, &map, &colors));
        let players = tip(format!("map-players-{folder}"), map.players_title())
            .flex()
            .items_center()
            .gap(px(4.))
            .child(
                crate::theme::icon("users")
                    .size(px(13.))
                    .text_color(colors.muted),
            )
            .child(map.players());
        let dimensions =
            tip(format!("map-size-{folder}"), map.dimensions_title()).child(map.dimensions());
        let hidden = map.hidden.then(|| {
            tip(format!("map-hidden-{folder}"), t("maps.vault.hiddenTitle")).child(
                vault::tag_badge(t("maps.vault.hidden"), vault::TagTone::Danger, cx),
            )
        });

        let (bg, border, hover_bg, hover_border) = match (active, installed) {
            (true, true) => {
                let edge = colors.ok.opacity(0.85);
                let fill = colors.surface.blend(colors.ok.opacity(0.12));
                (fill, edge, fill, edge)
            }
            (true, false) => {
                let edge = crate::theme::color_mix(colors.text, 0.45, colors.border_strong);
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

        // Square map preview (`.map-vault-image-wrap { aspect-ratio: 1 }`).
        let preview_height = card_width.min(px(280.)).max(px(140.));

        div()
            .id(SharedString::from(format!("map-card-{folder}")))
            .flex()
            .flex_col()
            .size_full()
            .min_w_0()
            .role(Role::ListItem)
            .when(active, |card| card.border_2())
            .when(!active, |card| card.border_1())
            .border_color(border)
            .rounded(colors.radius("lg"))
            .bg(bg)
            .hover(move |style| style.bg(hover_bg).border_color(hover_border))
            .overflow_hidden()
            .child(
                div()
                    .id("select-map-card")
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .role(Role::Button)
                    .aria_label(t_args("maps.vault.viewMap", &[("name", item.name())]))
                    .aria_selected(active)
                    .tab_index(0)
                    .cursor_pointer()
                    .focus_visible(|style| style.bg(colors.surface_hover))
                    .on_a11y_action(AccessibleAction::Click, move |_, window, cx| {
                        let _ = owner.update(cx, |view, cx| {
                            view.select(reader_select.clone(), window, cx)
                        });
                    })
                    .on_click(cx.listener(move |view, _, window, cx| {
                        view.select(select.clone(), window, cx)
                    }))
                    .on_key_down(cx.listener(move |view, event: &KeyDownEvent, window, cx| {
                        if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                            cx.stop_propagation();
                            view.select(keyboard_select.clone(), window, cx);
                        }
                    }))
                    .child(
                        div()
                            .relative()
                            .h(preview_height)
                            .w_full()
                            .overflow_hidden()
                            .bg(colors.bg)
                            .border_b_1()
                            .border_color(colors.border)
                            .child(art)
                            .when(map.featured, |node| {
                                node.child(vault::featured_badge(t("maps.vault.featured"), cx))
                            }),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(3.))
                            .px(px(12.))
                            .pt(px(12.))
                            .pb(px(6.))
                            .child(
                                div()
                                    .flex()
                                    .items_start()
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
                                            .child(item.name().to_owned()),
                                    )
                                    .children(map.version.map(|version| {
                                        div()
                                            .flex_none()
                                            .text_size(px(12.))
                                            .text_color(colors.subtle)
                                            .child(t_args(
                                                "common.version",
                                                &[("version", version)],
                                            ))
                                    })),
                            )
                            .child(
                                div()
                                    .truncate()
                                    .text_size(px(12.))
                                    .text_color(colors.muted)
                                    .child(map.author()),
                            ),
                    )
                    .child(
                        div()
                            .mt_auto()
                            .flex()
                            .items_center()
                            .gap(px(10.))
                            .px(px(12.))
                            .pb(px(12.))
                            .text_size(px(12.))
                            .text_color(colors.muted)
                            .children(hidden)
                            .child(players)
                            .child(dimensions)
                            .child(div().flex_1())
                            .children(rating),
                    ),
            )
            .child(
                div()
                    .flex()
                    .min_h(px(42.))
                    .px(px(8.))
                    .py(px(6.))
                    .gap(px(8.))
                    .items_center()
                    .justify_between()
                    .bg(colors.surface.blend(colors.bg.opacity(0.35)))
                    .border_t_1()
                    .border_color(colors.border)
                    .child(self.favorite_card_button(item, cx))
                    .child(self.card_install_action(item, cx)),
            )
            .into_any_element()
    }

    fn installed_card(&mut self, item: &MapItem, cx: &mut Context<Self>) -> AnyElement {
        let colors = tokens(cx).clone();
        let art = self.image(item, false, cx);
        let map = self.info(item);
        let folder = item.folder().to_owned();
        let name = item.name().to_owned();
        let official = official_map(&folder);
        let active_folder = match &self.install {
            MapInstallStatus::Installing { folder_name, .. } => Some(folder_name),
            _ => None,
        };
        let busy = active_folder.is_some_and(|f| f.eq_ignore_ascii_case(&folder));
        let zoom_item = item.clone();
        let view3d_item = item.clone();
        let analysis_item = item.clone();
        let remove_item = item.clone();
        let folder_for_open = folder.clone();
        let rating = (map.reviews > 0).then(|| map_rating_chip(&folder, &map, &colors));

        let meta_line = format!(
            "{} · {}",
            map.dimensions(),
            t_count("maps.view.playerCount", map.players.max(0) as i64)
        );

        div()
            .id(SharedString::from(format!("installed-map-card-{folder}")))
            .role(Role::ListItem)
            .w_full()
            .h(px(76.))
            .min_w_0()
            .p(px(7.))
            .flex()
            .items_center()
            .gap(colors.space(3))
            .bg(colors.surface)
            .border_1()
            .border_color(colors.border)
            .rounded(colors.radius("lg"))
            .hover(|style| {
                style
                    .bg(colors.surface_raised)
                    .border_color(colors.border_strong)
            })
            .child(
                div()
                    .id(SharedString::from(format!("installed-map-thumb-{folder}")))
                    .role(Role::Button)
                    .aria_label(t_args("maps.preview.enlarge", &[("name", &name)]))
                    .size(px(60.))
                    .flex_none()
                    .rounded(colors.radius("md"))
                    .overflow_hidden()
                    .bg(colors.bg)
                    .cursor_pointer()
                    .on_click(cx.listener(move |view, _, window, cx| {
                        view.open_inspector(zoom_item.clone(), true, window, cx)
                    }))
                    .child(art),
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
                            .child(folder.clone()),
                    )
                    .child(
                        div()
                            .truncate()
                            .text_size(px(12.))
                            .text_color(colors.muted)
                            .child(meta_line),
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
                    .child(div().children(rating))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(colors.space(1))
                            .child(
                                vault::square_icon_button(
                                    SharedString::from(format!("installed-map-view3d-{folder}")),
                                    "box",
                                    px(28.),
                                    false,
                                    cx,
                                )
                                .accessibility_label(t_args(
                                    "maps.view3d.openNamed",
                                    &[("name", &name)],
                                ))
                                .tooltip(crate::i18n::label("maps.view3d.open"))
                                .on_click(cx.listener(
                                    move |view, _, window, cx| {
                                        view.show_in_3d(&view3d_item, window, cx)
                                    },
                                )),
                            )
                            .child(
                                vault::square_icon_button(
                                    SharedString::from(format!("installed-map-analyse-{folder}")),
                                    "grid",
                                    px(28.),
                                    false,
                                    cx,
                                )
                                .accessibility_label(t_args(
                                    "maps.analysis.openNamed",
                                    &[("name", &name)],
                                ))
                                .tooltip(crate::i18n::label("maps.analysis.open"))
                                .on_click(cx.listener(
                                    move |view, _, window, cx| {
                                        view.show_analysis(&analysis_item, window, cx)
                                    },
                                )),
                            )
                            .when(!official, |row| {
                                row.child(
                                    vault::square_icon_button(
                                        SharedString::from(format!("installed-map-open-{folder}")),
                                        "folder",
                                        px(28.),
                                        false,
                                        cx,
                                    )
                                    .accessibility_label(t_args(
                                        "common.openFolderNamed",
                                        &[("name", &name)],
                                    ))
                                    .tooltip(crate::i18n::label("common.openFolder"))
                                    .on_click(cx.listener(
                                        move |view, _, _, cx| {
                                            view.open_folder(folder_for_open.clone(), cx)
                                        },
                                    )),
                                )
                                .child(
                                    vault::square_icon_button(
                                        SharedString::from(format!(
                                            "installed-map-remove-{folder}"
                                        )),
                                        "trash",
                                        px(28.),
                                        true,
                                        cx,
                                    )
                                    .disabled(active_folder.is_some())
                                    .accessibility_label(t_args(
                                        "maps.view.uninstallNamed",
                                        &[("name", &name)],
                                    ))
                                    .tooltip(t(if busy {
                                        "maps.view.removing"
                                    } else {
                                        "maps.view.uninstall"
                                    }))
                                    .on_click(cx.listener(
                                        move |view, _, window, cx| {
                                            view.confirm_uninstall(&remove_item, window, cx)
                                        },
                                    )),
                                )
                            }),
                    ),
            )
            .into_any_element()
    }

    fn select(&mut self, item: MapItem, window: &mut Window, cx: &mut Context<Self>) {
        self.selected = Some(item.folder().to_owned());
        if !Self::wide(window) {
            self.open_inspector(item, false, window, cx);
        }
        cx.notify();
    }

    fn image(&mut self, item: &MapItem, large: bool, cx: &mut App) -> AnyElement {
        match item {
            MapItem::Vault(record) => {
                self.previews
                    .image_for_record(&self.core, &self.index, record, large, cx)
            }
            MapItem::Installed(map) => {
                self.previews
                    .image(&self.core, &self.index, &map.folder_name, large, cx)
            }
        }
    }

    fn info<'a>(&'a self, item: &'a MapItem) -> MapInfo<'a> {
        match item {
            MapItem::Vault(map) => MapInfo::new(Some(map), None),
            MapItem::Installed(map) => MapInfo::new(self.index.find(&map.folder_name), Some(map)),
        }
    }

    fn details(
        &mut self,
        item: &MapItem,
        dialog: bool,
        cx: &mut Context<Self>,
    ) -> vault::Inspector {
        let artwork = self.detail_preview(item, cx);
        let colors = tokens(cx).clone();
        let map = self.info(item);
        let folder = item.folder();
        let mine = matches!(item, MapItem::Vault(data) if self.player_id.is_some() && self.player_id == data.author_id);

        let report = if let MapItem::Vault(data) = item {
            let name = data.display_name.clone();
            let details = vec![
                (
                    "maps.vault.reportAuthor",
                    data.author.clone().unwrap_or_default(),
                ),
                ("maps.vault.reportVersion", data.version.clone()),
                ("maps.vault.reportFolder", data.folder_name.clone()),
            ];
            Some(
                // `.map-detail-report`: 24 px, beside the name it reports.
                crate::controls::button("map-detail-report")
                    .ghost()
                    .w(px(24.))
                    .h(px(24.))
                    .mt(px(1.))
                    .px_0()
                    .flex_none()
                    .rounded(colors.radius("sm"))
                    .text_color(colors.muted)
                    .icon(crate::theme::icon("flag").size(px(13.)))
                    .accessibility_label(crate::i18n::label("vault.report.action"))
                    .tooltip(crate::i18n::label("vault.report.action"))
                    .on_click(move |_, window, cx| {
                        vault::report::open(
                            "maps.vault.reportKind",
                            name.clone(),
                            details.clone(),
                            window,
                            cx,
                        );
                    }),
            )
        } else {
            None
        };

        let facts = vec![
            (
                t("maps.vault.dimensions"),
                map.dimensions(),
                map.width <= 0 || map.height <= 0,
            ),
            (t("maps.vault.maxPlayers"), map.players(), map.players <= 0),
            (
                t("maps.vault.reviews"),
                map.rating().unwrap_or_else(|| t("maps.vault.notRated")),
                map.reviews <= 0,
            ),
            (
                t("maps.vault.allTimePlays"),
                map.plays
                    .map(|value| value.to_string())
                    .unwrap_or_else(|| t("common.notAvailable")),
                map.plays.is_none(),
            ),
            (
                t("maps.vault.reportVersion"),
                map.version
                    .map(|version| t_args("common.version", &[("version", version)]))
                    .unwrap_or_else(|| t("common.notAvailable")),
                map.version.is_none(),
            ),
            (
                t("maps.vault.uploaded"),
                map.created
                    .and_then(crate::datetime::parse_instant)
                    .map(crate::datetime::short_date)
                    .unwrap_or_else(|| t("common.notAvailable")),
                map.created.is_none(),
            ),
        ];

        let author = map.created_by();
        // `VaultDescription` with `.map-vault-description`.
        let description = vault::detail_description(
            "map-detail-description",
            t("maps.vault.description"),
            map.description.map(str::to_owned),
            t("maps.vault.noDescription"),
            cx,
        );

        let (actions, primary) = self.detail_buttons(item, map.map_id, mine, cx);
        let badges = div()
            .flex()
            .flex_wrap()
            .gap(px(4.))
            .pt(px(2.))
            .child(vault::tag_badge(
                map.map_type
                    .map(str::to_owned)
                    .unwrap_or_else(|| t("maps.vault.mapType")),
                vault::TagTone::Neutral,
                cx,
            ))
            .children(map.ranked.map(|ranked| {
                vault::tag_badge(
                    t(if ranked {
                        "maps.vault.ranked"
                    } else {
                        "maps.vault.unranked"
                    }),
                    if ranked {
                        vault::TagTone::Ok
                    } else {
                        vault::TagTone::Accent
                    },
                    cx,
                )
            }))
            .when(map.featured, |row| {
                row.child(vault::tag_badge(
                    t("maps.vault.featured"),
                    vault::TagTone::Accent,
                    cx,
                ))
            })
            .when(mine || map.hidden, |row| {
                let in_vault = t("maps.vault.inVault");
                row.child(
                    div()
                        .id(SharedString::from(format!("map-listing-{folder}")))
                        .tooltip(move |window, cx| {
                            gpui_kit::component::tooltip::Tooltip::new(in_vault.clone())
                                .build(window, cx)
                        })
                        .child(vault::tag_badge(
                            t(if map.hidden {
                                "maps.vault.withdrawn"
                            } else {
                                "maps.vault.listed"
                            }),
                            if map.hidden {
                                vault::TagTone::Danger
                            } else {
                                vault::TagTone::Neutral
                            },
                            cx,
                        )),
                )
            });
        vault::Inspector {
            dialog,
            aspect: 1.,
            id: "map-side-detail",
            name: item.name().to_owned(),
            artwork,
            bylines: vec![author],
            report,
            badges,
            facts,
            description,
            actions,
            primary,
        }
    }

    fn detail_preview(&mut self, item: &MapItem, cx: &mut Context<Self>) -> AnyElement {
        let colors = tokens(cx).clone();
        let art = self.image(item, true, cx);
        let zoom = item.clone();
        let key_zoom = zoom.clone();
        let reader_zoom = zoom.clone();
        let owner = cx.weak_entity();
        let artwork = div()
            .id("map-detail-preview-open")
            .group("map-detail-preview")
            .role(Role::Button)
            .aria_label(t_args("maps.preview.enlarge", &[("name", item.name())]))
            .tab_index(0)
            .relative()
            .size_full()
            .flex_none()
            .bg(colors.bg)
            .overflow_hidden()
            .cursor_pointer()
            .focus_visible(|style| style.border_2().border_color(colors.accent))
            .on_click(cx.listener(move |view, _, window, cx| {
                view.open_inspector(zoom.clone(), true, window, cx)
            }))
            .on_key_down(cx.listener(move |view, event: &KeyDownEvent, window, cx| {
                if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                    cx.stop_propagation();
                    view.open_inspector(key_zoom.clone(), true, window, cx);
                }
            }))
            .on_a11y_action(AccessibleAction::Click, move |_, window, cx| {
                let _ = owner.update(cx, |view, cx| {
                    view.open_inspector(reader_zoom.clone(), true, window, cx)
                });
            })
            .child(art)
            .child(
                div()
                    .absolute()
                    .bottom(px(4.))
                    .right(px(4.))
                    .p(px(4.))
                    .rounded(colors.radius("sm"))
                    .bg(colors.bg.opacity(0.8))
                    .text_color(colors.text)
                    .opacity(0.)
                    .group_hover("map-detail-preview", |hint| hint.opacity(1.))
                    .child(crate::theme::icon("search").size(px(14.))),
            )
            .tooltip(|window, cx| {
                gpui_kit::component::tooltip::Tooltip::new(t("maps.vault.openPreview"))
                    .build(window, cx)
            });
        artwork.into_any_element()
    }

    fn detail_buttons(
        &self,
        item: &MapItem,
        map_id: Option<i32>,
        mine: bool,
        cx: &mut Context<Self>,
    ) -> (Vec<Button>, AnyElement) {
        let colors = tokens(cx).clone();
        let folder = item.folder().to_owned();
        let installed = self.has_map(&folder);
        let built_in = installed && official_map(&folder);
        let removable = installed && !built_in;
        // Action list matching `MapDetailPanel` in `MapVaultComponents.tsx`.
        let starred = self.favorites.contains(&folder.to_lowercase());
        let fav_item = item.clone();
        // `.map-detail-favorite`, its star in the accent colour once set.
        let favorite_row = vault::detail_action_frame("map-favorite-detail", cx)
            .text_color(colors.text)
            .accessibility_label(t_args(
                if starred {
                    "maps.vault.removeFavoriteAria"
                } else {
                    "maps.vault.addFavoriteAria"
                },
                &[("name", item.name())],
            ))
            .child(vault::detail_action_content(
                crate::theme::star(starred)
                    .size(px(15.))
                    .flex_none()
                    .text_color(if starred { colors.accent } else { colors.muted }),
                t(if starred {
                    "maps.vault.favorited"
                } else {
                    "maps.vault.favorite"
                }),
                cx,
            ))
            .on_click(cx.listener(move |view, _, _, cx| view.favorite(fav_item.clone(), cx)));

        let reviews = map_id.filter(|id| *id > 0).map(|id| {
            let target = ReviewTarget {
                kind: ReviewKind::Map,
                id,
                name: item.name().to_owned(),
            };
            vault::detail_action(
                "map-detail-reviews",
                "chat",
                t("maps.vault.reviews"),
                false,
                cx,
            )
            .on_click(cx.listener(move |view, _, window, cx| {
                vault::reviews::open(&view.core, target.clone(), window, cx);
            }))
        });

        let replay_name = item.name().to_owned();
        let replays_row = vault::detail_action(
            "map-detail-replays",
            "replays",
            t("maps.vault.replaysOnMap"),
            false,
            cx,
        )
        .on_click(cx.listener(move |view, _, window, cx| {
            if window.has_active_dialog(cx) {
                window.close_dialog(cx);
            }
            view.replay_search(replay_name.clone(), cx);
        }));

        let view3d_item = item.clone();
        let view3d_row =
            vault::detail_action("map-detail-view3d", "box", t("maps.view3d.open"), false, cx)
                .accessibility_label(t_args("maps.view3d.openNamed", &[("name", item.name())]))
                .disabled(!installed)
                .tooltip(t(if installed {
                    "maps.view3d.open"
                } else {
                    "maps.view3d.needsInstall"
                }))
                .on_click(cx.listener(move |view, _, window, cx| {
                    view.show_in_3d(&view3d_item, window, cx);
                }));

        let analysis_item = item.clone();
        let analysis_row = vault::detail_action(
            "map-detail-analysis",
            "grid",
            t("maps.analysis.open"),
            false,
            cx,
        )
        .accessibility_label(t_args("maps.analysis.openNamed", &[("name", item.name())]))
        .disabled(!installed)
        .tooltip(t(if installed {
            "maps.analysis.open"
        } else {
            "maps.analysis.needsInstall"
        }))
        .on_click(
            cx.listener(move |view, _, window, cx| view.show_analysis(&analysis_item, window, cx)),
        );

        let visibility_row = match item {
            MapItem::Vault(data) if mine => Some(self.visibility_button(data, cx)),
            _ => None,
        };

        let open_folder_row = removable.then(|| {
            let folder = folder.clone();
            vault::detail_action(
                "map-detail-open-folder",
                "folder",
                t("common.openFolder"),
                false,
                cx,
            )
            .on_click(cx.listener(move |view, _, _, cx| view.open_folder(folder.clone(), cx)))
        });

        let active_folder = match &self.install {
            MapInstallStatus::Installing { folder_name, .. } => Some(folder_name),
            _ => None,
        };
        let busy = active_folder.is_some_and(|name| name.eq_ignore_ascii_case(&folder));
        let uninstall_row = removable.then(|| {
            let map = item.clone();
            vault::detail_action(
                "map-uninstall-action",
                "trash",
                t("maps.vault.uninstall"),
                true,
                cx,
            )
            .disabled(active_folder.is_some())
            .accessibility_label(t_args("maps.view.uninstallNamed", &[("name", item.name())]))
            .on_click(
                cx.listener(move |view, _, window, cx| view.confirm_uninstall(&map, window, cx)),
            )
        });

        let primary_footer =
            if installed {
                // `.map-detail-actions > .map-detail-state:disabled`: a ghost
                // button with its border, in the ok colour at full opacity.
                crate::controls::button("map-detail-state")
                    .ghost()
                    .w_full()
                    .h(px(32.))
                    .disabled(true)
                    .border_1()
                    .border_color(colors.border)
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_center()
                            .gap(px(7.))
                            .text_size(colors.font_size)
                            .text_color(colors.color("ok-text"))
                            .child(crate::theme::icon("check").size(px(15.)))
                            .child(t(if built_in {
                                "maps.vault.builtIn"
                            } else {
                                "maps.vault.installed"
                            })),
                    )
                    .into_any_element()
            } else if let MapItem::Vault(data) = item {
                let url = data.download_url.clone();
                let folder = folder.clone();
                vault::button(
                    "map-install-action",
                    if busy {
                        "maps.vault.installing"
                    } else {
                        "maps.vault.installMap"
                    },
                )
                .primary()
                .w_full()
                .h(px(32.))
                .icon(crate::theme::icon("download").size(px(15.)))
                .disabled(active_folder.is_some() || url.is_empty())
                .on_click(cx.listener(move |view, _, _, cx| {
                    view.install_map(folder.clone(), url.clone(), cx)
                }))
                .into_any_element()
            } else {
                div().into_any_element()
            };

        let mut actions = Vec::with_capacity(7);
        actions.push(favorite_row);
        actions.extend(reviews);
        actions.push(replays_row);
        actions.push(view3d_row);
        actions.push(analysis_row);
        actions.extend(open_folder_row);
        actions.extend(uninstall_row);
        actions.extend(visibility_row);
        (actions, primary_footer)
    }

    fn favorite_card_button(&self, item: &MapItem, cx: &mut Context<Self>) -> Button {
        let colors = tokens(cx);
        let starred = self.favorites.contains(&item.folder().to_lowercase());
        let title = t_args(
            if starred {
                "maps.vault.removeFavoriteAria"
            } else {
                "maps.vault.addFavoriteAria"
            },
            &[("name", item.name())],
        );
        let item = item.clone();
        crate::controls::button("map-favorite-card")
            .ghost()
            .w(px(28.))
            .h(px(28.))
            .px_0()
            .rounded(colors.radius("sm"))
            .accessibility_label(title)
            .tooltip(t(if starred {
                "maps.vault.removeFavorite"
            } else {
                "maps.vault.addFavorite"
            }))
            .selected(starred)
            .child(
                crate::theme::star(starred)
                    .size(px(15.))
                    .text_color(if starred { colors.accent } else { colors.muted }),
            )
            .on_click(cx.listener(move |view, _, _, cx| view.favorite(item.clone(), cx)))
    }

    fn card_install_action(&self, item: &MapItem, cx: &mut Context<Self>) -> AnyElement {
        let colors = tokens(cx).clone();
        let folder = item.folder().to_owned();
        let active_folder = match &self.install {
            MapInstallStatus::Installing { folder_name, .. } => Some(folder_name),
            _ => None,
        };
        let busy = active_folder.is_some_and(|name| name.eq_ignore_ascii_case(&folder));
        let row = div().flex().items_center().gap(px(6.));
        if official_map(&folder) {
            return row
                .px(px(7.))
                .py(px(3.))
                .text_size(px(12.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(colors.muted)
                .child(crate::i18n::label("maps.vault.builtIn"))
                .into_any_element();
        }
        if self.has_map(&folder) {
            let map = item.clone();
            return row
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(4.))
                        .px(px(7.))
                        .py(px(3.))
                        .text_size(px(12.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(colors.color("ok-text"))
                        .child(crate::theme::icon("check").size(px(13.)))
                        .child(crate::i18n::label("maps.vault.installed")),
                )
                .child(
                    vault::square_icon_button("map-uninstall-action", "trash", px(28.), true, cx)
                        .disabled(active_folder.is_some())
                        .accessibility_label(t_args(
                            "maps.view.uninstallNamed",
                            &[("name", item.name())],
                        ))
                        .tooltip(t(if busy {
                            "maps.view.removing"
                        } else {
                            "maps.view.uninstall"
                        }))
                        .on_click(cx.listener(move |view, _, window, cx| {
                            view.confirm_uninstall(&map, window, cx)
                        })),
                )
                .into_any_element();
        }
        if let MapItem::Vault(data) = item {
            let url = data.download_url.clone();
            let label = if busy {
                "maps.vault.installing"
            } else {
                "maps.vault.install"
            };
            return row
                .child(
                    vault::button("map-install-action", label)
                        .primary()
                        .h(px(28.))
                        .px(px(10.))
                        .disabled(active_folder.is_some() || url.is_empty())
                        .on_click(cx.listener(move |view, _, _, cx| {
                            view.install_map(folder.clone(), url.clone(), cx)
                        })),
                )
                .into_any_element();
        }
        row.into_any_element()
    }

    fn confirm_uninstall(&self, map: &MapItem, window: &mut Window, cx: &mut Context<Self>) {
        let folder_name = map.folder().to_owned();
        let body = t_args("maps.vault.uninstallBody", &[("map", map.name())]);
        self.confirm(
            "maps.vault.uninstallTitle",
            body,
            "maps.vault.uninstallConfirm",
            move || MapsCommand::UninstallMap {
                folder_name: folder_name.clone(),
            },
            window,
            cx,
        );
    }

    fn open_folder(&self, folder: String, cx: &mut Context<Self>) {
        let path = cx
            .background_executor()
            .spawn(async move { faf_app::infra::installed_content_folder("maps", &folder) });
        cx.spawn(async move |view, cx| {
            let result = path.await;
            let _ = view.update(cx, |view, cx| match result {
                Ok(path) => {
                    view.open_folder_error = None;
                    cx.open_with_system(&path);
                    cx.notify();
                }
                Err(reason) => {
                    view.open_folder_error =
                        Some(t_args("maps.vault.operationFailed", &[("reason", &reason)]));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn visibility_button(&self, map: &VaultMap, cx: &mut Context<Self>) -> Button {
        let id = map.version_id;
        let hidden = map.hidden;
        let name = map.display_name.clone();
        let working = self.visibility.working_on() == Some(id);
        let label = t(if working {
            "maps.vault.visibilityWorking"
        } else if hidden {
            "maps.vault.unhide"
        } else {
            "maps.vault.hide"
        });
        vault::detail_action(
            "map-visibility",
            if hidden { "eye" } else { "lock" },
            label,
            !hidden,
            cx,
        )
        .tooltip(t(if hidden {
            "maps.vault.unhideTitle"
        } else {
            "maps.vault.hideTitle"
        }))
        .disabled(self.visibility.working_on().is_some())
        .on_click(cx.listener(move |view, _, window, cx| {
            if hidden {
                view.send(
                    MapsCommand::SetMapVersionHidden {
                        version_id: id,
                        hidden: false,
                    },
                    cx,
                );
            } else {
                let body = format!(
                    "{}\n\n{}",
                    t_args("maps.vault.hideBody", &[("map", &name)]),
                    t("maps.vault.hideWarning")
                );
                view.confirm(
                    "maps.vault.hideTitle",
                    body,
                    "maps.vault.hideConfirm",
                    move || MapsCommand::SetMapVersionHidden {
                        version_id: id,
                        hidden: true,
                    },
                    window,
                    cx,
                );
            }
        }))
    }

    fn confirm(
        &self,
        title: &'static str,
        body: String,
        label: &'static str,
        command: impl Fn() -> MapsCommand + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let core = self.core.clone();
        let command = std::rc::Rc::new(command);
        window.open_dialog(cx, move |dialog, _, cx| {
            let core = core.clone();
            let command = command.clone();
            let colors = tokens(cx);
            dialog.title(t(title)).child(
                div()
                    .flex()
                    .flex_col()
                    .gap(colors.space(3))
                    .child(div().text_size(px(13.)).child(body.clone()))
                    .child(
                        div()
                            .flex()
                            .justify_end()
                            .gap(colors.space(2))
                            .child(
                                vault::button("map-confirm-cancel", "maps.vault.cancel")
                                    .on_click(|_, window, cx| window.close_dialog(cx)),
                            )
                            .child(
                                vault::button("map-confirm-operation", label)
                                    .danger()
                                    .on_click(move |_, window, cx| {
                                        core.read(cx).dispatch(command());
                                        window.close_dialog(cx);
                                    }),
                            ),
                    ),
            )
        });
    }

    fn open_inspector(
        &self,
        item: MapItem,
        preview: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let parent = cx.entity();
        let core = self.core.clone();
        let entity = cx.new(|cx| {
            let subscription = cx.subscribe(&core, |_, _, event: &StateChanged, cx| {
                if [
                    Slice::Maps,
                    Slice::Settings,
                    Slice::MapGenerator,
                    Slice::Install,
                ]
                .into_iter()
                .any(|slice| event.touches(slice))
                {
                    cx.notify();
                }
            });
            let zoom =
                cx.new(|cx| crate::views::map_zoom::ZoomState::new(item.name().to_owned(), cx));
            MapInspector {
                parent,
                item,
                preview,
                copied: false,
                zoom,
                _subscription: subscription,
            }
        });
        window.open_dialog(cx, move |dialog, window, cx| {
            if preview {
                // The web's `MapPreviewDialog`: its own frame and heading.
                let side = crate::views::map_zoom::preview_side(window, true);
                return crate::views::map_zoom::preview_frame(dialog, side, cx)
                    .child(entity.clone());
            }
            // Use the same single, edge-to-edge inspector as the sidebar.
            // Its own heading already names the map.
            let width = vault::detail_dialog_width(window);
            let inspector = entity.clone();
            dialog
                .width(width)
                .p_0()
                .centered()
                .content(move |body, _, _| body.min_h_0().child(inspector.clone()))
        });
    }
}

fn map_rating_chip(
    folder: &str,
    map: &MapInfo<'_>,
    colors: &crate::theme::Tokens,
) -> Stateful<Div> {
    let label = map.rating_title();
    div()
        .id(SharedString::from(format!("map-rating-{folder}")))
        .role(Role::Label)
        .aria_label(label.clone())
        .tooltip(move |window, cx| {
            gpui_kit::component::tooltip::Tooltip::new(label.clone()).build(window, cx)
        })
        .flex()
        .flex_none()
        .items_center()
        .gap(px(4.))
        .text_color(colors.text)
        .text_size(px(12.))
        .font_weight(FontWeight(650.))
        .child(
            crate::theme::star(true)
                .size(px(12.))
                .text_color(colors.color("rating")),
        )
        .child(rating_text(map.rating))
        .child(
            div()
                .text_color(colors.muted)
                .font_weight(FontWeight::MEDIUM)
                .child(format!("({})", map.reviews)),
        )
}

struct MapInspector {
    parent: Entity<MapsView>,
    item: MapItem,
    preview: bool,
    /// Whether the map's name has just been copied from the preview.
    copied: bool,
    /// The pan and zoom of the enlarged preview.
    zoom: Entity<crate::views::map_zoom::ZoomState>,
    _subscription: Subscription,
}

impl Render for MapInspector {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let zoom = self.zoom.clone();
        let copied = self.copied;
        let inspector = cx.entity().downgrade();
        let side = crate::views::map_zoom::preview_side(window, true);
        self.parent.update(cx, |view, cx| {
            let item = view
                .results
                .iter()
                .find(|map| map.folder() == self.item.folder())
                .unwrap_or(&self.item)
                .clone();
            if self.preview {
                zoom.update(cx, |zoom, _| zoom.show(item.name()));
                let record = match &item {
                    MapItem::Vault(record) => Some(&**record),
                    MapItem::Installed(_) => None,
                };
                let copy = crate::views::play::maps::large_preview_copy(
                    &view.core,
                    item.folder(),
                    record,
                    cx,
                );
                let picture = view.image(&item, true, cx);
                let colors = tokens(cx).clone();
                let info = view.info(&item);
                let name = item.name().to_owned();
                let copy_text = name.clone();
                let copy_target = inspector.clone();
                let copy_button = crate::views::map_zoom::copy_name_button(
                    "map-preview-copy-name",
                    copied,
                    false,
                    cx,
                )
                .on_click(move |_, _, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(copy_text.clone()));
                    let _ = copy_target.update(cx, |inspector, cx| {
                        inspector.copied = true;
                        cx.notify();
                    });
                });
                // `size · players · ranked`, the ranked state in its badge.
                let meta = div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(4.))
                    .child(format!(
                        "{} \u{b7} {}",
                        info.dimensions(),
                        t_count("maps.view.playerCount", i64::from(info.players.max(0)))
                    ))
                    .children(info.ranked.map(|ranked| {
                        div()
                            .flex()
                            .items_center()
                            .gap(px(4.))
                            .child("\u{b7}")
                            .child(vault::tag_badge(
                                t(if ranked {
                                    "maps.vault.ranked"
                                } else {
                                    "maps.vault.unranked"
                                }),
                                if ranked {
                                    vault::TagTone::Ok
                                } else {
                                    vault::TagTone::Accent
                                },
                                cx,
                            ))
                    }))
                    .into_any_element();
                let installed = view.has_map(item.folder());
                let analysis_item = item.clone();
                let view3d_item = item.clone();
                div()
                    .flex()
                    .flex_col()
                    .gap(colors.space(2))
                    .w(px(side))
                    .max_w_full()
                    .child(crate::views::map_zoom::preview_header(
                        name,
                        Some(copy_button),
                        Some(meta),
                        cx,
                    ))
                    .child(crate::views::map_zoom::zoomable(
                        &zoom,
                        picture,
                        copy,
                        px(side),
                        cx,
                    ))
                    .when(installed, |column| {
                        // `.map-analysis-entry`: Analyse map, at the right.
                        column.child(
                            div()
                                .flex()
                                .justify_end()
                                .gap(colors.space(2))
                                .pt(colors.space(2))
                                .child(
                                    crate::controls::button("map-preview-view3d")
                                        .ghost()
                                        .icon(crate::theme::icon("box").size(px(15.)))
                                        .label(crate::i18n::label("maps.view3d.open"))
                                        .on_click(cx.listener(move |view, _, window, cx| {
                                            view.show_in_3d(&view3d_item, window, cx);
                                        })),
                                )
                                .child(
                                    crate::controls::button("map-preview-analyse")
                                        .ghost()
                                        .icon(crate::theme::icon("grid").size(px(15.)))
                                        .label(crate::i18n::label("maps.analysis.open"))
                                        .on_click(cx.listener(move |view, _, window, cx| {
                                            window.close_dialog(cx);
                                            view.show_analysis(&analysis_item, window, cx);
                                        })),
                                ),
                        )
                    })
                    .into_any_element()
            } else {
                view.details(&item, true, cx).into_any_element()
            }
        })
    }
}

fn notice(message: String, error: bool, action: Option<Button>, cx: &App) -> AnyElement {
    vault::notice(message, error, action, cx)
}

struct MapInfo<'a> {
    version: Option<&'a str>,
    author: Option<&'a str>,
    description: Option<&'a str>,
    players: i32,
    width: i32,
    height: i32,
    ranked: Option<bool>,
    featured: bool,
    hidden: bool,
    map_type: Option<&'a str>,
    map_id: Option<i32>,
    rating: i32,
    reviews: i32,
    plays: Option<i32>,
    created: Option<&'a str>,
}

impl<'a> MapInfo<'a> {
    fn new(record: Option<&'a VaultMap>, local: Option<&'a InstalledMap>) -> Self {
        let version = local
            .and_then(|map| map.version.as_deref())
            .or_else(|| record.map(|map| map.version.as_str()))
            .filter(|value| !value.is_empty());
        let description = local
            .and_then(|map| map.description.as_deref())
            .filter(|text| !text.is_empty())
            .or_else(|| record.map(|map| map.description.as_str()))
            .map(|text| {
                let text = text.trim();
                if text
                    .get(..5)
                    .is_some_and(|tag| tag.eq_ignore_ascii_case("<LOC "))
                {
                    text.split_once('>')
                        .map_or(text, |(_, description)| description.trim())
                } else {
                    text
                }
            })
            .filter(|text| !text.is_empty());
        Self {
            version,
            description,
            author: record.and_then(|map| map.author.as_deref()),
            players: known(
                local.map_or(0, |map| map.max_players),
                record.map(|map| map.max_players),
            ),
            width: known(
                local.map_or(0, |map| map.width),
                record.map(|map| map.width),
            ),
            height: known(
                local.map_or(0, |map| map.height),
                record.map(|map| map.height),
            ),
            ranked: record.map(|map| map.ranked).or_else(|| {
                local
                    .filter(|map| official_map(&map.folder_name))
                    .map(|_| true)
            }),
            featured: record.is_some_and(|map| map.recommended),
            hidden: record.is_some_and(|map| map.hidden),
            map_type: record
                .map(|map| map.map_type.as_str())
                .filter(|kind| !kind.is_empty()),
            map_id: record.map(|map| map.map_id),
            rating: record.map_or(0, |map| map.rating_tenths),
            reviews: record.map_or(0, |map| map.reviews),
            plays: record.map(|map| map.games_played),
            created: record.map(|map| map.created_at.as_str()),
        }
    }

    fn author(&self) -> String {
        self.author
            .filter(|author| !author.is_empty())
            .map(|author| t_args("maps.vault.byAuthor", &[("author", author)]))
            .unwrap_or_else(|| t("maps.vault.unknownAuthor"))
    }

    fn players(&self) -> String {
        if self.players > 0 {
            self.players.to_string()
        } else {
            t("common.notAvailable")
        }
    }

    fn dimensions(&self) -> String {
        if self.width <= 0 || self.height <= 0 {
            t("common.notAvailable")
        } else if self.width == self.height {
            t_args("common.kilometres", &[("size", &kilometres(self.width))])
        } else {
            t_args(
                "common.kilometresArea",
                &[
                    ("width", &kilometres(self.width)),
                    ("height", &kilometres(self.height)),
                ],
            )
        }
    }

    fn rating(&self) -> Option<String> {
        (self.reviews > 0).then(|| format!("{} ({})", rating_text(self.rating), self.reviews))
    }

    fn rating_title(&self) -> String {
        t_args(
            "maps.vault.ratingTitle",
            &[
                ("score", &rating_text(self.rating)),
                ("reviews", &self.reviews.to_string()),
            ],
        )
    }

    fn players_title(&self) -> String {
        let count = if self.players > 0 {
            self.players.to_string()
        } else {
            t("maps.vault.unknown")
        };
        t_args("maps.vault.maxPlayersTitle", &[("count", &count)])
    }

    fn dimensions_title(&self) -> String {
        t_args(
            "maps.vault.dimensionsTitle",
            &[("size", &self.dimensions())],
        )
    }

    /// The detail panel's byline, `maps.vault.createdBy`.
    fn created_by(&self) -> String {
        self.author
            .filter(|author| !author.is_empty())
            .map(|author| t_args("maps.vault.createdBy", &[("author", author)]))
            .unwrap_or_else(|| t("maps.vault.unknownAuthor"))
    }
}
