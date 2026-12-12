//! Infrastructure: the only place that performs real IO.
//!
//! Concrete implementations of the [`crate::ports`] traits. Nothing outside this
//! module does IO directly (ARCHITECTURE.md §2 dependency rule).
//!
//! Auth now has a real provider ([`OAuthAuth`], FAF Ory Hydra) alongside the
//! offline [`FakeAuth`]. The real lobby and chat providers are selected for a
//! normal account session; the complete fake bundle remains available for
//! offline development (ARCHITECTURE.md §2).
//!
//! # What is where
//!
//! One flat directory, so here is the map. Most files are named for the port
//! they implement and hold the real adapter with its fake beside it; the ones
//! that are not are listed by what they are.
//!
//! * **FAF Data API (JSON:API over HTTPS)**: `jsonapi` is the shared client;
//!   `changelog`, `clan`, `coop`, `events`, `guides`, `leaderboard`, `maps`,
//!   `mods`, `player_card`, `reporting`, `reviews`, `streams`, `tourney`,
//!   `training`, `tutorials`, `uploads` are one adapter each;
//!   `review_totals` adds a map's or mod's reviews up over its versions. `http` builds
//!   the `reqwest` client every adapter shares; `oauth` is the login.
//! * **Long-lived sockets**: `lobby_ws` is the FAF lobby (WebSocket JSON);
//!   `irc` and `irc_session` are chat; `jsonrpc`, `relay`, `replay_relay` and
//!   `replay_recorder` are the game's connectivity and replay streams.
//! * **Replays**: `replay` is the vault client plus the local library scan
//!   and the cheap half of the file format; `replay_analysis` reads the rest.
//! * **Processes we start**: `game` (Forged Alliance), `ice_java`,
//!   `ice_pioneer` and `ice_select` (the connectivity adapter and how one is
//!   chosen), `connectivity` (the connectivity check: relay probes, the
//!   adapters on disk, the adapter log), `java_runtime`, `map_generator`, `galactic_war`, and
//!   `client_update` (the installer), `steam_presence`, which is this
//!   client's own executable started again to show a game on Steam, and
//!   `companions`, the player's own programs started alongside the game.
//!   `process_list` is the Windows process snapshot `companions` and
//!   `borderless` read.
//! * **Files on disk**: `settings_file`, `paths`, `vault_install` (archives),
//!   `game_updater` and `updater` (patching; `updater` holds the port impl,
//!   `game_updater` its cache and manifest logic), `game_logs`, `scmap`,
//!   `faf_content`, `notification_sounds`, `official_map_preview` (a
//!   base-game map's picture out of the original game). `registry` reads the Windows
//!   registry values the original game's discovery needs.
//! * **Fakes with no real counterpart in the same file**: `lobby_fake`,
//!   `chat_fake`, `settings_fake`, `tourney_fake`. The other fakes sit at the
//!   bottom of the adapter they stand in for. [`fake_ports`] assembles the
//!   offline bundle.
//! * **Cross-cutting**: `session` (the access token store), `discord`, and
//!   `web_link`, the socket to the web client.

/// The account the offline bundle is signed in as.
///
/// One identity for every fake, because the real system has one: the login, the
/// player API and the tournament service all describe the same person. They used
/// to disagree: login `42 TestCommander`, tournaments `101 Nuggets`, player card
/// `106 TestCommander`, and that is precisely why the fakes could not reveal
/// that the tournament tab took its identity from a `viewer` field the real
/// service never sends. Every fake handed out its own answer, so nothing ever
/// needed the login.
///
/// It matches an entry in `FakePlayerCard`'s account list, so the avatar and
/// rating resolve offline too.
pub const OFFLINE_FAF_ID: i32 = 101;
/// The login that goes with [`OFFLINE_FAF_ID`].
pub const OFFLINE_FAF_NAME: &str = "Nuggets";

pub mod auth;
pub mod backgrounds;
pub mod borderless;
pub(crate) mod browser;
mod catalogue_cache;
mod catalogue_query;
pub mod changelog;
pub mod chat_fake;
pub mod clan;
pub mod client_update;
pub mod companions;
pub mod connectivity;
pub mod coop;
pub mod discord;
pub mod events;
pub mod fa_debugger;
pub(crate) mod faf_content;
mod file_cache;
pub mod galactic_war;
pub mod game;
pub mod game_cache;
pub mod game_logs;
pub mod game_prefs_backup;
pub mod game_updater;
pub(crate) mod gpgnet_proxy;
pub mod guides;
mod history_cache;
pub(crate) mod http;
pub mod ice_java;
pub mod ice_pioneer;
pub mod ice_select;
mod interrupted_work;
pub mod irc;
pub(crate) mod irc_session;
pub(crate) mod java_runtime;
pub(crate) mod jsonapi;
pub mod jsonrpc;
pub mod leaderboard;
pub(crate) mod league_keys;
pub mod linux_runtime;
pub mod lobby_fake;
pub mod lobby_ws;
pub mod map_analysis;
pub mod map_generator;
pub mod map_markers;
pub mod maps;
mod metadata_file;
pub mod mods;
pub mod notification_sounds;
pub mod oauth;
pub mod official_map_preview;
pub mod paths;
pub mod player_card;
pub mod png;
#[cfg(windows)]
pub(crate) mod process_list;
pub(crate) mod registry;
pub mod relay;
mod release_metadata;
pub mod replay;
pub(crate) mod replay_analysis;
pub(crate) mod replay_recorder;
pub(crate) mod replay_relay;
mod replay_spool;
pub mod reporting;
pub(crate) mod review_totals;
pub mod reviews;
pub mod scmap;
pub mod session;
pub mod settings_fake;
pub mod settings_file;
pub mod steam_presence;
pub mod streams;
pub mod tourney;
pub mod tourney_fake;
pub mod training;
pub mod tutorials;
pub mod unit_history;
pub mod unit_icons;
pub mod updater;
pub mod uploads;
pub(crate) mod vault_install;
pub mod web_link;
pub use interrupted_work::recover_interrupted_work;

