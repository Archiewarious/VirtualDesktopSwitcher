//! Настройки программы и файл settings.ini рядом с exe.
use crate::hotkeys::{ALT, CTRL, SHIFT, WIN};
use std::cell::Cell;
use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;

/// Сочетание клавиш; key = 0 — не задано
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Hotkey {
    pub mods: u32,
    pub key: u32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ThemeChoice {
    System,
    Dark,
    Light,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Config {
    pub switch_mods: u32,
    pub move_mods: u32,
    pub follow_mods: u32,
    pub previous: Hotkey,
    pub left: Hotkey,
    pub right: Hotkey,
    pub pin: Hotkey,
    pub overlay: bool,
    /// размер оверлея в процентах
    pub overlay_size: u32,
    /// сколько держать оверлей до затухания
    pub overlay_ms: u32,
    pub overlay_name: bool,
    pub overlay_at_cursor: bool,
    pub create_missing: bool,
    pub tray_number: bool,
    pub theme: ThemeChoice,
}

const NO_KEY: Hotkey = Hotkey { mods: 0, key: 0 };

pub const DEFAULT: Config = Config {
    switch_mods: ALT,
    move_mods: CTRL | ALT,
    follow_mods: SHIFT | ALT,
    previous: NO_KEY,
    left: NO_KEY,
    right: NO_KEY,
    pin: NO_KEY,
    overlay: true,
    overlay_size: 100,
    overlay_ms: 850,
    overlay_name: true,
    overlay_at_cursor: false,
    create_missing: false,
    tray_number: true,
    theme: ThemeChoice::System,
};

thread_local! {
    static CONFIG: Cell<Config> = Cell::new(load());
}

pub fn get() -> Config {
    CONFIG.get()
}

/// Применить и сохранить
pub fn set(config: Config) {
    CONFIG.set(config);
    // через временный файл: обрыв питания не оставит половину настроек
    let temp = path().with_extension("tmp");
    if fs::write(&temp, to_ini(&config)).is_ok() {
        let _ = fs::rename(&temp, path());
    }
}

fn path() -> PathBuf {
    std::env::current_exe().unwrap_or_default().with_file_name("settings.ini")
}

fn load() -> Config {
    parse(&decode(&fs::read(path()).unwrap_or_default()))
}

/// Версия 0.1 на AutoHotkey могла записать файл в UTF-16
fn decode(bytes: &[u8]) -> String {
    match bytes {
        [0xFF, 0xFE, rest @ ..] => {
            let units: Vec<u16> =
                rest.chunks_exact(2).map(|pair| u16::from_le_bytes([pair[0], pair[1]])).collect();
            String::from_utf16_lossy(&units)
        }
        _ => String::from_utf8_lossy(bytes).into_owned(),
    }
}

const SYMBOLS: [(char, u32); 4] = [('+', SHIFT), ('^', CTRL), ('!', ALT), ('#', WIN)];

fn mods_to_string(mods: u32) -> String {
    SYMBOLS.iter().filter(|(_, bit)| mods & bit != 0).map(|(ch, _)| ch).collect()
}

fn mods_from_string(text: &str) -> u32 {
    SYMBOLS.iter().filter(|(ch, _)| text.contains(*ch)).fold(0, |mods, (_, bit)| mods | bit)
}

/// «^!vk25» — модификаторы и код клавиши
fn hotkey_to_string(hotkey: Hotkey) -> String {
    match hotkey.key {
        0 => String::new(),
        key => format!("{}vk{key:02X}", mods_to_string(hotkey.mods)),
    }
}

fn hotkey_from_string(text: &str) -> Hotkey {
    let parsed = text.split_once("vk").and_then(|(mods, key)| {
        let key = u32::from_str_radix(key.trim(), 16).ok().filter(|key| (1..255).contains(key))?;
        Some(Hotkey { mods: mods_from_string(mods), key })
    });
    parsed.unwrap_or(NO_KEY)
}

fn parse(text: &str) -> Config {
    let values: HashMap<&str, &str> = text
        .lines()
        .filter_map(|line| line.split_once('='))
        .map(|(key, value)| (key.trim(), value.trim()))
        .collect();
    let text = |key: &str| values.get(key).copied().unwrap_or("");
    let flag = |key: &str, default: bool| text(key).parse::<i64>().map_or(default, |value| value != 0);
    let number = |key: &str, default: u32, min: u32, max: u32| {
        text(key).parse().map_or(default, |value: u32| value.clamp(min, max))
    };
    let mut config = Config {
        previous: hotkey_from_string(text("Previous")),
        left: hotkey_from_string(text("Left")),
        right: hotkey_from_string(text("Right")),
        pin: hotkey_from_string(text("Pin")),
        overlay: flag("Enabled", DEFAULT.overlay),
        overlay_size: number("Size", DEFAULT.overlay_size, 50, 300),
        overlay_ms: number("ShowMs", DEFAULT.overlay_ms, 200, 10_000),
        overlay_name: flag("ShowName", DEFAULT.overlay_name),
        overlay_at_cursor: flag("AtCursor", DEFAULT.overlay_at_cursor),
        create_missing: flag("CreateMissing", DEFAULT.create_missing),
        tray_number: flag("TrayNumber", DEFAULT.tray_number),
        theme: match text("Theme") {
            "dark" => ThemeChoice::Dark,
            "light" => ThemeChoice::Light,
            _ => ThemeChoice::System,
        },
        ..DEFAULT
    };
    // пустые или пересекающиеся сочетания заменяются значениями по умолчанию
    let (s, m, f) = (
        mods_from_string(text("SwitchMods")),
        mods_from_string(text("MoveMods")),
        mods_from_string(text("FollowMods")),
    );
    if s != 0 && m != 0 && f != 0 && s != m && s != f && m != f {
        (config.switch_mods, config.move_mods, config.follow_mods) = (s, m, f);
    }
    config
}

fn to_ini(c: &Config) -> String {
    let theme = match c.theme {
        ThemeChoice::System => "system",
        ThemeChoice::Dark => "dark",
        ThemeChoice::Light => "light",
    };
    let rows = [
        ("[Hotkeys]", String::new()),
        ("SwitchMods", mods_to_string(c.switch_mods)),
        ("MoveMods", mods_to_string(c.move_mods)),
        ("FollowMods", mods_to_string(c.follow_mods)),
        ("Previous", hotkey_to_string(c.previous)),
        ("Left", hotkey_to_string(c.left)),
        ("Right", hotkey_to_string(c.right)),
        ("Pin", hotkey_to_string(c.pin)),
        ("[Overlay]", String::new()),
        ("Enabled", (c.overlay as u8).to_string()),
        ("Size", c.overlay_size.to_string()),
        ("ShowMs", c.overlay_ms.to_string()),
        ("ShowName", (c.overlay_name as u8).to_string()),
        ("AtCursor", (c.overlay_at_cursor as u8).to_string()),
        ("[General]", String::new()),
        ("CreateMissing", (c.create_missing as u8).to_string()),
        ("TrayNumber", (c.tray_number as u8).to_string()),
        ("Theme", theme.to_string()),
    ];
    rows.iter()
        .map(|(key, value)| match key.starts_with('[') {
            true => format!("{key}\r\n"),
            false => format!("{key}={value}\r\n"),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saved_config_reads_back() {
        let config = Config {
            switch_mods: CTRL | SHIFT,
            previous: Hotkey { mods: ALT, key: 0xC0 },
            pin: Hotkey { mods: 0, key: 0x7B },
            overlay: false,
            overlay_size: 200,
            overlay_ms: 3000,
            overlay_at_cursor: true,
            create_missing: true,
            tray_number: false,
            theme: ThemeChoice::Light,
            ..DEFAULT
        };
        assert_eq!(parse(&to_ini(&config)), config);
        assert_eq!(parse(&to_ini(&DEFAULT)), DEFAULT);
    }

    #[test]
    fn reads_file_of_older_versions() {
        let old = "[Hotkeys]\r\nSwitchMods=^+\r\nMoveMods=!^\r\nFollowMods=!\r\n[Overlay]\r\nEnabled=0\r\n";
        let config = parse(old);
        assert_eq!((config.switch_mods, config.move_mods, config.follow_mods), (CTRL | SHIFT, CTRL | ALT, ALT));
        assert!(!config.overlay);
        assert_eq!(config.overlay_size, 100);
        let utf16: Vec<u8> =
            [0xFF, 0xFE].into_iter().chain(old.encode_utf16().flat_map(u16::to_le_bytes)).collect();
        assert_eq!(parse(&decode(&utf16)), config);
    }

    #[test]
    fn broken_values_fall_back_to_defaults() {
        assert_eq!(parse(""), DEFAULT);
        assert_eq!(parse("SwitchMods=\nMoveMods=^!\nFollowMods=+!"), DEFAULT);
        assert_eq!(parse("SwitchMods=^!\nMoveMods=!^\nFollowMods=+!\nEnabled=да\nSize=много"), DEFAULT);
        assert_eq!(parse("Size=99999").overlay_size, 300);
        assert_eq!(hotkey_from_string("^!vkZZ"), NO_KEY);
        assert_eq!(hotkey_from_string("^!vk1FF"), NO_KEY);
    }
}
