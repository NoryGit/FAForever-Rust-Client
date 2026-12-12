//! The library: the whole catalogue, with its kind as tabs, topics and modes
//! as chips, the narrow filters folded away, and the result as shelves per
//! mode (`TrainingLibrary.tsx`, `libraryGroups.ts`). The filtering itself is
//! the domain's `filter_resources`.

use crate::menu::AccessibleMenu;
use std::collections::HashSet;

use crate::checkbox::CheckboxText;
use faf_domain::state::training::{filter_resources, TrainingLevel};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::Input;
use gpui_kit::component::menu::PopupMenuItem;
use gpui_kit::component::{Selectable, Sizable};

use super::model::{self, Collection, LibrarySort};
use super::*;
use crate::theme::Tokens;

/// The catalogue indices a query keeps, in catalogue order.
fn found(
    resources: &[TrainingResource],
    query: &TrainingQuery,
    profile: &faf_domain::state::training::TrainingProfile,
) -> Vec<usize> {
    let kept: HashSet<*const TrainingResource> = filter_resources(resources, query, profile)
        .into_iter()
        .map(|entry| entry as *const TrainingResource)
        .collect();
    resources
        .iter()
        .enumerate()
        .filter(|(_, entry)| kept.contains(&(*entry as *const TrainingResource)))
        .map(|(index, _)| index)
        .collect()
}

impl TrainingView {
    pub(super) fn library(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let _ = window;
        let colors = tokens(cx).clone();
        let resources = &self.training.resources;
        let profile = &self.training.profile;
        let query = self.effective_query(cx);
        let shown = found(resources, &query, profile);
        let across_kinds = found(
            resources,
            &TrainingQuery {
                kind: None,
                ..query.clone()
            },
            profile,
        );
        let narrowed_beyond_kind = !TrainingQuery {
            kind: None,
            ..query.clone()
        }
        .is_empty();
        let whole_library = query.kind.is_none();
        let creators: Vec<usize> = if whole_library || query.kind == Some(TrainingKind::Community) {
            shown
                .iter()
                .copied()
                .filter(|&index| resources[index].kind == TrainingKind::Community)
                .collect()
        } else {
            Vec::new()
        };
        let material: Vec<usize> = shown
            .iter()
            .copied()
            .filter(|&index| resources[index].kind != TrainingKind::Community)
            .collect();
        let fold = !narrowed_beyond_kind;
        let collections: Vec<Collection> =
            model::collections_of(resources, &material, profile, self.sort, whole_library)
                .into_iter()
                .map(|mut collection| {
                    if fold {
                        collection.entries =
                            model::fold_series(resources, &collection.entries, &self.series);
                    }
                    collection
                })
                .collect();

        let body = if shown.is_empty() {
            let text = if !resources.is_empty() {
                t("training.library.noMatches")
            } else if self.loading() {
                t("training.loading")
            } else {
                t("training.library.emptyCatalogue")
            };
            let mut line = ui::state_line("training-library-state", text, &colors);
            if !resources.is_empty() && narrowed_beyond_kind {
                line = line.child(
                    ui::button("training-library-clear", t("training.filter.clear"))
                        .icon(ui::glyph("close"))
                        .on_click(
                            cx.listener(|this, _, window, cx| this.clear_filters(window, cx)),
                        ),
                );
            }
            if resources.is_empty() && !self.loading() {
                line = line.child(
                    ui::button("training-library-retry", t("training.tryAgain"))
                        .icon(ui::glyph("refresh"))
                        .on_click(
                            cx.listener(|this, _, _, cx| this.send(TrainingCommand::Load, cx)),
                        ),
                );
            }
            line.into_any_element()
        } else {
            let mut shelves: Vec<AnyElement> = collections
                .iter()
                .enumerate()
                .map(|(index, collection)| {
                    let next = collections.get(index + 1);
                    let ends_chapter = !collection.remainder
                        && next.is_none_or(|n| !n.key.eq_ignore_ascii_case(&collection.key));
                    let last = if ends_chapter && !narrowed_beyond_kind {
                        let more = model::channels_for_mode(resources, &collection.key);
                        if more.is_empty() {
                            None
                        } else {
                            let mode = collection.key.clone();
                            let channel_entries: Vec<TrainingResource> =
                                more.iter().map(|&i| resources[i].clone()).collect();
                            let press = self.action(cx, move |_, window, cx| {
                                open_channels_dialog(
                                    mode.clone(),
                                    channel_entries.clone(),
                                    window,
                                    cx,
                                );
                            });
                            Some(
                                self.channels_card(&collection.key, &more, &colors, press)
                                    .into_any_element(),
                            )
                        }
                    } else {
                        None
                    };
                    self.shelf(
                        collection,
                        query.kind,
                        fold,
                        !narrowed_beyond_kind,
                        last,
                        &colors,
                        cx,
                    )
                    .into_any_element()
                })
                .collect();
            if !creators.is_empty() {
                shelves.push(
                    div()
                        .flex()
                        .flex_col()
                        .gap(colors.space(2))
                        .child(shelf_head(
                            t("training.library.creators"),
                            div().child(creators.len().to_string()).into_any_element(),
                            &colors,
                        ))
                        .child(div().flex().flex_wrap().gap(colors.space(2)).children(
                            creators.iter().map(|&index| {
                                self.creator_tile("library", &resources[index], &colors)
                            }),
                        ))
                        .into_any_element(),
                );
            }
            div()
                .flex()
                .flex_col()
                .gap(colors.space(4))
                .children(shelves)
                .into_any_element()
        };

        let tally = t_args(
            "training.library.count",
            &[
                ("count", &shown.len().to_string()),
                ("total", &resources.len().to_string()),
            ],
        );
        div()
            .flex()
            .flex_col()
            .gap(colors.space(3))
            .child(self.library_head(&query, &colors, cx))
            .child(
                div()
                    .flex()
                    .items_end()
                    .gap(colors.space(3))
                    .border_b_1()
                    .border_color(colors.border)
                    .child(self.kind_tabs(&query, &across_kinds, &colors, cx))
                    .when(window.viewport_size().width > px(900.), |row| {
                        row.child(
                            div()
                                .pb(px(8.))
                                .text_size(px(12.))
                                .text_color(colors.muted)
                                .child(tally),
                        )
                    }),
            )
            .child(self.facets(&query, &colors, cx))
            .when(self.refining, |library| {
                library.child(self.narrow_filters(&query, &colors, cx))
            })
            .child(self.narrowed(&query, narrowed_beyond_kind, &colors, cx))
            .child(
                div()
                    .id("training-library-results")
                    .role(Role::TabPanel)
                    .aria_label(match query.kind {
                        Some(kind) => t(&model::kind_plural_key(kind)),
                        None => t("training.library.allKinds"),
                    })
                    .child(body),
            )
    }

