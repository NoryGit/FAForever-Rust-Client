//! Game statistics tab: end-of-game simulation stats rendered as grouped bar
//! charts across four sub-tabs (Scores, Resources, Units, Build vs loss).
//!
//! Ported from `ui/src/features/replays/analysis/ReplayGameStats.tsx`.

use std::cell::Cell;
use std::collections::HashMap;
use std::rc::Rc;

use faf_domain::state::{ReplayPlayerStats, ReplayResourceStat, ReplayUnitStat};
use gpui_kit::component::plot::label::{truncate_text_to_width, PlotLabel, Text as PlotText};
use gpui_kit::prelude::*;
use gpui_kit::*;

use crate::i18n::{t, t_args};
use crate::theme::{tokens, Tokens};

use super::model::{axis_label, stat_label_key, unit_category_token, UNIT_CATEGORIES};
use super::{chart_frame, ReplayInsightsDialog};

const NORMAL_HEIGHT: f32 = 264.;
const ZOOMED_HEIGHT: f32 = 420.;
const PAD_LEFT: f32 = 64.;
const PAD_RIGHT: f32 = 16.;
const PAD_TOP: f32 = 22.;
const PAD_BOTTOM: f32 = 40.;
const MAX_BAR_WIDTH: f32 = 46.;
const MAX_SLOT_WIDTH: f32 = 210.;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) enum StatsTab {
    #[default]
    Scores,
    Resources,
    Units,
    Balance,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum BarTone {
    Built,
    Lost,
    Kills,
    Extra,
}

#[derive(Clone)]
pub(super) struct BarSpec {
    pub label: String,
    pub value: f64,
    pub tone: BarTone,
    /// Optional `tokens.css` colour token name (without `--color-`), used on
    /// the Units tab where twelve categories stand side by side.
    pub token: Option<&'static str>,
}

impl BarSpec {
    fn color(&self, colors: &Tokens) -> Hsla {
        if let Some(token) = self.token {
            return colors.color(token);
        }
        match self.tone {
            BarTone::Built => colors.color("faction-uef"),
            BarTone::Lost => colors.error,
            BarTone::Kills => colors.ok,
            BarTone::Extra => colors.color("league-diamond"),
        }
    }
}

#[derive(Clone)]
pub(super) struct BarChartSpec {
    pub id: String,
    pub title: String,
    pub players: Vec<String>,
    pub groups: Vec<Vec<BarSpec>>,
}

#[derive(Default)]
pub(super) struct GameStatsState {
    pub tab: StatsTab,
    bounds: HashMap<String, Rc<Cell<Option<Bounds<Pixels>>>>>,
    hovered: HashMap<String, (usize, usize)>,
}

impl GameStatsState {
    fn bounds_cell(&mut self, id: &str) -> Rc<Cell<Option<Bounds<Pixels>>>> {
        self.bounds
            .entry(id.to_owned())
            .or_insert_with(|| Rc::new(Cell::new(None)))
            .clone()
    }
}

fn find_resource<'a>(player: &'a ReplayPlayerStats, key: &str) -> Option<&'a ReplayResourceStat> {
    player.resources.iter().find(|entry| entry.resource == key)
}

fn find_unit<'a>(player: &'a ReplayPlayerStats, category: &str) -> Option<&'a ReplayUnitStat> {
    player.units.iter().find(|entry| entry.category == category)
}

fn stat_label(key: &str) -> String {
    stat_label_key(key).map(t).unwrap_or_else(|| key.to_owned())
}

