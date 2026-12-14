use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, OnceLock, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::{
    GetCurrentThread, GetCurrentThreadId, SetThreadPriority, THREAD_PRIORITY_HIGHEST,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, VK_CAPITAL, VK_CONTROL, VK_LCONTROL, VK_LMENU, VK_LSHIFT, VK_LWIN, VK_MENU,
    VK_RCONTROL, VK_RMENU, VK_RSHIFT, VK_RWIN, VK_SHIFT, VK_V,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, DispatchMessageW, GetForegroundWindow, GetMessageW, KBDLLHOOKSTRUCT,
    LLKHF_INJECTED, LLKHF_LOWER_IL_INJECTED, LLKHF_UP, MSG, PostThreadMessageW, SetWindowsHookExW,
    TranslateMessage, UnhookWindowsHookEx, WH_KEYBOARD_LL, WM_KEYDOWN, WM_KEYUP, WM_QUIT,
    WM_SYSKEYDOWN, WM_SYSKEYUP,
};

use crate::state::{FormatMode, TabKind};
use crate::win32::input_sim::{self, MAGIC_INJECT_TAG};

const CAPS_UNUSED_STALE_MS: u64 = 1200;
const CAPS_USED_STALE_MS: u64 = 6000;
const CAPS_OTHER_KEY_STALE_MS: u64 = 1500;
const RAW_TOGGLE_WINDOW_MS: u64 = 250;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HotkeyCommand {
    ShowSettings,
    ToggleAlwaysOnTop,
    SwitchPreset,
    ShowClipboard {
        saved: bool,
    },
    ClearHistory,
    PasteIndex {
        index: isize,
        format_mode: FormatMode,
        tab: TabKind,
    },
    PasteAll {
        format_mode: FormatMode,
        tab: TabKind,
    },
    PasteWithTabSep {
        format_mode: FormatMode,
        tab: TabKind,
    },
    PasteWithEnterSep {
        format_mode: FormatMode,
        tab: TabKind,
    },
    PasteWithTab {
        format_mode: FormatMode,
        tab: TabKind,
        reverse: bool,
    },
    PasteWithBeforeLatest {
        format_latest: bool,
    },
}

enum HookSideEffect {
    ToggleCapsLock,
    SendMenuMask,
    Dispatch(HotkeyCommand),
}

struct HookState {
    caps_held: bool,
    caps_used_as_modifier: bool,
    caps_saw_other_key: bool,
    caps_last_activity: Option<Instant>,
    pending_raw_toggle: bool,
    raw_up_at: Option<Instant>,
    swallowed_vk: [bool; 256],
}

impl HookState {
    const fn new() -> Self {
        Self {
            caps_held: false,
            caps_used_as_modifier: false,
            caps_saw_other_key: false,
            caps_last_activity: None,
            pending_raw_toggle: false,
            raw_up_at: None,
            swallowed_vk: [false; 256],
        }
    }

    fn clear_caps(&mut self) {
        self.caps_held = false;
        self.caps_used_as_modifier = false;
        self.caps_saw_other_key = false;
        self.caps_last_activity = None;
        self.pending_raw_toggle = false;
        self.raw_up_at = None;
    }

    fn is_caps_stale(&self, now: Instant, fg_valid: bool) -> bool {
        if !self.caps_held {
            return false;
        }
        if !fg_valid {
            return true;
        }
        let Some(last) = self.caps_last_activity else {
            return true;
        };
        let elapsed = now.saturating_duration_since(last);
        if !self.caps_used_as_modifier && !self.caps_saw_other_key {
            // While physically held without pressing another key, Windows auto-repeat refreshes
            // `caps_last_activity` within <= 1000ms.
            elapsed > Duration::from_millis(CAPS_UNUSED_STALE_MS)
        } else if self.caps_saw_other_key && !self.caps_used_as_modifier {
            elapsed > Duration::from_millis(CAPS_OTHER_KEY_STALE_MS)
        } else {
            elapsed > Duration::from_millis(CAPS_USED_STALE_MS)
        }
    }
}

