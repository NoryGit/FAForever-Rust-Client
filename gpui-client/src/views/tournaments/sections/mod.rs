#[path = "../bracket/mod.rs"]
mod bracket;
mod chat;
mod maps;
pub(in crate::views::tournaments) mod matches;
mod news;
mod overview;
mod players;
mod proposal;
mod rewards;
mod teams;

use std::time::Duration;

use faf_domain::state::tourney::{Tourney, TourneyRead, TourneyState, TourneyWrite};
use gpui_kit::component::button::Button;
use gpui_kit::component::Disableable;
use gpui_kit::prelude::*;
use gpui_kit::*;

use crate::core::Core;
use crate::i18n::t;
use crate::theme::Tokens;

use super::super::{presentation as present, shared, SitePage};
use super::{Section, TournamentsView};
use shared::display::TourneyDisplay;

pub(super) use bracket::shows_draft;
pub(super) use maps::lookup as map_lookup;

pub(in crate::views::tournaments) struct DetailUi {
    owner: WeakEntity<TournamentsView>,
    chat: Entity<chat::Room>,
    pinned: Entity<chat::Room>,
    pin_closed: bool,
    show_all_vetoes: bool,
    free_agent_sort: teams::FreeAgentSort,
    bracket: bracket::Ui,
    pub(in crate::views::tournaments) manage: super::super::manage::Group,
    pub(in crate::views::tournaments) manage_notes: bool,
    pub(in crate::views::tournaments) manage_lists: super::super::manage::Lists,
    pub(super) audit_list: ListState,
    _poll: Task<()>,
    _settings: Subscription,
}

