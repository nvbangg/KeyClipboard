use std::cell::RefCell;
use std::collections::BTreeSet;
use std::rc::Rc;
use std::time::Duration;

use slint::{
    CloseRequestResponse, ComponentHandle, ModelRc, SharedString, Timer, TimerMode, VecModel,
};

use crate::actions::{self, SaveOutcome};
use crate::paste::{PasteJob, PastePayload, PasteSeparator};
use crate::state::{FormatMode, PinState, TabKind};
use crate::ui::app_ui::{
    AppController, ConfirmAction, show_confirm_dialog, show_info_dialog, show_toast,
};
use crate::ui::hwnd_from_slint_window;
use crate::win32::system;
use crate::{ClipRow, ClipboardWindow};

const CLIPBOARD_HELP_TEXT: &str = "\
CLIPBOARD HISTORY USAGE GUIDE

• Double-click / Enter: Paste selected items
• Shift+Enter: Paste format (History only)
• Ctrl+Enter: Paste original (History only)
• Shift+Click: Select a range of items
• Ctrl+Click: Select multiple non-consecutive items
• Ctrl+A: Select all items in the list

• Delete: Delete selected item(s)
• Alt+Up/Down: Move selected items up/down in the list
• Click column header to sort
• Ctrl+Tab: Switch between open tabs
• Ctrl+S: Save the current content being edited
• Right-click: Show context menu with more options";

pub struct ClipboardUiState {
    window: Option<ClipboardWindow>,
    visible: bool,
    active_tab: TabKind,
    search_query: String,
    sort_ascending: bool,
    visible_indices: Vec<usize>,
    selected_indices: Vec<usize>,
    anchor_row: Option<usize>,
    focused_row: Option<usize>,
    focus_timer: Timer,
}

impl Default for ClipboardUiState {
    fn default() -> Self {
        Self {
            window: None,
            visible: false,
            active_tab: TabKind::History,
            search_query: String::new(),
            sort_ascending: true,
            visible_indices: Vec::new(),
            selected_indices: Vec::new(),
            anchor_row: None,
            focused_row: None,
            focus_timer: Timer::default(),
        }
    }
}

pub fn hide_clipboard(ctrl: &mut AppController) {
    ctrl.clipboard_ui.focus_timer.stop();
    ctrl.clipboard_ui.visible = false;
    if let Some(win) = &ctrl.clipboard_ui.window {
        let _ = win.hide();
    }
}

pub fn refresh_if_visible(ctrl: &mut AppController) {
    if !ctrl.clipboard_ui.visible {
        return;
    }
    sync_clipboard_view(ctrl, false);
}

pub fn show_clipboard(ctrl: &Rc<RefCell<AppController>>, prefer_saved: bool) {
    let win = {
        let mut c = ctrl.borrow_mut();
        c.reload_saved_items();
        if c.state.history.is_empty() && c.state.saved.is_empty() {
            drop(c);
            show_toast(ctrl, "History empty", 1300);
            return;
        }

        let target_tab = if prefer_saved && !c.state.saved.is_empty() {
            TabKind::Saved
        } else if !c.state.history.is_empty() {
            TabKind::History
        } else {
            TabKind::Saved
        };

        c.clipboard_ui.active_tab = target_tab;
        c.clipboard_ui.search_query.clear();
        c.clipboard_ui.sort_ascending = true;

        let win = match &c.clipboard_ui.window {
            Some(existing) => existing.clone_strong(),
            None => {
                let Ok(w) = create_clipboard_window(ctrl) else {
                    return;
                };
                c.clipboard_ui.window = Some(w.clone_strong());
                w
            }
        };

        win.set_active_tab(if target_tab == TabKind::Saved { 1 } else { 0 });
        win.set_search_text(SharedString::new());
        c.clipboard_ui.visible = true;
        select_last_item_internal(&mut c);
        sync_clipboard_view(&mut c, true);
        win
    };

    let _ = win.show();
    if let Some(hwnd) = hwnd_from_slint_window(win.window()) {
        system::apply_window_style(hwnd, true, false, true);
    }

    // Activate and focus the list shortly after showing (matching AHK's smooth focus handoff)
    let weak = win.as_weak();
    let initial_focus_row = ctrl.borrow().clipboard_ui.focused_row.map(|r| r as i32);
    ctrl.borrow_mut().clipboard_ui.focus_timer.start(
        TimerMode::SingleShot,
        Duration::from_millis(80),
        move || {
            if let Some(w) = weak.upgrade() {
                if let Some(hwnd) = hwnd_from_slint_window(w.window()) {
                    system::apply_window_style(hwnd, true, false, false);
                    system::activate_window(hwnd);
                }
                if let Some(row) = initial_focus_row {
                    w.invoke_scroll_to_row(row);
                }
                w.invoke_focus_list();
            }
        },
    );
}

