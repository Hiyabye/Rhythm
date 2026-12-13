//! Notice page parsers: one submodule per site family behind the shared entry
//! points (`list_url`, `detail_url`, `listing`, `article`, `missing`), plus the
//! reader sanitizer and the small helpers the families share. A new family is a
//! `Family` variant; every `match` here must handle it (no `_` arms).
use super::model::{
    ArticleInput, Family, ListingEntry, ListingPage, ResourceInput, SourceDefinition,
};
use super::selector;
use scraper::{ElementRef, Html};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use url::Url;

mod admission;
mod community;
mod computing;
mod engineering;
mod k2web;
mod main;
mod mechanical;
mod pdf_viewer;
mod sanitize;
mod semiconductor;
mod vendor;
mod wordpress;
pub(crate) use admission::{
    stored_file as admission_stored_file, NAME as ADMISSION_NAME, SOURCE_ID as ADMISSION_SOURCE_ID,
};
pub(crate) use k2web::K2WEB_BOARDS;
pub use main::{main_board, main_canonical, MainBoard, MAIN_BOARDS};
use pdf_viewer::viewer_pdfs;
pub use pdf_viewer::{viewer_pdf_resources, with_pdf_text};
pub use sanitize::sanitize;
use sanitize::{data_images_only, iframe_only};
pub(crate) use vendor::{
    board_url as vendor_board_url, Site as VendorSite, BOARDS as VENDOR_BOARDS,
};
pub(crate) use wordpress::{
    BOARDS as WORDPRESS_BOARDS, LIST_FIELDS as WORDPRESS_LIST_FIELDS,
    PER_PAGE as WORDPRESS_PER_PAGE, POST_FIELDS as WORDPRESS_POST_FIELDS,
};

