//! Game notifications: the tracker that turns the lobby's game lists and
//! matchmaker queues into signals (a new game, a full lobby, friends starting
//! to play, your game ending, an opponent in a watched queue), and the
//! notifications those signals raise.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use faf_domain::state::{
    live_replay_delay_remaining, Game, LiveReplayTarget, MatchmakerQueue, NotificationAction,
    NotificationKind, NotificationPreferences, PlayerLobbyRating, ReplayLaunch, ReplayStatus,
};
use faf_domain::AppState;

use crate::runtime::EventSink;
use crate::services::notifications;
use crate::sync::LockExt;

#[derive(Debug, Clone)]
pub(super) enum GameNotificationSignal {
    NewGame(Game),
    GameFull(Game),
    FriendsPlaying { logins: Vec<String>, game: Game },
    FriendsJoinedGame { logins: Vec<String>, game: Game },
    OwnGameEnded(Game),
}

/// Turns full lobby snapshots into transitions. `None` means no baseline has
/// been received yet, so reconnect/initial snapshots never announce hundreds
/// of existing games as new.
#[derive(Default)]
pub(super) struct GameNotificationTracker {
    open: Option<HashMap<i32, Game>>,
    live: Option<HashMap<i32, Game>>,
    suppress_until: Option<Instant>,
    pub(super) queue_opponents: QueueOpponentTracker,
    /// When each game was last announced as full. Shared with the player's
    /// own game, which reports a full lobby too; see [`FullAnnouncements`].
    full_announced: FullAnnouncements,
    /// The player switched off `game_full_repeats`: a lobby announced as
    /// full a moment ago is not announced again. See [`GAME_FULL_QUIET`].
    quiet_full_repeats: bool,
}

/// How long a lobby stays quiet after it was announced as full, for somebody
/// who switched off `game_full_repeats` (#382). Long enough for people
/// moving between a slot and the observers, short enough that a player who
/// left and was replaced is a lobby announced again (#777).
const GAME_FULL_QUIET: Duration = Duration::from_secs(60);

/// When each game was last announced as full, and which lobby the player's
/// own game is reporting on.
///
/// Two places can tell that a lobby is full: the game list the server sends
/// ([`GameNotificationTracker`]) and the player's own game
/// ([`GameFullReport`]). For the lobby the player's game is in, the game is
/// the one to go by, since it counts closed slots and AIs, so the list stays
/// out of that lobby while the game reports on it and the one fill-up is not
/// announced twice. Kept by the lobby context rather than by one connection,
/// because the game's report arrives from a task that outlives it.
#[derive(Debug, Clone, Default)]
pub struct FullAnnouncements(Arc<Mutex<FullRecord>>);

#[derive(Debug, Default)]
struct FullRecord {
    announced_at: HashMap<i32, Instant>,
    /// The lobby a [`GameFullReport`] speaks for, while it lives.
    reported_by_game: Option<i32>,
}

impl FullAnnouncements {
    /// Whether a game that just filled up should be announced, and if so,
    /// record that it was. With `quiet_repeats`, a lobby announced less than
    /// [`GAME_FULL_QUIET`] ago is not.
    fn announce(&self, game_id: i32, now: Instant, quiet_repeats: bool) -> bool {
        let mut record = self.0.lock_or_recover();
        Self::announce_in(&mut record, game_id, now, quiet_repeats)
    }

    /// The same for the game list, which leaves the lobby the player's own
    /// game reports on to the game.
    fn announce_from_list(&self, game_id: i32, now: Instant, quiet_repeats: bool) -> bool {
        let mut record = self.0.lock_or_recover();
        if record.reported_by_game == Some(game_id) {
            return false;
        }
        Self::announce_in(&mut record, game_id, now, quiet_repeats)
    }

    fn announce_in(record: &mut FullRecord, game_id: i32, now: Instant, quiet: bool) -> bool {
        if quiet
            && record
                .announced_at
                .get(&game_id)
                .is_some_and(|at| now.duration_since(*at) < GAME_FULL_QUIET)
        {
            return false;
        }
        record.announced_at.insert(game_id, now);
        true
    }

    fn forget(&self, game_id: i32) {
        self.0.lock_or_recover().announced_at.remove(&game_id);
    }

    fn begin_report(&self, game_id: i32) {
        self.0.lock_or_recover().reported_by_game = Some(game_id);
    }

    fn end_report(&self, game_id: i32) {
        let mut record = self.0.lock_or_recover();
        if record.reported_by_game == Some(game_id) {
            record.reported_by_game = None;
        }
    }
}

/// The player's own game saying its lobby is full (#777).
///
/// The game list cannot always tell. The server's `max_players` is the map's
/// number of start positions (the lobby sends `GameOption Slots` with the
/// map's army count and nothing else), so a host who closes slots leaves a
/// lobby that is full for everybody in it and short of full in the list. The
/// list also counts only the people connected to the lobby, so a slot taken
/// by an AI is an empty one there. The game knows both: its lobby sends
/// `GameFull` over GPGNet when no open slot is left without a player
/// (`PossiblyAnnounceGameFull` in the game's `lobby.lua`), and it sends it to
/// every player in the lobby, not only the host.
///
/// Made by the launcher for a custom game only: a matchmaker game fills
/// itself and launches on its own, so there is nothing to come back for.
/// While it lives, the game list leaves this lobby to it.
pub struct GameFullReport {
    out: EventSink,
    announced: FullAnnouncements,
    game_id: i32,
    /// The launch order's title, for when the game is not in the list.
    title: String,
    game_attention: bool,
}

impl GameFullReport {
    pub(super) fn new(
        out: EventSink,
        announced: FullAnnouncements,
        game_id: i32,
        title: String,
        game_attention: bool,
    ) -> Self {
        announced.begin_report(game_id);
        Self {
            out,
            announced,
            game_id,
            title,
            game_attention,
        }
    }

    /// The game sent `GameFull`.
    pub fn game_full(&self) {
        let (preferences, listed_title) = self.out.with_state(|state| {
            (
                state.settings.notifications.clone(),
                state
                    .lobby
                    .games
                    .iter()
                    .find(|game| game.id == self.game_id)
                    .map(|game| game.title.clone()),
            )
        });
        if !self
            .announced
            .announce(self.game_id, Instant::now(), !preferences.game_full_repeats)
        {
            return;
        }
        if preferences.game_full {
            notify_game_full(
                &self.out,
                self.game_id,
                listed_title.as_deref().unwrap_or(&self.title),
                self.game_attention,
            );
        }
    }
}

