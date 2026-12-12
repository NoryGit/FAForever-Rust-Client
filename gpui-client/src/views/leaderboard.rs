//! The Leaderboard tab, a port of `ui/src/features/leaderboard/`: the rating
//! boards (one table with a column per board, the ranked one chosen by its
//! header) and the competitive leagues (season, own placement, division
//! chart), each with the selected player's details beside the table, and the
//! "How rating works" page over them. Keep the constructor's signature:
//! `views::build` calls it.

pub mod format;
pub mod player_card;

mod details;
mod explainer;
mod figures;
mod league_panel;
mod names;
mod pagination;
mod ratings_panel;
mod table;

use std::collections::HashMap;
use std::time::Duration;

use faf_domain::state::settings::{BrowsingPreferencesPatch, PreferenceList};
use faf_domain::state::*;
use gpui_kit::component::button::ButtonVariants;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::menu::PopupMenuItem;
use gpui_kit::component::{Disableable, Icon, IconName, Selectable, Sizable, WindowExt};
use gpui_kit::prelude::*;
use gpui_kit::*;

use crate::core::{Core, Slice, StateChanged};
use crate::i18n::{t, t_args, t_count, t_plural};
use crate::theme::tokens;
use player_card::parts::{empty, eyebrow, panel, tip};
use table::{CrossRatings, Field};

const MODES: [(LeaderboardMode, &str); 2] = [
    (LeaderboardMode::Ratings, "leaderboard.view.ratings"),
    (LeaderboardMode::Leagues, "leaderboard.view.leagues"),
];

/// The details panel's width beside the tables (`--leaderboard-detail-width`).
const DETAIL_WIDTH: f32 = 300.;

/// At or below this window width the tables and their player panel stack in
/// one column (`@media (max-width: 900px)` in `leaderboard.css`).
const ONE_COLUMN_WIDTH: f32 = 900.;

/// The table's height in the one-column layout, where the view scrolls as a
/// whole rather than giving the table what is left of the window.
const STACKED_TABLE_HEIGHT: f32 = 360.;

fn one_column(window: &Window) -> bool {
    f32::from(window.viewport_size().width) <= ONE_COLUMN_WIDTH
}

pub struct LeaderboardView {
    core: Entity<Core>,
    /// The leaderboard slice, copied on every change to it.
    state: LeaderboardState,
    /// What the other boards say about the players on the page, by player.
    cross: CrossRatings,
    /// The rating table's optional columns that are shown.
    columns: Vec<Field>,
    /// The saved "include previous names" choice, to notice when it changes.
    saved_former_names: bool,
    filter_memory: FilterMemory,
    /// The signed-in player, for "your placement" and the details actions.
    me: Option<(i32, String)>,
    friends: Vec<String>,
    worn: Option<HashMap<i32, usize>>,
    mode_focus: Vec<FocusHandle>,
    ratings: ratings_panel::Ratings,
    league: league_panel::League,
    /// The player whose name was just copied, for the check mark.
    copied: Option<i32>,
    copy_reset: Option<Task<()>>,
    active: bool,
    dirty_slices: std::collections::BTreeSet<Slice>,
    _subscriptions: Vec<Subscription>,
}

impl LeaderboardView {
    pub fn new(core: Entity<Core>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let (ratings, mut subscriptions) = ratings_panel::Ratings::new(&core, window, cx);
        let (league, league_subscriptions) = league_panel::League::new(&core, window, cx);
        subscriptions.extend(league_subscriptions);
        subscriptions.push(cx.subscribe_in(
            &core,
            window,
            |this, _, event: &StateChanged, window, cx| this.refresh(event, window, cx),
        ));
        let mut view = Self {
            core,
            state: LeaderboardState::default(),
            cross: CrossRatings::new(),
            columns: Vec::new(),
            saved_former_names: false,
            filter_memory: FilterMemory::default(),
            me: None,
            friends: Vec::new(),
            worn: None,
            mode_focus: MODES.iter().map(|_| cx.focus_handle()).collect(),
            ratings,
            league,
            copied: None,
            copy_reset: None,
            active: true,
            dirty_slices: std::collections::BTreeSet::new(),
            _subscriptions: subscriptions,
        };
        // The service ignores this once the catalogue is loaded or loading.
        view.send(LeaderboardCommand::LoadCatalog, cx);
        view.refresh(&StateChanged([Slice::All].into()), window, cx);
        view
    }

