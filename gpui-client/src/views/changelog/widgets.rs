//! Pieces the three Changelog sections share: panels, the empty state, a
//! status notice, a badge, the note's header, list rows, and remembering a
//! list's search the way the filter setting says.

use faf_domain::state::settings::FilterMemory;
use faf_domain::state::{AppState, SettingsCommand};
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::{Disableable, Icon, Sizable};
use gpui_kit::prelude::*;
use gpui_kit::*;

use super::text::plain_error;
use crate::core::Core;
use crate::i18n::t;
use crate::theme::{icon, tokens, Tokens};

/// The release list's width beside the note.
pub const SIDEBAR_WIDTH: f32 = 260.;
/// The window width at or below which the list stacks above the note
/// (`@media (max-width: 900px)` in `changelog.css`).
pub const STACK_BELOW: f32 = 900.;
/// A row in the release lists.
pub const LIST_ROW: f32 = 32.;

/// Whether the release list stacks above the note at this window width.
pub fn is_stacked(window: &Window) -> bool {
    f32::from(window.viewport_size().width) <= STACK_BELOW
}

/// The workspace's width in this window, beside the rail as the shell drew it.
pub fn workspace_width(window: &Window, cx: &App) -> f32 {
    (f32::from(window.viewport_size().width) - crate::shell::rail_width(window, cx)).max(200.)
}

/// A bordered surface, as the web client's `surface-panel`.
pub fn panel(colors: &Tokens) -> Div {
    div()
        .flex()
        .flex_col()
        .min_h_0()
        .min_w_0()
        .overflow_hidden()
        .bg(colors.surface)
        .border_1()
        .border_color(colors.border)
        .rounded(colors.radius("lg"))
}

/// A search field with its accessible label.
pub fn search_field(state: &Entity<InputState>, aria_key: &str, colors: &Tokens) -> Input {
    Input::new(state)
        .small()
        .min_h(px(35.))
        .text_size(px(13.))
        .bg(colors.surface)
        .prefix(icon("search").size(px(14.)).text_color(colors.muted))
        .aria_label(t(aria_key))
}

/// A failure said plainly, with the system's own wording kept as the
/// element's description for a bug report.
pub fn failure_line(id: impl Into<ElementId>, reason: &str, colors: &Tokens) -> Stateful<Div> {
    let plain = plain_error(reason);
    div()
        .id(id)
        .role(Role::Label)
        .aria_label(plain.clone())
        .aria_description(reason.to_string())
        .text_color(colors.muted)
        .child(plain)
}

/// A whole surface with nothing to show: a title, a hint and an action.
pub fn empty_state(
    id: &str,
    title: String,
    hint: Option<AnyElement>,
    action: Option<Button>,
    colors: &Tokens,
) -> AnyElement {
    // The web `EmptyState`: the view's icon, the title at 14 px, the hint
    // small and quiet, the way out as the primary button.
    let glyph = if id.starts_with("units") {
        "units"
    } else {
        "changelog"
    };
    div()
        .id(SharedString::from(format!("{id}-empty")))
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .items_center()
        .justify_center()
        .gap(px(3.))
        .p(colors.space(4))
        .text_color(colors.subtle)
        .child(icon(glyph).size(px(20.)))
        .child(
            div()
                .id(SharedString::from(format!("{id}-empty-title")))
                .role(Role::Heading)
                .aria_level(2)
                .aria_label(title.clone())
                .mt(px(7.))
                .text_size(px(14.))
                .font_weight(FontWeight::BOLD)
                .text_color(colors.text)
                .child(title),
        )
        .when_some(hint, |state, hint| {
            state.child(
                div()
                    .max_w(px(320.))
                    .text_center()
                    .text_size(px(12.))
                    .child(hint),
            )
        })
        .when_some(action, |state, action| {
            state.child(div().mt(colors.space(2)).child(action.primary()))
        })
        .into_any_element()
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    Info,
    Error,
}

