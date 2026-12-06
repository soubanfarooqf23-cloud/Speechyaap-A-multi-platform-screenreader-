//! Braille output (NVDA's `braille` package, simplified).
//!
//! Built-in 8-dot computer braille (North American Braille ASCII) works with
//! zero dependencies. Contracted grades can be supplied by liblouis, loaded
//! dynamically by the platform layer when installed.

use crate::model::{NodeInfo, Role};

/// Standard Braille ASCII: index = dot bitmask (dot1 = bit0 .. dot6 = bit5).
const BRAILLE_ASCII: &str = " A1B'K2L@CIF/MSP\"E3H9O6R^DJG>NTQ,*5<-U8V.%[$+X!&;:4\\0Z7(_?W]#Y)=";

/// Dot pattern (bit0 = dot 1 ... bit7 = dot 8) for one character.
pub fn computer_braille(c: char) -> u8 {
    if c.is_ascii_lowercase() {
        return cell_for(c.to_ascii_uppercase());
    }
    if c.is_ascii_uppercase() {
        return cell_for(c) | 0x40; // dot 7 marks capitals
    }
    if c == '\n' {
        return 0;
    }
    match BRAILLE_ASCII.find(c) {
        Some(_) => cell_for(c),
        None if (c as u32) < 0x80 => 0,
        // Non-ASCII without a table: dots 7-8 as a placeholder (like NVDA's \x?? escape).
        None => 0xC0,
    }
}

fn cell_for(c: char) -> u8 {
    BRAILLE_ASCII.chars().position(|b| b == c).unwrap_or(0) as u8
}

pub fn translate(text: &str) -> Vec<u8> {
    text.chars().map(computer_braille).collect()
}

/// Braille tables Speechyaap can produce without external libraries.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Table {
    /// 8-dot computer braille: one cell per character.
    #[default]
    Computer,
    /// Unified English Braille, uncontracted (grade 1).
    UebGrade1,
    /// Unified English Braille, contracted (grade 2): the common wordsigns
    /// and groupsigns.
    UebGrade2,
}

impl Table {
    pub fn next(self) -> Self {
        match self {
            Table::Computer => Table::UebGrade1,
            Table::UebGrade1 => Table::UebGrade2,
            Table::UebGrade2 => Table::Computer,
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Table::Computer => "computer braille",
            Table::UebGrade1 => "English grade 1",
            Table::UebGrade2 => "English grade 2",
        }
    }
    pub fn id(self) -> &'static str {
        match self {
            Table::Computer => "computer",
            Table::UebGrade1 => "ueb-g1",
            Table::UebGrade2 => "ueb-g2",
        }
    }
    pub fn from_id(s: &str) -> Table {
        match s {
            "ueb-g1" => Table::UebGrade1,
            "ueb-g2" => Table::UebGrade2,
            _ => Table::Computer,
        }
    }
}

const NUM_SIGN: u8 = 0x3C; // dots 3456
const CAP_SIGN: u8 = 0x20; // dot 6

fn letter(c: char) -> u8 {
    cell_for(c.to_ascii_uppercase())
}

/// UEB punctuation; None = not a UEB symbol (falls back to computer braille).
fn ueb_punct(c: char) -> Option<&'static [u8]> {
    Some(match c {
        ',' => &[0x02],
        ';' => &[0x06],
        ':' => &[0x12],
        '.' => &[0x32],
        '!' => &[0x16],
        '?' => &[0x26],
        '\'' => &[0x04],
        '-' => &[0x24],
        '"' => &[0x20, 0x36],
        '(' => &[0x10, 0x23],
        ')' => &[0x10, 0x1C],
        '/' => &[0x38, 0x0C],
        '@' => &[0x08, 0x01],
        '&' => &[0x08, 0x2F],
        '%' => &[0x28, 0x34],
        '$' => &[0x08, 0x0E],
        '#' => &[0x38, 0x39],
        '+' => &[0x10, 0x16],
        '=' => &[0x10, 0x36],
        '*' => &[0x10, 0x14],
        ' ' => &[0x00],
        _ => return None,
    })
}

