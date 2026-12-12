use crate::menu::AccessibleMenu;
use std::collections::{BTreeSet, HashMap};
use std::time::Duration;

use crate::checkbox::CheckboxText;
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::menu::PopupMenuItem;

use super::*;

pub(super) const BATCH: usize = 75;

const FILTER_KEY: &str = "replays.live";

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Sort {
    Started,
    Title,
    Players,
    Rating,
    Host,
    Mods,
}

impl Sort {
    const ALL: [Self; 6] = [
        Self::Started,
        Self::Title,
        Self::Players,
        Self::Rating,
        Self::Host,
        Self::Mods,
    ];

    pub(super) fn key(self) -> &'static str {
        match self {
            Self::Started => "replays.column.started",
            Self::Title => "replays.column.game",
            Self::Players => "replays.live.activePlayers",
            Self::Rating => "replays.column.rating",
            Self::Host => "replays.filters.host",
            Self::Mods => "replays.column.mods",
        }
    }
}

pub(super) struct Live {
    pub limit: usize,
    pub search: Entity<InputState>,
    pub filters: LiveReplayFilters,
    pub open: bool,
    pub sort: Sort,
    pub descending: bool,
    pub asked: HashSet<i32>,
    pending: Vec<i32>,
    pub tick: Option<Task<()>>,
    pub mod_ranks: HashMap<String, bool>,
    loaded_catalogue: bool,
}

impl Live {
    pub fn new(core: &Entity<Core>, window: &mut Window, cx: &mut Context<ReplaysView>) -> Self {
        let filters = core.read(cx).read(|state| {
            if state.settings.general.filter_memory == FilterMemory::Never {
                return LiveReplayFilters::default();
            }
            state
                .settings
                .browsing
                .remembered_filters
                .get(FILTER_KEY)
                .and_then(|value| serde_json::from_str(value).ok())
                .unwrap_or_else(|| state.settings.browsing.live_replay_filters.clone())
        });
        let search = vault::input(
            window,
            cx,
            "replays.live.searchPlaceholder",
            &filters.search,
        );
        Self {
            limit: BATCH,
            search,
            filters,
            open: false,
            sort: Sort::Started,
            descending: true,
            asked: HashSet::new(),
            pending: Vec::new(),
            tick: None,
            mod_ranks: HashMap::new(),
            loaded_catalogue: false,
        }
    }

    pub fn indices(&self, games: &[Game], friends: &[String], maps: &MapIndex) -> Vec<usize> {
        live_indices(
            games,
            friends,
            &self.filters,
            (self.sort, self.descending),
            maps,
            |game| self.ranked(game, maps),
        )
    }

    fn ranked(&self, game: &Game, maps: &MapIndex) -> bool {
        maps.find(&game.map).is_none_or(|map| map.ranked)
            && game
                .sim_mods
                .keys()
                .all(|uid| self.mod_ranks.get(&uid.to_ascii_lowercase()) == Some(&true))
    }

    pub fn set_active(
        &mut self,
        active: bool,
        core: &Entity<Core>,
        window: &mut Window,
        cx: &mut Context<ReplaysView>,
    ) {
        if active {
            if !self.loaded_catalogue {
                core.read(cx).dispatch(ModsCommand::LoadVault);
                self.loaded_catalogue = true;
            }
            if self.tick.is_none() {
                self.tick = Some(cx.spawn(async move |view, cx| loop {
                    cx.background_executor().timer(Duration::from_secs(1)).await;
                    if view
                        .update(cx, |view, cx| {
                            if !view.displayed.is_empty() {
                                cx.notify();
                            }
                        })
                        .is_err()
                    {
                        break;
                    }
                }));
            }
        } else if self.tick.take().is_some() {
            match core
                .read(cx)
                .read(|state| state.settings.general.filter_memory)
            {
                FilterMemory::Never => {
                    self.clear(window, cx);
                    self.open = false;
                }
                FilterMemory::Restart => self.persist(core, cx),
                FilterMemory::Session => {}
            }
        }
    }

