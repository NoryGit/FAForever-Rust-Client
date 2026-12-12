//! The player card's Overview tab, a port of
//! `ui/src/features/player-card/PlayerOverview.tsx` with the private note
//! card of `ui/src/shared/components/PlayerNoteEditor.tsx`: the queues as
//! tiles across the card, then the factions, the note, the clan, the
//! account's facts, the latest former names and the avatars (a picker on
//! your own card) as cards in two columns.

use faf_domain::state::{
    AvatarListStatus, LobbyCommand, PlayerCardProfile, PlayerCardStatus, PlayerLeaguePlacement,
    PlayerRatingSummary, SettingsCommand,
};
use gpui_kit::component::button::ButtonVariants;
use gpui_kit::component::input::{InputEvent, Textarea, TextareaState};
use gpui_kit::component::{Icon, IconName, Sizable};
use gpui_kit::prelude::*;
use gpui_kit::*;

use super::parts::{self, tip};
use super::statistics::{
    faction_color, faction_label, faction_records, played_hours, StatisticsView,
};
use super::{CardTab, PlayerCard};
use crate::i18n::{t, t_args};
use crate::theme::tokens;
use crate::views::leaderboard::format;
use crate::views::leaderboard::format::division_label;

/// The longest private note, the same bound the settings apply on save
/// (`PLAYER_NOTE_CHARACTER_LIMIT`).
const NOTE_LIMIT: usize = 150;

/// The private note being written.
struct NoteEditor {
    input: Entity<TextareaState>,
    /// The note it started from: Clear is offered only for a saved one.
    initial: String,
    _subscription: Subscription,
}

#[derive(Default)]
pub(super) struct State {
    /// The queues without games or a placement, shown on request.
    show_unplayed: bool,
    /// The list of sections that could not be loaded, opened.
    warnings_open: bool,
    note: Option<NoteEditor>,
    tile_focus: Vec<FocusHandle>,
    clan_focus: Option<FocusHandle>,
}

/// One queue as the overview lists it: its rating, its league placement, or
/// both.
#[derive(Debug, Clone, PartialEq)]
struct QueueRow {
    technical_name: String,
    rating: Option<PlayerRatingSummary>,
    placement: Option<PlayerLeaguePlacement>,
}

/// The profile's queues, one row each, with the league placement on the row
/// of the board it belongs to. A placement whose board has no rating still
/// gets its row, after the rated ones; the first placement per board (the
/// highest, as the backend sends them) is the one shown. Returns the queues
/// somebody has a game or a placement in, and the rest.
fn queue_rows(profile: &PlayerCardProfile) -> (Vec<QueueRow>, Vec<QueueRow>) {
    let mut placements: Vec<&PlayerLeaguePlacement> = Vec::new();
    for placement in &profile.league_placements {
        if !placements
            .iter()
            .any(|held| held.technical_name == placement.technical_name)
        {
            placements.push(placement);
        }
    }
    let placement_for = |name: &str| {
        placements
            .iter()
            .find(|placement| placement.technical_name == name)
            .map(|placement| (*placement).clone())
    };
    let mut rows: Vec<QueueRow> = profile
        .ratings
        .iter()
        .map(|rating| QueueRow {
            technical_name: rating.technical_name.clone(),
            rating: Some(rating.clone()),
            placement: placement_for(&rating.technical_name),
        })
        .collect();
    for placement in &placements {
        if !rows
            .iter()
            .any(|row| row.technical_name == placement.technical_name)
        {
            rows.push(QueueRow {
                technical_name: placement.technical_name.clone(),
                rating: None,
                placement: Some((*placement).clone()),
            });
        }
    }
    rows.into_iter().partition(|row| {
        row.rating
            .as_ref()
            .is_some_and(|rating| rating.games_played > 0)
            || row.placement.is_some()
    })
}

/// How many columns the queue tiles take: every queue a player normally has
/// (up to six) in one row, fewer than four still a quarter each, more (which
/// only "show all" produces) over two rows.
fn queue_tile_columns(count: usize) -> usize {
    if count <= 6 {
        count.max(4)
    } else {
        count.div_ceil(2)
    }
}

/// The client a user agent belongs to, as the web client words it.
fn format_user_agent(user_agent: &str) -> String {
    let trimmed = user_agent.trim();
    if trimmed.is_empty() {
        return t("common.notAvailable");
    }
    let lower = trimmed.to_lowercase();
    if lower.contains("rust") || lower.contains("forge") {
        "Rust client".into()
    } else if lower.contains("python") {
        "Python client".into()
    } else if lower.contains("faf-client") || lower.contains("java") || lower.contains("downlord") {
        "Java client".into()
    } else {
        trimmed.into()
    }
}

/// A placement's tier ("Gold II"), or `None` for one without a division.
fn placement_label(placement: &PlayerLeaguePlacement) -> Option<String> {
    if placement.division.trim().is_empty() {
        return None;
    }
    let name = division_label(&placement.division);
    let numeral = placement.subdivision.trim();
    Some(if numeral.is_empty() {
        name
    } else {
        t_args(
            "leagues.tier",
            &[("division", &name), ("subdivision", numeral)],
        )
    })
}

fn display_date(value: &str) -> String {
    if value.is_empty() {
        t("common.notAvailable")
    } else {
        format::date(value)
    }
}

