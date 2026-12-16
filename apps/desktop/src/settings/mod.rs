//! The 설정 page (#351) has the pane list, the pane frame (title, loading
//! line, save notice) and the 확장 기능 and 일반 panes. 데이터 및 정보 is in
//! `data.rs`, 알림·백그라운드 in `proactive/`, 개인화 in `personalization/`
//! (its picker in `interest_picker.rs`), AI in `ai/`, 게시판 and
//! 사이버캠퍼스 in `feed.rs` (공지 피드) and `boards/` (the board manager),
//! the shared rows and controls in `widgets.rs`.

pub(crate) mod agent;
pub(crate) mod ai;
pub(crate) mod boards;
mod cybercampus;
mod data;
pub(crate) mod mail;
mod update;
#[cfg(test)]
pub(crate) use data::update_steps;
pub(crate) use update::available as update_available;
pub(crate) use update::request_check as request_update_check;
pub(crate) use update::SetupUpdatePreference;
#[cfg(test)]
pub(crate) use update::{TestUpdateActions, UpdateAction};
pub(crate) mod enter_guard;
pub(crate) mod feed;
mod interest_picker;
mod password_paste;
pub(crate) mod personalization;
pub(crate) mod proactive;
pub(crate) mod widgets;

use crate::a11y::RevealExt as _;
use crate::states::footnote;
use crate::{
    a11y::{self, LiveRegion as _, Press as _},
    clock::ClockFormat,
    icon::{icon, Name},
    motion::{self, Enter, EnterExt as _, GlideTargetExt as _},
    nav::{self, Page, Pane},
    sidebar,
    theme::{self, radius, spacing, text},
    window::{Change, MainWindow},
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
use rhythm_core::{extensions, extensions::ExtensionInfo, storage::Settings};
use widgets::{group_title, pane_title, segmented, Group, Hint, Row, Segment};

pub(crate) use data::TrashSelect;

/// Feedback after general settings save.
pub(crate) const SAVED: &str = "설정을 저장했습니다.";
/// Feedback after extension settings save.
pub(crate) const EXTENSIONS_SAVED: &str = "확장 기능 설정을 저장했습니다.";

const THEMES: [Segment<&str>; 3] = [
    Segment {
        value: "light",
        label: "라이트",
        icon: Some(Name::Today),
    },
    Segment {
        value: "dark",
        label: "다크",
        icon: Some(Name::Moon),
    },
    Segment {
        value: "system",
        label: "시스템",
        icon: Some(Name::Monitor),
    },
];

const CLOCK_FORMATS: [Segment<&str>; 2] = [
    Segment {
        value: "12h",
        label: "12시간",
        icon: None,
    },
    Segment {
        value: "24h",
        label: "24시간",
        icon: None,
    },
];

const ENERGY_PROFILES: [Segment<&str>; 3] = [
    Segment {
        value: "eco",
        label: "절전",
        icon: None,
    },
    Segment {
        value: "balanced",
        label: "균형",
        icon: None,
    },
    Segment {
        value: "performance",
        label: "성능",
        icon: None,
    },
];

const SETUP_HINT: &str = "처음 실행할 때의 설정 단계를 다시 엽니다. 지금 설정은 그대로 남습니다.";

const ENERGY_HINT: &str = "사이버캠퍼스를 확인하는 간격입니다. 절전은 60분, 균형은 30분, 성능은 15분마다 확인합니다. 학교 공지는 항상 30분마다 받습니다.";

/// The 시간 표시 row's sample of the current format.
fn clock_sample(format: ClockFormat) -> &'static str {
    match format {
        ClockFormat::Twelve => "오후 9:30",
        ClockFormat::TwentyFour => "21:30",
    }
}

/// 확장 기능's groups in order (#742 D7), also the setup flow's 기능 step.
const EXTENSION_GROUPS: [&str; 4] = ["받아 볼 소식", "오늘 화면", "페이지", "연결과 자동화"];

/// The extensions that show what a source brings in, dimmed with
/// [`NEEDS_SOURCE`] while no source extension is on. They still switch:
/// what a source left behind stays searchable.
const SOURCE_DEPENDENT: [&str; 5] = [
    extensions::SEARCH,
    extensions::SAVED,
    extensions::RECOMMENDATIONS,
    extensions::WEEK,
    extensions::AI,
];

