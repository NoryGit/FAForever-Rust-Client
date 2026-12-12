//! Design tokens, read from the web client's `tokens.css` so both frontends
//! share one palette, plus the client's icon assets ([`icons`]). A theme is a
//! `[data-theme='...']` block in `tokens.css`; `forgeDark` is `:root`. Views
//! use [`Tokens`] only, never literal colours.

pub mod icons;

use std::collections::HashMap;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use faf_domain::state::{Theme as DomainTheme, UiDensity};
use gpui_kit::*;

pub use icons::{icon, star};

const TOKENS_CSS: &str = include_str!("../../ui/src/design-system/tokens.css");

/// Body font size for [`UiDensity::Comfortable`], matching `html, body` in
/// `ui/src/styles.css`.
pub const COMFORTABLE_FONT_SIZE: f32 = 14.0;
/// Body font size for [`UiDensity::Compact`], matching
/// `html[data-density="compact"]` in `ui/src/styles.css`.
pub const COMPACT_FONT_SIZE: f32 = 13.0;
/// Monospace font size for [`UiDensity::Comfortable`].
pub const COMFORTABLE_MONO_FONT_SIZE: f32 = 13.0;
/// Monospace font size for [`UiDensity::Compact`].
pub const COMPACT_MONO_FONT_SIZE: f32 = 12.0;

/// Virtual family name GPUI maps to the operating system's UI font.
const SYSTEM_UI_FONT: &str = ".SystemUIFont";

/// Monospace fallbacks tried in order when none of a theme's `--font-mono`
/// entries is installed on the host.
const PLATFORM_MONO_FALLBACKS: &[&str] = if cfg!(target_os = "macos") {
    &["Menlo", "Monaco", "Courier New"]
} else if cfg!(target_os = "windows") {
    &["Consolas", "Cascadia Mono", "Cascadia Code", "Courier New"]
} else {
    &[
        "DejaVu Sans Mono",
        "Liberation Mono",
        "Noto Sans Mono",
        "Ubuntu Mono",
    ]
};

/// Base body text size for a [`UiDensity`].
pub fn base_font_size(density: UiDensity) -> Pixels {
    match density {
        UiDensity::Comfortable => px(COMFORTABLE_FONT_SIZE),
        UiDensity::Compact => px(COMPACT_FONT_SIZE),
    }
}

/// Monospace text size for a [`UiDensity`].
pub fn mono_font_size(density: UiDensity) -> Pixels {
    match density {
        UiDensity::Comfortable => px(COMFORTABLE_MONO_FONT_SIZE),
        UiDensity::Compact => px(COMPACT_MONO_FONT_SIZE),
    }
}

/// The CSS `data-theme` name for a persisted [`faf_domain::state::Theme`].
/// Exhaustive so adding a theme variant in `faf-domain` is caught at compile time.
pub fn theme_name(theme: DomainTheme) -> &'static str {
    match theme {
        DomainTheme::ForgeDark => "forgeDark",
        DomainTheme::ForgeLight => "forgeLight",
        DomainTheme::JavaClient => "javaClient",
        DomainTheme::PythonClient => "pythonClient",
    }
}

#[derive(Clone, Debug)]
pub struct Tokens {
    pub bg: Hsla,
    pub sidebar: Hsla,
    pub surface: Hsla,
    pub surface_raised: Hsla,
    pub surface_hover: Hsla,
    pub border: Hsla,
    pub border_strong: Hsla,
    pub text: Hsla,
    pub muted: Hsla,
    pub subtle: Hsla,
    pub accent: Hsla,
    pub accent_contrast: Hsla,
    pub ok: Hsla,
    pub warn: Hsla,
    pub error: Hsla,
    /// Every `--color-*` of the theme by name without the prefix, for the
    /// feature colours (factions, leagues, charts, unit types, events).
    colors: Arc<HashMap<String, Hsla>>,
    /// Every `--space-*` and `--radius-*` length in pixels, by full name
    /// without the dashes (`"space-2"`, `"radius-md"`).
    lengths: Arc<HashMap<String, f32>>,
    /// Cached spacing steps (`--space-1`..=`--space-4`) for zero-allocation lookup.
    spaces: [Option<f32>; 4],
    /// Cached corner radii (`sm`, `md`, `lg`, `xl`, `pill`) for zero-allocation lookup.
    radii: [Option<f32>; 5],
    /// Active interface density (`Comfortable` = 14 px, `Compact` = 13 px).
    pub density: UiDensity,
    /// Whether reduced motion is active (`settings.appearance.reduce_motion`).
    pub reduce_motion: bool,
    /// Base body font size for the active density.
    pub font_size: Pixels,
    /// Monospace font size for the active density.
    pub mono_font_size: Pixels,
    /// Resolved UI font family from the theme's `--font-sans` stack.
    pub font_family: SharedString,
    /// Resolved monospace font family from the theme's `--font-mono` stack.
    pub mono_font_family: SharedString,
    /// Parsed CSS family stack from `--font-sans`.
    font_sans_stack: Arc<Vec<String>>,
    /// Parsed CSS family stack from `--font-mono`.
    font_mono_stack: Arc<Vec<String>>,
    /// Theme saturation (0.0..=1.0) for generated chat nickname colours (`--chat-nick-saturation`).
    pub chat_nick_saturation: f32,
    /// Theme lightness (0.0..=1.0) for generated chat nickname colours (`--chat-nick-lightness`).
    pub chat_nick_lightness: f32,
}

impl Global for Tokens {}

/// The main window's width in pixels, for the web client's `vw` lengths and
/// `@media (max-width: ...)` rules in views that have no window at hand. The
/// shell keeps it current.
#[derive(Clone, Copy, Default, PartialEq)]
pub struct MainWindowWidth(pub f32);

