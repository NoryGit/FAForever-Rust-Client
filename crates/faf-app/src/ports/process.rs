//! Game process port: launching `ForgedAlliance.exe`.
//!
//! The launcher hands over the GPGNet port the game must connect to (the
//! adapter's port), the lobby init mode, and the server-provided launch args; the
//! impl resolves the executable and builds the full command line. The real impl
//! spawns the game; the fake is inert.

use async_trait::async_trait;
use faf_domain::state::{CompanionOutcome, CompanionProgram, CompanionRun};
use std::path::{Path, PathBuf};
use tokio::sync::mpsc;

/// Parameters for one game launch.
#[derive(Debug, Clone)]
pub struct GameLaunchParams {
    pub game_id: i32,
    /// GPGNet port the game connects to (the adapter's `--gpgnet-port`).
    pub game_port: u16,
    /// Lobby init mode: 0 = normal (custom), 1 = auto (matchmaker).
    pub init_mode: i32,
    /// Featured mod, selecting the `init_<mod>.lua` bootstrap (e.g. `faf`).
    pub featured_mod: String,
    pub player_id: i32,
    pub player_login: String,
    /// Server-provided `game_launch` args (e.g. `/numgames N`). Client-derived
    /// rating args are a later phase (see the plan's known gap).
    pub args: Vec<String>,
    /// What the recorded replay's header should say about this game.
    pub replay: ReplayMetadata,
}

/// The game description written into a locally recorded replay's header.
///
/// A `.fafreplay` is a JSON header line plus a compressed replay body; the
/// header is the *only* place the map, title, players and date come from, since
/// the body is a raw engine command stream that names none of them. Without it a
/// recorded game lists as an untitled legacy file, which is what happened while
/// this client wrote bare `.scfareplay` streams.
///
/// The fields mirror the Python client's `fa.instance._info`, which is what both
/// reference clients write and read.
#[derive(Debug, Clone, Default)]
pub struct ReplayMetadata {
    pub uid: i32,
    /// The local player: names the file and identifies whose view was recorded.
    pub recorder: String,
    pub featured_mod: String,
    pub title: String,
    pub map_name: String,
    pub game_type: String,
    pub host: String,
    /// Unix seconds. Falls back to the recording's start when the lobby never
    /// reported a launch time (the matchmaker path, where the game is not in the
    /// public listing yet).
    pub launched_at: Option<u32>,
    pub num_players: i32,
    /// Team number to player names, straight from the lobby's game listing.
    /// Observer teams keep the server's `-1`/`null` keys.
    pub teams: std::collections::BTreeMap<String, Vec<String>>,
    /// SIM mod UID to display name.
    pub sim_mods: std::collections::BTreeMap<String, String>,
    /// Optional Git commit SHA if recorded from a develop or beta branch.
    pub git_sha: Option<String>,
    pub git_short_sha: Option<String>,
    /// Composite hash of mod files.
    pub signature: Option<String>,
    /// Human-readable version name, e.g. "FAF Develop (abcdef1)".
    pub version_name: Option<String>,
}

/// Which of the configured executables actually exist on disk right now.
///
/// Two independent installs by design (see `faf-domain`'s settings module): a
/// user can have replay playback working while live games aren't configured, or
/// the reverse.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct InstallPresence {
    pub game: bool,
    pub replay: bool,
    /// The live executable is not on disk, but the path names an install this
    /// client may write to, so the updater will download it there before the
    /// first game. A fresh machine is in exactly this state, and it is not the
    /// same thing as a missing install: nothing is wrong and nothing has to be
    /// found.
    pub game_pending: bool,
    /// The same for replay playback.
    pub replay_pending: bool,
}

/// Existing FAF-managed executables discovered from another installed client.
///
/// These are deliberately executable paths, not the original Steam/retail
/// installation directory stored by the reference clients. The latter is only
/// source material for their patchers and must never become our update target.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct DiscoveredInstallPaths {
    pub game: Option<String>,
    pub replay: Option<String>,
}

#[async_trait]
pub trait ProcessPort: Send + Sync {
    /// Whether this port is backed by a configured live-game launcher. The
    /// lobby service uses the capability instead of reading environment
    /// configuration directly, keeping deployment choices behind the port.
    fn supports_live_launch(&self) -> bool;

