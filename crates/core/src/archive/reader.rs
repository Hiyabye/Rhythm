//! The reader's document tree (#346): a stored notice body, already sanitized
//! by `rhythm_sources::parser::sanitize`, read into the few block and inline
//! kinds a native renderer draws. Nothing here loads or executes anything:
//! images keep only the URL that names their stored resource, links only a
//! checked HTTP(S) address, and any element outside the subset adds just its
//! text.

use crate::app::original_link;
use scraper::{node::Node, ElementRef, Html};
use std::ops::Range;

/// Below this element depth a subtree keeps only its text and images, as the
/// sanitizer does, so recursion stays bounded for any stored markup.
const MAX_DEPTH: usize = 64;
/// Lists, tables, quotes and indents nested deeper than this become plain
/// blocks in their parent, so the rendered tree stays shallow.
const MAX_NESTING: usize = 8;
/// The sanitizer keeps spans up to 100; a wider table is not readable either.
const MAX_SPAN: usize = 100;
const MAX_COLUMNS: usize = 100;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Document {
    pub blocks: Vec<Block>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Block {
    /// Empty text is a blank line, as editors write it (`<p><br></p>`).
    Paragraph(Inline),
    /// `level` is 1 to 6, as in `<h1>`–`<h6>`.
    Heading {
        level: u8,
        text: Inline,
    },
    /// Whitespace and line breaks kept as written.
    Preformatted(Inline),
    List {
        ordered: bool,
        items: Vec<Vec<Block>>,
    },
    Table(Table),
    Quote(Vec<Block>),
    /// A description list's `<dd>`.
    Indent(Vec<Block>),
    /// A stored image: `url` names its resource (`data-resource-url`), whose
    /// verified local bytes are the only thing ever drawn.
    Image {
        url: String,
        alt: String,
    },
    Rule,
}

/// Text with styled ranges. `text` uses `\n` for `<br>`; `runs` are UTF-8
/// byte ranges in order, without overlap, and only where the style is not
/// plain.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Inline {
    pub text: String,
    pub runs: Vec<Run>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Run {
    pub range: Range<usize>,
    pub style: Style,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Style {
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strike: bool,
    pub code: bool,
    /// A checked HTTP(S) address that opens only in the OS browser.
    pub link: Option<String>,
}

/// Cells are placed on a grid as an HTML table places them: `row` and
/// `column` are zero-based, spans at least 1 and inside the grid.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Table {
    pub caption: Option<Inline>,
    pub rows: usize,
    pub columns: usize,
    pub cells: Vec<Cell>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Cell {
    pub row: usize,
    pub column: usize,
    pub row_span: usize,
    pub column_span: usize,
    pub header: bool,
    pub blocks: Vec<Block>,
}

impl Inline {
    fn is_blank(&self) -> bool {
        self.text.chars().all(|c| c.is_ascii_whitespace())
    }
}

impl Document {
    /// Reads a stored body. An empty body gives an empty document; the reader
    /// then shows `body_text`, as for a PDF-viewer notice.
    pub fn parse(body_html: &str) -> Self {
        let fragment = Html::parse_fragment(body_html);
        let mut builder = Builder::new(Kind::Paragraph);
        builder.children(fragment.root_element(), &Style::default(), 0, 0);
        Document {
            blocks: builder.finish(),
        }
    }

    /// All text in reading order, blocks separated by spaces, image alt text
    /// included: what the sanitizer stored as `body_text` before it
    /// collapsed whitespace.
    pub fn plain_text(&self) -> String {
        let mut out = String::new();
        plain(&self.blocks, &mut out);
        out
    }
}

fn plain(blocks: &[Block], out: &mut String) {
    for block in blocks {
        match block {
            Block::Paragraph(text) | Block::Heading { text, .. } | Block::Preformatted(text) => {
                out.push_str(&text.text)
            }
            Block::List { items, .. } => items.iter().for_each(|item| plain(item, out)),
            Block::Table(table) => {
                if let Some(caption) = &table.caption {
                    out.push_str(&caption.text);
                    out.push(' ');
                }
                table.cells.iter().for_each(|cell| plain(&cell.blocks, out));
            }
            Block::Quote(blocks) | Block::Indent(blocks) => plain(blocks, out),
            Block::Image { alt, .. } => out.push_str(alt),
            Block::Rule => {}
        }
        out.push(' ');
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Paragraph,
    Heading(u8),
    Preformatted,
}

/// Collects blocks for one container (the document, a list item, a cell, a
/// quote) and the paragraph being filled.
struct Builder {
    blocks: Vec<Block>,
    line: Inline,
    kind: Kind,
    /// The last character written collapses following ASCII whitespace.
    space: bool,
}

impl Builder {
    fn new(kind: Kind) -> Self {
        Builder {
            blocks: Vec::new(),
            line: Inline::default(),
            kind,
            space: true,
        }
    }

    fn finish(mut self) -> Vec<Block> {
        self.flush();
        self.blocks
    }

    /// Ends the paragraph being filled, dropping it when it is only ASCII
    /// whitespace. A paragraph of `&nbsp;` stays: it is the author's blank line.
    fn flush(&mut self) {
        let mut line = std::mem::take(&mut self.line);
        let had_break = line.text.contains('\n');
        self.space = true;
        if self.kind != Kind::Preformatted {
            let end = line.text.trim_end_matches([' ', '\n']).len();
            line.text.truncate(end);
            line.runs.retain_mut(|run| {
                run.range.end = run.range.end.min(end);
                run.range.start < run.range.end
            });
        }
        if self.kind != Kind::Preformatted && line.is_blank() {
            // `<p><br></p>` is how editors write a blank line; keep it as one.
            if self.kind == Kind::Paragraph && had_break {
                self.blocks.push(Block::Paragraph(Inline::default()));
            }
            return;
        }
        if line.text.is_empty() {
            return;
        }
        self.blocks.push(match self.kind {
            Kind::Paragraph => Block::Paragraph(line),
            Kind::Heading(level) => Block::Heading { level, text: line },
            Kind::Preformatted => Block::Preformatted(line),
        });
    }

    fn push_block(&mut self, block: Block) {
        self.flush();
        self.blocks.push(block);
    }

    fn text(&mut self, value: &str, style: &Style) {
        let start = self.line.text.len();
        if self.kind == Kind::Preformatted {
            self.line.text.push_str(value);
        } else {
            for c in value.chars() {
                if c.is_ascii_whitespace() {
                    if !self.space {
                        self.line.text.push(' ');
                        self.space = true;
                    }
                } else {
                    self.line.text.push(c);
                    self.space = false;
                }
            }
        }
        self.style(start, style);
    }

    fn line_break(&mut self, style: &Style) {
        // A space written just before the break would only trail the line.
        if self.kind != Kind::Preformatted && self.line.text.ends_with(' ') {
            self.line.text.pop();
            let end = self.line.text.len();
            self.line.runs.retain_mut(|run| {
                run.range.end = run.range.end.min(end);
                run.range.start < run.range.end
            });
        }
        let start = self.line.text.len();
        self.line.text.push('\n');
        self.space = true;
        self.style(start, style);
    }

    fn style(&mut self, start: usize, style: &Style) {
        let end = self.line.text.len();
        if start == end || *style == Style::default() {
            return;
        }
        match self.line.runs.last_mut() {
            Some(last) if last.range.end == start && last.style == *style => last.range.end = end,
            _ => self.line.runs.push(Run {
                range: start..end,
                style: style.clone(),
            }),
        }
    }

    /// Reads `element`'s children into this container. `depth` is the element
    /// depth, `nesting` how many containers enclose this one.
    fn children(&mut self, element: ElementRef<'_>, style: &Style, depth: usize, nesting: usize) {
        for child in element.children() {
            match child.value() {
                Node::Text(text) => self.text(text, style),
                Node::Element(_) => {
                    if let Some(child) = ElementRef::wrap(child) {
                        self.element(child, style, depth + 1, nesting);
                    }
                }
                _ => {}
            }
        }
    }

    fn element(&mut self, element: ElementRef<'_>, style: &Style, depth: usize, nesting: usize) {
        let tag = element.value().name();
        if BLOCKED.contains(&tag) {
            return;
        }
        if depth > MAX_DEPTH {
            self.flatten(element, style);
            return;
        }
        let deep = nesting >= MAX_NESTING;
        match tag {
            "img" => self.image(element),
            "br" => self.line_break(style),
            "hr" => self.push_block(Block::Rule),
            "p" | "div" | "dl" | "dt" | "li" | "caption" | "thead" | "tbody" | "tfoot" | "tr"
            | "td" | "th" => {
                self.flush();
                self.children(element, style, depth, nesting);
                self.flush();
            }
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                let level = tag.as_bytes()[1] - b'0';
                self.within(Kind::Heading(level), element, style, depth, nesting);
            }
            "pre" => self.within(Kind::Preformatted, element, style, depth, nesting),
            "ul" | "ol" if !deep => {
                let items = list(element, style, depth, nesting + 1);
                if !items.is_empty() {
                    self.push_block(Block::List {
                        ordered: tag == "ol",
                        items,
                    });
                }
            }
            "table" if !deep => {
                let (table, overflow) = table(element, style, depth, nesting + 1);
                if let Some(table) = table {
                    self.push_block(Block::Table(table));
                }
                if !overflow.is_empty() {
                    self.flush();
                    self.blocks.extend(overflow);
                }
            }
            "blockquote" | "dd" if !deep => {
                let blocks = container(element, style, depth, nesting + 1);
                if !blocks.is_empty() {
                    self.push_block(if tag == "dd" {
                        Block::Indent(blocks)
                    } else {
                        Block::Quote(blocks)
                    });
                }
            }
            // Too deep to nest: their content continues in this container.
            "ul" | "ol" | "table" | "blockquote" | "dd" => {
                self.flush();
                self.children(element, style, depth, nesting);
                self.flush();
            }
            _ => {
                let style = inline_style(element, style);
                self.children(element, &style, depth, nesting);
            }
        }
    }

    /// A heading or preformatted block: its own paragraph kind, then back.
    fn within(
        &mut self,
        kind: Kind,
        element: ElementRef<'_>,
        style: &Style,
        depth: usize,
        nesting: usize,
    ) {
        self.flush();
        let outer = std::mem::replace(&mut self.kind, kind);
        self.children(element, style, depth, nesting);
        self.flush();
        self.kind = outer;
    }

    fn image(&mut self, element: ElementRef<'_>) {
        let url = element.value().attr("data-resource-url").unwrap_or("");
        let alt = element.value().attr("alt").unwrap_or("");
        self.push_block(Block::Image {
            url: url.to_string(),
            alt: alt.to_string(),
        });
    }

    /// A subtree past `MAX_DEPTH`, read iteratively: text and images only,
    /// with a space for each element boundary.
    fn flatten(&mut self, element: ElementRef<'_>, style: &Style) {
        let mut stack = vec![*element];
        while let Some(node) = stack.pop() {
            match node.value() {
                Node::Text(text) => self.text(text, style),
                Node::Element(e) if BLOCKED.contains(&e.name()) => {}
                Node::Element(e) if e.name() == "img" => {
                    if let Some(image) = ElementRef::wrap(node) {
                        self.image(image);
                    }
                }
                Node::Element(_) => {
                    self.text(" ", style);
                    // Reversed, so children come off the stack in document order.
                    stack.extend(node.children().rev());
                }
                _ => {}
            }
        }
        self.text(" ", style);
    }
}

/// Removed with their content, as the sanitizer and the WebView reader do.
const BLOCKED: [&str; 17] = [
    "script", "style", "iframe", "object", "embed", "svg", "math", "form", "input", "button",
    "textarea", "select", "nav", "footer", "header", "template", "noscript",
];

fn inline_style(element: ElementRef<'_>, outer: &Style) -> Style {
    let mut style = outer.clone();
    match element.value().name() {
        "strong" | "b" | "th" => style.bold = true,
        "em" | "i" => style.italic = true,
        "u" => style.underline = true,
        "s" => style.strike = true,
        "code" => style.code = true,
        "a" => {
            // A link with an unsafe or unresolved address stays plain text.
            if let Some(url) = element
                .value()
                .attr("href")
                .and_then(|href| original_link(href).ok())
            {
                style.link = Some(url.to_string());
            }
        }
        _ => {}
    }
    style
}

fn container(element: ElementRef<'_>, style: &Style, depth: usize, nesting: usize) -> Vec<Block> {
    let mut builder = Builder::new(Kind::Paragraph);
    builder.children(element, style, depth, nesting);
    builder.finish()
}

/// Each `<li>` is an item; other content directly in the list joins the item
/// before it (or starts one), as a browser shows it inside the list.
fn list(element: ElementRef<'_>, style: &Style, depth: usize, nesting: usize) -> Vec<Vec<Block>> {
    let mut items: Vec<Vec<Block>> = Vec::new();
    let mut stray = Builder::new(Kind::Paragraph);
    let take_stray = |items: &mut Vec<Vec<Block>>, stray: &mut Builder| {
        let blocks = std::mem::replace(stray, Builder::new(Kind::Paragraph)).finish();
        if blocks.is_empty() {
            return;
        }
        match items.last_mut() {
            Some(last) => last.extend(blocks),
            None => items.push(blocks),
        }
    };
    for child in element.children() {
        let Some(item) = ElementRef::wrap(child).filter(|e| e.value().name() == "li") else {
            match child.value() {
                Node::Text(text) => stray.text(text, style),
                Node::Element(_) => {
                    if let Some(child) = ElementRef::wrap(child) {
                        stray.element(child, style, depth + 1, nesting);
                    }
                }
                _ => {}
            }
            continue;
        };
        take_stray(&mut items, &mut stray);
        items.push(container(item, style, depth + 1, nesting));
    }
    take_stray(&mut items, &mut stray);
    items
}

/// Rows of a table in order (`<thead>`, `<tbody>` and `<tfoot>` contents and
/// direct `<tr>`s), each with its `<td>`/`<th>` cells.
fn rows<'a>(element: ElementRef<'a>) -> Vec<Vec<ElementRef<'a>>> {
    let mut rows = Vec::new();
    for child in element.children().filter_map(ElementRef::wrap) {
        match child.value().name() {
            "tr" => rows.push(cells(child)),
            "thead" | "tbody" | "tfoot" => rows.extend(
                child
                    .children()
                    .filter_map(ElementRef::wrap)
                    .filter(|r| r.value().name() == "tr")
                    .map(cells),
            ),
            _ => {}
        }
    }
    rows
}

