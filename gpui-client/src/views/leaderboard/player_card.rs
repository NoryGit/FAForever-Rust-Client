//! The player card, a port of `ui/src/features/player-card/PlayerCardModal.tsx`:
//! a dialog with the player's identity and actions, the section tabs, and the
//! profile search at the end of the tab strip.
//!
//! Any view opens it with [`open`]. The card lives in the window's dialog
//! layer, so it shows over whichever tab is active. Opening it again while it
//! is shown swaps the profile instead of stacking a second dialog.
//!
//! Each tab is its own module and draws from the copy of
//! `AppState::player_card` held here (`PlayerCard::card`), plus its own state
//! struct on `PlayerCard`. Other slices are read at render with
//! [`PlayerCard::read`]; the card re-renders when any of them changes.

mod achievements;
mod chart;
mod clan;
mod maps;
mod overview;
pub(crate) mod parts;
mod ratings;
mod results;
mod statistics;

use crate::menu::AccessibleMenu;
use std::rc::Rc;
use std::time::Duration;

use faf_domain::state::*;
use faf_domain::AppState;
use gpui_kit::component::button::ButtonVariants;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::menu::PopupMenuItem;
use gpui_kit::component::{Icon, IconName, Selectable, Sizable, WindowExt};
use gpui_kit::prelude::*;
use gpui_kit::*;

use crate::core::{Core, Slice, StateChanged};
use crate::i18n::{t, t_args};
use crate::theme::tokens;
use crate::views::leaderboard::format;
use parts::tip;

/// The card's sections, in the web client's order: games before the things
/// about the person.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CardTab {
    Overview,
    Ratings,
    Results,
    Maps,
    Statistics,
    Achievements,
    Names,
    Clan,
}

const TABS: [(CardTab, &str); 8] = [
    (CardTab::Overview, "playerCard.tab.overview"),
    (CardTab::Ratings, "playerCard.tab.ratings"),
    (CardTab::Results, "playerCard.tab.results"),
    (CardTab::Maps, "playerCard.tab.maps"),
    (CardTab::Statistics, "playerCard.tab.statistics"),
    (CardTab::Achievements, "playerCard.tab.achievements"),
    (CardTab::Names, "playerCard.tab.names"),
    (CardTab::Clan, "playerCard.tab.clan"),
];

/// The card on screen, if any. Weak, so a closed card is dropped with its
/// dialog.
struct OpenCard(WeakEntity<PlayerCard>);

impl Global for OpenCard {}

/// Open the player card for `login` (and `player_id` when known) on `tab`
/// (Overview when `None`). Safe to call from any view.
pub fn open(
    core: &Entity<Core>,
    player_id: Option<i32>,
    login: impl Into<String>,
    tab: Option<CardTab>,
    window: &mut Window,
    cx: &mut App,
) {
    core.read(cx).dispatch(PlayerCardCommand::Open {
        player_id,
        login: login.into(),
    });
    let shown = cx
        .try_global::<OpenCard>()
        .and_then(|open| open.0.upgrade())
        .filter(|card| !card.read(cx).closed);
    if let Some(card) = shown {
        card.update(cx, |card, cx| {
            card.pending_tab = tab;
            cx.notify();
        });
        return;
    }
    let card = cx.new(|cx| PlayerCard::new(core.clone(), tab, window, cx));
    cx.set_global(OpenCard(card.downgrade()));
    let radius = tokens(cx).radius("xl");
    window.open_dialog(cx, move |dialog, window, _| {
        let on_close = card.clone();
        // `.modal-panel.player-card-modal`: no padding of its own, the
        // close button in the corner the header leaves free.
        let viewport = window.viewport_size();
        dialog
            .width(px((f32::from(viewport.width) - 48.).min(1180.)))
            .margin_top(px(16.))
            .p(px(0.))
            .rounded(radius)
            .on_close(move |_, _, cx| on_close.update(cx, |card, cx| card.closed(cx)))
            .child(card.clone())
    });
}

/// The width a tab has inside the card: the dialog (`min(1180px, 100vw -
/// 48px)`) less the content's 16 px padding on both sides.
pub(super) fn content_width(window: &Window) -> f32 {
    (f32::from(window.viewport_size().width) - 48.).min(1180.) - 32.
}

/// How tall the tab's scrolling area is: the card's height less the header,
/// the tab strip and the content's padding.
pub(super) fn content_height(window: &Window) -> f32 {
    (f32::from(window.viewport_size().height) - 32.).min(1120.) - 170.
}

/// How many columns `repeat(auto-fill, minmax(min, 1fr))` makes across the
/// tab with `gap` between them.
pub(super) fn fill_columns(window: &Window, min: f32, gap: f32) -> usize {
    (((content_width(window) + gap) / (min + gap)).floor() as usize).max(1)
}

/// What the profile search lists: an online player or an API match.
struct Suggestion {
    id: i32,
    login: String,
    country: String,
    clan: String,
    former_name: Option<String>,
}

