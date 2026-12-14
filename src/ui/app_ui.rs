use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

use slint::{
    CloseRequestResponse, ComponentHandle, ModelRc, SharedString, Timer, TimerMode, VecModel,
};

use crate::actions;
use crate::config::{
    AdvancedSettings, CaseOption, DEFAULT_PRESET_NAME, FormatOptions, LineOption, SeparatorOption,
};
use crate::paste::{PasteJob, PastePayload, PasteSeparator, PasteWorker};
use crate::state::{AppState, FormatMode, TabKind};
use crate::storage;
use crate::ui::hwnd_from_slint_window;
use crate::win32::clipboard::SystemEvent;
use crate::win32::keyboard_hook::HotkeyCommand;
use crate::win32::system;
use crate::{
    AboutDialog, AdvancedWindow, ConfirmDialog, InfoDialog, NewPresetDialog, SettingsWindow,
    ToastWindow, TrayApp,
};

pub const APP_VERSION: &str = env!("CARGO_PKG_VERSION");
const GITHUB_URL: &str = "https://github.com/nvbangg/KeyClipboard";

const SHORTCUTS_TEXT: &str = "\
• CapsLock+S: Show Settings
• CapsLock+Ctrl+S: Always-on-Top for active Window
• CapsLock+Alt+S: Switch to next preset

• CapsLock+C: Show History
• CapsLock+Ctrl+C: Clear History
• CapsLock+Alt+C: Show Saved Items

• CapsLock+A: Paste all History
• CapsLock+V: Paste second latest, Tab, then latest
• CapsLock+T: Paste all History with Tab separator
• CapsLock+E: Paste all History with Enter separator
• CapsLock(+Shift)+B: Paste 'second latest_latest'

• CapsLock+(Alt)+1-9,0: Paste by Index
• CapsLock+Shift+(Alt)+Num/A/V/T/E: Paste with Format
• CapsLock+Ctrl+(Alt)+Num/A/V/T/E: Paste from Saved Items";

const WELCOME_TEXT: &str = "\
KeyClipboard has been successfully installed!
A shortcut has been created on your desktop to open settings.

• CapsLock+C: Open Clipboard History
• CapsLock+S: Open Settings
• Click the tray icon in the system tray to open settings";

#[derive(Debug, Clone)]
pub enum ConfirmAction {
    DeletePreset(String),
    ClearSaved,
}

pub struct AppController {
    pub state: AppState,
    pub paste_worker: PasteWorker,
    pub replace_win_clip: Arc<AtomicBool>,
    pub monitor_delay_ms: Arc<AtomicU64>,
    settings_win: Option<SettingsWindow>,
    advanced_win: Option<AdvancedWindow>,
    new_preset_win: Option<NewPresetDialog>,
    toast_win: Option<ToastWindow>,
    toast_timer: Timer,
    info_win: Option<InfoDialog>,
    about_win: Option<AboutDialog>,
    confirm_win: Option<ConfirmDialog>,
    pending_confirm: Option<ConfirmAction>,
}

impl AppController {
    pub fn new(
        state: AppState,
        paste_worker: PasteWorker,
        replace_win_clip: Arc<AtomicBool>,
        monitor_delay_ms: Arc<AtomicU64>,
    ) -> Rc<RefCell<Self>> {
        Rc::new(RefCell::new(Self {
            state,
            paste_worker,
            replace_win_clip,
            monitor_delay_ms,
            settings_win: None,
            advanced_win: None,
            new_preset_win: None,
            toast_win: None,
            toast_timer: Timer::default(),
            info_win: None,
            about_win: None,
            confirm_win: None,
            pending_confirm: None,
        }))
    }

    pub fn save_config(&self) {
        let path = self.state.settings_path();
        let _ = self.state.config.save_to_file(&path);
    }

    pub fn save_saved_items(&self) {
        let path = self.state.saved_path();
        let _ = storage::save_saved(&path, &self.state.saved);
    }

