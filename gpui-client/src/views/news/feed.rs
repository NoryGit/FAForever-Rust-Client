//! The news hub's posts, read from the files the website's own news hub page
//! reads (`/data/newshub.json` and `/data/tournament-news.json` on
//! www.faforever.com), so the tab shows the same stories in the same order.
//!
//! The posts carry HTML a person wrote. It is reduced to plain text with the
//! core's `to_plain_text` before anything is drawn, and only `https://`
//! addresses are kept for links and pictures.

use std::sync::Arc;

use faf_domain::protocol::markup::{first_link_url, to_plain_text};
use gpui_kit::http_client::{AsyncBody, HttpClient, Inner, Request};
use serde_json::Value;

use crate::datetime;
use crate::http::Unqueued;

/// The page the tab stands in for, opened by "Open in browser".
pub const NEWS_HUB_URL: &str = "https://www.faforever.com/newshub";
/// The posts, featured story first.
const POSTS_URL: &str = "https://www.faforever.com/data/newshub.json";
/// The boxes under the stories: news requests, community game night.
const COMMUNITY_URL: &str = "https://www.faforever.com/data/tournament-news.json";

/// One story.
#[derive(Debug, Clone, PartialEq)]
pub struct Post {
    pub title: String,
    pub text: String,
    /// The day it was posted, written for the client language; empty when
    /// the post has no readable date.
    pub date: String,
    /// Where the story leads (a tournament, a forum thread, the post).
    pub link: Option<String>,
    pub picture: Option<String>,
}

/// One of the boxes under the stories.
#[derive(Debug, Clone, PartialEq)]
pub struct Invitation {
    pub title: String,
    pub text: String,
    pub link: String,
}

/// What the news hub holds right now.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Feed {
    pub posts: Vec<Post>,
    pub invitations: Vec<Invitation>,
}

/// Fetch both files. The stories are the tab; the boxes under them are a
/// bonus, so a failure there leaves them out rather than failing the tab.
pub async fn fetch(client: Arc<dyn HttpClient>) -> anyhow::Result<Feed> {
    let stories = async { parse_posts(&get(&client, POSTS_URL).await?) };
    let community = async {
        Ok::<_, anyhow::Error>(match get(&client, COMMUNITY_URL).await {
            Ok(body) => parse_invitations(&body),
            Err(_) => Vec::new(),
        })
    };
    // A story failure still returns immediately. The optional file cannot
    // fail the tab or make a failed story request wait for its timeout.
    let (posts, invitations) = tokio::try_join!(stories, community)?;
    Ok(Feed { posts, invitations })
}

/// The body of an `https` GET, through the client GPUI loads pictures with
/// (`crate::http`), which holds the whole body in memory under its size cap.
/// Marked [`Unqueued`] so a backlog of pictures never delays the feed.
async fn get(client: &Arc<dyn HttpClient>, url: &str) -> anyhow::Result<Vec<u8>> {
    let request = Request::get(url)
        .extension(Unqueued)
        .body(AsyncBody::empty())?;
    let response = client.send(request).await?;
    if !response.status().is_success() {
        anyhow::bail!("{url} answered {}", response.status());
    }
    match response.into_body().0 {
        Inner::Bytes(body) => Ok(body.into_inner().to_vec()),
        Inner::Empty => Ok(Vec::new()),
        Inner::AsyncReader(_) => anyhow::bail!("{url} answered with a stream"),
    }
}

/// An `https://` address from a JSON field, or `None`.
fn https(value: Option<&Value>) -> Option<String> {
    let url = value?.as_str()?.trim();
    (url.starts_with("https://") && !url.contains(['<', '>', '"', ' '])).then(|| url.to_owned())
}

/// The stories in `newshub.json`, in the order the file gives them (the
/// news hub's own: the featured story first). An entry without a title is
/// skipped; a file that is not a list of entries is an error.
pub fn parse_posts(body: &[u8]) -> anyhow::Result<Vec<Post>> {
    let Value::Array(entries) = serde_json::from_slice(body)? else {
        anyhow::bail!("the news hub file is not a list");
    };
    Ok(entries
        .iter()
        .filter_map(|entry| {
            let title = to_plain_text(entry.get("title")?.as_str()?);
            if title.is_empty() {
                return None;
            }
            let text = entry
                .get("content")
                .and_then(Value::as_str)
                .map(to_plain_text)
                .unwrap_or_default();
            // WordPress writes the site's local time without a zone, so only
            // the day is shown, unshifted.
            let date = entry
                .get("date")
                .and_then(Value::as_str)
                .and_then(|date| date.get(..10))
                .map(|day| datetime::short_date_of(day, ""))
                .unwrap_or_default();
            Some(Post {
                title,
                text,
                date,
                link: https(entry.get("link")),
                picture: https(entry.get("media")),
            })
        })
        .collect())
}

