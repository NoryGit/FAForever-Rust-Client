use crate::menu::AccessibleMenu;
use std::cmp::Reverse;

use faf_domain::protocol::map_generator::is_generated_map;
use faf_domain::state::lobby::{title_marks_go_adapter, GLOBAL_LEADERBOARD, GO_ADAPTER_TITLE_TAG};
use faf_domain::state::maps::MapInstallStatus;
use gpui_kit::component::popover::Popover;
use gpui_kit::component::tooltip::Tooltip;

use crate::checkbox::Checkbox;
use crate::i18n::t_count;
use crate::views::player_menu::player_name;
use gpui_kit::component::menu::{ContextMenuExt, PopupMenu, PopupMenuItem};

use super::*;

mod hover_card;
mod lineup;
mod social;

pub(super) use hover_card::HoverCards;

use faf_domain::state::settings::{MAX_DETAIL_PX, MIN_DETAIL_PX};

const TILE_HEIGHT: f32 = 120.;
const AUTO_TILE_WIDTH: f32 = 360.;
const MIN_TILE_WIDTH: f32 = 270.;
const TILE_GRID_PADDING: f32 = 24.;
const TILE_GAP: f32 = 12.;
const STACK_AT: f32 = 900.;
const STACKED_BROWSER_HEIGHT: f32 = 520.;

const SORTS: [(CustomGameSort, &str); 6] = [
    (CustomGameSort::Players, "lobby.toolbar.sort.players"),
    (CustomGameSort::Rating, "lobby.toolbar.sort.rating"),
    (CustomGameSort::Map, "lobby.toolbar.sort.map"),
    (CustomGameSort::Host, "lobby.toolbar.sort.host"),
    (CustomGameSort::Age, "lobby.toolbar.sort.age"),
    (CustomGameSort::Title, "lobby.browser.column.game"),
];

pub(super) fn matchmaker_game(game: &Game) -> bool {
    game.game_type.eq_ignore_ascii_case("matchmaker")
        || game.visibility.eq_ignore_ascii_case("matchmaker")
}

pub(super) fn coop_game(game: &Game) -> bool {
    game.game_type.eq_ignore_ascii_case("coop") || game.mod_name.eq_ignore_ascii_case("coop")
}

fn sort_games(indices: &mut [usize], games: &[Game], sort: CustomGameSort, reversed: bool) {
    // All sorts are stable, including reversed sorts with equal keys.
    fn ordered<K: Ord>(indices: &mut [usize], reversed: bool, key: impl Fn(usize) -> K) {
        if reversed {
            indices.sort_by_key(|&i| Reverse(key(i)));
        } else {
            indices.sort_by_key(|&i| key(i));
        }
    }
    let alphabetical = |indices: &mut [usize], field: fn(&Game) -> &str| {
        let key = |&i: &usize| field(&games[i]).to_lowercase();
        if reversed {
            indices.sort_by_cached_key(|i| Reverse(key(i)));
        } else {
            indices.sort_by_cached_key(key);
        }
    };
    match sort {
        CustomGameSort::Players => ordered(indices, !reversed, |i| games[i].players),
        CustomGameSort::Rating => ordered(indices, !reversed, |i| games[i].average_rating),
        CustomGameSort::Age => ordered(indices, !reversed, |i| &games[i].hosted_at),
        CustomGameSort::Map => alphabetical(indices, |g| &g.map),
        CustomGameSort::Host => alphabetical(indices, |g| &g.host),
        CustomGameSort::Title => alphabetical(indices, |g| &g.title),
    }
}

fn sort_is_descending(sort: CustomGameSort, reversed: bool) -> bool {
    let natural_desc = matches!(
        sort,
        CustomGameSort::Players | CustomGameSort::Rating | CustomGameSort::Age
    );
    natural_desc ^ reversed
}

const MY_RATING_SPREAD: i32 = 500;

fn game_has_open_slot(game: &Game) -> bool {
    game.max_players <= 0 || playing_count(game) < game.max_players
}

fn game_matches_rating(game: &Game, own_profile: Option<&PlayerProfile>) -> bool {
    let Some(rating) = own_profile.and_then(|profile| rating_for_game(profile, game)) else {
        return true;
    };
    if game.average_rating != 0 && (game.average_rating - rating).abs() >= MY_RATING_SPREAD {
        return false;
    }
    game.rating_min.is_none_or(|minimum| rating >= minimum)
        && game.rating_max.is_none_or(|maximum| rating <= maximum)
}

fn available_featured_mods(games: &[Game], selected: Option<&str>) -> Vec<(String, String)> {
    let mut mods: Vec<(String, String)> = Vec::new();
    let mut push = |raw: &str| {
        let trimmed = raw.trim();
        if trimmed.is_empty()
            || mods
                .iter()
                .any(|(existing, _)| existing.eq_ignore_ascii_case(trimmed))
        {
            return;
        }
        mods.push((trimmed.to_owned(), featured_mod(trimmed)));
    };
    for game in games {
        push(&game.mod_name);
    }
    if let Some(selected) = selected {
        push(selected);
    }
    mods.sort_by(|(raw_a, label_a), (raw_b, label_b)| {
        let a_faf = raw_a.eq_ignore_ascii_case("faf");
        let b_faf = raw_b.eq_ignore_ascii_case("faf");
        b_faf
            .cmp(&a_faf)
            .then_with(|| label_a.to_lowercase().cmp(&label_b.to_lowercase()))
    });
    mods
}

pub(super) fn playing_count(game: &Game) -> i32 {
    if game.teams.is_empty() {
        return game.players;
    }
    game.teams
        .iter()
        .filter(|(id, _)| !observer_team(id))
        .map(|(_, players)| players.len() as i32)
        .sum()
}

fn observer_team(id: &str) -> bool {
    matches!(id, "-1" | "null")
}

/// A filter switch: element id, label key, current value, and the patch that sets it.
type FilterToggle = (
    &'static str,
    &'static str,
    bool,
    fn(bool) -> CustomGameBrowserPreferencesPatch,
);

impl PlayView {
    fn has_friend(&self, game: &Game) -> bool {
        !self.friends.is_empty()
            && (self.friends.contains(&game.host.to_lowercase())
                || game
                    .teams
                    .values()
                    .flatten()
                    .any(|p| self.friends.contains(&p.to_lowercase())))
    }

    fn has_active_filters(&self, cx: &App) -> bool {
        let prefs = &self.preferences;
        !self.search.read(cx).value().trim().is_empty()
            || self.open_slots_only
            || self.within_rating_only
            || self.friends_only
            || self.featured_mod.is_some()
            || prefs.hide_private
            || prefs.hide_modded
            || prefs.hide_unranked
            || prefs.hide_foes
            || (prefs.apply_filters && !prefs.rules.is_empty())
    }

    fn ranked(&self, game: &Game) -> bool {
        self.maps.find(&game.map).is_none_or(|map| map.ranked)
            && game
                .sim_mods
                .keys()
                .all(|uid| self.mod_ranks.get(&uid.to_ascii_lowercase()) == Some(&true))
    }

    pub(super) fn filter(&mut self, cx: &App) {
        let value = self.search.read(cx).value();
        let query = value.trim().to_lowercase();
        let prefs = &self.preferences;
        self.displayed = self
            .games
            .iter()
            .enumerate()
            .filter_map(|(index, game)| {
                let map = std::cell::LazyCell::new(|| self.maps.display_name(&game.map));
                if !query.is_empty()
                    && ![&*game.title, &game.host, &game.map, *map, &game.mod_name]
                        .into_iter()
                        .any(|value| value.to_lowercase().contains(&query))
                {
                    return None;
                }
                if let Some(wanted_mod) = self.featured_mod.as_deref() {
                    if !game.mod_name.eq_ignore_ascii_case(wanted_mod) {
                        return None;
                    }
                }
                if self.friends_only && !self.has_friend(game) {
                    return None;
                }
                if self.open_slots_only && !game_has_open_slot(game) {
                    return None;
                }
                if self.within_rating_only && !game_matches_rating(game, self.own_profile.as_ref())
                {
                    return None;
                }
                let matches = |rule| filters::matches_rule(game, *map, rule);
                let keep = prefs.allow_rules.iter().any(matches)
                    || !(prefs.hide_private && game.password_protected
                        || prefs.hide_modded && !game.sim_mods.is_empty()
                        || prefs.hide_unranked && !self.ranked(game)
                        || prefs.hide_foes && self.foes.contains(&game.host.to_lowercase())
                        || prefs.apply_filters && prefs.rules.iter().any(matches));
                keep.then_some(index)
            })
            .collect();
        sort_games(
            &mut self.displayed,
            &self.games,
            prefs.sort,
            prefs.sort_reversed,
        );
        self.sync_rows();
    }

    fn sync_rows(&mut self) {
        let columns = if self.layout == CustomGameView::Tiles {
            self.columns
        } else {
            1
        };
        let rows: Vec<Vec<i32>> = self
            .displayed
            .chunks(columns)
            .map(|row| row.iter().map(|&index| self.games[index].id).collect())
            .collect();
        let shared = self.row_ids.len().min(rows.len());
        let mut index = 0;
        while index < shared {
            if self.row_ids[index] == rows[index] {
                index += 1;
                continue;
            }
            let start = index;
            while index < shared && self.row_ids[index] != rows[index] {
                index += 1;
            }
            self.list.splice(start..index, index - start);
        }
        if self.row_ids.len() != rows.len() {
            self.list
                .splice(shared..self.row_ids.len(), rows.len() - shared);
        }
        self.row_ids = rows;
    }

    fn clear_filters(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.search
            .update(cx, |state, cx| state.set_value("", window, cx));
        self.save_search = None;
        self.open_slots_only = false;
        self.within_rating_only = false;
        self.friends_only = false;
        self.featured_mod = None;
        self.persist_search(cx);
        self.filter(cx);
        cx.notify();
        self.patch_browser(
            CustomGameBrowserPreferencesPatch {
                hide_private: Some(false),
                hide_modded: Some(false),
                hide_unranked: Some(false),
                hide_foes: Some(false),
                apply_filters: Some(false),
                ..Default::default()
            },
            cx,
        );
    }

    pub(super) fn sort_by(&self, sort: CustomGameSort, cx: &App) {
        self.patch_browser(
            CustomGameBrowserPreferencesPatch {
                sort: Some(sort),
                sort_reversed: Some(
                    self.preferences.sort == sort && !self.preferences.sort_reversed,
                ),
                ..Default::default()
            },
            cx,
        );
    }

    fn toggle_sort_direction(&self, cx: &App) {
        self.patch_browser(
            CustomGameBrowserPreferencesPatch {
                sort_reversed: Some(!self.preferences.sort_reversed),
                ..Default::default()
            },
            cx,
        );
    }

