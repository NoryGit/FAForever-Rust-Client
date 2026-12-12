//! The runtime loop: command in, service, event out, reduce, broadcast.
//!
//! This is the closed unidirectional loop from ARCHITECTURE.md §1/§3.5. It owns the
//! authoritative [`AppState`] and is the only thing that calls [`faf_domain::reduce`].
//!
//! [`App::new`] returns a handle plus an [`AppLoop`]; the caller decides how to drive
//! it ([`tokio::spawn`] in tests, `tauri::async_runtime::spawn` in the shell). This
//! keeps the runtime free of any hard dependency on a particular executor.

use std::sync::atomic::AtomicU64;
use std::sync::{Arc, Mutex, MutexGuard, RwLock, RwLockReadGuard, RwLockWriteGuard};

use faf_domain::{AppCommand, AppEvent, AppState};
use serde::Serialize;
use tokio::sync::{broadcast, mpsc, oneshot, OwnedSemaphorePermit, Semaphore};
use tokio_util::sync::CancellationToken;

use crate::ports::Ports;
use crate::services;

pub(crate) mod account;
mod cancellation;
mod census;
mod command_policy;
mod policies;
pub(crate) mod request_order;
pub use cancellation::CancellationSlot;
pub(crate) use command_policy::{end_turn, expect_admitted, Key};
use command_policy::{CommandAdmission, Lane, Pair, PairHalf};
pub use policies::{
    AutoReconnect, CancelTicket, Cancellable, LatestRequest, LoadedFromDisk, LobbyOperation,
    LobbyOperations, NewestAnswer, RunningGame, SerialMutation, SingleFlight,
};

/// Context handed to every service: shared dependencies plus one operational
/// context per domain.
///
/// Holds the [`Ports`] bundle (network, fs, process, auth...) injected at
/// startup. Each service owns its context and that context's fields, which are
/// private to the service's module, so only the owner can touch its request
/// generations, locks and connection guards. Anything another service needs is
/// a named method on the owner's context, so a cross-domain dependency is
/// visible at the call.
pub struct ServiceCtx {
    pub backend_version: String,
    pub ports: Ports,
    /// Which commands may run together, enforced. Here rather than in the
    /// runtime loop alone so a service starting another service's command
    /// goes through it as well: see [`run_command`].
    pub(crate) admission: CommandAdmission,
    pub(crate) lifecycle: Arc<services::lifecycle::LifecycleContext>,
    pub lobby: services::lobby::LobbyContext,
    pub launcher: services::launcher::LauncherContext,
    pub chat: services::chat::ChatContext,
    pub settings: services::settings::SettingsContext,
    pub auth: services::auth::AuthContext,
    pub player_card: services::player_card::PlayerCardContext,
    pub leaderboard: services::leaderboard::LeaderboardContext,
    pub coop: services::coop::CoopContext,
    pub replays: services::replays::ReplaysContext,
    pub tourney: services::tourney::TourneyContext,
    pub reviews: services::reviews::ReviewsContext,
    pub reporting: services::reporting::ReportingContext,
    pub changelog: services::changelog::ChangelogContext,
    pub unit_history: services::unit_history::UnitHistoryContext,
    pub guides: services::guides::GuidesContext,
    pub training: services::training::TrainingContext,
    pub maps: services::maps::MapsContext,
    pub mods: services::mods::ModsContext,
    pub clan: services::clan::ClanContext,
    pub tutorials: services::tutorials::TutorialsContext,
    pub galactic_war: services::galactic_war::GalacticWarContext,
    pub linux_runtime: services::linux_runtime::LinuxRuntimeContext,
    pub map_generator: services::map_generator::MapGeneratorContext,
    pub client_update: services::client_update::ClientUpdateContext,
}

/// The sink a service emits events into.
///
/// `emit` is the single chokepoint where state changes: it reduces the event into
/// the authoritative state and broadcasts the event to backend subscribers.
/// Window replacements are captured under the reduction guard; large slices
/// keep compact deltas, moved into their window message by the shell.
#[derive(Clone)]
pub struct EventSink {
    state: Arc<RwLock<AppState>>,
    tx: broadcast::Sender<AppEvent>,
    shared_tx: broadcast::Sender<Arc<AppEvent>>,
    versioned_tx: broadcast::Sender<VersionedEvent>,
    revision: Arc<AtomicU64>,
    /// Serialises delivery, so that revision N is on all channels before
    /// N+1 is handed out. Held by [`EventSink::emit`] across the whole
    /// operation; never taken by a reader. See the note on `emit`.
    send_order: Arc<Mutex<()>>,
    account: Arc<Mutex<CancellationToken>>,
    account_scope: Option<CancellationToken>,
    lifecycle: Arc<services::lifecycle::LifecycleContext>,
}

/// One state delta with the exact authoritative-state revision it produced.
///
/// The ordinary service event stream intentionally stays as [`AppEvent`]. The
/// shell uses this versioned stream to hydrate a webview without either
/// replaying an event already present in its snapshot or dropping an event
/// that raced the snapshot IPC response.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VersionedEvent {
    pub revision: u64,
    pub event: AppEvent,
    /// `None` means the original event is an explicitly retained compact delta.
    /// A replacement is captured here, never by reading state later in the shell.
    pub update: Option<faf_domain::frontend::FrontendUpdate>,
}

/// An authoritative state snapshot and its revision, including any recovery
/// revision reserved after an interrupted reduction.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VersionedSnapshot {
    pub revision: u64,
    pub state: AppState,
}

/// A reduction this slow, under the write lock, is worth a log line.
const SLOW_REDUCE: std::time::Duration = std::time::Duration::from_millis(25);

/// Clear poison while holding the recovered exclusive guard, so one incident
/// is logged once instead of every later access reporting it again.
fn lock_runtime<'a, T>(lock: &'a Mutex<T>, name: &'static str) -> MutexGuard<'a, T> {
    lock.lock().unwrap_or_else(|poison| {
        let guard = poison.into_inner();
        lock.clear_poison();
        tracing::error!(
            lock = name,
            "recovered a poisoned runtime mutex; the interrupted operation may be incomplete"
        );
        guard
    })
}

fn write_state<'a>(
    state: &'a RwLock<AppState>,
    revision: &AtomicU64,
) -> RwLockWriteGuard<'a, AppState> {
    state.write().unwrap_or_else(|poison| {
        let guard = poison.into_inner();
        // Reduction mutates in place and may have panicked before the normal
        // revision bump or broadcast. There is no rollback. Reserve one
        // unpublished revision under the write guard: an existing mirror must
        // resnapshot rather than apply the next delta to its older state.
        let recovery_revision = revision
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed)
            .wrapping_add(1);
        state.clear_poison();
        tracing::error!(
            recovery_revision,
            "recovered poisoned application state; a partial reduction requires frontend snapshot recovery"
        );
        guard
    })
}

fn read_state<'a>(
    state: &'a RwLock<AppState>,
    revision: &AtomicU64,
) -> RwLockReadGuard<'a, AppState> {
    loop {
        match state.read() {
            Ok(guard) => return guard,
            Err(poison) => drop(poison.into_inner()),
        }
        // A reader can be first after a panic. Release its read guard before
        // recovering under an exclusive guard, then acquire a fresh snapshot
        // boundary. Competing recoverers reserve only one revision per poison.
        // Readers never take send_order, preserving the existing lock order.
        drop(write_state(state, revision));
    }
}

impl EventSink {
    /// Reduce an event into the authoritative state and broadcast it.
    ///
    /// Two locks, each held for exactly what it protects.
    ///
    /// `send_order` is taken first and held across the whole operation. It is
    /// what keeps revisions in order: without it two concurrent emitters can
    /// interleave and deliver N+1 before N, and the frontend mirror
    /// (`ui/src/ipc/revisionedMirror.ts`) reads any revision gap as corruption
    /// and asks for a fresh snapshot. A snapshot is a few megabytes: the map
    /// vault alone measures ~3.6 MiB of JSON at a realistic 5000-entry
    /// catalogue. No reader ever takes this lock, so holding it costs them
    /// nothing.
    ///
    /// The state write guard is held only across `reduce` and the revision
    /// bump, which is the shortest window that still leaves the two consistent
    /// for [`Self::versioned_snapshot`]: a reader must never see state that has
    /// already absorbed event N while being told the newest revision is N-1,
    /// or it would apply N a second time. Broadcasting happens after that guard
    /// is dropped, so a `with_state` reader is no longer blocked behind two
    /// channel sends. That was the review's point, and this is the version of
    /// it that does not reorder revisions.
    ///
    /// Recovering a poisoned state guard reserves an unpublished revision
    /// under that same guard. The next delivered event deliberately skips it
    /// so an older frontend mirror resnapshots the possibly partial state.
    pub fn emit(&self, event: impl Into<AppEvent>) {
        let _ = self.emit_event(event.into());
    }

    /// A transition caused by account-owned work can report into the session
    /// it just opened, without accidentally acquiring a later session.
    pub(crate) fn transition_account(&self, event: faf_domain::state::AuthEvent) -> Option<Self> {
        self.emit_event(event.into())
            .map(|token| self.with_account_token(token))
    }

    pub(crate) fn account_token(&self) -> CancellationToken {
        self.account_scope
            .clone()
            .unwrap_or_else(|| lock_runtime(&self.account, "account session").clone())
    }

    pub(crate) fn scoped_to_account(&self) -> Self {
        self.with_account_token(self.account_token())
    }

    fn with_account_token(&self, token: CancellationToken) -> Self {
        Self {
            account_scope: Some(token),
            ..self.clone()
        }
    }

