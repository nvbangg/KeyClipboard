use windows::Win32::Foundation::{
    CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HANDLE, LPARAM, WPARAM,
};
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::WindowsAndMessaging::{FindWindowW, PostMessageW, WM_APP};
use windows::core::{PCWSTR, w};

pub const MESSAGE_WINDOW_CLASS: PCWSTR = w!("KeyClipboardMessageWindow");
pub const WM_APP_OPEN_SETTINGS: u32 = WM_APP + 1;

pub struct InstanceGuard(HANDLE);

impl Drop for InstanceGuard {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

/// Ensures only one instance of KeyClipboard runs in the current user session.
/// If another instance is already running and `open_settings` is true, sends an IPC message
/// to open its Settings window without restarting (preserving in-memory clipboard history).
pub fn acquire_single_instance(open_settings: bool) -> Option<InstanceGuard> {
    unsafe {
        let handle = CreateMutexW(None, false, w!("Local\\KeyClipboard_SingleInstance")).ok()?;
        if GetLastError() == ERROR_ALREADY_EXISTS {
            let _ = CloseHandle(handle);
            if open_settings
                && let Ok(hwnd) = FindWindowW(MESSAGE_WINDOW_CLASS, PCWSTR::null())
                && !hwnd.is_invalid()
            {
                let _ = PostMessageW(Some(hwnd), WM_APP_OPEN_SETTINGS, WPARAM(0), LPARAM(0));
            }
            return None;
        }
        Some(InstanceGuard(handle))
    }
}
