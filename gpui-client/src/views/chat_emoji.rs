//! Curated chat emoji catalog, ranked search, and keyboard grid stepping,
//! ported from `ui/src/features/chat/messages/emoji.ts`.

use std::sync::LazyLock;

const EMOJI_CATALOG: &str = include_str!("../../../ui/src/features/chat/messages/emoji.ts");

/// Tiles per row in the picker grid. Layout and arrow-key stepping share this.
pub(super) const EMOJI_COLUMNS: usize = 8;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct EmojiEntry {
    pub ch: &'static str,
    pub name: &'static str,
    pub keywords: Vec<&'static str>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct EmojiGroup {
    pub id: &'static str,
    pub label: &'static str,
    pub emoji: Vec<EmojiEntry>,
}

fn quoted_literals(input: &str) -> impl Iterator<Item = &str> {
    input.split('"').skip(1).step_by(2)
}

static EMOJI_GROUPS: LazyLock<Vec<EmojiGroup>> = LazyLock::new(|| {
    let Some((_, rest)) = EMOJI_CATALOG.split_once("export const EMOJI_GROUPS") else {
        return Vec::new();
    };
    let Some((block, _)) = rest.split_once("] as const;") else {
        return Vec::new();
    };
    let mut groups: Vec<EmojiGroup> = Vec::new();
    let mut current_id: Option<&'static str> = None;
    let mut current_label: Option<&'static str> = None;
    let mut current_entries: Vec<EmojiEntry> = Vec::new();

    for line in block.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("id:") {
            if let (Some(id), Some(label)) = (current_id.take(), current_label.take()) {
                groups.push(EmojiGroup {
                    id,
                    label,
                    emoji: std::mem::take(&mut current_entries),
                });
            }
            current_id = quoted_literals(rest).next();
        } else if let Some(rest) = trimmed.strip_prefix("label:") {
            current_label = quoted_literals(rest).next();
        } else if let Some(rest) = trimmed.strip_prefix("entry(") {
            let mut fields = quoted_literals(rest);
            if let (Some(ch), Some(name)) = (fields.next(), fields.next()) {
                current_entries.push(EmojiEntry {
                    ch,
                    name,
                    keywords: fields.collect(),
                });
            }
        }
    }
    if let (Some(id), Some(label)) = (current_id, current_label) {
        groups.push(EmojiGroup {
            id,
            label,
            emoji: current_entries,
        });
    }
    groups
});

static ALL_EMOJI: LazyLock<Vec<&'static EmojiEntry>> = LazyLock::new(|| {
    EMOJI_GROUPS
        .iter()
        .flat_map(|group| group.emoji.iter())
        .collect()
});

pub(super) fn emoji_groups() -> &'static [EmojiGroup] {
    &EMOJI_GROUPS
}

#[cfg(test)]
pub(super) fn all_emoji() -> &'static [&'static EmojiEntry] {
    &ALL_EMOJI
}

/// The flat index each group starts at in the unfiltered list.
pub(super) fn group_offsets() -> Vec<usize> {
    let mut offsets = Vec::with_capacity(EMOJI_GROUPS.len());
    let mut running = 0;
    for group in EMOJI_GROUPS.iter() {
        offsets.push(running);
        running += group.emoji.len();
    }
    offsets
}

/// Emoji matching `query`, prefix matches before substring matches, preserving
/// curated group order within each rank. Never matches on the glyph itself.
pub(super) fn search_emoji(query: &str) -> Vec<&'static EmojiEntry> {
    let needle = query.trim().to_lowercase();
    if needle.is_empty() {
        return ALL_EMOJI.clone();
    }

    let mut scored: Vec<(u8, usize, &'static EmojiEntry)> = Vec::new();
    let mut order = 0usize;
    for group in EMOJI_GROUPS.iter() {
        for item in &group.emoji {
            let mut rank = u8::MAX;
            for term in std::iter::once(item.name).chain(item.keywords.iter().copied()) {
                let lowered = term.to_lowercase();
                if lowered.starts_with(&needle) {
                    rank = 0;
                } else if lowered.contains(&needle) {
                    rank = rank.min(1);
                }
            }
            if rank < u8::MAX {
                scored.push((rank, order, item));
                order += 1;
            }
        }
    }

    scored.sort_by_key(|&(rank, index, _)| (rank, index));
    scored.into_iter().map(|(_, _, item)| item).collect()
}