    fn emit_event(&self, event: AppEvent) -> Option<CancellationToken> {
        let _delivery = lock_runtime(&self.send_order, "event delivery");
        // The check and the auth reset are serialized with reduction. A late
        // message cannot pass the check just before logout and land after it.
        if self
            .account_scope
            .as_ref()
            .is_some_and(CancellationToken::is_cancelled)
            && matches!(
                &event,
                AppEvent::Chat(_) | AppEvent::Notifications(_) | AppEvent::Auth(_)
            )
        {
            return None;
        }
        let started = std::time::Instant::now();
        let (revision, projection, next_account) = {
            let mut guard = write_state(&self.state, &self.revision);
            faf_domain::reduce(&mut guard, &event);
            self.lifecycle.observe(&event);
            let next_account = if matches!(&event, AppEvent::Auth(auth) if auth.resets_account_activity())
            {
                let mut current = lock_runtime(&self.account, "account session");
                let next = CancellationToken::new();
                std::mem::replace(&mut *current, next.clone()).cancel();
                Some(next)
            } else {
                None
            };
            // The mirror subscribes under the state read guard. A subscriber
            // arriving after this check will get this revision in its snapshot.
            // Keep Some(None): a compact delta still needs a versioned send.
            let projection = (self.versioned_tx.receiver_count() != 0)
                .then(|| faf_domain::frontend::FrontendUpdate::capture(&guard, &event));
            let revision = self
                .revision
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed)
                .wrapping_add(1);
            (revision, projection, next_account)
        };
        // Every reader and every other emitter waits for this, so a reducer
        // that has become expensive at a populated catalogue should say so.
        let reduced = started.elapsed();
        if reduced >= SLOW_REDUCE {
            tracing::warn!(
                event = %variant_name(&event),
                milliseconds = reduced.as_millis() as u64,
                "reducing an event held the state write lock this long"
            );
        }
        // Owned subscribers retain the original API. Services and native views
        // share one allocation, even for a whole catalogue or replay analysis.
        if self.tx.receiver_count() != 0 {
            let _ = self.tx.send(event.clone());
        }
        if let Some(update) = projection {
            if self.shared_tx.receiver_count() != 0 {
                let _ = self.shared_tx.send(Arc::new(event.clone()));
            }
            let _ = self.versioned_tx.send(VersionedEvent {
                revision,
                event,
                update,
            });
        } else if self.shared_tx.receiver_count() != 0 {
            let _ = self.shared_tx.send(Arc::new(event));
        }
        next_account
    }

    /// A snapshot of the authoritative state, for a test that wants to read
    /// the whole thing back after an `emit`.
    ///
    /// Not for services: every one of them uses [`Self::with_state`], which
    /// copies out the one slice it needs instead of cloning a state whose map
    /// catalogue alone is megabytes. The doc here used to point at "IPC
    /// hydration boundaries", and that boundary goes through
    /// `App::versioned_snapshot`, not through the sink.
    #[cfg(test)]
    pub fn snapshot(&self) -> AppState {
        read_state(&self.state, &self.revision).clone()
    }

    /// Read a projection of the authoritative state without cloning unrelated
    /// slices. The closure executes while the read lock is held, so callers
    /// must copy out what they need and must not block or perform IO inside it.
    ///
    /// Prefer this for service decisions and persistence of a single slice;
    /// [`Self::snapshot`] remains appropriate at IPC hydration boundaries.
    pub fn with_state<T>(&self, read: impl FnOnce(&AppState) -> T) -> T {
        let state = read_state(&self.state, &self.revision);
        read(&state)
    }

    /// Observe the same event stream the shell forwards to the frontend.
    ///
    /// For the rare service that is driven by state rather than by a command,
    /// Discord Rich Presence is one: nothing *asks* for a status update, it is
    /// a consequence of joining or leaving a game. Read-only, like
    /// [`Self::snapshot`]: an observer reacts, and any state change it causes
    /// still goes back through [`Self::emit`].
    pub fn subscribe(&self) -> broadcast::Receiver<AppEvent> {
        self.tx.subscribe()
    }

    /// Observe events without copying the payload for each reader.
    pub(crate) fn subscribe_shared(&self) -> broadcast::Receiver<Arc<AppEvent>> {
        self.shared_tx.subscribe()
    }
}

/// Handle to the application core. Created once, shared (behind `Arc`) by the shell.
pub struct App {
    state: Arc<RwLock<AppState>>,
    cmd_tx: mpsc::Sender<QueuedCommand>,
    /// Commands that call work off, kept apart so they never queue behind it.
    /// See [`is_urgent`].
    urgent_tx: mpsc::Sender<QueuedCommand>,
    /// See [`ReleaseOrder`].
    order: Arc<ReleaseOrder>,
    event_tx: broadcast::Sender<AppEvent>,
    shared_tx: broadcast::Sender<Arc<AppEvent>>,
    versioned_event_tx: broadcast::Sender<VersionedEvent>,
    revision: Arc<AtomicU64>,
    account: Arc<Mutex<CancellationToken>>,
    /// The game port, for [`Self::replay_upload_pending`]: the one thing about
    /// a game's end the state does not record.
    process: Arc<dyn crate::ports::ProcessPort>,
    lesson_results: Arc<std::sync::atomic::AtomicUsize>,
    /// For [`Self::sweep_generated_maps`], which runs as the process exits,
    /// when the command loop may already be gone.
    settings: Arc<dyn crate::ports::SettingsPort>,
    map_generator: Arc<dyn crate::ports::MapGeneratorPort>,
    generated_map_protection: SerialMutation,
}

/// The command-processing loop. Spawn `run()` on any async runtime.
pub struct AppLoop {
    cmd_rx: mpsc::Receiver<QueuedCommand>,
    urgent_rx: mpsc::Receiver<QueuedCommand>,
    order: Arc<ReleaseOrder>,
    ctx: ServiceCtx,
    sink: EventSink,
}

struct QueuedCommand {
    command: AppCommand,
    account: CancellationToken,
    completion: Option<oneshot::Sender<()>>,
    /// When it was dispatched, from [`ReleaseOrder::stamp`].
    seq: u64,
    /// When it entered the queue, for the late-start warning in
    /// [`spawn_command`].
    queued_at: std::time::Instant,
}

/// Dispatch order, so a start that a later release overtook is dropped.
///
/// Every command is stamped as it is dispatched; a release also records its
/// stamp against its pair. When a start finally leaves the ordinary queue, a
/// release of the same pair stamped after it means the user called it off
/// before it ever ran, and running it now would undo that. Which half of which
/// pair a command is comes from its policy: see [`command_policy::Pair`].
#[derive(Debug, Default)]
struct ReleaseOrder {
    next: Mutex<u64>,
    released: std::sync::Mutex<std::collections::HashMap<Pair, u64>>,
    reads: request_order::ReadOrder,
}

impl ReleaseOrder {
    fn stamp(&self, command: &AppCommand) -> u64 {
        // Allocate and record under one guard. Otherwise a cancel can be
        // recorded before the older start has installed its read identity.
        let mut next = lock_runtime(&self.next, "command dispatch sequence");
        *next += 1;
        let seq = *next;
        self.reads
            .record(seq, services::commands::read_intent(command));
        if let Some(PairHalf::Release(pair)) = command_policy::policy(command).pair {
            self.record_release(pair, seq);
        }
        seq
    }

    fn record_release(&self, pair: Pair, seq: u64) {
        // Callers allocate stamps before taking this lock and can reach it
        // out of order. Keep the latest cancellation for each pair.
        let mut released = lock_runtime(&self.released, "released command pairs");
        let latest = released.entry(pair).or_insert(seq);
        *latest = (*latest).max(seq);
    }

    fn superseded(&self, command: &AppCommand, seq: u64) -> bool {
        if let Some(superseded) = self
            .reads
            .superseded(seq, services::commands::read_intent(command))
        {
            return superseded;
        }
        let Some(PairHalf::Start(pair)) = command_policy::policy(command).pair else {
            return false;
        };
        lock_runtime(&self.released, "released command pairs")
            .get(&pair)
            .is_some_and(|&released| released > seq)
    }
}