    fn persist(&self, core: &Entity<Core>, cx: &App) {
        let Ok(encoded) = serde_json::to_string(&self.filters) else {
            return;
        };
        core.read(cx)
            .dispatch(SettingsCommand::remember_filter(FILTER_KEY, encoded));
    }

    pub fn queue_lookup(&mut self, uid: i32, cx: &mut Context<ReplaysView>) {
        if self.pending.is_empty() {
            let view = cx.weak_entity();
            cx.defer(move |cx| {
                let _ = view.update(cx, |view, cx| {
                    let uids = std::mem::take(&mut view.live.pending);
                    view.send(ReplayCommand::LookUpOnlineMany { uids }, cx);
                });
            });
        }
        self.pending.push(uid);
    }

    pub fn clear(&mut self, window: &mut Window, cx: &mut App) {
        self.filters = LiveReplayFilters::default();
        self.search
            .update(cx, |input, cx| input.set_value("", window, cx));
    }
}

fn live_indices(
    games: &[Game],
    friends: &[String],
    filters: &LiveReplayFilters,
    sort: (Sort, bool),
    maps: &MapIndex,
    ranked: impl Fn(&Game) -> bool,
) -> Vec<usize> {
    let friends: HashSet<_> = friends.iter().map(|name| name.to_lowercase()).collect();
    let search = filters.search.trim().to_lowercase();
    let game_type = choices(&filters.game_type);
    let featured_mod = choices(&filters.featured_mod);
    let active_players = choices(&filters.active_players);
    let max_players = choices(&filters.max_players);
    let accepts = |values: &[&str], value: &str| values.is_empty() || values.contains(&value);
    let mut indices: Vec<_> = games
        .iter()
        .enumerate()
        .filter_map(|(index, game)| {
            let count = lineup_count(game);
            let players = game.teams.values().flatten();
            let matches_query = search.is_empty()
                || [
                    game.title.as_str(),
                    &game.host,
                    &game.map,
                    maps.display_name(&game.map),
                    &game.mod_name,
                ]
                .into_iter()
                .chain(game.sim_mods.values().map(String::as_str))
                .chain(players.clone().map(String::as_str))
                .any(|value| value.to_lowercase().contains(&search));
            (matches_query
                && accepts(&game_type, &game.game_type)
                && accepts(&featured_mod, &game.mod_name)
                && accepts(&active_players, &count.to_string())
                && accepts(&max_players, &game.max_players.to_string())
                && (!filters.hide_modded || game.sim_mods.is_empty())
                && (!filters.hide_single_player || count != 1)
                && (!filters.hide_unranked || ranked(game))
                && (!filters.friends_only
                    || players
                        .clone()
                        .any(|name| friends.contains(&name.to_lowercase()))))
            .then_some(index)
        })
        .collect();
    indices.sort_by(|&left, &right| {
        let (left, right) = (&games[left], &games[right]);
        let by = match sort.0 {
            Sort::Started => left.launched_at.cmp(&right.launched_at),
            Sort::Title => left.title.to_lowercase().cmp(&right.title.to_lowercase()),
            Sort::Players => lineup_count(left).cmp(&lineup_count(right)),
            Sort::Rating => left.average_rating.cmp(&right.average_rating),
            Sort::Host => left.host.to_lowercase().cmp(&right.host.to_lowercase()),
            Sort::Mods => left.sim_mods.len().cmp(&right.sim_mods.len()),
        };
        (if sort.1 { by.reverse() } else { by }).then_with(|| right.id.cmp(&left.id))
    });
    indices
}

pub(super) fn delay(game: &Game) -> u32 {
    live_replay_delay_remaining(game.launched_at, now_seconds() as u32)
        .min(faf_domain::state::replays::LIVE_REPLAY_DELAY_SECONDS)
}

pub(super) fn observer(team: &str) -> bool {
    team == "null" || team.parse::<i32>().is_ok_and(|number| number < 0)
}

