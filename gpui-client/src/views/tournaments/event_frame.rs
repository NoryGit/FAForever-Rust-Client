use std::cell::OnceCell;
use std::rc::Rc;

use faf_domain::state::tourney::{
    BracketKind, BracketSide, Competition, Formation, MatchStatus, PendingItem, ProposalState,
    SeriesColour, Stream, Tourney, TourneyAdmin, TourneyCategory, TourneyLoadStatus, TourneyRead,
    TourneyState, TourneyStatus, TourneyWrite,
};
use gpui_kit::component::button::ButtonVariants;
use gpui_kit::component::{Disableable, IconName};
use gpui_kit::prelude::*;
use gpui_kit::*;

use crate::core::Core;
use crate::i18n::{t, t_args, t_count};
use crate::theme::{tokens, Tokens};

use super::chrome::{count_chip, error_notice, failure_text, section_tab};
use super::shared::display::TourneyDisplay;
use super::{banner, presentation as present, shared, state_line, TournamentsView};

#[path = "sections/mod.rs"]
pub(super) mod sections;
mod turn;

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(super) enum Section {
    #[default]
    Overview,
    News,
    Players,
    Teams,
    Bracket,
    Matches,
    Stats,
    Vetoes,
    Maps,
    Standings,
    Chat,
    Manage,
    Log,
}

impl Section {
    const ALL: [Self; 13] = [
        Self::Overview,
        Self::News,
        Self::Players,
        Self::Teams,
        Self::Bracket,
        Self::Matches,
        Self::Stats,
        Self::Vetoes,
        Self::Maps,
        Self::Standings,
        Self::Chat,
        Self::Manage,
        Self::Log,
    ];

    fn label(self, rounds: bool) -> &'static str {
        match self {
            Self::Overview => "tournaments.section.overview",
            Self::News => "tournaments.section.news",
            Self::Players => "tournaments.section.players",
            Self::Teams => "tournaments.section.teams",
            Self::Bracket if rounds => "tournaments.section.rounds",
            Self::Bracket => "tournaments.section.bracket",
            Self::Matches => "tournaments.section.matches",
            Self::Stats => "tournaments.section.stats",
            Self::Vetoes => "tournaments.section.vetoes",
            Self::Maps => "tournaments.section.maps",
            Self::Standings => "tournaments.section.standings",
            Self::Chat => "tournaments.section.chat",
            Self::Manage => "tournaments.section.manage",
            Self::Log => "tournaments.section.log",
        }
    }

    pub(super) fn from_pending(item: &PendingItem) -> Self {
        if item.kind == "draft" {
            return Self::Teams;
        }
        match item.tab.as_str() {
            "draft" | "teams" => Self::Teams,
            "players" => Self::Players,
            "bracket" => Self::Bracket,
            "vetoes" => Self::Vetoes,
            _ => Self::Overview,
        }
    }
}

pub(super) struct EventFrame {
    selected: Option<String>,
    jump: Option<(String, Section)>,
    section: Section,
    scroll: ScrollHandle,
    share_copied: bool,
    detail_ui: OnceCell<Entity<sections::DetailUi>>,
    /// One focus per section tab, by `Section as usize`, so the arrow keys
    /// can move between the visible ones.
    section_focus: OnceCell<[FocusHandle; Section::ALL.len()]>,
}

#[derive(Clone, Copy)]
pub(super) struct FrameLayout {
    pub(super) stacked_catalogue: bool,
    pub(super) catalogue_width: Pixels,
    pub(super) narrow_detail: bool,
    pub(super) narrow_rules: bool,
    pub(super) narrow_hero: bool,
}

impl EventFrame {
    pub(super) fn shows_map_details(&self) -> bool {
        matches!(self.section, Section::Maps | Section::Bracket)
    }

    pub(super) fn new() -> Self {
        Self {
            selected: None,
            jump: None,
            section: Section::Overview,
            scroll: ScrollHandle::new(),
            share_copied: false,
            detail_ui: OnceCell::new(),
            section_focus: OnceCell::new(),
        }
    }

    pub(super) fn select(&mut self, id: &str, jump: Option<Section>) {
        self.jump = jump.map(|section| (id.to_owned(), section));
        if self.selected.as_deref() == Some(id) {
            self.sync(Some(id));
        }
    }

    pub(super) fn sync(&mut self, selected: Option<&str>) {
        if self.selected.as_deref() != selected {
            self.selected = selected.map(str::to_owned);
            self.section = Section::Overview;
            self.scroll = ScrollHandle::new();
            self.share_copied = false;
            self.detail_ui.take();
        }
        if let Some((_, section)) = self.jump.take_if(|(id, _)| Some(id.as_str()) == selected) {
            self.open_section(section);
        }
    }

    fn open_section(&mut self, section: Section) {
        if self.section != section {
            self.section = section;
            self.scroll = ScrollHandle::new();
        }
    }

