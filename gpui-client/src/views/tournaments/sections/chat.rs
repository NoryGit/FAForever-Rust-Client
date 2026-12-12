use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use faf_domain::state::tourney::{
    ChatPost, ChatRoom, RoomBadge, TourneyAction, TourneyLoadStatus, TourneyStatus,
};
use faf_domain::state::{JoinState, ReplayStatus};
use gpui_kit::base::SelectableText;
use gpui_kit::component::button::ButtonVariants;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{IconName, Selectable};

use super::super::super::chrome::failure_text;
use super::*;
use crate::i18n::{t_args, t_count};
use crate::tab_keys::tab_key_target;
use crate::theme::tokens;

#[derive(Default)]
struct Draft {
    text: String,
    reply: Option<(String, String, String)>,
}

struct RoomSnapshot {
    rooms: Vec<ChatRoom>,
    active: Option<ChatRoom>,
    posts: Rc<Vec<ChatPost>>,
    completed: usize,
    completed_attention: bool,
    organisers: Vec<String>,
    contact: Vec<String>,
    prestart: bool,
    organiser: bool,
    viewer: String,
    can_post: bool,
    muted: bool,
    locked: bool,
    busy: bool,
    status: TourneyLoadStatus,
    pinned: Option<String>,
    suggestions: Vec<String>,
}

pub(super) struct Room {
    core: Entity<Core>,
    owner: WeakEntity<TournamentsView>,
    event: String,
    pinned: bool,
    show_completed: bool,
    room: Option<String>,
    initially_opened: bool,
    drafts: HashMap<String, Draft>,
    input: Option<Entity<InputState>>,
    search_input: Option<Entity<InputState>>,
    _input_events: Vec<Subscription>,
    search: bool,
    search_index: usize,
    tail: ListState,
    posts: Rc<Vec<ChatPost>>,
    sending: bool,
    /// One focus handle per room tab, so arrow keys can move between them.
    room_focus: HashMap<String, FocusHandle>,
}

impl Room {
    pub(super) fn new(
        core: Entity<Core>,
        owner: WeakEntity<TournamentsView>,
        event: String,
        pinned: bool,
    ) -> Self {
        Self {
            core,
            owner,
            event,
            pinned,
            show_completed: false,
            room: None,
            initially_opened: false,
            drafts: HashMap::new(),
            input: None,
            search_input: None,
            _input_events: Vec::new(),
            search: false,
            search_index: 0,
            tail: ListState::new(0, ListAlignment::Bottom, px(360.)),
            posts: Rc::default(),
            sending: false,
            room_focus: HashMap::new(),
        }
    }

    fn snapshot(&self, cx: &App) -> Option<RoomSnapshot> {
        let player_view = self
            .owner
            .upgrade()
            .is_some_and(|owner| owner.read(cx).display.player_view);
        self.core.read(cx).read(|app| {
            let state = &app.tourney;
            let event = state.open_event().filter(|event| event.id == self.event)?;
            let room_id = if self.pinned {
                &state.pinned_room_id
            } else {
                &state.open_room_id
            };
            let active = state
                .chat_rooms
                .iter()
                .find(|room| Some(&room.id) == room_id.as_ref())
                .cloned();
            let (open, completed) = state.chat_groups();
            let count = completed.len();
            let rooms =
                if self.pinned {
                    Vec::new()
                } else {
                    open.into_iter()
                        .chain(completed.into_iter().filter(|room| {
                            self.show_completed || Some(&room.id) == room_id.as_ref()
                        }))
                        .cloned()
                        .collect()
                };
            let organiser = event.viewer.organiser && !player_view;
            let changing_room =
                self.room.as_deref() != active.as_ref().map(|room| room.id.as_str());
            // A room switch can restore a draft with an active mention.
            let suggestions = if changing_room
                || self
                    .input
                    .as_ref()
                    .is_some_and(|input| input.read(cx).value().contains('@'))
            {
                let mut suggestions = event
                    .players
                    .iter()
                    .map(|p| p.name.clone())
                    .chain(event.organisers.iter().cloned())
                    .collect::<Vec<_>>();
                suggestions.sort_unstable_by_key(|name| name.to_lowercase());
                suggestions.dedup_by(|a, b| a.eq_ignore_ascii_case(b));
                if organiser {
                    suggestions.insert(0, "everyone".into());
                }
                suggestions
            } else {
                Vec::new()
            };
            let posts = if self.pinned {
                &state.pinned_posts
            } else {
                &state.chat_posts
            };
            Some(RoomSnapshot {
                rooms,
                active,
                posts: if self.posts.as_ref() == posts {
                    self.posts.clone()
                } else {
                    Rc::new(posts.clone())
                },
                completed: count,
                completed_attention: state.completed_wants_attention(),
                organisers: if self.pinned {
                    Vec::new()
                } else {
                    event.organisers.clone()
                },
                contact: if self.pinned {
                    Vec::new()
                } else {
                    event.organiser_discords.clone()
                },
                prestart: event.status == TourneyStatus::Signup,
                organiser,
                viewer: event.viewer.faf_name.clone(),
                can_post: event.may_post_chat(),
                muted: event.chat_muted_me,
                locked: event.chat_locked,
                busy: !ready_write(state),
                status: if self.pinned {
                    TourneyLoadStatus::Ready
                } else {
                    state.chat_status.clone()
                },
                pinned: state.pinned_room_id.clone(),
                suggestions,
            })
        })
    }

