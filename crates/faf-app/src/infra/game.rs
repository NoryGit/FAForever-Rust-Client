//! Real game launcher: runs `ForgedAlliance.exe`.
//!
//! Builds the FA command line the way the Python client's `fa/play.py`
//! `build_argument_list` does: the server-provided launch args, then
//! `/init init_<mod>.lua`, `/nobugreport`, and `/gpgnet 127.0.0.1:<port>`. The
//! working directory is the executable's folder (where `init_<mod>.lua` lives).
//!
//! Two separate installs, two separate paths: mirrors the Python client's
//! `GameProcess` (live join) vs `ReplayProcess` (replay playback, a distinct
//! `REPLAYDATA_DIR/bin` install so replays can run a different FA
//! build/version than live games). [`GameConfig::game_path`] (`FAF_GAME_PATH`)
//! is used for [`ProcessPort::launch_game`]; [`GameConfig::replay_game_path`]
//! (`FAF_REPLAY_GAME_PATH`) for [`ProcessPort::launch_replay`]: they are
//! never interchanged, even if only one is set.
//!
//! Authenticated sessions use this launcher by default. Explicit offline/test
//! sessions inject [`FakeGame`] so the rest of the app remains install-free.
//!
//! The player's own arguments (`/mean`, `/deviation`, `/country`, `/clan`,
//! `/numgames` and the matchmaker's `/team`, `/players`, `/startspot`) are
//! added by `services::launcher` before the launch reaches this file, and the
//! install, including `init_<mod>.lua` and `fa_path.lua`, is staged by
//! `infra::game_updater`.

use std::collections::HashSet;
use std::fs::File;
use std::io::Read as _;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use std::time::Duration;

use async_trait::async_trait;
use faf_domain::state::{CompanionLaunchKind, CompanionProgram, CompanionRun, CompanionTiming};
use tokio::process::{Child, Command};
use tokio::sync::{mpsc, Notify};

use crate::infra::companions::{Companions, LaunchId};
use crate::ports::{DiscoveredInstallPaths, GameLaunchParams, InstallPresence, ProcessPort};
use crate::sync::LockExt;

const MANAGED_EXE: &str = "ForgedAlliance.exe";
const MAX_REFERENCE_CONFIG_BYTES: u64 = 2 * 1024 * 1024;

#[derive(Debug, Clone, Default)]
pub struct GameConfig {
    /// Path to `ForgedAlliance.exe` for live games (`FAF_GAME_PATH`).
    pub game_path: String,
    /// Path to `ForgedAlliance.exe` for replay playback (`FAF_REPLAY_GAME_PATH`)
    ///: a separate install, never falls back to [`Self::game_path`].
    pub replay_game_path: String,
    /// Literal arguments supplied by the user in Settings. They are prepended,
    /// leaving protocol-critical arguments later in the command line.
    pub additional_arguments: Vec<String>,
    /// A command to run the executable *with*, as typed in Settings
    /// (`FAF_LAUNCH_WRAPPER`). Empty runs the executable directly.
    ///
    /// This is how the client starts a game on Linux, where the configured
    /// executable is a Windows binary: `wine`, or whatever else a working
    /// prefix is reached through. On Windows it is how a lobby modification
    /// runs the game through its own wrapper.exe (#656). Split into arguments
    /// by [`split_command`], never handed to a shell.
    pub launch_wrapper: String,
    /// The Wine prefix to run in (`WINEPREFIX`), from Settings, Paths. Empty
    /// leaves the child's environment as this process found it.
    pub wine_prefix: String,
}

impl GameConfig {
    pub fn faf() -> Self {
        Self {
            game_path: std::env::var("FAF_GAME_PATH").unwrap_or_default(),
            replay_game_path: std::env::var("FAF_REPLAY_GAME_PATH").unwrap_or_default(),
            additional_arguments: Vec::new(),
            launch_wrapper: std::env::var("FAF_LAUNCH_WRAPPER").unwrap_or_default(),
            wine_prefix: String::new(),
        }
    }
}

/// A running Forged Alliance, and which executable it is running.
///
/// The path is kept because two instances of the *same* install fight over
/// that install's shader cache and lock files: see [`GameProcess::spawn`]. It
/// is kept in [`install_key`] form, because "same install" is a question about
/// the file, not about how the setting spells its path.
struct Running {
    child: Child,
    exe: PathBuf,
    /// Which launch this is, for the companion programs it holds.
    launch: LaunchId,
}

/// A Forged Alliance running beside the slots; see [`GameProcess::beside`].
struct Beside {
    /// The install it was started from, as a launch of that kind.
    slot: Slot,
    running: Running,
}

/// A path in a form two spellings of the same file agree on.
///
/// A live game and a replay are two different executables in a normal FAF
/// install: `FAForever\bin\ForgedAlliance.exe` and
/// `FAForever\replaydata\bin\ForgedAlliance.exe`, which share a filename and
/// nothing else. So the comparison has to be on the full path, and on Windows
/// a full path typed into a settings field differs from the same path picked
/// from a dialog in case and in separators. `canonicalize` resolves both, plus
/// any junction or symlink between them.
///
/// Falls back to the path as given when it cannot be resolved, which is the
/// safe direction: the caller has already established the file exists, so this
/// only fires on something exotic, and an unresolved path compares equal to
/// itself.
fn install_key(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

/// Which of the two installs a launch belongs to.
///
/// Separate slots, because a live game and a replay are separate installs by
/// design ([`GameConfig::replay_game_path`] never falls back to
/// [`GameConfig::game_path`]) and there is no reason one should end the other.
/// They shared a slot until now, which is exactly the reported bug: starting a
/// replay while in a lobby closed the game first.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Slot {
    Game,
    Replay,
}

impl Slot {
    /// The launch a companion program has to come with to come with this
    /// one.
    fn companion_kind(self) -> CompanionLaunchKind {
        match self {
            Self::Game => CompanionLaunchKind::Game,
            Self::Replay => CompanionLaunchKind::Replay,
        }
    }
}

pub struct GameProcess {
    /// Check both process slots and publish a new child as one operation.
    launching: Mutex<()>,
    /// Behind a lock because Settings can repoint the installs at runtime
    /// (`ProcessPort::set_paths`): the paths are no longer startup-only.
    config: Mutex<GameConfig>,
    game_child: Arc<Mutex<Option<Running>>>,
    replay_child: Arc<Mutex<Option<Running>>>,
    /// Copies of Forged Alliance started beside the two slots while the
    /// player allows several at once ([`Self::multiple_instances`]): a game
    /// from "Play offline" or a tutorial, and a replay a newer replay took
    /// the replay slot from.
    ///
    /// Kept rather than forgotten, so their companion programs are let go of
    /// when they end and [`ProcessPort::game_running`] still counts them for
    /// whatever must not happen under a running game (a client update, the
    /// generated-map clean-up). Nothing waits for them, and nothing reports
    /// their exit: a slot's exit is what ends a live game or a replay status,
    /// and these are neither.
    beside: Arc<Mutex<Vec<Beside>>>,
    /// Settings, Game, "Allow multiple instances". Read at each launch.
    multiple_instances: AtomicBool,
    /// Woken when the *game* exits; see [`GameProcess::watch_for_exit`].
    ///
    /// Only the game slot notifies. This is what releases the launch, tells
    /// the server the game ended and stops the ICE adapter, and a replay
    /// window closing is none of those things.
    exited: Arc<Notify>,
    /// Woken when the *replay* exits; separate from [`Self::exited`] so closing
    /// a replay clears `ReplayStatus::Playing` without ending a live game.
    replay_exited: Arc<Notify>,
    /// Kept alive for the duration of a live game so FA has somewhere to stream
    /// its replay. Replaced on the next launch, which drops and stops the
    /// previous one.
    replay_recorder: Mutex<Option<crate::infra::replay_recorder::ReplayRecorder>>,
    /// What the recorder needs to forward the stream on to FAF, so the game
    /// lands in the vault rather than only on this disk.
    ///
    /// `None` is a launcher that records locally and uploads nothing: the
    /// offline/dev wiring, which has no session to authenticate with. It is
    /// deliberately not fatal, here or at launch time, because a replay that
    /// only exists locally is still a replay.
    replay_relay: Option<crate::infra::replay_relay::ReplayRelayConfig>,
    /// Show each game on Steam while it runs; see `infra::steam_presence`.
    /// Off until Settings says otherwise, which is also its default there.
    steam_presence: AtomicBool,
    /// Make the game's window borderless; see `infra::borderless`.
    borderless_window: AtomicBool,
    /// Start the game through FAF's debugger; see `infra::fa_debugger`.
    faf_debugger: AtomicBool,
    /// The player's own programs started alongside each launch; see
    /// `infra::companions`. Shared with the exit watchers, which close the
    /// ones that asked to go with the game.
    companions: Arc<Companions>,
    /// Numbers each launch, so a companion is closed with the launches that
    /// held it and not with an older one that ended late.
    next_launch: AtomicU64,
    /// A replay stopped to make room for the next one: its launch still
    /// holds its companions until the next replay has taken them over, or
    /// the replacement is given up (`ProcessPort::release_replay_replacement`).
    pending_replacement: Mutex<Option<LaunchId>>,
}

impl GameProcess {
    pub fn new(config: GameConfig) -> Self {
        Self {
            launching: Mutex::new(()),
            config: Mutex::new(config),
            game_child: Arc::new(Mutex::new(None)),
            replay_child: Arc::new(Mutex::new(None)),
            beside: Arc::new(Mutex::new(Vec::new())),
            multiple_instances: AtomicBool::new(false),
            exited: Arc::new(Notify::new()),
            replay_exited: Arc::new(Notify::new()),
            replay_recorder: Mutex::new(None),
            replay_relay: None,
            steam_presence: AtomicBool::new(false),
            borderless_window: AtomicBool::new(false),
            faf_debugger: AtomicBool::new(false),
            companions: Arc::new(Companions::system()),
            next_launch: AtomicU64::new(1),
            pending_replacement: Mutex::new(None),
        }
    }

    pub fn faf() -> Self {
        Self::new(GameConfig::faf())
    }

    /// Upload the replays of the games this launcher starts, as `tokens`'
    /// account.
    ///
    /// Separate from [`Self::faf`] because the offline wiring uses the same
    /// real launcher (game paths are a local capability, not a network one) and
    /// has no session to upload with.
    pub fn uploading_replays(mut self, tokens: crate::infra::session::TokenStore) -> Self {
        self.replay_relay = Some(crate::infra::replay_relay::ReplayRelayConfig::faf(tokens));
        self
    }
}

impl GameProcess {
    /// Resolve `game_path`, spawn it with `args` in its own parent directory
    /// (the FA working directory), and track the child for [`ProcessPort::kill`].
    /// Shared by [`ProcessPort::launch_game`] and [`ProcessPort::launch_replay`]
    ///: they differ in which path/args they pass in, never in this logic.
    /// `what` names the install in the error when `game_path` is unset, so a
    /// misconfigured live-game vs. replay path is easy to tell apart. The
    /// message points at Settings rather than at the env var, because that is
    /// now the primary way to configure it.
    fn slot(&self, slot: Slot) -> &Arc<Mutex<Option<Running>>> {
        match slot {
            Slot::Game => &self.game_child,
            Slot::Replay => &self.replay_child,
        }
    }

    /// Is the other slot running this same executable right now?
    ///
    /// `try_wait` rather than "is the slot occupied": the watcher clears a slot
    /// within half a second of the process ending, and half a second is exactly
    /// the window in which somebody closes a replay and immediately joins.
    fn other_slot_holds(&self, slot: Slot, exe: &Path) -> bool {
        let other = match slot {
            Slot::Game => &self.replay_child,
            Slot::Replay => &self.game_child,
        };
        let mut guard = other.lock_or_recover();
        let Some(running) = guard.as_mut() else {
            return false;
        };
        match running.child.try_wait() {
            Ok(None) => running.exe == install_key(exe),
            _ => {
                *guard = None;
                false
            }
        }
    }

