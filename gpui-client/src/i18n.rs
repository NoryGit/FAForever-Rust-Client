//! Translations, read from the web client's catalogues so both frontends say
//! the same thing in every language.
//!
//! A catalogue is a TypeScript object of `"key": "value"` and
//! `"key": { one: "...", other: "..." }` entries (with optional CLDR
//! categories such as `few` and `many` for Polish and Russian). Language
//! selection follows `ui/src/i18n/store.ts`: a stored user choice wins
//! outright, else the system language, else English. Switching the language
//! through [`set_language`] notifies subscribers so open windows redraw.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Once, OnceLock};

use gpui_kit::Global;
use tokio::sync::watch;

const DEFAULT_LOCALE: &str = "en";

type Catalog = phf::Map<&'static str, Message>;
include!(concat!(env!("OUT_DIR"), "/catalogs.rs"));

/// GPUI global carrying the active language code, updated by the shell on
/// every switch so views that hold cached text (such as input placeholders)
/// can observe it with `cx.observe_global::<ActiveLanguage>`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ActiveLanguage(#[allow(dead_code)] pub &'static str);

impl Global for ActiveLanguage {}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Message {
    Plain(&'static str),
    Plural(&'static PluralMessage),
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct PluralMessage {
    one: Option<&'static str>,
    few: Option<&'static str>,
    many: Option<&'static str>,
    other: &'static str,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PluralCategory {
    One,
    Few,
    Many,
    Other,
}

impl PluralMessage {
    fn select(&self, category: PluralCategory) -> &'static str {
        match category {
            PluralCategory::One => self.one,
            PluralCategory::Few => self.few,
            PluralCategory::Many => self.many,
            PluralCategory::Other => None,
        }
        .unwrap_or(self.other)
    }
}

/// CLDR cardinal plural category for the shipped locales, matching
/// `Intl.PluralRules(intlTag(locale)).select(count)` in `ui/src/i18n/index.ts`.
fn plural_category(language: &str, count: f64) -> PluralCategory {
    if !count.is_finite() {
        return PluralCategory::Other;
    }
    let abs = count.abs();
    let is_int = abs.fract() == 0.0 && abs <= u64::MAX as f64;
    match language {
        // CLDR French: integer part 0 or 1 takes `one` (including decimals like 1.5).
        "fr" => {
            let integer = abs.trunc();
            if integer == 0.0 || integer == 1.0 {
                PluralCategory::One
            } else {
                PluralCategory::Other
            }
        }
        "ru" if is_int => {
            let n = abs as u64;
            let m10 = n % 10;
            let m100 = n % 100;
            if m10 == 1 && m100 != 11 {
                PluralCategory::One
            } else if (2..=4).contains(&m10) && !(12..=14).contains(&m100) {
                PluralCategory::Few
            } else {
                PluralCategory::Many
            }
        }
        "pl" if is_int => {
            let n = abs as u64;
            let m10 = n % 10;
            let m100 = n % 100;
            if n == 1 {
                PluralCategory::One
            } else if (2..=4).contains(&m10) && !(12..=14).contains(&m100) {
                PluralCategory::Few
            } else {
                PluralCategory::Many
            }
        }
        // English, German, Spanish (and any fractional value in Slavic languages).
        _ if is_int && abs as u64 == 1 => PluralCategory::One,
        _ => PluralCategory::Other,
    }
}

fn locale_index(code: &str) -> Option<usize> {
    CATALOGS.iter().position(|(name, _)| *name == code)
}

/// Whether `code` is an exact shipped catalogue code (`"en"`, `"de"`, ...).
pub fn is_locale(code: &str) -> Option<&'static str> {
    locale_index(code).map(|ix| CATALOGS[ix].0)
}

/// The catalogue languages in their order, for tables kept in the same order.
#[cfg(test)]
pub fn catalogue_languages() -> Vec<&'static str> {
    CATALOGS.iter().map(|(language, _)| *language).collect()
}

