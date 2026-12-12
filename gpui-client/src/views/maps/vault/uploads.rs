use crate::checkbox::CheckboxText;
use faf_domain::state::{UploadKind, UploadRequest, UploadStatus, UploadsCommand};
use gpui_kit::component::button::ButtonVariants;
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::{Disableable, WindowExt};
use gpui_kit::prelude::*;
use gpui_kit::*;

use crate::core::{Core, Slice, StateChanged};
use crate::i18n::{t, t_args};
use crate::theme::tokens;

use super::button;

const VAULT_RULES_URL: &str = "https://wiki.faforever.com/en/Development/Vault/Rules";

pub(in crate::views) fn open(
    core: &Entity<Core>,
    request: UploadRequest,
    window: &mut Window,
    cx: &mut App,
) {
    let core = core.clone();
    let ongoing = core.read(cx).read(|state| {
        if state.uploads.status.is_busy() {
            state.uploads.request.clone()
        } else {
            None
        }
    });
    let resume = ongoing.is_some();
    let subject = ongoing.unwrap_or(request);
    let title = if subject.kind == UploadKind::Map {
        "uploads.title.map"
    } else {
        "uploads.title.mod"
    };
    if !resume {
        core.read(cx).dispatch(UploadsCommand::Open {
            request: subject.clone(),
        });
    }
    let view = cx.new(|cx| {
        let subscription = cx.subscribe(&core, |_, _, event: &StateChanged, cx| {
            if event.touches(Slice::Uploads) {
                cx.notify();
            }
        });
        Publish {
            core: core.clone(),
            subject,
            accepted: false,
            preview: None,
            details_open: false,
            details_copied: false,
            copied_reset: None,
            _subscription: subscription,
        }
    });
    window.open_dialog(cx, move |dialog, window, _| {
        let owner = view.clone();
        dialog
            .title(t(title))
            // `.upload-dialog`: `min(680px, 94vw)`, 16 px inside.
            .width(px(
                (f32::from(window.viewport_size().width) * 0.94).min(680.)
            ))
            .p(px(16.))
            .overlay_closable(false)
            .on_close(move |_, _, cx| {
                let publish = owner.read(cx);
                if publish.matches_current(cx, |status| !status.is_busy()) {
                    publish.send(UploadsCommand::Close, cx);
                }
            })
            .child(view.clone())
    });
}

struct Publish {
    core: Entity<Core>,
    subject: UploadRequest,
    accepted: bool,
    /// The map's own picture from `state.uploads.preview`, decoded once.
    preview: Option<(String, std::sync::Arc<Image>)>,
    /// Whether a failure's error report is unfolded (the web's `<details>`).
    details_open: bool,
    /// "Copied" on the report's button for two seconds after a copy.
    details_copied: bool,
    copied_reset: Option<Task<()>>,
    _subscription: Subscription,
}