    /// Whether a replay window this port started is still open.
    ///
    /// Asked by the replay adapter, which hands a modded replay's sim mods to
    /// `game.prefs` for the length of the replay and gives the player's own
    /// back once the window is closed. A port that launches nothing has no
    /// replay running, which is the default.
    fn replay_running(&self) -> bool {
        false
    }

    /// Whether a game this port started, online or offline, is still running.
    ///
    /// Starting another one would replace it: the game slot holds one process
    /// and ends the previous one. Java refuses instead (`GameRunner.startOffline`
    /// and every other launch check `isRunning`), and so does "Play offline".
    fn game_running(&self) -> bool {
        false
    }

    /// Whether a launch that has to be *the* game, a live game or a lesson,
    /// would find another one in its way.
    ///
    /// The same as [`Self::game_running`] unless the player allowed several
    /// copies of the game ([`Self::set_multiple_instances`]). Then the games
    /// "Play offline" and the tutorials start beside it do not count: they
    /// were started as extra copies, and nothing waits for them to end. One
    /// live game per account is still the server's rule, and a lesson reads
    /// its result when its own game exits, so those two still take turns.
    fn game_slot_taken(&self) -> bool {
        self.game_running()
    }

    /// Whether the player allowed more than one Forged Alliance at once
    /// (Settings, Game). A port that launches nothing allows nothing.
    fn multiple_instances(&self) -> bool {
        false
    }

    /// Native attention is restricted to the live process owned by this launcher.
    fn supports_game_attention(&self) -> bool {
        false
    }

    fn game_is_focused(&self) -> bool {
        false
    }
    fn focus_game(&self) -> Result<(), String> {
        Err("No running game window is available".into())
    }
    fn request_game_attention(&self) {}

    /// Whether the last online game's replay is still being written or
    /// uploaded. The recorder outlives the game by up to a minute, and the
    /// shell, which can exit by itself once a game ends, waits for it. A port
    /// that records nothing has nothing pending, which is the default.
    fn replay_upload_pending(&self) -> bool {
        false
    }

    /// Launch the game. Returns once the process has been spawned. Errors if the
    /// executable can't be resolved or started.
    async fn launch_game(&self, params: GameLaunchParams) -> Result<(), String>;

    /// Launch a single-player game on the *live* install: no lobby, no
    /// connectivity adapter, no `/gpgnet`.
    ///
    /// Used for tutorials. Distinct from [`Self::launch_game`], which always
    /// points the game at an adapter port, and from [`Self::launch_replay`],
    /// which runs the separate replay install: a tutorial is a real game on
    /// the real install, it just has nobody to connect to. Mirrors the Java
    /// client's `launchOfflineGame`.
    async fn launch_offline(&self, featured_mod: String, map: String) -> Result<(), String>;

    /// [`Self::launch_offline`], and where the game was told to write its log.
    ///
    /// For a lesson, whose result is a line in that log. The default launches
    /// the same way and reports no log, which a caller reads as "the result
    /// cannot be known" rather than as a failure to start.
    async fn launch_offline_logged(
        &self,
        featured_mod: String,
        map: String,
    ) -> Result<Option<PathBuf>, String> {
        self.launch_offline(featured_mod, map).await.map(|()| None)
    }

    /// Launch the game with an exact argument list: used for replay playback,
    /// which needs neither `/gpgnet` nor the other live-join arguments
    /// [`Self::launch_game`] adds. The caller (see `infra/replay.rs`) builds the
    /// full `/replay ... /init ... /nobugreport ...` list itself.
    async fn launch_replay(&self, args: Vec<String>) -> Result<(), String>;

    /// Kill the game process, if running. Idempotent.
    fn kill(&self);

    /// Resolve when the currently running game process exits.
    ///
    /// Without this the client has no idea the game ended: it stays `InGame`
    /// until the user explicitly terminates, so the Play tab keeps saying the
    /// player is in a game and refuses another join. Both reference clients
    /// watch the process instead (the Python client's `GameSession._exited` on
    /// `QProcess.finished`, Java's `GameRunner`).
    ///
    /// The default never resolves, which is the honest answer for a fake that
    /// never starts a process: no exit will ever happen.
    async fn wait_for_exit(&self) {
        std::future::pending::<()>().await
    }

