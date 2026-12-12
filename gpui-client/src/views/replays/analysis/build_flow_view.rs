//! Build order comparison and per-builder lane flow diagram.
//!
//! Ported from `ui/src/features/replays/analysis/ReplayBuildOrderPane.tsx` and
//! `ReplayBuildFlow.tsx`.

use std::collections::{BTreeMap, HashMap};
use std::rc::Rc;
use std::sync::Arc;

use faf_domain::protocol::unit_history::{UnitKind, UnitSummary};
use faf_domain::state::ReplayAnalysis;
use gpui_kit::component::button::ButtonVariants;
use gpui_kit::component::Selectable;
use gpui_kit::prelude::*;
use gpui_kit::*;

use crate::i18n::{t, t_args};
use crate::theme::{icon, tokens};

use super::build_order::{
    build_entries, build_flow, default_pair, enhancement_words, flow_span, is_enhancement_removal,
    milestone_ticks, unit_catalogue, FlowLane, FlowNode, LaneKind, MilestoneId, UnitCatalogue,
    MILESTONES,
};
use super::icons::icon_chain;
use super::model::{analysed_players, format_game_time, player_color_hsla, TICKS_PER_SECOND};
use super::{select_dropdown, ReplayInsightsDialog};

const MINUTE_TICKS: u32 = 60 * TICKS_PER_SECOND;
const ROW_H: f32 = 54.;
const TOP: f32 = 22.;
const LABEL_W: f32 = 108.;
const NODE_R: f32 = 14.;
const ICON_SIZE: f32 = 20.;
const PAD_R: f32 = 24.;
const CHAR_W: f32 = 6.2;
const LABEL_MAX: f32 = 96.;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) enum WindowChoice {
    #[default]
    Min5,
    Min10,
    Min20,
    All,
}

impl WindowChoice {
    const ALL: [Self; 4] = [Self::Min5, Self::Min10, Self::Min20, Self::All];

    fn ticks(self, span: u32) -> u32 {
        match self {
            Self::Min5 => (5 * MINUTE_TICKS).min(span),
            Self::Min10 => (10 * MINUTE_TICKS).min(span),
            Self::Min20 => (20 * MINUTE_TICKS).min(span),
            Self::All => span,
        }
    }

    fn label(self) -> String {
        match self {
            Self::Min5 => t_args("replays.buildOrder.windowMinutes", &[("minutes", "5")]),
            Self::Min10 => t_args("replays.buildOrder.windowMinutes", &[("minutes", "10")]),
            Self::Min20 => t_args("replays.buildOrder.windowMinutes", &[("minutes", "20")]),
            Self::All => t("replays.buildOrder.windowAll"),
        }
    }
}

type PlayerBuildSide = (
    super::model::AnalysedPlayer,
    BTreeMap<MilestoneId, Option<u32>>,
    Rc<Vec<FlowLane>>,
);

#[derive(Default)]
pub(super) struct BuildOrderState {
    source_key: Option<String>,
    analysis: std::sync::Weak<ReplayAnalysis>,
    units: std::rc::Weak<Vec<UnitSummary>>,
    catalogue: Rc<UnitCatalogue>,
    players: Vec<super::model::AnalysedPlayer>,
    sides: HashMap<i32, PlayerBuildSide>,
    pub pair: Option<(i32, i32)>,
    pub window_choice: WindowChoice,
    /// `(player_source, lane_id)` currently hovered.
    pub hovered_lane: Option<(i32, i32)>,
    /// `(player_source, tooltip_summary)` for the currently hovered build node.
    pub hovered_node: Option<(i32, String)>,
}

impl BuildOrderState {
    fn sync(&mut self, analysis: &Arc<ReplayAnalysis>, units: &Rc<Vec<UnitSummary>>) {
        // Both inputs get fresh allocations on replacement, even for the same replay key.
        if !self.units.ptr_eq(&Rc::downgrade(units)) {
            self.units = Rc::downgrade(units);
            self.catalogue = Rc::new(unit_catalogue(units));
            self.sides.clear();
        }
        if !self.analysis.ptr_eq(&Arc::downgrade(analysis)) {
            self.analysis = Arc::downgrade(analysis);
            self.players = analysed_players(analysis);
            self.sides.clear();
            if self.source_key.as_deref() != Some(&analysis.key) {
                self.pair = default_pair(&self.players);
                self.hovered_lane = None;
                self.hovered_node = None;
                self.source_key = Some(analysis.key.clone());
            }
        }
    }