    fn toolbar(&self, compact: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = tokens(cx).clone();
        let gap = colors.space(2);
        let surface = colors.surface;
        let inner_radius = (colors.radius("md") - px(1.)).max(px(0.));
        let current_sort = self.preferences.sort;
        let descending = sort_is_descending(current_sort, self.preferences.sort_reversed);
        let sort_dir_key = if descending {
            "lobby.toolbar.sortDescending"
        } else {
            "lobby.toolbar.sortAscending"
        };
        let sort_group = div()
            .id("game-sort-group")
            .role(Role::Group)
            .aria_label(crate::i18n::label("lobby.toolbar.sortAria"))
            .flex()
            .flex_none()
            .h(px(34.))
            .overflow_hidden()
            .bg(surface)
            .border_1()
            .border_color(colors.border)
            .rounded(colors.radius("md"))
            .child(
                crate::controls::button("game-sort")
                    .ghost()
                    .h_full()
                    .rounded(px(0.))
                    .rounded_tl(inner_radius)
                    .rounded_bl(inner_radius)
                    .label(t(SORTS
                        .iter()
                        .find(|(sort, _)| *sort == current_sort)
                        .unwrap()
                        .1))
                    .widest(SORTS.iter().map(|(_, key)| t(key)))
                    .px(px(10.))
                    .accessibility_label(crate::i18n::label("lobby.toolbar.sortAria"))
                    .dropdown_caret(true)
                    .font_weight(FontWeight::NORMAL)
                    .accessible_menu({
                        let view = cx.weak_entity();
                        move |menu, _, _| {
                            SORTS.iter().fold(menu, |menu, &(sort, key)| {
                                let view = view.clone();
                                menu.item(
                                    PopupMenuItem::new(t(key))
                                        .checked(current_sort == sort)
                                        .on_click(move |_, _, cx| {
                                            let _ =
                                                view.update(cx, |this, cx| this.sort_by(sort, cx));
                                        }),
                                )
                            })
                        }
                    }),
            )
            .child(
                div()
                    .h_full()
                    .flex()
                    .border_l_1()
                    .border_color(colors.border)
                    .child(
                        crate::controls::button("game-sort-direction")
                            .ghost()
                            .w(px(30.))
                            .h_full()
                            .rounded(px(0.))
                            .rounded_tr(inner_radius)
                            .rounded_br(inner_radius)
                            .icon(
                                crate::theme::icon(if descending {
                                    "chevronDown"
                                } else {
                                    "chevronUp"
                                })
                                .size(px(14.))
                                .text_color(colors.muted),
                            )
                            .accessibility_label(t(sort_dir_key))
                            .tooltip(t(sort_dir_key))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.toggle_sort_direction(cx);
                            })),
                    ),
            );

        let friend_color =
            hex_color(&self.name_colors.friends).unwrap_or_else(|| colors.color("friend"));
        let friend_games = self
            .games
            .iter()
            .filter(|game| self.has_friend(game))
            .count();
        let friends_label = if friend_games > 0 {
            format!("{} ({friend_games})", t("lobby.toolbar.friendsOnly"))
        } else {
            t("lobby.toolbar.friendsOnly")
        };
        let friends_active = self.friends_only;
        let friends_button = crate::controls::button("game-friends-only")
            .h(px(34.))
            .px(px(10.))
            .bg(if friends_active {
                colors.surface_raised.blend(friend_color.opacity(0.14))
            } else {
                surface
            })
            .border_color(if friends_active {
                friend_color
            } else {
                colors.border
            })
            .text_color(if friends_active {
                colors.text
            } else {
                colors.muted
            })
            .font_weight(FontWeight::NORMAL)
            .icon(crate::theme::icon("users").size(px(14.)).text_color(
                if friends_active || friend_games > 0 {
                    friend_color
                } else {
                    colors.muted
                },
            ))
            .label(friends_label)
            .selected(friends_active)
            .tooltip(t("lobby.toolbar.friendsOnlyHint"))
            .on_click(cx.listener(|this, _, _, cx| {
                this.friends_only = !this.friends_only;
                this.filter(cx);
                cx.notify();
            }));

        let open_slots_active = self.open_slots_only;
        let open_slots_button = crate::controls::button("game-open-slots-only")
            .h(px(34.))
            .px(px(10.))
            .bg(if open_slots_active {
                colors.surface_raised.blend(colors.accent.opacity(0.10))
            } else {
                surface
            })
            .border_color(if open_slots_active {
                colors.accent.opacity(0.75)
            } else {
                colors.border
            })
            .text_color(if open_slots_active {
                colors.text
            } else {
                colors.muted
            })
            .font_weight(FontWeight::NORMAL)
            .icon(
                crate::theme::icon("check")
                    .size(px(14.))
                    .text_color(if open_slots_active {
                        colors.accent
                    } else {
                        colors.muted
                    }),
            )
            .label(crate::i18n::label("lobby.toolbar.openSlots"))
            .selected(open_slots_active)
            .tooltip(t("lobby.toolbar.openSlotsHint"))
            .on_click(cx.listener(|this, _, _, cx| {
                this.open_slots_only = !this.open_slots_only;
                this.filter(cx);
                cx.notify();
            }));

        let rating_active = self.within_rating_only;
        let rating_button = crate::controls::button("game-my-rating-only")
            .h(px(34.))
            .px(px(10.))
            .bg(if rating_active {
                colors.surface_raised.blend(colors.accent.opacity(0.10))
            } else {
                surface
            })
            .border_color(if rating_active {
                colors.accent.opacity(0.75)
            } else {
                colors.border
            })
            .text_color(if rating_active {
                colors.text
            } else {
                colors.muted
            })
            .font_weight(FontWeight::NORMAL)
            .icon(
                crate::theme::icon("trophy")
                    .size(px(14.))
                    .text_color(if rating_active {
                        colors.accent
                    } else {
                        colors.muted
                    }),
            )
            .label(crate::i18n::label("lobby.toolbar.myRating"))
            .selected(rating_active)
            .tooltip(t("lobby.toolbar.myRatingHint"))
            .on_click(cx.listener(|this, _, _, cx| {
                this.within_rating_only = !this.within_rating_only;
                this.filter(cx);
                cx.notify();
            }));

        let mods = available_featured_mods(&self.games, self.featured_mod.as_deref());
        let mod_active = self.featured_mod.is_some();
        let mod_label = self
            .featured_mod
            .as_deref()
            .map(featured_mod)
            .unwrap_or_else(|| t("lobby.toolbar.allMods"));
        let selected_mod = self.featured_mod.clone();
        let mod_menu = crate::controls::button("game-mod-filter")
            .h(px(34.))
            .px(px(10.))
            .bg(if mod_active {
                colors.surface_raised
            } else {
                surface
            })
            .border_color(if mod_active {
                colors.border_strong
            } else {
                colors.border
            })
            .text_color(if mod_active {
                colors.text
            } else {
                colors.muted
            })
            .font_weight(FontWeight::NORMAL)
            .icon(
                crate::theme::icon("mods")
                    .size(px(14.))
                    .text_color(if mod_active {
                        colors.text
                    } else {
                        colors.muted
                    }),
            )
            .label(mod_label)
            .accessibility_label(crate::i18n::label("lobby.toolbar.modFilterAria"))
            .dropdown_caret(true)
            .accessible_menu({
                let view = cx.weak_entity();
                move |menu, _, _| {
                    let all = view.clone();
                    let menu = menu.item(
                        PopupMenuItem::new(t("lobby.toolbar.allMods"))
                            .checked(selected_mod.is_none())
                            .on_click(move |_, _, cx| {
                                let _ = all.update(cx, |this, cx| {
                                    this.featured_mod = None;
                                    this.filter(cx);
                                    cx.notify();
                                });
                            }),
                    );
                    mods.iter().fold(menu, |menu, (raw, label)| {
                        let view = view.clone();
                        let value = raw.clone();
                        let checked = selected_mod
                            .as_deref()
                            .is_some_and(|current| current.eq_ignore_ascii_case(raw));
                        menu.item(PopupMenuItem::new(label.clone()).checked(checked).on_click(
                            move |_, _, cx| {
                                let _ = view.update(cx, |this, cx| {
                                    this.featured_mod = Some(value.clone());
                                    this.filter(cx);
                                    cx.notify();
                                });
                            },
                        ))
                    })
                }
            });

        let sticky_count = usize::from(self.preferences.hide_private)
            + usize::from(self.preferences.hide_modded)
            + usize::from(self.preferences.hide_unranked)
            + usize::from(self.preferences.hide_foes)
            + if self.preferences.apply_filters {
                self.preferences.rules.len()
            } else {
                0
            };
        let filter_label = if sticky_count > 0 {
            format!("{} ({sticky_count})", t("lobby.toolbar.filters"))
        } else {
            t("lobby.toolbar.filters")
        };
        let filters_popover = Popover::new("game-filters-popover")
            .anchor(Anchor::TopRight)
            .trigger(
                crate::controls::button("manage-game-filters")
                    .h(px(34.))
                    .px(px(10.))
                    .bg(if sticky_count > 0 {
                        colors.surface_raised
                    } else {
                        surface
                    })
                    .border_color(if sticky_count > 0 {
                        colors.border_strong
                    } else {
                        colors.border
                    })
                    .icon(crate::theme::icon("filter").size(px(14.)).text_color(
                        if sticky_count > 0 {
                            colors.text
                        } else {
                            colors.muted
                        },
                    ))
                    .label(filter_label)
                    .dropdown_caret(true)
                    .font_weight(FontWeight::NORMAL),
            )
            .content({
                let view = cx.weak_entity();
                move |_, _, cx| {
                    let popover = cx.entity();
                    let colors = tokens(cx).clone();
                    let prefs = view
                        .upgrade()
                        .map(|entity| entity.read(cx).preferences.clone())
                        .unwrap_or_default();
                    let toggles: [FilterToggle; 5] = [
                        (
                            "private",
                            "lobby.toolbar.hidePrivate",
                            prefs.hide_private,
                            |value| CustomGameBrowserPreferencesPatch {
                                hide_private: Some(value),
                                ..Default::default()
                            },
                        ),
                        (
                            "mods",
                            "lobby.toolbar.hideModded",
                            prefs.hide_modded,
                            |value| CustomGameBrowserPreferencesPatch {
                                hide_modded: Some(value),
                                ..Default::default()
                            },
                        ),
                        (
                            "unranked",
                            "lobby.toolbar.hideUnranked",
                            prefs.hide_unranked,
                            |value| CustomGameBrowserPreferencesPatch {
                                hide_unranked: Some(value),
                                ..Default::default()
                            },
                        ),
                        ("foes", "lobby.toolbar.hideFoes", prefs.hide_foes, |value| {
                            CustomGameBrowserPreferencesPatch {
                                hide_foes: Some(value),
                                ..Default::default()
                            }
                        }),
                        (
                            "apply",
                            "lobby.toolbar.applyFilters",
                            prefs.apply_filters,
                            |value| CustomGameBrowserPreferencesPatch {
                                apply_filters: Some(value),
                                ..Default::default()
                            },
                        ),
                    ];
                    let rule_count = prefs.rules.len();
                    let manage_label = if rule_count > 0 {
                        format!("{} ({rule_count})", t("lobby.toolbar.manageFilterRules"))
                    } else {
                        t("lobby.toolbar.manageFilterRules")
                    };
                    div()
                        .w(px(236.))
                        .flex()
                        .flex_col()
                        .gap(px(8.))
                        .children(toggles.into_iter().map(|(id, label, checked, change)| {
                            let view = view.clone();
                            div()
                                .id(label)
                                .text_size(px(12.))
                                .text_color(colors.text)
                                .when(id == "apply", |node| {
                                    node.tooltip(|window, cx| {
                                        Tooltip::new(t("lobby.toolbar.applyFiltersHint"))
                                            .build(window, cx)
                                    })
                                })
                                .child(
                                    Checkbox::new(id)
                                        .text_label(cx, t(label))
                                        .checked(checked)
                                        .on_click(move |value: &bool, _, cx| {
                                            let _ = view.update(cx, |this, cx| {
                                                this.patch_browser(change(*value), cx);
                                            });
                                        }),
                                )
                        }))
                        .child(
                            div()
                                .pt(px(8.))
                                .border_t_1()
                                .border_color(colors.border)
                                .child({
                                    let view = view.clone();
                                    let popover = popover.clone();
                                    crate::controls::button("open-filter-rules")
                                        .small()
                                        .w_full()
                                        .label(manage_label)
                                        .on_click(move |_, window, cx| {
                                            popover.update(cx, |popover, cx| {
                                                popover.dismiss(window, cx)
                                            });
                                            let _ = view.update(cx, |this, cx| {
                                                this.open_filters(window, cx);
                                            });
                                        })
                                }),
                        )
                }
            });

        let tiles = self.layout == CustomGameView::Tiles;
        let search = div().min_w_0().child(
            input(&self.search, "lobby.toolbar.searchAria")
                .text_size(px(13.))
                .min_h(px(34.))
                .px(px(10.))
                .gap(px(8.))
                .bg(surface)
                .prefix(
                    crate::theme::icon("search")
                        .size(px(15.))
                        .text_color(colors.muted),
                ),
        );
        let (inline_search, stacked_search) = if compact {
            (None, Some(search.w_full()))
        } else {
            (
                Some(
                    search
                        .flex_grow(10.)
                        .flex_shrink(1.)
                        .flex_basis(px(200.))
                        .min_w(px(160.))
                        .max_w(px(360.)),
                ),
                None,
            )
        };
        let folded = self.detail_away;
        let has_filters = self.has_active_filters(cx);
        let clear_button = has_filters.then(|| {
            crate::controls::button("toolbar-clear-game-filters")
                .ghost()
                .h(px(34.))
                .px(px(8.))
                .text_size(px(12.))
                .text_color(colors.muted)
                .font_weight(FontWeight::NORMAL)
                .icon(
                    crate::theme::icon("close")
                        .size(px(13.))
                        .text_color(colors.muted),
                )
                .label(crate::i18n::label("lobby.browser.clearFilters"))
                .on_click(cx.listener(|this, _, window, cx| {
                    this.clear_filters(window, cx);
                }))
        });
        let details_key = if folded {
            "lobby.browser.showDetails"
        } else {
            "lobby.browser.hideDetails"
        };
        div()
            .w_full()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(gap)
            .child(
                crate::controls::button("host-game")
                    .primary()
                    .h(px(34.))
                    .px(px(12.))
                    .icon(crate::theme::icon("plus").size(px(16.)))
                    .label(crate::i18n::label("lobby.toolbar.hostGame"))
                    .disabled(self.status != LobbyStatus::Connected)
                    .on_click(cx.listener(|this, _, window, cx| this.open_host(None, window, cx))),
            )
            .children(inline_search)
            .children(clear_button)
            .when(!compact, |bar| {
                bar.child(div().flex_grow(1.).flex_shrink(1.).min_w(px(0.)))
            })
            .child(open_slots_button)
            .child(rating_button)
            .child(friends_button)
            .child(mod_menu)
            .child(filters_popover)
            .child(sort_group)
            .child(
                div()
                    .id("game-view-switch")
                    .role(Role::Group)
                    .aria_label(crate::i18n::label("lobby.toolbar.viewAria"))
                    .flex()
                    .h(px(34.))
                    .overflow_hidden()
                    .bg(colors.surface)
                    .border_1()
                    .border_color(colors.border)
                    .rounded(colors.radius("md"))
                    .children(
                        [
                            (CustomGameView::Tiles, "grid", "lobby.toolbar.tileView"),
                            (CustomGameView::List, "list", "lobby.toolbar.listView"),
                        ]
                        .into_iter()
                        .enumerate()
                        .map(|(index, (layout, icon, key))| {
                            let on = tiles == (layout == CustomGameView::Tiles);
                            div()
                                .h_full()
                                .flex()
                                .when(index > 0, |node| {
                                    node.border_l_1().border_color(colors.border)
                                })
                                .child(
                                    crate::controls::button(key)
                                        .ghost()
                                        .w(px(34.))
                                        .h_full()
                                        .rounded(px(0.))
                                        .when(index == 0, |button| {
                                            button.rounded_tl(inner_radius).rounded_bl(inner_radius)
                                        })
                                        .when(index == 1, |button| {
                                            button.rounded_tr(inner_radius).rounded_br(inner_radius)
                                        })
                                        .icon(crate::theme::icon(icon).size(px(15.)).text_color(
                                            if on { colors.text } else { colors.subtle },
                                        ))
                                        .when(on, |button| button.bg(colors.surface_raised))
                                        .accessibility_label(t(key))
                                        .tooltip(t(key))
                                        .selected(on)
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.patch(
                                                BrowsingPreferencesPatch {
                                                    custom_games_view: Some(layout),
                                                    ..Default::default()
                                                },
                                                cx,
                                            );
                                        })),
                                )
                        }),
                    ),
            )
            .child(
                crate::controls::button("game-details-toggle")
                    .w(px(34.))
                    .h(px(34.))
                    .icon(
                        crate::theme::icon("panelRight")
                            .size(px(15.))
                            .text_color(if folded { colors.subtle } else { colors.text }),
                    )
                    .when(!folded, |button| button.bg(colors.surface_raised))
                    .accessibility_label(t(details_key))
                    .tooltip(t(details_key))
                    .selected(!folded)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.empty_detail_kept = folded;
                        this.detail_reveal = None;
                        // A panel that only stepped aside is not saved as
                        // folded: it comes back by itself.
                        if !folded || this.preferences.detail_hidden {
                            this.patch_browser(
                                CustomGameBrowserPreferencesPatch {
                                    detail_hidden: Some(!folded),
                                    ..Default::default()
                                },
                                cx,
                            );
                        }
                        cx.notify();
                    })),
            )
            .children(stacked_search)
    }

    fn save_detail_width(&mut self, width: u32, cx: &mut Context<Self>) {
        self.detail_drag = None;
        self.detail_drag_width = None;
        self.preferences.detail_width = width;
        self.patch_browser(
            CustomGameBrowserPreferencesPatch {
                detail_width: Some(width),
                ..Default::default()
            },
            cx,
        );
        cx.notify();
    }

    fn finish_detail_drag(&mut self, cx: &mut Context<Self>) {
        self.detail_drag = None;
        if let Some(width) = self.detail_drag_width.take() {
            self.save_detail_width(width, cx);
        }
    }

    pub(super) fn browser(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let colors = tokens(cx).clone();
        let width = f32::from(window.viewport_size().width);
        let stacked = width <= STACK_AT;
        let rail = crate::shell::rail_width(window, cx);
        let max_detail = (width - rail - f32::from(colors.space(3)) * 3. - 360.)
            .clamp(MIN_DETAIL_PX as f32, MAX_DETAIL_PX as f32);
        let detail_width = match self
            .detail_drag_width
            .unwrap_or(self.preferences.detail_width)
        {
            0 => 270.,
            stored => stored as f32,
        }
        .min(max_detail);
        let gives_way = self.detail_reveal.is_some()
            || (!stacked
                && !self.empty_detail_kept
                && self.layout == CustomGameView::List
                && self.detail_drag.is_none()
                && !matches!(self.join, JoinState::Failed { .. })
                && self
                    .selected
                    .is_none_or(|id| !self.displayed.iter().any(|&ix| self.games[ix].id == id))
                && self.columns_squeezed(
                    width - rail - f32::from(colors.space(3)) * 3. - detail_width,
                ));
        let details = !self.preferences.detail_hidden && !gives_way;
        self.detail_away = !details;
        let side_by_side = details && !stacked;
        let gutters = f32::from(colors.space(3)) * if side_by_side { 3. } else { 2. };
        let estimated_width = width - rail - gutters - if side_by_side { detail_width } else { 0. };
        let browser_width = if self.list_width > 0. {
            self.list_width
        } else {
            estimated_width
        };
        let measure = cx.weak_entity();
        let columns = tile_columns(browser_width, self.preferred_columns, stacked);
        if columns != self.columns {
            self.columns = columns;
            self.sync_rows();
        }
        let selected = self.selected.and_then(|id| {
            self.displayed
                .iter()
                .map(|&index| &self.games[index])
                .find(|game| game.id == id)
                .cloned()
        });
        let total = self.counts[0].to_string();
        let shown = self.displayed.len().to_string();
        let show_tiles = self.layout == CustomGameView::Tiles
            && self.status == LobbyStatus::Connected
            && !self.displayed.is_empty();
        let body = if self.status != LobbyStatus::Connected || self.displayed.is_empty() {
            self.browser_empty(cx).into_any_element()
        } else {
            let is_list = self.layout == CustomGameView::List;
            let contents = div()
                .flex()
                .flex_col()
                .flex_1()
                .min_h_0()
                .min_w_0()
                .when(is_list, |node| node.child(self.list_header(cx)))
                .child(crate::scrollbars::variable(
                    self.list.clone(),
                    list(self.list.clone(), cx.processor(Self::browser_row))
                        .flex_1()
                        .min_h_0()
                        .w_full(),
                ));
            if is_list {
                self.column_table(contents, cx).into_any_element()
            } else {
                contents.into_any_element()
            }
        };
        let hint = if self.layout == CustomGameView::List {
            "lobby.browser.listHint"
        } else {
            "lobby.browser.tileHint"
        };
        div()
            .flex()
            .flex_1()
            .min_h_0()
            .flex_col()
            .gap(px(12.))
            .child(self.toolbar(stacked, cx))
            .children(self.hover_card(window, cx))
            .child(crate::scrollbars::panel(
                div()
                    .id("game-browser-split")
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .when(stacked, |split| {
                        split.flex_col().gap(colors.space(3)).overflow_y_scroll()
                    })
                    .on_mouse_move(cx.listener(move |this, event: &MouseMoveEvent, _, cx| {
                        if let Some((origin, start)) = this.detail_drag {
                            if event.pressed_button == Some(MouseButton::Left) {
                                this.detail_drag_width = Some(detail_width_after(
                                    start,
                                    f32::from(event.position.x - origin),
                                    max_detail,
                                ));
                                cx.notify();
                            } else {
                                this.finish_detail_drag(cx);
                            }
                        }
                    }))
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(|this, _, _, cx| this.finish_detail_drag(cx)),
                    )
                    .on_mouse_up_out(
                        MouseButton::Left,
                        cx.listener(|this, _, _, cx| this.finish_detail_drag(cx)),
                    )
                    .child(
                        div()
                            .id("game-browser")
                            .role(Role::List)
                            .aria_label(crate::i18n::label("lobby.mode.custom"))
                            .on_hover(cx.listener(|this, hovered: &bool, window, cx| {
                                if !*hovered {
                                    this.leave_games(window, cx);
                                }
                            }))
                            // The rows move away under a card that stays put.
                            .on_scroll(cx.listener(|this, _, _, cx| {
                                this.dismiss_hover_card(cx);
                            }))
                            .relative()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .min_h_0()
                            .when(stacked, |panel| {
                                panel.flex_none().h(px(STACKED_BROWSER_HEIGHT))
                            })
                            .overflow_hidden()
                            .bg(colors.surface)
                            .border_1()
                            .border_color(colors.border)
                            .rounded(colors.radius("lg"))
                            .child(
                                canvas(
                                    move |bounds, window, cx| {
                                        let width = f32::from(bounds.size.width);
                                        // Tile rows have 12 px of padding on either side.
                                        let grid = crate::views::settings::TileGridMeasurement::new(
                                            width - TILE_GRID_PADDING,
                                            tile_columns(width, u8::MAX, stacked) as u8,
                                        );
                                        let remember_grid = show_tiles && grid.changed(cx);
                                        let list_width_changed =
                                            measure.upgrade().is_some_and(|view| {
                                                (view.read(cx).list_width - width).abs() >= 1.
                                            });
                                        if remember_grid || list_width_changed {
                                            let measure = measure.clone();
                                            window.on_next_frame(move |_, cx| {
                                                let _ = measure.update(cx, |view, cx| {
                                                    if list_width_changed {
                                                        view.list_width = width;
                                                        cx.notify();
                                                    }
                                                });
                                                if remember_grid {
                                                    grid.remember(cx);
                                                }
                                            });
                                        }
                                    },
                                    |_, _, _, _| {},
                                )
                                .absolute()
                                .size_full(),
                            )
                            .child(body)
                            .child(
                                div()
                                    .flex_none()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap(colors.space(3))
                                    .min_h(px(34.))
                                    .px(px(14.))
                                    .py(px(8.))
                                    .border_t_1()
                                    .border_color(colors.border)
                                    .text_size(px(11.))
                                    .text_color(colors.subtle)
                                    .child(t_args(
                                        "lobby.browser.footerCount",
                                        &[("shown", &shown), ("total", &total)],
                                    ))
                                    .child(t(hint)),
                            ),
                    )
                    .when(details && self.status == LobbyStatus::Connected, |node| {
                        node.when(!stacked, |node| {
                            node.child(
                                split_handle(
                                    "game-detail-divider",
                                    "lobby.browser.resizeDetails",
                                    detail_width,
                                    cx,
                                )
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                                        if event.click_count == 2 {
                                            this.save_detail_width(0, cx);
                                        } else {
                                            this.detail_drag =
                                                Some((event.position.x, detail_width));
                                        }
                                    }),
                                )
                                .on_key_down(cx.listener(
                                    move |this, event: &KeyDownEvent, _, cx| {
                                        let key = event.keystroke.key.as_str();
                                        if key == "home" {
                                            this.save_detail_width(0, cx);
                                        } else if let Some(delta) = split_nudge(key) {
                                            this.save_detail_width(
                                                detail_width_after(detail_width, delta, max_detail),
                                                cx,
                                            );
                                        } else {
                                            return;
                                        }
                                        cx.stop_propagation();
                                    },
                                )),
                            )
                        })
                        .child(self.details_panel(
                            selected.as_ref(),
                            detail_width,
                            stacked,
                            cx,
                        ))
                    }),
                None,
            ))
    }

    fn details_panel(
        &mut self,
        selected: Option<&Game>,
        width: f32,
        stacked: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let colors = tokens(cx).clone();
        div()
            .id("game-detail-panel")
            .flex_none()
            .when(stacked, |panel| {
                panel.w_full().min_h(px(STACKED_BROWSER_HEIGHT))
            })
            .when(!stacked, |panel| panel.w(px(width)).min_h_0())
            .flex()
            .flex_col()
            .overflow_hidden()
            .bg(colors.surface)
            .border_1()
            .border_color(colors.border)
            .rounded(colors.radius("lg"))
            .when_else(
                selected.is_none(),
                |panel| {
                    panel
                        .items_center()
                        .justify_center()
                        .gap(px(20.))
                        .text_size(crate::text_scale::body())
                        .text_color(colors.muted)
                        .child(crate::theme::icon("play").size(px(24.)))
                        .child(
                            div()
                                .px(colors.space(3))
                                .text_center()
                                .child(crate::i18n::label("lobby.details.selectGame")),
                        )
                },
                |panel| {
                    panel.children(selected.map(|game| self.game_details(game, width, stacked, cx)))
                },
            )
    }

    fn browser_empty(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = tokens(cx);
        let (title, hint, action) = match self.status {
            LobbyStatus::Disconnected => (
                "lobby.browser.disconnected",
                Some("lobby.browser.disconnectedHint"),
                Some(
                    button("play-reconnect", "status.reconnect")
                        .primary()
                        .on_click(
                            cx.listener(|this, _, _, cx| this.send(LobbyCommand::Connect, cx)),
                        ),
                ),
            ),
            LobbyStatus::Connecting => ("lobby.browser.connecting", None, None),
            LobbyStatus::Connected if self.games.is_empty() => (
                "lobby.browser.noGames",
                Some("lobby.browser.noGamesHint"),
                None,
            ),
            LobbyStatus::Connected => (
                "lobby.browser.noMatch",
                Some("lobby.browser.noMatchHint"),
                Some(
                    button("clear-game-filters", "lobby.browser.clearFilters").on_click(
                        cx.listener(|this, _, window, cx| this.clear_filters(window, cx)),
                    ),
                ),
            ),
        };
        div()
            .id("game-browser-empty")
            .role(Role::Status)
            .aria_label(t(title))
            .flex()
            .flex_1()
            .items_center()
            .justify_center()
            .flex_col()
            .gap(colors.space(2))
            .child(
                div()
                    .text_size(px(16.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(t(title)),
            )
            .children(hint.map(|hint| div().text_color(colors.muted).child(t(hint))))
            .children(action)
    }

    fn browser_row(
        &mut self,
        index: usize,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let colors = tokens(cx).clone();
        let tiles = self.layout == CustomGameView::Tiles;
        let slots = if tiles { self.columns } else { 1 };
        let start = index * slots;
        let end = (start + slots).min(self.displayed.len());
        let Some(row) = self.displayed.get(start..end) else {
            return div().into_any_element();
        };
        let games: Vec<_> = row.iter().map(|&row| self.games[row].clone()).collect();
        let last = end == self.displayed.len();
        div()
            .w_full()
            .flex()
            .when(tiles, |row| {
                row.gap(colors.space(3))
                    .px(colors.space(3))
                    .pt(colors.space(3))
                    .when(last, |row| row.pb(colors.space(3)))
            })
            .children(games.iter().map(|game| self.game_item(game, tiles, cx)))
            .children((games.len()..slots).map(|_| div().flex_1()))
            .into_any_element()
    }

    fn game_item(&mut self, game: &Game, tile: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = tokens(cx).clone();
        let id = game.id;
        let active = self.selected == Some(id);
        let map = self.maps.display_name(&game.map).to_string();
        let taken = playing_count(game);
        let title = shown_title(&game.title);
        let age = age_label(game);
        let host_color = self.name_color(&game.host, cx);
        let has_friend = self.has_friend(game);
        let private = |inset: f32| {
            game.password_protected.then(|| {
                div()
                    .id("private-game-badge")
                    .absolute()
                    .top(px(inset))
                    .left(px(inset))
                    .size(px(22.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .bg(colors.bg.opacity(0.82))
                    .border_1()
                    .border_color(colors.border)
                    .rounded(colors.radius("sm"))
                    .text_color(colors.text)
                    .role(Role::Image)
                    .aria_label(crate::i18n::label("lobby.browser.privateGame"))
                    .tooltip(|window, cx| {
                        Tooltip::new(t("lobby.browser.privateGame")).build(window, cx)
                    })
                    .child(crate::theme::icon("lock").size(px(14.)))
            })
        };
        let view = cx.weak_entity();
        let tags_view = view.clone();
        let menu_view = view.clone();
        let menu_title = title.clone();
        // `.game-context-menu`: the game's name over joining it and its map.
        let menu = move |menu: PopupMenu, _: &mut Window, cx: &mut Context<PopupMenu>| {
            // The lineup steps aside while the menu is open (`hideGlobalLineup`).
            let popup = cx.entity();
            let _ = menu_view.update(cx, |this, cx| {
                this.game_menu = Some(cx.subscribe(&popup, |this, _, _: &DismissEvent, cx| {
                    this.game_menu = None;
                    cx.notify();
                }));
                this.dismiss_hover_card(cx);
                cx.notify();
            });
            let (join, map) = (menu_view.clone(), menu_view.clone());
            menu.min_w(px(190.))
                .max_w(px(280.))
                .label(menu_title.clone())
                .item(PopupMenuItem::new(t("lobby.browser.joinGame")).on_click(
                    move |_, window, cx| {
                        let _ = join.update(cx, |this, cx| this.request_join(id, window, cx));
                    },
                ))
                .item(PopupMenuItem::new(t("lobby.browser.previewMap")).on_click(
                    move |_, window, cx| {
                        let _ = map.update(cx, |this, cx| this.open_preview(id, window, cx));
                    },
                ))
        };
        let button = div()
            .id(("custom-game", id as usize))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, _, _, cx| this.select_game(id, cx)),
            )
            .on_hover(cx.listener(move |this, hovered: &bool, window, cx| {
                this.hover_game(id, *hovered, window, cx);
            }))
            .role(Role::ListItem)
            .aria_selected(active)
            .aria_label(t_args(
                "lobby.browser.tileAria",
                &[("title", &title), ("host", &game.host)],
            ))
            .tab_index(0)
            .relative()
            .flex_1()
            .min_w_0()
            .overflow_hidden()
            .cursor_pointer()
            .on_a11y_action(AccessibleAction::Click, move |_, _, cx| {
                let _ = view.update(cx, |this, cx| {
                    this.select_game(id, cx);
                });
            })
            .on_click(cx.listener(move |this, click: &ClickEvent, window, cx| {
                this.select_game(id, cx);
                if click.click_count() == 2 {
                    this.request_join(id, window, cx);
                }
            }))
            .on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                match event.keystroke.key.as_str() {
                    "enter" => this.request_join(id, window, cx),
                    "space" => this.select_game(id, cx),
                    _ => return,
                }
                cx.stop_propagation();
            }));
        if tile {
            let picture_backdrop = colors.color("picture-backdrop");
            let art = self.art.image(&self.core, &self.maps, &game.map, false, cx);
            // The friend colour chat uses, as the web's `--color-friend`
            // follows that setting.
            let friend =
                hex_color(&self.name_colors.friends).unwrap_or_else(|| colors.color("friend"));
            let (rest_bg, rest_border) = if has_friend {
                (colors.surface.blend(friend.opacity(0.07)), friend)
            } else {
                (colors.surface, colors.border_strong)
            };
            let hover_border = if has_friend {
                friend
            } else {
                crate::theme::color_mix(colors.text, 0.25, colors.border_strong)
            };
            let (bg, border) = if active {
                (
                    if has_friend {
                        colors.surface_raised.blend(friend.opacity(0.11))
                    } else {
                        colors.surface_raised
                    },
                    if has_friend {
                        colors.accent
                    } else {
                        crate::theme::color_mix(colors.text, 0.5, colors.border_strong)
                    },
                )
            } else {
                (rest_bg, rest_border)
            };
            let hover_bg = if has_friend {
                colors.surface_hover.blend(friend.opacity(0.11))
            } else {
                colors.surface_hover
            };
            // The tile's own width decides the dots' rows, as the web tile's
            // container queries do.
            let columns = self.columns.max(1) as f32;
            let tile_width =
                (self.list_width - TILE_GRID_PADDING - (columns - 1.) * TILE_GAP) / columns;
            let badges = self.badges(game);
            let labels: Vec<String> = badges
                .iter()
                .map(|badge| badge.label.to_uppercase())
                .collect();
            let has_tags = !labels.is_empty();
            // The tag line beside the 120 px map column, inside the 12 px
            // padding and the borders: as many tags as fit, as `FittingChips`.
            let tile_tags = fitting_badges(&labels, tile_width - 120. - 1. - 24. - 2., cx);
            let rating = if game.average_rating == 0 {
                t("common.notAvailable")
            } else {
                t_args(
                    "lobby.browser.tileRating",
                    &[("rating", &game.average_rating.to_string())],
                )
            };
            button
                .flex()
                .h(px(TILE_HEIGHT))
                .bg(bg)
                .border_1()
                .border_color(border)
                .rounded(colors.radius("lg"))
                .when(!active, |tile| {
                    tile.hover(move |style| style.bg(hover_bg).border_color(hover_border))
                })
                .focus_visible(move |style| style.bg(hover_bg).border_color(hover_border))
                .child({
                    let view = cx.weak_entity();
                    div()
                        .id("tile-map")
                        .role(Role::Button)
                        .aria_label(t_args("lobby.browser.tileMapAria", &[("map", &map)]))
                        .aria_selected(active)
                        .on_a11y_action(AccessibleAction::Click, move |_, _, cx| {
                            let _ = view.update(cx, |this, cx| this.select_game(id, cx));
                        })
                        .relative()
                        .w(px(120.))
                        .h_full()
                        .flex_none()
                        .overflow_hidden()
                        .border_r_1()
                        .border_color(colors.border)
                        .child(art)
                        .child(
                            div()
                                .absolute()
                                .left_0()
                                .right_0()
                                .bottom_0()
                                .pt(px(18.))
                                .px(px(8.))
                                .pb(px(4.))
                                .bg(linear_gradient(
                                    0.,
                                    linear_color_stop(picture_backdrop.opacity(0.78), 0.),
                                    linear_color_stop(picture_backdrop.opacity(0.), 1.),
                                ))
                                .text_size(px(11.))
                                .font_weight(FontWeight::MEDIUM)
                                .line_height(px(15.))
                                .line_clamp(2)
                                .text_ellipsis()
                                .text_color(colors.color("on-picture"))
                                .child(map),
                        )
                        .children(private(6.))
                })
                .child(
                    div()
                        .flex()
                        .flex_1()
                        .min_w_0()
                        .flex_col()
                        .gap(px(4.))
                        .py(px(9.))
                        .px(px(12.))
                        .child(
                            div()
                                .flex_none()
                                .truncate()
                                .text_size(px(15.))
                                .font_weight(FontWeight(650.))
                                .line_height(px(20.))
                                .child(title),
                        )
                        .child(
                            div()
                                .flex_none()
                                .flex()
                                .min_w_0()
                                .overflow_hidden()
                                .text_size(px(11.5))
                                .child(
                                    div()
                                        .flex_none()
                                        .mr(px(4.))
                                        .text_color(colors.muted)
                                        .child(crate::i18n::label("lobby.browser.host")),
                                )
                                .child(
                                    div()
                                        .min_w_0()
                                        .truncate()
                                        .text_color(host_color)
                                        .child(game.host.clone()),
                                ),
                        )
                        .when(has_tags, |body| {
                            body.child(
                                div()
                                    .h(px(20.))
                                    .mt_auto()
                                    .mb_auto()
                                    .flex_none()
                                    .flex()
                                    .items_center()
                                    .overflow_hidden()
                                    .child(
                                        self.game_tags(
                                            id, &badges, tile_tags, true, &tags_view, cx,
                                        ),
                                    ),
                            )
                        })
                        .child(
                            div()
                                .flex()
                                .when(!has_tags, |stats| stats.mt_auto())
                                .flex_none()
                                .items_center()
                                .gap(px(10.))
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_size(px(12.))
                                .text_color(colors.muted)
                                .child(
                                    div()
                                        .id("tile-players")
                                        .flex_none()
                                        .flex()
                                        .items_center()
                                        .gap(px(6.))
                                        .tooltip({
                                            let text = t_args(
                                                "lobby.browser.tilePlayers",
                                                &[
                                                    ("players", &taken.to_string()),
                                                    ("max", &game.max_players.to_string()),
                                                ],
                                            );
                                            move |window, cx| {
                                                Tooltip::new(text.clone()).build(window, cx)
                                            }
                                        })
                                        .children(slot_dots(
                                            taken,
                                            game.max_players,
                                            tile_width,
                                            &colors,
                                        ))
                                        .child(
                                            div()
                                                .text_size(px(13.))
                                                .text_color(colors.text)
                                                .child(format!("{taken}/{}", game.max_players)),
                                        ),
                                )
                                .child(
                                    div()
                                        .id("tile-rating")
                                        .tooltip(|window, cx| {
                                            Tooltip::new(t("lobby.browser.tileRatingTitle"))
                                                .build(window, cx)
                                        })
                                        .flex_none()
                                        .text_size(px(13.))
                                        .text_color(colors.text)
                                        .child(rating),
                                )
                                .child(
                                    div()
                                        .id("tile-age")
                                        // Only with a real host time: without
                                        // one the label reads "New".
                                        .when(
                                            game.hosted_at
                                                .as_deref()
                                                .and_then(crate::datetime::parse_instant)
                                                .is_some(),
                                            |label| {
                                                let hint = t_args(
                                                    "lobby.browser.tileAge",
                                                    &[("age", &age)],
                                                );
                                                label.tooltip(move |window, cx| {
                                                    Tooltip::new(hint.clone()).build(window, cx)
                                                })
                                            },
                                        )
                                        .flex_none()
                                        .ml_auto()
                                        .pr(px(1.))
                                        .child(age),
                                ),
                        ),
                )
                .into_any_element()
        } else {
            let art = self.art.image(&self.core, &self.maps, &game.map, false, cx);
            let widths = self.column_widths(cx);
            let version = maps::folder_version(&game.map);
            let average = if game.average_rating == 0 {
                t("common.notAvailable")
            } else {
                game.average_rating.to_string()
            };
            let mut cells = [
                div()
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .child(
                        div()
                            .relative()
                            .size(px(36.))
                            .flex_none()
                            .rounded(colors.radius("md"))
                            .border_1()
                            .border_color(colors.border)
                            .bg(colors.sidebar)
                            .overflow_hidden()
                            .child(art)
                            .when(game.password_protected, |thumb| {
                                thumb.child(
                                    div()
                                        .id("private-game-badge")
                                        .absolute()
                                        .top(px(2.))
                                        .left(px(2.))
                                        .p(px(2.))
                                        .rounded(px(3.))
                                        .bg(colors.bg.opacity(0.8))
                                        .text_color(colors.text)
                                        .role(Role::Image)
                                        .aria_label(crate::i18n::label("lobby.browser.privateGame"))
                                        .child(crate::theme::icon("lock").size(px(11.))),
                                )
                            }),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .child(
                                div()
                                    .truncate()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(title),
                            )
                            .child(
                                div()
                                    .flex()
                                    .min_w_0()
                                    .text_size(px(11.))
                                    .child(
                                        div()
                                            .flex_none()
                                            .mr(px(4.))
                                            .text_color(colors.muted)
                                            .child(crate::i18n::label("lobby.browser.host")),
                                    )
                                    .child(
                                        div()
                                            .min_w_0()
                                            .truncate()
                                            .text_color(host_color)
                                            .child(game.host.clone()),
                                    ),
                            ),
                    ),
                div().child({
                    // A hair less than the column, as `FittingChips` keeps
                    // the last chip off the next one.
                    let badges = self.badges(game);
                    let labels: Vec<String> =
                        badges.iter().map(|badge| badge.label.clone()).collect();
                    let available = widths[1] as f32 - f32::from(colors.space(1));
                    self.game_tags(
                        id,
                        &badges,
                        fitting_badges(&labels, available, cx),
                        false,
                        &tags_view,
                        cx,
                    )
                }),
                div()
                    .min_w_0()
                    .child(
                        div()
                            .truncate()
                            .text_size(px(12.))
                            .font_weight(FontWeight::MEDIUM)
                            .child(map),
                    )
                    .children(version.map(|version| {
                        div()
                            .text_color(colors.muted)
                            .text_size(px(11.))
                            .child(format!("v{version}"))
                    })),
                div()
                    .text_size(px(13.))
                    .font_weight(FontWeight(550.))
                    .child(format!("{taken} / {}", game.max_players)),
                div()
                    .text_size(px(13.))
                    .font_weight(FontWeight(550.))
                    .child(average),
                div()
                    .text_size(px(12.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(colors.muted)
                    .child(age),
            ];
            // `.game-browser-row.has-friend`: a friend's game is tinted.
            let friend =
                hex_color(&self.name_colors.friends).unwrap_or_else(|| colors.color("friend"));
            let tint = |base: Hsla| {
                if has_friend {
                    base.blend(friend.opacity(0.11))
                } else {
                    base
                }
            };
            let (raised, hovered) = (tint(colors.surface_raised), tint(colors.surface_hover));
            button
                .flex()
                .items_center()
                .when(has_friend, |row| row.bg(friend.opacity(0.07)))
                .px(px(columns::PADDING))
                .gap(px(columns::GAP))
                .py(px(5.))
                .min_h(px(48.))
                .border_b_1()
                .border_color(colors.border)
                .when(active, |row| row.bg(raised))
                .hover(|style| style.bg(hovered))
                .focus_visible(|style| style.bg(hovered))
                .when(active, |row| {
                    row.child(
                        div()
                            .absolute()
                            .left_0()
                            .top_0()
                            .bottom_0()
                            .w(px(3.))
                            .bg(colors.accent),
                    )
                })
                .children(self.column_order().map(|column| {
                    div()
                        .w(px(widths[column] as f32))
                        .flex_none()
                        .min_w_0()
                        .child(std::mem::replace(&mut cells[column], div()))
                }))
                .context_menu(menu)
                .into_any_element()
        }
    }

    /// The host's name colour, as chat would print it: a colour picked for
    /// that player, then the own, friend and foe colours, then the name's own
    /// colour when coloured names are on.
    fn name_color(&self, name: &str, cx: &App) -> Hsla {
        let colors = tokens(cx);
        let names = &self.name_colors;
        let key = name.to_lowercase();
        let color = names
            .players
            .iter()
            .find(|(login, _)| login.eq_ignore_ascii_case(name))
            .and_then(|(_, value)| hex_color(value))
            .or_else(|| {
                name.eq_ignore_ascii_case(&self.own_name)
                    .then(|| hex_color(&names.self_color))
                    .flatten()
            })
            .unwrap_or_else(|| {
                if self.friends.contains(&key) {
                    hex_color(&names.friends).unwrap_or_else(|| colors.color("friend"))
                } else if self.foes.contains(&key) {
                    hex_color(&names.foes).unwrap_or_else(|| colors.color("foe"))
                } else if self.colored_names && !name.is_empty() {
                    colors.nick_color(name)
                } else {
                    colors.text
                }
            });
        player_color_for_panel(color, colors)
    }

    /// The tags a game carries, in the web tile's order: the rating range
    /// first (it decides whether the reader can join), then what the game is
    /// played with and whether it counts, then who is in it. A password is
    /// the lock on the map, not a tag.
    fn badges(&self, game: &Game) -> Vec<Badge> {
        let mut badges = Vec::new();
        if let Some(range) = rating_range(game) {
            let bounds = game
                .rating_min
                .zip(game.rating_max)
                .map(|(min, max)| (signed(min), signed(max)));
            badges.push(Badge {
                label: range.clone(),
                detail: t_args(
                    if game.enforce_rating_range {
                        "lobby.browser.ratingRangeEnforcedTooltip"
                    } else {
                        "lobby.browser.ratingRangeTooltip"
                    },
                    &[("range", &range)],
                ),
                people: Vec::new(),
                kind: BadgeKind::Plain,
                tone: None,
                bounds,
            });
        }
        if !game.sim_mods.is_empty() {
            let ranked = game
                .sim_mods
                .keys()
                .all(|uid| self.mod_ranks.get(&uid.to_ascii_lowercase()) == Some(&true));
            let count = game.sim_mods.len() as i64;
            badges.push(Badge {
                label: t_count("lobby.browser.simModBadge", count),
                detail: t_count(
                    if ranked {
                        "lobby.browser.simModsRanked"
                    } else {
                        "lobby.browser.simModsUnranked"
                    },
                    count,
                ),
                people: Vec::new(),
                kind: if ranked {
                    BadgeKind::ModdedRanked
                } else {
                    BadgeKind::Modded
                },
                tone: None,
                bounds: None,
            });
        }
        if !self.ranked(game) {
            let mut badge = Badge::new("lobby.browser.unranked", "lobby.browser.unranked");
            badge.kind = BadgeKind::Unranked;
            badges.push(badge);
        }
        if !game.mod_name.is_empty() && !game.mod_name.eq_ignore_ascii_case("faf") {
            let name = featured_mod(&game.mod_name);
            badges.push(Badge {
                label: name.clone(),
                detail: name,
                people: Vec::new(),
                kind: BadgeKind::Plain,
                tone: None,
                bounds: None,
            });
        }
        for (set, key, kind, tone) in [
            (
                &self.friends,
                "lobby.browser.friendCount",
                BadgeKind::Friend,
                hex_color(&self.name_colors.friends),
            ),
            (
                &self.foes,
                "lobby.browser.foeCount",
                BadgeKind::Foe,
                hex_color(&self.name_colors.foes),
            ),
        ] {
            let people = social_players(game, set);
            if !people.is_empty() {
                let label = t_count(key, people.len() as i64);
                badges.push(Badge {
                    detail: label.clone(),
                    label,
                    people,
                    kind,
                    tone,
                    bounds: None,
                });
            }
        }
        if title_marks_go_adapter(&game.title) {
            badges.push(Badge::new(
                "lobby.browser.goAdapter",
                "lobby.browser.goAdapterTitle",
            ));
        }
        badges
    }

    fn game_tags(
        &self,
        game_id: i32,
        badges: &[Badge],
        visible: usize,
        upper: bool,
        view: &WeakEntity<PlayView>,
        cx: &App,
    ) -> impl IntoElement {
        let colors = tokens(cx).clone();
        let overflow = badges.len() > visible;
        let count = if overflow {
            visible.saturating_sub(1)
        } else {
            visible
        };
        let (shown, hidden) = badges.split_at(count.min(badges.len()));
        div()
            .id("game-tags")
            .flex()
            .items_center()
            .gap(colors.space(1))
            .min_w_0()
            .children(shown.iter().enumerate().map(|(i, badge)| {
                badge_element(i, badge.clone(), upper, (view.clone(), game_id), cx)
            }))
            .when(overflow, |node| {
                let hidden = hidden.to_vec();
                node.child(
                    Popover::new("extra-game-tags")
                        .trigger(
                            crate::controls::button("show-extra-game-tags")
                                .ghost()
                                .h(px(26.))
                                .px(colors.space(1))
                                .label(t_args(
                                    "lobby.browser.moreTags",
                                    &[("count", &hidden.len().to_string())],
                                )),
                        )
                        .content(move |_, _, cx| {
                            let colors = tokens(cx);
                            div()
                                .max_w(px(300.))
                                .flex()
                                .flex_col()
                                .gap(colors.space(2))
                                .children(hidden.iter().map(|badge| badge_contents(badge, cx)))
                        }),
                )
            })
    }

    fn select_game(&mut self, id: i32, cx: &mut Context<Self>) {
        if self.selected == Some(id) {
            return;
        }
        if self.detail_away && !self.preferences.detail_hidden {
            self.detail_reveal = Some(cx.spawn(async move |this, cx| {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(500))
                    .await;
                let _ = this.update(cx, |this, cx| {
                    this.detail_reveal = None;
                    cx.notify();
                });
            }));
        }
        self.selected = Some(id);
        if let Some(game) = self.game(id).filter(|game| is_generated_map(&game.map)) {
            let decoded = self
                .core
                .read(cx)
                .read(|state| state.map_generator.decoded.contains_key(&game.map));
            if !decoded {
                self.send(
                    MapGeneratorCommand::DecodeNames {
                        map_names: vec![game.map.clone()],
                    },
                    cx,
                );
            }
        }
        cx.notify();
    }

    fn map_action(&self, game: &Game, cx: &mut Context<Self>) -> Option<Button> {
        let folder = game.map.clone();
        let generated = is_generated_map(&folder);
        let (installed, installing, generating) = self.core.read(cx).read(|state| {
            (
                maps::installed_map(&state.maps, &folder).is_some()
                    || matches!(&state.map_generator.status, GeneratorStatus::Generated { maps } if generated && maps.iter().any(|map| map.eq_ignore_ascii_case(&folder))),
                matches!(state.maps.install_status, MapInstallStatus::Installing { .. }),
                state.map_generator.status.is_busy(),
            )
        });
        if installed {
            return None;
        }
        if generated {
            return Some(
                button(
                    "generate-detail-map",
                    if generating {
                        "lobby.details.generatingMap"
                    } else {
                        "lobby.details.generateMap"
                    },
                )
                .disabled(generating)
                .on_click(cx.listener(move |this, _, _, cx| {
                    crate::views::maps::generator::start_run(
                        &this.core,
                        MapGeneratorCommand::GenerateNamed {
                            map_name: folder.clone(),
                        },
                        cx,
                    );
                })),
            );
        }
        maps::download_command(&self.maps, &folder).map(|command| {
            button(
                "download-detail-map",
                if installing {
                    "maps.vault.installing"
                } else {
                    "lobby.details.downloadMap"
                },
            )
            .disabled(installing)
            .on_click(cx.listener(move |this, _, _, cx| this.send(command.clone(), cx)))
        })
    }

    fn join_button(&self, game: &Game, cx: &mut Context<Self>) -> Button {
        let id = game.id;
        let blocked = self.join_block(game);
        // A game that left the list while its details were open cannot be joined.
        let closed = self.game(id).is_none();
        button(
            "join-picked-game",
            blocked.unwrap_or({
                if matches!(self.join, JoinState::Failed { id: failed, .. } if failed == id) {
                    "lobby.details.joinAgain"
                } else {
                    "lobby.browser.joinGame"
                }
            }),
        )
        .primary()
        .disabled(blocked.is_some() || closed)
        .when(blocked == Some("lobby.details.ratingLocked"), |button| {
            let rating = self
                .own_profile
                .as_ref()
                .and_then(|profile| rating_for_game(profile, game));
            button.tooltip(t_args(
                "lobby.details.ratingLockedTitle",
                &[
                    ("range", &rating_range(game).unwrap_or_default()),
                    (
                        "rating",
                        &rating
                            .map_or_else(|| t("common.notAvailable"), |rating| rating.to_string()),
                    ),
                ],
            ))
        })
        .on_click(cx.listener(move |this, _, window, cx| this.request_join(id, window, cx)))
    }

    /// The selected game, laid out as the web client's `GameDetails.tsx`: the
    /// map as a square picture across the panel (a click opens the preview),
    /// the title and host, the summary as ruled rows, the sim mods, the teams
    /// with flags and ratings, and Join across the foot.
    fn game_details(
        &mut self,
        game: &Game,
        width: f32,
        stacked: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let colors = tokens(cx).clone();
        let map = self.maps.display_name(&game.map).to_owned();
        let art = self.art.image(&self.core, &self.maps, &game.map, true, cx);
        let id = game.id;
        let size = self
            .core
            .read(cx)
            .read(|state| maps::map_size(&self.maps, &game.map, state));
        let rating = if game.average_rating == 0 {
            t("lobby.details.unrated")
        } else {
            game.average_rating.to_string()
        };
        // A game rated on another board than global names it after the
        // figure, as the web panel's `.game-detail-leaderboard`.
        let board = (!game.rating_type.is_empty() && game.rating_type != GLOBAL_LEADERBOARD)
            .then(|| crate::views::leaderboard::format::leaderboard_label(&game.rating_type));
        let rating = div()
            .flex()
            .justify_end()
            .items_baseline()
            .gap(px(4.))
            .child(rating)
            .children(board.map(|board| {
                div()
                    .text_size(px(11.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(colors.muted)
                    .child(board)
            }))
            .into_any_element();
        let expanded = self.expanded_mods == Some(id);
        let teams = self.core.read(cx).read(|state| {
            game.teams
                .iter()
                .map(|(team, players)| {
                    let players = players
                        .iter()
                        .map(|name| {
                            let profile = state.social.player(name);
                            let id = profile.map(|player| player.id);
                            let note = id
                                .and_then(|id| state.settings.social.note_for(id))
                                .map(|entry| entry.note.trim().to_owned())
                                .filter(|note| !note.is_empty());
                            (
                                (name.clone(), id, note),
                                profile
                                    .map(|player| player.country.clone())
                                    .unwrap_or_default(),
                                profile.and_then(|player| rating_for_game(player, game)),
                            )
                        })
                        .collect::<Vec<_>>();
                    (team_name(game, team), observer_team(team), players)
                })
                .collect::<Vec<_>>()
        });
        let mods = game
            .sim_mods
            .iter()
            .take(if expanded { usize::MAX } else { 4 })
            .map(|(uid, name)| {
                if name.is_empty() {
                    uid.clone()
                } else {
                    name.clone()
                }
            })
            .collect::<Vec<_>>();
        let reason = match &self.join {
            JoinState::Failed { id: failed, reason } if *failed == id => Some(t_args(
                "lobby.details.joinFailed",
                &[("reason", &crate::errors::plain_error(reason))],
            )),
            _ => self
                .join_block(game)
                .filter(|key| *key == "lobby.details.alreadyInGame")
                .map(t),
        };
        let host_color = self.name_color(&game.host, cx);
        let host_id = self
            .core
            .read(cx)
            .read(|state| state.social.player(&game.host).map(|player| player.id));
        let summary_row = |label: String, value: AnyElement| {
            div()
                .flex()
                .gap(px(12.))
                .py(px(8.))
                .border_b_1()
                .border_color(colors.border)
                .text_size(px(12.))
                .child(div().flex_none().text_color(colors.muted).child(label))
                .child(div().flex_1().min_w_0().text_right().child(value))
        };
        let map_name = div()
            .id(("game-detail-map-name", id as usize))
            .w_full()
            .truncate()
            .child(map.clone())
            .tooltip(move |window, cx| Tooltip::new(map.clone()).build(window, cx));
        let section_title = |text: String| {
            div()
                .mb(px(7.))
                .text_size(px(11.))
                .text_color(colors.muted)
                .child(text.to_uppercase())
        };
        let team_blocks: Vec<AnyElement> = teams
            .into_iter()
            .enumerate()
            .map(|(index, (name, observers, players))| {
                let ratings: Vec<Option<i32>> = players.iter().map(|(_, _, r)| *r).collect();
                let stats = (!observers && players.len() > 1)
                    .then(|| team_stats(&ratings))
                    .flatten();
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .py(px(8.))
                    .when(index > 0, |team| {
                        team.border_t_1().border_color(colors.border)
                    })
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(8.))
                            .text_size(px(12.))
                            .child(div().font_weight(FontWeight::SEMIBOLD).child(name))
                            .children(stats.map(|(average, total)| {
                                div()
                                    .flex_none()
                                    .text_size(px(11.))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(colors.muted)
                                    .child(t_args(
                                        "lobby.details.teamStats",
                                        &[
                                            ("average", &average.to_string()),
                                            ("total", &total.to_string()),
                                        ],
                                    ))
                            })),
                    )
                    .children(players.into_iter().enumerate().map(
                        |(slot, ((player, player_id, note), country, rating))| {
                            let key = index * 100 + slot;
                            let color = self.name_color(&player, cx);
                            div()
                                .flex()
                                .items_center()
                                .gap(px(6.))
                                .text_size(px(12.))
                                .child(match crate::flags::flag(&country) {
                                    Some(flag) => crate::flags::labelled(
                                        ("game-player-flag", key),
                                        &country,
                                        flag,
                                        true,
                                    )
                                    .size(px(16.))
                                    .into_any_element(),
                                    None => div().size(px(16.)).flex_none().into_any_element(),
                                })
                                .child(player_name(
                                    ("game-detail-player", key),
                                    &self.core,
                                    &player,
                                    player_id,
                                    color,
                                ))
                                .children(note.map(|note| {
                                    let label = t_args("chat.roster.noteMark", &[("note", &note)]);
                                    div()
                                        .id(("game-detail-note", key))
                                        .role(Role::Image)
                                        .aria_label(label.clone())
                                        .flex_none()
                                        .text_color(colors.muted)
                                        .tooltip(move |window, cx| {
                                            Tooltip::new(label.clone()).build(window, cx)
                                        })
                                        .child(crate::theme::icon("note").size(px(12.)))
                                }))
                                .children(rating.filter(|_| !observers).map(|rating| {
                                    div()
                                        .ml_auto()
                                        .flex_none()
                                        .text_size(px(11.))
                                        .text_color(colors.muted)
                                        .child(rating.to_string())
                                }))
                        },
                    ))
                    .into_any_element()
            })
            .collect();
        let side = (width - 2.).max(120.);
        let preview = div()
            .relative()
            .flex_none()
            .w_full()
            .when(stacked, |preview| preview.aspect_ratio(1.))
            .when(!stacked, |preview| preview.h(px(side)))
            .child(
                div()
                    .id(("game-detail-preview", id as usize))
                    .role(Role::Button)
                    .aria_label(crate::i18n::label("lobby.browser.previewMap"))
                    .size_full()
                    .overflow_hidden()
                    .bg(colors.sidebar)
                    .border_b_1()
                    .border_color(colors.border)
                    .cursor_pointer()
                    .hover(|style| style.opacity(0.9))
                    .tooltip(|window, cx| {
                        Tooltip::new(t("lobby.browser.previewMap")).build(window, cx)
                    })
                    .on_click(
                        cx.listener(move |this, _, window, cx| this.open_preview(id, window, cx)),
                    )
                    .on_a11y_action(AccessibleAction::Click, {
                        let view = cx.weak_entity();
                        move |_, window, cx| {
                            let _ = view.update(cx, |this, cx| this.open_preview(id, window, cx));
                        }
                    })
                    .child(art),
            )
            .when(game.password_protected, |preview| {
                preview.child(
                    div()
                        .id("detail-private-badge")
                        .absolute()
                        .top(px(10.))
                        .left(px(10.))
                        .size(px(26.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .bg(colors.bg.opacity(0.82))
                        .border_1()
                        .border_color(colors.border)
                        .rounded(colors.radius("sm"))
                        .text_color(colors.text)
                        .role(Role::Image)
                        .aria_label(crate::i18n::label("lobby.details.privateGame"))
                        .child(crate::theme::icon("lock").size(px(16.))),
                )
            })
            .children(self.map_action(game, cx).map(|action| {
                // Over the picture, whose click opens the preview: occluded, so
                // neither the button nor its disabled state lets a click through.
                on_picture(action, &colors)
                    .occlude()
                    .absolute()
                    .right(colors.space(3))
                    .bottom(colors.space(3))
            }));
        let contents = div()
            .flex()
            .flex_col()
            .pt(px(16.))
            .px(px(16.))
            .pb(px(8.))
            .child(
                div()
                    .id("game-detail-title")
                    .role(Role::Heading)
                    .aria_level(2)
                    .aria_label(shown_title(&game.title))
                    .mb(px(4.))
                    .text_size(px(18.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(shown_title(&game.title)),
            )
            .child(
                div()
                    .flex()
                    .gap(px(4.))
                    .text_size(px(11.))
                    .text_color(colors.muted)
                    .child(crate::i18n::label("lobby.details.hostLabel"))
                    .child(player_name(
                        "game-detail-host",
                        &self.core,
                        &game.host,
                        host_id,
                        host_color,
                    )),
            )
            .child(
                div()
                    .mt(px(12.))
                    .border_t_1()
                    .border_color(colors.border)
                    .child(summary_row(
                        t("lobby.details.map"),
                        map_name.into_any_element(),
                    ))
                    .children(size.map(|size| {
                        summary_row(t("lobby.details.mapSize"), size.into_any_element())
                    }))
                    .child(summary_row(
                        t("lobby.details.players"),
                        format!("{} / {}", playing_count(game), game.max_players)
                            .into_any_element(),
                    ))
                    .child(summary_row(t("lobby.details.averageRating"), rating)),
            )
            .when(!mods.is_empty(), |node| {
                let tag = |button: crate::controls::Button| {
                    button
                        .with_variant(Default::default())
                        .small()
                        .h(px(22.))
                        .min_w_0()
                        .max_w_full()
                        .px(px(6.))
                        .rounded(colors.radius("sm"))
                        .border_color(colors.border)
                        .bg(colors.surface_raised)
                        .text_size(px(11.))
                        .font_weight(FontWeight::NORMAL)
                };
                node.child(
                    div()
                        .mt(px(10.))
                        .child(section_title(t("lobby.details.simMods")))
                        .child(
                            div()
                                .flex()
                                .flex_wrap()
                                .items_center()
                                .gap(px(6.))
                                .children(mods.into_iter().enumerate().map(|(ix, name)| {
                                    tag(crate::views::mods::vault_link(
                                        &self.core,
                                        ("detail-sim-mod", ix),
                                        name,
                                        false,
                                    ))
                                }))
                                .when(game.sim_mods.len() > 4, |section| {
                                    let label = if expanded {
                                        t("lobby.details.showLessMods")
                                    } else {
                                        t_args(
                                            "lobby.details.showMoreMods",
                                            &[("count", &(game.sim_mods.len() - 4).to_string())],
                                        )
                                    };
                                    section.child(
                                        tag(crate::controls::button("toggle-detail-mods"))
                                            .bg(colors.surface_hover)
                                            .text_color(colors.muted)
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .label(label)
                                            .aria_expanded(expanded)
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.expanded_mods = (!expanded).then_some(id);
                                                cx.notify();
                                            })),
                                    )
                                }),
                        ),
                )
            })
            .when(!team_blocks.is_empty(), |node| {
                node.child(div().mt(px(10.)).children(team_blocks))
            });
        div()
            .flex()
            .flex_col()
            .when(!stacked, |panel| panel.flex_1().min_h_0())
            // The picture stays put; only the text under it scrolls.
            .child(preview)
            .child(crate::scrollbars::panel(
                div()
                    .id(("game-detail-scroll", id as usize))
                    .when(!stacked, |body| body.flex_1().min_h_0().overflow_y_scroll())
                    .child(contents),
                None,
            ))
            .child(
                div()
                    .flex_none()
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .pt(px(8.))
                    .px(px(16.))
                    .pb(px(16.))
                    .children(reason.map(|reason| {
                        div()
                            .px(colors.space(3))
                            .py(colors.space(2))
                            .rounded(colors.radius("sm"))
                            .bg(colors.error.opacity(0.08))
                            .border_1()
                            .border_color(colors.error.opacity(0.35))
                            .text_size(px(12.))
                            .text_color(colors.color("error-text"))
                            .child(reason)
                    }))
                    .child(self.join_button(game, cx).w_full().h(px(36.))),
            )
    }

    fn open_preview(&mut self, id: i32, window: &mut Window, cx: &mut Context<Self>) {
        let view = cx.weak_entity();
        preview::open(self.core.clone(), id, window, cx, move |window, cx| {
            let _ = view.update(cx, |this, cx| this.request_join(id, window, cx));
        });
    }
}

