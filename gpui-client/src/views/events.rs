//! The Events tab, a port of `ui/src/features/events/`: the community
//! calendar. The catalogue comes from the events slice; tournaments and
//! released patches are read out of the slices their own tabs fill, and
//! `feed.rs` merges the three, as `calendarFeed.ts` does in the web client.
//! Keep the constructor's signature: `views::build` calls it.
//!
//! Every date and time on this tab is UTC (see `events/calendar.rs`).

mod calendar;
mod detail;
mod feed;
mod panes;
mod present;
mod query;
mod submission;
mod submit;

use crate::menu::AccessibleMenu;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use faf_domain::state::{
    CalendarEvent, CalendarView, EventCategory, EventOrigin, EventsCommand, EventsSource,
    EventsStatus, Tab, TourneyCategory, WeekStart,
};
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::menu::PopupMenuItem;
use gpui_kit::component::{Disableable, IconName, Sizable};
use gpui_kit::prelude::*;
use gpui_kit::*;

use crate::core::{Core, Slice, StateChanged};
use crate::i18n::{t, t_args};
use crate::theme::tokens;
use calendar::{add_months, iso_day, resolve_anchor, view_window, DAY_SECONDS};
use feed::{build_feed, day_of, matches, Entry, ReleaseRow, TourneyRow};
use present::{category_label, month_title, week_title, CATEGORIES};
use query::QueryDraft;

/// The view tabs, in the web client's order.
const VIEWS: [(CalendarView, &str); 3] = [
    (CalendarView::Upcoming, "events.view.upcoming"),
    (CalendarView::Month, "events.view.month"),
    (CalendarView::Week, "events.view.week"),
];

/// How often the clock the view is drawn against is re-read.
const CLOCK_TICK: Duration = Duration::from_secs(60);

/// How long typing rests before the slice is told.
const TEXT_DEBOUNCE: Duration = Duration::from_millis(250);

/// Below this window width the detail panel goes under the calendar
/// (`@media (max-width: 760px)` in `events.css`).
const STACK_BELOW: f32 = 760.;

/// The detail panel's share of the row beside the calendar, and its bounds
/// (the web `clamp(272px, 26%, 340px)`).
const PANEL_SHARE: f32 = 0.26;
const PANEL_MIN: f32 = 272.;
const PANEL_MAX: f32 = 340.;

fn unix_now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs() as i64)
}

pub struct EventsView {
    core: Entity<Core>,
    // Copied out of the state.
    catalogue: Vec<CalendarEvent>,
    source: EventsSource,
    submit_url: String,
    status: EventsStatus,
    view: CalendarView,
    anchor_raw: String,
    selected: Option<String>,
    tourneys: Vec<TourneyRow>,
    releases: Vec<ReleaseRow>,
    week_start: WeekStart,
    /// Lead time in minutes by occurrence key.
    reminders: HashMap<String, u32>,
    reminded: HashSet<String>,
    active: bool,
    dirty_slices: std::collections::BTreeSet<Slice>,
    clock_dirty: bool,
    // Derived on every change.
    now: i64,
    anchor: i64,
    entries: Vec<Entry>,
    by_day: HashMap<i64, Vec<usize>>,
    open: Option<Entry>,
    /// The upcoming list's rows: one day each, with its entries' indices.
    agenda: Vec<(i64, Vec<usize>)>,
    // The view's own.
    query: QueryDraft,
    search: Entity<InputState>,
    send_text: Option<Task<()>>,
    view_focus: Vec<FocusHandle>,
    _clock: Task<()>,
    _subscriptions: [Subscription; 2],
}

