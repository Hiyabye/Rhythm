//! IMAP folder names in modified UTF-7 (RFC 3501 §5.1.3): printable ASCII
//! stands for itself, `&-` is `&`, and `&…-` holds UTF-16 in a base64 variant
//! with `,` for `/`. Only for display: commands keep the name as sent.

/// The display form of a folder name. A name that is not valid modified
/// UTF-7 is shown as sent.
pub fn decode(name: &str) -> String {
    try_decode(name).unwrap_or_else(|| name.to_owned())
}

fn try_decode(name: &str) -> Option<String> {
    let mut decoded = String::with_capacity(name.len());
    let mut rest = name;
    while let Some(start) = rest.find('&') {
        decoded.push_str(&rest[..start]);
        let shifted = &rest[start + 1..];
        let end = shifted.find('-')?;
        if end == 0 {
            decoded.push('&');
        } else {
            decoded.push_str(&utf16(&shifted[..end])?);
        }
        rest = &shifted[end + 1..];
    }
    decoded.push_str(rest);
    Some(decoded)
}

/// One `&…-` run: modified base64 of big-endian UTF-16, unpadded.
fn utf16(run: &str) -> Option<String> {
    let mut bits = 0u32;
    let mut count = 0;
    let mut units = Vec::new();
    for byte in run.bytes() {
        let value = match byte {
            b'A'..=b'Z' => byte - b'A',
            b'a'..=b'z' => byte - b'a' + 26,
            b'0'..=b'9' => byte - b'0' + 52,
            b'+' => 62,
            b',' => 63,
            _ => return None,
        };
        bits = (bits << 6) | u32::from(value);
        count += 6;
        if count >= 16 {
            count -= 16;
            units.push((bits >> count) as u16);
            bits &= (1 << count) - 1;
        }
    }
    // Leftover bits are padding and must be zero.
    if count >= 6 || bits != 0 || units.is_empty() {
        return None;
    }
    String::from_utf16(&units).ok()
}

#[cfg(test)]
mod tests {
    use super::decode;

    #[test]
    fn korean_gmail_folders_and_ampersands_decode() {
        assert_eq!(decode("[Gmail]/&yATMtLz0rQDVaA-"), "[Gmail]/전체보관함");
        assert_eq!(decode("[Gmail]/&yRHGlA-"), "[Gmail]/중요");
        assert_eq!(decode("[Gmail]/&vPSwuNO4ycDVaA-"), "[Gmail]/보낸편지함");
        assert_eq!(decode("[Gmail]/&1zTJwNG1-"), "[Gmail]/휴지통");
        assert_eq!(decode("&wqTTOA-"), "스팸");
        assert_eq!(decode("Tom &- Jerry"), "Tom & Jerry");
        assert_eq!(decode("INBOX"), "INBOX");
        // RFC 3501's own example.
        assert_eq!(
            decode("~peter/mail/&U,BTFw-/&ZeVnLIqe-"),
            "~peter/mail/台北/日本語"
        );
    }

    #[test]
    fn invalid_names_are_shown_as_sent() {
        for name in ["&", "&abc", "&!!-", "&A-", "Spam &&-"] {
            assert_eq!(decode(name), name);
        }
    }
}