pub(super) fn lineup_count(game: &Game) -> i32 {
    let known = game
        .teams
        .iter()
        .filter(|(team, _)| !observer(team))
        .map(|(_, names)| names.len() as i32)
        .sum();
    if known == 0 {
        game.players
    } else {
        known
    }
}

pub(super) fn game_type_label(game_type: &str) -> String {
    match game_type.to_ascii_lowercase().as_str() {
        "" | "custom" => t("replays.gameType.custom"),
        "matchmaker" => t("replays.gameType.matchmaker"),
        "coop" => t("replays.gameType.coop"),
        _ => capitalized(game_type),
    }
}

pub(super) fn mod_label(name: &str) -> String {
    filters::GAME_TYPES
        .iter()
        .copied()
        .chain([
            ("coop", "lobby.host.mod.coop"),
            ("ladder1v1", "lobby.host.mod.ladder1v1"),
        ])
        .find(|(id, _)| id.eq_ignore_ascii_case(name))
        .map_or_else(|| capitalized(name), |(_, key)| t(key))
}

fn capitalized(value: &str) -> String {
    let mut chars = value.chars();
    chars.next().map_or_else(String::new, |first| {
        first.to_uppercase().chain(chars).collect()
    })
}

fn choices(value: &str) -> Vec<&str> {
    value
        .split(',')
        .map(str::trim)
        .filter(|choice| !choice.is_empty())
        .collect()
}

