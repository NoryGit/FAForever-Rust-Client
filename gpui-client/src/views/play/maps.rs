use std::cell::RefCell;
use std::future::Future;
use std::rc::Rc;
use std::sync::Arc;

use faf_domain::protocol::map_generator::is_generated_map;
use faf_domain::state::maps::{base_folder_name, CatalogueMap, VaultMap};
use faf_domain::state::training::OFFICIAL_MAPS;
use gpui_kit::http_client::Url;

use super::*;
use faf_domain::AppState;

#[derive(Default)]
pub(in crate::views) struct MapIndex(Rc<MapLookup>);

#[derive(Default)]
struct MapLookup {
    records: Vec<CatalogueMap>,
    folders: HashMap<String, usize>,
    versions: HashMap<String, usize>,
    names: HashMap<String, usize>,
}

impl MapLookup {
    fn matches(&self, maps: &[CatalogueMap]) -> bool {
        self.records.len() == maps.len()
            && self
                .records
                .iter()
                .zip(maps)
                .all(|(old, new)| std::ptr::eq(&**old, &**new))
    }

    fn build(maps: &[CatalogueMap]) -> Self {
        let mut lookup = Self {
            records: maps.to_vec(),
            folders: HashMap::with_capacity(maps.len()),
            versions: HashMap::with_capacity(maps.len()),
            names: HashMap::with_capacity(maps.len()),
        };
        for (index, map) in maps.iter().enumerate() {
            lookup
                .folders
                .entry(map.folder_name.to_lowercase())
                .or_insert(index);
            lookup
                .versions
                .entry(base_folder_name(&map.folder_name))
                .or_insert(index);
            lookup
                .names
                .entry(map.display_name.to_lowercase())
                .or_insert(index);
        }
        lookup
    }
}

// All GPUI views are on the same thread. A weak reference lets the final
// consumer release the catalogue and its lookup tables on logout or close.
thread_local! {
    static SHARED_MAPS: RefCell<std::rc::Weak<MapLookup>> = const { RefCell::new(std::rc::Weak::new()) };
}

impl MapIndex {
    pub fn refresh(&mut self, maps: &[CatalogueMap]) -> bool {
        if self.0.matches(maps) {
            return false;
        }
        self.0 = SHARED_MAPS.with(|shared| {
            let mut slot = shared.borrow_mut();
            if let Some(index) = slot.upgrade().filter(|lookup| lookup.matches(maps)) {
                return index;
            }
            let index = Rc::new(MapLookup::build(maps));
            *slot = Rc::downgrade(&index);
            index
        });
        true
    }

    pub fn find(&self, map: &str) -> Option<&VaultMap> {
        let name = normalized_folder(map);
        self.0
            .folders
            .get(&name)
            .or_else(|| self.0.versions.get(&base_folder_name(&name)))
            .or_else(|| self.0.names.get(&map.trim().to_lowercase()))
            .map(|&index| &*self.0.records[index])
    }

    pub fn display_name<'a>(&'a self, map: &'a str) -> &'a str {
        official_map(map)
            .map(|(_, name)| name)
            .or_else(|| self.find(map).map(|record| record.display_name.as_str()))
            .unwrap_or(map)
    }
}

fn normalized_folder(name: &str) -> String {
    let mut parts = name
        .trim()
        .rsplit(['/', '\\'])
        .filter(|part| !part.is_empty());
    let last = parts.next().unwrap_or_default().to_lowercase();
    if let Some(stem) = last.strip_suffix("_scenario.lua") {
        return parts
            .next()
            .map(str::to_lowercase)
            .unwrap_or_else(|| stem.to_owned());
    }
    last.strip_suffix(".zip")
        .or_else(|| last.strip_suffix(".fafmap"))
        .map(str::to_owned)
        .unwrap_or(last)
}

pub(super) fn official_map(name: &str) -> Option<(&'static str, &'static str)> {
    let folder = base_folder_name(&normalized_folder(name));
    OFFICIAL_MAPS
        .into_iter()
        .find(|&(key, label)| key == folder || label.eq_ignore_ascii_case(name.trim()))
}

pub(super) fn folder_version(folder: &str) -> Option<u32> {
    let folder = normalized_folder(folder);
    let (_, version) = folder.rsplit_once(".v")?;
    version.parse().ok()
}

