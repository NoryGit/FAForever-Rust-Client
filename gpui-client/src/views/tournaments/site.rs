//! Site pages beside the event list. The selected site page belongs to the frame;
//! this module owns the fields and scroll positions used within those pages.

use std::rc::Rc;
use std::sync::Arc;

use faf_domain::state::tourney::{
    SiteRead, SiteWrite, TourneyLoadStatus, TourneyRead, TourneyStatus, TourneyWrite,
};
use faf_domain::state::{FilterMemory, SettingsCommand};
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::input::{Input, InputEvent, InputState, TextareaState};
use gpui_kit::component::text::TextView;
use gpui_kit::component::WindowExt;
use gpui_kit::prelude::*;
use gpui_kit::*;

use super::presentation::{date, iso_day, kind as competition_label, status};
use super::shared::{asset_url, https_url};
use crate::core::{Core, Slice, StateChanged};
use crate::i18n::{t, t_args};
use crate::theme::{tokens, Tokens};

mod access;
mod console;
pub(super) use console::{take_dialog, ProposalTake};
mod moderation;
mod public_pages;
mod series;

use access::access_button;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) enum SitePage {
    #[default]
    Events,
    Hall,
    Series(Option<String>),
    Faq(Option<String>),
    Console,
}

impl SitePage {
    pub(super) fn reads(&self) -> Vec<TourneyRead> {
        match self {
            Self::Events => vec![],
            Self::Hall => vec![TourneyRead::LoadSite {
                read: SiteRead::HallOfFame,
            }],
            Self::Faq(_) => vec![TourneyRead::LoadArticles],
            Self::Console => vec![TourneyRead::LoadSite {
                read: SiteRead::Console,
            }],
            Self::Series(id) => vec![
                TourneyRead::LoadSeries,
                match id {
                    Some(id) => TourneyRead::OpenSeries {
                        series_id: id.clone(),
                    },
                    None => TourneyRead::CloseSeries,
                },
            ],
        }
    }
}

pub(super) type PageAction = Rc<dyn Fn(SitePage, &mut Window, &mut App)>;
pub(super) type EventAction = Rc<dyn Fn(String, &mut Window, &mut App)>;

pub(super) struct SiteView {
    core: Entity<Core>,
    body: Option<Entity<SitePages>>,
}

impl SiteView {
    pub(super) fn new(core: Entity<Core>) -> Self {
        Self { core, body: None }
    }

    pub(super) fn render(
        &mut self,
        page: &SitePage,
        open_page: PageAction,
        open_event: EventAction,
        window: &mut Window,
        cx: &mut App,
    ) -> AnyElement {
        let body = self
            .body
            .get_or_insert_with(|| cx.new(|cx| SitePages::new(self.core.clone(), window, cx)));
        body.update(cx, |this, cx| {
            this.follow_page(page, window, cx);
            this.open_page = Some(open_page);
            this.open_event = Some(open_event);
        });
        body.clone().into_any_element()
    }

    pub(super) fn leave(&mut self, window: &mut Window, cx: &mut App) {
        if let Some(body) = &self.body {
            body.update(cx, |this, cx| {
                this.follow_page(&SitePage::Events, window, cx)
            });
        }
    }

    pub(super) fn render_access(&self, _window: &mut Window, cx: &App) -> Option<AnyElement> {
        access_button(&self.core, cx).map(IntoElement::into_any_element)
    }
}

struct SitePages {
    core: Entity<Core>,
    page: SitePage,
    open_page: Option<PageAction>,
    open_event: Option<EventAction>,
    scroll: ScrollHandle,
    hall_scroll: UniformListScrollHandle,
    hall_search: Entity<InputState>,
    series_official: bool,
    series_name: Entity<InputState>,
    series_fields: Option<series::SeriesFields>,
    console_tab: Option<console::ConsoleTab>,
    _subscriptions: [Subscription; 3],
}

