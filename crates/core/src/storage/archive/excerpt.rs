//! Plain-text excerpts of a notice's body for lists, search results and
//! recommendation snippets.
use std::borrow::Cow;

/// The school's CrossEditor writes images with `alt="external_image"` (or the
/// file name), and the parser keeps alts in `body_text`. Revision hashes cover
/// that text, so the leftovers are dropped only where an excerpt is shown
/// (#702), never in storage. Whole whitespace-separated tokens only; the
/// whitespace before a dropped run is kept, so line breaks survive.
pub(in crate::storage) fn without_image_placeholders(text: &str) -> Cow<'_, str> {
    if !text.split_whitespace().any(image_placeholder) {
        return Cow::Borrowed(text);
    }
    let lead = text.len() - text.trim_start().len();
    let mut out = String::from(&text[..lead]);
    let mut rest = &text[lead..];
    // The whitespace before the current token, and before a dropped run.
    let mut space = "";
    let mut dropped: Option<&str> = None;
    let mut kept = false;
    while !rest.is_empty() {
        let end = rest.find(char::is_whitespace).unwrap_or(rest.len());
        let (token, after) = rest.split_at(end);
        if image_placeholder(token) {
            dropped.get_or_insert(space);
        } else {
            let before = dropped.take().unwrap_or(space);
            if kept {
                out.push_str(before);
            }
            out.push_str(token);
            kept = true;
        }
        let gap = after.len() - after.trim_start().len();
        (space, rest) = after.split_at(gap);
    }
    if dropped.is_none() {
        out.push_str(space);
    }
    Cow::Owned(out)
}
/// `external_image` or an image file name such as `20261120171034423_KF60TXFT.png`.
fn image_placeholder(token: &str) -> bool {
    if token.eq_ignore_ascii_case("external_image") {
        return true;
    }
    token.rsplit_once('.').is_some_and(|(stem, extension)| {
        !stem.is_empty()
            && !stem.contains(['/', '\\'])
            && ["png", "jpg", "jpeg", "gif", "webp", "bmp"]
                .iter()
                .any(|known| extension.eq_ignore_ascii_case(known))
    })
}
/// About 240 characters of `text` around the first search term, without image
/// placeholders. `cut`: `text` is a prefix of a body that goes on.
pub(super) fn excerpt(text: &str, terms: &[&str], cut: bool) -> String {
    let text = without_image_placeholders(text);
    let folded = text.to_lowercase();
    let at = terms
        .iter()
        .filter_map(|term| folded.find(&term.to_lowercase()))
        .min()
        .unwrap_or(0);
    let index = folded[..at].chars().count().saturating_sub(48);
    let mut result: String = text.chars().skip(index).take(240).collect();
    if index > 0 {
        result.insert(0, '…');
    }
    if cut || text.chars().count() > index + 240 {
        result.push('…');
    }
    result
}