impl Drop for GameFullReport {
    /// The game is gone, so the game list speaks for the lobby again.
    fn drop(&mut self) {
        self.announced.end_report(self.game_id);
    }
}

/// How long a queue keeps quiet after announcing an opponent.
///
/// Rating windows widen while a search waits and a search can be re-queued, so
/// the in-range count can drop to zero and come back within a minute for the
/// very same opponent. One announcement per queue in this window is enough to
/// bring somebody to the client; a toast on every flicker would be the spam
/// that makes people switch it off.
const QUEUE_OPPONENT_COOLDOWN: Duration = Duration::from_secs(5 * 60);

/// Notices a matchmaker queue going from nobody in the player's rating range
/// to somebody (#340).
///
/// Edge-triggered on the in-range count, which is the number the Play tab
/// prints on the queue card and computed the same way (see
/// `queueRatingRange.ts`). The first sight of a queue only records it: a queue
/// that already has somebody in range when the client connects is on screen
/// the moment the player opens the Play tab, and announcing it at login would
/// announce every watched queue at once.
#[derive(Default)]
pub(super) struct QueueOpponentTracker {
    in_range: HashMap<String, i32>,
    announced_at: HashMap<String, Instant>,
}

impl QueueOpponentTracker {
    /// The watched queues that just gained an opponent, with how many are in
    /// range now. Every queue's count is recorded whether or not it is
    /// watched, so switching a queue on does not announce the opponent who
    /// was already waiting in it.
    pub(super) fn observe(
        &mut self,
        queues: &[MatchmakerQueue],
        ratings: &[PlayerLobbyRating],
        searching: &[String],
        watched: &[String],
        now: Instant,
    ) -> Vec<(MatchmakerQueue, i32)> {
        let mut signals = Vec::new();
        for queue in queues {
            let own_search = searching
                .iter()
                .any(|name| name.eq_ignore_ascii_case(&queue.queue_name));
            let count = rating_for_queue(ratings, &queue.queue_name)
                .and_then(|rating| players_in_rating_range(queue, rating))
                // The server counts the player's own search among the others.
                .map(|in_range| (in_range - i32::from(own_search)).max(0))
                .unwrap_or(0);
            let Some(previous) = self.in_range.insert(queue.queue_name.clone(), count) else {
                continue;
            };
            if previous > 0 || count == 0 || own_search {
                continue;
            }
            if !watched
                .iter()
                .any(|name| name.eq_ignore_ascii_case(&queue.queue_name))
            {
                continue;
            }
            if self
                .announced_at
                .get(&queue.queue_name)
                .is_some_and(|at| now.duration_since(*at) < QUEUE_OPPONENT_COOLDOWN)
            {
                continue;
            }
            self.announced_at.insert(queue.queue_name.clone(), now);
            signals.push((queue.clone(), count));
        }
        signals
    }
}

/// The player's lobby rating for a queue. Queue names (`ladder1v1`,
/// `tmm4v4_full_share`) and leaderboard names (`ladder_1v1`) differ only in
/// punctuation, apart from old snapshots calling the full-share queue `tmm4v4`.
/// Twin of `ratingForQueue` in `matchmakerRatings.ts`.
fn rating_for_queue<'a>(
    ratings: &'a [PlayerLobbyRating],
    queue_name: &str,
) -> Option<&'a PlayerLobbyRating> {
    let key = |value: &str| {
        value
            .chars()
            .filter(char::is_ascii_alphanumeric)
            .collect::<String>()
            .to_ascii_lowercase()
    };
    let wanted = match key(queue_name).as_str() {
        "tmm4v4" => "tmm4v4fullshare".to_string(),
        other => other.to_string(),
    };
    ratings
        .iter()
        .find(|rating| key(&rating.leaderboard) == wanted)
}

/// How many queued searches would take the player, or `None` when that cannot
/// honestly be said. Twin of `playersInRatingRange` in `queueRatingRange.ts`,
/// which carries the reasoning: the windows are the server's, they are built
/// from the mean rather than the displayed rating, and a rating the server is
/// still unsure of has no answer.
fn players_in_rating_range(queue: &MatchmakerQueue, rating: &PlayerLobbyRating) -> Option<i32> {
    if rating.mean == 0.0 && rating.deviation == 0.0 {
        return None; // The lobby sent no rating for this board.
    }
    if rating.deviation > 200.0 {
        return None;
    }
    let windows = if rating.deviation < 100.0 {
        &queue.boundary_80s
    } else {
        &queue.boundary_75s
    };
    if windows.is_empty() {
        return None;
    }
    if queue.team_size == 1 {
        // The server's own 1v1 rule rather than the windows, which it never
        // widens and does not match on. See `matchReach` in the twin.
        let mean = matchmaking_mean(rating);
        let reach = match_reach(rating.deviation, SEARCH_EXPANSION_MAX);
        return Some(
            windows
                .iter()
                .filter(|window| {
                    let centre = f64::from(window.min + window.max) / 2.0;
                    (centre - mean).abs() <= reach
                })
                .count() as i32,
        );
    }
    let mean = rating.mean;
    Some(
        windows
            .iter()
            .filter(|window| f64::from(window.min) < mean && mean < f64::from(window.max))
            .count() as i32,
    )
}

/// `trueskill.setup(beta=240)` in the server's `config.py`.
const TRUESKILL_BETA: f64 = 240.0;
/// `LADDER_SEARCH_EXPANSION_MAX`: how far a match threshold drops, at most.
const SEARCH_EXPANSION_MAX: f64 = 0.25;

/// The mean the server matches a 1v1 search on: pulled towards 500 until the
/// account has played ten games (`NEWBIE_MIN_GAMES`, `NEWBIE_BASE_MEAN`).
fn matchmaking_mean(rating: &PlayerLobbyRating) -> f64 {
    let games = f64::from(rating.games_played.clamp(0, 10));
    if rating.games_played > 10 {
        return rating.mean;
    }
    ((10.0 - games) * 500.0 + games * rating.mean) / 10.0
}

/// How far apart in mean two players of this deviation can be and still be
/// matched in 1v1, with their thresholds dropped by `expansion`. Twin of
/// `matchReach` in `queueRatingRange.ts`, which carries the derivation.
fn match_reach(deviation: f64, expansion: f64) -> f64 {
    let c2 = 2.0 * TRUESKILL_BETA.powi(2) + 2.0 * deviation.powi(2);
    let self_quality = (2.0 * TRUESKILL_BETA.powi(2) / c2).sqrt();
    let ratio = 0.8 - expansion / self_quality;
    if ratio <= 0.0 {
        return f64::INFINITY;
    }
    (-2.0 * c2 * ratio.ln()).sqrt()
}