fn create_clipboard_window(
    ctrl: &Rc<RefCell<AppController>>,
) -> Result<ClipboardWindow, slint::PlatformError> {
    let win = ClipboardWindow::new()?;

    {
        let ctrl_c = Rc::clone(ctrl);
        win.window().on_close_requested(move || {
            ctrl_c.borrow_mut().clipboard_ui.visible = false;
            CloseRequestResponse::HideWindow
        });
    }
    {
        let ctrl_c = Rc::clone(ctrl);
        win.on_close_requested(move || {
            hide_clipboard(&mut ctrl_c.borrow_mut());
        });
    }
    {
        let ctrl_c = Rc::clone(ctrl);
        win.on_tab_changed(move |tab_idx| {
            let mut c = ctrl_c.borrow_mut();
            c.reload_saved_items();
            c.clipboard_ui.active_tab = if tab_idx == 1 {
                TabKind::Saved
            } else {
                TabKind::History
            };
            c.clipboard_ui.search_query.clear();
            if let Some(w) = &c.clipboard_ui.window {
                w.set_active_tab(tab_idx);
                w.set_search_text(SharedString::new());
            }
            select_last_item_internal(&mut c);
            sync_clipboard_view(&mut c, true);
            if let Some(w) = &c.clipboard_ui.window {
                w.invoke_focus_list();
            }
        });
    }
    {
        let ctrl_c = Rc::clone(ctrl);
        win.on_search_changed(move |query| {
            let mut c = ctrl_c.borrow_mut();
            c.clipboard_ui.search_query = query.to_string();
            sync_clipboard_view(&mut c, false);
        });
    }
    {
        let ctrl_c = Rc::clone(ctrl);
        win.on_toggle_sort(move || {
            let mut c = ctrl_c.borrow_mut();
            c.clipboard_ui.sort_ascending = !c.clipboard_ui.sort_ascending;
            sync_clipboard_view(&mut c, false);
        });
    }
    {
        let ctrl_c = Rc::clone(ctrl);
        win.on_select_all_clicked(move || {
            let mut c = ctrl_c.borrow_mut();
            let visible = c.clipboard_ui.visible_indices.clone();
            if visible.is_empty() {
                return;
            }
            let all_selected = visible
                .iter()
                .all(|idx| c.clipboard_ui.selected_indices.contains(idx));
            if all_selected {
                c.clipboard_ui.selected_indices.clear();
                c.clipboard_ui.anchor_row = None;
                c.clipboard_ui.focused_row = None;
            } else {
                c.clipboard_ui.selected_indices = visible;
                c.clipboard_ui.anchor_row = Some(0);
                c.clipboard_ui.focused_row = Some(0);
            }
            sync_clipboard_view(&mut c, false);
        });
    }
    {
        let ctrl_c = Rc::clone(ctrl);
        win.on_select_pinned_clicked(move || {
            let mut c = ctrl_c.borrow_mut();
            if c.clipboard_ui.active_tab != TabKind::History {
                return;
            }
            let next = actions::toggle_select_pinned(
                &c.state,
                &c.clipboard_ui.visible_indices,
                &c.clipboard_ui.selected_indices,
            );
            c.clipboard_ui.selected_indices = next;
            sync_clipboard_view(&mut c, false);
        });
    }
    {
        let ctrl_c = Rc::clone(ctrl);
        win.on_row_clicked(move |visible_row, shift, ctrl_key| {
            let mut c = ctrl_c.borrow_mut();
            handle_row_click(&mut c, visible_row.max(0) as usize, shift, ctrl_key);
        });
    }
    {
        let ctrl_c = Rc::clone(ctrl);
        win.on_row_right_clicked(move |visible_row| {
            let mut c = ctrl_c.borrow_mut();
            let row = visible_row.max(0) as usize;
            if let Some(&orig_idx) = c.clipboard_ui.visible_indices.get(row) {
                if !c.clipboard_ui.selected_indices.contains(&orig_idx) {
                    c.clipboard_ui.selected_indices = vec![orig_idx];
                    c.clipboard_ui.anchor_row = Some(row);
                }
                c.clipboard_ui.focused_row = Some(row);
                sync_clipboard_view(&mut c, false);
            }
        });
    }
    {
        let ctrl_c = Rc::clone(ctrl);
        win.on_row_double_clicked(move |visible_row| {
            {
                let mut c = ctrl_c.borrow_mut();
                let row = visible_row.max(0) as usize;
                if let Some(&orig_idx) = c.clipboard_ui.visible_indices.get(row)
                    && !c.clipboard_ui.selected_indices.contains(&orig_idx)
                {
                    c.clipboard_ui.selected_indices = vec![orig_idx];
                }
            }
            paste_selected_from_ui(&ctrl_c, FormatMode::Plain, None);
        });
    }
    {
        let ctrl_c = Rc::clone(ctrl);
        win.on_list_navigate(move |delta, shift| {
            let mut c = ctrl_c.borrow_mut();
            let count = c.clipboard_ui.visible_indices.len();
            if count == 0 {
                return;
            }
            let current = c.clipboard_ui.focused_row.unwrap_or(count - 1) as isize;
            let next = (current + delta as isize).clamp(0, (count - 1) as isize) as usize;
            handle_row_click(&mut c, next, shift, false);
            if let Some(w) = &c.clipboard_ui.window {
                w.invoke_scroll_to_row(next as i32);
            }
        });
    }
    {
        let ctrl_c = Rc::clone(ctrl);
        win.on_paste_action(move |mode_code, sep_code| {
            let mode = match mode_code {
                1 => FormatMode::Formatted,
                -1 => FormatMode::Original,
                _ => FormatMode::Plain,
            };
            let sep = match sep_code {
                1 => Some(PasteSeparator::Tab),
                2 => Some(PasteSeparator::Enter),
                _ => None,
            };
            paste_selected_from_ui(&ctrl_c, mode, sep);
        });
    }
    {
        let ctrl_c = Rc::clone(ctrl);
        win.on_move_selected(move |delta| {
            let mut c = ctrl_c.borrow_mut();
            let tab = c.clipboard_ui.active_tab;
            let sel = c.clipboard_ui.selected_indices.clone();
            let next = actions::move_selected(&mut c.state, tab, &sel, delta as isize);
            if tab == TabKind::Saved {
                c.save_saved_items();
            }
            c.clipboard_ui.selected_indices = next;
            sync_clipboard_view(&mut c, true);
        });
    }
    {
        let ctrl_c = Rc::clone(ctrl);
        win.on_move_to_top(move || {
            {
                let mut c = ctrl_c.borrow_mut();
                let tab = c.clipboard_ui.active_tab;
                let sel = c.clipboard_ui.selected_indices.clone();
                if sel.is_empty() {
                    return;
                }
                c.clipboard_ui.selected_indices = actions::move_to_top(&mut c.state, tab, &sel);
                if tab == TabKind::Saved {
                    c.save_saved_items();
                }
                sync_clipboard_view(&mut c, true);
            }
            show_toast(&ctrl_c, "Items moved to top", 1300);
        });
    }
    {
        let ctrl_c = Rc::clone(ctrl);
        win.on_move_to_bottom(move || {
            {
                let mut c = ctrl_c.borrow_mut();
                let tab = c.clipboard_ui.active_tab;
                let sel = c.clipboard_ui.selected_indices.clone();
                if sel.is_empty() {
                    return;
                }
                c.clipboard_ui.selected_indices = actions::move_to_bottom(&mut c.state, tab, &sel);
                if tab == TabKind::Saved {
                    c.save_saved_items();
                }
                sync_clipboard_view(&mut c, true);
            }
            show_toast(&ctrl_c, "Items moved to bottom", 1300);
        });
    }
    {
        let ctrl_c = Rc::clone(ctrl);
        win.on_reverse_order(move || {
            let changed = {
                let mut c = ctrl_c.borrow_mut();
                let tab = c.clipboard_ui.active_tab;
                let sel = c.clipboard_ui.selected_indices.clone();
                if sel.len() < 2 {
                    false
                } else {
                    c.clipboard_ui.selected_indices =
                        actions::reverse_selected(&mut c.state, tab, &sel);
                    if tab == TabKind::Saved {
                        c.save_saved_items();
                    }
                    sync_clipboard_view(&mut c, false);
                    true
                }
            };
            if changed {
                show_toast(&ctrl_c, "Items reversed", 1300);
            }
        });
    }
    {
        let ctrl_c = Rc::clone(ctrl);
        win.on_toggle_pin(move |pin| {
            let changed = {
                let mut c = ctrl_c.borrow_mut();
                if c.clipboard_ui.active_tab != TabKind::History {
                    false
                } else {
                    let sel = c.clipboard_ui.selected_indices.clone();
                    let ok = actions::set_pin_state(&mut c.state, &sel, pin);
                    if ok {
                        sync_clipboard_view(&mut c, false);
                    }
                    ok
                }
            };
            if changed {
                show_toast(
                    &ctrl_c,
                    if pin {
                        "Items pinned"
                    } else {
                        "Items unpinned"
                    },
                    1300,
                );
            }
        });
    }
    {
        let ctrl_c = Rc::clone(ctrl);
        win.on_add_to_other_tab(move || {
            let dest_name = {
                let mut c = ctrl_c.borrow_mut();
                let from_tab = c.clipboard_ui.active_tab;
                let sel = c.clipboard_ui.selected_indices.clone();
                let copied = actions::copy_to_other_tab(&mut c.state, from_tab, &sel);
                if copied == 0 {
                    None
                } else {
                    if from_tab == TabKind::History {
                        c.save_saved_items();
                        Some("Saved")
                    } else {
                        Some("History")
                    }
                }
            };
            if let Some(name) = dest_name {
                show_toast(&ctrl_c, &format!("Added to {name}"), 1300);
            }
        });
    }
    {
        let ctrl_c = Rc::clone(ctrl);
        win.on_duplicate_to_history(move |apply_format| {
            let added = {
                let mut c = ctrl_c.borrow_mut();
                if c.clipboard_ui.active_tab != TabKind::History {
                    Vec::new()
                } else {
                    let sel = c.clipboard_ui.selected_indices.clone();
                    let new_indices =
                        actions::duplicate_to_history(&mut c.state, &sel, apply_format);
                    if !new_indices.is_empty() {
                        c.clipboard_ui.search_query.clear();
                        if let Some(w) = &c.clipboard_ui.window {
                            w.set_search_text(SharedString::new());
                        }
                        c.clipboard_ui.selected_indices = new_indices.clone();
                        sync_clipboard_view(&mut c, true);
                    }
                    new_indices
                }
            };
            if !added.is_empty() {
                show_toast(&ctrl_c, "Added to history", 1300);
            }
        });
    }
    {
        let ctrl_c = Rc::clone(ctrl);
        win.on_split_to_lines(move || {
            let count = {
                let mut c = ctrl_c.borrow_mut();
                if c.clipboard_ui.active_tab != TabKind::History {
                    0
                } else {
                    let sel = c.clipboard_ui.selected_indices.clone();
                    let new_indices = actions::split_to_lines(&mut c.state, &sel);
                    let count = new_indices.len();
                    if count > 0 {
                        c.clipboard_ui.search_query.clear();
                        if let Some(w) = &c.clipboard_ui.window {
                            w.set_search_text(SharedString::new());
                        }
                        c.clipboard_ui.selected_indices = new_indices;
                        sync_clipboard_view(&mut c, true);
                    }
                    count
                }
            };
            show_toast(&ctrl_c, &format!("{count} lines added to history"), 1300);
        });
    }
    {
        let ctrl_c = Rc::clone(ctrl);
        win.on_replace_with_format(move || {
            let changed = {
                let mut c = ctrl_c.borrow_mut();
                if c.clipboard_ui.active_tab != TabKind::History {
                    false
                } else {
                    let sel = c.clipboard_ui.selected_indices.clone();
                    let ok = actions::replace_with_format(&mut c.state, &sel);
                    if ok {
                        sync_clipboard_view(&mut c, false);
                    }
                    ok
                }
            };
            if changed {
                show_toast(&ctrl_c, "Replaced with formatted text", 1300);
            }
        });
    }
    {
        let ctrl_c = Rc::clone(ctrl);
        win.on_delete_selected(move || {
            let mut c = ctrl_c.borrow_mut();
            let tab = c.clipboard_ui.active_tab;
            let sel = c.clipboard_ui.selected_indices.clone();
            if actions::delete_selected(&mut c.state, tab, &sel) {
                if tab == TabKind::Saved {
                    c.save_saved_items();
                }
                select_last_item_internal(&mut c);
                sync_clipboard_view(&mut c, true);
            }
        });
    }
    {
        let ctrl_c = Rc::clone(ctrl);
        win.on_delete_others(move || {
            let changed = {
                let mut c = ctrl_c.borrow_mut();
                let tab = c.clipboard_ui.active_tab;
                let sel = c.clipboard_ui.selected_indices.clone();
                if sel.is_empty() {
                    false
                } else {
                    c.clipboard_ui.selected_indices =
                        actions::delete_others(&mut c.state, tab, &sel);
                    if tab == TabKind::Saved {
                        c.save_saved_items();
                    }
                    c.clipboard_ui.search_query.clear();
                    if let Some(w) = &c.clipboard_ui.window {
                        w.set_search_text(SharedString::new());
                    }
                    sync_clipboard_view(&mut c, true);
                    true
                }
            };
            if changed {
                show_toast(&ctrl_c, "Other items deleted", 1300);
            }
        });
    }
    {
        let ctrl_c = Rc::clone(ctrl);
        win.on_save_content_clicked(move || {
            let outcome = {
                let mut c = ctrl_c.borrow_mut();
                let Some(new_text) = c
                    .clipboard_ui
                    .window
                    .as_ref()
                    .map(|w| w.get_viewer_text().to_string())
                else {
                    return;
                };
                let tab = c.clipboard_ui.active_tab;
                let sel = c.clipboard_ui.selected_indices.clone();
                let outcome = actions::save_content(&mut c.state, tab, &sel, new_text);
                match outcome {
                    SaveOutcome::Created(idx) => {
                        if tab == TabKind::Saved {
                            c.save_saved_items();
                        }
                        c.clipboard_ui.search_query.clear();
                        if let Some(w) = &c.clipboard_ui.window {
                            w.set_search_text(SharedString::new());
                        }
                        c.clipboard_ui.selected_indices = vec![idx];
                        sync_clipboard_view(&mut c, true);
                    }
                    SaveOutcome::Updated(idx) => {
                        if tab == TabKind::Saved {
                            c.save_saved_items();
                        }
                        c.clipboard_ui.selected_indices = vec![idx];
                        sync_clipboard_view(&mut c, false);
                    }
                    SaveOutcome::EmptyIgnored => {
                        sync_clipboard_view(&mut c, false);
                    }
                }
                outcome
            };

            match outcome {
                SaveOutcome::Created(_) => show_toast(&ctrl_c, "New item created", 1300),
                SaveOutcome::Updated(_) => show_toast(&ctrl_c, "Changes saved", 1300),
                SaveOutcome::EmptyIgnored => {}
            }
        });
    }
    {
        let ctrl_c = Rc::clone(ctrl);
        win.on_clear_all_clicked(move || {
            let tab = ctrl_c.borrow().clipboard_ui.active_tab;
            if tab == TabKind::Saved {
                show_confirm_dialog(
                    &ctrl_c,
                    "Confirm Clear all",
                    "Confirm Clear all saved items?",
                    ConfirmAction::ClearSaved,
                );
            } else {
                {
                    let mut c = ctrl_c.borrow_mut();
                    actions::clear_tab(&mut c.state, TabKind::History);
                    hide_clipboard(&mut c);
                }
                show_toast(&ctrl_c, "All History have been cleared", 1300);
            }
        });
    }
    {
        let ctrl_c = Rc::clone(ctrl);
        win.on_help_clicked(move || {
            show_info_dialog(&ctrl_c, "Clipboard Help", CLIPBOARD_HELP_TEXT);
        });
    }

    Ok(win)
}