#[derive(Clone)]
struct Badge {
    label: String,
    detail: String,
    people: Vec<(String, String)>,
    kind: BadgeKind,
    /// The friend or foe colour picked in the chat settings, if any.
    tone: Option<Hsla>,
    /// Both bounds of a rating range, drawn as the web's tag draws them:
    /// the numbers with a quiet hyphen between.
    bounds: Option<(String, String)>,
}

/// How a tag is coloured, after the web tile's tag classes.
#[derive(Clone, Copy, PartialEq, Eq)]
enum BadgeKind {
    Plain,
    Modded,
    ModdedRanked,
    Unranked,
    Friend,
    Foe,
}

impl Badge {
    fn new(label: &str, detail: &str) -> Self {
        Self {
            label: t(label),
            detail: t(detail),
            people: Vec::new(),
            kind: BadgeKind::Plain,
            tone: None,
            bounds: None,
        }
    }
}

fn badge_contents(badge: &Badge, cx: &App) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(tokens(cx).space(1))
        .child(
            div()
                .font_weight(FontWeight::SEMIBOLD)
                .child(badge.label.clone()),
        )
        .when(badge.people.is_empty(), |body| {
            body.when(badge.label != badge.detail, |body| {
                body.child(badge.detail.clone())
            })
        })
        .children(badge.people.iter().map(|(name, team)| {
            div()
                .flex()
                .justify_between()
                .gap(tokens(cx).space(2))
                .child(name.clone())
                .child(div().text_color(tokens(cx).muted).child(team.clone()))
        }))
}

