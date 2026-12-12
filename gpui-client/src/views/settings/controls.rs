//! Shared UI primitives, formatting, and OS folder helpers for Settings.

use crate::menu::AccessibleMenu;
use std::path::Path;
use std::rc::Rc;

use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::menu::PopupMenuItem;
use gpui_kit::component::{Disableable, Sizable};
use gpui_kit::prelude::*;
use gpui_kit::*;

use crate::theme::{icon, Tokens};

/// A titled or untitled card holding related setting rows divided by hairlines.
pub fn settings_group(
    id: impl Into<ElementId>,
    title: Option<String>,
    items: Vec<AnyElement>,
    colors: &Tokens,
) -> Stateful<Div> {
    let mut body = div()
        .flex()
        .flex_col()
        .px(colors.space(4))
        .bg(colors.surface)
        .border_1()
        .border_color(colors.border)
        .rounded(colors.radius("lg"));

    let last = items.len().saturating_sub(1);
    for (idx, item) in items.into_iter().enumerate() {
        let wrapper = div()
            .when(idx < last, |d| d.border_b_1().border_color(colors.border))
            .child(item);
        body = body.child(wrapper);
    }

    div()
        .id(id)
        .flex()
        .flex_col()
        .when_some(title, |this, title| {
            this.child(
                div()
                    .mb(colors.space(2))
                    .text_size(px(13.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(colors.text)
                    .child(title),
            )
        })
        .child(body)
}

/// The hint's measure: the web `max-width: 64ch` at 12 px.
const HINT_MEASURE: f32 = 414.;

/// One setting row: label + optional badge/hint/warning on the left, controls
/// right-aligned on the right.
pub fn setting_row(
    label: String,
    hint: Option<String>,
    warning: Option<String>,
    badge: Option<String>,
    control: impl IntoElement,
    colors: &Tokens,
) -> Div {
    let label_line = div()
        .flex()
        .items_center()
        .flex_wrap()
        .gap(colors.space(2))
        .child(
            div()
                .text_size(px(13.))
                .line_height(px(20.))
                .font_weight(FontWeight::MEDIUM)
                .text_color(colors.text)
                .child(label),
        )
        .when_some(badge, |this, badge_text| {
            this.child(experimental_badge(badge_text, colors))
        });

    let copy = div()
        .flex()
        .flex_col()
        .flex_1()
        .min_w_0()
        .gap(colors.space(1))
        .child(label_line)
        .when_some(hint, |this, hint_text| {
            this.child(
                div()
                    .max_w(px(HINT_MEASURE))
                    .text_size(px(12.))
                    .line_height(px(18.))
                    .text_color(colors.muted)
                    .child(hint_text),
            )
        })
        .when_some(warning, |this, warn_text| {
            this.child(
                div()
                    .flex()
                    .items_start()
                    .gap(px(6.))
                    .text_size(px(12.))
                    .text_color(colors.color("warn-text"))
                    .child(
                        div()
                            .flex_none()
                            .pt(px(1.))
                            .child(icon("alert").size(px(14.))),
                    )
                    .child(div().flex_1().min_w_0().child(warn_text)),
            )
        });

    div()
        .flex()
        .items_center()
        .justify_between()
        .gap(px(24.))
        .min_h(px(56.))
        .py(px(12.))
        .child(copy)
        .child(
            div()
                .flex()
                .flex_none()
                .items_center()
                .justify_end()
                .gap(colors.space(2))
                .child(control),
        )
}

/// A padded vertical block inside a settings group.
pub fn setting_block(colors: &Tokens) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(colors.space(2))
        .py(px(14.))
        .min_w_0()
}

/// Experimental uppercase pill badge, 11 px floor.
pub fn experimental_badge(text: String, colors: &Tokens) -> Div {
    div()
        .px(px(6.))
        .py(px(2.))
        .rounded(colors.radius("sm"))
        .bg(colors.warn.opacity(0.12))
        .border_1()
        .border_color(colors.warn.opacity(0.35))
        .text_size(px(11.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(colors.color("warn-text"))
        .child(text.to_uppercase())
}

/// An on/off switch drawn as the web `.switch` (38 by 22): off, a raised
/// track with a strong hairline and a muted thumb; on, the accent with the
/// contrast thumb. GPUI Kit's switch paints one thumb colour for both states,
/// so it could not show the muted thumb.
/// What a switch does when flipped, with the new state.
type SwitchHandler = Rc<dyn Fn(bool, &mut Window, &mut App)>;

#[derive(IntoElement)]
pub struct SettingSwitch {
    id: ElementId,
    checked: bool,
    disabled: bool,
    label: String,
    on_change: SwitchHandler,
}

pub fn setting_switch(
    id: impl Into<ElementId>,
    checked: bool,
    disabled: bool,
    label: String,
    on_change: impl Fn(bool, &mut Window, &mut App) + 'static,
) -> SettingSwitch {
    SettingSwitch {
        id: id.into(),
        checked,
        disabled,
        label,
        on_change: Rc::new(on_change),
    }
}

impl RenderOnce for SettingSwitch {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let colors = crate::theme::tokens(cx).clone();
        let checked = self.checked;
        let disabled = self.disabled;
        let (click, key, a11y) = (
            self.on_change.clone(),
            self.on_change.clone(),
            self.on_change,
        );
        div()
            .id(self.id)
            .role(Role::Switch)
            .aria_label(self.label)
            .aria_toggled(if checked {
                Toggled::True
            } else {
                Toggled::False
            })
            .when(!disabled, |node| node.tab_index(0).cursor_pointer())
            .when(disabled, |node| node.opacity(0.45))
            .flex_none()
            .w(px(38.))
            .h(px(22.))
            .p(px(3.))
            .flex()
            .items_center()
            .when(checked, |node| node.justify_end())
            .rounded_full()
            .border_1()
            .map(|track| {
                if checked {
                    track.bg(colors.accent).border_color(colors.accent)
                } else {
                    track
                        .bg(colors.surface_raised)
                        .border_color(colors.border_strong)
                }
            })
            .focus_visible(|style| style.border_color(colors.text))
            .when(!disabled, |node| {
                node.on_click(move |_, window, cx| click(!checked, window, cx))
                    .on_key_down(move |event: &KeyDownEvent, window, cx| {
                        if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                            key(!checked, window, cx);
                            cx.stop_propagation();
                        }
                    })
                    .on_a11y_action(AccessibleAction::Click, move |_, window, cx| {
                        a11y(!checked, window, cx)
                    })
            })
            .child(div().size(px(14.)).rounded_full().bg(if checked {
                colors.accent_contrast
            } else {
                colors.muted
            }))
    }
}

/// A dropdown choice menu matching `.settings-select` (min-width 220 px).
#[allow(clippy::too_many_arguments)]
pub fn choice_menu<T: PartialEq + Clone + 'static>(
    id: impl Into<ElementId>,
    current_label: String,
    accessible: String,
    choices: Vec<(T, String)>,
    selected: T,
    disabled: bool,
    min_width: f32,
    on_select: impl Fn(T, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let on_select = Rc::new(on_select);
    Button::new(id)
        .min_w(px(min_width))
        .h(px(34.))
        .label(current_label.clone())
        .accessibility_label(format!("{accessible}: {current_label}"))
        .disabled(disabled)
        .dropdown_caret(true)
        .font_weight(FontWeight::NORMAL)
        .accessible_menu(move |menu, _, _| {
            choices.iter().fold(menu, |menu, (choice, text)| {
                let select = on_select.clone();
                let choice = choice.clone();
                let is_selected = choice == selected;
                menu.item(
                    PopupMenuItem::new(text.clone())
                        .checked(is_selected)
                        .on_click(move |_, window, cx| select(choice.clone(), window, cx)),
                )
            })
        })
}

/// A horizontal segmented button group (e.g. Density, Scale, Columns,
/// Sidebar), as the web `.settings-segmented`: a raised strip with a hairline,
/// the choices as quiet text and the chosen one on the hover surface.
pub fn segmented_control<T: PartialEq + Copy + 'static>(
    group_id: &'static str,
    accessible: String,
    options: Vec<(T, String)>,
    selected: T,
    on_select: impl Fn(T, &mut Window, &mut App) + 'static,
    colors: &Tokens,
) -> impl IntoElement {
    let on_select = Rc::new(on_select);
    div()
        .id(group_id)
        .role(Role::Group)
        .aria_label(accessible)
        .flex()
        .flex_wrap()
        .items_center()
        .p(px(2.))
        .bg(colors.surface_raised)
        .border_1()
        .border_color(colors.border)
        .rounded(colors.radius("md"))
        .children(options.into_iter().enumerate().map(|(ix, (value, label))| {
            let active = value == selected;
            let (click, key, a11y) = (on_select.clone(), on_select.clone(), on_select.clone());
            div()
                .id((group_id, ix))
                .role(Role::Button)
                .aria_label(label.clone())
                .aria_toggled(if active {
                    Toggled::True
                } else {
                    Toggled::False
                })
                .tab_index(0)
                .min_h(px(30.))
                .px(px(11.))
                .flex()
                .items_center()
                .text_size(px(14.))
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
                .focus_visible(|style| style.border_1().border_color(colors.accent))
                .on_click(move |_, window, cx| click(value, window, cx))
                .on_key_down(move |event: &KeyDownEvent, window, cx| {
                    if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                        key(value, window, cx);
                        cx.stop_propagation();
                    }
                })
                .on_a11y_action(AccessibleAction::Click, move |_, window, cx| {
                    a11y(value, window, cx)
                })
                .child(label)
        }))
}