    pub fn reload_saved_items(&mut self) {
        let path = self.state.saved_path();
        if let Ok(items) = storage::load_saved(&path) {
            self.state.saved = items;
        }
    }

    pub fn sync_runtime_atomics(&self) {
        self.replace_win_clip
            .store(self.state.config.replace_win_clip, Ordering::Relaxed);
        self.monitor_delay_ms
            .store(self.state.config.advanced.monitor_delay, Ordering::Relaxed);
    }
}

pub fn setup_tray(
    ctrl: &Rc<RefCell<AppController>>,
    on_exit: impl Fn() + 'static,
) -> Result<TrayApp, slint::PlatformError> {
    let tray = TrayApp::new()?;

    {
        let ctrl = Rc::clone(ctrl);
        tray.on_open_settings(move || show_settings(&ctrl));
    }
    {
        let ctrl = Rc::clone(ctrl);
        tray.on_open_shortcuts(move || show_shortcuts(&ctrl));
    }
    {
        let ctrl = Rc::clone(ctrl);
        tray.on_open_about(move || show_about(&ctrl));
    }
    tray.on_exit_app(move || {
        on_exit();
        let _ = slint::quit_event_loop();
    });

    Ok(tray)
}

pub fn handle_first_run(ctrl: &Rc<RefCell<AppController>>) {
    let is_first = {
        let mut c = ctrl.borrow_mut();
        if !c.state.config.first_run {
            return;
        }
        c.state.config.first_run = false;
        c.save_config();
        true
    };

    if is_first {
        let _ = system::create_desktop_shortcut();
        show_settings(ctrl);
        show_info_dialog(ctrl, "Welcome to KeyClipboard", WELCOME_TEXT);
    }
}

pub fn handle_system_event(ctrl: &Rc<RefCell<AppController>>, event: SystemEvent) {
    match event {
        SystemEvent::ClipboardCopied { text, original } => {
            let show_copied = {
                let mut c = ctrl.borrow_mut();
                actions::push_clipboard_entry(&mut c.state, text, original);
                c.state.config.show_copied
            };
            if show_copied {
                show_toast(ctrl, "Copied", 400);
            }
        }
        SystemEvent::OpenSettings => show_settings(ctrl),
    }
}

pub fn handle_hotkey(ctrl: &Rc<RefCell<AppController>>, cmd: HotkeyCommand) {
    match cmd {
        HotkeyCommand::ShowSettings => show_settings(ctrl),
        HotkeyCommand::ToggleAlwaysOnTop => {
            if let Some((app, pinned)) = system::toggle_always_on_top() {
                let status = if pinned { "Enabled" } else { "Disabled" };
                show_toast(ctrl, &format!("Pin {app}: {status}"), 1300);
            }
        }
        HotkeyCommand::SwitchPreset => switch_next_preset(ctrl),
        HotkeyCommand::ShowClipboard { saved } => {
            let c = ctrl.borrow();
            let tab = if saved {
                TabKind::Saved
            } else {
                TabKind::History
            };
            if c.state.history.is_empty() && c.state.saved.is_empty() {
                drop(c);
                show_toast(ctrl, "History empty", 1300);
            } else {
                drop(c);
                show_toast(
                    ctrl,
                    &format!(
                        "Clipboard Manager ({}) ready in Milestone 4",
                        tab.display_name()
                    ),
                    1300,
                );
            }
        }
        HotkeyCommand::ClearHistory => {
            {
                let mut c = ctrl.borrow_mut();
                actions::clear_tab(&mut c.state, TabKind::History);
            }
            show_toast(ctrl, "All History have been cleared", 1300);
        }
        HotkeyCommand::PasteIndex {
            index,
            format_mode,
            tab,
        } => paste_by_index(ctrl, index, format_mode, tab),
        HotkeyCommand::PasteAll { format_mode, tab } => paste_all(ctrl, format_mode, tab),
        HotkeyCommand::PasteWithTabSep { format_mode, tab } => {
            paste_all_with_separator(ctrl, PasteSeparator::Tab, format_mode, tab)
        }
        HotkeyCommand::PasteWithEnterSep { format_mode, tab } => {
            paste_all_with_separator(ctrl, PasteSeparator::Enter, format_mode, tab)
        }
        HotkeyCommand::PasteWithTab {
            format_mode,
            tab,
            reverse,
        } => paste_two_with_tab(ctrl, format_mode, tab, reverse),
        HotkeyCommand::PasteWithBeforeLatest { format_latest } => {
            paste_with_before_latest(ctrl, format_latest)
        }
    }
}

