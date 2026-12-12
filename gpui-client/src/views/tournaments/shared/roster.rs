use std::cmp::Reverse;
use std::ops::Range;
use std::rc::Rc;

use faf_domain::state::settings::PreferenceList;
use faf_domain::state::tourney::{Tourney, TourneyPlayer, TourneyState};
use faf_domain::state::{
    ChatCommand, ChatStatus, LobbyCommand, NavCommand, PlayerSummary, Relation, SettingsCommand,
    SocialCommand, Tab,
};
use gpui_kit::base::actions::Confirm;
use gpui_kit::base::Popover;
use gpui_kit::component::menu::{ContextMenuExt, PopupMenu, PopupMenuItem};
use gpui_kit::prelude::*;
use gpui_kit::*;

use super::https_url;
use crate::core::Core;
use crate::i18n::{t, t_args};
use crate::theme::{icon, tokens, Tokens};
use crate::views::leaderboard::player_card;

const ROW_HEIGHT: f32 = 44.;
const NA: &str = "N/A";

/// A player's display name, small FAF avatar, and headline rating.
pub fn player_chip(player: &PlayerSummary, override_name: Option<&str>, colors: &Tokens) -> Div {
    let avatar = div()
        .w(px(40.))
        .h(px(20.))
        .flex_none()
        .rounded(colors.radius("sm"))
        .overflow_hidden()
        .when_some(https_url(&player.avatar_url), |slot, url| {
            slot.child(
                crate::http::pictures::img(url)
                    .size_full()
                    .object_fit(ObjectFit::Contain),
            )
        });
    div()
        .flex()
        .items_center()
        .gap(colors.space(2))
        .min_w_0()
        .child(avatar)
        .child(
            div()
                .truncate()
                .child(override_name.unwrap_or(&player.login).to_owned()),
        )
        .when_some(player.headline_rating(), |chip, rating| {
            chip.child(
                div()
                    .id(SharedString::from(format!(
                        "player-chip-rating-{}",
                        player.login
                    )))
                    .tooltip(|window, cx| {
                        gpui_kit::component::tooltip::Tooltip::new(t("tournaments.entrants.rating"))
                            .build(window, cx)
                    })
                    .flex_none()
                    .text_size(px(11.))
                    .text_color(colors.muted)
                    .child(rating.to_string()),
            )
        })
}

/// An entrant's on-event label. Open the account by ID when known and fall
/// back to its login for older entries.
pub fn entrant_name(
    id: impl Into<ElementId>,
    name: &str,
    faf_id: Option<i32>,
    profile: Option<&PlayerSummary>,
    core: &Entity<Core>,
    cx: &App,
) -> AnyElement {
    let target = PlayerTarget {
        name: profile
            .map_or(name, |player| player.login.as_str())
            .to_owned(),
        id: faf_id.or(profile.map(|player| player.id)),
        core: core.clone(),
    };
    let label = t_args("tournaments.entrants.openCard", &[("name", name)]);
    let child = profile.map_or_else(
        || div().truncate().child(name.to_owned()),
        |player| player_chip(player, Some(name), tokens(cx)),
    );
    EntrantName {
        id: id.into(),
        target,
        label,
        child,
    }
    .into_any_element()
}

#[derive(IntoElement)]
struct EntrantName {
    id: ElementId,
    target: PlayerTarget,
    label: String,
    child: Div,
}

struct EntrantMenu {
    trigger: FocusHandle,
    menu: Option<Entity<PopupMenu>>,
    _dismiss: Option<Subscription>,
}

impl EntrantMenu {
    fn show(&mut self, target: &PlayerTarget, window: &mut Window, cx: &mut Context<Self>) {
        if self.menu.is_some() {
            return;
        }
        let trigger = self.trigger.clone();
        let menu = PopupMenu::build(window, cx, |menu, _, cx| {
            target.menu(menu.action_context(trigger), cx)
        });
        self._dismiss =
            Some(
                cx.subscribe_in(&menu, window, |state, _, _: &DismissEvent, _, cx| {
                    state.close();
                    cx.notify();
                }),
            );
        self.menu = Some(menu);
        cx.notify();
    }

    fn close(&mut self) {
        self.menu = None;
        self._dismiss = None;
    }
}

