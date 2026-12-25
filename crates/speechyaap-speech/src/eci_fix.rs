//! Text fixes for the IBM ViaVoice / ETI Eloquence engines: inputs that
//! make the engine crash, hang, spell everything out or misread numbers
//! and dates. Ported from the IBMTTS NVDA driver (GPL, David CM, x0 and
//! others; synthDrivers/ibmeci.py), which collected them over many years.

use regex::Regex;
use std::sync::OnceLock;

/// ECI language dialect codes (eci.h).
pub mod dialect {
    pub const AMERICAN_ENGLISH: i32 = 0x10000;
    pub const BRITISH_ENGLISH: i32 = 0x10001;
    pub const CASTILIAN_SPANISH: i32 = 0x20000;
    pub const MEXICAN_SPANISH: i32 = 0x20001;
    pub const FRENCH: i32 = 0x30000;
    pub const CANADIAN_FRENCH: i32 = 0x30001;
    pub const GERMAN: i32 = 0x40000;
    pub const ITALIAN: i32 = 0x50000;
    pub const MANDARIN: i32 = 0x60000;
    pub const TAIWANESE_MANDARIN: i32 = 0x60001;
    pub const BRAZILIAN_PORTUGUESE: i32 = 0x70000;
    pub const JAPANESE: i32 = 0x80000;
    pub const FINNISH: i32 = 0x90000;
    pub const KOREAN: i32 = 0xA0000;
    pub const CANTONESE: i32 = 0xB0000;
    pub const HONG_KONG_CANTONESE: i32 = 0xB0001;
    pub const DUTCH: i32 = 0xC0000;
    pub const NORWEGIAN: i32 = 0xD0000;
    pub const SWEDISH: i32 = 0xE0000;
    pub const DANISH: i32 = 0xF0000;
}

/// (BCP-47 language, spoken name) for a dialect code.
pub fn dialect_info(d: i32) -> Option<(&'static str, &'static str)> {
    use dialect::*;
    Some(match d {
        AMERICAN_ENGLISH => ("en-US", "American English"),
        BRITISH_ENGLISH => ("en-GB", "British English"),
        CASTILIAN_SPANISH => ("es-ES", "Castilian Spanish"),
        MEXICAN_SPANISH => ("es-MX", "Latin American Spanish"),
        FRENCH => ("fr-FR", "French"),
        CANADIAN_FRENCH => ("fr-CA", "Canadian French"),
        GERMAN => ("de-DE", "German"),
        ITALIAN => ("it-IT", "Italian"),
        MANDARIN => ("zh-CN", "Mandarin Chinese"),
        TAIWANESE_MANDARIN => ("zh-TW", "Taiwanese Mandarin"),
        BRAZILIAN_PORTUGUESE => ("pt-BR", "Brazilian Portuguese"),
        JAPANESE => ("ja-JP", "Japanese"),
        FINNISH => ("fi-FI", "Finnish"),
        KOREAN => ("ko-KR", "Korean"),
        CANTONESE => ("zh-HK", "Cantonese"),
        HONG_KONG_CANTONESE => ("zh-HK", "Hong Kong Cantonese"),
        DUTCH => ("nl-NL", "Dutch"),
        NORWEGIAN => ("nb-NO", "Norwegian"),
        SWEDISH => ("sv-SE", "Swedish"),
        DANISH => ("da-DK", "Danish"),
        _ => return None,
    })
}

