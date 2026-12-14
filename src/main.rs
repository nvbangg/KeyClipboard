#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

slint::include_modules!();

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let tray = TrayApp::new()?;
    tray.on_exit_app(|| {
        let _ = slint::quit_event_loop();
    });

    slint::run_event_loop_until_quit()?;
    Ok(())
}
