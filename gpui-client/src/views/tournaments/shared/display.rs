//! Local display preferences, independent of tournament permissions.

use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::PathBuf;
use std::rc::Rc;

use faf_domain::state::tourney::{MatchStatus, Tourney, TourneyMatch};
use gpui_kit::component::button::ButtonVariants;
use gpui_kit::component::{Disableable, WindowExt};
use gpui_kit::prelude::*;
use gpui_kit::*;
use serde_json::{json, Value};

use crate::i18n::t;
use crate::theme::tokens;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HotkeyAction {
    Players,
    Streamer,
    PlayerView,
}

pub const HOTKEY_ACTIONS: [HotkeyAction; 3] = [
    HotkeyAction::Players,
    HotkeyAction::Streamer,
    HotkeyAction::PlayerView,
];

impl HotkeyAction {
    pub fn label(self) -> &'static str {
        match self {
            Self::Players => "tournaments.display.hotkeyPlayers",
            Self::Streamer => "tournaments.display.hotkeyStreamer",
            Self::PlayerView => "tournaments.display.hotkeyPlayerView",
        }
    }

    fn key(self) -> &'static str {
        match self {
            Self::Players => "players",
            Self::Streamer => "streamer",
            Self::PlayerView => "playerview",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hotkeys([Option<char>; 3]);

impl Default for Hotkeys {
    fn default() -> Self {
        Self([Some('f'), Some('s'), Some('v')])
    }
}

impl Hotkeys {
    pub fn binding(&self, action: HotkeyAction) -> Option<char> {
        self.0[action as usize]
    }

    fn rebind(&mut self, action: HotkeyAction, key: Option<char>) {
        if key.is_some() {
            for binding in &mut self.0 {
                if *binding == key {
                    *binding = None;
                }
            }
        }
        self.0[action as usize] = key;
    }

    fn action_for(&self, pressed: char) -> Option<HotkeyAction> {
        HOTKEY_ACTIONS
            .into_iter()
            .find(|action| self.binding(*action) == Some(pressed))
    }

    fn from_json(value: &Value) -> Self {
        let mut keys = Self::default();
        for action in HOTKEY_ACTIONS {
            if let Some(raw) = value.get(action.key()).and_then(Value::as_str) {
                if raw.is_empty() {
                    keys.rebind(action, None);
                } else if let Some(key) = single_key(raw) {
                    keys.rebind(action, Some(key));
                }
            }
        }
        keys
    }

    fn to_json(&self) -> Value {
        HOTKEY_ACTIONS
            .into_iter()
            .map(|action| {
                let key = self.binding(action).map(|key| key.to_string());
                (action.key().to_owned(), json!(key.unwrap_or_default()))
            })
            .collect()
    }
}

fn single_key(input: &str) -> Option<char> {
    let [byte] = input.as_bytes() else {
        return None;
    };
    byte.is_ascii_alphanumeric()
        .then(|| byte.to_ascii_lowercase() as char)
}

#[derive(Clone, Default)]
pub struct TourneyDisplay {
    pub show_players: bool,
    pub streamer: bool,
    pub player_view: bool,
    pub hotkeys: Hotkeys,
    shown_matchups: BTreeMap<String, BTreeSet<String>>,
    auto_streamed_events: BTreeSet<String>,
}

impl TourneyDisplay {
    pub fn load() -> Self {
        let path = preferences_path();
        let value = fs::read(path)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
            .unwrap_or(Value::Null);
        let enabled = |key: &str| value[key].as_bool() == Some(true);
        Self {
            show_players: enabled("showPlayers"),
            streamer: enabled("streamer"),
            player_view: enabled("playerView"),
            hotkeys: Hotkeys::from_json(&value["hotkeys"]),
            shown_matchups: serde_json::from_value(value["shownMatchups"].clone())
                .unwrap_or_default(),
            auto_streamed_events: serde_json::from_value(value["autoStreamedEvents"].clone())
                .unwrap_or_default(),
        }
    }

    pub fn toggle(&mut self, action: HotkeyAction, cx: &App) {
        let value = match action {
            HotkeyAction::Players => &mut self.show_players,
            HotkeyAction::Streamer => &mut self.streamer,
            HotkeyAction::PlayerView => &mut self.player_view,
        };
        *value = !*value;
        self.save(cx);
    }

    pub fn hotkey_action(&self, keystroke: &Keystroke) -> Option<HotkeyAction> {
        if keystroke.modifiers.modified() {
            return None;
        }
        self.hotkeys.action_for(single_key(&keystroke.key)?)
    }

    pub fn set_hotkeys(&mut self, hotkeys: Hotkeys, cx: &App) {
        self.hotkeys = hotkeys;
        self.save(cx);
    }

    /// Mask results the first time a caster opens a running event. A later
    /// manual change remains in effect across refreshes and restarts.
    pub fn auto_streamer(&mut self, event_id: &str, cx: &App) {
        if self.auto_streamed_events.insert(event_id.to_owned()) {
            self.streamer = true;
            self.save(cx);
        }
    }

    /// Finished matches stay masked until streamer mode is switched off.
    pub fn masked(&self, entry: &TourneyMatch) -> bool {
        self.streamer && entry.status == MatchStatus::Done
    }

    /// Reveal just the participants in a matchup inside streamer mode.
    pub fn matchup_shown(&self, event_id: &str, entry: &TourneyMatch) -> bool {
        self.masked(entry)
            && self
                .shown_matchups
                .get(event_id)
                .is_some_and(|matches| matches.contains(&entry.id))
    }

    pub fn toggle_matchup(&mut self, event_id: &str, match_id: &str, cx: &App) {
        let matches = self.shown_matchups.entry(event_id.to_owned()).or_default();
        if !matches.remove(match_id) {
            matches.insert(match_id.to_owned());
        }
        if matches.is_empty() {
            self.shown_matchups.remove(event_id);
        }
        self.save(cx);
    }

    fn save(&self, cx: &App) {
        let snapshot = self.clone();
        crate::local_save::enqueue(cx, move || snapshot.write_preferences());
    }

    fn write_preferences(&self) {
        let path = preferences_path();
        let bytes = json!({
            "showPlayers": self.show_players,
            "streamer": self.streamer,
            "playerView": self.player_view,
            "hotkeys": self.hotkeys.to_json(),
            "shownMatchups": self.shown_matchups,
            "autoStreamedEvents": self.auto_streamed_events,
        })
        .to_string();
        let temporary = path.with_extension(format!("{}.tmp", std::process::id()));
        let saved = path
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .map_or(Ok(()), fs::create_dir_all)
            .and_then(|()| fs::write(&temporary, bytes))
            .and_then(|()| fs::rename(&temporary, &path));
        if let Err(error) = saved {
            let _ = fs::remove_file(temporary);
            tracing::warn!(kind = ?error.kind(), "could not save tournament display preferences");
        }
    }
}

fn preferences_path() -> PathBuf {
    faf_app::infra::settings_file::resolve_path().with_file_name("gpui-tournaments.json")
}

/// Names a team by its players for the Show players setting.
pub fn players_label(event: &Tourney, team_id: Option<&str>) -> Option<String> {
    let team = event.team(team_id?)?;
    let names: Vec<_> = event
        .members(team)
        .into_iter()
        .map(|player| player.name.as_str())
        .filter(|name| !name.is_empty())
        .collect();
    (!names.is_empty()).then(|| names.join(", "))
}

type SaveHotkeys = Rc<dyn Fn(Hotkeys, &mut Window, &mut App)>;

pub fn open_hotkeys(
    display: &TourneyDisplay,
    window: &mut Window,
    cx: &mut App,
    save: impl Fn(Hotkeys, &mut Window, &mut App) + 'static,
) {
    let editor = cx.new(|cx| HotkeyEditor {
        keys: display.hotkeys.clone(),
        capture: cx.focus_handle(),
        action: None,
        invalid: false,
        save: Rc::new(save),
    });
    let first = Cell::new(true);
    window.open_dialog(cx, move |dialog, window, cx| {
        if first.replace(false) {
            let capture = editor.read(cx).capture.clone();
            capture.focus(window, cx);
        }
        let colors = tokens(cx);
        dialog
            .title(
                div()
                    .flex()
                    .items_center()
                    .gap(colors.space(3))
                    .child(
                        div()
                            .size(px(40.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(colors.radius("sm"))
                            .border_1()
                            .border_color(colors.border.blend(colors.accent.opacity(0.3)))
                            .bg(colors.surface_hover.blend(colors.accent.opacity(0.12)))
                            .text_color(colors.accent)
                            .child(crate::theme::icon("keyboard").size(px(22.))),
                    )
                    .child(
                        div()
                            .text_size(px(16.))
                            .font_weight(FontWeight(650.))
                            .child(t("tournaments.display.shortcuts")),
                    ),
            )
            .centered()
            .rounded(colors.radius("xl"))
            .width(px(480.).min(window.viewport_size().width - px(32.)))
            .child(editor.clone())
    });
}

struct HotkeyEditor {
    keys: Hotkeys,
    capture: FocusHandle,
    action: Option<HotkeyAction>,
    invalid: bool,
    save: SaveHotkeys,
}

impl HotkeyEditor {
    fn bind(
        &mut self,
        action: HotkeyAction,
        key: Option<char>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.keys.rebind(action, key);
        self.action = None;
        self.invalid = false;
        (self.save)(self.keys.clone(), window, cx);
        cx.notify();
    }
}

impl Render for HotkeyEditor {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = tokens(cx);
        div()
            .id("tourney-shortcut-editor")
            .track_focus(&self.capture)
            .flex()
            .flex_col()
            .gap(colors.space(3))
            .on_key_down(cx.listener(|editor, event: &KeyDownEvent, window, cx| {
                let Some(action) = editor.action else {
                    return;
                };
                match event.keystroke.key.as_str() {
                    "escape" => {
                        editor.action = None;
                        editor.invalid = false;
                    }
                    "tab" => {
                        editor.action = None;
                        editor.invalid = false;
                        cx.notify();
                        return;
                    }
                    key => {
                        if let Some(key) =
                            single_key(key).filter(|_| !event.keystroke.modifiers.modified())
                        {
                            editor.bind(action, Some(key), window, cx);
                        } else {
                            editor.invalid = true;
                        }
                    }
                }
                cx.stop_propagation();
                cx.notify();
            }))
            .child(
                div()
                    .text_color(colors.muted)
                    .child(t("tournaments.display.shortcutsHint")),
            )
            .children(HOTKEY_ACTIONS.into_iter().map(|action| {
                let binding = self.keys.binding(action);
                let capture = self.action == Some(action);
                let label = if capture {
                    t("tournaments.display.press")
                } else {
                    binding.map_or_else(
                        || t("tournaments.display.off"),
                        |key| key.to_ascii_uppercase().to_string(),
                    )
                };
                div()
                    .flex()
                    .items_center()
                    .gap(colors.space(2))
                    .px(colors.space(3))
                    .py(colors.space(2))
                    .rounded(colors.radius("md"))
                    .border_1()
                    .border_color(if capture {
                        colors.accent.opacity(0.55)
                    } else {
                        colors.border
                    })
                    .bg(if capture {
                        colors.surface_raised.blend(colors.accent.opacity(0.07))
                    } else {
                        colors.surface_raised
                    })
                    .child(div().flex_1().child(t(action.label())).when(
                        action == HotkeyAction::PlayerView,
                        |item| {
                            item.child(
                                div()
                                    .text_size(px(12.))
                                    .text_color(colors.muted)
                                    .child(t("tournaments.display.needsOrganiser")),
                            )
                        },
                    ))
                    .child(
                        crate::controls::button(("tourney-shortcut-bind", action as usize))
                            .h(px(32.))
                            .min_w(px(40.))
                            .bg(colors.bg)
                            .accessibility_label(format!("{} ({label})", t(action.label())))
                            .label(label)
                            .on_click(cx.listener(move |editor, _, window, cx| {
                                editor.action = Some(action);
                                editor.invalid = false;
                                editor.capture.focus(window, cx);
                                cx.notify();
                            })),
                    )
                    .child(
                        crate::controls::button(("tourney-shortcut-clear", action as usize))
                            .size(px(32.))
                            .ghost()
                            .icon(crate::theme::icon("close").size(px(14.)))
                            .accessibility_label(format!(
                                "{} ({})",
                                t("tournaments.display.clear"),
                                t(action.label())
                            ))
                            .tooltip(t("tournaments.display.clearTitle"))
                            .disabled(binding.is_none())
                            .on_click(cx.listener(move |editor, _, window, cx| {
                                editor.bind(action, None, window, cx);
                            })),
                    )
            }))
            .when(self.invalid, |body| {
                body.child(
                    div()
                        .id("tourney-shortcut-invalid")
                        .role(Role::Status)
                        .text_color(colors.color("warn-text"))
                        .child(t("tournaments.display.singleKey")),
                )
            })
            .child(
                div().flex().justify_end().child(
                    crate::controls::button("tourney-shortcut-close")
                        .h(px(32.))
                        .primary()
                        .label(t("common.close"))
                        .on_click(|_, window, cx| window.close_dialog(cx)),
                ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::rust_2021::test;

    #[test]
    fn tournament_hotkeys_round_trip_and_move_duplicate_bindings() {
        let mut keys = Hotkeys::default();
        assert_eq!(single_key("S"), Some('s'));
        assert_eq!(single_key("Space"), None);
        assert_eq!(keys.action_for('s'), Some(HotkeyAction::Streamer));
        keys.rebind(HotkeyAction::Players, Some('s'));
        assert_eq!(keys.action_for('s'), Some(HotkeyAction::Players));
        assert_eq!(keys.binding(HotkeyAction::Streamer), None);
        assert_eq!(keys, Hotkeys::from_json(&keys.to_json()));
    }
}