pub(super) fn official_metadata(name: &str) -> Option<(i32, i32, i32)> {
    use std::sync::OnceLock;
    type OfficialMetadata = HashMap<&'static str, (i32, i32, i32)>;
    static METADATA: OnceLock<OfficialMetadata> = OnceLock::new();
    let (folder, _) = official_map(name)?;
    METADATA
        .get_or_init(|| {
            // Read the same base-game catalogue the web client uses.
            let source = include_str!("../../../../ui/src/shared/mapPresentation.ts");
            source
                .lines()
                .filter_map(|line| {
                    let line = line.trim().strip_prefix("{ folderName: \"")?;
                    let (folder, fields) = line.split_once('"')?;
                    let field = |key| {
                        fields
                            .split_once(key)?
                            .1
                            .split([',', '}'])
                            .next()?
                            .trim()
                            .parse::<i32>()
                            .ok()
                    };
                    Some((
                        folder,
                        (field("maxPlayers:")?, field("width:")?, field("height:")?),
                    ))
                })
                .collect()
        })
        .get(folder)
        .copied()
}

pub(super) fn installed_map<'a>(maps: &'a MapsState, name: &str) -> Option<&'a InstalledMap> {
    let folder = normalized_folder(name);
    maps.installed
        .iter()
        .find(|map| map.folder_name.eq_ignore_ascii_case(&folder))
        .or_else(|| {
            (folder_version(&folder).is_none())
                .then(|| {
                    maps.installed
                        .iter()
                        .find(|map| base_folder_name(&map.folder_name) == folder)
                })
                .flatten()
        })
}

pub(super) fn map_size(index: &MapIndex, name: &str, state: &AppState) -> Option<String> {
    official_metadata(name)
        .and_then(|(_, width, height)| dimensions(width, height))
        .or_else(|| {
            installed_map(&state.maps, name).and_then(|map| dimensions(map.width, map.height))
        })
        .or_else(|| {
            index
                .find(name)
                .and_then(|map| dimensions(map.width, map.height))
        })
        .or_else(|| {
            let size = state.map_generator.decoded.get(name)?.map_size as i32;
            dimensions(size, size)
        })
}

pub(super) fn dimensions(width: i32, height: i32) -> Option<String> {
    (width > 0 && height > 0).then(|| format!("{} × {} km", kilometres(width), kilometres(height)))
}

pub(super) fn kilometres(cells: i32) -> i32 {
    (f64::from(cells) / 51.2).round() as i32
}

pub(super) fn download_command(index: &MapIndex, folder: &str) -> Option<MapsCommand> {
    if is_generated_map(folder) || official_map(folder).is_some() {
        return None;
    }
    let normalized = normalized_folder(folder);
    let record = index.find(folder).filter(|map| {
        map.folder_name.eq_ignore_ascii_case(&normalized) || folder_version(&normalized).is_none()
    });
    let folder_name = record.map_or(normalized, |map| map.folder_name.clone());
    if folder_name.is_empty() {
        return None;
    }
    let download_url = record
        .and_then(|map| secure_url(&map.download_url))
        .or_else(|| {
            let mut url = Url::parse("https://content.faforever.com/maps/").ok()?;
            url.path_segments_mut()
                .ok()?
                .pop_if_empty()
                .push(&format!("{folder_name}.zip"));
            Some(url.into())
        })?;
    Some(MapsCommand::InstallMap {
        folder_name,
        download_url,
    })
}

struct PreviewPresentation<'a> {
    map: &'a str,
    label: &'a str,
    mission_faction: Option<faf_domain::state::CoopFaction>,
}

#[derive(Default)]
struct PendingPreviews {
    scheduled: bool,
    generated: Vec<String>,
    local: Vec<String>,
    resolve: Vec<String>,
}

struct CachedPng {
    ptr: usize,
    len: usize,
    /// Hash of a slice from the middle of the data, so new data that lands
    /// at the address of the old (same length) is not taken for it.
    sample: u64,
    image: Arc<Image>,
    last_used: u64,
}

const MAX_CACHED_PNGS: usize = 256;

