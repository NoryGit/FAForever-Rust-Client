use std::cell::Cell;
use std::collections::HashSet;
use std::rc::Rc;
use std::sync::{Arc, OnceLock};

use faf_domain::protocol::{map_generator::is_generated_map, map_generator_name};
use faf_domain::state::tourney::{match_vault_map, BracketSide, PoolAction, TourneyMap};
use faf_domain::state::{AppState, MapGeneratorCommand, MapsCommand};
use gpui_kit::component::WindowExt;

use super::super::super::site::rich_document;
use super::*;
use crate::i18n::{t_args, t_plural};

pub(super) fn render(
    event: &Tourney,
    state: &AppState,
    d: &DetailContext<'_>,
    organiser: bool,
    cx: &Context<TournamentsView>,
) -> Div {
    let colors = d.colors;
    let visible = event
        .map_db
        .iter()
        .filter(|map| organiser || map.published)
        .collect::<Vec<_>>();
    let pools = event
        .map_pools
        .iter()
        .filter(|pool| organiser || pool.published)
        .collect::<Vec<_>>();
    let only_pool = pools.len() == 1 && !visible.is_empty() && {
        let ids = pools[0]
            .map_ids
            .iter()
            .map(String::as_str)
            .collect::<HashSet<_>>();
        ids == visible.iter().map(|map| map.id.as_str()).collect()
    };
    let mut page = stack(colors).gap(colors.space(4));
    if organiser {
        let hidden = visible.iter().filter(|map| !map.published).count();
        page = page.child(
            panel(colors).child(
                actions(colors)
                    .child(
                        stack(colors)
                            .flex_1()
                            .gap(colors.space(1))
                            .child(
                                heading(
                                    "tourney-map-database",
                                    t("tournaments.maps.database").to_uppercase(),
                                )
                                .text_size(px(13.)),
                            )
                            .child(
                                muted(
                                    t_args(
                                        "tournaments.maps.databaseCounts",
                                        &[
                                            ("total", &visible.len().to_string()),
                                            ("published", &(visible.len() - hidden).to_string()),
                                            ("hidden", &hidden.to_string()),
                                        ],
                                    ),
                                    colors,
                                )
                                .text_size(px(12.)),
                            ),
                    )
                    .child(jump(
                        "tourney-manage-maps",
                        "tournaments.maps.manage",
                        Section::Manage,
                        cx,
                    )),
            ),
        );
    }
    if !pools.is_empty() || organiser {
        let mut group = stack(colors).child(
            actions(colors)
                .child(
                    heading(
                        "tourney-map-pools",
                        t("tournaments.maps.pools").to_uppercase(),
                    )
                    .text_size(px(13.)),
                )
                .child(
                    muted(
                        t(if organiser {
                            "tournaments.maps.poolsHintOrganiser"
                        } else {
                            "tournaments.maps.poolsHint"
                        }),
                        colors,
                    )
                    .text_size(px(12.)),
                ),
        );
        if pools.is_empty() {
            group = group.child(panel(colors).child(muted(t("tournaments.maps.noPools"), colors)));
        }
        for pool in pools {
            let picks = pool
                .sequence
                .iter()
                .filter(|step| step.action == PoolAction::Pick)
                .count() as i32;
            let best_of = pool.best_of.unwrap_or(picks + 1);
            let steps = pool.map_ids.len().saturating_sub(1);
            let assignments = event
                .pool_assign
                .iter()
                .filter(|a| a.pool_id == pool.id)
                .map(|a| round_key(&a.round))
                .collect::<Vec<_>>();
            let maps = event
                .pool_maps(pool)
                .into_iter()
                .filter(|map| organiser || map.published || map.masked)
                .collect::<Vec<_>>();
            let mut block = page_panel(colors)
                .p(colors.space(4))
                .id((
                    ElementId::from("tourney-map-pool"),
                    SharedString::from(pool.id.clone()),
                ))
                .child(
                    actions(colors)
                        .child(
                            heading("pool-title", pool.name.clone())
                                .text_size(px(16.))
                                .font_weight(FontWeight::BOLD),
                        )
                        .child(
                            muted(
                                t_plural(
                                    "tournaments.maps.poolCount",
                                    pool.map_ids.len() as i64,
                                    &[("bestOf", &best_of.to_string())],
                                ),
                                colors,
                            )
                            .text_size(px(12.))
                            .flex_1(),
                        )
                        .when(organiser && assignments.is_empty(), |row| {
                            row.child(present::badge(
                                t("tournaments.maps.notAssigned"),
                                colors.muted,
                                colors,
                            ))
                        })
                        .when(organiser && !pool.published, |p| {
                            p.child(present::badge(
                                t("tournaments.maps.hidden"),
                                colors.warn,
                                colors,
                            ))
                            .when(pool.publish_at.is_some(), |p| {
                                p.child(with_hint(
                                    present::badge(
                                        t("tournaments.pools.scheduledBadge"),
                                        colors.muted,
                                        colors,
                                    )
                                    .id("tourney-pool-scheduled"),
                                    "tournaments.pools.scheduledHint",
                                ))
                            })
                        }),
                )
                .when(!assignments.is_empty(), |p| {
                    p.child(muted(
                        t_args(
                            "tournaments.maps.usedFor",
                            &[("rounds", &assignments.join(", "))],
                        ),
                        colors,
                    ))
                });
            if organiser && !pool.published {
                block = block.children(pool.publish_at.map(|at| {
                    muted(
                        t_args(
                            "tournaments.pools.scheduled",
                            &[("when", &present::date(Some(at), true))],
                        ),
                        colors,
                    )
                }));
            }
            let warning = if organiser && pool.sequence.is_empty() {
                Some(t("tournaments.maps.noOrder"))
            } else if organiser && (pool.sequence.len() != steps || picks != best_of - 1) {
                Some(t_args(
                    "tournaments.maps.orderMismatch",
                    &[
                        ("steps", &steps.to_string()),
                        ("picks", &(best_of - 1).to_string()),
                    ],
                ))
            } else {
                None
            };
            group = group.child(
                block
                    .child(if maps.is_empty() {
                        muted(t("tournaments.pools.empty"), colors).into_any_element()
                    } else {
                        grid(maps, event, state, d, organiser, only_pool)
                    })
                    .children(warning.map(|message| {
                        div()
                            .text_size(px(12.))
                            .text_color(colors.color("warn-text"))
                            .child(message)
                    })),
            );
        }
        page = page.child(group);
    }
    if !only_pool {
        page = page.child(
            panel(colors)
                .id("tourney-all-maps")
                .child(heading("all-maps", t("tournaments.maps.all")))
                .child(if visible.is_empty() {
                    muted(
                        t(if organiser {
                            "tournaments.maps.emptyOrganiser"
                        } else {
                            "tournaments.maps.empty"
                        }),
                        colors,
                    )
                    .into_any_element()
                } else {
                    grid(visible, event, state, d, organiser, true)
                }),
        );
    }
    page
}