impl GameNotificationTracker {
    /// A tracker for one lobby connection, announcing full lobbies into the
    /// session's shared record.
    pub(super) fn new(full_announced: FullAnnouncements) -> Self {
        Self {
            full_announced,
            ..Self::default()
        }
    }

    /// Friends who are in a lobby they were not in at the last update.
    ///
    /// A friend hosting a lobby is also in it. When `hosts_announced`
    /// (new-game alerts are on) that lobby gets its own "hosted" notice, so
    /// the host is left out here rather than announced twice. Whether this is
    /// the lobby's first sight does not matter: the server usually lists a new
    /// lobby before its host has taken a seat, and the host turns up in the
    /// teams one update later, which is still hosting and not joining.
    pub(super) fn friends_joined(
        &self,
        games: &[Game],
        friends: &[String],
        hosts_announced: bool,
    ) -> Vec<GameNotificationSignal> {
        let Some(index) = self.open.as_ref() else {
            return Vec::new();
        };
        if self
            .suppress_until
            .is_some_and(|until| Instant::now() < until)
        {
            return Vec::new();
        }
        games
            .iter()
            .filter_map(|game| {
                let old = index.get(&game.id);
                let mut logins = Vec::new();
                for login in participants(game) {
                    let hosting = login.eq_ignore_ascii_case(&game.host);
                    if contains_name(friends, login)
                        && !contains_name(&logins, login)
                        && !(hosting && hosts_announced)
                        && old.is_none_or(|old| {
                            !participants(old).any(|prior| prior.eq_ignore_ascii_case(login))
                        })
                    {
                        logins.push(login.to_owned());
                    }
                }
                (!logins.is_empty()).then(|| GameNotificationSignal::FriendsJoinedGame {
                    logins,
                    game: game.clone(),
                })
            })
            .collect()
    }

    /// Whether a lobby that fills again is announced again; the player's
    /// `game_full_repeats`, read before each update is observed.
    pub(super) fn set_full_repeats(&mut self, repeats: bool) {
        self.quiet_full_repeats = !repeats;
    }

    pub(super) fn mark_authenticated(&mut self) {
        self.suppress_until = Some(Instant::now() + Duration::from_secs(5));
    }

    fn is_suppressed(&self) -> bool {
        self.suppress_until
            .is_some_and(|until| Instant::now() < until)
    }

    /// The delta twin of [`Self::observe_open`].
    ///
    /// The tracker keeps its own index precisely so that a change can be read
    /// without being handed the whole list again. Before the first snapshot
    /// there is nothing to compare against, so a delta only primes the index,
    /// which is what the snapshot path does on its own first call too.
    pub(super) fn observe_open_delta(
        &mut self,
        upserted: &[Game],
        removed: &[i32],
        player_name: Option<&str>,
    ) -> Vec<GameNotificationSignal> {
        let Some(index) = self.open.as_mut() else {
            return Vec::new();
        };
        let suppressed = self
            .suppress_until
            .is_some_and(|until| Instant::now() < until);

        let mut signals = Vec::new();
        for game in upserted {
            let previous = index.insert(game.id, game.clone());
            if suppressed {
                continue;
            }
            match previous {
                None => signals.push(GameNotificationSignal::NewGame(game.clone())),
                Some(old) => {
                    if let Some(player_name) = player_name {
                        if filled_up(&old, game, player_name)
                            && self.full_announced.announce_from_list(
                                game.id,
                                Instant::now(),
                                self.quiet_full_repeats,
                            )
                        {
                            signals.push(GameNotificationSignal::GameFull(game.clone()));
                        }
                    }
                }
            }
        }
        for id in removed {
            index.remove(id);
            self.full_announced.forget(*id);
        }
        signals
    }

    /// The delta twin of [`Self::observe_live`].
    ///
    /// A game leaving the live list is what "your game ended" means, so the
    /// removals are read before they are applied.
    pub(super) fn observe_live_delta(
        &mut self,
        upserted: &[Game],
        removed: &[i32],
        friends: &[String],
        player_name: Option<&str>,
    ) -> Vec<GameNotificationSignal> {
        let Some(index) = self.live.as_mut() else {
            return Vec::new();
        };
        let suppressed = self
            .suppress_until
            .is_some_and(|until| Instant::now() < until);

        let mut signals = Vec::new();
        for game in upserted {
            let previous = index.insert(game.id, game.clone());
            if suppressed || previous.is_some() {
                continue;
            }
            let mut game_friends = Vec::new();
            for login in participants(game) {
                if contains_name(friends, login) && !contains_name(&game_friends, login) {
                    game_friends.push(login.to_owned());
                }
            }
            if !game_friends.is_empty() {
                signals.push(GameNotificationSignal::FriendsPlaying {
                    logins: game_friends,
                    game: game.clone(),
                });
            }
        }
        for id in removed {
            let Some(gone) = index.remove(id) else {
                continue;
            };
            if suppressed {
                continue;
            }
            if let Some(player_name) = player_name {
                if game_has_player(&gone, player_name) {
                    signals.push(GameNotificationSignal::OwnGameEnded(gone));
                }
            }
        }
        signals
    }

    pub(super) fn observe_open(
        &mut self,
        games: &[Game],
        player_name: Option<&str>,
    ) -> Vec<GameNotificationSignal> {
        let next = indexed_games(games);
        let Some(previous) = self.open.replace(next.clone()) else {
            return Vec::new();
        };

        if self.is_suppressed() {
            return Vec::new();
        }

        let mut signals = Vec::new();
        for game in games {
            if !previous.contains_key(&game.id) {
                signals.push(GameNotificationSignal::NewGame(game.clone()));
            }
            if let (Some(player_name), Some(old)) = (player_name, previous.get(&game.id)) {
                if filled_up(old, game, player_name)
                    && self.full_announced.announce_from_list(
                        game.id,
                        Instant::now(),
                        self.quiet_full_repeats,
                    )
                {
                    signals.push(GameNotificationSignal::GameFull(game.clone()));
                }
            }
        }
        signals
    }