    pub(super) fn render(
        &self,
        detail: FrameDetail,
        base: &str,
        layout: FrameLayout,
        core: &Entity<Core>,
        display: &TourneyDisplay,
        cx: &mut Context<TournamentsView>,
    ) -> impl IntoElement {
        let colors = tokens(cx).clone();
        let back = layout.stacked_catalogue.then(|| {
            crate::controls::button("tourney-back-to-list")
                .h(px(32.))
                .icon(IconName::ChevronLeft)
                .label(t("tournaments.site.events"))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.list_visible = true;
                    cx.notify();
                }))
        });
        let error = if let TourneyLoadStatus::Failed { reason, kind } = &detail.status {
            Some(
                error_notice("tourney-detail-error", failure_text(reason, *kind), &colors)
                    .when_some(self.selected.clone(), |node, tournament_id| {
                        node.child(
                            crate::controls::button("retry-tourney-detail")
                                .h(px(32.))
                                .label(t("common.retry"))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.dispatch(
                                        TourneyRead::Select {
                                            tournament_id: tournament_id.clone(),
                                        },
                                        cx,
                                    )
                                })),
                        )
                    }),
            )
        } else {
            None
        };

        let frame = detail.frame;
        let empty = (frame.is_none() && error.is_none()).then(|| {
            t(if matches!(detail.status, TourneyLoadStatus::Loading) {
                "tournaments.detailLoading"
            } else {
                "tournaments.select"
            })
        });
        let section = frame.as_ref().map_or(Section::Overview, |frame| {
            if frame
                .sections
                .iter()
                .any(|(section, _)| *section == self.section)
            {
                self.section
            } else {
                Section::Overview
            }
        });
        let has_frame = frame.is_some();
        let body = frame.map(|mut frame| {
            let ui = self.detail_ui.get_or_init(|| {
                let owner = cx.weak_entity();
                let id = frame.id.clone();
                let core = core.clone();
                cx.new(|cx| sections::DetailUi::new(core, owner, id, cx))
            });
            let context = sections::DetailContext {
                core,
                display,
                ui,
                narrow: layout.narrow_detail,
                narrow_rules: layout.narrow_rules,
                colors: &colors,
            };
            frame.section_focus = self
                .section_focus
                .get_or_init(|| std::array::from_fn(|_| cx.focus_handle()))
                .to_vec();
            frame.render(
                base,
                section,
                self.share_copied,
                layout.narrow_hero,
                &context,
                cx,
            )
        });
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .gap(colors.space(2))
            .children(back.map(|back| div().child(back)))
            .child(
                div()
                    .id("tourney-detail-scroll")
                    .track_scroll(&self.scroll)
                    .flex_1()
                    .min_h_0()
                    .min_w_0()
                    .rounded(colors.radius("md"))
                    .when(has_frame || empty.is_some(), |pane| {
                        pane.border_1()
                            .border_color(colors.border)
                            .bg(colors.surface)
                    })
                    .overflow_y_scroll()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(colors.space(3))
                            .children(error)
                            .children(empty.map(|label| state_line(label, &colors)))
                            .children(body),
                    ),
            )
    }
}

/// An event can be selected before its full document arrives. The Rust state
/// supplies the matching document, including when a retry leaves it cached.
pub(super) struct FrameDetail {
    pub(super) frame: Option<Frame>,
    pub(super) organiser: bool,
    status: TourneyLoadStatus,
}

impl FrameDetail {
    pub(super) fn read(state: &TourneyState, now: u32, display: &TourneyDisplay) -> Self {
        let event = state.open_event();
        Self {
            frame: event.map(|event| Frame::read(state, event, now, display)),
            organiser: event.is_some_and(|event| event.viewer.organiser),
            status: state.detail_status.clone(),
        }
    }
}

/// The shape banners are drawn at for the website.
const BANNER_ASPECT: f32 = 3.;