    /// Rows the API sent without an avatar take the one the player wears in
    /// the lobby, as the player card does: the API leaves some selected
    /// avatars out (the signed-in player's own among them), while the lobby
    /// reports what every online player has on.
    fn fill_worn_avatars(&mut self, players: &[PlayerProfile]) {
        let entries = self
            .state
            .rating_page
            .entries
            .iter_mut()
            .chain(&mut self.state.season_entries);
        for entry in entries.filter(|entry| entry.avatar_url.is_none()) {
            let worn = self.worn.get_or_insert_with(|| {
                players
                    .iter()
                    .enumerate()
                    .filter(|(_, player)| !player.avatar_url.trim().is_empty())
                    .map(|(index, player)| (player.id, index))
                    .collect()
            });
            if let Some(player) = worn
                .get(&entry.player_id)
                .and_then(|&index| players.get(index))
                .filter(|player| {
                    player.id == entry.player_id && !player.avatar_url.trim().is_empty()
                })
            {
                entry.avatar_url = Some(player.avatar_url.clone());
                if entry.avatar_tooltip.is_none() && !player.avatar_tooltip.is_empty() {
                    entry.avatar_tooltip = Some(player.avatar_tooltip.clone());
                }
            }
        }
    }

    fn refresh(&mut self, event: &StateChanged, window: &mut Window, cx: &mut Context<Self>) {
        let nav = event.touches(Slice::Nav);
        let mut leaderboard = event.touches(Slice::Leaderboard);
        let mut settings = event.touches(Slice::Settings);
        let mut social = event.touches(Slice::Social);
        let mut auth = event.touches(Slice::Auth);
        if !(nav || leaderboard || settings || social || auth) {
            return;
        }
        let was_active = self.active;
        if nav {
            self.active = self
                .core
                .read(cx)
                .read(|state| state.nav.active_tab == faf_domain::state::Tab::Leaderboard);
        }
        if !self.active {
            for slice in [
                Slice::Leaderboard,
                Slice::Settings,
                Slice::Social,
                Slice::Auth,
            ] {
                if event.touches(slice) {
                    self.dirty_slices.insert(slice);
                }
            }
            return;
        }
        let became_active = !was_active && self.active;
        if became_active && !self.dirty_slices.is_empty() {
            leaderboard |= self.dirty_slices.contains(&Slice::Leaderboard);
            settings |= self.dirty_slices.contains(&Slice::Settings);
            social |= self.dirty_slices.contains(&Slice::Social);
            auth |= self.dirty_slices.contains(&Slice::Auth);
            self.dirty_slices.clear();
        }
        if !(became_active || leaderboard || settings || social || auth) {
            return;
        }
        let mut former_names_changed = false;
        self.core.read(cx).read(|state| {
            if leaderboard {
                if self.state.cross_ratings != state.leaderboard.cross_ratings {
                    self.cross = table::cross_rating_index(&state.leaderboard.cross_ratings);
                }
                self.state = state.leaderboard.clone();
            }
            if settings {
                let browsing = &state.settings.browsing;
                self.columns = browsing
                    .leaderboard_rating_columns
                    .iter()
                    .filter_map(|key| Field::from_key(key))
                    .collect();
                if self.saved_former_names != browsing.leaderboard_include_former_names {
                    self.saved_former_names = browsing.leaderboard_include_former_names;
                    former_names_changed = true;
                }
                self.filter_memory = state.settings.general.filter_memory;
            }
            if social {
                self.friends = state.social.friends.clone();
                self.worn = None;
            }
            if leaderboard || social {
                self.fill_worn_avatars(&state.social.players);
            }
            if auth {
                self.me = state
                    .auth
                    .player
                    .as_ref()
                    .map(|player| (player.id, player.name.clone()));
            }
        });
        if former_names_changed {
            self.ratings.include_former_names = self.saved_former_names;
            self.update_player_placeholder(window, cx);
        }
        if leaderboard || settings {
            self.ratings_changed(window, cx);
        }
        if leaderboard || auth {
            self.league_changed(cx);
        }
        cx.notify();
    }

