//! The keys of a tab strip, as the web's `SectionTabs`: Left and Right move to
//! the previous and next tab and wrap at the ends, Home and End go to the
//! first and last, Enter and Space choose the focused tab. Selection follows
//! focus, so the strip shows each tab the keys land on.

use gpui_kit::KeyDownEvent;

/// The tab a key press in a strip of `count` tabs moves to from `index`, or
/// `None` when the strip does not handle it (another key, a modifier held, an
/// empty strip). The caller focuses and selects the tab it returns and stops
/// the event there.
pub fn tab_key_target(event: &KeyDownEvent, index: usize, count: usize) -> Option<usize> {
    if event.keystroke.modifiers.modified() {
        return None;
    }
    key_target(event.keystroke.key.as_str(), index, count)
}

fn key_target(key: &str, index: usize, count: usize) -> Option<usize> {
    if count == 0 {
        return None;
    }
    let index = index.min(count - 1);
    match key {
        "left" => Some((index + count - 1) % count),
        "right" => Some((index + 1) % count),
        "home" => Some(0),
        "end" => Some(count - 1),
        "enter" | "space" => Some(index),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::key_target;

    #[test]
    fn arrows_wrap_and_ends_jump() {
        assert_eq!(key_target("left", 0, 3), Some(2));
        assert_eq!(key_target("right", 2, 3), Some(0));
        assert_eq!(key_target("right", 0, 3), Some(1));
        assert_eq!(key_target("home", 2, 3), Some(0));
        assert_eq!(key_target("end", 0, 3), Some(2));
        assert_eq!(key_target("enter", 1, 3), Some(1));
        assert_eq!(key_target("space", 1, 3), Some(1));
    }

    #[test]
    fn other_keys_and_empty_strips_are_left_alone() {
        assert_eq!(key_target("up", 1, 3), None);
        assert_eq!(key_target("a", 1, 3), None);
        assert_eq!(key_target("right", 0, 0), None);
        assert_eq!(key_target("left", 0, 1), Some(0));
    }
}