type Flag = (&'static str, fn(&mut LiveReplayFilters) -> &mut bool);
const FLAGS: [Flag; 4] = [
    ("replays.live.hideModded", |filters| {
        &mut filters.hide_modded
    }),
    ("replays.live.hideSinglePlayer", |filters| {
        &mut filters.hide_single_player
    }),
    ("replays.live.hideUnranked", |filters| {
        &mut filters.hide_unranked
    }),
    ("replays.live.friendsOnly", |filters| {
        &mut filters.friends_only
    }),
];

type Choice = (
    &'static str,
    &'static str,
    fn(&mut LiveReplayFilters) -> &mut String,
);
const CHOICES: [Choice; 4] = [
    ("replays.live.gameType", "replays.live.anyType", |filters| {
        &mut filters.game_type
    }),
    (
        "replays.live.featuredMod",
        "replays.live.anyMod",
        |filters| &mut filters.featured_mod,
    ),
    (
        "replays.live.activePlayers",
        "replays.live.anyCount",
        |filters| &mut filters.active_players,
    ),
    ("replays.live.gameSize", "replays.live.anySize", |filters| {
        &mut filters.max_players
    }),
];

impl ReplaysView {
    pub(super) fn live_filter_changed(&mut self, cx: &mut Context<Self>) {
        self.live.filters.search = self.live.search.read(cx).value().to_string();
        self.live.limit = BATCH;
        self.rebuild(cx);
        self.rewind();
        cx.notify();
    }

    pub(super) fn live_sort(&mut self, sort: Sort, cx: &mut Context<Self>) {
        if self.live.sort == sort {
            self.live.descending = !self.live.descending;
        } else {
            self.live.sort = sort;
            self.live.descending = !matches!(sort, Sort::Title | Sort::Host);
        }
        self.live_filter_changed(cx);
    }

    fn live_sort_menu(&self, cx: &mut Context<Self>) -> AnyElement {
        let weak = cx.weak_entity();
        let current = self.live.sort;
        let direction = t(if self.live.descending {
            "replays.search.descending"
        } else {
            "replays.search.ascending"
        });
        vault::button("replay-live-sort", current.key())
            .label(format!("{} \u{b7} {direction}", t(current.key())))
            .dropdown_caret(true)
            .font_weight(FontWeight::NORMAL)
            .accessible_menu(move |menu, _, _| {
                Sort::ALL.into_iter().fold(menu, |menu, sort| {
                    let weak = weak.clone();
                    menu.item(
                        PopupMenuItem::new(t(sort.key()))
                            .checked(sort == current)
                            .on_click(move |_, _, cx| {
                                let _ = weak.update(cx, |view, cx| view.live_sort(sort, cx));
                            }),
                    )
                })
            })
            .into_any_element()
    }

    pub(super) fn live_panel(&self, cx: &mut Context<Self>) -> Div {
        let mut filters = self.live.filters.clone();
        let count = usize::from(!filters.search.trim().is_empty())
            + FLAGS.iter().filter(|(_, get)| *get(&mut filters)).count()
            + CHOICES
                .iter()
                .filter(|(_, _, get)| !get(&mut filters).is_empty())
                .count();
        let colors = tokens(cx).clone();
        let search = div()
            .flex_grow(1.)
            .flex_shrink(1.)
            .flex_basis(px(260.))
            .max_w(px(440.))
            .min_w(px(180.))
            .child(
                Input::new(&self.live.search)
                    .small()
                    .min_h(px(34.))
                    .text_size(crate::text_scale::body())
                    .prefix(
                        crate::theme::icon("search")
                            .size(px(15.))
                            .text_color(colors.muted),
                    )
                    .aria_label(t("replays.live.searchAria")),
            );
        let mut actions: Vec<_> = FLAGS
            .into_iter()
            .map(|(key, get)| {
                div()
                    .id(key)
                    .when(key == "replays.live.hideUnranked", |node| {
                        node.tooltip(|window, cx| {
                            gpui_kit::component::tooltip::Tooltip::new(t(
                                "replays.live.hideUnrankedHint",
                            ))
                            .build(window, cx)
                        })
                    })
                    .child(
                        Checkbox::new(SharedString::from(format!("live-filter-{key}")))
                            .text_label(cx, t(key))
                            .checked(*get(&mut filters))
                            .on_click(cx.listener(move |view, checked: &bool, _, cx| {
                                *get(&mut view.live.filters) = *checked;
                                view.live_filter_changed(cx);
                            })),
                    )
                    .into_any_element()
            })
            .collect();
        actions.push(
            vault::button("replays-live-filters", "replays.live.filters")
                .icon(crate::theme::icon("filter").size(px(15.)))
                .label(if count == 0 {
                    t("replays.live.filters")
                } else {
                    t_args(
                        "replays.live.filtersCount",
                        &[("count", &count.to_string())],
                    )
                })
                .selected(self.live.open)
                .on_click(cx.listener(|view, _, _, cx| {
                    view.live.open = !view.live.open;
                    cx.notify();
                }))
                .into_any_element(),
        );
        if count > 0 {
            actions.push(
                vault::button("replays-live-clear", "replays.live.clear")
                    .on_click(cx.listener(|view, _, window, cx| {
                        view.live.clear(window, cx);
                        view.live_filter_changed(cx);
                    }))
                    .into_any_element(),
            );
        }
        let (connected, groups) = self.core.read(cx).read(|state| {
            let groups = self
                .live
                .open
                .then(|| live_options(&state.lobby.live_games));
            (state.lobby.status == LobbyStatus::Connected, groups)
        });
        if connected {
            actions.push(
                div()
                    .id("live-replay-stream-status")
                    .role(Role::Status)
                    .aria_label(t("replays.live.updates"))
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .text_size(px(12.))
                    .text_color(colors.muted)
                    .child(div().size(px(6.)).rounded_full().bg(colors.ok))
                    .child(t("replays.live.updates"))
                    .into_any_element(),
            );
        }
        actions.push(self.live_sort_menu(cx));
        actions.push(self.layout_button(cx));
        let extra = groups
            .into_iter()
            .flatten()
            .zip(CHOICES)
            .map(|(options, (key, any, get))| {
                let selected = choices(get(&mut filters))
                    .into_iter()
                    .map(str::to_owned)
                    .collect::<Vec<_>>();
                filters::choices(
                    key,
                    key,
                    any,
                    options,
                    &selected,
                    move |view, value, _, cx| {
                        let field = get(&mut view.live.filters);
                        let mut selected = choices(field).into_iter().map(str::to_owned).collect();
                        filters::toggle(&mut selected, value);
                        *field = selected.join(",");
                        view.live_filter_changed(cx);
                    },
                    cx,
                )
            })
            .collect();
        let extra: Vec<AnyElement> = extra;
        div()
            .flex()
            .flex_col()
            .gap(colors.space(3))
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(colors.space(2))
                    .child(search)
                    .children(actions),
            )
            .when(!extra.is_empty(), |panel| {
                panel.child(vault::search_panel(extra, Vec::new(), Vec::new(), cx))
            })
    }
}

