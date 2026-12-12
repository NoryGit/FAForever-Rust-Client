use crate::menu::AccessibleMenu;
use std::collections::BTreeMap;
use std::rc::Rc;

use faf_domain::state::{PlayerSummary, ReplayCommand};
use gpui_kit::component::menu::PopupMenuItem;
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{IconName, WindowExt};

use super::*;
use presentation::{column_label, columns, deepest_round, division, phantom, pitches};

/// A round column as wide as the web's (`flex: 1 0 264px`, grown by the
/// organiser's round controls in its header to about 304).
const COLUMN_WIDTH: f32 = 264.;
const ORGANISER_COLUMN_WIDTH: f32 = 304.;
/// The web's column padding, and the elbow a column with lines into it adds
/// on the left (`--col-pad`, `--elbow`).
const COLUMN_PAD: f32 = 14.;
const ELBOW: f32 = 20.;
const CARD_HEIGHT: f32 = 86.;
const PITCH: f32 = 108.;
const ROW_CENTERS: [f32; 2] = [15., 43.5];
const PAIR_CENTER: f32 = 29.5;

/// Where a column's cards start: the first round has no lines coming in.
fn inset(column: usize) -> f32 {
    if column == 0 {
        COLUMN_PAD
    } else {
        COLUMN_PAD + ELBOW
    }
}

/// How wide a card is in a column of `width`.
pub(super) fn card_width(width: f32, column: usize) -> f32 {
    width - inset(column) - COLUMN_PAD
}

/// The column width for a board: wider where the organiser's round controls
/// share the header.
pub(super) fn column_width(organiser: bool) -> f32 {
    if organiser {
        ORGANISER_COLUMN_WIDTH
    } else {
        COLUMN_WIDTH
    }
}

#[derive(Clone, Copy, PartialEq)]
enum CardState {
    NotPlayed,
    Live,
    Ready,
}

#[derive(Clone)]
pub(super) struct Card {
    pub id: String,
    pub sides: [String; 2],
    pub scores: [Option<String>; 2],
    seeds: [Option<i32>; 2],
    forfeits: [bool; 2],
    teams: [Option<TeamPopup>; 2],
    /// A solo entrant's FAF account, drawn as the player chip with its rating.
    pub players: [Option<(Option<i32>, PlayerSummary)>; 2],
    pub winner_slot: Option<usize>,
    /// The strip's text: the match's short code, or the pending report.
    pub status: String,
    state: Option<CardState>,
    pub winner_to: Option<String>,
    pub hidden: bool,
    pub subdued: bool,
    own_slot: Option<usize>,
    undecided: [bool; 2],
    done: bool,
    live: bool,
    pending: bool,
    tools: Option<MatchTools>,
}

#[derive(Clone)]
struct MatchTools {
    event: String,
    match_id: String,
    title: String,
    replays: Vec<(usize, i32)>,
    vetoes: i32,
    has_veto: bool,
    /// The streamer's eye: `Some(shown)` while a hidden result fills a slot.
    reveal: Option<bool>,
    /// Confirm or reject the other side's report.
    answer: Option<String>,
    /// Report as the organiser (`true`) or submit as a player (`false`).
    report: Option<bool>,
    host: Option<String>,
    chat: bool,
    busy: bool,
    entry: TourneyMatch,
    core: Entity<Core>,
    ui: Entity<DetailUi>,
    /// The strip's quiet icon colour (`.tournament-match-tools` uses muted).
    tone: Hsla,
}

impl Card {
    pub(super) fn preview(
        id: String,
        sides: [String; 2],
        status: String,
        winner_to: Option<String>,
    ) -> Self {
        Self {
            id,
            sides,
            scores: [None, None],
            seeds: [None, None],
            forfeits: [false, false],
            teams: [None, None],
            players: [None, None],
            winner_slot: None,
            status,
            state: None,
            winner_to,
            hidden: false,
            subdued: false,
            own_slot: None,
            undecided: [false; 2],
            done: false,
            live: false,
            pending: false,
            tools: None,
        }
    }

