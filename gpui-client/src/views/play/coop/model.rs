//! Pure co-op mission, scenario, game-list, failure-recovery and formatting
//! rules for the native Play tab's Co-op mode.

use std::cmp::Ordering;

use faf_domain::state::{
    CoopCategory, CoopFaction, CoopMission, CoopScenario, Game, LobbyStatus, RequestFailureKind,
};

use crate::i18n::{t, t_args};

use super::super::browser;

/// Bucket for missions that no campaign claims. Only offered when at least one
/// mission has `scenario_id == None`.
pub(super) const NO_CAMPAIGN: i32 = -1;

/// Why the open co-op games list is empty, deciding what copy and action the
/// empty state shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum CoopEmptyReason {
    Disconnected,
    Connecting,
    None,
    Filtered,
}

/// Recovery action offered on a failed co-op catalog or leaderboard load.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum CoopFailureAction {
    SignOut,
    Retry,
    None,
}

/// A co-op game listed by the lobby, excluding matchmaker games.
pub(super) fn is_open_coop_game(game: &Game) -> bool {
    browser::coop_game(game) && !browser::matchmaker_game(game)
}

/// Decide why the filtered co-op list is empty. `open_games` is the count of
/// open co-op games before search and filters.
pub(super) fn coop_empty_reason(status: LobbyStatus, open_games: usize) -> CoopEmptyReason {
    match status {
        LobbyStatus::Disconnected => CoopEmptyReason::Disconnected,
        LobbyStatus::Connecting => CoopEmptyReason::Connecting,
        LobbyStatus::Connected => {
            if open_games == 0 {
                CoopEmptyReason::None
            } else {
                CoopEmptyReason::Filtered
            }
        }
    }
}

/// The game Join acts on: the picked game while it is still visible, and never
/// a stand-in from another row.
pub(super) fn joinable_coop_game(games: &[Game], selected_id: Option<i32>) -> Option<&Game> {
    let id = selected_id?;
    games.iter().find(|game| game.id == id)
}

/// Keep failure recovery policy independent of presentation.
pub(super) fn coop_failure_action(kind: RequestFailureKind) -> CoopFailureAction {
    match kind {
        RequestFailureKind::Unauthorized => CoopFailureAction::SignOut,
        RequestFailureKind::Offline | RequestFailureKind::Unexpected => CoopFailureAction::Retry,
        RequestFailureKind::NotFound | RequestFailureKind::Rejected => CoopFailureAction::None,
    }
}

fn category_rank(category: CoopCategory) -> u8 {
    match category {
        CoopCategory::Sc => 0,
        CoopCategory::Scfa => 1,
        CoopCategory::Custom => 2,
    }
}

pub(super) fn faction_rank(faction: CoopFaction) -> u8 {
    match faction {
        CoopFaction::Uef => 0,
        CoopFaction::Cybran => 1,
        CoopFaction::Aeon => 2,
        CoopFaction::Seraphim => 3,
        CoopFaction::Custom => 4,
    }
}

/// Campaigns ordered by game category (vanilla SC, SCFA, custom), then API
/// `order`, then faction rank, then name.
pub(super) fn sort_coop_scenarios(scenarios: &[CoopScenario]) -> Vec<CoopScenario> {
    let mut sorted = scenarios.to_vec();
    sorted.sort_by(|a, b| {
        category_rank(a.category)
            .cmp(&category_rank(b.category))
            .then_with(|| a.order.cmp(&b.order))
            .then_with(|| faction_rank(a.faction).cmp(&faction_rank(b.faction)))
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    sorted
}

/// Missions ordered by campaign `order`, then name.
pub(super) fn sort_coop_missions(missions: &[CoopMission]) -> Vec<CoopMission> {
    let mut sorted = missions.to_vec();
    sorted.sort_by(compare_coop_missions);
    sorted
}

fn compare_coop_missions(a: &CoopMission, b: &CoopMission) -> Ordering {
    a.order
        .cmp(&b.order)
        .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
}

/// Badge slug next to a campaign name (`lobby.coop.badge.<slug>`).
pub(super) fn scenario_badge(scenario: &CoopScenario) -> &'static str {
    match scenario.faction {
        CoopFaction::Uef => "uef",
        CoopFaction::Cybran => "cybran",
        CoopFaction::Aeon => "aeon",
        CoopFaction::Seraphim => "seraphim",
        CoopFaction::Custom => match scenario.category {
            CoopCategory::Custom => "custom",
            CoopCategory::Sc | CoopCategory::Scfa => "official",
        },
    }
}

/// Theme colour token name for a scenario badge or faction, or `None` for the
/// neutral muted colour.
pub(super) fn faction_color_token(faction: CoopFaction) -> Option<&'static str> {
    match faction {
        CoopFaction::Uef => Some("faction-uef"),
        CoopFaction::Cybran => Some("faction-cybran"),
        CoopFaction::Aeon => Some("faction-aeon"),
        CoopFaction::Seraphim => Some("faction-seraphim"),
        CoopFaction::Custom => None,
    }
}

