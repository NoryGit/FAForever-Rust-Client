//! Game status swords, game summary card (shared by the roster hover popover
//! and the private conversation aside), player rating hover card, and zoomable
//! map preview dialog.
//!
//! Ported from `ui/src/features/chat/roster/GameStatusSword.tsx`,
//! `gameSummary.ts`, `GameSummaryCard.tsx`, `GameSummaryPopover.tsx`,
//! `PlayerRatingCard.tsx`, and `ratingRows.ts`.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, OnceLock};

use faf_domain::protocol::map_generator::is_generated_map;
use faf_domain::state::lobby::{EXP_JAVA_ADAPTER_TITLE_TAG, GO_ADAPTER_TITLE_TAG};
use faf_domain::state::replays::live_replay_delay_remaining;
use faf_domain::state::{Game, MapGeneratorCommand, PlayerLobbyRating, PlayerProfile};
use gpui_kit::component::button::ButtonVariants;
use gpui_kit::component::menu::ContextMenuExt;
use gpui_kit::component::Sizable;
use gpui_kit::prelude::*;
use gpui_kit::*;

use crate::i18n::{t, t_args};
use crate::theme::{icon, tokens, Tokens};
use crate::views::leaderboard::format::{leaderboard_label, number as format_number};
use crate::views::leaderboard::player_card;
use crate::views::map_zoom;
use crate::views::play::maps::large_preview_copy;

use super::model::now_seconds;
use super::people::{player_menu_for_game, RosterTier};
use super::ChatView;

pub(super) const GLOBAL_LEADERBOARD: &str = "global";

/// Leaderboards in display order, matching `LEADERBOARD_ORDER` in
/// `ui/src/shared/playerRatings.ts`.
pub(super) const LEADERBOARD_ORDER: [&str; 5] =
    ["global", "ladder_1v1", "tmm_2v2", "tmm_3v3", "tmm_4v4"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum GamePresenceStatus {
    Hosting,
    Lobbying,
    Playing,
    PlayingDelayed,
}

impl GamePresenceStatus {
    pub fn is_live(self) -> bool {
        matches!(self, Self::Playing | Self::PlayingDelayed)
    }

    pub fn label_key(self) -> &'static str {
        match self {
            Self::Hosting => "chat.presence.hosting",
            Self::Lobbying => "chat.presence.lobbying",
            Self::Playing => "chat.presence.playing",
            Self::PlayingDelayed => "chat.presence.playingDelayed",
        }
    }

    pub fn sword_alt_key(self) -> &'static str {
        match self {
            Self::Hosting => "chat.sword.hosting",
            Self::Lobbying => "chat.sword.lobbying",
            Self::Playing => "chat.sword.playing",
            Self::PlayingDelayed => "chat.sword.playingDelayed",
        }
    }
}

#[derive(Clone, Debug)]
pub(super) struct GamePresence {
    pub game: Arc<Game>,
    pub status: GamePresenceStatus,
}

#[derive(Clone, Debug)]
pub(super) struct GameSummaryPlayer {
    pub login: String,
    pub country: String,
    pub rating: Option<i32>,
    pub profile: Option<PlayerProfile>,
}

#[derive(Clone, Debug)]
pub(super) struct GameSummaryTeam {
    pub id: String,
    pub label: String,
    pub rating: Option<i32>,
    pub players: Vec<GameSummaryPlayer>,
}

fn sword_image(status: GamePresenceStatus) -> Arc<Image> {
    static HOST: OnceLock<Arc<Image>> = OnceLock::new();
    static LOBBY: OnceLock<Arc<Image>> = OnceLock::new();
    static PLAYING: OnceLock<Arc<Image>> = OnceLock::new();
    static PLAYING5: OnceLock<Arc<Image>> = OnceLock::new();
    match status {
        GamePresenceStatus::Hosting => HOST
            .get_or_init(|| {
                Arc::new(Image::from_bytes(
                    ImageFormat::Png,
                    include_bytes!("../../../ui/src/features/chat/assets/status/host.png").to_vec(),
                ))
            })
            .clone(),
        GamePresenceStatus::Lobbying => LOBBY
            .get_or_init(|| {
                Arc::new(Image::from_bytes(
                    ImageFormat::Png,
                    include_bytes!("../../../ui/src/features/chat/assets/status/lobby.png")
                        .to_vec(),
                ))
            })
            .clone(),
        GamePresenceStatus::Playing => PLAYING
            .get_or_init(|| {
                Arc::new(Image::from_bytes(
                    ImageFormat::Png,
                    include_bytes!("../../../ui/src/features/chat/assets/status/playing.png")
                        .to_vec(),
                ))
            })
            .clone(),
        GamePresenceStatus::PlayingDelayed => PLAYING5
            .get_or_init(|| {
                Arc::new(Image::from_bytes(
                    ImageFormat::Png,
                    include_bytes!("../../../ui/src/features/chat/assets/status/playing5.png")
                        .to_vec(),
                ))
            })
            .clone(),
    }
}

/// Authentic FAF sword status indicator matching `GameStatusSword.tsx`.
pub(super) fn render_status_sword(status: GamePresenceStatus) -> AnyElement {
    div()
        .id(SharedString::from(format!(
            "chat-sword-{}",
            status.sword_alt_key()
        )))
        .role(Role::Image)
        .aria_label(t(status.sword_alt_key()))
        .flex_none()
        .w(px(18.0))
        .h(px(18.0))
        .flex()
        .items_center()
        .justify_center()
        .child(
            img(sword_image(status))
                .w(px(16.0))
                .h(px(16.0))
                .object_fit(ObjectFit::Contain),
        )
        .into_any_element()
}

pub(super) fn is_live_replay_delayed(launched_at: Option<u32>, now_seconds: u32) -> bool {
    live_replay_delay_remaining(launched_at, now_seconds) > 0
}