    fn side(&mut self, analysis: &ReplayAnalysis, source: i32) -> PlayerBuildSide {
        let player = self
            .players
            .iter()
            .find(|p| p.source == source)
            .unwrap_or(&self.players[0]);
        self.sides
            .entry(player.source)
            .or_insert_with(|| {
                let entries =
                    build_entries(&analysis.orders, &analysis.queue_changes, player.source);
                let milestones = milestone_ticks(&entries, &self.catalogue);
                let lanes = build_flow(
                    &analysis.orders,
                    &analysis.queue_changes,
                    player.source,
                    player.faction,
                    &self.catalogue,
                );
                (player.clone(), milestones, Rc::new(lanes))
            })
            .clone()
    }
}

fn lane_name(lane: &FlowLane) -> String {
    match lane.kind {
        LaneKind::Acu => t("replays.buildOrder.lane.acu"),
        LaneKind::Engineer => t_args(
            "replays.buildOrder.lane.engineer",
            &[("index", &lane.index.to_string())],
        ),
        LaneKind::Upgrades => t("replays.buildOrder.lane.upgrades"),
        LaneKind::Factory => {
            let key = match lane.layer {
                Some(UnitKind::Air) => "replays.buildOrder.lane.airFactory",
                Some(UnitKind::Naval) => "replays.buildOrder.lane.navalFactory",
                _ => "replays.buildOrder.lane.landFactory",
            };
            t_args(key, &[("index", &lane.index.to_string())])
        }
    }
}

fn node_name(node: &FlowNode, catalogue: &UnitCatalogue) -> String {
    if let Some(enhancement) = &node.enhancement {
        let key = if is_enhancement_removal(enhancement) {
            "replays.buildOrder.enhancementRemoved"
        } else {
            "replays.buildOrder.enhancement"
        };
        return t_args(key, &[("name", &enhancement_words(enhancement))]);
    }
    let Some(unit_id) = &node.unit else {
        return String::new();
    };
    let Some(unit) = catalogue.get(unit_id) else {
        return unit_id.clone();
    };
    if let Some(name) = unit.name.as_deref().filter(|s| !s.is_empty()) {
        return name.to_owned();
    }
    if let Some(desc) = unit.description.as_deref().filter(|s| !s.is_empty()) {
        if let Some(tech) = unit.tech.filter(|&tech| tech > 1 && tech < 4) {
            return format!("{desc} (T{tech})");
        }
        return desc.to_owned();
    }
    unit.id.clone()
}

fn node_tooltip(node: &FlowNode, name: &str) -> String {
    if node.cancelled {
        t_args(
            "replays.buildOrder.nodeCancelled",
            &[("name", name), ("time", &format_game_time(node.ordered))],
        )
    } else if let Some(end) = node.end {
        t_args(
            "replays.buildOrder.nodeSpan",
            &[
                ("name", name),
                ("start", &format_game_time(node.start)),
                ("end", &format_game_time(end)),
            ],
        )
    } else {
        t_args(
            "replays.buildOrder.nodeAt",
            &[("name", name), ("time", &format_game_time(node.start))],
        )
    }
}

fn truncate_chars(text: &str, max_chars: usize) -> String {
    let count = text.chars().count();
    if count <= max_chars {
        return text.to_owned();
    }
    let mut out: String = text.chars().take(max_chars.saturating_sub(1)).collect();
    out.push('…');
    out
}