impl EventsView {
    pub fn new(core: Entity<Core>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let initial_query = core.read(cx).read(|state| state.events.query.clone());
        let search = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(t("events.filter.search"))
                .default_value(initial_query.text.clone())
        });
        let search_subscription = cx.subscribe_in(&search, window, |this, input, event, _, cx| {
            if matches!(event, InputEvent::Change) {
                let value = input.read(cx).value().to_string();
                this.type_text(value, cx);
            }
        });
        let core_subscription = cx.subscribe_in(
            &core,
            window,
            |this, _, event: &StateChanged, window, cx| this.refresh(event, window, cx),
        );
        let clock = cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(CLOCK_TICK).await;
            if this
                .update(cx, |this, cx| {
                    this.now = unix_now();
                    if !this.active {
                        this.clock_dirty = true;
                        return;
                    }
                    this.recompute();
                    cx.notify();
                })
                .is_err()
            {
                break;
            }
        });
        let mut view = Self {
            core,
            catalogue: Vec::new(),
            source: EventsSource::Bundled,
            submit_url: String::new(),
            status: EventsStatus::Idle,
            view: CalendarView::Month,
            anchor_raw: String::new(),
            selected: None,
            tourneys: Vec::new(),
            releases: Vec::new(),
            week_start: WeekStart::Monday,
            reminders: HashMap::new(),
            reminded: HashSet::new(),
            active: false,
            dirty_slices: std::collections::BTreeSet::new(),
            clock_dirty: false,
            now: unix_now(),
            anchor: 0,
            entries: Vec::new(),
            by_day: HashMap::new(),
            open: None,
            agenda: Vec::new(),
            query: QueryDraft::new(initial_query),
            search,
            send_text: None,
            view_focus: VIEWS.iter().map(|_| cx.focus_handle()).collect(),
            _clock: clock,
            _subscriptions: [search_subscription, core_subscription],
        };
        view.refresh(&StateChanged([Slice::All].into()), window, cx);
        view
    }

    fn send(&self, command: impl Into<faf_domain::AppCommand>, cx: &App) {
        self.core.read(cx).dispatch(command);
    }

    fn refresh(&mut self, event: &StateChanged, window: &mut Window, cx: &mut Context<Self>) {
        let mut events = event.touches(Slice::Events);
        let mut tourney = event.touches(Slice::Tourney);
        let mut changelog = event.touches(Slice::Changelog);
        let mut settings = event.touches(Slice::Settings);
        let nav = event.touches(Slice::Nav);
        if !(events || tourney || changelog || settings || nav) {
            return;
        }
        let was_active = self.active;
        let active = if nav {
            self.core
                .read(cx)
                .read(|state| state.nav.active_tab == Tab::Events)
        } else {
            was_active
        };
        if !active {
            for slice in [
                Slice::Events,
                Slice::Tourney,
                Slice::Changelog,
                Slice::Settings,
            ] {
                if event.touches(slice) {
                    self.dirty_slices.insert(slice);
                }
            }
            self.active = false;
            return;
        }
        let became_active = !was_active && active;
        let clock_dirty = std::mem::take(&mut self.clock_dirty);
        if became_active && !self.dirty_slices.is_empty() {
            events |= self.dirty_slices.contains(&Slice::Events);
            tourney |= self.dirty_slices.contains(&Slice::Tourney);
            changelog |= self.dirty_slices.contains(&Slice::Changelog);
            settings |= self.dirty_slices.contains(&Slice::Settings);
            self.dirty_slices.clear();
        }
        let mut slice_query = None;
        self.core.read(cx).read(|state| {
            if events {
                let slice = &state.events;
                self.catalogue.clone_from(&slice.catalogue);
                self.source = slice.source;
                self.submit_url.clone_from(&slice.submit_url);
                self.status = slice.status.clone();
                self.view = slice.view;
                self.anchor_raw.clone_from(&slice.anchor);
                self.selected.clone_from(&slice.selected);
                slice_query = Some(slice.query.clone());
            }
            if tourney {
                self.tourneys = state
                    .tourney
                    .events
                    .iter()
                    .map(|tourney| TourneyRow {
                        id: tourney.id.clone(),
                        name: tourney.name.clone(),
                        published: tourney.published,
                        abandoned: tourney.abandoned,
                        event_date: tourney.event_date,
                        official: tourney.category == TourneyCategory::Official,
                        series_name: tourney.series_name.clone(),
                    })
                    .collect();
            }
            if changelog {
                self.releases = state
                    .changelog
                    .releases
                    .iter()
                    .map(|release| ReleaseRow {
                        id: release.id.clone(),
                        kind: release.kind.clone(),
                        date: release.date.clone(),
                    })
                    .collect();
            }
            if settings {
                let preferences = &state.settings.events;
                self.week_start = preferences.week_start;
                self.reminders = preferences
                    .reminders
                    .iter()
                    .map(|reminder| (reminder.occurrence_id.clone(), reminder.lead_minutes))
                    .collect();
                self.reminded = self.reminders.keys().cloned().collect();
            }
        });
        // Fetched on every visit, as the web view does on mount: an event
        // added an hour ago should not need a restart.
        if became_active {
            self.send(EventsCommand::Load, cx);
        }
        self.active = true;
        if let Some(query) = slice_query {
            if self.query.echo(&query) {
                self.send_text = None;
                let text = query.text.clone();
                self.search
                    .update(cx, |input, cx| input.set_value(text, window, cx));
            }
        }
        if became_active || clock_dirty || events || tourney || changelog || settings {
            self.recompute();
            cx.notify();
        }
    }

    /// Rebuild everything drawn from the copied state, the clock and the
    /// filters.
    fn recompute(&mut self) {
        self.anchor = resolve_anchor(&self.anchor_raw, self.now);
        let (from, to) = view_window(self.view, self.anchor, self.week_start, self.now);
        let feed = build_feed(&self.catalogue, &self.tourneys, &self.releases, from, to);
        let filter = &self.query.current;
        self.entries = feed
            .into_iter()
            .filter(|entry| matches(entry, filter, &self.reminded))
            .collect();

        self.by_day.clear();
        self.agenda.clear();
        for (index, entry) in self.entries.iter().enumerate() {
            let day = day_of(entry);
            self.by_day.entry(day).or_default().push(index);
            match self.agenda.last_mut() {
                Some((last, indices)) if *last == day => indices.push(index),
                _ => self.agenda.push((day, vec![index])),
            }
        }

        // The open occurrence is usually on screen. When it is not (a
        // reminder opened it, or a filter hides it), fall back to a wide
        // window with no filters so it still opens.
        self.open = self.selected.as_ref().and_then(|selected| {
            self.entries
                .iter()
                .find(|entry| &entry.id == selected)
                .cloned()
                .or_else(|| {
                    build_feed(
                        &self.catalogue,
                        &self.tourneys,
                        &self.releases,
                        self.now - 31 * DAY_SECONDS,
                        self.now + 366 * DAY_SECONDS,
                    )
                    .into_iter()
                    .find(|entry| &entry.id == selected)
                })
        });
    }

    fn type_text(&mut self, value: String, cx: &mut Context<Self>) {
        if value == self.query.current.text {
            return;
        }
        self.query.set_text(value);
        self.recompute();
        self.send_text = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(TEXT_DEBOUNCE).await;
            let _ = this.update(cx, |this, cx| {
                this.send_text = None;
                let query = this.query.deliver();
                this.send(EventsCommand::SetQuery { query }, cx);
            });
        }));
        cx.notify();
    }

    fn patch_query(
        &mut self,
        change: impl FnOnce(&mut faf_domain::state::EventsQuery),
        cx: &mut Context<Self>,
    ) {
        self.send_text = None;
        let query = self.query.patch(change);
        self.send(EventsCommand::SetQuery { query }, cx);
        self.recompute();
        cx.notify();
    }

    fn clear_filters(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.patch_query(
            |query| {
                query.text.clear();
                query.category = None;
                query.origin = None;
                query.only_reminders = false;
            },
            cx,
        );
        self.search
            .update(cx, |input, cx| input.set_value("", window, cx));
    }

    fn set_view(&self, view: CalendarView, cx: &App) {
        self.send(EventsCommand::SetView { view }, cx);
    }

    fn step(&self, direction: i64, cx: &App) {
        let moved = match self.view {
            CalendarView::Month => add_months(self.anchor, direction),
            _ => self.anchor + direction * 7,
        };
        self.send(
            EventsCommand::SetAnchor {
                day: iso_day(moved),
            },
            cx,
        );
    }

    /// Whether the catalogue has answered, either way: only then can an empty
    /// period be told apart from one still loading.
    fn settled(&self) -> bool {
        matches!(
            self.status,
            EventsStatus::Ready | EventsStatus::Failed { .. }
        )
    }

    fn head(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = tokens(cx).clone();
        let title = t("events.title");
        div()
            .flex()
            .items_center()
            .justify_between()
            .gap(colors.space(3))
            .child(
                div()
                    .id("events-title")
                    .role(Role::Heading)
                    .aria_level(1)
                    .aria_label(title.clone())
                    .text_size(px(20.))
                    .line_height(px(24.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(title),
            )
            // Only when the catalogue was read from the network: the bundled
            // copy names no submission address.
            .when(!self.submit_url.is_empty(), |node| {
                node.child(
                    crate::controls::button("events-suggest")
                        .h(px(32.))
                        .icon(IconName::Plus)
                        .label(t("events.suggest"))
                        .on_click(cx.listener(|this, _, window, cx| this.open_submit(window, cx))),
                )
            })
    }

    fn view_tabs(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = tokens(cx).clone();
        div()
            .id("events-views")
            .role(Role::TabList)
            .aria_label(t("events.view.aria"))
            .flex()
            // The web `.section-tabs` gap between tabs.
            .gap(px(4.))
            .border_b_1()
            .border_color(colors.border)
            .children(VIEWS.iter().enumerate().map(|(index, &(view, key))| {
                let active = self.view == view;
                let label = t(key);
                let focus = self.view_focus[index].clone().tab_stop(active);
                let focus_all = self.view_focus.clone();
                let core = self.core.clone();
                div()
                    .id(("events-view", index))
                    .role(Role::Tab)
                    .aria_label(label.clone())
                    .aria_selected(active)
                    .track_focus(&focus)
                    .flex()
                    .items_center()
                    .px(px(14.))
                    .h(px(42.))
                    .mb(px(-1.))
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
                    .on_click(cx.listener(move |this, _, _, cx| this.set_view(view, cx)))
                    .on_a11y_action(AccessibleAction::Click, move |_, _, cx| {
                        core.read(cx).dispatch(EventsCommand::SetView { view });
                    })
                    .on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                        let Some(next) = crate::tab_keys::tab_key_target(event, index, VIEWS.len())
                        else {
                            return;
                        };
                        focus_all[next].focus(window, cx);
                        this.set_view(VIEWS[next].0, cx);
                        cx.stop_propagation();
                    }))
                    .child(label)
            }))
    }

    fn period(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = tokens(cx).clone();
        let title = match self.view {
            CalendarView::Month => month_title(self.anchor),
            _ => week_title(self.anchor, self.week_start),
        };
        let previous = t("events.period.previous");
        let next = t("events.period.next");
        div()
            .id("events-period")
            .role(Role::Group)
            .aria_label(t("events.period.aria"))
            .flex()
            .items_center()
            .gap(colors.space(2))
            .child(
                crate::controls::button("events-today")
                    .h(px(32.))
                    .label(t("events.period.today"))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.send(EventsCommand::SetAnchor { day: String::new() }, cx)
                    })),
            )
            .child(
                div()
                    .flex()
                    .gap(px(4.))
                    .child(
                        crate::controls::button("events-previous")
                            .size(px(32.))
                            .icon(crate::theme::icon("arrowLeft").size(px(15.)))
                            .accessibility_label(previous.clone())
                            .tooltip(previous)
                            .on_click(cx.listener(|this, _, _, cx| this.step(-1, cx))),
                    )
                    .child(
                        crate::controls::button("events-next")
                            .size(px(32.))
                            .icon(crate::theme::icon("arrowRight").size(px(15.)))
                            .accessibility_label(next.clone())
                            .tooltip(next)
                            .on_click(cx.listener(|this, _, _, cx| this.step(1, cx))),
                    ),
            )
            .child(
                div()
                    .min_w(px(150.))
                    .text_size(px(14.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(title),
            )
    }

    fn filters(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = tokens(cx).clone();
        let query = self.query.current.clone();
        let category_name = query.category.map_or_else(
            || t("events.filter.allCategories"),
            |c| t(category_label(c)),
        );
        let weak = cx.weak_entity();
        let mut options: Vec<(Option<EventCategory>, String)> =
            vec![(None, t("events.filter.allCategories"))];
        options.extend(
            CATEGORIES
                .iter()
                .map(|&(category, key, _)| (Some(category), t(key))),
        );
        let category = category_select(
            "events-category",
            category_name,
            t("events.filter.category"),
            options,
            query.category,
            move |category, _, cx| {
                let _ = weak.update(cx, |this, cx| {
                    this.patch_query(|query| query.category = category, cx)
                });
            },
            &colors,
        );
        let mut origin_chip = |id: &'static str, origin: EventOrigin, icon: &str, key: &str| {
            let on = query.origin == Some(origin);
            filter_chip(id, icon, t(key), on, cx, move |this, cx| {
                this.patch_query(
                    |query| query.origin = if on { None } else { Some(origin) },
                    cx,
                )
            })
        };
        let official = origin_chip(
            "events-official",
            EventOrigin::Official,
            "shield",
            "events.origin.official",
        );
        let community = origin_chip(
            "events-community",
            EventOrigin::Community,
            "users",
            "events.origin.community",
        );
        let mine = query.only_reminders;
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(colors.space(2))
            .child(
                div().w(px(220.)).min_w(px(160.)).child(
                    Input::new(&self.search)
                        .small()
                        .min_h(px(32.))
                        .text_size(px(13.))
                        .bg(colors.surface)
                        .prefix(
                            crate::theme::icon("search")
                                .size(px(14.))
                                .text_color(colors.muted),
                        )
                        .aria_label(t("events.filter.search")),
                ),
            )
            .child(div().w(px(172.)).child(category))
            .child(official)
            .child(community)
            .child(filter_chip(
                "events-mine",
                "bell",
                t("events.filter.mine"),
                mine,
                cx,
                move |this, cx| this.patch_query(|query| query.only_reminders = !mine, cx),
            ))
    }

    fn failed_notice(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let EventsStatus::Failed { reason } = &self.status else {
            return None;
        };
        let colors = tokens(cx).clone();
        let message = t_args("events.failed", &[("reason", reason)]);
        Some(
            div()
                .id("events-failed")
                .role(Role::Alert)
                .aria_label(message.clone())
                .flex()
                .items_center()
                .justify_between()
                .gap(colors.space(3))
                .px(colors.space(3))
                .py(colors.space(2))
                .rounded(colors.radius("md"))
                .border_1()
                .border_color(colors.error)
                .bg(colors.surface)
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_color(colors.color("error-text"))
                        .child(message),
                )
                .child(
                    crate::controls::button("events-retry")
                        .h(px(32.))
                        .label(t("common.retry"))
                        .on_click(cx.listener(|this, _, _, cx| this.send(EventsCommand::Load, cx))),
                ),
        )
    }

    /// The line over an empty grid: the grid stays drawn, and this says why
    /// it is blank.
    fn empty_line(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        if !self.settled() || !self.entries.is_empty() || self.view == CalendarView::Upcoming {
            return None;
        }
        let colors = tokens(cx).clone();
        let filtered = self.query.filtered();
        let label = if filtered {
            t("events.emptyFiltered")
        } else {
            format!("{} {}", t("events.emptyTitle"), t("events.emptyHint"))
        };
        Some(
            div()
                .id("events-empty")
                .role(Role::Status)
                .aria_label(label)
                .flex()
                .flex_wrap()
                .items_center()
                .gap(colors.space(3))
                .when(filtered, |node| {
                    node.child(
                        div()
                            .text_color(colors.muted)
                            .child(t("events.emptyFiltered")),
                    )
                    .child(clear_button(cx))
                })
                .when(!filtered, |node| {
                    node.child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap(px(4.))
                            .child(
                                div()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(t("events.emptyTitle")),
                            )
                            .child(div().text_color(colors.muted).child(t("events.emptyHint"))),
                    )
                }),
        )
    }

    fn open_submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        submit::open(self.submit_url.clone(), window, cx);
    }
}

