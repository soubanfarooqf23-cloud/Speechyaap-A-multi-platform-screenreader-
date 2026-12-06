//! Text units over a char-indexed snapshot (NVDA's `textInfos` offsets model).
//!
//! All offsets are *char* offsets, never byte offsets, so they map directly to
//! platform caret positions after the backend converts UTF-16 if needed.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unit {
    Char,
    Word,
    Line,
    Paragraph,
    All,
}

pub struct TextView {
    chars: Vec<char>,
}

fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || c == '\''
}

impl TextView {
    pub fn new(text: &str) -> Self {
        TextView { chars: text.chars().collect() }
    }
    pub fn len(&self) -> usize {
        self.chars.len()
    }
    pub fn is_empty(&self) -> bool {
        self.chars.is_empty()
    }
    pub fn slice(&self, a: usize, b: usize) -> String {
        let b = b.min(self.chars.len());
        let a = a.min(b);
        self.chars[a..b].iter().collect()
    }
    pub fn char_at(&self, off: usize) -> Option<char> {
        self.chars.get(off).copied()
    }

    /// Range (start, end) of the unit containing `off`.
    pub fn unit_range(&self, off: usize, unit: Unit) -> (usize, usize) {
        let n = self.chars.len();
        let off = off.min(n);
        match unit {
            Unit::All => (0, n),
            Unit::Char => (off, (off + 1).min(n)),
            Unit::Line | Unit::Paragraph => {
                let mut s = off;
                while s > 0 && self.chars[s - 1] != '\n' {
                    s -= 1;
                }
                let mut e = off;
                while e < n && self.chars[e] != '\n' {
                    e += 1;
                }
                (s, e)
            }
            Unit::Word => {
                if off >= n {
                    return (n, n);
                }
                let c = self.chars[off];
                if c.is_whitespace() {
                    let mut e = off;
                    while e < n && self.chars[e].is_whitespace() && self.chars[e] != '\n' {
                        e += 1;
                    }
                    return (off, e.max(off + 1));
                }
                let word = is_word_char(c);
                let mut s = off;
                while s > 0 && !self.chars[s - 1].is_whitespace() && is_word_char(self.chars[s - 1]) == word {
                    s -= 1;
                }
                let mut e = off;
                while e < n && !self.chars[e].is_whitespace() && is_word_char(self.chars[e]) == word {
                    e += 1;
                }
                // Include trailing spaces so word movement lands on the next word.
                (s, e)
            }
        }
    }

    pub fn unit_text(&self, off: usize, unit: Unit) -> String {
        let (a, b) = self.unit_range(off, unit);
        self.slice(a, b)
    }

    /// Move by `unit`; returns the new offset, or None at the boundary.
    pub fn step(&self, off: usize, unit: Unit, forward: bool) -> Option<usize> {
        let n = self.chars.len();
        match unit {
            Unit::All => None,
            Unit::Char => {
                if forward {
                    (off + 1 < n).then_some(off + 1)
                } else {
                    off.checked_sub(1)
                }
            }
            Unit::Line | Unit::Paragraph => {
                let (s, e) = self.unit_range(off, Unit::Line);
                if forward {
                    (e < n).then_some(e + 1)
                } else if s == 0 {
                    None
                } else {
                    Some(self.unit_range(s - 1, Unit::Line).0)
                }
            }
            Unit::Word => {
                if forward {
                    let (_, mut e) = self.unit_range(off, Unit::Word);
                    while e < n && self.chars[e].is_whitespace() && self.chars[e] != '\n' {
                        e += 1;
                    }
                    if e < n && self.chars[e] == '\n' {
                        e += 1;
                    }
                    (e < n && e > off).then_some(e)
                } else {
                    if off == 0 {
                        return None;
                    }
                    let mut p = off.min(n) - 1;
                    while p > 0 && self.chars[p].is_whitespace() {
                        p -= 1;
                    }
                    let (s, _) = self.unit_range(p, Unit::Word);
                    (s < off).then_some(s)
                }
            }
        }
    }

    /// Sentence containing `off`: ends after `.`, `!`, `?` followed by space
    /// or at a blank line (NVDA's sentence navigation).
    pub fn sentence_range(&self, off: usize) -> (usize, usize) {
        let n = self.chars.len();
        let off = off.min(n);
        let is_end = |i: usize| -> bool {
            // Index i is the first char after a sentence end.
            if i == 0 || i >= n {
                return i >= n;
            }
            let p = self.chars[i - 1];
            (matches!(p, '.' | '!' | '?' | '…') && self.chars[i].is_whitespace()) || (p == '\n' && i >= 2 && self.chars[i - 2] == '\n')
        };
        let mut s = off;
        while s > 0 && !is_end(s) {
            s -= 1;
        }
        while s < n && self.chars[s].is_whitespace() {
            s += 1;
        }
        let mut e = off.max(s) + 1;
        while e < n && !is_end(e) {
            e += 1;
        }
        (s.min(n), e.min(n))
    }