/// The places on a tag line `available` pixels wide, for `game_tags`,
/// as `FittingChips.tsx` measures them: every tag when they fit, otherwise
/// the tags that leave room for the "+N" button plus the button itself. A tag is its 11 px semibold label
/// inside 6 px padding and a 1 px border, at most 120 px, 4 px apart.
fn fitting_badges(labels: &[String], available: f32, cx: &App) -> usize {
    if labels.is_empty() {
        return 0;
    }
    let text = cx.text_system();
    let colors = tokens(cx);
    let gap = f32::from(colors.space(1));
    let mut semibold = font(colors.font_family.clone());
    semibold.weight = FontWeight::SEMIBOLD;
    let semibold_id = text.resolve_font(&semibold);
    let width_for = |id: FontId, size: f32, label: &str| -> f32 {
        label
            .chars()
            .map(|ch| f32::from(text.layout_width(id, px(size), ch)))
            .sum()
    };
    let chips: Vec<f32> = labels
        .iter()
        .map(|label| (width_for(semibold_id, 11., label) + 14.).min(120.))
        .collect();
    let mut normal = font(colors.font_family.clone());
    normal.weight = FontWeight::NORMAL;
    let normal_id = text.resolve_font(&normal);
    let more = t_args(
        "lobby.browser.moreTags",
        &[("count", &labels.len().to_string())],
    );
    let more = width_for(normal_id, 14., &more) + 2. * gap;
    let fit = fitting_count(&chips, more, gap, available);
    if fit >= labels.len() {
        fit
    } else {
        fit + 1
    }
}