impl ReplayInsightsDialog {
    pub(super) fn render_build_order(
        &mut self,
        analysis: &Arc<ReplayAnalysis>,
        units: &Rc<Vec<UnitSummary>>,
        game_path: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.build_order.sync(analysis, units);
        let colors = tokens(cx).clone();
        let Some((first_src, second_src)) = self.build_order.pair else {
            return div()
                .py(colors.space(4))
                .text_color(colors.muted)
                .child(t("replays.buildOrder.noPlayers"))
                .into_any_element();
        };
        if self.build_order.players.is_empty() {
            return div()
                .py(colors.space(4))
                .text_color(colors.muted)
                .child(t("replays.buildOrder.noPlayers"))
                .into_any_element();
        }

        let catalogue = self.build_order.catalogue.clone();
        let known_catalogue = !catalogue.is_empty();
        let sides = [first_src, second_src].map(|source| self.build_order.side(analysis, source));
        let players = &self.build_order.players;
        let player_choices: Vec<(i32, String)> = players
            .iter()
            .map(|player| (player.source, player.name.clone()))
            .collect();

        let pickers =
            div()
                .flex()
                .flex_wrap()
                .gap(colors.space(3))
                .children(sides.iter().enumerate().map(|(side_ix, (player, _, _))| {
                    let weak = cx.weak_entity();
                    let label = t(if side_ix == 0 {
                        "replays.buildOrder.firstPlayer"
                    } else {
                        "replays.buildOrder.secondPlayer"
                    });
                    div()
                        .flex()
                        .items_center()
                        .gap(colors.space(2))
                        .child(
                            div()
                                .size(px(10.))
                                .rounded(px(2.))
                                .bg(player_color_hsla(player.color_index))
                                .border_1()
                                .border_color(colors.border_strong),
                        )
                        .child(
                            div()
                                .text_size(px(12.))
                                .text_color(colors.muted)
                                .child(label.clone()),
                        )
                        .child(select_dropdown(
                            ("bo-player-pick", side_ix),
                            label,
                            player.source,
                            player_choices.clone(),
                            move |chosen, _, cx| {
                                let _ = weak.update(cx, |dialog, cx| {
                                    if let Some((a, b)) = dialog.build_order.pair {
                                        dialog.build_order.pair = Some(if side_ix == 0 {
                                            (chosen, b)
                                        } else {
                                            (a, chosen)
                                        });
                                        cx.notify();
                                    }
                                });
                            },
                        ))
                }));

        let milestones_table = self.render_milestones_table(&sides, cx);

        let max_lane_span = sides
            .iter()
            .map(|(_, _, lanes)| flow_span(lanes, 0))
            .max()
            .unwrap_or(0);
        let span = (5 * MINUTE_TICKS).max(if analysis.ticks > 0 {
            analysis.ticks
        } else {
            max_lane_span
        });
        let visible_window = self.build_order.window_choice.ticks(span).max(1);
        let frame_width = (f32::from(window.viewport_size().width) - 140.0).clamp(520.0, 1280.0);

        let window_controls = div()
            .id("bo-window-group")
            .role(Role::Group)
            .aria_label(t("replays.buildOrder.windowAria"))
            .flex()
            .gap(px(4.))
            .children(WindowChoice::ALL.into_iter().map(|choice| {
                let selected = self.build_order.window_choice == choice;
                crate::controls::button(("bo-window", choice as usize))
                    .ghost()
                    .h(px(28.))
                    .selected(selected)
                    .toggled(selected)
                    .label(choice.label())
                    .on_click(cx.listener(move |dialog, _, _, cx| {
                        dialog.build_order.window_choice = choice;
                        cx.notify();
                    }))
            }));

        let flow_sections: Vec<AnyElement> = sides
            .iter()
            .enumerate()
            .map(|(side_ix, (player, _, lanes))| {
                let hovered_note = self
                    .build_order
                    .hovered_node
                    .as_ref()
                    .filter(|(src, _)| *src == player.source)
                    .map(|(_, note)| note.clone());
                div()
                    .flex()
                    .flex_col()
                    .gap(colors.space(2))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(colors.space(2))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(colors.space(2))
                                    .child(
                                        div()
                                            .size(px(10.))
                                            .rounded(px(2.))
                                            .bg(player_color_hsla(player.color_index))
                                            .border_1()
                                            .border_color(colors.border_strong),
                                    )
                                    .child(
                                        div()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_size(px(13.))
                                            .child(player.name.clone()),
                                    ),
                            )
                            .children(hovered_note.map(|note| {
                                div()
                                    .text_size(px(12.))
                                    .text_color(colors.muted)
                                    .truncate()
                                    .child(note)
                            })),
                    )
                    .child(if lanes.is_empty() {
                        div()
                            .text_size(px(12.))
                            .text_color(colors.muted)
                            .child(t("replays.buildOrder.nothingBuilt"))
                            .into_any_element()
                    } else {
                        self.render_flow_diagram(
                            side_ix,
                            player.source,
                            &player.name,
                            lanes,
                            span,
                            visible_window,
                            frame_width,
                            &catalogue,
                            game_path,
                            cx,
                        )
                    })
                    .into_any_element()
            })
            .collect();

        div()
            .flex()
            .flex_col()
            .gap(colors.space(3))
            .child(pickers)
            .when(!known_catalogue, |node| {
                node.child(info_note("alert", t("replays.buildOrder.noUnitList"), cx))
            })
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_size(px(13.))
                    .child(t("replays.buildOrder.opening")),
            )
            .child(info_note(
                "info",
                t("replays.buildOrder.ordersNotCompletions"),
                cx,
            ))
            .child(milestones_table)
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(colors.space(2))
                    .pt(colors.space(1))
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_size(px(13.))
                            .child(t("replays.buildOrder.lanes")),
                    )
                    .child(window_controls),
            )
            .child(info_note("info", t("replays.buildOrder.estimated"), cx))
            .children(flow_sections)
            .into_any_element()
    }

    fn render_milestones_table(&self, sides: &[PlayerBuildSide], cx: &App) -> Div {
        let colors = tokens(cx);
        let ok_text = colors.color("ok-text");
        let header = div()
            .flex()
            .items_center()
            .px(colors.space(2))
            .py(px(6.))
            .bg(colors.surface_hover)
            .border_b_1()
            .border_color(colors.border)
            .text_size(px(12.))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(colors.muted)
            .child(div().flex_1().child(t("replays.buildOrder.milestone")))
            .children(
                sides
                    .iter()
                    .map(|(player, _, _)| div().w(px(150.)).truncate().child(player.name.clone())),
            );

        let rows = MILESTONES.into_iter().enumerate().map(|(row_ix, id)| {
            let ticks: Vec<Option<u32>> = sides
                .iter()
                .map(|(_, milestones, _)| milestones.get(&id).copied().flatten())
                .collect();
            let first = match (
                ticks.first().copied().flatten(),
                ticks.get(1).copied().flatten(),
            ) {
                (Some(a), Some(b)) if a != b => Some(a.min(b)),
                _ => None,
            };
            div()
                .flex()
                .items_center()
                .px(colors.space(2))
                .py(px(5.))
                .when(row_ix + 1 < MILESTONES.len(), |node| {
                    node.border_b_1().border_color(colors.border)
                })
                .text_size(px(12.))
                .child(
                    div()
                        .flex_1()
                        .text_color(colors.muted)
                        .child(t(id.label_key())),
                )
                .children(ticks.into_iter().map(|tick| {
                    let is_first = tick.is_some() && tick == first;
                    div()
                        .w(px(150.))
                        .when(is_first, |node| {
                            node.text_color(ok_text).font_weight(FontWeight::SEMIBOLD)
                        })
                        .when(tick.is_none(), |node| node.text_color(colors.muted))
                        .child(match tick {
                            Some(t_val) => format_game_time(t_val),
                            None => t("replays.buildOrder.never"),
                        })
                }))
        });

        div()
            .w_full()
            .bg(colors.surface)
            .border_1()
            .border_color(colors.border)
            .rounded(colors.radius("md"))
            .overflow_hidden()
            .child(header)
            .children(rows)
    }

    #[allow(clippy::too_many_arguments)]
    fn render_flow_diagram(
        &self,
        side_ix: usize,
        player_source: i32,
        player_name: &str,
        lanes: &[FlowLane],
        span: u32,
        visible_window: u32,
        frame_width: f32,
        catalogue: &UnitCatalogue,
        game_path: &str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let colors = tokens(cx).clone();
        let plot_visible = (frame_width - LABEL_W - PAD_R).max(200.0);
        let per_tick = plot_visible / visible_window as f32;
        let plot_w = plot_visible.max(span as f32 * per_tick);
        let svg_w = LABEL_W + plot_w + PAD_R;
        let svg_h = lanes.len() as f32 * ROW_H + TOP + 14.0;
        let x_of = |tick: u32| LABEL_W + tick as f32 * per_tick;

        let step_seconds = if visible_window <= 10 * MINUTE_TICKS {
            30
        } else if visible_window <= 30 * MINUTE_TICKS {
            60
        } else {
            300
        };
        let step = step_seconds * TICKS_PER_SECOND;
        let mut ticks = Vec::new();
        let mut tick = 0;
        while tick <= span {
            ticks.push(tick);
            tick = tick.saturating_add(step);
            if step == 0 {
                break;
            }
        }

        let row_of: HashMap<i32, usize> = lanes
            .iter()
            .enumerate()
            .map(|(row, lane)| (lane.id, row))
            .collect();
        let mid_of = |row: usize| TOP + row as f32 * ROW_H + ROW_H / 2.0;

        let active_hover = self
            .build_order
            .hovered_lane
            .filter(|(src, _)| *src == player_source)
            .map(|(_, lane_id)| lane_id);

        // Precompute branch connectors and painted lane items for the canvas.
        struct BranchPaint {
            child: i32,
            bx: f32,
            mid: f32,
            child_mid: f32,
            child_x: f32,
            color: Hsla,
        }
        let mut branches = Vec::new();
        for (row, lane) in lanes.iter().enumerate() {
            for node in &lane.nodes {
                if let Some(child_id) = node.child {
                    if let Some(&child_row) = row_of.get(&child_id) {
                        let child_start = lanes[child_row]
                            .nodes
                            .first()
                            .map_or(node.start, |n| n.start);
                        branches.push(BranchPaint {
                            child: child_id,
                            bx: x_of(node.start),
                            mid: mid_of(row),
                            child_mid: mid_of(child_row),
                            child_x: x_of(child_start),
                            color: colors.color(node.category.color_token()),
                        });
                    }
                }
            }
        }

        struct LanePaint {
            id: i32,
            row: usize,
            color: Hsla,
            spine: Option<(f32, f32)>,
            bars: Vec<(f32, f32, Hsla, bool)>,
        }
        let lane_paints: Vec<LanePaint> = lanes
            .iter()
            .enumerate()
            .map(|(row, lane)| {
                let spine = lane.nodes.first().map(|first| {
                    let last_end = lane
                        .nodes
                        .iter()
                        .map(|n| n.end.unwrap_or(n.start))
                        .max()
                        .unwrap_or(first.start);
                    (x_of(first.start), x_of(last_end))
                });
                let bars = lane
                    .nodes
                    .iter()
                    .map(|node| {
                        let bx = x_of(node.start);
                        let end = node.end.unwrap_or(node.start);
                        let bw = (x_of(end) - bx).max(2.0);
                        (
                            bx,
                            bw,
                            colors.color(node.category.color_token()),
                            node.cancelled,
                        )
                    })
                    .collect();
                LanePaint {
                    id: lane.id,
                    row,
                    color: colors.color(lane.category.color_token()),
                    spine,
                    bars,
                }
            })
            .collect();

        let grid_ticks_paint = ticks.clone();
        let paint_colors = colors.clone();
        let flow_canvas = canvas(
            |_, _, _| {},
            move |bounds, _, window, _| {
                let origin = bounds.origin;
                let at = |x: f32, y: f32| point(origin.x + px(x), origin.y + px(y));
                let grid_color = paint_colors.text.opacity(0.06);
                let spine_color = paint_colors.text.opacity(0.13);

                // Vertical time gridlines.
                let grid_xs: Vec<f32> = grid_ticks_paint
                    .iter()
                    .map(|&t_val| LABEL_W + t_val as f32 * per_tick)
                    .collect();
                paint_time_grid(
                    origin,
                    &grid_xs,
                    16.0,
                    (svg_h - 16.0).max(0.0),
                    grid_color,
                    window,
                );

                // Lane backgrounds and horizontal dividers.
                for lp in &lane_paints {
                    let y = TOP + lp.row as f32 * ROW_H;
                    let is_hot = active_hover == Some(lp.id);
                    if is_hot {
                        window.paint_quad(fill(
                            Bounds::new(at(0.0, y), size(px(svg_w), px(ROW_H))),
                            paint_colors.text.opacity(0.05),
                        ));
                    } else if lp.row % 2 == 1 {
                        window.paint_quad(fill(
                            Bounds::new(at(0.0, y), size(px(svg_w), px(ROW_H))),
                            paint_colors.text.opacity(0.02),
                        ));
                    }
                    window.paint_quad(fill(
                        Bounds::new(at(0.0, y + ROW_H), size(px(svg_w), px(1.0))),
                        grid_color,
                    ));
                }

                // Branch paths from producer build down to child builder lane.
                for branch in &branches {
                    let hot = active_hover == Some(branch.child);
                    let dim = active_hover.is_some() && !hot;
                    paint_branch_connector(
                        origin,
                        branch.bx,
                        branch.mid,
                        branch.child_mid,
                        Some(branch.child_x),
                        branch.color,
                        if hot { 2.5 } else { 1.5 },
                        if dim {
                            0.16
                        } else if hot {
                            1.0
                        } else {
                            0.5
                        },
                        window,
                    );
                }

                // Lane spines and build duration bars.
                for lp in &lane_paints {
                    let y = TOP + lp.row as f32 * ROW_H;
                    let middle = y + ROW_H / 2.0;
                    let lane_alpha = if active_hover.is_some() && active_hover != Some(lp.id) {
                        0.42
                    } else {
                        1.0
                    };
                    if let Some((start_x, end_x)) = lp.spine {
                        paint_lane_rail(
                            origin,
                            start_x,
                            end_x,
                            middle,
                            1.5,
                            spine_color.opacity(lane_alpha),
                            window,
                        );
                    }
                    for &(bx, bw, color, cancelled) in &lp.bars {
                        let bar_w = if cancelled { bw.max(12.0) } else { bw };
                        let alpha = if cancelled { 0.3 } else { 0.55 } * lane_alpha;
                        paint_duration_bar(
                            origin,
                            bx,
                            middle,
                            bar_w,
                            8.0,
                            color.opacity(alpha),
                            cancelled.then_some(paint_colors.text.opacity(0.45 * lane_alpha)),
                            window,
                        );
                    }

                    // Left gutter background and category edge bar.
                    window.paint_quad(fill(
                        Bounds::new(at(0.0, y), size(px(LABEL_W), px(ROW_H))),
                        paint_colors.surface,
                    ));
                    window.paint_quad(fill(
                        Bounds::new(at(LABEL_W - 2.0, y), size(px(2.0), px(ROW_H))),
                        lp.color.opacity(lane_alpha),
                    ));
                }
            },
        )
        .absolute()
        .inset_0();

        // Positioned time axis labels along the top.
        let time_labels = ticks.iter().map(|&t_val| {
            let gx = x_of(t_val);
            div()
                .absolute()
                .left(px((gx - 24.0).max(LABEL_W)))
                .w(px(48.0))
                .top(px(2.0))
                .flex()
                .justify_center()
                .text_size(px(11.))
                .text_color(colors.subtle)
                .whitespace_nowrap()
                .child(format_game_time(t_val))
        });

        // Positioned lane gutter labels and build node markers.
        let mut overlays: Vec<AnyElement> = Vec::new();
        for (row, lane) in lanes.iter().enumerate() {
            let y = TOP + row as f32 * ROW_H;
            let middle = y + ROW_H / 2.0;
            let lane_id = lane.id;
            let is_hot = active_hover == Some(lane_id);
            let lane_dim = active_hover.is_some() && !is_hot;

            overlays.push(
                div()
                    .id(("bo-lane-lbl", side_ix * 10_000 + row))
                    .absolute()
                    .left(px(4.0))
                    .top(px(y))
                    .w(px(LABEL_W - 12.0))
                    .h(px(ROW_H))
                    .flex()
                    .items_center()
                    .justify_end()
                    .text_size(px(11.))
                    .text_color(if is_hot { colors.text } else { colors.muted })
                    .truncate()
                    .child(lane_name(lane))
                    .on_hover(cx.listener(move |dialog, hovered: &bool, _, cx| {
                        let next = hovered.then_some((player_source, lane_id));
                        if dialog.build_order.hovered_lane != next {
                            dialog.build_order.hovered_lane = next;
                            cx.notify();
                        }
                    }))
                    .into_any_element(),
            );

            for (node_ix, node) in lane.nodes.iter().enumerate() {
                let bx = x_of(node.start);
                let color = colors.color(node.category.color_token());
                let name = node_name(node, catalogue);
                let next_node = lane.nodes.get(node_ix + 1);
                let room = next_node.map_or(LABEL_MAX, |next| x_of(next.start) - bx);
                let fits =
                    (((room.min(LABEL_MAX) - 6.0) / CHAR_W).floor() as isize).max(0) as usize;
                let short_label = (fits >= 5).then(|| truncate_chars(&name, fits));
                let fallback_text: String = name.chars().take(3).collect();
                let fallback = Rc::new({
                    let fallback_text = fallback_text.clone();
                    move || {
                        div()
                            .size_full()
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_size(px(11.))
                            .text_color(color)
                            .child(fallback_text.clone())
                            .into_any_element()
                    }
                });
                let icon_el = match &node.unit {
                    Some(unit_id) => icon_chain(
                        game_path,
                        vec![format!("unit-{unit_id}")],
                        px(ICON_SIZE),
                        fallback,
                    ),
                    None => fallback(),
                };
                let hover_target = node.child.unwrap_or(lane_id);
                let node_opacity =
                    (if node.cancelled { 0.55 } else { 1.0 }) * (if lane_dim { 0.42 } else { 1.0 });

                overlays.push(
                    div()
                        .id(("bo-node", side_ix * 100_000 + row * 1_000 + node_ix))
                        .absolute()
                        .left(px(bx - NODE_R))
                        .top(px(middle - NODE_R))
                        .size(px(NODE_R * 2.0))
                        .rounded(px(NODE_R))
                        .bg(colors.surface_raised)
                        .border_1()
                        .border_color(color)
                        .opacity(node_opacity)
                        .flex()
                        .items_center()
                        .justify_center()
                        .overflow_hidden()
                        .child(icon_el)
                        .on_hover(cx.listener(move |dialog, hovered: &bool, _, cx| {
                            if *hovered {
                                dialog.build_order.hovered_lane =
                                    Some((player_source, hover_target));
                                let build = &mut dialog.build_order;
                                build.hovered_node = build
                                    .sides
                                    .get(&player_source)
                                    .and_then(|(_, _, lanes)| lanes.get(row)?.nodes.get(node_ix))
                                    .map(|node| {
                                        (
                                            player_source,
                                            node_tooltip(node, &node_name(node, &build.catalogue)),
                                        )
                                    });
                            } else {
                                if dialog.build_order.hovered_lane
                                    == Some((player_source, hover_target))
                                {
                                    dialog.build_order.hovered_lane = None;
                                }
                                if dialog
                                    .build_order
                                    .hovered_node
                                    .as_ref()
                                    .is_some_and(|(src, _)| *src == player_source)
                                {
                                    dialog.build_order.hovered_node = None;
                                }
                            }
                            cx.notify();
                        }))
                        .into_any_element(),
                );

                if let Some(label_text) = short_label {
                    let est_w = (label_text.chars().count() as f32 * CHAR_W + 8.0).min(LABEL_MAX);
                    let lx = (bx - est_w / 2.0).max(LABEL_W + 4.0);
                    overlays.push(
                        div()
                            .absolute()
                            .left(px(lx))
                            .top(px(middle + NODE_R + 1.0))
                            .w(px(est_w))
                            .flex()
                            .justify_center()
                            .text_size(px(11.))
                            .text_color(color)
                            .opacity(node_opacity)
                            .whitespace_nowrap()
                            .child(label_text)
                            .into_any_element(),
                    );
                }
            }
        }

        let total_builds: usize = lanes.iter().map(|l| l.nodes.len()).sum();
        let summary = format!(
            "{}: {}, {} lanes, {} builds",
            t("replays.buildOrder.flowAria"),
            player_name,
            lanes.len(),
            total_builds
        );

        div()
            .id(("bo-flow-scroll", side_ix))
            .role(Role::Image)
            .aria_label(summary)
            .w_full()
            .overflow_x_scroll()
            .bg(colors.bg)
            .border_1()
            .border_color(colors.border)
            .rounded(colors.radius("md"))
            .child(
                div()
                    .relative()
                    .w(px(svg_w))
                    .h(px(svg_h))
                    .child(flow_canvas)
                    .children(time_labels)
                    .children(overlays),
            )
            .into_any_element()
    }
}