impl Render for EventsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = tokens(cx).clone();
        let stacked = f32::from(window.viewport_size().width) <= STACK_BELOW;
        // The month and the week are as tall as their days and the note sits
        // under them, as in the web layout; they scroll only when the
        // workspace is shorter than they are.
        let main = match self.view {
            CalendarView::Month => div()
                .id("events-month-scroll")
                .min_h_0()
                .overflow_y_scroll()
                .child(self.month(cx))
                .into_any_element(),
            CalendarView::Week => div()
                .id("events-week-scroll")
                .min_h_0()
                .overflow_y_scroll()
                .child(self.week(cx))
                .into_any_element(),
            CalendarView::Upcoming => self.upcoming(window, cx).into_any_element(),
        };
        let bundled = (self.source == EventsSource::Bundled
            && !matches!(self.status, EventsStatus::Failed { .. }))
        .then(|| {
            let notice = t("events.bundled");
            div()
                .id("events-bundled")
                .role(Role::Status)
                .aria_label(notice.clone())
                .text_size(px(12.))
                .text_color(colors.muted)
                .child(notice)
        });
        let panel_label = t(VIEWS
            .iter()
            .find(|(view, _)| *view == self.view)
            .map_or("events.view.month", |(_, key)| key));
        div()
            .id("events")
            .size_full()
            .min_h_0()
            .min_w_0()
            .overflow_hidden()
            .pt(crate::theme::page_padding(cx))
            .px(crate::theme::page_padding(cx))
            .pb(px(18.))
            .flex()
            .flex_col()
            .gap(px(12.))
            .text_size(px(13.))
            .child(self.head(cx))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(colors.space(3))
                    .child(self.view_tabs(cx))
                    .when(self.view != CalendarView::Upcoming, |node| {
                        node.child(self.period(cx))
                    }),
            )
            .child(self.filters(cx))
            .children(self.failed_notice(cx))
            .child(
                div()
                    .id("events-layout")
                    .flex()
                    .when(stacked, |node| node.flex_col().overflow_y_scroll())
                    .flex_1()
                    .min_h_0()
                    .gap(colors.space(4))
                    .child(
                        div()
                            .id("events-panel")
                            .role(Role::TabPanel)
                            .aria_label(panel_label)
                            .flex()
                            .flex_col()
                            .when(!stacked, |node| node.flex_1().min_h_0())
                            .when(stacked, |node| {
                                node.flex_none()
                                    .w_full()
                                    .when(self.view == CalendarView::Upcoming, |upcoming| {
                                        upcoming.h(px(340.))
                                    })
                            })
                            .min_w_0()
                            .gap(colors.space(3))
                            .children(self.empty_line(cx))
                            .child(main)
                            .children(bundled),
                    )
                    .child(
                        div()
                            .id("events-detail-scroll")
                            .flex_none()
                            .when(stacked, |node| node.w_full())
                            .when(!stacked, |node| {
                                node.w(relative(PANEL_SHARE))
                                    .min_w(px(PANEL_MIN))
                                    .max_w(px(PANEL_MAX))
                                    .min_h_0()
                                    .overflow_y_scroll()
                            })
                            .child(self.detail(cx)),
                    ),
            )
    }
}