    /// Resolve when the currently running replay process exits.
    ///
    /// Separate from [`Self::wait_for_exit`]: a replay window closing ends the
    /// replay status (`ReplayStatus::Playing` back to `Idle`), not a live game
    /// session. Without this, watching one replay leaves the replay slice in
    /// `Playing` for the rest of the session, keeping foreground UI timers
    /// paused and update popups suppressed.
    ///
    /// The default never resolves, matching [`Self::wait_for_exit`] for fakes
    /// that never start a process.
    async fn wait_for_replay_exit(&self) {
        std::future::pending::<()>().await
    }

    /// Point the launcher at new install paths.
    ///
    /// Called by the settings service whenever either path changes, so picking
    /// an install in Settings takes effect immediately. Before this existed the
    /// paths were read from env vars once at startup, which is why the Settings
    /// UI used to say "takes effect after restarting the client".
    fn set_paths(&self, game_path: String, replay_game_path: String);

    /// Replace the literal user-supplied arguments prepended to launches.
    /// Implementations pass these directly to the process API, never a shell.
    fn set_additional_arguments(&self, arguments: Vec<String>);

    /// Replace the command the game is launched *through*, and the Wine prefix
    /// it runs in.
    ///
    /// Both are how a Windows game starts on a machine that is not running
    /// Windows: the wrapper is `wine` or whatever else reaches a working
    /// prefix, and the prefix is what decides where the game's own
    /// `%LOCALAPPDATA%` is. Empty strings mean "launch it directly", which is
    /// the Windows answer and the default everywhere.
    ///
    /// Defaulted to nothing, because a launcher that cannot run a Windows
    /// binary through a wrapper has nothing to record.
    fn set_launch_wrapper(&self, _wrapper: String, _wine_prefix: String) {}

    /// Whether the next game should show on Steam as Forged Alliance being
    /// played, for as long as it runs (issue 364).
    ///
    /// Read at launch, so switching it during a game changes the next one.
    /// Defaulted to nothing, because a launcher that starts no process has no
    /// game to show.
    fn set_steam_presence(&self, _enabled: bool) {}

    /// Whether the next game's window should be made borderless and stretched
    /// over its monitor (#445). Read at launch, like the Steam status, and
    /// defaulted to nothing for a launcher that starts no process.
    fn set_borderless_window(&self, _enabled: bool) {}

    /// Whether the next launches go through FAF's debugger, FADeepProbe
    /// (Settings, Game). Read at each launch, and defaulted to nothing for a
    /// launcher that starts no process.
    fn set_faf_debugger(&self, _enabled: bool) {}

    /// Whether the next launches may start beside a Forged Alliance this
    /// launcher already runs (Settings, Game, "Allow multiple instances"):
    /// another replay beside an open replay, "Play offline" or a tutorial
    /// beside a running game, a game and a replay from one install. Read at
    /// each launch; copies already running are left alone when it changes.
    /// Defaulted to nothing for a launcher that starts no process.
    fn set_multiple_instances(&self, _enabled: bool) {}

    /// Replace the companion programs started alongside every game and
    /// replay this launcher starts (Settings, Game). Read at each launch, and
    /// defaulted to nothing for a launcher that starts no process.
    fn set_companions(&self, _companions: Vec<CompanionProgram>) {}

    /// Start one companion program now, without a game: Settings' "Test
    /// start". The process is the entry's from then on, so the next game does
    /// not start a second copy of it.
    async fn start_companion(&self, companion: CompanionProgram) -> CompanionRun {
        CompanionRun {
            id: companion.id,
            name: companion.name,
            outcome: CompanionOutcome::Failed {
                reason: "this client starts no programs".into(),
            },
            at: 0,
        }
    }

    /// What became of the companion programs started with launches: every
    /// start, skip, failure and close. Called once at startup; the receiver
    /// stays open for the life of the client. A launcher that starts nothing
    /// hands out a channel that is already closed.
    async fn companion_reports(&self) -> mpsc::UnboundedReceiver<CompanionRun> {
        mpsc::unbounded_channel().1
    }

    /// Spell a path the way the game this launcher starts will be able to open
    /// it.
    ///
    /// Asked of the launcher rather than worked out by the caller, because it
    /// depends on *how* the game is started: run through Wine, an absolute
    /// Linux path is not something a Windows executable can open, and the same
    /// file has a different name from inside the prefix. Every path the client
    /// puts on FA's command line (the log file, a replay to play back) goes
    /// through this; the switches next to them are not paths and must not.
    fn game_argument_path(&self, path: &Path) -> String {
        path.display().to_string()
    }

