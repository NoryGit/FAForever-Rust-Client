//! Moderation report dialog and minimized dock bar, ported from
//! `ui/src/features/reporting/ReportPlayerModal.tsx` and
//! `ui/src/shared/reportIntent.ts`.
//!
//! Driven by `AppState::reporting` and `ReportingCommand`s. Mounted at the
//! shell level so any player menu can open it, and minimizable to a floating
//! dock above the status bar without losing the form's input.

use std::collections::HashSet;
use std::sync::Mutex;
use std::time::Duration;

use crate::checkbox::CheckboxText;
use faf_domain::protocol::report_log::MAX_REPORT_TEXT_CHARS;
use faf_domain::state::{
    ModerationReportSummary, ReportHistoryStatus, ReportLogAttachment, ReportLogExcerpt,
    ReportStatus, ReportingCommand, ReportingState,
};
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::{Input, InputEvent, InputState, Textarea, TextareaState};
use gpui_kit::component::{Disableable, Sizable};
use gpui_kit::prelude::*;
use gpui_kit::*;

use crate::core::{Core, Slice, StateChanged};
use crate::datetime;
use crate::i18n::{t, t_args};
use crate::theme::{icon, tokens, Tokens};
use crate::views::leaderboard::format::{number as format_number, plain_error};

/// How long the Replay ID field has to rest before a ticked game log is read
/// again for the new game ID, matching `LOG_REREAD_DELAY_MS`.
const LOG_REREAD_DELAY_MS: u64 = 400;

/// Pending game ID carried from the menu that opened a report to the form once
/// `ReportingEvent::Opened` arrives. Held for a single opening, matching
/// `ui/src/shared/reportIntent.ts`.
static PENDING_GAME_ID: Mutex<Option<i32>> = Mutex::new(None);

fn set_pending_game_id(game_id: Option<i32>) {
    let valid = game_id.filter(|&id| id > 0);
    *PENDING_GAME_ID.lock().unwrap_or_else(|e| e.into_inner()) = valid;
}

/// Open the moderation report dialog for a known player account, optionally
/// pre-filling the Replay ID field when opened from a game context.
pub fn open_report(
    core: &Entity<Core>,
    player_id: i32,
    login: String,
    game_id: Option<i32>,
    cx: &App,
) {
    set_pending_game_id(game_id);
    core.read(cx)
        .dispatch(ReportingCommand::Open { player_id, login });
}

/// Open the moderation report dialog for a player known only by login.
#[allow(dead_code)]
pub fn open_report_by_login(core: &Entity<Core>, login: String, game_id: Option<i32>, cx: &App) {
    set_pending_game_id(game_id);
    core.read(cx)
        .dispatch(ReportingCommand::OpenByLogin { login });
}

/// Take the game ID the report was opened for, once; `None` afterwards.
pub fn take_report_game_id() -> Option<i32> {
    PENDING_GAME_ID
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .take()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ReportTab {
    New,
    History,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ParsedGameId {
    Empty,
    Valid(i32),
    Invalid,
}

impl ParsedGameId {
    /// The game ID a log attachment would be requested for: `Some(None)` for
    /// no game ID, `Some(Some(id))` for a valid positive integer, or `None`
    /// while the field holds invalid input.
    fn log_game_id(self) -> Option<Option<i32>> {
        match self {
            Self::Empty => Some(None),
            Self::Valid(id) => Some(Some(id)),
            Self::Invalid => None,
        }
    }

    fn as_option(self) -> Option<i32> {
        match self {
            Self::Valid(id) => Some(id),
            Self::Empty | Self::Invalid => None,
        }
    }
}

fn parse_game_id(raw: &str) -> ParsedGameId {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return ParsedGameId::Empty;
    }
    match trimmed.parse::<i32>() {
        Ok(id) if id > 0 => ParsedGameId::Valid(id),
        _ => ParsedGameId::Invalid,
    }
}

/// The game ID an attachment was prepared or asked for; `None` when off.
fn attachment_game_id(attachment: &ReportLogAttachment) -> Option<Option<i32>> {
    match attachment {
        ReportLogAttachment::Off => None,
        ReportLogAttachment::Ready { excerpt } => Some(excerpt.requested_game_id),
        ReportLogAttachment::Preparing { game_id }
        | ReportLogAttachment::Unavailable { game_id }
        | ReportLogAttachment::Failed { game_id, .. } => Some(*game_id),
    }
}

/// Client-side form validation key, matching `ReportPlayerModal.tsx`.
fn validate_report(
    description: &str,
    game_id_raw: &str,
    incident_time: &str,
) -> Option<&'static str> {
    let length = description.trim().chars().count();
    if length > 0 && length < 10 {
        return Some("reporting.error.tooShort");
    }
    if length > MAX_REPORT_TEXT_CHARS {
        return Some("reporting.error.tooLong");
    }
    let parsed = parse_game_id(game_id_raw);
    if parsed == ParsedGameId::Invalid {
        return Some("reporting.error.gameId");
    }
    if matches!(parsed, ParsedGameId::Valid(_)) && incident_time.trim().is_empty() {
        return Some("reporting.error.gameTime");
    }
    None
}

fn can_submit_report(
    description: &str,
    game_id_raw: &str,
    incident_time: &str,
    status: &ReportStatus,
    attachment: &ReportLogAttachment,
) -> bool {
    if description.trim().chars().count() < 10 {
        return false;
    }
    if validate_report(description, game_id_raw, incident_time).is_some() {
        return false;
    }
    if matches!(status, ReportStatus::Submitting | ReportStatus::Submitted) {
        return false;
    }
    let attached = !matches!(attachment, ReportLogAttachment::Off);
    if !attached {
        return true;
    }
    let log_game_id = parse_game_id(game_id_raw).log_game_id();
    match (attachment, log_game_id) {
        (ReportLogAttachment::Ready { excerpt }, Some(wanted)) => {
            excerpt.requested_game_id == wanted
        }
        _ => false,
    }
}

/// Source headline for a prepared game log excerpt, and whether it fell back
/// to a different game than the one the report names.
fn excerpt_source_info(excerpt: &ReportLogExcerpt) -> (String, bool) {
    let of_reported_game =
        excerpt.log_game_id.is_some() && excerpt.log_game_id == excerpt.requested_game_id;
    let source = if of_reported_game {
        let id = excerpt
            .log_game_id
            .map(|id| id.to_string())
            .unwrap_or_default();
        t_args("reporting.attachLogSource.game", &[("id", &id)])
    } else if let Some(id) = excerpt.log_game_id {
        t_args(
            "reporting.attachLogSource.latest",
            &[("id", &id.to_string())],
        )
    } else {
        t("reporting.attachLogSource.latestUnknown")
    };
    let other_game = excerpt.requested_game_id.is_some() && !of_reported_game;
    (source, other_game)
}

/// Format a moderation status string in title case for history cards.
fn format_status_label(status: &str) -> String {
    let trimmed = status.trim();
    if trimmed.is_empty() {
        return t("reporting.statusFallback");
    }
    let lower = trimmed.to_lowercase();
    let mut chars = lower.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => t("reporting.statusFallback"),
    }
}