pub(super) fn charts_for_tab(tab: StatsTab, stats: &[ReplayPlayerStats]) -> Vec<BarChartSpec> {
    let players: Vec<String> = stats.iter().map(|p| p.name.clone()).collect();
    let built = t("replays.insights.built");
    let lost = t("replays.insights.lost");
    let kills = t("replays.insights.kills");

    match tab {
        StatsTab::Scores => vec![BarChartSpec {
            id: "scores".into(),
            title: t("replays.insights.playerScores"),
            players,
            groups: stats
                .iter()
                .map(|player| {
                    vec![BarSpec {
                        label: t("replays.insights.score"),
                        value: f64::from(player.score),
                        tone: BarTone::Built,
                        token: None,
                    }]
                })
                .collect(),
        }],
        StatsTab::Resources => {
            let mut charts = Vec::with_capacity(4);
            for kind in ["mass", "energy"] {
                let in_key = format!("{kind}in");
                let out_key = format!("{kind}out");
                charts.push(BarChartSpec {
                    id: format!("resource-{kind}"),
                    title: t(if kind == "mass" {
                        "replays.insights.mass"
                    } else {
                        "replays.insights.energy"
                    }),
                    players: players.clone(),
                    groups: stats
                        .iter()
                        .map(|player| {
                            vec![
                                BarSpec {
                                    label: t("replays.insights.collected"),
                                    value: f64::from(
                                        find_resource(player, &in_key).map_or(0, |r| r.total),
                                    ),
                                    tone: BarTone::Built,
                                    token: None,
                                },
                                BarSpec {
                                    label: t("replays.insights.spent"),
                                    value: f64::from(
                                        find_resource(player, &out_key).map_or(0, |r| r.total),
                                    ),
                                    tone: BarTone::Lost,
                                    token: None,
                                },
                                BarSpec {
                                    label: t("replays.insights.wasted"),
                                    value: f64::from(
                                        find_resource(player, &out_key).map_or(0, |r| r.excess),
                                    ),
                                    tone: BarTone::Kills,
                                    token: None,
                                },
                            ]
                        })
                        .collect(),
                });
            }
            for kind in ["mass", "energy"] {
                let in_key = format!("{kind}in");
                charts.push(BarChartSpec {
                    id: format!("breakdown-{kind}"),
                    title: t(if kind == "mass" {
                        "replays.insights.massBreakdown"
                    } else {
                        "replays.insights.energyBreakdown"
                    }),
                    players: players.clone(),
                    groups: stats
                        .iter()
                        .map(|player| {
                            let income = find_resource(player, &in_key);
                            let total = income.map_or(0, |r| r.total);
                            let reclaimed = income.map_or(0, |r| r.reclaimed);
                            vec![
                                BarSpec {
                                    label: t("replays.insights.produced"),
                                    value: f64::from((total - reclaimed).max(0)),
                                    tone: BarTone::Built,
                                    token: None,
                                },
                                BarSpec {
                                    label: t("replays.insights.reclaimed"),
                                    value: f64::from(reclaimed),
                                    tone: BarTone::Extra,
                                    token: None,
                                },
                            ]
                        })
                        .collect(),
                });
            }
            charts
        }
        StatsTab::Units => [("built", &built), ("lost", &lost), ("kills", &kills)]
            .into_iter()
            .map(|(metric, metric_label)| BarChartSpec {
                id: format!("units-{metric}"),
                title: t_args("replays.insights.unitsBy", &[("metric", metric_label)]),
                players: players.clone(),
                groups: stats
                    .iter()
                    .map(|player| {
                        UNIT_CATEGORIES
                            .into_iter()
                            .filter_map(|category| {
                                let entry = find_unit(player, category)?;
                                let value = match metric {
                                    "built" => entry.built,
                                    "lost" => entry.lost,
                                    _ => entry.kills,
                                };
                                Some(BarSpec {
                                    label: stat_label(category),
                                    value: f64::from(value),
                                    tone: BarTone::Extra,
                                    token: unit_category_token(category),
                                })
                            })
                            .collect()
                    })
                    .collect(),
            })
            .collect(),
        StatsTab::Balance => {
            let mut charts: Vec<BarChartSpec> = ["mass", "energy", "count"]
                .into_iter()
                .map(|measure| {
                    let measure_label = stat_label(measure);
                    BarChartSpec {
                        id: format!("balance-{measure}"),
                        title: t_args(
                            "replays.insights.buildVsLoss",
                            &[("measure", &measure_label)],
                        ),
                        players: players.clone(),
                        groups: stats
                            .iter()
                            .map(|player| {
                                let pick = |totals: &faf_domain::state::ReplayTotals| match measure
                                {
                                    "mass" => totals.mass,
                                    "energy" => totals.energy,
                                    _ => totals.count,
                                };
                                vec![
                                    BarSpec {
                                        label: built.clone(),
                                        value: f64::from(pick(&player.built)),
                                        tone: BarTone::Built,
                                        token: None,
                                    },
                                    BarSpec {
                                        label: lost.clone(),
                                        value: f64::from(pick(&player.lost)),
                                        tone: BarTone::Lost,
                                        token: None,
                                    },
                                    BarSpec {
                                        label: kills.clone(),
                                        value: f64::from(pick(&player.kills)),
                                        tone: BarTone::Kills,
                                        token: None,
                                    },
                                ]
                            })
                            .collect(),
                    }
                })
                .collect();
            charts.push(BarChartSpec {
                id: "kd".into(),
                title: t("replays.insights.killDeath"),
                players,
                groups: stats
                    .iter()
                    .map(|player| {
                        vec![BarSpec {
                            label: t("replays.insights.ratio"),
                            value: f64::from(player.kills.count)
                                / f64::from(player.lost.count.max(1)),
                            tone: BarTone::Built,
                            token: None,
                        }]
                    })
                    .collect(),
            });
            charts
        }
    }
}

