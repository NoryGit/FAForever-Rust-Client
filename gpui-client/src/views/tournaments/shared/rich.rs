use std::ops::Range;
use std::rc::Rc;

use gpui_kit::*;

use crate::theme::Tokens;

pub type LinkAction = Rc<dyn Fn(usize, &mut Window, &mut App)>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mark {
    Strong,
    Link,
}

/// Find the next complete `**strong**` or `[link]` on a single line.
fn marked(source: &str) -> Option<(Range<usize>, &str, Mark)> {
    for (start, char) in source.char_indices() {
        let (open, close, mark) = match char {
            '*' if source[start..].starts_with("**") => (2, "**", Mark::Strong),
            '[' => (1, "]", Mark::Link),
            _ => continue,
        };
        let rest = &source[start + open..];
        let line = rest.split(['\n', '\r', '\u{2028}', '\u{2029}']).next()?;
        let Some(first) = line.chars().next() else {
            continue;
        };
        if let Some(end) = line[first.len_utf8()..].find(close) {
            let end = end + first.len_utf8();
            return Some((start..start + open + end + close.len(), &line[..end], mark));
        }
    }
    None
}

/// Display the catalogue's two inline marks with native wrapping.
/// The link callback receives the link's index in the translated sentence.
pub fn rich_line(
    id: impl Into<ElementId>,
    source: &str,
    colors: &Tokens,
    on_link: Option<LinkAction>,
) -> InteractiveText {
    let mut rest = source;
    let mut text = String::with_capacity(source.len());
    let mut highlights = Vec::new();
    let mut links = Vec::new();
    while let Some((marked, content, mark)) = marked(rest) {
        text.push_str(&rest[..marked.start]);
        let start = text.len();
        text.push_str(content);
        let range = start..text.len();
        match mark {
            Mark::Strong => highlights.push((
                range,
                HighlightStyle {
                    font_weight: Some(FontWeight::BOLD),
                    ..Default::default()
                },
            )),
            Mark::Link => {
                links.push(range.clone());
                highlights.push((
                    range,
                    HighlightStyle {
                        color: Some(colors.accent),
                        underline: Some(UnderlineStyle {
                            color: Some(colors.accent),
                            thickness: px(1.),
                            wavy: false,
                        }),
                        ..Default::default()
                    },
                ));
            }
        }
        rest = &rest[marked.end..];
    }
    text.push_str(rest);
    let rich = InteractiveText::new(id, StyledText::new(text).with_highlights(highlights));
    match on_link {
        Some(run) => rich.on_click(links, move |which, window, cx| run(which, window, cx)),
        None => rich,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::rust_2021::test;

    #[test]
    fn translated_marks_keep_unicode_and_leave_unmatched_text() {
        let input = "Évaluer **déjà** et [jouer]";
        let (range, content, mark) = marked(input).unwrap();
        assert_eq!(&input[..range.start], "Évaluer ");
        assert_eq!((content, mark), ("déjà", Mark::Strong));
        let (_, content, mark) = marked(&input[range.end..]).unwrap();
        assert_eq!((content, mark), ("jouer", Mark::Link));
        assert!(marked("See [unfinished or **unfinished").is_none());
        assert!(marked("**Across\nlines**").is_none());
    }
}
