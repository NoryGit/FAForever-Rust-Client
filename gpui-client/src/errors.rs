//! Failure reasons as a person reads them, for every view. Ports
//! `ui/src/shared/plainError.ts`: the common causes are recognised from the
//! parts of a reason that do not change with the system language (the
//! `os error` number, an HTTP status, the HTTP client's wording) and said in
//! one plain sentence in the client's language. Callers keep the raw reason
//! for a tooltip, so a bug report can still quote it.

use std::sync::LazyLock;

use regex::Regex;

use crate::i18n::t;

/// Turn an OS or HTTP failure reason into one plain sentence in the active
/// language. Matches `ui/src/shared/plainError.ts`.
pub fn plain_error(reason: &str) -> String {
    let raw = reason.trim();
    if raw.is_empty() {
        return t("errors.cause.unknown");
    }
    let lower = raw.to_ascii_lowercase();
    if contains_os_error(&lower, &[5, 13, 30])
        || lower.contains("permission denied")
        || lower.contains("access is denied")
        || lower.contains("read-only file system")
    {
        return t("errors.cause.locked");
    }
    if contains_os_error(&lower, &[32, 33, 16])
        || lower.contains("used by another process")
        || lower.contains("resource busy")
    {
        return t("errors.cause.inUse");
    }
    if contains_os_error(&lower, &[112, 28])
        || lower.contains("no space left")
        || lower.contains("not enough space on the disk")
    {
        return t("errors.cause.diskFull");
    }
    if contains_os_error(&lower, &[2, 3])
        || lower.contains("cannot find the file")
        || lower.contains("cannot find the path")
        || lower.contains("no such file or directory")
    {
        return t("errors.cause.missing");
    }
    if lower.contains("not logged in")
        || lower.contains("not signed in")
        || lower.contains("no access token")
        || lower.contains("no token")
    {
        return t("errors.cause.signIn");
    }
    if lower.contains("timed out")
        || lower.contains("time out")
        || lower.contains("timeout")
        || contains_os_error(&lower, &[10060, 110])
    {
        return t("errors.cause.timeout");
    }
    if lower.contains("error sending request")
        || lower.contains("connection refused")
        || lower.contains("connection reset")
        || lower.contains("dns error")
        || lower.contains("failed to lookup")
        || lower.contains("network is unreachable")
        || contains_os_error(&lower, &[10061, 10065, 11001, 111, 113])
    {
        return t("errors.cause.offline");
    }
    if let Some(status) = extract_http_status(&lower) {
        let key = match status {
            404 | 410 => Some("errors.cause.notFound"),
            401 | 403 => Some("errors.cause.refused"),
            429 => Some("errors.cause.busy"),
            500..=599 => Some("errors.cause.server"),
            _ => None,
        };
        if let Some(key) = key {
            return t(key);
        }
    }
    tidy_reason(raw)
}

fn contains_os_error(lower: &str, codes: &[u32]) -> bool {
    codes.iter().any(|code| {
        let needle = format!("os error {code}");
        lower.match_indices(&needle).any(|(pos, _)| {
            let after = pos + needle.len();
            !lower.as_bytes().get(after).is_some_and(u8::is_ascii_digit)
        })
    })
}

fn extract_http_status(lower: &str) -> Option<u16> {
    for keyword in ["status", "http"] {
        let mut search = lower;
        while let Some(pos) = search.find(keyword) {
            let rest = &search[pos + keyword.len()..];
            let window: String = rest.chars().take(10).collect();
            if let Some(start) = window.find(|c: char| c.is_ascii_digit()) {
                if start <= 4 {
                    let digits: String = window[start..]
                        .chars()
                        .take_while(char::is_ascii_digit)
                        .collect();
                    if digits.len() == 3 {
                        if let Ok(code) = digits.parse::<u16>() {
                            if (100..600).contains(&code) {
                                return Some(code);
                            }
                        }
                    }
                }
            }
            search = rest;
        }
    }
    None
}

/// A web address, kept whole: cut like a file path it would lose its host.
/// The web's `WEB_ADDRESS`.
static WEB_ADDRESS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?i)(?-u:\b)[a-z][a-z\d+.-]*://[^\s"'<>]+"#).expect("web address pattern")
});

/// An absolute Windows or POSIX path, either slash, parts with spaces
/// included; the last part is captured. The web's `tidyWords`.
static ABSOLUTE_PATH: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?:[A-Za-z]:)?[\\/](?:[^\\/:*?"<>|\r\n]+[\\/])+([^\\/:*?"<>|\r\n]+)"#)
        .expect("path pattern")
});

