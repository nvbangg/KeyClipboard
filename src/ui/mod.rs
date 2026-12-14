pub mod app_ui;
pub mod clipboard_ui;

use raw_window_handle::{HasWindowHandle, RawWindowHandle};

pub fn hwnd_from_slint_window(window: &slint::Window) -> Option<isize> {
    let handle = window.window_handle();
    let raw = handle.window_handle().ok()?.as_raw();
    match raw {
        RawWindowHandle::Win32(win32) => Some(win32.hwnd.get()),
        _ => None,
    }
}
