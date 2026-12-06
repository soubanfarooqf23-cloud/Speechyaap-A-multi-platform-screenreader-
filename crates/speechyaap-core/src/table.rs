//! Table navigation outside browse mode (NVDA's `documentBase` table
//! scripts and Excel/UIA grid support): move between cells, read whole rows
//! and columns, and report row/column headers.
//!
//! Platforms with a grid API (UIA GridItem: Excel, File Explorer details
//! view, DataGrids) answer through [`Accessible::grid_location`]; everywhere
//! else the object tree is used: a table holds rows, a row holds cells.

use crate::model::{Node, Role};

fn is_cell(r: Role) -> bool {
    matches!(r, Role::Cell | Role::ColumnHeader | Role::RowHeader)
}

fn is_row(r: Role) -> bool {
    matches!(r, Role::Row | Role::TreeItem | Role::ListItem)
}

fn is_table(r: Role) -> bool {
    matches!(r, Role::Table | Role::Grid | Role::Tree | Role::List)
}

/// A cell position inside a table.
#[derive(Clone)]
pub struct CellRef {
    pub table: Node,
    pub row: usize,
    pub col: usize,
    pub cell: Node,
}

/// Rows of a table as nodes (tree fallback). Row groups (thead/tbody) are
/// flattened.
pub fn rows(table: &Node) -> Vec<Node> {
    let mut out = vec![];
    for c in table.children() {
        let r = c.info().role;
        if is_row(r) {
            out.push(c);
        } else if matches!(r, Role::Group | Role::Unknown | Role::Pane) {
            out.extend(c.children().into_iter().filter(|g| is_row(g.info().role)));
        }
    }
    out
}

/// Find the cell containing `n` (n itself or an ancestor) and its position.
pub fn locate(n: &Node) -> Option<CellRef> {
    let mut cur = Some(n.clone());
    for _ in 0..8 {
        let c = cur?;
        if let Some((row, col, table)) = c.grid_location() {
            return Some(CellRef { table, row, col, cell: c });
        }
        let info = c.info();
        let parent = c.parent();
        if is_cell(info.role) || (is_row(info.role) && parent.as_ref().is_some_and(|p| is_table(p.info().role)) && info.role != Role::ListItem) {
            // A row-less cell (outline row in Finder) is its own column 0.
            let (row_node, col) = if is_cell(info.role) {
                let row = parent.clone()?;
                let col = row.children().iter().position(|k| k.key() == c.key())?;
                (row, col)
            } else {
                (c.clone(), 0)
            };
            let mut table = row_node.parent()?;
            if !is_table(table.info().role) {
                table = table.parent()?;
            }
            let row = rows(&table).iter().position(|r| r.key() == row_node.key())?;
            return Some(CellRef { table, row, col, cell: c });
        }
        if is_table(info.role) {
            return None;
        }
        cur = parent;
    }
    None
}

/// The cell at (row, col), or None outside the table.
pub fn cell_at(table: &Node, row: usize, col: usize) -> Option<Node> {
    if let Some(c) = table.grid_cell(row, col) {
        return Some(c);
    }
    let r = rows(table).into_iter().nth(row)?;
    let kids = r.children();
    if kids.is_empty() && col == 0 {
        return Some(r);
    }
    kids.into_iter().nth(col)
}

pub fn size(table: &Node) -> (usize, usize) {
    if let Some(s) = table.grid_size() {
        return s;
    }
    let rs = rows(table);
    let cols = rs.iter().take(50).map(|r| r.children().len().max(1)).max().unwrap_or(0);
    (rs.len(), cols)
}

/// Spoken text of a cell: its own name/value or the text inside it.
pub fn cell_text(cell: &Node) -> String {
    let i = cell.info();
    let own = if !i.name.is_empty() { i.name.clone() } else { i.value.clone() };
    if !own.is_empty() {
        return own;
    }
    let mut parts = vec![];
    for k in cell.children().into_iter().take(20) {
        let t = cell_text(&k);
        if !t.is_empty() {
            parts.push(t);
        }
    }
    parts.join(" ")
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Move {
    Left,
    Right,
    Up,
    Down,
    FirstCol,
    LastCol,
    FirstRow,
    LastRow,
}

/// Target position of a move, or None at the edge of the table.
pub fn target(at: &CellRef, m: Move) -> Option<(usize, usize)> {
    let (rows, cols) = size(&at.table);
    let (r, c) = (at.row, at.col);
    let t = match m {
        Move::Left => (r, c.checked_sub(1)?),
        Move::Right if c + 1 < cols => (r, c + 1),
        Move::Up => (r.checked_sub(1)?, c),
        Move::Down if r + 1 < rows => (r + 1, c),
        Move::FirstCol => (r, 0),
        Move::LastCol => (r, cols.checked_sub(1)?),
        Move::FirstRow => (0, c),
        Move::LastRow => (rows.checked_sub(1)?, c),
        _ => return None,
    };
    (t != (r, c)).then_some(t)
}

/// Header text for a column / row. Explicit headers (set with
/// speechyaap+shift+c / r) win; otherwise ColumnHeader/RowHeader cells are used.
pub fn column_header(table: &Node, col: usize, header_row: Option<usize>) -> Option<String> {
    if let Some(hr) = header_row {
        return cell_at(table, hr, col).map(|c| cell_text(&c)).filter(|t| !t.is_empty());
    }
    let first = cell_at(table, 0, col)?;
    (first.info().role == Role::ColumnHeader).then(|| cell_text(&first)).filter(|t| !t.is_empty())
}

pub fn row_header(table: &Node, row: usize, header_col: Option<usize>) -> Option<String> {
    if let Some(hc) = header_col {
        return cell_at(table, row, hc).map(|c| cell_text(&c)).filter(|t| !t.is_empty());
    }
    let first = cell_at(table, row, 0)?;
    (first.info().role == Role::RowHeader).then(|| cell_text(&first)).filter(|t| !t.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{NodeInfo, StaticNode};
    use std::sync::Arc;

    fn grid() -> (Node, Vec<Vec<Node>>) {
        let t = StaticNode::new(1, NodeInfo::new(Role::Table, "Hours"));
        let mut id = 10;
        let mut cells = vec![];
        for (ri, row) in [["Day", "Open"], ["Mon", "9"], ["Sun", "closed"]].iter().enumerate() {
            let r = t.add(StaticNode::new(100 + ri as u64, NodeInfo::new(Role::Row, "")));
            let mut rc = vec![];
            for v in row {
                id += 1;
                let role = if ri == 0 { Role::ColumnHeader } else { Role::Cell };
                rc.push(r.add(StaticNode::new(id, NodeInfo::new(role, *v))) as Node);
            }
            cells.push(rc);
        }
        (t as Node, cells)
    }

    #[test]
    fn locate_move_and_headers() {
        let (t, cells) = grid();
        let at = locate(&cells[1][1]).unwrap();
        assert_eq!((at.row, at.col), (1, 1));
        assert_eq!(size(&t), (3, 2));
        assert_eq!(target(&at, Move::Down), Some((2, 1)));
        assert_eq!(target(&at, Move::Right), None);
        assert_eq!(target(&at, Move::FirstCol), Some((1, 0)));
        assert_eq!(cell_text(&cell_at(&t, 2, 1).unwrap()), "closed");
        assert_eq!(column_header(&t, 1, None).as_deref(), Some("Open"));
        assert_eq!(row_header(&t, 2, Some(0)).as_deref(), Some("Sun"));
        let _ = Arc::strong_count(&t);
    }
}
