use faf_domain::protocol::vault_query::{ModSortField, ModVaultQuery};
use faf_domain::state::{InstalledMod, ModType, VaultMod};

use super::library::newer_version;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Category {
    #[default]
    Featured,
    Favorites,
    Mine,
    All,
    Rating,
    Ui,
    Newest,
}

impl Category {
    pub const ALL: [(Self, &str); 7] = [
        (Self::Featured, "mods.view.preset.recommended"),
        (Self::Favorites, "mods.view.preset.favorites"),
        (Self::Mine, "mods.view.preset.mine"),
        (Self::All, "mods.view.preset.all"),
        (Self::Rating, "mods.view.preset.rating"),
        (Self::Ui, "mods.view.preset.ui"),
        (Self::Newest, "mods.view.preset.newest"),
    ];

    pub fn wire(self) -> &'static str {
        match self {
            Self::Featured => "recommended",
            Self::Favorites => "favorites",
            Self::Mine => "mine",
            Self::All => "all",
            Self::Rating => "rating",
            Self::Ui => "ui",
            Self::Newest => "newest",
        }
    }

    pub fn from_wire(value: &str) -> Self {
        Self::ALL
            .into_iter()
            .map(|(category, _)| category)
            .find(|category| category.wire() == value)
            .unwrap_or_default()
    }

    pub fn sort(self) -> ModSortField {
        match self {
            Self::Mine | Self::Newest => ModSortField::Newest,
            Self::All => ModSortField::Name,
            _ => ModSortField::Rating,
        }
    }

    /// The presets drawn as buttons. Not `Ui` any more: the type is a pair of
    /// quick filters beside the presets, and "Highest rated" with "UI mods"
    /// ticked is exactly what that preset was. It stays in `ALL` because a
    /// saved preference or saved search may still name it.
    pub fn buttons() -> impl Iterator<Item = (Self, &'static str)> {
        Self::ALL
            .into_iter()
            .filter(|(category, _)| *category != Self::Ui)
    }
}

/// A preset and type read from a preference or saved search, with the old
/// "Recommended UI" preset read as what it always was: "Highest rated" with
/// "UI mods" ticked, so the next preset chosen keeps the type.
pub(super) fn fold_ui_preset(
    category: Category,
    kind: Option<ModType>,
) -> (Category, Option<ModType>) {
    match category {
        Category::Ui => (Category::Rating, Some(ModType::Ui)),
        _ => (category, kind),
    }
}

/// The type quick filters: ticking one narrows the list to it and unticks the
/// other, unticking it lists every mod again. A mod is one or the other, so
/// "both" would be the same list as "neither".
pub(super) fn next_kind(current: Option<ModType>, clicked: ModType) -> Option<ModType> {
    (current != Some(clicked)).then_some(clicked)
}

pub(super) const SORTS: [(ModSortField, &str); 4] = [
    (ModSortField::Rating, "mods.view.sort.rating"),
    (ModSortField::Newest, "mods.view.sort.newest"),
    (ModSortField::Updated, "mods.view.recentlyUpdated"),
    (ModSortField::Name, "mods.view.name"),
];

