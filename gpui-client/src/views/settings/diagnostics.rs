//! Diagnostics (game & client logs viewer) and Map generator debug window panels.
//!
//! Ports `DiagnosticsSettingsSection.tsx` and `MapGeneratorWindowSection` from
//! `DebugWindowsSettingsSection.tsx`.

use std::path::{Path, PathBuf};
use std::rc::Rc;

use faf_domain::protocol::log_analysis::LogIssue;
use faf_domain::state::settings::DebugPreferencesPatch;
use faf_domain::state::SettingsCommand;
use gpui_kit::component::button::ButtonVariants;
use gpui_kit::component::{Sizable, WindowExt};
use gpui_kit::prelude::*;
use gpui_kit::*;

use crate::i18n::{t, t_args};
use crate::theme::Tokens;

use super::controls::{
    open_folder_in_file_manager, open_https_url, plain_error, setting_row, setting_switch,
    settings_group, status_notice, NoticeAction, NoticeTone,
};

const SOUND_DRIVER_HELP_URL: &str =
    "https://forum.faforever.com/topic/4084/solutions-for-snd-error-xact-invalid-arg-xact3dapply-failed";

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum LogKind {
    Game,
    Client,
}

pub struct LogPreview {
    pub file_name: String,
    pub content: SharedString,
    lines: Vec<SharedString>,
    pub issues: Vec<LogIssue>,
}

pub enum DiagnosticOutcome {
    NoLogs,
    Failed {
        reason: String,
        kind: LogKind,
        is_view: bool,
    },
}

#[derive(Default)]
pub struct DiagnosticsUiState {
    pub outcome: Option<DiagnosticOutcome>,
    pub reading: Option<Task<()>>,
}

/// Resolve the log directory for game or client logs: game logs from
/// `faf_app::infra::game_logs::directory()`, client logs from the client log
/// file's folder (`crate::diagnostics`).
pub fn log_directory(kind: LogKind) -> Result<PathBuf, String> {
    match kind {
        LogKind::Game => faf_app::infra::game_logs::directory(),
        LogKind::Client => crate::diagnostics::log_directory(),
    }
}

pub fn open_log_dir(kind: LogKind) -> Result<(), String> {
    let dir = log_directory(kind)?;
    open_folder_in_file_manager(&dir, false)
}

pub fn read_latest_log(kind: LogKind) -> Result<Option<LogPreview>, String> {
    let dir = log_directory(kind)?;
    read_latest_log_in(&dir)
}

fn read_latest_log_in(directory: &Path) -> Result<Option<LogPreview>, String> {
    let Some(path) = std::fs::read_dir(directory)
        .ok()
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "log"))
        .max_by_key(|path| path.metadata().and_then(|m| m.modified()).ok())
    else {
        return Ok(None);
    };
    let (content, issues) = faf_app::infra::game_logs::analyzed_tail(&path, 512 * 1024)?;
    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("diagnostic.log")
        .to_string();
    Ok(Some(LogPreview {
        file_name,
        lines: content.lines().map(SharedString::from).collect(),
        content: content.into(),
        issues,
    }))
}

