//! FAF's tournament catalogue and site pages in the native client.

mod chrome;
mod event_frame;
mod event_list;
mod manage;
mod presentation;
// The tournament sections share these components and display settings.
pub(crate) mod shared;
mod signup;
mod site;

use std::rc::Rc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use faf_domain::state::tourney::{
    HostingStatus, PendingSummary, SiteRead, SiteWrite, TourneyAccount, TourneyLoadStatus,
    TourneyRead, TourneyStatus, TourneyWrite,
};
use faf_domain::state::{AuthStatus, JoinState, ReplayStatus, RequestFailureKind, Tab};
use faf_domain::AppCommand;
use gpui_kit::component::button::ButtonVariants;
use gpui_kit::component::{Disableable, IconName, WindowExt};
use gpui_kit::prelude::*;
use gpui_kit::*;

use crate::core::{Core, Slice, StateChanged};
use crate::i18n::{t, t_args};
use crate::theme::{icon, tokens, Tokens};

use self::event_frame::{EventFrame, FrameDetail, FrameLayout, Section};
use self::event_list::EventList;
use self::shared::display::{HotkeyAction, TourneyDisplay};
use self::site::{SitePage, SiteView};

const PENDING_INTERVAL: Duration = Duration::from_secs(30);
// The web client's five seconds for a captains' draft on screen
// (`useTourneyDraftRefresh.ts`), less the jitter of the five-second ticker
// that drives it. A refresh still running holds the next one back.
const SIDE_BY_SIDE_WIDTH: Pixels = px(900.);

pub struct TournamentsView {
    core: Entity<Core>,
    page: SitePage,
    site: SiteView,
    events: EventList,
    frame: EventFrame,
    display: TourneyDisplay,
    site_loaded: bool,
    tourney_dirty: bool,
    selected: Option<String>,
    now: u32,
    last_pending: Option<Instant>,
    last_live: Option<Instant>,
    /// A live refresh (draft or veto) is still running.
    live_in_flight: bool,
    stacked: Option<bool>,
    list_visible: bool,
    page_focus: [FocusHandle; 5],
    _ticker: Task<()>,
    _subscription: Subscription,
}

struct Chrome {
    status: TourneyLoadStatus,
    action_error: Option<(String, RequestFailureKind)>,
    pending: PendingSummary,
    account: TourneyAccount,
    hosting: HostingStatus,
    asset_base: String,
    busy: bool,
}

impl TournamentsView {
    pub fn new(core: Entity<Core>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let subscription = cx.subscribe_in(
            &core,
            window,
            |this, _, event: &StateChanged, window, cx| {
                let showing = this.showing(cx);
                if event.touches(Slice::Tourney) {
                    if showing {
                        this.tourney_dirty = false;
                        this.refresh(cx);
                        cx.notify();
                    } else {
                        this.tourney_dirty = true;
                    }
                }
                if (event.touches(Slice::Maps) || event.touches(Slice::MapGenerator))
                    && this.frame.shows_map_details()
                    && showing
                {
                    cx.notify();
                }
                if event.touches(Slice::Nav) || event.touches(Slice::Auth) {
                    this.load_site_session(cx);
                    this.poll_pending(window, cx);
                    if showing {
                        if this.tourney_dirty {
                            this.tourney_dirty = false;
                            this.refresh(cx);
                        }
                        cx.notify();
                    }
                }
            },
        );
        let ticker = cx.spawn_in(window, async move |view, cx| loop {
            cx.background_executor().timer(Duration::from_secs(5)).await;
            if view
                .update_in(cx, |this, window, cx| this.tick(window, cx))
                .is_err()
            {
                break;
            }
        });
        let mut this = Self {
            site: SiteView::new(core.clone()),
            events: EventList::new(core.read(cx)),
            core,
            page: SitePage::Events,
            frame: EventFrame::new(),
            display: TourneyDisplay::load(),
            site_loaded: false,
            tourney_dirty: false,
            selected: None,
            now: unix_now(),
            last_pending: None,
            last_live: None,
            live_in_flight: false,
            stacked: None,
            list_visible: true,
            page_focus: std::array::from_fn(|_| cx.focus_handle()),
            _ticker: ticker,
            _subscription: subscription,
        };
        this.refresh(cx);
        this.load_site_session(cx);
        this.poll_pending(window, cx);
        this
    }

