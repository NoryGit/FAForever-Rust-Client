//! Party strip and player invitation modal for the matchmaker surface.

use crate::menu::AccessibleMenu;
use std::collections::{HashMap, HashSet};
use std::ops::Range;

use faf_domain::state::{
    ChatCommand, LobbyCommand, NavCommand, PartyMember, PlayerLeaguePlacement, PlayerProfile,
    Relation, SocialCommand, Tab,
};
use gpui_kit::component::button::ButtonVariants;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::menu::{ContextMenuExt, PopupMenu, PopupMenuItem};
use gpui_kit::component::{Disableable, Icon, Sizable, WindowExt};
use gpui_kit::prelude::*;
use gpui_kit::*;

use crate::core::{Core, Slice, StateChanged};
use crate::i18n::{t, t_args};
use crate::theme::tokens;
use crate::views::leaderboard::player_card;

use super::model::{
    faction_color_token, faction_id_from_name, faction_label, faction_label_from_name,
    filter_and_sort_invite_candidates, invite_queue_rating, order_faction_names, party_member_name,
    placement_label, secure_image_url, unlisted_division_image, InviteFilter, InviteSort,
    InviteSortKey, QueueBoard, PARTY_CAPACITY,
};
use super::MatchmakerView;

impl MatchmakerView {
    pub(super) fn render_party_strip(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = tokens(cx).clone();
        let is_party = self.party.members.len() > 1;
        let can_manage_party = self.own_id.is_some()
            && (self.party.owner_id.is_none() || self.own_id == self.party.owner_id);
        let searching = self.is_searching() || self.search_locked();

        let members: Vec<PartyMember> = if !self.party.members.is_empty() {
            self.party.members.clone()
        } else if let Some(player_id) = self.own_id {
            vec![PartyMember {
                player_id,
                name: self.own_name.clone(),
                factions: self.selected_factions.clone(),
            }]
        } else {
            Vec::new()
        };

        let member_count = members.len().max(1);
        let can_invite = members.len() < PARTY_CAPACITY;
        let party_ids: HashSet<i32> = members.iter().map(|m| m.player_id).collect();

        div()
            .id("matchmaker-party-strip")
            .py(px(16.))
            .px(px(20.))
            .bg(colors.surface)
            .border_1()
            .border_color(colors.border)
            .rounded(colors.radius("lg"))
            .flex()
            .flex_col()
            .gap(px(14.))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_end()
                    .justify_between()
                    .gap(colors.space(3))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(2.))
                            .child(super::kicker(t("lobby.party.yours"), &colors))
                            .child(
                                div()
                                    .id("party-strip-heading")
                                    .role(Role::Heading)
                                    .aria_level(2)
                                    .text_size(px(18.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(t_args(
                                        "lobby.party.ofPlayers",
                                        &[
                                            ("count", &member_count.to_string()),
                                            ("max", &PARTY_CAPACITY.to_string()),
                                        ],
                                    )),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(colors.space(2))
                            .when(searching && is_party, |node| {
                                node.child(
                                    div()
                                        .text_size(px(12.))
                                        .text_color(colors.muted)
                                        .child(t("lobby.party.lockedWhileSearching")),
                                )
                            })
                            .when(is_party && !can_manage_party, |node| {
                                node.child(
                                    div()
                                        .text_size(px(12.))
                                        .text_color(colors.muted)
                                        .child(t("lobby.party.leaderOnly")),
                                )
                            })
                            .when(is_party, |node| {
                                node.child(
                                    crate::controls::button("party-leave")
                                        .h(px(32.))
                                        .label(t("lobby.party.leave"))
                                        .disabled(searching)
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.send(LobbyCommand::LeaveParty, cx);
                                        })),
                                )
                            }),
                    ),
            )
            .child(
                div()
                    .id("party-seats")
                    .role(Role::List)
                    .flex()
                    .flex_wrap()
                    .gap(px(8.))
                    .children(members.into_iter().map(|member| {
                        self.render_party_seat(member, is_party, can_manage_party, searching, cx)
                    }))
                    .when(can_invite, |node| {
                        let invite_disabled = !can_manage_party || searching;
                        node.child(
                            div()
                                .id("party-invite-slot")
                                .role(Role::Button)
                                .aria_label(t("lobby.party.invitePlayer"))
                                .w(px(240.))
                                .min_h(px(48.))
                                .px(px(10.))
                                .py(px(6.))
                                .border_1()
                                .border_dashed()
                                .border_color(colors.border)
                                .rounded(colors.radius("md"))
                                .flex()
                                .items_center()
                                .gap(px(9.))
                                .when(!invite_disabled, |el| {
                                    let ids = party_ids.clone();
                                    el.cursor_pointer()
                                        .hover(|s| s.bg(colors.surface_hover))
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.open_invite_dialog(ids.clone(), window, cx);
                                        }))
                                })
                                .when(invite_disabled, |el| el.opacity(0.55))
                                .child(
                                    div()
                                        .size(px(34.))
                                        .flex_none()
                                        .rounded_full()
                                        .border_1()
                                        .border_dashed()
                                        .border_color(colors.border_strong)
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .text_color(colors.muted)
                                        .child(crate::theme::icon("plus").size(px(15.))),
                                )
                                .child(
                                    div()
                                        .text_size(px(12.))
                                        .text_color(colors.muted)
                                        .child(t("lobby.party.invitePlayer")),
                                ),
                        )
                    }),
            )
    }

    fn render_party_seat(
        &self,
        member: PartyMember,
        is_party: bool,
        can_manage_party: bool,
        searching: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let colors = tokens(cx).clone();
        let name = party_member_name(&member, &self.players, self.own_id, &self.own_name);
        let leader = Some(member.player_id) == self.party.owner_id
            || (!is_party && Some(member.player_id) == self.own_id);
        let kickable = can_manage_party && Some(member.player_id) != self.own_id;
        let factions = if Some(member.player_id) == self.own_id {
            self.selected_factions.clone()
        } else {
            member.factions.clone()
        };
        let profile = self.players.iter().find(|p| p.id == member.player_id);
        let placements = self.party_placements.get(&member.player_id);
        let top_placement = placements.and_then(|list| list.first());
        let placement_text =
            placement_label(top_placement).unwrap_or_else(|| t("lobby.matchmaker.unplaced"));
        let member_id = member.player_id;
        let core = self.core.clone();
        let menu_name = name.clone();
        let is_friend = self.friends.contains(&name.to_lowercase());
        let is_foe = self.foes.contains(&name.to_lowercase());
        let name_color = if is_friend {
            colors.color("friend")
        } else if is_foe {
            colors.color("foe")
        } else {
            colors.text
        };

        div()
            .id(("party-seat", member_id as usize))
            .role(Role::ListItem)
            .aria_label(if leader {
                format!("{name}, {}", t("lobby.party.leader"))
            } else {
                name.clone()
            })
            .w(px(240.))
            .min_h(px(48.))
            .px(px(10.))
            .py(px(6.))
            .bg(colors.surface_raised)
            .border_1()
            .border_color(if leader {
                colors.accent.opacity(0.6)
            } else {
                colors.border
            })
            .rounded(colors.radius("md"))
            .flex()
            .items_center()
            .gap(colors.space(2))
            .context_menu(move |menu, _, cx| {
                player_context_menu(menu, &core, &menu_name, Some(member_id), cx)
            })
            .child(division_badge(
                ("party-seat-badge", member_id as usize).into(),
                top_placement,
                34.0,
                self.offline,
                &placement_text,
            ))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(4.))
                            .min_w_0()
                            .child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(px(12.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(name_color)
                                    .child(name.clone()),
                            )
                            .when(leader && is_party, |el| {
                                el.child(
                                    div()
                                        .text_size(px(11.))
                                        .text_color(colors.muted)
                                        .child(format!("({})", t("lobby.party.leader"))),
                                )
                            }),
                    )
                    .child(render_member_factions(&factions, cx)),
            )
            .when_some(
                profile
                    .filter(|p| !self.offline && !p.avatar_url.is_empty())
                    .and_then(|p| secure_image_url(&p.avatar_url)),
                |el, url| {
                    el.child(
                        crate::http::pictures::img(url)
                            .w(px(40.))
                            .h(px(20.))
                            .object_fit(ObjectFit::Contain),
                    )
                },
            )
            .when(kickable, |el| {
                el.child(
                    crate::controls::button(("party-kick", member_id as usize))
                        .ghost()
                        .small()
                        .size(px(24.))
                        .label("×")
                        .accessibility_label(t_args("lobby.party.removeMember", &[("name", &name)]))
                        .tooltip(if searching {
                            t("lobby.party.lockedWhileSearching")
                        } else {
                            t_args("lobby.party.removeMember", &[("name", &name)])
                        })
                        .disabled(searching)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.send(
                                LobbyCommand::KickPartyMember {
                                    player_id: member_id,
                                },
                                cx,
                            );
                        })),
                )
            })
    }

    pub(super) fn open_invite_dialog(
        &mut self,
        party_member_ids: HashSet<i32>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if window.has_active_dialog(cx) {
            return;
        }
        let dialog_entity =
            cx.new(|cx| InvitePlayerDialog::new(self.core.clone(), party_member_ids, window, cx));
        let first = std::cell::Cell::new(true);
        window.open_dialog(cx, move |dialog, window, cx| {
            if first.replace(false) {
                dialog_entity
                    .read(cx)
                    .search
                    .focus_handle(cx)
                    .focus(window, cx);
            }
            dialog
                .title(t("lobby.party.invite.title"))
                .width(px(f32::from(window.viewport_size().width).min(860.) - 40.))
                .child(dialog_entity.clone())
        });
    }
}

