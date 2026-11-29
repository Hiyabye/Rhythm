//! The notice reader (#346), the GPUI counterpart of `DocumentReader.svelte`:
//! one stored revision drawn natively from core's document tree, with its
//! images from verified local bytes, its attachments listed for the file
//! manager (never opened) and links handed to the OS browser on a click.
//! Opening a feed notice fetches its body, then its files, from the school,
//! as the WebView reader does.

mod body;
mod format;
mod text;

use crate::{
    backend::Backend,
    clock::{self, ClockFormat},
    dialog,
    theme::{self, Palette},
};
use body::Body;
use format::{archive_error, archive_size, resource_status};
use gpui_kit::{
    base::Disableable as _,
    component::{
        button::{Button, ButtonVariants as _},
        StyledExt as _,
    },
    prelude::FluentBuilder as _,
    *,
};
use rhythm_core::{
    app::LocalImage,
    archive::{
        model::{DocumentDetail, ResourceRecord},
        reader::{Block, Document},
    },
};
use std::{
    cell::Cell,
    collections::{HashMap, HashSet},
    rc::Rc,
    sync::Arc,
    time::Duration,
};
use text::Colors;

actions!(reader, [CloseReader]);

const CONTEXT: &str = "NoticeReader";

/// Escape leaves the reader, as in the WebView.
pub(crate) fn init(cx: &mut App) {
    cx.bind_keys([KeyBinding::new("escape", CloseReader, Some(CONTEXT))]);
}

pub(crate) enum ReaderEvent {
    /// 목록으로 돌아가기 or Escape.
    Close,
    /// Read state, a fetched body or files changed what lists show.
    Changed,
}

impl EventEmitter<ReaderEvent> for NoticeReader {}

/// A decoded image and its size in image pixels, drawn at that size in
/// points (as the WebView draws CSS pixels) unless the page is narrower.
struct Picture {
    image: Arc<RenderImage>,
    width: f32,
    height: f32,
}

/// One fetch from the school (the body, or the files after it).
#[derive(Default)]
struct Fetch {
    requested: bool,
    busy: bool,
    error: Option<String>,
}

pub(crate) struct NoticeReader {
    id: i64,
    detail: Option<DocumentDetail>,
    document: Rc<Document>,
    pictures: HashMap<i64, Picture>,
    /// Local files found missing or damaged, kept until they read again or
    /// are shown in the file manager.
    file_errors: HashMap<i64, String>,
    /// Files whose 무결성 정보 (the SHA-256) is open.
    hashes_shown: HashSet<i64>,
    /// The extensions that are on, which decide whether this notice's source
    /// may fetch anything.
    enabled: Vec<&'static str>,
    clock: ClockFormat,
    loading: bool,
    error: Option<String>,
    feedback: Option<String>,
    body: Fetch,
    files: Fetch,
    /// The school's text differed from the feed's when the body came.
    revised: bool,
    /// A 다시 내려받기 job is running.
    retrying: bool,
    /// Drops the answers of loads that a newer one replaced.
    generation: u64,
    focus: FocusHandle,
    /// Takes focus on its first frame, so Escape reaches it.
    focused: bool,
}

impl NoticeReader {
    pub(crate) fn new(
        id: i64,
        revision: Option<i64>,
        enabled: Vec<&'static str>,
        clock: ClockFormat,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus = cx.focus_handle();
        cx.on_release(|this, cx| this.drop_pictures(cx)).detach();
        let mut this = Self {
            id,
            detail: None,
            document: Rc::default(),
            pictures: HashMap::new(),
            file_errors: HashMap::new(),
            hashes_shown: HashSet::new(),
            enabled,
            clock,
            loading: true,
            error: None,
            feedback: None,
            body: Fetch::default(),
            files: Fetch::default(),
            revised: false,
            retrying: false,
            generation: 0,
            focus,
            focused: false,
        };
        this.load(revision, true, false, cx);
        this
    }

    /// Follows the extension switches and the clock setting while open; a
    /// source turned on may now fetch what it could not.
    pub(crate) fn update_settings(
        &mut self,
        enabled: Vec<&'static str>,
        clock: ClockFormat,
        cx: &mut Context<Self>,
    ) {
        self.enabled = enabled;
        self.clock = clock;
        self.request_missing(cx);
        cx.notify();
    }

