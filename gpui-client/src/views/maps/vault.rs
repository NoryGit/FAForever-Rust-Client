//! Shared search layout and virtual results for the three native vaults.

pub(in crate::views) mod report;
pub(in crate::views) mod reviews;
pub(in crate::views) mod uploads;

use std::ops::Range;

use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::{Disableable, Selectable, Sizable};
use gpui_kit::prelude::*;
use gpui_kit::*;

use crate::i18n::{t, t_args};
use crate::theme::tokens;

/// The web `.btn`'s `min-height`.
const CONTROL_HEIGHT: Pixels = px(32.);
/// The search panel's inputs and its submit button (`.search-panel-submit`).
const FIELD_HEIGHT: Pixels = px(34.);
/// Nine page buttons at once, matching `MAX_PAGE_INDICATORS` in `Pagination.tsx`.
pub(in crate::views) const MAX_PAGE_INDICATORS: u32 = 9;

/// "Upload map" or "Upload mod" from disk, at the end of a vault's section row
/// (`openUploadFromDisk` in `UploadDialog.tsx`): pick the folder to publish,
/// starting in the client's own maps or mods folder, then the publish dialog.
pub(in crate::views) fn upload_from_disk_button<V: 'static>(
    core: &Entity<crate::core::Core>,
    kind: faf_domain::state::UploadKind,
    cx: &mut Context<V>,
) -> Button {
    use faf_domain::state::{UploadKind, UploadRequest};

    let map = kind == UploadKind::Map;
    let core = core.clone();
    button(
        if map {
            "maps-upload-from-disk"
        } else {
            "mods-upload-from-disk"
        },
        if map {
            "maps.view.uploadFromDisk"
        } else {
            "mods.view.uploadFromDisk"
        },
    )
    .ghost()
    // Quiet until pointed at, as the web header action (`.maps-header-action`).
    .text_color(crate::theme::tokens(cx).muted)
    .icon(crate::theme::icon("upload").size(px(15.)))
    .on_click(cx.listener(move |_, _, window, cx| {
        let start = faf_app::infra::client_folder(if map { "maps" } else { "mods" })
            .map(|folder| folder.to_string_lossy().into_owned())
            .unwrap_or_default();
        let pick = crate::file_picker::Pick::folder(t(if map {
            "uploads.pick.map"
        } else {
            "uploads.pick.mod"
        }))
        .starting_at(&start);
        let core = core.clone();
        crate::file_picker::pick(pick, window, cx, move |_, path, window, cx| {
            let Some(folder_name) = path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .filter(|name| !name.is_empty())
            else {
                return;
            };
            uploads::open(
                &core,
                UploadRequest {
                    kind,
                    display_name: folder_name.clone(),
                    folder_name,
                    ranked: false,
                    source_path: Some(path.to_string_lossy().into_owned()),
                    rename_to: String::new(),
                },
                window,
                cx,
            );
        });
    }))
}

/// The least height the results keep, in a window too short to give them the
/// whole page.
const MIN_BODY_HEIGHT: f32 = 320.;

