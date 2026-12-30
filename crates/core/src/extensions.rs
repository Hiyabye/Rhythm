use crate::storage::Store;
use serde::Serialize;

pub const NOTICES: &str = "sogang_notices";
pub const CYBERCAMPUS: &str = "cybercampus";
pub const SEARCH: &str = "search";
pub const SAVED: &str = "saved";
pub const RECOMMENDATIONS: &str = "recommendations";
pub const WEEK: &str = "week";
pub const CALENDAR: &str = "calendar";
pub const AI: &str = "ai";
pub const PROACTIVE: &str = "proactive";
pub const STUDIUM: &str = "studium";
pub const MEALS: &str = "meals";
pub const CLI: &str = "cli";
pub const EMAIL: &str = "email";
pub const DDAY: &str = "dday";

#[derive(Serialize)]
pub struct ExtensionInfo {
    pub id: &'static str,
    pub display_name: &'static str,
    pub description: &'static str,
    pub available: bool,
    pub enabled: bool,
}

/// Work an extension owns and that its disable stops or settles.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Work {
    /// The archive job controller. A disable cancels only a job the extension
    /// owns: `Controller::cancel_owned_by`.
    Archive,
    /// The feed sync.
    Feed,
    /// Bodies of opened feed notices.
    Bodies,
    /// The Studium generation. Its disable also needs the view close ticket
    /// and `studium::jobs::finish_disable`, which `App::set_extension` runs.
    Studium,
    /// The mail sync, explicit or automatic (#586).
    Mail,
}

/// A background loop an extension owns. It runs only while the extension is
/// on: `App::start` and an enable start it, a disable stops and joins it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Loop {
    /// The classification loop and its embedding process.
    Classifier,
    /// The feed timer: at launch, then every 30 minutes (#177 P2).
    Feed,
    /// The proactive scheduler: Cybercampus source tasks, notice
    /// notifications and todo reminders.
    Scheduler,
    /// The automatic mail sync every 15 minutes. Besides its extension it
    /// runs only while `mail_preferences.auto_sync` is on (`App::match_loops`).
    Mail,
}

/// Activation tokens a disable clears: one-use records that would otherwise
/// let a stale notification act after the extension was turned off.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tokens {
    StudiumAlerts,
    CalendarReminders,
    /// The new-mail click tokens and the mail waiting to be announced.
    MailNotifications,
}

/// The one static declaration of an extension. Extension-specific lifecycle
/// is data here; `Registry`, `App::set_extension` and `Store::set_enabled`
/// read it and name no extension (`docs/ARCHITECTURE.md` "Core and extensions").
pub struct Extension {
    pub id: &'static str,
    pub display_name: &'static str,
    /// A short noun line for the 확장 기능 row, or empty where the name says
    /// it all (#742).
    pub description: &'static str,
    /// Signalled by `Registry::set` under the Store lock when this turns off,
    /// in order.
    pub cancels: &'static [Work],
    /// What `App::set_extension` awaits after that lock is released, in order.
    pub settles: &'static [Work],
    /// Background loops that run only while this is on.
    pub runs: &'static [Loop],
    /// Cleared in the same transaction that records the disable.
    pub clears: &'static [Tokens],
    /// Turning this on moves the notification baseline to the newest archived
    /// revision in the same transaction, so notices that arrived while it was
    /// off are not announced afterwards.
    pub announces_from_enable: bool,
}
impl Extension {
    const fn new(id: &'static str, display_name: &'static str, description: &'static str) -> Self {
        Self {
            id,
            display_name,
            description,
            cancels: &[],
            settles: &[],
            runs: &[],
            clears: &[],
            announces_from_enable: false,
        }
    }
    const fn cancels(mut self, work: &'static [Work]) -> Self {
        self.cancels = work;
        self
    }
    const fn settles(mut self, work: &'static [Work]) -> Self {
        self.settles = work;
        self
    }
    const fn runs(mut self, loops: &'static [Loop]) -> Self {
        self.runs = loops;
        self
    }
    const fn clears(mut self, tokens: &'static [Tokens]) -> Self {
        self.clears = tokens;
        self
    }
    const fn announces_from_enable(mut self) -> Self {
        self.announces_from_enable = true;
        self
    }
    /// Whether the extension feeds the Studium alert pipeline, so that its
    /// disable cancels pending alert handoffs and its enable resumes them.
    pub fn feeds_studium_alerts(&self) -> bool {
        self.clears.contains(&Tokens::StudiumAlerts)
    }
}

