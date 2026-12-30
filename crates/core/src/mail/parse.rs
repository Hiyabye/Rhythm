//! One fetched message turned into what `mail_messages` stores: decoded
//! headers, a plain-text body, sanitized HTML without any image, and the
//! attachment list. Nothing is fetched or written to disk; a part that
//! cannot be read gives replacement characters, never a failed message.
use super::charset;
use mail_parser::{MessageParser, MessagePart, PartKind};
use serde::{Deserialize, Serialize};

/// The most text of a body that is stored, in bytes, plain and HTML each.
pub const MAX_BODY_TEXT: usize = 1024 * 1024;
pub const MAX_BODY_HTML: usize = 1024 * 1024;
/// HTML larger than this is not sanitized (the text body still is stored).
const MAX_HTML_INPUT: usize = 4 * 1024 * 1024;
/// Subject and From are cut at this many bytes, the To and Cc lists at the
/// second.
pub const MAX_HEADER: usize = 2 * 1024;
pub const MAX_RECIPIENTS: usize = 8 * 1024;
const MAX_MESSAGE_ID: usize = 998;
/// At most this many attachments are listed, each name cut at 255 bytes.
pub const MAX_ATTACHMENTS: usize = 100;
const MAX_ATTACHMENT_NAME: usize = 255;

/// A link base that cannot be one: relative links in mail have no meaning,
/// so they are dropped, and only absolute http(s) links stay.
const LINK_BASE: &str = "about:blank";

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Parsed {
    pub message_id: Option<String>,
    pub subject: String,
    pub from: String,
    pub to: String,
    pub cc: String,
    /// The Date header, UTC RFC 3339.
    pub sent_at: Option<String>,
    pub body_text: String,
    /// Sanitized HTML only, with every image removed.
    pub body_html: Option<String>,
    pub attachments: Vec<Attachment>,
}

/// A listed attachment; its bytes are never stored.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Attachment {
    pub name: String,
    pub mime: String,
    pub size: u64,
}

/// A whole message (`BODY.PEEK[]`).
pub fn message(raw: &[u8]) -> Parsed {
    parse(raw, true)
}

/// Only the header block of a message over the size cap
/// (`BODY.PEEK[HEADER]`).
pub fn headers(raw: &[u8]) -> Parsed {
    parse(raw, false)
}

fn parse(raw: &[u8], with_body: bool) -> Parsed {
    let raw = charset::fix_headers(raw);
    let parser = MessageParser::new();
    let parsed = if with_body {
        parser.parse(&*raw)
    } else {
        parser.parse_headers(&*raw)
    };
    let Some(message) = parsed else {
        return Parsed::default();
    };
    let mut result = Parsed {
        message_id: message
            .message_id()
            .map(|id| cut(id, MAX_MESSAGE_ID).to_owned()),
        subject: cut(message.subject().unwrap_or("").trim(), MAX_HEADER).to_owned(),
        from: message
            .from()
            .and_then(|list| list.first())
            .map(|mailbox| mailbox_text(mailbox.name(), mailbox.address()))
            .map(|from| cut(&from, MAX_HEADER).to_owned())
            .unwrap_or_default(),
        to: message.to().map(recipients).unwrap_or_default(),
        cc: message.cc().map(recipients).unwrap_or_default(),
        sent_at: message
            .date()
            .filter(|date| date.is_valid())
            .and_then(|date| jiff::Timestamp::from_second(date.to_timestamp()).ok())
            .map(|time| time.to_string()),
        ..Parsed::default()
    };
    if !with_body {
        return result;
    }
    let mut text = String::new();
    for part in message.text_body() {
        if matches!(part.kind(), PartKind::Text) {
            if !text.is_empty() {
                text.push('\n');
            }
            text.push_str(&part_text(&part));
        }
    }
    let mut html = String::new();
    for part in message.html_body() {
        if matches!(part.kind(), PartKind::Html) {
            html.push_str(&part_text(&part));
        }
    }
    let sanitized = (!html.is_empty() && html.len() <= MAX_HTML_INPUT)
        .then(|| rhythm_sources::parser::sanitize(&html, LINK_BASE).ok())
        .flatten()
        .map(|(sanitized, _, _resources)| without_images(&sanitized));
    if text.trim().is_empty() {
        if let Some(sanitized) = &sanitized {
            text = mail_parser::html_to_text(sanitized);
        }
    }
    result.body_text = cut(&text.replace("\r\n", "\n"), MAX_BODY_TEXT).to_owned();
    result.body_html =
        sanitized.filter(|html| !html.trim().is_empty() && html.len() <= MAX_BODY_HTML);
    result.attachments = message
        .attachments()
        // An inline part with a Content-ID is a `cid:` image of the HTML,
        // which v1 drops rather than lists.
        .filter(|part| !(part.is_inline() && part.content_id().is_some()))
        .take(MAX_ATTACHMENTS)
        .map(|part| attachment(&part))
        .collect();
    result
}

