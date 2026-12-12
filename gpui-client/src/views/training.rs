//! The Training tab, a port of `ui/src/features/training/`: the client's front
//! door to learning FAF. Six sections under one tab strip (overview, library,
//! lessons, trainers, contribute, pending), an entry opening one level down in
//! place of the section it was opened from, and the replay review dialog over
//! whichever section is showing.
//!
//! Everything that is a rule lives in Rust (`faf_domain::state::training` and
//! `guides`): which entries are recommended, what the library's filters keep,
//! what a request or a submission says. This view copies the two slices it
//! draws, dispatches commands, and keeps only how it is being looked at
//! (section, sort, opened shelves, scroll). Videos open on YouTube in the
//! system browser at their start time; nothing is embedded. Keep the
//! constructor's signature: `views::build` calls it.

mod cards;
mod detail;
mod editor;
mod forms;
mod hub;
mod lessons;
mod library;
mod model;
mod queue;
mod recording;
mod run;
mod ui;

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use faf_domain::state::guides::{GuidesCommand, GuidesState};
use faf_domain::state::training::{
    TrainingCommand, TrainingKind, TrainingQuery, TrainingResource, TrainingSource, TrainingState,
    TrainingStatus, TrainingTopic,
};
use faf_domain::state::{FilterMemory, SettingsCommand, Tab, VaultStatus};
use faf_domain::AppCommand;
use gpui_kit::component::button::ButtonVariants as _;
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::{Disableable, WindowExt};
use gpui_kit::prelude::*;
use gpui_kit::*;

use crate::core::{Core, Slice, StateChanged};
use crate::i18n::{t, t_args, t_count};
use crate::theme::tokens;
use crate::views::play::maps::{MapIndex, PreviewCache};
use model::{LibrarySort, SeriesIndex};
use ui::Press;

/// Where the library's filters are remembered across a restart.
const TRAINING_FILTERS: &str = "training.library";
/// Whether this session has already picked up the filters of the last one.
static FILTERS_RESTORED: AtomicBool = AtomicBool::new(false);
/// How long typing in the library's search waits before it is sent.
const QUERY_DELAY: Duration = Duration::from_millis(200);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Section {
    Hub,
    Library,
    Lessons,
    Trainers,
    Contribute,
    Pending,
}

const SECTIONS: [(Section, &str); 6] = [
    (Section::Hub, "training.section.hub"),
    (Section::Library, "training.section.library"),
    (Section::Lessons, "training.section.lessons"),
    (Section::Trainers, "training.section.trainers"),
    (Section::Contribute, "training.section.contribute"),
    (Section::Pending, "training.section.pending"),
];

pub struct TrainingView {
    core: Entity<Core>,
    training: TrainingState,
    guides: GuidesState,
    /// Whether the local replay scan the recommendations are ranked against
    /// has not run yet.
    replay_scan_pending: bool,
    author: String,
    filter_memory: FilterMemory,
    remembered_filter: Option<String>,
    on_training_tab: bool,
    series: SeriesIndex,
    section: Section,
    section_focus: Vec<FocusHandle>,
    kind_focus: Vec<FocusHandle>,
    sort: LibrarySort,
    refining: bool,
    open_shelves: HashSet<String>,
    scroll: ScrollHandle,
    scroll_memory: HashMap<Section, Point<Pixels>>,
    shown_entry: Option<String>,
    search: Entity<InputState>,
    map_filter: Entity<InputState>,
    query_timer: Option<Task<()>>,
    syncing_inputs: bool,
    basics_art: Vec<(TrainingTopic, Arc<Image>)>,
    columns_hint: usize,
    map_index: MapIndex,
    map_previews: PreviewCache,
    reading: Option<detail::Reading>,
    run_analysis: Option<run::RunState>,
    guide_top: Rc<Cell<Pixels>>,
    section_tops: Rc<RefCell<HashMap<usize, Pixels>>>,
    contribute: Option<Entity<forms::ContributeForm>>,
    review_open: bool,
    expanded_submission: Option<i32>,
    copied_handle: Option<String>,
    copied_timer: Option<Task<()>>,
    _subscriptions: Vec<Subscription>,
}

