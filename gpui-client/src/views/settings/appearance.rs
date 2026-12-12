//! Appearance settings panel: Theme picker, Background image & dim, Layout,
//! Hover panels & motion, and Name colors.
//!
//! Ports `AppearanceSettingsSection.tsx`, `ThemePicker.tsx`,
//! `BackgroundSettings.tsx`, and `ChatNameColorSettings.tsx`.

use std::collections::BTreeMap;
use std::path::Path;
use std::rc::Rc;

use faf_domain::state::settings::{
    AppearancePreferencesPatch, BrowsingPreferencesPatch, ChatNameColorsPatch, ChatPreferencesPatch,
};
use faf_domain::state::{
    AppearancePreferences, ChatNameColors, ChatPreferences, SettingsCommand, Theme, UiDensity,
};
use gpui_kit::component::button::ButtonVariants;
use gpui_kit::component::color_picker::{ColorPicker, ColorPickerEvent, ColorPickerState};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::slider::{Slider, SliderEvent, SliderState};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{Disableable, Sizable};
use gpui_kit::prelude::*;
use gpui_kit::*;

use crate::core::Core;
use crate::i18n::{t, t_args};
use crate::theme::{icon, Tokens};

use super::controls::{
    hsla_to_hex, parse_hex_color, plain_error, segmented_control, setting_block, setting_row,
    setting_switch, settings_group, status_notice, NoticeAction, NoticeTone,
};

const DEFAULT_VAULT_PAGE_SIZE: u32 = 36;
const DEFAULT_PICKER_HEX: &str = "#808080";
const COMFORTABLE_TILE_WIDTH: f32 = 340.;

#[derive(Clone, Copy, PartialEq)]
pub(crate) struct TileGridMeasurement {
    width: f32,
    max_columns: u8,
}

impl Global for TileGridMeasurement {}

impl TileGridMeasurement {
    pub(crate) fn new(width: f32, max_columns: u8) -> Self {
        Self {
            width: width.round(),
            max_columns,
        }
    }

    pub(crate) fn changed(self, cx: &App) -> bool {
        self.width > 0. && cx.try_global::<Self>() != Some(&self)
    }

    pub(crate) fn remember(self, cx: &mut App) {
        if self.changed(cx) {
            cx.set_global(self);
        }
    }
}

fn squeezed_tiles(width: f32, columns: u8, gap: f32) -> Option<(u32, u32)> {
    if columns == 0 || width <= 0. {
        return None;
    }
    let columns = f32::from(columns);
    let tile = (width - (columns - 1.) * gap) / columns;
    let fits = ((width + gap) / (COMFORTABLE_TILE_WIDTH + gap))
        .floor()
        .max(1.);
    (tile < COMFORTABLE_TILE_WIDTH).then_some((tile.floor().max(0.) as u32, fits as u32))
}

#[cfg(test)]
#[std::prelude::rust_2021::test]
fn warns_only_when_manual_columns_are_too_narrow() {
    assert_eq!(squeezed_tiles(692., 2, 12.), None);
    assert_eq!(squeezed_tiles(691., 2, 12.), Some((339, 1)));
    assert_eq!(squeezed_tiles(800., 3, 12.), Some((258, 2)));
    assert_eq!(squeezed_tiles(800., 0, 12.), None);
    assert_eq!(squeezed_tiles(0., 3, 12.), None);
}

const THEMES: [(Theme, &str, &str); 4] = [
    (
        Theme::ForgeDark,
        "settings.theme.forgeDark",
        "settings.theme.forgeDarkHint",
    ),
    (
        Theme::ForgeLight,
        "settings.theme.forgeLight",
        "settings.theme.forgeLightHint",
    ),
    (
        Theme::JavaClient,
        "settings.theme.javaClient",
        "settings.theme.javaClientHint",
    ),
    (
        Theme::PythonClient,
        "settings.theme.pythonClient",
        "settings.theme.pythonClientHint",
    ),
];

const UI_SCALES: [u16; 4] = [100, 125, 150, 175];
const VAULT_PAGE_SIZES: [u32; 5] = [24, 36, 60, 96, 150];

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ColorCategory {
    SelfColor,
    Friends,
    Foes,
    Moderators,
    Admins,
    Pings,
}

const COLOR_CATEGORIES: [(ColorCategory, &str, &str); 6] = [
    (
        ColorCategory::SelfColor,
        "settings.nameColors.self",
        "#ffdd00",
    ),
    (
        ColorCategory::Friends,
        "settings.nameColors.friends",
        "#87cefa",
    ),
    (ColorCategory::Foes, "settings.nameColors.foes", "#dc143c"),
    (
        ColorCategory::Moderators,
        "settings.nameColors.moderators",
        "#32cd32",
    ),
    (
        ColorCategory::Admins,
        "settings.nameColors.admins",
        "#ba55d3",
    ),
    (ColorCategory::Pings, "settings.nameColors.pings", "#ff8c00"),
];

