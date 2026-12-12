# Native GPUI frontend

A second, native frontend for the FAForever Rust Client, built with [GPUI](https://gpui.rs) on the shared `faf-app` core. It covers every tab of the current client and runs against the live FAF services. The Tauri client stays the shipped product; this one ships beside it as a beta.

This folder is a Cargo workspace of its own, with its own `Cargo.lock` and `target/`. It is not part of the root workspace. CI builds and tests it on Windows and Linux in its own job (`gpui` in `.github/workflows/ci.yml`).

## Running it

```powershell
cd gpui-client
$env:FAF_FAKE_AUTH = "1"; cargo run -j 1
```

With `FAF_FAKE_AUTH=1` it runs offline with a local test account. Without it, it signs in for real and connects to the live FAF services. `FAF_LANG=de` (or any other catalogue language) starts it in that language.

Checks, as for the rest of the repository: `cargo fmt --all -- --check`, `cargo clippy --all-targets -j 1 -- -D warnings` and `cargo test -j 1`.

## Beta releases

Every release carries the beta beside the web client's installers, built by `publish-native` in `.github/workflows/release.yml`:

- Windows: `FAForever.Client.Beta_<version>_x64-native-installer.exe`, built from `packaging/windows/installer.nsi`. It installs per user under its own name, next to the web client, and the beta updates itself with it.
- Linux: `FAForever.Client.Beta_<version>_amd64-native.tar.gz`, an archive to unpack anywhere. The beta announces a newer release with a link to its page.

Both put the helpers (`natives/`) beside the executable, where a release build looks for them. The names are chosen so that no web client takes a beta file for its own update; `NATIVE_BETA_INSTALLERS` in `crates/faf-app/src/infra/client_update.rs` explains the rule. Settings are shared with the web client.

## Structure

- `src/core.rs` starts `faf-app` the way `src-tauri/src/startup.rs` does and turns its events into `StateChanged` notifications that name the changed slices (`Slice` has one variant per `AppEvent` variant).
- `src/theme.rs` reads the design tokens from `ui/src/design-system/tokens.css`: typed fields for the core palette (`tokens.bg`, `tokens.text`), `tokens.color("faction-uef")` for any other `--color-*`, and `tokens.space(2)` and `tokens.radius("md")` for lengths.
- `src/i18n.rs` reads the strings from `ui/src/i18n/catalog/*.ts`. Views call `t("key")` and `t_args("key", &[("name", value)])` in the current language.
- `src/shell.rs` draws the navigation rail and the workspace from `AppState::nav`, and the sign-in view when signed out. `src/status_bar.rs` is the bottom row with background activities and the connection menus.
- `src/views/<tab>.rs` holds one view per tab, mirroring `ui/src/features/<tab>/`, with its parts in `src/views/<tab>/`. `src/views/mod.rs` builds each tab's view.
- Desktop integration lives next to them: tray, window state, single instance, updates, notifications, the log file and the panic hook.

The Units tab opens the community unit database in the system browser instead of embedding it: an embedded WebView2 added about 260 MiB of memory while shown.

## Rules

1. **The core does not change for the frontend.** Views read state with `core.read(cx).read(|state| ...)` and change it only with `core.read(cx).dispatch(command)`, as the web view does through IPC. Anything the core lacks goes to `faf-app` or `faf-domain` as its own pull request.
2. **Port behaviour, not markup.** The web feature and its tests describe the behaviour to keep; its CSS describes the sizes and spacing to match.
3. **Domain rules stay in Rust.** Call the originals in `faf-domain` rather than porting the TypeScript copies in `ui/src/shared/rules/` and `ui/src/store/reducers/`.
4. **Tokens only.** Colours and lengths come from `theme::tokens(cx)`, never literals, and no text is smaller than 11 px.
5. **Strings come from the catalogues.** Use the web client's keys; a string it does not have gets a new key in all six catalogue files.
6. **Subscribe narrowly.** A view refreshes only when `event.touches(Slice::X)` for the slices it shows.
7. **Long lists are virtual,** with `list` or `uniform_list`, and changed rows are spliced rather than reset.

`gpui-kit` is pinned (`=0.11.0`): it bundles a snapshot of Zed's GPUI with its platform backends, GPUI Base and GPUI Component. Upgrade it on purpose, in a commit of its own.
