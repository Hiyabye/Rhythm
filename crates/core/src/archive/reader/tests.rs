use super::*;
use crate::archive::{catalog, parser};
use rhythm_sources::model::{ListingEntry, SourceDefinition};
use std::collections::HashSet;

fn blocks(html: &str) -> Vec<Block> {
    Document::parse(html).blocks
}
fn one(html: &str) -> Block {
    let mut found = blocks(html);
    assert_eq!(found.len(), 1, "{found:?}");
    found.remove(0)
}
fn plain(text: &str) -> Inline {
    Inline {
        text: text.into(),
        runs: Vec::new(),
    }
}
fn para(text: &str) -> Block {
    Block::Paragraph(plain(text))
}
fn range(text: &str, part: &str) -> Range<usize> {
    let start = text.find(part).unwrap();
    start..start + part.len()
}
fn bold() -> Style {
    Style {
        bold: true,
        ..Style::default()
    }
}

#[test]
fn whitespace_collapses_and_blocks_split_paragraphs() {
    assert_eq!(
        blocks("<p>  가 \n\t 나 </p>다<div>라<br>  마 <br></div>바 <span> 사</span>"),
        [para("가 나"), para("다"), para("라\n마"), para("바 사")]
    );
}

#[test]
fn editor_blank_lines_stay_and_empty_markup_does_not() {
    assert_eq!(
        blocks("<p><br></p><p>&nbsp;</p><p> </p><div></div><span>  </span>"),
        [para(""), para("\u{a0}")]
    );
}

#[test]
fn inline_styles_and_only_web_links_become_runs() {
    let html = "<p>앞 <strong>굵게 <a href=\"https://example.com/a\">링크</a></strong> \
        <em><u>밑줄</u></em> <s>취소</s><code>코드</code> \
        <a href=\"javascript:alert(1)\">위험</a> <a href=\"https://user:pw@example.com/\">계정</a></p>";
    let Block::Paragraph(line) = one(html) else {
        panic!("one paragraph");
    };
    let text = "앞 굵게 링크 밑줄 취소코드 위험 계정";
    assert_eq!(line.text, text);
    let link = Style {
        link: Some("https://example.com/a".into()),
        ..bold()
    };
    assert_eq!(
        line.runs,
        [
            Run {
                range: range(text, "굵게 "),
                style: bold()
            },
            Run {
                range: range(text, "링크"),
                style: link
            },
            Run {
                range: range(text, "밑줄"),
                style: Style {
                    italic: true,
                    underline: true,
                    ..Style::default()
                }
            },
            Run {
                range: range(text, "취소"),
                style: Style {
                    strike: true,
                    ..Style::default()
                }
            },
            Run {
                range: range(text, "코드"),
                style: Style {
                    code: true,
                    ..Style::default()
                }
            },
        ]
    );
}

#[test]
fn a_break_drops_the_space_before_it_and_shortens_its_run() {
    let Block::Paragraph(line) = one("<p><b>가 </b><br>나</p>") else {
        panic!("one paragraph");
    };
    assert_eq!(line.text, "가\n나");
    assert_eq!(
        line.runs,
        [Run {
            range: range(&line.text, "가"),
            style: bold()
        }]
    );
}

#[test]
fn headings_preformatted_rules_quotes_and_descriptions() {
    assert_eq!(
        blocks(
            "<h2> 제목 </h2><h6>작은</h6><pre>a  b\n  c</pre><hr>\
             <blockquote><p>인용</p><p>둘째</p></blockquote><dl><dt>용어</dt><dd>설명</dd></dl>"
        ),
        [
            Block::Heading {
                level: 2,
                text: plain("제목")
            },
            Block::Heading {
                level: 6,
                text: plain("작은")
            },
            Block::Preformatted(plain("a  b\n  c")),
            Block::Rule,
            Block::Quote(vec![para("인용"), para("둘째")]),
            para("용어"),
            Block::Indent(vec![para("설명")]),
        ]
    );
}

#[test]
fn lists_nest_and_keep_stray_content_in_an_item() {
    assert_eq!(
        blocks("<ol>앞<li>하나</li><li>둘<ul><li>안</li></ul></li>뒤</ol><ul> </ul>"),
        [Block::List {
            ordered: true,
            items: vec![
                vec![para("앞")],
                vec![para("하나")],
                vec![
                    para("둘"),
                    Block::List {
                        ordered: false,
                        items: vec![vec![para("안")]]
                    },
                    para("뒤"),
                ],
            ]
        }]
    );
}

