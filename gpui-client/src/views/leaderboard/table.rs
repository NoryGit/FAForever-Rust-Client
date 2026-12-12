//! The leaderboard table, a port of `LeaderboardTable.tsx`: sortable columns,
//! one column per rating board (whose header ranks the ladder by that board),
//! and a virtual list of fixed-height rows. The sort is the part with a rule
//! in it, so it is a pure function with its own tests.

use std::cmp::Ordering;
use std::collections::HashMap;
use std::ops::Range;

use faf_domain::state::{LeaderboardEntry, PlayerRatings};

use super::*;

/// Every row is this tall, which is what lets the list be a `uniform_list`:
/// the web row's 8 px padding around a 24 px avatar and its rule.
const ROW_HEIGHT: f32 = 41.;
/// The header row (`.leaderboard-table th`): 12 px text over 8 px padding
/// and its rule.
const HEADER_HEIGHT: f32 = 37.;

/// The columns other than the boards, in the web client's names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Field {
    Rank,
    Player,
    Division,
    Score,
    Mean,
    Deviation,
    Games,
    Updated,
}

impl Field {
    /// The optional columns of the rating table, in the order they are drawn,
    /// with the settings key and the catalogue key of each.
    pub const OPTIONAL: [(Field, &'static str, &'static str); 4] = [
        (Field::Mean, "mean", "leaderboard.column.mean"),
        (
            Field::Deviation,
            "deviation",
            "leaderboard.column.deviation",
        ),
        (Field::Games, "games", "leaderboard.column.games"),
        (Field::Updated, "updated", "leaderboard.column.updated"),
    ];

    /// The column a stored settings key names, if it is still one.
    pub fn from_key(key: &str) -> Option<Field> {
        Self::OPTIONAL
            .iter()
            .find(|(_, stored, _)| *stored == key)
            .map(|(field, _, _)| *field)
    }

    /// The key the settings list stores this column under.
    pub fn key(self) -> Option<&'static str> {
        Self::OPTIONAL
            .iter()
            .find(|(field, _, _)| *field == self)
            .map(|(_, key, _)| *key)
    }

    fn label_key(self) -> &'static str {
        match self {
            Field::Rank => "leaderboard.column.rank",
            Field::Player => "leaderboard.column.player",
            Field::Division => "leaderboard.column.division",
            Field::Score => "leaderboard.column.score",
            Field::Mean => "leaderboard.column.mean",
            Field::Deviation => "leaderboard.column.deviation",
            Field::Games => "leaderboard.column.games",
            Field::Updated => "leaderboard.column.updated",
        }
    }
}

/// One column: a field of the entry, or a rating board by technical name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Column {
    Field(Field),
    Board(String),
}

impl Column {
    fn label(&self) -> String {
        match self {
            Column::Field(field) => t(field.label_key()),
            Column::Board(board) => format::leaderboard_label(board),
        }
    }

    fn width(&self) -> Option<f32> {
        match self {
            Column::Field(Field::Player) => None,
            Column::Field(Field::Rank) => Some(66.),
            Column::Field(Field::Division) => Some(170.),
            Column::Field(Field::Score | Field::Games | Field::Mean) => Some(62.),
            Column::Field(Field::Deviation) => Some(78.),
            Column::Field(Field::Updated) => Some(140.),
            // `calc(5ch + 2 * var(--space-3))`: five 12 px digits and the
            // cell's padding.
            Column::Board(_) => Some(60.),
        }
    }
}

/// Every board this page knows a rating for, by player and board. A player
/// with no row on a board is not in the inner map.
pub type CrossRatings = HashMap<i32, HashMap<String, i32>>;

pub fn cross_rating_index(ratings: &[PlayerRatings]) -> CrossRatings {
    ratings
        .iter()
        .map(|player| {
            (
                player.player_id,
                player
                    .ratings
                    .iter()
                    .map(|board| (board.leaderboard.clone(), board.rating))
                    .collect(),
            )
        })
        .collect()
}

/// One column and a direction.
#[derive(Debug, Clone, PartialEq)]
pub struct Sort {
    pub column: Column,
    pub descending: bool,
}

impl Default for Sort {
    fn default() -> Self {
        Self {
            column: Column::Field(Field::Rank),
            descending: false,
        }
    }
}

