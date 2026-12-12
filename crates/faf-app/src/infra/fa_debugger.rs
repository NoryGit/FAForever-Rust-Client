//! FAF's debugger for Forged Alliance, FADeepProbe
//! (<https://github.com/FAForever/FADeepProbe>).
//!
//! A small Windows program the game is started through. It runs Forged
//! Alliance under the Windows debugging interface and, when the game ends,
//! adds what it saw to the end of the game's own log, the file after `/log`:
//! the exit code, the engine version and the game tick, and after a crash the
//! access violation, the Lua calls leading to it and the loaded libraries. It
//! stands in for the game's crash reporter, which `/nobugreport` turns off.
//!
//! The Java client offers it as "Use FAF Debugger when starting Forged
//! Alliance" and fetches the newest release when the switch is turned on or
//! its update button is pressed. This does the same, from the same place: the
//! releases of FAForever's own repository, over HTTPS only, which is the trust
//! the map generator's JAR rests on too (see `http::https_only_download_client`).
//! It keeps the download in the client's data folder rather than in the game's
//! `bin`, where the Java client puts it, so the game updater never meets a file
//! it did not put there, and both installs, live and replay, use one copy.
//!
//! How it reads its command line shapes the launch in `infra::game`:
//!
//! - The game's executable is its first argument, and the rest of its own
//!   command line goes to the game as it was written, quotes included.
//! - It finds the log by looking for `/log ` and taking everything up to the
//!   next `/`, then stripping a quote from both ends of that. A `/log` with
//!   another switch after it therefore names a file with a trailing space, or,
//!   when the path holds a space and so arrived quoted, one ending in a stray
//!   quote, and its report is lost. Replays pass `/replayid` after `/log`, so
//!   a launch through the debugger moves `/log` and its path to the end.

use std::path::PathBuf;

use serde::Deserialize;

/// The newest release, from GitHub's API. Not a dev override like the map
/// generator's: these are bytes the client starts as a program, and the only
/// place they may come from is FAForever's repository.
const LATEST_RELEASE_URL: &str =
    "https://api.github.com/repos/FAForever/FADeepProbe/releases/latest";
/// Followed by the release tag, a `/`, and [`EXECUTABLE`].
const DOWNLOAD_PREFIX: &str = "https://github.com/FAForever/FADeepProbe/releases/download/";
/// The release asset, and the name it is kept under.
const EXECUTABLE: &str = "FADeepProbe.exe";
/// Beside the executable: the tag it was downloaded from.
const VERSION_FILE: &str = "version.txt";
/// The program is about 70 KB. Anything near this is not it.
const MAX_DOWNLOAD_BYTES: u64 = 16 * 1024 * 1024;

/// Where the debugger is kept: a folder of its own in the client's data
/// folder.
pub fn dir() -> Option<PathBuf> {
    crate::infra::project_dirs().map(|dirs| dirs.data_dir().join("fa_debugger"))
}

/// The downloaded debugger, if there is one.
pub fn installed() -> Option<PathBuf> {
    dir()
        .map(|dir| dir.join(EXECUTABLE))
        .filter(|path| path.is_file())
}

/// The release the downloaded debugger came from.
///
/// `None` when there is no debugger on disk, and an empty string when there is
/// one but its version was not recorded, which only a copy put there by hand
/// would be.
pub fn installed_version() -> Option<String> {
    let dir = dir()?;
    if !dir.join(EXECUTABLE).is_file() {
        return None;
    }
    let recorded = std::fs::read_to_string(dir.join(VERSION_FILE)).unwrap_or_default();
    let recorded = recorded.trim();
    Some(if is_plain_tag(recorded) {
        recorded.to_owned()
    } else {
        String::new()
    })
}

