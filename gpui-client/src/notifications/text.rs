//! Notification text translation, plain error wording, HTML tag stripping, and
//! timestamp formatting.
//!
//! Ports `ui/src/features/notifications/notificationText.ts`,
//! `ui/src/shared/plainError.ts`, and `stripHtmlTags` from `chatFormat.tsx`.

use std::collections::BTreeMap;

use faf_domain::state::{ClientNotification, FailureCause, NotificationKind};

use crate::i18n::{t, t_args};

/// Stands in for `{reason}` to see whether the catalogue entry ends on it.
const PROBE: &str = "\u{0000}";

/// One plain sentence for a backend-named failure cause.
pub fn cause_text(cause: FailureCause) -> String {
    let key = match cause {
        FailureCause::LobbyDisconnected => "errors.cause.lobbyDisconnected",
        FailureCause::LobbySendBusy => "errors.cause.lobbySendBusy",
    };
    t(key)
}

use crate::errors::plain_error;

/// Whether the active or English catalogue has an entry for `key`.
fn has_catalog_key(key: &str) -> bool {
    // `i18n::t` falls back to returning `key` unchanged when absent.
    t(key) != key
}

fn translate_entry(key: &str, params: &BTreeMap<String, String>) -> Option<String> {
    if !has_catalog_key(key) {
        return None;
    }
    let args: Vec<(&str, &str)> = params
        .iter()
        .map(|(k, v)| (k.as_str(), v.as_str()))
        .collect();
    Some(t_args(key, &args))
}

fn marked_reason(item: &ClientNotification) -> Option<&str> {
    if item.kind != NotificationKind::Error {
        return None;
    }
    let reason = item.text.as_ref()?.params.get("reason")?;
    (!reason.trim().is_empty()).then_some(reason.as_str())
}

fn body_around(key: &str, params: &BTreeMap<String, String>, plain: &str) -> String {
    let mut probe_args: Vec<(&str, &str)> = params
        .iter()
        .filter(|(k, _)| k.as_str() != "reason")
        .map(|(k, v)| (k.as_str(), v.as_str()))
        .collect();
    probe_args.push(("reason", PROBE));
    let ends_on_reason = t_args(key, &probe_args).ends_with(PROBE);
    let inserted = if ends_on_reason {
        plain
    } else {
        plain.trim_end_matches(['.', '!', '?'])
    };
    let mut final_args: Vec<(&str, &str)> = params
        .iter()
        .filter(|(k, _)| k.as_str() != "reason")
        .map(|(k, v)| (k.as_str(), v.as_str()))
        .collect();
    final_args.push(("reason", inserted));
    t_args(key, &final_args)
}

/// The translated notification title, falling back to `item.title`.
pub fn notification_title(item: &ClientNotification) -> String {
    item.text
        .as_ref()
        .and_then(|text| translate_entry(&format!("{}.title", text.key), &text.params))
        .unwrap_or_else(|| item.title.clone())
}

/// The translated notification body, rewording marked failure reasons plainly.
pub fn notification_body(item: &ClientNotification) -> String {
    if let (Some(reason), Some(text)) = (marked_reason(item), item.text.as_ref()) {
        let plain = text
            .cause
            .map(cause_text)
            .unwrap_or_else(|| plain_error(reason));
        let key = format!("{}.body", text.key);
        if has_catalog_key(&key) {
            return body_around(&key, &text.params, &plain);
        }
        return plain;
    }
    item.text
        .as_ref()
        .and_then(|text| translate_entry(&format!("{}.body", text.key), &text.params))
        .unwrap_or_else(|| item.body.clone())
}

/// The raw failure reason for a tooltip when the shown body reworded it.
pub fn notification_body_detail(item: &ClientNotification) -> Option<String> {
    let reason = marked_reason(item)?;
    let shown = notification_body(item);
    (reason != shown).then(|| reason.to_string())
}