pub(super) fn render(
    card: &mut PlayerCard,
    profile: &PlayerCardProfile,
    _window: &mut Window,
    cx: &mut Context<PlayerCard>,
) -> AnyElement {
    let colors = tokens(cx).clone();
    let player_id = profile.player_id;
    let (is_me, note, selecting, select_failed) = card.read(cx, |state| {
        (
            state.auth.player.as_ref().map(|player| player.id) == Some(player_id),
            state
                .settings
                .social
                .note_for(player_id)
                .map(|note| note.note.clone())
                .unwrap_or_default(),
            state.lobby.avatar_selection_status == AvatarListStatus::Loading,
            state.lobby.avatar_selection_status == AvatarListStatus::Failed,
        )
    });

    let notices = notices(card, profile, cx);
    let queues = queue_tiles(card, profile, cx);

    // Everything else as cards in two columns that even themselves out, so
    // neither side runs on with the other empty beside it. Each card comes
    // with a rough height, and goes to the shorter column.
    let mut cards: Vec<(f32, AnyElement)> = Vec::new();
    if let Some(card) = faction_summary(profile, cx) {
        cards.push(card);
    }
    // A private note is about somebody else; your own card has none.
    if !is_me {
        cards.push(note_card(card, profile, &note, cx));
    }
    if let Some(card) = clan_block(card, profile, is_me, cx) {
        cards.push(card);
    }
    cards.push(account_facts(card, profile, cx));
    if let Some(card) = former_names(profile, cx) {
        cards.push(card);
    }
    if let Some(card) = avatars(profile, is_me, selecting, select_failed, cx) {
        cards.push(card);
    }
    let (mut left, mut right) = (Vec::new(), Vec::new());
    let (mut left_height, mut right_height) = (0., 0.);
    for (height, element) in cards {
        if left_height <= right_height {
            left_height += height;
            left.push(element);
        } else {
            right_height += height;
            right.push(element);
        }
    }
    let column = |cards: Vec<AnyElement>| {
        div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(colors.space(4))
            .children(cards)
    };

    div()
        .flex()
        .flex_col()
        .gap(colors.space(4) + colors.space(2))
        .children(notices)
        .child(queues)
        .child(
            div()
                .flex()
                .items_start()
                .gap(colors.space(4))
                .child(column(left))
                .child(column(right)),
        )
        .into_any_element()
}

/// The former name the profile was found by, and the sections that could
/// not be loaded.
fn notices(
    card: &PlayerCard,
    profile: &PlayerCardProfile,
    cx: &mut Context<PlayerCard>,
) -> Option<AnyElement> {
    let colors = tokens(cx).clone();
    if profile.matched_former_name.is_none() && profile.warnings.is_empty() {
        return None;
    }
    let notice = || {
        div()
            .flex()
            .gap(colors.space(2))
            .px(colors.space(3))
            .py(colors.space(2))
            .rounded(colors.radius("md"))
            .bg(colors.surface)
            .border_1()
            .border_color(colors.border)
            .text_size(px(12.))
    };
    // Said up front, because a released name can belong to somebody else
    // now: this is the account that gave it up last.
    let former = profile.matched_former_name.as_ref().map(|name| {
        notice()
            .items_start()
            .child(Icon::new(IconName::Info).size(px(14.)))
            .child(div().flex_1().child(t_args(
                "playerCard.overview.foundByFormerName",
                &[("name", name), ("login", &profile.login)],
            )))
    });
    let open = card.overview.warnings_open;
    let warnings = (!profile.warnings.is_empty()).then(|| {
        notice()
            .flex_col()
            .child(
                div()
                    .id("overview-warnings")
                    .role(Role::Button)
                    .aria_expanded(open)
                    .flex()
                    .items_center()
                    .gap(colors.space(2))
                    .cursor_pointer()
                    .hover(|style| style.text_color(colors.text))
                    .text_color(colors.muted)
                    .on_click(cx.listener(|card, _, _, cx| {
                        card.overview.warnings_open = !card.overview.warnings_open;
                        cx.notify();
                    }))
                    .child(
                        Icon::new(if open {
                            IconName::ChevronDown
                        } else {
                            IconName::ChevronRight
                        })
                        .size(px(13.)),
                    )
                    .child(t("playerCard.overview.warnings")),
            )
            .when(open, |this| {
                // Each warning is "section: reason". The section stays as
                // sent; the reason is worded plainly, the original on hover.
                this.children(profile.warnings.iter().enumerate().map(|(index, warning)| {
                    let text = match warning.split_once(": ") {
                        Some((section, reason)) if !section.is_empty() => {
                            format!("{section}: {}", format::plain_error(reason))
                        }
                        _ => format::plain_error(warning),
                    };
                    div()
                        .id(("overview-warning", index))
                        .pl(px(20.))
                        .child(text)
                        .tooltip(tip(warning.clone()))
                }))
            })
    });
    Some(
        div()
            .flex()
            .flex_col()
            .gap(colors.space(2))
            .children(former)
            .children(warnings)
            .into_any_element(),
    )
}

