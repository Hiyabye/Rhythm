//! The 오늘 content of `ArchiveView.svelte`.

use super::{format, Today, TodayEvent};
use crate::{
    icon::{icon, Name},
    nav::Pane,
    theme::{self, radius, spacing, text, Palette},
};
use chrono::{DateTime, Local};
use gpui_kit::{
    base::Disableable as _,
    component::{
        button::{Button, ButtonVariants as _},
        Selectable as _, Sizable as _, StyledExt as _,
    },
    prelude::FluentBuilder as _,
    *,
};
use rhythm_core::storage::personalization::{
    PersonalizationRecommendations, PersonalizedRecommendation,
};

impl Render for Today {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = theme::palette(cx);
        if !self.recommendations && !self.week {
            return self.blank(cx);
        }
        div()
            .v_flex()
            .gap(spacing::BLOCK_GAP)
            .when(self.archive_empty, |this| this.child(first_run(palette)))
            .when(self.recommendations, |this| {
                this.when_some(self.error.clone(), |this, error| {
                    this.child(div().text_color(palette.danger).child(error))
                })
                .when_some(self.picks.as_ref(), |this, picks| {
                    if picks.items.is_empty() {
                        this.when(self.error.is_none(), |this| {
                            this.child(self.empty(picks.has_preferences, cx))
                        })
                    } else {
                        this.child(self.picks(picks, window, cx))
                    }
                })
            })
    }
}

impl Today {
    fn blank(&self, cx: &mut Context<Self>) -> Div {
        let palette = theme::palette(cx);
        div()
            .v_flex()
            .items_center()
            .justify_center()
            .min_h(px(430.))
            .px_6()
            .text_center()
            .child(
                div()
                    .mb_4()
                    .text_color(palette.secondary)
                    .child(icon(Name::Extensions).size(px(30.))),
            )
            .child(text::HEADLINE.apply(div()).mb_2().child("오늘을 채울 확장 기능을 켜 보세요"))
            .child(
                div()
                    .max_w(px(360.))
                    .text_color(palette.secondary)
                    .child("Rhythm은 필요한 기능만 켜서 씁니다. 학교 공지나 사이버캠퍼스를 연결하고, 나를 위한 소식이나 앞으로 7일을 켜면 이곳에 나타납니다."),
            )
            .child(
                Button::new("open-extensions")
                    .mt_6()
                    .outline()
                    .label("확장 기능 열기")
                    .child(icon(Name::Arrow).size(px(16.)))
                    .on_click(cx.listener(|_, _: &ClickEvent, _, cx| {
                        cx.emit(TodayEvent::Settings(Pane::Extensions));
                    })),
            )
    }

    fn empty(&self, has_preferences: bool, cx: &mut Context<Self>) -> Div {
        let palette = theme::palette(cx);
        div()
            .v_flex()
            .items_start()
            .gap_2()
            .child(text::HEADLINE.apply(div()).child("나를 위한 소식"))
            .child(
                div()
                    .text_color(palette.secondary)
                    .child(format::empty_message(self.sources_on, has_preferences)),
            )
            .when(!has_preferences, |this| {
                this.child(personalization_link(cx))
            })
    }

    fn picks(
        &self,
        picks: &PersonalizationRecommendations,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let palette = theme::palette(cx);
        let now = Local::now();
        div()
            .v_flex()
            .child(
                div()
                    .h_flex()
                    .flex_wrap()
                    .items_baseline()
                    .gap_x(px(10.))
                    .gap_y(px(4.))
                    .pb_2()
                    .border_b_1()
                    .border_color(palette.line)
                    .child(text::HEADLINE.apply(div()).child("나를 위한 소식"))
                    .child(
                        text::META
                            .apply(div())
                            .flex_1()
                            .text_color(palette.secondary)
                            .child(format::note(picks.has_preferences)),
                    )
                    .when(!picks.has_preferences, |this| {
                        this.child(personalization_link(cx))
                    }),
            )
            .children(
                picks
                    .items
                    .iter()
                    .map(|pick| self.row(pick, &now, window, cx)),
            )
    }