fn collect_tab_payloads(state: &AppState, tab: TabKind) -> Vec<PastePayload> {
    match tab {
        TabKind::History => state
            .history
            .iter()
            .map(|item| PastePayload {
                text: item.text.clone(),
                original: item.original.clone(),
            })
            .collect(),
        TabKind::Saved => state
            .saved
            .iter()
            .map(|text| PastePayload {
                text: text.clone(),
                original: None,
            })
            .collect(),
    }
}

fn paste_by_index(
    ctrl: &Rc<RefCell<AppController>>,
    signed_index: isize,
    format_mode: FormatMode,
    tab: TabKind,
) {
    let maybe_job = {
        let mut c = ctrl.borrow_mut();
        if tab == TabKind::Saved {
            c.reload_saved_items();
        }
        let len = c.state.tab_len(tab);
        actions::resolve_signed_index(len, signed_index).map(|idx| {
            let payload = match tab {
                TabKind::History => {
                    let item = &c.state.history[idx];
                    PastePayload {
                        text: item.text.clone(),
                        original: item.original.clone(),
                    }
                }
                TabKind::Saved => PastePayload {
                    text: c.state.saved[idx].clone(),
                    original: None,
                },
            };
            let job = PasteJob::Selected {
                items: vec![payload],
                format_mode,
                format_options: c.state.config.current_format(),
                advanced: c.state.config.advanced.clone(),
            };
            (c.paste_worker.clone(), job)
        })
    };

    if let Some((worker, job)) = maybe_job {
        worker.submit(job);
    } else {
        show_toast(ctrl, &format!("Not exist in {}", tab.display_name()), 1300);
    }
}

fn paste_all(ctrl: &Rc<RefCell<AppController>>, format_mode: FormatMode, tab: TabKind) {
    let maybe_job = {
        let mut c = ctrl.borrow_mut();
        if tab == TabKind::Saved {
            c.reload_saved_items();
        }
        let items = collect_tab_payloads(&c.state, tab);
        if items.is_empty() {
            None
        } else {
            Some((
                c.paste_worker.clone(),
                PasteJob::Selected {
                    items,
                    format_mode,
                    format_options: c.state.config.current_format(),
                    advanced: c.state.config.advanced.clone(),
                },
            ))
        }
    };

    if let Some((worker, job)) = maybe_job {
        worker.submit(job);
    } else {
        show_toast(ctrl, &format!("{} empty", tab.display_name()), 1300);
    }
}

fn paste_all_with_separator(
    ctrl: &Rc<RefCell<AppController>>,
    separator: PasteSeparator,
    format_mode: FormatMode,
    tab: TabKind,
) {
    let maybe_job = {
        let mut c = ctrl.borrow_mut();
        if tab == TabKind::Saved {
            c.reload_saved_items();
        }
        let items = collect_tab_payloads(&c.state, tab);
        if items.is_empty() {
            None
        } else {
            Some((
                c.paste_worker.clone(),
                PasteJob::WithSeparator {
                    items,
                    separator,
                    format_mode,
                    format_options: c.state.config.current_format(),
                    advanced: c.state.config.advanced.clone(),
                },
            ))
        }
    };

    if let Some((worker, job)) = maybe_job {
        worker.submit(job);
    } else {
        show_toast(ctrl, &format!("{} empty", tab.display_name()), 1300);
    }
}