impl App {
    /// Construct the core and its loop. The caller spawns `loop.run()`.
    pub fn new(backend_version: impl Into<String>, ports: Ports) -> (Self, AppLoop) {
        let state = Arc::new(RwLock::new(AppState::default()));
        let (event_tx, _) = broadcast::channel::<AppEvent>(256);
        let (shared_tx, _) = broadcast::channel(256);
        // Four times the plain stream's room. A receiver that falls behind on
        // this one does not merely miss events: the mirror reads a revision
        // gap as corruption and asks for a whole `AppState` back, which is
        // megabytes of JSON requested exactly when the client is already
        // behind. Lag here is self-feeding, so the cheapest thing to spend on
        // it is queue.
        let (versioned_event_tx, _) = broadcast::channel::<VersionedEvent>(1024);
        let (cmd_tx, cmd_rx) = mpsc::channel::<QueuedCommand>(COMMAND_QUEUE);
        let (urgent_tx, urgent_rx) = mpsc::channel::<QueuedCommand>(URGENT_QUEUE);
        let revision = Arc::new(AtomicU64::new(0));
        let order = Arc::new(ReleaseOrder::default());
        let send_order = Arc::new(Mutex::new(()));
        let account = Arc::new(Mutex::new(CancellationToken::new()));
        let lifecycle = Arc::new(services::lifecycle::LifecycleContext::default());
        let process = ports.process.clone();
        let settings = ports.settings.clone();
        let map_generator = ports.map_generator.clone();

        let sink = EventSink {
            state: state.clone(),
            tx: event_tx.clone(),
            shared_tx: shared_tx.clone(),
            versioned_tx: versioned_event_tx.clone(),
            revision: revision.clone(),
            send_order: send_order.clone(),
            account: account.clone(),
            account_scope: None,
            lifecycle: lifecycle.clone(),
        };
        let ctx = ServiceCtx {
            backend_version: backend_version.into(),
            ports,
            admission: CommandAdmission::default(),
            lifecycle,
            lobby: services::lobby::LobbyContext::default(),
            launcher: services::launcher::LauncherContext::default(),
            chat: services::chat::ChatContext::default(),
            settings: services::settings::SettingsContext::default(),
            auth: services::auth::AuthContext::default(),
            player_card: services::player_card::PlayerCardContext::default(),
            leaderboard: services::leaderboard::LeaderboardContext::default(),
            coop: services::coop::CoopContext::default(),
            replays: services::replays::ReplaysContext::default(),
            tourney: services::tourney::TourneyContext::default(),
            reviews: services::reviews::ReviewsContext::default(),
            reporting: services::reporting::ReportingContext::default(),
            changelog: services::changelog::ChangelogContext::default(),
            unit_history: services::unit_history::UnitHistoryContext::default(),
            guides: services::guides::GuidesContext::default(),
            training: services::training::TrainingContext::default(),
            maps: services::maps::MapsContext::default(),
            mods: services::mods::ModsContext::default(),
            clan: services::clan::ClanContext::default(),
            tutorials: services::tutorials::TutorialsContext::default(),
            galactic_war: services::galactic_war::GalacticWarContext::default(),
            linux_runtime: services::linux_runtime::LinuxRuntimeContext::default(),
            map_generator: services::map_generator::MapGeneratorContext::default(),
            client_update: services::client_update::ClientUpdateContext::default(),
        };

        let app = Self {
            state,
            account,
            cmd_tx,
            urgent_tx,
            order: order.clone(),
            event_tx,
            shared_tx,
            versioned_event_tx,
            revision,
            process,
            lesson_results: ctx.training.lesson_results.clone(),
            settings,
            map_generator,
            generated_map_protection: ctx.settings.generated_map_protection.clone(),
        };
        let app_loop = AppLoop {
            cmd_rx,
            urgent_rx,
            order,
            ctx,
            sink,
        };
        (app, app_loop)
    }

    /// Send a command into the loop, applying backpressure when the bounded
    /// queue is busy and reporting a stopped runtime to the caller.
    pub async fn dispatch(&self, cmd: AppCommand) -> Result<(), String> {
        self.queue_for(&cmd)
            .send(self.queued(cmd, None))
            .await
            .map_err(|_| "application command loop is not running".to_string())
    }

    /// Execute a command and wait until its service effect has completed.
    ///
    /// Normal UI commands use [`Self::dispatch`] and remain asynchronous. This
    /// stronger boundary is reserved for startup dependencies such as loading
    /// persisted settings before announcing backend readiness.
    pub async fn dispatch_and_wait(&self, cmd: AppCommand) -> Result<(), String> {
        let (completion, finished) = oneshot::channel();
        self.queue_for(&cmd)
            .send(self.queued(cmd, Some(completion)))
            .await
            .map_err(|_| "application command loop is not running".to_string())?;
        finished
            .await
            .map_err(|_| "application command task stopped before completion".to_string())
    }

    /// Send a command without awaiting (for sync call sites like Tauri commands).
    pub fn try_dispatch(&self, cmd: AppCommand) -> Result<(), String> {
        self.queue_for(&cmd)
            .try_send(self.queued(cmd, None))
            .map_err(|error| match error {
                mpsc::error::TrySendError::Full(_) => {
                    "application command queue is full".to_string()
                }
                mpsc::error::TrySendError::Closed(_) => {
                    "application command loop is not running".to_string()
                }
            })
    }

    fn queued(
        &self,
        command: AppCommand,
        completion: Option<oneshot::Sender<()>>,
    ) -> QueuedCommand {
        QueuedCommand {
            queued_at: std::time::Instant::now(),
            account: lock_runtime(&self.account, "account session").clone(),
            seq: self.order.stamp(&command),
            command,
            completion,
        }
    }

    /// The queue a command waits in. Cancellations get their own, so a
    /// saturated ordinary queue cannot hold back the command meant to relieve
    /// it.
    fn queue_for(&self, cmd: &AppCommand) -> &mpsc::Sender<QueuedCommand> {
        if is_urgent(cmd) {
            &self.urgent_tx
        } else {
            &self.cmd_tx
        }
    }

    /// Subscribe to the event stream (the Tauri shell forwards this to the frontend).
    pub fn subscribe(&self) -> broadcast::Receiver<AppEvent> {
        self.event_tx.subscribe()
    }

    /// Observe events without copying the payload for each reader.
    pub fn subscribe_shared(&self) -> broadcast::Receiver<Arc<AppEvent>> {
        self.shared_tx.subscribe()
    }

    /// Atomically subscribe at the event-stream tail and clone the state at
    /// that exact boundary. Events represented by the snapshot precede the
    /// receiver; every later event is queued for it.
    ///
    /// The unversioned twin of [`Self::subscribe_versioned_with_snapshot`],
    /// which is what the shell uses: without a revision the frontend cannot
    /// tell a gap from a quiet moment, so this is kept for the tests that
    /// exercise the subscribe-and-snapshot boundary itself.
    #[cfg(test)]
    pub fn subscribe_with_snapshot(&self) -> (broadcast::Receiver<AppEvent>, AppState) {
        let guard = read_state(&self.state, &self.revision);
        let events = self.event_tx.subscribe();
        let snapshot = guard.clone();
        (events, snapshot)
    }

    /// Atomically subscribe to the shell's revisioned stream and clone the
    /// state at the same boundary. Unlike a plain snapshot followed by a
    /// listener, this protocol is safe when event delivery and IPC responses
    /// are scheduled independently by the webview runtime.
    pub fn subscribe_versioned_with_snapshot(
        &self,
    ) -> (broadcast::Receiver<VersionedEvent>, VersionedSnapshot) {
        let guard = read_state(&self.state, &self.revision);
        let events = self.versioned_event_tx.subscribe();
        let snapshot = VersionedSnapshot {
            revision: self.revision.load(std::sync::atomic::Ordering::Relaxed),
            state: guard.clone(),
        };
        (events, snapshot)
    }

    /// A revisioned snapshot for initial frontend hydration.
    pub fn versioned_snapshot(&self) -> VersionedSnapshot {
        let guard = read_state(&self.state, &self.revision);
        VersionedSnapshot {
            revision: self.revision.load(std::sync::atomic::Ordering::Relaxed),
            state: guard.clone(),
        }
    }

    /// A consistent snapshot of current state (for initial frontend hydration).
    pub fn snapshot(&self) -> AppState {
        read_state(&self.state, &self.revision).clone()
    }

    /// Read one projection of the state without cloning the rest of it.
    ///
    /// The twin of [`EventSink::with_state`], for the shell. Closing the
    /// window used to clone the whole `AppState` to read a single enum out of
    /// `lobby.join`: a few megabytes at a realistic catalogue size, to answer
    /// "is a game running".
    ///
    /// The closure runs under the read lock, so it must copy out what it needs
    /// and must not block or do IO.
    pub fn with_state<T>(&self, read: impl FnOnce(&AppState) -> T) -> T {
        let state = read_state(&self.state, &self.revision);
        read(&state)
    }

    /// Whether the last online game's replay is still being written or
    /// uploaded, which goes on for up to a minute after the game itself has
    /// ended. For the shell, which can exit by itself once a game ends and
    /// must not cut the upload short.
    pub fn replay_upload_pending(&self) -> bool {
        self.process.replay_upload_pending()
    }

    /// Includes offline games, lessons and tutorials, which have no lobby join.
    pub fn game_is_focused(&self) -> bool {
        self.process.game_is_focused()
    }
    pub fn focus_game(&self) -> Result<(), String> {
        self.process.focus_game()
    }
    pub fn request_game_attention(&self) {
        self.process.request_game_attention();
    }

    pub fn game_running(&self) -> bool {
        self.process.game_running()
    }

    /// A completed lesson has not finished reading or saving its result yet.
    pub fn lesson_result_pending(&self) -> bool {
        self.lesson_results
            .load(std::sync::atomic::Ordering::SeqCst)
            != 0
    }

    /// Delete the generated maps nobody asked to keep, for the shell to call
    /// as the client exits (#720). The Java client does the same on exit
    /// (`MapGeneratorService.destroy`); this one only ever deleted them from
    /// the Maps tab's clean-up button, so a generated map stayed on disk for
    /// good unless somebody went and pressed it.
    ///
    /// Spared as by that button: favourites, and the maps on the keep list.
    /// Merge saved and live protections so a pending settings write cannot
    /// lose a favourite. An unreadable file or a running game skips deletion.
    pub async fn sweep_generated_maps(&self) -> Result<usize, String> {
        let _protection = self.generated_map_protection.acquire().await;
        if self.process.game_running() {
            return Ok(0);
        }
        crate::services::map_generator::clean_up_generated_maps(
            self.settings.as_ref(),
            self.map_generator.as_ref(),
            || {
                self.with_state(|state| {
                    crate::services::map_generator::protected_generated_maps(&state.settings)
                })
            },
        )
        .await
    }
}