    fn mount_fields(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.input.is_some() {
            return;
        }
        let input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(t("tournaments.chat.placeholder"))
                .validate(|text, _| text.encode_utf16().count() <= 500)
        });
        let composer = cx.subscribe_in(
            &input,
            window,
            |this, input, event, window, cx| match event {
                InputEvent::Change => {
                    if let Some(room) = &this.room {
                        this.drafts.entry(room.clone()).or_default().text =
                            input.read(cx).value().to_string();
                    }
                    cx.notify();
                }
                InputEvent::PressEnter { .. }
                    if input.update(cx, |input, cx| {
                        input.marked_text_range(window, cx).is_none()
                    }) =>
                {
                    this.send(false, window, cx);
                }
                _ => {}
            },
        );
        let search_input =
            cx.new(|cx| InputState::new(window, cx).placeholder(t("chat.search.placeholder")));
        let search = cx.subscribe_in(&search_input, window, |this, _, event, _, cx| {
            if matches!(event, InputEvent::Change) {
                this.search_index = 0;
                this.reveal_search(cx);
            } else if matches!(event, InputEvent::PressEnter { .. }) {
                this.step_search(1, cx);
            }
        });
        self.input = Some(input);
        self.search_input = Some(search_input);
        self._input_events = vec![composer, search];
    }

    fn send(&mut self, ping: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(room_id) = self.room.clone() else {
            return;
        };
        if self.sending {
            return;
        }
        let allowed = self.core.read(cx).read(|app| {
            let s = &app.tourney;
            !matches!(
                app.lobby.join,
                JoinState::InGame | JoinState::Launched { .. }
            ) && !matches!(app.replays.status, ReplayStatus::Playing { .. })
                && ready_write(s)
                && s.open_event()
                    .is_some_and(|e| e.id == self.event && e.may_post_chat())
                && (if self.pinned {
                    &s.pinned_room_id
                } else {
                    &s.open_room_id
                })
                .as_ref()
                    == Some(&room_id)
                && s.chat_rooms.iter().any(|r| r.id == room_id && !r.done)
        });
        if !allowed {
            return;
        }
        let Some(input) = &self.input else {
            return;
        };
        let text = input.read(cx).value().to_string();
        let trimmed = text.trim();
        let body = if ping && trimmed.is_empty() {
            "!organizer".into()
        } else if ping {
            format!("!organizer {trimmed}")
        } else {
            trimmed.to_string()
        };
        if body.is_empty() || body.encode_utf16().count() > 500 {
            return;
        }
        let reply = self
            .drafts
            .get(&room_id)
            .and_then(|draft| draft.reply.clone());
        let command = TourneyWrite::PostChat {
            tournament_id: self.event.clone(),
            room_id: room_id.clone(),
            body,
            reply_to: reply.as_ref().map(|(id, _, _)| id.clone()),
        };
        let response = self.core.read(cx).dispatch_and_wait(command);
        self.sending = true;
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let returned = response.await.is_ok();
            let _ = this.update_in(cx, |this, window, cx| {
                this.sending = false;
                let failed = this.core.read(cx).read(|app| app.tourney.action_error.as_ref().is_some_and(|error| {
                    matches!(&error.action, TourneyAction::PostingChat { room_id: id } if *id == room_id)
                }));
                if returned && !failed {
                    let draft = this.drafts.entry(room_id.clone()).or_default();
                    let current = this.room.as_ref() == Some(&room_id);
                    let same_text = if current {
                        this.input.as_ref().is_some_and(|input| input.read(cx).value().as_ref() == text)
                    } else { draft.text == text };
                    if same_text {
                        draft.text.clear();
                        if current {
                            if let Some(input) = &this.input {
                                input.update(cx, |input, cx| input.set_value("", window, cx));
                            }
                        }
                    }
                    if draft.reply == reply { draft.reply = None; }
                }
                cx.notify();
            });
        }).detach();
    }

    fn set_room(&mut self, id: Option<&str>, window: &mut Window, cx: &mut Context<Self>) {
        if self.room.as_deref() == id {
            return;
        }
        if let (Some(room), Some(input)) = (&self.room, &self.input) {
            self.drafts.entry(room.clone()).or_default().text = input.read(cx).value().to_string();
        }
        self.room = id.map(str::to_owned);
        let value = id
            .and_then(|id| self.drafts.get(id))
            .map(|draft| draft.text.clone())
            .unwrap_or_default();
        if let Some(input) = &self.input {
            input.update(cx, |input, cx| input.set_value(value, window, cx));
        }
        if let Some(input) = &self.search_input {
            input.update(cx, |input, cx| input.set_value("", window, cx));
        }
        self.search_index = 0;
        self.tail.reset(0);
        self.tail.scroll_to_end();
        self.posts = Rc::default();
    }

    fn query(&self, cx: &App) -> String {
        self.search_input
            .as_ref()
            .map_or_else(String::new, |input| {
                input.read(cx).value().trim().to_lowercase()
            })
    }

    fn found(&self, cx: &App) -> Vec<usize> {
        let query = self.query(cx);
        if !self.search || query.is_empty() {
            return Vec::new();
        }
        self.posts
            .iter()
            .enumerate()
            .filter_map(|(i, post)| {
                (post.body.to_lowercase().contains(&query)
                    || post.author.to_lowercase().contains(&query))
                .then_some(i)
            })
            .collect()
    }

    fn reveal_search(&self, cx: &mut Context<Self>) {
        if let Some(&index) = self.found(cx).get(self.search_index) {
            self.tail.scroll_to_reveal_item(index);
        }
        cx.notify();
    }

    fn step_search(&mut self, delta: isize, cx: &mut Context<Self>) {
        let len = self.found(cx).len() as isize;
        if len > 0 {
            self.search_index = (self.search_index as isize + delta).rem_euclid(len) as usize;
            self.reveal_search(cx);
        }
    }

    fn toggle_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.search = !self.search;
        if self.search {
            if let Some(input) = &self.search_input {
                input.update(cx, |input, cx| input.focus(window, cx));
            }
        }
        cx.notify();
    }

    fn read(&self, command: TourneyRead, cx: &App) {
        self.core.read(cx).dispatch(command);
    }
}

