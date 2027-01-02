//! Languages. The interface is written in English right in the code; other languages are
//! translations of those phrases.
use crate::config;
use std::fmt::Display;
use windows::Win32::Globalization::GetUserDefaultUILanguage;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Language {
    /// the language of Windows, English if there is no translation
    System,
    English,
    Russian,
}

/// The phrase in the language of the interface
pub fn tr(english: &'static str) -> &'static str {
    let russian = match config::get().language {
        Language::System => is_windows_russian(),
        language => language == Language::Russian,
    };
    if russian { to_russian(english) } else { english }
}

/// The same, with a value in place of every `{}`
pub fn fill(english: &'static str, values: &[&dyn Display]) -> String {
    values.iter().fold(tr(english).to_string(), |text, value| text.replacen("{}", &value.to_string(), 1))
}

fn is_windows_russian() -> bool {
    const RUSSIAN: u16 = 0x19;
    // the lower ten bits are the language, the rest is the country
    unsafe { GetUserDefaultUILanguage() & 0x3FF == RUSSIAN }
}

pub fn to_russian(english: &'static str) -> &'static str {
    RUSSIAN.iter().find(|(known, _)| *known == english).map_or(english, |(_, russian)| russian)
}

const RUSSIAN: &[(&str, &str)] = &[
    // general
    ("Desktop {}", "Стол {}"),
    ("Could not install the program:\n{}", "Не удалось установить программу:\n{}"),
    ("Could not assign:\n{}", "Не удалось назначить:\n{}"),
    (
        "The program is running. Alt + 1…9 switches desktops, Win + Alt shows all of them. Click the icon for settings.",
        "Программа работает. Alt + 1…9 — столы, Win + Alt — обзор, настройки — по щелчку на значке.",
    ),
    ("Uninstall", "Удаление"),
    ("Virtual Desktop Switcher is removed.", "Virtual Desktop Switcher удалён."),
    ("Remove Virtual Desktop Switcher from this computer?", "Удалить Virtual Desktop Switcher с компьютера?"),
    // Start menu
    ("Desktop overview", "Обзор столов"),
    ("All desktops and windows on one screen", "Все столы и окна на одном экране"),
    ("Uninstall Virtual Desktop Switcher", "Удалить"),
    // messages on the screen
    ("This is the only desktop", "Это единственный стол"),
    ("Windows does not allow controlling this window", "Windows не даёт управлять этим окном"),
    ("Windows does not allow moving desktops", "Windows не даёт переставить столы"),
    ("The window is only on this desktop", "Окно только на этом столе"),
    ("The window is on all desktops", "Окно на всех столах"),
    ("The program is no longer on all desktops", "Программа больше не на всех столах"),
    ("The program is on all desktops", "Программа на всех столах"),
    ("The window is no longer on top", "Окно больше не поверх всех"),
    ("The window is on top of others", "Окно поверх всех"),
    ("{} — desktop {}", "{} — стол {}"),
    ("Open a program first", "Сначала откройте программу"),
    // overview and the name of a desktop
    ("New desktop", "Новый стол"),
    ("Type to find a window", "Начните печатать, чтобы найти окно"),
    ("{} — nothing found", "{} — ничего не нашлось"),
    ("Name of desktop {}", "Название стола {}"),
    ("Enter — save, Esc — cancel", "Enter — сохранить, Esc — отмена"),
    // after a restart
    ("Open what was open before?", "Открыть то, что было открыто?"),
    ("Open all", "Открыть всё"),
    ("and {} more", "и ещё {}"),
    // keys
    ("Space", "Пробел"),
    ("key {}", "клавиша {}"),
    // tray icon
    ("paused", "на паузе"),
    ("desktop {}", "стол {}"),
    ("This desktop", "Этот стол"),
    ("Rename", "Назвать"),
    ("Move left", "Сдвинуть влево"),
    ("Move right", "Сдвинуть вправо"),
    ("Remove", "Удалить"),
    ("Settings", "Настройки"),
    ("Pause", "Пауза"),
    ("Uninstall…", "Удалить программу"),
    ("Exit", "Выход"),
    // settings: pages
    ("More settings", "Ещё настройки"),
    ("Browse desktops", "Листать столы"),
    ("Edit desktops", "Изменить столы"),
    ("Windows", "Окна"),
    ("Programs", "Программы"),
    // settings: main
    ("Go to desktop", "Перейти на стол"),
    ("Send window to desktop", "Отправить окно на стол"),
    ("The current desktop number brings it back", "Цифра текущего стола вернёт окно"),
    ("Go there with the window", "Перейти вместе с окном"),
    ("Desktop number on screen", "Номер стола на экране"),
    ("Start with Windows", "Запускать вместе с Windows"),
    // settings: more
    ("Overview, previous, neighbors, mouse wheel", "Обзор, предыдущий, соседние, колесо мыши"),
    ("Create, rename, move, remove", "Создать, назвать, сдвинуть, удалить"),
    ("To the next desktop, to all desktops, on top", "На соседний стол, на все столы, поверх всех"),
    ("Which desktop each one opens on", "Какая на каком столе открывается"),
    ("Size of the number", "Размер номера"),
    ("Theme", "Оформление"),
    ("Language", "Язык"),
    // settings: browse
    ("Previous desktop", "Предыдущий стол"),
    ("Desktop to the left", "Стол слева"),
    ("Desktop to the right", "Стол справа"),
    ("Go around in a circle", "Листать по кругу"),
    ("The first desktop comes after the last", "После последнего стола — первый"),
    ("Switch with the mouse wheel", "Листать колесом мыши"),
    ("When the pointer is over the taskbar", "Когда курсор на панели задач"),
    // settings: edit
    ("Rename this desktop", "Назвать этот стол"),
    ("Move desktop left", "Сдвинуть стол влево"),
    ("Move desktop right", "Сдвинуть стол вправо"),
    ("Remove this desktop", "Удалить этот стол"),
    ("Its windows go to the next one", "Окна перейдут на соседний"),
    ("Create missing desktops", "Создавать недостающие"),
    ("{}7 creates desktops up to the seventh", "{}7 создаст столы до седьмого"),
    // settings: windows
    ("With the window to the left", "С окном на стол слева"),
    ("With the window to the right", "С окном на стол справа"),
    ("Window on all desktops", "Окно на всех столах"),
    ("Press again to undo", "Ещё раз — вернуть как было"),
    ("Program on all desktops", "Программа на всех столах"),
    ("All its windows, new ones too", "Все её окна, и новые тоже"),
    ("Window on top of others", "Окно поверх всех"),
    // settings: programs
    ("Remember where windows are", "Запоминать, где стоят окна"),
    ("After a restart they return to their desktops", "После перезагрузки вернутся на свои столы"),
    ("After a restart", "После перезагрузки"),
    ("Open what was open before", "Открыть то, что было открыто"),
    ("No", "Нет"),
    ("Ask", "Спросить"),
    ("Yes", "Да"),
    ("Shown {}–{} of {}", "Показаны {}–{} из {}"),
    ("A program can always open on its own desktop.", "Программа может всегда открываться на своём столе."),
    (
        "Drag its window in the overview or press “Add”.",
        "Перетащите её окно в обзоре столов или нажмите «Добавить».",
    ),
    ("Remove from the list", "Убрать из списка"),
    ("Desktop {}  ▾", "Стол {}  ▾"),
    // settings: values and buttons
    ("Off", "Нет"),
    ("Center", "В центре"),
    ("At pointer", "У курсора"),
    ("Normal", "Обычный"),
    ("Large", "Крупный"),
    ("Huge", "Огромный"),
    ("Auto", "Авто"),
    ("Dark", "Тёмное"),
    ("Light", "Светлое"),
    ("on", "включено"),
    ("off", "выключено"),
    ("Set", "Задать"),
    ("Press the keys", "Нажмите клавиши"),
    ("For example, Ctrl + 1. Esc — cancel", "Например, Ctrl + 1. Esc — отмена"),
    ("Esc — cancel, Delete — clear", "Esc — отмена, Delete — убрать"),
    ("Needs Ctrl, Alt or Shift and a digit 1–9", "Нужны Ctrl, Alt или Shift и цифра 1–9"),
    ("Add one more key", "Добавьте ещё одну клавишу"),
    ("Add Ctrl or Alt", "Добавьте Ctrl или Alt"),
    ("Already used by another action", "Уже занято другим действием"),
    ("Reset all", "Сбросить всё"),
    (
        "Return all settings to their defaults?\nRules for programs will be removed too.",
        "Вернуть все настройки к начальным?\nПравила для программ тоже удалятся.",
    ),
    ("Done", "Готово"),
    ("Add", "Добавить"),
    ("Next", "Дальше"),
    ("Back", "Назад"),
];

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    /// Phrases given to tr() and fill() in the source code
    fn phrases(dir: &Path, list: &mut Vec<String>) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                phrases(&path, list);
                continue;
            }
            let text = std::fs::read_to_string(&path).unwrap();
            let code = text.split("#[cfg(test)]").next().unwrap();
            for call in ["tr(", "fill("] {
                for (at, _) in code.match_indices(call) {
                    let Some(phrase) = code[at + call.len()..].trim_start().strip_prefix('"') else { continue };
                    list.push(phrase.split('"').next().unwrap().replace("\\n", "\n"));
                }
            }
        }
    }

    #[test]
    fn every_phrase_is_translated() {
        let mut list = Vec::new();
        phrases(&Path::new(env!("CARGO_MANIFEST_DIR")).join("src"), &mut list);
        assert!(list.len() > 90, "{}", list.len());
        for phrase in &list {
            assert!(RUSSIAN.iter().any(|(english, _)| english == phrase), "no translation: {phrase}");
        }
    }

    #[test]
    fn translations_match_the_originals() {
        for (n, (english, russian)) in RUSSIAN.iter().enumerate() {
            assert!(RUSSIAN[..n].iter().all(|(other, _)| other != english), "twice: {english}");
            assert_eq!(english.matches("{}").count(), russian.matches("{}").count(), "{english}");
        }
    }
}
