//! The friends or foes in a lobby, as the hover card a tile's or row's
//! friend tag opens. Ported from `GameSocialPopover.tsx` and its
//! `.game-friends-*` rules in `custom-games.css`.

use super::PlayView;
use crate::i18n::t;
use crate::theme::tokens;
use crate::views::leaderboard::player_card;
use faf_domain::state::lobby::rating_for_game;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::WindowExt;
use gpui_kit::prelude::*;
use gpui_kit::*;

pub(super) struct SocialCard {
    play: WeakEntity<PlayView>,
    game_id: i32,
    foes: bool,
    /// The players and the team each is in, in the tag's order.
    people: Vec<(String, String)>,
}

impl SocialCard {
    pub(super) fn new(
        play: WeakEntity<PlayView>,
        game_id: i32,
        foes: bool,
        people: Vec<(String, String)>,
    ) -> Self {
        Self {
            play,
            game_id,
            foes,
            people,
        }
    }
}

impl Render for SocialCard {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if window.has_active_dialog(cx) {
            return div();
        }
        let Some(play) = self.play.upgrade() else {
            return div();
        };
        let play = play.read(cx);
        let Some(game) = play.game(self.game_id) else {
            return div();
        };
        let colors = tokens(cx);
        let rows: Vec<_> = play.core.read(cx).read(|state| {
            self.people
                .iter()
                .map(|(name, team)| {
                    let profile = state
                        .social
                        .players
                        .iter()
                        .find(|p| p.login.eq_ignore_ascii_case(name));
                    (
                        name.clone(),
                        team.clone(),
                        profile.map(|p| p.id),
                        profile.map(|p| p.country.clone()).unwrap_or_default(),
                        profile.and_then(|p| rating_for_game(p, game)),
                    )
                })
                .collect()
        });
        div().child(
            div()
                .id("game-social-card")
                .role(Role::Tooltip)
                .w(px(300.))
                .max_h(px(360.))
                .overflow_y_scroll()
                .py(px(8.))
                .px(px(10.))
                .rounded(colors.radius("md"))
                .border_1()
                .border_color(colors.border_strong)
                .bg(colors.surface_raised)
                .shadow(colors.popover_shadow())
                .text_color(colors.text)
                .text_size(px(11.))
                .child(
                    div()
                        .pt(px(2.))
                        .px(px(4.))
                        .pb(px(6.))
                        .mb(px(4.))
                        .border_b_1()
                        .border_color(colors.border)
                        .text_color(colors.subtle)
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(
                            t(if self.foes {
                                "chat.category.foes"
                            } else {
                                "chat.category.friends"
                            })
                            .to_uppercase(),
                        ),
                )
                .child(div().flex().flex_col().gap(px(2.)).children(
                    rows.into_iter().enumerate().map(
                        |(index, (name, team, id, country, rating))| {
                            let core = play.core.clone();
                            let hint = crate::i18n::t_args(
                                "lobby.browser.openProfile",
                                &[("name", &name)],
                            );
                            let name_color = play.name_color(&name, cx);
                            // A host in no team has no team to name (`friendTeamName`).
                            let hosted_by = t("lobby.browser.hostedBy");
                            let team = (team != hosted_by).then_some(team);
                            let open_name = name.clone();
                            div()
                                .id(("game-friend", index))
                                .role(Role::Button)
                                .aria_label(hint.clone())
                                .flex()
                                .items_center()
                                .gap(px(8.))
                                .py(px(4.))
                                .px(px(6.))
                                .rounded(colors.radius("sm"))
                                .cursor_pointer()
                                .hover(|style| style.bg(colors.surface_hover))
                                .tooltip(move |window, cx| {
                                    Tooltip::new(hint.clone()).build(window, cx)
                                })
                                .on_click(move |_, window, cx| {
                                    player_card::open(
                                        &core,
                                        id,
                                        open_name.clone(),
                                        None,
                                        window,
                                        cx,
                                    )
                                })
                                .child(match crate::flags::flag(&country) {
                                    Some(flag) if !country.trim().is_empty() => {
                                        crate::flags::labelled(
                                            ("game-friend-flag", index),
                                            &country,
                                            flag,
                                            true,
                                        )
                                        .size(px(16.))
                                        .rounded(px(1.))
                                        .into_any_element()
                                    }
                                    _ => div()
                                        .size(px(16.))
                                        .flex_none()
                                        .rounded(px(1.))
                                        .bg(colors.surface)
                                        .border_1()
                                        .border_color(colors.border)
                                        .into_any_element(),
                                })
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .truncate()
                                        .text_size(px(12.))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(name_color)
                                        .child(name),
                                )
                                .when_some(team, |row, team| {
                                    row.child(
                                        div()
                                            .flex_none()
                                            .px(px(5.))
                                            .py(px(1.))
                                            .rounded(px(3.))
                                            .bg(colors.surface)
                                            .border_1()
                                            .border_color(colors.border)
                                            .font_weight(FontWeight(550.))
                                            .text_color(colors.subtle)
                                            .whitespace_nowrap()
                                            .child(team),
                                    )
                                })
                                .child(
                                    div()
                                        .flex_none()
                                        .min_w(px(32.))
                                        .flex()
                                        .justify_end()
                                        .font_weight(FontWeight(550.))
                                        .text_color(colors.muted)
                                        .child(
                                            rating
                                                .map(|rating| rating.to_string())
                                                .unwrap_or_else(|| t("common.notAvailable")),
                                        ),
                                )
                        },
                    ),
                )),
        )
    }
}