/// Canonical campaign names localized from the catalogue, falling back to the
/// API's name for community campaigns.
pub(super) fn display_scenario_name(scenario: &CoopScenario) -> String {
    let key = match scenario.name.trim().to_ascii_lowercase().as_str() {
        "vanilla uef campaign" => Some("lobby.coop.vanillaUefCampaignName"),
        "vanilla cybran campaign" => Some("lobby.coop.vanillaCybranCampaignName"),
        "vanilla aeon campaign" => Some("lobby.coop.vanillaAeonCampaignName"),
        "forged alliance campaign" => Some("lobby.coop.scfaCampaignName"),
        "coalition campaign" => Some("lobby.coop.coalitionCampaignName"),
        "seraphim campaign" => Some("lobby.coop.seraphimCampaignName"),
        "standalone missions" => Some("lobby.coop.standaloneMissionsName"),
        _ => None,
    };
    key.map(t).unwrap_or_else(|| scenario.name.clone())
}

/// Dropdown option label for a campaign: `<name> (<badge>)`.
pub(super) fn display_scenario_option_label(scenario: &CoopScenario) -> String {
    let name = display_scenario_name(scenario);
    let badge_key = format!("lobby.coop.badge.{}", scenario_badge(scenario));
    let badge = t(&badge_key);
    t_args(
        "lobby.coop.campaignOption",
        &[("name", &name), ("badge", &badge)],
    )
}

fn coop_mission_folder_key(map_folder_name: &str) -> String {
    let file = map_folder_name
        .trim()
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    if let Some((stem, version)) = file.rsplit_once(".v") {
        if !version.is_empty() && version.bytes().all(|b| b.is_ascii_digit()) {
            return stem.to_owned();
        }
    }
    file
}

