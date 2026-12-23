//! The body's images: which downloaded resources it shows, and decoding
//! their verified local bytes.

use crate::a11y;
use gpui_kit::{prelude::FluentBuilder as _, *};
use rhythm_core::{
    app::LocalImage,
    archive::{
        model::ResourceRecord,
        reader::{Block, Document},
    },
};
use std::sync::Arc;

/// A decoded image and its size in image pixels, drawn at that size in
/// points unless the page is narrower.
pub(super) struct Picture {
    pub(super) image: Arc<RenderImage>,
    pub(super) width: f32,
    pub(super) height: f32,
}

/// The downloaded resources the body shows as images, each once.
pub(super) fn inline_images(document: &Document, resources: &[ResourceRecord]) -> Vec<i64> {
    fn urls<'a>(blocks: &'a [Block], out: &mut Vec<&'a str>) {
        for block in blocks {
            match block {
                Block::Image { url, .. } => out.push(url),
                Block::List { items, .. } => items.iter().for_each(|item| urls(item, out)),
                Block::Table(table) => table.cells.iter().for_each(|cell| urls(&cell.blocks, out)),
                Block::Quote(blocks) | Block::Indent(blocks) => urls(blocks, out),
                _ => {}
            }
        }
    }
    let mut found = Vec::new();
    urls(&document.blocks, &mut found);
    let mut ids = Vec::new();
    for url in found {
        if let Some(resource) = image_resource(url, resources) {
            if !ids.contains(&resource.id) {
                ids.push(resource.id);
            }
        }
    }
    ids
}

pub(super) fn wanted_images(document: &Document, resources: &[ResourceRecord]) -> Vec<i64> {
    inline_images(document, resources)
        .into_iter()
        .filter(|id| {
            resources
                .iter()
                .any(|resource| resource.id == *id && resource.status == "downloaded")
        })
        .collect()
}

pub(super) fn inline_image_node(order: u64, alt: &str) -> a11y::Node {
    div()
        .id(("reader-image", order as usize))
        .test_support()
        .when(!alt.is_empty(), |image| {
            image.role(Role::Image).aria_label(alt.to_owned())
        })
}

/// The resource an image block names. Archives from v0.2.0 may hold an
/// inline image only as an attachment of the same URL; core checks the
/// bytes either way.
pub(super) fn image_resource<'a>(
    url: &str,
    resources: &'a [ResourceRecord],
) -> Option<&'a ResourceRecord> {
    resources
        .iter()
        .find(|r| r.kind == "image" && r.url == url)
        .or_else(|| resources.iter().find(|r| r.url == url))
}

pub(super) fn decode(image: LocalImage, svg: &SvgRenderer) -> Result<Picture, String> {
    let format = match image.mime {
        "image/png" => ImageFormat::Png,
        "image/jpeg" => ImageFormat::Jpeg,
        "image/gif" => ImageFormat::Gif,
        "image/webp" => ImageFormat::Webp,
        _ => return Err(UNREADABLE.into()),
    };
    let image = Image::from_bytes(format, image.bytes)
        .to_image_data(svg.clone())
        .map_err(|_| UNREADABLE.to_owned())?;
    let size = image.size(0);
    if size.width.0 <= 0 || size.height.0 <= 0 {
        return Err(UNREADABLE.into());
    }
    Ok(Picture {
        width: size.width.0 as f32,
        height: size.height.0 as f32,
        image,
    })
}

const UNREADABLE: &str = "이미지 형식을 확인하지 못했습니다. 다시 내려받아 주세요.";

#[cfg(test)]
mod tests {
    use super::inline_image_node;
    use gpui_kit::{accesskit, Element, Role};

    #[test]
    fn inline_image_uses_its_alt_as_its_name() {
        let image = inline_image_node(0, "행사 포스터");
        assert_eq!(image.a11y_role(), Some(Role::Image));
        let mut node = accesskit::Node::new(Role::Image);
        image.write_a11y_info(&mut node);
        assert_eq!(node.label(), Some("행사 포스터"));
    }

    #[test]
    fn inline_image_with_empty_alt_is_decorative() {
        let image = inline_image_node(0, "");
        assert_eq!(image.a11y_role(), None);
    }
}