/// Build a case-insensitive index from login to authoritative game presence.
/// Live games win over open lobbies.
pub(super) fn game_presence_index(
    open_games: &[Game],
    live_games: &[Game],
    now_seconds: u32,
) -> HashMap<String, GamePresence> {
    let mut result = HashMap::with_capacity((open_games.len() + live_games.len()) * 4);
    let mut seen = HashSet::new();
    for game in open_games {
        seen.clear();
        let shared = Arc::new(game.clone());
        for login in std::iter::once(game.host.as_str())
            .chain(game.teams.values().flatten().map(String::as_str))
        {
            if login.is_empty() {
                continue;
            }
            let key = login.to_ascii_lowercase();
            if seen.insert(key.clone()) {
                let status = if game.host.eq_ignore_ascii_case(login) {
                    GamePresenceStatus::Hosting
                } else {
                    GamePresenceStatus::Lobbying
                };
                result.insert(
                    key,
                    GamePresence {
                        game: shared.clone(),
                        status,
                    },
                );
            }
        }
    }
    for game in live_games {
        let status = if is_live_replay_delayed(game.launched_at, now_seconds) {
            GamePresenceStatus::PlayingDelayed
        } else {
            GamePresenceStatus::Playing
        };
        seen.clear();
        let shared = Arc::new(game.clone());
        for login in std::iter::once(game.host.as_str())
            .chain(game.teams.values().flatten().map(String::as_str))
        {
            if login.is_empty() {
                continue;
            }
            let key = login.to_ascii_lowercase();
            if seen.insert(key.clone()) {
                result.insert(
                    key,
                    GamePresence {
                        game: shared.clone(),
                        status,
                    },
                );
            }
        }
    }
    result
}

/// Find the authoritative game presence for one player without indexing every game.
pub(super) fn game_presence_for_player(
    open_games: &[Game],
    live_games: &[Game],
    login: &str,
    now_seconds: u32,
) -> Option<GamePresence> {
    if login.is_empty() {
        return None;
    }
    let contains_player = |game: &Game| {
        game.host.eq_ignore_ascii_case(login)
            || game
                .teams
                .values()
                .flatten()
                .any(|name| name.eq_ignore_ascii_case(login))
    };
    if let Some(game) = live_games.iter().rev().find(|g| contains_player(g)) {
        let status = if is_live_replay_delayed(game.launched_at, now_seconds) {
            GamePresenceStatus::PlayingDelayed
        } else {
            GamePresenceStatus::Playing
        };
        return Some(GamePresence {
            game: Arc::new(game.clone()),
            status,
        });
    }
    open_games
        .iter()
        .rev()
        .find(|g| contains_player(g))
        .map(|game| {
            let status = if game.host.eq_ignore_ascii_case(login) {
                GamePresenceStatus::Hosting
            } else {
                GamePresenceStatus::Lobbying
            };
            GamePresence {
                game: Arc::new(game.clone()),
                status,
            }
        })
}

/// Epoch second when the elapsed clock for `presence` started.
pub(super) fn game_started_seconds(presence: &GamePresence) -> Option<i64> {
    let started = match presence.status {
        GamePresenceStatus::Hosting | GamePresenceStatus::Lobbying => presence
            .game
            .hosted_at
            .as_deref()
            .and_then(crate::datetime::parse_instant),
        GamePresenceStatus::Playing | GamePresenceStatus::PlayingDelayed => {
            presence.game.launched_at.map(i64::from)
        }
    };
    started.filter(|&value| value > 0)
}

/// How long `presence` has been going, in seconds, clamped at zero.
pub(super) fn game_elapsed_seconds(presence: &GamePresence, now: i64) -> Option<u64> {
    let started = game_started_seconds(presence)?;
    Some(now.saturating_sub(started).max(0) as u64)
}

/// Format elapsed game time to the second, matching `formatGameTime`.
pub(super) fn format_game_time(seconds: u64) -> String {
    let hours = seconds / 3_600;
    let minutes = (seconds % 3_600) / 60;
    let secs = seconds % 60;
    let secs_str = format!("{secs:02}");
    if hours > 0 {
        t_args(
            "duration.hoursMinutesSeconds",
            &[
                ("hours", &hours.to_string()),
                ("minutes", &format!("{minutes:02}")),
                ("seconds", &secs_str),
            ],
        )
    } else {
        t_args(
            "duration.minutesSeconds",
            &[("minutes", &minutes.to_string()), ("seconds", &secs_str)],
        )
    }
}

pub(super) fn observer_team(team: &str) -> bool {
    team == "-1" || team == "null"
}

pub(super) fn playing_count(game: &Game) -> usize {
    if game.teams.is_empty() {
        return usize::try_from(game.players).unwrap_or(0);
    }
    game.teams
        .iter()
        .filter(|(team, _)| !observer_team(team))
        .map(|(_, players)| players.len())
        .sum()
}

pub(super) fn game_leaderboard(rating_type: &str) -> &str {
    if rating_type.is_empty() {
        GLOBAL_LEADERBOARD
    } else {
        rating_type
    }
}

pub(super) fn displayed_rating(profile: Option<&PlayerProfile>, leaderboard: &str) -> Option<i32> {
    let profile = profile?;
    if let Some(entry) = profile
        .ratings
        .iter()
        .find(|rating| rating.leaderboard == leaderboard)
    {
        return Some(entry.rating);
    }
    if leaderboard == GLOBAL_LEADERBOARD && profile.ratings.is_empty() && profile.global_rating != 0
    {
        return Some(profile.global_rating);
    }
    None
}

/// Every rating the profile carries, ordered like `ratingRows.ts`.
pub(super) fn ordered_ratings(profile: &PlayerProfile) -> Vec<PlayerLobbyRating> {
    let mut ratings = profile.ratings.clone();
    if ratings.is_empty() && profile.global_rating != 0 {
        ratings.push(PlayerLobbyRating {
            leaderboard: GLOBAL_LEADERBOARD.to_owned(),
            rating: profile.global_rating,
            mean: 0.0,
            deviation: 0.0,
            games_played: 0,
        });
    }
    ratings.sort_by(|left, right| {
        let left_rank = LEADERBOARD_ORDER
            .iter()
            .position(|&board| board == left.leaderboard)
            .unwrap_or(LEADERBOARD_ORDER.len());
        let right_rank = LEADERBOARD_ORDER
            .iter()
            .position(|&board| board == right.leaderboard)
            .unwrap_or(LEADERBOARD_ORDER.len());
        left_rank
            .cmp(&right_rank)
            .then_with(|| left.leaderboard.cmp(&right.leaderboard))
    });
    ratings
}