/// A text or HTML part in its charset, ISO-2022-KR included.
fn part_text(part: &MessagePart<'_>) -> String {
    let iso_2022_kr = part
        .content_type()
        .and_then(|content_type| content_type.attribute("charset"))
        .is_some_and(charset::is_iso_2022_kr);
    if iso_2022_kr {
        charset::decode_iso_2022_kr(&part.decoded())
    } else {
        part.text()
            .map(|text| text.into_owned())
            .unwrap_or_default()
    }
}

fn attachment(part: &MessagePart<'_>) -> Attachment {
    let mime = part
        .content_type()
        .map(|content_type| match content_type.subtype() {
            Some(subtype) => format!("{}/{}", content_type.ctype(), subtype),
            None => content_type.ctype().to_owned(),
        })
        .unwrap_or_else(|| "application/octet-stream".into())
        .to_ascii_lowercase();
    let name = part
        .attachment_name()
        .map(str::to_owned)
        .or_else(|| match part.kind() {
            PartKind::Message(nested) => nested.subject().map(str::to_owned),
            _ => None,
        })
        .unwrap_or_default();
    Attachment {
        name: cut(name.trim(), MAX_ATTACHMENT_NAME).to_owned(),
        mime: cut(&mime, MAX_ATTACHMENT_NAME).to_owned(),
        size: part.decoded_len() as u64,
    }
}

fn mailbox_text(name: Option<&str>, address: Option<&str>) -> String {
    match (name.map(str::trim).filter(|n| !n.is_empty()), address) {
        (Some(name), Some(address)) => format!("{name} <{address}>"),
        (Some(name), None) => name.to_owned(),
        (None, Some(address)) => address.to_owned(),
        (None, None) => String::new(),
    }
}

fn recipients(list: mail_parser::AddressList<'_>) -> String {
    let joined = list
        .mailboxes()
        .map(|mailbox| mailbox_text(mailbox.name(), mailbox.address()))
        .collect::<Vec<_>>()
        .join(", ");
    cut(&joined, MAX_RECIPIENTS).to_owned()
}

/// The sanitizer turns each http(s) image into `<img data-resource-url=…>`
/// (and drops `cid:` and `data:` ones). Mail never fetches or shows remote
/// images, so every such tag goes. Text is escaped in the sanitizer's
/// output, so a literal `<img` there is always one of its tags.
fn without_images(html: &str) -> String {
    let mut out = String::with_capacity(html.len());
    let mut rest = html;
    while let Some(start) = rest.find("<img ") {
        out.push_str(&rest[..start]);
        match rest[start..].find('>') {
            Some(end) => rest = &rest[start + end + 1..],
            None => {
                rest = "";
                break;
            }
        }
    }
    out.push_str(rest);
    out
}