pub(super) fn find_chart_by_id(id: &str, stats: &[ReplayPlayerStats]) -> Option<BarChartSpec> {
    for tab in [
        StatsTab::Scores,
        StatsTab::Resources,
        StatsTab::Units,
        StatsTab::Balance,
    ] {
        if let Some(chart) = charts_for_tab(tab, stats).into_iter().find(|c| c.id == id) {
            return Some(chart);
        }
    }
    None
}

impl ReplayInsightsDialog {
    pub(super) fn render_game_stats(
        &mut self,
        stats: &[ReplayPlayerStats],
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let colors = tokens(cx).clone();
        if stats.is_empty() {
            return div()
                .py(colors.space(4))
                .text_color(colors.muted)
                .child(t("replays.insights.noGameStats"))
                .into_any_element();
        }

        let active_tab = self.game_stats.tab;
        let sub_tabs = [
            (StatsTab::Scores, "replays.insights.scores"),
            (StatsTab::Resources, "replays.insights.resources"),
            (StatsTab::Units, "replays.insights.units"),
            (StatsTab::Balance, "replays.insights.balance"),
        ];
        let order: Vec<StatsTab> = sub_tabs.iter().map(|(tab, _)| *tab).collect();

        let tab_bar = div()
            .id("replay-stats-tabs")
            .role(Role::TabList)
            .aria_label(t("replays.insights.statsTabsAria"))
            .flex()
            .flex_none()
            .gap(px(4.))
            .overflow_x_hidden()
            .border_b_1()
            .border_color(colors.border)
            .children(sub_tabs.into_iter().enumerate().map(|(ix, (tab, key))| {
                let focus = self.stats_tab_focus[ix.min(self.stats_tab_focus.len() - 1)].clone();
                let next_focus = self.stats_tab_focus.clone();
                let order = order.clone();
                super::section_tab(
                    ("stats-subtab", ix),
                    t(key),
                    active_tab == tab,
                    &focus,
                    &colors,
                )
                .on_click(cx.listener(move |dialog, _, _, cx| {
                    dialog.game_stats.tab = tab;
                    cx.notify();
                }))
                .on_key_down(
                    cx.listener(move |dialog, event: &KeyDownEvent, window, cx| {
                        let Some(next) = crate::tab_keys::tab_key_target(event, ix, order.len())
                        else {
                            return;
                        };
                        if let Some(handle) = next_focus.get(next) {
                            handle.focus(window, cx);
                        }
                        dialog.game_stats.tab = order[next];
                        cx.notify();
                        cx.stop_propagation();
                    }),
                )
                .child(t(key))
            }));

        let charts = charts_for_tab(active_tab, stats);
        let rendered_charts: Vec<AnyElement> = charts
            .into_iter()
            .map(|spec| self.render_bar_chart(&spec, false, cx))
            .collect();

        div()
            .flex()
            .flex_col()
            .gap(colors.space(3))
            .child(tab_bar)
            .children(rendered_charts)
            .into_any_element()
    }

