use crate::checkbox::CheckboxText;
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::WindowExt;

use super::*;
use faf_domain::state::settings::GamePreferencesPatch;

#[derive(Default)]
pub(super) struct Attempts {
    sent: Option<(i32, Option<String>)>,
}

impl PlayView {
    pub(super) fn request_join(&mut self, id: i32, window: &mut Window, cx: &mut Context<Self>) {
        if self.status != LobbyStatus::Connected || window.has_active_dialog(cx) {
            return;
        }
        let Some(game) = self.game(id).cloned() else {
            return;
        };
        if self.join_block(&game).is_some() {
            return;
        }
        self.selected = Some(id);
        cx.notify();
        if game.password_protected {
            self.ask_password(game, window, cx);
        } else {
            self.check_search(id, None, window, cx);
        }
    }

    fn ask_password(&mut self, game: Game, window: &mut Window, cx: &mut Context<Self>) {
        let parent = cx.weak_entity();
        let id = game.id;
        let prompt = t_args("lobby.private.prompt", &[("title", &game.title)]);
        let secret = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(t("lobby.private.placeholder"))
                .masked(true)
        });
        let submitted = std::rc::Rc::new(std::cell::Cell::new(false));
        cx.subscribe_in(&secret, window, {
            let submitted = submitted.clone();
            move |this, input, event, window, cx| {
                if matches!(event, InputEvent::Change) {
                    window.refresh();
                }
                if !matches!(event, InputEvent::PressEnter { .. })
                    || input.read(cx).value().is_empty()
                    || !input.update(cx, |state, cx| {
                        state.marked_text_range(window, cx).is_none()
                    })
                    || submitted.replace(true)
                {
                    return;
                }
                let password = Some(input.read(cx).value().to_string());
                window.close_dialog(cx);
                this.check_search(id, password, window, cx);
            }
        })
        .detach();
        let first = std::cell::Cell::new(true);
        window.open_dialog(cx, move |dialog, window, cx| {
            if first.replace(false) {
                secret.focus_handle(cx).focus(window, cx);
            }
            let value = secret.clone();
            let parent = parent.clone();
            let submitted = submitted.clone();
            let colors = tokens(cx).clone();
            let gap = colors.space(2);
            let empty = secret.read(cx).value().is_empty();
            let width = (f32::from(window.viewport_size().width) * 0.9).min(900.);
            dialog::surface(dialog, width, 24., cx).child(
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(gap)
                    .child(
                        div()
                            .size(px(34.))
                            .rounded(colors.radius("md"))
                            .bg(colors.surface_raised)
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(
                                crate::theme::icon("lock")
                                    .size(px(18.))
                                    .text_color(colors.muted),
                            ),
                    )
                    .child(
                        div()
                            .text_size(px(19.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(t("lobby.private.title")),
                    )
                    .child(
                        div()
                            .max_w(px(400.))
                            .text_center()
                            .text_color(colors.muted)
                            .text_size(px(11.))
                            .child(prompt.clone()),
                    )
                    .child(
                        div()
                            .w_full()
                            .max_w(px(360.))
                            .child(input(&secret, "lobby.private.placeholder")),
                    )
                    .child(
                        dialog::footer(&colors)
                            .w_full()
                            .mt(colors.space(1))
                            .child(
                                button("cancel-private-game", "lobby.private.cancel")
                                    .on_click(|_, window, cx| window.close_dialog(cx)),
                            )
                            .child(
                                button("submit-private-game", "lobby.private.join")
                                    .primary()
                                    .disabled(empty)
                                    .on_click(move |_, window, cx| {
                                        if submitted.replace(true) {
                                            return;
                                        }
                                        let password = Some(value.read(cx).value().to_string());
                                        window.close_dialog(cx);
                                        let _ = parent.update(cx, |view, cx| {
                                            view.check_search(id, password, window, cx)
                                        });
                                    }),
                            ),
                    ),
            )
        });
    }

    fn check_search(
        &mut self,
        id: i32,
        password: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let queues = self
            .core
            .read(cx)
            .read(|state| match &state.lobby.matchmaking {
                MatchmakingState::Searching { queue_names }
                | MatchmakingState::Preparing { queue_names } => queue_names.clone(),
                _ => Vec::new(),
            });
        if queues.is_empty() {
            self.check_downloads(id, password, window, cx);
            return;
        }
        let Some(game) = self.game(id) else { return };
        let body = if game.title.trim().is_empty() {
            t("lobby.joinWhileSearching.bodyUntitled")
        } else {
            t_args("lobby.joinWhileSearching.body", &[("title", &game.title)])
        };
        let parent = cx.weak_entity();
        window.open_dialog(cx, move |dialog, _, cx| {
            let gap = tokens(cx).space(3);
            let (parent, queues, password) = (parent.clone(), queues.clone(), password.clone());
            dialog::surface(dialog, 420., 16., cx)
                .title(dialog::title(t("lobby.joinWhileSearching.title"), 16.))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(gap)
                        .child(
                            div()
                                .text_color(tokens(cx).muted)
                                .text_size(px(13.))
                                .child(body.clone()),
                        )
                        .child(actions(
                            gap,
                            button("keep-searching", "lobby.joinWhileSearching.cancel")
                                .on_click(|_, window, cx| window.close_dialog(cx)),
                            button("stop-search-and-join", "lobby.joinWhileSearching.confirm")
                                .primary()
                                .on_click(move |_, window, cx| {
                                    window.close_dialog(cx);
                                    let _ = parent.update(cx, |view, cx| {
                                        if view.game(id).is_some() {
                                            for queue_name in &queues {
                                                view.send(
                                                    LobbyCommand::Matchmake {
                                                        queue_name: queue_name.clone(),
                                                        start: false,
                                                    },
                                                    cx,
                                                );
                                            }
                                            view.check_downloads(id, password.clone(), window, cx);
                                        }
                                    });
                                }),
                        )),
                )
        });
    }

    fn check_downloads(
        &mut self,
        id: i32,
        password: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let pending = self.core.read(cx).read(|state| {
            let game = state.lobby.games.iter().find(|game| game.id == id)?;
            let mut mods = Vec::new();
            if state.settings.game.confirm_downloads_before_joining
                && state.mods.installed_status == ModListStatus::Ready
            {
                for (uid, name) in &game.sim_mods {
                    if state
                        .mods
                        .installed
                        .iter()
                        .any(|entry| entry.uid.eq_ignore_ascii_case(uid))
                    {
                        continue;
                    }
                    let title = if name.is_empty() { uid } else { name };
                    let version = state
                        .mods
                        .vault
                        .iter()
                        .find(|entry| entry.uid.eq_ignore_ascii_case(uid));
                    mods.push((
                        uid.clone(),
                        title.clone(),
                        version
                            .filter(|entry| !entry.download_url.is_empty())
                            .filter(|_| !state.mods.download_sizes.contains_key(uid))
                            .map(|entry| entry.download_url.clone()),
                    ));
                }
            }
            Some((game.title.clone(), mods))
        });
        let Some((title, mut missing)) = pending else {
            return;
        };
        if missing.is_empty() {
            self.send_join(id, password, false, cx);
            return;
        }
        missing.sort_by_cached_key(|(_, name, _)| name.to_lowercase());
        let targets: Vec<_> = missing
            .iter()
            .filter_map(|(uid, _, url)| {
                Some(ModDownloadTarget {
                    uid: uid.clone(),
                    download_url: url.as_ref()?.clone(),
                })
            })
            .collect();
        if !targets.is_empty() {
            self.send(ModsCommand::QueryDownloadSizes { targets }, cx);
        }
        let parent = cx.weak_entity();
        let request = cx.new(|cx| {
            let subscription = cx.subscribe(&self.core, |_, _, event: &StateChanged, cx| {
                if event.touches(Slice::Mods) {
                    cx.notify();
                }
            });
            DownloadPrompt {
                core: self.core.clone(),
                parent,
                id,
                password,
                title,
                missing: missing
                    .into_iter()
                    .map(|(uid, name, _)| (uid, name))
                    .collect(),
                dont_ask: false,
                _subscription: subscription,
            }
        });
        window.open_dialog(cx, move |dialog, _, cx| {
            dialog::surface(dialog, 420., 16., cx)
                .title(dialog::title(t("lobby.joinDownload.title"), 16.))
                .child(request.clone())
        });
    }

    fn send_join(&mut self, id: i32, password: Option<String>, replace_mods: bool, cx: &App) {
        if !replace_mods
            && (self.status != LobbyStatus::Connected
                || self
                    .game(id)
                    .is_none_or(|game| self.join_block(game).is_some()))
        {
            return;
        }
        self.attempts.sent = Some((id, password.clone()));
        super::join_progress::remember_join_request(id);
        self.send(
            LobbyCommand::Join {
                id,
                password,
                replace_mods,
            },
            cx,
        );
    }

    pub(super) fn show_join_change(
        &mut self,
        _previous: &JoinState,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match &self.join {
            JoinState::NeedsModReplacement { id, conflicts } => {
                if let Some((attempt, password)) = self.attempts.sent.clone() {
                    if attempt == *id {
                        let (id, conflicts) = (*id, conflicts.clone());
                        cx.defer_in(window, move |this, window, cx| {
                            if matches!(this.join, JoinState::NeedsModReplacement { id: pending, .. } if pending == id) {
                                this.ask_replacement(id, password, conflicts, window, cx);
                            }
                        });
                    }
                }
            }
            JoinState::Failed { .. }
            | JoinState::LaunchFailed { .. }
            | JoinState::Idle
            | JoinState::Launched { .. }
            | JoinState::InGame => {
                self.attempts.sent = None;
            }
            _ => {}
        }
    }

    fn ask_replacement(
        &self,
        id: i32,
        password: Option<String>,
        conflicts: Vec<ModVersionConflict>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let view = cx.weak_entity();
        let core = self.core.clone();
        window.open_dialog(cx, move |dialog, _, cx| {
            let colors = tokens(cx).clone();
            let view = view.clone();
            let password = password.clone();
            let decline = core.clone();
            let close = core.clone();
            dialog::surface(dialog, 520., 16., cx).title(dialog::title(t("lobby.modConflict.title"), 16.))
                .on_close(move |_, _, cx| close.read(cx).dispatch(LobbyCommand::DeclineModReplacement))
                .child(div().flex().flex_col().gap(colors.space(2))
                    .text_size(px(13.))
                    .child(div().text_color(colors.muted).child(crate::i18n::t_count("lobby.modConflict.body", conflicts.len() as i64)))
                    .child(div().id("join-mod-conflicts").max_h(px(220.)).overflow_y_scroll().flex().flex_col().gap(colors.space(2))
                        .children(conflicts.iter().map(|conflict| {
                            let versions = t_args("lobby.modConflict.versions", &[
                                ("required", &conflict.required_version), ("installed", &conflict.installed_name),
                                ("version", &conflict.installed_version), ("folder", &conflict.folder_name),
                            ]);
                            div().p(colors.space(2)).rounded(colors.radius("md")).bg(colors.surface_raised)
                                .border_1().border_color(colors.border)
                                .child(div().font_weight(FontWeight::SEMIBOLD).child(conflict.required_name.clone()))
                                .child(div().text_color(colors.muted).child(versions))
                        })))
                    .child(div().text_color(colors.color("warn-text")).font_weight(FontWeight::SEMIBOLD).child(t("lobby.modConflict.note")))
                    .child(actions(colors.space(2),
                        button("decline-join-replacements", "lobby.modConflict.cancel").on_click(move |_, window, cx| {
                            decline.read(cx).dispatch(LobbyCommand::DeclineModReplacement);
                            window.close_dialog(cx);
                        }),
                        button("confirm-join-replacements", "lobby.modConflict.confirm").primary().on_click(move |_, window, cx| {
                            window.close_dialog(cx);
                            let _ = view.update(cx, |this, cx| {
                                if matches!(this.join, JoinState::NeedsModReplacement { id: pending, .. } if pending == id) {
                                    this.send_join(id, password.clone(), true, cx);
                                }
                            });
                        }))))
        });
    }

    pub(super) fn join_status(&self, cx: &mut Context<Self>) -> Option<Div> {
        let (message, alert, action) = match &self.join {
            JoinState::Idle => return None,
            JoinState::Joining { .. } => (
                t("lobby.details.joining"),
                false,
                Some("lobby.joinProgress.cancel"),
            ),
            JoinState::NeedsModReplacement { .. } => (t("lobby.details.joining"), false, None),
            JoinState::Launched { launch } => (
                t_args("status.join.launched", &[("name", &launch.name)]),
                false,
                Some("lobby.joinProgress.cancelStarting"),
            ),
            JoinState::InGame => (t("lobby.details.inGame"), false, None),
            JoinState::Preparing {
                phase, progress, ..
            } => (
                phase_progress(*phase, *progress),
                false,
                Some("lobby.joinProgress.title"),
            ),
            JoinState::Failed { reason, .. } | JoinState::LaunchFailed { reason } => (
                t_args(
                    "status.join.failed",
                    &[("reason", &crate::errors::plain_error(reason))],
                ),
                true,
                None,
            ),
        };
        let colors = tokens(cx).clone();
        Some(
            div()
                .flex()
                .items_center()
                .gap(colors.space(2))
                .p(colors.space(2))
                .border_1()
                .border_color(colors.border)
                .rounded(colors.radius("md"))
                .bg(colors.surface)
                .child(
                    div()
                        .id("native-join-status")
                        .role(if alert { Role::Alert } else { Role::Status })
                        .aria_label(message.clone())
                        .flex_1()
                        .text_color(if alert { colors.error } else { colors.muted })
                        .child(message),
                )
                .when_some(action, |node, action| {
                    node.child(button("join-status-action", action).on_click(cx.listener(
                        move |this, _, _, cx| {
                            if action == "lobby.joinProgress.title" {
                                super::join_progress::show_dialog(cx);
                            } else {
                                this.send(LobbyCommand::CancelJoin, cx);
                            }
                        },
                    )))
                }),
        )
    }
}

