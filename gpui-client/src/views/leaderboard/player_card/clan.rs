//! The player card's Clan tab, a port of
//! `ui/src/features/player-card/PlayerClanView.tsx`: the clan's overview,
//! its facts and its roster, with clan management under it on your own card
//! (`clan/manage.rs`, the port of `ClanManagement.tsx`).

mod manage;

use crate::urls::https_link as https_url;
use faf_domain::state::{ClanMember, PlayerCardCommand, PlayerCardProfile};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{IconName, Sizable};
use gpui_kit::prelude::*;
use gpui_kit::*;

use super::{parts, PlayerCard};
use crate::i18n::{t, t_args};
use crate::theme::tokens;
use crate::views::leaderboard::format;

/// The narrowest a member card may be (`minmax(240px, 1fr)`).
const MEMBER_MIN_WIDTH: f32 = 240.;

#[derive(Default)]
pub(super) struct State {
    search: Option<Entity<InputState>>,
    manage: manage::State,
    _subscriptions: Vec<Subscription>,
}

/// A date as the card shows it, or "N/A" for none.
fn display_date(value: &str) -> String {
    if value.trim().is_empty() {
        t("common.notAvailable")
    } else {
        format::date(value)
    }
}

/// The member who joined last, skipping any without a join date.
fn newest_of(members: &[ClanMember]) -> Option<&ClanMember> {
    members
        .iter()
        .filter(|member| {
            member
                .joined_at
                .get(..10)
                .is_some_and(|day| day.starts_with(|c: char| c.is_ascii_digit()))
        })
        .max_by(|left, right| left.joined_at.cmp(&right.joined_at))
}

/// The same name, ignoring case, as the web client's base-sensitivity compare.
fn same_name(left: &str, right: &str) -> bool {
    left.to_lowercase() == right.to_lowercase()
}

