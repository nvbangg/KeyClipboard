use std::ffi::c_void;
use std::mem::size_of;
use std::ptr;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};
use std::thread;
use std::time::Duration;

use windows::Win32::Foundation::{
    GetLastError, GlobalFree, HANDLE, HGLOBAL, HWND, LPARAM, LRESULT, WPARAM,
};
use windows::Win32::System::DataExchange::{
    AddClipboardFormatListener, CloseClipboard, EmptyClipboard, EnumClipboardFormats,
    GetClipboardData, GetClipboardSequenceNumber, IsClipboardFormatAvailable, OpenClipboard,
    RemoveClipboardFormatListener, SetClipboardData,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Memory::{
    GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock,
};
use windows::Win32::UI::Input::{
    GetRawInputData, HRAWINPUT, RAWINPUT, RAWINPUTDEVICE, RAWINPUTHEADER, RID_INPUT,
    RIDEV_INPUTSINK, RIM_TYPEKEYBOARD, RegisterRawInputDevices,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetMessageW, HWND_MESSAGE,
    KillTimer, MSG, PostMessageW, PostQuitMessage, RI_KEY_BREAK, RegisterClassW, SetTimer,
    TranslateMessage, WINDOW_EX_STYLE, WINDOW_STYLE, WM_CLIPBOARDUPDATE, WM_CLOSE, WM_DESTROY,
    WM_INPUT, WM_TIMER, WNDCLASSW,
};
use windows::core::PCWSTR;

use crate::state::ClipboardSnapshot;
use crate::win32::keyboard_hook;
use crate::win32::single_instance::{MESSAGE_WINDOW_CLASS, WM_APP_OPEN_SETTINGS};

const CF_UNICODETEXT: u32 = 13;
const CF_HDROP: u32 = 15;
const MAX_FORMAT_BYTES: usize = 16 * 1024 * 1024;
const MAX_SNAPSHOT_BYTES: usize = 32 * 1024 * 1024;
const TIMER_CLIPBOARD_DEBOUNCE: usize = 1;

#[derive(Debug)]
pub enum SystemEvent {
    ClipboardCopied {
        text: String,
        original: Option<ClipboardSnapshot>,
    },
    OpenSettings,
}

type EventCallback = Box<dyn Fn(SystemEvent) + Send + Sync + 'static>;

struct ListenerContext {
    is_processing: Arc<AtomicBool>,
    monitor_delay_ms: Arc<AtomicU64>,
    last_seq: AtomicU32,
    on_event: EventCallback,
}

static LISTENER_CTX: OnceLock<ListenerContext> = OnceLock::new();

pub struct MessageWindowHandle {
    hwnd: isize,
}

impl MessageWindowHandle {
    pub fn close(&self) {
        if self.hwnd != 0 {
            unsafe {
                let _ = PostMessageW(
                    Some(HWND(self.hwnd as *mut c_void)),
                    WM_CLOSE,
                    WPARAM(0),
                    LPARAM(0),
                );
            }
        }
    }
}

struct ClipboardGuard;

impl ClipboardGuard {
    fn open() -> Result<Self, String> {
        for _ in 0..15 {
            if unsafe { OpenClipboard(None) }.is_ok() {
                return Ok(Self);
            }
            thread::sleep(Duration::from_millis(15));
        }
        Err(format!("Failed to open clipboard (err={:?})", unsafe {
            GetLastError()
        }))
    }
}

impl Drop for ClipboardGuard {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseClipboard();
        }
    }
}

/// Filters out GDI/owner-display/private formats whose handles are NOT `HGLOBAL` memory blocks.
fn is_hglobal_format(fmt: u32) -> bool {
    !matches!(
        fmt,
        2          // CF_BITMAP
        | 3        // CF_METAFILEPICT
        | 9        // CF_PALETTE
        | 14       // CF_ENHMETAFILE
        | 0x0080..=0x008E // CF_OWNERDISPLAY & CF_DSP*
        | 0x0200..=0x03FF // CF_PRIVATE* & CF_GDIOBJ*
    )
}

pub fn capture_snapshot() -> Option<ClipboardSnapshot> {
    let _guard = ClipboardGuard::open().ok()?;
    capture_snapshot_locked()
}

