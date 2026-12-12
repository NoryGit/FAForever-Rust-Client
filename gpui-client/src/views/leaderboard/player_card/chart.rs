//! The rating history chart of the Ratings tab, a port of
//! `ui/src/features/player-card/RatingHistoryChart.tsx`: the rating as a line
//! with a faint area under it, by date or by game (#645), the all-time peak as
//! a dashed line, a readout of the point under the cursor, and a stretch
//! dragged across the plot measured and zoomed into (#631).
//!
//! Painted with `canvas` rather than GPUI Kit's line chart: the web chart's
//! peak line, drag selection and zoom have no counterpart there. The lines
//! are painted at the plot's real width; the labels are elements laid over
//! the canvas.
//!
//! Also home to the small date helpers the card's tabs share: the client has
//! no date library, so instants are parsed and written here.

use std::borrow::Cow;
use std::cell::Cell;
use std::rc::Rc;

use faf_domain::state::RatingHistoryPoint;
use gpui_kit::component::button::ButtonVariants;
use gpui_kit::component::Sizable;
use gpui_kit::prelude::*;
use gpui_kit::*;

use super::{parts, PlayerCard};
use crate::i18n::{t, t_args};
use crate::theme::tokens;
use crate::views::leaderboard::format;

/// The plot's height, labels included. The width is the card's.
pub(super) const HEIGHT: f32 = 300.;
const LEFT: f32 = 52.;
const RIGHT: f32 = 16.;
const TOP: f32 = 16.;
const BOTTOM: f32 = 32.;
const FALLBACK_WIDTH: f32 = 900.;
const MAX_RENDERED_POINTS: usize = 1_800;
const X_TICKS: usize = 5;

/// What runs along the bottom (#645): the date of each game, or how many
/// games the player had played by then.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) enum HistoryAxis {
    #[default]
    Date,
    Games,
}

/// One point of the history: its time (ms since the epoch), its rating, and
/// where it sits along the bottom (its time, or its game number).
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct ChartPoint {
    pub timestamp: f64,
    pub rating: f64,
    pub at: f64,
}

/// What the parsed points were made from: another queue, period, axis or
/// first game is another history, and a zoom into the old one could show
/// nothing of it.
#[derive(Debug, Clone, PartialEq)]
struct Source {
    len: usize,
    first: String,
    last: String,
    last_rating: f64,
    axis: HistoryAxis,
    first_game: i32,
}

/// The chart's own state, held by the Ratings tab.
#[derive(Default)]
pub(super) struct ChartState {
    source: Option<Source>,
    /// Every point of the history, placed along the axis.
    all: Rc<Vec<ChartPoint>>,
    /// The cursor's x in the plot box, while it is over it.
    hover_x: Option<f32>,
    /// The stretch being or last dragged, as x in the plot box.
    drag: Option<(f32, f32)>,
    /// A measured stretch opened out to the whole plot, along the axis.
    zoom: Option<(f64, f64)>,
    /// The plot box on screen, written as it is painted.
    bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
}

/// What the chart draws.
pub(super) struct ChartInput<'a> {
    pub points: &'a [RatingHistoryPoint],
    pub maximum: Option<&'a RatingHistoryPoint>,
    pub show_maximum: bool,
    pub axis: HistoryAxis,
    /// The game number of the first point, when the axis counts games.
    pub first_game: i32,
}

/// The bounds of the data along both axes, the ratings widened to round
/// ticks.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Domain {
    min_time: f64,
    max_time: f64,
    min_rating: f64,
    max_rating: f64,
    step: f64,
}

/// The stretch a drag marks: its ends, its low and high, the change and the
/// games in it.
struct Selection {
    start: f64,
    end: f64,
    min: f64,
    max: f64,
    change: f64,
    games: usize,
}

// ---- Dates.

