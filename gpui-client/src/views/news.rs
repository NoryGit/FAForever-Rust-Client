//! The News tab. The web client embeds the FAF news hub page
//! (`ui/src/features/news/NewsView.tsx`); the native client does not embed web
//! pages, since a child WebView2 costs about 260 MiB while shown. Instead this
//! tab reads the news hub's own data (`news/feed.rs`) and draws its stories
//! natively: the featured story large, the others as cards, and the boxes
//! the page shows under them. Each story opens where it leads in the system
//! browser, and the strip above keeps "Open in browser" for the whole page.
//!
//! [`ExternalPage`] is shared with the Units tab, which still stands in for
//! its page. Keep the constructor's signature: `views::build` calls it.

mod feed;

use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::{Disableable, Sizable};
use gpui_kit::prelude::*;
use gpui_kit::*;

use self::feed::{Feed, Invitation, Post, NEWS_HUB_URL};
use crate::core::Core;
use crate::i18n::t;
use crate::theme::{icon, tokens, Tokens};

/// The widest the stories are laid out; wider windows centre them.
const MEASURE: f32 = 1120.;
/// The narrowest a story card gets before the grid drops a column.
const CARD_MIN: f32 = 250.;
/// From this content width the featured story puts its picture beside the
/// text rather than above it.
const FEATURE_SIDE_BY_SIDE: f32 = 640.;

enum State {
    /// Not asked for yet: the first time the tab is drawn, it loads.
    Idle,
    /// Loading, still showing what was there before a reload.
    Loading {
        previous: Option<Feed>,
    },
    Ready(Feed),
    Failed,
}

pub struct NewsView {
    _core: Entity<Core>,
    state: State,
    _load: Option<Task<()>>,
}

impl NewsView {
    pub fn new(core: Entity<Core>, _window: &mut Window, _cx: &mut Context<Self>) -> Self {
        Self {
            _core: core,
            state: State::Idle,
            _load: None,
        }
    }