    fn load_site_session(&mut self, cx: &App) {
        let (signed_in, active, needs_list) = self.core.read(cx).read(|state| {
            (
                state.auth.status == AuthStatus::LoggedIn,
                state.nav.active_tab == Tab::Tournaments,
                matches!(state.tourney.status, TourneyLoadStatus::Idle),
            )
        });
        if !signed_in {
            if self.site_loaded {
                self.site_loaded = false;
                self.site = SiteView::new(self.core.clone());
                self.page = SitePage::Events;
                self.list_visible = true;
                self.last_pending = None;
                self.last_live = None;
            }
            return;
        }
        if self.site_loaded || !active {
            return;
        }
        self.site_loaded = true;
        if needs_list {
            self.dispatch(TourneyRead::Load, cx);
        }
        self.dispatch(TourneyRead::LoadHosting, cx);
        self.dispatch(TourneyRead::LoadArticles, cx);
        self.dispatch(TourneyRead::LoadProfile, cx);
    }

    fn refresh(&mut self, cx: &App) {
        let core = self.core.read(cx);
        self.selected = self.events.refresh(core);
        self.frame.sync(self.selected.as_deref());
        if let Some(id) = core.read(|state| {
            state
                .tourney
                .open_event()
                .filter(|event| event.viewer.caster && event.status == TourneyStatus::Running)
                .map(|event| event.id.clone())
        }) {
            self.display.auto_streamer(&id, cx);
        }
    }

    fn tick(&mut self, window: &Window, cx: &mut Context<Self>) {
        if self.showing(cx) {
            let now = unix_now();
            if self.now / 60 != now / 60 {
                self.now = now;
                self.events.remeasure();
                cx.notify();
            }
            self.poll_live(cx);
        }
        self.poll_pending(window, cx);
    }

    /// Keep the open event current while somebody else can change it under
    /// the reader: the captains' draft and running vetoes, as often as
    /// `sections::matches::refresh_delay` says (the web's `useTourneyLiveRefresh`).
    fn poll_live(&mut self, cx: &mut Context<Self>) {
        if self.page != SitePage::Events || self.live_in_flight {
            return;
        }
        let due = self.core.read(cx).read(|state| {
            let tourney = &state.tourney;
            if tourney.pending.is_some()
                || !matches!(tourney.detail_status, TourneyLoadStatus::Ready)
            {
                return None;
            }
            let event = tourney.open_event()?;
            let delay = event_frame::sections::matches::refresh_delay(event)?;
            Some((event.id.clone(), delay))
        });
        let Some((tournament_id, delay)) = due else {
            return;
        };
        // The tick runs about once a second; half a second of slack keeps a
        // 5 s delay from slipping to 6.
        let slack = Duration::from_millis(500);
        if self
            .last_live
            .is_some_and(|last| last.elapsed() < delay.saturating_sub(slack))
        {
            return;
        }
        {
            self.last_live = Some(Instant::now());
            self.live_in_flight = true;
            let refreshed = self
                .core
                .read(cx)
                .dispatch_and_wait(TourneyRead::RefreshDetail { tournament_id });
            cx.spawn(async move |this, cx| {
                let _ = refreshed.await;
                let _ = this.update(cx, |this, _| this.live_in_flight = false);
            })
            .detach();
        }
    }

    fn showing(&self, cx: &App) -> bool {
        self.core.read(cx).read(|state| {
            state.nav.active_tab == Tab::Tournaments && state.auth.status == AuthStatus::LoggedIn
        })
    }

    fn poll_pending(&mut self, window: &Window, cx: &App) {
        if !window.is_window_active()
            || self
                .last_pending
                .is_some_and(|last| last.elapsed() < PENDING_INTERVAL)
        {
            return;
        }
        let in_game = self.core.read(cx).read(|state| {
            matches!(
                state.lobby.join,
                JoinState::InGame | JoinState::Launched { .. }
            ) || matches!(state.replays.status, ReplayStatus::Playing { .. })
        });
        if in_game || !self.showing(cx) {
            return;
        }
        self.last_pending = Some(Instant::now());
        self.dispatch(
            TourneyRead::LoadSite {
                read: SiteRead::Pending,
            },
            cx,
        );
    }

