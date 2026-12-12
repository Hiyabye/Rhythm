//! AI (#351) has 공지 분류 (the embedding
//! model's state, its download with 중단, its install, the 새 공지 자동 분류
//! switch, removal and 분류 다시 시도), 더 이상 제공하지 않는 모델 (retired
//! models still installed) and 고급 (this device and the model folder).
//!
//! An [`AiPane`] reads `App::ai().snapshot()` when it is made and then every
//! second while it lives. The
//! window drops it when the pane closes, which ends the poll. The save
//! notices go to the window ([`PaneEvent::Notice`]). A model download starts
//! only from the 분류 모델 설치 button.

use super::widgets::{disclosure, error_line, footnote, group_title, Group, Hint, Row};
use crate::a11y::RevealExt as _;
use crate::theme::text::Tabular as _;
use crate::{
    a11y,
    archive::count,
    backend::Backend,
    dialog, fonts,
    motion::{self, Enter, EnterExt as _},
    progress::Progress,
    reader::{archive_error, archive_size},
    theme::{self, radius, Palette},
};
use gpui_kit::{
    base::Disableable as _,
    component::{
        button::{Button, ButtonVariants as _},
        switch::Switch,
        Sizable as _, StyledExt as _,
    },
    prelude::FluentBuilder as _,
    *,
};
use rhythm_core::{
    app::AiSnapshot,
    intelligence::{
        classification,
        models::{CatalogEntry, Hardware},
    },
    storage::intelligence::AiModel,
};
use std::time::Duration;

const LOADING: &str = "모델 정보를 불러오는 중입니다…";
const NO_MODEL: &str = "분류 모델을 제공하지 않는 빌드입니다.";
const CLASSIFICATION_HINT: &str = "사이버캠퍼스 공지처럼 피드에 없는 공지를 11개 분류로 나누고, 뜻으로 찾는 검색에 씁니다. 학교 게시판 공지는 서버가 미리 분류하므로 모델이 없어도 됩니다.";
const AUTO_HINT: &str = "1분 넘게 할 일이 없으면 모델이 메모리에서 내려갑니다.";
const FOLDER_HINT: &str = "새로 설치하는 모델에만 적용됩니다. 이미 설치한 모델은 옮기지 않고, 중단한 다운로드는 원래 폴더에서 이어받습니다.";
const REMOTE_FOOTNOTE: &str =
    "AI 요약과 원격 AI는 더 이상 제공하지 않습니다. 원격 분류를 쓰던 경우 분류 모델을 설치하세요.";
const RETIRED_DETAIL: &str = "더 이상 쓰지 않는 모델입니다. 공간을 비우려면 삭제하세요.";
const KEEP_FILES_NOTE: &str = "폴더에 접근할 수 없으면 파일은 두고 목록에서만 제거하세요.";

const INSTALL_STARTED: &str = "분류 모델을 내려받기 시작했습니다.";
const DOWNLOAD_CANCELLED: &str = "다운로드를 중단했습니다. 나중에 이어받을 수 있습니다.";
const FOLDER_CHANGED: &str = "설치 폴더를 바꿨습니다. 기존 모델은 옮기지 않습니다.";
const FOLDER_RESET: &str = "설치 폴더를 기본 위치로 되돌렸습니다.";
const CLASSIFICATION_RETRIED: &str = "분류를 다시 준비했습니다.";

const POLL: Duration = Duration::from_secs(1);

/// A model's status; an unknown status shows as it is.
fn model_status(status: &str) -> &str {
    match status {
        "pending" => "다운로드 대기",
        "downloading" => "내려받는 중",
        "verifying" => "파일 확인 중",
        "installed" => "설치됨",
        "failed" => "설치 실패",
        "cancelled" => "중단됨 · 이어받기 가능",
        "missing" => "파일 확인 필요",
        other => other,
    }
}

/// The classification job's state; an unknown state shows as it is.
fn classification_label(state: &str) -> &str {
    match state {
        "idle" => "대기 중",
        "classifying" => "공지를 분류하는 중",
        "waiting" => "분류할 공지를 기다리는 중",
        "disabled" => "꺼짐",
        "failed" => "분류 모델을 확인하지 못했습니다",
        other => other,
    }
}

/// The offered classification model.
fn embedding_entry(catalog: &[CatalogEntry]) -> Option<&CatalogEntry> {
    catalog.iter().find(|entry| entry.kind == "embedding")
}

/// The installed or installing classification model:
/// the chosen one, else any embedding model.
fn embedding_model<'a>(models: &'a [AiModel], preferred: Option<&str>) -> Option<&'a AiModel> {
    let embedding = |model: &&AiModel| model.kind == "embedding";
    models
        .iter()
        .filter(embedding)
        .find(|model| Some(model.id.as_str()) == preferred)
        .or_else(|| models.iter().find(embedding))
}

/// Summary models are no longer offered (#226); installed copies stay until
/// the user removes them.
fn retired_models(models: &[AiModel]) -> Vec<&AiModel> {
    models
        .iter()
        .filter(|model| model.kind != "embedding")
        .collect()
}

/// The model row's state line, with this run's count once there is one.
fn status_detail(
    model: Option<&AiModel>,
    classification_enabled: bool,
    classification: &classification::Status,
) -> String {
    let state = match model {
        Some(model) if model.status == "installed" => {
            if classification_enabled {
                classification_label(classification.state)
            } else {
                "꺼짐"
            }
        }
        Some(model) => model_status(&model.status),
        None => "설치하지 않음",
    };
    if classification.processed > 0 {
        format!(
            "{state} · 이번 실행에서 {}건",
            count(classification.processed)
        )
    } else {
        state.to_owned()
    }
}

/// What the model row shows under its state line.
#[derive(Debug, PartialEq, Eq)]
enum Variant {
    Installed,
    Downloading,
    Verifying,
    /// 분류 모델 설치, or 다시 설치 over an existing model row.
    Offer {
        reinstall: bool,
    },
    Nothing,
}