/// One update at a time: two would write the same temporary file.
static UPDATING: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// Download the newest release over whatever is there, and return its tag.
///
/// Written to a temporary file and renamed into place, so a download that
/// stops halfway never leaves a truncated program that would then be started
/// as the debugger.
pub async fn update() -> Result<String, String> {
    let _updating = UPDATING.lock().await;
    let dir = dir().ok_or("the client has no data folder to keep the debugger in")?;
    let http = crate::infra::http::https_only_download_client();

    let release: Release = http
        .get(LATEST_RELEASE_URL)
        .header(reqwest::header::ACCEPT, "application/vnd.github+json")
        .send()
        .await
        .map_err(|error| {
            format!(
                "could not reach the debugger's releases: {}",
                crate::infra::http::describe_transport_error(&error)
            )
        })?
        .error_for_status()
        .map_err(|error| format!("the debugger's releases answered {error}"))?
        .json()
        .await
        .map_err(|error| format!("could not read the debugger's newest release: {error}"))?;
    let url = download_url(&release)?;

    let response = http
        .get(&url)
        .send()
        .await
        .map_err(|error| {
            format!(
                "could not download the debugger: {}",
                crate::infra::http::describe_transport_error(&error)
            )
        })?
        .error_for_status()
        .map_err(|error| format!("the debugger download answered {error}"))?;
    if response
        .content_length()
        .is_some_and(|size| size > MAX_DOWNLOAD_BYTES)
    {
        return Err("the debugger download is larger than a debugger can be".into());
    }
    let mut bytes = Vec::new();
    let mut stream = response.bytes_stream();
    use futures_util::StreamExt as _;
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(|error| {
            format!(
                "the debugger download failed: {}",
                crate::infra::http::describe_transport_error(&error)
            )
        })?;
        bytes.extend_from_slice(&chunk);
        if bytes.len() as u64 > MAX_DOWNLOAD_BYTES {
            return Err("the debugger download is larger than a debugger can be".into());
        }
    }
    if !is_windows_program(&bytes) {
        return Err("the debugger download is not a Windows program".into());
    }

    tokio::fs::create_dir_all(&dir)
        .await
        .map_err(|error| format!("could not create {}: {error}", dir.display()))?;
    let target = dir.join(EXECUTABLE);
    let temp = dir.join(format!("{EXECUTABLE}.partial"));
    tokio::fs::write(&temp, &bytes)
        .await
        .map_err(|error| format!("could not write the debugger: {error}"))?;
    if let Err(error) = tokio::fs::rename(&temp, &target).await {
        let _ = tokio::fs::remove_file(&temp).await;
        // The one way this fails in practice: Windows does not replace a
        // program that is running, and a game started through it is.
        return Err(format!(
            "could not replace the debugger, which is in use while a game runs through it: {error}"
        ));
    }
    // Only a label for Settings: a missing one costs nothing but the version
    // shown there.
    if let Err(error) = tokio::fs::write(dir.join(VERSION_FILE), &release.tag_name).await {
        tracing::warn!(%error, "could not record the debugger's version");
    }
    tracing::info!(version = %release.tag_name, "downloaded the FAF debugger");
    Ok(release.tag_name)
}

#[derive(Debug, Deserialize)]
struct Release {
    tag_name: String,
    #[serde(default)]
    assets: Vec<Asset>,
}

#[derive(Debug, Deserialize)]
struct Asset {
    name: String,
}

/// Where the release's program is, built from its tag rather than taken from
/// the asset's own URL, so nothing the API says can point the download
/// anywhere but FAForever's repository.
fn download_url(release: &Release) -> Result<String, String> {
    if !is_plain_tag(&release.tag_name) {
        return Err(format!(
            "the debugger's newest release has a tag this client does not accept: {:?}",
            release.tag_name
        ));
    }
    if !release.assets.iter().any(|asset| asset.name == EXECUTABLE) {
        return Err(format!(
            "the debugger's newest release, {}, has no {EXECUTABLE}",
            release.tag_name
        ));
    }
    Ok(format!(
        "{DOWNLOAD_PREFIX}{}/{EXECUTABLE}",
        release.tag_name
    ))
}

/// A tag that can only ever be one path segment: `v1.25`, never `../x`.
fn is_plain_tag(tag: &str) -> bool {
    !tag.is_empty()
        && tag.len() <= 64
        && tag != "."
        && tag != ".."
        && tag
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
}

/// Whether `bytes` start the way every Windows executable does. Not a check
/// of what the program is, which HTTPS to FAForever's repository answers, but
/// of having been handed a program at all rather than an error page.
fn is_windows_program(bytes: &[u8]) -> bool {
    bytes.starts_with(b"MZ")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn release(tag: &str, assets: &[&str]) -> Release {
        Release {
            tag_name: tag.into(),
            assets: assets
                .iter()
                .map(|name| Asset {
                    name: (*name).into(),
                })
                .collect(),
        }
    }

    #[test]
    fn the_download_is_built_from_the_tag_in_faforevers_repository() {
        assert_eq!(
            download_url(&release("v1.25", &["FADeepProbe.exe"])).unwrap(),
            "https://github.com/FAForever/FADeepProbe/releases/download/v1.25/FADeepProbe.exe"
        );
    }

    #[test]
    fn a_release_without_the_program_is_refused() {
        assert!(download_url(&release("v1.25", &["FADeepProbe.zip"])).is_err());
        assert!(download_url(&release("v1.25", &[])).is_err());
    }

    #[test]
    fn a_tag_that_could_leave_its_path_segment_is_refused() {
        for tag in [
            "",
            ".",
            "..",
            "../x",
            "v1/../../evil",
            "v1 2",
            "v1?x=1",
            "v1#x",
        ] {
            assert!(
                download_url(&release(tag, &["FADeepProbe.exe"])).is_err(),
                "{tag:?} was accepted"
            );
        }
    }

    #[test]
    fn the_release_answer_is_read_as_github_sends_it() {
        let parsed: Release = serde_json::from_str(
            r#"{"tag_name":"v1.25","name":"v1.25","assets":[{"name":"FADeepProbe.exe","size":68096,"digest":null}]}"#,
        )
        .unwrap();
        assert!(download_url(&parsed).is_ok());
    }

    #[test]
    fn only_a_windows_program_is_kept() {
        assert!(is_windows_program(b"MZ\x90\x00"));
        assert!(!is_windows_program(b"<!DOCTYPE html>"));
        assert!(!is_windows_program(b""));
    }
}