/// Which player's game history scan was asked for, and whether the whole
/// history was (`usePlayerHistory.ts`). The scan is the most expensive thing a
/// profile loads, so it is asked for only when the state holds somebody
/// else's, or the last attempt failed, once per visit to a history tab.
#[derive(Default)]
struct HistoryScan {
    requested_for: Option<i32>,
    full_for: Option<i32>,
    visit: Option<(CardTab, i32)>,
}

pub struct PlayerCard {
    core: Entity<Core>,
    /// The card's slice of the state, copied on every change to it.
    card: PlayerCardState,
    /// The loaded profile, shared so a tab can hold it while borrowing the
    /// card mutably.
    profile: Option<Rc<PlayerCardProfile>>,
    tab: CardTab,
    /// The tab the next loaded profile opens on (`takePlayerCardTab`).
    pending_tab: Option<CardTab>,
    /// The player the tab and the per-tab state were chosen for.
    tab_for: Option<i32>,
    /// The queue the Ratings tab shows.
    rating_id: Option<i32>,
    copied: bool,
    closed: bool,
    scan: HistoryScan,
    lookup: Entity<InputState>,
    lookup_open: bool,
    lookup_active: usize,
    lookup_task: Option<Task<()>>,
    tab_focus: Vec<FocusHandle>,
    overview: overview::State,
    ratings: ratings::State,
    results: results::State,
    maps: maps::State,
    statistics: statistics::State,
    achievements: achievements::State,
    clan: clan::State,
    _subscriptions: [Subscription; 2],
}

impl PlayerCard {
    fn new(
        core: Entity<Core>,
        tab: Option<CardTab>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let lookup = cx
            .new(|cx| InputState::new(window, cx).placeholder(t("playerCard.lookup.placeholder")));
        let lookup_subscription =
            cx.subscribe_in(&lookup, window, |this, _, event, _, cx| match event {
                InputEvent::Change => this.lookup_changed(cx),
                InputEvent::PressEnter { .. } => this.lookup_enter(cx),
                InputEvent::Focus => {
                    this.lookup_open = !this.lookup_query(cx).is_empty();
                    cx.notify();
                }
                _ => {}
            });
        let core_subscription = cx.subscribe_in(
            &core,
            window,
            |this, _, event: &StateChanged, window, cx| this.refresh(event, window, cx),
        );
        let mut card = Self {
            core,
            card: PlayerCardState::default(),
            profile: None,
            tab: CardTab::Overview,
            pending_tab: tab,
            tab_for: None,
            rating_id: None,
            copied: false,
            closed: false,
            scan: HistoryScan::default(),
            lookup,
            lookup_open: false,
            lookup_active: 0,
            lookup_task: None,
            tab_focus: TABS.iter().map(|_| cx.focus_handle()).collect(),
            overview: Default::default(),
            ratings: Default::default(),
            results: Default::default(),
            maps: Default::default(),
            statistics: Default::default(),
            achievements: Default::default(),
            clan: Default::default(),
            _subscriptions: [lookup_subscription, core_subscription],
        };
        card.refresh(&StateChanged([Slice::All].into()), window, cx);
        card
    }

    fn refresh(&mut self, event: &StateChanged, window: &mut Window, cx: &mut Context<Self>) {
        let own = event.touches(Slice::PlayerCard);
        let others = [
            Slice::Social,
            Slice::Auth,
            Slice::Lobby,
            Slice::Maps,
            Slice::Clan,
            Slice::Settings,
        ]
        .into_iter()
        .any(|slice| event.touches(slice));
        if !own && !others {
            return;
        }
        if own {
            let was_open = self.card.open;
            self.card = self.core.read(cx).read(|state| state.player_card.clone());
            let changed = match (&self.profile, &self.card.profile) {
                (Some(held), Some(new)) => **held != *new,
                (None, None) => false,
                _ => true,
            };
            if changed {
                self.profile = self.card.profile.clone().map(Rc::new);
                self.profile_changed();
            }
            if was_open && !self.card.open && !self.closed {
                self.closed = true;
                window.close_dialog(cx);
            }
        }
        cx.notify();
    }

    /// A new profile: its tab (Overview unless the opener asked for one), its
    /// first queue, and fresh per-tab state.
    fn profile_changed(&mut self) {
        let Some(profile) = self.profile.clone() else {
            return;
        };
        if self.tab_for == Some(profile.player_id) && self.pending_tab.is_none() {
            return;
        }
        self.tab = self.pending_tab.take().unwrap_or(CardTab::Overview);
        self.tab_for = Some(profile.player_id);
        self.rating_id = profile.ratings.first().map(|rating| rating.leaderboard_id);
        self.copied = false;
        self.scan.visit = None;
        self.overview = Default::default();
        self.ratings = Default::default();
        self.results = Default::default();
        self.maps = Default::default();
        self.statistics = Default::default();
        self.achievements = Default::default();
        self.clan = Default::default();
    }