fn variant(model: Option<&AiModel>, entry: Option<&CatalogEntry>) -> Variant {
    match model.map(|model| model.status.as_str()) {
        Some("installed") => Variant::Installed,
        Some("pending" | "downloading") => Variant::Downloading,
        Some("verifying") => Variant::Verifying,
        _ if entry.is_some() => Variant::Offer {
            reinstall: model.is_some(),
        },
        _ => Variant::Nothing,
    }
}

/// An installed model's size and where it came from.
fn installed_line(model: &AiModel, entry: Option<&CatalogEntry>) -> String {
    let bytes = match model.bytes {
        0 => entry.map_or(0, |entry| entry.bytes),
        bytes => bytes,
    };
    let origin = entry.map_or("목록에서 내려간 모델".to_owned(), |entry| {
        format!("{} · {}", entry.repository, entry.license)
    });
    format!("모델 {} · {origin}", archive_size(Some(bytes)))
}

fn offer_line(entry: &CatalogEntry) -> String {
    format!(
        "다운로드 {} · 메모리 약 {}",
        archive_size(Some(entry.bytes)),
        archive_size(Some(entry.memory_bytes))
    )
}

fn download_line(model: &AiModel) -> String {
    format!(
        "{} / {}",
        archive_size(Some(model.downloaded_bytes)),
        archive_size(Some(model.expected_bytes.unwrap_or(0)))
    )
}

fn external(model: &AiModel) -> bool {
    model.ownership == "external"
}

/// Only a managed model can leave its files behind.
fn managed(model: &AiModel) -> bool {
    model.ownership == "managed"
}

/// A retired model's ownership and size, and its state unless installed.
fn retired_detail(model: &AiModel) -> String {
    let owner = if external(model) {
        "외부 파일"
    } else {
        "Rhythm이 관리하는 파일"
    };
    let bytes = match model.bytes {
        0 => model.downloaded_bytes,
        bytes => bytes,
    };
    let mut line = format!("{owner} · {}", archive_size(Some(bytes)));
    if model.status != "installed" {
        line.push_str(" · ");
        line.push_str(model_status(&model.status));
    }
    line
}

fn retired_remove_label(model: &AiModel) -> &'static str {
    if external(model) {
        "참조 해제"
    } else {
        "모델 삭제"
    }
}

/// The remove confirmation's question.
fn remove_message(model: &AiModel) -> &'static str {
    match (model.kind == "embedding", external(model)) {
        (true, true) => "분류 모델 연결만 해제합니다. 원본 파일과 공지는 남고, 이 모델의 분류 결과는 지워집니다.",
        (true, false) => "분류 모델 파일을 삭제할까요? 공지는 남고, 이 모델의 분류 결과는 지워집니다.",
        (false, true) => "연결만 해제합니다. 원본 파일은 지우지 않습니다.",
        (false, false) => "모델 파일을 삭제할까요? 공지는 남습니다.",
    }
}

fn remove_label(model: &AiModel) -> &'static str {
    if external(model) {
        "확인하고 참조 해제"
    } else {
        "확인하고 삭제"
    }
}

fn remove_success(model: &AiModel, keep_files: bool) -> &'static str {
    if keep_files {
        "파일을 남기고 모델을 목록에서 제거했습니다."
    } else if external(model) {
        "모델 참조를 해제했습니다."
    } else {
        "모델을 삭제했습니다."
    }
}

fn classification_saved(enabled: bool) -> &'static str {
    if enabled {
        "새 공지 자동 분류를 켰습니다."
    } else {
        "새 공지 자동 분류를 껐습니다. 기존 분류는 남습니다."
    }
}

/// The 이 기기 line; core reports an unread size as 0.
fn device_line(hardware: &Hardware) -> String {
    let size = |bytes: u64| match bytes {
        0 => "확인하지 못함".to_owned(),
        bytes => archive_size(Some(bytes)),
    };
    format!(
        "{} · {} · 물리 메모리 {} · 현재 남은 저장 공간 {}",
        hardware.os,
        hardware.arch,
        size(hardware.ram_bytes),
        size(hardware.disk_available_bytes)
    )
}

fn folder_label(custom: bool) -> &'static str {
    if custom {
        "선택한 위치"
    } else {
        "기본 위치"
    }
}

fn space_line(available: Option<u64>) -> String {
    format!(
        "남은 공간 {}",
        available.map_or("확인하지 못함".to_owned(), |bytes| archive_size(
            Some(bytes)
        ))
    )
}

pub(crate) enum PaneEvent {
    /// The window's save notice: a finished change, or `None` when a new
    /// one starts (`feedback = ''`).
    Notice(Option<SharedString>),
}

impl EventEmitter<PaneEvent> for AiPane {}

/// Counts the pane's changes, so a snapshot read that started before a
/// change ended cannot land after it and show the state from before it (a
/// removed model coming back until the next poll).
#[derive(Default)]
struct Epoch(u64);

impl Epoch {
    /// A change started or ended.
    fn bump(&mut self) {
        self.0 += 1;
    }

    /// What a starting read remembers.
    fn current(&self) -> u64 {
        self.0
    }

    /// Whether a read that started at `started` may still be shown.
    fn fresh(&self, started: u64) -> bool {
        started == self.0
    }
}

enum Action {
    Install(String),
    Remove { id: String, keep_files: bool },
    Classification(bool),
    ResetFolder,
}

pub(crate) struct AiPane {
    data: Option<AiSnapshot>,
    /// A change of this pane is running (`busy`).
    busy: bool,
    /// 중단 is running, which has its own guard so it works mid-download.
    cancelling: bool,
    /// A snapshot read is running; a poll tick skips while one is.
    refreshing: bool,
    /// Drops a read that a change overtook.
    epoch: Epoch,
    error: Option<SharedString>,
    fetch_error: Option<SharedString>,
    /// The model whose inline remove confirmation is open.
    removal: Option<String>,
    advanced_open: bool,
    _poll: Task<()>,
}

