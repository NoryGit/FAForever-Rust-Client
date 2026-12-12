//! The Settings tab, a port of `ui/src/features/settings/`: a sidebar of ten
//! sections with live search and one active section on the page.
//!
//! Every preference change goes through the existing `SettingsCommand`s (and
//! `NavCommand::SelectSettingsSection`, `AuthCommand`, `ClientUpdateCommand`,
//! `ConnectivityCommand`, `LinuxRuntimeCommand`, `ChangelogCommand`). The
//! language picker calls [`crate::i18n::choose_language`] and the theme picker
//! sends [`faf_domain::state::SettingsCommand::SetTheme`]. Folder and file
//! choices open the system picker through [`crate::file_picker`]. Keep the
//! constructor's signature: `views::build` calls it.

mod account;
mod appearance;
mod cache;
mod chat;
mod connectivity;
mod controls;
mod diagnostics;
mod game;
mod general;
mod notifications;
mod paths;
mod sections;

pub(crate) use appearance::TileGridMeasurement;
pub(crate) use connectivity::open_check_dialog;
pub(crate) use controls::segmented_control;
pub(crate) use diagnostics::{open_log_dir, LogKind};
pub(crate) use game::linux_runtime_install_step;
pub(crate) use paths::{open_client_folder_by_id, CLIENT_FOLDERS};

use std::time::Duration;

use faf_domain::protocol::changelog::ChangelogRelease;
use faf_domain::state::settings::{GamePreferencesPatch, PreferenceList};
use faf_domain::state::{
    AuthState, ChangelogCommand, ChangelogStatus, ClientUpdateState, ConnectivityCommand,
    ConnectivityState, InstallState, JoinState, LinuxRuntimeCommand, LinuxRuntimeStatus,
    MatchmakerQueue, NavCommand, SettingsCommand, SettingsSection, SettingsState, Tab,
};
use gpui_kit::accesskit::AriaCurrent;
use gpui_kit::component::button::ButtonVariants;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::Sizable;
use gpui_kit::prelude::*;
use gpui_kit::*;

use crate::core::{Core, Slice, StateChanged};
use crate::i18n::{t, t_args, t_count, ActiveLanguage};
use crate::theme::{icon, tokens};

use appearance::AppearanceUiState;
use chat::ChatUiState;
use connectivity::ConnectivityUiState;
use diagnostics::{DiagnosticOutcome, DiagnosticsUiState};
use game::GameUiState;
use notifications::NotificationsUiState;
use paths::PathsUiState;
use sections::{section_meta, SettingsSearchIndex, SECTION_ORDER};

/// How often the live relay table polls while in game and viewing Connectivity.
const RELAY_POLL_INTERVAL: Duration = Duration::from_secs(2);

pub struct SettingsView {
    pub(crate) core: Entity<Core>,
    // Copied slices of AppState.
    pub(crate) active_tab: Tab,
    pub(crate) active_section: SettingsSection,
    pub(crate) settings: SettingsState,
    pub(crate) auth: AuthState,
    pub(crate) install: InstallState,
    pub(crate) client_update: ClientUpdateState,
    pub(crate) connectivity: ConnectivityState,
    pub(crate) linux_runtime: LinuxRuntimeStatus,
    pub(crate) in_game: bool,
    pub(crate) matchmaker_queues: Vec<MatchmakerQueue>,
    pub(crate) streams_available: bool,
    pub(crate) changelog_releases: Vec<ChangelogRelease>,
    pub(crate) changelog_status: ChangelogStatus,
    pub(crate) last_map_size: Option<u32>,
    // View-owned state.
    search_input: Entity<InputState>,
    search_query: String,
    search_index: SettingsSearchIndex,
    page_scroll: ScrollHandle,
    requested_changelog_dates: bool,
    relay_poll_task: Option<Task<()>>,
    automatic_instances_task: Option<Task<()>>,
    pub(crate) appearance_ui: AppearanceUiState,
    pub(crate) chat_ui: ChatUiState,
    pub(crate) notifications_ui: NotificationsUiState,
    pub(crate) game_ui: GameUiState,
    pub(crate) paths_ui: PathsUiState,
    pub(crate) connectivity_ui: ConnectivityUiState,
    pub(crate) diagnostics_ui: DiagnosticsUiState,
    dirty_slices: std::collections::BTreeSet<Slice>,
    _subscriptions: Vec<Subscription>,
}