/// The shipped catalogue that best matches an ordered list of BCP 47 or POSIX
/// locale tags, or `None`. Mirrors `matchLocale` in `ui/src/i18n/locales.ts`.
pub fn match_locale<S: AsRef<str>>(tags: &[S]) -> Option<&'static str> {
    for tag in tags {
        let primary = tag
            .as_ref()
            .trim()
            .split(['-', '_', '.', '@'])
            .next()
            .unwrap_or("")
            .to_ascii_lowercase();
        if let Some(locale) = is_locale(&primary) {
            return Some(locale);
        }
    }
    None
}

/// Single-pass `{placeholder}` substitution matching `ui/src/i18n/index.ts`.
/// Unsupplied placeholders stay literal and replacement text is never rescanned.
fn interpolate(template: &str, args: &[(&str, &str)]) -> String {
    if args.is_empty() || !template.contains('{') {
        return template.to_string();
    }
    let mut out = String::with_capacity(template.len());
    let mut rest = template;
    while let Some(open) = rest.find('{') {
        out.push_str(&rest[..open]);
        let after_open = &rest[open + 1..];
        let Some(close) = after_open.find('}') else {
            out.push_str(&rest[open..]);
            return out;
        };
        let name = &after_open[..close];
        if !name.is_empty() && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') {
            if let Some((_, value)) = args.iter().find(|(key, _)| *key == name) {
                out.push_str(value);
            } else {
                out.push('{');
                out.push_str(name);
                out.push('}');
            }
            rest = &after_open[close + 1..];
        } else {
            out.push('{');
            rest = after_open;
        }
    }
    out.push_str(rest);
    out
}

fn template_at<'a>(index: usize, key: &'a str, args: &[(&str, &str)]) -> &'a str {
    let resolved = CATALOGS[index].0;
    let (message, message_locale) = match CATALOGS[index].1.get(key) {
        Some(message) => (message, resolved),
        None if index != 0 => match CATALOGS[0].1.get(key) {
            Some(message) => (message, DEFAULT_LOCALE),
            None => return key,
        },
        None => return key,
    };
    match message {
        Message::Plain(text) => text,
        Message::Plural(plural) => {
            let count = args
                .iter()
                .find(|(name, _)| *name == "count")
                .and_then(|(_, value)| value.trim().parse::<f64>().ok())
                .unwrap_or(0.0);
            plural.select(plural_category(message_locale, count))
        }
    }
}

fn t_at(index: usize, key: &str, args: &[(&str, &str)]) -> String {
    interpolate(template_at(index, key, args), args)
}

/// A label with a static key needs no allocation, including on fallback.
pub fn label(key: &'static str) -> gpui_kit::SharedString {
    gpui_kit::SharedString::new_static(template_at(
        LANGUAGE_INDEX.load(Ordering::Relaxed),
        key,
        &[],
    ))
}

/// The text for `key` in `language`, falling back to English and then to the
/// key itself. `{name}` placeholders are filled from `args`. For plural
/// entries (`{ one, other }`), the form is chosen from the `"count"` argument
/// (defaulting to `0`, matching `ui/src/i18n/index.ts`).
#[cfg(test)]
pub fn t_in(language: &str, key: &str, args: &[(&str, &str)]) -> String {
    let index = locale_index(language).unwrap_or(0);
    t_at(index, key, args)
}

/// Index into `CATALOGS` for the active interface language (`0` = `"en"`).
static LANGUAGE_INDEX: AtomicUsize = AtomicUsize::new(0);

fn language_channel() -> &'static watch::Sender<&'static str> {
    static CHANNEL: OnceLock<watch::Sender<&'static str>> = OnceLock::new();
    CHANNEL.get_or_init(|| {
        let (tx, _rx) = watch::channel(language());
        tx
    })
}

/// Subscribe to language switches triggered by [`set_language`].
pub fn subscribe() -> watch::Receiver<&'static str> {
    language_channel().subscribe()
}

