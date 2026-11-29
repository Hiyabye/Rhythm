//! Lays out a notice's document tree with the WebView reader's look
//! (`.reader-body` in `src/app.css`): 14 px text on a 28 px line,
//! paragraphs a line apart, tables with collapsed borders and room to
//! scroll sideways, images at most as wide as the page.
//!
//! Screen readers (#352) get every block with its role: text runs as
//! labels, paragraphs with links and headings (`text.rs`), lists and their items, quotes, images,
//! and tables as `Table` → `Row` → cell nodes with their row and column
//! indices, spans and header cells. The rule adds no node.

use super::text::{rect, side_reveal, Colors, Display, OnLink, RichText};
use crate::{fonts, theme::Palette};
// Not a glob: `gpui_kit::*` would replace the tests' `#[test]` with GPUI's.
use gpui_kit::{
    accesskit, component::StyledExt as _, div, prelude::FluentBuilder as _, px, relative,
    A11ySubtreeBuilder, AnyElement, Bounds, Div, InteractiveElement as _, IntoElement as _,
    ParentElement as _, Pixels, Role, ScrollHandle, StatefulInteractiveElement as _, Styled as _,
};
use rhythm_core::archive::reader::{Block, Cell, Table};
use std::{
    cell::{Cell as Counter, RefCell},
    collections::{BTreeMap, HashMap},
    rc::Rc,
};

const SIZE: f32 = 14.;
const LINE: f32 = 28.;

/// What the blocks need from the reader page.
pub(crate) struct Body<'a> {
    pub palette: &'a Palette,
    pub colors: Colors,
    pub on_link: OnLink,
    /// The element for an image block, from its number (for its ID), its
    /// resource URL and alt text.
    pub image: &'a dyn Fn(u64, &str, &str) -> AnyElement,
    /// Numbers text runs, images and container blocks in reading order, for
    /// their IDs and the selection.
    pub order: Counter<u64>,
    /// Each table's sideways scroll, by its number, so the body region's
    /// arrow keys can scroll it; the reader keeps them while the document
    /// stays the same.
    pub tables: &'a RefCell<HashMap<u64, ScrollHandle>>,
}

