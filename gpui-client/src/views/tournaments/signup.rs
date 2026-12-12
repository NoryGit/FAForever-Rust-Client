//! Tournament entry form, including the account-wide Discord handle.

use faf_domain::state::tourney::{Tourney, TourneyRead, TourneyState, TourneyWrite};
use gpui_kit::component::button::ButtonVariants;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{Disableable, Sizable, WindowExt};
use gpui_kit::prelude::*;
use gpui_kit::*;

use crate::core::{Core, Slice, StateChanged};
use crate::i18n::{t, t_args};
use crate::theme::tokens;

const MAX_HANDLE_LENGTH: usize = 40;
/// The shortest handle the service counts as given.
const DISCORD_MIN: usize = 2;
const MIN_RATING: f64 = 0.;
const MAX_RATING: f64 = 4000.;

fn event<'a>(tourney: &'a TourneyState, id: &str) -> Option<&'a Tourney> {
    tourney
        .open_event()
        .filter(|event| event.id == id)
        .or_else(|| tourney.events.iter().find(|event| event.id == id))
}

pub(super) fn open(core: &Entity<Core>, event_id: &str, window: &mut Window, cx: &mut App) {
    if window.has_active_dialog(cx) {
        return;
    }
    let Some((name, handle)) = core.read(cx).read(|state| {
        let tourney = &state.tourney;
        let event = event(tourney, event_id)?;
        (tourney.pending.is_none() && event.may_sign_up())
            .then(|| (event.name.clone(), tourney.discord.clone()))
    }) else {
        return;
    };

    let signup =
        cx.new(|cx| SignUpDialog::new(core.clone(), event_id.to_owned(), name, handle, window, cx));
    let first = std::cell::Cell::new(true);
    window.open_dialog(cx, move |dialog, window, cx| {
        if first.replace(false) {
            signup.read(cx).handle.focus_handle(cx).focus(window, cx);
        }
        let colors = tokens(cx);
        let available = window.viewport_size().width - colors.space(4) * 2.;
        dialog
            .title(
                div()
                    .text_size(px(15.))
                    .font_weight(FontWeight::BOLD)
                    .child(t("tournaments.signup.title")),
            )
            .centered()
            .width(available.min(px(900.)))
            .p(colors.space(3) * 2.)
            .rounded(colors.radius("xl"))
            .child(signup.clone())
    });
}

struct SignUpDialog {
    core: Entity<Core>,
    event_id: String,
    name: String,
    saved_handle: String,
    handle: Entity<InputState>,
    rating: Entity<InputState>,
    submitted: bool,
    _subscriptions: Vec<Subscription>,
}

impl SignUpDialog {
    fn new(
        core: Entity<Core>,
        event_id: String,
        name: String,
        saved_handle: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let handle = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(t("tournaments.signup.discordPlaceholder"))
                .default_value(saved_handle.clone())
                .validate(|text, _| text.chars().count() <= MAX_HANDLE_LENGTH)
        });
        let rating = cx.new(|cx| {
            InputState::new(window, cx).placeholder(t("tournaments.signup.ratingPlaceholder"))
        });
        let mut subscriptions = Vec::new();
        for input in [&handle, &rating] {
            subscriptions.push(cx.subscribe_in(
                input,
                window,
                |this, input, change, window, cx| match change {
                    InputEvent::Change => cx.notify(),
                    InputEvent::PressEnter { .. }
                        if input.update(cx, |input, cx| {
                            input.marked_text_range(window, cx).is_none()
                        }) =>
                    {
                        this.submit(true, window, cx);
                    }
                    _ => {}
                },
            ));
        }
        subscriptions.push(cx.subscribe_in(
            &core,
            window,
            |this, _, event: &StateChanged, window, cx| {
                if event.touches(Slice::Tourney) {
                    this.refresh_handle(window, cx);
                    cx.notify();
                }
            },
        ));
        Self {
            core,
            event_id,
            name,
            saved_handle,
            handle,
            rating,
            submitted: false,
            _subscriptions: subscriptions,
        }
    }

    fn refresh_handle(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let incoming = self.core.read(cx).read(|state| {
            (state.tourney.discord != self.saved_handle).then(|| state.tourney.discord.clone())
        });
        if let Some(incoming) = incoming {
            // A profile can arrive after opening. Prefill an untouched field
            // while preserving any draft the player has already typed.
            if self.handle.read(cx).value().as_ref() == self.saved_handle.as_str() {
                self.handle.update(cx, |input, cx| {
                    input.set_value(incoming.clone(), window, cx);
                });
            }
            self.saved_handle = incoming;
        }
    }

    /// Whether the event needs a rating, takes this signup, is busy, and refuses
    /// a signup without a Discord handle on the account.
    fn availability(&self, cx: &App) -> (bool, bool, bool, bool) {
        self.core.read(cx).read(|state| {
            let tourney = &state.tourney;
            let event = event(tourney, &self.event_id);
            (
                event.is_some_and(Tourney::signup_needs_rating),
                event.is_some_and(Tourney::may_sign_up),
                tourney.pending.is_some(),
                event.is_some_and(|event| event.require_discord),
            )
        })
    }

    /// Whether the handle field satisfies an event that requires one: the
    /// service counts two characters as given (the web's `DISCORD_MIN`).
    fn handle_ok(&self, required: bool, cx: &App) -> bool {
        !required || self.handle.read(cx).value().trim().chars().count() >= DISCORD_MIN
    }

    fn entered_rating(&self, needs_rating: bool, cx: &App) -> Result<Option<i32>, ()> {
        if !needs_rating {
            return Ok(None);
        }
        let input = self.rating.read(cx).value();
        let rating = input.trim().parse::<f64>().map_err(|_| ())?;
        if !(MIN_RATING..=MAX_RATING).contains(&rating) || rating.fract() != 0. {
            return Err(());
        }
        Ok(Some(rating as i32))
    }

    fn submit(&mut self, save_handle: bool, window: &mut Window, cx: &mut Context<Self>) {
        let (needs_rating, eligible, busy, required) = self.availability(cx);
        if self.submitted || busy || !eligible || !self.handle_ok(required, cx) {
            return;
        }
        let Ok(rating) = self.entered_rating(needs_rating, cx) else {
            return;
        };
        self.submitted = true;

        let typed = self.handle.read(cx).value();
        let handle = typed.trim().to_owned();
        let sign_up = TourneyWrite::SignUp {
            tournament_id: self.event_id.clone(),
            rating,
        };
        if save_handle && handle != self.saved_handle.trim() {
            // Waited for: saving the handle is a read and the signup a queued
            // write, so sent together the signup could arrive first, and an
            // event that requires the handle refused it (the web's `settle`).
            let saving = self
                .core
                .read(cx)
                .dispatch_and_wait(TourneyRead::SetDiscord { handle });
            let core = self.core.clone();
            cx.spawn(async move |_, cx| {
                let _ = saving.await;
                core.read_with(cx, |core, _| core.dispatch(sign_up));
            })
            .detach();
        } else {
            self.core.read(cx).dispatch(sign_up);
        }
        window.close_dialog(cx);
    }
}