/// Window-level overlay managing the moderation report modal and its minimized
/// dock bar. Mounted by [`crate::shell::Shell`].
pub struct ReportingModal {
    core: Entity<Core>,
    state: ReportingState,
    open_key: Option<(Option<i32>, String)>,
    description: Entity<TextareaState>,
    game_id: Entity<InputState>,
    incident_time: Entity<InputState>,
    view: ReportTab,
    tab_focus: [FocusHandle; 2],
    excerpt_shown: bool,
    minimized: bool,
    expanded_history_logs: HashSet<i32>,
    reread_task: Option<Task<()>>,
    _subscriptions: Vec<Subscription>,
}

impl ReportingModal {
    pub fn new(core: Entity<Core>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let description = cx.new(|cx| {
            TextareaState::new(window, cx)
                .rows(7)
                .placeholder(t("reporting.describeBehaviorContext"))
        });
        let game_id =
            cx.new(|cx| InputState::new(window, cx).placeholder(t("reporting.eG12345678")));
        let incident_time =
            cx.new(|cx| InputState::new(window, cx).placeholder(t("reporting.eG18")));

        let mut subscriptions = Vec::new();
        subscriptions.push(cx.subscribe_in(
            &description,
            window,
            |_, _, event: &InputEvent, _, cx| {
                if matches!(event, InputEvent::Change) {
                    cx.notify();
                }
            },
        ));
        subscriptions.push(cx.subscribe_in(
            &game_id,
            window,
            |this, input, event: &InputEvent, window, cx| match event {
                InputEvent::Change => {
                    this.schedule_log_reread(cx);
                    cx.notify();
                }
                InputEvent::PressEnter { .. }
                    if input.update(cx, |s, cx| s.marked_text_range(window, cx).is_none()) =>
                {
                    this.submit(cx);
                }
                _ => {}
            },
        ));
        subscriptions.push(cx.subscribe_in(
            &incident_time,
            window,
            |this, input, event: &InputEvent, window, cx| match event {
                InputEvent::Change => cx.notify(),
                InputEvent::PressEnter { .. }
                    if input.update(cx, |s, cx| s.marked_text_range(window, cx).is_none()) =>
                {
                    this.submit(cx);
                }
                _ => {}
            },
        ));
        subscriptions.push(cx.subscribe_in(
            &core,
            window,
            |this, _, event: &StateChanged, window, cx| {
                if event.touches(Slice::Reporting) {
                    this.sync(window, cx);
                }
            },
        ));

        let mut modal = Self {
            core,
            state: ReportingState::default(),
            open_key: None,
            description,
            game_id,
            incident_time,
            view: ReportTab::New,
            tab_focus: [cx.focus_handle(), cx.focus_handle()],
            excerpt_shown: false,
            minimized: false,
            expanded_history_logs: HashSet::new(),
            reread_task: None,
            _subscriptions: subscriptions,
        };
        modal.sync(window, cx);
        modal
    }

    fn sync(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let next = self.core.read(cx).read(|state| state.reporting.clone());
        if next == self.state {
            return;
        }
        self.state = next;

        if self.state.open && self.state.player_id.is_some() {
            let key = (self.state.player_id, self.state.login.clone());
            if self.open_key.as_ref() != Some(&key) {
                self.open_key = Some(key);
                let opened_for = take_report_game_id();
                let game_text = opened_for.map(|id| id.to_string()).unwrap_or_default();
                self.description.update(cx, |input, cx| {
                    input.set_value("", window, cx);
                });
                self.game_id.update(cx, |input, cx| {
                    input.set_value(game_text, window, cx);
                });
                self.incident_time.update(cx, |input, cx| {
                    input.set_value("", window, cx);
                });
                self.view = ReportTab::New;
                self.excerpt_shown = false;
                self.minimized = false;
                self.expanded_history_logs.clear();
                self.reread_task = None;
                self.description.focus_handle(cx).focus(window, cx);
            } else {
                self.schedule_log_reread(cx);
            }
        } else {
            self.open_key = None;
            self.minimized = false;
            self.excerpt_shown = false;
            self.expanded_history_logs.clear();
            self.reread_task = None;
        }
        cx.notify();
    }

