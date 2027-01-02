# Virtual Desktop Switcher

Switch Windows virtual desktops with `Alt+1…9` and move windows between them. One 0.8 MB `.exe`, no runtime, no background polling.

![Windows 11](https://img.shields.io/badge/Windows-11%2024H2%2B-0067C0) ![Rust](https://img.shields.io/badge/Rust-native-orange) ![License](https://img.shields.io/badge/license-free%20for%20noncommercial%20use-2ea44f)

**English** | [Русский](README.ru.md)

![Settings window](docs/settings.png)

## Hotkeys

| Keys | Action |
| --- | --- |
| `Alt+1…9` | Go to desktop 1–9, without the slide animation |
| `Ctrl+Alt+1…9` | Send the active window to desktop N and stay where you are |
| `Ctrl+Alt+<current desktop>` | Bring back the window you sent away last |
| `Shift+Alt+1…9` | Take the active window to desktop N and go with it |
| `Win+Alt` | Overview: all desktops and windows on one screen |

Any combination can be changed in the settings. Modifiers alone, such as `Win+Alt`, work too: they act when released, so `Win+Alt+R` is not affected. These actions have no keys until you set them:

- **Browse:** previous desktop, desktop to the left or right.
- **Desktops:** create, rename, move left or right, remove.
- **Windows:** go to the next desktop together with the window, keep a window or a whole program on all desktops, keep a window on top.

## Overview

Press `Win+Alt`, or use the tray menu or the **Desktop overview** shortcut in the Start menu, which can be pinned to the taskbar.

- Shows all desktops with live pictures of their windows. Click a desktop or a window to go there.
- Type a few letters to find a window and press `Enter` to open it. It also matches by sound, so a Russian «диск» finds Discord, and it understands a word typed in the wrong keyboard layout.
- Drag a window to another desktop or to a new one.
- Drag a desktop by its name to change the order. Click the name or press `F2` to rename it.
- Crosses close windows and remove desktops.
- Arrows, `Enter`, digits, `Delete` and `Esc` work too.

## What else it does

- Opens programs on their own desktops: for example, Telegram always on desktop 3. Move its window there with a hotkey or in the overview, or pick the desktop in the settings. The rule applies when the program starts; windows you open later stay where you opened them.
- Remembers which desktop each program is on and brings them back after a restart or a power cut. A program whose windows are on different desktops is left alone, and so is File Explorer.
- Opens what was open before a restart or a power cut. Soon after sign-in a small window lists the programs that are not running yet, and **Open all** starts them on their desktops. It can also do this without asking, or never: **More settings → Programs → After a restart**. Only programs are opened again, unsaved work is not restored.
- Switches desktops with the mouse wheel over the taskbar (off by default).
- Goes around in a circle: after the last desktop comes the first one (off by default).
- Shows the desktop number on screen for a moment, with the desktop name if you gave it one. It can appear in the center or next to the cursor, in three sizes.
- Shows the current desktop number on the tray icon.
- Returns focus to the window you used last on each desktop.
- Creates missing desktops on demand: with this option on, `Alt+7` works even if you have only three.
- Follows the dark or light theme and the accent color of Windows.
- Starts right at sign-in through Task Scheduler. On the author's PC the Startup folder took 45 seconds to get to it.
- If another program already holds a hotkey, the switcher still gets it.

![Overlay](docs/overlay.png)

## Install

1. Download `VirtualDesktopSwitcher.exe` from [Releases](../../releases).
2. Run it. It copies itself to `%LocalAppData%\VirtualDesktopSwitcher` and starts. Administrator rights are not needed.

Click the tray icon to open the settings. To change a hotkey, click it and press the new one. Right-click the icon to pick, create, rename, move or remove a desktop, to pause and to exit. To update, run the newer `.exe`: your settings stay.

A few rare options live only in `settings.ini` next to the program: `ShowMs` (how long the number stays, in milliseconds), `ShowName` and `TrayNumber` (`0` or `1`). Restart the program after editing the file.

The interface is in English, and in Russian if that is the language of Windows. You can choose the language in **More settings**.

Windows may warn about an unknown publisher, because the file is not signed. Choose **More info → Run anyway**, or build it yourself.

To remove the program, right-click the tray icon and choose **Uninstall…**.

## Requirements

Windows 11 24H2 (build 26100) or newer. Windows has no public API for switching desktops, so a future Windows update may break it until the [winvd](https://github.com/Ciantic/VirtualDesktopAccessor) library catches up.

## Build

You need [Rust](https://rustup.rs) with the MSVC toolchain.

```powershell
.\build.ps1      # dist\VirtualDesktopSwitcher.exe
cargo test
cargo run        # debug copy: runs in place, does not touch the installed one
```

## License

Free for any noncommercial use under the [PolyForm Noncommercial License 1.0.0](LICENSE): use it, change it, share it. For commercial use, [open an issue](../../issues) to agree on terms. Version 0.1.1 and older remain under the MIT License.

Desktop switching is built on [winvd](https://github.com/Ciantic/VirtualDesktopAccessor) by Jari Pennanen. See [third-party licenses](THIRD-PARTY-LICENSES.md).
