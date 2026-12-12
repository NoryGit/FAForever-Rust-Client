//! Game settings, Linux runtime status, and Companion programs panels.
//!
//! Ports `GameSettingsSection.tsx`, `LinuxRuntimeSettings.tsx`,
//! `CompanionProgramsSettings.tsx`, and `linuxRuntimeText.ts`.

use std::collections::BTreeMap;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};

use faf_domain::state::settings::{
    CompanionCommand, CompanionProgramPatch, GamePreferencesPatch, MAX_COMPANION_PROGRAMS,
    MAX_MAP_GENERATOR_INSTANCES,
};
use faf_domain::state::{
    CompanionLaunches, CompanionOutcome, CompanionProgram, CompanionRun, CompanionTiming,
    GamePreferences, LinuxDistribution, LinuxPrerequisite, LinuxRuntimeCommand,
    LinuxRuntimeComponent, LinuxRuntimeStatus, LinuxRuntimeStep, SettingsCommand,
};
use gpui_kit::component::button::Button;
use gpui_kit::component::input::{Input, InputEvent, InputState, Textarea, TextareaState};
use gpui_kit::component::{Disableable, Sizable};
use gpui_kit::prelude::*;
use gpui_kit::*;

use crate::core::Core;
use crate::i18n::{t, t_args};
use crate::theme::Tokens;

use super::controls::{
    choice_menu, file_name_of, format_unix_short_datetime, setting_block, setting_row,
    setting_switch, settings_group, status_notice, NoticeAction, NoticeTone,
};

const USER_NAMESPACES_COMMAND: &str = r#"echo "kernel.apparmor_restrict_unprivileged_userns = 0" | sudo tee /etc/sysctl.d/99-allow-userns.conf"#;

static NEXT_COMPANION_SEQ: AtomicU64 = AtomicU64::new(1);

fn new_companion_id() -> String {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis());
    let seq = NEXT_COMPANION_SEQ.fetch_add(1, Ordering::Relaxed);
    format!("companion-{stamp:x}-{seq}")
}

fn game_needs_launch_wrapper() -> bool {
    !cfg!(target_os = "windows")
}

fn dispatch_game(core: &Entity<Core>, patch: GamePreferencesPatch, cx: &App) {
    core.read(cx).dispatch(SettingsCommand::PatchGame {
        patch: Box::new(patch),
    });
}

/// Per-companion editable text draft handles.
pub struct CompanionDraftInputs {
    pub name: Entity<InputState>,
    pub program: Entity<InputState>,
    pub arguments: Entity<InputState>,
    pub working_dir: Entity<InputState>,
    pub skip_if_running: Entity<InputState>,
    pub stored_snapshot: (String, String, String, String, String),
    pub _subs: Vec<Subscription>,
}

impl CompanionDraftInputs {
    fn snapshot(entry: &CompanionProgram) -> (String, String, String, String, String) {
        (
            entry.name.clone(),
            entry.program.clone(),
            entry.arguments.clone(),
            entry.working_dir.clone(),
            entry.skip_if_running.clone(),
        )
    }

    fn new(
        entry: &CompanionProgram,
        window: &mut Window,
        cx: &mut Context<super::SettingsView>,
    ) -> Self {
        let id = entry.id.clone();
        let make = |value: &str,
                    placeholder: String,
                    window: &mut Window,
                    cx: &mut Context<super::SettingsView>| {
            cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder(placeholder)
                    .default_value(value.to_string())
            })
        };
        let file_placeholder = file_name_of(&entry.program).to_string();
        let name = make(&entry.name, file_placeholder, window, cx);
        let program = make(&entry.program, String::new(), window, cx);
        let arguments = make(&entry.arguments, String::new(), window, cx);
        let working_dir = make(
            &entry.working_dir,
            t("settings.game.companions.workingDirPlaceholder"),
            window,
            cx,
        );
        let skip_if_running = make(
            &entry.skip_if_running,
            t("settings.game.companions.skipIfRunningPlaceholder"),
            window,
            cx,
        );

        let mut subs = Vec::new();
        for input in [&name, &program, &arguments, &working_dir, &skip_if_running] {
            let save_id = id.clone();
            subs.push(cx.subscribe_in(
                input,
                window,
                move |this, entity, event: &InputEvent, window, cx| match event {
                    InputEvent::Change => cx.notify(),
                    InputEvent::PressEnter { .. }
                        if entity.update(cx, |s, cx| s.marked_text_range(window, cx).is_none()) =>
                    {
                        this.save_companion_draft(&save_id, cx);
                    }
                    _ => {}
                },
            ));
        }

        Self {
            name,
            program,
            arguments,
            working_dir,
            skip_if_running,
            stored_snapshot: Self::snapshot(entry),
            _subs: subs,
        }
    }

    fn current_values(&self, cx: &App) -> (String, String, String, String, String) {
        (
            self.name.read(cx).value().to_string(),
            self.program.read(cx).value().to_string(),
            self.arguments.read(cx).value().to_string(),
            self.working_dir.read(cx).value().to_string(),
            self.skip_if_running.read(cx).value().to_string(),
        )
    }

    pub fn is_dirty(&self, cx: &App) -> bool {
        self.current_values(cx) != self.stored_snapshot
    }

    fn sync_if_stored_changed(
        &mut self,
        entry: &CompanionProgram,
        window: &mut Window,
        cx: &mut App,
    ) {
        let next = Self::snapshot(entry);
        if next != self.stored_snapshot {
            self.name
                .update(cx, |i, cx| i.set_value(next.0.clone(), window, cx));
            self.program
                .update(cx, |i, cx| i.set_value(next.1.clone(), window, cx));
            self.arguments
                .update(cx, |i, cx| i.set_value(next.2.clone(), window, cx));
            self.working_dir
                .update(cx, |i, cx| i.set_value(next.3.clone(), window, cx));
            self.skip_if_running
                .update(cx, |i, cx| i.set_value(next.4.clone(), window, cx));
            self.stored_snapshot = next;
        }
    }
}

pub struct GameUiState {
    pub wrapper_input: Entity<InputState>,
    pub persisted_wrapper: String,
    pub arguments_textarea: Entity<TextareaState>,
    pub persisted_arguments: String,
    pub automatic_instances: Option<u32>,
    pub companions: BTreeMap<String, CompanionDraftInputs>,
    pub debugger: DebuggerUi,
    pub _subscriptions: Vec<Subscription>,
}

