//! Heatmap tab: spatial density of command targets binned and blurred over
//! the map preview, with command, smoothing, time-window, map-visibility and
//! player filters.
//!
//! Ported from `ui/src/features/replays/analysis/ReplayHeatmap.tsx`.

use std::collections::{BTreeSet, HashSet};
use std::sync::{Arc, OnceLock, Weak};

use crate::checkbox::CheckboxText;
use faf_domain::protocol::map_generator::{is_generated_map, parse_generated_map_name};
use faf_domain::state::{GeneratorStatus, MapGeneratorCommand, ReplayAnalysis, ReplayPoint};
use gpui_kit::component::button::ButtonVariants;
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::slider::{Slider, SliderEvent, SliderState, SliderValue};
use gpui_kit::component::Disableable;
use gpui_kit::prelude::*;
use gpui_kit::*;

use crate::i18n::{t, t_args};
use crate::theme::{icon, tokens};

use super::model::{
    analysed_players, blur_bins, command_name, format_game_time, heatmap_bins, player_color_hsla,
    AnalysedPlayer, HeatmapBins,
};
use super::{chart_frame, select_dropdown, ReplayInsightsDialog};

/// Cells on a side. Fine enough for a big map, cheap enough to redraw live.
const GRID: usize = 192;

/// Six-stop density colour ramp (coldest to hottest), matching
/// `ReplayHeatmap.tsx` and the Python client's colour bar.
const RAMP: [[u8; 3]; 6] = [
    [12, 12, 60],
    [40, 40, 200],
    [150, 40, 220],
    [240, 60, 140],
    [255, 200, 40],
    [255, 255, 220],
];

fn ramp_at(share: f32) -> [u8; 3] {
    let clamped = share.clamp(0.0, 1.0);
    let scaled = clamped * (RAMP.len() - 1) as f32;
    let low = (scaled.floor() as usize).min(RAMP.len() - 1);
    let high = (low + 1).min(RAMP.len() - 1);
    let blend = scaled - low as f32;
    let mix = |a: u8, b: u8| -> u8 {
        (f32::from(a) + (f32::from(b) - f32::from(a)) * blend)
            .round()
            .clamp(0.0, 255.0) as u8
    };
    [
        mix(RAMP[low][0], RAMP[high][0]),
        mix(RAMP[low][1], RAMP[high][1]),
        mix(RAMP[low][2], RAMP[high][2]),
    ]
}

#[derive(Clone, PartialEq, Eq)]
struct RenderKey {
    selection: Selection,
    smoothing: usize,
}

#[derive(Clone, PartialEq, Eq)]
struct Selection {
    command: i32,
    from_tick: u32,
    to_tick: u32,
    hidden: Vec<i32>,
}

/// Keep only the current selection. Smoothing changes can share an in-flight
/// count even when the previous image task has been cancelled.
struct SelectedPoints {
    key: Selection,
    bins: OnceLock<(HeatmapBins, usize)>,
}

pub(super) struct HeatmapState {
    source: Weak<ReplayAnalysis>,
    players: Vec<AnalysedPlayer>,
    commands: Vec<i32>,
    hidden_players: HashSet<i32>,
    command: i32,
    from_tick: u32,
    to_tick: u32,
    max_ticks: u32,
    smoothing: usize,
    show_map: bool,
    smoothing_slider: Entity<SliderState>,
    from_slider: Entity<SliderState>,
    to_slider: Entity<SliderState>,
    selected: Option<Arc<SelectedPoints>>,
    cached_key: Option<RenderKey>,
    cached_image: Option<Arc<RenderImage>>,
    cached_points: usize,
    /// The settings being drawn now. Dragging a slider starts a new drawing
    /// for each step; replacing `drawing` drops (and so cancels) the one
    /// before, and a result for settings no longer wanted is thrown away.
    /// The last picture stays up meanwhile.
    pending_key: Option<RenderKey>,
    drawing: Option<Task<()>>,
    _subscriptions: [Subscription; 3],
}