impl Sort {
    /// The sort after pressing `column`'s header: the same column flips, a new
    /// one opens on its highest value, except the rank and the name, whose
    /// top is first and A.
    pub fn pressed(&self, column: Column) -> Sort {
        if self.column == column {
            return Sort {
                column,
                descending: !self.descending,
            };
        }
        let descending = !matches!(column, Column::Field(Field::Rank | Field::Player));
        Sort { column, descending }
    }
}

enum Value<'a> {
    Number(f64),
    Text(&'a str),
}

fn cell_value<'a>(
    entry: &'a LeaderboardEntry,
    column: &Column,
    active_board: &str,
    cross: &CrossRatings,
) -> Option<Value<'a>> {
    let number = |value: Option<i32>| value.map(|value| Value::Number(value.into()));
    match column {
        Column::Board(board) if board == active_board => number(entry.rating),
        Column::Board(board) => number(
            cross
                .get(&entry.player_id)
                .and_then(|boards| boards.get(board))
                .copied(),
        ),
        Column::Field(field) => match field {
            Field::Rank => number(Some(entry.rank)),
            Field::Player => Some(Value::Text(&entry.player_name)),
            Field::Division => number(entry.division_order),
            Field::Score => number(entry.score),
            Field::Mean => entry.mean.map(Value::Number),
            Field::Deviation => entry.deviation.map(Value::Number),
            Field::Games => number(Some(entry.games_played)),
            Field::Updated => entry.update_time.as_deref().map(Value::Text),
        },
    }
    .filter(|value| !matches!(value, Value::Text(text) if text.is_empty()))
}

fn compare_values(left: &Value, right: &Value) -> Ordering {
    match (left, right) {
        (Value::Number(left), Value::Number(right)) => {
            left.partial_cmp(right).unwrap_or(Ordering::Equal)
        }
        (Value::Text(left), Value::Text(right)) => left.to_lowercase().cmp(&right.to_lowercase()),
        (Value::Number(_), Value::Text(_)) => Ordering::Less,
        (Value::Text(_), Value::Number(_)) => Ordering::Greater,
    }
}

/// `indices` into `entries`, in the order the table draws them. A row with no
/// value in the sorted column goes last either way round: a player with no
/// rating on a board is not the worst one on it.
pub fn sort_indices(
    entries: &[LeaderboardEntry],
    mut indices: Vec<usize>,
    sort: &Sort,
    active_board: &str,
    cross: &CrossRatings,
) -> Vec<usize> {
    indices.sort_by(|&a, &b| {
        let left = cell_value(&entries[a], &sort.column, active_board, cross);
        let right = cell_value(&entries[b], &sort.column, active_board, cross);
        match (left, right) {
            (None, None) => Ordering::Equal,
            (None, Some(_)) => Ordering::Greater,
            (Some(_), None) => Ordering::Less,
            (Some(left), Some(right)) => {
                let order = compare_values(&left, &right);
                if sort.descending {
                    order.reverse()
                } else {
                    order
                }
            }
        }
    });
    indices
}

/// What a cell says. Ratings are written without a thousands separator, the
/// same as in the details panel.
fn cell_text(
    entry: &LeaderboardEntry,
    column: &Column,
    active_board: &str,
    cross: &CrossRatings,
) -> String {
    if *column == Column::Field(Field::Player) {
        return if entry.player_name.is_empty() {
            t("common.unknown")
        } else {
            entry.player_name.clone()
        };
    }
    let Some(value) = cell_value(entry, column, active_board, cross) else {
        return t("common.notAvailable");
    };
    match (column, value) {
        (Column::Field(Field::Division), _) => names::tier_label(
            entry.division.as_deref().unwrap_or_default(),
            entry.subdivision.as_deref().unwrap_or_default(),
        ),
        (Column::Field(Field::Mean | Field::Deviation), Value::Number(number)) => {
            format::decimal(number)
        }
        // The web writes this column with `Date.toLocaleString`.
        (Column::Field(Field::Updated), Value::Text(text)) => {
            crate::datetime::numeric_date_time_of(text, text)
        }
        (_, Value::Number(number)) => format!("{}", number.round() as i64),
        (_, Value::Text(text)) => text.to_string(),
    }
}

/// Which of the two tables.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TableKind {
    Ratings,
    League,
}