/// A `snake_case` code. The web's `tidyWords`.
static SNAKE_CASE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?-u:\b)([a-z]+(?:_[a-z]+)+)(?-u:\b)").expect("snake case pattern")
});

/// Capitalise an unrecognised reason, cut absolute file paths to their last
/// part (leaving web addresses whole), spell out `snake_case` codes and end
/// with a full stop. The web's `tidy`.
fn tidy_reason(reason: &str) -> String {
    let mut out = String::with_capacity(reason.len());
    let mut last = 0;
    for address in WEB_ADDRESS.find_iter(reason) {
        out.push_str(&tidy_words(&reason[last..address.start()]));
        out.push_str(address.as_str());
        last = address.end();
    }
    out.push_str(&tidy_words(&reason[last..]));
    let trimmed = out.trim();
    let mut chars = trimmed.chars();
    let sentence = match chars.next() {
        Some(first) => format!("{}{}", first.to_uppercase(), chars.as_str()),
        None => return t("errors.cause.unknown"),
    };
    if sentence.ends_with(['.', '!', '?']) {
        sentence
    } else {
        format!("{sentence}.")
    }
}

fn tidy_words(text: &str) -> String {
    let cut = ABSOLUTE_PATH.replace_all(text, "$1");
    SNAKE_CASE
        .replace_all(&cut, |code: &regex::Captures| code[1].replace('_', " "))
        .into_owned()
}

#[cfg(test)]
mod tests {
    use super::plain_error;
    use crate::i18n::t;

    fn english() -> impl Drop {
        let guard = crate::i18n::lock_language();
        crate::i18n::set_language("en");
        guard
    }

    #[test]
    fn plain_error_recognises_common_causes() {
        let _guard = english();
        assert_eq!(plain_error(""), t("errors.cause.unknown"));
        assert_eq!(
            plain_error("could not open file: Permission denied (os error 13)"),
            t("errors.cause.locked")
        );
        assert_eq!(plain_error("os error 5"), t("errors.cause.locked"));
        assert_eq!(
            plain_error("Zugriff verweigert (os error 5): mods"),
            t("errors.cause.locked")
        );
        assert_eq!(
            plain_error("error sending request for url (https://api.example)"),
            t("errors.cause.offline")
        );
        assert_eq!(
            plain_error("request failed: connection refused"),
            t("errors.cause.offline")
        );
        assert_eq!(plain_error("the read time out"), t("errors.cause.timeout"));
        assert_eq!(
            plain_error("HTTP status 404 Not Found"),
            t("errors.cause.notFound")
        );
        assert_eq!(
            plain_error("server returned status 503"),
            t("errors.cause.server")
        );
        assert_eq!(plain_error("response: http: 429"), t("errors.cause.busy"));
    }

    #[test]
    fn plain_error_tells_error_codes_apart() {
        let _guard = english();
        assert_eq!(plain_error("os error 50"), "Os error 50.");
        assert_eq!(plain_error("os error 21"), "Os error 21.");
    }

    #[test]
    fn plain_error_tidies_unknown_reasons() {
        let _guard = english();
        assert_eq!(plain_error("bad thing"), "Bad thing.");
        assert_eq!(plain_error("broken!"), "Broken!");
        assert_eq!(
            plain_error(r"could not read C:\maps\one\scenario.lua"),
            "Could not read scenario.lua."
        );
        assert_eq!(plain_error("map_not_ranked"), "Map not ranked.");
        assert_eq!(
            plain_error("no answer from https://example.invalid/a/b"),
            "No answer from https://example.invalid/a/b."
        );
        // Parts with spaces and a Windows path with forward slashes are cut to
        // the file too, as the web's pattern does.
        assert_eq!(
            plain_error(r"could not open C:\Program Files\My Games\game.prefs: bad header"),
            "Could not open game.prefs: bad header."
        );
        assert_eq!(
            plain_error("could not open C:/Users/Someone/Documents/game.prefs: bad header"),
            "Could not open game.prefs: bad header."
        );
        // The web's own cases (`ui/src/shared/plainError.test.ts`).
        assert_eq!(plain_error("game_not_found"), "Game not found.");
        assert_eq!(
            plain_error(
                r"could not read D:\Games\FA\maps\scmp_009\scmp_009_scenario.lua: bad header"
            ),
            "Could not read scmp_009_scenario.lua: bad header."
        );
        let unreachable = "Could not reach the tournament service at https://tourney.example/api/. If that is a local server, check it is running.";
        assert_eq!(plain_error(unreachable), unreachable);
        assert_eq!(
            plain_error("could not fetch https://tourney.example/api/map_pool: bad_gateway_reply"),
            "Could not fetch https://tourney.example/api/map_pool: bad gateway reply."
        );
    }
}