fn info_note(icon_name: &str, text: String, cx: &App) -> Div {
    let colors = tokens(cx);
    div()
        .flex()
        .items_start()
        .gap(px(6.))
        .text_size(px(12.))
        .text_color(colors.muted)
        .child(
            div()
                .pt(px(2.))
                .flex_none()
                .child(icon(icon_name).size(px(13.))),
        )
        .child(div().flex_1().min_w_0().child(text))
}

/// Shared build-flow canvas primitive: vertical time-axis gridlines.
pub(in crate::views) fn paint_time_grid(
    origin: Point<Pixels>,
    xs: &[f32],
    top: f32,
    height: f32,
    color: Hsla,
    window: &mut Window,
) {
    for &gx in xs {
        window.paint_quad(fill(
            Bounds::new(
                point(origin.x + px(gx), origin.y + px(top)),
                size(px(1.0), px(height)),
            ),
            color,
        ));
    }
}

/// Shared build-flow canvas primitive: orthogonal branch connector from a
/// producer build down to its child lane (vertical only when `child_x` is
/// `None`).
#[allow(clippy::too_many_arguments)]
pub(in crate::views) fn paint_branch_connector(
    origin: Point<Pixels>,
    bx: f32,
    mid: f32,
    child_mid: f32,
    child_x: Option<f32>,
    color: Hsla,
    stroke_w: f32,
    opacity: f32,
    window: &mut Window,
) {
    let at = |x: f32, y: f32| point(origin.x + px(x), origin.y + px(y));
    let mut path = PathBuilder::stroke(px(stroke_w));
    path.move_to(at(bx, mid));
    path.line_to(at(bx, child_mid));
    if let Some(cx) = child_x {
        path.line_to(at(cx, child_mid));
    }
    if let Ok(built) = path.build() {
        window.paint_path(built, color.opacity(opacity));
    }
}