pub fn open_log_preview_dialog(preview: LogPreview, window: &mut Window, cx: &mut App) {
    if window.has_active_dialog(cx) {
        return;
    }
    let state = ListState::new(preview.lines.len(), ListAlignment::Top, px(400.));
    let lines = Rc::new(preview.lines);
    window.open_dialog(cx, move |dialog, window, cx| {
        let lines = lines.clone();
        let colors = crate::theme::tokens(cx).clone();
        let copy_text = preview.content.clone();
        let width = (f32::from(window.viewport_size().width) - 48.).min(860.);

        let issues_section = (!preview.issues.is_empty()).then(|| {
            let mut list = div().flex().flex_col().gap(colors.space(2));
            for (ix, issue) in preview.issues.iter().enumerate() {
                let (key, help_url) = match issue {
                    LogIssue::GameMinimized => ("log.analysis.gameMinimized", None),
                    LogIssue::SoundDriver => {
                        ("log.analysis.soundDriver", Some(SOUND_DRIVER_HELP_URL))
                    }
                };
                list = list.child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(colors.space(2))
                        .text_size(px(12.))
                        .text_color(colors.muted)
                        .child(t(key))
                        .when_some(help_url, |d, href| {
                            d.child(
                                crate::controls::button(("settings-log-issue-help", ix))
                                    .ghost()
                                    .small()
                                    .label(t("log.analysis.moreInfo"))
                                    .on_click(move |_, _, cx| open_https_url(href, cx)),
                            )
                        }),
                );
            }
            div()
                .id("settings-log-analysis")
                .role(Role::Status)
                .flex()
                .flex_col()
                .gap(colors.space(2))
                .p(colors.space(3))
                .bg(colors.warn.opacity(0.08))
                .border_1()
                .border_color(colors.warn.opacity(0.45))
                .rounded(colors.radius("md"))
                .child(
                    div()
                        .text_size(px(12.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(colors.text)
                        .child(t("log.analysis.heading")),
                )
                .child(list)
        });

        dialog
            .title(preview.file_name.clone())
            .width(px(width))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(colors.space(3))
                    .children(issues_section)
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(colors.muted)
                            .child(t("settings.diagnostics.truncated")),
                    )
                    .child(
                        div()
                            .id("settings-log-modal-body")
                            .aria_label(t_args(
                                "settings.diagnostics.contentsOf",
                                &[("file", &preview.file_name)],
                            ))
                            .h(px(420.))
                            .p(colors.space(3))
                            .bg(colors.bg)
                            .border_1()
                            .border_color(colors.border_strong)
                            .rounded(colors.radius("md"))
                            .text_size(px(11.))
                            .text_color(colors.text)
                            .child(
                                list(state.clone(), move |ix, _, _| {
                                    let line = &lines[ix];
                                    // Keep empty rows at the current font's line height.
                                    let text = if line.is_empty() {
                                        SharedString::from(" ")
                                    } else {
                                        line.clone()
                                    };
                                    div().w_full().child(text).into_any_element()
                                })
                                .size_full(),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .justify_end()
                            .gap(colors.space(2))
                            .child(
                                crate::controls::button("settings-log-copy")
                                    .h(px(32.))
                                    .label(t("settings.diagnostics.copy"))
                                    .on_click(move |_, _, cx| {
                                        cx.write_to_clipboard(ClipboardItem::new_string(
                                            copy_text.to_string(),
                                        ));
                                    }),
                            )
                            .child(
                                crate::controls::button("settings-log-close")
                                    .primary()
                                    .h(px(32.))
                                    .label(t("settings.diagnostics.close"))
                                    .on_click(|_, window, cx| {
                                        window.close_dialog(cx);
                                    }),
                            ),
                    ),
            )
    });
}