    fn schedule_log_reread(&mut self, cx: &mut Context<Self>) {
        let attached = !matches!(self.state.log_attachment, ReportLogAttachment::Off);
        let log_game_id = parse_game_id(self.game_id.read(cx).value().as_ref()).log_game_id();
        let prepared_for = attachment_game_id(&self.state.log_attachment);
        if !self.state.open || !attached {
            self.reread_task = None;
            return;
        }
        let Some(target_game_id) = log_game_id else {
            self.reread_task = None;
            return;
        };
        if prepared_for == Some(target_game_id) {
            self.reread_task = None;
            return;
        }
        self.reread_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(LOG_REREAD_DELAY_MS))
                .await;
            let _ = this.update(cx, |this, cx| {
                if !this.state.open || matches!(this.state.log_attachment, ReportLogAttachment::Off)
                {
                    return;
                }
                let current = parse_game_id(this.game_id.read(cx).value().as_ref()).log_game_id();
                if current == Some(target_game_id)
                    && attachment_game_id(&this.state.log_attachment) != Some(target_game_id)
                {
                    this.dispatch(
                        ReportingCommand::AttachLog {
                            game_id: target_game_id,
                        },
                        cx,
                    );
                }
            });
        }));
    }

    fn dispatch(&self, command: ReportingCommand, cx: &App) {
        self.core.read(cx).dispatch(command);
    }

    fn close(&self, cx: &App) {
        if !matches!(self.state.status, ReportStatus::Submitting) {
            self.dispatch(ReportingCommand::Close, cx);
        }
    }

    fn submit(&self, cx: &App) {
        let Some(player_id) = self.state.player_id else {
            return;
        };
        let description = self.description.read(cx).value().to_string();
        let game_id_raw = self.game_id.read(cx).value().to_string();
        let incident_time = self.incident_time.read(cx).value().to_string();
        if !can_submit_report(
            &description,
            &game_id_raw,
            &incident_time,
            &self.state.status,
            &self.state.log_attachment,
        ) {
            return;
        }
        let attach_log = !matches!(self.state.log_attachment, ReportLogAttachment::Off);
        self.dispatch(
            ReportingCommand::Submit {
                player_id,
                login: self.state.login.clone(),
                description: description.trim().to_owned(),
                game_id: parse_game_id(&game_id_raw).as_option(),
                incident_time: incident_time.trim().to_owned(),
                attach_log,
            },
            cx,
        );
    }

    /// Whether the full modal dialog (not the minimized dock) is on screen.
    pub fn is_modal_open(&self) -> bool {
        self.state.open && self.state.player_id.is_some() && !self.minimized
    }

    /// Handle Escape at the shell level. Consumes the key whenever the full
    /// modal is open (closing it unless a submission is in flight).
    pub fn handle_escape(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.is_modal_open() {
            return false;
        }
        self.close(cx);
        true
    }

    /// Render the modal dialog or the minimized dock bar when a report is open.
    pub fn render_overlay(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self.state.open || self.state.player_id.is_none() {
            return None;
        }
        if self.minimized {
            return Some(self.render_dock(window, cx).into_any_element());
        }
        Some(self.render_modal(window, cx).into_any_element())
    }

    fn render_dock(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = tokens(cx).clone();
        let submitting = matches!(self.state.status, ReportStatus::Submitting);
        let title = t_args("reporting.minimized", &[("name", &self.state.login)]);
        let viewport_w = f32::from(window.viewport_size().width);
        let max_dock_w = (viewport_w - 32.0).clamp(240.0, 420.0);

        div()
            .absolute()
            .left_0()
            .right_0()
            .bottom(px(46.))
            .flex()
            .justify_center()
            .child(
                div()
                    .id("report-dock")
                    .role(Role::Complementary)
                    .aria_label(title.clone())
                    .max_w(px(max_dock_w))
                    .flex()
                    .items_center()
                    .gap(colors.space(2))
                    .pl(colors.space(3))
                    .pr(colors.space(2))
                    .py(colors.space(2))
                    .bg(colors.surface)
                    .border_1()
                    .border_color(colors.border_strong)
                    .rounded(colors.radius("sm"))
                    .shadow(colors.popover_shadow())
                    .text_size(colors.font_size)
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(colors.text)
                            .child(title),
                    )
                    .child(
                        crate::controls::button("report-dock-resume")
                            .primary()
                            .h(px(32.))
                            .label(t("reporting.resume"))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.minimized = false;
                                this.description.focus_handle(cx).focus(window, cx);
                                cx.notify();
                            })),
                    )
                    .child(
                        crate::controls::button("report-dock-discard")
                            .ghost()
                            .small()
                            .size(px(28.))
                            .icon(icon("close").size(px(14.)).text_color(colors.muted))
                            .accessibility_label(t("reporting.discard"))
                            .tooltip(t("reporting.discard"))
                            .disabled(submitting)
                            .on_click(cx.listener(|this, _, _, cx| this.close(cx))),
                    ),
            )
    }

    fn render_modal(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = tokens(cx).clone();
        let submitting = matches!(self.state.status, ReportStatus::Submitting);
        let submitted = matches!(self.state.status, ReportStatus::Submitted);
        let description = self.description.read(cx).value().to_string();
        let game_id_raw = self.game_id.read(cx).value().to_string();
        let incident_time = self.incident_time.read(cx).value().to_string();
        let can_submit = can_submit_report(
            &description,
            &game_id_raw,
            &incident_time,
            &self.state.status,
            &self.state.log_attachment,
        );

        let title = t_args("reporting.reportPlayer", &[("name", &self.state.login)]);
        let viewport = window.viewport_size();
        let panel_w = (f32::from(viewport.width) * 0.90).clamp(320.0, 620.0);
        let panel_max_h = (f32::from(viewport.height) * 0.85).max(320.0);
        let has_primary = self.view == ReportTab::New && !submitted;

        let window_controls = div()
            .absolute()
            .top(colors.space(2))
            .right(colors.space(2))
            .flex()
            .items_center()
            .gap(px(2.))
            .child(
                crate::controls::button("report-minimize")
                    .ghost()
                    .small()
                    .size(px(28.))
                    .icon(icon("minus").size(px(16.)).text_color(colors.muted))
                    .accessibility_label(t("reporting.minimize"))
                    .tooltip(t("reporting.minimizeHint"))
                    .disabled(submitting)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.minimized = true;
                        cx.notify();
                    })),
            )
            .child(
                crate::controls::button("report-close")
                    .ghost()
                    .small()
                    .size(px(28.))
                    .icon(icon("close").size(px(16.)).text_color(colors.muted))
                    .accessibility_label(t("common.close"))
                    .disabled(submitting)
                    .on_click(cx.listener(|this, _, _, cx| this.close(cx))),
            );

        let header = div()
            .flex_none()
            .flex()
            .flex_col()
            .pr(px(56.))
            .child(
                div()
                    .text_size(px(11.))
                    .font_weight(FontWeight::BOLD)
                    .text_color(colors.muted)
                    .child(t("reporting.title").to_uppercase()),
            )
            .child(
                div()
                    .id("report-modal-heading")
                    .role(Role::Heading)
                    .aria_level(2)
                    .mt(colors.space(1))
                    .mb(colors.space(2))
                    .text_size(px(20.))
                    .font_weight(FontWeight::BOLD)
                    .text_color(colors.text)
                    .child(title.clone()),
            )
            .child(
                div()
                    .mb(colors.space(4))
                    .line_height(relative(1.5))
                    .text_color(colors.muted)
                    .child(t("reporting.intro")),
            );

        let tabs = self.render_tabs(&colors, cx);
        let narrow = window.viewport_size().width <= px(620.);
        let body: AnyElement = match self.view {
            ReportTab::History => self.render_history(&colors, cx).into_any_element(),
            ReportTab::New if submitted => self.render_submitted(&colors).into_any_element(),
            ReportTab::New => self
                .render_form(
                    &colors,
                    &description,
                    &game_id_raw,
                    &incident_time,
                    submitting,
                    narrow,
                    cx,
                )
                .into_any_element(),
        };

        let cancel_btn = crate::controls::button("report-cancel")
            .ghost()
            .h(px(32.))
            .border_1()
            .border_color(if has_primary {
                colors.border_strong
            } else {
                colors.border
            })
            .rounded(colors.radius("md"))
            .label(t(if submitted {
                "common.close"
            } else {
                "common.cancel"
            }))
            .disabled(submitting)
            .on_click(cx.listener(|this, _, _, cx| this.close(cx)));

        let footer = div()
            .flex_none()
            .flex()
            .items_center()
            .justify_end()
            .gap(colors.space(2))
            .mt(colors.space(4))
            .pt(colors.space(3))
            .border_t_1()
            .border_color(colors.border)
            .child(
                div()
                    .when(has_primary, |wrap| {
                        wrap.bg(colors.surface_raised).rounded(colors.radius("md"))
                    })
                    .child(cancel_btn),
            )
            .when(has_primary, |foot| {
                foot.child(
                    crate::controls::button("report-submit")
                        .primary()
                        .h(px(32.))
                        .label(t(if submitting {
                            "reporting.submitting"
                        } else {
                            "reporting.submit"
                        }))
                        .disabled(!can_submit)
                        .on_click(cx.listener(|this, _, _, cx| this.submit(cx))),
                )
            });

        let panel = div()
            .id("report-player-modal")
            .role(Role::Dialog)
            .aria_label(title)
            .relative()
            .w(px(panel_w))
            .max_h(px(panel_max_h))
            .flex()
            .flex_col()
            .p(px(24.))
            .bg(colors.surface)
            .border_1()
            .border_color(colors.border)
            .rounded(colors.radius("xl"))
            .shadow(colors.popover_shadow())
            .text_size(colors.font_size)
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(window_controls)
            .child(header)
            .child(tabs)
            .child(
                div()
                    .id("report-modal-panel")
                    .role(Role::TabPanel)
                    .aria_label(t(match self.view {
                        ReportTab::New => "reporting.tab.new",
                        ReportTab::History => "reporting.tab.history",
                    }))
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .child(body),
            )
            .child(footer);

        div()
            .id("report-modal-backdrop")
            .absolute()
            .inset_0()
            .bg(colors.color("picture-backdrop").opacity(0.68))
            .flex()
            .items_center()
            .justify_center()
            .p(colors.space(4))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| this.close(cx)),
            )
            .child(panel)
    }

    fn render_tabs(&self, colors: &Tokens, cx: &mut Context<Self>) -> impl IntoElement {
        let items = [
            (ReportTab::New, t("reporting.tab.new"), None),
            (
                ReportTab::History,
                t("reporting.tab.history"),
                Some(self.state.history.len()),
            ),
        ];
        div()
            .id("report-tabs")
            .role(Role::TabList)
            .aria_label(t("reporting.reportingViews"))
            .flex_none()
            .flex()
            .items_center()
            .gap(colors.space(1))
            .mb(colors.space(4))
            .border_b_1()
            .border_color(colors.border)
            .children(
                items
                    .into_iter()
                    .enumerate()
                    .map(|(index, (tab, label, count))| {
                        let active = self.view == tab;
                        let mut focus = self.tab_focus[index].clone();
                        focus = focus.tab_stop(active);
                        let next_focus = self.tab_focus.clone();
                        let aria = match count {
                            Some(n) => format!("{label} ({n})"),
                            None => label.clone(),
                        };
                        div()
                            .id(("report-tab", index))
                            .role(Role::Tab)
                            .aria_label(aria)
                            .aria_selected(active)
                            .track_focus(&focus)
                            .flex()
                            .items_center()
                            .gap(colors.space(2))
                            .px(px(10.))
                            .py(px(8.))
                            .mb(px(-1.))
                            .border_b_2()
                            .border_color(if active {
                                colors.text
                            } else {
                                colors.text.opacity(0.)
                            })
                            .text_color(if active { colors.text } else { colors.muted })
                            .hover(|s| s.text_color(colors.text))
                            .focus_visible(|s| {
                                s.bg(colors.surface_hover).border_color(colors.accent)
                            })
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.view = tab;
                                cx.notify();
                            }))
                            .on_key_down(cx.listener(
                                move |this, event: &KeyDownEvent, window, cx| {
                                    let Some(target) =
                                        crate::tab_keys::tab_key_target(event, index, 2)
                                    else {
                                        return;
                                    };
                                    this.view = if target == 0 {
                                        ReportTab::New
                                    } else {
                                        ReportTab::History
                                    };
                                    next_focus[target].focus(window, cx);
                                    cx.notify();
                                    cx.stop_propagation();
                                },
                            ))
                            .child(label)
                            .when_some(count, |el, n| {
                                el.child(div().text_color(colors.subtle).child(n.to_string()))
                            })
                    }),
            )
    }

    fn render_submitted(&self, colors: &Tokens) -> impl IntoElement {
        div()
            .id("report-success")
            .role(Role::Status)
            .aria_label(t("reporting.submitted"))
            .flex()
            .flex_col()
            .gap(colors.space(1))
            .p(colors.space(4))
            .bg(colors.surface_raised)
            .border_1()
            .border_color(colors.border_strong)
            .rounded(colors.radius("md"))
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(colors.color("ok-text"))
                    .child(t("reporting.submitted")),
            )
            .child(
                div()
                    .text_color(colors.muted)
                    .child(t("reporting.submittedHint")),
            )
    }

    #[allow(clippy::too_many_arguments)]
    fn render_form(
        &self,
        colors: &Tokens,
        description: &str,
        game_id_raw: &str,
        incident_time: &str,
        submitting: bool,
        narrow: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let char_count = description.chars().count();
        let validation = validate_report(description, game_id_raw, incident_time).map(t);
        let failure = match &self.state.status {
            ReportStatus::Failed { reason } => Some(reason.clone()),
            _ => None,
        };
        let error_text = failure
            .as_deref()
            .map(|reason| format!("{}: {}", t("reporting.submitFailed"), plain_error(reason)))
            .or(validation);

        let attachment = &self.state.log_attachment;
        let attached = !matches!(attachment, ReportLogAttachment::Off);
        let log_game_id = parse_game_id(game_id_raw).log_game_id().flatten();

        let game_time_badge = if game_id_raw.trim().is_empty() {
            t("reporting.optional")
        } else {
            t("reporting.required")
        };

        let mut form = div()
            .flex()
            .flex_col()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(colors.space(2))
                    .child(field_label(
                        t("reporting.whatHappened"),
                        t("reporting.required"),
                        colors,
                    ))
                    .child(
                        Textarea::new(&self.description)
                            .bg(colors.surface_raised)
                            .border_color(colors.border_strong)
                            .rounded(colors.radius("md"))
                            .disabled(submitting)
                            .aria_label(t("reporting.whatHappened")),
                    )
                    .child(
                        div()
                            .flex()
                            .justify_end()
                            .text_size(px(12.))
                            .text_color(colors.subtle)
                            .child(t_args(
                                "reporting.characterCount",
                                &[
                                    ("count", &char_count.to_string()),
                                    ("max", &format_number(MAX_REPORT_TEXT_CHARS as i64)),
                                ],
                            )),
                    ),
            )
            .child(
                div()
                    .flex()
                    .when(narrow, |row| row.flex_col())
                    .when(!narrow, |row| row.flex_wrap())
                    .gap(colors.space(3))
                    .mt(colors.space(3))
                    .child(
                        div()
                            .when(!narrow, |col| col.flex_1().min_w(px(200.)))
                            .flex()
                            .flex_col()
                            .gap(colors.space(2))
                            .child(field_label(
                                t("reporting.gameId"),
                                t("reporting.optional"),
                                colors,
                            ))
                            .child(
                                Input::new(&self.game_id)
                                    .min_h(px(42.))
                                    .text_size(colors.font_size)
                                    .bg(colors.surface_raised)
                                    .border_color(colors.border_strong)
                                    .rounded(colors.radius("md"))
                                    .disabled(submitting)
                                    .aria_label(t("reporting.gameId")),
                            ),
                    )
                    .child(
                        div()
                            .when(!narrow, |col| col.flex_1().min_w(px(200.)))
                            .flex()
                            .flex_col()
                            .gap(colors.space(2))
                            .child(field_label(
                                t("reporting.gameTime"),
                                game_time_badge,
                                colors,
                            ))
                            .child(
                                Input::new(&self.incident_time)
                                    .min_h(px(42.))
                                    .text_size(colors.font_size)
                                    .bg(colors.surface_raised)
                                    .border_color(colors.border_strong)
                                    .rounded(colors.radius("md"))
                                    .disabled(submitting)
                                    .aria_label(t("reporting.gameTime")),
                            ),
                    ),
            )
            .child(self.render_log_attachment(colors, attached, log_game_id, submitting, cx));

        if let Some(error) = error_text {
            form = form.child(
                div()
                    .id("report-error")
                    .role(Role::Alert)
                    .aria_label(error.clone())
                    .mt(colors.space(3))
                    .text_color(colors.color("error-text"))
                    .child(error),
            );
        }

        form
    }

    fn render_log_attachment(
        &self,
        colors: &Tokens,
        attached: bool,
        log_game_id: Option<i32>,
        submitting: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let mut section = div()
            .flex()
            .flex_col()
            .gap(colors.space(2))
            .mt(colors.space(4))
            .pt(colors.space(3))
            .border_t_1()
            .border_color(colors.border)
            .child(
                div()
                    .min_h(px(32.))
                    .flex()
                    .items_center()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_size(colors.font_size)
                    .child(
                        Checkbox::new("report-attach-log")
                            .text_label(cx, t("reporting.attachLog"))
                            .checked(attached)
                            .disabled(submitting)
                            .on_click(cx.listener(move |this, checked: &bool, _, cx| {
                                this.excerpt_shown = false;
                                if *checked {
                                    this.dispatch(
                                        ReportingCommand::AttachLog {
                                            game_id: log_game_id,
                                        },
                                        cx,
                                    );
                                } else {
                                    this.dispatch(ReportingCommand::DetachLog, cx);
                                }
                                cx.notify();
                            })),
                    ),
            )
            .child(
                div()
                    .line_height(relative(1.5))
                    .text_color(colors.muted)
                    .child(t("reporting.attachLogHint")),
            );

        match &self.state.log_attachment {
            ReportLogAttachment::Off => {}
            ReportLogAttachment::Preparing { .. } => {
                section = section.child(status_notice(
                    "report-attach-preparing",
                    NoticeTone::Busy,
                    t("reporting.attachLogPreparing"),
                    None,
                    colors,
                ));
            }
            ReportLogAttachment::Unavailable { .. } => {
                section = section
                    .child(status_notice(
                        "report-attach-none",
                        NoticeTone::Info,
                        t("reporting.attachLogNone"),
                        None,
                        colors,
                    ))
                    .child(
                        div()
                            .line_height(relative(1.5))
                            .text_color(colors.muted)
                            .child(t("reporting.attachLogUntick")),
                    );
            }
            ReportLogAttachment::Failed { reason, .. } => {
                let message = format!(
                    "{}: {}",
                    t("reporting.attachLogFailed"),
                    plain_error(reason)
                );
                let retry = crate::controls::button("report-attach-retry")
                    .small()
                    .label(t("common.retry"))
                    .tooltip(reason.clone())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.dispatch(
                            ReportingCommand::AttachLog {
                                game_id: log_game_id,
                            },
                            cx,
                        );
                    }));
                section = section
                    .child(status_notice(
                        "report-attach-failed",
                        NoticeTone::Error,
                        message,
                        Some(retry),
                        colors,
                    ))
                    .child(
                        div()
                            .line_height(relative(1.5))
                            .text_color(colors.muted)
                            .child(t("reporting.attachLogUntick")),
                    );
            }
            ReportLogAttachment::Ready { excerpt } => {
                section = section.child(self.render_excerpt_preview(excerpt, colors, cx));
            }
        }

        section
    }

    fn render_excerpt_preview(
        &self,
        excerpt: &ReportLogExcerpt,
        colors: &Tokens,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let (source, other_game) = excerpt_source_info(excerpt);
        let chars = excerpt.block.chars().count() as i64;
        let stats = t_args(
            "reporting.attachLogStats",
            &[
                ("chars", &format_number(chars)),
                ("kept", &format_number(i64::from(excerpt.kept_lines))),
                ("total", &format_number(i64::from(excerpt.total_lines))),
                ("redacted", &format_number(i64::from(excerpt.redactions))),
            ],
        );
        let shown = self.excerpt_shown;
        let toggle = crate::controls::button("report-excerpt-toggle")
            .small()
            .label(t(if shown {
                "reporting.attachLogHide"
            } else {
                "reporting.attachLogShow"
            }))
            .on_click(cx.listener(|this, _, _, cx| {
                this.excerpt_shown = !this.excerpt_shown;
                cx.notify();
            }));

        div()
            .flex()
            .flex_col()
            .gap(colors.space(2))
            .p(colors.space(3))
            .bg(colors.surface_raised)
            .border_1()
            .border_color(colors.border_strong)
            .rounded(colors.radius("md"))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(colors.space(3))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(2.))
                            .child(
                                div()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(colors.text)
                                    .child(source),
                            )
                            .child(
                                div()
                                    .text_size(px(12.))
                                    .text_color(colors.subtle)
                                    .child(stats),
                            ),
                    )
                    .child(toggle),
            )
            .when(other_game, |el| {
                let id = excerpt
                    .requested_game_id
                    .map(|id| id.to_string())
                    .unwrap_or_default();
                el.child(
                    div()
                        .text_color(colors.color("warn-text"))
                        .child(t_args("reporting.attachLogOtherGame", &[("id", &id)])),
                )
            })
            .when(shown, |el| {
                el.child(render_excerpt_box(
                    "report-attach-excerpt",
                    &excerpt.block,
                    Some(t("reporting.attachLogPreview")),
                    colors,
                ))
            })
    }

    fn render_history(&self, colors: &Tokens, cx: &mut Context<Self>) -> impl IntoElement {
        let mut container = div()
            .id("report-history")
            .flex()
            .flex_col()
            .min_h(px(120.))
            .gap(colors.space(2));

        match &self.state.history_status {
            ReportHistoryStatus::Loading => {
                container = container.child(
                    div()
                        .id("report-history-loading")
                        .role(Role::Status)
                        .aria_label(t("reporting.historyLoading"))
                        .flex_1()
                        .min_h(px(120.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_color(colors.muted)
                        .child(t("reporting.historyLoading")),
                );
            }
            ReportHistoryStatus::Failed { reason } => {
                let message = format!("{}: {}", t("reporting.historyFailed"), plain_error(reason));
                let retry = crate::controls::button("report-history-retry")
                    .small()
                    .label(t("common.retry"))
                    .tooltip(reason.clone())
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.dispatch(ReportingCommand::LoadHistory, cx);
                    }));
                container = container.child(status_notice(
                    "report-history-failed",
                    NoticeTone::Error,
                    message,
                    Some(retry),
                    colors,
                ));
            }
            ReportHistoryStatus::Ready if self.state.history.is_empty() => {
                container = container.child(
                    div()
                        .flex_1()
                        .min_h(px(120.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_color(colors.muted)
                        .child(t("reporting.historyEmpty")),
                );
            }
            _ => {}
        }

        for item in &self.state.history {
            container = container.child(self.render_history_card(item, colors, cx));
        }
        container
    }

    fn render_history_card(
        &self,
        item: &ModerationReportSummary,
        colors: &Tokens,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let offenders = if item.offenders.is_empty() {
            t("common.unknown")
        } else {
            item.offenders.join(", ")
        };
        let game = match item.game_id {
            Some(id) => format!("#{id}"),
            None => t("reporting.notGameRelated"),
        };
        let moderator = if item.moderator.trim().is_empty() {
            t("reporting.unassigned")
        } else {
            item.moderator.clone()
        };
        let created = datetime::short_date_time_of(&item.create_time, &item.create_time);
        let status = format_status_label(&item.status);
        let report_id = item.id;
        let log_shown = self.expanded_history_logs.contains(&report_id);

        div()
            .id(("report-history-card", report_id as usize))
            .flex()
            .flex_col()
            .gap(colors.space(3))
            .p(colors.space(3))
            .bg(colors.surface)
            .border_1()
            .border_color(colors.border)
            .rounded(colors.radius("md"))
            .child(
                div()
                    .flex()
                    .items_start()
                    .justify_between()
                    .gap(colors.space(3))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(2.))
                            .child(
                                div()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(colors.text)
                                    .child(t_args(
                                        "reporting.historyItem",
                                        &[("id", &report_id.to_string())],
                                    )),
                            )
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(colors.subtle)
                                    .child(created),
                            ),
                    )
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(colors.muted)
                            .child(status),
                    ),
            )
            .child(
                div()
                    .flex()
                    .gap(colors.space(2))
                    .child(history_meta(t("reporting.offender"), offenders, colors))
                    .child(history_meta(t("reporting.game"), game, colors))
                    .child(history_meta(t("reporting.moderator"), moderator, colors)),
            )
            .child(
                div()
                    .text_color(colors.text)
                    .child(item.description.clone()),
            )
            .when_some(item.attached_log.as_ref(), |card, log| {
                card.child(
                    div()
                        .flex()
                        .flex_col()
                        .items_start()
                        .gap(colors.space(2))
                        .child(
                            crate::controls::button((
                                "report-history-log-toggle",
                                report_id as usize,
                            ))
                            .small()
                            .label(t(if log_shown {
                                "reporting.historyLogHide"
                            } else {
                                "reporting.historyLogShow"
                            }))
                            .on_click(cx.listener(
                                move |this, _, _, cx| {
                                    if !this.expanded_history_logs.remove(&report_id) {
                                        this.expanded_history_logs.insert(report_id);
                                    }
                                    cx.notify();
                                },
                            )),
                        )
                        .when(log_shown, |box_wrap| {
                            box_wrap.child(render_excerpt_box(
                                ("report-history-log", report_id as usize),
                                log,
                                None,
                                colors,
                            ))
                        }),
                )
            })
            .when(!item.moderator_notice.trim().is_empty(), |card| {
                card.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(3.))
                        .pt(colors.space(2))
                        .border_t_1()
                        .border_color(colors.border)
                        .child(
                            div()
                                .text_size(px(11.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(colors.muted)
                                .child(t("reporting.moderatorNotice")),
                        )
                        .child(
                            div()
                                .text_color(colors.text)
                                .child(item.moderator_notice.clone()),
                        ),
                )
            })
    }
}