    pub(super) fn for_match(
        event: &Tourney,
        entry: &TourneyMatch,
        state: &TourneyState,
        d: &DetailContext<'_>,
    ) -> Self {
        let masked = d.display.masked(entry);
        let unplayed = never_played(event, entry);
        let hidden = phantom(entry);
        let sides = [entry.team1.as_deref(), entry.team2.as_deref()];
        // The web's `hiddenFeed`: a slot that a hidden result filled says
        // where it comes from rather than who, until the eye shows the pair.
        let feeds: [Option<&TourneyMatch>; 2] = std::array::from_fn(|slot| {
            sides[slot].and(
                matches::feeder(event, entry, slot as i32 + 1)
                    .filter(|(source, _)| {
                        d.display.masked(source) && !d.display.matchup_shown(&event.id, entry)
                    })
                    .map(|(source, _)| source),
            )
        });
        let visible_sides: [Option<&str>; 2] =
            std::array::from_fn(|slot| sides[slot].filter(|_| feeds[slot].is_none()));
        let names = std::array::from_fn(|slot| {
            let id = sides[slot];
            if let Some((source, key)) =
                feeds[slot].and_then(|_| matches::feeder(event, entry, slot as i32 + 1))
            {
                return t_args(key, &[("match", &match_label(event, source))]);
            }
            if d.display.show_players {
                if let Some(players) = shared::display::players_label(event, id) {
                    return players;
                }
            }
            if event.team_size == 1 {
                if let Some(player) = id
                    .and_then(|id| event.team(id))
                    .and_then(|team| event.members(team).into_iter().next())
                {
                    return player.name.clone();
                }
            }
            name_of(event, id)
        });
        // The web's `soloProfileOf`: one player with a FAF account and a
        // loaded profile shows as the player chip, rating included.
        let players = visible_sides.map(|side| {
            let team = side.and_then(|id| event.team(id))?;
            let [player] = event.members(team)[..] else {
                return None;
            };
            state
                .profile_of(player)
                .map(|profile| (player.faf_id, profile.clone()))
        });
        let forfeits = std::array::from_fn(|slot| {
            !masked
                && sides[slot].is_some()
                && sides[slot] == entry.forfeit.as_deref()
                && [entry.score1, entry.score2][slot].is_some_and(|score| score < 0)
        });
        let teams = std::array::from_fn(|slot| {
            if masked || event.team_size <= 1 {
                None
            } else {
                visible_sides[slot]
                    .and_then(|id| event.team(id))
                    .map(|team| TeamPopup {
                        name: team.display_name(&event.players),
                        seed: team.seed,
                        members: event
                            .members(team)
                            .into_iter()
                            .map(|player| {
                                (
                                    player.name.clone(),
                                    team.captain_id.as_deref() == Some(player.id.as_str()),
                                    player.faf_id.is_some(),
                                )
                            })
                            .collect(),
                    })
            }
        });
        let scores = if masked || (entry.score1.is_none() && entry.score2.is_none()) {
            [None, None]
        } else {
            std::array::from_fn(|slot| {
                let score = [entry.score1, entry.score2][slot];
                Some(if forfeits[slot] {
                    t("tournaments.match.forfeitShort")
                } else {
                    score.unwrap_or(0).max(0).to_string()
                })
            })
        };
        let winner_slot = if masked {
            None
        } else {
            entry
                .winner
                .as_deref()
                .and_then(|winner| sides.iter().position(|id| *id == Some(winner)))
        };
        let pending = entry.pending_report.as_ref().filter(|_| !masked);
        let status = if let Some(report) = pending {
            let who = if report.by_name.is_empty() {
                name_of(event, Some(report.by_team.as_str()))
            } else {
                report.by_name.clone()
            };
            t_args(
                "tournaments.match.awaiting",
                &[
                    ("who", &who),
                    (
                        "score",
                        &format!("{}\u{2013}{}", report.score1, report.score2),
                    ),
                ],
            )
        } else {
            match_label(event, entry)
        };
        let card_state = if pending.is_some() {
            None
        } else if unplayed {
            Some(CardState::NotPlayed)
        } else if masked {
            // Streamer mode draws a finished match as not yet played.
            (sides.iter().all(Option::is_some)).then_some(CardState::Ready)
        } else {
            match entry.status {
                MatchStatus::Live => Some(CardState::Live),
                MatchStatus::Ready if sides.iter().all(Option::is_some) => Some(CardState::Ready),
                _ => None,
            }
        };
        let replays = entry
            .replay_ids
            .iter()
            .chain(&entry.draw_replay_ids)
            .enumerate()
            .filter_map(|(index, id)| replay_uid(id).map(|uid| (index + 1, uid)))
            .collect();
        let organiser = event.viewer.organiser && !d.display.player_view;
        let may_answer = !masked
            && pending.is_some()
            && event.may_confirm(entry)
            && (!d.display.player_view || !event.viewer.organiser);
        let report_as_organiser = organiser && event.may_report(entry);
        let submit_as_player = event.may_submit(entry) && (!event.viewer.organiser || organiser);
        let answer = may_answer.then(|| status.clone());
        let reveal = (d.display.streamer
            && (1..=2).any(|slot| {
                sides[slot as usize - 1].is_some()
                    && matches::feeder(event, entry, slot)
                        .is_some_and(|(source, _)| d.display.masked(source))
            }))
        .then(|| d.display.matchup_shown(&event.id, entry));
        Self {
            id: entry.id.clone(),
            sides: names,
            scores,
            seeds: visible_sides.map(|side| {
                side.and_then(|id| event.team(id))
                    .map(|team| team.seed)
                    .filter(|seed| *seed > 0)
            }),
            forfeits,
            teams,
            players,
            winner_slot,
            status,
            state: card_state,
            winner_to: entry.winner_to.as_ref().map(|link| link.match_id.clone()),
            hidden,
            subdued: unplayed,
            own_slot: event.viewer.member_team_id.as_deref().and_then(|id| {
                visible_sides
                    .iter()
                    .position(|side| *side == Some(id) && !unplayed)
            }),
            undecided: visible_sides.map(|side| side.is_none()),
            done: !masked && entry.status == MatchStatus::Done,
            live: !masked && !unplayed && entry.status == MatchStatus::Live,
            pending: pending.is_some(),
            tools: Some(MatchTools {
                event: event.id.clone(),
                match_id: entry.id.clone(),
                title: match_tag(entry),
                replays,
                has_veto: !masked && matches::has_veto(event, entry),
                vetoes: if masked {
                    0
                } else {
                    matches::owed(event, entry)
                },
                reveal,
                answer,
                report: (!masked && (report_as_organiser || submit_as_player))
                    .then_some(report_as_organiser),
                host: (!masked && matches::may_host(event, entry, organiser))
                    .then(|| matches::host_title(event, entry)),
                chat: !masked && matches::may_open_chat(event, entry, organiser),
                busy: matches::match_busy(state, entry),
                entry: entry.clone(),
                core: d.core.clone(),
                ui: d.ui.clone(),
                tone: d.colors.muted,
            }),
        }
    }

