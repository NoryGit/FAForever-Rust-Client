//! The typed bridge and the narrowly scoped OS integrations the webview may
//! invoke. Reached from `ui/src/ipc/client.ts` (the domain commands) and
//! `ui/src/ipc/native.ts` (everything else); nothing else calls these.
//!
//! Three kinds live here, and the boundary between them is the point:
//!
//! * [`dispatch`], [`dispatch_and_wait`] and [`snapshot`] are the *only*
//!   way state moves across the boundary (ARCHITECTURE.md §1).
//!   The two dispatches pass [`admit`] first, which refuses a path the player
//!   did not pick (see `picked_paths`).
//! * The folder, log and sound commands are desktop plumbing with no state.
//! * [`webview_engine`], [`exit_app`] and [`page_ready`] are facts about, and
//!   control over, the shell process itself.

use faf_domain::native::{MapAnalysis, MarkedMapPreview, UnitIconNames};
use faf_domain::AppCommand;
use faf_ipc::shell::{LogPreview, VersionedSnapshot, WebviewEngine};
use tauri::Manager;
use tauri_plugin_opener::OpenerExt;

use crate::picked_paths::{admit, PickedPaths};
use crate::Core;

pub(crate) fn log_directory(
    kind: &str,
    app: &tauri::AppHandle,
) -> Result<std::path::PathBuf, String> {
    match kind {
        "game" => faf_app::infra::game_logs::directory(),
        // The ICE adapters' own logs, opened from the connectivity check:
        // the same folder the adapters are told to write to.
        "ice" => Ok(faf_app::infra::ice_java::log_directory()),
        "client" => app
            .path()
            .app_log_dir()
            .map_err(|error| format!("could not resolve client logs: {error}")),
        _ => Err("unknown log category".into()),
    }
}

#[tauri::command]
pub(crate) fn open_log_folder(kind: String, app: tauri::AppHandle) -> Result<(), String> {
    let directory = log_directory(&kind, &app)?;
    std::fs::create_dir_all(&directory)
        .map_err(|error| format!("could not create diagnostics folder: {error}"))?;
    app.opener()
        .open_path(directory.to_string_lossy().into_owned(), None::<String>)
        .map_err(|error| format!("could not open diagnostics folder: {error}"))
}

/// Open one of the client's own folders in the system file manager.
///
/// `gamePrefs` resolves to a file, so it is revealed in its parent rather than
/// handed to `open_path`, which would ask the OS to *launch* it.
#[tauri::command]
pub(crate) fn open_client_folder(kind: String, app: tauri::AppHandle) -> Result<(), String> {
    let path = faf_app::infra::client_folder(&kind)?;
    if kind == "gamePrefs" {
        return app
            .opener()
            .reveal_item_in_dir(&path)
            .map_err(|error| format!("could not reveal {}: {error}", path.display()));
    }
    // Created on demand: several of these only exist once the client has
    // written something, and "the folder is missing" is a worse answer than an
    // empty folder.
    std::fs::create_dir_all(&path)
        .map_err(|error| format!("could not create {}: {error}", path.display()))?;
    app.opener()
        .open_path(path.to_string_lossy().into_owned(), None::<String>)
        .map_err(|error| format!("could not open {}: {error}", path.display()))
}

/// Where one of the client's own folders is, as a path a file dialog can open.
///
/// The same resolution as [`open_client_folder`], returned rather than
/// revealed, so a picker can start somewhere useful instead of wherever the
/// operating system last left it. Created on demand for the same reason: a
/// dialog pointed at a directory that does not exist yet falls back to the
/// default, which is the behaviour this exists to avoid.
#[tauri::command]
pub(crate) async fn client_folder_path(kind: String) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let path = faf_app::infra::client_folder(&kind)?;
        std::fs::create_dir_all(&path)
            .map_err(|error| format!("could not create {}: {error}", path.display()))?;
        Ok(path.to_string_lossy().into_owned())
    })
    .await
    .map_err(|_| "file worker stopped".to_string())?
}

