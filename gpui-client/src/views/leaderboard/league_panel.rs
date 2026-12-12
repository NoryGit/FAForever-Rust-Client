//! The competitive leagues, a port of `LeagueLeaderboardPanel.tsx`: the league
//! queues as tabs with the season picker on the same line, the signed-in
//! player's placement, the division population chart, the name, division and
//! subdivision filters over the loaded season, the table and the details.

use crate::menu::AccessibleMenu;
use faf_domain::state::{LeaderboardEntry, LeaderboardTier, LeagueSeason};

use super::table::{Table, TableKind};
use super::*;

/// Where the season search is remembered across a restart (#447).
const SEARCH_KEY: &str = "leaderboard.league.search";
pub(super) const ROW_BATCH: usize = 200;

/// The league panel's own state: the filters, the selection and the table.
pub struct League {
    search: Entity<InputState>,
    /// A division name key, `None` for all.
    division: Option<String>,
    /// A tier's division order, `None` for all.
    subdivision: Option<i32>,
    pub(super) selected: Option<i32>,
    pub(super) table: Table,
    pub(super) extra_rows: usize,
    /// The first league was asked for.
    requested: bool,
    /// The season and own entry the filters were last reset for.
    reset_for: Option<(Option<i32>, Option<i32>)>,
    tab_focus: Vec<FocusHandle>,
    save_search: Option<Task<()>>,
    /// Cached index of the signed-in player in `season_entries`.
    own_index: Option<usize>,
    /// Cached counts of placed players per `division_order`.
    tier_counts: std::collections::HashMap<i32, usize>,
}

impl League {
    pub fn new(
        core: &Entity<Core>,
        window: &mut Window,
        cx: &mut Context<LeaderboardView>,
    ) -> (Self, Vec<Subscription>) {
        let saved = core.read(cx).read(|state| {
            (state.settings.general.filter_memory == FilterMemory::Restart)
                .then(|| state.settings.browsing.remembered_filters.get(SEARCH_KEY))
                .flatten()
                .and_then(|raw| serde_json::from_str::<String>(raw).ok())
                .unwrap_or_default()
        });
        let search = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(t("leaderboard.leagues.searchLoadedSeason"))
                .default_value(saved)
        });
        let subscription = cx.subscribe_in(&search, window, |this, input, event, _, cx| {
            if !matches!(event, InputEvent::Change) {
                return;
            }
            this.filter_league(cx);
            let value = input.read(cx).value().to_string();
            this.league.save_search = Some(cx.spawn(async move |this, cx| {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(300))
                    .await;
                let _ = this.update(cx, |this, cx| {
                    this.remember(SEARCH_KEY, serde_json::Value::from(value), cx)
                });
            }));
            cx.notify();
        });
        let league = Self {
            search,
            division: None,
            subdivision: None,
            selected: None,
            table: Table::default(),
            extra_rows: 0,
            requested: false,
            reset_for: None,
            tab_focus: Vec::new(),
            save_search: None,
            own_index: None,
            tier_counts: std::collections::HashMap::new(),
        };
        (league, vec![subscription])
    }
}

/// The division keys of a season's tiers, highest first.
pub fn divisions(tiers: &[LeaderboardTier]) -> Vec<String> {
    let mut highest: Vec<(String, i32)> = Vec::new();
    for tier in tiers {
        match highest
            .iter_mut()
            .find(|(division, _)| *division == tier.division)
        {
            Some((_, order)) => *order = (*order).max(tier.division_order),
            None => highest.push((tier.division.clone(), tier.division_order)),
        }
    }
    highest.sort_by_key(|(_, order)| std::cmp::Reverse(*order));
    highest.into_iter().map(|(division, _)| division).collect()
}

/// The tiers of one division, highest first.
pub fn subdivisions<'a>(tiers: &'a [LeaderboardTier], division: &str) -> Vec<&'a LeaderboardTier> {
    let mut found: Vec<_> = tiers
        .iter()
        .filter(|tier| tier.division == division)
        .collect();
    found.sort_by_key(|tier| std::cmp::Reverse(tier.division_order));
    found
}