pub(super) struct Frame {
    /// The event frame's section tab focus, by `Section as usize`; set
    /// just before drawing.
    section_focus: Vec<FocusHandle>,
    id: String,
    name: String,
    banner: Option<String>,
    category: TourneyCategory,
    series_colour: SeriesColour,
    series: String,
    status: TourneyStatus,
    abandoned: bool,
    upcoming_signup: bool,
    /// When sign-ups open, for the status badge's hover while they have not.
    opens_hint: Option<String>,
    draft: bool,
    rounds: bool,
    facts: Vec<(&'static str, String)>,
    team_count: Option<String>,
    streams: Vec<Stream>,
    sections: Vec<(Section, Option<(String, bool)>)>,
    chat_ping: bool,
    entry: Vec<Entry>,
    logged_in: bool,
    busy: bool,
    publish: Option<Option<u32>>,
    proposal: Option<String>,
    turn: Option<turn::Turn>,
}

#[derive(Clone, Copy)]
enum Entry {
    SignUp,
    Withdraw,
    CheckIn(bool),
}

impl Frame {
    fn read(state: &TourneyState, event: &Tourney, now: u32, display: &TourneyDisplay) -> Self {
        let organiser = event.viewer.organiser && !display.player_view;
        let rounds = event.competition == Competition::FreeForAll
            || (event.bracket_kind == BracketKind::Swiss
                && !event
                    .playoffs
                    .as_ref()
                    .is_some_and(|playoffs| playoffs.made || playoffs.built));
        let draft =
            event.competition != Competition::FreeForAll && event.formation == Formation::Draft;
        let mut facts = vec![(
            if event.imported {
                "tournaments.overview.played"
            } else {
                "tournaments.overview.eventDate"
            },
            present::date(event.event_date, true),
        )];
        let days = present::event_days(&event.event_days);
        if days.len() > 1 {
            facts.push((
                "tournaments.overview.schedule",
                t_count("tournaments.list.dayCount", days.len() as i64),
            ));
        }
        facts.push((
            "tournaments.section.players",
            event.player_count.to_string(),
        ));
        let team_count = (event.competition != Competition::FreeForAll && event.team_size > 1)
            .then(|| t_count("tournaments.hero.teamCount", i64::from(event.team_count)));
        facts.push((
            "tournaments.overview.ratingRequirements",
            present::rating_line(&event.rating),
        ));
        if let Some(prize) = event.prize {
            facts.push(("tournaments.overview.prize", present::prize_text(prize)));
        }

        let entry = [
            event.may_sign_up().then_some(Entry::SignUp),
            event.may_check_in(now).then_some(Entry::CheckIn(true)),
            event.may_undo_check_in().then_some(Entry::CheckIn(false)),
            event.may_withdraw().then_some(Entry::Withdraw),
        ]
        .into_iter()
        .flatten()
        .collect();
        let proposal = event.proposal.as_ref();
        let proposal_holds_publish = proposal.is_some_and(|p| {
            matches!(
                p.state,
                Some(ProposalState::Draft | ProposalState::Proposed)
            )
        });
        let proposal = proposal.and_then(|proposal| {
            if !proposal.credit.is_empty() {
                return Some(proposal.credit.clone());
            }
            let key = match proposal.state? {
                ProposalState::Draft => "tournaments.proposal.chip",
                ProposalState::Proposed => "tournaments.proposal.listTitle",
                ProposalState::Taken => "tournaments.proposal.chipTaken",
            };
            Some(t_args(key, &[("name", &proposal.taken_by_name)]))
        });

        Self {
            id: event.id.clone(),
            name: if event.name.trim().is_empty() {
                t("tournaments.untitled")
            } else {
                event.name.clone()
            },
            banner: shared::hero_banner(&event.description, &state.asset_base),
            category: event.category,
            series_colour: event.series_colour,
            series: event.series_name.clone(),
            status: event.status,
            abandoned: event.abandoned,
            upcoming_signup: !event.abandoned
                && event.status == TourneyStatus::Signup
                && event.signup_opens_at.is_some_and(|opens| opens > now),
            opens_hint: event
                .signup_opens_at
                .filter(|opens| {
                    !event.abandoned && event.status == TourneyStatus::Signup && *opens > now
                })
                .map(|opens| {
                    t_args(
                        "tournaments.header.opensAt",
                        &[("when", &present::date(Some(opens), true))],
                    )
                }),
            draft,
            rounds,
            facts,
            team_count,
            streams: event.streams.clone(),
            sections: visible_sections(state, event, organiser),
            section_focus: Vec::new(),
            chat_ping: organiser && event.chat_ping_count > 0,
            entry,
            logged_in: event.viewer.logged_in,
            busy: state.pending.is_some(),
            publish: (organiser && event.may_publish() && !proposal_holds_publish)
                .then_some(event.publish_at),
            proposal,
            turn: turn::for_event(event, organiser),
        }
    }