impl Global for MainWindowWidth {}

/// The main window's width, or 1600 px before the shell has rendered.
pub fn window_width(cx: &App) -> f32 {
    cx.try_global::<MainWindowWidth>()
        .map_or(1600., |width| width.0)
}

/// `.content-inner`'s padding: 28 px, 22 px at 900 px and below.
pub fn page_padding(cx: &App) -> Pixels {
    if window_width(cx) <= 900. {
        px(22.)
    } else {
        px(28.)
    }
}

impl Tokens {
    /// The tokens of one persisted [`faf_domain::state::Theme`].
    pub fn for_theme(theme: DomainTheme) -> Self {
        Self::load(theme_name(theme))
    }

    /// The tokens of one theme: `forgeDark` (`:root`) or a `data-theme` name.
    /// Variables a theme leaves out fall back to `:root`, as in CSS.
    pub fn load(theme: &str) -> Self {
        let vars = theme_vars(theme);
        let color = |name: &str| {
            resolve_color(&vars, name).unwrap_or_else(|| {
                tracing::warn!(name, "design token missing or unreadable");
                hsla(0.0, 0.0, 0.5, 1.0)
            })
        };
        let lengths: HashMap<String, f32> = vars
            .iter()
            .filter_map(|(name, value)| {
                let name = name.strip_prefix("--")?;
                if !(name.starts_with("space-") || name.starts_with("radius-")) {
                    return None;
                }
                Some((
                    name.to_string(),
                    value.strip_suffix("px")?.trim().parse().ok()?,
                ))
            })
            .collect();
        let spaces = [
            lengths.get("space-1").copied(),
            lengths.get("space-2").copied(),
            lengths.get("space-3").copied(),
            lengths.get("space-4").copied(),
        ];
        let radii = [
            lengths.get("radius-sm").copied(),
            lengths.get("radius-md").copied(),
            lengths.get("radius-lg").copied(),
            lengths.get("radius-xl").copied(),
            lengths.get("radius-pill").copied(),
        ];
        Self {
            bg: color("--color-bg"),
            sidebar: color("--color-sidebar"),
            surface: color("--color-surface"),
            surface_raised: color("--color-surface-raised"),
            surface_hover: color("--color-surface-hover"),
            border: color("--color-border"),
            border_strong: color("--color-border-strong"),
            text: color("--color-text"),
            muted: color("--color-muted"),
            subtle: color("--color-subtle"),
            accent: color("--color-accent"),
            accent_contrast: color("--color-accent-contrast"),
            ok: color("--color-ok"),
            warn: color("--color-warn"),
            error: color("--color-error"),
            colors: Arc::new(
                vars.keys()
                    .filter_map(|full| {
                        let name = full.strip_prefix("--color-")?;
                        Some((name.to_string(), resolve_color(&vars, full)?))
                    })
                    .collect(),
            ),
            lengths: Arc::new(lengths),
            spaces,
            radii,
            density: UiDensity::Comfortable,
            reduce_motion: false,
            font_size: base_font_size(UiDensity::Comfortable),
            mono_font_size: mono_font_size(UiDensity::Comfortable),
            font_family: SharedString::from(SYSTEM_UI_FONT),
            mono_font_family: SharedString::from(SYSTEM_UI_FONT),
            font_sans_stack: Arc::new(
                vars.get("--font-sans")
                    .map(|raw| parse_font_stack(raw))
                    .unwrap_or_default(),
            ),
            font_mono_stack: Arc::new(
                vars.get("--font-mono")
                    .map(|raw| parse_font_stack(raw))
                    .unwrap_or_default(),
            ),
            chat_nick_saturation: vars
                .get("--chat-nick-saturation")
                .and_then(|raw| parse_percent(raw))
                .unwrap_or(0.45),
            chat_nick_lightness: vars
                .get("--chat-nick-lightness")
                .and_then(|raw| parse_percent(raw))
                .unwrap_or(0.68),
        }
    }

    /// Set the interface density (`Comfortable` = 14 px, `Compact` = 13 px)
    /// before installing.
    pub fn with_density(mut self, density: UiDensity) -> Self {
        self.density = density;
        self.font_size = base_font_size(density);
        self.mono_font_size = mono_font_size(density);
        self
    }

    /// Set the reduced-motion preference before installing.
    pub fn with_reduce_motion(mut self, reduce_motion: bool) -> Self {
        self.reduce_motion = reduce_motion;
        self
    }

    /// Parsed `--font-sans` CSS family stack for this theme.
    #[cfg(test)]
    pub fn font_sans_stack(&self) -> &[String] {
        &self.font_sans_stack
    }

    /// Parsed `--font-mono` CSS family stack for this theme.
    #[cfg(test)]
    pub fn font_mono_stack(&self) -> &[String] {
        &self.font_mono_stack
    }

    /// A theme colour by its `tokens.css` name without `--color-`, such as
    /// `"faction-uef"` or `"chart-3"`. Grey, with a warning, if missing.
    pub fn color(&self, name: &str) -> Hsla {
        self.colors.get(name).copied().unwrap_or_else(|| {
            tracing::warn!(name, "colour token missing");
            hsla(0.0, 0.0, 0.5, 1.0)
        })
    }

    /// A nickname's own colour with Settings, Chat, "Colour names" on: the
    /// golden-ratio hue spread of `nickHue` in `ui/src/shared/nameColorsUtil.ts`
    /// with this theme's `--chat-nick-saturation` and `--chat-nick-lightness`.
    pub fn nick_color(&self, name: &str) -> Hsla {
        let hash = name.encode_utf16().fold(0u32, |hash, unit| {
            hash.wrapping_mul(31).wrapping_add(u32::from(unit))
        });
        let golden = 0.618_033_988_749_895_f64;
        let hue =
            ((((f64::from(hash) / f64::from(u32::MAX)) + golden) % 1.0) * 360.0).round() / 360.0;
        hsla(
            hue as f32,
            self.chat_nick_saturation,
            self.chat_nick_lightness,
            1.0,
        )
    }