/// Switch the interface language and notify open windows to redraw.
///
/// Accepts a catalogue code (`"de"`) or a locale tag (`"de-DE"`, `"de_DE.UTF-8"`).
/// Unknown names fall back to English. Repeated selection of the current
/// language is a no-op so windows do not redraw unnecessarily.
pub fn set_language(language: &str) {
    let name = match_locale(&[language]).unwrap_or(DEFAULT_LOCALE);
    let next_index = locale_index(name).unwrap_or(0);
    let prev_index = LANGUAGE_INDEX.swap(next_index, Ordering::Relaxed);
    if prev_index != next_index {
        gpui_kit::component::set_locale(name);
        let _ = language_channel().send(name);
    }
}

/// The current interface language.
pub fn language() -> &'static str {
    CATALOGS[LANGUAGE_INDEX.load(Ordering::Relaxed)].0
}

/// The text for `key` in the current language.
pub fn t(key: &str) -> String {
    t_at(LANGUAGE_INDEX.load(Ordering::Relaxed), key, &[])
}

/// The text for `key` in the current language, with `{name}` placeholders
/// filled from `args`. Use this, not `t_in`, in views.
pub fn t_args(key: &str, args: &[(&str, &str)]) -> String {
    t_at(LANGUAGE_INDEX.load(Ordering::Relaxed), key, args)
}

/// The text for a count-dependent `key` in the current language, supplying
/// `{count}` automatically.
pub fn t_count(key: &str, count: i64) -> String {
    let count_text = count.to_string();
    t_args(key, &[("count", &count_text)])
}

/// The text for a count-dependent `key` with additional placeholders.
/// Supplies `"count"` automatically unless `args` already includes it.
pub fn t_plural(key: &str, count: i64, args: &[(&str, &str)]) -> String {
    if args.iter().any(|(name, _)| *name == "count") {
        return t_args(key, args);
    }
    let count_text = count.to_string();
    let mut combined = Vec::with_capacity(args.len() + 1);
    combined.push(("count", count_text.as_str()));
    combined.extend_from_slice(args);
    t_args(key, &combined)
}

/// Persisted language choice path, beside `settings.json` in the client's
/// config directory (until `SettingsState` carries a backend `language` field).
fn stored_language_path() -> PathBuf {
    faf_app::infra::settings_file::resolve_path().with_file_name("locale")
}

fn read_stored_language_at(path: &Path) -> Option<&'static str> {
    let raw = std::fs::read_to_string(path).ok()?;
    is_locale(raw.trim())
}

fn write_stored_language_at(path: &Path, locale: &'static str) {
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Err(error) = std::fs::write(path, format!("{locale}\n")) {
        tracing::warn!(%error, "could not persist language choice");
    }
}

/// Persist an explicit user language choice and switch to it.
///
/// Only a real user choice (such as the Settings language picker) calls this;
/// automatic startup detection calls [`set_language`] without writing back, so
/// changing the OS language keeps being followed until the user chooses one.
pub fn choose_language(language: &str) {
    let Some(locale) = is_locale(language) else {
        tracing::warn!(language, "ignoring unknown language choice");
        return;
    };
    write_stored_language_at(&stored_language_path(), locale);
    set_language(locale);
}

/// Pick the startup language following `ui/src/i18n/store.ts`:
/// 1. A stored user choice wins outright (even `"en"` on a non-English system).
/// 2. Else the first shipped locale matching the system's language tags.
/// 3. Else English.
fn resolve_initial_language<S: AsRef<str>>(
    stored: Option<&str>,
    system_tags: &[S],
) -> &'static str {
    if let Some(locale) = stored.and_then(|raw| is_locale(raw.trim())) {
        return locale;
    }
    match_locale(system_tags).unwrap_or(DEFAULT_LOCALE)
}