    fn render(
        self,
        base: &str,
        section: Section,
        share_copied: bool,
        narrow_hero: bool,
        context: &sections::DetailContext<'_>,
        cx: &mut Context<TournamentsView>,
    ) -> impl IntoElement {
        let colors = context.colors;
        let hero = self.hero(narrow_hero, colors, cx);
        let facts = self.facts(colors);
        let navigation = self.navigation(section, colors, cx);
        let publish = self
            .publish
            .map(|scheduled| self.publish_banner(base, scheduled, share_copied, colors, cx));
        let turn = self
            .turn
            .as_ref()
            .filter(|turn| turn.section != section)
            .map(|turn| {
                let section = turn.section;
                div()
                    .id("tourney-turn")
                    .role(Role::Status)
                    .aria_label(turn.text.clone())
                    .flex()
                    .items_center()
                    .gap(colors.space(2))
                    .px(colors.space(3))
                    .py(colors.space(2))
                    .border_1()
                    .border_color(colors.warn)
                    .rounded(colors.radius("md"))
                    .bg(colors.surface_raised)
                    .child(
                        div()
                            .size(px(8.))
                            .flex_none()
                            .rounded_full()
                            .bg(colors.warn),
                    )
                    .child(div().flex_1().min_w_0().child(turn.text.clone()))
                    .child(
                        crate::controls::button("tourney-turn-go")
                            .h(px(32.))
                            .primary()
                            .label(t(turn.cta))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.open_section(section, cx);
                            })),
                    )
            });
        let pinned = sections::pinned(&self.id, context, cx);
        let section_context = sections::DetailContext {
            narrow: context.narrow || pinned.is_some(),
            ..*context
        };
        let body = self.section_body(section, base, &section_context, cx);
        div()
            .flex()
            .flex_col()
            .min_w_0()
            .child(hero)
            .child(facts)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(colors.space(4))
                    .p(colors.space(4))
                    .child(navigation)
                    .children(self.proposal.map(|text| banner(text, colors.muted, colors)))
                    .children(publish)
                    .children(turn)
                    .children(sections::pin_notice(context, cx))
                    .child(
                        div()
                            .flex()
                            .gap(colors.space(4))
                            .when(context.narrow, |layout| layout.flex_col())
                            .child(div().min_w_0().flex_1().child(body))
                            .children(pinned),
                    ),
            )
    }

    fn hero(&self, narrow_hero: bool, colors: &Tokens, cx: &mut Context<TournamentsView>) -> Div {
        let (status, tone) =
            present::status(self.status, self.abandoned, self.upcoming_signup, colors);
        let official = self.category == TourneyCategory::Official;
        let tone_for_series = self.series_tone(colors);
        let status_dot = present::status_dot(
            t(status),
            tone,
            self.status == TourneyStatus::Running && !self.abandoned,
            colors,
        );
        let has_actions = !self.entry.is_empty() || !self.logged_in;
        let head = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .gap(px(6.))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_x(px(10.))
                    .gap_y(px(6.))
                    .min_h(px(20.))
                    .child(
                        div()
                            .px(px(6.))
                            .py(px(1.))
                            .rounded(colors.radius("sm"))
                            .text_size(px(11.))
                            .font_weight(FontWeight(650.))
                            .text_color(if official {
                                colors.color("ok-text")
                            } else {
                                colors.muted
                            })
                            .bg(if official {
                                colors.ok.opacity(0.14)
                            } else {
                                colors.surface_raised
                            })
                            .child(t(present::category_key(self.category)).to_uppercase()),
                    )
                    .when(!self.series.is_empty(), |node| {
                        let tone = match self.series_colour {
                            SeriesColour::Green => colors.color("ok-text"),
                            SeriesColour::Red => colors.color("error-text"),
                            _ => present::series_tone(self.series_colour, colors.muted, colors),
                        };
                        node.child(
                            div()
                                .text_size(px(11.))
                                .font_weight(FontWeight(650.))
                                .text_color(tone)
                                .child(self.series.to_uppercase()),
                        )
                    })
                    .child(match self.opens_hint.clone() {
                        Some(hint) => status_dot
                            .id("tournament-status")
                            .tooltip(move |window, cx| {
                                gpui_kit::component::tooltip::Tooltip::new(hint.clone())
                                    .build(window, cx)
                            })
                            .into_any_element(),
                        None => status_dot.into_any_element(),
                    }),
            )
            .child(
                div()
                    .id("tournament-name")
                    .role(Role::Heading)
                    .aria_level(2)
                    .aria_label(self.name.clone())
                    .text_size(if narrow_hero { px(24.) } else { px(30.) })
                    .line_height(if narrow_hero { px(29.) } else { px(35.) })
                    .font_weight(FontWeight::BOLD)
                    .child(self.name.clone()),
            );
        div()
            .relative()
            .overflow_hidden()
            .flex()
            .flex_col()
            .justify_end()
            // Room for a banner's artwork to be seen at all.
            .min_h(px(if self.banner.is_some() { 176. } else { 132. }))
            .gap(colors.space(3))
            .px(colors.space(3) * 2.)
            .pt(px(28.))
            .pb(px(20.))
            .bg(linear_gradient(
                230.,
                linear_color_stop(colors.surface, 0.4),
                linear_color_stop(colors.surface.blend(tone_for_series.opacity(0.13)), 1.),
            ))
            .children(self.banner.as_ref().map(|src| {
                div()
                    .absolute()
                    .inset_0()
                    .child(
                        div()
                            .absolute()
                            .top_0()
                            .right_0()
                            .bottom_0()
                            // Whole rather than cropped: banners are drawn for the
                            // website at about 3:1, with artwork over all of it,
                            // and cropped to the hero only a middle band survived.
                            // As wide as the picture at the hero's height and
                            // anchored right; a hero too narrow caps the width,
                            // and the picture letterboxes evenly.
                            .aspect_ratio(BANNER_ASPECT)
                            .max_w(relative(0.78))
                            .opacity(0.55)
                            .child(
                                crate::http::pictures::img(src.clone())
                                    .size_full()
                                    .object_fit(ObjectFit::Contain),
                            )
                            // The picture's left edge melts into the surface
                            // instead of standing as a hard line mid-hero.
                            .child(div().absolute().inset_0().bg(linear_gradient(
                                90.,
                                linear_color_stop(colors.surface, 0.),
                                linear_color_stop(colors.surface.opacity(0.), 0.3),
                            ))),
                    )
                    .child(div().absolute().inset_0().bg(linear_gradient(
                        90.,
                        linear_color_stop(colors.surface, 0.22),
                        linear_color_stop(colors.surface.opacity(0.3), 1.),
                    )))
            }))
            .child(
                div()
                    .relative()
                    .flex()
                    .flex_wrap()
                    .items_end()
                    .gap_x(colors.space(3) * 2.)
                    .gap_y(colors.space(3))
                    .child(head)
                    .when(has_actions && !narrow_hero, |row| {
                        row.child(self.entry_buttons(colors, cx))
                    }),
            )
            .child(self.stage(colors))
            .when(has_actions && narrow_hero, |hero| {
                hero.child(div().relative().child(self.entry_buttons(colors, cx)))
            })
    }

    fn series_tone(&self, colors: &Tokens) -> Hsla {
        let plain = if self.category == TourneyCategory::Official {
            colors.ok
        } else {
            colors.accent
        };
        present::series_tone(self.series_colour, plain, colors)
    }

    fn entry_buttons(&self, colors: &Tokens, cx: &mut Context<TournamentsView>) -> Div {
        div()
            .flex()
            .items_center()
            .flex_wrap()
            .justify_end()
            .gap(colors.space(2))
            .children(self.entry.iter().map(|&action| {
                let tournament_id = self.id.clone();
                let key = match action {
                    Entry::SignUp => "tournaments.action.enter",
                    Entry::CheckIn(true) => "tournaments.action.checkIn",
                    Entry::CheckIn(false) => "tournaments.teams.undoCheckIn",
                    Entry::Withdraw => "tournaments.action.withdraw",
                };
                crate::controls::button(key)
                    .h(px(34.))
                    .disabled(self.busy)
                    .label(t(key))
                    .when(matches!(action, Entry::SignUp), |button| {
                        button
                            .primary()
                            .min_w(px(200.))
                            .h(px(48.))
                            .text_size(px(15.))
                            .icon(IconName::Plus)
                    })
                    .when(matches!(action, Entry::CheckIn(true)), |button| {
                        button
                            .primary()
                            .min_w(px(200.))
                            .h(px(48.))
                            .text_size(px(15.))
                            .icon(IconName::Check)
                    })
                    .on_click(cx.listener(move |this, _, window, cx| match action {
                        Entry::SignUp => this.launch_signup(&tournament_id, window, cx),
                        Entry::Withdraw => this.dispatch(
                            TourneyWrite::Withdraw {
                                tournament_id: tournament_id.clone(),
                            },
                            cx,
                        ),
                        Entry::CheckIn(checked_in) => this.dispatch(
                            TourneyWrite::CheckIn {
                                tournament_id: tournament_id.clone(),
                                checked_in,
                            },
                            cx,
                        ),
                    }))
            }))
            .when(!self.logged_in, |node| {
                node.child(
                    div()
                        .text_size(px(12.))
                        .text_color(colors.muted)
                        .child(t("tournaments.action.signInFirst")),
                )
            })
    }

    fn stage(&self, colors: &Tokens) -> Stateful<Div> {
        let active = match self.status {
            TourneyStatus::Signup | TourneyStatus::Unknown => 0,
            TourneyStatus::Draft | TourneyStatus::Drafted => 1,
            TourneyStatus::Running => 2,
            TourneyStatus::Finished => 3,
        };
        let labels = [
            "tournaments.stage.signups",
            if self.draft {
                "tournaments.stage.draft"
            } else {
                "tournaments.stage.teams"
            },
            Section::Bracket.label(self.rounds),
            "tournaments.stage.results",
        ];
        div()
            .id("tourney-stage")
            .relative()
            .role(Role::List)
            .aria_label(t("tournaments.stage.label"))
            .flex()
            .items_center()
            .gap(colors.space(2))
            .children(labels.into_iter().enumerate().map(|(index, key)| {
                let foreground = if index == active {
                    colors.text
                } else if index < active {
                    colors.muted
                } else {
                    colors.subtle
                };
                let done = colors.muted.blend(self.series_tone(colors).opacity(0.6));
                let ahead = colors.text.opacity(0.28);
                let dot = match index.cmp(&active) {
                    std::cmp::Ordering::Less => done,
                    std::cmp::Ordering::Equal => colors.accent,
                    std::cmp::Ordering::Greater => ahead,
                };
                div()
                    .id(key)
                    .role(Role::ListItem)
                    .aria_label(t(key))
                    .flex()
                    .min_w_0()
                    .items_center()
                    .gap(colors.space(2))
                    .when(index > 0, |step| {
                        step.child(
                            div()
                                .w(px(28.))
                                .min_w(px(8.))
                                .h(px(1.))
                                .bg(if index <= active { done } else { ahead }),
                        )
                    })
                    .child(
                        div()
                            .size(px(8.))
                            .flex_none()
                            .rounded_full()
                            .border_1()
                            .border_color(dot)
                            .when(index <= active, |marker| marker.bg(dot))
                            .when(index == active, |marker| {
                                marker.shadow(vec![BoxShadow {
                                    color: dot.opacity(0.22),
                                    offset: point(px(0.), px(0.)),
                                    blur_radius: px(0.),
                                    spread_radius: px(3.),
                                    inset: false,
                                }])
                            }),
                    )
                    .child(
                        div()
                            .text_size(px(12.))
                            .line_height(px(17.))
                            .min_w_0()
                            .truncate()
                            .text_color(foreground)
                            .when(index == active, |label| {
                                label.font_weight(FontWeight::SEMIBOLD)
                            })
                            .child(t(key)),
                    )
            }))
    }

    fn facts(&self, colors: &Tokens) -> Div {
        let label = |key| {
            div()
                .text_size(px(11.))
                .line_height(px(16.))
                .font_weight(FontWeight(650.))
                .text_color(colors.subtle)
                .child(t(key).to_uppercase())
        };
        let fact = || {
            div()
                .flex()
                .flex_col()
                .min_w_0()
                .gap(px(3.))
                .px(colors.space(4))
        };
        div()
            .flex()
            .flex_wrap()
            .items_start()
            .gap_y(colors.space(3))
            .px(colors.space(3) * 2.)
            .mt(colors.space(4))
            .py(px(14.))
            .border_b_1()
            .border_color(colors.border)
            .bg(colors.surface.blend(colors.bg.opacity(0.45)))
            .children(
                self.facts
                    .iter()
                    .filter(|(_, value)| !value.is_empty())
                    .enumerate()
                    .map(|(index, (key, value))| {
                        fact()
                            .when(index == 0, |item| item.pl_0())
                            .when(index > 0, |item| {
                                item.border_l_1().border_color(colors.border)
                            })
                            .child(label(key))
                            .child(
                                div()
                                    .flex()
                                    .items_baseline()
                                    .gap(colors.space(2))
                                    .text_size(px(15.))
                                    .line_height(px(22.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .when(*key == "tournaments.overview.prize", |value| {
                                        value.text_color(colors.color("warn-text"))
                                    })
                                    .child(value.clone())
                                    .when(*key == "tournaments.section.players", |value| {
                                        value.children(self.team_count.as_ref().map(|count| {
                                            div()
                                                .text_size(px(12.))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(colors.muted)
                                                .child(count.clone())
                                        }))
                                    }),
                            )
                    }),
            )
            .when(!self.streams.is_empty(), |facts| {
                facts.child(
                    fact()
                        .border_l_1()
                        .border_color(colors.border)
                        .child(label("tournaments.overview.streams"))
                        .child(
                            div().flex().flex_wrap().gap(colors.space(1)).children(
                                self.streams
                                    .iter()
                                    .enumerate()
                                    .filter_map(|(index, stream)| {
                                        let url = shared::https_url(&stream.url)?;
                                        let label = stream_label(&url);
                                        let title = if stream.info.is_empty() {
                                            url.clone()
                                        } else {
                                            format!("{}\n{url}", stream.info)
                                        };
                                        Some(
                                            crate::controls::button(("tourney-stream", index))
                                                .link()
                                                .icon(IconName::Play)
                                                .label(label)
                                                .tooltip(title)
                                                .on_click(move |_, _, cx| cx.open_url(&url)),
                                        )
                                    }),
                            ),
                        ),
                )
            })
    }

    fn navigation(
        &self,
        active: Section,
        colors: &Tokens,
        cx: &mut Context<TournamentsView>,
    ) -> Stateful<Div> {
        div()
            .id("tourney-sections")
            .role(Role::TabList)
            .aria_label(t("tournaments.section.label"))
            .flex()
            .flex_wrap()
            .items_center()
            .gap(colors.space(1))
            .border_b_1()
            .border_color(colors.border)
            .children(
                self.sections
                    .iter()
                    .enumerate()
                    .map(|(index, (section, badge))| {
                        let section = *section;
                        let visible: Vec<Section> = self.sections.iter().map(|(s, _)| *s).collect();
                        let handles = self.section_focus.clone();
                        let key = section.label(self.rounds);
                        let label = t(key);
                        let ping = section == Section::Chat && self.chat_ping;
                        let selected = section == active;
                        let weak = cx.weak_entity();
                        section_tab(key, selected, colors)
                            .px(px(13.))
                            .role(Role::Tab)
                            .aria_selected(selected)
                            .track_focus(
                                &self.section_focus[section as usize]
                                    .clone()
                                    .tab_stop(selected),
                            )
                            .when(ping, |tab| {
                                tab.tooltip(|window, cx| {
                                    gpui_kit::component::tooltip::Tooltip::new(t(
                                        "tournaments.chat.pingsTitle",
                                    ))
                                    .build(window, cx)
                                })
                            })
                            .aria_label(badge.as_ref().map_or(label.clone(), |(count, _)| {
                                if ping {
                                    format!("{label}, {} {count}", t("tournaments.chat.pingsTitle"))
                                } else {
                                    format!("{label} {count}")
                                }
                            }))
                            .child(label)
                            .children(badge.as_ref().map(|(count, attention)| {
                                count_chip(count.clone(), *attention, colors)
                            }))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.open_section(section, cx);
                            }))
                            .on_key_down(cx.listener(
                                move |this, event: &KeyDownEvent, window, cx| {
                                    let Some(next) = crate::tab_keys::tab_key_target(
                                        event,
                                        index,
                                        visible.len(),
                                    ) else {
                                        return;
                                    };
                                    handles[visible[next] as usize].focus(window, cx);
                                    this.open_section(visible[next], cx);
                                    cx.stop_propagation();
                                },
                            ))
                            .on_a11y_action(AccessibleAction::Click, move |_, _, cx| {
                                let _ = weak.update(cx, |this, cx| this.open_section(section, cx));
                            })
                    }),
            )
    }

    fn publish_banner(
        &self,
        base: &str,
        scheduled: Option<u32>,
        copied: bool,
        colors: &Tokens,
        cx: &mut Context<TournamentsView>,
    ) -> Div {
        let publish_id = self.id.clone();
        let schedule_id = self.id.clone();
        let cancel_id = self.id.clone();
        let link = event_link(base, &self.id);
        div()
            .flex()
            .flex_col()
            .gap(colors.space(2))
            .p(colors.space(3))
            .rounded(colors.radius("md"))
            .border_1()
            .border_color(colors.warn)
            .bg(colors.surface)
            .child(
                div()
                    .text_color(colors.color("warn-text"))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(t("tournaments.publish.notPublic")),
            )
            .child(
                div()
                    .text_color(colors.muted)
                    .child(t("tournaments.publish.hint")),
            )
            .children(scheduled.map(|timestamp| {
                div()
                    .flex()
                    .flex_wrap()
                    .gap(colors.space(2))
                    .items_center()
                    .child(t_args(
                        "tournaments.publish.scheduled",
                        &[("when", &present::date(Some(timestamp), true))],
                    ))
                    .child(
                        crate::controls::button("tourney-cancel-publication")
                            .h(px(32.))
                            .label(t("tournaments.publish.cancelSchedule"))
                            .disabled(self.busy)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.dispatch(
                                    TourneyWrite::Administer {
                                        tournament_id: cancel_id.clone(),
                                        change: TourneyAdmin::SchedulePublish { at: None },
                                    },
                                    cx,
                                )
                            })),
                    )
            }))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap(colors.space(2))
                    .children(link.map(|url| {
                        crate::controls::button("tourney-copy-share")
                            .h(px(32.))
                            .label(t(if copied {
                                "tournaments.publish.copied"
                            } else {
                                "tournaments.publish.copy"
                            }))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(url.clone()));
                                this.frame.share_copied = true;
                                cx.notify();
                            }))
                    }))
                    .child(
                        crate::controls::button("tourney-publish")
                            .h(px(32.))
                            .primary()
                            .disabled(self.busy)
                            .label(t("tournaments.publish.now"))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                let core = this.core.clone();
                                let tournament_id = publish_id.clone();
                                shared::ask_confirm(
                                    t("tournaments.publish.confirm"),
                                    false,
                                    window,
                                    cx,
                                    move |_, cx| {
                                        core.read(cx).dispatch(TourneyWrite::Publish {
                                            tournament_id: tournament_id.clone(),
                                        });
                                    },
                                );
                            })),
                    )
                    .child(
                        crate::controls::button("tourney-schedule-publication")
                            .h(px(32.))
                            .disabled(self.busy)
                            .label(t("tournaments.publish.schedule"))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                let core = this.core.clone();
                                let tournament_id = schedule_id.clone();
                                shared::ask_text(
                                    "YYYY-MM-DD HH:MM (UTC)",
                                    "",
                                    shared::TextOptions {
                                        title: Some(t("tournaments.publish.orSchedule")),
                                        max_length: Some(16),
                                        validator: Some(Rc::new(|value| {
                                            present::parse_utc_minute(value)
                                                .is_some_and(|at| at > super::unix_now())
                                        })),
                                        ..Default::default()
                                    },
                                    window,
                                    cx,
                                    move |value, _, cx| {
                                        if let Some(at) = present::parse_utc_minute(&value)
                                            .filter(|at| *at > super::unix_now())
                                        {
                                            core.read(cx).dispatch(TourneyWrite::Administer {
                                                tournament_id: tournament_id.clone(),
                                                change: TourneyAdmin::SchedulePublish {
                                                    at: Some(at),
                                                },
                                            });
                                        }
                                    },
                                );
                            })),
                    ),
            )
    }

    /// The section slot is shared by the later detail, bracket and organiser ports.
    fn section_body(
        &self,
        section: Section,
        base: &str,
        context: &sections::DetailContext<'_>,
        cx: &mut Context<TournamentsView>,
    ) -> AnyElement {
        if let Some(body) = sections::render(section, &self.id, context, cx) {
            return body.into_any_element();
        }
        let colors = context.colors;
        let key = section.label(self.rounds);
        let title = t(key);
        let url = event_link(base, &self.id);
        div()
            .flex()
            .flex_col()
            .items_start()
            .gap(colors.space(2))
            .p(colors.space(3))
            .rounded(colors.radius("md"))
            .border_1()
            .border_color(colors.border)
            .bg(colors.surface)
            .child(
                div()
                    .id("tourney-section-body")
                    .role(Role::Heading)
                    .aria_level(3)
                    .aria_label(title.clone())
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(title),
            )
            .children(url.map(|url| {
                crate::controls::button("tourney-section-website")
                    .h(px(32.))
                    .icon(IconName::ExternalLink)
                    .label(t("tournaments.viewOnline"))
                    .on_click(move |_, _, cx| cx.open_url(&url))
            }))
            .into_any_element()
    }
}

