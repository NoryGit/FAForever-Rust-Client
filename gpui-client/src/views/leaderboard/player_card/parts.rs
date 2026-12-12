//! The shapes the profile's tabs share, ported from
//! `ui/src/features/player-card/StatParts.tsx`, `HistoryBar.tsx` and
//! `HistoryFailure.tsx`: the figure tiles across the top, the card a table or
//! chart sits in, the win, draw and loss bar, a rating change in its colour,
//! the bar saying how much of the history the figures cover, and a failure
//! notice with Retry. One set, so the tabs read as parts of the same card.

use faf_domain::state::PlayerMapStats;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{Icon, IconName, Sizable};
use gpui_kit::prelude::*;
use gpui_kit::*;

use super::PlayerCard;
use crate::i18n::{t, t_args};
use crate::theme::tokens;
use crate::views::leaderboard::format;

/// Wins, losses and draws.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Record3 {
    pub wins: i32,
    pub losses: i32,
    pub draws: i32,
}

/// One figure tile: an uppercase label, the value large, and what it is made
/// of under it.
#[derive(Default)]
pub struct StatTile {
    pub label: String,
    pub value: String,
    /// One quiet line of context under the value.
    pub detail: Option<String>,
    /// The record the value is made of, drawn as a bar under it.
    pub record: Option<Record3>,
    /// A value that is nothing yet: drawn quieter, like an unknown fact.
    pub empty: bool,
}

impl StatTile {
    pub fn new(label: impl Into<String>, value: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            value: value.into(),
            ..Default::default()
        }
    }

    pub fn detail(mut self, detail: impl Into<String>) -> Self {
        self.detail = Some(detail.into());
        self
    }

    pub fn record(mut self, record: Record3) -> Self {
        self.record = Some(record);
        self
    }

    pub fn empty(mut self, empty: bool) -> Self {
        self.empty = empty;
        self
    }
}

/// A raised panel with the card's one-pixel border, the web client's
/// `surface-panel`.
pub fn panel(cx: &App) -> Div {
    let colors = tokens(cx);
    div()
        .bg(colors.surface)
        .border_1()
        .border_color(colors.border)
        .rounded(colors.radius("lg"))
}

/// An uppercase eyebrow label (11 px, the floor): a card's heading, in the
/// muted colour as `.player-tab-card-head h3`.
pub fn eyebrow(text: impl Into<SharedString>, cx: &App) -> Div {
    div()
        .text_size(px(11.))
        .font_weight(FontWeight(650.))
        .text_color(tokens(cx).muted)
        .truncate()
        .child(text.into().to_uppercase())
}

/// The ground of the strips that inform about the cards rather than being
/// one: `color-mix(in srgb, var(--color-bg) 45%, var(--color-surface))`.
pub fn tint(cx: &App) -> Hsla {
    let colors = tokens(cx);
    colors.surface.blend(colors.bg.opacity(0.45))
}

/// The figures a tab opens on, `columns` to a row.
pub fn stat_tiles(tiles: Vec<StatTile>, columns: usize, cx: &App) -> Div {
    let colors = tokens(cx).clone();
    let columns = columns.max(1);
    let mut rows = div().flex().flex_col().gap(colors.space(3));
    let mut tiles = tiles.into_iter().peekable();
    while tiles.peek().is_some() {
        let mut row = div().flex().gap(colors.space(3));
        for slot in 0..columns {
            match tiles.next() {
                Some(tile) => row = row.child(stat_tile(tile, cx).flex_1().min_w_0()),
                None => {
                    row = row.child(div().id(("stat-gap", slot)).flex_1().min_w_0());
                }
            }
        }
        rows = rows.child(row);
    }
    rows
}

fn stat_tile(tile: StatTile, cx: &App) -> Div {
    let colors = tokens(cx).clone();
    panel(cx)
        .flex()
        .flex_col()
        .gap(px(4.))
        .px(colors.space(4))
        .pt(colors.space(3))
        .pb(px(14.))
        // The label quieter than a card heading (`.player-stat-tile dt`).
        .child(eyebrow(tile.label, cx).text_color(colors.subtle))
        .child(
            div()
                .text_size(px(24.))
                .font_weight(FontWeight(650.))
                .line_height(relative(1.15))
                .truncate()
                .text_color(if tile.empty {
                    colors.subtle
                } else {
                    colors.text
                })
                .child(tile.value),
        )
        .when_some(tile.record, |this, record| {
            this.child(div().pt(px(4.)).child(record_bar(record, 6., cx)))
        })
        .when_some(tile.detail, |this, detail| {
            this.child(
                div()
                    .text_size(px(12.))
                    .text_color(colors.muted)
                    .truncate()
                    .child(detail),
            )
        })
}