pub use auth::FakeAuth;
pub use changelog::{ChangelogClient, ChangelogConfig, FakeChangelog};
pub use chat_fake::FakeChat;
pub use clan::{ClanClient, ClanConfig, FakeClan};
pub use client_update::{
    offer_native_beta_installers, ClientUpdateConfig, FakeClientUpdates, GitHubUpdates,
    InstallerFlavor,
};
pub use connectivity::{ConnectivityProbe, FakeConnectivity, IceSessionMemory};
pub use coop::{CoopClient, CoopConfig, FakeCoop};
pub use discord::{DiscordClient, DiscordConfig, FakeDiscord};
pub use events::{EventsCatalogueClient, EventsConfig, FakeEvents};
pub use galactic_war::{FakeGalacticWar, GalacticWarConfig, GalacticWarGateway};
pub use game::{FakeGame, GameConfig, GameProcess};
pub use guides::{FakeGuides, GuidesClient, GuidesConfig};
pub use ice_java::{JavaAdapter, JavaConfig};
pub use ice_pioneer::{FakeIce, IceConfig, PioneerAdapter};
pub use ice_select::SelectableIce;
pub use irc::{IrcClient, IrcConfig};
pub use leaderboard::{FakeLeaderboard, LeaderboardClient, LeaderboardConfig};
pub use lobby_fake::FakeLobby;
pub use lobby_ws::{LobbyClient, LobbyConfig};
pub use map_generator::{FakeMapGenerator, MapGeneratorConfig, NeroxisMapGenerator};
pub use maps::{FakeMaps, MapsClient, MapsConfig};
pub use mods::{FakeMods, ModsClient, ModsConfig};
pub use oauth::{OAuthAuth, OAuthConfig};
pub use paths::{ConfiguredPaths, FakePaths};
pub use player_card::{FakePlayerCard, PlayerCardClient, PlayerCardConfig};
pub use relay::{GpgRelayServer, RelayChannels};
pub use replay::{
    FakeReplay, ReplayAdapters, ReplayConfig, ReplayLibrary, ReplayPlayback, ReplayReader,
    ReplayVault,
};
pub use reporting::{FakeReporting, ReportingClient, ReportingConfig};
pub use reviews::{FakeReviews, ReviewsClient, ReviewsConfig};
pub use session::TokenStore;
pub use settings_fake::FakeSettings;
pub use settings_file::FileSettings;
pub use streams::{FakeStreams, TwitchConfig, TwitchStreams};
pub use tourney::{TourneyClient, TourneyConfig};
pub use tourney_fake::FakeTourney;
pub use training::{FakeTraining, TrainingCatalogueClient, TrainingConfig};
pub use tutorials::{FakeTutorials, TutorialsClient, TutorialsConfig};
pub use unit_history::{FakeUnitHistory, UnitHistoryClient, UnitHistoryConfig};
pub use updater::{FakeGameUpdater, GameUpdaterClient, UpdaterConfig};
pub use uploads::{FakeUploads, UploadsClient, UploadsConfig};
pub use web_link::{FakeWebLink, WebLinkClient};

use std::sync::Arc;

use serde_json::Value;

use crate::ports::{
    ChatPort, GameUpdaterPort, IcePort, LobbyPort, MapGeneratorPort, MapsPort, ModsPort, Ports,
    ProcessPort,
};

const MAX_ACCESS_RESPONSE_BYTES: u64 = 1024 * 1024;

/// Decide whether a console-subsystem child gets a window of its own.
///
/// The client is a GUI process, so Windows gives every console child it spawns
/// (`java.exe` for the ICE adapter and the map generator, the Go adapter,
/// `faf-uid`) a console window. That black window popping up on game start is
/// what users report as a debugger appearing; the output in it is already
/// captured and logged.
///
/// `show` is not merely the absence of that suppression, which is why this
/// takes a flag rather than being two callers of one hide function: a child
/// left to its own devices inherits the terminal's console in a development
/// build and is given none at all in the packaged one, so a debug switch that
/// only stopped suppressing would open nothing in either. Asking for a new
/// console makes the switch mean the same thing in both builds.
#[cfg(windows)]
pub(crate) fn console_window(command: &mut tokio::process::Command, show: bool) {
    /// From `processthreadsapi.h`. Tokio exposes `creation_flags` directly on
    /// Windows, so no extension trait is needed.
    const CREATE_NEW_CONSOLE: u32 = 0x0000_0010;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    command.creation_flags(if show {
        CREATE_NEW_CONSOLE
    } else {
        CREATE_NO_WINDOW
    });
}

#[cfg(not(windows))]
pub(crate) fn console_window(_command: &mut tokio::process::Command, _show: bool) {}

/// [`console_window`] for the helpers that never have a window to offer.
pub(crate) fn hide_console(command: &mut tokio::process::Command) {
    console_window(command, false);
}

/// Reserve a free loopback TCP port by binding then dropping. Used by the adapter
/// backends to pick GPGNet/RPC ports for subprocesses. Mirrors the Python client's
/// `tcp_server()` helper; the brief gap before the subprocess binds is the same
/// small race it accepts.
pub(crate) fn free_port() -> Option<u16> {
    free_ports(1).map(|ports| ports[0])
}

/// Reserve several free loopback ports at once, all different from each other.
///
/// Calling [`free_port`] twice does not guarantee two ports: each listener is
/// dropped before the next bind, so the operating system is free to hand back
/// the one it just released, and an adapter told to use the same number for
/// its RPC and its GPGNet socket fails in a way whose log says nothing useful.
/// Holding every listener until all of them are chosen is what makes them
/// distinct.
///
/// The gap between choosing and the subprocess binding is still there and is
/// still the race the reference client accepts.
pub(crate) fn free_ports(count: usize) -> Option<Vec<u16>> {
    let mut listeners = Vec::with_capacity(count);
    for _ in 0..count {
        listeners.push(std::net::TcpListener::bind(("127.0.0.1", 0)).ok()?);
    }
    listeners
        .iter()
        .map(|listener| listener.local_addr().ok().map(|addr| addr.port()))
        .collect()
}

