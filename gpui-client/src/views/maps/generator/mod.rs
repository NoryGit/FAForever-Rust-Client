//! Native map generator dialog: options form, presets, progress, failure retry,
//! and generated results preview.
//!
//! Ported from `ui/src/features/maps/GenerateMapModal.tsx` and its supporting
//! modules, driven entirely by `faf_domain::state::MapGeneratorCommand` and
//! `AppState::map_generator`.

mod commands;
mod controls;
mod form;
mod presentation;
mod progress;
mod results;

use std::cell::Cell;
use std::collections::{HashMap, VecDeque};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::rc::Rc;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use faf_domain::protocol::map_generator::{is_generated_map, GeneratorOptions, ValidationIssue};
use faf_domain::protocol::map_generator_name::DecodedMapName;
use faf_domain::state::map_generator::{
    is_valid_preset_name, GeneratorOptionLists, GeneratorPreset, MapGeneratorState, MAX_PRESET_NAME,
};
use faf_domain::state::{GeneratorStatus, MapGeneratorCommand, MapsCommand};
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::slider::{SliderEvent, SliderState, SliderValue};
use gpui_kit::component::WindowExt;
use gpui_kit::prelude::*;
use gpui_kit::*;

use crate::core::{Core, Slice, StateChanged};
use crate::i18n::t;
use crate::theme::tokens;
use crate::views::play::maps::png_data_bytes;

use presentation::{
    apply_team_change, sanitize_seed, RunOutcome, RunWatch, DENSITY_BINS, MAX_MAPS_PER_RUN,
};

pub(in crate::views) use commands::{command_of_current_run, note_status_change, start_run};
pub(in crate::views) use progress::{failure_notice, format_progress};

/// Callback invoked when the user clicks "Use map" on a generated result.
pub(in crate::views) type OnGenerated = Rc<dyn Fn(Vec<String>, &mut Window, &mut App)>;

/// Open the Generate a map dialog on top of the current window or dialog stack.
pub(in crate::views) fn open(
    core: Entity<Core>,
    on_generated: Option<OnGenerated>,
    window: &mut Window,
    cx: &mut App,
) {
    let dialog_view = cx.new(|cx| GeneratorDialog::new(core, on_generated, window, cx));
    let initial_focus = Cell::new(true);
    window.open_dialog(cx, move |dialog, window, cx| {
        if initial_focus.replace(false) {
            dialog_view
                .read(cx)
                .reproduce_input
                .focus_handle(cx)
                .focus(window, cx);
        }
        let width = (window.viewport_size().width - px(48.)).clamp(px(760.), px(1344.));
        let colors = tokens(cx).clone();
        dialog
            .title(
                div()
                    .text_size(px(18.))
                    .font_weight(FontWeight::BOLD)
                    .text_color(colors.text)
                    .child(t("maps.generate.title")),
            )
            .width(width)
            .rounded(colors.radius("xl"))
            .bg(colors.surface)
            .border_color(colors.border)
            .overlay_closable(false)
            .child(dialog_view.clone())
    });
}

pub(super) fn generated_placeholder() -> Arc<Image> {
    static ART: OnceLock<Arc<Image>> = OnceLock::new();
    ART.get_or_init(|| {
        Arc::new(Image::from_bytes(
            ImageFormat::Png,
            include_bytes!("../../../../../ui/public/assets/mapgen-placeholder.png").to_vec(),
        ))
    })
    .clone()
}

/// The dialog loads individual preview PNGs on demand. A progress tick must
/// not copy every base64 preview just to read the controls.
fn dialog_snapshot(state: &MapGeneratorState) -> MapGeneratorState {
    MapGeneratorState {
        status: state.status.clone(),
        latest_version: state.latest_version.clone(),
        available_versions: state.available_versions.clone(),
        selected_version: state.selected_version.clone(),
        option_lists: state.option_lists.clone(),
        options: state.options.clone(),
        previews: HashMap::new(),
        validation: state.validation.clone(),
        predicted_name: state.predicted_name.clone(),
        decoded: state.decoded.clone(),
        help_text: state.help_text.clone(),
        presets: state.presets.clone(),
        preset_save: state.preset_save,
    }
}

