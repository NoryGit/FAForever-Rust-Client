//! What closing the client does while a game runs, ported from
//! `src-tauri/src/exit.rs`.
//!
//! The window's close button and the tray's Quit both come here. Outside a
//! game they exit. During one, closing takes the lobby connection, the ICE
//! adapter and the replay relay down with it, so the game loses its
//! connectivity; what happens instead is the player's choice
//! (`GeneralPreferences::keep_running_during_game`, Settings, General):
//!
//! - on (the default): the window is hidden, everything keeps running, and the
//!   client exits by itself once the game has ended and its replay is
//!   uploaded, unless it was brought back (tray, second start) meanwhile;
//! - off: the client asks first, with the web client's warning
//!   (`shell.exitGuard.*`). The tray's Quit asks too.
//!
//! Every exit, however it comes, deletes the generated maps nobody kept, as
//! the Tauri shell does.

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use gpui_kit::*;

use crate::core::Core;
use crate::i18n::t;

/// The least the client stays up after the game ends: the server is still
/// being told how it ended.
const MIN_GRACE: Duration = Duration::from_secs(3);
/// The most it waits for the replay after the game ends (the recorder gives
/// the upload a minute, retries included).
const MAX_GRACE: Duration = Duration::from_secs(75);
const POLL: Duration = Duration::from_secs(1);
/// The most the exit waits for the generated maps to be deleted.
const SWEEP_LIMIT: Duration = Duration::from_secs(5);

/// Set while the client is hidden, waiting for its game to end.
static WAITING: AtomicBool = AtomicBool::new(false);

/// Where a request to close came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Origin {
    /// The window's close button.
    Window,
    /// The tray's Quit.
    #[cfg(windows)]
    Tray,
}

/// What a request to close the client comes to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Decision {
    /// Exit now: no game is running.
    Exit,
    /// Hide and exit once the game has ended.
    Hide,
    /// Ask first: a game is running and the setting is off, or the client is
    /// already waiting and was told to quit again.
    Ask,
}

/// The rule, apart from the window and the tray it acts on.
fn decide(in_game: bool, keep_running_during_game: bool, already_waiting: bool) -> Decision {
    match (in_game, keep_running_during_game && !already_waiting) {
        (false, _) => Decision::Exit,
        (true, true) => Decision::Hide,
        (true, false) => Decision::Ask,
    }
}

/// Whether the client should exit now, given how long ago the game ended.
fn may_exit(since_game_ended: Duration, replay_pending: bool) -> bool {
    since_game_ended >= MIN_GRACE && (!replay_pending || since_game_ended >= MAX_GRACE)
}

/// Quit from the Windows tray when the close policy permits it.
#[cfg(windows)]
pub fn request_close(core: &Entity<Core>, origin: Origin, cx: &mut App) {
    let close = decide_close(core, origin, cx);
    if close {
        cx.quit();
    }
}

/// The close button's hook: `true` lets the window close (and the client
/// exit), `false` keeps it.
pub fn on_window_close(core: &Entity<Core>, cx: &mut App) -> bool {
    let close = decide_close(core, Origin::Window, cx);
    if close {
        cx.quit();
    }
    close
}

fn decide_close(core: &Entity<Core>, origin: Origin, cx: &mut App) -> bool {
    let (in_game, keep_running) = {
        let core = core.read(cx);
        (
            core.game_active(),
            core.read(|state| state.settings.general.keep_running_during_game),
        )
    };
    match decide(in_game, keep_running, WAITING.load(Ordering::SeqCst)) {
        Decision::Exit => true,
        Decision::Hide => {
            WAITING.store(true, Ordering::SeqCst);
            set_windows_visible(cx, false);
            crate::tray::set_waiting(true);
            tracing::info!(?origin, "closed during a game: hidden until the game ends");
            false
        }
        Decision::Ask => {
            ask(cx);
            false
        }
    }
}

/// The web client's warning, as a dialog in front of the window.
fn ask(cx: &mut App) {
    // A hidden window cannot show a dialog: bring it back first, which also
    // means it no longer waits for the game (it was told to quit again).
    restore(cx);
    let title = t("shell.exitGuard.title");
    let body = t("shell.exitGuard.body");
    let close = t("shell.exitGuard.closeAnyway");
    let keep = t("shell.exitGuard.keepOpen");
    let Some(window) = cx.windows().into_iter().next() else {
        return;
    };
    let answer = window.update(cx, |_, window, cx| {
        window.prompt(
            PromptLevel::Warning,
            &title,
            Some(&body),
            &[close.as_str(), keep.as_str()],
            cx,
        )
    });
    let Ok(answer) = answer else {
        return;
    };
    cx.spawn(async move |cx| {
        if let Ok(0) = answer.await {
            tracing::info!("closed during a game, confirmed in the dialog");
            cx.update(|cx| cx.quit());
        }
    })
    .detach();
}

/// Show the window again. A client hidden until its game ends stays open after
/// it instead: coming back is changing one's mind.
pub fn restore(cx: &mut App) {
    if WAITING.swap(false, Ordering::SeqCst) {
        crate::tray::set_waiting(false);
        tracing::info!("brought back: staying open after the game");
    }
    set_windows_visible(cx, true);
}

/// Hide or show the client's windows. GPUI has no per-window hide, so this
/// goes to the platform: on Windows `ShowWindow` on the native handle; on
/// other platforms a hide minimises instead.
fn set_windows_visible(cx: &mut App, visible: bool) {
    for window in cx.windows() {
        let _ = window.update(cx, |_, window, _| {
            #[cfg(windows)]
            native_show(window, visible);
            #[cfg(not(windows))]
            if !visible {
                window.minimize_window();
            }
            if visible {
                window.activate_window();
            }
        });
    }
    if visible {
        cx.activate(true);
    }
}

