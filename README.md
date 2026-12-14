# KeyClipboard

> [!NOTE]
> A Clipboard Manager with Advanced features and Hotkeys to replace Windows Clipboard — rewritten in **Rust** (`v2.0.0`)!
>
> *(Looking for the legacy AutoHotkey v2 version? See branch [`v1.11`](https://github.com/nvbangg/KeyClipboard/tree/v1.11).)*

<div align="center">

[![Stars](https://img.shields.io/github/stars/nvbangg/KeyClipboard?label=Star%20this%20repo%20if%20useful%20⭐&logo=github)](https://github.com/nvbangg/KeyClipboard) &ensp; [![Donate](https://img.shields.io/badge/Support%20this%20project-pink?style=social&logo=github-sponsors)](https://nvbangg.github.io/#donate)
<br>👉 Other Tools: [nvbangg-tools](https://github.com/nvbangg/nvbangg-tools)
</div>

## 📌 Highlighted Features

- Keep any window pinned (**Always On Top**)
- **Paste with custom format or with Tab/Enter**
- Paste all or selected items from clipboard
- **Paste multiple form fields at once**
- Edit, reorder, search, or pin clipboard content
- Access features fast **with `CapsLock` hotkeys**
- Standalone native Windows executable (no AutoHotkey runtime required)

![Demo](https://raw.githubusercontent.com/nvbangg/KeyClipboard/main/demo.gif)

## ⬇️ Installation

### Option 1: Download Prebuilt Binary
1. Download and extract [KeyClipboard.zip](https://github.com/nvbangg/KeyClipboard/releases/latest)
2. Run `KeyClipboard.exe`

### Option 2: Build from Source (Windows)
Prerequisites: [Rust](https://rustup.rs/) (`stable-x86_64-pc-windows-msvc`) and Visual Studio C++ Build Tools (MSVC + Windows SDK).

```powershell
git clone https://github.com/nvbangg/KeyClipboard.git
cd KeyClipboard
cargo build --release
```

The standalone executable will be generated at `target\release\KeyClipboard.exe`.

## ▶️ Usage

1. Run `KeyClipboard.exe` (settings and saved items are stored in `data/` next to the executable)
2. Press `CapsLock + S` to open **Settings** and view the shortcut guide
3. Press `CapsLock + C` to open **Clipboard History** (`CapsLock + Alt + C` for **Saved Items**, `CapsLock + Ctrl + C` to **Clear History**)
4. Click the app icon in the system tray to access Settings, Shortcuts, About, or Exit