impl ColorCategory {
    fn read_from(self, colors: &ChatNameColors) -> &str {
        match self {
            Self::SelfColor => &colors.self_color,
            Self::Friends => &colors.friends,
            Self::Foes => &colors.foes,
            Self::Moderators => &colors.moderators,
            Self::Admins => &colors.admins,
            Self::Pings => &colors.pings,
        }
    }

    fn patch_with(self, hex: String) -> ChatNameColorsPatch {
        let mut patch = ChatNameColorsPatch::default();
        match self {
            Self::SelfColor => patch.self_color = Some(hex),
            Self::Friends => patch.friends = Some(hex),
            Self::Foes => patch.foes = Some(hex),
            Self::Moderators => patch.moderators = Some(hex),
            Self::Admins => patch.admins = Some(hex),
            Self::Pings => patch.pings = Some(hex),
        }
        patch
    }
}

/// Stateful GPUI widget handles owned by `SettingsView` for the Appearance page.
pub struct AppearanceUiState {
    pub bg_path_input: Entity<InputState>,
    pub bg_dim_slider: Entity<SliderState>,
    pub bg_dim_draft: u8,
    pub bg_failure: Option<(String, String)>,
    pub category_pickers: Vec<(ColorCategory, Entity<ColorPickerState>)>,
    pub new_player_input: Entity<InputState>,
    pub new_player_picker: Entity<ColorPickerState>,
    pub new_player_hex: String,
    pub player_pickers: BTreeMap<String, Entity<ColorPickerState>>,
    pub _subscriptions: Vec<Subscription>,
    pub _player_subs: BTreeMap<String, Subscription>,
}