/// Hashes up to 256 bytes from the middle of `data`: the start and end of a
/// PNG are the same headers and trailer for every map.
fn data_sample(data: &str) -> u64 {
    use std::hash::{DefaultHasher, Hasher};
    let bytes = data.as_bytes();
    let start = bytes.len().saturating_sub(256) / 2;
    let end = (start + 256).min(bytes.len());
    let mut hasher = DefaultHasher::new();
    hasher.write(&bytes[start..end]);
    hasher.finish()
}

#[derive(Default)]
pub(in crate::views) struct PreviewCache {
    requests: HashSet<(bool, String)>,
    images: HashMap<(String, bool), CachedPng>,
    url_cache: HashMap<(String, bool), Option<String>>,
    pending: Rc<RefCell<PendingPreviews>>,
    clock: u64,
    /// Pictures replaced by new data for the same map, released from the
    /// window's image cache once `cx` is at hand again.
    stale: Vec<Arc<Image>>,
}

impl PreviewCache {
    pub fn image(
        &mut self,
        core: &Entity<Core>,
        maps: &MapIndex,
        map: &str,
        large: bool,
        cx: &mut App,
    ) -> AnyElement {
        self.image_with_urls(core, maps, map, large, (None, None), cx)
    }

    pub fn image_with_urls(
        &mut self,
        core: &Entity<Core>,
        maps: &MapIndex,
        map: &str,
        large: bool,
        urls: (Option<&str>, Option<&str>),
        cx: &mut App,
    ) -> AnyElement {
        self.render_preview(
            core,
            PreviewPresentation {
                map,
                label: maps.display_name(map),
                mission_faction: None,
            },
            maps.find(map),
            large,
            urls,
            cx,
        )
    }

    pub(super) fn image_for_mission(
        &mut self,
        core: &Entity<Core>,
        maps: &MapIndex,
        mission: &faf_domain::state::CoopMission,
        name: &str,
        faction: faf_domain::state::CoopFaction,
        cx: &mut App,
    ) -> AnyElement {
        let map = mission.map_folder_name.as_str();
        self.render_preview(
            core,
            PreviewPresentation {
                map,
                label: name,
                mission_faction: Some(faction),
            },
            maps.find(map),
            true,
            (
                Some(&mission.thumbnail_url_small),
                Some(&mission.thumbnail_url_large),
            ),
            cx,
        )
    }

    pub fn image_for_record(
        &mut self,
        core: &Entity<Core>,
        maps: &MapIndex,
        record: &VaultMap,
        large: bool,
        cx: &mut App,
    ) -> AnyElement {
        let label = if record.display_name.is_empty() {
            maps.display_name(&record.folder_name)
        } else {
            &record.display_name
        };
        self.render_preview(
            core,
            PreviewPresentation {
                map: &record.folder_name,
                label,
                mission_faction: None,
            },
            Some(record),
            large,
            (None, None),
            cx,
        )
    }