fn display_team_name(id: &str, sole_team: bool) -> String {
    if id == "0" {
        return t("chat.team.none");
    }
    if observer_team(id) {
        return t("lobby.details.observers");
    }
    let Ok(numeric) = id.parse::<i32>() else {
        return t_args("lobby.details.team", &[("id", id)]);
    };
    if numeric == 1 {
        return t(if sole_team {
            "lobby.browser.freeForAll"
        } else {
            "lobby.browser.unassigned"
        });
    }
    t_args("lobby.details.team", &[("id", &(numeric - 1).to_string())])
}

fn team_order(id: &str) -> (u8, i64, &str) {
    if observer_team(id) {
        (2, i64::MAX, id)
    } else if let Ok(numeric) = id.parse::<i64>() {
        (0, numeric, id)
    } else {
        (1, i64::MAX - 1, id)
    }
}

pub(super) fn game_team_summaries(
    game: &Game,
    profiles: &HashMap<String, PlayerProfile>,
) -> Vec<GameSummaryTeam> {
    let leaderboard = game_leaderboard(&game.rating_type);
    let mut occupied: Vec<(&String, &Vec<String>)> = game
        .teams
        .iter()
        .filter(|(_, players)| !players.is_empty())
        .collect();
    let sole_team = occupied.iter().filter(|(id, _)| !observer_team(id)).count() == 1;
    occupied.sort_by(|(left, _), (right, _)| team_order(left).cmp(&team_order(right)));
    occupied
        .into_iter()
        .map(|(id, logins)| {
            let players: Vec<GameSummaryPlayer> = logins
                .iter()
                .map(|login| {
                    let profile = profiles.get(&login.to_ascii_lowercase()).cloned();
                    let rating = displayed_rating(profile.as_ref(), leaderboard);
                    let country = profile
                        .as_ref()
                        .map_or_else(String::new, |p| p.country.clone());
                    GameSummaryPlayer {
                        login: login.clone(),
                        country,
                        rating,
                        profile,
                    }
                })
                .collect();
            let mut sum = 0i32;
            let mut any_rated = false;
            for player in &players {
                if let Some(rating) = player.rating {
                    sum += rating;
                    any_rated = true;
                }
            }
            GameSummaryTeam {
                id: id.clone(),
                label: display_team_name(id, sole_team),
                rating: any_rated.then_some(sum),
                players,
            }
        })
        .collect()
}

