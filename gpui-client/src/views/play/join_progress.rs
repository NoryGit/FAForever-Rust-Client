//! Window-level join preparation and launch progress dialog, ported from
//! `ui/src/features/lobby/join/JoinPreparationDialog.tsx`, `joinProgress.ts`,
//! and `ui/src/shared/components/LaunchProgress.tsx`.
//!
//! Narrates `JoinState::Preparing`, `JoinState::Joining`, and
//! `JoinState::Launched` until the game window is on screen (`JoinState::InGame`)
//! or the join ends. Dismissible without stopping the join, and names the ICE
//! adapter when it is not the usual Java one or disagrees with the host.

use gpui_kit::component::scroll::ScrollableElement;
use std::sync::Mutex;
use std::time::Duration;

use faf_domain::state::lobby::{
    title_marks_exp_java_adapter, title_marks_go_adapter, EXP_JAVA_ADAPTER_TITLE_TAG,
    GO_ADAPTER_TITLE_TAG,
};
use faf_domain::state::settings::GamePreferencesPatch;
use faf_domain::state::{
    Game, GameLaunch, IceAdapter, JoinState, LobbyCommand, MatchmakingState, PreparationPhase,
    SettingsCommand,
};
use gpui_kit::component::button::ButtonVariants;
use gpui_kit::component::Sizable;
use gpui_kit::prelude::*;
use gpui_kit::*;

use crate::core::{Core, Slice, StateChanged};
use crate::i18n::{t, t_args};
use crate::theme::{icon, tokens, Tokens};

use super::maps::{MapIndex, PreviewCache};

/// Global weak handle to the shell's [`JoinProgressDialog`] so Play's status
/// strip can bring a hidden progress dialog back on screen.
struct JoinProgressGlobal {
    dialog: WeakEntity<JoinProgressDialog>,
}

impl Global for JoinProgressGlobal {}

/// The game ID the last custom join command was sent for, so the dialog's head
/// can name the lobby before a launch order arrives (`lastJoinRequestId` in
/// `ui/src/shared/joinGame.ts`).
static LAST_JOIN_REQUEST_ID: Mutex<Option<i32>> = Mutex::new(None);

/// Remember the game ID of an outgoing join request.
pub fn remember_join_request(id: i32) {
    *LAST_JOIN_REQUEST_ID
        .lock()
        .unwrap_or_else(|e| e.into_inner()) = Some(id);
}

/// The game ID of the most recent join request, if any.
pub fn last_join_request_id() -> Option<i32> {
    *LAST_JOIN_REQUEST_ID
        .lock()
        .unwrap_or_else(|e| e.into_inner())
}

/// Unhide the shell's join progress dialog when a join is still active.
pub(crate) fn show_dialog(cx: &mut App) {
    let weak = cx
        .try_global::<JoinProgressGlobal>()
        .map(|global| global.dialog.clone());
    if let Some(weak) = weak {
        let _ = weak.update(cx, |dialog, cx| dialog.show_again(cx));
    }
}

/// What the join progress dialog is currently narrating.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum JoinStep {
    /// Patching, checksumming, downloading, or staging a map.
    Preparing {
        phase: PreparationPhase,
        detail: String,
        progress: Option<u8>,
    },
    /// Files are ready and the join request is awaiting the server's launch order.
    Seating,
    /// The launch order is in and Forged Alliance is opening its window.
    Starting { name: String },
}

/// Map a [`JoinState`] to what the dialog shows, or `None` when nothing should
/// be shown (`Idle`, `InGame`, failures, mod-replacement prompt).
pub fn join_progress_of(join: &JoinState) -> Option<JoinStep> {
    match join {
        JoinState::Preparing {
            phase,
            detail,
            progress,
        } => Some(JoinStep::Preparing {
            phase: *phase,
            detail: detail.clone(),
            progress: progress.map(|pct| pct.min(100)),
        }),
        JoinState::Launched { launch } => Some(JoinStep::Starting {
            name: launch.name.clone(),
        }),
        JoinState::Joining { prepared: true, .. } => Some(JoinStep::Seating),
        JoinState::Joining {
            prepared: false, ..
        } => Some(JoinStep::Preparing {
            phase: PreparationPhase::Asking,
            detail: String::new(),
            progress: None,
        }),
        JoinState::Idle
        | JoinState::InGame
        | JoinState::Failed { .. }
        | JoinState::LaunchFailed { .. }
        | JoinState::NeedsModReplacement { .. } => None,
    }
}

/// Next line to append to the step log, dropping empty lines and immediate
/// repeats of the last recorded step.
pub fn next_step(steps: &[String], line: &str) -> Option<String> {
    if line.is_empty() || steps.last().map(String::as_str) == Some(line) {
        return None;
    }
    Some(line.to_owned())
}