    /// End whatever this slot is still running, and wait until it is gone.
    ///
    /// Both halves matter, and the waiting half is the reported bug. Starting a
    /// replay while the previous one is still open used to spawn the new
    /// process first and terminate the old one afterwards, so for as long as
    /// the old process took to die there were two copies of one install
    /// running: the state the whole of [`Self::spawn`] exists to prevent,
    /// because they fight over that install's shader cache and lock files and
    /// one of them freezes on a blank post-shader-compile screen with no crash
    /// and no error anywhere. Which one freezes is a race, which is why the
    /// report is "50% of the time".
    ///
    /// The wait is bounded. A process that has been sent a termination signal
    /// and has not gone in five seconds is not going to, and a launch is worth
    /// attempting anyway at that point: refusing would leave the user with
    /// nothing, where the odds are simply back to what they were.
    ///
    /// Only ever called for [`Slot::Replay`], and that is not incidental.
    /// Taking a child out of its slot is what tells [`Self::watch_for_exit`] it
    /// is done, and the game slot's watcher announces a live-game exit: a
    /// live game relaunched through here would report the previous game as
    /// having ended, over the top of the one that just started. The replay
    /// slot wakes its own separate [`Self::replay_exited`] notifier so the old
    /// replay's exit watcher finishes cleanly while the service keeps the
    /// replacement's status under its newer launch id.
    async fn end_previous(&self, slot: Slot) {
        let Some(mut previous) = self.slot(slot).lock_or_recover().take() else {
            return;
        };
        if slot == Slot::Replay {
            self.replay_exited.notify_waiters();
        }
        // A replay ended to make room for the next: its companions stay
        // until that one has taken them over, or the replacement is given up.
        self.hold_for_replacement(previous.launch);
        if matches!(previous.child.try_wait(), Ok(Some(_))) {
            return;
        }
        let _ = previous.child.start_kill();
        for _ in 0..100 {
            match previous.child.try_wait() {
                Ok(None) => tokio::time::sleep(Duration::from_millis(50)).await,
                _ => return,
            }
        }
        tracing::warn!("the previous Forged Alliance process has not exited; launching anyway");
    }

    /// `beside` starts the process as an extra copy, kept in
    /// [`Self::beside`] rather than in its slot: only ever asked for while
    /// the player allows several copies, and only for launches nothing waits
    /// on (see [`ProcessPort::launch_offline`]).
    fn spawn(
        &self,
        slot: Slot,
        game_path: &str,
        args: &[String],
        what: &str,
        beside: bool,
    ) -> Result<(), String> {
        let _launch = self.launching.lock_or_recover();
        let multiple = self.multiple_instances.load(Ordering::Relaxed);
        let mut current = self.slot(slot).lock_or_recover();
        if slot == Slot::Game && !beside {
            if let Some(running) = current.as_mut() {
                match running.child.try_wait() {
                    Ok(Some(_)) => {}
                    Ok(None) => return Err("Forged Alliance is already running. Close it before starting another game.".into()),
                    Err(error) => return Err(format!("could not check the running game: {error}")),
                }
            }
        }
        if game_path.is_empty() {
            return Err(format!(
                "no {what} install configured: set it in Settings → Paths"
            ));
        }
        let exe = PathBuf::from(game_path);
        if !exe.is_file() {
            return Err(format!(
                "the configured {what} install no longer exists: {game_path}"
            ));
        }
        if is_original_game_executable(&exe) {
            return Err(format!(
                "the configured {what} path is the original Steam/retail game, not a FAF-managed executable: select the ForgedAlliance.exe under FAForever\\bin"
            ));
        }
        // Two instances of one install do not coexist: they fight over that
        // install's shader cache and lock files, and the older one freezes on a
        // blank post-shader-compile screen with no crash and no error. Refusing
        // is the change here. The previous code killed whatever was running,
        // which is how starting a replay ended the game somebody was in the
        // middle of joining, and that is what was reported. A second install
        // (Settings, Paths, replay install) makes both run side by side, with
        // the `game.prefs` flag [`allow_second_instance`] sets before every
        // launch: without it FA refuses a second copy of itself on its own.
        //
        // Unless the player asked for exactly that, in Settings, Game: with
        // several copies allowed, one install runs as many as are started,
        // which is how FA's own developers test (`LaunchFAInstances.ps1`).
        if !multiple && self.other_slot_holds(slot, &exe) {
            return Err(match slot {
                Slot::Game => "a replay is already running from this install, and two copies of one install cannot run at once: close the replay window, or point Settings → Paths at a separate replay install".to_string(),
                Slot::Replay => "the game is already running from this install, and two copies of one install cannot run at once: set a separate replay install in Settings → Paths to watch a replay while playing".to_string(),
            });
        }

        let work_dir = exe
            .parent()
            .map(PathBuf::from)
            .ok_or_else(|| format!("game path has no parent dir: {game_path}"))?;
        // Every launch comes through here, offline games, replays and lessons
        // included, and none of them is playable without the original game's
        // movies, sounds and fonts. Live games were already told so by the
        // updater; the rest hear it here rather than from a silent game.
        if cfg!(windows) {
            if let Some(install_dir) = work_dir.parent() {
                crate::infra::game_updater::require_original_game(install_dir)?;
            }
        }

        let config = self.config.lock_or_recover();
        let wrapper = split_command(&config.launch_wrapper);
        // FAF's debugger, which starts the game and reports on it in the
        // game's log. Windows only, where the program runs. Switched on but
        // not downloaded, the game starts directly, as in the Java client:
        // a launch is never refused over a diagnostic aid.
        let debugger = if cfg!(windows) && self.faf_debugger.load(Ordering::Relaxed) {
            let installed = crate::infra::fa_debugger::installed();
            if installed.is_none() {
                tracing::warn!(
                    "the FAF debugger is switched on but not downloaded; starting the game directly"
                );
            }
            installed
        } else {
            None
        };
        // The debugger only finds the log when `/log` comes last; see
        // `infra::fa_debugger`.
        let args = if debugger.is_some() {
            log_last(args)
        } else {
            args.to_vec()
        };
        // Wrapped the way `game_argument_path` decides it: under a launch
        // command or the Linux runtime the game is a Windows program.
        let wrapped = !wrapper.is_empty() || crate::infra::linux_runtime::active().is_some();
        let prefs = prefs_arguments(
            crate::infra::paths::game_prefs_path().as_deref(),
            &crate::infra::mods::game_prefs_dir(),
            &config.additional_arguments,
            wrapped,
        );
        tracing::info!(
            argument_count = args.len(),
            // Whether, not what: the launch command is a program of the
            // player's own, and the log is shared with bug reports.
            through_launch_command = !wrapper.is_empty(),
            through_debugger = debugger.is_some(),
            "launching Forged Alliance"
        );

        // Without a launch command of the player's own, a Linux machine runs
        // the game through the runtime the client installed (see
        // `infra::linux_runtime`): Proton's Wine in the Steam Linux Runtime
        // container, with the environment faf-linux's wrappers set.
        let runtime = if wrapper.is_empty() {
            let arguments = config
                .additional_arguments
                .iter()
                .chain(&prefs)
                .map(std::ffi::OsString::from)
                .chain(args.iter().map(std::ffi::OsString::from))
                .collect();
            crate::infra::linux_runtime::game_command(&exe, arguments)
        } else {
            None
        };

        // With a wrapper the executable stops being the program and becomes
        // the wrapper's first argument, which is what `wine <exe> <args>` is.
        // Everything after it keeps its order, so the arguments FA receives are
        // the same either way.
        //
        // The debugger takes the executable's place the same way, inside a
        // launch command when there is one: that command runs the debugger,
        // the debugger runs the game. The other way round it would be
        // debugging the launch command, not the game.
        let mut command = match (&runtime, wrapper.split_first()) {
            (Some(planned), _) => Command::from(planned.std_command()),
            (None, Some((program, rest))) => {
                let mut command = Command::new(program);
                command.args(rest);
                if let Some(debugger) = &debugger {
                    command.arg(debugger);
                }
                command.arg(&exe);
                command
                    .args(&config.additional_arguments)
                    .args(&prefs)
                    .args(&args);
                command
            }
            (None, None) => {
                let mut command = match &debugger {
                    Some(debugger) => {
                        let mut command = Command::new(debugger);
                        command.arg(&exe);
                        // A console program, which a GUI process like this
                        // one would otherwise give a black window of its own
                        // beside the game. What it has to say goes into the
                        // game's log.
                        crate::infra::console_window(&mut command, false);
                        command
                    }
                    None => Command::new(&exe),
                };
                command
                    .args(&config.additional_arguments)
                    .args(&prefs)
                    .args(&args);
                command
            }
        };
        command.current_dir(&work_dir);
        // The prefix decides where FA's `%LOCALAPPDATA%` is, and therefore
        // which `game.prefs` a launched game reads. Passing it to the child
        // rather than asking the user to export it keeps the client and the
        // game looking at one file: `infra::mods` resolves the same setting.
        // The runtime brings its own prefix, already in its environment.
        if runtime.is_none() && !config.wine_prefix.is_empty() {
            command.env("WINEPREFIX", &config.wine_prefix);
        }
        let launched = match &runtime {
            Some(planned) => Some(planned.program.display().to_string()),
            None => wrapper
                .first()
                .cloned()
                .or_else(|| debugger.as_ref().map(|path| path.display().to_string())),
        };
        drop(config);

        // Only once nothing above has refused the launch: a companion for a
        // game that never starts is one nobody asked for. Never a reason to
        // refuse it either; whatever goes wrong is reported, not returned.
        let launch = self.next_launch.fetch_add(1, Ordering::Relaxed);
        self.companions
            .start_with(slot.companion_kind(), CompanionTiming::Before, launch);

        let spawned = command.spawn();
        if spawned.is_err() {
            // The game will not exit, since it never started: let go of what
            // was started before it as if it had.
            end_launch(self.companions.clone(), launch);
        }
        let child = spawned.map_err(|e| match &launched {
            // Naming the wrapper matters more than naming the executable here:
            // "no such file" for `wine` on a machine without Wine installed
            // otherwise reads as the game being missing, which it is not.
            Some(program) => format!("could not start '{program}' to run the game: {e}"),
            None if cfg!(windows) => format!("could not start '{}': {e}", exe.display()),
            // Outside Windows, an executable started on its own is a Windows
            // program without Wine, which is the thing to say.
            None => format!(
                "could not start '{}': {e}. Forged Alliance needs Wine on this system: the \
                 client sets it up by itself when it starts (Settings, Game shows how far it \
                 got), or set a launch command of your own there",
                exe.display()
            ),
        })?;

        // Only replay launches may replace a running child. The game slot was
        // checked under this same lock, so a concurrent launch cannot take it.
        let game_pid = child.id();
        let running = Running {
            child,
            exe: install_key(&exe),
            launch,
        };
        let mut replaced = None;
        let mut moved = false;
        if beside {
            drop(current);
            self.keep_beside(slot, running);
        } else {
            let previous = current.replace(running);
            drop(current);
            match previous {
                // With several copies allowed, the replay already open stays
                // open: it moves aside, and the slot, with the replay status
                // that follows it, belongs to the one just started.
                Some(previous) if multiple && slot == Slot::Replay => {
                    self.keep_beside(slot, previous);
                    moved = true;
                }
                Some(mut previous) => {
                    let _ = previous.child.start_kill();
                    replaced = Some(previous.launch);
                }
                None => {}
            }
            self.watch_for_exit(slot, launch);
        }
        if slot == Slot::Replay && (replaced.is_some() || moved) {
            self.replay_exited.notify_waiters();
        }

        // The game slot only: a live game or a tutorial is Forged Alliance
        // being played, and a replay window is somebody watching one. Nothing
        // to stop later, because the helper waits on this very process and
        // ends when it does.
        if slot == Slot::Game && self.steam_presence.load(Ordering::Relaxed) {
            if let Some(game_pid) = game_pid {
                crate::infra::steam_presence::start(game_pid);
            }
        }
        // Both slots: a replay is watched in the same window a game is
        // played in, and the player who wants one borderless wants the other
        // so too. Through a launch command or the debugger the started
        // process is that program, and the game a child of it.
        if self.borderless_window.load(Ordering::Relaxed) {
            if let Some(game_pid) = game_pid {
                let through = (runtime.is_none() && (!wrapper.is_empty() || debugger.is_some()))
                    .then_some(exe.as_path());
                crate::infra::borderless::start(game_pid, through);
            }
        }
        self.companions
            .start_with(slot.companion_kind(), CompanionTiming::After, launch);
        // Only now, with this launch holding what it needs, do the replays it
        // replaced let go: a companion they shared is never closed in between.
        if let Some(previous) = replaced {
            end_launch(self.companions.clone(), previous);
        }
        if slot == Slot::Replay {
            self.release_replay_replacement();
        }
        Ok(())
    }