    fn clear_filters(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let kind = self.training.query.kind;
        self.set_query(
            TrainingQuery {
                kind,
                ..Default::default()
            },
            window,
            cx,
        );
    }

    /// A press that sends the effective query changed by `change`.
    fn narrow(
        &self,
        cx: &Context<Self>,
        change: impl Fn(&mut TrainingQuery) + 'static,
    ) -> ui::Press {
        self.action(cx, move |this, window, cx| {
            let mut query = this.effective_query(cx);
            change(&mut query);
            this.set_query(query, window, cx);
        })
    }

    fn library_head(
        &self,
        query: &TrainingQuery,
        colors: &Tokens,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let sort = self.sort;
        let view = cx.weak_entity();
        let sort_menu = ui::button("training-sort", t(sort.key()))
            .dropdown_caret(true)
            .font_weight(FontWeight::NORMAL)
            .tooltip(t("training.library.sort"))
            .accessible_menu(move |menu, _, _| {
                LibrarySort::ALL.iter().fold(menu, |menu, &option| {
                    let view = view.clone();
                    menu.item(
                        PopupMenuItem::new(t(option.key()))
                            .checked(option == sort)
                            .on_click(move |_, _, cx| {
                                let _ = view.update(cx, |this, cx| {
                                    this.sort = option;
                                    cx.notify();
                                });
                            }),
                    )
                })
            });
        let narrowed = narrowed_count(query);
        let filters_label = if narrowed > 0 {
            format!("{} ({narrowed})", t("training.filter.more"))
        } else {
            t("training.filter.more")
        };
        ui::section_head(t("training.library.title"), colors).child(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(colors.space(2))
                .child(
                    div().w(px(260.)).child(
                        Input::new(&self.search)
                            .small()
                            .min_h(px(32.))
                            .text_size(crate::text_scale::body())
                            .prefix(ui::icon("search", 15.))
                            .cleanable(true)
                            .aria_label(t("training.filter.search")),
                    ),
                )
                .child(sort_menu)
                .child(
                    ui::button("training-refine", filters_label)
                        .selected(self.refining)
                        .aria_expanded(self.refining)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.refining = !this.refining;
                            cx.notify();
                        })),
                ),
        )
    }

    fn kind_tabs(
        &self,
        query: &TrainingQuery,
        across_kinds: &[usize],
        colors: &Tokens,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let resources = &self.training.resources;
        let tabs: Vec<(Option<TrainingKind>, String, usize)> =
            std::iter::once((None, t("training.library.allKinds"), across_kinds.len()))
                .chain(TrainingKind::ALL.iter().map(|&kind| {
                    let count = across_kinds
                        .iter()
                        .filter(|&&index| resources[index].kind == kind)
                        .count();
                    (Some(kind), t(&model::kind_plural_key(kind)), count)
                }))
                .collect();
        let kinds: Vec<Option<TrainingKind>> = tabs.iter().map(|(kind, _, _)| *kind).collect();
        div()
            .id("training-kinds")
            .role(Role::TabList)
            .aria_label(t("training.filter.kind"))
            .flex()
            // The web `.section-tabs` gap between tabs.
            .gap(px(4.))
            .flex_wrap()
            .flex_1()
            .min_w_0()
            .children(
                tabs.into_iter()
                    .enumerate()
                    .map(|(index, (kind, label, count))| {
                        let active = query.kind == kind;
                        let focus = self.kind_focus[index].clone().tab_stop(active);
                        let focus_all = self.kind_focus.clone();
                        let kinds = kinds.clone();
                        let press = self.narrow(cx, move |query| query.kind = kind);
                        let (click, a11y) = (press.clone(), press);
                        div()
                            .id(("training-kind", index))
                            .role(Role::Tab)
                            .aria_label(format!("{label} ({count})"))
                            .aria_selected(active)
                            .track_focus(&focus)
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .px(px(14.))
                            .h(px(42.))
                            .mb(px(-1.))
                            .font_weight(FontWeight(550.))
                            .border_b_2()
                            .border_color(if active {
                                colors.text
                            } else {
                                colors.text.opacity(0.)
                            })
                            .text_color(if active { colors.text } else { colors.muted })
                            .hover(|style| style.text_color(colors.text))
                            .focus_visible(|style| style.bg(colors.surface_hover))
                            .cursor_pointer()
                            .on_click(move |_, window, cx| click(window, cx))
                            .on_a11y_action(AccessibleAction::Click, move |_, window, cx| {
                                a11y(window, cx)
                            })
                            .on_key_down(cx.listener(
                                move |this, event: &KeyDownEvent, window, cx| {
                                    let Some(next) =
                                        crate::tab_keys::tab_key_target(event, index, kinds.len())
                                    else {
                                        return;
                                    };
                                    focus_all[next].focus(window, cx);
                                    let mut query = this.effective_query(cx);
                                    query.kind = kinds[next];
                                    this.set_query(query, window, cx);
                                    cx.stop_propagation();
                                },
                            ))
                            .child(label)
                            .child(
                                div()
                                    .min_w(px(20.))
                                    .h(px(18.))
                                    .px(px(5.))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .bg(colors.surface_raised)
                                    .rounded(colors.radius("sm") - px(2.))
                                    .text_size(px(11.))
                                    .font_weight(FontWeight::NORMAL)
                                    .text_color(colors.muted)
                                    .child(count.to_string()),
                            )
                    }),
            )
    }

    /// Open or close one shelf's full list.
    fn toggle_shelf(&mut self, key: &str, cx: &mut Context<Self>) {
        if !self.open_shelves.remove(key) {
            self.open_shelves.insert(key.to_string());
        }
        cx.notify();
    }

    fn would_find(&self, query: &TrainingQuery) -> bool {
        !filter_resources(&self.training.resources, query, &self.training.profile).is_empty()
    }

    fn facets(
        &self,
        query: &TrainingQuery,
        colors: &Tokens,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let topics = TrainingTopic::ALL
            .iter()
            .enumerate()
            .map(|(index, &topic)| {
                let active = query.topic == Some(topic);
                let empty = !self.would_find(&TrainingQuery {
                    topic: Some(topic),
                    ..query.clone()
                });
                ui::chip(
                    ("training-topic", index),
                    t(&model::topic_key(topic)),
                    active,
                    empty,
                    colors,
                    self.narrow(cx, move |query| {
                        query.topic = if active { None } else { Some(topic) }
                    }),
                )
            })
            .collect();
        let modes = model::mode_options(&self.training.resources);
        let active_mode = query.game_mode.trim().to_string();
        let mode_chips =
            |scope: &'static str, modes: Vec<String>, this: &Self, cx: &mut Context<Self>| {
                modes
                    .into_iter()
                    .enumerate()
                    .map(|(index, mode)| {
                        let active = mode.eq_ignore_ascii_case(&active_mode);
                        let empty = !this.would_find(&TrainingQuery {
                            game_mode: mode.clone(),
                            ..query.clone()
                        });
                        let value = mode.clone();
                        ui::chip(
                            SharedString::from(format!("training-{scope}-{index}")),
                            mode,
                            active,
                            empty,
                            colors,
                            this.narrow(cx, move |query| {
                                query.game_mode = if active { String::new() } else { value.clone() }
                            }),
                        )
                    })
                    .collect::<Vec<_>>()
            };
        let (queues, custom): (Vec<String>, Vec<String>) = modes
            .into_iter()
            .partition(|mode| model::is_queue_mode(mode));
        let queue_chips = mode_chips("mode", queues, self, cx);
        let custom_chips = mode_chips("custom", custom, self, cx);
        let mut rows = vec![
            ui::chip_row(t("training.filter.topic"), colors, topics),
            ui::chip_row(t("training.filter.mode"), colors, queue_chips),
        ];
        if !custom_chips.is_empty() {
            rows.push(ui::chip_row(
                t("training.filter.customGames"),
                colors,
                custom_chips,
            ));
        }
        // The web `training-facets`: one bordered panel, a hairline between
        // its rows.
        div()
            .flex()
            .flex_col()
            .px(colors.space(4))
            .py(px(2.))
            .bg(colors.surface.opacity(0.72))
            .border_1()
            .border_color(colors.border)
            .rounded(colors.radius("lg"))
            .children(rows.into_iter().enumerate().map(|(index, row)| {
                row.py(px(10.)).when(index > 0, |row| {
                    row.border_t_1().border_color(colors.border)
                })
            }))
    }

    fn narrow_filters(
        &self,
        query: &TrainingQuery,
        colors: &Tokens,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let levels = TrainingLevel::ALL
            .iter()
            .enumerate()
            .map(|(index, &level)| {
                let active = query.level == Some(level);
                ui::chip(
                    ("training-level", index),
                    t(model::level_key(level)),
                    active,
                    false,
                    colors,
                    self.narrow(cx, move |query| {
                        query.level = if active { None } else { Some(level) }
                    }),
                )
            })
            .collect();
        let my_rating = query.my_rating_only;
        div()
            .id("training-narrow-filters")
            .flex()
            .flex_col()
            .gap(colors.space(3))
            .p(colors.space(3))
            .bg(colors.surface)
            .border_1()
            .border_color(colors.border)
            .rounded(colors.radius("md"))
            .child(ui::chip_row(t("training.filter.level"), colors, levels))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(colors.space(3))
                    .child(
                        div()
                            .w(px(112.))
                            .text_size(px(12.))
                            .text_color(colors.muted)
                            .child(t("training.filter.map")),
                    )
                    .child(
                        div().w(px(240.)).child(
                            Input::new(&self.map_filter)
                                .small()
                                .min_h(px(32.))
                                .text_size(crate::text_scale::body())
                                .cleanable(true)
                                .aria_label(t("training.filter.map")),
                        ),
                    )
                    // Only offered when a rating is known: a switch that did
                    // nothing would be worse than an absent one.
                    .when(self.training.profile.rating.is_some(), |line| {
                        line.child(
                            div()
                                .id("training-my-rating")
                                .tooltip(|window, cx| {
                                    gpui_kit::component::tooltip::Tooltip::new(t(
                                        "training.filter.myRatingHint",
                                    ))
                                    .build(window, cx)
                                })
                                .child(
                                    Checkbox::new("training-my-rating-box")
                                        .text_label(cx, t("training.filter.myRating"))
                                        .checked(my_rating)
                                        .on_click(cx.listener(|this, value: &bool, window, cx| {
                                            let mut query = this.effective_query(cx);
                                            query.my_rating_only = *value;
                                            this.set_query(query, window, cx);
                                        })),
                                ),
                        )
                    }),
            )
    }

    fn narrowed(
        &self,
        query: &TrainingQuery,
        narrowed_beyond_kind: bool,
        colors: &Tokens,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let mut chips: Vec<(&'static str, String, ui::Press)> = Vec::new();
        if let Some(level) = query.level {
            chips.push((
                "level",
                t(model::level_key(level)),
                self.narrow(cx, |query| query.level = None),
            ));
        }
        if let Some(topic) = query.topic {
            chips.push((
                "topic",
                t(&model::topic_key(topic)),
                self.narrow(cx, |query| query.topic = None),
            ));
        }
        if !query.game_mode.is_empty() {
            chips.push((
                "mode",
                query.game_mode.clone(),
                self.narrow(cx, |query| query.game_mode.clear()),
            ));
        }
        if !query.map.trim().is_empty() {
            chips.push((
                "map",
                query.map.trim().to_string(),
                self.narrow(cx, |query| query.map.clear()),
            ));
        }
        if query.my_rating_only {
            chips.push((
                "rating",
                t("training.filter.myRating"),
                self.narrow(cx, |query| query.my_rating_only = false),
            ));
        }
        if chips.is_empty() {
            return div();
        }
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(colors.space(2))
            .child(
                div()
                    .text_size(px(12.))
                    .text_color(colors.muted)
                    .child(t("training.filter.narrowedBy")),
            )
            .children(chips.into_iter().map(|(key, label, press)| {
                ui::pressable(
                    SharedString::from(format!("training-narrowed-{key}")),
                    format!("{label}, {}", t("training.filter.clear")),
                    colors,
                    press,
                )
                .flex()
                .items_center()
                .gap(px(6.))
                .px(px(10.))
                .py(px(3.))
                .rounded(colors.radius("pill"))
                .border_color(colors.border)
                .bg(colors.surface_raised)
                .text_size(px(12.))
                .child(label)
                .child(ui::icon("close", 11.))
            }))
            .when(narrowed_beyond_kind, |row| {
                row.child(
                    ui::button("training-clear-filters", t("training.filter.clear"))
                        .h(px(28.))
                        .on_click(
                            cx.listener(|this, _, window, cx| this.clear_filters(window, cx)),
                        ),
                )
            })
    }

    #[allow(clippy::too_many_arguments)]
    fn shelf(
        &self,
        collection: &Collection,
        tab: Option<TrainingKind>,
        fold: bool,
        clip: bool,
        last: Option<AnyElement>,
        colors: &Tokens,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let key = collection.shelf_key(tab);
        let open = self.open_shelves.contains(&key);
        let row = self.columns_hint;
        let limit = if last.is_some() {
            row.saturating_sub(1).max(1)
        } else {
            row
        };
        let hidden = if clip && !open {
            collection.entries.len().saturating_sub(limit)
        } else {
            0
        };
        let shown: &[usize] = if hidden == 0 {
            &collection.entries
        } else {
            &collection.entries[..limit]
        };
        let name = match (collection.kind, collection.remainder) {
            (None, true) => t("training.library.noMode"),
            (None, false) => collection.key.clone(),
            (Some(kind), true) => t(&model::kind_plural_key(kind)),
            (Some(kind), false) => format!(
                "{} \u{00b7} {}",
                collection.key,
                t(&model::kind_plural_key(kind))
            ),
        };
        let total = collection.entries.len().to_string();
        let end: AnyElement = if clip && (hidden > 0 || open) {
            let label = if open {
                t("training.library.showFewer")
            } else {
                t_args("training.library.showAll", &[("count", &total)])
            };
            let key = key.clone();
            div()
                .id(SharedString::from(format!("training-shelf-{key}")))
                .role(Role::Button)
                .aria_label(label.clone())
                .tab_index(0)
                .text_size(px(11.))
                .text_color(colors.muted)
                .underline()
                .cursor_pointer()
                .hover(|link| link.text_color(colors.text))
                .focus_visible(|link| link.text_color(colors.text))
                .child(label)
                .on_click(cx.listener({
                    let key = key.clone();
                    move |this, _, _, cx| this.toggle_shelf(&key, cx)
                }))
                .on_key_down(cx.listener({
                    let key = key.clone();
                    move |this, event: &KeyDownEvent, _, cx| {
                        if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                            this.toggle_shelf(&key, cx);
                            cx.stop_propagation();
                        }
                    }
                }))
                .on_a11y_action(AccessibleAction::Click, {
                    let view = cx.weak_entity();
                    move |_, _, cx| {
                        let _ = view.update(cx, |this, cx| this.toggle_shelf(&key, cx));
                    }
                })
                .into_any_element()
        } else {
            div()
                .text_size(px(12.))
                .text_color(colors.muted)
                .child(total)
                .into_any_element()
        };
        let resources = &self.training.resources;
        let mut cards: Vec<AnyElement> = shown
            .iter()
            .map(|&index| {
                let resource = &resources[index];
                let series = fold.then(|| self.series.of(&resource.id)).flatten();
                self.card(&key, resource, None, series, colors)
                    .into_any_element()
            })
            .collect();
        if let Some(last) = last {
            cards.push(last);
        }
        div()
            .flex()
            .flex_col()
            .gap(colors.space(2))
            .child(shelf_head(name, end, colors))
            .child(Self::grid(row, cards, colors))
    }
}

