//! The Changelog tab, a port of `ui/src/features/changelog/`.
//!
//! Three sections: the game's patch notes, this client's own releases, and
//! one unit's values across the game patches. The first two share one
//! reading surface (`note`), the third links back into the first. Which
//! section is open is the core's (`nav.changelog_section`), so the update
//! banner and the What's new popup can open the tab on a client release.
//! Keep the constructor's signature: `views::build` calls it.

mod chart;
mod client;
mod game;
mod note;
pub(crate) use note::rich_text;
mod search;
mod text;
mod units;
mod units_model;
mod verdict;
mod widgets;
pub(crate) use widgets::flush_filters;

use faf_domain::protocol::changelog::ChangelogSearchMatch;
use faf_domain::state::{
    ChangelogCommand, ChangelogSection, ClientUpdateCommand, NavCommand, Tab, UnitHistoryCommand,
};
use gpui_kit::prelude::*;
use gpui_kit::*;

use crate::core::{Core, Slice, StateChanged};
use crate::i18n::t;
use crate::theme::{icon, tokens};
use client::ClientPanel;
use game::GamePanel;
use units::UnitsPanel;

const SECTIONS: [(ChangelogSection, &str); 3] = [
    (ChangelogSection::Game, "changelog.section.game"),
    (ChangelogSection::Client, "changelog.section.client"),
    (ChangelogSection::Units, "changelog.section.units"),
];

pub struct ChangelogView {
    core: Entity<Core>,
    section: ChangelogSection,
    section_focus: Vec<FocusHandle>,
    visible: bool,
    game: Entity<GamePanel>,
    client: Entity<ClientPanel>,
    units: Entity<UnitsPanel>,
    _subscription: Subscription,
}

impl ChangelogView {
    pub fn new(core: Entity<Core>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let (section, tab) = core
            .read(cx)
            .read(|state| (state.nav.changelog_section, state.nav.active_tab));
        let game = cx.new(|cx| GamePanel::new(core.clone(), window, cx));
        let client = cx.new(|cx| ClientPanel::new(core.clone(), window, cx));
        let units = cx.new(|cx| UnitsPanel::new(core.clone(), window, cx));
        let subscription = cx.subscribe_in(
            &core,
            window,
            |this, _, event: &StateChanged, window, cx| this.refresh(event, window, cx),
        );
        let view = Self {
            core,
            section,
            section_focus: SECTIONS.iter().map(|_| cx.focus_handle()).collect(),
            // The shell builds a tab's view on its first visit.
            visible: tab == Tab::Changelog,
            game,
            client,
            units,
            _subscription: subscription,
        };
        if view.visible {
            view.load(section, cx);
        }
        view
    }

    fn refresh(&mut self, event: &StateChanged, window: &mut Window, cx: &mut Context<Self>) {
        if !event.touches(Slice::Nav) {
            return;
        }
        let (section, tab) = self
            .core
            .read(cx)
            .read(|state| (state.nav.changelog_section, state.nav.active_tab));
        let visible = tab == Tab::Changelog;
        let shown = visible && (!self.visible || section != self.section);
        if self.visible && (!visible || section != self.section) {
            widgets::flush_filters(&self.core, cx);
        }
        if self.visible && !visible && widgets::forgets_filters(&self.core, cx) {
            self.game
                .update(cx, |panel, cx| panel.forget_filters(window, cx));
            self.client
                .update(cx, |panel, cx| panel.forget_filters(window, cx));
            self.units
                .update(cx, |panel, cx| panel.forget_filters(window, cx));
        }
        self.visible = visible;
        if section != self.section {
            self.section = section;
            cx.notify();
        }
        if shown {
            self.load(section, cx);
        }
    }

    /// What the web view sends when a section mounts: every visit reads the
    /// list again, so a release published meanwhile appears.
    fn load(&self, section: ChangelogSection, cx: &mut Context<Self>) {
        match section {
            ChangelogSection::Game => self.game.update(cx, |panel, cx| panel.shown(cx)),
            ChangelogSection::Client => self.core.read(cx).dispatch(ClientUpdateCommand::LoadNotes),
            ChangelogSection::Units => self.core.read(cx).dispatch(UnitHistoryCommand::LoadList),
        }
    }

