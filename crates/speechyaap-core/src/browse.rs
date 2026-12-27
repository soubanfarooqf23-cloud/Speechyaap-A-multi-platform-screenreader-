//! Browse mode (NVDA's `virtualBuffers` + `browseMode`).
//!
//! A document's accessibility tree is flattened into a linear list of items
//! once, so line navigation and single-letter quick navigation are pure
//! in-memory operations: O(n) worst case, no IPC per keystroke. NVDA builds
//! its buffer in an injected C++ helper; Speechyaap builds it on a worker thread
//! with bulk attribute fetches and caps the size.

use crate::commands::Command;
use crate::model::{Node, NodeInfo, Role, States};
use crate::speech::gen::{speak_object, Reason, SpeechOptions};

#[derive(Debug, Clone)]
pub struct Item {
    pub info: NodeInfo,
    pub node: Option<Node>,
    pub depth: u16,
    /// True for items that are inside a link (for "skip link blocks").
    pub in_link: bool,
    /// Structure markers (lists, tables, cells, landmarks...) are announced
    /// when the cursor enters or leaves them but are not lines themselves.
    pub marker: bool,
    /// For markers: index of the last item inside.
    pub end: usize,
    /// Table cell coordinates (row, column), 1-based, for items in a cell.
    pub cell: Option<(u32, u32)>,
    /// Index of the table marker this cell belongs to.
    pub table: Option<usize>,
    /// For list and table markers: item count / (rows, columns).
    pub size: (u32, u32),
    /// For direct children of a list: (position, count), 1-based.
    pub in_list: Option<(u32, u32)>,
    /// A heading that contains a link (`<h3><a>`): the link, which is what
    /// Enter follows and K finds.
    pub link: Option<Node>,
    /// A link that contains a heading (`<a><h3>`, card links): its level,
    /// so H finds it.
    pub heading: Option<u32>,
}

impl Item {
    fn new(info: NodeInfo, node: Option<Node>, depth: u16, in_link: bool) -> Item {
        Item { info, node, depth, in_link, marker: false, end: 0, cell: None, table: None, size: (0, 0), in_list: None, link: None, heading: None }
    }
}

#[derive(Debug, Default)]
pub struct BrowseBuffer {
    pub items: Vec<Item>,
    pub pos: usize,
    /// Character offset inside the current line (left/right arrows).
    pub col: usize,
    pub title: String,
    pub truncated: bool,
    /// Built from an application window (explore mode), not a web page:
    /// sections are app panes, list items say their position.
    pub app: bool,
    /// Node key -> item index, built by `build`; verified on every lookup.
    pub index: std::collections::HashMap<u64, usize>,
}

fn is_marker_role(r: Role) -> bool {
    matches!(
        r,
        Role::List | Role::ListItem | Role::Table | Role::Grid | Role::Row | Role::Cell | Role::ColumnHeader | Role::RowHeader
            | Role::Landmark | Role::BlockQuote | Role::Article | Role::Frame | Role::Figure | Role::Dialog | Role::Group | Role::TabPanel
            | Role::Toolbar | Role::TabList | Role::Tree | Role::MenuBar
    )
}

/// Sections of an application window, for D / shift+D in explore mode.
fn is_app_section(it: &Item) -> bool {
    it.marker
        && (matches!(it.info.role, Role::Landmark | Role::List | Role::Table | Role::Grid | Role::Tree | Role::Toolbar | Role::TabList | Role::Dialog | Role::MenuBar)
            || (matches!(it.info.role, Role::Group | Role::TabPanel) && !it.info.name.is_empty()))
}

/// Controls, for Tab / shift+Tab in explore mode.
pub fn is_control(it: &Item) -> bool {
    !it.marker
        && (it.info.role.is_form_field()
            || matches!(it.info.role, Role::Link | Role::Tab | Role::MenuItem | Role::TreeItem | Role::Cell | Role::Switch)
            || (it.info.role == Role::ListItem && !it.info.name.is_empty()))
        && it.info.role != Role::List
}

fn is_cell(r: Role) -> bool {
    matches!(r, Role::Cell | Role::ColumnHeader | Role::RowHeader)
}

/// What quick-nav category a command searches for.
type ItemMatcher = Box<dyn Fn(&Item) -> bool>;

fn matcher(cmd: Command) -> Option<(bool, ItemMatcher)> {
    use Command::*;
    let role_is = |r: Role| -> ItemMatcher { Box::new(move |i: &Item| i.info.role == r) };
    let heading_level = |l: u32| -> ItemMatcher {
        Box::new(move |i: &Item| (i.info.role == Role::Heading && i.info.level == Some(l)) || i.heading == Some(l))
    };
    let link = |visited: Option<bool>| -> ItemMatcher {
        Box::new(move |i: &Item| (i.info.role == Role::Link || i.link.is_some()) && visited.is_none_or(|v| i.info.states.contains(States::VISITED) == v))
    };
    let buttons = || -> ItemMatcher { Box::new(|i: &Item| matches!(i.info.role, Role::Button | Role::ToggleButton | Role::MenuButton)) };
    let form = || -> ItemMatcher { Box::new(|i: &Item| !i.marker && i.info.role.is_form_field()) };
    let edit = || -> ItemMatcher { Box::new(|i: &Item| matches!(i.info.role, Role::Edit | Role::PasswordEdit | Role::SearchField)) };
    let para = || -> ItemMatcher {
        Box::new(|i: &Item| !i.marker && matches!(i.info.role, Role::Paragraph | Role::StaticText) && i.info.name.trim().chars().count() > 1)
    };
    let not_link = || -> ItemMatcher { Box::new(|i: &Item| !i.marker && !i.in_link && matches!(i.info.role, Role::StaticText | Role::Paragraph)) };
    let tables = || -> ItemMatcher { Box::new(|i: &Item| matches!(i.info.role, Role::Table | Role::Grid)) };
    let embedded = || -> ItemMatcher { Box::new(|i: &Item| matches!(i.info.role, Role::Embedded | Role::Application)) };
    let menu_item = || -> ItemMatcher { Box::new(|i: &Item| matches!(i.info.role, Role::MenuItem | Role::CheckMenuItem | Role::RadioMenuItem)) };
    Some(match cmd {
        NextHeading => (true, Box::new(|i: &Item| i.info.role == Role::Heading || i.heading.is_some())),
        PrevHeading => (false, Box::new(|i: &Item| i.info.role == Role::Heading || i.heading.is_some())),
        NextHeading1 => (true, heading_level(1)),
        PrevHeading1 => (false, heading_level(1)),
        NextHeading2 => (true, heading_level(2)),
        PrevHeading2 => (false, heading_level(2)),
        NextHeading3 => (true, heading_level(3)),
        PrevHeading3 => (false, heading_level(3)),
        NextHeading4 => (true, heading_level(4)),
        PrevHeading4 => (false, heading_level(4)),
        NextHeading5 => (true, heading_level(5)),
        PrevHeading5 => (false, heading_level(5)),
        NextHeading6 => (true, heading_level(6)),
        PrevHeading6 => (false, heading_level(6)),
        NextLink => (true, link(None)),
        PrevLink => (false, link(None)),
        NextVisitedLink => (true, link(Some(true))),
        PrevVisitedLink => (false, link(Some(true))),
        NextUnvisitedLink => (true, link(Some(false))),
        PrevUnvisitedLink => (false, link(Some(false))),
        NextButton => (true, buttons()),
        PrevButton => (false, buttons()),
        NextFormField => (true, form()),
        PrevFormField => (false, form()),
        NextEdit => (true, edit()),
        PrevEdit => (false, edit()),
        NextCheckBox => (true, role_is(Role::CheckBox)),
        PrevCheckBox => (false, role_is(Role::CheckBox)),
        NextRadio => (true, role_is(Role::RadioButton)),
        PrevRadio => (false, role_is(Role::RadioButton)),
        NextCombo => (true, role_is(Role::ComboBox)),
        PrevCombo => (false, role_is(Role::ComboBox)),
        NextList => (true, role_is(Role::List)),
        PrevList => (false, role_is(Role::List)),
        NextListItem => (true, role_is(Role::ListItem)),
        PrevListItem => (false, role_is(Role::ListItem)),
        NextTable => (true, tables()),
        PrevTable => (false, tables()),
        NextGraphic => (true, role_is(Role::Image)),
        PrevGraphic => (false, role_is(Role::Image)),
        NextLandmark => (true, role_is(Role::Landmark)),
        PrevLandmark => (false, role_is(Role::Landmark)),
        NextParagraph => (true, para()),
        PrevParagraph => (false, para()),
        NextNotLink => (true, not_link()),
        PrevNotLink => (false, not_link()),
        NextBlockQuote => (true, role_is(Role::BlockQuote)),
        PrevBlockQuote => (false, role_is(Role::BlockQuote)),
        NextSeparator => (true, role_is(Role::Separator)),
        PrevSeparator => (false, role_is(Role::Separator)),
        NextFrame => (true, role_is(Role::Frame)),
        PrevFrame => (false, role_is(Role::Frame)),
        NextEmbedded => (true, embedded()),
        PrevEmbedded => (false, embedded()),
        NextArticle => (true, role_is(Role::Article)),
        PrevArticle => (false, role_is(Role::Article)),
        NextTab => (true, role_is(Role::Tab)),
        PrevTab => (false, role_is(Role::Tab)),
        NextMenuItem => (true, menu_item()),
        PrevMenuItem => (false, menu_item()),
        _ => return None,
    })
}