pub(super) fn open_channels_dialog(
    mode: String,
    channels: Vec<TrainingResource>,
    window: &mut Window,
    cx: &mut App,
) {
    let title = t_args("training.library.channels.dialogTitle", &[("mode", &mode)]);
    let lead = t_args("training.library.channels.dialogLead", &[("mode", &mode)]);
    window.open_dialog(cx, move |dialog, window, cx| {
        let colors = tokens(cx).clone();
        let tiles = channels.iter().map(|channel| {
            let entry = channel.clone();
            cards::creator_tile_with_action(
                "channels-dialog",
                channel,
                &colors,
                Rc::new(move |_, cx| TrainingView::open_resource(&entry, cx)),
            )
        });
        dialog
            .title(title.clone())
            .width(px(f32::from(window.viewport_size().width).min(640.) - 40.))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(colors.space(4))
                    .child(
                        div()
                            .text_size(px(13.))
                            .text_color(colors.muted)
                            .child(lead.clone()),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap(colors.space(2))
                            .children(tiles),
                    ),
            )
    });
}

fn shelf_head(name: String, end: AnyElement, colors: &Tokens) -> Div {
    div()
        .flex()
        .items_center()
        .justify_between()
        .gap(colors.space(3))
        .pb(px(4.))
        .border_b_1()
        .border_color(colors.border)
        .child(
            div()
                .text_size(px(13.))
                .font_weight(FontWeight::SEMIBOLD)
                .child(name),
        )
        .child(end)
}

fn narrowed_count(query: &TrainingQuery) -> usize {
    [
        query.level.is_some(),
        query.topic.is_some(),
        !query.game_mode.is_empty(),
        !query.map.trim().is_empty(),
        query.my_rating_only,
    ]
    .into_iter()
    .filter(|on| *on)
    .count()
}