/// Strip HTML tags from text for plain surfaces (desktop popups, system
/// notifications), expanding `<a href="url">label</a>` to `label (url)` or
/// `url`. Mirrors `stripHtmlTags` in `ui/src/features/chat/messages/chatFormat.tsx`.
pub fn strip_html_tags(text: &str) -> String {
    if text.is_empty() || !text.contains('<') {
        return text.to_string();
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(open) = rest.find('<') {
        out.push_str(&rest[..open]);
        let after = &rest[open..];
        if let Some((expanded, consumed)) = parse_anchor_tag(after) {
            out.push_str(&expanded);
            rest = &after[consumed..];
            continue;
        }
        if let Some(close) = after.find('>') {
            rest = &after[close + 1..];
        } else {
            out.push_str(after);
            return out;
        }
    }
    out.push_str(rest);
    out
}

fn parse_anchor_tag(input: &str) -> Option<(String, usize)> {
    let lower = input.to_ascii_lowercase();
    if !(lower.starts_with("<a ") || lower.starts_with("<a\t") || lower.starts_with("<a\n")) {
        return None;
    }
    let open_end = input.find('>')?;
    let open_tag = &input[..open_end + 1];
    let href = extract_href(open_tag)?;
    let after_open = &lower[open_end + 1..];
    let close_rel = after_open.find("</a>")?;
    let inner_raw = &input[open_end + 1..open_end + 1 + close_rel];
    let clean_inner = strip_simple_tags(inner_raw).trim().to_string();
    let expanded = if clean_inner.is_empty() || clean_inner == href {
        href
    } else {
        format!("{clean_inner} ({href})")
    };
    Some((expanded, open_end + 1 + close_rel + 4))
}

fn extract_href(tag: &str) -> Option<String> {
    let lower = tag.to_ascii_lowercase();
    let pos = lower.find("href=")?;
    let rest = &tag[pos + 5..];
    let quote = rest.as_bytes().first().copied()?;
    if quote != b'"' && quote != b'\'' {
        return None;
    }
    let inner = &rest[1..];
    let end = inner.find(quote as char)?;
    Some(inner[..end].to_string())
}

fn strip_simple_tags(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(open) = rest.find('<') {
        out.push_str(&rest[..open]);
        let after = &rest[open..];
        if let Some(close) = after.find('>') {
            rest = &after[close + 1..];
        } else {
            out.push_str(after);
            return out;
        }
    }
    out.push_str(rest);
    out
}

/// Extract clickable HTTPS links from a notification body (both `<a href>` and
/// bare `https://...` URLs) into alternating plain-text and link segments.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BodySegment {
    Text(String),
    Link { label: String, url: String },
}

pub fn parse_body_segments(body: &str) -> Vec<BodySegment> {
    let mut segments = Vec::new();
    let mut rest = body;
    while !rest.is_empty() {
        let next_tag = rest.find('<');
        let next_https = rest.find("https://");
        if let Some(tag_pos) = next_tag.filter(|&t| next_https.is_none_or(|h| t <= h)) {
            if tag_pos > 0 {
                push_text(&mut segments, &rest[..tag_pos]);
            }
            let after = &rest[tag_pos..];
            if let Some((label, url, consumed)) = parse_anchor_link(after) {
                if is_safe_https_url(&url) {
                    segments.push(BodySegment::Link { label, url });
                } else {
                    push_text(&mut segments, &label);
                }
                rest = &after[consumed..];
            } else if let Some(close) = after.find('>') {
                rest = &after[close + 1..];
            } else {
                push_text(&mut segments, after);
                break;
            }
        } else if let Some(url_pos) = next_https {
            if url_pos > 0 {
                push_text(&mut segments, &rest[..url_pos]);
            }
            let after = &rest[url_pos..];
            let raw_end = after
                .find(|c: char| c.is_whitespace() || matches!(c, '<' | '>' | '"' | '\''))
                .unwrap_or(after.len());
            let candidate = &after[..raw_end];
            let trimmed = candidate.trim_end_matches(['.', ',', ';', ':', ')', ']']);
            if is_safe_https_url(trimmed) {
                segments.push(BodySegment::Link {
                    label: trimmed.to_string(),
                    url: trimmed.to_string(),
                });
                rest = &after[trimmed.len()..];
            } else {
                push_text(&mut segments, candidate);
                rest = &after[raw_end..];
            }
        } else {
            push_text(&mut segments, rest);
            break;
        }
    }
    segments
}

fn push_text(segments: &mut Vec<BodySegment>, text: &str) {
    if text.is_empty() {
        return;
    }
    if let Some(BodySegment::Text(prev)) = segments.last_mut() {
        prev.push_str(text);
    } else {
        segments.push(BodySegment::Text(text.to_string()));
    }
}

fn parse_anchor_link(input: &str) -> Option<(String, String, usize)> {
    let lower = input.to_ascii_lowercase();
    if !(lower.starts_with("<a ") || lower.starts_with("<a\t") || lower.starts_with("<a\n")) {
        return None;
    }
    let open_end = input.find('>')?;
    let href = extract_href(&input[..open_end + 1])?;
    let after_open = &lower[open_end + 1..];
    let close_rel = after_open.find("</a>")?;
    let inner_raw = &input[open_end + 1..open_end + 1 + close_rel];
    let clean = strip_simple_tags(inner_raw).trim().to_string();
    let label = if clean.is_empty() {
        href.clone()
    } else {
        clean
    };
    Some((label, href, open_end + 1 + close_rel + 4))
}