fn field_label(label: String, tag: String, colors: &Tokens) -> impl IntoElement {
    div()
        .flex()
        .items_baseline()
        .gap(px(5.))
        .child(
            div()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(colors.text)
                .child(label),
        )
        .child(
            div()
                .text_size(px(11.))
                .font_weight(FontWeight::MEDIUM)
                .text_color(colors.subtle)
                .child(tag.to_uppercase()),
        )
}

fn history_meta(label: String, value: String, colors: &Tokens) -> impl IntoElement {
    div()
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .gap(px(2.))
        .child(
            div()
                .text_size(px(11.))
                .text_color(colors.subtle)
                .child(label.to_uppercase()),
        )
        .child(div().truncate().text_color(colors.text).child(value))
}

#[derive(Clone, Copy)]
enum NoticeTone {
    Busy,
    Info,
    Error,
}

fn status_notice(
    id: &'static str,
    tone: NoticeTone,
    text: String,
    action: Option<Button>,
    colors: &Tokens,
) -> impl IntoElement {
    let (bg, border, fg, icon_name, icon_color, role) = match tone {
        NoticeTone::Busy => (
            colors.surface,
            colors.border,
            colors.muted,
            "refresh",
            colors.muted,
            Role::Status,
        ),
        NoticeTone::Info => (
            colors.surface,
            colors.border,
            colors.muted,
            "info",
            colors.muted,
            Role::Status,
        ),
        NoticeTone::Error => (
            colors.surface.blend(colors.error.opacity(0.08)),
            colors.border.blend(colors.error.opacity(0.40)),
            colors.text,
            "alert",
            colors.color("error-text"),
            Role::Alert,
        ),
    };
    div()
        .id(id)
        .role(role)
        .aria_label(text.clone())
        .flex()
        .flex_wrap()
        .items_center()
        .gap_x(colors.space(3))
        .gap_y(colors.space(2))
        .min_h(px(40.))
        .pl(colors.space(3))
        .pr(colors.space(2))
        .py(colors.space(2))
        .bg(bg)
        .border_1()
        .border_color(border)
        .rounded(colors.radius("md"))
        .text_size(px(13.))
        .child(
            icon(icon_name)
                .size(px(15.))
                .flex_none()
                .text_color(icon_color),
        )
        .child(div().flex_1().min_w_0().text_color(fg).child(text))
        .when_some(action, |el, btn| {
            el.child(
                div()
                    .flex_none()
                    .ml_auto()
                    .child(btn.h(px(28.)).px(px(10.)).text_size(px(12.))),
            )
        })
}