/// A source-dependent row's line while no source extension is on.
pub(crate) const NEEDS_SOURCE: &str = "서강대학교 공지나 사이버캠퍼스를 켜면 쓸 수 있습니다";

/// 식단's line while it is on and 서강대학교 공지 is off (#742 D12-11).
pub(crate) const MEALS_NEED_NOTICES: &str = "식단은 서강대학교 공지와 함께 받아 옵니다.";

/// Whether `id` is a source extension (`sidebar::SOURCE_EXTENSIONS`).
fn is_source(id: &str) -> bool {
    sidebar::SOURCE_EXTENSIONS
        .iter()
        .any(|(source, _)| *source == id)
}

/// The group of [`EXTENSION_GROUPS`] an extension sits in: 받아 볼 소식
/// holds the sources and 메일, which reads the user's own accounts like
/// 사이버캠퍼스; a new extension lands in 페이지 until it is placed.
fn extension_group(id: &str) -> usize {
    match id {
        extensions::EMAIL => 0,
        id if is_source(id) => 0,
        extensions::RECOMMENDATIONS | extensions::WEEK => 1,
        extensions::AI | extensions::PROACTIVE | extensions::CLI => 3,
        _ => 2,
    }
}

/// 확장 기능's groups, each in core's order.
fn extension_groups(extensions: &[ExtensionInfo]) -> [(&'static str, Vec<&ExtensionInfo>); 4] {
    std::array::from_fn(|group| {
        let members = extensions
            .iter()
            .filter(|extension| extension_group(extension.id) == group)
            .collect();
        (EXTENSION_GROUPS[group], members)
    })
}

/// What a 확장 기능 row shows beside its switch, for the extensions on now.
#[derive(Debug, PartialEq, Eq)]
struct ExtensionRow {
    /// Its line under the name, if any.
    line: Option<String>,
    /// Dimmed: it needs a source and none is on.
    dimmed: bool,
    /// 식단 without 서강대학교 공지: offer to turn that on.
    enable_notices: bool,
}

fn extension_row(extension: &ExtensionInfo, enabled: &[&str]) -> ExtensionRow {
    let sources_on = enabled.iter().any(|id| is_source(id));
    let dimmed = !sources_on && SOURCE_DEPENDENT.contains(&extension.id);
    let enable_notices = extension.id == extensions::MEALS
        && extension.enabled
        && !enabled.contains(&extensions::NOTICES);
    let line = if !extension.available {
        Some(
            [extension.description, "지금은 사용할 수 없습니다."]
                .iter()
                .filter(|part| !part.is_empty())
                .copied()
                .collect::<Vec<_>>()
                .join(" "),
        )
    } else if enable_notices {
        Some(MEALS_NEED_NOTICES.to_owned())
    } else if dimmed {
        Some(NEEDS_SOURCE.to_owned())
    } else {
        Some(extension.description.to_owned()).filter(|line| !line.is_empty())
    };
    ExtensionRow {
        line,
        dimmed,
        enable_notices,
    }
}

/// The ⓘ of the extensions whose row promises something: what they read
/// and that they change nothing.
fn extension_hint(id: &str) -> Option<&'static str> {
    match id {
        extensions::EMAIL => Some(
            "네이버, 다음, Gmail, 서강대학교 메일을 이 기기에서 읽습니다. 메일함은 읽기만 하고 바꾸지 않습니다.",
        ),
        extensions::CLI => Some(
            "Claude Code 같은 AI 에이전트가 이 기기에서 할 일, 공지, 일정, 관심사, 메일을 읽을 수 있게 합니다. 아무것도 바꾸거나 내보내지 않습니다.",
        ),
        _ => None,
    }
}

/// The settings pane an extension owns, for its row's `설정 →`.
fn extension_pane(id: &str) -> Option<&'static nav::Item<Pane>> {
    nav::SETTINGS_PANES
        .iter()
        .find(|item| item.extension == Some(id))
}

/// Whether a switch change must first remove the OS login item: turning
/// `proactive` off, since a login item is OS state the flag cannot gate.
pub(crate) fn clears_login_item(id: &str, enabled: bool) -> bool {
    !enabled && id == extensions::PROACTIVE
}