impl AppLoop {
    /// Drive the loop until all command senders are dropped.
    ///
    /// Each command is handled on its own task so a slow effect (e.g. an
    /// interactive login) never blocks the processing of other commands. Ordering
    /// of *state* changes is still well-defined: every mutation goes through the
    /// single [`EventSink::emit`] chokepoint.
    pub async fn run(self) {
        let ctx = Arc::new(self.ctx);
        services::lifecycle::spawn(ctx.clone(), self.sink.clone());

        // Discord Rich Presence is the one feature no command drives: the
        // status mirrors state, so it observes the event stream instead. It
        // owns its own tasks and never blocks this loop.
        services::discord::spawn(ctx.clone(), self.sink.clone());

        // The web client, likewise: connected while the player allows it and
        // is signed in, and closed when either stops being true.
        services::web_link::spawn(ctx.clone(), self.sink.clone());

        // Likewise state-driven: a socket that dropped while the user is still
        // signed in should come back without them asking.
        services::reconnect::spawn(ctx.clone(), self.sink.clone());

        // And likewise: a calendar reminder is due at a moment, not in answer
        // to anything the user just did.
        services::events::spawn(ctx.clone(), self.sink.clone());
        services::tourney::spawn_draft_notifications(ctx.clone(), self.sink.clone());

        // And a channel goes live when it goes live. Starts no task at all on a
        // build whose Twitch credentials are absent, which is most of them.
        services::streams::spawn(ctx.clone(), self.sink.clone());

        // And a release is published while the client is running. The check at
        // startup is the one the settings load performs; this is the one that
        // reaches a client nobody has restarted since Friday.
        services::client_update::spawn(ctx.clone(), self.sink.clone());

        // And how big the state has grown, written to the log now and then:
        // see `census`.
        census::spawn(self.sink.clone());

        // And the training hub's recommendations follow what they are read
        // from: a sign-in, a finished replay scan, a game that just ended.
        services::training::spawn(ctx.clone(), self.sink.clone());

        // And a companion program started with a game is reported when the
        // launcher gets to it, not in answer to a command.
        services::companions::spawn(ctx.clone(), self.sink.clone());

        let sink = self.sink.clone();
        // Admitted here, synchronously, as the command leaves its queue: see
        // `CommandAdmission` for why the place is taken before the task starts.
        let handle = move |command: AppCommand, account: CancellationToken| {
            let ctx = ctx.clone();
            let sink = if matches!(command, AppCommand::Auth(_)) {
                sink.clone()
            } else {
                sink.with_account_token(account)
            };
            let admission = command_policy::policy(&command).admission;
            let turn = ctx.admission.admit(admission);
            let prepared = services::commands::prepare(command, &ctx, &sink);
            async move {
                let Some(mut turn) = turn else {
                    tracing::debug!("dropped a command whose kind is already running");
                    return;
                };
                turn.ready().await;
                command_policy::run_admitted(admission, turn, prepared.run(&ctx, &sink)).await;
            }
        };
        drive(
            self.cmd_rx,
            self.urgent_rx,
            self.order,
            PRODUCTION_LIMITS,
            handle,
        )
        .await;
    }
}

/// How many ordinary commands may wait in the queue. Once it is full,
/// [`App::dispatch`] waits and [`App::try_dispatch`] reports it.
const COMMAND_QUEUE: usize = 64;

/// The same, for cancellations. Small: these are single clicks.
const URGENT_QUEUE: usize = 16;

/// See [`drive`]. Not a tuning knob: it exists so a runaway dispatcher
/// cannot open a thousand sockets, and is far above any honest workload.
const MAX_CONCURRENT_COMMANDS: usize = 64;

/// Cancellations running at once. Each one only flips a flag or closes a
/// socket, so a handful is plenty; the ceiling exists so that even these
/// cannot pile up without bound.
const MAX_CONCURRENT_URGENT: usize = 8;

/// How much work [`drive`] lets run at once, per queue.
#[derive(Debug, Clone, Copy)]
struct Limits {
    ordinary: usize,
    urgent: usize,
}

const PRODUCTION_LIMITS: Limits = Limits {
    ordinary: MAX_CONCURRENT_COMMANDS,
    urgent: MAX_CONCURRENT_URGENT,
};

/// Whether a command waits in the priority queue. The lane is part of the
/// command's policy: see [`command_policy::Lane`].
fn is_urgent(command: &AppCommand) -> bool {
    command_policy::policy(command).lane == Lane::Priority
}

/// Run commands from both queues until the ordinary one closes.
///
/// A permit is taken *before* a command leaves its queue, not inside the task
/// that runs it. Taking it inside the task bounded how many ran but not how
/// many waited: the loop kept draining the bounded channel into an unbounded
/// pile of spawned tasks, each parked on the semaphore, so the channel's
/// backpressure never reached the caller. Now a saturated pool leaves commands
/// in the channel, the channel fills, and `dispatch` waits.
///
/// Urgent commands are checked first and draw on their own permits, so they
/// are never stuck behind a full ordinary pool or a full ordinary queue.
/// That lets a release overtake its own start, so a start the user has since
/// called off is dropped here rather than run (see [`ReleaseOrder`]).
async fn drive<H, F>(
    mut ordinary: mpsc::Receiver<QueuedCommand>,
    mut urgent: mpsc::Receiver<QueuedCommand>,
    order: Arc<ReleaseOrder>,
    limits: Limits,
    handle: H,
) where
    H: Fn(AppCommand, CancellationToken) -> F,
    F: std::future::Future<Output = ()> + Send + 'static,
{
    let ordinary_permits = Arc::new(Semaphore::new(limits.ordinary));
    let urgent_permits = Arc::new(Semaphore::new(limits.urgent));
    let running = Running::default();
    let mut ordinary_permit: Option<OwnedSemaphorePermit> = None;
    let mut urgent_permit: Option<OwnedSemaphorePermit> = None;
    let mut urgent_open = true;

    loop {
        tokio::select! {
            biased;
            acquired = urgent_permits.clone().acquire_owned(),
                if urgent_open && urgent_permit.is_none() =>
            {
                urgent_permit = Some(acquired.expect("the urgent semaphore is never closed"));
            }
            queued = urgent.recv(), if urgent_open && urgent_permit.is_some() => match queued {
                Some(queued) => spawn_command(queued, urgent_permit.take(), &handle, &running),
                None => urgent_open = false,
            },
            acquired = ordinary_permits.clone().acquire_owned(), if ordinary_permit.is_none() => {
                ordinary_permit = Some(acquired.expect("the command semaphore is never closed"));
            }
            queued = ordinary.recv(), if ordinary_permit.is_some() => match queued {
                Some(queued) if order.superseded(&queued.command, queued.seq) => {
                    // Keep the permit for the next command, and still answer
                    // anyone waiting on this one: it is finished, by not running.
                    tracing::debug!(seq = queued.seq, "dropped a start that a later release called off");
                    if let Some(completion) = queued.completion {
                        let _ = completion.send(());
                    }
                }
                Some(queued) => spawn_command(queued, ordinary_permit.take(), &handle, &running),
                None => break,
            },
        }
    }
}

/// How late a command may start before it is logged. A click is a command, so
/// half a second of waiting is already a client that ignored somebody.
const LATE_START: std::time::Duration = std::time::Duration::from_millis(500);

/// The commands running now: a short name and when each started.
///
/// Only read when a command starts late, to say what it waited behind. A tab
/// that would not change for ten seconds left nothing in the log to say why;
/// this names the work that held every slot.
#[derive(Default, Clone)]
struct Running(Arc<std::sync::Mutex<RunningCommands>>);

#[derive(Default)]
struct RunningCommands {
    next: u64,
    commands: std::collections::HashMap<u64, (String, std::time::Instant)>,
}

impl Running {
    fn lock(&self) -> std::sync::MutexGuard<'_, RunningCommands> {
        lock_runtime(&self.0, "running command registry")
    }

    /// Record a command as running until the returned entry is dropped.
    ///
    /// An entry rather than a `finish` call after the work: a command that
    /// panicked skipped that call, and stayed listed as running for the rest of
    /// the session in every late-start warning after it.
    fn start(&self, name: String) -> RunningEntry {
        let mut running = self.lock();
        running.next += 1;
        let id = running.next;
        running
            .commands
            .insert(id, (name, std::time::Instant::now()));
        RunningEntry {
            running: self.clone(),
            id,
        }
    }

    /// The longest-running few, as "Maps::LoadVault 12.3s".
    fn longest(&self, limit: usize) -> (usize, Vec<String>) {
        let running = self.lock();
        let mut all: Vec<_> = running.commands.values().collect();
        all.sort_by_key(|(_, started)| *started);
        let listed = all
            .iter()
            .take(limit)
            .map(|(name, started)| format!("{name} {:.1}s", started.elapsed().as_secs_f32()))
            .collect();
        (all.len(), listed)
    }
}

/// One command's place in [`Running`], removed when the command's task ends,
/// whether it returned or unwound.
struct RunningEntry {
    running: Running,
    id: u64,
}

impl Drop for RunningEntry {
    fn drop(&mut self) {
        self.running.lock().commands.remove(&self.id);
    }
}

/// A command's slice and variant, as "Nav::SelectReplaysSection", without its
/// payload.
fn command_name(command: &AppCommand) -> String {
    variant_name(command)
}

/// A command's or event's slice and variant, as "Lobby::GamesUpdated",
/// without its payload. Read from the `Debug` text, cut off after a few dozen
/// characters so a value carrying a picture or a whole catalogue costs no more
/// to name than one that does not.
fn variant_name(value: &impl std::fmt::Debug) -> String {
    struct Capped(String);
    impl std::fmt::Write for Capped {
        fn write_str(&mut self, text: &str) -> std::fmt::Result {
            let room = 96usize.saturating_sub(self.0.len());
            self.0.extend(text.chars().take(room));
            if self.0.len() >= 96 {
                Err(std::fmt::Error)
            } else {
                Ok(())
            }
        }
    }
    let mut text = Capped(String::new());
    let _ = std::fmt::write(&mut text, format_args!("{value:?}"));
    let text = text.0;
    let (slice, rest) = text.split_once('(').unwrap_or((text.as_str(), ""));
    let variant: String = rest
        .chars()
        .take_while(|c| c.is_alphanumeric() || *c == '_')
        .collect();
    if variant.is_empty() {
        slice.to_string()
    } else {
        format!("{slice}::{variant}")
    }
}