#[cfg(windows)]
fn native_show(window: &Window, visible: bool) {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::{ShowWindow, SW_HIDE, SW_RESTORE, SW_SHOW};

    let Ok(handle) = HasWindowHandle::window_handle(window) else {
        return;
    };
    let RawWindowHandle::Win32(handle) = handle.as_raw() else {
        return;
    };
    let hwnd = HWND(handle.hwnd.get() as _);
    // Safety: the handle belongs to a live window of this process, and these
    // calls only change its visibility.
    unsafe {
        if visible {
            let _ = ShowWindow(hwnd, SW_SHOW);
            if window.is_minimized_state() {
                let _ = ShowWindow(hwnd, SW_RESTORE);
            }
        } else {
            let _ = ShowWindow(hwnd, SW_HIDE);
        }
    }
}

#[cfg(windows)]
trait MinimizedState {
    fn is_minimized_state(&self) -> bool;
}

#[cfg(windows)]
impl MinimizedState for Window {
    /// Whether the window is minimised, from its native handle.
    fn is_minimized_state(&self) -> bool {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        use windows::Win32::Foundation::HWND;
        use windows::Win32::UI::WindowsAndMessaging::IsIconic;
        let Ok(handle) = HasWindowHandle::window_handle(self) else {
            return false;
        };
        let RawWindowHandle::Win32(handle) = handle.as_raw() else {
            return false;
        };
        // Safety: a read-only query on a live window of this process.
        unsafe { IsIconic(HWND(handle.hwnd.get() as _)).as_bool() }
    }
}

/// Exit once the game a hidden client waits on has ended and its replay is up,
/// and delete the generated maps nobody kept at every exit.
pub fn watch(core: Entity<Core>, cx: &mut App) {
    let sweep_core = core.clone();
    cx.on_app_quit(move |cx| {
        // App-wide so this also runs if the Changelog view was released.
        crate::views::changelog::flush_filters(&sweep_core, cx);
        crate::local_save::finish(cx);
        let sweep = sweep_core.read(cx).sweep_generated_maps();
        let executor = cx.background_executor().clone();
        // The sweep uses Tokio's file functions, so it runs on a Tokio
        // runtime of its own thread rather than on GPUI's executor.
        let (sender, swept) = tokio::sync::oneshot::channel();
        std::thread::spawn(move || {
            let result = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .map_err(|error| error.to_string())
                .and_then(|runtime| runtime.block_on(sweep));
            let _ = sender.send(result);
        });
        async move {
            let timeout = executor.timer(SWEEP_LIMIT);
            let sweep = async move {
                swept
                    .await
                    .unwrap_or_else(|_| Err("the sweep stopped".into()))
            };
            match futures_select(sweep, timeout).await {
                Some(Ok(0)) => {}
                Some(Ok(count)) => tracing::info!(count, "removed generated maps on exit"),
                Some(Err(reason)) => tracing::warn!(%reason, "kept the generated maps on exit"),
                None => tracing::warn!("gave up removing generated maps on exit"),
            }
        }
    })
    .detach();

    cx.spawn(async move |cx| {
        let mut ended: Option<Instant> = None;
        loop {
            cx.background_executor().timer(POLL).await;
            let (waiting, in_game, replay_pending) = cx.update(|cx| {
                let core = core.read(cx);
                (
                    WAITING.load(Ordering::SeqCst),
                    core.game_active(),
                    core.replay_upload_pending(),
                )
            });
            if !waiting || in_game {
                ended = None;
                continue;
            }
            let since = *ended.get_or_insert_with(Instant::now);
            if may_exit(since.elapsed(), replay_pending) {
                tracing::info!(
                    waited_seconds = since.elapsed().as_secs(),
                    replay_pending,
                    "the game has ended: exiting as asked"
                );
                cx.update(|cx| cx.quit());
                return;
            }
        }
    })
    .detach();
}

/// The first of two futures to finish: `Some` with the work's result, or
/// `None` when the timer ran out first.
async fn futures_select<T>(
    work: impl std::future::Future<Output = T>,
    timer: impl std::future::Future<Output = ()>,
) -> Option<T> {
    use std::pin::pin;
    use std::task::Poll;
    let mut work = pin!(work);
    let mut timer = pin!(timer);
    std::future::poll_fn(move |context| {
        if let Poll::Ready(value) = work.as_mut().poll(context) {
            return Poll::Ready(Some(value));
        }
        if timer.as_mut().poll(context).is_ready() {
            return Poll::Ready(None);
        }
        Poll::Pending
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    // `gpui_kit::*` brings GPUI's own `test` attribute; the standard one is meant.
    use std::prelude::rust_2021::test;

    #[test]
    fn outside_a_game_closing_exits_whatever_the_setting() {
        assert_eq!(decide(false, true, false), Decision::Exit);
        assert_eq!(decide(false, false, false), Decision::Exit);
    }

    #[test]
    fn during_a_game_it_hides_or_asks() {
        assert_eq!(decide(true, true, false), Decision::Hide);
        assert_eq!(decide(true, false, false), Decision::Ask);
    }

    #[test]
    fn quitting_again_while_waiting_asks_rather_than_hiding_again() {
        assert_eq!(decide(true, true, true), Decision::Ask);
    }

    #[test]
    fn exits_after_the_replay_is_up_and_never_before_the_minimum() {
        assert!(!may_exit(Duration::ZERO, false));
        assert!(may_exit(MIN_GRACE, false));
        // Still uploading: stays, up to the cap.
        assert!(!may_exit(Duration::from_secs(30), true));
        assert!(may_exit(MAX_GRACE, true));
    }
}