pub(super) fn paused(state: &faf_domain::state::AppState) -> bool {
    matches!(
        state.lobby.join,
        JoinState::InGame | JoinState::Launched { .. }
    ) || matches!(state.replays.status, ReplayStatus::Playing { .. })
}

impl Render for Room {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = tokens(cx).clone();
        let mut body = stack(&colors).id(if self.pinned {
            "tourney-pinned-chat"
        } else {
            "tourney-main-chat"
        });
        let Some(room) = self.snapshot(cx) else {
            return body;
        };
        self.mount_fields(window, cx);
        self.set_room(
            room.active.as_ref().map(|room| room.id.as_str()),
            window,
            cx,
        );
        if !Rc::ptr_eq(&self.posts, &room.posts) {
            splice_posts(&self.tail, &self.posts, &room.posts);
            self.posts = room.posts.clone();
        }

        if !self.pinned {
            let room_focus: Rc<Vec<FocusHandle>> = Rc::new(
                room.rooms
                    .iter()
                    .map(|tab| match self.room_focus.get(&tab.id) {
                        Some(focus) => focus.clone(),
                        None => self
                            .room_focus
                            .entry(tab.id.clone())
                            .or_insert_with(|| cx.focus_handle())
                            .clone(),
                    })
                    .collect(),
            );
            // Rooms that went away leave handles behind; only then is there
            // anything to drop, so the check stays out of the usual render.
            if self.room_focus.len() > room.rooms.len() {
                let open: HashSet<&str> = room.rooms.iter().map(|tab| tab.id.as_str()).collect();
                self.room_focus.retain(|id, _| open.contains(id.as_str()));
            }
            let room_ids: Rc<Vec<String>> =
                Rc::new(room.rooms.iter().map(|tab| tab.id.clone()).collect());
            // One Tab stop for the strip: the open room, else the first.
            let tab_stop = room_ids
                .iter()
                .position(|id| self.room.as_ref() == Some(id))
                .unwrap_or(0);
            if !self.initially_opened
                && room.active.is_none()
                && room.rooms.iter().any(|r| r.id == "global")
            {
                self.initially_opened = true;
                let core = self.core.clone();
                let event = self.event.clone();
                window.defer(cx, move |_, cx| {
                    let should_open = core.read(cx).read(|s| {
                        s.tourney.selected_id.as_deref() == Some(event.as_str())
                            && s.tourney.open_room_id.is_none()
                    });
                    if should_open {
                        core.read(cx).dispatch(TourneyRead::OpenRoom {
                            tournament_id: event,
                            room_id: "global".into(),
                        });
                    }
                });
            }
            body = body.child(
                actions(&colors)
                    .id("room-tabs")
                    .role(Role::TabList)
                    .aria_label(t("tournaments.chat.roomsAria"))
                    .children(room.rooms.iter().enumerate().map(|(index, tab)| {
                        let label = match tab.badge() {
                            RoomBadge::Mentioned => format!("{} · @", tab.name),
                            RoomBadge::Unread => format!("{} · {}", tab.name, tab.unread),
                            RoomBadge::None => tab.name.clone(),
                        };
                        let room_id = tab.id.clone();
                        button(
                            (ElementId::from("room"), SharedString::from(room_id.clone())),
                            label,
                        )
                        .when(tab.needs_organiser && room.organiser, |b| {
                            b.icon(IconName::Bell)
                                .tooltip(t("tournaments.chat.needsOrganiser"))
                        })
                        .when(
                            matches!(tab.badge(), RoomBadge::Mentioned)
                                && !(tab.needs_organiser && room.organiser),
                            |b| b.tooltip(t("tournaments.chat.mentioned")),
                        )
                        .selected(self.room.as_ref() == Some(&room_id))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.read(
                                TourneyRead::OpenRoom {
                                    tournament_id: this.event.clone(),
                                    room_id: room_id.clone(),
                                },
                                cx,
                            )
                        }))
                        .track_focus(&room_focus[index])
                        .tab_stop(index == tab_stop)
                        .on_key_down({
                            let room_focus = room_focus.clone();
                            let room_ids = room_ids.clone();
                            cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                                let Some(next) = tab_key_target(event, index, room_ids.len())
                                else {
                                    return;
                                };
                                room_focus[next].focus(window, cx);
                                this.read(
                                    TourneyRead::OpenRoom {
                                        tournament_id: this.event.clone(),
                                        room_id: room_ids[next].clone(),
                                    },
                                    cx,
                                );
                                cx.stop_propagation();
                            })
                        })
                    }))
                    .when(room.completed > 0, |p| {
                        let mut label =
                            t_count("tournaments.chat.completed", room.completed as i64);
                        if room.completed_attention && !self.show_completed {
                            label.push_str(" · !");
                        }
                        p.child(
                            button("tourney-completed-rooms", label)
                                .selected(self.show_completed)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.show_completed = !this.show_completed;
                                    cx.notify();
                                })),
                        )
                    }),
            );
        }

        let Some(active) = &room.active else {
            let empty = t(if room.rooms.is_empty() {
                "tournaments.chat.none"
            } else {
                "tournaments.chat.pickRoom"
            });
            return body.child(muted(empty, &colors));
        };
        let active_id = active.id.clone();
        let pinned = room.pinned.as_ref() == Some(&active_id);
        let audience = if self.pinned {
            None
        } else if active.id == "global" {
            Some("tournaments.chat.audienceGlobal")
        } else if active.id.starts_with("match:") {
            Some("tournaments.chat.matchChatHint")
        } else {
            None
        };
        let mut body = body.min_w_0().flex_1().child(
            actions(&colors)
                .when(self.pinned, |bar| {
                    bar.child(muted(t("tournaments.chat.pinnedLabel"), &colors))
                        .child(heading("tourney-room-title", active.name.clone()).flex_1())
                })
                .when(!self.pinned, |bar| {
                    bar.child(
                        div().flex_1().min_w_0().children(
                            audience.map(|key| muted(t(key), &colors).text_size(px(12.))),
                        ),
                    )
                })
                .when(!self.pinned && pinned, |bar| {
                    bar.child(muted(t("tournaments.chat.pinnedRight"), &colors))
                })
                .when(self.pinned, |bar| {
                    bar.child(
                        button("open-pinned-in-tab", t("tournaments.chat.pinOpenInTab")).on_click(
                            cx.listener({
                                let id = active_id.clone();
                                move |this, _, _, cx| {
                                    let command = TourneyRead::OpenRoom {
                                        tournament_id: this.event.clone(),
                                        room_id: id.clone(),
                                    };
                                    let _ = this.owner.update(cx, |view, cx| {
                                        view.frame.open_section(Section::Chat);
                                        view.dispatch(command, cx);
                                        cx.notify();
                                    });
                                }
                            }),
                        ),
                    )
                })
                .child(
                    button("tourney-chat-find", t("chat.search.open"))
                        .icon(crate::theme::icon("search").size(px(14.)))
                        .selected(self.search)
                        .on_click(
                            cx.listener(|this, _, window, cx| this.toggle_search(window, cx)),
                        ),
                )
                .when(!active.done || pinned, |bar| {
                    bar.child(
                        button(
                            "pin-room",
                            t(if pinned {
                                "tournaments.chat.unpin"
                            } else {
                                "tournaments.chat.pinRight"
                            }),
                        )
                        .tooltip(t(if pinned {
                            "tournaments.chat.pinClose"
                        } else {
                            "tournaments.chat.pinHint"
                        }))
                        .accessibility_label(t(if pinned {
                            "tournaments.chat.pinClose"
                        } else {
                            "tournaments.chat.pin"
                        }))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.read(
                                TourneyRead::PinRoom {
                                    tournament_id: this.event.clone(),
                                    room_id: (!pinned).then(|| active_id.clone()),
                                },
                                cx,
                            )
                        })),
                    )
                }),
        );
        if let TourneyLoadStatus::Failed { reason, kind } = &room.status {
            let room_id = active.id.clone();
            body = body.child(
                actions(&colors)
                    .child(
                        div()
                            .text_color(colors.color("error-text"))
                            .child(failure_text(reason, *kind)),
                    )
                    .child(
                        button("retry-chat", t("common.retry")).on_click(cx.listener(
                            move |this, _, _, cx| {
                                this.read(
                                    TourneyRead::OpenRoom {
                                        tournament_id: this.event.clone(),
                                        room_id: room_id.clone(),
                                    },
                                    cx,
                                );
                            },
                        )),
                    ),
            );
        }
        let found = self.found(cx);
        if self.search {
            if let Some(input) = &self.search_input {
                let counter = if found.is_empty() {
                    t("chat.search.noMatches")
                } else {
                    t_args(
                        "chat.search.counter",
                        &[
                            (
                                "current",
                                &(self.search_index.min(found.len() - 1) + 1).to_string(),
                            ),
                            ("total", &found.len().to_string()),
                        ],
                    )
                };
                body = body.child(
                    actions(&colors)
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(100.))
                                .child(Input::new(input).aria_label(t("chat.search.placeholder"))),
                        )
                        .child(muted(counter, &colors))
                        .child(
                            button("previous-chat-match", t("chat.search.previous"))
                                .icon(IconName::ChevronUp)
                                .disabled(found.is_empty())
                                .on_click(cx.listener(|this, _, _, cx| this.step_search(-1, cx))),
                        )
                        .child(
                            button("next-chat-match", t("chat.search.next"))
                                .icon(IconName::ChevronDown)
                                .disabled(found.is_empty())
                                .on_click(cx.listener(|this, _, _, cx| this.step_search(1, cx))),
                        ),
                );
            }
        }
        let can_post = room.can_post && !active.done;
        if self.posts.is_empty() {
            body = body.child(
                div()
                    .flex()
                    .items_center()
                    .justify_center()
                    .h(self.log_height(window))
                    .rounded(colors.radius("md"))
                    .border_1()
                    .border_color(colors.border)
                    .bg(colors.surface)
                    .child(muted(
                        t(if matches!(room.status, TourneyLoadStatus::Loading) {
                            "tournaments.chat.loading"
                        } else {
                            "tournaments.chat.empty"
                        }),
                        &colors,
                    )),
            );
        } else {
            body = body.child(self.log(active, &room, &found, &colors, window, cx));
        }
        if can_post {
            body = body.child(self.composer(active, &room, &colors, cx));
        } else if room.muted || room.locked {
            body = body.child(muted(
                t(if room.muted {
                    "tournaments.chat.muted"
                } else {
                    "tournaments.chat.locked"
                }),
                &colors,
            ));
        }
        let side_by_side = window.viewport_size().width > px(900.);
        let roster = (!self.pinned).then(|| {
            panel(&colors)
                .p_0()
                .rounded(colors.radius("lg"))
                .when(side_by_side, |panel| panel.w(px(240.)).flex_none())
                .child(
                    stack(&colors)
                        .gap(colors.space(2))
                        .p(colors.space(3))
                        .flex_1()
                        .child(
                            actions(&colors)
                                .child(
                                    heading(
                                        "tourney-chat-organisers",
                                        t("tournaments.chat.organisersTitle"),
                                    )
                                    .flex_1()
                                    .text_size(px(12.))
                                    .text_color(colors.muted),
                                )
                                .child(
                                    muted(room.organisers.len().to_string(), &colors)
                                        .text_size(px(11.)),
                                ),
                        )
                        .children(room.organisers.iter().enumerate().map(|(i, name)| {
                            shared::entrant_name(
                                ("tourney-chat-organiser", i),
                                name,
                                None,
                                None,
                                &self.core,
                                cx,
                            )
                        })),
                )
                .child(
                    stack(&colors)
                        .gap(colors.space(2))
                        .p(colors.space(3))
                        .border_t_1()
                        .border_color(colors.border)
                        .text_size(px(12.))
                        .line_height(px(17.))
                        .when(room.prestart, |p| {
                            p.child(muted(
                                format!(
                                    "{} {}",
                                    t("tournaments.chat.prestartTitle"),
                                    t("tournaments.chat.prestartBody")
                                ),
                                &colors,
                            ))
                        })
                        .when(room.prestart && !room.contact.is_empty(), |p| {
                            p.child(muted(
                                t_args(
                                    "tournaments.chat.prestartDiscord",
                                    &[("handles", &room.contact.join(", "))],
                                ),
                                &colors,
                            ))
                        })
                        .child(muted(t("tournaments.chat.organisersHint"), &colors)),
                )
        });
        div()
            .id("tourney-chat-layout")
            .flex()
            .gap(colors.space(3))
            .when(!side_by_side || self.pinned, |columns| columns.flex_col())
            .child(body)
            .children(roster)
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                let find = event.keystroke.modifiers.control
                    && event.keystroke.key.eq_ignore_ascii_case("f");
                if find || (this.search && event.keystroke.key == "escape") {
                    this.toggle_search(window, cx);
                    cx.stop_propagation();
                }
            }))
    }
}

