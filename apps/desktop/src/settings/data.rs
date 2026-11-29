//! 데이터 및 정보, ported from `App.svelte` and `UpdaterSettings.svelte`:
//! 오래된 공지 정리, 로컬 데이터, the backup pane (`backup.rs`) and 정보 with
//! the app version and, since this app has no updater yet (#355), the
//! manual update steps of a build without an updater key.

use super::widgets::{footnote, group_title, Group, Hint, Row};
use crate::{
    icon::{icon, Name},
    reader::tenths,
    theme::{self, radius},
    window::MainWindow,
};
use gpui_kit::{
    component::{
        collapsible::Collapsible,
        searchable_list::SearchableListItem,
        select::{Select, SelectEvent, SelectState},
        Sizable as _, StyledExt as _,
    },
    *,
};

/// `autoTrashChoices`: core accepts only these months.
const AUTO_TRASH_CHOICES: [(u32, &str); 6] = [
    (0, "안 함"),
    (1, "1개월"),
    (3, "3개월"),
    (6, "6개월"),
    (12, "1년"),
    (24, "2년"),
];

const AUTO_TRASH_HINT: &str = "선택한 기간보다 오래된 공지를 휴지통으로 옮깁니다. 저장한 공지는 옮기지 않으며, 휴지통에서 언제든 복원할 수 있습니다.";
const LOCAL_DATA_HINT: &str = "프로필, 관심사, 공지는 모두 이 기기에만 저장합니다. 클라우드 저장과 사용 정보 수집은 하지 않습니다.";
const TRASH_SELECT_WIDTH: Pixels = px(120.);
const UPDATE_DETAIL: &str =
    "이 빌드는 앱 안에서 업데이트할 수 없습니다. 새 버전은 직접 설치하세요.";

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
const MACOS_FOOTNOTE: &str = "Apple 공증을 받지 않아 새 버전을 처음 열 때 macOS 보안 경고가 나올 수 있습니다. 여는 방법은 저장소 README에 있습니다.";

/// `storageSize` in `App.svelte`: KB below 1 MiB, else MB, one decimal.
fn storage_size(bytes: u64) -> String {
    if bytes < 1024 * 1024 {
        format!("{} KB", tenths(bytes, 1024))
    } else {
        format!("{} MB", tenths(bytes, 1024 * 1024))
    }
}

/// The 정보 row's detail line.
fn about_detail() -> String {
    format!(
        "버전 {} · GPL-3.0-or-later · github.com/Hiyabye/Rhythm",
        env!("CARGO_PKG_VERSION")
    )
}

/// The steps and footnote for this platform.
fn update_steps() -> (&'static [Step], &'static str) {
    if cfg!(windows) {
        (&WINDOWS_STEPS, WINDOWS_FOOTNOTE)
    } else {
        (&MACOS_STEPS, MACOS_FOOTNOTE)
    }
}

/// One 오래된 공지 정리 choice.
#[derive(Clone, PartialEq)]
pub(crate) struct TrashChoice {
    months: u32,
    title: SharedString,
}

impl SearchableListItem for TrashChoice {
    type Value = u32;

    fn title(&self) -> SharedString {
        self.title.clone()
    }

    fn value(&self) -> &u32 {
        &self.months
    }
}

/// The 오래된 공지 정리 select, made when the pane first renders.
pub(crate) struct TrashSelect {
    state: Entity<SelectState<Vec<TrashChoice>>>,
    _subscription: Subscription,
}