fn render_excerpt_box(
    id: impl Into<ElementId>,
    text: &str,
    aria_label: Option<String>,
    colors: &Tokens,
) -> impl IntoElement {
    let mut box_el = div()
        .id(id)
        .w_full()
        .max_h(px(240.))
        .overflow_y_scroll()
        .px(colors.space(3))
        .py(colors.space(2))
        .bg(colors.surface)
        .border_1()
        .border_color(colors.border)
        .rounded(colors.radius("sm"))
        .font_family(colors.mono_font_family.clone())
        .text_size(px(12.))
        .text_color(colors.text);
    if let Some(label) = aria_label {
        box_el = box_el.aria_label(label);
    }
    box_el.child(text.to_owned())
}

#[cfg(test)]
mod tests {
    use std::prelude::rust_2021::test;

    use faf_domain::state::{ReportLogAttachment, ReportLogExcerpt, ReportStatus};

    use super::{
        attachment_game_id, can_submit_report, excerpt_source_info, parse_game_id,
        set_pending_game_id, take_report_game_id, validate_report, ParsedGameId,
        MAX_REPORT_TEXT_CHARS,
    };

    fn sample_excerpt(requested: Option<i32>, actual: Option<i32>) -> ReportLogExcerpt {
        ReportLogExcerpt {
            requested_game_id: requested,
            log_game_id: actual,
            file_name: "game-4242.log".into(),
            block: "===== GAME LOG EXCERPT =====\nline\n===== END =====".into(),
            total_lines: 100,
            kept_lines: 2,
            redactions: 1,
        }
    }