    fn render_preview(
        &mut self,
        core: &Entity<Core>,
        PreviewPresentation {
            map,
            label,
            mission_faction,
        }: PreviewPresentation<'_>,
        record: Option<&VaultMap>,
        large: bool,
        (small_url, large_url): (Option<&str>, Option<&str>),
        cx: &mut App,
    ) -> AnyElement {
        let official = official_map(map);
        let folder = official
            .map(|(folder, _)| folder.to_string())
            .or_else(|| record.map(|record| record.folder_name.clone()))
            .unwrap_or_else(|| normalized_folder(map));
        let generated = is_generated_map(&folder);
        let (local, offline, stock_dir) = core.read(cx).read(|state| {
            let data = if generated {
                state
                    .map_generator
                    .previews
                    .get(&folder)
                    .or_else(|| state.map_generator.previews.get(map))
            } else {
                state
                    .maps
                    .local_previews
                    .get(&base_folder_name(&folder))
                    .and_then(|preview| {
                        if large {
                            preview.large.as_ref().or(preview.small.as_ref())
                        } else {
                            preview.small.as_ref().or(preview.large.as_ref())
                        }
                    })
            };
            let paths = &state.install.resolved;
            let stock = official.and_then(|_| {
                state
                    .install
                    .checked
                    .then(|| paths.original_game_dir.clone())
            });
            (
                data.and_then(|data| self.decode_png(&folder, large, data)),
                state.session.offline_auth,
                stock,
            )
        });
        for image in self.stale.drain(..) {
            image.remove_asset(cx);
        }
        if self.images.len() > MAX_CACHED_PNGS {
            self.evict_oldest(cx);
        }
        if !offline
            && !folder.is_empty()
            && local.is_none()
            && self.requests.insert((generated, folder.clone()))
        {
            self.queue_preview_request(
                core,
                generated,
                folder.clone(),
                record.is_none() && official.is_none(),
                cx,
            );
        }

        let mut sources = Vec::new();
        if let Some(art) = local {
            sources.push(ImageSource::from(art));
        }
        if official.is_some() {
            let stock = (stock_dir, folder.clone());
            sources.push(ImageSource::from(
                move |window: &mut Window, cx: &mut App| match window
                    .use_asset::<StockPreview>(&stock, cx)?
                {
                    Some(image) => image.use_render_image(window, cx).map(Ok),
                    None => Some(Err(ImageCacheError::Asset(
                        "stock map preview unavailable".into(),
                    ))),
                },
            ));
        }
        if generated {
            sources.push(ImageSource::from(generated_placeholder()));
        } else if !offline {
            let (custom_preferred, custom_fallback) = if large {
                (large_url, small_url)
            } else {
                (small_url, large_url)
            };
            let preferred = record.map(|map| {
                if large {
                    &map.thumbnail_url_large
                } else {
                    &map.thumbnail_url
                }
            });
            let fallback = record.map(|map| {
                if large {
                    &map.thumbnail_url
                } else {
                    &map.thumbnail_url_large
                }
            });
            let canonical = self.cached_preview_url(&folder, large);
            let alternate = self.cached_preview_url(&folder, !large);
            let mut added: Vec<String> = Vec::with_capacity(6);
            let mut push_url = |candidate: Option<&str>, trusted: bool| {
                let Some(raw) = candidate else {
                    return;
                };
                if raw.is_empty() {
                    return;
                }
                let url = if trusted {
                    raw.to_owned()
                } else {
                    let Some(url) = secure_url(raw) else {
                        return;
                    };
                    url
                };
                if !added.iter().any(|existing| existing == &url) {
                    added.push(url.clone());
                    sources.push(ImageSource::from(url));
                }
            };
            push_url(custom_preferred, false);
            push_url(custom_fallback, false);
            push_url(preferred.map(String::as_str), false);
            push_url(canonical.as_deref(), true);
            push_url(fallback.map(String::as_str), false);
            push_url(alternate.as_deref(), true);
        }

        let colors = tokens(cx);
        use faf_domain::state::CoopFaction;
        let (missing, emblem) = match mission_faction {
            Some(faction) => {
                let id = match faction {
                    CoopFaction::Uef => 1,
                    CoopFaction::Aeon => 2,
                    CoopFaction::Cybran => 3,
                    CoopFaction::Seraphim => 4,
                    CoopFaction::Custom => 5,
                };
                (
                    t_args("lobby.coop.previewUnavailable", &[("mission", label)]),
                    super::galactic_war::faction_emblem_svg(id),
                )
            }
            None => (
                t_args("common.mapPreviewUnavailable", &[("name", label)]),
                None,
            ),
        };
        let foreground = colors.muted;
        let placeholder = move || {
            div()
                .id("map-art-unavailable")
                .role(Role::Image)
                .aria_label(missing.clone())
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .text_color(foreground)
                .child(if let Some(bytes) = emblem {
                    svg().data(bytes).size(px(40.)).text_color(foreground)
                } else {
                    svg()
                        .path("icons/map.svg")
                        .size(px(22.))
                        .text_color(foreground)
                })
                .into_any_element()
        };
        if sources.is_empty() {
            return div()
                .id("map-art-missing")
                .size_full()
                .bg(colors.surface_raised)
                .child(placeholder())
                .into_any_element();
        }
        let alt = t_args("common.mapPreview", &[("name", label)]);
        let art = preview_chain(&sources, large, alt.into(), Rc::new(placeholder));
        div()
            .id("map-art")
            .size_full()
            .bg(colors.surface_raised)
            .map(|frame| {
                if large {
                    // Map previews are square, and a GPUI image keeps its own
                    // proportions instead of fitting a box of another shape:
                    // in a frame wider than tall it filled the width and lost
                    // its bottom rows. A centred square as tall as the frame
                    // (never wider) shows the whole map.
                    frame.flex().items_center().justify_center().child(
                        div()
                            .flex_none()
                            .h_full()
                            .max_w_full()
                            .aspect_square()
                            .child(art),
                    )
                } else {
                    frame.child(art)
                }
            })
            .into_any_element()
    }

