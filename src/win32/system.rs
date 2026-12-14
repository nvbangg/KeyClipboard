use std::ffi::c_void;
use std::path::Path;

use windows::Win32::Foundation::{CloseHandle, ERROR_FILE_NOT_FOUND, HWND, POINT, RECT};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint,
};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
    CoTaskMemFree, CoUninitialize, IPersistFile,
};
use windows::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, KEY_SET_VALUE, REG_SZ, RegCloseKey, RegDeleteValueW, RegOpenKeyExW,
    RegSetValueExW,
};
use windows::Win32::System::Threading::{
    OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows::Win32::UI::Shell::{
    FOLDERID_Desktop, IShellLinkW, KNOWN_FOLDER_FLAG, SHGetKnownFolderPath, ShellExecuteW,
    ShellLink,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GWL_EXSTYLE, GetCursorPos, GetForegroundWindow, GetWindowLongPtrW, GetWindowRect,
    GetWindowThreadProcessId, HWND_NOTOPMOST, HWND_TOPMOST, SW_SHOWNORMAL, SWP_FRAMECHANGED,
    SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SetForegroundWindow, SetWindowLongPtrW, SetWindowPos,
    WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
};
use windows::core::{Interface, PCWSTR, PWSTR, w};

fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Toggles `Always On Top` on the currently active foreground window and returns `(app_name, is_pinned)`.
pub fn toggle_always_on_top() -> Option<(String, bool)> {
    unsafe {
        let hwnd = GetForegroundWindow();
        if hwnd.is_invalid() {
            return None;
        }

        let ex_style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
        let currently_top = (ex_style & WS_EX_TOPMOST.0) != 0;
        let insert_after = if currently_top {
            HWND_NOTOPMOST
        } else {
            HWND_TOPMOST
        };
        let _ = SetWindowPos(
            hwnd,
            Some(insert_after),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        );

        let new_ex_style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
        let is_top = (new_ex_style & WS_EX_TOPMOST.0) != 0;
        let app_name = get_window_process_stem(hwnd).unwrap_or_else(|| "Window".to_string());
        Some((app_name, is_top))
    }
}

fn get_window_process_stem(hwnd: HWND) -> Option<String> {
    unsafe {
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if pid == 0 {
            return None;
        }
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = vec![0u16; 1024];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(
            handle,
            PROCESS_NAME_WIN32,
            PWSTR(buf.as_mut_ptr()),
            &mut len,
        )
        .is_ok();
        let _ = CloseHandle(handle);
        if !ok || len == 0 {
            return None;
        }
        let full_path = String::from_utf16_lossy(&buf[..len as usize]);
        Path::new(&full_path)
            .file_stem()
            .and_then(|s| s.to_str())
            .map(String::from)
    }
}

/// Updates `HKCU\Software\Microsoft\Windows\CurrentVersion\Run\KeyClipboard`.
pub fn update_startup_registry(enable: bool) -> Result<(), String> {
    unsafe {
        let mut key = HKEY::default();
        let status = RegOpenKeyExW(
            HKEY_CURRENT_USER,
            w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run"),
            None,
            KEY_SET_VALUE,
            &mut key,
        );
        if status.is_err() {
            return Err(format!("Failed to open Run registry key: {status:?}"));
        }

        let result = if enable {
            let exe = std::env::current_exe()
                .map_err(|e| format!("Failed to resolve executable path: {e}"))?;
            let value = format!("\"{}\"", exe.display());
            let wide = to_wide(&value);
            let bytes = std::slice::from_raw_parts(wide.as_ptr() as *const u8, wide.len() * 2);
            let set_status = RegSetValueExW(key, w!("KeyClipboard"), None, REG_SZ, Some(bytes));
            if set_status.is_err() {
                Err(format!("Failed to write startup value: {set_status:?}"))
            } else {
                Ok(())
            }
        } else {
            let del_status = RegDeleteValueW(key, w!("KeyClipboard"));
            if del_status.is_err() && del_status != ERROR_FILE_NOT_FOUND {
                Err(format!("Failed to remove startup value: {del_status:?}"))
            } else {
                Ok(())
            }
        };

        let _ = RegCloseKey(key);
        result
    }
}

/// Creates `KeyClipboard.lnk` on the user's Desktop with `settings` argument.
pub fn create_desktop_shortcut() -> Result<(), String> {
    unsafe {
        let com_init = CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok();
        let res = (|| -> Result<(), String> {
            let desktop_pwstr = SHGetKnownFolderPath(&FOLDERID_Desktop, KNOWN_FOLDER_FLAG(0), None)
                .map_err(|e| format!("SHGetKnownFolderPath failed: {e}"))?;
            let desktop = desktop_pwstr
                .to_string()
                .map_err(|e| format!("Invalid desktop path: {e}"))?;
            CoTaskMemFree(Some(desktop_pwstr.0 as *const c_void));

            let exe = std::env::current_exe()
                .map_err(|e| format!("Failed to resolve current exe: {e}"))?;
            let exe_str = exe.to_string_lossy();
            let work_dir = exe
                .parent()
                .map(|p| p.to_string_lossy().into_owned())
                .unwrap_or_default();

            let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)
                .map_err(|e| format!("CoCreateInstance(ShellLink) failed: {e}"))?;

            let exe_w = to_wide(&exe_str);
            let dir_w = to_wide(&work_dir);
            let args_w = to_wide("settings");
            let desc_w = to_wide("KeyClipboard - Clipboard Manager");
            let lnk_path_w = to_wide(&format!("{desktop}\\KeyClipboard.lnk"));

            link.SetPath(PCWSTR(exe_w.as_ptr()))
                .map_err(|e| format!("SetPath failed: {e}"))?;
            link.SetWorkingDirectory(PCWSTR(dir_w.as_ptr()))
                .map_err(|e| format!("SetWorkingDirectory failed: {e}"))?;
            link.SetArguments(PCWSTR(args_w.as_ptr()))
                .map_err(|e| format!("SetArguments failed: {e}"))?;
            link.SetDescription(PCWSTR(desc_w.as_ptr()))
                .map_err(|e| format!("SetDescription failed: {e}"))?;
            link.SetIconLocation(PCWSTR(exe_w.as_ptr()), 0)
                .map_err(|e| format!("SetIconLocation failed: {e}"))?;

            let persist: IPersistFile = link
                .cast()
                .map_err(|e| format!("QueryInterface(IPersistFile) failed: {e}"))?;
            persist
                .Save(PCWSTR(lnk_path_w.as_ptr()), true)
                .map_err(|e| format!("IPersistFile::Save failed: {e}"))?;
            Ok(())
        })();

        if com_init {
            CoUninitialize();
        }
        res
    }
}