const PARSER_ERROR: &str = "학교 페이지 형식이 예상과 다릅니다. 기존 보관 자료는 유지됩니다.";
/// The most resources (attachments and images) one notice may reference.
const MAX_RESOURCES: usize = 200;
fn invalid<T>() -> Result<T, String> {
    Err(PARSER_ERROR.into())
}
fn text(element: ElementRef<'_>) -> String {
    normalize(&element.text().collect::<Vec<_>>().join(" "))
}
fn normalize(value: &str) -> String {
    value.split_whitespace().collect::<Vec<_>>().join(" ")
}
fn one<'a>(root: ElementRef<'a>, css: &str) -> Result<ElementRef<'a>, String> {
    let found: Vec<_> = root.select(selector(css)).collect();
    if found.len() == 1 {
        Ok(found[0])
    } else {
        invalid()
    }
}
fn positive(value: &str) -> bool {
    !value.is_empty()
        && value.bytes().all(|b| b.is_ascii_digit())
        && value.parse::<u64>().is_ok_and(|v| v > 0)
}
fn id(value: &Value) -> Result<String, String> {
    let out = value
        .as_u64()
        .map(|v| v.to_string())
        .or_else(|| value.as_str().map(str::to_owned))
        .ok_or(PARSER_ERROR)?;
    if positive(&out) {
        Ok(out)
    } else {
        invalid()
    }
}
fn date(value: &str) -> Result<String, String> {
    if !value.is_ascii() {
        return invalid();
    }
    let day = if value.len() >= 10 && value.as_bytes().get(4) == Some(&b'-') {
        value[..10].to_string()
    } else if value.len() >= 8 && value.is_ascii() && value[..8].bytes().all(|b| b.is_ascii_digit())
    {
        format!("{}-{}-{}", &value[..4], &value[4..6], &value[6..8])
    } else {
        return invalid();
    };
    if day.len() != 10
        || day.as_bytes()[7] != b'-'
        || day
            .bytes()
            .enumerate()
            .any(|(index, byte)| !matches!(index, 4 | 7) && !byte.is_ascii_digit())
    {
        return invalid();
    }
    let parts: Vec<_> = day.split('-').map(|v| v.parse::<u32>()).collect();
    let [Ok(year), Ok(month), Ok(day_number)] = parts[..] else {
        return invalid();
    };
    let max = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if year % 4 == 0 && (year % 100 != 0 || year % 400 == 0) => 29,
        2 => 28,
        _ => 0,
    };
    if !(1900..=2200).contains(&year) || day_number == 0 || day_number > max {
        return invalid();
    }
    Ok(day)
}
fn required_string<'a>(value: &'a Value, field: &str) -> Result<&'a str, String> {
    value[field]
        .as_str()
        .filter(|v| !v.trim().is_empty())
        .ok_or_else(|| PARSER_ERROR.into())
}
/// Boards whose notices may be archived metadata-only (`unsupported_body`):
/// main-site iframe bodies and k2web bodies of inline `data:` images only.
pub fn metadata_only_allowed(source_id: &str) -> bool {
    main_board(source_id).is_some()
        || K2WEB_BOARDS
            .iter()
            .any(|board| board.source_id == source_id)
}
/// Whether the board's listing is a sitemap of every current notice
/// (`Family::sitemap_listing`); false for an unknown family.
pub fn sitemap_listing(source: &SourceDefinition) -> bool {
    source.family().is_ok_and(Family::sitemap_listing)
}
/// The one content-type rule for fetched listings (`listing`) and notices,
/// shared by the app and the collector.
pub fn check_document_mime(
    source: &SourceDefinition,
    mime: Option<&str>,
    listing: bool,
) -> Result<(), String> {
    if source.family()?.accepts_mime(mime, listing) {
        Ok(())
    } else {
        Err("학교 서버가 예상한 공지 형식 대신 다른 자료를 반환했습니다.".into())
    }
}
pub fn list_url(source: &SourceDefinition, page: u32) -> Result<Url, String> {
    if page == 0 || !source.supported {
        return invalid();
    }
    match source.family()? {
        Family::Community => community::list_url(source, page),
        Family::Engineering => engineering::list_url(source, page),
        Family::K2web => k2web::list_url(k2web::board(source)?, page),
        Family::Mechanical => mechanical::list_url(source, page),
        Family::Semiconductor => semiconductor::list_url(source, page),
        Family::Wordpress => wordpress::list_url(source, page),
        Family::Vendor => vendor::list_url(vendor::board(source)?, page),
        Family::Admission => admission::list_url(page),
        Family::Main => Ok(main::list_url(main::board(source)?, page)),
        Family::Computing => Ok(computing::list_url(computing::board(source)?, page)),
        Family::Cybercampus => invalid(),
    }
}
pub fn detail_url(source: &SourceDefinition, entry: &ListingEntry) -> Result<Url, String> {
    if !source.supported || !positive(&entry.external_id) {
        return invalid();
    }
    match source.family()? {
        Family::Community => community::detail_url(source, entry),
        Family::Engineering => engineering::detail_url(source, entry),
        Family::K2web => k2web::detail_url(k2web::board(source)?, entry),
        Family::Mechanical => mechanical::detail_url(source, entry),
        Family::Semiconductor => semiconductor::detail_url(source, entry),
        Family::Wordpress => wordpress::detail_url(source, entry),
        Family::Vendor => vendor::detail_url(vendor::board(source)?, entry),
        Family::Admission => admission::detail_url(entry),
        Family::Main => main::detail_url(main::board(source)?, entry),
        Family::Computing => computing::detail_url(computing::board(source)?, entry),
        Family::Cybercampus => invalid(),
    }
}
/// Whether a detail response says the notice no longer exists, for the
/// collector's deletion detection (#166). Only answers specific to a missing
/// notice count (user decision, 2026-11-17): HTTP 404/410 where the site sends
/// them, or the site's own missing-post page. Community and semiconductor
/// boards answer a missing notice with a generic redirect or an empty template
/// that an error page could also produce, so nothing from them counts; klec
/// answers one with its members-only page.
/// `body` is the response text for a 200 answer and empty otherwise.
pub fn missing(source: &SourceDefinition, status: u16, body: &str) -> bool {
    let Ok(family) = source.family() else {
        return false;
    };
    match family {
        Family::Main | Family::Engineering | Family::Mechanical | Family::Wordpress => {
            matches!(status, 404 | 410)
        }
        Family::K2web => status == 200 && k2web::missing(body),
        Family::Vendor => {
            status == 200 && vendor::board(source).is_ok_and(|board| vendor::missing(board, body))
        }
        Family::Admission => status == 200 && admission::missing(body),
        Family::Computing => status == 200 && computing::missing(body),
        // Community and semiconductor boards answer a missing notice with
        // nothing specific to it (see above).
        Family::Community | Family::Semiconductor | Family::Cybercampus => false,
    }
}
pub fn listing(source: &SourceDefinition, page: u32, body: &str) -> Result<ListingPage, String> {
    if body.len() > 4 * 1024 * 1024 || page == 0 || !source.supported {
        return invalid();
    }
    match source.family()? {
        Family::Community => community::listing(source, page, body),
        Family::Engineering => engineering::listing(source, page, body),
        Family::K2web => k2web::listing(k2web::board(source)?, page, body),
        Family::Mechanical => mechanical::listing(source, page, body),
        Family::Semiconductor => semiconductor::listing(source, page, body),
        Family::Wordpress => wordpress::listing(source, page, body),
        Family::Vendor => vendor::listing(vendor::board(source)?, page, body),
        Family::Admission => admission::listing(page, body),
        Family::Main => main::listing(main::board(source)?, page, body),
        Family::Computing => computing::listing(source, computing::board(source)?, page, body),
        Family::Cybercampus => invalid(),
    }
}
/// The largest notice response `article` accepts, and so the fetch limit for
/// a notice. Main-site and k2web notices can carry inline `data:` images
/// (dropped by the sanitizer) that exceed 4 MiB (user decisions, #80; a live
/// run found five such k2web notices).
pub fn article_limit(source: &SourceDefinition) -> usize {
    if matches!(source.family(), Ok(Family::Main | Family::K2web)) {
        16 * 1024 * 1024
    } else {
        4 * 1024 * 1024
    }
}
pub fn article(
    source: &SourceDefinition,
    entry: &ListingEntry,
    body: &str,
) -> Result<ArticleInput, String> {
    detail_url(source, entry)?;
    if body.len() > article_limit(source) {
        return invalid();
    }
    match source.family()? {
        Family::Community => community::article(source, entry, body),
        Family::Engineering => engineering::article(source, entry, body),
        Family::K2web => k2web::article(k2web::board(source)?, entry, body),
        Family::Mechanical => mechanical::article(source, entry, body),
        Family::Semiconductor => semiconductor::article(source, entry, body),
        Family::Wordpress => wordpress::article(source, entry, body),
        Family::Vendor => vendor::article(vendor::board(source)?, entry, body),
        Family::Admission => admission::article(entry, body),
        Family::Main => main::article(main::board(source)?, entry, body),
        Family::Computing => computing::article(entry, body),
        Family::Cybercampus => invalid(),
    }
}
// One URL needs only one download. When also referenced by <img>, preserve its
// image role so the reader hydrates it rather than treating it as attachment-only.
fn merge_inline_resources(resources: &mut Vec<ResourceInput>, inline: Vec<ResourceInput>) {
    let mut seen = HashSet::new();
    resources.retain(|r| seen.insert(r.url.clone()));
    // A long notice can hold thousands of images: look URLs up, never scan.
    let mut index: HashMap<String, usize> = resources
        .iter()
        .enumerate()
        .map(|(at, r)| (r.url.clone(), at))
        .collect();
    for image in inline {
        match index.get(&image.url) {
            Some(&at) => resources[at].kind = "image".into(),
            None => {
                index.insert(image.url.clone(), resources.len());
                resources.push(image);
            }
        }
    }
}
fn filename(url: &Url) -> String {
    url.query_pairs()
        .find(|(key, _)| key == "sg")
        .map(|(_, v)| v.into_owned())
        .or_else(|| {
            url.path_segments()
                .and_then(Iterator::last)
                .filter(|v| !v.is_empty())
                .map(str::to_owned)
        })
        .unwrap_or_else(|| "첨부 파일".into())
}
fn safe_url(base: &str, value: &str) -> Option<Url> {
    if value.len() > 4096 || value.chars().any(char::is_control) {
        return None;
    }
    let url = Url::parse(base).ok()?.join(value).ok()?;
    if !["https", "http"].contains(&url.scheme())
        || !url.username().is_empty()
        || url.password().is_some()
        || url.host_str().is_none()
    {
        return None;
    }
    Some(url)
}
fn escape(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}
#[cfg(test)]
#[path = "fixtures/parser_tests.rs"]
mod tests;