/// Each pane's icon.
pub(crate) fn pane_icon(pane: Pane) -> Name {
    match pane {
        Pane::Extensions => Name::Extensions,
        Pane::General => Name::Sliders,
        Pane::Boards => Name::Boards,
        Pane::Cybercampus => Name::Campus,
        Pane::Mail => Name::Mail,
        Pane::Personalization => Name::Person,
        Pane::Ai => Name::Cpu,
        Pane::Notifications => Name::Bell,
        Pane::Agent => Name::Terminal,
        Pane::Data => Name::Database,
    }
}

/// The selection indicator gliding between the settings panes.
const PANE_GLIDE: &str = "settings-pane-glide";

pub(crate) fn pane_label(pane: Pane) -> &'static str {
    nav::SETTINGS_PANES
        .iter()
        .find(|item| item.id == pane)
        .map_or("", |item| item.label)
}

impl MainWindow {
    /// The settings page: the pane list, then the open pane under its title.
    pub(crate) fn settings(
        &mut self,
        current: Pane,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let enabled = self.enabled();
        let palette = theme::palette(cx);
        let width = window.viewport_size().width;
        let compact = width <= spacing::COMPACT_WIDTH;
        let narrow = width <= spacing::NARROW_WIDTH;
        let panes: Vec<_> = nav::panes(&enabled)
            .into_iter()
            .enumerate()
            .map(|(index, item)| {
                let active = item.id == current;
                let target = Page::Settings(item.id);
                // `.pane-item`: a button; GPUI has no `aria-current`, so the
                // open pane is selected and says 현재 페이지.
                let pane = div()
                    .id(("pane", index))
                    .test_support()
                    .tab_index(0)
                    .role(Role::Button)
                    .aria_label(item.label)
                    .aria_selected(active)
                    .when_some(a11y::current_description(active, None), |item, current| {
                        item.aria_description(current)
                    })
                    .min_h(px(30.))
                    .h_flex()
                    .items_center()
                    .gap(px(9.))
                    .px(px(10.))
                    .py(px(5.))
                    .rounded(radius::ROW)
                    .cursor_pointer()
                    .text_size(px(13.))
                    .whitespace_nowrap()
                    // The `PANE_GLIDE` indicator paints the selected background.
                    .when(active, |item| item.font_weight(crate::fonts::weight(600)))
                    .when(!active, |item| {
                        item.relative().child(motion::hover_layer(
                            "hover",
                            palette.hover,
                            radius::ROW,
                        ))
                    })
                    .focus_visible(|item| a11y::focus_ring(item, palette.accent))
                    .child(
                        icon(pane_icon(item.id))
                            .size(px(17.))
                            .flex_shrink_0()
                            .text_color(palette.accent),
                    )
                    .child(item.label)
                    // Changing panes preserves the save notice.
                    .on_press(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.page = target;
                        cx.notify();
                    }))
                    .glide_target(PANE_GLIDE, index, active);
                a11y::reveal(item.label, pane)
            })
            .collect();
        let body = match current {
            Pane::Extensions => self.extensions(false, cx).into_any_element(),
            Pane::General => self.general(true, compact, None, cx).into_any_element(),
            Pane::Notifications => self.notifications().into_any_element(),
            Pane::Agent => self.agent(cx).into_any_element(),
            Pane::Personalization => div()
                .children(self.personalization_pane().cloned())
                .into_any_element(),
            Pane::Ai => div().children(self.ai_pane().cloned()).into_any_element(),
            Pane::Mail => div().children(self.mail_pane().cloned()).into_any_element(),
            Pane::Data => self.data(window, cx).into_any_element(),
            Pane::Boards | Pane::Cybercampus => div()
                .v_flex()
                .children(self.board_panes().and_then(|panes| panes.feed.clone()))
                .children(self.board_panes().map(|panes| panes.sources.clone()))
                .into_any_element(),
        };
        let loading = self.snapshot.is_none() && self.error.is_none();
        div()
            .when(narrow, |layout| layout.v_flex().gap(px(18.)))
            .when(!narrow, |layout| layout.h_flex().items_start().gap_6())
            // Keyboard focus scrolls each part of the pane list and body into view.
            .child(
                div()
                    .flex_shrink_0()
                    .when(narrow, |nav| {
                        nav.h_flex()
                            .flex_wrap()
                            .gap_x_1()
                            .gap_y_0p5()
                            .pb_3()
                            .border_b_1()
                            .border_color(palette.line)
                    })
                    .when(!narrow, |nav| {
                        nav.v_flex().gap_0p5().w(if compact {
                            spacing::SETTINGS_NAV_COMPACT
                        } else {
                            spacing::SETTINGS_NAV
                        })
                    })
                    .child(
                        motion::glide(PANE_GLIDE)
                            .bg(palette.soft)
                            .rounded(radius::ROW),
                    )
                    .children(panes),
            )
            .child(
                div()
                    .v_flex()
                    .min_w_0()
                    .when(!narrow, |pane| pane.flex_1().max_w(spacing::SETTINGS_PANE))
                    .section(
                        "settings-title",
                        pane_title(pane_label(current), &self.pane_title_focus),
                    )
                    .when(loading, |pane| {
                        // `.loading`
                        pane.section(
                            "settings-loading",
                            a11y::live_status(
                                "settings-loading",
                                "저장된 설정을 불러오는 중입니다…",
                            )
                            .pb(px(25.))
                            .text_size(px(12.))
                            .text_color(palette.secondary),
                        )
                    })
                    .section("settings-body", body)
                    // The page stays while the pane changes; the pane fades in.
                    .enter(
                        SharedString::from(format!("settings-pane-{current:?}")),
                        Enter::fade(motion::ENTRY_FADE),
                    ),
            )
    }

    /// Saves the general settings with `change` applied to the stored ones.
    fn save(&mut self, change: impl FnOnce(&mut Settings), cx: &mut Context<Self>) {
        let locked = self.settings_locked();
        let Some(snapshot) = self.snapshot.as_ref().filter(|_| !locked) else {
            return;
        };
        let mut settings = snapshot.settings.clone();
        change(&mut settings);
        self.load(Some(Change::Save(settings)), cx);
        cx.notify();
    }

    /// 확장 기능; `compact` (the setup flow's) leaves out the footnote and
    /// the `설정 →` links.
    pub(crate) fn extensions(&self, compact: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(snapshot) = &self.snapshot else {
            return div();
        };
        let busy = self.busy;
        let enabled = self.enabled();
        div()
            .v_flex()
            .when(!compact, |pane| {
                pane.section(
                    "extensions-note",
                    footnote(
                        "꺼도 공지와 설정은 지워지지 않습니다.",
                        crate::theme::palette(cx),
                    ),
                )
            })
            .children(
                extension_groups(&snapshot.extensions)
                    .map(|(title, members)| {
                        let rows = members.into_iter().map(|extension| {
                            let id = extension.id;
                            let name = extension.display_name;
                            let shown = extension_row(extension, &enabled);
                            let mut row = Row::new(name);
                            if let Some(hint) = extension_hint(id) {
                                row = row.hint(Hint::new(name, hint));
                            }
                            if let Some(line) = shown.line {
                                row = row.detail(line);
                            }
                            if shown.dimmed {
                                row = row.dimmed();
                            }
                            let link = extension_pane(id).filter(|_| !compact && extension.enabled);
                            if let Some(item) = link {
                                let pane = item.id;
                                row = row.control(
                                    Button::new(SharedString::from(format!(
                                        "extension-settings-{id}"
                                    )))
                                    .link()
                                    .small()
                                    .label("설정")
                                    .child(icon(Name::Arrow).size(px(14.)))
                                    .accessibility_label(format!("{} 설정 열기", item.label))
                                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                        this.open_settings(pane, cx);
                                        cx.notify();
                                    })),
                                );
                            }
                            if shown.enable_notices {
                                row = row.control(
                                    Button::new("meals-enable-notices")
                                        .outline()
                                        .small()
                                        .label("서강대학교 공지 켜기")
                                        .disabled(busy)
                                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                            if !this.busy {
                                                this.load(
                                                    Some(Change::Extension(
                                                        extensions::NOTICES,
                                                        true,
                                                    )),
                                                    cx,
                                                );
                                                cx.notify();
                                            }
                                        })),
                                );
                            }
                            let row = row.control(
                                Switch::new(id)
                                    .checked(extension.enabled)
                                    .disabled(busy || !extension.available)
                                    .accessibility_label(format!("{name} 사용 설정"))
                                    .on_click(cx.listener(move |this, checked: &bool, _, cx| {
                                        if !this.busy {
                                            this.load(Some(Change::Extension(id, *checked)), cx);
                                            cx.notify();
                                        }
                                    })),
                            );
                            // Named for the view tests, which look inside a row.
                            div()
                                .id(SharedString::from(format!("extension-{id}")))
                                .test_support()
                                .child(row)
                        });
                        [
                            a11y::reveal(
                                format!("extension-title-{title}"),
                                group_title(title, None),
                            ),
                            a11y::reveal(
                                format!("extension-group-{title}"),
                                Group::new(title).rows(rows),
                            ),
                        ]
                    })
                    .into_iter()
                    .flatten(),
            )
    }

    /// 일반: theme, clock format, power mode and, with `rerun` (not in the
    /// setup flow's first step), 초기 설정.
    pub(crate) fn general(
        &self,
        rerun: bool,
        hide_segment_icons: bool,
        update_preference: Option<Entity<SetupUpdatePreference>>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let settings = self.snapshot.as_ref().map(|snapshot| &snapshot.settings);
        let disabled = settings.is_none() || self.settings_locked();
        let themes = THEMES.map(|theme| Segment {
            icon: theme.icon.filter(|_| !hide_segment_icons),
            ..theme
        });
        let current = |value: Option<&String>, segments: &[Segment<&'static str>]| {
            value.and_then(|value| {
                segments
                    .iter()
                    .find(|segment| segment.value == value)
                    .map(|segment| segment.value)
            })
        };
        let choices = Group::new("general-choices")
            .row(Row::new("화면 테마").control(segmented(
                "theme",
                "화면 테마",
                &themes,
                current(settings.map(|s| &s.theme), &themes),
                disabled,
                cx.listener(|this, theme: &&str, _, cx| {
                    let theme = (*theme).to_owned();
                    this.save(|settings| settings.theme = theme, cx);
                }),
                cx,
            )))
            .row(
                Row::new("시간 표시")
                    .detail(clock_sample(self.clock()))
                    .control(segmented(
                        "clock-format",
                        "시간 표시",
                        &CLOCK_FORMATS,
                        current(settings.map(|s| &s.clock_format), &CLOCK_FORMATS),
                        disabled,
                        cx.listener(|this, format: &&str, _, cx| {
                            let format = (*format).to_owned();
                            this.save(|settings| settings.clock_format = format, cx);
                        }),
                        cx,
                    )),
            )
            .row(
                Row::new("전원 모드")
                    .hint(Hint::new("전원 모드", ENERGY_HINT))
                    .control(segmented(
                        "energy-profile",
                        "전원 모드",
                        &ENERGY_PROFILES,
                        current(settings.map(|s| &s.energy_profile), &ENERGY_PROFILES),
                        disabled,
                        cx.listener(|this, profile: &&str, _, cx| {
                            let profile = (*profile).to_owned();
                            this.save(|settings| settings.energy_profile = profile, cx);
                        }),
                        cx,
                    )),
            )
            .rows(update_preference);
        // 초기 설정 is a group of its own.
        div()
            .v_flex()
            .section("general-choices", choices)
            .when(rerun, |pane| {
                pane.section(
                    "general-setup",
                    div().mt(px(14.)).child(
                        Group::new("general-setup").row(
                            Row::new("초기 설정")
                                .hint(Hint::new("초기 설정", SETUP_HINT))
                                .control(
                                    Button::new("setup-rerun")
                                        .outline()
                                        .small()
                                        .label("다시 실행")
                                        .disabled(settings.is_none() || self.busy)
                                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                            this.open_setup(cx)
                                        })),
                                ),
                        ),
                    ),
                )
            })
    }

    /// 알림·백그라운드: its two parts, each loading on its own.
    fn notifications(&self) -> impl IntoElement {
        div()
            .v_flex()
            .when_some(self.proactive_panes(), |pane, panes| {
                pane.section("background-settings", panes.background.clone())
                    .section("notification-settings", panes.notifications.clone())
            })
    }
}