/// Milliseconds since the epoch of an RFC 3339 instant (`2024-03-05T18:42:11Z`,
/// with or without fractions and offset), or of a bare day. `None` for
/// anything else.
pub(super) fn parse_instant(value: &str) -> Option<f64> {
    let value = value.trim();
    let bytes = value.as_bytes();
    let number = |range: std::ops::Range<usize>| -> Option<i64> {
        let text = value.get(range)?;
        if text.bytes().all(|b| b.is_ascii_digit()) && !text.is_empty() {
            text.parse().ok()
        } else {
            None
        }
    };
    if bytes.len() < 10 || bytes[4] != b'-' || bytes[7] != b'-' {
        return None;
    }
    let (year, month, day) = (number(0..4)?, number(5..7)?, number(8..10)?);
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    // Both are range-checked above.
    let days = crate::datetime::days_from_civil(year, month as u32, day as u32);
    let mut ms = days as f64 * 86_400_000.;
    if bytes.len() == 10 {
        return Some(ms);
    }
    if !matches!(bytes[10], b'T' | b't' | b' ') || bytes.len() < 16 || bytes[13] != b':' {
        return None;
    }
    let (hour, minute) = (number(11..13)?, number(14..16)?);
    let mut rest = 16;
    let mut second = 0.0;
    if bytes.get(16) == Some(&b':') {
        second = number(17..19)? as f64;
        rest = 19;
        if bytes.get(19) == Some(&b'.') {
            let digits = bytes[20..]
                .iter()
                .take_while(|b| b.is_ascii_digit())
                .count();
            let fraction: f64 = format!("0.{}", value.get(20..20 + digits)?).parse().ok()?;
            second += fraction;
            rest = 20 + digits;
        }
    }
    ms += (hour * 3_600_000 + minute * 60_000) as f64 + second * 1_000.;
    match value.get(rest..)? {
        "" | "Z" | "z" => Some(ms),
        offset => {
            let sign = match offset.as_bytes().first()? {
                b'+' => 1.,
                b'-' => -1.,
                _ => return None,
            };
            let hours: f64 = offset.get(1..3)?.parse().ok()?;
            let minutes: f64 = offset.get(4..6).unwrap_or("0").parse().ok()?;
            Some(ms - sign * (hours * 3_600_000. + minutes * 60_000.))
        }
    }
}

/// The UTC day of an instant in milliseconds, `2024-03-05`: a key for
/// grouping, not for display (`crate::datetime` writes dates for reading).
pub(super) fn day_label(ms: f64) -> String {
    let (year, month, day) = crate::datetime::civil_from_days((ms / 86_400_000.).floor() as i64);
    format!("{year:04}-{month:02}-{day:02}")
}

// ---- The figures behind the plot.

/// Where each point sits along the bottom (#645): its time by date, or its
/// game number counting from `first_game` by game. Points without a readable
/// time or rating are left out.
pub(super) fn place_along_axis(
    points: &[RatingHistoryPoint],
    axis: HistoryAxis,
    first_game: i32,
) -> Vec<ChartPoint> {
    points
        .iter()
        .filter_map(|point| {
            let timestamp = parse_instant(&point.timestamp)?;
            point
                .rating
                .is_finite()
                .then_some((timestamp, point.rating))
        })
        .enumerate()
        .map(|(index, (timestamp, rating))| ChartPoint {
            timestamp,
            rating,
            at: match axis {
                HistoryAxis::Date => timestamp,
                HistoryAxis::Games => f64::from(first_game) + index as f64,
            },
        })
        .collect()
}

/// The points inside a zoomed stretch, ends included; all without one.
pub(super) fn points_in_zoom(
    points: &[ChartPoint],
    zoom: Option<(f64, f64)>,
) -> Cow<'_, [ChartPoint]> {
    match zoom {
        None => Cow::Borrowed(points),
        Some((start, end)) => Cow::Owned(
            points
                .iter()
                .filter(|point| point.at >= start && point.at <= end)
                .copied()
                .collect(),
        ),
    }
}