impl MainWindow {
    fn trash_select(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<SelectState<Vec<TrashChoice>>> {
        let current = self
            .snapshot
            .as_ref()
            .map_or(0, |snapshot| snapshot.settings.auto_trash_months);
        let select = self.auto_trash.get_or_insert_with(|| {
            let choices = AUTO_TRASH_CHOICES
                .map(|(months, title)| TrashChoice {
                    months,
                    title: title.into(),
                })
                .to_vec();
            let state = cx.new(|cx| SelectState::new(choices, None, window, cx));
            let subscription = cx.subscribe(
                &state,
                |this, _, event: &SelectEvent<Vec<TrashChoice>>, cx| {
                    let SelectEvent::Confirm(Some(months)) = event else {
                        return;
                    };
                    let months = *months;
                    let stored = this
                        .snapshot
                        .as_ref()
                        .map(|snapshot| snapshot.settings.auto_trash_months);
                    // Only a change saves, as the `<select>`'s `change` event.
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
        // Follows the stored value, also after a refused save; not while a
        // save runs, which would show the old value until it ends.
        if !self.busy && state.read(cx).selected_value() != Some(&current) {
            state.update(cx, |state, cx| {
                state.set_selected_value(&current, window, cx)
            });
        }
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
            Some(storage) => Hint::new("로컬 데이터", LOCAL_DATA_HINT).code(storage.path.clone()),
            None => Hint::new("로컬 데이터", LOCAL_DATA_HINT),
        };
        let open = self.update_steps_open;
        let (steps, steps_footnote) = update_steps();
        div()
            .v_flex()
            .child(
                Group::default().row(
                    Row::new("오래된 공지 정리")
                        .hint(Hint::new("오래된 공지 정리", AUTO_TRASH_HINT))
                        .control(
                            // The select fills its parent, so the parent sets
                            // its width (and its list's).
                            div().flex_none().w(TRASH_SELECT_WIDTH).child(
                                Select::new(&trash)
                                    .small()
                                    .w_full()
                                    .menu_width(TRASH_SELECT_WIDTH)
                                    .accessibility_label("오래된 공지 정리")
                                    .disabled(self.snapshot.is_none() || self.busy),
                            ),
                        ),
                ),
            )
            .child(
                div().mt(px(14.)).child(
                    Group::default().row(
                        Row::new("로컬 데이터").hint(local_hint).control(
                            // `.value`
                            div()
                                .flex_shrink_0()
                                .whitespace_nowrap()
                                .text_size(px(12.))
                                .text_color(palette.secondary)
                                .child(storage.map_or("—".to_owned(), |storage| {
                                    storage_size(storage.bytes)
                                })),
                        ),
                    ),
                ),
            )
            .child(self.backup.clone())
            .child(group_title("정보", None))
            .child(
                Group::default()
                    .row(
                        Row::new("Rhythm")
                            .lead(beat(palette.accent))
                            .detail(about_detail()),
                    )
                    .row(
                        Row::new("앱 업데이트")
                            .detail(UPDATE_DETAIL)
                            .stacked()
                            .control(
                                div()
                                    .v_flex()
                                    .items_start()
                                    .child(disclosure(open, cx))
                                    .child(
                                        Collapsible::new().open(open).content(
                                            div()
                                                .v_flex()
                                                .child(
                                                    // `.manual-update`
                                                    div().v_flex().mt(px(4.)).pl(px(18.)).children(
                                                        steps.iter().enumerate().map(
                                                            |(index, step)| {
                                                                step_line(index, *step, cx)
                                                            },
                                                        ),
                                                    ),
                                                )
                                                .child(footnote(steps_footnote, cx)),
                                        ),
                                    ),
                            ),
                    ),
            )
    }
}

/// The 설치 방법 summary (`.manual-update-steps>summary`): a fit-content
/// toggle with the `<details>` marker, `secondary` until hovered.
fn disclosure(open: bool, cx: &mut Context<MainWindow>) -> impl IntoElement {
    let palette = theme::palette(cx);
    div()
        .id("manual-update-steps")
        .tab_index(0)
        .role(Role::Button)
        .aria_label("설치 방법")
        .aria_expanded(open)
        .h_flex()
        .items_center()
        .gap(px(4.))
        .py(px(2.))
        .rounded(px(4.))
        .cursor_pointer()
        .text_size(px(12.))
        .text_color(palette.secondary)
        .hover(|summary| summary.text_color(palette.text))
        .focus_visible(|summary| summary.text_color(palette.text).bg(palette.hover))
        .child(
            icon(if open {
                Name::DisclosureOpen
            } else {
                Name::DisclosureClosed
            })
            .size(px(10.)),
        )
        .child("설치 방법")
        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
            this.update_steps_open = !this.update_steps_open;
            cx.notify();
        }))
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
    div()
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

/// The beat mark (`.beat`): four bars of 7, 15, 11 and 6 px.
fn beat(color: Rgba) -> impl IntoElement {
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

#[cfg(test)]
mod tests {
    use super::{
        about_detail, storage_size, update_steps, AUTO_TRASH_CHOICES, MACOS_STEPS, WINDOWS_STEPS,
    };

    #[test]
    fn storage_size_matches_the_webview() {
        // `(bytes / 1024).toFixed(1)` and the MB form at 1 MiB and up.
        assert_eq!(storage_size(0), "0.0 KB");
        assert_eq!(storage_size(512), "0.5 KB");
        assert_eq!(storage_size(1536), "1.5 KB");
        // Exact ties round up, as `toFixed(1)` does.
        assert_eq!(storage_size(256), "0.3 KB");
        assert_eq!(storage_size(1280), "1.3 KB");
        assert_eq!(storage_size(1_310_720), "1.3 MB");
        assert_eq!(storage_size(1024 * 1024 - 1), "1024.0 KB");
        assert_eq!(storage_size(1024 * 1024), "1.0 MB");
        assert_eq!(storage_size(5 * 1024 * 1024 + 300_000), "5.3 MB");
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
        assert!(detail.ends_with(" · GPL-3.0-or-later · github.com/Hiyabye/Rhythm"));
    }

    #[test]
    fn each_step_command_is_inside_its_step() {
        for (text, code) in WINDOWS_STEPS.iter().chain(&MACOS_STEPS) {
            if let Some(code) = code {
                assert!(text.contains(code), "{text}");
            }
        }
        let (steps, _) = update_steps();
        assert_eq!(steps.len(), 6);
    }
}