    #[test]
    fn report_intent_holds_positive_game_id_for_one_opening() {
        set_pending_game_id(Some(5198589));
        assert_eq!(take_report_game_id(), Some(5198589));
        assert_eq!(take_report_game_id(), None);

        set_pending_game_id(Some(0));
        assert_eq!(take_report_game_id(), None);

        set_pending_game_id(Some(-5));
        assert_eq!(take_report_game_id(), None);
    }

    #[test]
    fn parses_game_id_field_values() {
        assert_eq!(parse_game_id(""), ParsedGameId::Empty);
        assert_eq!(parse_game_id("   "), ParsedGameId::Empty);
        assert_eq!(parse_game_id("4242"), ParsedGameId::Valid(4242));
        assert_eq!(parse_game_id("0"), ParsedGameId::Invalid);
        assert_eq!(parse_game_id("-10"), ParsedGameId::Invalid);
        assert_eq!(parse_game_id("12.5"), ParsedGameId::Invalid);
        assert_eq!(parse_game_id("abc"), ParsedGameId::Invalid);
    }

    #[test]
    fn validates_description_game_id_and_incident_time() {
        assert_eq!(validate_report("", "", ""), None);
        assert_eq!(
            validate_report("short", "", ""),
            Some("reporting.error.tooShort")
        );
        let too_long = "ä".repeat(MAX_REPORT_TEXT_CHARS + 1);
        assert_eq!(
            validate_report(&too_long, "", ""),
            Some("reporting.error.tooLong")
        );
        let at_limit = "ä".repeat(MAX_REPORT_TEXT_CHARS);
        assert_eq!(validate_report(&at_limit, "", ""), None);

        assert_eq!(
            validate_report("Valid incident description", "abc", ""),
            Some("reporting.error.gameId")
        );
        assert_eq!(
            validate_report("Valid incident description", "4242", ""),
            Some("reporting.error.gameTime")
        );
        assert_eq!(
            validate_report("Valid incident description", "4242", "18:30"),
            None
        );
    }

