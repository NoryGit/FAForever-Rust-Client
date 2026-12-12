//! Settings sections, notification section routing, and live settings search.
//!
//! Ports `ui/src/features/settings/sections.ts`, `settingsNavigation.ts`, and
//! `settingsSearch.ts`.

use std::collections::BTreeMap;

use faf_domain::state::SettingsSection;

use crate::i18n::t;

/// Sidebar section order, matching `SECTION_ORDER` in `sections.ts`.
pub const SECTION_ORDER: [SettingsSection; 10] = [
    SettingsSection::General,
    SettingsSection::Appearance,
    SettingsSection::Chat,
    SettingsSection::Notifications,
    SettingsSection::Account,
    SettingsSection::Game,
    SettingsSection::Paths,
    SettingsSection::Cache,
    SettingsSection::Connectivity,
    SettingsSection::Diagnostics,
];

/// Metadata for one Settings sidebar section.
#[derive(Clone, Copy)]
pub struct SectionMeta {
    pub id: &'static str,
    pub title: &'static str,
    pub description: &'static str,
    pub keywords: &'static str,
    pub icon: &'static str,
}

pub fn section_meta(section: SettingsSection) -> SectionMeta {
    match section {
        SettingsSection::General => SectionMeta {
            id: "general",
            title: "settings.page.general.title",
            description: "settings.page.general.description",
            keywords: "settings.section.general.keywords",
            icon: "settings",
        },
        SettingsSection::Appearance => SectionMeta {
            id: "appearance",
            title: "settings.page.appearance.title",
            description: "settings.page.appearance.description",
            keywords: "settings.section.appearance.keywords",
            icon: "eye",
        },
        SettingsSection::Chat => SectionMeta {
            id: "chat",
            title: "settings.page.chat.title",
            description: "settings.page.chat.description",
            keywords: "settings.section.chat.keywords",
            icon: "chat",
        },
        SettingsSection::Notifications => SectionMeta {
            id: "notifications",
            title: "settings.page.notifications.title",
            description: "settings.page.notifications.description",
            keywords: "settings.section.notifications.keywords",
            icon: "bell",
        },
        SettingsSection::Account => SectionMeta {
            id: "account",
            title: "settings.page.account.title",
            description: "settings.page.account.description",
            keywords: "settings.section.account.keywords",
            icon: "user",
        },
        SettingsSection::Game => SectionMeta {
            id: "game",
            title: "settings.page.game.title",
            description: "settings.page.game.description",
            keywords: "settings.section.game.keywords",
            icon: "play",
        },
        SettingsSection::Paths => SectionMeta {
            id: "paths",
            title: "settings.page.paths.title",
            description: "settings.page.paths.description",
            keywords: "settings.section.paths.keywords",
            icon: "folder",
        },
        SettingsSection::Cache => SectionMeta {
            id: "cache",
            title: "settings.page.cache.title",
            description: "settings.page.cache.description",
            keywords: "settings.section.gameCache.keywords",
            icon: "drive",
        },
        SettingsSection::Connectivity => SectionMeta {
            id: "connectivity",
            title: "settings.page.connectivity.title",
            description: "settings.page.connectivity.description",
            keywords: "settings.section.connectivity.keywords",
            icon: "globe",
        },
        SettingsSection::Diagnostics => SectionMeta {
            id: "diagnostics",
            title: "settings.page.diagnostics.title",
            description: "settings.page.diagnostics.description",
            keywords: "settings.section.diagnostics.keywords",
            icon: "activity",
        },
    }
}

fn section_index(section: SettingsSection) -> usize {
    match section {
        SettingsSection::General => 0,
        SettingsSection::Appearance => 1,
        SettingsSection::Chat => 2,
        SettingsSection::Notifications => 3,
        SettingsSection::Account => 4,
        SettingsSection::Game => 5,
        SettingsSection::Paths => 6,
        SettingsSection::Cache => 7,
        SettingsSection::Connectivity => 8,
        SettingsSection::Diagnostics => 9,
    }
}

/// Reference-counted search index over translated settings phrases, matching
/// `settingsSearch.ts`.
#[derive(Default, Clone, Debug)]
pub struct SettingsSearchIndex {
    entries: [BTreeMap<String, usize>; 10],
}