pub fn quick_nav_label(cmd: Command) -> &'static str {
    use Command::*;
    match cmd {
        NextHeading | PrevHeading => "heading",
        NextHeading1 | PrevHeading1 => "heading at level 1",
        NextHeading2 | PrevHeading2 => "heading at level 2",
        NextHeading3 | PrevHeading3 => "heading at level 3",
        NextHeading4 | PrevHeading4 => "heading at level 4",
        NextHeading5 | PrevHeading5 => "heading at level 5",
        NextHeading6 | PrevHeading6 => "heading at level 6",
        NextLink | PrevLink => "link",
        NextVisitedLink | PrevVisitedLink => "visited link",
        NextUnvisitedLink | PrevUnvisitedLink => "unvisited link",
        NextButton | PrevButton => "button",
        NextFormField | PrevFormField => "form field",
        NextEdit | PrevEdit => "edit field",
        NextCheckBox | PrevCheckBox => "check box",
        NextRadio | PrevRadio => "radio button",
        NextCombo | PrevCombo => "combo box",
        NextList | PrevList => "list",
        NextListItem | PrevListItem => "list item",
        NextTable | PrevTable => "table",
        NextGraphic | PrevGraphic => "graphic",
        NextLandmark | PrevLandmark => "landmark",
        NextParagraph | PrevParagraph => "paragraph",
        NextNotLink | PrevNotLink => "text after links",
        NextBlockQuote | PrevBlockQuote => "block quote",
        NextSeparator | PrevSeparator => "separator",
        NextFrame | PrevFrame => "frame",
        NextEmbedded | PrevEmbedded => "embedded object",
        NextArticle | PrevArticle => "article",
        NextTab | PrevTab => "tab",
        NextMenuItem | PrevMenuItem => "menu item",
        _ => "element",
    }
}

pub fn is_quick_nav(cmd: Command) -> bool {
    matcher(cmd).is_some()
}

/// The object replacement character marking an embedded child in hypertext.
pub const EMBED: char = '\u{FFFC}';

enum Entry {
    Node(Node, u16, bool),
    /// A run of text inside `owner` (hypertext platforms).
    Text(String, Node, u16, bool),
}

/// Limits for the tree walk: protects against huge or cyclic trees.
pub const MAX_ITEMS: usize = 50_000;
pub const MAX_DEPTH: u16 = 64;

impl BrowseBuffer {
    /// A toolbar or form can have plenty of named controls without containing
    /// anything to read as a document. The buffer already folds control labels
    /// into their owners. Ignore text nested inside application widgets as well.
    pub fn has_reading_content(&self) -> bool {
        let mut widget_depth = None;
        for item in &self.items {
            if widget_depth.is_some_and(|depth| item.depth > depth) {
                continue;
            }
            widget_depth = None;
            if matches!(item.info.role, Role::Toolbar | Role::Menu | Role::MenuBar | Role::Tree
                | Role::Grid | Role::TabList | Role::Embedded | Role::Application)
            {
                widget_depth = Some(item.depth);
                continue;
            }
            if matches!(item.info.role, Role::StaticText | Role::Paragraph | Role::Heading | Role::Link)
                && !item.info.display_text().trim().is_empty()
            {
                return true;
            }
        }
        false
    }