impl TournamentsView {
    pub(super) fn open_manage_group(&mut self, cx: &mut Context<Self>) {
        self.frame.scroll = ScrollHandle::new();
        self.open_section(Section::Manage, cx);
    }

    fn open_section(&mut self, section: Section, cx: &mut Context<Self>) {
        self.frame.open_section(section);
        if self.frame.shows_map_details() {
            let reads = self.core.read(cx).read(|state| {
                state.tourney.open_event().map_or_else(Vec::new, |event| {
                    sections::map_lookup(
                        event,
                        state,
                        event.viewer.organiser && !self.display.player_view,
                    )
                })
            });
            for read in reads {
                self.dispatch(read, cx);
            }
        }
        let read: Option<faf_domain::AppCommand> = self.core.read(cx).read(|state| {
            let tourney = &state.tourney;
            let event = tourney.open_event()?;
            match section {
                Section::Chat
                    if tourney.chat_rooms.is_empty()
                        && matches!(
                            tourney.chat_status,
                            TourneyLoadStatus::Idle | TourneyLoadStatus::Failed { .. }
                        ) =>
                {
                    Some(
                        TourneyRead::LoadChat {
                            tournament_id: event.id.clone(),
                        }
                        .into(),
                    )
                }
                Section::News if event.viewer.logged_in && event.unread_news() > 0 => Some(
                    TourneyRead::MarkNewsRead {
                        tournament_id: event.id.clone(),
                    }
                    .into(),
                ),
                Section::Manage
                    if tourney.series.is_empty()
                        && matches!(
                            tourney.series_status,
                            TourneyLoadStatus::Idle | TourneyLoadStatus::Failed { .. }
                        ) =>
                {
                    Some(TourneyRead::LoadSeries.into())
                }
                _ => None,
            }
        });
        if let Some(read) = read {
            self.dispatch(read, cx);
        }
        cx.notify();
    }
}