fn cell(row: usize, column: usize, row_span: usize, column_span: usize, text: &str) -> Cell {
    Cell {
        row,
        column,
        row_span,
        column_span,
        header: false,
        blocks: vec![para(text)],
    }
}

#[test]
fn table_cells_are_placed_around_merged_cells() {
    let html = "<table><caption>일정표</caption><thead>\
        <tr><th rowspan=\"2\">구분</th><th colspan=\"2\">일정</th></tr></thead><tbody>\
        <tr><td>시작</td><td>끝</td></tr>\
        <tr><td colspan=\"3\">비고</td></tr>\
        <tr><td rowspan=\"2\">가</td><td>나</td></tr>\
        <tr><td>다</td><td>라</td></tr></tbody></table>";
    let Block::Table(table) = one(html) else {
        panic!("one table");
    };
    let header = |column, column_span, row_span, text: &str| Cell {
        header: true,
        blocks: vec![Block::Paragraph(Inline {
            text: text.into(),
            runs: vec![Run {
                range: 0..text.len(),
                style: bold(),
            }],
        })],
        ..cell(0, column, row_span, column_span, text)
    };
    assert_eq!(
        table,
        Table {
            caption: Some(plain("일정표")),
            rows: 5,
            columns: 3,
            cells: vec![
                header(0, 1, 2, "구분"),
                header(1, 2, 1, "일정"),
                cell(1, 1, 1, 1, "시작"),
                cell(1, 2, 1, 1, "끝"),
                cell(2, 0, 1, 3, "비고"),
                cell(3, 0, 2, 1, "가"),
                cell(3, 1, 1, 1, "나"),
                // `가` still spans column 0 of this row.
                cell(4, 1, 1, 1, "다"),
                cell(4, 2, 1, 1, "라"),
            ],
        }
    );
}

#[test]
fn spans_are_bounded_and_odd_values_count_as_one() {
    let Block::Table(table) = one(
        "<table><tr><td rowspan=\"9\">a</td><td colspan=\"0\">b</td>\
         <td colspan=\"x\">c</td><td colspan=\"500\">d</td></tr></table>",
    ) else {
        panic!("one table");
    };
    assert_eq!(table.rows, 1);
    assert_eq!(
        table.cells,
        [
            cell(0, 0, 1, 1, "a"),
            cell(0, 1, 1, 1, "b"),
            cell(0, 2, 1, 1, "c"),
            cell(0, 3, 1, 97, "d")
        ]
    );
    assert_eq!(table.columns, 100);

    // A cell that starts past the last column follows the table instead.
    let wide = format!(
        "<table><tr><td colspan=\"100\">a</td><td>넘침</td></tr></table>{}",
        "<p>뒤</p>"
    );
    let parsed = blocks(&wide);
    assert!(matches!(&parsed[0], Block::Table(t) if t.cells.len() == 1));
    assert_eq!(parsed[1..], [para("넘침"), para("뒤")]);
    // Rows without cells give no table, but the caption text stays.
    assert_eq!(
        blocks("<table><caption>제목만</caption><tr></tr></table>"),
        [para("제목만")]
    );
}

#[test]
fn unknown_elements_add_their_text_and_blocked_ones_nothing() {
    assert_eq!(
        blocks(
            "<p>보이는<font color=red>글자</font><script>x()</script><style>p{}</style>\
             <iframe src=\"https://example.com\">틀</iframe></p><svg><text>그림</text></svg>\
             <form><input value=\"입력\"><button>버튼</button></form><noscript>대체</noscript>"
        ),
        [para("보이는글자")]
    );
}

#[test]
fn images_keep_only_their_resource_url_and_split_text() {
    assert_eq!(
        blocks(
            "<p>앞<img data-resource-url=\"https://x.sogang.ac.kr/a.png\" alt=\"그림\">뒤</p>\
             <img src=\"https://example.com/b.png\" alt=\"원격\">"
        ),
        [
            para("앞"),
            Block::Image {
                url: "https://x.sogang.ac.kr/a.png".into(),
                alt: "그림".into()
            },
            para("뒤"),
            // A remote `src` is never kept; this shows as a missing image.
            Block::Image {
                url: String::new(),
                alt: "원격".into()
            },
        ]
    );
}