fn paste_two_with_tab(
    ctrl: &Rc<RefCell<AppController>>,
    format_mode: FormatMode,
    tab: TabKind,
    reverse: bool,
) {
    let maybe_job = {
        let mut c = ctrl.borrow_mut();
        if tab == TabKind::Saved {
            c.reload_saved_items();
        }
        let len = c.state.tab_len(tab);
        if len < 2 {
            None
        } else {
            let (first_idx, second_idx) = if reverse { (0, 1) } else { (len - 2, len - 1) };
            let get = |idx: usize| match tab {
                TabKind::History => PastePayload {
                    text: c.state.history[idx].text.clone(),
                    original: c.state.history[idx].original.clone(),
                },
                TabKind::Saved => PastePayload {
                    text: c.state.saved[idx].clone(),
                    original: None,
                },
            };
            Some((
                c.paste_worker.clone(),
                PasteJob::WithSeparator {
                    items: vec![get(first_idx), get(second_idx)],
                    separator: PasteSeparator::Tab,
                    format_mode,
                    format_options: c.state.config.current_format(),
                    advanced: c.state.config.advanced.clone(),
                },
            ))
        }
    };

    if let Some((worker, job)) = maybe_job {
        worker.submit(job);
    } else {
        show_toast(
            ctrl,
            &format!("Not enough items in {}", tab.display_name()),
            1300,
        );
    }
}

fn paste_with_before_latest(ctrl: &Rc<RefCell<AppController>>, format_latest: bool) {
    let maybe_job = {
        let c = ctrl.borrow();
        let len = c.state.history.len();
        if len < 2 {
            None
        } else {
            Some((
                c.paste_worker.clone(),
                PasteJob::BeforeLatest {
                    before_latest: c.state.history[len - 2].text.clone(),
                    latest: c.state.history[len - 1].text.clone(),
                    format_latest,
                    format_options: c.state.config.current_format(),
                    advanced: c.state.config.advanced.clone(),
                },
            ))
        }
    };

    if let Some((worker, job)) = maybe_job {
        worker.submit(job);
    } else {
        show_toast(ctrl, "Not enough items in History", 1300);
    }
}

pub fn show_toast(ctrl: &Rc<RefCell<AppController>>, message: &str, timeout_ms: u64) {
    let prev_fg = system::get_foreground_window();
    let mut c = ctrl.borrow_mut();

    let toast = match &c.toast_win {
        Some(existing) => existing.clone_strong(),
        None => match ToastWindow::new() {
            Ok(w) => {
                c.toast_win = Some(w.clone_strong());
                w
            }
            Err(_) => return,
        },
    };

    toast.set_message(SharedString::from(message));
    let _ = toast.show();

    if let Some(hwnd) = hwnd_from_slint_window(toast.window()) {
        system::apply_window_style(hwnd, true, true, true);
        system::position_toast_window(hwnd);
        if prev_fg != 0 && prev_fg != hwnd && system::get_foreground_window() == hwnd {
            system::activate_window(prev_fg);
        }
    }

    let weak = toast.as_weak();
    c.toast_timer.start(
        TimerMode::SingleShot,
        Duration::from_millis(timeout_ms),
        move || {
            if let Some(w) = weak.upgrade() {
                let _ = w.hide();
            }
        },
    );
}

fn populate_settings_window(win: &SettingsWindow, ctrl: &AppController) {
    let cfg = &ctrl.state.config;
    win.set_replace_win_clip(cfg.replace_win_clip);
    win.set_auto_start(cfg.auto_start);
    win.set_show_copied(cfg.show_copied);
    win.set_history_limit_index(cfg.history_limit_index() as i32);

    let names: Vec<SharedString> = cfg.preset_list.iter().map(SharedString::from).collect();
    win.set_preset_names(ModelRc::new(VecModel::from(names)));
    let cur_idx = cfg
        .preset_list
        .iter()
        .position(|p| p == &cfg.current_preset)
        .unwrap_or(0);
    win.set_current_preset_index(cur_idx as i32);

    let fmt = cfg.current_format();
    win.set_remove_accents(fmt.remove_accents);
    win.set_remove_special(fmt.remove_special);
    win.set_line_option(fmt.line_option.as_u8() as i32);
    win.set_case_option(fmt.case_option.as_u8() as i32);
    win.set_separator_option(fmt.separator_option.as_u8() as i32);
}