/// Why a launching game gets a line explaining its ICE adapter.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AdapterNote {
    HostOnGo,
    GoAgainstHost,
    JavaAgainstHost,
    HostOnExpJava,
    ExpJavaAgainstHost,
    JavaAgainstExpJavaHost,
}

impl AdapterNote {
    pub fn is_info(self) -> bool {
        matches!(self, Self::HostOnGo | Self::HostOnExpJava)
    }

    pub fn i18n_key(self) -> &'static str {
        match self {
            Self::HostOnGo => "lobby.joinProgress.adapter.hostOnGo",
            Self::GoAgainstHost => "lobby.joinProgress.adapter.goAgainstHost",
            Self::JavaAgainstHost => "lobby.joinProgress.adapter.javaAgainstHost",
            Self::HostOnExpJava => "lobby.joinProgress.adapter.hostOnExpJava",
            Self::ExpJavaAgainstHost => "lobby.joinProgress.adapter.expJavaAgainstHost",
            Self::JavaAgainstExpJavaHost => "lobby.joinProgress.adapter.javaAgainstExpJavaHost",
        }
    }
}

/// Decide the adapter notice for a launch title and joining setting, using the
/// domain's `IceAdapter::for_game` and title-tag helpers directly.
pub fn adapter_note_of(adapter: IceAdapter, title: &str) -> Option<AdapterNote> {
    let go_mark = title_marks_go_adapter(title);
    let exp_mark = !go_mark && title_marks_exp_java_adapter(title);
    match adapter.for_game(title) {
        IceAdapter::Go => Some(if go_mark {
            AdapterNote::HostOnGo
        } else {
            AdapterNote::GoAgainstHost
        }),
        IceAdapter::ExpJava => Some(if exp_mark {
            AdapterNote::HostOnExpJava
        } else {
            AdapterNote::ExpJavaAgainstHost
        }),
        IceAdapter::Java | IceAdapter::Dynamic => {
            if go_mark {
                Some(AdapterNote::JavaAgainstHost)
            } else if exp_mark {
                Some(AdapterNote::JavaAgainstExpJavaHost)
            } else {
                None
            }
        }
    }
}

/// Strip `[go-adapter]` or `[exp-java-adapter]` from a lobby title for display.
pub fn strip_adapter_tag(title: &str) -> String {
    let lower = title.to_ascii_lowercase();
    for tag in [GO_ADAPTER_TITLE_TAG, EXP_JAVA_ADAPTER_TITLE_TAG] {
        let tag_lower = tag.to_ascii_lowercase();
        if let Some(at) = lower.find(&tag_lower) {
            let mut combined = String::with_capacity(title.len());
            combined.push_str(&title[..at]);
            combined.push_str(&title[at + tag.len()..]);
            return collapse_spaces(&combined);
        }
    }
    title.to_owned()
}

fn collapse_spaces(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut prev_space = false;
    for ch in text.trim().chars() {
        if ch.is_whitespace() {
            if !prev_space {
                out.push(' ');
                prev_space = true;
            }
        } else {
            out.push(ch);
            prev_space = false;
        }
    }
    out
}

/// Context displayed in the dialog's raised head.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LaunchContext {
    pub map_name: Option<String>,
    pub name: String,
    pub detail: Option<String>,
}

/// Derive the head's game name and map from the launch order and/or lobby entry.
pub fn context_of(
    launch: Option<&GameLaunch>,
    game: Option<&Game>,
    map_label: impl Fn(&str) -> String,
) -> Option<LaunchContext> {
    if let Some(launch) = launch {
        let map = if !launch.mapname.is_empty() {
            launch.mapname.as_str()
        } else {
            game.map(|g| g.map.as_str()).unwrap_or("")
        };
        let raw_name = if !launch.name.is_empty() {
            launch.name.as_str()
        } else {
            game.map(|g| g.title.as_str()).unwrap_or("")
        };
        let map_name = (!map.is_empty()).then(|| map.to_owned());
        let detail = map_name.as_deref().map(map_label);
        return Some(LaunchContext {
            name: strip_adapter_tag(raw_name),
            map_name,
            detail,
        });
    }
    if let Some(game) = game {
        let map_name = (!game.map.is_empty()).then(|| game.map.clone());
        let detail = map_name.as_deref().map(map_label);
        return Some(LaunchContext {
            name: strip_adapter_tag(&game.title),
            map_name,
            detail,
        });
    }
    None
}