/// Whole-word contractions (grade 2).
fn wordsign(w: &str) -> Option<&'static [u8]> {
    Some(match w {
        "and" => &[0x2F],
        "for" => &[0x3F],
        "of" => &[0x37],
        "the" => &[0x2E],
        "with" => &[0x3E],
        "child" => &[0x21],
        "shall" => &[0x29],
        "this" => &[0x39],
        "which" => &[0x31],
        "out" => &[0x33],
        "still" => &[0x0C],
        "but" => &[0x03],
        "can" => &[0x09],
        "do" => &[0x19],
        "every" => &[0x11],
        "from" => &[0x0B],
        "go" => &[0x1B],
        "have" => &[0x13],
        "just" => &[0x1A],
        "knowledge" => &[0x05],
        "like" => &[0x07],
        "more" => &[0x0D],
        "not" => &[0x1D],
        "people" => &[0x0F],
        "quite" => &[0x1F],
        "rather" => &[0x17],
        "so" => &[0x0E],
        "that" => &[0x1E],
        "us" => &[0x25],
        "very" => &[0x27],
        "will" => &[0x3A],
        "it" => &[0x2D],
        "you" => &[0x3D],
        "as" => &[0x35],
        _ => return None,
    })
}

/// Groupsigns used inside words (grade 2), longest first.
const GROUPS: &[(&str, u8)] = &[
    ("and", 0x2F),
    ("for", 0x3F),
    ("the", 0x2E),
    ("ing", 0x2C),
    ("with", 0x3E),
    ("of", 0x37),
    ("ch", 0x21),
    ("gh", 0x23),
    ("sh", 0x29),
    ("th", 0x39),
    ("wh", 0x31),
    ("ed", 0x2B),
    ("er", 0x3B),
    ("ou", 0x33),
    ("ow", 0x2A),
    ("st", 0x0C),
    ("ar", 0x1C),
];

/// Translate `text` with `table`. Returns the cells and, for every char of
/// the input, the index of the cell it starts at (cursor and routing).
pub fn translate_with(text: &str, table: Table) -> (Vec<u8>, Vec<usize>) {
    if table == Table::Computer {
        let cells = translate(text);
        let map = (0..cells.len()).collect();
        return (cells, map);
    }
    let chars: Vec<char> = text.chars().collect();
    let mut cells = vec![];
    let mut map = vec![0; chars.len()];
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c.is_ascii_alphabetic() {
            // One word of letters.
            let mut e = i;
            while e < chars.len() && chars[e].is_ascii_alphabetic() {
                e += 1;
            }
            let word: String = chars[i..e].iter().collect();
            let lower = word.to_ascii_lowercase();
            let all_caps = word.len() > 1 && word.chars().all(|c| c.is_ascii_uppercase());
            if all_caps {
                cells.extend([CAP_SIGN, CAP_SIGN]);
            }
            if table == Table::UebGrade2 {
                let standalone = (i == 0 || !chars[i - 1].is_alphanumeric()) && (e == chars.len() || !chars[e].is_alphanumeric());
                if let Some(ws) = wordsign(&lower).filter(|_| standalone) {
                    if !all_caps && chars[i].is_ascii_uppercase() {
                        cells.push(CAP_SIGN);
                    }
                    map[i..e].fill(cells.len());
                    cells.extend_from_slice(ws);
                    i = e;
                    continue;
                }
            }
            let lw: Vec<char> = lower.chars().collect();
            let mut k = 0;
            while k < lw.len() {
                map[i + k] = cells.len();
                if !all_caps && chars[i + k].is_ascii_uppercase() {
                    cells.push(CAP_SIGN);
                }
                let group = (table == Table::UebGrade2)
                    .then(|| GROUPS.iter().find(|(g, _)| lw[k..].starts_with(&g.chars().collect::<Vec<_>>()[..]) && (k > 0 || g.len() > 2 || !matches!(*g, "ed" | "er"))))
                    .flatten();
                match group {
                    Some((g, cell)) => {
                        for j in 1..g.len() {
                            map[i + k + j] = cells.len();
                        }
                        cells.push(*cell);
                        k += g.len();
                    }
                    None => {
                        cells.push(letter(lw[k]));
                        k += 1;
                    }
                }
            }
            i = e;
        } else if c.is_ascii_digit() {
            cells.push(NUM_SIGN);
            while i < chars.len() && (chars[i].is_ascii_digit() || (chars[i] == '.' && chars.get(i + 1).is_some_and(|d| d.is_ascii_digit()))) {
                map[i] = cells.len();
                let d = chars[i];
                cells.push(match d {
                    '0' => letter('j'),
                    '.' => 0x32,
                    _ => letter((b'a' + (d as u8 - b'1')) as char),
                });
                i += 1;
            }
        } else {
            map[i] = cells.len();
            match ueb_punct(c) {
                Some(p) => cells.extend_from_slice(p),
                None => cells.push(computer_braille(c)),
            }
            i += 1;
        }
    }
    (cells, map)
}