pub(super) fn division_badge(
    id: ElementId,
    placement: Option<&PlayerLeaguePlacement>,
    size_px: f32,
    offline: bool,
    label: &str,
) -> Stateful<Div> {
    let fallback = unlisted_division_image();
    let remote = (!offline)
        .then(|| placement.and_then(|p| secure_image_url(&p.image_url)))
        .flatten();
    let image = match remote {
        Some(url) => crate::http::pictures::img(url)
            .size_full()
            .object_fit(ObjectFit::Contain)
            .with_fallback(move || {
                img(fallback.clone())
                    .size_full()
                    .object_fit(ObjectFit::Contain)
                    .into_any_element()
            })
            .into_any_element(),
        None => img(fallback)
            .size_full()
            .object_fit(ObjectFit::Contain)
            .into_any_element(),
    };
    div()
        .id(id)
        .role(Role::Image)
        .aria_label(label.to_owned())
        .w(px(size_px))
        .h(px(size_px))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .child(image)
}

fn render_member_factions(factions: &[String], cx: &App) -> Div {
    let colors = tokens(cx);
    let is_random = factions.is_empty()
        || factions
            .iter()
            .any(|item| item.trim().eq_ignore_ascii_case("random"));
    if is_random {
        return div().child(
            div()
                .id("party-random-faction")
                .text_size(px(11.))
                .text_color(colors.muted)
                .tooltip(|window, cx| {
                    gpui_kit::component::tooltip::Tooltip::new(t("lobby.party.randomFaction"))
                        .build(window, cx)
                })
                .child(faction_label(5)),
        );
    }
    let ordered = order_faction_names(factions);
    div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(px(3.))
        .children(ordered.into_iter().map(|faction| {
            let id = faction_id_from_name(&faction);
            let color = id
                .map(|id| colors.color(faction_color_token(id)))
                .unwrap_or(colors.subtle);
            let label = faction_label_from_name(&faction);
            match id.and_then(super::super::galactic_war::faction_emblem_svg) {
                Some(svg) => div()
                    .id(SharedString::from(format!("seat-faction-{faction}")))
                    .tooltip(move |window, cx| {
                        gpui_kit::component::tooltip::Tooltip::new(label.clone()).build(window, cx)
                    })
                    .child(Icon::default().data(svg).size(px(14.)).text_color(color))
                    .into_any_element(),
                None => div()
                    .text_size(px(11.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(color)
                    .child(label)
                    .into_any_element(),
            }
        }))
}

/// Shared context menu for player names in the matchmaker tab. Profile lookup
/// leads it, as in the web client's `UserMenu`.
pub(super) fn player_context_menu(
    menu: PopupMenu,
    core: &Entity<Core>,
    name: &str,
    known_id: Option<i32>,
    cx: &App,
) -> PopupMenu {
    player_context_menu_for_game(menu, core, name, known_id, None, cx)
}

pub(super) fn player_context_menu_for_game(
    mut menu: PopupMenu,
    core: &Entity<Core>,
    name: &str,
    known_id: Option<i32>,
    game_id: Option<i32>,
    cx: &App,
) -> PopupMenu {
    let name_owned = name.to_owned();
    let (is_self, id, friend, foe, in_party, may_invite, can_chat) = core.read(cx).read(|state| {
        let own_name = state
            .auth
            .player
            .as_ref()
            .map(|p| p.name.as_str())
            .unwrap_or("");
        let own_id = state.auth.player.as_ref().map(|p| p.id);
        let id = known_id.or_else(|| state.social.player(name).map(|p| p.id));
        let in_party = id.is_some_and(|pid| {
            state
                .lobby
                .party
                .members
                .iter()
                .any(|member| member.player_id == pid)
        });
        let owner = state.lobby.party.owner_id;
        (
            name.eq_ignore_ascii_case(own_name),
            id,
            state.social.is_friend(name),
            state.social.is_foe(name),
            in_party,
            owner.is_none() || owner == own_id,
            state.chat.status == faf_domain::state::ChatStatus::Connected,
        )
    });

    let profile_core = core.clone();
    let profile_name = name_owned.clone();
    menu = menu.item(PopupMenuItem::new(t("chat.menu.viewProfile")).on_click(
        move |_, window, cx| {
            player_card::open(&profile_core, id, profile_name.clone(), None, window, cx);
        },
    ));

    if !is_self {
        let pm_core = core.clone();
        let pm_name = name_owned.clone();
        menu = menu.item(
            PopupMenuItem::new(t("chat.menu.privateMessage"))
                .disabled(!can_chat)
                .on_click(move |_, _, cx| {
                    pm_core.read(cx).dispatch(ChatCommand::JoinChannel {
                        channel: pm_name.clone(),
                    });
                    pm_core.read(cx).dispatch(ChatCommand::SelectChannel {
                        channel: pm_name.clone(),
                    });
                    pm_core
                        .read(cx)
                        .dispatch(NavCommand::Select { tab: Tab::Chat });
                }),
        );
    }

    let copy_name = name_owned.clone();
    menu = menu.item(
        PopupMenuItem::new(t("chat.menu.copyUsername")).on_click(move |_, _, cx| {
            cx.write_to_clipboard(ClipboardItem::new_string(copy_name.clone()));
        }),
    );

    if let Some(player_id) = id.filter(|_| !is_self) {
        menu = menu.separator();
        for (relation, current, add_key, remove_key) in [
            (
                Relation::Friend,
                friend,
                "chat.menu.addFriend",
                "chat.menu.removeFriend",
            ),
            (
                Relation::Foe,
                foe,
                "chat.menu.addFoe",
                "chat.menu.removeFoe",
            ),
        ] {
            let rel_core = core.clone();
            let rel_login = name_owned.clone();
            menu = menu.item(
                PopupMenuItem::new(t(if current { remove_key } else { add_key })).on_click(
                    move |_, _, cx| {
                        rel_core.read(cx).dispatch(SocialCommand::SetRelation {
                            player_id,
                            login: rel_login.clone(),
                            relation,
                            member: !current,
                        });
                    },
                ),
            );
        }
        if may_invite {
            let party_core = core.clone();
            let (label_key, command) = if in_party {
                (
                    "chat.menu.kickFromParty",
                    LobbyCommand::KickPartyMember { player_id },
                )
            } else {
                (
                    "chat.menu.inviteToParty",
                    LobbyCommand::InviteToParty { player_id },
                )
            };
            menu = menu.item(PopupMenuItem::new(t(label_key)).on_click(move |_, _, cx| {
                party_core.read(cx).dispatch(command.clone());
            }));
        }
        menu = menu.separator();
        let report_core = core.clone();
        let report_login = name_owned.clone();
        menu = menu.item(PopupMenuItem::new(t("chat.menu.reportPlayer")).on_click(
            move |_, _, cx| {
                crate::reporting::open_report(
                    &report_core,
                    player_id,
                    report_login.clone(),
                    game_id,
                    cx,
                );
            },
        ));
    }
    menu
}

struct InvitePlayerDialog {
    core: Entity<Core>,
    search: Entity<InputState>,
    country: String,
    clan: String,
    filters_open: bool,
    min_inputs: HashMap<QueueBoard, Entity<InputState>>,
    max_inputs: HashMap<QueueBoard, Entity<InputState>>,
    sort: Option<InviteSort>,
    invited: HashSet<i32>,
    party_member_ids: HashSet<i32>,
    self_id: Option<i32>,
    players: Vec<PlayerProfile>,
    friends: HashSet<String>,
    countries: Vec<String>,
    clans: Vec<String>,
    candidates: Vec<PlayerProfile>,
    active_rating_filters: usize,
    candidates_dirty: bool,
    _subscriptions: Vec<Subscription>,
}

impl InvitePlayerDialog {
    fn new(
        core: Entity<Core>,
        party_member_ids: HashSet<i32>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let search = cx
            .new(|cx| InputState::new(window, cx).placeholder(t("lobby.party.invite.placeholder")));
        let mut subscriptions = vec![
            cx.subscribe_in(&search, window, |this, _, event, _, cx| {
                if matches!(event, InputEvent::Change) {
                    this.candidates_dirty = true;
                    cx.notify();
                }
            }),
            cx.subscribe_in(&core, window, |this, _, event: &StateChanged, _, cx| {
                if event.touches(Slice::Social)
                    || event.touches(Slice::Lobby)
                    || event.touches(Slice::Auth)
                {
                    this.sync(event, cx);
                    cx.notify();
                }
            }),
        ];

        let mut min_inputs = HashMap::new();
        let mut max_inputs = HashMap::new();
        let from_ph = t_args("common.rangeFrom", &[("low", "")]).trim().to_owned();
        let upto_ph = t_args("common.rangeUpTo", &[("high", "")])
            .trim()
            .to_owned();
        for queue in QueueBoard::ALL {
            let min = cx.new(|cx| InputState::new(window, cx).placeholder(from_ph.clone()));
            let max = cx.new(|cx| InputState::new(window, cx).placeholder(upto_ph.clone()));
            subscriptions.push(cx.subscribe_in(&min, window, |this, _, event, _, cx| {
                if matches!(event, InputEvent::Change) {
                    this.candidates_dirty = true;
                    cx.notify();
                }
            }));
            subscriptions.push(cx.subscribe_in(&max, window, |this, _, event, _, cx| {
                if matches!(event, InputEvent::Change) {
                    this.candidates_dirty = true;
                    cx.notify();
                }
            }));
            min_inputs.insert(queue, min);
            max_inputs.insert(queue, max);
        }

        let mut dialog = Self {
            core,
            search,
            country: "*".into(),
            clan: "*".into(),
            filters_open: false,
            min_inputs,
            max_inputs,
            sort: None,
            invited: HashSet::new(),
            party_member_ids,
            self_id: None,
            players: Vec::new(),
            friends: HashSet::new(),
            countries: Vec::new(),
            clans: Vec::new(),
            candidates: Vec::new(),
            active_rating_filters: 0,
            candidates_dirty: true,
            _subscriptions: subscriptions,
        };
        dialog.sync(&StateChanged([Slice::All].into()), cx);
        dialog
    }

    fn sync(&mut self, event: &StateChanged, cx: &App) {
        let social = event.touches(Slice::Social);
        let auth = event.touches(Slice::Auth);
        let lobby = event.touches(Slice::Lobby);
        self.core.read(cx).read(|state| {
            if auth {
                self.self_id = state.auth.player.as_ref().map(|p| p.id);
            }
            if social {
                self.players = state.social.players.clone();
                self.friends = state
                    .social
                    .friends
                    .iter()
                    .map(|name| name.to_lowercase())
                    .collect();
            }
            if lobby && !state.lobby.party.members.is_empty() {
                self.party_member_ids = state
                    .lobby
                    .party
                    .members
                    .iter()
                    .map(|m| m.player_id)
                    .collect();
            }
        });
        if social {
            let mut countries: Vec<String> = self
                .players
                .iter()
                .map(|p| p.country.trim().to_ascii_lowercase())
                .filter(|code| !code.is_empty())
                .collect::<HashSet<_>>()
                .into_iter()
                .collect();
            crate::countries::sort_by_name(&mut countries);
            self.countries = countries;

            let mut clans: Vec<String> = self
                .players
                .iter()
                .map(|p| p.clan.trim().to_owned())
                .filter(|tag| !tag.is_empty())
                .collect::<HashSet<_>>()
                .into_iter()
                .collect();
            clans.sort_by_cached_key(|tag| tag.to_lowercase());
            self.clans = clans;
        }
        self.candidates_dirty = true;
    }

    fn ensure_candidates(&mut self, cx: &App) {
        if !self.candidates_dirty {
            return;
        }
        let query = self.search.read(cx).value().to_string();
        let ranges = self.rating_ranges(cx);
        self.active_rating_filters = ranges
            .values()
            .filter(|(low, high)| low.is_some() || high.is_some())
            .count();
        self.candidates = filter_and_sort_invite_candidates(
            &self.players,
            &self.friends,
            &InviteFilter {
                self_id: self.self_id,
                party_member_ids: &self.party_member_ids,
                query: &query,
                country: &self.country,
                clan: &self.clan,
                rating_ranges: &ranges,
                sort: self.sort,
            },
        )
        .into_iter()
        .cloned()
        .collect();
        self.candidates_dirty = false;
    }

    fn rating_ranges(&self, cx: &App) -> HashMap<QueueBoard, (Option<i32>, Option<i32>)> {
        QueueBoard::ALL
            .into_iter()
            .map(|queue| {
                let low = self
                    .min_inputs
                    .get(&queue)
                    .and_then(|input| input.read(cx).value().trim().parse::<i32>().ok());
                let high = self
                    .max_inputs
                    .get(&queue)
                    .and_then(|input| input.read(cx).value().trim().parse::<i32>().ok());
                (queue, (low, high))
            })
            .collect()
    }
}

impl Render for InvitePlayerDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = tokens(cx).clone();
        self.ensure_candidates(cx);
        let offline = self.core.read(cx).read(|state| state.session.offline_auth);
        let active_rating_filters = self.active_rating_filters;
        let countries = self.countries.clone();
        let clans = self.clans.clone();

        let country_label = if self.country == "*" {
            t("common.any").into()
        } else {
            crate::countries::country_label(&self.country)
        };
        let clan_label = if self.clan == "*" {
            t("common.any")
        } else if self.clan.is_empty() {
            t("lobby.party.invite.clanNone")
        } else {
            format!("[{}]", self.clan)
        };
        let filters_label = if active_rating_filters > 0 {
            format!("{} ({active_rating_filters})", t("lobby.toolbar.filters"))
        } else {
            t("lobby.toolbar.filters")
        };

        let weak_country = cx.weak_entity();
        let current_country = self.country.clone();
        let country_menu = crate::controls::button("invite-country")
            .h(px(32.))
            .label(format!(
                "{}: {country_label}",
                t("lobby.party.invite.country")
            ))
            .dropdown_caret(true)
            .font_weight(FontWeight::NORMAL)
            .accessible_menu(move |mut menu, _, _| {
                let any_target = weak_country.clone();
                menu = menu.item(
                    PopupMenuItem::new(t("common.any"))
                        .checked(current_country == "*")
                        .on_click(move |_, _, cx| {
                            let _ = any_target.update(cx, |this, cx| {
                                this.country = "*".into();
                                this.candidates_dirty = true;
                                cx.notify();
                            });
                        }),
                );
                for code in &countries {
                    let target = weak_country.clone();
                    let chosen = code.clone();
                    let label = crate::countries::country_label(code);
                    menu = menu.item(
                        PopupMenuItem::new(label)
                            .checked(current_country == chosen)
                            .on_click(move |_, _, cx| {
                                let _ = target.update(cx, |this, cx| {
                                    this.country = chosen.clone();
                                    this.candidates_dirty = true;
                                    cx.notify();
                                });
                            }),
                    );
                }
                menu
            });

        let weak_clan = cx.weak_entity();
        let current_clan = self.clan.clone();
        let clan_menu = crate::controls::button("invite-clan")
            .h(px(32.))
            .label(format!("{}: {clan_label}", t("lobby.party.invite.clan")))
            .dropdown_caret(true)
            .font_weight(FontWeight::NORMAL)
            .accessible_menu(move |mut menu, _, _| {
                let any_target = weak_clan.clone();
                menu = menu.item(
                    PopupMenuItem::new(t("common.any"))
                        .checked(current_clan == "*")
                        .on_click(move |_, _, cx| {
                            let _ = any_target.update(cx, |this, cx| {
                                this.clan = "*".into();
                                this.candidates_dirty = true;
                                cx.notify();
                            });
                        }),
                );
                let none_target = weak_clan.clone();
                menu = menu.item(
                    PopupMenuItem::new(t("lobby.party.invite.clanNone"))
                        .checked(current_clan.is_empty())
                        .on_click(move |_, _, cx| {
                            let _ = none_target.update(cx, |this, cx| {
                                this.clan.clear();
                                this.candidates_dirty = true;
                                cx.notify();
                            });
                        }),
                );
                for tag in &clans {
                    let target = weak_clan.clone();
                    let chosen = tag.clone();
                    menu = menu.item(
                        PopupMenuItem::new(format!("[{tag}]"))
                            .checked(current_clan == chosen)
                            .on_click(move |_, _, cx| {
                                let _ = target.update(cx, |this, cx| {
                                    this.clan = chosen.clone();
                                    this.candidates_dirty = true;
                                    cx.notify();
                                });
                            }),
                    );
                }
                menu
            });

        let sort_indicator = |key: InviteSortKey| match self.sort {
            Some(active) if active.key == key => {
                if active.descending {
                    " ↓"
                } else {
                    " ↑"
                }
            }
            _ => " ↕",
        };

        let list_height = (f32::from(window.viewport_size().height) * 0.48).clamp(220., 440.);
        let total = self.candidates.len();

        div()
            .flex()
            .flex_col()
            .gap(colors.space(3))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(colors.space(2))
                    .child(
                        div().flex_1().min_w(px(180.)).child(
                            Input::new(&self.search)
                                .small()
                                .min_h(px(32.))
                                .text_size(crate::text_scale::body())
                                .aria_label(t("lobby.party.invite.placeholder")),
                        ),
                    )
                    .child(country_menu)
                    .child(clan_menu)
                    .child(
                        crate::controls::button("invite-rating-filters-toggle")
                            .h(px(32.))
                            .label(filters_label)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.filters_open = !this.filters_open;
                                cx.notify();
                            })),
                    ),
            )
            .when(self.filters_open, |el| {
                el.child(
                    div()
                        .p(colors.space(2))
                        .bg(colors.surface_raised)
                        .border_1()
                        .border_color(colors.border)
                        .rounded(colors.radius("sm"))
                        .flex()
                        .flex_wrap()
                        .gap(colors.space(3))
                        .children(QueueBoard::ALL.into_iter().map(|queue| {
                            let min_state = &self.min_inputs[&queue];
                            let max_state = &self.max_inputs[&queue];
                            div()
                                .flex()
                                .items_center()
                                .gap(colors.space(1))
                                .child(
                                    div()
                                        .w(px(74.))
                                        .text_size(px(12.))
                                        .text_color(colors.muted)
                                        .child(t_args(
                                            "lobby.party.invite.rating",
                                            &[("queue", queue.label())],
                                        )),
                                )
                                .child(
                                    div().w(px(76.)).child(
                                        Input::new(min_state)
                                            .small()
                                            .min_h(px(28.))
                                            .text_size(crate::text_scale::body())
                                            .aria_label(format!("{} min", queue.label())),
                                    ),
                                )
                                .child(
                                    div().w(px(76.)).child(
                                        Input::new(max_state)
                                            .small()
                                            .min_h(px(28.))
                                            .text_size(crate::text_scale::body())
                                            .aria_label(format!("{} max", queue.label())),
                                    ),
                                )
                        })),
                )
            })
            .child(
                div()
                    .border_1()
                    .border_color(colors.border)
                    .rounded(colors.radius("sm"))
                    .overflow_hidden()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .h(px(34.))
                            .px(colors.space(2))
                            .bg(colors.surface_raised)
                            .border_b_1()
                            .border_color(colors.border)
                            .flex()
                            .items_center()
                            .gap(colors.space(2))
                            .text_size(px(12.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(
                                div()
                                    .id("invite-identity-column")
                                    .role(Role::ColumnHeader)
                                    .aria_label([
                                        t("lobby.party.invite.avatar"),
                                        t("lobby.party.invite.country"),
                                        t("lobby.party.invite.clan"),
                                    ].join(", "))
                                    .w(px(120.))
                                    .flex_none()
                                    .text_color(colors.muted)
                                    .child(t("lobby.party.invite.clan")),
                            )
                            .child(
                                div()
                                    .id("invite-sort-name")
                                    .flex_1()
                                    .min_w(px(120.))
                                    .cursor_pointer()
                                    .text_color(colors.text)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.sort =
                                            InviteSort::cycle(this.sort, InviteSortKey::Name);
                                        this.candidates_dirty = true;
                                        cx.notify();
                                    }))
                                    .child(format!(
                                        "{}{}",
                                        t("lobby.party.player"),
                                        sort_indicator(InviteSortKey::Name)
                                    )),
                            )
                            .children(QueueBoard::ALL.into_iter().enumerate().map(|(ix, queue)| {
                                let key = InviteSortKey::Queue(queue);
                                div()
                                    .id(("invite-sort", ix))
                                    .w(px(64.))
                                    .flex_none()
                                    .text_center()
                                    .cursor_pointer()
                                    .text_color(colors.text)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.sort = InviteSort::cycle(this.sort, key);
                                        this.candidates_dirty = true;
                                        cx.notify();
                                    }))
                                    .child(format!("{}{}", queue.label(), sort_indicator(key)))
                            }))
                            .child(div().w(px(120.)).flex_none()),
                    )
                    .child(if total == 0 {
                        div()
                            .h(px(140.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_color(colors.muted)
                            .child(t("lobby.party.invite.empty"))
                            .into_any_element()
                    } else {
                        uniform_list(
                            "invite-candidates-list",
                            total,
                            cx.processor(move |this, range: Range<usize>, _, cx| {
                                let colors = tokens(cx).clone();
                                range
                                    .filter_map(|ix| this.candidates.get(ix))
                                    .map(|player| {
                                        let player_id = player.id;
                                        let login = player.login.clone();
                                        let is_friend =
                                            this.friends.contains(&login.to_lowercase());
                                        let was_invited = this.invited.contains(&player_id);
                                        let menu_core = this.core.clone();
                                        let menu_name = login.clone();
                                        // The flag names its country on hover, as the web's
                                        // `.matchmaker-invite-flag`; the clan follows it.
                                        let flag = (!player.country.trim().is_empty())
                                            .then(|| crate::flags::flag(&player.country))
                                            .flatten()
                                            .map(|flag| {
                                                crate::flags::labelled(
                                                    "invite-flag",
                                                    &player.country,
                                                    flag,
                                                    true,
                                                )
                                                .size(px(16.))
                                            });
                                        let meta = if player.clan.trim().is_empty() {
                                            String::new()
                                        } else {
                                            format!("[{}]", player.clan.trim())
                                        };
                                        div()
                                            .id(("invite-row", player_id as usize))
                                            .role(Role::ListItem)
                                            .h(px(40.))
                                            .px(colors.space(2))
                                            .border_b_1()
                                            .border_color(colors.border)
                                            .flex()
                                            .items_center()
                                            .gap(colors.space(2))
                                            .hover(|s| s.bg(colors.surface_hover))
                                            .context_menu(move |menu, _, cx| {
                                                player_context_menu(
                                                    menu,
                                                    &menu_core,
                                                    &menu_name,
                                                    Some(player_id),
                                                    cx,
                                                )
                                            })
                                            .child(
                                                div()
                                                    .w(px(120.))
                                                    .flex_none()
                                                    .flex()
                                                    .items_center()
                                                    .gap(colors.space(1))
                                                    .child(div().w(px(44.)).flex_none().children(
                                                        (!offline)
                                                            .then(|| secure_image_url(&player.avatar_url))
                                                            .flatten()
                                                            .map(|url| {
                                                                let label = if player.avatar_tooltip.is_empty() {
                                                                    t("lobby.party.invite.avatar")
                                                                } else {
                                                                    player.avatar_tooltip.clone()
                                                                };
                                                                crate::avatar::avatar(url, 40., 20.).id("invite-avatar")
                                                                    .role(Role::Image)
                                                                    .aria_label(label.clone())
                                                                    .tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(label.clone()).build(window, cx))
                                                                    .w(px(40.)).h(px(20.)).object_fit(ObjectFit::Contain)
                                                            }),
                                                    ))
                                                    .child(div().size(px(16.)).flex_none().children(flag))
                                                    .child(div().min_w_0().truncate().text_size(px(11.)).text_color(colors.muted).child(meta)),
                                            )
                                            .child(
                                                div()
                                                    .id("invite-player-name")
                                                    .when(is_friend, |name| {
                                                        name.tooltip(|window, cx| gpui_kit::component::tooltip::Tooltip::new(t("lobby.party.friend")).build(window, cx))
                                                    })
                                                    .flex_1()
                                                    .min_w(px(120.))
                                                    .truncate()
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(if is_friend {
                                                        colors.color("friend")
                                                    } else {
                                                        colors.text
                                                    })
                                                    .child(login),
                                            )
                                            .children(QueueBoard::ALL.into_iter().map(|queue| {
                                                let rating = invite_queue_rating(player, queue);
                                                let shown = match rating {
                                                    Some(0) if queue == QueueBoard::OneVOne => None,
                                                    other => other,
                                                };
                                                div()
                                                    .w(px(64.))
                                                    .flex_none()
                                                    .text_center()
                                                    .text_size(px(12.))
                                                    .text_color(if shown.is_some() {
                                                        colors.text
                                                    } else {
                                                        colors.subtle
                                                    })
                                                    .child(
                                                        shown
                                                            .map(|n| n.to_string())
                                                            .unwrap_or_else(|| "–".to_owned()),
                                                    )
                                            }))
                                            .child(
                                                div()
                                                    .w(px(120.))
                                                    .flex_none()
                                                    .flex()
                                                    .justify_end()
                                                    .child(
                                                        crate::controls::button((
                                                            "invite-player-btn",
                                                            player_id as usize,
                                                        ))
                                                        .primary()
                                                        .h(px(28.))
                                                        .label(t(if was_invited {
                                                            "lobby.party.inviteAgain"
                                                        } else {
                                                            "lobby.party.invite"
                                                        }))
                                                        .on_click(cx.listener(
                                                            move |this, _, _, cx| {
                                                                this.core.read(cx).dispatch(
                                                                    LobbyCommand::InviteToParty {
                                                                        player_id,
                                                                    },
                                                                );
                                                                this.invited.insert(player_id);
                                                                cx.notify();
                                                            },
                                                        )),
                                                    ),
                                            )
                                    })
                                    .collect()
                            }),
                        )
                        .h(px(list_height))
                        .into_any_element()
                    }),
            )
            .child(
                div().flex().justify_end().child(
                    crate::controls::button("close-invite-dialog")
                        .h(px(32.))
                        .label(t("common.close"))
                        .on_click(|_, window, cx| window.close_dialog(cx)),
                ),
            )
    }
}