fn live_options(games: &[Game]) -> [Vec<(String, String)>; 4] {
    let mut types = BTreeSet::new();
    let mut mods = BTreeSet::new();
    let mut players = BTreeSet::new();
    let mut slots = BTreeSet::new();
    for game in games {
        if !game.game_type.is_empty() {
            types.insert(&game.game_type);
        }
        if !game.mod_name.is_empty() && !game.mod_name.eq_ignore_ascii_case(filters::COOP) {
            mods.insert(&game.mod_name);
        }
        players.insert(lineup_count(game));
        slots.insert(game.max_players);
    }
    [
        types
            .into_iter()
            .map(|value| (value.clone(), game_type_label(value)))
            .collect(),
        mods.into_iter()
            .map(|value| (value.clone(), mod_label(value)))
            .collect(),
        players
            .into_iter()
            .map(|value| (value.to_string(), value.to_string()))
            .collect(),
        slots
            .into_iter()
            .map(|value| {
                (
                    value.to_string(),
                    crate::i18n::t_count("replays.live.slots", value.into()),
                )
            })
            .collect(),
    ]
}

#[cfg(test)]
mod tests {
    use super::{live_indices, MapIndex, Sort};
    use faf_domain::state::{Game, LiveReplayFilters};

    #[test]
    fn live_replay_filters_use_lineups_and_combined_choices() {
        let game = |id, kind: &str, players: &[&str], observers: &[&str]| Game {
            id,
            title: "Match".into(),
            host: "Host".into(),
            players: 1,
            max_players: 4,
            map: "scmp_009".into(),
            mod_name: "faf".into(),
            average_rating: 1500,
            rating_type: "global".into(),
            password_protected: false,
            visibility: "public".into(),
            game_type: kind.into(),
            launched_at: Some(10),
            hosted_at: None,
            rating_min: None,
            rating_max: None,
            enforce_rating_range: false,
            teams: [
                (
                    "2".into(),
                    players.iter().map(|name| (*name).into()).collect(),
                ),
                (
                    "-1".into(),
                    observers.iter().map(|name| (*name).into()).collect(),
                ),
            ]
            .into(),
            sim_mods: [("foo".into(), "Test Tweak".into())].into(),
        };
        let games = [
            game(1, "custom", &["Alpha", "Bravo"], &["Charlie"]),
            game(2, "matchmaker", &["alpha"], &["Charlie"]),
            game(3, "coop", &["Alpha", "Bravo"], &[]),
            game(4, "matchmaker", &["Alpha", "Bravo"], &[]),
        ];
        let filters = LiveReplayFilters {
            game_type: "custom, matchmaker".into(),
            active_players: "2,3".into(),
            friends_only: true,
            hide_single_player: true,
            search: "test tweak".into(),
            ..Default::default()
        };
        let friends = [String::from("ALPHA")];
        let maps = MapIndex::default();
        let matches = |filters: &LiveReplayFilters| {
            live_indices(
                &games,
                &friends,
                filters,
                (Sort::Started, true),
                &maps,
                |game| game.id != 4,
            )
        };
        assert_eq!(matches(&filters), [3, 0]);
        assert_eq!(
            matches(&LiveReplayFilters {
                hide_unranked: true,
                ..filters.clone()
            }),
            [0]
        );
        assert!(matches(&LiveReplayFilters {
            hide_modded: true,
            ..filters
        })
        .is_empty());
    }
}