/// A vault page: the section row and the search panel above the results, as
/// one page that scrolls like the web workspace. The results take the whole
/// height of the page, so scrolling down first moves the search panel out of
/// view and then scrolls the results; scrolling up brings the results back
/// to their top before the search panel returns. `results_at_top` says
/// whether the results' own list is at its top.
pub(in crate::views) fn page(
    source: impl IntoElement,
    search: impl IntoElement,
    body: impl IntoElement,
    scroll: &ScrollHandle,
    results_at_top: impl Fn() -> bool + 'static,
    cx: &App,
) -> Div {
    let theme = tokens(cx);
    let page = div()
        .id("vault-page")
        .track_scroll(scroll)
        .size_full()
        .min_w_0()
        .min_h_0()
        .overflow_hidden()
        .overflow_y_scroll()
        .flex()
        .flex_col()
        .px(crate::theme::page_padding(cx))
        .pb(px(18.))
        .text_size(px(13.))
        // The page's top padding belongs to the header, and the gap below it
        // to the results, so the header leaves nothing behind when it has
        // scrolled away and the results keep their spacing at the top.
        .child(
            div()
                .flex()
                .flex_none()
                .flex_col()
                .pt(crate::theme::page_padding(cx))
                .gap(theme.space(4))
                .child(source)
                .child(search),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .flex_none()
                .h_full()
                .pt(theme.space(3))
                .min_w_0()
                .min_h(px(MIN_BODY_HEIGHT))
                .child(body),
        );
    let scroll = scroll.clone();
    let wheel = canvas(
        |bounds, window, _| window.insert_hitbox(bounds, HitboxBehavior::Normal),
        move |_, hitbox, window, _| {
            let view = window.current_view();
            let line_height = window.line_height();
            window.on_mouse_event(move |event: &ScrollEvent, phase, window, cx| {
                if phase != DispatchPhase::Capture || !hitbox.should_handle_scroll(window) {
                    return;
                }
                let delta = event.delta.pixel_delta(line_height).y;
                let offset = scroll.offset();
                let max = -scroll.max_offset().y;
                if delta < px(0.) && offset.y > max {
                    // Down: the search panel goes first, the results wait.
                    scroll.set_offset(point(offset.x, (offset.y + delta).max(max)));
                    cx.stop_propagation();
                    cx.notify(view);
                } else if delta > px(0.) && offset.y < px(0.) && !results_at_top() {
                    // Up: the results scroll on their own until their top, so
                    // the page's own move in this event is undone.
                    let scroll = scroll.clone();
                    cx.defer(move |cx| {
                        scroll.set_offset(offset);
                        cx.notify(view);
                    });
                }
            });
        },
    )
    .absolute()
    .size_full();
    div()
        .relative()
        .size_full()
        .min_w_0()
        .min_h_0()
        .child(wheel)
        .child(page)
}

/// Whether a virtual list of results shows its first row from the top.
pub(in crate::views) fn list_at_top(list: &ListState) -> impl Fn() -> bool + 'static {
    let list = list.clone();
    move || list.logical_scroll_top() == ListOffset::default()
}

/// Whether a uniform list of results shows its first row from the top.
pub(in crate::views) fn uniform_at_top(
    list: &UniformListScrollHandle,
) -> impl Fn() -> bool + 'static {
    let list = list.clone();
    move || list.0.borrow().base_handle.offset().y >= px(0.)
}

pub(in crate::views) fn source_row(
    children: impl IntoIterator<Item = AnyElement>,
    cx: &App,
) -> Div {
    let theme = tokens(cx);
    div()
        .flex()
        .flex_wrap()
        .items_end()
        .gap(px(4.))
        .border_b_1()
        .border_color(theme.border)
        .children(children)
}

pub(in crate::views) fn source_button(
    id: impl Into<ElementId>,
    key: &str,
    selected: bool,
    cx: &App,
) -> Button {
    let colors = tokens(cx);
    let text = colors.text;
    let color = if selected { text } else { colors.muted };
    let label = t(key);
    // A tab of the web's SectionTabs: 42 px, 14 px sides, 13 px at weight
    // 550, muted until chosen, the text colour's underline under the chosen
    // one. The label is a child so the kit's button text size does not apply.
    crate::controls::button(id)
        .accessibility_label(label.clone())
        .child(
            div()
                .text_size(px(13.))
                .font_weight(FontWeight(550.))
                .text_color(color)
                .child(label),
        )
        .text_color(color)
        .ghost()
        .toggled(selected)
        .h(px(42.))
        .px(px(14.))
        .mb(px(-1.))
        .rounded(px(0.))
        .border_b_2()
        .border_color(if selected { text } else { text.opacity(0.) })
}

pub(in crate::views) fn search_panel(
    primary: Vec<AnyElement>,
    secondary: Vec<AnyElement>,
    advanced: Vec<AnyElement>,
    cx: &App,
) -> Div {
    let theme = tokens(cx);
    let controls = |children: Vec<AnyElement>| {
        div()
            .min_w_0()
            .flex()
            .flex_wrap()
            .items_end()
            .gap(theme.space(2))
            .children(children)
    };
    div()
        .flex_none()
        .min_w_0()
        .flex()
        .flex_col()
        .gap(theme.space(3))
        .p(theme.space(3))
        .bg(theme.surface)
        .border_1()
        .border_color(theme.border)
        .rounded(theme.radius("lg"))
        .child(controls(primary))
        .children((!secondary.is_empty()).then(|| controls(secondary)))
        .children((!advanced.is_empty()).then(|| {
            controls(advanced)
                .border_t_1()
                .border_color(theme.border)
                .pt(theme.space(3))
        }))
}

