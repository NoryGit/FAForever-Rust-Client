//! Native GPUI frontend for the FAForever Rust Client.
//!
//! Work in progress: see `README.md` in this folder for how the views sit on
//! the `faf-app` core. Run from this folder: `cargo run` (real sign-in) or
//! with `FAF_FAKE_AUTH=1` (fully offline).

// Release builds are window programs, as the Tauri shell's are, so Windows
// starts no console beside them. Debug builds keep the console for logs.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod avatar;
mod checkbox;
mod controls;
mod core;
mod countries;
mod datetime;
mod diagnostics;
mod errors;
mod exit;
mod file_picker;
mod flags;
mod http;
mod i18n;
mod install_banner;
mod instance;
mod local_save;
mod menu;
mod notifications;
mod register;
mod reporting;
mod shell;
mod status_bar;
mod tab_keys;
mod text_scale;
mod theme;
mod tray;
mod updates;
mod urls;
mod views;
mod window_state;

use gpui_kit::*;

fn main() {
    // Before anything else: this process may be the Steam status helper the
    // launcher starts beside a game, which is not a client and must not reach
    // the single-instance check (as in `src-tauri/src/lib.rs`).
    let arguments = command_line();
    if let Some(code) = faf_app::infra::steam_presence::run_helper_if_asked(&arguments) {
        std::process::exit(code);
    }
    // `--register-handlers` and `--unregister-handlers` change the
    // registration for links and replays and exit (`register.rs`).
    if let Some(code) = register::run_if_asked(&arguments) {
        std::process::exit(code);
    }
    let diagnostics = start_diagnostics();
    // A second start hands its replay file or `faf://` link to the running
    // client and exits.
    let instance = match instance::claim(&arguments) {
        instance::Start::First(instance) => instance,
        instance::Start::Handed => return,
    };

    let application = gpui_kit::application().with_assets(gpui_kit::assets::Assets);
    // Remote pictures need a client; without one GPUI shows every `img(url)`
    // as its fallback.
    let application = match http::ImageClient::new() {
        Ok(client) => application.with_http_client(std::sync::Arc::new(client)),
        Err(error) => {
            tracing::warn!(%error, "remote pictures are off: no HTTP client");
            application
        }
    };
    application.run(move |cx| {
        gpui_kit::init(cx);
        http::pictures::install(cx);
        local_save::install(cx);
        // After the kit, so its rem follows the web client's scale.
        text_scale::install(cx);
        // Held for the process lifetime so shutdown flushes the log.
        cx.set_global(DiagnosticsHolder(diagnostics));
        theme::Tokens::load("forgeDark").install(cx);
        // A development override of the language the shell picks:
        // `FAF_LANG=de cargo run`.
        if let Ok(language) = std::env::var("FAF_LANG") {
            i18n::set_language(&language);
        }
        let (core, runtime) = core::start(cx);
        // The runtime lives as long as the application does.
        cx.set_global(RuntimeHolder(Some(runtime)));
        instance.run(core.clone(), arguments, cx);
        tray::install(core.clone(), cx);
        exit::watch(core.clone(), cx);
        let core_for_close = core.clone();

        // Where the window was when the client last ran, if a display still
        // shows it.
        let bounds = window_state::initial_bounds(cx);
        let (main_window, shell) = gpui_kit::open_window(
            WindowOptions {
                window_bounds: Some(bounds),
                // The Tauri window's `min_inner_size`: below this the layouts have
                // nowhere left to fold to.
                window_min_size: Some(size(px(560.), px(480.))),
                titlebar: Some(TitlebarOptions {
                    title: Some("FAForever Client (native preview)".into()),
                    ..Default::default()
                }),
                ..Default::default()
            },
            cx,
            |window, cx| cx.new(|cx| shell::Shell::new(core, window, cx)),
        )
        .expect("open the main window");
        window_state::track(main_window, shell, cx);
        // The close button goes the way the tray's Quit does during a game.
        let close_core = core_for_close.clone();
        let _ = main_window.update(cx, |_, window, cx| {
            window.on_window_should_close(cx, move |_, cx| exit::on_window_close(&close_core, cx));
        });
        cx.activate(true);
    });
}

/// The command line, without panicking on an argument that is not valid
/// Unicode (`std::env::args` does): such an argument arrives with replacement
/// characters and is reported as a file that cannot be opened.
fn command_line() -> Vec<String> {
    std::env::args_os()
        .map(|argument| argument.to_string_lossy().into_owned())
        .collect()
}

/// The client log file and panic hook (`diagnostics.rs`), with the adapters'
/// log folder beside it as the Tauri shell sets it. Falls back to logging to
/// the terminal when the log folder cannot be opened.
fn start_diagnostics() -> Option<diagnostics::DiagnosticsGuard> {
    let started = diagnostics::log_directory().and_then(|dir| {
        let ice_dir = dir.join("iceAdapterLogs");
        if std::env::var_os("FAF_ICE_LOG_DIR").is_none()
            && std::fs::create_dir_all(&ice_dir).is_ok()
        {
            // Before any other thread starts: the core reads it for the
            // adapters and the connectivity check.
            std::env::set_var("FAF_ICE_LOG_DIR", &ice_dir);
        }
        diagnostics::init(&dir)
    });
    match started {
        Ok(guard) => Some(guard),
        Err(error) => {
            let _ = tracing_subscriber::fmt()
                .with_env_filter(
                    tracing_subscriber::EnvFilter::try_from_env("FAF_LOG").unwrap_or_else(|_| {
                        tracing_subscriber::EnvFilter::new("faf_app=info,faf_gpui=info,warn")
                    }),
                )
                .try_init();
            tracing::warn!(%error, "no client log file; logging to the terminal");
            None
        }
    }
}

struct DiagnosticsHolder(#[allow(dead_code)] Option<diagnostics::DiagnosticsGuard>);

impl Global for DiagnosticsHolder {}

struct RuntimeHolder(#[allow(dead_code)] Option<core::Runtime>);

impl Global for RuntimeHolder {}