    pub(super) fn render(&self, width: f32, colors: &Tokens, cx: &App) -> Stateful<Div> {
        let panel = div()
            .id((
                ElementId::from("bracket-card"),
                SharedString::from(self.id.clone()),
            ))
            .role(Role::Group)
            .flex()
            .flex_col()
            .w(px(width))
            .h(px(CARD_HEIGHT))
            .when(self.tools.is_some(), |card| card.bg(colors.surface_raised))
            .border_1()
            .border_color(if self.live {
                colors.warn
            } else {
                colors.border
            })
            .rounded(colors.radius("md"))
            .overflow_hidden()
            .hover(|card| card.border_color(colors.border_strong))
            .when(self.subdued, |card| card.opacity(0.45))
            .children((0..2).map(|slot| {
                let winning = self.winner_slot == Some(slot);
                let name: AnyElement = match (&self.players[slot], &self.tools) {
                    (Some((faf_id, profile)), Some(tools)) => shared::entrant_name(
                        ("bracket-player", slot),
                        &self.sides[slot],
                        *faf_id,
                        Some(profile),
                        &tools.core,
                        cx,
                    ),
                    _ => match &self.teams[slot] {
                        Some(team) => team
                            .button(slot, self.sides[slot].clone())
                            .into_any_element(),
                        None => self.sides[slot].clone().into_any_element(),
                    },
                };
                div()
                    .flex()
                    .items_center()
                    .gap(colors.space(2))
                    .h(px(28.))
                    .flex_none()
                    .border_l_2()
                    .border_color(colors.accent.opacity(0.))
                    .when(self.own_slot == Some(slot), |row| {
                        row.border_color(colors.accent)
                    })
                    .pl(px(6.))
                    .text_size(px(12.))
                    .child(
                        div()
                            .w(px(20.))
                            .flex_none()
                            .text_right()
                            .text_size(px(11.))
                            .text_color(colors.subtle)
                            .children(self.seeds[slot].map(|seed| seed.to_string())),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .when(self.undecided[slot], |name| {
                                name.text_color(colors.subtle).italic()
                            })
                            .when(self.done && !winning, |name| name.text_color(colors.muted))
                            .when(winning || self.own_slot == Some(slot), |name| {
                                name.font_weight(FontWeight::SEMIBOLD)
                            })
                            .child(name),
                    )
                    .child(
                        div()
                            .id(("bracket-score", slot))
                            .w(px(30.))
                            .h_full()
                            .flex_none()
                            .flex()
                            .items_center()
                            .justify_center()
                            .font_weight(FontWeight::SEMIBOLD)
                            .bg(colors.bg.opacity(0.35))
                            .text_color(colors.muted)
                            .when(winning, |score| {
                                score
                                    .bg(colors.ok.opacity(0.18))
                                    .text_color(colors.color("ok-text"))
                            })
                            .when(self.forfeits[slot], |cell| {
                                cell.role(Role::Label)
                                    .aria_value(t("tournaments.match.forfeited"))
                                    .tooltip(|window, cx| {
                                        Tooltip::new(t("tournaments.match.forfeited"))
                                            .build(window, cx)
                                    })
                            })
                            .children(self.scores[slot].clone()),
                    )
                    .when(slot == 0, |row| {
                        row.child(
                            div()
                                .absolute()
                                .bottom_0()
                                .left_0()
                                .right_0()
                                .h(px(1.))
                                .bg(colors.border),
                        )
                    })
                    .relative()
            }));
        let state = self.state.map(|state| {
            let (key, tone) = match state {
                CardState::NotPlayed => ("tournaments.bracket.notPlayed", colors.muted),
                CardState::Live => ("tournaments.matches.stateLive", colors.color("warn-text")),
                CardState::Ready => ("tournaments.matches.stateReady", colors.color("ok-text")),
            };
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap(px(5.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(tone)
                .when(state == CardState::Live, |live| {
                    live.child(div().size(px(6.)).rounded_full().bg(tone))
                })
                .child(t(key))
        });
        panel.child(
            div()
                .flex()
                .flex_1()
                .items_center()
                .pl(colors.space(2))
                .pr(px(3.))
                .gap(colors.space(2))
                .bg(colors.bg.opacity(0.30))
                .border_t_1()
                .border_color(colors.border)
                .text_size(px(11.))
                .text_color(colors.subtle)
                .child(
                    div()
                        .flex()
                        .flex_1()
                        .min_w_0()
                        .items_center()
                        .gap(colors.space(2))
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .when(self.pending, |text| {
                                    text.text_color(colors.color("warn-text"))
                                })
                                .child(self.status.clone()),
                        )
                        .children(state),
                )
                .children(self.tools.as_ref().map(|tools| tools.render())),
        )
    }
}

impl MatchTools {
    /// The strip's buttons, in the web's order (`MatchActions`): replays, the
    /// streamer's eye, then confirm and reject, or chat, host, the vetoes and
    /// reporting. The match details stay one button at the end.
    fn render(&self) -> Div {
        let mut row = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(1.))
            .children(replay_menu(&self.replays, &self.core))
            .children(self.reveal.map(|shown| self.reveal_button(shown)));
        if let Some(question) = &self.answer {
            row = row
                .child(self.answer_button(true, question.clone()))
                .child(self.answer_button(false, question.clone()))
                .children(self.chat.then(|| self.chat_button()));
        } else {
            row = row
                .children(self.chat.then(|| self.chat_button()))
                .children(self.host.clone().map(|title| self.host_button(title)))
                .children(self.has_veto.then(|| self.veto_button()))
                .children(self.report.map(|organiser| self.report_button(organiser)));
        }
        row.child(self.button())
    }