/// Run one command on its own task, holding `permit` until it finishes.
fn spawn_command<H, F>(
    queued: QueuedCommand,
    permit: Option<OwnedSemaphorePermit>,
    handle: &H,
    running: &Running,
) where
    H: Fn(AppCommand, CancellationToken) -> F,
    F: std::future::Future<Output = ()> + Send + 'static,
{
    let name = command_name(&queued.command);
    let waited = queued.queued_at.elapsed();
    if waited >= LATE_START {
        let (count, longest) = running.longest(12);
        tracing::warn!(
            command = %name,
            waited_seconds = waited.as_secs_f32(),
            running = count,
            ?longest,
            "a command waited for a free slot before it could start"
        );
    }
    let entry = running.start(name);
    let work = handle(queued.command, queued.account);
    let completion = queued.completion;
    tokio::spawn(async move {
        let _permit = permit;
        let _entry = entry;
        work.await;
        if let Some(completion) = completion {
            let _ = completion.send(());
        }
    });
}

/// Run a command from inside a service, under the same policy as one from the
/// webview: a single-flight command is dropped while its kind runs, and a
/// serial one waits its turn.
///
/// The way for one service to start another's command. Calling the other
/// service's `handle` directly walks past the policy table, which is how the
/// training tab's catalogue load used to start a second crawl beside the Maps
/// tab's own.
///
/// Boxed because it recurses: a command run here may itself run another.
pub(crate) fn run_command<'a>(
    command: AppCommand,
    ctx: &'a ServiceCtx,
    out: &'a EventSink,
) -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send + 'a>> {
    let admission = command_policy::policy(&command).admission;
    let turn = ctx.admission.admit(admission);
    let prepared = services::commands::prepare(command, ctx, out);
    Box::pin(async move {
        let Some(mut turn) = turn else {
            return;
        };
        turn.ready().await;
        command_policy::run_admitted(admission, turn, prepared.run(ctx, out)).await;
    })
}

/// Route a command to the owning service. One arm per slice (ARCHITECTURE.md §8).
pub(crate) async fn dispatch(cmd: AppCommand, ctx: &ServiceCtx, sink: &EventSink) {
    if sink
        .account_scope
        .as_ref()
        .is_some_and(CancellationToken::is_cancelled)
        && matches!(
            &cmd,
            AppCommand::Chat(_) | AppCommand::Notifications(_) | AppCommand::Lobby(_)
        )
        && !matches!(
            &cmd,
            AppCommand::Lobby(faf_domain::state::LobbyCommand::TerminateGame)
        )
    {
        return;
    }
    match cmd {
        AppCommand::Session(c) => services::session::handle(c, ctx, sink).await,
        AppCommand::Auth(c) => services::auth::handle(c, ctx, sink).await,
        AppCommand::Nav(c) => services::nav::handle(c, ctx, sink).await,
        AppCommand::Events(c) => services::events::handle(c, ctx, sink).await,
        AppCommand::Notifications(c) => services::notifications::handle(c, ctx, sink).await,
        AppCommand::Chat(c) => services::chat::handle(c, ctx, sink).await,
        AppCommand::Coop(c) => services::coop::handle(c, ctx, sink).await,
        AppCommand::Lobby(c) => services::lobby::handle(c, ctx, sink).await,
        AppCommand::Replays(c) => services::replays::handle(c, ctx, sink).await,
        AppCommand::Maps(c) => services::maps::handle(c, ctx, sink).await,
        AppCommand::MapGenerator(c) => services::map_generator::handle(c, ctx, sink).await,
        AppCommand::Mods(c) => services::mods::handle(c, ctx, sink).await,
        AppCommand::Leaderboard(c) => services::leaderboard::handle(c, ctx, sink).await,
        AppCommand::PlayerCard(c) => services::player_card::handle(c, ctx, sink).await,
        AppCommand::Reporting(c) => services::reporting::handle(c, ctx, sink).await,
        AppCommand::Clan(c) => services::clan::handle(c, ctx, sink).await,
        AppCommand::Reviews(c) => services::reviews::handle(c, ctx, sink).await,
        AppCommand::Tourney(c) => services::tourney::handle(c, ctx, sink).await,
        AppCommand::Guides(c) => services::guides::handle(c, ctx, sink).await,
        AppCommand::Training(c) => services::training::handle(c, ctx, sink).await,
        AppCommand::Tutorials(c) => services::tutorials::handle(c, ctx, sink).await,
        AppCommand::Changelog(c) => services::changelog::handle(c, ctx, sink).await,
        AppCommand::UnitHistory(c) => services::unit_history::handle(c, ctx, sink).await,
        AppCommand::Uploads(c) => services::uploads::handle(c, ctx, sink).await,
        AppCommand::GalacticWar(c) => services::galactic_war::handle(c, ctx, sink).await,
        AppCommand::LinuxRuntime(c) => services::linux_runtime::handle(c, ctx, sink).await,
        AppCommand::ClientUpdate(c) => services::client_update::handle(c, ctx, sink).await,
        AppCommand::Social(c) => services::social::handle(c, ctx, sink).await,
        AppCommand::Streams(c) => services::streams::handle(c, ctx, sink).await,
        AppCommand::Settings(c) => services::settings::handle(c, ctx, sink).await,
        AppCommand::Connectivity(c) => services::connectivity::handle(c, ctx, sink).await,
    }
}

#[cfg(test)]
mod tests {
    use faf_domain::state::{ConnectionStatus, SessionCommand, SessionEvent};

    use super::*;

    #[test]
    fn native_and_service_observers_share_events_across_mirror_subscription() {
        let (app, app_loop) = App::new("test", crate::infra::fake_ports());
        let sink = &app_loop.sink;
        let mut native = app.subscribe_shared();
        let mut service = sink.subscribe_shared();
        sink.emit(SessionEvent::Connecting);
        assert!(Arc::ptr_eq(
            &native.try_recv().unwrap(),
            &service.try_recv().unwrap()
        ));
        let (mut mirror, snapshot) = app.subscribe_versioned_with_snapshot();
        assert_eq!(snapshot.revision, 1);
        assert_eq!(snapshot.state.session.status, ConnectionStatus::Connecting);
        let mut plain = app.subscribe();
        sink.emit(SessionEvent::Connecting);
        let delivered = mirror.try_recv().unwrap();
        assert_eq!(delivered.revision, snapshot.revision + 1);
        assert!(delivered.update.is_some());
        assert_eq!(plain.try_recv().unwrap(), delivered.event);
        let shared = native.try_recv().unwrap();
        assert_eq!(*shared, delivered.event);
        assert!(Arc::ptr_eq(&shared, &service.try_recv().unwrap()));
        sink.emit(faf_domain::state::ChatEvent::Disconnected);
        let delta = mirror.try_recv().unwrap();
        assert_eq!(delta.revision, snapshot.revision + 2);
        assert!(delta.update.is_none());
        assert_eq!(plain.try_recv().unwrap(), delta.event);
        assert_eq!(*native.try_recv().unwrap(), delta.event);
        drop(mirror);
        sink.emit(SessionEvent::Connecting);
        assert_eq!(app.versioned_snapshot().revision, snapshot.revision + 3);
        assert_eq!(plain.try_recv().unwrap(), *native.try_recv().unwrap());
    }

    #[test]
    fn account_isolation_clears_activity_and_rejects_late_events() {
        use faf_domain::frontend::FrontendUpdate;
        use faf_domain::state::{
            AuthEvent, ChatEvent, ChatMessage, ChatMessageKind, NotificationKind, Player,
        };

        let (app, app_loop) = App::new("test", crate::infra::fake_ports());
        let sink = &app_loop.sink;
        sink.emit(AuthEvent::LoggedIn {
            player: Player::new(1, "First"),
        });
        let first = sink.scoped_to_account();
        let message = || ChatEvent::MessageReceived {
            channel: "Contact".into(),
            message: ChatMessage {
                id: "private".into(),
                sender: "Contact".into(),
                content: "private message".into(),
                timestamp: "2026-01-01T00:00:00Z".into(),
                kind: ChatMessageKind::Message,
                msgid: String::new(),
                reply_to: String::new(),
            },
        };
        let notify = |out: &EventSink| {
            services::notifications::add(
                out,
                NotificationKind::PrivateMessage,
                "Message from Contact",
                "private message",
                None,
            );
        };
        first.emit(message());
        notify(&first);
        first.emit(ChatEvent::Disconnected);
        first.emit(ChatEvent::Connected {
            username: "First".into(),
        });
        assert_eq!(
            app.with_state(|state| state.chat.channels[0].messages.len()),
            1
        );
        assert_eq!(app.with_state(|state| state.notifications.items.len()), 1);

        let (mut events, _) = app.subscribe_versioned_with_snapshot();
        sink.emit(AuthEvent::LoggedOut);
        let logout = events.try_recv().unwrap();
        let Some(FrontendUpdate::AccountSession(update)) = logout.update else {
            panic!("logout must reset the mirror in one update");
        };
        assert!(update.chat.channels.is_empty());
        assert!(update.chat.retained_histories.is_empty());
        assert!(update.notifications.items.is_empty());
        assert!(update.auth.player.is_none());

        sink.emit(AuthEvent::LoggedIn {
            player: Player::new(2, "Second"),
        });
        let before = app.versioned_snapshot().revision;
        first.emit(message());
        notify(&first);
        first.emit(AuthEvent::Banned {
            message: "late refusal".into(),
        });
        let after = app.versioned_snapshot();
        assert_eq!(
            after.revision, before,
            "stale events must not reach either stream"
        );
        assert_eq!(after.state.auth.player.unwrap().id, 2);
        assert!(after.state.chat.channels.is_empty());
        assert!(after.state.notifications.items.is_empty());

        let second = sink.scoped_to_account();
        second.emit(message());
        notify(&second);
        assert_eq!(
            app.with_state(|state| state.chat.channels[0].messages.len()),
            1
        );
        assert_eq!(app.with_state(|state| state.notifications.items.len()), 1);
    }