impl AiPane {
    pub(crate) fn new(cx: &mut Context<Self>) -> Self {
        // Ends when the pane is dropped, which drops the task.
        let poll = cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(POLL).await;
            if this.update(cx, |this, cx| this.refresh(cx)).is_err() {
                return;
            }
        });
        let mut this = Self {
            data: None,
            busy: false,
            cancelling: false,
            refreshing: false,
            epoch: Epoch::default(),
            error: None,
            fetch_error: None,
            removal: None,
            advanced_open: false,
            _poll: poll,
        };
        this.refresh(cx);
        this
    }

    /// A change here, or a model install anywhere.
    fn controls_busy(&self) -> bool {
        self.busy || self.data.as_ref().is_some_and(|data| data.busy)
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        if self.refreshing {
            return;
        }
        self.refreshing = true;
        let started = self.epoch.current();
        let task = cx
            .global::<Backend>()
            .run(|app| async move { app.ai().snapshot().await });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                this.refreshing = false;
                if this.epoch.fresh(started) {
                    this.adopt(result);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn adopt(&mut self, result: Result<AiSnapshot, String>) {
        match result {
            Ok(snapshot) => {
                // A folder problem keeps 고급 open.
                if snapshot.model_storage.error.is_some() {
                    self.advanced_open = true;
                }
                self.data = Some(snapshot);
                self.fetch_error = None;
            }
            Err(error) => self.fetch_error = Some(archive_error(&error).into()),
        }
    }

    /// A change's own snapshot, read after it: always shown, and every read
    /// that started before it is dropped.
    fn adopt_change(&mut self, result: Result<AiSnapshot, String>) {
        self.epoch.bump();
        self.adopt(result);
    }

    /// Starts a change: none may run, and the last notice and error go.
    fn begin(&mut self, cx: &mut Context<Self>) -> bool {
        if self.controls_busy() {
            return false;
        }
        self.epoch.bump();
        self.busy = true;
        self.error = None;
        cx.emit(PaneEvent::Notice(None));
        cx.notify();
        true
    }

    /// `action`: the change, then a fresh snapshot whether it worked or not.
    fn action(&mut self, action: Action, success: &'static str, cx: &mut Context<Self>) {
        if !self.begin(cx) {
            return;
        }
        let removing = matches!(action, Action::Remove { .. });
        let task = cx.global::<Backend>().run(move |app| async move {
            let ai = app.ai();
            let result = match action {
                Action::Install(catalog_id) => ai.install(catalog_id).await,
                Action::Remove { id, keep_files } => ai.remove(id, true, keep_files).await,
                Action::Classification(enabled) => ai.set_classification(enabled).await,
                Action::ResetFolder => ai.reset_model_directory().await,
            };
            Ok((result, ai.snapshot().await))
        });
        cx.spawn(async move |this, cx| {
            let outcome = task.await;
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                if removing {
                    this.removal = None;
                }
                match outcome {
                    Ok((result, snapshot)) => {
                        match result {
                            Ok(()) => cx.emit(PaneEvent::Notice(Some(success.into()))),
                            Err(error) => this.error = Some(archive_error(&error).into()),
                        }
                        this.adopt_change(snapshot);
                    }
                    Err(error) => this.error = Some(archive_error(&error).into()),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// `interrupt`: 중단, never refused for a running change.
    fn cancel_download(&mut self, cx: &mut Context<Self>) {
        if self.cancelling {
            return;
        }
        self.cancelling = true;
        self.epoch.bump();
        cx.notify();
        let task = cx.global::<Backend>().run(|app| async move {
            let ai = app.ai();
            let result = ai.cancel_download().await;
            let snapshot = match result {
                Ok(()) => Some(ai.snapshot().await),
                Err(_) => None,
            };
            Ok((result, snapshot))
        });
        cx.spawn(async move |this, cx| {
            let outcome = task.await;
            let _ = this.update(cx, |this, cx| {
                this.cancelling = false;
                match outcome {
                    Ok((Ok(()), snapshot)) => {
                        cx.emit(PaneEvent::Notice(Some(DOWNLOAD_CANCELLED.into())));
                        if let Some(snapshot) = snapshot {
                            this.adopt_change(snapshot);
                        }
                    }
                    Ok((Err(error), _)) | Err(error) => {
                        this.error = Some(archive_error(&error).into())
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// 설치 폴더 선택: core first checks that the folder may change now,
    /// then the native panel, then the change. A cancelled panel changes nothing.
    fn choose_folder(&mut self, cx: &mut Context<Self>) {
        if !self.begin(cx) {
            return;
        }
        let check = cx
            .global::<Backend>()
            .run(|app| async move { app.ai().model_directory().await });
        cx.spawn(async move |this, cx| {
            let chosen: Result<bool, String> = async {
                check.await?;
                let panel = cx.update(|cx| dialog::pick_folder("선택", cx));
                let Some(path) = panel.await? else {
                    return Ok(false);
                };
                // Runs on even if the pane closes meanwhile.
                cx.update(|cx| {
                    cx.global::<Backend>()
                        .run(move |app| async move { app.ai().set_model_directory(path).await })
                })
                .await?;
                Ok(true)
            }
            .await;
            let snapshot = cx
                .update(|cx| {
                    cx.global::<Backend>()
                        .run(|app| async move { app.ai().snapshot().await })
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                match chosen {
                    Ok(true) => cx.emit(PaneEvent::Notice(Some(FOLDER_CHANGED.into()))),
                    Ok(false) => {}
                    Err(error) => this.error = Some(archive_error(&error).into()),
                }
                this.adopt_change(snapshot);
                cx.notify();
            });
        })
        .detach();
    }

    /// 공지 분류's one row: the model, its state and what can be done now.
    fn classification_row(
        &self,
        data: &AiSnapshot,
        palette: &Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let entry = embedding_entry(&data.catalog);
        let model = embedding_model(&data.models, data.preferences.embedding_model_id.as_deref());
        let busy = self.controls_busy();
        let Some(name) = model
            .map(|model| model.name.clone())
            .or_else(|| entry.map(|entry| entry.name.clone()))
        else {
            return Row::new(NO_MODEL).into_any_element();
        };
        let enabled = data.preferences.classification_enabled;
        let mut row = Row::new(name)
            .hint(Hint::new("공지 분류", CLASSIFICATION_HINT))
            .detail(status_detail(model, enabled, &data.classification))
            .stacked();
        match (variant(model, entry), model) {
            (Variant::Installed, Some(model)) => {
                row = row.detail(installed_line(model, entry)).control(
                    Row::new("새 공지 자동 분류")
                        .hint(Hint::new("자동 분류", AUTO_HINT))
                        .control(
                            Switch::new("ai-classification-enabled")
                                .checked(enabled)
                                .disabled(busy)
                                .accessibility_label("새 공지 자동 분류")
                                .on_click(cx.listener(|this, checked: &bool, _, cx| {
                                    this.action(
                                        Action::Classification(*checked),
                                        classification_saved(*checked),
                                        cx,
                                    )
                                })),
                        ),
                );
                let confirming = self.removal.as_deref() == Some(model.id.as_str());
                let slot = if confirming {
                    self.remove_confirm(model, palette, cx).into_any_element()
                } else {
                    let id = model.id.clone();
                    leading(
                        Button::new("ai-remove-embedding")
                            .link()
                            .role(Role::Button)
                            .label("분류 모델 삭제")
                            .disabled(busy)
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.removal = Some(id.clone());
                                cx.notify();
                            })),
                    )
                    .enter("ai-remove-embedding-fade", Enter::fade(motion::ENTRY_FADE))
                    .into_any_element()
                };
                row = row.control(removal_slot(&model.id, confirming, slot));
                if data.classification.state == "failed" {
                    row = row.control(leading(
                        Button::new("ai-classification-retry")
                            .link()
                            .role(Role::Button)
                            .label("분류 다시 시도")
                            .disabled(busy)
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.action(
                                    Action::Classification(enabled),
                                    CLASSIFICATION_RETRIED,
                                    cx,
                                )
                            })),
                    ));
                }
            }
            (Variant::Downloading, Some(model)) => {
                row = row
                    .control(
                        // `.ai-progress`
                        div()
                            .v_flex()
                            .gap(px(4.))
                            .mt(px(6.))
                            .text_size(px(11.))
                            .text_color(palette.secondary)
                            .child(Progress::new("ai-download", "분류 모델 다운로드").value(
                                model.downloaded_bytes as f64,
                                model.expected_bytes.unwrap_or(0) as f64,
                            ))
                            .child(a11y::label("ai-download-line", download_line(model)).tabular()),
                    )
                    .control(leading(
                        Button::new("ai-cancel-download")
                            .outline()
                            .small()
                            .label("중단")
                            .disabled(self.cancelling)
                            .on_click(
                                cx.listener(|this, _: &ClickEvent, _, cx| this.cancel_download(cx)),
                            ),
                    ));
            }
            (Variant::Verifying, _) => {
                row = row.control(
                    a11y::live_status("ai-verifying", "파일 확인 중")
                        .text_size(px(12.))
                        .line_height(relative(1.5))
                        .text_color(palette.secondary),
                );
            }
            (Variant::Offer { reinstall }, _) => {
                if let Some(entry) = entry {
                    let catalog_id = entry.id.clone();
                    row = row.detail(offer_line(entry)).control(leading(
                        Button::new("ai-install")
                            .primary()
                            .small()
                            .label(if reinstall {
                                "다시 설치"
                            } else {
                                "분류 모델 설치"
                            })
                            .disabled(busy)
                            // The only way a model download starts.
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.action(
                                    Action::Install(catalog_id.clone()),
                                    INSTALL_STARTED,
                                    cx,
                                )
                            })),
                    ));
                }
            }
            _ => {}
        }
        if let Some(error) = model.and_then(|model| model.error.clone()) {
            row = row.control(error_line("ai-model-error", error, palette));
        }
        if model.is_none_or(|model| model.status != "installed") {
            row = row.control(footnote(REMOTE_FOOTNOTE, cx));
        }
        row.into_any_element()
    }

    /// The removal confirmation appears inline below the model.
    fn remove_confirm(
        &self,
        model: &AiModel,
        palette: &Palette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let busy = self.controls_busy();
        let keep_files = managed(model);
        let id = model.id.clone();
        let remove = {
            let id = id.clone();
            let success = remove_success(model, false);
            move |this: &mut Self, _: &ClickEvent, _: &mut Window, cx: &mut Context<Self>| {
                this.action(
                    Action::Remove {
                        id: id.clone(),
                        keep_files: false,
                    },
                    success,
                    cx,
                )
            }
        };
        let keep = {
            let id = id.clone();
            let success = remove_success(model, true);
            move |this: &mut Self, _: &ClickEvent, _: &mut Window, cx: &mut Context<Self>| {
                this.action(
                    Action::Remove {
                        id: id.clone(),
                        keep_files: true,
                    },
                    success,
                    cx,
                )
            }
        };
        div()
            .id(SharedString::from(format!("ai-confirm-{id}")))
            .role(Role::Group)
            .aria_label(format!("{} 삭제 확인", model.name))
            .v_flex()
            // `.ai-confirm`'s margin, on top of the stacked row's gap.
            .mt(px(10.))
            .px(px(14.))
            .py(px(12.))
            .border_1()
            .border_color(palette.line_strong)
            .rounded(radius::CARD)
            .bg(palette.surface)
            .text_size(px(12.))
            .text_color(palette.text)
            .child(a11y::text_node(div(), remove_message(model)))
            .when(keep_files, |confirm| {
                confirm.child(footnote(KEEP_FILES_NOTE, cx).mt(px(4.)))
            })
            .child(
                actions()
                    .child(
                        Button::new(SharedString::from(format!("ai-confirm-remove-{id}")))
                            .outline()
                            .small()
                            .label(remove_label(model))
                            .disabled(busy)
                            .on_click(cx.listener(remove)),
                    )
                    .when(keep_files, |actions| {
                        actions.child(
                            Button::new(SharedString::from(format!("ai-confirm-keep-{id}")))
                                .link()
                                .role(Role::Button)
                                .label("파일을 남기고 목록에서 제거")
                                .disabled(busy)
                                .on_click(cx.listener(keep)),
                        )
                    })
                    .child(
                        Button::new(SharedString::from(format!("ai-confirm-cancel-{id}")))
                            .link()
                            .role(Role::Button)
                            .label("취소")
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.removal = None;
                                cx.notify();
                            })),
                    ),
            )
            .enter(
                SharedString::from(format!("ai-confirm-fade-{id}")),
                Enter::fade(motion::ENTRY_FADE),
            )
    }

    fn retired_row(&self, model: &AiModel, palette: &Palette, cx: &mut Context<Self>) -> Row {
        let row = Row::new(model.name.clone())
            .detail(retired_detail(model))
            .detail(RETIRED_DETAIL)
            .stacked();
        if self.removal.as_deref() == Some(model.id.as_str()) {
            let confirm = self.remove_confirm(model, palette, cx);
            return row.control(removal_slot(&model.id, true, confirm));
        }
        let id = model.id.clone();
        let fade = SharedString::from(format!("ai-retired-remove-fade-{id}"));
        let slot = actions()
            .child(
                Button::new(SharedString::from(format!("ai-retired-remove-{id}")))
                    .link()
                    .role(Role::Button)
                    .label(retired_remove_label(model))
                    .disabled(self.controls_busy())
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.removal = Some(id.clone());
                        cx.notify();
                    })),
            )
            .enter(fade, Enter::fade(motion::ENTRY_FADE));
        row.control(removal_slot(&model.id, false, slot))
    }

    /// 고급: this device and the model folder.
    fn advanced(
        &self,
        data: &AiSnapshot,
        palette: &Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let busy = self.controls_busy();
        let storage = &data.model_storage;
        let open = self.advanced_open;
        let mut folder = Row::new(folder_label(storage.custom))
            .hint(Hint::new("모델 설치 폴더", FOLDER_HINT))
            .detail(space_line(storage.available_bytes))
            .stacked()
            .control(
                // `.path`: held to the row's width, where GPUI breaks a
                // word longer than the line anywhere, as `overflow-wrap:
                // anywhere` does.
                div()
                    .w_full()
                    .min_w_0()
                    .font_family(fonts::MONO)
                    .text_size(px(11.))
                    .line_height(relative(1.7))
                    .text_color(palette.secondary)
                    .child(storage.directory.clone()),
            );
        if let Some(error) = storage.error.clone() {
            folder = folder.control(error_line("ai-storage-error", error, palette));
        }
        folder = folder.control(
            actions()
                .child(
                    Button::new("ai-choose-folder")
                        .outline()
                        .small()
                        .label("설치 폴더 선택")
                        .disabled(busy)
                        .on_click(
                            cx.listener(|this, _: &ClickEvent, _, cx| this.choose_folder(cx)),
                        ),
                )
                .child(
                    Button::new("ai-reset-folder")
                        .link()
                        .role(Role::Button)
                        .label("기본 위치로 되돌리기")
                        .disabled(busy || !storage.custom)
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.action(Action::ResetFolder, FOLDER_RESET, cx)
                        })),
                ),
        );
        let hardware = &data.hardware;
        // `.advanced`
        div()
            .v_flex()
            .items_start()
            .mt(px(28.))
            .section(
                "ai-advanced-toggle",
                // `.advanced>summary`
                disclosure(
                    "ai-advanced",
                    "고급",
                    open,
                    cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.advanced_open = !this.advanced_open;
                        cx.notify();
                    }),
                    cx,
                )
                .text_size(px(13.))
                .px(px(4.)),
            )
            .section(
                "ai-advanced-content",
                // The 10 px under the summary folds away with the content.
                div().w_full().children(motion::presence("ai-advanced-presence", open.then_some(()), window, cx).map(|shown| shown.reveal(div().w_full().pt(px(10.)).child(
                    div()
                        .v_flex()
                        .child(
                            Group::new("ai-device").row(
                                Row::new("이 기기")
                                    .hint(Hint::new(
                                        "이 기기",
                                        format!(
                                            "물리 메모리는 지금 쓸 수 있는 메모리와 다릅니다. 추론 백엔드: {}.",
                                            hardware.backend
                                        ),
                                    ))
                                    .detail(device_line(hardware)),
                            ),
                        )
                        .child(group_title("모델 설치 폴더", None).mt(px(22.)))
                        .child(Group::new("ai-folder").row(folder)),
                ), px(0.)))),
            )
    }
}

