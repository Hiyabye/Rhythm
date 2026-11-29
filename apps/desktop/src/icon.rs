//! The app's own icons, from the paths in `src/lib/Icon.svelte` (24-unit
//! grid, 1.6 stroke, round caps and joins), added as pages use them. They
//! are drawn as raw SVG data, so no asset source is needed; the color comes
//! from the element's text color.

use gpui_kit::component::Icon;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Name {
    Inbox,
    Search,
    Bookmark,
    Opportunities,
    Arrow,
    Info,
    Trash,
}

impl Name {
    fn path(self) -> &'static str {
        match self {
            Self::Inbox => "M4 4h16v16H4V4Zm0 10h5l1 3h4l1-3h5",
            Self::Search => "m21 21-5-5M18 10a8 8 0 1 1-16 0 8 8 0 0 1 16 0Z",
            Self::Bookmark => "M6 3h12v18l-6-4-6 4V3Z",
            Self::Opportunities => "M5 21V4m0 0h12l-2.5 4.5L17 13H5",
            Self::Arrow => "M4 12h16m-6-6 6 6-6 6",
            Self::Info => "M12 11v6m0-10v.1M22 12a10 10 0 1 1-20 0 10 10 0 0 1 20 0Z",
            Self::Trash => "M4 7h16M10 7V4h4v3m-8 0 1 13h10l1-13M10 11v6m4-6v6",
        }
    }
}

pub(crate) fn icon(name: Name) -> Icon {
    let svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="black" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round"><path d="{}"/></svg>"#,
        name.path()
    );
    Icon::default().data(svg.as_bytes())
}