/// The queues across the whole card: the ratings are what it is opened for.
fn queue_tiles(
    card: &mut PlayerCard,
    profile: &PlayerCardProfile,
    cx: &mut Context<PlayerCard>,
) -> AnyElement {
    let colors = tokens(cx).clone();
    let (played, unplayed) = queue_rows(profile);
    let show_all = card.overview.show_unplayed;
    let unplayed_count = unplayed.len();
    let rows: Vec<QueueRow> = if show_all {
        played.into_iter().chain(unplayed).collect()
    } else {
        played
    };
    while card.overview.tile_focus.len() < rows.len() {
        card.overview.tile_focus.push(cx.focus_handle());
    }
    let columns = queue_tile_columns(rows.len());
    let grid = if rows.is_empty() {
        parts::empty(t("playerCard.queues.none"), cx)
            .flex()
            .justify_center()
            .into_any_element()
    } else {
        let mut tiles: Vec<AnyElement> = rows
            .iter()
            .enumerate()
            .map(|(index, row)| queue_tile(card, index, row, cx))
            .collect();
        let mut grid = div().flex().flex_col().gap(colors.space(3));

        while !tiles.is_empty() {
            let rest = tiles.split_off(columns.min(tiles.len()));
            let count = tiles.len();
            let mut line = div().flex().gap(colors.space(3));
            for tile in tiles {
                line = line.child(div().flex().flex_1().min_w_0().child(tile));
            }
            for _ in count..columns {
                line = line.child(div().flex_1().min_w_0());
            }
            grid = grid.child(line);
            tiles = rest;
        }
        grid.into_any_element()
    };
    div()
        .flex()
        .flex_col()
        .gap(colors.space(2))
        .child(
            div()
                .min_h(px(28.))
                .flex()
                .items_end()
                .text_size(px(15.))
                .font_weight(FontWeight::SEMIBOLD)
                .child(t("playerCard.queues.title")),
        )
        .child(grid)
        .when(unplayed_count > 0, |this| {
            this.child(
                div().flex().child(
                    crate::controls::button("queues-show-unplayed")
                        .small()
                        .icon(if show_all {
                            IconName::ChevronUp
                        } else {
                            IconName::ChevronDown
                        })
                        .label(if show_all {
                            t("playerCard.queues.hideUnplayed")
                        } else {
                            t_args(
                                "playerCard.queues.showUnplayed",
                                &[("count", &unplayed_count.to_string())],
                            )
                        })
                        .on_click(cx.listener(|card, _, _, cx| {
                            card.overview.show_unplayed = !card.overview.show_unplayed;
                            cx.notify();
                        })),
                ),
            )
        })
        .into_any_element()
}

/// One queue as a tile: its name and league in the head, the rating large
/// with the mean and deviation under it, and a foot with the games and the
/// way to its history graph. The whole tile opens the history.
fn queue_tile(
    card: &PlayerCard,
    index: usize,
    row: &QueueRow,
    cx: &mut Context<PlayerCard>,
) -> AnyElement {
    let colors = tokens(cx).clone();
    let label = format::leaderboard_label(&row.technical_name);
    let rating_color = colors.color("rating");
    let league = row.placement.as_ref().map(|placement| {
        let tier = placement_label(placement).unwrap_or_else(|| t("lobby.matchmaker.unplaced"));
        let title = format!(
            "{tier}\n{}",
            t_args(
                "playerCard.queues.leagueTitle",
                &[
                    (
                        "season",
                        &t_args(
                            "leagues.season",
                            &[("number", &placement.season_number.to_string())],
                        ),
                    ),
                    ("score", &placement.score.to_string()),
                    ("games", &placement.games_played.to_string()),
                ],
            )
        );
        (tier, title, placement.image_url.clone())
    });
    let emblem = league
        .as_ref()
        .is_some_and(|(_, _, image)| !image.is_empty());
    let head = div()
        .flex()
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap(colors.space(2))
        .min_h(px(26.))
        .child(
            div()
                .min_w_0()
                .truncate()
                .when(emblem, |this| this.pr(px(52.)))
                .text_size(px(11.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rating_color)
                .child(label.to_uppercase()),
        )
        .when_some(
            league.clone().filter(|_| !emblem),
            |this, (tier, title, _)| {
                this.child(
                    div()
                        .id(("queue-league", index))
                        .text_size(px(12.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(colors.muted)
                        .tooltip(tip(title))
                        .child(tier),
                )
            },
        );
    let rating = row.rating.as_ref();
    let body = div()
        .flex()
        .flex_col()
        .gap(px(2.))
        .child(
            div()
                .text_size(px(28.))
                .font_weight(FontWeight::SEMIBOLD)
                .line_height(relative(1.1))
                .text_color(if rating.is_some() {
                    rating_color
                } else {
                    colors.subtle
                })
                // Without a thousands separator, as every rating is written.
                .child(rating.map_or("-".to_string(), |rating| rating.rating.to_string())),
        )
        .when_some(rating, |this, rating| {
            this.child(
                div()
                    .truncate()
                    .text_size(px(12.))
                    .text_color(colors.muted)
                    .child(t_args(
                        "playerCard.queues.ratingTitle",
                        &[
                            ("mean", &format!("{:.0}", rating.mean)),
                            ("deviation", &format!("{:.0}", rating.deviation)),
                        ],
                    )),
            )
        });
    let foot = div()
        .flex()
        .items_center()
        .justify_between()
        .gap(colors.space(2))
        .mx(-colors.space(4))
        .px(colors.space(4))
        .py(px(8.))
        .bg(colors.surface.blend(colors.bg.opacity(0.45)))
        .border_t_1()
        .border_color(colors.border)
        .text_size(px(12.))
        .child(
            div()
                .truncate()
                .font_weight(FontWeight::SEMIBOLD)
                .child(match rating {
                    Some(rating) => t_args(
                        "playerCard.queues.gamesCount",
                        &[
                            ("count", &rating.games_played.to_string()),
                            ("games", &format::number(rating.games_played.into())),
                        ],
                    ),
                    None => t("playerCard.queues.noGames"),
                }),
        )
        .when(rating.is_some(), |this| {
            this.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(5.))
                    .min_w_0()
                    .text_color(colors.muted)
                    .child(Icon::new(IconName::ChartPie).size(px(13.)))
                    .child(div().truncate().child(t("playerCard.tab.ratings"))),
            )
        });
    let tile = parts::panel(cx)
        .id(("queue-tile", index))
        .relative()
        .flex()
        .flex_col()
        .flex_1()
        .min_w_0()
        .gap(colors.space(2))
        .overflow_hidden()
        .pt(colors.space(3))
        .px(colors.space(4))
        .child(head)
        .child(body)
        .child(div().flex_1())
        .child(foot)
        .when_some(league.filter(|_| emblem), |this, (tier, title, image)| {
            this.child(
                div()
                    .id(("queue-emblem", index))
                    .absolute()
                    .top(colors.space(3))
                    .right(colors.space(3))
                    .size(px(48.))
                    .role(Role::Image)
                    .aria_label(tier)
                    .tooltip(tip(title))
                    .child(crate::http::pictures::img(image).size(px(48.))),
            )
        });
    let Some(rating) = rating else {
        return tile.into_any_element();
    };
    let leaderboard_id = rating.leaderboard_id;
    let focus = card.overview.tile_focus[index].clone();
    tile.role(Role::Button)
        .aria_label(t_args(
            "playerCard.rating.viewHistoryAria",
            &[("queue", &label)],
        ))
        .track_focus(&focus)
        .cursor_pointer()
        .hover(|style| {
            style
                .bg(colors.surface_hover)
                .border_color(colors.border_strong)
        })
        .focus_visible(|style| style.border_color(colors.accent))
        .on_click(cx.listener(move |card, _, _, cx| card.open_history(leaderboard_id, cx)))
        .on_key_down(cx.listener(move |card, event: &KeyDownEvent, _, cx| {
            if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                card.open_history(leaderboard_id, cx);
                cx.stop_propagation();
            }
        }))
        .into_any_element()
}