/// On-disk identity. One definition, because these were duplicated across six
/// files and the product had already been renamed out from under them: the
/// bundle is `FAForever Client` / `com.faforever.rustclient` while every path
/// still said `forgeclient`/`forge-client`.
pub(crate) const APP_QUALIFIER: &str = "com";
pub(crate) const APP_ORGANIZATION: &str = "FAForever";
pub(crate) const APP_NAME: &str = "FAForever Client";

/// Short, space-free form for places that cannot take a display name: temp
/// directories, the keyring service, and the HTTP user agent.
pub(crate) const APP_SLUG: &str = "faforever-client";

/// Frontend asset used for generated maps until a generated preview is ready.
pub(crate) const GENERATED_MAP_PLACEHOLDER_URL: &str = "/assets/mapgen-placeholder.png";

/// What the client called itself before the rename. Only
/// [`migrate_legacy_directories`] and the keyring fallback read these.
const LEGACY_ORGANIZATION: &str = "forgeclient";
const LEGACY_NAME: &str = "forge-client";
pub(crate) const LEGACY_APP_SLUG: &str = "forge-client";

pub(crate) fn project_dirs() -> Option<directories::ProjectDirs> {
    directories::ProjectDirs::from(APP_QUALIFIER, APP_ORGANIZATION, APP_NAME)
}

fn legacy_project_dirs() -> Option<directories::ProjectDirs> {
    directories::ProjectDirs::from(APP_QUALIFIER, LEGACY_ORGANIZATION, LEGACY_NAME)
}

/// The client's cache root. Holds downloaded replays, game logs, and the
/// content-addressed featured-mod file cache: which the replay and live-game
/// updaters deliberately share, so patching for a live game also satisfies the
/// next replay at that version without re-downloading.
pub fn cache_dir() -> Result<std::path::PathBuf, String> {
    project_dirs()
        .map(|dirs| dirs.cache_dir().to_path_buf())
        .ok_or_else(|| "could not resolve a cache directory".to_string())
}

/// The client's data root: things the user would be annoyed to lose.
///
/// Distinct from [`cache_dir`] on purpose. A cache is disposable by
/// definition, and an installed application that a cache cleaner may delete
/// under the user is not an installation.
pub(crate) fn data_dir() -> Result<std::path::PathBuf, String> {
    project_dirs()
        .map(|dirs| dirs.data_dir().to_path_buf())
        .ok_or_else(|| "could not resolve a data directory".to_string())
}

/// Move the pre-rename directories into place, once, at startup.
///
/// A *move*, not a copy: the cache holds the content-addressed featured-mod
/// store, which is routinely hundreds of megabytes, and duplicating it to keep
/// a downgrade working is not worth the disk. The old client is not expected to
/// run again.
///
/// Every step is best effort and skipped when the new location already exists,
/// so this can never overwrite live data, and a failure leaves the old
/// directory untouched for a manual move. Running it a second time is a no-op.
pub fn migrate_legacy_directories() {
    let (Some(new), Some(old)) = (project_dirs(), legacy_project_dirs()) else {
        return;
    };
    for (from, to, what) in [
        (old.cache_dir(), new.cache_dir(), "cache"),
        (old.data_dir(), new.data_dir(), "data"),
        (old.config_dir(), new.config_dir(), "config"),
    ] {
        if migrate_directory(from, to) {
            tracing::info!(?from, ?to, "migrated the {what} directory");
        } else if from.exists() && !to.exists() {
            tracing::warn!(
                ?from,
                ?to,
                "could not migrate the {what} directory; it was left in place"
            );
        }
    }
}

/// Read an env var, falling back to `fallback` if unset or empty. Shared by the
/// lobby and replay clients for their `*_from_env`/`faf()` constructors.
pub(crate) fn env_or(key: &str, fallback: impl Into<String>) -> String {
    std::env::var(key)
        .ok()
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| fallback.into())
}

/// [`env_or`] for a variable whose empty value means "off".
///
/// Unset falls back to `fallback`; set to an empty or blank value returns an
/// empty string, which the caller reads as disabled; anything else is
/// returned as written. [`env_or`] cannot express this, because it treats an
/// empty value the same as an absent one.
pub(crate) fn env_or_disabled(key: &str, fallback: impl Into<String>) -> String {
    or_disabled(std::env::var(key).ok(), fallback)
}

/// The rule [`env_or_disabled`] applies, apart from the environment so it can
/// be tested without mutating process-wide state.
pub(crate) fn or_disabled(value: Option<String>, fallback: impl Into<String>) -> String {
    match value {
        Some(value) if value.trim().is_empty() => String::new(),
        Some(value) => value,
        None => fallback.into(),
    }
}

/// [`env_or`] for a variable that decides where executable content comes from.
///
/// Ignored outside a development build. The update download prefix, the
/// Galactic War download base and the map generator's release URLs all name a
/// server whose bytes end up running on the machine, and in a release binary
/// the only answer to "where does the client fetch its own installer from" is
/// the one compiled into it. Redirecting that is a debugging tool, not a
/// supported deployment, and leaving it readable from the environment turns
/// every one of those downloads into "whatever the environment says".
///
/// The rest of the `FAF_*` overrides stay: an API base or a log directory
/// changes what the client reads, not what it executes.
pub(crate) fn dev_env_or(key: &str, fallback: impl Into<String>) -> String {
    if cfg!(debug_assertions) {
        env_or(key, fallback)
    } else {
        if std::env::var_os(key).is_some() {
            tracing::warn!(
                variable = key,
                "ignoring a download override in a release build"
            );
        }
        fallback.into()
    }
}