pub(in crate::views::tournaments) fn lookup(
    event: &Tourney,
    state: &AppState,
    organiser: bool,
) -> Vec<faf_domain::AppCommand> {
    if state.session.offline_auth {
        return Vec::new();
    }
    let visible = || {
        event.map_db.iter().filter(|map| {
            !map.masked
                && (organiser || (map.published && !map.secret))
                && !map.name.trim().is_empty()
        })
    };
    let mut names = HashSet::new();
    let display_names = visible()
        .filter(|map| !is_generated_map(&map.name) && record(map, state).is_none())
        .map(|map| map.name.clone())
        .filter(|name| names.insert(name.to_lowercase()))
        .collect::<Vec<_>>();
    let mut commands = Vec::new();
    if !display_names.is_empty() {
        commands.push(MapsCommand::ResolveVaultNames { display_names }.into());
    }
    let map_names = visible()
        .filter(|map| {
            is_generated_map(&map.name) && !state.map_generator.previews.contains_key(&map.name)
        })
        .map(|map| map.name.clone())
        .filter(|name| names.insert(name.to_lowercase()))
        .collect::<Vec<_>>();
    if !map_names.is_empty() {
        commands.push(MapGeneratorCommand::LoadPreviews { map_names }.into());
    }
    commands
}

pub(super) fn map_name(event: &Tourney, id: &str) -> String {
    event
        .map_db
        .iter()
        .find(|map| map.id == id)
        .map_or_else(|| id.to_owned(), |map| map.name.clone())
}

