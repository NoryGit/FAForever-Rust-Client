//! Native Matchmaker and Party view inside the Play tab.

mod chat;
mod dialogs;
mod model;
mod party;
mod recent;

use std::collections::{BTreeMap, HashSet};
use std::time::Duration;

use faf_domain::state::player_card::{
    MatchmakerPlayerProfile, PlayerCardCommand, PlayerCardStatus, PlayerLeaguePlacement,
    PlayerRatingSummary,
};
use faf_domain::state::replays::{VaultReplay, VaultStatus};
use faf_domain::state::settings::BrowsingPreferencesPatch;
use faf_domain::state::{
    Game, JoinState, LobbyCommand, MatchmakerQueue, MatchmakingState, PartyState,
    PlayerLobbyRating, PlayerProfile, ReplayCommand, SettingsCommand,
};
use gpui_kit::component::button::ButtonVariants;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{Disableable, Icon, WindowExt};
use gpui_kit::prelude::*;
use gpui_kit::*;

use crate::core::{Core, Slice, StateChanged};
use crate::i18n::{t, t_args};
use crate::theme::tokens;
use crate::views::leaderboard::player_card;

use super::maps::{MapIndex, PreviewCache};
use super::{player_color_for_panel, PlayView};
use crate::i18n::t_count;
use chat::PartyChatState;
use model::{
    active_search_queues, faction_color_token, faction_id_from_name, faction_label,
    format_clock_duration, members_in_game, now_millis, party_chat_width, placement_for_queue,
    placement_label, players_in_rating_range, queue_rating_graph, queue_title, rating_for_queue,
    seconds_until, secure_image_url, state_for_queue, toggle_faction, with_party_chat_resized,
    QueueDisplayState, QueueRatingGraph, MATCHMAKER_FACTIONS, RATING_GRAPH_TICKS,
};
use party::division_badge;

pub(super) struct MatchmakerView {
    core: Entity<Core>,
    play: WeakEntity<PlayView>,
    visible: bool,
    offline: bool,
    own_id: Option<i32>,
    own_name: String,
    own_country: String,
    own_lobby_ratings: Vec<PlayerLobbyRating>,
    seen_lobby_ratings_key: Option<String>,
    requested_profile_id: Option<i32>,
    requested_party_ids_key: String,
    requested_recent_for: String,
    profile: Option<MatchmakerPlayerProfile>,
    profile_status: PlayerCardStatus,
    profile_error: String,
    party_placements: BTreeMap<i32, Vec<PlayerLeaguePlacement>>,
    queues: Vec<MatchmakerQueue>,
    matchmaking: MatchmakingState,
    party: PartyState,
    open_games: Vec<Game>,
    live_games: Vec<Game>,
    join: JoinState,
    players: Vec<PlayerProfile>,
    friends: HashSet<String>,
    foes: HashSet<String>,
    unselected_queues: Vec<String>,
    selected_factions: Vec<String>,
    pending_factions: Option<Vec<String>>,
    faction_confirm_open: bool,
    last_confirm_context: (bool, Option<i32>, Option<i32>, String),
    chat_width_stored: u32,
    drag_chat_width: Option<u32>,
    drag_origin: Option<(f32, f32)>,
    party_chat: PartyChatState,
    recent_games: Vec<VaultReplay>,
    recent_status: VaultStatus,
    maps: MapIndex,
    art: PreviewCache,
    dirty_slices: std::collections::BTreeSet<Slice>,
    _subscription: Subscription,
    _clock_task: Task<()>,
}

