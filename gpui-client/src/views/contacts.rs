//! Friends and foes management dialog, ported from
//! `ui/src/features/contacts/ContactsDialog.tsx` and `contactRows.ts`.
//!
//! Driven by `AppState::social.contacts` and `SocialCommand`s. Mounted at the
//! shell level so both the Chat header button and the shell profile menu open
//! the same dialog through `SocialCommand::SetContactsOpen { open: true }`.

use crate::menu::AccessibleMenu;
use std::collections::{HashMap, HashSet};
use std::ops::Range;

use faf_domain::state::{
    replays::LiveReplayTarget, settings::PreferenceList, ChatCommand, ChatStatus, Game,
    LobbyCommand, LobbyStatus, NavCommand, Relation, ReplayCommand, SettingsCommand, SocialCommand,
    SocialState, Tab,
};
use gpui_kit::component::button::ButtonVariants;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::menu::{ContextMenuExt, PopupMenu, PopupMenuItem};
use gpui_kit::component::{Disableable, Sizable};
use gpui_kit::prelude::*;
use gpui_kit::*;

use crate::core::{Core, Slice, StateChanged};
use crate::i18n::{t, t_args, ActiveLanguage};
use crate::theme::{icon, tokens, Tokens};
use crate::views::leaderboard::player_card;

/// One row in the Contacts list (friends or foes).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ContactRow {
    pub key: String,
    pub login: Option<String>,
    pub player_id: Option<i32>,
    pub online: bool,
    pub avatar_url: String,
    pub avatar_tooltip: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PresenceKind {
    Online,
    Offline,
    Unknown,
}

/// Shared lookup tables built once per refresh and reused for both friends and foes.
struct DirectoryIndex<'a> {
    ids: HashMap<String, i32>,
    avatars: HashMap<String, (&'a str, &'a str)>,
}

impl<'a> DirectoryIndex<'a> {
    fn from_social(social: &'a SocialState) -> Self {
        let mut ids: HashMap<String, i32> = HashMap::with_capacity(
            social.players.len() + social.contacts.entries.len() + social.login_lookups.len(),
        );
        for lookup in &social.login_lookups {
            if let Some(id) = lookup.id {
                ids.insert(lookup.login.to_ascii_lowercase(), id);
            }
        }
        for contact in &social.contacts.entries {
            if let Some(login) = &contact.login {
                ids.insert(login.to_ascii_lowercase(), contact.player_id);
            }
        }
        let mut avatars: HashMap<String, (&'a str, &'a str)> =
            HashMap::with_capacity(social.players.len());
        for player in &social.players {
            let lower = player.login.to_ascii_lowercase();
            ids.insert(lower.clone(), player.id);
            avatars.insert(
                lower,
                (player.avatar_url.as_str(), player.avatar_tooltip.as_str()),
            );
        }
        Self { ids, avatars }
    }
}

/// Relations drive membership; the live directory only supplies presence.
/// Ported from `ui/src/features/contacts/contactRows.ts`.
#[cfg(test)]
pub(crate) fn contact_rows(
    social: &SocialState,
    relation: Relation,
    online: &HashSet<String>,
) -> Vec<ContactRow> {
    let index = DirectoryIndex::from_social(social);
    contact_rows_with_index(social, relation, online, &index)
}

fn contact_rows_with_index(
    social: &SocialState,
    relation: Relation,
    online: &HashSet<String>,
    index: &DirectoryIndex<'_>,
) -> Vec<ContactRow> {
    let names = match relation {
        Relation::Friend => &social.friends,
        Relation::Foe => &social.foes,
    };
    let contacts = &social.contacts.entries;

    let mut by_key: HashMap<String, ContactRow> = HashMap::with_capacity(names.len());
    for login in names {
        let key = login.to_ascii_lowercase();
        let (avatar_url, avatar_tooltip) = index.avatars.get(&key).copied().unwrap_or(("", ""));
        by_key.insert(
            key.clone(),
            ContactRow {
                key: format!("login:{key}"),
                login: Some(login.clone()),
                player_id: index.ids.get(&key).copied(),
                online: online.contains(&key),
                avatar_url: avatar_url.to_owned(),
                avatar_tooltip: avatar_tooltip.to_owned(),
            },
        );
    }

    let mut result: Vec<ContactRow> = by_key.into_values().collect();
    let mut unresolved = HashSet::new();
    for contact in contacts {
        if contact.relation == relation
            && contact.login.is_none()
            && unresolved.insert(contact.player_id)
        {
            result.push(ContactRow {
                key: format!("id:{}", contact.player_id),
                login: None,
                player_id: Some(contact.player_id),
                online: false,
                avatar_url: String::new(),
                avatar_tooltip: String::new(),
            });
        }
    }

    // `row.key` already stores `"login:<ascii-lowercase>"` when `login` is `Some`,
    // avoiding per-comparison lowercase allocations in the common ASCII case.
    result.sort_by(|a, b| {
        b.online
            .cmp(&a.online)
            .then_with(|| match (a.login.as_deref(), b.login.as_deref()) {
                (Some(l), Some(r)) if l.is_ascii() && r.is_ascii() => a.key.cmp(&b.key),
                (Some(l), Some(r)) => l.to_lowercase().cmp(&r.to_lowercase()),
                (Some(_), None) => std::cmp::Ordering::Less,
                (None, Some(_)) => std::cmp::Ordering::Greater,
                (None, None) => std::cmp::Ordering::Equal,
            })
            .then_with(|| a.player_id.unwrap_or(0).cmp(&b.player_id.unwrap_or(0)))
    });
    result
}

