#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[allow(dead_code)]
mod actions;
#[allow(dead_code)]
mod config;
#[allow(dead_code)]
mod format;
#[allow(dead_code)]
mod state;
#[allow(dead_code)]
mod storage;

slint::include_modules!();

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let tray = TrayApp::new()?;
    tray.on_exit_app(|| {
        let _ = slint::quit_event_loop();
    });

    slint::run_event_loop_until_quit()?;
    Ok(())
}