fn visible_sections(
    state: &TourneyState,
    event: &Tourney,
    organiser: bool,
) -> Vec<(Section, Option<(String, bool)>)> {
    let has_teams = event.teams_are_self_organised()
        || !event.teams.is_empty()
        || sections::shows_draft(event, organiser);
    let unread = if state.chat_rooms.is_empty() {
        event.my_unread_count
    } else {
        state.unread_total()
    };
    let mut total_vetoes = 0;
    let mut open_vetoes = 0;
    let mut owed = 0;
    for entry in &event.matches {
        let map = entry.veto.as_ref().filter(|_| event.veto.enabled);
        let faction = entry
            .faction_veto
            .as_ref()
            .filter(|_| event.faction_veto_on());
        if map.is_none() && faction.is_none() {
            continue;
        }
        total_vetoes += 1;
        if entry.status != MatchStatus::Done {
            if map.is_some_and(|map| !map.done)
                || faction.is_some_and(|faction| !faction.is_settled())
            {
                open_vetoes += 1;
            }
            owed += faction.map_or(0, |faction| faction.games_owed());
            owed += i32::from(turn::map_turn(event, entry).is_some());
        }
    }

    Section::ALL
        .into_iter()
        .filter_map(|section| {
            let badge = match section {
                Section::Players => Some((event.player_count.to_string(), false)),
                Section::News if event.news.is_empty() && !organiser => return None,
                Section::News if !event.news.is_empty() => {
                    Some((event.news.len().to_string(), event.unread_news() > 0))
                }
                Section::Chat if organiser && event.chat_ping_count > 0 => {
                    Some((event.chat_ping_count.to_string(), true))
                }
                Section::Chat if event.my_mention_count > 0 => {
                    Some((event.my_mention_count.to_string(), true))
                }
                Section::Chat if unread > 0 => Some((
                    if unread > 9 {
                        "9+".into()
                    } else {
                        unread.to_string()
                    },
                    false,
                )),
                Section::Vetoes if !event.status.has_bracket() || total_vetoes == 0 => return None,
                Section::Vetoes if owed > 0 => Some((format!("{open_vetoes} · {owed}"), true)),
                Section::Vetoes if open_vetoes > 0 => Some((open_vetoes.to_string(), false)),
                Section::Teams if !has_teams => return None,
                Section::Stats if event.status != TourneyStatus::Finished => return None,
                Section::Matches
                    if !event.matches.iter().any(|entry| {
                        entry.bracket != BracketSide::FreeForAll && entry.status != MatchStatus::Bye
                    }) =>
                {
                    return None
                }
                Section::Manage if !organiser => return None,
                Section::Log if !organiser || event.audit_log.is_empty() => return None,
                _ => None,
            };
            Some((section, badge))
        })
        .collect()
}

