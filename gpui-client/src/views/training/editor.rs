//! Contribution editor formatting toolbar, picture line bar, and picture
//! attachment store (`MarkdownField.tsx`, `contributionImages.ts`).
//!
//! Limits and signature checks reuse `faf_domain::state::guides` directly so
//! both frontends and the core obey one rule.

use std::cell::RefCell;
use std::collections::HashSet;
use std::path::Path;
use std::sync::Arc;

use faf_domain::state::guides::{
    image_kind, refers_to_image, DraftImage, DRAFT_IMAGE_DIR, MAX_IMAGES, MAX_IMAGES_TOTAL_BYTES,
    MAX_IMAGE_BYTES,
};
use gpui_kit::{Image, ImageFormat};

// ---------------------------------------------------------------------------
// Formatting toolbar and picture line helpers (`MarkdownField.tsx`)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FormatAction {
    Wrap {
        before: &'static str,
        after: &'static str,
    },
    Prefix(&'static str),
    Numbered,
    Keys,
}

pub struct ToolbarEntry {
    pub id: &'static str,
    pub key: &'static str,
    pub glyph: &'static str,
    pub action: FormatAction,
}

pub const TOOLBAR_ACTIONS: [ToolbarEntry; 7] = [
    ToolbarEntry {
        id: "bold",
        key: "training.editor.bold",
        glyph: "B",
        action: FormatAction::Wrap {
            before: "**",
            after: "**",
        },
    },
    ToolbarEntry {
        id: "italic",
        key: "training.editor.italic",
        glyph: "I",
        action: FormatAction::Wrap {
            before: "_",
            after: "_",
        },
    },
    ToolbarEntry {
        id: "code",
        key: "training.editor.code",
        glyph: "{ }",
        action: FormatAction::Wrap {
            before: "`",
            after: "`",
        },
    },
    ToolbarEntry {
        id: "heading",
        key: "training.editor.heading",
        glyph: "H",
        action: FormatAction::Prefix("## "),
    },
    ToolbarEntry {
        id: "bullet",
        key: "training.editor.bullet",
        glyph: "L",
        action: FormatAction::Prefix("- "),
    },
    ToolbarEntry {
        id: "numbered",
        key: "training.editor.numbered",
        glyph: "1.",
        action: FormatAction::Numbered,
    },
    ToolbarEntry {
        id: "key",
        key: "training.editor.key",
        glyph: "\u{2328}",
        action: FormatAction::Keys,
    },
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EditResult {
    pub value: String,
    pub start: usize,
    pub end: usize,
}

fn clamp_char_boundary(text: &str, byte_idx: usize) -> usize {
    let mut idx = byte_idx.min(text.len());
    while idx > 0 && !text.is_char_boundary(idx) {
        idx -= 1;
    }
    idx
}

/// Apply a formatting action to `value` over byte range `[start, end)`.
pub fn apply_action(value: &str, start: usize, end: usize, action: FormatAction) -> EditResult {
    let a = clamp_char_boundary(value, start);
    let b = clamp_char_boundary(value, end);
    let (start, end) = if a <= b { (a, b) } else { (b, a) };

    match action {
        FormatAction::Keys => {
            let selected = &value[start..end];
            if selected.trim().is_empty() {
                let next = format!("{}<kbd></kbd>{}", &value[..start], &value[end..]);
                return EditResult {
                    value: next,
                    start: start + 5,
                    end: start + 5,
                };
            }
            let keys: String = selected
                .split('+')
                .map(str::trim)
                .filter(|k| !k.is_empty())
                .map(|k| format!("<kbd>{k}</kbd>"))
                .collect::<Vec<_>>()
                .join("+");
            let next = format!("{}{}{}", &value[..start], keys, &value[end..]);
            EditResult {
                value: next,
                start,
                end: start + keys.len(),
            }
        }
        FormatAction::Wrap { before, after } => {
            let selected = &value[start..end];
            let next = format!(
                "{}{before}{selected}{after}{}",
                &value[..start],
                &value[end..]
            );
            EditResult {
                value: next,
                start: start + before.len(),
                end: end + before.len(),
            }
        }
        FormatAction::Prefix(prefix) => prefix_lines(value, start, end, |_| prefix.to_owned()),
        FormatAction::Numbered => prefix_lines(value, start, end, |i| format!("{}. ", i + 1)),
    }
}

fn prefix_lines(
    value: &str,
    start: usize,
    end: usize,
    prefix_of: impl Fn(usize) -> String,
) -> EditResult {
    let line_start = value[..start].rfind('\n').map_or(0, |at| at + 1);
    let line_end = value[end..].find('\n').map_or(value.len(), |off| end + off);
    let slice = &value[line_start..line_end];
    let prefixed: String = slice
        .split('\n')
        .enumerate()
        .map(|(i, line)| format!("{}{line}", prefix_of(i)))
        .collect::<Vec<_>>()
        .join("\n");
    let first_len = prefix_of(0).len();
    let added = prefixed.len() - slice.len();
    let next = format!("{}{}{}", &value[..line_start], prefixed, &value[line_end..]);
    EditResult {
        value: next,
        start: start + first_len,
        end: end + added,
    }
}

/// Wiki tabset template with one tab per faction in game order.
pub fn faction_tabs(title: &str) -> String {
    let tabs = ["UEF", "Aeon", "Cybran", "Seraphim"]
        .iter()
        .map(|faction| format!("### {faction}\n\n"))
        .collect::<Vec<_>>()
        .join("\n");
    format!("## {title}{{.tabset}}\n\n{tabs}")
}

/// Line breaks that put an inserted snippet into a paragraph of its own.
pub fn paragraph_break(text: &str, at_end: bool) -> &'static str {
    if text.is_empty() {
        return "";
    }
    if at_end {
        if text.ends_with("\n\n") {
            ""
        } else if text.ends_with('\n') {
            "\n"
        } else {
            "\n\n"
        }
    } else if text.starts_with("\n\n") {
        ""
    } else if text.starts_with('\n') {
        "\n"
    } else {
        "\n\n"
    }
}

