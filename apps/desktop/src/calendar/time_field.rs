use crate::clock::ClockFormat;
use gpui_kit::{
    component::{
        searchable_list::SearchableListItem,
        select::{Select, SelectEvent, SelectState},
        Sizable as _, StyledExt as _,
    },
    prelude::FluentBuilder as _,
    *,
};
use jiff::civil::Time;

/// The minute select's step; a stored minute between steps is offered too.
const MINUTE_STEP: usize = 5;

#[derive(Debug)]
struct TimeValue(Option<Time>);

impl TimeValue {
    fn new(time: Option<&str>) -> Self {
        // `HH:MM` only: jiff's parser also reads seconds, which `value`
        // would drop.
        Self(time.and_then(|value| {
            value
                .parse::<Time>()
                .ok()
                .filter(|time| time.strftime("%H:%M").to_string() == value)
        }))
    }

    /// The hour from 0 to 23, whatever the clock setting: the 12-hour
    /// choices carry 오전/오후 in their titles, not in a separate control.
    fn hour(&self) -> Option<i64> {
        self.0.map(|time| i64::from(time.hour()))
    }

    fn minute(&self) -> i8 {
        self.0.map_or(0, |time| time.minute())
    }

    fn set_hour(&mut self, hour: Option<i64>) {
        self.0 =
            hour.and_then(|hour| Time::new(i8::try_from(hour).ok()?, self.minute(), 0, 0).ok());
    }

    fn set_minute(&mut self, minute: i64) {
        self.0 = self
            .0
            .and_then(|time| time.with().minute(i8::try_from(minute).ok()?).build().ok());
    }

    fn value(&self) -> Option<String> {
        self.0.map(|time| time.strftime("%H:%M").to_string())
    }
}

/// The hour choices, valued 0 to 23: `오전 12시` … `오후 11시` in 12-hour
/// form, `0시` … `23시` in 24-hour form, after 시간 없음 when it is allowed.
fn hour_choices(clock: ClockFormat, optional: bool) -> Vec<Choice> {
    optional
        .then(|| Choice::new(None, "시간 없음"))
        .into_iter()
        .chain((0..24).map(|hour| {
            let title = match clock {
                ClockFormat::Twelve => format!(
                    "{} {}시",
                    if hour < 12 { "오전" } else { "오후" },
                    match hour % 12 {
                        0 => 12,
                        hour => hour,
                    }
                ),
                ClockFormat::TwentyFour => format!("{hour}시"),
            };
            Choice::new(Some(hour), title)
        }))
        .collect()
}

/// `00분` … `55분` in five-minute steps, plus `current` in its place when
/// it falls between them, so opening and saving keeps a stored 18:07.
fn minute_choices(current: i8) -> Vec<Choice> {
    let current = i64::from(current);
    let mut minutes: Vec<i64> = (0..60).step_by(MINUTE_STEP).collect();
    if let Err(at) = minutes.binary_search(&current) {
        minutes.insert(at, current);
    }
    minutes
        .into_iter()
        .map(|minute| Choice::new(Some(minute), format!("{minute:02}분")))
        .collect()
}

#[derive(Clone, PartialEq)]
pub(super) struct Choice {
    value: Option<i64>,
    title: SharedString,
}

impl Choice {
    pub(super) fn new(value: Option<i64>, title: impl Into<SharedString>) -> Self {
        Self {
            value,
            title: title.into(),
        }
    }
}

impl SearchableListItem for Choice {
    type Value = Option<i64>;

    fn title(&self) -> SharedString {
        self.title.clone()
    }

    fn value(&self) -> &Self::Value {
        &self.value
    }
}

pub(super) struct Filter {
    pub(super) state: Entity<SelectState<Vec<Choice>>>,
    shown: Vec<Choice>,
}

impl Filter {
    pub(super) fn new(window: &mut Window, cx: &mut App) -> Self {
        Self {
            state: cx.new(|cx| SelectState::new(Vec::new(), None, window, cx)),
            shown: Vec::new(),
        }
    }

    pub(super) fn sync(
        &mut self,
        items: Vec<Choice>,
        value: Option<i64>,
        window: &mut Window,
        cx: &mut App,
    ) {
        if self.shown != items {
            self.state
                .update(cx, |state, cx| state.set_items(items.clone(), window, cx));
            self.shown = items;
        }
        if self.state.read(cx).selected_value() != Some(&value) {
            self.state
                .update(cx, |state, cx| state.set_selected_value(&value, window, cx));
        }
    }
}

pub(crate) struct TimeChanged(pub(crate) Option<String>);
impl EventEmitter<TimeChanged> for TimeField {}

pub(crate) struct TimeField {
    time: TimeValue,
    hour: Filter,
    minute: Filter,
    clock: ClockFormat,
    optional: bool,
    disabled: bool,
    /// The group's name (`aria-label`), such as 시작 시간.
    label: Option<SharedString>,
    _subscriptions: [Subscription; 2],
}

impl TimeField {
    pub(crate) fn new(
        time: Option<&str>,
        optional: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let hour = Filter::new(window, cx);
        let minute = Filter::new(window, cx);
        let subscriptions = [
            cx.subscribe(
                &hour.state,
                |this, _, event: &SelectEvent<Vec<Choice>>, cx| {
                    let SelectEvent::Confirm(Some(hour)) = event else {
                        return;
                    };
                    if !this.disabled {
                        this.time.set_hour(*hour);
                        this.changed(cx);
                    }
                },
            ),
            cx.subscribe(
                &minute.state,
                |this, _, event: &SelectEvent<Vec<Choice>>, cx| {
                    let SelectEvent::Confirm(Some(Some(minute))) = event else {
                        return;
                    };
                    if !this.disabled {
                        this.time.set_minute(*minute);
                        this.changed(cx);
                    }
                },
            ),
        ];
        Self {
            time: TimeValue::new(time),
            hour,
            minute,
            clock: ClockFormat::Twelve,
            optional,
            disabled: false,
            label: None,
            _subscriptions: subscriptions,
        }
    }

