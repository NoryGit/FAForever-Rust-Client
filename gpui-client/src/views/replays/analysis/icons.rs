//! Faction emblems and local game unit/enhancement artwork for replay analysis.

use std::future::Future;
use std::sync::Arc;

use gpui_kit::component::Icon;
use gpui_kit::*;

use crate::theme::tokens;

/// Faction emblem SVG bytes filled with `currentColor`, matching
/// `ui/src/shared/components/FactionIcon.tsx`.
pub(super) fn faction_emblem_svg(faction: i32) -> Option<&'static [u8]> {
    const UEF: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 1.5 45 55" fill="currentColor"><path d="M9 34.5 3.4 28.9 9 23.3l5.6 5.6L9 34.5Zm6.7 6.7-5.6-5.6 5.6-5.6 5.6 5.6-5.6 5.6Zm6.7 6.7-5.6-5.6 5.6-5.6 5.6 5.6-5.6 5.6Zm6.7-6.7-5.6-5.6 5.6-5.6 5.6 5.6-5.6 5.6Zm6.7-6.7-5.6-5.6 5.6-5.6 5.6 5.6-5.6 5.6ZM22.4 34.5 10.1 22.3 22.4 10l12.3 12.3-12.3 12.2Z"/></svg>"#;
    const AEON: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 1 47 56" fill="currentColor"><path d="M23.2 28.7c-3.4 0-6.1-4.9-6.1-10.9 0-3.6 1-6.8 2.5-8.8C13.5 11.6 9 20.5 9 31.1h.4c5.3 0 9.7 3.7 10.7 8.7.4-3.4 1.7-5.9 3.1-5.9s2.7 2.5 3.1 5.9c1-5 5.4-8.7 10.7-8.7h.4c0-10.6-4.5-19.5-10.6-22.1 1.5 2 2.5 5.2 2.5 8.8 0 6-2.7 10.9-6.1 10.9Zm0 7.8c-1 0-1.9 2.7-1.9 6.1s.8 6.1 1.9 6.1 1.9-2.7 1.9-6.1-.9-6.1-1.9-6.1Z"/></svg>"#;
    const CYBRAN: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 2.75 25 27" fill="currentColor"><path d="m12.4 14.9-2.5 4.3h5l-2.5-4.3Zm4.3 4.8 6.5 3.7-3.3-5.6-.7.4-1-1.8 1.7-3h-3.5l-1-1.8.8-.4-3.3-5.7v7.5l3.8 6.7Zm-8.2.9L2 24.3h6.5v-.8h2.1l1.8 3 1.7-3h2.1v.8h6.5l-6.5-3.7H8.5Zm3.3-7.6V5.5l-3.2 5.7.7.4-1 1.8H4.8l1.7 3-1 1.8-.8-.4-3.2 5.6L8 19.7l3.8-6.7Z"/></svg>"#;
    const SERAPHIM: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 2.75 48 56" fill="currentColor"><path d="M18.7 35.7c1.1-1.9 3-3.1 5-3.1s3.9 1.2 5 3.1c-.9-3.7-2.8-6.3-5-6.3s-4.1 2.6-5 6.3Zm10.2 5.3c0-3.6-2.3-6.6-5.2-6.6s-5.1 3-5.1 6.6 2.3 6.6 5.1 6.6 5.2-3 5.2-6.6Zm-1 6.3c1.5-1.5 2.5-3.9 2.5-6.5 0-.9-.1-1.8-.3-2.6 0-.7.2-2.2-.4-4.4-.6-2.2-2-3.8-2.8-4.7 1.3-.3 2.4-1.4 3.2-2.7.8-1.4 1.7-3.5 2-7.1.3-3.6-.7-8.3-1.2-10 1.2 1.5 2.9 4.4 4 7.2 1.1 2.7 2.3 7 2.7 10 .5 3 .6 4.9.2 6.9-1.4-.8-2.3-.2-2.7.1-.4.3-1.2 1.2-1.6 2.3-.4 1.1-.6 2.7-.4 3.9.2 1.2.7 1.5 1.1 1.5s1.1-.2 2.6-2c1.5-1.7 2.6-3.8 3-4.9.4-1.1 1-2.8 1.5-4.7.4 3.5-.3 6.9-1.2 9.2-.9 2.4-2.2 4.8-5 7.8-2.7 3.1-5.6 4.9-8.6 5.6.4-.6.8-1.5 1-2.3.3-.9.3-1.8.4-2.6Zm-8.3 0c-1.5-1.5-2.6-3.9-2.6-6.5 0-1 .2-2 .4-2.9-.1-1.3 0-2.1.2-3.2.2-1.1.7-2.4 1.1-3.2-2.5-.8-3.7-2.3-4.4-4-.7-1.6-.9-4.3-.8-6.6.1-2.4.5-4 1-5.5-1.4 1.7-3 4.4-3.7 6-.7 1.7-1.4 4.3-1.6 6.2-.2 1.9-.2 3.7.4 5.8 1.5-.9 2.4-.2 2.7.1.4.3 1.2 1.3 1.7 2.5.4 1.3.5 2.5.3 3.7-.2 1.1-.7 1.4-1.1 1.4s-1.1-.2-2.6-1.9c-1.5-1.8-2.6-3.9-3-5-.4-1-.9-2.5-1.3-4.5-.5 3.4 0 6.1 1 9 1.1 2.9 3.3 5.8 5 7.8 1.7 2 4.6 4.5 8.6 5.6-.5-.9-.7-1.5-1-2.5-.2-.9-.3-1.7-.3-2.4Z"/></svg>"#;
    match faction {
        1 => Some(UEF),
        2 => Some(AEON),
        3 => Some(CYBRAN),
        4 => Some(SERAPHIM),
        _ => None,
    }
}