/// Compact numeric stepper control for bounded integer settings (`min..=max`).
#[allow(clippy::too_many_arguments)]
pub fn number_stepper(
    id: &'static str,
    value: u32,
    min: u32,
    max: u32,
    step: u32,
    disabled: bool,
    accessible: String,
    on_change: impl Fn(u32, &mut Window, &mut App) + 'static,
    colors: &Tokens,
) -> impl IntoElement {
    let on_change = Rc::new(on_change);
    let dec_cb = on_change.clone();
    let inc_cb = on_change;
    let can_dec = !disabled && value > min;
    let can_inc = !disabled && value < max;
    let dec_val = value.saturating_sub(step).max(min);
    let inc_val = value.saturating_add(step).min(max);

    div()
        .id(id)
        .role(Role::Group)
        .aria_label(format!("{accessible}: {value}"))
        .flex()
        .items_center()
        .gap(px(4.))
        .px(px(4.))
        .h(px(32.))
        .bg(colors.surface_raised)
        .border_1()
        .border_color(colors.border_strong)
        .rounded(colors.radius("sm"))
        .when(disabled, |d| d.opacity(0.45))
        .child(
            Button::new((id, 0usize))
                .small()
                .size(px(24.))
                .ghost()
                .disabled(!can_dec)
                .icon(icon("minus").size(px(13.)))
                .accessibility_label(format!("{accessible} -"))
                .on_click(move |_, window, cx| dec_cb(dec_val, window, cx)),
        )
        .child(
            div()
                .min_w(px(48.))
                .text_center()
                .text_size(px(13.))
                .text_color(colors.text)
                .child(value.to_string()),
        )
        .child(
            Button::new((id, 1usize))
                .small()
                .size(px(24.))
                .ghost()
                .disabled(!can_inc)
                .icon(icon("plus").size(px(13.)))
                .accessibility_label(format!("{accessible} +"))
                .on_click(move |_, window, cx| inc_cb(inc_val, window, cx)),
        )
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum NoticeTone {
    Info,
    Busy,
    Error,
}

/// Callback attached to an inline status notice action button.
pub type NoticeAction = Rc<dyn Fn(&mut Window, &mut App)>;

/// Inline status banner matching `StatusNotice`.
pub fn status_notice(
    id: &'static str,
    tone: NoticeTone,
    message: String,
    action: Option<(String, NoticeAction)>,
    colors: &Tokens,
) -> Stateful<Div> {
    let (border, text, glyph) = match tone {
        NoticeTone::Info => (colors.border_strong, colors.text, "info"),
        NoticeTone::Busy => (colors.border_strong, colors.muted, "refresh"),
        NoticeTone::Error => (colors.error, colors.color("error-text"), "alert"),
    };
    let role = if tone == NoticeTone::Error {
        Role::Alert
    } else {
        Role::Status
    };
    div()
        .id(id)
        .role(role)
        .aria_label(message.clone())
        .flex()
        .items_center()
        .justify_between()
        .gap(colors.space(3))
        .px(colors.space(3))
        .py(colors.space(2))
        .bg(colors.surface_raised)
        .border_1()
        .border_color(border)
        .rounded(colors.radius("md"))
        .child(
            div()
                .flex()
                .items_center()
                .gap(colors.space(2))
                .flex_1()
                .min_w_0()
                .child(
                    div()
                        .flex_none()
                        .text_color(text)
                        .child(icon(glyph).size(px(15.))),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_size(px(12.))
                        .text_color(text)
                        .child(message),
                ),
        )
        .when_some(action, |this, (label, callback)| {
            this.child(
                Button::new((id, 0usize))
                    .small()
                    .h(px(28.))
                    .label(label)
                    .on_click(move |_, window, cx| callback(window, cx)),
            )
        })
}

/// A binary byte count formatted to match `ui/src/shared/format/formatBytes.ts`.
pub fn format_bytes(bytes: f64) -> String {
    if !bytes.is_finite() || bytes <= 0.0 {
        return "0 B".to_string();
    }
    if bytes < 1024.0 {
        return format!("{} B", bytes.round() as u64);
    }
    if bytes < 1024.0 * 1024.0 {
        return format!("{} KB", (bytes / 1024.0).round() as u64);
    }
    if bytes < 1024.0 * 1024.0 * 1024.0 {
        return format!("{:.1} MB", bytes / (1024.0 * 1024.0));
    }
    format!("{:.2} GB", bytes / (1024.0 * 1024.0 * 1024.0))
}

/// Installer size matching `ui/src/shared/format/installerSize.ts`. Empty when 0.
pub fn format_installer_size(bytes: u32) -> String {
    if bytes == 0 {
        return String::new();
    }
    let mb = f64::from(bytes) / (1024.0 * 1024.0);
    if mb >= 1.0 {
        format!("{mb:.1} MB")
    } else {
        let kb = (f64::from(bytes) / 1024.0).round().max(1.0) as u64;
        format!("{kb} KB")
    }
}

pub use crate::errors::plain_error;

/// The local time of an RFC 3339 timestamp with seconds, on the given clock
/// (`18:05:09`, `6:05:09 PM`). Empty when unreadable.
pub fn format_clock_seconds(rfc3339: &str, use_24_hour: bool) -> String {
    crate::datetime::parse_instant(rfc3339)
        .map(|seconds| crate::datetime::clock_with_seconds(seconds, use_24_hour))
        .unwrap_or_default()
}

/// The local time of an RFC 3339 timestamp, on the given clock (`18:05`).
/// Empty when unreadable.
pub fn format_clock(rfc3339: &str, use_24_hour: bool) -> String {
    crate::datetime::parse_instant(rfc3339)
        .map(|seconds| crate::datetime::clock(seconds, use_24_hour))
        .unwrap_or_default()
}

/// The local numeric date and time of an RFC 3339 timestamp
/// (`16.09.2026 18:05`). Empty when unreadable.
pub fn format_short_datetime(rfc3339: &str, use_24_hour: bool) -> String {
    crate::datetime::parse_instant(rfc3339)
        .map(|seconds| crate::datetime::short_date_time_on(seconds, use_24_hour))
        .unwrap_or_default()
}

/// The local numeric date and time of a Unix second (`16.09.2026 18:05`).
pub fn format_unix_short_datetime(seconds: u32, use_24_hour: bool) -> String {
    crate::datetime::short_date_time_on(i64::from(seconds), use_24_hour)
}

/// Validate that a URL is plain HTTPS without embedded credentials before
/// opening it in the system browser.
pub fn open_https_url(url: &str, cx: &mut App) {
    let trimmed = url.trim();
    if let Some(rest) = trimmed.strip_prefix("https://") {
        let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
        if !authority.is_empty() && !authority.contains('@') && !authority.contains(':') {
            cx.open_url(trimmed);
        }
    }
}

/// Open a local folder in the operating system's file manager, or reveal a file
/// in its parent folder when `reveal_file` is true.
pub fn open_folder_in_file_manager(path: &Path, reveal_file: bool) -> Result<(), String> {
    if !reveal_file {
        std::fs::create_dir_all(path)
            .map_err(|error| format!("could not create {}: {error}", path.display()))?;
    } else if !path.exists() {
        return Err(format!(
            "could not reveal {}: file not found",
            path.display()
        ));
    }

    #[cfg(target_os = "windows")]
    {
        let mut command = std::process::Command::new("explorer");
        if reveal_file {
            command.arg("/select,").arg(path);
        } else {
            command.arg(path);
        }
        command
            .spawn()
            .map(|_| ())
            .map_err(|error| format!("could not open {}: {error}", path.display()))
    }

    #[cfg(target_os = "macos")]
    {
        let mut command = std::process::Command::new("open");
        if reveal_file {
            command.arg("-R").arg(path);
        } else {
            command.arg(path);
        }
        command
            .spawn()
            .map(|_| ())
            .map_err(|error| format!("could not open {}: {error}", path.display()))
    }

    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let target = if reveal_file {
            path.parent().unwrap_or(path)
        } else {
            path
        };
        std::process::Command::new("xdg-open")
            .arg(target)
            .spawn()
            .map(|_| ())
            .map_err(|error| format!("could not open {}: {error}", target.display()))
    }
}