    fn drop_pictures(&mut self, cx: &mut App) {
        for (_, picture) in self.pictures.drain() {
            cx.drop_image(picture.image, None);
        }
    }

    /// Whether this notice's source extension is on, so it may fetch.
    fn source_on(&self) -> bool {
        let Some(detail) = &self.detail else {
            return false;
        };
        rhythm_core::archive::definitions()
            .iter()
            .find(|source| source.id == detail.item.source_id)
            .is_some_and(|source| {
                self.enabled
                    .contains(&rhythm_core::extensions::owner(&source.family))
            })
    }

    fn latest(&self) -> bool {
        self.detail.as_ref().is_some_and(|detail| {
            detail.revisions.first().map(|r| r.id) == Some(detail.revision_id)
        })
    }

    /// Reads a revision (`None` is the latest) with its images. `refresh`
    /// rereads the open one in place, keeping it on screen.
    fn load(
        &mut self,
        revision: Option<i64>,
        mark_read: bool,
        refresh: bool,
        cx: &mut Context<Self>,
    ) {
        self.generation += 1;
        let generation = self.generation;
        if !refresh {
            self.loading = true;
            self.detail = None;
            self.document = Rc::default();
            self.drop_pictures(cx);
        }
        self.error = None;
        let id = self.id;
        let task = cx.global::<Backend>().run(move |app| async move {
            let detail = app.archive().document(id, revision).await?;
            let document = Document::parse(&detail.body_html);
            let mut images = Vec::new();
            for resource in wanted_images(&document, &detail.resources) {
                images.push((resource, app.archive().local_image(resource).await));
            }
            Ok((detail, document, images))
        });
        let svg = cx.svg_renderer();
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let result = match result {
                Ok((detail, document, images)) => {
                    let decoded = cx
                        .background_spawn(async move {
                            images
                                .into_iter()
                                .map(|(id, image)| {
                                    (id, image.and_then(|image| decode(image, &svg)))
                                })
                                .collect::<Vec<_>>()
                        })
                        .await;
                    Ok((detail, document, decoded))
                }
                Err(error) => Err(error),
            };
            let _ = this.update(cx, |this, cx| {
                if generation != this.generation {
                    return;
                }
                this.loading = false;
                match result {
                    Ok((detail, document, decoded)) => {
                        this.show(detail, document, decoded, cx);
                        if mark_read {
                            this.mark_read(cx);
                        }
                        this.request_missing(cx);
                    }
                    Err(error) => this.error = Some(archive_error(&error)),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn show(
        &mut self,
        detail: DocumentDetail,
        document: Document,
        decoded: Vec<(i64, Result<Picture, String>)>,
        cx: &mut Context<Self>,
    ) {
        self.drop_pictures(cx);
        // A reload alone does not verify an attachment: keep the failures
        // seen until its bytes read again or it is shown again.
        self.file_errors
            .retain(|id, _| detail.resources.iter().any(|resource| resource.id == *id));
        for (id, picture) in decoded {
            match picture {
                Ok(picture) => {
                    self.file_errors.remove(&id);
                    self.pictures.insert(id, picture);
                }
                Err(error) => {
                    self.file_errors.insert(id, archive_error(&error));
                }
            }
        }
        self.detail = Some(detail);
        self.document = Rc::new(document);
    }

    /// A failed write never hides the notice.
    fn mark_read(&mut self, cx: &mut Context<Self>) {
        if self
            .detail
            .as_ref()
            .is_none_or(|detail| detail.item.is_read)
        {
            return;
        }
        let id = self.id;
        let task = cx
            .global::<Backend>()
            .run(move |app| async move { app.archive().set_state(id, Some(true), None).await });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(()) => {
                        if let Some(detail) = &mut this.detail {
                            detail.item.is_read = true;
                        }
                        // Lists refresh even when the reader has moved on.
                        cx.emit(ReaderEvent::Changed);
                    }
                    Err(error) => this.error = Some(archive_error(&error)),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Fetches the latest revision's body, or its files not yet tried, once
    /// each, while its source is on.
    fn request_missing(&mut self, cx: &mut Context<Self>) {
        let Some(detail) = &self.detail else {
            return;
        };
        if !self.latest() || detail.removed || !self.source_on() {
            return;
        }
        let summary_only = detail.summary_only;
        let pending = detail.resources.iter().any(|r| r.status == "pending");
        if summary_only && !self.body.requested {
            self.body.requested = true;
            self.fetch_body(cx);
        }
        if !summary_only && !self.files.requested && pending {
            self.files.requested = true;
            self.fetch_files(cx);
        }
    }

    fn revision(&self) -> Option<i64> {
        self.detail.as_ref().map(|detail| detail.revision_id)
    }

    fn fetch_body(&mut self, cx: &mut Context<Self>) {
        if self.body.busy {
            return;
        }
        self.body.busy = true;
        self.body.error = None;
        let id = self.id;
        let task = cx
            .global::<Backend>()
            .run(move |app| async move { app.archive().fetch_body(id).await });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                this.body.busy = false;
                match result {
                    Ok(revised) => {
                        this.revised = revised;
                        // Filled in place, so the open revision now holds it.
                        this.load(this.revision(), false, true, cx);
                        cx.emit(ReaderEvent::Changed);
                    }
                    Err(error) => this.body.error = Some(archive_error(&error)),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn fetch_files(&mut self, cx: &mut Context<Self>) {
        self.files.busy = true;
        self.files.error = None;
        let id = self.id;
        let task = cx
            .global::<Backend>()
            .run(move |app| async move { app.archive().fetch_resources(id).await });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                this.files.busy = false;
                if let Err(error) = result {
                    this.files.error = Some(archive_error(&error));
                }
                // Files finished before a failure are stored; show them.
                this.load(this.revision(), false, true, cx);
                cx.emit(ReaderEvent::Changed);
                cx.notify();
            });
        })
        .detach();
    }

    /// 다시 내려받기: a resource job, polled once a second until it ends.
    fn retry(&mut self, resource: i64, cx: &mut Context<Self>) {
        if !self.source_on() || self.retrying || self.files.busy {
            return;
        }
        self.error = None;
        let task = cx
            .global::<Backend>()
            .run(move |app| async move { app.archive().retry_resource(resource).await });
        cx.spawn(async move |this, cx| {
            let started = task.await;
            let running = this
                .update(cx, |this, cx| {
                    let running = match started {
                        Ok(status) => {
                            this.feedback = Some(status.message);
                            status.running
                        }
                        Err(error) => {
                            this.error = Some(archive_error(&error));
                            false
                        }
                    };
                    this.retrying = running;
                    if !running {
                        this.load(this.revision(), false, false, cx);
                    }
                    cx.notify();
                    running
                })
                .unwrap_or(false);
            if !running {
                return;
            }
            loop {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                let Ok(poll) = this.update(cx, |_, cx| {
                    cx.global::<Backend>()
                        .run(|app| async move { app.archive().status().await })
                }) else {
                    return;
                };
                let status = poll.await;
                let done = this.update(cx, |this, cx| match status {
                    Ok(status) if status.running => false,
                    Ok(status) => {
                        this.retrying = false;
                        this.feedback = Some(archive_error(&status.message));
                        this.load(this.revision(), false, false, cx);
                        cx.emit(ReaderEvent::Changed);
                        cx.notify();
                        true
                    }
                    Err(error) => {
                        this.retrying = false;
                        this.error = Some(archive_error(&error));
                        cx.notify();
                        true
                    }
                });
                if done.unwrap_or(true) {
                    return;
                }
            }
        })
        .detach();
    }

    fn reveal(&mut self, resource: i64, cx: &mut Context<Self>) {
        let task = dialog::reveal_resource(resource, cx);
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(()) => {
                        this.file_errors.remove(&resource);
                    }
                    Err(error) => {
                        this.file_errors.insert(resource, archive_error(&error));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn open_link(&mut self, url: &str, cx: &mut Context<Self>) {
        if let Err(error) = dialog::open_original(url, cx) {
            self.error = Some(archive_error(&error));
            cx.notify();
        }
    }
}

/// The downloaded resources the body shows as images, each once.
fn wanted_images(document: &Document, resources: &[ResourceRecord]) -> Vec<i64> {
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
        if let Some(resource) = image_resource(url, resources).filter(|r| r.status == "downloaded")
        {
            if !ids.contains(&resource.id) {
                ids.push(resource.id);
            }
        }
    }
    ids
}

/// The resource an image block names. Archives from v0.2.0 may hold an
/// inline image only as an attachment of the same URL; core checks the
/// bytes either way.
fn image_resource<'a>(url: &str, resources: &'a [ResourceRecord]) -> Option<&'a ResourceRecord> {
    resources
        .iter()
        .find(|r| r.kind == "image" && r.url == url)
        .or_else(|| resources.iter().find(|r| r.url == url))
}

fn decode(image: LocalImage, svg: &SvgRenderer) -> Result<Picture, String> {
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

const UNREADABLE: &str = "로컬 이미지 형식을 확인하지 못했습니다. 다시 내려받아 주세요.";

/// The status line under the header (`.archive-local-status`).
fn local_status(detail: &DocumentDetail, file_errors: &HashMap<i64, String>) -> String {
    if detail.summary_only {
        return "아직 공지 요약만 있습니다. 본문은 학교 사이트에서 가져와 이 기기에 보관합니다."
            .into();
    }
    let files = if detail
        .resources
        .iter()
        .any(|r| file_errors.contains_key(&r.id))
    {
        "일부 로컬 자료가 없거나 손상되었을 수 있습니다. 아래에서 확인하거나 다시 내려받아 주세요."
    } else if detail.resources.iter().all(|r| r.status == "downloaded") {
        "연결된 자료도 모두 저장되어 있습니다."
    } else {
        "일부 자료는 로컬에 없습니다. 아래에서 상태를 확인하세요."
    };
    if detail.body_html.is_empty() && detail.body_text.is_empty() {
        if detail.resources.is_empty() {
            "본문은 지원되지 않아 로컬에 보관되지 않았습니다.".into()
        } else {
            format!("본문은 지원되지 않아 로컬에 보관되지 않았습니다. {files}")
        }
    } else {
        format!("본문은 로컬에 보관되어 있습니다. {files}")
    }
}

impl Focusable for NoticeReader {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl NoticeReader {
    fn note(palette: &Palette, children: impl IntoElement) -> Div {
        // `.reader-trash`
        div()
            .w_full()
            .my(px(10.))
            .px(px(14.))
            .py(px(10.))
            .rounded(theme::radius::PANEL)
            .bg(palette.soft)
            .text_size(px(12.))
            .child(children)
    }

    fn header(&self, detail: &DocumentDetail, cx: &mut Context<Self>) -> Div {
        let palette = theme::palette(cx);
        let meta = [
            Some(clock::archive_date(Some(&detail.item.published_at), None)),
            detail.item.author.clone(),
            detail.item.category.clone(),
        ];
        let url = detail.canonical_url.clone();
        div()
            .v_flex()
            .w_full()
            .mt(px(12.))
            .mb(px(28.))
            .pb(px(25.))
            .border_b_1()
            .border_color(palette.line)
            .child(
                div()
                    .text_size(px(11.))
                    .text_color(palette.secondary)
                    .child(detail.item.source_name.clone()),
            )
            .child(
                div()
                    .my(px(12.))
                    .text_size(px(25.))
                    .font_weight(crate::fonts::weight(600))
                    .line_height(relative(1.6))
                    .child(detail.item.title.clone()),
            )
            .when(detail.removed, |this| {
                this.child(Self::note(
                    palette,
                    "원문 삭제됨 · 학교 사이트에서 삭제된 공지입니다. 저장해 둔 내용은 이 기기에 남아 있습니다.",
                ))
            })
            .when(self.revised, |this| {
                this.child(Self::note(
                    palette,
                    "원문이 수정됨 · 학교 사이트의 본문이 받아 둔 요약과 달라서 현재 본문을 보관했습니다.",
                ))
            })
            .child(
                div()
                    .h_flex()
                    .flex_wrap()
                    .gap_x(px(10.))
                    .text_size(px(12.))
                    .text_color(palette.secondary)
                    .children(meta.into_iter().flatten()),
            )
            .child(
                div().h_flex().flex_wrap().gap(px(12.)).mt(px(24.)).mb(px(18.)).child(
                    Button::new("reader-original")
                        .link()
                        .label("학교 원문 열기 ↗")
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.open_link(&url, cx)
                        })),
                ),
            )
            .child(
                div()
                    .text_size(px(13.))
                    .line_height(relative(1.9))
                    .text_color(palette.secondary)
                    .child(local_status(detail, &self.file_errors)),
            )
    }

    fn body(&self, detail: &DocumentDetail, cx: &mut Context<Self>) -> AnyElement {
        let palette = theme::palette(cx);
        if detail.summary_only {
            let enabled = self.source_on();
            let state: AnyElement = if self.body.busy {
                status(palette, "학교 사이트에서 본문을 가져오는 중입니다…").into_any_element()
            } else if let Some(error) = &self.body.error {
                div()
                    .v_flex()
                    .items_start()
                    .gap_2()
                    .child(danger(
                        palette,
                        format!("본문을 가져오지 못했습니다. {error}"),
                    ))
                    .child(
                        Button::new("reader-body-retry")
                            .label("다시 시도")
                            .on_click(
                                cx.listener(|this, _: &ClickEvent, _, cx| this.fetch_body(cx)),
                            ),
                    )
                    .into_any_element()
            } else if !self.latest() {
                footnote(palette, "이 버전은 공지 요약만 보관되어 있습니다.").into_any_element()
            } else if detail.removed {
                footnote(
                    palette,
                    "학교 사이트에서 삭제되어 본문을 가져올 수 없습니다.",
                )
                .into_any_element()
            } else if !enabled {
                footnote(
                    palette,
                    "본문을 받으려면 설정 → 확장 기능에서 이 공지의 정보원을 켜 주세요.",
                )
                .into_any_element()
            } else {
                div().into_any_element()
            };
            return div()
                .v_flex()
                .gap_2()
                .when(!detail.body_text.is_empty(), |this| {
                    this.child(self.plain(&format!("요약 · {}", detail.body_text), cx))
                })
                .child(state)
                .into_any_element();
        }
        if detail.body_html.is_empty() && detail.body_text.is_empty() {
            return div()
                .text_size(px(14.))
                .child("본문 미지원 · 이 공지의 본문은 로컬에 보관되지 않았습니다. 학교 원문을 열어 확인해 주세요.")
                .into_any_element();
        }
        if self.document.blocks.is_empty() {
            return self.plain(&detail.body_text, cx).into_any_element();
        }
        let resources = &detail.resources;
        let image = |url: &str, alt: &str| self.image(url, alt, resources, palette);
        let body = Body {
            palette,
            colors: colors(palette),
            on_link: self.link_handler(cx),
            image: &image,
            order: Cell::new(0),
        };
        div()
            .w_full()
            .text_size(px(14.))
            .line_height(px(28.))
            .child(body.blocks(&self.document.blocks, 0))
            .into_any_element()
    }

    /// Text without HTML (a feed excerpt, or a PDF notice's text), with its
    /// line breaks.
    fn plain(&self, text: &str, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = theme::palette(cx);
        let inline = rhythm_core::archive::reader::Inline {
            text: text.to_owned(),
            runs: Vec::new(),
        };
        div()
            .w_full()
            .text_size(px(14.))
            .line_height(px(28.))
            .child(text::RichText::new(
                "reader-plain",
                text::Display::of(&inline),
                0,
                colors(palette),
                self.link_handler(cx),
            ))
    }

    fn link_handler(&self, cx: &mut Context<Self>) -> text::OnLink {
        let reader = cx.entity().downgrade();
        Rc::new(move |url, _, cx| {
            let url = url.to_owned();
            let _ = reader.update(cx, |this, cx| this.open_link(&url, cx));
        })
    }

    fn image(
        &self,
        url: &str,
        alt: &str,
        resources: &[ResourceRecord],
        palette: &Palette,
    ) -> AnyElement {
        let resource = image_resource(url, resources);
        // GPUI's image takes no text alternative yet (#352).
        if let Some(picture) = resource.and_then(|r| self.pictures.get(&r.id)) {
            return div()
                .w(px(picture.width))
                .max_w_full()
                .aspect_ratio(picture.width / picture.height)
                .my(px(6.))
                .child(img(ImageSource::Render(picture.image.clone())).size_full())
                .into_any_element();
        }
        let name = if !alt.is_empty() {
            alt
        } else {
            resource
                .map(|r| r.filename.as_str())
                .filter(|name| !name.is_empty())
                .unwrap_or("로컬 파일 없음")
        };
        div()
            .p(px(14.))
            .border_1()
            .border_dashed()
            .border_color(palette.line)
            .text_color(palette.secondary)
            .text_size(px(12.))
            .line_height(relative(1.6))
            .child(format!("[이미지: {name} · 첨부 자료에서 상태 확인]"))
            .into_any_element()
    }

    fn resources(&self, detail: &DocumentDetail, cx: &mut Context<Self>) -> Div {
        let palette = theme::palette(cx);
        let enabled = self.source_on();
        let rows = detail.resources.iter().map(|resource| {
            let id = resource.id;
            let name = if !resource.filename.is_empty() {
                resource.filename.clone()
            } else if resource.kind == "image" {
                "본문 이미지".into()
            } else {
                "첨부 파일".into()
            };
            let local_error = self.file_errors.get(&id);
            let state = if local_error.is_some() {
                "로컬 자료 확인 필요"
            } else {
                resource_status(&resource.status)
            };
            let mut line = format!("{state} · {}", archive_size(resource.bytes));
            if let Some(mime) = &resource.mime {
                line.push_str(&format!(" · {mime}"));
            }
            let error = local_error.cloned().or_else(|| resource.error.clone());
            div()
                .h_flex()
                .justify_between()
                .items_start()
                .gap(px(20.))
                .py(px(18.))
                .border_b_1()
                .border_color(palette.line)
                .child(
                    div()
                        .v_flex()
                        .items_start()
                        .min_w_0()
                        .gap(px(7.))
                        .child(div().text_size(px(12.)).child(name.clone()))
                        .child(
                            div()
                                .text_size(px(11.))
                                .text_color(palette.secondary)
                                .child(line),
                        )
                        .when_some(error, |this, error| {
                            this.child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(palette.danger)
                                    .child(error),
                            )
                        })
                        // Folded like the WebView's `<details>`.
                        .when_some(resource.sha256.clone(), |this, sha| {
                            let shown = self.hashes_shown.contains(&id);
                            this.child(
                                Button::new(("reader-hash", id as usize))
                                    .text()
                                    .text_size(px(11.))
                                    .text_color(palette.secondary)
                                    .label(if shown {
                                        "▾ 무결성 정보"
                                    } else {
                                        "▸ 무결성 정보"
                                    })
                                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                        if !this.hashes_shown.remove(&id) {
                                            this.hashes_shown.insert(id);
                                        }
                                        cx.notify();
                                    })),
                            )
                            .when(shown, |this| {
                                this.child(
                                    div()
                                        .text_size(px(11.))
                                        .text_color(palette.secondary)
                                        .child(format!("SHA-256 {sha}")),
                                )
                            })
                        }),
                )
                .child(
                    div()
                        .h_flex()
                        .flex_shrink_0()
                        .gap_2()
                        .when(resource.status == "downloaded", |this| {
                            this.child(
                                Button::new(("reader-reveal", id as usize))
                                    .link()
                                    .label(if local_error.is_some() {
                                        "로컬 파일 다시 확인"
                                    } else {
                                        "저장 폴더에서 보기"
                                    })
                                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                        this.reveal(id, cx)
                                    })),
                            )
                        })
                        .child(
                            Button::new(("reader-retry", id as usize))
                                .link()
                                .label(if self.retrying {
                                    "자료 다운로드 중…"
                                } else {
                                    "다시 내려받기"
                                })
                                .accessibility_label(format!("{name} 다시 내려받기"))
                                .disabled(!enabled || self.retrying || self.files.busy)
                                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                    this.retry(id, cx)
                                })),
                        ),
                )
        });
        div()
            .v_flex()
            .w_full()
            .mt(px(45.))
            .pt(px(25.))
            .border_t_1()
            .border_color(palette.line)
            .child(
                div()
                    .h_flex()
                    .gap_2()
                    .text_size(px(15.))
                    .font_weight(crate::fonts::weight(600))
                    .child("첨부 자료 및 이미지")
                    .child(
                        div()
                            .text_color(palette.muted)
                            .child(detail.resources.len().to_string()),
                    ),
            )
            .child(footnote(
                palette,
                "저장된 파일은 폴더에서 직접 확인할 수 있습니다. 파일은 자동으로 실행되지 않습니다.",
            ))
            .when(self.files.busy, |this| {
                this.child(status(
                    palette,
                    "학교 사이트에서 이미지와 첨부 파일을 내려받는 중입니다…",
                ))
            })
            .when_some(self.files.error.clone().filter(|_| !self.files.busy), |this, error| {
                this.child(danger(palette, format!("자료를 내려받지 못했습니다. {error}")))
            })
            .children(rows)
            .when(!enabled, |this| {
                this.child(footnote(
                    palette,
                    "자료를 추가로 받으려면 설정 → 확장 기능에서 이 공지의 정보원을 켜 주세요.",
                ))
            })
    }

    fn footer(&self, detail: &DocumentDetail, cx: &App) -> Div {
        let palette = theme::palette(cx);
        let kept = detail
            .revisions
            .iter()
            .find(|revision| revision.id == detail.revision_id)
            .map(|revision| revision.collected_at.as_str());
        div()
            .v_flex()
            .gap(px(6.))
            .mt(px(28.))
            .text_size(px(11.))
            .text_color(palette.secondary)
            .child(format!(
                "처음 수집: {}",
                clock::archive_date(Some(&detail.item.collected_at), Some(self.clock))
            ))
            .child(format!(
                "이 버전 보관: {}",
                clock::archive_date(kept, Some(self.clock))
            ))
    }
}