/// Copy a picked sound file into the client's own sounds directory.
///
/// Returns the name it was stored under, which is what goes in the settings.
/// It is not always the name that was picked: see `import_sound` for why a
/// collision gets a suffix rather than overwriting.
#[tauri::command]
pub(crate) async fn import_notification_sound(
    path: String,
    picked: tauri::State<'_, PickedPaths>,
) -> Result<String, String> {
    picked.require(&path)?;
    tauri::async_runtime::spawn_blocking(move || {
        faf_app::infra::notification_sounds::import_sound(std::path::Path::new(&path))
    })
    .await
    .map_err(|_| "file worker stopped".to_string())?
}

/// The sounds the player has added, by name.
#[tauri::command]
pub(crate) async fn list_notification_sounds() -> Result<Vec<String>, String> {
    tauri::async_runtime::spawn_blocking(faf_app::infra::notification_sounds::list_sounds)
        .await
        .map_err(|_| "file worker stopped".to_string())?
}

/// One stored sound, as bytes the webview can decode.
///
/// Read here rather than handed over as a file:// URL: the webview's asset
/// protocol would need the whole data directory opened up to reach one file,
/// and this is a couple of hundred kilobytes read once and cached by the page.
///
/// Handed over as raw bytes, an `ArrayBuffer` on the page, for the reason
/// [`read_background_image`] gives: as a `Vec<u8>` it went through JSON as an
/// array of numbers, about four characters a byte.
#[tauri::command]
pub(crate) async fn read_notification_sound(name: String) -> Result<tauri::ipc::Response, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let path = faf_app::infra::notification_sounds::sound_path(&name)?;
        std::fs::read(&path)
            .map(tauri::ipc::Response::new)
            .map_err(|error| format!("could not read {}: {error}", path.display()))
    })
    .await
    .map_err(|_| "file worker stopped".to_string())?
}

/// Copy a picked picture in as the interface's background (#439). Returns the
/// name it was stored under, which is what goes in the settings.
#[tauri::command]
pub(crate) async fn import_background_image(
    path: String,
    picked: tauri::State<'_, PickedPaths>,
) -> Result<String, String> {
    picked.require(&path)?;
    tauri::async_runtime::spawn_blocking(move || {
        faf_app::infra::backgrounds::import_background(std::path::Path::new(&path))
    })
    .await
    .map_err(|_| "file worker stopped".to_string())?
}

/// The stored background's bytes, read here for the same reason the sounds
/// are: see [`read_notification_sound`].
///
/// Handed over as raw bytes, an `ArrayBuffer` on the page. A `Vec<u8>` goes
/// through JSON as an array of numbers, about four characters a byte, so a
/// 20 MB picture became some 80 MB of JSON to build and parse on every start.
#[tauri::command]
pub(crate) async fn read_background_image(name: String) -> Result<tauri::ipc::Response, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let path = faf_app::infra::backgrounds::background_path(&name)?;
        std::fs::read(&path)
            .map(tauri::ipc::Response::new)
            .map_err(|error| format!("could not read {}: {error}", path.display()))
    })
    .await
    .map_err(|_| "file worker stopped".to_string())?
}

/// An installed map's clean picture and where its mass, hydros and spawns are,
/// for the large map preview to draw FAF's icons on (see `infra::map_markers`).
///
/// Asked for by one open dialog at a time, so a plain request rather than a
/// command and a cache in the shared state. Off the async workers, since it
/// reads three files and encodes a PNG.
#[tauri::command]
pub(crate) async fn read_marked_map_preview(
    folder_name: String,
) -> Result<MarkedMapPreview, String> {
    tauri::async_runtime::spawn_blocking(move || {
        faf_app::infra::map_markers::marked_map_preview(&folder_name)
    })
    .await
    .map_err(|error| format!("could not read the map: {error}"))?
}

#[tauri::command]
pub(crate) fn open_version_folder(name: String, app: tauri::AppHandle) -> Result<(), String> {
    let cache_root = faf_app::infra::cache_dir()?;
    let sanitized = faf_app::infra::sanitize_folder_name(&name);
    let version_dir = cache_root.join("versions").join(&sanitized);
    let target = if version_dir.is_dir() {
        version_dir
    } else {
        cache_root.join("game_files")
    };
    std::fs::create_dir_all(&target)
        .map_err(|error| format!("could not create {}: {error}", target.display()))?;
    app.opener()
        .open_path(target.to_string_lossy().into_owned(), None::<String>)
        .map_err(|error| format!("could not open {}: {error}", target.display()))
}