impl TrainingView {
    pub fn new(core: Entity<Core>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| {
            InputState::new(window, cx).placeholder(t("training.filter.searchPlaceholder"))
        });
        let map_filter = cx
            .new(|cx| InputState::new(window, cx).placeholder(t("training.filter.mapPlaceholder")));
        let mut subscriptions = Vec::new();
        for input in [&search, &map_filter] {
            subscriptions.push(cx.subscribe_in(input, window, |this, _, event, _, cx| {
                if matches!(event, InputEvent::Change) && !this.syncing_inputs {
                    this.schedule_query(cx);
                    cx.notify();
                }
            }));
        }
        subscriptions.push(cx.subscribe_in(
            &core,
            window,
            |this, _, event: &StateChanged, window, cx| this.refresh(event, window, cx),
        ));
        let basics_art = TrainingTopic::BASICS
            .iter()
            .filter_map(|&topic| {
                let bytes = model::basic_art(topic)?;
                Some((
                    topic,
                    Arc::new(Image::from_bytes(ImageFormat::Webp, bytes.to_vec())),
                ))
            })
            .collect();
        let mut view = Self {
            core,
            training: TrainingState::default(),
            guides: GuidesState::default(),
            replay_scan_pending: true,
            author: String::new(),
            filter_memory: FilterMemory::default(),
            remembered_filter: None,
            on_training_tab: true,
            series: SeriesIndex::default(),
            section: Section::Hub,
            section_focus: SECTIONS.iter().map(|_| cx.focus_handle()).collect(),
            kind_focus: (0..=TrainingKind::ALL.len())
                .map(|_| cx.focus_handle())
                .collect(),
            sort: LibrarySort::default(),
            refining: false,
            open_shelves: HashSet::new(),
            scroll: ScrollHandle::new(),
            scroll_memory: HashMap::new(),
            shown_entry: None,
            search,
            map_filter,
            query_timer: None,
            syncing_inputs: false,
            basics_art,
            columns_hint: 4,
            map_index: MapIndex::default(),
            map_previews: PreviewCache::default(),
            reading: None,
            run_analysis: None,
            guide_top: Rc::new(Cell::new(px(0.))),
            section_tops: Rc::new(RefCell::new(HashMap::new())),
            contribute: None,
            review_open: false,
            expanded_submission: None,
            copied_handle: None,
            copied_timer: None,
            _subscriptions: subscriptions,
        };
        view.refresh(&StateChanged([Slice::All].into()), window, cx);
        // One load covers the catalogue and the recommendations; the
        // repository announces itself separately.
        if view.training.status == TrainingStatus::Idle {
            view.send(TrainingCommand::Load, cx);
        }
        view.send(GuidesCommand::Restore, cx);
        view.restore_filters(cx);
        view
    }

    fn send(&self, command: impl Into<AppCommand>, cx: &App) {
        self.core.read(cx).dispatch(command);
    }

    /// A press that sends one command.
    fn dispatcher(&self, command: impl Into<AppCommand>) -> Press {
        let core = self.core.clone();
        let command: AppCommand = command.into();
        Rc::new(move |_, cx| core.read(cx).dispatch(command.clone()))
    }

    /// A press that runs on this view.
    fn action(
        &self,
        cx: &Context<Self>,
        run: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) -> Press {
        let view = cx.weak_entity();
        Rc::new(move |window, cx| {
            let _ = view.update(cx, |this, cx| run(this, window, cx));
        })
    }

    fn refresh(&mut self, event: &StateChanged, window: &mut Window, cx: &mut Context<Self>) {
        let training = event.touches(Slice::Training);
        let guides = event.touches(Slice::Guides);
        let replays = event.touches(Slice::Replays);
        let maps = event.touches(Slice::Maps);
        let auth = event.touches(Slice::Auth);
        let settings = event.touches(Slice::Settings);
        let nav = event.touches(Slice::Nav);
        if !(training || guides || replays || maps || auth || settings || nav) {
            return;
        }
        let mut left_tab = false;
        let mut redraw = training || auth || settings || nav;
        self.core.read(cx).read(|state| {
            let visible = state.nav.active_tab == Tab::Training;
            let entering = visible && !self.on_training_tab;
            if training {
                if state.training.resources != self.training.resources {
                    self.series = model::series_index(&state.training.resources);
                }
                self.training = state.training.clone();
            }
            // The queue and run map are only rendered on this tab. The
            // training slice itself still drives dialogs and query resets.
            if visible && (guides || entering) {
                self.guides = state.guides.clone();
                redraw = true;
            }
            if visible && (replays || entering) {
                let pending = self.replay_scan_pending;
                self.replay_scan_pending = matches!(
                    state.replays.local_status,
                    VaultStatus::Idle | VaultStatus::Loading
                );
                redraw |= pending != self.replay_scan_pending;
            }
            if visible && (maps || entering) {
                self.map_index.refresh(&state.maps.vault);
                redraw = true;
            }
            if auth {
                self.author = state
                    .auth
                    .player
                    .as_ref()
                    .map(|player| player.name.clone())
                    .unwrap_or_default();
            }
            if settings {
                self.filter_memory = state.settings.general.filter_memory;
                self.remembered_filter = state
                    .settings
                    .browsing
                    .remembered_filters
                    .get(TRAINING_FILTERS)
                    .cloned();
            }
            if nav {
                let here = state.nav.active_tab == Tab::Training;
                left_tab = self.on_training_tab && !here;
                self.on_training_tab = here;
            }
        });
        if training {
            self.sync_inputs(window, cx);
            self.follow_entry(cx);
            self.remember_filters(cx);
            self.sync_review_dialog(window, cx);
            if self.section == Section::Contribute {
                self.ensure_contribution(window, cx);
            }
        }
        if left_tab && self.filter_memory == FilterMemory::Never {
            let kind = self.training.query.kind;
            self.send(
                TrainingCommand::SetQuery {
                    query: Box::new(TrainingQuery {
                        kind,
                        ..Default::default()
                    }),
                },
                cx,
            );
        }
        if redraw {
            cx.notify();
        }
    }

    // -- the library's query ------------------------------------------------

    /// The query as the reader sees it: the slice's, with what is typed in the
    /// two text fields and not sent yet.
    fn effective_query(&self, cx: &App) -> TrainingQuery {
        TrainingQuery {
            text: self.search.read(cx).value().to_string(),
            map: self.map_filter.read(cx).value().to_string(),
            ..self.training.query.clone()
        }
    }

    fn schedule_query(&mut self, cx: &mut Context<Self>) {
        self.query_timer = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(QUERY_DELAY).await;
            let _ = this.update(cx, |this, cx| {
                this.query_timer = None;
                let query = this.effective_query(cx);
                if query != this.training.query {
                    this.send(
                        TrainingCommand::SetQuery {
                            query: Box::new(query),
                        },
                        cx,
                    );
                }
            });
        }));
    }

    /// Send a query now, dropping anything still waiting to be sent.
    fn set_query(&mut self, query: TrainingQuery, window: &mut Window, cx: &mut Context<Self>) {
        self.query_timer = None;
        self.write_inputs(&query.text, &query.map, window, cx);
        self.send(
            TrainingCommand::SetQuery {
                query: Box::new(query),
            },
            cx,
        );
    }

    fn write_inputs(&mut self, text: &str, map: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.syncing_inputs = true;
        for (input, value) in [(&self.search, text), (&self.map_filter, map)] {
            if input.read(cx).value().as_ref() != value {
                let value = value.to_string();
                input.update(cx, |state, cx| state.set_value(value, window, cx));
            }
        }
        self.syncing_inputs = false;
    }

    /// Take the slice's text into the fields, unless the reader is typing.
    fn sync_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.query_timer.is_some() {
            return;
        }
        let (text, map) = (
            self.training.query.text.clone(),
            self.training.query.map.clone(),
        );
        self.write_inputs(&text, &map, window, cx);
    }

    fn restore_filters(&mut self, cx: &mut Context<Self>) {
        if FILTERS_RESTORED.swap(true, Ordering::SeqCst)
            || self.filter_memory != FilterMemory::Restart
        {
            return;
        }
        let Some(raw) = self.remembered_filter.as_deref() else {
            return;
        };
        let Ok(serde_json::Value::Object(kept)) = serde_json::from_str::<serde_json::Value>(raw)
        else {
            return;
        };
        let Ok(serde_json::Value::Object(mut merged)) =
            serde_json::to_value(TrainingQuery::default())
        else {
            return;
        };
        merged.extend(kept);
        if let Ok(query) =
            serde_json::from_value::<TrainingQuery>(serde_json::Value::Object(merged))
        {
            self.send(
                TrainingCommand::SetQuery {
                    query: Box::new(query),
                },
                cx,
            );
        }
    }

    fn remember_filters(&mut self, cx: &mut Context<Self>) {
        if self.filter_memory != FilterMemory::Restart {
            return;
        }
        let Ok(encoded) = serde_json::to_string(&self.training.query) else {
            return;
        };
        if self.remembered_filter.as_deref() == Some(encoded.as_str()) {
            return;
        }
        self.remembered_filter = Some(encoded.clone());
        self.send(
            SettingsCommand::remember_filter(TRAINING_FILTERS, encoded),
            cx,
        );
    }

    // -- navigation -----------------------------------------------------------

    fn set_section(&mut self, section: Section, window: &mut Window, cx: &mut Context<Self>) {
        // An open entry belongs to the section it was opened from.
        if self.training.selected_id.is_some() {
            self.send(TrainingCommand::Select { resource_id: None }, cx);
        }
        if self.section != section && self.shown_entry.is_none() {
            self.scroll_memory
                .insert(self.section, self.scroll.offset());
        }
        self.section = section;
        self.scroll.set_offset(
            self.scroll_memory
                .get(&section)
                .copied()
                .unwrap_or_default(),
        );
        match section {
            // The queue is read every time it is opened: somebody may be
            // waiting for an answer on a submission made minutes ago.
            Section::Pending => self.send(GuidesCommand::LoadQueue, cx),
            Section::Contribute => self.ensure_contribution(window, cx),
            _ => {}
        }
        cx.notify();
    }

    fn select(&self, resource: &TrainingResource) -> Press {
        self.dispatcher(TrainingCommand::Select {
            resource_id: Some(resource.id.clone()),
        })
    }

    /// Keep the scroll position and the guide text in step with the open entry.
    fn follow_entry(&mut self, cx: &mut Context<Self>) {
        let now = self.training.selected().map(|entry| entry.id.clone());
        if now == self.shown_entry {
            return;
        }
        if self.shown_entry.is_none() {
            self.scroll_memory
                .insert(self.section, self.scroll.offset());
        }
        self.shown_entry = now.clone();
        match now {
            Some(_) => self.scroll.set_offset(Point::default()),
            None => self.scroll.set_offset(
                self.scroll_memory
                    .get(&self.section)
                    .copied()
                    .unwrap_or_default(),
            ),
        }
        if let Some(entry) = self.training.selected() {
            if (entry.readable || !entry.recording_url.is_empty())
                && self.training.document.resource_id != entry.id
            {
                self.send(
                    TrainingCommand::ReadGuide {
                        resource_id: entry.id.clone(),
                    },
                    cx,
                );
            }
        }
    }

    /// Open the system browser on an ordinary HTTPS address.
    fn open_url(url: &str, cx: &mut App) {
        if let Some(url) = model::https_url(url) {
            cx.open_url(&url);
        }
    }

    /// Where pressing an entry's main action goes: YouTube at the video's
    /// start time, or the page GitHub renders for a raw guide address.
    fn open_resource(resource: &TrainingResource, cx: &mut App) {
        if resource.url.is_empty() {
            return;
        }
        let url = model::youtube_watch_url(&resource.url)
            .unwrap_or_else(|| model::rendered_page(&resource.url));
        Self::open_url(&url, cx);
    }

    fn ensure_contribution(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match &self.training.contribution {
            None => {
                if self.contribute.is_none() {
                    self.send(TrainingCommand::OpenContribution, cx);
                }
            }
            Some(_) if self.contribute.is_none() => {
                let core = self.core.clone();
                self.contribute = Some(cx.new(|cx| forms::ContributeForm::new(core, window, cx)));
            }
            Some(_) => {}
        }
    }

    fn sync_review_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let wanted = self.training.review.is_some();
        if wanted && !self.review_open {
            self.review_open = true;
            // The shell may be creating this view in the same dispatch.
            cx.defer_in(window, |this, window, cx| {
                forms::open_review_dialog(this.core.clone(), cx.weak_entity(), window, cx);
            });
        } else if !wanted && self.review_open {
            self.review_open = false;
            window.close_dialog(cx);
        }
    }

    /// The dialog closed by itself (Escape, the overlay, Cancel).
    pub(crate) fn review_dialog_closed(&mut self, cx: &mut Context<Self>) {
        if self.review_open {
            self.review_open = false;
            if self.training.review.is_some() {
                self.send(TrainingCommand::CloseReview, cx);
            }
        }
    }

    fn copy_handle(&mut self, id: String, handle: String, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(handle));
        self.copied_handle = Some(id);
        self.copied_timer = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(1500))
                .await;
            let _ = this.update(cx, |this, cx| {
                this.copied_handle = None;
                cx.notify();
            });
        }));
        cx.notify();
    }

    // -- the frame ------------------------------------------------------------

    fn catalogue_known(&self) -> bool {
        self.training.status == TrainingStatus::Ready || !self.training.resources.is_empty()
    }

    fn loading(&self) -> bool {
        matches!(
            self.training.status,
            TrainingStatus::Idle | TrainingStatus::Loading
        )
    }

    fn section_count(&self, section: Section) -> Option<usize> {
        match section {
            Section::Library => self
                .catalogue_known()
                .then_some(self.training.resources.len()),
            Section::Lessons => {
                let lessons = self
                    .training
                    .resources
                    .iter()
                    .filter(|entry| entry.lesson_package().is_some())
                    .count();
                (lessons > 0).then_some(lessons)
            }
            Section::Trainers => (self.catalogue_known() && !self.training.trainers.is_empty())
                .then_some(self.training.trainers.len()),
            Section::Pending => (self.guides.may_moderate()
                && (self.guides.status == faf_domain::state::guides::GuidesStatus::Ready
                    || !self.guides.submissions.is_empty()))
            .then_some(self.guides.submissions.len()),
            Section::Hub | Section::Contribute => None,
        }
    }

    fn section_tabs(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = tokens(cx).clone();
        div()
            .id("training-sections")
            .role(Role::TabList)
            .aria_label(t("training.title"))
            .flex()
            // One row that scrolls sideways when it runs out of room, as the
            // web `.section-tabs` (`overflow-x: auto`); the list, not each tab,
            // overlaps the row's rule so the scroll clip keeps the underline.
            .overflow_x_scroll()
            .mb(px(-1.))
            .flex_1()
            .min_w_0()
            .gap(px(4.))
            .children(SECTIONS.iter().enumerate().map(|(index, &(section, key))| {
                let active = self.section == section;
                let label = t(key);
                let count = self.section_count(section);
                let focus = self.section_focus[index].clone().tab_stop(active);
                let focus_all = self.section_focus.clone();
                let press = self.action(cx, move |this, window, cx| {
                    this.set_section(section, window, cx)
                });
                let (click, a11y) = (press.clone(), press);
                div()
                    .id(("training-section", index))
                    .role(Role::Tab)
                    .aria_label(match count {
                        Some(count) => format!("{label} ({count})"),
                        None => label.clone(),
                    })
                    .aria_selected(active)
                    .track_focus(&focus)
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .px(px(14.))
                    .h(px(42.))
                    .flex_none()
                    .text_size(px(13.))
                    .font_weight(FontWeight(550.))
                    .border_b_2()
                    .border_color(if active {
                        colors.text
                    } else {
                        colors.text.opacity(0.)
                    })
                    .text_color(if active { colors.text } else { colors.muted })
                    .hover(|style| style.text_color(colors.text))
                    .focus_visible(|style| style.bg(colors.surface_hover))
                    .cursor_pointer()
                    .on_click(move |_, window, cx| click(window, cx))
                    .on_a11y_action(AccessibleAction::Click, move |_, window, cx| {
                        a11y(window, cx)
                    })
                    .on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                        if event.keystroke.modifiers.modified() {
                            return;
                        }
                        let next = match event.keystroke.key.as_str() {
                            "left" => (index + SECTIONS.len() - 1) % SECTIONS.len(),
                            "right" => (index + 1) % SECTIONS.len(),
                            "home" => 0,
                            "end" => SECTIONS.len() - 1,
                            "enter" | "space" => index,
                            _ => return,
                        };
                        focus_all[next].focus(window, cx);
                        this.set_section(SECTIONS[next].0, window, cx);
                        cx.stop_propagation();
                    }))
                    .child(label)
                    // The web section tabs' count chip.
                    .when_some(count, |tab, count| {
                        tab.child(
                            div()
                                .min_w(px(20.))
                                .h(px(18.))
                                .px(px(5.))
                                .flex()
                                .items_center()
                                .justify_center()
                                .bg(colors.surface_raised)
                                .rounded(colors.radius("sm") - px(2.))
                                .text_size(px(11.))
                                .font_weight(FontWeight::NORMAL)
                                .text_color(colors.muted)
                                .child(count.to_string()),
                        )
                    })
            }))
    }

    fn tabs_row(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = tokens(cx).clone();
        let narrow = window.viewport_size().width <= px(900.);
        let source = t(match self.training.source {
            TrainingSource::Remote => "training.source.remote",
            TrainingSource::Cached => "training.source.cached",
            TrainingSource::Bundled => "training.source.bundled",
        });
        div()
            .flex()
            .items_end()
            .gap(colors.space(3))
            .border_b_1()
            .border_color(colors.border)
            .child(self.section_tabs(cx))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(colors.space(2))
                    .pb(px(2.))
                    .when(!narrow, |row| {
                        row.child(
                            div()
                                .text_size(px(12.))
                                .text_color(colors.muted)
                                .child(source),
                        )
                    })
                    .child(
                        // A quiet tool beside the source, not a framed button
                        // (`.training-icon-button`).
                        ui::icon_button("training-refresh", "refresh", t("training.refresh"))
                            .ghost()
                            .size(px(30.))
                            .text_color(colors.muted)
                            .disabled(self.training.status == TrainingStatus::Loading)
                            .on_click(
                                cx.listener(|this, _, _, cx| this.send(TrainingCommand::Load, cx)),
                            ),
                    ),
            )
    }

    fn failure(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let TrainingStatus::Failed { reason } = &self.training.status else {
            return None;
        };
        let colors = tokens(cx).clone();
        Some(
            ui::state_line(
                "training-failed",
                t_args("training.loadFailed", &[("reason", reason)]),
                &colors,
            )
            .role(Role::Alert)
            .child(
                ui::button("training-retry", t("training.tryAgain"))
                    .icon(ui::glyph("refresh"))
                    .on_click(cx.listener(|this, _, _, cx| this.send(TrainingCommand::Load, cx))),
            ),
        )
    }

    fn panel(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        if let Some(entry) = self.training.selected().cloned() {
            return self.detail(&entry, window, cx).into_any_element();
        }
        match self.section {
            Section::Hub => self.hub(cx).into_any_element(),
            Section::Library => self.library(window, cx).into_any_element(),
            Section::Lessons => self.lessons(cx).into_any_element(),
            Section::Trainers => self.trainers(cx).into_any_element(),
            Section::Contribute => match &self.contribute {
                Some(form) => form.clone().into_any_element(),
                None => {
                    let colors = tokens(cx).clone();
                    ui::state_line(
                        "training-contribute-loading",
                        t("training.loading"),
                        &colors,
                    )
                    .into_any_element()
                }
            },
            Section::Pending => self.queue(cx).into_any_element(),
        }
    }

    /// The workspace's inner width: the window less the rail as the shell drew
    /// it and the view's horizontal padding.
    pub(super) fn workspace_width(window: &Window, cx: &App) -> f32 {
        let viewport = f32::from(window.viewport_size().width);
        (viewport - crate::shell::rail_width(window, cx) - 56.).max(200.)
    }

    /// How many cards fit across the workspace, at the web client's 200 px
    /// track.
    fn columns(window: &Window, cx: &App) -> usize {
        let width = Self::workspace_width(window, cx);
        (((width + 12.) / 212.) as usize).clamp(1, 8)
    }
}