    #[tokio::test]
    async fn dispatch_reports_a_stopped_command_loop() {
        let (app, app_loop) = App::new("test", crate::infra::fake_ports());
        drop(app_loop);

        let error = app
            .dispatch(SessionCommand::Hello.into())
            .await
            .expect_err("a dropped receiver must be reported");

        assert!(error.contains("not running"));
    }

    #[test]
    fn try_dispatch_reports_queue_saturation() {
        let (app, _app_loop) = App::new("test", crate::infra::fake_ports());
        for _ in 0..64 {
            app.try_dispatch(SessionCommand::Hello.into())
                .expect("the configured queue capacity should accept this command");
        }

        let error = app
            .try_dispatch(SessionCommand::Hello.into())
            .expect_err("the next command must observe a full queue");

        assert!(error.contains("full"));

        // A cancellation still gets through: it has a queue of its own.
        app.try_dispatch(faf_domain::state::LobbyCommand::CancelJoin.into())
            .expect("a cancellation must not wait behind a full ordinary queue");
    }

    #[tokio::test]
    async fn replay_open_waits_for_capacity_before_navigating() {
        use faf_domain::state::{ReplayCommand, SocialCommand, Tab};

        let (app, app_loop) = App::new("test", crate::infra::fake_ports());
        while app
            .try_dispatch(
                SocialCommand::LookUpLogin {
                    login: String::new(),
                }
                .into(),
            )
            .is_ok()
        {}
        let opening = app.dispatch_and_wait(
            ReplayCommand::OpenFile {
                path: "fixture.fafreplay".into(),
            }
            .into(),
        );
        tokio::pin!(opening);
        assert!(futures_util::poll!(&mut opening).is_pending());
        assert_ne!(app.snapshot().nav.active_tab, Tab::Replays);

        let task = tokio::spawn(app_loop.run());
        tokio::time::timeout(std::time::Duration::from_secs(2), opening)
            .await
            .expect("the replay open reached the core")
            .unwrap();
        assert_eq!(app.snapshot().nav.active_tab, Tab::Replays);
        task.abort();
    }

    #[tokio::test]
    async fn a_command_that_panics_is_no_longer_listed_as_running() {
        let running = Running::default();
        let (completion, finished) = oneshot::channel();
        let queued = QueuedCommand {
            command: faf_domain::state::MapsCommand::LoadVault.into(),
            account: CancellationToken::new(),
            completion: Some(completion),
            seq: 1,
            queued_at: std::time::Instant::now(),
        };
        let panicking = |_: AppCommand, _: CancellationToken| async {
            panic!("simulated command panic");
        };

        spawn_command(queued, None, &panicking, &running);

        assert!(
            finished.await.is_err(),
            "a panicked command never reports completion"
        );
        assert_eq!(running.longest(10), (0, Vec::new()));
    }

    #[test]
    fn a_command_is_named_by_slice_and_variant_without_its_payload() {
        assert_eq!(
            command_name(&faf_domain::state::MapsCommand::LoadVault.into()),
            "Maps::LoadVault"
        );
        let named = command_name(
            &faf_domain::state::LobbyCommand::Join {
                id: 42,
                password: Some("secret".into()),
                replace_mods: false,
            }
            .into(),
        );
        assert_eq!(named, "Lobby::Join");
    }

    #[test]
    fn an_event_is_named_the_same_way() {
        let event: AppEvent = faf_domain::state::MapsEvent::VaultLoading.into();
        assert_eq!(variant_name(&event), "Maps::VaultLoading");
    }

    #[test]
    fn only_the_releasing_half_of_a_command_pair_is_urgent() {
        use faf_domain::state::LobbyCommand;

        assert!(is_urgent(&LobbyCommand::CancelJoin.into()));
        assert!(is_urgent(&LobbyCommand::Disconnect.into()));
        assert!(is_urgent(
            &LobbyCommand::Matchmake {
                queue_name: "ladder1v1".into(),
                start: false,
            }
            .into()
        ));
        assert!(!is_urgent(
            &LobbyCommand::Matchmake {
                queue_name: "ladder1v1".into(),
                start: true,
            }
            .into()
        ));
        assert!(!is_urgent(&SessionCommand::Hello.into()));
        // A tab click never waits behind work it is leaving.
        assert!(is_urgent(
            &faf_domain::state::NavCommand::SelectReplaysSection {
                section: faf_domain::state::ReplaysSection::Online,
            }
            .into()
        ));
    }

    /// Saturated work leaves later commands in the channel instead of piling
    /// up as parked tasks, and a cancellation still runs past it.
    #[tokio::test]
    async fn a_saturated_pool_backs_up_into_the_channel_but_not_over_cancellations() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::time::Duration;

        use faf_domain::state::LobbyCommand;

        let (ordinary_tx, ordinary_rx) = mpsc::channel::<QueuedCommand>(2);
        let (urgent_tx, urgent_rx) = mpsc::channel::<QueuedCommand>(2);
        let started = Arc::new(AtomicUsize::new(0));
        let gate = Arc::new(Semaphore::new(0));

        let handle = {
            let started = started.clone();
            let gate = gate.clone();
            move |command: AppCommand, _account: CancellationToken| {
                let started = started.clone();
                let gate = gate.clone();
                async move {
                    if !is_urgent(&command) {
                        started.fetch_add(1, Ordering::SeqCst);
                        // Held until the test opens the gate: saturated work.
                        let _ = gate.acquire().await;
                    }
                }
            }
        };
        let limits = Limits {
            ordinary: 2,
            urgent: 1,
        };
        let driver = tokio::spawn(drive(
            ordinary_rx,
            urgent_rx,
            Arc::new(ReleaseOrder::default()),
            limits,
            handle,
        ));

        let queued = |command: AppCommand| QueuedCommand {
            queued_at: std::time::Instant::now(),
            account: CancellationToken::new(),
            command,
            completion: None,
            seq: 0,
        };
        // Two run, two more wait in the channel, which is then full.
        for _ in 0..4 {
            ordinary_tx
                .send(queued(SessionCommand::Hello.into()))
                .await
                .expect("the loop is running");
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert_eq!(
            started.load(Ordering::SeqCst),
            2,
            "only the permitted two run"
        );
        assert!(
            matches!(
                ordinary_tx.try_send(queued(SessionCommand::Hello.into())),
                Err(mpsc::error::TrySendError::Full(_))
            ),
            "waiting work stays in the bounded channel"
        );

        let (completion, finished) = oneshot::channel();
        urgent_tx
            .send(QueuedCommand {
                queued_at: std::time::Instant::now(),
                account: CancellationToken::new(),
                command: LobbyCommand::CancelJoin.into(),
                completion: Some(completion),
                seq: 0,
            })
            .await
            .expect("the loop is running");
        tokio::time::timeout(Duration::from_secs(5), finished)
            .await
            .expect("a cancellation runs while the pool is saturated")
            .expect("the cancellation completed");

        // Releasing the work lets the queued commands through.
        gate.add_permits(16);
        drop(ordinary_tx);
        drop(urgent_tx);
        tokio::time::timeout(Duration::from_secs(5), driver)
            .await
            .expect("the loop ends once its queues close")
            .expect("the loop did not panic");
        // The last two were spawned before the loop ended; give them a moment
        // to start.
        tokio::time::timeout(Duration::from_secs(5), async {
            while started.load(Ordering::SeqCst) < 4 {
                tokio::task::yield_now().await;
            }
        })
        .await
        .expect("the queued commands ran once the pool freed up");
    }

    /// "Play" then "Stop" while the pool is busy: the stop overtakes the start
    /// in its own queue, so the start must not run afterwards and requeue the
    /// player. A start sent after the stop still runs.
    #[tokio::test]
    async fn a_start_overtaken_by_its_release_is_dropped() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::time::Duration;

        use faf_domain::state::LobbyCommand;

        let order = Arc::new(ReleaseOrder::default());
        let matchmake = |start: bool| -> AppCommand {
            LobbyCommand::Matchmake {
                queue_name: "ladder1v1".into(),
                start,
            }
            .into()
        };
        let queued = |command: AppCommand, completion| QueuedCommand {
            queued_at: std::time::Instant::now(),
            account: CancellationToken::new(),
            seq: order.stamp(&command),
            command,
            completion,
        };

        let (ordinary_tx, ordinary_rx) = mpsc::channel::<QueuedCommand>(4);
        let (urgent_tx, urgent_rx) = mpsc::channel::<QueuedCommand>(4);
        let starts = Arc::new(AtomicUsize::new(0));
        let gate = Arc::new(tokio::sync::Semaphore::new(0));
        let handle = {
            let (starts, gate) = (starts.clone(), gate.clone());
            move |command: AppCommand, _account: CancellationToken| {
                let (starts, gate) = (starts.clone(), gate.clone());
                async move {
                    match command {
                        AppCommand::Session(_) => drop(gate.acquire().await),
                        AppCommand::Lobby(LobbyCommand::Matchmake { start: true, .. }) => {
                            starts.fetch_add(1, Ordering::SeqCst);
                        }
                        _ => {}
                    }
                }
            }
        };
        let limits = Limits {
            ordinary: 1,
            urgent: 1,
        };
        let driver = tokio::spawn(drive(ordinary_rx, urgent_rx, order.clone(), limits, handle));

