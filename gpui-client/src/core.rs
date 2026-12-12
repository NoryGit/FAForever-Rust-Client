//! The client core, started the way the Tauri shell starts it.
//!
//! `faf-app` stays the single source of truth: views read `AppState` through
//! [`Core::read`] and change it only by dispatching commands. A background task
//! turns the core's event stream into [`StateChanged`] notifications on the
//! GPUI side, naming the slices that changed, so a view refreshes only when
//! something it shows did.

use std::collections::BTreeSet;
use std::sync::Arc;

use faf_app::App as CoreApp;
use faf_domain::state::{AppState, AuthCommand, SessionCommand, SettingsCommand};
use faf_domain::{AppCommand, AppEvent};
use gpui_kit::*;
use tokio::sync::broadcast::error::RecvError;
use tokio::sync::mpsc;

/// The parts of `AppState` a view can ask to be told about: one per
/// `AppEvent` variant, so a view never needs this file changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Slice {
    Session,
    Auth,
    Nav,
    Notifications,
    Chat,
    Clan,
    Coop,
    Lobby,
    Replays,
    Maps,
    MapGenerator,
    Mods,
    Leaderboard,
    PlayerCard,
    Reporting,
    Reviews,
    Social,
    Streams,
    Tourney,
    Training,
    Tutorials,
    Changelog,
    UnitHistory,
    Events,
    Uploads,
    GalacticWar,
    LinuxRuntime,
    Guides,
    ClientUpdate,
    Install,
    Settings,
    Connectivity,
    /// The event stream fell behind; every view should refresh.
    All,
}

/// Exhaustive on purpose: a new `AppEvent` variant does not compile until it
/// has a slice here.
fn slice_of(event: &AppEvent) -> Slice {
    match event {
        AppEvent::Session(_) => Slice::Session,
        AppEvent::Auth(_) => Slice::Auth,
        AppEvent::Nav(_) => Slice::Nav,
        AppEvent::Notifications(_) => Slice::Notifications,
        AppEvent::Chat(_) => Slice::Chat,
        AppEvent::Clan(_) => Slice::Clan,
        AppEvent::Coop(_) => Slice::Coop,
        AppEvent::Lobby(_) => Slice::Lobby,
        AppEvent::Replays(_) => Slice::Replays,
        AppEvent::Maps(_) => Slice::Maps,
        AppEvent::MapGenerator(_) => Slice::MapGenerator,
        AppEvent::Mods(_) => Slice::Mods,
        AppEvent::Leaderboard(_) => Slice::Leaderboard,
        AppEvent::PlayerCard(_) => Slice::PlayerCard,
        AppEvent::Reporting(_) => Slice::Reporting,
        AppEvent::Reviews(_) => Slice::Reviews,
        AppEvent::Social(_) => Slice::Social,
        AppEvent::Streams(_) => Slice::Streams,
        AppEvent::Tourney(_) => Slice::Tourney,
        AppEvent::Training(_) => Slice::Training,
        AppEvent::Tutorials(_) => Slice::Tutorials,
        AppEvent::Changelog(_) => Slice::Changelog,
        AppEvent::UnitHistory(_) => Slice::UnitHistory,
        AppEvent::Events(_) => Slice::Events,
        AppEvent::Uploads(_) => Slice::Uploads,
        AppEvent::GalacticWar(_) => Slice::GalacticWar,
        AppEvent::LinuxRuntime(_) => Slice::LinuxRuntime,
        AppEvent::Guides(_) => Slice::Guides,
        AppEvent::ClientUpdate(_) => Slice::ClientUpdate,
        AppEvent::Install(_) => Slice::Install,
        AppEvent::Settings(_) => Slice::Settings,
        AppEvent::Connectivity(_) => Slice::Connectivity,
    }
}

/// Emitted by [`Core`] once per batch of backend events.
pub struct StateChanged(pub BTreeSet<Slice>);