    fn queue_preview_request(
        &self,
        core: &Entity<Core>,
        generated: bool,
        folder: String,
        resolve: bool,
        cx: &mut App,
    ) {
        let should_schedule = {
            let mut pending = self.pending.borrow_mut();
            if generated {
                pending.generated.push(folder);
            } else {
                if resolve {
                    pending.resolve.push(folder.clone());
                }
                pending.local.push(folder);
            }
            let schedule = !pending.scheduled;
            pending.scheduled = true;
            schedule
        };
        if should_schedule {
            let pending = Rc::clone(&self.pending);
            let core = core.clone();
            cx.defer(move |cx| {
                let (generated, local, resolve) = {
                    let mut pending = pending.borrow_mut();
                    pending.scheduled = false;
                    (
                        std::mem::take(&mut pending.generated),
                        std::mem::take(&mut pending.local),
                        std::mem::take(&mut pending.resolve),
                    )
                };
                if !generated.is_empty() {
                    core.read(cx).dispatch(MapGeneratorCommand::LoadPreviews {
                        map_names: generated,
                    });
                }
                if !local.is_empty() {
                    core.read(cx).dispatch(MapsCommand::LoadLocalPreviews {
                        folder_names: local,
                    });
                }
                if !resolve.is_empty() {
                    core.read(cx).dispatch(MapsCommand::ResolveVaultFolders {
                        folder_names: resolve,
                    });
                }
            });
        }
    }

    fn cached_preview_url(&mut self, folder: &str, large: bool) -> Option<String> {
        let key = (folder.to_owned(), large);
        if let Some(url) = self.url_cache.get(&key) {
            return url.clone();
        }
        let url = preview_url(folder, large);
        if self.url_cache.len() > 512 {
            self.url_cache.clear();
        }
        self.url_cache.insert(key, url.clone());
        url
    }

    fn decode_png(&mut self, folder: &str, large: bool, data: &str) -> Option<Arc<Image>> {
        self.clock = self.clock.wrapping_add(1);
        let tick = self.clock;
        let ptr = data.as_ptr() as usize;
        let len = data.len();
        let sample = data_sample(data);
        let key = (folder.to_owned(), large);
        if let Some(cached) = self.images.get_mut(&key) {
            if cached.ptr == ptr && cached.len == len && cached.sample == sample {
                cached.last_used = tick;
                return Some(cached.image.clone());
            }
        }
        let image = Arc::new(Image::from_bytes(ImageFormat::Png, png_data_bytes(data)?));
        let replaced = self.images.insert(
            key,
            CachedPng {
                ptr,
                len,
                sample,
                image: image.clone(),
                last_used: tick,
            },
        );
        // New data for the same map: the picture it replaces has to leave the
        // window's image cache too, as an evicted one does.
        if let Some(old) = replaced {
            self.stale.push(old.image);
        }
        Some(image)
    }

    /// Release every decoded PNG held in this cache from GPUI's image cache.
    pub fn clear(&mut self, cx: &mut App) {
        for image in self.stale.drain(..) {
            image.remove_asset(cx);
        }
        for (_, entry) in self.images.drain() {
            entry.image.remove_asset(cx);
        }
    }

    fn evict_oldest(&mut self, cx: &mut App) {
        if let Some(oldest_key) = self
            .images
            .iter()
            .min_by_key(|(_, entry)| entry.last_used)
            .map(|(key, _)| key.clone())
        {
            if let Some(evicted) = self.images.remove(&oldest_key) {
                evicted.image.remove_asset(cx);
            }
        }
    }
}