    #[test]
    fn submission_gate_follows_attachment_and_status() {
        let words = "He destroyed my base after we allied.";
        assert!(can_submit_report(
            words,
            "4242",
            "18:30",
            &ReportStatus::Idle,
            &ReportLogAttachment::Off,
        ));
        assert!(!can_submit_report(
            words,
            "4242",
            "18:30",
            &ReportStatus::Submitting,
            &ReportLogAttachment::Off,
        ));
        assert!(!can_submit_report(
            words,
            "4242",
            "18:30",
            &ReportStatus::Submitted,
            &ReportLogAttachment::Off,
        ));
        // Attached log must be ready and match the typed game ID.
        assert!(!can_submit_report(
            words,
            "4242",
            "18:30",
            &ReportStatus::Idle,
            &ReportLogAttachment::Preparing {
                game_id: Some(4242),
            },
        ));
        assert!(!can_submit_report(
            words,
            "4242",
            "18:30",
            &ReportStatus::Idle,
            &ReportLogAttachment::Ready {
                excerpt: sample_excerpt(None, Some(4242)),
            },
        ));
        assert!(can_submit_report(
            words,
            "4242",
            "18:30",
            &ReportStatus::Idle,
            &ReportLogAttachment::Ready {
                excerpt: sample_excerpt(Some(4242), Some(41)),
            },
        ));
    }

    #[test]
    fn attachment_game_id_tracks_every_variant() {
        assert_eq!(attachment_game_id(&ReportLogAttachment::Off), None);
        assert_eq!(
            attachment_game_id(&ReportLogAttachment::Preparing { game_id: Some(7) }),
            Some(Some(7))
        );
        assert_eq!(
            attachment_game_id(&ReportLogAttachment::Unavailable { game_id: None }),
            Some(None)
        );
        assert_eq!(
            attachment_game_id(&ReportLogAttachment::Ready {
                excerpt: sample_excerpt(Some(4242), Some(41)),
            }),
            Some(Some(4242))
        );
    }

    #[test]
    fn excerpt_source_detects_mismatched_game_log() {
        let _guard = crate::i18n::lock_language();
        crate::i18n::set_language("en");

        let (matching, other) = excerpt_source_info(&sample_excerpt(Some(4242), Some(4242)));
        assert_eq!(matching, "From your log of game #4242");
        assert!(!other);

        let (fallback, other) = excerpt_source_info(&sample_excerpt(Some(4242), Some(41)));
        assert_eq!(fallback, "From your most recent game log (game #41)");
        assert!(other);

        let (unknown, other) = excerpt_source_info(&sample_excerpt(None, None));
        assert_eq!(unknown, "From your most recent game log");
        assert!(!other);
    }