/// Open one installed map's or mod's own folder in the file browser (#643).
///
/// `kind` is `maps` or `mods`. The folder is resolved, and the name checked,
/// by `infra::installed_content_folder`, so only a folder directly inside the
/// client's maps or mods directory is ever opened.
#[tauri::command]
pub(crate) async fn open_installed_folder(
    kind: String,
    folder_name: String,
    app: tauri::AppHandle,
) -> Result<(), String> {
    let path = tauri::async_runtime::spawn_blocking(move || {
        faf_app::infra::installed_content_folder(&kind, &folder_name)
    })
    .await
    .map_err(|_| "file worker stopped".to_string())??;
    app.opener()
        .open_path(path.to_string_lossy().into_owned(), None::<String>)
        .map_err(|error| format!("could not open {}: {error}", path.display()))
}

#[tauri::command]
pub(crate) async fn reveal_replay(path: String, app: tauri::AppHandle) -> Result<(), String> {
    // Never looked at when it names another machine (`picked_paths`).
    if crate::picked_paths::names_another_machine(&path) {
        return Err("only replays in the replay folder can be shown".into());
    }
    let path =
        faf_app::infra::replay::validated_local_replay_path(std::path::Path::new(&path)).await?;
    app.opener()
        .reveal_item_in_dir(path)
        .map_err(|error| format!("could not reveal replay: {error}"))
}

#[tauri::command]
pub(crate) async fn read_latest_log(
    kind: String,
    app: tauri::AppHandle,
) -> Result<Option<LogPreview>, String> {
    let directory = log_directory(&kind, &app)?;
    tauri::async_runtime::spawn_blocking(move || read_log_preview(&directory))
        .await
        .map_err(|_| "log worker stopped".to_string())?
}

fn read_log_preview(directory: &std::path::Path) -> Result<Option<LogPreview>, String> {
    let Some(path) = std::fs::read_dir(directory)
        .ok()
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|extension| extension == "log"))
        .max_by_key(|path| {
            path.metadata()
                .and_then(|metadata| metadata.modified())
                .ok()
        })
    else {
        return Ok(None);
    };
    let (content, issues) = faf_app::infra::game_logs::analyzed_tail(&path, 512 * 1024)?;
    Ok(Some(LogPreview {
        file_name: path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("diagnostic.log")
            .to_string(),
        content,
        issues,
    }))
}

#[tauri::command]
pub(crate) async fn dispatch(
    command: AppCommand,
    core: tauri::State<'_, Core>,
    picked: tauri::State<'_, PickedPaths>,
    window: tauri::Window,
) -> Result<(), String> {
    let core = core.0.clone();
    admit(
        &command,
        &picked,
        || core.with_state(|state| state.settings.clone()),
        &window,
    )
    .await?;
    core.dispatch(command).await
}

/// UI → backend when a later command depends on this service effect, not just
/// on admission to the bounded queue.
#[tauri::command]
pub(crate) async fn dispatch_and_wait(
    command: AppCommand,
    core: tauri::State<'_, Core>,
    picked: tauri::State<'_, PickedPaths>,
    window: tauri::Window,
) -> Result<(), String> {
    let core = core.0.clone();
    admit(
        &command,
        &picked,
        || core.with_state(|state| state.settings.clone()),
        &window,
    )
    .await?;
    core.dispatch_and_wait(command).await
}

/// The webview's main thread was busy for this much of the last few seconds,
/// so clicks waited. Written to the client log beside the backend's own
/// late-command warnings, so a client that seemed stuck says which side it
/// was stuck on. `place` is the open tab, cut short in case it is not.
#[tauri::command]
pub(crate) fn report_webview_stall(
    busy_milliseconds: u32,
    longest_milliseconds: u32,
    place: String,
) {
    let place: String = place.chars().take(48).collect();
    tracing::warn!(
        busy_milliseconds,
        longest_milliseconds,
        %place,
        "the webview was busy for most of the last five seconds; clicks waited"
    );
}