impl Room {
    fn log_height(&self, window: &Window) -> Pixels {
        let viewport = window.viewport_size().height;
        if self.pinned {
            (viewport - px(620.)).clamp(px(144.), px(285.))
        } else {
            (viewport - px(645.)).clamp(px(180.), px(520.))
        }
    }

    fn composer(
        &self,
        active: &ChatRoom,
        room: &RoomSnapshot,
        colors: &Tokens,
        cx: &Context<Self>,
    ) -> Div {
        let Some(input) = &self.input else {
            return stack(colors);
        };
        let text = input.read(cx).value();
        let busy = room.busy || self.sending;
        let label = t_args(
            if room.organiser {
                "tournaments.chat.placeholderOrganiser"
            } else {
                "tournaments.chat.placeholderPlayer"
            },
            &[("room", &active.name)],
        );
        let suggestions = text.rsplit_once('@').and_then(|(prefix, query)| {
            if !query.chars().any(char::is_whitespace)
                && (prefix.is_empty() || prefix.ends_with(char::is_whitespace))
            {
                Some((prefix, query.to_lowercase()))
            } else {
                None
            }
        });
        stack(colors)
            .children(
                self.drafts
                    .get(&active.id)
                    .and_then(|draft| draft.reply.as_ref())
                    .map(|(_, author, body)| {
                        actions(colors)
                            .child(muted(t("tournaments.chat.replyingTo"), colors))
                            .child(
                                div()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(author.clone()),
                            )
                            .child(div().flex_1().truncate().child(body.clone()))
                            .child(
                                button("cancel-reply", t("tournaments.chat.cancelReply")).on_click(
                                    cx.listener(|this, _, _, cx| {
                                        if let Some(draft) = this
                                            .room
                                            .as_ref()
                                            .and_then(|room| this.drafts.get_mut(room))
                                        {
                                            draft.reply = None;
                                        }
                                        cx.notify();
                                    }),
                                ),
                            )
                    }),
            )
            .child(
                actions(colors)
                    .child(
                        div()
                            .id("tourney-chat-composer")
                            .flex_1()
                            .min_w(px(124.))
                            .tooltip(|window, cx| {
                                gpui_kit::component::tooltip::Tooltip::new(t(
                                    "tournaments.chat.commands",
                                ))
                                .build(window, cx)
                            })
                            .child(Input::new(input).aria_label(label)),
                    )
                    .when(!room.organiser, |p| {
                        p.child(
                            button("tourney-chat-ping", t("tournaments.chat.ping"))
                                .icon(IconName::Bell)
                                .tooltip(format!(
                                    "{}. {}",
                                    t("tournaments.chat.ping"),
                                    t("tournaments.chat.pingHint")
                                ))
                                .disabled(busy || text.trim().encode_utf16().count() + 11 > 500)
                                .on_click(
                                    cx.listener(|this, _, window, cx| this.send(true, window, cx)),
                                ),
                        )
                    })
                    .child(
                        button("tourney-chat-send", t("tournaments.chat.send"))
                            .primary()
                            .disabled(busy || text.trim().is_empty())
                            .on_click(
                                cx.listener(|this, _, window, cx| this.send(false, window, cx)),
                            ),
                    ),
            )
            .children(suggestions.map(|(prefix, query)| {
                actions(colors).children(
                    room.suggestions
                        .iter()
                        .filter(|name| name.to_lowercase().starts_with(&query))
                        .take(6)
                        .enumerate()
                        .map(|(i, name)| {
                            let value = format!("{prefix}@{name} ");
                            let input = input.clone();
                            button(("mention", i), format!("@{name}")).on_click(
                                move |_, window, cx| {
                                    input.update(cx, |input, cx| {
                                        input.set_value(value.clone(), window, cx);
                                        input.focus(window, cx);
                                    });
                                },
                            )
                        }),
                )
            }))
    }