    /// Keep a replay's companions for the replay replacing it, letting go of
    /// any earlier one still waiting: only the latest replacement is pending.
    fn hold_for_replacement(&self, launch: LaunchId) {
        let superseded = self.pending_replacement.lock_or_recover().replace(launch);
        if let Some(superseded) = superseded {
            end_launch(self.companions.clone(), superseded);
        }
    }

    /// Keep `running` beside the slots until it exits, then let go of its
    /// companion programs. Polled like the slots, for the same reason: the
    /// handle stays in the shared list, where [`ProcessPort::game_running`]
    /// can see it.
    fn keep_beside(&self, slot: Slot, running: Running) {
        let launch = running.launch;
        self.beside.lock_or_recover().push(Beside { slot, running });
        let beside = self.beside.clone();
        let companions = self.companions.clone();
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(Duration::from_millis(500)).await;
                let ended = {
                    let mut list = beside.lock_or_recover();
                    let Some(index) = list.iter().position(|copy| copy.running.launch == launch)
                    else {
                        return;
                    };
                    match list[index].running.child.try_wait() {
                        Ok(None) => false,
                        // Ended, or a handle that can no longer say: either
                        // way nothing will be heard from it again.
                        Ok(Some(_)) | Err(_) => {
                            list.swap_remove(index);
                            true
                        }
                    }
                };
                if ended {
                    end_launch(companions, launch);
                    return;
                }
            }
        });
    }

    /// Whether a copy of the game of this kind runs beside the slots.
    fn runs_beside(&self, slot: Slot) -> bool {
        self.beside
            .lock_or_recover()
            .iter()
            .any(|copy| copy.slot == slot)
    }

    /// A single-player game on the live install, in the game slot or, with
    /// `beside`, as an extra copy; and where it was told to write its log.
    async fn offline(
        &self,
        featured_mod: String,
        map: String,
        beside: bool,
    ) -> Result<Option<PathBuf>, String> {
        require_init_name(&featured_mod)?;
        let path = self.config.lock_or_recover().game_path.clone();
        crate::infra::game_prefs_backup::backup_if_due();
        let log_path = crate::infra::game_logs::next_path("offline", None)?;
        allow_second_instance(&path).await;
        self.spawn(
            Slot::Game,
            &path,
            &offline_arguments(&featured_mod, &map, &self.game_argument_path(&log_path)),
            "game",
            beside,
        )?;
        // The path this side of any Wine translation: the client reads it, the
        // game only writes it.
        Ok(Some(log_path))
    }

    /// Poll the tracked child until it exits, then wake [`Self::wait_for_exit`]
    /// or [`Self::wait_for_replay_exit`].
    ///
    /// Polling rather than `Child::wait()` because `wait` needs `&mut Child`,
    /// and the handle has to stay in the shared slot for [`ProcessPort::kill`]
    /// to reach it. A game session lasts minutes, so a second of latency on
    /// noticing the exit costs nothing.
    fn watch_for_exit(&self, slot: Slot, launch: LaunchId) {
        let child = self.slot(slot).clone();
        // Separate notifiers for game and replay: a replay window closing
        // clears `ReplayStatus::Playing` and must never wake the live-game
        // launcher or tell the server "GameState Ended".
        let exited = match slot {
            Slot::Game => self.exited.clone(),
            Slot::Replay => self.replay_exited.clone(),
        };
        // The launch lets go of its companions when its process ends by
        // itself. `kill` does that on its own, and a replay replaced by the
        // next one hands them on (`hold_for_replacement`).
        let companions = self.companions.clone();
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(Duration::from_millis(500)).await;
                let mut ended = None;
                let mut notify = false;
                let finished = {
                    let mut guard = child.lock_or_recover();
                    match guard.as_mut() {
                        // Taken by `kill` or `end_previous`: wake any waiter
                        // on this slot and stop polling.
                        None => {
                            notify = true;
                            true
                        }
                        // Replaced by a newer launch: that launch owns its own
                        // watcher, so stop without notifying on its behalf.
                        Some(process) if process.launch != launch => true,
                        Some(process) => match process.child.try_wait() {
                            Ok(Some(_status)) => {
                                ended = Some(process.launch);
                                *guard = None;
                                notify = true;
                                true
                            }
                            Ok(None) => false,
                            // The handle is unusable; treat it as gone rather
                            // than spinning on it forever.
                            Err(_) => {
                                ended = Some(process.launch);
                                *guard = None;
                                notify = true;
                                true
                            }
                        },
                    }
                };
                if finished {
                    if let Some(launch) = ended {
                        end_launch(companions.clone(), launch);
                    }
                    if notify {
                        exited.notify_waiters();
                    }
                    return;
                }
            }
        });
    }
}

#[async_trait]
impl ProcessPort for GameProcess {
    fn supports_live_launch(&self) -> bool {
        true
    }

    /// A replay moved aside by a newer one counts: what waits on this gives
    /// the player's own mods back to `game.prefs`, and a replay window still
    /// open writes its own over them when it closes.
    fn replay_running(&self) -> bool {
        self.replay_child.lock_or_recover().is_some() || self.runs_beside(Slot::Replay)
    }

    fn game_running(&self) -> bool {
        self.game_child.lock_or_recover().is_some() || self.runs_beside(Slot::Game)
    }

    fn game_slot_taken(&self) -> bool {
        if self.multiple_instances.load(Ordering::Relaxed) {
            self.game_child.lock_or_recover().is_some()
        } else {
            self.game_running()
        }
    }

    fn multiple_instances(&self) -> bool {
        self.multiple_instances.load(Ordering::Relaxed)
    }

    fn supports_game_attention(&self) -> bool {
        cfg!(windows)
    }

    fn game_is_focused(&self) -> bool {
        self.game_child
            .lock_or_recover()
            .as_ref()
            .is_some_and(|running| {
                running.child.id().is_some_and(|pid| {
                    crate::infra::borderless::game_attention(pid, &running.exe, false, false)
                        .unwrap_or(false)
                })
            })
    }

    fn focus_game(&self) -> Result<(), String> {
        let game = self.game_child.lock_or_recover();
        let running = game.as_ref().ok_or("No running game is available")?;
        let pid = running.child.id().ok_or("The game has already ended")?;
        crate::infra::borderless::game_attention(pid, &running.exe, true, false).map(|_| ())
    }

    fn request_game_attention(&self) {
        if let Some(running) = self.game_child.lock_or_recover().as_ref() {
            if let Some(pid) = running.child.id() {
                let _ = crate::infra::borderless::game_attention(pid, &running.exe, false, true);
            }
        }
    }

    fn replay_upload_pending(&self) -> bool {
        self.replay_recorder
            .lock_or_recover()
            .as_ref()
            .is_some_and(|recorder| !recorder.is_finished())
    }

    async fn launch_game(&self, params: GameLaunchParams) -> Result<(), String> {
        require_init_name(&params.featured_mod)?;
        let path = self.config.lock_or_recover().game_path.clone();
        // Before the game can rewrite it on exit (issue 750).
        crate::infra::game_prefs_backup::backup_if_due();
        let log_path = crate::infra::game_logs::next_path("game", Some(params.game_id))?;

        // Started before the game, so the port in `/savereplay` is already
        // listening when FA connects to it. A recorder that cannot bind is not
        // a reason to refuse the launch: the game is playable, it just leaves no
        // replay behind, which is what happened on every launch before this.
        let recorder = match crate::infra::replay_recorder::ReplayRecorder::start(
            crate::infra::replay::local_replays_dir(),
            params.replay.clone(),
            self.replay_relay.clone(),
        )
        .await
        {
            Ok(recorder) => Some(recorder),
            Err(error) => {
                tracing::warn!(%error, "starting without replay recording");
                None
            }
        };
        let savereplay = recorder
            .as_ref()
            .map(|recorder| recorder.savereplay_url(params.game_id, &params.player_login));

        allow_second_instance(&path).await;
        let result = self.spawn(
            Slot::Game,
            &path,
            &build_arguments(
                &params,
                &self.game_argument_path(&log_path),
                savereplay.as_deref(),
            ),
            "game",
            false,
        );

        // Held for the game's lifetime: dropping the recorder aborts its
        // listener, and FA connects seconds after launch.
        if let (Ok(()), Some(recorder)) = (&result, recorder) {
            *self.replay_recorder.lock_or_recover() = Some(recorder);
        }
        result
    }

    /// "Play offline" and the tutorials. Nothing waits for these to end, so
    /// with several copies allowed they start beside whatever runs and leave
    /// the game slot to the launches that need it: a live game, a lesson.
    async fn launch_offline(&self, featured_mod: String, map: String) -> Result<(), String> {
        let beside = self.multiple_instances.load(Ordering::Relaxed);
        self.offline(featured_mod, map, beside).await.map(|_| ())
    }

    /// A lesson, which reads its result from the log once its game exits:
    /// always the game slot, whose exit [`ProcessPort::wait_for_exit`]
    /// reports.
    async fn launch_offline_logged(
        &self,
        featured_mod: String,
        map: String,
    ) -> Result<Option<PathBuf>, String> {
        self.offline(featured_mod, map, false).await
    }

    async fn launch_replay(&self, args: Vec<String>) -> Result<(), String> {
        // With several copies allowed, the replay already open stays open;
        // `spawn` moves it aside.
        if !self.multiple_instances.load(Ordering::Relaxed) {
            self.end_previous(Slot::Replay).await;
        }
        let path = self.config.lock_or_recover().replay_game_path.clone();
        allow_second_instance(&path).await;
        self.spawn(Slot::Replay, &path, &args, "replay", false)
    }

    /// End the *game*, not whatever Forged Alliance happens to be running.
    ///
    /// This is the lobby service tearing a game session down, and a replay the
    /// user is watching in a second window is no part of that session.
    fn kill(&self) {
        let taken = self.game_child.lock_or_recover().take();
        if let Some(mut running) = taken {
            let _ = running.child.start_kill();
            end_launch(self.companions.clone(), running.launch);
        }
    }

    async fn wait_for_exit(&self) {
        // Register before checking the slot: an exit may already have been
        // announced, or arrive between the check and awaiting the notification.
        let exited = self.exited.notified();
        tokio::pin!(exited);
        exited.as_mut().enable();
        if self.game_child.lock_or_recover().is_none() {
            return;
        }
        exited.await;
    }

    async fn wait_for_replay_exit(&self) {
        // Same register-before-check order as `wait_for_exit` so a fast replay
        // exit cannot be missed between launch and awaiting here.
        let exited = self.replay_exited.notified();
        tokio::pin!(exited);
        exited.as_mut().enable();
        if self.replay_child.lock_or_recover().is_none() {
            return;
        }
        exited.await;
    }

    fn set_paths(&self, game_path: String, replay_game_path: String) {
        let mut config = self.config.lock_or_recover();
        config.game_path = game_path;
        config.replay_game_path = replay_game_path;
    }

    fn set_additional_arguments(&self, arguments: Vec<String>) {
        self.config.lock_or_recover().additional_arguments = arguments;
    }

    fn set_launch_wrapper(&self, wrapper: String, wine_prefix: String) {
        let mut config = self.config.lock_or_recover();
        config.launch_wrapper = wrapper;
        config.wine_prefix = wine_prefix;
    }

    fn set_steam_presence(&self, enabled: bool) {
        self.steam_presence.store(enabled, Ordering::Relaxed);
    }

    fn set_borderless_window(&self, enabled: bool) {
        self.borderless_window.store(enabled, Ordering::Relaxed);
    }

    fn set_faf_debugger(&self, enabled: bool) {
        self.faf_debugger.store(enabled, Ordering::Relaxed);
    }

    fn set_multiple_instances(&self, enabled: bool) {
        self.multiple_instances.store(enabled, Ordering::Relaxed);
    }

    fn set_companions(&self, companions: Vec<CompanionProgram>) {
        self.companions.set_entries(companions);
    }