pub fn open_url(url: &str) {
    let url_w = to_wide(url);
    unsafe {
        ShellExecuteW(
            None,
            w!("open"),
            PCWSTR(url_w.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        );
    }
}

pub fn apply_window_style(
    hwnd_raw: isize,
    always_on_top: bool,
    tool_window: bool,
    no_activate: bool,
) {
    if hwnd_raw == 0 {
        return;
    }
    let hwnd = HWND(hwnd_raw as *mut c_void);
    unsafe {
        let mut ex_style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
        if tool_window {
            ex_style |= WS_EX_TOOLWINDOW.0;
        }
        if no_activate {
            ex_style |= WS_EX_NOACTIVATE.0;
        } else {
            ex_style &= !WS_EX_NOACTIVATE.0;
        }
        SetWindowLongPtrW(hwnd, GWL_EXSTYLE, ex_style as isize);

        let insert_after = if always_on_top {
            HWND_TOPMOST
        } else {
            HWND_NOTOPMOST
        };
        let _ = SetWindowPos(
            hwnd,
            Some(insert_after),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_FRAMECHANGED,
        );
    }
}

/// Centers a toast window on the monitor containing the mouse cursor without stealing focus.
pub fn position_toast_window(hwnd_raw: isize) {
    if hwnd_raw == 0 {
        return;
    }
    let hwnd = HWND(hwnd_raw as *mut c_void);
    unsafe {
        let mut rect = RECT::default();
        if GetWindowRect(hwnd, &mut rect).is_err() {
            return;
        }
        let width = rect.right - rect.left;
        let height = rect.bottom - rect.top;

        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);
        let monitor = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
        let mut info = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if GetMonitorInfoW(monitor, &mut info).as_bool() {
            let work = info.rcWork;
            let x = work.left + (work.right - work.left - width) / 2;
            let y = work.top + (work.bottom - work.top - height) / 2;
            let _ = SetWindowPos(
                hwnd,
                Some(HWND_TOPMOST),
                x,
                y,
                0,
                0,
                SWP_NOSIZE | SWP_NOACTIVATE,
            );
        }
    }
}

pub fn get_foreground_window() -> isize {
    unsafe { GetForegroundWindow().0 as isize }
}

pub fn activate_window(hwnd_raw: isize) {
    if hwnd_raw == 0 {
        return;
    }
    unsafe {
        let _ = SetForegroundWindow(HWND(hwnd_raw as *mut c_void));
    }
}
