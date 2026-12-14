# KeyClipboard

> [!NOTE]
> A Clipboard Manager with Advanced features and Hotkeys to replace Windows Clipboard — rewritten in **Rust** (`v2.0.0`)!
>
> *(Looking for the legacy AutoHotkey v2 version? See branch [`v1.11`](https://github.com/nvbangg/KeyClipboard/tree/v1.11).)*

<div align="center"><i>

Maintained with ❤️ by **[@nvbangg](https://github.com/nvbangg)**

[![Typing SVG](https://readme-typing-svg.demolab.com?font=Fira+Code&duration=1500&pause=1000&color=FF4F81&center=true&vCenter=true&width=490&lines=%E2%AD%90+Star+this+repo+if+you+find+it+useful)](https://github.com/nvbangg/KeyClipboard)

</i></div>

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
1. Download `KeyClipboard.exe` from [Latest Release](https://github.com/nvbangg/KeyClipboard/releases/latest)
2. Run `KeyClipboard.exe` (standalone executable, no runtime installation required)

### Option 2: Build from Source (Windows)
Prerequisites: [Rust](https://rustup.rs/) (`stable-x86_64-pc-windows-msvc`) and Visual Studio C++ Build Tools (MSVC + Windows SDK).

```powershell
git clone https://github.com/nvbangg/KeyClipboard
cd KeyClipboard
cargo build --release
```

The standalone executable will be generated at `target\release\KeyClipboard.exe`.

## ▶️ Usage

1. Run `KeyClipboard.exe` (settings and saved items are stored in `data/` next to the executable)
2. Press `CapsLock + S` to open **Settings** and view the shortcut guide
3. Press `CapsLock + C` to open **Clipboard History** (`CapsLock + Alt + C` for **Saved Items**, `CapsLock + Ctrl + C` to **Clear History**)
4. Click the app icon in the system tray to access Settings, Shortcuts, About, or Exit