    fn select(&self, section: ChangelogSection, cx: &App) {
        self.core
            .read(cx)
            .dispatch(NavCommand::SelectChangelogSection { section });
    }

    /// A match chosen in the archive search: open its patch, then the block.
    fn open_match(&mut self, found: ChangelogSearchMatch, cx: &mut Context<Self>) {
        let id = found.release_id.clone();
        self.game.update(cx, |panel, cx| panel.jump_to(found, cx));
        self.select(ChangelogSection::Game, cx);
        self.core.read(cx).dispatch(ChangelogCommand::Select { id });
    }

    fn section_tabs(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = tokens(cx).clone();
        div()
            .id("changelog-sections")
            .role(Role::TabList)
            .aria_label(t("changelog.section.aria"))
            .flex()
            .flex_wrap()
            .flex_1()
            .gap(px(4.))
            .children(SECTIONS.iter().enumerate().map(|(index, &(section, key))| {
                let active = self.section == section;
                let label = t(key);
                let focus = self.section_focus[index].clone().tab_stop(active);
                let handles = self.section_focus.clone();
                let core = self.core.clone();
                div()
                    .id(("changelog-section", index))
                    .role(Role::Tab)
                    .aria_label(label.clone())
                    .aria_selected(active)
                    .track_focus(&focus)
                    .flex()
                    .items_center()
                    .px(px(14.))
                    .h(px(42.))
                    .mb(px(-1.))
                    .text_size(px(13.))
                    .font_weight(FontWeight(550.))
                    .border_b_2()
                    .border_color(if active {
                        colors.text
                    } else {
                        colors.text.opacity(0.)
                    })
                    .text_color(if active { colors.text } else { colors.muted })
                    .hover(|tab| tab.text_color(colors.text))
                    .focus_visible(|tab| tab.bg(colors.surface_hover))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| this.select(section, cx)))
                    .on_a11y_action(AccessibleAction::Click, move |_, _, cx| {
                        core.read(cx)
                            .dispatch(NavCommand::SelectChangelogSection { section });
                    })
                    .on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                        let Some(next) =
                            crate::tab_keys::tab_key_target(event, index, SECTIONS.len())
                        else {
                            return;
                        };
                        handles[next].focus(window, cx);
                        this.select(SECTIONS[next].0, cx);
                        cx.stop_propagation();
                    }))
                    .child(label)
            }))
    }
}

impl Render for ChangelogView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = tokens(cx).clone();
        let label = t(SECTIONS
            .iter()
            .find(|(section, _)| *section == self.section)
            .map_or("changelog.section.game", |(_, key)| key));
        let panel: AnyView = match self.section {
            ChangelogSection::Game => self.game.clone().into(),
            ChangelogSection::Client => self.client.clone().into(),
            ChangelogSection::Units => self.units.clone().into(),
        };
        div()
            .id("changelog")
            .size_full()
            .min_h_0()
            .min_w_0()
            .overflow_hidden()
            .pt(crate::theme::page_padding(cx))
            .px(crate::theme::page_padding(cx))
            .pb(px(18.))
            .flex()
            .flex_col()
            .gap(colors.space(4))
            .text_size(px(13.))
            .text_color(colors.text)
            .child(
                // The trigger sits on the tabs' rule (`.changelog-subnav`,
                // `align-items: flex-end`), a 32 px button like any other.
                div()
                    .flex()
                    .items_end()
                    .gap(colors.space(3))
                    .border_b_1()
                    .border_color(colors.border)
                    .child(self.section_tabs(cx))
                    .child(
                        crate::controls::button("changelog-archive")
                            .h(px(32.))
                            .icon(icon("search").size(px(15.)))
                            .label(t("changelog.archive.open"))
                            .on_click(cx.listener(|this, _, window, cx| {
                                search::open(this.core.clone(), cx.weak_entity(), window, cx)
                            })),
                    ),
            )
            .child(
                div()
                    .id("changelog-panel")
                    .role(Role::TabPanel)
                    .aria_label(label)
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .min_w_0()
                    .child(panel),
            )
    }
}