struct DownloadPrompt {
    core: Entity<Core>,
    parent: WeakEntity<PlayView>,
    id: i32,
    password: Option<String>,
    title: String,
    missing: Vec<(String, String)>,
    dont_ask: bool,
    _subscription: Subscription,
}

fn format_download_size(bytes: u64) -> String {
    if let Ok(bytes) = u32::try_from(bytes) {
        return crate::views::maps::vault::format_bytes(bytes);
    }
    format!("{:.1} GiB", bytes as f64 / (1024. * 1024. * 1024.))
}

fn download_size_summary(sizes: &[Option<u32>]) -> (u64, usize) {
    sizes
        .iter()
        .fold((0, 0), |(bytes, unknown), size| match size {
            Some(size) => (bytes + u64::from(*size), unknown),
            None => (bytes, unknown + 1),
        })
}

fn download_size_note(sizes: &[Option<u32>]) -> String {
    let (bytes, unknown) = download_size_summary(sizes);
    let size = format_download_size(bytes);
    match (sizes.len() - unknown, unknown) {
        (0, _) => t("lobby.joinDownload.sizeUnknown"),
        (_, 0) => t_args("lobby.joinDownload.sizeTotal", &[("size", &size)]),
        _ => crate::i18n::t_plural(
            "lobby.joinDownload.sizePartial",
            unknown as i64,
            &[("size", &size), ("unknown", &unknown.to_string())],
        ),
    }
}

