use std::collections::BTreeSet;

use crate::format::{format_display_text, format_text};
use crate::state::{AppState, ClipboardSnapshot, HistoryItem, PinState, TabKind};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FilteredEntry {
    pub index: usize,
    pub display_text: String,
    pub pinned: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SaveOutcome {
    EmptyIgnored,
    Created(usize),
    Updated(usize),
}

pub fn push_clipboard_entry(
    state: &mut AppState,
    text: String,
    original: Option<ClipboardSnapshot>,
) {
    if text.is_empty() {
        return;
    }
    state.history.push(HistoryItem::captured(text, original));
    let limit = state.config.history_limit.max(1);
    if state.history.len() > limit {
        let excess = state.history.len() - limit;
        state.history.drain(0..excess);
    }
}

/// Resolves 1-based positive (`1..=N`) or negative (`-1` = latest, `-2` = second latest) index
/// into a 0-based `usize`.
pub fn resolve_signed_index(len: usize, signed_index: isize) -> Option<usize> {
    if len == 0 || signed_index == 0 {
        return None;
    }
    if signed_index > 0 {
        let idx = (signed_index - 1) as usize;
        (idx < len).then_some(idx)
    } else {
        let offset = signed_index.unsigned_abs();
        (offset <= len).then(|| len - offset)
    }
}

pub fn filter_items(state: &AppState, tab: TabKind, query: &str) -> Vec<FilteredEntry> {
    let query_lower = query.to_lowercase();
    let mut entries = Vec::new();

    match tab {
        TabKind::History => {
            for (index, item) in state.history.iter().enumerate() {
                if query_lower.is_empty() || item.text.to_lowercase().contains(&query_lower) {
                    entries.push(FilteredEntry {
                        index,
                        display_text: truncate_caption(&item.text, item.pinned),
                        pinned: item.pinned,
                    });
                }
            }
        }
        TabKind::Saved => {
            for (index, text) in state.saved.iter().enumerate() {
                if query_lower.is_empty() || text.to_lowercase().contains(&query_lower) {
                    entries.push(FilteredEntry {
                        index,
                        display_text: truncate_caption(text, false),
                        pinned: false,
                    });
                }
            }
        }
    }

    entries
}

pub fn truncate_caption(text: &str, pinned: bool) -> String {
    let formatted = format_display_text(text);
    let prefixed = if pinned {
        format!("📌 {formatted}")
    } else {
        formatted
    };
    let mut chars = prefixed.chars();
    let head: String = chars.by_ref().take(100).collect();
    if chars.next().is_some() {
        format!("{head}...")
    } else {
        head
    }
}

pub fn viewer_text(state: &AppState, tab: TabKind, selected: &[usize]) -> String {
    let valid = normalized_indices(selected, state.tab_len(tab));
    if valid.is_empty() {
        return String::new();
    }
    if valid.len() == 1 {
        return state
            .item_text(tab, valid[0])
            .unwrap_or_default()
            .to_string();
    }
    valid
        .into_iter()
        .filter_map(|idx| state.item_text(tab, idx))
        .collect::<Vec<_>>()
        .join("\r\n")
}

pub fn delete_selected(state: &mut AppState, tab: TabKind, selected: &[usize]) -> bool {
    let valid = normalized_indices(selected, state.tab_len(tab));
    if valid.is_empty() {
        return false;
    }
    for idx in valid.into_iter().rev() {
        match tab {
            TabKind::History => {
                state.history.remove(idx);
            }
            TabKind::Saved => {
                state.saved.remove(idx);
            }
        }
    }
    true
}

pub fn clear_tab(state: &mut AppState, tab: TabKind) {
    match tab {
        TabKind::History => state.history.retain(|item| item.pinned),
        TabKind::Saved => state.saved.clear(),
    }
}

pub fn save_content(
    state: &mut AppState,
    tab: TabKind,
    selected: &[usize],
    new_text: String,
) -> SaveOutcome {
    let valid = normalized_indices(selected, state.tab_len(tab));
    if valid.len() == 1 {
        let idx = valid[0];
        match tab {
            TabKind::History => {
                state.history[idx].text = new_text;
                state.history[idx].original = None;
            }
            TabKind::Saved => {
                state.saved[idx] = new_text;
            }
        }
        return SaveOutcome::Updated(idx);
    }

    if new_text.trim().is_empty() {
        return SaveOutcome::EmptyIgnored;
    }

    let new_idx = match tab {
        TabKind::History => {
            state.history.push(HistoryItem::plain(new_text));
            state.history.len() - 1
        }
        TabKind::Saved => {
            state.saved.push(new_text);
            state.saved.len() - 1
        }
    };
    SaveOutcome::Created(new_idx)
}

pub fn split_to_lines(state: &mut AppState, selected: &[usize]) -> Vec<usize> {
    let valid = normalized_indices(selected, state.history.len());
    let texts: Vec<String> = valid
        .into_iter()
        .map(|i| state.history[i].text.clone())
        .collect();

    let mut added = Vec::new();
    for text in texts {
        for line in text.lines() {
            let trimmed = line.trim();
            if !trimmed.is_empty() {
                state.history.push(HistoryItem::plain(trimmed.to_string()));
                added.push(state.history.len() - 1);
            }
        }
    }
    added
}

pub fn duplicate_to_history(
    state: &mut AppState,
    selected: &[usize],
    apply_format: bool,
) -> Vec<usize> {
    let valid = normalized_indices(selected, state.history.len());
    let fmt = state.config.current_format();
    let clones: Vec<HistoryItem> = valid
        .into_iter()
        .map(|i| {
            let src = &state.history[i];
            let text = if apply_format {
                format_text(&src.text, &fmt)
            } else {
                src.text.clone()
            };
            HistoryItem {
                text,
                original: src.original.clone(),
                pinned: false,
            }
        })
        .collect();

    let mut added = Vec::with_capacity(clones.len());
    for item in clones {
        state.history.push(item);
        added.push(state.history.len() - 1);
    }
    added
}

pub fn replace_with_format(state: &mut AppState, selected: &[usize]) -> bool {
    let valid = normalized_indices(selected, state.history.len());
    if valid.is_empty() {
        return false;
    }
    let fmt = state.config.current_format();
    for idx in valid {
        let formatted = format_text(&state.history[idx].text, &fmt);
        state.history[idx].text = formatted;
        state.history[idx].original = None;
    }
    true
}

pub fn copy_to_other_tab(state: &mut AppState, from_tab: TabKind, selected: &[usize]) -> usize {
    let valid = normalized_indices(selected, state.tab_len(from_tab));
    if valid.is_empty() {
        return 0;
    }
    let texts: Vec<String> = valid
        .into_iter()
        .filter_map(|i| state.item_text(from_tab, i).map(String::from))
        .collect();
    let count = texts.len();

    match from_tab {
        TabKind::History => state.saved.extend(texts),
        TabKind::Saved => {
            for text in texts {
                state.history.push(HistoryItem::plain(text));
            }
        }
    }
    count
}

pub fn move_selected(
    state: &mut AppState,
    tab: TabKind,
    selected: &[usize],
    delta: isize,
) -> Vec<usize> {
    let len = state.tab_len(tab);
    let valid = normalized_indices(selected, len);
    if valid.is_empty() || delta == 0 {
        return valid;
    }

    match tab {
        TabKind::History => move_slice_items(&mut state.history, &valid, delta),
        TabKind::Saved => move_slice_items(&mut state.saved, &valid, delta),
    }
}

fn move_slice_items<T>(items: &mut [T], sorted_selected: &[usize], delta: isize) -> Vec<usize> {
    let len = items.len();
    let mut selected_flags = vec![false; len];
    for &idx in sorted_selected {
        selected_flags[idx] = true;
    }

    if delta < 0 {
        for idx in 1..len {
            if selected_flags[idx] && !selected_flags[idx - 1] {
                items.swap(idx, idx - 1);
                selected_flags.swap(idx, idx - 1);
            }
        }
    } else {
        for idx in (0..len.saturating_sub(1)).rev() {
            if selected_flags[idx] && !selected_flags[idx + 1] {
                items.swap(idx, idx + 1);
                selected_flags.swap(idx, idx + 1);
            }
        }
    }

    selected_flags
        .into_iter()
        .enumerate()
        .filter_map(|(idx, flag)| flag.then_some(idx))
        .collect()
}

pub fn move_to_top(state: &mut AppState, tab: TabKind, selected: &[usize]) -> Vec<usize> {
    let len = state.tab_len(tab);
    let valid = normalized_indices(selected, len);
    if valid.is_empty() {
        return Vec::new();
    }
    let set: BTreeSet<usize> = valid.iter().copied().collect();
    let count = set.len();

    match tab {
        TabKind::History => reorder_to_front(&mut state.history, &set),
        TabKind::Saved => reorder_to_front(&mut state.saved, &set),
    }
    (0..count).collect()
}

fn reorder_to_front<T>(items: &mut Vec<T>, selected: &BTreeSet<usize>) {
    let mut front = Vec::with_capacity(selected.len());
    let mut rest = Vec::with_capacity(items.len() - selected.len());
    for (idx, item) in items.drain(..).enumerate() {
        if selected.contains(&idx) {
            front.push(item);
        } else {
            rest.push(item);
        }
    }
    items.extend(front);
    items.extend(rest);
}

pub fn move_to_bottom(state: &mut AppState, tab: TabKind, selected: &[usize]) -> Vec<usize> {
    let len = state.tab_len(tab);
    let valid = normalized_indices(selected, len);
    if valid.is_empty() {
        return Vec::new();
    }
    let set: BTreeSet<usize> = valid.iter().copied().collect();
    let count = set.len();

    match tab {
        TabKind::History => reorder_to_back(&mut state.history, &set),
        TabKind::Saved => reorder_to_back(&mut state.saved, &set),
    }
    (len - count..len).collect()
}

fn reorder_to_back<T>(items: &mut Vec<T>, selected: &BTreeSet<usize>) {
    let mut back = Vec::with_capacity(selected.len());
    let mut rest = Vec::with_capacity(items.len() - selected.len());
    for (idx, item) in items.drain(..).enumerate() {
        if selected.contains(&idx) {
            back.push(item);
        } else {
            rest.push(item);
        }
    }
    items.extend(rest);
    items.extend(back);
}

pub fn reverse_selected(state: &mut AppState, tab: TabKind, selected: &[usize]) -> Vec<usize> {
    let valid = normalized_indices(selected, state.tab_len(tab));
    if valid.len() < 2 {
        return valid;
    }
    let half = valid.len() / 2;
    for i in 0..half {
        let a = valid[i];
        let b = valid[valid.len() - 1 - i];
        match tab {
            TabKind::History => state.history.swap(a, b),
            TabKind::Saved => state.saved.swap(a, b),
        }
    }
    valid
}

pub fn get_pin_state(state: &AppState, selected: &[usize]) -> PinState {
    let valid = normalized_indices(selected, state.history.len());
    if valid.is_empty() {
        return PinState::None;
    }
    let mut pinned = 0usize;
    let mut unpinned = 0usize;
    for idx in valid {
        if state.history[idx].pinned {
            pinned += 1;
        } else {
            unpinned += 1;
        }
    }
    match (pinned > 0, unpinned > 0) {
        (true, true) => PinState::Mixed,
        (true, false) => PinState::Pinned,
        (false, true) => PinState::Unpinned,
        (false, false) => PinState::None,
    }
}

pub fn set_pin_state(state: &mut AppState, selected: &[usize], pinned: bool) -> bool {
    let valid = normalized_indices(selected, state.history.len());
    if valid.is_empty() {
        return false;
    }
    for idx in valid {
        state.history[idx].pinned = pinned;
    }
    true
}

pub fn delete_others(state: &mut AppState, tab: TabKind, selected: &[usize]) -> Vec<usize> {
    let valid = normalized_indices(selected, state.tab_len(tab));
    if valid.is_empty() {
        return Vec::new();
    }
    let set: BTreeSet<usize> = valid.into_iter().collect();
    match tab {
        TabKind::History => {
            let mut idx = 0;
            state.history.retain(|_| {
                let keep = set.contains(&idx);
                idx += 1;
                keep
            });
        }
        TabKind::Saved => {
            let mut idx = 0;
            state.saved.retain(|_| {
                let keep = set.contains(&idx);
                idx += 1;
                keep
            });
        }
    }
    (0..set.len()).collect()
}

pub fn toggle_select_pinned(
    state: &AppState,
    visible_indices: &[usize],
    current_selected: &[usize],
) -> Vec<usize> {
    let pinned: Vec<usize> = visible_indices
        .iter()
        .copied()
        .filter(|&idx| state.history.get(idx).is_some_and(|item| item.pinned))
        .collect();
    if pinned.is_empty() {
        return Vec::new();
    }

    let current_set: BTreeSet<usize> = current_selected.iter().copied().collect();
    let all_pinned_selected = pinned.iter().all(|idx| current_set.contains(idx));
    if all_pinned_selected {
        Vec::new()
    } else {
        pinned
    }
}

pub fn normalized_indices(indices: &[usize], len: usize) -> Vec<usize> {
    let set: BTreeSet<usize> = indices.iter().copied().filter(|&i| i < len).collect();
    set.into_iter().collect()
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    fn sample_state() -> AppState {
        let mut s = AppState::new(PathBuf::from("data"));
        s.history = vec![
            HistoryItem::plain("one".into()),
            HistoryItem::plain("two".into()),
            HistoryItem::plain("three".into()),
            HistoryItem::plain("four".into()),
        ];
        s.saved = vec!["alpha".into(), "beta".into()];
        s
    }

    #[test]
    fn resolve_positive_and_negative_indices() {
        assert_eq!(resolve_signed_index(4, -1), Some(3));
        assert_eq!(resolve_signed_index(4, -4), Some(0));
        assert_eq!(resolve_signed_index(4, -5), None);
        assert_eq!(resolve_signed_index(4, 1), Some(0));
        assert_eq!(resolve_signed_index(4, 4), Some(3));
        assert_eq!(resolve_signed_index(4, 5), None);
        assert_eq!(resolve_signed_index(0, -1), None);
    }

    #[test]
    fn push_enforces_history_limit() {
        let mut s = AppState::new(PathBuf::from("data"));
        s.config.history_limit = 2;
        push_clipboard_entry(&mut s, "a".into(), None);
        push_clipboard_entry(&mut s, "b".into(), None);
        push_clipboard_entry(&mut s, "c".into(), None);
        let texts: Vec<&str> = s.history.iter().map(|i| i.text.as_str()).collect();
        assert_eq!(texts, vec!["b", "c"]);
    }

    #[test]
    fn clear_history_keeps_pinned_only() {
        let mut s = sample_state();
        set_pin_state(&mut s, &[1, 3], true);
        assert_eq!(get_pin_state(&s, &[1, 3]), PinState::Pinned);
        assert_eq!(get_pin_state(&s, &[0, 1]), PinState::Mixed);

        clear_tab(&mut s, TabKind::History);
        let texts: Vec<&str> = s.history.iter().map(|i| i.text.as_str()).collect();
        assert_eq!(texts, vec!["two", "four"]);
    }

    #[test]
    fn move_up_down_top_bottom_and_reverse() {
        let mut s = sample_state();
        let next = move_selected(&mut s, TabKind::History, &[1, 3], -1);
        assert_eq!(next, vec![0, 2]);
        let texts: Vec<&str> = s.history.iter().map(|i| i.text.as_str()).collect();
        assert_eq!(texts, vec!["two", "one", "four", "three"]);

        // Boundary saturation when index 0 is selected and moving up
        let next = move_selected(&mut s, TabKind::History, &[0, 2], -1);
        assert_eq!(next, vec![0, 1]);
        let texts: Vec<&str> = s.history.iter().map(|i| i.text.as_str()).collect();
        assert_eq!(texts, vec!["two", "four", "one", "three"]);

        let bottom = move_to_bottom(&mut s, TabKind::History, &[0, 1]);
        assert_eq!(bottom, vec![2, 3]);
        let texts: Vec<&str> = s.history.iter().map(|i| i.text.as_str()).collect();
        assert_eq!(texts, vec!["one", "three", "two", "four"]);

        let top = move_to_top(&mut s, TabKind::History, &[1, 3]);
        assert_eq!(top, vec![0, 1]);
        let texts: Vec<&str> = s.history.iter().map(|i| i.text.as_str()).collect();
        assert_eq!(texts, vec!["three", "four", "one", "two"]);

        let rev = reverse_selected(&mut s, TabKind::History, &[0, 2, 3]);
        assert_eq!(rev, vec![0, 2, 3]);
        let texts: Vec<&str> = s.history.iter().map(|i| i.text.as_str()).collect();
        assert_eq!(texts, vec!["two", "four", "one", "three"]);
    }

    #[test]
    fn save_content_updates_single_and_creates_when_none_or_multi() {
        let mut s = sample_state();
        assert_eq!(
            save_content(&mut s, TabKind::History, &[1], "TWO".into()),
            SaveOutcome::Updated(1)
        );
        assert_eq!(s.history[1].text, "TWO");

        assert_eq!(
            save_content(&mut s, TabKind::History, &[], "   ".into()),
            SaveOutcome::EmptyIgnored
        );
        assert_eq!(
            save_content(&mut s, TabKind::History, &[0, 1], "merged".into()),
            SaveOutcome::Created(4)
        );
        assert_eq!(s.history[4].text, "merged");
    }

    #[test]
    fn split_delete_others_and_tab_copy() {
        let mut s = sample_state();
        s.history[0].text = "  a \r\n\r\n b  ".into();
        let added = split_to_lines(&mut s, &[0]);
        assert_eq!(added, vec![4, 5]);
        assert_eq!(s.history[4].text, "a");
        assert_eq!(s.history[5].text, "b");

        let copied = copy_to_other_tab(&mut s, TabKind::History, &[4, 5]);
        assert_eq!(copied, 2);
        assert_eq!(s.saved, vec!["alpha", "beta", "a", "b"]);

        let kept = delete_others(&mut s, TabKind::Saved, &[1, 3]);
        assert_eq!(kept, vec![0, 1]);
        assert_eq!(s.saved, vec!["beta", "b"]);
    }

    #[test]
    fn filter_and_toggle_select_pinned() {
        let mut s = sample_state();
        set_pin_state(&mut s, &[0, 2], true);

        let filtered = filter_items(&s, TabKind::History, "O");
        let idxs: Vec<usize> = filtered.iter().map(|e| e.index).collect();
        assert_eq!(idxs, vec![0, 1, 3]);
        assert!(filtered[0].display_text.starts_with("📌 "));

        let visible = vec![0, 1, 2, 3];
        assert_eq!(toggle_select_pinned(&s, &visible, &[1]), vec![0, 2]);
        assert_eq!(
            toggle_select_pinned(&s, &visible, &[0, 2]),
            Vec::<usize>::new()
        );
    }

    #[test]
    fn duplicate_replace_format_delete_and_viewer() {
        let mut s = sample_state();
        s.history[0].text = "Xin chào Việt Nam!".into();
        s.history[0].original = Some(ClipboardSnapshot {
            formats: vec![(13, vec![1, 2, 3, 4])],
        });

        let dup_idx = duplicate_to_history(&mut s, &[0], true);
        assert_eq!(dup_idx, vec![4]);
        assert_eq!(s.history[4].text, "XinChaoVietNam");
        assert!(s.history[4].original.is_some());

        assert!(replace_with_format(&mut s, &[0]));
        assert_eq!(s.history[0].text, "XinChaoVietNam");
        assert!(s.history[0].original.is_none());

        assert_eq!(viewer_text(&s, TabKind::History, &[1, 2]), "two\r\nthree");

        assert!(delete_selected(&mut s, TabKind::History, &[1, 3]));
        assert_eq!(s.history.len(), 3);
    }
}