/// At most `limit` bytes of `text`, cut at a character boundary.
pub(crate) fn cut(text: &str, limit: usize) -> &str {
    &text[..text.floor_char_boundary(limit.min(text.len()))]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utf8_plain_text_with_headers_and_date() {
        let parsed = message(
            "From: =?UTF-8?B?6rmA7KGw6rWQ?= <ta@sogang.ac.kr>\r\n\
             To: me@sogang.ac.kr, Lee <lee@sogang.ac.kr>\r\n\
             Cc: =?UTF-8?B?6rmA7JOA?= <cc@sogang.ac.kr>, team@sogang.ac.kr\r\n\
             Subject: 과제 제출 안내\r\n\
             Date: Mon, 14 Dec 2026 09:00:00 +0900\r\n\
             Message-ID: <a1@sogang.ac.kr>\r\n\
             Content-Type: text/plain; charset=utf-8\r\n\r\n\
             금요일까지 제출해 주세요.\r\n둘째 줄\r\n"
                .as_bytes(),
        );
        assert_eq!(parsed.subject, "과제 제출 안내");
        assert_eq!(parsed.from, "김조교 <ta@sogang.ac.kr>");
        assert_eq!(parsed.to, "me@sogang.ac.kr, Lee <lee@sogang.ac.kr>");
        assert_eq!(parsed.cc, "김쓀 <cc@sogang.ac.kr>, team@sogang.ac.kr");
        assert_eq!(parsed.sent_at.as_deref(), Some("2026-12-14T00:00:00Z"));
        assert_eq!(parsed.message_id.as_deref(), Some("a1@sogang.ac.kr"));
        assert_eq!(parsed.body_text, "금요일까지 제출해 주세요.\n둘째 줄\n");
        assert_eq!(parsed.body_html, None);
        assert!(parsed.attachments.is_empty());
    }

    #[test]
    fn euc_kr_bodies_and_rfc_2047_b_and_q_words() {
        // "[공지] 과제 안내" in EUC-KR, B-encoded; "홍길동" in EUC-KR, Q-encoded;
        // the body "본문입니다" in EUC-KR, 8-bit.
        let mut raw = b"From: =?EUC-KR?Q?=C8=AB=B1=E6=B5=BF?= <hong@naver.com>\r\n\
            Subject: =?euc-kr?B?W7D4wfZdILD6waYgvsizuw==?=\r\n\
            Content-Type: text/plain; charset=\"euc-kr\"\r\n\
            Content-Transfer-Encoding: 8bit\r\n\r\n"
            .to_vec();
        raw.extend([0xba, 0xbb, 0xb9, 0xae, 0xc0, 0xd4, 0xb4, 0xcf, 0xb4, 0xd9]);
        let parsed = message(&raw);
        assert_eq!(parsed.subject, "[공지] 과제 안내");
        assert_eq!(parsed.from, "홍길동 <hong@naver.com>");
        assert_eq!(parsed.body_text, "본문입니다");
        // CP949, EUC-KR's superset under its Windows name, base64 body.
        let parsed = message(
            b"Subject: x\r\nContent-Type: text/plain; charset=ks_c_5601-1987\r\n\
              Content-Transfer-Encoding: base64\r\n\r\nuru5rsDUtM+02Q==\r\n",
        );
        assert_eq!(parsed.body_text, "본문입니다");
    }

    #[test]
    fn iso_2022_kr_in_a_body_and_a_header_word() {
        let mut raw = b"Subject: =?ISO-2022-KR?B?GyQpQw49Q0doDyAOPkgzOw8=?=\r\n\
            Content-Type: text/plain; charset=ISO-2022-KR\r\n\
            Content-Transfer-Encoding: 7bit\r\n\r\n"
            .to_vec();
        raw.extend_from_slice(b"\x1b$)C\x0e:;9.@T4O4Y\x0f. \x0e>H3gGO<<?d\x0f\r\n");
        let parsed = message(&raw);
        assert_eq!(parsed.subject, "시험 안내");
        assert_eq!(parsed.body_text, "본문입니다. 안녕하세요\n");
    }

    #[test]
    fn an_unknown_charset_is_read_as_utf8_with_replacements() {
        let parsed = message(
            b"Subject: =?x-unknown?B?QUJD?=\r\nContent-Type: text/plain; charset=x-unknown\r\n\r\nplain \xff text",
        );
        assert_eq!(parsed.body_text, "plain \u{fffd} text");
        // The message still has its other parts.
        assert!(!parsed.subject.is_empty());
    }

    #[test]
    fn html_is_sanitized_without_images_and_links_stay_absolute() {
        let parsed = message(
            b"Subject: html\r\nMIME-Version: 1.0\r\n\
              Content-Type: multipart/related; boundary=\"b1\"\r\n\r\n\
              --b1\r\nContent-Type: text/html; charset=utf-8\r\n\r\n\
              <html><head><style>p{}</style><script>alert(1)</script></head><body>\
              <p onclick=\"x()\">Hello <b>there</b></p>\
              <img src=\"https://tracker.example/pixel.gif\" alt=\"pixel\">\
              <img src=\"cid:logo@x\"><img src=\"data:image/png;base64,AAAA\">\
              <a href=\"https://www.sogang.ac.kr/notice\">notice</a>\
              <a href=\"/relative\">relative</a><a href=\"javascript:alert(1)\">js</a>\
              </body></html>\r\n\
              --b1\r\nContent-Type: image/png\r\nContent-ID: <logo@x>\r\n\
              Content-Disposition: inline\r\nContent-Transfer-Encoding: base64\r\n\r\n\
              iVBORw0KGgo=\r\n--b1--\r\n",
        );
        let html = parsed.body_html.unwrap();
        assert!(!html.contains("<img") && !html.contains("tracker") && !html.contains("cid:"));
        assert!(!html.contains("script") && !html.contains("onclick") && !html.contains("style"));
        assert!(
            html.contains("<a href=\"https://www.sogang.ac.kr/notice\""),
            "{html}"
        );
        assert!(
            !html.contains("/relative\"") && !html.contains("javascript"),
            "{html}"
        );
        // No text part: the text is the sanitized HTML's.
        assert!(
            parsed.body_text.contains("Hello there"),
            "{}",
            parsed.body_text
        );
        // The `cid:` image is part of the HTML, not a listed attachment.
        assert!(parsed.attachments.is_empty(), "{:?}", parsed.attachments);
    }

    #[test]
    fn attachments_are_listed_not_kept() {
        let parsed = message(
            b"Subject: files\r\nMIME-Version: 1.0\r\n\
              Content-Type: multipart/mixed; boundary=\"m\"\r\n\r\n\
              --m\r\nContent-Type: text/plain; charset=utf-8\r\n\r\nsee attached\r\n\
              --m\r\nContent-Type: application/pdf; name=\"=?UTF-8?B?6rO87KCcLnBkZg==?=\"\r\n\
              Content-Disposition: attachment; filename=\"=?UTF-8?B?6rO87KCcLnBkZg==?=\"\r\n\
              Content-Transfer-Encoding: base64\r\n\r\nJVBERi0xLjQK\r\n\
              --m\r\nContent-Type: image/PNG\r\nContent-Disposition: attachment; filename=a.png\r\n\
              Content-Transfer-Encoding: base64\r\n\r\niVBORw0KGgo=\r\n--m--\r\n",
        );
        assert_eq!(parsed.body_text, "see attached");
        assert_eq!(
            parsed.attachments,
            [
                Attachment {
                    name: "과제.pdf".into(),
                    mime: "application/pdf".into(),
                    size: 9,
                },
                Attachment {
                    name: "a.png".into(),
                    mime: "image/png".into(),
                    size: 8,
                },
            ]
        );
    }

    #[test]
    fn a_header_only_fetch_keeps_headers_and_no_body() {
        let parsed = headers(b"Subject: big file\r\nFrom: a@b.c\r\nCc: c@d.e\r\n\r\n");
        assert_eq!(parsed.subject, "big file");
        assert_eq!(parsed.from, "a@b.c");
        assert_eq!(parsed.cc, "c@d.e");
        assert!(parsed.body_text.is_empty() && parsed.body_html.is_none());
    }

    #[test]
    fn cc_is_decoded_and_cut_at_the_same_limit_as_to() {
        let cc = format!("{}, 끝 <last@sogang.ac.kr>", "가".repeat(MAX_RECIPIENTS));
        let parsed =
            message(format!("Cc: {cc}\r\nContent-Type: text/plain\r\n\r\nbody").as_bytes());
        assert_eq!(parsed.to, "");
        assert_eq!(parsed.cc, "가".repeat(MAX_RECIPIENTS / 3));
        assert!(parsed.cc.len() <= MAX_RECIPIENTS);
        assert!(!parsed.cc.contains("last@sogang.ac.kr"));
        assert_eq!(message(b"To: a@b.c\r\n\r\n").cc, "");
    }

    #[test]
    fn long_text_is_cut_at_a_character_boundary() {
        assert_eq!(cut("가나다", 4), "가");
        assert_eq!(cut("abc", 10), "abc");
        let long = format!("Subject: s\r\n\r\n{}", "가".repeat(MAX_BODY_TEXT));
        let parsed = message(long.as_bytes());
        assert!(parsed.body_text.len() <= MAX_BODY_TEXT);
        assert!(parsed.body_text.chars().all(|c| c == '가'));
    }
}