    async fn start_companion(&self, companion: CompanionProgram) -> CompanionRun {
        self.companions.start_now(&companion)
    }

    async fn companion_reports(&self) -> mpsc::UnboundedReceiver<CompanionRun> {
        self.companions.take_reports()
    }

    fn game_argument_path(&self, path: &Path) -> String {
        let wrapped = !self
            .config
            .lock_or_recover()
            .launch_wrapper
            .trim()
            .is_empty()
            || crate::infra::linux_runtime::active().is_some();
        game_visible_path(path, wrapped)
    }

    fn game_install_dir(&self) -> Option<PathBuf> {
        managed_install_dir_of(&self.config.lock_or_recover().game_path)
    }

    fn replay_install_dir(&self) -> Option<PathBuf> {
        managed_install_dir_of(&self.config.lock_or_recover().replay_game_path)
    }

    fn installs_present(&self) -> InstallPresence {
        let config = self.config.lock_or_recover();
        let present = managed_executable_is_present;
        InstallPresence {
            game: present(&config.game_path),
            replay: present(&config.replay_game_path),
            game_pending: managed_executable_is_pending(&config.game_path),
            replay_pending: managed_executable_is_pending(&config.replay_game_path),
        }
    }

    fn install_path_is_present(&self, path: &str) -> bool {
        managed_executable_is_present(path)
    }

    fn discover_install_paths(&self) -> DiscoveredInstallPaths {
        discover_reference_install_paths()
    }

    fn default_install_paths(&self) -> DiscoveredInstallPaths {
        default_managed_install_paths()
    }

    fn is_original_game_install(&self, path: &str) -> bool {
        is_original_game_executable(Path::new(path))
    }

    fn replay_path_beside_game(&self, game_path: &str) -> Option<String> {
        replay_path_beside(game_path)
    }

    fn is_live_install(&self, path: &str) -> bool {
        same_install(path, &self.config.lock_or_recover().game_path)
    }

    async fn stop_replay(&self) {
        self.end_previous(Slot::Replay).await;
    }

    fn release_replay_replacement(&self) {
        let pending = self.pending_replacement.lock_or_recover().take();
        if let Some(pending) = pending {
            end_launch(self.companions.clone(), pending);
        }
    }
}

/// `launch` is over: let go of its companion programs, and close those no
/// other launch holds, on a thread of their own. Each close gives the program
/// a moment to go, and the launcher must not wait for that.
fn end_launch(companions: Arc<Companions>, launch: LaunchId) {
    let spawned = std::thread::Builder::new()
        .name("fa-companions".into())
        .spawn(move || companions.launch_ended(launch));
    if let Err(error) = spawned {
        tracing::warn!(%error, "could not close the companion programs");
    }
}

/// Set the `game.prefs` flag that lets this launch start next to a Forged
/// Alliance that is already running: a replay watched from a lobby, or a game
/// joined while a replay is open. See
/// [`crate::infra::mods::allow_second_game_instance`].
///
/// Only for an executable that exists, since nothing starts otherwise and the
/// launch fails on that in [`GameProcess::spawn`]. Not a reason to refuse the
/// launch either: without the flag the game still starts, just not beside
/// another copy.
async fn allow_second_instance(game_path: &str) {
    if game_path.is_empty() || !Path::new(game_path).is_file() {
        return;
    }
    if let Err(reason) = crate::infra::mods::allow_second_game_instance().await {
        tracing::warn!(%reason, "could not let a second Forged Alliance start");
    }
}

/// Split a command line into a program and its arguments.
///
/// Whitespace separates arguments and quotes group them, and that is the whole
/// grammar: this is not a shell, and nothing else here is interpreted. A `$`,
/// a `~`, a `;` or a `|` in this field is a character in an argument, so
/// setting the wrapper cannot run a second command as a side effect of running
/// the first.
///
/// Both quote characters are honoured because the field holds paths, and a
/// Linux path with a space in it is quoted with whichever one is at hand. A
/// quote that is never closed ends the argument at the end of the line, which
/// is the reading that loses the least of what somebody typed.
pub(crate) fn split_command(input: &str) -> Vec<String> {
    let mut parts = Vec::new();
    let mut current = String::new();
    let mut started = false;
    let mut quote: Option<char> = None;
    for character in input.chars() {
        match quote {
            Some(open) if character == open => quote = None,
            Some(_) => current.push(character),
            None if character == '"' || character == '\'' => {
                // An empty pair of quotes is still an argument: it is the only
                // way to write one.
                started = true;
                quote = Some(character);
            }
            None if character.is_whitespace() => {
                if started {
                    parts.push(std::mem::take(&mut current));
                    started = false;
                }
            }
            None => {
                started = true;
                current.push(character);
            }
        }
    }
    if started {
        parts.push(current);
    }
    parts
}

/// How a path has to be spelled for the launched game to be able to open it.
///
/// Under a wrapper the thing being launched is a Windows program, and an
/// absolute Linux path is not a path it can open: FA hands `/home/a/game.log`
/// to `CreateFile` and gets nothing back. Every prefix Wine creates maps the
/// root of the filesystem to the `Z:` drive, so the same file is
/// `Z:\home\game.log` seen from inside, and that is the spelling to pass.
///
/// Only paths the client generates go through this: the game's own switches
/// (`/init`, `/log`, `/gpgnet`) also start with a slash and are not paths, so
/// this cannot be applied to an argument list as a whole.
///
/// Without a wrapper, or for a path that is already a Windows one, the path is
/// returned unchanged.
pub(crate) fn game_visible_path(path: &Path, wrapped: bool) -> String {
    let text = path.display().to_string();
    if !wrapped || !text.starts_with('/') {
        return text;
    }
    format!("Z:{}", text.replace('/', "\\"))
}

/// Locate the data roots used by the Java and Python clients, then select an
/// existing managed executable from them. Both reference clients store the
/// original Steam/retail directory separately; importing that directory here
/// would be unsafe because our updater derives its write target from the
/// configured executable.
fn discover_reference_install_paths() -> DiscoveredInstallPaths {
    if cfg!(windows) {
        let app_data = std::env::var_os("APPDATA").map(PathBuf::from);
        let program_data = std::env::var_os("PROGRAMDATA")
            .or_else(|| std::env::var_os("ALLUSERSPROFILE"))
            .map(PathBuf::from);

        let java_prefs = crate::infra::faf_content::java_client_prefs_path();
        let python_ini = app_data
            .as_ref()
            .map(|root| root.join("ForgedAllianceForever").join("FA Lobby.ini"));

        return discover_from_reference_configs(
            java_prefs.as_deref(),
            python_ini.as_deref(),
            program_data.as_deref(),
            &[],
        );
    }

    let (java_prefs, python_ini, roots) = linux_reference_config_paths(
        directories::BaseDirs::new().map(|dirs| dirs.home_dir().to_path_buf()),
        std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from),
        std::env::var_os("XDG_DATA_HOME").map(PathBuf::from),
    );
    discover_from_reference_configs(java_prefs.as_deref(), python_ini.as_deref(), None, &roots)
}

/// Where the two reference clients keep their configuration on Linux, and
/// where a FAF install is if neither of them has one recorded.
///
/// `APPDATA` and `PROGRAMDATA` are Windows variables and are unset here, so
/// the Windows version of this finds nothing at all and every path has to be
/// typed by hand. The Linux locations are read off the reference clients'
/// sources: the Java client keeps `client.prefs` in `~/.faforever`
/// (`OsPosix.getPreferencesDirectory`, not an XDG directory, which is where
/// this looked until issue 564), and the Python client writes
/// `~/.config/ForgedAllianceForever`.
///
/// There is no per-machine equivalent of `%PROGRAMDATA%\FAForever`, because
/// nothing on Linux installs a game for every user. `~/.faforever`, where the
/// Java client puts an install it downloaded itself, and the XDG data root of
/// [`linux_faf_root_from`] take its place as the roots to look under when no
/// reference client has one recorded.
///
/// Split out from the discovery above so it can be tested on the machine this
/// is written on, which is not the machine it describes.
fn linux_reference_config_paths(
    home: Option<PathBuf>,
    xdg_config_home: Option<PathBuf>,
    xdg_data_home: Option<PathBuf>,
) -> (Option<PathBuf>, Option<PathBuf>, Vec<PathBuf>) {
    let config_home = xdg_config_home.or_else(|| home.as_ref().map(|home| home.join(".config")));

    let java_prefs = home
        .as_deref()
        .map(crate::infra::faf_content::posix_java_client_prefs);
    let python_ini = config_home.map(|root| root.join("ForgedAllianceForever/FA Lobby.ini"));
    // Both places this client may have put an install by itself: the Java
    // client's root, and the XDG data root it uses when that one is absent
    // (issue 752).
    let roots = home
        .map(|home| {
            let xdg = xdg_faf_root(&home, xdg_data_home);
            vec![home.join(".faforever"), xdg]
        })
        .unwrap_or_default();
    (java_prefs, python_ini, roots)
}

/// The FAF data root below the XDG data directory: `$XDG_DATA_HOME/faforever`,
/// or `~/.local/share/faforever` when the variable is unset or not absolute
/// (the specification says to ignore a relative one).
fn xdg_faf_root(home: &Path, xdg_data_home: Option<PathBuf>) -> PathBuf {
    // `has_root` rather than `is_absolute`: the same on Linux, which is the
    // only place this runs, and the same in the tests on Windows, where a
    // path without a drive letter is never absolute.
    xdg_data_home
        .filter(|dir| dir.has_root())
        .unwrap_or_else(|| home.join(".local").join("share"))
        .join("faforever")
}

/// Where the FAF install and the replays go on Linux when nothing says
/// otherwise (issue 752).
///
/// `~/.faforever` is the Java client's root, not an XDG directory. When it
/// exists it is kept, because that is what lets both clients share one
/// install and one replay folder. When it does not, nothing is gained by
/// creating a dot folder in the home directory: the install and the replays
/// are data the player keeps, so they go below `$XDG_DATA_HOME`. The client's
/// own settings, data and caches already follow XDG through
/// [`crate::infra::project_dirs`].
///
/// `legacy_exists` is asked about `~/.faforever`, so the choice can be tested
/// on any machine.
pub(crate) fn linux_faf_root_from(
    home: &Path,
    xdg_data_home: Option<PathBuf>,
    legacy_exists: impl Fn(&Path) -> bool,
) -> PathBuf {
    let legacy = home.join(".faforever");
    if legacy_exists(&legacy) {
        legacy
    } else {
        xdg_faf_root(home, xdg_data_home)
    }
}

/// [`linux_faf_root_from`] for this machine. `None` without a home directory.
pub(crate) fn linux_faf_root() -> Option<PathBuf> {
    let dirs = directories::BaseDirs::new()?;
    Some(linux_faf_root_from(
        dirs.home_dir(),
        std::env::var_os("XDG_DATA_HOME").map(PathBuf::from),
        |path| path.is_dir(),
    ))
}

fn discover_from_reference_configs(
    java_prefs: Option<&Path>,
    python_ini: Option<&Path>,
    default_program_data: Option<&Path>,
    default_roots: &[PathBuf],
) -> DiscoveredInstallPaths {
    let mut roots = Vec::new();
    if let Some(path) = java_prefs.and_then(java_data_root) {
        roots.push(path);
    }
    if let Some(path) = python_ini.and_then(python_data_root) {
        roots.push(path);
    }
    if let Some(path) = default_program_data {
        roots.push(path.join("FAForever"));
    }
    roots.extend(default_roots.iter().cloned());

    let mut seen = HashSet::new();
    roots.retain(|path| seen.insert(path.clone()));

    DiscoveredInstallPaths {
        game: newest_existing_executable(&roots, &["bin", MANAGED_EXE]),
        replay: newest_existing_executable(&roots, &["replaydata", "bin", MANAGED_EXE]),
    }
}