struct HookContext {
    replace_win_clip: Arc<AtomicBool>,
    state: Mutex<HookState>,
    tx: mpsc::Sender<HookSideEffect>,
}

static HOOK_CTX: OnceLock<HookContext> = OnceLock::new();

pub struct KeyboardHookHandle {
    thread_id: AtomicU32,
}

impl KeyboardHookHandle {
    pub fn stop(&self) {
        let tid = self.thread_id.swap(0, Ordering::SeqCst);
        if tid != 0 {
            unsafe {
                let _ = PostThreadMessageW(tid, WM_QUIT, WPARAM(0), LPARAM(0));
            }
        }
    }
}

/// Called from the Raw Input (`WM_INPUT`) listener whenever the physical keyboard driver
/// reports `CapsLock` release (`RI_KEY_BREAK`). Guarantees `caps_held` never sticks even if
/// another low-level hook drops `WM_KEYUP`.
pub fn notify_raw_capslock_up() {
    if let Some(ctx) = HOOK_CTX.get() {
        let mut st = ctx.state.lock().unwrap_or_else(|e| e.into_inner());
        if st.caps_held {
            let was_clean_tap = !st.caps_used_as_modifier && !st.caps_saw_other_key;
            st.caps_held = false;
            st.caps_used_as_modifier = false;
            st.caps_saw_other_key = false;
            st.caps_last_activity = None;
            st.pending_raw_toggle = was_clean_tap;
            st.raw_up_at = was_clean_tap.then(Instant::now);
        }
    }
}

/// Starts the dedicated high-priority `WH_KEYBOARD_LL` hook thread and an asynchronous
/// dispatcher thread so the hook callback always returns in microseconds.
pub fn start_keyboard_hook<F>(
    replace_win_clip: Arc<AtomicBool>,
    on_command: F,
) -> KeyboardHookHandle
where
    F: Fn(HotkeyCommand) + Send + Sync + 'static,
{
    let (tx, rx) = mpsc::channel::<HookSideEffect>();

    let _ = HOOK_CTX.set(HookContext {
        replace_win_clip,
        state: Mutex::new(HookState::new()),
        tx,
    });

    thread::Builder::new()
        .name("hotkey-dispatcher".into())
        .spawn(move || {
            while let Ok(effect) = rx.recv() {
                match effect {
                    HookSideEffect::ToggleCapsLock => input_sim::toggle_capslock(),
                    HookSideEffect::SendMenuMask => input_sim::send_menu_mask_key(),
                    HookSideEffect::Dispatch(cmd) => on_command(cmd),
                }
            }
        })
        .expect("Failed to spawn hotkey dispatcher thread");

    let (tid_tx, tid_rx) = mpsc::channel::<u32>();

    thread::Builder::new()
        .name("keyboard-ll-hook".into())
        .spawn(move || unsafe {
            let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_HIGHEST);
            let tid = GetCurrentThreadId();
            let _ = tid_tx.send(tid);

            let hmod = GetModuleHandleW(None).ok().map(Into::into);
            let Ok(hook) =
                SetWindowsHookExW(WH_KEYBOARD_LL, Some(low_level_keyboard_proc), hmod, 0)
            else {
                return;
            };

            let mut msg = MSG::default();
            while GetMessageW(&mut msg, None, 0, 0).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }

            let _ = UnhookWindowsHookEx(hook);
        })
        .expect("Failed to spawn keyboard hook thread");

    let tid = tid_rx.recv().unwrap_or(0);
    KeyboardHookHandle {
        thread_id: AtomicU32::new(tid),
    }
}

fn is_vk_down(vk: u16) -> bool {
    (unsafe { GetAsyncKeyState(vk as i32) } as u16 & 0x8000) != 0
}

fn is_modifier_vk(vk: u32) -> bool {
    matches!(
        vk as u16,
        x if x == VK_CONTROL.0
            || x == VK_LCONTROL.0
            || x == VK_RCONTROL.0
            || x == VK_SHIFT.0
            || x == VK_LSHIFT.0
            || x == VK_RSHIFT.0
            || x == VK_MENU.0
            || x == VK_LMENU.0
            || x == VK_RMENU.0
            || x == VK_LWIN.0
            || x == VK_RWIN.0
    )
}