impl Publish {
    /// Everything the client knows about a failed publish, folded under the
    /// sentence with a button to copy it, as the web's `UploadFailureDetails`:
    /// the sentence is for the author, this for the administrator they ask.
    fn failure_details(
        &self,
        details: SharedString,
        theme: &crate::theme::Tokens,
        cx: &mut Context<Self>,
    ) -> Div {
        let open = self.details_open;
        let summary = div()
            .id("upload-failure-summary")
            .role(Role::Button)
            .aria_label(t("uploads.errorDetails"))
            .aria_expanded(open)
            .tab_index(0)
            .w_auto()
            .flex()
            .items_center()
            .gap(px(4.))
            .cursor_pointer()
            .text_color(theme.muted)
            .hover(|style| style.text_color(theme.text))
            .child(
                crate::theme::icon(if open { "chevronDown" } else { "chevronRight" }).size(px(12.)),
            )
            .child(t("uploads.errorDetails"))
            .on_click(cx.listener(|this, _, _, cx| {
                this.details_open = !this.details_open;
                cx.notify();
            }));
        let report = open.then(|| {
            let copied = self.details_copied;
            let copy_text = details.clone();
            div()
                .flex()
                .flex_col()
                .gap(theme.space(2))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(theme.space(2))
                        .child(
                            div()
                                .text_color(theme.muted)
                                .child(t("uploads.errorDetailsHint")),
                        )
                        .child(
                            button(
                                "upload-copy-details",
                                if copied {
                                    "uploads.copied"
                                } else {
                                    "uploads.copyDetails"
                                },
                            )
                            .icon(crate::theme::icon(if copied { "check" } else { "copy" }))
                            .on_click(cx.listener(
                                move |this, _, _, cx| {
                                    cx.write_to_clipboard(ClipboardItem::new_string(
                                        copy_text.to_string(),
                                    ));
                                    this.details_copied = true;
                                    this.copied_reset = Some(cx.spawn(async move |this, cx| {
                                        cx.background_executor()
                                            .timer(std::time::Duration::from_secs(2))
                                            .await;
                                        let _ = this.update(cx, |this, cx| {
                                            this.details_copied = false;
                                            cx.notify();
                                        });
                                    }));
                                    cx.notify();
                                },
                            )),
                        ),
                )
                .child(
                    div()
                        .id("upload-failure-report")
                        .max_h(px(180.))
                        .overflow_y_scroll()
                        .p(theme.space(2))
                        .rounded(theme.radius("sm"))
                        .border_1()
                        .border_color(theme.border)
                        .bg(theme.surface_raised)
                        .font_family(theme.mono_font_family.clone())
                        .text_size(px(11.))
                        .child(gpui_kit::base::SelectableText::new(
                            "upload-failure-text",
                            details,
                        )),
                )
        });
        div()
            .flex()
            .flex_col()
            .gap(theme.space(2))
            .mt(theme.space(2))
            .text_size(px(12.))
            .child(summary)
            .children(report)
    }

    fn is_subject(&self, request: &UploadRequest) -> bool {
        request.kind == self.subject.kind
            && request.folder_name == self.subject.folder_name
            && request.source_path == self.subject.source_path
            && request.rename_to == self.subject.rename_to
    }

    fn matches_current(
        &self,
        cx: &App,
        status_matches: impl FnOnce(&UploadStatus) -> bool,
    ) -> bool {
        self.core.read(cx).read(|state| {
            state
                .uploads
                .request
                .as_ref()
                .is_some_and(|request| self.is_subject(request))
                && status_matches(&state.uploads.status)
        })
    }

    fn send(&self, command: UploadsCommand, cx: &App) {
        self.core.read(cx).dispatch(command);
    }
}