fn read_settings_from_window(win: &SettingsWindow, ctrl: &mut AppController) {
    let old_auto_start = ctrl.state.config.auto_start;

    ctrl.state.config.replace_win_clip = win.get_replace_win_clip();
    ctrl.state.config.auto_start = win.get_auto_start();
    ctrl.state.config.show_copied = win.get_show_copied();
    ctrl.state
        .config
        .set_history_limit_by_index(win.get_history_limit_index().max(0) as usize);

    let fmt = FormatOptions {
        remove_accents: win.get_remove_accents(),
        remove_special: win.get_remove_special(),
        line_option: LineOption::from_u8(win.get_line_option().max(0) as u8),
        case_option: CaseOption::from_u8(win.get_case_option().max(0) as u8),
        separator_option: SeparatorOption::from_u8(win.get_separator_option().max(0) as u8),
    };
    ctrl.state.config.set_current_format(fmt);
    ctrl.sync_runtime_atomics();
    ctrl.save_config();

    if old_auto_start != ctrl.state.config.auto_start {
        let _ = system::update_startup_registry(ctrl.state.config.auto_start);
    }
}

pub fn show_settings(ctrl: &Rc<RefCell<AppController>>) {
    let win = {
        let mut c = ctrl.borrow_mut();
        if let Some(existing) = &c.settings_win {
            populate_settings_window(existing, &c);
            existing.clone_strong()
        } else {
            let Ok(win) = SettingsWindow::new() else {
                return;
            };
            populate_settings_window(&win, &c);

            {
                let ctrl_c = Rc::clone(ctrl);
                let win_w = win.as_weak();
                win.on_save_clicked(move || {
                    if let Some(w) = win_w.upgrade() {
                        let mut c = ctrl_c.borrow_mut();
                        read_settings_from_window(&w, &mut c);
                        let _ = w.hide();
                    }
                });
            }
            {
                let ctrl_c = Rc::clone(ctrl);
                let win_w = win.as_weak();
                win.window().on_close_requested(move || {
                    if let Some(w) = win_w.upgrade() {
                        let mut c = ctrl_c.borrow_mut();
                        read_settings_from_window(&w, &mut c);
                    }
                    CloseRequestResponse::HideWindow
                });
            }
            {
                let ctrl_c = Rc::clone(ctrl);
                win.on_open_advanced(move || show_advanced(&ctrl_c));
            }
            {
                let ctrl_c = Rc::clone(ctrl);
                win.on_open_shortcuts(move || show_shortcuts(&ctrl_c));
            }
            {
                let ctrl_c = Rc::clone(ctrl);
                win.on_open_about(move || show_about(&ctrl_c));
            }
            {
                let ctrl_c = Rc::clone(ctrl);
                let win_w = win.as_weak();
                win.on_preset_selected(move |selected| {
                    if let Some(w) = win_w.upgrade() {
                        let mut c = ctrl_c.borrow_mut();
                        if selected.as_str() != c.state.config.current_preset {
                            read_settings_from_window(&w, &mut c);
                            c.state.config.select_preset(selected.as_str());
                            c.save_config();
                            populate_settings_window(&w, &c);
                        }
                    }
                });
            }
            {
                let ctrl_c = Rc::clone(ctrl);
                let win_w = win.as_weak();
                win.on_new_preset_clicked(move || {
                    if let Some(w) = win_w.upgrade() {
                        let mut c = ctrl_c.borrow_mut();
                        read_settings_from_window(&w, &mut c);
                    }
                    show_new_preset_dialog(&ctrl_c);
                });
            }
            {
                let ctrl_c = Rc::clone(ctrl);
                win.on_delete_preset_clicked(move || {
                    let current = ctrl_c.borrow().state.config.current_preset.clone();
                    if current == DEFAULT_PRESET_NAME {
                        show_toast(&ctrl_c, "Cannot delete the Default preset", 1300);
                    } else {
                        show_confirm_dialog(
                            &ctrl_c,
                            "Confirm Delete",
                            &format!("Confirm delete preset '{current}'?"),
                            ConfirmAction::DeletePreset(current),
                        );
                    }
                });
            }

            c.settings_win = Some(win.clone_strong());
            win
        }
    };

    let _ = win.show();
    if let Some(hwnd) = hwnd_from_slint_window(win.window()) {
        system::apply_window_style(hwnd, true, true, false);
        system::activate_window(hwnd);
    }
}