/// A model's 삭제 and its confirmation share one slot, which eases between
/// their heights as one gives way to the other.
fn removal_slot(id: &str, confirming: bool, control: impl IntoElement) -> motion::Morph {
    motion::morph(
        SharedString::from(format!("ai-removal-{id}")),
        if confirming { "confirm" } else { "remove" },
        control,
    )
}

/// A button at its own width at the start of a stacked row.
fn leading(button: Button) -> Div {
    div().h_flex().child(button)
}

/// `.popover-actions`: buttons at the end of the row.
fn actions() -> Div {
    div()
        .h_flex()
        .items_center()
        .justify_end()
        .gap(px(14.))
        .mt(px(8.))
}

impl Render for AiPane {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = *theme::palette(cx);
        let loading = self.data.is_none() && self.fetch_error.is_none();
        let body = self.data.as_ref().map(|data| {
            let retired = retired_models(&data.models);
            div()
                .v_flex()
                .section("ai-classification-title", group_title("공지 분류", None))
                .section(
                    "ai-classification",
                    Group::new("ai-classification")
                        .row(self.classification_row(data, &palette, cx)),
                )
                .when(!retired.is_empty(), |body| {
                    let rows: Vec<_> = retired
                        .iter()
                        .map(|model| self.retired_row(model, &palette, cx))
                        .collect();
                    body.section(
                        "ai-retired-title",
                        group_title("더 이상 제공하지 않는 모델", None),
                    )
                    .section(
                        "ai-retired",
                        Group::new("ai-retired")
                            .list("더 이상 제공하지 않는 모델")
                            .rows(rows),
                    )
                })
                .section("ai-advanced", self.advanced(data, &palette, window, cx))
        });
        div()
            .id("ai-settings")
            .v_flex()
            .when(loading, |pane| {
                // `.loading`
                pane.section(
                    "ai-loading",
                    a11y::live_status("ai-loading", LOADING)
                        .pb(px(25.))
                        .text_size(px(12.))
                        .text_color(palette.secondary),
                )
            })
            .when_some(self.error.clone(), |pane, error| {
                pane.section("ai-error", error_line("ai-error", error, &palette))
            })
            .when_some(self.fetch_error.clone(), |pane, error| {
                pane.section(
                    "ai-fetch-error",
                    error_line("ai-fetch-error", error, &palette),
                )
                .section(
                    "ai-retry",
                    div().h_flex().child(
                        Button::new("ai-refetch")
                            .link()
                            .role(Role::Button)
                            .label("모델 정보 다시 확인")
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.refresh(cx);
                                cx.notify();
                            })),
                    ),
                )
            })
            .when_some(body, |pane, body| pane.section("ai-body", body))
    }
}