/// The entries that pass the filters, as indices, in the season's order.
pub fn filter_entries(
    entries: &[LeaderboardEntry],
    tiers: &[LeaderboardTier],
    division: Option<&str>,
    subdivision: Option<i32>,
    search: &str,
) -> Vec<usize> {
    let accepted: Option<Vec<i32>> = division.map(|division| {
        tiers
            .iter()
            .filter(|tier| tier.division == division)
            .map(|tier| tier.division_order)
            .collect()
    });
    let needle = search.trim().to_lowercase();
    entries
        .iter()
        .enumerate()
        .filter(|(_, entry)| {
            accepted.as_ref().is_none_or(|orders| {
                entry
                    .division_order
                    .is_some_and(|order| orders.contains(&order))
            }) && subdivision.is_none_or(|wanted| entry.division_order == Some(wanted))
                && (needle.is_empty() || entry.player_name.to_lowercase().contains(&needle))
        })
        .map(|(index, _)| index)
        .collect()
}

/// Who the details show once the list changed: the same player while they
/// are still listed, else the signed-in player if listed, else the first row.
pub fn pick_selection(current: Option<i32>, listed: &[i32], own: Option<i32>) -> Option<i32> {
    let first = *listed.first()?;
    let listed_id = |id: Option<i32>| id.filter(|id| listed.contains(id));
    listed_id(current).or(listed_id(own)).or(Some(first))
}

/// Placed players per tier, by division order.
fn tier_counts(entries: &[LeaderboardEntry]) -> std::collections::HashMap<i32, usize> {
    let mut counts = std::collections::HashMap::new();
    for order in entries.iter().filter_map(|entry| entry.division_order) {
        *counts.entry(order).or_insert(0) += 1;
    }
    counts
}

impl LeaderboardView {
    fn find_own_index(&self) -> Option<usize> {
        let (id, name) = self.me.as_ref()?;
        self.state.season_entries.iter().position(|entry| {
            entry.player_id == *id || entry.player_name.eq_ignore_ascii_case(name)
        })
    }

    fn own_entry(&self) -> Option<&LeaderboardEntry> {
        self.league
            .own_index
            .and_then(|ix| self.state.season_entries.get(ix))
    }

    fn current_season(&self) -> Option<&LeagueSeason> {
        let id = self.state.selected_season_id?;
        self.state.seasons.iter().find(|season| season.id == id)
    }

    /// After the leaderboard or the signed-in player changed.
    pub(super) fn league_changed(&mut self, cx: &mut Context<Self>) {
        let state = &self.state;
        if !self.league.requested
            && state.mode == LeaderboardMode::Leagues
            && state.catalog_status == LeaderboardStatus::Ready
            && state.selected_league_id.is_none()
        {
            if let Some(league) = state.leagues.first() {
                self.league.requested = true;
                self.send(
                    LeaderboardCommand::SelectLeague {
                        league_id: league.id,
                    },
                    cx,
                );
            }
        }
        if self.league.tab_focus.len() != self.state.leagues.len() {
            self.league.tab_focus = self
                .state
                .leagues
                .iter()
                .map(|_| cx.focus_handle())
                .collect();
        }
        self.league.own_index = self.find_own_index();
        self.league.tier_counts = tier_counts(&self.state.season_entries);
        let own = self.own_entry().map(|entry| entry.player_id);
        let key = (self.state.selected_season_id, own);
        if self.league.reset_for != Some(key) {
            self.league.reset_for = Some(key);
            self.league.division = None;
            self.league.subdivision = None;
            self.league.selected = own;
        }
        self.filter_league(cx);
    }

    /// Filter, re-select and re-sort the season's rows.
    pub(super) fn filter_league(&mut self, cx: &App) {
        self.league.extra_rows = 0;
        self.league.table.to_top();
        let search = self.league.search.read(cx).value().to_string();
        let filtered = filter_entries(
            &self.state.season_entries,
            &self.state.tiers,
            self.league.division.as_deref(),
            self.league.subdivision,
            &search,
        );
        let listed: Vec<i32> = filtered
            .iter()
            .map(|&index| self.state.season_entries[index].player_id)
            .collect();
        self.league.own_index = self.find_own_index();
        self.league.tier_counts = tier_counts(&self.state.season_entries);
        let own = self.own_entry().map(|entry| entry.player_id);
        self.league.selected = pick_selection(self.league.selected, &listed, own);
        self.resort(TableKind::League, filtered);
    }