/// Insert `snippet` as a standalone paragraph block over byte range `[start, end)`.
pub fn insert_block(
    value: &str,
    start: usize,
    end: usize,
    snippet: &str,
    caret_in_snippet: Option<usize>,
) -> EditResult {
    let a = clamp_char_boundary(value, start);
    let b = clamp_char_boundary(value, end);
    let (start, end) = if a <= b { (a, b) } else { (b, a) };
    if snippet.is_empty() {
        return EditResult {
            value: value.to_owned(),
            start,
            end,
        };
    }
    let before = &value[..start];
    let after = &value[end..];
    let lead = paragraph_break(before, true);
    let trail = paragraph_break(after, false);
    let inserted = format!("{lead}{snippet}{trail}");
    let next_caret = start
        + match caret_in_snippet {
            Some(offset) => lead.len() + offset.min(snippet.len()),
            None => inserted.len(),
        };
    EditResult {
        value: format!("{before}{inserted}{after}"),
        start: next_caret,
        end: next_caret,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FigureAlign {
    Left,
    Center,
    Right,
}

impl FigureAlign {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Left => "left",
            Self::Center => "center",
            Self::Right => "right",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PictureLine {
    pub start: usize,
    pub end: usize,
    pub alt: String,
    pub src: String,
    pub align: Option<FigureAlign>,
}

/// Parse a standalone Markdown picture line at byte position `caret`.
pub fn picture_at(value: &str, caret: usize) -> Option<PictureLine> {
    let caret = clamp_char_boundary(value, caret);
    let start = value[..caret].rfind('\n').map_or(0, |at| at + 1);
    let end = value[caret..]
        .find('\n')
        .map_or(value.len(), |off| caret + off);
    let line = value[start..end].trim();
    let rest = line.strip_prefix("![")?;
    let close_alt = rest.find("](")?;
    let alt = &rest[..close_alt];
    if alt.contains(']') {
        return None;
    }
    let after_alt = &rest[close_alt + 2..];
    let close_src = after_alt.find(')')?;
    let src = &after_alt[..close_src];
    if src.is_empty() || src.contains(char::is_whitespace) {
        return None;
    }
    let tail = after_alt[close_src + 1..].trim();
    let attrs = if tail.is_empty() {
        ""
    } else {
        let inner = tail.strip_prefix('{')?.strip_suffix('}')?;
        if inner.contains('}') {
            return None;
        }
        inner
    };
    let align = parse_align_attr(attrs);
    Some(PictureLine {
        start,
        end,
        alt: alt.to_owned(),
        src: src.to_owned(),
        align,
    })
}

fn parse_align_attr(attrs: &str) -> Option<FigureAlign> {
    for token in attrs.split_whitespace() {
        match token {
            ".align-left" => return Some(FigureAlign::Left),
            ".align-center" => return Some(FigureAlign::Center),
            ".align-right" => return Some(FigureAlign::Right),
            _ => {}
        }
    }
    None
}

/// Replace a picture line's caption and/or alignment without touching surrounding lines.
pub fn with_picture(
    value: &str,
    picture: &PictureLine,
    new_alt: Option<&str>,
    new_align: Option<Option<FigureAlign>>,
) -> String {
    let raw_alt = new_alt.unwrap_or(&picture.alt);
    let alt: String = raw_alt
        .chars()
        .filter(|c| !matches!(c, '[' | ']' | '\n' | '\r'))
        .collect();
    let align = new_align.unwrap_or(picture.align);
    let suffix = match align {
        Some(align) => format!("{{.align-{}}}", align.as_str()),
        None => String::new(),
    };
    format!(
        "{}![{alt}]({}){suffix}{}",
        &value[..picture.start],
        picture.src,
        &value[picture.end..]
    )
}

// ---------------------------------------------------------------------------
// Picture attachments (`contributionImages.ts`)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AttachProblem {
    Type,
    Size,
    Count,
    Total,
}

impl AttachProblem {
    pub fn key(self) -> &'static str {
        match self {
            Self::Type => "training.contribute.imageProblem.type",
            Self::Size => "training.contribute.imageProblem.size",
            Self::Count => "training.contribute.imageProblem.count",
            Self::Total => "training.contribute.imageProblem.total",
        }
    }
}

#[derive(Clone)]
pub struct Attachment {
    pub name: String,
    pub bytes: Vec<u8>,
    pub image: Arc<Image>,
    pub size: usize,
}

thread_local! {
    /// Pictures attached to the contribution draft, kept across section and tab
    /// switches just like the draft itself in `AppState`.
    static ATTACHMENTS: RefCell<Vec<Attachment>> = const { RefCell::new(Vec::new()) };
}

pub fn attachments() -> Vec<Attachment> {
    ATTACHMENTS.with(|held| held.borrow().clone())
}

pub fn local_image(uri: &str) -> Option<Arc<Image>> {
    let prefix = format!("{DRAFT_IMAGE_DIR}/");
    let name = uri.strip_prefix(&prefix)?;
    ATTACHMENTS.with(|held| {
        held.borrow()
            .iter()
            .find(|a| a.name == name)
            .map(|a| a.image.clone())
    })
}

pub fn detach(name: &str) {
    ATTACHMENTS.with(|held| held.borrow_mut().retain(|a| a.name != name));
}

pub fn clear_attachments() {
    ATTACHMENTS.with(|held| held.borrow_mut().clear());
}

fn image_format_for_kind(kind: &str) -> Option<ImageFormat> {
    match kind {
        "png" => Some(ImageFormat::Png),
        "jpg" => Some(ImageFormat::Jpeg),
        "gif" => Some(ImageFormat::Gif),
        "webp" => Some(ImageFormat::Webp),
        _ => None,
    }
}

/// Attach a picture from raw bytes (file read or clipboard image).
pub fn attach_bytes(file_name: &str, bytes: Vec<u8>) -> Result<Attachment, AttachProblem> {
    let kind = image_kind(&bytes).ok_or(AttachProblem::Type)?;
    let format = image_format_for_kind(kind).ok_or(AttachProblem::Type)?;
    if bytes.len() > MAX_IMAGE_BYTES {
        return Err(AttachProblem::Size);
    }
    ATTACHMENTS.with(|held| {
        let mut held = held.borrow_mut();
        if held.len() >= MAX_IMAGES {
            return Err(AttachProblem::Count);
        }
        let total: usize = held.iter().map(|a| a.size).sum();
        if total.saturating_add(bytes.len()) > MAX_IMAGES_TOTAL_BYTES {
            return Err(AttachProblem::Total);
        }
        let taken: HashSet<String> = held.iter().map(|a| a.name.clone()).collect();
        let name = image_name(file_name, kind, &taken);
        let size = bytes.len();
        let image = Arc::new(Image::from_bytes(format, bytes.clone()));
        let attachment = Attachment {
            name,
            bytes,
            image,
            size,
        };
        held.push(attachment.clone());
        Ok(attachment)
    })
}

/// Read a local file from disk and attach it.
pub fn attach_path(path: &Path) -> Result<Attachment, AttachProblem> {
    use std::io::Read;
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .and_then(|file| {
            file.take(MAX_IMAGE_BYTES as u64 + 1)
                .read_to_end(&mut bytes)
        })
        .map_err(|_| AttachProblem::Type)?;
    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("picture");
    attach_bytes(file_name, bytes)
}

/// Pictures to send with a submission: only those still referenced in `body`.
pub fn draft_images_for(body: &str) -> Vec<DraftImage> {
    ATTACHMENTS.with(|held| {
        held.borrow()
            .iter()
            .filter(|a| refers_to_image(body, &a.name))
            .map(|a| DraftImage {
                name: a.name.clone(),
                data: encode_base64(&a.bytes),
            })
            .collect()
    })
}

pub fn image_path(name: &str) -> String {
    format!("{DRAFT_IMAGE_DIR}/{name}")
}

pub fn image_markdown(name: &str) -> String {
    format!("![]({})", image_path(name))
}

pub fn file_size_label(bytes: usize) -> String {
    if bytes >= 1024 * 1024 {
        format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
    } else {
        format!("{} KB", ((bytes as f64 / 1024.0).round() as usize).max(1))
    }
}

/// Map common accented Latin letters to their ASCII base letter (matching
/// JS `.normalize("NFKD").replace(/[\u0300-\u036f]/g, "")`).
fn fold_latin_char(c: char) -> Option<char> {
    if ('\u{0300}'..='\u{036f}').contains(&c) {
        return None;
    }
    let folded = match c {
        'À'..='Å' | 'à'..='å' | 'Ā'..='Ą' | 'ā'..='ą' => 'a',
        'Ç' | 'ç' | 'Ć'..='Č' | 'ć'..='č' => 'c',
        'Ď' | 'ď' | 'Đ' | 'đ' => 'd',
        'È'..='Ë' | 'è'..='ë' | 'Ē'..='Ě' | 'ē'..='ě' => 'e',
        'Ĝ'..='Ģ' | 'ĝ'..='ģ' => 'g',
        'Ĥ'..='Ħ' | 'ĥ'..='ħ' => 'h',
        'Ì'..='Ï' | 'ì'..='ï' | 'Ĩ'..='Į' | 'ĩ'..='į' | 'İ' | 'ı' => 'i',
        'Ĵ' | 'ĵ' => 'j',
        'Ķ' | 'ķ' => 'k',
        'Ĺ'..='Ł' | 'ĺ'..='ł' => 'l',
        'Ñ' | 'ñ' | 'Ń'..='Ň' | 'ń'..='ň' => 'n',
        'Ò'..='Ö' | 'Ø' | 'ò'..='ö' | 'ø' | 'Ō'..='Ő' | 'ō'..='ő' => 'o',
        'Ŕ'..='Ř' | 'ŕ'..='ř' => 'r',
        'Ś'..='Š' | 'ś'..='š' | 'ß' => 's',
        'Ţ'..='Ŧ' | 'ţ'..='ŧ' => 't',
        'Ù'..='Ü' | 'ù'..='ü' | 'Ũ'..='Ų' | 'ũ'..='ų' => 'u',
        'Ŵ' | 'ŵ' => 'w',
        'Ý' | 'ý' | 'ÿ' | 'Ŷ' | 'ŷ' | 'Ÿ' => 'y',
        'Ź'..='Ž' | 'ź'..='ž' => 'z',
        other => other.to_ascii_lowercase(),
    };
    Some(folded)
}

/// Safe lowercase ASCII slug matching `faf_domain::state::guides`'s name rule,
/// unique among `taken`.
pub fn image_name(file_name: &str, extension: &str, taken: &HashSet<String>) -> String {
    let without_ext = match file_name.rfind('.') {
        Some(dot) => &file_name[..dot],
        None => file_name,
    };
    let mut slug = String::new();
    let mut last_hyphen = true;
    for ch in without_ext.chars() {
        let Some(c) = fold_latin_char(ch) else {
            continue;
        };
        if c.is_ascii_lowercase() || c.is_ascii_digit() {
            slug.push(c);
            last_hyphen = false;
        } else if !last_hyphen {
            slug.push('-');
            last_hyphen = true;
        }
    }
    let trimmed = slug.trim_matches('-');
    let capped: String = trimmed.chars().take(60).collect();
    let stem = capped.trim_end_matches('-');
    let stem = if stem.is_empty() { "picture" } else { stem };

    let mut candidate = format!("{stem}.{extension}");
    let mut suffix = 2usize;
    while taken.contains(&candidate) {
        candidate = format!("{stem}-{suffix}.{extension}");
        suffix += 1;
    }
    candidate
}

/// Remove every Markdown `![...](images/<name>)` and HTML `<img ... src="images/<name>" ...>`
/// reference to `name` from `body`.
pub fn without_image(body: &str, name: &str) -> String {
    let path = image_path(name);
    let step1 = strip_markdown_images(body, &path);
    strip_html_images(&step1, &path)
}

fn strip_trailing_inline_space_and_newline(text: &str, mut at: usize) -> usize {
    let bytes = text.as_bytes();
    while at < bytes.len() && matches!(bytes[at], b' ' | b'\t') {
        at += 1;
    }
    if at < bytes.len() && bytes[at] == b'\n' {
        at += 1;
    }
    at
}

fn strip_markdown_images(body: &str, path: &str) -> String {
    let mut out = String::with_capacity(body.len());
    let mut cursor = 0usize;
    let needle = format!("]({path})");
    while let Some(rel) = body[cursor..].find("![") {
        let start = cursor + rel;
        let after_open = start + 2;
        if let Some(close_bracket) = body[after_open..].find(']') {
            let bracket_pos = after_open + close_bracket;
            if body[bracket_pos..].starts_with(&needle) {
                out.push_str(&body[cursor..start]);
                let after = bracket_pos + needle.len();
                cursor = strip_trailing_inline_space_and_newline(body, after);
                continue;
            }
        }
        out.push_str(&body[cursor..after_open]);
        cursor = after_open;
    }
    out.push_str(&body[cursor..]);
    out
}

fn strip_html_images(body: &str, path: &str) -> String {
    let mut out = String::with_capacity(body.len());
    let mut cursor = 0usize;
    let dq = format!("src=\"{path}\"");
    let sq = format!("src='{path}'");
    while cursor < body.len() {
        let Some(rel) = body[cursor..].find('<') else {
            break;
        };
        let start = cursor + rel;
        let rest = &body[start..];
        let is_img_tag = rest.len() >= 5
            && rest[1..4].eq_ignore_ascii_case("img")
            && rest.as_bytes()[4].is_ascii_whitespace();
        if is_img_tag {
            if let Some(close) = rest.find('>') {
                let tag = &rest[..=close];
                let tag_lower = tag.to_ascii_lowercase();
                if tag_lower.contains(&dq.to_ascii_lowercase())
                    || tag_lower.contains(&sq.to_ascii_lowercase())
                {
                    out.push_str(&body[cursor..start]);
                    cursor = strip_trailing_inline_space_and_newline(body, start + close + 1);
                    continue;
                }
            }
        }
        out.push_str(&body[cursor..start + 1]);
        cursor = start + 1;
    }
    out.push_str(&body[cursor..]);
    out
}

/// Standard RFC 4648 base64 encoder (matching `base64::engine::general_purpose::STANDARD`
/// used by `faf_domain::state::guides::read_draft_images`).
pub fn encode_base64(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = chunk.get(1).copied().unwrap_or(0) as u32;
        let b2 = chunk.get(2).copied().unwrap_or(0) as u32;
        let triple = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((triple >> 18) & 0x3f) as usize] as char);
        out.push(TABLE[((triple >> 12) & 0x3f) as usize] as char);
        if chunk.len() > 1 {
            out.push(TABLE[((triple >> 6) & 0x3f) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(TABLE[(triple & 0x3f) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use faf_domain::state::guides::read_draft_images;

    #[test]
    fn toolbar_selection_arithmetic_matches_web_tests() {
        let wrapped = apply_action(
            "build fast",
            0,
            5,
            FormatAction::Wrap {
                before: "**",
                after: "**",
            },
        );
        assert_eq!(wrapped.value, "**build** fast");
        assert_eq!(&wrapped.value[wrapped.start..wrapped.end], "build");

        let empty_wrap = apply_action(
            "ab",
            1,
            1,
            FormatAction::Wrap {
                before: "`",
                after: "`",
            },
        );
        assert_eq!(empty_wrap.value, "a``b");
        assert_eq!((empty_wrap.start, empty_wrap.end), (2, 2));

        let single_line = apply_action("first\nsecond\nthird", 8, 8, FormatAction::Prefix("- "));
        assert_eq!(single_line.value, "first\n- second\nthird");

        let multi_line = apply_action("one\ntwo\nthree", 1, 5, FormatAction::Prefix("- "));
        assert_eq!(multi_line.value, "- one\n- two\nthree");

        let first_line = apply_action("only", 0, 0, FormatAction::Prefix("## "));
        assert_eq!(first_line.value, "## only");

        let numbered = apply_action("intro\none\ntwo\nthree", 7, 15, FormatAction::Numbered);
        assert_eq!(numbered.value, "intro\n1. one\n2. two\n3. three");
        assert_eq!(numbered.end, 15 + 9);

        let keys = apply_action("use alt + right click now", 4, 21, FormatAction::Keys);
        assert_eq!(keys.value, "use <kbd>alt</kbd>+<kbd>right click</kbd> now");
        assert_eq!(
            &keys.value[keys.start..keys.end],
            "<kbd>alt</kbd>+<kbd>right click</kbd>"
        );

        let empty_key = apply_action("ab", 1, 1, FormatAction::Keys);
        assert_eq!(empty_key.value, "a<kbd></kbd>b");
        assert_eq!((empty_key.start, empty_key.end), (6, 6));
    }

    #[test]
    fn faction_tabs_and_paragraph_breaks_match_web_tests() {
        let tabs = faction_tabs("Per faction");
        assert!(tabs.starts_with("## Per faction{.tabset}\n\n### UEF\n\n"));
        assert!(tabs.contains("### Aeon"));
        assert!(tabs.contains("### Cybran"));
        assert!(tabs.contains("### Seraphim"));

        assert_eq!(paragraph_break("", true), "");
        assert_eq!(paragraph_break("A sentence.", true), "\n\n");
        assert_eq!(paragraph_break("A sentence.\n", true), "\n");
        assert_eq!(paragraph_break("A sentence.\n\n", true), "");
        assert_eq!(paragraph_break("Next.", false), "\n\n");
        assert_eq!(paragraph_break("\nNext.", false), "\n");
        assert_eq!(paragraph_break("\n\nNext.", false), "");
    }

    #[test]
    fn picture_line_parsing_and_editing_match_web_tests() {
        let text = "Before.\n\n![Rally point](images/rally.png){.align-right}\n\nAfter.";
        let caret = text.find("Rally").unwrap();
        let picture = picture_at(text, caret).expect("picture found");
        assert_eq!(picture.alt, "Rally point");
        assert_eq!(picture.src, "images/rally.png");
        assert_eq!(picture.align, Some(FigureAlign::Right));
        assert!(picture_at(text, 2).is_none());

        assert_eq!(
            with_picture(text, &picture, Some("The [rally] point"), Some(None)),
            "Before.\n\n![The rally point](images/rally.png)\n\nAfter."
        );
        assert_eq!(
            with_picture(text, &picture, None, Some(Some(FigureAlign::Center))),
            "Before.\n\n![Rally point](images/rally.png){.align-center}\n\nAfter."
        );
    }

    #[test]
    fn image_name_and_removal_match_web_and_domain_rules() {
        let empty = HashSet::new();
        assert_eq!(
            image_name("Screenshot 2026-10-06 at 14.02.png", "png", &empty),
            "screenshot-2026-10-06-at-14-02.png"
        );
        assert_eq!(
            image_name("Überblick Karte.JPG", "jpg", &empty),
            "uberblick-karte.jpg"
        );
        assert_eq!(
            image_name("../../catalogue.json", "png", &empty),
            "catalogue.png"
        );
        assert_eq!(image_name("карта.png", "png", &empty), "picture.png");
        assert_eq!(image_name(".png", "png", &empty), "picture.png");

        let taken: HashSet<String> = ["image.png", "image-2.png"]
            .into_iter()
            .map(str::to_owned)
            .collect();
        assert_eq!(image_name("image.png", "png", &taken), "image-3.png");
        assert_eq!(image_name("image.webp", "webp", &taken), "image.webp");

        let body = format!(
            "Intro.\n\n{}\n\nMore.\n\n![kept](images/other.png)",
            image_markdown("opening.png")
        );
        assert_eq!(
            without_image(&body, "opening.png"),
            "Intro.\n\n\nMore.\n\n![kept](images/other.png)"
        );
        assert!(refers_to_image(&body, "opening.png"));
        assert!(!refers_to_image(
            &without_image(&body, "opening.png"),
            "opening.png"
        ));

        let html = "Mass <img src=\"images/mass.png\" width=\"20\"/> and energy.";
        assert_eq!(without_image(html, "mass.png"), "Mass and energy.");

        let dots = "![a](images/a-b.png)";
        assert_eq!(without_image(dots, "a.b.png"), dots);
    }

    #[test]
    fn base64_and_attachment_round_trip_with_domain_validator() {
        clear_attachments();
        let png: Vec<u8> = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0, 1, 2, 3];
        let attached = attach_bytes("My Opening.PNG", png.clone()).expect("png accepted");
        assert_eq!(attached.name, "my-opening.png");
        assert_eq!(
            attach_bytes("bad.txt", b"not an image".to_vec()).err(),
            Some(AttachProblem::Type)
        );
        let body = format!("## Plan\n\n{}", image_markdown(&attached.name));
        let drafts = draft_images_for(&body);
        assert_eq!(drafts.len(), 1);
        let verified = read_draft_images(&body, &drafts).expect("domain accepts draft image");
        assert_eq!(verified.len(), 1);
        assert_eq!(verified[0].name, "my-opening.png");
        assert_eq!(verified[0].bytes, png);
        clear_attachments();
    }
}