fn filter_contact_indices(rows: &[ContactRow], query: &str) -> Vec<usize> {
    let needle = query.trim().to_lowercase();
    if needle.is_empty() {
        return (0..rows.len()).collect();
    }
    rows.iter()
        .enumerate()
        .filter(|(_, row)| {
            let id_text = row.player_id.map_or_else(String::new, |id| id.to_string());
            let haystack =
                format!("{} {}", row.login.as_deref().unwrap_or(""), id_text).to_lowercase();
            haystack.contains(&needle)
        })
        .map(|(ix, _)| ix)
        .collect()
}

/// Filter contact rows against a search string (case-insensitive over login and account ID).
#[cfg(test)]
pub(crate) fn filter_contact_rows(rows: &[ContactRow], query: &str) -> Vec<ContactRow> {
    filter_contact_indices(rows, query)
        .into_iter()
        .map(|ix| rows[ix].clone())
        .collect()
}

fn contact_presence(row: &ContactRow, presence_known: bool) -> PresenceKind {
    if row.login.is_none() {
        PresenceKind::Unknown
    } else if row.online {
        PresenceKind::Online
    } else if presence_known {
        PresenceKind::Offline
    } else {
        PresenceKind::Unknown
    }
}

fn contact_display_name(row: &ContactRow) -> String {
    match &row.login {
        Some(login) => login.clone(),
        None => {
            let id = row
                .player_id
                .map_or_else(String::new, |value| value.to_string());
            t_args("contacts.unknownAccount", &[("id", &id)])
        }
    }
}

fn initial_of(login: Option<&str>) -> String {
    login
        .and_then(|name| name.chars().next())
        .map_or_else(|| "?".to_owned(), |ch| ch.to_uppercase().to_string())
}

#[derive(Default, PartialEq, Eq)]
struct ContactsSnapshot {
    open: bool,
    refreshing: bool,
    ready: bool,
    presence_known: bool,
    unresolved: bool,
    friends: Vec<ContactRow>,
    foes: Vec<ContactRow>,
}

pub struct ContactsDialog {
    core: Entity<Core>,
    snapshot: ContactsSnapshot,
    tab: Relation,
    search: Entity<InputState>,
    query: String,
    filtered: Vec<usize>,
    tab_focus: [FocusHandle; 2],
    _subscriptions: Vec<Subscription>,
}

impl ContactsDialog {
    pub fn new(core: Entity<Core>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder(t("contacts.search")));
        let subscriptions = vec![
            cx.subscribe_in(&search, window, |this, input, event, _, cx| {
                if matches!(event, InputEvent::Change) {
                    this.query = input.read(cx).value().to_string();
                    this.rebuild_filtered();
                    cx.notify();
                }
            }),
            cx.subscribe_in(
                &core,
                window,
                |this, _, event: &StateChanged, window, cx| {
                    // While closed, only `Slice::Social` can open the dialog.
                    if !this.snapshot.open && !event.touches(Slice::Social) {
                        return;
                    }
                    if event.touches(Slice::Social)
                        || event.touches(Slice::Lobby)
                        || event.touches(Slice::Chat)
                        || event.touches(Slice::Auth)
                    {
                        this.refresh(event, window, cx);
                    }
                },
            ),
            cx.observe_global_in::<ActiveLanguage>(window, |this, window, cx| {
                this.search.update(cx, |input, cx| {
                    input.set_placeholder(t("contacts.search"), window, cx);
                });
                cx.notify();
            }),
        ];