    fn choose_division(&mut self, division: Option<String>, cx: &mut Context<Self>) {
        self.league.division = division;
        self.league.subdivision = None;
        self.filter_league(cx);
        cx.notify();
    }

    fn choose_subdivision(&mut self, subdivision: Option<i32>, cx: &mut Context<Self>) {
        self.league.subdivision = subdivision;
        self.filter_league(cx);
        cx.notify();
    }

    fn league_tabs(&self, narrow: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = tokens(cx).clone();
        let leagues: Vec<(i32, String)> = self
            .state
            .leagues
            .iter()
            .map(|league| (league.id, format::leaderboard_label(&league.technical_name)))
            .collect();
        let count = leagues.len();
        let ids: Vec<i32> = leagues.iter().map(|(id, _)| *id).collect();
        div()
            .id("leaderboard-leagues")
            .role(Role::TabList)
            .aria_label(t("leaderboard.leagues.leagueQueues"))
            .when(narrow, |tabs| tabs.w_full())
            .flex()
            .flex_wrap()
            .gap(colors.space(1))
            .children(
                leagues
                    .into_iter()
                    .enumerate()
                    .map(|(index, (league_id, label))| {
                        let active = self.state.selected_league_id == Some(league_id);
                        let focus = self
                            .league
                            .tab_focus
                            .get(index)
                            .cloned()
                            .unwrap_or_else(|| cx.focus_handle())
                            .tab_stop(active);
                        let next_focus = self.league.tab_focus.clone();
                        let ids = ids.clone();
                        let core = self.core.clone();
                        div()
                            .id(("leaderboard-league", index))
                            .role(Role::Tab)
                            .aria_label(label.clone())
                            .aria_selected(active)
                            .track_focus(&focus)
                            .flex()
                            .items_center()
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
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.send(LeaderboardCommand::SelectLeague { league_id }, cx)
                            }))
                            .on_a11y_action(AccessibleAction::Click, move |_, _, cx| {
                                core.read(cx)
                                    .dispatch(LeaderboardCommand::SelectLeague { league_id });
                            })
                            .on_key_down(cx.listener(
                                move |this, event: &KeyDownEvent, window, cx| {
                                    let Some(next) =
                                        crate::tab_keys::tab_key_target(event, index, count)
                                    else {
                                        return;
                                    };
                                    if let Some(focus) = next_focus.get(next) {
                                        focus.focus(window, cx);
                                    }
                                    this.send(
                                        LeaderboardCommand::SelectLeague {
                                            league_id: ids[next],
                                        },
                                        cx,
                                    );
                                    cx.stop_propagation();
                                },
                            ))
                            .child(label)
                    }),
            )
    }

    fn season_toolbar(
        &self,
        season: &LeagueSeason,
        narrow: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let colors = tokens(cx).clone();
        let seasons: Vec<(i32, i32)> = self
            .state
            .seasons
            .iter()
            .map(|season| (season.id, season.season_number))
            .collect();
        let selected = self.state.selected_season_id;
        let disabled =
            self.state.seasons_status == LeaderboardStatus::Loading || seasons.is_empty();
        let view = cx.weak_entity();
        let picker = crate::controls::button("leaderboard-season")
            .h(px(32.))
            .min_w(px(160.))
            .when(narrow, |picker| picker.w(px(240.)).max_w_full())
            .label(names::season_label(season.season_number))
            .tooltip(t("leaderboard.leagues.season"))
            .dropdown_caret(true)
            .font_weight(FontWeight::NORMAL)
            .disabled(disabled)
            .accessible_menu(move |menu, _, _| {
                seasons.iter().fold(
                    menu.max_h(px(420.)).scrollable(true),
                    |menu, &(id, number)| {
                        let view = view.clone();
                        menu.item(
                            PopupMenuItem::new(names::season_label(number))
                                .checked(selected == Some(id))
                                .on_click(move |_, _, cx| {
                                    let _ = view.update(cx, |this, cx| {
                                        this.send(
                                            LeaderboardCommand::SelectSeason { season_id: id },
                                            cx,
                                        )
                                    });
                                }),
                        )
                    },
                )
            });
        div()
            .flex()
            .items_center()
            .gap(colors.space(3))
            .when(narrow, |toolbar| {
                toolbar
                    .flex_col()
                    .items_start()
                    .w_full()
                    .mt(colors.space(2))
                    .mb(colors.space(3))
            })
            .child(picker)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(colors.space(3))
                    .child(
                        div()
                            .text_color(if season.active {
                                colors.ok
                            } else {
                                colors.muted
                            })
                            .child(t(if season.active {
                                "leaderboard.leagues.active"
                            } else {
                                "leaderboard.leagues.finished"
                            })),
                    )
                    .child(format!(
                        "{} \u{2013} {}",
                        format::date(&season.start_date),
                        format::date(&season.end_date)
                    )),
            )
    }

    fn own_card(&self, season: &LeagueSeason, cx: &App) -> impl IntoElement {
        let colors = tokens(cx).clone();
        let placeholder = |icon: Icon| {
            div()
                .w(px(80.))
                .h(px(56.))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .rounded(colors.radius("md"))
                .bg(colors.surface_raised)
                .text_color(colors.muted)
                .child(icon.size(px(24.)))
        };
        let card = panel(cx)
            .flex()
            .items_center()
            .gap(colors.space(4))
            .min_h(px(96.))
            .p(colors.space(4));
        let Some(entry) = self.own_entry() else {
            let count = season.placement_games.to_string();
            return card
                .child(placeholder(crate::theme::icon("activity")))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .gap(colors.space(1))
                        .min_w_0()
                        .child(eyebrow(t("leaderboard.leagues.yourPlacement"), cx))
                        .child(
                            div()
                                .text_size(px(18.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(t("leaderboard.leagues.notPlaced")),
                        )
                        .child(
                            div()
                                .text_size(px(11.))
                                .text_color(colors.muted)
                                .child(t_args(
                                    "leaderboard.leagues.completePlacement",
                                    &[("count", &count)],
                                )),
                        )
                        .child(
                            div()
                                .flex()
                                .gap(colors.space(3))
                                .pt(colors.space(2))
                                .text_size(px(11.))
                                .text_color(colors.muted)
                                .child(t("leaderboard.leagues.placementGames"))
                                .child(
                                    div()
                                        .text_size(px(12.))
                                        .text_color(colors.text)
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .child(t_args(
                                            "leaderboard.leagues.gamesRequired",
                                            &[("count", &count)],
                                        )),
                                ),
                        ),
                );
        };
        let tier = entry.division.as_ref().map(|division| {
            names::tier_label(division, entry.subdivision.as_deref().unwrap_or_default())
        });
        let image = entry
            .division_image_url
            .clone()
            .or_else(|| entry.division_medium_image_url.clone())
            .filter(|url| !url.is_empty());
        let stat = |label: String, value: String| {
            div()
                .flex()
                .flex_col()
                .gap(colors.space(1))
                .min_w(px(58.))
                .child(
                    div()
                        .text_size(px(11.))
                        .text_color(colors.muted)
                        .child(label),
                )
                .child(
                    div()
                        .text_size(px(16.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(value),
                )
        };
        card.child(match image {
            Some(url) => div()
                .w(px(88.))
                .h(px(64.))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .child(
                    crate::http::pictures::img(url)
                        .w(px(80.))
                        .h(px(52.))
                        .object_fit(ObjectFit::Contain),
                )
                .into_any_element(),
            None => placeholder(Icon::new(IconName::Star)).into_any_element(),
        })
        .child(
            div()
                .flex()
                .flex_col()
                .gap(colors.space(1))
                .min_w_0()
                .child(eyebrow(t("leaderboard.leagues.yourPosition"), cx))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(colors.space(2))
                        .text_size(px(18.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(format!("#{}", entry.rank))
                        .child(div().text_color(colors.subtle).child("\u{b7}"))
                        .child(
                            div()
                                .truncate()
                                .child(tier.unwrap_or_else(|| t("leaderboard.leagues.placed"))),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .gap(colors.space(4))
                        .child(stat(
                            t("leaderboard.column.score"),
                            entry.score.unwrap_or(0).to_string(),
                        ))
                        .child(stat(
                            t("leaderboard.column.games"),
                            entry.games_played.to_string(),
                        )),
                ),
        )
    }

    /// Placed players per tier, grouped by division, the signed-in player's
    /// tier marked.
    fn distribution(&self, cx: &App) -> Option<impl IntoElement> {
        let colors = tokens(cx).clone();
        let tiers = &self.state.tiers;
        if tiers.is_empty() {
            return None;
        }
        let entries = &self.state.season_entries;
        let counts = &self.league.tier_counts;
        let own_tier = self.own_entry().and_then(|entry| entry.division_order);
        let mut groups: Vec<(String, Vec<&LeaderboardTier>)> = Vec::new();
        for tier in tiers {
            match groups
                .iter_mut()
                .find(|(division, _)| *division == tier.division)
            {
                Some((_, group)) => group.push(tier),
                None => groups.push((tier.division.clone(), vec![tier])),
            }
        }
        for (_, group) in &mut groups {
            group.sort_by_key(|tier| tier.division_order);
        }
        groups.sort_by_key(|(_, group)| group.first().map_or(0, |tier| tier.division_order));
        let max = tiers
            .iter()
            .map(|tier| counts.get(&tier.division_order).copied().unwrap_or(0))
            .max()
            .unwrap_or(0)
            .max(1);
        const PLOT: f32 = 96.;
        let placed = t_count("leaderboard.leagues.placedCount", entries.len() as i64);
        let chart = div()
            .id("leaderboard-distribution")
            .role(Role::Image)
            .aria_label(t("leaderboard.leagues.population"))
            .flex()
            .items_end()
            .gap(colors.space(3))
            .children(groups.into_iter().map(|(division, group)| {
                let color = names::division_color(&division, cx);
                let grandmaster = names::is_grandmaster(&division);
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .flex_grow(group.len() as f32)
                    .flex_basis(px(0.))
                    .min_w_0()
                    .gap(colors.space(1))
                    .child(
                        div()
                            .flex()
                            .w_full()
                            .gap(px(3.))
                            .children(group.into_iter().map(|tier| {
                                let count = counts.get(&tier.division_order).copied().unwrap_or(0);
                                let height = if count == 0 {
                                    0.
                                } else {
                                    (count as f32 / max as f32 * 0.86).max(0.04) * PLOT
                                };
                                let name = names::tier_label(&tier.division, &tier.subdivision);
                                let current = own_tier == Some(tier.division_order);
                                let short = if grandmaster {
                                    t("leagues.division.grandmasterShort")
                                } else if tier.subdivision.is_empty() {
                                    name.clone()
                                } else {
                                    tier.subdivision.clone()
                                };
                                div()
                                    .id(("leaderboard-tier", tier.division_order as usize))
                                    .flex()
                                    .flex_col()
                                    .items_center()
                                    .flex_1()
                                    .min_w_0()
                                    .gap(px(2.))
                                    .tooltip(tip(format!("{name}: {count}")))
                                    .child(
                                        div()
                                            .h(px(PLOT + 16.))
                                            .w_full()
                                            .flex()
                                            .flex_col()
                                            .justify_end()
                                            .items_center()
                                            .child(
                                                div()
                                                    .text_size(px(11.))
                                                    .text_color(colors.muted)
                                                    .when(count == 0, |label| label.invisible())
                                                    .child(count.to_string()),
                                            )
                                            .child(
                                                div()
                                                    .w_full()
                                                    .max_w(px(28.))
                                                    .h(px(height))
                                                    .rounded_t(px(3.))
                                                    .bg(color)
                                                    .when(current, |bar| {
                                                        bar.border_2().border_color(colors.text)
                                                    }),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(11.))
                                            .truncate()
                                            .text_color(if current {
                                                colors.text
                                            } else {
                                                colors.muted
                                            })
                                            .child(short),
                                    )
                            })),
                    )
                    .child(
                        div()
                            .text_size(px(11.))
                            .truncate()
                            .text_color(colors.muted)
                            .child(names::division_label(&division)),
                    )
            }));
        Some(
            panel(cx)
                .flex()
                .flex_col()
                .gap(colors.space(2))
                .pt(colors.space(3))
                .px(colors.space(4))
                .pb(colors.space(2))
                .min_w_0()
                .child(
                    div()
                        .flex()
                        .items_baseline()
                        .gap(colors.space(2))
                        .child(
                            div()
                                .text_size(px(13.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(t("leaderboard.leagues.population")),
                        )
                        .child(
                            div()
                                .text_size(px(11.))
                                .text_color(colors.muted)
                                .child(placed),
                        ),
                )
                .child(chart),
        )
    }

    fn league_filters(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = tokens(cx).clone();
        let division = self.league.division.clone();
        let division_choices = divisions(&self.state.tiers);
        let division_label = division.as_deref().map_or_else(
            || t("leaderboard.leagues.allDivisions"),
            names::division_label,
        );
        let view = cx.weak_entity();
        let division_menu = crate::controls::button("leaderboard-division")
            .h(px(32.))
            .w_full()
            .label(division_label)
            .dropdown_caret(true)
            .font_weight(FontWeight::NORMAL)
            .accessible_menu({
                let division = division.clone();
                move |menu, _, _| {
                    let all_view = view.clone();
                    let menu = menu.item(
                        PopupMenuItem::new(t("leaderboard.leagues.allDivisions"))
                            .checked(division.is_none())
                            .on_click(move |_, _, cx| {
                                let _ =
                                    all_view.update(cx, |this, cx| this.choose_division(None, cx));
                            }),
                    );
                    division_choices.iter().fold(menu, |menu, key| {
                        let view = view.clone();
                        let choice = key.clone();
                        menu.item(
                            PopupMenuItem::new(names::division_label(key))
                                .checked(division.as_deref() == Some(key.as_str()))
                                .on_click(move |_, _, cx| {
                                    let _ = view.update(cx, |this, cx| {
                                        this.choose_division(Some(choice.clone()), cx)
                                    });
                                }),
                        )
                    })
                }
            });
        let tiers: Vec<(i32, String)> = division
            .as_deref()
            .map(|division| {
                subdivisions(&self.state.tiers, division)
                    .into_iter()
                    .map(|tier| {
                        let label = if tier.subdivision.is_empty() {
                            names::division_label(&tier.division)
                        } else {
                            tier.subdivision.clone()
                        };
                        (tier.division_order, label)
                    })
                    .collect()
            })
            .unwrap_or_default();
        let subdivision = self.league.subdivision;
        let subdivision_label = subdivision
            .and_then(|order| tiers.iter().find(|(id, _)| *id == order))
            .map_or_else(|| t("leaderboard.leagues.all"), |(_, label)| label.clone());
        let view = cx.weak_entity();
        let subdivision_menu = crate::controls::button("leaderboard-subdivision")
            .h(px(32.))
            .w_full()
            .label(subdivision_label)
            .dropdown_caret(true)
            .font_weight(FontWeight::NORMAL)
            .disabled(tiers.is_empty())
            .accessible_menu(move |menu, _, _| {
                let all_view = view.clone();
                let menu = menu.item(
                    PopupMenuItem::new(t("leaderboard.leagues.all"))
                        .checked(subdivision.is_none())
                        .on_click(move |_, _, cx| {
                            let _ =
                                all_view.update(cx, |this, cx| this.choose_subdivision(None, cx));
                        }),
                );
                tiers.iter().fold(menu, |menu, (order, label)| {
                    let view = view.clone();
                    let order = *order;
                    menu.item(
                        PopupMenuItem::new(label.clone())
                            .checked(subdivision == Some(order))
                            .on_click(move |_, _, cx| {
                                let _ = view.update(cx, |this, cx| {
                                    this.choose_subdivision(Some(order), cx)
                                });
                            }),
                    )
                })
            });
        div()
            .flex()
            .flex_wrap()
            .items_end()
            .gap(colors.space(3))
            .child(
                div().flex_1().min_w(px(190.)).child(field(
                    t("leaderboard.leagues.findPlayer"),
                    Input::new(&self.league.search)
                        .small()
                        .min_h(px(32.))
                        .text_size(crate::text_scale::body())
                        .aria_label(t("leaderboard.leagues.findPlayer")),
                    cx,
                )),
            )
            .child(div().w(px(180.)).child(field(
                t("leaderboard.leagues.division"),
                division_menu,
                cx,
            )))
            .child(div().w(px(140.)).child(field(
                t("leaderboard.leagues.subdivision"),
                subdivision_menu,
                cx,
            )))
    }

    pub(super) fn league_panel(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let colors = tokens(cx).clone();
        let with_details = !super::one_column(window);
        let narrow_header = f32::from(window.viewport_size().width) <= 760.;
        // Stacked, every level takes its content's height and the view
        // scrolls; the table gets a fixed height instead of the rest.
        let stacked = !with_details;
        let season = self.current_season().cloned();
        let status = match &self.state.seasons_status {
            LeaderboardStatus::Loading => {
                Some(empty(t("leaderboard.leagues.loadingSeasons"), cx).into_any_element())
            }
            LeaderboardStatus::Failed { reason } => {
                Some(state_error("leaderboard-seasons-failed", reason, cx).into_any_element())
            }
            LeaderboardStatus::Ready if self.state.seasons.is_empty() => {
                Some(empty(t("leaderboard.leagues.noSeasons"), cx).into_any_element())
            }
            _ => None,
        };
        let header = div()
            .flex()
            .flex_wrap()
            .items_end()
            .justify_between()
            .gap(colors.space(3))
            .border_b_1()
            .border_color(colors.border)
            .when(narrow_header, |header| {
                header.flex_col().items_stretch().flex_nowrap()
            })
            .child(self.league_tabs(narrow_header, cx))
            .children(
                season
                    .as_ref()
                    .map(|season| self.season_toolbar(season, narrow_header, cx)),
            );
        let body = season.map(|season| {
            let results = match &self.state.season_status {
                LeaderboardStatus::Failed { reason } => {
                    state_error("leaderboard-season-failed", reason, cx).into_any_element()
                }
                LeaderboardStatus::Loading if self.league.table.order.is_empty() => {
                    empty(t("leaderboard.leagues.loadingRankings"), cx).into_any_element()
                }
                _ => self.table(TableKind::League, "leaderboard.leagues.empty", cx),
            };
            let loading = self.state.season_status == LeaderboardStatus::Loading;
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_h_0()
                .when(stacked, |this| this.flex_none())
                .gap(colors.space(3))
                .child(
                    div()
                        .flex()
                        .gap(colors.space(3))
                        .when(with_details, |this| {
                            this.mr(px(DETAIL_WIDTH) + colors.space(3))
                        })
                        // `.leaderboard-overview-grid` is one column at 900 px
                        // and below: the placement card above the chart.
                        .when(!with_details, |this| this.flex_col())
                        .child(
                            div()
                                .when(with_details, |this| {
                                    this.flex_grow(0.52).flex_basis(px(0.)).min_w(px(320.))
                                })
                                .child(self.own_card(&season, cx)),
                        )
                        .children(self.distribution(cx).map(|chart| {
                            div()
                                .when(with_details, |this| this.flex_grow(1.48).flex_basis(px(0.)))
                                .min_w_0()
                                .child(chart)
                        })),
                )
                .child(self.league_filters(cx))
                .child(
                    div()
                        .flex()
                        .flex_1()
                        .min_h_0()
                        .when(stacked, |this| this.flex_none())
                        .gap(colors.space(3))
                        .child(
                            panel(cx)
                                .flex()
                                .flex_col()
                                .flex_1()
                                .min_w_0()
                                .min_h_0()
                                .when(stacked, |this| {
                                    this.flex_none().h(px(super::STACKED_TABLE_HEIGHT))
                                })
                                .overflow_hidden()
                                .when(loading, |this| this.opacity(0.6))
                                .child(results),
                        )
                        .when(with_details, |this| {
                            this.child(
                                div()
                                    .w(px(DETAIL_WIDTH))
                                    .flex_none()
                                    .flex()
                                    .flex_col()
                                    .min_h_0()
                                    .child(self.details(TableKind::League, cx)),
                            )
                        })
                        // One column at 900 px and below: the player panel
                        // goes under the table, as `leaderboard.css` does.
                        .when(!with_details, |this| {
                            this.flex_col().child(
                                div()
                                    .flex_none()
                                    .flex()
                                    .flex_col()
                                    .child(self.details(TableKind::League, cx)),
                            )
                        }),
                )
        });
        let tab_index = self
            .state
            .leagues
            .iter()
            .position(|league| Some(league.id) == self.state.selected_league_id);
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .when(stacked, |this| this.flex_none())
            .gap(colors.space(3))
            .child(header)
            .child(
                div()
                    .id("leaderboard-league-body")
                    .role(Role::TabPanel)
                    .aria_label(
                        tab_index
                            .and_then(|index| self.state.leagues.get(index))
                            .map(|league| format::leaderboard_label(&league.technical_name))
                            .unwrap_or_default(),
                    )
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .when(stacked, |this| this.flex_none())
                    .gap(colors.space(3))
                    .children(status)
                    .children(body),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    // `gpui_kit::*` brings GPUI's own `test` attribute; the standard one is meant.
    use std::prelude::rust_2021::test;

    fn tier(division: &str, subdivision: &str, order: i32) -> LeaderboardTier {
        LeaderboardTier {
            division: division.into(),
            subdivision: subdivision.into(),
            division_order: order,
            highest_score: 0,
            image_url: None,
            medium_image_url: None,
        }
    }

    fn placed(player_id: i32, name: &str, order: Option<i32>) -> LeaderboardEntry {
        LeaderboardEntry {
            player_id,
            rank: player_id,
            player_name: name.into(),
            avatar_url: None,
            avatar_tooltip: None,
            score: Some(10),
            rating: None,
            mean: None,
            deviation: None,
            games_played: 3,
            won_games: None,
            update_time: None,
            division: None,
            subdivision: None,
            division_order: order,
            highest_score: None,
            division_image_url: None,
            division_medium_image_url: None,
            returning_player: None,
        }
    }

    #[test]
    fn lists_divisions_and_tiers_highest_first() {
        let tiers = [
            tier("bronze", "I", 1),
            tier("bronze", "II", 2),
            tier("silver", "I", 3),
            tier("silver", "II", 4),
        ];
        assert_eq!(divisions(&tiers), ["silver", "bronze"]);
        let silver: Vec<i32> = subdivisions(&tiers, "silver")
            .iter()
            .map(|tier| tier.division_order)
            .collect();
        assert_eq!(silver, [4, 3]);
    }

    #[test]
    fn filters_by_division_subdivision_and_name() {
        let tiers = [tier("bronze", "I", 1), tier("silver", "I", 3)];
        let entries = [
            placed(1, "Alpha", Some(1)),
            placed(2, "Bravo", Some(3)),
            placed(3, "alphabet", Some(3)),
            placed(4, "Unplaced", None),
        ];
        assert_eq!(
            filter_entries(&entries, &tiers, None, None, ""),
            [0, 1, 2, 3]
        );
        assert_eq!(
            filter_entries(&entries, &tiers, Some("silver"), None, ""),
            [1, 2]
        );
        assert_eq!(filter_entries(&entries, &tiers, None, Some(1), ""), [0]);
        assert_eq!(
            filter_entries(&entries, &tiers, None, None, " ALPHA "),
            [0, 2]
        );
    }

    #[test]
    fn keeps_the_selection_while_listed() {
        assert_eq!(pick_selection(Some(2), &[1, 2], Some(1)), Some(2));
        assert_eq!(pick_selection(Some(9), &[1, 2], Some(2)), Some(2));
        assert_eq!(pick_selection(None, &[1, 2], None), Some(1));
        assert_eq!(pick_selection(Some(1), &[], Some(1)), None);
    }
}
