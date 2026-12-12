//! Failure reasons as a person reads them, for every view. Ports
//! `ui/src/shared/plainError.ts`: the common causes are recognised from the
//! parts of a reason that do not change with the system language (the
//! `os error` number, an HTTP status, the HTTP client's wording) and said in
//! one plain sentence in the client's language. Callers keep the raw reason
//! for a tooltip, so a bug report can still quote it.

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

/// Capitalise an unrecognised reason, shorten absolute file paths to their
/// basename (leaving web addresses intact), turn `snake_case` codes into words,
/// and ensure a terminal stop.
fn tidy_reason(reason: &str) -> String {
    let mut out = String::with_capacity(reason.len());
    for token in reason.split_inclusive(char::is_whitespace) {
        let trimmed = token.trim_end();
        let ws = &token[trimmed.len()..];
        if trimmed.contains("://") {
            out.push_str(trimmed);
        } else {
            out.push_str(&tidy_token(trimmed));
        }
        out.push_str(ws);
    }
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

fn tidy_token(token: &str) -> String {
    // Strip an absolute Windows or POSIX path prefix while keeping trailing punctuation.
    let (body, punct) = split_trailing_punct(token);
    let shortened = if (body.contains('\\') || body.starts_with('/'))
        && !body.contains("://")
        && body
            .rsplit(['/', '\\'])
            .next()
            .is_some_and(|s| !s.is_empty())
    {
        body.rsplit(['/', '\\']).next().unwrap_or(body)
    } else {
        body
    };
    let words = if shortened.contains('_')
        && shortened
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b == b'_')
        && !shortened.starts_with('_')
        && !shortened.ends_with('_')
    {
        shortened.replace('_', " ")
    } else {
        shortened.to_string()
    };
    format!("{words}{punct}")
}

fn split_trailing_punct(token: &str) -> (&str, &str) {
    let end = token
        .rfind(|c: char| !matches!(c, '.' | ',' | ':' | ';' | ')' | ']' | '"' | '\''))
        .map(|i| i + token[i..].chars().next().map_or(0, char::len_utf8))
        .unwrap_or(0);
    (&token[..end], &token[end..])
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
    }
}