fn phase_label(step: &JoinStep) -> String {
    match step {
        JoinStep::Starting { .. } => t("lobby.joinProgress.phase.starting"),
        JoinStep::Seating => t("lobby.joinProgress.phase.seating"),
        JoinStep::Preparing { phase, .. } => t(match phase {
            PreparationPhase::Asking => "lobby.joinProgress.phase.asking",
            PreparationPhase::Verifying => "lobby.joinProgress.phase.verifying",
            PreparationPhase::Downloading => "lobby.joinProgress.phase.downloading",
            PreparationPhase::Map => "lobby.joinProgress.phase.map",
        }),
    }
}

// Only this leaf changes on a timer tick. The shell observes the dialog
// for visibility changes and does not need a dialog notification per tick.
struct Sweep(f32);

impl Render for Sweep {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .absolute()
            .top_0()
            .bottom_0()
            .left(relative(-0.35 + self.0 * 1.35))
            .w(relative(0.35))
            .bg(tokens(cx).accent)
    }
}

/// Window-level join progress overlay mounted by [`crate::shell::Shell`].
pub struct JoinProgressDialog {
    core: Entity<Core>,
    enabled: bool,
    join: JoinState,
    adapter: IceAdapter,
    matchmaker_launching: bool,
    target_game: Option<Game>,
    maps: MapIndex,
    maps_dirty: bool,
    art: PreviewCache,
    active: bool,
    hidden: bool,
    launch_seen: Option<GameLaunch>,
    steps: Vec<String>,
    show_log: bool,
    sweep: Entity<Sweep>,
    sweep_task: Option<Task<()>>,
    _subscription: Subscription,
}

impl JoinProgressDialog {
    pub fn new(core: Entity<Core>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        cx.set_global(JoinProgressGlobal {
            dialog: cx.entity().downgrade(),
        });
        let subscription =
            cx.subscribe_in(&core, window, |this, _, event: &StateChanged, _, cx| {
                if event.touches(Slice::Lobby)
                    || event.touches(Slice::Settings)
                    || event.touches(Slice::Maps)
                    || event.touches(Slice::MapGenerator)
                    || event.touches(Slice::Install)
                {
                    this.sync(event, cx);
                }
            });
        let mut dialog = Self {
            core,
            enabled: true,
            join: JoinState::Idle,
            adapter: IceAdapter::Dynamic,
            matchmaker_launching: false,
            target_game: None,
            maps: MapIndex::default(),
            maps_dirty: true,
            art: PreviewCache::default(),
            active: false,
            hidden: false,
            launch_seen: None,
            steps: Vec::new(),
            show_log: false,
            sweep: cx.new(|_| Sweep(0.0)),
            sweep_task: None,
            _subscription: subscription,
        };
        dialog.sync(&StateChanged([Slice::All].into()), cx);
        dialog
    }

    fn sync(&mut self, event: &StateChanged, cx: &mut Context<Self>) {
        if event.touches(Slice::Maps) {
            self.maps_dirty = true;
        }
        let was_active = self.active;
        let was_visible = self.is_visible();

        // Fast path while idle: avoid cloning `state.lobby.games`, refreshing
        // `MapIndex`, or notifying `Shell` on routine lobby/map traffic.
        if !was_active && !event.touches(Slice::Lobby) && !event.touches(Slice::Settings) {
            return;
        }

        let (enabled, adapter, join, matchmaker_launching, target_game) =
            self.core.read(cx).read(|state| {
                let enabled = state.settings.game.show_join_progress;
                let progress_active = enabled && join_progress_of(&state.lobby.join).is_some();
                if !was_active && !progress_active {
                    return (
                        enabled,
                        state.settings.connectivity.adapter,
                        None,
                        false,
                        None,
                    );
                }
                let matchmaker_launching =
                    matches!(state.lobby.matchmaking, MatchmakingState::Launching { .. });
                let target_game = if progress_active && !matchmaker_launching {
                    let launch_id = match &state.lobby.join {
                        JoinState::Launched { launch } => Some(launch.uid),
                        _ => self.launch_seen.as_ref().map(|l| l.uid),
                    };
                    let target_id = launch_id.or_else(last_join_request_id);
                    target_id.and_then(|id| state.lobby.games.iter().find(|g| g.id == id).cloned())
                } else {
                    None
                };
                if progress_active && self.maps_dirty {
                    self.maps.refresh(&state.maps.vault);
                    self.maps_dirty = false;
                }
                (
                    enabled,
                    state.settings.connectivity.adapter,
                    Some(state.lobby.join.clone()),
                    matchmaker_launching,
                    target_game,
                )
            });

        self.enabled = enabled;
        self.adapter = adapter;
        let Some(join) = join else {
            return;
        };

        self.join = join;
        self.matchmaker_launching = matchmaker_launching;
        self.target_game = target_game;

        let progress = join_progress_of(&self.join);
        let next_active = self.enabled && progress.is_some();

        if next_active {
            if let JoinState::Launched { launch } = &self.join {
                self.launch_seen = Some(launch.clone());
            }
            if let Some(JoinStep::Preparing { detail, .. }) = &progress {
                if let Some(line) = next_step(&self.steps, detail) {
                    self.steps.push(line);
                }
            }
        } else {
            // Reset per-join session state so the next join starts fresh.
            self.hidden = false;
            self.launch_seen = None;
            self.target_game = None;
            self.steps.clear();
            self.show_log = false;
        }
        self.active = next_active;
        self.update_sweep_timer(progress.as_ref(), cx);
        if was_visible || self.is_visible() {
            cx.notify();
        }
    }