impl AppearanceUiState {
    pub fn new(
        core: Entity<Core>,
        appearance: &AppearancePreferences,
        chat: &ChatPreferences,
        window: &mut Window,
        cx: &mut Context<super::SettingsView>,
    ) -> Self {
        let bg_path_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(t("settings.appearance.backgroundPickTitle"))
        });
        let bg_dim_slider = cx.new(|_| {
            SliderState::new()
                .min(0.0)
                .max(90.0)
                .step(5.0)
                .default_value(f32::from(appearance.background_dim))
        });

        let mut subs = Vec::new();
        let core_dim = core.clone();
        subs.push(cx.subscribe(
            &bg_dim_slider,
            move |this, _, event: &SliderEvent, cx| match *event {
                SliderEvent::Change(val) => {
                    this.appearance_ui.bg_dim_draft = val.end().round().clamp(0.0, 90.0) as u8;
                    cx.notify();
                }
                SliderEvent::Release(val) => {
                    let dim = val.end().round().clamp(0.0, 90.0) as u8;
                    this.appearance_ui.bg_dim_draft = dim;
                    core_dim
                        .read(cx)
                        .dispatch(SettingsCommand::PatchAppearance {
                            patch: AppearancePreferencesPatch {
                                background_dim: Some(dim),
                                ..Default::default()
                            },
                        });
                    cx.notify();
                }
            },
        ));
        subs.push(cx.subscribe_in(
            &bg_path_input,
            window,
            |this, input, event: &InputEvent, window, cx| match event {
                InputEvent::Change => cx.notify(),
                InputEvent::PressEnter { .. }
                    if input.update(cx, |state, cx| {
                        state.marked_text_range(window, cx).is_none()
                    }) =>
                {
                    this.import_background_from_input(window, cx);
                }
                _ => {}
            },
        ));

        let mut category_pickers = Vec::with_capacity(COLOR_CATEGORIES.len());
        for (cat, _, _) in COLOR_CATEGORIES {
            let current = cat.read_from(&chat.name_colors);
            let initial = parse_hex_color(current)
                .or_else(|| parse_hex_color(DEFAULT_PICKER_HEX))
                .unwrap_or_else(gpui_kit::black);
            let picker = cx.new(|cx| ColorPickerState::new(window, cx).default_value(initial));
            let core_cat = core.clone();
            subs.push(
                cx.subscribe(&picker, move |_, _, event: &ColorPickerEvent, cx| {
                    if let ColorPickerEvent::Change(Some(color)) = event {
                        let hex = hsla_to_hex(*color);
                        core_cat.read(cx).dispatch(SettingsCommand::PatchChat {
                            patch: Box::new(ChatPreferencesPatch {
                                name_colors: Some(cat.patch_with(hex)),
                                ..Default::default()
                            }),
                        });
                    }
                }),
            );
            category_pickers.push((cat, picker));
        }

        let new_player_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(t("settings.nameColors.playerUsername"))
        });
        subs.push(cx.subscribe_in(
            &new_player_input,
            window,
            |this, input, event: &InputEvent, window, cx| match event {
                InputEvent::Change => cx.notify(),
                InputEvent::PressEnter { .. }
                    if input.update(cx, |state, cx| {
                        state.marked_text_range(window, cx).is_none()
                    }) =>
                {
                    this.assign_player_name_color(window, cx);
                }
                _ => {}
            },
        ));

        let default_new_color = parse_hex_color(DEFAULT_PICKER_HEX).unwrap_or_else(gpui_kit::black);
        let new_player_picker =
            cx.new(|cx| ColorPickerState::new(window, cx).default_value(default_new_color));
        subs.push(cx.subscribe(
            &new_player_picker,
            |this, _, event: &ColorPickerEvent, cx| {
                if let ColorPickerEvent::Change(Some(color)) = event {
                    this.appearance_ui.new_player_hex = hsla_to_hex(*color);
                    cx.notify();
                }
            },
        ));

        let mut state = Self {
            bg_path_input,
            bg_dim_slider,
            bg_dim_draft: appearance.background_dim,
            bg_failure: None,
            category_pickers,
            new_player_input,
            new_player_picker,
            new_player_hex: DEFAULT_PICKER_HEX.to_string(),
            player_pickers: BTreeMap::new(),
            _subscriptions: subs,
            _player_subs: BTreeMap::new(),
        };
        state.sync_player_pickers(&core, &chat.name_colors.players, window, cx);
        state
    }

    pub fn sync_from_state(
        &mut self,
        core: &Entity<Core>,
        appearance: &AppearancePreferences,
        chat: &ChatPreferences,
        window: &mut Window,
        cx: &mut Context<super::SettingsView>,
    ) {
        if self.bg_dim_draft != appearance.background_dim {
            self.bg_dim_draft = appearance.background_dim;
            let val = f32::from(appearance.background_dim);
            self.bg_dim_slider
                .update(cx, |slider, cx| slider.set_value(val, window, cx));
        }
        for (cat, picker) in &self.category_pickers {
            let current = cat.read_from(&chat.name_colors);
            let target = parse_hex_color(current)
                .or_else(|| parse_hex_color(DEFAULT_PICKER_HEX))
                .unwrap_or_else(gpui_kit::black);
            let needs_update = picker
                .read(cx)
                .value()
                .is_none_or(|existing| hsla_to_hex(existing) != hsla_to_hex(target));
            if needs_update {
                picker.update(cx, |state, cx| state.set_value(target, window, cx));
            }
        }
        self.sync_player_pickers(core, &chat.name_colors.players, window, cx);
    }

    pub fn refresh_placeholders(&self, window: &mut Window, cx: &mut App) {
        self.bg_path_input.update(cx, |input, cx| {
            input.set_placeholder(t("settings.appearance.backgroundPickTitle"), window, cx);
        });
        self.new_player_input.update(cx, |input, cx| {
            input.set_placeholder(t("settings.nameColors.playerUsername"), window, cx);
        });
    }

    fn sync_player_pickers(
        &mut self,
        core: &Entity<Core>,
        players: &BTreeMap<String, String>,
        window: &mut Window,
        cx: &mut Context<super::SettingsView>,
    ) {
        self.player_pickers
            .retain(|name, _| players.contains_key(name));
        self._player_subs
            .retain(|name, _| players.contains_key(name));
        for (name, hex) in players {
            let color = parse_hex_color(hex)
                .or_else(|| parse_hex_color(DEFAULT_PICKER_HEX))
                .unwrap_or_else(gpui_kit::black);
            if let Some(picker) = self.player_pickers.get(name) {
                let needs_update = picker
                    .read(cx)
                    .value()
                    .is_none_or(|existing| hsla_to_hex(existing) != hsla_to_hex(color));
                if needs_update {
                    picker.update(cx, |state, cx| state.set_value(color, window, cx));
                }
            } else {
                let picker = cx.new(|cx| ColorPickerState::new(window, cx).default_value(color));
                let core_p = core.clone();
                let player_name = name.clone();
                let sub = cx.subscribe(&picker, move |_, _, event: &ColorPickerEvent, cx| {
                    if let ColorPickerEvent::Change(Some(next)) = event {
                        core_p
                            .read(cx)
                            .dispatch(SettingsCommand::SetPlayerNameColor {
                                player: player_name.clone(),
                                color: Some(hsla_to_hex(*next)),
                            });
                    }
                });
                self.player_pickers.insert(name.clone(), picker);
                self._player_subs.insert(name.clone(), sub);
            }
        }
    }
}

fn dispatch_appearance(core: &Entity<Core>, patch: AppearancePreferencesPatch, cx: &App) {
    core.read(cx)
        .dispatch(SettingsCommand::PatchAppearance { patch });
}

fn dispatch_chat(core: &Entity<Core>, patch: ChatPreferencesPatch, cx: &App) {
    core.read(cx).dispatch(SettingsCommand::PatchChat {
        patch: Box::new(patch),
    });
}