/// The save notice (`.save-notice`): bottom right of the window, rising 8 px
/// as it appears and fading out as it leaves. Its key changes with every
/// notice so each one animates.
pub(crate) fn save_notice(
    shown: &motion::Presence<(SharedString, u64)>,
    cx: &App,
) -> impl IntoElement {
    let (notice, key) = shown.value.clone();
    let palette = theme::palette(cx);
    // A new notice is a new node (the key is in its ID), so each one is
    // announced (`aria-live="polite"`).
    div()
        .id("save-notice")
        .role(Role::Status)
        .aria_label(notice.clone())
        .test_support()
        .live(accesskit::Live::Polite)
        .absolute()
        .right(px(28.))
        .bottom(px(24.))
        .h_flex()
        .items_center()
        .gap(px(8.))
        .px(px(17.))
        .py(px(12.))
        .border_1()
        .border_color(palette.line)
        .rounded(px(5.))
        .bg(palette.surface)
        .text_color(palette.accent)
        .child(icon(Name::Check).size(px(15.)))
        .child(text::META.apply(div()).child(notice))
        .map(|notice| shown.fade_out(notice))
        .enter(("save-notice", key), Enter::fade(motion::FLY).from(0., 8.))
}

#[cfg(test)]
mod tests {
    use super::{
        clears_login_item, clock_sample, extension_group, extension_groups, extension_hint,
        extension_pane, extension_row, pane_icon, pane_label, ClockFormat, ExtensionInfo,
        ExtensionRow, Name, Pane, Segment, CLOCK_FORMATS, ENERGY_PROFILES, MEALS_NEED_NOTICES,
        NEEDS_SOURCE, THEMES,
    };
    use rhythm_core::extensions::{self, BUILT_IN};