/// The directories a bundled helper binary may be searched for in.
///
/// The executable's own directory, and in a development build the few
/// ancestors above it that hold the workspace's `natives/`. Nothing else.
///
/// The working directory used to lead the list, and the walk used to run every
/// ancestor to the drive root. Between them that meant a client started from a
/// downloaded folder, or with a shortcut carrying a "start in" of somebody
/// else's choosing, looked for `faf-uid.exe` and `java.exe` in that folder and
/// in every folder above it, `C:\` included. On a shared or terminal-server
/// machine a writable `C:\natives\faf-uid.exe` is then found and run, and the
/// processes this affects are exactly the ones handed the session id and the
/// player's traffic.
///
/// A packaged build gets its helpers from Tauri resources through
/// `FAF_UID_PATH` and friends, so this is the fallback, not the path normally
/// taken. The development case is the only one that needs to look upward at
/// all, and it is the only one that still does.
pub(crate) fn helper_search_roots() -> Vec<std::path::PathBuf> {
    let Ok(executable) = std::env::current_exe() else {
        return Vec::new();
    };
    let Some(directory) = executable.parent() else {
        return Vec::new();
    };
    // Four levels covers `target/debug/faf.exe` reaching the workspace root,
    // which is where `natives/` is prepared.
    let depth = if cfg!(debug_assertions) { 4 } else { 1 };
    directory
        .ancestors()
        .take(depth)
        .map(std::path::Path::to_path_buf)
        .collect()
}

/// `name` as one folder name: never a separator, a drive or a control
/// character, and never the folder itself or its parent.
///
/// The second half matters because of what is done with the result. The
/// cache's `versions` folder is joined with it and, when a build is pruned,
/// removed with `remove_dir_all`; a name of `..` there named the cache's own
/// parent. Windows also drops trailing dots and spaces from a path component,
/// so any name made only of those (and the empty name, which joins to the
/// folder itself) becomes underscores instead.
pub fn sanitize_folder_name(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| match c {
            '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' => '_',
            other if other.is_control() => '_',
            other => other,
        })
        .collect();
    if cleaned.chars().all(|c| c == '.' || c == ' ') {
        return "_".repeat(cleaned.chars().count().max(1));
    }
    cleaned
}

/// A folder (or file) the client writes to and the user may want to open.
///
/// The Java client reveals six such locations from its main menu
/// (`menu.revealMapFolder` and friends). It matters more here: this client
/// stages maps into a vault path, writes mods beside them, keeps replays in a
/// shared FAF directory and patches a `game.prefs` none of which a user would
/// guess. Resolution lives here rather than in the shell so the paths cannot
/// drift from the ones the adapters actually use.
pub fn client_folder(kind: &str) -> Result<std::path::PathBuf, String> {
    let path = match kind {
        "maps" => faf_content::vault_dir().join("maps"),
        "mods" => faf_content::vault_dir().join("mods"),
        "replays" => replay::local_replays_dir(),
        "vault" => faf_content::vault_dir(),
        "gameCache" | "cache" => {
            let root = cache_dir()?;
            let versions = root.join("versions");
            if versions.is_dir() {
                versions
            } else {
                root.join("game_files")
            }
        }
        // A file, not a directory: the shell reveals it in its parent.
        "gamePrefs" => mods::game_prefs_path(),
        // The weekly copies of it (issue 750).
        "gamePrefsBackups" => game_prefs_backup::backup_dir()?,
        other => return Err(format!("unknown folder '{other}'")),
    };
    Ok(path)
}

/// One installed map's or mod's own folder, for "Open folder" (#643).
///
/// `kind` is `maps` or `mods`, and the folder is looked for where the client
/// installs those, the directory the installed lists are read from.
/// `folder_name` is the name an installed list carries, and only a plain
/// folder name is accepted: no separator and nothing that climbs, so the
/// answer is always a direct child of that directory, whatever the webview
/// sends. Found in any letter case, the way the installed lists find a map.
pub fn installed_content_folder(
    kind: &str,
    folder_name: &str,
) -> Result<std::path::PathBuf, String> {
    let root = match kind {
        "maps" => maps::maps_dir(),
        "mods" => mods::mods_dir(),
        other => return Err(format!("unknown content folder '{other}'")),
    };
    installed_child_folder(&root, folder_name)
}

fn installed_child_folder(
    root: &std::path::Path,
    folder_name: &str,
) -> Result<std::path::PathBuf, String> {
    let plain = !folder_name.trim().is_empty()
        && folder_name != "."
        && folder_name != ".."
        && !folder_name.contains(['/', '\\', ':'])
        && !folder_name.chars().any(char::is_control);
    if !plain {
        return Err(format!("'{folder_name}' is not a folder name"));
    }
    let exact = root.join(folder_name);
    if exact.is_dir() {
        return Ok(exact);
    }
    std::fs::read_dir(root)
        .ok()
        .and_then(|entries| {
            entries.flatten().find(|entry| {
                entry
                    .file_name()
                    .to_string_lossy()
                    .eq_ignore_ascii_case(folder_name)
                    && entry.path().is_dir()
            })
        })
        .map(|entry| entry.path())
        .ok_or_else(|| format!("{folder_name} is not installed"))
}

/// Move `from` to `to` only when `to` does not exist yet.
///
/// Split out from [`migrate_legacy_directories`] so the "never overwrite live
/// data, never fail loudly" rule is testable without touching the real
/// per-user directories.
fn migrate_directory(from: &std::path::Path, to: &std::path::Path) -> bool {
    if !from.exists() || to.exists() {
        return false;
    }
    if let Some(parent) = to.parent() {
        if std::fs::create_dir_all(parent).is_err() {
            return false;
        }
    }
    std::fs::rename(from, to).is_ok()
}

