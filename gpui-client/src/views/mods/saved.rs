use faf_domain::state::settings::SearchPreset;
use gpui_kit::component::button::ButtonVariants;
use gpui_kit::component::input::Input;
use gpui_kit::component::{Disableable, Sizable, WindowExt};
use gpui_kit::prelude::*;
use serde_json::{json, Value};

use crate::i18n::{t, t_args};
use crate::theme::tokens;

use super::*;

impl ModsView {
    pub(super) fn open_saved_searches(&self, window: &mut Window, cx: &mut Context<Self>) {
        let name = self.fields.search.read(cx).value().trim().to_owned();
        let creator = self.fields.creator.read(cx).value().trim().to_owned();
        let query = self.draft_query(name, creator, cx);
        let form = filters::remembered(&query, self.kind, self.install_filter);
        let Ok(form) = serde_json::from_str::<Value>(&form) else {
            return;
        };
        let current =
            json!({ "version": 1, "category": self.category.wire(), "filters": form }).to_string();
        let owner = cx.weak_entity();
        let core = self.core.clone();
        let dialog_view = cx.new(|cx| {
            let name = vault::input(window, cx, "replays.search.presetsNamePlaceholder", "");
            let name_sub = cx.subscribe_in(
                &name,
                window,
                |this: &mut SavedSearches, source, event, window, cx| match event {
                    InputEvent::Change => cx.notify(),
                    InputEvent::PressEnter { .. }
                        if source.update(cx, |input, cx| {
                            input.marked_text_range(window, cx).is_none()
                        }) =>
                    {
                        this.save(window, cx);
                    }
                    _ => {}
                },
            );
            let core_sub = cx.subscribe(
                &core,
                |_: &mut SavedSearches, _, event: &StateChanged, cx| {
                    if event.touches(Slice::Settings) || event.touches(Slice::Auth) {
                        cx.notify();
                    }
                },
            );
            SavedSearches {
                core,
                owner,
                current,
                name,
                removed: None,
                _subscriptions: [name_sub, core_sub],
            }
        });
        window.open_dialog(cx, move |dialog, window, _| {
            dialog
                .title(t("replays.search.presets"))
                .width(px(f32::from(window.viewport_size().width).min(500.) - 24.))
                .child(dialog_view.clone())
        });
    }

    fn apply_saved(
        &mut self,
        category: Category,
        query: ModVaultQuery,
        installation: Installation,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if category == Category::Mine && self.player.is_none() {
            return;
        }
        self.category = category;
        self.query.sort_by = query.sort_by;
        self.query.sort_descending = query.sort_descending;
        self.scope = Scope::from_query(&query);
        self.kind = match query.mod_type.as_str() {
            "ui" => Some(ModType::Ui),
            "sim" => Some(ModType::Sim),
            _ => None,
        };
        (self.category, self.kind) = filters::fold_ui_preset(self.category, self.kind);
        self.ranked = query.ranked;
        self.install_filter = installation;
        self.date_updated = query.date_field_updated;
        self.patch_browsing(
            BrowsingPreferencesPatch {
                mod_vault_preset: (self.memory != FilterMemory::Never)
                    .then(|| self.category.wire().to_owned()),
                mod_vault_sort: Some(filters::sort_wire(query.sort_by).to_owned()),
                ..Default::default()
            },
            cx,
        );
        for (input, value) in [
            (&self.fields.search, query.search.clone()),
            (&self.fields.creator, query.author.clone()),
            (
                &self.fields.after,
                crate::datetime::date_field_text(&query.after),
            ),
            (
                &self.fields.before,
                crate::datetime::date_field_text(&query.before),
            ),
            (
                &self.fields.rating_min,
                rating_text(query.min_rating_tenths),
            ),
            (
                &self.fields.rating_max,
                rating_text(query.max_rating_tenths),
            ),
        ] {
            input.update(cx, |input, cx| input.set_value(value, window, cx));
        }
        self.apply_search(query.search, query.author, cx);
    }
}

struct SavedSearches {
    core: Entity<Core>,
    owner: WeakEntity<ModsView>,
    current: String,
    name: Entity<InputState>,
    removed: Option<SearchPreset>,
    _subscriptions: [Subscription; 2],
}

impl SavedSearches {
    fn settings(&self, cx: &App) -> (Vec<SearchPreset>, bool) {
        self.core.read(cx).read(|state| {
            let entries = state
                .settings
                .browsing
                .search_presets
                .iter()
                .filter(|preset| preset.list == SEARCH_KEY)
                .cloned()
                .collect();
            (entries, state.auth.player.is_some())
        })
    }

    fn name(&self, cx: &App) -> String {
        self.name.read(cx).value().trim().chars().take(64).collect()
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let name = self.name(cx);
        let (entries, _) = self.settings(cx);
        if name.is_empty() || (entries.len() >= 64 && matching_preset(&entries, &name).is_none()) {
            return;
        }
        self.core
            .read(cx)
            .dispatch(SettingsCommand::SaveSearchPreset {
                preset: SearchPreset {
                    list: SEARCH_KEY.to_owned(),
                    name,
                    query: self.current.clone(),
                },
            });
        self.name
            .update(cx, |input, cx| input.set_value("", window, cx));
        self.removed = None;
        cx.notify();
    }