        let mut dialog = Self {
            core,
            snapshot: ContactsSnapshot::default(),
            tab: Relation::Friend,
            search,
            query: String::new(),
            filtered: Vec::new(),
            tab_focus: [cx.focus_handle(), cx.focus_handle()],
            _subscriptions: subscriptions,
        };
        dialog.refresh(&StateChanged([Slice::All].into()), window, cx);
        dialog
    }

    pub fn is_open(&self) -> bool {
        self.snapshot.open
    }

    pub fn handle_escape(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.snapshot.open {
            return false;
        }
        self.close(cx);
        true
    }

    fn close(&self, cx: &App) {
        self.core
            .read(cx)
            .dispatch(SocialCommand::SetContactsOpen { open: false });
    }

    fn refresh(&mut self, event: &StateChanged, window: &mut Window, cx: &mut Context<Self>) {
        let was_open = self.snapshot.open;
        let was_ready = self.snapshot.ready;
        let lobby_only = event.touches(Slice::Lobby)
            && !event.touches(Slice::Social)
            && !event.touches(Slice::Chat)
            && !event.touches(Slice::Auth);
        let next = self.core.read(cx).read(|state| {
            let social = &state.social;
            let open = social.contacts.open;
            if !open {
                return Some(ContactsSnapshot::default());
            }
            let ready = state.lobby.status == LobbyStatus::Connected;
            if was_open && lobby_only && ready == was_ready {
                return None;
            }
            let self_login = state
                .auth
                .player
                .as_ref()
                .map_or("", |player| player.name.as_str());
            let mut online: HashSet<String> = social
                .players
                .iter()
                .map(|player| player.login.to_ascii_lowercase())
                .collect();
            for channel in &state.chat.channels {
                for user in &channel.users {
                    online.insert(user.name.to_ascii_lowercase());
                }
            }
            let presence_known = ready
                && social
                    .players
                    .iter()
                    .any(|player| !player.login.eq_ignore_ascii_case(self_login));
            let unresolved = social
                .contacts
                .entries
                .iter()
                .any(|entry| entry.login.is_none());
            let index = DirectoryIndex::from_social(social);
            Some(ContactsSnapshot {
                open,
                refreshing: social.contacts.refreshing,
                ready,
                presence_known,
                unresolved,
                friends: contact_rows_with_index(social, Relation::Friend, &online, &index),
                foes: contact_rows_with_index(social, Relation::Foe, &online, &index),
            })
        });
        let Some(next) = next else {
            return;
        };
        if !was_open && !next.open {
            return;
        }
        if next == self.snapshot {
            return;
        }
        let opened_now = !was_open && next.open;
        self.snapshot = next;
        if opened_now {
            self.tab = Relation::Friend;
            self.query.clear();
            self.search
                .update(cx, |input, cx| input.set_value("", window, cx));
        }
        self.rebuild_filtered();
        cx.notify();
    }

    fn rebuild_filtered(&mut self) {
        let source = match self.tab {
            Relation::Friend => &self.snapshot.friends,
            Relation::Foe => &self.snapshot.foes,
        };
        self.filtered = filter_contact_indices(source, &self.query);
    }

    fn set_tab(&mut self, tab: Relation, cx: &mut Context<Self>) {
        if self.tab != tab {
            self.tab = tab;
            self.rebuild_filtered();
            cx.notify();
        }
    }

    pub fn render_overlay(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self.snapshot.open {
            return None;
        }
        let colors = tokens(cx).clone();
        let viewport = window.viewport_size();
        let panel_w = (viewport.width - px(32.)).clamp(px(0.), px(640.));
        let panel_h = (viewport.height * 0.85).min(px(680.));

        let header = div().flex_none().pr(colors.space(4)).child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(colors.space(2))
                .child(
                    div()
                        .id("contacts-title")
                        .role(Role::Heading)
                        .aria_level(2)
                        .text_size(px(18.0))
                        .line_height(relative(1.45))
                        .font_weight(FontWeight::BOLD)
                        .text_color(colors.text)
                        .child(t("contacts.title")),
                )
                .child(
                    div()
                        .text_size(px(13.0))
                        .line_height(relative(1.45))
                        .text_color(colors.muted)
                        .child(t("contacts.description")),
                ),
        );

        let tabs = self.render_tabs(&colors, cx);

        let search_bar = div().flex_none().w_full().child(
            Input::new(&self.search)
                .small()
                .min_h(px(36.))
                .px(px(10.))
                .gap(colors.space(2))
                .text_size(px(13.))
                .bg(colors.surface)
                .border_color(colors.border)
                .rounded(colors.radius("md"))
                .prefix(icon("search").size(px(16.)).text_color(colors.muted))
                .cleanable(true)
                .aria_label(t("contacts.search")),
        );

        let query_active = !self.query.trim().is_empty();
        let empty_text = if query_active {
            t("contacts.noMatches")
        } else if self.tab == Relation::Friend {
            t("contacts.noFriends")
        } else {
            t("contacts.noFoes")
        };

        let results = div()
            .id("contacts-results")
            .role(Role::TabPanel)
            .aria_label(t(match self.tab {
                Relation::Friend => "chat.category.friends",
                Relation::Foe => "chat.category.foes",
            }))
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .pr(px(11.))
            .map(|panel| {
                if self.filtered.is_empty() {
                    panel.child(
                        div()
                            .px(colors.space(2))
                            .py(colors.space(4))
                            .text_size(px(13.0))
                            .text_color(colors.muted)
                            .child(empty_text),
                    )
                } else {
                    panel.child(
                        div()
                            .id("contacts-list")
                            .role(Role::List)
                            .aria_label(t("contacts.title"))
                            .flex_1()
                            .min_h_0()
                            .flex()
                            .flex_col()
                            .child(
                                uniform_list(
                                    "contacts-list-rows",
                                    self.filtered.len(),
                                    cx.processor(Self::render_rows),
                                )
                                .flex_1()
                                .w_full(),
                            ),
                    )
                }
            });

        let panel = div()
            .id("contacts-modal")
            .role(Role::Dialog)
            .aria_label(t("contacts.title"))
            .relative()
            .w(panel_w)
            .h(panel_h)
            .flex()
            .flex_col()
            .overflow_hidden()
            .gap(colors.space(3))
            .p(colors.space(3) * 2.)
            .bg(colors.surface)
            .border_1()
            .border_color(colors.border)
            .rounded(colors.radius("xl"))
            .shadow(colors.popover_shadow())
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(header)
            .child(tabs)
            .child(search_bar)
            .when(!self.snapshot.ready, |dialog| {
                dialog.child(
                    div()
                        .id("contacts-disconnected")
                        .role(Role::Status)
                        .aria_label(t("contacts.disconnected"))
                        .text_size(px(13.0))
                        .text_color(colors.muted)
                        .child(t("contacts.disconnected")),
                )
            })
            .when(self.snapshot.unresolved, |dialog| {
                let button_label = t(if self.snapshot.refreshing {
                    "contacts.loadingNames"
                } else {
                    "contacts.retryNames"
                });
                let disabled = !self.snapshot.ready || self.snapshot.refreshing;
                dialog.child(
                    div()
                        .id("contacts-unresolved")
                        .role(Role::Status)
                        .aria_label(t("contacts.unresolved"))
                        .flex_none()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(colors.space(2))
                        .child(
                            div()
                                .min_w_0()
                                .text_size(px(13.0))
                                .text_color(colors.text)
                                .child(t("contacts.unresolved")),
                        )
                        .child(
                            crate::controls::button("contacts-retry-names")
                                .ghost()
                                .h(px(32.))
                                .border_1()
                                .border_color(colors.border)
                                .label(button_label)
                                .disabled(disabled)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.core.read(cx).dispatch(SocialCommand::ResolveContacts);
                                })),
                        ),
                )
            })
            .child(results)
            .child(
                div()
                    .absolute()
                    .top(colors.space(2))
                    .right(colors.space(2))
                    .child(
                        crate::controls::button("contacts-close")
                            .ghost()
                            .size(px(28.))
                            .text_color(colors.muted)
                            .icon(icon("close").size(px(18.)))
                            .accessibility_label(t("common.close"))
                            .tooltip(t("common.close"))
                            .on_click(cx.listener(|this, _, _, cx| this.close(cx))),
                    ),
            );

        Some(
            div()
                .id("contacts-modal-backdrop")
                .absolute()
                .inset_0()
                .bg(colors.color("picture-backdrop").opacity(0.68))
                .flex()
                .items_center()
                .justify_center()
                .p(colors.space(4))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, _, cx| this.close(cx)),
                )
                .child(panel)
                .into_any_element(),
        )
    }

    fn render_tabs(&self, colors: &Tokens, cx: &mut Context<Self>) -> impl IntoElement {
        let items = [
            (
                Relation::Friend,
                t("chat.category.friends"),
                self.snapshot.friends.len(),
            ),
            (
                Relation::Foe,
                t("chat.category.foes"),
                self.snapshot.foes.len(),
            ),
        ];
        div()
            .id("contacts-tabs")
            .role(Role::TabList)
            .aria_label(t("contacts.title"))
            .flex_none()
            .flex()
            .items_center()
            .gap(colors.space(1))
            .border_b_1()
            .border_color(colors.border)
            .children(
                items
                    .into_iter()
                    .enumerate()
                    .map(|(index, (tab, label, count))| {
                        let active = self.tab == tab;
                        let focus = self.tab_focus[index].clone().tab_stop(active);
                        let next_focus = self.tab_focus.clone();
                        let aria = format!("{label} {count}");
                        div()
                            .id(("contacts-tab", index))
                            .role(Role::Tab)
                            .aria_selected(active)
                            .aria_label(aria)
                            .track_focus(&focus)
                            .flex()
                            .items_center()
                            .gap(colors.space(2))
                            .h(px(42.))
                            .px(px(14.))
                            .mb(px(-1.))
                            .border_b_2()
                            .border_color(if active {
                                colors.text
                            } else {
                                gpui_kit::transparent_black()
                            })
                            .text_color(if active { colors.text } else { colors.muted })
                            .text_size(px(13.))
                            .font_weight(FontWeight(550.))
                            .hover(|s| s.text_color(colors.text))
                            .focus_visible(|s| {
                                s.bg(colors.surface_hover).border_color(colors.accent)
                            })
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, _, cx| this.set_tab(tab, cx)))
                            .on_key_down(cx.listener(
                                move |this, event: &KeyDownEvent, window, cx| {
                                    let Some(target) =
                                        crate::tab_keys::tab_key_target(event, index, 2)
                                    else {
                                        return;
                                    };
                                    let next = if target == 0 {
                                        Relation::Friend
                                    } else {
                                        Relation::Foe
                                    };
                                    this.set_tab(next, cx);
                                    next_focus[target].focus(window, cx);
                                    cx.stop_propagation();
                                },
                            ))
                            .child(label)
                            .child(
                                div()
                                    .min_w(px(20.))
                                    .h(px(18.))
                                    .px(px(5.))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .rounded(colors.radius("sm") - px(2.))
                                    .bg(colors.surface_raised)
                                    .text_size(px(11.))
                                    .text_color(colors.muted)
                                    .child(count.to_string()),
                            )
                    }),
            )
    }

    fn render_rows(
        &mut self,
        range: Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let colors = tokens(cx).clone();
        let narrow = window.viewport_size().width <= px(480.);
        let body_size = window.text_style().font_size;
        let action_button = |id, key| {
            crate::controls::button(id)
                .ghost()
                .h(px(32.))
                .px(colors.space(3))
                .border_1()
                .border_color(colors.border)
                .child(
                    div()
                        .text_size(body_size)
                        .font_weight(FontWeight::MEDIUM)
                        .child(t(key)),
                )
        };
        let tab = self.tab;
        let ready = self.snapshot.ready;
        let presence_known = self.snapshot.presence_known;
        let core = self.core.clone();

        let source = match self.tab {
            Relation::Friend => &self.snapshot.friends,
            Relation::Foe => &self.snapshot.foes,
        };

        range
            .filter_map(|ix| self.filtered.get(ix).and_then(|&row_ix| source.get(row_ix)))
            .map(|row| {
                let name = contact_display_name(row);
                let presence = contact_presence(row, presence_known);
                let status_text = t(if row.login.is_none() {
                    "contacts.nameUnavailable"
                } else {
                    match presence {
                        PresenceKind::Online => "contacts.online",
                        PresenceKind::Offline => "contacts.offline",
                        PresenceKind::Unknown => "contacts.presenceUnknown",
                    }
                });
                let remove_aria = t_args(
                    if tab == Relation::Friend {
                        "contacts.removeFriend"
                    } else {
                        "contacts.removeFoe"
                    },
                    &[("name", &name)],
                );
                let actions_aria = t_args("contacts.actionsFor", &[("name", &name)]);

                let avatar_box = {
                    let dot = div()
                        .absolute()
                        .right_0()
                        .bottom_0()
                        .w(px(8.0))
                        .h(px(8.0))
                        .rounded(px(999.0))
                        .shadow(vec![BoxShadow {
                            color: colors.surface,
                            offset: point(px(0.), px(0.)),
                            blur_radius: px(0.),
                            spread_radius: px(2.),
                            inset: false,
                        }])
                        .map(|el| match presence {
                            PresenceKind::Online => el.bg(colors.ok),
                            PresenceKind::Offline => el.bg(colors.muted),
                            PresenceKind::Unknown => {
                                el.bg(colors.surface).border_1().border_color(colors.muted)
                            }
                        });
                    let mut frame = div()
                        .id(SharedString::from(format!("contact-avatar-{}", row.key)))
                        .relative()
                        .flex_none()
                        .w(px(40.0))
                        .h(px(32.0))
                        .flex()
                        .items_center()
                        .justify_center();
                    if !row.avatar_url.is_empty() {
                        frame =
                            frame.child(crate::avatar::avatar(row.avatar_url.clone(), 40., 28.));
                        if !row.avatar_tooltip.is_empty() {
                            let tip = row.avatar_tooltip.clone();
                            frame = frame.tooltip(move |window, cx| {
                                gpui_kit::component::tooltip::Tooltip::new(tip.clone())
                                    .build(window, cx)
                            });
                        }
                    } else {
                        frame = frame.child(
                            div()
                                .w(px(28.0))
                                .h(px(28.0))
                                .rounded(px(999.0))
                                .bg(colors.accent)
                                .flex()
                                .items_center()
                                .justify_center()
                                .text_size(px(11.))
                                .font_weight(FontWeight(650.))
                                .text_color(colors.accent_contrast)
                                .child(initial_of(row.login.as_deref())),
                        );
                    }
                    frame.child(dot)
                };

                let open_profile_disabled = row.player_id.is_none() && row.login.is_none();
                let profile_id = row.player_id;
                let profile_login = row.login.clone().unwrap_or_default();
                let name_btn =
                    base::Button::new(SharedString::from(format!("contact-name-{}", row.key)))
                        .max_w_full()
                        .truncate()
                        .line_height(relative(1.45))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(colors.text)
                        .hover(|name| name.underline())
                        .active(|name| name.opacity(0.8))
                        .accessibility_label(name.clone())
                        .disabled(open_profile_disabled)
                        .child(name.clone())
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.close(cx);
                            player_card::open(
                                &this.core,
                                profile_id,
                                profile_login.clone(),
                                None,
                                window,
                                cx,
                            );
                        }));

                let remove_id = row.player_id;
                let remove_login = row.login.clone().unwrap_or_default();
                let remove_btn = action_button(
                    SharedString::from(format!("contact-remove-{}", row.key)),
                    "contacts.remove",
                )
                .accessibility_label(remove_aria.clone())
                .tooltip(remove_aria)
                .disabled(!ready || remove_id.is_none())
                .on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(player_id) = remove_id {
                        this.core.read(cx).dispatch(SocialCommand::SetRelation {
                            player_id,
                            login: remove_login.clone(),
                            relation: tab,
                            member: false,
                        });
                    }
                }));

                let actions_btn = row.login.as_ref().map(|login| {
                    let core = core.clone();
                    let login = login.clone();
                    let known_id = row.player_id;
                    action_button(
                        SharedString::from(format!("contact-actions-{}", row.key)),
                        "contacts.actions",
                    )
                    .accessibility_label(actions_aria.clone())
                    .tooltip(actions_aria)
                    .accessible_menu(move |menu, _, cx| {
                        contact_player_menu(menu, &core, &login, known_id, cx)
                    })
                });

                let row_el = div()
                    .id(SharedString::from(format!("contact-row-{}", row.key)))
                    .role(Role::ListItem)
                    .aria_label(format!("{name}, {status_text}"))
                    .w_full()
                    .h(px(if narrow { 111. } else { 67. }))
                    .flex()
                    .items_center()
                    .gap(colors.space(3))
                    .px(colors.space(2))
                    .when(narrow, |row| row.flex_wrap().py(colors.space(3)))
                    .border_b_1()
                    .border_color(colors.border)
                    .child(avatar_box)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .items_start()
                            .gap(colors.space(1))
                            .child(name_btn)
                            .child(
                                div()
                                    .text_size(px(12.0))
                                    .line_height(relative(1.45))
                                    .text_color(colors.muted)
                                    .child(status_text),
                            ),
                    )
                    .child(
                        div()
                            .flex_none()
                            .flex()
                            .items_center()
                            .when(narrow, |actions| actions.w_full().justify_end())
                            .gap(colors.space(2))
                            .child(remove_btn)
                            .children(actions_btn),
                    );

                if let Some(login) = row.login.clone() {
                    let core = core.clone();
                    let known_id = row.player_id;
                    row_el
                        .context_menu(move |menu, _, cx| {
                            contact_player_menu(menu, &core, &login, known_id, cx)
                        })
                        .into_any_element()
                } else {
                    row_el.into_any_element()
                }
            })
            .collect()
    }
}

