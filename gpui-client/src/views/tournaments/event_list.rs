use std::cmp::Reverse;
use std::collections::BTreeMap;

use faf_domain::state::tourney::{
    BracketKind, Competition, Prize, ProposalState, RatingGate, SeriesColour, Tourney,
    TourneyCategory, TourneyStatus,
};
use faf_domain::state::SettingsCommand;
use gpui_kit::prelude::*;
use gpui_kit::*;

use crate::core::Core;
use crate::i18n::{t, t_args, t_count};
use crate::theme::{icon, tokens, Tokens};

use super::{chrome::count_chip, presentation as present, TournamentsView};

const ARCHIVE_PAGE: usize = 50;
const FOLDED_KEY: &str = "tournaments.foldedGroups";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Group {
    Proposals,
    MyDrafts,
    Drafts,
    Ongoing,
    Upcoming,
    Past,
}

impl Group {
    const ALL: [Self; 6] = [
        Self::Proposals,
        Self::MyDrafts,
        Self::Drafts,
        Self::Ongoing,
        Self::Upcoming,
        Self::Past,
    ];

    fn title(self) -> &'static str {
        match self {
            Self::Proposals => "tournaments.proposal.listTitle",
            Self::MyDrafts => "tournaments.list.drafts",
            Self::Drafts => "tournaments.list.otherDrafts",
            Self::Ongoing => "tournaments.list.ongoing",
            Self::Upcoming => "tournaments.list.upcoming",
            Self::Past => "tournaments.list.past",
        }
    }

    fn of(event: &Tourney) -> Self {
        if !event.published {
            let proposal = event.proposal.as_ref();
            if proposal.is_some_and(|p| p.state == Some(ProposalState::Proposed) && p.can_decide) {
                Self::Proposals
            } else if event.can_manage || proposal.is_some_and(|p| p.mine) {
                Self::MyDrafts
            } else {
                Self::Drafts
            }
        } else if event.abandoned || event.status == TourneyStatus::Finished {
            Self::Past
        } else if event.status == TourneyStatus::Signup {
            Self::Upcoming
        } else {
            Self::Ongoing
        }
    }
}

#[derive(Clone, PartialEq, Eq)]
struct ProposalChip {
    key: &'static str,
    deadline: Option<u32>,
    director: String,
}

impl ProposalChip {
    fn of(event: &Tourney) -> Option<Self> {
        let proposal = event.proposal.as_ref().filter(|_| !event.published)?;
        let key = match proposal.state? {
            ProposalState::Proposed => "tournaments.proposal.chipProposed",
            ProposalState::Taken => "tournaments.proposal.chipTaken",
            ProposalState::Draft => match proposal.last.as_ref().map(|step| step.act.as_str()) {
                Some("declined") => "tournaments.proposal.chipDeclined",
                Some("timeout") => "tournaments.proposal.chipCameBack",
                Some("released") => "tournaments.proposal.chipGivenBack",
                _ => "tournaments.proposal.chip",
            },
        };
        Some(Self {
            key,
            deadline: proposal.until,
            director: proposal.taken_by_name.clone(),
        })
    }

    fn text(&self, now: u32) -> String {
        let left = self.deadline.map_or_else(String::new, |deadline| {
            let days = deadline.saturating_sub(now).div_ceil(86_400);
            if days == 0 {
                t("tournaments.proposal.lessThanADay")
            } else {
                t_count("tournaments.proposal.daysLeft", i64::from(days))
            }
        });
        t_args(self.key, &[("left", &left), ("name", &self.director)])
    }
}

/// The list service supplies counts and summary metadata. Keep only the card's facts.
#[derive(Clone, PartialEq, Eq)]
struct EventRow {
    id: String,
    name: String,
    group: Group,
    category: TourneyCategory,
    series: SeriesColour,
    competition: Competition,
    bracket: BracketKind,
    team_size: i32,
    draft: Option<&'static str>,
    proposal: Option<ProposalChip>,
    event_date: Option<u32>,
    days: Vec<String>,
    imported: bool,
    player_count: i32,
    min_teams: i32,
    max_teams: i32,
    rating: RatingGate,
    prize: Option<Prize>,
    abandoned: bool,
    status: TourneyStatus,
    signup_opens: Option<u32>,
    signup_closes: Option<u32>,
    created: Option<u32>,
}