    pub(super) fn observe_live(
        &mut self,
        games: &[Game],
        friends: &[String],
        player_name: Option<&str>,
    ) -> Vec<GameNotificationSignal> {
        let next = indexed_games(games);
        let Some(previous) = self.live.replace(next.clone()) else {
            return Vec::new();
        };

        if self.is_suppressed() {
            return Vec::new();
        }

        let mut signals = Vec::new();
        for game in games.iter().filter(|game| !previous.contains_key(&game.id)) {
            let mut game_friends = Vec::new();
            for login in participants(game) {
                if contains_name(friends, login) && !contains_name(&game_friends, login) {
                    game_friends.push(login.to_owned());
                }
            }
            if !game_friends.is_empty() {
                signals.push(GameNotificationSignal::FriendsPlaying {
                    logins: game_friends,
                    game: game.clone(),
                });
            }
        }
        if let Some(player_name) = player_name {
            for game in previous
                .values()
                .filter(|game| !next.contains_key(&game.id) && game_has_player(game, player_name))
            {
                signals.push(GameNotificationSignal::OwnGameEnded(game.clone()));
            }
        }
        signals
    }
}

/// Who started playing, as the title: the names lead and the game is the
/// message. "Friend started playing" over "Alice started playing 1v1 Gap."
/// said it twice. Up to three names are listed; more name two and count the
/// rest.
fn friends_playing_title(logins: &[String]) -> String {
    match logins {
        [] => "A friend started playing".to_owned(),
        [single] => format!("{single} started playing"),
        [first, second] => format!("{first} and {second} started playing"),
        [first, second, third] => format!("{first}, {second}, and {third} started playing"),
        // Four or more, so at least two others: three are named in full above.
        [first, second, rest @ ..] => {
            format!(
                "{first}, {second}, and {} other friends started playing",
                rest.len()
            )
        }
    }
}

/// The catalog form of `friends_playing_title` (#458), with the game for the
/// message.
fn friends_playing_text(logins: &[String], game_title: &str) -> notifications::Text {
    let text = match logins {
        [] => notifications::Text::new("notifications.msg.friendsPlayingSomeone"),
        [single] => {
            notifications::Text::new("notifications.msg.friendPlaying").with("first", single)
        }
        [first, second] => notifications::Text::new("notifications.msg.friendsPlayingTwo")
            .with("first", first)
            .with("second", second),
        [first, second, third] => notifications::Text::new("notifications.msg.friendsPlayingThree")
            .with("first", first)
            .with("second", second)
            .with("third", third),
        [first, second, rest @ ..] => {
            notifications::Text::new("notifications.msg.friendsPlayingMany")
                .with("first", first)
                .with("second", second)
                .with("count", rest.len())
        }
    };
    text.with("game", game_title)
}

fn notify_game_full(out: &EventSink, game_id: i32, title: &str, game_attention: bool) {
    notifications::add_text(
        out,
        NotificationKind::GameFull,
        notifications::Text::new("notifications.msg.gameFull").with("title", title),
        "Game full",
        format!("{title} is full and ready to launch."),
        Some(if game_attention {
            NotificationAction::FocusGame
        } else {
            NotificationAction::OpenGame { game_id }
        }),
    );
}

pub(super) fn notify_game_signal(
    out: &EventSink,
    preferences: &NotificationPreferences,
    signal: GameNotificationSignal,
    game_attention: bool,
) {
    match signal {
        GameNotificationSignal::NewGame(game) => {
            let friend_host =
                out.with_state(|state| contains_name(&state.social.friends, &game.host));
            if preferences.new_custom_games
                && (!preferences.new_custom_games_friends_only || friend_host)
            {
                notifications::add_text(
                    out,
                    NotificationKind::NewCustomGame,
                    notifications::Text::new("notifications.msg.newCustomGame")
                        .with("host", &game.host)
                        .with("title", &game.title),
                    "New custom game",
                    format!("{} hosted {}.", game.host, game.title),
                    Some(NotificationAction::OpenGame { game_id: game.id }),
                );
            }
        }
        GameNotificationSignal::GameFull(game) if preferences.game_full => {
            notify_game_full(out, game.id, &game.title, game_attention)
        }
        GameNotificationSignal::FriendsPlaying { logins, game } => {
            if preferences.friend_playing {
                notifications::add_text(
                    out,
                    NotificationKind::FriendPlaying,
                    friends_playing_text(&logins, &game.title),
                    friends_playing_title(&logins),
                    game.title.clone(),
                    Some(NotificationAction::WatchLiveWhenReady {
                        target: live_target(&game),
                    }),
                );
            }
            if preferences.friend_replay_ready {
                schedule_friend_replay_ready(out, &game);
            }
        }
        GameNotificationSignal::FriendsJoinedGame { logins, game }
            if preferences.friend_joined_game =>
        {
            // Who joined is the news, so it leads; the game is the message.
            // "Friend joined a game" over "Alice joined 2v2" said it twice.
            let players = logins.join(", ");
            let key = if logins.len() == 1 {
                "notifications.msg.friendJoinedGame"
            } else {
                "notifications.msg.friendsJoinedGame"
            };
            notifications::add_text(
                out,
                NotificationKind::FriendJoinedGame,
                notifications::Text::new(key)
                    .with("players", &players)
                    .with("game", &game.title),
                format!("{players} joined a game"),
                game.title.clone(),
                Some(NotificationAction::OpenGame { game_id: game.id }),
            );
        }
        GameNotificationSignal::OwnGameEnded(game) if preferences.review_reminder => {
            notifications::add_text(
                out,
                NotificationKind::ReviewReminder,
                notifications::Text::new("notifications.msg.reviewReminder")
                    .with("title", &game.title),
                "How was your game?",
                format!("Review your game in {}.", game.title),
                Some(NotificationAction::OpenReview {
                    target: faf_domain::state::ReviewTarget {
                        kind: faf_domain::state::ReviewKind::Game,
                        id: game.id,
                        name: game.title.clone(),
                    },
                }),
            );
        }
        _ => {}
    }
}

fn live_target(game: &Game) -> LiveReplayTarget {
    LiveReplayTarget {
        uid: game.id,
        mod_name: game.mod_name.clone(),
        map: game.map.clone(),
    }
}