/// Every feature beyond the core shell is a built-in extension, listed in the
/// order the UI shows them. Nothing is loaded from outside the app.
pub const BUILT_IN: &[Extension] = &[
    Extension::new(NOTICES, "서강대학교 공지", "학교 게시판 공지")
        .cancels(&[Work::Archive, Work::Feed, Work::Bodies])
        .settles(&[Work::Archive, Work::Bodies])
        .runs(&[Loop::Feed]),
    Extension::new(CYBERCAMPUS, "사이버캠퍼스", "수강 과목 공지와 과제 마감")
        .cancels(&[Work::Archive])
        .settles(&[Work::Archive]),
    // The user's own mail accounts (#586), read-only: a sync runs on an
    // explicit call or, while the user turned it on, every 15 minutes.
    Extension::new(EMAIL, "메일", "네이버·다음·Gmail·서강 메일 읽기")
        .cancels(&[Work::Mail])
        .settles(&[Work::Mail])
        .runs(&[Loop::Mail])
        .clears(&[Tokens::MailNotifications]),
    Extension::new(SEARCH, "검색", ""),
    Extension::new(SAVED, "보관함", ""),
    Extension::new(RECOMMENDATIONS, "나를 위한 소식", "오늘 화면의 추천 공지"),
    Extension::new(WEEK, "앞으로 7일", "오늘 화면의 일주일 일정"),
    Extension::new(CALENDAR, "캘린더", "마감·공지 날짜·할 일 달력")
        .clears(&[Tokens::CalendarReminders]),
    Extension::new(DDAY, "디데이", "시험·신청일까지 남은 날"),
    Extension::new(AI, "AI 분류", "주제 분류, 비슷한 공지, 기회").runs(&[Loop::Classifier]),
    Extension::new(PROACTIVE, "알림·백그라운드", "새 공지 알림, 로그인 시 실행")
        .runs(&[Loop::Scheduler])
        .clears(&[
            Tokens::StudiumAlerts,
            Tokens::CalendarReminders,
            Tokens::MailNotifications,
        ])
        .announces_from_enable(),
    Extension::new(STUDIUM, "열람실", "빈 좌석 확인")
        .cancels(&[Work::Studium])
        .settles(&[Work::Studium])
        .clears(&[Tokens::StudiumAlerts]),
    Extension::new(MEALS, "식단", "벨라르미노 학사 식당 메뉴"),
    // Read-only answers to local agents (#585); it gates every request and
    // owns no work or loop.
    Extension::new(CLI, "AI 에이전트 연결", "Claude Code·Codex에서 읽기"),
];

/// The declaration of built-in extension `id`.
pub fn declaration(id: &str) -> Option<&'static Extension> {
    BUILT_IN.iter().find(|extension| extension.id == id)
}

