//! Main-site notices whose whole body is the school's PDF-viewer iframe
//! (user decision): the viewed PDF is kept as an attachment and, once local,
//! its text becomes the body. The viewer page itself is never fetched.
use super::*;

const PDF_VIEWER: &str = "https://scc.sogang.ac.kr/pdfviewer/web/viewer.html";
/// The PDFs that `scc.sogang.ac.kr/pdfviewer/web/viewer.html?file=<URL>` iframes
/// display, limited to file URLs the network policy approves.
pub(super) fn viewer_pdfs(content: &str) -> Vec<ResourceInput> {
    let fragment = Html::parse_fragment(content);
    fragment
        .select(selector("iframe[src]"))
        .filter_map(|iframe| {
            let viewer = Url::parse(iframe.value().attr("src")?).ok()?;
            let mut page = viewer.clone();
            page.set_query(None);
            if page.as_str() != PDF_VIEWER || viewer.fragment().is_some() {
                return None;
            }
            let mut files = viewer.query_pairs().filter(|(key, _)| key == "file");
            let file = Url::parse(&files.next()?.1).ok()?;
            if files.next().is_some() || crate::policy::validate_url(&file).is_err() {
                return None;
            }
            let filename = file
                .query_pairs()
                .find(|(key, _)| key == "fileName")?
                .1
                .into_owned();
            Some(ResourceInput {
                url: file.into(),
                filename,
                kind: "attachment".into(),
            })
        })
        .collect()
}
/// The attachments of a metadata-only main-board notice that its PDF viewer
/// shows as the body.
pub fn viewer_pdf_resources(article: &ArticleInput) -> Vec<&ResourceInput> {
    if !article.unsupported_body {
        return Vec::new();
    }
    article
        .resources
        .iter()
        .filter(|r| {
            r.kind == "attachment"
                && Url::parse(&r.url).is_ok_and(|url| {
                    url.host_str() == Some("scc.sogang.ac.kr") && url.path() == "/Download3"
                })
        })
        .collect()
}
/// Makes the text of the viewer PDFs (filename, text) the body of a
/// metadata-only notice. Without any text it stays metadata-only.
pub fn with_pdf_text(article: &mut ArticleInput, pdfs: &[(String, String)]) {
    if !article.unsupported_body || pdfs.is_empty() {
        return;
    }
    let mut html =
        "<p><em>PDF 원문에서 추출한 텍스트입니다. 표와 서식은 첨부된 PDF에서 확인해 주세요.</em></p>"
            .to_string();
    let mut plain = Vec::new();
    for (filename, text) in pdfs {
        if pdfs.len() > 1 {
            html.push_str(&format!("<h3>{}</h3>", escape(filename)));
        }
        for line in text.lines() {
            html.push_str(&format!("<p>{}</p>", escape(line)));
        }
        plain.push(text.as_str());
    }
    article.body_html = html;
    article.body_text = normalize(&plain.join(" "));
    article.unsupported_body = false;
}