impl StateChanged {
    pub fn touches(&self, slice: Slice) -> bool {
        self.0.contains(&slice) || self.0.contains(&Slice::All)
    }
}

/// The changes a hidden view has not drawn yet. It holds every slice it is
/// told about and gives them back once, as one [`StateChanged`], when the
/// view is shown, so the view's own handler stays the only list of the
/// slices it reads.
#[derive(Default)]
pub struct HeldChanges(BTreeSet<Slice>);

impl HeldChanges {
    pub fn hold(&mut self, event: &StateChanged) {
        self.0.extend(event.0.iter().copied());
    }

    /// Whether a held change touched `slice`.
    pub fn touches(&self, slice: Slice) -> bool {
        self.0.contains(&slice) || self.0.contains(&Slice::All)
    }

    /// Everything held since the last call, or `None` when nothing changed.
    pub fn take(&mut self) -> Option<StateChanged> {
        (!self.0.is_empty()).then(|| StateChanged(std::mem::take(&mut self.0)))
    }
}

/// The GPUI-side handle on the core. One per process, held as an entity so
/// views can subscribe to [`StateChanged`].
pub struct Core {
    app: Arc<CoreApp>,
    delivery_errors: mpsc::UnboundedSender<String>,
    startup_in_progress: bool,
    startup_error: Option<String>,
    _bridge: Task<()>,
    _delivery_bridge: Task<()>,
}

impl EventEmitter<StateChanged> for Core {}

pub struct CommandDeliveryFailed(pub String);
impl EventEmitter<CommandDeliveryFailed> for Core {}

pub struct StartupChanged;
impl EventEmitter<StartupChanged> for Core {}

impl Core {
    /// Read from the authoritative state. Copy out what you need; do not hold
    /// the closure open or do IO in it, every emitter waits for it.
    pub fn read<T>(&self, read: impl FnOnce(&AppState) -> T) -> T {
        self.app.with_state(read)
    }

    /// Send a command. Results come back as state changes, never as a value.
    pub fn dispatch(&self, command: impl Into<AppCommand>) {
        if let Err(reason) = self.app.try_dispatch(command.into()) {
            tracing::warn!(%reason, "command not dispatched");
            let _ = self.delivery_errors.send(reason);
        }
    }