    /// A strip button: muted when quiet, the primary style when it is the
    /// next step.
    fn icon_button(&self, id: &'static str, icon: &str, label: String, primary: bool) -> Button {
        let glyph = crate::theme::icon(icon).size(px(13.));
        crate::controls::button(id)
            .icon(if primary {
                glyph
            } else {
                glyph.text_color(self.tone)
            })
            .accessibility_label(label.clone())
            .tooltip(label)
            .compact()
            .size(px(22.))
            .map(|button| {
                if primary {
                    button.primary()
                } else {
                    button.ghost()
                }
            })
    }

    fn button(&self) -> Button {
        let tools = self.clone();
        self.icon_button(
            "bracket-details",
            "info",
            t("tournaments.matches.details"),
            false,
        )
        .on_click(move |_, window, cx| {
            matches::open_details(
                tools.core.clone(),
                tools.ui.clone(),
                tools.event.clone(),
                tools.match_id.clone(),
                tools.title.clone(),
                window,
                cx,
            );
        })
    }

    fn reveal_button(&self, shown: bool) -> Button {
        let owner = self.ui.clone();
        let event = self.event.clone();
        let id = self.match_id.clone();
        self.icon_button(
            "bracket-reveal",
            "eye",
            t(if shown {
                "tournaments.display.hideMatchup"
            } else {
                "tournaments.display.showMatchup"
            }),
            false,
        )
        .selected(shown)
        .on_click(move |_, _, cx| {
            let owner = owner.read(cx).owner.clone();
            let _ = owner.update(cx, |view, cx| {
                view.display.toggle_matchup(&event, &id, cx);
                cx.notify();
            });
        })
    }

    fn answer_button(&self, accept: bool, question: String) -> Button {
        let core = self.core.clone();
        let command = TourneyWrite::AnswerReport {
            tournament_id: self.event.clone(),
            match_id: self.match_id.clone(),
            accept,
        };
        let (id, icon, key) = if accept {
            ("bracket-confirm", "check", "tournaments.match.confirm")
        } else {
            ("bracket-reject", "close", "tournaments.match.reject")
        };
        self.icon_button(id, icon, t(key), accept)
            .disabled(self.busy)
            .on_click(move |_, window, cx| {
                let core = core.clone();
                let command = command.clone();
                shared::ask_confirm(question.clone(), false, window, cx, move |_, cx| {
                    core.read(cx).dispatch(command.clone());
                });
            })
    }

    fn chat_button(&self) -> Button {
        let ui = self.ui.clone();
        let event = self.event.clone();
        let id = self.match_id.clone();
        self.icon_button(
            "bracket-chat",
            "chat",
            t("tournaments.chat.matchChat"),
            false,
        )
        .tooltip(t("tournaments.chat.matchChatHint"))
        .on_click(move |_, _, cx| {
            let owner = ui.read(cx).owner.clone();
            matches::open_match_chat(&owner, &event, &id, cx);
        })
    }

    fn host_button(&self, title: String) -> Button {
        let core = self.core.clone();
        self.icon_button("bracket-host", "play", t("tournaments.match.host"), false)
            .tooltip(t("tournaments.match.hostHint"))
            .on_click(move |_, _, cx| matches::host_match(&core, title.clone(), cx))
    }

    fn report_button(&self, organiser: bool) -> Button {
        let done = self.entry.status == MatchStatus::Done;
        let key = if self.busy {
            "tournaments.match.reporting"
        } else if !organiser {
            "tournaments.match.submitScore"
        } else if done {
            "tournaments.match.correct"
        } else {
            "tournaments.match.report"
        };
        let core = self.core.clone();
        let event = self.event.clone();
        let entry = self.entry.clone();
        // Correcting a finished match is not the next step; reporting is.
        self.icon_button(
            "bracket-report",
            if organiser && done { "edit" } else { "flag" },
            t(key),
            !(organiser && done),
        )
        .disabled(self.busy)
        .on_click(move |_, window, cx| {
            matches::open_report(
                core.clone(),
                event.clone(),
                entry.clone(),
                organiser,
                window,
                cx,
            );
        })
    }

