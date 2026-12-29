//! 데이터 및 정보 includes
//! 보관 (오래된 공지 정리, 저장 공간), the backup pane (`backup.rs`) and 정보 with
//! the app version, updater controls or manual steps for a keyless build.

use super::widgets::{
    disclosure, group_heading, group_title, sync_select, trailing_select, Choice, Group, Hint, Row,
};
use crate::a11y::RevealExt as _;
use crate::dialog;
use crate::states::footnote;
use crate::theme::text::Tabular as _;
use crate::{
    a11y,
    icon::{beat, icon, Name},
    reader::tenths,
    theme,
    window::MainWindow,
};
use gpui_kit::{
    base::Disableable as _,
    component::{
        button::{Button, ButtonVariants as _},
        select::{SelectEvent, SelectState},
        Sizable as _, StyledExt as _,
    },
    *,
};
use std::path::PathBuf;

/// Core accepts only these months.
const AUTO_TRASH_CHOICES: [(u32, &str); 6] = [
    (0, "안 함"),
    (1, "1개월"),
    (3, "3개월"),
    (6, "6개월"),
    (12, "1년"),
    (24, "2년"),
];

const AUTO_TRASH_HINT: &str = "선택한 기간보다 오래된 공지를 휴지통으로 옮깁니다. 저장한 공지는 옮기지 않으며, 휴지통에서 언제든 복원할 수 있습니다.";
const LOCAL_DATA_HINT: &str = "프로필, 관심사, 공지는 모두 이 기기에만 저장합니다. 클라우드 저장과 사용 정보 전송은 하지 않습니다.";
const TRASH_SELECT_WIDTH: Pixels = px(120.);
const UPDATE_DETAIL: &str =
    "이 빌드는 앱 안에서 업데이트할 수 없습니다. 새 버전은 직접 설치하세요.";
const REPOSITORY: &str = "github.com/Hiyabye/Rhythm";
const REPOSITORY_URL: &str = "https://github.com/Hiyabye/Rhythm";

/// A manual update step, with the command it names shown as code.
type Step = (&'static str, Option<&'static str>);

const WINDOWS_STEPS: [Step; 6] = [
    ("트레이 메뉴에서 Rhythm을 종료합니다.", None),
    ("필요하면 위의 백업 및 복원에서 백업을 만듭니다.", None),
    (
        "github.com/Hiyabye/Rhythm의 Releases에서 최신 Windows 설치 파일을 받습니다.",
        None,
    ),
    (
        "PowerShell의 Get-FileHash로 SHA-256을 구해 릴리스에 적힌 값과 비교합니다.",
        Some("Get-FileHash"),
    ),
    ("같은 사용자 계정에서 설치 파일을 실행합니다.", None),
    (
        "Rhythm을 다시 열어 공지와 설정이 남아 있는지 확인합니다. 데이터는 앱과 따로 저장되어 지워지지 않습니다.",
        None,
    ),
];
const WINDOWS_FOOTNOTE: &str = "설치 파일에 코드 서명이 없어 Windows 보안 경고가 나올 수 있습니다. 여는 방법은 저장소 README에 있습니다.";

const MACOS_STEPS: [Step; 6] = [
    ("메뉴 막대 아이콘이나 ⌘Q로 Rhythm을 종료합니다.", None),
    ("필요하면 위의 백업 및 복원에서 백업을 만듭니다.", None),
    (
        "github.com/Hiyabye/Rhythm의 Releases에서 최신 DMG를 받습니다.",
        None,
    ),
    (
        "터미널의 shasum -a 256으로 SHA-256을 구해 릴리스에 적힌 값과 비교합니다.",
        Some("shasum -a 256"),
    ),
    (
        "DMG를 열고 Rhythm을 응용 프로그램 폴더로 끌어 기존 앱을 바꿉니다.",
        None,
    ),
    (
        "Rhythm을 다시 열어 공지와 설정이 남아 있는지 확인합니다. 데이터는 앱과 따로 저장되어 지워지지 않습니다.",
        None,
    ),
];
const LINUX_STEPS: [Step; 6] = [
    ("트레이 메뉴에서 Rhythm을 종료합니다.", None),
    ("필요하면 위의 백업 및 복원에서 백업을 만듭니다.", None),
    (
        "github.com/Hiyabye/Rhythm의 Releases에서 최신 AppImage를 받습니다.",
        None,
    ),
    (
        "터미널의 sha256sum으로 SHA-256을 구해 릴리스에 적힌 값과 비교합니다.",
        Some("sha256sum"),
    ),
    (
        "기존 AppImage 파일을 새 파일로 바꾸고 chmod +x로 실행 권한을 줍니다.",
        Some("chmod +x"),
    ),
    (
        "Rhythm을 다시 열어 공지와 설정이 남아 있는지 확인합니다. 데이터는 앱과 따로 저장되어 지워지지 않습니다.",
        None,
    ),
];

