//! Finding a window by a few typed letters. «диск» finds Discord, and a word typed in the wrong
//! keyboard layout is understood too.

/// Numbers of the matching texts, the best ones first
pub fn find(query: &str, texts: &[&str]) -> Vec<usize> {
    let query = query.trim().to_lowercase();
    let texts: Vec<String> = texts.iter().map(|text| text.to_lowercase()).collect();
    let sounds: Vec<String> = texts.iter().map(|text| sound(text)).collect();
    // exact letters first, the sound and the other layout only when nothing else fits
    for query in [query.clone(), other_layout(&query)] {
        for (query, texts) in [(query.clone(), &texts), (sound(&query), &sounds)] {
            let found = containing(&query, texts);
            if !found.is_empty() {
                return found;
            }
        }
    }
    Vec::new()
}

/// Texts where a word starts with the query go before the rest
fn containing(query: &str, texts: &[String]) -> Vec<usize> {
    if query.is_empty() {
        return Vec::new();
    }
    let starts_word = |text: &str| {
        text.match_indices(query).any(|(at, _)| !text[..at].ends_with(char::is_alphanumeric))
    };
    let mut found: Vec<usize> = (0..texts.len()).filter(|n| texts[*n].contains(query)).collect();
    found.sort_by_key(|n| !starts_word(&texts[*n]));
    found
}

/// Roughly how the text sounds, in Latin letters: «дискорд» and “discord” become the same
fn sound(text: &str) -> String {
    let mut latin = String::new();
    for letter in text.chars() {
        latin.push_str(match letter {
            'а' => "a",
            'б' => "b",
            'в' => "v",
            'г' | 'ґ' => "g",
            'д' => "d",
            'е' | 'ё' | 'э' | 'є' => "e",
            'ж' => "j",
            'з' => "z",
            'и' | 'й' | 'ы' | 'і' | 'ї' => "i",
            'к' => "k",
            'л' => "l",
            'м' => "m",
            'н' => "n",
            'о' => "o",
            'п' => "p",
            'р' => "r",
            'с' => "s",
            'т' => "t",
            'у' => "u",
            'ф' => "f",
            'х' => "h",
            'ц' => "ts",
            'ч' => "ch",
            'ш' | 'щ' => "sh",
            'ъ' | 'ь' => "",
            'ю' => "iu",
            'я' => "ia",
            _ => {
                latin.push(letter);
                continue;
            }
        });
    }
    const SAME: [(&str, &str); 16] = [
        ("ck", "k"),
        ("ch", "h"),
        ("ph", "f"),
        ("oo", "u"),
        ("ou", "u"),
        ("ea", "i"),
        ("ee", "i"),
        ("au", "o"),
        ("x", "ks"),
        ("w", "v"),
        ("q", "k"),
        ("y", "i"),
        ("ce", "se"),
        ("ci", "si"),
        ("c", "k"),
        ("ss", "s"),
    ];
    SAME.iter().fold(latin, |text, (from, to)| text.replace(from, to))
}

/// The same keys in the other layout, English and Russian
fn other_layout(text: &str) -> String {
    const ENGLISH: &str = "qwertyuiop[]asdfghjkl;'zxcvbnm,.`";
    const RUSSIAN: &str = "йцукенгшщзхъфывапролджэячсмитьбюё";
    let swap = |letter: char| {
        let mut pairs = ENGLISH.chars().zip(RUSSIAN.chars());
        pairs.find_map(|(en, ru)| match letter {
            _ if letter == en => Some(ru),
            _ if letter == ru => Some(en),
            _ => None,
        })
    };
    text.chars().map(|letter| swap(letter).unwrap_or(letter)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const WINDOWS: [&str; 9] = [
        "#general | Rust - Discord discord",
        "Новая вкладка - Google Chrome chrome",
        "Документы explorer",
        "Claude claude",
        "Telegram (3) telegram",
        "YouTube - Google Chrome chrome",
        "Book1 - Excel excel",
        "Расписание театра - Блокнот notepad",
        "Steam steamwebhelper",
    ];

    fn first(query: &str) -> Option<&'static str> {
        find(query, &WINDOWS).first().map(|n| WINDOWS[*n].split(' ').next_back().unwrap())
    }

    #[test]
    fn finds_by_sound() {
        for (query, program) in [
            ("диск", "discord"),
            ("дискорд", "discord"),
            ("хром", "chrome"),
            ("клод", "claude"),
            ("телеграм", "telegram"),
            ("эксель", "excel"),
            ("стим", "steamwebhelper"),
            ("dokument", "explorer"),
        ] {
            assert_eq!(first(query), Some(program), "{query}");
        }
        assert_eq!(find("ютуб", &WINDOWS), [5]);
    }

    #[test]
    fn finds_while_the_word_is_being_typed() {
        for word in ["discord", "youtube", "claude", "театр", "документы"] {
            for end in word.char_indices().skip(1).map(|(at, _)| at).chain([word.len()]) {
                assert!(!find(&word[..end], &WINDOWS).is_empty(), "{}", &word[..end]);
            }
        }
    }

    #[test]
    fn finds_in_the_wrong_layout() {
        assert_eq!(first("вшысщкв"), Some("discord")); // discord
        assert_eq!(first("lbcr"), Some("discord")); // диск
        assert_eq!(first("ljrevtyns"), Some("explorer")); // документы
    }

    #[test]
    fn beginnings_of_words_go_first() {
        assert_eq!(find("rom", &["chrome", "the rome"]), [1, 0]);
        assert_eq!(find("  ", &WINDOWS), []);
        assert_eq!(find("zzz", &WINDOWS), []);
    }
}