    /// Flatten a document tree into lines and structure markers.
    pub fn build(root: &Node) -> BrowseBuffer {
        // One round trip for the whole page where the platform allows it.
        let root = root.snapshot().unwrap_or_else(|| root.clone());
        let mut buf = BrowseBuffer { title: root.info().name, ..Default::default() };
        let mut stack: Vec<Entry> = vec![Entry::Node(root.clone(), 0, false)];
        let mut first = true;
        while let Some(entry) = stack.pop() {
            if buf.items.len() >= MAX_ITEMS {
                buf.truncated = true;
                break;
            }
            let (node, depth, in_link) = match entry {
                Entry::Text(text, owner, depth, in_link) => {
                    buf.items.push(Item::new(NodeInfo::new(Role::StaticText, text), Some(owner), depth, in_link));
                    continue;
                }
                Entry::Node(n, d, l) => (n, d, l),
            };
            let mut info = node.info();
            if info.states.contains(States::INVISIBLE) {
                continue;
            }
            if !first && matches!(info.role, Role::WebArea | Role::Document) {
                info.role = Role::Frame;
            }
            let is_link = info.role == Role::Link;
            // Leaf-like roles: their children are their label; don't descend.
            let leaf_role = matches!(
                info.role,
                Role::Button | Role::Link | Role::CheckBox | Role::RadioButton | Role::Edit | Role::PasswordEdit
                    | Role::SearchField | Role::ComboBox | Role::Slider | Role::Image | Role::Heading | Role::MenuButton
                    | Role::ToggleButton | Role::ProgressBar | Role::Switch | Role::Separator | Role::Tab | Role::MenuItem
                    | Role::SpinButton
            );
            // Named leaf controls already supply their label. Avoid native
            // tree/text queries for each button and field on large forms.
            let need_children = !leaf_role || info.name.is_empty() || matches!(info.role, Role::Link | Role::Heading);
            let children = if need_children && depth < MAX_DEPTH { node.children() } else { vec![] };
            if first && info.role == Role::Document && info.states.contains(States::READ_ONLY) && children.is_empty() {
                if let Some(text) = node.text() {
                    for line in text.text.lines().map(str::trim).filter(|line| !line.is_empty()) {
                        if buf.items.len() == MAX_ITEMS {
                            buf.truncated = true;
                            break;
                        }
                        buf.items.push(Item::new(NodeInfo::new(Role::StaticText, line), Some(node.clone()), 1, false));
                    }
                }
            }
            let atomic = leaf_role || (info.role == Role::StaticText && !info.name.trim().is_empty() && !children.iter().any(|c| !matches!(c.info().role, Role::StaticText)));
            let hyper = if info.role.is_editable_text() || (atomic && !info.name.is_empty()) { None } else { node.hypertext() };
            if atomic && info.name.is_empty() {
                // Name from content, as browsers compute it.
                info.name = match &hyper {
                    Some(h) if !h.trim().is_empty() && !h.contains(EMBED) => h.trim().to_string(),
                    _ => collect_text(&children, 3),
                };
            }
            // Headings and links nested in each other (cards, titles).
            let mut inner_link = None;
            let mut inner_heading = None;
            if atomic && info.role == Role::Heading {
                inner_link = find_in(&children, Role::Link, 3);
                if let Some(l) = &inner_link {
                    if l.info().states.contains(States::VISITED) {
                        info.states.insert(States::VISITED);
                    }
                }
            } else if atomic && info.role == Role::Link {
                inner_heading = find_in(&children, Role::Heading, 3).map(|h| h.info().level.unwrap_or(2));
            }
            let marker = is_marker_role(info.role) && !atomic;
            let emit = !first
                && (marker || !info.role.is_container_only() || !info.name.is_empty())
                && !(matches!(info.role, Role::StaticText | Role::Label) && info.name.trim().is_empty() && info.value.trim().is_empty());
            if emit {
                if matches!(info.role, Role::StaticText | Role::Label) && info.name.is_empty() {
                    info.name = std::mem::take(&mut info.value);
                }
                let mut it = Item::new(info.clone(), Some(node.clone()), depth, in_link);
                it.marker = marker;
                it.link = inner_link;
                it.heading = inner_heading;
                buf.items.push(it);
            }
            first = false;
            if atomic {
                continue;
            }
            let link = in_link || is_link;
            // Hypertext: text runs interleaved with embedded children.
            let text_role = !matches!(info.role, Role::StaticText | Role::Label);
            match hyper.filter(|h| text_role && h.chars().any(|c| c != EMBED && !c.is_whitespace())) {
                Some(h) => {
                    let segs: Vec<&str> = h.split(EMBED).collect();
                    let mut seq: Vec<Entry> = vec![];
                    if segs.len() == children.len() + 1 {
                        for (i, seg) in segs.iter().enumerate() {
                            if !seg.trim().is_empty() && !is_bullet(seg) {
                                seq.push(Entry::Text(seg.trim().to_string(), node.clone(), depth + 1, link));
                            }
                            if let Some(c) = children.get(i) {
                                seq.push(Entry::Node(c.clone(), depth + 1, link));
                            }
                        }
                    } else {
                        let t = h.replace(EMBED, " ");
                        seq.push(Entry::Text(t.split_whitespace().collect::<Vec<_>>().join(" "), node.clone(), depth + 1, link));
                        seq.extend(children.into_iter().map(|c| Entry::Node(c, depth + 1, link)));
                    }
                    stack.extend(seq.into_iter().rev());
                }
                None => {
                    for c in children.into_iter().rev() {
                        stack.push(Entry::Node(c, depth + 1, link));
                    }
                }
            }
        }
        buf.finish();
        for (i, it) in buf.items.iter().enumerate() {
            if let (false, Some(n)) = (it.marker, it.node.as_ref()) {
                buf.index.entry(n.key()).or_insert(i);
            }
        }
        buf
    }

    /// Structure pass: container extents, list sizes, table coordinates.
    fn finish(&mut self) {
        let n = self.items.len();
        // Extents: a marker spans every following item that is deeper.
        let mut open: Vec<usize> = vec![];
        for i in 0..n {
            let d = self.items[i].depth;
            while let Some(&m) = open.last() {
                if self.items[m].depth >= d {
                    self.items[m].end = i - 1;
                    open.pop();
                } else {
                    break;
                }
            }
            if self.items[i].marker {
                open.push(i);
            }
            self.items[i].end = i;
        }
        for m in open {
            self.items[m].end = n.saturating_sub(1);
        }
        // Empty containers that carry a name read as ordinary lines; unnamed
        // empty groups disappear. Plain groups are markers only when named.
        for (i, it) in self.items.iter_mut().enumerate() {
            if it.marker && it.end == i && !it.info.name.is_empty() && !matches!(it.info.role, Role::List | Role::Table | Role::Grid) {
                it.marker = false;
            }
            if it.marker && matches!(it.info.role, Role::Group | Role::Figure | Role::TabPanel) && it.info.name.is_empty() {
                it.marker = false;
                it.info.role = Role::Unknown;
            }
        }
        self.items.retain(|it| !(it.info.role == Role::Unknown && it.info.name.is_empty() && it.info.value.is_empty()));
        // Extents again after removals.
        let n = self.items.len();
        let mut open: Vec<usize> = vec![];
        for i in 0..n {
            let d = self.items[i].depth;
            while let Some(&m) = open.last() {
                if self.items[m].depth >= d {
                    self.items[m].end = i - 1;
                    open.pop();
                } else {
                    break;
                }
            }
            self.items[i].end = i;
            if self.items[i].marker {
                open.push(i);
            }
        }
        for m in open {
            self.items[m].end = n.saturating_sub(1);
        }
        // A hint repeated on many items ("double tap to open chat" on every
        // row of a chat list) is noise: drop it.
        let mut desc_count: std::collections::HashMap<String, u32> = Default::default();
        for it in &self.items {
            if !it.info.description.is_empty() {
                *desc_count.entry(it.info.description.clone()).or_default() += 1;
            }
        }
        for it in &mut self.items {
            if desc_count.get(&it.info.description).is_some_and(|c| *c >= 3) {
                it.info.description.clear();
            }
        }
        // Lists: count direct list items. Tables: rows, columns, cell coordinates.
        for i in 0..n {
            match self.items[i].info.role {
                Role::List | Role::Tree if self.items[i].marker => {
                    let (d, e) = (self.items[i].depth, self.items[i].end);
                    let mut k = 0;
                    let mut child_depth = None;
                    for item in &self.items[i + 1..e + 1] {
                        if item.info.role == Role::ListItem && item.depth > d {
                            let cd = *child_depth.get_or_insert(item.depth);
                            if item.depth == cd {
                                k += 1;
                            }
                        }
                    }
                    if k == 0 {
                        // Browsers that don't mark list items (Safari): count
                        // the list's direct children.
                        let cd = (i + 1..=e.min(n - 1)).map(|j| self.items[j].depth).min();
                        if let Some(cd) = cd {
                            k = (i + 1..=e.min(n - 1)).filter(|&j| self.items[j].depth == cd).count() as u32;
                        }
                    }
                    self.items[i].size = (k, 0);
                    // Positions of the direct children ("3 of 12").
                    if let Some(cd) = (i + 1..=e.min(n - 1)).map(|j| self.items[j].depth).min() {
                        let kids: Vec<usize> = (i + 1..=e.min(n - 1)).filter(|&j| self.items[j].depth == cd && !self.items[j].marker).collect();
                        let total = kids.len() as u32;
                        if total == k || k == 0 {
                            for (p, j) in kids.into_iter().enumerate() {
                                self.items[j].in_list = Some((p as u32 + 1, total));
                            }
                        }
                    }
                }
                Role::Table | Role::Grid if self.items[i].marker => {
                    let e = self.items[i].end.min(n - 1);
                    let (mut row, mut col, mut cols) = (0u32, 0u32, 0u32);
                    let mut nested_until = None;
                    let mut cell_end = None;
                    let mut cur_cell = None;
                    for (offset, item) in self.items[i + 1..e + 1].iter_mut().enumerate() {
                        let j = i + 1 + offset;
                        if let Some(ne) = nested_until {
                            if j <= ne {
                                continue;
                            }
                            nested_until = None;
                        }
                        let role = item.info.role;
                        if matches!(role, Role::Table | Role::Grid) && item.marker {
                            nested_until = Some(item.end);
                            continue;
                        }
                        if role == Role::Row {
                            row += 1;
                            col = 0;
                        } else if is_cell(role) {
                            if row == 0 {
                                row = 1;
                            }
                            col += 1;
                            cols = cols.max(col);
                            cur_cell = Some((row, col));
                            cell_end = Some(item.end);
                            item.cell = cur_cell;
                            item.table = Some(i);
                            continue;
                        }
                        if let (Some(c), Some(ce)) = (cur_cell, cell_end) {
                            if j <= ce {
                                item.cell = Some(c);
                                item.table = Some(i);
                            }
                        }
                    }
                    self.items[i].size = (row, cols);
                }
                _ => {}
            }
        }
        // Land on the first real line.
        self.pos = self.next_line_from(0).unwrap_or(0);
    }