pub(in crate::views) fn input(
    window: &mut Window,
    cx: &mut App,
    placeholder_key: &str,
    value: impl Into<SharedString>,
) -> Entity<InputState> {
    cx.new(|cx| {
        InputState::new(window, cx)
            .placeholder(t(placeholder_key))
            .default_value(value)
    })
}

pub(in crate::views) fn field(key: &str, control: impl IntoElement, cx: &App) -> Div {
    div()
        .min_w_0()
        .flex()
        .flex_col()
        .gap(px(3.))
        .child(label(key, cx))
        .child(control)
}

/// A search field's label: small capitals in the muted colour
/// (`.search-panel-label`).
pub(in crate::views) fn label(key: &str, cx: &App) -> Div {
    div()
        .text_color(tokens(cx).muted)
        .text_size(px(12.))
        .font_weight(FontWeight::SEMIBOLD)
        .child(t(key).to_uppercase())
}

/// The hairline between the presets and the switches that modify them
/// (`.search-panel-divider`).
pub(in crate::views) fn divider(cx: &App) -> Div {
    div().w(px(1.)).h(px(26.)).mx(px(4.)).bg(tokens(cx).border)
}

/// A search preset: the chosen one in the accent, as the web panel lights
/// it (`.search-panel-secondary > .btn-ghost.active`).
pub(in crate::views) fn preset(id: impl Into<ElementId>, key: &str, selected: bool) -> Button {
    use gpui_kit::component::Selectable;
    button(id, key)
        .selected(selected)
        // The chosen preset is set a step heavier (`.btn-ghost.active`).
        .when(selected, |button| {
            button.primary().font_weight(FontWeight::SEMIBOLD)
        })
}

/// A line of state over the results, as the web `StatusNotice`: a failure is
/// a faintly washed panel with the alert icon and its action at the end; a
/// plain note is quiet text.
pub(in crate::views) fn notice(
    message: String,
    error: bool,
    action: Option<Button>,
    cx: &App,
) -> AnyElement {
    let theme = tokens(cx);
    if !error {
        return div()
            .text_size(px(12.))
            .text_color(theme.muted)
            .child(message)
            .children(action.map(|action| div().pt(theme.space(1)).child(action)))
            .into_any_element();
    }
    div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap_x(theme.space(3))
        .gap_y(theme.space(2))
        .min_h(px(40.))
        .pl(theme.space(3))
        .pr(theme.space(2))
        .py(theme.space(2))
        .text_size(px(13.))
        .text_color(theme.text)
        .bg(theme.surface.blend(theme.error.opacity(0.08)))
        .border_1()
        .border_color(theme.border.blend(theme.error.opacity(0.4)))
        .rounded(theme.radius("md"))
        .child(
            crate::theme::icon("alert")
                .size(px(16.))
                .flex_none()
                .text_color(theme.color("error-text")),
        )
        .child(div().flex_1().min_w_0().child(message))
        .children(action.map(|action| {
            div()
                .flex_none()
                .ml_auto()
                // `.status-notice-actions > button`: 28 px, 12 px text (the kit's
                // extra-small button text).
                .child(action.xsmall().h(px(28.)).px(px(10.)))
        }))
        .into_any_element()
}

/// "Could not load map vault: Map vault is unavailable in offline mode.",
/// as the web's `LoadStatusNotice` words a failure.
pub(in crate::views) fn failure_text(key: &str, reason: &str) -> String {
    format!(
        "{}: {}",
        t(key),
        crate::views::leaderboard::format::plain_error(reason)
    )
}

pub(in crate::views) fn narrow_search(cx: &App) -> bool {
    cx.try_global::<crate::theme::MainWindowWidth>()
        .is_some_and(|width| width.0 <= 700.)
}

/// A select that keeps to its content on wider windows.
pub(in crate::views) fn compact(node: Div, cx: &App) -> Div {
    let narrow = narrow_search(cx);
    node.flex_grow(if narrow { 1. } else { 0. })
        .flex_shrink(1.)
        .flex_basis(px(if narrow { 180. } else { 160. }))
        .max_w(px(220.))
        .min_w_0()
}

/// A search field that uses the spare row width, up to 420 px.
pub(in crate::views) fn grow(node: Div, cx: &App) -> Div {
    node.flex_grow(1.)
        .flex_shrink(1.)
        .flex_basis(px(if narrow_search(cx) { 180. } else { 220. }))
        .max_w(px(420.))
        .min_w_0()
}

