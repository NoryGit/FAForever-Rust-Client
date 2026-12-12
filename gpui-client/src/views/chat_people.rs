use crate::menu::AccessibleMenu;
use std::ops::Range;

use faf_domain::protocol::map_generator::is_generated_map;
use faf_domain::state::{
    replays::LiveReplayTarget,
    settings::{ChatPreferencesPatch, PreferenceList},
    ChatUser, LobbyCommand, MapGeneratorCommand, PlayerProfile, Relation, ReplayCommand,
    SettingsCommand, SocialCommand,
};
use gpui_kit::component::slider::{SliderState, SliderValue};
use gpui_kit::component::{
    button::ButtonVariants,
    input::{Input, InputState},
    menu::{ContextMenuExt, PopupMenu, PopupMenuItem},
    Disableable, Sizable,
};
use gpui_kit::prelude::*;
use gpui_kit::*;

use crate::i18n::{t, t_args, t_count};
use crate::theme::{icon, tokens, Tokens};
use crate::views::leaderboard::format::leaderboard_label;
use crate::views::leaderboard::player_card;

use super::game_card::{
    displayed_rating, game_presence_for_player, render_player_rating_card, render_status_sword,
    CardPlace, LEADERBOARD_ORDER,
};
use super::model::{now_seconds, ChatModel};
use super::ChatView;

pub(super) const ROSTER_MIN_WIDTH: u16 = 200;
pub(super) const ROSTER_MAX_WIDTH: u16 = 600;
pub(super) const ROSTER_MEDIUM_FROM: u16 = 300;
pub(super) const ROSTER_WIDE_FROM: u16 = 420;
const KEYBOARD_STEP: i32 = 12;

/// How much the conversation aside can show at its current dragged width,
/// matching `RosterTier` in `ui/src/features/chat/roster/RosterResizeHandle.tsx`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum RosterTier {
    Narrow,
    Medium,
    Wide,
}

pub(super) fn clamp_roster_width(width: f32) -> u16 {
    (width.round() as i32).clamp(i32::from(ROSTER_MIN_WIDTH), i32::from(ROSTER_MAX_WIDTH)) as u16
}

pub(super) fn roster_tier(width: u16) -> RosterTier {
    if width >= ROSTER_WIDE_FROM {
        RosterTier::Wide
    } else if width >= ROSTER_MEDIUM_FROM {
        RosterTier::Medium
    } else {
        RosterTier::Narrow
    }
}