/// Whether an extension that runs `which` is on.
pub fn runs(store: &Store, which: Loop) -> Result<bool, String> {
    for extension in BUILT_IN {
        if extension.runs.contains(&which) && store.enabled(extension.id)? {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Whether every extension that feeds the Studium seat alerts is on (Studium
/// and `proactive`): only then does the alert receiver run.
pub fn studium_alerts_on(store: &Store) -> Result<bool, String> {
    for extension in BUILT_IN.iter().filter(|e| e.feeds_studium_alerts()) {
        if !store.enabled(extension.id)? {
            return Ok(false);
        }
    }
    Ok(true)
}

/// The extension that owns a catalog source family.
pub fn owner(family: &str) -> &'static str {
    if family == rhythm_sources::catalog::CYBERCAMPUS_FAMILY {
        CYBERCAMPUS
    } else {
        NOTICES
    }
}

/// Every built-in extension with its stored on/off state, in UI order.
pub fn list(store: &Store) -> Result<Vec<ExtensionInfo>, String> {
    BUILT_IN
        .iter()
        .map(|extension| {
            Ok(ExtensionInfo {
                id: extension.id,
                display_name: extension.display_name,
                description: extension.description,
                available: true,
                enabled: store.enabled(extension.id)?,
            })
        })
        .collect()
}

/// What a call refused while extension `id` is off says.
pub(crate) fn off_message(id: &str) -> String {
    let name = declaration(id).map_or(id, |extension| extension.display_name);
    format!("{name} 확장 기능이 꺼져 있습니다.")
}

/// Refuses with [`off_message`] unless extension `id` is on.
pub(crate) fn require(store: &Store, id: &str) -> Result<(), String> {
    if store.enabled(id)? {
        Ok(())
    } else {
        Err(off_message(id))
    }
}

/// What [`Registry::change`] leaves to await outside the Store lock.
pub struct Changed<T> {
    pub studium: Option<crate::studium::controller::CompletionHandle>,
    pub notifications: Option<crate::studium::notification::Completion>,
    pub captured: Option<T>,
}

/// Records extension choices and stops the work of an extension turned off.
pub struct Registry {
    jobs: std::sync::Arc<crate::archive::sync::Controller>,
    studium: std::sync::Arc<crate::studium::controller::Controller>,
    feed: std::sync::Arc<crate::feed::Controller>,
    /// The mail sync's slot (`mail::Mail::sync`); clones share it.
    mail: crate::job::Slot,
}
impl Registry {
    pub fn new(
        jobs: std::sync::Arc<crate::archive::sync::Controller>,
        studium: std::sync::Arc<crate::studium::controller::Controller>,
        feed: std::sync::Arc<crate::feed::Controller>,
        mail: crate::job::Slot,
    ) -> Self {
        Self {
            jobs,
            studium,
            feed,
            mail,
        }
    }
    pub fn list(&self, store: &Store) -> Result<Vec<ExtensionInfo>, String> {
        list(store)
    }
    /// Records the choice. Disabling a source extension signals archive
    /// cancellation under the caller's store lock, the same lock job admission
    /// takes, so no job of its sources can start or continue afterwards. Work
    /// that needs to await (jobs, loops, lifecycle) is settled by the caller.
    pub fn set(&self, store: &Store, id: &str, enabled: bool) -> Result<(), String> {
        let Some(extension) = declaration(id) else {
            return Err("등록되지 않은 확장 기능입니다.".into());
        };
        // The caller holds Store's lock, which also protects admission. Commit
        // the preference before irreversible cancellation/clearing so a failed
        // write leaves the currently enabled extension and its work intact.
        store.set_enabled(id, enabled)?;
        if !enabled {
            for work in extension.cancels {
                match work {
                    Work::Archive => self.jobs.cancel_owned_by(id),
                    Work::Feed => self.feed.cancel(),
                    Work::Bodies => self.jobs.bodies.cancel(),
                    Work::Studium => {
                        self.studium.cancel();
                        self.studium.clear();
                    }
                    Work::Mail => self.mail.cancel(),
                }
            }
        }
        Ok(())
    }
    /// Turns `id` on or off under the Store lock that job admission also
    /// takes, and returns what a disable must await after the lock is
    /// released: the Studium generation, its alert handoffs and whatever
    /// `capture` took under the same lock when Studium turned off (the app's
    /// mini window close ticket).
    pub fn change<T>(
        &self,
        shared_store: &crate::storage::SharedStore,
        id: &str,
        enabled: bool,
        capture: impl FnOnce() -> Option<T>,
    ) -> Result<Changed<T>, String> {
        let store = crate::storage::lock_store(shared_store)?;
        self.set(&store, id, enabled)?;
        // `set` accepted `id`, so it has a declaration.
        let extension = declaration(id).ok_or("등록되지 않은 확장 기능입니다.")?;
        let notifications = if !enabled && extension.feeds_studium_alerts() {
            self.studium.cancel_notifications()
        } else {
            None
        };
        let studium_off = !enabled && extension.cancels.contains(&Work::Studium);
        let captured = if studium_off { capture() } else { None };
        Ok(Changed {
            studium: if studium_off {
                self.studium.completion()
            } else {
                None
            },
            notifications,
            captured,
        })
    }
    pub fn stop_all(&self) {
        self.jobs.cancel();
        self.studium.cancel();
        self.feed.cancel();
        self.jobs.bodies.cancel();
        self.mail.cancel();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cybercampus_family_has_its_own_extension() {
        assert_eq!(
            owner(rhythm_sources::catalog::CYBERCAMPUS_FAMILY),
            CYBERCAMPUS
        );
        assert_eq!(owner("engineering"), NOTICES);
    }

    /// 확장 기능's row lines (#742): short nouns, none where the name says
    /// it all.
    #[test]
    fn descriptions_are_short_noun_lines() {
        let lines: Vec<_> = BUILT_IN
            .iter()
            .map(|extension| (extension.id, extension.description))
            .collect();
        assert_eq!(
            lines,
            [
                (NOTICES, "학교 게시판 공지"),
                (CYBERCAMPUS, "수강 과목 공지와 과제 마감"),
                (EMAIL, "네이버·다음·Gmail·서강 메일 읽기"),
                (SEARCH, ""),
                (SAVED, ""),
                (RECOMMENDATIONS, "오늘 화면의 추천 공지"),
                (WEEK, "오늘 화면의 일주일 일정"),
                (CALENDAR, "마감·공지 날짜·할 일 달력"),
                (DDAY, "시험·신청일까지 남은 날"),
                (AI, "주제 분류, 비슷한 공지, 기회"),
                (PROACTIVE, "새 공지 알림, 로그인 시 실행"),
                (STUDIUM, "빈 좌석 확인"),
                (MEALS, "벨라르미노 학사 식당 메뉴"),
                (CLI, "Claude Code·Codex에서 읽기"),
            ]
        );
    }

    #[test]
    fn operational_extension_preserves_preferences_without_automatic_networking() {
        let (_directory, store) = crate::storage::temp_store();
        let registry = Registry::new(
            crate::archive::sync::Controller::new(),
            crate::studium::controller::Controller::new(),
            Default::default(),
            Default::default(),
        );
        let listed = registry.list(&store).unwrap();
        assert_eq!(
            listed.iter().map(|e| e.id).collect::<Vec<_>>(),
            [
                NOTICES,
                CYBERCAMPUS,
                EMAIL,
                SEARCH,
                SAVED,
                RECOMMENDATIONS,
                WEEK,
                CALENDAR,
                DDAY,
                AI,
                PROACTIVE,
                STUDIUM,
                MEALS,
                CLI
            ]
        );
        // A new profile starts with every extension off.
        assert!(listed.iter().all(|e| !e.enabled && e.available));
        registry.set(&store, NOTICES, true).unwrap();
        registry.set(&store, AI, true).unwrap();
        let enabled = registry.list(&store).unwrap();
        let on = |listing: &[ExtensionInfo], id: &str| {
            listing.iter().find(|e| e.id == id).unwrap().enabled
        };
        assert!(on(&enabled, NOTICES) && on(&enabled, AI));
        assert!(!on(&enabled, CYBERCAMPUS));
        registry.set(&store, NOTICES, false).unwrap();
        assert!(!on(&registry.list(&store).unwrap(), NOTICES));
        assert_eq!(store.settings().unwrap().theme, "system");
        assert!(registry.set(&store, "unknown", true).is_err());
    }

    #[test]
    fn studium_can_toggle_without_changing_targets_or_starting_work() {
        let (_directory, store) = crate::storage::temp_store();
        let registry = Registry::new(
            crate::archive::sync::Controller::new(),
            crate::studium::controller::Controller::new(),
            Default::default(),
            Default::default(),
        );
        assert!(!store.enabled(STUDIUM).unwrap());
        registry.set(&store, STUDIUM, true).unwrap();
        store
            .studium_save_preferences(&["5".into(), "6".into()], "6")
            .unwrap();
        registry.set(&store, STUDIUM, false).unwrap();
        assert!(!store.enabled(STUDIUM).unwrap());
        assert_eq!(store.studium_preferences().unwrap().view_room, "6");
        assert_eq!(store.studium_preferences().unwrap().room_ids, ["5", "6"]);
    }
}