/// A table or chart under an eyebrow heading: the title, an optional count
/// beside it and the card's own controls at the far end. `footnote` is what
/// the reader is owed about the card's numbers.
pub fn tab_card(
    title: impl Into<SharedString>,
    count: Option<String>,
    actions: Option<AnyElement>,
    footnote: Option<String>,
    body: impl IntoElement,
    cx: &App,
) -> Div {
    let colors = tokens(cx).clone();
    panel(cx)
        .flex()
        .flex_col()
        .min_w_0()
        .gap(px(10.))
        .pt(px(14.))
        .px(colors.space(4))
        .pb(colors.space(4))
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap(colors.space(3))
                .min_h(px(28.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(colors.space(2))
                        .min_w_0()
                        .child(eyebrow(title, cx))
                        .when_some(count, |this, count| this.child(count_chip(count, cx))),
                )
                .when_some(actions, |this, actions| {
                    this.child(
                        div()
                            .flex()
                            .items_center()
                            .gap(colors.space(2))
                            .child(actions),
                    )
                }),
        )
        .child(body)
        .when_some(footnote, |this, note| this.child(footnote_band(note, cx)))
}

/// `.player-tab-card-footnote`: what the reader is owed about a card's
/// numbers, on the tinted ground across the card's foot.
pub fn footnote_band(note: impl Into<SharedString>, cx: &App) -> Div {
    let colors = tokens(cx).clone();
    let radius = colors.radius("lg") - px(1.);
    div()
        .flex()
        .items_start()
        .gap(colors.space(2))
        .mx(-colors.space(4))
        .mb(-colors.space(4))
        .px(colors.space(4))
        .py(px(10.))
        .bg(tint(cx))
        .border_t_1()
        .border_color(colors.border)
        .rounded_bl(radius)
        .rounded_br(radius)
        .text_size(px(12.))
        .line_height(relative(1.45))
        .text_color(colors.muted)
        .child(
            div()
                .flex_none()
                .mt(px(2.))
                .text_color(colors.subtle)
                .child(Icon::new(IconName::Info).size(px(13.))),
        )
        .child(div().flex_1().min_w_0().child(note.into()))
}

/// The small count beside a card's title (`.player-overview-count`):
/// square-cornered on a raised ground.
pub fn count_chip(count: impl Into<SharedString>, cx: &App) -> Div {
    let colors = tokens(cx);
    div()
        .flex_none()
        .px(px(6.))
        .py(px(1.))
        .rounded(colors.radius("sm") - px(2.))
        .bg(colors.surface_raised)
        .border_1()
        .border_color(colors.border)
        .text_size(px(11.))
        .text_color(colors.text)
        .child(count.into())
}

/// Wins, draws and losses as one bar, each part as long as its count.
pub fn record_bar(record: Record3, height: f32, cx: &App) -> Div {
    let colors = tokens(cx).clone();
    let bar = div()
        .flex()
        .h(px(height))
        .min_w(px(24.))
        .gap(px(2.))
        .overflow_hidden()
        .rounded(px(3.));
    if record.wins + record.losses + record.draws == 0 {
        return bar.bg(colors.surface_raised);
    }
    let part = |count: i32, color: Hsla| {
        (count > 0).then(|| div().h_full().flex_grow(count as f32).bg(color))
    };
    // Softened into the card as `.player-record-bar > .is-win` and
    // `.is-loss`; a draw in the strong border colour.
    bar.children(part(
        record.wins,
        colors.surface.blend(colors.ok.opacity(0.7)),
    ))
    .children(part(record.draws, colors.border_strong))
    .children(part(
        record.losses,
        colors.surface.blend(colors.error.opacity(0.6)),
    ))
}

/// The colour a rating change reads in: a gain green, a loss red, none plain.
pub fn signed_color(value: f64, cx: &App) -> Hsla {
    let colors = tokens(cx);
    if value > 0.0 {
        colors.color("ok-text")
    } else if value < 0.0 {
        colors.color("error-text")
    } else {
        colors.text
    }
}

/// `text` in the colour of the change it reads.
pub fn signed(value: f64, text: impl Into<SharedString>, cx: &App) -> Div {
    div().text_color(signed_color(value, cx)).child(text.into())
}

/// A record as three numbers, each in its outcome's colour, between
/// `separator`s ("12 / 9 / 1").
pub fn record_text(record: Record3, separator: &str, cx: &App) -> Div {
    let colors = tokens(cx);
    div()
        .flex()
        .child(
            div()
                .text_color(colors.color("ok-text"))
                .child(format::number(record.wins.into())),
        )
        .child(separator.to_string())
        .child(
            div()
                .text_color(colors.color("error-text"))
                .child(format::number(record.losses.into())),
        )
        .child(separator.to_string())
        .child(
            div()
                .text_color(colors.muted)
                .child(format::number(record.draws.into())),
        )
}

/// A muted sentence where a tab has nothing to show
/// (`.player-tab-card-empty`).
pub fn empty(text: impl Into<SharedString>, cx: &App) -> Div {
    div()
        .py(tokens(cx).space(4))
        .text_size(px(13.))
        .text_color(tokens(cx).muted)
        .child(text.into())
}