#[cfg(test)]
mod tests {
    // Not `super::*`, which brings GPUI's `test` attribute.
    use super::{
        classification, classification_label, device_line, download_line, embedding_entry,
        embedding_model, folder_label, installed_line, managed, model_status, offer_line,
        remove_label, remove_message, remove_success, retired_detail, retired_models,
        retired_remove_label, space_line, status_detail, variant, AiModel, Epoch, Hardware,
        Variant,
    };
    use rhythm_core::intelligence::models::catalog;

    #[gpui_kit::test]
    async fn an_ai_error_above_the_focused_folder_button_does_not_steal_its_reveal(
        cx: &mut gpui_kit::TestAppContext,
    ) {
        use crate::{
            a11y,
            nav::{Page, Pane},
            ui_test::{Harness, Start},
        };
        use gpui_kit::{point, px, size, test::TestWindowExt as _, ScrollDelta};
        use rhythm_core::extensions;

        const BUTTON: &str = "ai-choose-folder";
        let harness = Harness::open(
            cx,
            Start {
                page: Page::Settings(Pane::Ai),
                extensions: &[extensions::AI],
                ..Start::default()
            },
        )
        .await;
        let view = harness.view.upgrade().expect("the main window is open");
        let pane = harness.read(cx, |_, cx| view.read(cx).ai_pane().unwrap().clone());
        harness.read(cx, |_, cx| {
            pane.update(cx, |pane, cx| {
                pane.advanced_open = true;
                cx.notify();
            });
        });
        harness
            .until(cx, |window, _| window.try_find(BUTTON).is_some())
            .await;
        // Let 고급 finish unfolding, so the button is in view.
        harness.settle_motion(cx);
        for _ in 0..24 {
            if harness.read(cx, |window, _| window.find(BUTTON).focused() == Some(true)) {
                break;
            }
            harness.press(cx, "tab");
        }
        cx.simulate_window_resize(harness.window, size(px(1180.), px(180.)));
        harness.read(cx, |window, cx| {
            window.scroll("page", ScrollDelta::Pixels(point(px(0.), px(1000.))), cx);
            window.render_frame(cx);
            let button = window.find(BUTTON);
            assert_eq!(button.focused(), Some(true));
            assert!(!button.visible());
            assert_eq!(view.read(cx).page_scroll_offset().y, px(0.));

            // Deliver the error and request reveal before either is drawn.
            pane.update(cx, |pane, cx| {
                pane.error = Some("설정을 저장하지 못했습니다.".into());
                cx.notify();
            });
            let handle = window.focused(cx).expect("the folder button has focus");
            a11y::reveal_focus(&handle, window, cx);
        });
        for _ in 0..3 {
            harness.read(cx, |window, cx| window.simulate_next_frame(cx));
        }
        harness.read(cx, |window, _| {
            assert_eq!(window.find("ai-error").role(), Some(gpui_kit::Role::Alert));
            let button = window.find(BUTTON);
            assert_eq!(button.focused(), Some(true));
            assert!(
                button.visible(),
                "reveal should scroll to the folder button"
            );
        });
        drop((pane, view));
        harness.finish(cx).await;
    }