    fn log(
        &self,
        active: &ChatRoom,
        room: &RoomSnapshot,
        found: &[usize],
        colors: &Tokens,
        window: &Window,
        cx: &Context<Self>,
    ) -> Div {
        let can_post = room.can_post && !active.done;
        let room_id = active.id.clone();
        let posts = self.posts.clone();
        let core = self.core.clone();
        let event = self.event.clone();
        let viewer = room.viewer.to_lowercase();
        let organiser = room.organiser;
        let busy = room.busy;
        let own = cx.weak_entity();
        let palette = colors.clone();
        let highlight = found.get(self.search_index).copied();
        let height = self.log_height(window);
        let log = list(self.tail.clone(), move |i, _, _| {
            let post = &posts[i];
            let mentions =
                !viewer.is_empty() && post.body.to_lowercase().contains(&format!("@{viewer}"));
            let emphasize = highlights(post, i, highlight, mentions);
            let mut row = div()
                .id((
                    ElementId::from("tourney-chat-message"),
                    SharedString::from(post.id.clone()),
                ))
                .role(Role::ListItem)
                .aria_label(format!("{}: {}", post_sender(post), post.body))
                .flex()
                .flex_col()
                .gap(palette.space(1))
                .px(palette.space(2))
                .py(palette.space(1))
                .border_b_1()
                .border_color(palette.border)
                .when(emphasize, |p| p.bg(palette.surface_raised))
                .children(
                    post.reply_to.as_ref().map(|quoted| {
                        muted(format!("{} · {}", quoted.author, quoted.body), &palette)
                    }),
                )
                .child(
                    actions(&palette)
                        .child(
                            div()
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(post_sender(post)),
                        )
                        .children(
                            post.at
                                .map(|at| muted(present::date(Some(at), true), &palette)),
                        ),
                )
                .child(
                    SelectableText::new("message-body", post.body.clone()).document_order(i as u64),
                );
            if !post.system {
                let mut controls = actions(&palette);
                if can_post {
                    let owner = own.clone();
                    let reply = (
                        post.id.clone(),
                        post.author.clone(),
                        post.body.chars().take(140).collect(),
                    );
                    controls = controls.child(button("reply", t("chat.reply.start")).on_click(
                        move |_, window, cx| {
                            let _ = owner.update(cx, |this, cx| {
                                if let Some(room) = &this.room {
                                    this.drafts.entry(room.clone()).or_default().reply =
                                        Some(reply.clone());
                                }
                                if let Some(input) = &this.input {
                                    input.update(cx, |input, cx| input.focus(window, cx));
                                }
                                cx.notify();
                            });
                        },
                    ));
                }
                if organiser {
                    controls = controls.child(confirm(
                        "delete",
                        "tournaments.chat.deletePost",
                        t("tournaments.chat.deletePost"),
                        TourneyWrite::DeleteChatPost {
                            tournament_id: event.clone(),
                            room_id: room_id.clone(),
                            post_id: post.id.clone(),
                        },
                        busy,
                        &core,
                    ));
                    if let Some(faf_id) = post.faf_id {
                        controls = controls.child(confirm(
                            "mute",
                            "tournaments.chat.mute",
                            format!("{} · {}", t("tournaments.chat.mute"), post.author),
                            TourneyWrite::MuteChat {
                                tournament_id: event.clone(),
                                faf_id,
                                name: post.author.clone(),
                                muted: true,
                            },
                            busy,
                            &core,
                        ));
                    }
                }
                if can_post || organiser {
                    row = row.child(controls);
                }
            }
            row.into_any_element()
        })
        .h(height);
        stack(colors)
            .child(
                div()
                    .id("room-log")
                    .role(Role::List)
                    .focusable()
                    .overflow_hidden()
                    .rounded(colors.radius("md"))
                    .border_1()
                    .border_color(colors.border)
                    .bg(colors.surface)
                    .child(log),
            )
            .child(actions(colors).child(
                button("tourney-chat-latest", t("chat.jumpToLatest")).on_click(cx.listener(
                    |this, _, _, cx| {
                        this.tail.scroll_to_end();
                        cx.notify();
                    },
                )),
            ))
    }
}