    pub fn current(&self) -> Option<&Item> {
        self.items.get(self.pos)
    }

    /// First non-marker item at or after `i`.
    fn next_line_from(&self, i: usize) -> Option<usize> {
        (i..self.items.len()).find(|&j| !self.items[j].marker)
    }

    /// Text of a line as spoken (markers speak their container description).
    pub fn line_text(&self, i: usize, opts: &SpeechOptions) -> String {
        let Some(it) = self.items.get(i) else { return String::new() };
        if it.marker {
            return self.marker_text(i);
        }
        let mut t = speak_object(&it.info, Reason::Browse, opts);
        if it.link.is_some() {
            // "heading level 3, link, Title"
            t = match t.split_once(", ") {
                Some((head, rest)) => format!("{head}, link, {rest}"),
                None => format!("{t}, link"),
            };
        } else if let Some(l) = it.heading {
            // "heading level 3, link, Title, visited"
            t = match t.find(", link") {
                Some(i) => format!("heading level {l}, link, {}{}", &t[..i], &t[i + ", link".len()..]),
                None => format!("heading level {l}, {t}"),
            };
        }
        match it.in_list.filter(|_| self.app && it.info.position.is_none()) {
            Some((p, n)) if !t.is_empty() => format!("{t}, {p} of {n}"),
            _ => t,
        }
    }

    /// Plain text of a line (character/word navigation, copy).
    pub fn plain_text(&self, i: usize) -> String {
        self.items.get(i).map(|it| it.info.display_text().to_string()).unwrap_or_default()
    }

    fn marker_text(&self, i: usize) -> String {
        let it = &self.items[i];
        let name = it.info.name.trim();
        let with_name = |base: String| if name.is_empty() { base } else { format!("{name}, {base}") };
        match it.info.role {
            Role::List => with_name(format!("list with {} items", it.size.0)),
            Role::Table | Role::Grid => with_name(format!("table with {} rows and {} columns", it.size.0, it.size.1)),
            Role::Landmark => {
                let kind = if it.info.role_text.is_empty() || it.info.role_text.eq_ignore_ascii_case("landmark") { String::new() } else { it.info.role_text.clone() };
                match (name.is_empty(), kind.is_empty()) {
                    (true, true) => "landmark".into(),
                    (false, true) => format!("{name} landmark"),
                    (true, false) => format!("{kind} landmark"),
                    (false, false) if name.eq_ignore_ascii_case(&kind) => format!("{kind} landmark"),
                    (false, false) => format!("{name}, {kind} landmark"),
                }
            }
            Role::BlockQuote => with_name("block quote".into()),
            Role::Article => with_name("article".into()),
            Role::Frame => with_name("frame".into()),
            Role::Figure => with_name("figure".into()),
            Role::Dialog => with_name("dialog".into()),
            Role::Toolbar => with_name("tool bar".into()),
            Role::TabList => with_name("tab control".into()),
            Role::MenuBar => with_name("menu bar".into()),
            Role::Tree => with_name(format!("tree view with {} items", it.size.0)),
            Role::Group | Role::TabPanel => with_name("grouping".into()),
            Role::ListItem | Role::Row => String::new(),
            r if is_cell(r) => it.cell.map(|(r, c)| format!("row {r}, column {c}")).unwrap_or_default(),
            _ => String::new(),
        }
    }

    /// Context announcements when moving from line `from` to line `to`, as
    /// NVDA does: "out of list", "list with 3 items", "row 2, column 1".
    pub fn transition(&self, from: Option<usize>, to: usize) -> Vec<String> {
        let inside = |m: usize, i: usize| m < i && i <= self.items[m].end;
        let mut out = vec![];
        if let Some(f) = from {
            // Left containers, innermost first.
            let mut left: Vec<usize> = (0..f.min(self.items.len())).filter(|&m| self.items[m].marker && inside(m, f) && !inside(m, to) && m != to).collect();
            left.sort_by(|a, b| b.cmp(a));
            for m in left {
                let w = match self.items[m].info.role {
                    Role::List => "out of list",
                    Role::Table | Role::Grid => "out of table",
                    Role::BlockQuote => "out of block quote",
                    Role::Landmark => "out of landmark",
                    Role::Frame => "out of frame",
                    Role::Article => "out of article",
                    Role::Dialog => "out of dialog",
                    Role::Toolbar => "out of tool bar",
                    Role::Tree => "out of tree view",
                    _ => continue,
                };
                out.push(w.to_string());
            }
        }
        // Entered containers, outermost first.
        let entered: Vec<usize> = (0..to).filter(|&m| self.items[m].marker && inside(m, to) && from.is_none_or(|f| !inside(m, f) && m != f)).collect();
        let mut cell_said = false;
        for m in entered {
            if is_cell(self.items[m].info.role) {
                continue;
            }
            let t = self.marker_text(m);
            if !t.is_empty() {
                out.push(t);
            }
        }
        // Cell coordinates whenever the cell changes.
        let to_cell = self.items[to].cell.zip(self.items[to].table);
        let from_cell = from.and_then(|f| self.items.get(f)).and_then(|i| i.cell.zip(i.table));
        if let Some(((r, c), t)) = to_cell {
            if from_cell != Some(((r, c), t)) {
                match from_cell {
                    Some(((fr, _), ft)) if ft == t && fr == r => out.push(format!("column {c}")),
                    _ => out.push(format!("row {r}, column {c}")),
                }
                cell_said = true;
            }
        }
        let _ = cell_said;
        out
    }