/// Announce a friend's game once its live replay can be watched.
///
/// The replay server holds a live game back for five minutes, so "started
/// playing" is too early to watch it, and the Watch it offers can only wait.
/// This waits for the player instead and says when the stream is there, with a
/// Watch that starts it at once. Whether to say so is decided when the wait
/// ends, from the state as it is then: see [`friend_replay_ready`].
fn schedule_friend_replay_ready(out: &EventSink, game: &Game) {
    let Some(launched_at) = game.launched_at else {
        return;
    };
    let waiting = live_replay_delay_remaining(Some(launched_at), crate::services::now_seconds());
    // Already watchable: the started-playing alert's Watch starts it straight
    // away, and a second alert at the same moment would only repeat it.
    if waiting == 0 {
        return;
    }
    let out = out.clone();
    let game_id = game.id;
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_secs(u64::from(waiting))).await;
        let Some(ready) = out.with_state(|state| friend_replay_ready(state, game_id)) else {
            return;
        };
        let players = ready.logins.join(", ");
        notifications::add_text(
            &out,
            NotificationKind::ReplayAvailable,
            notifications::Text::new("notifications.msg.friendReplayReady")
                .with("players", &players)
                .with("game", &ready.title),
            format!("Watch {players} live"),
            ready.title,
            Some(NotificationAction::WatchLive {
                target: ready.target,
            }),
        );
    });
}

#[derive(Debug, PartialEq)]
struct FriendReplayReady {
    logins: Vec<String>,
    title: String,
    target: LiveReplayTarget,
}

/// What to announce when the wait for `game_id` ends, if anything.
///
/// Nothing when the switch was turned off in the meantime, the game has ended
/// (or the lobby went away with it), no friend is left in it, it is the
/// player's own game, or the player already has it: asked to be told or to
/// have it started when ready, which announces itself, or is opening or
/// watching it.
fn friend_replay_ready(state: &AppState, game_id: i32) -> Option<FriendReplayReady> {
    if !state.settings.notifications.friend_replay_ready {
        return None;
    }
    let game = state
        .lobby
        .live_games
        .iter()
        .find(|game| game.id == game_id)?;
    if state
        .auth
        .player
        .as_ref()
        .is_some_and(|player| game_has_player(game, &player.name))
    {
        return None;
    }
    let replays = &state.replays;
    let has_it = replays
        .live_tracking
        .as_ref()
        .is_some_and(|tracking| tracking.target.uid == game_id)
        || match &replays.status {
            ReplayStatus::Connecting {
                launch: ReplayLaunch::Live { target },
            } => target.uid == game_id,
            ReplayStatus::Playing { uid } => *uid == Some(game_id),
            _ => false,
        }
        || notifications::announces_watch(state, game_id);
    if has_it {
        return None;
    }
    let mut logins = Vec::new();
    for login in participants(game) {
        if contains_name(&state.social.friends, login) && !contains_name(&logins, login) {
            logins.push(login.to_owned());
        }
    }
    if logins.is_empty() {
        return None;
    }
    Some(FriendReplayReady {
        logins,
        title: game.title.clone(),
        target: live_target(game),
    })
}

fn indexed_games(games: &[Game]) -> HashMap<i32, Game> {
    games.iter().map(|game| (game.id, game.clone())).collect()
}

fn contains_name(names: &[String], candidate: &str) -> bool {
    names
        .iter()
        .any(|name| name.eq_ignore_ascii_case(candidate))
}

fn participants(game: &Game) -> impl Iterator<Item = &str> {
    game.teams.values().flatten().map(String::as_str)
}

/// Did this update fill the last slot of a lobby the player is sitting in?
///
/// Hosting is not the question it was. The request was for the warning "even
/// when we're not the host", and it is the same fact for everybody in the
/// lobby: the game is about to launch, and anybody still on another screen
/// wants to know. Whoever is not in the lobby is not told, which is what keeps
/// this from being a notification about every full game on the server.
fn filled_up(old: &Game, game: &Game, player_name: &str) -> bool {
    seated_players(old) < old.max_players
        && seated_players(game) >= game.max_players
        && (game_has_player(game, player_name) || game_has_player(old, player_name))
}

/// How many of a lobby's seats are taken: the players in a team, observers
/// left out.
///
/// The server's `num_players` counts everybody connected to the lobby, and an
/// observer is connected without taking a slot. An eight-player map holding
/// six players and one observer is therefore at seven, and the next player to
/// join put it at eight: "game full", with a seat still open (#336). The teams
/// say who sits where, with observers under `-1` or `null`, so they are what
/// is counted. A game that reports no teams at all falls back to the server's
/// number rather than to zero.
fn seated_players(game: &Game) -> i32 {
    if game.teams.is_empty() {
        return game.players;
    }
    game.teams
        .iter()
        .filter(|(team, _)| team.as_str() != "-1" && team.as_str() != "null")
        .map(|(_, players)| players.len() as i32)
        .sum()
}