pub(super) struct GeneratorDialog {
    pub(super) core: Entity<Core>,
    pub(super) on_generated: Option<OnGenerated>,

    // Form draft + mirrored backend slice
    pub(super) form: GeneratorOptions,
    last_backend_options: GeneratorOptions,
    pub(super) status: GeneratorStatus,
    pub(super) latest_version: String,
    pub(super) available_versions: Vec<String>,
    pub(super) option_lists: GeneratorOptionLists,
    pub(super) validation: Vec<ValidationIssue>,
    pub(super) predicted_name: String,
    pub(super) decoded: HashMap<String, DecodedMapName>,
    pub(super) help_text: String,
    pub(super) presets: Vec<GeneratorPreset>,

    // Text inputs & sliders
    pub(super) reproduce_input: Entity<InputState>,
    pub(super) count_input: Entity<InputState>,
    pub(super) seed_input: Entity<InputState>,
    pub(super) output_path_input: Entity<InputState>,
    pub(super) raw_args_input: Entity<InputState>,
    pub(super) preset_name_input: Entity<InputState>,
    pub(super) rename_input: Entity<InputState>,
    pub(super) resource_slider: Entity<SliderState>,
    pub(super) reclaim_slider: Entity<SliderState>,

    // Dialog-local UI state
    pub(super) show_help: bool,
    pub(super) checked: bool,
    pub(super) presets_open: bool,
    pub(super) selected_preset_name: Option<String>,
    pub(super) renaming_preset: Option<String>,
    pending_preset_save: Option<u32>,
    pub(super) preset_saved: bool,
    preset_saved_timer: Option<Task<()>>,

    // Run & results tracking
    run_watch: RunWatch,
    active_run_token: u64,
    active_run_task: Option<Task<()>>,
    pub(super) last_run: Option<MapGeneratorCommand>,
    pub(super) failure: Option<String>,
    pub(super) results: Option<Vec<String>>,
    pub(super) selected_map_index: usize,
    pub(super) copied: bool,
    copied_timer: Option<Task<()>>,

    // Debounced tasks
    set_options_task: Option<Task<()>>,
    decode_task: Option<Task<()>>,
    syncing_inputs: bool,

    // Decoded PNG preview cache for generated maps: keyed by `(ptr, len, sample)`
    // so hits avoid cloning or hashing hundreds of KB of base64 data per frame.
    preview_images: VecDeque<((usize, usize, u64), Arc<Image>)>,
    requested_previews: std::collections::HashSet<String>,

    _subscriptions: Vec<Subscription>,
}