/// What applying backend events cost the webview over its last window: how
/// many, how long in total, and the slowest one by name. Sent only when the
/// window was expensive (see `ui/src/ipc/eventCost.ts`), so a populated
/// session leaves measurements in the log rather than an impression of
/// slowness. `slowest_event` is a slice and event name, cut short in case it
/// is not.
#[tauri::command]
pub(crate) fn report_event_cost(
    events: u32,
    total_milliseconds: u32,
    slowest_event: String,
    slowest_milliseconds: u32,
) {
    let slowest_event: String = slowest_event.chars().take(64).collect();
    tracing::warn!(
        events,
        total_milliseconds,
        %slowest_event,
        slowest_milliseconds,
        "applying backend events cost the webview this much over a 30-second window"
    );
}

/// A notification the window decided not to announce, or failed to put on
/// the desktop, and why. Sent once per such notification, never for one
/// that was delivered, so the log says why a notification in the bell never
/// popped up. Every string is cut short in case it is not what it claims.
#[tauri::command]
pub(crate) fn report_notification_skip(kind: String, outcome: String, detail: Option<String>) {
    let kind: String = kind.chars().take(32).collect();
    let outcome: String = outcome.chars().take(32).collect();
    let detail: Option<String> = detail.map(|detail| detail.chars().take(200).collect());
    tracing::info!(%kind, %outcome, detail = detail.as_deref(), "notification not announced on the desktop");
}

/// Backend → UI: a consistent snapshot for initial hydration.
///
/// Logged with its size and how long the copy took: the snapshot carries the
/// map and mod catalogues, it crosses the IPC boundary once per webview load,
/// and its size is the number every argument about the state mirror needs.
/// Measuring the size serialises it once more, which is fine for a call made
/// once per load.
#[tauri::command]
pub(crate) fn snapshot(core: tauri::State<'_, Core>) -> VersionedSnapshot {
    let started = std::time::Instant::now();
    let faf_app::VersionedSnapshot { revision, state } = core.0.versioned_snapshot();
    let snapshot = VersionedSnapshot { revision, state };
    let copy_seconds = started.elapsed().as_secs_f32();
    let bytes = serde_json::to_vec(&snapshot).map_or(0, |json| json.len());
    tracing::info!(bytes, copy_seconds, "webview hydration snapshot");
    snapshot
}

/// The unit history's pictures: which units and strategic icons the installed
/// game has a picture for (see `faf_app::infra::unit_icons`). The pictures
/// themselves come one at a time through [`UNIT_ICON_SCHEME`].
#[tauri::command]
pub(crate) async fn unit_icons(core: tauri::State<'_, Core>) -> Result<UnitIconNames, String> {
    let game_path = core.0.with_state(|state| state.settings.game_path.clone());
    tauri::async_runtime::spawn_blocking(move || faf_app::infra::unit_icons::unit_icons(&game_path))
        .await
        .map_err(|_| "file worker stopped".to_string())
}

/// The scheme the page loads a unit or strategic icon through, one request
/// per picture, so the grid draws the icons it shows as they are decoded
/// instead of waiting for all of them. The page builds the addresses
/// (`ui/src/ipc/native.ts`) from the names [`unit_icons`] answers with.
pub(crate) const UNIT_ICON_SCHEME: &str = "unit-icon";

/// Answers a [`UNIT_ICON_SCHEME`] request off the webview's thread. Open to
/// any origin, because a CSS mask fetches its picture as a cross-origin
/// request, and the pictures are the game's own interface icons.
pub(crate) fn unit_icon_request<R: tauri::Runtime>(
    _context: tauri::UriSchemeContext<'_, R>,
    request: tauri::http::Request<Vec<u8>>,
    responder: tauri::UriSchemeResponder,
) {
    use tauri::http::{header, Response, StatusCode};
    let name = request.uri().path().trim_start_matches('/').to_owned();
    tauri::async_runtime::spawn_blocking(move || {
        let response = match faf_app::infra::unit_icons::icon_png(&name) {
            Some(png) => Response::builder()
                .header(header::CONTENT_TYPE, "image/png")
                .header(header::CACHE_CONTROL, "max-age=86400")
                .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")
                .body(png),
            None => Response::builder()
                .status(StatusCode::NOT_FOUND)
                .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")
                .body(Vec::new()),
        };
        responder.respond(response.unwrap_or_default());
    });
}