/// The user's language, as the OS reports it, or empty when it cannot be read.
///
/// Used to pick FAF's language channel (see `faf_domain::state::language_channel`),
/// which the Python client selects the same way. Deliberately env-var only, so
/// this needs no platform crate: `LC_ALL`/`LC_MESSAGES`/`LANG` are set on Linux
/// and macOS and are normally *unset* on Windows, where the account's country
/// flag is the fallback instead. `FAF_LANGUAGE` overrides both, which is also
/// the only way to exercise this in a test without touching the environment.
pub(crate) fn os_language() -> String {
    for key in ["FAF_LANGUAGE", "LC_ALL", "LC_MESSAGES", "LANG"] {
        let value = env_or(key, "");
        // "C" and "POSIX" are the absence of a locale, not a language.
        if !value.is_empty() && value != "C" && value != "POSIX" {
            return value;
        }
    }
    String::new()
}

/// Ask the FAF user API for a verified WebSocket access URL. Shared by the
/// lobby (`/lobby/access`) and replay (`/replay/access`) clients: both return
/// `{"accessUrl": "wss://…"}` (or the JSON:API-nested form) for a bearer token.
pub(crate) async fn fetch_access_url(
    http: &reqwest::Client,
    user_api_base: &str,
    path: &str,
    token: &str,
) -> Result<String, String> {
    let resp = http
        .get(format!("{user_api_base}{path}"))
        .bearer_auth(token)
        .header(reqwest::header::ACCEPT, "application/json")
        .send()
        .await
        .map_err(|e| format!("request failed: {e}"))?;

    let status = resp.status();
    let body = vault_install::bounded_body(resp, "access URL response", MAX_ACCESS_RESPONSE_BYTES)
        .await
        .and_then(|bytes| {
            String::from_utf8(bytes)
                .map_err(|_| "access URL response was not valid UTF-8".to_string())
        })?;
    if !status.is_success() {
        // This error is logged by connection supervisors. Do not echo an
        // untrusted proxy/server body into local diagnostics; the status and
        // endpoint are enough to act on, and bodies can contain internal data.
        return Err(format!("{path} returned {status}"));
    }

    let value: Value = serde_json::from_str(&body).map_err(|e| format!("invalid JSON: {e}"))?;
    extract_access_url(&value).ok_or_else(|| "response had no accessUrl".to_string())
}

/// Pull `accessUrl` out of an `/…/access` response (top-level or JSON:API).
pub(crate) fn extract_access_url(value: &Value) -> Option<String> {
    value
        .get("accessUrl")
        .or_else(|| value.get("data").and_then(|d| d.get("accessUrl")))
        .and_then(Value::as_str)
        .map(str::to_string)
}

/// Ensure there is a `/` path between the authority and the query, so a URL like
/// `wss://host?verify=x` becomes `wss://host/?verify=x`. Leaves URLs that already
/// have a path untouched, and never modifies the query (the verify token).
pub(crate) fn ensure_ws_path(raw: &str) -> String {
    if let Some(scheme_end) = raw.find("://") {
        let after = &raw[scheme_end + 3..];
        if let Some(q) = after.find('?') {
            if !after[..q].contains('/') {
                return format!("{}://{}/{}", &raw[..scheme_end], &after[..q], &after[q..]);
            }
        }
    }
    raw.to_string()
}

/// Validate a server-provided WebSocket endpoint before connecting to it.
/// Verification tokens must never cross a plaintext remote connection;
/// loopback `ws://` remains available for explicit local integration tests.
pub(crate) fn validated_ws_url(raw: &str) -> Result<String, String> {
    let normalized = ensure_ws_path(raw);
    let url = url::Url::parse(&normalized)
        .map_err(|_| "the access service returned an invalid WebSocket URL".to_string())?;
    if !url.username().is_empty() || url.password().is_some() || url.fragment().is_some() {
        return Err("the access service returned an unsafe WebSocket URL".into());
    }

    if url.scheme() != "wss" && !(url.scheme() == "ws" && is_loopback(&url)) {
        return Err("remote WebSocket connections must use wss://".into());
    }
    Ok(url.to_string())
}

/// Whether `url` names this machine: `localhost` or a loopback address. The
/// one place a plaintext scheme is allowed to carry a token, because the bytes
/// never leave the computer.
pub(crate) fn is_loopback(url: &url::Url) -> bool {
    url.host_str().is_some_and(|host| {
        host.eq_ignore_ascii_case("localhost")
            || host
                .trim_start_matches('[')
                .trim_end_matches(']')
                .parse::<std::net::IpAddr>()
                .is_ok_and(|address| address.is_loopback())
    })
}

/// Build a [`Ports`] bundle backed entirely by fakes. Fully offline; used by tests.
pub fn fake_ports() -> Ports {
    // One fake behind every tournament slot: it holds the events, and a write
    // through one trait has to be seen by a read through another.
    let tourney = Arc::new(FakeTourney::default());
    Ports {
        auth: Arc::new(FakeAuth::default()),
        chat: Arc::new(FakeChat::default()),
        coop: Arc::new(FakeCoop),
        discord: Arc::new(FakeDiscord),
        web_link: Arc::new(FakeWebLink),
        lobby: Arc::new(FakeLobby::default()),
        settings: Arc::new(FakeSettings::default()),
        ice: Arc::new(FakeIce),
        connectivity: Arc::new(FakeConnectivity),
        process: Arc::new(FakeGame),
        updater: Arc::new(FakeGameUpdater),
        replay_vault: Arc::new(FakeReplay),
        replay_library: Arc::new(FakeReplay),
        replay_details: Arc::new(FakeReplay),
        replay_playback: Arc::new(FakeReplay),
        maps: Arc::new(FakeMaps),
        map_generator: Arc::new(FakeMapGenerator),
        mods: Arc::new(FakeMods),
        paths: Arc::new(FakePaths),
        leaderboard: Arc::new(FakeLeaderboard),
        player_card: Arc::new(FakePlayerCard),
        reporting: Arc::new(FakeReporting),
        clan: Arc::new(FakeClan),
        reviews: Arc::new(FakeReviews::default()),
        tourney_read: tourney.clone(),
        tourney_entry: tourney.clone(),
        tourney_match: tourney.clone(),
        tourney_maps: tourney.clone(),
        tourney_chat: tourney.clone(),
        tourney_organiser: tourney.clone(),
        tourney_site: tourney,
        streams: Arc::new(FakeStreams),
        events: Arc::new(FakeEvents),
        training: Arc::new(FakeTraining),
        guides: Arc::new(FakeGuides),
        tutorials: Arc::new(FakeTutorials),
        changelog: Arc::new(FakeChangelog),
        unit_history: Arc::new(FakeUnitHistory),
        uploads: Arc::new(FakeUploads),
        client_update: Arc::new(FakeClientUpdates),
        galactic_war: Arc::new(FakeGalacticWar),
        linux_runtime: Arc::new(crate::ports::NoLinuxRuntime),
        game_cache: Arc::new(game_cache::NoGameCache),
        notification_sounds: Arc::new(notification_sounds::NoStoredSounds),
        game_logs: Arc::new(game_logs::NoGameLogs),
        offline_auth: true,
        // Deliberately not read from the environment: a test must not depend on
        // the locale of the machine running it. The same applies to the roles
        // below, which would otherwise make role-gated assertions pass or fail
        // depending on the developer's shell.
        os_language: String::new(),
        test_login_roles: Vec::new(),
    }
}