    fn load(&self, cx: &App) {
        self.dispatch(TourneyRead::Load, cx);
        self.dispatch(TourneyRead::LoadHosting, cx);
    }

    fn dispatch(&self, command: impl Into<AppCommand>, cx: &App) {
        self.core.read(cx).dispatch(command);
    }

    fn write_site(&self, write: SiteWrite, cx: &App) {
        self.dispatch(TourneyWrite::SiteWrite { write }, cx);
    }

    fn open_page(&mut self, page: SitePage, cx: &mut Context<Self>) {
        if page == SitePage::Events {
            self.list_visible = true;
            self.now = unix_now();
        }
        for command in page.reads() {
            self.dispatch(command, cx);
        }
        self.page = page;
        cx.notify();
    }

    fn select_event(
        &mut self,
        tournament_id: String,
        jump: Option<Section>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.page = SitePage::Events;
        self.list_visible = false;
        self.frame.select(&tournament_id, jump);
        self.dispatch(TourneyRead::Select { tournament_id }, cx);
        cx.notify();
    }

    fn event_list_row(
        &mut self,
        index: usize,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.events
            .row(index, self.selected.as_deref(), self.now, cx)
    }

    fn launch_signup(&self, tournament_id: &str, window: &mut Window, cx: &mut Context<Self>) {
        signup::open(&self.core, tournament_id, window, cx);
    }