    /// Send a command and finish once its service effect has, as the web
    /// client's `settle` does: for a repeated read that must not overlap the
    /// last one. The result still comes back as state changes.
    pub fn dispatch_and_wait(
        &self,
        command: impl Into<AppCommand>,
    ) -> impl std::future::Future<Output = Result<(), String>> + 'static {
        let command = command.into();
        self.dispatch_prepared(move |_| Some(command))
    }

    /// Build a queued patch from current state when its turn arrives, after
    /// preceding writes have completed. Release the read lock before dispatch.
    pub fn dispatch_from_state_and_wait(
        &self,
        build: impl FnOnce(&AppState) -> Option<AppCommand> + Send + 'static,
    ) -> impl std::future::Future<Output = Result<(), String>> + Send + 'static {
        self.dispatch_prepared(move |app| app.with_state(build))
    }

    fn dispatch_prepared(
        &self,
        build: impl FnOnce(&CoreApp) -> Option<AppCommand> + Send + 'static,
    ) -> impl std::future::Future<Output = Result<(), String>> + Send + 'static {
        let app = self.app.clone();
        let delivery_errors = self.delivery_errors.clone();
        async move {
            let Some(command) = build(&app) else {
                return Ok(());
            };
            let result = app.dispatch_and_wait(command).await;
            if let Err(reason) = &result {
                let _ = delivery_errors.send(reason.clone());
            }
            result
        }
    }

    pub fn startup_error(&self) -> Option<&str> {
        self.startup_error.as_deref()
    }

    pub fn retry_startup(&mut self, cx: &mut Context<Self>) {
        if self.startup_in_progress {
            return;
        }
        self.startup_in_progress = true;
        self.startup_error = None;
        cx.emit(StartupChanged);
        let app = self.app.clone();
        cx.spawn(async move |this, cx| {
            let result = bootstrap(&app).await;
            let _ = this.update(cx, |core, cx| {
                core.startup_in_progress = false;
                core.startup_error = result.err();
                cx.emit(StartupChanged);
            });
        })
        .detach();
    }

    /// Whether the running game's window is in front (`App::game_is_focused`).
    pub fn game_is_focused(&self) -> bool {
        self.app.game_is_focused()
    }

    /// Bring the running game's window to the front (`App::focus_game`).
    pub fn focus_game(&self) -> Result<(), String> {
        self.app.focus_game()
    }

    /// Flash the running game's taskbar entry (`App::request_game_attention`).
    pub fn request_game_attention(&self) {
        self.app.request_game_attention();
    }

    /// Whether a game, an offline game or a lesson still needs the client: what
    /// closing during a game protects (`exit.rs`).
    pub fn game_active(&self) -> bool {
        self.app
            .with_state(|state| matches!(state.lobby.join, faf_domain::state::JoinState::InGame))
            || self.app.game_running()
            || self.app.lesson_result_pending()
    }

    /// Whether the last game's replay is still being uploaded.
    pub fn replay_upload_pending(&self) -> bool {
        self.app.replay_upload_pending()
    }

    /// Delete the generated maps nobody kept, at exit (`App::sweep_generated_maps`).
    pub fn sweep_generated_maps(
        &self,
    ) -> impl std::future::Future<Output = Result<usize, String>> + 'static {
        let app = self.app.clone();
        async move { app.sweep_generated_maps().await }
    }
}