    fn veto_button(&self) -> Button {
        let tools = self.clone();
        let label = t("tournaments.veto.open");
        let due = self.vetoes > 0;
        self.icon_button(
            "bracket-veto",
            "maps",
            t(if due {
                "tournaments.veto.dueHint"
            } else {
                "tournaments.veto.openHint"
            }),
            due,
        )
        .accessibility_label(if due {
            t_count("tournaments.matches.yourVeto", i64::from(self.vetoes))
        } else {
            label.clone()
        })
        .on_click(move |_, window, cx| {
            matches::open_match_dialog(
                tools.core.clone(),
                tools.ui.clone(),
                tools.event.clone(),
                tools.match_id.clone(),
                (label.clone(), true),
                window,
                cx,
            )
        })
    }
}

#[derive(Clone)]
struct TeamPopup {
    name: String,
    seed: i32,
    members: Vec<(String, bool, bool)>,
}

impl TeamPopup {
    fn button(&self, slot: usize, title: String) -> Button {
        let team = self.clone();
        button(("bracket-team", slot), title)
            .ghost()
            .max_w_full()
            .on_click(move |_, window, cx| {
                let team = team.clone();
                window.open_dialog(cx, move |dialog, window, cx| {
                    let colors = crate::theme::tokens(cx);
                    let body = if team.members.is_empty() {
                        muted(t("tournaments.teamPopup.noMembers"), colors)
                    } else {
                        stack(colors).children(team.members.iter().map(
                            |(name, captain, verified)| {
                                actions(colors)
                                    .child(div().child(name.clone()))
                                    .when(*captain, |row| {
                                        row.child(present::badge(
                                            t("tournaments.matches.captain"),
                                            colors.muted,
                                            colors,
                                        ))
                                    })
                                    .when(*verified, |row| {
                                        row.child(present::badge(
                                            t("tournaments.teamPopup.verified"),
                                            colors.muted,
                                            colors,
                                        ))
                                    })
                            },
                        ))
                    };
                    dialog
                        .title(if team.seed > 0 {
                            format!("#{} · {}", team.seed, team.name)
                        } else {
                            team.name.clone()
                        })
                        .width(px(420.).min(window.viewport_size().width - px(32.)))
                        .child(body)
                        .child(
                            button("close-bracket-team", t("common.close"))
                                .on_click(|_, window, cx| window.close_dialog(cx)),
                        )
                });
            })
    }
}

pub(super) fn replay_uid(id: &str) -> Option<i32> {
    id.chars()
        .filter(char::is_ascii_digit)
        .collect::<String>()
        .parse::<i32>()
        .ok()
        .filter(|&uid| uid > 0)
}

pub(super) fn replay_menu(replays: &[(usize, i32)], core: &Entity<Core>) -> Option<AnyElement> {
    let icon = |button: Button| button.icon(IconName::Play).compact().h(px(22.)).ghost();
    let label = |number: usize, uid: i32| {
        t_args(
            "tournaments.bracket.replayGameTitle",
            &[("number", &number.to_string()), ("uid", &uid.to_string())],
        )
    };
    let core = core.clone();
    match replays {
        [] => None,
        &[(number, uid)] => {
            let label = label(number, uid);
            Some(
                icon(button("bracket-replay", ""))
                    .tooltip(label.clone())
                    .accessibility_label(label)
                    .on_click(move |_, _, cx| {
                        core.read(cx).dispatch(ReplayCommand::WatchVault { uid })
                    })
                    .into_any_element(),
            )
        }
        _ => {
            let items: Vec<_> = replays
                .iter()
                .map(|&(number, uid)| (label(number, uid), uid))
                .collect();
            let title = t("tournaments.bracket.replaysTitle");
            Some(
                icon(button("bracket-replay", replays.len().to_string()))
                    .tooltip(title.clone())
                    .accessibility_label(title)
                    .accessible_menu(move |menu, _, _| {
                        items.iter().fold(menu, |menu, (name, uid)| {
                            let core = core.clone();
                            let uid = *uid;
                            menu.item(PopupMenuItem::new(name.clone()).on_click(move |_, _, cx| {
                                core.read(cx).dispatch(ReplayCommand::WatchVault { uid });
                            }))
                        })
                    })
                    .into_any_element(),
            )
        }
    }
}

fn match_tag(entry: &TourneyMatch) -> String {
    match entry.bracket {
        BracketSide::GrandFinal | BracketSide::ThirdPlace => matches::round_label(entry),
        side => {
            let round = if side == BracketSide::Losers {
                numbered("tournaments.bracket.colLbRound", "round", entry.round)
            } else {
                matches::round_label(entry)
            };
            format!("{round} · #{}", entry.index + 1)
        }
    }
}