impl Render for Publish {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = tokens(cx).clone();
        let (request, status, presence, facts, preview_url) = self.core.read(cx).read(|state| {
            let uploads = &state.uploads;
            let request = uploads
                .request
                .as_ref()
                .filter(|request| self.is_subject(request));
            let presence = request.map(|request| presence(request, state));
            let facts = request
                .map(|request| facts(request, state))
                .unwrap_or_default();
            let mut facts = facts;
            if let UploadStatus::Compressing { total_bytes, .. }
            | UploadStatus::Uploading { total_bytes, .. } = uploads.status
            {
                facts.push(("uploads.fact.size", super::format_bytes(total_bytes)));
            }
            (
                request.cloned(),
                uploads.status.clone(),
                presence,
                facts,
                uploads.preview.clone(),
            )
        });
        if self.preview.as_ref().map(|(url, _)| url) != Some(&preview_url) {
            self.preview = crate::views::play::maps::png_data_bytes(&preview_url).map(|bytes| {
                (
                    preview_url.clone(),
                    std::sync::Arc::new(Image::from_bytes(ImageFormat::Png, bytes)),
                )
            });
        }
        let panel = div()
            .flex()
            .flex_col()
            .gap(theme.space(3))
            .text_size(px(13.));
        let Some(request) = request else {
            return panel.child(div().text_color(theme.muted).child(t("embed.loading")));
        };
        let busy = status.is_busy();
        let done = status == UploadStatus::Succeeded;
        let status_line = match &status {
            UploadStatus::Idle => None,
            UploadStatus::Compressing { .. } => Some(t("uploads.compressing")),
            UploadStatus::Uploading {
                sent_bytes,
                total_bytes,
            } => {
                let megabytes = f64::from(*total_bytes) / (1024. * 1024.);
                let key = if *total_bytes > 0 && sent_bytes >= total_bytes {
                    "uploads.uploaded"
                } else {
                    "uploads.uploading"
                };
                Some(t_args(key, &[("mb", &format!("{megabytes:.1}"))]))
            }
            UploadStatus::Finishing => Some(t("uploads.registering")),
            UploadStatus::Succeeded => Some(t("uploads.published")),
            UploadStatus::Failed { reason, .. } => Some(reason.clone()),
        };
        let failure_details = match &status {
            UploadStatus::Failed { details, .. } if !details.trim().is_empty() => {
                Some(SharedString::from(details.clone()))
            }
            _ => None,
        };
        let map = request.kind == UploadKind::Map;
        let badge = presence
            .filter(|presence| *presence != Presence::Unknown)
            .map(|presence| {
                t(match (presence, map) {
                    (Presence::Update, true) => "uploads.badge.updateMap",
                    (Presence::Update, false) => "uploads.badge.updateMod",
                    (_, true) => "uploads.badge.newMap",
                    (_, false) => "uploads.badge.newMod",
                })
            });
        let description = match presence {
            Some(Presence::Update) => "uploads.descriptionUpdate",
            Some(Presence::New) => "uploads.descriptionNew",
            _ => "uploads.description",
        };
        panel
            .children(badge.map(|badge| {
                // `.upload-badge`: an uppercase pill, the accent for an update
                // and green for something new.
                let tone = if presence == Some(Presence::Update) {
                    (theme.accent, theme.accent)
                } else {
                    (theme.ok, theme.color("ok-text"))
                };
                div().flex().child(
                    div()
                        .px(px(8.))
                        .py(px(2.))
                        .rounded_full()
                        .bg(tone.0.opacity(0.14))
                        .border_1()
                        .border_color(tone.0.opacity(0.45))
                        .text_size(px(11.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(tone.1)
                        .child(badge.to_uppercase()),
                )
            }))
            .child(
                div()
                    .text_color(theme.muted)
                    .child(t_args(description, &[("name", &request.display_name)])),
            )
            // `.upload-subject`: the map's own picture beside the facts.
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_start()
                    .gap(theme.space(3))
                    .when(map, |row| {
                        row.child(
                            div()
                                .flex_none()
                                .size(px(160.))
                                .overflow_hidden()
                                .flex()
                                .items_center()
                                .justify_center()
                                .border_1()
                                .border_color(theme.border)
                                .rounded(theme.radius("sm"))
                                .bg(theme.surface_raised)
                                .text_color(theme.subtle)
                                .child(match &self.preview {
                                    Some((_, image)) => img(ImageSource::from(image.clone()))
                                        .size_full()
                                        .object_fit(ObjectFit::Cover)
                                        .into_any_element(),
                                    None => {
                                        crate::theme::icon("maps").size(px(32.)).into_any_element()
                                    }
                                }),
                        )
                    })
                    .child(facts_table(facts, &theme)),
            )
            .when(!request.rename_to.is_empty(), |panel| {
                panel.child(t_args(
                    "uploads.renamingTo",
                    &[("name", &request.rename_to)],
                ))
            })
            .when(!busy && !done, |panel| {
                // `.upload-rules`: under a hairline, 16 px clear of it.
                let rules = div()
                    .flex()
                    .flex_col()
                    .gap(theme.space(3))
                    .mt(px(4.))
                    .pt(theme.space(4))
                    .border_t_1()
                    .border_color(theme.border);
                panel.child(
                    rules
                        .when(request.kind == UploadKind::Map, |panel| {
                            panel.child(
                                Checkbox::new("upload-ranked")
                                    .text_label(cx, t("uploads.allowRanked"))
                                    .checked(request.ranked)
                                    .on_click(cx.listener(|this, ranked: &bool, _, cx| {
                                        this.send(
                                            UploadsCommand::SetRanked { ranked: *ranked },
                                            cx,
                                        );
                                    })),
                            )
                        })
                        .child(
                            div()
                                .flex()
                                .flex_wrap()
                                .items_center()
                                .gap(theme.space(2))
                                .child(
                                    Checkbox::new("upload-rules")
                                        .text_label(
                                            cx,
                                            t_args(
                                                "uploads.rules.accept",
                                                &[("rules", &t("uploads.rules.word"))],
                                            ),
                                        )
                                        .checked(self.accepted)
                                        .on_click(cx.listener(|this, accept: &bool, _, cx| {
                                            this.accepted = *accept;
                                            cx.notify();
                                        })),
                                )
                                .child(
                                    button("upload-read-rules", "uploads.rules.word")
                                        .ghost()
                                        .on_click(|_, _, cx| cx.open_url(VAULT_RULES_URL)),
                                ),
                        ),
                )
            })
            .children(status_line.map(|line| {
                let color = match status {
                    UploadStatus::Failed { .. } => theme.error,
                    UploadStatus::Succeeded => theme.ok,
                    _ => theme.muted,
                };
                div()
                    .id("upload-status")
                    .role(Role::Status)
                    .aria_label(line.clone())
                    .text_color(color)
                    .child(line)
            }))
            .children(failure_details.map(|details| self.failure_details(details, &theme, cx)))
            .children(status.percent().map(|percent| {
                let label = format!("{percent}%");
                div()
                    .id("upload-progress")
                    .role(Role::ProgressIndicator)
                    .aria_label(t("uploads.progress"))
                    .aria_value(label)
                    .w_full()
                    .h(theme.space(1))
                    .rounded_full()
                    .bg(theme.border)
                    .child(
                        div()
                            .h_full()
                            .rounded_full()
                            .bg(theme.accent)
                            .w(relative(percent as f32 / 100.)),
                    )
            }))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .justify_end()
                    .gap(theme.space(2))
                    // Hide leaves a running upload going; its progress stays
                    // in the status bar.
                    .child({
                        let close = button(
                            "upload-close",
                            if done {
                                "uploads.close"
                            } else if busy {
                                "uploads.hide"
                            } else {
                                "uploads.cancel"
                            },
                        )
                        .on_click(|_, window, cx| window.close_dialog(cx));
                        if busy {
                            close.tooltip(t("uploads.hideHint"))
                        } else {
                            close
                        }
                    })
                    .when(status.is_cancellable(), |actions| {
                        actions.child(button("upload-stop", "uploads.stopPublishing").on_click(
                            cx.listener(|this, _, _, cx| this.send(UploadsCommand::Cancel, cx)),
                        ))
                    })
                    .when(!done, |actions| {
                        actions.child(
                            button(
                                "upload-publish",
                                if busy {
                                    "uploads.publishing"
                                } else {
                                    "uploads.publish"
                                },
                            )
                            .primary()
                            .when(!self.accepted, |button| {
                                button.tooltip(t("uploads.acceptFirst"))
                            })
                            .disabled(busy || !self.accepted)
                            .on_click(cx.listener(|this, _, _, cx| {
                                if this.accepted
                                    && this.matches_current(cx, |status| {
                                        matches!(
                                            status,
                                            UploadStatus::Idle | UploadStatus::Failed { .. }
                                        )
                                    })
                                {
                                    this.send(UploadsCommand::Start, cx);
                                }
                            })),
                        )
                    }),
            )
    }
}