pub fn import_background_path(core: &Entity<Core>, path: &str, cx: &App) -> Result<(), String> {
    let trimmed = path.trim().trim_matches('"').trim();
    if trimmed.is_empty() {
        return Err("no file path entered".to_string());
    }
    let stored = faf_app::infra::backgrounds::import_background(Path::new(trimmed))?;
    dispatch_appearance(
        core,
        AppearancePreferencesPatch {
            background_image: Some(stored),
            ..Default::default()
        },
        cx,
    );
    Ok(())
}

pub fn render_appearance_panels(
    view: &super::SettingsView,
    colors: &Tokens,
    cx: &mut Context<super::SettingsView>,
) -> Vec<AnyElement> {
    let core = &view.core;
    let theme = view.settings.theme;
    let prefs = &view.settings.appearance;
    let browsing = &view.settings.browsing;
    let chat = &view.settings.chat;

    // Group 1: Theme + Background
    let mut group1: Vec<AnyElement> = Vec::new();
    let theme_cards = div()
        .flex()
        .flex_wrap()
        .gap(px(10.))
        .mt(colors.space(2))
        .children(THEMES.into_iter().map(|(value, label_key, hint_key)| {
            let active = value == theme;
            let core_click = core.clone();
            let core_key = core.clone();
            div()
                .id(SharedString::from(format!("settings-theme-{label_key}")))
                .role(Role::Button)
                .aria_label(t(label_key))
                .tab_index(0)
                .flex()
                .flex_col()
                .flex_1()
                .min_w(px(180.))
                .min_h(px(76.))
                .gap(colors.space(1))
                .p(px(14.))
                .bg(colors.surface_raised)
                .border_1()
                .border_color(if active { colors.text } else { colors.border })
                .when(active, |d| d.border_2().border_color(colors.text))
                .rounded(colors.radius("md"))
                .cursor_pointer()
                .hover(|s| {
                    s.bg(colors.surface_hover)
                        .border_color(colors.border_strong)
                })
                .on_click(move |_, _, cx| {
                    core_click
                        .read(cx)
                        .dispatch(SettingsCommand::SetTheme { theme: value });
                })
                .on_key_down(move |event: &KeyDownEvent, _, cx| {
                    if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                        core_key
                            .read(cx)
                            .dispatch(SettingsCommand::SetTheme { theme: value });
                        cx.stop_propagation();
                    }
                })
                .child(
                    div()
                        .text_size(px(13.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(colors.text)
                        .child(t(label_key)),
                )
                .child(
                    div()
                        .text_size(px(12.))
                        .text_color(colors.muted)
                        .child(t(hint_key)),
                )
        }));
    group1.push(
        setting_block(colors)
            .child(
                div()
                    .text_size(px(13.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(colors.text)
                    .child(t("settings.appearance.theme")),
            )
            .child(theme_cards)
            .into_any_element(),
    );

    // Background image: picked in the native dialog, as the web row.
    let has_bg = !prefs.background_image.is_empty();
    let core_bg_clear = core.clone();
    let bg_controls = div()
        .flex()
        .items_center()
        .gap(colors.space(2))
        .child(
            crate::controls::button("settings-bg-import")
                .h(px(34.))
                .label(t(if has_bg {
                    "settings.appearance.backgroundChange"
                } else {
                    "settings.appearance.backgroundPick"
                }))
                .on_click(cx.listener(|_, _, window, cx| {
                    let pick = crate::file_picker::Pick::file(t(
                        "settings.appearance.backgroundPickTitle",
                    ))
                    .filter(
                        t("settings.appearance.backgroundPickFilter"),
                        &["png", "jpg", "jpeg", "webp", "gif"],
                    );
                    crate::file_picker::pick(pick, window, cx, |this, path, window, cx| {
                        this.import_background_path_value(&path.to_string_lossy(), window, cx);
                    });
                })),
        )
        .when(has_bg, |d| {
            d.child(
                crate::controls::button("settings-bg-remove")
                    .h(px(34.))
                    .label(t("settings.appearance.backgroundRemove"))
                    .on_click(move |_, _, cx| {
                        dispatch_appearance(
                            &core_bg_clear,
                            AppearancePreferencesPatch {
                                background_image: Some(String::new()),
                                ..Default::default()
                            },
                            cx,
                        );
                    }),
            )
        });
    group1.push(
        setting_row(
            t("settings.appearance.background"),
            has_bg.then(|| prefs.background_image.clone()),
            None,
            None,
            bg_controls,
            colors,
        )
        .into_any_element(),
    );
    if let Some((reason, failed_path)) = &view.appearance_ui.bg_failure {
        let retry_path = failed_path.clone();
        let weak = cx.entity().downgrade();
        let retry_cb: NoticeAction = Rc::new(move |window, cx| {
            let path = retry_path.clone();
            let _ = weak.update(cx, |this, cx| {
                this.import_background_path_value(&path, window, cx);
            });
        });
        group1.push(
            div()
                .py(colors.space(2))
                .child(status_notice(
                    "settings-bg-failure",
                    NoticeTone::Error,
                    plain_error(reason),
                    Some((t("common.retry"), retry_cb)),
                    colors,
                ))
                .into_any_element(),
        );
    }
    if has_bg {
        let percent_str = view.appearance_ui.bg_dim_draft.to_string();
        let dim_control = div()
            .flex()
            .items_center()
            .gap(colors.space(3))
            .child(
                div().w(px(140.)).child(
                    Slider::new(&view.appearance_ui.bg_dim_slider)
                        .accessibility_label(t("settings.appearance.backgroundDim")),
                ),
            )
            .child(
                div()
                    .min_w(px(44.))
                    .text_right()
                    .text_size(px(12.))
                    .text_color(colors.muted)
                    .child(t_args(
                        "settings.appearance.backgroundDimValue",
                        &[("percent", &percent_str)],
                    )),
            );
        group1.push(
            setting_row(
                t("settings.appearance.backgroundDim"),
                Some(t("settings.appearance.backgroundDimHint")),
                None,
                None,
                dim_control,
                colors,
            )
            .into_any_element(),
        );
    }

    // Group 2: Layout and lists
    let mut group2: Vec<AnyElement> = Vec::new();
    let core_d = core.clone();
    group2.push(
        setting_row(
            t("settings.appearance.interfaceDensity"),
            None,
            None,
            None,
            segmented_control(
                "settings-density",
                t("settings.appearance.interfaceDensity"),
                vec![
                    (UiDensity::Compact, t("settings.appearance.compact")),
                    (UiDensity::Comfortable, t("settings.appearance.comfortable")),
                ],
                prefs.density,
                move |density, _, cx| {
                    dispatch_appearance(
                        &core_d,
                        AppearancePreferencesPatch {
                            density: Some(density),
                            ..Default::default()
                        },
                        cx,
                    );
                },
                colors,
            ),
            colors,
        )
        .into_any_element(),
    );

    let core_sc = core.clone();
    group2.push(
        setting_row(
            t("settings.appearance.interfaceScale"),
            Some(t("settings.appearance.interfaceScaleNativeHint")),
            None,
            None,
            segmented_control(
                "settings-ui-scale",
                t("settings.appearance.interfaceScale"),
                UI_SCALES
                    .into_iter()
                    .map(|s| (s, format!("{s}%")))
                    .collect(),
                prefs.ui_scale,
                move |ui_scale, _, cx| {
                    dispatch_appearance(
                        &core_sc,
                        AppearancePreferencesPatch {
                            ui_scale: Some(ui_scale),
                            ..Default::default()
                        },
                        cx,
                    );
                },
                colors,
            ),
            colors,
        )
        .into_any_element(),
    );

    let core_tc = core.clone();
    let column_warning = cx.try_global::<TileGridMeasurement>().and_then(|grid| {
        squeezed_tiles(
            grid.width,
            prefs.game_tile_columns.min(grid.max_columns),
            f32::from(colors.space(3)),
        )
        .map(|(width, fits)| {
            t_args(
                "settings.appearance.tileColumnsSqueezed",
                &[("width", &width.to_string()), ("fits", &fits.to_string())],
            )
        })
    });
    let mut col_opts = vec![(0u8, t("settings.appearance.tileColumnsAuto"))];
    for c in 1u8..=6 {
        col_opts.push((c, c.to_string()));
    }
    group2.push(
        setting_row(
            t("settings.appearance.tileColumns"),
            Some(t("settings.appearance.tileColumnsHint")),
            column_warning,
            None,
            segmented_control(
                "settings-tile-columns",
                t("settings.appearance.tileColumns"),
                col_opts,
                prefs.game_tile_columns,
                move |game_tile_columns, _, cx| {
                    dispatch_appearance(
                        &core_tc,
                        AppearancePreferencesPatch {
                            game_tile_columns: Some(game_tile_columns),
                            ..Default::default()
                        },
                        cx,
                    );
                },
                colors,
            ),
            colors,
        )
        .into_any_element(),
    );

    let active_page_size = if browsing.vault_page_size == 0 {
        DEFAULT_VAULT_PAGE_SIZE
    } else {
        browsing.vault_page_size
    };
    let core_vp = core.clone();
    group2.push(
        setting_row(
            t("settings.appearance.vaultPageSize"),
            None,
            None,
            None,
            segmented_control(
                "settings-vault-page-size",
                t("settings.appearance.vaultPageSize"),
                VAULT_PAGE_SIZES
                    .into_iter()
                    .map(|s| (s, s.to_string()))
                    .collect(),
                active_page_size,
                move |size, _, cx| {
                    let stored = if size == DEFAULT_VAULT_PAGE_SIZE {
                        0
                    } else {
                        size
                    };
                    core_vp.read(cx).dispatch(SettingsCommand::PatchBrowsing {
                        patch: Box::new(BrowsingPreferencesPatch {
                            vault_page_size: Some(stored),
                            ..Default::default()
                        }),
                    });
                },
                colors,
            ),
            colors,
        )
        .into_any_element(),
    );

    let core_sw = core.clone();
    group2.push(
        setting_row(
            t("settings.appearance.sidebarWidth"),
            None,
            None,
            None,
            segmented_control(
                "settings-sidebar-width",
                t("settings.appearance.sidebarWidth"),
                vec![
                    (64u16, t("settings.appearance.sidebarIcons")),
                    (224u16, t("settings.appearance.sidebarNormal")),
                    (300u16, t("settings.appearance.sidebarWide")),
                ],
                prefs.sidebar_width,
                move |sidebar_width, _, cx| {
                    dispatch_appearance(
                        &core_sw,
                        AppearancePreferencesPatch {
                            sidebar_width: Some(sidebar_width),
                            ..Default::default()
                        },
                        cx,
                    );
                },
                colors,
            ),
            colors,
        )
        .into_any_element(),
    );

    let core_rf = core.clone();
    group2.push(
        setting_row(
            t("settings.appearance.replayFlags"),
            None,
            None,
            None,
            setting_switch(
                "settings-replay-flags",
                prefs.replay_flags,
                false,
                t("settings.appearance.replayFlags"),
                move |replay_flags, _, cx| {
                    dispatch_appearance(
                        &core_rf,
                        AppearancePreferencesPatch {
                            replay_flags: Some(replay_flags),
                            ..Default::default()
                        },
                        cx,
                    );
                },
            ),
            colors,
        )
        .into_any_element(),
    );

    // Group 3: Hover panels & motion
    let mut group3: Vec<AnyElement> = Vec::new();
    let core_hp = core.clone();
    group3.push(
        setting_row(
            t("settings.appearance.hoverPanels"),
            Some(t("settings.appearance.hoverPanelsHint")),
            None,
            None,
            setting_switch(
                "settings-hover-panels",
                prefs.hover_panels,
                false,
                t("settings.appearance.hoverPanels"),
                move |hover_panels, _, cx| {
                    dispatch_appearance(
                        &core_hp,
                        AppearancePreferencesPatch {
                            hover_panels: Some(hover_panels),
                            ..Default::default()
                        },
                        cx,
                    );
                },
            ),
            colors,
        )
        .into_any_element(),
    );

    if prefs.hover_panels {
        let core_ho = core.clone();
        group3.push(
            setting_row(
                t("settings.appearance.hoverOpenDelay"),
                None,
                None,
                None,
                segmented_control(
                    "settings-hover-open-delay",
                    t("settings.appearance.hoverOpenDelay"),
                    vec![
                        (0u16, t("settings.appearance.hoverInstant")),
                        (300u16, "0.3 s".to_string()),
                        (500u16, "0.5 s".to_string()),
                        (700u16, "0.7 s".to_string()),
                        (1000u16, "1 s".to_string()),
                    ],
                    prefs.hover_open_delay_ms,
                    move |hover_open_delay_ms, _, cx| {
                        dispatch_appearance(
                            &core_ho,
                            AppearancePreferencesPatch {
                                hover_open_delay_ms: Some(hover_open_delay_ms),
                                ..Default::default()
                            },
                            cx,
                        );
                    },
                    colors,
                ),
                colors,
            )
            .into_any_element(),
        );

        let core_hc = core.clone();
        group3.push(
            setting_row(
                t("settings.appearance.hoverCloseDelay"),
                None,
                None,
                None,
                segmented_control(
                    "settings-hover-close-delay",
                    t("settings.appearance.hoverCloseDelay"),
                    vec![
                        (0u16, t("settings.appearance.hoverInstant")),
                        (160u16, "0.15 s".to_string()),
                        (400u16, "0.4 s".to_string()),
                        (800u16, "0.8 s".to_string()),
                    ],
                    prefs.hover_close_delay_ms,
                    move |hover_close_delay_ms, _, cx| {
                        dispatch_appearance(
                            &core_hc,
                            AppearancePreferencesPatch {
                                hover_close_delay_ms: Some(hover_close_delay_ms),
                                ..Default::default()
                            },
                            cx,
                        );
                    },
                    colors,
                ),
                colors,
            )
            .into_any_element(),
        );
    }

    let core_rm = core.clone();
    group3.push(
        setting_row(
            t("settings.appearance.reduceMotion"),
            None,
            None,
            None,
            setting_switch(
                "settings-reduce-motion",
                prefs.reduce_motion,
                false,
                t("settings.appearance.reduceMotion"),
                move |reduce_motion, _, cx| {
                    dispatch_appearance(
                        &core_rm,
                        AppearancePreferencesPatch {
                            reduce_motion: Some(reduce_motion),
                            ..Default::default()
                        },
                        cx,
                    );
                },
            ),
            colors,
        )
        .into_any_element(),
    );

    // Group 4: Name colors
    let mut group4: Vec<AnyElement> = Vec::new();
    let core_cn = core.clone();
    group4.push(
        setting_row(
            t("settings.chat.colorEveryName"),
            None,
            None,
            None,
            setting_switch(
                "settings-color-every-name",
                chat.colored_names,
                false,
                t("settings.chat.colorEveryName"),
                move |colored_names, _, cx| {
                    dispatch_chat(
                        &core_cn,
                        ChatPreferencesPatch {
                            colored_names: Some(colored_names),
                            ..Default::default()
                        },
                        cx,
                    );
                },
            ),
            colors,
        )
        .into_any_element(),
    );
    group4.push(render_name_colors_block(view, colors, cx).into_any_element());

    vec![
        settings_group("settings-group-appearance-theme", None, group1, colors).into_any_element(),
        settings_group(
            "settings-group-appearance-layout",
            Some(t("settings.appearance.group.layout")),
            group2,
            colors,
        )
        .into_any_element(),
        settings_group(
            "settings-group-appearance-motion",
            Some(t("settings.appearance.group.motion")),
            group3,
            colors,
        )
        .into_any_element(),
        settings_group(
            "settings-group-appearance-colors",
            Some(t("settings.appearance.group.nameColors")),
            group4,
            colors,
        )
        .into_any_element(),
    ]
}

fn render_name_colors_block(
    view: &super::SettingsView,
    colors: &Tokens,
    cx: &mut Context<super::SettingsView>,
) -> Div {
    let core = &view.core;
    let name_colors = &view.settings.chat.name_colors;

    let core_reset = core.clone();
    let header = div()
        .flex()
        .items_center()
        .justify_between()
        .gap(colors.space(3))
        .child(
            div()
                .text_size(px(13.))
                .font_weight(FontWeight::MEDIUM)
                .text_color(colors.text)
                .child(t("settings.nameColors.rules")),
        )
        .child(
            crate::controls::button("settings-name-colors-reset")
                .ghost()
                .small()
                .accessibility_label(t("settings.nameColors.resetAria"))
                .label(t("settings.nameColors.reset"))
                .on_click(move |_, _, cx| {
                    dispatch_chat(
                        &core_reset,
                        ChatPreferencesPatch {
                            name_colors: Some(ChatNameColorsPatch {
                                self_color: Some("#ffdd00".into()),
                                friends: Some("#87cefa".into()),
                                foes: Some("#dc143c".into()),
                                moderators: Some("#32cd32".into()),
                                admins: Some("#ba55d3".into()),
                                pings: Some("#ff8c00".into()),
                                players: None,
                            }),
                            ..Default::default()
                        },
                        cx,
                    );
                }),
        );

    let category_grid = div().flex().flex_wrap().gap(colors.space(2)).children(
        COLOR_CATEGORIES
            .iter()
            .zip(&view.appearance_ui.category_pickers)
            .enumerate()
            .map(|(ix, (&(cat, label_key, _), (_, picker)))| {
                let current = cat.read_from(name_colors);
                let label = t(label_key);
                let core_clear = core.clone();
                let state_text = if current.is_empty() {
                    t("settings.nameColors.default")
                } else {
                    current.to_string()
                };
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(colors.space(2))
                    .w(px(360.))
                    .min_h(px(38.))
                    .px(colors.space(3))
                    .py(px(5.))
                    .bg(colors.surface_raised)
                    .border_1()
                    .border_color(colors.border)
                    .rounded(colors.radius("md"))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(px(13.))
                            .text_color(colors.text)
                            .child(label.clone()),
                    )
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(colors.subtle)
                            .child(state_text),
                    )
                    .child(
                        div()
                            .id(("settings-color-picker", ix))
                            .tooltip({
                                let tip =
                                    t_args("settings.nameColors.chooseFor", &[("label", &label)]);
                                move |window, cx| Tooltip::new(tip.clone()).build(window, cx)
                            })
                            .child(ColorPicker::new(picker).small().accessibility_label(t_args(
                                "settings.nameColors.chooseNameColor",
                                &[("label", &label.to_lowercase())],
                            ))),
                    )
                    .child(
                        crate::controls::button(("settings-color-clear", ix))
                            .ghost()
                            .small()
                            .size(px(28.))
                            .disabled(current.is_empty())
                            .icon(icon("close").size(px(12.)))
                            .tooltip(t("settings.nameColors.useDefaultText"))
                            .accessibility_label(t_args(
                                "settings.nameColors.clearCategoryAria",
                                &[("label", &label.to_lowercase())],
                            ))
                            .on_click(move |_, _, cx| {
                                dispatch_chat(
                                    &core_clear,
                                    ChatPreferencesPatch {
                                        name_colors: Some(cat.patch_with(String::new())),
                                        ..Default::default()
                                    },
                                    cx,
                                );
                            }),
                    )
            }),
    );

    let new_player_empty = view
        .appearance_ui
        .new_player_input
        .read(cx)
        .value()
        .trim()
        .is_empty();
    let assign_section = div()
        .flex()
        .flex_col()
        .gap(colors.space(2))
        .pt(colors.space(3))
        .border_t_1()
        .border_color(colors.border)
        .child(
            div()
                .text_size(px(12.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(colors.text)
                .child(t("settings.nameColors.assignIndividual")),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap(colors.space(2))
                .max_w(px(560.))
                .child(
                    div().flex_1().min_w(px(200.)).child(
                        Input::new(&view.appearance_ui.new_player_input)
                            .small()
                            .min_h(px(34.))
                            .text_size(crate::text_scale::body())
                            .aria_label(t("settings.nameColors.playerNameCustom")),
                    ),
                )
                .child(
                    div()
                        .id("settings-custom-player-color")
                        .tooltip(|window, cx| {
                            Tooltip::new(t("settings.nameColors.chooseCustom")).build(window, cx)
                        })
                        .flex()
                        .items_center()
                        .gap(colors.space(2))
                        .px(colors.space(2))
                        .h(px(34.))
                        .bg(colors.surface_raised)
                        .border_1()
                        .border_color(colors.border)
                        .rounded(colors.radius("md"))
                        .child(
                            ColorPicker::new(&view.appearance_ui.new_player_picker)
                                .small()
                                .accessibility_label(t("settings.nameColors.customPlayerName")),
                        )
                        .child(
                            div()
                                .text_size(px(11.))
                                .text_color(colors.subtle)
                                .child(view.appearance_ui.new_player_hex.clone()),
                        ),
                )
                .child(
                    crate::controls::button("settings-player-color-assign")
                        .primary()
                        .h(px(34.))
                        .disabled(new_player_empty)
                        .label(t("settings.nameColors.assign"))
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.assign_player_name_color(window, cx);
                        })),
                ),
        );

    let mut assigned: Vec<(&String, &String)> = name_colors.players.iter().collect();
    assigned.sort_by_key(|(a, _)| a.to_lowercase());

    let assigned_list: AnyElement = if assigned.is_empty() {
        div()
            .pt(colors.space(1))
            .text_size(px(12.))
            .text_color(colors.muted)
            .child(t("settings.nameColors.empty"))
            .into_any_element()
    } else {
        div()
            .id("settings-player-color-list")
            .role(Role::List)
            .aria_label(t("settings.nameColors.individualPlayerName"))
            .flex()
            .flex_wrap()
            .gap(colors.space(2))
            .pt(colors.space(2))
            .children(assigned.into_iter().enumerate().map(|(ix, (nick, hex))| {
                let nick_rm = nick.clone();
                let core_rm = core.clone();
                let picker = view.appearance_ui.player_pickers.get(nick);
                let preview_color = parse_hex_color(hex).unwrap_or(colors.muted);
                div()
                    .flex()
                    .items_center()
                    .gap(colors.space(2))
                    .min_h(px(32.))
                    .px(colors.space(2))
                    .py(px(2.))
                    .bg(colors.surface_raised)
                    .border_1()
                    .border_color(colors.border)
                    .rounded(colors.radius("md"))
                    .child(
                        div()
                            .max_w(px(180.))
                            .truncate()
                            .text_size(px(12.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(preview_color)
                            .child(nick.clone()),
                    )
                    .when_some(picker, |d, picker| {
                        d.child(
                            div()
                                .id(("settings-existing-player-color", ix))
                                .tooltip({
                                    let tip = t_args(
                                        "settings.nameColors.changePlayer",
                                        &[("name", nick)],
                                    );
                                    move |window, cx| Tooltip::new(tip.clone()).build(window, cx)
                                })
                                .child(ColorPicker::new(picker).xsmall().accessibility_label(
                                    t_args(
                                        "settings.nameColors.changePlayerAria",
                                        &[("name", nick)],
                                    ),
                                )),
                        )
                    })
                    .child(
                        crate::controls::button(("settings-player-color-rm", ix))
                            .ghost()
                            .small()
                            .size(px(24.))
                            .icon(icon("close").size(px(12.)))
                            .tooltip(t_args(
                                "settings.nameColors.removePlayer",
                                &[("name", nick)],
                            ))
                            .accessibility_label(t_args(
                                "settings.nameColors.removePlayerAria",
                                &[("name", nick)],
                            ))
                            .on_click(move |_, _, cx| {
                                core_rm
                                    .read(cx)
                                    .dispatch(SettingsCommand::SetPlayerNameColor {
                                        player: nick_rm.clone(),
                                        color: None,
                                    });
                            }),
                    )
            }))
            .into_any_element()
    };

    setting_block(colors)
        .child(header)
        .child(category_grid)
        .child(assign_section)
        .child(assigned_list)
}