impl SettingsView {
    pub fn new(core: Entity<Core>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let (
            active_tab,
            active_section,
            settings,
            auth,
            install,
            client_update,
            connectivity,
            linux_runtime,
            in_game,
            matchmaker_queues,
            streams_available,
            changelog_releases,
            changelog_status,
            last_map_size,
        ) = core.read(cx).read(|state| {
            (
                state.nav.active_tab,
                state.nav.settings_section,
                state.settings.clone(),
                state.auth.clone(),
                state.install.clone(),
                state.client_update.clone(),
                state.connectivity.clone(),
                state.linux_runtime.status.clone(),
                state.lobby.join == JoinState::InGame,
                state.lobby.matchmaker_queues.clone(),
                state.streams.available,
                state.changelog.releases.clone(),
                state.changelog.status.clone(),
                state.map_generator.options.map_size,
            )
        });

        let search_input =
            cx.new(|cx| InputState::new(window, cx).placeholder(t("settings.search.placeholder")));

        let appearance_ui = AppearanceUiState::new(
            core.clone(),
            &settings.appearance,
            &settings.chat,
            window,
            cx,
        );
        let chat_ui = ChatUiState::new(core.clone(), &settings.chat, window, cx);
        let notifications_ui = NotificationsUiState::new(
            core.clone(),
            &settings.notifications,
            active_section == SettingsSection::Notifications,
            window,
            cx,
        );
        let game_ui = GameUiState::new(&settings.game, window, cx);
        let paths_ui = PathsUiState::default();

        let mut subs = Vec::new();
        subs.push(cx.subscribe_in(
            &search_input,
            window,
            |this, input, event: &InputEvent, _, cx| {
                if matches!(event, InputEvent::Change) {
                    this.search_query = input.read(cx).value().to_string();
                    this.ensure_matching_section_active(cx);
                    cx.notify();
                }
            },
        ));
        subs.push(cx.subscribe_in(
            &core,
            window,
            |this, _, event: &StateChanged, window, cx| this.refresh(event, window, cx),
        ));
        subs.push(
            cx.observe_global_in::<ActiveLanguage>(window, |this, window, cx| {
                this.search_index = SettingsSearchIndex::build_for_current_language();
                this.search_input.update(cx, |input, cx| {
                    input.set_placeholder(t("settings.search.placeholder"), window, cx);
                });
                this.appearance_ui.refresh_placeholders(window, cx);
                this.chat_ui.refresh_placeholders(window, cx);
                this.notifications_ui.refresh_placeholders(window, cx);
                this.game_ui.refresh_placeholders(window, cx);
                cx.notify();
            }),
        );

        let mut view = Self {
            core,
            active_tab,
            active_section,
            settings,
            auth,
            install,
            client_update,
            connectivity,
            linux_runtime,
            in_game,
            matchmaker_queues,
            streams_available,
            changelog_releases,
            changelog_status,
            last_map_size,
            search_input,
            search_query: String::new(),
            search_index: SettingsSearchIndex::build_for_current_language(),
            page_scroll: ScrollHandle::new(),
            requested_changelog_dates: false,
            relay_poll_task: None,
            automatic_instances_task: None,
            appearance_ui,
            chat_ui,
            notifications_ui,
            game_ui,
            paths_ui,
            connectivity_ui: ConnectivityUiState::default(),
            diagnostics_ui: DiagnosticsUiState::default(),
            dirty_slices: std::collections::BTreeSet::new(),
            _subscriptions: subs,
        };
        view.sync_side_effects(cx);
        view
    }