fn nesting(blocks: &[Block]) -> usize {
    blocks
        .iter()
        .map(|block| match block {
            Block::List { items, .. } => 1 + items.iter().map(|i| nesting(i)).max().unwrap_or(0),
            Block::Table(table) => {
                1 + table
                    .cells
                    .iter()
                    .map(|c| nesting(&c.blocks))
                    .max()
                    .unwrap_or(0)
            }
            Block::Quote(blocks) | Block::Indent(blocks) => 1 + nesting(blocks),
            _ => 0,
        })
        .max()
        .unwrap_or(0)
}

#[test]
fn any_depth_stays_bounded_and_keeps_text_and_images() {
    let html = format!(
        "{}<b>깊은 본문</b><img data-resource-url=\"u\" alt=\"그림\"><script>evil()</script>{}",
        "<div><table><tr><td><ul><li>".repeat(2000),
        "</li></ul></td></tr></table></div>".repeat(2000)
    );
    let document = Document::parse(&html);
    let text = document.plain_text();
    assert!(text.contains("깊은 본문"), "{text}");
    assert!(text.contains("그림"));
    assert!(!text.contains("evil"));
    assert!(nesting(&document.blocks) <= MAX_NESTING);
}

const PDF_LEAD: &str = "<p><em>PDF 원문에서 추출한 텍스트입니다.";

/// The sanitizer adds a space only after a block, not before one that opens
/// mid-line, so text is compared without whitespace.
fn bare(text: &str) -> String {
    text.chars().filter(|c| !c.is_whitespace()).collect()
}

/// Checks what every converted body must hold: the sanitizer's text, no
/// unchecked link, only stored image URLs and cells inside a non-overlapping
/// grid.
fn check(html: &str, body_text: &str, images: &HashSet<String>, name: &str) -> Document {
    let document = Document::parse(html);
    let text = bare(&document.plain_text());
    let body_text = bare(body_text);
    if html.starts_with(PDF_LEAD) {
        // A PDF-viewer body adds a lead and file names to the PDF text
        // (`parser::with_pdf_text`): that text must appear in order.
        let mut rest = text.chars();
        assert!(body_text.chars().all(|c| rest.any(|r| r == c)), "{name}");
    } else {
        assert_eq!(text, body_text, "{name}");
    }
    assert!(nesting(&document.blocks) <= MAX_NESTING, "{name}");
    check_blocks(&document.blocks, images, name);
    document
}

fn check_blocks(blocks: &[Block], images: &HashSet<String>, name: &str) {
    for block in blocks {
        match block {
            Block::Paragraph(line)
            | Block::Heading { text: line, .. }
            | Block::Preformatted(line) => {
                let mut end = 0;
                for run in &line.runs {
                    assert!(
                        run.range.start >= end && run.range.start < run.range.end,
                        "{name}"
                    );
                    assert!(line.text.is_char_boundary(run.range.start), "{name}");
                    assert!(line.text.is_char_boundary(run.range.end), "{name}");
                    end = run.range.end;
                    if let Some(link) = &run.style.link {
                        assert!(original_link(link).is_ok(), "{name}: {link}");
                    }
                }
                assert!(end <= line.text.len(), "{name}");
            }
            Block::Image { url, .. } => assert!(images.contains(url), "{name}: {url}"),
            Block::List { items, .. } => items.iter().for_each(|i| check_blocks(i, images, name)),
            Block::Quote(blocks) | Block::Indent(blocks) => check_blocks(blocks, images, name),
            Block::Table(table) => {
                let mut used = vec![vec![false; table.columns]; table.rows];
                for cell in &table.cells {
                    assert!(cell.row_span >= 1 && cell.column_span >= 1, "{name}");
                    assert!(cell.row + cell.row_span <= table.rows, "{name}");
                    assert!(cell.column + cell.column_span <= table.columns, "{name}");
                    for row in &mut used[cell.row..cell.row + cell.row_span] {
                        for slot in &mut row[cell.column..cell.column + cell.column_span] {
                            assert!(!*slot, "{name}: overlapping cells");
                            *slot = true;
                        }
                    }
                    check_blocks(&cell.blocks, images, name);
                }
            }
            Block::Rule => {}
        }
    }
}

const FIXTURES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../sources/src/fixtures");