impl Render for TrainingView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = tokens(cx).clone();
        let label = SECTIONS
            .iter()
            .find(|(section, _)| *section == self.section)
            .map(|(_, key)| t(key))
            .unwrap_or_default();
        self.columns_hint = Self::columns(window, cx);
        let tabs = self.tabs_row(window, cx);
        let failure = self.failure(cx);
        let panel = self.panel(window, cx);
        let guide_top = self.guide_top.clone();
        let top_probe = canvas(
            move |bounds, _, _| {
                guide_top.set(bounds.origin.y);
            },
            |_, _, _, _| {},
        )
        .h(px(0.))
        .w_full();
        div()
            .id("training")
            .size_full()
            .min_h_0()
            .min_w_0()
            .overflow_y_scroll()
            .overflow_x_hidden()
            .track_scroll(&self.scroll)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(colors.space(4))
                    .pt(crate::theme::page_padding(cx))
                    .px(crate::theme::page_padding(cx))
                    .pb(px(18.))
                    .text_size(px(13.))
                    .text_color(colors.text)
                    // The probe and the tabs as one block, so the zero-height
                    // probe takes no gap of its own above the tabs.
                    .child(div().flex().flex_col().child(top_probe).child(tabs))
                    .children(failure)
                    .child(
                        div()
                            .id("training-panel")
                            .role(Role::TabPanel)
                            .aria_label(label)
                            .flex()
                            .flex_col()
                            .gap(colors.space(4))
                            .child(panel),
                    ),
            )
    }
}