    fn update_sweep_timer(&mut self, progress: Option<&JoinStep>, cx: &mut Context<Self>) {
        let indeterminate = progress.is_some_and(|step| match step {
            JoinStep::Preparing { progress, .. } => progress.is_none(),
            JoinStep::Seating | JoinStep::Starting { .. } => true,
        });
        let should_sweep = self.is_visible() && indeterminate && !tokens(cx).reduce_motion;
        if should_sweep && self.sweep_task.is_none() {
            self.sweep_task = Some(cx.spawn(async move |this, cx| loop {
                cx.background_executor()
                    .timer(Duration::from_millis(40))
                    .await;
                let keep_going = this
                    .update(cx, |this, cx| {
                        if !this.is_visible() || tokens(cx).reduce_motion {
                            this.sweep_task = None;
                            return false;
                        }
                        this.sweep.update(cx, |sweep, cx| {
                            sweep.0 = (sweep.0 + 40.0 / 1400.0) % 1.0;
                            cx.notify();
                        });
                        true
                    })
                    .unwrap_or(false);
                if !keep_going {
                    break;
                }
            }));
        } else if !should_sweep {
            self.sweep_task = None;
            self.sweep.update(cx, |sweep, _| sweep.0 = 0.0);
        }
    }

    /// Whether the dialog is currently shown on screen.
    pub fn is_visible(&self) -> bool {
        self.active && !self.hidden
    }

    /// Hide the dialog without stopping the join.
    pub fn hide(&mut self, cx: &mut Context<Self>) {
        if !self.hidden {
            self.hidden = true;
            self.sweep_task = None;
            cx.notify();
        }
    }

    /// Show the dialog again while a join is still in progress.
    pub fn show_again(&mut self, cx: &mut Context<Self>) {
        if self.active && self.hidden {
            self.hidden = false;
            let progress = join_progress_of(&self.join);
            self.update_sweep_timer(progress.as_ref(), cx);
            cx.notify();
        }
    }

    /// Handle Escape at the shell level: hides the dialog without cancelling.
    pub fn handle_escape(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.is_visible() {
            return false;
        }
        self.hide(cx);
        true
    }