    /// Exercises the moderation report modal (open from chat/party with and
    /// without a game ID, form entry, log attach/detach, minimize/resume,
    /// offline submit, history tab, Escape close) and the join progress dialog
    /// (offline join through preparing/launched, hide without cancelling,
    /// reopen, cancel) inside a real desktop window.
    ///
    /// Run manually with
    /// `FAF_FAKE_AUTH=1 cargo test -j 1 -- --ignored live_report_and_join_progress`.
    #[test]
    #[ignore = "opens a desktop window to verify report modal and join progress offline"]
    fn live_report_and_join_progress() {
        use std::time::Duration;

        use faf_domain::state::settings::{AppearancePreferencesPatch, GamePreferencesPatch};
        use faf_domain::state::{
            AuthCommand, AuthStatus, JoinState, LobbyCommand, LobbyStatus, NavCommand,
            ReportHistoryStatus, ReportLogAttachment, ReportStatus, ReportingCommand,
            SettingsCommand, Tab, UiDensity,
        };
        use gpui_kit::*;

        use crate::core;
        use crate::theme::Tokens;
        use crate::views::play::join_progress;

        std::env::set_var("FAF_FAKE_AUTH", "1");

        gpui_kit::application()
            .with_assets(gpui_kit::assets::Assets)
            .run(|cx| {
                gpui_kit::init(cx);
                Tokens::load("forgeDark").install(cx);
                let (core, runtime) = core::start(cx);
                let bounds = Bounds::centered(None, size(px(1280.0), px(800.0)), cx);
                let (window_handle, shell) = gpui_kit::open_window(
                    WindowOptions {
                        window_bounds: Some(WindowBounds::Windowed(bounds)),
                        titlebar: Some(TitlebarOptions {
                            title: Some("FAForever Client (report dialog check)".into()),
                            ..Default::default()
                        }),
                        ..Default::default()
                    },
                    cx,
                    |window, cx| cx.new(|cx| crate::shell::Shell::new(core.clone(), window, cx)),
                )
                .expect("open verification window");

                cx.spawn(async move |cx| {
                    let _keep_runtime = runtime;

                    async fn wait_for(
                        cx: &mut AsyncApp,
                        mut predicate: impl FnMut(&mut App) -> bool,
                    ) -> bool {
                        for _ in 0..200 {
                            if cx.update(&mut predicate) {
                                return true;
                            }
                            cx.background_executor()
                                .timer(Duration::from_millis(25))
                                .await;
                        }
                        cx.update(&mut predicate)
                    }

                    // 1. Wait for startup and sign in offline.
                    assert!(
                        wait_for(cx, |cx| {
                            core.read(cx).read(|state| {
                                state.session.status
                                    == faf_domain::state::ConnectionStatus::Connected
                            })
                        })
                        .await,
                        "core startup did not complete"
                    );
                    cx.update(|cx| {
                        core.read(cx)
                            .dispatch(AuthCommand::Login { remember: true });
                    });
                    assert!(
                        wait_for(cx, |cx| {
                            core.read(cx).read(|state| {
                                state.auth.status == AuthStatus::LoggedIn
                                    && state.lobby.status == LobbyStatus::Connected
                                    && !state.lobby.games.is_empty()
                            })
                        })
                        .await,
                        "offline login and fake lobby did not connect"
                    );

                    // 2. Open Report modal as if from a chat player menu (no game ID).
                    cx.update(|cx| {
                        core.read(cx)
                            .dispatch(NavCommand::Select { tab: Tab::Chat });
                        super::open_report(&core, 2, "Stormlord".into(), None, cx);
                    });
                    assert!(
                        wait_for(cx, |cx| {
                            shell.read(cx).reporting.read(cx).is_modal_open()
                                && core.read(cx).read(|state| {
                                    state.reporting.history_status == ReportHistoryStatus::Ready
                                })
                        })
                        .await,
                        "report modal did not open with history ready"
                    );

                    // Verify empty Replay ID, fill form, attach/detach log, minimize & resume.
                    cx.update(|cx| {
                        let report_entity = shell.read(cx).reporting.clone();
                        window_handle
                            .update(cx, |_, window, cx| {
                                report_entity.update(cx, |modal, cx| {
                                    assert_eq!(modal.game_id.read(cx).value().as_ref(), "");
                                    modal.description.update(cx, |input, cx| {
                                        input.set_value(
                                            "Intentional team killing in custom lobby.",
                                            window,
                                            cx,
                                        );
                                    });
                                    modal.game_id.update(cx, |input, cx| {
                                        input.set_value("4242", window, cx);
                                    });
                                    modal.incident_time.update(cx, |input, cx| {
                                        input.set_value("18:30", window, cx);
                                    });
                                });
                            })
                            .expect("fill report inputs");
                        core.read(cx).dispatch(ReportingCommand::AttachLog {
                            game_id: Some(4242),
                        });
                    });
                    assert!(
                        wait_for(cx, |cx| {
                            core.read(cx).read(|state| {
                                !matches!(
                                    state.reporting.log_attachment,
                                    ReportLogAttachment::Off
                                        | ReportLogAttachment::Preparing { .. }
                                )
                            })
                        })
                        .await,
                        "log attachment did not settle"
                    );
                    cx.update(|cx| {
                        core.read(cx).dispatch(ReportingCommand::DetachLog);
                    });
                    assert!(
                        wait_for(cx, |cx| {
                            core.read(cx).read(|state| {
                                state.reporting.log_attachment == ReportLogAttachment::Off
                            })
                        })
                        .await,
                        "log detach did not settle"
                    );

                    // Minimize to dock and resume without losing typed text.
                    cx.update(|cx| {
                        let report_entity = shell.read(cx).reporting.clone();
                        report_entity.update(cx, |modal, cx| {
                            modal.minimized = true;
                            cx.notify();
                        });
                        assert!(!report_entity.read(cx).is_modal_open());
                        report_entity.update(cx, |modal, cx| {
                            modal.minimized = false;
                            cx.notify();
                        });
                        assert!(report_entity.read(cx).is_modal_open());
                        assert_eq!(
                            report_entity.read(cx).description.read(cx).value().as_ref(),
                            "Intentional team killing in custom lobby."
                        );
                        assert_eq!(
                            report_entity.read(cx).game_id.read(cx).value().as_ref(),
                            "4242"
                        );
                    });

                    // Submit against FakeReporting and verify Submitted state + History tab.
                    cx.update(|cx| {
                        let report_entity = shell.read(cx).reporting.clone();
                        report_entity.read(cx).submit(cx);
                    });
                    assert!(
                        wait_for(cx, |cx| {
                            core.read(cx)
                                .read(|state| state.reporting.status == ReportStatus::Submitted)
                        })
                        .await,
                        "offline report submit did not succeed"
                    );
                    cx.update(|cx| {
                        let report_entity = shell.read(cx).reporting.clone();
                        report_entity.update(cx, |modal, cx| {
                            modal.view = super::ReportTab::History;
                            cx.notify();
                        });
                        assert!(report_entity.update(cx, |modal, cx| modal.handle_escape(cx)));
                    });
                    assert!(
                        wait_for(cx, |cx| {
                            core.read(cx).read(|state| !state.reporting.open)
                        })
                        .await,
                        "escape did not close report modal"
                    );

                    // 3. Open Report modal with a game ID (as from a lineup / recent game)
                    //    and verify Replay ID is pre-filled once, then empty on a fresh open.
                    cx.update(|cx| {
                        super::open_report(&core, 3, "Zephyr".into(), Some(5198589), cx);
                    });
                    assert!(
                        wait_for(cx, |cx| {
                            let modal = shell.read(cx).reporting.read(cx);
                            modal.is_modal_open()
                                && modal.game_id.read(cx).value().as_ref() == "5198589"
                        })
                        .await,
                        "report modal did not pre-fill Replay ID"
                    );
                    cx.update(|cx| {
                        core.read(cx).dispatch(ReportingCommand::Close);
                    });
                    assert!(
                        wait_for(cx, |cx| {
                            core.read(cx).read(|state| !state.reporting.open)
                        })
                        .await,
                        "report modal did not close"
                    );

                    // 4. Exercise JoinProgressDialog through an offline join on FakeLobby.
                    // The settings below go through the real core, which saves
                    // them to the player's settings file, so the previous values
                    // are put back before the test ends.
                    let previous = cx.update(|cx| {
                        core.read(cx).read(|state| {
                            (
                                state.settings.game.show_join_progress,
                                state.settings.appearance.density,
                            )
                        })
                    });
                    let game_id = cx.update(|cx| {
                        core.read(cx)
                            .dispatch(NavCommand::Select { tab: Tab::Play });
                        core.read(cx).dispatch(SettingsCommand::PatchGame {
                            patch: Box::new(GamePreferencesPatch {
                                show_join_progress: Some(true),
                                ..Default::default()
                            }),
                        });
                        let id = core
                            .read(cx)
                            .read(|state| state.lobby.games.first().map(|g| g.id))
                            .expect("fake lobby has games");
                        join_progress::remember_join_request(id);
                        core.read(cx).dispatch(LobbyCommand::Join {
                            id,
                            password: None,
                            replace_mods: false,
                        });
                        id
                    });
                    assert_eq!(join_progress::last_join_request_id(), Some(game_id));

                    // Dialog appears while joining/preparing and stays visible on Launched.
                    assert!(
                        wait_for(cx, |cx| {
                            shell.read(cx).join_progress.read(cx).is_visible()
                                && core.read(cx).read(|state| {
                                    matches!(
                                        state.lobby.join,
                                        JoinState::Preparing { .. }
                                            | JoinState::Joining { .. }
                                            | JoinState::Launched { .. }
                                    )
                                })
                        })
                        .await,
                        "join progress dialog did not appear for offline join"
                    );

                    // Test Compact density render while visible, then restore Comfortable.
                    for density in [UiDensity::Compact, UiDensity::Comfortable] {
                        cx.update(|cx| {
                            core.read(cx).dispatch(SettingsCommand::PatchAppearance {
                                patch: AppearancePreferencesPatch {
                                    density: Some(density),
                                    ..Default::default()
                                },
                            });
                        });
                        cx.background_executor()
                            .timer(Duration::from_millis(80))
                            .await;
                    }

                    // Dismiss with Escape without cancelling the join, then reopen it.
                    let join_before_cancel = cx.update(|cx| {
                        let dialog = shell.read(cx).join_progress.clone();
                        assert!(dialog.update(cx, |d, cx| d.handle_escape(cx)));
                        assert!(!dialog.read(cx).is_visible());
                        let state_now = core.read(cx).read(|state| state.lobby.join.clone());
                        assert!(!matches!(state_now, JoinState::Idle));
                        dialog.update(cx, |d, cx| d.show_again(cx));
                        assert!(dialog.read(cx).is_visible());
                        core.read(cx).dispatch(LobbyCommand::CancelJoin);
                        state_now
                    });
                    let closed = wait_for(cx, |cx| {
                        !shell.read(cx).join_progress.read(cx).is_visible()
                            && core.read(cx).read(|state| {
                                matches!(
                                    state.lobby.join,
                                    JoinState::Idle
                                        | JoinState::InGame
                                        | JoinState::LaunchFailed { .. }
                                )
                            })
                    })
                    .await;
                    let (visible_after, join_after) = cx.update(|cx| {
                        (
                            shell.read(cx).join_progress.read(cx).is_visible(),
                            core.read(cx).read(|state| state.lobby.join.clone()),
                        )
                    });
                    assert!(
                        closed,
                        "cancel join did not close join progress dialog (before={join_before_cancel:?}, visible_after={visible_after}, after={join_after:?})"
                    );
                    eprintln!(
                        "report dialog live check ok: join_before_cancel={join_before_cancel:?}, join_after={join_after:?}"
                    );

                    let (show_join_progress, density) = previous;
                    cx.update(|cx| {
                        core.read(cx).dispatch(SettingsCommand::PatchGame {
                            patch: Box::new(GamePreferencesPatch {
                                show_join_progress: Some(show_join_progress),
                                ..Default::default()
                            }),
                        });
                        core.read(cx).dispatch(SettingsCommand::PatchAppearance {
                            patch: AppearancePreferencesPatch {
                                density: Some(density),
                                ..Default::default()
                            },
                        });
                    });
                    // Give the settings writer time to save before quitting.
                    cx.background_executor()
                        .timer(std::time::Duration::from_millis(800))
                        .await;
                    cx.update(|cx| cx.quit());
                })
                .detach();
            });
    }
}