/// The scheme the page loads a base-game map's picture through, out of the
/// original game's `.scmap` (see `faf_app::infra::official_map_preview`):
/// `http://official-map.localhost/scmp_009` on Windows, `official-map://localhost/scmp_009`
/// elsewhere (`convertFileSrc`). The page tries it before the preview
/// service, whose art for these maps is a 100 pixel thumbnail, and a 404
/// sends it on to that service as before (`ui/src/shared/mapPresentation.ts`).
pub(crate) const OFFICIAL_MAP_SCHEME: &str = "official-map";

/// Answers an [`OFFICIAL_MAP_SCHEME`] request off the webview's thread.
pub(crate) fn official_map_request<R: tauri::Runtime>(
    context: tauri::UriSchemeContext<'_, R>,
    request: tauri::http::Request<Vec<u8>>,
    responder: tauri::UriSchemeResponder,
) {
    use tauri::http::{header, Response, StatusCode};
    let name = request.uri().path().trim_start_matches('/').to_owned();
    // The install check's answer once it has one; `None` before, which looks
    // the game up directly rather than answering "no game" for the first tiles.
    let game = context.app_handle().try_state::<Core>().and_then(|core| {
        core.0.with_state(|state| {
            state
                .install
                .checked
                .then(|| state.install.resolved.original_game_dir.clone())
        })
    });
    tauri::async_runtime::spawn_blocking(move || {
        let png = faf_app::infra::official_map_preview::preview_png_from(game, &name);
        let response = match png {
            Some(png) => Response::builder()
                .header(header::CONTENT_TYPE, "image/png")
                .header(header::CACHE_CONTROL, "max-age=86400")
                .body(png),
            None => Response::builder()
                .status(StatusCode::NOT_FOUND)
                .body(Vec::new()),
        };
        responder.respond(response.unwrap_or_default());
    });
}

/// An installed map's pathing regions and reclaim, drawn over its preview
/// (see `faf_app::infra::map_analysis`). A command of its own like the unit
/// icons: the pictures are megabytes the page wants only while the dialog is
/// open, and reading an 81 km map takes a moment, so it runs off the async
/// threads.
#[tauri::command]
pub(crate) async fn map_analysis(
    core: tauri::State<'_, Core>,
    folder_name: String,
) -> Result<MapAnalysis, String> {
    let game_path = core.0.with_state(|state| state.settings.game_path.clone());
    tauri::async_runtime::spawn_blocking(move || {
        faf_app::infra::map_analysis::map_analysis(&folder_name, &game_path)
    })
    .await
    .map_err(|_| "file worker stopped".to_string())?
}

/// Terminate the application process cleanly.
#[tauri::command]
pub(crate) fn exit_app(app: tauri::AppHandle) {
    app.exit(0);
}

/// The page has loaded and its close confirmation (`ExitGuard`) is listening.
/// Until the shell hears this, closing during a game asks natively, and a
/// window rebuilt after a crash is held open (`exit`, `webview_recovery`).
#[tauri::command]
pub(crate) fn page_ready(app: tauri::AppHandle) {
    crate::exit::page_ready(&app);
}

/// The page's close confirmation has stopped listening: the app was replaced
/// by its error screen, or the page is reloading. Closing during a game asks
/// natively again until the next [`page_ready`].
#[tauri::command]
pub(crate) fn page_gone(app: tauri::AppHandle) {
    crate::exit::page_gone(&app);
}

/// The three accessors are public webkit2gtk C API and the library is already
/// linked into this binary by wry, so asking it its own version costs neither
/// a dependency nor a process.
#[cfg(target_os = "linux")]
pub(crate) fn webkit_version() -> Option<String> {
    extern "C" {
        fn webkit_get_major_version() -> u32;
        fn webkit_get_minor_version() -> u32;
        fn webkit_get_micro_version() -> u32;
    }

    // Sound: three argument-less accessors that return a constant compiled into
    // the library. They touch no state and cannot fail.
    let (major, minor, micro) = unsafe {
        (
            webkit_get_major_version(),
            webkit_get_minor_version(),
            webkit_get_micro_version(),
        )
    };
    Some(format!("{major}.{minor}.{micro}"))
}

