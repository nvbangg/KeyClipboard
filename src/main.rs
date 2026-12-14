#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[allow(dead_code)]
mod actions;
mod config;
mod format;
mod paste;
mod state;
mod storage;
#[allow(dead_code)]
mod ui;
mod win32;

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64};
use std::time::Duration;

use slint::{Timer, TimerMode};

use crate::config::AppConfig;
use crate::paste::PasteWorker;
use crate::state::AppState;
use crate::ui::app_ui::{
    AppController, handle_first_run, handle_hotkey, handle_system_event, setup_tray, show_settings,
};

slint::include_modules!();

thread_local! {
    static APP_CONTROLLER: RefCell<Option<Rc<RefCell<AppController>>>> = const { RefCell::new(None) };
}

fn with_controller(f: impl FnOnce(&Rc<RefCell<AppController>>)) {
    APP_CONTROLLER.with(|slot| {
        if let Some(ctrl) = slot.borrow().as_ref() {
            f(ctrl);
        }
    });
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let open_settings_arg = std::env::args().nth(1).is_some_and(|a| a == "settings");
    let Some(_instance_guard) = win32::single_instance::acquire_single_instance(open_settings_arg)
    else {
        return Ok(());
    };

    let data_dir = AppState::resolve_data_dir();
    let mut state = AppState::new(data_dir);
    if let Ok(cfg) = AppConfig::load_from_file(&state.settings_path()) {
        state.config = cfg;
    }
    let _ = state.config.save_to_file(&state.settings_path());
    let _ = win32::system::update_startup_registry(state.config.auto_start);
    if let Ok(saved) = storage::load_saved(&state.saved_path()) {
        state.saved = saved;
    }

    let is_processing = Arc::new(AtomicBool::new(false));
    let replace_win_clip = Arc::new(AtomicBool::new(state.config.replace_win_clip));
    let monitor_delay_ms = Arc::new(AtomicU64::new(state.config.advanced.monitor_delay));
    let paste_worker = PasteWorker::spawn(Arc::clone(&is_processing));

    let controller = AppController::new(
        state,
        paste_worker,
        Arc::clone(&replace_win_clip),
        Arc::clone(&monitor_delay_ms),
    );
    APP_CONTROLLER.with(|slot| {
        *slot.borrow_mut() = Some(Rc::clone(&controller));
    });

    let msg_handle = Arc::new(win32::clipboard::start_message_listener(
        Arc::clone(&is_processing),
        Arc::clone(&monitor_delay_ms),
        |event| {
            let _ = slint::invoke_from_event_loop(move || {
                with_controller(|ctrl| handle_system_event(ctrl, event));
            });
        },
    ));

    let hook_handle = Arc::new(win32::keyboard_hook::start_keyboard_hook(
        Arc::clone(&replace_win_clip),
        |cmd| {
            let _ = slint::invoke_from_event_loop(move || {
                with_controller(|ctrl| handle_hotkey(ctrl, cmd));
            });
        },
    ));

    let _tray = setup_tray(&controller, {
        let msg_handle = Arc::clone(&msg_handle);
        let hook_handle = Arc::clone(&hook_handle);
        move || {
            hook_handle.stop();
            msg_handle.close();
        }
    })?;

    handle_first_run(&controller);

    let _startup_timer = if open_settings_arg {
        let timer = Timer::default();
        let ctrl_c = Rc::clone(&controller);
        timer.start(
            TimerMode::SingleShot,
            Duration::from_millis(200),
            move || {
                show_settings(&ctrl_c);
            },
        );
        Some(timer)
    } else {
        None
    };

    slint::run_event_loop_until_quit()?;

    hook_handle.stop();
    msg_handle.close();
    Ok(())
}