impl MatchmakerView {
    pub fn new(
        core: Entity<Core>,
        play: WeakEntity<PlayView>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let subscription = cx.subscribe_in(
            &core,
            window,
            |this, _, event: &StateChanged, window, cx| {
                this.refresh(event, window, cx);
            },
        );
        let party_chat = PartyChatState::new(window, cx);
        // One-second foreground clock for queue pop countdowns. Only triggers a
        // redraw while Matchmaking is visible (or a search is running) and at
        // least one queue exists.
        let clock_task = cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(Duration::from_secs(1)).await;
            let keep_going = this.update(cx, |this, cx| {
                if !this.queues.is_empty() && (this.visible || this.is_searching()) {
                    cx.notify();
                }
            });
            if keep_going.is_err() {
                break;
            }
        });

        let mut view = Self {
            core,
            play,
            visible: true,
            offline: false,
            own_id: None,
            own_name: String::new(),
            own_country: String::new(),
            own_lobby_ratings: Vec::new(),
            seen_lobby_ratings_key: None,
            requested_profile_id: None,
            requested_party_ids_key: String::new(),
            requested_recent_for: String::new(),
            profile: None,
            profile_status: PlayerCardStatus::Idle,
            profile_error: String::new(),
            party_placements: BTreeMap::new(),
            queues: Vec::new(),
            matchmaking: MatchmakingState::Idle,
            party: PartyState::default(),
            open_games: Vec::new(),
            live_games: Vec::new(),
            join: JoinState::Idle,
            players: Vec::new(),
            friends: HashSet::new(),
            foes: HashSet::new(),
            unselected_queues: Vec::new(),
            selected_factions: MATCHMAKER_FACTIONS
                .iter()
                .map(|faction| (*faction).to_owned())
                .collect(),
            pending_factions: None,
            faction_confirm_open: false,
            last_confirm_context: (false, None, None, String::new()),
            chat_width_stored: 0,
            drag_chat_width: None,
            drag_origin: None,
            party_chat,
            recent_games: Vec::new(),
            recent_status: VaultStatus::Idle,
            maps: MapIndex::default(),
            art: PreviewCache::default(),
            dirty_slices: std::collections::BTreeSet::new(),
            _subscription: subscription,
            _clock_task: clock_task,
        };
        view.refresh(&StateChanged([Slice::All].into()), window, cx);
        view
    }

    pub fn set_visible(&mut self, visible: bool, cx: &mut Context<Self>) {
        if self.visible != visible {
            self.visible = visible;
            if visible {
                if !self.dirty_slices.is_empty() {
                    let slices = std::mem::take(&mut self.dirty_slices);
                    self.sync_slices(&StateChanged(slices), cx);
                }
                if !self.own_name.is_empty() {
                    self.send(ReplayCommand::LoadRecentMatchmaker, cx);
                }
            }
            cx.notify();
        }
    }

    pub(super) fn send(&self, command: impl Into<faf_domain::AppCommand>, cx: &App) {
        self.core.read(cx).dispatch(command);
    }

    pub(super) fn is_searching(&self) -> bool {
        !active_search_queues(&self.matchmaking).is_empty()
    }

    fn is_preparing(&self) -> bool {
        matches!(self.matchmaking, MatchmakingState::Preparing { .. })
    }

    pub(super) fn search_locked(&self) -> bool {
        matches!(
            self.matchmaking,
            MatchmakingState::MatchFound { .. } | MatchmakingState::Launching { .. }
        )
    }

    fn party_needs_leader(&self) -> bool {
        self.party.members.len() > 1 && self.party.owner_id != self.own_id
    }

    fn sync_slices(&mut self, event: &StateChanged, cx: &mut Context<Self>) -> bool {
        let lobby = event.touches(Slice::Lobby);
        let social = event.touches(Slice::Social);
        let auth = event.touches(Slice::Auth);
        let player_card = event.touches(Slice::PlayerCard);
        let settings = event.touches(Slice::Settings);
        let maps = event.touches(Slice::Maps);
        let replays = event.touches(Slice::Replays);
        let chat = event.touches(Slice::Chat);
        let session = event.touches(Slice::Session);
        let preview = event.touches(Slice::MapGenerator) || event.touches(Slice::Install);

        if !(lobby
            || social
            || auth
            || player_card
            || settings
            || maps
            || replays
            || chat
            || session
            || preview)
        {
            return false;
        }

        self.core.read(cx).read(|state| {
            if session {
                self.offline = state.session.offline_auth;
            }
            if auth {
                self.own_id = state.auth.player.as_ref().map(|p| p.id);
                self.own_name = state
                    .auth
                    .player
                    .as_ref()
                    .map(|p| p.name.clone())
                    .unwrap_or_default();
            }
            if social || auth {
                self.players = state.social.players.clone();
                self.friends = state
                    .social
                    .friends
                    .iter()
                    .map(|name| name.to_lowercase())
                    .collect();
                self.foes = state
                    .social
                    .foes
                    .iter()
                    .map(|name| name.to_lowercase())
                    .collect();
                let own_entry = self
                    .own_id
                    .and_then(|id| state.social.players.iter().find(|entry| entry.id == id));
                self.own_country = own_entry.map(|e| e.country.clone()).unwrap_or_default();
                self.own_lobby_ratings = own_entry.map(|e| e.ratings.clone()).unwrap_or_default();
            }
            if lobby {
                let mut queues = state.lobby.matchmaker_queues.clone();
                queues.sort_by(|left, right| {
                    left.team_size
                        .cmp(&right.team_size)
                        .then_with(|| left.queue_name.cmp(&right.queue_name))
                });
                self.queues = queues;
                self.matchmaking = state.lobby.matchmaking.clone();
                self.party = state.lobby.party.clone();
                if self.open_games != state.lobby.games {
                    self.open_games.clone_from(&state.lobby.games);
                }
                if self.live_games != state.lobby.live_games {
                    self.live_games.clone_from(&state.lobby.live_games);
                }
                self.join = state.lobby.join.clone();
            }
            if player_card || auth {
                self.profile = state
                    .player_card
                    .matchmaker_profile
                    .as_ref()
                    .filter(|profile| Some(profile.player_id) == self.own_id)
                    .cloned();
                self.profile_status = state.player_card.matchmaker_profile_status;
                self.profile_error = state.player_card.matchmaker_profile_error.clone();
                self.party_placements = state.player_card.party_placements.clone();
            }
            if settings {
                self.unselected_queues =
                    state.settings.browsing.matchmaker_unselected_queues.clone();
                self.selected_factions = state.settings.browsing.matchmaker_factions.clone();
                self.chat_width_stored = state.settings.browsing.matchmaker_chat_width;
            }
            if maps {
                self.maps.refresh(&state.maps.vault);
            }
            if replays {
                self.recent_games = state.replays.recent_matchmaker.clone();
                self.recent_status = state.replays.recent_matchmaker_status.clone();
            }
            if chat || lobby || social || auth || settings {
                self.party_chat
                    .sync_from_state(state, !(chat || social || auth || settings));
            }
        });
        true
    }

    fn refresh(&mut self, event: &StateChanged, window: &mut Window, cx: &mut Context<Self>) {
        // Only a lobby change can start or end the search while hidden.
        // A deferred lobby update means we already saw that search stop.
        let defer = !self.visible
            && if event.touches(Slice::Lobby) {
                self.core
                    .read(cx)
                    .read(|state| active_search_queues(&state.lobby.matchmaking).is_empty())
            } else {
                self.dirty_slices.contains(&Slice::Lobby) || !self.is_searching()
            };
        if defer {
            for slice in [
                Slice::Lobby,
                Slice::Social,
                Slice::Auth,
                Slice::PlayerCard,
                Slice::Settings,
                Slice::Maps,
                Slice::Replays,
                Slice::Chat,
                Slice::Session,
                Slice::MapGenerator,
                Slice::Install,
            ] {
                if event.touches(slice) {
                    self.dirty_slices.insert(slice);
                }
            }
            return;
        }
        // A party leader can start a search while this tab is hidden. Catch
        // up before acting on that search, including any deferred settings.
        let mut pending;
        let event = if self.dirty_slices.is_empty() {
            event
        } else {
            pending = StateChanged(std::mem::take(&mut self.dirty_slices));
            pending.0.extend(event.0.iter().copied());
            &pending
        };
        if !self.sync_slices(event, cx) {
            return;
        }

        self.run_side_effects(window, cx);
        cx.notify();
    }

    fn run_side_effects(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // 1. Load matchmaker profile once per signed-in player.
        if let Some(player_id) = self.own_id {
            let already_ready = self
                .profile
                .as_ref()
                .is_some_and(|p| p.player_id == player_id)
                && self.profile_status == PlayerCardStatus::Ready;
            if self.requested_profile_id != Some(player_id) && !already_ready {
                self.requested_profile_id = Some(player_id);
                let login = if self.own_name.is_empty() {
                    t("lobby.matchmaker.player")
                } else {
                    self.own_name.clone()
                };
                self.send(
                    PlayerCardCommand::LoadMatchmakerProfile { player_id, login },
                    cx,
                );
            }
        }

        // 2. Refresh profile when live lobby ratings move after a rated game (#449).
        if let Some(player_id) = self.own_id {
            let key = self
                .own_lobby_ratings
                .iter()
                .map(|r| format!("{}:{}:{}", r.leaderboard, r.mean, r.deviation))
                .collect::<Vec<_>>()
                .join("|");
            if !key.is_empty() {
                let previous = self.seen_lobby_ratings_key.replace(key.clone());
                if previous.is_some_and(|prev| prev != key) {
                    let login = if self.own_name.is_empty() {
                        t("lobby.matchmaker.player")
                    } else {
                        self.own_name.clone()
                    };
                    self.send(
                        PlayerCardCommand::LoadMatchmakerProfile { player_id, login },
                        cx,
                    );
                }
            }
        }

        // 3. Load party league placements when party membership changes.
        let mut party_ids: Vec<i32> = if !self.party.members.is_empty() {
            self.party.members.iter().map(|m| m.player_id).collect()
        } else {
            self.own_id.into_iter().collect()
        };
        party_ids.sort_unstable();
        party_ids.dedup();
        let party_ids_key = party_ids
            .iter()
            .map(i32::to_string)
            .collect::<Vec<_>>()
            .join(",");
        if !party_ids.is_empty() && party_ids_key != self.requested_party_ids_key {
            self.requested_party_ids_key = party_ids_key.clone();
            self.send(
                PlayerCardCommand::LoadPartyPlacements {
                    player_ids: party_ids,
                },
                cx,
            );
        }

        // 4. Discard an unanswered faction-change confirmation if the search or
        // party context changed while the dialog was open.
        let confirm_context = (
            self.is_searching(),
            self.own_id,
            self.party.owner_id,
            party_ids_key,
        );
        if confirm_context != self.last_confirm_context {
            self.last_confirm_context = confirm_context;
            self.pending_factions = None;
            if self.faction_confirm_open {
                self.faction_confirm_open = false;
                window.close_dialog(cx);
            }
        }

        // 5. Leave queues that the party has outgrown while searching.
        let party_size = self.party.members.len() as i32;
        let outgrown: Vec<String> = active_search_queues(&self.matchmaking)
            .iter()
            .filter(|queue_name| {
                self.queues
                    .iter()
                    .find(|q| &q.queue_name == *queue_name)
                    .is_some_and(|q| party_size > q.team_size)
            })
            .cloned()
            .collect();
        for queue_name in outgrown {
            self.send(
                LobbyCommand::Matchmake {
                    queue_name,
                    start: false,
                },
                cx,
            );
        }

        // 6. Load recent matchmaker games once per signed-in player.
        if !self.own_name.is_empty() && self.requested_recent_for != self.own_name {
            self.requested_recent_for = self.own_name.clone();
            self.send(ReplayCommand::LoadRecentMatchmaker, cx);
        }
    }

    fn apply_factions(&mut self, factions: Vec<String>, cx: &mut Context<Self>) {
        self.selected_factions = factions.clone();
        self.send(
            SettingsCommand::PatchBrowsing {
                patch: Box::new(BrowsingPreferencesPatch {
                    matchmaker_factions: Some(factions.clone()),
                    ..Default::default()
                }),
            },
            cx,
        );
        self.send(LobbyCommand::SetPartyFactions { factions }, cx);
        cx.notify();
    }

    fn request_faction_toggle(
        &mut self,
        faction: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.search_locked() {
            return;
        }
        let Some(next) = toggle_faction(&self.selected_factions, faction) else {
            return;
        };
        if self.is_searching() {
            self.open_faction_confirm(next, window, cx);
        } else {
            self.apply_factions(next, cx);
        }
    }

    pub(super) fn confirm_pending_factions(&mut self, cx: &mut Context<Self>) {
        let Some(next) = self.pending_factions.take() else {
            return;
        };
        if !self.is_searching() {
            return;
        }
        // Before submission there is no server queue for the faction change to
        // cancel. Stop local preparation so it cannot queue later.
        if self.is_preparing() {
            let queues: Vec<String> = active_search_queues(&self.matchmaking).to_vec();
            for queue_name in queues {
                self.send(
                    LobbyCommand::Matchmake {
                        queue_name,
                        start: false,
                    },
                    cx,
                );
            }
        }
        self.apply_factions(next, cx);
    }

    fn toggle_queue(&mut self, queue: &MatchmakerQueue, cx: &mut Context<Self>) {
        let selected = !self.unselected_queues.contains(&queue.queue_name);
        let mut next = self.unselected_queues.clone();
        if selected {
            next.push(queue.queue_name.clone());
        } else {
            next.retain(|name| name != &queue.queue_name);
        }
        self.unselected_queues = next.clone();
        self.send(
            SettingsCommand::PatchBrowsing {
                patch: Box::new(BrowsingPreferencesPatch {
                    matchmaker_unselected_queues: Some(next),
                    ..Default::default()
                }),
            },
            cx,
        );

        if matches!(self.matchmaking, MatchmakingState::Searching { .. })
            && (self.party.members.len() as i32) <= queue.team_size
        {
            self.send(
                LobbyCommand::Matchmake {
                    queue_name: queue.queue_name.clone(),
                    start: !selected,
                },
                cx,
            );
        }
        cx.notify();
    }

    fn toggle_search(&mut self, compatible_queues: &[String], cx: &App) {
        if self.is_searching() {
            let active: Vec<String> = active_search_queues(&self.matchmaking).to_vec();
            for queue_name in active {
                self.send(
                    LobbyCommand::Matchmake {
                        queue_name,
                        start: false,
                    },
                    cx,
                );
            }
            return;
        }
        self.send(
            LobbyCommand::SetPartyFactions {
                factions: self.selected_factions.clone(),
            },
            cx,
        );
        self.send(
            LobbyCommand::StartSearch {
                queue_names: compatible_queues.to_vec(),
            },
            cx,
        );
    }

    fn save_chat_width(&mut self, width: u32, cx: &App) {
        self.chat_width_stored = width;
        self.send(
            SettingsCommand::PatchBrowsing {
                patch: Box::new(BrowsingPreferencesPatch {
                    matchmaker_chat_width: Some(width),
                    ..Default::default()
                }),
            },
            cx,
        );
    }

    /// The player's own name, which opens their profile (`MatchmakerPlayerCard.tsx`).
    fn profile_name(&self, display_name: String, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = tokens(cx).clone();
        let own_id = self.own_id;
        let label = t("lobby.matchmaker.openProfile");
        // The own name in the colour chat gives it, as the web card's
        // `PlayerName` does.
        let self_color = self.core.read(cx).read(|state| {
            let hex = state.settings.chat.name_colors.self_color.clone();
            hex.strip_prefix('#')
                .filter(|hex| hex.len() == 6)
                .and_then(|hex| u32::from_str_radix(hex, 16).ok())
                .map(|value| Hsla::from(rgb(value)))
        });
        let self_color = player_color_for_panel(self_color.unwrap_or(colors.text), &colors);
        div()
            .id("matchmaker-player-name")
            .role(Role::Button)
            .aria_label(format!("{display_name}, {label}"))
            .when(own_id.is_some(), |el| {
                el.tab_index(0)
                    .cursor_pointer()
                    .rounded(colors.radius("sm"))
                    .hover(|style| style.bg(colors.surface_hover))
                    .focus_visible(|style| style.bg(colors.surface_hover))
                    .tooltip(move |window, cx| {
                        gpui_kit::component::tooltip::Tooltip::new(label.clone()).build(window, cx)
                    })
                    .on_click(
                        cx.listener(|this, _, window, cx| this.open_own_profile(None, window, cx)),
                    )
                    .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                        if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                            this.open_own_profile(None, window, cx);
                            cx.stop_propagation();
                        }
                    }))
            })
            .text_size(px(17.))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(self_color)
            .child(display_name)
    }

    /// Open the signed-in player's card, on `tab` (Overview when `None`).
    pub(super) fn open_own_profile(
        &self,
        tab: Option<player_card::CardTab>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.own_id.is_none() && self.own_name.is_empty() {
            return;
        }
        player_card::open(
            &self.core,
            self.own_id,
            self.own_name.clone(),
            tab,
            window,
            cx,
        );
    }

    fn render_player_card(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = tokens(cx).clone();
        let placement = self
            .profile
            .as_ref()
            .and_then(|profile| profile.league_placements.first());
        let display_name = self
            .profile
            .as_ref()
            .filter(|p| !p.login.is_empty())
            .map(|p| p.login.clone())
            .unwrap_or_else(|| {
                if self.own_name.is_empty() {
                    t("lobby.matchmaker.player")
                } else {
                    self.own_name.clone()
                }
            });
        let clan = self
            .profile
            .as_ref()
            .filter(|p| !p.clan_tag.is_empty())
            .map(|p| format!("[{}]", p.clan_tag));
        let flag_code = if !self.own_country.is_empty() {
            self.own_country.clone()
        } else {
            self.profile
                .as_ref()
                .map(|p| p.country.clone())
                .unwrap_or_default()
        };
        let placement_text = placement_label(placement).unwrap_or_else(|| {
            t(if self.profile_status == PlayerCardStatus::Loading {
                "lobby.playerCard.loadingPlacement"
            } else {
                "lobby.matchmaker.unplaced"
            })
        });
        let games_text = match &self.profile {
            Some(profile) => t_args(
                "lobby.playerCard.games",
                &[("count", &profile.games_played.to_string())],
            ),
            None => t("lobby.playerCard.ratingsLoading"),
        };
        let avatar_url = self
            .profile
            .as_ref()
            .filter(|p| !self.offline && !p.avatar_url.is_empty())
            .and_then(|p| secure_image_url(&p.avatar_url));
        let factions_disabled = self.search_locked();

        div()
            .id("matchmaker-player-card")
            .py(px(16.))
            .px(px(20.))
            .bg(colors.surface)
            .border_1()
            .border_color(colors.border)
            .rounded(colors.radius("lg"))
            .flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap(px(24.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(16.))
                    .min_w_0()
                    .child(division_badge(
                        "player-card-division-badge".into(),
                        placement,
                        46.0,
                        self.offline,
                        &placement_text,
                    ))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(4.))
                            .min_w_0()
                            // Clan tag, name and avatar; the name opens the
                            // player's own card, as the web card's does.
                            .child(
                                div()
                                    .id("matchmaker-player-name")
                                    .flex()
                                    .items_center()
                                    .gap(px(6.))
                                    .when_some(clan, |el, tag| {
                                        el.child(
                                            div()
                                                .text_size(px(14.))
                                                .text_color(colors.muted)
                                                .child(tag),
                                        )
                                    })
                                    .child(self.profile_name(display_name, cx))
                                    .when_some(avatar_url, |el, url| {
                                        el.child(
                                            crate::http::pictures::img(url)
                                                .w(px(40.))
                                                .h(px(20.))
                                                .object_fit(ObjectFit::Contain),
                                        )
                                    }),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .items_center()
                                    .gap(px(12.))
                                    .min_h(px(18.))
                                    .text_size(px(12.))
                                    .text_color(colors.muted)
                                    .when_some(crate::flags::flag(&flag_code), |el, flag| {
                                        el.child(
                                            img(flag)
                                                .size(px(16.))
                                                .flex_none()
                                                .object_fit(ObjectFit::Contain),
                                        )
                                    })
                                    .child(placement_text)
                                    .child(games_text),
                            )
                            .when(self.profile_status == PlayerCardStatus::Failed, |el| {
                                el.child(div().text_size(px(11.)).text_color(colors.warn).child(t(
                                    if self.profile.is_some() {
                                        "lobby.playerCard.refreshFailed"
                                    } else {
                                        "lobby.playerCard.unavailable"
                                    },
                                )))
                            })
                            .when(
                                self.profile
                                    .as_ref()
                                    .is_some_and(|p| !p.warnings.is_empty()),
                                |el| {
                                    el.child(
                                        div()
                                            .text_size(px(11.))
                                            .text_color(colors.warn)
                                            .child(t("lobby.matchmaker.detailsUnavailable")),
                                    )
                                },
                            ),
                    ),
            )
            .child(self.render_faction_picker(factions_disabled, cx))
    }

    fn render_faction_picker(&self, disabled: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = tokens(cx).clone();
        div()
            .id("matchmaker-factions")
            .role(Role::Group)
            .aria_label(t("lobby.matchmaker.factions.aria"))
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(6.))
            .children(MATCHMAKER_FACTIONS.iter().map(|&faction| {
                let active = self
                    .selected_factions
                    .iter()
                    .any(|item| item.eq_ignore_ascii_case(faction));
                let id = faction_id_from_name(faction).unwrap_or(1);
                let label = faction_label(id);
                let accent = colors.color(faction_color_token(id));
                let aria = t_args(
                    if active {
                        "lobby.matchmaker.queuingAs"
                    } else {
                        "lobby.matchmaker.alsoQueueAs"
                    },
                    &[("faction", &label)],
                );
                div()
                    .id(("faction-chip", usize::from(id)))
                    .role(Role::Button)
                    .aria_label(aria)
                    .min_h(px(44.))
                    .pl(px(if active { 11. } else { 12. }))
                    .pr(px(if active { 13. } else { 14. }))
                    .rounded(colors.radius("md"))
                    .map(|chip| {
                        if active {
                            chip.border_2()
                        } else {
                            chip.border_1()
                        }
                    })
                    .border_color(if active { accent } else { colors.border })
                    .bg(if active {
                        colors.surface_raised.blend(accent.opacity(0.12))
                    } else {
                        colors.surface_raised
                    })
                    .flex()
                    .items_center()
                    .justify_center()
                    .gap(px(9.))
                    .text_size(px(13.))
                    .font_weight(FontWeight(550.))
                    .text_color(if active { colors.text } else { colors.muted })
                    .when(!disabled, |el| {
                        el.cursor_pointer()
                            .hover(|s| s.border_color(accent).text_color(colors.text))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.request_faction_toggle(faction, window, cx);
                            }))
                    })
                    .when(disabled, |el| el.opacity(0.55))
                    .children(super::galactic_war::faction_emblem_svg(id).map(|svg| {
                        Icon::default()
                            .data(svg)
                            .size(px(18.))
                            .text_color(if active { accent } else { accent.opacity(0.4) })
                    }))
                    .child(label)
            }))
    }

    fn render_queues_section(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = tokens(cx).clone();
        let now = now_millis();
        let party_size = self.party.members.len() as i32;
        let party_needs_leader = self.party_needs_leader();
        let preparing = self.is_preparing();
        let is_searching = self.is_searching();
        let search_locked = self.search_locked();

        let selected_queues: Vec<&MatchmakerQueue> = self
            .queues
            .iter()
            .filter(|q| !self.unselected_queues.contains(&q.queue_name))
            .collect();
        let compatible_queues: Vec<String> = selected_queues
            .iter()
            .filter(|q| party_size <= q.team_size)
            .map(|q| q.queue_name.clone())
            .collect();
        let busy_members = members_in_game(
            &self.open_games,
            &self.live_games,
            &self.party,
            &self.players,
            self.own_id,
            &self.own_name,
            &self.join,
        );
        let can_search = !party_needs_leader
            && !compatible_queues.is_empty()
            && !search_locked
            && busy_members.is_empty();

        let active_mm_games: Vec<&Game> = self
            .live_games
            .iter()
            .filter(|game| game.game_type.eq_ignore_ascii_case("matchmaker"))
            .collect();

        let summary_text = match &self.matchmaking {
            MatchmakingState::Idle => {
                if compatible_queues.is_empty() {
                    t("lobby.matchmaker.hint.selectOne")
                } else {
                    t_count(
                        "lobby.matchmaker.summary.selected",
                        compatible_queues.len() as i64,
                    )
                }
            }
            MatchmakingState::Preparing { .. } => t("lobby.matchmaker.summary.preparing"),
            MatchmakingState::Searching { queue_names } => t_count(
                "lobby.matchmaker.summary.searching",
                queue_names.len() as i64,
            ),
            MatchmakingState::MatchFound { queue_name } => {
                t_args("lobby.matchmaker.summary.found", &[("queue", queue_name)])
            }
            MatchmakingState::Launching { .. } => t("lobby.matchmaker.summary.launching"),
            MatchmakingState::Cancelled { .. } => t("lobby.matchmaker.cancelled"),
        };

        let status_dot_color = match &self.matchmaking {
            MatchmakingState::Preparing { .. } | MatchmakingState::Searching { .. } => {
                colors.accent
            }
            MatchmakingState::MatchFound { .. } | MatchmakingState::Launching { .. } => colors.ok,
            MatchmakingState::Cancelled { .. } => colors.warn,
            MatchmakingState::Idle => colors.subtle,
        };

        let search_button_label = if is_searching {
            t("lobby.matchmaker.stopSearching")
        } else if search_locked {
            match self.matchmaking {
                MatchmakingState::MatchFound { .. } => t("lobby.matchmaker.state.found"),
                _ => t("lobby.matchmaker.state.launching"),
            }
        } else {
            t("lobby.matchmaker.startSearch")
        };

        let search_disabled = party_needs_leader || (!is_searching && !can_search);

        div()
            .id("matchmaker-queues-section")
            .p(px(20.))
            .bg(colors.surface)
            .border_1()
            .border_color(colors.border)
            .rounded(colors.radius("lg"))
            .flex()
            .flex_col()
            .gap(px(18.))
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
                            .child(kicker(t("lobby.matchmaker.gameModes"), &colors))
                            .child(
                                div()
                                    .id("matchmaker-queues-heading")
                                    .role(Role::Heading)
                                    .aria_level(2)
                                    .text_size(px(18.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(t("lobby.matchmaker.selectQueues")),
                            ),
                    )
                    .child(
                        crate::controls::button("matchmaker-explain-open")
                            .h(px(32.))
                            .icon(crate::theme::icon("info").size(px(15.)))
                            .label(t("lobby.matchmaker.explain.open"))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.open_explainer(window, cx);
                            })),
                    ),
            )
            .child(
                div()
                    .id("matchmaker-queue-grid")
                    .flex()
                    .flex_wrap()
                    .gap(px(16.))
                    .children(self.queues.iter().map(|queue| {
                        let remaining = seconds_until(queue, now);
                        let active_games = active_mm_games
                            .iter()
                            .filter(|game| game.max_players == queue.team_size * 2)
                            .count();
                        let profile_ratings = self
                            .profile
                            .as_ref()
                            .map(|p| p.ratings.as_slice())
                            .unwrap_or(&[]);
                        let queue_rating = rating_for_queue(
                            profile_ratings,
                            &queue.queue_name,
                            &self.own_lobby_ratings,
                        );
                        let queue_placement = self.profile.as_ref().and_then(|p| {
                            placement_for_queue(&p.league_placements, &queue.queue_name)
                        });
                        let searching_this = matches!(
                            &self.matchmaking,
                            MatchmakingState::Searching { queue_names }
                                if queue_names.iter().any(|name| name == &queue.queue_name)
                        );
                        let in_range = players_in_rating_range(
                            queue,
                            queue_rating.as_ref(),
                            usize::from(searching_this),
                        );
                        let graph = queue_rating_graph(queue, queue_rating.as_ref());
                        self.render_queue_card(
                            queue,
                            !self.unselected_queues.contains(&queue.queue_name),
                            party_needs_leader || search_locked || preparing,
                            party_size > queue.team_size,
                            state_for_queue(&self.matchmaking, &queue.queue_name),
                            active_games,
                            remaining,
                            queue_rating.as_ref(),
                            in_range,
                            queue_placement,
                            graph.as_ref(),
                            cx,
                        )
                    })),
            )
            .child(
                div()
                    .id("matchmaker-search-bar")
                    .role(Role::Status)
                    .mx(px(-20.))
                    .mb(px(-20.))
                    .pt(px(16.))
                    .px(px(20.))
                    .pb(px(20.))
                    .border_t_1()
                    .border_color(colors.border)
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(px(16.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(colors.space(2))
                            .flex_1()
                            .min_w(px(200.))
                            .child(
                                div()
                                    .size(px(8.))
                                    .flex_none()
                                    .rounded_full()
                                    .bg(status_dot_color),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(2.))
                                    .child(
                                        div()
                                            .text_size(px(14.))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child(summary_text),
                                    )
                                    .when(
                                        matches!(
                                            self.matchmaking,
                                            MatchmakingState::Searching { .. }
                                        ),
                                        |el| {
                                            el.child(
                                                div()
                                                    .text_size(px(12.))
                                                    .text_color(colors.muted)
                                                    .child(t("lobby.matchmaker.hint.editable")),
                                            )
                                        },
                                    )
                                    .when(preparing, |el| {
                                        el.child(
                                            div()
                                                .text_size(px(12.))
                                                .text_color(colors.muted)
                                                .child(t("lobby.matchmaker.hint.preparing")),
                                        )
                                    })
                                    .when(!is_searching && !busy_members.is_empty(), |el| {
                                        let joined = busy_members.join(", ");
                                        el.child(
                                            div().text_size(px(12.)).text_color(colors.warn).child(
                                                t_args(
                                                    "lobby.matchmaker.hint.inGame",
                                                    &[("names", &joined)],
                                                ),
                                            ),
                                        )
                                    })
                                    .when(self.party.members.len() > 1, |el| {
                                        let count = self.party.members.len().to_string();
                                        let size_label = format!("{count} vs {count}");
                                        el.child(
                                            div()
                                                .text_size(px(12.))
                                                .text_color(colors.muted)
                                                .child(t_args(
                                                    "lobby.matchmaker.partyFloor",
                                                    &[("count", &count), ("size", &size_label)],
                                                )),
                                        )
                                    }),
                            ),
                    )
                    .child(
                        crate::controls::button("matchmaker-search-button")
                            .primary()
                            .h(px(40.))
                            .px(px(20.))
                            .text_size(px(14.))
                            .label(search_button_label)
                            .disabled(search_disabled)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.toggle_search(&compatible_queues, cx);
                            })),
                    ),
            )
    }

    #[allow(clippy::too_many_arguments)]
    fn render_queue_card(
        &self,
        queue: &MatchmakerQueue,
        selected: bool,
        disabled: bool,
        incompatible: bool,
        status: QueueDisplayState,
        active_games: usize,
        seconds_until_pop: i64,
        rating: Option<&PlayerRatingSummary>,
        in_range: Option<usize>,
        placement: Option<&PlayerLeaguePlacement>,
        graph: Option<&QueueRatingGraph>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let colors = tokens(cx).clone();
        let title = queue_title(queue);
        let toggle_disabled = disabled || (incompatible && !selected);
        // The web card's `data-status` and `is-selected` rules: a status
        // colour while searching, the accent while only selected.
        let tone = match status {
            QueueDisplayState::Searching
            | QueueDisplayState::Found
            | QueueDisplayState::Launching => Some(colors.ok),
            QueueDisplayState::Cancelled => Some(colors.warn),
            QueueDisplayState::Idle if selected => Some(colors.accent),
            QueueDisplayState::Idle => None,
        };
        let status_badge = match status {
            QueueDisplayState::Searching => {
                Some((t("lobby.matchmaker.state.searching"), colors.ok))
            }
            QueueDisplayState::Found => Some((t("lobby.matchmaker.state.found"), colors.ok)),
            QueueDisplayState::Launching => {
                Some((t("lobby.matchmaker.state.launching"), colors.ok))
            }
            QueueDisplayState::Cancelled => {
                Some((t("lobby.matchmaker.state.cancelled"), colors.warn))
            }
            QueueDisplayState::Idle => None,
        };
        let rating_text = rating
            .map(|r| crate::views::leaderboard::format::number(i64::from(r.rating)))
            .unwrap_or_else(|| t("common.notAvailable"));
        let rating_hint = t(if rating.is_some() {
            "lobby.matchmaker.yourRating"
        } else {
            "lobby.matchmaker.unratedHint"
        });
        let placement_text =
            placement_label(placement).unwrap_or_else(|| t("lobby.matchmaker.unplaced"));
        let toggle_aria = t_args(
            if selected {
                "lobby.matchmaker.queueInSearch"
            } else {
                "lobby.matchmaker.queueAddToSearch"
            },
            &[("queue", &title)],
        );
        let queue_for_toggle = queue.clone();
        let queue_for_pool = queue.clone();
        let rating_value = rating.map(|r| r.rating);
        let fact = |icon: &str, text: String| {
            div()
                .flex()
                .items_center()
                .gap(px(5.))
                .child(crate::theme::icon(icon).size(px(16.)).flex_none())
                .child(text)
        };
        let breakdown = graph.map(|graph| {
            let graph = graph.clone();
            move |window: &mut Window, cx: &mut App| {
                let graph = graph.clone();
                Tooltip::element(move |_, cx| {
                    let colors = tokens(cx);
                    div()
                        .w(px(260.))
                        .flex()
                        .flex_col()
                        .gap(px(4.))
                        .child(
                            div()
                                .pb(px(5.))
                                .border_b_1()
                                .border_color(colors.border)
                                .text_size(px(11.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(colors.muted)
                                .child(t("lobby.matchmaker.queueByRating")),
                        )
                        .child(render_rating_sparkline(&graph, cx))
                })
                .build(window, cx)
            }
        });

        div()
            .id(SharedString::from(format!(
                "queue-card-{}",
                queue.queue_name
            )))
            .relative()
            .flex_1()
            .flex_basis(px(196.))
            .min_w(px(196.))
            .when(self.queues.len() < 4, |card| card.max_w(px(420.)))
            .bg(match tone {
                Some(tone) => colors.surface_raised.blend(tone.opacity(0.06)),
                None => colors.surface_raised,
            })
            .border_color(tone.unwrap_or(colors.border))
            .map(|card| {
                if tone.is_some() {
                    card.border_2()
                } else {
                    card.border_1()
                }
            })
            .rounded(colors.radius("lg"))
            .when(disabled || incompatible, |el| el.opacity(0.64))
            .child(
                div()
                    .id(SharedString::from(format!(
                        "queue-toggle-{}",
                        queue.queue_name
                    )))
                    .role(Role::Button)
                    .aria_label(toggle_aria)
                    .when(incompatible && selected, |card| {
                        let hint =
                            t_args("lobby.matchmaker.queueDropTooLarge", &[("queue", &title)]);
                        card.aria_description(hint.clone())
                            .tooltip(move |window, cx| {
                                gpui_kit::component::tooltip::Tooltip::new(hint.clone())
                                    .build(window, cx)
                            })
                    })
                    .flex()
                    .flex_col()
                    .gap(px(16.))
                    // The selected card's two-pixel border takes one pixel of
                    // padding, so its contents do not move.
                    .pt(px(if tone.is_some() { 17. } else { 18. }))
                    .px(px(if tone.is_some() { 15. } else { 16. }))
                    .pb(px(if tone.is_some() { 13. } else { 14. }))
                    .when(!toggle_disabled, |el| {
                        el.cursor_pointer()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.toggle_queue(&queue_for_toggle, cx);
                            }))
                    })
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(10.))
                            .child(
                                div()
                                    .size(px(20.))
                                    .flex_none()
                                    .rounded(colors.radius("sm"))
                                    .border_1()
                                    .border_color(if selected {
                                        colors.accent
                                    } else {
                                        colors.border_strong
                                    })
                                    .when(selected, |check| check.bg(colors.accent))
                                    .text_color(colors.accent_contrast)
                                    .text_size(px(13.))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(if selected { "\u{2713}" } else { "" }),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .child(
                                        div()
                                            .truncate()
                                            .text_size(px(15.))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child(title),
                                    )
                                    .when_some(status_badge, |el, (label, color)| {
                                        el.child(
                                            div()
                                                .text_size(px(11.))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(color)
                                                .child(label),
                                        )
                                    }),
                            )
                            .child(
                                div()
                                    .flex_none()
                                    .flex()
                                    .flex_col()
                                    .items_end()
                                    .child(
                                        div()
                                            .text_size(px(20.))
                                            .line_height(px(23.))
                                            .font_weight(FontWeight(650.))
                                            .child(rating_text),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(12.))
                                            .line_height(px(14.))
                                            .text_color(colors.subtle)
                                            .child(rating_hint),
                                    )
                                    .child(
                                        div().mt(px(4.)).child(division_badge(
                                            SharedString::from(format!(
                                                "queue-badge-{}",
                                                queue.queue_name
                                            ))
                                            .into(),
                                            placement,
                                            40.0,
                                            self.offline,
                                            &placement_text,
                                        )),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(5.))
                            .pr(px(108.))
                            .text_size(px(12.))
                            .text_color(colors.muted)
                            .child(fact("hourglass", format_clock_duration(seconds_until_pop)))
                            .child(
                                fact(
                                    "users",
                                    t_count(
                                        "lobby.matchmaker.queuedCount",
                                        i64::from(queue.num_players.max(0)),
                                    ),
                                )
                                .id(SharedString::from(format!(
                                    "queue-queued-{}",
                                    queue.queue_name
                                )))
                                .when_some(breakdown, |el, breakdown| el.tooltip(breakdown)),
                            )
                            .child(fact(
                                "play",
                                t_count("lobby.matchmaker.activeCount", active_games as i64),
                            ))
                            // Reserve the in-range row height even before ratings load.
                            .child(
                                fact(
                                    "check",
                                    t_args(
                                        "lobby.matchmaker.inRange",
                                        &[("count", &in_range.unwrap_or(0).to_string())],
                                    ),
                                )
                                .map(|el| match in_range {
                                    Some(_) => el
                                        .id("queue-in-range")
                                        .tooltip(|window, cx| {
                                            gpui_kit::component::tooltip::Tooltip::new(t(
                                                "lobby.matchmaker.inRangeHint",
                                            ))
                                            .build(window, cx)
                                        })
                                        .into_any_element(),
                                    None => el.opacity(0.).into_any_element(),
                                }),
                            )
                            .when(incompatible, |el| {
                                el.child(
                                    div()
                                        .text_size(px(12.))
                                        .text_color(colors.muted)
                                        .child(t("lobby.matchmaker.partyTooLarge")),
                                )
                            }),
                    ),
            )
            .child(
                div().absolute().right(px(16.)).bottom(px(14.)).child(
                    crate::controls::button(SharedString::from(format!(
                        "queue-map-pool-{}",
                        queue.queue_name
                    )))
                    .h(px(32.))
                    .icon(crate::theme::icon("maps").size(px(15.)))
                    .label(t("lobby.matchmaker.mapPool"))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.open_map_pool(&queue_for_pool, rating_value, window, cx);
                    })),
                ),
            )
    }
}