fn game_has_player(game: &Game, player_name: &str) -> bool {
    game.host.eq_ignore_ascii_case(player_name)
        || participants(game).any(|name| name.eq_ignore_ascii_case(player_name))
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;

    fn game(id: i32, host: &str, players: &[&str], current: i32, max: i32) -> Game {
        Game {
            id,
            title: format!("Game {id}"),
            host: host.into(),
            players: current,
            max_players: max,
            map: "scmp_001".into(),
            mod_name: "faf".into(),
            average_rating: 1_000,
            rating_type: "global".into(),
            password_protected: false,
            visibility: "public".into(),
            game_type: "custom".into(),
            launched_at: None,
            hosted_at: None,
            rating_min: None,
            rating_max: None,
            enforce_rating_range: false,
            teams: BTreeMap::from([(
                "1".into(),
                players.iter().map(|name| (*name).to_owned()).collect(),
            )]),
            sim_mods: BTreeMap::new(),
        }
    }

    #[test]
    fn friend_joins_use_the_baseline_and_do_not_repeat_existing_players() {
        let mut tracker = GameNotificationTracker::default();
        let old = game(1, "Host", &["Host"], 1, 4);
        let friends = vec!["Friend".into()];
        let joined = game(1, "Host", &["Host", "Friend"], 2, 4);
        assert!(tracker
            .friends_joined(std::slice::from_ref(&joined), &friends, false)
            .is_empty());
        tracker.observe_open(&[old], None);
        let signals = tracker.friends_joined(std::slice::from_ref(&joined), &friends, false);
        assert!(
            matches!(&signals[..], [GameNotificationSignal::FriendsJoinedGame { logins, game }] if logins == &friends && game.id == 1)
        );
        tracker.observe_open(std::slice::from_ref(&joined), None);
        assert!(tracker
            .friends_joined(std::slice::from_ref(&joined), &friends, false)
            .is_empty());
        tracker.mark_authenticated();
        assert!(tracker
            .friends_joined(&[game(2, "Friend", &["Friend"], 1, 4)], &friends, false)
            .is_empty());
    }

    #[test]
    fn a_friend_hosting_a_new_lobby_is_announced_once() {
        let mut tracker = GameNotificationTracker::default();
        tracker.observe_open(&[], None);
        let friends = vec!["Friend".into()];
        let hosted = game(2, "Friend", &["Friend"], 1, 4);
        // New-game alerts on: their "hosted" notice covers the friend.
        assert!(tracker
            .friends_joined(std::slice::from_ref(&hosted), &friends, true)
            .is_empty());
        // Off: the friend-joined notice is the only one there is.
        assert_eq!(
            tracker
                .friends_joined(std::slice::from_ref(&hosted), &friends, false)
                .len(),
            1
        );
    }

    #[test]
    fn a_friend_taking_a_seat_in_their_new_lobby_is_announced_once() {
        // The server lists a new lobby before its host has picked a team, so
        // the host turns up in the teams one update later.
        let friends = vec!["Friend".into()];
        let unseated = game(2, "Friend", &[], 1, 4);
        let seated = game(2, "Friend", &["Friend"], 1, 4);
        for hosts_announced in [true, false] {
            let mut tracker = GameNotificationTracker::default();
            tracker.observe_open(&[], None);
            assert!(tracker
                .friends_joined(std::slice::from_ref(&unseated), &friends, hosts_announced)
                .is_empty());
            assert!(matches!(
                &tracker.observe_open_delta(std::slice::from_ref(&unseated), &[], None)[..],
                [GameNotificationSignal::NewGame(game)] if game.id == 2
            ));
            // New-game alerts on: the "hosted" notice above was the one. Off:
            // the friend-joined notice is.
            assert_eq!(
                tracker
                    .friends_joined(std::slice::from_ref(&seated), &friends, hosts_announced)
                    .len(),
                usize::from(!hosts_announced)
            );
        }
    }

    #[test]
    fn a_friend_joining_a_friends_lobby_is_still_announced() {
        let mut tracker = GameNotificationTracker::default();
        let friends = vec!["Friend".into(), "Other".into()];
        tracker.observe_open(&[game(2, "Friend", &["Friend"], 1, 4)], None);
        let signals = tracker.friends_joined(
            &[game(2, "Friend", &["Friend", "Other"], 2, 4)],
            &friends,
            true,
        );
        assert!(
            matches!(&signals[..], [GameNotificationSignal::FriendsJoinedGame { logins, .. }] if logins.as_slice() == ["Other"])
        );
    }

    #[test]
    fn initial_game_snapshots_never_emit_notifications() {
        let mut tracker = GameNotificationTracker::default();
        assert!(tracker
            .observe_open(&[game(1, "Host", &["Host"], 1, 4)], Some("Me"))
            .is_empty());
        assert!(tracker
            .observe_live(
                &[game(2, "Friend", &["Friend"], 2, 2)],
                &["Friend".into()],
                Some("Me"),
            )
            .is_empty());
    }

    #[test]
    fn open_game_transitions_detect_new_games_and_own_full_lobby() {
        let mut tracker = GameNotificationTracker::default();
        let mine = game(1, "Me", &["Me"], 1, 2);
        tracker.observe_open(std::slice::from_ref(&mine), Some("me"));

        let signals = tracker.observe_open(
            &[
                game(1, "ME", &["Me", "Other"], 2, 2),
                game(2, "Host", &["Host"], 1, 4),
            ],
            Some("me"),
        );
        assert_eq!(signals.len(), 2);
        assert!(signals.iter().any(
            |signal| matches!(signal, GameNotificationSignal::GameFull(game) if game.id == 1)
        ));
        assert!(signals
            .iter()
            .any(|signal| matches!(signal, GameNotificationSignal::NewGame(game) if game.id == 2)));
    }

    #[test]
    fn a_lobby_filling_up_is_reported_to_everybody_in_it() {
        let mut tracker = GameNotificationTracker::default();
        // Somebody else's lobby, with us in it, and one somebody else's with
        // us nowhere near it.
        tracker.observe_open(
            &[
                game(1, "Host", &["Host", "Me"], 2, 3),
                game(2, "Host", &["Host"], 1, 2),
            ],
            Some("me"),
        );

        let signals = tracker.observe_open(
            &[
                game(1, "Host", &["Host", "Me", "Third"], 3, 3),
                game(2, "Host", &["Host", "Other"], 2, 2),
            ],
            Some("me"),
        );
        assert_eq!(
            signals
                .iter()
                .filter(|signal| matches!(signal, GameNotificationSignal::GameFull(_)))
                .count(),
            1
        );
        assert!(signals.iter().any(
            |signal| matches!(signal, GameNotificationSignal::GameFull(game) if game.id == 1)
        ));
    }

    fn fills_again(tracker: &mut GameNotificationTracker) -> usize {
        tracker.observe_open(&[game(1, "Me", &["Me"], 1, 2)], Some("me"));
        tracker
            .observe_open(&[game(1, "Me", &["Me", "Other"], 2, 2)], Some("me"))
            .iter()
            .filter(|signal| matches!(signal, GameNotificationSignal::GameFull(_)))
            .count()
    }

    /// A player who left and was replaced is a lobby about to launch again,
    /// and by default every fill-up is announced (#777).
    #[test]
    fn a_lobby_that_fills_again_is_announced_again_by_default() {
        let mut tracker = GameNotificationTracker::default();
        tracker.observe_open(&[], Some("me"));
        assert_eq!(fills_again(&mut tracker), 1);
        assert_eq!(fills_again(&mut tracker), 1);
    }

    /// The report in #382: people going to the observers and back made the
    /// lobby full again, and every time was a toast and a sound. With
    /// `game_full_repeats` off, that lobby keeps quiet for a while.
    #[test]
    fn a_lobby_that_fills_again_is_quiet_with_repeats_off() {
        let mut tracker = GameNotificationTracker::default();
        tracker.set_full_repeats(false);
        tracker.observe_open(&[], Some("me"));
        assert_eq!(fills_again(&mut tracker), 1);
        assert_eq!(fills_again(&mut tracker), 0);
    }

    #[test]
    fn the_quiet_period_ends() {
        let announced = FullAnnouncements::default();
        let then = Instant::now();
        assert!(announced.announce(1, then, true));
        assert!(!announced.announce(1, then + GAME_FULL_QUIET / 2, true));
        assert!(announced.announce(1, then + GAME_FULL_QUIET, true));
        // Repeats on: nothing is held back.
        assert!(announced.announce(1, then + GAME_FULL_QUIET, false));
    }

    /// The player's own game reports on its lobby (#777), so the game list
    /// stays out of that one and the same fill-up is not announced twice. It
    /// still speaks for every other lobby, and for this one once the game is
    /// gone.
    #[test]
    fn the_game_list_leaves_the_lobby_the_game_reports_on() {
        let announced = FullAnnouncements::default();
        let mut tracker = GameNotificationTracker::new(announced.clone());
        tracker.observe_open(&[], Some("me"));
        announced.begin_report(1);
        assert_eq!(fills_again(&mut tracker), 0);
        assert!(announced.announce(1, Instant::now(), false));

        tracker.observe_open(&[game(2, "Me", &["Me"], 1, 2)], Some("me"));
        let signals = tracker.observe_open(&[game(2, "Me", &["Me", "Other"], 2, 2)], Some("me"));
        assert!(signals.iter().any(
            |signal| matches!(signal, GameNotificationSignal::GameFull(game) if game.id == 2)
        ));

        announced.end_report(1);
        assert_eq!(fills_again(&mut tracker), 1);
    }

    /// A lobby gone from the list is forgotten, now that the record lives as
    /// long as the session rather than one connection.
    #[test]
    fn a_game_leaving_the_list_forgets_its_announcement() {
        let announced = FullAnnouncements::default();
        let mut tracker = GameNotificationTracker::new(announced.clone());
        tracker.observe_open(&[], None);
        assert!(announced.announce(1, Instant::now(), true));
        tracker.observe_open_delta(&[], &[1], None);
        assert!(announced.announce(1, Instant::now(), true));
    }

    #[test]
    fn an_observer_does_not_take_a_seat_in_a_full_lobby() {
        let mut tracker = GameNotificationTracker::default();
        let with_observer = |id, seated: &[&str], connected| {
            let mut lobby = game(id, "Me", seated, connected, 8);
            lobby.teams.insert("-1".into(), vec!["Watcher".into()]);
            lobby
        };
        // Six players and an observer on an eight-player map: the server says
        // seven.
        tracker.observe_open(
            &[with_observer(1, &["Me", "A", "B", "C", "D", "E"], 7)],
            Some("me"),
        );

        // A seventh player joins. The server says eight, and a seat is open.
        let signals = tracker.observe_open(
            &[with_observer(1, &["Me", "A", "B", "C", "D", "E", "F"], 8)],
            Some("me"),
        );
        assert!(!signals
            .iter()
            .any(|signal| matches!(signal, GameNotificationSignal::GameFull(_))));

        // The eighth does fill it.
        let signals = tracker.observe_open(
            &[with_observer(
                1,
                &["Me", "A", "B", "C", "D", "E", "F", "G"],
                9,
            )],
            Some("me"),
        );
        assert!(signals.iter().any(
            |signal| matches!(signal, GameNotificationSignal::GameFull(game) if game.id == 1)
        ));
    }

    fn queue(name: &str, windows: &[(i32, i32)]) -> MatchmakerQueue {
        MatchmakerQueue {
            queue_name: name.into(),
            team_size: 1,
            num_players: windows.len() as i32,
            queue_pop_time_seconds: 30,
            queue_pops_at: String::new(),
            boundary_80s: windows
                .iter()
                .map(|&(min, max)| faf_domain::state::RatingRange { min, max })
                .collect(),
            boundary_75s: Vec::new(),
        }
    }

    fn rating(leaderboard: &str, mean: i32) -> PlayerLobbyRating {
        PlayerLobbyRating {
            leaderboard: leaderboard.into(),
            rating: mean - 150,
            mean: f64::from(mean),
            deviation: 50.0,
            games_played: 100,
        }
    }

    #[test]
    fn a_watched_queue_announces_an_opponent_once() {
        let mut tracker = QueueOpponentTracker::default();
        let ratings = [rating("ladder_1v1", 1500)];
        let watched = vec!["ladder1v1".to_string()];
        let start = Instant::now();

        // First sight only records the queue.
        assert!(tracker
            .observe(&[queue("ladder1v1", &[])], &ratings, &[], &watched, start)
            .is_empty());
        // Somebody whose window takes 1500 joins.
        let signals = tracker.observe(
            &[queue("ladder1v1", &[(1300, 1700)])],
            &ratings,
            &[],
            &watched,
            start,
        );
        assert_eq!(signals.len(), 1);
        assert_eq!(signals[0].1, 1);
        // They leave and come back within the cooldown: quiet.
        tracker.observe(&[queue("ladder1v1", &[])], &ratings, &[], &watched, start);
        assert!(tracker
            .observe(
                &[queue("ladder1v1", &[(1300, 1700)])],
                &ratings,
                &[],
                &watched,
                start + Duration::from_secs(60),
            )
            .is_empty());
    }

    #[test]
    fn a_queue_stays_quiet_when_unwatched_out_of_range_or_searched() {
        let mut tracker = QueueOpponentTracker::default();
        let ratings = [rating("tmm_2v2", 1500), rating("ladder_1v1", 1500)];
        let now = Instant::now();
        let empty = [queue("ladder1v1", &[]), queue("tmm2v2", &[])];
        tracker.observe(&empty, &ratings, &[], &["ladder1v1".into()], now);

        // tmm2v2 is not watched; ladder1v1's newcomer is far out of range.
        let signals = tracker.observe(
            &[
                queue("ladder1v1", &[(2200, 2600)]),
                queue("tmm2v2", &[(1300, 1700)]),
            ],
            &ratings,
            &[],
            &["ladder1v1".into()],
            now,
        );
        assert!(signals.is_empty());

        // Searching the queue yourself: your own window is not an opponent,
        // and the search will find the real one by itself.
        let mut tracker = QueueOpponentTracker::default();
        tracker.observe(
            &[queue("ladder1v1", &[])],
            &ratings,
            &[],
            &["ladder1v1".into()],
            now,
        );
        let signals = tracker.observe(
            &[queue("ladder1v1", &[(1300, 1700), (1400, 1600)])],
            &ratings,
            &["ladder1v1".into()],
            &["ladder1v1".into()],
            now,
        );
        assert!(signals.is_empty());
    }

    #[test]
    fn live_transitions_detect_friend_start_and_own_game_end() {
        let mut tracker = GameNotificationTracker::default();
        tracker.observe_live(
            &[game(1, "Me", &["Me", "Other"], 2, 2)],
            &["Friend".into()],
            Some("Me"),
        );

        let signals = tracker.observe_live(
            &[game(2, "Host", &["FRIEND", "Host"], 2, 2)],
            &["Friend".into()],
            Some("me"),
        );
        assert_eq!(signals.len(), 2);
        assert!(signals.iter().any(|signal| matches!(
            signal,
            GameNotificationSignal::FriendsPlaying { logins, game }
                if logins == &["FRIEND"] && game.id == 2
        )));
        assert!(signals.iter().any(|signal| matches!(
            signal,
            GameNotificationSignal::OwnGameEnded(game) if game.id == 1
        )));
    }

    #[test]
    fn multiple_friends_in_same_game_produce_single_notification_signal() {
        let mut tracker = GameNotificationTracker::default();
        tracker.observe_live(
            &[],
            &["Friend1".into(), "Friend2".into(), "Friend3".into()],
            None,
        );

        let signals = tracker.observe_live(
            &[game(
                10,
                "Host",
                &["Friend1", "Friend2", "Friend3", "Other"],
                4,
                4,
            )],
            &["Friend1".into(), "Friend2".into(), "Friend3".into()],
            None,
        );
        assert_eq!(signals.len(), 1);
        let GameNotificationSignal::FriendsPlaying { logins, game } = &signals[0] else {
            panic!("expected FriendsPlaying signal");
        };
        assert_eq!(game.id, 10);
        assert_eq!(logins, &["Friend1", "Friend2", "Friend3"]);
    }

    /// A live game of friends "Alice" and "Bob" with a stranger, watched by "Me".
    fn replay_state() -> AppState {
        let mut state = AppState::default();
        state.social.friends = vec!["Alice".into(), "Bob".into()];
        state.auth.player = Some(faf_domain::state::Player {
            id: 1,
            name: "Me".into(),
            roles: Vec::new(),
        });
        state.lobby.live_games = vec![game(7, "Alice", &["Alice", "Stranger", "BOB"], 3, 4)];
        state
    }

    #[test]
    fn a_friends_replay_is_announced_with_the_friends_still_in_it() {
        let ready = friend_replay_ready(&replay_state(), 7).expect("announced");
        assert_eq!(ready.logins, ["Alice", "BOB"]);
        assert_eq!(ready.title, "Game 7");
        assert_eq!(ready.target.uid, 7);
    }

    #[test]
    fn a_friends_replay_is_not_announced_once_it_no_longer_applies() {
        let quiet = |change: &dyn Fn(&mut AppState)| {
            let mut state = replay_state();
            change(&mut state);
            friend_replay_ready(&state, 7).is_none()
        };
        assert!(quiet(
            &|s| s.settings.notifications.friend_replay_ready = false
        ));
        assert!(quiet(&|s| s.lobby.live_games.clear()), "the game ended");
        assert!(quiet(&|s| s.social.friends.clear()), "no friend left in it");
        assert!(
            quiet(&|s| s.lobby.live_games[0]
                .teams
                .get_mut("1")
                .unwrap()
                .push("me".into())),
            "the player's own game"
        );
        assert!(
            quiet(&|s| {
                s.replays.live_tracking = Some(faf_domain::state::LiveReplayTracking {
                    target: live_target(&s.lobby.live_games[0]),
                    title: "Game 7".into(),
                    action: faf_domain::state::LiveReplayTrackingAction::Notify,
                    ready_at: 0,
                })
            }),
            "already asked to be told"
        );
        assert!(
            quiet(&|s| s.replays.status = ReplayStatus::Playing { uid: Some(7) }),
            "already watching it"
        );
        assert!(
            quiet(&|s| {
                s.replays.status = ReplayStatus::Connecting {
                    launch: ReplayLaunch::Live {
                        target: live_target(&s.lobby.live_games[0]),
                    },
                }
            }),
            "already opening it"
        );
        assert!(
            quiet(&|s| {
                s.notifications
                    .items
                    .push(faf_domain::state::ClientNotification {
                        id: "ready".into(),
                        kind: NotificationKind::ReplayAvailable,
                        title: "Live replay ready".into(),
                        body: String::new(),
                        created_at: String::new(),
                        read: true,
                        action: Some(NotificationAction::WatchLive {
                            target: live_target(&s.lobby.live_games[0]),
                        }),
                        text: None,
                    })
            }),
            "a notification already offers to watch it"
        );
        // Another game being watched does not count.
        assert!(!quiet(
            &|s| s.replays.status = ReplayStatus::Playing { uid: Some(8) }
        ));
    }

    #[test]
    fn friends_playing_titles_name_who_started() {
        assert_eq!(friends_playing_title(&[]), "A friend started playing");
        assert_eq!(
            friends_playing_title(&["Alice".into()]),
            "Alice started playing"
        );
        assert_eq!(
            friends_playing_title(&["Alice".into(), "Bob".into()]),
            "Alice and Bob started playing"
        );
        assert_eq!(
            friends_playing_title(&["Alice".into(), "Bob".into(), "Charlie".into()]),
            "Alice, Bob, and Charlie started playing"
        );
        assert_eq!(
            friends_playing_title(&[
                "Doni-".into(),
                "Terarii".into(),
                "VindexNoob".into(),
                "KnownSniper".into(),
            ]),
            "Doni-, Terarii, and 2 other friends started playing"
        );
        assert_eq!(
            friends_playing_title(&[
                "Doni-".into(),
                "Terarii".into(),
                "VindexNoob".into(),
                "KnownSniper".into(),
                "Resistance".into(),
            ]),
            "Doni-, Terarii, and 3 other friends started playing"
        );
    }

    #[test]
    fn suppression_window_silences_initial_connection_burst() {
        let mut tracker = GameNotificationTracker::default();
        tracker.mark_authenticated();

        // First packet
        assert!(tracker
            .observe_live(
                &[game(1, "Host1", &["Friend1"], 1, 2)],
                &["Friend1".into()],
                None
            )
            .is_empty());

        // Subsequent packets within the suppression window still establish baseline without firing
        assert!(tracker
            .observe_live(
                &[
                    game(1, "Host1", &["Friend1"], 1, 2),
                    game(2, "Host2", &["Friend2"], 1, 2),
                ],
                &["Friend1".into(), "Friend2".into()],
                None,
            )
            .is_empty());
    }
}