    /// A spacing step, `--space-1` to `--space-4` (4 to 16 px).
    pub fn space(&self, step: u8) -> Pixels {
        if let Some(value) = step
            .checked_sub(1)
            .and_then(|ix| self.spaces.get(ix as usize).copied().flatten())
        {
            return px(value);
        }
        px(self.length(&format!("space-{step}")))
    }

    /// A corner radius: `"sm"`, `"md"`, `"lg"`, `"xl"` or `"pill"`.
    pub fn radius(&self, size: &str) -> Pixels {
        let cached = match size {
            "sm" => self.radii[0],
            "md" => self.radii[1],
            "lg" => self.radii[2],
            "xl" => self.radii[3],
            "pill" => self.radii[4],
            _ => None,
        };
        if let Some(value) = cached {
            return px(value);
        }
        px(self.length(&format!("radius-{size}")))
    }

    /// `--shadow-popover`, the one shadow every theme gives hover cards,
    /// menus and pop-ups: `0 16px 48px rgba(0,0,0,.32), 0 2px 8px rgba(0,0,0,.22)`.
    pub fn popover_shadow(&self) -> Vec<BoxShadow> {
        let layer = |y: f32, blur: f32, alpha: f32| BoxShadow {
            color: hsla(0., 0., 0., alpha),
            offset: point(px(0.), px(y)),
            blur_radius: px(blur),
            spread_radius: px(0.),
            inset: false,
        };
        vec![layer(16., 48., 0.32), layer(2., 8., 0.22)]
    }

    /// `--shadow-sm`: `0 1px 2px rgba(0,0,0,.2)`.
    pub fn shadow_small(&self) -> Vec<BoxShadow> {
        vec![BoxShadow {
            color: hsla(0., 0., 0., 0.2),
            offset: point(px(0.), px(1.)),
            blur_radius: px(2.),
            spread_radius: px(0.),
            inset: false,
        }]
    }

    /// `--shadow-md`: `0 4px 16px rgba(0,0,0,.4)`.
    pub fn shadow_medium(&self) -> Vec<BoxShadow> {
        vec![BoxShadow {
            color: hsla(0., 0., 0., 0.4),
            offset: point(px(0.), px(4.)),
            blur_radius: px(16.),
            spread_radius: px(0.),
            inset: false,
        }]
    }

    fn length(&self, name: &str) -> f32 {
        self.lengths.get(name).copied().unwrap_or_else(|| {
            tracing::warn!(name, "length token missing");
            0.0
        })
    }

    /// Whether this is a dark theme, read from its background so a new
    /// `[data-theme]` block needs no list of names here.
    pub fn is_dark(&self) -> bool {
        self.bg.l < 0.5
    }