fn colors(palette: &Palette) -> Colors {
    Colors {
        link: palette.accent.into(),
        code_bg: palette.soft.into(),
        selection: palette.soft.into(),
    }
}

fn status(palette: &Palette, text: &'static str) -> Div {
    div()
        .pb(px(25.))
        .text_size(px(12.))
        .text_color(palette.secondary)
        .child(text)
}

fn danger(palette: &Palette, text: String) -> Div {
    div()
        .py(px(10.))
        .text_size(px(12.))
        .line_height(relative(1.8))
        .text_color(palette.danger)
        .child(text)
}

fn footnote(palette: &Palette, text: &'static str) -> Div {
    div()
        .mt(px(12.))
        .text_size(px(11.5))
        .line_height(relative(1.7))
        .text_color(palette.muted)
        .child(text)
}

impl Render for NoticeReader {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.focused {
            self.focused = true;
            window.focus(&self.focus, cx);
        }
        let palette = theme::palette(cx);
        let detail = self.detail.clone();
        div()
            .key_context(CONTEXT)
            .track_focus(&self.focus)
            .on_action(cx.listener(|_, _: &CloseReader, _, cx| cx.emit(ReaderEvent::Close)))
            .v_flex()
            .w_full()
            .child(
                div()
                    .h_flex()
                    .mb(px(10.))
                    .child(
                        Button::new("reader-back")
                            .link()
                            .label("← 목록으로 돌아가기")
                            .on_click(
                                cx.listener(|_, _: &ClickEvent, _, cx| cx.emit(ReaderEvent::Close)),
                            ),
                    )
                    .child(
                        div()
                            .ml(px(15.))
                            .text_size(px(11.))
                            .text_color(palette.muted)
                            .child("Esc"),
                    ),
            )
            .when_some(self.error.clone(), |this, error| {
                this.child(danger(palette, error))
            })
            .when_some(self.feedback.clone(), |this, feedback| {
                this.child(
                    div()
                        .my(px(8.))
                        .text_size(px(12.))
                        .text_color(palette.secondary)
                        .child(feedback),
                )
            })
            .when(self.loading, |this| {
                this.child(status(palette, "로컬 공지를 불러오는 중입니다…"))
            })
            .when_some(detail, |this, detail| {
                this.child(self.header(&detail, cx))
                    .child(self.body(&detail, cx))
                    .when(!detail.resources.is_empty(), |this| {
                        this.child(self.resources(&detail, cx))
                    })
                    .child(self.footer(&detail, cx))
            })
    }
}