/// A notice inside a surface, as the web client's `StatusNotice`.
pub fn notice(
    id: &str,
    tone: Tone,
    text: String,
    detail: Option<String>,
    action: Option<Button>,
    colors: &Tokens,
) -> AnyElement {
    let edge = match tone {
        Tone::Info => colors.border,
        Tone::Error => colors.error,
    };
    div()
        .id(SharedString::from(format!("{id}-notice")))
        .role(if tone == Tone::Error {
            Role::Alert
        } else {
            Role::Status
        })
        .aria_label(text.clone())
        .when_some(detail, |notice, detail| notice.aria_description(detail))
        .flex()
        .flex_wrap()
        .items_center()
        .gap_x(colors.space(3))
        .gap_y(colors.space(2))
        .pl(colors.space(3))
        .pr(colors.space(2))
        .py(colors.space(2))
        .bg(colors.surface)
        .border_1()
        .border_color(edge)
        .rounded(colors.radius("md"))
        .text_size(px(13.))
        .text_color(colors.muted)
        .child(
            icon(if tone == Tone::Error { "alert" } else { "info" })
                .size(px(15.))
                .text_color(if tone == Tone::Error {
                    colors.color("error-text")
                } else {
                    colors.muted
                }),
        )
        // `.status-notice-text` asks for 200 px, so in the narrow list the
        // text takes its own line under the icon, and the action keeps to
        // the right edge (`.status-notice-actions`).
        .child(div().flex_1().flex_basis(px(200.)).min_w_0().child(text))
        .when_some(action, |notice, action| {
            notice.child(div().ml_auto().child(action))
        })
        .into_any_element()
}

/// A small button in a notice or an empty state.
/// The web notice action: 12 px on a 28 px button.
pub fn action_button(id: impl Into<ElementId>, label: String) -> Button {
    crate::controls::button(id)
        .xsmall()
        .h(px(28.))
        .px(px(10.))
        .label(label)
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum BadgeTone {
    Neutral,
    Ok,
    Accent,
}

/// A badge, as the web client's `vault-badge`.
pub fn badge(text: String, tone: BadgeTone, colors: &Tokens) -> Div {
    let (fg, border) = match tone {
        BadgeTone::Neutral => (colors.muted, colors.border),
        BadgeTone::Ok => (colors.color("ok-text"), colors.ok.opacity(0.5)),
        BadgeTone::Accent => (colors.text, colors.border_strong),
    };
    div()
        .flex_none()
        .px(colors.space(2))
        .py(px(1.))
        .rounded(colors.radius("pill"))
        .border_1()
        .border_color(border)
        .text_size(px(11.))
        .text_color(fg)
        .child(text)
}

/// Placeholder bars while a header or a note loads.
pub fn skeleton(widths: &[f32], height: f32, colors: &Tokens) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(colors.space(2))
        .children(widths.iter().map(|width| {
            div()
                .h(px(height))
                .w(relative(*width))
                .rounded(colors.radius("sm"))
                .bg(colors.surface_raised)
        }))
}

/// What a step button does when pressed.
pub type StepAction = Box<dyn Fn(&mut Window, &mut App)>;

/// One step button over the note: newer or older.
pub struct Step {
    pub id: &'static str,
    pub icon: Icon,
    pub label: String,
    pub tooltip: String,
    pub enabled: bool,
}