/// A card's heading: the title, an optional count after it and an action at
/// its end.
fn card_head(title: String, count: Option<usize>, action: Option<AnyElement>, cx: &App) -> Div {
    let colors = tokens(cx).clone();
    div()
        .flex()
        .items_center()
        .justify_between()
        .gap(colors.space(3))
        .min_h(px(26.))
        .child(
            div()
                .flex()
                .items_center()
                .gap(colors.space(2))
                .child(parts::eyebrow(title, cx))
                .when_some(count, |this, count| {
                    this.child(parts::count_chip(format::number(count as i64), cx))
                }),
        )
        .children(action)
}

/// A card of the two columns.
fn overview_card(cx: &App) -> Div {
    let colors = tokens(cx).clone();
    parts::panel(cx)
        .flex()
        .flex_col()
        .gap(colors.space(2))
        .pt(px(14.))
        .px(colors.space(4))
        .pb(colors.space(4))
}

/// A heading's action: a small button with the arrow after its label.
fn head_action(
    id: &'static str,
    label: String,
    on_click: impl Fn(&mut PlayerCard, &mut Context<PlayerCard>) + 'static,
    cx: &mut Context<PlayerCard>,
) -> AnyElement {
    crate::controls::button(id)
        .small()
        .ghost()
        .label(label)
        .icon(IconName::ArrowRight)
        .on_click(cx.listener(move |card, _, _, cx| on_click(card, cx)))
        .into_any_element()
}

/// Which faction the player picks, as one bar split by games and a line per
/// faction under it: the glance; Statistics is the detail.
fn faction_summary(
    profile: &PlayerCardProfile,
    cx: &mut Context<PlayerCard>,
) -> Option<(f32, AnyElement)> {
    let colors = tokens(cx).clone();
    let mut records: Vec<_> = faction_records(profile)
        .into_iter()
        .filter(|record| record.games > 0)
        .collect();
    records.sort_by_key(|record| std::cmp::Reverse(record.games));
    let total: i32 = records.iter().map(|record| record.games).sum();
    if total == 0 {
        return None;
    }
    let action = head_action(
        "overview-all-statistics",
        t("playerCard.factions.allStatistics"),
        |card, cx| card.select_tab(CardTab::Statistics, cx),
        cx,
    );
    let bar = div()
        .flex()
        .h(px(8.))
        .gap(px(2.))
        .overflow_hidden()
        .rounded(colors.radius("sm"))
        .children(records.iter().map(|record| {
            div()
                .min_w(px(2.))
                .flex_grow(record.games as f32)
                .bg(faction_color(record.faction, cx))
        }));
    let list = div()
        .flex()
        .flex_col()
        .gap(colors.space(2))
        .children(records.iter().map(|record| {
            div()
                .flex()
                .items_center()
                .gap(colors.space(2))
                .child(
                    div()
                        .size(px(10.))
                        .flex_none()
                        .rounded_full()
                        .bg(faction_color(record.faction, cx)),
                )
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(faction_label(record.faction)),
                )
                .child(div().child(format!(
                    "{}%",
                    (f64::from(record.games) / f64::from(total) * 100.).round()
                )))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .justify_end()
                        .truncate()
                        .text_size(px(12.))
                        .text_color(colors.muted)
                        .child(t_args(
                            "playerCard.factions.detail",
                            &[
                                ("games", &format::number(record.games.into())),
                                (
                                    "rate",
                                    &format!(
                                        "{}",
                                        (f64::from(record.wins) / f64::from(record.games) * 100.)
                                            .round()
                                    ),
                                ),
                            ],
                        )),
                )
        }));
    let height = 3. + records.len() as f32;
    Some((
        height,
        overview_card(cx)
            .child(card_head(
                t("playerCard.factions.title"),
                None,
                Some(action),
                cx,
            ))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(colors.space(3))
                    .child(bar)
                    .child(list),
            )
            .into_any_element(),
    ))
}

