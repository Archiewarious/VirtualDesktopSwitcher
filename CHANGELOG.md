# Changelog

All notable changes to this project are documented here.
The format is based on [Keep a Changelog](https://keepachangelog.com/),
and this project adheres to [Semantic Versioning](https://semver.org/).
While the version is `0.x`, the project is in early development and anything may change.

## [Unreleased]

### Changed
- License changed from PolyForm Noncommercial 1.0.0 back to MIT.

## [0.9.0-beta] - 2027-01-02

### Added
- After a restart or a power cut a small window offers to open the programs that were open
  before. One button starts them all, and each goes to its own desktop. In the settings it can
  be made automatic or turned off.

## [0.8.0-beta] - 2027-01-02

### Added
- The interface is in English. Russian is used when Windows is in Russian, and the language
  can be chosen in the settings.
- Overview: click a desktop name to rename it, or press `F2`.
- Overview: drag a desktop by its name to change the order.
- Overview: type a few letters to find a window, `Enter` opens it. The search also matches
  by sound and understands a word typed in the wrong keyboard layout.

### Changed
- `Win+Alt` opens the overview right after the first installation. Hotkeys of existing
  installations stay as they are.
- Source code comments are in English.

## [0.7.0-beta] - 2027-01-02

### Added
- Overview: close a window with the cross above it or with the middle mouse button.
- Overview: remove a desktop with the cross above it. Its windows go to the next desktop.
- Overview opens and closes with a smooth animation: the desktop shrinks into the grid
  and grows back. It is off when animation effects are off in Windows settings.
- Hotkeys made of modifiers only, for example `Win+Alt` for the overview. They work when
  the keys are released, so `Win+Alt+R` and the like are not affected.
- "Обзор столов" shortcut in the Start menu opens the overview. It can be pinned to
  the taskbar.

### Changed
- Window titles in the overview are above the pictures.
- Program rules follow their desktops when desktops are moved or removed.

## [0.6.0-beta] - 2027-01-02

### Added
- Remembers which desktop each program is on. After a restart or a power cut
  programs open on the same desktops. Can be turned off on the Programs page.
- A window moved to another desktop, with a hotkey or in the overview, makes a rule:
  the program always opens there from now on. File Explorer is never remembered.

### Changed
- The settings window no longer appears on the taskbar, only the tray icon stays.

### Fixed
- A program with a long splash screen could open on the wrong desktop.
- Windows that open at sign-in before the switcher starts now also go to their desktops.

## [0.5.0-beta] - 2027-01-02

### Added
- Overview: all desktops on one screen with live pictures of their windows.
  Click to go to a desktop or a window, drag a window to another desktop or to
  a new one. Opens with a hotkey (not set by default) or from the tray menu.

## [0.4.0-beta] - 2027-01-02

### Added
- Program rules: a program always opens on its own desktop.
- Create, rename, move and remove desktops with hotkeys or from the tray menu.
- Go to the next desktop together with the active window.
- Keep a whole program on all desktops, keep a window on top of the others.
- Mouse wheel over the taskbar switches desktops (off by default).
- Option to go around in a circle when browsing desktops.
- "Reset all" asks for confirmation.

### Changed
- "More settings" is split into four short screens.

### Fixed
- "Previous desktop" and the remembered window of each desktop stay correct
  after desktops are moved or removed.

## [0.3.0-beta] - 2027-01-02

### Changed
- Simpler settings window: five main settings on one screen, the rest behind
  one button. No tabs, cards or key caps.
- Help and error messages appear right under the setting they belong to.
- One setting decides whether the desktop number is shown and where.
- Shorter tray menu. Autostart is switched in the settings window.

### Removed
- "Restart" in the tray menu.
- Overlay duration, desktop name and tray number switches. They still work in
  `settings.ini`.

## [0.2.0-beta] - 2027-01-02

Rewritten in Rust as a single native program. Hotkeys and `settings.ini` from
0.1.x keep working.

### Added
- New settings window with dark and light themes. Changes apply at once, and a
  hotkey is set by pressing it.
- Optional hotkeys: previous desktop, desktop to the left or right, window on
  all desktops.
- Current desktop number on the tray icon, list of desktops in the tray menu.
- Overlay options: size, duration, position (center or next to the cursor),
  desktop name. The overlay also appears when something else switches the desktop.
- Option to create missing desktops.
- Running the program a second time opens the settings of the running copy.

### Changed
- AutoHotkey and VirtualDesktopAccessor.dll are gone: one `.exe` of about
  0.5 MB instead of 1.6 MB plus a DLL.
- Autostart moved from the Startup folder to Task Scheduler, so the program
  starts right at sign-in instead of up to a minute later.
- Hotkeys respond even when the CPU is fully loaded.
- Holding a "move window" hotkey moves one window instead of one after another.
- Running a newer `.exe` closes the installed copy and updates it.
- License changed from MIT to PolyForm Noncommercial 1.0.0.

### Fixed
- Recall (`Ctrl+Alt+<current desktop>`) works: the old version could not see
  windows on other desktops and silently did nothing.
- Saving the settings no longer swaps the "move" and "move and follow" combos.
- The overlay is centered at any display scale and lets clicks through.

## [0.1.1-beta] - 2026-07-05

First public beta release. (0.1.0-beta was pulled before use — it crashed with
"Target window not found" when moving a window while none was active.)

### Added
- Switch desktops with `Alt+1…9`, move the active window with `Ctrl+Alt+1…9`,
  move-and-follow with `Shift+Alt+1…9`.
- **Recall**: `Ctrl+Alt+<current desktop>` brings the last-moved window back to
  the current desktop.
- On-screen overlay with the desktop number and position dots, shown on the
  monitor under the cursor, with a smooth fade-out.
- Focus memory: restores focus to the last active window on each desktop.
- Tray menu: settings, pause hotkeys, autostart toggle, restart, uninstall.
- Settings window to rebind the modifier combos; stored in `settings.ini`.
- Self-installing / self-uninstalling portable `.exe` (bundles
  VirtualDesktopAccessor.dll); no AutoHotkey install required.
- `build.ps1` to compile the exe and optionally refresh the bundled DLL.

### Fixed
- Move-then-recall now works: the plain move remembers the window it moved, and
  a move to the current desktop recalls it (previously a window sent away could
  not be brought back).
- Hotkeys are registered from an ordered list, so no action is silently dropped
  when modifier combos collide.
- Malformed `settings.ini` no longer crashes startup; modifier strings are
  canonicalized and validated on load.
- Guards against acting on the wrong window during asynchronous desktop
  switches; stale focus timers are cancelled on rapid switching.
- Desktop-count guard: hotkeys for non-existent desktops no longer no-op while
  the overlay falsely reports success.
- Moving/following a window while no window is active (e.g. focus on the
  desktop) no longer crashes with "Target window not found" — the move is
  simply skipped.

[0.9.0-beta]: https://github.com/Archiewarious/VirtualDesktopSwitcher/releases/tag/v0.9.0-beta
[0.8.0-beta]: https://github.com/Archiewarious/VirtualDesktopSwitcher/releases/tag/v0.8.0-beta
[0.7.0-beta]: https://github.com/Archiewarious/VirtualDesktopSwitcher/releases/tag/v0.7.0-beta
[0.6.0-beta]: https://github.com/Archiewarious/VirtualDesktopSwitcher/releases/tag/v0.6.0-beta
[0.5.0-beta]: https://github.com/Archiewarious/VirtualDesktopSwitcher/releases/tag/v0.5.0-beta
[0.4.0-beta]: https://github.com/Archiewarious/VirtualDesktopSwitcher/releases/tag/v0.4.0-beta
[0.3.0-beta]: https://github.com/Archiewarious/VirtualDesktopSwitcher/releases/tag/v0.3.0-beta
[0.2.0-beta]: https://github.com/Archiewarious/VirtualDesktopSwitcher/releases/tag/v0.2.0-beta
[0.1.1-beta]: https://github.com/Archiewarious/VirtualDesktopSwitcher/releases/tag/v0.1.1-beta