/// The retail Supreme Commander: Forged Alliance root, as the reference
/// clients have it configured. Distinct from the FAF data roots above: this
/// is the untouched Steam/THQ install holding `gamedata/*.scd`, `movies`,
/// `sounds` and `fonts`, which the game updater has to name as `fa_path` in
/// `fa_path.lua`.
///
/// Both reference clients persist it, under keys unrelated to the data roots:
/// the Java client as `forgedAlliance.installationPath` in `client.prefs`,
/// the Python client as `app\path` in `FA Lobby.ini`'s `[ForgedAlliance]`
/// section. Java first, matching the order [`discover_from_reference_configs`]
/// uses. Nothing here is validated: the caller decides what counts as a usable
/// install, and importing the path is safe precisely because it is only ever
/// read from, never an update target.
///
/// Asked on every system: the Python client's `FA Lobby.ini` is below the
/// configuration directory on both (`%APPDATA%` on Windows, `~/.config`
/// elsewhere), and the Java client's `client.prefs` is wherever
/// [`crate::infra::faf_content::java_client_prefs_path`] says. Before issue
/// 564 this read `%APPDATA%` alone, which Linux does not set.
pub fn reference_retail_install_paths() -> Vec<PathBuf> {
    let (Some(java_prefs), Some(dirs)) = (
        crate::infra::faf_content::java_client_prefs_path(),
        directories::BaseDirs::new(),
    ) else {
        return Vec::new();
    };
    reference_retail_install_paths_from(
        &java_prefs,
        &dirs
            .config_dir()
            .join("ForgedAllianceForever")
            .join("FA Lobby.ini"),
    )
}

fn reference_retail_install_paths_from(java_prefs: &Path, python_ini: &Path) -> Vec<PathBuf> {
    let mut roots: Vec<PathBuf> = [
        java_prefs_path(java_prefs, "/forgedAlliance/installationPath"),
        python_ini_path(python_ini, "ForgedAlliance", r"app\path"),
    ]
    .into_iter()
    .flatten()
    .collect();

    let mut seen = HashSet::new();
    roots.retain(|path| seen.insert(path.clone()));
    roots
}

fn java_data_root(path: &Path) -> Option<PathBuf> {
    java_prefs_path(path, "/data/baseDataDirectory")
}

fn java_prefs_path(path: &Path, pointer: &str) -> Option<PathBuf> {
    let text = read_small_text_file(path)?;
    let document: serde_json::Value = serde_json::from_str(&text).ok()?;
    document
        .pointer(pointer)
        .and_then(serde_json::Value::as_str)
        .filter(|value| !value.trim().is_empty())
        .map(PathBuf::from)
}

fn python_data_root(path: &Path) -> Option<PathBuf> {
    python_ini_path(path, "client", "data_path")
}

/// Read one QSettings-style ini value. Qt writes nested keys as
/// `app\path=…` inside a `[Section]`, but also accepts the flattened
/// `Section\app\path=…` form, so both are matched, with `/` and `\` treated
/// as the same separator.
fn python_ini_path(path: &Path, section: &str, key: &str) -> Option<PathBuf> {
    let text = read_small_text_file(path)?;
    let flattened = format!("{section}/{key}");
    let mut current = "";

    for raw_line in text.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with(';') || line.starts_with('#') {
            continue;
        }
        if let Some(name) = line
            .strip_prefix('[')
            .and_then(|value| value.strip_suffix(']'))
        {
            current = name.trim();
            continue;
        }
        let Some((raw_key, value)) = line.split_once('=') else {
            continue;
        };
        let raw_key = raw_key.trim();
        let matches = (current.eq_ignore_ascii_case(section) && ini_key_eq(raw_key, key))
            || ini_key_eq(raw_key, &flattened);
        if !matches {
            continue;
        }

        let value = value.trim().trim_matches('"').replace(r"\\", r"\");
        if !value.is_empty() {
            return Some(PathBuf::from(value));
        }
    }
    None
}

fn ini_key_eq(left: &str, right: &str) -> bool {
    left.replace('\\', "/")
        .eq_ignore_ascii_case(&right.replace('\\', "/"))
}

