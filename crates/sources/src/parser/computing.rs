//! 소프트웨어융합대학 (computing.sogang.ac.kr, family `computing`): desktop
//! `.board-list table` rows (so mobile pin copies don't distort pagination),
//! `article.board-detail` bodies, and attachment metadata read from a
//! restricted subset of the page's serialized Nuxt data without running
//! JavaScript.
use super::*;

const ORIGIN: &str = "https://computing.sogang.ac.kr";

pub(super) fn board(source: &SourceDefinition) -> Result<&'static str, String> {
    match source.id.as_str() {
        "computing-academic" => Ok("academicNotice"),
        "computing-graduate" => Ok("graduateNotice"),
        "computing-external" => Ok("externalInfo"),
        "computing-updates" => Ok("news"),
        "computing-career" => Ok("career"),
        _ => Err("아직 원문 수집이 지원되지 않는 정보원입니다.".into()),
    }
}
pub(super) fn list_url(board: &str, page: u32) -> Url {
    let mut url = Url::parse(&format!("{ORIGIN}/ko/community/{board}/list")).unwrap();
    url.query_pairs_mut().append_pair("num", &page.to_string());
    url
}
pub(super) fn detail_url(board: &str, entry: &ListingEntry) -> Result<Url, String> {
    let expected = format!("{ORIGIN}/ko/community/{board}/detail/{}", entry.external_id);
    if entry.url != expected {
        return invalid();
    }
    Url::parse(&expected).map_err(|_| PARSER_ERROR.into())
}
/// The site's empty-detail block. The phrase also sits in the site's script
/// bundle on every page, so only the rendered block counts.
pub(super) fn missing(body: &str) -> bool {
    Html::parse_document(body)
        .select(selector("section.board-content .board-detail-empty p"))
        .any(|p| text(p) == "등록된 게시물이 없습니다.")
}
pub(super) fn listing(
    source: &SourceDefinition,
    board: &str,
    page: u32,
    body: &str,
) -> Result<ListingPage, String> {
    let html = Html::parse_document(body);
    let root = html.root_element();
    let content = one(root, ".board-content")?;
    if text(one(content, ".board-content-header h2")?) != source.name {
        return invalid();
    }
    let selected = one(root, ".board-lnb a[aria-current=page]")?;
    if selected.value().attr("href") != Some(&format!("/ko/community/{board}/list")) {
        return invalid();
    }
    let keyword = one(content, "#board-search-keyword")?;
    if keyword.value().attr("value").is_some_and(|v| !v.is_empty()) {
        return invalid();
    }
    if let Some(category) = content
        .select(selector(".board-category button[aria-pressed=true]"))
        .next()
    {
        if text(category) != "전체" {
            return invalid();
        }
    }
    let declared: u32 = text(one(content, ".board-toolbar strong")?)
        .replace(',', "")
        .parse()
        .map_err(|_| PARSER_ERROR)?;
    let table = one(content, ".board-list table")?;
    let rows: Vec<_> = table.select(selector("tbody tr")).collect();
    let pins = rows
        .iter()
        .filter(|r| r.select(selector(".board-list-notice")).next().is_some())
        .count() as u32;
    let regular = declared.checked_sub(pins).ok_or(PARSER_ERROR)?;
    let total_pages = regular.div_ceil(10).max(1);
    if page > total_pages {
        return invalid();
    }
    if declared == 0 {
        if !text(table).contains("등록된 게시물이 없습니다")
            || rows
                .iter()
                .any(|r| r.select(selector(".board-list-title a")).next().is_some())
        {
            return invalid();
        }
        return Ok(ListingPage {
            entries: vec![],
            has_next: false,
            total_pages: 1,
        });
    }
    let current = one(content, ".board-pagination [aria-current=page]")?;
    if text(current).parse::<u32>().ok() != Some(page) {
        return invalid();
    }
    for (label, disabled) in [
        ("첫 페이지", page == 1),
        ("이전 페이지", page == 1),
        ("다음 페이지", page == total_pages),
        ("마지막 페이지", page == total_pages),
    ] {
        let button = one(
            content,
            &format!(".board-pagination button[aria-label='{label}']"),
        )?;
        if button.value().attr("disabled").is_some() != disabled {
            return invalid();
        }
    }
    let mut seen = HashSet::new();
    let mut entries = Vec::new();
    let mut ordinals = Vec::new();
    for row in rows {
        let anchor = one(row, ".board-list-title a")?;
        if text(anchor).is_empty() {
            return invalid();
        }
        date(&text(one(row, ".board-list-date")?))?;
        let url = Url::parse(ORIGIN)
            .unwrap()
            .join(anchor.value().attr("href").ok_or(PARSER_ERROR)?)
            .map_err(|_| PARSER_ERROR)?;
        let prefix = format!("/ko/community/{board}/detail/");
        let external_id = url
            .path()
            .strip_prefix(&prefix)
            .filter(|v| positive(v))
            .ok_or(PARSER_ERROR)?
            .to_string();
        if url.host_str() != Some("computing.sogang.ac.kr")
            || url.scheme() != "https"
            || url.fragment().is_some()
        {
            return invalid();
        }
        let pinned = row.select(selector(".board-list-notice")).next().is_some();
        if !pinned {
            ordinals.push(
                text(one(row, ".board-list-number")?)
                    .parse::<u32>()
                    .map_err(|_| PARSER_ERROR)?,
            );
        }
        if !seen.insert(external_id.clone()) {
            return invalid();
        }
        entries.push(ListingEntry {
            external_id: external_id.clone(),
            url: format!("{ORIGIN}{prefix}{external_id}"),
            pinned,
            modified_at: None,
            title: None,
        });
    }
    let start = regular.saturating_sub((page - 1) * 10);
    let expected: Vec<_> = (start.saturating_sub(9).max(1)..=start).rev().collect();
    if ordinals != expected {
        return invalid();
    }
    Ok(ListingPage {
        entries,
        has_next: page < total_pages,
        total_pages,
    })
}
pub(super) fn article(entry: &ListingEntry, body: &str) -> Result<ArticleInput, String> {
    let html = Html::parse_document(body);
    let root = html.root_element();
    let canonical = one(root, "link[rel=canonical]")?
        .value()
        .attr("href")
        .ok_or(PARSER_ERROR)?;
    let mut canonical = Url::parse(canonical).map_err(|_| PARSER_ERROR)?;
    canonical.set_query(None);
    if canonical.as_str() != entry.url {
        return invalid();
    }
    let article = one(root, "article.board-detail")?;
    let title = text(one(article, ".board-detail-header h3")?);
    if title.is_empty() {
        return invalid();
    }
    let mut metadata = HashMap::new();
    for div in article.select(selector(".board-detail-meta > div")) {
        let label = text(one(div, "dt")?);
        let value = text(one(div, "dd")?);
        metadata.insert(label, value);
    }
    let author = metadata.get("작성자").filter(|v| !v.is_empty()).cloned();
    let published_at = date(metadata.get("작성일").ok_or(PARSER_ERROR)?)?;
    let category = metadata.get("종류").filter(|v| !v.is_empty()).cloned();
    let content = one(
        article,
        ".board-detail-reading-area .sg-content.tiptap-view",
    )?
    .inner_html();
    let mut resources = files(root, entry, body)?;

    let (body_html, body_text, inline) = sanitize(&content, &entry.url)?;
    merge_inline_resources(&mut resources, inline);
    if resources.len() > MAX_RESOURCES
        || (body_text.is_empty() && !resources.iter().any(|r| r.kind == "image"))
    {
        return invalid();
    }
    Ok(ArticleInput {
        external_id: entry.external_id.clone(),
        canonical_url: entry.url.clone(),
        title,
        author,
        category,
        published_at,
        modified_at: None,
        original: body.into(),
        unsupported_body: false,
        body_html,
        body_text,
        resources,
        etag: None,
        last_modified: None,
    })
}