pub(super) fn faction_color_token(faction: i32) -> &'static str {
    match faction {
        1 => "faction-uef",
        2 => "faction-aeon",
        3 => "faction-cybran",
        4 => "faction-seraphim",
        _ => "muted",
    }
}

pub(super) fn faction_key(faction: i32) -> Option<&'static str> {
    match faction {
        1 => Some("uef"),
        2 => Some("aeon"),
        3 => Some("cybran"),
        4 => Some("seraphim"),
        _ => None,
    }
}

pub(in crate::views::replays) fn faction_icon(
    faction: i32,
    size: Pixels,
    cx: &App,
) -> Option<Icon> {
    let bytes = faction_emblem_svg(faction)?;
    let color = tokens(cx).color(faction_color_token(faction));
    Some(Icon::default().data(bytes).size(size).text_color(color))
}

/// Loads one installed-game unit or enhancement icon (`unit-UEL0001` or
/// `enhancement-uef_aes_btn_up`) off the UI thread via `faf_app::infra::unit_icons`.
pub(super) struct GameIconAsset;

impl Asset for GameIconAsset {
    type Source = (String, String);
    type Output = Option<Arc<Image>>;

    #[allow(clippy::manual_async_fn)]
    fn load(
        (game_path, address): Self::Source,
        _: &mut App,
    ) -> impl Future<Output = Self::Output> + Send + 'static {
        async move {
            let png = if game_path.is_empty() {
                faf_app::infra::unit_icons::icon_png(&address)
            } else {
                faf_app::infra::unit_icons::icon_png_for(&game_path, &address)
            }?;
            Some(Arc::new(Image::from_bytes(ImageFormat::Png, png)))
        }
    }
}

/// Build an `ImageSource` that decodes a local game unit/enhancement icon.
pub(super) fn game_icon_source(game_path: String, address: String) -> ImageSource {
    let key = (game_path, address);
    ImageSource::from(move |window: &mut Window, cx: &mut App| {
        match window.use_asset::<GameIconAsset>(&key, cx)? {
            Some(image) => image.use_render_image(window, cx).map(Ok),
            None => Some(Err(ImageCacheError::Asset("unit icon unavailable".into()))),
        }
    })
}

/// Render a prioritized list of local game icon addresses, falling back to
/// `fallback` if none exist in the installed game archives.
pub(super) fn icon_chain(
    game_path: &str,
    addresses: Vec<String>,
    size: Pixels,
    fallback: std::rc::Rc<dyn Fn() -> AnyElement>,
) -> AnyElement {
    let Some((first, rest)) = addresses.split_first() else {
        return fallback();
    };
    let rest_vec = rest.to_vec();
    let game_path_next = game_path.to_owned();
    let source = game_icon_source(game_path.to_owned(), first.clone());
    img(source)
        .size(size)
        .object_fit(ObjectFit::Contain)
        .with_loading({
            let fallback = fallback.clone();
            move || fallback()
        })
        .with_fallback(move || {
            icon_chain(&game_path_next, rest_vec.clone(), size, fallback.clone())
        })
        .into_any_element()
}