    /// Install as the global palette, align GPUI Component's own colours and
    /// corner radii with it, and redraw every open window.
    ///
    /// Goes through `Theme::update`, not `Theme::global_mut`: GPUI Component
    /// keeps every colour twice (`colors` and the `tokens` its buttons paint
    /// from, such as `button_primary`), and GPUI Base keeps a projection of
    /// its own (`tokens.colors.ring` and `.selection`, which `SelectableText`
    /// paints). Only `update` reconciles all three and schedules a full window
    /// refresh.
    pub fn install(mut self, cx: &mut App) {
        use gpui_kit::component::{Theme, ThemeMode};

        let mode = if self.is_dark() {
            ThemeMode::Dark
        } else {
            ThemeMode::Light
        };
        let installed = installed_font_names(cx);
        let font_family = resolve_font_stack(&self.font_sans_stack, installed, FontKind::Sans);
        let mono_font_family = resolve_font_stack(&self.font_mono_stack, installed, FontKind::Mono);
        self.font_family = font_family.clone();
        self.mono_font_family = mono_font_family.clone();

        let radius_md = self.radius("md");
        let radius_lg = self.radius("lg");
        let font_size = self.font_size;
        let mono_font_size = self.mono_font_size;
        let reduce_motion = self.reduce_motion;
        let motion = motion_tokens(reduce_motion);
        let palette = self.clone();

        // Update GPUI's app-wide reduced-motion flag (animations, animated
        // images/SVGs, Base transitions/springs/presence).
        cx.set_reduce_motion(reduce_motion);

        // Install our global first so any observer or redraw triggered by
        // `Theme::change` / `Theme::update` already reads the new palette.
        cx.set_global(self);

        // `gpui_kit::init` leaves GPUI Component in its light mode. Load the
        // matching mode first, so the colours set below land on a palette of
        // the same brightness; `change` replaces colours, hence two steps.
        Theme::change(mode, None, cx);
        Theme::update(cx, |theme| {
            theme.font_family = font_family;
            theme.font_size = font_size;
            theme.mono_font_family = mono_font_family;
            theme.mono_font_size = mono_font_size;
            theme.motion = motion;
            theme.background = palette.bg;
            theme.foreground = palette.text;
            theme.border = palette.border_strong;
            theme.input = palette.border_strong;
            theme.muted = palette.surface_raised;
            theme.muted_foreground = palette.muted;
            theme.accent = palette.surface_hover;
            theme.accent_foreground = palette.text;
            theme.secondary = palette.surface;
            theme.secondary_hover = palette.surface_hover;
            theme.secondary_active = palette.surface_raised;
            theme.secondary_foreground = palette.text;
            theme.button = palette.surface;
            theme.button_hover = palette.surface_hover;
            theme.button_active = palette.surface_raised;
            theme.button_foreground = palette.text;
            theme.button_secondary = palette.surface;
            theme.button_secondary_hover = palette.surface_hover;
            theme.button_secondary_active = palette.surface_raised;
            theme.button_secondary_foreground = palette.text;
            theme.colors.list = palette.bg;
            theme.list_even = palette.surface;
            theme.list_head = palette.surface;
            theme.list_active = palette.surface_raised;
            theme.list_active_border = palette.border_strong;
            theme.list_hover = palette.surface_hover;
            theme.table = palette.bg;
            theme.table_even = palette.surface;
            theme.table_head = palette.surface;
            theme.table_head_foreground = palette.muted;
            theme.table_hover = palette.surface_hover;
            theme.table_active = palette.surface_raised;
            theme.table_active_border = palette.border_strong;
            theme.table_row_border = palette.border;
            theme.sidebar = palette.sidebar;
            theme.sidebar_border = palette.border;
            theme.sidebar_foreground = palette.text;
            theme.sidebar_accent = palette.surface_raised;
            theme.sidebar_accent_foreground = palette.text;
            // The neutral accent for primary actions, as in the web client.
            theme.primary = palette.accent;
            theme.primary_hover = palette.accent.opacity(PRIMARY_HOVER_OPACITY);
            theme.primary_active = palette.accent;
            theme.primary_foreground = palette.accent_contrast;
            // `.btn-primary` in `ui/src/styles.css`: accent fill, contrast
            // text, 0.88 opacity on hover.
            theme.button_primary = palette.accent;
            theme.button_primary_hover = palette.accent.opacity(PRIMARY_HOVER_OPACITY);
            theme.button_primary_active = palette.accent;
            theme.button_primary_foreground = palette.accent_contrast;
            theme.link = palette.accent;
            theme.link_hover = palette.accent.opacity(PRIMARY_HOVER_OPACITY);
            theme.link_active = palette.accent;
            // The keyboard focus ring: the web client outlines a focused
            // input in `--color-accent` and a focused button in
            // `--color-text`, which are the same colour in both forge themes.
            theme.ring = palette.accent;
            // Slider handles and filled track in the accent, as the web range
            // slider's are.
            theme.slider_bar = palette.accent;
            theme.slider_thumb = palette.accent;
            theme.progress_bar = palette.accent;
            // Switches: unchecked track lifted off the raised surface so the
            // contrast thumb stays legible in both dark and light themes.
            theme.switch = palette.surface_raised.blend(palette.text.opacity(0.18));
            theme.switch_thumb = palette.accent_contrast;
            // Scrollbars match `::-webkit-scrollbar-*` in `ui/src/styles.css`:
            // transparent track, `--color-border-strong` thumb, `--color-muted` on hover.
            theme.scrollbar = gpui_kit::transparent_black();
            theme.scrollbar_thumb = palette.border_strong;
            theme.scrollbar_thumb_hover = palette.muted;
            theme.caret = palette.text;
            // `::selection` in `ui/src/styles.css` is a solid accent with
            // contrast text. GPUI paints the selection under the glyphs and
            // cannot recolour them, so it gets a translucent accent instead.
            theme.selection = palette.accent.opacity(SELECTION_OPACITY);
            theme.popover = palette.surface_raised;
            theme.popover_foreground = palette.text;
            theme.group_box = palette.surface;
            theme.group_box_foreground = palette.text;
            theme.accordion = palette.surface;
            theme.skeleton = palette.surface_raised;
            theme.description_list_label = palette.surface_raised;
            theme.description_list_label_foreground = palette.muted;
            theme.tab = gpui_kit::transparent_black();
            theme.tab_active = palette.surface;
            theme.tab_active_foreground = palette.text;
            theme.tab_bar = palette.surface_raised;
            theme.tab_bar_segmented = palette.surface_raised;
            theme.tab_foreground = palette.muted;
            theme.table_foot = palette.surface;
            theme.table_foot_foreground = palette.muted;
            theme.sidebar_primary = palette.accent;
            theme.sidebar_primary_foreground = palette.accent_contrast;
            theme.drag_border = palette.accent;
            theme.drop_target = palette.accent.opacity(0.2);
            theme.list_highlight_foreground = palette.accent;
            theme.title_bar = palette.sidebar;
            theme.title_bar_border = palette.border;
            theme.status_bar = palette.bg;
            theme.status_bar_border = palette.border;
            theme.window_border = palette.border;
            // `.modal-backdrop` in `ui/src/design-system/modal.css`, the same in
            // every theme. The kit dims behind the topmost dialog only, so a
            // dialog opened over another dims that one as well.
            theme.overlay = hsla(0., 0., 0., MODAL_BACKDROP_OPACITY);
            let error_text = palette.color("error-text");
            let warn_text = palette.color("warn-text");
            let ok_text = palette.color("ok-text");
            theme.danger = palette.error;
            theme.danger_hover = palette.error.opacity(PRIMARY_HOVER_OPACITY);
            theme.danger_active = palette.error;
            theme.danger_foreground = palette.accent_contrast;
            // `.btn-danger` in `ui/src/design-system/modal.css`: tinted fill
            // with `--color-error-text` so it stays readable in dark and light.
            theme.button_danger = palette.error.opacity(0.14);
            theme.button_danger_hover = palette.error.opacity(0.22);
            theme.button_danger_active = palette.error.opacity(0.28);
            theme.button_danger_foreground = error_text;
            theme.warning = palette.warn;
            theme.warning_hover = palette.warn.opacity(PRIMARY_HOVER_OPACITY);
            theme.warning_active = palette.warn;
            theme.warning_foreground = palette.accent_contrast;
            theme.button_warning = palette.warn.opacity(0.14);
            theme.button_warning_hover = palette.warn.opacity(0.22);
            theme.button_warning_active = palette.warn.opacity(0.28);
            theme.button_warning_foreground = warn_text;
            theme.success = palette.ok;
            theme.success_hover = palette.ok.opacity(PRIMARY_HOVER_OPACITY);
            theme.success_active = palette.ok;
            theme.success_foreground = palette.accent_contrast;
            theme.button_success = palette.ok.opacity(0.14);
            theme.button_success_hover = palette.ok.opacity(0.22);
            theme.button_success_active = palette.ok.opacity(0.28);
            theme.button_success_foreground = ok_text;
            theme.info = palette.accent;
            theme.info_hover = palette.accent.opacity(PRIMARY_HOVER_OPACITY);
            theme.info_active = palette.accent;
            theme.info_foreground = palette.accent_contrast;
            theme.button_info = palette.accent.opacity(0.14);
            theme.button_info_hover = palette.accent.opacity(0.22);
            theme.button_info_active = palette.accent.opacity(0.28);
            theme.button_info_foreground = palette.accent;
            theme.chart_1 = palette.color("chart-1");
            theme.chart_2 = palette.color("chart-2");
            theme.chart_3 = palette.color("chart-3");
            theme.chart_4 = palette.color("chart-4");
            theme.chart_5 = palette.color("chart-5");
            theme.chart_grid = palette.border;
            theme.chart_bullish = palette.ok;
            theme.chart_bearish = palette.error;
            theme.radius = radius_md;
            theme.radius_lg = radius_lg;
        });

        // Keep our global font families in step if GPUI Component's
        // `resolve_default_font` mapped `.SystemUIFont` to a concrete family.
        let (resolved_sans, resolved_mono) = {
            let theme = Theme::global(cx);
            (theme.font_family.clone(), theme.mono_font_family.clone())
        };
        let tokens = cx.global_mut::<Tokens>();
        tokens.font_family = resolved_sans;
        tokens.mono_font_family = resolved_mono;
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FontKind {
    Sans,
    Mono,
}

/// Parse a CSS comma-separated `font-family` list into unquoted family names.
fn parse_font_stack(raw: &str) -> Vec<String> {
    raw.split(',')
        .map(|entry| entry.trim().trim_matches('\'').trim_matches('"').trim())
        .filter(|entry| !entry.is_empty())
        .map(str::to_string)
        .collect()
}

fn is_generic_sans(name: &str) -> bool {
    matches!(
        name.to_ascii_lowercase().as_str(),
        "ui-sans-serif" | "system-ui" | "-apple-system" | "blinkmacsystemfont" | "sans-serif"
    )
}

fn is_generic_mono(name: &str) -> bool {
    matches!(
        name.to_ascii_lowercase().as_str(),
        "monospace" | "ui-monospace"
    )
}

fn find_installed<'a>(candidate: &str, installed: &'a [String]) -> Option<&'a str> {
    installed
        .iter()
        .find(|name| name.eq_ignore_ascii_case(candidate))
        .map(String::as_str)
}