    /// 설치 폴더 선택 (#356): the folder chosen
    /// in the panel becomes the one new downloads go to.
    #[gpui_kit::test]
    async fn a_chosen_model_folder_becomes_the_download_folder(cx: &mut gpui_kit::TestAppContext) {
        use crate::{
            nav::{Page, Pane},
            ui_test::{Harness, Start},
        };
        use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
        use rhythm_core::{app::TestCall, extensions};

        let harness = Harness::open(
            cx,
            Start {
                page: Page::Settings(Pane::Ai),
                extensions: &[extensions::AI],
                ..Start::default()
            },
        )
        .await;
        let folder = harness.app.data_root().join("모델 폴더");
        std::fs::create_dir_all(&folder).expect("the chosen folder");
        let folder = folder.canonicalize().expect("the chosen folder");
        let view = harness.view.upgrade().expect("the main window is open");
        let pane = harness.read(cx, |_, cx| view.read(cx).ai_pane().unwrap().clone());
        harness.read(cx, |_, cx| {
            pane.update(cx, |pane, cx| {
                pane.advanced_open = true;
                cx.notify();
            })
        });
        drop((pane, view));
        harness
            .until(cx, |window, _| {
                window
                    .try_find_by_label("설치 폴더 선택")
                    .is_some_and(|button| button.disabled() != Some(true))
            })
            .await;
        harness.settle_motion(cx);
        harness.read(cx, |window, cx| window.click("ai-choose-folder", cx));
        // The panel opens once core has said the folder may change.
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
        while !cx.did_prompt_for_paths() {
            assert!(
                std::time::Instant::now() < deadline,
                "the folder panel did not open"
            );
            cx.run_until_parked();
            cx.executor()
                .timer(std::time::Duration::from_millis(10))
                .await;
        }
        let chosen = folder.clone();
        cx.simulate_path_prompt_response(move |options| {
            assert!(options.directories && !options.files && !options.multiple);
            Some(vec![chosen])
        });
        harness
            .until(cx, |window, _| {
                window
                    .try_find_by_label("설치 폴더를 바꿨습니다. 기존 모델은 옮기지 않습니다.")
                    .is_some()
            })
            .await;
        assert_eq!(harness.app.calls_for_test(TestCall::AiSetModelDirectory), 1);
        assert_eq!(
            harness.core(async |app| app.ai().model_directory().await),
            folder
        );
        harness.finish(cx).await;
    }