    fn send(&self, command: impl Into<faf_domain::AppCommand>, cx: &App) {
        self.core.read(cx).dispatch(command);
    }

    fn patch(&self, patch: BrowsingPreferencesPatch, cx: &App) {
        self.send(
            SettingsCommand::PatchBrowsing {
                patch: Box::new(patch),
            },
            cx,
        );
    }

    /// A remembered filter of this tab, when the filter setting keeps filters
    /// across a restart (#447).
    fn remembered(&self, key: &str, cx: &App) -> Option<serde_json::Value> {
        if self.filter_memory != FilterMemory::Restart {
            return None;
        }
        self.core.read(cx).read(|state| {
            state
                .settings
                .browsing
                .remembered_filters
                .get(key)
                .and_then(|raw| serde_json::from_str(raw).ok())
        })
    }

    /// Keep a filter for the next session, when the filter setting asks for it.
    fn remember(&self, key: &str, value: serde_json::Value, cx: &App) {
        if self.filter_memory != FilterMemory::Restart {
            return;
        }
        let encoded = value.to_string();
        self.send(SettingsCommand::remember_filter(key, encoded), cx);
    }

    fn set_mode(&mut self, mode: LeaderboardMode, cx: &mut Context<Self>) {
        // The panel's first load waits for its mode, as the web panel waits to
        // be mounted; the state change that follows runs it.
        self.send(LeaderboardCommand::SetMode { mode }, cx);
        cx.notify();
    }

    fn mode_tabs(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = tokens(cx).clone();
        div()
            .id("leaderboard-modes")
            .role(Role::TabList)
            .aria_label(t("leaderboard.view.leaderboardMode"))
            .flex()
            .gap(colors.space(1))
            .children(MODES.iter().enumerate().map(|(index, &(mode, key))| {
                let active = self.state.mode == mode;
                let label = t(key);
                let focus = self.mode_focus[index].clone().tab_stop(active);
                let next_focus = self.mode_focus.clone();
                let core = self.core.clone();
                div()
                    .id(("leaderboard-mode", index))
                    .role(Role::Tab)
                    .aria_label(label.clone())
                    .aria_selected(active)
                    .track_focus(&focus)
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .px(px(14.))
                    .h(px(42.))
                    .mb(px(-1.))
                    .text_size(px(13.))
                    .font_weight(FontWeight(550.))
                    .border_b_2()
                    .border_color(if active {
                        colors.text
                    } else {
                        colors.text.opacity(0.)
                    })
                    .text_color(if active { colors.text } else { colors.muted })
                    .hover(|style| style.text_color(colors.text))
                    .focus_visible(|style| {
                        style.bg(colors.surface_hover).border_color(colors.accent)
                    })
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| this.set_mode(mode, cx)))
                    .on_a11y_action(AccessibleAction::Click, move |_, _, cx| {
                        core.read(cx).dispatch(LeaderboardCommand::SetMode { mode });
                    })
                    .on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                        if event.keystroke.modifiers.modified() {
                            return;
                        }
                        let next = match event.keystroke.key.as_str() {
                            "left" => (index + MODES.len() - 1) % MODES.len(),
                            "right" => (index + 1) % MODES.len(),
                            "home" => 0,
                            "end" => MODES.len() - 1,
                            "enter" | "space" => index,
                            _ => return,
                        };
                        next_focus[next].focus(window, cx);
                        this.set_mode(MODES[next].0, cx);
                        cx.stop_propagation();
                    }))
                    .child(
                        crate::theme::icon(if mode == LeaderboardMode::Ratings {
                            "activity"
                        } else {
                            "leaderboard"
                        })
                        .size(px(15.)),
                    )
                    .child(label)
            }))
    }

    /// The selected player's name went to the clipboard: show the check mark
    /// for a moment.
    fn copied_name(&mut self, player_id: i32, cx: &mut Context<Self>) {
        self.copied = Some(player_id);
        self.copy_reset = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(1_500))
                .await;
            let _ = this.update(cx, |this, cx| {
                this.copied = None;
                cx.notify();
            });
        }));
        cx.notify();
    }
}