    /// Start of the next / previous sentence, or None at the end.
    pub fn sentence_step(&self, off: usize, forward: bool) -> Option<usize> {
        let (s, e) = self.sentence_range(off);
        if forward {
            let mut p = e;
            while p < self.chars.len() && self.chars[p].is_whitespace() {
                p += 1;
            }
            (p < self.chars.len()).then_some(p)
        } else {
            let mut p = s.checked_sub(1)?;
            while p > 0 && self.chars[p].is_whitespace() {
                p -= 1;
            }
            Some(self.sentence_range(p).0)
        }
    }

    /// 1-based (line, column) for an offset.
    pub fn line_col(&self, off: usize) -> (usize, usize) {
        let off = off.min(self.chars.len());
        let line = self.chars[..off].iter().filter(|c| **c == '\n').count() + 1;
        let (s, _) = self.unit_range(off, Unit::Line);
        (line, off - s + 1)
    }

    pub fn line_count(&self) -> usize {
        self.chars.iter().filter(|c| **c == '\n').count() + 1
    }
}

/// The review cursor: an independent position over an object's text.
#[derive(Debug, Clone, Default)]
pub struct ReviewCursor {
    pub text: String,
    pub offset: usize,
    pub mark: Option<usize>,
    /// Identity of the object the text came from.
    pub source: u64,
}

impl ReviewCursor {
    pub fn load(&mut self, source: u64, text: String, offset: usize) {
        self.source = source;
        let len = text.chars().count();
        self.text = text;
        self.offset = offset.min(len.saturating_sub(1));
        self.mark = None;
    }
    pub fn view(&self) -> TextView {
        TextView::new(&self.text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const T: &str = "Hello world, it's me.\nSecond line here\n\nLast";

    #[test]
    fn lines() {
        let v = TextView::new(T);
        assert_eq!(v.unit_text(3, Unit::Line), "Hello world, it's me.");
        let l2 = v.step(3, Unit::Line, true).unwrap();
        assert_eq!(v.unit_text(l2, Unit::Line), "Second line here");
        let l3 = v.step(l2, Unit::Line, true).unwrap();
        assert_eq!(v.unit_text(l3, Unit::Line), "");
        let l4 = v.step(l3, Unit::Line, true).unwrap();
        assert_eq!(v.unit_text(l4, Unit::Line), "Last");
        assert_eq!(v.step(l4, Unit::Line, true), None);
        assert_eq!(v.step(l4, Unit::Line, false), Some(l3));
        assert_eq!(v.step(0, Unit::Line, false), None);
        assert_eq!(v.line_col(l2 + 3), (2, 4));
        assert_eq!(v.line_count(), 4);
    }

    #[test]
    fn words() {
        let v = TextView::new(T);
        assert_eq!(v.unit_text(1, Unit::Word), "Hello");
        let w = v.step(0, Unit::Word, true).unwrap();
        assert_eq!(v.unit_text(w, Unit::Word), "world");
        let w = v.step(w, Unit::Word, true).unwrap();
        assert_eq!(v.unit_text(w, Unit::Word), ",");
        let w = v.step(w, Unit::Word, true).unwrap();
        assert_eq!(v.unit_text(w, Unit::Word), "it's");
        let back = v.step(w, Unit::Word, false).unwrap();
        assert_eq!(v.unit_text(back, Unit::Word), ",");
        // Crossing a line break.
        let me = T.find("me.").unwrap();
        let w = v.step(me + 2, Unit::Word, true).unwrap();
        assert_eq!(v.unit_text(w, Unit::Word), "Second");
    }

    #[test]
    fn sentences() {
        let t = "First one. Second one! Third?\n\nNew para";
        let v = TextView::new(t);
        let (s, e) = v.sentence_range(3);
        assert_eq!(v.slice(s, e), "First one.");
        let n = v.sentence_step(3, true).unwrap();
        assert_eq!(v.slice(n, v.sentence_range(n).1), "Second one!");
        let n2 = v.sentence_step(n, true).unwrap();
        assert_eq!(v.slice(n2, v.sentence_range(n2).1), "Third?");
        let n3 = v.sentence_step(n2, true).unwrap();
        assert_eq!(v.slice(n3, v.sentence_range(n3).1), "New para");
        assert_eq!(v.sentence_step(n3, true), None);
        assert_eq!(v.sentence_step(n, false), Some(0));
    }

    #[test]
    fn chars_and_unicode() {
        let v = TextView::new("añb😀c");
        assert_eq!(v.len(), 5);
        assert_eq!(v.unit_text(3, Unit::Char), "😀");
        assert_eq!(v.step(4, Unit::Char, true), None);
        assert_eq!(v.step(0, Unit::Char, false), None);
    }
}