/// The private note on somebody else's card, and its editor.
fn note_card(
    card: &PlayerCard,
    profile: &PlayerCardProfile,
    note: &str,
    cx: &mut Context<PlayerCard>,
) -> (f32, AnyElement) {
    let colors = tokens(cx).clone();
    let Some(editor) = &card.overview.note else {
        let initial = note.to_string();
        return (
            3.,
            overview_card(cx)
                .child(parts::eyebrow(t("playerCard.note.cardEyebrow"), cx))
                .child(
                    div()
                        .text_size(px(13.))
                        .line_height(relative(1.45))
                        .text_color(if note.is_empty() {
                            colors.muted
                        } else {
                            colors.text
                        })
                        .child(if note.is_empty() {
                            t("playerCard.note.cardEmpty")
                        } else {
                            note.to_string()
                        }),
                )
                .child(
                    div().flex().child(
                        crate::controls::button("overview-note-edit")
                            .small()
                            .label(t(if note.is_empty() {
                                "playerCard.note.add"
                            } else {
                                "playerCard.note.edit"
                            }))
                            .on_click(cx.listener(move |card, _, window, cx| {
                                open_note(card, initial.clone(), window, cx);
                            })),
                    ),
                )
                .into_any_element(),
        );
    };
    let text = editor.input.read(cx).value().to_string();
    let count = text.chars().count();
    let at_limit = count >= NOTE_LIMIT;
    let (player_id, login) = (profile.player_id, profile.login.clone());
    let save_label = t(if text.trim().is_empty() {
        "playerCard.note.remove"
    } else {
        "playerCard.note.save"
    });
    let footer = div()
        .flex()
        .items_center()
        .gap(colors.space(2))
        .child(
            div()
                .flex_1()
                .text_size(px(12.))
                .text_color(if at_limit {
                    colors.color("error-text")
                } else {
                    colors.muted
                })
                .child(format!("{count} / {NOTE_LIMIT}")),
        )
        .when(!editor.initial.is_empty(), |this| {
            this.child(
                crate::controls::button("overview-note-clear")
                    .small()
                    .label(t("playerCard.note.clear"))
                    .on_click(cx.listener(|card, _, window, cx| {
                        if let Some(editor) = &card.overview.note {
                            editor
                                .input
                                .update(cx, |input, cx| input.set_value("", window, cx));
                        }
                        cx.notify();
                    })),
            )
        })
        .child(
            crate::controls::button("overview-note-cancel")
                .small()
                .label(t("playerCard.note.cancel"))
                .on_click(cx.listener(|card, _, _, cx| {
                    card.overview.note = None;
                    cx.notify();
                })),
        )
        .child(
            crate::controls::button("overview-note-save")
                .small()
                .primary()
                .label(save_label)
                .on_click(cx.listener(move |card, _, _, cx| {
                    let Some(editor) = card.overview.note.take() else {
                        return;
                    };
                    let note: String = editor
                        .input
                        .read(cx)
                        .value()
                        .chars()
                        .take(NOTE_LIMIT)
                        .collect();
                    card.send(
                        SettingsCommand::SetPlayerNote {
                            player_id,
                            login: login.clone(),
                            note,
                        },
                        cx,
                    );
                    cx.notify();
                })),
        );
    let label = t_args("playerCard.note.label", &[("login", &profile.login)]);
    (
        6.,
        overview_card(cx)
            .child(
                div()
                    .text_size(px(12.))
                    .text_color(colors.muted)
                    .child(label.clone()),
            )
            .child(Textarea::new(&editor.input).aria_label(label))
            .child(footer)
            .into_any_element(),
    )
}

/// Open the note editor on `initial`.
fn open_note(
    card: &mut PlayerCard,
    initial: String,
    window: &mut Window,
    cx: &mut Context<PlayerCard>,
) {
    let input = cx.new(|cx| {
        TextareaState::new(window, cx)
            .rows(4)
            .placeholder(t("playerCard.note.placeholder"))
            .default_value(initial.clone())
    });
    let subscription = cx.subscribe_in(&input, window, |_, _, event: &InputEvent, _, cx| {
        if matches!(event, InputEvent::Change) {
            cx.notify();
        }
    });
    input.update(cx, |input, cx| input.focus(window, cx));
    card.overview.note = Some(NoteEditor {
        input,
        initial,
        _subscription: subscription,
    });
    cx.notify();
}