/// Compact rating-density sparkline for a queue's waiting searches, mirroring
/// `QueueRatingPlot` in `MatchmakerQueueCard.tsx` using design tokens.
fn render_rating_sparkline(graph: &QueueRatingGraph, cx: &App) -> Div {
    let colors = tokens(cx);
    let buckets = 24usize;
    let step = (graph.points.len().saturating_sub(1) / buckets).max(1);
    let marker_bucket = graph.marker.as_ref().map(|m| {
        let ratio = (m.rating / 2400.0).clamp(0.0, 1.0);
        ((ratio * (buckets - 1) as f64).round() as usize).min(buckets - 1)
    });

    div()
        .pt(px(4.))
        .flex()
        .flex_col()
        .gap(px(2.))
        .child(
            div()
                .h(px(28.))
                .w_full()
                .flex()
                .items_end()
                .gap(px(2.))
                .border_b_1()
                .border_color(colors.border)
                .children((0..buckets).map(|ix| {
                    let point_ix = (ix * step).min(graph.points.len() - 1);
                    let value = graph.points[point_ix].value;
                    let height = (value * 24.0).clamp(2.0, 24.0) as f32;
                    let is_marker = marker_bucket == Some(ix);
                    div()
                        .flex_1()
                        .h(px(height))
                        .rounded_t(px(2.))
                        .bg(if is_marker {
                            colors.ok
                        } else {
                            colors.accent.opacity(0.45)
                        })
                })),
        )
        .child(
            div()
                .flex()
                .justify_between()
                .text_size(px(11.))
                .text_color(colors.subtle)
                .children(
                    RATING_GRAPH_TICKS
                        .iter()
                        .map(|tick| div().child(tick.to_string())),
                ),
        )
}