pub fn render_diagnostics_panels(
    view: &super::SettingsView,
    colors: &Tokens,
    cx: &mut Context<super::SettingsView>,
) -> Vec<AnyElement> {
    let core = &view.core;
    let debug = &view.settings.debug;

    let mut diag_rows: Vec<AnyElement> = Vec::new();
    diag_rows.push(
        setting_row(
            t("settings.diagnostics.gameLogs"),
            Some(t("settings.diagnostics.gameLogsHint")),
            None,
            None,
            div()
                .flex()
                .items_center()
                .gap(colors.space(2))
                .child(
                    crate::controls::button("settings-diag-game-view")
                        .h(px(32.))
                        .label(t("settings.diagnostics.viewLatest"))
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.view_latest_log(LogKind::Game, window, cx);
                        })),
                )
                .child(
                    crate::controls::button("settings-diag-game-open")
                        .h(px(32.))
                        .label(t("settings.diagnostics.openFolder"))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.open_log_folder(LogKind::Game, cx);
                        })),
                ),
            colors,
        )
        .into_any_element(),
    );

    diag_rows.push(
        setting_row(
            t("settings.diagnostics.clientLogs"),
            Some(t("settings.diagnostics.clientLogsHint")),
            None,
            None,
            div()
                .flex()
                .items_center()
                .gap(colors.space(2))
                .child(
                    crate::controls::button("settings-diag-client-view")
                        .h(px(32.))
                        .label(t("settings.diagnostics.viewLatest"))
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.view_latest_log(LogKind::Client, window, cx);
                        })),
                )
                .child(
                    crate::controls::button("settings-diag-client-open")
                        .h(px(32.))
                        .label(t("settings.diagnostics.openFolder"))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.open_log_folder(LogKind::Client, cx);
                        })),
                ),
            colors,
        )
        .into_any_element(),
    );

    match &view.diagnostics_ui.outcome {
        Some(DiagnosticOutcome::NoLogs) => {
            diag_rows.push(
                div()
                    .id("settings-diag-no-logs")
                    .role(Role::Alert)
                    .py(colors.space(2))
                    .text_size(px(12.))
                    .text_color(colors.color("error-text"))
                    .child(t("settings.diagnostics.noLogs"))
                    .into_any_element(),
            );
        }
        Some(DiagnosticOutcome::Failed {
            reason,
            kind,
            is_view,
        }) => {
            let retry_kind = *kind;
            let retry_view = *is_view;
            let weak = cx.entity().downgrade();
            let retry_cb: NoticeAction = Rc::new(move |window, cx| {
                let _ = weak.update(cx, |this, cx| {
                    if retry_view {
                        this.view_latest_log(retry_kind, window, cx);
                    } else {
                        this.open_log_folder(retry_kind, cx);
                    }
                });
            });
            diag_rows.push(
                div()
                    .py(colors.space(2))
                    .child(status_notice(
                        "settings-diag-failed",
                        NoticeTone::Error,
                        plain_error(reason),
                        Some((t("common.retry"), retry_cb)),
                        colors,
                    ))
                    .into_any_element(),
            );
        }
        None => {}
    }

    let core_mg = core.clone();
    let mapgen_group = settings_group(
        "settings-group-diag-mapgen",
        Some(t("settings.section.debugWindows.title")),
        vec![setting_row(
            t("settings.debug.mapGeneratorWindow"),
            Some(t("settings.debug.mapGeneratorWindowHint")),
            None,
            None,
            setting_switch(
                "settings-debug-mapgen-window",
                debug.map_generator_window,
                false,
                t("settings.debug.mapGeneratorWindow"),
                move |map_generator_window, _, cx| {
                    core_mg.read(cx).dispatch(SettingsCommand::PatchDebug {
                        patch: DebugPreferencesPatch {
                            map_generator_window: Some(map_generator_window),
                            ..Default::default()
                        },
                    });
                },
            ),
            colors,
        )
        .into_any_element()],
        colors,
    );

    vec![
        settings_group("settings-group-diagnostics", None, diag_rows, colors).into_any_element(),
        mapgen_group.into_any_element(),
    ]
}

#[cfg(test)]
mod tests {
    use super::{read_latest_log_in, SharedString};

    #[test]
    fn preview_preserves_blank_lines_and_original_copy_text() {
        let dir = std::env::temp_dir().join(format!("faf-log-preview-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        assert!(read_latest_log_in(&dir).unwrap().is_none());
        let path = dir.join("game.log");
        let text = "first\r\n\r\nlast\n";
        std::fs::write(&path, text).unwrap();
        let preview = read_latest_log_in(&dir).unwrap().unwrap();
        std::fs::remove_file(path).unwrap();
        std::fs::remove_dir(dir).unwrap();
        assert_eq!(preview.content.as_str(), text);
        assert_eq!(
            preview
                .lines
                .iter()
                .map(SharedString::as_str)
                .collect::<Vec<_>>(),
            ["first", "", "last"]
        );
    }
}