/// A match's short code as the web and the website write it (`matchLabel`
/// in `matchLabels.ts`): "R2 M1", "WB R1 M3", "LB R2 M1", "D2 R1 M1", the
/// playoff forms of a two-stage Swiss event, "Final" or "Grand final".
pub(super) fn match_label(event: &Tourney, entry: &TourneyMatch) -> String {
    let two_stage = event.bracket_kind == BracketKind::Swiss
        && (event.playoffs.is_some() || event.stage_two_plan.is_some());
    let double = event
        .playoffs
        .as_ref()
        .map(|plan| plan.double)
        .or_else(|| event.stage_two_plan.as_ref().map(|plan| plan.double))
        .unwrap_or_default();
    match entry.bracket {
        BracketSide::GrandFinal => {
            return t(
                if (two_stage && double) || (!two_stage && event.bracket_kind != BracketKind::Swiss)
                {
                    "tournaments.bracket.grandFinal"
                } else {
                    "tournaments.swiss.final"
                },
            );
        }
        BracketSide::ThirdPlace => {
            return t(if two_stage {
                "tournaments.playoffs.thirdLabel"
            } else {
                "tournaments.bracket.thirdPlace"
            });
        }
        _ => {}
    }
    let number = format!("R{} M{}", entry.round, entry.index + 1);
    if two_stage && matches!(entry.bracket, BracketSide::Winners | BracketSide::Losers) {
        let deepest = event
            .matches
            .iter()
            .filter(|held| held.bracket == entry.bracket)
            .map(|held| held.round)
            .max()
            .unwrap_or(0);
        if entry.bracket == BracketSide::Winners && !double && entry.round == deepest {
            return t("tournaments.playoffs.finalLabel");
        }
        let side = if entry.bracket == BracketSide::Losers {
            "LB "
        } else if double {
            "WB "
        } else {
            ""
        };
        return format!("{} {side}{number}", t("tournaments.swiss.playoffs"));
    }
    let division = if entry.division > 0 {
        format!("D{} ", entry.division)
    } else {
        String::new()
    };
    match entry.bracket {
        BracketSide::Decider => format!("{} {}", t("tournaments.bracket.decider"), entry.index + 1),
        BracketSide::QualifierWinners => format!("{division}Q {number}"),
        BracketSide::QualifierLosers => format!("{division}Q LB {number}"),
        BracketSide::Losers => format!("{division}LB {number}"),
        BracketSide::Winners if event.bracket_kind == BracketKind::Double => {
            format!("{division}WB {number}")
        }
        _ => format!("{division}{number}"),
    }
}

