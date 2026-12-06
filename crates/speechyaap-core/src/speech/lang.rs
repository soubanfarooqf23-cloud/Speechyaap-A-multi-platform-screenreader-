//! Automatic language detection for speech (NVDA's "automatic language
//! switching", extended to text that carries no language markup).
//!
//! Text is split into runs by script (Latin, Arabic, Devanagari, Han...).
//! Script alone decides most languages; Arabic script is told apart by the
//! letters only Urdu or Persian use, and Latin text by common words. Short or
//! ambiguous Latin text stays in the user's own language.

/// A run of text in one language. `lang` is an ISO 639-1 code ("en", "ur").
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Run {
    pub lang: String,
    pub text: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Script {
    Latin,
    Arabic,
    Devanagari,
    Bengali,
    Gurmukhi,
    Tamil,
    Telugu,
    Han,
    Kana,
    Hangul,
    Cyrillic,
    Greek,
    Hebrew,
    Thai,
    /// Digits, spaces, punctuation: belongs to the surrounding run.
    Common,
}

fn script(c: char) -> Script {
    let u = c as u32;
    match u {
        0x0041..=0x005A | 0x0061..=0x007A | 0x00C0..=0x024F | 0x1E00..=0x1EFF => Script::Latin,
        0x0600..=0x06FF | 0x0750..=0x077F | 0x08A0..=0x08FF | 0xFB50..=0xFDFF | 0xFE70..=0xFEFF => Script::Arabic,
        0x0900..=0x097F => Script::Devanagari,
        0x0980..=0x09FF => Script::Bengali,
        0x0A00..=0x0A7F => Script::Gurmukhi,
        0x0B80..=0x0BFF => Script::Tamil,
        0x0C00..=0x0C7F => Script::Telugu,
        0x3040..=0x30FF => Script::Kana,
        0x4E00..=0x9FFF | 0x3400..=0x4DBF => Script::Han,
        0xAC00..=0xD7AF | 0x1100..=0x11FF => Script::Hangul,
        0x0400..=0x04FF => Script::Cyrillic,
        0x0370..=0x03FF => Script::Greek,
        0x0590..=0x05FF => Script::Hebrew,
        0x0E00..=0x0E7F => Script::Thai,
        _ => Script::Common,
    }
}

/// Letters used by Urdu but not Arabic (ٹ ڈ ڑ ں ے ۓ ھ ہ).
const URDU_ONLY: &[char] = &['ٹ', 'ڈ', 'ڑ', 'ں', 'ے', 'ۓ', 'ھ', 'ہ', 'ۃ'];
/// Letters shared by Urdu and Persian but not Arabic.
const PERSO_URDU: &[char] = &['پ', 'چ', 'گ', 'ژ', 'ک', 'ی'];

fn arabic_language(text: &str) -> &'static str {
    if text.chars().any(|c| URDU_ONLY.contains(&c)) {
        "ur"
    } else if text.chars().any(|c| PERSO_URDU.contains(&c)) {
        // Persian vs Urdu without Urdu-only letters: Urdu is far more common
        // for Speechyaap's users, and common Urdu words settle it.
        let urdu_words = ["کے", "کی", "کا", "میں", "ہے", "اور", "کو", "سے", "نہیں", "یہ"];
        let persian_words = ["است", "را", "این", "که", "برای", "با", "از", "می"];
        let words: Vec<&str> = text.split_whitespace().collect();
        let u = words.iter().filter(|w| urdu_words.contains(w)).count();
        let p = words.iter().filter(|w| persian_words.contains(w)).count();
        if p > u {
            "fa"
        } else {
            "ur"
        }
    } else {
        "ar"
    }
}