    fn site_chrome(
        &mut self,
        chrome: &Chrome,
        detail: &FrameDetail,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let colors = tokens(cx).clone();
        let account = &chrome.account;
        let console = if account.site_admin {
            Some("tournaments.site.siteAdmin")
        } else if account.director {
            Some("tournaments.site.director")
        } else if account.editor {
            Some("tournaments.site.editor")
        } else {
            None
        };
        let mut pages = vec![
            (SitePage::Events, "tournaments.site.events"),
            (SitePage::Hall, "tournaments.site.hall"),
            (SitePage::Series(None), "tournaments.site.series"),
            (SitePage::Faq(None), "tournaments.site.faq"),
        ];
        if let Some(console) = console {
            pages.push((SitePage::Console, console));
        }
        let pages = Rc::new(pages);
        let tabs = div()
            .id("tournament-site-nav")
            .role(Role::TabList)
            .aria_label(t("tournaments.site.nav"))
            .flex()
            .flex_wrap()
            .items_center()
            .gap(colors.space(1))
            .children(pages.iter().enumerate().map(|(index, (page, name))| {
                let selected = std::mem::discriminant(&self.page) == std::mem::discriminant(page);
                let label = t(name);
                let focus_all = self.page_focus.clone();
                let focus = focus_all[index].clone().tab_stop(selected);
                let pages = pages.clone();
                let click = page.clone();
                let a11y = page.clone();
                let weak = cx.weak_entity();
                chrome::section_tab(*name, selected, &colors)
                    .role(Role::Tab)
                    .aria_selected(selected)
                    .aria_label(label.clone())
                    // The web names the console's purpose on hover (`SiteChrome.tsx`).
                    .when(matches!(page, SitePage::Console), |tab| {
                        tab.tooltip(|window, cx| {
                            gpui_kit::component::tooltip::Tooltip::new(t(
                                "tournaments.site.consoleTitle",
                            ))
                            .build(window, cx)
                        })
                    })
                    .track_focus(&focus)
                    .on_click(cx.listener(move |this, _, _, cx| this.open_page(click.clone(), cx)))
                    .on_a11y_action(AccessibleAction::Click, move |_, _, cx| {
                        let _ = weak.update(cx, |this, cx| this.open_page(a11y.clone(), cx));
                    })
                    .on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                        let Some(next) = crate::tab_keys::tab_key_target(event, index, pages.len())
                        else {
                            return;
                        };
                        focus_all[next].focus(window, cx);
                        this.open_page(pages[next].0.clone(), cx);
                        cx.stop_propagation();
                    }))
                    .child(label)
            }));

        let url = shared::https_url(&chrome.asset_base);
        let title = t("tournaments.viewOnline");
        let website = crate::controls::button("tourney-website")
            .ghost()
            .size(px(30.))
            .icon(icon("external").size(px(15.)))
            .accessibility_label(title.clone())
            .tooltip(title)
            .disabled(url.is_none())
            .on_click(move |_, _, cx| {
                if let Some(url) = &url {
                    cx.open_url(url);
                }
            });
        let stand_down = account.admin_stand_down;
        let hosting_note = (window.viewport_size().width > px(1100.)
            && chrome.hosting.logged_in
            && !chrome.hosting.allowed)
            .then(|| {
                div().text_color(colors.muted).text_size(px(12.)).child(t(
                    if chrome.hosting.pending {
                        "tournaments.form.hostPending"
                    } else {
                        "tournaments.form.hostNotAllowed"
                    },
                ))
            });
        let access = self.site.render_access(window, cx);
        div()
            .flex()
            .flex_wrap()
            .items_end()
            .justify_between()
            .gap_x(colors.space(3))
            .gap_y(colors.space(1))
            .border_b_1()
            .border_color(colors.border)
            .child(tabs.flex_none().max_w_full())
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .max_w_full()
                    .gap(colors.space(2))
                    .pb(px(6.))
                    .when(
                        self.page == SitePage::Events && detail.frame.is_some(),
                        |tools| tools.child(self.display_controls(detail.organiser, cx)),
                    )
                    .children(hosting_note)
                    .children(access)
                    .when(
                        self.page == SitePage::Events
                            && (chrome.hosting.allowed
                                || (account.proposals
                                    && account.oauth
                                    && chrome.hosting.logged_in)),
                        |tools| {
                            let core = self.core.clone();
                            let view = cx.weak_entity();
                            let proposal_only = !chrome.hosting.allowed;
                            let can_propose = account.proposals && account.oauth;
                            tools.child(
                                crate::controls::button("tourney-create")
                                    .h(px(32.))
                                    .icon(IconName::Plus)
                                    .primary()
                                    .label(t(if proposal_only {
                                        "tournaments.form.proposeButton"
                                    } else {
                                        "tournaments.form.createTitle"
                                    }))
                                    .disabled(chrome.busy)
                                    .on_click(move |_, window, cx| {
                                        manage::open_create(
                                            &core,
                                            view.clone(),
                                            proposal_only,
                                            can_propose,
                                            window,
                                            cx,
                                        )
                                    }),
                            )
                        },
                    )
                    .when(account.site_admin_account, |tools| {
                        tools.child(
                            crate::controls::button("tourney-stand-down")
                                .h(px(32.))
                                .disabled(chrome.busy)
                                .label(t(if stand_down {
                                    "tournaments.site.powersOff"
                                } else {
                                    "tournaments.site.powersOn"
                                }))
                                .tooltip(t(if stand_down {
                                    "tournaments.site.powersOffTitle"
                                } else {
                                    "tournaments.site.powersOnTitle"
                                }))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.write_site(SiteWrite::StandDown { on: !stand_down }, cx)
                                })),
                        )
                    })
                    .child(website),
            )
    }

    fn display_controls(&self, organiser: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = tokens(cx).clone();
        let shortcut_label = t("tournaments.display.shortcuts");
        let settings = crate::controls::button("tourney-display-shortcuts")
            .ghost()
            .size(px(30.))
            .icon(icon("keyboard").size(px(15.)))
            .accessibility_label(shortcut_label.clone())
            .tooltip(shortcut_label)
            .on_click(cx.listener(move |this, _, window, cx| {
                let weak = cx.weak_entity();
                shared::display::open_hotkeys(&this.display, window, cx, move |keys, _, cx| {
                    let _ = weak.update(cx, |this, cx| {
                        this.display.set_hotkeys(keys, cx);
                        cx.notify();
                    });
                });
            }));
        div()
            .id("tourney-display")
            .role(Role::Group)
            .aria_label(t("tournaments.display.title"))
            .flex()
            .flex_wrap()
            .items_center()
            .gap(colors.space(2))
            .child(
                div()
                    .flex()
                    .items_center()
                    .overflow_hidden()
                    .border_1()
                    .border_color(colors.border_strong)
                    .rounded(colors.radius("md"))
                    .children(
                        [
                            HotkeyAction::PlayerView,
                            HotkeyAction::Players,
                            HotkeyAction::Streamer,
                        ]
                        .into_iter()
                        .filter_map(|action| {
                            let (label, hint, tail, on) = match action {
                                HotkeyAction::Players => (
                                    "tournaments.display.showPlayers",
                                    "tournaments.display.showPlayersHint",
                                    "tournaments.display.ownScreen",
                                    self.display.show_players,
                                ),
                                HotkeyAction::Streamer => (
                                    "tournaments.display.streamer",
                                    "tournaments.display.streamerHint",
                                    "tournaments.display.ownScreen",
                                    self.display.streamer,
                                ),
                                HotkeyAction::PlayerView if organiser => (
                                    "tournaments.display.playerView",
                                    "tournaments.display.playerViewHint",
                                    "tournaments.display.playerViewTail",
                                    self.display.player_view,
                                ),
                                HotkeyAction::PlayerView => return None,
                            };
                            Some(
                                crate::controls::button(label)
                                    .ghost()
                                    .h(px(30.))
                                    .px(colors.space(3))
                                    .rounded(px(0.))
                                    .when(
                                        action != HotkeyAction::PlayerView
                                            && (organiser || action == HotkeyAction::Streamer),
                                        |button| {
                                            button.border_l_1().border_color(colors.border_strong)
                                        },
                                    )
                                    .accessibility_label(t(label))
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(7.))
                                            .text_size(px(13.))
                                            .text_color(if on {
                                                colors.color("warn-text")
                                            } else {
                                                colors.muted
                                            })
                                            .child(
                                                div()
                                                    .size(px(7.))
                                                    .rounded_full()
                                                    .border_1()
                                                    .border_color(if on {
                                                        colors.color("warn-text")
                                                    } else {
                                                        colors.muted
                                                    })
                                                    .when(on, |dot| {
                                                        dot.bg(colors.color("warn-text"))
                                                    }),
                                            )
                                            .child(t(label)),
                                    )
                                    .tooltip(
                                        [
                                            t(hint),
                                            self.display
                                                .hotkeys
                                                .binding(action)
                                                .map(|key| {
                                                    t_args(
                                                        "tournaments.display.shortcut",
                                                        &[("key", &key.to_uppercase().to_string())],
                                                    )
                                                })
                                                .unwrap_or_default(),
                                            t(tail),
                                        ]
                                        .into_iter()
                                        .filter(|part| !part.is_empty())
                                        .collect::<Vec<_>>()
                                        .join(" "),
                                    )
                                    .toggled(on)
                                    .when(on, |button| button.bg(colors.warn.opacity(0.1)))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.display.toggle(action, cx);
                                        cx.notify();
                                    })),
                            )
                        }),
                    ),
            )
            .child(settings)
    }

    fn body(
        &mut self,
        detail: FrameDetail,
        chrome: &Chrome,
        layout: FrameLayout,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let stacked = layout.stacked_catalogue;
        let colors = tokens(cx).clone();
        let first = matches!(
            chrome.status,
            TourneyLoadStatus::Idle | TourneyLoadStatus::Loading
        );
        if !self.events.has_events() && !first && self.selected.is_none() {
            return div().when(matches!(chrome.status, TourneyLoadStatus::Ready), |node| {
                node.child(state_line(t("tournaments.none"), &colors))
            });
        }
        let show_list = !stacked || self.list_visible || self.selected.is_none();
        let list = show_list.then(|| {
            div()
                .flex()
                .flex_col()
                .min_h_0()
                .min_w_0()
                .when(stacked, |node| node.flex_1())
                .when(!stacked, |node| node.w(layout.catalogue_width).flex_none())
                .when(self.events.has_events(), |node| {
                    node.child(self.events.render(cx))
                })
                .when(!self.events.has_events() && first, |node| {
                    node.child(state_line(t("tournaments.loading"), &colors))
                })
        });
        div()
            .flex()
            .flex_1()
            .min_h_0()
            .gap(colors.space(4))
            .children(list)
            .when(!stacked || !show_list, |body| {
                body.child(self.frame.render(
                    detail,
                    &chrome.asset_base,
                    layout,
                    &self.core,
                    &self.display,
                    cx,
                ))
            })
    }
}