/// How many chips of the given widths fit in `available` pixels with `gap`
/// between them: all when they fit, otherwise those that leave room for a
/// `more` chip after them.
fn fitting_count(chips: &[f32], more: f32, gap: f32, available: f32) -> usize {
    let mut end = 0.;
    let ends: Vec<f32> = chips
        .iter()
        .enumerate()
        .map(|(index, chip)| {
            end += if index == 0 { *chip } else { gap + chip };
            end
        })
        .collect();
    if ends.last().is_none_or(|last| *last <= available) {
        return chips.len();
    }
    ends.iter()
        .filter(|end| **end + gap + more <= available)
        .count()
}

fn badge_element(
    index: usize,
    badge: Badge,
    upper: bool,
    (play, game_id): (WeakEntity<PlayView>, i32),
    cx: &App,
) -> AnyElement {
    let colors = tokens(cx);
    let (text, border, bg) = badge_colors(badge.kind, badge.tone, colors);
    let text = if !upper && badge.kind == BadgeKind::Plain {
        colors.subtle
    } else {
        text
    };
    let label = if upper {
        badge.label.to_uppercase()
    } else {
        badge.label.clone()
    };
    if badge.people.is_empty() {
        let detail = badge.detail;
        let content = match &badge.bounds {
            Some((min, max)) => div()
                .flex()
                .items_center()
                .gap(px(3.))
                .child(min.clone())
                .child(div().text_color(colors.subtle).child("-"))
                .child(max.clone())
                .into_any_element(),
            None => label.into_any_element(),
        };
        div()
            .id(("game-badge", index))
            .flex_none()
            .max_w(px(120.))
            .truncate()
            .px(px(6.))
            .py(px(1.5))
            .text_size(px(11.))
            .line_height(px(15.))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(text)
            .bg(bg)
            .border_1()
            .border_color(border)
            .rounded(colors.radius("sm"))
            .child(content)
            .tooltip(move |window, cx| Tooltip::new(detail.clone()).build(window, cx))
            .into_any_element()
    } else {
        // The web's friend tag: the same chip as every other tag, with the
        // friends or foes as a hover card (`GameSocialPopover`).
        let foes = badge.kind == BadgeKind::Foe;
        let people = badge.people.clone();
        div()
            .id(("game-social-badge", index))
            .role(Role::Button)
            .aria_label(badge.detail.clone())
            .flex_none()
            .max_w(px(120.))
            .truncate()
            .px(px(6.))
            .py(px(1.5))
            .text_size(px(11.))
            .line_height(px(15.))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(text)
            .bg(bg)
            .border_1()
            .border_color(border)
            .rounded(colors.radius("sm"))
            .cursor(CursorStyle::Arrow)
            .on_hover(move |hovered, window, cx| {
                let target = hover_card::SocialTarget {
                    game_id,
                    foes,
                    people: people.clone(),
                };
                let _ = play.update(cx, |play, cx| {
                    play.hover_social_tag(target, *hovered, window, cx);
                });
            })
            .child(label)
            .into_any_element()
    }
}