pub(in crate::views) fn button(id: impl Into<ElementId>, key: &str) -> Button {
    crate::controls::button(id).h(CONTROL_HEIGHT).label(t(key))
}

/// A search panel's select (`.search-panel-control`): as tall as the inputs
/// beside it, the field's width, its value at 13 px on the field background.
/// The kit sets a button label in its own size, so the value is a child and
/// the name is given separately.
pub(in crate::views) fn field_select(
    id: impl Into<ElementId>,
    value: impl Into<SharedString>,
    cx: &App,
) -> Button {
    let value = value.into();
    let colors = tokens(cx);
    crate::controls::button(id)
        .w_full()
        .h(FIELD_HEIGHT)
        .bg(colors.bg)
        .border_color(colors.border)
        .font_weight(FontWeight::NORMAL)
        .accessibility_label(value.clone())
        .child(div().min_w_0().truncate().text_size(px(13.)).child(value))
        .dropdown_caret(true)
}

/// The trigger of a filter that takes several values, as the web's
/// `MultiSelect`: the summary on the left and the filter mark on the right,
/// where a single select shows its caret. A filter that holds a value has the
/// stronger border, as `.multi-select-trigger.is-active`.
pub(in crate::views) fn field_multi_select(
    id: impl Into<ElementId>,
    value: impl Into<SharedString>,
    active: bool,
    cx: &App,
) -> Button {
    multi_select_trigger(id, value.into(), active, px(13.), cx)
        .w_full()
        .h(FIELD_HEIGHT)
}

/// The same trigger for a toolbar, as `.multi-select.is-inline`: 140 to 220
/// px wide, 32 px tall, 12 px text, with its label beside it rather than
/// above.
pub(in crate::views) fn inline_multi_select(
    id: impl Into<ElementId>,
    value: impl Into<SharedString>,
    active: bool,
    cx: &App,
) -> Button {
    multi_select_trigger(id, value.into(), active, px(12.), cx)
        .min_w(px(140.))
        .max_w(px(220.))
        .h(px(32.))
}

fn multi_select_trigger(
    id: impl Into<ElementId>,
    value: SharedString,
    active: bool,
    text_size: Pixels,
    cx: &App,
) -> Button {
    let colors = tokens(cx);
    crate::controls::button(id)
        .bg(colors.bg)
        .border_color(match active {
            true => colors.border_strong,
            false => colors.border,
        })
        .font_weight(FontWeight::NORMAL)
        .accessibility_label(value.clone())
        .child(
            div()
                .flex()
                .flex_1()
                .min_w_0()
                .items_center()
                .justify_between()
                .gap(colors.space(2))
                .child(div().min_w_0().truncate().text_size(text_size).child(value))
                .child(crate::theme::icon("filter").size(px(13.)).flex_none()),
        )
}

pub(in crate::views) fn submit(id: impl Into<ElementId>) -> Button {
    button(id, "designSystem.searchPanel.search")
        .h(FIELD_HEIGHT)
        .primary()
        .icon(crate::theme::icon("search").size(px(15.)))
}

/// Computes CSS `repeat(auto-fill, minmax(min_card_width, 1fr))` column count
/// and exact card pixel width from the real sidebar width and workspace padding.
pub(in crate::views) fn grid_metrics(
    window: &Window,
    cx: &App,
    reserved: Pixels,
    min_card_width: f32,
    gap: f32,
) -> (usize, Pixels) {
    let rail = crate::shell::rail_width(window, cx);
    let available = (f32::from(window.viewport_size().width)
        - rail
        - 2. * f32::from(crate::theme::page_padding(cx))
        - f32::from(reserved))
    .max(min_card_width);
    let columns = ((available + gap) / (min_card_width + gap)).floor().max(1.) as usize;
    let card_width =
        ((available - gap * (columns.saturating_sub(1) as f32)) / (columns as f32)).max(120.);
    (columns, px(card_width))
}