/// Pick the first family in `stack` that is installed on this machine, matching
/// CSS fallback order without passing an uninstalled family name to GPUI.
fn resolve_font_stack(stack: &[String], installed: &[String], kind: FontKind) -> SharedString {
    if installed.is_empty() {
        return SharedString::from(SYSTEM_UI_FONT);
    }
    match kind {
        FontKind::Sans => {
            for candidate in stack {
                if is_generic_sans(candidate) {
                    return SharedString::from(SYSTEM_UI_FONT);
                }
                if let Some(exact) = find_installed(candidate, installed) {
                    return SharedString::from(exact.to_string());
                }
            }
            SharedString::from(SYSTEM_UI_FONT)
        }
        FontKind::Mono => {
            for candidate in stack {
                if is_generic_mono(candidate) {
                    break;
                }
                if let Some(exact) = find_installed(candidate, installed) {
                    return SharedString::from(exact.to_string());
                }
            }
            for fallback in PLATFORM_MONO_FALLBACKS {
                if let Some(exact) = find_installed(fallback, installed) {
                    return SharedString::from(exact.to_string());
                }
            }
            SharedString::from(SYSTEM_UI_FONT)
        }
    }
}

/// System font family names, queried once per process.
fn installed_font_names(cx: &App) -> &'static [String] {
    static NAMES: OnceLock<Vec<String>> = OnceLock::new();
    NAMES.get_or_init(|| cx.text_system().all_font_names())
}

/// GPUI Component motion tokens for normal vs reduced motion.
fn motion_tokens(reduce_motion: bool) -> gpui_kit::component::MotionTokens {
    let mut motion = gpui_kit::component::MotionTokens::default();
    if reduce_motion {
        motion.duration_instant = Duration::ZERO;
        motion.duration_fast = Duration::ZERO;
        motion.duration_normal = Duration::ZERO;
        motion.duration_slow = Duration::ZERO;
        motion.spring_control = gpui_kit::base::Spring::new(Duration::ZERO).with_travel(false);
        motion.spring_move = gpui_kit::base::Spring::new(Duration::ZERO)
            .with_damping(0.85)
            .with_epsilon(0.1)
            .with_travel(false);
        motion.distance_short = rems(0.0);
        motion.distance_medium = rems(0.0);
    }
    motion
}

/// `.btn-primary:hover` in `ui/src/styles.css`.
const PRIMARY_HOVER_OPACITY: f32 = 0.88;

/// `.modal-backdrop` in `ui/src/design-system/modal.css`: black at 0.68. The
/// web also blurs what lies behind; GPUI cannot.
const MODAL_BACKDROP_OPACITY: f32 = 0.68;

