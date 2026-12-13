use crate::clock::ClockFormat;
use gpui_kit::{
    base::Disableable as _,
    component::{
        button::{Button, ButtonGroup},
        searchable_list::SearchableListItem,
        select::{Select, SelectEvent, SelectState},
        Selectable as _, Sizable as _, StyledExt as _,
    },
    prelude::FluentBuilder as _,
    *,
};
use jiff::civil::Time;

#[derive(Debug)]
struct TimeValue {
    time: Option<Time>,
    // Retain the explicit choice while the hour is unset.
    pm_choice: bool,
}

impl TimeValue {
    fn new(time: Option<&str>) -> Self {
        Self {
            // `HH:MM` only: jiff's parser also reads seconds, which `value`
            // would drop.
            time: time.and_then(|value| {
                value
                    .parse::<Time>()
                    .ok()
                    .filter(|time| time.strftime("%H:%M").to_string() == value)
            }),
            pm_choice: false,
        }
    }

    fn pm(&self) -> bool {
        self.time.map_or(self.pm_choice, |time| time.hour() >= 12)
    }

    fn hour(&self, clock: ClockFormat) -> Option<i64> {
        self.time.map(|time| match clock {
            ClockFormat::Twelve => match time.hour() % 12 {
                0 => 12,
                hour => i64::from(hour),
            },
            ClockFormat::TwentyFour => i64::from(time.hour()),
        })
    }

    fn minute(&self) -> i8 {
        self.time.map_or(0, |time| time.minute())
    }

    fn set_hour(&mut self, hour: Option<i64>, clock: ClockFormat) {
        self.time = hour.and_then(|hour| {
            let hour = match clock {
                ClockFormat::Twelve => hour % 12 + if self.pm() { 12 } else { 0 },
                ClockFormat::TwentyFour => hour,
            };
            Time::new(i8::try_from(hour).ok()?, self.minute(), 0, 0).ok()
        });
    }

    fn set_pm(&mut self, pm: bool) {
        self.pm_choice = pm;
        if let Some(time) = self.time {
            self.time = time
                .with()
                .hour(time.hour() % 12 + if pm { 12 } else { 0 })
                .build()
                .ok();
        }
    }

    fn set_minute(&mut self, minute: i64) {
        self.time = self
            .time
            .and_then(|time| time.with().minute(i8::try_from(minute).ok()?).build().ok());
    }

    fn value(&self) -> Option<String> {
        self.time.map(|time| time.strftime("%H:%M").to_string())
    }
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
                        this.time.set_hour(*hour, this.clock);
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
        let twelve = self.clock == ClockFormat::Twelve;
        let hours = if twelve { 1..=12 } else { 0..=23 };
        self.hour.sync(
            self.optional
                .then(|| Choice::new(None, "시간 없음"))
                .into_iter()
                .chain(hours.map(|hour| Choice::new(Some(hour), format!("{hour}시"))))
                .collect(),
            self.time.hour(self.clock),
            window,
            cx,
        );
        self.minute.sync(
            (0..60)
                .map(|minute| Choice::new(Some(minute), format!("{minute:02}분")))
                .collect(),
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
            .when(twelve, |row| {
                row.child(
                    ButtonGroup::new("calendar-meridiem")
                        .small()
                        .outline()
                        .disabled(self.disabled)
                        .children([(false, "오전"), (true, "오후")].map(|(pm, label)| {
                            Button::new(label)
                                .label(label)
                                .selected(pm == self.time.pm())
                                .disabled(self.disabled)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.time.set_pm(pm);
                                    this.changed(cx);
                                }))
                        })),
                )
            })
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
                    .disabled(self.disabled || self.time.time.is_none()),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::TimeValue;
    use crate::clock::ClockFormat::{Twelve, TwentyFour};

    #[test]
    fn twelve_hour_toggle_converts_midnight_and_noon_and_remembers_a_choice() {
        let mut time = TimeValue::new(None);
        assert_eq!(time.hour(Twelve), None);
        time.set_hour(Some(12), Twelve);
        assert_eq!(time.value().as_deref(), Some("00:00"));
        time.set_pm(true);
        assert_eq!(time.value().as_deref(), Some("12:00"));
        time.set_hour(None, Twelve);
        assert_eq!(time.value(), None);
        time.set_pm(true);
        time.set_hour(Some(9), Twelve);
        time.set_minute(7);
        assert_eq!(time.value().as_deref(), Some("21:07"));
        assert_eq!(time.hour(Twelve), Some(9));
        assert_eq!(time.hour(TwentyFour), Some(21));
    }

    #[test]
    fn twenty_four_hour_choice_is_independent_of_meridiem_and_clears_minutes() {
        let mut time = TimeValue::new(Some("23:45"));
        assert!(time.pm());
        time.set_hour(Some(0), TwentyFour);
        assert_eq!(time.value().as_deref(), Some("00:45"));
        time.set_hour(Some(12), TwentyFour);
        assert_eq!(time.value().as_deref(), Some("12:45"));
        time.set_hour(None, TwentyFour);
        time.set_minute(15);
        assert_eq!(time.value(), None);
        time.set_hour(Some(23), TwentyFour);
        assert_eq!(time.value().as_deref(), Some("23:00"));
    }
}