/// Renders one row of a fixed-height `uniform_list` grid with equal-width cells
/// and invisible filler slots on the last row so tail cards keep the same width.
pub(in crate::views) fn uniform_grid_row(
    columns: usize,
    gap: Pixels,
    children: impl IntoIterator<Item = AnyElement>,
) -> Div {
    let cell = || div().flex_1().min_w_0();
    div()
        .w_full()
        .flex()
        .items_stretch()
        .gap(gap)
        .pb(gap)
        .children(
            children
                .into_iter()
                .map(|child| cell().child(child))
                .chain(std::iter::repeat_with(cell))
                .take(columns.max(1)),
        )
}

/// The sliding window of consecutive page numbers (`getPageItems` in
/// `ui/src/design-system/Pagination.tsx`). Empty when only one page exists.
pub(in crate::views) fn page_items(current: u32, total: u32, max_visible: u32) -> Vec<u32> {
    if total <= 1 || max_visible == 0 {
        return Vec::new();
    }
    if total <= max_visible {
        return (1..=total).collect();
    }
    let half = (max_visible - 1) / 2;
    let start = current
        .saturating_sub(half)
        .max(1)
        .min(total - max_visible + 1);
    (start..start + max_visible).collect()
}

/// Creates the page-jump input for `pager`.
pub(in crate::views) fn pager_input(window: &mut Window, cx: &mut App) -> Entity<InputState> {
    input(window, cx, "designSystem.pagination.goToPlaceholder", "")
}

/// Parses a page number typed into the jump input, clamped to `1..=highest`.
pub(in crate::views) fn parse_jump_page(raw: &str, total_pages: Option<u32>) -> Option<u32> {
    let digits: String = raw.chars().filter(char::is_ascii_digit).collect();
    let entered = digits.parse::<u32>().ok()?;
    let target = entered.max(1);
    Some(match total_pages {
        Some(total) => target.min(total.max(1)),
        None => target,
    })
}

pub(in crate::views) struct PagerSpec<'a> {
    pub id: &'static str,
    pub current_page: u32,
    pub total_pages: Option<u32>,
    pub has_more: bool,
    pub disabled: bool,
    pub jump: &'a Entity<InputState>,
    pub aria_label: String,
}