impl Body<'_> {
    /// The next number in reading order.
    fn next(&self) -> u64 {
        let order = self.order.get();
        self.order.set(order + 1);
        order
    }

    pub(crate) fn blocks(&self, blocks: &[Block], depth: usize) -> Div {
        div()
            .v_flex()
            .w_full()
            .gap(px(SIZE))
            .children(blocks.iter().map(|block| self.block(block, depth)))
    }

    fn text(&self, inline: &rhythm_core::archive::reader::Inline) -> RichText {
        let order = self.next();
        RichText::new(
            ("reader-text", order as usize),
            Display::of(inline),
            order,
            self.colors,
            self.on_link.clone(),
        )
    }

    fn block(&self, block: &Block, depth: usize) -> AnyElement {
        let palette = self.palette;
        match block {
            // An editor's blank line keeps its height.
            Block::Paragraph(inline) if inline.text.is_empty() => {
                div().h(px(LINE)).into_any_element()
            }
            Block::Paragraph(inline) => div().w_full().child(self.text(inline)).into_any_element(),
            Block::Heading { level, text } => {
                let size = if *level <= 2 { SIZE * 1.4 } else { SIZE };
                div()
                    .w_full()
                    .pt(px(SIZE * 0.6))
                    .text_size(px(size))
                    .font_weight(fonts::weight(650))
                    .line_height(relative(1.6))
                    .child(self.text(text).heading(usize::from(*level)))
                    .into_any_element()
            }
            Block::Preformatted(inline) => div()
                .id(("reader-pre", self.next() as usize))
                .w_full()
                .overflow_x_scroll()
                .p(px(15.))
                .bg(palette.soft)
                .text_size(px(12.))
                .line_height(relative(1.6))
                .whitespace_nowrap()
                .child(self.text(inline))
                .into_any_element(),
            Block::List { ordered, items } => div()
                .id(("reader-list", self.next() as usize))
                .role(Role::List)
                .v_flex()
                .w_full()
                .gap(px(SIZE * 0.35))
                .children(items.iter().enumerate().map(|(index, item)| {
                    // The marker is drawn text only; the item's position
                    // says it.
                    let marker = if *ordered {
                        format!("{}.", index + 1)
                    } else {
                        bullet(depth).to_owned()
                    };
                    div()
                        .id(("reader-item", index))
                        .role(Role::ListItem)
                        .aria_position_in_set(index + 1)
                        .aria_size_of_set(items.len())
                        .h_flex()
                        .items_start()
                        .w_full()
                        .child(
                            div()
                                .flex_shrink_0()
                                .w(px(SIZE * 1.7))
                                .pr(px(6.))
                                .h_flex()
                                .justify_end()
                                .child(marker),
                        )
                        .child(div().flex_1().min_w_0().child(self.blocks(item, depth + 1)))
                }))
                .into_any_element(),
            Block::Table(table) => self.table(table, depth),
            Block::Quote(blocks) => div()
                .id(("reader-quote", self.next() as usize))
                .role(Role::Blockquote)
                .w_full()
                .border_l(px(3.))
                .border_color(palette.line)
                .pl(px(20.))
                .text_color(palette.secondary)
                .child(self.blocks(blocks, depth + 1))
                .into_any_element(),
            Block::Indent(blocks) => div()
                .w_full()
                .pl(px(40.))
                .child(self.blocks(blocks, depth + 1))
                .into_any_element(),
            Block::Image { url, alt } => (self.image)(self.next(), url, alt),
            Block::Rule => div()
                .w_full()
                .h(px(1.))
                .my(px(7.))
                .bg(palette.line)
                .into_any_element(),
        }
    }

    /// A grid of `tracks` equal columns, each table column taking a share
    /// that follows its text, since GPUI's grid has only equal columns.
    /// The grid is the `Table` node and its cells are its children; the
    /// rows, which the grid cannot hold as elements, are added to the
    /// accessibility tree around them ([`group_rows`]).
    fn table(&self, table: &Table, depth: usize) -> AnyElement {
        let palette = self.palette;
        let units = column_units(table);
        let starts: Vec<u16> = units
            .iter()
            .scan(0, |sum, units| {
                let start = *sum;
                *sum += units;
                Some(start)
            })
            .collect();
        let tracks: u16 = units.iter().sum();
        let heads_column = header_rows(table);
        let cell = |(index, cell): (usize, &Cell)| {
            let start = starts[cell.column];
            let span: u16 = units[cell.column..cell.column + cell.column_span]
                .iter()
                .sum();
            let spans = (cell.row_span, cell.column_span);
            div()
                .id(("reader-cell", index))
                .role(cell_role(cell, &heads_column))
                .aria_row_index(cell.row)
                .aria_column_index(cell.column)
                .when(spans != (1, 1), |this| {
                    this.a11y_synthetic_children(move |builder| {
                        let node = builder.parent_node();
                        node.set_row_span(spans.0);
                        node.set_column_span(spans.1);
                    })
                })
                .col_start(start as i16 + 1)
                .col_span(span)
                .row_start(cell.row as i16 + 1)
                .row_span(cell.row_span as u16)
                .min_w_0()
                .px(px(12.))
                .py(px(9.))
                .border_r_1()
                .border_b_1()
                .border_color(palette.line)
                .when(cell.header, |cell| cell.bg(palette.soft))
                .child(self.blocks(&cell.blocks, depth + 1))
        };
        let id = self.next();
        let scroll = self.tables.borrow_mut().entry(id).or_default().clone();
        let rows = table_rows(table);
        let laid_out: Rc<RefCell<(Vec<Bounds<Pixels>>, f32)>> = Rc::default();
        let caption = table
            .caption
            .as_ref()
            .map(|caption| {
                caption
                    .text
                    .split_whitespace()
                    .collect::<Vec<_>>()
                    .join(" ")
            })
            .filter(|caption| !caption.is_empty());
        div()
            .v_flex()
            .w_full()
            .my(px(6.))
            .when_some(table.caption.as_ref(), |this, caption| {
                this.child(div().h_flex().justify_center().child(self.text(caption)))
            })
            // A link that keyboard focus reaches in a column scrolled out
            // of sight scrolls the table sideways.
            .child(side_reveal(
                ("reader-table-side", id as usize),
                &scroll,
                div()
                    .id(("reader-table", id as usize))
                    .track_scroll(&scroll)
                    .w_full()
                    .overflow_x_scroll()
                    .child(
                        div()
                            .on_children_prepainted({
                                let laid_out = laid_out.clone();
                                move |bounds, window, _| {
                                    *laid_out.borrow_mut() = (bounds, window.scale_factor())
                                }
                            })
                            .id("reader-table-grid")
                            .role(Role::Table)
                            .aria_row_count(table.rows)
                            .aria_column_count(table.columns)
                            .when_some(caption, |grid, caption| grid.aria_label(caption))
                            .a11y_synthetic_children(move |builder| {
                                let (bounds, scale) = &*laid_out.borrow();
                                group_rows(builder, &rows, bounds, *scale);
                            })
                            .grid()
                            .grid_cols(tracks)
                            .w_full()
                            // `min-width: 75px` per cell in the WebView.
                            .min_w(px(75. * table.columns as f32))
                            .border_t_1()
                            .border_l_1()
                            .border_color(palette.line)
                            .children(table.cells.iter().enumerate().map(cell)),
                    ),
            ))
            .into_any_element()
    }
}