fn capture_snapshot_locked() -> Option<ClipboardSnapshot> {
    let mut formats = Vec::new();
    let mut total_bytes = 0usize;
    let mut fmt = 0u32;

    loop {
        fmt = unsafe { EnumClipboardFormats(fmt) };
        if fmt == 0 {
            break;
        }
        if !is_hglobal_format(fmt) {
            continue;
        }

        let Ok(handle) = (unsafe { GetClipboardData(fmt) }) else {
            continue;
        };
        if handle.is_invalid() {
            continue;
        }

        let hglobal = HGLOBAL(handle.0);
        let size = unsafe { GlobalSize(hglobal) };
        if size == 0 || size > MAX_FORMAT_BYTES || total_bytes + size > MAX_SNAPSHOT_BYTES {
            continue;
        }

        let ptr = unsafe { GlobalLock(hglobal) } as *const u8;
        if ptr.is_null() {
            continue;
        }
        let bytes = unsafe { std::slice::from_raw_parts(ptr, size) }.to_vec();
        unsafe {
            let _ = GlobalUnlock(hglobal);
        }

        total_bytes += bytes.len();
        formats.push((fmt, bytes));
    }

    (!formats.is_empty()).then_some(ClipboardSnapshot { formats })
}

fn read_unicode_text_locked() -> Option<String> {
    let handle = unsafe { GetClipboardData(CF_UNICODETEXT) }.ok()?;
    if handle.is_invalid() {
        return None;
    }
    let hglobal = HGLOBAL(handle.0);
    let size = unsafe { GlobalSize(hglobal) };
    if size < 2 {
        return None;
    }
    let ptr = unsafe { GlobalLock(hglobal) } as *const u16;
    if ptr.is_null() {
        return None;
    }
    let max_units = size / 2;
    let slice = unsafe { std::slice::from_raw_parts(ptr, max_units) };
    let nul_pos = slice.iter().position(|&c| c == 0).unwrap_or(slice.len());
    let text = String::from_utf16_lossy(&slice[..nul_pos]);
    unsafe {
        let _ = GlobalUnlock(hglobal);
    }
    (!text.is_empty()).then_some(text)
}

/// Reads current clipboard text + full format snapshot for history tracking.
/// Ignores file-drop copies (`CF_HDROP`), matching KeyClipboard v1.11.
pub fn read_clipboard_for_history() -> Option<(String, Option<ClipboardSnapshot>)> {
    let _guard = ClipboardGuard::open().ok()?;
    if unsafe { IsClipboardFormatAvailable(CF_HDROP) }.is_ok() {
        return None;
    }
    if unsafe { IsClipboardFormatAvailable(CF_UNICODETEXT) }.is_err() {
        return None;
    }
    let text = read_unicode_text_locked()?;
    let snapshot = capture_snapshot_locked();
    Some((text, snapshot))
}

pub fn set_clipboard_text(text: &str) -> Result<(), String> {
    let _guard = ClipboardGuard::open()?;
    unsafe {
        EmptyClipboard().map_err(|e| format!("EmptyClipboard failed: {e}"))?;
    }
    let mut utf16: Vec<u16> = text.encode_utf16().collect();
    utf16.push(0);
    let byte_len = utf16.len() * 2;
    set_hglobal_format_locked(CF_UNICODETEXT, unsafe {
        std::slice::from_raw_parts(utf16.as_ptr() as *const u8, byte_len)
    })
}

pub fn restore_snapshot(snapshot: &ClipboardSnapshot) -> Result<(), String> {
    let _guard = ClipboardGuard::open()?;
    unsafe {
        EmptyClipboard().map_err(|e| format!("EmptyClipboard failed: {e}"))?;
    }
    for (fmt, bytes) in &snapshot.formats {
        let _ = set_hglobal_format_locked(*fmt, bytes);
    }
    Ok(())
}

fn set_hglobal_format_locked(fmt: u32, bytes: &[u8]) -> Result<(), String> {
    if bytes.is_empty() {
        return Ok(());
    }
    unsafe {
        let hglobal = GlobalAlloc(GMEM_MOVEABLE, bytes.len())
            .map_err(|e| format!("GlobalAlloc failed: {e}"))?;
        let dst = GlobalLock(hglobal) as *mut u8;
        if dst.is_null() {
            let _ = GlobalFree(Some(hglobal));
            return Err("GlobalLock failed".to_string());
        }
        ptr::copy_nonoverlapping(bytes.as_ptr(), dst, bytes.len());
        let _ = GlobalUnlock(hglobal);

        if SetClipboardData(fmt, Some(HANDLE(hglobal.0))).is_err() {
            let _ = GlobalFree(Some(hglobal));
            return Err(format!("SetClipboardData({fmt}) failed"));
        }
    }
    Ok(())
}

pub fn sync_last_sequence() {
    if let Some(ctx) = LISTENER_CTX.get() {
        let seq = unsafe { GetClipboardSequenceNumber() };
        ctx.last_seq.store(seq, Ordering::SeqCst);
    }
}