fn mission_message_keys(map_folder_name: &str) -> Option<(&'static str, Option<&'static str>)> {
    match coop_mission_folder_key(map_folder_name).as_str() {
        "scca_coop_a01" => Some((
            "lobby.coop.mission.scca_coop_a01.name",
            Some("lobby.coop.mission.scca_coop_a01.description"),
        )),
        "scca_coop_a02" => Some((
            "lobby.coop.mission.scca_coop_a02.name",
            Some("lobby.coop.mission.scca_coop_a02.description"),
        )),
        "scca_coop_a03" => Some((
            "lobby.coop.mission.scca_coop_a03.name",
            Some("lobby.coop.mission.scca_coop_a03.description"),
        )),
        "scca_coop_a04" => Some((
            "lobby.coop.mission.scca_coop_a04.name",
            Some("lobby.coop.mission.scca_coop_a04.description"),
        )),
        "scca_coop_a05" => Some((
            "lobby.coop.mission.scca_coop_a05.name",
            Some("lobby.coop.mission.scca_coop_a05.description"),
        )),
        "scca_coop_a06" => Some((
            "lobby.coop.mission.scca_coop_a06.name",
            Some("lobby.coop.mission.scca_coop_a06.description"),
        )),
        "scca_coop_e01" => Some((
            "lobby.coop.mission.scca_coop_e01.name",
            Some("lobby.coop.mission.scca_coop_e01.description"),
        )),
        "scca_coop_e02" => Some((
            "lobby.coop.mission.scca_coop_e02.name",
            Some("lobby.coop.mission.scca_coop_e02.description"),
        )),
        "scca_coop_e03" => Some((
            "lobby.coop.mission.scca_coop_e03.name",
            Some("lobby.coop.mission.scca_coop_e03.description"),
        )),
        "scca_coop_e04" => Some((
            "lobby.coop.mission.scca_coop_e04.name",
            Some("lobby.coop.mission.scca_coop_e04.description"),
        )),
        "scca_coop_e05" => Some((
            "lobby.coop.mission.scca_coop_e05.name",
            Some("lobby.coop.mission.scca_coop_e05.description"),
        )),
        "scca_coop_e06" => Some((
            "lobby.coop.mission.scca_coop_e06.name",
            Some("lobby.coop.mission.scca_coop_e06.description"),
        )),
        "scca_coop_r01" => Some((
            "lobby.coop.mission.scca_coop_r01.name",
            Some("lobby.coop.mission.scca_coop_r01.description"),
        )),
        "scca_coop_r02" => Some((
            "lobby.coop.mission.scca_coop_r02.name",
            Some("lobby.coop.mission.scca_coop_r02.description"),
        )),
        "scca_coop_r03" => Some((
            "lobby.coop.mission.scca_coop_r03.name",
            Some("lobby.coop.mission.scca_coop_r03.description"),
        )),
        "scca_coop_r04" => Some((
            "lobby.coop.mission.scca_coop_r04.name",
            Some("lobby.coop.mission.scca_coop_r04.description"),
        )),
        "scca_coop_r05" => Some((
            "lobby.coop.mission.scca_coop_r05.name",
            Some("lobby.coop.mission.scca_coop_r05.description"),
        )),
        "scca_coop_r06" => Some((
            "lobby.coop.mission.scca_coop_r06.name",
            Some("lobby.coop.mission.scca_coop_r06.description"),
        )),
        "x1ca_coop_001" => Some((
            "lobby.coop.mission.x1ca_coop_001.name",
            Some("lobby.coop.mission.x1ca_coop_001.description"),
        )),
        "x1ca_coop_002" => Some((
            "lobby.coop.mission.x1ca_coop_002.name",
            Some("lobby.coop.mission.x1ca_coop_002.description"),
        )),
        "x1ca_coop_003" => Some((
            "lobby.coop.mission.x1ca_coop_003.name",
            Some("lobby.coop.mission.x1ca_coop_003.description"),
        )),
        "x1ca_coop_004" => Some((
            "lobby.coop.mission.x1ca_coop_004.name",
            Some("lobby.coop.mission.x1ca_coop_004.description"),
        )),
        "x1ca_coop_005" => Some((
            "lobby.coop.mission.x1ca_coop_005.name",
            Some("lobby.coop.mission.x1ca_coop_005.description"),
        )),
        "x1ca_coop_006" => Some((
            "lobby.coop.mission.x1ca_coop_006.name",
            Some("lobby.coop.mission.x1ca_coop_006.description"),
        )),
        "faf_coop_fort_clarke_assault" => Some((
            "lobby.coop.mission.faf_coop_fort_clarke_assault.name",
            Some("lobby.coop.mission.faf_coop_fort_clarke_assault.description"),
        )),
        "faf_coop_havens_invasion" => Some((
            "lobby.coop.mission.faf_coop_havens_invasion.name",
            Some("lobby.coop.mission.faf_coop_havens_invasion.description"),
        )),
        "faf_coop_novax_station_assault" => Some((
            "lobby.coop.mission.faf_coop_novax_station_assault.name",
            Some("lobby.coop.mission.faf_coop_novax_station_assault.description"),
        )),
        "faf_coop_operation_blockade" => Some((
            "lobby.coop.mission.faf_coop_operation_blockade.name",
            Some("lobby.coop.mission.faf_coop_operation_blockade.description"),
        )),
        "faf_coop_operation_golden_crystals" => Some((
            "lobby.coop.mission.faf_coop_operation_golden_crystals.name",
            Some("lobby.coop.mission.faf_coop_operation_golden_crystals.description"),
        )),
        "faf_coop_operation_holy_raid" => Some((
            "lobby.coop.mission.faf_coop_operation_holy_raid.name",
            Some("lobby.coop.mission.faf_coop_operation_holy_raid.description"),
        )),
        "faf_coop_operation_ioz_shavoh_kael" => Some((
            "lobby.coop.mission.faf_coop_operation_ioz_shavoh_kael.name",
            Some("lobby.coop.mission.faf_coop_operation_ioz_shavoh_kael.description"),
        )),
        "faf_coop_operation_overlord_surth_velsok" => Some((
            "lobby.coop.mission.faf_coop_operation_overlord_surth_velsok.name",
            Some("lobby.coop.mission.faf_coop_operation_overlord_surth_velsok.description"),
        )),
        "faf_coop_operation_rebels_rest" => Some((
            "lobby.coop.mission.faf_coop_operation_rebels_rest.name",
            Some("lobby.coop.mission.faf_coop_operation_rebels_rest.description"),
        )),
        "faf_coop_operation_red_revenge" => Some((
            "lobby.coop.mission.faf_coop_operation_red_revenge.name",
            Some("lobby.coop.mission.faf_coop_operation_red_revenge.description"),
        )),
        "faf_coop_operation_rescue" => Some((
            "lobby.coop.mission.faf_coop_operation_rescue.name",
            Some("lobby.coop.mission.faf_coop_operation_rescue.description"),
        )),
        "faf_coop_operation_tha_atha_aez" => Some((
            "lobby.coop.mission.faf_coop_operation_tha_atha_aez.name",
            Some("lobby.coop.mission.faf_coop_operation_tha_atha_aez.description"),
        )),
        "faf_coop_operation_tight_spot" => Some((
            "lobby.coop.mission.faf_coop_operation_tight_spot.name",
            Some("lobby.coop.mission.faf_coop_operation_tight_spot.description"),
        )),
        "faf_coop_operation_trident" => {
            Some(("lobby.coop.mission.faf_coop_operation_trident.name", None))
        }
        "faf_coop_operation_uhthe_thuum_qai" => Some((
            "lobby.coop.mission.faf_coop_operation_uhthe_thuum_qai.name",
            Some("lobby.coop.mission.faf_coop_operation_uhthe_thuum_qai.description"),
        )),
        "faf_coop_operation_yath_aez" => Some((
            "lobby.coop.mission.faf_coop_operation_yath_aez.name",
            Some("lobby.coop.mission.faf_coop_operation_yath_aez.description"),
        )),
        "faf_coop_prothyon_16" => Some((
            "lobby.coop.mission.faf_coop_prothyon_16.name",
            Some("lobby.coop.mission.faf_coop_prothyon_16.description"),
        )),
        "faf_coop_theta_civilian_rescue" => Some((
            "lobby.coop.mission.faf_coop_theta_civilian_rescue.name",
            Some("lobby.coop.mission.faf_coop_theta_civilian_rescue.description"),
        )),
        _ => None,
    }
}