    /// Render the modal overlay when active and not hidden.
    pub fn render_overlay(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self.is_visible() {
            return None;
        }
        let progress = join_progress_of(&self.join)?;
        let colors = tokens(cx).clone();

        let starting = matches!(progress, JoinStep::Starting { .. });
        let seating = matches!(progress, JoinStep::Seating);
        let percent = match &progress {
            JoinStep::Preparing { progress, .. } => *progress,
            JoinStep::Seating | JoinStep::Starting { .. } => None,
        };
        let stage: usize = match &progress {
            JoinStep::Starting { .. } | JoinStep::Seating => 2,
            JoinStep::Preparing {
                phase: PreparationPhase::Map,
                ..
            } => 1,
            JoinStep::Preparing { .. } => 0,
        };
        let adapter_note = match &progress {
            JoinStep::Starting { name } => adapter_note_of(self.adapter, name),
            _ => None,
        };

        let launch_ref = match &self.join {
            JoinState::Launched { launch } => Some(launch),
            _ => self.launch_seen.as_ref(),
        };
        let lobby_game = if self.matchmaker_launching {
            None
        } else {
            self.target_game.as_ref()
        };
        let context = context_of(launch_ref, lobby_game, |map| {
            self.maps.display_name(map).to_owned()
        });

        let title = t(if starting {
            "lobby.joinProgress.startingTitle"
        } else {
            "lobby.joinProgress.title"
        });
        let phase = phase_label(&progress);
        let detail = match &progress {
            JoinStep::Starting { .. } => t("lobby.joinProgress.startingNote"),
            JoinStep::Seating => phase.clone(),
            JoinStep::Preparing { detail, .. } => detail.clone(),
        };
        let detail_is_text = starting || seating;

        let viewport = window.viewport_size();
        let panel_w = (f32::from(viewport.width) - 32.0).clamp(320.0, 480.0);
        let panel_max_h = (f32::from(viewport.height) - 48.0).max(280.0);

        // Head: edge-to-edge raised band with optional 52x52 map thumbnail.
        let map_thumb = context
            .as_ref()
            .and_then(|ctx| ctx.map_name.as_deref())
            .map(|map| {
                let image = self.art.image(&self.core, &self.maps, map, false, cx);
                div()
                    .flex_none()
                    .w(px(52.))
                    .h(px(52.))
                    .bg(colors.color("picture-backdrop"))
                    .border_1()
                    .border_color(colors.border)
                    .rounded(colors.radius("sm"))
                    .overflow_hidden()
                    .child(image)
            });

        let has_context_name = context.as_ref().is_some_and(|ctx| !ctx.name.is_empty());
        let heading_title = if has_context_name {
            div()
                .id("join-progress-heading")
                .role(Role::Heading)
                .aria_level(2)
                .text_size(px(11.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(colors.muted)
                .child(title.to_uppercase())
        } else {
            div()
                .id("join-progress-heading")
                .role(Role::Heading)
                .aria_level(2)
                .text_size(px(15.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(colors.text)
                .child(title.clone())
        };

        let head = div()
            .flex_none()
            .flex()
            .items_center()
            .gap(colors.space(3))
            .min_h(px(72.))
            .px(colors.space(4))
            .py(colors.space(3))
            .bg(colors.surface_raised)
            .border_b_1()
            .border_color(colors.border)
            .children(map_thumb)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(heading_title)
                    .when_some(
                        context.as_ref().filter(|ctx| !ctx.name.is_empty()),
                        |col, ctx| {
                            col.child(
                                div()
                                    .truncate()
                                    .text_size(px(15.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(colors.text)
                                    .child(ctx.name.clone()),
                            )
                            .when_some(
                                ctx.detail.as_ref(),
                                |col, sub| {
                                    col.child(
                                        div()
                                            .truncate()
                                            .text_size(px(12.))
                                            .text_color(colors.muted)
                                            .child(sub.clone()),
                                    )
                                },
                            )
                        },
                    ),
            )
            .child(
                crate::controls::button("join-progress-close")
                    .ghost()
                    .small()
                    .size(px(28.))
                    .icon(icon("close").size(px(16.)))
                    .accessibility_label(t("common.close"))
                    .on_click(cx.listener(|this, _, _, cx| this.hide(cx))),
            );

        // Body: phase + percentage, 3-stage bar, detail, adapter notice, step log.
        let stage_labels = [
            t("lobby.joinProgress.stage.files"),
            t("lobby.joinProgress.stage.map"),
            t("lobby.joinProgress.stage.game"),
        ];
        let progress_text = match percent {
            Some(pct) => format!(
                "{}, {pct}%",
                if detail.is_empty() { &phase } else { &detail }
            ),
            None => {
                if detail.is_empty() {
                    phase.clone()
                } else {
                    detail.clone()
                }
            }
        };

        let mut body = div()
            .id("join-progress-body")
            .flex_1()
            .min_h_0()
            .overflow_y_scrollbar()
            .flex()
            .flex_col()
            .gap(colors.space(3))
            .p(colors.space(4))
            .child(
                div()
                    .flex()
                    .items_baseline()
                    .justify_between()
                    .gap(colors.space(3))
                    .child(
                        div()
                            .id("join-progress-phase")
                            .role(Role::Status)
                            .aria_label(phase.clone())
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(13.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(colors.text)
                            .child(phase.clone()),
                    )
                    .when_some(percent, |row, pct| {
                        row.child(
                            div()
                                .flex_none()
                                .text_size(px(12.))
                                .text_color(colors.muted)
                                .child(format!("{pct}%")),
                        )
                    }),
            )
            .child(self.render_stage_bar(&stage_labels, stage, percent, progress_text, &colors));

        if !detail.is_empty() {
            let mut detail_el = div()
                .id("join-progress-detail")
                .text_size(px(12.))
                .text_color(colors.muted);
            if !detail_is_text {
                detail_el = detail_el
                    .font_family(colors.mono_font_family.clone())
                    .truncate();
            }
            body = body.child(detail_el.child(detail));
        }

        if let Some(note) = adapter_note {
            body = body.child(render_adapter_notice(note, &colors));
        }

        if !self.steps.is_empty() {
            let count = self.steps.len();
            let toggle_label = if self.show_log {
                t("lobby.joinProgress.hideDetails")
            } else {
                t_args(
                    "lobby.joinProgress.showDetails",
                    &[("count", &count.to_string())],
                )
            };
            let log_box = self.show_log.then(|| {
                let last_index = self.steps.len().saturating_sub(1);
                crate::scrollbars::panel(
                    div()
                        .id("join-progress-log-list")
                        .w_full()
                        .max_h(px(168.))
                        .overflow_y_scroll()
                        .px(colors.space(3))
                        .py(colors.space(2))
                        .bg(colors.bg)
                        .border_1()
                        .border_color(colors.border)
                        .rounded(colors.radius("sm"))
                        .font_family(colors.mono_font_family.clone())
                        .text_size(px(12.))
                        .flex()
                        .flex_col()
                        .gap(px(4.))
                        .children(self.steps.iter().enumerate().map(|(index, line)| {
                            let current = index == last_index;
                            div()
                                .flex()
                                .gap(colors.space(2))
                                .child(
                                    div()
                                        .flex_none()
                                        .text_color(colors.subtle)
                                        .child(format!("{}.", index + 1)),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .text_color(if current {
                                            colors.text
                                        } else {
                                            colors.muted
                                        })
                                        .child(line.clone()),
                                )
                        })),
                    None,
                )
            });
            body = body.child(
                div()
                    .flex()
                    .flex_col()
                    .items_start()
                    .gap(colors.space(2))
                    .child(
                        crate::controls::button("join-progress-log-toggle")
                            .ghost()
                            .small()
                            .icon(
                                icon(if self.show_log {
                                    "chevronUp"
                                } else {
                                    "chevronDown"
                                })
                                .size(px(14.)),
                            )
                            .label(toggle_label)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.show_log = !this.show_log;
                                cx.notify();
                            })),
                    )
                    .children(log_box),
            );
        }

        // Foot: "Do not show again" on the left, Cancel + primary Hide on the right.
        let foot = div()
            .flex_none()
            .flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap(colors.space(3))
            .px(colors.space(4))
            .py(colors.space(3))
            .border_t_1()
            .border_color(colors.border)
            .child(
                crate::controls::button("join-progress-dont-show")
                    .ghost()
                    .small()
                    .label(t("lobby.joinProgress.dontShowAgain"))
                    .tooltip(t("lobby.joinProgress.dontShowAgainHint"))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.core.read(cx).dispatch(SettingsCommand::PatchGame {
                            patch: Box::new(GamePreferencesPatch {
                                show_join_progress: Some(false),
                                ..Default::default()
                            }),
                        });
                        this.hide(cx);
                    })),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(colors.space(2))
                    .child(
                        crate::controls::button("join-progress-cancel")
                            .h(px(32.))
                            .label(t(if starting {
                                "lobby.joinProgress.cancelStarting"
                            } else {
                                "lobby.joinProgress.cancel"
                            }))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.core.read(cx).dispatch(LobbyCommand::CancelJoin);
                            })),
                    )
                    .child(
                        crate::controls::button("join-progress-hide")
                            .primary()
                            .h(px(32.))
                            .label(t("lobby.joinProgress.hide"))
                            .on_click(cx.listener(|this, _, _, cx| this.hide(cx))),
                    ),
            );

        let panel = div()
            .id("join-progress-modal")
            .role(Role::Dialog)
            .aria_label(title)
            .w(px(panel_w))
            .max_h(px(panel_max_h))
            .flex()
            .flex_col()
            .overflow_hidden()
            .bg(colors.surface)
            .border_1()
            .border_color(colors.border)
            .rounded(colors.radius("xl"))
            .shadow(colors.popover_shadow())
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(head)
            .child(body)
            .child(foot);

        Some(
            div()
                .id("join-progress-backdrop")
                .absolute()
                .inset_0()
                // Wheel and hover stop here, not in the tab beneath.
                .occlude()
                .bg(colors.color("picture-backdrop").opacity(0.68))
                .flex()
                .items_center()
                .justify_center()
                .p(colors.space(4))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, _, cx| this.hide(cx)),
                )
                .child(panel)
                .into_any_element(),
        )
    }

    fn render_stage_bar(
        &self,
        labels: &[String; 3],
        current: usize,
        percent: Option<u8>,
        progress_text: String,
        colors: &Tokens,
    ) -> impl IntoElement {
        let reduce_motion = colors.reduce_motion;

        div()
            .id("join-progress-bar")
            .role(Role::ProgressIndicator)
            .aria_label(format!(
                "{}: {progress_text}",
                t("lobby.joinProgress.title")
            ))
            .flex()
            .gap(colors.space(1))
            .children(labels.iter().enumerate().map(|(index, label)| {
                let done = index < current;
                let active = index == current;
                let track = div()
                    .relative()
                    .w_full()
                    .h(px(6.))
                    .bg(colors.surface_raised)
                    .rounded(px(2.))
                    .overflow_hidden()
                    .when(done, |t| t.child(div().size_full().bg(colors.accent)))
                    .when(active, |t| match percent {
                        Some(pct) => t.child(
                            div()
                                .h_full()
                                .w(relative(f32::from(pct.min(100)) / 100.0))
                                .bg(colors.accent),
                        ),
                        None if reduce_motion => {
                            t.child(div().size_full().bg(colors.accent.opacity(0.4)))
                        }
                        None => t.child(self.sweep.clone()),
                    });

                let label_color = if active {
                    colors.text
                } else if done {
                    colors.muted
                } else {
                    colors.subtle
                };

                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(track)
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(4.))
                            .text_size(px(11.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(label_color)
                            .when(done, |row| {
                                row.child(icon("check").size(px(11.)).text_color(label_color))
                            })
                            .child(div().truncate().child(label.to_uppercase())),
                    )
            }))
    }
}