fn switch_next_preset(ctrl: &Rc<RefCell<AppController>>) {
    let next = {
        let mut c = ctrl.borrow_mut();
        if let Some(win) = &c.settings_win {
            let _ = win.hide();
        }
        let next = c.state.config.switch_next_preset();
        if next.is_some() {
            c.save_config();
        }
        next
    };

    match next {
        Some(name) => show_toast(ctrl, &format!("Switched to preset: {name}"), 1300),
        None => show_toast(ctrl, "Only one preset available", 1300),
    }
}

fn show_new_preset_dialog(ctrl: &Rc<RefCell<AppController>>) {
    let win = {
        let mut c = ctrl.borrow_mut();
        if let Some(existing) = &c.new_preset_win {
            existing.set_preset_name(SharedString::new());
            existing.clone_strong()
        } else {
            let Ok(win) = NewPresetDialog::new() else {
                return;
            };
            {
                let ctrl_c = Rc::clone(ctrl);
                let win_w = win.as_weak();
                win.on_create_clicked(move |name| {
                    let result = {
                        let mut c = ctrl_c.borrow_mut();
                        let res = c.state.config.create_preset(name.as_str());
                        if res.is_ok() {
                            c.save_config();
                            if let Some(settings) = &c.settings_win {
                                populate_settings_window(settings, &c);
                            }
                        }
                        res
                    };
                    match result {
                        Ok(_) => {
                            if let Some(w) = win_w.upgrade() {
                                let _ = w.hide();
                            }
                        }
                        Err(msg) => show_toast(&ctrl_c, &msg, 1300),
                    }
                });
            }
            {
                let win_w = win.as_weak();
                win.on_cancel_clicked(move || {
                    if let Some(w) = win_w.upgrade() {
                        let _ = w.hide();
                    }
                });
            }
            win.window()
                .on_close_requested(|| CloseRequestResponse::HideWindow);
            c.new_preset_win = Some(win.clone_strong());
            win
        }
    };

    let _ = win.show();
    if let Some(hwnd) = hwnd_from_slint_window(win.window()) {
        system::apply_window_style(hwnd, true, true, false);
        system::activate_window(hwnd);
    }
}

fn populate_advanced_window(win: &AdvancedWindow, adv: &AdvancedSettings) {
    win.set_monitor_delay(SharedString::from(adv.monitor_delay.to_string()));
    win.set_paste_delay(SharedString::from(adv.paste_delay.to_string()));
    win.set_restore_delay(SharedString::from(adv.restore_delay.to_string()));
    win.set_enter_delay(SharedString::from(adv.enter_delay.to_string()));
    win.set_tab_delay(SharedString::from(adv.tab_delay.to_string()));
    win.set_enter_count(SharedString::from(adv.enter_count.to_string()));
    win.set_tab_count(SharedString::from(adv.tab_count.to_string()));
}