impl RenderOnce for EntrantName {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let state = window.use_keyed_state(self.id.clone(), cx, |_, cx| EntrantMenu {
            trigger: cx.focus_handle(),
            menu: None,
            _dismiss: None,
        });
        let menu = state.read(cx).menu.clone();
        let trigger = state.read(cx).trigger.clone();
        let colors = tokens(cx);
        let hover = colors.surface_hover;
        let ring = colors.accent;
        let radius = colors.radius("sm");
        let click_target = self.target.clone();
        let keyboard_target = self.target.clone();
        let a11y_target = self.target.clone();
        let key_state = state.clone();
        let key_target = self.target.clone();
        let popup = Popover::new(self.id.clone())
            .mouse_button(MouseButton::Right)
            .open(menu.is_some())
            .min_w_0()
            .on_open_change(move |open, window, cx| {
                state.update(cx, |state, cx| {
                    if *open {
                        state.show(&self.target, window, cx);
                        if let Some(menu) = &state.menu {
                            menu.focus_handle(cx).focus(window, cx);
                        }
                    } else {
                        state.close();
                        cx.notify();
                    }
                });
            })
            .trigger_with(move |menu_open, _, _| {
                div()
                    .id("entrant-name")
                    .role(Role::Button)
                    .aria_label(self.label)
                    .track_focus(&trigger)
                    .tab_index(0)
                    .cursor_pointer()
                    .min_w_0()
                    .border_1()
                    .border_color(ring.opacity(0.))
                    .rounded(radius)
                    .when(menu_open, |trigger| trigger.bg(hover))
                    .hover(move |style| style.bg(hover))
                    .focus_visible(move |style| style.border_color(ring))
                    .active(move |style| style.bg(hover))
                    .on_click(move |_, window, cx| {
                        click_target.open(window, cx);
                        cx.stop_propagation();
                    })
                    .on_action(move |_: &Confirm, window, cx| {
                        keyboard_target.open(window, cx);
                        cx.stop_propagation();
                    })
                    .on_key_down(move |event: &KeyDownEvent, window, cx| {
                        let key = &event.keystroke;
                        if matches!(key.key.as_str(), "context-menu" | "menu")
                            || (key.key == "f10" && key.modifiers.shift)
                        {
                            key_state.update(cx, |state, cx| state.show(&key_target, window, cx));
                            cx.stop_propagation();
                        }
                    })
                    .on_a11y_action(AccessibleAction::Click, move |_, window, cx| {
                        a11y_target.open(window, cx);
                    })
                    .child(self.child)
                    .into_any_element()
            });
        if let Some(menu) = menu {
            popup
                .track_focus(&menu.focus_handle(cx))
                .content(move |_, _, _| menu)
        } else {
            popup
        }
    }
}

#[derive(Clone)]
struct PlayerTarget {
    name: String,
    id: Option<i32>,
    core: Entity<Core>,
}

impl PlayerTarget {
    fn open(&self, window: &mut Window, cx: &mut App) {
        player_card::open(&self.core, self.id, self.name.clone(), None, window, cx);
    }

