//! The app draws its icons from raw SVG paths on a 24-unit grid, with a
//! 1.6-unit stroke and rounded caps and joins. Each icon uses the element's
//! text color.

use crate::theme::radius;
use gpui_kit::{
    component::{Icon, StyledExt as _},
    div, px, IntoElement, ParentElement, Rgba, Styled,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Name {
    Today,
    Tasks,
    Calendar,
    /// 디데이: an hourglass.
    Dday,
    Boards,
    Meals,
    Settings,
    Extensions,
    Inbox,
    Search,
    /// The clear (✕) control inside a field.
    Close,
    Bookmark,
    Opportunities,
    Mail,
    /// A file attached to a mail.
    Attachment,
    /// A move inside the app (→).
    Arrow,
    /// Back to where the user came from (←), the readers' way to their list.
    Back,
    /// A control that leaves the app for the browser or the file manager (↗).
    External,
    Bell,
    Plus,
    Info,
    Trash,
    Check,
    Moon,
    Monitor,
    Person,
    Cpu,
    Database,
    Refresh,
    Terminal,
    Warning,
    /// The disclosure marker for collapsible sections.
    DisclosureClosed,
    /// 일반 settings: two sliders.
    Sliders,
    /// 사이버캠퍼스: a mortarboard.
    Campus,
    /// 열람실: a chair.
    Seat,
}

impl Name {
    fn path(self) -> &'static str {
        match self {
            Self::Today => "M12 3v2m0 14v2M3 12h2m14 0h2M5.6 5.6 7 7m10 10 1.4 1.4M5.6 18.4 7 17M17 7l1.4-1.4M16 12a4 4 0 1 1-8 0 4 4 0 0 1 8 0Z",
            Self::Tasks => "M9 6h11M9 12h11M9 18h11M4 5.5l1 1 2-2M4 11.5l1 1 2-2M4 17.5l1 1 2-2",
            Self::Calendar => "M4 6h16v14H4V6Zm0 4h16M8 3v4m8-4v4",
            Self::Dday => "M6 3h12M6 21h12M7 3c0 4 5 5 5 9s-5 5-5 9m10-18c0 4-5 5-5 9s5 5 5 9",
            Self::Boards => "M4 4h7v7H4V4Zm9 0h7v7h-7V4ZM4 13h7v7H4v-7Zm9 0h7v7h-7v-7Z",
            Self::Meals => "M3 11h18a9 9 0 0 1-18 0Zm5-4c0-1.5 1-2 1-3.5M12 7c0-1.5 1-2 1-3.5M16 7c0-1.5 1-2 1-3.5",
            Self::Settings => "M12 8a4 4 0 1 1 0 8 4 4 0 0 1 0-8Zm-3-5h6l1 3 3 1 2 5-2 5-3 1-1 3H9l-1-3-3-1-2-5 2-5 3-1 1-3Z",
            Self::Extensions => "M4 7h4a2 2 0 1 1 4 0h4v4a2 2 0 1 1 0 4v4h-4a2 2 0 1 0-4 0H4v-4a2 2 0 1 0 0-4V7Z",
            Self::Inbox => "M4 4h16v16H4V4Zm0 10h5l1 3h4l1-3h5",
            Self::Search => "m21 21-5-5M18 10a8 8 0 1 1-16 0 8 8 0 0 1 16 0Z",
            Self::Close => "M6 6l12 12M18 6 6 18",
            Self::Bookmark => "M6 3h12v18l-6-4-6 4V3Z",
            Self::Opportunities => "M5 21V4m0 0h12l-2.5 4.5L17 13H5",
            Self::Mail => "M3 5h18v14H3V5Zm0 1 9 7 9-7",
            Self::Attachment => "m20 11-8.5 8.5a5 5 0 0 1-7-7L13 4a3.3 3.3 0 0 1 4.7 4.7l-8.5 8.5a1.7 1.7 0 0 1-2.4-2.4L14.5 7",
            Self::Arrow => "M4 12h16m-6-6 6 6-6 6",
            Self::Back => "M20 12H4m6-6-6 6 6 6",
            Self::External => "M7 17 17 7M9 7h8v8",
            Self::Bell => "M6 16v-5a6 6 0 0 1 12 0v5l2 2H4l2-2Zm4 4h4",
            Self::Plus => "M12 5v14M5 12h14",
            Self::Info => "M12 11v6m0-10v.1M22 12a10 10 0 1 1-20 0 10 10 0 0 1 20 0Z",
            Self::Trash => "M4 7h16M10 7V4h4v3m-8 0 1 13h10l1-13M10 11v6m4-6v6",
            Self::Check => "m5 12 4 4L19 6",
            Self::Moon => "M20 14a8 8 0 0 1-10-10 9 9 0 1 0 10 10Z",
            Self::Monitor => "M3 3h18v13H3V3Zm5 18h8m-4-5v5",
            Self::Person => "M12 12a4 4 0 1 0 0-8 4 4 0 0 0 0 8Zm-7 9a7 7 0 0 1 14 0",
            Self::Cpu => "M6 6h12v12H6V6Zm3 3h6v6H9V9ZM9 2v4m6-4v4M9 18v4m6-4v4M2 9h4m-4 6h4m12-6h4m-4 6h4",
            Self::Database => "M4 6c0-1.7 3.6-3 8-3s8 1.3 8 3-3.6 3-8 3-8-1.3-8-3Zm0 0v12c0 1.7 3.6 3 8 3s8-1.3 8-3V6M4 12c0 1.7 3.6 3 8 3s8-1.3 8-3",
            Self::Refresh => "M20 7v5h-5M4 17v-5h5M6 6a8 8 0 0 1 14 6M4 12a8 8 0 0 0 14 6",
            Self::Terminal => "M3 4h18v16H3V4Zm4 5 3 3-3 3m5 0h5",
            Self::Warning => "M12 4 2.5 20h19L12 4Zm0 6v4.5m0 3v.1",
            Self::DisclosureClosed => "m9 6 6 6-6 6",
            Self::Sliders => "M4 7h10m4 0h2M14 7a2 2 0 1 0 4 0 2 2 0 1 0-4 0M4 17h2m4 0h10M6 17a2 2 0 1 0 4 0 2 2 0 1 0-4 0",
            Self::Campus => "M2 9l10-5 10 5-10 5L2 9Zm4 2v5c0 1.5 2.7 3 6 3s6-1.5 6-3v-5m4-2v6",
            Self::Seat => "M7 4h10v8H7V4Zm-2 8h14v3H5v-3Zm2 3v5m10-5v5",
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

/// The decorative Beat mark (`.beat`): four bars of 7, 15, 11 and 6 px.
pub(crate) fn beat(color: Rgba) -> impl IntoElement {
    div()
        .h_flex()
        .items_center()
        .gap(px(2.))
        .h(px(16.))
        .flex_shrink_0()
        .children(
            [7., 15., 11., 6.]
                .map(|height| div().w(px(3.)).h(px(height)).rounded(radius::BAR).bg(color)),
        )
}