pub(crate) fn read_small_text_file(path: &Path) -> Option<String> {
    let file = File::open(path).ok()?;
    let mut bytes = Vec::new();
    file.take(MAX_REFERENCE_CONFIG_BYTES + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.len() as u64 > MAX_REFERENCE_CONFIG_BYTES {
        return None;
    }
    String::from_utf8(bytes).ok()
}

fn newest_existing_executable(roots: &[PathBuf], suffix: &[&str]) -> Option<String> {
    roots
        .iter()
        .map(|root| {
            suffix
                .iter()
                .fold(root.clone(), |path, part| path.join(part))
        })
        .filter(|path| path.is_file())
        .max_by_key(|path| {
            path.metadata()
                .and_then(|metadata| metadata.modified())
                .ok()
        })
        .map(|path| path.to_string_lossy().into_owned())
}

/// `…/FAForever/bin/ForgedAlliance.exe` → `…/FAForever`: two `parent()` calls
/// up from the executable, the same derivation `infra::replay` uses for the
/// replay install. The file itself need not exist: the updater's whole job is
/// to put it there: but the path must be shaped like an install, so a bare
/// `ForgedAlliance.exe` with no directories above it yields `None` rather than
/// an empty path that would patch into the working directory.
fn install_dir_of(exe_path: &str) -> Option<PathBuf> {
    if exe_path.is_empty() {
        return None;
    }
    PathBuf::from(exe_path)
        .parent()?
        .parent()
        .filter(|dir| !dir.as_os_str().is_empty())
        .map(PathBuf::from)
}

fn managed_install_dir_of(exe_path: &str) -> Option<PathBuf> {
    let exe = Path::new(exe_path);
    let install_dir = install_dir_of(exe_path)?;
    (!is_original_game_executable(exe)).then_some(install_dir)
}

fn managed_executable_is_present(path: &str) -> bool {
    let exe = Path::new(path);
    exe.is_file() && managed_install_dir_of(path).is_some()
}

/// Whether the updater would create this executable rather than fail on it.
///
/// The one state a fresh machine is in, and the reason it needs a name of its
/// own: the file is absent, which looks exactly like a broken setting, but the
/// path is a managed install root and the updater's whole job is to put the
/// engine there. Saying "install not found" about it sends the user looking for
/// something that has never existed.
fn managed_executable_is_pending(path: &str) -> bool {
    let exe = Path::new(path);
    !exe.is_file() && managed_install_dir_of(path).is_some()
}

/// Where this client puts its own copy of the game when nothing else has one.
///
/// The same roots the reference clients use, which is what makes an install
/// made here visible to them and theirs visible to us:
/// `%PROGRAMDATA%\FAForever` on Windows, `~/.faforever` on Linux when the
/// Java client made it and `$XDG_DATA_HOME/faforever` otherwise. Nothing is
/// created here; these are the paths the updater is pointed at, and it creates
/// what it needs when the first game or replay is prepared.
fn default_managed_install_paths() -> DiscoveredInstallPaths {
    let root = if cfg!(windows) {
        std::env::var_os("PROGRAMDATA")
            .or_else(|| std::env::var_os("ALLUSERSPROFILE"))
            .map(|base| PathBuf::from(base).join("FAForever"))
    } else {
        linux_faf_root()
    };
    let Some(root) = root else {
        return DiscoveredInstallPaths::default();
    };
    let spell = |path: PathBuf| Some(path.to_string_lossy().into_owned());
    DiscoveredInstallPaths {
        game: spell(root.join("bin").join(MANAGED_EXE)),
        replay: spell(root.join("replaydata").join("bin").join(MANAGED_EXE)),
    }
}

/// The replay install that belongs to a given live install: the `replaydata`
/// directory beside its `bin`.
///
/// This is the shape both reference clients use, and the reason it is derived
/// from the configured game path rather than from the default root: somebody
/// whose game lives in a Java client's data directory on another drive has no
/// use for a replay install under `%PROGRAMDATA%`. The two belong to one FAF
/// install and are two directories inside it.
///
/// `None` for an empty path, for a path that is not shaped like an install,
/// and for the retail game, which is never an update target and therefore has
/// no replay install to sit beside.
fn replay_path_beside(game_path: &str) -> Option<String> {
    let root = managed_install_dir_of(game_path)?;
    Some(
        root.join("replaydata")
            .join("bin")
            .join(MANAGED_EXE)
            .to_string_lossy()
            .into_owned(),
    )
}

/// Whether two configured executables name the same install.
///
/// The question the replay field has to ask about a pick, and it is a question
/// about the directory rather than the file: `bin\ForgedAlliance.exe` and
/// `replaydata\bin\ForgedAlliance.exe` differ only in the directories above
/// them, and the same install reached two ways differs only in spelling.
/// [`install_key`] settles the spelling, and the directory is used rather than
/// the executable because the executable of an install FAF has not downloaded
/// yet does not exist to canonicalise.
fn same_install(left: &str, right: &str) -> bool {
    match (install_dir_of(left), install_dir_of(right)) {
        (Some(left), Some(right)) => install_key(&left) == install_key(&right),
        _ => false,
    }
}

/// The reference clients validate an original FA root through its base archive.
/// Its executable has the same filename and `bin/` shape as the managed copy,
/// so checking only `ForgedAlliance.exe` cannot keep the updater out of Steam.
fn is_original_game_executable(exe: &Path) -> bool {
    install_dir_of(&exe.to_string_lossy())
        .is_some_and(|root| root.join("gamedata").join("lua.scd").is_file())
}

/// Refuse a featured mod that is not a mod's name before it becomes
/// `init_<mod>.lua` on the command line.
///
/// The name arrives from the lobby server (`game_launch`'s `mod`) or from a
/// replay or lesson. The updater already refuses such a name before it writes
/// `fa_path.lua`, but this is the line that reaches the game, so it is checked
/// here too rather than trusted to have passed through the updater first.
fn require_init_name(featured_mod: &str) -> Result<(), String> {
    if crate::infra::game_updater::is_featured_mod_name(featured_mod) {
        Ok(())
    } else {
        Err(format!(
            "refusing to start the game with the featured mod {featured_mod:?}"
        ))
    }
}

/// `/prefs <file>` for a `game.prefs` chosen in Settings, Paths (issue 739),
/// in the only form the game understands (#774).
///
/// The game does not take a path here. `USER_LoadPreferences` (0x008C89D0, see
/// faf-re's `moho/misc/StartupHelpers.cpp`) appends the argument to its own
/// preference folder, [`crate::infra::mods::game_prefs_dir`]. The absolute
/// path this used to pass therefore named a file *inside* that folder that does
/// not exist, and the game fell back to `Installed.Prefs`: default graphics and
/// no UI mods, which is what players saw after 1.0.0 whatever file they had
/// chosen, their usual one included.
///
/// So the chosen file goes relative to that folder: its name when it is in
/// there, `..` steps out of it on the same drive otherwise, and nothing at all
/// for the folder's own `Game.prefs`, which the game opens by itself. A file
/// the game cannot reach that way (another drive; under Wine anything outside
/// that folder, which is inside the prefix) is left out with a warning, since
/// the game's own file beats one it cannot open. Nothing either when the
/// player's own launch arguments already name a file: theirs wins, as it did
/// when that was the only way to pick one.
fn prefs_arguments(
    configured: Option<&Path>,
    prefs_dir: &Path,
    additional: &[String],
    wrapped: bool,
) -> Vec<String> {
    let Some(path) = configured else {
        return Vec::new();
    };
    if additional
        .iter()
        .any(|argument| argument.eq_ignore_ascii_case("/prefs"))
    {
        return Vec::new();
    }
    match prefs_relative_to(prefs_dir, path, wrapped) {
        Some(relative) if relative.eq_ignore_ascii_case("Game.prefs") => Vec::new(),
        Some(relative) => vec!["/prefs".into(), relative],
        None => {
            tracing::warn!(
                "the game.prefs chosen in Settings cannot be reached from the game's preference folder; the game opens its own"
            );
            Vec::new()
        }
    }
}

/// `file` relative to `dir`, as the game joins it: backslashes, `..` for each
/// folder it climbs out of. `None` when there is no such path (no common root,
/// as with two drives) or, under Wine, when it would leave `dir`.
///
/// Compared without regard to case: Windows and Wine both ignore it, and the
/// file the player picked need not spell the folder the way the client does.
fn prefs_relative_to(dir: &Path, file: &Path, wrapped: bool) -> Option<String> {
    let dir: Vec<Component> = dir.components().collect();
    let file: Vec<Component> = file.components().collect();
    let common = dir
        .iter()
        .zip(&file)
        .take_while(|(a, b)| {
            a.as_os_str()
                .to_string_lossy()
                .eq_ignore_ascii_case(&b.as_os_str().to_string_lossy())
        })
        .count();
    let climbs = dir.len() - common;
    let rest = &file[common..];
    if common == 0 || rest.is_empty() || (wrapped && climbs > 0) {
        return None;
    }
    if rest
        .iter()
        .any(|part| !matches!(part, Component::Normal(_)))
    {
        return None;
    }
    let parts: Vec<String> = std::iter::repeat_n("..".to_string(), climbs)
        .chain(
            rest.iter()
                .map(|part| part.as_os_str().to_string_lossy().into_owned()),
        )
        .collect();
    Some(parts.join("\\"))
}

/// Build the FA argument list: server args first, then init/bugreport/gpgnet.
///
/// Mirrors `fa/play.py:build_argument_list`. `savereplay` is the address of the
/// local [`crate::infra::replay_recorder::ReplayRecorder`]; without it FA writes
/// no replay for a networked game at all, which is why played games used to
/// leave nothing in the local library.
fn build_arguments(
    params: &GameLaunchParams,
    log_path: &str,
    savereplay: Option<&str>,
) -> Vec<String> {
    let mut args = params.args.clone();
    args.push("/init".into());
    args.push(format!("init_{}.lua", params.featured_mod));
    args.push("/nobugreport".into());
    if let Some(url) = savereplay {
        args.push("/savereplay".into());
        args.push(url.to_string());
    }
    args.push("/gpgnet".into());
    args.push(format!("127.0.0.1:{}", params.game_port));
    args.push("/log".into());
    args.push(log_path.to_string());
    args
}

/// `arguments` with `/log` and the path after it moved to the end, for a
/// launch through FAF's debugger, which reads the log path as everything after
/// `/log` up to the next switch (see `infra::fa_debugger`). The game reads
/// its switches in any order, so nothing changes for it.
fn log_last(arguments: &[String]) -> Vec<String> {
    let mut rest = Vec::with_capacity(arguments.len());
    let mut log = Vec::new();
    let mut arguments = arguments.iter();
    while let Some(argument) = arguments.next() {
        if log.is_empty() && argument.eq_ignore_ascii_case("/log") {
            log.push(argument.clone());
            log.extend(arguments.next().cloned());
        } else {
            rest.push(argument.clone());
        }
    }
    rest.extend(log);
    rest
}

/// The command line for a single-player launch.
///
/// Mirrors the Java client's `LaunchCommandBuilder` for `launchOfflineGame`:
/// the init script for the featured mod, no bug reporter, and the scenario to
/// load. Deliberately no `/gpgnet`: there is no adapter and no lobby.
///
/// An empty `map` leaves `/map` out, which opens the game's own menu rather
/// than a scenario: the "Play offline" on the login screen (#397).
fn offline_arguments(featured_mod: &str, map: &str, log_path: &str) -> Vec<String> {
    let mut arguments = vec![
        "/init".into(),
        format!("init_{featured_mod}.lua"),
        "/nobugreport".into(),
    ];
    if !map.is_empty() {
        arguments.extend(["/map".into(), map.into()]);
    }
    arguments.extend(["/log".into(), log_path.to_string()]);
    arguments
}

/// Inert game launcher: used offline and in tests. Launching is a no-op success.
#[derive(Debug, Clone, Default)]
pub struct FakeGame;

#[async_trait]
impl ProcessPort for FakeGame {
    fn supports_live_launch(&self) -> bool {
        false
    }

    async fn launch_game(&self, _params: GameLaunchParams) -> Result<(), String> {
        Ok(())
    }
    async fn launch_offline(&self, _featured_mod: String, _map: String) -> Result<(), String> {
        Ok(())
    }
    async fn launch_replay(&self, _args: Vec<String>) -> Result<(), String> {
        Ok(())
    }
    fn kill(&self) {}
    fn set_paths(&self, _game_path: String, _replay_game_path: String) {}

    fn set_additional_arguments(&self, _arguments: Vec<String>) {}

    fn set_launch_wrapper(&self, _wrapper: String, _wine_prefix: String) {}

    fn game_install_dir(&self) -> Option<PathBuf> {
        None
    }

    fn replay_install_dir(&self) -> Option<PathBuf> {
        None
    }

    /// Reports nothing installed: there is no real install behind this fake, and
    /// claiming otherwise would suppress the missing-install banner in exactly
    /// the offline mode where it is most accurate.
    fn installs_present(&self) -> InstallPresence {
        InstallPresence::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_wrapper_is_split_into_a_program_and_its_arguments() {
        assert_eq!(split_command("wine"), vec!["wine"]);
        assert_eq!(
            split_command("  flatpak run   org.winehq.Wine  "),
            vec!["flatpak", "run", "org.winehq.Wine"]
        );
        assert!(split_command("").is_empty());
        assert!(split_command("   ").is_empty());
    }

    #[test]
    fn quotes_hold_a_path_with_a_space_in_it_together() {
        assert_eq!(
            split_command("\"/opt/my wine/bin/wine\" --keep"),
            vec!["/opt/my wine/bin/wine", "--keep"]
        );
        assert_eq!(split_command("'/opt/a b/wine'"), vec!["/opt/a b/wine"]);
        // An unclosed quote takes the rest of the line rather than dropping
        // it: the user typed those characters and meant them.
        assert_eq!(split_command("\"/opt/a b/wine"), vec!["/opt/a b/wine"]);
    }

    #[test]
    fn nothing_but_quoting_is_interpreted() {
        // Not a shell: no expansion, no operators, no second command. Each of
        // these is one literal argument.
        assert_eq!(
            split_command("wine $HOME/x; rm -rf /"),
            vec!["wine", "$HOME/x;", "rm", "-rf", "/"]
        );
    }

    #[test]
    fn a_wrapped_launch_names_a_path_the_way_the_game_will_see_it() {
        let log = Path::new("/home/player/.faf/logs/game-99.log");
        // Wine maps the root of the filesystem to `Z:` in every prefix it
        // makes, so this is the same file named from inside one.
        assert_eq!(
            game_visible_path(log, true),
            r"Z:\home\player\.faf\logs\game-99.log"
        );
        // Unwrapped, and on Windows, the path is already in the right
        // alphabet and must not be touched.
        assert_eq!(
            game_visible_path(log, false),
            "/home/player/.faf/logs/game-99.log"
        );
        let windows = Path::new(r"C:\Users\me\game.log");
        assert_eq!(
            game_visible_path(windows, true),
            game_visible_path(windows, false)
        );
    }

    #[test]
    fn linux_discovery_looks_where_each_reference_client_actually_writes() {
        let (java, python, roots) =
            linux_reference_config_paths(Some(PathBuf::from("/home/player")), None, None);
        assert_eq!(
            java.unwrap(),
            PathBuf::from("/home/player/.faforever/client.prefs")
        );
        assert_eq!(
            python.unwrap(),
            PathBuf::from("/home/player/.config/ForgedAllianceForever/FA Lobby.ini")
        );
        // No `%PROGRAMDATA%` equivalent: nothing here installs a game for
        // every user, so the roots are the Java client's own and the XDG one
        // this client uses without it.
        assert_eq!(
            roots,
            vec![
                PathBuf::from("/home/player/.faforever"),
                PathBuf::from("/home/player/.local/share/faforever"),
            ]
        );
    }

    #[test]
    fn a_new_linux_install_goes_below_the_xdg_data_directory() {
        let home = Path::new("/home/player");
        // Issue 752: no Java client, so no dot folder in the home directory.
        assert_eq!(
            linux_faf_root_from(home, None, |_| false),
            PathBuf::from("/home/player/.local/share/faforever")
        );
        assert_eq!(
            linux_faf_root_from(home, Some(PathBuf::from("/data")), |_| false),
            PathBuf::from("/data/faforever")
        );
        // A relative XDG_DATA_HOME is invalid and ignored, as the
        // specification asks.
        assert_eq!(
            linux_faf_root_from(home, Some(PathBuf::from("data")), |_| false),
            PathBuf::from("/home/player/.local/share/faforever")
        );
        // The Java client's root, once it exists, is shared rather than
        // duplicated.
        assert_eq!(
            linux_faf_root_from(home, Some(PathBuf::from("/data")), |_| true),
            PathBuf::from("/home/player/.faforever")
        );
    }

    #[test]
    fn the_xdg_config_variable_moves_the_python_client_only() {
        // The Java client does not follow XDG at all: `~/.faforever` stays.
        let (java, python, _) = linux_reference_config_paths(
            Some(PathBuf::from("/home/player")),
            Some(PathBuf::from("/conf")),
            None,
        );
        assert_eq!(
            java.unwrap(),
            PathBuf::from("/home/player/.faforever/client.prefs")
        );
        assert_eq!(
            python.unwrap(),
            PathBuf::from("/conf/ForgedAllianceForever/FA Lobby.ini")
        );
    }

    fn params() -> GameLaunchParams {
        GameLaunchParams {
            game_id: 99,
            game_port: 7237,
            init_mode: 0,
            featured_mod: "faf".into(),
            player_id: 1,
            player_login: "me".into(),
            args: vec!["/numgames".into(), "5".into()],
            replay: Default::default(),
        }
    }

    #[test]
    fn an_offline_launch_without_a_map_opens_the_game_menu() {
        let menu = offline_arguments("faf", "", "game.log");
        assert!(!menu.iter().any(|argument| argument == "/map"));
        assert_eq!(&menu[..2], ["/init", "init_faf.lua"]);

        let tutorial = offline_arguments("tutorials", "SCMP_001", "game.log");
        let at = tutorial
            .iter()
            .position(|argument| argument == "/map")
            .unwrap();
        assert_eq!(tutorial[at + 1], "SCMP_001");
    }

    #[test]
    fn only_a_mod_name_becomes_an_init_file() {
        for name in ["faf", "ladder1v1", "fafdevelop", "tutorials", "coop"] {
            assert!(require_init_name(name).is_ok(), "{name}");
        }
        for name in [
            "",
            "../faf",
            "faf.lua /log x",
            "faf\\..\\x",
            "faf\"",
            "fa f",
        ] {
            assert!(require_init_name(name).is_err(), "{name:?}");
        }
    }

    #[test]
    fn builds_fa_command_line_in_order() {
        let args = build_arguments(&params(), "diagnostics/game-99.log", None);
        assert_eq!(
            &args[..7],
            vec![
                "/numgames",
                "5",
                "/init",
                "init_faf.lua",
                "/nobugreport",
                "/gpgnet",
                "127.0.0.1:7237",
            ]
        );
        assert_eq!(args[7], "/log");
        assert!(args[8].ends_with("game-99.log"));
    }

    #[test]
    fn the_debugger_gets_the_log_last() {
        let strings = |items: &[&str]| items.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        // A replay, which names its id after the log.
        assert_eq!(
            log_last(&strings(&[
                "/replay",
                "r.fafreplay",
                "/log",
                "C:\\a b\\replay.log",
                "/replayid",
                "7"
            ])),
            strings(&[
                "/replay",
                "r.fafreplay",
                "/replayid",
                "7",
                "/log",
                "C:\\a b\\replay.log"
            ])
        );
        // A game already ends with it, and a launch without one is left alone.
        let game = build_arguments(&params(), "C:\\logs\\game.log", None);
        assert_eq!(log_last(&game), game);
        let bare = strings(&["/init", "init_faf.lua"]);
        assert_eq!(log_last(&bare), bare);
    }

    #[test]
    fn savereplay_precedes_gpgnet_when_a_recorder_is_listening() {
        // Ordering matches `fa/play.py`, and the flag is what makes FA emit a
        // replay for a networked game at all: without it a played game leaves
        // nothing on disk, which is the bug this fixes.
        let url = "gpgnet://127.0.0.1:5000/99/me.SCFAreplay";
        let args = build_arguments(&params(), "diagnostics/game-99.log", Some(url));
        let save = args.iter().position(|a| a == "/savereplay").unwrap();
        assert_eq!(args[save + 1], url);
        assert!(save < args.iter().position(|a| a == "/gpgnet").unwrap());
    }

    #[test]
    fn no_recorder_means_no_savereplay_flag() {
        // A recorder that could not bind must not leave FA streaming at a dead
        // port: the game is still perfectly playable without a replay.
        let args = build_arguments(&params(), "diagnostics/game-99.log", None);
        assert!(!args.iter().any(|a| a == "/savereplay"));
    }

    #[test]
    fn an_unset_path_is_not_present_and_a_real_file_is() {
        let process = GameProcess::new(GameConfig::default());
        assert_eq!(process.installs_present(), InstallPresence::default());

        // The test binary itself is a file that certainly exists, which is all
        // `installs_present` checks. (`file!()` would be relative to the
        // workspace root, not the crate dir the test runs in.)
        let existing = std::env::current_exe().unwrap().display().to_string();
        process.set_paths(existing, String::new());
        assert_eq!(
            process.installs_present(),
            InstallPresence {
                game: true,
                replay: false,
                game_pending: false,
                replay_pending: false,
            }
        );
    }

    #[test]
    fn a_configured_but_missing_path_is_not_present() {
        // The case a persisted setting hits after the user moves or uninstalls
        // the game: a non-empty path that no longer resolves.
        let process = GameProcess::new(GameConfig {
            game_path: "definitely/not/here/ForgedAlliance.exe".into(),
            replay_game_path: String::new(),
            ..GameConfig::default()
        });
        let present = process.installs_present();
        assert!(!present.game);
        // Absent, but the updater would create it: the state a fresh machine
        // starts in, which must not be reported as a missing install.
        assert!(present.game_pending);
    }

    #[test]
    fn the_original_retail_game_is_neither_present_nor_pending() {
        // Steam's install has the same `bin/` shape as a managed one, and a
        // fresh machine has nothing else to point at. It is refused either way:
        // the updater derives its write target from this path, and FAF never
        // writes into the original game. See `redirect_retail_pick`.
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("Supreme Commander Forged Alliance");
        std::fs::create_dir_all(root.join("gamedata")).unwrap();
        std::fs::create_dir_all(root.join("bin")).unwrap();
        std::fs::write(root.join("gamedata").join("lua.scd"), b"base game").unwrap();
        let exe = root.join("bin").join(MANAGED_EXE);
        std::fs::write(&exe, b"engine").unwrap();

        let process = GameProcess::new(GameConfig {
            game_path: exe.display().to_string(),
            ..GameConfig::default()
        });
        let present = process.installs_present();
        assert!(!present.game, "the retail game is never the update target");
        assert!(
            !present.game_pending,
            "and it is not somewhere the updater may create one either"
        );
        assert!(process.is_original_game_install(&exe.display().to_string()));
    }

    #[test]
    fn a_replay_and_a_game_are_tracked_separately() {
        // The reported bug: joining a lobby and then starting a replay closed
        // the game first, because both launches shared one child slot. Nothing
        // is spawned here; what is asserted is that the two slots exist and are
        // not the same cell.
        let process = GameProcess::faf();
        assert!(process.game_child.lock().unwrap().is_none());
        assert!(process.replay_child.lock().unwrap().is_none());
        assert!(!Arc::ptr_eq(&process.game_child, &process.replay_child));
    }

    #[test]
    fn the_game_and_the_replay_install_are_different_files() {
        // A normal FAF install, as the maintainer has it: the two executables
        // share a filename and differ only in the directory, so anything
        // comparing filenames would call them the same install and refuse the
        // second launch. `install_key` compares the whole path.
        // Forward slashes, so `file_name` means the same thing on the Linux
        // box that runs CI as it does on the Windows box this describes.
        let game = PathBuf::from("C:/ProgramData/FAForever/bin/ForgedAlliance.exe");
        let replay = PathBuf::from("C:/ProgramData/FAForever/replaydata/bin/ForgedAlliance.exe");
        assert_eq!(game.file_name(), replay.file_name());
        assert_ne!(super::install_key(&game), super::install_key(&replay));
    }

    #[tokio::test]
    async fn ending_a_replay_that_is_not_running_is_not_a_wait() {
        // Every replay launch calls this, and almost every one of them has
        // nothing to end. It must not be the place a first replay of the
        // session spends five seconds.
        let process = GameProcess::faf();
        let started = std::time::Instant::now();
        process.end_previous(Slot::Replay).await;
        assert!(process.replay_child.lock().unwrap().is_none());
        assert!(started.elapsed() < Duration::from_millis(500));
    }

    #[tokio::test]
    async fn a_replay_launch_frees_the_install_before_the_next_one_takes_it() {
        // The reported bug, as far as it can be reproduced without an FA
        // install: watching a second replay while the first is still open used
        // to start the second process and *then* kill the first, so two copies
        // of one install overlapped and one of them froze on a loading screen.
        // Afterwards the slot is empty and the process is really gone, which is
        // what makes the next launch the only copy running.
        let process = GameProcess::faf();
        let child = a_process_that_keeps_running();
        let exe = PathBuf::from("C:/games/FAForever/replaydata/bin/ForgedAlliance.exe");
        *process.replay_child.lock().unwrap() = Some(Running {
            child,
            exe: install_key(&exe),
            launch: 0,
        });

        process.end_previous(Slot::Replay).await;

        assert!(
            process.replay_child.lock().unwrap().is_none(),
            "the slot has to be free before anything is spawned into it"
        );
        assert!(
            !process.other_slot_holds(Slot::Game, &exe),
            "and nothing is left holding that install"
        );
    }

    /// A child that stays alive until it is killed, on both the platform this
    /// is developed on and the one CI runs.
    fn a_process_that_keeps_running() -> Child {
        let mut command = if cfg!(windows) {
            let mut command = Command::new("ping");
            command.args(["-n", "60", "127.0.0.1"]);
            command
        } else {
            let mut command = Command::new("sleep");
            command.arg("60");
            command
        };
        #[cfg(windows)]
        command.creation_flags(0x08000000);
        command
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .expect("a long-running child")
    }

    #[tokio::test]
    async fn an_exit_observed_before_waiting_is_not_lost() {
        let process = GameProcess::new(GameConfig::default());
        process.exited.notify_waiters();
        tokio::time::timeout(Duration::from_millis(100), process.wait_for_exit())
            .await
            .expect("a finished lesson must not keep shutdown waiting forever");
    }

    #[tokio::test]
    async fn a_replay_exit_wakes_replay_waiters_without_waking_game_waiters() {
        let process = GameProcess::new(GameConfig::default());
        let game = a_process_that_keeps_running();
        let replay = a_process_that_keeps_running();
        *process.game_child.lock().unwrap() = Some(Running {
            child: game,
            exe: PathBuf::from("managed-game"),
            launch: 1,
        });
        *process.replay_child.lock().unwrap() = Some(Running {
            child: replay,
            exe: PathBuf::from("managed-replay"),
            launch: 2,
        });
        process.watch_for_exit(Slot::Replay, 2);

        let replay_wait = process.wait_for_replay_exit();
        let game_wait = process.wait_for_exit();
        tokio::pin!(replay_wait);
        tokio::pin!(game_wait);

        process.end_previous(Slot::Replay).await;

        tokio::time::timeout(Duration::from_millis(500), replay_wait)
            .await
            .expect("ending the replay must wake wait_for_replay_exit");
        assert!(
            tokio::time::timeout(Duration::from_millis(100), game_wait)
                .await
                .is_err(),
            "ending a replay must not wake wait_for_exit for the running live game"
        );
    }

    #[tokio::test]
    async fn a_second_game_launch_preserves_the_running_child() {
        let process = GameProcess::new(GameConfig::default());
        let child = a_process_that_keeps_running();
        let original_pid = child.id();
        *process.game_child.lock().unwrap() = Some(Running {
            child,
            exe: PathBuf::from("managed-game"),
            launch: 0,
        });

        // A valid executable ensures refusal happens before any second spawn.
        let executable = std::env::current_exe().unwrap();
        let error = process
            .spawn(Slot::Game, executable.to_str().unwrap(), &[], "game", false)
            .unwrap_err();
        assert!(error.contains("already running"));
        let mut slot = process.game_child.lock().unwrap();
        let running = slot.as_mut().expect("the first child is still tracked");
        assert_eq!(running.child.id(), original_pid);
        assert!(running.child.try_wait().unwrap().is_none());
        running.child.start_kill().unwrap();
    }

    #[tokio::test]
    async fn several_copies_still_leave_one_live_game() {
        // "Allow multiple instances" lets offline games and replays start
        // beside the slots; a live game or a lesson needs the slot itself,
        // and the server allows one live game per account.
        let process = GameProcess::new(GameConfig::default());
        process.set_multiple_instances(true);
        let child = a_process_that_keeps_running();
        *process.game_child.lock().unwrap() = Some(Running {
            child,
            exe: PathBuf::from("managed-game"),
            launch: 0,
        });

        let executable = std::env::current_exe().unwrap();
        let error = process
            .spawn(Slot::Game, executable.to_str().unwrap(), &[], "game", false)
            .unwrap_err();
        assert!(error.contains("already running"));
        assert!(process.game_slot_taken());
        process
            .game_child
            .lock()
            .unwrap()
            .as_mut()
            .unwrap()
            .child
            .start_kill()
            .unwrap();
    }

    #[tokio::test]
    async fn a_copy_beside_the_slots_counts_as_running_but_not_as_the_game() {
        let process = GameProcess::new(GameConfig::default());
        process.set_multiple_instances(true);
        process.keep_beside(
            Slot::Game,
            Running {
                child: a_process_that_keeps_running(),
                exe: PathBuf::from("managed-game"),
                launch: 0,
            },
        );

        // A client update or the generated-map clean-up still waits for it;
        // a live game or a lesson does not.
        assert!(process.game_running());
        assert!(!process.game_slot_taken());
        assert!(!process.replay_running());

        // Turned off again, every copy counts as the game again.
        process.set_multiple_instances(false);
        assert!(process.game_slot_taken());

        for copy in process.beside.lock().unwrap().iter_mut() {
            copy.running.child.start_kill().unwrap();
        }
    }

    #[test]
    fn an_empty_slot_never_blocks_a_launch() {
        // The guard has to answer "no" for a slot nothing has run in, or the
        // first replay of a session would be refused on the strength of a
        // process that does not exist.
        let process = GameProcess::faf();
        let exe = PathBuf::from("C:/games/FAForever/bin/ForgedAlliance.exe");
        assert!(!process.other_slot_holds(Slot::Game, &exe));
        assert!(!process.other_slot_holds(Slot::Replay, &exe));
    }

    #[test]
    fn the_install_dir_is_two_levels_up_from_the_executable() {
        // `…/FAForever/bin/ForgedAlliance.exe` is where FAF puts the patched
        // engine; the file set the updater manages is rooted one level above
        // `bin/`.
        let process = GameProcess::new(GameConfig {
            game_path: "C:/games/FAForever/bin/ForgedAlliance.exe".into(),
            ..GameConfig::default()
        });
        assert_eq!(
            process.game_install_dir(),
            Some(PathBuf::from("C:/games/FAForever"))
        );
    }

    #[test]
    fn the_replay_install_sits_beside_the_live_one() {
        // Issue #267: the replay field used to want a path of its own, and on a
        // machine where FAF has only ever installed the live game there is no
        // such file to browse to. It is the same install's `replaydata` half,
        // and derived from wherever the live install actually is: a game in a
        // Java client's data directory on another drive has no use for a replay
        // install under `%PROGRAMDATA%`.
        let beside = super::replay_path_beside("D:/faf-data/bin/ForgedAlliance.exe").unwrap();
        assert_eq!(
            PathBuf::from(beside),
            PathBuf::from("D:/faf-data")
                .join("replaydata")
                .join("bin")
                .join(MANAGED_EXE)
        );
    }

    #[test]
    fn nothing_is_derived_from_a_path_that_is_not_an_install() {
        // Same three cases `install_dir_of` refuses, for the same reason: a
        // derived path built on the empty root would land in whatever directory
        // the client is running from.
        for path in ["", "ForgedAlliance.exe", "bin/ForgedAlliance.exe"] {
            assert_eq!(super::replay_path_beside(path), None, "for {path:?}");
        }
    }

    #[test]
    fn the_replay_half_is_not_the_live_install() {
        // What the settings service asks before accepting a replay pick. The
        // two executables share a filename, so the comparison is on the
        // directory above `bin`, and the same install spelled two ways is still
        // one install.
        let live = "C:/ProgramData/FAForever/bin/ForgedAlliance.exe";
        let replay = "C:/ProgramData/FAForever/replaydata/bin/ForgedAlliance.exe";
        assert!(super::same_install(live, live));
        assert!(!super::same_install(live, replay));
        assert!(!super::same_install(
            live,
            "D:/other/FAForever/bin/ForgedAlliance.exe"
        ));
        // Nothing configured is not "the same install as nothing".
        assert!(!super::same_install("", ""));
    }

    #[test]
    fn an_unconfigured_or_rootless_path_has_no_install_dir() {
        // Nothing configured yet, and a bare filename: the latter would
        // otherwise resolve to the empty path and patch into whatever
        // directory the client happens to be running from.
        for path in ["", "ForgedAlliance.exe", "bin/ForgedAlliance.exe"] {
            let process = GameProcess::new(GameConfig {
                game_path: path.into(),
                ..GameConfig::default()
            });
            assert_eq!(process.game_install_dir(), None, "for {path:?}");
        }
    }

    #[test]
    fn original_steam_install_is_not_a_managed_update_target() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("Supreme Commander Forged Alliance");
        let exe = root.join("bin").join(MANAGED_EXE);
        std::fs::create_dir_all(exe.parent().unwrap()).unwrap();
        std::fs::create_dir_all(root.join("gamedata")).unwrap();
        std::fs::write(&exe, b"vanilla").unwrap();
        std::fs::write(root.join("gamedata").join("lua.scd"), b"base game").unwrap();

        let process = GameProcess::new(GameConfig {
            game_path: exe.to_string_lossy().into_owned(),
            ..GameConfig::default()
        });
        assert!(!process.installs_present().game);
        assert_eq!(process.game_install_dir(), None);
    }

    #[test]
    fn repointing_the_install_in_settings_moves_the_updates_target() {
        let process = GameProcess::new(GameConfig {
            game_path: "C:/old/bin/ForgedAlliance.exe".into(),
            ..GameConfig::default()
        });
        process.set_paths("C:/new/bin/ForgedAlliance.exe".into(), String::new());
        assert_eq!(
            process.game_install_dir(),
            Some(PathBuf::from("C:/new")),
            "the updater must follow the path the launcher will actually use"
        );
    }

    #[test]
    fn set_paths_replaces_both_paths() {
        let process = GameProcess::new(GameConfig {
            game_path: "old-game".into(),
            replay_game_path: "old-replay".into(),
            ..GameConfig::default()
        });
        process.set_paths("new-game".into(), "new-replay".into());
        let config = process.config.lock().unwrap();
        assert_eq!(config.game_path, "new-game");
        assert_eq!(config.replay_game_path, "new-replay");
    }

    /// The game's preference folder in the tests, spelt with forward slashes
    /// so it is an absolute path on every platform CI runs on.
    const PREFS_DIR: &str = "/local/Gas Powered Games/Supreme Commander Forged Alliance";

    #[test]
    fn a_chosen_game_prefs_in_the_games_folder_goes_by_its_name() {
        let chosen = Path::new(PREFS_DIR).join("Other.prefs");
        let arguments = prefs_arguments(Some(&chosen), Path::new(PREFS_DIR), &[], false);
        assert_eq!(arguments, ["/prefs", "Other.prefs"]);
    }

    #[test]
    fn the_games_own_prefs_file_adds_nothing() {
        // #774: the absolute path to the player's usual file is what made the
        // game open its defaults. That file needs no argument at all.
        let chosen =
            Path::new("/LOCAL/gas powered games/Supreme Commander Forged Alliance/game.prefs");
        assert!(prefs_arguments(Some(chosen), Path::new(PREFS_DIR), &[], false).is_empty());
    }

    #[test]
    fn a_chosen_game_prefs_elsewhere_climbs_out_of_the_games_folder() {
        let chosen = Path::new("/local/backups/game.prefs");
        let arguments = prefs_arguments(Some(chosen), Path::new(PREFS_DIR), &[], false);
        assert_eq!(arguments, ["/prefs", r"..\..\backups\game.prefs"]);
    }

    #[test]
    fn under_wine_only_the_games_folder_is_reachable() {
        let inside = Path::new(PREFS_DIR).join("Other.prefs");
        assert_eq!(
            prefs_arguments(Some(&inside), Path::new(PREFS_DIR), &[], true),
            ["/prefs", "Other.prefs"]
        );
        let outside = Path::new("/home/me/game.prefs");
        assert!(prefs_arguments(Some(outside), Path::new(PREFS_DIR), &[], true).is_empty());
    }

    #[test]
    fn a_file_with_no_common_root_adds_nothing() {
        let chosen = Path::new("relative/game.prefs");
        assert!(prefs_arguments(Some(chosen), Path::new(PREFS_DIR), &[], false).is_empty());
    }

    #[test]
    fn no_chosen_game_prefs_adds_nothing() {
        assert!(prefs_arguments(None, Path::new(PREFS_DIR), &[], false).is_empty());
    }

    #[test]
    fn the_players_own_prefs_argument_wins() {
        let own = vec!["/PREFS".to_string(), "D:/mine.prefs".to_string()];
        let chosen = Path::new(PREFS_DIR).join("Other.prefs");
        assert!(prefs_arguments(Some(&chosen), Path::new(PREFS_DIR), &own, false).is_empty());
    }

    #[test]
    fn changing_paths_preserves_additional_arguments() {
        let process = GameProcess::new(GameConfig::default());
        process.set_additional_arguments(vec!["/windowed".into()]);
        process.set_paths("new-game".into(), "new-replay".into());
        assert_eq!(
            process.config.lock().unwrap().additional_arguments,
            vec!["/windowed"]
        );
    }

    #[tokio::test]
    async fn launching_without_a_configured_install_points_at_settings() {
        let process = GameProcess::new(GameConfig::default());
        let error = process.launch_replay(vec![]).await.unwrap_err();
        assert!(error.contains("replay"), "names which install: {error}");
        assert!(
            error.contains("Settings"),
            "points somewhere useful: {error}"
        );
    }

    #[tokio::test]
    async fn launching_a_vanished_install_says_so() {
        let process = GameProcess::new(GameConfig {
            game_path: String::new(),
            replay_game_path: "definitely/not/here/ForgedAlliance.exe".into(),
            ..GameConfig::default()
        });
        let error = process.launch_replay(vec![]).await.unwrap_err();
        assert!(error.contains("no longer exists"), "{error}");
    }

    #[test]
    fn discovers_custom_java_managed_live_and_replay_installs() {
        let temp = tempfile::tempdir().unwrap();
        let data = temp.path().join("custom-faf-data");
        let live = data.join("bin").join(MANAGED_EXE);
        let replay = data.join("replaydata").join("bin").join(MANAGED_EXE);
        std::fs::create_dir_all(live.parent().unwrap()).unwrap();
        std::fs::create_dir_all(replay.parent().unwrap()).unwrap();
        std::fs::write(&live, b"live").unwrap();
        std::fs::write(&replay, b"replay").unwrap();

        let prefs = temp.path().join("client.prefs");
        std::fs::write(
            &prefs,
            serde_json::json!({ "data": { "baseDataDirectory": data } }).to_string(),
        )
        .unwrap();

        let found = discover_from_reference_configs(Some(&prefs), None, None, &[]);
        assert_eq!(found.game.as_deref(), live.to_str());
        assert_eq!(found.replay.as_deref(), replay.to_str());
    }

    #[test]
    fn discovers_python_custom_data_path_but_not_original_game_path() {
        let temp = tempfile::tempdir().unwrap();
        let data = temp.path().join("python-data");
        let live = data.join("bin").join(MANAGED_EXE);
        std::fs::create_dir_all(live.parent().unwrap()).unwrap();
        std::fs::write(&live, b"live").unwrap();

        let ini = temp.path().join("FA Lobby.ini");
        std::fs::write(
            &ini,
            format!(
                "[ForgedAlliance] debt=ignored\napp/path=C:/original-game\n[client]\ndata_path={}\n",
                data.display()
            ),
        )
        .unwrap();

        let found = discover_from_reference_configs(None, Some(&ini), None, &[]);
        assert_eq!(found.game.as_deref(), live.to_str());
        assert_eq!(found.replay, None);
    }

    #[test]
    fn reads_the_retail_install_root_both_reference_clients_configured() {
        // The keys and escaping are copied from real config files. A retail
        // root outside `%ProgramFiles%` is unguessable, so reading it here is
        // the only thing that keeps `fa_path` off the FAF patch dir.
        let temp = tempfile::tempdir().unwrap();

        let prefs = temp.path().join("client.prefs");
        std::fs::write(
            &prefs,
            serde_json::json!({
                "data": { "baseDataDirectory": "C:/ProgramData/FAForever" },
                "forgedAlliance": { "installationPath": "C:/Games/THQ/FA" },
            })
            .to_string(),
        )
        .unwrap();

        let ini = temp.path().join("FA Lobby.ini");
        std::fs::write(
            &ini,
            "[client]\ndata_path=C:\\\\ProgramData\\\\FAForever\n\
             [ForgedAlliance]\napp\\path=D:\\\\Steam\\\\common\\\\SCFA\n",
        )
        .unwrap();

        assert_eq!(
            reference_retail_install_paths_from(&prefs, &ini),
            vec![
                PathBuf::from("C:/Games/THQ/FA"),
                PathBuf::from(r"D:\Steam\common\SCFA"),
            ],
            "the Java client's path comes first, and neither data root leaks in"
        );
    }

    #[test]
    fn a_missing_or_unconfigured_reference_config_yields_no_retail_root() {
        let temp = tempfile::tempdir().unwrap();
        let prefs = temp.path().join("client.prefs");
        // Configured, but only with the data root: the shape a user who never
        // pointed the Java client at their install has.
        std::fs::write(
            &prefs,
            serde_json::json!({ "data": { "baseDataDirectory": "C:/ProgramData/FAForever" } })
                .to_string(),
        )
        .unwrap();

        assert!(
            reference_retail_install_paths_from(&prefs, &temp.path().join("absent.ini")).is_empty()
        );
    }
}

#[cfg(test)]
mod companion_tests {
    use super::*;
    use crate::infra::companions::fake;
    use faf_domain::state::{CompanionLaunches, CompanionProgram};

    fn until(check: impl Fn() -> bool) -> bool {
        for _ in 0..200 {
            if check() {
                return true;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        false
    }

    /// A replay stopped to make room for the next one keeps its companions
    /// for that one, and lets them go when the replacement is given up: a
    /// file that does not open, a preparation that fails or is called off.
    #[test]
    fn a_stopped_replay_hands_its_companions_on_or_lets_them_go() {
        let (companions, state) = fake::companions();
        let mut process = GameProcess::faf();
        process.companions = Arc::new(companions);
        let program = if cfg!(windows) {
            "C:/Tools/helper.exe"
        } else {
            "/Tools/helper.exe"
        };
        process.companions.set_entries(vec![CompanionProgram {
            id: "helper".into(),
            program: program.into(),
            close_with_game: true,
            launches: CompanionLaunches::Replays,
            ..CompanionProgram::default()
        }]);

        // Replay 7 holds it and is stopped for a replacement, which starts
        // and takes it over: nothing is closed in between.
        process
            .companions
            .start_with(CompanionLaunchKind::Replay, CompanionTiming::After, 7);
        process.hold_for_replacement(7);
        process
            .companions
            .start_with(CompanionLaunchKind::Replay, CompanionTiming::After, 8);
        process.release_replay_replacement();
        std::thread::sleep(Duration::from_millis(200));
        assert!(state.lock().unwrap().closed.is_empty());
        assert_eq!(state.lock().unwrap().spawned.len(), 1);

        // Replay 8 is stopped for one that never comes.
        process.hold_for_replacement(8);
        process.release_replay_replacement();
        assert!(until(|| state.lock().unwrap().closed == [1001]));

        // Giving up twice, or with nothing pending, does nothing more.
        process.release_replay_replacement();
        std::thread::sleep(Duration::from_millis(100));
        assert_eq!(state.lock().unwrap().closed, [1001]);
    }
}