const GROUPS: [(&str, &str); 7] = [
    ("self", "chat.category.self"),
    ("moderators", "chat.category.moderators"),
    ("friends", "chat.category.friends"),
    ("clan", "chat.category.clan"),
    ("players", "chat.category.players"),
    ("ircOnly", "chat.category.ircOnly"),
    ("foes", "chat.category.foes"),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum RosterOrder {
    Name,
    Rating,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct RosterView {
    pub board: &'static str,
    pub order: RosterOrder,
    pub min: Option<i32>,
    pub max: Option<i32>,
}

impl Default for RosterView {
    fn default() -> Self {
        Self {
            board: LEADERBOARD_ORDER[0],
            order: RosterOrder::Name,
            min: None,
            max: None,
        }
    }
}

impl RosterView {
    pub fn has_rating_range(self) -> bool {
        self.min.is_some() || self.max.is_some()
    }

    pub fn is_active(self) -> bool {
        self.order != RosterOrder::Name || self.has_rating_range()
    }

    pub fn shows_rating(self) -> bool {
        self.is_active()
    }
}

/// Filter and order a single roster group's indices according to `view`,
/// keeping ties and unrated players in their original order (`rosterSort.ts`).
pub(super) fn shape_roster_indices<'a, F, K>(
    indices: &[usize],
    users: &[ChatUser],
    view: RosterView,
    profile_of: F,
    keep: K,
) -> Vec<usize>
where
    F: Fn(&str) -> Option<&'a PlayerProfile>,
    K: Fn(&ChatUser) -> bool,
{
    if !view.is_active() {
        return indices.to_vec();
    }
    let mut rated: Vec<(usize, usize, Option<i32>)> = indices
        .iter()
        .enumerate()
        .map(|(order, &ix)| {
            let rating = displayed_rating(profile_of(&users[ix].name), view.board);
            (ix, order, rating)
        })
        .collect();

    if view.has_rating_range() {
        rated.retain(|&(ix, _, rating)| {
            keep(&users[ix])
                || rating.is_some_and(|r| {
                    view.min.is_none_or(|min| r >= min) && view.max.is_none_or(|max| r <= max)
                })
        });
    }

    if view.order == RosterOrder::Rating {
        rated.sort_by(|&(_, left_order, left_r), &(_, right_order, right_r)| {
            match (left_r, right_r) {
                (Some(l), Some(r)) => r.cmp(&l).then_with(|| left_order.cmp(&right_order)),
                (Some(_), None) => std::cmp::Ordering::Less,
                (None, Some(_)) => std::cmp::Ordering::Greater,
                (None, None) => left_order.cmp(&right_order),
            }
        });
    }

    rated.into_iter().map(|(ix, _, _)| ix).collect()
}

pub(super) struct Roster {
    pub filter: Entity<InputState>,
    /// The rating range, one two-thumb slider as the web `RangeSlider`.
    pub range: Entity<SliderState>,
    pub min: Option<i32>,
    pub max: Option<i32>,
    pub board: &'static str,
    pub order: RosterOrder,
    pub options_open: bool,
    pub last_placeholder_count: usize,
    rows: Vec<RosterRow>,
}

enum RosterRow {
    Group {
        category: &'static str,
        label_key: &'static str,
        count: usize,
        collapsed: bool,
    },
    User(usize),
}

impl Roster {
    pub fn new(window: &mut Window, cx: &mut Context<ChatView>) -> Self {
        Self {
            filter: cx.new(|cx| {
                InputState::new(window, cx).placeholder(t_count("chat.roster.filterPlaceholder", 0))
            }),
            range: cx.new(|_| {
                SliderState::new()
                    .min(ROSTER_RATING_MIN)
                    .max(ROSTER_RATING_MAX)
                    .step(50.)
                    .default_value(SliderValue::Range(ROSTER_RATING_MIN, ROSTER_RATING_MAX))
            }),
            min: None,
            max: None,
            board: LEADERBOARD_ORDER[0],
            order: RosterOrder::Name,
            options_open: false,
            last_placeholder_count: 0,
            rows: Vec::new(),
        }
    }

    pub fn view(&self, _cx: &App) -> RosterView {
        RosterView {
            board: self.board,
            order: self.order,
            min: self.min,
            max: self.max,
        }
    }

    pub fn sync_placeholders(
        &mut self,
        count: usize,
        force: bool,
        window: &mut Window,
        cx: &mut Context<ChatView>,
    ) {
        if force || self.last_placeholder_count != count {
            self.last_placeholder_count = count;
            let text = t_count("chat.roster.filterPlaceholder", count as i64);
            self.filter
                .update(cx, |input, cx| input.set_placeholder(text, window, cx));
        }
    }

    pub(super) fn update(&mut self, model: &ChatModel, cx: &App) {
        let filter = self.filter.read(cx).value().trim().to_ascii_lowercase();
        let view = self.view(cx);
        let own_clan = model
            .person(&model.username)
            .map(|me| me.clan.as_str())
            .filter(|clan| !clan.is_empty());
        let mut groups: [Vec<usize>; GROUPS.len()] = Default::default();
        for (index, user) in model.active.users.iter().enumerate() {
            if filter.is_empty()
                || user.name.to_ascii_lowercase().contains(&filter)
                || display_name(model, &user.name)
                    .to_ascii_lowercase()
                    .contains(&filter)
            {
                groups[category(model, user, own_clan)].push(index);
            }
        }
        self.rows.clear();
        for ((category, label_key), indices) in GROUPS.into_iter().zip(groups) {
            let shaped = shape_roster_indices(
                &indices,
                &model.active.users,
                view,
                |nick| model.profile(nick),
                |user| user.name.eq_ignore_ascii_case(&model.username),
            );
            if shaped.is_empty() {
                continue;
            }
            let collapsed = filter.is_empty()
                && model
                    .collapsed_groups
                    .contains(&category.to_ascii_lowercase());
            self.rows.push(RosterRow::Group {
                category,
                label_key,
                count: shaped.len(),
                collapsed,
            });
            if !collapsed {
                self.rows.extend(shaped.into_iter().map(RosterRow::User));
            }
        }
    }
}

/// The label of one end of the rating range, as the web client's range
/// slider words it: "From" and "Up to", without the number.
/// The web roster menu's rating range (`RosterViewMenu.tsx`).
pub(super) const ROSTER_RATING_MIN: f32 = -500.;
pub(super) const ROSTER_RATING_MAX: f32 = 3000.;

/// What a slider bound means: the end of the track is no bound at all.
pub(super) fn roster_bounds(from: f32, to: f32) -> (Option<i32>, Option<i32>) {
    (
        (from > ROSTER_RATING_MIN).then_some(from.round() as i32),
        (to < ROSTER_RATING_MAX).then_some(to.round() as i32),
    )
}

fn category(model: &ChatModel, user: &ChatUser, own_clan: Option<&str>) -> usize {
    if user.name.eq_ignore_ascii_case(&model.username) {
        return 0;
    }
    let person = model.person(&user.name);
    if person.is_some_and(|person| person.foe) {
        6
    } else if user.is_moderator() || person.is_some_and(|person| person.staff) {
        1
    } else if person.is_some_and(|person| person.friend) {
        2
    } else if own_clan.is_some_and(|mine| person.is_some_and(|person| person.clan == mine)) {
        3
    } else if person.is_some_and(|person| !person.has_account) {
        5
    } else {
        4
    }
}

pub(super) fn display_name(model: &ChatModel, name: &str) -> String {
    model
        .person(name)
        .filter(|person| !person.clan.is_empty())
        .map_or_else(
            || name.to_owned(),
            |person| format!("[{}]{name}", person.clan),
        )
}

pub(super) fn configured_color(value: &str) -> Option<Hsla> {
    let hex = value.strip_prefix('#').filter(|hex| hex.len() == 6)?;
    u32::from_str_radix(hex, 16)
        .ok()
        .map(|value| rgb(value).into())
}

pub(super) fn nickname_color(model: &ChatModel, name: &str, theme: &Tokens) -> Hsla {
    let preferences = &model.preferences;
    let colors = &preferences.name_colors;
    let specific = colors
        .players
        .iter()
        .find(|(login, _)| login.eq_ignore_ascii_case(name))
        .and_then(|(_, value)| configured_color(value));
    let user = model.user(name);
    let person = model.person(name);
    let base = if name.eq_ignore_ascii_case(&model.username) {
        configured_color(&colors.self_color)
    } else if user.is_some_and(|user| user.elevation.contains(['~', '&'])) {
        configured_color(&colors.admins)
    } else if user.is_some_and(ChatUser::is_moderator) || person.is_some_and(|person| person.staff)
    {
        configured_color(&colors.moderators)
    } else {
        None
    };
    specific.or(base).unwrap_or_else(|| {
        if person.is_some_and(|person| person.friend) {
            configured_color(&colors.friends).unwrap_or_else(|| theme.color("friend"))
        } else if person.is_some_and(|person| person.foe) {
            configured_color(&colors.foes).unwrap_or_else(|| theme.color("foe"))
        } else if preferences.colored_names && !name.is_empty() {
            theme.nick_color(name)
        } else {
            theme.text
        }
    })
}

impl ChatView {
    pub(super) fn update_roster(&mut self, cx: &mut Context<Self>) {
        self.roster.update(&self.model, cx);
        cx.notify();
    }

    pub(super) fn commit_roster_width(&self, width: u16, cx: &App) {
        if self.model.preferences.roster_width == width {
            return;
        }
        self.dispatch(
            cx,
            SettingsCommand::PatchChat {
                patch: Box::new(ChatPreferencesPatch {
                    roster_width: Some(width),
                    ..Default::default()
                }),
            },
        );
    }

    /// Vertical drag & keyboard resize handle on the left edge of the aside,
    /// matching `RosterResizeHandle.tsx`.
    pub(super) fn render_resize_handle(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = tokens(cx).clone();
        let active = self.roster_drag.is_some();
        let width = self.roster_width;
        let focus = self.resize_focus.clone().tab_stop(true);
        div()
            .id("chat-roster-resizer")
            .role(Role::Region)
            .aria_label(t("chat.roster.resize"))
            .track_focus(&focus)
            .flex_none()
            .w(theme.space(3))
            .h_full()
            .cursor_col_resize()
            .flex()
            .items_center()
            .justify_center()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                    this.roster_drag = Some((f32::from(event.position.x), width));
                    cx.notify();
                }),
            )
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                if event.keystroke.modifiers.modified() {
                    return;
                }
                let next = match event.keystroke.key.as_str() {
                    "left" => Some(i32::from(this.roster_width) + KEYBOARD_STEP),
                    "right" => Some(i32::from(this.roster_width) - KEYBOARD_STEP),
                    "home" => Some(i32::from(ROSTER_MIN_WIDTH)),
                    "end" => Some(i32::from(ROSTER_MAX_WIDTH)),
                    _ => None,
                };
                if let Some(next) = next {
                    let clamped = clamp_roster_width(next as f32);
                    this.roster_width = clamped;
                    this.commit_roster_width(clamped, cx);
                    cx.notify();
                    cx.stop_propagation();
                }
            }))
            .hover(|s| s.bg(theme.surface_hover))
            .focus_visible(|s| s.bg(theme.surface_hover))
            .child(
                div()
                    .w(px(if active { 2.0 } else { 1.0 }))
                    .h_full()
                    .bg(if active { theme.accent } else { theme.border }),
            )
    }

    pub(super) fn render_aside(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let theme = tokens(cx).clone();
        let panel = div()
            .w(px(f32::from(self.roster_width)))
            .max_w(relative(0.5))
            .flex_none()
            .h_full()
            .min_h_0()
            .flex()
            .flex_col()
            .bg(theme.surface)
            .border_1()
            .border_color(theme.border)
            .rounded(theme.radius("lg"))
            .overflow_hidden();
        if self.model.peer.is_some() {
            return panel.child(self.render_peer(cx)).into_any_element();
        }
        let user_count = self.model.active.users.len();
        let filter_aria = t_count("chat.roster.filterAria", user_count as i64);
        let view_active = self.roster.view(cx).is_active();
        let roster_label = format!("{} ({user_count})", t("chat.category.players"));

        let filter_btn = crate::controls::button("chat-roster-options")
            .size(px(30.0))
            .icon(icon("filter").size(px(14.0)))
            .accessibility_label(t("chat.roster.view.button"))
            .tooltip(t("chat.roster.view.button"))
            .on_click(cx.listener(|this, _, _, cx| {
                this.roster.options_open = !this.roster.options_open;
                cx.notify();
            }));
        let filter_btn = if view_active || self.roster.options_open {
            filter_btn.secondary()
        } else {
            filter_btn.outline()
        };

        panel
            .child(
                div()
                    .flex()
                    .items_center()
                    .min_w_0()
                    .gap(px(6.0))
                    .py(theme.space(2))
                    .px(px(6.0))
                    .border_b_1()
                    .border_color(theme.border)
                    .child(
                        div().flex_1().min_w_0().child(
                            Input::new(&self.roster.filter)
                                .small()
                                .min_h(px(30.0))
                                .bg(theme.bg)
                                .text_size(px(13.0))
                                .prefix(icon("search").size(px(14.0)).text_color(theme.muted))
                                .cleanable(true)
                                .aria_label(filter_aria),
                        ),
                    )
                    .child(filter_btn),
            )
            .child(
                div()
                    .id("chat-roster")
                    .role(Role::List)
                    .aria_label(roster_label)
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .p(theme.space(1))
                    .when(
                        self.roster.rows.is_empty()
                            && !self.roster.filter.read(cx).value().trim().is_empty(),
                        |list| {
                            list.child(
                                div()
                                    .px(theme.space(3))
                                    .py(theme.space(2))
                                    .text_size(px(12.0))
                                    .text_color(theme.muted)
                                    .child(t_args(
                                        "chat.roster.noMatch",
                                        &[("filter", self.roster.filter.read(cx).value().trim())],
                                    )),
                            )
                        },
                    )
                    .child(
                        uniform_list(
                            "chat-roster-rows",
                            self.roster.rows.len(),
                            cx.processor(Self::render_roster_rows),
                        )
                        .flex_1(),
                    ),
            )
            // `.chat-roster-view-panel`: floats over the list from just under
            // the search row (8 px padding twice, the 30 px field and the rule,
            // less 2 px), as wide as that row.
            .when(self.roster.options_open, |panel| {
                panel.relative().child(
                    div()
                        .absolute()
                        .top(px(45.0))
                        .left(px(6.0))
                        .right(px(6.0))
                        .child(self.render_roster_options(cx)),
                )
            })
            .into_any_element()
    }

    fn render_roster_options(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = tokens(cx).clone();
        let board = leaderboard_label(self.roster.board);
        let active = self.roster.view(cx).is_active();

        let board_view = cx.weak_entity();
        let order_view = cx.weak_entity();
        let (from, to) = (self.roster.min, self.roster.max);
        let readout = match (from, to) {
            (None, None) => None,
            (Some(a), Some(b)) if a == b => Some(a.to_string()),
            (Some(a), None) => Some(t_args("common.rangeFrom", &[("low", &a.to_string())])),
            (None, Some(b)) => Some(t_args("common.rangeUpTo", &[("high", &b.to_string())])),
            (Some(a), Some(b)) => Some(t_args(
                "common.rangeBetween",
                &[("low", &a.to_string()), ("high", &b.to_string())],
            )),
        };
        let range_label = t_args("chat.roster.view.range", &[("board", &board)]);
        let row_label = |text: String| {
            div()
                .text_size(px(12.0))
                .text_color(theme.muted)
                .child(text)
        };
        let reset_view = cx.weak_entity();

        div()
            .id("chat-roster-view-panel")
            .role(Role::Dialog)
            .aria_label(t("chat.roster.view.button"))
            .occlude()
            .flex()
            .flex_col()
            .gap(theme.space(3))
            .p(theme.space(3))
            .rounded(theme.radius("md"))
            .bg(theme.surface_raised)
            .border_1()
            .border_color(theme.border_strong)
            .shadow(theme.popover_shadow())
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.0))
                    .child(row_label(t("chat.roster.view.board")))
                    .child(compact_segments(
                        "chat-roster-board",
                        t("chat.roster.view.board"),
                        LEADERBOARD_ORDER
                            .into_iter()
                            .map(|candidate| (candidate, leaderboard_label(candidate)))
                            .collect(),
                        self.roster.board,
                        move |candidate, window, cx| {
                            let _ = board_view.update(cx, |this, cx| {
                                this.roster.board = candidate;
                                this.refresh(None, window, cx);
                            });
                        },
                        &theme,
                    )),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.0))
                    .child(row_label(t("chat.roster.view.order")))
                    .child(compact_segments(
                        "chat-roster-order",
                        t("chat.roster.view.order"),
                        vec![
                            (RosterOrder::Name, t("chat.roster.view.orderName")),
                            (RosterOrder::Rating, t("chat.roster.view.orderRating")),
                        ],
                        self.roster.order,
                        move |order, _, cx| {
                            let _ = order_view.update(cx, |this, cx| {
                                this.roster.order = order;
                                this.update_roster(cx);
                            });
                        },
                        &theme,
                    )),
            )
            .child(
                // The web `RangeSlider`: the label and what is chosen over
                // the track.
                div()
                    .flex()
                    .flex_col()
                    .gap(px(3.0))
                    .child(
                        div()
                            .flex()
                            .items_baseline()
                            .justify_between()
                            .gap(theme.space(2))
                            .child(row_label(range_label.clone()))
                            .child(
                                div()
                                    .flex_none()
                                    .text_size(px(12.0))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(if readout.is_some() {
                                        theme.text
                                    } else {
                                        theme.subtle
                                    })
                                    .child(readout.clone().unwrap_or_else(|| t("common.any"))),
                            ),
                    )
                    .child(div().h(px(34.0)).mx(px(4.0)).flex().items_center().child(
                        crate::views::replays::slider::ReplaySlider {
                            state: self.roster.range.clone(),
                            label: range_label,
                            unbounded: readout.is_none(),
                        },
                    )),
            )
            .child(
                div().flex().justify_end().child(
                    div()
                        .id("chat-roster-reset")
                        .role(Role::Button)
                        .aria_label(t("chat.roster.view.reset"))
                        .min_h(px(26.0))
                        .px(theme.space(2))
                        .flex()
                        .items_center()
                        .text_size(px(12.0))
                        .text_color(theme.muted)
                        .border_1()
                        .border_color(theme.border)
                        .rounded(theme.radius("sm"))
                        .when(!active, |el| el.opacity(0.5))
                        .when(active, |el| {
                            el.cursor_pointer()
                                .hover(|s| {
                                    s.text_color(theme.text).border_color(theme.border_strong)
                                })
                                .on_click(move |_, window, cx| {
                                    let _ = reset_view.update(cx, |this, cx| {
                                        this.roster.order = RosterOrder::Name;
                                        this.roster.min = None;
                                        this.roster.max = None;
                                        this.roster.range.update(cx, |range, cx| {
                                            range.set_value(
                                                SliderValue::Range(
                                                    ROSTER_RATING_MIN,
                                                    ROSTER_RATING_MAX,
                                                ),
                                                window,
                                                cx,
                                            )
                                        });
                                        this.refresh(None, window, cx);
                                    });
                                })
                        })
                        .child(t("chat.roster.view.reset")),
                ),
            )
    }

    fn render_roster_rows(
        &mut self,
        range: Range<usize>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let theme = tokens(cx).clone();
        let view_filter = self.roster.view(cx);
        let shows_rating = view_filter.shows_rating();
        let mut elements = Vec::with_capacity(range.len());

        for ix in range {
            let Some(row) = self.roster.rows.get(ix) else {
                continue;
            };
            match row {
                RosterRow::Group {
                    category,
                    label_key,
                    count,
                    collapsed,
                } => {
                    let category = *category;
                    let count = *count;
                    let collapsed = *collapsed;
                    let label = t(label_key);
                    let action = t_args(
                        if collapsed {
                            "chat.roster.showCategory"
                        } else {
                            "chat.roster.hideCategory"
                        },
                        &[("category", &label)],
                    );
                    let member = !collapsed;
                    elements.push(
                        div()
                            .id(category)
                            .role(Role::ListItem)
                            .w_full()
                            .aria_label(if category == "self" {
                                label.clone()
                            } else {
                                format!("{label} ({count})")
                            })
                            .h(px(26.0))
                            .flex()
                            .items_center()
                            .child(
                                div()
                                    .id(SharedString::from(format!("chat-roster-group-{category}")))
                                    .role(Role::Button)
                                    .aria_expanded(!collapsed)
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .items_center()
                                    .gap(px(6.0))
                                    .px(px(6.0))
                                    .py(px(4.0))
                                    .rounded(theme.radius("sm"))
                                    .text_size(px(13.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(theme.muted)
                                    .cursor_pointer()
                                    .hover(|heading| {
                                        heading.text_color(theme.text).bg(theme.surface_hover)
                                    })
                                    .tooltip({
                                        let action = action.clone();
                                        move |window, cx| {
                                            gpui_kit::component::tooltip::Tooltip::new(
                                                action.clone(),
                                            )
                                            .build(window, cx)
                                        }
                                    })
                                    .child(
                                        icon(if collapsed {
                                            "chevronRight"
                                        } else {
                                            "chevronDown"
                                        })
                                        .size(px(14.0))
                                        .text_color(theme.subtle)
                                        .flex_none(),
                                    )
                                    .child(div().min_w_0().truncate().child(label.clone()))
                                    .when(category != "self", |heading| {
                                        heading.child(
                                            div()
                                                .ml_auto()
                                                .pl(theme.space(2))
                                                .text_color(theme.subtle)
                                                .font_weight(FontWeight(550.0))
                                                .child(count.to_string()),
                                        )
                                    })
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.dispatch(
                                            cx,
                                            SettingsCommand::SetListMember {
                                                list: PreferenceList::HiddenRosterCategories,
                                                value: category.to_owned(),
                                                member,
                                            },
                                        )
                                    })),
                            )
                            .into_any_element(),
                    );
                }
                RosterRow::User(user_ix) => {
                    let user_ix = *user_ix;
                    let name = self.model.active.users[user_ix].name.clone();
                    let person_info = self.model.person(&name).map(|p| {
                        (
                            p.avatar_url.clone(),
                            p.avatar_tooltip.clone(),
                            p.country.clone(),
                            p.note.clone(),
                            p.rating,
                            (!p.clan.is_empty()).then(|| p.clan.clone()),
                        )
                    });
                    let (avatar_url, avatar_tooltip, country, note, rating, clan) =
                        person_info.unwrap_or_default();
                    let presence = self.model.presence(&name).cloned();
                    let nick_color = nickname_color(&self.model, &name, &theme);
                    let view = cx.weak_entity();
                    let target = name.clone();
                    let click_name = name.clone();
                    let hover_name = name.clone();

                    let game_badge = presence.map(|presence| {
                        let status = presence.status;
                        let map_folder = presence.game.map.clone();
                        let map_display = self.maps.display_name(&map_folder).to_owned();
                        let status_text = t(status.label_key());
                        let badge_aria = t_args(
                            "chat.gameBadge.aria",
                            &[
                                ("status", &status_text),
                                ("title", &presence.game.title),
                                ("map", &map_display),
                            ],
                        );
                        let thumb =
                            self.previews
                                .image(&self.core, &self.maps, &map_folder, false, cx);
                        let game_id = presence.game.id;
                        let is_live = status.is_live();
                        let badge_login = name.clone();
                        let badge_login_hover = name.clone();
                        // Where the badge was last laid out: the card opens
                        // beside it, as `GameSummaryPopover` places it.
                        let badge_bounds = std::rc::Rc::new(std::cell::Cell::new(None));
                        let badge_bounds_paint = badge_bounds.clone();

                        div()
                            .id(SharedString::from(format!("chat-game-badge-{badge_login}")))
                            .role(Role::Button)
                            .aria_label(badge_aria)
                            .relative()
                            .flex_none()
                            .flex()
                            .items_center()
                            .gap(px(4.0))
                            .h(px(22.0))
                            .cursor(CursorStyle::PointingHand)
                            .child(
                                canvas(
                                    move |bounds, _, _| badge_bounds_paint.set(Some(bounds)),
                                    |_, _, _, _| {},
                                )
                                .absolute()
                                .size_full(),
                            )
                            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                                cx.stop_propagation();
                                if event.click_count() >= 2 {
                                    this.close_hover_cards(cx);
                                    this.open_game(game_id, is_live, window, cx);
                                }
                            }))
                            .on_hover(cx.listener(move |this, hovered: &bool, window, cx| {
                                if *hovered {
                                    let bounds: Option<Bounds<Pixels>> = badge_bounds.get();
                                    this.schedule_game_popover(
                                        badge_login_hover.clone(),
                                        bounds.map_or(f32::from(window.mouse_position().y), |b| {
                                            f32::from(b.top())
                                        }),
                                        bounds.map(|b| f32::from(b.left())),
                                        window,
                                        cx,
                                    );
                                } else {
                                    this.schedule_close_game_popover(window, cx);
                                }
                            }))
                            .child(render_status_sword(status))
                            .child(
                                // `.chat-game-map`: 22 px with a one-pixel ring.
                                div()
                                    .flex_none()
                                    .w(px(22.0))
                                    .h(px(22.0))
                                    .rounded(px(2.0))
                                    .overflow_hidden()
                                    .border_1()
                                    .border_color(theme.border)
                                    .child(thumb),
                            )
                    });

                    let note_badge = note.map(|note_text| {
                        let tip = t_args("chat.roster.noteMark", &[("note", &note_text)]);
                        div()
                            .id(SharedString::from(format!("chat-note-{name}")))
                            .flex_none()
                            .text_color(theme.muted)
                            .tooltip(move |window, cx| {
                                gpui_kit::component::tooltip::Tooltip::new(tip.clone())
                                    .build(window, cx)
                            })
                            .child(icon("note").size(px(12.0)))
                    });

                    let identity = div()
                        .id(SharedString::from(format!("chat-user-id-{name}")))
                        .flex_1()
                        .min_w_0()
                        .h_full()
                        .flex()
                        .items_center()
                        .gap(px(4.0))
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                            if event.click_count() >= 2 {
                                this.open_conversation(click_name.clone(), window, cx);
                            }
                        }))
                        .on_hover(cx.listener(move |this, hovered: &bool, window, cx| {
                            if *hovered {
                                this.schedule_rating_card(
                                    hover_name.clone(),
                                    f32::from(window.mouse_position().y),
                                    window,
                                    cx,
                                );
                            } else {
                                this.cancel_rating_card(&hover_name, cx);
                            }
                        }))
                        .child({
                            let mut slot = div()
                                .id(SharedString::from(format!("chat-user-avatar-{name}")))
                                .flex_none()
                                .w(px(40.0))
                                .h(px(20.0))
                                .overflow_hidden()
                                .rounded(theme.radius("sm"))
                                .when(!avatar_url.is_empty(), |slot| {
                                    slot.child(crate::avatar::avatar(avatar_url.clone(), 40., 20.))
                                });
                            if !avatar_tooltip.is_empty() {
                                let tip = avatar_tooltip.clone();
                                slot = slot.tooltip(move |window, cx| {
                                    gpui_kit::component::tooltip::Tooltip::new(tip.clone())
                                        .build(window, cx)
                                });
                            }
                            slot
                        })
                        .when(!country.trim().is_empty(), |row| {
                            row.children(crate::flags::flag(&country).map(|flag| {
                                crate::flags::labelled(
                                    SharedString::from(format!("chat-user-flag-{name}")),
                                    &country,
                                    flag,
                                    true,
                                )
                                .w(px(16.0))
                                .h(px(16.0))
                            }))
                        })
                        .child(
                            div()
                                .flex()
                                .min_w_0()
                                .truncate()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(nick_color)
                                .when_some(clan, |nick, clan| {
                                    nick.child(
                                        div()
                                            .flex_none()
                                            .mr(px(4.0))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(theme.muted)
                                            .child(format!("[{clan}]")),
                                    )
                                })
                                .child(div().min_w_0().truncate().child(name.clone())),
                        )
                        .children(note_badge);

                    elements.push(
                        div()
                            .id(SharedString::from(format!("chat-user-{name}")))
                            .w_full()
                            .role(Role::ListItem)
                            .aria_label(name.clone())
                            .h(px(26.0))
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(6.0))
                            .px(px(6.0))
                            .rounded(theme.radius("sm"))
                            .text_size(px(13.0))
                            .hover(|row| row.bg(theme.surface_hover))
                            .child(identity)
                            .when(shows_rating, |row| {
                                row.child(
                                    div()
                                        .flex_none()
                                        .min_w(px(32.0))
                                        .flex()
                                        .justify_end()
                                        .text_size(px(12.0))
                                        .text_color(theme.muted)
                                        .child(rating.map_or_else(
                                            || "\u{2013}".to_owned(),
                                            |r| r.to_string(),
                                        )),
                                )
                            })
                            .children(game_badge)
                            .context_menu(move |menu, _, cx| player_menu(menu, &view, &target, cx))
                            .into_any_element(),
                    );
                }
            }
        }
        elements
    }

    pub(super) fn render_game_popover(
        &mut self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let hovered = self.hovered_game.clone()?;
        let presence = self.model.presence(&hovered.login)?.clone();
        let theme = tokens(cx).clone();
        let viewport_h = f32::from(window.viewport_size().height);
        let viewport_w = f32::from(window.viewport_size().width);
        let top = hovered.anchor_y.clamp(8.0, (viewport_h - 280.0).max(8.0));
        let right = hovered
            .anchor_x
            .map_or(f32::from(self.roster_width) + 12.0, |left| {
                (viewport_w - left + 8.0).max(8.0)
            });
        let card = self.render_game_summary_card(&presence, CardPlace::Popover, cx);
        // `.chat-game-popover`: 460 px holds two teams side by side; one team,
        // or none yet, is not a matchup and gets 340 px.
        let teams = presence
            .game
            .teams
            .values()
            .filter(|players| !players.is_empty())
            .count();
        let width = if teams == 1 || teams == 0 {
            340.0
        } else {
            460.0
        };

        Some(
            div()
                .id("chat-game-popover")
                .role(Role::Tooltip)
                .absolute()
                .top(px(top))
                .right(px(right))
                .w(px(width))
                .max_h(px((viewport_h - top - 16.0).max(160.0)))
                .overflow_y_scroll()
                .p(theme.space(3))
                .bg(theme.surface_raised)
                .text_color(theme.text)
                .border_1()
                .border_color(theme.border_strong)
                .rounded(theme.radius("md"))
                .shadow(theme.popover_shadow())
                .occlude()
                .on_hover(cx.listener(|this, entered: &bool, window, cx| {
                    if *entered {
                        this.hover_close_task = None;
                    } else {
                        this.schedule_close_game_popover(window, cx);
                    }
                }))
                .child(card)
                .into_any_element(),
        )
    }

    pub(super) fn render_rating_popover(
        &self,
        window: &Window,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let hovered = self.hovered_rating.as_ref()?;
        let theme = tokens(cx).clone();
        let viewport_h = f32::from(window.viewport_size().height);
        let top = hovered.anchor_y.clamp(8.0, (viewport_h - 240.0).max(8.0));
        let name = display_name(&self.model, &hovered.login);
        let profile = self.model.profile(&hovered.login);
        let card = render_player_rating_card(&name, profile, &theme);

        Some(
            div()
                .absolute()
                .top(px(top))
                .right(px(f32::from(self.roster_width) + 12.0))
                .child(card)
                .into_any_element(),
        )
    }

    fn render_peer(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = tokens(cx).clone();
        let name = self.model.active.name.clone();
        let online = self.model.peer.as_ref().and_then(|peer| peer.online);
        let presence = self.model.peer.as_ref().and_then(|peer| peer.game.clone());
        let nickname = name.clone();
        let view = cx.weak_entity();
        let name_button = crate::controls::button("chat-peer-name")
            .ghost()
            .small()
            .label(name.clone())
            .tooltip(t_args("chat.menu.aria", &[("nickname", &name)]))
            .accessible_menu(move |menu, _, cx| player_menu(menu, &view, &nickname, cx));

        let mut content = div()
            .id("chat-peer")
            .role(Role::Complementary)
            .aria_label(t_args("chat.aside.title", &[("name", &name)]))
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .items_stretch()
            .gap(theme.space(3))
            .p(theme.space(3))
            .child(div().flex().items_center().child(name_button));

        if let Some(presence) = presence {
            let game_id = presence.game.id;
            let is_live = presence.status.is_live();
            let map_folder = presence.game.map.clone();
            let tier = roster_tier(self.roster_width);
            let card = self.render_game_summary_card(&presence, CardPlace::Aside(tier), cx);

            let is_gen = is_generated_map(&map_folder);
            let (gen_busy, gen_missing) = if is_gen {
                self.core.read(cx).read(|state| {
                    let busy = state.map_generator.status.is_busy();
                    let installed = state
                        .maps
                        .installed
                        .iter()
                        .any(|m| m.folder_name.eq_ignore_ascii_case(&map_folder));
                    (busy, !installed)
                })
            } else {
                (false, false)
            };

            let mut actions = div()
                .flex()
                .flex_col()
                .gap(theme.space(2))
                .pt(theme.space(2))
                .border_t_1()
                .border_color(theme.border);
            if is_gen && (gen_missing || gen_busy) {
                let map_name = map_folder.clone();
                let gen_label = t(if gen_busy {
                    "lobby.browser.generatingMap"
                } else {
                    "lobby.browser.generateMap"
                });
                actions = actions.child(
                    crate::controls::button("chat-peer-generate-map")
                        .w_full()
                        .icon(icon(if gen_busy { "refresh" } else { "plus" }).size(px(14.0)))
                        .label(gen_label)
                        .disabled(gen_busy)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.dispatch(
                                cx,
                                MapGeneratorCommand::GenerateNamed {
                                    map_name: map_name.clone(),
                                },
                            );
                        })),
                );
            }
            actions = actions.child(
                crate::controls::button("chat-peer-game")
                    .primary()
                    .w_full()
                    .icon(icon(if is_live { "eye" } else { "play" }).size(px(15.0)))
                    .label(t(if is_live {
                        "chat.aside.watch"
                    } else {
                        "chat.aside.join"
                    }))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.open_game(game_id, is_live, window, cx)
                    })),
            );

            content = content.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(theme.space(3))
                    .p(theme.space(3))
                    .rounded(theme.radius("md"))
                    .bg(theme.surface)
                    .border_1()
                    .border_color(theme.border)
                    .child(card)
                    .child(actions),
            );
        } else {
            if let Some(is_online) = online {
                content = content.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(theme.space(2))
                        .text_size(px(13.0))
                        .text_color(theme.muted)
                        .child(icon("user").size(px(15.0)))
                        .child(t_args(
                            if is_online {
                                "chat.aside.online"
                            } else {
                                "chat.aside.offline"
                            },
                            &[("name", &name)],
                        )),
                );
            }
            if online != Some(false) {
                content = content.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(theme.space(2))
                        .text_size(px(13.0))
                        .text_color(theme.muted)
                        .child(icon("users").size(px(15.0)))
                        .child(t_args("chat.aside.notInGame", &[("name", &name)])),
                );
            }
        }
        content
    }

    pub(super) fn open_game(
        &mut self,
        id: i32,
        live: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let game = self.core.read(cx).read(|state| {
            let games = if live {
                &state.lobby.live_games
            } else {
                &state.lobby.games
            };
            games.iter().find(|game| game.id == id).cloned()
        });
        let Some(game) = game else {
            self.game_notice = true;
            cx.notify();
            return;
        };
        self.game_notice = false;
        if live {
            self.dispatch(
                cx,
                ReplayCommand::WatchLive(LiveReplayTarget {
                    uid: game.id,
                    mod_name: game.mod_name,
                    map: game.map,
                }),
            );
        } else if game.password_protected {
            self.password_game = Some((id, game.title));
            self.password_input.update(cx, |input, cx| {
                input.set_value("", window, cx);
                input.focus(window, cx);
            });
        } else {
            self.join_game(id, None, cx);
        }
        cx.notify();
    }

    fn join_game(&self, id: i32, password: Option<String>, cx: &App) {
        crate::views::play::join_progress::remember_join_request(id);
        self.dispatch(
            cx,
            LobbyCommand::Join {
                id,
                password,
                replace_mods: false,
            },
        );
    }

    pub(super) fn submit_password(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((id, _)) = &self.password_game {
            let password = self.password_input.read(cx).value().to_string();
            if !password.is_empty() {
                self.join_game(*id, Some(password), cx);
                self.close_password(window, cx);
                self.focus_composer(window, cx);
            }
        }
    }

    pub(super) fn close_password(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.password_game.take().is_some() {
            self.password_input
                .update(cx, |input, cx| input.set_value("", window, cx));
            cx.notify();
        }
    }

    pub(super) fn render_password(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = tokens(cx).clone();
        let (_, title) = self.password_game.as_ref().expect("game password prompt");
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(theme.space(2))
            .p(theme.space(2))
            .border_b_1()
            .border_color(theme.border)
            .child(t_args("lobby.private.prompt", &[("title", title)]))
            .child(
                div().flex_1().min_w(theme.space(4) * 7.).child(
                    Input::new(&self.password_input)
                        .small()
                        .aria_label(t("lobby.private.placeholder")),
                ),
            )
            .child(
                crate::controls::button("chat-password-join")
                    .small()
                    .primary()
                    .label(t("lobby.private.join"))
                    .on_click(cx.listener(|this, _, window, cx| this.submit_password(window, cx))),
            )
            .child(
                crate::controls::button("chat-password-cancel")
                    .small()
                    .ghost()
                    .label(t("lobby.private.cancel"))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.close_password(window, cx);
                        this.focus_composer(window, cx);
                    })),
            )
    }
}