/// The system's preferred language tags.
///
/// Checks the same environment variables as `faf_app::infra::os_language`
/// (`FAF_LANGUAGE`, `LC_ALL`, `LC_MESSAGES`, `LANG`) first so both Unix
/// locales and `FAF_LANGUAGE` overrides work offline and online. When none of
/// those are set on Windows, queries `GetUserPreferredUILanguages`, matching
/// the ordered list WebView2 hands to `navigator.languages`.
fn detect_system_locales() -> Vec<String> {
    for key in ["FAF_LANGUAGE", "LC_ALL", "LC_MESSAGES", "LANG"] {
        if let Ok(value) = std::env::var(key) {
            let trimmed = value.trim();
            if !trimmed.is_empty() && trimmed != "C" && trimmed != "POSIX" {
                return vec![trimmed.to_string()];
            }
        }
    }
    platform_preferred_languages()
}

#[cfg(windows)]
fn platform_preferred_languages() -> Vec<String> {
    #[link(name = "kernel32")]
    extern "system" {
        fn GetUserPreferredUILanguages(
            flags: u32,
            num_languages: *mut u32,
            buffer: *mut u16,
            buffer_size: *mut u32,
        ) -> i32;
    }
    // `MUI_LANGUAGE_NAME` from `winnls.h`: returns BCP 47 tags like `de-DE`.
    const MUI_LANGUAGE_NAME: u32 = 0x08;
    let mut count: u32 = 0;
    let mut len: u32 = 0;
    // Sound: passing a null buffer queries the required UTF-16 length.
    let ok = unsafe {
        GetUserPreferredUILanguages(
            MUI_LANGUAGE_NAME,
            &mut count,
            std::ptr::null_mut(),
            &mut len,
        )
    };
    if ok == 0 || len == 0 {
        return Vec::new();
    }
    let mut buffer = vec![0u16; len as usize];
    // Sound: `buffer` has room for `len` UTF-16 units as reported above.
    let ok = unsafe {
        GetUserPreferredUILanguages(MUI_LANGUAGE_NAME, &mut count, buffer.as_mut_ptr(), &mut len)
    };
    if ok == 0 {
        return Vec::new();
    }
    let used = (len as usize).min(buffer.len());
    buffer[..used]
        .split(|&unit| unit == 0)
        .filter(|slice| !slice.is_empty())
        .filter_map(|slice| String::from_utf16(slice).ok())
        .collect()
}

#[cfg(not(windows))]
fn platform_preferred_languages() -> Vec<String> {
    Vec::new()
}

/// Apply the startup language once per process, unless the development
/// override `FAF_LANG` is already set (which `main.rs` applied before opening
/// the window).
pub fn init_language() {
    static INIT: Once = Once::new();
    INIT.call_once(|| {
        if std::env::var("FAF_LANG").is_ok_and(|value| !value.trim().is_empty()) {
            gpui_kit::component::set_locale(language());
            return;
        }
        let stored = read_stored_language_at(&stored_language_path());
        let system_tags = detect_system_locales();
        let chosen = resolve_initial_language(stored, &system_tags);
        gpui_kit::component::set_locale(chosen);
        set_language(chosen);
    });
}