const LINUX_FOOTNOTE: &str = "AppImage를 실행하려면 FUSE가 필요합니다. 없으면 --appimage-extract-and-run 옵션을 붙여 실행할 수 있습니다.";

const MACOS_FOOTNOTE: &str = "Apple 공증을 받지 않아 새 버전을 처음 열 때 macOS 보안 경고가 나올 수 있습니다. 여는 방법은 저장소 README에 있습니다.";

/// Storage size uses KB below 1 MiB, MB below 1 GiB and GB otherwise, with
/// one decimal.
fn storage_size(bytes: u64) -> String {
    if bytes < 1024 * 1024 {
        format!("{} KB", tenths(bytes, 1024))
    } else if bytes < 1024 * 1024 * 1024 {
        format!("{} MB", tenths(bytes, 1024 * 1024))
    } else {
        format!("{} GB", tenths(bytes, 1024 * 1024 * 1024))
    }
}

/// The 정보 row's detail line.
fn about_detail() -> String {
    format!("버전 {} · GPL-3.0-or-later", env!("CARGO_PKG_VERSION"))
}

/// The steps and footnote for this platform.
pub(crate) fn update_steps() -> (&'static [Step], &'static str) {
    if cfg!(windows) {
        (&WINDOWS_STEPS, WINDOWS_FOOTNOTE)
    } else if cfg!(target_os = "linux") {
        (&LINUX_STEPS, LINUX_FOOTNOTE)
    } else {
        (&MACOS_STEPS, MACOS_FOOTNOTE)
    }
}

/// The 오래된 공지 정리 select, made when the pane first renders.
pub(crate) struct TrashSelect {
    state: Entity<SelectState<Vec<Choice<u32>>>>,
    _subscription: Subscription,
}