    /// Full announcement for landing on line `to` coming from line `from`.
    pub fn speak_move(&self, from: Option<usize>, to: usize, opts: &SpeechOptions) -> String {
        let mut parts = self.transition(from, to);
        let line = self.line_text(to, opts);
        if !line.is_empty() {
            parts.push(line);
        } else if parts.is_empty() {
            parts.push("blank".into());
        }
        parts.join(", ")
    }

    pub fn move_line(&mut self, forward: bool) -> bool {
        let next = if forward {
            (self.pos + 1..self.items.len()).find(|&j| !self.items[j].marker)
        } else {
            (0..self.pos).rev().find(|&j| !self.items[j].marker)
        };
        match next {
            Some(j) => {
                self.pos = j;
                self.col = 0;
                true
            }
            None => false,
        }
    }

    /// Move by `n` lines (page up/down). Returns false at the edge.
    pub fn move_lines(&mut self, forward: bool, n: usize) -> bool {
        let mut moved = false;
        for _ in 0..n {
            if !self.move_line(forward) {
                break;
            }
            moved = true;
        }
        moved
    }

    /// Quick navigation. Returns the index of the matching element (which
    /// may be a structure marker) or None when nothing matches. The cursor
    /// moves to the element's first line.
    pub fn quick_nav(&mut self, cmd: Command) -> Option<usize> {
        let (forward, m) = match cmd {
            Command::NextLandmark | Command::PrevLandmark if self.app => {
                (cmd == Command::NextLandmark, Box::new(is_app_section) as Box<dyn Fn(&Item) -> bool>)
            }
            _ => matcher(cmd)?,
        };
        // Search from the current line, treating the container we're in as passed.
        let found = if forward {
            (self.pos + 1..self.items.len()).find(|&i| m(&self.items[i]))
        } else {
            let start = self.marker_owning(self.pos, &m).unwrap_or(self.pos);
            (0..start).rev().find(|&i| m(&self.items[i]))
        };
        if let Some(i) = found {
            self.pos = if self.items[i].marker { self.next_line_from(i).filter(|&j| j <= self.items[i].end).unwrap_or(i) } else { i };
            self.col = 0;
        }
        found
    }

    /// The window's main typing field: a message box, a document, a form's
    /// only field. Search boxes come last; among the rest the last one in
    /// reading order wins (compose boxes sit below the conversation).
    pub fn main_field(&self) -> Option<usize> {
        let typeable = |it: &Item| {
            let i = &it.info;
            !it.marker && it.node.is_some() && !i.states.contains(States::READ_ONLY) && !i.states.contains(States::UNAVAILABLE)
                && (matches!(i.role, Role::Edit | Role::SearchField | Role::Document | Role::Terminal)
                    || (i.role == Role::ComboBox && i.states.contains(States::EDITABLE))
                    || i.states.contains(States::EDITABLE))
        };
        let searchy = |it: &Item| it.info.role == Role::SearchField || it.info.name.to_lowercase().contains("search");
        let fields: Vec<usize> = (0..self.items.len()).filter(|&i| typeable(&self.items[i])).collect();
        fields.iter().rev().copied().find(|&i| !searchy(&self.items[i])).or_else(|| fields.last().copied())
    }

    /// The first or last item of the list (or table, tree) around the
    /// cursor; outside any list, of the largest list in the window. In a
    /// chat that is the oldest or the newest message.
    pub fn list_edge(&mut self, last: bool) -> Option<usize> {
        let is_list = |it: &Item| it.marker && matches!(it.info.role, Role::List | Role::Table | Role::Grid | Role::Tree);
        let m = self.marker_owning(self.pos, &is_list).or_else(|| {
            (0..self.items.len()).filter(|&k| is_list(&self.items[k])).max_by_key(|&k| self.items[k].end - k)
        })?;
        let end = self.items[m].end.min(self.items.len().saturating_sub(1));
        // Rows or list items directly inside it, in order.
        let depth = self.items[m].depth;
        // Its children, whatever they are (WhatsApp's chat rows are plain
        // groups): the shallowest items inside it.
        let inside: Vec<usize> = (m + 1..=end).filter(|&k| self.items[k].depth > depth).collect();
        let shallowest = inside.iter().map(|&k| self.items[k].depth).min();
        let kids: Vec<usize> = inside.into_iter().filter(|&k| Some(self.items[k].depth) == shallowest).collect();
        let k = if last { *kids.last()? } else { *kids.first()? };
        self.pos = if self.items[k].marker { self.next_line_from(k).filter(|&j| j <= self.items[k].end.max(k)).unwrap_or(k) } else { k };
        self.col = 0;
        Some(k)
    }

    /// Tab / shift+Tab in explore mode: the next control, wrapping around.
    pub fn next_control(&mut self, forward: bool) -> Option<usize> {
        let n = self.items.len();
        if n == 0 {
            return None;
        }
        let found = (1..=n).map(|k| if forward { (self.pos + k) % n } else { (self.pos + n - k % n) % n }).find(|&i| is_control(&self.items[i]))?;
        self.pos = found;
        self.col = 0;
        Some(found)
    }

    /// The innermost marker matching `m` that contains line `i`.
    fn marker_owning(&self, i: usize, m: &dyn Fn(&Item) -> bool) -> Option<usize> {
        (0..i).rev().find(|&k| self.items[k].marker && m(&self.items[k]) && self.items[k].end >= i)
    }

    /// Text for a quick-nav landing: the element, then its first line.
    pub fn speak_found(&self, found: usize, from: Option<usize>, opts: &SpeechOptions) -> String {
        if self.items[found].marker {
            let mut parts = vec![];
            // Containers outside the found one that we also entered.
            for t in self.transition(from, found) {
                parts.push(t);
            }
            let mt = self.marker_text(found);
            if !mt.is_empty() {
                parts.push(mt);
            }
            if self.pos != found {
                let inner = self.transition(Some(found), self.pos);
                parts.extend(inner);
                parts.push(self.line_text(self.pos, opts));
            }
            return parts.into_iter().filter(|p| !p.is_empty()).collect::<Vec<_>>().join(", ");
        }
        self.speak_move(from, found, opts)
    }