impl Render for TournamentsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = tokens(cx).clone();
        let stacked = window.viewport_size().width <= SIDE_BY_SIDE_WIDTH;
        if self.stacked != Some(stacked) {
            self.stacked = Some(stacked);
            self.events.remeasure();
        }
        let chrome = self.core.read(cx).read(|state| {
            let tourney = &state.tourney;
            Chrome {
                status: tourney.status.clone(),
                action_error: tourney
                    .action_error
                    .as_ref()
                    .map(|error| (error.reason.clone(), error.kind)),
                pending: tourney.site.pending.clone(),
                account: tourney.site.account.clone(),
                hosting: tourney.hosting.clone(),
                asset_base: tourney.asset_base.clone(),
                busy: tourney.pending.is_some(),
            }
        });
        let detail = self
            .core
            .read(cx)
            .read(|state| FrameDetail::read(&state.tourney, self.now, &self.display));
        let organiser = detail.organiser;
        let has_detail = detail.frame.is_some();
        let on_events = self.page == SitePage::Events;
        let header = self.site_chrome(&chrome, &detail, window, cx);
        let message_buttons = self.status_banners(&chrome, cx);
        let pending = self.pending_banners(&chrome.pending, cx);
        let body = if on_events {
            self.site.leave(window, cx);
            let rail_width = crate::shell::rail_width(window, cx);
            let workspace = window.viewport_size().width - px(rail_width + 56.);
            let catalogue_width = (workspace * 0.3).clamp(px(320.), px(400.));
            let detail_width = workspace
                - if stacked {
                    px(0.)
                } else {
                    catalogue_width + colors.space(4)
                };
            let layout = FrameLayout {
                stacked_catalogue: stacked,
                catalogue_width,
                narrow_detail: detail_width - px(34.) < px(860.),
                narrow_rules: detail_width - px(34.) <= px(520.),
                narrow_hero: window.viewport_size().width <= px(1100.),
            };
            self.body(detail, &chrome, layout, cx).into_any_element()
        } else {
            let page = self.page.clone();
            let weak_page = cx.weak_entity();
            let weak_event = weak_page.clone();
            self.site.render(
                &page,
                Rc::new(move |page, _, cx| {
                    let _ = weak_page.update(cx, |this, cx| this.open_page(page, cx));
                }),
                Rc::new(move |id, window, cx| {
                    let _ =
                        weak_event.update(cx, |this, cx| this.select_event(id, None, window, cx));
                }),
                window,
                cx,
            )
        };
        div()
            .id("tournaments")
            .size_full()
            .min_h_0()
            .min_w_0()
            .overflow_hidden()
            .flex()
            .flex_col()
            .gap(colors.space(4))
            .px(crate::theme::page_padding(cx))
            .pt(crate::theme::page_padding(cx))
            .pb(px(18.))
            .when(on_events, |node| {
                node.on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                    let Some(action) = this.display.hotkey_action(&event.keystroke) else {
                        return;
                    };
                    if !has_detail
                        || (action == HotkeyAction::PlayerView && !organiser)
                        || event.is_held
                        || window.has_active_dialog(cx)
                        || window.focused_input(cx).is_some()
                    {
                        return;
                    }
                    this.display.toggle(action, cx);
                    cx.stop_propagation();
                    cx.notify();
                }))
            })
            .child(header)
            .children(pending)
            .children(message_buttons)
            .child(body)
    }
}

fn state_line(label: String, colors: &Tokens) -> Stateful<Div> {
    div()
        .id("tourney-state")
        .role(Role::Status)
        .aria_label(label.clone())
        .p(colors.space(4))
        .rounded(colors.radius("md"))
        .bg(colors.surface)
        .text_color(colors.muted)
        .child(label)
}

fn banner(text: String, color: Hsla, colors: &Tokens) -> Stateful<Div> {
    div()
        .id(SharedString::from(text.clone()))
        .role(Role::Status)
        .aria_label(text.clone())
        .flex()
        .flex_wrap()
        .items_center()
        .gap(colors.space(2))
        .px(colors.space(3))
        .py(colors.space(1))
        .border_1()
        .border_color(color.opacity(0.4))
        .rounded(colors.radius("md"))
        .bg(colors.surface)
        .child(div().min_w_0().flex_1().text_color(color).child(text))
}

fn unix_now() -> u32 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|duration| u32::try_from(duration.as_secs()).ok())
        .unwrap_or_default()
}