pub fn map_capslock_hotkey(vk: u32, ctrl: bool, shift: bool, alt: bool) -> Option<HotkeyCommand> {
    match vk {
        // S: Settings / AlwaysOnTop / Switch Preset
        0x53 => match (ctrl, shift, alt) {
            (false, false, false) => Some(HotkeyCommand::ShowSettings),
            (true, false, false) => Some(HotkeyCommand::ToggleAlwaysOnTop),
            (false, false, true) => Some(HotkeyCommand::SwitchPreset),
            _ => None,
        },
        // C: History / Ctrl+C = Clear History / Alt+C = Saved Items
        0x43 => match (ctrl, shift, alt) {
            (false, false, false) => Some(HotkeyCommand::ShowClipboard { saved: false }),
            (true, false, false) => Some(HotkeyCommand::ClearHistory),
            (false, false, true) => Some(HotkeyCommand::ShowClipboard { saved: true }),
            _ => None,
        },
        // Digits 0-9: Paste by Index
        0x30..=0x39 => {
            if ctrl && shift {
                return None;
            }
            let num = if vk == 0x30 {
                10isize
            } else {
                (vk - 0x30) as isize
            };
            let index = if alt { num } else { -num };
            let format_mode = if shift {
                FormatMode::Formatted
            } else {
                FormatMode::Plain
            };
            let tab = if ctrl {
                TabKind::Saved
            } else {
                TabKind::History
            };
            Some(HotkeyCommand::PasteIndex {
                index,
                format_mode,
                tab,
            })
        }
        // A: Paste all
        0x41 => match (ctrl, shift, alt) {
            (false, false, false) => Some(HotkeyCommand::PasteAll {
                format_mode: FormatMode::Plain,
                tab: TabKind::History,
            }),
            (false, true, false) => Some(HotkeyCommand::PasteAll {
                format_mode: FormatMode::Formatted,
                tab: TabKind::History,
            }),
            (true, false, false) => Some(HotkeyCommand::PasteAll {
                format_mode: FormatMode::Plain,
                tab: TabKind::Saved,
            }),
            _ => None,
        },
        // T: Paste all with Tab separator
        0x54 => match (ctrl, shift, alt) {
            (false, false, false) => Some(HotkeyCommand::PasteWithTabSep {
                format_mode: FormatMode::Plain,
                tab: TabKind::History,
            }),
            (false, true, false) => Some(HotkeyCommand::PasteWithTabSep {
                format_mode: FormatMode::Formatted,
                tab: TabKind::History,
            }),
            (true, false, false) => Some(HotkeyCommand::PasteWithTabSep {
                format_mode: FormatMode::Plain,
                tab: TabKind::Saved,
            }),
            _ => None,
        },
        // E: Paste all with Enter separator
        0x45 => match (ctrl, shift, alt) {
            (false, false, false) => Some(HotkeyCommand::PasteWithEnterSep {
                format_mode: FormatMode::Plain,
                tab: TabKind::History,
            }),
            (false, true, false) => Some(HotkeyCommand::PasteWithEnterSep {
                format_mode: FormatMode::Formatted,
                tab: TabKind::History,
            }),
            (true, false, false) => Some(HotkeyCommand::PasteWithEnterSep {
                format_mode: FormatMode::Plain,
                tab: TabKind::Saved,
            }),
            _ => None,
        },
        // V: Paste two items with Tab
        0x56 => match (ctrl, shift, alt) {
            (false, false, false) => Some(HotkeyCommand::PasteWithTab {
                format_mode: FormatMode::Plain,
                tab: TabKind::History,
                reverse: false,
            }),
            (false, true, false) => Some(HotkeyCommand::PasteWithTab {
                format_mode: FormatMode::Formatted,
                tab: TabKind::History,
                reverse: false,
            }),
            (true, false, false) => Some(HotkeyCommand::PasteWithTab {
                format_mode: FormatMode::Plain,
                tab: TabKind::Saved,
                reverse: false,
            }),
            (false, false, true) => Some(HotkeyCommand::PasteWithTab {
                format_mode: FormatMode::Plain,
                tab: TabKind::History,
                reverse: true,
            }),
            (true, false, true) => Some(HotkeyCommand::PasteWithTab {
                format_mode: FormatMode::Plain,
                tab: TabKind::Saved,
                reverse: true,
            }),
            _ => None,
        },
        // B: Paste "secondLatest_latest"
        0x42 => match (ctrl, shift, alt) {
            (false, false, false) => Some(HotkeyCommand::PasteWithBeforeLatest {
                format_latest: false,
            }),
            (false, true, false) => Some(HotkeyCommand::PasteWithBeforeLatest {
                format_latest: true,
            }),
            _ => None,
        },
        _ => None,
    }
}