pub(super) fn event_link(base: &str, id: &str) -> Option<String> {
    let mut url = reqwest::Url::parse(&shared::https_url(base)?).ok()?;
    url.path_segments_mut()
        .ok()?
        .pop_if_empty()
        .extend(["t", id]);
    Some(url.to_string())
}

fn stream_label(url: &str) -> String {
    let bare = url
        .trim_start_matches("https://")
        .trim_start_matches("www.")
        .trim_start_matches("m.")
        .trim_end_matches('/');
    for host in ["twitch.tv/", "youtube.com/@"] {
        if let Some(user) = bare
            .strip_prefix(host)
            .and_then(|rest| rest.split(['/', '?', '#']).next())
        {
            if !user.is_empty() {
                return if host.ends_with('@') {
                    format!("@{user}")
                } else {
                    user.into()
                };
            }
        }
    }
    bare.to_owned()
}

#[cfg(test)]
mod tests {
    use faf_domain::state::tourney::{Tourney, TourneyLoadStatus, TourneyState};

    use super::{EventFrame, FrameDetail, Section, TourneyDisplay};

    #[test]
    fn tournament_frame_waits_for_the_selected_event_and_keeps_its_section_jump() {
        let mut frame = EventFrame::new();
        frame.sync(Some("old"));
        frame.select("new", Some(Section::Teams));
        frame.sync(Some("old"));
        assert_eq!(frame.section, Section::Overview);
        frame.sync(Some("new"));
        assert_eq!(frame.section, Section::Teams);

        let mut state = TourneyState {
            selected_id: Some("new".into()),
            detail: Some(Tourney {
                id: "old".into(),
                ..Default::default()
            }),
            detail_status: TourneyLoadStatus::Loading,
            ..Default::default()
        };
        let display = TourneyDisplay::default();
        assert!(FrameDetail::read(&state, 0, &display).frame.is_none());

        state.detail = Some(Tourney {
            id: "new".into(),
            ..Default::default()
        });
        let detail = FrameDetail::read(&state, 0, &display);
        assert_eq!(detail.frame.unwrap().id, "new");
        assert_eq!(frame.section, Section::Teams);

        frame.open_section(Section::Overview);
        frame.select("new", Some(Section::Teams));
        assert_eq!(frame.section, Section::Teams);
    }
}