    fn menu(&self, mut menu: PopupMenu, cx: &App) -> PopupMenu {
        let (id, lookup_needed, is_self, friend, foe, muted, can_chat, party_member, party_owner) =
            self.core.read(cx).read(|state| {
                let known = state.social.player(&self.name).map(|player| player.id);
                let lookup = state
                    .social
                    .login_lookups
                    .iter()
                    .rev()
                    .find(|item| item.login.eq_ignore_ascii_case(&self.name));
                let id = self
                    .id
                    .or(known)
                    .or_else(|| lookup.and_then(|item| item.id));
                let own = state.auth.player.as_ref();
                let is_self = own.is_some_and(|own| {
                    id == Some(own.id) || own.name.eq_ignore_ascii_case(&self.name)
                });
                let party = &state.lobby.party;
                (
                    id,
                    id.is_none() && lookup.is_none(),
                    is_self,
                    state.social.is_friend(&self.name),
                    state.social.is_foe(&self.name),
                    state
                        .settings
                        .chat
                        .muted_players
                        .iter()
                        .any(|login| login.eq_ignore_ascii_case(&self.name)),
                    state.chat.status == ChatStatus::Connected,
                    party
                        .members
                        .iter()
                        .any(|member| Some(member.player_id) == id),
                    party.owner_id.is_none() || party.owner_id == own.map(|own| own.id),
                )
            });
        let open = self.clone();
        let copy_name = self.name.clone();
        menu = menu
            .item(
                PopupMenuItem::new(t("chat.menu.viewProfile")).on_click(move |_, window, cx| {
                    player_card::open(&open.core, id, open.name.clone(), None, window, cx);
                }),
            )
            .item(
                PopupMenuItem::new(t("chat.menu.copyUsername")).on_click(move |_, _, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(copy_name.clone()));
                }),
            );
        if is_self {
            return menu;
        }
        if lookup_needed {
            self.core.read(cx).dispatch(SocialCommand::LookUpLogin {
                login: self.name.clone(),
            });
        }
        let dm = self.clone();
        menu = menu.item(
            PopupMenuItem::new(t("chat.menu.privateMessage"))
                .disabled(!can_chat)
                .on_click(move |_, _, cx| {
                    let core = dm.core.read(cx);
                    core.dispatch(ChatCommand::JoinChannel {
                        channel: dm.name.clone(),
                    });
                    core.dispatch(ChatCommand::SelectChannel {
                        channel: dm.name.clone(),
                    });
                    core.dispatch(NavCommand::Select { tab: Tab::Chat });
                }),
        );
        if muted {
            let target = self.clone();
            menu = menu.item(PopupMenuItem::new(t("chat.menu.unmute")).on_click(
                move |_, _, cx| {
                    target
                        .core
                        .read(cx)
                        .dispatch(SettingsCommand::SetListMember {
                            list: PreferenceList::MutedPlayers,
                            value: target.name.clone(),
                            member: false,
                        });
                },
            ));
        }
        if let Some(player_id) = id {
            menu = menu.separator();
            for (relation, member, add, remove) in [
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
                let target = self.clone();
                menu = menu.item(
                    PopupMenuItem::new(t(if member { remove } else { add })).on_click(
                        move |_, _, cx| {
                            target.core.read(cx).dispatch(SocialCommand::SetRelation {
                                player_id,
                                login: target.name.clone(),
                                relation,
                                member: !member,
                            });
                        },
                    ),
                );
            }
            if party_owner {
                let core = self.core.clone();
                menu = menu.item(
                    PopupMenuItem::new(t(if party_member {
                        "chat.menu.kickFromParty"
                    } else {
                        "chat.menu.inviteToParty"
                    }))
                    .on_click(move |_, _, cx| {
                        core.read(cx).dispatch(if party_member {
                            LobbyCommand::KickPartyMember { player_id }
                        } else {
                            LobbyCommand::InviteToParty { player_id }
                        });
                    }),
                );
            }
            // Last and apart, as in the chat's player menu.
            let target = self.clone();
            menu = menu
                .separator()
                .item(
                    PopupMenuItem::new(t("chat.menu.reportPlayer")).on_click(move |_, _, cx| {
                        crate::reporting::open_report(
                            &target.core,
                            player_id,
                            target.name.clone(),
                            None,
                            cx,
                        );
                    }),
                );
        }
        menu
    }
}

type RowAction = Rc<dyn Fn(&TourneyPlayer, &mut Window, &mut App) -> AnyElement>;

/// A trailing per-player control, for example the draft's Pick button.
pub struct PlayerTableAction {
    pub heading: String,
    pub render: RowAction,
}

/// Virtual entrant table shared by Players and Teams.
pub struct PlayerTable<'a> {
    pub event: &'a Tourney,
    pub state: &'a TourneyState,
    pub players: Vec<&'a TourneyPlayer>,
    pub show_team: bool,
    pub show_standing: bool,
    pub action: Option<PlayerTableAction>,
}

#[derive(Clone, Copy)]
enum Column {
    Rank,
    Player,
    Discord,
    Rating,
    Team,
    Standing,
    Action,
}

impl Column {
    fn label(self) -> &'static str {
        match self {
            Self::Rank => "tournaments.entrants.rank",
            Self::Player => "tournaments.entrants.player",
            Self::Discord => "tournaments.entrants.discord",
            Self::Rating => "tournaments.entrants.ratingColumn",
            Self::Team => "tournaments.entrants.team",
            Self::Standing => "tournaments.entrants.standing",
            Self::Action => "",
        }
    }

    fn cell(self, cell: Div) -> Div {
        match self {
            Self::Rank => cell.w(px(32.)).flex_none(),
            Self::Rating => cell.w(px(64.)).flex_none(),
            Self::Action => cell.w(px(76.)).flex_none(),
            Self::Player => cell.flex_1().min_w(px(76.)),
            Self::Team | Self::Discord | Self::Standing => cell.flex_1().min_w_0(),
        }
    }
}

struct RosterRow {
    player: TourneyPlayer,
    profile: Option<PlayerSummary>,
    team: Option<String>,
    seed: Option<i32>,
    checked_in: bool,
    place: Option<i32>,
    own_team: bool,
}