    fn apply(&self, preset: &SearchPreset, window: &mut Window, cx: &mut App) {
        if let Some((category, query, installation)) = decode(preset) {
            window.close_dialog(cx);
            let _ = self.owner.update(cx, |view, cx| {
                view.apply_saved(category, query, installation, window, cx)
            });
        }
    }
}

impl Render for SavedSearches {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = tokens(cx).clone();
        let (entries, signed_in) = self.settings(cx);
        let name = self.name(cx);
        let overwrite = matching_preset(&entries, &name);
        let can_save = !name.is_empty() && (entries.len() < 64 || overwrite.is_some());
        let presets = entries
            .iter()
            .filter_map(|preset| {
                let (category, _, _) = decode(preset)?;
                let to_apply = preset.clone();
                let to_remove = preset.clone();
                let id: SharedString = preset.name.clone().into();
                Some(
                    div()
                        .id(id.clone())
                        .w_full()
                        .flex()
                        .items_center()
                        .gap(colors.space(2))
                        .child(
                            crate::controls::button(SharedString::from(format!(
                                "apply-mod-search-{id}"
                            )))
                            .ghost()
                            .h(px(34.))
                            .flex_1()
                            .min_w_0()
                            .label(preset.name.clone())
                            .disabled(category == Category::Mine && !signed_in)
                            .on_click(cx.listener(
                                move |this, _, window, cx| this.apply(&to_apply, window, cx),
                            )),
                        )
                        .child(
                            vault::button(
                                SharedString::from(format!("delete-mod-search-{id}")),
                                "replays.tags.delete",
                            )
                            .accessibility_label(t_args(
                                "replays.search.presetsDeleteAria",
                                &[("name", &preset.name)],
                            ))
                            .on_click(cx.listener(
                                move |this, _, _, cx| {
                                    this.core.read(cx).dispatch(
                                        SettingsCommand::DeleteSearchPreset {
                                            list: SEARCH_KEY.to_owned(),
                                            name: to_remove.name.clone(),
                                        },
                                    );
                                    this.removed = Some(to_remove.clone());
                                    cx.notify();
                                },
                            )),
                        ),
                )
            })
            .collect::<Vec<_>>();
        div()
            .flex()
            .flex_col()
            .gap(colors.space(3))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(colors.space(2))
                    .child(
                        div().flex_1().min_w_0().child(
                            Input::new(&self.name)
                                .small()
                                .min_h(px(34.))
                                .text_size(crate::text_scale::body())
                                .aria_label(t("replays.search.presetsNameAria")),
                        ),
                    )
                    .child(
                        vault::button(
                            "save-mod-search",
                            if overwrite.is_some() {
                                "replays.search.presetsOverwrite"
                            } else {
                                "replays.search.presetsSave"
                            },
                        )
                        .primary()
                        .disabled(!can_save)
                        .on_click(cx.listener(|this, _, window, cx| this.save(window, cx))),
                    ),
            )
            .children(overwrite.map(|preset| {
                div().text_color(colors.muted).child(t_args(
                    "replays.search.presetsWillOverwrite",
                    &[("name", &preset.name)],
                ))
            }))
            .children(self.removed.as_ref().map(|preset| {
                div()
                    .flex()
                    .items_center()
                    .gap(colors.space(2))
                    .child(div().text_color(colors.muted).child(t_args(
                        "replays.search.presetsDeleted",
                        &[("name", &preset.name)],
                    )))
                    .child(
                        vault::button("undo-delete-mod-search", "replays.search.presetsUndo")
                            .on_click(cx.listener(|this, _, _, cx| {
                                if let Some(preset) = this.removed.take() {
                                    this.core
                                        .read(cx)
                                        .dispatch(SettingsCommand::SaveSearchPreset { preset });
                                    cx.notify();
                                }
                            })),
                    )
            }))
            .when(presets.is_empty(), |node| {
                node.child(
                    div()
                        .text_color(colors.muted)
                        .child(t("replays.search.presetsEmpty")),
                )
            })
            .child(
                div()
                    .id("saved-mod-searches-list")
                    .max_h(px(320.))
                    .overflow_y_scroll()
                    .flex()
                    .flex_col()
                    .gap(colors.space(1))
                    .children(presets),
            )
    }
}

fn matching_preset<'a>(entries: &'a [SearchPreset], name: &str) -> Option<&'a SearchPreset> {
    let name = name.to_lowercase();
    entries
        .iter()
        .find(|entry| entry.name.trim().to_lowercase() == name)
}

fn decode(preset: &SearchPreset) -> Option<(Category, ModVaultQuery, Installation)> {
    let value = serde_json::from_str::<Value>(&preset.query).ok()?;
    if value.get("version")?.as_u64()? != 1 {
        return None;
    }
    let category = value.get("category")?.as_str()?;
    let category = Category::ALL
        .into_iter()
        .map(|(category, _)| category)
        .find(|candidate| candidate.wire() == category)?;
    let (query, installation) = filters::read_remembered(&value.get("filters")?.to_string())?;
    Some((category, query, installation))
}