/// Validate a plain HTTPS URL without embedded credentials.
pub fn is_safe_https_url(url: &str) -> bool {
    let trimmed = url.trim();
    let Some(rest) = trimmed.strip_prefix("https://") else {
        return false;
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    !authority.is_empty() && !authority.contains('@')
}

/// The local time of an RFC 3339 timestamp for a notification history row,
/// on the player's clock (`18:05` or `6:05 PM`). Empty when it does not parse.
pub fn format_notification_time(rfc3339: &str, use_24_hour: bool) -> String {
    crate::datetime::parse_instant(rfc3339)
        .map(|seconds| crate::datetime::clock(seconds, use_24_hour))
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n;
    use faf_domain::state::NotificationText;

    fn sample_item() -> ClientNotification {
        let mut params = BTreeMap::new();
        params.insert("login".into(), "Alice".into());
        ClientNotification {
            id: "n1".into(),
            kind: NotificationKind::FriendOnline,
            title: "Friend online".into(),
            body: "Alice is now online.".into(),
            created_at: "2026-01-01T00:00:00Z".into(),
            read: false,
            action: None,
            text: Some(NotificationText {
                key: "notifications.msg.friendOnline".into(),
                params,
                cause: None,
            }),
        }
    }

    #[test]
    fn translates_catalogue_entries_and_falls_back_when_absent() {
        let _guard = i18n::lock_language();
        i18n::set_language("de");
        let item = sample_item();
        assert_eq!(notification_title(&item), "Freund online");
        assert_eq!(notification_body(&item), "Alice ist jetzt online.");

        let notice = ClientNotification {
            kind: NotificationKind::ServerNotice,
            title: "Message from server".into(),
            body: "Maintenance at noon.".into(),
            text: Some(NotificationText::new("notifications.msg.serverInfo")),
            ..sample_item()
        };
        assert_eq!(notification_title(&notice), "Nachricht vom Server");
        assert_eq!(notification_body(&notice), "Maintenance at noon.");

        let no_text = ClientNotification {
            text: None,
            ..sample_item()
        };
        assert_eq!(notification_title(&no_text), "Friend online");
        i18n::set_language("en");
    }

    #[test]
    fn picks_plural_form_and_rewords_marked_failure_reasons() {
        let _guard = i18n::lock_language();
        i18n::set_language("en");

        let opponent = ClientNotification {
            kind: NotificationKind::QueueOpponent,
            text: Some(
                NotificationText::new("notifications.msg.queueOpponent")
                    .with("count", "1")
                    .with("teamSize", "2"),
            ),
            ..sample_item()
        };
        assert_eq!(
            notification_body(&opponent),
            "1 player near your rating is waiting in 2 vs 2."
        );

        let offline = "error sending request for url (https://example.invalid/release)";
        let upload = ClientNotification {
            kind: NotificationKind::Error,
            title: "Map publish failed".into(),
            body: offline.into(),
            text: Some(
                NotificationText::new("notifications.msg.mapNotPublished")
                    .with("name", "Dual Gap")
                    .with("reason", offline),
            ),
            ..sample_item()
        };
        let expected_offline = t("errors.cause.offline");
        assert_eq!(
            notification_body(&upload),
            format!(
                "Dual Gap could not be published: {}. Open the upload again to retry.",
                expected_offline.trim_end_matches('.')
            )
        );
        assert_eq!(notification_body_detail(&upload).as_deref(), Some(offline));

        let named_cause = ClientNotification {
            kind: NotificationKind::Error,
            title: "Could not start the search".into(),
            body: "the lobby went away".into(),
            text: Some(
                NotificationText::new("notifications.msg.searchFailed")
                    .with("reason", "the lobby went away")
                    .with_cause(FailureCause::LobbyDisconnected),
            ),
            ..sample_item()
        };
        assert_eq!(
            notification_body(&named_cause),
            t("errors.cause.lobbyDisconnected")
        );
        assert_eq!(
            notification_body_detail(&named_cause).as_deref(),
            Some("the lobby went away")
        );
    }

    #[test]
    fn strips_html_and_parses_links() {
        assert_eq!(
            strip_html_tags("Visit <a href=\"https://faforever.com\">FAF</a> now"),
            "Visit FAF (https://faforever.com) now"
        );
        assert_eq!(
            strip_html_tags("<a href=\"https://faforever.com\">https://faforever.com</a>"),
            "https://faforever.com"
        );
        let segs = parse_body_segments("See https://faforever.com for details");
        assert_eq!(
            segs,
            vec![
                BodySegment::Text("See ".into()),
                BodySegment::Link {
                    label: "https://faforever.com".into(),
                    url: "https://faforever.com".into(),
                },
                BodySegment::Text(" for details".into()),
            ]
        );
    }
}