fn record<'a>(map: &TourneyMap, state: &'a AppState) -> Option<&'a faf_domain::state::VaultMap> {
    match_vault_map(
        map,
        &state.maps.vault,
        |m| &m.display_name,
        |m| &m.folder_name,
    )
    .map(|m| &**m)
}

#[derive(Clone)]
struct Tile {
    id: String,
    name: String,
    seed: Option<String>,
    size: Option<String>,
    picture: Option<ImageSource>,
    generated: bool,
    masked: bool,
    status: Vec<String>,
    /// "Secret · Hidden Map 2", for the organiser.
    secret: Option<String>,
    /// In no pool and no round yet, for the organiser.
    unused: bool,
    used: Vec<String>,
    info: Vec<(String, String)>,
    note: String,
    base: String,
}

pub(super) fn grid(
    maps: Vec<&TourneyMap>,
    event: &Tourney,
    state: &AppState,
    d: &DetailContext<'_>,
    organiser: bool,
    details: bool,
) -> AnyElement {
    let tiles = maps
        .into_iter()
        .map(|map| {
            // View as player can hide a secret map even when the organiser's payload has its real name.
            let masked =
                map.masked || (d.display.player_view && event.viewer.organiser && map.secret);
            let generated = !masked && is_generated_map(&map.name);
            let decoded = generated
                .then(|| map_generator_name::decode(&map.name))
                .flatten();
            let vault = (!masked).then(|| record(map, state)).flatten();
            let picture = if masked {
                None
            } else {
                vault
                    .and_then(|map| {
                        shared::https_url(&map.thumbnail_url_large)
                            .or_else(|| shared::https_url(&map.thumbnail_url))
                    })
                    .or_else(|| {
                        shared::https_url(&map.image_url).or_else(|| {
                            let name = map
                                .image_url
                                .strip_prefix("/map-images/")
                                .unwrap_or(&map.image_url);
                            if name.is_empty() || name.contains(['/', '\\']) {
                                return None;
                            }
                            let url = shared::asset_url(
                                &state.tourney.asset_base,
                                &format!("/map-images/{name}"),
                            )?;
                            reqwest::Url::parse(&url)
                                .ok()?
                                .path()
                                .strip_prefix("/map-images/")
                                .filter(|p| !p.is_empty())?;
                            Some(url)
                        })
                    })
            };
            let picture = picture
                .map(|url| ImageSource::from(SharedString::from(url)))
                .or_else(|| {
                    if !generated {
                        return None;
                    }
                    let data = state.map_generator.previews.get(&map.name)?;
                    let bytes = crate::views::play::maps::png_data_bytes(data)?;
                    Some(ImageSource::from(Arc::new(Image::from_bytes(
                        ImageFormat::Png,
                        bytes,
                    ))))
                });
            let spec = map.spec.as_ref().filter(|_| !masked);
            let size = spec
                .map(|spec| spec.size.trim())
                .filter(|size| !size.is_empty())
                .map(str::to_owned)
                .or_else(|| {
                    decoded
                        .as_ref()
                        .map(|map| map_size(map.map_size, map.map_size))
                })
                .or_else(|| {
                    vault
                        .filter(|map| map.width > 0 && map.height > 0)
                        .map(|map| map_size(map.width as u32, map.height as u32))
                });
            let info = spec
                .map(|s| {
                    [
                        ("tournaments.maps.spawnsTeam1", &s.team1_spawns),
                        ("tournaments.maps.spawnsTeam2", &s.team2_spawns),
                        ("tournaments.maps.closedSpawns", &s.closed_spawns),
                        ("tournaments.maps.closedMex", &s.closed_mex_spawns),
                    ]
                    .into_iter()
                    .filter(|(_, slots)| !slots.is_empty())
                    .map(|(key, slots)| {
                        (
                            t(key),
                            slots
                                .iter()
                                .map(i32::to_string)
                                .collect::<Vec<_>>()
                                .join(", "),
                        )
                    })
                    .collect()
                })
                .unwrap_or_default();
            let used = event
                .round_maps
                .iter()
                .filter(|r| r.map_ids.contains(&map.id))
                .map(|r| round_key(&r.round))
                .collect::<Vec<_>>();
            let status = if organiser && !map.published {
                vec![t("tournaments.maps.hidden")]
            } else {
                Vec::new()
            };
            let secret = (organiser && map.secret).then(|| {
                let number = event
                    .map_db
                    .iter()
                    .filter(|held| held.secret)
                    .position(|held| held.id == map.id)
                    .map_or(0, |i| i + 1);
                t_args(
                    "tournaments.maps.secretBadge",
                    &[("number", &number.to_string())],
                )
            });
            let unused = organiser
                && used.is_empty()
                && !event
                    .map_pools
                    .iter()
                    .any(|pool| pool.map_ids.contains(&map.id));
            Tile {
                id: map.id.clone(),
                name: if map.masked {
                    map.name.clone()
                } else if masked {
                    t("tournaments.maps.hidden")
                } else {
                    map.name.clone()
                },
                seed: decoded
                    .map(|map| format!("{} · {}", map.version, map.seed))
                    .or_else(|| {
                        generated.then(|| {
                            map.name
                                .splitn(5, '_')
                                .nth(4)
                                .unwrap_or(&map.name)
                                .to_owned()
                        })
                    }),
                size,
                picture,
                generated,
                masked,
                status,
                secret,
                unused,
                used,
                info,
                note: if masked {
                    String::new()
                } else {
                    map.description.clone()
                },
                base: state.tourney.asset_base.clone(),
            }
        })
        .collect::<Vec<_>>();
    let columns = if d.narrow { 2 } else { 3 };
    if tiles.len() <= 6 {
        return tile_grid(&tiles, columns, d.colors, details).into_any_element();
    }
    let len = tiles.len().div_ceil(columns);
    let palette = d.colors.clone();
    let list = ListState::new(len, ListAlignment::Top, px(220.));
    list_element(list, tiles, columns, palette, details, len)
}

