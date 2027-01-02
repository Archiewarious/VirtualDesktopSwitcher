//! Settings of the program and the file settings.ini next to the exe.
use crate::hotkeys::{ALT, CTRL, MODS_ONLY, SHIFT, SINGLE, WIN};
use crate::lang::Language;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::fs;
use std::io::Write;
use std::path::PathBuf;

/// A key combination; key = 0 — not set, MODS_ONLY — modifiers alone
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

/// What to do after a restart with the programs that were open
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Reopen {
    Never,
    Ask,
    Always,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Config {
    pub switch_mods: u32,
    pub move_mods: u32,
    pub follow_mods: u32,
    /// one for every action in hotkeys::SINGLE
    pub keys: [Hotkey; SINGLE.len()],
    pub overlay: bool,
    /// size of the overlay in percent
    pub overlay_size: u32,
    /// how long the overlay stays before it fades
    pub overlay_ms: u32,
    pub overlay_name: bool,
    pub overlay_at_cursor: bool,
    pub create_missing: bool,
    /// the first desktop comes after the last
    pub wrap: bool,
    /// the wheel over the taskbar switches desktops
    pub wheel: bool,
    /// remember which desktop each program is on
    pub remember: bool,
    pub reopen: Reopen,
    pub tray_number: bool,
    pub theme: ThemeChoice,
    pub language: Language,
}

/// “Open windows of this program on this desktop”
#[derive(Clone, Debug, PartialEq)]
pub struct Rule {
    /// file name: the path changes with updates
    pub exe: String,
    pub name: String,
    /// number of the desktop, from zero
    pub desktop: u32,
}

const NO_KEY: Hotkey = Hotkey { mods: 0, key: 0 };

/// Only the overview, the first one in SINGLE, has a key from the start
const DEFAULT_KEYS: [Hotkey; SINGLE.len()] = {
    let mut keys = [NO_KEY; SINGLE.len()];
    keys[0] = Hotkey { mods: WIN | ALT, key: MODS_ONLY };
    keys
};

pub const DEFAULT: Config = Config {
    switch_mods: ALT,
    move_mods: CTRL | ALT,
    follow_mods: SHIFT | ALT,
    keys: DEFAULT_KEYS,
    overlay: true,
    overlay_size: 100,
    overlay_ms: 850,
    overlay_name: true,
    overlay_at_cursor: false,
    create_missing: false,
    wrap: false,
    wheel: false,
    remember: true,
    reopen: Reopen::Ask,
    tray_number: true,
    theme: ThemeChoice::System,
    language: Language::System,
};

const FILE: &str = "settings.ini";

thread_local! {
    static CONFIG: Cell<Config> = Cell::new(parse(&read(FILE)));
    static RULES: RefCell<Vec<Rule>> = RefCell::new(parse_rules(&read(FILE)));
}

pub fn get() -> Config {
    CONFIG.get()
}

/// Apply and save
pub fn set(config: Config) {
    let rules = rules();
    CONFIG.set(config);
    write(FILE, &to_ini(&config, &rules));
}

pub fn rules() -> Vec<Rule> {
    RULES.with_borrow(Vec::clone)
}

pub fn set_rules(rules: Vec<Rule>) {
    write(FILE, &to_ini(&get(), &rules));
    RULES.set(rules);
}

// ---- Files next to the exe ----

pub fn write(name: &str, text: &str) {
    // through a temporary file, waiting for the disk: a power cut will not leave half of the settings
    let temp = path(name).with_extension("tmp");
    let write = |mut file: fs::File| file.write_all(text.as_bytes()).and_then(|_| file.sync_all());
    if fs::File::create(&temp).and_then(write).is_ok() {
        let _ = fs::rename(&temp, path(name));
    }
}

pub fn read(name: &str) -> String {
    decode(&fs::read(path(name)).unwrap_or_default())
}

fn path(name: &str) -> PathBuf {
    std::env::current_exe().unwrap_or_default().with_file_name(name)
}

/// Version 0.1 on AutoHotkey could write the file in UTF-16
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

/// “^!vk25”: modifiers and the key code
fn hotkey_to_string(hotkey: Hotkey) -> String {
    match hotkey.key {
        0 => String::new(),
        key => format!("{}vk{key:02X}", mods_to_string(hotkey.mods)),
    }
}

fn hotkey_from_string(text: &str) -> Hotkey {
    let parsed = text.split_once("vk").and_then(|(mods, key)| {
        let key = u32::from_str_radix(key.trim(), 16).ok().filter(|key| (1..=255).contains(key))?;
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
    // an empty value means that the key was cleared, a missing one that nobody touched it
    let key = |i: usize| values.get(SINGLE[i].1).map_or(DEFAULT.keys[i], |text| hotkey_from_string(text));
    let mut config = Config {
        keys: std::array::from_fn(key),
        overlay: flag("Enabled", DEFAULT.overlay),
        overlay_size: number("Size", DEFAULT.overlay_size, 50, 300),
        overlay_ms: number("ShowMs", DEFAULT.overlay_ms, 200, 10_000),
        overlay_name: flag("ShowName", DEFAULT.overlay_name),
        overlay_at_cursor: flag("AtCursor", DEFAULT.overlay_at_cursor),
        create_missing: flag("CreateMissing", DEFAULT.create_missing),
        wrap: flag("Wrap", DEFAULT.wrap),
        wheel: flag("Wheel", DEFAULT.wheel),
        remember: flag("Remember", DEFAULT.remember),
        reopen: match text("Reopen") {
            "no" => Reopen::Never,
            "yes" => Reopen::Always,
            _ => Reopen::Ask,
        },
        tray_number: flag("TrayNumber", DEFAULT.tray_number),
        theme: match text("Theme") {
            "dark" => ThemeChoice::Dark,
            "light" => ThemeChoice::Light,
            _ => ThemeChoice::System,
        },
        language: match text("Language") {
            "en" => Language::English,
            "ru" => Language::Russian,
            _ => Language::System,
        },
        ..DEFAULT
    };
    // empty or overlapping combinations are replaced with the defaults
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

/// “Rule1=3|telegram.exe|Telegram Desktop”: desktop, file, name
fn parse_rules(text: &str) -> Vec<Rule> {
    let values = text.lines().filter_map(|line| line.split_once('='));
    let rules = values.filter(|(key, _)| key.trim().starts_with("Rule"));
    let parse = |value: &str| {
        let mut parts = value.trim().splitn(3, '|');
        let desktop = parts.next()?.parse::<u32>().ok()?.checked_sub(1)?;
        let exe = parts.next().filter(|exe| !exe.is_empty())?.to_string();
        let name = parts.next().filter(|name| !name.is_empty()).unwrap_or(&exe).to_string();
        Some(Rule { exe, name, desktop })
    };
    rules.filter_map(|(_, value)| parse(value)).collect()
}

fn to_ini(c: &Config, rules: &[Rule]) -> String {
    let theme = match c.theme {
        ThemeChoice::System => "system",
        ThemeChoice::Dark => "dark",
        ThemeChoice::Light => "light",
    };
    let language = match c.language {
        Language::System => "system",
        Language::English => "en",
        Language::Russian => "ru",
    };
    let reopen = match c.reopen {
        Reopen::Never => "no",
        Reopen::Ask => "ask",
        Reopen::Always => "yes",
    };
    let on = |value: bool| (value as u8).to_string();
    let mut text = String::new();
    let mut section = |name: &str, rows: &[(&str, String)]| {
        text += &format!("[{name}]\r\n");
        rows.iter().for_each(|(key, value)| text += &format!("{key}={value}\r\n"));
    };
    let mut keys = vec![
        ("SwitchMods", mods_to_string(c.switch_mods)),
        ("MoveMods", mods_to_string(c.move_mods)),
        ("FollowMods", mods_to_string(c.follow_mods)),
    ];
    keys.extend(SINGLE.iter().zip(c.keys).map(|((_, name), hotkey)| (*name, hotkey_to_string(hotkey))));
    section("Hotkeys", &keys);
    section(
        "Overlay",
        &[
            ("Enabled", on(c.overlay)),
            ("Size", c.overlay_size.to_string()),
            ("ShowMs", c.overlay_ms.to_string()),
            ("ShowName", on(c.overlay_name)),
            ("AtCursor", on(c.overlay_at_cursor)),
        ],
    );
    section(
        "General",
        &[
            ("CreateMissing", on(c.create_missing)),
            ("Wrap", on(c.wrap)),
            ("Wheel", on(c.wheel)),
            ("Remember", on(c.remember)),
            ("Reopen", reopen.to_string()),
            ("TrayNumber", on(c.tray_number)),
            ("Theme", theme.to_string()),
            ("Language", language.to_string()),
        ],
    );
    let names: Vec<String> = (1..=rules.len()).map(|number| format!("Rule{number}")).collect();
    let rules: Vec<(&str, String)> = (names.iter().map(String::as_str))
        .zip(rules.iter().map(|rule| format!("{}|{}|{}", rule.desktop + 1, rule.exe, rule.name)))
        .collect();
    section("Programs", &rules);
    text
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hotkeys::{key_index, Action};

    #[test]
    fn saved_config_reads_back() {
        let config = Config {
            switch_mods: CTRL | SHIFT,
            keys: std::array::from_fn(|i| Hotkey { mods: CTRL | ALT, key: 0x70 + i as u32 }),
            overlay: false,
            overlay_size: 200,
            overlay_ms: 3000,
            overlay_at_cursor: true,
            create_missing: true,
            wrap: true,
            wheel: true,
            remember: false,
            reopen: Reopen::Always,
            tray_number: false,
            theme: ThemeChoice::Light,
            language: Language::Russian,
            ..DEFAULT
        };
        let rule = |exe: &str, name: &str, desktop| Rule { exe: exe.into(), name: name.into(), desktop };
        let rules = vec![rule("Telegram.exe", "Telegram Desktop", 2), rule("a=b.exe", "A = B | C", 0)];
        let text = to_ini(&config, &rules);
        assert_eq!(parse(&text), config);
        assert_eq!(parse_rules(&text), rules);
        assert_eq!(parse(&to_ini(&DEFAULT, &[])), DEFAULT);
    }

    #[test]
    fn broken_rules_are_skipped() {
        let text = "Rule1=\nRule2=0|a.exe|A\nRule3=x|a.exe|A\nRule4=2||A\nRule5=2|a.exe\n";
        assert_eq!(parse_rules(text), vec![Rule { exe: "a.exe".into(), name: "a.exe".into(), desktop: 1 }]);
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
    fn overview_has_a_key_until_it_is_cleared() {
        let overview = |text: &str| parse(text).keys[key_index(Action::Overview)];
        let default = Hotkey { mods: WIN | ALT, key: MODS_ONLY };
        assert_eq!(overview(""), default);
        assert_eq!(overview("Overview="), NO_KEY);
        assert_eq!(overview("Overview=^!vk25"), Hotkey { mods: CTRL | ALT, key: 0x25 });
        assert_eq!(DEFAULT.keys.iter().filter(|hotkey| **hotkey != NO_KEY).count(), 1);
    }

    #[test]
    fn broken_values_fall_back_to_defaults() {
        assert_eq!(parse(""), DEFAULT);
        assert_eq!(parse("SwitchMods=\nMoveMods=^!\nFollowMods=+!"), DEFAULT);
        assert_eq!(parse("SwitchMods=^!\nMoveMods=!^\nFollowMods=+!\nEnabled=yes\nSize=big"), DEFAULT);
        assert_eq!(parse("Size=99999").overlay_size, 300);
        assert_eq!(hotkey_from_string("^!vkZZ"), NO_KEY);
        assert_eq!(hotkey_from_string("^!vk1FF"), NO_KEY);
    }
}