fn handle_row_click(ctrl: &mut AppController, visible_row: usize, shift: bool, ctrl_key: bool) {
    let Some(&clicked_orig) = ctrl.clipboard_ui.visible_indices.get(visible_row) else {
        return;
    };

    if shift {
        let anchor = ctrl.clipboard_ui.anchor_row.unwrap_or(visible_row);
        let (start, end) = if anchor <= visible_row {
            (anchor, visible_row)
        } else {
            (visible_row, anchor)
        };
        let range: Vec<usize> = ctrl.clipboard_ui.visible_indices[start..=end].to_vec();
        ctrl.clipboard_ui.selected_indices = range;
    } else if ctrl_key {
        if let Some(pos) = ctrl
            .clipboard_ui
            .selected_indices
            .iter()
            .position(|&x| x == clicked_orig)
        {
            ctrl.clipboard_ui.selected_indices.remove(pos);
        } else {
            ctrl.clipboard_ui.selected_indices.push(clicked_orig);
        }
        ctrl.clipboard_ui.anchor_row = Some(visible_row);
    } else {
        ctrl.clipboard_ui.selected_indices = vec![clicked_orig];
        ctrl.clipboard_ui.anchor_row = Some(visible_row);
    }

    ctrl.clipboard_ui.focused_row = Some(visible_row);
    sync_clipboard_view(ctrl, false);
}