/// A failure said in a plain sentence, the reason as it was sent on hover,
/// and Retry beside it. An empty reason falls back to `fallback_key`.
pub fn failure(
    id: impl Into<ElementId>,
    reason: &str,
    fallback_key: &str,
    on_retry: impl Fn(&mut Window, &mut App) + 'static,
    cx: &App,
) -> Stateful<Div> {
    let colors = tokens(cx).clone();
    let id = id.into();
    let sentence = if reason.trim().is_empty() {
        t(fallback_key)
    } else {
        format::plain_error(reason)
    };
    let detail = reason.trim().to_string();
    div()
        .id(id.clone())
        .flex()
        .items_center()
        .gap(colors.space(3))
        .px(colors.space(3))
        .py(colors.space(2))
        .rounded(colors.radius("md"))
        .border_1()
        .border_color(colors.error.opacity(0.4))
        .bg(colors.error.opacity(0.08))
        .text_color(colors.color("error-text"))
        .child(div().flex_1().min_w_0().child(sentence))
        .when(!detail.is_empty(), |this| this.tooltip(tip(detail)))
        .child(
            crate::controls::button(("retry", id_hash(&id)))
                .small()
                .label(t("common.retry"))
                .on_click(move |_, window, cx| on_retry(window, cx)),
        )
}

fn id_hash(id: &ElementId) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    id.hash(&mut hasher);
    hasher.finish()
}

/// The bar every history tab (Results, Maps, Statistics) opens on: how much
/// of the player's history the figures cover, and the way to the rest. Only
/// while part of the history is unread; `start` is the tab's own control for
/// the whole view, drawn at the bar's start (or alone once all is read).
/// `full` is `PlayerCard::history_full(player_id)`, passed in because a tab
/// cannot read the card entity while the card is being drawn.
pub fn history_bar(
    stats: &PlayerMapStats,
    player_id: i32,
    full: bool,
    start: Option<AnyElement>,
    cx: &mut Context<PlayerCard>,
) -> Option<AnyElement> {
    let colors = tokens(cx).clone();
    if !stats.truncated {
        return start.map(|start| div().flex().items_center().child(start).into_any_element());
    }
    let scope = t_args(
        "playerCard.history.gameCount.last",
        &[("count", &format::number(stats.total_games.into()))],
    );
    let explanation = if full {
        t("playerCard.maps.truncated")
    } else {
        t("playerCard.history.recentOnly")
    };
    Some(
        // `.player-history-bar`: on the tinted ground, the tab's own
        // control set apart by a rule, the load button at the far end.
        panel(cx)
            .flex()
            .flex_wrap()
            .items_center()
            .gap_x(colors.space(3))
            .gap_y(colors.space(2))
            .min_h(px(48.))
            .py(colors.space(2))
            .pr(colors.space(2))
            .pl(if start.is_some() {
                colors.space(2)
            } else {
                colors.space(4)
            })
            .bg(tint(cx))
            .when_some(start, |this, start| {
                this.child(
                    div()
                        .flex_none()
                        .flex()
                        .items_center()
                        .pr(colors.space(3))
                        .border_r_1()
                        .border_color(colors.border)
                        .child(start),
                )
            })
            .child(
                div()
                    .flex()
                    .flex_1()
                    .flex_wrap()
                    .min_w_0()
                    .items_center()
                    .gap_x(colors.space(2))
                    .gap_y(px(2.))
                    .text_size(px(13.))
                    .child(
                        Icon::new(IconName::Loader)
                            .size(px(14.))
                            .text_color(colors.subtle),
                    )
                    .child(div().font_weight(FontWeight::SEMIBOLD).child(scope))
                    .child(
                        div()
                            .min_w_0()
                            .text_size(px(12.))
                            .text_color(colors.muted)
                            .child(explanation),
                    ),
            )
            .when(!full, |this| {
                this.child(
                    crate::controls::button("history-load-all")
                        .h(px(30.))
                        .px(px(12.))
                        .text_size(px(12.))
                        .ml_auto()
                        .icon(Icon::new(IconName::ArrowDown).size(px(14.)))
                        .label(t("playerCard.history.loadAll"))
                        .on_click(cx.listener(move |card, _, _, cx| {
                            card.load_full_history(player_id, cx);
                        })),
                )
            })
            .into_any_element(),
    )
}

/// The failure notice of a history tab, with Retry asking for the same scan.
pub fn history_failure(error: &str, player_id: i32, cx: &mut Context<PlayerCard>) -> AnyElement {
    let card = cx.entity().downgrade();
    failure(
        "history-failure",
        error,
        "playerCard.maps.failed",
        move |_, cx| {
            let _ = card.update(cx, |card, cx| card.retry_history(player_id, cx));
        },
        cx,
    )
    .into_any_element()
}

/// A plain text tooltip for a `div`.
pub fn tip(text: impl Into<SharedString>) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    let text: SharedString = text.into();
    move |window, cx| Tooltip::new(text.clone()).build(window, cx)
}