/// Last path segment (file name) across Windows and Unix separators.
pub fn file_name_of(path: &str) -> &str {
    path.trim()
        .rsplit(['/', '\\'])
        .next()
        .filter(|part| !part.is_empty())
        .unwrap_or(path)
}

/// Parse `#rrggbb` into `Hsla`.
pub fn parse_hex_color(hex: &str) -> Option<Hsla> {
    let raw = hex.trim().strip_prefix('#')?;
    if raw.len() != 6 || !raw.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let r = u8::from_str_radix(&raw[0..2], 16).ok()?;
    let g = u8::from_str_radix(&raw[2..4], 16).ok()?;
    let b = u8::from_str_radix(&raw[4..6], 16).ok()?;
    Some(
        Rgba {
            r: f32::from(r) / 255.0,
            g: f32::from(g) / 255.0,
            b: f32::from(b) / 255.0,
            a: 1.0,
        }
        .into(),
    )
}

/// Format an `Hsla` color as lowercase `#rrggbb`, matching `faf-domain`'s
/// `normalize_color`.
pub fn hsla_to_hex(color: Hsla) -> String {
    let rgba = Rgba::from(color);
    let ch = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    format!("#{:02x}{:02x}{:02x}", ch(rgba.r), ch(rgba.g), ch(rgba.b))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::rust_2021::test;

    #[test]
    fn formats_bytes_and_installer_sizes() {
        assert_eq!(format_bytes(0.0), "0 B");
        assert_eq!(format_bytes(-5.0), "0 B");
        assert_eq!(format_bytes(512.0), "512 B");
        assert_eq!(format_bytes(2048.0), "2 KB");
        assert_eq!(format_bytes(1.5 * 1024.0 * 1024.0), "1.5 MB");
        assert_eq!(format_bytes(2.25 * 1024.0 * 1024.0 * 1024.0), "2.25 GB");

        assert_eq!(format_installer_size(0), "");
        assert_eq!(format_installer_size(512), "1 KB");
        assert_eq!(format_installer_size(5 * 1024 * 1024), "5.0 MB");
    }

    #[test]
    fn leaves_unreadable_timestamps_empty() {
        assert_eq!(format_clock_seconds("yesterday", true), "");
        assert_eq!(format_clock("", false), "");
        assert!(!format_short_datetime("2026-10-08", true).is_empty());
    }

    #[test]
    fn hex_color_round_trips() {
        let color = parse_hex_color("#87cefa").expect("valid hex");
        assert_eq!(hsla_to_hex(color), "#87cefa");
        assert!(parse_hex_color("not-a-color").is_none());
    }
}
