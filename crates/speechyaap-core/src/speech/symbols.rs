//! Punctuation/symbol processing (NVDA's `characterProcessing` + `symbols.dic`).

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum SymbolLevel {
    None = 0,
    #[default]
    Some = 1,
    Most = 2,
    All = 3,
}

impl SymbolLevel {
    pub fn next(self) -> Self {
        match self {
            SymbolLevel::None => SymbolLevel::Some,
            SymbolLevel::Some => SymbolLevel::Most,
            SymbolLevel::Most => SymbolLevel::All,
            SymbolLevel::All => SymbolLevel::None,
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            SymbolLevel::None => "none",
            SymbolLevel::Some => "some",
            SymbolLevel::Most => "most",
            SymbolLevel::All => "all",
        }
    }
}

use SymbolLevel as L;

/// (symbol, spoken name, minimum level at which it is spoken inside text,
/// preserve: keep the raw char for the synth's prosody when not spoken).
const SYMBOLS: &[(char, &str, SymbolLevel, bool)] = &[
    ('.', "dot", L::All, true),
    (',', "comma", L::All, true),
    ('!', "bang", L::All, true),
    ('?', "question", L::All, true),
    (';', "semi", L::Most, true),
    (':', "colon", L::Most, true),
    ('@', "at", L::Some, false),
    ('#', "number", L::Some, false),
    ('$', "dollar", L::All, false),
    ('%', "percent", L::Some, false),
    ('&', "and", L::Some, false),
    ('*', "star", L::Some, false),
    ('(', "left paren", L::Most, false),
    (')', "right paren", L::Most, false),
    ('-', "dash", L::Most, false),
    ('_', "line", L::Most, false),
    ('+', "plus", L::Some, false),
    ('=', "equals", L::Some, false),
    ('/', "slash", L::Some, false),
    ('\\', "backslash", L::Most, false),
    ('[', "left bracket", L::Most, false),
    (']', "right bracket", L::Most, false),
    ('{', "left brace", L::Most, false),
    ('}', "right brace", L::Most, false),
    ('<', "less", L::Some, false),
    ('>', "greater", L::Some, false),
    ('"', "quote", L::Most, false),
    ('\'', "tick", L::All, true),
    ('`', "graav", L::All, false),
    ('~', "tilda", L::All, false),
    ('^', "caret", L::Most, false),
    ('|', "bar", L::Most, false),
    ('•', "bullet", L::Some, false),
    ('…', "dot dot dot", L::All, true),
    ('–', "en dash", L::Most, false),
    ('—', "em dash", L::Most, false),
    ('©', "copyright", L::Some, false),
    ('®', "registered", L::Some, false),
    ('™', "trademark", L::Some, false),
    ('°', "degrees", L::Some, false),
    ('±', "plus or minus", L::Some, false),
    ('×', "times", L::Some, false),
    ('÷', "divided by", L::Some, false),
    ('€', "euro", L::Some, false),
    ('£', "pound", L::Some, false),
    ('¥', "yen", L::Some, false),
    ('¢', "cents", L::Some, false),
    ('§', "section", L::Some, false),
    ('¶', "pilcrow", L::Some, false),
    ('→', "right arrow", L::Some, false),
    ('←', "left arrow", L::Some, false),
    ('↑', "up arrow", L::Some, false),
    ('↓', "down arrow", L::Some, false),
    ('✓', "check", L::Some, false),
    ('✔', "check", L::Some, false),
    ('✗', "cross", L::Some, false),
    ('∞', "infinity", L::Some, false),
    ('≠', "not equal", L::Some, false),
    ('≤', "less than or equal", L::Some, false),
    ('≥', "greater than or equal", L::Some, false),
    ('√', "square root", L::Some, false),
    ('π', "pi", L::Some, false),
    ('\u{2018}', "left tick", L::All, true),
    ('\u{2019}', "right tick", L::All, true),
    ('\u{201C}', "left quote", L::Most, false),
    ('\u{201D}', "right quote", L::Most, false),
];

fn lookup(c: char) -> Option<(&'static str, SymbolLevel, bool)> {
    SYMBOLS.iter().find(|(s, ..)| *s == c).map(|(_, n, l, p)| (*n, *l, *p))
}