/// Port of `ui/src/design-system/Pagination.tsx` + `pagination.css`.
/// Supports both known totals (Maps, Mods, Local Replays, Online Replays with
/// totals) and unknown totals driven by `has_more` (filtered Online Replays).
pub(in crate::views) fn pager<V: 'static>(
    spec: PagerSpec<'_>,
    view: WeakEntity<V>,
    on_page: fn(&mut V, u32, &mut Window, &mut Context<V>),
    cx: &App,
) -> Option<AnyElement> {
    let unknown_total = spec.total_pages.is_none();
    let current = spec.current_page.max(1);
    if !unknown_total && spec.total_pages.unwrap_or(0) <= 1 && !spec.has_more {
        return None;
    }
    if unknown_total && current <= 1 && !spec.has_more {
        return None;
    }

    let reach = if spec.has_more {
        current.saturating_add(1)
    } else {
        current
    };
    let effective_total = match spec.total_pages {
        None => reach,
        Some(total) => total.max(reach),
    };
    let items = page_items(current, effective_total, MAX_PAGE_INDICATORS);
    let show_ends = !unknown_total && effective_total > MAX_PAGE_INDICATORS;
    let known_total = spec.total_pages.unwrap_or(1).max(1);

    let colors = tokens(cx).clone();
    let id = spec.id;
    let disabled = spec.disabled;
    let go = move |page: u32| {
        let view = view.clone();
        move |_: &ClickEvent, window: &mut Window, cx: &mut App| {
            let _ = view.update(cx, |this, cx| on_page(this, page, window, cx));
        }
    };
    let last_label = t_args(
        "designSystem.pagination.lastPage",
        &[("page", &known_total.to_string())],
    );

    let nav = div()
        .id(id)
        .role(Role::Navigation)
        .aria_label(spec.aria_label)
        .flex()
        .flex_wrap()
        .items_center()
        .justify_center()
        .gap(colors.space(1))
        .when(unknown_total, |nav| {
            nav.child(
                div()
                    .min_w(px(76.))
                    .text_size(px(12.))
                    .text_color(colors.muted)
                    .text_center()
                    .child(t_args(
                        "designSystem.pagination.page",
                        &[("page", &current.to_string())],
                    )),
            )
        })
        .when(show_ends, |nav| {
            nav.child(
                crate::controls::button((id, 0usize))
                    .ghost()
                    .w(px(36.))
                    .h(px(32.))
                    .px_0()
                    .border_1()
                    .border_color(colors.border)
                    .rounded(colors.radius("md"))
                    .text_color(colors.muted)
                    .accessibility_label(t("designSystem.pagination.firstPage"))
                    .tooltip(t("designSystem.pagination.firstPage"))
                    .disabled(disabled || current <= 1)
                    .child(div().text_size(px(14.)).child("«"))
                    .on_click(go(1)),
            )
        })
        .children(items.into_iter().map(|page| {
            let active = page == current;
            crate::controls::button((id, page as usize + 1))
                .ghost()
                .w(px(36.))
                .h(px(32.))
                .px_0()
                .border_1()
                .border_color(if active {
                    colors.border_strong
                } else {
                    colors.border
                })
                .rounded(colors.radius("md"))
                .when(active, |btn| {
                    btn.bg(colors.surface_raised)
                        .text_color(colors.text)
                        .font_weight(FontWeight::SEMIBOLD)
                })
                .when(!active, |btn| btn.text_color(colors.muted))
                .accessibility_label(t_args(
                    "designSystem.pagination.page",
                    &[("page", &page.to_string())],
                ))
                .selected(active)
                .disabled(disabled && !active)
                .child(div().text_size(px(12.)).child(page.to_string()))
                .on_click(go(page))
        }))
        .when(show_ends, |nav| {
            nav.child(
                crate::controls::button((id, usize::MAX))
                    .ghost()
                    .w(px(36.))
                    .h(px(32.))
                    .px_0()
                    .border_1()
                    .border_color(colors.border)
                    .rounded(colors.radius("md"))
                    .text_color(colors.muted)
                    .accessibility_label(last_label.clone())
                    .tooltip(last_label.clone())
                    .disabled(disabled || current >= known_total)
                    .child(div().text_size(px(14.)).child("»"))
                    .on_click(go(known_total)),
            )
        })
        .child(
            div().w(px(64.)).ml(colors.space(2)).child(
                Input::new(spec.jump)
                    .small()
                    .min_h(px(32.))
                    .bg(colors.bg)
                    .text_size(px(12.))
                    .aria_label(t("designSystem.pagination.goTo")),
            ),
        );

    Some(
        div()
            .flex()
            .w_full()
            .justify_center()
            .pt(px(10.))
            .child(nav)
            .into_any_element(),
    )
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::views) enum TagTone {
    Neutral,
    Ok,
    Accent,
    Danger,
}

/// Uppercase pill tag matching `.map-vault-type` and `.mod-vault-type`.
pub(in crate::views) fn tag_badge(label: impl Into<String>, tone: TagTone, cx: &App) -> Div {
    let colors = tokens(cx);
    let (fg, bg, border) = match tone {
        TagTone::Neutral => (colors.muted, colors.surface_raised, colors.border),
        TagTone::Ok => (
            colors.color("ok-text"),
            colors.ok.opacity(0.12),
            colors.ok.opacity(0.25),
        ),
        TagTone::Accent => (
            colors.text,
            colors.accent.opacity(0.12),
            colors.accent.opacity(0.25),
        ),
        TagTone::Danger => (
            colors.color("error-text"),
            colors.error.opacity(0.12),
            colors.error.opacity(0.30),
        ),
    };
    div()
        .flex_none()
        .px(px(6.))
        .py(px(2.))
        .rounded(colors.radius("sm"))
        .border_1()
        .border_color(border)
        .bg(bg)
        .text_color(fg)
        .text_size(px(11.))
        .font_weight(FontWeight(650.))
        .line_height(relative(1.2))
        .child(label.into().to_uppercase())
}

/// Top-right "Featured" badge over vault card art (`.vault-featured-badge`).
pub(in crate::views) fn featured_badge(label: String, cx: &App) -> Div {
    let colors = tokens(cx);
    div()
        .absolute()
        .top(px(8.))
        .right(px(8.))
        .px(px(8.))
        .py(px(2.))
        .rounded(colors.radius("sm"))
        .border_1()
        .border_color(colors.border)
        .bg(colors.bg.opacity(0.82))
        .text_color(colors.text)
        .text_size(px(11.))
        .font_weight(FontWeight::SEMIBOLD)
        .line_height(relative(1.4))
        .child(label)
}