pub(super) fn sort_wire(sort: ModSortField) -> &'static str {
    match sort {
        ModSortField::Rating => "rating",
        ModSortField::Newest => "newest",
        ModSortField::Updated => "updated",
        ModSortField::Name => "name",
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum Scope {
    #[default]
    Name,
    Description,
    Exact,
}

impl Scope {
    pub fn from_query(query: &ModVaultQuery) -> Self {
        if query.exact_name {
            Self::Exact
        } else if query.search_descriptions {
            Self::Description
        } else {
            Self::Name
        }
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum Installation {
    #[default]
    Any,
    Installed,
    Available,
    Updates,
}

impl Installation {
    pub fn matches(self, installed: Option<&InstalledMod>, record: &VaultMod) -> bool {
        match self {
            Self::Any => true,
            Self::Installed => installed.is_some(),
            Self::Available => installed.is_none(),
            Self::Updates => {
                installed.is_some_and(|mod_| newer_version(&mod_.version, &record.version))
            }
        }
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum LibraryCategory {
    #[default]
    All,
    Favorites,
    Enabled,
    Disabled,
    Ui,
    Sim,
    Updates,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum LibrarySort {
    #[default]
    State,
    Name,
    Rating,
    Newest,
    Author,
}

#[derive(Default)]
pub(super) struct LibraryFilters {
    pub category: LibraryCategory,
    pub sort: LibrarySort,
    pub enabled: Option<bool>,
    pub mod_type: Option<ModType>,
    pub ranked: Option<bool>,
}

impl LibraryFilters {
    pub fn choose(&mut self, choice: LibraryCategory) {
        self.category = choice;
        self.enabled = match choice {
            LibraryCategory::Enabled => Some(true),
            LibraryCategory::Disabled => Some(false),
            _ => None,
        };
        self.mod_type = match choice {
            LibraryCategory::Ui => Some(ModType::Ui),
            LibraryCategory::Sim => Some(ModType::Sim),
            _ => None,
        };
    }
}

pub(super) fn rating_input(value: &str) -> Option<i32> {
    value
        .trim()
        .replace(',', ".")
        .parse::<f64>()
        .ok()
        .filter(|rating| (0.0..=5.0).contains(rating))
        .map(|rating| (rating * 10.0).round() as i32)
}

pub(super) fn date_input(value: &str) -> &str {
    let value = value.trim();
    let Some((year, rest)) = value.split_once('-') else {
        return "";
    };
    let Some((month, day)) = rest.split_once('-') else {
        return "";
    };
    if year.len() != 4
        || month.len() != 2
        || day.len() != 2
        || !value
            .bytes()
            .all(|byte| byte == b'-' || byte.is_ascii_digit())
    {
        return "";
    }
    let (Ok(year), Ok(month), Ok(day)) = (
        year.parse::<u32>(),
        month.parse::<u32>(),
        day.parse::<u32>(),
    ) else {
        return "";
    };
    let month_days = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => 28 + u32::from(year % 4 == 0 && (year % 100 != 0 || year % 400 == 0)),
        _ => 0,
    };
    if (1..=month_days).contains(&day) {
        value
    } else {
        ""
    }
}

pub(super) fn in_rating_range(record: &VaultMod, min: Option<i32>, max: Option<i32>) -> bool {
    if min.is_none() && max.is_none() {
        return true;
    }
    record.reviews > 0
        && min.is_none_or(|min| min <= record.rating_tenths)
        && max.is_none_or(|max| max >= record.rating_tenths)
}

pub(super) fn favorite_page<'a>(
    source: impl Iterator<Item = &'a VaultMod>,
    query: &ModVaultQuery,
) -> Vec<&'a VaultMod> {
    // Local favorites use the same source fields as the server's query.
    let search = query.search.as_str();
    let exact = clean_search(search);
    let words: Vec<_> = search
        .split_whitespace()
        .map(clean_search)
        .filter(|word| !word.is_empty())
        .collect();
    let author = clean_search(&query.author);
    let mut records: Vec<_> = source
        .filter(|record| {
            let name = record.display_name.to_lowercase();
            let search_matches = if query.exact_name {
                exact.is_empty() || name == exact
            } else {
                words.iter().all(|word| {
                    name.contains(word)
                        || (query.search_descriptions
                            && (record.description.to_lowercase().contains(word)
                                || record.uid.to_lowercase().contains(word)))
                })
            };
            let date = if query.date_field_updated {
                &record.updated_at
            } else {
                &record.created_at
            };
            let date = date.split('T').next().unwrap_or_default();
            let date_matches = (query.after.is_empty() && query.before.is_empty())
                || (!date_input(date).is_empty()
                    && (query.after.is_empty() || date >= query.after.as_str())
                    && (query.before.is_empty() || date <= query.before.as_str()));
            let record_type = match record.mod_type {
                ModType::Ui => "ui",
                ModType::Sim => "sim",
            };
            search_matches
                && date_matches
                && (!query.recommended || record.recommended)
                && (query.mod_type.is_empty() || query.mod_type == record_type)
                && query.ranked.is_none_or(|ranked| ranked == record.ranked)
                && query
                    .uploader_id
                    .is_none_or(|id| Some(id) == record.uploader_id)
                && (author.is_empty()
                    || record.author.to_lowercase().contains(&author)
                    || record.uploader.to_lowercase().contains(&author))
                && in_rating_range(record, query.min_rating_tenths, query.max_rating_tenths)
        })
        .collect();
    records.sort_by(|left, right| {
        let name = || {
            left.display_name
                .to_lowercase()
                .cmp(&right.display_name.to_lowercase())
        };
        let order = match query.sort_by {
            ModSortField::Name => name(),
            ModSortField::Rating => rating_lower_bound(left).total_cmp(&rating_lower_bound(right)),
            ModSortField::Newest => left.created_at.cmp(&right.created_at),
            ModSortField::Updated => left.updated_at.cmp(&right.updated_at),
        };
        (if query.sort_descending {
            order.reverse()
        } else {
            order
        })
        .then_with(name)
    });
    records
}

fn clean_search(value: &str) -> String {
    value
        .trim()
        .replace(['"', '\\', '*', ';', '(', ')', ',', '\''], "")
        .to_lowercase()
}

fn rating_lower_bound(record: &VaultMod) -> f64 {
    if record.reviews <= 0 {
        return -1.0;
    }
    let count = f64::from(record.reviews);
    let share = (f64::from(record.rating_tenths).clamp(10.0, 50.0) - 10.0) / 40.0;
    let z = 1.96_f64;
    let z_squared = z * z;
    let spread = z * ((share * (1.0 - share) + z_squared / (4.0 * count)) / count).sqrt();
    (share + z_squared / (2.0 * count) - spread) / (1.0 + z_squared / count)
}

pub(super) fn remembered(
    query: &ModVaultQuery,
    kind: Option<ModType>,
    install_filter: Installation,
) -> String {
    let scope = match Scope::from_query(query) {
        Scope::Name => "name",
        Scope::Description => "description",
        Scope::Exact => "exact",
    };
    let kind = match kind {
        Some(ModType::Ui) => "ui",
        Some(ModType::Sim) => "sim",
        None => "all",
    };
    let ranked = match query.ranked {
        Some(true) => "ranked",
        Some(false) => "unranked",
        None => "all",
    };
    let install = match install_filter {
        Installation::Any => "all",
        Installation::Installed => "installed",
        Installation::Available => "available",
        Installation::Updates => "updates",
    };
    serde_json::json!({
        "search": query.search,
        "searchScope": scope,
        "creator": query.author,
        "sort": sort_wire(query.sort_by),
        "modType": kind,
        "ranked": ranked,
        "installFilter": install,
        "dateField": if query.date_field_updated { "updated" } else { "uploaded" },
        "dateAfter": query.after,
        "dateBefore": query.before,
        "minimumRating": query.min_rating_tenths.map(|n| f64::from(n) / 10.0),
        "maximumRating": query.max_rating_tenths.map(|n| f64::from(n) / 10.0),
    })
    .to_string()
}

pub(super) fn read_remembered(value: &str) -> Option<(ModVaultQuery, Installation)> {
    let entry = serde_json::from_str::<serde_json::Value>(value).ok()?;
    let entry = entry.as_object()?;
    let text = |key| {
        entry
            .get(key)
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default()
    };
    let score = |key| {
        entry
            .get(key)
            .and_then(serde_json::Value::as_f64)
            .filter(|rating| (0.0..=5.0).contains(rating))
            .map(|score| (score * 10.0).round() as i32)
    };
    let sort = SORTS
        .into_iter()
        .map(|(sort, _)| sort)
        .find(|sort| sort_wire(*sort) == text("sort"))
        .unwrap_or_default();
    let query = ModVaultQuery {
        search: text("search").to_owned(),
        exact_name: text("searchScope") == "exact",
        search_descriptions: text("searchScope") == "description",
        author: text("creator").to_owned(),
        mod_type: match text("modType") {
            value @ ("ui" | "sim") => value.to_owned(),
            _ => String::new(),
        },
        ranked: match text("ranked") {
            "ranked" => Some(true),
            "unranked" => Some(false),
            _ => None,
        },
        min_rating_tenths: score("minimumRating"),
        max_rating_tenths: score("maximumRating"),
        date_field_updated: text("dateField") != "uploaded",
        after: date_input(text("dateAfter")).to_owned(),
        before: date_input(text("dateBefore")).to_owned(),
        sort_by: sort,
        sort_descending: sort != ModSortField::Name,
        ..ModVaultQuery::default()
    };
    let installation = match text("installFilter") {
        "installed" => Installation::Installed,
        "available" => Installation::Available,
        "updates" => Installation::Updates,
        _ => Installation::Any,
    };
    Some((query, installation))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::rust_2021::test;

    #[test]
    fn type_ticks_narrow_to_one_type_and_untick_to_every_mod() {
        assert_eq!(next_kind(None, ModType::Ui), Some(ModType::Ui));
        assert_eq!(
            next_kind(Some(ModType::Ui), ModType::Sim),
            Some(ModType::Sim)
        );
        assert_eq!(next_kind(Some(ModType::Sim), ModType::Sim), None);
    }

    #[test]
    fn the_old_ui_preset_reads_as_highest_rated_with_ui_mods_ticked() {
        assert!(Category::buttons().all(|(category, _)| category != Category::Ui));
        assert_eq!(Category::from_wire("ui"), Category::Ui);
        assert_eq!(
            fold_ui_preset(Category::Ui, Some(ModType::Sim)),
            (Category::Rating, Some(ModType::Ui))
        );
        assert_eq!(
            fold_ui_preset(Category::Newest, Some(ModType::Sim)),
            (Category::Newest, Some(ModType::Sim))
        );
    }
}