pub(super) fn render(
    card: &mut PlayerCard,
    profile: &PlayerCardProfile,
    window: &mut Window,
    cx: &mut Context<PlayerCard>,
) -> AnyElement {
    let (own_id, self_login) = card.read(cx, |state| {
        let player = state.auth.player.as_ref();
        (
            player.map(|player| player.id),
            player.map(|player| player.name.clone()).unwrap_or_default(),
        )
    });
    // Whether this is your own card, and so whether anything here can change.
    let manageable = own_id == Some(profile.player_id);
    if manageable {
        manage::load_on_visit(card, window, cx);
    }
    let Some(clan) = profile.clan.as_ref() else {
        // On your own card, "no clan" is where founding one and redeeming an
        // invitation are offered.
        return if manageable {
            manage::render(card, window, cx)
        } else {
            parts::empty(t("playerCard.clan.none"), cx).into_any_element()
        };
    };
    let colors = tokens(cx).clone();
    let leader = clan.leader.trim().to_string();
    let founder = clan.founder.trim().to_string();
    let is_self_leader = !leader.is_empty() && same_name(&leader, &self_login);
    let website = https_url(&clan.website_url);

    let mut actions: Vec<AnyElement> = Vec::new();
    if !leader.is_empty() && !is_self_leader {
        let login = leader.clone();
        actions.push(
            crate::controls::button("clan-message-leader")
                .small()
                .label(t_args(
                    "playerCard.clan.messageLeader",
                    &[("leader", &leader)],
                ))
                .on_click(cx.listener(move |card, _, window, cx| {
                    card.message_player(login.clone(), window, cx);
                }))
                .into_any_element(),
        );
    }
    if let Some(url) = website {
        actions.push(
            crate::controls::button("clan-website")
                .small()
                .icon(IconName::ExternalLink)
                .label(t("playerCard.clan.visitWebsite"))
                .on_click(move |_, _, cx| cx.open_url(&url))
                .into_any_element(),
        );
    }
    // The leader cannot leave; the disband panel is their way out.
    if manageable && !is_self_leader {
        actions.push(manage::leave_action(card, &clan.name, cx));
    }

    let header = div()
        .flex()
        .flex_wrap()
        .items_start()
        .justify_between()
        .gap(colors.space(3))
        .child(
            div()
                .flex()
                .flex_col()
                .gap(colors.space(1))
                .min_w_0()
                .child(parts::eyebrow(
                    t_args("playerCard.clan.eyebrow", &[("id", &clan.id)]),
                    cx,
                ))
                .child(
                    div()
                        .text_size(px(15.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(format!("[{}] {}", clan.tag, clan.name)),
                )
                .child(
                    div()
                        .text_size(px(12.))
                        .text_color(colors.muted)
                        .child(format!(
                            "{} \u{b7} {}",
                            t_args(
                                "playerCard.clan.founded",
                                &[("date", &display_date(&clan.created_at))]
                            ),
                            t(if clan.requires_invitation {
                                "playerCard.clan.invitationOnly"
                            } else {
                                "playerCard.clan.openToJoin"
                            })
                        )),
                ),
        )
        .child(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .justify_end()
                .gap(colors.space(2))
                .children(actions),
        );
    let description = div()
        .max_w(px(780.))
        .text_size(px(12.))
        .line_height(relative(1.5))
        .text_color(colors.muted)
        .child(if clan.description.is_empty() {
            t("playerCard.clan.noDescription")
        } else {
            clan.description.clone()
        });

    let newest = newest_of(&clan.members);
    let fact = |label: String, value: AnyElement| {
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .gap(px(2.))
            .px(colors.space(3))
            .py(colors.space(2))
            .bg(colors.bg)
            .child(
                div()
                    .text_size(px(11.))
                    .text_color(colors.muted)
                    .child(label),
            )
            .child(div().text_size(px(12.)).child(value))
    };
    let facts = vec![
        fact(
            t("playerCard.clan.leader"),
            person("leader", &leader, &clan.members, true, cx),
        ),
        fact(
            t("playerCard.clan.founder"),
            person("founder", &founder, &clan.members, false, cx),
        ),
        fact(
            t("playerCard.clan.newestMember"),
            match newest {
                Some(member) => div()
                    .id("clan-newest-member")
                    .flex()
                    .items_center()
                    .gap(colors.space(2))
                    .child(person("newest", &member.login, &clan.members, false, cx))
                    .child(
                        div()
                            .text_color(colors.muted)
                            .child(display_date(&member.joined_at)),
                    )
                    .tooltip(parts::tip(t_args(
                        "playerCard.clan.joined",
                        &[("date", &display_date(&member.joined_at))],
                    )))
                    .into_any_element(),
                None => t("common.notAvailable").into_any_element(),
            },
        ),
        fact(
            t("playerCard.clan.members"),
            clan.members.len().to_string().into_any_element(),
        ),
    ];
    // Four in a row, two by two where the card is narrower.
    let per_row = if f32::from(window.viewport_size().width) <= 900. {
        2
    } else {
        4
    };
    let mut fact_rows = div()
        .flex()
        .flex_col()
        .gap(px(1.))
        .mt(colors.space(2))
        .overflow_hidden()
        .bg(colors.border);
    let mut facts = facts.into_iter().peekable();
    while facts.peek().is_some() {
        fact_rows = fact_rows.child(
            div()
                .flex()
                .gap(px(1.))
                .children(facts.by_ref().take(per_row)),
        );
    }

    let overview = parts::panel(cx)
        .flex()
        .flex_col()
        .gap(colors.space(3))
        .p(colors.space(4))
        .child(header)
        .child(description)
        .child(fact_rows);

    let search = search_input(card, window, cx);
    let needle = search.read(cx).value().trim().to_lowercase();
    let members: Vec<&ClanMember> = clan
        .members
        .iter()
        .filter(|member| member.login.to_lowercase().contains(&needle))
        .collect();
    let roster_heading = div()
        .flex()
        .items_end()
        .justify_between()
        .gap(colors.space(3))
        .mb(colors.space(3))
        .child(
            div()
                .flex()
                .flex_col()
                .gap(colors.space(1))
                .child(parts::eyebrow(t("playerCard.clan.rosterEyebrow"), cx))
                .child(
                    div()
                        .text_size(px(15.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(t("playerCard.clan.rosterTitle")),
                ),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap(colors.space(1))
                .w(px(360.))
                .max_w_full()
                .text_size(px(11.))
                .text_color(colors.muted)
                .child(t("playerCard.clan.search"))
                .child(
                    // `.player-card-search input`.
                    Input::new(&search)
                        .small()
                        .h(px(34.))
                        .px(colors.space(3))
                        .bg(colors.bg)
                        .border_color(colors.border_strong)
                        .rounded(colors.radius("md"))
                        .text_size(px(13.))
                        .cleanable(true)
                        .aria_label(t("playerCard.clan.search")),
                ),
        );
    let roster = member_grid(&members, &leader, window, cx);

    div()
        .flex()
        .flex_col()
        .gap(colors.space(4))
        .child(overview)
        .child(div().child(roster_heading).child(roster))
        .when(manageable, |this| {
            this.child(manage::render(card, window, cx))
        })
        .into_any_element()
}

fn search_input(
    card: &mut PlayerCard,
    window: &mut Window,
    cx: &mut Context<PlayerCard>,
) -> Entity<InputState> {
    if let Some(search) = &card.clan.search {
        return search.clone();
    }
    let search = cx
        .new(|cx| InputState::new(window, cx).placeholder(t("playerCard.clan.searchPlaceholder")));
    card.clan
        ._subscriptions
        .push(cx.subscribe(&search, |_, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        }));
    card.clan.search = Some(search.clone());
    search
}

/// Open a member's card, by id when the roster has them, else by name.
fn open_profile(card: &PlayerCard, player_id: Option<i32>, login: String, cx: &App) {
    card.send(PlayerCardCommand::Open { player_id, login }, cx);
}

/// A leader, founder or newest member, opening their card like a roster
/// entry does. A founder who has left is opened by name.
fn person(
    slot: &'static str,
    login: &str,
    members: &[ClanMember],
    crown: bool,
    cx: &mut Context<PlayerCard>,
) -> AnyElement {
    if login.is_empty() {
        return t("common.notAvailable").into_any_element();
    }
    let colors = tokens(cx).clone();
    let player_id = members
        .iter()
        .find(|member| same_name(&member.login, login))
        .map(|member| member.player_id);
    let name = login.to_string();
    let label = t_args("playerCard.clan.openProfile", &[("login", login)]);
    div()
        .id(SharedString::from(format!("clan-person-{slot}-{login}")))
        .role(Role::Button)
        .aria_label(label.clone())
        .flex()
        .items_center()
        .gap(colors.space(2))
        .min_w_0()
        .cursor_pointer()
        .rounded(colors.radius("sm"))
        .hover(|style| style.underline())
        .tooltip(parts::tip(label))
        .on_click(cx.listener(move |card, _, _, cx| {
            open_profile(card, player_id, name.clone(), cx);
        }))
        .child(div().truncate().child(login.to_string()))
        .when(crown, |this| this.child(crown_icon(cx)))
        .into_any_element()
}

fn crown_icon(cx: &App) -> impl IntoElement {
    svg()
        .path("icons/crown.svg")
        .size(px(14.))
        .flex_none()
        .text_color(tokens(cx).text)
}

/// The roster as cards, as many to a row as fit.
fn member_grid(
    members: &[&ClanMember],
    leader: &str,
    window: &Window,
    cx: &mut Context<PlayerCard>,
) -> Div {
    let colors = tokens(cx).clone();
    let columns = super::fill_columns(window, MEMBER_MIN_WIDTH, 8.);
    let mut grid = div().flex().flex_col().gap(colors.space(2));
    for (row_index, row) in members.chunks(columns).enumerate() {
        let mut line = div().flex().gap(colors.space(2));
        for member in row {
            line = line.child(member_card(member, leader, cx));
        }
        for gap in row.len()..columns {
            line = line.child(
                div()
                    .id(SharedString::from(format!(
                        "clan-member-gap-{row_index}-{gap}"
                    )))
                    .flex_1()
                    .min_w_0(),
            );
        }
        grid = grid.child(line);
    }
    grid
}

fn member_card(
    member: &ClanMember,
    leader: &str,
    cx: &mut Context<PlayerCard>,
) -> impl IntoElement {
    let colors = tokens(cx).clone();
    let is_leader = !leader.is_empty() && same_name(&member.login, leader);
    let (player_id, login) = (member.player_id, member.login.clone());
    div()
        .id(("clan-member", member.player_id as u64))
        .role(Role::Button)
        .aria_label(t_args(
            "playerCard.clan.openProfile",
            &[("login", &member.login)],
        ))
        .flex()
        .flex_col()
        .flex_1()
        .min_w_0()
        .gap(colors.space(1))
        .p(colors.space(3))
        .rounded(colors.radius("md"))
        .border_1()
        .border_color(colors.border)
        .bg(colors.surface)
        .text_size(px(11.))
        .text_color(colors.muted)
        .cursor_pointer()
        .hover(|style| {
            style
                .bg(colors.surface_hover)
                .border_color(colors.border_strong)
        })
        .on_click(cx.listener(move |card, _, _, cx| {
            open_profile(card, Some(player_id), login.clone(), cx);
        }))
        .child(
            div()
                .flex()
                .items_center()
                .gap(colors.space(2))
                .min_w_0()
                .when(!member.avatar_url.is_empty(), |this| {
                    this.child(
                        crate::avatar::avatar(member.avatar_url.clone(), 40., 20.)
                            .flex_none()
                            .with_fallback(|| div().into_any_element()),
                    )
                })
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_size(px(12.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(colors.text)
                        .child(member.login.clone()),
                )
                .when(is_leader, |this| {
                    this.child(
                        div()
                            .id(("clan-member-leader", member.player_id as u64))
                            .role(Role::Image)
                            .aria_label(t("playerCard.clan.leader"))
                            .tooltip(parts::tip(t("playerCard.clan.leader")))
                            .child(crown_icon(cx)),
                    )
                }),
        )
        .child(t_args(
            "playerCard.clan.joined",
            &[("date", &display_date(&member.joined_at))],
        ))
        .child(t_args(
            "playerCard.clan.registered",
            &[("date", &display_date(&member.account_created_at))],
        ))
}

#[cfg(test)]
mod tests {
    use super::*;
    // `gpui_kit::*` brings GPUI's own `test` attribute; the standard one is meant.
    use std::prelude::rust_2021::test;

    fn member(login: &str, joined_at: &str) -> ClanMember {
        ClanMember {
            membership_id: String::new(),
            player_id: 1,
            login: login.into(),
            joined_at: joined_at.into(),
            account_created_at: String::new(),
            avatar_url: String::new(),
        }
    }

    #[test]
    fn clan_newest_member_skips_members_without_a_join_date() {
        let members = [
            member("Old", "2020-01-01T00:00:00Z"),
            member("Unknown", ""),
            member("New", "2024-05-01T00:00:00Z"),
        ];
        assert_eq!(newest_of(&members).map(|m| m.login.as_str()), Some("New"));
        assert!(newest_of(&members[1..2]).is_none());
    }

    #[test]
    fn clan_website_must_be_plain_https() {
        assert!(https_url("https://example.org/clan").is_some());
        assert!(https_url("http://example.org").is_none());
        assert!(https_url("https://user:pw@example.org").is_none());
        assert!(https_url("https://example.org:8443").is_none());
        assert!(https_url("").is_none());
    }
}