    pub(crate) fn labelled(mut self, label: impl Into<SharedString>) -> Self {
        self.label = Some(label.into());
        self
    }

    /// Updates the displayed `HH:MM` when the stored time changes.
    pub(crate) fn set_value(&mut self, time: Option<&str>, cx: &mut Context<Self>) {
        if self.time.value().as_deref() != time {
            self.time = TimeValue::new(time);
            cx.notify();
        }
    }

    pub(crate) fn configure(&mut self, clock: ClockFormat, disabled: bool, cx: &mut Context<Self>) {
        if self.clock != clock || self.disabled != disabled {
            self.clock = clock;
            self.disabled = disabled;
            cx.notify();
        }
    }

    fn changed(&self, cx: &mut Context<Self>) {
        cx.emit(TimeChanged(self.time.value()));
        cx.notify();
    }
}

impl Render for TimeField {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.hour.sync(
            hour_choices(self.clock, self.optional),
            self.time.hour(),
            window,
            cx,
        );
        self.minute.sync(
            minute_choices(self.time.minute()),
            Some(i64::from(self.time.minute())),
            window,
            cx,
        );
        div()
            .id("time-field")
            .when_some(self.label.clone(), |field, label| {
                field.role(Role::Group).aria_label(label)
            })
            .h_flex()
            .flex_none()
            .items_center()
            .gap(px(6.))
            .child(
                Select::new(&self.hour.state)
                    .small()
                    .w(px(88.))
                    .accessibility_label("시")
                    .disabled(self.disabled),
            )
            .child(
                Select::new(&self.minute.state)
                    .small()
                    .w(px(62.))
                    .accessibility_label("분")
                    .disabled(self.disabled || self.time.0.is_none()),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::{hour_choices, minute_choices, Choice, TimeValue};
    use crate::clock::ClockFormat::{Twelve, TwentyFour};
    use gpui_kit::component::searchable_list::SearchableListItem as _;

    fn titled(choices: &[Choice]) -> Vec<(Option<i64>, String)> {
        choices
            .iter()
            .map(|choice| (*choice.value(), choice.title().to_string()))
            .collect()
    }

    #[test]
    fn twelve_hour_choices_carry_the_meridiem_and_map_to_the_day_hour() {
        let choices = titled(&hour_choices(Twelve, true));
        assert_eq!(choices.len(), 25);
        assert_eq!(choices[0], (None, "시간 없음".into()));
        for (value, title) in [
            (0, "오전 12시"),
            (1, "오전 1시"),
            (11, "오전 11시"),
            (12, "오후 12시"),
            (13, "오후 1시"),
            (18, "오후 6시"),
            (23, "오후 11시"),
        ] {
            assert_eq!(choices[value + 1], (Some(value as i64), title.into()));
        }
        assert_eq!(
            titled(&hour_choices(Twelve, false))[0],
            (Some(0), "오전 12시".into())
        );
    }

    #[test]
    fn twenty_four_hour_choices_are_plain_hours() {
        let choices = titled(&hour_choices(TwentyFour, true));
        assert_eq!(choices.len(), 25);
        assert_eq!(choices[1], (Some(0), "0시".into()));
        assert_eq!(choices[19], (Some(18), "18시".into()));
        assert_eq!(choices[24], (Some(23), "23시".into()));
        assert_eq!(hour_choices(TwentyFour, false).len(), 24);
    }

    #[test]
    fn minutes_step_by_five_and_keep_a_stored_minute_between_steps() {
        let on_step = titled(&minute_choices(30));
        assert_eq!(on_step.len(), 12);
        assert_eq!(on_step[0], (Some(0), "00분".into()));
        assert_eq!(on_step[1], (Some(5), "05분".into()));
        assert_eq!(on_step[11], (Some(55), "55분".into()));
        let off_step = titled(&minute_choices(7));
        assert_eq!(off_step.len(), 13);
        assert_eq!(
            off_step[1..4],
            [
                (Some(5), "05분".into()),
                (Some(7), "07분".into()),
                (Some(10), "10분".into()),
            ]
        );
        assert_eq!(titled(&minute_choices(59))[12], (Some(59), "59분".into()));
    }

    #[test]
    fn an_hour_choice_keeps_the_stored_minute_and_none_clears_the_time() {
        let mut time = TimeValue::new(Some("18:07"));
        assert_eq!(time.hour(), Some(18));
        assert_eq!(time.minute(), 7);
        time.set_hour(Some(0));
        assert_eq!(time.value().as_deref(), Some("00:07"));
        time.set_hour(Some(12));
        assert_eq!(time.value().as_deref(), Some("12:07"));
        time.set_minute(45);
        assert_eq!(time.value().as_deref(), Some("12:45"));
        time.set_hour(None);
        assert_eq!(time.value(), None);
        time.set_minute(15);
        assert_eq!(time.value(), None);
        time.set_hour(Some(21));
        assert_eq!(time.value().as_deref(), Some("21:00"));
    }

    #[test]
    fn only_a_plain_hh_mm_value_is_read() {
        assert_eq!(
            TimeValue::new(Some("09:30")).value().as_deref(),
            Some("09:30")
        );
        assert_eq!(TimeValue::new(Some("09:30:15")).value(), None);
        assert_eq!(TimeValue::new(Some("9:30")).value(), None);
        assert_eq!(TimeValue::new(None).value(), None);
    }
}