fn splice_posts(list: &ListState, old: &[ChatPost], posts: &[ChatPost]) {
    if posts == old {
        return;
    }
    // A capped service log can drop its first messages while adding at the tail.
    let keep_tail = list.is_scrolled_to_end().unwrap_or(true);
    let dropped = posts
        .first()
        .and_then(|first| old.iter().position(|post| post.id == first.id))
        .unwrap_or(0);
    if dropped > 0 {
        list.splice(0..dropped, 0);
    }
    let old = &old[dropped..];
    let start = posts.iter().zip(old).take_while(|(a, b)| a == b).count();
    let end = posts[start..]
        .iter()
        .rev()
        .zip(old[start..].iter().rev())
        .take_while(|(a, b)| a == b)
        .count();
    list.splice(start..old.len() - end, posts.len() - start - end);
    if keep_tail {
        list.scroll_to_end();
    }
}

fn highlights(post: &ChatPost, index: usize, search_match: Option<usize>, mentioned: bool) -> bool {
    search_match == Some(index) || mentioned || post.everyone || post.system
}

/// The name a post is shown under, as the web's `postSender`: a message from
/// the Discord channel the room is linked with carries a Discord name, which
/// can be anybody's, so it is marked and never reads as the FAF player of
/// that name.
fn post_sender(post: &ChatPost) -> String {
    if post.from_discord {
        format!("{} [Discord]", post.author)
    } else {
        post.author.clone()
    }
}

#[cfg(test)]
mod tests {
    use faf_domain::state::tourney::ChatPost;
    use gpui_kit::{px, ListAlignment, ListState};

    use super::splice_posts;

    #[test]
    fn tournament_chat_splices_capped_and_edited_room_history() {
        let post = |id: &str, body: &str| ChatPost {
            id: id.into(),
            author: String::new(),
            faf_id: None,
            body: body.into(),
            at: None,
            system: false,
            reply_to: None,
            everyone: false,
            from_discord: false,
        };
        let old = vec![post("a", "One"), post("b", "Two"), post("c", "Three")];
        let list = ListState::new(old.len(), ListAlignment::Bottom, px(360.));
        let current = vec![post("b", "Two"), post("c", "Edited"), post("d", "Four")];
        splice_posts(&list, &old, &current);
        assert_eq!(list.item_count(), 3);
        splice_posts(&list, &current, &[]);
        assert_eq!(list.item_count(), 0);
    }
}