/// The tokio runtime the core runs on. Kept alive for the life of the process.
pub struct Runtime(#[allow(dead_code)] tokio::runtime::Runtime);

async fn bootstrap(app: &CoreApp) -> Result<(), String> {
    // Load persisted settings before restoring the session and announcing readiness.
    app.dispatch_and_wait(SettingsCommand::Load.into()).await?;
    app.try_dispatch(AuthCommand::Restore.into())?;
    app.dispatch_and_wait(SessionCommand::Hello.into()).await
}

/// Start the core and its event bridge. Call once, from inside `Application::run`.
pub fn start(cx: &mut gpui_kit::App) -> (Entity<Core>, Runtime) {
    // Same selection as the Tauri shell: the real services by default,
    // `FAF_FAKE_AUTH=1` for a fully offline session. Updates come from the
    // same releases, but from this client's own beta installers.
    faf_app::infra::offer_native_beta_installers();
    start_with_ports(faf_app::infra::ports_from_env, cx)
}

fn start_with_ports(
    ports: impl FnOnce() -> faf_app::Ports,
    cx: &mut gpui_kit::App,
) -> (Entity<Core>, Runtime) {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .thread_name("faf-core")
        .build()
        .expect("start the tokio runtime");
    let _entered = runtime.enter();

    let (app, app_loop) = CoreApp::new(env!("CARGO_PKG_VERSION"), ports());
    let app = Arc::new(app);
    runtime.spawn(app_loop.run());

    let (tx, mut rx) = mpsc::unbounded_channel::<Slice>();
    let mut events = app.subscribe_shared();
    runtime.spawn(async move {
        loop {
            let slice = match events.recv().await {
                Ok(event) => slice_of(&event),
                Err(RecvError::Lagged(_)) => Slice::All,
                Err(RecvError::Closed) => break,
            };
            if tx.send(slice).is_err() {
                break;
            }
        }
    });

    let (delivery_errors, mut errors) = mpsc::unbounded_channel::<String>();
    let core = cx.new(|cx: &mut Context<Core>| {
        // Every queued event is folded into one notification per wake-up.
        let bridge = cx.spawn(async move |this, cx| {
            while let Some(first) = rx.recv().await {
                let mut changed = BTreeSet::from([first]);
                while let Ok(next) = rx.try_recv() {
                    changed.insert(next);
                }
                if this
                    .update(cx, |_, cx| cx.emit(StateChanged(changed)))
                    .is_err()
                {
                    break;
                }
            }
        });
        let delivery_bridge = cx.spawn(async move |this, cx| {
            while let Some(mut reason) = errors.recv().await {
                while let Ok(next) = errors.try_recv() {
                    reason = next;
                }
                if this
                    .update(cx, |_, cx| cx.emit(CommandDeliveryFailed(reason)))
                    .is_err()
                {
                    break;
                }
            }
        });
        Core {
            app,
            delivery_errors,
            startup_in_progress: false,
            startup_error: None,
            _bridge: bridge,
            _delivery_bridge: delivery_bridge,
        }
    });
    core.update(cx, Core::retry_startup);
    drop(_entered);
    (core, Runtime(runtime))
}

#[cfg(test)]
mod tests {
    use super::*;
    use faf_domain::state::ConnectionStatus;
    use std::prelude::rust_2021::test;

    #[tokio::test]
    async fn bootstrap_publishes_readiness_or_reports_a_delivery_failure() {
        let (app, app_loop) = CoreApp::new("0.0.0", faf_app::infra::fake_ports());
        let task = tokio::spawn(app_loop.run());
        bootstrap(&app).await.expect("bootstrap");
        assert_eq!(
            app.with_state(|state| state.session.status),
            ConnectionStatus::Connected
        );
        task.abort();
        let _ = task.await;
        assert!(bootstrap(&app).await.is_err());
    }

    #[test]
    fn held_changes_collect_until_taken_once() {
        let mut held = HeldChanges::default();
        assert!(held.take().is_none());
        held.hold(&StateChanged([Slice::Lobby].into()));
        held.hold(&StateChanged([Slice::Settings].into()));
        assert!(held.touches(Slice::Lobby));
        assert!(!held.touches(Slice::Maps));
        let taken = held.take().expect("held changes");
        assert!(taken.touches(Slice::Lobby) && taken.touches(Slice::Settings));
        assert!(!held.touches(Slice::Lobby));
        assert!(held.take().is_none());
        // A full refresh counts as a change to every slice.
        held.hold(&StateChanged([Slice::All].into()));
        assert!(held.touches(Slice::Maps));
    }

    #[test]
    #[ignore = "opens a desktop window for manual checks with in-memory services"]
    fn offline_native_smoke() {
        gpui_kit::application()
            .with_assets(gpui_kit::assets::Assets)
            .run(|cx| {
                gpui_kit::init(cx);
                crate::theme::Tokens::load("forgeDark").install(cx);
                let (core, runtime) = start_with_ports(faf_app::infra::fake_ports, cx);
                let bounds = Bounds::centered(None, size(px(1280.), px(800.)), cx);
                let (window, _) = gpui_kit::open_window(
                    WindowOptions {
                        window_bounds: Some(WindowBounds::Windowed(bounds)),
                        titlebar: Some(TitlebarOptions {
                            title: Some("FAForever offline smoke".into()),
                            ..Default::default()
                        }),
                        ..Default::default()
                    },
                    cx,
                    |window, cx| cx.new(|cx| crate::shell::Shell::new(core, window, cx)),
                )
                .expect("open offline window");
                let _ = window.update(cx, |_, window, cx| {
                    window.on_window_should_close(cx, |_, cx| {
                        cx.quit();
                        true
                    });
                });
                cx.spawn(async move |cx| {
                    let _runtime = runtime;
                    cx.background_executor()
                        .timer(std::time::Duration::from_secs(240))
                        .await;
                    cx.update(|cx| cx.quit());
                })
                .detach();
                cx.activate(true);
            });
    }
}