/// Strip `[go-adapter]` and `[exp-java-adapter]` markers from a game title,
/// matching `splitGoAdapterTitle`.
pub(super) fn strip_adapter_tags(title: &str) -> String {
    let mut out = title.to_owned();
    for tag in [GO_ADAPTER_TITLE_TAG, EXP_JAVA_ADAPTER_TITLE_TAG] {
        let lower_tag = tag.to_ascii_lowercase();
        while let Some(pos) = out.to_ascii_lowercase().find(&lower_tag) {
            out.replace_range(pos..pos + tag.len(), "");
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// A 16 px country flag as `.chat-flag` draws it, or an empty box of the same
/// size so the names beside it stay in one column. The flag names its country,
/// on hover too when `hover` is set.
pub(super) fn flag_box(id: impl Into<ElementId>, country: &str, hover: bool) -> AnyElement {
    let flag = (!country.trim().is_empty())
        .then(|| crate::flags::flag(country))
        .flatten();
    match flag {
        Some(flag) => crate::flags::labelled(id, country, flag, hover)
            .w(px(16.0))
            .h(px(16.0))
            .rounded(px(1.0))
            .into_any_element(),
        None => div().flex_none().w(px(16.0)).h(px(16.0)).into_any_element(),
    }
}

/// One line of facts with a dot in front of every fact, as `.chat-game-meta`
/// draws it. The row is pulled 14 px left into a clipped strip, so a fact that
/// starts a line has its dot out of sight and no line opens with a stray dot.
fn dotted_facts(facts: Vec<AnyElement>, size: f32, colors: &Tokens) -> Div {
    div()
        .overflow_hidden()
        .mt(px(2.0))
        .text_size(px(size))
        .text_color(colors.muted)
        .child(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap_y(px(2.0))
                .ml(px(-14.0))
                .children(facts.into_iter().map(|fact| {
                    div()
                        .relative()
                        .flex()
                        .items_center()
                        .ml(px(14.0))
                        .whitespace_nowrap()
                        .child(
                            div()
                                .absolute()
                                .left(px(-9.0))
                                .text_color(colors.subtle)
                                .child("\u{00B7}"),
                        )
                        .child(fact)
                })),
        )
}

/// Floating player rating hover card, ported from `PlayerRatingCard.tsx`
/// (`.chat-player-card`): as wide as the name and the table need, between
/// 210 and 260 px.
pub(super) fn render_player_rating_card(
    name: &str,
    profile: Option<&PlayerProfile>,
    colors: &Tokens,
) -> AnyElement {
    let ratings = profile.map(ordered_ratings).unwrap_or_default();
    let heading_aria = t_args("chat.rating.heading", &[("name", name)]);
    let mut header = div()
        .flex()
        .items_center()
        .gap(px(6.0))
        .pb(px(6.0))
        .border_b_1()
        .border_color(colors.border);
    if let Some(avatar_url) = profile
        .map(|p| p.avatar_url.as_str())
        .filter(|url| !url.is_empty())
    {
        header = header.child(
            div()
                .flex_none()
                .rounded(colors.radius("sm"))
                .overflow_hidden()
                .child(crate::avatar::avatar(avatar_url.to_owned(), 40., 20.)),
        );
    }
    if let Some(country) = profile
        .map(|p| p.country.as_str())
        .filter(|c| !c.trim().is_empty())
    {
        header = header.child(flag_box("rating-card-flag", country, false));
    }
    header = header.child(
        div()
            .min_w_0()
            .truncate()
            .font_weight(FontWeight::BOLD)
            .text_size(px(13.0))
            .text_color(colors.text)
            .child(name.to_owned()),
    );

    let empty = |key: &str| {
        div()
            .mt(px(8.0))
            .text_size(px(12.0))
            .text_color(colors.muted)
            .child(t(key))
            .into_any_element()
    };
    let body: AnyElement = match profile {
        None => empty("chat.rating.none"),
        Some(_) if ratings.is_empty() => empty("chat.rating.unrated"),
        Some(_) => {
            // One grid for the whole list (leaderboard, rating, games), so the
            // ratings of every row line up by place value.
            let mut grid = div()
                .mt(px(8.0))
                .grid()
                .grid_cols(3)
                .gap_x(px(10.0))
                .gap_y(px(3.0))
                .text_size(px(12.0));
            for entry in ratings {
                let count_str = format_number(i64::from(entry.games_played));
                grid = grid
                    .child(
                        div()
                            .min_w_0()
                            .pr(px(20.0))
                            .truncate()
                            .text_color(colors.muted)
                            .child(leaderboard_label(&entry.leaderboard)),
                    )
                    .child(
                        div()
                            .flex()
                            .justify_end()
                            .font_weight(FontWeight::BOLD)
                            .text_color(colors.text)
                            .child(format_number(i64::from(entry.rating))),
                    )
                    .child(
                        div()
                            .flex()
                            .justify_end()
                            .items_end()
                            .text_size(px(11.0))
                            .text_color(colors.muted)
                            .when(entry.games_played > 0, |cell| {
                                cell.child(t_args("chat.rating.games", &[("count", &count_str)]))
                            }),
                    );
            }
            grid.into_any_element()
        }
    };

    div()
        .id("chat-player-rating-card")
        .role(Role::Tooltip)
        .aria_label(heading_aria)
        .min_w(px(210.0))
        .max_w(px(260.0))
        .p(px(10.0))
        .flex()
        .flex_col()
        .bg(colors.surface_raised)
        .border_1()
        .border_color(colors.border_strong)
        .rounded(colors.radius("md"))
        .shadow(colors.popover_shadow())
        .text_color(colors.text)
        .child(header)
        .child(body)
        .into_any_element()
}

/// Where a game summary card is drawn: the roster's hover card, or the panel
/// beside a private conversation at one of its widths.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum CardPlace {
    Popover,
    Aside(RosterTier),
}

impl CardPlace {
    /// How many team columns fit. The hover card is 460 px with two teams
    /// side by side; the panel lays teams out side by side only when wide
    /// (`repeat(auto-fit, minmax(180px, 1fr))`).
    fn team_columns(self, teams: usize, aside_width: f32) -> usize {
        let fit = match self {
            Self::Popover => 2,
            Self::Aside(RosterTier::Wide) => (((aside_width + 16.0) / 196.0) as usize).max(1),
            Self::Aside(_) => 1,
        };
        fit.min(teams).max(1)
    }
}

impl ChatView {
    /// Render the shared game summary card used by both the roster hover popover
    /// and the private conversation aside. Ported from `GameSummaryCard.tsx`
    /// and its `.chat-game-*` rules in `chat.css`.
    pub(super) fn render_game_summary_card(
        &mut self,
        presence: &GamePresence,
        place: CardPlace,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let colors = tokens(cx).clone();
        let in_aside = matches!(place, CardPlace::Aside(_));
        let interactive_players = in_aside;
        let game = &presence.game;
        let game_id = game.id;
        let is_live = presence.status.is_live();
        let map_folder = game.map.clone();
        let map_display = self.maps.display_name(&map_folder).to_owned();
        let map_thumb = self
            .previews
            .image(&self.core, &self.maps, &map_folder, false, cx);

        let clean_title = strip_adapter_tags(&game.title);
        let title_text = if clean_title.is_empty() {
            t("chat.game.untitled")
        } else {
            clean_title
        };
        let status_text = t(presence.status.label_key()).to_uppercase();
        let elapsed_label = if is_live {
            t("chat.game.gameTime")
        } else {
            t("chat.game.openFor")
        };
        let elapsed =
            game_elapsed_seconds(presence, i64::from(now_seconds())).map(format_game_time);
        let leaderboard = game_leaderboard(&game.rating_type);
        let players_text = t_args(
            "chat.game.players",
            &[
                ("count", &playing_count(game).to_string()),
                ("max", &game.max_players.to_string()),
            ],
        );
        let avg_text = (game.average_rating > 0).then(|| {
            if leaderboard == GLOBAL_LEADERBOARD {
                t_args(
                    "chat.game.average",
                    &[("rating", &game.average_rating.to_string())],
                )
            } else {
                t_args(
                    "chat.game.boardAverage",
                    &[
                        ("rating", &game.average_rating.to_string()),
                        ("board", &leaderboard_label(leaderboard)),
                    ],
                )
            }
        });
        // `.chat-game-status.is-*`: the status word on a 12 % tint of its colour.
        let (status_fg, status_bg) = match presence.status {
            GamePresenceStatus::Playing => (colors.color("ok-text"), colors.ok.opacity(0.12)),
            GamePresenceStatus::PlayingDelayed => {
                (colors.color("error-text"), colors.error.opacity(0.12))
            }
            GamePresenceStatus::Hosting => (colors.text, colors.accent.opacity(0.12)),
            GamePresenceStatus::Lobbying => (colors.muted, colors.muted.opacity(0.12)),
        };

        let is_gen = is_generated_map(&map_folder);
        let (gen_busy, gen_missing) = if is_gen {
            self.core.read(cx).read(|state| {
                let busy = state.map_generator.status.is_busy();
                let installed = state
                    .maps
                    .installed
                    .iter()
                    .any(|m| m.folder_name.eq_ignore_ascii_case(&map_folder));
                (busy, !installed)
            })
        } else {
            (false, false)
        };

        let presence_for_preview = presence.clone();
        let enlarge_label = t_args("maps.preview.enlarge", &[("name", &map_display)]);
        let map_box = div()
            .relative()
            .flex_none()
            .w(px(64.0))
            .h(px(64.0))
            .child(
                div()
                    .id(SharedString::from(format!("chat-game-map-{game_id}")))
                    .role(Role::Button)
                    .aria_label(enlarge_label.clone())
                    .size_full()
                    .rounded(colors.radius("sm"))
                    .overflow_hidden()
                    .bg(colors.surface)
                    .border_1()
                    .border_color(gpui_kit::transparent_black())
                    .hover(|s| s.border_color(colors.border_strong))
                    .cursor_pointer()
                    .tooltip(move |window, cx| {
                        gpui_kit::component::tooltip::Tooltip::new(enlarge_label.clone())
                            .build(window, cx)
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.open_map_preview(presence_for_preview.clone(), cx);
                    }))
                    .child(map_thumb),
            )
            // On the picture only in the hover card: the panel offers it as a
            // button of its own beside Join.
            .when(!in_aside && is_gen && (gen_missing || gen_busy), |wrap| {
                let name = map_folder.clone();
                let gen_label = t(if gen_busy {
                    "lobby.browser.generatingMap"
                } else {
                    "lobby.browser.generateMap"
                });
                let tip = gen_label.clone();
                wrap.child(
                    div()
                        .id(SharedString::from(format!("chat-game-gen-{game_id}")))
                        .role(Role::Button)
                        .aria_label(gen_label)
                        .absolute()
                        .top(px(3.0))
                        .right(px(3.0))
                        .w(px(22.0))
                        .h(px(22.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .border_1()
                        .border_color(colors.border)
                        .rounded(colors.radius("sm"))
                        .bg(colors.bg)
                        .text_color(colors.text)
                        .tooltip(move |window, cx| {
                            gpui_kit::component::tooltip::Tooltip::new(tip.clone())
                                .build(window, cx)
                        })
                        .when(gen_busy, |el| el.opacity(0.6))
                        .when(!gen_busy, |el| {
                            el.cursor_pointer()
                                .hover(|s| s.bg(colors.surface_hover))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.dispatch(
                                        cx,
                                        MapGeneratorCommand::GenerateNamed {
                                            map_name: name.clone(),
                                        },
                                    );
                                    cx.stop_propagation();
                                }))
                        })
                        .child(icon(if gen_busy { "refresh" } else { "plus" }).size(px(12.0))),
                )
            });

        // `.chat-game-popover-action`: a filled, outlined button at the end of
        // the title's line, not the client's primary button.
        let action_button = (!in_aside).then(|| {
            let label = t(if is_live {
                "chat.aside.watch"
            } else {
                "chat.aside.join"
            });
            let hover_bg = colors.surface_hover.blend(colors.text.opacity(0.08));
            div()
                .id(SharedString::from(format!("chat-game-action-{game_id}")))
                .role(Role::Button)
                .aria_label(label.clone())
                .flex_none()
                .flex()
                .items_center()
                .gap(px(6.0))
                .h(px(26.0))
                .px(px(10.0))
                .text_size(px(12.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(colors.text)
                .whitespace_nowrap()
                .bg(colors.surface_hover)
                .border_1()
                .border_color(colors.border_strong)
                .rounded(colors.radius("sm"))
                .cursor_pointer()
                .hover(move |s| s.bg(hover_bg))
                .active(|s| s.bg(colors.surface))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.close_hover_cards(cx);
                    this.open_game(game_id, is_live, window, cx);
                }))
                .child(icon(if is_live { "eye" } else { "play" }).size(px(14.0)))
                .child(label)
        });

        let mut facts: Vec<AnyElement> = vec![div()
            .flex()
            .items_center()
            .gap(colors.space(2))
            .child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .h(px(20.0))
                    .px(px(8.0))
                    .rounded(px(999.0))
                    .bg(status_bg)
                    .text_color(status_fg)
                    .text_size(px(11.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .line_height(px(20.0))
                    .child(status_text),
            )
            .when_some(elapsed, |state, time| {
                state.child(
                    div()
                        .id(SharedString::from(format!("chat-game-elapsed-{game_id}")))
                        .aria_label(format!("{elapsed_label} {time}"))
                        .text_color(colors.text)
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(time),
                )
            })
            .into_any_element()];
        if !game.mod_name.eq_ignore_ascii_case("faf") {
            facts.push(div().child(game.mod_name.to_uppercase()).into_any_element());
        }
        facts.push(div().child(players_text).into_any_element());
        if let Some(avg) = avg_text {
            facts.push(div().child(avg).into_any_element());
        }

        let (title_size, title_weight, meta_size, row_size) = if in_aside {
            (16.0, FontWeight(650.0), 11.0, 13.0)
        } else {
            (14.0, FontWeight::SEMIBOLD, 12.0, 12.0)
        };

        let header = div()
            .flex()
            .items_center()
            .gap(colors.space(3))
            .child(map_box)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(2.0))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(colors.space(2))
                            .min_w_0()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .font_weight(title_weight)
                                    .text_size(px(title_size))
                                    .text_color(colors.text)
                                    .child(title_text),
                            )
                            .children(action_button),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_size(px(12.0))
                            .text_color(colors.muted)
                            .child(t_args("replays.card.onMap", &[("map", &map_display)])),
                    )
                    .child(dotted_facts(facts, meta_size, &colors)),
            );

        let teams = game_team_summaries(game, &self.model.profiles);
        let contested = teams.iter().filter(|team| !observer_team(&team.id)).count() > 1;
        let show_decorations = place != CardPlace::Aside(RosterTier::Narrow);
        let columns = place.team_columns(teams.len(), f32::from(self.roster_width) - 24.0);
        let view = cx.weak_entity();

        let teams_el: AnyElement = if teams.is_empty() {
            div()
                .mt(colors.space(2))
                .text_size(px(12.0))
                .text_color(colors.muted)
                .child(t("chat.game.noLineup"))
                .into_any_element()
        } else {
            let team_cards = teams.into_iter().map(|team| {
                let show_team_rating = contested
                    && !observer_team(&team.id)
                    && team.players.len() > 1
                    && team.rating.is_some();
                let team_rating = team.rating;
                let has_avatars = show_decorations
                    && team.players.iter().any(|p| {
                        p.profile
                            .as_ref()
                            .is_some_and(|prof| !prof.avatar_url.is_empty())
                    });
                let combined_tip = t("lobby.browser.combinedRating");
                div()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(
                        // The replay cards' ruled, upper-case team line, with
                        // the combined rating over the column it adds up.
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(colors.space(2))
                            .mb(px(4.0))
                            .pb(px(4.0))
                            .border_b_1()
                            .border_color(colors.border)
                            .text_size(px(11.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(colors.muted)
                            .child(div().min_w_0().truncate().child(team.label.to_uppercase()))
                            .when(show_team_rating, |head| {
                                head.child(
                                    div()
                                        .id(SharedString::from(format!(
                                            "chat-team-rating-{game_id}-{}",
                                            team.id
                                        )))
                                        .flex_none()
                                        .aria_label(format!(
                                            "{} {}",
                                            combined_tip,
                                            team_rating.unwrap_or(0)
                                        ))
                                        .tooltip(move |window, cx| {
                                            gpui_kit::component::tooltip::Tooltip::new(
                                                combined_tip.clone(),
                                            )
                                            .build(window, cx)
                                        })
                                        .child(team_rating.unwrap_or(0).to_string()),
                                )
                            }),
                    )
                    .children(team.players.into_iter().enumerate().map(|(ix, player)| {
                        let login = player.login.clone();
                        let login_hover = login.clone();
                        let login_click = login.clone();
                        let login_menu = login.clone();
                        let player_id = player.profile.as_ref().map(|p| p.id);
                        let avatar = player
                            .profile
                            .as_ref()
                            .filter(|p| !p.avatar_url.is_empty())
                            .map(|p| (p.avatar_url.clone(), p.avatar_tooltip.clone()));
                        let country = player.country.clone();
                        let view = view.clone();

                        let name_el =
                            div()
                                .id(SharedString::from(format!(
                                    "chat-game-player-{game_id}-{}-{ix}",
                                    team.id
                                )))
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_color(colors.text)
                                .when(interactive_players, |el| {
                                    el.cursor_pointer().hover(|s| s.underline()).on_click(
                                        cx.listener(move |this, event: &ClickEvent, window, cx| {
                                            if event.click_count() >= 2 {
                                                this.open_conversation(
                                                    login_click.clone(),
                                                    window,
                                                    cx,
                                                );
                                            } else {
                                                player_card::open(
                                                    &this.core,
                                                    player_id,
                                                    login_click.clone(),
                                                    None,
                                                    window,
                                                    cx,
                                                );
                                            }
                                        }),
                                    )
                                })
                                .on_hover(cx.listener(move |this, hovered: &bool, window, cx| {
                                    if *hovered {
                                        this.schedule_rating_card(
                                            login_hover.clone(),
                                            f32::from(window.mouse_position().y),
                                            window,
                                            cx,
                                        );
                                    } else {
                                        this.cancel_rating_card(&login_hover, cx);
                                    }
                                }))
                                .child(login);

                        let name_el = if interactive_players {
                            name_el
                                .context_menu(move |menu, _, cx| {
                                    player_menu_for_game(
                                        menu,
                                        &view,
                                        &login_menu,
                                        Some(game_id),
                                        cx,
                                    )
                                })
                                .into_any_element()
                        } else {
                            name_el.into_any_element()
                        };

                        // Avatar, flag, name, rating: the order the channel
                        // roster beside this card draws a player in.
                        div()
                            .min_h(px(24.0))
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .text_size(px(row_size))
                            .when(has_avatars, |row| {
                                let mut slot = div()
                                    .id(SharedString::from(format!(
                                        "chat-game-avatar-{game_id}-{}-{ix}",
                                        team.id
                                    )))
                                    .flex_none()
                                    .w(px(40.0))
                                    .h(px(20.0));
                                if let Some((url, tip)) = avatar {
                                    slot = slot.child(crate::avatar::avatar(url, 40., 20.));
                                    if !tip.is_empty() {
                                        slot = slot.tooltip(move |window, cx| {
                                            gpui_kit::component::tooltip::Tooltip::new(tip.clone())
                                                .build(window, cx)
                                        });
                                    }
                                }
                                row.child(slot)
                            })
                            .when(show_decorations, |row| {
                                row.child(flag_box(
                                    SharedString::from(format!(
                                        "chat-game-flag-{game_id}-{}-{ix}",
                                        team.id
                                    )),
                                    &country,
                                    true,
                                ))
                            })
                            .child(name_el)
                            .when_some(player.rating, |row, rating| {
                                row.child(
                                    div()
                                        .flex_none()
                                        .text_color(colors.muted)
                                        .child(rating.to_string()),
                                )
                            })
                    }))
            });

            div()
                .mt(colors.space(3))
                .grid()
                .grid_cols(columns as u16)
                .gap_x(colors.space(4))
                .gap_y(colors.space(3))
                .children(team_cards)
                .into_any_element()
        };

        div()
            .flex()
            .flex_col()
            .w_full()
            .child(header)
            .child(teams_el)
            .into_any_element()
    }

    pub(super) fn open_map_preview(&mut self, presence: GamePresence, cx: &mut Context<Self>) {
        self.close_hover_cards(cx);
        let display = self.maps.display_name(&presence.game.map).to_owned();
        let zoom = cx.new(|cx| map_zoom::ZoomState::new(display, cx));
        self.map_preview = Some((presence, zoom));
        self.map_preview_copied = false;
        cx.notify();
    }

    pub(super) fn close_map_preview(&mut self, cx: &mut Context<Self>) {
        if self.map_preview.take().is_some() {
            cx.notify();
        }
    }

    pub(super) fn render_map_preview_dialog(
        &mut self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let (presence, zoom) = self.map_preview.clone()?;
        let colors = tokens(cx).clone();
        let map_folder = presence.game.map.clone();
        let display_name = self.maps.display_name(&map_folder).to_owned();
        let record = self.maps.find(&map_folder).cloned();
        let copy = large_preview_copy(&self.core, &map_folder, record.as_ref(), cx);
        let picture = self
            .previews
            .image(&self.core, &self.maps, &map_folder, true, cx);

        let mut meta_parts = Vec::new();
        if let Some(record) = record.as_ref() {
            if record.width > 0 && record.height > 0 {
                let w_km = (record.width as f32 / 51.2).round() as i32;
                let h_km = (record.height as f32 / 51.2).round() as i32;
                meta_parts.push(format!("{w_km}×{h_km} km"));
            }
        }
        meta_parts.push(t_args(
            "chat.game.players",
            &[
                ("count", &playing_count(&presence.game).to_string()),
                ("max", &presence.game.max_players.to_string()),
            ],
        ));
        let meta = meta_parts.join(" · ");

        // The web's `MapPreviewDialog`: the map's name with its copy button,
        // the size and players under it, the square picture.
        let side = map_zoom::preview_side(window, false);
        let copy_text = display_name.clone();
        let copy_name =
            map_zoom::copy_name_button("chat-map-preview-copy", self.map_preview_copied, false, cx)
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(copy_text.clone()));
                    this.map_preview_copied = true;
                    cx.notify();
                }));

        let panel = div()
            .id("chat-map-preview-modal")
            .role(Role::Dialog)
            .aria_label(display_name.clone())
            .relative()
            .w(px(side + 50.))
            .max_w_full()
            .px(px(24.))
            .py(px(20.))
            .flex()
            .flex_col()
            .gap(colors.space(2))
            .bg(colors.surface)
            .border_1()
            .border_color(colors.border)
            .rounded(colors.radius("xl"))
            .shadow(colors.popover_shadow())
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(map_zoom::preview_header(
                display_name,
                Some(copy_name),
                Some(meta.into_any_element()),
                cx,
            ))
            .child(map_zoom::zoomable(&zoom, picture, copy, px(side), cx))
            .child(
                // `.modal-close`: top right, clear of the heading.
                div().absolute().top(px(12.)).right(px(12.)).child(
                    crate::controls::button("chat-map-preview-close")
                        .ghost()
                        .small()
                        .icon(icon("close").size(px(15.0)))
                        .accessibility_label(t("common.close"))
                        .on_click(cx.listener(|this, _, _, cx| this.close_map_preview(cx))),
                ),
            );

        Some(
            div()
                .id("chat-map-preview-backdrop")
                .absolute()
                .inset_0()
                .bg(colors.color("picture-backdrop").opacity(0.55))
                .flex()
                .items_center()
                .justify_center()
                .p(colors.space(4))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, _, cx| this.close_map_preview(cx)),
                )
                .child(panel)
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, HashMap};

    use faf_domain::state::{Game, PlayerLobbyRating, PlayerProfile};

    use super::{
        format_game_time, game_elapsed_seconds, game_presence_for_player, game_team_summaries,
        ordered_ratings, strip_adapter_tags, GamePresenceStatus,
    };

    fn game(id: i32, host: &str, teams: &[(&str, &[&str])]) -> Game {
        let mut map = BTreeMap::new();
        let mut count = 0i32;
        for (team_id, players) in teams {
            count += players.len() as i32;
            map.insert(
                (*team_id).to_owned(),
                players.iter().map(|s| (*s).to_owned()).collect(),
            );
        }
        Game {
            id,
            title: format!("Game {id}"),
            host: host.to_owned(),
            players: count,
            max_players: 8,
            map: "scmp_009".to_owned(),
            mod_name: "faf".to_owned(),
            average_rating: 1200,
            rating_type: "global".to_owned(),
            password_protected: false,
            visibility: "public".to_owned(),
            game_type: "custom".to_owned(),
            launched_at: None,
            hosted_at: None,
            rating_min: None,
            rating_max: None,
            enforce_rating_range: false,
            teams: map,
            sim_mods: BTreeMap::new(),
        }
    }

    fn profile(login: &str, rating: i32, country: &str) -> PlayerProfile {
        PlayerProfile {
            id: rating,
            login: login.to_owned(),
            global_rating: rating,
            ratings: vec![PlayerLobbyRating {
                leaderboard: "global".to_owned(),
                rating,
                mean: f64::from(rating) + 600.0,
                deviation: 200.0,
                games_played: 10,
            }],
            country: country.to_owned(),
            ..Default::default()
        }
    }

    #[test]
    fn prefers_live_game_and_matches_login_casing() {
        let open = game(1, "Host", &[("1", &["Player"])]);
        let live = game(2, "Other", &[("2", &["PLAYER"])]);
        let found = game_presence_for_player(&[open], &[live], "player", 1_700_000_300).unwrap();
        assert_eq!(found.game.id, 2);
        assert_eq!(found.status, GamePresenceStatus::Playing);
    }

    #[test]
    fn distinguishes_hosting_lobbying_playing_and_delayed() {
        let now = 1_700_000_300u32;
        let open = game(1, "Host", &[("1", &["Host", "Guest"])]);
        assert_eq!(
            game_presence_for_player(std::slice::from_ref(&open), &[], "host", now)
                .unwrap()
                .status,
            GamePresenceStatus::Hosting
        );
        assert_eq!(
            game_presence_for_player(&[open], &[], "guest", now)
                .unwrap()
                .status,
            GamePresenceStatus::Lobbying
        );

        let mut recent = game(10, "Host", &[("1", &["Player1"])]);
        recent.launched_at = Some(now - 120);
        let mut older = game(20, "Host", &[("1", &["Player2"])]);
        older.launched_at = Some(now - 350);
        assert_eq!(
            game_presence_for_player(&[], &[recent], "Player1", now)
                .unwrap()
                .status,
            GamePresenceStatus::PlayingDelayed
        );
        assert_eq!(
            game_presence_for_player(&[], &[older], "Player2", now)
                .unwrap()
                .status,
            GamePresenceStatus::Playing
        );
    }

    #[test]
    fn team_summaries_add_ratings_keep_observers_last_and_use_game_board() {
        let _guard = crate::i18n::lock_language();
        crate::i18n::set_language("en");

        let mut profiles = HashMap::new();
        profiles.insert("alpha".to_owned(), profile("Alpha", 1200, "us"));
        profiles.insert("bravo".to_owned(), profile("Bravo", 1400, "de"));
        let g = game(
            1,
            "Alpha",
            &[
                ("-1", &["Observer"]),
                ("3", &["Bravo"]),
                ("2", &["Alpha", "Unknown"]),
            ],
        );
        let teams = game_team_summaries(&g, &profiles);
        let labels: Vec<_> = teams.iter().map(|team| team.label.as_str()).collect();
        assert_eq!(labels, vec!["Team 1", "Team 2", "Observers"]);
        assert_eq!(teams[0].rating, Some(1200));
        assert_eq!(teams[0].players[1].rating, None);
        assert_eq!(teams[1].rating, Some(1400));
        assert_eq!(teams[2].rating, None);

        let ffa = game(1, "Alpha", &[("1", &["Alpha", "Bravo"])]);
        assert_eq!(
            game_team_summaries(&ffa, &HashMap::new())[0].label,
            "Free for all"
        );
        let mixed = game(2, "Alpha", &[("1", &["Alpha"]), ("2", &["Bravo"])]);
        let mixed_labels: Vec<_> = game_team_summaries(&mixed, &HashMap::new())
            .into_iter()
            .map(|team| team.label)
            .collect();
        assert_eq!(mixed_labels, vec!["Unassigned", "Team 1"]);

        let mut laddered = profile("Valkyra", 804, "gb");
        laddered.ratings.push(PlayerLobbyRating {
            leaderboard: "ladder_1v1".to_owned(),
            rating: 466,
            mean: 662.0,
            deviation: 65.0,
            games_played: 416,
        });
        let mut ladder_profiles = HashMap::new();
        ladder_profiles.insert("valkyra".to_owned(), laddered);
        let mut ladder_game = game(1, "Valkyra", &[("2", &["Valkyra"])]);
        ladder_game.rating_type = "ladder_1v1".to_owned();
        assert_eq!(
            game_team_summaries(&ladder_game, &ladder_profiles)[0].players[0].rating,
            Some(466)
        );
        let global_game = game(1, "Valkyra", &[("2", &["Valkyra"])]);
        assert_eq!(
            game_team_summaries(&global_game, &ladder_profiles)[0].players[0].rating,
            Some(804)
        );
    }

    #[test]
    fn elapsed_game_time_handles_launched_hosted_missing_and_clock_skew() {
        let _guard = crate::i18n::lock_language();
        crate::i18n::set_language("en");

        let now = 1_700_000_000i64;
        let mut live = game(1, "Host", &[("1", &["Player"])]);
        live.launched_at = Some((now - 4_320) as u32);
        let presence = game_presence_for_player(&[], &[live], "player", now as u32).unwrap();
        assert_eq!(game_elapsed_seconds(&presence, now), Some(4_320));
        assert_eq!(format_game_time(4_320), "1h 12m 00s");

        let mut hosted = game(1, "Host", &[("1", &["Host"])]);
        hosted.hosted_at = Some("2023-11-14T22:10:20Z".to_owned());
        let presence = game_presence_for_player(&[hosted], &[], "host", now as u32).unwrap();
        assert_eq!(game_elapsed_seconds(&presence, now), Some(180));
        assert_eq!(format_game_time(180), "3m 00s");

        assert_eq!(format_game_time(312), "5m 12s");
        assert_eq!(format_game_time(3_661), "1h 01m 01s");
        assert_eq!(format_game_time(0), "0m 00s");

        let plain = game(1, "Host", &[("1", &["Host"])]);
        let presence = game_presence_for_player(&[plain], &[], "host", now as u32).unwrap();
        assert_eq!(game_elapsed_seconds(&presence, now), None);

        let mut skewed = game(1, "Host", &[("1", &["Player"])]);
        skewed.launched_at = Some((now + 30) as u32);
        let presence = game_presence_for_player(&[], &[skewed], "player", now as u32).unwrap();
        assert_eq!(game_elapsed_seconds(&presence, now), Some(0));
    }

    #[test]
    fn ordered_ratings_sorts_familiar_queues_and_handles_legacy_fallback() {
        let mut p = PlayerProfile {
            id: 7,
            login: "Unknown".into(),
            global_rating: 1200,
            ratings: vec![
                PlayerLobbyRating {
                    leaderboard: "tmm_2v2".into(),
                    rating: 980,
                    mean: 1580.0,
                    deviation: 200.0,
                    games_played: 20,
                },
                PlayerLobbyRating {
                    leaderboard: "global".into(),
                    rating: 1200,
                    mean: 1800.0,
                    deviation: 200.0,
                    games_played: 374,
                },
                PlayerLobbyRating {
                    leaderboard: "ladder_1v1".into(),
                    rating: 1050,
                    mean: 1650.0,
                    deviation: 200.0,
                    games_played: 0,
                },
            ],
            ..Default::default()
        };
        let boards: Vec<_> = ordered_ratings(&p)
            .into_iter()
            .map(|r| r.leaderboard)
            .collect();
        assert_eq!(boards, vec!["global", "ladder_1v1", "tmm_2v2"]);

        p.ratings.clear();
        let fallback = ordered_ratings(&p);
        assert_eq!(fallback.len(), 1);
        assert_eq!(fallback[0].leaderboard, "global");
        assert_eq!(fallback[0].rating, 1200);

        p.global_rating = 0;
        assert!(ordered_ratings(&p).is_empty());
    }

    #[test]
    fn strips_adapter_tags_from_game_title() {
        assert_eq!(
            strip_adapter_tags("Seton's 4v4 [go-adapter]"),
            "Seton's 4v4"
        );
        assert_eq!(
            strip_adapter_tags("[EXP-JAVA-ADAPTER] Dual Gap"),
            "Dual Gap"
        );
    }
}