fn find_player_game(open: &[Game], live: &[Game], name: &str) -> Option<(Game, bool)> {
    for (is_live, list) in [(true, live), (false, open)] {
        if let Some(game) = list.iter().rev().find(|game| {
            game.host.eq_ignore_ascii_case(name)
                || game
                    .teams
                    .values()
                    .flatten()
                    .any(|player| player.eq_ignore_ascii_case(name))
        }) {
            return Some((game.clone(), is_live));
        }
    }
    None
}

/// Account actions menu for a contact row, reusing the known offline account id
/// without issuing an extra `LookUpLogin` and closing Contacts before navigating.
fn contact_player_menu(
    mut menu: PopupMenu,
    core: &Entity<Core>,
    name: &str,
    known_id: Option<i32>,
    cx: &App,
) -> PopupMenu {
    let (
        id,
        lookup_needed,
        is_self,
        chat_connected,
        friend,
        foe,
        muted,
        in_party,
        may_invite,
        game,
    ) = core.read(cx).read(|state| {
        let self_name = if state.chat.username.is_empty() {
            state
                .auth
                .player
                .as_ref()
                .map_or("", |player| player.name.as_str())
        } else {
            &state.chat.username
        };
        let lookup = state
            .social
            .login_lookups
            .iter()
            .rev()
            .find(|item| item.login.eq_ignore_ascii_case(name));
        let contact_id = state
            .social
            .contacts
            .entries
            .iter()
            .find(|entry| {
                entry
                    .login
                    .as_deref()
                    .is_some_and(|login| login.eq_ignore_ascii_case(name))
            })
            .map(|entry| entry.player_id);
        let id = known_id
            .or_else(|| state.social.player(name).map(|player| player.id))
            .or(contact_id)
            .or_else(|| lookup.and_then(|item| item.id));
        let owner = state.lobby.party.owner_id;
        let own_id = state.auth.player.as_ref().map(|player| player.id);
        (
            id,
            id.is_none() && lookup.is_none(),
            name.eq_ignore_ascii_case(self_name),
            state.chat.status == ChatStatus::Connected,
            state.social.is_friend(name),
            state.social.is_foe(name),
            state
                .settings
                .chat
                .muted_players
                .iter()
                .any(|login| login.eq_ignore_ascii_case(name)),
            id.is_some_and(|pid| {
                state
                    .lobby
                    .party
                    .members
                    .iter()
                    .any(|member| member.player_id == pid)
            }),
            owner.is_none() || owner == own_id,
            find_player_game(&state.lobby.games, &state.lobby.live_games, name),
        )
    });

    if !is_self && lookup_needed {
        core.read(cx).dispatch(SocialCommand::LookUpLogin {
            login: name.to_owned(),
        });
    }

    // View profile
    {
        let core = core.clone();
        let login = name.to_owned();
        menu = menu.item(PopupMenuItem::new(t("chat.menu.viewProfile")).on_click(
            move |_, window, cx| {
                core.read(cx)
                    .dispatch(SocialCommand::SetContactsOpen { open: false });
                player_card::open(&core, id, login.clone(), None, window, cx);
            },
        ));
    }

    // Private message
    if !is_self {
        let core = core.clone();
        let login = name.to_owned();
        menu = menu.item(
            PopupMenuItem::new(t("chat.menu.privateMessage"))
                .disabled(!chat_connected)
                .on_click(move |_, _, cx| {
                    core.read(cx)
                        .dispatch(SocialCommand::SetContactsOpen { open: false });
                    core.read(cx)
                        .dispatch(NavCommand::Select { tab: Tab::Chat });
                    core.read(cx).dispatch(ChatCommand::JoinChannel {
                        channel: login.clone(),
                    });
                    core.read(cx).dispatch(ChatCommand::SelectChannel {
                        channel: login.clone(),
                    });
                }),
        );
    }

    // Copy username
    {
        let login = name.to_owned();
        menu = menu.item(PopupMenuItem::new(t("chat.menu.copyUsername")).on_click(
            move |_, _, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(login.clone()));
            },
        ));
    }

    if muted {
        let core = core.clone();
        let login = name.to_owned();
        menu = menu.item(
            PopupMenuItem::new(t("chat.menu.unmute")).on_click(move |_, _, cx| {
                core.read(cx).dispatch(SettingsCommand::SetListMember {
                    list: PreferenceList::MutedPlayers,
                    value: login.clone(),
                    member: false,
                });
            }),
        );
    }

    if let Some((game, live)) = game {
        let core = core.clone();
        let key = if live {
            "chat.menu.watchLive"
        } else {
            "chat.menu.joinGame"
        };
        menu = menu.item(PopupMenuItem::new(t(key)).on_click(move |_, _, cx| {
            core.read(cx)
                .dispatch(SocialCommand::SetContactsOpen { open: false });
            if live {
                core.read(cx)
                    .dispatch(ReplayCommand::WatchLive(LiveReplayTarget {
                        uid: game.id,
                        mod_name: game.mod_name.clone(),
                        map: game.map.clone(),
                    }));
            } else {
                crate::views::play::join_progress::remember_join_request(game.id);
                core.read(cx).dispatch(LobbyCommand::Join {
                    id: game.id,
                    password: None,
                    replace_mods: false,
                });
            }
        }));
    }

    if !is_self {
        if let Some(pid) = id {
            menu = menu.separator();
            for (relation, current, add, remove) in [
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
                let core = core.clone();
                let login = name.to_owned();
                menu = menu.item(
                    PopupMenuItem::new(t(if current { remove } else { add })).on_click(
                        move |_, _, cx| {
                            core.read(cx).dispatch(SocialCommand::SetRelation {
                                player_id: pid,
                                login: login.clone(),
                                relation,
                                member: !current,
                            });
                        },
                    ),
                );
            }
            if may_invite {
                let core = core.clone();
                let (key, command) = if in_party {
                    (
                        "chat.menu.kickFromParty",
                        LobbyCommand::KickPartyMember { player_id: pid },
                    )
                } else {
                    (
                        "chat.menu.inviteToParty",
                        LobbyCommand::InviteToParty { player_id: pid },
                    )
                };
                menu = menu.item(PopupMenuItem::new(t(key)).on_click(move |_, _, cx| {
                    core.read(cx).dispatch(command.clone());
                }));
            }
            menu = menu.separator();
            let core = core.clone();
            let login = name.to_owned();
            menu = menu.item(PopupMenuItem::new(t("chat.menu.reportPlayer")).on_click(
                move |_, _, cx| {
                    core.read(cx)
                        .dispatch(SocialCommand::SetContactsOpen { open: false });
                    crate::reporting::open_report(&core, pid, login.clone(), None, cx);
                },
            ));
        } else if lookup_needed {
            menu = menu.separator();
            menu = menu.item(PopupMenuItem::new(t("chat.menu.lookingUp")).disabled(true));
        }
    }

    menu
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use faf_domain::state::{Contact, ContactsState, PlayerProfile, Relation, SocialState};

    use super::{contact_presence, contact_rows, filter_contact_rows, initial_of, PresenceKind};

    fn profile(id: i32, login: &str) -> PlayerProfile {
        PlayerProfile {
            id,
            login: login.into(),
            global_rating: 1000,
            ..Default::default()
        }
    }

    fn seeded_social() -> SocialState {
        SocialState {
            friends: vec!["Alpha".into(), "Beta".into(), "Zed".into()],
            foes: vec!["Enemy".into()],
            players: vec![profile(3, "Zed")],
            contacts: ContactsState {
                open: true,
                refreshing: false,
                entries: vec![
                    Contact {
                        player_id: 1,
                        login: Some("Alpha".into()),
                        relation: Relation::Friend,
                    },
                    Contact {
                        player_id: 2,
                        login: Some("Beta".into()),
                        relation: Relation::Friend,
                    },
                    Contact {
                        player_id: 3,
                        login: Some("Zed".into()),
                        relation: Relation::Friend,
                    },
                    Contact {
                        player_id: 4,
                        login: Some("Enemy".into()),
                        relation: Relation::Foe,
                    },
                ],
            },
            ..Default::default()
        }
    }

    #[test]
    fn includes_offline_friends_and_foes_and_orders_online_first() {
        let social = seeded_social();
        let online = HashSet::from(["zed".to_owned()]);
        let friends = contact_rows(&social, Relation::Friend, &online);
        let names: Vec<_> = friends
            .iter()
            .map(|row| row.login.as_deref().unwrap())
            .collect();
        assert_eq!(names, vec!["Zed", "Alpha", "Beta"]);
        assert!(friends[0].online);
        assert!(!friends[1].online);
        assert_eq!(friends[1].player_id, Some(1));
        assert_eq!(friends[2].player_id, Some(2));

        let foes = contact_rows(&social, Relation::Foe, &online);
        assert_eq!(foes.len(), 1);
        assert_eq!(foes[0].login.as_deref(), Some("Enemy"));
        assert_eq!(foes[0].player_id, Some(4));
        assert!(!foes[0].online);
    }

    #[test]
    fn filters_by_login_and_account_id_case_insensitively() {
        let mut social = seeded_social();
        social.contacts.entries.push(Contact {
            player_id: 99,
            login: None,
            relation: Relation::Friend,
        });
        let online = HashSet::from(["zed".to_owned()]);
        let rows = contact_rows(&social, Relation::Friend, &online);
        assert_eq!(rows.len(), 4);
        assert_eq!(rows[3].login, None);
        assert_eq!(rows[3].player_id, Some(99));

        let by_name = filter_contact_rows(&rows, "bEtA");
        assert_eq!(by_name.len(), 1);
        assert_eq!(by_name[0].login.as_deref(), Some("Beta"));

        let by_id = filter_contact_rows(&rows, "99");
        assert_eq!(by_id.len(), 1);
        assert_eq!(by_id[0].player_id, Some(99));
    }

    #[test]
    fn keeps_unnamed_accounts_deduplicated_and_presence_honest() {
        let mut social = seeded_social();
        social.contacts.entries.push(Contact {
            player_id: 99,
            login: None,
            relation: Relation::Friend,
        });
        social.contacts.entries.push(Contact {
            player_id: 99,
            login: None,
            relation: Relation::Friend,
        });
        let online = HashSet::from(["zed".to_owned()]);
        let rows = contact_rows(&social, Relation::Friend, &online);
        assert_eq!(rows.len(), 4);
        assert_eq!(contact_presence(&rows[0], true), PresenceKind::Online);
        assert_eq!(contact_presence(&rows[1], true), PresenceKind::Offline);
        assert_eq!(contact_presence(&rows[1], false), PresenceKind::Unknown);
        assert_eq!(contact_presence(&rows[3], true), PresenceKind::Unknown);
    }

    #[test]
    fn carries_avatar_and_tooltip_from_live_player_profile() {
        let mut social = seeded_social();
        social.players[0].avatar_url = "https://example.invalid/avatar.png".into();
        social.players[0].avatar_tooltip = "Tournament avatar".into();
        let online = HashSet::from(["zed".to_owned()]);
        let rows = contact_rows(&social, Relation::Friend, &online);
        assert_eq!(rows[0].avatar_url, "https://example.invalid/avatar.png");
        assert_eq!(rows[0].avatar_tooltip, "Tournament avatar");
        assert!(rows[1].avatar_url.is_empty());
        assert_eq!(initial_of(rows[1].login.as_deref()), "A");
        assert_eq!(initial_of(None), "?");
    }
}