fn preview_chain(
    sources: &[ImageSource],
    large: bool,
    alt: SharedString,
    placeholder: Rc<dyn Fn() -> AnyElement>,
) -> AnyElement {
    let Some((source, rest)) = sources.split_first() else {
        return placeholder();
    };
    let rest = rest.to_vec();
    crate::http::pictures::img(source.clone())
        .id(("map-preview-image", rest.len()))
        .role(Role::Image)
        .aria_label(alt.clone())
        .size_full()
        .object_fit(if large {
            ObjectFit::Contain
        } else {
            ObjectFit::Cover
        })
        .with_loading({
            let placeholder = placeholder.clone();
            move || placeholder()
        })
        .with_fallback(move || preview_chain(&rest, large, alt.clone(), placeholder.clone()))
        .into_any_element()
}

/// What Copy image in an enlarged preview puts on the clipboard: the large
/// preview read from the map's own folder when it is installed, otherwise
/// the address of the vault's large preview.
///
/// Resolved lazily when the user clicks Copy image so open preview dialogs do
/// not base64-decode full-resolution PNGs on every display refresh.
pub(in crate::views) fn large_preview_copy(
    core: &Entity<Core>,
    folder: &str,
    record: Option<&VaultMap>,
    _cx: &App,
) -> crate::views::map_zoom::CopySource {
    use crate::views::map_zoom::CopySource;
    let folder = record.map_or_else(|| normalized_folder(folder), |map| map.folder_name.clone());
    let fallback_link = record
        .map(|map| map.thumbnail_url_large.as_str())
        .and_then(secure_url)
        .or_else(|| preview_url(&folder, true));
    let core = core.clone();
    CopySource::Lazy(Rc::new(move |cx: &App| {
        let local = core.read(cx).read(|state| {
            let image = if is_generated_map(&folder) {
                state.map_generator.previews.get(&folder)
            } else {
                state
                    .maps
                    .local_previews
                    .get(&base_folder_name(&folder))
                    .and_then(|preview| preview.large.as_ref().or(preview.small.as_ref()))
            };
            image.and_then(|data| png_data_bytes(data))
        });
        if let Some(bytes) = local {
            return CopySource::Image(Arc::new(Image::from_bytes(ImageFormat::Png, bytes)));
        }
        fallback_link
            .clone()
            .map_or(CopySource::Nothing, CopySource::Link)
    }))
}

fn preview_url(folder: &str, large: bool) -> Option<String> {
    if folder.is_empty() {
        return None;
    }
    let mut url = Url::parse("https://content.faforever.com/maps/previews/").ok()?;
    url.path_segments_mut()
        .ok()?
        .pop_if_empty()
        .push(if large { "large" } else { "small" })
        .push(&format!("{folder}.png"));
    Some(url.into())
}

fn secure_url(raw: &str) -> Option<String> {
    let mut url = Url::parse(raw.trim()).ok()?;
    if url.scheme() == "http" {
        url.set_scheme("https").ok()?;
    }
    (url.scheme() == "https").then(|| url.into())
}

struct StockPreview;

impl Asset for StockPreview {
    type Source = (Option<String>, String);
    type Output = Option<Arc<Image>>;

    // Not `async fn`: that would borrow the `&mut App` argument, and the trait
    // needs a `'static` future.
    #[allow(clippy::manual_async_fn)]
    fn load(
        (install, folder): Self::Source,
        _: &mut App,
    ) -> impl Future<Output = Self::Output> + Send + 'static {
        async move {
            let bytes = faf_app::infra::official_map_preview::preview_png_from(install, &folder)?;
            Some(Arc::new(Image::from_bytes(ImageFormat::Png, bytes)))
        }
    }
}

fn generated_placeholder() -> Arc<Image> {
    use std::sync::OnceLock;
    static ART: OnceLock<Arc<Image>> = OnceLock::new();
    ART.get_or_init(|| {
        Arc::new(Image::from_bytes(
            ImageFormat::Png,
            include_bytes!("../../../../ui/public/assets/mapgen-placeholder.png").to_vec(),
        ))
    })
    .clone()
}