fn select_last_item_internal(ctrl: &mut AppController) {
    let tab = ctrl.clipboard_ui.active_tab;
    let entries = actions::filter_items(&ctrl.state, tab, &ctrl.clipboard_ui.search_query);
    if let Some(last) = entries.last() {
        ctrl.clipboard_ui.selected_indices = vec![last.index];
        let row = if ctrl.clipboard_ui.sort_ascending {
            entries.len() - 1
        } else {
            0
        };
        ctrl.clipboard_ui.anchor_row = Some(row);
        ctrl.clipboard_ui.focused_row = Some(row);
    } else {
        ctrl.clipboard_ui.selected_indices.clear();
        ctrl.clipboard_ui.anchor_row = None;
        ctrl.clipboard_ui.focused_row = None;
    }
}

fn sync_clipboard_view(ctrl: &mut AppController, scroll_to_selection: bool) {
    let tab = ctrl.clipboard_ui.active_tab;
    let len = ctrl.state.tab_len(tab);
    ctrl.clipboard_ui.selected_indices =
        actions::normalized_indices(&ctrl.clipboard_ui.selected_indices, len);

    let mut entries = actions::filter_items(&ctrl.state, tab, &ctrl.clipboard_ui.search_query);
    if !ctrl.clipboard_ui.sort_ascending {
        entries.reverse();
    }

    let visible_indices: Vec<usize> = entries.iter().map(|e| e.index).collect();
    let visible_set: BTreeSet<usize> = visible_indices.iter().copied().collect();
    ctrl.clipboard_ui
        .selected_indices
        .retain(|idx| visible_set.contains(idx));

    let selected_set: BTreeSet<usize> =
        ctrl.clipboard_ui.selected_indices.iter().copied().collect();
    if let Some(focused) = ctrl.clipboard_ui.focused_row
        && focused >= entries.len()
    {
        ctrl.clipboard_ui.focused_row = entries.len().checked_sub(1);
    }

    let mut scroll_target: Option<usize> = None;
    let rows: Vec<ClipRow> = entries
        .iter()
        .enumerate()
        .map(|(row_idx, entry)| {
            let selected = selected_set.contains(&entry.index);
            if selected {
                scroll_target = Some(row_idx);
            }
            ClipRow {
                original_index: entry.index as i32,
                display_index: (entry.index + 1) as i32,
                caption: SharedString::from(entry.display_text.as_str()),
                selected,
                focused: ctrl.clipboard_ui.focused_row == Some(row_idx),
            }
        })
        .collect();

    ctrl.clipboard_ui.visible_indices = visible_indices;

    let viewer = actions::viewer_text(&ctrl.state, tab, &ctrl.clipboard_ui.selected_indices);
    let show_pin = tab == TabKind::History
        && actions::get_pin_state(&ctrl.state, &ctrl.clipboard_ui.selected_indices)
            == PinState::Unpinned;
    let selected_count = ctrl.clipboard_ui.selected_indices.len() as i32;
    let sort_asc = ctrl.clipboard_ui.sort_ascending;

    if let Some(win) = &ctrl.clipboard_ui.window {
        win.set_sort_ascending(sort_asc);
        win.set_rows(ModelRc::new(VecModel::from(rows)));
        win.set_selected_count(selected_count);
        win.set_show_pin_action(show_pin);
        win.set_viewer_text(SharedString::from(viewer));
        if scroll_to_selection && let Some(target) = scroll_target {
            win.invoke_scroll_to_row(target as i32);
        }
    }
}

