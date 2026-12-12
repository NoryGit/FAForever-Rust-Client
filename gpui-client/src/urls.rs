//! Web addresses from catalogues, services and people, checked before the
//! client draws or opens them.

use gpui_kit::http_client::Url;

/// An ordinary HTTPS address, for an external link or a picture: a host, no
/// user name or password and no port. Anything else gives `None`.
pub fn https_link(value: &str) -> Option<String> {
    let url = Url::parse(value.trim()).ok()?;
    (url.scheme() == "https"
        && url.host_str().is_some()
        && url.username().is_empty()
        && url.password().is_none()
        && url.port().is_none())
    .then(|| url.into())
}

/// A picture address from a service catalogue, with `http` raised to `https`
/// (the content servers answer both). Other schemes give `None`.
pub fn upgraded_https(raw: &str) -> Option<String> {
    let mut url = Url::parse(raw.trim()).ok()?;
    if url.scheme() == "http" {
        url.set_scheme("https").ok()?;
    }
    (url.scheme() == "https").then(|| url.into())
}

#[cfg(test)]
mod tests {
    use super::{https_link, upgraded_https};

    #[test]
    fn links_must_be_plain_https() {
        assert_eq!(
            https_link(" https://faforever.com/a?b=1 ").as_deref(),
            Some("https://faforever.com/a?b=1")
        );
        assert!(https_link("http://faforever.com").is_none());
        assert!(https_link("https://user:secret@faforever.com").is_none());
        assert!(https_link("https://faforever.com:8443/").is_none());
        assert!(https_link("javascript:alert(1)").is_none());
        assert!(https_link("not an address").is_none());
    }

    #[test]
    fn catalogue_pictures_are_raised_to_https() {
        assert_eq!(
            upgraded_https("http://content.faforever.com/a.png").as_deref(),
            Some("https://content.faforever.com/a.png")
        );
        assert_eq!(
            upgraded_https("https://content.faforever.com/a.png").as_deref(),
            Some("https://content.faforever.com/a.png")
        );
        assert!(upgraded_https("file:///etc/passwd").is_none());
        assert!(upgraded_https("").is_none());
    }
}