type Rules = Vec<(Regex, &'static str)>;

fn compile(list: &[(&str, &'static str)]) -> Rules {
    // The patterns are fixed: a bad one is a bug, caught by the tests.
    list.iter().map(|(p, r)| (Regex::new(p).unwrap_or_else(|e| panic!("{p}: {e}")), *r)).collect()
}

fn global() -> &'static Rules {
    static R: OnceLock<Rules> = OnceLock::new();
    R.get_or_init(|| {
        compile(&[
            // A symbol right after a word makes the engine spell everything out.
            (r"(?i)([a-z]+)([~#$%^*({|\\\[<\x{95}])", "$1 $2"),
            // Keep "book(s)" together.
            (r"(?i)([a-z]+)\s+(\(s\))", "$1$2"),
            // No space before punctuation: ViaVoice does not tolerate it.
            (r"(?i)([a-z]+|\d+)\s+([:.!;,?])([^a-z0-9]|$)", "$1$2$3"),
            (r"([\(\[]+)  (.)", "$1$2"),
            (r"(.)  ([\)\]]+)", "$1$2"),
        ])
    })
}

fn english() -> &'static Rules {
    static R: OnceLock<Rules> = OnceLock::new();
    R.get_or_init(|| {
        compile(&[
            (r"\b(Mc)\s+([A-Z][a-z]|[A-Z][A-Z]+)", "$1$2"),
            // "03 Marble" read as "march threerd ble".
            (r"\b(\d+) (Jan|Feb|Mar|Apr|May|Jun|Jul|Aug|Sep|Sept|Oct|Nov|Dec)([a-z]+)", "$1  $2$3"),
            (r"\b(\d+)  (January|February|March|April|May|June|July|August|September|October|November|December)\b", "$1 $2"),
            // Crash words.
            (r"(?i)c(ae|\x{e6})sur(e)?", "seizur"),
            (r"(?i)\b(|\d+|\W+)h'(r|v)[e]", "${1}h ${2}e"),
            (r"(?i)\b(\w+[bdfhjlmnqrvyz])(h[he]s)([abcdefghjklmnopqrstvwy]\w+)\b", "$1 $2$3"),
            (r"(?i)\b(\w+[bdfhjlmnqrvz])(h[he]s)(iron+[degins]?)", "$1 $2$3"),
            (r"(?i)\b(\w+'+[bcdfghjklmnpqrstvwxyz])'*(h+[he]s)([abcdefghijklmnopqrstvwy]\w+)\b", "$1 $2$3"),
            (r"(?i)\b(\w+[bcdfghjklmnpqrstvwxyz])('+h+[he]s)([abcdefghijklmnopqrstvwy]\w+)\b", "$1 $2$3"),
            (r"(?i)(\d):(\d\d[snrt][tdh])", "$1 $2"),
            (r"(?i)\b([bcdfghjklmnpqrstvwxz]+)'([bcdefghjklmnpqrstvwxz']+)'([drtv][aeiou]?)", "$1 $2 $3"),
            (r"(?i)\b(you+)'(re)+'([drv]e?)", "$1 $2 $3"),
            (r"(?i)(re|un|non|anti)cosp", "${1}kosp"),
            (r"(?i)(EUR[A-Z]+)(\d+)", "$1 $2"),
            (r"(?i)\b(\d+|\W+)?(\w+_+)?(_+)?([bcdfghjklmnpqrstvwxz]+)?(\d+)?t+z[s]che", "$1 $2 $3 $4 $5 tz sche"),
            (r"(?i)(juar)([a-z']{9,})", "$1 $2"),
            // ViaVoice crash words.
            (r"(?i)(http://|ftp://)([a-z]+)(\W){1,3}([a-z]+)(/*\W){1,3}([a-z])", "$1$2$3$4 $5$6"),
            (r"(\d+)([-+*^/])(\d+)(\.)(\d+)(\.)(0{2,})", "$1$2$3$4$5$6 $7"),
            (r"(\d+)([-+*^/])(\d+)(\.)(\d+)(\.)(0\W)", "$1$2$3$4 $5$6$7"),
            (r"(\d+)([-+*^/]+)(\d+)([-+*^/]+)([,.+])(0{2,})", "$1$2$3$4$5 $6"),
            (r"(\d+)(\.+)(\d+)(\.+)(0{2,})(\.\d*)\s*\.*([-+*^/])", "$1$2$3$4 $5$6$7"),
            (r"(\d+)\s*([-+*^/])\s*(\d+)(,)(00\b)", "$1$2$3$4 $5"),
            (r"(\d+)\s*([-+*^/])\s*(\d+)(,)(0{4,})", "$1$2$3$4 $5"),
            // "comma hundred": drop thousands separators the engine misreads.
            (r"\b(\d{1,3}),(000),(\d{1,3}),(\d{1,3}),(\d{1,3}),(\d{1,3})\b", "$1$2$3$4$5$6"),
            (r"\b(\d{1,3}),(000),(\d{1,3}),(\d{1,3}),(\d{1,3})\b", "$1$2$3$4$5"),
            (r"\b(\d{1,3}),(000),(\d{1,3}),(\d{1,3})\b", "$1$2$3$4"),
            (r"\b(\d{1,3}),(000),(\d{1,3})\b", "$1$2$3"),
        ])
    })
}

fn spanish() -> &'static Rules {
    static R: OnceLock<Rules> = OnceLock::new();
    R.get_or_init(|| {
        compile(&[
            // The time parser crashes when minutes are 20..59 with periods.
            (r"([0-2]?[0-4])\.([2-5][0-9])\.([0-5][0-9])", "$1:$2:$3"),
            (r"(\d+) (\d{3})", "$1  $2"),
            (r"\b(0{1,12})(\x{aa})", "$1 $2"),
            (r"(\d{12,}[123679])(\x{aa})", "$1 $2"),
        ])
    })
}

