//! Which URLs and addresses automatic collection may reach. Pure checks with no
//! I/O, shared by every fetcher; the transport applies them before each request
//! and redirect hop.
use std::net::IpAddr;
use url::Url;

pub const BLOCKED: &str = "검증된 학교 공개 자료 주소가 아니어서 자동 다운로드하지 않았습니다.";
/// Any public HTTPS host name except the school's, on the default port. Bytes
/// are verified as a raster image after download; DNS answers must be public.
pub fn third_party_image(url: &Url) -> bool {
    let Some(url::Host::Domain(host)) = url.host() else {
        return false;
    };
    let host = host.to_ascii_lowercase();
    let path = url.path().to_ascii_lowercase();
    url.scheme() == "https"
        && url.port_or_known_default() == Some(443)
        && url.username().is_empty()
        && url.password().is_none()
        && url.fragment().is_none()
        && host.contains('.')
        // A trailing dot names the same host; the suffix checks below would miss it.
        && !host.ends_with('.')
        && host != "sogang.ac.kr"
        && !host.ends_with(".sogang.ac.kr")
        && !path.contains(['\\', '\0'])
        && !path.contains("%2f")
        && !path.contains("%5c")
}
fn raster_name(name: &str) -> bool {
    name.len() <= 512
        && [".png", ".jpg", ".jpeg", ".gif", ".webp"]
            .iter()
            .any(|extension| name.to_ascii_lowercase().ends_with(extension))
}
/// Automatic fetching is deliberately narrower than user-triggered external navigation.
pub fn validate_url(url: &Url) -> Result<(), String> {
    let host = url.host_str().unwrap_or("");
    let path = url.path();
    let allowed = match host {
        "www.sogang.ac.kr" => {
            path == "/api/api/v1/mainKo/BbsData"
                || path == "/api/api/v1/mainKo/BbsData/boardList"
                // Attachments of the catalogued BbsData boards only.
                || {
                    let parts = segments(path);
                    // Deeper paths stay allowed, as the earlier board-2 prefix rule did.
                    parts.len() >= 4
                        && parts[..2] == ["file-fe-prd", "board"]
                        && crate::parser::MAIN_BOARDS
                            .iter()
                            .any(|board| parts[2] == board.config.to_string())
                        && !parts[3].is_empty()
                }
                || path.starts_with("/file-fe-prd/editor/")
                || path.starts_with("/file-fe-prd/upload/")
                // Inline notice images (user decision, #78), e.g.
                // /dataview/board/2/<uuid>.jpg and /dataview/board/551608/<uuid>.jpg.
                || {
                    let parts = segments(path);
                    parts.len() == 4
                        && parts[..2] == ["dataview", "board"]
                        && positive_id(parts[2])
                        && raster_name(parts[3])
                }
                || path == "/robots.txt"
        }
        "computing.sogang.ac.kr" => {
            let parts = segments(path);
            let boards = [
                "academicNotice",
                "graduateNotice",
                "externalInfo",
                "news",
                "career",
            ];
            let article = parts.len() >= 4
                && parts[..2] == ["ko", "community"]
                && boards.contains(&parts[2])
                && ((parts.len() == 4 && parts[3] == "list")
                    || (parts.len() == 5 && parts[3] == "detail" && positive_id(parts[4])));
            let attachment = parts.len() == 6
                && parts[..3] == ["web", "file", "community"]
                && boards.contains(&parts[3])
                && positive_id(parts[4])
                && !parts[5].is_empty();
            article || attachment || path.starts_with("/web/file/editor/") || path == "/robots.txt"
        }
        "eng.sogang.ac.kr" => {
            let parts = segments(path);
            let board = (parts.len() == 2 || parts.len() == 3)
                && parts[0] == "board"
                && ["notice", "recruit", "academic", "research"].contains(&parts[1])
                && (parts.len() == 2 || positive_id(parts[2]));
            let download = parts.len() == 2 && parts[0] == "download" && positive_id(parts[1]);
            // Observed official recruit article /board/recruit/676 embeds
            // /files/fBshpBDiVU3e0JhUuiWvR/image-941579-1.png. Do not allow
            // generic asset, application, or arbitrary nested file routes.
            let image = parts.len() == 3
                && parts[0] == "files"
                && !parts[1].is_empty()
                && parts[1].len() <= 128
                && parts[1]
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
                && parts[2].len() <= 512
                && [".png", ".jpg", ".jpeg", ".gif", ".webp"]
                    .iter()
                    .any(|extension| parts[2].to_ascii_lowercase().ends_with(extension));
            board || download || image || path == "/robots.txt"
        }
        "ee.sogang.ac.kr" => {
            let parts = segments(path);
            // robots.txt disallows /se2/ (inline editor images) and /data/; the
            // /aseoul_bbs/ attachment route is not covered by any rule.
            let article = parts.len() == 3
                && ((parts[0] == "kor"
                    && parts[1] == "community"
                    && [
                        "notice01.php",
                        "notice02.php",
                        "notice03.php",
                        "seminar.php",
                        "employment.php",
                    ]
                    .contains(&parts[2]))
                    || parts[..2] == ["kor", "recruit"] && parts[2] == "recruit.php");
            let attachment = parts.len() == 2 && parts[0] == "aseoul_bbs" && parts[1] == "down.php";
            article || attachment || path == "/robots.txt"
        }
        "me.sogang.ac.kr" => {
            let parts = segments(path);
            // robots.txt forbids every query string (`Disallow: /*?`), so board
            // paging is never requested. Discovery uses the query-free sitemap;
            // article pages stay under the verified `ko/board/<board>/<id>` route.
            let article = parts.len() == 4
                && parts[..2] == ["ko", "board"]
                && [
                    "notice",
                    "academic",
                    "research",
                    "award",
                    "scholarship",
                    "events",
                    "alumni_news",
                ]
                .contains(&parts[2])
                && positive_id(parts[3]);
            path == "/sitemap.xml" || article || path == "/robots.txt"
        }
        "se.sogang.ac.kr" => {
            let parts = segments(path);
            // robots.txt allows every path, but only these exact routes are
            // requested: the board list/detail query routes, the filedown
            // attachment route and same-host editor images. Query keys and values
            // are bound so an arbitrary query never reaches another PHP route.
            let list = parts.len() == 2
                && parts[..2] == ["board", "board_list.php"]
                && exact_query(
                    url,
                    &[("board_id", semiconductor_board), ("page", positive_id)],
                );
            let article = parts.len() == 2
                && parts[..2] == ["board", "board_view.php"]
                && exact_query(
                    url,
                    &[("board_id", semiconductor_board), ("no", positive_id)],
                );
            let attachment = parts.len() == 2
                && parts[..2] == ["board", "filedown.php"]
                && exact_query(
                    url,
                    &[("filepath", bounded_value), ("filename", downloadable_name)],
                );
            let image = parts.len() == 3
                && parts[..2] == ["smart_editor", "upload"]
                && editor_image(parts[2]);
            list || article || attachment || image || path == "/robots.txt"
        }
        "sse.sogang.ac.kr" => {
            let parts = segments(path);
            // robots.txt disallows /se2/, /data/ and /bbs/, so attachments and
            // inline images are never requested from this host.
            (parts.len() == 3
                && parts[0] == "kor"
                && parts[1] == "community"
                && ["notice.php", "news.php", "seminar.php"].contains(&parts[2]))
                || path == "/robots.txt"
        }
        "new-cms.sogang.ac.kr" => {
            let parts = segments(path);
            // Only the menus and board ids of the catalogued k2web boards.
            let boards = crate::parser::K2WEB_BOARDS;
            let list = parts.len() == 3
                && parts[2] == "subview.do"
                && boards
                    .iter()
                    .any(|board| parts[0] == board.site && parts[1] == board.menu.to_string());
            let board_file = parts.len() == 5
                && parts[0] == "bbs"
                && boards
                    .iter()
                    .any(|board| parts[1] == board.site && parts[2] == board.bbs.to_string())
                && positive_id(parts[3])
                && ["artclView.do", "download.do"].contains(&parts[4]);
            // Inline editor images; other school hosts' images stay blocked.
            let image = parts.len() == 5
                && parts[..3] == ["CrossEditor", "binary", "images"]
                && (1..=12).contains(&parts[3].len())
                && parts[3].bytes().all(|b| b.is_ascii_digit())
                && raster_name(parts[4]);
            // Images a notice body keeps in its own site's folder (uploads,
            // migrated posts; user decision, #80). Bytes are verified as raster.
            let lower = path.to_ascii_lowercase();
            let site_image = (3..=8).contains(&parts.len())
                && parts[0] == "sites"
                && boards.iter().any(|board| parts[1] == board.site)
                && parts[2..]
                    .iter()
                    .all(|part| !part.is_empty() && part.len() <= 512 && !part.starts_with('.'))
                && !lower.contains("%2f")
                && !lower.contains("%5c")
                && raster_name(parts[parts.len() - 1]);
            list || board_file || image || site_image || path == "/robots.txt"
        }
        // 아트&테크놀로지학과's WordPress REST API (#80 step 4): the News list with
        // every query key bound to the value `parser` sends, one post with its
        // fixed fields, and images under the dated upload folders.
        "creative.sogang.ac.kr" => {
            let parts = segments(path);
            let list = path == "/wp-json/wp/v2/posts"
                && exact_query(
                    url,
                    &[
                        ("categories", |v| {
                            crate::parser::WORDPRESS_BOARDS
                                .iter()
                                .any(|(_, category)| v == category.to_string())
                        }),
                        ("orderby", |v| v == "date"),
                        ("order", |v| v == "desc"),
                        ("per_page", |v| {
                            v == crate::parser::WORDPRESS_PER_PAGE.to_string()
                        }),
                        ("page", positive_id),
                        ("_fields", |v| v == crate::parser::WORDPRESS_LIST_FIELDS),
                        ("_envelope", str::is_empty),
                    ],
                );
            let post = parts.len() == 5
                && parts[..4] == ["wp-json", "wp", "v2", "posts"]
                && positive_id(parts[4])
                && exact_query(
                    url,
                    &[("_fields", |v| v == crate::parser::WORDPRESS_POST_FIELDS)],
                );
            let image = parts.len() == 5
                && parts[..2] == ["wp-content", "uploads"]
                && parts[2].len() == 4
                && parts[2].bytes().all(|b| b.is_ascii_digit())
                && parts[3].len() == 2
                && parts[3].bytes().all(|b| b.is_ascii_digit())
                && !parts[4].starts_with('.')
                && raster_name(parts[4]);
            list || post || image || path == "/robots.txt"
        }
        // 미래교육원 (#80 step 4): robots.txt disallows only /nGmaster/. The
        // board's list and article routes with every query key bound, its
        // attachment route and the editor and file-view images.
        "scec.sogang.ac.kr" => {
            let parts = segments(path);
            let board = crate::parser::VENDOR_BOARDS
                .iter()
                .any(|board| board.site == crate::parser::VendorSite::Scec && board.page == path);
            let list = board && exact_query(url, &[("pageno", positive_id)]);
            let article = board
                && exact_query(
                    url,
                    &[
                        ("smode", |v| v == "view"),
                        ("bbs_idx", positive_id),
                        ("bbsid", scec_bbsid),
                    ],
                );
            let attachment = path == "/nGsmart/modules/dn.php"
                && exact_query(
                    url,
                    &[
                        ("downloadname", downloadable_name),
                        ("filename", downloadable_name),
                        ("bbs_idx", positive_id),
                    ],
                );
            let file_image = path == "/nGsmart/modules/dnview.php"
                && exact_query(
                    url,
                    &[("downloadname", raster_file), ("filename", raster_file)],
                );
            let editor_image =
                parts.len() == 3 && parts[..2] == ["upload", "htmlarea"] && editor_image(parts[2]);
            list || article || attachment || file_image || editor_image || path == "/robots.txt"
        }
        // 한국어교육원 (#80 step 4): no robots.txt (404). Lists go through the
        // site root's `url` parameter, articles through /index.php with every
        // query key bound; attachments, file-view and uploaded images.
        "klec.sogang.ac.kr" => {
            let parts = segments(path);
            let list =
                path == "/" && exact_query(url, &[("url", klec_page), ("pageno", positive_id)]);
            let article = path == "/index.php"
                && exact_query(
                    url,
                    &[
                        ("bbs_idx", positive_id),
                        ("pagekind", |v| v == "c"),
                        ("bbsid", klec_bbsid),
                    ],
                );
            let attachment = path == "/univ/lms_bbs/dn.php"
                && exact_query(
                    url,
                    &[
                        ("downloadname", downloadable_name),
                        ("filename", downloadable_name),
                        ("bbs_idx", positive_id),
                    ],
                );
            let file_image = path == "/univ/lms_bbs/dnview.php"
                && exact_query(
                    url,
                    &[("downloadname", raster_file), ("filename", raster_file)],
                );
            let upload_image = parts.len() == 4
                && parts[..3] == ["univ", "upload", "bbs"]
                && !parts[3].starts_with('.')
                && raster_name(parts[3])
                && url.query().is_none();
            list || article || attachment || file_image || upload_image || path == "/robots.txt"
        }
        // 입학처 공지사항 (#80 step 4): the list and article routes and the
        // download script, whose stored-file path is bound to the board's
        // folder and a plain file name. robots.txt answers with an HTML page.
        "admission.sogang.ac.kr" => {
            let list = path == "/enter/html/counsel/notice.asp"
                && exact_query(url, &[("s_page", positive_id)]);
            let article = path == "/enter/html/counsel/noticeView.asp"
                && exact_query(url, &[("idx", positive_id)]);
            let attachment = path == "/common/download.File.asp"
                && exact_query(
                    url,
                    &[
                        ("strRealFileName", crate::parser::admission_stored_file),
                        // The name the script saves the file as.
                        ("strFileName", downloadable_name),
                    ],
                );
            list || article || attachment || path == "/robots.txt"
        }
        // The CMS file route behind the main board's PDF-viewer iframes
        // (user decision): a notice whose whole body is that viewer is archived
        // from the PDF's text. Article images on this host stay unsupported.
        "scc.sogang.ac.kr" => {
            let pdf = path == "/Download3"
                && exact_query(
                    url,
                    &[
                        ("pathStr", |v| {
                            bounded_value(v)
                                && v.bytes()
                                    .all(|b| b.is_ascii_alphanumeric() || b"+/=".contains(&b))
                        }),
                        ("fileName", |v| {
                            downloadable_name(v) && v.to_ascii_lowercase().ends_with(".pdf")
                        }),
                        ("gubun", |v| v == "cmsfile"),
                    ],
                );
            pdf || path == "/robots.txt"
        }
        _ => false,
    };
    if url.scheme() != "https"
        || url.port_or_known_default() != Some(443)
        || !url.username().is_empty()
        || url.password().is_some()
        || url.fragment().is_some()
        || !allowed
        || path.contains(['\\', '\0'])
        || path.to_ascii_lowercase().contains("%2f")
        || path.to_ascii_lowercase().contains("%5c")
    {
        return Err(BLOCKED.into());
    }
    Ok(())
}
/// The segments of a URL path after its one leading slash. Only that one slash
/// is removed: robots rules match the path literally, so `//file-fe-prd/…` must
/// not pass as `/file-fe-prd/…` (its first segment is empty and matches no route).
pub(crate) fn segments(path: &str) -> Vec<&str> {
    path.strip_prefix('/').unwrap_or(path).split('/').collect()
}
fn positive_id(value: &str) -> bool {
    !value.is_empty()
        && value.bytes().all(|b| b.is_ascii_digit())
        && value.parse::<u64>().is_ok_and(|id| id > 0)
}
fn semiconductor_board(value: &str) -> bool {
    [
        "notice",
        "notice_master",
        "news",
        "recruit",
        "notice_industry",
    ]
    .contains(&value)
}
fn scec_bbsid(value: &str) -> bool {
    crate::parser::VENDOR_BOARDS
        .iter()
        .any(|board| board.site == crate::parser::VendorSite::Scec && board.bbsid == value)
}
fn klec_bbsid(value: &str) -> bool {
    crate::parser::VENDOR_BOARDS
        .iter()
        .any(|board| board.site == crate::parser::VendorSite::Klec && board.bbsid == value)
}
fn klec_page(value: &str) -> bool {
    crate::parser::VENDOR_BOARDS
        .iter()
        .any(|board| board.site == crate::parser::VendorSite::Klec && board.page == value)
}
fn raster_file(value: &str) -> bool {
    downloadable_name(value) && raster_name(value)
}
fn bounded_value(value: &str) -> bool {
    !value.is_empty() && value.len() <= 2048 && !value.chars().any(char::is_control)
}
fn downloadable_name(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 512
        && !value.contains(['/', '\\'])
        && !value.chars().any(char::is_control)
        && {
            let lower = value.to_ascii_lowercase();
            [
                ".pdf", ".hwp", ".hwpx", ".doc", ".docx", ".xls", ".xlsx", ".ppt", ".pptx", ".zip",
                ".txt", ".png", ".jpg", ".jpeg", ".gif", ".webp",
            ]
            .iter()
            .any(|extension| lower.ends_with(extension))
        }
}
fn editor_image(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 512
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
        && raster_name(name)
}
type QueryRule = (&'static str, fn(&str) -> bool);
/// Requires exactly the listed query keys once each, with a validating predicate
/// per key. The order is not significant.
fn exact_query(url: &Url, allowed: &[QueryRule]) -> bool {
    let pairs: Vec<(String, String)> = url
        .query_pairs()
        .map(|(key, value)| (key.into_owned(), value.into_owned()))
        .collect();
    if pairs.len() != allowed.len() {
        return false;
    }
    for (name, check) in allowed {
        let mut matches = pairs.iter().filter(|(key, _)| key.as_str() == *name);
        let Some((_, value)) = matches.next() else {
            return false;
        };
        if matches.next().is_some() || !check(value) {
            return false;
        }
    }
    true
}
pub fn public_ip(address: IpAddr) -> bool {
    match address {
        IpAddr::V4(ip) => {
            let [a, b, c, _] = ip.octets();
            !(a == 0
                || a == 10
                || a == 127
                || a >= 224
                || (a == 100 && (64..=127).contains(&b))
                || (a == 169 && b == 254)
                || (a == 172 && (16..=31).contains(&b))
                || (a == 192 && b == 168)
                || (a == 192 && b == 0 && c == 0)
                || (a == 192 && b == 0 && c == 2)
                || (a == 198 && (b == 18 || b == 19))
                || (a == 198 && b == 51 && c == 100)
                || (a == 203 && b == 0 && c == 113))
        }
        IpAddr::V6(ip) => {
            if let Some(ipv4) = ip.to_ipv4_mapped() {
                return public_ip(IpAddr::V4(ipv4));
            }
            let segments = ip.segments();
            // Permit only ordinary global unicast; exclude documentation, local,
            // multicast and transition mechanisms which could tunnel private IPv4.
            (segments[0] & 0xe000) == 0x2000
                && segments[0] != 0x2002
                && !(segments[0] == 0x2001 && (segments[1] < 0x0200 || segments[1] == 0x0db8))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::transport::{validate, Access};
    use std::collections::HashSet;
    #[test]
    fn main_site_attachments_are_limited_to_catalogued_boards() {
        for board in [1, 2, 3, 34, 141, 142] {
            let url =
                format!("https://www.sogang.ac.kr/file-fe-prd/board/{board}/551882_1.pdf?sg=a.pdf");
            assert!(validate_url(&Url::parse(&url).unwrap()).is_ok(), "{url}");
        }
        for path in [
            "/file-fe-prd/board/104/551415_1.pdf",
            "/file-fe-prd/board/4/1_1.pdf",
            "/file-fe-prd/board/141/",
            "/file-fe-prd/board/x/1.pdf",
        ] {
            let url = format!("https://www.sogang.ac.kr{path}");
            assert!(validate_url(&Url::parse(&url).unwrap()).is_err(), "{url}");
        }
    }
    /// The canonical URL of every route on every host, including every
    /// supported board's list page.
    fn canonical_urls() -> Vec<Url> {
        use crate::parser::{VendorSite, K2WEB_BOARDS, VENDOR_BOARDS};
        let mut urls: Vec<Url> = crate::catalog::definitions()
            .iter()
            .filter(|source| source.supported)
            .filter_map(|source| crate::parser::list_url(source, 1).ok())
            .collect();
        let k2web = &K2WEB_BOARDS[0];
        let scec = VENDOR_BOARDS
            .iter()
            .find(|board| board.site == VendorSite::Scec)
            .unwrap();
        let klec = VENDOR_BOARDS
            .iter()
            .find(|board| board.site == VendorSite::Klec)
            .unwrap();
        let with =
            |base: &str, pairs: &[(&str, &str)]| Url::parse_with_params(base, pairs).unwrap();
        for value in [
            "https://www.sogang.ac.kr/api/api/v1/mainKo/BbsData?pkId=1".to_string(),
            "https://www.sogang.ac.kr/file-fe-prd/board/1/551882_1.pdf".into(),
            "https://www.sogang.ac.kr/file-fe-prd/editor/a.png".into(),
            "https://www.sogang.ac.kr/file-fe-prd/upload/a.png".into(),
            "https://www.sogang.ac.kr/dataview/board/2/a.jpg".into(),
            "https://www.sogang.ac.kr/robots.txt".into(),
            "https://computing.sogang.ac.kr/ko/community/news/detail/5".into(),
            "https://computing.sogang.ac.kr/web/file/community/news/5/a.pdf".into(),
            "https://computing.sogang.ac.kr/web/file/editor/a.png".into(),
            "https://eng.sogang.ac.kr/board/recruit/676".into(),
            "https://eng.sogang.ac.kr/download/708".into(),
            "https://eng.sogang.ac.kr/files/fBshpBDiVU3e0JhUuiWvR/image-941579-1.png".into(),
            "https://ee.sogang.ac.kr/kor/recruit/recruit.php".into(),
            "https://ee.sogang.ac.kr/aseoul_bbs/down.php".into(),
            "https://me.sogang.ac.kr/sitemap.xml".into(),
            "https://me.sogang.ac.kr/ko/board/notice/5".into(),
            "https://se.sogang.ac.kr/smart_editor/upload/a.png".into(),
            "https://sse.sogang.ac.kr/kor/community/news.php".into(),
            format!(
                "https://new-cms.sogang.ac.kr/bbs/{}/{}/5/artclView.do",
                k2web.site, k2web.bbs
            ),
            format!(
                "https://new-cms.sogang.ac.kr/bbs/{}/{}/5/download.do",
                k2web.site, k2web.bbs
            ),
            "https://new-cms.sogang.ac.kr/CrossEditor/binary/images/000047/a.jpg".into(),
            format!("https://new-cms.sogang.ac.kr/sites/{}/a/b.png", k2web.site),
            "https://creative.sogang.ac.kr/wp-content/uploads/2024/01/a.png".into(),
            "https://scec.sogang.ac.kr/upload/htmlarea/a.png".into(),
            "https://klec.sogang.ac.kr/univ/upload/bbs/a.png".into(),
            "https://scc.sogang.ac.kr/Download3?pathStr=MTAxIyMxMDg%3D&fileName=a.pdf&gubun=cmsfile"
                .into(),
        ] {
            urls.push(Url::parse(&value).unwrap());
        }
        urls.extend([
            with(
                "https://se.sogang.ac.kr/board/board_view.php",
                &[("board_id", "notice"), ("no", "1")],
            ),
            with(
                "https://se.sogang.ac.kr/board/filedown.php",
                &[("filepath", "x"), ("filename", "a.pdf")],
            ),
            with(
                "https://creative.sogang.ac.kr/wp-json/wp/v2/posts/5",
                &[("_fields", crate::parser::WORDPRESS_POST_FIELDS)],
            ),
            with(
                &format!("https://scec.sogang.ac.kr{}", scec.page),
                &[("smode", "view"), ("bbs_idx", "5"), ("bbsid", scec.bbsid)],
            ),
            with(
                "https://scec.sogang.ac.kr/nGsmart/modules/dn.php",
                &[
                    ("downloadname", "a.pdf"),
                    ("filename", "b.pdf"),
                    ("bbs_idx", "5"),
                ],
            ),
            with(
                "https://scec.sogang.ac.kr/nGsmart/modules/dnview.php",
                &[("downloadname", "a.png"), ("filename", "b.png")],
            ),
            with(
                "https://klec.sogang.ac.kr/index.php",
                &[("bbs_idx", "5"), ("pagekind", "c"), ("bbsid", klec.bbsid)],
            ),
            with(
                "https://klec.sogang.ac.kr/univ/lms_bbs/dn.php",
                &[
                    ("downloadname", "a.pdf"),
                    ("filename", "b.pdf"),
                    ("bbs_idx", "5"),
                ],
            ),
            with(
                "https://klec.sogang.ac.kr/univ/lms_bbs/dnview.php",
                &[("downloadname", "a.png"), ("filename", "b.png")],
            ),
            with(
                "https://admission.sogang.ac.kr/enter/html/counsel/noticeView.asp",
                &[("idx", "5")],
            ),
            with(
                "https://admission.sogang.ac.kr/common/download.File.asp",
                &[
                    ("strRealFileName", "/upload/BBS0004/abc123.pdf"),
                    ("strFileName", "a.pdf"),
                ],
            ),
        ]);
        urls
    }
    #[test]
    fn routes_reject_extra_leading_slashes() {
        let urls = canonical_urls();
        let hosts: HashSet<_> = urls.iter().map(|url| url.host_str().unwrap()).collect();
        // Every host `validate_url` knows has a canonical URL here.
        assert_eq!(hosts.len(), 13, "{hosts:?}");
        for url in urls {
            assert!(validate_url(&url).is_ok(), "{url}");
            // Robots rules match the path literally: `//file-fe-prd/…` escapes
            // a `Disallow: /file-fe-prd/` rule, so the route must refuse it.
            for slashes in ["/", "//"] {
                let mut doubled = url.clone();
                doubled.set_path(&format!("{slashes}{}", url.path()));
                assert!(validate_url(&doubled).is_err(), "{doubled}");
            }
        }
    }
    #[test]
    fn address_policy_rejects_private_redirect_targets_and_unverified_domains() {
        for value in [
            "http://www.sogang.ac.kr/api/api/v1/mainKo/BbsData",
            "https://127.0.0.1/a",
            "https://www.sogang.ac.kr.evil.test/api/api/v1/mainKo/BbsData",
            "https://computing.sogang.ac.kr:8443/ko/community/news/list",
            "https://user@computing.sogang.ac.kr/ko/community/news/list",
            "https://computing.sogang.ac.kr/web/file/editor/a#x",
            "https://computing.sogang.ac.kr/admin",
        ] {
            assert!(
                validate_url(&Url::parse(value).unwrap()).is_err(),
                "{value}"
            );
        }
        for value in [
            "127.0.0.1",
            "10.1.2.3",
            "169.254.1.1",
            "172.16.0.1",
            "192.168.1.1",
            "100.64.0.1",
            "::1",
            "::ffff:127.0.0.1",
            "fe80::1",
            "fc00::1",
            "2001:db8::1",
            "2002:7f00:1::",
        ] {
            assert!(!public_ip(value.parse().unwrap()), "{value}");
        }
        assert!(public_ip("163.239.1.1".parse().unwrap()));
        assert!(validate_url(
            &Url::parse("https://www.sogang.ac.kr/api/api/v1/mainKo/BbsData?pkId=1").unwrap()
        )
        .is_ok());
    }
    #[test]
    fn pdf_viewer_files_are_the_only_approved_scc_route() {
        let file = "https://scc.sogang.ac.kr/Download3?pathStr=MTAxIyMxMDg%3D&fileName=%EC%95%88%EB%82%B4.pdf&gubun=cmsfile";
        for value in [file, "https://scc.sogang.ac.kr/robots.txt"] {
            assert!(validate_url(&Url::parse(value).unwrap()).is_ok(), "{value}");
        }
        for value in [
            "https://scc.sogang.ac.kr/Download3?pathStr=MTAx&fileName=a.hwp&gubun=cmsfile",
            "https://scc.sogang.ac.kr/Download3?pathStr=MTAx&fileName=a.pdf&gubun=other",
            "https://scc.sogang.ac.kr/Download3?pathStr=MTAx&fileName=a.pdf",
            "https://scc.sogang.ac.kr/Download3?pathStr=MTAx&fileName=a.pdf&gubun=cmsfile&x=1",
            "https://scc.sogang.ac.kr/Download3?pathStr=..%2F..&fileName=a.pdf&gubun=cmsfile",
            "https://scc.sogang.ac.kr/Download3?pathStr=MTAx&fileName=..%2Fa.pdf&gubun=cmsfile",
            "https://scc.sogang.ac.kr/Download2?pathStr=MTAx&fileName=a.pdf&gubun=cmsfile",
            "https://scc.sogang.ac.kr/pdfviewer/web/viewer.html?file=x",
            "https://scc.sogang.ac.kr/dataview/temp/a.jpg",
            "http://scc.sogang.ac.kr/Download3?pathStr=MTAx&fileName=a.pdf&gubun=cmsfile",
        ] {
            assert!(
                validate_url(&Url::parse(value).unwrap()).is_err(),
                "{value}"
            );
        }
    }
    #[test]
    fn engineering_policy_is_limited_to_verified_public_routes() {
        for path in [
            "/board/notice",
            "/board/recruit/676",
            "/board/academic/4",
            "/board/research/728",
            "/download/708",
            "/files/fBshpBDiVU3e0JhUuiWvR/image-941579-1.png",
            "/robots.txt",
        ] {
            assert!(
                validate_url(&Url::parse(&format!("https://eng.sogang.ac.kr{path}")).unwrap())
                    .is_ok(),
                "{path}"
            );
        }
        for path in [
            "/adm",
            "/login",
            "/search",
            "/board/unknown",
            "/board/notice/0",
            "/board/notice/1/private",
            "/download/0",
            "/download/708/nested",
            "/files/token/page.html",
            "/files/token/nested/image.png",
            "/files/token/a%2fimage.png",
            "/assets/js/site.js",
        ] {
            assert!(
                validate_url(&Url::parse(&format!("https://eng.sogang.ac.kr{path}")).unwrap())
                    .is_err(),
                "{path}"
            );
        }
    }

    #[test]
    fn community_policy_is_limited_to_current_routes_and_robots_allowed_resources() {
        for value in [
            "https://ee.sogang.ac.kr/kor/community/notice01.php?pNo=2&code=news",
            "https://ee.sogang.ac.kr/kor/community/notice02.php?m=v&idx=2867&pNo=2&code=general",
            "https://ee.sogang.ac.kr/kor/recruit/recruit.php?pNo=1&code=recruit",
            "https://ee.sogang.ac.kr/aseoul_bbs/down.php?d=1&idx=2867",
            "https://ee.sogang.ac.kr/robots.txt",
            "https://sse.sogang.ac.kr/kor/community/notice.php?pNo=2",
            "https://sse.sogang.ac.kr/kor/community/news.php?m=v&idx=233&pNo=1",
            "https://sse.sogang.ac.kr/kor/community/seminar.php",
            "https://sse.sogang.ac.kr/robots.txt",
        ] {
            assert!(validate_url(&Url::parse(value).unwrap()).is_ok(), "{value}");
        }
        for value in [
            // robots.txt disallows these paths on both hosts.
            "https://ee.sogang.ac.kr/se2/photo_uploader/upload/1793606246.png",
            "https://sse.sogang.ac.kr/se2/photo_uploader/upload/1777513674.png",
            "https://sse.sogang.ac.kr/data/bbsData/0635011001792981167.png",
            "https://sse.sogang.ac.kr/bbs/down.php?d=1&idx=198",
            "https://ee.sogang.ac.kr/bbs/down.php?d=1&idx=198",
            "https://ee.sogang.ac.kr/aseoul/down.php?d=1&idx=1",
            "https://ee.sogang.ac.kr/aseoul_bbs/upload.php",
            "https://ee.sogang.ac.kr/aseoul_bbs/down.php/nested",
            "https://ee.sogang.ac.kr/kor/community/notice04.php",
            "https://ee.sogang.ac.kr/kor/community/notice01.php/extra",
            "https://sse.sogang.ac.kr/kor/community/notice02.php",
            "https://sse.sogang.ac.kr/kor/recruit/recruit.php",
            "http://ee.sogang.ac.kr/kor/community/notice01.php",
        ] {
            assert!(
                validate_url(&Url::parse(value).unwrap()).is_err(),
                "{value}"
            );
            assert!(
                validate(&Url::parse(value).unwrap(), Access::EmbeddedImage).is_err(),
                "{value}"
            );
        }
    }
    #[test]
    fn k2web_policy_is_limited_to_catalogued_boards_and_their_images() {
        for path in [
            "/sgdormitory/6975/subview.do",
            "/sgdormitory/3947/subview.do",
            "/sgdormitory/3951/subview.do",
            "/bbs/sgdormitory/2231/313348/artclView.do",
            "/bbs/sgdormitory/1644/90922/download.do",
            "/bbs/sgdormitory/1648/374772/artclView.do",
            "/CrossEditor/binary/images/000035/20261102092906954_POL76LWU.png",
            "/sites/sgdormitory/atchmnfl/bbs/2231/temp_1795392463736100.png",
            "/sites/sgdormitory/images/migrated/bbs/884755_1.JPG",
            "/sites/sgdormitory/%EB%B0%94%EB%A1%9C.png",
            "/gsot/3208/subview.do",
            "/bbs/gsot/908/420698/artclView.do",
            "/sites/gsot/atchmnfl/bbs/908/image.png",
            "/robots.txt",
        ] {
            assert!(
                validate_url(&Url::parse(&format!("https://new-cms.sogang.ac.kr{path}")).unwrap())
                    .is_ok(),
                "{path}"
            );
        }
        for path in [
            "/sgdormitory/6976/subview.do",
            "/sgdormitory/6975/list.do",
            "/sgdormitory/6975/subview.do/extra",
            "/bbs/sgdormitory/2232/313348/artclView.do",
            "/bbs/sgdormitory/2231/0/artclView.do",
            "/bbs/sgdormitory/2231/313348/artclList.do",
            "/bbs/sgdormitory/2231/313348/artclView.do/nested",
            "/CrossEditor/binary/images/000035/page.html",
            "/CrossEditor/binary/images/000035/nested/image.png",
            "/CrossEditor/binary/other/000035/image.png",
            "/Web-home/_UI/css/common/jquery-ui.css",
            // A k2web site that is not in the catalog, and a left-out board
            // (시설 관련) of a catalogued site.
            "/sgarmy/6887/subview.do",
            "/bbs/sgarmy/2001/420698/artclView.do",
            "/sites/sgarmy/atchmnfl/bbs/2001/image.png",
            "/sgdormitory/3945/subview.do",
            "/bbs/sgdormitory/1646/313348/artclView.do",
            // A catalogued site with a menu or board id the catalog does not list,
            // and one site's menu under another site.
            "/history/3208/subview.do",
            "/gsot/3209/subview.do",
            "/bbs/gsot/909/420698/artclView.do",
            // Site folders hold only images the policy approves.
            "/sites/sgdormitory/atchmnfl/bbs/2231/file.pdf",
            "/sites/sgdormitory/a/b/c/d/e/f/image.png",
            "/sites/sgdormitory/.hidden/image.png",
            "/sites/sgdormitory/a%2Fb.png",
            "/sites/sgdormitory/a%5cb.png",
        ] {
            assert!(
                validate_url(&Url::parse(&format!("https://new-cms.sogang.ac.kr{path}")).unwrap())
                    .is_err(),
                "{path}"
            );
            assert!(
                validate(
                    &Url::parse(&format!("https://new-cms.sogang.ac.kr{path}")).unwrap(),
                    Access::EmbeddedImage
                )
                .is_err(),
                "{path}"
            );
        }
    }

    #[test]
    fn mechanical_policy_is_limited_to_the_sitemap_and_article_routes() {
        for path in [
            "/sitemap.xml",
            "/robots.txt",
            "/ko/board/notice/2419",
            "/ko/board/academic/2395",
            "/ko/board/research/2425",
            "/ko/board/award/2427",
            "/ko/board/scholarship/2407",
            "/ko/board/events/1762",
            "/ko/board/alumni_news/1835",
        ] {
            assert!(
                validate_url(&Url::parse(&format!("https://me.sogang.ac.kr{path}")).unwrap())
                    .is_ok(),
                "{path}"
            );
        }
        for path in [
            // robots.txt forbids the only paging route (`?page=`).
            "/ko/board/notice",
            "/ko/board/notice?page=2",
            "/ko/board/notice/",
            "/ko/board/notice/0",
            "/ko/board/notice/2419/extra",
            "/ko/board/unknown/1",
            "/en/board/notice/1",
            "/bbs/board.php?bo_table=notice",
            "/api/board/notice",
            "/sitemap.xml/extra",
            "/sitemap-index.xml",
        ] {
            let url = Url::parse(&format!("https://me.sogang.ac.kr{path}")).unwrap();
            assert!(validate_url(&url).is_err(), "{path}");
            assert!(validate(&url, Access::EmbeddedImage).is_err(), "{path}");
        }
    }

    #[test]
    fn semiconductor_policy_is_limited_to_exact_board_routes_and_resources() {
        for path in [
            "/robots.txt",
            "/board/board_list.php?board_id=notice&page=1",
            "/board/board_list.php?board_id=notice_master&page=3",
            "/board/board_list.php?board_id=news&page=2",
            "/board/board_list.php?board_id=recruit&page=1",
            "/board/board_list.php?board_id=notice_industry&page=1",
            "/board/board_view.php?board_id=notice&no=39",
            "/board/board_view.php?board_id=notice_master&no=7",
            "/board/board_view.php?board_id=news&no=10",
            "/board/board_view.php?board_id=recruit&no=11",
            "/board/board_view.php?board_id=notice_industry&no=7",
            "/board/filedown.php?filepath=wXJClutf9n%2FgtLi2zZE7x&filename=a.pdf",
            "/board/filedown.php?filepath=abc&filename=출입권한신청서.xlsx",
            // A literal `+` in a name (notice 29).
            "/board/filedown.php?filepath=wXJClutf9n%2FgtLi2zZE7x&filename=첨부1.+2026학년도+2학기+수강신청+안내.hwp",
            "/smart_editor/upload/1781851902-601781851902268.png",
        ] {
            assert!(
                validate_url(&Url::parse(&format!("https://se.sogang.ac.kr{path}")).unwrap())
                    .is_ok(),
                "{path}"
            );
        }
        for path in [
            // Only the five catalogued boards and the exact list/detail queries.
            "/board/board_list.php?board_id=unknown&page=1",
            "/board/board_list.php?board_id=notice",
            "/board/board_list.php?board_id=notice&page=0",
            "/board/board_list.php?board_id=notice&page=x",
            "/board/board_list.php?board_id=notice&page=1&extra=1",
            "/board/board_view.php?board_id=notice",
            "/board/board_view.php?board_id=notice&no=0",
            "/board/board_view.php?board_id=notice&no=39&page=1",
            "/board/board_view.php?board_id=unknown&no=39",
            "/board/board_view.php?board_id=notice&no=39&no=40",
            "/board/board_view.php?board_id=notice&no=39&extra=1",
            // Attachment names must be bounded and use a supported extension.
            "/board/filedown.php?filepath=abc",
            "/board/filedown.php?filepath=&filename=a.pdf",
            "/board/filedown.php?filepath=abc&filename=a.exe",
            "/board/filedown.php?filepath=abc&filename=dir/a.pdf",
            "/board/filedown.php?filepath=abc&filename=a.pdf&extra=1",
            // Editor images stay inside the upload directory and are rasters.
            "/smart_editor/upload/nested/a.png",
            "/smart_editor/upload/a.svg",
            "/smart_editor/upload/../a.png",
            "/smart_editor/binary/a.png",
            // This host serves board pages only; /se2/ and /data/ are not routes
            // here and other school hosts' inline images remain blocked.
            "/se2/photo_uploader/upload/1792979823.png",
            "/data/bbsData/0635011001792981167.png",
            "/board/board_view.php/extra?board_id=notice&no=39",
        ] {
            let url = Url::parse(&format!("https://se.sogang.ac.kr{path}")).unwrap();
            assert!(validate_url(&url).is_err(), "{path}");
            assert!(validate(&url, Access::EmbeddedImage).is_err(), "{path}");
        }
        let insecure =
            Url::parse("http://se.sogang.ac.kr/board/board_list.php?board_id=notice&page=1")
                .unwrap();
        assert!(validate_url(&insecure).is_err());
        assert!(validate(&insecure, Access::EmbeddedImage).is_err());
    }
}