    fn extension(id: &'static str, available: bool) -> ExtensionInfo {
        ExtensionInfo {
            id,
            display_name: id,
            description: "설명",
            available,
            enabled: false,
        }
    }

    /// The four groups in order, each keeping core's order (#742 D7).
    #[test]
    fn extensions_split_into_four_groups_in_core_order() {
        let list: Vec<_> = BUILT_IN
            .iter()
            .map(|built_in| extension(built_in.id, true))
            .collect();
        let groups: Vec<(&str, Vec<&str>)> = extension_groups(&list)
            .into_iter()
            .map(|(title, members)| (title, members.iter().map(|e| e.id).collect()))
            .collect();
        assert_eq!(
            groups,
            [
                (
                    "받아 볼 소식",
                    vec!["sogang_notices", "cybercampus", "email"]
                ),
                ("오늘 화면", vec!["recommendations", "week"]),
                (
                    "페이지",
                    vec!["search", "saved", "calendar", "studium", "meals"]
                ),
                ("연결과 자동화", vec!["ai", "proactive", "cli"]),
            ]
        );
        // An extension nobody placed yet still shows, under 페이지.
        assert_eq!(extension_group("future"), 2);
    }

    fn row(id: &'static str, on: bool, enabled: &[&str]) -> ExtensionRow {
        extension_row(
            &ExtensionInfo {
                enabled: on,
                ..extension(id, true)
            },
            enabled,
        )
    }