/// The note's header: title, a line of tags and the date, the newer and
/// older buttons, and the external page.
pub fn note_head(
    title: String,
    meta: Vec<AnyElement>,
    steps: [(Step, StepAction); 2],
    external: (String, Option<String>),
    colors: &Tokens,
) -> AnyElement {
    let (external_label, external_url) = external;
    div()
        .flex()
        .flex_wrap()
        .items_start()
        .gap(colors.space(3))
        .px(px(24.))
        .pt(px(18.))
        .pb(colors.space(4))
        .border_b_1()
        .border_color(colors.border)
        .child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w(px(200.))
                .gap(colors.space(1))
                .child(
                    div()
                        .id("changelog-note-title")
                        .role(Role::Heading)
                        .aria_level(1)
                        .aria_label(title.clone())
                        .text_size(px(20.))
                        .font_weight(FontWeight::BOLD)
                        .text_color(colors.text)
                        .child(title),
                )
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(colors.space(2))
                        .text_size(px(12.))
                        .text_color(colors.muted)
                        .children(meta),
                ),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap(colors.space(2))
                .child(
                    // One framed pair with a hairline between (`.changelog-step`).
                    div()
                        .id("changelog-steps")
                        .role(Role::Group)
                        .flex()
                        .h(px(32.))
                        .overflow_hidden()
                        .border_1()
                        .border_color(colors.border)
                        .rounded(colors.radius("md"))
                        .children(
                            steps
                                .into_iter()
                                .enumerate()
                                .map(|(index, (step, action))| {
                                    crate::controls::button(step.id)
                                        .ghost()
                                        .w(px(32.))
                                        .h_full()
                                        .rounded(px(0.))
                                        .when(index > 0, |button| {
                                            button.border_l_1().border_color(colors.border)
                                        })
                                        .icon(step.icon)
                                        .tooltip(step.tooltip)
                                        .accessibility_label(step.label)
                                        .disabled(!step.enabled)
                                        .on_click(move |_, window, cx| action(window, cx))
                                }),
                        ),
                )
                .child(
                    // `.changelog-external`: a 12 px label, so a child with
                    // its name given separately.
                    crate::controls::button("changelog-external")
                        .outline()
                        .h(px(32.))
                        .icon(icon("external").size(px(14.)))
                        .accessibility_label(external_label.clone())
                        .child(div().text_size(px(12.)).child(external_label.clone()))
                        .tooltip(external_label)
                        .disabled(external_url.is_none())
                        .when_some(external_url, |button, url| {
                            button.on_click(move |_, _, cx| cx.open_url(&url))
                        }),
                ),
        )
        .into_any_element()
}

/// The header's shape while nothing is selected yet, so the reading area
/// does not move down when the first note arrives.
pub fn head_skeleton(colors: &Tokens) -> AnyElement {
    div()
        .px(px(24.))
        .py(colors.space(4))
        .border_b_1()
        .border_color(colors.border)
        .child(div().w(px(320.)).child(skeleton(&[0.7, 0.4], 14., colors)))
        .into_any_element()
}

/// A selectable row in a release list.
pub fn list_row(
    id: SharedString,
    label: String,
    selected: bool,
    focus: &FocusHandle,
    colors: &Tokens,
) -> Stateful<Div> {
    div()
        .id(id)
        .role(Role::ListItem)
        .aria_label(label)
        .aria_selected(selected)
        .track_focus(focus)
        .h(px(LIST_ROW))
        .w_full()
        .flex()
        .items_center()
        .gap(colors.space(2))
        .px(colors.space(2))
        .rounded(colors.radius("sm"))
        .text_size(px(13.))
        .cursor_pointer()
        .border_1()
        .border_color(if selected {
            colors.border_strong
        } else {
            colors.border_strong.opacity(0.)
        })
        .when(selected, |row| row.bg(colors.surface_raised))
        .text_color(if selected { colors.text } else { colors.muted })
        .hover(|row| row.bg(colors.surface_hover).text_color(colors.text))
        .focus_visible(|row| {
            row.bg(colors.surface_hover)
                .border_1()
                .border_color(colors.accent)
        })
}

/// A list's remembered search as stored, read when the list is built. The
/// backend clears stored filters at startup unless the setting keeps them.
pub fn stored_filter(state: &AppState, key: &str) -> Option<serde_json::Value> {
    if state.settings.general.filter_memory == FilterMemory::Never {
        return None;
    }
    state
        .settings
        .browsing
        .remembered_filters
        .get(key)
        .and_then(|raw| serde_json::from_str(raw).ok())
}