impl HeatmapState {
    pub fn new(window: &mut Window, cx: &mut Context<ReplayInsightsDialog>) -> Self {
        let smoothing_slider = cx.new(|_| {
            SliderState::new()
                .min(0.0)
                .max(6.0)
                .step(1.0)
                .default_value(2.0)
        });
        let from_slider = cx.new(|_| {
            SliderState::new()
                .min(0.0)
                .max(1.0)
                .step(1.0)
                .default_value(0.0)
        });
        let to_slider = cx.new(|_| {
            SliderState::new()
                .min(0.0)
                .max(1.0)
                .step(1.0)
                .default_value(1.0)
        });

        let sub_smooth = cx.subscribe_in(
            &smoothing_slider,
            window,
            |dialog, _, event: &SliderEvent, _, cx| {
                let SliderEvent::Change(SliderValue::Single(value)) = event else {
                    return;
                };
                let next = (value.round() as usize).clamp(0, 6);
                if dialog.heatmap.smoothing != next {
                    dialog.heatmap.smoothing = next;
                    cx.notify();
                }
            },
        );
        let sub_from = cx.subscribe_in(
            &from_slider,
            window,
            |dialog, _, event: &SliderEvent, window, cx| {
                let SliderEvent::Change(SliderValue::Single(value)) = event else {
                    return;
                };
                let clamped = (value.round().max(0.0) as u32).min(dialog.heatmap.to_tick);
                if dialog.heatmap.from_tick != clamped {
                    dialog.heatmap.from_tick = clamped;
                    if (value.round() as u32) > dialog.heatmap.to_tick {
                        let slider = dialog.heatmap.from_slider.clone();
                        slider.update(cx, |state, cx| {
                            state.set_value(clamped as f32, window, cx);
                        });
                    }
                    cx.notify();
                }
            },
        );
        let sub_to = cx.subscribe_in(
            &to_slider,
            window,
            |dialog, _, event: &SliderEvent, window, cx| {
                let SliderEvent::Change(SliderValue::Single(value)) = event else {
                    return;
                };
                let clamped = (value.round().max(0.0) as u32)
                    .max(dialog.heatmap.from_tick)
                    .min(dialog.heatmap.max_ticks);
                if dialog.heatmap.to_tick != clamped {
                    dialog.heatmap.to_tick = clamped;
                    if (value.round() as u32) < dialog.heatmap.from_tick {
                        let slider = dialog.heatmap.to_slider.clone();
                        slider.update(cx, |state, cx| {
                            state.set_value(clamped as f32, window, cx);
                        });
                    }
                    cx.notify();
                }
            },
        );

        Self {
            source: Weak::new(),
            players: Vec::new(),
            commands: Vec::new(),
            hidden_players: HashSet::new(),
            command: -1,
            from_tick: 0,
            to_tick: 0,
            max_ticks: 0,
            smoothing: 2,
            show_map: true,
            smoothing_slider,
            from_slider,
            to_slider,
            selected: None,
            cached_key: None,
            cached_image: None,
            cached_points: 0,
            pending_key: None,
            drawing: None,
            _subscriptions: [sub_smooth, sub_from, sub_to],
        }
    }

    pub fn sync(
        &mut self,
        analysis: &Arc<ReplayAnalysis>,
        window: &mut Window,
        cx: &mut Context<ReplayInsightsDialog>,
    ) {
        let source = Arc::downgrade(analysis);
        if self.source.ptr_eq(&source) {
            return;
        }
        self.source = source;
        self.selected = None;
        self.cleanup(window, cx);
        self.cached_points = 0;
        self.players = analysed_players(analysis);
        let seen: BTreeSet<i32> = analysis.points.iter().map(|p| p.command).collect();
        self.commands = seen.into_iter().collect();
        self.hidden_players.clear();
        self.command = -1;
        self.from_tick = 0;
        self.to_tick = analysis.ticks;
        self.max_ticks = analysis.ticks;
        let max = analysis.ticks.max(1) as f32;
        self.from_slider.update(cx, |state, cx| {
            *state = SliderState::new()
                .min(0.0)
                .max(max)
                .step(1.0)
                .default_value(0.0);
            state.set_value(0.0, window, cx);
        });
        self.to_slider.update(cx, |state, cx| {
            *state = SliderState::new()
                .min(0.0)
                .max(max)
                .step(1.0)
                .default_value(max);
            state.set_value(analysis.ticks as f32, window, cx);
        });
    }