fn cells(row: ElementRef<'_>) -> Vec<ElementRef<'_>> {
    row.children()
        .filter_map(ElementRef::wrap)
        .filter(|c| matches!(c.value().name(), "td" | "th"))
        .collect()
}

fn span(cell: ElementRef<'_>, name: &str) -> usize {
    cell.value()
        .attr(name)
        .and_then(|v| v.trim().parse::<usize>().ok())
        .filter(|v| *v > 0)
        .unwrap_or(1)
        .min(MAX_SPAN)
}

/// Places cells as the HTML table algorithm does: left to right, skipping
/// slots that a cell from an earlier row still spans. A row span past the
/// last row stops there. Cells that start beyond `MAX_COLUMNS` stay out of
/// the grid; their content is returned to follow the table.
fn table(
    element: ElementRef<'_>,
    style: &Style,
    depth: usize,
    nesting: usize,
) -> (Option<Table>, Vec<Block>) {
    let rows = rows(element);
    let caption = element
        .children()
        .filter_map(ElementRef::wrap)
        .find(|c| c.value().name() == "caption")
        .and_then(|c| {
            let mut builder = Builder::new(Kind::Paragraph);
            builder.children(c, style, depth + 1, nesting);
            builder.flush();
            match builder.blocks.into_iter().next() {
                Some(Block::Paragraph(text)) => Some(text),
                _ => None,
            }
        });
    let count = rows.len();
    // Slots taken by earlier rows' row spans: `taken[r]` holds columns of row r.
    let mut taken: Vec<Vec<bool>> = vec![Vec::new(); count];
    let mut placed = Vec::new();
    let mut overflow = Vec::new();
    let mut columns = 0;
    for (r, row) in rows.iter().enumerate() {
        let mut column = 0;
        for &cell in row {
            while taken[r].get(column).copied().unwrap_or(false) {
                column += 1;
            }
            let cell_style = inline_style(cell, style);
            let blocks = container(cell, &cell_style, depth + 2, nesting);
            if column >= MAX_COLUMNS {
                overflow.extend(blocks);
                continue;
            }
            let column_span = span(cell, "colspan").min(MAX_COLUMNS - column);
            let row_span = span(cell, "rowspan").min(count - r);
            for slots in taken.iter_mut().skip(r).take(row_span) {
                if slots.len() < column + column_span {
                    slots.resize(column + column_span, false);
                }
                slots[column..column + column_span].fill(true);
            }
            placed.push(Cell {
                row: r,
                column,
                row_span,
                column_span,
                header: cell.value().name() == "th",
                blocks,
            });
            columns = columns.max(column + column_span);
            column += column_span;
        }
    }
    if placed.is_empty() {
        if let Some(caption) = caption {
            overflow.insert(0, Block::Paragraph(caption));
        }
        return (None, overflow);
    }
    let table = Some(Table {
        caption,
        rows: count,
        columns,
        cells: placed,
    });
    (table, overflow)
}

#[cfg(test)]
mod tests;