fn french() -> &'static Rules {
    static R: OnceLock<Rules> = OnceLock::new();
    R.get_or_init(|| {
        compile(&[
            (r"(?i)\bn\x{b0}", "num\u{e9}ro"),
            (r"(?i)quil(\W|$)", "kil$1"),
            (r"([$\x{20ac}\x{a3}])\s*(\d+)\s(000)", "$1$2$3"),
            (r"(\d+)\s(000)\s*([$\x{20ac}\x{a3}])", "$1$2$3"),
        ])
    })
}

fn german() -> &'static Rules {
    static R: OnceLock<Rules> = OnceLock::new();
    R.get_or_init(|| compile(&[(r"(?i)dane-ben", "dane  ben"), (r"(?i)dage-gen", "dage  gen"), (r"(?i)(audio|macro|video)(-)(en[a-z]+)", "$1 $3")]))
}

fn portuguese() -> &'static Rules {
    static R: OnceLock<Rules> = OnceLock::new();
    R.get_or_init(|| compile(&[(r"(\d{1,2}):(00):(\d{1,2})", "$1:$2 $3")]))
}

fn apply(rules: &Rules, text: String) -> String {
    rules.iter().fold(text, |t, (re, rep)| match re.replace_all(&t, *rep) {
        std::borrow::Cow::Owned(s) => s,
        std::borrow::Cow::Borrowed(_) => t,
    })
}

/// Make text safe for the engine in the given dialect. Backquotes (inline
/// engine commands) never reach it from text.
pub fn fix(text: &str, dialect: i32) -> String {
    use dialect::*;
    let t = text.replace('`', " ");
    let t = apply(global(), t);
    match dialect {
        AMERICAN_ENGLISH | BRITISH_ENGLISH | MANDARIN | KOREAN | HONG_KONG_CANTONESE => apply(english(), t),
        CASTILIAN_SPANISH | MEXICAN_SPANISH => apply(spanish(), t),
        FRENCH | CANADIAN_FRENCH => apply(french(), t),
        GERMAN => apply(german(), t),
        BRAZILIAN_PORTUGUESE => apply(portuguese(), t),
        _ => t,
    }
}

#[cfg(test)]
mod tests {
    use super::{dialect::*, fix};

    #[test]
    fn every_rule_compiles() {
        for rules in [super::global(), super::english(), super::spanish(), super::french(), super::german(), super::portuguese()] {
            assert!(!rules.is_empty());
        }
    }

    #[test]
    fn known_crash_words_are_defused() {
        assert_eq!(fix("caesure", AMERICAN_ENGLISH), "seizur");
        assert!(!fix("Mc Donald", AMERICAN_ENGLISH).contains("Mc D"));
        assert_eq!(fix("1,000,000", AMERICAN_ENGLISH), "1000000");
        assert_eq!(fix("say `vs999 hi", AMERICAN_ENGLISH), "say  vs999 hi");
        assert_eq!(fix("hello , world", AMERICAN_ENGLISH), "hello, world");
        assert_eq!(fix("a las 12.30.15", CASTILIAN_SPANISH), "a las 12:30:15");
        assert_eq!(fix("n\u{b0} 5", FRENCH), "num\u{e9}ro 5");
    }

    #[test]
    fn plain_text_is_untouched() {
        let t = "The quick brown fox jumps over the lazy dog.";
        assert_eq!(fix(t, AMERICAN_ENGLISH), t);
        assert_eq!(fix(t, GERMAN), t);
    }
}