/// The boxes in `tournament-news.json`: each entry's `content` is HTML with
/// one link per box, its first paragraph the heading and the rest the text.
/// Anything that does not read that way is left out.
pub fn parse_invitations(body: &[u8]) -> Vec<Invitation> {
    let Ok(Value::Array(entries)) = serde_json::from_slice::<Value>(body) else {
        return Vec::new();
    };
    entries
        .iter()
        .filter_map(|entry| entry.get("content")?.as_str())
        .flat_map(invitations_in)
        .collect()
}

fn invitations_in(html: &str) -> Vec<Invitation> {
    let mut found = Vec::new();
    let mut rest = html;
    while let Some(start) = rest.find("<a ") {
        let anchor = &rest[start..];
        let end = anchor.find("</a>").unwrap_or(anchor.len());
        let (whole, after) = anchor.split_at(end);
        rest = after;
        let link = first_link_url(whole);
        let Some(open) = whole.find('>') else {
            continue;
        };
        let mut paragraphs = whole[open + 1..]
            .split("</p>")
            .map(to_plain_text)
            .filter(|text| !text.is_empty());
        let Some(title) = paragraphs.next() else {
            continue;
        };
        let text = paragraphs.collect::<Vec<_>>().join(" ");
        if !link.is_empty() {
            found.push(Invitation { title, text, link });
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_stories_in_the_hubs_order_as_plain_text() {
        let body = br#"[
            {"title":"Cup &#8211; 2v2","content":"<p>Sign up by <b>Friday</b>.</p>",
             "date":"2026-11-16T09:53:41","link":"https://tournaments.example/t/1",
             "media":"https://site.example/cup.jpg","sortIndex":"1000"},
            {"title":"Second","content":"","date":"not a date",
             "link":"http://plain.example/","media":""},
            {"title":"","content":"<p>No title</p>"}
        ]"#;
        let posts = parse_posts(body).unwrap();
        assert_eq!(posts.len(), 2);
        assert_eq!(posts[0].title, "Cup \u{2013} 2v2");
        assert_eq!(posts[0].text, "Sign up by Friday.");
        assert!(!posts[0].date.is_empty());
        assert_eq!(
            posts[0].link.as_deref(),
            Some("https://tournaments.example/t/1")
        );
        assert_eq!(
            posts[0].picture.as_deref(),
            Some("https://site.example/cup.jpg")
        );
        assert_eq!(posts[1].title, "Second");
        assert_eq!(posts[1].date, "");
        assert_eq!(posts[1].link, None, "only https links are opened");
        assert_eq!(posts[1].picture, None);
    }

    #[test]
    fn a_file_that_is_not_a_list_is_an_error() {
        assert!(parse_posts(b"{}").is_err());
        assert!(parse_posts(b"<html>").is_err());
        assert_eq!(parse_posts(b"[]").unwrap(), Vec::new());
    }

    #[test]
    fn reads_one_box_per_link_with_its_heading_and_text() {
        let body = br#"[{"content":"\n<a class=\"column6\" href=\"https://chat.example/requests\" rel=\"noopener\">\n<p>Planning an event?</p>\n<p>Ask for a news post.</p>\n<p>It shows up here.</p>\n</a>\n<a href=\"https://forum.example/night\"><p>Game night</p><p>Every other week.</p></a>\n<a href=\"javascript:alert(1)\"><p>Bad</p></a>\n<p class=\"wp-block-paragraph\"></p>\n","category":[638]}]"#;
        let found = parse_invitations(body);
        assert_eq!(
            found,
            vec![
                Invitation {
                    title: "Planning an event?".into(),
                    text: "Ask for a news post. It shows up here.".into(),
                    link: "https://chat.example/requests".into(),
                },
                Invitation {
                    title: "Game night".into(),
                    text: "Every other week.".into(),
                    link: "https://forum.example/night".into(),
                },
            ]
        );
        assert!(parse_invitations(b"nonsense").is_empty());
    }
}