/// Round tick steps a reader can do arithmetic with.
fn nice_step(raw: f64) -> f64 {
    const STEPS: [f64; 10] = [5., 10., 20., 25., 50., 100., 200., 250., 500., 1_000.];
    STEPS
        .into_iter()
        .find(|step| *step >= raw)
        .unwrap_or(1_000.)
}

fn extent(values: impl Iterator<Item = f64>) -> Option<(f64, f64)> {
    values.fold(None, |range, value| match range {
        None => Some((value, value)),
        Some((min, max)) => Some((min.min(value), max.max(value))),
    })
}

/// At most [`MAX_RENDERED_POINTS`], keeping each bucket's low and high so the
/// line's spikes survive.
fn downsample(points: &[ChartPoint]) -> Cow<'_, [ChartPoint]> {
    if points.len() <= MAX_RENDERED_POINTS {
        return Cow::Borrowed(points);
    }
    let bucket = points.len().div_ceil(MAX_RENDERED_POINTS / 2);
    let mut sampled = vec![points[0]];
    let last = points.len() - 1;
    let mut start = 1;
    while start < last {
        let slice = &points[start..(start + bucket).min(last)];
        let mut minimum = slice[0];
        let mut maximum = slice[0];
        for point in slice {
            if point.rating < minimum.rating {
                minimum = *point;
            }
            if point.rating > maximum.rating {
                maximum = *point;
            }
        }
        if minimum.timestamp < maximum.timestamp {
            sampled.extend([minimum, maximum]);
        } else if minimum != maximum {
            sampled.extend([maximum, minimum]);
        } else {
            sampled.push(minimum);
        }
        start += bucket;
    }
    sampled.push(points[last]);
    Cow::Owned(sampled)
}

/// The plot's bounds over `view`, widened to hold the peak when it lies in
/// the stretch shown, padded in proportion with a small floor so a flat
/// history stays readable.
fn domain(view: &[ChartPoint], peak: Option<(f64, f64)>) -> Option<Domain> {
    let (min_time, max_time) = extent(view.iter().map(|point| point.at))?;
    let (mut min_rating, mut max_rating) = extent(view.iter().map(|point| point.rating))?;
    if let Some((at, rating)) = peak {
        if at >= min_time && at <= max_time {
            min_rating = min_rating.min(rating);
            max_rating = max_rating.max(rating);
        }
    }
    let padding = ((max_rating - min_rating) * 0.15).max(15.);
    let step = nice_step(((max_rating + padding) - (min_rating - padding)) / 4.);
    Some(Domain {
        min_time,
        max_time: max_time.max(min_time + 1.),
        min_rating: ((min_rating - padding) / step).floor() * step,
        max_rating: ((max_rating + padding) / step).ceil() * step,
        step,
    })
}

/// Turns data into positions in a plot box `width` wide.
#[derive(Clone, Copy)]
struct Projection {
    domain: Domain,
    width: f32,
}

impl Projection {
    fn plot_width(&self) -> f32 {
        (self.width - LEFT - RIGHT).max(1.)
    }

    fn x(&self, at: f64) -> f32 {
        let d = self.domain;
        LEFT + ((at - d.min_time) / (d.max_time - d.min_time)) as f32 * self.plot_width()
    }

    fn y(&self, rating: f64) -> f32 {
        let d = self.domain;
        TOP + (1. - ((rating - d.min_rating) / (d.max_rating - d.min_rating)) as f32)
            * (HEIGHT - TOP - BOTTOM)
    }

    fn at(&self, x: f32) -> f64 {
        let d = self.domain;
        d.min_time + f64::from((x - LEFT) / self.plot_width()) * (d.max_time - d.min_time)
    }
}