unsafe extern "system" fn low_level_keyboard_proc(
    code: i32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if code < 0 {
        return unsafe { CallNextHookEx(None, code, wparam, lparam) };
    }

    let info = unsafe { &*(lparam.0 as *const KBDLLHOOKSTRUCT) };
    // Ignore all synthetic/injected keystrokes (our own SendInput, IMEs like UniKey/EVKey, etc.)
    if info.dwExtraInfo == MAGIC_INJECT_TAG
        || info.flags.contains(LLKHF_INJECTED)
        || info.flags.contains(LLKHF_LOWER_IL_INJECTED)
    {
        return unsafe { CallNextHookEx(None, code, wparam, lparam) };
    }

    let Some(ctx) = HOOK_CTX.get() else {
        return unsafe { CallNextHookEx(None, code, wparam, lparam) };
    };

    let msg = wparam.0 as u32;
    let is_up = info.flags.contains(LLKHF_UP) || msg == WM_KEYUP || msg == WM_SYSKEYUP;
    let is_down = !is_up && (msg == WM_KEYDOWN || msg == WM_SYSKEYDOWN);
    let vk = info.vkCode;
    let now = Instant::now();

    if vk == VK_CAPITAL.0 as u32 {
        let mut st = ctx.state.lock().unwrap_or_else(|e| e.into_inner());
        if is_down {
            if !st.caps_held {
                st.caps_held = true;
                st.caps_used_as_modifier = false;
                st.caps_saw_other_key = false;
                st.pending_raw_toggle = false;
                st.raw_up_at = None;
            }
            st.caps_last_activity = Some(now);
            return LRESULT(1);
        }
        if is_up {
            let toggle_from_held =
                st.caps_held && !st.caps_used_as_modifier && !st.caps_saw_other_key;
            let toggle_from_raw = st.pending_raw_toggle
                && st.raw_up_at.is_some_and(|t| {
                    now.saturating_duration_since(t) < Duration::from_millis(RAW_TOGGLE_WINDOW_MS)
                });
            st.clear_caps();
            drop(st);
            if toggle_from_held || toggle_from_raw {
                let _ = ctx.tx.send(HookSideEffect::ToggleCapsLock);
            }
            return LRESULT(1);
        }
    }

    if is_up && (vk as usize) < 256 {
        let mut st = ctx.state.lock().unwrap_or_else(|e| e.into_inner());
        if st.swallowed_vk[vk as usize] {
            st.swallowed_vk[vk as usize] = false;
            return LRESULT(1);
        }
    }

    if is_down {
        let fg_valid = !unsafe { GetForegroundWindow() }.is_invalid();
        let ctrl = is_vk_down(VK_LCONTROL.0) || is_vk_down(VK_RCONTROL.0);
        let shift = is_vk_down(VK_LSHIFT.0) || is_vk_down(VK_RSHIFT.0);
        let alt = is_vk_down(VK_LMENU.0) || is_vk_down(VK_RMENU.0);
        let win = is_vk_down(VK_LWIN.0) || is_vk_down(VK_RWIN.0);

        let caps_held = {
            let mut st = ctx.state.lock().unwrap_or_else(|e| e.into_inner());
            if st.is_caps_stale(now, fg_valid) {
                st.clear_caps();
            }
            st.caps_held
        };

        if caps_held {
            if let Some(cmd) = map_capslock_hotkey(vk, ctrl, shift, alt) {
                {
                    let mut st = ctx.state.lock().unwrap_or_else(|e| e.into_inner());
                    st.caps_used_as_modifier = true;
                    st.caps_last_activity = Some(now);
                    if (vk as usize) < 256 {
                        st.swallowed_vk[vk as usize] = true;
                    }
                }
                if alt {
                    let _ = ctx.tx.send(HookSideEffect::SendMenuMask);
                }
                let _ = ctx.tx.send(HookSideEffect::Dispatch(cmd));
                return LRESULT(1);
            }

            if !is_modifier_vk(vk) {
                let mut st = ctx.state.lock().unwrap_or_else(|e| e.into_inner());
                st.caps_saw_other_key = true;
            }
        }

        // Replace Windows Clipboard (Win+V)
        if !caps_held
            && vk == VK_V.0 as u32
            && win
            && !ctrl
            && !shift
            && !alt
            && ctx.replace_win_clip.load(Ordering::Relaxed)
        {
            {
                let mut st = ctx.state.lock().unwrap_or_else(|e| e.into_inner());
                st.swallowed_vk[vk as usize] = true;
            }
            let _ = ctx.tx.send(HookSideEffect::SendMenuMask);
            let _ = ctx
                .tx
                .send(HookSideEffect::Dispatch(HotkeyCommand::ShowClipboard {
                    saved: false,
                }));
            return LRESULT(1);
        }
    }

    unsafe { CallNextHookEx(None, code, wparam, lparam) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shortcuts_c_matches_guide() {
        assert_eq!(
            map_capslock_hotkey(0x43, false, false, false),
            Some(HotkeyCommand::ShowClipboard { saved: false })
        );
        assert_eq!(
            map_capslock_hotkey(0x43, true, false, false),
            Some(HotkeyCommand::ClearHistory)
        );
        assert_eq!(
            map_capslock_hotkey(0x43, false, false, true),
            Some(HotkeyCommand::ShowClipboard { saved: true })
        );
    }

    #[test]
    fn shortcuts_digits_and_special_modes() {
        assert_eq!(
            map_capslock_hotkey(0x31, false, false, false),
            Some(HotkeyCommand::PasteIndex {
                index: -1,
                format_mode: FormatMode::Plain,
                tab: TabKind::History,
            })
        );
        assert_eq!(
            map_capslock_hotkey(0x30, false, true, true),
            Some(HotkeyCommand::PasteIndex {
                index: 10,
                format_mode: FormatMode::Formatted,
                tab: TabKind::History,
            })
        );
        assert_eq!(
            map_capslock_hotkey(0x35, true, false, true),
            Some(HotkeyCommand::PasteIndex {
                index: 5,
                format_mode: FormatMode::Plain,
                tab: TabKind::Saved,
            })
        );
        assert_eq!(
            map_capslock_hotkey(0x56, true, false, true),
            Some(HotkeyCommand::PasteWithTab {
                format_mode: FormatMode::Plain,
                tab: TabKind::Saved,
                reverse: true,
            })
        );
        assert_eq!(
            map_capslock_hotkey(0x42, false, true, false),
            Some(HotkeyCommand::PasteWithBeforeLatest {
                format_latest: true,
            })
        );
    }

    #[test]
    fn caps_stale_detection_prevents_stuck_state() {
        let mut st = HookState::new();
        let t0 = Instant::now();
        st.caps_held = true;
        st.caps_last_activity = Some(t0);

        assert!(!st.is_caps_stale(t0 + Duration::from_millis(500), true));
        assert!(st.is_caps_stale(t0 + Duration::from_millis(1500), true));
        assert!(st.is_caps_stale(t0 + Duration::from_millis(10), false));

        st.caps_used_as_modifier = true;
        assert!(!st.is_caps_stale(t0 + Duration::from_secs(3), true));
        assert!(st.is_caps_stale(t0 + Duration::from_secs(7), true));
    }
}