    /// `,` / `shift+,`: jump past the end or to the start of the container.
    pub fn container_jump(&mut self, to_end: bool) -> Option<String> {
        let m = (0..self.pos).rev().find(|&k| {
            let it = &self.items[k];
            it.marker && it.end >= self.pos && matches!(it.info.role, Role::List | Role::Table | Role::Grid | Role::BlockQuote | Role::Landmark | Role::Article | Role::Frame | Role::Dialog)
        })?;
        let target = if to_end { self.next_line_from(self.items[m].end + 1)? } else { self.next_line_from(m + 1)? };
        self.pos = target;
        self.col = 0;
        Some(String::new())
    }

    /// Table navigation from the current cell (dr/dc = row/column delta).
    pub fn table_move(&mut self, dr: i32, dc: i32) -> Result<(), &'static str> {
        let it = self.items.get(self.pos).ok_or("not in a table")?;
        let ((r, c), t) = it.cell.zip(it.table).ok_or("not in a table")?;
        let (tr, tc) = (r as i32 + dr, c as i32 + dc);
        if tr < 1 || tc < 1 {
            return Err("edge of table");
        }
        let end = self.items[t].end;
        let cell = (t + 1..=end).find(|&j| is_cell(self.items[j].info.role) && self.items[j].table == Some(t) && self.items[j].cell == Some((tr as u32, tc as u32))).ok_or("edge of table")?;
        let first = self.next_line_from(cell + 1).filter(|&j| j <= self.items[cell].end).unwrap_or(cell);
        self.pos = first;
        self.col = 0;
        Ok(())
    }

    /// Elements list (speechyaap+F7): (index, label) for a category.
    pub fn elements(&self, role_filter: impl Fn(&Item) -> bool) -> Vec<(usize, String)> {
        let opts = SpeechOptions { report_position: false, ..SpeechOptions::default() };
        self.items
            .iter()
            .enumerate()
            .filter(|(_, it)| role_filter(it))
            .map(|(i, it)| {
                let label = match it.info.role {
                    Role::Landmark => self.marker_text(i),
                    Role::Heading => match it.info.level {
                        Some(level) => format!("{}, level {level}", it.info.name.trim()),
                        None => self.line_text(i, &opts),
                    },
                    _ => self.line_text(i, &opts),
                };
                (i, label)
            })
            .collect()
    }

    /// Full text, for say-all in browse mode.
    pub fn lines_from(&self, start: usize, opts: &SpeechOptions) -> Vec<(usize, String)> {
        let mut out = vec![];
        let mut prev = None;
        for i in start..self.items.len() {
            if self.items[i].marker {
                continue;
            }
            let t = self.speak_move(prev, i, opts);
            prev = Some(i);
            if !t.is_empty() && t != "blank" {
                out.push((i, t));
            }
        }
        out
    }

    /// Preserve the reading position even when a provider exposes several
    /// text runs on the same native accessibility object.
    pub fn restore_cursor(&mut self, old: &BrowseBuffer) -> bool {
        let Some(previous) = old.current() else { return false };
        let Some(key) = previous.node.as_ref().map(|n| n.key()) else { return false };
        let position = self.items.iter().enumerate()
            .filter(|(_, it)| it.marker == previous.marker && it.node.as_ref().is_some_and(|n| n.key() == key))
            .min_by_key(|(i, it)| (it.info.display_text() != previous.info.display_text(), i.abs_diff(old.pos)))
            .map(|(i, _)| i);
        let Some(i) = position else { return false };
        self.pos = i;
        self.col = old.col.min(self.items[i].info.display_text().chars().count().saturating_sub(1));
        true
    }

    /// Re-position after a rebuild (page update) near the same item.
    pub fn find_node(&self, key: u64) -> Option<usize> {
        // The index is only a hint: items are public and may have been edited.
        if let Some(&i) = self.index.get(&key) {
            if self.items.get(i).is_some_and(|it| !it.marker && it.node.as_ref().is_some_and(|n| n.key() == key)) {
                return Some(i);
            }
        }
        self.items.iter().position(|it| !it.marker && it.node.as_ref().is_some_and(|n| n.key() == key))
    }
}

/// List bullets browsers put in list item text; the list itself is announced.
/// First descendant with `role`, a few levels down.
fn find_in(nodes: &[Node], role: Role, depth: u8) -> Option<Node> {
    for n in nodes {
        if n.info().role == role {
            return Some(n.clone());
        }
        if depth > 0 {
            if let Some(f) = find_in(&n.children(), role, depth - 1) {
                return Some(f);
            }
        }
    }
    None
}

fn is_bullet(seg: &str) -> bool {
    matches!(seg.trim(), "•" | "◦" | "▪" | "▫" | "■" | "□" | "‣" | "⁃" | "-" | "*")
}