    pub(super) fn render_bar_chart(
        &mut self,
        spec: &BarChartSpec,
        zoomed: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let colors = tokens(cx).clone();
        let height = if zoomed { ZOOMED_HEIGHT } else { NORMAL_HEIGHT };
        let chart_key = if zoomed {
            format!("{}-zoom", spec.id)
        } else {
            spec.id.clone()
        };
        let bounds_cell = self.game_stats.bounds_cell(&chart_key);
        let hovered = self.game_stats.hovered.get(&chart_key).copied();

        let peak = spec
            .groups
            .iter()
            .flat_map(|bars| bars.iter())
            .map(|bar| bar.value)
            .fold(0.0_f64, f64::max);

        let plot_h = (height - PAD_TOP - PAD_BOTTOM).max(1.0);
        let baseline = PAD_TOP + plot_h;
        let player_count = spec.players.len().max(1) as f32;
        let bar_count = spec.groups.first().map_or(1, |bars| bars.len().max(1)) as f32;

        let y_of = |value: f64| -> f32 {
            if peak > 0.0 {
                baseline - ((value / peak) as f32) * plot_h
            } else {
                baseline
            }
        };
        let grid_values: Vec<f64> = [0.0, 0.25, 0.5, 0.75, 1.0]
            .into_iter()
            .map(|share| peak * share)
            .collect();

        // Build paint payload.
        let painted_groups: Vec<Vec<(f64, Hsla)>> = spec
            .groups
            .iter()
            .map(|bars| {
                bars.iter()
                    .map(|bar| (bar.value, bar.color(&colors)))
                    .collect()
            })
            .collect();
        let player_names = spec.players.clone();
        let grid_for_paint = grid_values.clone();
        let paint_colors = colors.clone();
        let bounds_for_paint = bounds_cell.clone();

        let plot_canvas = canvas(
            move |bounds, _, _| bounds_for_paint.set(Some(bounds)),
            move |bounds, _, window, cx| {
                let width = f32::from(bounds.size.width).max(PAD_LEFT + PAD_RIGHT + 1.0);
                let plot_w = width - PAD_LEFT - PAD_RIGHT;
                let plot_h = (height - PAD_TOP - PAD_BOTTOM).max(1.0);
                let baseline = PAD_TOP + plot_h;
                let slot = (plot_w / player_count).min(MAX_SLOT_WIDTH);
                let band_left = PAD_LEFT + (plot_w - slot * player_count) / 2.0;
                let bar_width = ((slot * 0.8) / bar_count).min(MAX_BAR_WIDTH);
                let group_width = bar_width * bar_count;
                let origin = bounds.origin;
                let at = |x: f32, y: f32| point(origin.x + px(x), origin.y + px(y));
                let y_of = |value: f64| -> f32 {
                    if peak > 0.0 {
                        baseline - ((value / peak) as f32) * plot_h
                    } else {
                        baseline
                    }
                };

                for &value in &grid_for_paint {
                    let y = y_of(value);
                    window.paint_quad(fill(
                        Bounds::new(at(PAD_LEFT, y), size(px(plot_w), px(1.0))),
                        paint_colors.border,
                    ));
                }

                let mut labels: Vec<PlotText> = Vec::new();
                for (p_ix, bars) in painted_groups.iter().enumerate() {
                    let left = band_left + slot * p_ix as f32 + (slot - group_width) / 2.0;
                    for (b_ix, &(value, color)) in bars.iter().enumerate() {
                        let top = y_of(value);
                        let h = (baseline - top).max(0.0);
                        let w = (bar_width - 2.0).max(1.0);
                        let bx = left + bar_width * b_ix as f32;
                        let is_hot = hovered == Some((p_ix, b_ix));
                        let fill_color = match hovered {
                            Some(_) if !is_hot => color.opacity(0.45),
                            _ => color,
                        };
                        if h > 0.0 {
                            window.paint_quad(fill(
                                Bounds::new(at(bx, top), size(px(w), px(h))),
                                fill_color,
                            ));
                            if bar_width > 26.0 {
                                labels.push(
                                    PlotText::new(
                                        axis_label(value, peak),
                                        point(px(bx + w / 2.0), px((top - 15.0).max(2.0))),
                                        paint_colors.muted,
                                    )
                                    .font_size(px(11.))
                                    .align(TextAlign::Center),
                                );
                            }
                        }
                    }
                    if let Some(name) = player_names.get(p_ix) {
                        let fitted = truncate_text_to_width(
                            &SharedString::from(name.clone()),
                            px(12.),
                            (slot - 8.0).max(24.0),
                            window,
                        );
                        labels.push(
                            PlotText::new(
                                fitted,
                                point(
                                    px(band_left + slot * (p_ix as f32 + 0.5)),
                                    px(baseline + 10.0),
                                ),
                                paint_colors.text,
                            )
                            .font_size(px(12.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .align(TextAlign::Center),
                        );
                    }
                }
                PlotLabel::new(labels).paint(&bounds, window, cx);
            },
        )
        .absolute()
        .inset_0();

        let y_labels = grid_values.iter().map(|&value| {
            div()
                .absolute()
                .left_0()
                .w(px(PAD_LEFT - 8.0))
                .top(px(y_of(value) - 7.0))
                .flex()
                .justify_end()
                .text_size(px(11.))
                .text_color(colors.muted)
                .whitespace_nowrap()
                .child(axis_label(value, peak))
        });

        // Accessible summary of the chart.
        let top_player = spec
            .players
            .iter()
            .zip(spec.groups.iter())
            .max_by(|(_, a), (_, b)| {
                let a_max = a.iter().map(|bar| bar.value).fold(0.0_f64, f64::max);
                let b_max = b.iter().map(|bar| bar.value).fold(0.0_f64, f64::max);
                a_max.total_cmp(&b_max)
            })
            .map(|(name, _)| name.as_str())
            .unwrap_or("");
        let summary = format!(
            "{}: {} players, highest {} ({})",
            spec.title,
            spec.players.len(),
            top_player,
            axis_label(peak, peak)
        );

        let hover_key_move = chart_key.clone();
        let hover_key_exit = chart_key.clone();
        let num_players = spec.players.len();
        let group_lens: Vec<usize> = spec.groups.iter().map(Vec::len).collect();

        let plot_box = div()
            .id(SharedString::from(format!("stats-plot-{chart_key}")))
            .role(Role::Image)
            .aria_label(summary)
            .relative()
            .w_full()
            .h(px(height))
            .bg(colors.bg)
            .border_1()
            .border_color(colors.border)
            .rounded(colors.radius("md"))
            .overflow_hidden()
            .child(plot_canvas)
            .children(y_labels)
            .on_mouse_move(cx.listener(move |dialog, event: &MouseMoveEvent, _, cx| {
                let Some(bounds) = dialog
                    .game_stats
                    .bounds
                    .get(&hover_key_move)
                    .and_then(|c| c.get())
                else {
                    return;
                };
                let width = f32::from(bounds.size.width).max(PAD_LEFT + PAD_RIGHT + 1.0);
                let plot_w = width - PAD_LEFT - PAD_RIGHT;
                let slot = (plot_w / num_players.max(1) as f32).min(MAX_SLOT_WIDTH);
                let band_left = PAD_LEFT + (plot_w - slot * num_players.max(1) as f32) / 2.0;
                let lx = f32::from(event.position.x - bounds.origin.x);
                let ly = f32::from(event.position.y - bounds.origin.y);
                let hit = if ly >= PAD_TOP && ly <= height - PAD_BOTTOM && lx >= band_left {
                    let p_ix = ((lx - band_left) / slot).floor() as isize;
                    if p_ix >= 0 && (p_ix as usize) < num_players {
                        let p_ix = p_ix as usize;
                        let count = group_lens.get(p_ix).copied().unwrap_or(0);
                        if count > 0 {
                            let bw = ((slot * 0.8) / count as f32).min(MAX_BAR_WIDTH);
                            let gw = bw * count as f32;
                            let left = band_left + slot * p_ix as f32 + (slot - gw) / 2.0;
                            let b_ix = ((lx - left) / bw).floor() as isize;
                            if b_ix >= 0 && (b_ix as usize) < count {
                                Some((p_ix, b_ix as usize))
                            } else {
                                None
                            }
                        } else {
                            None
                        }
                    } else {
                        None
                    }
                } else {
                    None
                };
                let current = dialog.game_stats.hovered.get(&hover_key_move).copied();
                if current != hit {
                    match hit {
                        Some(pair) => {
                            dialog
                                .game_stats
                                .hovered
                                .insert(hover_key_move.clone(), pair);
                        }
                        None => {
                            dialog.game_stats.hovered.remove(&hover_key_move);
                        }
                    }
                    cx.notify();
                }
            }))
            .on_hover(cx.listener(move |dialog, is_hovered: &bool, _, cx| {
                if !*is_hovered && dialog.game_stats.hovered.remove(&hover_key_exit).is_some() {
                    cx.notify();
                }
            }));

        // Optional hovered bar readout + multi-bar legend.
        let hover_line = hovered.and_then(|(p_ix, b_ix)| {
            let player = spec.players.get(p_ix)?;
            let bar = spec.groups.get(p_ix)?.get(b_ix)?;
            let value_text = if peak < 10.0 {
                format!("{:.2}", bar.value)
            } else {
                crate::views::leaderboard::format::number(bar.value.round() as i64)
            };
            Some(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .text_size(px(12.))
                    .child(div().size(px(9.)).rounded(px(2.)).bg(bar.color(&colors)))
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(format!("{player} · {}", bar.label)),
                    )
                    .child(div().text_color(colors.muted).child(value_text)),
            )
        });

        let legend_items = spec
            .groups
            .first()
            .filter(|bars| bars.len() > 1)
            .map(|bars| {
                div()
                    .flex()
                    .flex_wrap()
                    .gap_x(colors.space(3))
                    .gap_y(colors.space(1))
                    .children(bars.iter().map(|bar| {
                        div()
                            .flex()
                            .items_center()
                            .gap(px(5.))
                            .text_size(px(11.))
                            .text_color(colors.muted)
                            .child(div().size(px(9.)).rounded(px(2.)).bg(bar.color(&colors)))
                            .child(bar.label.clone())
                    }))
            });

        let footer = (legend_items.is_some() || hover_line.is_some()).then(|| {
            div()
                .flex()
                .flex_col()
                .gap(colors.space(1))
                .children(hover_line)
                .children(legend_items)
                .into_any_element()
        });

        let chart_id = spec.id.clone();
        chart_frame(
            SharedString::from(format!("stats-frame-{chart_key}")),
            spec.title.clone(),
            (
                zoomed,
                !zoomed && self.enlarged == Some(super::EnlargedChart::Stats(chart_id.clone())),
            ),
            Some(cx.listener(move |dialog, _, window, cx| {
                dialog.open_enlarged_chart(
                    super::EnlargedChart::Stats(chart_id.clone()),
                    window,
                    cx,
                );
            })),
            plot_box.into_any_element(),
            footer,
            cx,
        )
        .into_any_element()
    }
}