impl PlayerTable<'_> {
    /// Keep the scroll viewport bounded and create only the rows GPUI draws.
    pub fn render(
        mut self,
        id: impl Into<SharedString>,
        max_height: Pixels,
        core: &Entity<Core>,
        cx: &App,
    ) -> AnyElement {
        let id = id.into();
        let colors = tokens(cx);
        let mut columns = vec![Column::Rank, Column::Player];
        if self.players.iter().any(|player| !player.discord.is_empty()) {
            columns.push(Column::Discord);
        }
        columns.push(Column::Rating);
        if self.show_team {
            columns.push(Column::Team);
        }
        if self.show_standing {
            columns.push(Column::Standing);
        }
        if self.action.is_some() {
            columns.push(Column::Action);
        }
        self.players.sort_by_key(|player| Reverse(player.rating));
        let teams_by_id: std::collections::HashMap<
            &str,
            (&faf_domain::state::tourney::TourneyTeam, String),
        > = self
            .event
            .teams
            .iter()
            .map(|team| {
                let name = team.display_name(&self.event.players);
                let label = if name.is_empty() {
                    team.id.clone()
                } else {
                    name
                };
                (team.id.as_str(), (team, label))
            })
            .collect();
        let rows: Vec<_> = self
            .players
            .into_iter()
            .map(|player| {
                let team_entry = player.team_id.as_deref().and_then(|id| teams_by_id.get(id));
                let team = team_entry.map(|(team, _)| *team);
                RosterRow {
                    player: player.clone(),
                    profile: self.state.profile_of(player).cloned(),
                    team: team_entry.map(|(_, label)| label.clone()),
                    seed: team.and_then(|team| (team.seed > 0).then_some(team.seed)),
                    checked_in: team.is_some_and(|team| team.checked_in),
                    place: team.and_then(|team| team.final_rank),
                    own_team: team.is_some_and(|team| {
                        self.event.viewer.member_team_id.as_deref() == Some(team.id.as_str())
                    }),
                }
            })
            .collect();
        let core = core.clone();
        let header = div()
            .flex()
            .items_center()
            .h(px(24.))
            .id("roster-head")
            .role(Role::Row)
            .border_b_1()
            .border_color(colors.border)
            .children(columns.iter().copied().enumerate().map(|(index, column)| {
                let label = if matches!(column, Column::Action) {
                    self.action
                        .as_ref()
                        .map_or_else(String::new, |action| action.heading.clone())
                } else {
                    t(column.label())
                };
                column
                    .cell(
                        div()
                            .px(colors.space(2))
                            .min_w_0()
                            .truncate()
                            .text_size(px(11.))
                            .text_color(colors.muted)
                            .font_weight(FontWeight::SEMIBOLD),
                    )
                    .id(("roster-column", index))
                    .role(Role::ColumnHeader)
                    .aria_label(label.clone())
                    .child(label.to_uppercase())
            }));
        let len = rows.len();
        let action = self.action;
        let list = uniform_list(
            "roster-rows",
            len,
            move |range: Range<usize>, window, cx| {
                range
                    .map(|index| {
                        rows[index].render(index, &columns, action.as_ref(), &core, window, cx)
                    })
                    .collect::<Vec<_>>()
            },
        )
        .w_full()
        .h(px(ROW_HEIGHT * len as f32).min(max_height));
        div()
            .id(id)
            .role(Role::Table)
            .flex()
            .flex_col()
            .min_w_0()
            .text_size(px(13.))
            .child(header)
            .child(list)
            .into_any_element()
    }
}

impl RosterRow {
    fn render(
        &self,
        rank: usize,
        columns: &[Column],
        action: Option<&PlayerTableAction>,
        core: &Entity<Core>,
        window: &mut Window,
        cx: &mut App,
    ) -> AnyElement {
        let palette = tokens(cx).clone();
        let target = PlayerTarget {
            core: core.clone(),
            id: self.player.faf_id,
            name: self
                .profile
                .as_ref()
                .map_or(&self.player.name, |player| &player.login)
                .clone(),
        };
        div()
            .id(("roster-row", rank))
            .role(Role::Row)
            .w_full()
            .flex()
            .items_center()
            .h(px(ROW_HEIGHT))
            .when(rank > 0, |row| {
                row.border_t_1().border_color(palette.border)
            })
            .when(self.own_team, |row| row.bg(palette.surface_raised))
            .children(columns.iter().copied().enumerate().map(|(index, column)| {
                let content = match column {
                    Column::Rank => div()
                        .text_color(palette.muted)
                        .child((rank + 1).to_string())
                        .into_any_element(),
                    Column::Player => self.identity(core, cx).into_any_element(),
                    Column::Discord => div()
                        .flex()
                        .items_center()
                        .gap(palette.space(1))
                        .min_w_0()
                        .text_color(palette.muted)
                        .when(!self.player.discord.is_empty(), |cell| {
                            cell.child(icon("discord").size(px(13.)))
                        })
                        .child(div().truncate().child(if self.player.discord.is_empty() {
                            NA.to_owned()
                        } else {
                            self.player.discord.clone()
                        }))
                        .into_any_element(),
                    Column::Rating => self.rating_cell(&palette).into_any_element(),
                    Column::Team => div()
                        .text_color(palette.muted)
                        .truncate()
                        .child(self.team.clone().unwrap_or_else(|| NA.to_owned()))
                        .into_any_element(),
                    Column::Standing => self.standing(&palette).into_any_element(),
                    Column::Action => action.map_or_else(
                        || div().into_any_element(),
                        |action| (action.render)(&self.player, window, cx),
                    ),
                };
                column
                    .cell(div().px(palette.space(2)).min_w_0().overflow_hidden())
                    .id(("roster-cell", index))
                    .role(Role::Cell)
                    .child(content)
            }))
            .context_menu(move |menu, _, cx| target.menu(menu, cx))
            .into_any_element()
    }

