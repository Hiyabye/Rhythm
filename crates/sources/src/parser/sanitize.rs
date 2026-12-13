//! The reader sanitizer every family runs a notice body through: an allow-list
//! of structural tags, links and images rewritten to inert references, bounded
//! in nodes and depth for any markup.
use super::*;

/// Returns the sanitized HTML, its normalized plain text and the images it
/// references, resolved against `base`.
pub fn sanitize(content: &str, base: &str) -> Result<(String, String, Vec<ResourceInput>), String> {
    let fragment = Html::parse_fragment(content);
    let mut html = String::new();
    let mut plain = String::new();
    let mut resources = Vec::new();
    let mut nodes = 0;
    render(
        fragment.root_element(),
        &mut html,
        &mut plain,
        &mut resources,
        base,
        0,
        &mut nodes,
    )?;
    Ok((html, normalize(&plain), resources))
}
/// True when the body holds one or more iframes and nothing else: only blank
/// text and textless layout wrappers (as in `<div class="iframe-wrapper">`).
pub(super) fn iframe_only(content: &str) -> bool {
    only_wrapped(content, |element| element.value().name() == "iframe")
}
/// A body that is only inline `data:` images (k2web poster notices), which the
/// sanitizer drops: nothing of it can be archived.
pub(super) fn data_images_only(content: &str) -> bool {
    only_wrapped(content, |element| {
        element.value().name() == "img"
            && element
                .value()
                .attr("src")
                .is_some_and(|src| src.trim_start().starts_with("data:"))
    })
}
/// Whether `content` holds at least one `leaf` element and otherwise only blank
/// text and textless `p`/`div`/`span`/`br` wrappers.
fn only_wrapped(content: &str, leaf: fn(ElementRef<'_>) -> bool) -> bool {
    fn walk(
        element: ElementRef<'_>,
        depth: usize,
        leaf: fn(ElementRef<'_>) -> bool,
        found: &mut bool,
    ) -> bool {
        depth <= MAX_DEPTH
            && element.children().all(|child| {
                if let Some(text) = child.value().as_text() {
                    text.trim().is_empty()
                } else if let Some(element) = ElementRef::wrap(child) {
                    if leaf(element) {
                        *found = true;
                        true
                    } else {
                        matches!(element.value().name(), "p" | "div" | "span" | "br")
                            && walk(element, depth + 1, leaf, found)
                    }
                } else {
                    true
                }
            })
    }
    let fragment = Html::parse_fragment(content);
    let mut found = false;
    walk(fragment.root_element(), 0, leaf, &mut found) && found
}

const MAX_NODES: usize = 50000;
/// Legacy editors nest tables far deeper than a reader needs (130 levels in one
/// computing-career notice). Below this depth a subtree keeps its text and
/// images but not its structure, so recursion stays bounded for any markup.
const MAX_DEPTH: usize = 64;
const BLOCKED: [&str; 17] = [
    "script", "style", "iframe", "object", "embed", "svg", "math", "form", "input", "button",
    "textarea", "select", "nav", "footer", "header", "template", "noscript",
];
const INLINE: [&str; 11] = [
    "span", "strong", "b", "em", "i", "u", "s", "sub", "sup", "code", "a",
];
/// The tags kept as they are (`a` is rewritten separately).
const ALLOWED: [&str; 36] = [
    "p",
    "div",
    "span",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "ul",
    "ol",
    "li",
    "table",
    "thead",
    "tbody",
    "tfoot",
    "tr",
    "th",
    "td",
    "caption",
    "strong",
    "b",
    "em",
    "i",
    "u",
    "s",
    "blockquote",
    "pre",
    "code",
    "br",
    "hr",
    "sub",
    "sup",
    "dl",
    "dt",
    "dd",
];
fn image(
    element: ElementRef<'_>,
    html: &mut String,
    plain: &mut String,
    resources: &mut Vec<ResourceInput>,
    base: &str,
) {
    if let Some(url) = element.value().attr("src").and_then(|v| safe_url(base, v)) {
        let alt = element.value().attr("alt").unwrap_or("");
        html.push_str(&format!(
            "<img data-resource-url=\"{}\" alt=\"{}\">",
            escape(url.as_str()),
            escape(alt)
        ));
        plain.push(' ');
        plain.push_str(alt);
        plain.push(' ');
        resources.push(ResourceInput {
            filename: filename(&url),
            url: url.into(),
            kind: "image".into(),
        });
    }
}
/// Renders a too-deep subtree iteratively as one block of text and images.
fn flatten(
    element: ElementRef<'_>,
    html: &mut String,
    plain: &mut String,
    resources: &mut Vec<ResourceInput>,
    base: &str,
    nodes: &mut usize,
) -> Result<(), String> {
    enum Item<'a> {
        Element(ElementRef<'a>),
        Text(&'a str),
        Break,
    }
    html.push_str("<div>");
    let mut stack = vec![Item::Element(element)];
    while let Some(item) = stack.pop() {
        match item {
            Item::Text(value) => {
                html.push_str(&escape(value));
                plain.push_str(value);
            }
            // Keep words from adjacent cells and paragraphs apart.
            Item::Break => {
                html.push(' ');
                plain.push(' ');
            }
            Item::Element(current) => {
                *nodes += 1;
                if *nodes > MAX_NODES {
                    return invalid();
                }
                let tag = current.value().name();
                if BLOCKED.contains(&tag) {
                    continue;
                }
                if tag == "img" {
                    image(current, html, plain, resources, base);
                    continue;
                }
                if !INLINE.contains(&tag) {
                    stack.push(Item::Break);
                }
                // Reverse so children are rendered in document order.
                let children = current.children().collect::<Vec<_>>();
                for child in children.into_iter().rev() {
                    if let Some(value) = child.value().as_text() {
                        stack.push(Item::Text(value));
                    } else if let Some(child) = ElementRef::wrap(child) {
                        stack.push(Item::Element(child));
                    }
                }
            }
        }
    }
    html.push_str("</div>");
    plain.push(' ');
    Ok(())
}
fn render(
    element: ElementRef<'_>,
    html: &mut String,
    plain: &mut String,
    resources: &mut Vec<ResourceInput>,
    base: &str,
    depth: usize,
    nodes: &mut usize,
) -> Result<(), String> {
    *nodes += 1;
    if *nodes > MAX_NODES {
        return invalid();
    }
    if depth > MAX_DEPTH {
        return flatten(element, html, plain, resources, base, nodes);
    }
    let tag = element.value().name();
    if BLOCKED.contains(&tag) {
        return Ok(());
    }
    if tag == "img" {
        image(element, html, plain, resources, base);
        return Ok(());
    }
    let allowed = ALLOWED.contains(&tag);
    let link = if tag == "a" {
        element.value().attr("href").and_then(|v| safe_url(base, v))
    } else {
        None
    };
    if let Some(url) = &link {
        html.push_str(&format!(
            "<a href=\"{}\" data-external=\"true\" rel=\"noreferrer noopener\">",
            escape(url.as_str())
        ));
    } else if allowed {
        html.push('<');
        html.push_str(tag);
        if ["td", "th"].contains(&tag) {
            for attr in ["rowspan", "colspan"] {
                if let Some(value) = element
                    .value()
                    .attr(attr)
                    .and_then(|v| v.parse::<u16>().ok())
                    .filter(|v| *v > 0 && *v <= 100)
                {
                    html.push_str(&format!(" {attr}=\"{value}\""));
                }
            }
        }
        html.push('>');
    }
    for child in element.children() {
        if let Some(value) = child.value().as_text() {
            html.push_str(&escape(value));
            plain.push_str(value);
        } else if let Some(child) = ElementRef::wrap(child) {
            render(child, html, plain, resources, base, depth + 1, nodes)?;
        }
    }
    if link.is_some() {
        html.push_str("</a>");
    } else if allowed && !["br", "hr"].contains(&tag) {
        html.push_str("</");
        html.push_str(tag);
        html.push('>');
    }
    if !INLINE.contains(&tag) {
        plain.push(' ');
    }
    Ok(())
}