/// A place along the bottom, as a reader says it.
fn axis_label(axis: HistoryAxis, at: f64) -> String {
    match axis {
        HistoryAxis::Games => t_args(
            "playerCard.chart.gameNumber",
            &[("number", &format::number(at.round() as i64))],
        ),
        HistoryAxis::Date => crate::datetime::date((at / 1_000.).floor() as i64),
    }
}

impl ChartState {
    /// Re-read the points when the history changed, forgetting a zoom or a
    /// drag into the old one.
    fn update_source(&mut self, input: &ChartInput) {
        let source = Source {
            len: input.points.len(),
            first: input
                .points
                .first()
                .map(|p| p.timestamp.clone())
                .unwrap_or_default(),
            last: input
                .points
                .last()
                .map(|p| p.timestamp.clone())
                .unwrap_or_default(),
            last_rating: input.points.last().map_or(0., |p| p.rating),
            axis: input.axis,
            first_game: input.first_game,
        };
        if self.source.as_ref() != Some(&source) {
            self.all = Rc::new(place_along_axis(input.points, input.axis, input.first_game));
            self.source = Some(source);
            self.zoom = None;
            self.drag = None;
            self.hover_x = None;
        }
    }

    /// The x of a window position in the plot box.
    fn local_x(&self, position: Point<Pixels>) -> f32 {
        self.bounds
            .get()
            .map_or(LEFT, |bounds| f32::from(position.x - bounds.origin.x))
    }
}