pub(super) fn render(
    event: &Tourney,
    entries: &[TourneyMatch],
    only_division: Option<i32>,
    state: &TourneyState,
    d: &DetailContext<'_>,
    organiser: bool,
    cx: &App,
) -> Div {
    let colors = d.colors;
    let divisions: Vec<i32> = only_division.map(|value| vec![value]).unwrap_or_else(|| {
        if event.divisions > 1 {
            (1..=event.divisions).collect()
        } else {
            vec![0]
        }
    });
    let mut body = stack(colors);
    for group in divisions {
        let sides = columns(entries.iter().filter(|entry| {
            !matches!(
                entry.bracket,
                BracketSide::Swiss | BracketSide::FreeForAll | BracketSide::ThirdPlace
            ) && (group == 0 || division(event, entry) == group)
        }));
        if sides.is_empty() {
            continue;
        }
        let has_losers = sides
            .iter()
            .flatten()
            .any(|col| col.side == BracketSide::Losers);
        let mut block = div()
            .id(("bracket-division", group as usize))
            .flex()
            .flex_col()
            .gap(colors.space(2))
            .when(group > 0 && only_division.is_none(), |block| {
                block.child(heading("division-heading", division_label(group)))
            });
        for (index, mut side) in sides.into_iter().enumerate() {
            let deepest = deepest_round(event, &side, has_losers);
            let side_key = side[0].side;
            side.retain(|column| column.matches.iter().any(|entry| !phantom(entry)));
            if side.is_empty() {
                continue;
            }
            let rounds = side.len();
            let real = side
                .iter()
                .flat_map(|column| column.matches.iter())
                .filter(|entry| !phantom(entry))
                .count();
            let pitch = pitches(&side);
            let mut headers = Vec::new();
            let mut cards = Vec::new();
            for col in side {
                let title = column_label(event, col.side, col.round, deepest);
                let current = col
                    .matches
                    .iter()
                    .find(|entry| !phantom(entry) && event.may_set_match_best_of(entry));
                let best_of = current.unwrap_or(&col.matches[0]).best_of;
                let mut header = actions(colors)
                    .w_full()
                    .flex_nowrap()
                    .gap(colors.space(1))
                    .child(
                        heading("column-title", title.to_uppercase())
                            .min_w_0()
                            .flex_1()
                            .truncate()
                            .text_size(px(11.)),
                    );
                if organiser
                    && current.is_some()
                    && event.may_set_round_best_of(col.side, col.round)
                {
                    header = header.child(pools::best_of(
                        event,
                        best_of,
                        |best_of| TourneyAdmin::RoundBestOf {
                            bracket: col.side,
                            round: col.round,
                            best_of,
                            division: (group > 0).then_some(group),
                        },
                        !ready_write(state),
                        d,
                    ));
                } else {
                    header = header.child(
                        muted(
                            numbered("tournaments.matches.bestOf", "count", best_of),
                            colors,
                        )
                        .flex_none()
                        .text_size(px(11.)),
                    );
                }
                headers.push(header.child(pools::round_tools(
                    event,
                    (col.side, col.round),
                    &title,
                    best_of,
                    state,
                    d,
                    organiser,
                )));
                cards.push(
                    col.matches
                        .into_iter()
                        .map(|entry| Card::for_match(event, entry, state, d))
                        .collect(),
                );
            }
            let extra = (side_key == BracketSide::Winners && group == 0)
                .then(|| event.third_place_match())
                .flatten()
                .filter(|entry| !phantom(entry))
                .map(|entry| {
                    let title = t("tournaments.bracket.colThirdPlace");
                    stack(colors)
                        .gap(colors.space(1))
                        .child(heading("third-place", title.clone()))
                        .child(pools::round_tools(
                            event,
                            (entry.bracket, entry.round),
                            &title,
                            entry.best_of,
                            state,
                            d,
                            organiser,
                        ))
                        .child(Card::for_match(event, entry, state, d).render(
                            card_width(column_width(organiser), 1),
                            colors,
                            cx,
                        ))
                });
            let has_third = extra.is_some();
            let side_heading = match side_key {
                BracketSide::Winners if has_losers => Some("tournaments.bracket.winners"),
                BracketSide::Losers => Some("tournaments.bracket.losers"),
                BracketSide::QualifierWinners => Some("tournaments.bracket.qualifierWinners"),
                BracketSide::QualifierLosers => Some("tournaments.bracket.qualifierLosers"),
                _ => None,
            };
            let key = format!("{group}:{index}");
            block = block
                .child(
                    actions(colors)
                        .children(side_heading.map(|key| heading(key, t(key)).text_size(px(15.))))
                        .child(
                            muted(
                                format!(
                                    "{} · {}",
                                    t_count("tournaments.bracket.roundCount", rounds as i64),
                                    t_count(
                                        "tournaments.bracket.matchCount",
                                        (real + usize::from(has_third)) as i64
                                    )
                                ),
                                colors,
                            )
                            .text_size(px(12.)),
                        ),
                )
                .child(board(
                    key,
                    column_width(organiser),
                    headers,
                    cards,
                    pitch,
                    extra,
                    d,
                    cx,
                ));
        }
        body = body.child(block);
    }
    let change = organiser
        .then(|| {
            if event.may_remove_third_place() {
                Some((
                    false,
                    "tournaments.bracket.removeThirdPlace",
                    "tournaments.bracket.removeThirdPlaceHint",
                ))
            } else if event.may_add_third_place() {
                // A semi-final already played sends its loser straight in.
                let deepest = event
                    .matches
                    .iter()
                    .filter(|entry| entry.bracket == BracketSide::Winners)
                    .map(|entry| entry.round)
                    .max()
                    .unwrap_or(0);
                let semi_played = event.matches.iter().any(|entry| {
                    entry.bracket == BracketSide::Winners
                        && entry.round == deepest - 1
                        && entry.status == MatchStatus::Done
                });
                Some((
                    true,
                    "tournaments.bracket.addThirdPlace",
                    if semi_played {
                        "tournaments.bracket.addThirdPlaceHintPlayed"
                    } else {
                        "tournaments.bracket.addThirdPlaceHint"
                    },
                ))
            } else {
                None
            }
        })
        .flatten();
    stack(colors)
        .children(change.map(|(on, label, hint)| {
            let note = t(hint);
            actions(colors)
                .child(confirm(
                    "third-place-control",
                    label,
                    note.clone(),
                    admin(event, TourneyAdmin::ThirdPlace { on }),
                    !ready_write(state),
                    d.core,
                ))
                .child(muted(note, colors).min_w(px(220.)).flex_1())
        }))
        .child(body)
}

#[derive(Clone, Copy)]
struct Segment {
    x: f32,
    y: f32,
    width: f32,
    height: f32,
}

struct Band {
    cards: Vec<(usize, f32, Card)>,
    lines: Vec<Segment>,
}