/// Where the selection lands after an arrow key, clamping at both ends.
pub(super) fn step_selection(current: usize, key: &str, total: usize) -> usize {
    if total == 0 {
        return 0;
    }
    let step: isize = match key {
        "right" | "ArrowRight" => 1,
        "left" | "ArrowLeft" => -1,
        "down" | "ArrowDown" => EMOJI_COLUMNS as isize,
        "up" | "ArrowUp" => -(EMOJI_COLUMNS as isize),
        _ => return current.min(total - 1),
    };
    let max = (total - 1) as isize;
    (current as isize + step).clamp(0, max) as usize
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;

    #[test]
    fn emoji_set_has_no_duplicates_and_non_empty_groups_and_names() {
        let groups = emoji_groups();
        assert_eq!(
            groups.iter().map(|group| group.label).collect::<Vec<_>>(),
            [
                "chat.emoji.group.faces",
                "chat.emoji.group.gestures",
                "chat.emoji.group.game",
                "chat.emoji.group.symbols",
            ]
        );
        assert!(groups.iter().all(|g| !g.emoji.is_empty()));
        let all = all_emoji();
        assert!(!all.is_empty());
        assert!(all.iter().all(|e| !e.name.trim().is_empty()));
        let unique: HashSet<_> = all.iter().map(|e| e.ch).collect();
        assert_eq!(unique.len(), all.len());
    }

    #[test]
    fn searching_matches_names_keywords_and_ranks_prefixes_first() {
        assert_eq!(search_emoji("").len(), all_emoji().len());
        assert_eq!(search_emoji("   ").len(), all_emoji().len());

        assert!(search_emoji("thumbs up").iter().any(|e| e.ch == "👍"));
        assert!(search_emoji("lol").iter().any(|e| e.ch == "😂"));
        assert!(search_emoji("gg").iter().any(|e| e.ch == "🤝"));
        assert!(search_emoji("nuke").iter().any(|e| e.ch == "💥"));
        assert!(search_emoji("  ROCKET ").iter().any(|e| e.ch == "🚀"));

        let results = search_emoji("ok");
        let thumbs_up = results.iter().position(|e| e.ch == "👍").unwrap();
        let eyes = results.iter().position(|e| e.ch == "👀").unwrap();
        assert!(thumbs_up < eyes);

        assert!(search_emoji("zzzzzz-not-an-emoji").is_empty());
        assert!(search_emoji("👍").is_empty());
    }

    #[test]
    fn keyboard_selection_steps_and_clamps() {
        assert_eq!(step_selection(10, "right", 50), 11);
        assert_eq!(step_selection(10, "left", 50), 9);
        assert_eq!(step_selection(10, "down", 50), 10 + EMOJI_COLUMNS);
        assert_eq!(step_selection(10, "up", 50), 10 - EMOJI_COLUMNS);

        assert_eq!(step_selection(0, "left", 50), 0);
        assert_eq!(step_selection(2, "up", 50), 0);
        assert_eq!(step_selection(49, "right", 50), 49);
        assert_eq!(step_selection(45, "down", 50), 49);

        assert_eq!(step_selection(40, "unknown", 5), 4);
        assert_eq!(step_selection(3, "right", 0), 0);
        assert_eq!(step_selection(0, "down", 0), 0);
    }

    #[test]
    fn group_offsets_align_with_flat_list() {
        let offsets = group_offsets();
        assert_eq!(offsets[0], 0);
        let all = all_emoji();
        for (index, group) in emoji_groups().iter().enumerate() {
            assert_eq!(all[offsets[index]].ch, group.emoji[0].ch);
        }
    }
}