/// The clan as one row that opens its tab, or on your own card the way to
/// found or join one. Somebody else's card says nothing about a clan they are
/// not in.
fn clan_block(
    card: &mut PlayerCard,
    profile: &PlayerCardProfile,
    is_me: bool,
    cx: &mut Context<PlayerCard>,
) -> Option<(f32, AnyElement)> {
    let colors = tokens(cx).clone();
    if profile.clan.is_none() && !is_me {
        return None;
    }
    let head = card_head(t("playerCard.overview.clan"), None, None, cx);
    let body =
        match &profile.clan {
            Some(clan) => {
                let focus = card
                    .overview
                    .clan_focus
                    .get_or_insert_with(|| cx.focus_handle())
                    .clone();
                div()
                    .id("overview-clan")
                    .role(Role::Button)
                    .aria_label(t_args("playerCard.hero.openClan", &[("name", &clan.name)]))
                    .track_focus(&focus)
                    .flex()
                    .items_center()
                    .gap(colors.space(2))
                    .mx(-colors.space(2))
                    .p(colors.space(2))
                    .rounded(colors.radius("md"))
                    .cursor_pointer()
                    .hover(|style| style.bg(colors.surface_hover))
                    .focus_visible(|style| style.bg(colors.surface_hover))
                    .on_click(cx.listener(|card, _, _, cx| card.select_tab(CardTab::Clan, cx)))
                    .on_key_down(cx.listener(|card, event: &KeyDownEvent, _, cx| {
                        if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                            card.select_tab(CardTab::Clan, cx);
                            cx.stop_propagation();
                        }
                    }))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(2.))
                            .child(
                                div()
                                    .flex()
                                    .gap(px(6.))
                                    .min_w_0()
                                    .text_size(px(14.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(
                                        div()
                                            .text_color(colors.muted)
                                            .child(format!("[{}]", clan.tag)),
                                    )
                                    .child(div().truncate().child(clan.name.clone())),
                            )
                            .child(div().text_size(px(12.)).text_color(colors.muted).child(
                                t_args(
                                    "playerCard.clanSummary.meta",
                                    &[
                                        ("date", &display_date(&clan.joined_at)),
                                        ("count", &clan.members.len().to_string()),
                                    ],
                                ),
                            )),
                    )
                    .child(
                        Icon::new(IconName::ChevronRight)
                            .size(px(14.))
                            .text_color(colors.subtle),
                    )
                    .into_any_element()
            }
            None => div()
                .flex()
                .items_center()
                .justify_between()
                .gap(colors.space(3))
                .child(
                    div()
                        .text_color(colors.muted)
                        .child(t("playerCard.overview.noClan")),
                )
                .child(
                    crate::controls::button("overview-find-clan")
                        .small()
                        .label(t("playerCard.clanSummary.findOne"))
                        .on_click(cx.listener(|card, _, _, cx| card.select_tab(CardTab::Clan, cx))),
                )
                .into_any_element(),
        };
    Some((
        2.5,
        overview_card(cx).child(head).child(body).into_any_element(),
    ))
}

/// The account's facts as a band running to the card's edges.
fn account_facts(
    card: &PlayerCard,
    profile: &PlayerCardProfile,
    cx: &mut Context<PlayerCard>,
) -> (f32, AnyElement) {
    let colors = tokens(cx).clone();
    let fact = |label: String, value: AnyElement, cx: &App| {
        div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(2.))
            .px(colors.space(3))
            .child(parts::eyebrow(label, cx).text_color(colors.subtle))
            .child(div().min_w_0().truncate().child(value))
    };
    let unknown = |text: String| {
        div()
            .text_color(colors.subtle)
            .child(text)
            .into_any_element()
    };
    let registered = if profile.registered_at.is_empty() {
        unknown(t("common.notAvailable"))
    } else {
        display_date(&profile.registered_at).into_any_element()
    };
    let client = if profile.user_agent.trim().is_empty() {
        unknown(t("common.notAvailable"))
    } else {
        div()
            .id("overview-user-agent")
            .truncate()
            .child(format_user_agent(&profile.user_agent))
            .tooltip(tip(profile.user_agent.clone()))
            .into_any_element()
    };
    let time = time_played(card, profile.player_id, cx);
    let band = div()
        .flex()
        .mx(-colors.space(4))
        .mb(-colors.space(4))
        .mt(colors.space(1))
        .px(colors.space(1))
        .py(px(14.))
        .bg(colors.surface.blend(colors.bg.opacity(0.45)))
        .border_t_1()
        .border_color(colors.border)
        .rounded_b(colors.radius("md"))
        .child(fact(
            t("playerCard.overview.playerId"),
            profile.player_id.to_string().into_any_element(),
            cx,
        ))
        .child(fact(t("playerCard.overview.registered"), registered, cx))
        .child(fact(t("playerCard.overview.client"), client, cx))
        .child(fact(t("playerCard.stats.timePlayed"), time, cx));
    (
        3.,
        overview_card(cx)
            .child(card_head(
                t("playerCard.overview.accountEyebrow"),
                None,
                None,
                cx,
            ))
            .child(band)
            .into_any_element(),
    )
}

/// The time played, once the whole history is in (issue 748). Counting it
/// reads every game the player ever played, so opening a profile does not
/// start that: the reader asks for it here, or already has by loading the
/// whole history in Statistics. The number then opens Activity.
fn time_played(card: &PlayerCard, player_id: i32, cx: &mut Context<PlayerCard>) -> AnyElement {
    let colors = tokens(cx).clone();
    let whole = card.history_full(player_id);
    let status = card.card.map_stats_status;
    let link =
        |id: &'static str, label: String| crate::controls::button(id).ghost().xsmall().label(label);
    if let Some(stats) = card
        .history(player_id)
        .filter(|_| whole && status == PlayerCardStatus::Ready)
    {
        let hours = t_args(
            "playerCard.stats.hours",
            &[("hours", &played_hours(stats.report.played_minutes.into()))],
        );
        return link("overview-time-played", hours)
            .on_click(cx.listener(|card, _, _, cx| {
                card.statistics.view = StatisticsView::Activity;
                card.select_tab(CardTab::Statistics, cx);
            }))
            .into_any_element();
    }
    if whole && status == PlayerCardStatus::Loading {
        return div()
            .text_color(colors.muted)
            .child(t("playerCard.overview.counting"))
            .into_any_element();
    }
    link("overview-count-time", t("playerCard.overview.countTime"))
        .on_click(cx.listener(move |card, _, _, cx| card.load_full_history(player_id, cx)))
        .into_any_element()
}