    /// Start drawing the picture for the current settings unless it is
    /// already shown or on its way. The drawing runs off the UI thread.
    fn ensure_image(
        &mut self,
        analysis: &Arc<ReplayAnalysis>,
        window: &mut Window,
        cx: &mut Context<ReplayInsightsDialog>,
    ) {
        let mut hidden: Vec<i32> = self.hidden_players.iter().copied().collect();
        hidden.sort_unstable();
        let key = RenderKey {
            selection: Selection {
                command: self.command,
                from_tick: self.from_tick,
                to_tick: self.to_tick,
                hidden,
            },
            smoothing: self.smoothing,
        };
        if self.cached_key.as_ref() == Some(&key) {
            self.pending_key = None;
            self.drawing = None;
            return;
        }
        if self.pending_key.as_ref() == Some(&key) {
            return;
        }

        let selected = match &self.selected {
            Some(selected) if selected.key == key.selection => selected.clone(),
            _ => {
                let selected = Arc::new(SelectedPoints {
                    key: key.selection.clone(),
                    bins: OnceLock::new(),
                });
                self.selected = Some(selected.clone());
                selected
            }
        };
        let analysis = analysis.clone();
        let smoothing = key.smoothing;
        let job = cx.background_spawn(async move {
            let map_size = (analysis.scenario.width, analysis.scenario.height);
            draw_heatmap(&analysis.points, map_size, &selected, smoothing)
        });
        let wanted = key.clone();
        self.pending_key = Some(key);
        self.drawing = Some(cx.spawn_in(window, async move |dialog, cx| {
            let (image, included) = job.await;
            let _ = dialog.update_in(cx, |dialog, window, cx| {
                let heatmap = &mut dialog.heatmap;
                if heatmap.pending_key.as_ref() != Some(&wanted) {
                    cx.drop_image(image, Some(window));
                    return;
                }
                heatmap.pending_key = None;
                if let Some(old) = heatmap.cached_image.replace(image) {
                    cx.drop_image(old, Some(window));
                }
                heatmap.cached_points = included;
                heatmap.cached_key = Some(wanted);
                cx.notify();
            });
        }));
    }

    pub fn cleanup(&mut self, window: &mut Window, cx: &mut App) {
        self.cached_key = None;
        self.pending_key = None;
        self.drawing = None;
        if let Some(old) = self.cached_image.take() {
            cx.drop_image(old, Some(window));
        }
    }
}

/// Count points once per selection, then blur and colour on a worker.
fn draw_heatmap(
    points: &[ReplayPoint],
    (width, height): (i32, i32),
    selected: &SelectedPoints,
    smoothing: usize,
) -> (Arc<RenderImage>, usize) {
    let (raw, included) = selected.bins.get_or_init(|| {
        let key = &selected.key;
        let mut included = 0usize;
        let raw = heatmap_bins(points, width, height, GRID, |point| {
            let keep = point.tick >= key.from_tick
                && point.tick <= key.to_tick
                && key.hidden.binary_search(&point.source).is_err()
                && (key.command < 0 || point.command == key.command);
            if keep {
                included += 1;
            }
            keep
        });
        (raw, included)
    });
    let bins = blur_bins(raw, smoothing);
    (
        Arc::new(RenderImage::new(vec![image::Frame::new(heatmap_pixels(
            &bins.cells,
            bins.peak,
        ))])),
        *included,
    )
}