/// Serialises unit tests that read or change the process-global interface language.
#[cfg(test)]
pub fn lock_language() -> std::sync::MutexGuard<'static, ()> {
    static LOCK: OnceLock<std::sync::Mutex<()>> = OnceLock::new();
    LOCK.get_or_init(|| std::sync::Mutex::new(()))
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_navigation_labels_in_every_language() {
        assert_eq!(t_in("en", "nav.tab.chat.label", &[]), "Chat");
        assert_eq!(t_in("de", "nav.tab.maps.label", &[]), "Karten");
        for (language, _) in &CATALOGS {
            assert_ne!(
                t_in(language, "nav.tab.settings.label", &[]),
                "nav.tab.settings.label"
            );
        }
    }

    #[test]
    fn parses_multiline_strings_and_plurals_across_all_catalogs() {
        // Multi-line string entry whose value starts on the following line.
        let hint = t_in("en", "shell.install.notDownloadedYetHint", &[]);
        assert!(hint.starts_with("It arrives on its own"));
        let de_hint = t_in("de", "shell.install.notDownloadedYetHint", &[]);
        assert!(de_hint.starts_with("Es kommt von selbst"));

        // Multi-line plural entry.
        assert_eq!(
            t_in(
                "en",
                "links.liveWithViewers",
                &[("title", "FAF Live"), ("count", "1")],
            ),
            "FAF Live - 1 watching"
        );
        assert_eq!(
            t_in(
                "en",
                "links.liveWithViewers",
                &[("title", "FAF Live"), ("count", "42")],
            ),
            "FAF Live - 42 watching"
        );

        for (code, entries) in &CATALOGS {
            let plurals = entries
                .values()
                .filter(|m| matches!(m, Message::Plural(_)))
                .count();
            assert!(
                entries.len() > 5500,
                "{code}: expected >5500 entries, parsed {}",
                entries.len()
            );
            assert!(
                plurals >= 130,
                "{code}: expected >=130 plural entries, parsed {plurals}"
            );
        }
    }

    #[test]
    fn selects_plurals_per_language_cldr_rules() {
        // English and German: one vs other.
        assert_eq!(
            t_in("en", "chat.header.online", &[("count", "1")]),
            "1 person online"
        );
        assert_eq!(
            t_in("en", "chat.header.online", &[("count", "4")]),
            "4 people online"
        );
        assert_eq!(
            t_in("en", "chat.header.online", &[("count", "0")]),
            "0 people online"
        );
        assert_eq!(
            t_in("de", "chat.header.online", &[("count", "1")]),
            "1 Person online"
        );
        assert_eq!(
            t_in("de", "chat.header.online", &[("count", "4")]),
            "4 Personen online"
        );

        // French: 0 and 1 both take `one`, 2 takes `other`.
        assert_eq!(plural_category("fr", 0.0), PluralCategory::One);
        assert_eq!(plural_category("fr", 1.0), PluralCategory::One);
        assert_eq!(plural_category("fr", 2.0), PluralCategory::Other);

        // Russian: one (1, 21), few (2..4, 22), many (0, 5..20, 25).
        assert_eq!(plural_category("ru", 1.0), PluralCategory::One);
        assert_eq!(plural_category("ru", 21.0), PluralCategory::One);
        assert_eq!(plural_category("ru", 2.0), PluralCategory::Few);
        assert_eq!(plural_category("ru", 22.0), PluralCategory::Few);
        assert_eq!(plural_category("ru", 5.0), PluralCategory::Many);
        assert_eq!(plural_category("ru", 11.0), PluralCategory::Many);
        assert_eq!(plural_category("ru", 25.0), PluralCategory::Many);
        assert_eq!(
            t_in("ru", "mods.view.resultCount", &[("count", "1")]),
            "1 мод"
        );
        assert_eq!(
            t_in("ru", "mods.view.resultCount", &[("count", "2")]),
            "2 мода"
        );
        assert_eq!(
            t_in("ru", "mods.view.resultCount", &[("count", "5")]),
            "5 модов"
        );
        assert_eq!(
            t_in("ru", "mods.view.resultCount", &[("count", "21")]),
            "21 мод"
        );

        // Polish: 1 is `one`, 21 is `many` (unlike Russian), 2..4 and 22..24 are `few`.
        assert_eq!(plural_category("pl", 1.0), PluralCategory::One);
        assert_eq!(plural_category("pl", 2.0), PluralCategory::Few);
        assert_eq!(plural_category("pl", 22.0), PluralCategory::Few);
        assert_eq!(plural_category("pl", 5.0), PluralCategory::Many);
        assert_eq!(plural_category("pl", 12.0), PluralCategory::Many);
        assert_eq!(plural_category("pl", 21.0), PluralCategory::Many);
    }

    #[test]
    fn interpolation_is_single_pass_and_preserves_unsupplied_placeholders() {
        assert_eq!(
            t_in("en", "status.join.failed", &[("reason", "already in game")]),
            "Join failed: already in game"
        );
        assert_eq!(
            t_in("en", "status.join.failed", &[]),
            "Join failed: {reason}"
        );
        assert_eq!(
            interpolate("{a} and {b}", &[("a", "{b}"), ("b", "X")]),
            "{b} and X"
        );
    }

    #[test]
    fn falls_back_to_the_key() {
        assert_eq!(t_in("en", "no.such.key", &[]), "no.such.key");
    }

    #[test]
    fn match_locale_mirrors_web_client_rules() {
        assert_eq!(match_locale(&["ru-RU"]), Some("ru"));
        assert_eq!(match_locale(&["de-AT"]), Some("de"));
        assert_eq!(match_locale(&["pt-BR", "fr-CA"]), Some("fr"));
        assert_eq!(match_locale(&["pl"]), Some("pl"));
        assert_eq!(match_locale(&["nl-NL", "de-DE", "en-GB"]), Some("de"));
        assert_eq!(match_locale(&["ES_es"]), Some("es"));
        assert_eq!(match_locale(&["de_DE.UTF-8"]), Some("de"));
        assert_eq!(match_locale(&["de@euro"]), Some("de"));
        assert_eq!(match_locale(&["ja-JP", "ko-KR"]), None);
        assert_eq!(match_locale::<&str>(&[]), None);
        assert_eq!(match_locale(&["en-DE"]), Some("en"));
        assert_eq!(match_locale(&["C", "POSIX"]), None);
    }

    #[test]
    fn initial_language_precedence_matches_web_store() {
        // Explicit stored English wins over a German system language.
        assert_eq!(resolve_initial_language(Some("en"), &["de-DE"]), "en");
        // Stored French wins over German.
        assert_eq!(resolve_initial_language(Some("fr"), &["de-DE"]), "fr");
        // Missing or invalid stored value falls back to system language.
        assert_eq!(resolve_initial_language(None, &["de-DE"]), "de");
        assert_eq!(resolve_initial_language(Some("klingon"), &["de-AT"]), "de");
        // Unsupported system language falls back to English.
        assert_eq!(resolve_initial_language(None, &["ja-JP"]), "en");
        assert_eq!(resolve_initial_language::<&str>(None, &[]), "en");
    }

    #[test]
    fn stored_language_file_round_trips_and_rejects_unknown_values() {
        let dir = std::env::temp_dir().join(format!("faf-gpui-i18n-{}", std::process::id()));
        let path = dir.join("locale");
        let _ = std::fs::remove_dir_all(&dir);

        assert_eq!(read_stored_language_at(&path), None);
        write_stored_language_at(&path, "de");
        assert_eq!(read_stored_language_at(&path), Some("de"));

        std::fs::write(&path, "klingon\n").unwrap();
        assert_eq!(read_stored_language_at(&path), None);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn set_language_notifies_subscribers_on_change_only() {
        let _guard = lock_language();
        let mut rx = subscribe();
        set_language("en");
        let _ = rx.borrow_and_update();

        set_language("de");
        assert!(rx.has_changed().unwrap());
        assert_eq!(*rx.borrow_and_update(), "de");
        assert_eq!(language(), "de");
        assert_eq!(&*gpui_kit::component::locale(), "de");
        assert_eq!(t_count("chat.header.online", 1), "1 Person online");
        assert_eq!(t_count("chat.header.online", 3), "3 Personen online");
        assert_eq!(
            t_plural("links.liveWithViewers", 5, &[("title", "FAF")]),
            "FAF - 5 Zuschauer"
        );

        // Repeated selection of the active language does not trigger another redraw.
        set_language("de");
        assert!(!rx.has_changed().unwrap());

        // Restore English for any other test in the process.
        set_language("en");
        assert!(rx.has_changed().unwrap());
        assert_eq!(*rx.borrow_and_update(), "en");
        assert_eq!(&*gpui_kit::component::locale(), "en");
    }
}