pub(super) fn player_menu(
    menu: PopupMenu,
    view: &WeakEntity<ChatView>,
    name: &str,
    cx: &App,
) -> PopupMenu {
    player_menu_for_game(menu, view, name, None, cx)
}

pub(super) fn player_menu_for_game(
    mut menu: PopupMenu,
    view: &WeakEntity<ChatView>,
    name: &str,
    game_id: Option<i32>,
    cx: &App,
) -> PopupMenu {
    let Some(entity) = view.upgrade() else {
        return menu;
    };
    let chat = entity.read(cx);
    let is_self = name.eq_ignore_ascii_case(&chat.model.username);
    let (id, lookup_needed, friend, foe, muted, in_party, may_invite, game) =
        chat.core.read(cx).read(|state| {
            let lookup = state
                .social
                .login_lookups
                .iter()
                .rev()
                .find(|item| item.login.eq_ignore_ascii_case(name));
            let id = state
                .social
                .player(name)
                .map(|player| player.id)
                .or_else(|| {
                    state
                        .social
                        .contacts
                        .entries
                        .iter()
                        .find(|entry| {
                            entry
                                .login
                                .as_deref()
                                .is_some_and(|login| login.eq_ignore_ascii_case(name))
                        })
                        .map(|entry| entry.player_id)
                })
                .or_else(|| lookup.and_then(|item| item.id));
            let owner = state.lobby.party.owner_id;
            let own_id = state.auth.player.as_ref().map(|player| player.id);
            let presence = game_presence_for_player(
                &state.lobby.games,
                &state.lobby.live_games,
                name,
                now_seconds(),
            );
            (
                id,
                id.is_none() && lookup.is_none(),
                state.social.is_friend(name),
                state.social.is_foe(name),
                state
                    .settings
                    .chat
                    .muted_players
                    .iter()
                    .any(|login| login.eq_ignore_ascii_case(name)),
                id.is_some_and(|id| {
                    state
                        .lobby
                        .party
                        .members
                        .iter()
                        .any(|member| member.player_id == id)
                }),
                owner.is_none() || owner == own_id,
                presence,
            )
        });
    // Profile lookup leads the menu, as in the web client's `UserMenu`:
    // double-clicking a name already opens a private message.
    menu = menu.item(player_action(
        "chat.menu.viewProfile",
        view,
        name,
        move |this, name, window, cx| {
            player_card::open(&this.core, id, name, None, window, cx);
        },
    ));
    if !is_self {
        if lookup_needed {
            chat.dispatch(
                cx,
                SocialCommand::LookUpLogin {
                    login: name.to_owned(),
                },
            );
        }
        menu = menu.item(
            player_action(
                "chat.menu.privateMessage",
                view,
                name,
                |this, name, window, cx| {
                    this.open_conversation(name, window, cx);
                },
            )
            .disabled(!chat.model.can_send()),
        );
    }
    menu = menu.item(player_action(
        "chat.menu.copyUsername",
        view,
        name,
        |_, name, _, cx| {
            cx.write_to_clipboard(ClipboardItem::new_string(name));
        },
    ));
    if muted {
        menu = menu.item(player_action(
            "chat.menu.unmute",
            view,
            name,
            |this, name, _, cx| {
                this.dispatch(
                    cx,
                    SettingsCommand::SetListMember {
                        list: PreferenceList::MutedPlayers,
                        value: name,
                        member: false,
                    },
                );
            },
        ));
    }
    if let Some(presence) = game {
        let is_live = presence.status.is_live();
        let key = if is_live {
            "chat.menu.watchLive"
        } else {
            "chat.menu.joinGame"
        };
        menu = menu.item(player_action(
            key,
            view,
            name,
            move |this, _, window, cx| {
                this.open_game(presence.game.id, is_live, window, cx);
            },
        ));
    }
    if !is_self {
        if let Some(id) = id {
            menu = menu.separator();
            for (relation, current, add, remove) in [
                (
                    Relation::Friend,
                    friend,
                    "chat.menu.addFriend",
                    "chat.menu.removeFriend",
                ),
                (
                    Relation::Foe,
                    foe,
                    "chat.menu.addFoe",
                    "chat.menu.removeFoe",
                ),
            ] {
                menu = menu.item(player_action(
                    if current { remove } else { add },
                    view,
                    name,
                    move |this, login, _, cx| {
                        this.dispatch(
                            cx,
                            SocialCommand::SetRelation {
                                player_id: id,
                                login,
                                relation,
                                member: !current,
                            },
                        );
                    },
                ));
            }
            if may_invite {
                let (key, command) = if in_party {
                    (
                        "chat.menu.kickFromParty",
                        LobbyCommand::KickPartyMember { player_id: id },
                    )
                } else {
                    (
                        "chat.menu.inviteToParty",
                        LobbyCommand::InviteToParty { player_id: id },
                    )
                };
                menu = menu.item(player_action(key, view, name, move |this, _, _, cx| {
                    this.dispatch(cx, command.clone())
                }));
            }
            menu = menu.separator();
            menu = menu.item(player_action(
                "chat.menu.reportPlayer",
                view,
                name,
                move |this, login, _, cx| {
                    crate::reporting::open_report(&this.core, id, login, game_id, cx);
                },
            ));
        } else if lookup_needed {
            menu = menu.separator();
            menu = menu.item(PopupMenuItem::new(t("chat.menu.lookingUp")).disabled(true));
        }
    }
    menu
}