impl MainWindow {
    fn trash_select(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<SelectState<Vec<Choice<u32>>>> {
        let current = self
            .snapshot
            .as_ref()
            .map_or(0, |snapshot| snapshot.settings.auto_trash_months);
        let select = self.auto_trash.get_or_insert_with(|| {
            let choices = Choice::list(&AUTO_TRASH_CHOICES);
            let state = cx.new(|cx| SelectState::new(choices, None, window, cx));
            let subscription = cx.subscribe(
                &state,
                |this, _, event: &SelectEvent<Vec<Choice<u32>>>, cx| {
                    let SelectEvent::Confirm(Some(months)) = event else {
                        return;
                    };
                    let months = *months;
                    let stored = this
                        .snapshot
                        .as_ref()
                        .map(|snapshot| snapshot.settings.auto_trash_months);
                    // Only a change saves.
                    if stored.is_some_and(|stored| stored != months) {
                        this.save(|settings| settings.auto_trash_months = months, cx);
                    }
                },
            );
            TrashSelect {
                state,
                _subscription: subscription,
            }
        });
        let state = select.state.clone();
        sync_select(&state, &current, self.busy, window, cx);
        state
    }

    /// 데이터 및 정보.
    pub(super) fn data(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let trash = self.trash_select(window, cx);
        let clock = self.clock();
        self.backup
            .update(cx, |backup, cx| backup.set_clock(clock, cx));
        let palette = theme::palette(cx);
        let storage = self.snapshot.as_ref().map(|snapshot| &snapshot.storage);
        let local_hint = match storage {
            Some(storage) => Hint::new("저장 공간", LOCAL_DATA_HINT)
                .key("로컬 데이터")
                .code(storage.path.clone()),
            None => Hint::new("저장 공간", LOCAL_DATA_HINT).key("로컬 데이터"),
        };
        let reveal = storage.map(|storage| PathBuf::from(&storage.path));
        let folder = Button::new("data-reveal-folder")
            .link()
            .small()
            .label("폴더 보기")
            .child(icon(Name::External).size(px(14.)))
            .disabled(reveal.is_none())
            .on_click(cx.listener(move |_, _: &ClickEvent, _, cx| {
                if let Some(path) = &reveal {
                    cx.reveal_path(path);
                }
            }));
        let open = self.update_steps_open;
        // Built only while open or folding away.
        let steps_shown = crate::motion::presence(
            "manual-update-steps-presence",
            open.then_some(()),
            window,
            cx,
        );
        let updater_opened = !std::mem::replace(&mut self.update_pane_open, true);
        let (steps, steps_footnote) = update_steps();
        // Every part is scrolled into view as keyboard focus reaches it.
        div()
            .v_flex()
            .section("data-storage-title", group_title("보관", None))
            .section(
                "data-storage",
                Group::new("data-storage")
                    .row(
                        Row::new("오래된 공지 정리")
                            .hint(Hint::new("오래된 공지 정리", AUTO_TRASH_HINT))
                            .control(trailing_select(
                                &trash,
                                TRASH_SELECT_WIDTH,
                                "오래된 공지 정리",
                                self.snapshot.is_none() || self.settings_locked(),
                            )),
                    )
                    .row(
                        Row::new("저장 공간")
                            .key("로컬 데이터")
                            .hint(local_hint)
                            .control(
                                // `.value`
                                a11y::label(
                                    "local-data-size",
                                    storage.map_or("—".to_owned(), |storage| {
                                        storage_size(storage.bytes)
                                    }),
                                )
                                .flex_shrink_0()
                                .whitespace_nowrap()
                                .text_size(px(12.))
                                .text_color(palette.secondary)
                                .tabular(),
                            )
                            .control(folder),
                    ),
            )
            .section("data-backup", self.backup.clone())
            .section(
                "data-about-title",
                group_heading("정보", None, Some(&self.about_focus)),
            )
            .section(
                "data-about",
                match super::update::pane(updater_opened, cx) {
                    Some(pane) => pane.into_any_element(),
                    None => Group::new("data-about")
                        .row(about_row(cx))
                        .row(
                            Row::new("앱 업데이트")
                                .detail(UPDATE_DETAIL)
                                .stacked()
                                .control(
                                    div()
                                        .v_flex()
                                        .items_start()
                                        .child(
                                            disclosure(
                                                "manual-update-steps",
                                                "설치 방법",
                                                open,
                                                cx.listener(|this, _: &ClickEvent, _, cx| {
                                                    this.update_steps_open =
                                                        !this.update_steps_open;
                                                    cx.notify();
                                                }),
                                                cx,
                                            )
                                            .test_support(),
                                        )
                                        .children(steps_shown.map(|shown| {
                                            shown.reveal(
                                                div()
                                                    .v_flex()
                                                    .child(
                                                        // `.manual-update`
                                                        div()
                                                            .v_flex()
                                                            .mt(px(4.))
                                                            .pl(px(18.))
                                                            .children(
                                                                steps.iter().enumerate().map(
                                                                    |(index, step)| {
                                                                        step_line(index, *step, cx)
                                                                    },
                                                                ),
                                                            ),
                                                    )
                                                    .child(footnote(
                                                        steps_footnote,
                                                        crate::theme::palette(cx),
                                                    )),
                                                px(0.),
                                            )
                                        })),
                                ),
                        )
                        .into_any_element(),
                },
            )
    }
}

pub(super) fn about_row(cx: &App) -> Row {
    Row::new("Rhythm")
        .lead(beat(theme::palette(cx).accent))
        .detail(about_detail())
        .control(
            Button::new("about-repository")
                .link()
                .small()
                .label(REPOSITORY)
                .child(icon(Name::External).size(px(14.)))
                .on_click(|_, _, cx| {
                    let _ = dialog::open_original(REPOSITORY_URL, cx);
                }),
        )
}

/// One numbered step (`.manual-update`), its command in the code style.
fn step_line(index: usize, (text, code): Step, cx: &App) -> impl IntoElement {
    let palette = theme::palette(cx);
    let marked = code
        .and_then(|code| text.find(code).map(|start| start..start + code.len()))
        .map(|range| {
            (
                range,
                HighlightStyle {
                    background_color: Some(palette.pane.into()),
                    color: Some(palette.text_2.into()),
                    ..Default::default()
                },
            )
        });
    // The code style is lost to the screen reader; the words are not.
    div()
        .id(("update-step", index))
        .role(Role::Label)
        .aria_value(format!("{}. {text}", index + 1))
        .h_flex()
        .items_start()
        .gap(px(6.))
        .text_size(px(12.))
        .line_height(relative(1.7))
        .text_color(palette.secondary)
        // The `<ol>` marker hangs in the list's 18 px indent.
        .ml(px(-18.))
        .child(
            div()
                .flex_none()
                .w(px(12.))
                .child(format!("{}.", index + 1)),
        )
        .child(
            div()
                .flex_1()
                .text_size(px(12.))
                .text_color(palette.secondary)
                .child(StyledText::new(text).with_highlights(marked)),
        )
}

#[cfg(test)]
mod tests {
    use super::{
        about_detail, storage_size, update_steps, AUTO_TRASH_CHOICES, LINUX_STEPS, MACOS_STEPS,
        REPOSITORY, WINDOWS_STEPS,
    };

