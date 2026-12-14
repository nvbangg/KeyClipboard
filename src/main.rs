#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[allow(dead_code)]
mod actions;
#[allow(dead_code)]
mod config;
#[allow(dead_code)]
mod format;
#[allow(dead_code)]
mod paste;
#[allow(dead_code)]
mod state;
#[allow(dead_code)]
mod storage;
#[allow(dead_code)]
mod win32;

slint::include_modules!();

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let open_settings_arg = std::env::args().nth(1).is_some_and(|a| a == "settings");
    let Some(_instance_guard) = win32::single_instance::acquire_single_instance(open_settings_arg)
    else {
        return Ok(());
    };

    let tray = TrayApp::new()?;
    tray.on_exit_app(|| {
        let _ = slint::quit_event_loop();
    });

    slint::run_event_loop_until_quit()?;
    Ok(())
}