pub fn show_advanced(ctrl: &Rc<RefCell<AppController>>) {
    let win =
        {
            let mut c = ctrl.borrow_mut();
            let adv = c.state.config.advanced.clone();
            if let Some(existing) = &c.advanced_win {
                populate_advanced_window(existing, &adv);
                existing.clone_strong()
            } else {
                let Ok(win) = AdvancedWindow::new() else {
                    return;
                };
                populate_advanced_window(&win, &adv);

                {
                    let win_w = win.as_weak();
                    win.on_reset_clicked(move || {
                        if let Some(w) = win_w.upgrade() {
                            populate_advanced_window(&w, &AdvancedSettings::default());
                        }
                    });
                }
                {
                    let ctrl_c = Rc::clone(ctrl);
                    let win_w = win.as_weak();
                    win.on_apply_clicked(move || {
                        let Some(w) = win_w.upgrade() else {
                            return;
                        };
                        let parsed =
                            (|| -> Result<AdvancedSettings, String> {
                                let adv =
                                    AdvancedSettings {
                                        monitor_delay: w
                                            .get_monitor_delay()
                                            .trim()
                                            .parse()
                                            .map_err(|_| "Delays must be 0-5000 ms".to_string())?,
                                        paste_delay: w
                                            .get_paste_delay()
                                            .trim()
                                            .parse()
                                            .map_err(|_| "Delays must be 0-5000 ms".to_string())?,
                                        restore_delay: w
                                            .get_restore_delay()
                                            .trim()
                                            .parse()
                                            .map_err(|_| "Delays must be 0-5000 ms".to_string())?,
                                        enter_delay: w
                                            .get_enter_delay()
                                            .trim()
                                            .parse()
                                            .map_err(|_| "Delays must be 0-5000 ms".to_string())?,
                                        tab_delay: w
                                            .get_tab_delay()
                                            .trim()
                                            .parse()
                                            .map_err(|_| "Delays must be 0-5000 ms".to_string())?,
                                        enter_count: w.get_enter_count().trim().parse().map_err(
                                            |_| "Enter/Tab count must be 0-10".to_string(),
                                        )?,
                                        tab_count: w.get_tab_count().trim().parse().map_err(
                                            |_| "Enter/Tab count must be 0-10".to_string(),
                                        )?,
                                    };
                                adv.validate()?;
                                Ok(adv)
                            })();

                        match parsed {
                            Ok(adv) => {
                                {
                                    let mut c = ctrl_c.borrow_mut();
                                    c.state.config.advanced = adv;
                                    c.sync_runtime_atomics();
                                    c.save_config();
                                }
                                let _ = w.hide();
                                show_toast(&ctrl_c, "Advanced settings saved", 1300);
                            }
                            Err(msg) => show_info_dialog(&ctrl_c, "Invalid Input", &msg),
                        }
                    });
                }
                {
                    let win_w = win.as_weak();
                    win.on_close_clicked(move || {
                        if let Some(w) = win_w.upgrade() {
                            let _ = w.hide();
                        }
                    });
                }
                win.window()
                    .on_close_requested(|| CloseRequestResponse::HideWindow);
                c.advanced_win = Some(win.clone_strong());
                win
            }
        };

    let _ = win.show();
    if let Some(hwnd) = hwnd_from_slint_window(win.window()) {
        system::apply_window_style(hwnd, true, true, false);
        system::activate_window(hwnd);
    }
}

pub fn show_shortcuts(ctrl: &Rc<RefCell<AppController>>) {
    show_info_dialog(ctrl, "Shortcuts - KeyClipboard", SHORTCUTS_TEXT);
}

pub fn show_info_dialog(ctrl: &Rc<RefCell<AppController>>, title: &str, body: &str) {
    let win = {
        let mut c = ctrl.borrow_mut();
        if let Some(existing) = &c.info_win {
            existing.set_dialog_title(SharedString::from(title));
            existing.set_body_text(SharedString::from(body));
            existing.clone_strong()
        } else {
            let Ok(win) = InfoDialog::new() else {
                return;
            };
            win.set_dialog_title(SharedString::from(title));
            win.set_body_text(SharedString::from(body));
            {
                let win_w = win.as_weak();
                win.on_ok_clicked(move || {
                    if let Some(w) = win_w.upgrade() {
                        let _ = w.hide();
                    }
                });
            }
            win.window()
                .on_close_requested(|| CloseRequestResponse::HideWindow);
            c.info_win = Some(win.clone_strong());
            win
        }
    };

    let _ = win.show();
    if let Some(hwnd) = hwnd_from_slint_window(win.window()) {
        system::apply_window_style(hwnd, true, false, false);
        system::activate_window(hwnd);
    }
}