    fn load(&mut self, cx: &mut Context<Self>) {
        let previous = match std::mem::replace(&mut self.state, State::Idle) {
            State::Ready(feed) => Some(feed),
            State::Loading { previous } => previous,
            State::Idle | State::Failed => None,
        };
        self.state = State::Loading { previous };
        let client = cx.http_client();
        let feed = cx.background_spawn(feed::fetch(client));
        self._load = Some(cx.spawn(async move |this, cx| {
            let result = feed.await;
            this.update(cx, |view, cx| {
                view.state = match result {
                    Ok(feed) => State::Ready(feed),
                    Err(error) => {
                        tracing::warn!(%error, "news hub could not be loaded");
                        State::Failed
                    }
                };
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    /// What the tab shows below the strip: the feed, or why there is none.
    fn body(&self, inner: f32, cx: &mut Context<Self>) -> AnyElement {
        let colors = tokens(cx).clone();
        let feed = match &self.state {
            State::Ready(feed) => feed,
            State::Loading {
                previous: Some(feed),
            } => feed,
            State::Idle | State::Loading { previous: None } => {
                return quiet_line("news-loading", t("embed.loading"), &colors);
            }
            State::Failed => {
                let retry = crate::controls::button("news-retry")
                    .small()
                    .label(t("common.retry"))
                    .on_click(cx.listener(|this, _, _, cx| this.load(cx)));
                return notice("news-failed", t("news.failed"), Some(retry), &colors);
            }
        };
        let Some((featured, others)) = feed.posts.split_first() else {
            return notice("news-empty", t("news.empty"), None, &colors);
        };
        let gap = colors.space(4);
        let columns = columns(inner, f32::from(gap));
        let card_width = (inner - f32::from(gap) * (columns - 1) as f32) / columns as f32;
        div()
            .flex()
            .flex_col()
            .gap(page_gap(&colors))
            .child(featured_story(featured, inner, &colors))
            .when(!others.is_empty(), |body| {
                body.child(
                    div().grid().grid_cols(columns as u16).gap(gap).children(
                        others
                            .iter()
                            .enumerate()
                            .map(|(index, post)| story_card(index, post, card_width, &colors)),
                    ),
                )
            })
            .when(!feed.invitations.is_empty(), |body| {
                body.child(invitations(&feed.invitations, &colors))
            })
            .into_any_element()
    }
}

impl Render for NewsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if matches!(self.state, State::Idle) {
            self.load(cx);
        }
        let colors = tokens(cx).clone();
        let loading = matches!(self.state, State::Loading { .. });
        let workspace = (f32::from(window.viewport_size().width)
            - crate::shell::rail_width(window, cx))
        .max(200.);
        let padding = page_gap(&colors);
        // An estimate of the content width for the grid's columns and the
        // pictures' heights; the layout itself sizes the boxes.
        let inner = (workspace - 2. * f32::from(padding)).clamp(160., MEASURE);
        let reload = crate::controls::button("news-reload")
            .h(px(32.))
            .ghost()
            .icon(icon("refresh").size(px(14.)))
            .label(t("embed.reload"))
            .tooltip(t("embed.reloadTitle"))
            .loading(loading)
            .disabled(loading)
            .on_click(cx.listener(|this, _, _, cx| this.load(cx)));
        div()
            .id("news")
            .size_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .child(toolbar(
                NEWS_HUB_URL,
                Some(reload.into_any_element()),
                &colors,
            ))
            .child(
                div()
                    .id("news-feed")
                    .role(Role::Main)
                    .aria_label(t("news.frameTitle"))
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .child(
                        div().p(padding).child(
                            div()
                                .w_full()
                                .max_w(px(MEASURE))
                                .mx_auto()
                                .child(self.body(inner, cx)),
                        ),
                    ),
            )
    }
}

/// The page's outer padding and the gap between its sections: 24 px, as
/// `space-4` plus `space-2` (the token scale stops at 16 px).
fn page_gap(colors: &Tokens) -> Pixels {
    colors.space(4) + colors.space(2)
}

/// How many story cards fit side by side, one to four.
fn columns(inner: f32, gap: f32) -> usize {
    (((inner + gap) / (CARD_MIN + gap)).floor() as usize).clamp(1, 4)
}

/// A story that leads somewhere: a link for screen readers and the keyboard,
/// opening its address in the system browser. Without an address it stays a
/// plain block.
fn linked(
    element: Stateful<Div>,
    title: &str,
    link: Option<&str>,
    colors: &Tokens,
) -> Stateful<Div> {
    let Some(link) = link.map(str::to_owned) else {
        return element.role(Role::Article).aria_label(title.to_owned());
    };
    let on_key = link.clone();
    element
        .role(Role::Link)
        .aria_label(title.to_owned())
        .aria_description(t("embed.openExternalTitle"))
        .tab_index(0)
        .cursor_pointer()
        .hover({
            let colors = colors.clone();
            move |style| {
                style
                    .border_color(colors.border_strong)
                    .bg(colors.surface_hover)
            }
        })
        .focus_visible({
            let colors = colors.clone();
            move |style| style.border_color(colors.text)
        })
        .on_click(move |_, _, cx| cx.open_url(&link))
        .on_key_down(move |event: &KeyDownEvent, _, cx| {
            if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                cx.open_url(&on_key);
                cx.stop_propagation();
            }
        })
}

/// A story's picture filling `height`, or the surface behind it while it
/// loads or when there is none.
fn picture(url: Option<&str>, height: f32, colors: &Tokens) -> Div {
    div()
        .flex_none()
        .w_full()
        .h(px(height))
        .overflow_hidden()
        .bg(colors.surface_raised)
        .flex()
        .items_center()
        .justify_center()
        .map(|frame| match url {
            Some(url) => frame.child(
                crate::http::pictures::img(url.to_owned())
                    .size_full()
                    .object_fit(ObjectFit::Cover)
                    .with_fallback(|| div().into_any_element()),
            ),
            None => frame.child(icon("news").size(px(24.)).text_color(colors.subtle)),
        })
}

fn story_date(date: &str, colors: &Tokens) -> Option<Div> {
    (!date.is_empty()).then(|| {
        div()
            .text_size(px(12.))
            .line_height(relative(1.4))
            .text_color(colors.muted)
            .child(date.to_owned())
    })
}

/// The first story, as the news hub's large feature: picture and text side by
/// side when there is room, stacked otherwise.
fn featured_story(post: &Post, inner: f32, colors: &Tokens) -> AnyElement {
    let side_by_side = inner >= FEATURE_SIDE_BY_SIDE;
    let picture_width = if side_by_side { inner * 0.5 } else { inner };
    let text = div()
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .gap(colors.space(2))
        .p(page_gap(colors))
        .children(story_date(&post.date, colors))
        .child(
            div()
                .text_size(px(22.))
                .font_weight(FontWeight::SEMIBOLD)
                .line_height(relative(1.35))
                .text_color(colors.text)
                .child(post.title.clone()),
        )
        .when(!post.text.is_empty(), |text| {
            text.child(
                div()
                    .text_size(px(14.))
                    .line_height(relative(1.55))
                    .text_color(colors.muted)
                    .line_clamp(8)
                    .text_ellipsis()
                    .child(post.text.clone()),
            )
        });
    let card = div()
        .id("news-featured")
        .flex()
        .when(side_by_side, |card| card.flex_row())
        .when(!side_by_side, |card| card.flex_col())
        .overflow_hidden()
        .bg(colors.surface)
        .border_1()
        .border_color(colors.border)
        .rounded(colors.radius("lg"))
        .child(
            div()
                .flex_none()
                .when(side_by_side, |frame| frame.w(relative(0.5)))
                .when(!side_by_side, |frame| frame.w_full())
                .child(picture(
                    post.picture.as_deref(),
                    picture_width * 9. / 16.,
                    colors,
                )),
        )
        .child(text);
    linked(card, &post.title, post.link.as_deref(), colors).into_any_element()
}

/// One of the other stories, as a card in the grid.
fn story_card(index: usize, post: &Post, width: f32, colors: &Tokens) -> AnyElement {
    let card = div()
        .id(("news-post", index))
        .flex()
        .flex_col()
        .min_w_0()
        .overflow_hidden()
        .bg(colors.surface)
        .border_1()
        .border_color(colors.border)
        .rounded(colors.radius("lg"))
        .child(picture(post.picture.as_deref(), width * 9. / 16., colors))
        .child(
            div()
                .flex()
                .flex_col()
                .gap(colors.space(1))
                .p(colors.space(4))
                .children(story_date(&post.date, colors))
                .child(
                    div()
                        .text_size(px(15.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .line_height(relative(1.4))
                        .text_color(colors.text)
                        .line_clamp(2)
                        .text_ellipsis()
                        .child(post.title.clone()),
                )
                .when(!post.text.is_empty(), |body| {
                    body.child(
                        div()
                            .text_size(px(13.))
                            .line_height(relative(1.5))
                            .text_color(colors.muted)
                            .line_clamp(4)
                            .text_ellipsis()
                            .child(post.text.clone()),
                    )
                }),
        );
    linked(card, &post.title, post.link.as_deref(), colors).into_any_element()
}

/// The boxes under the stories, under their own heading.
fn invitations(found: &[Invitation], colors: &Tokens) -> AnyElement {
    let heading = t("news.getInvolved");
    div()
        .flex()
        .flex_col()
        .gap(colors.space(3))
        .child(
            div()
                .id("news-involved-heading")
                .role(Role::Heading)
                .aria_level(2)
                .aria_label(heading.clone())
                .text_size(px(15.))
                .font_weight(FontWeight::SEMIBOLD)
                .line_height(relative(1.4))
                .text_color(colors.text)
                .child(heading),
        )
        .child(
            div()
                .flex()
                .flex_wrap()
                .gap(colors.space(4))
                .children(found.iter().enumerate().map(|(index, invitation)| {
                    let card = div()
                        .id(("news-invitation", index))
                        .flex_1()
                        .min_w(px(CARD_MIN))
                        .flex()
                        .items_start()
                        .gap(colors.space(3))
                        .p(colors.space(4))
                        .bg(colors.surface)
                        .border_1()
                        .border_color(colors.border)
                        .rounded(colors.radius("lg"))
                        .child(
                            icon("external")
                                .size(px(16.))
                                .flex_none()
                                .mt(px(2.))
                                .text_color(colors.muted),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .gap(colors.space(1))
                                .child(
                                    div()
                                        .text_size(px(14.))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .line_height(relative(1.4))
                                        .text_color(colors.text)
                                        .child(invitation.title.clone()),
                                )
                                .when(!invitation.text.is_empty(), |copy| {
                                    copy.child(
                                        div()
                                            .text_size(px(13.))
                                            .line_height(relative(1.5))
                                            .text_color(colors.muted)
                                            .child(invitation.text.clone()),
                                    )
                                }),
                        );
                    linked(card, &invitation.title, Some(&invitation.link), colors)
                }))
                .into_any_element(),
        )
        .into_any_element()
}

/// A single quiet line in the middle of the feed, such as "Loading…".
fn quiet_line(id: &'static str, text: String, colors: &Tokens) -> AnyElement {
    div()
        .id(id)
        .role(Role::Status)
        .aria_label(text.clone())
        .py(page_gap(colors))
        .flex()
        .justify_center()
        .text_size(px(13.))
        .text_color(colors.muted)
        .child(text)
        .into_any_element()
}

/// Why there are no stories, as the web client's `StatusNotice`, with an
/// optional action.
fn notice(id: &'static str, text: String, action: Option<Button>, colors: &Tokens) -> AnyElement {
    div()
        .id(id)
        .role(Role::Status)
        .aria_label(text.clone())
        .flex()
        .flex_wrap()
        .items_center()
        .gap(colors.space(3))
        .p(colors.space(3))
        .bg(colors.surface)
        .border_1()
        .border_color(colors.border)
        .rounded(colors.radius("md"))
        .text_size(px(13.))
        .text_color(colors.muted)
        .child(icon("info").size(px(15.)).text_color(colors.muted))
        .child(div().flex_1().min_w_0().child(text))
        .children(action)
        .into_any_element()
}

/// The web embed's strip: the page's origin at the start, the way out at the
/// end (after `extra`, such as Reload), a hairline under both.
fn toolbar(url: &'static str, extra: Option<AnyElement>, colors: &Tokens) -> Div {
    div()
        .flex_none()
        .flex()
        .items_center()
        .justify_between()
        .gap(colors.space(3))
        .px(px(10.))
        .py(px(6.))
        .border_b_1()
        .border_color(colors.border)
        .child(
            div()
                .min_w_0()
                .truncate()
                .text_size(px(11.))
                .line_height(relative(1.45))
                .text_color(colors.muted)
                .child(host(url).to_string()),
        )
        .child(
            div()
                .flex_none()
                .flex()
                .items_center()
                .gap(colors.space(2))
                .children(extra)
                .child(
                    crate::controls::button("external-page-open")
                        .h(px(32.))
                        .icon(icon("external").size(px(14.)))
                        .label(t("embed.openExternal"))
                        .tooltip(t("embed.openExternalTitle"))
                        .on_click(move |_, _, cx| cx.open_url(url)),
                ),
        )
}

/// A web page the web client shows in a frame, drawn natively as the web
/// embed's frame: the strip above it naming the site with "Open in browser"
/// at its end, and in place of the page what it is and where it opens.
#[derive(IntoElement)]
pub struct ExternalPage {
    tab: &'static str,
    title_key: &'static str,
    url: &'static str,
}

impl ExternalPage {
    /// `tab` is the tab's id in the catalogues (`nav.tab.<tab>.label`) and its
    /// icon's name, `title_key` the page's own name (the web client's frame
    /// title).
    pub fn new(tab: &'static str, title_key: &'static str, url: &'static str) -> Self {
        Self {
            tab,
            title_key,
            url,
        }
    }
}

/// The host of an `https://` address, shown as the page's source.
fn host(url: &str) -> &str {
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    rest.split(['/', '#', '?']).next().unwrap_or(rest)
}

impl RenderOnce for ExternalPage {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let colors = tokens(cx).clone();
        let title = t(self.title_key);
        // Where the web client draws the page: what it is, quietly, in the
        // middle of the frame.
        let body = div()
            .flex_1()
            .min_h_0()
            .flex()
            .items_center()
            .justify_center()
            .p(colors.space(4))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(colors.space(2))
                    .max_w(px(420.))
                    .text_center()
                    .child(icon(self.tab).size(px(24.)).text_color(colors.muted))
                    .child(
                        div()
                            .id("external-page-heading")
                            .role(Role::Heading)
                            .aria_level(1)
                            .aria_label(title.clone())
                            .text_size(px(15.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(title),
                    )
                    .child(
                        div()
                            .text_size(px(13.))
                            .text_color(colors.muted)
                            .child(t(&format!("nav.tab.{}.description", self.tab))),
                    ),
            );
        div()
            .id(("external-page", self.tab.len()))
            .size_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .child(toolbar(self.url, None, &colors))
            .child(body)
    }
}

#[cfg(test)]
mod tests {
    use super::{columns, host};

    #[test]
    fn host_is_the_address_without_scheme_or_path() {
        assert_eq!(
            host("https://www.faforever.com/newshub"),
            "www.faforever.com"
        );
        assert_eq!(
            host("https://unitdb.faforever.com/#/"),
            "unitdb.faforever.com"
        );
    }

    #[test]
    fn story_cards_fill_one_to_four_columns() {
        assert_eq!(columns(200., 16.), 1);
        assert_eq!(columns(520., 16.), 2);
        assert_eq!(columns(800., 16.), 3);
        assert_eq!(columns(1120., 16.), 4);
        assert_eq!(columns(5000., 16.), 4);
    }
}