fn player_action(
    key: &str,
    view: &WeakEntity<ChatView>,
    name: &str,
    action: impl Fn(&mut ChatView, String, &mut Window, &mut Context<ChatView>) + 'static,
) -> PopupMenuItem {
    let name = name.to_owned();
    let view = view.clone();
    PopupMenuItem::new(t(key)).on_click(move |_, window, cx| {
        let _ = view.update(cx, |this, cx| action(this, name.clone(), window, cx));
    })
}

/// The roster menu's `.settings-segmented`: the settings strip with its
/// choices sharing the width, 26 px tall at 12 px (`.chat-roster-view-row`).
fn compact_segments<T: PartialEq + Copy + 'static>(
    group_id: &'static str,
    accessible: String,
    options: Vec<(T, String)>,
    selected: T,
    on_select: impl Fn(T, &mut Window, &mut App) + 'static,
    colors: &Tokens,
) -> impl IntoElement {
    let on_select = std::rc::Rc::new(on_select);
    div()
        .id(group_id)
        .role(Role::Group)
        .aria_label(accessible)
        .flex()
        .items_center()
        .p(px(2.0))
        .bg(colors.surface_raised)
        .border_1()
        .border_color(colors.border)
        .rounded(colors.radius("md"))
        .children(options.into_iter().enumerate().map(|(ix, (value, label))| {
            let active = value == selected;
            let click = on_select.clone();
            div()
                .id((group_id, ix))
                .role(Role::Button)
                .aria_label(label.clone())
                .flex_1()
                .min_w_0()
                .min_h(px(26.0))
                .px(px(6.0))
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(12.0))
                .rounded(colors.radius("sm"))
                .cursor_pointer()
                .map(|item| {
                    if active {
                        item.text_color(colors.text).bg(colors.surface_hover)
                    } else {
                        item.text_color(colors.muted)
                            .hover(|style| style.text_color(colors.text))
                    }
                })
                .on_click(move |_, window, cx| click(value, window, cx))
                .child(div().truncate().child(label))
        }))
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use faf_domain::state::{
        AppState, ChatChannel, ChatUser, LobbyStatus, PlayerLobbyRating, PlayerProfile,
    };

    use super::{
        category, clamp_roster_width, roster_tier, shape_roster_indices, ChatModel, RosterOrder,
        RosterTier, RosterView, GROUPS, ROSTER_MAX_WIDTH, ROSTER_MEDIUM_FROM, ROSTER_MIN_WIDTH,
        ROSTER_WIDE_FROM,
    };

    fn user(name: &str) -> ChatUser {
        ChatUser {
            name: name.into(),
            elevation: String::new(),
        }
    }

    fn profile(login: &str, ratings: &[(&str, i32)]) -> PlayerProfile {
        PlayerProfile {
            id: 1,
            login: login.into(),
            global_rating: 0,
            ratings: ratings
                .iter()
                .map(|&(board, rating)| PlayerLobbyRating {
                    leaderboard: board.into(),
                    rating,
                    mean: f64::from(rating),
                    deviation: 0.0,
                    games_played: 1,
                })
                .collect(),
            ..Default::default()
        }
    }

    #[test]
    fn roster_classifies_self_staff_clan_and_irc_only() {
        let mut state = AppState::default();
        let room = "#aeolus";
        state.chat.username = "Self".into();
        state.chat.active_channel = room.into();
        state.chat.channels.push(ChatChannel {
            name: room.into(),
            users: ["Self", "Staff", "Friend", "Clan", "IRC", "Foe"]
                .map(user)
                .to_vec(),
            ..Default::default()
        });
        state.social.staff = vec!["Staff".into()];
        state.social.friends = vec!["Friend".into()];
        state.social.foes = vec!["Foe".into()];
        state.social.players = ["Self", "Friend", "Clan"]
            .map(|login| PlayerProfile {
                login: login.into(),
                clan: "FAF".into(),
                ..Default::default()
            })
            .to_vec();
        state.lobby.status = LobbyStatus::Connected;
        let model = ChatModel::from_state(&state, "global");
        let own_clan = model
            .person(&model.username)
            .map(|me| me.clan.as_str())
            .filter(|clan| !clan.is_empty());
        let groups = model
            .active
            .users
            .iter()
            .map(|user| GROUPS[category(&model, user, own_clan)].0)
            .collect::<Vec<_>>();
        assert_eq!(
            groups,
            ["self", "moderators", "friends", "clan", "ircOnly", "foes"]
        );
        state.lobby.status = LobbyStatus::Disconnected;
        let model = ChatModel::from_state(&state, "global");
        assert_eq!(
            GROUPS[category(&model, &user("IRC"), own_clan)].0,
            "players"
        );
    }

    #[test]
    fn roster_tier_covers_full_range_and_respects_thresholds() {
        assert_eq!(roster_tier(ROSTER_WIDE_FROM - 1), RosterTier::Medium);
        assert_eq!(roster_tier(ROSTER_MEDIUM_FROM - 1), RosterTier::Narrow);
        assert_eq!(roster_tier(ROSTER_WIDE_FROM), RosterTier::Wide);
        assert_eq!(roster_tier(ROSTER_MEDIUM_FROM), RosterTier::Medium);
        assert_eq!(roster_tier(ROSTER_MIN_WIDTH), RosterTier::Narrow);
        assert_eq!(roster_tier(ROSTER_MAX_WIDTH), RosterTier::Wide);
        const {
            assert!(ROSTER_MEDIUM_FROM > ROSTER_MIN_WIDTH);
            assert!(ROSTER_WIDE_FROM > ROSTER_MEDIUM_FROM);
            assert!(ROSTER_WIDE_FROM <= ROSTER_MAX_WIDTH);
        }
        for width in ROSTER_MIN_WIDTH..=ROSTER_MAX_WIDTH {
            let clamped = clamp_roster_width(f32::from(width));
            assert_eq!(clamped, width);
            assert!(matches!(
                roster_tier(clamped),
                RosterTier::Narrow | RosterTier::Medium | RosterTier::Wide
            ));
        }
        assert_eq!(clamp_roster_width(50.0), ROSTER_MIN_WIDTH);
        assert_eq!(clamp_roster_width(999.0), ROSTER_MAX_WIDTH);
    }

    #[test]
    fn roster_sort_orders_by_rating_filters_range_and_keeps_self() {
        let profiles: HashMap<String, PlayerProfile> = [
            (
                "ada".into(),
                profile("Ada", &[("global", 900), ("ladder_1v1", 1500)]),
            ),
            ("bert".into(), profile("Bert", &[("global", 1400)])),
            (
                "cleo".into(),
                profile("Cleo", &[("global", 1400), ("ladder_1v1", 800)]),
            ),
        ]
        .into_iter()
        .collect();
        let users = vec![user("ircOnly"), user("Ada"), user("Bert"), user("Cleo")];
        let all: Vec<usize> = (0..users.len()).collect();
        let profile_of = |nick: &str| profiles.get(&nick.to_ascii_lowercase());
        let names = |ixs: Vec<usize>| -> Vec<&str> {
            ixs.into_iter().map(|i| users[i].name.as_str()).collect()
        };

        let default = RosterView::default();
        assert!(!default.is_active());
        assert_eq!(
            names(shape_roster_indices(
                &all,
                &users,
                default,
                profile_of,
                |_| false
            )),
            vec!["ircOnly", "Ada", "Bert", "Cleo"]
        );

        let by_global = RosterView {
            order: RosterOrder::Rating,
            ..default
        };
        assert_eq!(
            names(shape_roster_indices(
                &all,
                &users,
                by_global,
                profile_of,
                |_| false
            )),
            vec!["Bert", "Cleo", "Ada", "ircOnly"]
        );

        let by_1v1 = RosterView {
            board: "ladder_1v1",
            order: RosterOrder::Rating,
            ..default
        };
        assert_eq!(
            names(shape_roster_indices(
                &all,
                &users,
                by_1v1,
                profile_of,
                |_| false
            )),
            vec!["Ada", "Cleo", "ircOnly", "Bert"]
        );

        let min_1000 = RosterView {
            min: Some(1000),
            ..default
        };
        assert_eq!(
            names(shape_roster_indices(
                &all,
                &users,
                min_1000,
                profile_of,
                |_| false
            )),
            vec!["Bert", "Cleo"]
        );

        let max_1v1 = RosterView {
            board: "ladder_1v1",
            max: Some(1000),
            ..default
        };
        assert_eq!(
            names(shape_roster_indices(
                &all,
                &users,
                max_1v1,
                profile_of,
                |_| false
            )),
            vec!["Cleo"]
        );

        let kept = shape_roster_indices(
            &all,
            &users,
            RosterView {
                min: Some(5000),
                ..default
            },
            profile_of,
            |u| u.name == "Ada",
        );
        assert_eq!(names(kept), vec!["Ada"]);
    }
}