// The two preview commands return PNG data URLs in AppState. Decode only
// that format here. Use the shared asset library once it exposes a decoder.
pub(in crate::views) fn png_data_bytes(data: &str) -> Option<Vec<u8>> {
    let encoded = data.strip_prefix("data:image/png;base64,")?;
    let (blocks, []) = encoded.as_bytes().as_chunks::<4>() else {
        return None;
    };
    let mut decoded = Vec::with_capacity(blocks.len() * 3);
    let mut blocks = blocks.iter().peekable();
    fn digit(byte: u8) -> Option<u8> {
        match byte {
            b'A'..=b'Z' => Some(byte - b'A'),
            b'a'..=b'z' => Some(byte - b'a' + 26),
            b'0'..=b'9' => Some(byte - b'0' + 52),
            b'+' => Some(62),
            b'/' => Some(63),
            _ => None,
        }
    }
    while let Some(block) = blocks.next() {
        let (a, b) = (digit(block[0])?, digit(block[1])?);
        decoded.push(a << 2 | b >> 4);
        if block[2..] == *b"==" && blocks.peek().is_none() {
            break;
        }
        let c = digit(block[2])?;
        decoded.push(b << 4 | c >> 2);
        if block[3] == b'=' && blocks.peek().is_none() {
            break;
        }
        decoded.push(c << 6 | digit(block[3])?);
    }
    Some(decoded)
}

#[cfg(test)]
mod tests {
    use super::{folder_version, official_metadata, OFFICIAL_MAPS};
    use super::{normalized_folder, official_map, png_data_bytes, preview_url};

    #[test]
    fn shared_map_index_detects_replacements_at_equal_length() {
        use super::{CatalogueMap, MapIndex, VaultMap};
        let map = |name: &str| {
            CatalogueMap::from(VaultMap {
                map_id: 1,
                version_id: 1,
                display_name: name.into(),
                author: None,
                author_id: None,
                folder_name: "custom.v0001".into(),
                version: "1".into(),
                description: String::new(),
                map_type: String::new(),
                max_players: 2,
                width: 512,
                height: 512,
                games_played: 0,
                version_games_played: 0,
                ranked: false,
                hidden: false,
                recommended: false,
                rating_tenths: 0,
                reviews: 0,
                created_at: String::new(),
                download_url: String::new(),
                thumbnail_url: String::new(),
                thumbnail_url_large: String::new(),
            })
        };
        let mut first = MapIndex::default();
        let mut second = MapIndex::default();
        let mut maps = [map("Original")];
        assert!(first.refresh(&maps));
        assert!(second.refresh(&maps));
        assert!(std::rc::Rc::ptr_eq(&first.0, &second.0));
        assert!(!first.refresh(&maps));
        maps[0] = map("Edited");
        assert!(first.refresh(&maps));
        assert_eq!(first.display_name("custom.v0001"), "Edited");
        assert_eq!(second.display_name("custom.v0001"), "Original");
        assert!(second.refresh(&maps));
        assert!(std::rc::Rc::ptr_eq(&first.0, &second.0));
    }

    #[test]
    fn play_map_preview_sources_use_real_folders_and_png_data() {
        assert_eq!(official_map("Seton's Clutch").unwrap().0, "scmp_009");
        assert_eq!(
            normalized_folder(r"maps\scmp_009.v0002\scmp_009_scenario.lua"),
            "scmp_009.v0002"
        );
        let url = preview_url("map name#1", false).unwrap();
        assert!(url.ends_with("/small/map%20name%231.png"));
        assert_eq!(
            png_data_bytes("data:image/png;base64,iVBORw0KGgo=").unwrap(),
            b"\x89PNG\r\n\x1a\n"
        );
        assert!(png_data_bytes("data:image/png;base64,a===abcdef=").is_none());
        assert!(png_data_bytes("data:image/png;base64,iVBOR").is_none());
        assert_eq!(png_data_bytes("data:image/png;base64,QQ==").unwrap(), b"A");
    }
    #[test]
    fn official_map_metadata_covers_the_host_catalogue() {
        assert_eq!(official_metadata("The Ditch"), Some((6, 1024, 1024)));
        assert!(OFFICIAL_MAPS
            .into_iter()
            .all(|(folder, _)| official_metadata(folder).is_some()));
        assert_eq!(folder_version("Astro Crater.V0012.zip"), Some(12));
    }
}