impl SettingsSearchIndex {
    /// Build a complete translated index for the active language across all 10
    /// sections (titles, descriptions, keywords, group headings, row labels,
    /// hints, and option labels).
    pub fn build_for_current_language() -> Self {
        let mut index = Self::default();
        for section in SECTION_ORDER {
            let meta = section_meta(section);
            index.add(section, &t(meta.title));
            index.add(section, &t(meta.description));
            index.add(section, &t(meta.keywords));
            for &key in section_search_keys(section) {
                index.add(section, &t(key));
            }
        }
        // Language names are shown verbatim in the General language picker.
        for name in [
            "English",
            "Deutsch",
            "Fran\u{00e7}ais",
            "\u{0420}\u{0443}\u{0441}\u{0441}\u{043a}\u{0438}\u{0439}",
            "Espa\u{00f1}ol",
            "Polski",
        ] {
            index.add(SettingsSection::General, name);
        }
        index
    }

    pub fn add(&mut self, section: SettingsSection, text: &str) {
        let phrase = text.trim().to_lowercase();
        if phrase.is_empty() {
            return;
        }
        *self.entries[section_index(section)]
            .entry(phrase)
            .or_insert(0) += 1;
    }

    #[cfg(test)]
    pub fn remove(&mut self, section: SettingsSection, text: &str) {
        let phrase = text.trim().to_lowercase();
        let bucket = &mut self.entries[section_index(section)];
        if let Some(count) = bucket.get_mut(&phrase) {
            if *count <= 1 {
                bucket.remove(&phrase);
            } else {
                *count -= 1;
            }
        }
    }

    /// Whether `section` matches `query`. Hyphens and underscores are flattened
    /// to spaces on both sides so "auto-join" and "auto join" match identically.
    pub fn section_matches(&self, section: SettingsSection, query: &str) -> bool {
        let needle = query.trim().to_lowercase();
        if needle.is_empty() {
            return true;
        }
        let bucket = &self.entries[section_index(section)];
        if bucket.is_empty() {
            return false;
        }
        let flat = flatten(&needle);
        bucket
            .keys()
            .any(|phrase| phrase.contains(&needle) || flatten(phrase).contains(&flat))
    }

    pub fn matching_sections(&self, query: &str) -> Vec<SettingsSection> {
        SECTION_ORDER
            .into_iter()
            .filter(|&section| self.section_matches(section, query))
            .collect()
    }
}

fn flatten(value: &str) -> String {
    value.replace(['-', '_'], " ")
}

