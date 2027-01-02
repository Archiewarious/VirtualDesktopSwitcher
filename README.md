# Virtual Desktop Switcher

Switch Windows virtual desktops with `Alt+1…9` and move windows between them. One 0.6 MB `.exe`, no runtime, no background polling.

![Windows 11](https://img.shields.io/badge/Windows-11%2024H2%2B-0067C0) ![Rust](https://img.shields.io/badge/Rust-native-orange) ![License](https://img.shields.io/badge/license-free%20for%20noncommercial%20use-2ea44f)

[По-русски](#по-русски)

![Settings: main screen and more settings](docs/settings.png)

## Hotkeys

| Keys | Action |
| --- | --- |
| `Alt+1…9` | Go to desktop 1–9, without the slide animation |
| `Ctrl+Alt+1…9` | Send the active window to desktop N and stay where you are |
| `Ctrl+Alt+<current desktop>` | Bring back the window you sent away last |
| `Shift+Alt+1…9` | Take the active window to desktop N and go with it |

Any combination can be changed in the settings. These actions have no keys until you set them (modifiers alone, such as `Win+Alt`, work too):

- **Browse:** overview of all desktops, previous desktop, desktop to the left or right.
- **Desktops:** create, rename, move left or right, remove.
- **Windows:** go to the next desktop together with the window, keep a window or a whole program on all desktops, keep a window on top.

## What else it does

- Shows all desktops on one screen with live pictures of their windows. Click a desktop or a window to go there, drag a window to move it to another desktop or to a new one. Crosses close windows and remove desktops. Arrows, Enter, digits, Delete and Esc work too. Open it with a hotkey, from the tray menu or with the "Обзор столов" shortcut in the Start menu, which can be pinned to the taskbar.
- Opens programs on their own desktops: for example, Telegram always on desktop 3. Move its window there with a hotkey or in the overview, or pick the desktop in the settings. The rule applies when the program starts; windows you open later stay where you opened them.
- Remembers which desktop each program is on and brings them back after a restart or a power cut. A program whose windows are on different desktops is left alone, and so is File Explorer.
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

The interface is in Russian for now.

Windows may warn about an unknown publisher, because the file is not signed. Choose **More info → Run anyway**, or build it yourself.

To remove the program, right-click the tray icon and choose **Удалить программу** (Uninstall).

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

---

# По-русски

Переключение виртуальных рабочих столов Windows по `Alt+1…9` и перенос окон между ними. Один `.exe` на 0,6 МБ, ничего дополнительно ставить не нужно.

## Клавиши

| Клавиши | Что делают |
| --- | --- |
| `Alt+1…9` | Перейти на стол 1–9, без анимации |
| `Ctrl+Alt+1…9` | Отправить активное окно на стол N, самому остаться |
| `Ctrl+Alt+<текущий стол>` | Вернуть окно, отправленное последним |
| `Shift+Alt+1…9` | Забрать окно на стол N и перейти вместе с ним |

Любое сочетание можно поменять в настройках. Там же можно назначить клавиши остальным действиям, изначально они ничего не занимают (подойдут и одни модификаторы, например `Win+Alt`):

- **Листать столы:** обзор всех столов, предыдущий стол, стол слева, стол справа.
- **Изменить столы:** создать, назвать, сдвинуть влево или вправо, удалить.
- **Окна:** перейти на соседний стол вместе с окном, показывать окно или всю программу на всех столах, держать окно поверх всех.

## Что ещё умеет

- Показывает все столы на одном экране с живыми картинками окон. Щелчок по столу или окну переходит туда, окно можно перетащить на другой стол или на новый. Крестики закрывают окна и удаляют столы. Работают и стрелки, Enter, цифры, Delete, Esc. Открывается клавишей, из меню значка или ярлыком «Обзор столов» из меню «Пуск», его можно закрепить на панели задач.
- Открывает программы на своих столах: например, Telegram всегда на столе 3. Перенесите его окно туда клавишами или в обзоре либо выберите стол в настройках. Правило действует при запуске программы, окна, открытые позже, остаются там, где их открыли.
- Помнит, на каком столе стоит каждая программа, и возвращает их туда после перезагрузки или отключения света. Программы, у которых окна на разных столах, и папки Проводника не трогает.
- Листает столы колесом мыши над панелью задач (включается в настройках).
- Листает по кругу: после последнего стола идёт первый (включается в настройках).
- Ненадолго показывает номер стола на экране и его название, если оно задано. Показывать можно в центре или у курсора, размеров три.
- Показывает номер текущего стола на значке в трее.
- Возвращает фокус окну, с которым вы работали на этом столе.
- По желанию создаёт недостающие столы: `Alt+7` сработает, даже если столов всего три.
- Берёт тёмную или светлую тему и цвет из Windows.
- Запускается сразу при входе в Windows через Планировщик заданий. Из папки автозагрузки на ПК автора программа стартовала только через 45 секунд.
- Если сочетание уже занято другой программой, переключатель всё равно его получит.

## Установка

1. Скачайте `VirtualDesktopSwitcher.exe` со страницы [Releases](../../releases).
2. Запустите. Программа скопирует себя в `%LocalAppData%\VirtualDesktopSwitcher` и начнёт работать. Права администратора не нужны.

Щелчок по значку в трее открывает настройки. Чтобы сменить сочетание, щёлкните по нему и нажмите новое. По правой кнопке — список столов, создание, переименование, перестановка и удаление, пауза и выход. Чтобы обновиться, запустите новый `.exe`: настройки сохранятся.

Несколько редких параметров есть только в файле `settings.ini` рядом с программой: `ShowMs` (сколько миллисекунд держится номер), `ShowName` (название стола) и `TrayNumber` (номер на значке), последние два — `0` или `1`. После правки файла запустите программу заново.

Windows может предупредить о неизвестном издателе: файл не подписан. Выберите **Подробнее → Выполнить в любом случае** или соберите программу сами.

Удаление: правая кнопка на значке → **Удалить программу**.

Нужна Windows 11 24H2 (сборка 26100) или новее.

## Лицензия

Бесплатно для любого некоммерческого использования: [PolyForm Noncommercial 1.0.0](LICENSE). Можно пользоваться, менять и делиться. Для коммерческого использования [напишите в Issues](../../issues). Версия 0.1.1 и более ранние остаются под MIT.