// All three searches patch the same remembered_filters map. Batch text
// edits together, keeping filtering synchronous and discrete choices immediate.
#[derive(Default)]
struct PendingFilters {
    edits: std::collections::BTreeMap<String, String>,
    timer: Option<Task<()>>,
}

impl Global for PendingFilters {}

fn filter_patch(
    state: &AppState,
    edits: std::collections::BTreeMap<String, String>,
) -> Option<SettingsCommand> {
    if state.settings.general.filter_memory != FilterMemory::Restart || edits.is_empty() {
        return None;
    }
    Some(SettingsCommand::PatchRememberedFilters {
        changes: edits
            .into_iter()
            .map(|(key, value)| (key, Some(value)))
            .collect(),
    })
}

pub fn flush_filters(core: &Entity<Core>, cx: &mut App) {
    let pending = cx.default_global::<PendingFilters>();
    pending.timer = None;
    let edits = std::mem::take(&mut pending.edits);
    if edits.is_empty() {
        return;
    }
    let save = core
        .read(cx)
        .dispatch_from_state_and_wait(move |state| filter_patch(state, edits).map(Into::into));
    crate::local_save::enqueue_async(cx, async move {
        let _ = save.await;
    });
}

pub fn remember_search(core: &Entity<Core>, key: &str, value: String, cx: &mut App) {
    if !core
        .read(cx)
        .read(|s| s.settings.general.filter_memory == FilterMemory::Restart)
    {
        return;
    }
    let core = core.clone();
    let timer = cx.spawn(async move |cx| {
        cx.background_executor()
            .timer(std::time::Duration::from_millis(200))
            .await;
        cx.update(|cx| flush_filters(&core, cx));
    });
    let pending = cx.default_global::<PendingFilters>();
    pending
        .edits
        .insert(key.to_owned(), serde_json::Value::String(value).to_string());
    pending.timer = Some(timer);
}

pub fn persist_filter(core: &Entity<Core>, key: &str, value: serde_json::Value, cx: &mut App) {
    cx.default_global::<PendingFilters>()
        .edits
        .insert(key.to_owned(), value.to_string());
    flush_filters(core, cx);
}

/// Whether filters are forgotten when a list is left.
pub fn forgets_filters(core: &Entity<Core>, cx: &App) -> bool {
    core.read(cx)
        .read(|state| state.settings.general.filter_memory == FilterMemory::Never)
}

/// The colours a muted secondary line uses.
pub fn muted_line(text: String, cx: &App) -> Div {
    let colors = tokens(cx);
    div()
        .text_size(px(12.))
        .text_color(colors.muted)
        .child(text)
}

#[cfg(test)]
mod tests {
    use super::{filter_patch, AppState, FilterMemory, SettingsCommand};
    use std::collections::BTreeMap;

    #[test]
    fn queued_search_patches_keep_other_filters_and_respect_memory_changes() {
        let mut state = AppState::default();
        state.settings.general.filter_memory = FilterMemory::Restart;
        let edits = BTreeMap::from([("changelog.search".to_string(), r#""last""#.to_string())]);
        let key = "changelog.units.tech";
        state
            .settings
            .browsing
            .remembered_filters
            .insert(key.into(), "2".into());
        let Some(SettingsCommand::PatchRememberedFilters { changes }) =
            filter_patch(&state, edits.clone())
        else {
            panic!("expected a changed search");
        };
        assert!(!changes.contains_key(key));
        assert_eq!(
            changes["changelog.search"].as_ref(),
            Some(&edits["changelog.search"])
        );
        assert!(filter_patch(&state, BTreeMap::new()).is_none());
        state.settings.general.filter_memory = FilterMemory::Never;
        assert!(filter_patch(&state, edits).is_none());
    }
}