/// Every catalogue key rendered inside each section (group titles, row labels,
/// hints, and selectable options) so search matches what the user reads in
/// whichever language is active.
fn section_search_keys(section: SettingsSection) -> &'static [&'static str] {
    match section {
        SettingsSection::General => &[
            "settings.general.startPage.label",
            "settings.general.autoLogin.label",
            "settings.general.keepRunningDuringGame.label",
            "settings.general.keepRunningDuringGame.hint",
            "settings.general.rememberTypedEntries.label",
            "settings.general.filterMemory.label",
            "settings.general.filterMemory.hint",
            "settings.general.filterMemory.never",
            "settings.general.filterMemory.session",
            "settings.general.filterMemory.restart",
            "settings.events.weekStart.label",
            "settings.events.weekStart.monday",
            "settings.events.weekStart.sunday",
            "settings.events.reminders.label",
            "settings.general.language.label",
            "settings.section.updates.title",
            "settings.updates.checkUpdatesAt",
            "settings.updates.backgroundDownload",
            "settings.updates.backgroundDownloadHint",
            "settings.updates.includePreReleases",
            "settings.updates.showWhatsNew",
            "settings.updates.updateStatus",
            "settings.updates.checkNow",
        ],
        SettingsSection::Appearance => &[
            "settings.appearance.theme",
            "settings.theme.forgeDark",
            "settings.theme.forgeDarkHint",
            "settings.theme.forgeLight",
            "settings.theme.forgeLightHint",
            "settings.theme.javaClient",
            "settings.theme.javaClientHint",
            "settings.theme.pythonClient",
            "settings.theme.pythonClientHint",
            "settings.appearance.background",
            "settings.appearance.backgroundDim",
            "settings.appearance.backgroundDimHint",
            "settings.appearance.group.layout",
            "settings.appearance.interfaceDensity",
            "settings.appearance.compact",
            "settings.appearance.comfortable",
            "settings.appearance.interfaceScale",
            "settings.appearance.tileColumns",
            "settings.appearance.tileColumnsHint",
            "settings.appearance.tileColumnsAuto",
            "settings.appearance.vaultPageSize",
            "settings.appearance.sidebarWidth",
            "settings.appearance.sidebarIcons",
            "settings.appearance.sidebarNormal",
            "settings.appearance.sidebarWide",
            "settings.appearance.replayFlags",
            "settings.appearance.group.motion",
            "settings.appearance.hoverPanels",
            "settings.appearance.hoverPanelsHint",
            "settings.appearance.hoverOpenDelay",
            "settings.appearance.hoverCloseDelay",
            "settings.appearance.hoverInstant",
            "settings.appearance.reduceMotion",
            "settings.appearance.group.nameColors",
            "settings.chat.colorEveryName",
            "settings.nameColors.rules",
            "settings.nameColors.self",
            "settings.nameColors.friends",
            "settings.nameColors.foes",
            "settings.nameColors.moderators",
            "settings.nameColors.admins",
            "settings.nameColors.pings",
            "settings.nameColors.assignIndividual",
        ],
        SettingsSection::Chat => &[
            "settings.chat.fontSize",
            "settings.chat.senderWidth",
            "settings.chat.senderWidthHint",
            "settings.chat.messageTimestamps",
            "settings.chat.24HourTime",
            "settings.chat.showJoinsParts",
            "settings.chat.hideFoeMessages",
            "settings.chat.mutedLabel",
            "settings.chat.mutedHint",
            "settings.chat.visibleHistory",
            "settings.chat.visibleHistoryHint",
            "settings.chat.group.channels",
            "settings.chat.joinMyLanguage",
            "settings.chat.autoJoinNewbie",
            "settings.chat.autoJoinLabel",
        ],
        SettingsSection::Notifications => &[
            "settings.notifications.enabled",
            "settings.notifications.announce",
            "settings.notifications.announceHint",
            "settings.notifications.announce.soundAndPopup",
            "settings.notifications.announce.popupOnly",
            "settings.notifications.announce.soundOnly",
            "settings.notifications.duration",
            "settings.notifications.durationHint",
            "settings.notifications.repeatCooldown",
            "settings.notifications.repeatCooldownHint",
            "settings.notifications.historyLifetime",
            "settings.notifications.historyLifetimeHint",
            "settings.notifications.group.sound",
            "settings.notifications.volume",
            "settings.notifications.sound.yours",
            "settings.notifications.sound.yoursHint",
            "settings.notifications.otherSounds",
            "settings.notifications.otherSoundsHint",
            "settings.notifications.sound.silent",
            "settings.notifications.sound.soft",
            "settings.notifications.sound.chime",
            "settings.notifications.sound.ping",
            "settings.notifications.sound.alert",
            "settings.notifications.sound.fafMatch",
            "settings.notifications.group.desktop",
            "settings.notifications.desktop",
            "settings.notifications.desktopAllKinds",
            "settings.notifications.desktopAllKindsHint",
            "settings.notifications.desktopStyle",
            "settings.notifications.desktopStyleHint",
            "settings.notifications.desktopStyle.popup",
            "settings.notifications.desktopStyle.system",
            "settings.notifications.desktopMonitor",
            "settings.notifications.desktopPosition",
            "settings.notifications.whenFocused",
            "settings.notifications.flashTaskbar",
            "settings.notifications.flashTaskbarHint",
            "settings.notifications.group.inClient",
            "settings.notifications.toastPositionLabel",
            "settings.notifications.group.games",
            "settings.notifications.matchFound",
            "settings.notifications.partyInvites",
            "settings.notifications.queueOpponent",
            "settings.notifications.queueOpponentHint",
            "settings.notifications.mapPool",
            "settings.notifications.draftTurn",
            "settings.notifications.draftTurnHint",
            "settings.notifications.gameFull",
            "settings.notifications.gameFullRepeats",
            "settings.notifications.gameFullRepeatsHint",
            "settings.notifications.gameLaunched",
            "settings.notifications.reviewReminder",
            "settings.notifications.reviewReminderHint",
            "settings.notifications.newGames",
            "settings.notifications.newGamesHint",
            "settings.notifications.friendsGamesOnly",
            "settings.notifications.friendsGamesOnlyHint",
            "settings.notifications.mapGenerated",
            "settings.notifications.group.chat",
            "settings.notifications.privateMessages",
            "settings.notifications.mentions",
            "settings.notifications.requireAt",
            "settings.notifications.requireAtHint",
            "settings.notifications.group.community",
            "settings.notifications.friendOnline",
            "settings.notifications.friendOffline",
            "settings.notifications.friendPlaying",
            "settings.notifications.friendReplayReady",
            "settings.notifications.friendJoinedGame",
            "settings.notifications.streamLive",
            "settings.notifications.delivery",
            "settings.notifications.deliveryHint",
        ],
        SettingsSection::Account => &[
            "settings.account.session",
            "settings.account.sessionHint",
            "settings.account.fafAccount",
            "settings.account.changeUsername",
            "settings.account.resetPassword",
            "settings.account.linkSteam",
            "settings.account.helpCommunityRules",
            "settings.account.support",
            "settings.account.technicalHelp",
            "settings.account.rules",
            "settings.section.discord.title",
            "settings.discord.richPresence",
            "settings.discord.richPresenceHint",
            "settings.discord.disallowJoinsVia",
            "settings.discord.disallowJoinsViaHint",
            "settings.section.webLink.title",
            "settings.webLink.enabled",
            "settings.webLink.enabledHint",
            "settings.section.steam.title",
            "settings.steam.presence",
            "settings.steam.presenceHint",
        ],
        SettingsSection::Game => &[
            "settings.game.confirmDownloads",
            "settings.game.confirmDownloadsHint",
            "settings.game.showJoinProgress",
            "settings.game.showJoinProgressHint",
            "settings.game.showReplayProgress",
            "settings.game.showReplayProgressHint",
            "settings.game.autoGenerateMaps",
            "settings.game.autoUpdateMapAndMods",
            "settings.game.autoUpdateMapAndModsHint",
            "settings.game.mapGeneratorInstances",
            "settings.game.mapGeneratorInstancesHint",
            "settings.game.group.launch",
            "settings.game.borderlessWindow",
            "settings.game.borderlessWindowHint",
            "settings.game.fafDebugger",
            "settings.game.fafDebuggerHint",
            "settings.game.multipleInstances",
            "settings.game.multipleInstancesHint",
            "settings.game.forceAffinity",
            "settings.game.forceAffinityHint",
            "settings.game.pipeLiveReplay",
            "settings.game.pipeLiveReplayHint",
            "settings.game.linuxRuntime.label",
            "settings.game.linuxRuntime.hint",
            "settings.game.launchWrapperLabel",
            "settings.game.launchWrapperHint",
            "settings.game.launchWrapperHintWindows",
            "settings.game.argumentsLabel",
            "settings.game.argumentsHint",
            "settings.game.group.companions",
            "settings.game.companions.hint",
        ],
        SettingsSection::Paths => &[
            "settings.paths.gameInstall",
            "settings.paths.replayInstall",
            "settings.paths.originalGame",
            "settings.paths.vault",
            "settings.paths.maps",
            "settings.paths.mods",
            "settings.paths.replays",
            "settings.paths.mapGenerator",
            "settings.paths.gamePrefs",
            "settings.paths.java",
            "settings.paths.winePrefix",
            "settings.section.folders.title",
            "settings.folders.label",
            "settings.folders.maps",
            "settings.folders.mods",
            "settings.folders.replays",
            "settings.folders.vault",
            "settings.folders.gameCache",
            "settings.folders.gamePrefs",
            "settings.folders.gamePrefsBackups",
        ],
        SettingsSection::Cache => &[
            "settings.game.keepGeneratedMaps",
            "settings.game.keepGeneratedMapsLimit",
            "settings.game.cacheLifetime",
            "settings.game.cacheSizeAlert",
            "settings.game.cacheSizeAlertHint",
            "settings.game.cacheRollingBranches",
            "settings.game.cacheRollingBranchesHint",
            "settings.game.cacheStorage",
            "settings.game.cachedVersions",
            "settings.game.openCacheFolder",
            "settings.game.refreshCache",
            "settings.game.clearCache",
        ],
        SettingsSection::Connectivity => &[
            "settings.connectivity.connectivityAdapter",
            "settings.connectivity.connectivityAdapterHint",
            "settings.connectivity.hostAdapter",
            "settings.connectivity.hostAdapterHint",
            "settings.connectivity.dynamic",
            "settings.connectivity.java",
            "settings.connectivity.expJava",
            "settings.connectivity.go",
            "settings.connectivity.allowIpv6",
            "settings.connectivity.allowIpv6Hint",
            "settings.section.debugWindows.title",
            "settings.debug.iceAdapterDebugWindow",
            "settings.debug.iceAdapterDebugWindowHint",
            "settings.debug.iceAdapterInfoWindow",
            "settings.debug.iceAdapterInfoWindowHint",
            "settings.debug.iceAdapterConsoleWindow",
            "settings.debug.iceAdapterConsoleWindowHint",
            "settings.section.troubleshooting.title",
            "settings.connectivityCheck.label",
            "settings.liveRelay.label",
            "settings.liveRelay.hint",
        ],
        SettingsSection::Diagnostics => &[
            "settings.diagnostics.gameLogs",
            "settings.diagnostics.gameLogsHint",
            "settings.diagnostics.clientLogs",
            "settings.diagnostics.clientLogsHint",
            "settings.section.debugWindows.title",
            "settings.debug.mapGeneratorWindow",
            "settings.debug.mapGeneratorWindowHint",
        ],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n;

    #[test]
    fn notification_sections_map_backend_names() {
        assert_eq!(
            crate::notifications::settings_section_for_notification("paths"),
            Some(SettingsSection::Paths)
        );
        assert_eq!(
            crate::notifications::settings_section_for_notification("folders"),
            Some(SettingsSection::Paths)
        );
        assert_eq!(
            crate::notifications::settings_section_for_notification("gameCache"),
            Some(SettingsSection::Cache)
        );
        assert_eq!(
            crate::notifications::settings_section_for_notification("updates"),
            Some(SettingsSection::General)
        );
        assert_eq!(
            crate::notifications::settings_section_for_notification("discord"),
            Some(SettingsSection::Account)
        );
        assert_eq!(
            crate::notifications::settings_section_for_notification("debugWindows"),
            Some(SettingsSection::Diagnostics)
        );
        assert_eq!(
            crate::notifications::settings_section_for_notification("somethingElse"),
            None
        );
    }

    #[test]
    fn search_index_matches_case_insensitively_and_flattens_punctuation() {
        let mut index = SettingsSearchIndex::default();
        index.add(SettingsSection::Appearance, "Sidebar width");
        index.add(SettingsSection::Chat, "Auto-join #newbie channel");

        assert!(index.section_matches(SettingsSection::Appearance, "sidebar"));
        assert!(index.section_matches(SettingsSection::Appearance, "WIDTH"));
        assert!(!index.section_matches(SettingsSection::Appearance, "wine prefix"));

        assert!(index.section_matches(SettingsSection::Chat, "auto-join"));
        assert!(index.section_matches(SettingsSection::Chat, "auto join"));
        assert!(index.section_matches(SettingsSection::Cache, ""));
        assert!(index.section_matches(SettingsSection::Cache, "   "));
    }

    #[test]
    fn search_index_reference_counts_shared_phrases_and_ignores_blank() {
        let mut index = SettingsSearchIndex::default();
        index.add(SettingsSection::Chat, "Visible history");
        index.add(SettingsSection::Chat, "Visible history");
        index.remove(SettingsSection::Chat, "Visible history");
        assert!(index.section_matches(SettingsSection::Chat, "visible history"));
        index.remove(SettingsSection::Chat, "Visible history");
        assert!(!index.section_matches(SettingsSection::Chat, "visible history"));

        index.add(SettingsSection::Game, "   ");
        assert!(!index.section_matches(SettingsSection::Game, "anything"));
    }

    #[test]
    fn built_index_finds_expected_sections_in_english() {
        let _guard = i18n::lock_language();
        i18n::set_language("en");
        let index = SettingsSearchIndex::build_for_current_language();
        assert!(index.section_matches(SettingsSection::Appearance, "sidebar width"));
        assert!(index.section_matches(SettingsSection::Connectivity, "pioneer"));
        assert!(index.section_matches(SettingsSection::Chat, "auto join"));
        assert!(index.section_matches(SettingsSection::Cache, "beta"));
        assert!(index.section_matches(SettingsSection::Cache, "generated maps"));
        assert!(index.section_matches(SettingsSection::General, "Deutsch"));
    }

    #[test]
    fn all_section_meta_and_search_keys_resolve_in_english() {
        let _guard = i18n::lock_language();
        i18n::set_language("en");
        for section in SECTION_ORDER {
            let meta = section_meta(section);
            for key in [meta.title, meta.description, meta.keywords] {
                let text = t(key);
                assert!(!text.is_empty() && text != key, "missing key {key}");
            }
            for &key in section_search_keys(section) {
                let text = t(key);
                assert!(!text.is_empty() && text != key, "missing key {key}");
            }
        }
    }
}