    fn closed(&mut self, cx: &mut Context<Self>) {
        if !self.closed {
            self.closed = true;
            if self.card.open {
                self.send(PlayerCardCommand::Close, cx);
            }
        }
    }

    /// Send a command to the core.
    pub(super) fn send(&self, command: impl Into<faf_domain::AppCommand>, cx: &App) {
        self.core.read(cx).dispatch(command);
    }

    /// Read any part of the state at render.
    pub(super) fn read<R>(&self, cx: &App, read: impl FnOnce(&AppState) -> R) -> R {
        self.core.read(cx).read(read)
    }

    /// Switch to another section of the card.
    pub(super) fn select_tab(&mut self, tab: CardTab, cx: &mut Context<Self>) {
        self.tab = tab;
        cx.notify();
    }

    /// Show the rating history of `leaderboard_id` (the Overview's queue tiles).
    pub(super) fn open_history(&mut self, leaderboard_id: i32, cx: &mut Context<Self>) {
        self.rating_id = Some(leaderboard_id);
        self.select_tab(CardTab::Ratings, cx);
    }

    /// The core handle, for opening another view's dialogs from a tab.
    #[allow(dead_code)]
    pub(super) fn core(&self) -> &Entity<Core> {
        &self.core
    }

    // ---- The game history scan shared by Results, Maps, Statistics and the
    // Overview's time played.

    /// Ask for `player_id`'s scan once per visit to `tab`, unless the state
    /// already holds it or it is loading.
    pub(super) fn ensure_history(&mut self, tab: CardTab, player_id: i32, cx: &mut Context<Self>) {
        if self.scan.visit == Some((tab, player_id)) {
            return;
        }
        self.scan.visit = Some((tab, player_id));
        let held = self.scan.requested_for == Some(player_id)
            && match self.card.map_stats_status {
                PlayerCardStatus::Loading => true,
                PlayerCardStatus::Ready => self
                    .card
                    .map_stats
                    .as_ref()
                    .is_some_and(|stats| stats.player_id == player_id),
                _ => false,
            };
        if !held {
            self.request_scan(player_id, cx);
        }
    }

    fn request_scan(&mut self, player_id: i32, cx: &App) {
        self.scan.requested_for = Some(player_id);
        let full = self.scan.full_for == Some(player_id);
        self.send(PlayerCardCommand::LoadMapStats { player_id, full }, cx);
    }

    /// Scan the whole history rather than the recent games.
    pub(super) fn load_full_history(&mut self, player_id: i32, cx: &mut Context<Self>) {
        self.scan.full_for = Some(player_id);
        self.request_scan(player_id, cx);
        cx.notify();
    }

    /// The same scan again, the whole history if that is what failed.
    pub(super) fn retry_history(&mut self, player_id: i32, cx: &mut Context<Self>) {
        self.request_scan(player_id, cx);
        cx.notify();
    }

    /// Whether the whole history is what was asked for.
    pub(super) fn history_full(&self, player_id: i32) -> bool {
        self.scan.full_for == Some(player_id)
    }

    /// The scan in the state, when it belongs to `player_id`.
    pub(super) fn history(&self, player_id: i32) -> Option<&PlayerMapStats> {
        self.card
            .map_stats
            .as_ref()
            .filter(|stats| stats.player_id == player_id)
    }

    // ---- Actions in the header.

