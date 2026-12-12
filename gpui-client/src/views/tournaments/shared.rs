//! Presentation shared by the tournament frame, detail, bracket and consoles.

pub mod display;
mod prompts;
mod rich;
mod roster;

use reqwest::Url;

pub use prompts::{ask_confirm, ask_text, TextOptions};
#[allow(unused_imports)] // Also used by the imported bracket and rating requirements.
pub use rich::rich_line;
pub use roster::{entrant_name, player_chip};
// The other detail sections can reuse the entrant table.
#[allow(unused_imports)]
pub use roster::{PlayerTable, PlayerTableAction};

pub use crate::urls::https_link as https_url;

/// A service-owned asset. Keep the resolved URL on the service's origin.
pub fn asset_url(asset_base: &str, rooted_path: &str) -> Option<String> {
    if !rooted_path.starts_with('/') || rooted_path.starts_with("//") || rooted_path.contains('\\')
    {
        return None;
    }
    let base = Url::parse(&https_url(asset_base)?).ok()?;
    let asset = base.join(rooted_path).ok()?;
    (base.origin() == asset.origin()).then(|| asset.into())
}

/// The first organiser upload used in the event briefing supplies the banner.
pub fn hero_banner(description: &str, asset_base: &str) -> Option<String> {
    description
        .match_indices("](/desc-images/")
        .find_map(|(at, _)| {
            let (path, _) = description[at + 2..].split_once(')')?;
            if path == "/desc-images/" || path.chars().any(char::is_whitespace) {
                return None;
            }
            let url = asset_url(asset_base, path)?;
            // Joining canonicalises dot segments and escaped dot segments.
            let asset = Url::parse(&url).ok()?;
            asset
                .path()
                .strip_prefix("/desc-images/")
                .filter(|path| !path.is_empty())
                .map(|_| url)
        })
}

/// A qualifying bracket's round: "Qualifying bracket Round 2", as the web's
/// `roundKeyLabel` and `roundName` write it.
pub fn qualifier_round(side: faf_domain::state::BracketSide, round: i32) -> String {
    let side = if side == faf_domain::state::BracketSide::QualifierLosers {
        "tournaments.bracket.qualifierLosers"
    } else {
        "tournaments.bracket.qualifierWinners"
    };
    format!(
        "{} {}",
        crate::i18n::t(side),
        crate::i18n::t_args(
            "tournaments.bracket.round",
            &[("round", &round.to_string())]
        )
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tournament_assets_require_an_ordinary_https_origin() {
        let origin = "https://tournaments.example.invalid/";
        assert_eq!(
            hero_banner(
                "![external](https://external.example.invalid/photo.png) ![banner](/desc-images/event.png)",
                origin,
            )
            .as_deref(),
            Some("https://tournaments.example.invalid/desc-images/event.png")
        );
        assert!(hero_banner("[image](/desc-images/%2e%2e/elsewhere.png)", origin).is_none());
        assert!(asset_url(origin, "//external.example.invalid/photo.png").is_none());
        assert!(asset_url(origin, "/\\external.example.invalid/photo.png").is_none());
        assert!(https_url("https://account@tournaments.example.invalid/").is_none());
        assert!(https_url("https://tournaments.example.invalid:8443/").is_none());
        assert!(https_url("http://tournaments.example.invalid/").is_none());
    }
}