impl SitePages {
    fn follow_page(&mut self, page: &SitePage, window: &mut Window, cx: &mut Context<Self>) {
        if self.page == *page {
            return;
        }
        if self
            .core
            .read(cx)
            .read(|state| state.settings.general.filter_memory == FilterMemory::Never)
        {
            match self.page {
                SitePage::Hall => self.hall_search.update(cx, |field, cx| {
                    field.set_value("", window, cx);
                }),
                SitePage::Series(None) => self.series_official = false,
                _ => {}
            }
        }
        self.page = page.clone();
        self.console_tab = None;
        self.series_fields = None;
        self.scroll.set_offset(Point::default());
        self.hall_scroll = UniformListScrollHandle::new();
        cx.notify();
    }

    fn new(core: Entity<Core>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let (search, official) = core.read(cx).read(|state| {
            let saved = &state.settings.browsing.remembered_filters;
            if state.settings.general.filter_memory != FilterMemory::Restart {
                return (String::new(), false);
            }
            (
                saved
                    .get("tournaments.hall")
                    .and_then(|raw| serde_json::from_str(raw).ok())
                    .unwrap_or_default(),
                saved
                    .get("tournaments.series.official")
                    .and_then(|raw| serde_json::from_str(raw).ok())
                    .unwrap_or_default(),
            )
        });
        let hall_search = line(
            &search,
            Some(t("tournaments.hall.searchPlaceholder")),
            window,
            cx,
        );
        let filters = cx.subscribe_in(&hall_search, window, |this, field, event, _, cx| {
            if matches!(event, InputEvent::Change) {
                let value = field.read(cx).value().to_string();
                this.remember("tournaments.hall", serde_json::json!(value), cx);
                this.hall_scroll = UniformListScrollHandle::new();
                cx.notify();
            }
        });
        let state = cx.subscribe_in(&core, window, |_, _, event: &StateChanged, _, cx| {
            if event.touches(Slice::Tourney) {
                cx.notify();
            }
        });
        let series_name = line(
            "",
            Some(t("tournaments.seriesPage.namePlaceholder")),
            window,
            cx,
        );
        let series_name_changed = cx.subscribe_in(&series_name, window, |_, _, event, _, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        });
        Self {
            core,
            page: SitePage::Events,
            open_page: None,
            open_event: None,
            scroll: ScrollHandle::new(),
            hall_scroll: UniformListScrollHandle::new(),
            hall_search,
            series_name,
            series_official: official,
            series_fields: None,
            console_tab: None,
            _subscriptions: [filters, series_name_changed, state],
        }
    }

    fn remember(&self, key: &str, value: serde_json::Value, cx: &App) {
        let core = self.core.read(cx);
        if core.read(|state| state.settings.general.filter_memory == FilterMemory::Restart) {
            core.dispatch(SettingsCommand::remember_filter(key, value.to_string()));
        }
    }

    fn write(&self, write: SiteWrite, cx: &App) {
        site_write(&self.core, write, cx);
    }

    fn retry(&self, cx: &App) {
        for read in self.page.reads() {
            self.core.read(cx).dispatch(read);
        }
    }

    fn load_message(&self, status: &TourneyLoadStatus, cx: &mut Context<Self>) -> AnyElement {
        let colors = tokens(cx).clone();
        let TourneyLoadStatus::Failed { reason, .. } = status else {
            return muted(t("tournaments.loading"), &colors).into_any_element();
        };
        actions(&colors)
            .id("tournament-site-load-error")
            .role(Role::Alert)
            .p(colors.space(3))
            .rounded(colors.radius("md"))
            .border_1()
            .border_color(colors.error.opacity(0.35))
            .bg(colors.error.opacity(0.09))
            .child(
                crate::theme::icon("alert")
                    .size(px(16.))
                    .text_color(colors.color("error-text")),
            )
            .child(div().flex_1().min_w_0().child(reason.clone()))
            .child(
                button("tournament-site-retry", t("common.retry"))
                    .on_click(cx.listener(|this, _, _, cx| this.retry(cx))),
            )
            .into_any_element()
    }
}