/// One of the filter row's toggles, as the web `events-chip`: quiet text on
/// the surface, the accent's wash and border while it is on.
fn filter_chip(
    id: &'static str,
    icon: &str,
    label: String,
    on: bool,
    cx: &mut Context<EventsView>,
    toggle: impl Fn(&mut EventsView, &mut Context<EventsView>) + 'static,
) -> Stateful<Div> {
    let colors = tokens(cx).clone();
    let toggle = Rc::new(toggle);
    let (click, key) = (toggle.clone(), toggle.clone());
    let view = cx.weak_entity();
    div()
        .id(id)
        .role(Role::Button)
        .aria_label(label.clone())
        .aria_toggled(if on { Toggled::True } else { Toggled::False })
        .tab_index(0)
        .flex_none()
        .h(px(32.))
        .px(px(12.))
        .flex()
        .items_center()
        .gap(px(6.))
        .text_size(px(13.))
        .whitespace_nowrap()
        .rounded(colors.radius("md"))
        .border_1()
        .cursor_pointer()
        .map(|chip| {
            if on {
                chip.text_color(colors.text)
                    .bg(colors.color("accent-glow"))
                    .border_color(colors.accent)
            } else {
                chip.text_color(colors.muted)
                    .bg(colors.surface)
                    .border_color(colors.border)
                    .hover(|style| style.text_color(colors.text).bg(colors.surface_hover))
            }
        })
        .focus_visible(|style| style.border_color(colors.accent))
        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| click(this, cx)))
        .on_key_down(cx.listener(move |this, event: &KeyDownEvent, _, cx| {
            if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                key(this, cx);
                cx.stop_propagation();
            }
        }))
        .on_a11y_action(AccessibleAction::Click, move |_, _, cx| {
            let toggle = toggle.clone();
            let _ = view.update(cx, |this, cx| toggle(this, cx));
        })
        .child(crate::theme::icon(icon).size(px(13.)))
        .child(label)
}