/// Two-column tinted facts band matching `FactsStrip.tsx` + `facts-strip.css`.
pub(in crate::views) fn facts_strip(groups: Vec<Vec<(String, String, bool)>>, cx: &App) -> Div {
    let colors = tokens(cx);
    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(colors.space(3))
        .py(px(14.))
        .px(colors.space(4))
        .bg(colors.surface.blend(colors.bg.opacity(0.45)))
        .border_t_1()
        .border_b_1()
        .border_color(colors.border)
        .children(groups.into_iter().enumerate().map(|(group_ix, facts)| {
            div()
                .flex()
                .flex_col()
                .gap(colors.space(3))
                .when(group_ix > 0, |node| {
                    node.pt(colors.space(3))
                        .border_t_1()
                        .border_color(colors.border)
                })
                .children(facts.chunks(2).map(|pair| {
                    div()
                        .flex()
                        .items_start()
                        .children(
                            pair.iter()
                                .enumerate()
                                .map(|(col, (label, value, unknown))| {
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .flex()
                                        .flex_col()
                                        .gap(px(3.))
                                        .when(col == 1, |cell| {
                                            cell.pl(colors.space(3))
                                                .border_l_1()
                                                .border_color(colors.border)
                                        })
                                        .when(col == 0, |cell| cell.pr(colors.space(3)))
                                        .child(
                                            div()
                                                .text_size(px(11.))
                                                .font_weight(FontWeight(650.))
                                                .text_color(colors.subtle)
                                                .child(label.to_uppercase()),
                                        )
                                        .child(
                                            div()
                                                .text_size(px(15.))
                                                .font_weight(if *unknown {
                                                    FontWeight::MEDIUM
                                                } else {
                                                    FontWeight::SEMIBOLD
                                                })
                                                .text_color(if *unknown {
                                                    colors.muted
                                                } else {
                                                    colors.text
                                                })
                                                .child(value.clone()),
                                        )
                                }),
                        )
                }))
        }))
}

/// Full-width left-aligned ghost action row in a detail panel
/// (`.map-detail-action-list .btn-ghost` / `.mod-detail-action-list .btn-ghost`).
pub(in crate::views) fn detail_action(
    id: impl Into<ElementId>,
    icon_name: &str,
    label: String,
    danger: bool,
    cx: &App,
) -> Button {
    let colors = tokens(cx);
    let fg = if danger {
        colors.color("error-text")
    } else {
        colors.text
    };
    let icon_fg = if danger { fg } else { colors.muted };
    crate::controls::button(id)
        .ghost()
        .w_full()
        .h(px(34.))
        .px(colors.space(3))
        .justify_start()
        .text_color(fg)
        .accessibility_label(label.clone())
        .child(
            div()
                .flex()
                .items_center()
                .gap(colors.space(2))
                .min_w_0()
                .child(
                    crate::theme::icon(icon_name)
                        .size(px(15.))
                        .flex_none()
                        .text_color(icon_fg),
                )
                .child(div().truncate().text_size(px(13.)).child(label)),
        )
}

/// Square icon-only button for card footers and installed rows (`28px` or `30px`),
/// with optional danger styling for uninstall actions.
pub(in crate::views) fn square_icon_button(
    id: impl Into<ElementId>,
    icon_name: &str,
    size: Pixels,
    danger: bool,
    cx: &App,
) -> Button {
    let colors = tokens(cx);
    let btn = crate::controls::button(id)
        .ghost()
        .w(size)
        .h(size)
        .px_0()
        .rounded(colors.radius("sm"))
        .border_1();
    if danger {
        let err_text = colors.color("error-text");
        btn.border_color(colors.error.opacity(0.45))
            .bg(colors.error.opacity(0.06))
            .text_color(err_text)
            .child(
                crate::theme::icon(icon_name)
                    .size(px(14.))
                    .text_color(err_text),
            )
    } else {
        btn.border_color(colors.border)
            .text_color(colors.muted)
            .child(crate::theme::icon(icon_name).size(px(14.)))
    }
}

pub(in crate::views) struct Grid {
    pub list: ListState,
    columns: usize,
    keys: Vec<String>,
}

impl Default for Grid {
    fn default() -> Self {
        Self {
            list: ListState::new(0, ListAlignment::Top, px(250.)),
            columns: 1,
            keys: Vec::new(),
        }
    }
}