impl Render for LeaderboardView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = tokens(cx).clone();
        let ready = self.state.catalog_status == LeaderboardStatus::Ready;
        let body = match (&self.state.catalog_status, self.state.mode) {
            (LeaderboardStatus::Failed { reason }, _) => {
                let sentence = t_args(
                    "leaderboard.view.catalogFailed",
                    &[("reason", &format::plain_error(reason))],
                );
                Some(
                    notice("leaderboard-catalog-failed", sentence, reason, cx)
                        .child(
                            crate::controls::button("leaderboard-catalog-retry")
                                .small()
                                .label(t("leaderboard.view.retry"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.send(LeaderboardCommand::LoadCatalog, cx)
                                })),
                        )
                        .into_any_element(),
                )
            }
            (_, LeaderboardMode::Ratings) if ready => {
                Some(self.ratings_panel(window, cx).into_any_element())
            }
            (_, LeaderboardMode::Leagues) if ready => {
                Some(self.league_panel(window, cx).into_any_element())
            }
            // Loading is said in the status bar, as in the web client.
            _ => None,
        };
        let mode_key = MODES
            .iter()
            .find(|(mode, _)| *mode == self.state.mode)
            .map_or("leaderboard.view.ratings", |(_, key)| key);
        // Stacked, the table and its player panel are taller than a short
        // window: the view scrolls as a whole, as the web page does when
        // `.leaderboard-view` gives up its fixed height.
        let stacked = one_column(window);
        let narrow_header = f32::from(window.viewport_size().width) <= 760.;
        div()
            .id("leaderboard")
            .size_full()
            .min_h_0()
            .min_w_0()
            .overflow_hidden()
            .when(stacked, |this| this.overflow_y_scroll())
            .pt(crate::theme::page_padding(cx))
            .pl(crate::theme::page_padding(cx))
            // `.leaderboard-view` keeps `scrollbar-gutter: stable`: 12 px
            // held for the scrollbar on the right, there or not.
            .pr(crate::theme::page_padding(cx) + px(12.))
            .pb(px(18.))
            .flex()
            .flex_col()
            .gap(px(12.))
            .text_size(px(13.))
            .child(
                div()
                    .flex()
                    .items_end()
                    .justify_between()
                    .when(narrow_header, |header| header.flex_col().items_start())
                    .gap(colors.space(3))
                    .border_b_1()
                    .border_color(colors.border)
                    .child(self.mode_tabs(cx))
                    .child(
                        crate::controls::button("leaderboard-explain")
                            .ghost()
                            .h(px(34.))
                            // Quiet until pointed at, as the web header action
                            // (`.leaderboard-explain-trigger`); the kit's hover
                            // brings the text colour back.
                            .text_color(colors.muted)
                            .icon(crate::theme::icon("info").size(px(15.)))
                            .label(t("leaderboard.rating.explainShort"))
                            .mb(px(4.))
                            .on_click(|_, window, cx| explainer::open(window, cx)),
                    ),
            )
            .children(body.map(|body| {
                div()
                    .id("leaderboard-panel")
                    .role(Role::TabPanel)
                    .aria_label(t(mode_key))
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .min_w_0()
                    .when(stacked, |this| this.flex_none())
                    .child(body)
            }))
    }
}

/// A failure said in a plain sentence, with the reason as sent on hover.
fn notice(id: &'static str, sentence: String, reason: &str, cx: &App) -> Stateful<Div> {
    let colors = tokens(cx).clone();
    let detail = reason.trim().to_string();
    div()
        .id(id)
        .role(Role::Alert)
        .aria_label(sentence.clone())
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
}

/// A failure inside a panel: the plain sentence in the error colour, the
/// reason on hover (`leaderboard-state leaderboard-error`).
fn state_error(id: &'static str, reason: &str, cx: &App) -> Stateful<Div> {
    let colors = tokens(cx);
    let detail = reason.trim().to_string();
    div()
        .id(id)
        .role(Role::Alert)
        .p(colors.space(4))
        .text_color(colors.color("error-text"))
        .child(format::plain_error(reason))
        .when(!detail.is_empty(), |this| this.tooltip(tip(detail)))
}

/// A caption over a control (`leaderboard-field`).
fn field(label: String, control: impl IntoElement, cx: &App) -> Div {
    let colors = tokens(cx);
    div()
        .flex()
        .flex_col()
        .gap(colors.space(1))
        .child(
            div()
                .text_size(px(11.))
                .text_color(colors.muted)
                .child(label),
        )
        .child(control)
}