    /// The tournament's own rating, which decides seeding, with the account's
    /// actual rating beside it where the event capped it.
    fn rating_cell(&self, palette: &Tokens) -> Stateful<Div> {
        let hint = |key: &'static str| {
            move |window: &mut Window, cx: &mut App| {
                gpui_kit::component::tooltip::Tooltip::new(t(key)).build(window, cx)
            }
        };
        let cell = div()
            .id(SharedString::from(format!(
                "roster-rating-{}",
                self.player.id
            )))
            .flex()
            .gap(palette.space(1));
        match (self.player.rating, self.player.rating_actual) {
            (Some(rating), actual) => cell
                .tooltip(hint("tournaments.entrants.rating"))
                .child(rating.to_string())
                .children(actual.filter(|actual| *actual != rating).map(|actual| {
                    div()
                        .id(SharedString::from(format!(
                            "roster-rating-actual-{}",
                            self.player.id
                        )))
                        .text_color(palette.muted)
                        .child(format!("({actual})"))
                        .tooltip(hint("tournaments.entrants.capped"))
                })),
            _ => cell.text_color(palette.muted).child(NA),
        }
    }

    fn identity(&self, core: &Entity<Core>, cx: &App) -> Div {
        let colors = tokens(cx);
        div()
            .flex()
            .items_center()
            .gap(colors.space(1))
            .min_w_0()
            .child(entrant_name(
                SharedString::from(format!("roster-entrant-{}", self.player.id)),
                &self.player.name,
                self.player.faf_id,
                self.profile.as_ref(),
                core,
                cx,
            ))
            .when(!self.player.note.is_empty(), |row| {
                row.child(
                    div()
                        .truncate()
                        .text_color(colors.muted)
                        .child(format!("({})", self.player.note)),
                )
            })
            .when(self.player.pending, |row| {
                row.child(badge(
                    t("tournaments.entrants.pending"),
                    colors.warn,
                    colors,
                ))
            })
            .when(self.player.late, |row| {
                row.child(badge(t("tournaments.entrants.late"), colors.muted, colors))
            })
            .when(self.player.manual, |row| {
                row.child(
                    badge(t("tournaments.entrants.manualShort"), colors.muted, colors)
                        .id("manual-entrant")
                        .aria_label(t("tournaments.entrants.manual")),
                )
            })
    }

    fn standing(&self, colors: &Tokens) -> Div {
        div()
            .flex()
            .items_center()
            .gap(colors.space(1))
            .when_some(self.seed, |cell, seed| {
                cell.child(div().text_color(colors.muted).truncate().child(t_args(
                    "tournaments.entrants.seed",
                    &[("seed", &seed.to_string())],
                )))
            })
            .when(self.checked_in, |cell| {
                cell.child(badge(
                    t("tournaments.entrants.checkedIn"),
                    colors.ok,
                    colors,
                ))
            })
            .when_some(self.place, |cell, place| {
                cell.child(badge(
                    t_args(
                        "tournaments.entrants.finalRank",
                        &[("rank", &place.to_string())],
                    ),
                    colors.muted,
                    colors,
                ))
            })
    }
}

fn badge(label: String, ink: Hsla, colors: &Tokens) -> Div {
    div()
        .px(colors.space(1))
        .rounded(colors.radius("pill"))
        .bg(colors.surface_raised)
        .text_color(ink)
        .text_size(px(11.))
        .truncate()
        .child(label)
}