    fn refresh(&mut self, event: &StateChanged, window: &mut Window, cx: &mut Context<Self>) {
        let mut touches_settings = event.touches(Slice::Settings);
        let touches_nav = event.touches(Slice::Nav);
        let mut touches_auth = event.touches(Slice::Auth);
        let mut touches_install = event.touches(Slice::Install);
        let mut touches_update = event.touches(Slice::ClientUpdate);
        let mut touches_conn = event.touches(Slice::Connectivity);
        let mut touches_linux = event.touches(Slice::LinuxRuntime);
        let mut touches_lobby = event.touches(Slice::Lobby);
        let mut touches_streams = event.touches(Slice::Streams);
        let mut touches_changelog = event.touches(Slice::Changelog);
        let mut touches_mapgen = event.touches(Slice::MapGenerator);
        let prev_map_size = self.last_map_size;
        if touches_lobby && self.active_tab == Tab::Settings {
            touches_lobby = self.core.read(cx).read(|state| {
                self.in_game != (state.lobby.join == JoinState::InGame)
                    || self.matchmaker_queues != state.lobby.matchmaker_queues
            });
        }

        if !(touches_settings
            || touches_nav
            || touches_auth
            || touches_install
            || touches_update
            || touches_conn
            || touches_linux
            || touches_lobby
            || touches_streams
            || touches_changelog
            || touches_mapgen)
        {
            return;
        }

        let was_active = self.active_tab == Tab::Settings;
        if touches_nav {
            let (next_tab, next_section) = self
                .core
                .read(cx)
                .read(|state| (state.nav.active_tab, state.nav.settings_section));
            self.active_tab = next_tab;
            if next_tab != Tab::Settings {
                self.active_section = next_section;
            }
        }
        let now_active = self.active_tab == Tab::Settings;
        if !now_active {
            for slice in [
                Slice::Settings,
                Slice::Auth,
                Slice::Install,
                Slice::ClientUpdate,
                Slice::Connectivity,
                Slice::LinuxRuntime,
                Slice::Lobby,
                Slice::Streams,
                Slice::Changelog,
                Slice::MapGenerator,
            ] {
                if event.touches(slice) {
                    self.dirty_slices.insert(slice);
                }
            }
            if was_active {
                self.sync_side_effects(cx);
            }
            return;
        }

        let became_active = !was_active && now_active;
        if became_active && !self.dirty_slices.is_empty() {
            touches_settings |= self.dirty_slices.contains(&Slice::Settings);
            touches_auth |= self.dirty_slices.contains(&Slice::Auth);
            touches_install |= self.dirty_slices.contains(&Slice::Install);
            touches_update |= self.dirty_slices.contains(&Slice::ClientUpdate);
            touches_conn |= self.dirty_slices.contains(&Slice::Connectivity);
            touches_linux |= self.dirty_slices.contains(&Slice::LinuxRuntime);
            touches_lobby |= self.dirty_slices.contains(&Slice::Lobby);
            touches_streams |= self.dirty_slices.contains(&Slice::Streams);
            touches_changelog |= self.dirty_slices.contains(&Slice::Changelog);
            touches_mapgen |= self.dirty_slices.contains(&Slice::MapGenerator);
            self.dirty_slices.clear();
        }

        let prev_section = self.active_section;
        self.core.read(cx).read(|state| {
            if touches_nav {
                self.active_tab = state.nav.active_tab;
                self.active_section = state.nav.settings_section;
            }
            if touches_settings {
                self.settings = state.settings.clone();
            }
            if touches_auth {
                self.auth = state.auth.clone();
            }
            if touches_install {
                self.install = state.install.clone();
            }
            if touches_update {
                self.client_update = state.client_update.clone();
            }
            if touches_conn {
                self.connectivity = state.connectivity.clone();
            }
            if touches_linux {
                self.linux_runtime = state.linux_runtime.status.clone();
            }
            if touches_lobby {
                self.in_game = state.lobby.join == JoinState::InGame;
                self.matchmaker_queues = state.lobby.matchmaker_queues.clone();
            }
            if touches_streams {
                self.streams_available = state.streams.available;
            }
            if touches_changelog {
                self.changelog_releases = state.changelog.releases.clone();
                self.changelog_status = state.changelog.status.clone();
            }
            if touches_mapgen {
                self.last_map_size = state.map_generator.options.map_size;
            }
        });

        if touches_nav && self.active_section != prev_section {
            self.page_scroll.set_offset(point(px(0.), px(0.)));
        }
        if (became_active || self.active_section != prev_section)
            && self.active_section == SettingsSection::Notifications
        {
            self.notifications_ui.reload_custom_sounds();
        }
        if touches_settings {
            let core = self.core.clone();
            let appearance = self.settings.appearance.clone();
            let chat = self.settings.chat.clone();
            let notifications = self.settings.notifications.clone();
            let game = self.settings.game.clone();

            self.appearance_ui
                .sync_from_state(&core, &appearance, &chat, window, cx);
            self.chat_ui.sync_from_state(&chat, window, cx);
            self.notifications_ui
                .sync_from_state(&notifications, window, cx);
            self.game_ui.sync_from_state(&game, window, cx);
        }
        if self.last_map_size != prev_map_size {
            self.game_ui.automatic_instances = None;
            self.automatic_instances_task = None;
        }

        self.sync_side_effects(cx);
        cx.notify();
    }