/// Back-translate a dot pattern typed on a braille keyboard (computer
/// braille, one cell per character), for braille input.
pub fn back_translate(dots: u8) -> Option<char> {
    let base = dots & 0x3F;
    let c = BRAILLE_ASCII.chars().nth(base as usize)?;
    Some(if dots & 0x40 != 0 || !c.is_ascii_alphabetic() { c } else { c.to_ascii_lowercase() })
}

/// Cells to Unicode braille patterns (U+2800 block), for the braille viewer.
pub fn to_unicode(cells: &[u8]) -> String {
    cells.iter().map(|d| char::from_u32(0x2800 + *d as u32).unwrap_or(' ')).collect()
}

/// Region text for an object, using braille abbreviations ("Save btn").
pub fn object_region(info: &NodeInfo) -> String {
    let mut parts = vec![];
    if !info.name.is_empty() {
        parts.push(info.name.clone());
    }
    let role = info.role.braille_label();
    if !role.is_empty() {
        if info.role == Role::Heading {
            parts.push(format!("h{}", info.level.unwrap_or(0)));
        } else {
            parts.push(role.to_string());
        }
    }
    if matches!(info.role, Role::CheckBox | Role::RadioButton) {
        parts.push(if info.states.contains(crate::model::States::CHECKED) { "(x)" } else { "( )" }.into());
    }
    if !info.value.is_empty() && info.role != Role::PasswordEdit && info.value != info.name {
        parts.push(info.value.clone());
    }
    parts.join(" ")
}

pub trait BrailleDisplay: Send {
    fn name(&self) -> &str;
    fn cell_count(&self) -> usize;
    fn write(&mut self, cells: &[u8]);
}

/// Shows braille as Unicode text (NVDA's braille viewer), or logs it headless.
pub struct BrailleViewer {
    pub cells: usize,
    pub last: String,
}

impl BrailleDisplay for BrailleViewer {
    fn name(&self) -> &str {
        "viewer"
    }
    fn cell_count(&self) -> usize {
        self.cells
    }
    fn write(&mut self, cells: &[u8]) {
        self.last = to_unicode(cells);
        log::debug!("braille: {}", self.last);
    }
}

/// Manages the current region and panning across a fixed-width display.
pub struct BrailleHandler {
    pub display: Box<dyn BrailleDisplay>,
    pub region: Vec<u8>,
    pub text: String,
    pub offset: usize,
    /// Cursor cell (caret) within the region.
    pub cursor: Option<usize>,
    pub table: Table,
    /// Cell index where each char of `text` starts.
    map: Vec<usize>,
    pub show_cursor: bool,
}

impl BrailleHandler {
    pub fn new(display: Box<dyn BrailleDisplay>) -> Self {
        BrailleHandler { display, region: vec![], text: String::new(), offset: 0, cursor: None, table: Table::Computer, map: vec![], show_cursor: true }
    }