impl GeneratorDialog {
    fn new(
        core: Entity<Core>,
        on_generated: Option<OnGenerated>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.on_release(|this: &mut Self, cx| {
            for (_, image) in this.preview_images.drain(..) {
                image.remove_asset(cx);
            }
        })
        .detach();
        let snapshot = core
            .read(cx)
            .read(|state| dialog_snapshot(&state.map_generator));
        let initial_options = snapshot.options.clone();
        note_status_change(&snapshot.status);

        let reproduce_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(t("maps.generate.mapNameSeedPlaceholder"))
        });
        let count_value = initial_options
            .num_to_generate
            .unwrap_or(1)
            .clamp(1, MAX_MAPS_PER_RUN)
            .to_string();
        let count_input = cx.new(|cx| InputState::new(window, cx).default_value(count_value));
        let seed_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(t("maps.generate.random"))
                .default_value(initial_options.seed.clone())
        });
        let output_path_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(t("maps.generate.outputPathHint"))
                .default_value(initial_options.output_path.clone())
        });
        let raw_args_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(t("maps.generate.overridesEveryOption"))
                .default_value(initial_options.command_line_args.clone())
        });
        let preset_name_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(t("maps.generate.presetNamePlaceholder"))
        });
        let rename_input = cx.new(|cx| InputState::new(window, cx));

        let resource_slider = cx.new(|_| {
            SliderState::new()
                .min(0.0)
                .max(DENSITY_BINS)
                .step(1.0)
                .default_value(SliderValue::Range(
                    initial_options.resource_density_min.unwrap_or(0.0),
                    initial_options.resource_density_max.unwrap_or(DENSITY_BINS),
                ))
        });
        let reclaim_slider = cx.new(|_| {
            SliderState::new()
                .min(0.0)
                .max(DENSITY_BINS)
                .step(1.0)
                .default_value(SliderValue::Range(
                    initial_options.reclaim_density_min.unwrap_or(0.0),
                    initial_options.reclaim_density_max.unwrap_or(DENSITY_BINS),
                ))
        });

        let mut subscriptions =
            vec![
                cx.subscribe_in(&core, window, |this, _, event: &StateChanged, _, cx| {
                    this.on_state_changed(event, cx)
                }),
            ];

        // Reproduce map name input: Enter submits, edits debounce DecodeNames.
        subscriptions.push(cx.subscribe_in(
            &reproduce_input,
            window,
            |this, source, event, window, cx| match event {
                InputEvent::PressEnter { .. } => {
                    let committed = source.update(cx, |input, cx| {
                        input.marked_text_range(window, cx).is_none()
                    });
                    if committed {
                        this.submit(cx);
                    }
                }
                InputEvent::Change => {
                    this.schedule_reproduce_decode(cx);
                    cx.notify();
                }
                _ => {}
            },
        ));

        // Count input
        subscriptions.push(cx.subscribe_in(
            &count_input,
            window,
            |this, source, event, window, cx| {
                if this.syncing_inputs {
                    return;
                }
                match event {
                    InputEvent::Change => {
                        let raw = source.read(cx).value().trim().to_string();
                        if let Ok(parsed) = raw.parse::<u32>() {
                            let clamped = parsed.clamp(1, MAX_MAPS_PER_RUN);
                            if this.form.num_to_generate != Some(clamped) {
                                this.form.num_to_generate = Some(clamped);
                                this.on_form_edited(cx);
                            }
                        }
                    }
                    InputEvent::Blur => {
                        let value = this
                            .form
                            .num_to_generate
                            .unwrap_or(1)
                            .clamp(1, MAX_MAPS_PER_RUN);
                        this.sync_input(&this.count_input.clone(), value.to_string(), window, cx);
                    }
                    _ => {}
                }
            },
        ));

        // Seed input: digits and `-` only; pins count to 1 when non-empty.
        subscriptions.push(cx.subscribe_in(
            &seed_input,
            window,
            |this, source, event, window, cx| {
                if this.syncing_inputs || !matches!(event, InputEvent::Change) {
                    return;
                }
                let raw = source.read(cx).value().to_string();
                let clean = sanitize_seed(&raw);
                if clean != raw {
                    this.sync_input(&source.clone(), clean.clone(), window, cx);
                }
                if this.form.seed != clean {
                    let was_pinned = !this.form.seed.trim().is_empty();
                    let now_pinned = !clean.trim().is_empty();
                    this.form.seed = clean;
                    if now_pinned && !was_pinned {
                        this.sync_input(&this.count_input.clone(), "1".into(), window, cx);
                    } else if !now_pinned && was_pinned {
                        let restored = this
                            .form
                            .num_to_generate
                            .unwrap_or(1)
                            .clamp(1, MAX_MAPS_PER_RUN);
                        this.sync_input(
                            &this.count_input.clone(),
                            restored.to_string(),
                            window,
                            cx,
                        );
                    }
                    this.on_form_edited(cx);
                }
            },
        ));

        // Output folder input
        subscriptions.push(cx.subscribe(&output_path_input, |this, source, event, cx| {
            if this.syncing_inputs || !matches!(event, InputEvent::Change) {
                return;
            }
            let value = source.read(cx).value().to_string();
            if this.form.output_path != value {
                this.form.output_path = value;
                this.on_form_edited(cx);
            }
        }));

        // Raw CLI arguments input
        subscriptions.push(cx.subscribe(&raw_args_input, |this, source, event, cx| {
            if this.syncing_inputs || !matches!(event, InputEvent::Change) {
                return;
            }
            let value = source.read(cx).value().to_string();
            if this.form.command_line_args != value {
                this.form.command_line_args = value;
                this.on_form_edited(cx);
            }
        }));

        // Preset name input: typing clears selected preset, respects MAX_PRESET_NAME.
        subscriptions.push(cx.subscribe_in(
            &preset_name_input,
            window,
            |this, source, event, window, cx| {
                if this.syncing_inputs {
                    return;
                }
                match event {
                    InputEvent::Change => {
                        let raw = source.read(cx).value().to_string();
                        if raw.len() > MAX_PRESET_NAME {
                            let mut end = MAX_PRESET_NAME;
                            while end > 0 && !raw.is_char_boundary(end) {
                                end -= 1;
                            }
                            this.sync_input(&source.clone(), raw[..end].to_string(), window, cx);
                        }
                        this.selected_preset_name = None;
                        cx.notify();
                    }
                    InputEvent::PressEnter { .. } => {
                        let committed = source.update(cx, |input, cx| {
                            input.marked_text_range(window, cx).is_none()
                        });
                        if committed {
                            this.save_preset(cx);
                        }
                    }
                    _ => {}
                }
            },
        ));

        // Inline rename input inside presets popover
        subscriptions.push(cx.subscribe_in(
            &rename_input,
            window,
            |this, source, event, window, cx| {
                if this.syncing_inputs {
                    return;
                }
                match event {
                    InputEvent::Change => cx.notify(),
                    InputEvent::PressEnter { .. } => {
                        let committed = source.update(cx, |input, cx| {
                            input.marked_text_range(window, cx).is_none()
                        });
                        if committed {
                            if let Some(old_name) = this.renaming_preset.clone() {
                                this.confirm_rename_preset(old_name, cx);
                            }
                        }
                    }
                    _ => {}
                }
            },
        ));

        // Density sliders
        subscriptions.push(
            cx.subscribe(&resource_slider, |this, _, event: &SliderEvent, cx| {
                let SliderEvent::Change(SliderValue::Range(start, end)) = *event else {
                    return;
                };
                let low = (start > 0.0).then(|| start.round());
                let high = (end < DENSITY_BINS).then(|| end.round());
                if this.form.resource_density_min != low || this.form.resource_density_max != high {
                    this.form.resource_density = None;
                    this.form.resource_density_min = low;
                    this.form.resource_density_max = high;
                    this.on_form_edited(cx);
                }
            }),
        );
        subscriptions.push(
            cx.subscribe(&reclaim_slider, |this, _, event: &SliderEvent, cx| {
                let SliderEvent::Change(SliderValue::Range(start, end)) = *event else {
                    return;
                };
                let low = (start > 0.0).then(|| start.round());
                let high = (end < DENSITY_BINS).then(|| end.round());
                if this.form.reclaim_density_min != low || this.form.reclaim_density_max != high {
                    this.form.reclaim_density = None;
                    this.form.reclaim_density_min = low;
                    this.form.reclaim_density_max = high;
                    this.on_form_edited(cx);
                }
            }),
        );

        // Load generator versions, option lists, and saved presets on open.
        commands::load_options(&core, None, cx);
        commands::load_presets(&core, cx);

        Self {
            core,
            on_generated,
            form: initial_options.clone(),
            last_backend_options: initial_options,
            status: snapshot.status,
            latest_version: snapshot.latest_version,
            available_versions: snapshot.available_versions,
            option_lists: snapshot.option_lists,
            validation: snapshot.validation,
            predicted_name: snapshot.predicted_name,
            decoded: snapshot.decoded,
            help_text: snapshot.help_text,
            presets: snapshot.presets,
            reproduce_input,
            count_input,
            seed_input,
            output_path_input,
            raw_args_input,
            preset_name_input,
            rename_input,
            resource_slider,
            reclaim_slider,
            show_help: false,
            checked: false,
            presets_open: false,
            selected_preset_name: None,
            renaming_preset: None,
            pending_preset_save: None,
            preset_saved: false,
            preset_saved_timer: None,
            run_watch: RunWatch::Idle,
            active_run_token: 0,
            active_run_task: None,
            last_run: None,
            failure: None,
            results: None,
            selected_map_index: 0,
            copied: false,
            copied_timer: None,
            set_options_task: None,
            decode_task: None,
            syncing_inputs: false,
            preview_images: VecDeque::new(),
            requested_previews: std::collections::HashSet::new(),
            _subscriptions: subscriptions,
        }
    }

    fn on_state_changed(&mut self, event: &StateChanged, cx: &mut Context<Self>) {
        if !event.touches(Slice::MapGenerator) {
            return;
        }
        let snapshot = self
            .core
            .read(cx)
            .read(|state| dialog_snapshot(&state.map_generator));
        note_status_change(&snapshot.status);

        self.latest_version = snapshot.latest_version;
        self.available_versions = snapshot.available_versions;
        self.option_lists = snapshot.option_lists;
        self.last_backend_options = snapshot.options;
        self.validation = snapshot.validation;
        self.predicted_name = snapshot.predicted_name;
        self.decoded = snapshot.decoded;
        self.help_text = snapshot.help_text;
        self.presets = snapshot.presets;

        // Preset save outcome matched by request_id.
        if let (Some(pending), Some(outcome)) = (self.pending_preset_save, snapshot.preset_save) {
            if outcome.request_id == pending {
                self.pending_preset_save = None;
                self.preset_saved = outcome.saved;
                if outcome.saved {
                    self.preset_saved_timer = Some(cx.spawn(async move |owner, cx| {
                        cx.background_executor().timer(Duration::from_secs(2)).await;
                        let _ = owner.update(cx, |this, cx| {
                            this.preset_saved = false;
                            cx.notify();
                        });
                    }));
                }
            }
        }

        // Hide Verify prediction once a generation run starts.
        if snapshot.status.is_busy() {
            self.checked = false;
        }

        // Observe our own run's outcome if it arrived via state events first.
        let outcome = self.run_watch.observe(&snapshot.status);
        self.status = snapshot.status;
        self.apply_run_outcome(outcome, cx);

        cx.notify();
    }

    fn apply_run_outcome(&mut self, outcome: RunOutcome, cx: &mut Context<Self>) {
        match outcome {
            RunOutcome::Waiting => {}
            RunOutcome::Generated(maps) => {
                self.selected_map_index = 0;
                self.results = Some(maps.clone());
                if !maps.is_empty() {
                    commands::decode_names(&self.core, maps.clone(), cx);
                    commands::load_previews(&self.core, maps, cx);
                }
            }
            RunOutcome::Failed(reason) => {
                self.failure = Some(reason);
            }
            RunOutcome::Cancelled => {}
        }
    }

    pub(super) fn trimmed_reproduce_name(&self, cx: &App) -> String {
        self.reproduce_input.read(cx).value().trim().to_string()
    }

    pub(super) fn is_reproducing(&self, cx: &App) -> bool {
        !self.trimmed_reproduce_name(cx).is_empty()
    }

    pub(super) fn reproduce_valid(&self, cx: &App) -> bool {
        let name = self.trimmed_reproduce_name(cx);
        !name.is_empty() && is_generated_map(&name)
    }

    pub(super) fn clear_reproduce_name(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.reproduce_input
            .update(cx, |input, cx| input.set_value("", window, cx));
        self.decode_task = None;
        cx.notify();
    }

    fn schedule_reproduce_decode(&mut self, cx: &mut Context<Self>) {
        let name = self.trimmed_reproduce_name(cx);
        if !is_generated_map(&name) {
            self.decode_task = None;
            return;
        }
        self.decode_task = Some(cx.spawn(async move |owner, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(200))
                .await;
            let _ = owner.update(cx, |this, cx| {
                commands::decode_names(&this.core, vec![name.clone()], cx);
            });
        }));
    }

    pub(super) fn on_form_edited(&mut self, cx: &mut Context<Self>) {
        cx.notify();
        if self.is_reproducing(cx) || self.form == self.last_backend_options {
            return;
        }
        self.set_options_task = Some(cx.spawn(async move |owner, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(250))
                .await;
            let _ = owner.update(cx, |this, cx| {
                if !this.is_reproducing(cx) && this.form != this.last_backend_options {
                    commands::set_options(&this.core, this.form.clone(), cx);
                }
            });
        }));
    }

    pub(super) fn change_teams(&mut self, num_teams: u32, cx: &mut Context<Self>) {
        apply_team_change(&mut self.form, num_teams);
        self.on_form_edited(cx);
    }

    #[allow(dead_code)]
    pub(super) fn set_count(&mut self, count: u32, window: &mut Window, cx: &mut Context<Self>) {
        let clamped = count.clamp(1, MAX_MAPS_PER_RUN);
        self.form.num_to_generate = Some(clamped);
        self.sync_input(&self.count_input.clone(), clamped.to_string(), window, cx);
        self.on_form_edited(cx);
    }

    pub(super) fn reroll_seed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut bytes = [0u8; 8];
        let _ = getrandom::fill(&mut bytes);
        let value = u64::from_le_bytes(bytes) & ((1u64 << 53) - 1);
        let seed = value.to_string();
        self.form.seed = seed.clone();
        self.sync_input(&self.seed_input.clone(), seed, window, cx);
        self.sync_input(&self.count_input.clone(), "1".into(), window, cx);
        self.on_form_edited(cx);
    }

    pub(super) fn clear_output_path(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.form.output_path.clear();
        self.sync_input(&self.output_path_input.clone(), String::new(), window, cx);
        self.on_form_edited(cx);
    }

    pub(super) fn run_preflight(&mut self, cx: &mut Context<Self>) {
        if self.status.is_busy() {
            return;
        }
        self.checked = true;
        commands::preflight(&self.core, self.form.clone(), cx);
        cx.notify();
    }

    pub(super) fn toggle_help(&mut self, cx: &mut Context<Self>) {
        self.show_help = !self.show_help;
        if self.show_help && self.help_text.is_empty() {
            commands::load_help(&self.core, self.form.version.clone(), cx);
        }
        cx.notify();
    }

    pub(super) fn submit(&mut self, cx: &mut Context<Self>) {
        if self.status.is_busy() {
            return;
        }
        if self.is_reproducing(cx) {
            let name = self.trimmed_reproduce_name(cx);
            if !is_generated_map(&name) {
                return;
            }
            self.begin_run(MapGeneratorCommand::GenerateNamed { map_name: name }, cx);
            return;
        }
        if !self.submittable(cx) {
            return;
        }
        self.begin_run(
            MapGeneratorCommand::Generate {
                options: self.form.clone(),
            },
            cx,
        );
    }

    fn begin_run(&mut self, command: MapGeneratorCommand, cx: &mut Context<Self>) {
        self.run_watch.begin(&self.status);
        self.active_run_token += 1;
        let token = self.active_run_token;
        self.results = None;
        self.failure = None;
        self.last_run = Some(command.clone());
        let (run_id, done) = commands::start_run_and_wait(&self.core, command, cx);
        self.active_run_task = Some(cx.spawn(async move |owner, cx| {
            let _ = done.await;
            commands::note_run_finished(run_id);
            let _ = owner.update(cx, |this, cx| {
                if this.active_run_token != token || this.run_watch == RunWatch::Idle {
                    return;
                }
                let final_status = this
                    .core
                    .read(cx)
                    .read(|state| state.map_generator.status.clone());
                this.status = final_status.clone();
                this.run_watch = RunWatch::Idle;
                let outcome = match final_status {
                    GeneratorStatus::Generated { maps } => RunOutcome::Generated(maps),
                    GeneratorStatus::Failed { reason } => RunOutcome::Failed(reason),
                    GeneratorStatus::Cancelled => RunOutcome::Cancelled,
                    _ => RunOutcome::Waiting,
                };
                this.apply_run_outcome(outcome, cx);
                cx.notify();
            });
        }));
        cx.notify();
    }

    pub(super) fn retry(&mut self, cx: &mut Context<Self>) {
        if let Some(command) = self.last_run.clone() {
            self.begin_run(command, cx);
        }
    }

    pub(super) fn save_preset(&mut self, cx: &mut Context<Self>) {
        let name = self.preset_name_input.read(cx).value().trim().to_string();
        if !is_valid_preset_name(&name) || name.len() > MAX_PRESET_NAME {
            return;
        }
        self.preset_saved = false;
        self.preset_saved_timer = None;
        let request_id = commands::save_preset(&self.core, name, self.form.clone(), cx);
        self.pending_preset_save = Some(request_id);
        cx.notify();
    }

    pub(super) fn apply_preset(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(preset) = self.presets.iter().find(|entry| entry.name == name) else {
            return;
        };
        let options = preset.options.clone();
        self.selected_preset_name = Some(preset.name.clone());
        self.presets_open = false;
        self.renaming_preset = None;
        self.replace_form(options, window, cx);
    }

    pub(super) fn begin_rename_preset(
        &mut self,
        name: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.renaming_preset = Some(name.clone());
        self.sync_input(&self.rename_input.clone(), name, window, cx);
        self.rename_input.focus_handle(cx).focus(window, cx);
        cx.notify();
    }

    pub(super) fn confirm_rename_preset(&mut self, old_name: String, cx: &mut Context<Self>) {
        let new_name = self.rename_input.read(cx).value().trim().to_string();
        let valid = is_valid_preset_name(&new_name)
            && !self
                .presets
                .iter()
                .any(|p| p.name.eq_ignore_ascii_case(&new_name) && p.name != old_name);
        if !valid {
            return;
        }
        commands::rename_preset(&self.core, old_name.clone(), new_name.clone(), cx);
        if self.selected_preset_name.as_deref() == Some(old_name.as_str()) {
            self.selected_preset_name = Some(new_name);
        }
        self.renaming_preset = None;
        cx.notify();
    }

    pub(super) fn delete_preset(&mut self, name: String, cx: &mut Context<Self>) {
        commands::delete_preset(&self.core, name.clone(), cx);
        if self.selected_preset_name.as_deref() == Some(name.as_str()) {
            self.selected_preset_name = None;
        }
        if self.renaming_preset.as_deref() == Some(name.as_str()) {
            self.renaming_preset = None;
        }
        cx.notify();
    }

    fn replace_form(
        &mut self,
        options: GeneratorOptions,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.form = options.clone();
        let count_text = if !options.seed.trim().is_empty() {
            "1".to_string()
        } else {
            options
                .num_to_generate
                .unwrap_or(1)
                .clamp(1, MAX_MAPS_PER_RUN)
                .to_string()
        };
        self.sync_input(&self.count_input.clone(), count_text, window, cx);
        self.sync_input(&self.seed_input.clone(), options.seed.clone(), window, cx);
        self.sync_input(
            &self.output_path_input.clone(),
            options.output_path.clone(),
            window,
            cx,
        );
        self.sync_input(
            &self.raw_args_input.clone(),
            options.command_line_args.clone(),
            window,
            cx,
        );
        self.resource_slider.update(cx, |slider, cx| {
            slider.set_value(
                SliderValue::Range(
                    options.resource_density_min.unwrap_or(0.0),
                    options.resource_density_max.unwrap_or(DENSITY_BINS),
                ),
                window,
                cx,
            );
        });
        self.reclaim_slider.update(cx, |slider, cx| {
            slider.set_value(
                SliderValue::Range(
                    options.reclaim_density_min.unwrap_or(0.0),
                    options.reclaim_density_max.unwrap_or(DENSITY_BINS),
                ),
                window,
                cx,
            );
        });
        self.on_form_edited(cx);
    }

    fn sync_input(
        &mut self,
        input: &Entity<InputState>,
        value: String,
        window: &mut Window,
        cx: &mut App,
    ) {
        self.syncing_inputs = true;
        input.update(cx, |state, cx| state.set_value(value, window, cx));
        self.syncing_inputs = false;
    }

    pub(super) fn current_map(&self) -> Option<&str> {
        let results = self.results.as_deref()?;
        results
            .get(self.selected_map_index)
            .or_else(|| results.first())
            .map(String::as_str)
    }

    pub(super) fn copy_map_name(&mut self, name: String, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(name));
        self.copied = true;
        self.copied_timer = Some(cx.spawn(async move |owner, cx| {
            cx.background_executor().timer(Duration::from_secs(2)).await;
            let _ = owner.update(cx, |this, cx| {
                this.copied = false;
                cx.notify();
            });
        }));
        cx.notify();
    }

    pub(super) fn delete_generated_map(&mut self, map_name: &str, cx: &mut Context<Self>) {
        self.core.read(cx).dispatch(MapsCommand::UninstallMap {
            folder_name: map_name.to_owned(),
        });
        if let Some(results) = self.results.as_mut() {
            results.retain(|entry| entry != map_name);
            if results.is_empty() {
                self.results = None;
                self.selected_map_index = 0;
            } else {
                self.selected_map_index = self.selected_map_index.min(results.len() - 1);
            }
        }
        cx.notify();
    }

    pub(super) fn pick_map(
        &mut self,
        map_name: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.results = None;
        if let Some(callback) = self.on_generated.clone() {
            callback(vec![map_name], window, cx);
        }
        window.close_dialog(cx);
    }

    /// Decode a generated map's preview PNG from `AppState::map_generator.previews`,
    /// dispatching `LoadPreviews` once if not yet loaded.
    pub(super) fn preview_image(&mut self, map_name: &str, cx: &mut App) -> Option<Arc<Image>> {
        let lookup = self.core.read(cx).read(|state| {
            let data = state.map_generator.previews.get(map_name)?;
            let ptr = data.as_ptr() as usize;
            let len = data.len();
            let bytes = data.as_bytes();
            let mid = len / 2;
            let start = mid.saturating_sub(128);
            let end = (start + 256).min(len);
            let mut hasher = DefaultHasher::new();
            bytes[start..end].hash(&mut hasher);
            let key = (ptr, len, hasher.finish());
            if let Some((_, image)) = self.preview_images.iter().find(|(id, _)| *id == key) {
                return Some(Ok(image.clone()));
            }
            Some(Err((key, data.clone())))
        });
        let (key, data) = match lookup {
            None => {
                if self.requested_previews.insert(map_name.to_owned()) {
                    commands::load_previews(&self.core, vec![map_name.to_owned()], cx);
                }
                return None;
            }
            Some(Ok(image)) => return Some(image),
            Some(Err(miss)) => miss,
        };
        let bytes = png_data_bytes(&data)?;
        let image = Arc::new(Image::from_bytes(ImageFormat::Png, bytes));
        self.preview_images.push_back((key, image.clone()));
        if self.preview_images.len() > 64 {
            if let Some((_, evicted)) = self.preview_images.pop_front() {
                evicted.remove_asset(cx);
            }
        }
        Some(image)
    }

    fn step_result(&mut self, delta: isize, cx: &mut Context<Self>) {
        let count = self.results.as_ref().map_or(0, Vec::len);
        if count < 2 {
            return;
        }
        let next = (self.selected_map_index as isize + delta).rem_euclid(count as isize) as usize;
        self.selected_map_index = next;
        cx.notify();
    }
}