pub fn show_about(ctrl: &Rc<RefCell<AppController>>) {
    let win = {
        let mut c = ctrl.borrow_mut();
        if let Some(existing) = &c.about_win {
            existing.clone_strong()
        } else {
            let Ok(win) = AboutDialog::new() else {
                return;
            };
            win.set_version_text(SharedString::from(APP_VERSION));
            {
                let win_w = win.as_weak();
                win.on_open_github(move || {
                    system::open_url(GITHUB_URL);
                    if let Some(w) = win_w.upgrade() {
                        let _ = w.hide();
                    }
                });
            }
            {
                let win_w = win.as_weak();
                win.on_close_clicked(move || {
                    if let Some(w) = win_w.upgrade() {
                        let _ = w.hide();
                    }
                });
            }
            win.window()
                .on_close_requested(|| CloseRequestResponse::HideWindow);
            c.about_win = Some(win.clone_strong());
            win
        }
    };

    let _ = win.show();
    if let Some(hwnd) = hwnd_from_slint_window(win.window()) {
        system::apply_window_style(hwnd, true, true, false);
        system::activate_window(hwnd);
    }
}

pub fn show_confirm_dialog(
    ctrl: &Rc<RefCell<AppController>>,
    title: &str,
    message: &str,
    action: ConfirmAction,
) {
    let win = {
        let mut c = ctrl.borrow_mut();
        c.pending_confirm = Some(action);
        if let Some(existing) = &c.confirm_win {
            existing.set_dialog_title(SharedString::from(title));
            existing.set_message(SharedString::from(message));
            existing.clone_strong()
        } else {
            let Ok(win) = ConfirmDialog::new() else {
                return;
            };
            win.set_dialog_title(SharedString::from(title));
            win.set_message(SharedString::from(message));
            {
                let ctrl_c = Rc::clone(ctrl);
                let win_w = win.as_weak();
                win.on_confirmed(move || {
                    if let Some(w) = win_w.upgrade() {
                        let _ = w.hide();
                    }
                    let pending = ctrl_c.borrow_mut().pending_confirm.take();
                    if let Some(act) = pending {
                        execute_confirmed_action(&ctrl_c, act);
                    }
                });
            }
            {
                let ctrl_c = Rc::clone(ctrl);
                let win_w = win.as_weak();
                win.on_cancelled(move || {
                    ctrl_c.borrow_mut().pending_confirm = None;
                    if let Some(w) = win_w.upgrade() {
                        let _ = w.hide();
                    }
                });
            }
            {
                let ctrl_c = Rc::clone(ctrl);
                win.window().on_close_requested(move || {
                    ctrl_c.borrow_mut().pending_confirm = None;
                    CloseRequestResponse::HideWindow
                });
            }
            c.confirm_win = Some(win.clone_strong());
            win
        }
    };

    let _ = win.show();
    if let Some(hwnd) = hwnd_from_slint_window(win.window()) {
        system::apply_window_style(hwnd, true, true, false);
        system::activate_window(hwnd);
    }
}

fn execute_confirmed_action(ctrl: &Rc<RefCell<AppController>>, action: ConfirmAction) {
    match action {
        ConfirmAction::DeletePreset(name) => {
            let deleted = {
                let mut c = ctrl.borrow_mut();
                if c.state.config.delete_preset(&name).is_ok() {
                    c.save_config();
                    if let Some(settings) = &c.settings_win {
                        populate_settings_window(settings, &c);
                    }
                    true
                } else {
                    false
                }
            };
            if deleted {
                show_toast(ctrl, &format!("Preset '{name}' deleted"), 1300);
            }
        }
        ConfirmAction::ClearSaved => {
            {
                let mut c = ctrl.borrow_mut();
                actions::clear_tab(&mut c.state, TabKind::Saved);
                c.save_saved_items();
            }
            show_toast(ctrl, "All Saved have been cleared", 1300);
        }
    }
}