impl Render for SignUpDialog {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = tokens(cx).clone();
        let (needs_rating, eligible, busy, required) = self.availability(cx);
        let changed = self.handle.read(cx).value().trim() != self.saved_handle.trim();
        let rating_blocked = busy || !eligible || self.entered_rating(needs_rating, cx).is_err();
        let disabled = rating_blocked || !self.handle_ok(required, cx);
        let field = |state, label, hint| {
            let label = t(label);
            div()
                .flex()
                .flex_col()
                .gap(colors.space(1))
                .child(
                    div()
                        .text_size(px(11.))
                        .font_weight(FontWeight(650.))
                        .text_color(colors.muted)
                        .child(label.to_uppercase()),
                )
                .child(
                    Input::new(state)
                        .small()
                        .min_h(px(38.))
                        .text_size(crate::text_scale::body())
                        .bg(colors.surface_raised)
                        .rounded(colors.radius("sm"))
                        .aria_label(label),
                )
                .child(
                    div()
                        .text_size(px(12.))
                        .line_height(px(18.))
                        .text_color(colors.muted)
                        .child(t(hint)),
                )
        };

        div()
            .flex()
            .flex_col()
            .w_full()
            .max_w(px(460.))
            .gap(colors.space(3))
            .child(
                div()
                    .text_color(colors.muted)
                    .pb(colors.space(3))
                    .child(t_args("tournaments.signup.intro", &[("name", &self.name)])),
            )
            .child(field(
                &self.handle,
                "tournaments.signup.discord",
                // An event that requires the handle says so, and offers no skip.
                if required {
                    "tournaments.signup.discordRequired"
                } else {
                    "tournaments.signup.discordHint"
                },
            ))
            .when(needs_rating, |form| {
                form.child(field(
                    &self.rating,
                    "tournaments.signup.rating",
                    "tournaments.signup.ratingHint",
                ))
            })
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap(colors.space(1))
                    .child(
                        crate::controls::button("tournament-signup-submit")
                            .h(px(32.))
                            .label(t(if changed {
                                "tournaments.signup.saveAndEnter"
                            } else {
                                "tournaments.signup.enter"
                            }))
                            .primary()
                            .disabled(disabled)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.submit(true, window, cx);
                            })),
                    )
                    .when(!required, |row| {
                        row.child(
                            crate::controls::button("tournament-signup-skip")
                                .h(px(32.))
                                .label(t("tournaments.signup.skip"))
                                .disabled(rating_blocked)
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.submit(false, window, cx);
                                })),
                        )
                    })
                    .child(
                        crate::controls::button("tournament-signup-cancel")
                            .h(px(32.))
                            .label(t("common.cancel"))
                            .disabled(busy)
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    ),
            )
    }
}