/// GPUI draws BGRA pixels, so blue comes first.
fn heatmap_pixels(cells: &[f32], peak: f32) -> image::RgbaImage {
    let mut bgra = vec![0_u8; GRID * GRID * 4];
    for (index, &value) in cells.iter().enumerate() {
        let share = if peak > 0.0 { value / peak } else { 0.0 };
        let [r, g, b] = ramp_at(share);
        let alpha = ((share * 2.2).min(1.0) * 235.0).round() as u8;
        let offset = index * 4;
        bgra[offset] = b;
        bgra[offset + 1] = g;
        bgra[offset + 2] = r;
        bgra[offset + 3] = alpha;
    }
    image::RgbaImage::from_raw(GRID as u32, GRID as u32, bgra).expect("GRID * GRID * 4 bytes")
}

impl ReplayInsightsDialog {
    pub(super) fn render_heatmap(
        &mut self,
        analysis: &Arc<ReplayAnalysis>,
        zoomed: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.heatmap.sync(analysis, window, cx);
        let colors = tokens(cx).clone();
        if analysis.points.is_empty() {
            return div()
                .py(colors.space(4))
                .text_color(colors.muted)
                .child(t("replays.insights.noPoints"))
                .into_any_element();
        }

        self.heatmap.ensure_image(analysis, window, cx);
        let heatmap_image = self.heatmap.cached_image.clone();

        // Check map preview availability and whether a generated map needs building.
        let (preview, map_folder, has_generated_preview, generator_busy, has_seed) =
            self.core.read(cx).read(|state| {
                let preview = self.target.preview_data(state, &self.maps);
                let folder = if !analysis.scenario.map_folder.is_empty() {
                    analysis.scenario.map_folder.clone()
                } else {
                    preview.map.clone()
                };
                let generated = is_generated_map(&folder);
                let has_gen_art = generated
                    && (state.map_generator.previews.contains_key(&folder)
                        || state.map_generator.previews.contains_key(&preview.map));
                let busy = matches!(
                    state.map_generator.status,
                    GeneratorStatus::ResolvingVersion
                        | GeneratorStatus::Preparing
                        | GeneratorStatus::Downloading { .. }
                        | GeneratorStatus::Generating { .. }
                );
                let seed = parse_generated_map_name(&folder).is_some();
                (preview, folder, has_gen_art, busy, seed)
            });

        let generated = is_generated_map(&map_folder);
        let has_map_preview = !generated || has_generated_preview;
        let show_map = self.heatmap.show_map;

        let map_backdrop = if has_map_preview && show_map {
            let art = preview.image(&mut self.art, &self.core, &self.maps, true, cx);
            Some(div().absolute().inset_0().opacity(0.55).child(art))
        } else {
            None
        };

        let generate_overlay = (!has_map_preview && generated).then(|| {
            let folder = map_folder.clone();
            let label = if generator_busy {
                t("lobby.details.generatingMap")
            } else {
                t("lobby.details.generateMap")
            };
            div()
                .absolute()
                .inset_0()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(colors.space(2))
                .p(colors.space(4))
                .child(
                    crate::controls::button("heatmap-generate-map")
                        .primary()
                        .h(px(32.))
                        .disabled(generator_busy || !has_seed)
                        .icon(icon(if generator_busy { "refresh" } else { "maps" }).size(px(15.)))
                        .label(label)
                        .on_click(cx.listener(move |dialog, _, _, cx| {
                            dialog.send(
                                MapGeneratorCommand::GenerateNamed {
                                    map_name: folder.clone(),
                                },
                                cx,
                            );
                        })),
                )
                .child(
                    div()
                        .text_size(px(12.))
                        .text_color(colors.muted)
                        .child(t("replays.insights.noMapPreview")),
                )
        });

        let square_size = if zoomed {
            (f32::from(window.viewport_size().height) - 260.0).clamp(280.0, 680.0)
        } else {
            (f32::from(window.viewport_size().height) - 460.0).clamp(240.0, 380.0)
        };

        let summary = format!(
            "{}: {} commands from {} to {}",
            t("replays.insights.heatmapAria"),
            self.heatmap.cached_points,
            format_game_time(self.heatmap.from_tick),
            format_game_time(self.heatmap.to_tick),
        );

        let figure = div().w_full().flex().justify_center().child(
            div()
                .id(if zoomed {
                    "replay-heatmap-figure-zoom"
                } else {
                    "replay-heatmap-figure"
                })
                .role(Role::Image)
                .aria_label(summary)
                .relative()
                .size(px(square_size))
                .overflow_hidden()
                .bg(colors.bg)
                .border_1()
                .border_color(colors.border)
                .rounded(colors.radius("md"))
                .children(map_backdrop)
                .children(heatmap_image.map(|image| {
                    img(image)
                        .absolute()
                        .inset_0()
                        .size_full()
                        .object_fit(ObjectFit::Cover)
                }))
                .children(generate_overlay),
        );

        let frame = chart_frame(
            if zoomed {
                "heatmap-frame-zoom"
            } else {
                "heatmap-frame"
            },
            t("replays.insights.heatmap"),
            (
                zoomed,
                !zoomed && self.enlarged == Some(super::EnlargedChart::Heatmap),
            ),
            Some(cx.listener(|dialog, _, window, cx| {
                dialog.open_enlarged_chart(super::EnlargedChart::Heatmap, window, cx);
            })),
            figure.into_any_element(),
            None,
            cx,
        );

        let mut command_choices = vec![(-1_i32, t("replays.insights.allCommands"))];
        for &kind in &self.heatmap.commands {
            command_choices.push((kind, command_name(kind)));
        }
        let weak_cmd = cx.weak_entity();
        let command_picker = div()
            .flex()
            .items_center()
            .gap(colors.space(2))
            .child(
                div()
                    .text_size(px(12.))
                    .text_color(colors.muted)
                    .child(t("replays.insights.commandKind")),
            )
            .child(select_dropdown(
                if zoomed {
                    "heatmap-cmd-zoom"
                } else {
                    "heatmap-cmd"
                },
                t("replays.insights.commandKind"),
                self.heatmap.command,
                command_choices,
                move |kind, _, cx| {
                    let _ = weak_cmd.update(cx, |dialog, cx| {
                        dialog.heatmap.command = kind;
                        cx.notify();
                    });
                },
            ));

        let smoothing_control = div()
            .flex()
            .items_center()
            .gap(colors.space(2))
            .child(
                div()
                    .text_size(px(12.))
                    .text_color(colors.muted)
                    .child(format!(
                        "{}: {}",
                        t("replays.insights.smoothing"),
                        self.heatmap.smoothing
                    )),
            )
            .child(
                div().w(px(120.)).h(px(22.)).flex().items_center().child(
                    Slider::new(&self.heatmap.smoothing_slider)
                        .horizontal()
                        .w_full()
                        .accessibility_label(t("replays.insights.smoothing")),
                ),
            );

        let from_label = t_args(
            "replays.insights.fromTime",
            &[("time", &format_game_time(self.heatmap.from_tick))],
        );
        let from_control = div()
            .flex()
            .items_center()
            .gap(colors.space(2))
            .child(
                div()
                    .text_size(px(12.))
                    .text_color(colors.muted)
                    .child(from_label.clone()),
            )
            .child(
                div().w(px(140.)).h(px(22.)).flex().items_center().child(
                    Slider::new(&self.heatmap.from_slider)
                        .horizontal()
                        .w_full()
                        .accessibility_label(from_label),
                ),
            );

        let to_label = t_args(
            "replays.insights.toTime",
            &[("time", &format_game_time(self.heatmap.to_tick))],
        );
        let to_control = div()
            .flex()
            .items_center()
            .gap(colors.space(2))
            .child(
                div()
                    .text_size(px(12.))
                    .text_color(colors.muted)
                    .child(to_label.clone()),
            )
            .child(
                div().w(px(140.)).h(px(22.)).flex().items_center().child(
                    Slider::new(&self.heatmap.to_slider)
                        .horizontal()
                        .w_full()
                        .accessibility_label(to_label),
                ),
            );

        let map_toggle = has_map_preview.then(|| {
            Checkbox::new(if zoomed {
                "heatmap-show-map-zoom"
            } else {
                "heatmap-show-map"
            })
            .text_label(cx, t("replays.insights.showMap"))
            .checked(show_map)
            .on_click(cx.listener(|dialog, checked: &bool, _, cx| {
                dialog.heatmap.show_map = *checked;
                cx.notify();
            }))
        });

        let legend = div()
            .w_full()
            .flex()
            .flex_wrap()
            .gap(colors.space(1))
            .children(self.heatmap.players.iter().enumerate().map(|(ix, player)| {
                let source = player.source;
                let off = self.heatmap.hidden_players.contains(&source);
                let swatch = player_color_hsla(player.color_index);
                let name = player.name.clone();
                crate::controls::button((if zoomed { "hm-leg-z" } else { "hm-leg" }, ix))
                    .ghost()
                    .h(px(28.))
                    .px(colors.space(2))
                    .border_1()
                    .border_color(colors.border)
                    .rounded(colors.radius("sm"))
                    .bg(colors.surface)
                    .when(off, |node| node.opacity(0.45))
                    .accessibility_label(name.clone())
                    .on_click(cx.listener(move |dialog, _, _, cx| {
                        let hidden = &mut dialog.heatmap.hidden_players;
                        if !hidden.remove(&source) {
                            hidden.insert(source);
                        }
                        cx.notify();
                    }))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .text_size(px(12.))
                            .child(
                                div()
                                    .size(px(10.))
                                    .rounded(px(2.))
                                    .bg(swatch)
                                    .border_1()
                                    .border_color(colors.border_strong),
                            )
                            .child(name),
                    )
            }));