    pub fn show(&mut self, text: &str, cursor: Option<usize>) {
        self.text = text.to_string();
        let (cells, map) = translate_with(text, self.table);
        self.region = cells;
        // Char offset → cell offset.
        let cursor = cursor.map(|c| map.get(c).copied().unwrap_or(self.region.len()));
        self.map = map;
        self.cursor = cursor;
        let w = self.display.cell_count().max(1);
        // Keep the cursor visible.
        self.offset = cursor.map(|c| (c / w) * w).unwrap_or(0);
        self.flush();
    }

    pub fn scroll(&mut self, forward: bool) -> bool {
        let w = self.display.cell_count().max(1);
        if forward {
            if self.offset + w < self.region.len() {
                self.offset += w;
                self.flush();
                return true;
            }
        } else if self.offset > 0 {
            self.offset = self.offset.saturating_sub(w);
            self.flush();
            return true;
        }
        false
    }

    fn flush(&mut self) {
        let w = self.display.cell_count();
        let mut window: Vec<u8> = self.region.iter().skip(self.offset).take(w).copied().collect();
        window.resize(w, 0);
        if let Some(c) = self.cursor.filter(|_| self.show_cursor) {
            if c >= self.offset && c < self.offset + w {
                window[c - self.offset] |= 0xC0; // dots 7-8 cursor
            }
        }
        self.display.write(&window);
    }

    /// Routing key: map a display cell to a character offset in the text.
    pub fn route(&self, cell: usize) -> usize {
        let target = self.offset + cell;
        // The last char that starts at or before the routed cell.
        self.map.iter().rposition(|&c| c <= target).unwrap_or(target)
    }

    /// Re-show the current text (after a table change).
    pub fn refresh(&mut self) {
        let text = self.text.clone();
        let cursor = self.cursor.and_then(|cell| self.map.iter().position(|&c| c >= cell));
        self.show(&text, cursor);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn computer_braille_letters() {
        // a = dot 1, b = dots 1-2, l = dots 1-2-3, capital A = dots 1-7.
        assert_eq!(computer_braille('a'), 0b0000_0001);
        assert_eq!(computer_braille('b'), 0b0000_0011);
        assert_eq!(computer_braille('l'), 0b0000_0111);
        assert_eq!(computer_braille('A'), 0b0100_0001);
        assert_eq!(computer_braille(' '), 0);
        assert_eq!(to_unicode(&translate("ab")), "⠁⠃");
    }

    #[test]
    fn ueb_grades() {
        let (g1, _) = translate_with("Hi 42", Table::UebGrade1);
        // ⠠⠓⠊ ⠼⠙⠃
        assert_eq!(to_unicode(&g1), "⠠⠓⠊⠀⠼⠙⠃");
        let (g2, map) = translate_with("the children and you", Table::UebGrade2);
        assert_eq!(to_unicode(&g2), "⠮⠀⠡⠊⠇⠙⠗⠢⠀⠯⠀⠽".replace('⠢', "⠑⠝"));
        assert_eq!(map[4], 2, "'children' starts at cell 2");
        assert_eq!(map[5], 2, "'h' shares the ch cell");
        let (g2, _) = translate_with("singing", Table::UebGrade2);
        assert_eq!(to_unicode(&g2), "⠎⠬⠬");
        assert_eq!(back_translate(0x01), Some('a'));
        assert_eq!(back_translate(0x41), Some('A'));
    }

    #[test]
    fn region_and_panning() {
        let mut info = NodeInfo::new(Role::Button, "Save");
        assert_eq!(object_region(&info), "Save btn");
        info.role = Role::CheckBox;
        info.states = crate::model::States::CHECKED;
        assert_eq!(object_region(&info), "Save chk (x)");
        let mut h = BrailleHandler::new(Box::new(BrailleViewer { cells: 4, last: String::new() }));
        h.show("abcdefghij", None);
        assert!(h.scroll(true));
        assert_eq!(h.offset, 4);
        assert!(h.scroll(true));
        assert!(!h.scroll(true));
        assert!(h.scroll(false));
        assert_eq!(h.route(1), 5);
    }
}