    fn sync_side_effects(&mut self, cx: &mut Context<Self>) {
        if self.active_tab != Tab::Settings || self.active_section != SettingsSection::Diagnostics {
            self.diagnostics_ui.reading = None;
        }
        let show_game =
            self.active_tab == Tab::Settings && self.active_section == SettingsSection::Game;
        if !show_game {
            self.automatic_instances_task = None;
            self.game_ui.automatic_instances = None;
        } else if self.game_ui.automatic_instances.is_none()
            && self.automatic_instances_task.is_none()
        {
            let map_size = self.last_map_size;
            let count = cx.background_spawn(async move {
                faf_app::infra::map_generator::automatic_instances(map_size)
            });
            self.automatic_instances_task = Some(cx.spawn(async move |view, cx| {
                let count = count.await;
                let _ = view.update(cx, |view, cx| {
                    view.game_ui.automatic_instances = Some(count);
                    cx.notify();
                });
            }));
        }

        // Fetch shared changelog release index once when cached numbered builds
        // exist and lack loaded metadata (matching GameCacheSettingsSection.tsx).
        if self.active_section == SettingsSection::Cache {
            let numbered: Vec<String> = self
                .settings
                .cache_info
                .versions
                .iter()
                .filter_map(cache::cached_version_release_id)
                .collect();
            if !numbered.is_empty() {
                if self.changelog_status == ChangelogStatus::Loading {
                    self.requested_changelog_dates = true;
                } else if !self.requested_changelog_dates
                    && !numbered
                        .iter()
                        .all(|id| self.changelog_releases.iter().any(|r| &r.id == id))
                {
                    self.requested_changelog_dates = true;
                    self.core.read(cx).dispatch(ChangelogCommand::Load);
                }
            }
        }

        // Poll live relay status every 2 s only while in game and viewing Connectivity.
        let should_poll = self.active_tab == Tab::Settings
            && self.active_section == SettingsSection::Connectivity
            && self.in_game;
        if should_poll && self.relay_poll_task.is_none() {
            self.core
                .read(cx)
                .dispatch(ConnectivityCommand::RefreshRelayStatus);
            let core = self.core.clone();
            self.relay_poll_task = Some(cx.spawn(async move |this, cx| loop {
                cx.background_executor().timer(RELAY_POLL_INTERVAL).await;
                let keep_going = this
                    .update(cx, |view, cx| {
                        let active = view.active_tab == Tab::Settings
                            && view.active_section == SettingsSection::Connectivity
                            && view.in_game;
                        if active {
                            core.read(cx)
                                .dispatch(ConnectivityCommand::RefreshRelayStatus);
                        }
                        active
                    })
                    .unwrap_or(false);
                if !keep_going {
                    break;
                }
            }));
        } else if !should_poll && self.relay_poll_task.is_some() {
            self.relay_poll_task = None;
        }
    }