        div()
            .flex()
            .flex_col()
            .gap(colors.space(3))
            .child(frame)
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(colors.space(3))
                    .child(command_picker)
                    .child(smoothing_control)
                    .child(from_control)
                    .child(to_control)
                    .children(map_toggle)
                    .child(legend),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::{draw_heatmap, heatmap_pixels, OnceLock, SelectedPoints, Selection, GRID};
    use faf_domain::state::ReplayPoint;

    #[test]
    fn heatmap_pixels_are_bgra_and_empty_cells_are_clear() {
        let mut cells = vec![0.0_f32; GRID * GRID];
        cells[1] = 4.0;
        let pixels = heatmap_pixels(&cells, 4.0).into_raw();
        // The hottest stop, RGB (255, 255, 220), written blue first.
        assert_eq!(&pixels[4..8], &[220, 255, 255, 235]);
        assert_eq!(pixels[3], 0);
    }

    #[test]
    fn drawing_counts_only_the_selected_points() {
        let point = |tick, source, command| ReplayPoint {
            tick,
            x: 10,
            y: 10,
            command,
            source,
        };
        let points = [
            point(5, 1, 2),
            point(50, 1, 2),
            point(5, 2, 2),
            point(5, 1, 3),
        ];
        let selected = SelectedPoints {
            key: Selection {
                command: 2,
                from_tick: 0,
                to_tick: 10,
                hidden: vec![2],
            },
            bins: OnceLock::new(),
        };
        let (_, included) = draw_heatmap(&points, (256, 256), &selected, 1);
        assert_eq!(included, 1);
        // No second pass over the points when just the radius changes.
        let (_, included) = draw_heatmap(&[], (256, 256), &selected, 3);
        assert_eq!(included, 1);
    }
}