impl Render for MatchmakerView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = tokens(cx).clone();
        if self.queues.is_empty() {
            return div()
                .id("matchmaker-empty")
                .flex_1()
                .size_full()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(colors.space(2))
                .child(
                    div()
                        .text_size(px(15.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(t("lobby.matchmaker.loading")),
                )
                .child(
                    div()
                        .text_size(px(12.))
                        .text_color(colors.muted)
                        .child(t("lobby.matchmaker.loadingHint")),
                )
                .into_any_element();
        }

        let viewport_w = f32::from(window.viewport_size().width);
        let stacked = viewport_w <= 1100.0;
        let max_chat = ((viewport_w - crate::shell::rail_width(window, cx)) * 0.34).max(260.0);
        let chat_width = self
            .drag_chat_width
            .map(|w| w as f32)
            .unwrap_or_else(|| party_chat_width(self.chat_width_stored))
            .min(
                if self.chat_width_stored > 0 || self.drag_chat_width.is_some() {
                    (viewport_w * 0.44).max(260.0)
                } else {
                    max_chat
                },
            );

        let player_card = self.render_player_card(cx);
        let party_strip = self.render_party_strip(cx);
        let queues_section = self.render_queues_section(cx);
        let recent_games = self.render_recent_games(cx);
        let chat_panel = self.render_party_chat(chat_width, stacked, cx);

        if stacked {
            return div()
                .id("matchmaker-layout-stacked")
                .flex_1()
                .min_h_0()
                .min_w_0()
                .overflow_y_scroll()
                .flex()
                .flex_col()
                .gap(colors.space(3))
                .child(player_card)
                .child(party_strip)
                .child(queues_section)
                .child(recent_games)
                .child(chat_panel)
                .into_any_element();
        }

        let main_column = div()
            .id("matchmaker-main")
            .flex_1()
            .min_w_0()
            .min_h_0()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap(colors.space(3))
            .pr(px(4.))
            .child(player_card)
            .child(party_strip)
            .child(queues_section)
            .child(recent_games);

        let divider = super::split_handle(
            "matchmaker-chat-divider",
            "lobby.matchmaker.resizeChat",
            chat_width,
            cx,
        )
        .w(px(6.))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                if event.click_count >= 2 {
                    this.drag_origin = None;
                    this.drag_chat_width = None;
                    this.save_chat_width(0, cx);
                    cx.notify();
                    return;
                }
                this.drag_origin = Some((f32::from(event.position.x), chat_width));
            }),
        )
        .on_key_down(cx.listener(move |this, event: &KeyDownEvent, _, cx| {
            let key = event.keystroke.key.as_str();
            let width = if key == "home" {
                0
            } else if let Some(delta) = super::split_nudge(key) {
                with_party_chat_resized(chat_width, delta).min((viewport_w * 0.44).max(260.) as u32)
            } else {
                return;
            };
            this.drag_origin = None;
            this.drag_chat_width = None;
            this.save_chat_width(width, cx);
            cx.stop_propagation();
            cx.notify();
        }));

        div()
            .id("matchmaker-layout")
            .flex_1()
            .min_h_0()
            .min_w_0()
            .overflow_hidden()
            .flex()
            .gap(colors.space(2))
            .on_mouse_move(cx.listener(move |this, event: &MouseMoveEvent, _, cx| {
                let Some((origin_x, origin_width)) = this.drag_origin else {
                    return;
                };
                if event.pressed_button != Some(MouseButton::Left) {
                    if let Some(width) = this.drag_chat_width.take() {
                        this.save_chat_width(width, cx);
                    }
                    this.drag_origin = None;
                    cx.notify();
                    return;
                }
                let delta = f32::from(event.position.x) - origin_x;
                this.drag_chat_width = Some(
                    with_party_chat_resized(origin_width, delta)
                        .min((viewport_w * 0.44).max(260.) as u32),
                );
                cx.notify();
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.drag_origin = None;
                    if let Some(width) = this.drag_chat_width.take() {
                        this.save_chat_width(width, cx);
                        cx.notify();
                    }
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.drag_origin = None;
                    if let Some(width) = this.drag_chat_width.take() {
                        this.save_chat_width(width, cx);
                        cx.notify();
                    }
                }),
            )
            .child(main_column)
            .child(divider)
            .child(chat_panel)
            .into_any_element()
    }
}

/// A section's small uppercase label over its heading (`.matchmaker-kicker`).
pub(super) fn kicker(text: String, colors: &crate::theme::Tokens) -> Div {
    div()
        .text_size(px(11.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(colors.subtle)
        .child(text.to_uppercase())
}