/// Build a [`Ports`] bundle with the real OAuth2 auth provider, sharing one
/// [`TokenStore`] so the lobby and chat clients authenticate with the logged-in
/// token. This mirrors the reference clients: after OAuth succeeds, the UI
/// connects to the live services automatically.
///
/// Set `FAF_FAKE_LOBBY=1` or `FAF_FAKE_CHAT=1` to keep one service local while
/// developing against the real account flow. `FAF_REAL_LOBBY` and
/// `FAF_REAL_CHAT` remain accepted as backwards-compatible no-op overrides;
/// real services are the default whenever `FAF_FAKE_AUTH` is not enabled.
pub fn real_ports() -> Ports {
    let tokens = TokenStore::new();
    let lobby: Arc<dyn LobbyPort> = if env_enabled("FAF_FAKE_LOBBY") {
        Arc::new(FakeLobby::default())
    } else {
        Arc::new(LobbyClient::faf(tokens.clone()))
    };

    // The real chat client speaks live IRC against production Ergochat. It is
    // selected by default for a real account; `FAF_FAKE_CHAT=1` is the local
    // override for development.
    let chat: Arc<dyn ChatPort> = if env_enabled("FAF_FAKE_CHAT") {
        Arc::new(FakeChat::default())
    } else {
        Arc::new(IrcClient::faf(tokens.clone()))
    };

    // An authenticated client is a game launcher, not merely a browser. This
    // used to be hidden behind `FAF_REAL_LAUNCH`, which installed inert ports
    // in ordinary production sessions: the server accepted the join and sent
    // `game_launch`, then the client intentionally did nothing. Offline
    // development already selects `fake_ports` through `FAF_FAKE_AUTH`, so a
    // real account always gets the real launch chain.
    // One memory between the adapters, which write the relay URLs of each
    // game's session, and the connectivity check, which tests them.
    let ice_sessions = IceSessionMemory::default();
    let ice: Arc<dyn IcePort> = select_ice_adapter(&tokens, &ice_sessions);
    let connectivity: Arc<dyn crate::ports::ConnectivityPort> =
        Arc::new(ConnectivityProbe::faf(tokens.clone(), ice_sessions));
    // Uploading, not just recording: FAF builds a game's vault entry out of the
    // replay streams clients post while the game is played, so a launcher that
    // only wrote a local file left every game it ran stuck at "not uploaded
    // yet" for everyone else.
    let process: Arc<dyn ProcessPort> =
        Arc::new(GameProcess::faf().uploading_replays(tokens.clone()));

    // Follows `process`, not the other ports: patching writes into the live
    // install and only ever runs on the launch path, which is itself inert
    // without real launch. Sharing the same `process` handle is the point,
    // it patches exactly the install that is about to be started, including
    // after the user repoints it in Settings.
    let updater: Arc<dyn GameUpdaterPort> =
        Arc::new(GameUpdaterClient::faf(tokens.clone(), process.clone()));

    // The map generator is always real. It does spawn a subprocess (Java), but
    // unlike the ice/process pair it needs no FA install and no adapter: and
    // gating it would recreate exactly the bug that made the replay vault
    // unreachable: matchmaker pools contain generated maps, so a client that
    // cannot generate cannot start a ladder game. Missing Java surfaces as a
    // clear per-run error instead.
    let map_generator: Arc<dyn MapGeneratorPort> = Arc::new(NeroxisMapGenerator::faf());

    // Browsing the replay vault (`/data/game`) and listing
    // local `.fafreplay` files are a pure API read and a directory scan: they
    // need no game install and no subprocess, exactly like the maps/mods/
    // leaderboard ports below. These capabilities therefore stay available
    // even when no local game path has been configured.
    //
    // Playback still needs an install, and that is enforced where it belongs:
    // `GameProcess::launch_replay` fails with a message pointing at
    // Settings → Paths when `replay_game_path` is unset or gone. So replay
    // playback always shares the real process port, which tracks the game and
    // the replay in separate slots: relaunching a replay replaces the previous
    // replay and leaves a running game alone.
    //
    // Playback shares the map generator for the same reason the launcher holds
    // one: a replay recorded on a generated map has no vault archive to stage,
    // so the only way to put that map on disk before playback is to run the
    // generator again.
    let replays = ReplayAdapters::faf(tokens.clone(), process.clone(), map_generator.clone());

    // Vault browsing + local install management is pure API + filesystem,
    // no subprocess; it just needs the same bearer token.
    let maps: Arc<dyn MapsPort> = Arc::new(MapsClient::faf(tokens.clone()));

    // Same posture as maps: pure API + filesystem (game.prefs), no subprocess.
    let mods: Arc<dyn ModsPort> = Arc::new(ModsClient::faf(tokens.clone()));

    // Same posture as maps: pure API, no subprocess.
    let leaderboard: Arc<dyn crate::ports::LeaderboardPort> =
        Arc::new(LeaderboardClient::faf(tokens.clone()));
    let player_card: Arc<dyn crate::ports::PlayerCardPort> =
        Arc::new(PlayerCardClient::faf(tokens.clone()));
    let reporting: Arc<dyn crate::ports::ReportingPort> =
        Arc::new(ReportingClient::faf(tokens.clone()));
    // One client behind every tournament slot; see `Ports::tourney_read`.
    let tourney = Arc::new(TourneyClient::faf(tokens.clone()));
    // Not FAF's service, not the player's identity, and inert on any build
    // without Twitch application credentials of its own. It holds an app token
    // for public information and nothing belonging to this session.
    let streams: Arc<dyn crate::ports::StreamsPort> = Arc::new(TwitchStreams::faf());
    // Same posture as maps and tournaments: pure API reads, no subprocess.
    let coop: Arc<dyn crate::ports::CoopPort> = Arc::new(CoopClient::faf(tokens.clone()));
    let tutorials: Arc<dyn crate::ports::TutorialsPort> =
        Arc::new(TutorialsClient::faf(tokens.clone()));
    // A plain document, and not FAF's: the training catalogue is a manifest the
    // training team publishes, so no token and no gating. Falls back to the
    // catalogue shipped with the client when none is configured.
    let training: Arc<dyn crate::ports::TrainingPort> = Arc::new(TrainingCatalogueClient::faf());
    // The same shape, and for the same reason: the community half of the
    // calendar is a document somebody publishes, so there is no token and
    // nothing to gate. Falls back to the shipped copy when it cannot be read.
    let events: Arc<dyn crate::ports::EventsPort> = Arc::new(EventsCatalogueClient::faf());
    // The write side of the same catalogue. Its own identity (GitHub's) and its
    // own keyring entry; unconfigured until an OAuth client id is supplied, in
    // which case it still reads the public submission queue.
    let guides: Arc<dyn crate::ports::GuidesPort> = Arc::new(GuidesClient::faf());
    // Public static documents, so no token and no gating: like the update check
    // below, this works before login.
    let changelog: Arc<dyn crate::ports::ChangelogPort> = Arc::new(ChangelogClient::faf());
    // The same kind of public files, plus the game install on this machine.
    let unit_history: Arc<dyn crate::ports::UnitHistoryPort> = Arc::new(UnitHistoryClient::faf());
    let clan: Arc<dyn crate::ports::ClanPort> = Arc::new(ClanClient::faf(tokens.clone()));
    let reviews: Arc<dyn crate::ports::ReviewsPort> = Arc::new(ReviewsClient::faf(tokens.clone()));
    let uploads: Arc<dyn crate::ports::UploadsPort> = Arc::new(UploadsClient::faf(tokens.clone()));

    // Never gated, and never authenticated: the release list is a public
    // GitHub endpoint, so the update check works before login and in an
    // offline-ish session, which is when a broken client most needs replacing.
    let client_update: Arc<dyn crate::ports::ClientUpdatePort> = Arc::new(GitHubUpdates::faf());

    // Also never gated: Galactic War has its own login, so downloading and
    // starting it needs nothing from this session. The token store is only
    // for the player's own faction, which the gateway answers for the token's
    // owner alone. Falls back to the inert port only when no data directory
    // can be resolved, which is the one case where installing anywhere is
    // wrong.
    let galactic_war: Arc<dyn crate::ports::GalacticWarPort> = match GalacticWarGateway::faf() {
        Ok(gateway) => Arc::new(gateway.with_tokens(tokens.clone())),
        Err(_) => Arc::new(FakeGalacticWar),
    };

    // Always real, and never gated: Rich Presence needs no account, no install
    // and no subprocess: just a local socket that is usually not there. When
    // Discord is not running it is a reconnect timer and nothing else, and the
    // user-facing off switch is the `discord.enabled` preference, which the
    // presence watcher honours before anything is published.
    let discord: Arc<dyn crate::ports::DiscordPort> = Arc::new(DiscordClient::faf());

    // Always built, never gated: it connects only while the player has turned
    // the web link on and is signed in, which the service checks, and it
    // carries the same access token every other FAF connection does.
    let web_link: Arc<dyn crate::ports::WebLinkPort> = Arc::new(WebLinkClient::faf(tokens.clone()));

    Ports {
        auth: Arc::new(OAuthAuth::new(OAuthConfig::from_env(), tokens)),
        chat,
        coop,
        discord,
        web_link,
        lobby,
        settings: Arc::new(FileSettings::faf()),
        ice,
        connectivity,
        process,
        updater,
        replay_vault: replays.vault,
        replay_library: replays.library,
        replay_details: replays.reader,
        replay_playback: replays.playback,
        maps,
        map_generator,
        mods,
        paths: Arc::new(ConfiguredPaths),
        leaderboard,
        player_card,
        clan,
        reporting,
        reviews,
        tourney_read: tourney.clone(),
        tourney_entry: tourney.clone(),
        tourney_match: tourney.clone(),
        tourney_maps: tourney.clone(),
        tourney_chat: tourney.clone(),
        tourney_organiser: tourney.clone(),
        tourney_site: tourney,
        streams,
        events,
        training,
        guides,
        tutorials,
        changelog,
        unit_history,
        uploads,
        client_update,
        galactic_war,
        linux_runtime: Arc::new(linux_runtime::LinuxRuntimeGateway::new()),
        game_cache: Arc::new(game_cache::DiskGameCache),
        notification_sounds: Arc::new(notification_sounds::StoredSounds),
        game_logs: Arc::new(game_logs::DiskGameLogs),
        offline_auth: false,
        os_language: os_language(),
        test_login_roles: oauth::roles_from_env(),
    }
}