/// Read only the serialized data subset used by Nuxt's devalue output. This is not a
/// JavaScript evaluator: scalar strings/numbers and identifier aliases are accepted,
/// expressions, calls, getters, and executable values are never evaluated.
fn files(
    root: ElementRef<'_>,
    entry: &ListingEntry,
    body: &str,
) -> Result<Vec<ResourceInput>, String> {
    let names: Vec<_> = root
        .select(selector(".board-detail-files .board-detail-file-download"))
        .map(|a| {
            a.value()
                .attr("title")
                .map(str::to_owned)
                .unwrap_or_else(|| text(a))
        })
        .collect();
    if names.is_empty() {
        return Ok(vec![]);
    }
    let (data, aliases) = nuxt_data(body)?;
    let start = data.find("FILE_LIST:").ok_or(PARSER_ERROR)? + "FILE_LIST:".len();
    let array = data[start..].trim_start();
    if !array.starts_with('[') {
        return invalid();
    }
    let end = closing(array, 0, b'[', b']')?;
    // News uses a public route ID distinct from DETAIL.SN for some articles.
    // Keep the public identity, but bind file parents to the verified internal ID.
    let internal_id = if let Some(detail) = data.find("DETAIL:") {
        let object = data[detail + "DETAIL:".len()..].trim_start();
        if !object.starts_with('{') {
            return invalid();
        }
        let end = closing(object, 0, b'{', b'}')?;
        let fields = object_fields(&object[1..end])?;
        let internal = scalar(fields.get("SN").ok_or(PARSER_ERROR)?, &aliases)?;
        if !positive(&internal) {
            return invalid();
        }
        if internal != entry.external_id {
            let route = scalar_field(data, "routePath", &aliases)?;
            let url = Url::parse(&entry.url).map_err(|_| PARSER_ERROR)?;
            if !url.path().starts_with("/ko/community/news/detail/") || route != url.path() {
                return invalid();
            }
        }
        internal
    } else {
        entry.external_id.clone()
    };
    let mut resources = Vec::new();
    for object in split(&array[1..end], b',')? {
        let object = object.trim();
        if object.is_empty() {
            continue;
        }
        if !object.starts_with('{') || !object.ends_with('}') {
            return invalid();
        }
        let fields = object_fields(&object[1..object.len() - 1])?;
        let get = |key: &str| -> Result<String, String> {
            scalar(fields.get(key).ok_or(PARSER_ERROR)?, &aliases)
        };
        let path = get("FILE_PATH")?;
        let saved = get("SAVE_FILE_NAME")?;
        let name = get("FILE_NAME")?;
        let parent = get("PARENT_SEQ")?;
        if parent != internal_id
            || !names.contains(&name)
            || !path.starts_with("community/")
            || !path.ends_with(&format!("/{}/", entry.external_id))
            || path.split('/').any(|v| v == ".." || v == ".")
            || path.contains(['\\', ':', '?', '#'])
            || saved.contains(['/', '\\', ':', '?', '#'])
            || saved.is_empty()
        {
            return invalid();
        }
        let expected_board = Url::parse(&entry.url)
            .map_err(|_| PARSER_ERROR)?
            .path_segments()
            .and_then(|mut p| p.nth(2))
            .ok_or(PARSER_ERROR)?
            .to_string();
        if path != format!("community/{expected_board}/{}/", entry.external_id) {
            return invalid();
        }
        let url = Url::parse(&format!("{ORIGIN}/web/file/"))
            .unwrap()
            .join(&format!("{path}{saved}"))
            .map_err(|_| PARSER_ERROR)?;
        resources.push(ResourceInput {
            url: url.into(),
            filename: name,
            kind: "attachment".into(),
        });
    }
    if resources.len() != names.len() {
        return invalid();
    }
    Ok(resources)
}
fn object_fields(value: &str) -> Result<HashMap<&str, &str>, String> {
    let mut fields = HashMap::new();
    for field in split(value, b',')? {
        let (key, value) = field.split_once(':').ok_or(PARSER_ERROR)?;
        if fields.insert(key.trim(), value.trim()).is_some() {
            return invalid();
        }
    }
    Ok(fields)
}
fn scalar_field(
    data: &str,
    key: &str,
    aliases: &HashMap<String, String>,
) -> Result<String, String> {
    let marker = format!("{key}:");
    let start = data.find(&marker).ok_or(PARSER_ERROR)? + marker.len();
    let rest = data[start..].trim_start();
    let end = if rest.starts_with('"') {
        let mut escaped = false;
        let mut end = None;
        for (index, byte) in rest.bytes().enumerate().skip(1) {
            if escaped {
                escaped = false;
            } else if byte == b'\\' {
                escaped = true;
            } else if byte == b'"' {
                end = Some(index + 1);
                break;
            }
        }
        end.ok_or(PARSER_ERROR)?
    } else {
        rest.bytes()
            .take_while(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'$'))
            .count()
    };
    scalar(&rest[..end], aliases)
}
pub(super) fn nuxt_data(body: &str) -> Result<(&str, HashMap<String, String>), String> {
    let marker = "window.__NUXT__=(function(";
    let start = body.find(marker).ok_or(PARSER_ERROR)? + marker.len();
    let rest = &body[start..];
    let params_end = rest.find(')').ok_or(PARSER_ERROR)?;
    let params = split(&rest[..params_end], b',')?;
    let body_start = rest[params_end + 1..].find('{').ok_or(PARSER_ERROR)? + params_end + 1;
    let body_end = closing(rest, body_start, b'{', b'}')?;
    let invocation = rest[body_end + 1..].trim_start();
    if !invocation.starts_with('(') {
        return invalid();
    }
    let args_end = closing(invocation, 0, b'(', b')')?;
    let args = split(&invocation[1..args_end], b',')?;
    if args.len() != params.len() || args.len() > 2000 {
        return invalid();
    }
    let aliases = params
        .into_iter()
        .zip(args)
        .map(|(key, value)| (key.trim().into(), value.trim().into()))
        .collect();
    Ok((&rest[body_start + 1..body_end], aliases))
}
pub(super) fn scalar(value: &str, aliases: &HashMap<String, String>) -> Result<String, String> {
    let value = aliases.get(value).map(String::as_str).unwrap_or(value);
    if value.starts_with('"') {
        serde_json::from_str::<String>(value).map_err(|_| PARSER_ERROR.into())
    } else if value.bytes().all(|b| b.is_ascii_digit()) && !value.is_empty() {
        Ok(value.into())
    } else {
        invalid()
    }
}
fn closing(value: &str, start: usize, open: u8, close: u8) -> Result<usize, String> {
    let mut depth = 0usize;
    let mut quoted = false;
    let mut escaped = false;
    for (index, &byte) in value.as_bytes().iter().enumerate().skip(start) {
        if quoted {
            if escaped {
                escaped = false;
            } else if byte == b'\\' {
                escaped = true;
            } else if byte == b'"' {
                quoted = false;
            }
            continue;
        }
        if byte == b'"' {
            quoted = true;
        } else if byte == open {
            depth += 1;
        } else if byte == close {
            depth = depth.checked_sub(1).ok_or(PARSER_ERROR)?;
            if depth == 0 {
                return Ok(index);
            }
        }
    }
    invalid()
}
fn split(value: &str, delimiter: u8) -> Result<Vec<&str>, String> {
    let mut out = Vec::new();
    let mut start = 0;
    let mut quoted = false;
    let mut escaped = false;
    let mut stack = Vec::new();
    for (index, &byte) in value.as_bytes().iter().enumerate() {
        if quoted {
            if escaped {
                escaped = false;
            } else if byte == b'\\' {
                escaped = true;
            } else if byte == b'"' {
                quoted = false;
            }
            continue;
        }
        match byte {
            b'"' => quoted = true,
            b'[' | b'{' | b'(' => stack.push(byte),
            b']' | b'}' | b')' => {
                let expected = match byte {
                    b']' => b'[',
                    b'}' => b'{',
                    _ => b'(',
                };
                if stack.pop() != Some(expected) {
                    return invalid();
                }
            }
            _ if byte == delimiter && stack.is_empty() => {
                out.push(&value[start..index]);
                start = index + 1;
            }
            _ => {}
        }
    }
    if quoted || !stack.is_empty() {
        return invalid();
    }
    out.push(&value[start..]);
    Ok(out)
}