impl DetailUi {
    pub(super) fn new(
        core: Entity<Core>,
        owner: WeakEntity<TournamentsView>,
        id: String,
        cx: &mut Context<Self>,
    ) -> Self {
        let bracket = bracket::Ui::new(core.clone(), owner.clone(), id.clone(), cx);
        let settings_owner = owner.clone();
        let event_id = id.clone();
        let settings = cx.subscribe(
            &core,
            move |this, core, event: &crate::core::StateChanged, cx| {
                if event.touches(crate::core::Slice::Tourney) {
                    let pinned = core.read(cx).read(|state| {
                        let tourney = &state.tourney;
                        if tourney.selected_id.as_deref() != Some(event_id.as_str()) {
                            return None;
                        }
                        let room = tourney
                            .pinned_room_id
                            .as_ref()
                            .and_then(|id| tourney.chat_rooms.iter().find(|room| room.id == *id));
                        room.map(|room| room.done)
                    });
                    match pinned {
                        Some(true) if !this.pin_closed => {
                            this.pin_closed = true;
                            core.read(cx).dispatch(TourneyRead::PinRoom {
                                tournament_id: event_id.clone(),
                                room_id: None,
                            });
                            App::notify(cx, this.owner.entity_id());
                        }
                        Some(false) if this.pin_closed => {
                            this.pin_closed = false;
                            App::notify(cx, this.owner.entity_id());
                        }
                        _ => {}
                    }
                }
                if event.touches(crate::core::Slice::Settings)
                    && settings_owner
                        .upgrade()
                        .is_some_and(|owner| owner.read(cx).frame.section == Section::Teams)
                {
                    App::notify(cx, settings_owner.entity_id());
                }
            },
        );
        let chat = cx.new(|_| chat::Room::new(core.clone(), owner.clone(), id.clone(), false));
        let pinned = cx.new(|_| chat::Room::new(core.clone(), owner.clone(), id.clone(), true));
        let polling_owner = owner.clone();
        let poll = cx.spawn(async move |_, cx| loop {
            cx.background_executor().timer(Duration::from_secs(5)).await;
            let reads: Vec<_> = cx.update(|cx| {
                let Some(owner) = polling_owner.upgrade() else {
                    return Vec::new();
                };
                let owner = owner.read(cx);
                if !owner.showing(cx)
                    || owner.page != SitePage::Events
                    || (owner.stacked == Some(true) && owner.list_visible)
                    || owner.frame.selected.as_deref() != Some(id.as_str())
                {
                    return Vec::new();
                }
                let is_chat = owner.frame.section == Section::Chat;
                let reads = core.read(cx).read(|state| {
                    if chat::paused(state) {
                        return Vec::new();
                    }
                    let state = &state.tourney;
                    if state.open_event().is_none_or(|event| event.id != id) {
                        return Vec::new();
                    }
                    let mut reads = Vec::new();
                    if is_chat {
                        if let Some(room_id) = &state.open_room_id {
                            reads.push(TourneyRead::RefreshChat {
                                tournament_id: id.clone(),
                                room_id: room_id.clone(),
                            });
                        }
                    }
                    if let Some(room_id) = &state.pinned_room_id {
                        if !is_chat || Some(room_id) != state.open_room_id.as_ref() {
                            reads.push(TourneyRead::RefreshChat {
                                tournament_id: id.clone(),
                                room_id: room_id.clone(),
                            });
                        }
                    }
                    reads
                });
                reads
                    .into_iter()
                    .map(|read| core.read(cx).dispatch_and_wait(read))
                    .collect()
            });
            for read in reads {
                let _ = read.await;
            }
        });
        Self {
            owner,
            chat,
            pinned,
            pin_closed: false,
            show_all_vetoes: false,
            free_agent_sort: teams::FreeAgentSort::default(),
            bracket,
            manage: super::super::manage::Group::default(),
            manage_notes: false,
            manage_lists: super::super::manage::Lists::default(),
            audit_list: ListState::new(0, ListAlignment::Top, px(150.)),
            _poll: poll,
            _settings: settings,
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct DetailContext<'a> {
    pub(super) core: &'a Entity<Core>,
    pub(super) display: &'a TourneyDisplay,
    pub(super) ui: &'a Entity<DetailUi>,
    pub(super) narrow: bool,
    pub(super) narrow_rules: bool,
    pub(super) colors: &'a Tokens,
}

pub(super) fn render(
    section: Section,
    id: &str,
    d: &DetailContext<'_>,
    cx: &Context<TournamentsView>,
) -> Option<Div> {
    d.core.read(cx).read(|state| {
        let s = &state.tourney;
        let event = s.open_event().filter(|e| e.id == id)?;
        let organiser = event.viewer.organiser && !d.display.player_view;
        let body = match section {
            Section::Overview => overview::render(event, s, d, cx),
            Section::News => news::render(event, s, d, organiser),
            Section::Players => players::render(event, s, d, organiser, cx),
            Section::Teams if bracket::shows_draft(event, organiser) => {
                bracket::draft(event, state, d, organiser, cx)
            }
            Section::Teams => teams::render(event, s, d, organiser, cx),
            Section::Bracket => bracket::render(event, s, d, organiser, cx),
            Section::Standings => bracket::standings(event, s, d),
            Section::Matches => matches::render(event, d),
            Section::Vetoes => matches::vetoes(event, d, organiser, cx),
            Section::Maps => maps::render(event, state, d, organiser, cx),
            Section::Stats => overview::stats(event, d.colors),
            Section::Chat => div().min_w_0().child(d.ui.read(cx).chat.clone()),
            Section::Log if organiser => audit_log(event, d, cx),
            Section::Manage if organiser => {
                super::super::manage::render(event, s, d.core, d.ui, cx)
            }
            _ => return None,
        };
        Some(
            div()
                .flex()
                .flex_col()
                .min_w_0()
                .gap(d.colors.space(3))
                .children(players::notices(event, s, d))
                .children(proposal::render(event, s, d, organiser))
                .child(body),
        )
    })
}

pub(super) fn pin_notice(d: &DetailContext<'_>, cx: &App) -> Option<Div> {
    d.ui.read(cx).pin_closed.then(|| {
        let ui = d.ui.clone();
        actions(d.colors)
            .child(muted(t("tournaments.chat.pinClosedDone"), d.colors))
            .child(
                button("close-pin-notice", t("common.close")).on_click(move |_, _, cx| {
                    ui.update(cx, |ui, cx| {
                        ui.pin_closed = false;
                        App::notify(cx, ui.owner.entity_id());
                    });
                }),
            )
    })
}

pub(super) fn pinned(id: &str, d: &DetailContext<'_>, cx: &App) -> Option<Div> {
    let show = d.core.read(cx).read(|state| {
        state.tourney.selected_id.as_deref() == Some(id) && state.tourney.pinned_room_id.is_some()
    });
    show.then(|| {
        panel(d.colors)
            .when(!d.narrow, |p| p.w(px(304.)).flex_none())
            .child(d.ui.read(cx).pinned.clone())
    })
}

fn panel(colors: &Tokens) -> Div {
    div()
        .flex()
        .flex_col()
        .min_w_0()
        .gap(colors.space(2))
        .p(colors.space(3))
        .bg(colors.surface)
        .border_1()
        .border_color(colors.border)
        .rounded(colors.radius("md"))
}

fn page_panel(colors: &Tokens) -> Div {
    panel(colors)
        .gap(colors.space(3))
        .px(px(20.))
        .pt(px(18.))
        .pb(px(20.))
        .bg(colors.surface_raised)
        .rounded(colors.radius("lg"))
}

fn panel_label(id: impl Into<ElementId>, label: String, colors: &Tokens) -> Stateful<Div> {
    heading(id, label.to_uppercase())
        .aria_label(label)
        .text_size(px(11.))
        .font_weight(FontWeight(650.))
        .text_color(colors.subtle)
}

fn heading(id: impl Into<ElementId>, label: String) -> Stateful<Div> {
    div()
        .id(id)
        .role(Role::Heading)
        .aria_level(3)
        .aria_label(label.clone())
        .font_weight(FontWeight::SEMIBOLD)
        .child(label)
}

fn muted(message: impl Into<SharedString>, colors: &Tokens) -> Div {
    div().text_color(colors.muted).child(message.into())
}

fn stack(colors: &Tokens) -> Div {
    div().flex().flex_col().gap(colors.space(3)).min_w_0()
}

fn actions(colors: &Tokens) -> Div {
    div().flex().flex_wrap().gap(colors.space(2)).items_center()
}

fn button(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Button {
    crate::controls::button(id).label(label).h(px(32.))
}

fn write(
    id: impl Into<ElementId>,
    key: &str,
    command: TourneyWrite,
    busy: bool,
    core: &Entity<Core>,
) -> Button {
    let core = core.clone();
    button(id, t(key)).disabled(busy).on_click(move |_, _, cx| {
        core.read(cx).dispatch(command.clone());
    })
}

fn confirm(
    id: impl Into<ElementId>,
    key: &str,
    question: String,
    command: TourneyWrite,
    busy: bool,
    core: &Entity<Core>,
) -> Button {
    let core = core.clone();
    button(id, t(key))
        .disabled(busy)
        .on_click(move |_, window, cx| {
            let core = core.clone();
            let command = command.clone();
            shared::ask_confirm(question.clone(), false, window, cx, move |_, cx| {
                core.read(cx).dispatch(command.clone());
            });
        })
}

fn jump(id: &'static str, key: &str, section: Section, cx: &Context<TournamentsView>) -> Button {
    button(id, t(key)).on_click(cx.listener(move |this, _, _, cx| this.open_section(section, cx)))
}

fn name_of(event: &Tourney, team_id: Option<&str>) -> String {
    team_id.map_or_else(
        || t("tournaments.bracket.tbd"),
        |id| present::team_name(event, id),
    )
}

fn audit_log(event: &Tourney, d: &DetailContext<'_>, cx: &App) -> Div {
    let colors = d.colors;
    let rows = event.audit_log.clone();
    let len = rows.len();
    panel(colors)
        .child(heading("tourney-log-heading", t("tournaments.section.log")))
        .when(len == 0, |p| {
            p.child(muted(t("tournaments.log.none"), colors))
        })
        .when(len > 0, |p| {
            let state = d.ui.read(cx).audit_list.clone();
            // Kept across frames so the scroll position holds; a new entry
            // starts it afresh, since the rows' measured heights move with it.
            if state.item_count() != len {
                state.reset(len);
            }
            let colors = colors.clone();
            p.child(
                list(state, move |i, _, _| {
                    let row = &rows[i];
                    div()
                        .id(("tourney-audit-record", i))
                        .role(Role::ListItem)
                        .flex()
                        .gap(colors.space(2))
                        .border_b_1()
                        .border_color(colors.border)
                        .py(colors.space(2))
                        .child(
                            muted(
                                row.at.map_or_else(
                                    || t("tournaments.log.whenUnknown"),
                                    |at| present::date(Some(at), true),
                                ),
                                &colors,
                            )
                            .flex_none(),
                        )
                        .child(
                            div()
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(row.by.clone())
                                .flex_none(),
                        )
                        .child(div().min_w_0().child(row.text.clone()))
                        .into_any_element()
                })
                .h(px((len as f32 * 44.).clamp(80., 540.))),
            )
        })
}

fn ready_write(state: &TourneyState) -> bool {
    state.pending.is_none()
}