/// Strong enough to tell a selection from a hovered row (`--color-surface-hover`),
/// light enough to keep text on it readable in both forge themes.
const SELECTION_OPACITY: f32 = 0.3;

/// The variables of one theme: `:root`, overridden by the theme's own block.
/// `tokens.css` writes the selectors as `[data-theme='name']` (double quotes
/// are accepted as a fallback).
fn theme_vars(theme: &str) -> HashMap<String, String> {
    let mut vars = block(TOKENS_CSS, ":root {");
    if theme != "forgeDark" {
        let mut overrides = block(TOKENS_CSS, &format!("[data-theme='{theme}']"));
        if overrides.is_empty() {
            overrides = block(TOKENS_CSS, &format!("[data-theme=\"{theme}\"]"));
        }
        vars.extend(overrides);
    }
    vars
}

/// The `--name: value` declarations of the first block whose selector starts
/// with `selector`. Comments are skipped, so a selector quoted in the file's
/// header comment does not count.
fn block(css: &str, selector: &str) -> HashMap<String, String> {
    let mut vars = HashMap::new();
    let css = strip_comments(css);
    let Some(start) = css.find(selector) else {
        return vars;
    };
    let Some(open) = css[start..].find('{') else {
        return vars;
    };
    let body_start = start + open + 1;
    let Some(close) = css[body_start..].find('}') else {
        return vars;
    };
    for declaration in css[body_start..body_start + close].split(';') {
        if let Some((name, value)) = declaration.split_once(':') {
            let name = name.trim();
            if name.starts_with("--") {
                vars.insert(name.to_string(), value.trim().to_string());
            }
        }
    }
    vars
}

fn strip_comments(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find("/*") {
        out.push_str(&rest[..start]);
        rest = match rest[start..].find("*/") {
            Some(end) => &rest[start + end + 2..],
            None => "",
        };
    }
    out.push_str(rest);
    out
}

/// The colour of variable `name`, following `var(--other)` aliases (and a
/// `var(--x, fallback)` fallback) a few levels deep, as CSS does.
fn resolve_color(vars: &HashMap<String, String>, name: &str) -> Option<Hsla> {
    let mut value = vars.get(name)?.as_str();
    for _ in 0..8 {
        let Some(inner) = value
            .trim()
            .strip_prefix("var(")
            .and_then(|v| v.strip_suffix(')'))
        else {
            return parse_color(value);
        };
        let (target, fallback) = match inner.split_once(',') {
            Some((target, fallback)) => (target.trim(), Some(fallback.trim())),
            None => (inner.trim(), None),
        };
        value = match (vars.get(target), fallback) {
            (Some(next), _) => next.as_str(),
            (None, Some(fallback)) => fallback,
            (None, None) => return None,
        };
    }
    None
}

/// Parse a CSS percentage such as `"45%"` into `0.0..=1.0`.
fn parse_percent(value: &str) -> Option<f32> {
    let number: f32 = value.trim().strip_suffix('%')?.trim().parse().ok()?;
    Some((number / 100.0).clamp(0.0, 1.0))
}

/// `#rgb`, `#rrggbb`, `#rrggbbaa` and `rgba(r, g, b, a)`.
fn parse_color(value: &str) -> Option<Hsla> {
    let value = value.trim();
    if let Some(hex) = value.strip_prefix('#') {
        let expanded: String = match hex.len() {
            3 => hex.chars().flat_map(|c| [c, c]).collect(),
            6 | 8 => hex.to_string(),
            _ => return None,
        };
        let channel = |i: usize| u8::from_str_radix(&expanded[i..i + 2], 16).ok();
        let alpha = if expanded.len() == 8 {
            channel(6)?
        } else {
            255
        };
        return Some(
            Rgba {
                r: channel(0)? as f32 / 255.0,
                g: channel(2)? as f32 / 255.0,
                b: channel(4)? as f32 / 255.0,
                a: alpha as f32 / 255.0,
            }
            .into(),
        );
    }
    let inner = value
        .strip_prefix("rgba(")
        .or_else(|| value.strip_prefix("rgb("))?
        .strip_suffix(')')?;
    let parts: Vec<f32> = inner
        .split(',')
        .map(|part| part.trim().parse().ok())
        .collect::<Option<_>>()?;
    let (r, g, b) = (*parts.first()?, *parts.get(1)?, *parts.get(2)?);
    let a = parts.get(3).copied().unwrap_or(1.0);
    Some(
        Rgba {
            r: r / 255.0,
            g: g / 255.0,
            b: b / 255.0,
            a,
        }
        .into(),
    )
}

/// The palette installed by [`Tokens::install`].
/// A `#rrggbb` colour from the settings; empty or malformed means none.
pub fn hex_color(value: &str) -> Option<Hsla> {
    let hex = value.strip_prefix('#').filter(|hex| hex.len() == 6)?;
    u32::from_str_radix(hex, 16)
        .ok()
        .map(|value| rgb(value).into())
}

pub fn tokens(cx: &App) -> &Tokens {
    cx.global::<Tokens>()
}

/// The `tokens.css` colour (without `--color-`) of a faction number as the
/// services send it: 1 UEF, 2 Aeon, 3 Cybran, 4 Seraphim, anything else muted.
pub fn faction_color_token(faction: impl Into<i32>) -> &'static str {
    match faction.into() {
        1 => "faction-uef",
        2 => "faction-aeon",
        3 => "faction-cybran",
        4 => "faction-seraphim",
        _ => "muted",
    }
}

#[cfg(test)]
mod tests {
    // Not `super::*`: GPUI's glob export includes a `test` macro that would
    // shadow the built-in `#[test]`.
    use std::time::Duration;