/// A table's own state: its sort, its drawing order and its scroll position.
#[derive(Default)]
pub struct Table {
    pub sort: Sort,
    /// Indices into the table's entries, filtered and sorted.
    pub order: Vec<usize>,
    pub scroll: UniformListScrollHandle,
}

impl Table {
    pub fn to_top(&self) {
        self.scroll.scroll_to_item(0, ScrollStrategy::Top);
    }
}

impl LeaderboardView {
    fn table_state(&self, kind: TableKind) -> &Table {
        match kind {
            TableKind::Ratings => &self.ratings.table,
            TableKind::League => &self.league.table,
        }
    }

    fn table_entries(&self, kind: TableKind) -> &[LeaderboardEntry] {
        match kind {
            TableKind::Ratings => &self.state.rating_page.entries,
            TableKind::League => &self.state.season_entries,
        }
    }

    fn table_columns(&self, kind: TableKind) -> Vec<Column> {
        match kind {
            TableKind::Ratings => {
                let mut columns = vec![Column::Field(Field::Rank), Column::Field(Field::Player)];
                columns.extend(
                    self.state
                        .rating_leaderboards
                        .iter()
                        .map(|board| Column::Board(board.technical_name.clone())),
                );
                columns.extend(
                    Field::OPTIONAL
                        .iter()
                        .filter(|(field, _, _)| self.columns.contains(field))
                        .map(|(field, _, _)| Column::Field(*field)),
                );
                columns
            }
            TableKind::League => [
                Field::Rank,
                Field::Player,
                Field::Division,
                Field::Score,
                Field::Games,
            ]
            .into_iter()
            .map(Column::Field)
            .collect(),
        }
    }

    fn active_board(&self, kind: TableKind) -> &str {
        match kind {
            TableKind::Ratings => &self.state.rating_query.leaderboard,
            TableKind::League => "",
        }
    }

    fn table_selected(&self, kind: TableKind) -> Option<i32> {
        match kind {
            TableKind::Ratings => self.ratings.selected,
            TableKind::League => self.league.selected,
        }
    }

    /// Re-sort `kind`'s rows from `indices` (every entry for the ratings
    /// table, the filtered ones for the league table).
    pub(super) fn resort(&mut self, kind: TableKind, indices: Vec<usize>) {
        let order = sort_indices(
            self.table_entries(kind),
            indices,
            &self.table_state(kind).sort,
            self.active_board(kind),
            &self.cross,
        );
        match kind {
            TableKind::Ratings => self.ratings.table.order = order,
            TableKind::League => self.league.table.order = order,
        }
    }

    fn press_header(&mut self, kind: TableKind, column: Column, cx: &mut Context<Self>) {
        let sort = self.table_state(kind).sort.pressed(column.clone());
        match kind {
            TableKind::Ratings => {
                self.ratings.table.sort = sort;
                let indices = (0..self.state.rating_page.entries.len()).collect();
                self.resort(kind, indices);
                self.ratings.table.to_top();
                // A board's header ranks the whole ladder by that board, which
                // is the server's question, not a re-sort of this page.
                if let Column::Board(board) = column {
                    if board != self.state.rating_query.leaderboard {
                        let query = RatingQuery {
                            leaderboard: board,
                            page: 1,
                            ..self.state.rating_query.clone()
                        };
                        self.load_ratings(query, cx);
                    }
                }
            }
            TableKind::League => {
                self.league.table.sort = sort;
                self.filter_league(cx);
            }
        }
        cx.notify();
    }

    fn select_row(&mut self, kind: TableKind, player_id: i32, cx: &mut Context<Self>) {
        match kind {
            TableKind::Ratings => self.ratings.selected = Some(player_id),
            TableKind::League => self.league.selected = Some(player_id),
        }
        cx.notify();
    }