/// Text, border and fill of a tag, as the web tile's `.game-tile-flags i`
/// rules colour them.
fn badge_colors(
    kind: BadgeKind,
    tone: Option<Hsla>,
    colors: &crate::theme::Tokens,
) -> (Hsla, Hsla, Hsla) {
    let tinted = |tone: Hsla, text: Hsla| {
        (
            text,
            tone.opacity(0.35),
            colors.surface.blend(tone.opacity(0.12)),
        )
    };
    match kind {
        BadgeKind::Plain => (colors.text, colors.border, colors.surface_raised),
        BadgeKind::Modded => tinted(colors.accent, colors.text),
        BadgeKind::ModdedRanked => tinted(colors.ok, colors.color("ok-text")),
        BadgeKind::Unranked => tinted(colors.error, colors.color("error-text")),
        BadgeKind::Friend | BadgeKind::Foe => {
            let tone = tone.unwrap_or_else(|| {
                colors.color(if kind == BadgeKind::Friend {
                    "friend"
                } else {
                    "foe"
                })
            });
            (
                player_color_for_panel(colors.text.blend(tone.opacity(0.8)), colors),
                tone.opacity(0.3),
                tone.opacity(0.12),
            )
        }
    }
}

/// One dot per slot, filled for each player in it, as the web tile draws
/// them: smaller from nine slots, in two rows on a narrow tile, none past
/// sixteen (the count beside them says it).
fn slot_dots(
    taken: i32,
    slots: i32,
    tile_width: f32,
    colors: &crate::theme::Tokens,
) -> Option<Div> {
    if !(1..=16).contains(&slots) {
        return None;
    }
    let dense = slots > 8;
    let size = if dense { 6. } else { 8. };
    let two_rows = tile_width < 380. || (dense && tile_width < 420.);
    let per_row = if two_rows {
        (slots as usize).div_ceil(2)
    } else {
        slots as usize
    };
    let dot = |index: usize| {
        let filled = (index as i32) < taken;
        div()
            .size(px(size))
            .flex_none()
            .rounded_full()
            .border_1()
            .border_color(if filled { colors.text } else { colors.subtle })
            .when(filled, |dot| dot.bg(colors.text))
    };
    let gap_x = if dense { 2. } else { 3. };
    let rows: Vec<Div> = (0..slots as usize)
        .collect::<Vec<_>>()
        .chunks(per_row)
        .map(|chunk| {
            div()
                .flex()
                .gap(px(gap_x))
                .children(chunk.iter().map(|&index| dot(index)))
        })
        .collect();
    Some(div().flex().flex_col().gap(px(2.)).children(rows))
}