/// Whether publishing adds a version to an entry the vault already has, or
/// makes a new one: by name, as `vaultPresence` in `uploadSubject.ts`. A
/// rename always makes a new entry; an unloaded catalogue says nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Presence {
    Update,
    New,
    Unknown,
}

fn same_name(left: &str, right: &str) -> bool {
    left.trim().to_lowercase() == right.trim().to_lowercase()
}

fn presence(request: &UploadRequest, state: &faf_domain::state::AppState) -> Presence {
    if !request.rename_to.is_empty() {
        return Presence::New;
    }
    let found = match request.kind {
        UploadKind::Map => {
            let vault = &state.maps.vault;
            if vault.is_empty() {
                return Presence::Unknown;
            }
            vault
                .iter()
                .any(|map| same_name(&map.display_name, &request.display_name))
        }
        UploadKind::Mod => {
            let vault = &state.mods.vault;
            if vault.is_empty() {
                return Presence::Unknown;
            }
            vault
                .iter()
                .any(|record| same_name(&record.display_name, &request.display_name))
        }
    };
    if found {
        Presence::Update
    } else {
        Presence::New
    }
}

/// `.upload-facts`: one row per fact, the label with its icon at the left in
/// uppercase, the value at the right, a hairline between rows and every
/// other row faintly tinted.
fn facts_table(facts: Vec<(&'static str, String)>, theme: &crate::theme::Tokens) -> Div {
    div()
        .flex_1()
        .flex_basis(px(240.))
        .min_w_0()
        .flex()
        .flex_col()
        .overflow_hidden()
        .border_1()
        .border_color(theme.border)
        .rounded(theme.radius("md"))
        .children(facts.into_iter().enumerate().map(|(ix, (label, value))| {
            let glyph = match label {
                "uploads.fact.name" => "edit",
                "uploads.fact.version" => "changelog",
                "uploads.fact.author" | "uploads.fact.players" => "users",
                "uploads.fact.uid" => "info",
                "uploads.fact.folder" => "folder",
                "uploads.fact.mapSize" => "maps",
                _ => "download",
            };
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap(theme.space(3))
                .min_w_0()
                .py(px(7.))
                .px(theme.space(3))
                .when(ix > 0, |row| row.border_t_1().border_color(theme.border))
                .when(ix % 2 == 0, |row| row.bg(theme.text.opacity(0.03)))
                .child(
                    div()
                        .flex()
                        .flex_none()
                        .items_center()
                        .gap(px(6.))
                        .text_size(px(11.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme.muted)
                        .child(
                            crate::theme::icon(glyph)
                                .size(px(13.))
                                .text_color(theme.subtle),
                        )
                        .child(t(label).to_uppercase()),
                )
                .child(
                    div()
                        .min_w_0()
                        .text_size(px(12.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_right()
                        .child(value),
                )
        }))
}

/// The facts an author can check before publishing, in reading order, only
/// those that are known (`uploadFacts`): no "Version: N/A" rows.
fn facts(
    request: &UploadRequest,
    state: &faf_domain::state::AppState,
) -> Vec<(&'static str, String)> {
    let mut facts = vec![("uploads.fact.name", request.display_name.clone())];
    let mut push = |label: &'static str, value: Option<String>| {
        if let Some(value) = value.filter(|value| !value.trim().is_empty()) {
            facts.push((label, value));
        }
    };
    match request.kind {
        UploadKind::Mod => {
            let installed = state.mods.installed.iter().find(|record| {
                record
                    .folder_name
                    .eq_ignore_ascii_case(&request.folder_name)
            });
            push(
                "uploads.fact.version",
                installed.map(|record| record.version.clone()),
            );
            push(
                "uploads.fact.author",
                installed.map(|record| record.author.clone()),
            );
            push(
                "uploads.fact.uid",
                installed.map(|record| record.uid.clone()),
            );
        }
        UploadKind::Map => {
            let installed = state
                .maps
                .installed
                .iter()
                .find(|map| map.folder_name.eq_ignore_ascii_case(&request.folder_name));
            push(
                "uploads.fact.version",
                installed.and_then(|map| map.version.clone()),
            );
            push(
                "uploads.fact.mapSize",
                installed
                    .filter(|map| map.width > 0 && map.height > 0)
                    .map(|map| {
                        let (width, height) = (
                            super::super::filters::kilometres(map.width),
                            super::super::filters::kilometres(map.height),
                        );
                        if width == height {
                            t_args("common.kilometres", &[("size", &width)])
                        } else {
                            t_args(
                                "common.kilometresArea",
                                &[("width", &width), ("height", &height)],
                            )
                        }
                    }),
            );
            push(
                "uploads.fact.players",
                installed
                    .filter(|map| map.max_players > 0)
                    .map(|map| map.max_players.to_string()),
            );
        }
    }
    push(
        "uploads.fact.folder",
        Some(
            request
                .source_path
                .clone()
                .unwrap_or_else(|| request.folder_name.clone()),
        ),
    );
    facts
}

#[cfg(test)]
mod tests {
    use super::{facts, presence, Presence};
    use faf_domain::state::{AppState, UploadKind, UploadRequest};

    fn request(rename_to: &str) -> UploadRequest {
        UploadRequest {
            kind: UploadKind::Mod,
            folder_name: "my_mod".into(),
            display_name: "My Mod".into(),
            ranked: false,
            source_path: None,
            rename_to: rename_to.into(),
        }
    }

    #[test]
    fn presence_and_facts_say_only_what_is_known() {
        let state = AppState::default();
        // A rename is always a new entry; an empty catalogue says nothing.
        assert_eq!(presence(&request("Other Mod"), &state), Presence::New);
        assert_eq!(presence(&request(""), &state), Presence::Unknown);
        // Nothing installed under that folder: the name and folder only.
        assert_eq!(
            facts(&request(""), &state),
            vec![
                ("uploads.fact.name", "My Mod".to_owned()),
                ("uploads.fact.folder", "my_mod".to_owned()),
            ]
        );
    }
}