/// The latest few former names; the whole list is the Names tab.
fn former_names(
    profile: &PlayerCardProfile,
    cx: &mut Context<PlayerCard>,
) -> Option<(f32, AnyElement)> {
    let colors = tokens(cx).clone();
    if profile.names.is_empty() {
        return None;
    }
    let mut names = profile.names.clone();
    names.sort_by(|left, right| right.change_time.cmp(&left.change_time));
    let total = names.len();
    let action = (total > 3).then(|| {
        head_action(
            "overview-all-names",
            t_args("playerCard.names.showAll", &[("count", &total.to_string())]),
            |card, cx| card.select_tab(CardTab::Names, cx),
            cx,
        )
    });
    let list = div()
        .flex()
        .flex_col()
        .gap(px(6.))
        .children(names.iter().take(3).enumerate().map(|(index, record)| {
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap(colors.space(3))
                .text_size(px(13.))
                .child(div().min_w_0().truncate().child(record.name.clone()))
                .child(
                    div()
                        .id(("overview-former-name", index))
                        .flex_none()
                        .text_size(px(12.))
                        .text_color(colors.muted)
                        .tooltip(tip(display_date(&record.change_time)))
                        .child(t_args(
                            "playerCard.names.until",
                            &[(
                                "date",
                                &record
                                    .change_time
                                    .get(..7)
                                    .map_or_else(|| t("common.notAvailable"), str::to_string),
                            )],
                        )),
                )
        }));
    Some((
        1.5 + total.min(3) as f32,
        overview_card(cx)
            .child(card_head(
                t("playerCard.tab.names"),
                Some(total),
                action,
                cx,
            ))
            .child(list)
            .into_any_element(),
    ))
}

