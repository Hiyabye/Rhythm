//! Lays out a notice's document tree with the WebView reader's look
//! (`.reader-body` in `src/app.css`): 14 px text on a 28 px line,
//! paragraphs a line apart, tables with collapsed borders and room to
//! scroll sideways, images at most as wide as the page.

use super::text::{Colors, Display, OnLink, RichText};
use crate::{fonts, theme::Palette};
// Not a glob: `gpui_kit::*` would replace the tests' `#[test]` with GPUI's.
use gpui_kit::{
    component::StyledExt as _, div, prelude::FluentBuilder as _, px, relative, AnyElement, Div,
    InteractiveElement as _, IntoElement as _, ParentElement as _, StatefulInteractiveElement as _,
    Styled as _,
};
use rhythm_core::archive::reader::{Block, Cell, Table};
use std::cell::Cell as Counter;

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
    /// Numbers text runs and images in reading order, for their IDs and
    /// the selection.
    pub order: Counter<u64>,
}

impl Body<'_> {
    pub(crate) fn blocks(&self, blocks: &[Block], depth: usize) -> Div {
        div()
            .v_flex()
            .w_full()
            .gap(px(SIZE))
            .children(blocks.iter().map(|block| self.block(block, depth)))
    }

    fn text(&self, inline: &rhythm_core::archive::reader::Inline) -> RichText {
        let order = self.order.get();
        self.order.set(order + 1);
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
                    .child(self.text(text))
                    .into_any_element()
            }
            Block::Preformatted(inline) => div()
                .id(("reader-pre", self.order.get() as usize))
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
                .v_flex()
                .w_full()
                .gap(px(SIZE * 0.35))
                .children(items.iter().enumerate().map(|(index, item)| {
                    let marker = if *ordered {
                        format!("{}.", index + 1)
                    } else {
                        bullet(depth).to_owned()
                    };
                    div()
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
            Block::Image { url, alt } => {
                let order = self.order.get();
                self.order.set(order + 1);
                (self.image)(order, url, alt)
            }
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
        let cell = |cell: &Cell| {
            let start = starts[cell.column];
            let span: u16 = units[cell.column..cell.column + cell.column_span]
                .iter()
                .sum();
            div()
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
        let id = self.order.get() as usize;
        div()
            .v_flex()
            .w_full()
            .my(px(6.))
            .when_some(table.caption.as_ref(), |this, caption| {
                this.child(div().h_flex().justify_center().child(self.text(caption)))
            })
            .child(
                div()
                    .id(("reader-table", id))
                    .w_full()
                    .overflow_x_scroll()
                    .child(
                        div()
                            .grid()
                            .grid_cols(tracks)
                            .w_full()
                            // `min-width: 75px` per cell in the WebView.
                            .min_w(px(75. * table.columns as f32))
                            .border_t_1()
                            .border_l_1()
                            .border_color(palette.line)
                            .children(table.cells.iter().map(cell)),
                    ),
            )
            .into_any_element()
    }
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
}