impl GameUiState {
    pub fn new(
        prefs: &GamePreferences,
        window: &mut Window,
        cx: &mut Context<super::SettingsView>,
    ) -> Self {
        let persisted_wrapper = prefs.launch_wrapper.clone();
        let persisted_arguments = prefs.additional_arguments.join("\n");

        let wrapper_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(t("settings.game.launchWrapperLabel"))
                .default_value(persisted_wrapper.clone())
        });
        let arguments_textarea = cx.new(|cx| {
            TextareaState::new(window, cx)
                .rows(4)
                .placeholder("/windowed\n/size\n1920\n1080")
                .default_value(persisted_arguments.clone())
        });

        let mut subs = Vec::new();
        subs.push(cx.subscribe_in(
            &wrapper_input,
            window,
            |this, input, event: &InputEvent, window, cx| match event {
                InputEvent::Change => cx.notify(),
                InputEvent::Blur => this.commit_launch_wrapper(cx),
                InputEvent::PressEnter { .. }
                    if input.update(cx, |s, cx| s.marked_text_range(window, cx).is_none()) =>
                {
                    this.commit_launch_wrapper(cx);
                }
                _ => {}
            },
        ));
        subs.push(cx.subscribe(
            &arguments_textarea,
            |this, _, event: &InputEvent, cx| match event {
                InputEvent::Change => cx.notify(),
                InputEvent::Blur => this.commit_additional_arguments(cx),
                _ => {}
            },
        ));

        let mut state = Self {
            wrapper_input,
            persisted_wrapper,
            arguments_textarea,
            persisted_arguments,
            automatic_instances: None,
            companions: BTreeMap::new(),
            debugger: DebuggerUi::default(),
            _subscriptions: subs,
        };
        state.sync_companions(&prefs.companions, window, cx);
        state
    }

    pub fn sync_from_state(
        &mut self,
        prefs: &GamePreferences,
        window: &mut Window,
        cx: &mut Context<super::SettingsView>,
    ) {
        if self.persisted_wrapper != prefs.launch_wrapper {
            self.persisted_wrapper = prefs.launch_wrapper.clone();
            let val = self.persisted_wrapper.clone();
            self.wrapper_input
                .update(cx, |i, cx| i.set_value(val, window, cx));
        }
        let next_args = prefs.additional_arguments.join("\n");
        if self.persisted_arguments != next_args {
            self.persisted_arguments = next_args.clone();
            self.arguments_textarea
                .update(cx, |i, cx| i.set_value(next_args, window, cx));
        }
        self.sync_companions(&prefs.companions, window, cx);
    }

    fn sync_companions(
        &mut self,
        entries: &[CompanionProgram],
        window: &mut Window,
        cx: &mut Context<super::SettingsView>,
    ) {
        self.companions
            .retain(|id, _| entries.iter().any(|e| &e.id == id));
        for entry in entries {
            if let Some(existing) = self.companions.get_mut(&entry.id) {
                existing.sync_if_stored_changed(entry, window, cx);
            } else {
                let inputs = CompanionDraftInputs::new(entry, window, cx);
                self.companions.insert(entry.id.clone(), inputs);
            }
        }
    }

    pub fn refresh_placeholders(&self, window: &mut Window, cx: &mut App) {
        self.wrapper_input.update(cx, |i, cx| {
            i.set_placeholder(t("settings.game.launchWrapperLabel"), window, cx);
        });
        for draft in self.companions.values() {
            draft.working_dir.update(cx, |i, cx| {
                i.set_placeholder(
                    t("settings.game.companions.workingDirPlaceholder"),
                    window,
                    cx,
                );
            });
            draft.skip_if_running.update(cx, |i, cx| {
                i.set_placeholder(
                    t("settings.game.companions.skipIfRunningPlaceholder"),
                    window,
                    cx,
                );
            });
        }
    }

    pub fn companion_patch_command(
        &self,
        id: &str,
        cx: &App,
    ) -> Option<(CompanionCommand, CompanionProgramPatch, CompanionCommand)> {
        let draft = self.companions.get(id)?;
        let (name, program, arguments, working_dir, skip_if_running) = draft.current_values(cx);
        let base = CompanionCommand {
            program: draft.stored_snapshot.1.clone(),
            arguments: draft.stored_snapshot.2.clone(),
            working_dir: draft.stored_snapshot.3.clone(),
        };
        let expected = CompanionCommand {
            program: program.clone(),
            arguments: arguments.clone(),
            working_dir: working_dir.clone(),
        };
        let patch = CompanionProgramPatch {
            name: Some(name),
            program: Some(program),
            arguments: Some(arguments),
            working_dir: Some(working_dir),
            skip_if_running: Some(skip_if_running),
            ..Default::default()
        };
        Some((base, patch, expected))
    }
}