/// A table row as screen readers get it: its index and the cells that
/// start in it, by their place in `Table::cells`.
#[derive(Debug, PartialEq)]
pub(crate) struct TableRow {
    pub index: usize,
    pub cells: Vec<usize>,
}

/// The rows that cells start in, top to bottom; a row that only spanning
/// cells cover has none and is left out.
pub(crate) fn table_rows(table: &Table) -> Vec<TableRow> {
    let mut rows: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for (index, cell) in table.cells.iter().enumerate() {
        rows.entry(cell.row).or_default().push(index);
    }
    rows.into_iter()
        .map(|(index, cells)| TableRow { index, cells })
        .collect()
}

/// Per row, whether every cell starting in it is a header cell: such a
/// row's headers head their columns, while a header beside data cells
/// heads its row.
pub(crate) fn header_rows(table: &Table) -> Vec<bool> {
    let mut all = vec![true; table.rows];
    for cell in &table.cells {
        if !cell.header {
            all[cell.row] = false;
        }
    }
    all
}

pub(crate) fn cell_role(cell: &Cell, header_rows: &[bool]) -> Role {
    match (cell.header, header_rows[cell.row]) {
        (false, _) => Role::Cell,
        (true, true) => Role::ColumnHeader,
        (true, false) => Role::RowHeader,
    }
}

/// Puts the grid's cell nodes into `Row` nodes. GPUI makes each cell's node
/// a child of the grid's, in the order of `Table::cells`; once the grid is
/// prepainted, this adds a synthetic row per [`TableRow`] holding its cells
/// (with the cells' joint bounds, from `cells`, in window pixels at
/// `scale`) and makes the rows the grid's only children, so every cell
/// keeps exactly one parent. A grid whose children are not exactly its
/// cells is left flat.
fn group_rows(
    builder: &mut A11ySubtreeBuilder,
    rows: &[TableRow],
    cells: &[Bounds<Pixels>],
    scale: f32,
) {
    let ids = builder.parent_node().children().to_vec();
    if ids.len() != rows.iter().map(|row| row.cells.len()).sum::<usize>() {
        return;
    }
    let mut children = Vec::with_capacity(rows.len());
    for row in rows {
        let members: Vec<_> = row.cells.iter().map(|&cell| ids[cell]).collect();
        let mut node = accesskit::Node::new(Role::Row);
        node.set_row_index(row.index);
        node.set_children(members.clone());
        let joint = row
            .cells
            .iter()
            .filter_map(|&cell| cells.get(cell))
            .copied()
            .reduce(|a, b| a.union(&b));
        if let Some(bounds) = joint {
            node.set_bounds(rect(bounds, scale));
        }
        let id = builder.synthetic_node_id(("reader-row", row.index));
        if builder.push_child(id, node) {
            children.push(id);
        } else {
            // A row that could not be added leaves its cells in the grid.
            children.extend(members);
        }
    }
    builder.parent_node().set_children(children);
}

fn bullet(depth: usize) -> &'static str {
    ["•", "◦", "▪"][depth.min(2)]
}

/// How many equal grid tracks each column takes: its widest one-column
/// cell's longest line, in half-em units (a Hangul or other wide character
/// counts two), kept between 4 and 60 so a long paragraph cannot squeeze
/// the rest; scaled down when the table needs more than 120 tracks.
pub(crate) fn column_units(table: &Table) -> Vec<u16> {
    const MIN: usize = 4;
    const MAX: usize = 60;
    const TRACKS: usize = 120;
    let mut widths = vec![MIN; table.columns];
    for cell in table.cells.iter().filter(|cell| cell.column_span == 1) {
        widths[cell.column] = widths[cell.column].max(cell_width(cell).min(MAX));
    }
    let total: usize = widths.iter().sum();
    if total <= TRACKS {
        return widths.into_iter().map(|w| w as u16).collect();
    }
    widths
        .into_iter()
        .map(|w| (w * TRACKS / total).max(1) as u16)
        .collect()
}

