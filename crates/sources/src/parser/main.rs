//! The main site's boards (www.sogang.ac.kr, family `main`): public paginated
//! JSON list and detail endpoints of its BbsData API, told apart by
//! `bbsConfigFk`. A list row or detail of another board is rejected.
use super::*;

/// A board of www.sogang.ac.kr's BbsData API (family `main`). `config` is its
/// `bbsConfigFk`; the rest is the query the site's own list puts on detail
/// links, so a notice's canonical URL is the one the site shows (#80).
/// `sogang-onestop` has no list page on the site (#315, user decision
/// 2026-11-24), so its link carries only `bbsConfigFk`: `page` is `None`.
pub struct MainBoard {
    pub source_id: &'static str,
    pub config: u64,
    page: Option<MainPage>,
}
/// The list-page query the site adds to a detail link.
struct MainPage {
    namepage: &'static str,
    text: &'static str,
    /// The site adds `data=%5B%5D` on some boards only.
    data: bool,
    title: Option<&'static str>,
    redirect: &'static str,
}
pub const MAIN_BOARDS: [MainBoard; 6] = [
    MainBoard {
        source_id: "sogang-academic",
        config: 2,
        page: Some(MainPage {
            namepage: "AcademicNotice",
            text: "학사 지원",
            data: true,
            title: Some("학부 학사공지"),
            redirect: "/ko/academic-support/notices",
        }),
    },
    MainBoard {
        source_id: "sogang-general",
        config: 1,
        page: Some(MainPage {
            namepage: "StoryNotificationGeneral",
            text: "서강 Story",
            data: false,
            title: Some("일반공지"),
            redirect: "/ko/story/notification-general",
        }),
    },
    MainBoard {
        source_id: "sogang-scholarship",
        config: 141,
        page: Some(MainPage {
            namepage: "ScholarshipNotice",
            text: "학사 지원",
            data: true,
            title: Some("장학공지"),
            redirect: "/ko/scholarship-notice",
        }),
    },
    MainBoard {
        source_id: "sogang-events",
        config: 142,
        page: Some(MainPage {
            namepage: "StoryNotificationEvent",
            text: "서강 Story",
            data: false,
            title: Some("행사특강"),
            redirect: "/ko/story/notification-event",
        }),
    },
    MainBoard {
        source_id: "sogang-student",
        config: 34,
        page: Some(MainPage {
            namepage: "CampusStudentSupportGeneralNotice",
            text: "캠퍼스 생활",
            data: false,
            title: None,
            redirect: "/ko/campus/student-support/notice",
        }),
    },
    MainBoard {
        source_id: "sogang-onestop",
        config: 3,
        page: None,
    },
];
pub fn main_board(source_id: &str) -> Option<&'static MainBoard> {
    MAIN_BOARDS
        .iter()
        .find(|board| board.source_id == source_id)
}
pub(super) fn board(source: &SourceDefinition) -> Result<&'static MainBoard, String> {
    main_board(&source.id).ok_or_else(|| PARSER_ERROR.into())
}
pub fn main_canonical(board: &MainBoard, external: &str) -> Url {
    let mut url = Url::parse(&format!("https://www.sogang.ac.kr/ko/detail/{external}")).unwrap();
    let config = board.config.to_string();
    let mut query = url.query_pairs_mut();
    query.append_pair("bbsConfigFk", &config);
    if let Some(page) = &board.page {
        query.append_pair("namepage", page.namepage);
        query.append_pair("text", page.text);
        if page.data {
            query.append_pair("data", "%5B%5D");
        }
        if let Some(title) = page.title {
            query.append_pair("title", title);
        }
        query.append_pair("redirect", page.redirect);
    }
    drop(query);
    url
}
pub(super) fn list_url(board: &MainBoard, page: u32) -> Url {
    let mut url =
        Url::parse("https://www.sogang.ac.kr/api/api/v1/mainKo/BbsData/boardList").unwrap();
    url.query_pairs_mut().extend_pairs([
        ("pageNum", page.to_string().as_str()),
        ("pageSize", "50"),
        ("bbsConfigFk", board.config.to_string().as_str()),
        ("category", ""),
        ("introPkId", ""),
        ("title", ""),
        ("content", ""),
        ("username", ""),
    ]);
    url
}
pub(super) fn detail_url(board: &MainBoard, entry: &ListingEntry) -> Result<Url, String> {
    let mut url = Url::parse("https://www.sogang.ac.kr/api/api/v1/mainKo/BbsData").unwrap();
    url.query_pairs_mut()
        .append_pair("pkId", &entry.external_id);
    if entry.url != main_canonical(board, &entry.external_id).as_str() {
        return invalid();
    }
    Ok(url)
}
pub(super) fn listing(board: &MainBoard, page: u32, body: &str) -> Result<ListingPage, String> {
    let value: Value = serde_json::from_str(body).map_err(|_| PARSER_ERROR)?;
    if value["statusCode"].as_u64() != Some(200) {
        return invalid();
    }
    let data = &value["data"];
    let pages = data["pages"]
        .as_u64()
        .filter(|v| *v <= u32::MAX as u64)
        .ok_or(PARSER_ERROR)? as u32;
    let total = data["total"].as_u64().ok_or(PARSER_ERROR)?;
    let rows = data["list"].as_array().ok_or(PARSER_ERROR)?;
    if data["pageNum"].as_u64() != Some(page as u64)
        || data["pageSize"].as_u64() != Some(50)
        || rows.len() > 100
        || (total > 0 && u64::from(pages) != total.div_ceil(50))
        || (total > 0 && (pages == 0 || page > pages || rows.is_empty()))
        || (total == 0 && (!rows.is_empty() || pages > 1))
    {
        return invalid();
    }
    let has_next = data["hasNextPage"].as_bool().ok_or(PARSER_ERROR)?;
    if has_next != (page < pages) {
        return invalid();
    }
    let mut seen = HashMap::new();
    let mut entries = Vec::new();
    for row in rows {
        if row["configId"].as_u64() != Some(board.config) {
            return invalid();
        }
        let external_id = id(&row["pkId"])?;
        let title = normalize(required_string(row, "title")?);
        let published = date(required_string(row, "regDate")?)?;
        let pinned = match row["isTop"].as_str() {
            Some("Y") => true,
            Some("N") => false,
            _ => return invalid(),
        };
        let identity = (title, published, pinned);
        if let Some(previous) = seen.insert(external_id.clone(), identity.clone()) {
            if !pinned || previous != identity {
                return invalid();
            }
        } else {
            entries.push(ListingEntry {
                url: main_canonical(board, &external_id).into(),
                external_id,
                pinned,
                modified_at: None,
                title: None,
            });
        }
    }
    // Some list renderers repeat identical pins. Count logical rows, but reject
    // truncated payloads and conflicting duplicates rather than completing history.
    if entries.len() > 50
        || (total > 0 && data["size"].as_u64() != Some(entries.len() as u64))
        || (total == 0
            && data
                .get("size")
                .is_some_and(|size| size.as_u64() != Some(0)))
    {
        return invalid();
    }
    Ok(ListingPage {
        entries,
        has_next,
        total_pages: pages.max(1),
    })
}
pub(super) fn article(
    board: &MainBoard,
    entry: &ListingEntry,
    body: &str,
) -> Result<ArticleInput, String> {
    let value: Value = serde_json::from_str(body).map_err(|_| PARSER_ERROR)?;
    let data = &value["data"];
    // The public API returns secret="Y" even for publicly linked 551637.
    // That field is not an authorization result. No authenticated endpoint
    // is used; denied or missing content fails without any workaround.
    if value["statusCode"].as_u64() != Some(200)
        || id(&data["pkId"])? != entry.external_id
        || data["configPkId"].as_u64() != Some(board.config)
        || data["del"].as_str() == Some("Y")
    {
        return invalid();
    }
    let mut resources = Vec::new();
    for n in 1..=5 {
        if let Some(value) = data[format!("fileValue{n}")]
            .as_str()
            .filter(|v| !v.trim().is_empty())
        {
            let url = safe_url(&entry.url, value).ok_or(PARSER_ERROR)?;
            resources.push(ResourceInput {
                filename: filename(&url),
                url: url.into(),
                kind: "attachment".into(),
            });
        }
    }
    let category = data["category"]
        .as_str()
        .filter(|v| !v.is_empty())
        .map(str::to_owned)
        .or_else(|| {
            data["introTitleList"]
                .as_array()
                .map(|a| {
                    a.iter()
                        .filter_map(Value::as_str)
                        .collect::<Vec<_>>()
                        .join(", ")
                })
                .filter(|v| !v.is_empty())
        });
    let title = normalize(required_string(data, "title")?);
    let author = data["displayName"]
        .as_str()
        .or_else(|| data["userName"].as_str())
        .filter(|v| !v.trim().is_empty())
        .map(normalize);
    let published_at = date(required_string(data, "regDate")?)?;
    let modified_at = data["modDate"].as_str().map(date).transpose()?;
    let content = required_string(data, "content")?;

    let (mut body_html, mut body_text, inline) = sanitize(content, &entry.url)?;
    merge_inline_resources(&mut resources, inline);
    let has_image = resources.iter().any(|r| r.kind == "image");
    let unsupported_body = body_text.is_empty() && !has_image && iframe_only(content);
    if unsupported_body {
        body_html.clear();
        body_text.clear();
        // A school PDF-viewer iframe shows a PDF as the whole body. The PDF is
        // kept as an attachment; once local, its text becomes the body
        // (`with_pdf_text`). Other iframes are never fetched.
        for pdf in viewer_pdfs(content) {
            if !resources.iter().any(|r| r.url == pdf.url) {
                resources.push(pdf);
            }
        }
    }
    if resources.len() > MAX_RESOURCES || (body_text.is_empty() && !has_image && !unsupported_body)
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
        modified_at,
        original: body.into(),
        unsupported_body,
        body_html,
        body_text,
        resources,
        etag: None,
        last_modified: None,
    })
}