/// Build the connectivity backend.
///
/// All adapters are constructed and handed to [`SelectableIce`], so the
/// Settings toggle changes which one starts the next game without a restart.
fn select_ice_adapter(tokens: &TokenStore, sessions: &IceSessionMemory) -> Arc<dyn IcePort> {
    Arc::new(SelectableIce::new(
        Arc::new(JavaAdapter::faf(tokens.clone()).remembering(sessions.clone())),
        Arc::new(JavaAdapter::exp_faf(tokens.clone()).remembering(sessions.clone())),
        Arc::new(PioneerAdapter::faf(tokens.clone()).remembering(sessions.clone())),
    ))
}

/// Treat a non-empty environment variable as enabled, matching the existing
/// local-development toggles (`FAF_FAKE_AUTH=1`, etc.).
fn env_enabled(name: &str) -> bool {
    std::env::var(name).is_ok_and(|value| !value.is_empty())
}

/// Pick the port bundle the shell should use. Defaults to real auth; set
/// `FAF_FAKE_AUTH=1` to run fully offline (no browser login) for local dev.
pub fn ports_from_env() -> Ports {
    if std::env::var("FAF_FAKE_AUTH").is_ok_and(|v| !v.is_empty()) {
        // Fake auth is the recommended local UI workflow, but game-location
        // settings are local capabilities rather than network services. Using
        // FakeSettings/FakeGame here made Browse appear to work while dropping
        // the choice immediately and permanently reporting "not installed".
        // Keep external services inert, while exercising the same persisted
        // paths and install discovery as a release build.
        let mut ports = fake_ports();
        ports.settings = Arc::new(FileSettings::faf());
        ports.process = Arc::new(GameProcess::faf());
        // The cache, the added sounds and the game logs are local too, for the
        // same reason: the launcher above writes real logs.
        ports.game_cache = Arc::new(game_cache::DiskGameCache);
        ports.notification_sounds = Arc::new(notification_sounds::StoredSounds);
        ports.game_logs = Arc::new(game_logs::DiskGameLogs);
        // Same reason the real provider honours it: role-gated UI has to be
        // reachable offline, and the roles authorise nothing on their own.
        let roles = oauth::roles_from_env();
        if !roles.is_empty() {
            ports.auth = Arc::new(FakeAuth::with_roles(roles.clone()));
            ports.test_login_roles = roles;
        }
        ports
    } else {
        real_ports()
    }
}