        // The only ordinary permit is busy, so "Play" waits in the queue.
        ordinary_tx
            .send(queued(SessionCommand::Hello.into(), None))
            .await
            .unwrap();
        let (played, play_done) = oneshot::channel();
        ordinary_tx
            .send(queued(matchmake(true), Some(played)))
            .await
            .unwrap();
        // "Stop" overtakes it.
        urgent_tx
            .send(queued(matchmake(false), None))
            .await
            .unwrap();
        tokio::time::sleep(Duration::from_millis(50)).await;

        gate.add_permits(1);
        tokio::time::timeout(Duration::from_secs(5), play_done)
            .await
            .expect("the dropped start still answers its caller")
            .unwrap();
        assert_eq!(
            starts.load(Ordering::SeqCst),
            0,
            "the overtaken start never ran"
        );

        // Pressing Play again afterwards is a new start and runs.
        let (replayed, replay_done) = oneshot::channel();
        ordinary_tx
            .send(queued(matchmake(true), Some(replayed)))
            .await
            .unwrap();
        tokio::time::timeout(Duration::from_secs(5), replay_done)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            starts.load(Ordering::SeqCst),
            1,
            "a start sent after the stop runs"
        );

        drop(ordinary_tx);
        drop(urgent_tx);
        tokio::time::timeout(Duration::from_secs(5), driver)
            .await
            .unwrap()
            .unwrap();
    }

    /// A cancel admitted on the priority lane while its start still waits
    /// behind a saturated ordinary lane: the start must not run after it, and
    /// a start sent after the cancel still runs. Each command is routed by its
    /// own policy, so a start or cancel in the wrong lane fails here too.
    async fn assert_a_start_overtaken_by_its_cancel_is_dropped(
        start: AppCommand,
        cancel: AppCommand,
    ) {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::time::Duration;

        assert!(!is_urgent(&start), "{start:?} waits in the ordinary lane");
        assert!(is_urgent(&cancel), "{cancel:?} takes the priority lane");

        let order = Arc::new(ReleaseOrder::default());
        let queued = |command: AppCommand, completion| QueuedCommand {
            queued_at: std::time::Instant::now(),
            account: CancellationToken::new(),
            seq: order.stamp(&command),
            command,
            completion,
        };
        let (ordinary_tx, ordinary_rx) = mpsc::channel::<QueuedCommand>(4);
        let (urgent_tx, urgent_rx) = mpsc::channel::<QueuedCommand>(4);
        let starts = Arc::new(AtomicUsize::new(0));
        let gate = Arc::new(Semaphore::new(0));
        let handle = {
            let (starts, gate) = (starts.clone(), gate.clone());
            move |command: AppCommand, _account: CancellationToken| {
                let (starts, gate) = (starts.clone(), gate.clone());
                async move {
                    match command {
                        // The work holding the only ordinary slot.
                        AppCommand::Session(_) => drop(gate.acquire().await),
                        command if !is_urgent(&command) => {
                            starts.fetch_add(1, Ordering::SeqCst);
                        }
                        _ => {}
                    }
                }
            }
        };
        let limits = Limits {
            ordinary: 1,
            urgent: 1,
        };
        let driver = tokio::spawn(drive(ordinary_rx, urgent_rx, order.clone(), limits, handle));

        ordinary_tx
            .send(queued(SessionCommand::Hello.into(), None))
            .await
            .unwrap();
        let (started, start_done) = oneshot::channel();
        ordinary_tx
            .send(queued(start.clone(), Some(started)))
            .await
            .unwrap();
        let (cancelled, cancel_done) = oneshot::channel();
        urgent_tx
            .send(queued(cancel, Some(cancelled)))
            .await
            .unwrap();
        tokio::time::timeout(Duration::from_secs(5), cancel_done)
            .await
            .expect("the cancel runs while its start waits behind saturated work")
            .unwrap();

        gate.add_permits(1);
        tokio::time::timeout(Duration::from_secs(5), start_done)
            .await
            .expect("the dropped start still answers its caller")
            .unwrap();
        assert_eq!(
            starts.load(Ordering::SeqCst),
            0,
            "{start:?} ran after the cancel that overtook it"
        );

        let (restarted, restart_done) = oneshot::channel();
        ordinary_tx
            .send(queued(start.clone(), Some(restarted)))
            .await
            .unwrap();
        tokio::time::timeout(Duration::from_secs(5), restart_done)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            starts.load(Ordering::SeqCst),
            1,
            "{start:?} sent after the cancel runs"
        );

        drop(ordinary_tx);
        drop(urgent_tx);
        tokio::time::timeout(Duration::from_secs(5), driver)
            .await
            .unwrap()
            .unwrap();
    }

    #[tokio::test]
    async fn a_map_catalogue_load_overtaken_by_its_cancel_is_dropped() {
        use faf_domain::state::MapsCommand;
        assert_a_start_overtaken_by_its_cancel_is_dropped(
            MapsCommand::LoadVault.into(),
            MapsCommand::CancelVaultLoad.into(),
        )
        .await;
    }

    /// The load and "Check for updates" share the catalogue's one
    /// cancellation, so the cancel drops either.
    #[tokio::test]
    async fn a_mod_catalogue_load_or_check_overtaken_by_its_cancel_is_dropped() {
        use faf_domain::state::ModsCommand;
        for start in [ModsCommand::LoadVault, ModsCommand::ReloadVault] {
            assert_a_start_overtaken_by_its_cancel_is_dropped(
                start.into(),
                ModsCommand::CancelVaultLoad.into(),
            )
            .await;
        }
    }

    #[tokio::test]
    async fn a_lesson_launch_overtaken_by_its_cancel_is_dropped() {
        use faf_domain::state::TrainingCommand;
        assert_a_start_overtaken_by_its_cancel_is_dropped(
            TrainingCommand::LaunchLesson {
                resource_id: "lesson-1".into(),
            }
            .into(),
            TrainingCommand::CancelLessonLaunch.into(),
        )
        .await;
    }

    #[tokio::test]
    async fn a_tutorial_launch_overtaken_by_its_cancel_is_dropped() {
        use faf_domain::state::TutorialsCommand;
        assert_a_start_overtaken_by_its_cancel_is_dropped(
            TutorialsCommand::Launch { tutorial_id: 7 }.into(),
            TutorialsCommand::CancelLaunch.into(),
        )
        .await;
    }

    #[tokio::test]
    async fn an_offline_game_launch_overtaken_by_its_cancel_is_dropped() {
        use faf_domain::state::AuthCommand;
        assert_a_start_overtaken_by_its_cancel_is_dropped(
            AuthCommand::LaunchOfflineGame.into(),
            AuthCommand::CancelOfflineGame.into(),
        )
        .await;
    }

    /// Play installs first when it has to, so the install's cancel drops a
    /// queued Play as well as a queued Install.
    #[tokio::test]
    async fn a_galactic_war_install_or_play_overtaken_by_its_cancel_is_dropped() {
        use faf_domain::state::GalacticWarCommand;
        for start in [GalacticWarCommand::Install, GalacticWarCommand::Play] {
            assert_a_start_overtaken_by_its_cancel_is_dropped(
                start.into(),
                GalacticWarCommand::CancelInstall.into(),
            )
            .await;
        }
    }

    #[tokio::test]
    async fn a_linux_runtime_setup_overtaken_by_its_cancel_is_dropped() {
        use faf_domain::state::LinuxRuntimeCommand;
        assert_a_start_overtaken_by_its_cancel_is_dropped(
            LinuxRuntimeCommand::Prepare.into(),
            LinuxRuntimeCommand::Cancel.into(),
        )
        .await;
    }

    /// A lesson and a tutorial take turns in one game slot, but each has a
    /// cancel of its own: one never drops the other's queued launch.
    #[test]
    fn a_launch_cancel_drops_only_its_own_kind_of_launch() {
        use faf_domain::state::{TrainingCommand, TutorialsCommand};

        let order = ReleaseOrder::default();
        let lesson: AppCommand = TrainingCommand::LaunchLesson {
            resource_id: "lesson-1".into(),
        }
        .into();
        let tutorial: AppCommand = TutorialsCommand::Launch { tutorial_id: 7 }.into();
        let (lesson_seq, tutorial_seq) = (order.stamp(&lesson), order.stamp(&tutorial));
        order.stamp(&TutorialsCommand::CancelLaunch.into());
        assert!(order.superseded(&tutorial, tutorial_seq));
        assert!(
            !order.superseded(&lesson, lesson_seq),
            "a tutorial's cancel left a lesson's launch alone"
        );
        order.stamp(&TrainingCommand::CancelLessonLaunch.into());
        assert!(order.superseded(&lesson, lesson_seq));
    }

    #[test]
    fn releases_only_cancel_starts_of_the_same_pair() {
        use faf_domain::state::LobbyCommand;

        let matchmake = |queue: &str, start: bool| -> AppCommand {
            LobbyCommand::Matchmake {
                queue_name: queue.into(),
                start,
            }
            .into()
        };
        let order = ReleaseOrder::default();
        let start_a = matchmake("ladder1v1", true);
        let start_b = matchmake("tmm2v2", true);
        let (seq_a, seq_b) = (order.stamp(&start_a), order.stamp(&start_b));
        order.stamp(&matchmake("ladder1v1", false));
        assert!(order.superseded(&start_a, seq_a));
        assert!(
            !order.superseded(&start_b, seq_b),
            "another queue's start is untouched"
        );
        assert!(
            !order.superseded(&SessionCommand::Hello.into(), 0),
            "unpaired commands always run"
        );
    }

    #[test]
    fn an_older_release_cannot_overwrite_a_newer_release_for_the_same_pair() {
        use faf_domain::state::MapsCommand;

        let order = ReleaseOrder::default();
        let start = MapsCommand::LoadVault.into();
        order.record_release(Pair::MapVault, 3);
        order.record_release(Pair::MapVault, 1);

        assert!(order.superseded(&start, 2));
        assert!(!order.superseded(&start, 4));
    }

    #[tokio::test]
    async fn details_cancelled_before_their_first_poll_never_read_or_settle() {
        use faf_domain::state::ReplayCommand;
        let (_, app_loop) = App::new("test", crate::infra::fake_ports());
        let ctx = &app_loop.ctx;
        let sink = &app_loop.sink;
        let first = services::replays::begin_details(7, None, Some(1), ctx, sink);
        let second = services::replays::begin_details(7, None, Some(2), ctx, sink);
        services::replays::run_details(first, ctx, sink).await;
        assert_eq!(
            sink.snapshot().replays.details_loading,
            Some("uid:7".into())
        );
        assert!(sink.snapshot().replays.replay_details.is_empty());
        services::replays::handle(
            ReplayCommand::CancelReads {
                uid: 7,
                local_path: None,
                request_id: Some(2),
            },
            ctx,
            sink,
        )
        .await;
        services::replays::run_details(second, ctx, sink).await;
        assert_eq!(sink.snapshot().replays.details_loading, None);
        assert!(sink.snapshot().replays.replay_details.is_empty());
        assert!(sink.snapshot().replays.details_error.is_none());
    }

    #[tokio::test]
    async fn analysis_cancelled_before_its_first_poll_never_reads_or_settles() {
        use faf_domain::state::ReplayCommand;
        let (_, app_loop) = App::new("test", crate::infra::fake_ports());
        let ctx = &app_loop.ctx;
        let sink = &app_loop.sink;
        let first = services::replays::begin_analysis(7, None, Some(1), ctx, sink).unwrap();
        let second = services::replays::begin_analysis(7, None, Some(2), ctx, sink).unwrap();
        services::replays::run_analysis(first, ctx, sink).await;
        assert_eq!(
            sink.snapshot().replays.analysis_loading,
            Some("uid:7".into())
        );
        assert!(sink.snapshot().replays.analysis_error.is_none());
        services::replays::handle(
            ReplayCommand::CancelReads {
                uid: 7,
                local_path: None,
                request_id: Some(2),
            },
            ctx,
            sink,
        )
        .await;
        services::replays::run_analysis(second, ctx, sink).await;
        assert_eq!(sink.snapshot().replays.analysis_loading, None);
        assert!(sink.snapshot().replays.analysis.is_none());
        assert!(sink.snapshot().replays.analysis_error.is_none());
    }

    #[tokio::test]
    async fn queued_analysis_respects_its_own_close_and_newer_request() {
        use faf_domain::state::ReplayCommand;
        for analysis in [true, false] {
            let order = ReleaseOrder::default();
            let load = |id| {
                AppCommand::Replays(if analysis {
                    ReplayCommand::LoadAnalysis {
                        uid: 7,
                        local_path: None,
                        request_id: Some(id),
                    }
                } else {
                    ReplayCommand::LoadDetails {
                        uid: 7,
                        local_path: None,
                        request_id: Some(id),
                    }
                })
            };
            let cancel = |id| {
                AppCommand::Replays(ReplayCommand::CancelReads {
                    uid: 7,
                    local_path: None,
                    request_id: Some(id),
                })
            };
            let first = load(1);
            let seq = order.stamp(&first);
            order.stamp(&cancel(1));
            assert!(
                order.superseded(&first, seq),
                "closing before admission prevents a start"
            );
            let second = load(2);
            let second_seq = order.stamp(&second);
            order.stamp(&cancel(1));
            assert!(
                !order.superseded(&second, second_seq),
                "an older panel cannot close its replacement"
            );
            order.stamp(&load(3));
            assert!(
                order.superseded(&second, second_seq),
                "a newer request supersedes queued work too"
            );
            let fourth = load(4);
            let fourth_seq = order.stamp(&fourth);
            order.stamp(&AppCommand::Replays(ReplayCommand::CancelReads {
                uid: 7,
                local_path: None,
                request_id: None,
            }));
            assert!(
                order.superseded(&fourth, fourth_seq),
                "unscoped cancellation remains compatible"
            );
            assert!(
                order.released.lock().unwrap().is_empty(),
                "read owners do not grow the release map"
            );
        }
    }

    #[tokio::test]
    async fn snapshot_subscription_draws_an_exact_event_boundary() {
        let (app, app_loop) = App::new("test", crate::infra::fake_ports());
        app_loop.sink.emit(SessionEvent::Connecting);

        let (mut events, snapshot) = app.subscribe_with_snapshot();
        assert_eq!(snapshot.session.status, ConnectionStatus::Connecting);

        app_loop.sink.emit(SessionEvent::BackendReady {
            version: "1.2.3".into(),
            offline_auth: false,
        });
        assert!(matches!(
            events.recv().await,
            Ok(AppEvent::Session(SessionEvent::BackendReady { version, .. })) if version == "1.2.3"
        ));
    }

    #[tokio::test]
    async fn revisioned_snapshot_deduplicates_earlier_events() {
        let (app, app_loop) = App::new("test", crate::infra::fake_ports());
        let (mut events, initial) = app.subscribe_versioned_with_snapshot();
        assert_eq!(initial.revision, 0);

        app_loop.sink.emit(SessionEvent::Connecting);
        let event = events.recv().await.expect("versioned event");
        assert_eq!(event.revision, 1);

        let snapshot = app.versioned_snapshot();
        assert_eq!(snapshot.revision, event.revision);
        assert_eq!(snapshot.state.session.status, ConnectionStatus::Connecting);
    }

    #[tokio::test]
    async fn window_replacements_capture_the_state_at_their_own_revision() {
        use faf_domain::frontend::FrontendUpdate;
        let (app, app_loop) = App::new("test", crate::infra::fake_ports());
        let (mut events, _) = app.subscribe_versioned_with_snapshot();
        app_loop.sink.emit(SessionEvent::Connecting);
        app_loop.sink.emit(SessionEvent::BackendReady {
            version: "1.2.3".into(),
            offline_auth: true,
        });
        let first = events.recv().await.unwrap();
        let second = events.recv().await.unwrap();
        assert_eq!(second.revision, first.revision + 1);
        let Some(FrontendUpdate::Session(first_state)) = first.update else {
            panic!("first replacement")
        };
        let Some(FrontendUpdate::Session(second_state)) = second.update else {
            panic!("second replacement")
        };
        assert_eq!(first_state.status, ConnectionStatus::Connecting);
        assert_eq!(second_state.status, ConnectionStatus::Connected);
        assert_eq!(second_state.backend_version, "1.2.3");
        assert!(second_state.offline_auth);
        assert!(!first_state.offline_auth);
    }

    #[tokio::test]
    async fn marking_notifications_read_in_bulk_sends_one_window_update() {
        use faf_domain::frontend::FrontendUpdate;
        use faf_domain::state::{
            ClientNotification, NotificationCommand, NotificationEvent, NotificationKind,
        };

        let (app, app_loop) = App::new("test", crate::infra::fake_ports());
        let ids: Vec<_> = (0..50).map(|index| format!("notice-{index}")).collect();
        // The newest arrival evicts one of the IDs captured by the bell.
        for id in ids.iter().map(String::as_str).chain(["arrived-later"]) {
            app_loop.sink.emit(NotificationEvent::Added {
                notification: ClientNotification {
                    id: id.into(),
                    kind: NotificationKind::Mention,
                    title: "Mention".into(),
                    body: "A message".into(),
                    created_at: "2026-01-01T00:00:00Z".into(),
                    read: false,
                    action: None,
                    text: None,
                },
            });
        }
        let (mut events, before) = app.subscribe_versioned_with_snapshot();
        tokio::spawn(app_loop.run());

        app.dispatch_and_wait(NotificationCommand::MarkReadMany { ids }.into())
            .await
            .expect("bulk read completes");

        let update = events.try_recv().expect("one window update");
        assert_eq!(update.revision, before.revision + 1);
        let Some(FrontendUpdate::Notifications(state)) = update.update else {
            panic!("expected an authoritative notification replacement");
        };
        assert_eq!(state.items.len(), 50);
        assert_eq!(state.items[0].id, "arrived-later");
        assert!(!state.items[0].read);
        assert!(state.items[1..].iter().all(|item| item.read));
        assert!(matches!(
            events.try_recv(),
            Err(broadcast::error::TryRecvError::Empty)
        ));
    }

    #[tokio::test]
    async fn dispatch_and_wait_observes_the_completed_service_effect() {
        let (app, app_loop) = App::new("test", crate::infra::fake_ports());
        tokio::spawn(app_loop.run());

        app.dispatch_and_wait(SessionCommand::Hello.into())
            .await
            .expect("command completes");

        assert_eq!(app.snapshot().session.status, ConnectionStatus::Connected);
    }
}

#[cfg(test)]
mod client_update_tests;

#[cfg(test)]
mod poison_tests;

#[cfg(test)]
mod lifecycle_tests;