    #[test]
    fn source_dependent_rows_dim_while_no_source_is_on() {
        for id in ["search", "saved", "recommendations", "week", "ai"] {
            assert_eq!(
                row(id, false, &["email", "calendar"]),
                ExtensionRow {
                    line: Some(NEEDS_SOURCE.into()),
                    dimmed: true,
                    enable_notices: false,
                },
                "{id}"
            );
            for source in ["sogang_notices", "cybercampus"] {
                assert_eq!(
                    row(id, false, &[source]),
                    ExtensionRow {
                        line: Some("설명".into()),
                        dimmed: false,
                        enable_notices: false,
                    },
                    "{id} with {source}"
                );
            }
        }
        for id in ["calendar", "studium", "meals", "proactive", "cli", "email"] {
            assert!(!row(id, false, &[]).dimmed, "{id}");
        }
    }

    #[test]
    fn meals_on_without_notices_offers_to_turn_them_on() {
        assert_eq!(
            row("meals", true, &["meals"]),
            ExtensionRow {
                line: Some(MEALS_NEED_NOTICES.into()),
                dimmed: false,
                enable_notices: true,
            }
        );
        assert!(!row("meals", true, &["meals", "sogang_notices"]).enable_notices);
        assert!(!row("meals", false, &[]).enable_notices);
    }