/// The avatars as their pictures, the names on hover and the worn one named
/// under them. On your own card each is a button that puts it on, and an
/// empty one takes the avatar off.
fn avatars(
    profile: &PlayerCardProfile,
    selectable: bool,
    selecting: bool,
    select_failed: bool,
    cx: &mut Context<PlayerCard>,
) -> Option<(f32, AnyElement)> {
    let colors = tokens(cx).clone();
    if profile.avatars.is_empty() {
        return None;
    }
    let worn = profile.avatars.iter().find(|avatar| avatar.selected);
    let name_of = |tooltip: &str| {
        if tooltip.is_empty() {
            t("playerCard.overview.avatarFallback")
        } else {
            tooltip.to_string()
        }
    };
    let tile = |id: ElementId, selected: bool, label: String, title: String| {
        div()
            .id(id)
            .flex()
            .items_center()
            .justify_center()
            .w(px(54.))
            .h(px(34.))
            .bg(colors.bg)
            .border_1()
            .border_color(if selected {
                colors.accent
            } else {
                colors.border
            })
            .rounded(colors.radius("sm"))
            .aria_label(label)
            .tooltip(tip(title))
    };
    let empty_slot = || {
        div()
            .w(px(40.))
            .h(px(20.))
            .border_1()
            .border_dashed()
            .border_color(colors.border_strong)
            .rounded(colors.radius("sm"))
    };
    let clickable = |this: Stateful<Div>, selected: bool| {
        this.role(Role::Button)
            .aria_toggled(if selected {
                Toggled::True
            } else {
                Toggled::False
            })
            .when(!selected && !selecting, |this| {
                this.cursor_pointer().hover(|style| {
                    style
                        .bg(colors.surface_hover)
                        .border_color(colors.border_strong)
                })
            })
            .when(selecting, |this| this.opacity(0.65))
    };
    let mut strip: Vec<AnyElement> = Vec::new();
    if selectable {
        let none = t("playerCard.avatar.none");
        let selected = worn.is_none();
        strip.push(
            clickable(
                tile("avatar-none".into(), selected, none.clone(), none),
                selected,
            )
            .when(!selected && !selecting, |this| {
                this.on_click(cx.listener(|card, _, _, cx| {
                    card.send(LobbyCommand::SelectAvatar { url: None }, cx);
                }))
            })
            .child(empty_slot())
            .into_any_element(),
        );
    }
    for (index, avatar) in profile.avatars.iter().enumerate() {
        let name = name_of(&avatar.tooltip);
        let expires = avatar.expires_at.as_ref().map(|date| {
            t_args(
                "playerCard.overview.avatarExpires",
                &[("date", &display_date(date))],
            )
        });
        let with_expiry = |text: String| match &expires {
            Some(expires) => format!("{text}\n{expires}"),
            None => text,
        };
        let picture = if avatar.url.is_empty() {
            empty_slot().into_any_element()
        } else {
            crate::avatar::avatar(avatar.url.clone(), 40., 20.).into_any_element()
        };
        let id: ElementId = ("avatar-tile", index).into();
        if selectable && !avatar.url.is_empty() {
            let title = if avatar.selected {
                with_expiry(name.clone())
            } else {
                with_expiry(t_args("playerCard.overview.wearAvatar", &[("name", &name)]))
            };
            let url = avatar.url.clone();
            let selected = avatar.selected;
            strip.push(
                clickable(tile(id, selected, name, title), selected)
                    .when(!selected && !selecting, |this| {
                        this.on_click(cx.listener(move |card, _, _, cx| {
                            card.send(
                                LobbyCommand::SelectAvatar {
                                    url: Some(url.clone()),
                                },
                                cx,
                            );
                        }))
                    })
                    .child(picture)
                    .into_any_element(),
            );
        } else {
            strip.push(
                tile(id, avatar.selected, name.clone(), with_expiry(name))
                    .role(Role::Image)
                    .child(picture)
                    .into_any_element(),
            );
        }
    }
    let caption = match worn {
        Some(worn) => t_args(
            "playerCard.avatar.wearing",
            &[("name", &name_of(&worn.tooltip))],
        ),
        None => t("playerCard.avatar.wearingNone"),
    };
    let small = |text: String, color: Hsla| {
        div()
            .text_size(px(12.))
            .line_height(relative(1.45))
            .text_color(color)
            .child(text)
    };
    let rows = (profile.avatars.len() + 1).div_ceil(7) as f32;
    Some((
        2.5 + rows + if selectable { 2. } else { 0. },
        overview_card(cx)
            .child(card_head(
                t("playerCard.overview.avatarsEyebrow"),
                Some(profile.avatars.len()),
                None,
                cx,
            ))
            .child(div().flex().flex_wrap().gap(px(6.)).children(strip))
            .child(small(caption, colors.muted))
            .when(selectable && select_failed, |this| {
                this.child(small(
                    t("playerCard.avatar.selectFailed"),
                    colors.color("error-text"),
                ))
            })
            .when(selectable, |this| {
                this.child(small(t("playerCard.avatar.fallbackHint"), colors.muted))
            })
            .into_any_element(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    // `gpui_kit::*` brings GPUI's own `test` attribute; the standard one is meant.
    use std::prelude::rust_2021::test;

    fn rating(leaderboard_id: i32, technical_name: &str, games_played: i32) -> PlayerRatingSummary {
        PlayerRatingSummary {
            leaderboard_id,
            technical_name: technical_name.into(),
            rating: 1_500,
            mean: 1_600.,
            deviation: 50.,
            games_played,
            won_games: 0,
            update_time: String::new(),
        }
    }

    fn placement(technical_name: &str, division: &str) -> PlayerLeaguePlacement {
        PlayerLeaguePlacement {
            technical_name: technical_name.into(),
            season_number: 31,
            division: division.into(),
            subdivision: "II".into(),
            score: 5,
            highest_score: 10,
            games_played: 12,
            image_url: String::new(),
        }
    }

    fn profile(
        ratings: Vec<PlayerRatingSummary>,
        league_placements: Vec<PlayerLeaguePlacement>,
    ) -> PlayerCardProfile {
        PlayerCardProfile {
            player_id: 1,
            login: "Alice".into(),
            country: String::new(),
            registered_at: String::new(),
            user_agent: String::new(),
            avatars: Vec::new(),
            names: Vec::new(),
            clan: None,
            ratings,
            league_placements,
            events: Vec::new(),
            achievements: Vec::new(),
            warnings: Vec::new(),
            matched_former_name: None,
        }
    }

    fn names(rows: &[QueueRow]) -> Vec<&str> {
        rows.iter().map(|row| row.technical_name.as_str()).collect()
    }

    #[test]
    fn puts_the_first_placement_on_its_queue_row() {
        let (played, _) = queue_rows(&profile(
            vec![rating(1, "global", 40), rating(2, "ladder_1v1", 12)],
            vec![
                placement("ladder_1v1", "diamond"),
                placement("ladder_1v1", "gold"),
            ],
        ));
        assert_eq!(names(&played), vec!["global", "ladder_1v1"]);
        assert!(played[0].placement.is_none());
        assert_eq!(played[1].placement.as_ref().unwrap().division, "diamond");
    }

    #[test]
    fn gives_a_placement_without_rating_its_own_row_and_holds_back_unplayed() {
        let (played, unplayed) = queue_rows(&profile(
            vec![
                rating(1, "global", 40),
                rating(3, "tmm_3v3", 0),
                rating(4, "tmm_2v2", 0),
            ],
            vec![
                placement("tmm_2v2", "bronze"),
                placement("tmm_4v4", "silver"),
            ],
        ));
        assert_eq!(names(&played), vec!["global", "tmm_2v2", "tmm_4v4"]);
        assert!(played[2].rating.is_none());
        assert_eq!(names(&unplayed), vec!["tmm_3v3"]);
    }

    #[test]
    fn spreads_the_queue_tiles() {
        assert_eq!(queue_tile_columns(1), 4);
        assert_eq!(queue_tile_columns(3), 4);
        for count in [4, 5, 6] {
            assert_eq!(queue_tile_columns(count), count);
        }
        assert_eq!(queue_tile_columns(7), 4);
        assert_eq!(queue_tile_columns(8), 4);
    }

    #[test]
    fn names_the_client() {
        let _guard = crate::i18n::lock_language();
        crate::i18n::set_language("en");
        assert_eq!(
            format_user_agent("Downlords-FAF-Client/2024.1.0"),
            "Java client"
        );
        assert_eq!(format_user_agent("faf-python-client"), "Python client");
        assert_eq!(format_user_agent("forge-client"), "Rust client");
        assert_eq!(format_user_agent("custom-faf-client-fork"), "Java client");
        assert_eq!(format_user_agent("SomeOtherTool/1.0"), "SomeOtherTool/1.0");
        assert_eq!(format_user_agent("   "), "N/A");
    }

    #[test]
    fn names_a_placement() {
        let _guard = crate::i18n::lock_language();
        crate::i18n::set_language("en");
        assert_eq!(
            placement_label(&placement("ladder_1v1", "gold")).as_deref(),
            Some("Gold II")
        );
        assert_eq!(placement_label(&placement("ladder_1v1", "")), None);
        assert_eq!(division_label("new_tier"), "New Tier");
    }
}