    fn model(id: &str, kind: &str, status: &str, ownership: &str) -> AiModel {
        AiModel {
            id: id.into(),
            catalog_id: None,
            name: format!("{id} 모델"),
            ownership: ownership.into(),
            kind: kind.into(),
            path: format!("models/{id}.gguf"),
            storage_directory: None,
            sha256: None,
            expected_sha256: None,
            expected_bytes: Some(600 * 1024 * 1024),
            bytes: 0,
            source_revision: None,
            source_filename: None,
            status: status.into(),
            downloaded_bytes: 150 * 1024 * 1024,
            resume_etag: None,
            error: None,
            created_at: String::new(),
            updated_at: String::new(),
        }
    }

    fn classifier(state: &'static str, processed: u64) -> classification::Status {
        classification::Status {
            state,
            processed,
            detail: None,
        }
    }

    #[test]
    fn model_states_read_in_korean() {
        let cases = [
            ("pending", "다운로드 대기"),
            ("downloading", "내려받는 중"),
            ("verifying", "파일 확인 중"),
            ("installed", "설치됨"),
            ("failed", "설치 실패"),
            ("cancelled", "중단됨 · 이어받기 가능"),
            ("missing", "파일 확인 필요"),
            ("unknown", "unknown"),
        ];
        for (status, label) in cases {
            assert_eq!(model_status(status), label);
        }
        let cases = [
            ("idle", "대기 중"),
            ("classifying", "공지를 분류하는 중"),
            ("waiting", "분류할 공지를 기다리는 중"),
            ("disabled", "꺼짐"),
            ("failed", "분류 모델을 확인하지 못했습니다"),
            ("other", "other"),
        ];
        for (state, label) in cases {
            assert_eq!(classification_label(state), label);
        }
    }

    #[test]
    fn the_status_line_follows_the_model_and_the_classifier() {
        let installed = model("e5", "embedding", "installed", "managed");
        let idle = classifier("idle", 0);
        assert_eq!(status_detail(Some(&installed), true, &idle), "대기 중");
        assert_eq!(
            status_detail(Some(&installed), true, &classifier("classifying", 0)),
            "공지를 분류하는 중"
        );
        // Switched off, the classifier's state does not matter.
        assert_eq!(
            status_detail(Some(&installed), false, &classifier("classifying", 0)),
            "꺼짐"
        );
        let downloading = model("e5", "embedding", "downloading", "managed");
        assert_eq!(
            status_detail(Some(&downloading), true, &idle),
            "내려받는 중"
        );
        let cancelled = model("e5", "embedding", "cancelled", "managed");
        assert_eq!(
            status_detail(Some(&cancelled), false, &idle),
            "중단됨 · 이어받기 가능"
        );
        assert_eq!(status_detail(None, true, &idle), "설치하지 않음");
    }

    #[test]
    fn the_status_line_counts_this_run() {
        let installed = model("e5", "embedding", "installed", "managed");
        assert_eq!(
            status_detail(Some(&installed), true, &classifier("waiting", 1)),
            "분류할 공지를 기다리는 중 · 이번 실행에서 1건"
        );
        assert_eq!(
            status_detail(Some(&installed), true, &classifier("idle", 12_345)),
            "대기 중 · 이번 실행에서 12,345건"
        );
        assert_eq!(
            status_detail(None, true, &classifier("idle", 3)),
            "설치하지 않음 · 이번 실행에서 3건"
        );
    }

    #[test]
    fn the_preferred_embedding_model_comes_first() {
        let models = [
            model("summary", "generation", "installed", "managed"),
            model("first", "embedding", "installed", "managed"),
            model("chosen", "embedding", "installed", "external"),
        ];
        let id = |found: Option<&AiModel>| found.map(|model| model.id.clone());
        assert_eq!(
            id(embedding_model(&models, Some("chosen"))),
            Some("chosen".into())
        );
        // An unknown or missing choice falls back to any embedding model.
        assert_eq!(
            id(embedding_model(&models, Some("gone"))),
            Some("first".into())
        );
        assert_eq!(id(embedding_model(&models, None)), Some("first".into()));
        // A chosen id that is not an embedding model is not taken.
        assert_eq!(
            id(embedding_model(&models, Some("summary"))),
            Some("first".into())
        );
        assert_eq!(id(embedding_model(&models[..1], None)), None);
    }

    #[test]
    fn retired_models_are_the_non_embedding_ones() {
        let models = [
            model("summary", "generation", "installed", "managed"),
            model("e5", "embedding", "installed", "managed"),
            model("old", "generation", "failed", "external"),
        ];
        let ids: Vec<_> = retired_models(&models)
            .into_iter()
            .map(|model| model.id.as_str())
            .collect();
        assert_eq!(ids, ["summary", "old"]);
    }

    #[test]
    fn the_catalog_offers_an_embedding_entry() {
        let catalog = catalog();
        let entry = embedding_entry(&catalog).expect("an offered model");
        assert_eq!(entry.kind, "embedding");
        assert!(embedding_entry(&[]).is_none());
    }

    #[test]
    fn each_state_shows_its_own_controls() {
        let catalog = catalog();
        let entry = embedding_entry(&catalog);
        let with = |status: &str| model("e5", "embedding", status, "managed");
        assert_eq!(variant(Some(&with("installed")), entry), Variant::Installed);
        assert_eq!(variant(Some(&with("installed")), None), Variant::Installed);
        assert_eq!(variant(Some(&with("pending")), entry), Variant::Downloading);
        assert_eq!(
            variant(Some(&with("downloading")), entry),
            Variant::Downloading
        );
        assert_eq!(variant(Some(&with("verifying")), entry), Variant::Verifying);
        for status in ["failed", "cancelled", "missing"] {
            assert_eq!(
                variant(Some(&with(status)), entry),
                Variant::Offer { reinstall: true }
            );
            assert_eq!(variant(Some(&with(status)), None), Variant::Nothing);
        }
        assert_eq!(variant(None, entry), Variant::Offer { reinstall: false });
        assert_eq!(variant(None, None), Variant::Nothing);
    }

