use std::mem::size_of;

use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBD_EVENT_FLAGS, KEYBDINPUT,
    KEYEVENTF_KEYUP, MAPVK_VK_TO_VSC, MapVirtualKeyW, SendInput, VIRTUAL_KEY, VK_CAPITAL,
    VK_LCONTROL, VK_LMENU, VK_LSHIFT, VK_LWIN, VK_RCONTROL, VK_RETURN, VK_RMENU, VK_RSHIFT,
    VK_RWIN, VK_TAB, VK_V,
};

/// Tag placed in `KEYBDINPUT.dwExtraInfo` so our low-level keyboard hook ignores injected keys.
pub const MAGIC_INJECT_TAG: usize = 0x4B43_4C49;
const VK_MENU_MASK: VIRTUAL_KEY = VIRTUAL_KEY(0xE8);

fn is_key_down(vk: VIRTUAL_KEY) -> bool {
    (unsafe { GetAsyncKeyState(vk.0 as i32) } as u16 & 0x8000) != 0
}

fn key_event(vk: VIRTUAL_KEY, key_up: bool) -> INPUT {
    let scan = unsafe { MapVirtualKeyW(vk.0 as u32, MAPVK_VK_TO_VSC) } as u16;
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: vk,
                wScan: scan,
                dwFlags: if key_up {
                    KEYEVENTF_KEYUP
                } else {
                    KEYBD_EVENT_FLAGS(0)
                },
                time: 0,
                dwExtraInfo: MAGIC_INJECT_TAG,
            },
        },
    }
}

fn send(inputs: &[INPUT]) {
    if inputs.is_empty() {
        return;
    }
    unsafe {
        SendInput(inputs, size_of::<INPUT>() as i32);
    }
}

fn push_neutralize_modifiers(inputs: &mut Vec<INPUT>, release_ctrl: bool) {
    let alt_down = is_key_down(VK_LMENU) || is_key_down(VK_RMENU);
    let win_down = is_key_down(VK_LWIN) || is_key_down(VK_RWIN);
    if alt_down || win_down {
        // Mask Alt/Win release so target app menu bar or Windows Start Menu is not triggered.
        inputs.push(key_event(VK_MENU_MASK, false));
        inputs.push(key_event(VK_MENU_MASK, true));
    }

    for vk in [VK_LSHIFT, VK_RSHIFT, VK_LMENU, VK_RMENU, VK_LWIN, VK_RWIN] {
        if is_key_down(vk) {
            inputs.push(key_event(vk, true));
        }
    }
    if release_ctrl {
        for vk in [VK_LCONTROL, VK_RCONTROL] {
            if is_key_down(vk) {
                inputs.push(key_event(vk, true));
            }
        }
    }
}

pub fn send_ctrl_v() {
    let mut inputs = Vec::with_capacity(14);
    push_neutralize_modifiers(&mut inputs, false);

    let ctrl_already_down = is_key_down(VK_LCONTROL) || is_key_down(VK_RCONTROL);
    if !ctrl_already_down {
        inputs.push(key_event(VK_LCONTROL, false));
    }
    inputs.push(key_event(VK_V, false));
    inputs.push(key_event(VK_V, true));
    if !ctrl_already_down {
        inputs.push(key_event(VK_LCONTROL, true));
    }
    send(&inputs);
}

pub fn send_tab() {
    let mut inputs = Vec::with_capacity(12);
    push_neutralize_modifiers(&mut inputs, true);
    inputs.push(key_event(VK_TAB, false));
    inputs.push(key_event(VK_TAB, true));
    send(&inputs);
}

pub fn send_enter() {
    let mut inputs = Vec::with_capacity(12);
    push_neutralize_modifiers(&mut inputs, true);
    inputs.push(key_event(VK_RETURN, false));
    inputs.push(key_event(VK_RETURN, true));
    send(&inputs);
}

pub fn toggle_capslock() {
    send(&[key_event(VK_CAPITAL, false), key_event(VK_CAPITAL, true)]);
}

pub fn send_menu_mask_key() {
    send(&[
        key_event(VK_MENU_MASK, false),
        key_event(VK_MENU_MASK, true),
    ]);
}