    /// The directory the live install's patched files live under: the parent
    /// of `bin/`, derived from the configured executable. `None` when no live
    /// path is set.
    ///
    /// Exposed here, rather than read from the environment by whoever needs
    /// it, because [`Self::set_paths`] can repoint the install at runtime and
    /// the game updater must patch the install that is about to be *launched*,
    /// not the one that was configured at startup.
    fn game_install_dir(&self) -> Option<PathBuf>;

    /// The same, for the separate replay-playback install. This is what the
    /// replay preparation steps patch and stage maps into, so it has to follow
    /// [`Self::set_paths`] rather than an environment variable read at startup.
    fn replay_install_dir(&self) -> Option<PathBuf>;

    /// Stat the configured executables. Drives the missing-install banner, and
    /// is the reason it can distinguish "no path set" from "path set but the
    /// file is gone": both report `false`, and both are worth telling the user
    /// about.
    fn installs_present(&self) -> InstallPresence;

    /// Validate one candidate executable without changing the active paths.
    /// Used during startup migration so a stale explicit setting can be
    /// repaired from a discovered reference-client install.
    fn install_path_is_present(&self, _path: &str) -> bool {
        false
    }

    /// Find usable FAF-managed live/replay executables left by another client.
    ///
    /// The settings service only consults this when the corresponding explicit
    /// path is unset. Fakes and test doubles have no host installation to
    /// inspect, so the default is intentionally empty.
    fn discover_install_paths(&self) -> DiscoveredInstallPaths {
        DiscoveredInstallPaths::default()
    }

    /// Where this client would put its own copy of the game if it had to make
    /// one, and whether the given executable is the untouched retail game.
    ///
    /// Both answers are about the host filesystem, which is why they are asked
    /// of the launcher rather than worked out by a service. A port with no host
    /// to install onto has nowhere to suggest.
    fn default_install_paths(&self) -> DiscoveredInstallPaths {
        DiscoveredInstallPaths::default()
    }

    /// Whether `path` is the original Steam/retail Forged Alliance rather than
    /// a FAF-managed copy. Drives the explanation the user gets for a path the
    /// client refuses: see the settings service.
    fn is_original_game_install(&self, _path: &str) -> bool {
        false
    }

    /// The replay install belonging to the live install at `game_path`: the
    /// `replaydata` directory beside its `bin`.
    ///
    /// Asked of the launcher because it is a statement about how a FAF install
    /// is laid out on disk, and it is asked at all because the replay path is
    /// not a second thing for the user to find. It is the same install's other
    /// half, and a client that works the game path out for itself has no
    /// business making somebody hunt for this one.
    ///
    /// `None` when there is nothing to derive it from: no game path, a path
    /// that is not shaped like an install, or the retail game.
    fn replay_path_beside_game(&self, _game_path: &str) -> Option<String> {
        None
    }

    /// End a replay that is still playing, and wait until it has gone.
    ///
    /// Called before a replay is *prepared*, not merely before it is launched,
    /// because preparing one writes the engine build it needs into the replay
    /// install: staging files into a directory a running Forged Alliance has
    /// open is how that install ends up in a state the next launch cannot load
    /// from. Nothing to end is the normal case and costs nothing.
    ///
    /// Defaulted to doing nothing, like the rest of the process-shaped answers:
    /// a fake launcher has no process to end.
    async fn stop_replay(&self) {}

    /// The replay stopped by [`Self::stop_replay`] will not be replaced after
    /// all: the new one failed to prepare, could not start, or was called
    /// off. Its launch then lets go of its companion programs, which close if
    /// they asked to and nothing else holds them. A replay that does start
    /// takes them over by itself, so calling this afterwards changes nothing.
    fn release_replay_replacement(&self) {}

    /// Whether `path` names the install live games are launched from.
    ///
    /// The one answer the replay field cannot work out for itself, and the one
    /// it has to have: pointing replay playback at the live install looks like
    /// it works, and then the first old replay stages that replay's exact
    /// engine build over the copy the user plays with.
    fn is_live_install(&self, _path: &str) -> bool {
        false
    }
}