fn list_element(
    list_state: ListState,
    tiles: Vec<Tile>,
    columns: usize,
    colors: Tokens,
    details: bool,
    len: usize,
) -> AnyElement {
    list(list_state, move |i, _, _| {
        tile_grid(
            &tiles[i * columns..(i * columns + columns).min(tiles.len())],
            columns,
            &colors,
            details,
        )
        .py(colors.space(1))
        .into_any_element()
    })
    .w_full()
    .h(px(
        (len as f32 * if details { 316. } else { 282. }).clamp(180., 540.)
    ))
    .into_any_element()
}

fn tile_grid(tiles: &[Tile], columns: usize, colors: &Tokens, details: bool) -> Div {
    div()
        .w_full()
        .grid()
        .grid_cols(columns as u16)
        .gap(px(14.))
        .items_start()
        .children(tiles.iter().map(|map| tile(map, colors, details)))
}

fn tile(map: &Tile, colors: &Tokens, details: bool) -> Stateful<Div> {
    let label = if map.generated {
        t("tournaments.maps.generated")
    } else {
        map.name.clone()
    };
    let picture_bg = colors.color("picture-backdrop");
    let mut face = div()
        .relative()
        .w_full()
        .aspect_ratio(1.)
        .overflow_hidden()
        .flex()
        .justify_center()
        .items_center()
        .rounded(colors.radius("lg"))
        .border_1()
        .border_color(colors.border)
        .bg(picture_bg)
        .child(if let Some(picture) = &map.picture {
            crate::http::pictures::img(picture.clone())
                .size_full()
                .object_fit(ObjectFit::Contain)
                .into_any_element()
        } else if map.generated {
            img(ImageSource::from(generated_art()))
                .size_full()
                .object_fit(ObjectFit::Contain)
                .into_any_element()
        } else {
            muted(
                t(if map.masked {
                    "tournaments.maps.hidden"
                } else {
                    "tournaments.maps.noImage"
                }),
                colors,
            )
            .text_size(px(12.))
            .pb(px(30.))
            .into_any_element()
        })
        .child(
            div()
                .absolute()
                .left_0()
                .right_0()
                .bottom_0()
                .flex()
                .items_end()
                .justify_between()
                .gap(colors.space(2))
                .pt(px(24.))
                .pb(colors.space(2))
                .px(px(10.))
                .bg(linear_gradient(
                    180.,
                    linear_color_stop(picture_bg.opacity(0.), 0.),
                    linear_color_stop(picture_bg, 1.),
                ))
                .text_color(colors.color("on-picture"))
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_size(px(12.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(label),
                )
                .children(map.size.as_ref().map(|size| {
                    div()
                        .flex_none()
                        .rounded(colors.radius("pill"))
                        .px(px(6.))
                        .bg(picture_bg)
                        .text_size(px(11.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(t_args("tournaments.maps.sizeShort", &[("size", size)]))
                })),
        );
    if let Some(picture) = &map.picture {
        let map = map.clone();
        let picture = picture.clone();
        face = face.child(
            div()
                .absolute()
                .right(colors.space(2))
                .top(colors.space(2))
                .child(
                    crate::controls::button("preview")
                        .size(px(30.))
                        .icon(crate::theme::icon("search"))
                        .accessibility_label(t_args("common.mapPreview", &[("name", &map.name)]))
                        .tooltip(t_args("common.mapPreview", &[("name", &map.name)]))
                        .on_click(move |_, window, cx| preview(&map, &picture, window, cx)),
                ),
        );
    }
    let mut card = div()
        .id((ElementId::from("map"), SharedString::from(map.id.clone())))
        .role(Role::ListItem)
        .aria_label(map.name.clone())
        .min_w_0()
        .flex()
        .flex_col()
        .child(face);
    let mut footer = stack(colors)
        .gap(colors.space(1))
        .px(colors.space(2))
        .children(map.seed.clone().map(|seed| muted(seed, colors)))
        .children(
            map.size
                .as_ref()
                .filter(|_| details && !map.info.is_empty())
                .map(|size| muted(t_args("tournaments.maps.size", &[("size", size)]), colors)),
        );
    if details {
        footer = footer
            .children(
                map.status
                    .iter()
                    .map(|status| present::badge(status.clone(), colors.warn, colors)),
            )
            .children(map.secret.clone().map(|secret| {
                with_hint(
                    present::badge(secret, colors.warn, colors).id("tourney-map-secret"),
                    "tournaments.maps.secretHint",
                )
            }))
            .children(
                map.info
                    .iter()
                    .map(|(label, value)| muted(format!("{label} · {value}"), colors)),
            )
            .when(!map.used.is_empty(), |p| {
                p.child(muted(
                    t_args(
                        "tournaments.maps.playedIn",
                        &[("rounds", &map.used.join(", "))],
                    ),
                    colors,
                ))
            })
            .when(map.unused, |p| {
                p.child(muted(t("tournaments.maps.unused"), colors))
            })
            .when(!map.note.trim().is_empty(), |p| {
                p.child(rich_document("map-note", &map.note, &map.base))
            });
    }
    card = card.child(footer);
    card
}

fn preview(map: &Tile, picture: &ImageSource, window: &mut Window, cx: &mut App) {
    let name = map.name.clone();
    let picture = picture.clone();
    let zoom = Rc::new(Cell::new(1u8));
    window.open_dialog(cx, move |dialog, window, cx| {
        let colors = crate::theme::tokens(cx);
        let size = px(640.).min(window.viewport_size().width - px(64.));
        let height = (window.viewport_size().height - px(180.)).clamp(px(140.), size);
        let level = zoom.get();
        dialog
            .title(name.clone())
            .width(size)
            .child(
                div()
                    .id("tourney-map-preview-scroll")
                    .w_full()
                    .h(height)
                    .overflow_scroll()
                    .bg(colors.surface_raised)
                    .child(
                        crate::http::pictures::img(picture.clone())
                            .object_fit(ObjectFit::Contain)
                            .w((size - colors.space(4)) * f32::from(level))
                            .h(height * f32::from(level)),
                    ),
            )
            .child(
                actions(colors)
                    .justify_end()
                    .child(
                        button("map-preview-zoom-out", t("maps.preview.zoomOut"))
                            .disabled(level == 1)
                            .on_click({
                                let zoom = zoom.clone();
                                move |_, window, _| {
                                    zoom.set(zoom.get().saturating_sub(1).max(1));
                                    window.refresh();
                                }
                            }),
                    )
                    .child(
                        button("map-preview-zoom-in", t("maps.preview.zoomIn"))
                            .disabled(level == 3)
                            .on_click({
                                let zoom = zoom.clone();
                                move |_, window, _| {
                                    zoom.set((zoom.get() + 1).min(3));
                                    window.refresh();
                                }
                            }),
                    )
                    .child(
                        button("close-map-preview", t("common.close"))
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    ),
            )
    });
}

/// A hover note on a badge.
fn with_hint(badge: Stateful<Div>, key: &'static str) -> Stateful<Div> {
    badge.tooltip(move |window, cx| {
        gpui_kit::component::tooltip::Tooltip::new(t(key)).build(window, cx)
    })
}

fn round_key(key: &str) -> String {
    let Some((side, round)) = key.split_once(':') else {
        return key.to_owned();
    };
    if side == "match" {
        return t("tournaments.maps.oneMatch");
    }
    match BracketSide::from_wire(side) {
        BracketSide::GrandFinal => t("tournaments.bracket.grandFinal"),
        BracketSide::ThirdPlace => t("tournaments.bracket.thirdPlace"),
        BracketSide::Decider => t("tournaments.bracket.decider"),
        side @ (BracketSide::QualifierWinners | BracketSide::QualifierLosers) => {
            crate::views::tournaments::shared::qualifier_round(
                side,
                round.parse().unwrap_or_default(),
            )
        }
        _ => t_args("tournaments.bracket.round", &[("round", round)]),
    }
}

fn map_size(w: u32, h: u32) -> String {
    let km = |n| match n {
        256 => "5".to_owned(),
        512 => "10".to_owned(),
        1024 => "20".to_owned(),
        2048 => "40".to_owned(),
        4096 => "81".to_owned(),
        _ => format!("{:.1}", n as f64 / 51.2)
            .trim_end_matches('0')
            .trim_end_matches('.')
            .to_owned(),
    };
    format!("{}x{}", km(w), km(h))
}

fn generated_art() -> Arc<Image> {
    static ART: OnceLock<Arc<Image>> = OnceLock::new();
    ART.get_or_init(|| {
        Arc::new(Image::from_bytes(
            ImageFormat::Png,
            include_bytes!("../../../../../ui/public/assets/mapgen-placeholder.png").to_vec(),
        ))
    })
    .clone()
}