fn render_adapter_notice(note: AdapterNote, colors: &Tokens) -> impl IntoElement {
    let info = note.is_info();
    let (bg, border, icon_name, icon_color) = if info {
        (colors.surface_raised, colors.border, "info", colors.muted)
    } else {
        (
            colors.warn.opacity(0.10),
            colors.warn.opacity(0.40),
            "alert",
            colors.color("warn-text"),
        )
    };
    let text = t(note.i18n_key());
    div()
        .id("join-progress-adapter-notice")
        .role(if info { Role::Status } else { Role::Alert })
        .aria_label(text.clone())
        .flex()
        .items_start()
        .gap(colors.space(2))
        .px(colors.space(3))
        .py(colors.space(2))
        .bg(bg)
        .border_1()
        .border_color(border)
        .rounded(colors.radius("sm"))
        .child(
            div()
                .flex_none()
                .mt(px(2.))
                .child(icon(icon_name).size(px(15.)).text_color(icon_color)),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_size(px(13.))
                .text_color(colors.text)
                .child(text),
        )
}

#[cfg(test)]
mod tests {
    use std::prelude::rust_2021::test;

    use faf_domain::state::{Game, GameLaunch, IceAdapter, JoinState, PreparationPhase};

    use super::{
        adapter_note_of, context_of, join_progress_of, next_step, strip_adapter_tag, AdapterNote,
        JoinStep, LaunchContext,
    };