    fn select_section(&mut self, section: SettingsSection, cx: &mut Context<Self>) {
        self.core
            .read(cx)
            .dispatch(NavCommand::SelectSettingsSection { section });
    }

    fn clear_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.search_query.clear();
        self.search_input
            .update(cx, |input, cx| input.set_value(String::new(), window, cx));
        cx.notify();
    }

    fn ensure_matching_section_active(&mut self, cx: &mut Context<Self>) {
        let query = self.search_query.trim();
        if query.is_empty() {
            return;
        }
        let matches = self.search_index.matching_sections(query);
        if !matches.contains(&self.active_section) {
            if let Some(first) = SECTION_ORDER.into_iter().find(|s| matches.contains(s)) {
                self.select_section(first, cx);
            }
        }
    }

    // --- Action handlers called from child panels ---

    pub(crate) fn import_background_from_input(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let path = self
            .appearance_ui
            .bg_path_input
            .read(cx)
            .value()
            .to_string();
        self.import_background_path_value(&path, window, cx);
    }

    pub(crate) fn import_background_path_value(
        &mut self,
        path: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match appearance::import_background_path(&self.core, path, cx) {
            Ok(()) => {
                self.appearance_ui.bg_failure = None;
                self.appearance_ui
                    .bg_path_input
                    .update(cx, |i, cx| i.set_value(String::new(), window, cx));
            }
            Err(reason) => {
                self.appearance_ui.bg_failure = Some((reason, path.to_string()));
            }
        }
        cx.notify();
    }

    pub(crate) fn assign_player_name_color(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let nickname = self
            .appearance_ui
            .new_player_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        if nickname.is_empty() {
            return;
        }
        let color = self.appearance_ui.new_player_hex.clone();
        self.core
            .read(cx)
            .dispatch(SettingsCommand::SetPlayerNameColor {
                player: nickname,
                color: Some(color),
            });
        self.appearance_ui
            .new_player_input
            .update(cx, |i, cx| i.set_value(String::new(), window, cx));
        cx.notify();
    }

    pub(crate) fn add_auto_join_channel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let trimmed = self
            .chat_ui
            .channel_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        if trimmed.is_empty() {
            return;
        }
        let normalized = if trimmed.starts_with('#') {
            trimmed
        } else {
            format!("#{trimmed}")
        };
        self.core.read(cx).dispatch(SettingsCommand::SetListMember {
            list: PreferenceList::AutoJoinChannels,
            value: normalized,
            member: true,
        });
        self.chat_ui
            .channel_input
            .update(cx, |i, cx| i.set_value(String::new(), window, cx));
        cx.notify();
    }

    pub(crate) fn import_notification_sound_from_input(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let path = self
            .notifications_ui
            .sound_path_input
            .read(cx)
            .value()
            .to_string();
        match notifications::import_custom_sound_path(&path) {
            Ok(stored) => {
                self.notifications_ui.sound_error.clear();
                if !self.notifications_ui.custom_sounds.contains(&stored) {
                    self.notifications_ui.custom_sounds.push(stored);
                }
                self.notifications_ui.reload_custom_sounds();
                self.notifications_ui
                    .sound_path_input
                    .update(cx, |i, cx| i.set_value(String::new(), window, cx));
            }
            Err(reason) => {
                self.notifications_ui.sound_error = reason;
            }
        }
        cx.notify();
    }

    pub(crate) fn remove_notification_sound(&mut self, name: String, cx: &mut Context<Self>) {
        self.core
            .read(cx)
            .dispatch(SettingsCommand::RemoveNotificationSound { name: name.clone() });
        self.notifications_ui
            .custom_sounds
            .retain(|existing| existing != &name);
        cx.notify();
    }

    pub(crate) fn commit_launch_wrapper(&mut self, cx: &mut Context<Self>) {
        let trimmed = self
            .game_ui
            .wrapper_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        if trimmed == self.game_ui.persisted_wrapper {
            return;
        }
        self.core.read(cx).dispatch(SettingsCommand::PatchGame {
            patch: Box::new(GamePreferencesPatch {
                launch_wrapper: Some(trimmed),
                ..Default::default()
            }),
        });
        if !cfg!(target_os = "windows") {
            self.core.read(cx).dispatch(LinuxRuntimeCommand::Prepare);
        }
    }

    pub(crate) fn commit_additional_arguments(&mut self, cx: &mut Context<Self>) {
        let raw = self.game_ui.arguments_textarea.read(cx).value().to_string();
        if raw == self.game_ui.persisted_arguments {
            return;
        }
        let args: Vec<String> = raw
            .lines()
            .map(|line| line.trim().to_string())
            .filter(|line| !line.is_empty())
            .collect();
        self.core.read(cx).dispatch(SettingsCommand::PatchGame {
            patch: Box::new(GamePreferencesPatch {
                additional_arguments: Some(args),
                ..Default::default()
            }),
        });
    }

    pub(crate) fn save_companion_draft(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(draft) = self.game_ui.companions.get(id) else {
            return;
        };
        if !draft.is_dirty(cx) {
            return;
        }
        if let Some((base, patch, _)) = self.game_ui.companion_patch_command(id, cx) {
            self.core
                .read(cx)
                .dispatch(SettingsCommand::PatchCompanion {
                    id: id.to_string(),
                    base: Some(base),
                    patch,
                });
        }
    }

    pub(crate) fn test_companion(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some((base, patch, expected)) = self.game_ui.companion_patch_command(id, cx) else {
            return;
        };
        if self
            .game_ui
            .companions
            .get(id)
            .is_some_and(|d| d.is_dirty(cx))
        {
            self.core
                .read(cx)
                .dispatch(SettingsCommand::PatchCompanion {
                    id: id.to_string(),
                    base: Some(base),
                    patch,
                });
        }
        self.core.read(cx).dispatch(SettingsCommand::TestCompanion {
            id: id.to_string(),
            expected: Some(expected),
        });
    }

    pub(crate) fn open_client_folder(&mut self, id: &'static str, cx: &mut Context<Self>) {
        self.paths_ui.folder_failure = None;
        if let Err(reason) = paths::open_client_folder_by_id(id) {
            self.paths_ui.folder_failure = Some((id, reason));
        }
        cx.notify();
    }

    pub(crate) fn refresh_game_cache(&mut self, cx: &mut Context<Self>) {
        self.requested_changelog_dates = false;
        self.core
            .read(cx)
            .dispatch(SettingsCommand::RefreshGameCache);
    }

    pub(crate) fn open_log_folder(&mut self, kind: LogKind, cx: &mut Context<Self>) {
        self.diagnostics_ui.reading = None;
        self.diagnostics_ui.outcome = None;
        if let Err(reason) = diagnostics::open_log_dir(kind) {
            self.diagnostics_ui.outcome = Some(DiagnosticOutcome::Failed {
                reason,
                kind,
                is_view: false,
            });
        }
        cx.notify();
    }

    pub(crate) fn view_latest_log(
        &mut self,
        kind: LogKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.diagnostics_ui.outcome = None;
        let job = cx.background_spawn(async move { diagnostics::read_latest_log(kind) });
        self.diagnostics_ui.reading = Some(cx.spawn_in(window, async move |view, cx| {
            let result = job.await;
            let _ = view.update_in(cx, |this, window, cx| {
                this.diagnostics_ui.reading = None;
                match result {
                    Ok(Some(preview)) => diagnostics::open_log_preview_dialog(preview, window, cx),
                    Ok(None) => this.diagnostics_ui.outcome = Some(DiagnosticOutcome::NoLogs),
                    Err(reason) => {
                        this.diagnostics_ui.outcome = Some(DiagnosticOutcome::Failed {
                            reason,
                            kind,
                            is_view: true,
                        });
                    }
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn render_sidebar(
        &self,
        narrow: bool,
        matches: &[SettingsSection],
        colors: &crate::theme::Tokens,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let query = self.search_query.trim();
        let has_query = !query.is_empty();

        let search_row = div()
            .flex()
            .items_center()
            .gap(px(4.))
            .child(
                div().flex_1().min_w_0().child(
                    Input::new(&self.search_input)
                        .small()
                        .min_h(px(34.))
                        .text_size(px(13.))
                        .prefix(icon("search").size(px(14.)).text_color(colors.muted))
                        .aria_label(t("settings.search.placeholder")),
                ),
            )
            .when(!self.search_query.is_empty(), |d| {
                d.child(
                    crate::controls::button("settings-search-clear")
                        .ghost()
                        .small()
                        .size(px(28.))
                        .icon(icon("close").size(px(14.)))
                        .accessibility_label(t("settings.search.clearAria"))
                        .tooltip(t("settings.search.clearTitle"))
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.clear_search(window, cx);
                        })),
                )
            });

        let head = div()
            .flex()
            .flex_col()
            .flex_none()
            .gap(colors.space(2))
            .pb(colors.space(3))
            .child(
                div()
                    .id("settings-title")
                    .role(Role::Heading)
                    .aria_level(2)
                    .mb(colors.space(1))
                    .text_size(px(20.))
                    .line_height(px(29.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(colors.text)
                    .child(t("settings.title")),
            )
            .child(search_row)
            .when(has_query, |d| {
                d.child(
                    div()
                        .id("settings-search-count")
                        .role(Role::Status)
                        .px(px(2.))
                        .text_size(px(11.))
                        .text_color(colors.muted)
                        .child(t_count(
                            "settings.search.sectionMatches",
                            matches.len() as i64,
                        )),
                )
            });

        let list = div()
            .id("settings-sidebar-list")
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            // The web list keeps a stable scrollbar gutter beside its items.
            .pr(px(12.))
            .children(SECTION_ORDER.into_iter().map(|section| {
                let meta = section_meta(section);
                let active = section == self.active_section;
                let dimmed = has_query && !matches.contains(&section);
                let label = t(meta.title);
                let tooltip = label.clone();
                let text_color = if active { colors.text } else { colors.muted };
                let icon_color = if active { colors.accent } else { colors.subtle };

                base::Button::new(SharedString::from(format!("settings-sec-{}", meta.id)))
                    .accessibility_label(label.clone())
                    .when(narrow, |btn| {
                        btn.tooltip(move |window, cx| {
                            Tooltip::new(tooltip.clone()).build(window, cx)
                        })
                    })
                    .when(active, |btn| {
                        btn.a11y_synthetic_children(|builder| {
                            builder.parent_node().set_aria_current(AriaCurrent::Page);
                        })
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.select_section(section, cx);
                    }))
                    .flex_row()
                    .justify_start()
                    .items_center()
                    .gap(px(10.))
                    .w_full()
                    .min_h(px(34.))
                    .px(px(9.))
                    .py(px(7.))
                    .rounded(colors.radius("md"))
                    .cursor_pointer()
                    .text_size(px(13.))
                    // The shell rail's 450, as `.settings-sidebar-item`.
                    .font_weight(FontWeight(450.))
                    .text_color(text_color)
                    .when(active, |btn| {
                        btn.bg(colors.surface_raised)
                            .font_weight(FontWeight::SEMIBOLD)
                    })
                    .when(dimmed, |btn| btn.opacity(0.4))
                    .hover(|btn| btn.bg(colors.surface).text_color(colors.text))
                    .child(
                        div()
                            .flex_none()
                            .text_color(icon_color)
                            .child(icon(meta.icon).size(px(16.))),
                    )
                    // The body's 1.45, as on the web; the kit button's own 1
                    // would cut the descenders off the truncated label.
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .line_height(relative(1.45))
                            .child(label),
                    )
            }));

        div()
            .id("settings-sidebar")
            .role(Role::Navigation)
            .aria_label(t("settings.sections.aria"))
            .flex()
            .flex_col()
            .flex_none()
            .w(px(if narrow { 168. } else { 220. }))
            .h_full()
            .min_h_0()
            .pr(colors.space(4))
            .border_r_1()
            .border_color(colors.border)
            .child(head)
            .child(list)
    }

    fn render_active_panels(
        &self,
        colors: &crate::theme::Tokens,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        match self.active_section {
            SettingsSection::General => vec![
                general::render_general_panel(
                    &self.core,
                    &self.settings.general,
                    &self.settings.events,
                    colors,
                )
                .into_any_element(),
                general::render_updates_panel(
                    &self.core,
                    &self.settings.updates,
                    &self.client_update,
                    self.settings.chat.use_24_hour_time,
                    colors,
                )
                .into_any_element(),
            ],
            SettingsSection::Appearance => appearance::render_appearance_panels(self, colors, cx),
            SettingsSection::Chat => chat::render_chat_panels(self, colors, cx),
            SettingsSection::Notifications => {
                notifications::render_notifications_panels(self, colors, cx)
            }
            SettingsSection::Account => {
                let mut panels = vec![
                    account::render_account_panel(&self.core, &self.auth, colors)
                        .into_any_element(),
                    account::render_discord_panel(&self.core, &self.settings.discord, colors)
                        .into_any_element(),
                    account::render_web_link_panel(&self.core, &self.settings.web_link, colors)
                        .into_any_element(),
                ];
                if let Some(steam) =
                    account::render_steam_panel(&self.core, &self.settings.game, colors)
                {
                    panels.push(steam.into_any_element());
                }
                panels
            }
            SettingsSection::Game => game::render_game_panels(self, colors, cx),
            SettingsSection::Paths => paths::render_paths_panels(self, colors, cx),
            SettingsSection::Cache => cache::render_cache_panels(
                &self.core,
                &self.settings.game,
                &self.settings.cache_info,
                &self.changelog_releases,
                colors,
                cx,
            ),
            SettingsSection::Connectivity => {
                connectivity::render_connectivity_panels(self, colors, cx)
            }
            SettingsSection::Diagnostics => {
                diagnostics::render_diagnostics_panels(self, colors, cx)
            }
        }
    }
}

impl Render for SettingsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = tokens(cx).clone();
        let narrow = window.viewport_size().width <= px(860.);
        let query = self.search_query.trim();
        let matches = self.search_index.matching_sections(query);
        let nothing_found = !query.is_empty() && matches.is_empty();

        let page_content: AnyElement = if nothing_found {
            div()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(colors.space(3))
                .py(px(64.))
                .child(
                    div()
                        .text_color(colors.muted)
                        .child(icon("search").size(px(24.))),
                )
                .child(
                    div()
                        .text_size(px(14.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(colors.text)
                        .child(t_args("settings.search.empty", &[("query", query)])),
                )
                .into_any_element()
        } else {
            let meta = section_meta(self.active_section);
            let panels = self.render_active_panels(&colors, cx);
            div()
                .flex()
                .flex_col()
                .max_w(px(876.))
                .w_full()
                .pb(px(32.))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(4.))
                        .pb(px(20.))
                        .child(
                            div()
                                .id("settings-page-title")
                                .role(Role::Heading)
                                .aria_level(3)
                                .text_size(px(20.))
                                .line_height(px(24.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(colors.text)
                                .child(t(meta.title)),
                        )
                        .child(
                            div()
                                .text_size(px(12.))
                                .line_height(px(17.))
                                .text_color(colors.muted)
                                .child(t(meta.description)),
                        ),
                )
                .child(div().flex().flex_col().gap(px(28.)).children(panels))
                .into_any_element()
        };

        div()
            .id("settings-view")
            .size_full()
            .min_h_0()
            .min_w_0()
            .pt(crate::theme::page_padding(cx))
            .px(crate::theme::page_padding(cx))
            .pb(px(18.))
            .flex()
            .flex_row()
            .gap(if narrow { colors.space(4) } else { px(24.) })
            .text_size(px(13.))
            .child(self.render_sidebar(narrow, &matches, &colors, cx))
            .child(
                div()
                    .id("settings-page-scroll")
                    .track_scroll(&self.page_scroll)
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .h_full()
                    .overflow_y_scroll()
                    .pr(px(4.))
                    .child(page_content),
            )
    }
}