#[test]
fn every_html_fixture_converts_without_losing_text() {
    let mut count = 0;
    for entry in std::fs::read_dir(FIXTURES).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_none_or(|e| e != "html") {
            continue;
        }
        let page = std::fs::read_to_string(&path).unwrap();
        let (html, text, resources) = parser::sanitize(&page, "https://www.sogang.ac.kr/").unwrap();
        let images = resources.into_iter().map(|r| r.url).collect();
        check(&html, &text, &images, &path.display().to_string());
        count += 1;
    }
    assert!(count > 100, "{count}");
}

fn source(id: &str) -> SourceDefinition {
    catalog::definitions()
        .into_iter()
        .find(|s| s.id == id)
        .unwrap()
}
fn article(id: &str, external_id: &str, url: &str, page: &str) -> Document {
    let entry = ListingEntry {
        external_id: external_id.into(),
        url: url.into(),
        pinned: false,
        modified_at: None,
        title: None,
    };
    let article = parser::article(&source(id), &entry, page).unwrap();
    let images = article.resources.iter().map(|r| r.url.clone()).collect();
    check(&article.body_html, &article.body_text, &images, id)
}

fn tables(blocks: &[Block]) -> Vec<&Table> {
    let mut found = Vec::new();
    for block in blocks {
        match block {
            Block::Table(table) => {
                found.push(table);
                for cell in &table.cells {
                    found.extend(tables(&cell.blocks));
                }
            }
            Block::List { items, .. } => items.iter().for_each(|i| found.extend(tables(i))),
            Block::Quote(blocks) | Block::Indent(blocks) => found.extend(tables(blocks)),
            _ => {}
        }
    }
    found
}

#[test]
fn archived_notices_keep_their_merged_table_cells() {
    let document = article(
        "se-notices",
        "29",
        "https://se.sogang.ac.kr/board/board_view.php?board_id=notice&no=29",
        include_str!("../../../../sources/src/fixtures/semiconductor-notice-detail-29.html"),
    );
    let cells: Vec<_> = tables(&document.blocks)
        .into_iter()
        .flat_map(|t| &t.cells)
        .collect();
    let spans = |start: &str| {
        let cell = cells
            .iter()
            .find(|c| {
                bare(
                    &Document {
                        blocks: c.blocks.clone(),
                    }
                    .plain_text(),
                )
                .starts_with(&bare(start))
            })
            .unwrap_or_else(|| panic!("{start}"));
        (cell.row_span, cell.column_span)
    };
    // As the school's page merges them.
    assert_eq!(spans("대 상"), (1, 2));
    assert_eq!(spans("본 수강신청관련 일정"), (4, 1));
    assert_eq!(spans("메인홈페이지"), (8, 1));
}

/// Opt-in, read-only run over a copied archive: every stored revision must
/// convert with the checks above. Point `RHYTHM_READER_EVAL_DB` at a copy,
/// never the live profile.
#[test]
#[ignore]
fn archived_bodies_convert() {
    use rusqlite::{Connection, OpenFlags};
    let path = std::env::var("RHYTHM_READER_EVAL_DB").expect("RHYTHM_READER_EVAL_DB");
    let db = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
    let mut statement = db
        .prepare("SELECT id,document_id,body_html,body_text FROM document_revisions")
        .unwrap();
    let rows: Vec<(i64, i64, String, String)> = statement
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    let mut images = db
        .prepare("SELECT url FROM resources WHERE revision_id=?1")
        .unwrap();
    let started = std::time::Instant::now();
    let (mut converted, mut tables_found, mut merged) = (0, 0, 0);
    let mut slowest = (std::time::Duration::ZERO, 0);
    for (revision, document, html, text) in &rows {
        // A PDF-viewer notice keeps extracted text without HTML; the reader
        // shows `body_text` for it.
        if html.is_empty() {
            continue;
        }
        let urls: HashSet<String> = images
            .query_map([revision], |r| r.get(0))
            .unwrap()
            .map(Result::unwrap)
            .collect();
        let one = std::time::Instant::now();
        let parsed = check(
            html,
            text,
            &urls,
            &format!("document {document} revision {revision}"),
        );
        slowest = slowest.max((one.elapsed(), *document));
        converted += 1;
        let found = tables(&parsed.blocks);
        tables_found += found.len();
        merged += found
            .iter()
            .flat_map(|t| &t.cells)
            .filter(|c| c.row_span > 1 || c.column_span > 1)
            .count();
    }
    println!(
        "revisions {} converted {converted} tables {tables_found} merged cells {merged} \
         elapsed {:?} slowest {:?} (document {})",
        rows.len(),
        started.elapsed(),
        slowest.0,
        slowest.1
    );
}