/// Common short words of Latin-script languages.
const LATIN: &[(&str, &[&str])] = &[
    ("en", &["the", "and", "is", "are", "of", "to", "in", "you", "that", "it", "for", "with", "this", "was", "have", "not", "on", "your", "be", "what"]),
    ("fr", &["le", "la", "les", "et", "est", "des", "une", "un", "du", "que", "pour", "dans", "pas", "vous", "je", "il", "sur", "avec", "ce", "qui", "nous", "au", "sont", "mais"]),
    ("es", &["el", "los", "las", "y", "es", "una", "un", "que", "por", "para", "con", "no", "del", "se", "en", "su", "al", "lo", "como", "está", "pero"]),
    ("de", &["der", "die", "das", "und", "ist", "nicht", "ein", "eine", "zu", "mit", "den", "von", "sie", "ich", "auf", "für", "auch", "dem", "sind", "wir"]),
    ("it", &["il", "di", "che", "e", "è", "la", "per", "non", "una", "un", "sono", "con", "gli", "del", "della", "anche", "questo", "ma"]),
    ("pt", &["o", "os", "as", "e", "é", "de", "que", "não", "uma", "um", "para", "com", "do", "da", "em", "você", "mas", "mais"]),
    ("nl", &["de", "het", "een", "en", "is", "van", "niet", "dat", "op", "te", "zijn", "met", "voor", "ik", "je", "wij"]),
    ("tr", &["ve", "bir", "bu", "için", "ile", "çok", "da", "de", "ne", "değil", "olarak", "gibi", "daha", "ben", "sen"]),
    ("pl", &["i", "w", "nie", "się", "na", "jest", "to", "że", "z", "do", "jak", "ale", "co", "tak"]),
];

fn latin_language(text: &str, default: &str) -> String {
    let words: Vec<String> = text
        .split(|c: char| !c.is_alphabetic() && c != '\'')
        .filter(|w| !w.is_empty())
        .map(|w| w.to_lowercase())
        .collect();
    if words.len() < 3 {
        return default.to_string();
    }
    let mut best = (default.to_string(), 0usize);
    let mut default_score = 0;
    for (lang, stop) in LATIN {
        let score = words.iter().filter(|w| stop.contains(&w.as_str())).count();
        if *lang == default {
            default_score = score;
        }
        if score > best.1 {
            best = (lang.to_string(), score);
        }
    }
    // Accents that only some languages use tip close calls.
    let lower = text.to_lowercase();
    let hint = |chars: &str| lower.chars().filter(|c| chars.contains(*c)).count();
    let bonus = [("fr", hint("çêèàùâîôû")), ("es", hint("ñ¿¡")), ("de", hint("ßäöü")), ("pt", hint("ãõ")), ("tr", hint("ğışİ")), ("pl", hint("ąęłńśźż"))];
    for (lang, b) in bonus {
        if b > 0 && lang != default {
            let s = words.iter().filter(|w| LATIN.iter().find(|(l, _)| *l == lang).is_some_and(|(_, st)| st.contains(&w.as_str()))).count() + b;
            if s > best.1 {
                best = (lang.to_string(), s);
            }
        }
    }
    // Switch only on clear evidence: enough function words, and more than
    // the user's own language has.
    if best.0 != default && best.1 >= 2 && best.1 > default_score {
        best.0
    } else {
        default.to_string()
    }
}