/// Shared build-flow canvas primitive: horizontal lane spine / rail line.
pub(in crate::views) fn paint_lane_rail(
    origin: Point<Pixels>,
    start_x: f32,
    end_x: f32,
    mid_y: f32,
    thickness: f32,
    color: Hsla,
    window: &mut Window,
) {
    window.paint_quad(fill(
        Bounds::new(
            point(
                origin.x + px(start_x),
                origin.y + px(mid_y - thickness / 2.0),
            ),
            size(px((end_x - start_x).max(1.0)), px(thickness)),
        ),
        color,
    ));
}

/// Shared build-flow canvas primitive: rounded build duration bar with optional
/// diagonal cancellation hatching.
#[allow(clippy::too_many_arguments)]
pub(in crate::views) fn paint_duration_bar(
    origin: Point<Pixels>,
    x: f32,
    mid_y: f32,
    width: f32,
    height: f32,
    color: Hsla,
    hatch: Option<Hsla>,
    window: &mut Window,
) {
    let at = |px_x: f32, px_y: f32| point(origin.x + px(px_x), origin.y + px(px_y));
    let half = height / 2.0;
    window.paint_quad(quad(
        Bounds::new(at(x, mid_y - half), size(px(width), px(height))),
        px(half),
        color,
        px(0.0),
        color.opacity(0.0),
        BorderStyle::Solid,
    ));
    if let Some(hatch_color) = hatch {
        let mut hx = x + 2.0;
        let inset = (half - 0.5).max(1.0);
        while hx < x + width - 1.0 {
            let mut line = PathBuilder::stroke(px(1.2));
            line.move_to(at(hx, mid_y + inset));
            line.line_to(at((hx + 4.0).min(x + width), mid_y - inset));
            if let Ok(built) = line.build() {
                window.paint_path(built, hatch_color);
            }
            hx += 5.0;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{BuildOrderState, ReplayAnalysis};
    use faf_domain::state::ReplayArmy;
    use std::rc::Rc;
    use std::sync::Arc;

    #[test]
    fn build_lanes_follow_analysis_and_unit_replacements() {
        let analysis = Arc::new(ReplayAnalysis {
            armies: vec![ReplayArmy {
                source: 0,
                name: "Player".into(),
                army_name: "ARMY_1".into(),
                faction: 1,
                color: 1,
                team: 1,
                start_spot: 1,
                human: true,
                country: String::new(),
                clan: String::new(),
                rating: None,
            }],
            ..Default::default()
        });
        let mut build = BuildOrderState::default();
        let units = Rc::new(vec![]);
        build.sync(&analysis, &units);
        let lanes = build.side(&analysis, 0).2;
        build.sync(&analysis, &units);
        assert!(Rc::ptr_eq(&lanes, &build.side(&analysis, 0).2));
        let changed = Arc::new(ReplayAnalysis {
            ticks: 42,
            ..(*analysis).clone()
        });
        build.sync(&changed, &units);
        let newer = build.side(&changed, 0).2;
        assert!(!Rc::ptr_eq(&lanes, &newer));
        build.sync(&changed, &Rc::new(vec![]));
        assert!(!Rc::ptr_eq(&newer, &build.side(&changed, 0).2));
    }
}