    use faf_domain::state::{Theme as DomainTheme, UiDensity};
    use gpui_kit::{px, rems, SharedString};

    use super::{
        base_font_size, block, mono_font_size, motion_tokens, parse_color, parse_font_stack,
        resolve_font_stack, theme_name, theme_vars, FontKind, Tokens, TOKENS_CSS,
    };

    const ALL_THEMES: [DomainTheme; 4] = [
        DomainTheme::ForgeDark,
        DomainTheme::ForgeLight,
        DomainTheme::JavaClient,
        DomainTheme::PythonClient,
    ];

    #[test]
    fn feature_colours_and_lengths_are_reachable_by_name() {
        let tokens = Tokens::load("forgeDark");
        for name in [
            "faction-uef",
            "league-gold",
            "chart-1",
            "unit-air",
            "friend",
            "foe",
        ] {
            assert!(tokens.colors.contains_key(name), "{name} missing");
        }
        assert_eq!(tokens.lengths.get("space-2"), Some(&8.0));
        assert_eq!(tokens.lengths.get("radius-md"), Some(&8.0));
    }

    /// A colour asked for by a name `tokens.css` does not define draws grey
    /// and only logs a warning, so a typo or a renamed token goes unseen.
    #[test]
    fn every_colour_the_views_name_exists_in_each_theme() {
        let mut names = std::collections::BTreeSet::new();
        let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        collect_colour_names(&src, &mut names);
        for faction in 0..=5 {
            names.insert(super::faction_color_token(faction).to_string());
        }
        assert!(names.len() > 10, "the scan found only {names:?}");
        for theme in ALL_THEMES {
            let tokens = Tokens::for_theme(theme);
            let missing: Vec<&String> = names
                .iter()
                .filter(|name| !tokens.colors.contains_key(name.as_str()))
                .collect();
            assert!(missing.is_empty(), "{theme:?} lacks {missing:?}");
        }
    }

    /// Every colour named by a string literal in a `.color` call in the Rust
    /// files under `dir`.
    fn collect_colour_names(dir: &std::path::Path, names: &mut std::collections::BTreeSet<String>) {
        const CALL: &str = ".color(\"";
        for entry in std::fs::read_dir(dir).expect("source folder") {
            let path = entry.expect("source entry").path();
            if path.is_dir() {
                collect_colour_names(&path, names);
                continue;
            }
            if path.extension().is_none_or(|ext| ext != "rs") {
                continue;
            }
            let text = std::fs::read_to_string(&path).expect("source file");
            for (at, _) in text.match_indices(CALL) {
                let rest = &text[at + CALL.len()..];
                let Some(end) = rest.find("\")") else {
                    continue;
                };
                let name = &rest[..end];
                if !name.is_empty()
                    && name
                        .bytes()
                        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
                {
                    names.insert(name.to_string());
                }
            }
        }
    }

    #[test]
    fn themes_report_their_brightness_and_distinct_palettes() {
        let dark = Tokens::for_theme(DomainTheme::ForgeDark);
        let light = Tokens::for_theme(DomainTheme::ForgeLight);
        let java = Tokens::for_theme(DomainTheme::JavaClient);
        let python = Tokens::for_theme(DomainTheme::PythonClient);

        assert!(dark.is_dark());
        assert!(!light.is_dark());
        assert!(java.is_dark());
        assert!(python.is_dark());

        assert_ne!(dark.bg, light.bg);
        assert_ne!(dark.bg, java.bg);
        assert_ne!(dark.bg, python.bg);
        assert_ne!(java.accent, python.accent);

        assert_eq!(dark.radius("md"), px(8.0));
        assert_eq!(java.radius("md"), px(6.0));
        assert_eq!(python.radius("md"), px(2.0));
        assert_eq!(python.radius("pill"), px(3.0));
    }

    #[test]
    fn theme_name_matches_serde_and_every_data_theme_block_exists() {
        for theme in ALL_THEMES {
            let name = theme_name(theme);
            let serialized = serde_json::to_value(theme)
                .ok()
                .and_then(|v| v.as_str().map(str::to_string))
                .expect("Theme serializes as camelCase string");
            assert_eq!(name, serialized);
            if theme != DomainTheme::ForgeDark {
                let own = block(TOKENS_CSS, &format!("[data-theme='{name}']"));
                assert!(own.contains_key("--color-bg"), "{name} block not found");
            }
        }
    }

    #[test]
    fn every_color_token_resolves_in_every_theme() {
        let root_color_keys: Vec<String> = theme_vars("forgeDark")
            .into_keys()
            .filter(|name| name.starts_with("--color-"))
            .collect();
        assert!(!root_color_keys.is_empty());

        for theme in ALL_THEMES {
            let name = theme_name(theme);
            let loaded = Tokens::for_theme(theme);
            for full_key in &root_color_keys {
                let short = full_key.strip_prefix("--color-").unwrap();
                assert!(
                    loaded.colors.contains_key(short),
                    "{name}: {full_key} failed to resolve"
                );
            }
            // Aliases must resolve against the theme's own overrides, not :root.
            assert_eq!(loaded.color("friend"), loaded.ok);
            assert_eq!(loaded.color("foe"), loaded.error);
        }
    }

    #[test]
    fn colours_parse_in_each_notation() {
        assert!(parse_color("#fff").is_some());
        assert!(parse_color("#171718").is_some());
        assert!(parse_color("rgba(255, 255, 255, 0.08)").is_some());
        assert!(parse_color("var(--x)").is_none());
    }