impl Grid {
    pub fn sync(&mut self, columns: usize, keys: impl IntoIterator<Item = String>) {
        let columns = columns.max(1);
        let keys: Vec<_> = keys.into_iter().collect();
        let old_rows = self.keys.chunks(self.columns);
        let new_rows = keys.chunks(columns);
        let old_count = old_rows.len();
        let new_count = new_rows.len();
        let prefix = old_rows
            .clone()
            .zip(new_rows.clone())
            .take_while(|(old, new)| old == new)
            .count();
        let suffix = old_rows
            .rev()
            .zip(new_rows.rev())
            .take(old_count.min(new_count) - prefix)
            .take_while(|(old, new)| old == new)
            .count();
        if old_count == 0 {
            // Rows that fill an empty list start it at the top. A splice would
            // move a scroll position set beforehand (`rewind`, item 0) past
            // the inserted rows, to the end of the list.
            self.list.reset(new_count);
        } else if prefix + suffix < old_count.max(new_count) {
            self.list
                .splice(prefix..old_count - suffix, new_count - prefix - suffix);
        }
        self.columns = columns;
        self.keys = keys;
    }

    pub fn row(&self, index: usize) -> Range<usize> {
        let first = index * self.columns;
        first..(first + self.columns).min(self.keys.len())
    }

    pub fn row_element(&self, children: impl IntoIterator<Item = AnyElement>, cx: &App) -> Div {
        let theme = tokens(cx);
        let cell = || div().flex_1().min_w_0();
        div()
            .w_full()
            .flex()
            .items_stretch()
            .gap(theme.space(2))
            .pb(theme.space(2))
            .children(
                children
                    .into_iter()
                    .map(|child| cell().child(child))
                    .chain(std::iter::repeat_with(cell))
                    .take(self.columns),
            )
    }
}

pub(in crate::views) fn format_bytes(bytes: u32) -> String {
    match bytes {
        0..=1023 => format!("{bytes} B"),
        1024..=1_048_575 => format!("{} KB", (bytes + 512) / 1024),
        1_048_576..=1_073_741_823 => format!("{:.1} MB", f64::from(bytes) / 1_048_576.),
        _ => format!("{:.2} GB", f64::from(bytes) / 1_073_741_824.),
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::{px, ListOffset};

    use super::{page_items, parse_jump_page, Grid, MAX_PAGE_INDICATORS};

    #[test]
    fn vault_grid_splices_rows_and_keeps_the_anchor() {
        let mut grid = Grid::default();
        grid.sync(2, ["a", "b", "c", "d", "e"].map(str::to_owned));
        assert_eq!(grid.list.item_count(), 3);
        assert_eq!(grid.row(2), 4..5);
        grid.list.scroll_to(ListOffset {
            item_ix: 1,
            offset_in_item: px(0.),
        });

        grid.sync(2, ["x", "y", "a", "b", "c", "d", "e"].map(str::to_owned));
        assert_eq!(grid.list.item_count(), 4);
        assert_eq!(grid.list.logical_scroll_top().item_ix, 2);
        assert_eq!(grid.row(3), 6..7);

        grid.sync(3, ["x", "y", "a", "b", "c", "d", "e"].map(str::to_owned));
        assert_eq!(grid.list.item_count(), 3);
        assert_eq!(grid.row(2), 6..7);

        grid.sync(3, []);
        assert_eq!(grid.list.item_count(), 0);
    }

    #[test]
    fn vault_pagination_window_matches_web_component() {
        assert!(page_items(1, 1, MAX_PAGE_INDICATORS).is_empty());
        assert_eq!(page_items(1, 5, MAX_PAGE_INDICATORS), vec![1, 2, 3, 4, 5]);
        assert_eq!(
            page_items(1, 20, MAX_PAGE_INDICATORS),
            (1..=9).collect::<Vec<_>>()
        );
        assert_eq!(
            page_items(10, 20, MAX_PAGE_INDICATORS),
            (6..=14).collect::<Vec<_>>()
        );
        assert_eq!(
            page_items(20, 20, MAX_PAGE_INDICATORS),
            (12..=20).collect::<Vec<_>>()
        );
        assert_eq!(parse_jump_page(" 42 ", Some(20)), Some(20));
        assert_eq!(parse_jump_page("0", Some(20)), Some(1));
        assert_eq!(parse_jump_page("15", None), Some(15));
        assert_eq!(parse_jump_page("abc", Some(20)), None);
    }
}