    /// Open a private conversation with `login` in Chat and close the card.
    pub(super) fn message_player(
        &mut self,
        login: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.send(
            ChatCommand::JoinChannel {
                channel: login.clone(),
            },
            cx,
        );
        self.send(ChatCommand::SelectChannel { channel: login }, cx);
        self.send(NavCommand::Select { tab: Tab::Chat }, cx);
        self.close(window, cx);
    }

    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.closed(cx);
        window.close_dialog(cx);
    }

    fn browse_replays(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // The web client hands the Replays tab a search for this player; the
        // native Replays tab has no way to receive one yet, so this opens
        // the tab.
        self.send(NavCommand::Select { tab: Tab::Replays }, cx);
        self.close(window, cx);
    }

    fn copy_name(&mut self, cx: &mut Context<Self>) {
        let Some(profile) = &self.profile else {
            return;
        };
        cx.write_to_clipboard(ClipboardItem::new_string(profile.login.clone()));
        self.copied = true;
        cx.notify();
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(1_500))
                .await;
            let _ = this.update(cx, |this, cx| {
                this.copied = false;
                cx.notify();
            });
        })
        .detach();
    }

    // ---- Profile search.

    fn lookup_query(&self, cx: &App) -> String {
        self.lookup.read(cx).value().trim().to_string()
    }

    fn lookup_changed(&mut self, cx: &mut Context<Self>) {
        let query = self.lookup_query(cx);
        self.lookup_open = !query.is_empty();
        self.lookup_active = 0;
        self.lookup_task = (query.chars().count() >= 3).then(|| {
            cx.spawn(async move |this, cx| {
                cx.background_executor()
                    .timer(Duration::from_millis(250))
                    .await;
                let _ = this.update(cx, |this, cx| {
                    this.send(PlayerCardCommand::LookUpAccounts { query }, cx);
                });
            })
        });
        cx.notify();
    }

    fn suggestions(&self, cx: &App) -> Vec<Suggestion> {
        let query = self.lookup_query(cx);
        let needle = query.to_lowercase();
        if needle.is_empty() {
            return Vec::new();
        }
        self.read(cx, |state| {
            let players = &state.social.players;
            let mut online: Vec<&PlayerProfile> = players
                .iter()
                .filter(|player| player.login.to_lowercase().contains(&needle))
                .collect();
            online.sort_by(|a, b| {
                let a_starts = a.login.to_lowercase().starts_with(&needle);
                let b_starts = b.login.to_lowercase().starts_with(&needle);
                b_starts
                    .cmp(&a_starts)
                    .then_with(|| a.login.to_lowercase().cmp(&b.login.to_lowercase()))
            });
            let mut list: Vec<Suggestion> = online
                .into_iter()
                .take(8)
                .map(|player| Suggestion {
                    id: player.id,
                    login: player.login.clone(),
                    country: player.country.clone(),
                    clan: player.clan.clone(),
                    former_name: None,
                })
                .collect();
            if self.card.account_lookup.query == query {
                for found in &self.card.account_lookup.matches {
                    if list.iter().any(|entry| entry.id == found.player_id) {
                        continue;
                    }
                    let known = players.iter().find(|player| player.id == found.player_id);
                    list.push(Suggestion {
                        id: found.player_id,
                        login: found.login.clone(),
                        country: known.map(|p| p.country.clone()).unwrap_or_default(),
                        clan: known.map(|p| p.clan.clone()).unwrap_or_default(),
                        former_name: found.former_name.clone(),
                    });
                }
            }
            list.truncate(58);
            list
        })
    }

    fn lookup_enter(&mut self, cx: &mut Context<Self>) {
        let query = self.lookup_query(cx);
        let suggestions = self.suggestions(cx);
        if self.lookup_open {
            if let Some(chosen) = suggestions.get(self.lookup_active) {
                let (id, login) = (chosen.id, chosen.login.clone());
                return self.lookup_select(Some(id), login, cx);
            }
        }
        if !query.is_empty() {
            self.lookup_select(None, query, cx);
        }
    }

    fn lookup_select(&mut self, player_id: Option<i32>, login: String, cx: &mut Context<Self>) {
        self.lookup_open = false;
        self.lookup_task = None;
        self.send(PlayerCardCommand::Open { player_id, login }, cx);
        cx.notify();
    }

    fn lookup_move(&mut self, step: isize, cx: &mut Context<Self>) {
        let count = self.suggestions(cx).len();
        if count == 0 {
            return;
        }
        self.lookup_open = true;
        self.lookup_active =
            (self.lookup_active as isize + step).rem_euclid(count as isize) as usize;
        cx.notify();
    }

    // ---- Drawing.

    fn hero(
        &self,
        profile: Option<&PlayerCardProfile>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let colors = tokens(cx).clone();
        let display_name = profile
            .map(|profile| profile.login.clone())
            .filter(|name| !name.is_empty())
            .or_else(|| Some(self.card.requested_login.clone()).filter(|name| !name.is_empty()))
            .unwrap_or_else(|| t("playerCard.fallbackName"));
        let (known, me, friend, presence) = self.read(cx, |state| {
            let known = profile.and_then(|profile| {
                state
                    .social
                    .players
                    .iter()
                    .find(|player| player.id == profile.player_id)
                    .or_else(|| state.social.player(&profile.login))
                    .cloned()
            });
            let me = state.auth.player.as_ref().map(|player| player.id);
            let friend = profile.is_some_and(|profile| state.social.is_friend(&profile.login));
            let presence = profile.and_then(|profile| presence(state, &profile.login));
            (known, me, friend, presence)
        });
        let is_me = profile.is_some_and(|profile| me == Some(profile.player_id));
        let worn = profile.and_then(|profile| {
            profile
                .avatars
                .iter()
                .find(|avatar| avatar.selected && !avatar.url.is_empty())
        });
        let avatar_url = worn
            .map(|avatar| avatar.url.clone())
            .or_else(|| known.as_ref().map(|player| player.avatar_url.clone()))
            .unwrap_or_default();
        let avatar_name = worn
            .map(|avatar| avatar.tooltip.clone())
            .or_else(|| known.as_ref().map(|player| player.avatar_tooltip.clone()))
            .unwrap_or_default();
        let country = profile
            .map(|profile| profile.country.clone())
            .filter(|country| !country.is_empty())
            .or_else(|| known.as_ref().map(|player| player.country.clone()))
            .unwrap_or_default();

        let copy_label = t(if self.copied {
            "leaderboard.player.copied"
        } else {
            "playerCard.action.copyName"
        });
        let name_row = div()
            .flex()
            .items_center()
            .gap(colors.space(2))
            .min_w_0()
            .when(!avatar_url.is_empty(), |this| {
                this.child(
                    div()
                        .id("player-card-avatar")
                        .child(crate::avatar::avatar(avatar_url.clone(), 40., 20.))
                        .when(!avatar_name.is_empty(), |this| {
                            this.tooltip(tip(avatar_name.clone()))
                        }),
                )
            })
            .when_some(profile.and_then(|p| p.clan.clone()), |this, clan| {
                this.child(
                    div()
                        .id("player-card-clan-tag")
                        .role(Role::Button)
                        .aria_label(t_args("playerCard.hero.openClan", &[("name", &clan.name)]))
                        .flex_none()
                        .rounded(colors.radius("sm"))
                        .text_size(px(24.))
                        .line_height(relative(1.2))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(colors.muted)
                        .cursor_pointer()
                        .hover(|style| style.text_color(colors.text))
                        .tooltip(tip(t_args(
                            "playerCard.hero.openClan",
                            &[("name", &clan.name)],
                        )))
                        .on_click(cx.listener(|card, _, _, cx| card.select_tab(CardTab::Clan, cx)))
                        .child(format!("[{}]", clan.tag)),
                )
            })
            .child(
                div()
                    .min_w_0()
                    .text_size(px(24.))
                    .line_height(relative(1.2))
                    .font_weight(FontWeight(650.))
                    .truncate()
                    .child(display_name),
            )
            .when(profile.is_some(), |this| {
                this.child(
                    crate::controls::button("player-card-copy")
                        .ghost()
                        .size(px(26.))
                        .text_color(colors.subtle)
                        .icon(
                            Icon::new(if self.copied {
                                IconName::Check
                            } else {
                                IconName::Copy
                            })
                            .size(px(14.)),
                        )
                        .accessibility_label(copy_label.clone())
                        .tooltip(copy_label)
                        .on_click(cx.listener(|card, _, _, cx| card.copy_name(cx))),
                )
            });

        let meta = profile.map(|profile| {
            let mut items: Vec<AnyElement> = Vec::new();
            if !country.is_empty() {
                // The flag and the code: the web writes the country's name
                // here, which the client has no table of yet.
                items.push(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .children(crate::flags::flag(&country).map(|flag| {
                            img(flag)
                                .size(px(16.))
                                .flex_none()
                                .object_fit(ObjectFit::Contain)
                        }))
                        .child(country.trim().to_uppercase())
                        .into_any_element(),
                );
            }
            if !profile.registered_at.is_empty() {
                // The month and the year, as the web's `{ year, month: "long" }`;
                // the full date on hover.
                let since = crate::datetime::parse_instant(&profile.registered_at)
                    .map(|at| {
                        let local = crate::datetime::local(at);
                        crate::datetime::month_title(local.year, local.month)
                    })
                    .unwrap_or_else(|| format::date(&profile.registered_at));
                let exact = crate::datetime::short_date_time_of(&profile.registered_at, "");
                items.push(
                    div()
                        .id("player-card-member-since")
                        .child(t_args("playerCard.hero.memberSince", &[("date", &since)]))
                        .when(!exact.is_empty(), |this| this.tooltip(tip(exact)))
                        .into_any_element(),
                );
            }
            if let Some((playing, title)) = &presence {
                items.push(
                    div()
                        .id("player-card-presence")
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .text_color(colors.text)
                        .child(div().size(px(7.)).rounded_full().bg(if *playing {
                            colors.ok
                        } else {
                            colors.warn
                        }))
                        .child(t(if *playing {
                            "playerCard.presence.playing"
                        } else {
                            "playerCard.presence.lobby"
                        }))
                        .when(!title.is_empty(), |this| this.tooltip(tip(title.clone())))
                        .into_any_element(),
                );
            }
            if is_me {
                items.push(
                    div()
                        .text_color(colors.text)
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(t("playerCard.hero.you"))
                        .into_any_element(),
                );
            }
            // `.player-card-meta`: one quiet line, a hairline between facts.
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap_y(px(4.))
                .text_size(px(12.))
                .line_height(relative(1.2))
                .text_color(colors.muted)
                .children(items.into_iter().enumerate().map(|(index, item)| {
                    div()
                        .flex()
                        .items_center()
                        .when(index > 0, |this| {
                            this.px(colors.space(3))
                                .border_l_1()
                                .border_color(colors.border_strong)
                        })
                        .when(index == 0, |this| this.pr(colors.space(3)))
                        .child(item)
                }))
        });

        let actions = profile.map(|profile| {
            let login = profile.login.clone();
            let player_id = profile.player_id;
            let mut row = div().flex().items_center().gap(colors.space(2)).child(
                crate::controls::button("player-card-replays")
                    .icon(IconName::Play)
                    .label(t("playerCard.action.replays"))
                    .on_click(cx.listener(|card, _, window, cx| card.browse_replays(window, cx))),
            );
            if !is_me {
                let friend_login = login.clone();
                row = row
                    .child(
                        crate::controls::button("player-card-friend")
                            .selected(friend)
                            .icon(if friend {
                                IconName::Check
                            } else {
                                IconName::Plus
                            })
                            .label(t(if friend {
                                "playerCard.action.friend"
                            } else {
                                "playerCard.action.addFriend"
                            }))
                            .on_click(cx.listener(move |card, _, _, cx| {
                                card.send(
                                    SocialCommand::SetRelation {
                                        player_id,
                                        login: friend_login.clone(),
                                        relation: Relation::Friend,
                                        member: !friend,
                                    },
                                    cx,
                                );
                            })),
                    )
                    .child(self.more_menu(player_id, login.clone(), cx))
                    .child(
                        crate::controls::button("player-card-message")
                            .primary()
                            .icon(IconName::Inbox)
                            .label(t("playerCard.action.message"))
                            .on_click(cx.listener(move |card, _, window, cx| {
                                card.message_player(login.clone(), window, cx);
                            })),
                    );
            }
            row
        });

        // `.player-card-hero`: who on the left, what to do on the right, on
        // the raised ground; the right padding leaves the close button its
        // corner.
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_x(colors.space(4))
            .gap_y(colors.space(3))
            .pt(px(20.))
            .pr(px(56.))
            .pb(px(16.))
            .pl(colors.space(4))
            .bg(colors.surface_raised)
            .border_b_1()
            .border_color(colors.border)
            .child(
                div()
                    .flex_1()
                    .min_w(px(320.))
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(name_row)
                    .children(meta),
            )
            .children(actions.map(|row| row.flex_wrap().justify_end()))
    }

    /// Everything else the player menu offers, behind one button: foe, party
    /// invite, copy the name.
    fn more_menu(&self, player_id: i32, login: String, cx: &mut Context<Self>) -> impl IntoElement {
        let (foe, in_party, may_invite) = self.read(cx, |state| {
            let owner = state.lobby.party.owner_id;
            let own = state.auth.player.as_ref().map(|player| player.id);
            (
                state.social.is_foe(&login),
                state
                    .lobby
                    .party
                    .members
                    .iter()
                    .any(|member| member.player_id == player_id),
                owner.is_none() || owner == own,
            )
        });
        let core = self.core.clone();
        crate::controls::button("player-card-more")
            .small()
            .label(t("playerCard.action.more"))
            .icon(IconName::ChevronDown)
            .accessible_menu(move |menu, _, _| {
                let foe_core = core.clone();
                let foe_login = login.clone();
                let mut menu = menu.item(
                    PopupMenuItem::new(t(if foe {
                        "chat.menu.removeFoe"
                    } else {
                        "chat.menu.addFoe"
                    }))
                    .on_click(move |_, _, cx| {
                        foe_core.read(cx).dispatch(SocialCommand::SetRelation {
                            player_id,
                            login: foe_login.clone(),
                            relation: Relation::Foe,
                            member: !foe,
                        });
                    }),
                );
                if may_invite {
                    let party_core = core.clone();
                    let (key, command) = if in_party {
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
                    menu = menu.item(PopupMenuItem::new(t(key)).on_click(move |_, _, cx| {
                        party_core.read(cx).dispatch(command.clone());
                    }));
                }
                let copy = login.clone();
                menu.item(PopupMenuItem::new(t("chat.menu.copyUsername")).on_click(
                    move |_, _, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(copy.clone()));
                    },
                ))
            })
    }

    fn tabs(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = tokens(cx).clone();
        div()
            .id("player-card-tabs")
            .role(Role::TabList)
            .aria_label(t("playerCard.sections.aria"))
            .flex()
            // The web `.section-tabs` gap between tabs.
            .gap(px(4.))
            .flex_1()
            .min_w_0()
            .overflow_x_hidden()
            .children(TABS.iter().enumerate().map(|(index, &(tab, key))| {
                let active = self.tab == tab;
                let focus = self.tab_focus[index].clone().tab_stop(active);
                let next_focus = self.tab_focus.clone();
                div()
                    .id(("player-card-tab", index))
                    .role(Role::Tab)
                    .aria_label(t(key))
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
                    .on_click(cx.listener(move |card, _, _, cx| card.select_tab(tab, cx)))
                    .on_key_down(cx.listener(move |card, event: &KeyDownEvent, window, cx| {
                        let Some(next) = crate::tab_keys::tab_key_target(event, index, TABS.len())
                        else {
                            return;
                        };
                        next_focus[next].focus(window, cx);
                        card.select_tab(TABS[next].0, cx);
                        cx.stop_propagation();
                    }))
                    .child(t(key))
            }))
    }

    fn lookup_field(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = tokens(cx).clone();
        let suggestions = if self.lookup_open {
            self.suggestions(cx)
        } else {
            Vec::new()
        };
        let active = self.lookup_active.min(suggestions.len().saturating_sub(1));
        let clear = !self.lookup.read(cx).value().is_empty();
        div()
            .id("player-card-lookup")
            .relative()
            .w(px(260.))
            .flex_shrink(1.)
            .min_w(px(160.))
            .capture_key_down(cx.listener(|card, event: &KeyDownEvent, _, cx| {
                match event.keystroke.key.as_str() {
                    "down" => card.lookup_move(1, cx),
                    "up" => card.lookup_move(-1, cx),
                    "escape" if card.lookup_open => {
                        card.lookup_open = false;
                        cx.notify();
                    }
                    _ => return,
                }
                cx.stop_propagation();
            }))
            .child(
                Input::new(&self.lookup)
                    .small()
                    .h(px(34.))
                    .bg(colors.bg)
                    .border_color(colors.border_strong)
                    .rounded(colors.radius("md"))
                    .prefix(
                        Icon::new(IconName::Search)
                            .size(px(14.))
                            .text_color(colors.muted),
                    )
                    .when(clear, |input| {
                        let label = t("playerCard.clearSearch");
                        input.suffix(
                            crate::controls::button("player-card-lookup-clear")
                                .ghost()
                                .small()
                                .size(px(22.))
                                .icon(crate::theme::icon("close").size(px(12.)))
                                .accessibility_label(label.clone())
                                .tooltip(label)
                                .on_click(cx.listener(|card, _, window, cx| {
                                    card.lookup_open = false;
                                    card.lookup_active = 0;
                                    card.lookup_task = None;
                                    card.lookup.update(cx, |input, cx| {
                                        input.set_value("", window, cx);
                                        input.focus(window, cx);
                                    });
                                    cx.notify();
                                })),
                        )
                    })
                    .aria_label(t("playerCard.lookup.label")),
            )
            .when(!suggestions.is_empty(), |this| {
                this.child(deferred(
                    anchored().snap_to_window().child(
                        div()
                            .id("player-card-suggestions")
                            .role(Role::ListBox)
                            .mt(px(36.))
                            .w(px(280.))
                            .max_h(px(320.))
                            .overflow_y_scroll()
                            .occlude()
                            .bg(colors.surface_raised)
                            .border_1()
                            .border_color(colors.border)
                            .rounded(colors.radius("md"))
                            .shadow(colors.shadow_medium())
                            .py(px(4.))
                            .children(suggestions.into_iter().enumerate().map(|(index, entry)| {
                                let (id, login) = (entry.id, entry.login.clone());
                                div()
                                    .id(("player-card-suggestion", index))
                                    .role(Role::ListBoxOption)
                                    .aria_selected(index == active)
                                    .flex()
                                    .items_center()
                                    .gap(colors.space(2))
                                    .px(colors.space(3))
                                    .py(px(6.))
                                    .when(index == active, |this| this.bg(colors.surface_hover))
                                    .hover(|style| style.bg(colors.surface_hover))
                                    .cursor_pointer()
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(move |card, _, _, cx| {
                                            card.lookup_select(Some(id), login.clone(), cx);
                                            cx.stop_propagation();
                                        }),
                                    )
                                    .child(
                                        div()
                                            .w(px(22.))
                                            .text_size(px(11.))
                                            .text_color(colors.subtle)
                                            .child(entry.country),
                                    )
                                    .when(!entry.clan.is_empty(), |this| {
                                        this.child(
                                            div()
                                                .text_color(colors.muted)
                                                .child(format!("[{}]", entry.clan)),
                                        )
                                    })
                                    .child(div().truncate().child(entry.login))
                                    .when_some(entry.former_name, |this, former| {
                                        this.child(
                                            div()
                                                .text_size(px(11.))
                                                .text_color(colors.muted)
                                                .truncate()
                                                .child(t_args(
                                                    "playerCard.lookup.formerly",
                                                    &[("name", &former)],
                                                )),
                                        )
                                    })
                            })),
                    ),
                ))
            })
    }

    fn names(&self, profile: &PlayerCardProfile, cx: &App) -> AnyElement {
        let colors = tokens(cx).clone();
        if profile.names.is_empty() {
            return parts::empty(t("playerCard.names.empty"), cx).into_any_element();
        }
        let mut names = profile.names.clone();
        names.sort_by(|a, b| b.change_time.cmp(&a.change_time));
        let last = names.len();
        // `.player-names-view`: 12 px rows, the head muted on the raised
        // ground, no rule under the last row.
        let row = |left: String, right: String, head: bool, index: usize| {
            div()
                .flex()
                .text_size(px(12.))
                .when(index < last, |this| {
                    this.border_b_1().border_color(colors.border)
                })
                .when(head, |this| {
                    this.text_size(px(11.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(colors.muted)
                        .bg(colors.surface_raised)
                })
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .px(colors.space(3))
                        .py(px(10.))
                        .truncate()
                        .child(left),
                )
                .child(
                    div()
                        .w(px(200.))
                        .px(colors.space(3))
                        .py(px(10.))
                        .child(right),
                )
        };
        parts::panel(cx)
            .flex()
            .flex_col()
            .overflow_hidden()
            .child(row(
                t("playerCard.names.name").to_uppercase(),
                t("playerCard.names.usedUntil").to_uppercase(),
                true,
                0,
            ))
            .children(names.into_iter().enumerate().map(|(index, record)| {
                row(
                    record.name,
                    format::date_time(&record.change_time),
                    false,
                    index + 1,
                )
            }))
            .into_any_element()
    }

    fn content(
        &mut self,
        profile: Rc<PlayerCardProfile>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        match self.tab {
            CardTab::Overview => overview::render(self, &profile, window, cx),
            CardTab::Ratings => ratings::render(self, &profile, window, cx),
            CardTab::Results => results::render(self, &profile, window, cx),
            CardTab::Maps => maps::render(self, &profile, window, cx),
            CardTab::Statistics => statistics::render(self, &profile, window, cx),
            CardTab::Achievements => achievements::render(self, &profile, window, cx),
            CardTab::Names => self.names(&profile, cx),
            CardTab::Clan => clan::render(self, &profile, window, cx),
        }
    }
}