pub fn render_game_panels(
    view: &super::SettingsView,
    colors: &Tokens,
    cx: &mut Context<super::SettingsView>,
) -> Vec<AnyElement> {
    let core = &view.core;
    let prefs = &view.settings.game;

    // Group 1: General game behaviour
    let mut group1: Vec<AnyElement> = Vec::new();
    let core_cd = core.clone();
    group1.push(
        setting_row(
            t("settings.game.confirmDownloads"),
            Some(t("settings.game.confirmDownloadsHint")),
            None,
            None,
            setting_switch(
                "settings-game-confirm-downloads",
                prefs.confirm_downloads_before_joining,
                false,
                t("settings.game.confirmDownloads"),
                move |confirm_downloads_before_joining, _, cx| {
                    dispatch_game(
                        &core_cd,
                        GamePreferencesPatch {
                            confirm_downloads_before_joining: Some(
                                confirm_downloads_before_joining,
                            ),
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

    let core_jp = core.clone();
    group1.push(
        setting_row(
            t("settings.game.showJoinProgress"),
            Some(t("settings.game.showJoinProgressHint")),
            None,
            None,
            setting_switch(
                "settings-game-join-progress",
                prefs.show_join_progress,
                false,
                t("settings.game.showJoinProgress"),
                move |show_join_progress, _, cx| {
                    dispatch_game(
                        &core_jp,
                        GamePreferencesPatch {
                            show_join_progress: Some(show_join_progress),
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

    let core_rp = core.clone();
    group1.push(
        setting_row(
            t("settings.game.showReplayProgress"),
            Some(t("settings.game.showReplayProgressHint")),
            None,
            None,
            setting_switch(
                "settings-game-replay-progress",
                prefs.show_replay_progress,
                false,
                t("settings.game.showReplayProgress"),
                move |show_replay_progress, _, cx| {
                    dispatch_game(
                        &core_rp,
                        GamePreferencesPatch {
                            show_replay_progress: Some(show_replay_progress),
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

    let core_ag = core.clone();
    group1.push(
        setting_row(
            t("settings.game.autoGenerateMaps"),
            None,
            None,
            None,
            setting_switch(
                "settings-game-auto-generate",
                prefs.auto_generate_maps,
                false,
                t("settings.game.autoGenerateMaps"),
                move |auto_generate_maps, _, cx| {
                    dispatch_game(
                        &core_ag,
                        GamePreferencesPatch {
                            auto_generate_maps: Some(auto_generate_maps),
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

    let core_au = core.clone();
    group1.push(
        setting_row(
            t("settings.game.autoUpdateMapAndMods"),
            Some(t("settings.game.autoUpdateMapAndModsHint")),
            None,
            None,
            setting_switch(
                "settings-game-auto-update-mods",
                prefs.auto_update_map_and_mods,
                false,
                t("settings.game.autoUpdateMapAndMods"),
                move |auto_update_map_and_mods, _, cx| {
                    dispatch_game(
                        &core_au,
                        GamePreferencesPatch {
                            auto_update_map_and_mods: Some(auto_update_map_and_mods),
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

    // Map generator parallel instances
    let hw_cores = std::thread::available_parallelism()
        .map_or(4, |n| n.get() as u32)
        .max(prefs.map_generator_instances)
        .clamp(1, MAX_MAP_GENERATOR_INSTANCES);
    let auto_label = view.game_ui.automatic_instances.map_or_else(
        || t("settings.game.mapGeneratorInstances.automaticPending"),
        |count| {
            t_args(
                "settings.game.mapGeneratorInstances.automatic",
                &[("count", &count.to_string())],
            )
        },
    );
    let mut inst_choices = vec![(0u32, auto_label.clone())];
    for c in 1..=hw_cores {
        inst_choices.push((c, c.to_string()));
    }
    let inst_current = if prefs.map_generator_instances == 0 {
        auto_label
    } else {
        prefs.map_generator_instances.to_string()
    };
    let core_inst = core.clone();
    group1.push(
        setting_row(
            t("settings.game.mapGeneratorInstances"),
            Some(t("settings.game.mapGeneratorInstancesHint")),
            None,
            None,
            choice_menu(
                "settings-game-mapgen-instances",
                inst_current,
                t("settings.game.mapGeneratorInstances"),
                inst_choices,
                prefs.map_generator_instances,
                false,
                220.,
                move |count, _, cx| {
                    dispatch_game(
                        &core_inst,
                        GamePreferencesPatch {
                            map_generator_instances: Some(count.min(MAX_MAP_GENERATOR_INSTANCES)),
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

    // Group 2: Launch options
    let mut group2: Vec<AnyElement> = Vec::new();
    if cfg!(target_os = "windows") {
        let core_bw = core.clone();
        group2.push(
            setting_row(
                t("settings.game.borderlessWindow"),
                Some(t("settings.game.borderlessWindowHint")),
                None,
                None,
                setting_switch(
                    "settings-game-borderless",
                    prefs.borderless_window,
                    false,
                    t("settings.game.borderlessWindow"),
                    move |borderless_window, _, cx| {
                        dispatch_game(
                            &core_bw,
                            GamePreferencesPatch {
                                borderless_window: Some(borderless_window),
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
        group2.push(render_debugger(view, colors, cx));
    }

    let core_mi = core.clone();
    group2.push(
        setting_row(
            t("settings.game.multipleInstances"),
            Some(t("settings.game.multipleInstancesHint")),
            None,
            None,
            setting_switch(
                "settings-game-multiple-instances",
                prefs.allow_multiple_instances,
                false,
                t("settings.game.multipleInstances"),
                move |allow_multiple_instances, _, cx| {
                    dispatch_game(
                        &core_mi,
                        GamePreferencesPatch {
                            allow_multiple_instances: Some(allow_multiple_instances),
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

    let core_fa = core.clone();
    group2.push(
        setting_row(
            t("settings.game.forceAffinity"),
            Some(t("settings.game.forceAffinityHint")),
            None,
            None,
            setting_switch(
                "settings-game-force-affinity",
                prefs.force_affinity,
                false,
                t("settings.game.forceAffinity"),
                move |force_affinity, _, cx| {
                    dispatch_game(
                        &core_fa,
                        GamePreferencesPatch {
                            force_affinity: Some(force_affinity),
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

    let core_pl = core.clone();
    group2.push(
        setting_row(
            t("settings.game.pipeLiveReplay"),
            Some(t("settings.game.pipeLiveReplayHint")),
            None,
            None,
            setting_switch(
                "settings-game-pipe-live-replay",
                prefs.pipe_live_replay,
                false,
                t("settings.game.pipeLiveReplay"),
                move |pipe_live_replay, _, cx| {
                    dispatch_game(
                        &core_pl,
                        GamePreferencesPatch {
                            pipe_live_replay: Some(pipe_live_replay),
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

    // Linux runtime (on non-Windows, or whenever backend reports a non-NotNeeded status)
    if game_needs_launch_wrapper() || view.linux_runtime != LinuxRuntimeStatus::NotNeeded {
        group2.push(
            render_linux_runtime_block(
                core,
                &view.linux_runtime,
                !prefs.launch_wrapper.trim().is_empty(),
                colors,
            )
            .into_any_element(),
        );
    }

    // Launch wrapper
    let wrapper_dirty =
        view.game_ui.wrapper_input.read(cx).value().trim() != view.game_ui.persisted_wrapper;
    let wrapper_hint = if game_needs_launch_wrapper() {
        t("settings.game.launchWrapperHint")
    } else {
        t("settings.game.launchWrapperHintWindows")
    };
    let wrapper_note = if game_needs_launch_wrapper() {
        t("settings.game.launchWrapperNote")
    } else {
        t("settings.game.launchWrapperNoteWindows")
    };
    group2.push(
        setting_block(colors)
            .child(
                div()
                    .text_size(px(13.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(colors.text)
                    .child(t("settings.game.launchWrapperLabel")),
            )
            .child(
                div()
                    .max_w(px(520.))
                    .text_size(px(12.))
                    .text_color(colors.muted)
                    .child(wrapper_hint),
            )
            .child(
                Input::new(&view.game_ui.wrapper_input)
                    .small()
                    .min_h(px(34.))
                    .text_size(crate::text_scale::body())
                    .aria_label(t("settings.game.launchWrapperLabel")),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(colors.space(3))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(px(12.))
                            .text_color(colors.muted)
                            .child(wrapper_note),
                    )
                    .child(
                        crate::controls::button("settings-game-wrapper-save")
                            .h(px(32.))
                            .disabled(!wrapper_dirty)
                            .label(t("settings.game.saveArguments"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.commit_launch_wrapper(cx);
                            })),
                    ),
            )
            .into_any_element(),
    );

    // Additional launch arguments
    let args_dirty =
        view.game_ui.arguments_textarea.read(cx).value() != view.game_ui.persisted_arguments;
    group2.push(
        setting_block(colors)
            .child(
                div()
                    .text_size(px(13.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(colors.text)
                    .child(t("settings.game.argumentsLabel")),
            )
            .child(
                div()
                    .max_w(px(520.))
                    .text_size(px(12.))
                    .text_color(colors.muted)
                    .child(t("settings.game.argumentsHint")),
            )
            .child(
                Textarea::new(&view.game_ui.arguments_textarea)
                    .aria_label(t("settings.game.additionalGameLaunch")),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(colors.space(3))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(px(12.))
                            .text_color(colors.muted)
                            .child(t("settings.game.argumentsNote")),
                    )
                    .child(
                        crate::controls::button("settings-game-args-save")
                            .h(px(32.))
                            .disabled(!args_dirty)
                            .label(t("settings.game.saveArguments"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.commit_additional_arguments(cx);
                            })),
                    ),
            )
            .into_any_element(),
    );

    // Group 3: Companion programs
    let companions_group = render_companions_group(view, colors, cx);

    vec![
        settings_group("settings-group-game-main", None, group1, colors).into_any_element(),
        settings_group(
            "settings-group-game-launch",
            Some(t("settings.game.group.launch")),
            group2,
            colors,
        )
        .into_any_element(),
        companions_group.into_any_element(),
    ]
}

/// The FAF debugger beside its switch: the copy on disk and its download.
#[derive(Default)]
pub struct DebuggerUi {
    /// `None` until the disk has been read, `Some(None)` with nothing
    /// downloaded, an empty version when it is unknown.
    pub version: Option<Option<String>>,
    pub updating: bool,
    pub error: Option<String>,
    read: Option<Task<()>>,
    download: Option<Task<()>>,
}

/// Download the newest FAF debugger on a runtime of its own: the download
/// client needs Tokio, and nothing else in the client waits on it.
fn download_debugger() -> Result<String, String> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|error| error.to_string())?
        .block_on(faf_app::infra::fa_debugger::update())
}

impl super::SettingsView {
    /// Read which debugger release is on disk, for the line under its switch.
    pub(crate) fn read_debugger_version(&mut self, cx: &mut Context<Self>) {
        if !cfg!(target_os = "windows") {
            return;
        }
        let read = cx
            .background_executor()
            .spawn(async { faf_app::infra::fa_debugger::installed_version() });
        self.game_ui.debugger.read = Some(cx.spawn(async move |this, cx| {
            let version = read.await;
            let _ = this.update(cx, |this, cx| {
                this.game_ui.debugger.version = Some(version);
                cx.notify();
            });
        }));
    }

    /// Fetch the newest debugger. Switching it on fetches too, as the Java
    /// client does; when that fails with no copy on disk the switch goes back
    /// off, since it would start nothing. An older copy keeps it on.
    fn update_debugger(&mut self, switched_on: bool, cx: &mut Context<Self>) {
        let debugger = &mut self.game_ui.debugger;
        if debugger.updating {
            return;
        }
        debugger.updating = true;
        debugger.error = None;
        let had_copy = matches!(debugger.version, Some(Some(_)));
        let core = self.core.clone();
        let download = cx
            .background_executor()
            .spawn(async { download_debugger() });
        debugger.download = Some(cx.spawn(async move |this, cx| {
            let result = download.await;
            let _ = this.update(cx, |this, cx| {
                let debugger = &mut this.game_ui.debugger;
                debugger.updating = false;
                match result {
                    Ok(version) => debugger.version = Some(Some(version)),
                    Err(reason) => {
                        debugger.error = Some(t_args(
                            "settings.game.fafDebugger.failed",
                            &[("reason", &reason)],
                        ));
                        if switched_on && !had_copy {
                            dispatch_game(
                                &core,
                                GamePreferencesPatch {
                                    faf_debugger: Some(false),
                                    ..Default::default()
                                },
                                cx,
                            );
                        }
                    }
                }
                cx.notify();
            });
        }));
    }
}

/// "Use FAF Debugger when starting Forged Alliance", with the copy on disk
/// and a button that fetches the newest under it. Windows only.
fn render_debugger(
    view: &super::SettingsView,
    colors: &Tokens,
    cx: &mut Context<super::SettingsView>,
) -> AnyElement {
    let debugger = &view.game_ui.debugger;
    let enabled = view.settings.game.faf_debugger;
    let status = if debugger.updating {
        t("settings.game.fafDebugger.updating")
    } else {
        match &debugger.version {
            None => String::new(),
            Some(None) => t("settings.game.fafDebugger.notDownloaded"),
            Some(Some(version)) if version.is_empty() => {
                t("settings.game.fafDebugger.versionUnknown")
            }
            Some(Some(version)) => {
                t_args("settings.game.fafDebugger.version", &[("version", version)])
            }
        }
    };
    let core = view.core.clone();
    let this = cx.entity().downgrade();
    div()
        .flex()
        .flex_col()
        .child(setting_row(
            t("settings.game.fafDebugger"),
            Some(t("settings.game.fafDebuggerHint")),
            debugger.error.clone(),
            Some(t("settings.game.experimentalBadge")),
            setting_switch(
                "settings-game-faf-debugger",
                enabled,
                false,
                t("settings.game.fafDebugger"),
                move |on, _, cx| {
                    dispatch_game(
                        &core,
                        GamePreferencesPatch {
                            faf_debugger: Some(on),
                            ..Default::default()
                        },
                        cx,
                    );
                    if on {
                        let _ = this.update(cx, |view, cx| view.update_debugger(true, cx));
                    }
                },
            ),
            colors,
        ))
        // The copy on disk hangs from the switch without a rule between
        // them, so it reads as part of that setting.
        .child(
            div()
                .flex()
                .items_center()
                .justify_end()
                .gap(colors.space(3))
                .pb(px(12.))
                .child(
                    div()
                        .text_size(px(12.))
                        .text_color(colors.muted)
                        .child(status),
                )
                .child(
                    crate::controls::button("settings-game-faf-debugger-update")
                        .h(px(32.))
                        .label(t("settings.game.fafDebugger.update"))
                        .disabled(debugger.updating)
                        .on_click(cx.listener(|view, _, _, cx| view.update_debugger(false, cx))),
                ),
        )
        .into_any_element()
}

fn component_name(component: LinuxRuntimeComponent) -> &'static str {
    match component {
        LinuxRuntimeComponent::Proton => "GE-Proton",
        LinuxRuntimeComponent::SteamRuntime => "Steam Linux Runtime",
        LinuxRuntimeComponent::Dxvk => "DXVK",
        LinuxRuntimeComponent::DirectX => "DirectX",
    }
}

fn linux_download_step(component: LinuxRuntimeComponent) -> String {
    t_args(
        "settings.game.linuxRuntime.step.downloading",
        &[("component", component_name(component))],
    )
}

fn linux_install_step(step: LinuxRuntimeStep) -> String {
    match step {
        LinuxRuntimeStep::Unpacking { component } => t_args(
            "settings.game.linuxRuntime.step.unpacking",
            &[("component", component_name(component))],
        ),
        LinuxRuntimeStep::CreatingPrefix => t("settings.game.linuxRuntime.step.creatingPrefix"),
        LinuxRuntimeStep::InstallingDirectX => {
            t("settings.game.linuxRuntime.step.installingDirectX")
        }
        LinuxRuntimeStep::InstallingDxvk => t("settings.game.linuxRuntime.step.installingDxvk"),
    }
}

pub(crate) fn linux_runtime_install_step(status: &LinuxRuntimeStatus) -> Option<String> {
    match *status {
        LinuxRuntimeStatus::Downloading { component, .. } => Some(linux_download_step(component)),
        LinuxRuntimeStatus::Installing { step } => Some(linux_install_step(step)),
        _ => None,
    }
}

fn prerequisite_key(item: LinuxPrerequisite) -> &'static str {
    match item {
        LinuxPrerequisite::Bubblewrap => "settings.game.linuxRuntime.prereq.bubblewrap",
        LinuxPrerequisite::UserNamespaces => "settings.game.linuxRuntime.prereq.userNamespaces",
        LinuxPrerequisite::Vulkan64 => "settings.game.linuxRuntime.prereq.vulkan64",
        LinuxPrerequisite::Vulkan32 => "settings.game.linuxRuntime.prereq.vulkan32",
        LinuxPrerequisite::Xz => "settings.game.linuxRuntime.prereq.xz",
        LinuxPrerequisite::ForgedAlliance => "settings.game.linuxRuntime.prereq.forgedAlliance",
    }
}

pub fn linux_install_command(
    distribution: LinuxDistribution,
    missing: &[LinuxPrerequisite],
) -> Option<String> {
    if distribution == LinuxDistribution::Other {
        return None;
    }
    let packaged = [
        LinuxPrerequisite::Bubblewrap,
        LinuxPrerequisite::Xz,
        LinuxPrerequisite::Vulkan64,
        LinuxPrerequisite::Vulkan32,
    ];
    let names: Vec<&str> = packaged
        .into_iter()
        .filter(|item| missing.contains(item))
        .map(|item| match (distribution, item) {
            (LinuxDistribution::Debian, LinuxPrerequisite::Bubblewrap) => "bubblewrap",
            (LinuxDistribution::Debian, LinuxPrerequisite::Xz) => "xz-utils",
            (LinuxDistribution::Debian, LinuxPrerequisite::Vulkan64) => "libvulkan1:amd64",
            (LinuxDistribution::Debian, LinuxPrerequisite::Vulkan32) => "libvulkan1:i386",
            (LinuxDistribution::Fedora, LinuxPrerequisite::Bubblewrap) => "bubblewrap",
            (LinuxDistribution::Fedora, LinuxPrerequisite::Xz) => "xz",
            (LinuxDistribution::Fedora, LinuxPrerequisite::Vulkan64) => "vulkan-loader.x86_64",
            (LinuxDistribution::Fedora, LinuxPrerequisite::Vulkan32) => "vulkan-loader.i686",
            (LinuxDistribution::Arch, LinuxPrerequisite::Bubblewrap) => "bubblewrap",
            (LinuxDistribution::Arch, LinuxPrerequisite::Xz) => "xz",
            (LinuxDistribution::Arch, LinuxPrerequisite::Vulkan64) => "vulkan-icd-loader",
            (LinuxDistribution::Arch, LinuxPrerequisite::Vulkan32) => "lib32-vulkan-icd-loader",
            _ => "",
        })
        .filter(|s| !s.is_empty())
        .collect();
    if names.is_empty() {
        return None;
    }
    let joined = names.join(" ");
    Some(match distribution {
        LinuxDistribution::Debian => {
            if missing.contains(&LinuxPrerequisite::Vulkan32) {
                format!("sudo dpkg --add-architecture i386 && sudo apt update && sudo apt install {joined}")
            } else {
                format!("sudo apt update && sudo apt install {joined}")
            }
        }
        LinuxDistribution::Fedora => format!("sudo dnf install {joined}"),
        LinuxDistribution::Arch => format!("sudo pacman -Syu {joined}"),
        LinuxDistribution::Other => return None,
    })
}

fn render_linux_runtime_block(
    core: &Entity<Core>,
    status: &LinuxRuntimeStatus,
    own_command: bool,
    colors: &Tokens,
) -> Div {
    let mut block = setting_block(colors)
        .child(
            div()
                .text_size(px(13.))
                .font_weight(FontWeight::MEDIUM)
                .text_color(colors.text)
                .child(t("settings.game.linuxRuntime.label")),
        )
        .child(
            div()
                .max_w(px(520.))
                .text_size(px(12.))
                .text_color(colors.muted)
                .child(t("settings.game.linuxRuntime.hint")),
        );

    match status {
        LinuxRuntimeStatus::NotNeeded if own_command => {
            block = block.child(status_notice(
                "linux-runtime-own",
                NoticeTone::Info,
                t("settings.game.linuxRuntime.ownCommand"),
                None,
                colors,
            ));
        }
        LinuxRuntimeStatus::NotNeeded => {}
        LinuxRuntimeStatus::Ready => {
            block = block.child(status_notice(
                "linux-runtime-ready",
                NoticeTone::Info,
                t("settings.game.linuxRuntime.ready"),
                None,
                colors,
            ));
        }
        LinuxRuntimeStatus::Checking => {
            block = block.child(status_notice(
                "linux-runtime-checking",
                NoticeTone::Busy,
                t("settings.game.linuxRuntime.step.checking"),
                None,
                colors,
            ));
        }
        LinuxRuntimeStatus::Downloading {
            component,
            downloaded_bytes,
            total_bytes,
        } => {
            let step = linux_download_step(*component);
            let msg = if *total_bytes > 0 {
                let pct = ((*downloaded_bytes as u64 * 100) / *total_bytes as u64).min(100);
                format!("{step} ({pct}%)")
            } else {
                step
            };
            let core_c = core.clone();
            let action: NoticeAction =
                Rc::new(move |_, cx| core_c.read(cx).dispatch(LinuxRuntimeCommand::Cancel));
            block = block.child(status_notice(
                "linux-runtime-dl",
                NoticeTone::Busy,
                msg,
                Some((t("settings.game.linuxRuntime.cancel"), action)),
                colors,
            ));
        }
        LinuxRuntimeStatus::Installing { step } => {
            let msg = linux_install_step(*step);
            let core_c = core.clone();
            let action: NoticeAction =
                Rc::new(move |_, cx| core_c.read(cx).dispatch(LinuxRuntimeCommand::Cancel));
            block = block.child(status_notice(
                "linux-runtime-inst",
                NoticeTone::Busy,
                msg,
                Some((t("settings.game.linuxRuntime.cancel"), action)),
                colors,
            ));
        }
        LinuxRuntimeStatus::Failed { reason } => {
            let core_p = core.clone();
            let action: NoticeAction =
                Rc::new(move |_, cx| core_p.read(cx).dispatch(LinuxRuntimeCommand::Prepare));
            block = block.child(status_notice(
                "linux-runtime-failed",
                NoticeTone::Error,
                t_args("settings.game.linuxRuntime.failed", &[("reason", reason)]),
                Some((t("settings.game.linuxRuntime.retry"), action)),
                colors,
            ));
        }
        LinuxRuntimeStatus::Missing {
            prerequisites,
            distribution,
        } => {
            let core_p = core.clone();
            let action: NoticeAction =
                Rc::new(move |_, cx| core_p.read(cx).dispatch(LinuxRuntimeCommand::Prepare));
            block = block.child(status_notice(
                "linux-runtime-missing",
                NoticeTone::Error,
                t("settings.game.linuxRuntime.missing"),
                Some((t("settings.game.linuxRuntime.check"), action)),
                colors,
            ));
            let mut list = div().flex().flex_col().gap(px(4.)).pl(px(16.));
            for &item in prerequisites {
                list = list.child(
                    div()
                        .text_size(px(12.))
                        .text_color(colors.text)
                        .child(format!("\u{2022} {}", t(prerequisite_key(item)))),
                );
            }
            block = block.child(list);
            if let Some(cmd) = linux_install_command(*distribution, prerequisites) {
                block = block
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(colors.muted)
                            .child(t("settings.game.linuxRuntime.commandHint")),
                    )
                    .child(
                        div()
                            .px(colors.space(3))
                            .py(colors.space(2))
                            .bg(colors.surface_raised)
                            .border_1()
                            .border_color(colors.border)
                            .rounded(colors.radius("sm"))
                            .text_size(px(12.))
                            .text_color(colors.text)
                            .child(cmd),
                    );
            }
            if prerequisites.contains(&LinuxPrerequisite::Vulkan32) {
                block = block.child(
                    div()
                        .text_size(px(12.))
                        .text_color(colors.muted)
                        .child(t("settings.game.linuxRuntime.drivers")),
                );
                if *distribution == LinuxDistribution::Arch {
                    block = block.child(
                        div()
                            .text_size(px(12.))
                            .text_color(colors.muted)
                            .child(t("settings.game.linuxRuntime.archMultilib")),
                    );
                }
            }
            if prerequisites.contains(&LinuxPrerequisite::UserNamespaces) {
                block = block
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(colors.muted)
                            .child(t("settings.game.linuxRuntime.userNamespacesHint")),
                    )
                    .child(
                        div()
                            .px(colors.space(3))
                            .py(colors.space(2))
                            .bg(colors.surface_raised)
                            .border_1()
                            .border_color(colors.border)
                            .rounded(colors.radius("sm"))
                            .text_size(px(12.))
                            .text_color(colors.text)
                            .child(USER_NAMESPACES_COMMAND),
                    );
            }
        }
    }

    block
}

fn launches_label(launches: CompanionLaunches) -> String {
    match launches {
        CompanionLaunches::Games => t("settings.game.companions.launches.games"),
        CompanionLaunches::Replays => t("settings.game.companions.launches.replays"),
        CompanionLaunches::Both => t("settings.game.companions.launches.both"),
    }
}

fn timing_label(timing: CompanionTiming) -> String {
    match timing {
        CompanionTiming::After => t("settings.game.companions.timing.after"),
        CompanionTiming::Before => t("settings.game.companions.timing.before"),
    }
}

fn describe_companion_run(run: &CompanionRun, use_24_hour: bool) -> String {
    let at = format_unix_short_datetime(run.at, use_24_hour);
    match &run.outcome {
        CompanionOutcome::Started { pid } => {
            let pid_s = pid.to_string();
            t_args(
                "settings.game.companions.result.started",
                &[("pid", &pid_s), ("at", &at)],
            )
        }
        CompanionOutcome::AlreadyRunning { pid } => {
            let pid_s = pid.to_string();
            t_args(
                "settings.game.companions.result.alreadyRunning",
                &[("pid", &pid_s), ("at", &at)],
            )
        }
        CompanionOutcome::SkippedRunningImage { image } => t_args(
            "settings.game.companions.result.skipped",
            &[("image", image), ("at", &at)],
        ),
        CompanionOutcome::Failed { reason } => t_args(
            "settings.game.companions.result.failed",
            &[("reason", reason), ("at", &at)],
        ),
        CompanionOutcome::Closed { pid } => {
            let pid_s = pid.to_string();
            t_args(
                "settings.game.companions.result.closed",
                &[("pid", &pid_s), ("at", &at)],
            )
        }
    }
}

/// "Browse…" for a companion's program (a file) or working folder: the pick
/// goes into the field and the entry is saved (`CompanionProgramsSettings.tsx`).
fn companion_browse(
    id: (&'static str, usize),
    companion: &str,
    folder: bool,
    start: String,
    cx: &mut Context<super::SettingsView>,
) -> Button {
    let companion = companion.to_string();
    crate::controls::button(id)
        .h(px(32.))
        .label(t("settings.paths.browse"))
        .on_click(cx.listener(move |_, _, window, cx| {
            let title = t(if folder {
                "settings.game.companions.workingDir"
            } else {
                "settings.game.companions.program"
            });
            let pick = if folder {
                crate::file_picker::Pick::folder(title)
            } else {
                crate::file_picker::Pick::file(title)
            }
            .starting_at(&start);
            let companion = companion.clone();
            crate::file_picker::pick(pick, window, cx, move |this, path, window, cx| {
                let Some(draft) = this.game_ui.companions.get(&companion) else {
                    return;
                };
                let input = if folder {
                    draft.working_dir.clone()
                } else {
                    draft.program.clone()
                };
                let path = path.to_string_lossy().into_owned();
                input.update(cx, |input, cx| input.set_value(path, window, cx));
                this.save_companion_draft(&companion, cx);
            });
        }))
}

fn companion_field(label: String, control: impl IntoElement, colors: &Tokens) -> Div {
    div()
        .flex()
        .items_center()
        .gap(colors.space(3))
        .child(
            div()
                .flex_none()
                .w(px(160.))
                .text_size(px(12.))
                .text_color(colors.muted)
                .child(label),
        )
        .child(div().flex_1().min_w_0().child(control))
}

fn render_companions_group(
    view: &super::SettingsView,
    colors: &Tokens,
    cx: &mut Context<super::SettingsView>,
) -> Stateful<Div> {
    let core = &view.core;
    let companions = &view.settings.game.companions;
    let runs = &view.install.companions;
    let use_24_hour = view.settings.chat.use_24_hour_time;

    let mut items: Vec<AnyElement> = Vec::new();
    items.push(
        setting_block(colors)
            .child(
                div()
                    .max_w(px(520.))
                    .text_size(px(12.))
                    .text_color(colors.muted)
                    .child(t("settings.game.companions.hint")),
            )
            .into_any_element(),
    );

    for (ix, entry) in companions.iter().enumerate() {
        let Some(draft) = view.game_ui.companions.get(&entry.id) else {
            continue;
        };
        let (draft_name, draft_prog, _, _, _) = draft.current_values(cx);
        let file = file_name_of(&draft_prog).to_string();
        let title = if !draft_name.trim().is_empty() {
            draft_name.trim().to_string()
        } else if !file.is_empty() {
            file
        } else {
            t("settings.game.companions.unnamed")
        };
        let dirty = draft.is_dirty(cx);
        let can_test = !draft_prog.trim().is_empty();
        let run = runs.iter().find(|r| r.id == entry.id);

        let id_test = entry.id.clone();
        let id_rm = entry.id.clone();
        let id_save = entry.id.clone();
        let id_launch = entry.id.clone();
        let id_timing = entry.id.clone();
        let id_en = entry.id.clone();
        let id_close = entry.id.clone();
        let core_rm = core.clone();
        let core_launch = core.clone();
        let core_timing = core.clone();
        let core_en = core.clone();
        let core_close = core.clone();

        let head = div()
            .flex()
            .items_center()
            .justify_between()
            .gap(colors.space(3))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(px(13.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(colors.text)
                    .child(title.clone()),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(colors.space(2))
                    .child(
                        crate::controls::button(("settings-comp-test", ix))
                            .h(px(30.))
                            .disabled(!can_test)
                            .label(t("settings.game.companions.test"))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.test_companion(&id_test, cx);
                            })),
                    )
                    .child(
                        crate::controls::button(("settings-comp-rm", ix))
                            .h(px(30.))
                            .label(t("settings.game.companions.remove"))
                            .on_click(move |_, _, cx| {
                                core_rm.read(cx).dispatch(SettingsCommand::RemoveCompanion {
                                    id: id_rm.clone(),
                                });
                            }),
                    ),
            );

        let mut block = setting_block(colors)
            .child(head)
            .child(companion_field(
                t("settings.game.companions.name"),
                Input::new(&draft.name)
                    .small()
                    .min_h(px(32.))
                    .text_size(crate::text_scale::body())
                    .aria_label(t("settings.game.companions.name")),
                colors,
            ))
            .child(companion_field(
                t("settings.game.companions.program"),
                div()
                    .flex()
                    .items_center()
                    .gap(colors.space(2))
                    .child(
                        div().flex_1().min_w_0().child(
                            Input::new(&draft.program)
                                .small()
                                .min_h(px(32.))
                                .text_size(crate::text_scale::body())
                                .aria_label(t("settings.game.companions.program")),
                        ),
                    )
                    .child(companion_browse(
                        ("settings-comp-program-browse", ix),
                        &entry.id,
                        false,
                        draft_prog.clone(),
                        cx,
                    )),
                colors,
            ))
            .child(companion_field(
                t("settings.game.companions.arguments"),
                Input::new(&draft.arguments)
                    .small()
                    .min_h(px(32.))
                    .text_size(crate::text_scale::body())
                    .aria_label(t("settings.game.companions.arguments")),
                colors,
            ))
            .child(companion_field(
                t("settings.game.companions.workingDir"),
                div()
                    .flex()
                    .items_center()
                    .gap(colors.space(2))
                    .child(
                        div().flex_1().min_w_0().child(
                            Input::new(&draft.working_dir)
                                .small()
                                .min_h(px(32.))
                                .text_size(crate::text_scale::body())
                                .aria_label(t("settings.game.companions.workingDir")),
                        ),
                    )
                    .child(companion_browse(
                        ("settings-comp-dir-browse", ix),
                        &entry.id,
                        true,
                        draft.working_dir.read(cx).value().to_string(),
                        cx,
                    )),
                colors,
            ));

        if cfg!(target_os = "windows") {
            block = block.child(companion_field(
                t("settings.game.companions.skipIfRunning"),
                Input::new(&draft.skip_if_running)
                    .small()
                    .min_h(px(32.))
                    .text_size(crate::text_scale::body())
                    .aria_label(t("settings.game.companions.skipIfRunning")),
                colors,
            ));
        }

        let launches_and_timing = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(colors.space(2))
            .child(choice_menu(
                ("settings-comp-launches", ix),
                launches_label(entry.launches),
                t("settings.game.companions.launches"),
                vec![
                    (
                        CompanionLaunches::Games,
                        launches_label(CompanionLaunches::Games),
                    ),
                    (
                        CompanionLaunches::Replays,
                        launches_label(CompanionLaunches::Replays),
                    ),
                    (
                        CompanionLaunches::Both,
                        launches_label(CompanionLaunches::Both),
                    ),
                ],
                entry.launches,
                false,
                160.,
                move |launches, _, cx| {
                    core_launch
                        .read(cx)
                        .dispatch(SettingsCommand::PatchCompanion {
                            id: id_launch.clone(),
                            base: None,
                            patch: CompanionProgramPatch {
                                launches: Some(launches),
                                ..Default::default()
                            },
                        });
                },
            ))
            .child(choice_menu(
                ("settings-comp-timing", ix),
                timing_label(entry.timing),
                t("settings.game.companions.timing"),
                vec![
                    (CompanionTiming::After, timing_label(CompanionTiming::After)),
                    (
                        CompanionTiming::Before,
                        timing_label(CompanionTiming::Before),
                    ),
                ],
                entry.timing,
                false,
                160.,
                move |timing, _, cx| {
                    core_timing
                        .read(cx)
                        .dispatch(SettingsCommand::PatchCompanion {
                            id: id_timing.clone(),
                            base: None,
                            patch: CompanionProgramPatch {
                                timing: Some(timing),
                                ..Default::default()
                            },
                        });
                },
            ));

        block = block.child(companion_field(
            t("settings.game.companions.launches"),
            launches_and_timing,
            colors,
        ));

        let switches = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(colors.space(4))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(colors.space(2))
                    .child(setting_switch(
                        ("settings-comp-enabled", ix),
                        entry.enabled,
                        false,
                        t_args("settings.game.companions.enabled", &[("name", &title)]),
                        move |enabled, _, cx| {
                            core_en.read(cx).dispatch(SettingsCommand::PatchCompanion {
                                id: id_en.clone(),
                                base: None,
                                patch: CompanionProgramPatch {
                                    enabled: Some(enabled),
                                    ..Default::default()
                                },
                            });
                        },
                    ))
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(colors.text)
                            .child(t("settings.game.companions.autostart")),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(colors.space(2))
                    .child(setting_switch(
                        ("settings-comp-close", ix),
                        entry.close_with_game,
                        false,
                        t("settings.game.companions.closeWithGame"),
                        move |close_with_game, _, cx| {
                            core_close
                                .read(cx)
                                .dispatch(SettingsCommand::PatchCompanion {
                                    id: id_close.clone(),
                                    base: None,
                                    patch: CompanionProgramPatch {
                                        close_with_game: Some(close_with_game),
                                        ..Default::default()
                                    },
                                });
                        },
                    ))
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(colors.text)
                            .child(t("settings.game.companions.closeWithGame")),
                    ),
            );
        block = block.child(companion_field(String::new(), switches, colors));

        let status_text = run
            .map(|r| describe_companion_run(r, use_24_hour))
            .unwrap_or_else(|| t("settings.game.companions.neverStarted"));
        let status_color = if run.is_some_and(|r| r.outcome.is_failure()) {
            colors.color("error-text")
        } else {
            colors.muted
        };
        block = block.child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap(colors.space(3))
                .pt(colors.space(1))
                .child(
                    div()
                        .id(("settings-comp-status", ix))
                        .role(Role::Status)
                        .flex_1()
                        .min_w_0()
                        .text_size(px(12.))
                        .text_color(status_color)
                        .child(status_text),
                )
                .child(
                    crate::controls::button(("settings-comp-save", ix))
                        .h(px(30.))
                        .disabled(!dirty)
                        .label(t("settings.game.companions.save"))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.save_companion_draft(&id_save, cx);
                        })),
                ),
        );

        items.push(block.into_any_element());
    }

    let core_add = core.clone();
    let at_limit = companions.len() >= MAX_COMPANION_PROGRAMS;
    items.push(
        setting_block(colors)
            .items_start()
            .child(
                crate::controls::button("settings-comp-add")
                    .h(px(32.))
                    .disabled(at_limit)
                    .label(t("settings.game.companions.add"))
                    .on_click(move |_, _, cx| {
                        core_add.read(cx).dispatch(SettingsCommand::AddCompanion {
                            companion: CompanionProgram {
                                id: new_companion_id(),
                                enabled: true,
                                launches: CompanionLaunches::Games,
                                timing: CompanionTiming::After,
                                close_with_game: false,
                                ..CompanionProgram::default()
                            },
                        });
                    }),
            )
            .into_any_element(),
    );

    settings_group(
        "settings-group-game-companions",
        Some(t("settings.game.group.companions")),
        items,
        colors,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::rust_2021::test;

    #[test]
    fn builds_distro_install_commands() {
        assert_eq!(
            linux_install_command(
                LinuxDistribution::Debian,
                &[LinuxPrerequisite::Bubblewrap, LinuxPrerequisite::Vulkan32]
            ),
            Some(
                "sudo dpkg --add-architecture i386 && sudo apt update && sudo apt install bubblewrap libvulkan1:i386"
                    .into()
            )
        );
        assert_eq!(
            linux_install_command(LinuxDistribution::Fedora, &[LinuxPrerequisite::Xz]),
            Some("sudo dnf install xz".into())
        );
        assert_eq!(
            linux_install_command(LinuxDistribution::Arch, &[LinuxPrerequisite::Vulkan64]),
            Some("sudo pacman -Syu vulkan-icd-loader".into())
        );
        assert_eq!(
            linux_install_command(LinuxDistribution::Other, &[LinuxPrerequisite::Xz]),
            None
        );
    }
}