/// A `#rrggbb` colour from the chat settings; empty or malformed means none.
fn hex_color(value: &str) -> Option<Hsla> {
    let hex = value.strip_prefix('#').filter(|hex| hex.len() == 6)?;
    u32::from_str_radix(hex, 16)
        .ok()
        .map(|value| rgb(value).into())
}

/// What a picture's caption fades into: fixed in every theme, as the web's
/// `--color-picture-backdrop` is, because a light theme does not make
/// terrain light.
pub(super) fn featured_mod(mod_name: &str) -> String {
    let key = match mod_name.to_ascii_lowercase().as_str() {
        "faf" => "lobby.host.mod.faf",
        "fafbeta" => "lobby.host.mod.fafbeta",
        "fafdevelop" => "lobby.host.mod.fafdevelop",
        "nomads" => "lobby.host.mod.nomads",
        "coop" => "lobby.host.mod.coop",
        "ladder1v1" => "lobby.host.mod.ladder1v1",
        _ => return mod_name.to_owned(),
    };
    t(key)
}

fn shown_title(title: &str) -> String {
    let lower = title.to_ascii_lowercase();
    let tag = GO_ADAPTER_TITLE_TAG;
    if let Some(at) = lower.find(tag) {
        return format!("{}{}", &title[..at], &title[at + tag.len()..])
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
    }
    title.to_owned()
}