#[cfg(test)]
mod live_tests {
    use super::*;
    use faf_domain::state::guides::read_draft_images;
    use faf_domain::state::training::TrainingDocument;
    use std::prelude::rust_2021::test;

    struct Host {
        training: Entity<TrainingView>,
    }

    impl Render for Host {
        fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let colors = tokens(cx);
            div()
                .size_full()
                .bg(colors.bg)
                .text_color(colors.text)
                .child(self.training.clone())
        }
    }

    fn sample_recording_json() -> String {
        r#"{
            "schema": "faf-bo/1",
            "meta": {
                "name": "Dual Gap Eco Opening",
                "durationMs": 240000,
                "map": {
                    "name": "Dual Gap",
                    "sizeX": 512,
                    "sizeZ": 512,
                    "playable": { "x0": 32, "z0": 32, "x1": 480, "z1": 480 }
                }
            },
            "bo": {
                "name": "Armored Command Unit",
                "description": "ACU",
                "category": "acu",
                "startTime": 0,
                "finishTime": null,
                "entityId": "acu",
                "unitId": "UEL0001",
                "x": 96,
                "z": 96,
                "builds": [
                    {
                        "name": "T1 Land Factory",
                        "description": "",
                        "category": "factory",
                        "startTime": 4000,
                        "finishTime": 28000,
                        "entityId": "fac1",
                        "unitId": "UEB0101",
                        "x": 120,
                        "z": 110,
                        "builds": [
                            {
                                "name": "T1 Engineer",
                                "description": "",
                                "category": "engie",
                                "startTime": 29000,
                                "finishTime": 42000,
                                "entityId": "eng1",
                                "unitId": "UEL0105",
                                "x": 124,
                                "z": 114,
                                "builds": [
                                    {
                                        "name": "Mass Extractor",
                                        "description": "",
                                        "category": "mex",
                                        "startTime": 52000,
                                        "finishTime": 64000,
                                        "entityId": "mex2",
                                        "unitId": "UEB1103",
                                        "x": 202,
                                        "z": 148,
                                        "builds": []
                                    },
                                    {
                                        "name": "Reclaim",
                                        "description": "",
                                        "category": "reclaim",
                                        "startTime": 75000,
                                        "finishTime": 105000,
                                        "entityId": "eng1",
                                        "unitId": null,
                                        "x": 260,
                                        "z": 190,
                                        "builds": []
                                    },
                                    {
                                        "name": "Hydrocarbon Power Plant",
                                        "description": "",
                                        "category": "power",
                                        "startTime": 120000,
                                        "finishTime": 158000,
                                        "entityId": "hydro1",
                                        "unitId": "UEB1102",
                                        "x": 318,
                                        "z": 242,
                                        "builds": []
                                    }
                                ]
                            },
                            {
                                "name": "T1 Engineer",
                                "description": "",
                                "category": "engie",
                                "startTime": 43000,
                                "finishTime": 56000,
                                "entityId": "eng2",
                                "unitId": "UEL0105",
                                "x": 124,
                                "z": 114,
                                "builds": [
                                    {
                                        "name": "Power Generator",
                                        "description": "",
                                        "category": "power",
                                        "startTime": 64000,
                                        "finishTime": 78000,
                                        "entityId": "pgen2",
                                        "unitId": "UEB1101",
                                        "x": 145,
                                        "z": 210,
                                        "builds": []
                                    },
                                    {
                                        "name": "Mass Extractor",
                                        "description": "",
                                        "category": "mex",
                                        "startTime": 90000,
                                        "finishTime": 108000,
                                        "entityId": "mex3",
                                        "unitId": "UEB1103",
                                        "x": 182,
                                        "z": 312,
                                        "builds": []
                                    }
                                ]
                            },
                            {
                                "name": "Light Assault Bot",
                                "description": "",
                                "category": "unit",
                                "startTime": 58000,
                                "finishTime": 70000,
                                "entityId": "lab1",
                                "unitId": "UEL0106",
                                "x": 124,
                                "z": 114,
                                "builds": []
                            }
                        ]
                    },
                    {
                        "name": "Mass Extractor",
                        "description": "",
                        "category": "mex",
                        "startTime": 30000,
                        "finishTime": 38000,
                        "entityId": "mex1",
                        "unitId": "UEB1103",
                        "x": 92,
                        "z": 140,
                        "builds": []
                    },
                    {
                        "name": "Power Generator",
                        "description": "",
                        "category": "power",
                        "startTime": 40000,
                        "finishTime": 50000,
                        "entityId": "pgen1",
                        "unitId": "UEB1101",
                        "x": 100,
                        "z": 160,
                        "builds": []
                    }
                ]
            },
            "eco": {
                "fields": ["massStored", "engStored"],
                "labels": { "massStored": "Mass", "engStored": "Energy" },
                "rows": [
                    [0, 650, 4000],
                    [60000, 120, 800],
                    [80000, 0, 500],
                    [102000, 80, 0],
                    [125000, 150, 400],
                    [200000, 200, 900]
                ]
            },
            "markers": [
                { "type": "Blank Marker", "name": "ARMY_1", "x": 96, "z": 96 },
                { "type": "Blank Marker", "name": "ARMY_2", "x": 416, "z": 416 },
                { "type": "Mass", "name": "Mass 01", "x": 92, "z": 140 },
                { "type": "Mass", "name": "Mass 02", "x": 200, "z": 150 },
                { "type": "Mass", "name": "Mass 03", "x": 180, "z": 310 },
                { "type": "Hydrocarbon", "name": "Hydro 01", "x": 320, "z": 240 }
            ],
            "paths": [
                {
                    "id": "eng1",
                    "name": "T1 Engineer",
                    "cat": "engie",
                    "ordinal": 1,
                    "birth": 42000,
                    "points": [
                        { "t": 42000, "x": 124, "z": 114 },
                        { "t": 76000, "x": 230, "z": 170 },
                        { "t": 88000, "x": 265, "z": 192 },
                        { "t": 100000, "x": 288, "z": 212 }
                    ]
                },
                {
                    "id": "eng2",
                    "name": "T1 Engineer",
                    "cat": "engie",
                    "ordinal": 2,
                    "birth": 56000,
                    "points": [
                        { "t": 56000, "x": 124, "z": 114 }
                    ]
                },
                {
                    "id": "lab1",
                    "name": "Light Assault Bot",
                    "cat": "unit",
                    "ordinal": 1,
                    "birth": 70000,
                    "points": [
                        { "t": 70000, "x": 124, "z": 114 },
                        { "t": 120000, "x": 260, "z": 260 },
                        { "t": 160000, "x": 340, "z": 310 }
                    ]
                }
            ]
        }"#
        .to_owned()
    }

    #[test]
    #[ignore = "opens a real GPUI window offline to verify the training views and captures"]
    fn live_training_follow_ups() {
        std::env::set_var("FAF_FAKE_AUTH", "1");
        let capture_dir = std::env::var("FAF_TRAINING_CAPTURE_DIR").ok();
        if let Some(dir) = &capture_dir {
            let _ = std::fs::create_dir_all(dir);
        }

        gpui_kit::application()
            .with_assets(gpui_kit::assets::Assets)
            .run(move |cx| {
                gpui_kit::init(cx);
                crate::theme::Tokens::load("forgeDark").install(cx);
                let (core, runtime) = crate::core::start(cx);
                let bounds = Bounds::centered(None, size(px(1280.0), px(860.0)), cx);
                let training_slot: Rc<RefCell<Option<Entity<TrainingView>>>> =
                    Rc::new(RefCell::new(None));
                let slot_write = training_slot.clone();
                let (window_handle, _host) = gpui_kit::open_window(
                    WindowOptions {
                        window_bounds: Some(WindowBounds::Windowed(bounds)),
                        titlebar: Some(TitlebarOptions {
                            title: Some("FAForever Client (training check)".into()),
                            ..Default::default()
                        }),
                        ..Default::default()
                    },
                    cx,
                    |window, cx| {
                        let training = cx.new(|cx| TrainingView::new(core.clone(), window, cx));
                        *slot_write.borrow_mut() = Some(training.clone());
                        cx.new(|_| Host { training })
                    },
                )
                .expect("open training verification window");

                cx.spawn(async move |cx| {
                    let _keep_runtime = runtime;

                    async fn wait_for(
                        cx: &mut AsyncApp,
                        mut predicate: impl FnMut(&mut App) -> bool,
                    ) -> bool {
                        for _ in 0..150 {
                            if cx.update(&mut predicate) {
                                return true;
                            }
                            cx.background_executor()
                                .timer(Duration::from_millis(20))
                                .await;
                        }
                        cx.update(&mut predicate)
                    }

                    assert!(
                        wait_for(cx, |cx| {
                            core.read(cx).read(|state| {
                                state.training.status == TrainingStatus::Ready
                                    && !state.training.resources.is_empty()
                            })
                        })
                        .await,
                        "offline training catalogue did not load"
                    );

                    let training = training_slot.borrow().clone().expect("training view");
                    let capture = |name: &str, cx: &mut AsyncApp| {
                        if let Some(dir) = &capture_dir {
                            let path = std::path::PathBuf::from(dir).join(name);
                            capture_window_png(&window_handle, &path, cx);
                        }
                    };

                    // 1. Library with Channels card (scroll to end of 1v1 chapter, then open dialog).
                    cx.update(|cx| {
                        let _ = window_handle.update(cx, |_, window, cx| {
                            training.update(cx, |view, cx| {
                                view.set_section(Section::Library, window, cx);
                            });
                        });
                    });
                    cx.background_executor()
                        .timer(Duration::from_millis(160))
                        .await;
                    capture("01-library-channels.png", cx);

                    cx.update(|cx| {
                        let _ = window_handle.update(cx, |_, _, cx| {
                            training.update(cx, |view, cx| {
                                view.scroll.set_offset(point(px(0.), px(-760.)));
                                cx.notify();
                            });
                        });
                    });
                    cx.background_executor()
                        .timer(Duration::from_millis(140))
                        .await;
                    capture("01b-channels-card.png", cx);

                    cx.update(|cx| {
                        let _ = window_handle.update(cx, |_, window, cx| {
                            let mode = "1v1".to_owned();
                            let channels: Vec<TrainingResource> = {
                                let view = training.read(cx);
                                model::channels_for_mode(&view.training.resources, &mode)
                                    .into_iter()
                                    .map(|i| view.training.resources[i].clone())
                                    .collect()
                            };
                            assert!(!channels.is_empty(), "expected channels for 1v1 in seed catalogue");
                            library::open_channels_dialog(mode, channels, window, cx);
                        });
                    });
                    cx.background_executor()
                        .timer(Duration::from_millis(140))
                        .await;
                    capture("01c-channels-dialog.png", cx);
                    cx.update(|cx| {
                        let _ = window_handle.update(cx, |_, window, cx| {
                            window.close_all_dialogs(cx);
                        });
                    });
                    cx.background_executor()
                        .timer(Duration::from_millis(80))
                        .await;

                    // 2. Recorded-run analysis: RunAnalysis + BuildFlow + RunMap + prose.
                    cx.update(|cx| {
                        let _ = window_handle.update(cx, |_, _, cx| {
                            training.update(cx, |view, cx| {
                                let res = TrainingResource {
                                    id: "test-bo-run".into(),
                                    title: "Dual Gap Eco Opening".into(),
                                    summary: "Recorded build order with stalls and engineer routing.".into(),
                                    kind: TrainingKind::BuildOrder,
                                    game_modes: vec!["4v4".into()],
                                    maps: vec!["Dual Gap".into()],
                                    readable: true,
                                    recording_url: "https://raw.githubusercontent.com/FAForeverRustClient/guides/main/recordings/test.json".into(),
                                    ..Default::default()
                                };
                                view.training.resources.push(res);
                                view.training.selected_id = Some("test-bo-run".into());
                                view.training.document = TrainingDocument {
                                    resource_id: "test-bo-run".into(),
                                    status: TrainingStatus::Ready,
                                    markdown: "# Dual Gap Eco Opening\n\n## Opening\n\nBuild 1st land factory, then expand north.\n\n## Reclaim\n\nSend the first engineer across the centre rocks.".into(),
                                    recording_status: TrainingStatus::Ready,
                                    recording: sample_recording_json(),
                                };
                                cx.notify();
                            });
                        });
                    });
                    cx.background_executor()
                        .timer(Duration::from_millis(200))
                        .await;
                    cx.update(|cx| {
                        assert!(
                            training
                                .read(cx)
                                .run_analysis
                                .as_ref()
                                .is_some_and(|r| r.env.is_some()),
                            "recording envelope did not parse into RunState"
                        );
                    });
                    capture("02-run-analysis.png", cx);

                    // Bidirectional hover check.
                    cx.update(|cx| {
                        let _ = window_handle.update(cx, |_, _, cx| {
                            training.update(cx, |view, cx| {
                                if let Some(run) = view.run_analysis.as_mut() {
                                    run.hovered = Some("eng1".into());
                                }
                                cx.notify();
                            });
                        });
                    });
                    cx.background_executor()
                        .timer(Duration::from_millis(140))
                        .await;
                    capture("03-run-analysis-hover.png", cx);

                    // 3. Guide reader with right-hand contents column.
                    cx.update(|cx| {
                        let _ = window_handle.update(cx, |_, _, cx| {
                            training.update(cx, |view, cx| {
                                let res = TrainingResource {
                                    id: "test-guide-toc".into(),
                                    title: "1v1 Fundamentals".into(),
                                    summary: "Multi-section guide exercising the contents column.".into(),
                                    kind: TrainingKind::Guide,
                                    game_modes: vec!["1v1".into()],
                                    readable: true,
                                    ..Default::default()
                                };
                                view.training.resources.push(res);
                                view.training.selected_id = Some("test-guide-toc".into());
                                view.training.document = TrainingDocument {
                                    resource_id: "test-guide-toc".into(),
                                    status: TrainingStatus::Ready,
                                    markdown: "# 1v1 Fundamentals\n\n## Opening\n\nStart with factories and mexes.\n\n### First minute\n\nKeep the queue moving.\n\n## Scouting\n\nAlways scout before committing.\n\n## Mid game\n\nUpgrade mexes to Tech 2.\n\n## Late game\n\nTransition to Tech 3 and air control.".into(),
                                    recording_status: TrainingStatus::Idle,
                                    recording: String::new(),
                                };
                                cx.notify();
                            });
                        });
                    });
                    cx.background_executor()
                        .timer(Duration::from_millis(180))
                        .await;
                    capture("04-guide-contents.png", cx);

                    // 4. Contribution editor: toolbar, picture attachment, picture bar, preview.
                    let png_bytes = faf_app::infra::png::encode_png(
                        8,
                        8,
                        &[80, 180, 220, 255].repeat(64),
                    );
                    let temp_png = std::env::temp_dir().join("faf-training-test-shot.png");
                    std::fs::write(&temp_png, &png_bytes).expect("write temp png");

                    cx.update(|cx| {
                        let _ = window_handle.update(cx, |_, window, cx| {
                            training.update(cx, |view, cx| {
                                view.training.selected_id = None;
                                view.set_section(Section::Contribute, window, cx);
                            });
                        });
                    });
                    assert!(
                        wait_for(cx, |cx| training.read(cx).contribute.is_some()).await,
                        "contribute form did not mount"
                    );
                    cx.background_executor()
                        .timer(Duration::from_millis(120))
                        .await;

                    let temp_clone = temp_png.clone();
                    cx.update(|cx| {
                        let _ = window_handle.update(cx, |_, window, cx| {
                            let form = training.read(cx).contribute.clone().unwrap();
                            form.update(cx, |form, cx| {
                                form.draft.title = "Early Air Control".into();
                                form.draft.body = "Build interceptors first\nalt + right click".into();
                                form.body.update(cx, |body, cx| {
                                    body.set_value(form.draft.body.clone(), window, cx);
                                    body.set_selected_range(6..18, cx);
                                });
                                form.run_format(
                                    editor::FormatAction::Wrap {
                                        before: "**",
                                        after: "**",
                                    },
                                    window,
                                    cx,
                                );
                                assert!(form.draft.body.contains("**interceptors**"));

                                let end = form.draft.body.len();
                                form.body.update(cx, |body, cx| {
                                    body.set_selected_range(end..end, cx);
                                });
                                form.insert_faction_tabs(window, cx);
                                assert!(form.draft.body.contains("### UEF"));

                                form.attach_paths(&[temp_clone], window, cx);
                                assert!(
                                    form.active_picture.is_some(),
                                    "picture bar did not activate on inserted picture"
                                );
                                form.edit_active_picture(
                                    Some("Air staging area"),
                                    Some(Some(editor::FigureAlign::Center)),
                                    window,
                                    cx,
                                );
                                assert!(form
                                    .draft
                                    .body
                                    .contains("![Air staging area](images/faf-training-test-shot.png){.align-center}"));

                                let imgs = editor::draft_images_for(&form.draft.body);
                                assert_eq!(imgs.len(), 1);
                                read_draft_images(&form.draft.body, &imgs)
                                    .expect("domain validates attached image");
                            });
                        });
                    });
                    cx.background_executor()
                        .timer(Duration::from_millis(200))
                        .await;
                    capture("05-contribute-editor.png", cx);

                    cx.update(|cx| {
                        let _ = window_handle.update(cx, |_, _, cx| {
                            training.update(cx, |view, cx| {
                                view.scroll.set_offset(point(px(0.), px(-560.)));
                                cx.notify();
                            });
                        });
                    });
                    cx.background_executor()
                        .timer(Duration::from_millis(160))
                        .await;
                    capture("05b-contribute-toolbar-attachments.png", cx);

                    editor::clear_attachments();
                    let _ = std::fs::remove_file(&temp_png);
                    cx.update(|cx| cx.quit());
                })
                .detach();
            });
    }

    #[cfg(windows)]
    fn capture_window_png(
        window_handle: &AnyWindowHandle,
        path: &std::path::Path,
        cx: &mut AsyncApp,
    ) {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        use windows::Win32::Foundation::{HWND, RECT};
        use windows::Win32::Graphics::Gdi::{
            CreateCompatibleBitmap, CreateCompatibleDC, DeleteDC, DeleteObject, GetDC, GetDIBits,
            ReleaseDC, SelectObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS,
        };
        use windows::Win32::UI::WindowsAndMessaging::GetWindowRect;

        #[link(name = "user32")]
        extern "system" {
            fn PrintWindow(
                hwnd: *mut core::ffi::c_void,
                hdc: *mut core::ffi::c_void,
                flags: u32,
            ) -> i32;
        }
        const PW_RENDERFULLCONTENT: u32 = 2;

        let hwnd = cx.update(|cx| {
            window_handle
                .update(cx, |_, window, _| {
                    let Ok(handle) = HasWindowHandle::window_handle(window) else {
                        return None;
                    };
                    match handle.as_raw() {
                        RawWindowHandle::Win32(win32) => Some(win32.hwnd.get()),
                        _ => None,
                    }
                })
                .ok()
                .flatten()
        });
        let Some(hwnd_raw) = hwnd else {
            return;
        };
        let hwnd = HWND(hwnd_raw as _);
        unsafe {
            let mut rect = RECT::default();
            if GetWindowRect(hwnd, &mut rect).is_err() {
                return;
            }
            let width = rect.right - rect.left;
            let height = rect.bottom - rect.top;
            if width <= 0 || height <= 0 {
                return;
            }
            let screen_dc = GetDC(None);
            let mem_dc = CreateCompatibleDC(Some(screen_dc));
            let bitmap = CreateCompatibleBitmap(screen_dc, width, height);
            let old = SelectObject(mem_dc, bitmap.into());
            let printed = PrintWindow(hwnd.0, mem_dc.0, PW_RENDERFULLCONTENT);
            let mut bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: width,
                    biHeight: -height,
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut bgra = vec![0u8; (width * height * 4) as usize];
            let rows = if printed != 0 {
                GetDIBits(
                    mem_dc,
                    bitmap,
                    0,
                    height as u32,
                    Some(bgra.as_mut_ptr().cast()),
                    &mut bmi,
                    DIB_RGB_COLORS,
                )
            } else {
                0
            };
            SelectObject(mem_dc, old);
            let _ = DeleteObject(bitmap.into());
            let _ = DeleteDC(mem_dc);
            let _ = ReleaseDC(None, screen_dc);
            if rows == 0 {
                return;
            }
            for px in bgra.as_chunks_mut::<4>().0 {
                px.swap(0, 2);
                px[3] = 255;
            }
            let png = faf_app::infra::png::encode_png(width as u32, height as u32, &bgra);
            let _ = std::fs::write(path, png);
        }
    }

    #[cfg(not(windows))]
    fn capture_window_png(_: &AnyWindowHandle, _: &std::path::Path, _: &mut AsyncApp) {}
}