#[cfg(not(target_os = "linux"))]
pub(crate) fn webkit_version() -> Option<String> {
    None
}

pub(crate) fn platform_name() -> &'static str {
    if cfg!(target_os = "windows") {
        "windows"
    } else if cfg!(target_os = "macos") {
        "macos"
    } else if cfg!(target_os = "linux") {
        "linux"
    } else {
        "other"
    }
}

/// Report the rendering engine so the frontend can warn about one too old for
/// its own stylesheets, and so a bug report carries the version without asking
/// the reporter to run `pkg-config` first.
///
/// Only Linux reports a version, because only Linux can surprise us: Windows
/// and macOS roll their webview forward with the operating system, while a GTK
/// build renders in whatever WebKitGTK the distribution happens to ship. An
/// old-stable release there can predate the CSS this client is written in.
#[tauri::command]
pub(crate) fn webview_engine() -> WebviewEngine {
    WebviewEngine {
        platform: platform_name(),
        webkit_version: webkit_version(),
    }
}

/// How many map generators the client would run side by side for maps of
/// this size, when the player leaves the count to it.
///
/// A plain request rather than state, like the date pattern below: free
/// memory changes from one moment to the next, and the settings page only
/// wants the number it shows beside the field while it is open.
#[tauri::command]
pub(crate) fn map_generator_automatic_instances(map_size: Option<u32>) -> u32 {
    faf_app::infra::map_generator::automatic_instances(map_size)
}

/// The release of FAF's debugger on disk: `None` when it has not been
/// downloaded, an empty string when its version is unknown. Asked by Settings
/// beside its switch, which is the only place it is shown.
#[tauri::command]
pub(crate) async fn faf_debugger_version() -> Option<String> {
    tauri::async_runtime::spawn_blocking(faf_app::infra::fa_debugger::installed_version)
        .await
        .ok()
        .flatten()
}

/// Download the newest FAF debugger from FAForever's releases, and return its
/// version. A request rather than a command: it is Settings' switch and its
/// update button asking, and nothing else in the client waits on it.
#[tauri::command]
pub(crate) async fn update_faf_debugger() -> Result<String, String> {
    faf_app::infra::fa_debugger::update().await
}

/// The short date pattern of the user's regional format, as Windows spells it
/// (`dd.MM.yyyy`, `M/d/yyyy`, `yyyy-MM-dd`), or `None` where there is none.
///
/// The regional format is a setting of its own in Windows, apart from the
/// display language: an English Windows set to a German or Ukrainian region
/// writes the day first everywhere except in a webview, which formats dates
/// after its language (issue 292). The frontend writes numeric dates in this
/// pattern instead.
#[tauri::command]
pub(crate) fn system_date_pattern() -> Option<String> {
    short_date_pattern()
}

#[cfg(windows)]
fn short_date_pattern() -> Option<String> {
    extern "system" {
        fn GetLocaleInfoEx(locale: *const u16, kind: u32, data: *mut u16, length: i32) -> i32;
    }
    /// From `winnls.h`.
    const LOCALE_SSHORTDATE: u32 = 0x0000_001F;
    // `LOCALE_NAME_MAX_LENGTH` is 85; a pattern is far shorter.
    let mut buffer = [0u16; 128];
    // Sound: a null locale name is `LOCALE_NAME_USER_DEFAULT`, the buffer is
    // writable for the length passed, and the call writes at most that many
    // units, the terminating null included, returning how many it wrote.
    let written = unsafe {
        GetLocaleInfoEx(
            std::ptr::null(),
            LOCALE_SSHORTDATE,
            buffer.as_mut_ptr(),
            buffer.len() as i32,
        )
    };
    let length = usize::try_from(written).ok()?.checked_sub(1)?;
    let pattern = String::from_utf16(&buffer[..length]).ok()?;
    (!pattern.trim().is_empty()).then_some(pattern)
}

#[cfg(not(windows))]
fn short_date_pattern() -> Option<String> {
    None
}