fn clear_button(cx: &mut Context<EventsView>) -> impl IntoElement {
    crate::controls::button("events-clear-filters")
        .h(px(32.))
        .label(t("events.filter.clear"))
        .on_click(cx.listener(|this, _, window, cx| this.clear_filters(window, cx)))
}

/// A dropdown button listing `choices`, with the chosen one checked.
fn choice_menu<T: PartialEq + Copy + 'static>(
    id: &'static str,
    label: String,
    accessible: String,
    choices: Vec<(T, String)>,
    selected: T,
    disabled: bool,
    on_select: impl Fn(T, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let button = crate::controls::button(id)
        .h(px(32.))
        .label(label.clone())
        .accessibility_label(format!("{accessible}: {label}"))
        .disabled(disabled)
        .dropdown_caret(true)
        .font_weight(FontWeight::NORMAL);
    with_choices(button, choices, selected, on_select)
}

/// The toolbar's category field, as `.events-category-select .select-trigger`:
/// the label at the left and the caret at the right edge of a full-width
/// surface field.
#[allow(clippy::too_many_arguments)]
fn category_select<T: PartialEq + Copy + 'static>(
    id: &'static str,
    label: String,
    accessible: String,
    choices: Vec<(T, String)>,
    selected: T,
    on_select: impl Fn(T, &mut Window, &mut App) + 'static,
    colors: &crate::theme::Tokens,
) -> impl IntoElement {
    let button = crate::controls::button(id)
        .ghost()
        .w_full()
        .h(px(32.))
        .px(px(10.))
        .bg(colors.surface)
        .border_1()
        .border_color(colors.border)
        .rounded(colors.radius("md"))
        .accessibility_label(format!("{accessible}: {label}"))
        .child(
            div()
                .w_full()
                .flex()
                .items_center()
                .justify_between()
                .gap(colors.space(2))
                .min_w_0()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_size(px(13.))
                        .text_color(colors.text)
                        .child(label),
                )
                .child(
                    crate::theme::icon("chevronDown")
                        .size(px(13.))
                        .flex_none()
                        .text_color(colors.muted),
                ),
        );
    with_choices(button, choices, selected, on_select)
}

/// Opens `choices` from `button`, with the chosen one checked.
fn with_choices<T: PartialEq + Copy + 'static>(
    button: Button,
    choices: Vec<(T, String)>,
    selected: T,
    on_select: impl Fn(T, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let on_select = Rc::new(on_select);
    button.accessible_menu(move |menu, _, _| {
        choices.iter().fold(menu, |menu, (choice, text)| {
            let select = on_select.clone();
            let choice = *choice;
            menu.item(
                PopupMenuItem::new(text.clone())
                    .checked(choice == selected)
                    .on_click(move |_, window, cx| select(choice, window, cx)),
            )
        })
    })
}

/// Today as a local day count, for "is this square today".
fn today(now: i64) -> i64 {
    calendar::local_day(now)
}