#[cfg(test)]
#[std::prelude::rust_2021::test]
fn download_sizes_keep_unknown_and_zero_byte_entries_distinct() {
    assert_eq!(download_size_summary(&[Some(1000), Some(2500)]), (3500, 0));
    assert_eq!(download_size_summary(&[Some(1000), None]), (1000, 1));
    assert_eq!(download_size_summary(&[None, None]), (0, 2));
    assert_eq!(download_size_summary(&[Some(0)]), (0, 0));
    assert_eq!(
        download_size_summary(&[Some(u32::MAX), Some(1)]),
        (1_u64 << 32, 0)
    );
}

impl Render for DownloadPrompt {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = tokens(cx).clone();
        let sizes = self.core.read(cx).read(|state| {
            self.missing
                .iter()
                .map(|(uid, _)| state.mods.download_sizes.get(uid).copied())
                .collect::<Vec<_>>()
        });
        let note = download_size_note(&sizes);
        let title = if self.title.trim().is_empty() {
            t("chat.game.untitled")
        } else {
            self.title.clone()
        };
        div()
            .flex()
            .flex_col()
            .gap(colors.space(3))
            .text_size(px(13.))
            .child(div().text_color(colors.muted).child(crate::i18n::t_plural(
                "lobby.joinDownload.body",
                self.missing.len() as i64,
                &[("title", &title)],
            )))
            .child(
                div()
                    .id("join-required-mods")
                    .role(Role::List)
                    .max_h(px(220.))
                    .px(colors.space(2))
                    .overflow_y_scroll()
                    .children(self.missing.iter().enumerate().map(|(index, (_, name))| {
                        div()
                            .id(("join-required-mod", index))
                            .role(Role::ListItem)
                            .aria_label(name.clone())
                            .py(px(2.))
                            .flex()
                            .justify_between()
                            .gap(colors.space(2))
                            .child(div().min_w_0().child(name.clone()))
                            .children(sizes[index].map(|bytes| {
                                div()
                                    .flex_none()
                                    .text_color(colors.muted)
                                    .child(format_download_size(u64::from(bytes)))
                            }))
                    })),
            )
            .child(div().text_color(colors.muted).child(note))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(colors.space(2))
                    .child(
                        Checkbox::new("dont-ask-download")
                            .text_label(cx, t("lobby.joinDownload.dontAskAgain"))
                            .checked(self.dont_ask)
                            .on_click(cx.listener(|this, value: &bool, _, cx| {
                                this.dont_ask = *value;
                                cx.notify();
                            })),
                    )
                    .child(actions(
                        colors.space(2),
                        button("cancel-join-download", "lobby.joinDownload.cancel")
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                        button("confirm-join-download", "lobby.joinDownload.confirm")
                            .primary()
                            .on_click(cx.listener(|this, _, window, cx| {
                                if this.dont_ask {
                                    this.core.read(cx).dispatch(SettingsCommand::PatchGame {
                                        patch: Box::new(GamePreferencesPatch {
                                            confirm_downloads_before_joining: Some(false),
                                            ..Default::default()
                                        }),
                                    });
                                }
                                window.close_dialog(cx);
                                let _ = this.parent.update(cx, |parent, cx| {
                                    parent.send_join(this.id, this.password.clone(), false, cx)
                                });
                            })),
                    )),
            )
    }
}

fn phase_progress(phase: PreparationPhase, progress: Option<u8>) -> String {
    let key = match phase {
        PreparationPhase::Asking => "lobby.joinProgress.phase.asking",
        PreparationPhase::Verifying => "lobby.joinProgress.phase.verifying",
        PreparationPhase::Downloading => "lobby.joinProgress.phase.downloading",
        PreparationPhase::Map => "lobby.joinProgress.phase.map",
    };
    let text = t(key);
    progress.map_or(text.clone(), |pct| format!("{text} · {pct}%"))
}