fn cell_width(cell: &Cell) -> usize {
    let text = rhythm_core::archive::reader::Document {
        blocks: cell.blocks.clone(),
    }
    .plain_text();
    text.lines()
        .map(|line| {
            line.trim()
                .chars()
                .map(|c| if c.is_ascii() { 1 } else { 2 })
                .sum::<usize>()
        })
        .max()
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rhythm_core::archive::reader::Document;

    fn table(html: &str) -> Table {
        match Document::parse(html).blocks.as_slice() {
            [Block::Table(table)] => table.clone(),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn columns_follow_their_text() {
        let units = column_units(&table(
            "<table><tr><th>번호</th><th>제목</th><th>비고</th></tr>\
             <tr><td>1</td><td>2026학년도 2학기 수강신청 안내</td><td></td></tr></table>",
        ));
        // `번호` is 4 half-ems; the title has 11 Hangul (22) and 8 digits or
        // spaces (8); the empty column keeps the minimum.
        assert_eq!(units, [4, 30, 4]);
    }

    #[test]
    fn spanning_cells_and_long_text_do_not_take_over() {
        let long = "가".repeat(200);
        let units = column_units(&table(&format!(
            "<table><tr><td colspan=\"2\">{long}</td></tr><tr><td>{long}</td><td>짧음</td></tr></table>"
        )));
        assert_eq!(units, [60, 4]);
    }

    #[test]
    fn wide_tables_scale_down_to_the_track_budget() {
        let row = format!(
            "<tr>{}</tr>",
            "<td>가나다라마바사아자차카타파하</td>".repeat(6)
        );
        let units = column_units(&table(&format!("<table>{row}</table>")));
        // Six columns of 28 half-ems (168) share 120 tracks.
        assert_eq!(units, [20; 6]);
    }

    #[test]
    fn rows_hold_the_cells_that_start_in_them() {
        // A 6-column notice table: a header row, a first column spanning two
        // rows, and a cell spanning three columns.
        let table = table(
            "<table><tr><th>구분</th><th>일정</th><th>장소</th></tr>\
             <tr><td rowspan=\"2\">1차</td><td>3월 2일</td><td>본관</td></tr>\
             <tr><td colspan=\"2\">추후 공지</td></tr></table>",
        );
        let rows = table_rows(&table);
        let cells = |row: &TableRow| -> Vec<(usize, usize, usize, usize)> {
            row.cells
                .iter()
                .map(|&index| {
                    let cell = &table.cells[index];
                    (cell.row, cell.column, cell.row_span, cell.column_span)
                })
                .collect()
        };
        assert_eq!(rows.len(), 3);
        assert_eq!(cells(&rows[0]), [(0, 0, 1, 1), (0, 1, 1, 1), (0, 2, 1, 1)]);
        assert_eq!(cells(&rows[1]), [(1, 0, 2, 1), (1, 1, 1, 1), (1, 2, 1, 1)]);
        // Under the spanning cell, the last row's cell starts in column 1.
        assert_eq!(cells(&rows[2]), [(2, 1, 1, 2)]);
        // Every cell is in exactly one row.
        let mut all: Vec<usize> = rows.iter().flat_map(|row| row.cells.clone()).collect();
        all.sort_unstable();
        assert_eq!(all, (0..table.cells.len()).collect::<Vec<_>>());
    }

    #[test]
    fn a_row_covered_only_by_spans_adds_no_row() {
        let table = table(
            "<table><tr><td rowspan=\"2\">가</td><td rowspan=\"2\">나</td></tr><tr></tr>\
             <tr><td>다</td><td>라</td></tr></table>",
        );
        let indices: Vec<usize> = table_rows(&table).iter().map(|row| row.index).collect();
        assert_eq!(indices, [0, 2]);
    }

    #[test]
    fn headers_head_their_column_or_their_row() {
        let table = table(
            "<table><tr><th>항목</th><th>내용</th></tr>\
             <tr><th>기간</th><td>3월</td></tr></table>",
        );
        let header_rows = header_rows(&table);
        let roles: Vec<Role> = table
            .cells
            .iter()
            .map(|cell| cell_role(cell, &header_rows))
            .collect();
        assert_eq!(
            roles,
            [
                Role::ColumnHeader,
                Role::ColumnHeader,
                Role::RowHeader,
                Role::Cell
            ]
        );
    }
}