/// The chart, or its empty notice when there is nothing to draw.
pub(super) fn render(
    state: &mut ChartState,
    input: ChartInput,
    access: fn(&mut PlayerCard) -> &mut ChartState,
    cx: &mut Context<PlayerCard>,
) -> AnyElement {
    let colors = tokens(cx).clone();
    state.update_source(&input);
    let all = state.all.clone();
    let view = points_in_zoom(&all, state.zoom);
    let axis = input.axis;

    // The peak's place along the bottom. By game it is the loaded game played
    // at that moment, and nowhere when the peak is outside what was loaded.
    let maximum = input.maximum.and_then(|maximum| {
        let time = parse_instant(&maximum.timestamp)?;
        if !maximum.rating.is_finite() {
            return None;
        }
        let at = match axis {
            HistoryAxis::Date => time,
            HistoryAxis::Games => all.iter().find(|point| point.timestamp == time)?.at,
        };
        Some(ChartPoint {
            timestamp: time,
            rating: maximum.rating,
            at,
        })
    });

    let Some(domain) = domain(&view, maximum.map(|m| (m.at, m.rating))) else {
        return parts::panel(cx)
            .bg(colors.bg)
            .flex()
            .items_center()
            .justify_center()
            .min_h(px(HEIGHT))
            .text_color(colors.muted)
            .child(t("playerCard.chart.empty"))
            .into_any_element();
    };
    let width = state
        .bounds
        .get()
        .map_or(FALLBACK_WIDTH, |bounds| f32::from(bounds.size.width));
    let projection = Projection { domain, width };
    let sampled: Vec<ChartPoint> = downsample(&view).into_owned();

    let hover = state.hover_x.and_then(|x| {
        sampled.iter().copied().min_by(|a, b| {
            (projection.x(a.at) - x)
                .abs()
                .total_cmp(&(projection.x(b.at) - x).abs())
        })
    });

    let selection = state.drag.and_then(|(start, end)| {
        let low = projection.at(start.min(end));
        let high = projection.at(start.max(end));
        let chosen: Vec<&ChartPoint> = view
            .iter()
            .filter(|point| point.at >= low && point.at <= high)
            .collect();
        let (first, last) = (chosen.first()?, chosen.last()?);
        let (min, max) = extent(chosen.iter().map(|point| point.rating))?;
        Some(Selection {
            start: first.at,
            end: last.at,
            min,
            max,
            change: last.rating - first.rating,
            games: chosen.len(),
        })
    });

    // The peak: the server's when it is known and placed, else the highest
    // point shown.
    let peak = maximum
        .or_else(|| {
            view.iter().copied().reduce(|best, point| {
                if point.rating > best.rating {
                    point
                } else {
                    best
                }
            })
        })
        .filter(|peak| peak.at >= domain.min_time && peak.at <= domain.max_time);
    let show_peak = input.show_maximum && peak.is_some();

    let mut y_ticks = Vec::new();
    let mut tick = domain.min_rating;
    while tick <= domain.max_rating + 0.001 {
        y_ticks.push(tick);
        tick += domain.step;
    }
    let x_ticks: Vec<f64> = (0..X_TICKS)
        .map(|index| {
            domain.min_time
                + (domain.max_time - domain.min_time) * index as f64 / (X_TICKS - 1) as f64
        })
        .collect();

    let bar = |cx: &App| {
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_x(colors.space(3))
            .gap_y(colors.space(1))
            .mb(colors.space(2))
            .px(colors.space(3))
            .py(colors.space(2))
            .rounded(colors.radius("md"))
            .bg(tokens(cx).surface)
            .text_size(px(12.))
            .text_color(colors.muted)
    };
    let strong = |text: String| {
        div()
            .text_color(colors.text)
            .font_weight(FontWeight::SEMIBOLD)
            .child(text)
    };

    let head = if let Some(selection) = &selection {
        let (start, end) = (selection.start, selection.end);
        let change = selection.change;
        let change_text = format!(
            "{}{}",
            if change >= 0. { "+" } else { "" },
            change.round() as i64
        );
        let mut row = bar(cx)
            .child(strong(t_args(
                "playerCard.chart.range",
                &[
                    ("start", &axis_label(axis, start)),
                    ("end", &axis_label(axis, end)),
                ],
            )))
            .child(div().child(t_args(
                "playerCard.chart.games",
                &[("count", &format::number(selection.games as i64))],
            )))
            .child(
                div()
                    .flex()
                    .gap(px(4.))
                    .child(t("playerCard.chart.low"))
                    .child(strong(format!("{:.0}", selection.min))),
            )
            .child(
                div()
                    .flex()
                    .gap(px(4.))
                    .child(t("playerCard.chart.high"))
                    .child(strong(format!("{:.0}", selection.max))),
            )
            .child(
                div()
                    .text_color(if change >= 0. {
                        colors.color("ok-text")
                    } else {
                        colors.color("error-text")
                    })
                    .child(change_text),
            )
            .child(div().flex_1());
        if selection.games > 1 {
            row = row.child(
                crate::controls::button("rating-chart-zoom")
                    .ghost()
                    .xsmall()
                    .label(t("playerCard.chart.zoomIn"))
                    .on_click(cx.listener(move |card, _, _, cx| {
                        let state = access(card);
                        state.zoom = Some((start, end));
                        state.drag = None;
                        cx.notify();
                    })),
            );
        }
        Some(
            row.child(
                crate::controls::button("rating-chart-clear")
                    .ghost()
                    .xsmall()
                    .label(t("playerCard.chart.clear"))
                    .on_click(cx.listener(move |card, _, _, cx| {
                        access(card).drag = None;
                        cx.notify();
                    })),
            ),
        )
    } else {
        state.zoom.map(|(start, end)| {
            bar(cx)
                .child(strong(t_args(
                    "playerCard.chart.zoomed",
                    &[
                        ("start", &axis_label(axis, start)),
                        ("end", &axis_label(axis, end)),
                    ],
                )))
                .child(div().flex_1())
                .child(
                    crate::controls::button("rating-chart-zoom-reset")
                        .ghost()
                        .xsmall()
                        .label(t("playerCard.chart.zoomReset"))
                        .on_click(cx.listener(move |card, _, _, cx| {
                            access(card).zoom = None;
                            cx.notify();
                        })),
                )
        })
    };

    // The canvas paints in the plot box's real pixels; everything it needs is
    // moved into it.
    let paint = {
        let sampled = sampled.clone();
        let y_ticks = y_ticks.clone();
        let drag = state.drag;
        let bounds_cell = state.bounds.clone();
        let colors = colors.clone();
        canvas(
            move |bounds, _, _| bounds_cell.set(Some(bounds)),
            move |bounds, _, window, _| {
                let projection = Projection {
                    domain,
                    width: f32::from(bounds.size.width),
                };
                let origin = bounds.origin;
                let at = |x: f32, y: f32| point(origin.x + px(x), origin.y + px(y));
                let right = projection.width - RIGHT;
                let baseline = HEIGHT - BOTTOM;
                for tick in &y_ticks {
                    let y = projection.y(*tick);
                    window.paint_quad(fill(
                        Bounds::new(at(LEFT, y), size(px(right - LEFT), px(1.))),
                        colors.border,
                    ));
                }
                window.paint_quad(fill(
                    Bounds::new(at(LEFT, baseline), size(px(right - LEFT), px(1.))),
                    colors.border_strong,
                ));
                if let (Some(first), Some(last)) = (sampled.first(), sampled.last()) {
                    let mut area = PathBuilder::fill();
                    area.move_to(at(LEFT, baseline));
                    for point in &sampled {
                        area.line_to(at(projection.x(point.at), projection.y(point.rating)));
                    }
                    area.line_to(at(projection.x(last.at), baseline));
                    area.close();
                    if let Ok(area) = area.build() {
                        window.paint_path(area, colors.text.opacity(0.07));
                    }
                    let mut line = PathBuilder::stroke(px(1.5));
                    line.move_to(at(projection.x(first.at), projection.y(first.rating)));
                    for point in sampled.iter().skip(1) {
                        line.line_to(at(projection.x(point.at), projection.y(point.rating)));
                    }
                    if sampled.len() == 1 {
                        line.line_to(at(projection.x(first.at) + 0.5, projection.y(first.rating)));
                    }
                    if let Ok(line) = line.build() {
                        window.paint_path(line, colors.text.opacity(0.85));
                    }
                }
                if let Some(peak) = peak.filter(|_| show_peak) {
                    let (x, y) = (projection.x(peak.at), projection.y(peak.rating));
                    let mut dashed = PathBuilder::stroke(px(1.)).dash_array(&[px(4.), px(5.)]);
                    dashed.move_to(at(LEFT, y));
                    dashed.line_to(at(right, y));
                    if let Ok(dashed) = dashed.build() {
                        window.paint_path(dashed, colors.muted.opacity(0.7));
                    }
                    window.paint_quad(quad(
                        Bounds::new(at(x - 3.5, y - 3.5), size(px(7.), px(7.))),
                        px(3.5),
                        colors.bg,
                        px(1.5),
                        colors.muted,
                        BorderStyle::Solid,
                    ));
                }
                if let Some((start, end)) = drag.filter(|(start, end)| (end - start).abs() > 1.) {
                    let rect = Bounds::new(
                        at(start.min(end), TOP),
                        size(px((end - start).abs()), px(HEIGHT - TOP - BOTTOM)),
                    );
                    window.paint_quad(quad(
                        rect,
                        px(0.),
                        colors.color("accent-glow"),
                        px(1.),
                        colors.accent,
                        BorderStyle::Solid,
                    ));
                }
                if let Some(hover) = hover {
                    let (x, y) = (projection.x(hover.at), projection.y(hover.rating));
                    let mut cross = PathBuilder::stroke(px(1.)).dash_array(&[px(3.), px(3.)]);
                    cross.move_to(at(x, TOP));
                    cross.line_to(at(x, baseline));
                    if let Ok(cross) = cross.build() {
                        window.paint_path(cross, colors.muted);
                    }
                    window.paint_quad(quad(
                        Bounds::new(at(x - 5., y - 5.), size(px(10.), px(10.))),
                        px(5.),
                        colors.accent,
                        px(2.),
                        colors.bg,
                        BorderStyle::Solid,
                    ));
                }
            },
        )
        .absolute()
        .inset_0()
    };

    let label = |text: String| {
        div()
            .text_size(px(11.))
            .text_color(colors.muted)
            .whitespace_nowrap()
            .child(text)
    };
    let y_labels = y_ticks.iter().map(|tick| {
        label(format!("{tick:.0}"))
            .absolute()
            .left_0()
            .w(px(LEFT - 10.))
            .top(px(projection.y(*tick) - 8.))
            .flex()
            .justify_end()
    });
    // Evenly spread from the plot's left edge to its right: the first label
    // starts at the edge, the last ends at it, the rest sit between.
    let x_labels = div()
        .absolute()
        .left(px(LEFT))
        .right(px(RIGHT))
        .top(px(HEIGHT - 22.))
        .flex()
        .justify_between()
        .children(x_ticks.iter().map(|tick| label(axis_label(axis, *tick))));

    // The peak's label flips to the left of the marker in the right-hand
    // third, so it never runs off the plot.
    let peak_label = peak.filter(|_| show_peak).map(|peak| {
        let share = ((peak.at - domain.min_time) / (domain.max_time - domain.min_time)) as f32;
        let text = t_args(
            "playerCard.chart.peak",
            &[("rating", &format!("{:.0}", peak.rating))],
        );
        let holder = div()
            .absolute()
            .left(px(LEFT))
            .right(px(RIGHT))
            .top(px(projection.y(peak.rating) - 22.))
            .h(px(16.));
        let text = label(text)
            .font_weight(FontWeight::MEDIUM)
            .absolute()
            .top_0();
        if share > 0.66 {
            holder.child(text.right(relative(1. - share)).mr(px(9.)))
        } else {
            holder.child(text.left(relative(share)).ml(px(9.)))
        }
    });

    let tooltip = hover.map(|hover| {
        let x = projection.x(hover.at);
        let y = projection.y(hover.rating);
        let card = div()
            .absolute()
            .top(px(y - 26.))
            .flex()
            .flex_col()
            .gap(px(1.))
            .px(colors.space(3))
            .py(colors.space(2))
            .bg(colors.surface_raised)
            .border_1()
            .border_color(colors.border)
            .rounded(colors.radius("md"))
            .shadow(colors.popover_shadow())
            .whitespace_nowrap()
            .child(
                div()
                    .text_size(px(15.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(format!("{:.0}", hover.rating)),
            )
            .when(axis == HistoryAxis::Games, |this| {
                this.child(label(axis_label(axis, hover.at)))
            })
            .child(label(crate::datetime::short_date_time(
                (hover.timestamp / 1_000.).floor() as i64,
            )));
        if x > width / 2. {
            card.right(px(width - x + 14.))
        } else {
            card.left(px(x + 14.))
        }
    });

    let plot = div()
        .id("rating-chart")
        .role(Role::Image)
        .aria_label(t_args(
            "playerCard.chart.aria",
            &[("count", &view.len().to_string())],
        ))
        .relative()
        .w_full()
        .h(px(HEIGHT))
        .cursor_crosshair()
        .child(paint)
        .children(y_labels)
        .child(x_labels)
        .children(peak_label)
        .children(tooltip)
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |card, event: &MouseDownEvent, _, cx| {
                let state = access(card);
                let x = state.local_x(event.position);
                state.drag = Some((x, x));
                cx.notify();
            }),
        )
        .on_mouse_move(cx.listener(move |card, event: &MouseMoveEvent, _, cx| {
            let state = access(card);
            let x = state.local_x(event.position);
            if event.pressed_button == Some(MouseButton::Left) {
                if let Some(drag) = state.drag.as_mut() {
                    drag.1 = x;
                }
            }
            state.hover_x = Some(x);
            cx.notify();
        }))
        .on_hover(cx.listener(move |card, hovered: &bool, _, cx| {
            if !*hovered {
                access(card).hover_x = None;
                cx.notify();
            }
        }));

    parts::panel(cx)
        .bg(colors.bg)
        .pt(colors.space(3))
        .px(colors.space(3))
        .pb(colors.space(2))
        .children(head)
        .child(plot)
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    // `gpui_kit::*` brings GPUI's own `test` attribute; the standard one is meant.
    use std::prelude::rust_2021::test;

    fn point(at: f64) -> ChartPoint {
        ChartPoint {
            timestamp: at,
            at,
            rating: 1_000. + at,
        }
    }

    fn history(timestamps: &[&str]) -> Vec<RatingHistoryPoint> {
        timestamps
            .iter()
            .map(|timestamp| RatingHistoryPoint {
                timestamp: timestamp.to_string(),
                rating: 1_500.,
                mean: 1_600.,
                deviation: 50.,
            })
            .collect()
    }

    #[test]
    fn zoom_keeps_the_marked_stretch_with_its_ends() {
        let points: Vec<ChartPoint> = [1., 2., 3., 4., 5.].into_iter().map(point).collect();
        let zoomed = points_in_zoom(&points, Some((2., 4.)));
        assert_eq!(
            zoomed.iter().map(|p| p.at).collect::<Vec<_>>(),
            vec![2., 3., 4.]
        );
        assert_eq!(points_in_zoom(&points, None).len(), 5);
    }

    #[test]
    fn places_points_by_date_or_by_game() {
        let points = history(&[
            "2024-01-01T00:00:00Z",
            "2024-01-02T00:00:00Z",
            "2024-03-01T00:00:00Z",
        ]);
        let by_date = place_along_axis(&points, HistoryAxis::Date, 1);
        assert_eq!(by_date[1].at - by_date[0].at, 86_400_000.);
        let by_game = place_along_axis(&points, HistoryAxis::Games, 3_448);
        assert_eq!(
            by_game.iter().map(|p| p.at).collect::<Vec<_>>(),
            vec![3_448., 3_449., 3_450.]
        );
    }

    #[test]
    fn reads_and_writes_instants() {
        assert_eq!(parse_instant("1970-01-01T00:00:00Z"), Some(0.));
        assert_eq!(parse_instant("1970-01-02"), Some(86_400_000.));
        assert_eq!(parse_instant("1970-01-01T01:00:00+01:00"), Some(0.));
        assert_eq!(parse_instant("1970-01-01T00:00:01.5Z"), Some(1_500.));
        assert_eq!(parse_instant("not a date"), None);
        let ms = parse_instant("2024-03-05T18:42:11Z").unwrap();
        assert_eq!(day_label(ms), "2024-03-05");
        assert_eq!(
            day_label(parse_instant("2000-02-29T12:00:00Z").unwrap()),
            "2000-02-29"
        );
    }

    #[test]
    fn widens_the_ratings_to_round_ticks() {
        let points: Vec<ChartPoint> = [0., 10.]
            .into_iter()
            .map(|at| ChartPoint {
                timestamp: at,
                at,
                rating: if at == 0. { 1_480. } else { 1_610. },
            })
            .collect();
        let domain = domain(&points, None).unwrap();
        assert_eq!(domain.step, 50.);
        assert!(domain.min_rating <= 1_480. - 15.);
        assert!(domain.max_rating >= 1_610. + 15.);
        assert_eq!(domain.min_rating % domain.step, 0.);
    }

    #[test]
    fn downsampling_keeps_the_ends_and_the_cap() {
        let points: Vec<ChartPoint> = (0..10_000).map(|at| point(at as f64)).collect();
        let sampled = downsample(&points);
        assert!(sampled.len() <= MAX_RENDERED_POINTS + 2);
        assert_eq!(sampled.first(), points.first());
        assert_eq!(sampled.last(), points.last());
    }
}