#[allow(clippy::too_many_arguments)]
pub(super) fn board(
    key: String,
    column_width: f32,
    headers: Vec<Div>,
    columns: Vec<Vec<Card>>,
    pitch: Vec<f32>,
    extra: Option<Div>,
    d: &DetailContext<'_>,
    cx: &App,
) -> Div {
    let colors = d.colors;
    let column_count = columns.len();
    let width = column_count as f32 * column_width;
    let mut spots = BTreeMap::new();
    let mut bands = Vec::new();
    let mut edges = Vec::new();
    for (column, cards) in columns.into_iter().enumerate() {
        for (index, card) in cards.into_iter().enumerate() {
            let center = PITCH * pitch[column] * (index as f32 + 0.5);
            let top = center - CARD_HEIGHT / 2.;
            let band = (top / PITCH).floor() as usize;
            while bands.len() <= band + 1 {
                bands.push(Band {
                    cards: Vec::new(),
                    lines: Vec::new(),
                });
            }
            if card.hidden {
                continue;
            }
            spots.insert(card.id.clone(), (column, center));
            if let Some(target) = card.winner_to.clone() {
                let from = top
                    + card
                        .winner_slot
                        .map_or(PAIR_CENTER, |slot| ROW_CENTERS[slot]);
                edges.push((column, from, target));
            }
            bands[band]
                .cards
                .push((column, top - band as f32 * PITCH, card));
        }
    }
    if bands.last().is_some_and(|band| band.cards.is_empty()) {
        // A card centered on a band boundary may use the trailing band's space.
        let overflows = bands.iter().rev().nth(1).is_some_and(|band| {
            band.cards
                .iter()
                .any(|(_, top, _)| top + CARD_HEIGHT > PITCH)
        });
        if !overflows {
            bands.pop();
        }
    }
    for (column, from, target) in edges {
        let Some(&(next, center)) = spots.get(&target) else {
            continue;
        };
        if next != column + 1 {
            continue;
        }
        let to = center - CARD_HEIGHT / 2. + PAIR_CENTER;
        let x = column_width * (column + 1) as f32 - COLUMN_PAD;
        let end = column_width * next as f32 + inset(next);
        let middle = (x + end) / 2.;
        let from_band = (from / PITCH) as usize;
        let to_band = (to / PITCH) as usize;
        bands[from_band].lines.push(Segment {
            x,
            y: from % PITCH,
            width: middle - x,
            height: 1.,
        });
        bands[to_band].lines.push(Segment {
            x: middle,
            y: to % PITCH,
            width: end - middle,
            height: 1.,
        });
        for (index, band) in bands
            .iter_mut()
            .enumerate()
            .take(from_band.max(to_band) + 1)
            .skip(from_band.min(to_band))
        {
            let start = index as f32 * PITCH;
            let low = from.min(to).max(start);
            let high = from.max(to).min(start + PITCH);
            if high > low {
                band.lines.push(Segment {
                    x: middle,
                    y: low - start,
                    width: 1.,
                    height: high - low,
                });
            }
        }
    }
    let len = bands.len();
    let bands = Rc::new(bands);
    let palette = colors.clone();
    let list = d.ui.read(cx).bracket.list(&key, len);
    div().min_w_0().max_w_full().child(
        div()
            .id((ElementId::from("bracket-scroll"), SharedString::from(key)))
            .min_w_0()
            .max_w_full()
            .w(px(width + 2.))
            .border_1()
            .border_color(colors.border)
            .rounded(colors.radius("lg"))
            .overflow_x_scrollbar()
            .bg(colors.bg)
            .child(
                div()
                    .relative()
                    .w(px(width))
                    .flex_none()
                    .flex()
                    .flex_col()
                    .children((1..column_count).step_by(2).map(|column| {
                        div()
                            .absolute()
                            .top_0()
                            .bottom_0()
                            .left(px(column as f32 * column_width))
                            .w(px(column_width))
                            .bg(colors.surface_raised.opacity(0.40))
                    }))
                    .child(div().flex().children(headers.into_iter().enumerate().map(
                        |(index, header)| {
                            div()
                                .id(("column-head", index))
                                .w(px(column_width))
                                .min_h(px(44.))
                                .flex()
                                .items_center()
                                .flex_none()
                                .pl(px(inset(index)))
                                .pr(px(COLUMN_PAD))
                                .border_b_1()
                                .border_color(colors.border)
                                .when(index > 0, |head| head.border_l_1())
                                .child(header)
                        },
                    )))
                    .child(
                        list_element(list, bands, palette, column_width)
                            .h(px((len as f32 * PITCH).min(640.))),
                    )
                    .children(extra.map(|extra| {
                        div()
                            .flex()
                            .justify_end()
                            .pr(px(14.))
                            .pb(colors.space(3))
                            .child(div().w(px(card_width(column_width, 1))).child(extra))
                    })),
            ),
    )
}

fn list_element(
    state: ListState,
    bands: Rc<Vec<Band>>,
    colors: Tokens,
    column_width: f32,
) -> impl IntoElement + Styled {
    list(state, move |index, _, cx| {
        let band = &bands[index];
        let lines = band.lines.clone();
        let color = colors.border_strong;
        div()
            .relative()
            .h(px(PITCH))
            .w_full()
            .flex_none()
            .child(
                canvas(
                    |_, _, _| (),
                    move |bounds, _, window, _| {
                        for line in &lines {
                            window.paint_quad(fill(
                                Bounds::new(
                                    bounds.origin + point(px(line.x), px(line.y)),
                                    size(px(line.width), px(line.height)),
                                ),
                                color,
                            ));
                        }
                    },
                )
                .absolute()
                .size_full(),
            )
            .children(band.cards.iter().map(|(column, top, card)| {
                div()
                    .absolute()
                    .left(px(*column as f32 * column_width + inset(*column)))
                    .top(px(*top))
                    .child(card.render(card_width(column_width, *column), &colors, cx))
            }))
            .into_any_element()
    })
}