    /// The table, or `empty_key`'s sentence when it has no rows.
    pub(super) fn table(
        &self,
        kind: TableKind,
        empty_key: &str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let colors = tokens(cx).clone();
        let table = self.table_state(kind);
        if table.order.is_empty() {
            return empty(t(empty_key), cx).into_any_element();
        }
        let total = table.order.len();
        let shown = match kind {
            TableKind::Ratings => total,
            TableKind::League => total.min(super::league_panel::ROW_BATCH + self.league.extra_rows),
        };
        let columns = self.table_columns(kind);
        let active = self.active_board(kind).to_string();
        let header = div()
            .id(("leaderboard-header", kind as usize))
            .role(Role::Row)
            .flex()
            .w_full()
            .flex_none()
            .bg(colors.surface)
            .border_b_1()
            .border_color(colors.border_strong)
            .text_color(colors.muted)
            .font_weight(FontWeight::SEMIBOLD)
            .children(columns.into_iter().enumerate().map(|(index, column)| {
                let sorted = table.sort.column == column;
                let ranked = matches!(&column, Column::Board(board) if *board == active);
                let label = column.label();
                let arrow = if table.sort.descending { "↓" } else { "↑" };
                let pressed = column.clone();
                sized(
                    div()
                        .id(("leaderboard-sort", index))
                        .role(Role::ColumnHeader)
                        .aria_label(label.clone())
                        .tab_index(0)
                        .flex()
                        .items_center()
                        .gap(colors.space(1))
                        .h(px(HEADER_HEIGHT))
                        .px(colors.space(3))
                        .cursor_pointer()
                        .when(ranked, |cell| cell.text_color(colors.text))
                        .hover(|style| style.bg(colors.surface_hover).text_color(colors.text))
                        .focus_visible(|style| {
                            style
                                .border_1()
                                .border_color(colors.accent)
                                .text_color(colors.text)
                        })
                        .on_click(cx.listener({
                            let pressed = pressed.clone();
                            move |this, _, _, cx| this.press_header(kind, pressed.clone(), cx)
                        }))
                        .on_key_down(cx.listener(move |this, event: &KeyDownEvent, _, cx| {
                            if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                                this.press_header(kind, pressed.clone(), cx);
                                cx.stop_propagation();
                            }
                        }))
                        .child(div().truncate().child(label))
                        .when(sorted, |cell| cell.child(arrow)),
                    &column,
                )
            }));
        let rows = uniform_list(
            ("leaderboard-rows", kind as usize),
            shown,
            cx.processor(move |this, range: Range<usize>, window, cx| {
                this.table_rows(kind, range, window, cx)
            }),
        )
        .track_scroll(&table.scroll)
        .flex_1()
        .min_h_0()
        .w_full();
        div()
            .id(("leaderboard-table", kind as usize))
            .role(Role::Table)
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .text_size(px(12.))
            .child(header)
            .child(rows)
            .when(shown < total, |table| {
                let more = (total - shown).min(super::league_panel::ROW_BATCH);
                table.child(
                    div()
                        .flex()
                        .flex_none()
                        .justify_center()
                        .p(colors.space(2))
                        .child(
                            crate::controls::button("leaderboard-show-more")
                                .label(t_args(
                                    "leaderboard.showMore",
                                    &[("count", &more.to_string())],
                                ))
                                .on_click(cx.listener(move |view, _, _, cx| {
                                    view.league.extra_rows += more;
                                    cx.notify();
                                })),
                        ),
                )
            })
            .into_any_element()
    }

    fn table_rows(
        &mut self,
        kind: TableKind,
        range: Range<usize>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let colors = tokens(cx).clone();
        let columns = self.table_columns(kind);
        let active = self.active_board(kind).to_string();
        let selected = self.table_selected(kind);
        let order = &self.table_state(kind).order;
        let entries = self.table_entries(kind);
        range
            .filter_map(|position| {
                let entry = entries.get(*order.get(position)?)?.clone();
                let is_selected = selected == Some(entry.player_id);
                let player_id = entry.player_id;
                let login = entry.player_name.clone();
                let open_login = login.clone();
                let core = self.core.clone();
                let row = div()
                    .id(("leaderboard-row", position))
                    .role(Role::Row)
                    .aria_label(format!("#{} {}", entry.rank, login))
                    .aria_selected(is_selected)
                    .tab_index(0)
                    .flex()
                    .items_center()
                    .w_full()
                    .h(px(ROW_HEIGHT))
                    .border_b_1()
                    .border_color(colors.border)
                    .cursor_pointer()
                    .when(is_selected, |row| row.bg(colors.surface_hover))
                    .hover(|style| style.bg(colors.surface_hover))
                    .focus_visible(|style| {
                        style.bg(colors.surface_hover).border_color(colors.accent)
                    })
                    .on_click(cx.listener(move |this, click: &ClickEvent, window, cx| {
                        this.select_row(kind, player_id, cx);
                        if click.click_count() == 2 {
                            player_card::open(
                                &this.core,
                                Some(player_id),
                                open_login.clone(),
                                None,
                                window,
                                cx,
                            );
                        }
                    }))
                    .on_key_down(cx.listener(move |this, event: &KeyDownEvent, _, cx| {
                        if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                            this.select_row(kind, player_id, cx);
                            cx.stop_propagation();
                        }
                    }))
                    .children(columns.iter().map(|column| {
                        let cell = match column {
                            Column::Field(Field::Player) => self
                                .player_cell(&entry, position, core.clone(), cx)
                                .into_any_element(),
                            Column::Field(Field::Division) if entry.division.is_some() => {
                                division_cell(
                                    &entry,
                                    cell_text(&entry, column, &active, &self.cross),
                                )
                                .into_any_element()
                            }
                            _ => div()
                                .truncate()
                                .child(cell_text(&entry, column, &active, &self.cross))
                                .into_any_element(),
                        };
                        let ranked = matches!(column, Column::Board(board) if *board == active);
                        sized(
                            div()
                                .flex()
                                .items_center()
                                .h_full()
                                .px(colors.space(3))
                                .overflow_hidden()
                                .when(*column == Column::Field(Field::Rank), |cell| {
                                    cell.font_weight(FontWeight::SEMIBOLD)
                                        .when(is_selected, |cell| {
                                            cell.border_l_2().border_color(colors.accent)
                                        })
                                })
                                .when(ranked, |cell| cell.font_weight(FontWeight::SEMIBOLD))
                                .when(matches!(column, Column::Board(_)) && !ranked, |cell| {
                                    cell.text_color(colors.muted)
                                })
                                .child(cell),
                            column,
                        )
                    }));
                Some(row.into_any_element())
            })
            .collect()
    }

    /// The avatar and the name. The name opens the player card, as the name in
    /// the web client opens the player menu whose first entry is the card; a
    /// click elsewhere on the row selects it for the panel beside the table.
    fn player_cell(
        &self,
        entry: &LeaderboardEntry,
        position: usize,
        core: Entity<Core>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let colors = tokens(cx).clone();
        let player_id = entry.player_id;
        let name = entry.player_name.clone();
        let avatar = match &entry.avatar_url {
            Some(url) => div()
                .id(("leaderboard-avatar", position))
                .w(px(40.))
                .h(px(20.))
                .flex_none()
                .child(crate::avatar::avatar(url.clone(), 40., 20.))
                .when_some(
                    entry.avatar_tooltip.clone().filter(|tip| !tip.is_empty()),
                    |this, text| this.tooltip(tip(text)),
                )
                .into_any_element(),
            None => div().w(px(40.)).h(px(20.)).flex_none().into_any_element(),
        };
        let label = if name.is_empty() {
            div()
                .text_color(colors.muted)
                .child(t("common.unknown"))
                .into_any_element()
        } else {
            let click_name = name.clone();
            let key_name = name.clone();
            let key_core = core.clone();
            div()
                .id(("leaderboard-name", position))
                .role(Role::Link)
                .aria_label(name.clone())
                .tab_index(0)
                .min_w_0()
                .truncate()
                .rounded(colors.radius("sm"))
                .cursor_pointer()
                .hover(|style| style.underline())
                .focus_visible(|style| style.border_1().border_color(colors.accent))
                .on_click(move |_, window, cx| {
                    cx.stop_propagation();
                    player_card::open(&core, Some(player_id), click_name.clone(), None, window, cx);
                })
                .on_key_down(move |event: &KeyDownEvent, window, cx| {
                    if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                        cx.stop_propagation();
                        player_card::open(
                            &key_core,
                            Some(player_id),
                            key_name.clone(),
                            None,
                            window,
                            cx,
                        );
                    }
                })
                .child(name)
                .into_any_element()
        };
        div()
            .flex()
            .items_center()
            .gap(colors.space(2))
            .min_w_0()
            .child(avatar)
            .child(label)
    }
}