impl From<&Tourney> for EventRow {
    fn from(event: &Tourney) -> Self {
        Self {
            id: event.id.clone(),
            name: event.name.clone(),
            group: Group::of(event),
            category: event.category,
            series: event.series_colour,
            competition: event.competition,
            bracket: event.bracket_kind,
            team_size: event.team_size,
            draft: (!event.published).then_some(if event.can_manage {
                "tournaments.list.draftBadge"
            } else {
                "tournaments.list.viewOnly"
            }),
            proposal: ProposalChip::of(event),
            event_date: event.event_date,
            days: present::event_days(&event.event_days)
                .into_iter()
                .map(str::to_owned)
                .collect(),
            imported: event.imported,
            player_count: event.player_count,
            min_teams: event.min_teams,
            max_teams: event.max_teams,
            rating: event.rating.clone(),
            prize: event.prize,
            abandoned: event.abandoned,
            status: event.status,
            signup_opens: event.signup_opens_at,
            signup_closes: event.signup_closes_at,
            created: event.created_at,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Row {
    Group(Group, usize),
    Note(Group, &'static str),
    Year(Option<u32>, usize),
    Event(usize),
    More(Option<u32>, usize, usize),
}

pub(super) struct EventList {
    state: ListState,
    events: Vec<EventRow>,
    rows: Vec<Row>,
    show_past: bool,
    hide_my_drafts: bool,
    hide_drafts: bool,
    selected_was_past: bool,
    shown: BTreeMap<Option<u32>, usize>,
}

impl EventList {
    pub(super) fn new(core: &Core) -> Self {
        let [hide_my_drafts, hide_drafts] = core.read(|state| {
            state
                .settings
                .browsing
                .remembered_filters
                .get(FOLDED_KEY)
                .and_then(|value| serde_json::from_str(value).ok())
                .unwrap_or_default()
        });
        Self {
            state: ListState::new(0, ListAlignment::Top, px(192.)),
            events: Vec::new(),
            rows: Vec::new(),
            show_past: false,
            hide_my_drafts,
            hide_drafts,
            selected_was_past: false,
            shown: BTreeMap::new(),
        }
    }

    pub(super) fn has_events(&self) -> bool {
        !self.events.is_empty()
    }

    pub(super) fn refresh(&mut self, core: &Core) -> Option<String> {
        let (next, selection) = core.read(|state| {
            let events = state
                .tourney
                .events
                .iter()
                .map(EventRow::from)
                .collect::<Vec<_>>();
            (events, state.tourney.selected_id.clone())
        });
        let selected_is_past = selection.as_ref().is_some_and(|id| {
            next.iter()
                .any(|event| &event.id == id && event.group == Group::Past)
        });
        let reveal_past = selected_is_past && !self.selected_was_past && !self.show_past;
        self.selected_was_past = selected_is_past;
        if reveal_past {
            self.show_past = true;
        }
        if self.events != next {
            let previous = std::mem::replace(&mut self.events, next);
            self.rebuild(Some(&previous));
        } else if reveal_past {
            self.rebuild(None);
        }
        selection
    }

    fn expanded(&self, group: Group) -> Option<bool> {
        match group {
            Group::MyDrafts => Some(!self.hide_my_drafts),
            Group::Drafts => Some(!self.hide_drafts),
            Group::Past => Some(self.show_past),
            _ => None,
        }
    }

    fn toggle(&mut self, group: Group, core: &Core) {
        match group {
            Group::MyDrafts => self.hide_my_drafts = !self.hide_my_drafts,
            Group::Drafts => self.hide_drafts = !self.hide_drafts,
            Group::Past => self.show_past = !self.show_past,
            _ => return,
        }
        if group != Group::Past {
            core.dispatch(SettingsCommand::remember_filter(
                FOLDED_KEY,
                serde_json::json!([self.hide_my_drafts, self.hide_drafts]).to_string(),
            ));
        }
        self.rebuild(None);
    }

    fn rebuild(&mut self, old_events: Option<&[EventRow]>) {
        let mut next = Vec::new();
        for group in Group::ALL {
            let mut indices: Vec<_> = self
                .events
                .iter()
                .enumerate()
                .filter_map(|(i, event)| (event.group == group).then_some(i))
                .collect();
            if indices.is_empty() {
                continue;
            }
            next.push(Row::Group(group, indices.len()));
            if !self.expanded(group).unwrap_or(true) {
                continue;
            }
            if group == Group::Past {
                let mut years = BTreeMap::<_, Vec<_>>::new();
                indices.sort_by_key(|&i| Reverse(self.events[i].event_date));
                for i in indices {
                    let year = self.events[i]
                        .event_date
                        .map(|date| present::calendar_day(date).0);
                    years.entry(year).or_default().push(i);
                }
                for (year, events) in years.into_iter().rev() {
                    let total = events.len();
                    let shown = self.shown.get(&year).copied().unwrap_or(ARCHIVE_PAGE);
                    next.push(Row::Year(year, total));
                    next.extend(events.into_iter().take(shown).map(Row::Event));
                    if total > shown {
                        next.push(Row::More(year, (total - shown).min(ARCHIVE_PAGE), total));
                    }
                }
            } else {
                if group == Group::Proposals {
                    indices.sort_by_key(|&i| {
                        self.events[i].proposal.as_ref().and_then(|p| p.deadline)
                    });
                    next.push(Row::Note(group, "tournaments.proposal.listNote"));
                } else if group == Group::Drafts {
                    next.push(Row::Note(group, "tournaments.list.otherDraftsNote"));
                }
                next.extend(indices.into_iter().map(Row::Event));
            }
        }

        let old_events = old_events.unwrap_or(&self.events);
        let same = |(old, new): (&Row, &Row)| match (old, new) {
            (Row::Event(old), Row::Event(new)) => old_events[*old] == self.events[*new],
            _ => old == new,
        };
        let prefix = self
            .rows
            .iter()
            .zip(&next)
            .take_while(|(old, new)| same((old, new)))
            .count();
        let suffix = self.rows[prefix..]
            .iter()
            .rev()
            .zip(next[prefix..].iter().rev())
            .take_while(|(old, new)| same((old, new)))
            .count();
        if prefix != self.rows.len() || prefix != next.len() {
            self.state.splice(
                prefix..self.rows.len() - suffix,
                next.len() - prefix - suffix,
            );
        }
        self.rows = next;
    }

    pub(super) fn remeasure(&self) {
        self.state.remeasure();
    }

    pub(super) fn render(&self, cx: &mut Context<TournamentsView>) -> List {
        list(
            self.state.clone(),
            cx.processor(TournamentsView::event_list_row),
        )
        .flex_1()
        .w_full()
        .min_h_0()
    }

    pub(super) fn row(
        &self,
        index: usize,
        selected: Option<&str>,
        now: u32,
        cx: &mut Context<TournamentsView>,
    ) -> AnyElement {
        let colors = tokens(cx).clone();
        let Some(row) = self.rows.get(index) else {
            return div().into_any_element();
        };
        let element = match *row {
            Row::Group(group, count) => {
                let caption = heading(t(group.title()), count, &colors);
                match self.expanded(group) {
                    Some(expanded) => {
                        self.group_disclosure(group, expanded, index, caption, &colors, cx)
                    }
                    None => caption.into_any_element(),
                }
            }
            Row::Note(_, key) => div()
                .px(colors.space(2))
                .py(colors.space(1))
                .text_size(px(12.))
                .text_color(colors.muted)
                .child(t(key))
                .into_any_element(),
            Row::Year(year, count) => heading(
                year.map_or_else(|| t("tournaments.list.noYear"), |year| year.to_string()),
                count,
                &colors,
            )
            .into_any_element(),
            Row::Event(event) => self.events[event]
                .render(selected, now, &colors, cx)
                .into_any_element(),
            Row::More(year, count, total) => {
                crate::controls::button(("tourney-archive-more", index))
                    .h(px(32.))
                    .label(t_args(
                        "tournaments.list.showMore",
                        &[("count", &count.to_string()), ("total", &total.to_string())],
                    ))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        *this.events.shown.entry(year).or_insert(ARCHIVE_PAGE) += ARCHIVE_PAGE;
                        this.events.rebuild(None);
                        cx.notify();
                    }))
                    .into_any_element()
            }
        };
        div()
            .w_full()
            .pt(match row {
                Row::Group(..) if index > 0 => px(6.),
                Row::Year(..) if index > 0 && !matches!(self.rows[index - 1], Row::Group(..)) => {
                    px(10.)
                }
                _ => px(0.),
            })
            .pb(if matches!(row, Row::Event(_)) {
                px(6.)
            } else {
                colors.space(2)
            })
            .pr(px(10.))
            .child(element)
            .into_any_element()
    }

    fn group_disclosure(
        &self,
        group: Group,
        expanded: bool,
        index: usize,
        caption: Div,
        colors: &Tokens,
        cx: &mut Context<TournamentsView>,
    ) -> AnyElement {
        let weak = cx.weak_entity();
        let action = if expanded {
            AccessibleAction::Collapse
        } else {
            AccessibleAction::Expand
        };
        let foreground = colors.text;
        div()
            .id(("tourney-group", index))
            .role(Role::Button)
            .aria_label(t(group.title()))
            .aria_expanded(expanded)
            .focusable()
            .tab_stop(true)
            .flex()
            .items_center()
            .w_full()
            .gap(colors.space(2))
            .text_color(colors.muted)
            .hover(move |style| style.text_color(foreground))
            .focus_visible(move |style| style.text_color(foreground).underline())
            .cursor_pointer()
            .child(
                icon(if expanded {
                    "chevronDown"
                } else {
                    "chevronRight"
                })
                .size(px(14.)),
            )
            .child(caption)
            .on_click(cx.listener(move |this, _, _, cx| toggle_group(this, group, cx)))
            .on_key_down(cx.listener(move |this, event: &KeyDownEvent, _, cx| {
                if !event.is_held
                    && !event.keystroke.modifiers.modified()
                    && matches!(event.keystroke.key.as_str(), "enter" | "space")
                {
                    toggle_group(this, group, cx);
                    cx.stop_propagation();
                }
            }))
            .on_a11y_action(action, move |_, _, cx| {
                let _ = weak.update(cx, |this, cx| {
                    if this.events.expanded(group) == Some(expanded) {
                        toggle_group(this, group, cx);
                    }
                });
            })
            .into_any_element()
    }
}

fn toggle_group(view: &mut TournamentsView, group: Group, cx: &mut Context<TournamentsView>) {
    view.events.toggle(group, view.core.read(cx));
    cx.notify();
}

fn heading(label: String, count: usize, colors: &Tokens) -> Div {
    div()
        .flex()
        .items_center()
        .gap(colors.space(2))
        .text_size(px(11.))
        .text_color(colors.muted)
        .font_weight(FontWeight(650.))
        .child(label.to_uppercase())
        .child(count_chip(count.to_string(), false, colors))
}

fn row_tag(label: String, official: bool, colors: &Tokens) -> Div {
    div()
        .px(px(9.))
        .py(px(2.))
        .rounded(colors.radius("pill"))
        .border_1()
        .border_color(if official {
            colors.ok.opacity(0.4)
        } else {
            colors.border_strong
        })
        .when(official, |tag| tag.bg(colors.ok.opacity(0.14)))
        .text_color(if official {
            colors.color("ok-text")
        } else {
            colors.muted
        })
        .text_size(px(11.))
        .line_height(px(15.))
        .font_weight(FontWeight(650.))
        .child(label.to_uppercase())
}

impl EventRow {
    fn render(
        &self,
        selected: Option<&str>,
        now: u32,
        colors: &Tokens,
        cx: &mut Context<TournamentsView>,
    ) -> impl IntoElement {
        let upcoming_signup = self.status == TourneyStatus::Signup
            && !self.abandoned
            && self.signup_opens.is_some_and(|moment| moment > now);
        let closes = (self.status == TourneyStatus::Signup && !self.abandoned && !upcoming_signup)
            .then(|| present::countdown(self.signup_closes, now))
            .flatten();
        let starts = (!self.abandoned
            && matches!(
                self.status,
                TourneyStatus::Signup | TourneyStatus::Draft | TourneyStatus::Drafted
            ))
        .then(|| present::countdown(self.event_date, now))
        .flatten();
        let (status_key, tone) =
            present::status(self.status, self.abandoned, upcoming_signup, colors);
        let status = if closes.is_some() {
            t(status_key)
        } else if let Some(time) = self
            .signup_opens
            .filter(|_| upcoming_signup)
            .and_then(|opens| present::countdown(Some(opens), now))
        {
            t_args("tournaments.list.signupsIn", &[("time", &time)])
        } else if let Some(time) = starts {
            t_args("tournaments.list.startsIn", &[("time", &time)])
        } else {
            t(status_key)
        };
        let title = if self.name.is_empty() {
            t("tournaments.untitled")
        } else {
            self.name.clone()
        };
        let dates = present::join_facts([
            present::date(self.event_date, false),
            if self.days.is_empty() {
                String::new()
            } else {
                t_count("tournaments.list.dayCount", self.days.len() as i64)
            },
        ]);
        let limits = present::join_facts([
            if self.imported {
                String::new()
            } else {
                t_count("tournaments.list.signedUp", i64::from(self.player_count))
            },
            present::field_limits(
                self.competition == Competition::FreeForAll || self.team_size == 1,
                self.min_teams,
                self.max_teams,
            ),
        ]);
        let rating = present::rating_line(&self.rating);
        let progress = self
            .signup_opens
            .or(self.created)
            .zip(self.signup_closes)
            .and_then(|(from, until)| {
                let span = until.checked_sub(from)?;
                (span != 0).then(|| now.saturating_sub(from).min(span) as f32 / span as f32)
            });
        let selection = selected == Some(self.id.as_str());
        let hover = colors.surface_hover;
        let border = colors.border_strong;
        let accent = colors.accent;
        let edge = present::series_tone(self.series, colors.warn, colors);
        let id = self.id.clone();
        let key_id = id.clone();
        let accessible_id = id.clone();
        let weak = cx.weak_entity();
        div()
            .id(SharedString::from(format!("tourney-event-{}", self.id)))
            .role(Role::Button)
            .aria_label(title.clone())
            .aria_selected(selection)
            .focusable()
            .tab_stop(true)
            .w_full()
            .relative()
            .overflow_hidden()
            .rounded(colors.radius("lg"))
            .border_1()
            .border_color(if selection { border } else { colors.border })
            .bg(if selection {
                colors.surface_raised
            } else {
                colors.surface
            })
            .hover(move |style| style.bg(hover).border_color(border))
            .focus_visible(move |style| style.border_color(accent))
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, window, cx| {
                this.select_event(id.clone(), None, window, cx)
            }))
            .on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                if !event.is_held
                    && !event.keystroke.modifiers.modified()
                    && matches!(event.keystroke.key.as_str(), "enter" | "space")
                {
                    this.select_event(key_id.clone(), None, window, cx);
                    cx.stop_propagation();
                }
            }))
            .on_a11y_action(AccessibleAction::Click, move |_, window, cx| {
                let _ = weak.update(cx, |this, cx| {
                    this.select_event(accessible_id.clone(), None, window, cx)
                });
            })
            .when(selection, |card| {
                // The series colour on the left edge (`.tournament-row::before`).
                // The browser clips that 3 px bar to the card's rounded
                // corners; GPUI clips to the rectangle only, and a strip ran
                // straight past them. A left border on a layer with the
                // card's inner radius bends and tapers into the corners the
                // same way.
                card.child(
                    div()
                        .absolute()
                        .left_0()
                        .top_0()
                        .bottom_0()
                        .right_0()
                        .rounded(colors.radius("lg") - px(1.))
                        .border_l(px(3.))
                        .border_color(edge),
                )
            })
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(colors.space(2))
                    .px(colors.space(4))
                    .pt(px(14.))
                    .pb(colors.space(3))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap(px(6.))
                            .child(row_tag(
                                t(present::category_key(self.category)),
                                self.category == TourneyCategory::Official,
                                colors,
                            ))
                            .child(row_tag(
                                present::kind(self.competition, self.team_size, self.bracket),
                                false,
                                colors,
                            ))
                            .children(self.draft.map(|key| {
                                let hint = t(if key == "tournaments.list.draftBadge" {
                                    "tournaments.list.draftTitle"
                                } else {
                                    "tournaments.list.viewOnlyTitle"
                                });
                                row_tag(t(key), false, colors)
                                    .id(SharedString::from(format!(
                                        "tourney-row-draft-{}",
                                        self.id
                                    )))
                                    .tooltip(move |window, cx| {
                                        gpui_kit::component::tooltip::Tooltip::new(hint.clone())
                                            .build(window, cx)
                                    })
                            }))
                            .children(
                                self.proposal.as_ref().map(|chip| {
                                    present::badge(chip.text(now), colors.warn, colors)
                                }),
                            ),
                    )
                    .child(
                        div()
                            .text_color(colors.text)
                            .text_size(px(16.))
                            .line_height(px(20.))
                            .font_weight(FontWeight::BOLD)
                            .child(title),
                    )
                    .child(
                        div()
                            .flex()
                            .gap(colors.space(3))
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .min_w_0()
                                    .flex_1()
                                    .gap(px(3.))
                                    .text_size(px(12.))
                                    .line_height(px(17.))
                                    .text_color(colors.muted)
                                    .child(dates)
                                    .when(!limits.is_empty(), |node| {
                                        node.child(div().text_color(colors.subtle).child(limits))
                                    })
                                    .when(!rating.is_empty(), |node| {
                                        node.child(div().text_color(colors.subtle).child(rating))
                                    }),
                            )
                            .children(self.prize.map(|prize| {
                                div()
                                    .flex_none()
                                    .flex()
                                    .items_center()
                                    .pl(colors.space(3))
                                    .border_l_1()
                                    .border_color(colors.border)
                                    .text_size(px(17.))
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(colors.color("warn-text"))
                                    .child(present::prize_text(prize))
                            })),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .justify_between()
                            .gap(px(6.))
                            .pt(px(10.))
                            .border_t_1()
                            .border_color(colors.border)
                            .child(present::status_dot(
                                status,
                                tone,
                                self.status == TourneyStatus::Running && !self.abandoned,
                                colors,
                            ))
                            .children(closes.as_ref().map(|time| {
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(5.))
                                    .text_size(px(12.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(colors.color("warn-text"))
                                    .child(t_args("tournaments.list.closesIn", &[("time", time)]))
                                    .children(progress.map(|progress| {
                                        div()
                                            .h(px(3.))
                                            .w_full()
                                            .rounded_full()
                                            .bg(colors.border)
                                            .child(
                                                div()
                                                    .h_full()
                                                    .w(relative(progress))
                                                    .rounded_full()
                                                    .bg(colors.warn),
                                            )
                                    }))
                            })),
                    ),
            )
    }
}