    #[test]
    fn remove_confirmations_name_what_goes() {
        let cases = [
            (
                "embedding",
                "external",
                "분류 모델 연결만 해제합니다. 원본 파일과 공지는 남고, 이 모델의 분류 결과는 지워집니다.",
                "확인하고 참조 해제",
            ),
            (
                "embedding",
                "managed",
                "분류 모델 파일을 삭제할까요? 공지는 남고, 이 모델의 분류 결과는 지워집니다.",
                "확인하고 삭제",
            ),
            (
                "generation",
                "external",
                "연결만 해제합니다. 원본 파일은 지우지 않습니다.",
                "확인하고 참조 해제",
            ),
            (
                "generation",
                "managed",
                "모델 파일을 삭제할까요? 공지는 남습니다.",
                "확인하고 삭제",
            ),
        ];
        for (kind, ownership, message, label) in cases {
            let model = model("m", kind, "installed", ownership);
            assert_eq!(remove_message(&model), message);
            assert_eq!(remove_label(&model), label);
            // Leaving the files is offered for managed models only.
            assert_eq!(managed(&model), ownership == "managed");
        }
    }

    #[test]
    fn removal_feedback_follows_what_was_done() {
        let managed_model = model("m", "embedding", "installed", "managed");
        let external_model = model("m", "embedding", "installed", "external");
        assert_eq!(
            remove_success(&managed_model, false),
            "모델을 삭제했습니다."
        );
        assert_eq!(
            remove_success(&managed_model, true),
            "파일을 남기고 모델을 목록에서 제거했습니다."
        );
        assert_eq!(
            remove_success(&external_model, false),
            "모델 참조를 해제했습니다."
        );
        assert_eq!(retired_remove_label(&managed_model), "모델 삭제");
        assert_eq!(retired_remove_label(&external_model), "참조 해제");
    }

    #[test]
    fn model_lines_carry_sizes_and_origin() {
        // Fixed values, so the lines do not follow catalog updates.
        let mut entry = catalog().remove(0);
        entry.bytes = 639_150_592;
        entry.memory_bytes = 2 * 1024 * 1024 * 1024;
        entry.repository = "Qwen/Qwen3-Embedding-0.6B-GGUF".into();
        entry.license = "Apache-2.0".into();
        let mut installed = model("e5", "embedding", "installed", "managed");
        installed.bytes = 300 * 1024 * 1024;
        assert_eq!(
            installed_line(&installed, Some(&entry)),
            "모델 300.0 MB · Qwen/Qwen3-Embedding-0.6B-GGUF · Apache-2.0"
        );
        // No size yet: the catalog's; no catalog entry either: 0 B.
        installed.bytes = 0;
        assert_eq!(
            installed_line(&installed, Some(&entry)),
            "모델 609.5 MB · Qwen/Qwen3-Embedding-0.6B-GGUF · Apache-2.0"
        );
        assert_eq!(
            installed_line(&installed, None),
            "모델 0 B · 목록에서 내려간 모델"
        );
        let downloading = model("e5", "embedding", "downloading", "managed");
        assert_eq!(download_line(&downloading), "150.0 MB / 600.0 MB");
        let mut unknown = downloading.clone();
        unknown.expected_bytes = None;
        assert_eq!(download_line(&unknown), "150.0 MB / 0 B");
        assert_eq!(
            offer_line(&entry),
            "다운로드 609.5 MB · 메모리 약 2048.0 MB"
        );
    }

    #[test]
    fn a_read_overtaken_by_a_change_is_dropped() {
        let mut epoch = Epoch::default();
        let before = epoch.current();
        assert!(epoch.fresh(before));
        // A change starts while the read runs.
        epoch.bump();
        assert!(!epoch.fresh(before));
        // A read that started during the change, before its own snapshot.
        let during = epoch.current();
        epoch.bump();
        assert!(!epoch.fresh(during));
        assert!(epoch.fresh(epoch.current()));
    }

    #[test]
    fn retired_rows_name_owner_size_and_unfinished_state() {
        let mut installed = model("old", "generation", "installed", "managed");
        installed.bytes = 2 * 1024 * 1024;
        assert_eq!(
            retired_detail(&installed),
            "Rhythm이 관리하는 파일 · 2.0 MB"
        );
        // Without a final size, the bytes downloaded so far.
        let failed = model("old", "generation", "failed", "external");
        assert_eq!(retired_detail(&failed), "외부 파일 · 150.0 MB · 설치 실패");
    }

    #[test]
    fn the_device_line_says_when_a_size_is_unknown() {
        let mut hardware = Hardware {
            os: "macos",
            arch: "aarch64",
            ram_bytes: 16 * 1024 * 1024 * 1024,
            disk_available_bytes: 512 * 1024 * 1024,
            backend: "Metal",
        };
        assert_eq!(
            device_line(&hardware),
            "macos · aarch64 · 물리 메모리 16384.0 MB · 현재 남은 저장 공간 512.0 MB"
        );
        hardware.ram_bytes = 0;
        hardware.disk_available_bytes = 0;
        assert_eq!(
            device_line(&hardware),
            "macos · aarch64 · 물리 메모리 확인하지 못함 · 현재 남은 저장 공간 확인하지 못함"
        );
    }

    #[test]
    fn the_folder_rows_name_the_location_and_space() {
        assert_eq!(folder_label(false), "기본 위치");
        assert_eq!(folder_label(true), "선택한 위치");
        assert_eq!(space_line(None), "남은 공간 확인하지 못함");
        assert_eq!(space_line(Some(0)), "남은 공간 0 B");
        assert_eq!(space_line(Some(1536)), "남은 공간 1.5 KB");
    }
}