    fn sample_launch(name: &str, mapname: &str) -> GameLaunch {
        GameLaunch {
            uid: 7,
            mod_name: "faf".into(),
            name: name.into(),
            mapname: mapname.into(),
            game_type: "custom".into(),
            rating_type: "global".into(),
            expected_players: None,
            team: None,
            faction: None,
            map_position: None,
            game_options: Default::default(),
            args: Vec::new(),
        }
    }

    #[test]
    fn maps_join_states_to_dialog_steps() {
        let launch = sample_launch("Seton's, no noobs", "scmp_009");
        assert_eq!(
            join_progress_of(&JoinState::Launched { launch }),
            Some(JoinStep::Starting {
                name: "Seton's, no noobs".into(),
            })
        );

        assert_eq!(
            join_progress_of(&JoinState::Preparing {
                phase: PreparationPhase::Downloading,
                detail: "units.nx2".into(),
                progress: Some(42),
            }),
            Some(JoinStep::Preparing {
                phase: PreparationPhase::Downloading,
                detail: "units.nx2".into(),
                progress: Some(42),
            })
        );

        // Percentage above 100 clamps to 100.
        assert_eq!(
            join_progress_of(&JoinState::Preparing {
                phase: PreparationPhase::Verifying,
                detail: "x".into(),
                progress: Some(250),
            }),
            Some(JoinStep::Preparing {
                phase: PreparationPhase::Verifying,
                detail: "x".into(),
                progress: Some(100),
            })
        );

        // Absent percentage stays indeterminate.
        assert_eq!(
            join_progress_of(&JoinState::Preparing {
                phase: PreparationPhase::Asking,
                detail: String::new(),
                progress: None,
            }),
            Some(JoinStep::Preparing {
                phase: PreparationPhase::Asking,
                detail: String::new(),
                progress: None,
            })
        );

        // Both halves of Joining stay on screen.
        assert_eq!(
            join_progress_of(&JoinState::Joining {
                id: 7,
                prepared: false,
            }),
            Some(JoinStep::Preparing {
                phase: PreparationPhase::Asking,
                detail: String::new(),
                progress: None,
            })
        );
        assert_eq!(
            join_progress_of(&JoinState::Joining {
                id: 7,
                prepared: true,
            }),
            Some(JoinStep::Seating)
        );

        // Terminal / non-progress states close the dialog.
        for state in [
            JoinState::Idle,
            JoinState::InGame,
            JoinState::Failed {
                id: 7,
                reason: "game_full".into(),
            },
            JoinState::LaunchFailed {
                reason: "adapter did not start".into(),
            },
            JoinState::NeedsModReplacement {
                id: 7,
                conflicts: Vec::new(),
            },
        ] {
            assert_eq!(join_progress_of(&state), None);
        }
    }