    #[test]
    fn density_sets_expected_base_and_mono_sizes() {
        assert_eq!(base_font_size(UiDensity::Comfortable), px(14.0));
        assert_eq!(base_font_size(UiDensity::Compact), px(13.0));
        assert_eq!(mono_font_size(UiDensity::Comfortable), px(13.0));
        assert_eq!(mono_font_size(UiDensity::Compact), px(12.0));

        let comfortable = Tokens::for_theme(DomainTheme::ForgeDark);
        assert_eq!(comfortable.density, UiDensity::Comfortable);
        assert_eq!(comfortable.font_size, px(14.0));
        assert_eq!(comfortable.mono_font_size, px(13.0));

        let compact = comfortable.with_density(UiDensity::Compact);
        assert_eq!(compact.density, UiDensity::Compact);
        assert_eq!(compact.font_size, px(13.0));
        assert_eq!(compact.mono_font_size, px(12.0));
    }

    #[test]
    fn every_theme_parses_sans_and_mono_font_stacks() {
        let dark = Tokens::for_theme(DomainTheme::ForgeDark);
        let light = Tokens::for_theme(DomainTheme::ForgeLight);
        let java = Tokens::for_theme(DomainTheme::JavaClient);
        let python = Tokens::for_theme(DomainTheme::PythonClient);

        assert_eq!(
            dark.font_sans_stack().first().map(String::as_str),
            Some("Inter")
        );
        assert_eq!(
            dark.font_mono_stack().first().map(String::as_str),
            Some("SFMono-Regular")
        );
        assert_eq!(light.font_sans_stack(), dark.font_sans_stack());
        assert_eq!(light.font_mono_stack(), dark.font_mono_stack());

        assert_eq!(
            java.font_sans_stack().first().map(String::as_str),
            Some("Roboto")
        );
        assert_eq!(
            java.font_mono_stack().first().map(String::as_str),
            Some("Roboto Mono")
        );

        assert_eq!(
            python.font_sans_stack().first().map(String::as_str),
            Some("Segoe UI")
        );
        assert_eq!(
            python.font_mono_stack().first().map(String::as_str),
            Some("Cascadia Code")
        );
    }

    #[test]
    fn font_stack_resolution_picks_first_installed_or_safe_fallback() {
        let stack = parse_font_stack(
            "Inter, ui-sans-serif, -apple-system, BlinkMacSystemFont, 'Segoe UI', sans-serif",
        );
        let with_inter = vec!["Segoe UI".to_string(), "Inter".to_string()];
        assert_eq!(
            resolve_font_stack(&stack, &with_inter, FontKind::Sans),
            SharedString::from("Inter")
        );

        // Without Inter, hits `ui-sans-serif` and maps to GPUI's `.SystemUIFont`.
        let without_inter = vec!["Segoe UI".to_string()];
        assert_eq!(
            resolve_font_stack(&stack, &without_inter, FontKind::Sans),
            SharedString::from(".SystemUIFont")
        );

        // Java theme prefers Roboto, falls back to Segoe UI when installed.
        let java_sans = parse_font_stack("'Roboto', 'Segoe UI', system-ui, sans-serif");
        assert_eq!(
            resolve_font_stack(&java_sans, &without_inter, FontKind::Sans),
            SharedString::from("Segoe UI")
        );

        // Monospace picks first installed entry, else platform mono fallback.
        let java_mono = parse_font_stack("'Roboto Mono', 'JetBrains Mono', monospace");
        let with_jb = vec!["JetBrains Mono".to_string(), "Consolas".to_string()];
        assert_eq!(
            resolve_font_stack(&java_mono, &with_jb, FontKind::Mono),
            SharedString::from("JetBrains Mono")
        );
        let with_consolas = vec!["Consolas".to_string(), "Courier New".to_string()];
        assert_eq!(
            resolve_font_stack(&java_mono, &with_consolas, FontKind::Mono),
            SharedString::from(if cfg!(target_os = "windows") {
                "Consolas"
            } else {
                "Courier New"
            })
        );
        // Empty installed list never returns an unverified family name.
        assert_eq!(
            resolve_font_stack(&java_mono, &[], FontKind::Mono),
            SharedString::from(".SystemUIFont")
        );
    }

    #[test]
    fn reduce_motion_zeroes_motion_tokens_and_restores_defaults() {
        let normal = motion_tokens(false);
        assert!(normal.duration_fast > Duration::ZERO);
        assert!(normal.duration_normal > Duration::ZERO);
        assert!(normal.duration_slow > Duration::ZERO);

        let reduced = motion_tokens(true);
        assert_eq!(reduced.duration_instant, Duration::ZERO);
        assert_eq!(reduced.duration_fast, Duration::ZERO);
        assert_eq!(reduced.duration_normal, Duration::ZERO);
        assert_eq!(reduced.duration_slow, Duration::ZERO);
        assert_eq!(reduced.distance_short, rems(0.0));
        assert_eq!(reduced.distance_medium, rems(0.0));
    }

    #[test]
    fn every_theme_parses_chat_nick_saturation_and_lightness() {
        let dark = Tokens::for_theme(DomainTheme::ForgeDark);
        let light = Tokens::for_theme(DomainTheme::ForgeLight);
        let java = Tokens::for_theme(DomainTheme::JavaClient);
        let python = Tokens::for_theme(DomainTheme::PythonClient);

        assert!((dark.chat_nick_saturation - 0.45).abs() < 0.001);
        assert!((dark.chat_nick_lightness - 0.68).abs() < 0.001);
        assert!((light.chat_nick_saturation - 0.55).abs() < 0.001);
        assert!((light.chat_nick_lightness - 0.38).abs() < 0.001);
        assert!((java.chat_nick_saturation - 0.60).abs() < 0.001);
        assert!((java.chat_nick_lightness - 0.70).abs() < 0.001);
        assert!((python.chat_nick_saturation - 0.65).abs() < 0.001);
        assert!((python.chat_nick_lightness - 0.66).abs() < 0.001);
    }
}
