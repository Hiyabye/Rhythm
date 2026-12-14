//! ISO-2022-KR (RFC 1557), which old Korean mailers still send and
//! mail-parser does not decode: 7-bit text where SO shifts to KS X 1001 byte
//! pairs and SI (or the end of a line) shifts back to ASCII. A shifted pair
//! is the EUC-KR pair without its high bits, so it is mapped to EUC-KR and
//! decoded by encoding_rs. Anything unreadable becomes U+FFFD; nothing here
//! fails.
use base64::{
    alphabet,
    engine::{general_purpose::STANDARD, DecodePaddingMode, GeneralPurpose, GeneralPurposeConfig},
    Engine,
};
use std::borrow::Cow;

const ESC: u8 = 0x1b;
const SO: u8 = 0x0e;
const SI: u8 = 0x0f;
/// The designation that announces KS X 1001 for SO, once per message.
const DESIGNATION: &[u8] = b"\x1b$)C";

/// Whether `label` (a MIME charset) names ISO-2022-KR.
pub fn is_iso_2022_kr(label: &str) -> bool {
    let label = label.trim().trim_matches('"');
    label.eq_ignore_ascii_case("iso-2022-kr") || label.eq_ignore_ascii_case("csiso2022kr")
}

pub fn decode_iso_2022_kr(bytes: &[u8]) -> String {
    let mut euc_kr = Vec::with_capacity(bytes.len());
    let mut shifted = false;
    let mut index = 0;
    while index < bytes.len() {
        let byte = bytes[index];
        if bytes[index..].starts_with(DESIGNATION) {
            index += DESIGNATION.len();
            continue;
        }
        match byte {
            SO => shifted = true,
            SI => shifted = false,
            b'\r' | b'\n' => {
                shifted = false;
                euc_kr.push(byte);
            }
            // Another escape sequence, or a byte a 7-bit charset never has:
            // 0x80 is no EUC-KR lead byte, so it decodes to U+FFFD.
            ESC | 0x80.. => euc_kr.push(0x80),
            0x21..=0x7e if shifted => match bytes.get(index + 1) {
                Some(&trail @ 0x21..=0x7e) => {
                    euc_kr.extend([byte | 0x80, trail | 0x80]);
                    index += 1;
                }
                _ => euc_kr.push(0x80),
            },
            _ => euc_kr.push(byte),
        }
        index += 1;
    }
    encoding_rs::EUC_KR
        .decode_without_bom_handling(&euc_kr)
        .0
        .into_owned()
}

/// The message with ISO-2022-KR in its header block made readable for
/// mail-parser: RFC 2047 words in that charset become UTF-8 words, and a raw
/// shifted header line becomes UTF-8 (RFC 6532 headers). The body is left
/// as it is; its parts are decoded by charset in `parse`.
pub fn fix_headers(raw: &[u8]) -> Cow<'_, [u8]> {
    let end = header_end(raw);
    let header = &raw[..end];
    let has_label = header
        .windows(11)
        .any(|window| window.eq_ignore_ascii_case(b"iso-2022-kr"));
    if !has_label && !header.contains(&ESC) && !header.contains(&SO) {
        return Cow::Borrowed(raw);
    }
    let mut fixed = Vec::with_capacity(raw.len() + 64);
    for line in header.split_inclusive(|&byte| byte == b'\n') {
        if line.contains(&ESC) || line.contains(&SO) {
            fixed.extend_from_slice(decode_iso_2022_kr(line).as_bytes());
        } else {
            fixed.extend_from_slice(&encoded_words(line));
        }
    }
    fixed.extend_from_slice(&raw[end..]);
    Cow::Owned(fixed)
}

/// Where the header block ends: after its empty line, or at the end.
fn header_end(raw: &[u8]) -> usize {
    let crlf = raw.windows(4).position(|w| w == b"\r\n\r\n").map(|i| i + 4);
    let lf = raw.windows(2).position(|w| w == b"\n\n").map(|i| i + 2);
    match (crlf, lf) {
        (Some(a), Some(b)) => a.min(b),
        (a, b) => a.or(b).unwrap_or(raw.len()),
    }
}

/// One header line with each `=?iso-2022-kr?B|Q?…?=` word rewritten as a
/// `=?UTF-8?B?…?=` word, so that whitespace between words keeps its RFC 2047
/// meaning.
fn encoded_words(line: &[u8]) -> Cow<'_, [u8]> {
    let mut out: Option<Vec<u8>> = None;
    let mut written = 0;
    let mut search = 0;
    while let Some(start) = find(&line[search..], b"=?").map(|i| i + search) {
        let Some((word_end, text)) = iso_word(&line[start..]) else {
            search = start + 2;
            continue;
        };
        let out = out.get_or_insert_with(|| Vec::with_capacity(line.len() + 32));
        out.extend_from_slice(&line[written..start]);
        out.extend_from_slice(b"=?UTF-8?B?");
        out.extend_from_slice(STANDARD.encode(text).as_bytes());
        out.extend_from_slice(b"?=");
        written = start + word_end;
        search = written;
    }
    match out {
        None => Cow::Borrowed(line),
        Some(mut out) => {
            out.extend_from_slice(&line[written..]);
            Cow::Owned(out)
        }
    }
}