fn collect_text(nodes: &[Node], depth: u8) -> String {
    let mut out = String::new();
    for n in nodes {
        let i = n.info();
        let t = if !i.name.is_empty() { i.name } else { i.value };
        let t = if t.is_empty() { n.hypertext().map(|h| h.replace(EMBED, " ")).unwrap_or_default() } else { t };
        if !t.trim().is_empty() {
            if !out.is_empty() {
                out.push(' ');
            }
            out.push_str(t.trim());
        } else if depth > 0 {
            let inner = collect_text(&n.children(), depth - 1);
            if !inner.is_empty() {
                if !out.is_empty() {
                    out.push(' ');
                }
                out.push_str(&inner);
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::StaticNode;
    use std::sync::Arc;

    struct B(u64);
    impl B {
        fn n(&mut self, role: Role, name: &str) -> Arc<StaticNode> {
            self.0 += 1;
            StaticNode::new(self.0, NodeInfo::new(role, name))
        }
        fn h(&mut self, level: u32, name: &str) -> Arc<StaticNode> {
            self.0 += 1;
            let mut i = NodeInfo::new(Role::Heading, name);
            i.level = Some(level);
            StaticNode::new(self.0, i)
        }
    }

    #[test]
    fn refresh_preserves_text_run_and_character() {
        let owner: Node = B(0).n(Role::Paragraph, "");
        let run = |name| Item::new(NodeInfo::new(Role::StaticText, name), Some(owner.clone()), 1, false);
        let old = BrowseBuffer { items: vec![run("first"), run("café")], pos: 1, col: 3, ..Default::default() };
        let mut fresh = BrowseBuffer { items: vec![run("first"), run("inserted"), run("café")], ..Default::default() };
        assert!(fresh.restore_cursor(&old));
        assert_eq!((fresh.pos, fresh.col), (2, 3));
        fresh.items = vec![run("é")];
        assert!(fresh.restore_cursor(&old));
        assert_eq!((fresh.pos, fresh.col), (0, 0));
    }

    /// Worst cases: a chat with 80,000 messages and a tree nested 500 levels
    /// deep. Reading stays bounded in size and time and never overflows.
    #[test]
    fn huge_and_deep_windows_stay_bounded() {
        let mut b = B(0);
        let root = b.n(Role::Window, "Huge");
        let list = root.add(b.n(Role::List, "Messages"));
        for i in 0..80_000 {
            list.add(b.n(Role::StaticText, &format!("message {i}")));
        }
        let t0 = std::time::Instant::now();
        let buf = BrowseBuffer::build(&(root as Node));
        assert!(buf.truncated, "capped");
        assert!(buf.items.len() <= MAX_ITEMS + 64);
        assert!(t0.elapsed() < std::time::Duration::from_secs(5), "{:?}", t0.elapsed());

        let mut b = B(200_000);
        let root = b.n(Role::Window, "Deep");
        let mut cur = root.clone();
        for _ in 0..500 {
            cur = cur.add(b.n(Role::Group, ""));
        }
        cur.add(b.n(Role::Button, "Buried"));
        let buf = BrowseBuffer::build(&(root as Node));
        assert!(buf.items.len() < 600);
    }

    /// A chat window: a list of chats, a list of messages, a search box at
    /// the top and the message box at the bottom (WhatsApp, Slack, Teams).
    #[test]
    fn list_rows_that_are_plain_groups() {
        // WhatsApp: a table of chats whose rows are named groups.
        let mut b = B(500);
        let root = b.n(Role::Window, "WhatsApp");
        let table = root.add(b.n(Role::List, "Chats"));
        for name in ["Ann", "Bob", "Cy"] {
            let row = table.add(b.n(Role::Group, name));
            row.add(b.n(Role::StaticText, &format!("{name}: last message")));
        }
        let mut buf = BrowseBuffer::build(&(root as Node));
        buf.list_edge(true).expect("last chat");
        assert!(buf.plain_text(buf.pos).contains("Cy"), "{}", buf.plain_text(buf.pos));
        buf.list_edge(false).expect("first chat");
        assert!(buf.plain_text(buf.pos).contains("Ann"), "{}", buf.plain_text(buf.pos));
    }

    #[test]
    fn chat_window_main_field_and_newest_message() {
        let mut b = B(0);
        let root = b.n(Role::Window, "Chat");
        root.add(b.n(Role::SearchField, "Search"));
        let chats = root.add(b.n(Role::List, "Chats"));
        for name in ["Ann", "Bob", "Cy"] {
            chats.add(b.n(Role::ListItem, "")).add(b.n(Role::StaticText, name));
        }
        let msgs = root.add(b.n(Role::List, "Messages"));
        for (i, text) in ["hi", "how are you", "see you at 5", "ok", "bye"].iter().enumerate() {
            let m = msgs.add(b.n(Role::ListItem, ""));
            m.add(b.n(Role::StaticText, text));
            m.add(b.n(Role::StaticText, &format!("10:0{i}")));
        }
        root.add(b.n(Role::Edit, "Type a message"));
        let mut buf = BrowseBuffer::build(&(root as Node));
        let f = buf.main_field().expect("a field");
        assert_eq!(buf.items[f].info.name, "Type a message", "the message box, not the search box");
        // Outside any list: the largest list (the conversation).
        buf.pos = 0;
        buf.list_edge(true).expect("newest");
        assert_eq!(buf.plain_text(buf.pos), "bye");
        buf.list_edge(false).expect("oldest");
        assert_eq!(buf.plain_text(buf.pos), "hi");
        // Inside the chat list: its own edges.
        let ann = (0..buf.items.len()).find(|&i| buf.plain_text(i) == "Ann").unwrap();
        buf.pos = ann;
        buf.list_edge(true).expect("last chat");
        assert_eq!(buf.plain_text(buf.pos), "Cy");
        // A window with only a search box still has a field to type in.
        let mut b = B(100);
        let only = b.n(Role::Window, "Find");
        only.add(b.n(Role::SearchField, "Search"));
        assert!(BrowseBuffer::build(&(only as Node)).main_field().is_some());
    }

    /// A realistic page: banner, nav list of links, main with headings,
    /// paragraph with an inline link, a table, a form, a footer.
    pub fn sample_page() -> Node {
        let mut b = B(0);
        let root = b.n(Role::WebArea, "Example page");
        root.add(b.h(1, "Welcome"));
        root.add(b.n(Role::StaticText, "Intro paragraph text."));
        let mut navi = NodeInfo::new(Role::Landmark, "");
        navi.role_text = "navigation".into();
        let nav = root.add(StaticNode::new(900, navi));
        let list = nav.add(b.n(Role::List, ""));
        for name in ["Home", "About"] {
            let li = list.add(b.n(Role::ListItem, ""));
            let l = li.add(b.n(Role::Link, ""));
            l.add(b.n(Role::StaticText, name));
        }
        root.add(b.h(2, "Prices"));
        let table = root.add(b.n(Role::Table, "Fruit"));
        for (r, cells) in [["Fruit", "Price"], ["Apple", "1"], ["Pear", "2"]].iter().enumerate() {
            let row = table.add(b.n(Role::Row, ""));
            for c in cells.iter() {
                let cell = row.add(b.n(if r == 0 { Role::ColumnHeader } else { Role::Cell }, ""));
                cell.add(b.n(Role::StaticText, c));
            }
        }
        root.add(b.h(2, "Sign in"));
        root.add(b.n(Role::Edit, "Email"));
        root.add(b.n(Role::CheckBox, "Remember me"));
        root.add(b.n(Role::Button, "Submit"));
        root.add(b.n(Role::Group, ""));
        root.add(b.n(Role::StaticText, "Footer"));
        root as Node
    }

    fn lines(b: &BrowseBuffer) -> Vec<String> {
        let o = SpeechOptions::default();
        (0..b.items.len()).filter(|&i| !b.items[i].marker).map(|i| b.line_text(i, &o)).collect()
    }

    #[test]
    fn lines_skip_structure_markers() {
        let b = BrowseBuffer::build(&sample_page());
        assert_eq!(
            lines(&b),
            vec![
                "heading level 1, Welcome",
                "Intro paragraph text.",
                "Home, link",
                "About, link",
                "heading level 2, Prices",
                "Fruit",
                "Price",
                "Apple",
                "1",
                "Pear",
                "2",
                "heading level 2, Sign in",
                "Email, edit",
                "Remember me, check box, not checked",
                "Submit, button",
                "Footer",
            ]
        );
        assert_eq!(b.title, "Example page");
        assert_eq!(b.current().unwrap().info.name, "Welcome", "starts on the first line");
    }

    #[test]
    fn down_arrow_announces_entering_and_leaving_containers() {
        let mut b = BrowseBuffer::build(&sample_page());
        let o = SpeechOptions::default();
        let mut said = vec![];
        loop {
            let from = b.pos;
            if !b.move_line(true) {
                break;
            }
            said.push(b.speak_move(Some(from), b.pos, &o));
        }
        assert_eq!(said[0], "Intro paragraph text.");
        assert_eq!(said[1], "navigation landmark, list with 2 items, Home, link");
        assert_eq!(said[2], "About, link");
        assert_eq!(said[3], "out of list, out of landmark, heading level 2, Prices");
        assert_eq!(said[4], "Fruit, table with 3 rows and 2 columns, row 1, column 1, Fruit");
        assert_eq!(said[5], "column 2, Price");
        assert_eq!(said[6], "row 2, column 1, Apple");
        assert_eq!(said[10], "out of table, heading level 2, Sign in");
    }

    #[test]
    fn quick_navigation_like_nvda() {
        let mut b = BrowseBuffer::build(&sample_page());
        let o = SpeechOptions::default();
        let go = |b: &mut BrowseBuffer, c: Command| {
            let from = b.pos;
            b.quick_nav(c).map(|f| b.speak_found(f, Some(from), &o))
        };
        assert_eq!(go(&mut b, Command::NextHeading).as_deref(), Some("heading level 2, Prices"));
        assert_eq!(go(&mut b, Command::NextHeading).as_deref(), Some("heading level 2, Sign in"));
        assert_eq!(go(&mut b, Command::NextHeading), None);
        assert_eq!(go(&mut b, Command::PrevHeading1).as_deref(), Some("heading level 1, Welcome"));
        assert_eq!(go(&mut b, Command::NextLink).as_deref(), Some("navigation landmark, list with 2 items, Home, link"));
        assert_eq!(go(&mut b, Command::NextLink).as_deref(), Some("About, link"));
        assert_eq!(go(&mut b, Command::NextTable).as_deref(), Some("out of list, out of landmark, Fruit, table with 3 rows and 2 columns, row 1, column 1, Fruit"));
        assert_eq!(go(&mut b, Command::NextEdit).as_deref(), Some("out of table, Email, edit"));
        assert_eq!(go(&mut b, Command::NextCheckBox).as_deref(), Some("Remember me, check box, not checked"));
        assert_eq!(go(&mut b, Command::NextButton).as_deref(), Some("Submit, button"));
        assert_eq!(go(&mut b, Command::PrevFormField).as_deref(), Some("Remember me, check box, not checked"));
        assert_eq!(go(&mut b, Command::PrevLandmark).as_deref(), Some("navigation landmark, list with 2 items, Home, link"));
        assert_eq!(go(&mut b, Command::NextList), None, "already inside the only list");
        assert_eq!(go(&mut b, Command::NextNotLink).as_deref(), Some("out of list, out of landmark, Fruit, table with 3 rows and 2 columns, row 1, column 1, Fruit"));
    }

    #[test]
    fn tables_and_containers() {
        let mut b = BrowseBuffer::build(&sample_page());
        let o = SpeechOptions::default();
        b.quick_nav(Command::NextTable);
        assert_eq!(b.plain_text(b.pos), "Fruit");
        b.table_move(1, 0).unwrap();
        assert_eq!(b.plain_text(b.pos), "Apple");
        b.table_move(0, 1).unwrap();
        assert_eq!(b.plain_text(b.pos), "1");
        assert_eq!(b.table_move(0, 1), Err("edge of table"));
        let from = b.pos;
        b.table_move(1, 0).unwrap();
        assert_eq!(b.speak_move(Some(from), b.pos, &o), "row 3, column 2, 2");
        // Comma: past the end of the table.
        let from = b.pos;
        b.container_jump(true).unwrap();
        assert_eq!(b.speak_move(Some(from), b.pos, &o), "out of table, heading level 2, Sign in");
        assert!(b.container_jump(true).is_none(), "not in a container");
    }

    #[test]
    fn hypertext_paragraphs_are_read_with_inline_links() {
        // AT-SPI: a paragraph's text is "Read the " + link + " now."
        let mut b = B(0);
        let root = b.n(Role::WebArea, "Doc");
        let p = root.add(b.n(Role::Paragraph, ""));
        *p.hyper.write().unwrap() = Some(format!("Read the {EMBED} now."));
        let l = p.add(b.n(Role::Link, ""));
        *l.hyper.write().unwrap() = Some("manual".into());
        let h = root.add(b.n(Role::Heading, ""));
        *h.hyper.write().unwrap() = Some("Chapter one".into());
        let buf = BrowseBuffer::build(&(root as Node));
        assert_eq!(lines(&buf), vec!["Read the", "manual, link", "now.", "heading, Chapter one"]);
    }

    #[test]
    fn controls_inside_labels_and_duplicate_text() {
        let mut b = B(0);
        let root = b.n(Role::WebArea, "Doc");
        // Firefox: <label><input type=checkbox> Remember me</label>
        let label = root.add(b.n(Role::Label, "Remember me"));
        label.add(b.n(Role::CheckBox, "Remember me"));
        // Safari: a text object repeating itself as a child.
        let t = root.add(b.n(Role::StaticText, "Email"));
        t.add(b.n(Role::StaticText, "Email"));
        let buf = BrowseBuffer::build(&(root as Node));
        assert_eq!(lines(&buf), vec!["Remember me", "Remember me, check box, not checked", "Email"]);
    }

    #[test]
    fn cards_links_in_headings_and_headings_in_links() {
        let opts = SpeechOptions::default();
        let page = StaticNode::new(1, NodeInfo::new(Role::WebArea, "Cards"));
        let mut h3 = NodeInfo::new(Role::Heading, "");
        h3.level = Some(3);
        let h = page.add(StaticNode::new(2, h3.clone()));
        let l = h.add(StaticNode::new(3, NodeInfo::new(Role::Link, "")));
        l.add(StaticNode::new(4, NodeInfo::new(Role::StaticText, "Slime Season 4")));
        let card = page.add(StaticNode::new(5, NodeInfo::new(Role::Link, "")));
        let h2 = card.add(StaticNode::new(6, h3));
        h2.add(StaticNode::new(7, NodeInfo::new(Role::StaticText, "The Movie")));
        card.add(StaticNode::new(8, NodeInfo::new(Role::StaticText, "Episode 12")));
        let mut b = BrowseBuffer::build(&(page as Node));
        // Link inside a heading: said, found by K, and Enter's target. It is
        // the first line, where browse mode starts.
        let f = b.pos;
        assert_eq!(b.line_text(f, &opts), "heading level 3, link, Slime Season 4");
        assert_eq!(b.items[f].link.as_ref().map(|n| n.key()), Some(3));
        // Heading inside a link: H finds it, and K finds it as a link.
        let g = b.quick_nav(Command::NextHeading).unwrap();
        assert_eq!(b.line_text(g, &opts), "heading level 3, link, The Movie Episode 12");
        assert_eq!(b.items[g].info.role, Role::Link);
        assert_eq!(b.quick_nav(Command::PrevLink), Some(f));
        assert_eq!(b.quick_nav(Command::NextHeading3), Some(g));
    }

    #[test]
    fn elements_list_categories() {
        let b = BrowseBuffer::build(&sample_page());
        let links = b.elements(|i| i.info.role == Role::Link);
        assert_eq!(links.iter().map(|(_, l)| l.as_str()).collect::<Vec<_>>(), vec!["Home, link", "About, link"]);
        let heads = b.elements(|i| i.info.role == Role::Heading);
        assert_eq!(heads[1].1, "Prices, level 2");
        let lm = b.elements(|i| i.marker && i.info.role == Role::Landmark);
        assert_eq!(lm[0].1, "navigation landmark");
    }
}