/// Process running text for speech at `level`.
pub fn process(text: &str, level: SymbolLevel) -> String {
    let mut out = String::with_capacity(text.len() + 16);
    let chars: Vec<char> = text.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        // Collapse runs of the same symbol ("-----" -> "5 dash").
        let mut run = 1;
        while i + run < chars.len() && chars[i + run] == c && lookup(c).is_some() {
            run += 1;
        }
        match lookup(c) {
            Some((name, min, preserve)) => {
                // Apostrophes/decimal points inside words are part of the word.
                let inner = i > 0 && i + 1 < chars.len() && chars[i - 1].is_alphanumeric() && chars[i + 1].is_alphanumeric();
                if inner && matches!(c, '\'' | '\u{2019}' | '.' | ',') && level < L::All {
                    out.push(c);
                } else if level >= min {
                    out.push(' ');
                    if run > 3 {
                        out.push_str(&format!("{run} {name}"));
                    } else {
                        for k in 0..run {
                            if k > 0 {
                                out.push(' ');
                            }
                            out.push_str(name);
                        }
                    }
                    out.push(' ');
                    if preserve && matches!(c, '.' | ',' | '!' | '?' | ';' | ':') {
                        out.push(c);
                    }
                } else if preserve {
                    out.push(c);
                } else {
                    out.push(' ');
                }
                i += run;
                continue;
            }
            None => out.push(c),
        }
        i += 1;
    }
    collapse_spaces(&out)
}

fn collapse_spaces(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut prev_space = true;
    for c in s.chars() {
        if c.is_whitespace() {
            if !prev_space {
                out.push(' ');
            }
            prev_space = true;
        } else {
            out.push(c);
            prev_space = false;
        }
    }
    while out.ends_with(' ') {
        out.pop();
    }
    out
}

static SAY_CAP: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

/// Whether a capital letter is announced with "cap" (`speech.say_cap_before_capitals`).
pub fn set_say_cap(on: bool) {
    SAY_CAP.store(on, std::sync::atomic::Ordering::Relaxed);
}

fn cap_prefix(word: impl std::fmt::Display) -> String {
    if SAY_CAP.load(std::sync::atomic::Ordering::Relaxed) {
        format!("cap {word}")
    } else {
        word.to_string()
    }
}

/// Name for a single character, as spoken when moving by character.
pub fn char_name(c: char) -> String {
    match c {
        ' ' => "space".into(),
        '\t' => "tab".into(),
        '\n' | '\r' => "blank".into(),
        '\u{a0}' => "no-break space".into(),
        _ => {
            if let Some((name, ..)) = lookup(c) {
                return name.into();
            }
            if c.is_uppercase() {
                return cap_prefix(c.to_lowercase());
            }
            if c.is_control() {
                return format!("control {}", c as u32);
            }
            c.to_string()
        }
    }
}

const NATO: [&str; 26] = [
    "alpha", "bravo", "charlie", "delta", "echo", "foxtrot", "golf", "hotel", "india", "juliett", "kilo", "lima",
    "mike", "november", "oscar", "papa", "quebec", "romeo", "sierra", "tango", "uniform", "victor", "whiskey",
    "x-ray", "yankee", "zulu",
];

pub fn phonetic(c: char) -> String {
    let lower = c.to_ascii_lowercase();
    if lower.is_ascii_lowercase() {
        let p = NATO[(lower as u8 - b'a') as usize];
        if c.is_uppercase() {
            cap_prefix(p)
        } else {
            p.to_string()
        }
    } else {
        char_name(c)
    }
}

/// Spell text character by character.
pub fn spell(text: &str) -> String {
    text.chars().map(char_name).collect::<Vec<_>>().join(", ")
}

pub fn spell_phonetic(text: &str) -> String {
    text.chars().map(phonetic).collect::<Vec<_>>().join(", ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cap_prefix_can_be_turned_off() {
        set_say_cap(false);
        let (a, b) = (char_name('A'), phonetic('Z'));
        set_say_cap(true);
        assert_eq!((a.as_str(), b.as_str()), ("a", "zulu"));
        assert_eq!(char_name('A'), "cap a");
    }

    #[test]
    fn levels() {
        assert_eq!(process("a@b.com", L::None), "a b.com");
        assert_eq!(process("a@b.com", L::Some), "a at b.com");
        assert_eq!(process("Hello, world!", L::Some), "Hello, world!");
        assert_eq!(process("Hello, world!", L::All), "Hello comma , world bang !");
        assert_eq!(process("don't", L::Some), "don't");
        assert_eq!(process("3.14", L::Some), "3.14");
        assert_eq!(process("(x)", L::Most), "left paren x right paren");
        assert_eq!(process("(x)", L::Some), "x");
        assert_eq!(process("--------", L::Most), "8 dash");
    }

    #[test]
    fn chars() {
        assert_eq!(char_name(' '), "space");
        assert_eq!(char_name('A'), "cap a");
        assert_eq!(char_name('#'), "number");
        assert_eq!(phonetic('b'), "bravo");
        assert_eq!(phonetic('Z'), "cap zulu");
        assert_eq!(spell("Hi!"), "cap h, i, bang");
    }
}