/// An ISO-2022-KR encoded word at the start of `input`: its length and its
/// decoded text.
fn iso_word(input: &[u8]) -> Option<(usize, String)> {
    let body = input.strip_prefix(b"=?")?;
    let charset_end = body.iter().position(|&b| b == b'?')?;
    let charset = std::str::from_utf8(&body[..charset_end]).ok()?;
    // RFC 2231 allows a language after `*`.
    let charset = charset.split('*').next().unwrap_or(charset);
    if !is_iso_2022_kr(charset) {
        return None;
    }
    let rest = &body[charset_end + 1..];
    let (&encoding, rest) = rest.split_first()?;
    let rest = rest.strip_prefix(b"?")?;
    let text_end = find(rest, b"?=")?;
    let text = &rest[..text_end];
    let bytes = match encoding.to_ascii_uppercase() {
        b'B' => LENIENT.decode(text).ok()?,
        b'Q' => quoted(text),
        _ => return None,
    };
    let length = 2 + charset_end + 1 + 2 + text_end + 2;
    Some((length, decode_iso_2022_kr(&bytes)))
}

const LENIENT: GeneralPurpose = GeneralPurpose::new(
    &alphabet::STANDARD,
    GeneralPurposeConfig::new().with_decode_padding_mode(DecodePaddingMode::Indifferent),
);

/// RFC 2047 Q: `_` is a space and `=XX` a byte.
fn quoted(text: &[u8]) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(text.len());
    let mut index = 0;
    while index < text.len() {
        match text[index] {
            b'_' => bytes.push(b' '),
            b'=' => {
                let hex = text
                    .get(index + 1..index + 3)
                    .and_then(|hex| std::str::from_utf8(hex).ok())
                    .and_then(|hex| u8::from_str_radix(hex, 16).ok());
                match hex {
                    Some(byte) => {
                        bytes.push(byte);
                        index += 2;
                    }
                    None => bytes.push(b'='),
                }
            }
            byte => bytes.push(byte),
        }
        index += 1;
    }
    bytes
}

fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|w| w == needle)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// "안녕하세요" in EUC-KR is BE C8 B3 E7 C7 CF BC BC BF E4; ISO-2022-KR
    /// drops the high bits inside SO … SI.
    const HELLO: &[u8] = b"\x1b$)C\x0e\x3e\x48\x33\x67\x47\x4f\x3c\x3c\x3f\x64\x0f";

    #[test]
    fn shifted_pairs_decode_through_euc_kr() {
        assert_eq!(decode_iso_2022_kr(HELLO), "안녕하세요");
        let mixed = [HELLO, b" world\r\n\x0e\x3e\x48\x0fA"].concat();
        assert_eq!(decode_iso_2022_kr(&mixed), "안녕하세요 world\r\n안A");
        // A line break ends the shift even without SI.
        assert_eq!(decode_iso_2022_kr(b"\x0e\x3e\x48\nAB"), "안\nAB");
    }

    #[test]
    fn broken_input_gives_replacement_characters() {
        assert_eq!(decode_iso_2022_kr(b"\x0e\x30\x0f"), "\u{fffd}");
        assert_eq!(decode_iso_2022_kr(b"a\xffb"), "a\u{fffd}b");
        assert_eq!(decode_iso_2022_kr(b"\x1b(Bx"), "\u{fffd}(Bx");
    }

    #[test]
    fn header_words_and_raw_lines_become_utf8() {
        let b = STANDARD.encode(HELLO);
        let raw = format!(
            "Subject: =?ISO-2022-KR?B?{b}?= =?iso-2022-kr?Q?=1B$)C=0E=3E=48=0F?=\r\nX: =?utf-8?Q?a?=\r\n\r\n=?iso-2022-kr?B?{b}?="
        );
        let fixed = fix_headers(raw.as_bytes());
        let hello = STANDARD.encode("안녕하세요");
        let an = STANDARD.encode("안");
        assert_eq!(
            std::str::from_utf8(&fixed).unwrap(),
            format!(
                "Subject: =?UTF-8?B?{hello}?= =?UTF-8?B?{an}?=\r\nX: =?utf-8?Q?a?=\r\n\r\n=?iso-2022-kr?B?{b}?="
            )
        );
        let raw = [b"Subject: Re: ", HELLO, b"\r\n\r\nbody"].concat();
        assert_eq!(
            &*fix_headers(&raw),
            "Subject: Re: 안녕하세요\r\n\r\nbody".as_bytes()
        );
        let plain = b"Subject: hi\r\n\r\n\x1b$)C";
        assert!(matches!(fix_headers(plain), Cow::Borrowed(_)));
    }
}