/// Translate a co-op mission's display name, keeping the API name as fallback.
pub(super) fn translate_coop_mission_name(map_folder_name: &str, mission_name: &str) -> String {
    let Some((name_key, _)) = mission_message_keys(map_folder_name) else {
        return mission_name.to_owned();
    };
    let translated = t(name_key);
    if translated == name_key {
        mission_name.to_owned()
    } else {
        translated
    }
}

/// Translate a co-op mission's briefing, keeping the API text as fallback.
pub(super) fn translate_coop_mission_description(map_folder_name: &str, source: &str) -> String {
    let Some((_, Some(desc_key))) = mission_message_keys(map_folder_name) else {
        return source.to_owned();
    };
    let translated = t(desc_key);
    if translated == desc_key {
        source.to_owned()
    } else {
        translated
    }
}

/// Seconds formatted as `h:mm:ss` or `m:ss` for the co-op record board.
pub(super) fn format_duration(seconds: u32) -> String {
    let hours = seconds / 3600;
    let minutes = (seconds % 3600) / 60;
    let secs = seconds % 60;
    if hours > 0 {
        format!("{hours}:{minutes:02}:{secs:02}")
    } else {
        format!("{minutes}:{secs:02}")
    }
}

/// A Unix second as a local date with a short month name (`Jan 1, 2026`).
pub(super) fn format_short_date(unix_seconds: u32) -> String {
    crate::datetime::short_date(i64::from(unix_seconds))
}