    #[test]
    fn storage_size_reads_in_kb_then_mb_then_gb() {
        // Kilobytes to one decimal, the MB form at 1 MiB and up, and GB at
        // 1 GiB and up.
        assert_eq!(storage_size(0), "0.0 KB");
        assert_eq!(storage_size(512), "0.5 KB");
        assert_eq!(storage_size(1536), "1.5 KB");
        // Exact ties round up.
        assert_eq!(storage_size(256), "0.3 KB");
        assert_eq!(storage_size(1280), "1.3 KB");
        assert_eq!(storage_size(1_310_720), "1.3 MB");
        assert_eq!(storage_size(1024 * 1024 - 1), "1024.0 KB");
        assert_eq!(storage_size(1024 * 1024), "1.0 MB");
        assert_eq!(storage_size(5 * 1024 * 1024 + 300_000), "5.3 MB");
        assert_eq!(storage_size(1024 * 1024 * 1024 - 1), "1024.0 MB");
        assert_eq!(storage_size(1024 * 1024 * 1024), "1.0 GB");
        assert_eq!(storage_size(3 * 1024 * 1024 * 1024 / 2), "1.5 GB");
    }

    #[test]
    fn auto_trash_offers_the_months_core_accepts() {
        assert_eq!(
            AUTO_TRASH_CHOICES,
            [
                (0, "안 함"),
                (1, "1개월"),
                (3, "3개월"),
                (6, "6개월"),
                (12, "1년"),
                (24, "2년")
            ]
        );
    }

    #[test]
    fn about_names_the_version_and_license() {
        let detail = about_detail();
        assert!(detail.starts_with("버전 "));
        assert!(detail.contains(env!("CARGO_PKG_VERSION")));
        assert!(detail.ends_with(" · GPL-3.0-or-later"));
        assert!(!detail.contains(REPOSITORY), "{detail}");
    }

    #[test]
    fn each_step_command_is_inside_its_step() {
        for (text, code) in WINDOWS_STEPS.iter().chain(&MACOS_STEPS).chain(&LINUX_STEPS) {
            if let Some(code) = code {
                assert!(text.contains(code), "{text}");
            }
        }
        let (steps, footnote) = update_steps();
        assert_eq!(steps.len(), 6);
        // Linux shows its AppImage steps, not the DMG ones.
        if cfg!(target_os = "linux") {
            assert_eq!(steps, &LINUX_STEPS);
            assert!(footnote.contains("FUSE"));
        }
    }
}