    #[test]
    fn an_empty_description_shows_no_line() {
        let empty = ExtensionInfo {
            description: "",
            ..extension("search", true)
        };
        assert_eq!(extension_row(&empty, &["sogang_notices"]).line, None);
    }

    #[test]
    fn an_unavailable_extension_says_so_after_its_description() {
        let line = |extension: &ExtensionInfo| extension_row(extension, &["sogang_notices"]).line;
        assert_eq!(
            line(&extension("ai", false)).as_deref(),
            Some("설명 지금은 사용할 수 없습니다.")
        );
        let empty = ExtensionInfo {
            description: "",
            ..extension("search", false)
        };
        assert_eq!(line(&empty).as_deref(), Some("지금은 사용할 수 없습니다."));
    }

    #[test]
    fn mail_and_the_agent_carry_their_promises_in_the_hint() {
        assert!(extension_hint(extensions::EMAIL)
            .is_some_and(|hint| hint.contains("읽기만 하고 바꾸지 않습니다")));
        assert!(extension_hint(extensions::CLI)
            .is_some_and(|hint| hint.contains("아무것도 바꾸거나 내보내지 않습니다")));
        assert_eq!(extension_hint(extensions::SEARCH), None);
    }

    #[test]
    fn extensions_link_to_the_panes_they_own() {
        let pane = |id| extension_pane(id).map(|item| item.id);
        assert_eq!(pane(extensions::NOTICES), Some(Pane::Boards));
        assert_eq!(pane(extensions::CYBERCAMPUS), Some(Pane::Cybercampus));
        assert_eq!(pane(extensions::EMAIL), Some(Pane::Mail));
        assert_eq!(
            pane(extensions::RECOMMENDATIONS),
            Some(Pane::Personalization)
        );
        assert_eq!(pane(extensions::AI), Some(Pane::Ai));
        assert_eq!(pane(extensions::PROACTIVE), Some(Pane::Notifications));
        assert_eq!(pane(extensions::CLI), Some(Pane::Agent));
        assert_eq!(pane(extensions::SEARCH), None);
        assert_eq!(pane(extensions::MEALS), None);
    }

    #[test]
    fn only_turning_proactive_off_clears_the_login_item() {
        assert!(clears_login_item("proactive", false));
        assert!(!clears_login_item("proactive", true));
        assert!(!clears_login_item("ai", false));
        assert!(!clears_login_item("sogang_notices", false));
    }

    #[test]
    fn the_clock_sample_follows_the_format() {
        assert_eq!(clock_sample(ClockFormat::Twelve), "오후 9:30");
        assert_eq!(clock_sample(ClockFormat::TwentyFour), "21:30");
    }

    #[test]
    fn general_choices_match_the_stored_values() {
        let values = |segments: &[Segment<&'static str>]| -> Vec<(&str, &str)> {
            segments
                .iter()
                .map(|segment| (segment.value, segment.label))
                .collect()
        };
        assert_eq!(
            values(&THEMES),
            [("light", "라이트"), ("dark", "다크"), ("system", "시스템")]
        );
        assert_eq!(
            values(&CLOCK_FORMATS),
            [("12h", "12시간"), ("24h", "24시간")]
        );
        assert_eq!(
            values(&ENERGY_PROFILES),
            [
                ("eco", "절전"),
                ("balanced", "균형"),
                ("performance", "성능")
            ]
        );
    }

    #[test]
    fn panes_carry_their_icons() {
        assert_eq!(pane_icon(Pane::General), Name::Sliders);
        assert_eq!(pane_icon(Pane::Cybercampus), Name::Campus);
        assert_eq!(pane_icon(Pane::Personalization), Name::Person);
        assert_eq!(pane_icon(Pane::Ai), Name::Cpu);
        assert_eq!(pane_icon(Pane::Data), Name::Database);
    }

    #[test]
    fn panes_are_titled_with_their_labels() {
        assert_eq!(pane_label(Pane::Extensions), "확장 기능");
        assert_eq!(pane_label(Pane::Data), "데이터 및 정보");
    }
}