pub(in crate::views::play) use crate::errors::plain_error;

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use faf_domain::state::{
        CoopCategory, CoopFaction, CoopMission, CoopScenario, Game, LobbyStatus, RequestFailureKind,
    };

    use crate::i18n::t_in;

    use super::{
        coop_empty_reason, coop_failure_action, display_scenario_name,
        display_scenario_option_label, format_duration, format_short_date, is_open_coop_game,
        joinable_coop_game, scenario_badge, sort_coop_missions, sort_coop_scenarios,
        translate_coop_mission_name, CoopEmptyReason, CoopFailureAction,
    };

    fn game(id: i32, mod_name: &str, game_type: &str, visibility: &str) -> Game {
        Game {
            id,
            title: "Operation Black Day".into(),
            host: "Commander".into(),
            players: 1,
            max_players: 4,
            map: "scca_coop_r03.v0021".into(),
            mod_name: mod_name.into(),
            average_rating: 0,
            rating_type: "global".into(),
            password_protected: false,
            visibility: visibility.into(),
            game_type: game_type.into(),
            launched_at: None,
            hosted_at: None,
            rating_min: None,
            rating_max: None,
            enforce_rating_range: false,
            teams: BTreeMap::new(),
            sim_mods: BTreeMap::new(),
        }
    }

    fn scenario(
        name: &str,
        faction: CoopFaction,
        category: CoopCategory,
        order: i32,
    ) -> CoopScenario {
        CoopScenario {
            id: order,
            name: name.into(),
            description: String::new(),
            order,
            faction,
            category,
        }
    }

    fn mission(id: i32, name: &str, order: i32) -> CoopMission {
        CoopMission {
            id,
            name: name.into(),
            description: String::new(),
            version: 1,
            download_url: String::new(),
            thumbnail_url_small: String::new(),
            thumbnail_url_large: String::new(),
            map_folder_name: format!("scca_coop_{id}"),
            scenario_id: Some(1),
            order,
        }
    }

    #[test]
    fn coop_empty_reason_distinguishes_offline_empty_and_filtered() {
        assert_eq!(
            coop_empty_reason(LobbyStatus::Disconnected, 3),
            CoopEmptyReason::Disconnected
        );
        assert_eq!(
            coop_empty_reason(LobbyStatus::Connecting, 0),
            CoopEmptyReason::Connecting
        );
        assert_eq!(
            coop_empty_reason(LobbyStatus::Connected, 0),
            CoopEmptyReason::None
        );
        assert_eq!(
            coop_empty_reason(LobbyStatus::Connected, 2),
            CoopEmptyReason::Filtered
        );
    }

    #[test]
    fn open_coop_games_exclude_matchmaker_and_custom_games() {
        assert!(is_open_coop_game(&game(1, "coop", "coop", "public")));
        assert!(is_open_coop_game(&game(2, "coop", "custom", "public")));
        assert!(!is_open_coop_game(&game(3, "coop", "coop", "matchmaker")));
        assert!(!is_open_coop_game(&game(4, "faf", "custom", "public")));
    }

    #[test]
    fn joinable_game_never_falls_back_to_another_row() {
        let games = vec![
            game(1, "coop", "coop", "public"),
            game(2, "coop", "coop", "public"),
        ];
        assert_eq!(joinable_coop_game(&games, Some(2)).map(|g| g.id), Some(2));
        assert!(joinable_coop_game(&games, None).is_none());
        assert!(joinable_coop_game(&games, Some(9)).is_none());
    }

    #[test]
    fn coop_failure_recovery_maps_every_kind() {
        assert_eq!(
            coop_failure_action(RequestFailureKind::Unauthorized),
            CoopFailureAction::SignOut
        );
        assert_eq!(
            coop_failure_action(RequestFailureKind::Offline),
            CoopFailureAction::Retry
        );
        assert_eq!(
            coop_failure_action(RequestFailureKind::Unexpected),
            CoopFailureAction::Retry
        );
        assert_eq!(
            coop_failure_action(RequestFailureKind::NotFound),
            CoopFailureAction::None
        );
        assert_eq!(
            coop_failure_action(RequestFailureKind::Rejected),
            CoopFailureAction::None
        );
    }

    #[test]
    fn coop_scenarios_and_missions_sort_by_category_and_campaign_order() {
        let catalog = vec![
            scenario(
                "Seraphim Campaign",
                CoopFaction::Seraphim,
                CoopCategory::Custom,
                6,
            ),
            scenario(
                "Vanilla Aeon Campaign",
                CoopFaction::Aeon,
                CoopCategory::Sc,
                3,
            ),
            scenario(
                "Forged Alliance Campaign",
                CoopFaction::Custom,
                CoopCategory::Scfa,
                4,
            ),
            scenario(
                "Vanilla UEF Campaign",
                CoopFaction::Uef,
                CoopCategory::Sc,
                1,
            ),
            scenario(
                "Coalition Campaign",
                CoopFaction::Custom,
                CoopCategory::Custom,
                5,
            ),
            scenario(
                "Vanilla Cybran Campaign",
                CoopFaction::Cybran,
                CoopCategory::Sc,
                2,
            ),
        ];
        let names: Vec<String> = sort_coop_scenarios(&catalog)
            .into_iter()
            .map(|entry| entry.name)
            .collect();
        assert_eq!(
            names,
            vec![
                "Vanilla UEF Campaign",
                "Vanilla Cybran Campaign",
                "Vanilla Aeon Campaign",
                "Forged Alliance Campaign",
                "Coalition Campaign",
                "Seraphim Campaign",
            ]
        );

        let unordered: Vec<CoopScenario> = catalog
            .into_iter()
            .map(|mut entry| {
                entry.order = 0;
                entry
            })
            .collect();
        let categories: Vec<CoopCategory> = sort_coop_scenarios(&unordered)
            .into_iter()
            .map(|entry| entry.category)
            .collect();
        assert_eq!(
            categories,
            vec![
                CoopCategory::Sc,
                CoopCategory::Sc,
                CoopCategory::Sc,
                CoopCategory::Scfa,
                CoopCategory::Custom,
                CoopCategory::Custom,
            ]
        );

        assert_eq!(
            scenario_badge(&scenario(
                "Forged Alliance Campaign",
                CoopFaction::Custom,
                CoopCategory::Scfa,
                1
            )),
            "official"
        );
        assert_eq!(
            scenario_badge(&scenario(
                "Coalition Campaign",
                CoopFaction::Custom,
                CoopCategory::Custom,
                1
            )),
            "custom"
        );

        let missions = vec![
            mission(1, "Operation Blockade", 3),
            mission(2, "Black Day", 1),
            mission(3, "Operation Rescue", 2),
        ];
        let ordered: Vec<String> = sort_coop_missions(&missions)
            .into_iter()
            .map(|m| m.name)
            .collect();
        assert_eq!(
            ordered,
            vec!["Black Day", "Operation Rescue", "Operation Blockade"]
        );
    }

    #[test]
    fn scenario_and_mission_labels_translate_and_format_times() {
        let uef = scenario(
            "Vanilla UEF Campaign",
            CoopFaction::Uef,
            CoopCategory::Sc,
            1,
        );
        let scfa = scenario(
            "Forged Alliance Campaign",
            CoopFaction::Custom,
            CoopCategory::Scfa,
            2,
        );
        assert_eq!(display_scenario_name(&uef), "Vanilla UEF Campaign");
        assert_eq!(
            display_scenario_option_label(&uef),
            "Vanilla UEF Campaign (UEF)"
        );
        assert_eq!(
            display_scenario_option_label(&scfa),
            "Forged Alliance Campaign (Official)"
        );
        assert_eq!(
            translate_coop_mission_name("scca_coop_r03.v0021", "Fallback"),
            "Defrag"
        );
        assert_eq!(
            translate_coop_mission_name("custom_unknown_map", "Fallback"),
            "Fallback"
        );
        assert_eq!(
            t_in("ru", "lobby.coop.vanillaUefCampaignName", &[]),
            "Кампания ОФЗ"
        );
        assert_eq!(t_in("ru", "lobby.coop.badge.official", &[]), "Официальная");

        assert_eq!(format_duration(95), "1:35");
        assert_eq!(format_duration(3661), "1:01:01");
        assert!(format_short_date(1_767_268_800).contains("2026"));
    }
}