/// Split `text` into language runs. `default` is the user's language for
/// Latin text that is not clearly another language.
pub fn detect(text: &str, default: &str) -> Vec<Run> {
    // Group by script, attaching common characters to the current run.
    let mut segs: Vec<(Script, String)> = vec![];
    for c in text.chars() {
        let s = script(c);
        match (segs.last_mut(), s) {
            (Some(last), Script::Common) => last.1.push(c),
            (Some(last), s) if last.0 == s || last.0 == Script::Common => {
                if last.0 == Script::Common {
                    last.0 = s;
                }
                last.1.push(c);
            }
            // Japanese mixes kanji and kana in one sentence.
            (Some(last), s) if matches!((last.0, s), (Script::Han, Script::Kana) | (Script::Kana, Script::Han)) => {
                last.0 = Script::Kana;
                last.1.push(c);
            }
            _ => segs.push((s, c.to_string())),
        }
    }
    let mut runs: Vec<Run> = vec![];
    for (s, t) in segs {
        let lang = match s {
            Script::Latin | Script::Common => latin_language(&t, default),
            Script::Arabic => arabic_language(&t).into(),
            Script::Devanagari => "hi".into(),
            Script::Bengali => "bn".into(),
            Script::Gurmukhi => "pa".into(),
            Script::Tamil => "ta".into(),
            Script::Telugu => "te".into(),
            Script::Han => "zh".into(),
            Script::Kana => "ja".into(),
            Script::Hangul => "ko".into(),
            Script::Cyrillic => {
                if t.chars().any(|c| "їєіґ".contains(c)) {
                    "uk".into()
                } else {
                    "ru".into()
                }
            }
            Script::Greek => "el".into(),
            Script::Hebrew => "he".into(),
            Script::Thai => "th".into(),
        };
        match runs.last_mut() {
            Some(last) if last.lang == lang => last.text.push_str(&t),
            _ => runs.push(Run { lang, text: t }),
        }
    }
    // Punctuation-only runs are spoken with their neighbour.
    let mut out: Vec<Run> = vec![];
    for r in runs {
        if !r.text.chars().any(char::is_alphanumeric) {
            if let Some(last) = out.last_mut() {
                last.text.push_str(&r.text);
                continue;
            }
        }
        out.push(r);
    }
    out.retain(|r| !r.text.trim().is_empty());
    out
}

/// Spoken name of a language, for announcements and the menu.
pub fn name(code: &str) -> &'static str {
    match code {
        "en" => "English",
        "fr" => "French",
        "es" => "Spanish",
        "de" => "German",
        "it" => "Italian",
        "pt" => "Portuguese",
        "nl" => "Dutch",
        "tr" => "Turkish",
        "pl" => "Polish",
        "ur" => "Urdu",
        "ar" => "Arabic",
        "fa" => "Persian",
        "hi" => "Hindi",
        "bn" => "Bengali",
        "pa" => "Punjabi",
        "ta" => "Tamil",
        "te" => "Telugu",
        "zh" => "Chinese",
        "ja" => "Japanese",
        "ko" => "Korean",
        "ru" => "Russian",
        "uk" => "Ukrainian",
        "el" => "Greek",
        "he" => "Hebrew",
        "th" => "Thai",
        _ => "other language",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn langs(t: &str) -> Vec<String> {
        detect(t, "en").into_iter().map(|r| r.lang).collect()
    }

    #[test]
    fn scripts_and_languages() {
        assert_eq!(langs("Save, button"), vec!["en"]);
        assert_eq!(langs("Bonjour, je suis dans la maison avec les enfants"), vec!["fr"]);
        assert_eq!(langs("El niño está en la casa con los perros"), vec!["es"]);
        assert_eq!(langs("Ich bin nicht zu Hause und die Kinder sind da"), vec!["de"]);
        assert_eq!(langs("آپ کیسے ہیں؟ میں ٹھیک ہوں"), vec!["ur"]);
        assert_eq!(langs("مرحبا كيف حالك"), vec!["ar"]);
        assert_eq!(langs("این کتاب برای شما است"), vec!["fa"]);
        assert_eq!(langs("नमस्ते आप कैसे हैं"), vec!["hi"]);
        assert_eq!(langs("你好世界"), vec!["zh"]);
        assert_eq!(langs("こんにちは世界"), vec!["ja"]);
        assert_eq!(langs("Привет, как дела"), vec!["ru"]);
        assert_eq!(langs("Привіт, як справи? Це їжа"), vec!["uk"]);
        // Short UI text stays in the user's language.
        assert_eq!(langs("Paris"), vec!["en"]);
    }

    #[test]
    fn mixed_text_is_split() {
        let r = detect("WhatsApp: آپ کیسے ہیں؟ button", "en");
        let l: Vec<&str> = r.iter().map(|r| r.lang.as_str()).collect();
        assert_eq!(l, vec!["en", "ur", "en"]);
        assert!(r[1].text.contains("ہیں"));
        // Digits and punctuation do not create runs of their own.
        assert_eq!(detect("3 of 12, میں ٹھیک ہوں", "en").len(), 2);
        assert_eq!(name("ur"), "Urdu");
    }
}