fn paste_selected_from_ui(
    ctrl: &Rc<RefCell<AppController>>,
    format_mode: FormatMode,
    separator: Option<PasteSeparator>,
) {
    let maybe_job = {
        let mut c = ctrl.borrow_mut();
        let tab = c.clipboard_ui.active_tab;
        let selected =
            actions::normalized_indices(&c.clipboard_ui.selected_indices, c.state.tab_len(tab));
        if selected.is_empty() {
            return;
        }

        // Preserve visual sort order when pasting multiple selected items
        let ordered: Vec<usize> = c
            .clipboard_ui
            .visible_indices
            .iter()
            .copied()
            .filter(|idx| selected.contains(idx))
            .collect();

        let items: Vec<PastePayload> = ordered
            .into_iter()
            .filter_map(|idx| match tab {
                TabKind::History => c.state.history.get(idx).map(|item| PastePayload {
                    text: item.text.clone(),
                    original: item.original.clone(),
                }),
                TabKind::Saved => c.state.saved.get(idx).map(|text| PastePayload {
                    text: text.clone(),
                    original: None,
                }),
            })
            .collect();

        if items.is_empty() {
            return;
        }

        hide_clipboard(&mut c);

        let format_options = c.state.config.current_format();
        let advanced = c.state.config.advanced.clone();
        let job = match separator {
            Some(sep) => PasteJob::WithSeparator {
                items,
                separator: sep,
                format_mode,
                format_options,
                advanced,
            },
            None => PasteJob::Selected {
                items,
                format_mode,
                format_options,
                advanced,
            },
        };
        (c.paste_worker.clone(), job)
    };

    maybe_job.0.submit(maybe_job.1);
}