/// What the player is doing now, from the lobby's own game lists: `(true,
/// title)` in a running game, `(false, title)` in a lobby.
fn presence(state: &AppState, login: &str) -> Option<(bool, String)> {
    let seated = |game: &Game| {
        game.teams
            .values()
            .flatten()
            .any(|name| name.eq_ignore_ascii_case(login))
    };
    if let Some(game) = state.lobby.live_games.iter().find(|game| seated(game)) {
        return Some((true, game.title.clone()));
    }
    state
        .lobby
        .games
        .iter()
        .find(|game| game.host.eq_ignore_ascii_case(login) || seated(game))
        .map(|game| (false, game.title.clone()))
}

impl Render for PlayerCard {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = tokens(cx).clone();
        let profile = self.profile.clone();
        let name = profile
            .as_ref()
            .map(|profile| profile.login.clone())
            .unwrap_or_else(|| self.card.requested_login.clone());
        let loading = self.card.profile_status == PlayerCardStatus::Loading;
        let failed = self.card.profile_status == PlayerCardStatus::Failed;
        let requested = self.card.requested_login.clone();
        let core = self.core.clone();
        let body = match profile.clone() {
            Some(profile) => self.content(profile, window, cx),
            None if loading => div()
                .p(colors.space(4))
                .text_color(colors.muted)
                .child(t("playerCard.profileLoading"))
                .into_any_element(),
            None => div().into_any_element(),
        };
        // `.player-card-modal`: one height for every tab, 1120 px or as tall
        // as the window allows, so the tab strip stays put between tabs.
        let height = (f32::from(window.viewport_size().height) - 32.).min(1120.);
        div()
            .id("player-card")
            .role(Role::Dialog)
            .aria_label(t_args("playerCard.dialogAria", &[("name", &name)]))
            .h(px(height))
            .flex()
            .flex_col()
            .overflow_hidden()
            .rounded(colors.radius("xl"))
            .text_size(px(13.))
            .text_color(colors.text)
            .child(self.hero(profile.as_deref(), cx))
            .when(loading && profile.is_some(), |this| {
                this.child(
                    div()
                        .px(colors.space(4))
                        .pt(colors.space(2))
                        .text_size(px(12.))
                        .text_color(colors.muted)
                        .child(t("playerCard.profileLoading")),
                )
            })
            .when(failed, |this| {
                this.child(parts::failure(
                    "player-card-failure",
                    &self.card.profile_error,
                    "errors.cause.unknown",
                    move |_, cx| {
                        core.read(cx).dispatch(PlayerCardCommand::Open {
                            player_id: None,
                            login: requested.clone(),
                        });
                    },
                    cx,
                ))
            })
            .child(
                // `.player-card-nav`: the tabs with the lookup at the end of
                // the same line, on the rule the tabs' underline sits on.
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(colors.space(3))
                    .px(colors.space(4))
                    .border_b_1()
                    .border_color(colors.border)
                    .when(profile.is_some(), |this| this.child(self.tabs(cx)))
                    .when(profile.is_none(), |this| {
                        this.child(div().h(px(42.)).flex_1())
                    })
                    .child(self.lookup_field(cx)),
            )
            .child(
                div()
                    .id("player-card-content")
                    .role(Role::TabPanel)
                    .flex_1()
                    .min_h_0()
                    .p(colors.space(4))
                    .overflow_y_scroll()
                    .child(body),
            )
    }
}