    fn row(
        &self,
        pick: &PersonalizedRecommendation,
        now: &DateTime<Local>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let palette = theme::palette(cx);
        let item = &pick.item;
        let id = item.id;
        let key = id as u64;
        let group = SharedString::from(format!("today-pick-{id}"));
        let focus =
            window.use_keyed_state(("today-pick-focus", key), cx, |_, cx| cx.focus_handle());
        let focus = focus.read(cx);
        let focused = focus.contains_focused(window, cx);
        let family = self
            .sources
            .iter()
            .find(|source| source.definition.id == item.source_id)
            .map_or("other", |source| source.definition.family.as_str());
        let read_status = if item.is_read {
            "읽음"
        } else {
            "읽지 않음"
        };
        div()
            .id(("today-pick", key))
            .track_focus(focus)
            .group(group.clone())
            .h_flex()
            .relative()
            .items_center()
            .gap_3()
            .py_1()
            .pr_2()
            .min_h(px(38.))
            .border_b_1()
            .border_color(palette.line)
            .cursor_pointer()
            .hover(|this| this.bg(palette.hover))
            .on_click(cx.listener(move |_, _: &ClickEvent, _, cx| cx.emit(TodayEvent::Open(id))))
            .child(
                text::TITLE
                    .apply(div().id(("today-open", key)))
                    .flex_1()
                    .min_w_0()
                    .h_flex()
                    .items_center()
                    .gap(px(5.))
                    .pl_2()
                    .py_1()
                    .rounded(radius::ROW)
                    .tab_index(0)
                    .role(accesskit::Role::Button)
                    .aria_label(item.title.clone())
                    .aria_description(read_status)
                    .focus_visible(|this| this.bg(palette.soft))
                    .on_click(cx.listener(move |_, _: &ClickEvent, _, cx| {
                        cx.stop_propagation();
                        cx.emit(TodayEvent::Open(id));
                    }))
                    .child(
                        div()
                            .size(px(7.))
                            .flex_shrink_0()
                            .rounded_full()
                            .when(!item.is_read, |this| this.bg(palette.accent)),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .when(!item.is_read, |this| {
                                this.font_weight(crate::fonts::weight(650))
                            })
                            .child(item.title.clone()),
                    ),
            )
            .child(
                text::META
                    .apply(div())
                    .id(("today-meta", key))
                    .h_flex()
                    .justify_end()
                    .flex_shrink_0()
                    .items_center()
                    .min_w(px(172.))
                    .max_w(relative(0.65))
                    .gap(px(6.))
                    .text_color(palette.secondary)
                    .when(focused, |this| this.opacity(0.))
                    .group_hover(group.clone(), |this| this.opacity(0.))
                    .when_some(pick.feedback.as_deref(), |this, feedback| {
                        this.child(
                            div()
                                .flex_shrink_0()
                                .font_weight(crate::fonts::weight(600))
                                .text_color(palette.accent)
                                .child(if feedback == "interested" {
                                    "관심"
                                } else {
                                    "관심 없음"
                                }),
                        )
                    })
                    .child(
                        div()
                            .size(px(8.))
                            .flex_shrink_0()
                            .rounded(radius::BAR)
                            .bg(palette.family_color(family)),
                    )
                    .child(
                        div()
                            .max_w(px(148.))
                            .truncate()
                            .child(item.source_name.clone()),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .min_w(px(56.))
                            .text_right()
                            .child(format::pick_date(Some(&item.published_at), now)),
                    ),
            )
            .child(
                div()
                    .id(("today-feedback", key))
                    .absolute()
                    .right_2()
                    .top_0()
                    .h_full()
                    .h_flex()
                    .items_center()
                    .gap_1()
                    .when(!focused, |this| this.opacity(0.))
                    .group_hover(group, |this| this.opacity(1.))
                    // Also consumes clicks between the chips or while a write is pending.
                    .on_click(|_, _, cx| cx.stop_propagation())
                    .children(
                        [
                            ("interested", "관심 있어요"),
                            ("not_interested", "관심 없어요"),
                        ]
                        .map(|(value, label)| {
                            let pressed = pick.feedback.as_deref() == Some(value);
                            Button::new((value, key))
                                .small()
                                .ghost()
                                .label(label)
                                .accessibility_label(format!("{} {label}", item.title))
                                .selected(pressed)
                                .toggled(pressed)
                                .disabled(self.pending.contains(&id))
                                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                    cx.stop_propagation();
                                    this.set_feedback(id, (!pressed).then(|| value.into()), cx);
                                }))
                        }),
                    ),
            )
    }
}

fn personalization_link(cx: &mut Context<Today>) -> Button {
    Button::new("today-personalization")
        .small()
        .link()
        .label("관심 분야 설정")
        .on_click(cx.listener(|_, _: &ClickEvent, _, cx| {
            cx.emit(TodayEvent::Settings(Pane::Personalization));
        }))
}

fn first_run(palette: &Palette) -> Div {
    let steps = [
        "설정 → 확장 기능에서 서강대학교 공지나 사이버캠퍼스를 켭니다.",
        "서강대학교 공지를 켜면 Rhythm이 열려 있는 동안 30분마다 서버의 공지 피드를 받습니다. 사이버캠퍼스는 게시판 설정에서 새로고침을 누르거나 자동 동기화를 켰을 때만 가져옵니다.",
        "AI 분류, 알림·백그라운드 같은 기능도 확장 기능에서 켤 수 있습니다. 켜도 Rhythm이 실행 중이고 기기가 절전 상태가 아닐 때만 동작합니다.",
    ];
    // 초기 설정 열기 comes with SetupFlow (#351).
    div()
        .v_flex()
        .gap_2()
        .max_w(spacing::SETTINGS_PANE)
        .px_5()
        .py_4()
        .border_1()
        .border_color(palette.line)
        .rounded(radius::CARD)
        .bg(palette.pane)
        .text_color(palette.text_2)
        .child(text::HEADLINE.apply(div()).text_color(palette.text).child("Rhythm 시작하기"))
        .child("Rhythm은 공지를 이 기기에 보관하므로 인터넷 없이도 읽고 검색할 수 있습니다. 계정과 클라우드 없이 자료와 설정을 모두 이 기기에만 저장합니다.")
        .child(
            div()
                .v_flex()
                .children(steps.into_iter().enumerate().map(|(index, step)| {
                    div()
                        .h_flex()
                        .items_start()
                        .gap_2()
                        .child(div().flex_shrink_0().child(format!("{}.", index + 1)))
                        .child(div().flex_1().min_w_0().child(step))
                })),
        )
        .child("데이터 저장 위치는 설정 → 데이터 및 정보에서 확인할 수 있습니다.")
}