impl Render for SitePages {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = tokens(cx).clone();
        let content = match self.page.clone() {
            SitePage::Events => div().into_any_element(),
            SitePage::Hall => self.hall(cx),
            SitePage::Series(id) => self.series(id.as_deref(), window, cx),
            SitePage::Faq(id) => self.faq(id.as_deref(), cx),
            SitePage::Console => self.console(window, cx),
        };
        div()
            .id("tournament-site-pages")
            .flex_1()
            .min_w_0()
            .min_h_0()
            .w_full()
            .text_size(colors.font_size)
            .text_color(colors.text)
            .when(self.page != SitePage::Hall, |page| {
                page.overflow_y_scroll().track_scroll(&self.scroll)
            })
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .when(self.page == SitePage::Hall, |page| page.h_full().min_h_0())
                    .max_w(px(if self.page == SitePage::Console {
                        1280.
                    } else {
                        1100.
                    }))
                    .child(content),
            )
    }
}

fn site_write(core: &Entity<Core>, write: SiteWrite, cx: &App) {
    core.read(cx).dispatch(TourneyWrite::SiteWrite { write });
}

fn busy(core: &Entity<Core>, cx: &App) -> bool {
    core.read(cx).read(|state| state.tourney.pending.is_some())
}

fn button(id: impl Into<ElementId>, label: String) -> Button {
    crate::controls::button(id).h(px(32.)).label(label)
}

fn scoped_id(scope: &str, id: &str) -> SharedString {
    SharedString::from(format!("{scope}-{id}"))
}

fn line(
    value: &str,
    placeholder: Option<String>,
    window: &mut Window,
    cx: &mut App,
) -> Entity<InputState> {
    cx.new(|cx| {
        let input = InputState::new(window, cx).default_value(value.to_owned());
        match placeholder {
            Some(value) => input.placeholder(value),
            None => input,
        }
    })
}

fn area(value: &str, rows: usize, window: &mut Window, cx: &mut App) -> Entity<TextareaState> {
    cx.new(|cx| {
        TextareaState::new(window, cx)
            .rows(rows)
            .default_value(value.to_owned())
    })
}

fn panel(colors: &Tokens) -> Div {
    column(colors)
        .p(colors.space(3))
        .bg(colors.surface)
        .border_1()
        .border_color(colors.border)
        .rounded(colors.radius("md"))
}

fn column(colors: &Tokens) -> Div {
    div().flex().flex_col().min_w_0().gap(colors.space(3))
}

fn actions(colors: &Tokens) -> Div {
    div().flex().items_center().flex_wrap().gap(colors.space(2))
}

fn title(value: impl Into<SharedString>) -> Div {
    div()
        .text_size(px(20.))
        .font_weight(FontWeight::SEMIBOLD)
        .child(value.into())
}

fn heading(value: impl Into<SharedString>) -> Div {
    div()
        .text_size(px(15.))
        .font_weight(FontWeight::SEMIBOLD)
        .child(value.into())
}

fn muted(value: impl Into<SharedString>, colors: &Tokens) -> Div {
    div().text_color(colors.muted).child(value.into())
}

fn field(label: String, control: impl IntoElement, colors: &Tokens) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(colors.space(1))
        .child(muted(label, colors))
        .child(control)
}

fn row(colors: &Tokens) -> Div {
    actions(colors)
        .py(colors.space(2))
        .border_b_1()
        .border_color(colors.border)
}

fn badge(value: impl Into<SharedString>, colors: &Tokens) -> Div {
    div()
        .flex_none()
        .px(colors.space(2))
        .py(colors.space(1))
        .bg(colors.surface_raised)
        .rounded(colors.radius("pill"))
        .text_size(px(12.))
        .text_color(colors.muted)
        .child(value.into())
}

pub(super) fn rich_document(id: impl Into<ElementId>, body: &str, base: &str) -> AnyElement {
    if body.trim().is_empty() {
        return div().into_any_element();
    }
    let base = base.to_owned();
    TextView::markdown(id, body.to_owned())
        .selectable(true)
        .on_link_click(|href, _, _, cx| {
            if let Some(url) = https_url(href.as_ref()) {
                cx.open_url(&url);
            }
        })
        .image_source(move |uri| {
            https_url(uri.as_ref())
                .or_else(|| asset_url(&base, uri.as_ref()))
                .map(ImageSource::from)
                .unwrap_or_else(|| {
                    ImageSource::from(Arc::new(Image::from_bytes(ImageFormat::Png, Vec::new())))
                })
        })
        .into_any_element()
}