/// Starts a dedicated background thread hosting a hidden `HWND_MESSAGE` window
/// for event-driven clipboard monitoring (`WM_CLIPBOARDUPDATE`) and single-instance IPC.
pub fn start_message_listener<F>(
    is_processing: Arc<AtomicBool>,
    monitor_delay_ms: Arc<AtomicU64>,
    on_event: F,
) -> MessageWindowHandle
where
    F: Fn(SystemEvent) + Send + Sync + 'static,
{
    let initial_seq = unsafe { GetClipboardSequenceNumber() };
    let _ = LISTENER_CTX.set(ListenerContext {
        is_processing,
        monitor_delay_ms,
        last_seq: AtomicU32::new(initial_seq),
        on_event: Box::new(on_event),
    });

    let (tx, rx) = std::sync::mpsc::channel::<isize>();

    thread::Builder::new()
        .name("clipboard-ipc-listener".into())
        .spawn(move || unsafe {
            let hinstance = GetModuleHandleW(None).unwrap_or_default();
            let wc = WNDCLASSW {
                lpfnWndProc: Some(message_wnd_proc),
                hInstance: hinstance.into(),
                lpszClassName: MESSAGE_WINDOW_CLASS,
                ..Default::default()
            };
            RegisterClassW(&wc);

            let hwnd = CreateWindowExW(
                WINDOW_EX_STYLE(0),
                MESSAGE_WINDOW_CLASS,
                PCWSTR::null(),
                WINDOW_STYLE(0),
                0,
                0,
                0,
                0,
                Some(HWND_MESSAGE),
                None,
                Some(hinstance.into()),
                None,
            )
            .unwrap_or_default();

            let _ = tx.send(hwnd.0 as isize);
            if hwnd.is_invalid() {
                return;
            }

            let _ = AddClipboardFormatListener(hwnd);

            let raw_keyboard = [RAWINPUTDEVICE {
                usUsagePage: 0x01,
                usUsage: 0x06,
                dwFlags: RIDEV_INPUTSINK,
                hwndTarget: hwnd,
            }];
            let _ = RegisterRawInputDevices(&raw_keyboard, size_of::<RAWINPUTDEVICE>() as u32);

            let mut msg = MSG::default();
            while GetMessageW(&mut msg, None, 0, 0).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }

            let _ = RemoveClipboardFormatListener(hwnd);
        })
        .expect("Failed to spawn clipboard listener thread");

    let hwnd = rx.recv().unwrap_or(0);
    MessageWindowHandle { hwnd }
}

unsafe extern "system" fn message_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_CLIPBOARDUPDATE => {
            if let Some(ctx) = LISTENER_CTX.get() {
                let seq = unsafe { GetClipboardSequenceNumber() };
                if ctx.is_processing.load(Ordering::SeqCst) {
                    ctx.last_seq.store(seq, Ordering::SeqCst);
                } else {
                    let delay = ctx.monitor_delay_ms.load(Ordering::Relaxed).clamp(10, 5000) as u32;
                    unsafe {
                        SetTimer(Some(hwnd), TIMER_CLIPBOARD_DEBOUNCE, delay, None);
                    }
                }
            }
            LRESULT(0)
        }
        WM_TIMER if wparam.0 == TIMER_CLIPBOARD_DEBOUNCE => {
            unsafe {
                let _ = KillTimer(Some(hwnd), TIMER_CLIPBOARD_DEBOUNCE);
            }
            if let Some(ctx) = LISTENER_CTX.get() {
                let seq = unsafe { GetClipboardSequenceNumber() };
                if ctx.is_processing.load(Ordering::SeqCst) {
                    ctx.last_seq.store(seq, Ordering::SeqCst);
                } else if ctx.last_seq.swap(seq, Ordering::SeqCst) != seq
                    && let Some((text, original)) = read_clipboard_for_history()
                {
                    (ctx.on_event)(SystemEvent::ClipboardCopied { text, original });
                }
            }
            LRESULT(0)
        }
        WM_INPUT => {
            let mut raw = RAWINPUT::default();
            let mut size = size_of::<RAWINPUT>() as u32;
            let got = unsafe {
                GetRawInputData(
                    HRAWINPUT(lparam.0 as *mut c_void),
                    RID_INPUT,
                    Some(&mut raw as *mut RAWINPUT as *mut c_void),
                    &mut size,
                    size_of::<RAWINPUTHEADER>() as u32,
                )
            };
            if got != u32::MAX && raw.header.dwType == RIM_TYPEKEYBOARD.0 {
                let kb = unsafe { raw.data.keyboard };
                if (kb.VKey == 0x14 || kb.MakeCode == 0x3A) && (kb.Flags as u32 & RI_KEY_BREAK) != 0
                {
                    keyboard_hook::notify_raw_capslock_up();
                }
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_APP_OPEN_SETTINGS => {
            if let Some(ctx) = LISTENER_CTX.get() {
                (ctx.on_event)(SystemEvent::OpenSettings);
            }
            LRESULT(0)
        }
        WM_CLOSE => {
            unsafe {
                let _ = DestroyWindow(hwnd);
            }
            LRESULT(0)
        }
        WM_DESTROY => {
            unsafe { PostQuitMessage(0) };
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}