/// A tier as its badge and its name in one cell. The badge's slot is kept when
/// a tier has none, so the names line up.
fn division_cell(entry: &LeaderboardEntry, label: String) -> Div {
    let image = entry
        .division_medium_image_url
        .clone()
        .or_else(|| entry.division_image_url.clone())
        .filter(|url| !url.is_empty());
    div()
        .flex()
        .items_center()
        .gap(px(8.))
        .min_w_0()
        .child(
            div()
                .w(px(36.))
                .h(px(18.))
                .flex_none()
                .children(image.map(|url| {
                    crate::http::pictures::img(url)
                        .w(px(36.))
                        .h(px(18.))
                        .object_fit(ObjectFit::Contain)
                })),
        )
        .child(div().truncate().child(label))
}

/// A header or body cell at its column's width.
fn sized<E: Styled>(cell: E, column: &Column) -> E {
    match column.width() {
        Some(width) => cell.w(px(width)).flex_none(),
        None => cell.flex_1().min_w(px(150.)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    // `gpui_kit::*` brings GPUI's own `test` attribute; the standard one is meant.
    use faf_domain::state::BoardRating;
    use std::prelude::rust_2021::test;

    fn entry(player_id: i32, rank: i32, rating: Option<i32>) -> LeaderboardEntry {
        LeaderboardEntry {
            player_id,
            rank,
            player_name: format!("player{player_id}"),
            avatar_url: None,
            avatar_tooltip: None,
            score: None,
            rating,
            mean: None,
            deviation: None,
            games_played: rank * 10,
            won_games: None,
            update_time: None,
            division: None,
            subdivision: None,
            division_order: None,
            highest_score: None,
            division_image_url: None,
            division_medium_image_url: None,
            returning_player: None,
        }
    }

    fn ids(entries: &[LeaderboardEntry], order: &[usize]) -> Vec<i32> {
        order
            .iter()
            .map(|&index| entries[index].player_id)
            .collect()
    }

    #[test]
    fn number_columns_read_downwards_first() {
        let entries = [
            entry(1, 1, Some(2_400)),
            entry(2, 2, Some(1_800)),
            entry(3, 3, Some(2_100)),
        ];
        let sort = Sort::default().pressed(Column::Board("global".into()));
        assert!(sort.descending);
        let order = sort_indices(
            &entries,
            vec![0, 1, 2],
            &sort,
            "global",
            &CrossRatings::new(),
        );
        assert_eq!(ids(&entries, &order), [1, 3, 2]);
    }

    #[test]
    fn rows_without_a_value_stay_last_either_way() {
        let entries = [
            entry(1, 1, None),
            entry(2, 2, Some(1_800)),
            entry(3, 3, Some(2_100)),
        ];
        let cross = cross_rating_index(&[
            PlayerRatings {
                player_id: 2,
                ratings: vec![BoardRating {
                    leaderboard: "1v1".into(),
                    rating: 1_500,
                    games_played: 40,
                }],
            },
            PlayerRatings {
                player_id: 3,
                ratings: vec![BoardRating {
                    leaderboard: "1v1".into(),
                    rating: 1_900,
                    games_played: 70,
                }],
            },
        ]);
        let down = Sort {
            column: Column::Board("1v1".into()),
            descending: true,
        };
        let order = sort_indices(&entries, vec![0, 1, 2], &down, "global", &cross);
        assert_eq!(ids(&entries, &order), [3, 2, 1]);
        let up = down.pressed(Column::Board("1v1".into()));
        let order = sort_indices(&entries, vec![0, 1, 2], &up, "global", &cross);
        assert_eq!(ids(&entries, &order), [2, 3, 1]);
    }

    #[test]
    fn rank_and_name_read_upwards() {
        let entries = [entry(3, 3, None), entry(1, 1, None), entry(2, 2, None)];
        let sort = Sort {
            column: Column::Board("x".into()),
            descending: true,
        }
        .pressed(Column::Field(Field::Rank));
        assert!(!sort.descending);
        let order = sort_indices(
            &entries,
            vec![0, 1, 2],
            &sort,
            "global",
            &CrossRatings::new(),
        );
        assert_eq!(ids(&entries, &order), [1, 2, 3]);
        assert!(
            !Sort::default()
                .pressed(Column::Field(Field::Player))
                .descending
        );
    }
}