fn detail_width_after(width: f32, delta: f32, max_width: f32) -> u32 {
    (width - delta)
        .round()
        .clamp(MIN_DETAIL_PX as f32, max_width) as u32
}

fn tile_columns(panel_width: f32, preferred: u8, stacked: bool) -> usize {
    let grid_width = panel_width - TILE_GRID_PADDING;
    let fit = |tile_width| (((grid_width + TILE_GAP) / (tile_width + TILE_GAP)) as usize).max(1);
    match preferred {
        0 if stacked => 1,
        0 => fit(AUTO_TILE_WIDTH),
        count => usize::from(count).min(fit(MIN_TILE_WIDTH)),
    }
}

fn age_label(game: &Game) -> String {
    let Some(hosted) = game
        .hosted_at
        .as_deref()
        .and_then(crate::datetime::parse_instant)
    else {
        return t("lobby.browser.new");
    };
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |duration| duration.as_secs() as i64);
    let minutes = now.saturating_sub(hosted).max(0) / 60;
    match minutes {
        0 => t("common.now"),
        1..60 => t_args("duration.minutes", &[("minutes", &minutes.to_string())]),
        60..1440 => t_args(
            "duration.hoursMinutes",
            &[
                ("hours", &(minutes / 60).to_string()),
                ("minutes", &(minutes % 60).to_string()),
            ],
        ),
        _ => t_args("duration.days", &[("days", &(minutes / 1440).to_string())]),
    }
}

fn team_name(game: &Game, team: &str) -> String {
    if observer_team(team) {
        t("lobby.details.observers")
    } else if team == "1" {
        t(
            if game.teams.keys().filter(|id| !observer_team(id)).count() == 1 {
                "lobby.browser.freeForAll"
            } else {
                "lobby.browser.unassigned"
            },
        )
    } else {
        let index = team
            .parse::<i32>()
            .ok()
            .and_then(|index| index.checked_sub(1))
            .map_or_else(|| team.to_owned(), |index| index.to_string());
        t_args("lobby.details.team", &[("id", &index)])
    }
}

fn social_players(game: &Game, wanted: &HashSet<String>) -> Vec<(String, String)> {
    let mut seen = HashSet::new();
    let mut matches = Vec::new();
    if wanted.is_empty() {
        return matches;
    }
    let host = game.host.to_lowercase();
    if wanted.contains(&host) {
        seen.insert(host);
        let team = game.teams.iter().find(|(_, names)| {
            names
                .iter()
                .any(|name| name.eq_ignore_ascii_case(&game.host))
        });
        matches.push((
            game.host.clone(),
            team.map_or_else(
                || t("lobby.browser.hostedBy"),
                |(team, _)| team_name(game, team),
            ),
        ));
    }
    for (team, players) in &game.teams {
        for player in players {
            let key = player.to_lowercase();
            if wanted.contains(&key) && seen.insert(key) {
                matches.push((player.clone(), team_name(game, team)));
            }
        }
    }
    matches
}

fn team_stats(ratings: &[Option<i32>]) -> Option<(i64, i64)> {
    let count = ratings.iter().flatten().count() as i64;
    let total: i64 = ratings
        .iter()
        .flatten()
        .map(|&rating| i64::from(rating))
        .sum();
    // Truncated toward zero, as the web client's `averageRating` and the
    // server's own integer average are, so the three agree.
    (count > 0).then(|| (total / count, total))
}

/// A rating with its sign where the eye expects it: U+2212 MINUS SIGN sits
/// on the digits' axis, where a hyphen-minus is drawn low (as the web tag).
fn signed(value: i32) -> String {
    if value < 0 {
        format!("\u{2212}{}", value.unsigned_abs())
    } else {
        value.to_string()
    }
}

pub(super) fn rating_range(game: &Game) -> Option<String> {
    match (game.rating_min, game.rating_max) {
        (None, None) => None,
        (Some(min), None) => Some(format!("≥ {min}")),
        (None, Some(max)) => Some(format!("≤ {max}")),
        (Some(min), Some(max)) => Some(t_args(
            "lobby.browser.ratingBetween",
            &[("min", &min.to_string()), ("max", &max.to_string())],
        )),
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::prelude::rust_2021::test;

    use super::*;

    fn game() -> Game {
        Game {
            id: 1,
            title: "1400+ [go-adapter]".into(),
            host: "Host".into(),
            players: 2,
            max_players: 8,
            map: "Setons".into(),
            mod_name: "faf".into(),
            average_rating: 1200,
            rating_type: "global".into(),
            password_protected: false,
            visibility: "public".into(),
            game_type: "custom".into(),
            launched_at: None,
            hosted_at: Some("2026-09-13T10:00:00Z".into()),
            rating_min: None,
            rating_max: None,
            enforce_rating_range: false,
            teams: BTreeMap::new(),
            sim_mods: BTreeMap::new(),
        }
    }

    #[test]
    fn details_divider_resizes_left_and_respects_the_panel_limits() {
        let max = MAX_DETAIL_PX as f32;
        assert_eq!(detail_width_after(300., -40., max), 340);
        assert_eq!(detail_width_after(300., 40., max), 260);
        assert_eq!(detail_width_after(300., -5000., max), MAX_DETAIL_PX);
        assert_eq!(detail_width_after(300., 5000., max), MIN_DETAIL_PX);
        assert_eq!(detail_width_after(300., -5000., 410.), 410);
    }

    #[test]
    fn fits_every_tag_or_leaves_room_for_the_more_button() {
        assert_eq!(fitting_count(&[], 30., 4., 0.), 0);
        assert_eq!(fitting_count(&[50., 50., 50.], 30., 4., 158.), 3);
        // 50 + 4 + 50 = 104, and the "+N" button needs 4 + 30 more.
        assert_eq!(fitting_count(&[50., 50., 50.], 30., 4., 157.), 2);
        assert_eq!(fitting_count(&[50., 50., 50.], 30., 4., 137.), 1);
        assert_eq!(fitting_count(&[120., 50.], 30., 4., 100.), 0);
    }

    #[test]
    fn tile_columns_account_for_grid_padding_and_the_narrow_default() {
        assert_eq!(tile_columns(755., 0, false), 1);
        assert_eq!(tile_columns(756., 0, false), 2);
        assert_eq!(tile_columns(756., 0, true), 1);
        assert_eq!(tile_columns(575., 2, true), 1);
        assert_eq!(tile_columns(576., 2, true), 2);
    }

    #[test]
    fn player_name_colors_keep_their_hue_and_meet_light_panel_contrast() {
        let yellow: Hsla = rgb(0xffdd00).into();
        let light = Tokens::load("forgeLight");
        let dark = Tokens::load("forgeDark");
        let name = player_color_for_panel(yellow, &light);
        assert_eq!(name.h, yellow.h);
        assert_eq!(name.s, yellow.s);
        for background in [light.surface, light.surface_hover, light.surface_raised] {
            assert!((luminance(background) + 0.05) / (luminance(name) + 0.05) >= 4.5);
        }
        assert_eq!(player_color_for_panel(yellow, &dark), yellow);
        assert_eq!(player_color_for_panel(light.text, &light), light.text);
    }

    #[test]
    fn game_sort_uses_each_columns_natural_order() {
        let older = game();
        let newer = Game {
            id: 2,
            title: "Zerg rush".into(),
            hosted_at: Some("2026-09-13T11:00:00Z".into()),
            players: 7,
            average_rating: 1900,
            map: "Astro".into(),
            ..game()
        };
        assert_eq!(shown_title(&older.title), "1400+");
        let games = [older, newer.clone(), newer];
        for sort in [
            CustomGameSort::Players,
            CustomGameSort::Rating,
            CustomGameSort::Age,
            CustomGameSort::Map,
        ] {
            let mut rows = [0, 1, 2];
            sort_games(&mut rows, &games, sort, false);
            assert_eq!(rows, [1, 2, 0], "{sort:?}");
            sort_games(&mut rows, &games, sort, true);
            assert_eq!(rows, [0, 1, 2], "{sort:?}");
        }
        let mut rows = [2, 1, 0];
        sort_games(&mut rows, &games, CustomGameSort::Title, false);
        assert_eq!(rows, [0, 2, 1]);
        sort_games(&mut rows, &games, CustomGameSort::Title, true);
        assert_eq!(rows, [2, 1, 0]);
    }

    #[test]
    fn game_social_counts_deduplicate_host_players_and_observers() {
        let game = Game {
            teams: [
                ("2".into(), vec!["Player".into(), "HOST".into()]),
                ("-1".into(), vec!["Observer".into(), "PLAYER".into()]),
            ]
            .into_iter()
            .collect(),
            ..game()
        };
        let people = social_players(
            &game,
            &HashSet::from(["host".into(), "player".into(), "observer".into()]),
        );
        let names = people
            .into_iter()
            .map(|entry| entry.0.to_lowercase())
            .collect::<Vec<_>>();
        assert_eq!(names, ["host", "observer", "player"]);
        assert_eq!(playing_count(&game), 2);
        assert_eq!(
            team_stats(&[Some(1100), None, Some(1701)]),
            Some((1400, 2801))
        );
        assert_eq!(team_stats(&[Some(-3), Some(-2)]), Some((-2, -5)));
        assert_eq!(team_stats(&[None, None]), None);
    }

    #[test]
    fn open_slots_and_rating_filters_reject_full_and_out_of_range_games() {
        let profile = PlayerProfile {
            id: 1,
            login: "Me".into(),
            global_rating: 1200,
            ..Default::default()
        };
        let open = game();
        assert!(game_has_open_slot(&open));
        assert!(game_matches_rating(&open, Some(&profile)));

        let full = Game {
            players: 8,
            max_players: 8,
            ..game()
        };
        assert!(!game_has_open_slot(&full));

        let too_high = Game {
            rating_min: Some(1500),
            ..game()
        };
        assert!(!game_matches_rating(&too_high, Some(&profile)));
        assert!(game_matches_rating(&too_high, None));

        let too_low = Game {
            rating_max: Some(1000),
            ..game()
        };
        assert!(!game_matches_rating(&too_low, Some(&profile)));

        let within = Game {
            average_rating: 1699,
            rating_min: Some(1000),
            rating_max: Some(1500),
            ..game()
        };
        assert!(game_matches_rating(&within, Some(&profile)));

        let far_above_avg = Game {
            average_rating: 1700,
            ..game()
        };
        assert!(!game_matches_rating(&far_above_avg, Some(&profile)));

        let far_below_avg = Game {
            average_rating: 700,
            ..game()
        };
        assert!(!game_matches_rating(&far_below_avg, Some(&profile)));

        let unrated_avg = Game {
            average_rating: 0,
            ..game()
        };
        assert!(game_matches_rating(&unrated_avg, Some(&profile)));
    }

    #[test]
    fn sort_direction_accounts_for_each_columns_natural_order() {
        assert!(sort_is_descending(CustomGameSort::Rating, false));
        assert!(!sort_is_descending(CustomGameSort::Rating, true));
        assert!(sort_is_descending(CustomGameSort::Players, false));
        assert!(!sort_is_descending(CustomGameSort::Map, false));
        assert!(sort_is_descending(CustomGameSort::Map, true));
    }

    #[test]
    fn available_featured_mods_lists_faf_first_and_keeps_selected_mod() {
        let games = vec![
            Game {
                mod_name: "nomads".into(),
                ..game()
            },
            Game {
                mod_name: "faf".into(),
                ..game()
            },
            Game {
                mod_name: "FAF".into(),
                ..game()
            },
        ];
        let mods = available_featured_mods(&games, Some("fafbeta"));
        let raw: Vec<&str> = mods.iter().map(|(raw, _)| raw.as_str()).collect();
        assert_eq!(raw, vec!["faf", "fafbeta", "nomads"]);
    }
}