impl Render for GeneratorDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = tokens(cx).clone();
        // Matches `max-height: 92vh` minus modal padding and header.
        let body_max_height = (window.viewport_size().height * 0.92 - px(104.)).max(px(360.));
        // Two panes above 900 px, as `.generate-map-unified-layout` is.
        let wide = window.viewport_size().width > px(900.);

        let form_pane = self.render_form_pane(body_max_height, wide, cx);
        let results_pane = self.render_results_pane(body_max_height, wide, cx);

        div()
            .id("generate-map-dialog-body")
            .text_size(px(13.))
            .text_color(colors.text)
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                if window.has_focused_input(cx) {
                    return;
                }
                let mods = &event.keystroke.modifiers;
                if mods.alt || mods.control || mods.platform || mods.shift {
                    return;
                }
                match event.keystroke.key.as_str() {
                    "left" => {
                        this.step_result(-1, cx);
                        cx.stop_propagation();
                    }
                    "right" => {
                        this.step_result(1, cx);
                        cx.stop_propagation();
                    }
                    _ => {}
                }
            }))
            .flex()
            .when(!wide, |node| node.flex_col())
            .items_stretch()
            .gap(px(24.))
            .child(form_pane)
            .child(results_pane)
    }
}

#[cfg(test)]
mod tests {
    use super::{dialog_snapshot, MapGeneratorState};

    #[test]
    fn generator_dialog_leaves_preview_data_in_the_core() {
        let mut state = MapGeneratorState::default();
        state.available_versions.push("1.2.3".into());
        state
            .previews
            .insert("example".into(), "data:image/png;base64,abc".into());
        let snapshot = dialog_snapshot(&state);
        assert_eq!(state.previews.len(), 1);
        state.previews.clear();
        assert_eq!(snapshot, state);
    }
}