    #[test]
    fn step_log_drops_empty_and_consecutive_duplicates() {
        assert_eq!(next_step(&["units.nx2".into()], "units.nx2"), None);
        assert_eq!(next_step(&[], ""), None);
        assert_eq!(next_step(&["a".into(), "b".into()], "a"), Some("a".into()));
        assert_eq!(next_step(&[], "units.nx2"), Some("units.nx2".into()));
    }

    #[test]
    fn adapter_notes_cover_all_setting_and_host_combinations() {
        let cases = [
            (
                IceAdapter::Dynamic,
                "Friday 4v4 [go-adapter]",
                Some(AdapterNote::HostOnGo),
            ),
            (
                IceAdapter::Go,
                "Friday 4v4 [GO-ADAPTER]",
                Some(AdapterNote::HostOnGo),
            ),
            (
                IceAdapter::Java,
                "Friday 4v4 [go-adapter]",
                Some(AdapterNote::JavaAgainstHost),
            ),
            (
                IceAdapter::Go,
                "Friday 4v4",
                Some(AdapterNote::GoAgainstHost),
            ),
            (IceAdapter::Dynamic, "Friday 4v4", None),
            (IceAdapter::Java, "Friday 4v4", None),
            (
                IceAdapter::Dynamic,
                "Friday 4v4 [exp-java-adapter]",
                Some(AdapterNote::HostOnExpJava),
            ),
            (
                IceAdapter::ExpJava,
                "Friday 4v4 [EXP-JAVA-ADAPTER]",
                Some(AdapterNote::HostOnExpJava),
            ),
            (
                IceAdapter::Java,
                "Friday 4v4 [exp-java-adapter]",
                Some(AdapterNote::JavaAgainstExpJavaHost),
            ),
            (
                IceAdapter::ExpJava,
                "Friday 4v4",
                Some(AdapterNote::ExpJavaAgainstHost),
            ),
            (
                IceAdapter::ExpJava,
                "Friday 4v4 [go-adapter]",
                Some(AdapterNote::ExpJavaAgainstHost),
            ),
            (
                IceAdapter::Go,
                "Friday 4v4 [exp-java-adapter]",
                Some(AdapterNote::GoAgainstHost),
            ),
        ];
        for (adapter, title, expected) in cases {
            assert_eq!(
                adapter_note_of(adapter, title),
                expected,
                "{adapter:?} joining {title:?}"
            );
        }
        assert!(AdapterNote::HostOnGo.is_info());
        assert!(AdapterNote::HostOnExpJava.is_info());
        assert!(!AdapterNote::JavaAgainstHost.is_info());
        assert!(!AdapterNote::GoAgainstHost.is_info());
    }

    #[test]
    fn strips_adapter_tags_from_titles() {
        assert_eq!(
            strip_adapter_tag("Friday Setons [go-adapter]"),
            "Friday Setons"
        );
        assert_eq!(
            strip_adapter_tag("Friday Setons [EXP-JAVA-ADAPTER]"),
            "Friday Setons"
        );
        assert_eq!(strip_adapter_tag("Friday Setons"), "Friday Setons");
    }

    #[test]
    fn head_context_falls_back_between_launch_and_lobby() {
        let label = |map: &str| format!("label of {map}");
        let lobby = Game {
            id: 7,
            title: "Friday 4v4 [go-adapter]".into(),
            host: "Host".into(),
            players: 2,
            max_players: 8,
            map: "setons_clutch".into(),
            mod_name: "faf".into(),
            average_rating: 1200,
            rating_type: "global".into(),
            password_protected: false,
            visibility: "public".into(),
            game_type: "custom".into(),
            launched_at: None,
            hosted_at: None,
            rating_min: None,
            rating_max: None,
            enforce_rating_range: false,
            teams: Default::default(),
            sim_mods: Default::default(),
        };
        let custom_launch = sample_launch("Friday 4v4 [go-adapter]", "");
        assert_eq!(
            context_of(Some(&custom_launch), Some(&lobby), label),
            Some(LaunchContext {
                name: "Friday 4v4".into(),
                map_name: Some("setons_clutch".into()),
                detail: Some("label of setons_clutch".into()),
            })
        );

        let mm_launch = sample_launch("Matchmaker 1v1", "dualgap");
        assert_eq!(
            context_of(Some(&mm_launch), None, label).and_then(|c| c.map_name),
            Some("dualgap".into())
        );

        assert_eq!(
            context_of(None, Some(&lobby), label).and_then(|c| c.map_name),
            Some("setons_clutch".into())
        );
        assert_eq!(context_of(None, None, label), None);
    }
}