#[cfg(test)]
mod identity_tests {
    use super::*;

    #[test]
    fn the_migration_never_overwrites_an_existing_directory() {
        let root = std::env::temp_dir().join(format!("faf-migrate-{}", std::process::id()));
        let old = root.join("old");
        let new = root.join("new");
        std::fs::create_dir_all(old.join("inner")).unwrap();
        std::fs::write(old.join("inner/keep.txt"), b"old").unwrap();
        std::fs::create_dir_all(&new).unwrap();
        std::fs::write(new.join("live.txt"), b"new").unwrap();

        assert!(
            !migrate_directory(&old, &new),
            "a populated target is left alone"
        );
        assert!(
            old.join("inner/keep.txt").exists(),
            "the source is untouched"
        );
        assert_eq!(std::fs::read(new.join("live.txt")).unwrap(), b"new");

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn the_migration_moves_the_tree_when_the_target_is_absent() {
        let root = std::env::temp_dir().join(format!("faf-migrate-move-{}", std::process::id()));
        let old = root.join("old");
        let new = root.join("new");
        std::fs::create_dir_all(old.join("inner")).unwrap();
        std::fs::write(old.join("inner/keep.txt"), b"payload").unwrap();

        assert!(migrate_directory(&old, &new));
        assert_eq!(
            std::fs::read(new.join("inner/keep.txt")).unwrap(),
            b"payload"
        );
        assert!(!old.exists(), "a move, not a copy: the cache can be large");
        // Idempotent: a second launch finds nothing to do.
        assert!(!migrate_directory(&old, &new));

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn the_new_identity_differs_from_the_old_one_everywhere() {
        assert_ne!(APP_ORGANIZATION, LEGACY_ORGANIZATION);
        assert_ne!(APP_NAME, LEGACY_NAME);
        assert_ne!(APP_SLUG, LEGACY_APP_SLUG);
        // The slug goes into a User-Agent product token and a keyring service
        // name; neither tolerates a space.
        assert!(!APP_SLUG.contains(' '));
    }

    #[test]
    fn a_folder_name_never_names_the_folder_or_its_parent() {
        assert_eq!(sanitize_folder_name("FAF 3838"), "FAF 3838");
        assert_eq!(sanitize_folder_name("a/b\\c:d"), "a_b_c_d");
        assert_eq!(sanitize_folder_name(".."), "__");
        assert_eq!(sanitize_folder_name("."), "_");
        assert_eq!(sanitize_folder_name(""), "_");
        // Windows strips the trailing dots and spaces, which leaves `..`.
        assert_eq!(sanitize_folder_name(".. ."), "____");
        assert_eq!(sanitize_folder_name("v1.2"), "v1.2");
        assert_eq!(sanitize_folder_name("a\nb"), "a_b");
    }
}

#[cfg(test)]
mod installed_folder_tests {
    use super::installed_child_folder;

    #[test]
    fn an_installed_folder_is_found_in_any_letter_case() {
        let temp = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(temp.path().join("SCCA_Coop_A03.v0023")).unwrap();
        let found = installed_child_folder(temp.path(), "scca_coop_a03.v0023").unwrap();
        assert_eq!(found.parent(), Some(temp.path()));
        assert!(found.is_dir());
    }

    #[test]
    fn only_a_plain_folder_name_is_opened() {
        // #643: the name comes from the webview, so nothing in it may reach
        // outside the maps or mods folder.
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("maps");
        std::fs::create_dir_all(&root).unwrap();
        for name in ["", " ", ".", "..", "../maps", "a/b", r"a\b", "C:"] {
            assert!(installed_child_folder(&root, name).is_err(), "{name:?}");
        }
    }

    #[test]
    fn a_folder_that_is_not_there_is_an_error() {
        let temp = tempfile::tempdir().unwrap();
        assert!(installed_child_folder(temp.path(), "setons_clutch.v0003").is_err());
    }
}
